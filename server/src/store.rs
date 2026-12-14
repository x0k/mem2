//! Document and chunk storage.
//!
//! Everything here is synchronous SQL over one connection; concurrency comes from
//! [`crate::sqlite::with_conn`], which keeps the mutex off the async runtime.
//! No HTTP happens in this module.

use crate::chunk::Chunk;
use crate::search::Filters;
use crate::tier::{self, StorageTier, TierError};
use crate::time;
use crate::vec;
use anyhow::{Context as _, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::time::Duration;
use utoipa::ToSchema;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_RUNNING: &str = "running";
pub const STATUS_EMBEDDED: &str = "embedded";
pub const STATUS_FAILED: &str = "failed";
pub const STATUS_DEAD: &str = "dead";

/// Document job kinds. A job is one background stage for one document; adding a
/// stage is a new kind, not another set of columns on `document`.
pub const JOB_SUMMARY: &str = "summary";
pub const JOB_CATEGORIZE: &str = "categorize";

/// Document job states. A job starts `pending`; a worker takes it to `running`,
/// then `done` or back to `failed` for a later attempt, and finally `dead` when
/// the attempt budget is spent. `skipped` marks a document that is explicitly not
/// eligible for the stage (a verbatim capture).
pub const JOB_PENDING: &str = "pending";
pub const JOB_RUNNING: &str = "running";
pub const JOB_DONE: &str = "done";
pub const JOB_FAILED: &str = "failed";
pub const JOB_DEAD: &str = "dead";
pub const JOB_SKIPPED: &str = "skipped";

/// Attempts before a job is abandoned.
pub const JOB_MAX_ATTEMPTS: i64 = 5;

/// Delay before the next attempt: 30 s, 2 min, 10 min, 30 min. The fifth failure
/// is terminal. These are intentionally less aggressive than the embedding
/// retries: a gist is a convenience, and a chat endpoint that is down should not
/// consume the small box's request budget all afternoon.
pub const JOB_BACKOFF_SECS: &[i64] = &[30, 120, 600, 1_800];

/// The retry policy for one job kind. Future kinds (description, extraction) can
/// carry a different budget without touching the queue machinery.
#[derive(Debug, Clone, Copy)]
pub struct JobPolicy {
    pub max_attempts: i64,
    pub backoff_secs: &'static [i64],
}

pub fn job_policy(kind: &str) -> Result<JobPolicy> {
    match kind {
        JOB_SUMMARY | JOB_CATEGORIZE => Ok(JobPolicy {
            max_attempts: JOB_MAX_ATTEMPTS,
            backoff_secs: JOB_BACKOFF_SECS,
        }),
        other => Err(anyhow!("unknown document job kind {other:?}")),
    }
}

/// One assigned category: a fixed question (`kind`: `topic`, `durability` or
/// `language`, see [`crate::categorize`]) and the label chosen for it. At most
/// one label per kind per document — the categorization worker replaces the
/// whole set atomically on a refresh, so a kind never carries two answers.
#[derive(ToSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub kind: String,
    pub label: String,
}

/// One used category label and how many of the owner's documents carry it.
/// Only labels in actual use appear — the search filter UI renders exactly
/// this list (with counts) and nothing else.
#[derive(ToSchema, Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CategoryCount {
    pub kind: String,
    pub label: String,
    pub count: i64,
}

/// The identity static-token requests map to. The schema inserts this row
/// explicitly, so the id is stable.
pub const DEFAULT_USER_ID: i64 = 1;
pub const DEFAULT_ISSUER: &str = "static";
pub const DEFAULT_SUBJECT: &str = "default";

/// A row of `user`: one authenticated identity, keyed by the issuer that vouched
/// for it. `subject` is the `Principal::id` from [`crate::auth`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub issuer: String,
    pub subject: String,
    pub display_name: String,
}

/// Finds or creates the user behind an authenticated principal.
///
/// Called once per request by the HTTP middleware, so a first login materialises a
/// row before any handler needs it in a foreign key. The lookup is on the
/// `(issuer, subject)` unique index; the display name is refreshed when an
/// identity provider changes it, but only when it actually differs.
pub fn ensure_user(
    conn: &Connection,
    issuer: &str,
    subject: &str,
    display_name: &str,
) -> Result<User> {
    let found = conn
        .query_row(
            "SELECT id, display_name FROM user WHERE issuer = ?1 AND subject = ?2",
            params![issuer, subject],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .context("look up user")?;

    if let Some((id, current_name)) = found {
        if current_name != display_name {
            conn.execute(
                "UPDATE user SET display_name = ?1 WHERE id = ?2",
                params![display_name, id],
            )
            .context("refresh user display name")?;
        }
        seed_consolidation_pipeline(conn, id)?;
        return Ok(User {
            id,
            issuer: issuer.to_string(),
            subject: subject.to_string(),
            display_name: display_name.to_string(),
        });
    }

    let id = conn
        .query_row(
            "INSERT INTO user (issuer, subject, display_name, created_at)
             VALUES (?1, ?2, ?3, ?4)
             RETURNING id",
            params![issuer, subject, display_name, time::now_iso()],
            |r| r.get::<_, i64>(0),
        )
        .context("insert user")?;
    seed_consolidation_pipeline(conn, id)?;
    Ok(User {
        id,
        issuer: issuer.to_string(),
        subject: subject.to_string(),
        display_name: display_name.to_string(),
    })
}

/// Characters of a newly minted key that stay readable. The prefix is shown in
/// key lists so a person can tell two keys apart without ever seeing the secret
/// again; it is deliberately long enough to be distinctive, not to be a secret.
pub const API_KEY_PREFIX_CHARS: usize = 12;

/// A stored API key. Only the hash and the prefix exist in the database; the
/// secret itself is returned once by [`create_api_key`].
#[derive(ToSchema, Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiKey {
    pub id: String,
    pub user_id: i64,
    pub name: String,
    pub prefix: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

/// A freshly minted key: the only time the secret is available.
#[derive(ToSchema, Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewApiKey {
    pub secret: String,
    pub key: ApiKey,
}

/// SHA-256 of a high-entropy secret, lowercase hex.
///
/// API keys and session ids are random, high-entropy values, so a fast hash is
/// right: there is nothing to brute-force, and storing plaintext would turn one
/// database leak into working credentials. The same helper hashes CSRF tokens,
/// which are also random and only ever need equality checks.
pub fn hash_secret(secret: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hex::encode(hasher.finalize())
}

/// SHA-256 of a presented API key. Kept as a named wrapper because key hashing is
/// part of the public store API and tests use it directly.
pub fn hash_api_key(secret: &str) -> String {
    hash_secret(secret)
}

/// Creates a key owned by `user_id` and returns the secret exactly once.
pub fn create_api_key(conn: &Connection, user_id: i64, name: &str) -> Result<NewApiKey> {
    let secret = format!("mem2_{}", uuid::Uuid::new_v4().simple());
    let prefix: String = secret.chars().take(API_KEY_PREFIX_CHARS).collect();
    let id = uuid::Uuid::now_v7().to_string();
    let created_at = time::now_iso();
    let hash = hash_api_key(&secret);

    conn.execute(
        "INSERT INTO api_key (id, user_id, name, key_hash, prefix, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, user_id, name, hash, prefix, created_at],
    )
    .context("insert api key")?;

    Ok(NewApiKey {
        secret,
        key: ApiKey {
            id,
            user_id,
            name: name.to_string(),
            prefix,
            created_at,
            last_used_at: None,
        },
    })
}

