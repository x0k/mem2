//! Capture: validate a client-supplied text, resolve its identity, store it,
//! queue it for embedding.
//!
//! The server never fetches anything. A capture is the text the client already
//! extracted, plus optional metadata; `url` is stored for provenance and for the
//! `domain` filter, not as something to visit later. That keeps the process
//! network-quiet apart from the embeddings endpoint, and means a capture cannot be
//! used to make this box fetch arbitrary URLs.
//!
//! Identity runs in this order:
//!
//! 1. `Idempotency-Key` — a retried POST must replay the original answer, not
//!    create a second memory.
//! 2. `external_id` — a non-empty client key is the document's identity, and a
//!    capture under the same key updates that document in place.
//! 3. `body_hash` — with no key, the same text twice is one memory
//!    (content-addressed). A changed body becomes a new document.
//!
//! `url` is provenance only. It never decides where a write lands; participating
//! clients send their own canonical URL as `external_id` when they want page
//! identity.

use crate::chunk::{self, Chunk};
use crate::config::Config;
use crate::store::{self, CaptureInput, CaptureResult, MatchedBy, Processing};
use crate::url;
use anyhow::{Context as _, Result, bail};
use rusqlite::Connection;
use sha2::{Digest as _, Sha256};

/// Longest idempotency key accepted. Long enough for a UUID or a client-derived
/// slug, short enough that a hostile client cannot grow the table for free.
pub const MAX_IDEMPOTENCY_KEY_CHARS: usize = 200;

/// Longest `external_id` accepted, in bytes. URLs are the common client key and
/// can be long; the cap keeps btree index entries safe on both backends.
pub const MAX_EXTERNAL_ID_BYTES: usize = 2048;

/// Document kinds are a closed set, so the `source_type` filter is a filter and
/// not a free-text field a client can spray.
pub const SOURCE_TYPES: [&str; 5] = ["note", "web", "video", "document", "other"];

/// A capture request, from the JSON body plus the `Idempotency-Key` header.
#[derive(Debug, Clone)]
pub struct Request {
    pub body: String,
    pub title: Option<String>,
    pub url: Option<String>,
    pub source_type: Option<String>,
    pub external_id: Option<String>,
    pub processing: Option<String>,
    pub idempotency_key: Option<String>,
    pub quality: Option<store::CaptureQuality>,
}

impl Request {
    /// The wire shape plus the header-derived key.
    pub fn from_capture_input(input: &CaptureInput) -> Self {
        Self {
            body: input.body.clone(),
            title: input.title.clone(),
            url: input.url.clone(),
            source_type: input.source_type.clone(),
            external_id: input.external_id.clone(),
            processing: input
                .processing
                .map(|processing| processing.as_str().to_string()),
            idempotency_key: input.idempotency_key.clone(),
            quality: input.quality.clone(),
        }
    }
}

/// Validation and normalization, with the configured byte ceiling.
///
/// Returns the stored body (prose normalized, verbatim byte for byte), the
/// provenance URL, the domain key and the resolved identity. Anything unusable is
/// a `CaptureError`, which the HTTP layer turns into a 400 with a message that
/// says what to send.
pub fn prepare(cfg: &Config, req: &Request) -> Result<Prepared> {
    let processing = match req.processing.as_deref() {
        None | Some("") => Processing::Prose,
        Some(raw) => Processing::parse(raw).ok_or_else(|| CaptureError::BadProcessing {
            given: raw.to_string(),
        })?,
    };

    // Prose is normalized so whitespace-only differences collapse into one
    // memory. Verbatim keeps the bytes exactly: it exists for configs and other
    // payloads where a changed space changes the meaning.
    let body = match processing {
        Processing::Prose => chunk::normalize_body(&req.body),
        Processing::Verbatim => req.body.clone(),
    };
    if body.trim().is_empty() {
        return Err(CaptureError::EmptyBody.into());
    }
    if body.len() > cfg.max_body_bytes {
        return Err(CaptureError::TooBig {
            bytes: body.len(),
            limit: cfg.max_body_bytes,
        }
        .into());
    }

    // Provenance only: keep what the client sent (trimmed) and derive the domain
    // filter when it parses. No canonicalisation, no identity.
    let url = req
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string);
    let domain = url.as_deref().and_then(url::domain_of);

    let source_type = match req.source_type.as_deref() {
        None | Some("") => "note".to_string(),
        Some(raw) => {
            let v = raw.trim().to_ascii_lowercase();
            if !SOURCE_TYPES.contains(&v.as_str()) {
                return Err(CaptureError::BadSourceType {
                    given: v,
                    allowed: SOURCE_TYPES,
                }
                .into());
            }
            v
        }
    };

    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| t.chars().take(500).collect());

    // The key is stored verbatim: it is an opaque identifier, and normalizing it
    // would silently merge two different clients' retries.
    let idempotency_key = req
        .idempotency_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| {
            if k.chars().count() > MAX_IDEMPOTENCY_KEY_CHARS {
                Err(CaptureError::IdempotencyKeyTooLong)
            } else {
                Ok(k.to_string())
            }
        })
        .transpose()?;

    // Empty means "no key": the capture is content-addressed by its hash.
    let external_id = req
        .external_id
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| {
            if k.len() > MAX_EXTERNAL_ID_BYTES {
                Err(CaptureError::ExternalIdTooLong)
            } else {
                Ok(k.to_string())
            }
        })
        .transpose()?;

    // A verbatim body must be keyed: otherwise it would share the content-hash
    // namespace with prose, where the same text stored both ways is ambiguous.
    if processing == Processing::Verbatim && external_id.is_none() {
        return Err(CaptureError::VerbatimNeedsExternalId.into());
    }

    // The client's readability numbers are context for the retention policy,
    // not a decision, so they are normalized rather than trusted: a density
    // outside [0, 1] is a client bug worth naming, counts saturate at i64,
    // and the root label is capped like the title.
    let quality = req.quality.clone().unwrap_or_default();
    if let Some(density) = quality.link_density {
        if !density.is_finite() || !(0.0..=1.0).contains(&density) {
            return Err(CaptureError::BadQuality.into());
        }
    }
    let quality_chars = quality.chars.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
    let quality_paragraphs = quality
        .paragraphs
        .map(|n| i64::try_from(n).unwrap_or(i64::MAX));
    let quality_root = quality
        .root
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| r.chars().take(32).collect::<String>());

    Ok(Prepared {
        body_hash: body_hash(&body),
        body,
        title,
        url,
        domain,
        source_type,
        external_id,
        processing,
        idempotency_key,
        quality_root,
        quality_chars,
        quality_link_density: quality.link_density,
        quality_paragraphs,
    })
}

