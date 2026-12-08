//! Document and chunk storage.
//!
//! Everything here is synchronous SQL over one connection; concurrency comes from
//! [`crate::sqlite::with_conn`], which keeps the mutex off the async runtime.
//! No HTTP happens in this module.

use crate::chunk::Chunk;
use crate::search::{FilterQuery, Filters};
use crate::taxonomy::{self, TagKind, TagVariant};
use crate::tier::{self, StorageTier, TierError};
use crate::time;
use crate::vec;
use anyhow::{Context as _, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::time::Duration;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_RUNNING: &str = "running";
pub const STATUS_EMBEDDED: &str = "embedded";
pub const STATUS_FAILED: &str = "failed";
pub const STATUS_DEAD: &str = "dead";

/// Document job kinds. A job is one background stage for one document; adding a
/// stage is a new kind, not another set of columns on `document`.
pub const JOB_TAG: &str = "tag";
pub const JOB_SUMMARY: &str = "summary";

/// Document job states. A job starts `pending`; a worker takes it to `running`,
/// then `done` or back to `failed` for a later attempt, and finally `dead` when
/// the attempt budget is spent. `skipped` marks a document that is explicitly not
/// eligible for the stage (a verbatim capture, for tagging).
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
/// retries: tags are a convenience, and a decisions endpoint that is down should
/// not consume the small box's request budget all afternoon.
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
        JOB_TAG | JOB_SUMMARY => Ok(JobPolicy {
            max_attempts: JOB_MAX_ATTEMPTS,
            backoff_secs: JOB_BACKOFF_SECS,
        }),
        other => Err(anyhow!("unknown document job kind {other:?}")),
    }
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
            "SELECT id, display_name, retention_seeded
             FROM user WHERE issuer = ?1 AND subject = ?2",
            params![issuer, subject],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? != 0,
                ))
            },
        )
        .optional()
        .context("look up user")?;

    if let Some((id, current_name, retention_seeded)) = found {
        if current_name != display_name {
            conn.execute(
                "UPDATE user SET display_name = ?1 WHERE id = ?2",
                params![display_name, id],
            )
            .context("refresh user display name")?;
        }
        if !retention_seeded {
            seed_retention_if_needed(conn, id)?;
        }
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
    // A first login materialises the starter retention policy too, so the
    // archive begins maintaining itself without a visit to the retention page.
    seed_retention_if_needed(conn, id)?;
    Ok(User {
        id,
        issuer: issuer.to_string(),
        subject: subject.to_string(),
        display_name: display_name.to_string(),
    })
}

/// Claims the one-time default policy for a user and inserts it. The claim is a
/// single conditional update, so two concurrent first requests cannot both seed.
/// A failed insert releases the claim so the next request can retry.
fn seed_retention_if_needed(conn: &Connection, user_id: i64) -> Result<()> {
    let claimed = conn
        .execute(
            "UPDATE user SET retention_seeded = 1
             WHERE id = ?1 AND retention_seeded = 0",
            [user_id],
        )
        .context("claim retention seed")?;
    if claimed == 0 {
        return Ok(());
    }
    // An upgraded archive may already have hand-written rules. Keep them: the
    // starter policy is for users who never configured retention, not a reset.
    if !list_retention_rules(conn, user_id)
        .context("read retention rules before seeding")?
        .is_empty()
    {
        return Ok(());
    }
    if let Err(error) = replace_retention_rules(conn, user_id, &crate::retention::default_rules()) {
        let _ = conn.execute(
            "UPDATE user SET retention_seeded = 0 WHERE id = ?1",
            [user_id],
        );
        return Err(error);
    }
    Ok(())
}

/// Characters of a newly minted key that stay readable. The prefix is shown in
/// key lists so a person can tell two keys apart without ever seeing the secret
/// again; it is deliberately long enough to be distinctive, not to be a secret.
pub const API_KEY_PREFIX_CHARS: usize = 12;