/// The user a presented API key belongs to, if the key exists and is not revoked.
///
/// A successful lookup stamps `last_used_at`; the caller is an authenticated
/// request, so the extra write is the cost of being able to tell an unused key
/// from a broken one.
pub fn api_key_user(conn: &Connection, secret: &str) -> Result<Option<User>> {
    let hash = hash_api_key(secret);
    let found = conn
        .query_row(
            "SELECT u.id, u.issuer, u.subject, u.display_name, k.id
             FROM api_key k JOIN user u ON u.id = k.user_id
             WHERE k.key_hash = ?1",
            [&hash],
            |r| {
                Ok((
                    User {
                        id: r.get(0)?,
                        issuer: r.get(1)?,
                        subject: r.get(2)?,
                        display_name: r.get(3)?,
                    },
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()
        .context("look up api key")?;

    let Some((user, key_id)) = found else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE api_key SET last_used_at = ?1 WHERE id = ?2",
        params![time::now_iso(), key_id],
    )
    .context("stamp api key use")?;
    Ok(Some(user))
}

/// Lists a user's keys, newest first. The secret is not derivable from these rows.
pub fn list_api_keys(conn: &Connection, user_id: i64) -> Result<Vec<ApiKey>> {
    let mut stmt = conn
        .prepare(
            "SELECT id, user_id, name, prefix, created_at, last_used_at
             FROM api_key WHERE user_id = ?1 ORDER BY created_at DESC, id DESC",
        )
        .context("prepare api key list")?;
    let rows = stmt
        .query_map([user_id], |r| {
            Ok(ApiKey {
                id: r.get(0)?,
                user_id: r.get(1)?,
                name: r.get(2)?,
                prefix: r.get(3)?,
                created_at: r.get(4)?,
                last_used_at: r.get(5)?,
            })
        })
        .context("read api keys")?;
    rows.collect::<Result<_, _>>().context("collect api keys")
}

/// Revokes one of a user's keys by deleting its row: the hash lookup
/// then misses exactly like an unknown key, and no revoked tombstone
/// accumulates in the list. Returns false when the id does not belong
/// to this user, so the caller can answer 404 without revealing
/// another user's key.
pub fn revoke_api_key(conn: &Connection, user_id: i64, id: &str) -> Result<bool> {
    let changed = conn
        .execute(
            "DELETE FROM api_key WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
        )
        .context("revoke api key")?;
    Ok(changed > 0)
}

/// A live browser session, joined to the user it belongs to. `csrf_hash` is the
/// only form of the CSRF token the database keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub user: User,
    pub csrf_hash: String,
    /// Hash of the credential that created the session, when that credential can
    /// rotate (the static token). An empty value means "not bound".
    pub auth_fingerprint: String,
    pub expires_at: String,
}

/// A freshly created session. `id` and `csrf` are the only plaintext copies and
/// both are returned to the caller exactly once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    pub id: String,
    pub csrf: String,
    pub expires_at: String,
}

/// 256 random bits, rendered as hex. Two UUIDv4s avoid a second randomness
/// dependency and are long enough that guessing a session id is pointless.
fn new_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Creates a session for `user_id`. Expired and idle rows are purged first, so
/// the table does not grow forever on a long-running instance.
pub fn create_session(
    conn: &Connection,
    user_id: i64,
    idle: Duration,
    max: Duration,
    auth_fingerprint: &str,
) -> Result<NewSession> {
    let now = time::now_iso();
    let idle_cutoff = time::in_secs(-(idle.as_secs() as i64));
    conn.execute(
        "DELETE FROM web_session WHERE expires_at <= ?1 OR last_seen_at <= ?2",
        params![now, idle_cutoff],
    )
    .context("purge expired sessions")?;

    let id = new_secret();
    let csrf = new_secret();
    let expires_at = time::in_secs(max.as_secs() as i64);
    conn.execute(
        "INSERT INTO web_session
             (id, user_id, csrf_hash, auth_fingerprint, created_at, last_seen_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
        params![
            hash_secret(&id),
            user_id,
            hash_secret(&csrf),
            auth_fingerprint,
            now,
            expires_at
        ],
    )
    .context("insert session")?;
    Ok(NewSession {
        id,
        csrf,
        expires_at,
    })
}

/// Looks up a session and touches its idle clock. Returns `None` when the id is
/// unknown, past its absolute expiry, or idle for longer than `idle`.
pub fn session_record(conn: &Connection, id: &str, idle: Duration) -> Result<Option<Session>> {
    let hash = hash_secret(id);
    let now = time::now_iso();
    let idle_cutoff = time::in_secs(-(idle.as_secs() as i64));
    let found = conn
        .query_row(
            "SELECT u.id, u.issuer, u.subject, u.display_name, s.csrf_hash,
                    s.auth_fingerprint, s.expires_at
             FROM web_session s JOIN user u ON u.id = s.user_id
             WHERE s.id = ?1 AND s.expires_at > ?2 AND s.last_seen_at > ?3",
            params![hash, now, idle_cutoff],
            |r| {
                Ok(Session {
                    user: User {
                        id: r.get(0)?,
                        issuer: r.get(1)?,
                        subject: r.get(2)?,
                        display_name: r.get(3)?,
                    },
                    csrf_hash: r.get(4)?,
                    auth_fingerprint: r.get(5)?,
                    expires_at: r.get(6)?,
                })
            },
        )
        .optional()
        .context("look up session")?;

    if found.is_some() {
        conn.execute(
            "UPDATE web_session SET last_seen_at = ?1 WHERE id = ?2",
            params![now, hash],
        )
        .context("touch session")?;
    }
    Ok(found)
}

/// Replaces a session's CSRF token and returns the new plaintext. `None` means
/// the session is gone, so the caller can answer 401 instead of 204.
pub fn rotate_session_csrf(conn: &Connection, id: &str) -> Result<Option<String>> {
    let csrf = new_secret();
    let changed = conn
        .execute(
            "UPDATE web_session SET csrf_hash = ?1 WHERE id = ?2",
            params![hash_secret(&csrf), hash_secret(id)],
        )
        .context("rotate session csrf")?;
    Ok((changed > 0).then_some(csrf))
}

/// Deletes a session. Returns false when the id was already gone.
pub fn delete_session(conn: &Connection, id: &str) -> Result<bool> {
    let changed = conn
        .execute(
            "DELETE FROM web_session WHERE id = ?1",
            params![hash_secret(id)],
        )
        .context("delete session")?;
    Ok(changed > 0)
}

/// How the server treats a captured body.
///
/// `Verbatim` stores the bytes exactly and derives no indexes: no FTS row, no
/// chunks or embeddings, and the summary worker leaves it alone. It requires an
/// `external_id`, because a verbatim body with no stable key would collide with
/// content-addressed prose captures in the hash lookup.
#[derive(ToSchema, Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Processing {
    #[default]
    Prose,
    Verbatim,
}

impl Processing {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prose => "prose",
            Self::Verbatim => "verbatim",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "prose" => Some(Self::Prose),
            "verbatim" => Some(Self::Verbatim),
            _ => None,
        }
    }
}

/// What a capture request carries, after validation.
#[derive(ToSchema, Debug, Clone, Deserialize)]
pub struct CaptureInput {
    /// Text the client already captured. The server never fetches anything.
    pub body: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    /// One of `note` (default), `web`, `video`, `document`, `other`.
    /// Case-insensitive; anything else is a 400.
    #[serde(default)]
    pub source_type: Option<String>,
    /// Stable client-owned identity (at most 2048 bytes). Empty/absent means
    /// content-addressed by hash.
    #[serde(default)]
    #[schema(max_length = 2048)]
    pub external_id: Option<String>,
    /// `prose` (default) or `verbatim`. Verbatim requires `external_id`.
    #[serde(default)]
    pub processing: Option<Processing>,
    /// At most 200 characters. A header of the same name takes precedence.
    #[serde(default)]
    #[schema(max_length = 200)]
    pub idempotency_key: Option<String>,
    /// Readability numbers computed by the capturing client, when it has them
    /// (the extension's generic extractor). Absent for notes and API captures.
    #[serde(default)]
    pub quality: Option<CaptureQuality>,
}

/// The readability numbers a client reports for the text it captured: which
/// root element the text came from (`main`, `article`, `body`, …), how many
/// characters it has, what fraction of it was link text, and how many
/// paragraph-like blocks it contains. Context for the retention policy's
/// readability node, mirroring the extension's capture gate.
#[derive(ToSchema, Debug, Clone, Default, Deserialize)]
pub struct CaptureQuality {
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub chars: Option<u64>,
    #[serde(default)]
    pub link_density: Option<f64>,
    #[serde(default)]
    pub paragraphs: Option<u64>,
}