/// A capture that has been validated and hashed but not yet written.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub body: String,
    pub body_hash: String,
    pub title: Option<String>,
    pub url: Option<String>,
    pub domain: Option<String>,
    pub source_type: String,
    pub external_id: Option<String>,
    pub processing: Processing,
    pub idempotency_key: Option<String>,
    /// The capture's readability numbers, normalized.
    pub quality_root: Option<String>,
    pub quality_chars: Option<i64>,
    pub quality_link_density: Option<f64>,
    pub quality_paragraphs: Option<i64>,
}

impl Prepared {
    fn doc<'a>(&'a self, user_id: i64, consolidate_after: Option<&'a str>) -> store::NewDoc<'a> {
        store::NewDoc {
            user_id,
            body: &self.body,
            body_hash: &self.body_hash,
            title: self.title.as_deref(),
            url: self.url.as_deref(),
            domain: self.domain.as_deref(),
            source_type: &self.source_type,
            external_id: self.external_id.as_deref(),
            processing: self.processing,
            consolidate_after,
            quality_root: self.quality_root.as_deref(),
            quality_chars: self.quality_chars,
            quality_link_density: self.quality_link_density,
            quality_paragraphs: self.quality_paragraphs,
        }
    }

    /// The chunks this capture produces. Verbatim derives nothing, so it has no
    /// chunks and therefore no embeddings and no semantic-search surface.
    pub fn chunks(&self, cfg: &Config) -> Result<Vec<Chunk>> {
        match self.processing {
            Processing::Prose => plan_chunks(&self.body, cfg),
            Processing::Verbatim => Ok(Vec::new()),
        }
    }

    /// Stored word count. Verbatim is not prose, so counting words would imply an
    /// index that does not exist.
    pub fn word_count(&self) -> usize {
        match self.processing {
            Processing::Prose => chunk::word_count(&self.body),
            Processing::Verbatim => 0,
        }
    }
}

/// sha256 of the stored body, lowercase hex.
///
/// For prose the caller normalizes first, which is what makes "the same page
/// captured twice from different scrape settings" one memory: raw HTML-to-text
/// differences are almost always whitespace differences. Verbatim hashes the exact
/// bytes it stores.
pub fn body_hash(body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    hex::encode(hasher.finalize())
}

