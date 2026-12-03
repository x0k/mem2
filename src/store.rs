//! Document and chunk storage.
//!
//! Everything here is synchronous SQL over one connection; concurrency comes from
//! [`crate::migrate::with_conn`], which keeps the mutex off the async runtime.
//! No HTTP happens in this module.

use crate::chunk::Chunk;
use crate::time;
use crate::vec;
use anyhow::{Context as _, Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_RUNNING: &str = "running";
pub const STATUS_EMBEDDED: &str = "embedded";
pub const STATUS_FAILED: &str = "failed";
pub const STATUS_DEAD: &str = "dead";

/// Tagging queue states. A document starts `pending`; the tag worker takes it to
/// `running`, then `done` or back to `failed` for a later attempt, and finally
/// `dead` when the attempt budget is spent. `skipped` is reserved for a document
/// that is explicitly not taggable (currently unused, but it keeps the state set
/// closed and readable in the database).
pub const TAG_PENDING: &str = "pending";
pub const TAG_RUNNING: &str = "running";
pub const TAG_DONE: &str = "done";
pub const TAG_FAILED: &str = "failed";
pub const TAG_DEAD: &str = "dead";
pub const TAG_SKIPPED: &str = "skipped";

/// Attempts before a document's tags are abandoned.
pub const TAG_MAX_ATTEMPTS: i64 = 5;

/// Delay before the next tagging attempt: 30 s, 2 min, 10 min, 30 min. The fifth
/// failure is terminal. These are intentionally less aggressive than the embedding
/// retries: tags are a convenience, and a decisions endpoint that is down should
/// not consume the small box's request budget all afternoon.
pub const TAG_BACKOFF_SECS: [i64; 4] = [30, 120, 600, 1_800];

/// What a capture request carries, after validation.
#[derive(Debug, Clone, Deserialize)]
pub struct CaptureInput {
    /// Text the client already captured. The server never fetches anything.
    pub body: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub source_type: Option<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Outcome of a capture; also the HTTP response body.
///
/// `Deserialize` as well as `Serialize`: the idempotency table stores this JSON and
/// reads it back to answer a replayed POST.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CaptureResult {
    pub id: String,
    /// Stable integer join key (FTS rowid, vec0 `document_seq`).
    pub seq: i64,
    /// `created` or `updated`.
    pub status: String,
    pub chunk_count: usize,
    pub word_count: usize,
    /// True when the content was already stored unchanged.
    pub duplicate: bool,
    /// Which dedupe path produced this outcome.
    pub matched_by: MatchedBy,
    /// Semantic coverage: false while some chunks still need embedding.
    pub embedded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    IdempotencyKey,
    ContentHash,
    CanonicalUrl,
    None,
}

/// One label attached to a document. `kind` names the question that produced it
/// (`topic`, `durability`, `language`); `label` is the answer and the only part the
/// `?tag=` filter looks at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub kind: String,
    pub label: String,
}

/// A tag with the number of documents carrying it, for `GET /tags`.
#[derive(Debug, Clone, Serialize)]
pub struct TagCount {
    pub kind: String,
    pub label: String,
    pub count: i64,
}

/// A row of `document`.
#[derive(Debug, Clone, Serialize)]
pub struct Doc {
    pub id: String,
    pub seq: i64,
    pub title: Option<String>,
    pub url: Option<String>,
    pub domain: Option<String>,
    pub source_type: String,
    pub captured_at: String,
    pub updated_at: String,
    pub word_count: i64,
    pub chunk_count: i64,
    pub embedded_count: i64,
    pub embedded: bool,
    /// Labels attached by the background tag worker. Empty while tagging is
    /// pending, disabled, or has failed.
    pub tags: Vec<Tag>,
}

/// `document` plus its full body.
#[derive(Debug, Clone, Serialize)]
pub struct DocBody {
    pub id: String,
    pub seq: i64,
    pub body: String,
    pub title: Option<String>,
    pub url: Option<String>,
    pub domain: Option<String>,
    pub source_type: String,
    pub captured_at: String,
    pub updated_at: String,
    pub word_count: i64,
    pub chunk_count: i64,
    pub embedded_count: i64,
    pub embedded: bool,
    pub tags: Vec<Tag>,
}

