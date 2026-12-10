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
//! Two safety rules stay outside the graph, because neither is a preference.
//! They guard the *settle* outcomes only — the graph always runs first, so a
//! keep/defer/stub policy is never blocked by a missing gist. A `remove`
//! outcome is not guarded either: it is the explicit forget, and nothing
//! remains to be found afterwards, gist or no gist:
//!
//! - **Never drop text without a gist.** A pointer with no summary and no body
//!   cannot be found again, which is the one thing the service exists to prevent.
//!   Without a summary a settle outcome defers and retries.
//! - **Never make a document invisible.** `semantic` requires full embedding
//!   coverage; otherwise the worker defers rather than discarding the text index.
//!   `stub` needs no vectors (it is the explicit forget), only the gist.
//!
//! Both rules describe prose. A verbatim capture has no gist and no vectors by
//! design and is chunkless, so it can never settle lower: the worker closes its
//! review without consulting the graph (see `already_settled`), keeping the
//! bytes exactly as captured at the `full` tier.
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
use crate::policy::{self, Kind, Outcome, Pipeline};
use crate::store::Staged;
use crate::tier::StorageTier;
use crate::time;

/// Documents read per tick. The default policy is pure metadata, so this is a
/// cheap scan; a model node is bounded by the decision timeout per call.
const BATCH: usize = 200;

/// Upper bound on decision-model calls in one tick. The batch is processed
/// sequentially, so without a budget a pathological graph (many model nodes
/// per document) could run a tick — and every other user's rows behind it —
/// for hours. Exhaustion reads as "model unavailable" to the policy, which
/// keeps the text.
const MAX_MODEL_CALLS_PER_TICK: usize = 200;

/// A [`DecisionSource`] that refuses calls once the tick budget is spent.
/// Owns its inner source so it stays `'static` like every other impl.
struct Budgeted {
    inner: Arc<dyn DecisionSource>,
    remaining: Arc<std::sync::atomic::AtomicUsize>,
}

impl DecisionSource for Budgeted {
    fn decide<'a>(
        &'a self,
        model: Option<&'a str>,
        state: serde_json::Value,
        questions: serde_json::Value,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<crate::decide::Answers>> + Send + 'a>,
    > {
        if self
            .remaining
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst)
            == 0
        {
            self.remaining
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Box::pin(async move {
                anyhow::bail!("consolidation model budget for this tick is exhausted")
            });
        }
        self.inner.decide(model, state, questions)
    }
}

/// Whether a settle outcome must wait: the safety rules gate `Demote` and
/// `Stub` only, never `Keep`/`Defer`/`Remove`, so the policy always gets to
/// speak. `Demote` needs a gist and complete vectors; `Stub` needs only the
/// gist (it is the explicit forget, exempt from vector coverage in the tier
/// layer too). `Remove` needs neither: it deletes the whole row, so there
/// is no pointer left that a missing gist or vector could make invisible.
/// A chunkless row never reaches here with a settle or remove outcome —
/// `policy::evaluate` keeps it. No I/O, so it can be tested directly.
pub fn settle_blocked(staged: &Staged, outcome: Outcome) -> bool {
    let gist = staged
        .summary
        .as_deref()
        .is_some_and(|gist| !gist.trim().is_empty());
    match outcome {
        Outcome::Demote => !(gist && staged.chunks > 0 && staged.embedded >= staged.chunks),
        Outcome::Stub => !(gist && staged.chunks > 0),
        Outcome::Keep | Outcome::Remove | Outcome::Defer { .. } => false,
    }
}

/// Rows whose review is already closed: below the text tiers, or chunkless.
/// A verbatim capture is chunkless by construction (a prose capture always
/// has chunks), has no index to downscale, and cannot settle — its review
/// closes at `full` without evaluating the graph.
fn already_settled(staged: &Staged) -> bool {
    matches!(
        staged.storage_tier,
        StorageTier::Semantic | StorageTier::Stub
    ) || staged.chunks == 0
}

