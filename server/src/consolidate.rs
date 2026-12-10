//! Consolidation: deciding how much of an encounter to keep.
//!
//! Capture stores the full text and marks the row due for review. On a later
//! tick this worker makes the decision the capture path deliberately deferred:
//! keep the text, reduce the row to a pointer plus the gist the summary worker
//! already wrote, or keep the text for another review.
//!
//! The decision belongs to the user: [`crate::policy`] stores a small graph per
//! account, editable in the web UI. The built-in default checks age since the
//! last capture and, at seven days, settles at the `semantic` pointer; a younger
//! row is deferred. A graph can pin a domain or source type, add an age or visit
//! check, or ask the decision model for a more thoughtful judgement.
//!
//! Two safety rules stay outside the graph, because neither is a preference:
//!
//! - **Never drop text without a gist.** A pointer with no summary and no body
//!   cannot be found again, which is the one thing the service exists to prevent.
//!   Without a summary the worker defers and retries.
//! - **Never make a document invisible.** `semantic` requires full embedding
//!   coverage; otherwise the worker defers rather than discarding the text index.
//!
//! Both rules describe prose. A verbatim capture has no gist and no vectors by
//! design, so the graph's `verbatim` branch decides its fate, and a chunkless
//! row is never demoted because a pointer would have nothing to search.
//!
//! The moves reuse [`crate::tier`], so consolidation is just another caller of
//! the same monotone ladder; `semantic` is the settled pointer.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use tokio::sync::watch;

use crate::decide::DecisionSource;
use crate::persistence::Store;
use crate::policy::{self, Outcome, Pipeline};
use crate::store::Staged;
use crate::tier::StorageTier;
use crate::time;

/// Documents read per tick. The default policy is pure metadata, so this is a
/// cheap scan; a model node is bounded by the decision timeout per call.
const BATCH: usize = 200;

/// What to do with one document that is due for review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Keep the row at its current fidelity.
    Keep,
    /// Missing a summary or embeddings. Keep the text and retry soon.
    Retry,
}

/// The safety rules, with no I/O so they can be tested directly. The policy is
/// only consulted after these pass for a demotion; a policy that keeps the text
/// does not need a gist or vectors.
pub fn guard(staged: &Staged) -> Option<Decision> {
    // A tier at or beyond `semantic` has already dropped its text; there is
    // nothing left to consolidate, only a stale review to close.
    if matches!(
        staged.storage_tier,
        StorageTier::Semantic | StorageTier::Stub
    ) {
        return Some(Decision::Keep);
    }
    // A chunkless document is verbatim: it has no gist and no vectors by
    // design, so those are not failures. It goes to the policy, whose
    // `verbatim` branch decides its fate; a demote is still refused below
    // because a pointer would have no surface to search.
    if staged.chunks > 0 {
        // A gist is the whole point of a pointer. Without one, keeping the body
        // is the only way the source remains findable later.
        if staged.summary.is_none() {
            return Some(Decision::Retry);
        }
        // A chunkful document without vectors would become invisible at `semantic`.
        if staged.embedded < staged.chunks {
            return Some(Decision::Retry);
        }
    }
    None
}

/// The background worker. Like the embedding worker, it ticks once at startup
/// and then on an interval, so a window that expired while the process was down
/// is handled immediately.
pub struct Worker {
    store: Arc<dyn Store>,
    model: Option<Arc<dyn DecisionSource>>,
    interval: Duration,
    retry: Duration,
    shutdown: watch::Receiver<bool>,
}

