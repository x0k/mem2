//! Background tagging through the proxy's `/decisions` endpoint.
//!
//! Tagging is a convenience, not part of the search path. The worker claims one
//! document at a time, asks three closed questions (`topic`, `durability`,
//! `language`), and stores the answers in `document_tag`. It never blocks a
//! capture or a search, and a decisions endpoint that is down only means documents
//! stay untagged until the next attempt.
//!
//! The request is the proxy's `choice` dialect: every answer is one of a fixed set
//! of labels, so the model can not invent a category that the `?tags=` filter and
//! the UI have never heard of. `criteria` is an object (label → description), and
//! the response carries `answers.<name>.choice`.
//!
//! Two guards make this safe to run beside captures:
//!
//! - the claim is a transaction that marks the document `running`, so a second
//!   worker cannot pick it up;
//! - the write carries the `body_hash` that was claimed. A URL refresh replaces the
//!   body and resets the document to `pending` while the decisions call is in
//!   flight; without that check the worker would attach labels for the old text.

use crate::config::Config;
use crate::embed::{redact, trunc};
use crate::persistence::Store;
use crate::store::{JOB_TAG, PendingJob, Tag};
use crate::taxonomy::{self, TagKind};
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

const IDLE_SLEEP: Duration = Duration::from_secs(2);
const BUSY_SLEEP: Duration = Duration::from_millis(250);

/// The worker logs the upstream error but never the document text; this is the
/// maximum error length stored in `document_job.error`.
const MAX_ERROR_CHARS: usize = 300;

/// Provider answers after parsing: question name → chosen label.
pub type Answers = HashMap<String, String>;

/// The decisions source, so tests can drive the worker without a network. The
/// boxed future keeps the trait object usable behind `Arc`.
pub trait DecisionSource: Send + Sync + 'static {
    fn decide<'a>(
        &'a self,
        state: serde_json::Value,
        questions: serde_json::Value,
    ) -> Pin<Box<dyn Future<Output = Result<Answers>> + Send + 'a>>;
}

#[derive(Debug, Deserialize)]
struct DecisionsResponse {
    #[serde(default)]
    answers: HashMap<String, Answer>,
}

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    choice: Option<String>,
}

/// HTTP client for `{base}/decisions`.
#[derive(Clone)]
pub struct DecisionsClient {
    http: reqwest::Client,
    url: String,
    api_key: Option<String>,
    model: Option<String>,
}

impl DecisionsClient {
    pub fn new(cfg: &Config) -> Result<Self> {
        Self::with_timeout(cfg, cfg.tag_timeout)
    }

    /// The same client with a different request budget. Capture decisions use a
    /// shorter timeout than background tagging, because the collector is waiting.
    pub fn with_timeout(cfg: &Config, timeout: Duration) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| anyhow!("build decisions HTTP client: {e}"))?;
        Ok(Self {
            http,
            url: cfg.decisions_url(),
            api_key: cfg.openai_key().map(str::to_string),
            model: cfg.decisions_model.clone(),
        })
    }

    async fn decide_raw(
        &self,
        state: serde_json::Value,
        questions: serde_json::Value,
    ) -> Result<Answers> {
        let key = self
            .api_key
            .as_deref()
            .ok_or_else(|| anyhow!("no OPENAI_API_KEY is configured"))?;

        let mut body = serde_json::json!({
            "state": state,
            "questions": questions,
        });
        if let Some(model) = &self.model {
            body["model"] = serde_json::Value::String(model.clone());
        }

        let response = self
            .http
            .post(&self.url)
            .bearer_auth(key)
            .json(&body)
            .send()
            .await
            .map_err(|e| anyhow!("call decisions endpoint: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            // The body can echo the state (and therefore the document); keep it out
            // of the error and out of the log.
            bail!("decisions endpoint returned {status}");
        }

        let parsed: DecisionsResponse = response
            .json()
            .await
            .map_err(|e| anyhow!("parse decisions response: {e}"))?;
        Ok(parsed
            .answers
            .into_iter()
            .filter_map(|(name, answer)| answer.choice.map(|choice| (name, choice)))
            .collect())
    }
}

impl DecisionSource for DecisionsClient {
    fn decide<'a>(
        &'a self,
        state: serde_json::Value,
        questions: serde_json::Value,
    ) -> Pin<Box<dyn Future<Output = Result<Answers>> + Send + 'a>> {
        Box::pin(self.decide_raw(state, questions))
    }
}