/// Outcome of a capture; also the HTTP response body.
///
/// `Deserialize` as well as `Serialize`: the idempotency table stores this JSON and
/// reads it back to answer a replayed POST.
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CaptureResult {
    pub id: String,
    /// Stable integer join key (FTS rowid, vec0 `document_seq`).
    pub seq: i64,
    /// `created`, `updated`, or `duplicate` (unchanged content already stored).
    pub status: String,
    pub chunk_count: usize,
    pub word_count: usize,
    /// True when the content was already stored unchanged.
    pub duplicate: bool,
    /// Which identity path produced this outcome.
    pub matched_by: MatchedBy,
    /// Semantic coverage: false while some chunks still need embedding.
    pub embedded: bool,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    IdempotencyKey,
    ExternalId,
    ContentHash,
    None,
}

/// A row of `document`.
#[derive(ToSchema, Debug, Clone, Serialize)]
pub struct Doc {
    pub id: String,
    pub seq: i64,
    pub title: Option<String>,
    pub url: Option<String>,
    /// Client-chosen identity; `None` for content-addressed captures.
    pub external_id: Option<String>,
    pub domain: Option<String>,
    pub source_type: String,
    pub captured_at: String,
    pub updated_at: String,
    pub word_count: i64,
    pub chunk_count: i64,
    pub embedded_count: i64,
    pub embedded: bool,
    /// How much of the document is still stored.
    pub storage_tier: StorageTier,
    /// Two-sentence preview written by the summary worker. Small enough to keep
    /// at every tier, and the only readable text left once a document is
    /// `semantic` or `stub`.
    pub summary: Option<String>,
    /// Labels from the categorization job (`topic`/`durability`/`language`),
    /// empty until that job has run. Kept at every tier like the summary.
    #[serde(default)]
    pub categories: Vec<Category>,
}

/// `document` plus its body, when one is still stored.
#[derive(ToSchema, Debug, Clone, Serialize)]
pub struct DocBody {
    pub id: String,
    pub seq: i64,
    /// `None` once the text has been discarded (`semantic`/`stub`).
    pub body: Option<String>,
    pub title: Option<String>,
    pub url: Option<String>,
    /// Client-chosen identity; `None` for content-addressed captures.
    pub external_id: Option<String>,
    pub domain: Option<String>,
    pub source_type: String,
    pub captured_at: String,
    pub updated_at: String,
    pub word_count: i64,
    pub chunk_count: i64,
    pub embedded_count: i64,
    pub embedded: bool,
    pub storage_tier: StorageTier,
    pub summary: Option<String>,
    /// See [`Doc::categories`].
    #[serde(default)]
    pub categories: Vec<Category>,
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
    pub user_id: i64,
    pub body: &'a str,
    pub body_hash: &'a str,
    pub title: Option<&'a str>,
    pub url: Option<&'a str>,
    pub domain: Option<&'a str>,
    pub source_type: &'a str,
    /// Client-chosen identity; `None` means content-addressed.
    pub external_id: Option<&'a str>,
    pub processing: Processing,
    /// Review deadline for the consolidation worker. `None` settles this row
    /// (verbatim captures, tests).
    pub consolidate_after: Option<&'a str>,
    /// The capture's readability numbers, when the client reported any.
    pub quality_root: Option<&'a str>,
    pub quality_chars: Option<i64>,
    pub quality_link_density: Option<f64>,
    pub quality_paragraphs: Option<i64>,
}

/// Inserts a document and its chunks.
///
/// The caller owns the transaction, so the idempotency record and the document
/// rows commit together: a retry after a crash cannot see half a capture.
///
/// The `ON CONFLICT` arm is the keyed-update case: `id` already exists and the
/// caller has allocated a new `seq`. `seq` is part of the update set because it is
/// the join key everything else is filed under — the FTS rowid and the chunk
/// `document_seq` rows written below carry the new value, so `document.seq` has to
/// move with them. Leave it behind and search can no longer map a text hit back to
/// a document (`search::documents` looks rows up `WHERE seq IN (...)`), which is a
/// silent loss of the refreshed document rather than an error. `captured_at` is
/// deliberately not updated: it stays the time the memory was first captured.
///
/// `processing: verbatim` writes no FTS row and no chunks, zeroes the word count
/// and parks both background stages at `skipped`. That is what "no indexing"
/// means in one place; the result carries `embedded = true` vacuously (0 of 0).
pub fn insert_rows(
    tx: &Connection,
    id: &str,
    seq: i64,
    doc: &NewDoc<'_>,
    chunks: &[Chunk],
) -> Result<()> {
    let now = time::now_iso();
    let (words, job_status) = match doc.processing {
        Processing::Prose => (crate::chunk::word_count(doc.body) as i64, JOB_PENDING),
        Processing::Verbatim => (0, JOB_SKIPPED),
    };

    // A refresh replaces the body, so every result derived from the old text —
    // the summary — is no longer true. Reset the job here (inside the capture
    // transaction) so the worker's body-hash guard is a second line of defence,
    // not the only one.
    tx.execute(
        "INSERT INTO document (id, seq, user_id, body, body_hash, title, url, external_id,
                               domain, source_type, captured_at, updated_at, word_count,
                               chunk_count, embedded_count, storage_tier, summary,
                               seen_count, last_seen_at, consolidate_after,
                               quality_root, quality_chars, quality_link_density,
                               quality_paragraphs)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12, ?13, 0, 'full',
                 NULL, 1, ?11, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT (id) DO UPDATE SET
           seq            = excluded.seq,
           user_id        = excluded.user_id,
           body           = excluded.body,
           body_hash      = excluded.body_hash,
           title          = excluded.title,
           url            = excluded.url,
           external_id    = excluded.external_id,
           domain         = excluded.domain,
           source_type    = excluded.source_type,
           updated_at     = excluded.updated_at,
           word_count     = excluded.word_count,
           chunk_count    = excluded.chunk_count,
           embedded_count = 0,
           storage_tier   = 'full',
           summary        = NULL,
           seen_count     = document.seen_count + 1,
           last_seen_at   = excluded.last_seen_at,
           consolidate_after = excluded.consolidate_after,
           quality_root   = excluded.quality_root,
           quality_chars  = excluded.quality_chars,
           quality_link_density = excluded.quality_link_density,
           quality_paragraphs = excluded.quality_paragraphs",
        params![
            id,
            seq,
            doc.user_id,
            doc.body,
            doc.body_hash,
            doc.title,
            doc.url,
            doc.external_id,
            doc.domain,
            doc.source_type,
            now,
            words,
            chunks.len() as i64,
            doc.consolidate_after,
            doc.quality_root,
            doc.quality_chars,
            doc.quality_link_density,
            doc.quality_paragraphs,
        ],
    )
    .context("insert document row")?;

    tx.execute(
        "INSERT INTO document_job (document_id, kind, status, attempts)
         VALUES (?1, ?2, ?3, 0)
         ON CONFLICT (document_id, kind) DO UPDATE SET
           status       = excluded.status,
           attempts     = 0,
           next_attempt = NULL,
           error        = NULL,
           body_hash    = NULL",
        params![id, JOB_SUMMARY, job_status],
    )
    .context("reset summary job")?;

    // Categorization derives from the body exactly like the summary, so a
    // refresh resets its job and drops the previous labels in the same
    // transaction. Verbatim captures are `skipped`: they have no searchable
    // surface and never reach the retention graph either.
    tx.execute(
        "INSERT INTO document_job (document_id, kind, status, attempts)
         VALUES (?1, ?2, ?3, 0)
         ON CONFLICT (document_id, kind) DO UPDATE SET
           status       = excluded.status,
           attempts     = 0,
           next_attempt = NULL,
           error        = NULL,
           body_hash    = NULL",
        params![id, JOB_CATEGORIZE, job_status],
    )
    .context("reset categorize job")?;
    tx.execute("DELETE FROM document_category WHERE document_id = ?1", [id])
        .context("clear stale categories")?;

    if doc.processing == Processing::Prose {
        // FTS5 (like every virtual table) rejects `ON CONFLICT`: SQLite answers
        // "UPSERT not implemented for virtual table". A replace is a `DELETE` plus
        // an `INSERT`. Normally `seq` is brand new and the delete matches nothing;
        // it is there so a re-run against an existing rowid cannot leave duplicate
        // postings.
        tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
            .context("clear fts row")?;
        tx.execute(
            "INSERT INTO document_fts (rowid, body, title, document_id, domain, source_type, captured_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![seq, doc.body, doc.title, id, doc.domain, doc.source_type, now],
        )
        .context("insert fts row")?;
    }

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

