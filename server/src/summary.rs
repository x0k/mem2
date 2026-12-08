//! Background summaries through the proxy's chat-completions endpoint.
//!
//! A summary is a two-sentence preview. It is generated once, while the document
//! still has its body, and then kept at every storage tier — it is the only
//! readable text left in a search hit once the body has been discarded. It is
//! never indexed: search finds documents by text or vectors, and the summary is
//! only what the result list shows.
//!
//! The request is the OpenAI-compatible `/chat/completions` shape. Like tagging,
//! the worker claims one document at a time and the write carries the claimed
//! `body_hash`, so a capture that refreshed the body while the call was in flight
//! discards the stale summary instead of attaching it to the new text.

use crate::config::Config;
use crate::embed::{redact, trunc};
use crate::persistence::Store;
use crate::store::{JOB_SUMMARY, PendingJob};
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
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

/// Hard cap on a stored preview. The prompt asks for under 300 characters; this
/// is the bound that keeps a chatty model from bloating every row.
pub const MAX_SUMMARY_CHARS: usize = 320;

/// The text side of the worker, so tests can run it without a network.
pub trait SummarySource: Send + Sync + 'static {
    fn summarize<'a>(
        &'a self,
        prompt: String,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>>;
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<Choice>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    #[serde(default)]
    message: Option<Message>,
    /// Some older OpenAI-compatible servers answer in `choices[].text`.
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Message {
    #[serde(default)]
    content: Option<String>,
}

/// HTTP client for `{base}/chat/completions`.
#[derive(Clone)]
pub struct ChatClient {
    http: reqwest::Client,
    url: String,
    api_key: Option<String>,
    model: Option<String>,
}

impl ChatClient {
    pub fn new(cfg: &Config) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(cfg.summary_timeout)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| anyhow!("build summary HTTP client: {e}"))?;
        Ok(Self {
            http,
            url: cfg.chat_url(),
            api_key: cfg.openai_key().map(str::to_string),
            model: cfg.summary_model.clone(),
        })
    }

    async fn summarize_raw(&self, prompt: String) -> Result<String> {
        let key = self
            .api_key
            .as_deref()
            .ok_or_else(|| anyhow!("no OPENAI_API_KEY is configured"))?;

        let mut body = serde_json::json!({
            "messages": [{ "role": "user", "content": prompt }],
            // A preview is not a creative task; a low temperature keeps two runs
            // over the same text close to each other.
            "temperature": 0.2,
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
            .map_err(|e| anyhow!("call chat completions endpoint: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            // The body can echo the prompt (and therefore the document); keep it
            // out of the error and out of the log.
            bail!("chat completions endpoint returned {status}");
        }

        let parsed: ChatResponse = response
            .json()
            .await
            .map_err(|e| anyhow!("parse chat completions response: {e}"))?;
        parsed
            .choices
            .into_iter()
            .next()
            .and_then(|choice| {
                choice
                    .message
                    .and_then(|message| message.content)
                    .or(choice.text)
            })
            .ok_or_else(|| anyhow!("chat completions response has no summary"))
    }
}

impl SummarySource for ChatClient {
    fn summarize<'a>(
        &'a self,
        prompt: String,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
        Box::pin(self.summarize_raw(prompt))
    }
}

/// Builds the user message. Title and URL orient the model; the text is capped
/// because a summary does not get better from the tail of a pasted book.
pub fn prompt(doc: &PendingJob, max_chars: usize) -> String {
    let text: String = doc.body.chars().take(max_chars).collect();
    let mut out = String::from(
        "Summarise this memory for a one-line preview. Reply with one or two plain sentences \
         (under 300 characters) in the document's own language. No preamble, no markdown, \
         no lists, no quotation marks.\n",
    );
    if let Some(title) = &doc.title {
        out.push_str("\nTitle: ");
        out.push_str(title);
    }
    if let Some(url) = &doc.url {
        out.push_str("\nURL: ");
        out.push_str(url);
    }
    out.push_str("\n\nText:\n");
    out.push_str(&text);
    out
}

/// Collapses a model answer into the shape a single-line preview needs: one
/// space between words, no wrapping quotes, and a hard cap at a word boundary.
pub fn normalize(raw: &str) -> Result<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '„' | '‘' | '’'))
        .trim();
    if trimmed.is_empty() {
        bail!("the summary endpoint returned an empty summary");
    }
    if trimmed.chars().count() <= MAX_SUMMARY_CHARS {
        return Ok(trimmed.to_string());
    }
    let mut out: String = trimmed.chars().take(MAX_SUMMARY_CHARS).collect();
    if let Some(space) = out.rfind(' ') {
        out.truncate(space);
    }
    out.push('…');
    Ok(out)
}