/// Builds one `choice` question per configured kind. The field name is the kind
/// slug, so the answers come back under the same keys the tags are stored with.
pub fn questions(kinds: &[TagKind]) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for kind in kinds {
        let mut criteria = serde_json::Map::new();
        for variant in &kind.variants {
            criteria.insert(
                variant.label.clone(),
                serde_json::Value::String(variant.description.clone()),
            );
        }
        out.insert(
            kind.kind.clone(),
            serde_json::json!({
                "type": "choice",
                "instructions": kind.instructions,
                "criteria": criteria,
            }),
        );
    }
    serde_json::Value::Object(out)
}

/// The state sent with the questions: enough context to classify, capped so a
/// pasted book does not become a multi-megabyte decisions request.
pub fn state(doc: &PendingJob, max_chars: usize) -> serde_json::Value {
    let text: String = doc.body.chars().take(max_chars).collect();
    let mut state = serde_json::json!({ "text": text });
    if let Some(title) = &doc.title {
        state["title"] = serde_json::Value::String(title.clone());
    }
    if let Some(url) = &doc.url {
        state["url"] = serde_json::Value::String(url.clone());
    }
    state
}

/// Turns provider answers into tags, rejecting labels that are not in the
/// configured variants. A missing or unknown answer for a required kind is an
/// error, because that document is not usefully tagged and worth retrying; for an
/// optional kind it is simply left out.
pub fn answers_to_tags(kinds: &[TagKind], answers: &Answers) -> Result<Vec<Tag>> {
    let mut tags = Vec::with_capacity(kinds.len());
    for kind in kinds {
        match answers.get(&kind.kind) {
            Some(label) => {
                if kind.variants.iter().any(|variant| variant.label == *label) {
                    tags.push(Tag {
                        kind: kind.kind.clone(),
                        label: label.clone(),
                    });
                } else if kind.required {
                    bail!("decisions returned an unknown {} {label:?}", kind.kind);
                }
            }
            None if kind.required => {
                bail!("decisions response has no {} answer", kind.kind);
            }
            None => {}
        }
    }
    Ok(tags)
}

/// The tagging worker. One document per tick: the decisions call is about a second
/// long, and serialising them keeps memory flat on a 1 GB host.
pub struct Worker<D: DecisionSource> {
    decisions: D,
    store: Arc<dyn Store>,
    cfg: Arc<Config>,
    shutdown: watch::Receiver<bool>,
}