/// A stored API key. Only the hash and the prefix exist in the database; the
/// secret itself is returned once by [`create_api_key`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiKey {
    pub id: String,
    pub user_id: i64,
    pub name: String,
    pub prefix: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
}

/// A freshly minted key: the only time the secret is available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
            revoked_at: None,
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
             WHERE k.key_hash = ?1 AND k.revoked_at IS NULL",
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
            "SELECT id, user_id, name, prefix, created_at, last_used_at, revoked_at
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
                revoked_at: r.get(6)?,
            })
        })
        .context("read api keys")?;
    rows.collect::<Result<_, _>>().context("collect api keys")
}

/// Revokes one of a user's keys. Returns false when the id does not belong to
/// this user, so the caller can answer 404 without revealing another user's key.
pub fn revoke_api_key(conn: &Connection, user_id: i64, id: &str) -> Result<bool> {
    let changed = conn
        .execute(
            "UPDATE api_key SET revoked_at = ?1
             WHERE id = ?2 AND user_id = ?3 AND revoked_at IS NULL",
            params![time::now_iso(), id, user_id],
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

/// Renames one label on every document the user owns.
///
/// The target label is removed first so that a rename merges into an existing
/// label instead of being silently ignored by the primary key. Returns the number
/// of documents whose label changed.
pub fn rename_tag(
    conn: &Connection,
    user_id: i64,
    kind: &str,
    from: &str,
    to: &str,
) -> Result<u64> {
    if from == to {
        return Ok(0);
    }
    let tx = conn.unchecked_transaction().context("begin tag rename")?;
    tx.execute(
        "DELETE FROM document_tag
         WHERE kind = ?1 AND label = ?2
           AND document_id IN (SELECT id FROM document WHERE user_id = ?3)",
        params![kind, to, user_id],
    )
    .context("clear renamed tag target")?;
    let changed = tx
        .execute(
            "UPDATE document_tag SET label = ?1
             WHERE kind = ?2 AND label = ?3
               AND document_id IN (SELECT id FROM document WHERE user_id = ?4)",
            params![to, kind, from, user_id],
        )
        .context("rename tag")?;
    tx.commit().context("commit tag rename")?;
    Ok(changed as u64)
}

/// Removes one label from every document the user owns.
pub fn delete_tag(conn: &Connection, user_id: i64, kind: &str, label: &str) -> Result<u64> {
    let changed = conn
        .execute(
            "DELETE FROM document_tag
             WHERE kind = ?1 AND label = ?2
               AND document_id IN (SELECT id FROM document WHERE user_id = ?3)",
            params![kind, label, user_id],
        )
        .context("delete tag")?;
    Ok(changed as u64)
}

/// How the server treats a captured body.
///
/// `Verbatim` stores the bytes exactly and derives no indexes: no FTS row, no
/// chunks or embeddings, and the tag worker leaves it alone. It requires an
/// `external_id`, because a verbatim body with no stable key would collide with
/// content-addressed prose captures in the hash lookup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Stable client-owned identity. Empty/absent means content-addressed by hash.
    #[serde(default)]
    pub external_id: Option<String>,
    /// `prose` (default) or `verbatim`.
    #[serde(default)]
    pub processing: Option<String>,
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
    /// Which identity path produced this outcome.
    pub matched_by: MatchedBy,
    /// Semantic coverage: false while some chunks still need embedding.
    pub embedded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    IdempotencyKey,
    ExternalId,
    ContentHash,
    None,
}

/// One label attached to a document. `kind` names the question that produced it
/// (`topic`, `durability`, `language`); `label` is the answer and the only part the
/// `?tags=` filter looks at.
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
    /// Labels attached by the background tag worker. Empty while tagging is
    /// pending, disabled, or has failed.
    pub tags: Vec<Tag>,
}