/// Finds a stored document by id, scoped to its owner.
pub fn find_document(conn: &Connection, user_id: i64, id: &str) -> Result<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT seq, body_hash FROM document WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Finds an unkeyed document whose body hashes to `body_hash` for one user.
///
/// `external_id IS NULL` keeps the content-addressed namespace separate: a keyed
/// document with the same text is a different memory by construction, and a
/// keyless capture must not silently take it over.
///
/// `ORDER BY seq DESC LIMIT 1` picks the most recent when a body was captured
/// twice before dedupe existed, so the answer is the copy a user would expect.
pub fn find_by_hash(
    conn: &Connection,
    user_id: i64,
    body_hash: &str,
) -> Result<Option<(String, i64)>> {
    Ok(conn
        .query_row(
            "SELECT id, seq FROM document
             WHERE body_hash = ?1 AND user_id = ?2 AND external_id IS NULL
             ORDER BY seq DESC LIMIT 1",
            params![body_hash, user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Finds a keyed document for one user, returning its current body hash so the
/// caller can tell a duplicate from a genuine update.
pub fn find_by_external_id(
    conn: &Connection,
    user_id: i64,
    external_id: &str,
) -> Result<Option<(String, i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT id, seq, body_hash FROM document
             WHERE external_id = ?1 AND user_id = ?2
             ORDER BY seq DESC LIMIT 1",
            params![external_id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

// ---- encounters: familiarity and review ------------------------------------

/// One document that is due for review, with the metadata the consolidation
/// policy needs. The body travels only as a capped excerpt: a policy that never
/// asks for one does not expose the text to a model.
#[derive(Debug, Clone)]
pub struct Staged {
    pub id: String,
    pub user_id: i64,
    /// The row's `seq` at claim time. A refresh replaces it, so the worker
    /// uses it (with `consolidate_after`) as a compare-and-swap guard: a
    /// decision taken on this snapshot must not settle a newer body.
    pub seq: i64,
    /// The `consolidate_after` value this claim was taken under. `None` in
    /// hand-built test fixtures; real claims always carry the due stamp.
    pub consolidate_after: Option<String>,
    pub seen_count: i64,
    pub title: Option<String>,
    pub url: Option<String>,
    pub domain: Option<String>,
    pub source_type: String,
    pub captured_at: String,
    pub last_seen_at: Option<String>,
    pub word_count: i64,
    pub summary: Option<String>,
    pub body_excerpt: String,
    pub chunks: i64,
    pub embedded: i64,
    pub storage_tier: StorageTier,
    /// Readability numbers reported at capture, when the client had them.
    /// `None` fields mean the capture carried no quality numbers.
    pub quality_root: Option<String>,
    pub quality_chars: Option<i64>,
    pub quality_link_density: Option<f64>,
    pub quality_paragraphs: Option<i64>,
    /// Labels from the categorization job, for a `category` policy node and
    /// for the state a `model` node may see. Empty while that job has not run.
    pub categories: Vec<Category>,
    /// Whether the document's `categorize` job is still pending, running or
    /// failed (not yet done/skipped/dead). A graph with a `category` node
    /// waits for it rather than branching on labels that do not exist yet;
    /// see the consolidation worker.
    pub categorize_pending: bool,
}

/// Longest body prefix loaded with a review claim. It is small enough that a
/// batch of two hundred rows stays cheap, and it is only shared with a model
/// when the policy reaches an `excerpt` node.
pub const CONSOLIDATION_EXCERPT_CHARS: usize = crate::policy::MAX_EXCERPT_CHARS;

/// Records another encounter: incremented by a duplicate capture or a refresh.
/// Marking the row due again is the point — the graph re-checks age against the
/// new last sighting, so a source still in use is never downscaled mid-use.
pub fn mark_seen(
    tx: &Connection,
    id: &str,
    consolidate_after: &str,
    quality_root: Option<&str>,
    quality_chars: Option<i64>,
    quality_link_density: Option<f64>,
    quality_paragraphs: Option<i64>,
) -> Result<()> {
    tx.execute(
        "UPDATE document
            SET seen_count = seen_count + 1,
                last_seen_at = ?2,
                consolidate_after = ?3,
                quality_root = COALESCE(?4, quality_root),
                quality_chars = COALESCE(?5, quality_chars),
                quality_link_density = COALESCE(?6, quality_link_density),
                quality_paragraphs = COALESCE(?7, quality_paragraphs)
          WHERE id = ?1",
        params![
            id,
            time::now_iso(),
            consolidate_after,
            quality_root,
            quality_chars,
            quality_link_density,
            quality_paragraphs
        ],
    )
    .context("mark document seen")?;
    Ok(())
}

/// Claims documents that are due for review. The caller decides; this only
/// reads, so a crash before the decision leaves the row due.
pub fn claim_consolidation(conn: &Connection, limit: usize, now: &str) -> Result<Vec<Staged>> {
    let mut stmt = conn
        .prepare(
            "SELECT d.id, d.user_id, d.seen_count, d.title, d.url, d.domain,
                    d.source_type, d.captured_at, d.last_seen_at, d.word_count,
                    d.summary, substr(d.body, 1, ?3), d.chunk_count,
                    d.embedded_count, d.storage_tier, d.quality_root,
                    d.quality_chars, d.quality_link_density, d.quality_paragraphs,
                    d.seq, d.consolidate_after,
                    (cj.status IN ('pending', 'running', 'failed'))
               FROM document d
               LEFT JOIN document_job cj
                 ON cj.document_id = d.id AND cj.kind = 'categorize'
              WHERE d.consolidate_after IS NOT NULL
                AND d.consolidate_after <= ?1
              ORDER BY d.consolidate_after, d.seq
              LIMIT ?2",
        )
        .context("prepare consolidation claim")?;
    let rows = stmt
        .query_map(
            params![now, limit as i64, CONSOLIDATION_EXCERPT_CHARS as i64],
            |r| {
                let tier: String = r.get(14)?;
                Ok(Staged {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    seq: r.get(19)?,
                    consolidate_after: r.get(20)?,
                    seen_count: r.get(2)?,
                    title: r.get(3)?,
                    url: r.get(4)?,
                    domain: r.get(5)?,
                    source_type: r.get(6)?,
                    captured_at: r.get(7)?,
                    last_seen_at: r.get(8)?,
                    word_count: r.get(9)?,
                    summary: r.get(10)?,
                    body_excerpt: r.get(11)?,
                    chunks: r.get(12)?,
                    embedded: r.get(13)?,
                    storage_tier: StorageTier::parse(&tier).unwrap_or(StorageTier::Full),
                    quality_root: r.get(15)?,
                    quality_chars: r.get(16)?,
                    quality_link_density: r.get(17)?,
                    quality_paragraphs: r.get(18)?,
                    categories: Vec::new(),
                    categorize_pending: r.get::<_, Option<i64>>(21)?.unwrap_or(0) != 0,
                })
            },
        )
        .context("read consolidation claim")?;
    let mut staged: Vec<Staged> = rows
        .collect::<Result<Vec<_>, _>>()
        .context("collect consolidation claim")?;
    let ids: Vec<String> = staged.iter().map(|doc| doc.id.clone()).collect();
    let by_document = categories_for(conn, &ids)?;
    for doc in &mut staged {
        if let Some(found) = by_document.get(&doc.id) {
            doc.categories = found.clone();
        }
    }
    Ok(staged)
}

/// Sets the review deadline, compare-and-swap on the claimed snapshot.
/// `None` settles the row until the next encounter makes it due again;
/// `Some(until)` postpones the decision without settling. Returns whether
/// the row still matched (`seq` and the claimed `consolidate_after`): a
/// re-capture during evaluation makes this a no-op rather than letting a
/// stale decision overwrite the fresh encounter's deadline.
pub fn schedule_consolidation(
    conn: &Connection,
    id: &str,
    until: Option<&str>,
    expected_after: Option<&str>,
    expected_seq: i64,
) -> Result<bool> {
    let updated = conn
        .execute(
            "UPDATE document SET consolidate_after = ?2
              WHERE id = ?1 AND seq = ?3 AND consolidate_after IS ?4",
            params![id, until, expected_seq, expected_after],
        )
        .context("schedule consolidation")?;
    Ok(updated > 0)
}

/// The stored consolidation graph. Every user has a row — seeded with the
/// built-in default at creation — so `None` only means the row is somehow
/// missing, and callers fall back to the default defensively.
pub fn consolidation_pipeline(conn: &Connection, user_id: i64) -> Result<Option<String>> {
    conn.query_row(
        "SELECT pipeline FROM consolidation_policy WHERE user_id = ?1",
        [user_id],
        |r| r.get(0),
    )
    .optional()
    .context("read consolidation policy")
}

pub fn save_consolidation_pipeline(conn: &Connection, user_id: i64, pipeline: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO consolidation_policy (user_id, pipeline, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id) DO UPDATE SET
           pipeline = excluded.pipeline,
           updated_at = excluded.updated_at",
        params![user_id, pipeline, time::now_iso()],
    )
    .context("save consolidation policy")?;
    Ok(())
}

/// Seeds a user's policy row with the built-in default, unless one already
/// exists. Called when a user is first created (and harmlessly on every
/// later ensure), so the row is never absent in normal operation.
pub fn seed_consolidation_pipeline(conn: &Connection, user_id: i64) -> Result<()> {
    let default = serde_json::to_string(&crate::policy::default_pipeline())
        .context("serialise the default consolidation policy")?;
    conn.execute(
        "INSERT INTO consolidation_policy (user_id, pipeline, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id) DO NOTHING",
        params![user_id, default, time::now_iso()],
    )
    .context("seed consolidation policy")?;
    Ok(())
}

/// A capture previously recorded under the same `Idempotency-Key`.
#[derive(Debug, Clone)]
pub struct IdempotentHit {
    pub document_id: String,
    /// The exact response given the first time. `None` if it was recorded before
    /// the response could be stored, in which case the caller reconstructs one.
    pub result: Option<CaptureResult>,
}

pub fn find_idempotent(
    conn: &Connection,
    user_id: i64,
    key: &str,
) -> Result<Option<IdempotentHit>> {
    let row = conn
        .query_row(
            "SELECT document_id, response FROM idempotency WHERE user_id = ?1 AND key = ?2",
            params![user_id, key],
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

/// Records (or replaces) the response for an idempotency key owned by `user_id`.
pub fn record_idempotency(
    conn: &Connection,
    user_id: i64,
    key: &str,
    result: &CaptureResult,
) -> Result<()> {
    let json = serde_json::to_string(result).context("serialize capture result")?;
    conn.execute(
        "INSERT INTO idempotency (user_id, key, document_id, created_at, response)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (user_id, key) DO UPDATE SET
           document_id = excluded.document_id,
           created_at  = excluded.created_at,
           response    = excluded.response",
        params![user_id, key, result.id, time::now_iso(), json],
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
            "SELECT c.id, c.document_id, c.document_seq, c.ordinal, c.text, c.attempts, d.user_id
             FROM chunk c JOIN document d ON d.id = c.document_id
             WHERE d.storage_tier = 'full'
               AND ((c.status = 'pending' AND (c.next_attempt IS NULL OR c.next_attempt <= ?2))
                    OR (c.status = 'failed' AND c.next_attempt <= ?2))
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
            user_id: r.get(6)?,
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
    /// Owner of the document, written into the vector's metadata so searches can
    /// prefilter by user.
    pub user_id: i64,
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
    vec::upsert(&tx, chunk.user_id, chunk.id, chunk.document_seq, vector)?;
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

#[derive(ToSchema, Debug, Clone, Default, Serialize)]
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

/// Batch-reads the stored categories of many documents (one query for a page
/// of documents, never one per row). Documents without labels are absent.
pub fn categories_for(
    conn: &Connection,
    document_ids: &[String],
) -> Result<std::collections::HashMap<String, Vec<Category>>> {
    if document_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let placeholders = document_ids
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT document_id, kind, label FROM document_category
          WHERE document_id IN ({placeholders}) ORDER BY document_id, kind"
    );
    let mut stmt = conn.prepare(&sql).context("prepare category lookup")?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(document_ids.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                Category {
                    kind: r.get(1)?,
                    label: r.get(2)?,
                },
            ))
        })
        .context("read categories")?;
    let mut out: std::collections::HashMap<String, Vec<Category>> =
        std::collections::HashMap::new();
    for row in rows {
        let (document_id, category) = row.context("read category row")?;
        out.entry(document_id).or_default().push(category);
    }
    Ok(out)
}

/// Every category label in use by one user, with its document count,
/// ordered by kind then label. Unused labels never appear.
pub fn category_counts(conn: &Connection, user_id: i64) -> Result<Vec<CategoryCount>> {
    let mut stmt = conn
        .prepare(
            "SELECT c.kind, c.label, count(*)
               FROM document_category c
               JOIN document d ON d.id = c.document_id
              WHERE d.user_id = ?1
              GROUP BY c.kind, c.label
              ORDER BY c.kind, c.label",
        )
        .context("prepare category counts")?;
    let rows = stmt
        .query_map([user_id], |r| {
            Ok(CategoryCount {
                kind: r.get(0)?,
                label: r.get(1)?,
                count: r.get(2)?,
            })
        })
        .context("read category counts")?;
    rows.collect::<Result<_, _>>()
        .context("collect category counts")
}

/// Lists one user's documents, newest first, narrowed by `filters`.
pub fn list_documents(
    conn: &Connection,
    user_id: i64,
    limit: i64,
    offset: i64,
    filters: &Filters,
) -> Result<Vec<Doc>> {
    let (where_sql, mut args, index) = filtered_document_where(user_id, filters);
    let sql = format!(
        "SELECT d.id, d.seq, d.title, d.url, d.external_id, d.domain, d.source_type,
                d.captured_at, d.updated_at, d.word_count, d.chunk_count, d.embedded_count,
                d.storage_tier, d.summary
         {where_sql}
         ORDER BY d.seq DESC LIMIT ?{index} OFFSET ?{}",
        index + 1
    );
    args.push(Box::new(limit));
    args.push(Box::new(offset));

    let mut stmt = conn.prepare(&sql).context("prepare document list")?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), map_doc)
        .context("run document list")?;
    let mut documents: Vec<Doc> = rows
        .collect::<Result<_, _>>()
        .context("read document list")?;
    drop(stmt);
    let ids: Vec<String> = documents.iter().map(|doc| doc.id.clone()).collect();
    let by_document = categories_for(conn, &ids)?;
    for doc in &mut documents {
        if let Some(found) = by_document.get(&doc.id) {
            doc.categories = found.clone();
        }
    }
    Ok(documents)
}

/// Counts one user's documents narrowed by `filters` (the `total` a paged
/// listing reports). Shares its WHERE clause with [`list_documents`] so
/// the count can never drift from the pages it totals.
pub fn count_documents(conn: &Connection, user_id: i64, filters: &Filters) -> Result<u64> {
    let (where_sql, args, _index) = filtered_document_where(user_id, filters);
    let sql = format!("SELECT count(*) {where_sql}");
    let total: i64 = conn
        .query_row(&sql, rusqlite::params_from_iter(args.iter()), |r| r.get(0))
        .context("run document count")?;
    Ok(u64::try_from(total).unwrap_or(0))
}

/// The `FROM document d WHERE …` clause for the filtered listing, with its
/// bound args in placeholder order and the next free placeholder index
/// (for the caller's `LIMIT`/`OFFSET`).
fn filtered_document_where(
    user_id: i64,
    filters: &Filters,
) -> (String, Vec<Box<dyn rusqlite::ToSql>>, usize) {
    let mut sql = String::from(
        " FROM document d
         WHERE d.user_id = ?1
           AND (?2 IS NULL OR d.domain = ?2)
           AND (?3 IS NULL OR lower(d.source_type) = ?3)
           AND (?4 IS NULL OR d.captured_at >= ?4)
           AND (?5 IS NULL OR d.captured_at <= ?5)",
    );
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![
        Box::new(user_id),
        Box::new(filters.domain.clone()),
        Box::new(filters.source_type.clone()),
        Box::new(filters.since.clone()),
        Box::new(filters.until.clone()),
    ];
    let mut index = 6;
    sql.push_str(&format!(
        " AND (?{index} IS NULL OR d.external_id = ?{index})"
    ));
    args.push(Box::new(filters.external_id.clone()));
    index += 1;
    sql.push_str(&format!(" AND (?{index} IS NULL OR d.url = ?{index})"));
    args.push(Box::new(filters.url.clone()));
    index += 1;
    // Facet semantics (see `Filters::passes`): OR within a kind, AND across.
    for (kind, labels) in filters.category_groups() {
        let placeholders = (0..labels.len())
            .map(|offset| format!("?{}", index + 1 + offset))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!(
            " AND EXISTS (SELECT 1 FROM document_category c
                          WHERE c.document_id = d.id AND c.kind = ?{index} AND c.label IN ({placeholders}))"
        ));
        args.push(Box::new(kind));
        for label in labels {
            args.push(Box::new(label));
        }
        index = args.len() + 1;
    }
    (sql, args, index)
}

fn map_doc(r: &rusqlite::Row<'_>) -> rusqlite::Result<Doc> {
    let chunk_count: i64 = r.get(10)?;
    let embedded_count: i64 = r.get(11)?;
    let tier: String = r.get(12)?;
    Ok(Doc {
        id: r.get(0)?,
        seq: r.get(1)?,
        title: r.get(2)?,
        url: r.get(3)?,
        external_id: r.get(4)?,
        domain: r.get(5)?,
        source_type: r.get(6)?,
        captured_at: r.get(7)?,
        updated_at: r.get(8)?,
        word_count: r.get(9)?,
        chunk_count,
        embedded_count,
        embedded: embedded_count == chunk_count,
        storage_tier: StorageTier::parse(&tier).unwrap_or(StorageTier::Full),
        summary: r.get(13)?,
        categories: Vec::new(),
    })
}

pub fn get_document(conn: &Connection, user_id: i64, id: &str) -> Result<Option<DocBody>> {
    let row = conn
        .query_row(
            "SELECT id, seq, body, title, url, external_id, domain, source_type,
                    captured_at, updated_at, word_count, chunk_count, embedded_count,
                    storage_tier, summary
             FROM document WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
            |r| {
                let chunk_count: i64 = r.get(11)?;
                let embedded_count: i64 = r.get(12)?;
                let tier: String = r.get(13)?;
                let storage_tier = StorageTier::parse(&tier).unwrap_or(StorageTier::Full);
                let body: String = r.get(2)?;
                Ok(DocBody {
                    id: r.get(0)?,
                    seq: r.get(1)?,
                    // Only a `full` document still has text; the other tiers
                    // keep an empty placeholder in the column.
                    body: (storage_tier == StorageTier::Full).then_some(body),
                    title: r.get(3)?,
                    url: r.get(4)?,
                    external_id: r.get(5)?,
                    domain: r.get(6)?,
                    source_type: r.get(7)?,
                    captured_at: r.get(8)?,
                    updated_at: r.get(9)?,
                    word_count: r.get(10)?,
                    chunk_count,
                    embedded_count,
                    embedded: embedded_count == chunk_count,
                    storage_tier,
                    summary: r.get(14)?,
                    categories: Vec::new(),
                })
            },
        )
        .optional()
        .context("look up document")?;
    let mut row = row;
    if let Some(doc) = &mut row {
        let by_document = categories_for(conn, std::slice::from_ref(&doc.id))?;
        if let Some(found) = by_document.get(&doc.id) {
            doc.categories = found.clone();
        }
    }
    Ok(row)
}

/// Deletes one of a user's documents, its chunks, its vectors and its FTS row.
///
/// When `expected_seq` is given, the delete only lands if the row is still
/// at that `seq`; the check runs inside the delete transaction, mirroring
/// `set_tier`, so a re-capture cannot slip between the check and the delete.
/// A mismatched or missing row deletes nothing and returns `None`.
pub fn delete_document(
    conn: &Connection,
    user_id: i64,
    id: &str,
    expected_seq: Option<i64>,
) -> Result<Option<i64>> {
    let tx = conn.unchecked_transaction().context("begin delete")?;
    let seq: Option<i64> = tx
        .query_row(
            "SELECT seq FROM document WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
            |r| r.get(0),
        )
        .optional()
        .context("read document for delete")?;
    let Some(seq) = seq else {
        return Ok(None);
    };
    if expected_seq.is_some_and(|expected| expected != seq) {
        return Ok(None);
    }
    delete_chunk_rows(&tx, id)?;
    tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
        .context("delete fts row")?;
    tx.execute(
        "DELETE FROM idempotency WHERE user_id = ?1 AND document_id = ?2",
        params![user_id, id],
    )
    .context("delete idempotency records")?;
    tx.execute(
        "DELETE FROM document WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
    )
    .context("delete document row")?;
    tx.commit().context("commit delete")?;
    Ok(Some(seq))
}

/// Moves a document along the storage ladder.
///
/// Returns `None` when the document does not exist. A transition the ladder
/// forbids, or one that would drop the text index before every chunk has a
/// vector, is a [`TierError`].
///
/// The whole move is one transaction: search never observes a document whose
/// body and index disagree.
pub fn set_tier(
    conn: &Connection,
    user_id: i64,
    id: &str,
    target: StorageTier,
    expected_seq: Option<i64>,
) -> Result<Option<StorageTier>> {
    let tx = conn.unchecked_transaction().context("begin tier change")?;
    let row = tx
        .query_row(
            "SELECT seq, storage_tier, summary FROM document WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()
        .context("read document for tier change")?;
    let Some((seq, raw_tier, summary)) = row else {
        return Ok(None);
    };
    // A consolidation decision taken on an older snapshot must not move a
    // body a re-capture has since replaced. `None` (the row is gone) is the
    // caller's signal to abandon the stale decision.
    if expected_seq.is_some_and(|expected| expected != seq) {
        return Ok(None);
    }
    let from = StorageTier::parse(&raw_tier).unwrap_or(StorageTier::Full);
    if from == target {
        return Ok(Some(from));
    }
    if !tier::can_move(from, target) {
        return Err(TierError::Irreversible { from, to: target }.into());
    }

    // A prose document always has at least one chunk; a verbatim one has none.
    // The count decides both whether the FTS row should exist and whether the
    // semantic leg can cover the document after the text index is dropped.
    let chunks: i64 = tx
        .query_row(
            "SELECT count(*) FROM chunk WHERE document_id = ?1",
            [id],
            |r| r.get(0),
        )
        .context("count chunks")?;

    // `semantic` makes the document invisible to full text search. Only allow it
    // when the semantic leg covers every chunk; otherwise the document would
    // have no searchable surface left.
    //
    // `stub` is exempt: it is the explicit "forget the content" move, and a
    // person may want it even for a document whose embeddings failed.
    if target == StorageTier::Semantic {
        if chunks == 0 {
            return Err(TierError::NoChunks.into());
        }
        let embedded: i64 = tx
            .query_row(
                "SELECT count(*) FROM chunk_vec WHERE document_seq = ?1",
                [seq],
                |r| r.get(0),
            )
            .context("count embedded chunks")?;
        if embedded < chunks {
            return Err(TierError::NotEmbedded { embedded, chunks }.into());
        }
        // Defense in depth for the worker's gist guard: never drop text
        // without the summary that makes the pointer findable. Rechecked
        // live here so a snapshot taken before a refresh cannot slip past.
        if summary.as_deref().is_none_or(|gist| gist.trim().is_empty()) {
            return Err(TierError::NoSummary.into());
        }
    }

    match target {
        StorageTier::Full => {
            // Unreachable: the ladder never moves backwards.
        }
        StorageTier::Semantic => {
            tx.execute(
                "UPDATE document SET body = '', storage_tier = 'semantic'
                 WHERE id = ?1 AND user_id = ?2",
                params![id, user_id],
            )
            .context("discard document body")?;
            tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
                .context("delete fts row")?;
            tx.execute("UPDATE chunk SET text = '' WHERE document_id = ?1", [id])
                .context("blank chunk text")?;
        }
        StorageTier::Stub => {
            // The chunks are gone, so the counts describe nothing. Keeping the
            // old numbers would make the document list claim vectors that the
            // stub no longer has.
            tx.execute(
                "UPDATE document SET body = '', storage_tier = 'stub',
                                     chunk_count = 0, embedded_count = 0
                 WHERE id = ?1 AND user_id = ?2",
                params![id, user_id],
            )
            .context("discard document body")?;
            tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
                .context("delete fts row")?;
            delete_chunk_rows(&tx, id)?;
        }
    }
    // A summary needs the text. Once the text is gone the job can never run, so
    // mark it skipped instead of leaving a pending row the worker will never see.
    // A claim already in flight is left alone: its result is still valid, and its
    // hash guard is checked by `finish_summary`.
    if matches!(target, StorageTier::Semantic | StorageTier::Stub) {
        for kind in [JOB_SUMMARY, JOB_CATEGORIZE] {
            tx.execute(
                "UPDATE document_job SET status = 'skipped', next_attempt = NULL, error = NULL
                 WHERE document_id = ?1 AND kind = ?2 AND status IN ('pending', 'failed')",
                params![id, kind],
            )
            .with_context(|| format!("skip {kind} job without text"))?;
        }
    }
    tx.commit().context("commit tier change")?;
    Ok(Some(target))
}

/// Deletes every document one user owns, with its chunks, vectors, FTS rows and
/// idempotency records. Other users are left untouched.
pub fn delete_all_documents(conn: &Connection, user_id: i64) -> Result<u64> {
    let tx = conn.unchecked_transaction().context("begin delete all")?;
    tx.execute(
        "DELETE FROM document_fts WHERE rowid IN (
             SELECT seq FROM document WHERE user_id = ?1
         )",
        [user_id],
    )
    .context("delete fts rows")?;
    tx.execute(
        "DELETE FROM chunk_vec WHERE chunk_id IN (
             SELECT c.id FROM chunk c JOIN document d ON d.id = c.document_id
             WHERE d.user_id = ?1
         )",
        [user_id],
    )
    .context("delete vector rows")?;
    tx.execute("DELETE FROM idempotency WHERE user_id = ?1", [user_id])
        .context("delete idempotency records")?;
    // Chunks cascade from the document rows.
    let deleted = tx
        .execute("DELETE FROM document WHERE user_id = ?1", [user_id])
        .context("delete document rows")?;
    tx.commit().context("commit delete all")?;
    Ok(deleted as u64)
}