impl<D: DecisionSource> Worker<D> {
    pub fn new(
        decisions: D,
        store: Arc<dyn Store>,
        cfg: Arc<Config>,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            decisions,
            store,
            cfg,
            shutdown,
        }
    }

    /// Runs until `shutdown` is set. Errors are logged and retried; a worker that
    /// exits silently is worse than one that keeps trying.
    pub async fn run(mut self) {
        loop {
            if *self.shutdown.borrow() {
                break;
            }
            match self.tick().await {
                Ok(done) if done > 0 => {
                    tokio::select! {
                        _ = tokio::time::sleep(BUSY_SLEEP) => {}
                        changed = self.shutdown.changed() => if changed.is_err() { break },
                    }
                }
                Ok(_) => {
                    tokio::select! {
                        _ = tokio::time::sleep(IDLE_SLEEP) => {}
                        changed = self.shutdown.changed() => if changed.is_err() { break },
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "tagging worker tick failed");
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                        changed = self.shutdown.changed() => if changed.is_err() { break },
                    }
                }
            }
        }
    }

    /// Claims and processes at most one document. Returns 1 when tags were stored.
    pub async fn tick(&self) -> Result<usize> {
        let claimed: Vec<PendingJob> = self.store.claim_jobs(JOB_TAG.to_string(), 1).await?;
        let mut stored = 0;

        for doc in claimed {
            let defaults = taxonomy::default_tag_kinds(&self.cfg.topics);
            let kinds = match self.store.list_tag_kinds(doc.user_id, defaults).await {
                Ok(kinds) => kinds,
                Err(e) => {
                    self.fail(&doc, &e).await?;
                    continue;
                }
            };
            let state = state(&doc, self.cfg.tag_max_chars);
            let questions = questions(&kinds);
            let answers = match self.decisions.decide(state, questions).await {
                Ok(answers) => answers,
                Err(e) => {
                    self.fail(&doc, &e).await?;
                    continue;
                }
            };

            let tags = match answers_to_tags(&kinds, &answers) {
                Ok(tags) => tags,
                Err(e) => {
                    self.fail(&doc, &e).await?;
                    continue;
                }
            };

            let finished = self
                .store
                .finish_tags(doc.document_id.clone(), doc.body_hash.clone(), tags)
                .await?;
            if finished {
                stored += 1;
            } else {
                tracing::debug!(
                    document = %doc.document_id,
                    "document changed while tagging; tags discarded"
                );
            }
        }
        Ok(stored)
    }

    async fn fail(&self, doc: &PendingJob, error: &anyhow::Error) -> Result<()> {
        let message = redact(&trunc(&format!("{error:#}"), MAX_ERROR_CHARS));
        self.store
            .fail_job(
                doc.document_id.clone(),
                doc.kind.clone(),
                doc.body_hash.clone(),
                doc.attempts,
                message.clone(),
            )
            .await?;
        tracing::warn!(
            document = %doc.document_id,
            attempts = doc.attempts,
            error = %message,
            "tagging failed"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shared;
    use crate::schema::Expect;
    use crate::sqlite::{open_in_memory, shared, sqlite_store, with_conn};
    use crate::store;
    use std::sync::Mutex;

    fn cfg() -> Arc<Config> {
        Arc::new(
            Config::from_lookup(|k| (k == "MEM2_TOKEN").then(|| "test-token-value-1234".into()))
                .unwrap(),
        )
    }

    /// A source that answers a scripted list and records what it was asked.
    #[derive(Clone)]
    struct Fake {
        answers: Arc<Mutex<Vec<Result<Answers>>>>,
        states: Arc<Mutex<Vec<serde_json::Value>>>,
    }

    impl Fake {
        fn new(answers: Vec<Result<Answers>>) -> Self {
            Self {
                answers: Arc::new(Mutex::new(answers)),
                states: Arc::new(Mutex::new(Vec::new())),
            }
        }
    }

    impl DecisionSource for Fake {
        fn decide<'a>(
            &'a self,
            state: serde_json::Value,
            _questions: serde_json::Value,
        ) -> Pin<Box<dyn Future<Output = Result<Answers>> + Send + 'a>> {
            Box::pin(async move {
                self.states.lock().unwrap().push(state);
                let mut queue = self.answers.lock().unwrap();
                if queue.is_empty() {
                    bail!("no scripted answer");
                }
                queue.remove(0)
            })
        }
    }

    fn db_with_document(text: &str) -> (Shared, String) {
        let conn = open_in_memory(&Expect::new("test-model", 4)).unwrap();
        let id = "doc-1".to_string();
        conn.execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, title, captured_at, updated_at, chunk_count)
             VALUES (?1, 1, 1, ?2, 'hash-1', 'Title', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
            rusqlite::params![id, text],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO document_job (document_id, kind, status, attempts)
             VALUES (?1, 'tag', 'pending', 0)",
            rusqlite::params![id],
        )
        .unwrap();
        (shared(conn), id)
    }

    fn answer(topic: &str) -> Answers {
        HashMap::from([
            ("topic".to_string(), topic.to_string()),
            ("durability".to_string(), "evergreen".to_string()),
            ("language".to_string(), "english".to_string()),
        ])
    }

    fn channel() -> (watch::Sender<bool>, watch::Receiver<bool>) {
        watch::channel(false)
    }

    #[test]
    fn answers_become_known_tags_only() {
        let cfg = cfg();
        let kinds = taxonomy::default_tag_kinds(&cfg.topics);
        let tags = answers_to_tags(&kinds, &answer("technology")).unwrap();
        assert_eq!(
            tags,
            vec![
                Tag {
                    kind: "topic".into(),
                    label: "technology".into()
                },
                Tag {
                    kind: "durability".into(),
                    label: "evergreen".into()
                },
                Tag {
                    kind: "language".into(),
                    label: "english".into()
                },
            ]
        );

        assert!(answers_to_tags(&kinds, &answer("astrology")).is_err());
        let mut missing = answer("technology");
        missing.remove("topic");
        assert!(answers_to_tags(&kinds, &missing).is_err());

        // An unknown optional label is ignored rather than stored.
        let mut odd = answer("technology");
        odd.insert("language".into(), "klingon".into());
        let tags = answers_to_tags(&kinds, &odd).unwrap();
        assert!(tags.iter().all(|t| t.label != "klingon"));
    }

    #[test]
    fn every_configured_kind_becomes_a_question() {
        let cfg = cfg();
        let mut kinds = taxonomy::default_tag_kinds(&cfg.topics);
        kinds.push(TagKind {
            kind: "mood".into(),
            title: "Mood".into(),
            instructions: "How does the text feel?".into(),
            required: false,
            variants: vec![
                taxonomy::TagVariant {
                    label: "calm".into(),
                    description: "quiet and even".into(),
                },
                taxonomy::TagVariant {
                    label: "urgent".into(),
                    description: "time-sensitive".into(),
                },
            ],
        });

        let asked = questions(&kinds);
        assert_eq!(asked["mood"]["type"], "choice");
        assert_eq!(asked["mood"]["criteria"]["calm"], "quiet and even");
        assert_eq!(asked.as_object().unwrap().len(), kinds.len());

        let mut answers = answer("technology");
        answers.insert("mood".into(), "urgent".into());
        let tags = answers_to_tags(&kinds, &answers).unwrap();
        assert!(tags.iter().any(|t| t.kind == "mood" && t.label == "urgent"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_successful_tick_stores_tags_and_marks_done() {
        let (db, id) = db_with_document("A brushless motor uses electronic commutation.");
        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Ok(answer("technology"))]);
        let worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        assert_eq!(worker.tick().await.unwrap(), 1);

        let (state, attempts): (String, i64) = with_conn(&db, move |c| {
            Ok(c.query_row(
                "SELECT status, attempts FROM document_job
                 WHERE document_id = ?1 AND kind = 'tag'",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .await
        .unwrap();
        assert_eq!(state, "done");
        assert_eq!(attempts, 1);

        let tags = with_conn(&db, move |c| store::list_tags(c, store::DEFAULT_USER_ID))
            .await
            .unwrap();
        assert_eq!(tags.len(), 3, "{tags:?}");
        assert!(
            tags.iter()
                .any(|t| t.kind == "topic" && t.label == "technology")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_tick_uses_the_document_owners_topics() {
        let (db, _id) = db_with_document("A post about slow-cooked beans.");
        let mut kinds = taxonomy::default_tag_kinds(&[]);
        kinds[0].variants = vec![
            taxonomy::TagVariant {
                label: "rust".into(),
                description: "systems programming".into(),
            },
            taxonomy::TagVariant {
                label: "cooking".into(),
                description: "food and recipes".into(),
            },
        ];
        with_conn(&db, move |c| {
            store::replace_tag_kinds(c, store::DEFAULT_USER_ID, &kinds)
        })
        .await
        .unwrap();

        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Ok(answer("cooking"))]);
        let worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        assert_eq!(worker.tick().await.unwrap(), 1);
        let tags = with_conn(&db, |c| store::list_tags(c, store::DEFAULT_USER_ID))
            .await
            .unwrap();
        assert!(
            tags.iter()
                .any(|t| t.kind == "topic" && t.label == "cooking"),
            "{tags:?}"
        );
        assert!(!tags.iter().any(|t| t.label == "technology"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_tick_schedules_a_retry() {
        let (db, id) = db_with_document("some text");
        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Err(anyhow!("decisions endpoint is down"))]);
        let worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        assert_eq!(worker.tick().await.unwrap(), 0);
        let (state, attempts, after): (String, i64, Option<String>) = with_conn(&db, move |c| {
            Ok(c.query_row(
                "SELECT status, attempts, next_attempt FROM document_job
                 WHERE document_id = ?1 AND kind = 'tag'",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .await
        .unwrap();
        assert_eq!(state, "failed");
        assert_eq!(attempts, 1);
        assert!(after.is_some(), "a retry must have a due time");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_body_change_discards_the_claimed_tags() {
        let (db, _id) = db_with_document("old text");
        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Ok(answer("technology"))]);
        let _worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        // Simulate a capture refresh between claim and write.
        let claimed = with_conn(&db, |c| store::claim_jobs(c, JOB_TAG, 1))
            .await
            .unwrap();
        assert_eq!(claimed.len(), 1);
        with_conn(&db, |c| {
            c.execute(
                "UPDATE document SET body_hash = 'new-hash' WHERE id = 'doc-1'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let tags = vec![Tag {
            kind: "topic".into(),
            label: "technology".into(),
        }];
        let finished = with_conn(&db, move |c| {
            store::finish_tags(c, &claimed[0].document_id, &claimed[0].body_hash, &tags)
        })
        .await
        .unwrap();
        assert!(!finished);
        let n: i64 = with_conn(&db, |c| {
            Ok(c.query_row("SELECT count(*) FROM document_tag", [], |r| r.get(0))?)
        })
        .await
        .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn the_worker_is_not_the_only_thing_that_can_be_tested() {
        // Guards against the test channel helper being optimized into something
        // that hides a shutdown bug: a fresh receiver starts unset.
        let (_tx, rx) = channel();
        assert!(!*rx.borrow());
    }
}