/// `document` plus its body, when one is still stored.
#[derive(Debug, Clone, Serialize)]
pub struct DocBody {
    pub id: String,
    pub seq: i64,
    /// `None` once the text has been discarded (`semantic`/`stub`); an
    /// `archived` body is decompressed before it reaches here.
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
    pub tags: Vec<Tag>,
}

/// One age-based retention rule: after `after_days`, documents that match
/// `filters` move to `target_tier`.
///
/// The filter is the same wire shape `/search` and `/documents` accept, so a user
/// can write "everything tagged `reference` older than a year" without a second
/// query language.
#[derive(Debug, Clone, Serialize)]
pub struct RetentionRule {
    pub id: String,
    pub name: String,
    pub after_days: i64,
    pub target_tier: StorageTier,
    pub filters: FilterQuery,
    pub enabled: bool,
}

/// A rule as submitted by a client, before the store mints or keeps its id.
#[derive(Debug, Clone)]
pub struct RetentionRuleDraft {
    pub id: Option<String>,
    pub name: String,
    pub after_days: i64,
    pub target_tier: StorageTier,
    pub filters: FilterQuery,
    pub enabled: bool,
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

    // A refresh replaces the body, so every label derived from the old text is no
    // longer true. Clearing them here (in the capture transaction) means the
    // worker's body-hash guard is a second line of defence, not the only one.
    tx.execute("DELETE FROM document_tag WHERE document_id = ?1", [id])
        .context("clear stale tags")?;

    tx.execute(
        "INSERT INTO document (id, seq, user_id, body, body_z, body_hash, title, url, external_id,
                               domain, source_type, captured_at, updated_at, word_count,
                               chunk_count, embedded_count, storage_tier, summary)
         VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12, ?13, 0, 'full', NULL)
         ON CONFLICT (id) DO UPDATE SET
           seq            = excluded.seq,
           user_id        = excluded.user_id,
           body           = excluded.body,
           body_z         = NULL,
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
           summary        = NULL",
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
        ],
    )
    .context("insert document row")?;

    // A refresh replaces the body, so every result derived from the old text —
    // labels, preview — is no longer true. Resetting the jobs here (inside the
    // capture transaction) means each worker's body-hash guard is a second line
    // of defence, not the only one.
    for kind in [JOB_TAG, JOB_SUMMARY] {
        tx.execute(
            "INSERT INTO document_job (document_id, kind, status, attempts)
             VALUES (?1, ?2, ?3, 0)
             ON CONFLICT (document_id, kind) DO UPDATE SET
               status       = excluded.status,
               attempts     = 0,
               next_attempt = NULL,
               error        = NULL,
               body_hash    = NULL",
            params![id, kind, job_status],
        )
        .with_context(|| format!("reset {kind} job"))?;
    }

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