/// Runs one capture on the shared connection.
///
/// `IMMEDIATE` transaction: the whole flow is read-then-write (find, then insert),
/// and a deferred transaction would already have taken a read snapshot when it
/// tries to upgrade to a write, which is exactly how SQLITE_BUSY shows up under a
/// busy embedder. Taking the write lock first trades a little throughput for not
/// failing at all.
pub fn capture(
    db: &mut Connection,
    cfg: &Config,
    user_id: i64,
    prepared: &Prepared,
) -> Result<CaptureOutcome> {
    let tx = db.transaction().context("begin capture transaction")?;
    // Every real encounter marks the row due for review; a duplicate or refresh
    // below re-opens it, while an idempotent replay does not, because a retried
    // POST is one encounter, not two. The graph decides what happens next for
    // prose; verbatim captures are closed by the worker without the graph.
    let consolidate_after = crate::time::now_iso();

    // 1. Idempotency first: a replay must be cheap and exact, and it must not
    //    depend on whether the content also happens to match something else.
    if let Some(key) = prepared.idempotency_key.as_deref() {
        if let Some(hit) = store::find_idempotent(&tx, user_id, key)? {
            let mut result = match hit.result {
                Some(result) => result,
                None => stored_result(&tx, user_id, &hit.document_id, MatchedBy::IdempotencyKey)?,
            };
            // The document was originally created some other way, but this request
            // was answered from the key alone — which is what `matched_by` describes.
            result.matched_by = MatchedBy::IdempotencyKey;
            tx.commit().context("commit idempotent replay")?;
            return Ok(CaptureOutcome {
                result,
                chunks: Vec::new(),
            });
        }
    }

    // 2. A keyed capture owns exactly one document. Same key, same body means a
    //    duplicate; same key, new body refreshes that row in place. Keyed captures
    //    never consult the content hash, so two keys may hold identical text.
    if let Some(external_id) = prepared.external_id.as_deref() {
        if let Some((id, seq, stored_hash)) = store::find_by_external_id(&tx, user_id, external_id)?
        {
            if stored_hash == prepared.body_hash {
                store::mark_seen(
                    &tx,
                    &id,
                    &consolidate_after,
                    prepared.quality_root.as_deref(),
                    prepared.quality_chars,
                    prepared.quality_link_density,
                    prepared.quality_paragraphs,
                )?;
                let result = stored_result(&tx, user_id, &id, MatchedBy::ExternalId)?;
                finish_idempotency(&tx, user_id, prepared, &result)?;
                tx.commit().context("commit keyed duplicate")?;
                return Ok(CaptureOutcome {
                    result,
                    chunks: Vec::new(),
                });
            }

            let chunks = prepared.chunks(cfg)?;
            // The replacement owns a new `seq`, so everything the previous capture
            // wrote under the old one — the FTS row, the chunk rows, their vectors —
            // is dropped here rather than re-keyed: a stale vector would answer
            // queries from text the document no longer contains. `refresh_embedded_count`
            // does not need to run: it counts `chunk` rows, all of which are gone.
            store::delete_document_rows(&tx, &id, seq)?;
            let new_seq = store::next_seq(&tx)?;
            store::insert_rows(
                &tx,
                &id,
                new_seq,
                &prepared.doc(user_id, Some(&consolidate_after)),
                &chunks,
            )?;

            let result = CaptureResult {
                id: id.clone(),
                seq: new_seq,
                status: "updated".into(),
                chunk_count: chunks.len(),
                word_count: prepared.word_count(),
                duplicate: false,
                matched_by: MatchedBy::ExternalId,
                embedded: chunks.is_empty(),
            };
            finish_idempotency(&tx, user_id, prepared, &result)?;
            tx.commit().context("commit keyed update")?;
            tracing::info!(id = %id, seq = new_seq, chunks = chunks.len(), "document updated");
            return Ok(CaptureOutcome { result, chunks });
        }
    }

    // 3. No key: the body hash is the identity. This namespace only ever contains
    //    unkeyed captures, so it cannot collide with a keyed document.
    if prepared.external_id.is_none() {
        if let Some((id, _seq)) = store::find_by_hash(&tx, user_id, &prepared.body_hash)? {
            store::mark_seen(
                &tx,
                &id,
                &consolidate_after,
                prepared.quality_root.as_deref(),
                prepared.quality_chars,
                prepared.quality_link_density,
                prepared.quality_paragraphs,
            )?;
            let result = stored_result(&tx, user_id, &id, MatchedBy::ContentHash)?;
            finish_idempotency(&tx, user_id, prepared, &result)?;
            tx.commit().context("commit duplicate capture")?;
            return Ok(CaptureOutcome {
                result,
                chunks: Vec::new(),
            });
        }
    }

    // 4. New memory.
    let chunks = prepared.chunks(cfg)?;
    let id = uuid::Uuid::now_v7().to_string();
    let seq = store::next_seq(&tx)?;
    store::insert_rows(
        &tx,
        &id,
        seq,
        &prepared.doc(user_id, Some(&consolidate_after)),
        &chunks,
    )?;

    let result = CaptureResult {
        id: id.clone(),
        seq,
        status: "created".into(),
        chunk_count: chunks.len(),
        word_count: prepared.word_count(),
        duplicate: false,
        matched_by: MatchedBy::None,
        embedded: chunks.is_empty(),
    };
    finish_idempotency(&tx, user_id, prepared, &result)?;
    tx.commit().context("commit new document")?;
    tracing::info!(id = %id, seq, chunks = chunks.len(), "document captured");
    Ok(CaptureOutcome { result, chunks })
}

pub struct CaptureOutcome {
    pub result: CaptureResult,
    /// Chunks that now need embedding. Empty for a replay or a duplicate.
    pub chunks: Vec<Chunk>,
}

/// The chunk plan for one body, using the configured geometry.
pub fn plan_chunks(body: &str, cfg: &Config) -> Result<Vec<Chunk>> {
    let chunks = chunk::chunk(body, cfg.chunk_target, cfg.chunk_overlap);
    if chunks.is_empty() {
        // `prepare` guarantees a non-empty body, so this is a bug in the chunker
        // rather than bad input, and it must not pass silently: an unchunked
        // document is invisible to semantic search.
        tracing::error!(chars = body.chars().count(), "chunker produced no chunks");
        bail!("internal error: body produced no chunks");
    }
    Ok(chunks)
}

/// Writes the idempotency record inside the same transaction as the document, so
/// a crash cannot leave a key pointing at a document that does not exist.
fn finish_idempotency(
    tx: &Connection,
    user_id: i64,
    prepared: &Prepared,
    result: &CaptureResult,
) -> Result<()> {
    if let Some(key) = prepared.idempotency_key.as_deref() {
        store::record_idempotency(tx, user_id, key, result)?;
    }
    Ok(())
}

/// Builds the response for a document that already exists, from the stored row
/// rather than the request. A keyed duplicate can arrive with a different
/// `processing` for the same bytes; reporting the stored counts keeps the answer
/// consistent with what `/documents` will show.
fn stored_result(
    conn: &Connection,
    user_id: i64,
    id: &str,
    matched_by: MatchedBy,
) -> Result<CaptureResult> {
    let doc = store::get_document(conn, user_id, id)?
        .ok_or_else(|| anyhow::anyhow!("capture refers to missing document {id}"))?;
    Ok(CaptureResult {
        id: doc.id,
        seq: doc.seq,
        status: "duplicate".into(),
        chunk_count: doc.chunk_count as usize,
        word_count: doc.word_count as usize,
        duplicate: true,
        matched_by,
        embedded: doc.embedded,
    })
}