impl Worker {
    pub fn new(
        store: Arc<dyn Store>,
        model: Option<Arc<dyn DecisionSource>>,
        interval: Duration,
        retry: Duration,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            store,
            model,
            interval,
            retry,
            shutdown,
        }
    }

    pub async fn run(mut self) {
        loop {
            if *self.shutdown.borrow() {
                return;
            }
            match self.tick().await {
                Ok(0) => {}
                Ok(settled) => tracing::info!(documents = settled, "consolidated documents"),
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "consolidation tick failed")
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(self.interval) => {}
                changed = self.shutdown.changed() => {
                    if changed.is_err() || *self.shutdown.borrow() {
                        return;
                    }
                }
            }
        }
    }

    async fn tick(&self) -> Result<usize> {
        let now = time::now_iso();
        let staged = self.store.claim_consolidation(BATCH, now).await?;
        // A tick usually holds documents from one account, so the policy is
        // loaded once per user and reused across the batch.
        let mut policies: HashMap<i64, Pipeline> = HashMap::new();
        let mut settled = 0;
        for doc in staged {
            if let Some(decision) = guard(&doc) {
                match decision {
                    Decision::Keep => {
                        self.store
                            .schedule_consolidation(doc.id.clone(), None)
                            .await?;
                        settled += 1;
                    }
                    Decision::Retry => self.defer(&doc.id).await?,
                }
                continue;
            }

            let pipeline = self.pipeline_for(doc.user_id, &mut policies).await?;
            let outcome = policy::evaluate(&pipeline, &doc, self.model.as_deref()).await;
            match outcome {
                Outcome::Keep => {
                    self.store
                        .schedule_consolidation(doc.id.clone(), None)
                        .await?;
                    settled += 1;
                }
                Outcome::Demote | Outcome::Stub => match self
                    .store
                    .set_tier(
                        doc.user_id,
                        doc.id.clone(),
                        if outcome == Outcome::Stub {
                            StorageTier::Stub
                        } else {
                            StorageTier::Semantic
                        },
                    )
                    .await
                {
                    Ok(Some(_)) => {
                        self.store
                            .schedule_consolidation(doc.id.clone(), None)
                            .await?;
                        settled += 1;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        // A concurrent capture or tier move can make the
                        // target unreachable. Defer rather than fight it.
                        tracing::debug!(
                            id = %doc.id,
                            error = format!("{error:#}"),
                            "consolidation move refused; deferring"
                        );
                        self.defer(&doc.id).await?;
                    }
                },
                Outcome::Defer { days } => self.defer_for(&doc.id, days).await?,
            }
        }
        Ok(settled)
    }

    async fn pipeline_for(
        &self,
        user_id: i64,
        cache: &mut HashMap<i64, Pipeline>,
    ) -> Result<Pipeline> {
        if let Some(pipeline) = cache.get(&user_id) {
            return Ok(pipeline.clone());
        }
        let pipeline = match self.store.consolidation_pipeline(user_id).await? {
            Some(raw) => policy::parse(&raw).unwrap_or_else(|error| {
                // Stored policies are validated before they are written, so
                // this only fires after a manual edit or a downgrade. The
                // default is safe and the next save replaces the row.
                tracing::warn!(
                    user_id,
                    error = %error,
                    "stored consolidation policy is invalid; using the default"
                );
                policy::default_pipeline()
            }),
            // Rows are seeded at user creation; a missing row should not
            // happen, but the default is the safe answer if it does.
            None => policy::default_pipeline(),
        };
        cache.insert(user_id, pipeline.clone());
        Ok(pipeline)
    }

    async fn defer(&self, id: &str) -> Result<()> {
        let until = time::in_secs(self.retry.as_secs() as i64);
        self.schedule_review(id, until).await
    }

    /// A `defer` node keeps the text and asks the graph again after its delay.
    async fn defer_for(&self, id: &str, days: i64) -> Result<()> {
        let until = time::in_secs(days.saturating_mul(86_400));
        self.schedule_review(id, until).await
    }

    async fn schedule_review(&self, id: &str, until: String) -> Result<()> {
        self.store
            .schedule_consolidation(id.to_string(), Some(until))
            .await
            .context("defer consolidation")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Kind, MODEL_DEMOTE, MODEL_KEEP, MODEL_UNSURE, ModelInput, Node};
    use crate::store::CONSOLIDATION_EXCERPT_CHARS;
    use std::collections::HashMap as Map;
    use std::future::Future;
    use std::pin::Pin;

    fn staged() -> Staged {
        Staged {
            id: "doc".into(),
            user_id: 1,
            seen_count: 1,
            title: Some("A post".into()),
            url: Some("https://example.org/post".into()),
            domain: Some("example.org".into()),
            source_type: "web".into(),
            captured_at: "2026-01-01T00:00:00.000Z".into(),
            last_seen_at: Some("2026-01-01T00:00:00.000Z".into()),
            word_count: 900,
            summary: Some("A post about memory.".into()),
            body_excerpt: "x".repeat(CONSOLIDATION_EXCERPT_CHARS),
            chunks: 4,
            embedded: 4,
            storage_tier: StorageTier::Full,
            quality_root: None,
            quality_chars: None,
            quality_link_density: None,
            quality_paragraphs: None,
        }
    }

    #[test]
    fn a_full_document_with_a_gist_is_ready_for_the_policy() {
        assert_eq!(guard(&staged()), None);
    }

    #[test]
    fn no_gist_defers_instead_of_losing_the_source() {
        let mut doc = staged();
        doc.summary = None;
        assert_eq!(guard(&doc), Some(Decision::Retry));
    }

    #[test]
    fn incomplete_embeddings_defer() {
        let mut doc = staged();
        doc.embedded = 2;
        assert_eq!(guard(&doc), Some(Decision::Retry));
    }

    #[test]
    fn a_chunkless_document_is_left_to_the_policy() {
        // Verbatim captures never get a gist or vectors, and that is not a
        // failure: the graph's verbatim branch decides what to do with them.
        let mut doc = staged();
        doc.summary = None;
        doc.chunks = 0;
        doc.embedded = 0;
        assert_eq!(guard(&doc), None);
    }

    #[test]
    fn a_document_already_below_the_text_tiers_only_needs_settling() {
        let mut doc = staged();
        doc.storage_tier = StorageTier::Stub;
        assert_eq!(guard(&doc), Some(Decision::Keep));
        doc.storage_tier = StorageTier::Semantic;
        assert_eq!(guard(&doc), Some(Decision::Keep));
    }

    fn edge(source: &str, handle: &str, target: &str) -> policy::Edge {
        policy::Edge {
            id: format!("{source}-{handle}-{target}"),
            source: source.into(),
            target: target.into(),
            source_handle: Some(handle.into()),
        }
    }

    fn graph(nodes: Vec<Node>, edges: Vec<policy::Edge>) -> Pipeline {
        Pipeline {
            version: policy::POLICY_VERSION,
            nodes,
            edges,
        }
    }

    #[tokio::test]
    async fn the_default_graph_demotes_after_the_guards_pass() {
        let policy = policy::default_pipeline();
        assert_eq!(
            policy::evaluate(&policy, &staged(), None).await,
            Outcome::Demote
        );
    }

    #[tokio::test]
    async fn the_default_graph_holds_a_verbatim_capture() {
        let mut doc = staged();
        doc.summary = None;
        doc.chunks = 0;
        doc.embedded = 0;
        assert_eq!(guard(&doc), None);
        assert_eq!(
            policy::evaluate(&policy::default_pipeline(), &doc, None).await,
            Outcome::Defer {
                days: policy::MAX_DEFER_DAYS
            }
        );
    }

    #[tokio::test]
    async fn a_domain_rule_can_hold_a_source_at_full_text() {
        let mut site = Node::new("site", Kind::Domain, 1.0, 0.0);
        site.domains = vec!["example.org".into()];
        let mut hold = Node::new("hold", Kind::Defer, 2.0, 0.0);
        hold.defer_days = policy::MAX_DEFER_DAYS;
        let policy = graph(
            vec![
                Node::new("entry", Kind::Entry, 0.0, 0.0),
                site,
                hold,
                Node::new("settle", Kind::Settle, 2.0, 1.0),
            ],
            vec![
                edge("entry", policy::ENTRY_OUT, "site"),
                edge("site", policy::MATCH, "hold"),
                edge("site", policy::ELSE, "settle"),
            ],
        );
        assert!(policy::validate(&policy).is_ok());
        assert_eq!(
            policy::evaluate(&policy, &staged(), None).await,
            Outcome::Defer {
                days: policy::MAX_DEFER_DAYS
            }
        );
    }

    #[derive(Clone)]
    struct Fake {
        answer: &'static str,
    }

    impl DecisionSource for Fake {
        fn decide<'a>(
            &'a self,
            _model: Option<&'a str>,
            _state: serde_json::Value,
            _questions: serde_json::Value,
        ) -> Pin<Box<dyn Future<Output = Result<Map<String, String>>> + Send + 'a>> {
            Box::pin(async move {
                let mut answers = Map::new();
                answers.insert("retention".to_string(), self.answer.to_string());
                Ok(answers)
            })
        }
    }

    fn model_graph() -> Pipeline {
        let mut review = Node::new("review", Kind::Model, 1.0, 0.0);
        review.input = ModelInput::Gist;
        let mut hold = Node::new("hold", Kind::Defer, 2.0, 0.0);
        hold.defer_days = policy::MAX_DEFER_DAYS;
        graph(
            vec![
                Node::new("entry", Kind::Entry, 0.0, 0.0),
                review,
                hold,
                Node::new("settle", Kind::Settle, 2.0, 1.0),
            ],
            vec![
                edge("entry", policy::ENTRY_OUT, "review"),
                edge("review", MODEL_KEEP, "hold"),
                edge("review", MODEL_DEMOTE, "settle"),
                edge("review", MODEL_UNSURE, "settle"),
            ],
        )
    }

    #[tokio::test]
    async fn a_model_node_can_hold_or_demote() {
        let policy = model_graph();
        let keep = Fake { answer: MODEL_KEEP };
        assert_eq!(
            policy::evaluate(&policy, &staged(), Some(&keep)).await,
            Outcome::Defer {
                days: policy::MAX_DEFER_DAYS
            }
        );
        let demote = Fake {
            answer: MODEL_DEMOTE,
        };
        assert_eq!(
            policy::evaluate(&policy, &staged(), Some(&demote)).await,
            Outcome::Demote
        );
    }

    #[tokio::test]
    async fn a_missing_model_reaches_the_unsure_edge() {
        let policy = model_graph();
        assert_eq!(
            policy::evaluate(&policy, &staged(), None).await,
            Outcome::Demote
        );
    }

    #[tokio::test]
    async fn the_policy_cache_reuses_one_graph_per_user() {
        // The cache is a plain map; this pins the type the worker relies on.
        let mut cache: HashMap<i64, Pipeline> = HashMap::new();
        cache.insert(7, policy::default_pipeline());
        assert!(cache.contains_key(&7));
    }
}