/// Lists one user's documents, newest first, narrowed by `filters`.
pub fn list_documents(
    conn: &Connection,
    user_id: i64,
    limit: i64,
    offset: i64,
    filters: &Filters,
) -> Result<Vec<Doc>> {
    let mut sql = String::from(
        "SELECT d.id, d.seq, d.title, d.url, d.external_id, d.domain, d.source_type,
                d.captured_at, d.updated_at, d.word_count, d.chunk_count, d.embedded_count,
                d.storage_tier, d.summary
         FROM document d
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
    if !filters.tags.is_empty() {
        let placeholders = (0..filters.tags.len())
            .map(|i| format!("?{}", index + i))
            .collect::<Vec<_>>()
            .join(", ");
        if filters.tag_mode == crate::search::TagMode::All {
            sql.push_str(&format!(
                " AND (SELECT count(DISTINCT lower(t.label)) FROM document_tag t
                       WHERE t.document_id = d.id AND lower(t.label) IN ({placeholders})) = {}",
                filters.tags.len()
            ));
        } else {
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM document_tag t
                       WHERE t.document_id = d.id AND lower(t.label) IN ({placeholders}))"
            ));
        }
        index += filters.tags.len();
        for tag in &filters.tags {
            args.push(Box::new(tag.clone()));
        }
    }
    sql.push_str(&format!(
        " AND (?{index} IS NULL OR d.external_id = ?{index})"
    ));
    args.push(Box::new(filters.external_id.clone()));
    index += 1;
    sql.push_str(&format!(" AND (?{index} IS NULL OR d.url = ?{index})"));
    args.push(Box::new(filters.url.clone()));
    index += 1;
    sql.push_str(&format!(
        " ORDER BY d.seq DESC LIMIT ?{index} OFFSET ?{}",
        index + 1
    ));
    args.push(Box::new(limit));
    args.push(Box::new(offset));

    let mut stmt = conn.prepare(&sql).context("prepare document list")?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), map_doc)
        .context("run document list")?;
    let mut docs: Vec<Doc> = rows
        .collect::<Result<_, _>>()
        .context("read document list")?;

    let ids: Vec<String> = docs.iter().map(|d| d.id.clone()).collect();
    let mut tags = tags_for(conn, user_id, &ids)?;
    for doc in &mut docs {
        let id = doc.id.clone();
        doc.tags = tags.remove(&id).unwrap_or_default();
    }
    Ok(docs)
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
        tags: Vec::new(),
    })
}