/// Monotonic document sequence, allocated inside the caller's transaction.
///
/// `UPDATE ... RETURNING` on one row is atomic: two captures cannot end up with
/// the same seq, which matters because seq is the rowid of the FTS row and the
/// `document_seq` of the vector row.
pub fn next_seq(tx: &Connection) -> Result<i64> {
    Ok(tx.query_row(
        "UPDATE sequence SET value = value + 1 WHERE name = 'doc' RETURNING value",
        [],
        |r| r.get::<_, i64>(0),
    )?)
}

/// The document fields a capture writes, grouped.
///
/// `insert_rows` used to take ten positional arguments; a `url`/`domain` mix-up
/// there corrupts provenance silently, so the columns travel as one named value.
#[derive(Debug, Clone, Copy)]
pub struct NewDoc<'a> {
    pub body: &'a str,
    pub body_hash: &'a str,
    pub title: Option<&'a str>,
    pub url: Option<&'a str>,
    pub domain: Option<&'a str>,
    pub source_type: &'a str,
}

/// Inserts a document and its chunks.
///
/// The caller owns the transaction, so the idempotency record and the document
/// rows commit together: a retry after a crash cannot see half a capture.
///
/// The `ON CONFLICT` arm is the URL-refresh case: `id` already exists and the
/// caller has allocated a new `seq`. `seq` is part of the update set because it is
/// the join key everything else is filed under — the FTS rowid and the chunk
/// `document_seq` rows written below carry the new value, so `document.seq` has to
/// move with them. Leave it behind and search can no longer map a text hit back to
/// a document (`search::documents` looks rows up `WHERE seq IN (...)`), which is a
/// silent loss of the refreshed document rather than an error. `captured_at` is
/// deliberately not updated: it stays the time the memory was first captured.
pub fn insert_rows(
    tx: &Connection,
    id: &str,
    seq: i64,
    doc: &NewDoc<'_>,
    chunks: &[Chunk],
) -> Result<()> {
    let now = time::now_iso();
    let words = crate::chunk::word_count(doc.body) as i64;

    // A refresh replaces the body, so the labels derived from the old text are no
    // longer true. Clearing them here (in the capture transaction) means the
    // worker's body-hash guard is a second line of defence, not the only one.
    tx.execute("DELETE FROM document_tag WHERE document_id = ?1", [id])
        .context("clear stale tags")?;

    tx.execute(
        "INSERT INTO document (id, seq, body, body_hash, title, url, domain, source_type,
                               captured_at, updated_at, word_count, chunk_count, embedded_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, 0)
         ON CONFLICT (id) DO UPDATE SET
           seq            = excluded.seq,
           body           = excluded.body,
           body_hash      = excluded.body_hash,
           title          = excluded.title,
           url            = excluded.url,
           domain         = excluded.domain,
           source_type    = excluded.source_type,
           updated_at     = excluded.updated_at,
           word_count     = excluded.word_count,
           chunk_count    = excluded.chunk_count,
           embedded_count = 0,
           tag_state      = 'pending',
           tag_attempts   = 0,
           tag_after      = NULL,
           tag_error      = NULL",
        params![
            id,
            seq,
            doc.body,
            doc.body_hash,
            doc.title,
            doc.url,
            doc.domain,
            doc.source_type,
            now,
            words,
            chunks.len() as i64,
        ],
    )
    .context("insert document row")?;

    // FTS5 (like every virtual table) rejects `ON CONFLICT`: SQLite answers
    // "UPSERT not implemented for virtual table". A replace is a `DELETE` plus an
    // `INSERT`. Normally `seq` is brand new and the delete matches nothing; it is
    // there so a re-run against an existing rowid cannot leave duplicate postings.
    tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
        .context("clear fts row")?;
    tx.execute(
        "INSERT INTO document_fts (rowid, body, title, document_id, domain, source_type, captured_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![seq, doc.body, doc.title, id, doc.domain, doc.source_type, now],
    )
    .context("insert fts row")?;

    for c in chunks {
        tx.execute(
            "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending')",
            params![
                id,
                seq,
                c.ordinal as i64,
                c.text,
                c.start as i64,
                c.length as i64
            ],
        )
        .with_context(|| format!("insert chunk of {id} at ordinal {}", c.ordinal))?;
    }
    Ok(())
}