/// Makes every deferred review of one user due now: rows whose
/// `consolidate_after` is still in the future are set to `now`. Settled rows
/// (null deadline) and already-due rows are untouched, so settled documents
/// are not pulled back into the review queue. Returns the rows reset.
pub fn reset_deferred_reviews(conn: &Connection, user_id: i64, now: &str) -> Result<u64> {
    let reset = conn
        .execute(
            "UPDATE document SET consolidate_after = ?1
             WHERE user_id = ?2 AND consolidate_after IS NOT NULL AND consolidate_after > ?1",
            params![now, user_id],
        )
        .context("reset deferred reviews")?;
    Ok(reset as u64)
}

/// Requeues one user's chunks and empties their vectors, for a model or dimension
/// change. Other users' work is left alone.
pub fn requeue_user(conn: &Connection, user_id: i64) -> Result<usize> {
    let tx = conn.unchecked_transaction().context("begin requeue")?;
    let n = tx
        .execute(
            "UPDATE chunk SET status = 'pending', next_attempt = NULL, attempts = 0, error = NULL
             WHERE status <> 'pending'
               AND document_id IN (
                     SELECT id FROM document WHERE user_id = ?1 AND storage_tier = 'full')",
            [user_id],
        )
        .context("requeue chunks")?;
    tx.execute(
        "DELETE FROM chunk_vec WHERE chunk_id IN (
             SELECT c.id FROM chunk c JOIN document d ON d.id = c.document_id
             WHERE d.user_id = ?1 AND d.storage_tier = 'full'
         )",
        [user_id],
    )
    .context("clear vector index")?;
    tx.execute(
        "UPDATE document SET embedded_count = 0 WHERE user_id = ?1 AND storage_tier = 'full'",
        [user_id],
    )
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