pub fn get_document(conn: &Connection, user_id: i64, id: &str) -> Result<Option<DocBody>> {
    let row = conn
        .query_row(
            "SELECT id, seq, body, body_z, title, url, external_id, domain, source_type,
                    captured_at, updated_at, word_count, chunk_count, embedded_count,
                    storage_tier, summary
             FROM document WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
            |r| {
                let chunk_count: i64 = r.get(12)?;
                let embedded_count: i64 = r.get(13)?;
                let tier: String = r.get(14)?;
                let storage_tier = StorageTier::parse(&tier).unwrap_or(StorageTier::Full);
                let body: String = r.get(2)?;
                let body_z: Option<Vec<u8>> = r.get(3)?;
                let body = tier::visible_body(&body, body_z.as_deref())
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
                Ok(DocBody {
                    id: r.get(0)?,
                    seq: r.get(1)?,
                    body,
                    title: r.get(4)?,
                    url: r.get(5)?,
                    external_id: r.get(6)?,
                    domain: r.get(7)?,
                    source_type: r.get(8)?,
                    captured_at: r.get(9)?,
                    updated_at: r.get(10)?,
                    word_count: r.get(11)?,
                    chunk_count,
                    embedded_count,
                    embedded: embedded_count == chunk_count,
                    storage_tier,
                    summary: r.get(15)?,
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
    let mut tags = tags_for(conn, user_id, std::slice::from_ref(&id))?;
    doc.tags = tags.remove(&id).unwrap_or_default();
    Ok(Some(doc))
}

/// Deletes one of a user's documents, its chunks, its vectors and its FTS row.
pub fn delete_document(conn: &Connection, user_id: i64, id: &str) -> Result<Option<i64>> {
    let Some((seq, _)) = find_document(conn, user_id, id)? else {
        return Ok(None);
    };
    let tx = conn.unchecked_transaction().context("begin delete")?;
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
) -> Result<Option<StorageTier>> {
    let tx = conn.unchecked_transaction().context("begin tier change")?;
    let row = tx
        .query_row(
            "SELECT seq, body, body_z, storage_tier, title, domain, source_type, captured_at
             FROM document WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()
        .context("read document for tier change")?;
    let Some((seq, body, body_z, raw_tier, title, domain, source_type, captured_at)) = row else {
        return Ok(None);
    };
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

    // Both dropping tiers make the document invisible to full text search. Only
    // allow it when the semantic leg covers every chunk; otherwise the document
    // would have no searchable surface left.
    //
    // `stub` is exempt: it is the explicit "forget the content" move, and a
    // person may want it even for a document whose embeddings failed.
    if target == StorageTier::Archived || target == StorageTier::Semantic {
        if target == StorageTier::Semantic && chunks == 0 {
            return Err(TierError::NoChunks.into());
        }
        if chunks > 0 {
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
        }
    }

    let body = tier::visible_body(&body, body_z.as_deref())?;
    match target {
        StorageTier::Full => {
            // The only backwards move the ladder allows.
            let body = body.context("archived document has no body to restore")?;
            tx.execute(
                "UPDATE document SET body = ?2, body_z = NULL, storage_tier = 'full'
                 WHERE id = ?1 AND user_id = ?3",
                params![id, body, user_id],
            )
            .context("restore document body")?;
            // The chunk boundaries were preserved, so refilling the text from
            // `(start, length)` keeps every vector attached to the same chunk.
            tx.execute(
                "UPDATE chunk SET text = substr(?2, start + 1, length) WHERE document_id = ?1",
                params![id, body],
            )
            .context("restore chunk text")?;
            if chunks > 0 {
                // A verbatim document never had an FTS row, so restoring one
                // must not silently make it text-searchable.
                tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
                    .context("clear fts row")?;
                tx.execute(
                    "INSERT INTO document_fts (rowid, body, title, document_id, domain, source_type, captured_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![seq, body, title, id, domain, source_type, captured_at],
                )
                .context("restore fts row")?;
            }
        }
        StorageTier::Archived => {
            let body = body.context("document has no body to archive")?;
            let compressed = tier::compress(&body)?;
            tx.execute(
                "UPDATE document SET body = '', body_z = ?2, storage_tier = 'archived'
                 WHERE id = ?1 AND user_id = ?3",
                params![id, compressed, user_id],
            )
            .context("archive document body")?;
            tx.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
                .context("delete fts row")?;
            // The text is reconstructable from the compressed body, so no chunk
            // needs its own copy while the document is cold.
            tx.execute("UPDATE chunk SET text = '' WHERE document_id = ?1", [id])
                .context("blank chunk text")?;
        }
        StorageTier::Semantic => {
            tx.execute(
                "UPDATE document SET body = '', body_z = NULL, storage_tier = 'semantic'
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
                "UPDATE document SET body = '', body_z = NULL, storage_tier = 'stub',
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
        tx.execute(
            "UPDATE document_job SET status = 'skipped', next_attempt = NULL, error = NULL
             WHERE document_id = ?1 AND kind = ?2 AND status IN ('pending', 'failed')",
            params![id, JOB_SUMMARY],
        )
        .context("skip summary job without text")?;
    }
    tx.commit().context("commit tier change")?;
    Ok(Some(target))
}

/// Deletes every document one user owns, with its chunks, vectors, FTS rows,
/// tags and idempotency records. Other users are left untouched.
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
    // Chunks and document tags cascade from the document rows.
    let deleted = tx
        .execute("DELETE FROM document WHERE user_id = ?1", [user_id])
        .context("delete document rows")?;
    tx.commit().context("commit delete all")?;
    Ok(deleted as u64)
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

/// Loads the tags of several documents in one query, keyed by document id.
///
/// Ordering by `kind, label` makes the response stable: the UI renders tags in
/// returned order, and a filter that reorders on every request looks broken.
pub fn tags_for(
    conn: &Connection,
    user_id: i64,
    ids: &[String],
) -> Result<HashMap<String, Vec<Tag>>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = ids
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let owner = ids.len() + 1;
    let sql = format!(
        "SELECT document_id, kind, label FROM document_tag \
         WHERE document_id IN ({placeholders}) \
           AND document_id IN (SELECT id FROM document WHERE user_id = ?{owner}) \
         ORDER BY kind, label"
    );
    let mut stmt = conn.prepare(&sql).context("prepare tag lookup")?;
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = ids
        .iter()
        .map(|id| Box::new(id.clone()) as Box<dyn rusqlite::ToSql>)
        .collect();
    args.push(Box::new(user_id));
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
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

/// Every tag label one user has in use, with their document count. The UI turns
/// this into the filter menu; it is also the cheapest way to see whether tagging is
/// working.
pub fn list_tags(conn: &Connection, user_id: i64) -> Result<Vec<TagCount>> {
    let mut stmt = conn
        .prepare(
            "SELECT t.kind, t.label, count(*) FROM document_tag t \
             JOIN document d ON d.id = t.document_id \
             WHERE d.user_id = ?1 \
             GROUP BY t.kind, t.label ORDER BY t.kind, count(*) DESC, t.label",
        )
        .context("prepare tag list")?;
    let rows = stmt
        .query_map([user_id], |r| {
            Ok(TagCount {
                kind: r.get(0)?,
                label: r.get(1)?,
                count: r.get(2)?,
            })
        })
        .context("read tag counts")?;
    rows.collect::<Result<_, _>>().context("collect tag counts")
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

/// The caller's tag kinds and their variants, in display order.
pub fn list_tag_kinds(conn: &Connection, user_id: i64) -> Result<Vec<TagKind>> {
    let mut kinds = {
        let mut stmt = conn
            .prepare(
                "SELECT kind, title, instructions, required FROM user_tag_kind
                 WHERE user_id = ?1
                 ORDER BY position, kind",
            )
            .context("prepare kind list")?;
        let rows = stmt
            .query_map([user_id], |r| {
                Ok(TagKind {
                    kind: r.get(0)?,
                    title: r.get(1)?,
                    instructions: r.get(2)?,
                    required: r.get(3)?,
                    variants: Vec::new(),
                })
            })
            .context("read kinds")?;
        rows.collect::<Result<Vec<_>, _>>()
            .context("collect kinds")?
    };

    let mut variants = conn
        .prepare(
            "SELECT label, description FROM user_tag_variant
             WHERE user_id = ?1 AND kind = ?2
             ORDER BY position, label",
        )
        .context("prepare variant list")?;
    for kind in &mut kinds {
        let rows = variants
            .query_map(params![user_id, kind.kind], |r| {
                Ok(TagVariant {
                    label: r.get(0)?,
                    description: r.get(1)?,
                })
            })
            .context("read variants")?;
        kind.variants = rows
            .collect::<Result<Vec<_>, _>>()
            .context("collect variants")?;
    }
    Ok(kinds)
}

/// Seeds a user who has never edited their taxonomy from the configured
/// defaults, then returns the stored list. Labels that predate the taxonomy
/// (migrated manual tags) may already be present, so only the missing defaults
/// are added.
pub fn ensure_tag_kinds(
    conn: &Connection,
    user_id: i64,
    defaults: &[TagKind],
) -> Result<Vec<TagKind>> {
    let seeded: bool = conn
        .query_row(
            "SELECT taxonomy_seeded FROM user WHERE id = ?1",
            [user_id],
            |r| r.get(0),
        )
        .optional()
        .context("read taxonomy seed marker")?
        .unwrap_or(false);
    let existing = list_tag_kinds(conn, user_id)?;
    if seeded && !existing.is_empty() {
        return Ok(existing);
    }

    let kinds = taxonomy::seed_kinds(existing, defaults, seeded);
    replace_tag_kinds(conn, user_id, &kinds)?;
    Ok(kinds)
}

/// Replaces the caller's taxonomy in one transaction. Validation (kind slugs,
/// limits, allowed characters) happens in the HTTP layer.
pub fn replace_tag_kinds(conn: &Connection, user_id: i64, kinds: &[TagKind]) -> Result<()> {
    let tx = conn
        .unchecked_transaction()
        .context("begin taxonomy replace")?;
    tx.execute("DELETE FROM user_tag_variant WHERE user_id = ?1", [user_id])
        .context("clear variants")?;
    tx.execute("DELETE FROM user_tag_kind WHERE user_id = ?1", [user_id])
        .context("clear kinds")?;
    {
        let mut insert_kind = tx
            .prepare(
                "INSERT INTO user_tag_kind
                   (user_id, kind, title, instructions, required, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .context("prepare kind insert")?;
        let mut insert_variant = tx
            .prepare(
                "INSERT INTO user_tag_variant
                   (user_id, kind, label, description, position)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .context("prepare variant insert")?;
        for (position, kind) in kinds.iter().enumerate() {
            insert_kind
                .execute(params![
                    user_id,
                    kind.kind,
                    kind.title,
                    kind.instructions,
                    kind.required,
                    position as i64
                ])
                .with_context(|| format!("insert kind {}", kind.kind))?;
            for (variant_position, variant) in kind.variants.iter().enumerate() {
                insert_variant
                    .execute(params![
                        user_id,
                        kind.kind,
                        variant.label,
                        variant.description,
                        variant_position as i64
                    ])
                    .with_context(|| {
                        format!("insert variant {} for {}", variant.label, kind.kind)
                    })?;
            }
        }
    }
    tx.execute(
        "UPDATE user SET taxonomy_seeded = 1 WHERE id = ?1",
        [user_id],
    )
    .context("mark taxonomy seeded")?;
    tx.commit().context("commit taxonomy replace")?;
    Ok(())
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

/// Stores the tags of a claimed document, unless its body changed while the
/// decisions call was in flight. Returns `false` when the guard rejected the
/// write.
pub fn finish_tags(
    conn: &Connection,
    document_id: &str,
    body_hash: &str,
    tags: &[Tag],
) -> Result<bool> {
    let tx = conn.unchecked_transaction().context("begin tag finish")?;
    let changed = finish_job(&tx, document_id, JOB_TAG, body_hash)?;
    if !changed {
        tx.commit().context("commit skipped tag finish")?;
        return Ok(false);
    }

    // A tagging pass replaces every label on the document; the topic list is the
    // only user-managed vocabulary.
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

/// One user's retention rules, oldest first, with a stable order for the UI.
pub fn list_retention_rules(conn: &Connection, user_id: i64) -> Result<Vec<RetentionRule>> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, after_days, target_tier, filters, enabled
             FROM retention_rule WHERE user_id = ?1
             ORDER BY after_days, name",
        )
        .context("prepare retention rule list")?;
    let rows = stmt
        .query_map([user_id], |r| {
            let raw_tier: String = r.get(3)?;
            let raw_filters: String = r.get(4)?;
            Ok(RetentionRule {
                id: r.get(0)?,
                name: r.get(1)?,
                after_days: r.get(2)?,
                target_tier: StorageTier::parse(&raw_tier).unwrap_or(StorageTier::Full),
                filters: serde_json::from_str(&raw_filters).unwrap_or_default(),
                enabled: r.get::<_, i64>(5)? != 0,
            })
        })
        .context("read retention rules")?;
    rows.collect::<Result<_, _>>()
        .context("collect retention rules")
}

/// Replaces one user's rule list. A submitted id is kept when it is already the
/// caller's; a new rule gets a fresh one. Everything runs in one transaction, so
/// a rejected rule cannot leave a half-edited list behind.
pub fn replace_retention_rules(
    conn: &Connection,
    user_id: i64,
    drafts: &[RetentionRuleDraft],
) -> Result<Vec<RetentionRule>> {
    let tx = conn
        .unchecked_transaction()
        .context("begin retention replace")?;
    // Only an id this user already owns may survive the replacement; anything
    // else would collide with another user's row (or a stale one).
    let existing: Vec<String> = tx
        .prepare("SELECT id FROM retention_rule WHERE user_id = ?1")
        .context("prepare existing rule ids")?
        .query_map([user_id], |r| r.get(0))
        .context("read existing rule ids")?
        .collect::<Result<_, _>>()
        .context("collect existing rule ids")?;
    tx.execute("DELETE FROM retention_rule WHERE user_id = ?1", [user_id])
        .context("clear retention rules")?;
    let now = time::now_iso();
    // A client that repeated an id would otherwise hit the primary key; treat
    // the repeat as a new rule instead of failing the whole replacement.
    let mut kept = std::collections::HashSet::new();
    for draft in drafts {
        let id = draft
            .id
            .clone()
            .filter(|id| existing.contains(id) && kept.insert(id.clone()))
            .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
        let filters = serde_json::to_string(&draft.filters).context("serialize rule filters")?;
        tx.execute(
            "INSERT INTO retention_rule
               (id, user_id, name, after_days, target_tier, filters, enabled, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                user_id,
                draft.name,
                draft.after_days,
                draft.target_tier.as_str(),
                filters,
                draft.enabled as i64,
                now
            ],
        )
        .with_context(|| format!("insert retention rule {}", draft.name))?;
    }
    tx.commit().context("commit retention replace")?;
    list_retention_rules(conn, user_id)
}

/// Users that have at least one enabled rule, so the worker does not scan the
/// whole user table every tick.
pub fn retention_users(conn: &Connection) -> Result<Vec<i64>> {
    let mut stmt = conn
        .prepare("SELECT DISTINCT user_id FROM retention_rule WHERE enabled = 1")
        .context("prepare retention owners")?;
    let rows = stmt
        .query_map([], |r| r.get::<_, i64>(0))
        .context("read retention owners")?;
    rows.collect::<Result<_, _>>()
        .context("collect retention owners")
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

        // Each user only lists their own keys.
        let alice_keys = list_api_keys(&conn, alice.id).unwrap();
        assert_eq!(alice_keys.len(), 1);
        assert_eq!(alice_keys[0].id, created.key.id);
        assert!(alice_keys[0].revoked_at.is_some());
        assert!(list_api_keys(&conn, bob.id).unwrap().is_empty());
    }

    #[test]
    fn a_new_user_starts_with_the_ephemeral_retention_policy() {
        let conn = open_in_memory(&Expect::new("test-model", 4)).unwrap();
        let alice = ensure_user(&conn, "forward-auth", "alice", "Alice").unwrap();

        let rules = list_retention_rules(&conn, alice.id).unwrap();
        assert_eq!(rules.len(), 3);
        assert!(rules.iter().all(|rule| rule.enabled));
        assert_eq!(
            rules
                .iter()
                .map(|rule| (rule.after_days, rule.target_tier))
                .collect::<Vec<_>>(),
            vec![
                (7, StorageTier::Archived),
                (365, StorageTier::Semantic),
                (730, StorageTier::Stub),
            ]
        );

        // A later login neither duplicates the policy nor revives a deliberate clear.
        ensure_user(&conn, "forward-auth", "alice", "Alice").unwrap();
        assert_eq!(list_retention_rules(&conn, alice.id).unwrap().len(), 3);
        replace_retention_rules(&conn, alice.id, &[]).unwrap();
        ensure_user(&conn, "forward-auth", "alice", "Alice").unwrap();
        assert!(list_retention_rules(&conn, alice.id).unwrap().is_empty());

        // An archive upgraded with its own rules keeps them instead of being
        // reset to the starter policy.
        replace_retention_rules(
            &conn,
            alice.id,
            &[RetentionRuleDraft {
                id: None,
                name: "my policy".into(),
                after_days: 30,
                target_tier: StorageTier::Stub,
                filters: FilterQuery::default(),
                enabled: true,
            }],
        )
        .unwrap();
        conn.execute(
            "UPDATE user SET retention_seeded = 0 WHERE id = ?1",
            [alice.id],
        )
        .unwrap();
        ensure_user(&conn, "forward-auth", "alice", "Alice").unwrap();
        let rules = list_retention_rules(&conn, alice.id).unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].name, "my policy");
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