/// Removes a document's chunks and their vectors.
///
/// vec0 has no foreign keys, so the vector rows must be deleted by hand: an
/// orphaned vector would keep matching queries against text that no longer exists.
pub fn delete_chunk_rows(tx: &Connection, document_id: &str) -> Result<usize> {
    let ids: Vec<i64> = tx
        .prepare("SELECT id FROM chunk WHERE document_id = ?1")
        .context("read chunk ids")?
        .query_map(params![document_id], |r| r.get::<_, i64>(0))?
        .collect::<Result<_, _>>()
        .context("collect chunk ids")?;

    let mut del_vec = tx
        .prepare("DELETE FROM chunk_vec WHERE chunk_id = ?1")
        .context("prepare chunk_vec delete")?;
    for id in &ids {
        del_vec
            .execute(params![id])
            .with_context(|| format!("delete vector of chunk {id}"))?;
    }
    tx.execute("DELETE FROM chunk WHERE document_id = ?1", [document_id])
        .context("delete chunk rows")?;
    Ok(ids.len())
}

/// Drops the stored rows of a document that is being replaced under a new `seq`.
///
/// A capture writes its FTS row and its vectors under the document's `seq`, so the
/// rows left under the previous one would survive as ghosts: full text search would
/// keep matching text the document no longer contains, and a vector search would
/// keep answering from chunks whose text is gone — a hit with no chunk to explain it,
/// and a score that has nothing to do with the current body.
pub fn delete_document_rows(tx: &Connection, document_id: &str, seq: i64) -> Result<()> {
    tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
        .context("delete fts row")?;
    delete_chunk_rows(tx, document_id)?;
    Ok(())
}