/// The summary worker. One document per tick, like tagging: the call is a second
/// long and serialising it keeps memory flat on a 1 GB host.
pub struct Worker<S: SummarySource> {
    source: S,
    store: Arc<dyn Store>,
    cfg: Arc<Config>,
    shutdown: watch::Receiver<bool>,
}

impl<S: SummarySource> Worker<S> {
    pub fn new(
        source: S,
        store: Arc<dyn Store>,
        cfg: Arc<Config>,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            source,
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
                    tracing::warn!(error = %e, "summary worker tick failed");
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                        changed = self.shutdown.changed() => if changed.is_err() { break },
                    }
                }
            }
        }
    }

    /// Claims and processes at most one document. Returns 1 when a summary was
    /// stored.
    pub async fn tick(&self) -> Result<usize> {
        let claimed: Vec<PendingJob> = self.store.claim_jobs(JOB_SUMMARY.to_string(), 1).await?;
        let mut stored = 0;

        for doc in claimed {
            let prompt = prompt(&doc, self.cfg.summary_max_chars);
            let answer = match self.source.summarize(prompt).await {
                Ok(answer) => answer,
                Err(e) => {
                    self.fail(&doc, &e).await?;
                    continue;
                }
            };
            let summary = match normalize(&answer) {
                Ok(summary) => summary,
                Err(e) => {
                    self.fail(&doc, &e).await?;
                    continue;
                }
            };

            let finished = self
                .store
                .finish_summary(doc.document_id.clone(), doc.body_hash.clone(), summary)
                .await?;
            if finished {
                stored += 1;
            } else {
                tracing::debug!(
                    document = %doc.document_id,
                    "document changed while summarising; summary discarded"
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
            "summarising failed"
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

    /// A source that returns a scripted list and records the prompts it saw.
    #[derive(Clone)]
    struct Fake {
        answers: Arc<Mutex<Vec<Result<String>>>>,
        prompts: Arc<Mutex<Vec<String>>>,
    }

    impl Fake {
        fn new(answers: Vec<Result<String>>) -> Self {
            Self {
                answers: Arc::new(Mutex::new(answers)),
                prompts: Arc::new(Mutex::new(Vec::new())),
            }
        }
    }

    impl SummarySource for Fake {
        fn summarize<'a>(
            &'a self,
            prompt: String,
        ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
            Box::pin(async move {
                self.prompts.lock().unwrap().push(prompt);
                self.answers
                    .lock()
                    .unwrap()
                    .pop()
                    .unwrap_or_else(|| Err(anyhow!("the fake ran out of answers")))
            })
        }
    }

    fn channel() -> (watch::Sender<bool>, watch::Receiver<bool>) {
        watch::channel(false)
    }

    fn db_with_document(text: &str) -> (Shared, String) {
        let conn = open_in_memory(&Expect::new("test-model", 8)).unwrap();
        let id = "doc-1".to_string();
        conn.execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, title, captured_at, updated_at, chunk_count)
             VALUES (?1, 1, 1, ?2, 'hash-1', 'Title', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
            rusqlite::params![id, text],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO document_job (document_id, kind, status, attempts)
             VALUES (?1, 'summary', 'pending', 0)",
            rusqlite::params![id],
        )
        .unwrap();
        (shared(conn), id)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_successful_tick_stores_the_summary_and_marks_done() {
        let (db, id) = db_with_document("a long article about magnets");
        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Ok("  A piece about magnets.\n".into())]);
        let worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        assert_eq!(worker.tick().await.unwrap(), 1);

        let (summary, state, attempts): (Option<String>, String, i64) = with_conn(&db, move |c| {
            let summary = c
                .query_row("SELECT summary FROM document WHERE id = ?1", [&id], |r| {
                    r.get(0)
                })
                .unwrap();
            let state = c
                .query_row(
                    "SELECT status FROM document_job WHERE document_id = ?1 AND kind = 'summary'",
                    [&id],
                    |r| r.get(0),
                )
                .unwrap();
            let attempts = c
                .query_row(
                    "SELECT attempts FROM document_job WHERE document_id = ?1 AND kind = 'summary'",
                    [&id],
                    |r| r.get(0),
                )
                .unwrap();
            Ok((summary, state, attempts))
        })
        .await
        .unwrap();
        assert_eq!(summary.as_deref(), Some("A piece about magnets."));
        assert_eq!(state, "done");
        assert_eq!(attempts, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_tick_schedules_a_retry() {
        let (db, id) = db_with_document("text");
        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Err(anyhow!("upstream is down"))]);
        let worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        assert_eq!(worker.tick().await.unwrap(), 0);

        let (state, attempts, after, error): (String, i64, Option<String>, Option<String>) =
            with_conn(&db, move |c| {
                Ok(c.query_row(
                    "SELECT status, attempts, next_attempt, error FROM document_job
                     WHERE document_id = ?1 AND kind = 'summary'",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(state, "failed");
        assert_eq!(attempts, 1);
        assert!(after.is_some(), "a retry must have a due time");
        assert!(error.unwrap().contains("upstream is down"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_empty_answer_is_a_failed_attempt() {
        let (db, _id) = db_with_document("text");
        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Ok("   \n\t ".into())]);
        let worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        assert_eq!(worker.tick().await.unwrap(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_body_change_discards_the_claimed_summary() {
        let (db, _id) = db_with_document("old text");
        let (_tx, rx) = channel();
        let fake = Fake::new(vec![Ok("Old summary.".into())]);
        let _worker = Worker::new(fake, sqlite_store(db.clone()), cfg(), rx);

        // Simulate a capture refresh between claim and write.
        let claimed = with_conn(&db, |c| store::claim_jobs(c, JOB_SUMMARY, 1))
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
        let finished = with_conn(&db, move |c| {
            store::finish_summary(
                c,
                &claimed[0].document_id,
                &claimed[0].body_hash,
                "Old summary.",
            )
        })
        .await
        .unwrap();
        assert!(!finished);
        let summary: Option<String> = with_conn(&db, |c| {
            Ok(
                c.query_row("SELECT summary FROM document WHERE id = 'doc-1'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .await
        .unwrap();
        assert_eq!(summary, None);
    }

    #[test]
    fn the_prompt_carries_the_title_the_url_and_a_capped_body() {
        let doc = PendingJob {
            document_id: "doc-1".into(),
            kind: JOB_SUMMARY.into(),
            user_id: 1,
            body: "x".repeat(1_000),
            body_hash: "hash".into(),
            title: Some("A title".into()),
            url: Some("https://example.org/a".into()),
            attempts: 1,
        };
        let out = prompt(&doc, 100);
        assert!(out.contains("Title: A title"));
        assert!(out.contains("URL: https://example.org/a"));
        assert!(out.ends_with(&"x".repeat(100)), "the body is capped");
    }

    #[test]
    fn normalize_collapses_whitespace_and_caps_at_a_word_boundary() {
        assert_eq!(
            normalize("  “first\nsecond   third”  ").unwrap(),
            "first second third"
        );
        let long = "word ".repeat(200);
        let out = normalize(&long).unwrap();
        assert!(out.chars().count() <= MAX_SUMMARY_CHARS + 1);
        assert!(out.ends_with('…'));
        assert!(!out.contains("wor…"), "a word must not be cut in half");
        assert!(normalize(" \n ").is_err());
    }
}