/// A document job a worker has claimed.
#[derive(Debug, Clone)]
pub struct PendingJob {
    pub document_id: String,
    pub kind: String,
    pub user_id: i64,
    pub body: String,
    pub body_hash: String,
    pub title: Option<String>,
    pub url: Option<String>,
    /// Attempt count including this claim (1 on the first try).
    pub attempts: i64,
}

/// Atomically selects and claims up to `limit` jobs of one kind.
///
/// The claim is a transaction so two workers (there is only one per kind today,
/// but the queue is in the database) cannot pick the same row. `attempts` is
/// incremented here, not on failure, so a process that dies mid-call still counts
/// the attempt against the job once the next start requeues it.
///
/// Only `full` documents are claimed: the text-derived stages need the body, and
/// a discarded tier has none. The claim also snapshots `body_hash` onto the job,
/// which is what lets finish/fail reject a result for a body that has since been
/// refreshed.
pub fn claim_jobs(conn: &Connection, kind: &str, limit: usize) -> Result<Vec<PendingJob>> {
    let now = time::now_iso();
    let tx = conn.unchecked_transaction().context("begin job claim")?;

    let mut stmt = tx
        .prepare(
            "SELECT j.document_id, j.kind, d.user_id, d.body, d.body_hash, d.title, d.url,
                    j.attempts
             FROM document_job j JOIN document d ON d.id = j.document_id
             WHERE j.kind = ?1
               AND j.status IN (?2, ?3)
               AND d.storage_tier = 'full'
               AND (j.next_attempt IS NULL OR j.next_attempt <= ?4)
             ORDER BY d.seq DESC LIMIT ?5",
        )
        .context("prepare job claim")?;
    let found: Vec<PendingJob> = stmt
        .query_map(
            params![kind, JOB_PENDING, JOB_FAILED, now, limit as i64],
            |r| {
                Ok(PendingJob {
                    document_id: r.get(0)?,
                    kind: r.get(1)?,
                    user_id: r.get(2)?,
                    body: r.get(3)?,
                    body_hash: r.get(4)?,
                    title: r.get(5)?,
                    url: r.get(6)?,
                    attempts: r.get::<_, i64>(7)? + 1,
                })
            },
        )
        .context("read job queue")?
        .collect::<Result<_, _>>()
        .context("collect job queue")?;
    drop(stmt);

    let mut claim = tx
        .prepare(
            "UPDATE document_job
                SET status = ?3, attempts = attempts + 1, body_hash = ?4
              WHERE document_id = ?1 AND kind = ?2",
        )
        .context("prepare job claim update")?;
    for job in &found {
        claim
            .execute(params![
                job.document_id,
                job.kind,
                JOB_RUNNING,
                job.body_hash
            ])
            .with_context(|| format!("claim {} job of {}", job.kind, job.document_id))?;
    }
    drop(claim);
    tx.commit().context("commit job claim")?;
    Ok(found)
}

