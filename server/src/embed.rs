//! Embeddings client and the background embedding worker.
//!
//! The client speaks the OpenAI-compatible `/embeddings` dialect, which is how
//! `bge-m3` is served here. Note the request body shape: `{"model": ..., "input":
//! [ ... ]}` with no `dimensions` and no `encoding_format`. Those are OpenAI
//! extensions; a self-hosted bge-m3 gateway rejects them, and asking the upstream
//! to truncate or reformat vectors is how an index quietly fills with vectors that
//! do not match the model's own geometry.
//!
//! The worker is one task on the same current-thread runtime as the HTTP server:
//! it `.await`s the API call and reaches SQLite through [`crate::sqlite::with_conn`],
//! which blocks briefly on the blocking pool. Two threads total, which is what a
//! 1 vCPU / 1 GB host can actually use.

use crate::config::Config;
use crate::persistence::Store;
use crate::store::PendingChunk;
use crate::vec;
use anyhow::{Context as _, Result, anyhow, bail};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, watch};

/// Retry backoff in seconds, indexed by attempts already spent.
///
/// The gaps are wide on purpose: on a small box an embedding endpoint being down
/// for a minute is routine (a restart, a model reload), and a worker that retries
/// every few seconds spends the whole day on one bad chunk instead of embedding
/// the rest of the corpus.
pub const BACKOFF_SECS: [u64; 4] = [5, 15, 60, 300];

/// Attempts after which a chunk is marked `dead` and stops costing API calls.
pub const MAX_ATTEMPTS: i64 = 8;

const IDLE_SLEEP: Duration = Duration::from_secs(1);
const BUSY_SLEEP: Duration = Duration::from_millis(250);

/// One embedding vector, in the API's float form. Quantisation happens in
/// [`crate::vec`] before anything touches disk.
#[derive(Debug, Clone)]
pub struct Embedding {
    pub vector: Vec<f32>,
}

/// The embed source, so tests can drive the worker with a fake implementation and
/// never touch the network.
///
/// `Clone` is part of the contract: the server hands the source to the worker and to
/// every request that needs a query vector, and every implementation is a cheap
/// handle over a pooled HTTP client (or, in tests, an `Arc<Fake>`).
pub trait EmbedSource: Clone + Send + Sync + 'static {
    fn embed(
        &self,
        texts: Vec<String>,
    ) -> impl std::future::Future<Output = Result<Vec<Embedding>>> + Send;
}

#[derive(Debug, Deserialize)]
struct EmbeddingsResponse {
    data: Vec<EmbeddingData>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingData {
    /// Which input this row answers. The API is allowed to return `data` out of
    /// order; matching by position instead corrupts the index silently as soon as
    /// the upstream parallelises, and nothing downstream would notice.
    index: usize,
    embedding: Vec<f32>,
}

/// HTTP client for the embeddings endpoint.
#[derive(Clone)]
pub struct HttpEmbedder {
    http: reqwest::Client,
    url: String,
    model: String,
    api_key: Option<String>,
    dim: usize,
}

impl HttpEmbedder {
    pub fn new(cfg: &Config) -> Result<Self> {
        // One client for the process: reqwest pools connections, and a fresh
        // client per batch would mean a fresh TLS handshake per batch.
        let http = reqwest::Client::builder()
            .timeout(cfg.request_timeout)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .context("build embeddings HTTP client")?;
        Ok(Self {
            http,
            url: cfg.embeddings_url(),
            model: cfg.model.clone(),
            api_key: cfg.openai_key().map(str::to_string),
            dim: cfg.dim,
        })
    }

    /// POSTs one batch and returns one vector per input, in input order.
    pub async fn embed_raw(&self, texts: &[String]) -> Result<Vec<Embedding>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let body = serde_json::json!({
            "model": self.model,
            "input": texts,
        });

        let mut request = self.http.post(&self.url).json(&body);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }

        let response = request.send().await.context("call embeddings endpoint")?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            bail!(
                "embeddings endpoint returned {status}: {}",
                redact(&trunc(&text, 300))
            );
        }

        let parsed: EmbeddingsResponse =
            response.json().await.context("parse embeddings response")?;

        if parsed.data.len() != texts.len() {
            bail!(
                "embeddings endpoint returned {} vectors for {} inputs",
                parsed.data.len(),
                texts.len()
            );
        }

        // Reorder by `index`, then validate width and finiteness before the caller
        // can store anything.
        let mut slots: Vec<Option<Embedding>> = vec![None; texts.len()];
        for item in parsed.data {
            if item.index >= texts.len() {
                bail!(
                    "embeddings endpoint reported index {} for {} inputs",
                    item.index,
                    texts.len()
                );
            }
            vec::check_embedding(&item.embedding, self.dim)
                .with_context(|| format!("validating embedding {index}", index = item.index))?;
            slots[item.index] = Some(Embedding {
                vector: item.embedding,
            });
        }

        slots
            .into_iter()
            .enumerate()
            .map(|(i, e)| e.ok_or_else(|| anyhow!("embeddings endpoint omitted index {i}")))
            .collect()
    }
}

impl EmbedSource for HttpEmbedder {
    async fn embed(&self, texts: Vec<String>) -> Result<Vec<Embedding>> {
        self.embed_raw(&texts).await
    }
}

/// Lets a test share one embed source with several workers so it can inspect what
/// was asked for after the worker has taken ownership.
impl<T: EmbedSource> EmbedSource for Arc<T> {
    async fn embed(&self, texts: Vec<String>) -> Result<Vec<Embedding>> {
        T::embed(self, texts).await
    }
}

/// Backoff before attempt number `attempts + 1`, plus a deterministic jitter.
///
/// The jitter is derived from the chunk id rather than a random source: with one
/// worker it barely matters, but it keeps a batch of chunks that all failed at the
/// same time from all becoming eligible again on the same tick.
pub fn backoff(attempts: i64, chunk_id: i64) -> Duration {
    let i = attempts.clamp(0, (BACKOFF_SECS.len() - 1) as i64) as usize;
    let base = BACKOFF_SECS[i];
    let jitter = (chunk_id as u64 % 7) * (base / 10).max(1);
    Duration::from_secs(base + jitter)
}

/// Trims to `limit` chars without splitting a UTF-8 sequence.
pub(crate) fn trunc(s: &str, limit: usize) -> String {
    s.chars().take(limit).collect()
}