/// Validation errors, so the HTTP layer can answer 400 with something actionable
/// instead of a generic parse failure.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("body is empty: send the captured text, not an empty string")]
    EmptyBody,
    #[error("body is {bytes} bytes, over the limit of {limit} bytes (MEM2_MAX_BODY_BYTES)")]
    TooBig { bytes: usize, limit: usize },
    #[error("processing {given:?} is not one of: prose, verbatim")]
    BadProcessing { given: String },
    #[error("source_type {given:?} is not one of: {}", allowed.join(", "))]
    BadSourceType {
        given: String,
        allowed: [&'static str; 5],
    },
    #[error("idempotency key is longer than {MAX_IDEMPOTENCY_KEY_CHARS} characters")]
    IdempotencyKeyTooLong,
    #[error("external_id is longer than {MAX_EXTERNAL_ID_BYTES} bytes")]
    ExternalIdTooLong,
    #[error("processing verbatim requires a non-empty external_id")]
    VerbatimNeedsExternalId,
    #[error("quality link_density must be a finite number between 0 and 1")]
    BadQuality,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Expect;
    use crate::sqlite::open_in_memory;
    use crate::store::DEFAULT_USER_ID;

    fn cfg() -> Config {
        Config::from_lookup(|k| (k == "MEM2_TOKEN").then(|| "test-token-value-1234".to_string()))
            .unwrap()
    }

    /// Tests in this module drive the storage layer directly: one plain
    /// in-memory connection, no `Shared` wrapper, no runtime.
    fn db() -> Connection {
        open_in_memory(&Expect::new("bge-m3", 4)).unwrap()
    }

    fn req(body: &str) -> Request {
        Request {
            body: body.to_string(),
            title: None,
            url: None,
            source_type: None,
            external_id: None,
            processing: None,
            idempotency_key: None,
            quality: None,
        }
    }

    fn capture_one(conn: &mut Connection, r: &Request) -> CaptureResult {
        let cfg = cfg();
        let prepared = prepare(&cfg, r).unwrap();
        capture(conn, &cfg, DEFAULT_USER_ID, &prepared)
            .unwrap()
            .result
    }

    #[test]
    fn a_new_capture_creates_a_document_and_a_chunk() {
        let mut conn = db();
        let result = capture_one(
            &mut conn,
            &Request {
                body: "A brushless DC motor has no brushes: the rotor is a permanent magnet."
                    .into(),
                title: Some("Brushless motors".into()),
                url: Some("https://example.org/brushless".into()),
                source_type: Some("web".into()),
                external_id: None,
                processing: None,
                idempotency_key: None,
                quality: None,
            },
        );
        assert_eq!(result.status, "created");
        assert_eq!(result.matched_by, MatchedBy::None);
        assert_eq!(result.chunk_count, 1);
        assert!(result.word_count > 5);
        assert!(!result.duplicate);
        assert!(!result.embedded, "nothing is embedded at capture time");

        let stored = store::get_document(&conn, DEFAULT_USER_ID, &result.id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.domain.as_deref(), Some("example.org"));
        assert_eq!(stored.source_type, "web");
        assert_eq!(stored.title.as_deref(), Some("Brushless motors"));

        // Exactly one pending chunk, holding the whole short body.
        let chunks: Vec<(i64, String, String)> = {
            let mut stmt = conn
                .prepare("SELECT ordinal, text, status FROM chunk WHERE document_id = ?1")
                .unwrap();
            stmt.query_map([&result.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|x| x.unwrap())
                .collect()
        };
        assert_eq!(chunks.len(), 1);
        assert_eq!(
            chunks[0].1,
            "A brushless DC motor has no brushes: the rotor is a permanent magnet."
        );
        assert_eq!(chunks[0].2, "pending");
    }

    #[test]
    fn whitespace_differences_do_not_create_a_second_memory() {
        // Runs of spaces, tabs, soft wraps and extra blank lines all normalize to
        // the same body, so the second capture is a duplicate of the first.
        let mut conn = db();
        let a = capture_one(&mut conn, &req("the   quick\n\n brown  fox"));
        let b = capture_one(&mut conn, &req("the quick\n\n\n\tbrown fox \n"));
        assert_eq!(a.id, b.id, "same text, different whitespace");
        assert_eq!(b.status, "duplicate");
        assert_eq!(b.matched_by, MatchedBy::ContentHash);
        assert!(b.duplicate);

        let n: i64 = conn
            .query_row("SELECT count(*) FROM document", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn an_idempotency_key_replays_the_original_id() {
        let mut conn = db();
        let first = capture_one(
            &mut conn,
            &Request {
                idempotency_key: Some("key-1".into()),
                ..req("capture once, retried twice")
            },
        );
        let second = capture_one(
            &mut conn,
            &Request {
                idempotency_key: Some("key-1".into()),
                // A retried POST that lost the body must still be answerable from
                // the recorded response.
                ..req("totally different body text")
            },
        );
        assert_eq!(first.id, second.id);
        assert_eq!(second.chunk_count, first.chunk_count);
        assert_eq!(second.matched_by, MatchedBy::IdempotencyKey);

        let n: i64 = conn
            .query_row("SELECT count(*) FROM document", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_different_idempotency_key_is_a_different_capture() {
        let mut conn = db();
        let a = capture_one(
            &mut conn,
            &Request {
                idempotency_key: Some("key-a".into()),
                ..req("first capture")
            },
        );
        // Same text, new key: content dedupe still catches it, so this is a
        // duplicate rather than a second document.
        let b = capture_one(
            &mut conn,
            &Request {
                idempotency_key: Some("key-b".into()),
                ..req("first capture")
            },
        );
        assert_eq!(a.id, b.id);
        assert_eq!(b.status, "duplicate");
    }

    #[test]
    fn a_keyed_capture_does_not_dedupe_into_an_unkeyed_document() {
        let mut conn = db();
        let unkeyed = capture_one(&mut conn, &req("the same text"));
        let keyed = capture_one(
            &mut conn,
            &Request {
                external_id: Some("client:1".into()),
                ..req("the same text")
            },
        );
        assert_ne!(
            unkeyed.id, keyed.id,
            "keys and hashes are separate namespaces"
        );
        assert_eq!(keyed.status, "created");
        assert_eq!(keyed.matched_by, MatchedBy::None);

        // The keyless namespace still resolves to the unkeyed row, never the keyed one.
        let again = capture_one(&mut conn, &req("the same text"));
        assert_eq!(again.id, unkeyed.id);
        assert_eq!(again.status, "duplicate");
    }

    #[test]
    fn the_same_key_and_body_is_a_duplicate() {
        let mut conn = db();
        let first = capture_one(
            &mut conn,
            &Request {
                external_id: Some("client:2".into()),
                ..req("stable configuration")
            },
        );
        let second = capture_one(
            &mut conn,
            &Request {
                external_id: Some("client:2".into()),
                ..req("stable configuration")
            },
        );
        assert_eq!(first.id, second.id);
        assert_eq!(second.status, "duplicate");
        assert_eq!(second.matched_by, MatchedBy::ExternalId);
        assert_eq!(second.seq, first.seq);
    }

    #[test]
    fn verbatim_stores_exact_bytes_and_derives_no_index() {
        let mut conn = db();
        let body = "{\n  \"theme\":   \"dark\",\n  \"sync\": true\n}\n";
        let result = capture_one(
            &mut conn,
            &Request {
                body: body.into(),
                url: Some("chrome-extension://abc/options.html".into()),
                external_id: Some("mem2-extension/settings".into()),
                processing: Some("verbatim".into()),
                ..req_default()
            },
        );
        assert_eq!(result.status, "created");
        assert_eq!(result.chunk_count, 0);
        assert_eq!(result.word_count, 0);
        assert!(result.embedded, "0 of 0 chunks is vacuously embedded");

        let doc = store::get_document(&conn, DEFAULT_USER_ID, &result.id)
            .unwrap()
            .unwrap();
        assert_eq!(
            doc.body.as_deref(),
            Some(body),
            "verbatim must not be normalized"
        );
        assert_eq!(
            doc.url.as_deref(),
            Some("chrome-extension://abc/options.html")
        );
        assert_eq!(doc.domain, None);

        let fts: i64 = conn
            .query_row("SELECT count(*) FROM document_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fts, 0, "verbatim must not enter full-text search");
        let chunks: i64 = conn
            .query_row("SELECT count(*) FROM chunk", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chunks, 0, "verbatim must not be embedded");
        let summary_state: String = conn
            .query_row(
                "SELECT status FROM document_job
                 WHERE document_id = ?1 AND kind = 'summary'",
                [&result.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(summary_state, "skipped");
    }

    #[test]
    fn switching_a_keyed_document_to_verbatim_drops_the_old_index() {
        let mut conn = db();
        let prose = capture_one(
            &mut conn,
            &Request {
                external_id: Some("client:3".into()),
                ..req("text that was once indexed")
            },
        );
        assert_eq!(prose.chunk_count, 1);

        let verbatim = capture_one(
            &mut conn,
            &Request {
                external_id: Some("client:3".into()),
                processing: Some("verbatim".into()),
                ..req("{\"now\":\"verbatim\"}")
            },
        );
        assert_eq!(verbatim.id, prose.id);
        assert_eq!(verbatim.status, "updated");
        assert_eq!(verbatim.chunk_count, 0);

        let fts: i64 = conn
            .query_row("SELECT count(*) FROM document_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fts, 0);
        let chunks: i64 = conn
            .query_row("SELECT count(*) FROM chunk", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chunks, 0);
        let summary_state: String = conn
            .query_row(
                "SELECT status FROM document_job
                 WHERE document_id = ?1 AND kind = 'summary'",
                [&verbatim.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(summary_state, "skipped");
    }

    #[test]
    fn a_url_is_provenance_only_and_does_not_merge_documents() {
        let mut conn = db();
        let first = capture_one(
            &mut conn,
            &Request {
                url: Some("https://example.org/same".into()),
                ..req("first body")
            },
        );
        let second = capture_one(
            &mut conn,
            &Request {
                url: Some("https://example.org/same".into()),
                ..req("second body")
            },
        );
        assert_ne!(first.id, second.id);
        assert_eq!(second.status, "created");
    }

    #[test]
    fn re_capturing_the_same_external_id_with_new_content_updates_in_place() {
        let mut conn = db();
        let first = capture_one(
            &mut conn,
            &Request {
                external_id: Some("page-1".into()),
                url: Some("https://example.org/post".into()),
                body: "the original text of the page".into(),
                ..req_default()
            },
        );
        let second = capture_one(
            &mut conn,
            &Request {
                external_id: Some("page-1".into()),
                url: Some("https://example.org/post#section-2".into()),
                body: "the updated text of the page, which is longer".into(),
                ..req_default()
            },
        );
        assert_eq!(first.id, second.id, "same key updates the same row");
        assert_eq!(second.status, "updated");
        assert_eq!(second.matched_by, MatchedBy::ExternalId);
        assert!(!second.duplicate);

        let doc = store::get_document(&conn, DEFAULT_USER_ID, &first.id)
            .unwrap()
            .unwrap();
        let body = doc.body.expect("a live document has a body");
        assert!(body.contains("updated text"));
        assert!(!body.contains("original text"));
        assert_eq!(doc.external_id.as_deref(), Some("page-1"));
        // Provenance is stored as sent; it is not canonicalised any more.
        assert_eq!(
            doc.url.as_deref(),
            Some("https://example.org/post#section-2")
        );
        assert_eq!(doc.domain.as_deref(), Some("example.org"));

        // One chunk set, not two: the old rows and their vectors are gone.
        let n: i64 = conn
            .query_row("SELECT count(*) FROM chunk", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let n: i64 = conn
            .query_row("SELECT count(*) FROM chunk_vec", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "old vectors must not survive an update");

        // And the FTS index points at the new text only.
        let hits: i64 = conn
            .query_row(
                "SELECT count(*) FROM document_fts WHERE document_fts MATCH 'original'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 0, "stale FTS row survived the update");
    }

    #[test]
    fn a_keyed_duplicate_reports_the_stored_counts() {
        let mut conn = db();
        let stored = capture_one(
            &mut conn,
            &Request {
                external_id: Some("cfg".into()),
                body: "alpha beta gamma".into(),
                processing: Some("verbatim".into()),
                ..req_default()
            },
        );
        assert_eq!(stored.status, "created");
        assert_eq!(stored.chunk_count, 0);
        assert_eq!(stored.word_count, 0);

        // Same key and bytes, but sent as prose. The mode change is not applied —
        // the document is still verbatim — so the answer must describe the stored
        // row, not the request. Without this, word_count would say 3 while the
        // document has none.
        let duplicate = capture_one(
            &mut conn,
            &Request {
                external_id: Some("cfg".into()),
                body: "alpha beta gamma".into(),
                processing: Some("prose".into()),
                ..req_default()
            },
        );
        assert_eq!(duplicate.id, stored.id);
        assert_eq!(duplicate.status, "duplicate");
        assert_eq!(duplicate.matched_by, MatchedBy::ExternalId);
        assert_eq!(duplicate.chunk_count, 0);
        assert_eq!(duplicate.word_count, 0);
        assert!(duplicate.embedded);
    }

    fn req_default() -> Request {
        Request {
            body: String::new(),
            title: None,
            url: None,
            source_type: None,
            external_id: None,
            processing: None,
            idempotency_key: None,
            quality: None,
        }
    }

    #[test]
    fn an_update_allocated_a_new_seq_and_moved_the_fts_rowid() {
        let mut conn = db();
        let first = capture_one(&mut conn, &req("first version"));
        let second = capture_one(
            &mut conn,
            &Request {
                external_id: Some("page-x".into()),
                url: Some("https://example.org/x".into()),
                body: "second version".into(),
                ..req_default()
            },
        );
        let refreshed = capture_one(
            &mut conn,
            &Request {
                external_id: Some("page-x".into()),
                url: Some("https://example.org/x".into()),
                body: "third version".into(),
                ..req_default()
            },
        );
        assert_eq!(second.id, refreshed.id);
        assert!(
            refreshed.seq > second.seq,
            "seq must move so the FTS row is new"
        );

        // No FTS row is left pointing at a stale document: the row written under
        // `second.seq` was deleted when that document moved to a new seq, and the
        // unrelated first capture keeps its own row.
        let rowids: Vec<i64> = {
            let mut stmt = conn
                .prepare("SELECT rowid FROM document_fts ORDER BY rowid")
                .unwrap();
            stmt.query_map([], |r| r.get::<_, i64>(0))
                .unwrap()
                .map(|x| x.unwrap())
                .collect()
        };
        assert_eq!(rowids, vec![first.seq, refreshed.seq], "{rowids:?}");

        // And `document.seq` itself moved to the new rowid: the FTS row, the chunk
        // rows and the document row all have to carry the same integer, because
        // search resolves candidates back to documents through `document.seq`.
        let stored = store::get_document(&conn, DEFAULT_USER_ID, &refreshed.id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.seq, refreshed.seq);
        let fts_document: Option<String> = conn
            .query_row(
                "SELECT document_id FROM document_fts WHERE rowid = ?1",
                [refreshed.seq],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap();
        assert_eq!(fts_document.as_deref(), Some(refreshed.id.as_str()));
        let chunks_at_new_seq: i64 = conn
            .query_row(
                "SELECT count(*) FROM chunk WHERE document_seq = ?1",
                [refreshed.seq],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(chunks_at_new_seq, refreshed.chunk_count as i64);
    }

    #[test]
    fn a_long_document_is_split_into_many_chunks() {
        let body = "word ".repeat(20_000);
        let mut conn = db();
        let result = capture_one(&mut conn, &req(&body));
        assert!(result.chunk_count > 5, "{}", result.chunk_count);
        assert!(result.chunk_count <= chunk::MAX_CHUNKS);

        let stored = store::get_document(&conn, DEFAULT_USER_ID, &result.id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.chunk_count as usize, result.chunk_count);

        // Consecutive chunks overlap, so a phrase that straddles a boundary is
        // still findable in full inside one chunk.
        let overlap: i64 = conn
            .query_row(
                "SELECT count(*) FROM chunk WHERE length(text) > ?1",
                [(chunk::TARGET_CHARS - chunk::OVERLAP_CHARS) as i64],
                |r| r.get(0),
            )
            .unwrap();
        assert!(overlap > 1, "{overlap}");
    }

    #[test]
    fn rejects_an_empty_body() {
        let err = prepare(&cfg(), &req("   \n\n  \t ")).unwrap_err();
        assert!(err.to_string().contains("body is empty"), "{err}");
    }

    #[test]
    fn rejects_an_oversized_body() {
        let body = "x".repeat(cfg().max_body_bytes + 1);
        let err = prepare(&cfg(), &req(&body)).unwrap_err();
        assert!(err.to_string().contains("over the limit"), "{err}");
    }

    #[test]
    fn a_non_web_url_is_kept_as_provenance_without_a_domain() {
        let prepared = prepare(
            &cfg(),
            &Request {
                url: Some("chrome-extension://abc/options.html".into()),
                ..req("text")
            },
        )
        .unwrap();
        assert_eq!(
            prepared.url.as_deref(),
            Some("chrome-extension://abc/options.html")
        );
        assert_eq!(prepared.domain, None);
    }

    #[test]
    fn rejects_an_unknown_processing_mode() {
        let err = prepare(
            &cfg(),
            &Request {
                processing: Some("html".into()),
                ..req("text")
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("prose, verbatim"), "{err}");
    }

    #[test]
    fn rejects_an_oversized_external_id() {
        let id = "x".repeat(MAX_EXTERNAL_ID_BYTES + 1);
        let err = prepare(
            &cfg(),
            &Request {
                external_id: Some(id),
                ..req("text")
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("2048"), "{err}");
    }

    #[test]
    fn verbatim_requires_an_external_id() {
        let err = prepare(
            &cfg(),
            &Request {
                processing: Some("verbatim".into()),
                ..req("text")
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("external_id"), "{err}");
    }

    #[test]
    fn rejects_an_unknown_source_type() {
        let err = prepare(
            &cfg(),
            &Request {
                source_type: Some("tweet".into()),
                ..req("text")
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("tweet"), "{err}");
        assert!(err.to_string().contains("note"), "{err}");
    }

    #[test]
    fn source_type_defaults_to_note_and_is_lowercased() {
        let prepared = prepare(
            &cfg(),
            &Request {
                source_type: Some("WEB".into()),
                ..req("text")
            },
        )
        .unwrap();
        assert_eq!(prepared.source_type, "web");

        let prepared = prepare(&cfg(), &req("text")).unwrap();
        assert_eq!(prepared.source_type, "note");
    }

    #[test]
    fn a_url_without_a_scheme_is_stored_verbatim_and_has_no_domain() {
        let prepared = prepare(
            &cfg(),
            &Request {
                url: Some("Docs.Example.com/post".into()),
                ..req("text")
            },
        )
        .unwrap();
        assert_eq!(prepared.url.as_deref(), Some("Docs.Example.com/post"));
        assert_eq!(prepared.domain, None);
    }

    #[test]
    fn titles_are_trimmed_and_capped() {
        let long = "t".repeat(2000);
        let prepared = prepare(
            &cfg(),
            &Request {
                title: Some(format!("  {long}  ")),
                ..req("text")
            },
        )
        .unwrap();
        let title = prepared.title.unwrap();
        assert_eq!(title.chars().count(), 500);
        assert!(!title.starts_with(' '));

        let prepared = prepare(
            &cfg(),
            &Request {
                title: Some("   ".into()),
                ..req("text")
            },
        )
        .unwrap();
        assert!(prepared.title.is_none());
    }

    #[test]
    fn an_overlong_idempotency_key_is_rejected() {
        let key = "k".repeat(MAX_IDEMPOTENCY_KEY_CHARS + 1);
        let err = prepare(
            &cfg(),
            &Request {
                idempotency_key: Some(key),
                ..req("text")
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("idempotency key"), "{err}");
    }

    #[test]
    fn body_hash_is_sha256_hex_of_the_normalized_body() {
        // printf 'a b' | sha256sum
        assert_eq!(
            body_hash("a b"),
            "c8687a08aa5d6ed2044328fa6a697ab8e96dc34291e8c2034ae8c38e6fcc6d65"
        );
        assert_eq!(body_hash("a b").len(), 64);
        assert_ne!(
            body_hash("a b"),
            body_hash("a  b"),
            "hashing is not normalizing"
        );
        assert_eq!(
            body_hash("a b"),
            body_hash(&chunk::normalize_body("  a\n b  ")),
            "whitespace-only differences must hash the same"
        );
    }

    #[test]
    fn capturing_then_deleting_then_re_capturing_start_a_fresh_seq() {
        let mut conn = db();
        let first = capture_one(
            &mut conn,
            &Request {
                url: Some("https://example.org/a".into()),
                body: "content".into(),
                ..req_default()
            },
        );
        store::delete_document(&conn, DEFAULT_USER_ID, &first.id, None).unwrap();
        let again = capture_one(
            &mut conn,
            &Request {
                url: Some("https://example.org/a".into()),
                body: "content".into(),
                ..req_default()
            },
        );
        assert_ne!(again.id, first.id);
        assert_eq!(again.status, "created");
        assert!(again.seq > first.seq, "seq is never reused");
    }

    #[test]
    fn two_users_with_the_same_url_hash_and_body_stay_isolated() {
        let mut conn = db();
        let alice = store::ensure_user(&conn, "forward-auth", "alice", "Alice").unwrap();
        let bob = store::ensure_user(&conn, "forward-auth", "bob", "Bob").unwrap();
        assert_ne!(alice.id, bob.id);

        let cfg = cfg();
        let shared = Request {
            body: "The same page captured by two people is two separate memories.".into(),
            title: Some("Shared".into()),
            url: Some("https://example.org/shared".into()),
            source_type: Some("web".into()),
            external_id: None,
            processing: None,
            idempotency_key: None,
            quality: None,
        };
        let prepared = prepare(&cfg, &shared).unwrap();

        let a = capture(&mut conn, &cfg, alice.id, &prepared)
            .unwrap()
            .result;
        let b = capture(&mut conn, &cfg, bob.id, &prepared).unwrap().result;
        assert_eq!(a.status, "created");
        assert_eq!(b.status, "created");
        assert_ne!(a.id, b.id, "content dedupe is per user");
        assert_ne!(a.seq, b.seq);

        // The same body from the same user is still a duplicate, and resolves to
        // that user's copy — never the other user's.
        let again = capture(&mut conn, &cfg, alice.id, &prepared)
            .unwrap()
            .result;
        assert_eq!(again.id, a.id);
        assert_eq!(again.status, "duplicate");
        assert_eq!(again.matched_by, MatchedBy::ContentHash);
        let bob_again = capture(&mut conn, &cfg, bob.id, &prepared).unwrap().result;
        assert_eq!(bob_again.id, b.id);
        assert_eq!(bob_again.status, "duplicate");

        // Ids are only readable by their owner.
        assert!(
            store::get_document(&conn, alice.id, &a.id)
                .unwrap()
                .is_some()
        );
        assert!(store::get_document(&conn, bob.id, &b.id).unwrap().is_some());
        assert!(
            store::get_document(&conn, alice.id, &b.id)
                .unwrap()
                .is_none(),
            "another user's id must look missing"
        );
        assert!(
            store::delete_document(&conn, alice.id, &b.id, None)
                .unwrap()
                .is_none()
        );
        assert!(
            store::get_document(&conn, bob.id, &b.id).unwrap().is_some(),
            "a cross-user delete must not remove the owner's document"
        );
    }
}

#[cfg(test)]
mod encounter_tests {
    use super::*;
    use crate::schema::Expect;
    use crate::sqlite::open_in_memory;
    use crate::store::DEFAULT_USER_ID;

    fn db() -> Connection {
        open_in_memory(&Expect::new("bge-m3", 4)).unwrap()
    }

    fn cfg() -> Config {
        Config::from_lookup(|k| (k == "MEM2_TOKEN").then(|| "test-token-value-1234".to_string()))
            .unwrap()
    }

    fn capture_one(conn: &mut Connection, req: &Request) -> CaptureResult {
        let cfg = cfg();
        let prepared = prepare(&cfg, req).unwrap();
        capture(conn, &cfg, DEFAULT_USER_ID, &prepared)
            .unwrap()
            .result
    }

    fn req(body: &str, url: &str) -> Request {
        Request {
            body: body.into(),
            title: Some("Encounter".into()),
            url: Some(url.into()),
            source_type: Some("web".into()),
            external_id: Some(url.into()),
            processing: None,
            idempotency_key: None,
            quality: None,
        }
    }

    #[test]
    fn a_repeat_capture_is_a_re_encounter_not_a_new_memory() {
        let mut conn = db();
        let first = capture_one(&mut conn, &req("the same page", "https://example.org/a"));
        let again = capture_one(&mut conn, &req("the same page", "https://example.org/a"));
        assert_eq!(first.id, again.id);

        let (seen, last, due): (i64, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT seen_count, last_seen_at, consolidate_after FROM document WHERE id = ?1",
                [&first.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(seen, 2, "the second capture is the same source seen twice");
        assert!(last.is_some());
        assert!(due.is_some(), "a re-encounter is due for another review");
    }

    #[test]
    fn an_idempotent_replay_is_not_a_second_encounter() {
        let mut conn = db();
        let cfg = cfg();
        let mut request = req("retried once", "https://example.org/retry");
        request.idempotency_key = Some("key-1".into());
        let prepared = prepare(&cfg, &request).unwrap();
        let first = capture(&mut conn, &cfg, DEFAULT_USER_ID, &prepared)
            .unwrap()
            .result;
        // Same key: replay. The body is irrelevant.
        request.body = "a retry that lost its body".into();
        let prepared = prepare(&cfg, &request).unwrap();
        capture(&mut conn, &cfg, DEFAULT_USER_ID, &prepared).unwrap();

        let seen: i64 = conn
            .query_row(
                "SELECT seen_count FROM document WHERE id = ?1",
                [&first.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(seen, 1, "a retry is one encounter");
    }

    #[test]
    fn capture_quality_numbers_reach_the_review_claim() {
        let mut conn = db();
        let mut request = req("a readable page", "https://example.org/readable");
        request.quality = Some(store::CaptureQuality {
            root: Some("main".into()),
            chars: Some(4200),
            link_density: Some(0.12),
            paragraphs: Some(9),
        });
        capture_one(&mut conn, &request);

        let now = crate::time::now_iso();
        let staged = store::claim_consolidation(&conn, 10, &now).unwrap();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].quality_root.as_deref(), Some("main"));
        assert_eq!(staged[0].quality_chars, Some(4200));
        assert_eq!(staged[0].quality_link_density, Some(0.12));
        assert_eq!(staged[0].quality_paragraphs, Some(9));
    }

    #[test]
    fn an_out_of_range_link_density_is_rejected() {
        let cfg = cfg();
        let mut request = req("a page", "https://example.org/bad-density");
        request.quality = Some(store::CaptureQuality {
            root: Some("body".into()),
            chars: Some(10),
            link_density: Some(1.5),
            paragraphs: Some(1),
        });
        let error = prepare(&cfg, &request).unwrap_err();
        assert!(
            error.to_string().contains("link_density"),
            "expected a quality error, got: {error}"
        );
    }

    #[test]
    fn a_capture_is_due_for_review_until_it_settles() {
        let mut conn = db();
        let captured = capture_one(&mut conn, &req("staged page", "https://example.org/staged"));

        // A capture is due immediately: the graph, not a hidden delay, decides
        // whether to keep or defer it.
        let now = crate::time::now_iso();
        let staged = store::claim_consolidation(&conn, 10, &now).unwrap();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].body_excerpt, "staged page");
        assert_eq!(staged[0].source_type, "web");
        assert_eq!(staged[0].seen_count, 1);

        // Settling closes the row for good (CAS on the claimed snapshot).
        assert!(
            store::schedule_consolidation(
                &conn,
                &captured.id,
                None,
                staged[0].consolidate_after.as_deref(),
                staged[0].seq,
            )
            .unwrap()
        );
        assert!(
            store::claim_consolidation(&conn, 10, &crate::time::in_secs(1_000_000))
                .unwrap()
                .is_empty()
        );
    }
}