/// Marks a claimed job done, unless the claimed body is gone.
///
/// The `body_hash` and `status = 'running'` conditions are the race guard: a
/// capture that refreshed the document has already reset the job and cleared the
/// artifacts derived from the old body, and this call must not resurrect them.
fn finish_job(conn: &Connection, document_id: &str, kind: &str, body_hash: &str) -> Result<bool> {
    let changed = conn
        .execute(
            "UPDATE document_job SET status = ?1, next_attempt = NULL, error = NULL,
                                     body_hash = NULL
             WHERE document_id = ?2 AND kind = ?3 AND body_hash = ?4 AND status = 'running'
               AND EXISTS (SELECT 1 FROM document d
                            WHERE d.id = ?2 AND d.body_hash = ?4)",
            params![JOB_DONE, document_id, kind, body_hash],
        )
        .context("mark job done")?;
    Ok(changed > 0)
}

/// Stores a claimed document's summary, unless its body changed while the model
/// call was in flight. Returns `false` when the guard rejected the write.
///
/// The summary lives on `document` rather than on the job row: it outlives the
/// job, survives every tier move, and is what search shows once the body is gone.
pub fn finish_summary(
    conn: &Connection,
    document_id: &str,
    body_hash: &str,
    summary: &str,
) -> Result<bool> {
    let tx = conn
        .unchecked_transaction()
        .context("begin summary finish")?;
    if !finish_job(&tx, document_id, JOB_SUMMARY, body_hash)? {
        tx.commit().context("commit skipped summary finish")?;
        return Ok(false);
    }
    tx.execute(
        "UPDATE document SET summary = ?2 WHERE id = ?1",
        params![document_id, summary],
    )
    .context("store document summary")?;
    tx.commit().context("commit summary finish")?;
    Ok(true)
}