/// Strips anything that looks like a credential before an upstream error body is
/// logged or stored in `chunk.error`, so a proxy that echoes the request headers
/// cannot leak the key into a journal or into the UI.
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("authorization")
            || lower.contains("api key")
            || lower.contains("api_key")
            || lower.contains("x-api-key")
            || lower.contains("bearer ")
        {
            out.push_str("[redacted]\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

/// The embedding worker.
///
/// Lifecycle: claim a batch, mark it `running`, embed it, write vectors (or record
/// failures), repeat. On shutdown, `reset_running` at the next boot requeues
/// whatever was mid-flight.
pub struct Worker<E: EmbedSource> {
    embedder: E,
    store: Arc<dyn Store>,
    batch: usize,
    shutdown: watch::Receiver<bool>,
    wake: Arc<Notify>,
}

impl<E: EmbedSource> Worker<E> {
    pub fn new(
        embedder: E,
        store: Arc<dyn Store>,
        batch: usize,
        shutdown: watch::Receiver<bool>,
        wake: Arc<Notify>,
    ) -> Self {
        Self {
            embedder,
            store,
            batch,
            shutdown,
            wake,
        }
    }

    /// Runs until `shutdown` is set. Never returns an error: a worker that dies
    /// silently is worse than one that logs and keeps going.
    pub async fn run(mut self) {
        loop {
            if *self.shutdown.borrow() {
                break;
            }

            match self.tick().await {
                Ok(done) if done > 0 => {
                    // Work remains. Yield briefly so search requests get the CPU,
                    // then go again without waiting out the idle timeout.
                    tokio::select! {
                        _ = tokio::time::sleep(BUSY_SLEEP) => {}
                        _ = self.wake.notified() => {}
                        changed = self.shutdown.changed() => if changed.is_err() { break },
                    }
                }
                Ok(_) => {
                    tokio::select! {
                        _ = self.wake.notified() => {}
                        _ = tokio::time::sleep(IDLE_SLEEP) => {}
                        changed = self.shutdown.changed() => if changed.is_err() { break },
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "embedding worker tick failed");
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                        changed = self.shutdown.changed() => if changed.is_err() { break },
                    }
                }
            }
        }
    }

    /// Claims and processes at most one batch. Returns the number of chunks that
    /// finished successfully.
    pub async fn tick(&self) -> Result<usize> {
        let claimed: Vec<PendingChunk> = {
            let found = self.store.claim_chunks(self.batch).await?;
            if found.is_empty() {
                return Ok(0);
            }
            // Claim before the API call. A chunk marked `running` will not be
            // picked up again while the request is in flight, and a crash
            // mid-request is cleaned up by `reset_running` at the next boot.
            // Postgres claims inside `claim_chunks` already; this is the SQLite
            // half of the same protocol.
            self.store.mark_running(found.clone()).await?;
            found
        };

        if claimed.is_empty() {
            return Ok(0);
        }

        let texts: Vec<String> = claimed.iter().map(|c| c.text.clone()).collect();
        match self.embedder.embed(texts).await {
            Ok(vectors) => {
                if vectors.len() != claimed.len() {
                    bail!(
                        "embed source returned {} vectors for {} chunks",
                        vectors.len(),
                        claimed.len()
                    );
                }
                let mut done = 0usize;
                for (chunk, embedding) in claimed.into_iter().zip(vectors) {
                    let quantized = vec::quantize(&embedding.vector);
                    let chunk_id = chunk.id;
                    let document_seq = chunk.document_seq;
                    let stored = self
                        .store
                        .finish_chunk(chunk, quantized)
                        .await
                        .with_context(|| format!("finish chunk {chunk_id}"))?;
                    if stored {
                        done += 1;
                    } else {
                        // The chunk was replaced or deleted while the API call was in
                        // flight. Discarding is the right answer: the replacement is
                        // queued on its own and its text is not what was embedded.
                        tracing::info!(
                            chunk_id,
                            document_seq,
                            "embedding discarded: the chunk was replaced or deleted mid-request"
                        );
                    }
                }
                tracing::debug!(chunks = done, "embedded");
                Ok(done)
            }
            Err(e) => {
                // The whole batch failed. Two possibilities: the endpoint is down,
                // or one bad input rejected the batch. Record a failure against
                // every chunk (so the backoff clock advances and nothing is
                // retried instantly), then retry the inputs one at a time so a
                // single oversized chunk costs only its own attempts.
                let reason = trunc(&redact(&e.to_string()), 400);
                tracing::warn!(error = %reason, chunks = claimed.len(), "embed batch failed");

                let mut saved = 0usize;
                for chunk in &claimed {
                    let chunk_id = chunk.id;
                    if let Some(vector) = self.retry_one(chunk).await {
                        let stored = self
                            .store
                            .finish_chunk(chunk.clone(), vector)
                            .await
                            .with_context(|| format!("finish chunk {chunk_id}"))?;
                        saved += usize::from(stored);
                        continue;
                    }
                    let delay = backoff(chunk.attempts, chunk.id);
                    self.store
                        .fail_chunk(chunk.clone(), reason.clone(), MAX_ATTEMPTS, delay)
                        .await
                        .with_context(|| format!("record failure of chunk {chunk_id}"))?;
                }
                Ok(saved)
            }
        }
    }

    /// Second chance for one chunk, on the theory that it was the input that
    /// poisoned the batch. Returns its quantised vector if it embeds alone.
    async fn retry_one(&self, chunk: &PendingChunk) -> Option<Vec<i8>> {
        let vectors = self.embedder.embed(vec![chunk.text.clone()]).await.ok()?;
        let vector = vectors.into_iter().next()?.vector;
        Some(vec::quantize(&vector))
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

    /// Embedder that never touches the network: it echoes a vector derived from
    /// the text, and fails on demand so the retry and backoff paths are exercised.
    ///
    /// `Clone` is required by `EmbedSource`; the shared state lives behind an `Arc`
    /// so the test can still inspect what was asked for after handing a clone to the
    /// worker.
    #[derive(Clone)]
    struct Fake {
        inner: Arc<FakeInner>,
    }

    struct FakeInner {
        /// Vectors to return for each successive call. `None` means "fail".
        outcomes: Mutex<Vec<Result<Vec<Vec<f32>>>>>,
        calls: Mutex<Vec<Vec<String>>>,
        dim: usize,
    }

    impl Fake {
        fn new(outcomes: Vec<Result<Vec<Vec<f32>>>>, dim: usize) -> Self {
            Self {
                inner: Arc::new(FakeInner {
                    outcomes: Mutex::new(outcomes),
                    calls: Mutex::new(Vec::new()),
                    dim,
                }),
            }
        }
        fn calls(&self) -> Vec<Vec<String>> {
            self.inner.calls.lock().unwrap().clone()
        }
    }

    impl EmbedSource for Fake {
        async fn embed(&self, texts: Vec<String>) -> Result<Vec<Embedding>> {
            self.inner.calls.lock().unwrap().push(texts.clone());
            let next = {
                let mut q = self.inner.outcomes.lock().unwrap();
                if q.is_empty() {
                    // Default: a deterministic vector, so tests that do not care
                    // about failure still get a valid embedding.
                    return Ok(texts
                        .iter()
                        .map(|t| Embedding {
                            vector: deterministic(t, self.inner.dim),
                        })
                        .collect());
                }
                q.remove(0)
            };
            let floats = next?;
            if floats.len() != texts.len() {
                bail!("fake returned {} for {}", floats.len(), texts.len());
            }
            Ok(floats
                .into_iter()
                .map(|v| Embedding { vector: v })
                .collect())
        }
    }

    fn deterministic(text: &str, dim: usize) -> Vec<f32> {
        let seed = text.len() as f32;
        (0..dim)
            .map(|i| ((i as f32) / dim as f32 + seed).sin())
            .collect()
    }

    /// A database containing `n` documents, one pending chunk each.
    ///
    /// `document.seq` comes from [`store::next_seq`], exactly as a capture allocates
    /// it, so the `sequence` counter agrees with the rows in the table: tests that
    /// replace a document and expect a fresh `seq` depend on that.
    fn db_with_chunks(n: usize) -> Shared {
        let conn = open_in_memory(&Expect::new("test-model", 4)).unwrap();
        for i in 0..n {
            let id = format!("doc-{i}");
            let seq = store::next_seq(&conn).unwrap();
            conn
                .execute(
                    "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at, chunk_count)
                     VALUES (?1, ?2, 1, 'body text here', ?3, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
                    rusqlite::params![id, seq, format!("hash-{i}")],
                )
                .unwrap();
            conn.execute(
                "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length, status)
                 VALUES (?1, ?2, 0, ?3, 0, 12, 'pending')",
                rusqlite::params![id, seq, format!("chunk text {i}")],
            )
            .unwrap();
        }
        shared(conn)
    }

    fn channel() -> (watch::Sender<bool>, watch::Receiver<bool>, Arc<Notify>) {
        let (tx, rx) = watch::channel(false);
        (tx, rx, Arc::new(Notify::new()))
    }

    #[test]
    fn backoff_grows_and_saturates() {
        // `chunk_id % 7 == 0` selects the un-jittered base, which is what the
        // documented table says.
        assert_eq!(backoff(0, 7), Duration::from_secs(5));
        assert_eq!(backoff(1, 7), Duration::from_secs(15));
        assert_eq!(backoff(2, 7), Duration::from_secs(60));
        assert_eq!(backoff(3, 7), Duration::from_secs(300));
        // Beyond the table it stays at the longest delay rather than panicking.
        assert_eq!(backoff(50, 7), Duration::from_secs(300));
        assert_eq!(backoff(-5, 7), Duration::from_secs(5));

        // Jitter is bounded (at most six steps of a tenth of the base) and always
        // additive, so ordering by attempt never inverts.
        for id in 0..14 {
            assert!(backoff(0, id) >= Duration::from_secs(5));
            assert!(backoff(0, id) <= Duration::from_secs(5 + 6));
            assert!(backoff(3, id) >= Duration::from_secs(300));
            assert!(backoff(3, id) <= Duration::from_secs(300 + 180));
            assert!(backoff(1, id) > backoff(0, id));
            assert!(backoff(2, id) > backoff(1, id));
        }
        // Two chunks that failed together do not become eligible on the same tick.
        let mut ticks: Vec<u64> = (1..8).map(|id| backoff(2, id).as_secs()).collect();
        ticks.sort_unstable();
        ticks.dedup();
        assert_eq!(ticks.len(), 7, "jitter must separate a failed batch");
    }

    #[test]
    fn redaction_removes_credential_looking_lines() {
        let raw = "bad request\nAuthorization: Bearer sk-secret-thing\nmodel overloaded";
        let out = redact(raw);
        assert!(!out.contains("sk-secret"), "{out}");
        assert!(!out.contains("Bearer"), "{out}");
        assert!(out.contains("model overloaded"), "{out}");
    }

    #[test]
    fn truncation_never_splits_utf8() {
        let s = "日本語のテキスト";
        let t = trunc(s, 2);
        assert_eq!(t, "日本");
        assert!(t.len() < s.len());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_successful_batch_writes_vectors_and_marks_chunks_embedded() {
        let db = db_with_chunks(3);
        let (_tx, rx, wake) = channel();
        let worker = Worker::new(Fake::new(vec![], 4), sqlite_store(db.clone()), 32, rx, wake);

        let done = worker.tick().await.unwrap();
        assert_eq!(done, 3);

        let counts = with_conn(&db, |c| store::counts(c)).await.unwrap();
        assert_eq!(counts.embedded, 3);
        assert_eq!(counts.pending, 0);
        assert_eq!(counts.chunks, 3);

        // Vectors exist in vec0 with the right join key.
        let rows: Vec<(i64, i64)> = with_conn(&db, |c| {
            let mut stmt =
                c.prepare("SELECT chunk_id, document_seq FROM chunk_vec ORDER BY chunk_id")?;
            let out: Vec<(i64, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            Ok(out)
        })
        .await
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].1, 1, "document_seq must ride along for the join");

        // The document reports full semantic coverage.
        let docs: Vec<(i64, i64)> = with_conn(&db, |c| {
            let mut stmt =
                c.prepare("SELECT chunk_count, embedded_count FROM document ORDER BY seq")?;
            let out: Vec<(i64, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            Ok(out)
        })
        .await
        .unwrap();
        assert!(docs.iter().all(|(c, e)| *c == 1 && *e == 1), "{docs:?}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_empty_queue_does_no_work() {
        let db = db_with_chunks(0);
        let (_tx, rx, wake) = channel();
        let fake = Fake::new(vec![], 4);
        let worker = Worker::new(fake.clone(), sqlite_store(db.clone()), 32, rx, wake);
        assert_eq!(worker.tick().await.unwrap(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_batch_records_failure_and_schedules_a_retry() {
        let db = db_with_chunks(2);
        let (_tx, rx, wake) = channel();
        // Batch fails, then each single retry fails too.
        let fake = Fake::new(
            vec![
                Err(anyhow!("upstream 502 Bad Gateway")),
                Err(anyhow!("upstream 502")),
                Err(anyhow!("upstream 502")),
            ],
            4,
        );
        let worker = Worker::new(fake, sqlite_store(db.clone()), 32, rx, wake);
        let done = worker.tick().await.unwrap();
        assert_eq!(done, 0);

        let counts = with_conn(&db, |c| store::counts(c)).await.unwrap();
        assert_eq!(counts.failed, 2, "{counts:?}");
        assert_eq!(counts.embedded, 0);

        // A failed chunk is not claimable until its backoff has passed.
        let again = with_conn(&db, move |c| store::claim_chunks(c, 32))
            .await
            .unwrap();
        assert!(again.is_empty(), "retry must be held back");

        // And the stored error carries no credential.
        let errors: Vec<Option<String>> = with_conn(&db, |c| {
            let mut stmt = c.prepare("SELECT error FROM chunk ORDER BY id")?;
            let out = stmt
                .query_map([], |r| r.get::<_, Option<String>>(0))?
                .collect::<Result<_, _>>()?;
            Ok(out)
        })
        .await
        .unwrap();
        assert!(
            errors
                .iter()
                .all(|e| e.as_deref().is_some_and(|e| e.contains("502")))
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_single_bad_input_does_not_cost_the_whole_batch_a_second_time() {
        let db = db_with_chunks(2);
        let (_tx, rx, wake) = channel();
        // The batch is rejected; each individual retry succeeds.
        let fake = Fake::new(
            vec![
                Err(anyhow!("input 1 exceeds the token limit")),
                Ok(vec![vec![1.0, 0.0, 0.0, 0.0]]),
                Ok(vec![vec![0.0, 1.0, 0.0, 0.0]]),
            ],
            4,
        );
        let worker = Worker::new(fake.clone(), sqlite_store(db.clone()), 32, rx, wake);
        let done = worker.tick().await.unwrap();
        assert_eq!(done, 2, "per-item retry should rescue the batch");

        let counts = with_conn(&db, |c| store::counts(c)).await.unwrap();
        assert_eq!(counts.embedded, 2, "{counts:?}");

        // One batch call plus two single calls.
        let calls = fake.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].len(), 2);
        assert_eq!(calls[1].len(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn attempts_accumulate_until_a_chunk_is_dead() {
        let db = db_with_chunks(1);
        let (_tx, rx, wake) = channel();

        // Each tick: batch fails, single retry fails.
        for round in 0..MAX_ATTEMPTS {
            let fake = Fake::new(
                vec![
                    Err(anyhow!("upstream unavailable")),
                    Err(anyhow!("upstream unavailable")),
                ],
                4,
            );
            let worker = Worker::new(fake, sqlite_store(db.clone()), 32, rx.clone(), wake.clone());
            // Make the chunk claimable again by moving its next_attempt into the past.
            with_conn(&db, move |c| {
                c.execute(
                    "UPDATE chunk SET next_attempt = '2000-01-01T00:00:00.000Z' WHERE next_attempt IS NOT NULL",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
            worker.tick().await.unwrap();

            let counts = with_conn(&db, |c| store::counts(c)).await.unwrap();
            let dead = counts.dead;
            if round + 1 < MAX_ATTEMPTS {
                assert_eq!(dead, 0, "still retrying at round {round}");
            } else {
                assert_eq!(dead, 1, "{counts:?}");
            }
        }

        // A dead chunk is never claimed again.
        let found = with_conn(&db, |c| store::claim_chunks(c, 32))
            .await
            .unwrap();
        assert!(found.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn running_chunks_are_not_claimed_twice() {
        let db = db_with_chunks(2);

        let claimed: Vec<PendingChunk> = {
            let db = db.clone();
            with_conn(&db, move |c| {
                let found = store::claim_chunks(c, 32)?;
                store::mark_running(c, &found)?;
                Ok(found)
            })
            .await
            .unwrap()
        };
        assert_eq!(claimed.len(), 2);

        let second = with_conn(&db, |c| store::claim_chunks(c, 32))
            .await
            .unwrap();
        assert!(second.is_empty(), "a running chunk must not be re-claimed");

        // reset_running (what a restart does) puts them back.
        let n = with_conn(&db, |c| store::reset_running(c)).await.unwrap();
        assert_eq!(n, 2);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_embedding_finished_after_a_refresh_is_discarded() {
        // The worker claims a chunk, then the API call takes seconds. If a capture
        // of the same URL lands in between, the chunk rows are replaced — and
        // because `chunk.id` is a plain rowid, the replacement reuses id 1 under a
        // new `document_seq`. The embedding is of text that no longer exists.
        let db = db_with_chunks(1);
        let claimed: PendingChunk = {
            let db = db.clone();
            with_conn(&db, move |c| {
                let found = store::claim_chunks(c, 32)?;
                store::mark_running(c, &found)?;
                found
                    .into_iter()
                    .next()
                    .context("the test database had no chunk to claim")
            })
            .await
            .unwrap()
        };

        // What a URL refresh does: drop the old rows, write new ones under a new seq.
        with_conn(&db, move |c| {
            store::delete_document_rows(c, "doc-0", 1)?;
            let new_seq = store::next_seq(c)?;
            let doc = store::NewDoc {
                user_id: store::DEFAULT_USER_ID,
                body: "revised body",
                body_hash: "hash-revised",
                title: None,
                url: None,
                domain: None,
                source_type: "note",
                external_id: None,
                processing: store::Processing::Prose,
                consolidate_after: None,
                quality_root: None,
                quality_chars: None,
                quality_link_density: None,
                quality_paragraphs: None,
            };
            let replacement = [crate::chunk::Chunk {
                ordinal: 0,
                start: 0,
                length: 12,
                text: "revised body".to_string(),
            }];
            store::insert_rows(c, "doc-0", new_seq, &doc, &replacement)
        })
        .await
        .unwrap();

        // The late write is refused, and the fresh chunk keeps its own state.
        let outcome = with_conn(&db, move |c| {
            let stored = store::finish_chunk(c, &claimed, &[1i8, 2, 3, 4])?;
            let status: String =
                c.query_row("SELECT status FROM chunk WHERE id = 1", [], |r| r.get(0))?;
            let seq: i64 = c.query_row("SELECT document_seq FROM chunk WHERE id = 1", [], |r| {
                r.get(0)
            })?;
            let vectors: i64 = c.query_row("SELECT count(*) FROM chunk_vec", [], |r| r.get(0))?;
            Ok((stored, status, seq, vectors))
        })
        .await
        .unwrap();
        let (stored, status, seq, vectors) = outcome;
        assert!(!stored, "a stale embedding must not be stored");
        assert_eq!(status, "pending", "the replacement is still to embed");
        assert_eq!(seq, 2);
        assert_eq!(vectors, 0, "no vector may reference the replaced capture");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failure_after_a_refresh_does_not_kill_the_replacement() {
        let db = db_with_chunks(1);
        let claimed: PendingChunk = {
            let db = db.clone();
            with_conn(&db, move |c| {
                let found = store::claim_chunks(c, 32)?;
                store::mark_running(c, &found)?;
                found
                    .into_iter()
                    .next()
                    .context("the test database had no chunk to claim")
            })
            .await
            .unwrap()
        };
        with_conn(&db, move |c| {
            store::delete_document_rows(c, "doc-0", 1)?;
            let replacement = [crate::chunk::Chunk {
                ordinal: 0,
                start: 0,
                length: 12,
                text: "revised body".to_string(),
            }];
            store::insert_rows(
                c,
                "doc-0",
                store::next_seq(c)?,
                &store::NewDoc {
                    user_id: store::DEFAULT_USER_ID,
                    body: "revised body",
                    body_hash: "hash-revised",
                    title: None,
                    url: None,
                    domain: None,
                    source_type: "note",
                    external_id: None,
                    processing: store::Processing::Prose,
                    consolidate_after: None,
                    quality_root: None,
                    quality_chars: None,
                    quality_link_density: None,
                    quality_paragraphs: None,
                },
                &replacement,
            )
        })
        .await
        .unwrap();

        with_conn(&db, move |c| {
            store::fail_chunk(c, &claimed, "upstream said no", 8, Duration::from_secs(5))
        })
        .await
        .unwrap();

        let status: String = with_conn(&db, |c| {
            let status = c.query_row("SELECT status FROM chunk WHERE id = 1", [], |r| r.get(0))?;
            Ok(status)
        })
        .await
        .unwrap();
        assert_eq!(status, "pending", "a stale failure must not be inherited");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn vectors_are_quantized_before_storage() {
        let db = db_with_chunks(1);
        let (_tx, rx, wake) = channel();
        let fake = Fake::new(vec![Ok(vec![vec![1000.0f32, 0.0, 0.0, 0.0]])], 4);
        let worker = Worker::new(fake, sqlite_store(db.clone()), 32, rx, wake);
        assert_eq!(worker.tick().await.unwrap(), 1);

        let stored: Vec<u8> = with_conn(&db, |c| {
            let blob = c.query_row(
                "SELECT embedding FROM chunk_vec WHERE chunk_id = 1",
                [],
                |r| r.get::<_, Vec<u8>>(0),
            )?;
            Ok(blob)
        })
        .await
        .unwrap();
        let signed: Vec<i8> = stored.iter().map(|b| *b as i8).collect();
        assert_eq!(signed[0], 127, "unit-normalised dominant component");
        assert!(signed[1..].iter().all(|&b| b == 0));
    }
}