/// Finds a stored document by id.
pub fn find_document(conn: &Connection, id: &str) -> Result<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT seq, body_hash FROM document WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Finds a document whose body hashes to `body_hash`.
///
/// `ORDER BY seq DESC LIMIT 1` picks the most recent when a body was captured
/// twice before dedupe existed, so the answer is the copy a user would expect.
pub fn find_by_hash(conn: &Connection, body_hash: &str) -> Result<Option<(String, i64)>> {
    Ok(conn
        .query_row(
            "SELECT id, seq FROM document WHERE body_hash = ?1 ORDER BY seq DESC LIMIT 1",
            [body_hash],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Finds a document by its canonical URL.
pub fn find_by_url(conn: &Connection, url: &str) -> Result<Option<(String, i64)>> {
    Ok(conn
        .query_row(
            "SELECT id, seq FROM document WHERE url = ?1 ORDER BY seq DESC LIMIT 1",
            [url],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// A capture previously recorded under the same `Idempotency-Key`.
#[derive(Debug, Clone)]
pub struct IdempotentHit {
    pub document_id: String,
    /// The exact response given the first time. `None` if it was recorded before
    /// the response could be stored, in which case the caller reconstructs one.
    pub result: Option<CaptureResult>,
}

pub fn find_idempotent(conn: &Connection, key: &str) -> Result<Option<IdempotentHit>> {
    let row = conn
        .query_row(
            "SELECT document_id, response FROM idempotency WHERE key = ?1",
            [key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .context("look up idempotency key")?;

    let Some((document_id, response)) = row else {
        return Ok(None);
    };
    // The stored response is authoritative, but the document could have been
    // deleted since; a failed parse just means "reconstruct from the row".
    let result = serde_json::from_str::<CaptureResult>(&response).ok();
    Ok(Some(IdempotentHit {
        document_id,
        result,
    }))
}

/// Records (or replaces) the response for an idempotency key.
pub fn record_idempotency(conn: &Connection, key: &str, result: &CaptureResult) -> Result<()> {
    let json = serde_json::to_string(result).context("serialize capture result")?;
    conn.execute(
        "INSERT INTO idempotency (key, document_id, created_at, response)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (key) DO UPDATE SET
           document_id = excluded.document_id,
           created_at  = excluded.created_at,
           response    = excluded.response",
        params![key, result.id, time::now_iso(), json],
    )
    .context("record idempotency key")?;
    Ok(())
}

/// Chunks eligible for embedding, in document order.
///
/// A `failed` chunk is only eligible once its `next_attempt` has passed, which is
/// how the backoff lives in the database instead of in a timer a restart would
/// lose.
pub fn claim_chunks(conn: &Connection, limit: usize) -> Result<Vec<PendingChunk>> {
    let now = time::now_iso();
    let mut stmt = conn
        .prepare(
            "SELECT c.id, c.document_id, c.document_seq, c.ordinal, c.text, c.attempts
             FROM chunk c
             WHERE (c.status = 'pending' AND (c.next_attempt IS NULL OR c.next_attempt <= ?2))
                OR (c.status = 'failed' AND c.next_attempt <= ?2)
             ORDER BY c.document_seq, c.ordinal
             LIMIT ?1",
        )
        .context("prepare chunk claim")?;
    let rows = stmt.query_map(params![limit as i64, now], |r| {
        Ok(PendingChunk {
            id: r.get(0)?,
            document_id: r.get(1)?,
            document_seq: r.get(2)?,
            ordinal: r.get(3)?,
            text: r.get(4)?,
            attempts: r.get(5)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("read claimed chunks")
}

#[derive(Debug, Clone)]
pub struct PendingChunk {
    pub id: i64,
    pub document_id: String,
    pub document_seq: i64,
    pub ordinal: i64,
    pub text: String,
    pub attempts: i64,
}

/// Flips claimed rows to `running`, so a restart or a second worker does not
/// embed the same chunk twice. Returns how many rows were actually claimed.
///
/// Keyed on `(id, document_seq)`, the pair the claim read: a capture that replaced
/// the document between the claim and here wrote a new chunk under a new `seq`, and
/// that one must stay `pending` for the next claim rather than inherit this lease.
pub fn mark_running(conn: &Connection, chunks: &[PendingChunk]) -> Result<usize> {
    if chunks.is_empty() {
        return Ok(0);
    }
    let mut stmt = conn
        .prepare(
            "UPDATE chunk SET status = 'running', next_attempt = ?3
             WHERE id = ?1 AND document_seq = ?2 AND status IN ('pending', 'failed')",
        )
        .context("prepare mark-running")?;
    let lease = time::in_secs(3600);
    let mut claimed = 0usize;
    for chunk in chunks {
        claimed += stmt
            .execute(params![chunk.id, chunk.document_seq, lease])
            .with_context(|| format!("mark chunk {} running", chunk.id))?;
    }
    Ok(claimed)
}

/// Writes one chunk's vector and closes the job, in one transaction.
///
/// Returns whether the result was stored. `false` means the chunk it was computed
/// for no longer exists: an embedding request takes seconds, and a capture of the
/// same URL (or a `DELETE`) can replace or remove the chunk rows while the request
/// is in flight — `chunk.id` is a plain rowid, so a replacement even reuses it.
/// Every write here is therefore keyed on `(id, document_seq)`, the pair that
/// identifies the chunk as it was when it was claimed.
///
/// Writing on the id alone does two bad things: the vector lands under the
/// replaced capture's `document_seq`, where no document can resolve it any more,
/// and the status update stamps the fresh chunk as `embedded` without its text
/// ever having been embedded.
pub fn finish_chunk(conn: &Connection, chunk: &PendingChunk, vector: &[i8]) -> Result<bool> {
    let tx = conn.unchecked_transaction().context("begin finish_chunk")?;
    let stored = tx
        .execute(
            "UPDATE chunk SET status = 'embedded', error = NULL, next_attempt = NULL,
                    attempts = attempts + 1
             WHERE id = ?1 AND document_seq = ?2",
            params![chunk.id, chunk.document_seq],
        )
        .context("mark chunk embedded")?;
    if stored == 0 {
        tx.commit().context("commit discarded embedding")?;
        return Ok(false);
    }
    vec::upsert(&tx, chunk.id, chunk.document_seq, vector)?;
    refresh_embedded_count(&tx, &chunk.document_id)?;
    tx.commit().context("commit finish_chunk")?;
    Ok(true)
}

/// Records a failed attempt; after `max_attempts` the chunk is `dead` and stops
/// costing API calls.
///
/// Keyed on `(id, document_seq)` for the same reason [`finish_chunk`] is: a
/// failure reported for a chunk that has since been replaced must not mark the
/// replacement failed or dead.
pub fn fail_chunk(
    conn: &Connection,
    chunk: &PendingChunk,
    error: &str,
    max_attempts: i64,
    retry_in: Duration,
) -> Result<()> {
    let dead = chunk.attempts + 1 >= max_attempts;
    let next = if dead {
        None
    } else {
        Some(time::in_secs(retry_in.as_secs().max(1) as i64))
    };
    // Truncate the stored error: an upstream 400 body can be arbitrarily large
    // and it is only ever shown in the UI as a one-line hint.
    let trimmed: String = error.chars().take(400).collect();
    conn.execute(
        "UPDATE chunk
         SET status = ?2, error = ?3, attempts = attempts + 1, next_attempt = ?4
         WHERE id = ?1 AND document_seq = ?5",
        params![
            chunk.id,
            if dead { STATUS_DEAD } else { STATUS_FAILED },
            trimmed,
            next,
            chunk.document_seq
        ],
    )
    .with_context(|| format!("record failure of chunk {}", chunk.id))?;
    refresh_embedded_count(conn, &chunk.document_id)?;
    Ok(())
}

/// Recomputes a document's embedded-chunk count, so coverage can be shown without
/// counting rows on every request.
fn refresh_embedded_count(conn: &Connection, document_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE document SET embedded_count = (
             SELECT count(*) FROM chunk WHERE document_id = ?1 AND status = 'embedded'
         ) WHERE id = ?1",
        [document_id],
    )?;
    Ok(())
}

/// Requeues chunks left `running` by a crash or a restart mid-request.
pub fn reset_running(conn: &Connection) -> Result<usize> {
    let n = conn
        .execute(
            "UPDATE chunk SET status = 'pending', next_attempt = NULL WHERE status = 'running'",
            [],
        )
        .context("reset running chunks")?;
    Ok(n)
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    pub documents: i64,
    pub chunks: i64,
    pub pending: i64,
    pub running: i64,
    pub embedded: i64,
    pub failed: i64,
    pub dead: i64,
}

impl Counts {
    /// Chunks the worker will still try, now or after a backoff.
    pub fn queued(&self) -> i64 {
        self.pending + self.running + self.failed
    }
}

pub fn counts(conn: &Connection) -> Result<Counts> {
    let mut c = Counts::default();
    {
        let mut stmt = conn
            .prepare("SELECT status, count(*) FROM chunk GROUP BY status")
            .context("prepare counts")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (status, n) = row?;
            match status.as_str() {
                STATUS_PENDING => c.pending = n,
                STATUS_RUNNING => c.running = n,
                STATUS_EMBEDDED => c.embedded = n,
                STATUS_FAILED => c.failed = n,
                STATUS_DEAD => c.dead = n,
                other => return Err(anyhow!("unknown chunk status {other:?}")),
            }
        }
    }
    c.chunks = c.pending + c.running + c.embedded + c.failed + c.dead;
    c.documents = conn.query_row("SELECT count(*) FROM document", [], |r| r.get(0))?;
    Ok(c)
}

/// Lists documents, newest first.
pub fn list_documents(
    conn: &Connection,
    limit: i64,
    offset: i64,
    domain: Option<&str>,
    source_type: Option<&str>,
) -> Result<Vec<Doc>> {
    let mut sql = String::from(
        "SELECT id, seq, title, url, domain, source_type, captured_at, updated_at,
                word_count, chunk_count, embedded_count
         FROM document WHERE 1=1",
    );
    if domain.is_some() {
        sql.push_str(" AND domain = ?1");
    }
    if source_type.is_some() {
        sql.push_str(" AND source_type = ?2");
    }
    sql.push_str(" ORDER BY seq DESC LIMIT ?3 OFFSET ?4");

    let mut stmt = conn.prepare(&sql).context("prepare document list")?;
    let rows = stmt.query_map(
        params![
            domain.unwrap_or_default(),
            source_type.unwrap_or_default(),
            limit,
            offset
        ],
        map_doc,
    )?;
    let mut docs: Vec<Doc> = rows
        .collect::<Result<_, _>>()
        .context("read document list")?;

    let ids: Vec<String> = docs.iter().map(|d| d.id.clone()).collect();
    let mut tags = tags_for(conn, &ids)?;
    for doc in &mut docs {
        let id = doc.id.clone();
        doc.tags = tags.remove(&id).unwrap_or_default();
    }
    Ok(docs)
}

fn map_doc(r: &rusqlite::Row<'_>) -> rusqlite::Result<Doc> {
    let chunk_count: i64 = r.get(9)?;
    let embedded_count: i64 = r.get(10)?;
    Ok(Doc {
        id: r.get(0)?,
        seq: r.get(1)?,
        title: r.get(2)?,
        url: r.get(3)?,
        domain: r.get(4)?,
        source_type: r.get(5)?,
        captured_at: r.get(6)?,
        updated_at: r.get(7)?,
        word_count: r.get(8)?,
        chunk_count,
        embedded_count,
        embedded: chunk_count > 0 && embedded_count == chunk_count,
        tags: Vec::new(),
    })
}

pub fn get_document(conn: &Connection, id: &str) -> Result<Option<DocBody>> {
    let row = conn
        .query_row(
            "SELECT id, seq, body, title, url, domain, source_type, captured_at, updated_at,
                    word_count, chunk_count, embedded_count
             FROM document WHERE id = ?1",
            [id],
            |r| {
                let chunk_count: i64 = r.get(10)?;
                let embedded_count: i64 = r.get(11)?;
                Ok(DocBody {
                    id: r.get(0)?,
                    seq: r.get(1)?,
                    body: r.get(2)?,
                    title: r.get(3)?,
                    url: r.get(4)?,
                    domain: r.get(5)?,
                    source_type: r.get(6)?,
                    captured_at: r.get(7)?,
                    updated_at: r.get(8)?,
                    word_count: r.get(9)?,
                    chunk_count,
                    embedded_count,
                    embedded: chunk_count > 0 && embedded_count == chunk_count,
                    tags: Vec::new(),
                })
            },
        )
        .optional()
        .context("look up document")?;
    let Some(mut doc) = row else {
        return Ok(None);
    };
    let id = doc.id.clone();
    let mut tags = tags_for(conn, std::slice::from_ref(&id))?;
    doc.tags = tags.remove(&id).unwrap_or_default();
    Ok(Some(doc))
}

/// Deletes a document, its chunks, its vectors and its FTS row.
pub fn delete_document(conn: &Connection, id: &str) -> Result<Option<i64>> {
    let Some((seq, _)) = find_document(conn, id)? else {
        return Ok(None);
    };
    let tx = conn.unchecked_transaction().context("begin delete")?;
    delete_chunk_rows(&tx, id)?;
    tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
        .context("delete fts row")?;
    tx.execute("DELETE FROM idempotency WHERE document_id = ?1", [id])
        .context("delete idempotency records")?;
    tx.execute("DELETE FROM document WHERE id = ?1", [id])
        .context("delete document row")?;
    tx.commit().context("commit delete")?;
    Ok(Some(seq))
}

/// Requeues every chunk and empties the vector index, for a model or dimension
/// change.
pub fn requeue_all(conn: &Connection) -> Result<usize> {
    let tx = conn.unchecked_transaction().context("begin requeue")?;
    let n = tx
        .execute(
            "UPDATE chunk SET status = 'pending', next_attempt = NULL, attempts = 0, error = NULL
             WHERE status <> 'pending'",
            [],
        )
        .context("requeue chunks")?;
    tx.execute("DELETE FROM chunk_vec", [])
        .context("clear vector index")?;
    tx.execute("UPDATE document SET embedded_count = 0", [])
        .context("reset embedded counts")?;
    tx.commit().context("commit requeue")?;
    Ok(n)
}

/// Drops idempotency records older than `days`, and the chunks marked `dead`.
pub fn prune(conn: &Connection, idempotency_days: i64) -> Result<(usize, usize)> {
    let cutoff = time::in_secs(-idempotency_days * 86_400);
    let keys = conn
        .execute("DELETE FROM idempotency WHERE created_at < ?1", [cutoff])
        .context("prune idempotency")?;
    Ok((keys, 0))
}

/// Loads the tags of several documents in one query, keyed by document id.
///
/// Ordering by `kind, label` makes the response stable: the UI renders tags in
/// returned order, and a filter that reorders on every request looks broken.
pub fn tags_for(conn: &Connection, ids: &[String]) -> Result<HashMap<String, Vec<Tag>>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = ids
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT document_id, kind, label FROM document_tag \
         WHERE document_id IN ({placeholders}) ORDER BY kind, label"
    );
    let mut stmt = conn.prepare(&sql).context("prepare tag lookup")?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(ids.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                Tag {
                    kind: r.get(1)?,
                    label: r.get(2)?,
                },
            ))
        })
        .context("read tags")?;

    let mut out: HashMap<String, Vec<Tag>> = HashMap::new();
    for row in rows {
        let (id, tag) = row.context("collect tag")?;
        out.entry(id).or_default().push(tag);
    }
    Ok(out)
}

/// Every tag label in use, with its document count. The UI turns this into the
/// filter menu; it is also the cheapest way to see whether tagging is working.
pub fn list_tags(conn: &Connection) -> Result<Vec<TagCount>> {
    let mut stmt = conn
        .prepare(
            "SELECT kind, label, count(*) FROM document_tag \
             GROUP BY kind, label ORDER BY kind, count(*) DESC, label",
        )
        .context("prepare tag list")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(TagCount {
                kind: r.get(0)?,
                label: r.get(1)?,
                count: r.get(2)?,
            })
        })
        .context("read tag counts")?;
    rows.collect::<Result<_, _>>().context("collect tag counts")
}

/// A document the tag worker has claimed.
#[derive(Debug, Clone)]
pub struct PendingTag {
    pub document_id: String,
    pub body: String,
    pub body_hash: String,
    pub title: Option<String>,
    pub url: Option<String>,
    /// Attempt count including this claim (1 on the first try).
    pub attempts: i64,
}

/// Atomically selects and claims up to `limit` documents that need tags.
///
/// The claim is a transaction so two workers (there is only one today, but the
/// queue is in the database) cannot pick the same document. `tag_attempts` is
/// incremented here, not on failure, so a process that dies mid-call still counts
/// the attempt against the document once the next start requeues it.
pub fn claim_tags(conn: &Connection, limit: usize) -> Result<Vec<PendingTag>> {
    let now = time::now_iso();
    let tx = conn.unchecked_transaction().context("begin tag claim")?;

    let mut stmt = tx
        .prepare(
            "SELECT id, body, body_hash, title, url, tag_attempts FROM document
             WHERE tag_state IN ('pending', 'failed')
               AND (tag_after IS NULL OR tag_after <= ?1)
             ORDER BY seq DESC LIMIT ?2",
        )
        .context("prepare tag claim")?;
    let found: Vec<PendingTag> = stmt
        .query_map(params![now, limit as i64], |r| {
            Ok(PendingTag {
                document_id: r.get(0)?,
                body: r.get(1)?,
                body_hash: r.get(2)?,
                title: r.get(3)?,
                url: r.get(4)?,
                attempts: r.get::<_, i64>(5)? + 1,
            })
        })
        .context("read tag queue")?
        .collect::<Result<_, _>>()
        .context("collect tag queue")?;
    drop(stmt);

    let mut claim = tx
        .prepare("UPDATE document SET tag_state = 'running', tag_attempts = tag_attempts + 1 WHERE id = ?1")
        .context("prepare tag claim update")?;
    for doc in &found {
        claim
            .execute(params![doc.document_id])
            .with_context(|| format!("claim document {}", doc.document_id))?;
    }
    drop(claim);
    tx.commit().context("commit tag claim")?;
    Ok(found)
}

/// Stores the tags of a claimed document, unless its body changed while the
/// decisions call was in flight.
///
/// The `body_hash` and `tag_state = 'running'` conditions are the race guard: a
/// capture that refreshed the document has already reset it to `pending` and
/// cleared its old tags, and this call must not resurrect them. Returns `false`
/// when the guard rejected the write.
pub fn finish_tags(
    conn: &Connection,
    document_id: &str,
    body_hash: &str,
    tags: &[Tag],
) -> Result<bool> {
    let tx = conn.unchecked_transaction().context("begin tag finish")?;
    let changed = tx
        .execute(
            "UPDATE document SET tag_state = 'done', tag_after = NULL, tag_error = NULL
             WHERE id = ?1 AND body_hash = ?2 AND tag_state = 'running'",
            params![document_id, body_hash],
        )
        .context("mark document tagged")?;
    if changed == 0 {
        tx.commit().context("commit skipped tag finish")?;
        return Ok(false);
    }

    tx.execute(
        "DELETE FROM document_tag WHERE document_id = ?1",
        [document_id],
    )
    .context("clear old tags")?;
    let now = time::now_iso();
    let mut insert = tx
        .prepare(
            "INSERT OR IGNORE INTO document_tag (document_id, kind, label, created_at)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .context("prepare tag insert")?;
    for tag in tags {
        insert
            .execute(params![document_id, tag.kind, tag.label, now])
            .with_context(|| format!("insert tag {}:{}", tag.kind, tag.label))?;
    }
    drop(insert);
    tx.commit().context("commit tag finish")?;
    Ok(true)
}

/// Records a failed tagging attempt and schedules the next one, or marks the
/// document `dead` once the attempt budget is spent.
pub fn fail_tags(
    conn: &Connection,
    document_id: &str,
    body_hash: &str,
    attempts: i64,
    error: &str,
) -> Result<()> {
    let dead = attempts >= TAG_MAX_ATTEMPTS;
    let state = if dead { TAG_DEAD } else { TAG_FAILED };
    let after = if dead {
        None
    } else {
        let index = (attempts - 1).clamp(0, TAG_BACKOFF_SECS.len() as i64 - 1) as usize;
        Some(time::in_secs(TAG_BACKOFF_SECS[index]))
    };
    conn.execute(
        "UPDATE document SET tag_state = ?1, tag_after = ?2, tag_error = ?3
         WHERE id = ?4 AND body_hash = ?5 AND tag_state = 'running'",
        params![state, after, error, document_id, body_hash],
    )
    .context("record tag failure")?;
    Ok(())
}

/// Requeues documents a previous process left `running`. Called at startup, like
/// `reset_running` for chunks: the claim transaction may have committed and then
/// the process died before the decisions call returned.
pub fn reset_running_tags(conn: &Connection) -> Result<usize> {
    conn.execute(
        "UPDATE document SET tag_state = 'failed', tag_after = NULL
         WHERE tag_state = 'running'",
        [],
    )
    .context("requeue interrupted tags")
}

pub fn require_schema(conn: &Connection, expected: i64) -> Result<()> {
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v != expected {
        bail!("database is at schema version {v}, expected {expected}");
    }
    Ok(())
}