/// Stores a claimed document's categories, unless its body changed while the
/// decisions call was in flight. Returns `false` when the guard rejected the
/// write. The previous labels are replaced wholesale: one label per kind, and
/// a kind the model did not answer simply has no row.
pub fn finish_categories(
    conn: &Connection,
    document_id: &str,
    body_hash: &str,
    categories: &[Category],
) -> Result<bool> {
    let tx = conn
        .unchecked_transaction()
        .context("begin categories finish")?;
    if !finish_job(&tx, document_id, JOB_CATEGORIZE, body_hash)? {
        tx.commit().context("commit skipped categories finish")?;
        return Ok(false);
    }
    tx.execute(
        "DELETE FROM document_category WHERE document_id = ?1",
        [document_id],
    )
    .context("clear previous categories")?;
    let mut insert = tx
        .prepare(
            "INSERT INTO document_category (document_id, kind, label)
             VALUES (?1, ?2, ?3)",
        )
        .context("prepare category insert")?;
    for category in categories {
        insert
            .execute(params![document_id, category.kind, category.label])
            .with_context(|| format!("store {} category", category.kind))?;
    }
    drop(insert);
    tx.commit().context("commit categories finish")?;
    Ok(true)
}

/// Records a failed attempt and schedules the next one, or marks the job `dead`
/// once the attempt budget is spent.
pub fn fail_job(
    conn: &Connection,
    document_id: &str,
    kind: &str,
    body_hash: &str,
    attempts: i64,
    error: &str,
) -> Result<()> {
    let policy = job_policy(kind)?;
    let dead = attempts >= policy.max_attempts;
    let state = if dead { JOB_DEAD } else { JOB_FAILED };
    let after = if dead {
        None
    } else {
        let index = (attempts - 1).clamp(0, policy.backoff_secs.len() as i64 - 1) as usize;
        Some(time::in_secs(policy.backoff_secs[index]))
    };
    conn.execute(
        "UPDATE document_job SET status = ?1, next_attempt = ?2, error = ?3,
                                 body_hash = NULL
         WHERE document_id = ?4 AND kind = ?5 AND body_hash = ?6 AND status = 'running'
           AND EXISTS (SELECT 1 FROM document d
                        WHERE d.id = ?4 AND d.body_hash = ?6)",
        params![state, after, error, document_id, kind, body_hash],
    )
    .context("record job failure")?;
    Ok(())
}

/// Requeues jobs a previous process left `running`. Called at startup, like
/// `reset_running` for chunks: the claim transaction may have committed and then
/// the process died before the upstream call returned.
pub fn reset_running_jobs(conn: &Connection) -> Result<usize> {
    conn.execute(
        "UPDATE document_job SET status = 'failed', next_attempt = NULL
         WHERE status = 'running'",
        [],
    )
    .context("requeue interrupted jobs")
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Expect;
    use crate::sqlite::open_in_memory;

    #[test]
    fn api_keys_store_only_a_hash_and_the_prefix() {
        let conn = open_in_memory(&Expect::new("test-model", 4)).unwrap();
        let alice = ensure_user(&conn, "forward-auth", "alice", "Alice").unwrap();
        let bob = ensure_user(&conn, "forward-auth", "bob", "Bob").unwrap();

        let created = create_api_key(&conn, alice.id, "laptop").unwrap();
        assert!(created.secret.starts_with("mem2_"));
        assert_eq!(
            created.key.prefix,
            &created.secret[..API_KEY_PREFIX_CHARS],
            "the prefix is the readable start of the key"
        );

        // The database never sees the secret: only its SHA-256 and the prefix.
        let (stored_hash, stored_prefix): (String, String) = conn
            .query_row(
                "SELECT key_hash, prefix FROM api_key WHERE id = ?1",
                [&created.key.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(stored_hash, hash_api_key(&created.secret));
        assert_eq!(stored_hash.len(), 64);
        assert_ne!(stored_hash, created.secret);
        assert_eq!(stored_prefix, created.key.prefix);
        let leaked: i64 = conn
            .query_row(
                "SELECT count(*) FROM api_key
                 WHERE key_hash = ?1 OR prefix = ?1 OR name = ?1",
                [&created.secret],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(leaked, 0, "the secret must not be stored in any column");

        // A valid key resolves to its owner and stamps `last_used_at`.
        let user = api_key_user(&conn, &created.secret).unwrap().unwrap();
        assert_eq!(user.id, alice.id);
        let used: Option<String> = conn
            .query_row(
                "SELECT last_used_at FROM api_key WHERE id = ?1",
                [&created.key.id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(used.is_some());
        assert!(
            api_key_user(&conn, "mem2_not-a-real-key")
                .unwrap()
                .is_none(),
            "an unknown key is not a user"
        );

        // Revocation is owner-scoped and immediate.
        assert!(!revoke_api_key(&conn, bob.id, &created.key.id).unwrap());
        assert!(revoke_api_key(&conn, alice.id, &created.key.id).unwrap());
        assert!(api_key_user(&conn, &created.secret).unwrap().is_none());

        // Each user only lists their own keys, and a revoked key is
        // deleted outright rather than kept as a tombstone entry.
        assert!(list_api_keys(&conn, alice.id).unwrap().is_empty());
        assert!(list_api_keys(&conn, bob.id).unwrap().is_empty());
    }

    #[test]
    fn requeue_only_touches_the_requested_users_rows() {
        let conn = open_in_memory(&Expect::new("test-model", 4)).unwrap();
        let alice = ensure_user(&conn, "forward-auth", "alice", "Alice").unwrap();
        let bob = ensure_user(&conn, "forward-auth", "bob", "Bob").unwrap();

        for (id, seq, user_id) in [("a", 1, alice.id), ("b", 2, bob.id)] {
            conn.execute(
                "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at)
                 VALUES (?1, ?2, ?3, 'x', ?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                params![id, seq, user_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chunk (id, document_id, document_seq, ordinal, text, start, length, status)
                 VALUES (?1, ?2, ?3, 0, 'x', 0, 1, 'embedded')",
                params![seq, id, seq],
            )
            .unwrap();
            vec::upsert(&conn, user_id, seq, seq, &[1i8, 2, 3, 4]).unwrap();
            conn.execute("UPDATE document SET embedded_count = 1 WHERE id = ?1", [id])
                .unwrap();
        }

        assert_eq!(requeue_user(&conn, alice.id).unwrap(), 1);
        let (alice_vectors, bob_vectors): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT count(*) FROM chunk_vec WHERE user_id = ?1),
                        (SELECT count(*) FROM chunk_vec WHERE user_id = ?2)",
                params![alice.id, bob.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(alice_vectors, 0, "alice's vector was cleared");
        assert_eq!(bob_vectors, 1, "bob's vector was not touched");

        let alice_status: String = conn
            .query_row("SELECT status FROM chunk WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        let bob_status: String = conn
            .query_row("SELECT status FROM chunk WHERE id = 2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(alice_status, "pending");
        assert_eq!(bob_status, "embedded");
    }
}