/// The background worker. Like the embedding worker, it ticks once at startup
/// and then on an interval, so a window that expired while the process was down
/// is handled immediately.
pub struct Worker {
    store: Arc<dyn Store>,
    model: Option<Arc<dyn DecisionSource>>,
    interval: Duration,
    retry: Duration,
    /// Whether the categorize worker runs at all (its config switch). When it
    /// does not, jobs stay pending forever by design, and gating a `category`
    /// graph on them would freeze those documents — so the gate is skipped
    /// and a missing label simply takes the node's `else` edge.
    categorize_enabled: bool,
    shutdown: watch::Receiver<bool>,
}

/// How soon a document whose graph needs categories is rechecked while its
/// `categorize` job is still running. Categorization takes about a second
/// once claimed, so minutes — not the day-scale settle retry — is the right
/// scale; the tick interval still bounds how often this can actually fire.
const CATEGORIZE_WAIT_SECS: i64 = 300;

impl Worker {
    pub fn new(
        store: Arc<dyn Store>,
        model: Option<Arc<dyn DecisionSource>>,
        interval: Duration,
        retry: Duration,
        categorize_enabled: bool,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            store,
            model,
            interval,
            retry,
            categorize_enabled,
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
        let budgeted = self.model.clone().map(|inner| Budgeted {
            inner,
            remaining: Arc::new(std::sync::atomic::AtomicUsize::new(
                MAX_MODEL_CALLS_PER_TICK,
            )),
        });
        for doc in staged {
            if *self.shutdown.borrow() {
                return Ok(settled);
            }
            // Already settled (below the text tiers, or a chunkless verbatim
            // capture): close the review without consulting the graph.
            if already_settled(&doc) {
                if self.close_review(&doc).await? {
                    settled += 1;
                }
                continue;
            }

            let pipeline = self.pipeline_for(doc.user_id, &mut policies).await?;
            // A `category` node branches on labels the categorize job has not
            // written yet: evaluating now would take the `else` edge for a
            // document that may match. Wait briefly and recheck, like the
            // gist/embedding guards below — but only for graphs that actually
            // use categories, so the default graph never waits on this job.
            if self.categorize_enabled
                && doc.categorize_pending
                && pipeline
                    .nodes
                    .iter()
                    .any(|node| node.kind == Kind::Category)
            {
                self.defer_soon(&doc).await?;
                continue;
            }
            let model: Option<&dyn DecisionSource> =
                budgeted.as_ref().map(|b| b as &dyn DecisionSource);
            let outcome = policy::evaluate(&pipeline, &doc, model).await;
            // The safety rules gate settle outcomes only (see
            // `settle_blocked`); keep/defer always apply.
            if matches!(outcome, Outcome::Demote | Outcome::Stub) && settle_blocked(&doc, outcome) {
                self.defer(&doc).await?;
                continue;
            }
            match outcome {
                Outcome::Keep => {
                    if self.close_review(&doc).await? {
                        settled += 1;
                    }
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
                        Some(doc.seq),
                    )
                    .await
                {
                    Ok(Some(_)) => {
                        if self.close_review(&doc).await? {
                            settled += 1;
                        }
                    }
                    // The row was superseded (re-captured) or deleted after
                    // the claim: the fresh capture owns the next review.
                    Ok(None) => {
                        tracing::debug!(id = %doc.id, "consolidation superseded; skipping");
                    }
                    Err(error) => {
                        // A concurrent capture or tier move can make the
                        // target unreachable. Defer rather than fight it.
                        tracing::debug!(
                            id = %doc.id,
                            error = format!("{error:#}"),
                            "consolidation move refused; deferring"
                        );
                        self.defer(&doc).await?;
                    }
                },
                Outcome::Remove => match self
                    .store
                    .delete_document(doc.user_id, doc.id.clone(), Some(doc.seq))
                    .await
                {
                    Ok(Some(_)) => {
                        settled += 1;
                    }
                    // The row was superseded (re-captured) or deleted after
                    // the claim, so this stale decision must not land: the
                    // expected-seq guard left the fresh row untouched.
                    Ok(None) => {
                        tracing::debug!(id = %doc.id, "consolidation superseded; skipping");
                    }
                    Err(error) => {
                        tracing::debug!(
                            id = %doc.id,
                            error = format!("{error:#}"),
                            "consolidation remove failed; deferring"
                        );
                        self.defer(&doc).await?;
                    }
                },
                Outcome::Defer { days } => self.defer_for(&doc, days).await?,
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

    async fn defer(&self, doc: &Staged) -> Result<()> {
        let until = time::in_secs(self.retry.as_secs() as i64);
        self.schedule_review(doc, Some(until)).await.map(|_| ())
    }

    /// A document waiting on its `categorize` job is rechecked in minutes,
    /// not on the day-scale settle retry: the job finishes long before that.
    async fn defer_soon(&self, doc: &Staged) -> Result<()> {
        let until = time::in_secs(CATEGORIZE_WAIT_SECS);
        self.schedule_review(doc, Some(until)).await.map(|_| ())
    }

    /// A `defer` node keeps the text and asks the graph again after its delay.
    async fn defer_for(&self, doc: &Staged, days: i64) -> Result<()> {
        let until = time::in_secs(days.saturating_mul(86_400));
        self.schedule_review(doc, Some(until)).await.map(|_| ())
    }

    /// Clears the review deadline (the row is settled until re-encountered).
    /// Returns whether the claimed snapshot still matched.
    async fn close_review(&self, doc: &Staged) -> Result<bool> {
        self.schedule_review(doc, None).await
    }

    async fn schedule_review(&self, doc: &Staged, until: Option<String>) -> Result<bool> {
        self.store
            .schedule_consolidation(
                doc.id.clone(),
                until,
                doc.consolidate_after.clone(),
                doc.seq,
            )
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
            seq: 7,
            consolidate_after: Some("2026-01-01T00:00:00.000Z".into()),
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
            categories: Vec::new(),
            categorize_pending: false,
        }
    }

    #[test]
    fn a_full_document_with_a_gist_is_ready_for_the_policy() {
        assert!(!settle_blocked(&staged(), Outcome::Demote));
        assert!(!settle_blocked(&staged(), Outcome::Stub));
    }

    #[test]
    fn no_gist_blocks_settling_instead_of_losing_the_source() {
        let mut doc = staged();
        doc.summary = None;
        assert!(settle_blocked(&doc, Outcome::Demote));
        assert!(settle_blocked(&doc, Outcome::Stub));
        // ...but keep/defer are never blocked by the guard, and neither is
        // remove: deleting the row leaves no pointer for a missing gist to
        // make invisible.
        assert!(!settle_blocked(&doc, Outcome::Keep));
        assert!(!settle_blocked(&doc, Outcome::Defer { days: 1 }));
        assert!(!settle_blocked(&doc, Outcome::Remove));
    }

    #[test]
    fn incomplete_embeddings_block_demote_but_not_stub() {
        let mut doc = staged();
        doc.embedded = 2;
        assert!(settle_blocked(&doc, Outcome::Demote));
        // Stub is the explicit forget: the tier layer exempts it from
        // vector coverage.
        assert!(!settle_blocked(&doc, Outcome::Stub));
    }

    #[test]
    fn a_chunkless_document_never_settles() {
        // Verbatim captures never get a gist or vectors. The worker closes
        // their review without the graph; the guard agrees no settle outcome
        // could ever apply to them anyway.
        let mut doc = staged();
        doc.summary = None;
        doc.chunks = 0;
        doc.embedded = 0;
        assert!(settle_blocked(&doc, Outcome::Demote));
        assert!(settle_blocked(&doc, Outcome::Stub));
    }

    #[test]
    fn a_document_already_below_the_text_tiers_only_needs_settling() {
        let mut doc = staged();
        doc.storage_tier = StorageTier::Stub;
        assert!(already_settled(&doc));
        doc.storage_tier = StorageTier::Semantic;
        assert!(already_settled(&doc));
        doc.storage_tier = StorageTier::Full;
        assert!(!already_settled(&doc));
        // A chunkless (verbatim) row at full is likewise already settled: the
        // worker closes its review without evaluating the graph.
        doc.chunks = 0;
        assert!(already_settled(&doc));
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
    async fn a_missing_model_keeps_the_text_instead_of_following_unsure() {
        // model_graph wires unsure -> settle. With no model configured the
        // outcome must be Keep: an outage is not a demotion vote.
        let policy = model_graph();
        assert_eq!(
            policy::evaluate(&policy, &staged(), None).await,
            Outcome::Keep
        );
    }

    #[tokio::test]
    async fn a_genuine_unsure_answer_follows_the_unsure_edge() {
        let policy = model_graph();
        let unsure = Fake {
            answer: MODEL_UNSURE,
        };
        assert_eq!(
            policy::evaluate(&policy, &staged(), Some(&unsure)).await,
            Outcome::Demote
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn tick_demotes_a_ready_document_and_defers_one_without_a_gist() {
        use crate::schema::Expect;
        use crate::sqlite::{SqliteStore, open_in_memory, shared};

        let cfg = Arc::new(
            crate::config::Config::from_lookup(|key| {
                [
                    ("MEM2_TOKEN", "tick-test-token"),
                    ("EMBED_MODEL", "test-model"),
                    ("EMBED_DIM", "4"),
                ]
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
            })
            .unwrap(),
        );
        let expect = Expect::new("test-model", 4);
        let store: Arc<dyn Store> =
            Arc::new(SqliteStore::new(shared(open_in_memory(&expect).unwrap())));
        let user = store
            .ensure_user("test".into(), "carol".into(), "Carol".into())
            .await
            .unwrap();

        // A settle-immediately graph for this user.
        let settle_now = graph(
            vec![
                Node::new("entry", Kind::Entry, 0.0, 0.0),
                Node::new("settle", Kind::Settle, 1.0, 0.0),
            ],
            vec![edge("entry", policy::ENTRY_OUT, "settle")],
        );
        store
            .save_consolidation_pipeline(user.id, serde_json::to_string(&settle_now).unwrap())
            .await
            .unwrap();

        let capture = |body: &'static str, key: &'static str| {
            let prepared = crate::capture::prepare(
                &cfg,
                &crate::capture::Request {
                    body: body.to_string(),
                    title: Some("Tick".into()),
                    url: Some(format!("https://example.test/{key}")),
                    source_type: Some("web".into()),
                    external_id: Some(format!("page:{key}")),
                    processing: None,
                    idempotency_key: None,
                    quality: None,
                },
            )
            .unwrap();
            (prepared.body_hash.clone(), prepared)
        };
        let (hash1, prep1) = capture("A tick memory about quartz.", "one");
        let (_hash2, prep2) = capture("A tick memory about tourmaline.", "two");
        let ready = store.capture(cfg.clone(), user.id, prep1).await.unwrap();
        let gistless = store.capture(cfg.clone(), user.id, prep2).await.unwrap();

        // Embed every chunk of both; summarise only the first.
        let vector = crate::vec::quantize(&[1.0, 0.0, 0.0, 0.0]);
        let chunks: Vec<_> = store
            .claim_chunks(100)
            .await
            .unwrap()
            .into_iter()
            .filter(|c| c.document_id == ready.result.id || c.document_id == gistless.result.id)
            .collect();
        assert!(!chunks.is_empty());
        for chunk in &chunks {
            store.mark_running(vec![chunk.clone()]).await.unwrap();
            assert!(
                store
                    .finish_chunk(chunk.clone(), vector.clone())
                    .await
                    .unwrap()
            );
        }
        // Summarise only the ready document, through the real job claim so
        // the body-hash guard sees the claimed hash.
        let job = store
            .claim_jobs("summary".into(), 10)
            .await
            .unwrap()
            .into_iter()
            .find(|job| job.document_id == ready.result.id)
            .expect("ready document has a pending summary job");
        assert_eq!(job.body_hash, hash1);
        assert!(
            store
                .finish_summary(job.document_id, job.body_hash, "A quartz memory.".into())
                .await
                .unwrap()
        );

        let (_tx, shutdown_rx) = watch::channel(false);
        let worker = Worker::new(
            store.clone(),
            None,
            Duration::from_secs(3600),
            Duration::from_secs(60),
            true,
            shutdown_rx,
        );
        assert_eq!(worker.tick().await.unwrap(), 1);

        // Ready document settled at the pointer and its review closed.
        let settled = store
            .get_document(user.id, ready.result.id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settled.storage_tier, StorageTier::Semantic);
        // Gistless document kept its text and was deferred for a retry.
        let kept = store
            .get_document(user.id, gistless.result.id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.storage_tier, StorageTier::Full);
        let now = time::now_iso();
        let due_now = store.claim_consolidation(10, now).await.unwrap();
        assert!(due_now.is_empty(), "neither row is due again immediately");
        let due_later = store
            .claim_consolidation(10, time::in_secs(3600))
            .await
            .unwrap();
        assert_eq!(due_later.len(), 1);
        assert_eq!(due_later[0].id, gistless.result.id);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn tick_removes_a_document_the_graph_routes_to_remove() {
        use crate::schema::Expect;
        use crate::sqlite::{SqliteStore, open_in_memory, shared};

        let cfg = Arc::new(
            crate::config::Config::from_lookup(|key| {
                [
                    ("MEM2_TOKEN", "tick-test-token"),
                    ("EMBED_MODEL", "test-model"),
                    ("EMBED_DIM", "4"),
                ]
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
            })
            .unwrap(),
        );
        let expect = Expect::new("test-model", 4);
        let store: Arc<dyn Store> =
            Arc::new(SqliteStore::new(shared(open_in_memory(&expect).unwrap())));
        let user = store
            .ensure_user("test".into(), "erin".into(), "Erin".into())
            .await
            .unwrap();

        // Every prose document is removed outright; no gist or embeddings
        // are prepared below, proving remove is not gated on either.
        let remove_now = graph(
            vec![
                Node::new("entry", Kind::Entry, 0.0, 0.0),
                Node::new("remove", Kind::Remove, 1.0, 0.0),
            ],
            vec![edge("entry", policy::ENTRY_OUT, "remove")],
        );
        store
            .save_consolidation_pipeline(user.id, serde_json::to_string(&remove_now).unwrap())
            .await
            .unwrap();

        let prose = crate::capture::prepare(
            &cfg,
            &crate::capture::Request {
                body: "A tick memory about quartz.".to_string(),
                title: Some("Tick".into()),
                url: Some("https://example.test/remove".into()),
                source_type: Some("web".into()),
                external_id: Some("page:remove".into()),
                processing: None,
                idempotency_key: None,
                quality: None,
            },
        )
        .unwrap();
        let removed = store.capture(cfg.clone(), user.id, prose).await.unwrap();

        // A chunkless verbatim capture never reaches the graph, so the same
        // remove-everything policy must leave it (and its bytes) alone.
        let verbatim = crate::capture::prepare(
            &cfg,
            &crate::capture::Request {
                body: "{\"setting\":true}".to_string(),
                title: Some("Settings".into()),
                url: Some("https://example.test/settings".into()),
                source_type: Some("other".into()),
                external_id: Some("page:settings".into()),
                processing: Some("verbatim".into()),
                idempotency_key: None,
                quality: None,
            },
        )
        .unwrap();
        let kept = store.capture(cfg.clone(), user.id, verbatim).await.unwrap();

        let (_tx, shutdown_rx) = watch::channel(false);
        let worker = Worker::new(
            store.clone(),
            None,
            Duration::from_secs(3600),
            Duration::from_secs(60),
            true,
            shutdown_rx,
        );
        // Both rows are processed: the prose row is deleted, the verbatim
        // row's review is closed as-is.
        assert_eq!(worker.tick().await.unwrap(), 2);

        assert!(
            store
                .get_document(user.id, removed.result.id.clone())
                .await
                .unwrap()
                .is_none(),
            "the remove outcome deletes the whole document"
        );
        let surviving = store
            .get_document(user.id, kept.result.id.clone())
            .await
            .unwrap()
            .expect("a verbatim capture is never graph-removed");
        assert_eq!(surviving.storage_tier, StorageTier::Full);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_category_graph_waits_for_the_categorize_job() {
        use crate::schema::Expect;
        use crate::sqlite::{SqliteStore, open_in_memory, shared};
        use crate::store::Category;

        let cfg = Arc::new(
            crate::config::Config::from_lookup(|key| {
                Some(match key {
                    "MEM2_TOKEN" => "tick-test-token".to_string(),
                    "EMBED_MODEL" => "test-model".to_string(),
                    "EMBED_DIM" => "4".to_string(),
                    _ => return None,
                })
            })
            .unwrap(),
        );
        let expect = Expect::new("test-model", 4);
        let store: Arc<dyn Store> =
            Arc::new(SqliteStore::new(shared(open_in_memory(&expect).unwrap())));
        let user = store
            .ensure_user("test".into(), "dave".into(), "Dave".into())
            .await
            .unwrap();

        // durability=ephemeral settles immediately; anything else defers.
        let mut check = Node::new("check", Kind::Category, 1.0, 0.0);
        check.category_kind = "durability".into();
        check.category_labels = vec!["ephemeral".into()];
        let mut hold = Node::new("hold", Kind::Defer, 2.0, 1.0);
        hold.defer_days = 7;
        let graph = graph(
            vec![
                Node::new("entry", Kind::Entry, 0.0, 0.0),
                check,
                hold,
                Node::new("settle", Kind::Settle, 2.0, 0.0),
            ],
            vec![
                edge("entry", policy::ENTRY_OUT, "check"),
                edge("check", policy::MATCH, "settle"),
                edge("check", policy::ELSE, "hold"),
            ],
        );
        store
            .save_consolidation_pipeline(user.id, serde_json::to_string(&graph).unwrap())
            .await
            .unwrap();

        let prepared = crate::capture::prepare(
            &cfg,
            &crate::capture::Request {
                body: "A tick memory about quartz.".to_string(),
                title: Some("Tick".into()),
                url: Some("https://example.test/cat".into()),
                source_type: Some("web".into()),
                external_id: Some("page:cat".into()),
                processing: None,
                idempotency_key: None,
                quality: None,
            },
        )
        .unwrap();
        let body_hash = prepared.body_hash.clone();
        let captured = store.capture(cfg.clone(), user.id, prepared).await.unwrap();
        let id = captured.result.id.clone();

        // Ready to settle in every other respect: embedded, gist written.
        // Its categorize job is still pending, as capture queued it.
        let vector = crate::vec::quantize(&[1.0, 0.0, 0.0, 0.0]);
        let chunks = store.claim_chunks(100).await.unwrap();
        for chunk in &chunks {
            store.mark_running(vec![chunk.clone()]).await.unwrap();
            assert!(
                store
                    .finish_chunk(chunk.clone(), vector.clone())
                    .await
                    .unwrap()
            );
        }
        let job = store
            .claim_jobs("summary".into(), 10)
            .await
            .unwrap()
            .into_iter()
            .find(|job| job.document_id == id)
            .expect("pending summary job");
        assert_eq!(job.body_hash, body_hash);
        assert!(
            store
                .finish_summary(job.document_id, job.body_hash, "A quartz memory.".into())
                .await
                .unwrap()
        );

        let (_tx, shutdown_rx) = watch::channel(false);
        let worker = Worker::new(
            store.clone(),
            None,
            Duration::from_secs(3600),
            Duration::from_secs(60),
            true,
            shutdown_rx,
        );
        // The categorize job has not run: the graph must not branch on the
        // missing label. The row stays at full, rechecked soon.
        assert_eq!(worker.tick().await.unwrap(), 0);
        let kept = store
            .get_document(user.id, id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.storage_tier, StorageTier::Full);
        assert!(kept.categories.is_empty());

        // Once the labels land (ephemeral), the same graph settles. Make the
        // row due again first: the short defer pushed it minutes out.
        let cat_job = store
            .claim_jobs("categorize".into(), 10)
            .await
            .unwrap()
            .into_iter()
            .find(|job| job.document_id == id)
            .expect("pending categorize job");
        assert!(
            store
                .finish_categories(
                    cat_job.document_id,
                    cat_job.body_hash,
                    vec![Category {
                        kind: "durability".into(),
                        label: "ephemeral".into(),
                    }],
                )
                .await
                .unwrap()
        );
        let staged = store
            .claim_consolidation(10, time::in_secs(3600))
            .await
            .unwrap();
        let mine = staged
            .iter()
            .find(|doc| doc.id == id)
            .expect("deferred row");
        assert!(!mine.categorize_pending);
        assert!(
            store
                .schedule_consolidation(
                    id.clone(),
                    Some("2020-01-01T00:00:00.000Z".into()),
                    mine.consolidate_after.clone(),
                    mine.seq,
                )
                .await
                .unwrap()
        );
        assert_eq!(worker.tick().await.unwrap(), 1);
        let settled = store.get_document(user.id, id).await.unwrap().unwrap();
        assert_eq!(settled.storage_tier, StorageTier::Semantic);
        assert_eq!(
            settled.categories,
            vec![Category {
                kind: "durability".into(),
                label: "ephemeral".into(),
            }]
        );
    }
}
