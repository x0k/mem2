//! SQLite storage: schema migrations, connection setup and the shared connection.
//!
//! A new database applies the current schema; an existing one applies only the
//! migrations it has not recorded yet. The migration list contains the current
//! shape rather than the history of old iterations.
//!
//! `vec0` is a virtual table, so [`open`] registers the sqlite-vec extension as
//! an automatic extension before any SQL runs; that also covers the connections
//! SQLite opens internally for `VACUUM` and `backup()`.

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::capture::{CaptureOutcome, Prepared};
use crate::config::Config;
use crate::persistence::{Store, TextIndex, VectorIndex};
use crate::schema::{
    Expect, KEY_EMBEDDING_DIM, KEY_EMBEDDING_MODEL, KEY_SCHEMA_VERSION, SCHEMA_VERSION,
};
use crate::search::{ChunkMatch, DocMeta, Filters, SearchRequest, TextRow};
use crate::store::{
    self, ApiKey, Counts, Doc, DocBody, NewApiKey, NewSession, PendingChunk, PendingJob, Session,
    Staged, User,
};
use crate::vec;
use crate::vec::Match as VectorMatch;

/// The complete SQLite schema. `document.seq` is the join key that ties a row to
/// its FTS rowid and to its vec0 metadata, so keep it monotonic and never reused.
const SCHEMA: &str = r#"
CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE user (
  id           INTEGER PRIMARY KEY,
  issuer       TEXT NOT NULL,
  subject      TEXT NOT NULL,
  display_name TEXT NOT NULL,
  created_at   TEXT NOT NULL,
  UNIQUE (issuer, subject)
);

-- The identity static-token requests map to. OIDC and forward-auth users are
-- inserted on first login.
INSERT INTO user (id, issuer, subject, display_name, created_at)
VALUES (1, 'static', 'default', 'default', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE document (
  id             TEXT    NOT NULL PRIMARY KEY,
  seq            INTEGER NOT NULL,
  user_id        INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
  body           TEXT    NOT NULL,
  body_hash      TEXT    NOT NULL,
  title          TEXT,
  url            TEXT,
  domain         TEXT,
  source_type    TEXT    NOT NULL DEFAULT 'note',
  captured_at    TEXT    NOT NULL,
  updated_at     TEXT    NOT NULL,
  word_count     INTEGER NOT NULL DEFAULT 0,
  chunk_count    INTEGER NOT NULL DEFAULT 0,
  embedded_count INTEGER NOT NULL DEFAULT 0,
  tag_state      TEXT    NOT NULL DEFAULT 'pending',
  tag_attempts   INTEGER NOT NULL DEFAULT 0,
  tag_after      TEXT,
  tag_error      TEXT
);

CREATE UNIQUE INDEX document_seq      ON document (seq);
CREATE INDEX        document_hash     ON document (user_id, body_hash);
CREATE INDEX        document_time     ON document (user_id, captured_at);
CREATE INDEX        document_domain   ON document (user_id, domain);
CREATE INDEX        document_user_seq ON document (user_id, seq DESC);
CREATE INDEX        document_url      ON document (user_id, url, seq DESC) WHERE url IS NOT NULL;
CREATE INDEX        document_tag_state ON document (tag_state, tag_after);

-- One row per chunk. `status` doubles as the embedding queue:
--   pending -> running -> embedded
--                   \-> failed -> dead (attempts exhausted)
-- Keeping the queue beside the text avoids a second copy of every chunk, and
-- makes "which chunks still need work" a single indexed scan.
CREATE TABLE chunk (
  id           INTEGER NOT NULL PRIMARY KEY,
  document_id  TEXT    NOT NULL REFERENCES document (id) ON DELETE CASCADE,
  document_seq INTEGER NOT NULL,
  ordinal      INTEGER NOT NULL,
  text         TEXT    NOT NULL,
  start        INTEGER NOT NULL,
  length       INTEGER NOT NULL,
  status       TEXT    NOT NULL DEFAULT 'pending',
  attempts     INTEGER NOT NULL DEFAULT 0,
  next_attempt TEXT,
  error        TEXT,
  UNIQUE (document_id, ordinal)
);

CREATE INDEX chunk_status ON chunk (status, next_attempt);
CREATE INDEX chunk_doc    ON chunk (document_seq, id);

-- Monotonic counter for document.seq. A table (not sqlite_sequence) because it
-- must survive FTS and vec0 churn and be bumpable inside the capture
-- transaction with one UPDATE ... RETURNING.
CREATE TABLE sequence (
  name  TEXT    NOT NULL PRIMARY KEY,
  value INTEGER NOT NULL
);
INSERT INTO sequence (name, value) VALUES ('doc', 0);

-- Captures are expensive (embeddings cost API calls), so a retried POST must not
-- create a second document. The key is the client's, the response is replayed
-- verbatim. [`crate::store::prune`] ages the table out.
CREATE TABLE idempotency (
  user_id     INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
  key         TEXT    NOT NULL,
  document_id TEXT    NOT NULL,
  created_at  TEXT    NOT NULL,
  response    TEXT    NOT NULL,
  PRIMARY KEY (user_id, key)
);
CREATE INDEX idempotency_time ON idempotency (created_at);
CREATE INDEX idempotency_doc  ON idempotency (document_id);

CREATE TABLE document_tag (
  document_id TEXT    NOT NULL REFERENCES document (id) ON DELETE CASCADE,
  kind        TEXT    NOT NULL,
  label       TEXT    NOT NULL,
  created_at  TEXT    NOT NULL,
  PRIMARY KEY (document_id, kind, label)
);

CREATE INDEX document_tag_label ON document_tag (label, document_id);

CREATE TABLE api_key (
  id           TEXT    NOT NULL PRIMARY KEY,
  user_id      INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
  name         TEXT    NOT NULL,
  key_hash     TEXT    NOT NULL UNIQUE,
  prefix       TEXT    NOT NULL,
  created_at   TEXT    NOT NULL,
  last_used_at TEXT,
  revoked_at   TEXT
);
CREATE INDEX api_key_user ON api_key (user_id, created_at);

-- Browser sessions. The primary key is the SHA-256 of the cookie value, so a
-- database leak does not hand out working sessions. `csrf_hash` is the SHA-256
-- of the CSRF token the SPA keeps in memory; the plaintext is never stored.
CREATE TABLE web_session (
  id               TEXT    NOT NULL PRIMARY KEY,
  user_id          INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
  csrf_hash        TEXT    NOT NULL,
  auth_fingerprint TEXT    NOT NULL DEFAULT '',
  created_at       TEXT    NOT NULL,
  last_seen_at     TEXT    NOT NULL,
  expires_at       TEXT    NOT NULL
);
CREATE INDEX web_session_user   ON web_session (user_id, created_at);
CREATE INDEX web_session_expiry ON web_session (expires_at);

-- trigram tokenizer: no stemmer, no language configuration, and it matches
-- substrings, which is what you actually want when searching a personal archive
-- of pages and notes you half-remember. Only body and title are indexed; the
-- rest is UNINDEXED payload so a query can filter and project without a join.
-- The rowid is document.seq, set explicitly on INSERT.
CREATE VIRTUAL TABLE document_fts USING fts5(
  body,
  title,
  document_id UNINDEXED,
  domain UNINDEXED,
  source_type UNINDEXED,
  captured_at UNINDEXED,
  tokenize = 'trigram'
);
"#;

type Migration = fn(&Connection, &Expect) -> Result<()>;

/// Ordered schema migrations. Version 1 is the initial schema; a future change
/// appends a new entry instead of editing this one, so existing databases keep
/// a real upgrade path.
const MIGRATIONS: &[(i64, Migration)] = &[
    (1, migration_1),
    (2, migration_2),
    (3, migration_3),
    (4, migration_4),
    (5, migration_5),
    (6, migration_6),
    (7, migration_7),
    (8, migration_8),
    (9, migration_9),
    (10, migration_10),
    (11, migration_11),
    (12, migration_12),
    (13, migration_13),
    (14, migration_14),
    (15, migration_15),
    (16, migration_16),
    (17, migration_17),
];

fn migration_1(conn: &Connection, expect: &Expect) -> Result<()> {
    conn.execute_batch(SCHEMA).context("create sqlite schema")?;
    conn.execute_batch(&create_vec_table(expect.dim))
        .context("create chunk_vec")?;
    set_meta(conn, KEY_EMBEDDING_MODEL, &expect.model)?;
    set_meta(conn, KEY_EMBEDDING_DIM, &expect.dim.to_string())?;
    Ok(())
}

/// Historical migration helper: normalises a former manual tag into a topic
/// label. The live topic machinery is gone; this remains so schema-2 databases
/// still upgrade correctly.
fn migrate_label(raw: &str) -> Option<String> {
    let mut label = String::new();
    for c in raw.trim().chars() {
        let c = c.to_ascii_lowercase();
        let c = if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            c
        } else {
            '-'
        };
        if label.len() == 32 {
            break;
        }
        label.push(c);
    }
    let label = label.trim_matches('-');
    (!label.is_empty()).then(|| label.to_string())
}

const MIGRATE_MAX_TOPICS: i64 = 12;

const MIGRATE_DURABILITIES: &[(&str, &str)] = &[
    ("evergreen", "reference material worth keeping indefinitely"),
    (
        "ephemeral",
        "news, an announcement, a sale, or a temporary update",
    ),
];

const MIGRATE_LANGUAGES: &[(&str, &str)] = &[
    ("english", "English"),
    ("german", "German"),
    ("french", "French"),
    ("spanish", "Spanish"),
    ("russian", "Russian"),
    ("chinese", "Chinese"),
    ("other", "any other language"),
];

/// Per-user topic lists. `MEM2_TOPICS` is only the seed for a user who has not
/// chosen a list yet; the tag worker reads the owner's rows, not the config.
///
/// Manual tags (`kind = 'user'`) are retired here: their labels join the owner's
/// topic list and the documents keep them as ordinary `topic` tags.
fn migration_2(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE user_topic (
           user_id     INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
           label       TEXT    NOT NULL,
           description TEXT    NOT NULL,
           position    INTEGER NOT NULL,
           PRIMARY KEY (user_id, label)
         );
         CREATE INDEX user_topic_order ON user_topic (user_id, position);
         ALTER TABLE user ADD COLUMN topics_seeded INTEGER NOT NULL DEFAULT 0;",
    )
    .context("create user_topic")?;

    let manual = {
        let mut stmt = conn
            .prepare(
                "SELECT d.user_id, t.document_id, t.label, t.created_at
                 FROM document_tag t JOIN document d ON d.id = t.document_id
                 WHERE t.kind = 'user'",
            )
            .context("prepare manual tag read")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .context("read manual tags")?;
        rows.collect::<Result<Vec<_>, _>>()
            .context("collect manual tags")?
    };

    let mut positions: HashMap<i64, i64> = HashMap::new();
    for (user_id, document_id, raw, created_at) in manual {
        let Some(label) = migrate_label(&raw) else {
            continue;
        };
        conn.execute(
            "INSERT OR IGNORE INTO document_tag (document_id, kind, label, created_at)
             VALUES (?1, 'topic', ?2, ?3)",
            rusqlite::params![document_id, label, created_at],
        )
        .context("convert manual tag")?;
        let next = positions.entry(user_id).or_insert(0);
        if *next >= MIGRATE_MAX_TOPICS {
            continue;
        }
        let added = conn
            .execute(
                "INSERT OR IGNORE INTO user_topic (user_id, label, description, position)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![user_id, label, label, 1000 + *next],
            )
            .context("add former manual tag to topics")?;
        if added > 0 {
            *next += 1;
        }
    }
    conn.execute("DELETE FROM document_tag WHERE kind = 'user'", [])
        .context("drop manual tags")?;
    Ok(())
}

/// Replaces the single topic list with per-user tag kinds and variants.
///
/// Every existing user keeps the labels they already had: the old `user_topic`
/// rows become the `topic` kind, and the two historical questions seed the
/// `durability` and `language` kinds. `taxonomy_seeded` carries the old marker, so
/// a user who never edited their list is still topped up from `MEM2_TOPICS`.
fn migration_3(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE user_tag_kind (
           user_id      INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
           kind         TEXT    NOT NULL,
           title        TEXT    NOT NULL,
           instructions TEXT    NOT NULL,
           required     INTEGER NOT NULL,
           position     INTEGER NOT NULL,
           PRIMARY KEY (user_id, kind)
         );
         CREATE INDEX user_tag_kind_order ON user_tag_kind (user_id, position);
         CREATE TABLE user_tag_variant (
           user_id     INTEGER NOT NULL,
           kind        TEXT    NOT NULL,
           label       TEXT    NOT NULL,
           description TEXT    NOT NULL,
           position    INTEGER NOT NULL,
           PRIMARY KEY (user_id, kind, label),
           FOREIGN KEY (user_id, kind)
             REFERENCES user_tag_kind (user_id, kind) ON DELETE CASCADE
         );
         CREATE INDEX user_tag_variant_order ON user_tag_variant (user_id, kind, position);
         ALTER TABLE user ADD COLUMN taxonomy_seeded INTEGER NOT NULL DEFAULT 0;",
    )
    .context("create taxonomy tables")?;

    let users: Vec<i64> = {
        let mut stmt = conn
            .prepare("SELECT id FROM user")
            .context("prepare taxonomy users")?;
        let rows = stmt
            .query_map([], |r| r.get(0))
            .context("read taxonomy users")?;
        rows.collect::<Result<Vec<_>, _>>()
            .context("collect taxonomy users")?
    };

    for user_id in users {
        let topics: Vec<(String, String)> = {
            let mut stmt = conn
                .prepare(
                    "SELECT label, description FROM user_topic
                     WHERE user_id = ?1 ORDER BY position, label",
                )
                .context("prepare topic migration")?;
            let rows = stmt
                .query_map([user_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .context("read topics to migrate")?;
            rows.collect::<Result<Vec<_>, _>>()
                .context("collect topics to migrate")?
        };

        let topic_instructions = if topics.iter().any(|(label, _)| label == "other") {
            "Choose the single main topic of this captured text. Pick the closest label; use `other` only when none of the topics fit."
        } else {
            "Choose the single main topic of this captured text. Pick the closest label."
        };
        // The tuple is (kind, title, instructions, required, variants); a named
        // struct would not make the migration clearer.
        #[allow(clippy::type_complexity)]
        let kinds: Vec<(&str, &str, &str, bool, Vec<(String, String)>)> = vec![
            ("topic", "Topic", topic_instructions, true, topics.clone()),
            (
                "durability",
                "Durability",
                "Is this timeless reference material, or a passing update that will be stale soon?",
                false,
                MIGRATE_DURABILITIES
                    .iter()
                    .map(|(l, d)| (l.to_string(), d.to_string()))
                    .collect(),
            ),
            (
                "language",
                "Language",
                "Which language is the text mainly written in?",
                false,
                MIGRATE_LANGUAGES
                    .iter()
                    .map(|(l, d)| (l.to_string(), d.to_string()))
                    .collect(),
            ),
        ];

        for (position, (kind, title, instructions, required, variants)) in kinds.iter().enumerate()
        {
            conn.execute(
                "INSERT INTO user_tag_kind
                   (user_id, kind, title, instructions, required, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    user_id,
                    kind,
                    title,
                    instructions,
                    required,
                    position as i64
                ],
            )
            .with_context(|| format!("migrate kind {kind}"))?;
            for (variant_position, (label, description)) in variants.iter().enumerate() {
                conn.execute(
                    "INSERT INTO user_tag_variant
                       (user_id, kind, label, description, position)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![user_id, kind, label, description, variant_position as i64],
                )
                .with_context(|| format!("migrate variant {label}"))?;
            }
        }
    }

    conn.execute("UPDATE user SET taxonomy_seeded = topics_seeded", [])
        .context("carry taxonomy seed marker")?;
    Ok(())
}

/// Client-chosen document identity. `external_id` is nullable: a capture that
/// does not supply one is content-addressed by `body_hash` instead. The partial
/// index keeps the old rows (all NULL) out of the uniqueness rule.
///
/// Existing web captures keep updating in place when a client sends the
/// canonical URL as its external id, so the latest row for each URL adopts that
/// URL as its key. Only the latest copy is backfilled, or duplicated URLs from
/// before dedupe existed would violate the unique index. URLs over the API's
/// 2048-byte key cap stay content-addressed.
fn migration_4(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "ALTER TABLE document ADD COLUMN external_id TEXT;
         UPDATE document SET external_id = url
          WHERE url IS NOT NULL
            AND length(CAST(url AS BLOB)) <= 2048
            AND seq = (SELECT max(d2.seq) FROM document d2
                        WHERE d2.user_id = document.user_id AND d2.url = document.url);
         CREATE UNIQUE INDEX document_external_id
           ON document (user_id, external_id) WHERE external_id IS NOT NULL;",
    )
    .context("add document.external_id")?;
    Ok(())
}

/// Storage tiers. `storage_tier` names how much of the document is kept;
/// `body_z` holds the gzipped body of an `archived` document, so `body` can be
/// emptied without losing the text. The index serves the retention worker's
/// "oldest documents still above this tier" scan.
fn migration_5(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "ALTER TABLE document ADD COLUMN storage_tier TEXT NOT NULL DEFAULT 'full';
         ALTER TABLE document ADD COLUMN body_z BLOB;
         CREATE INDEX document_tier ON document (user_id, storage_tier, captured_at);",
    )
    .context("add document.storage_tier")?;
    Ok(())
}

/// Age-based retention rules. `filters` is the JSON form of the same filter
/// fields `/search` accepts; `target_tier` is one of `archived`, `semantic` or
/// `stub`. The worker only looks at enabled rules, hence the partial index.
fn migration_6(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE retention_rule (
           id          TEXT    NOT NULL PRIMARY KEY,
           user_id     INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
           name        TEXT    NOT NULL,
           after_days  INTEGER NOT NULL,
           target_tier TEXT    NOT NULL,
           filters     TEXT    NOT NULL DEFAULT '{}',
           enabled     INTEGER NOT NULL DEFAULT 1,
           created_at  TEXT    NOT NULL
         );
         CREATE INDEX retention_rule_user ON retention_rule (user_id, enabled);",
    )
    .context("create retention_rule")?;
    Ok(())
}

/// Per-user marker for the starter retention policy. Separate from
/// `retention_rule` so an explicit clear is not undone on the next login: the
/// flag says "this user has been offered the defaults", not "this user has
/// rules".
fn migration_7(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch("ALTER TABLE user ADD COLUMN retention_seeded INTEGER NOT NULL DEFAULT 0;")
        .context("add retention seed marker")?;
    Ok(())
}

/// Moves the tag queue from four columns on `document` to a `document_job` row
/// keyed by kind. A second stage (description, extraction) is then a row rather
/// than another four columns, and each kind keeps its own attempts and backoff.
///
/// `running` rows become `failed` with no due time, matching what
/// `reset_running_jobs` does at startup; every other state is preserved.
fn migration_8(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE document_job (
           document_id  TEXT    NOT NULL REFERENCES document (id) ON DELETE CASCADE,
           kind         TEXT    NOT NULL,
           status       TEXT    NOT NULL DEFAULT 'pending',
           attempts     INTEGER NOT NULL DEFAULT 0,
           next_attempt TEXT,
           error        TEXT,
           body_hash    TEXT,
           PRIMARY KEY (document_id, kind)
         );
         CREATE INDEX document_job_queue ON document_job (kind, status, next_attempt);
         INSERT INTO document_job (document_id, kind, status, attempts, next_attempt, error)
           SELECT id, 'tag',
                  CASE WHEN tag_state = 'running' THEN 'failed' ELSE tag_state END,
                  tag_attempts,
                  CASE WHEN tag_state = 'running' THEN NULL ELSE tag_after END,
                  tag_error
           FROM document;
         DROP INDEX document_tag_state;
         ALTER TABLE document DROP COLUMN tag_state;
         ALTER TABLE document DROP COLUMN tag_attempts;
         ALTER TABLE document DROP COLUMN tag_after;
         ALTER TABLE document DROP COLUMN tag_error;",
    )
    .context("move tag queue to document_job")?;
    Ok(())
}

/// Adds the per-document summary and queues a summary job for documents that
/// still have text to summarise.
///
/// `archived` rows get a `pending` job too even though the worker only claims
/// `full`: restoring the text makes the job claimable, and a never-restored row
/// costs nothing. Rows without text (verbatim, `semantic`, `stub`) are `skipped`
/// so the queue says what happened instead of leaving them pending forever.
fn migration_9(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "ALTER TABLE document ADD COLUMN summary TEXT;
         INSERT INTO document_job (document_id, kind, status)
           SELECT id, 'summary',
                  CASE WHEN word_count > 0 AND storage_tier IN ('full', 'archived')
                       THEN 'pending' ELSE 'skipped' END
           FROM document;",
    )
    .context("add document summaries")?;
    Ok(())
}

/// Encounter tracking: the small amount of state that turns a capture stream
/// into a memory of what was seen.
///
/// `seen_count`/`last_seen_at` record re-encounters (a page captured again is not
/// a new memory); the default policy ignores them. `consolidate_after` is the
/// review deadline: a new capture makes the row due, another capture makes it due
/// again, and the consolidation worker settles it after the graph decides.
/// `NULL` means "already decided", so the worker's scan is a partial index over
/// pending rows only.
fn migration_10(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "ALTER TABLE document ADD COLUMN seen_count INTEGER NOT NULL DEFAULT 1;
         ALTER TABLE document ADD COLUMN last_seen_at TEXT;
         UPDATE document SET last_seen_at = captured_at;
         ALTER TABLE document ADD COLUMN consolidate_after TEXT;
         CREATE INDEX document_consolidate ON document (consolidate_after)
           WHERE consolidate_after IS NOT NULL;
         CREATE TABLE document_event (
           document_id TEXT NOT NULL REFERENCES document (id) ON DELETE CASCADE,
           kind        TEXT NOT NULL,
           PRIMARY KEY (document_id, kind)
         );",
    )
    .context("add encounter tracking")?;
    Ok(())
}

/// Retires the tagging, taxonomy and retention machinery.
///
/// The `archived` tier is gone, so rows that still hold a gzipped body are
/// restored to `full`: the body, the chunk text and the FTS row are all put
/// back, keeping the document searchable before the compression column drops.
/// The tag and retention tables and their seed markers are then removed.
fn migration_11(conn: &Connection, _expect: &Expect) -> Result<()> {
    let archived = {
        let mut stmt = conn
            .prepare(
                "SELECT id, seq, body_z, title, domain, source_type, captured_at, chunk_count
                 FROM document WHERE storage_tier = 'archived'",
            )
            .context("prepare archived read")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            })
            .context("read archived documents")?;
        rows.collect::<Result<Vec<_>, _>>()
            .context("collect archived documents")?
    };

    for (id, seq, body_z, title, domain, source_type, captured_at, chunk_count) in archived {
        let body = match body_z.as_deref() {
            Some(bytes) => crate::tier::decompress(bytes)?,
            None => String::new(),
        };
        conn.execute(
            "UPDATE document SET body = ?2, storage_tier = 'full' WHERE id = ?1",
            rusqlite::params![id, body],
        )
        .context("restore archived document")?;
        conn.execute(
            "UPDATE chunk SET text = substr(?2, start + 1, length) WHERE document_id = ?1",
            rusqlite::params![id, body],
        )
        .context("restore archived chunk text")?;
        conn.execute("DELETE FROM document_fts WHERE rowid = ?1", [seq])
            .context("clear archived fts row")?;
        if chunk_count > 0 {
            conn.execute(
                "INSERT INTO document_fts (rowid, body, title, document_id, domain, source_type, captured_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![seq, body, title, id, domain, source_type, captured_at],
            )
            .context("restore archived fts row")?;
        }
    }

    conn.execute_batch(
        "DELETE FROM document_job WHERE kind = 'tag';
         DROP TABLE IF EXISTS document_tag;
         DROP TABLE IF EXISTS user_tag_variant;
         DROP TABLE IF EXISTS user_tag_kind;
         DROP TABLE IF EXISTS user_topic;
         DROP TABLE IF EXISTS retention_rule;
         DROP INDEX IF EXISTS document_tier;
         ALTER TABLE document DROP COLUMN body_z;
         ALTER TABLE user DROP COLUMN retention_seeded;
         ALTER TABLE user DROP COLUMN taxonomy_seeded;
         ALTER TABLE user DROP COLUMN topics_seeded;",
    )
    .context("drop tagging and retention structures")?;
    Ok(())
}

/// Retires the client-reported attention table. Consolidation now counts only
/// encounters the server can observe for itself: captures.
fn migration_12(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch("DROP TABLE IF EXISTS document_event;")
        .context("drop attention events")?;
    Ok(())
}

/// The per-user consolidation graph. (Originally a missing row meant the
/// built-in default; schema v15 supersedes that by seeding a row per user.)
fn migration_13(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE consolidation_policy (
           user_id    INTEGER NOT NULL PRIMARY KEY REFERENCES user (id) ON DELETE CASCADE,
           pipeline   TEXT    NOT NULL,
           updated_at TEXT    NOT NULL
         );",
    )
    .context("create consolidation_policy")?;
    Ok(())
}

/// The readability numbers the extension computed in the page (root element,
/// characters, link density, paragraph count). They describe the captured
/// text only, and only a client that has them sends them: `NULL` means the
/// capture carried no quality numbers, which the readability policy node
/// treats as "not readable".
fn migration_14(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "ALTER TABLE document ADD COLUMN quality_root TEXT;
         ALTER TABLE document ADD COLUMN quality_chars INTEGER;
         ALTER TABLE document ADD COLUMN quality_link_density REAL;
         ALTER TABLE document ADD COLUMN quality_paragraphs INTEGER;",
    )
    .context("add capture quality numbers")?;
    Ok(())
}

/// Every user gets a stored policy row, seeded with the built-in default.
/// Before this migration a missing row *meant* the default, which forced
/// every reader to synthesise a fallback and invented a `custom` flag in the
/// API just to expose the absence. A row that always exists is the honest
/// shape: reset writes the default back instead of deleting state.
fn migration_15(conn: &Connection, _expect: &Expect) -> Result<()> {
    let default = serde_json::to_string(&crate::policy::default_pipeline())
        .context("serialise the default consolidation policy")?;
    conn.execute(
        "INSERT INTO consolidation_policy (user_id, pipeline, updated_at)
         SELECT id, ?1, ?2 FROM user
         WHERE id NOT IN (SELECT user_id FROM consolidation_policy)",
        rusqlite::params![default, crate::time::now_iso()],
    )
    .context("seed consolidation policies for existing users")?;
    Ok(())
}

/// Per-document categories from the fixed-question categorization job (topic,
/// durability, language — one label per kind). Existing prose documents still
/// at `full` get a pending job so the corpus categorizes itself; rows without
/// text are `skipped`, mirroring the summary backfill in migration 9. Labels
/// have no `created_at`: they are replaced wholesale on every refresh, so a
/// timestamp would only ever describe the latest run.
fn migration_16(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE document_category (
           document_id TEXT NOT NULL REFERENCES document (id) ON DELETE CASCADE,
           kind        TEXT NOT NULL,
           label       TEXT NOT NULL,
           PRIMARY KEY (document_id, kind)
         );
         CREATE INDEX document_category_label ON document_category (kind, label);
         INSERT INTO document_job (document_id, kind, status)
           SELECT id, 'categorize',
                  CASE WHEN word_count > 0 AND storage_tier = 'full'
                       THEN 'pending' ELSE 'skipped' END
           FROM document;",
    )
    .context("add document categories")?;
    Ok(())
}

/// Revoked API keys are deleted outright instead of kept as
/// tombstones, so purge the soft-revoked rows and drop the column.
/// Nothing references api_key rows, so deletion cannot dangle.
fn migration_17(conn: &Connection, _expect: &Expect) -> Result<()> {
    conn.execute_batch(
        "DELETE FROM api_key WHERE revoked_at IS NOT NULL;
         ALTER TABLE api_key DROP COLUMN revoked_at;",
    )
    .context("drop api_key.revoked_at")?;
    Ok(())
}

/// Registers sqlite-vec as an automatic extension: every new connection gets it,
/// including SQLite's internal ones. Process-wide, idempotent, runs once.
///
/// `sqlite_vec` declares its initialiser as a zero-argument `extern "C"` function
/// (C tolerates the difference) while rusqlite wants the three-argument
/// `sqlite3_extension_init` signature, hence the cast. It is the same cast the
/// sqlite-vec crate itself uses in its tests; spelling the target type out keeps
/// the intent readable and clippy's `missing_transmute_annotations` honest.
pub fn register_extension() -> Result<()> {
    // `anyhow::Error` is not `Clone`, so the outcome is cached as an optional
    // message: `None` means the extension is registered, and every later call
    // reports the same failure without retrying it.
    static OUTCOME: OnceLock<Option<String>> = OnceLock::new();
    let failure = OUTCOME.get_or_init(|| {
        let init: rusqlite::auto_extension::RawAutoExtension =
            unsafe { std::mem::transmute(sqlite_vec::sqlite3_vec_init as *const ()) };
        // SAFETY: `init` is sqlite-vec's `sqlite3_extension_init`, which is what
        // `sqlite3_auto_extension` calls for every connection opened afterwards.
        match unsafe { rusqlite::auto_extension::register_auto_extension(init) } {
            Ok(()) => None,
            Err(e) => Some(e.to_string()),
        }
    });
    match failure {
        Some(e) => bail!("register the sqlite-vec extension: {e}"),
        None => Ok(()),
    }
}

/// Opens (creating if needed), validates and returns the database at `path`.
pub fn open(path: &str, expect: &Expect) -> Result<Connection> {
    register_extension()?;
    let conn = Connection::open(path).with_context(|| format!("open sqlite database at {path}"))?;
    init(conn, expect)
}

/// Same as [`open`] against a private in-memory database (tests).
pub fn open_in_memory(expect: &Expect) -> Result<Connection> {
    register_extension()?;
    let conn = Connection::open_in_memory().context("open in-memory sqlite")?;
    init(conn, expect)
}

fn init(conn: Connection, expect: &Expect) -> Result<Connection> {
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .context("set busy_timeout")?;

    // WAL: the embedder's writes stop blocking search queries. NORMAL sync costs
    // one fsync per WAL checkpoint instead of one per commit, and stays
    // crash-consistent (at worst the last few transactions roll back).
    conn.execute_batch(
        r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
"#,
    )
    .context("apply pragmas")?;

    migrate(&conn, expect)?;
    verify_meta(&conn, expect)?;
    verify_vec(&conn, expect)?;
    Ok(conn)
}

/// Applies every migration newer than the database's recorded version.
pub fn migrate(conn: &Connection, expect: &Expect) -> Result<()> {
    let from = version(conn)?;
    if from > SCHEMA_VERSION {
        bail!(
            "database is at schema version {from}, this binary understands {SCHEMA_VERSION}; \
             upgrade mem2 instead of downgrading the database"
        );
    }
    if from == SCHEMA_VERSION {
        return Ok(());
    }

    let tx = conn
        .unchecked_transaction()
        .context("begin migration transaction")?;
    for (target, migration) in MIGRATIONS {
        if from < *target {
            migration(&tx, expect).with_context(|| format!("apply migration {target}"))?;
            set_meta(&tx, KEY_SCHEMA_VERSION, &target.to_string())?;
            tx.pragma_update(None, "user_version", target.to_string())
                .with_context(|| format!("record migration {target}"))?;
        }
    }
    tx.commit().context("commit migrations")?;
    Ok(())
}

pub fn version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?)
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )?;
    Ok(())
}

pub fn get_meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?)
}

fn verify_meta(conn: &Connection, expect: &Expect) -> Result<()> {
    let version = get_meta(conn, KEY_SCHEMA_VERSION)?
        .context("database is missing meta.schema_version; start with a fresh MEM2_DB")?;
    if version != SCHEMA_VERSION.to_string() {
        bail!(
            "database schema marker is {version}, expected {SCHEMA_VERSION}; \
             upgrade mem2 or start with a fresh MEM2_DB"
        );
    }

    let model = get_meta(conn, KEY_EMBEDDING_MODEL)?
        .context("database is missing meta.embedding_model; start with a fresh MEM2_DB")?;
    if model != expect.model {
        bail!(
            "stored embeddings were made with {model:?} but EMBED_MODEL is {:?}. \
             Start with a fresh MEM2_DB and capture again: there is no re-embedding \
             command.",
            expect.model
        );
    }

    let dim = get_meta(conn, KEY_EMBEDDING_DIM)?
        .context("database is missing meta.embedding_dim; start with a fresh MEM2_DB")?;
    let stored: i64 = dim
        .parse()
        .with_context(|| format!("meta.embedding_dim = {dim:?} is not an integer"))?;
    if stored != expect.dim {
        bail!(
            "stored vectors are {stored}-dimensional but EMBED_DIM is {}; refusing to \
             start because every similarity score would be meaningless. Start with a \
             fresh MEM2_DB.",
            expect.dim
        );
    }
    Ok(())
}

/// Proves the extension actually loaded and the int8 round-trips, before serving
/// traffic: a `vec0` table can exist while the extension is unavailable, in which
/// case every query against it errors in a much less legible way.
fn verify_vec(conn: &Connection, expect: &Expect) -> Result<()> {
    let declared: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name = 'chunk_vec'",
            [],
            |r| r.get(0),
        )
        .optional()
        .context("inspect chunk_vec")?;

    let Some(declared) = declared else {
        bail!(
            "chunk_vec is missing; the database schema is incomplete. Start with a fresh MEM2_DB"
        );
    };

    if !declared.contains(&format!("int8[{}]", expect.dim)) {
        bail!(
            "chunk_vec was built for a different vector size than EMBED_DIM={}; \
             start with a fresh MEM2_DB",
            expect.dim
        );
    }
    verify_vec_roundtrip(conn, expect)
}

fn verify_vec_roundtrip(conn: &Connection, expect: &Expect) -> Result<()> {
    let probe = vec![7i8; expect.dim as usize];
    let blob: Vec<u8> = i8_slice_to_blob(&probe).to_vec();
    conn.execute(
        "INSERT INTO chunk_vec (chunk_id, document_seq, user_id, embedding)
         VALUES (?1, ?2, ?3, vec_int8(?4))",
        rusqlite::params![i64::MAX, 0i64, crate::store::DEFAULT_USER_ID, blob],
    )
    .context("vec0 int8 insert probe")?;

    let read: Vec<u8> = conn
        .query_row(
            "SELECT embedding FROM chunk_vec WHERE chunk_id = ?1",
            [i64::MAX],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .context("vec0 int8 read probe")?;

    conn.execute("DELETE FROM chunk_vec WHERE chunk_id = ?1", [i64::MAX])
        .context("vec0 probe cleanup")?;

    if read.iter().map(|b| *b as i8).ne(probe.iter().copied()) {
        bail!("sqlite-vec did not return the int8 vector it was given");
    }
    Ok(())
}

/// The `vec0` table for a given dimensionality.
///
/// sqlite-vec 0.1.9's own parsers (`vec0_parse_primary_key_definition`,
/// `vec0_parse_metadata_column_definition`) only accept the type spellings
/// `integer` / `int` / `text`, so `bigint` silently fails to parse and the
/// CREATE errors — hence `integer` everywhere here.
///
/// `distance_metric=cosine` is deliberate: the stored vectors are int8
/// quantisations of unit-length embeddings, and rounding to integers nudges the
/// norm away from 1.0. Cosine ignores magnitude, so ranking stays correct where
/// raw L2 would drift with quantisation error.
pub fn create_vec_table(dim: i64) -> String {
    format!(
        r#"CREATE VIRTUAL TABLE chunk_vec USING vec0(
  chunk_id INTEGER PRIMARY KEY,
  document_seq integer,
  user_id integer,
  embedding int8[{dim}] distance_metric=cosine
)"#
    )
}

/// Borrows an int8 vector as the byte slice layout sqlite-vec expects.
pub fn i8_slice_to_blob(v: &[i8]) -> &[u8] {
    bytemuck::cast_slice(v)
}

/// The one connection, shared across blocking tasks.
pub type Shared = Arc<Mutex<Connection>>;

pub fn shared(conn: Connection) -> Shared {
    Arc::new(Mutex::new(conn))
}

/// Runs `f` on the shared connection on the blocking pool.
///
/// The mutex is only ever held for SQL: never call this while holding a guard
/// across an `.await`, and never do HTTP inside `f`, or the request path
/// serialises behind the embedder's database work.
pub async fn with_conn<F, T>(db: &Shared, f: F) -> Result<T>
where
    F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    T: Send + 'static,
{
    let db = Arc::clone(db);
    tokio::task::spawn_blocking(move || {
        let mut conn = db.lock().expect("sqlite connection poisoned");
        f(&mut conn)
    })
    .await
    .context("database task panicked or was cancelled")?
}

pub fn checkpoint(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .context("wal checkpoint")?;
    Ok(())
}

/// On-disk size of the main database, in bytes, from SQLite's own accounting.
pub fn approx_bytes(conn: &Connection) -> Result<i64> {
    let pages: i64 = conn
        .query_row("SELECT page_count FROM pragma_page_count()", [], |r| {
            r.get(0)
        })
        .context("pragma_page_count")?;
    let size: i64 = conn
        .query_row("SELECT page_size FROM pragma_page_size()", [], |r| r.get(0))
        .context("pragma_page_size")?;
    Ok(pages * size)
}

pub fn counts(conn: &Connection) -> Result<(i64, i64, i64)> {
    let docs: i64 = conn.query_row("SELECT count(*) FROM document", [], |r| r.get(0))?;
    let chunks: i64 = conn.query_row("SELECT count(*) FROM chunk", [], |r| r.get(0))?;
    let pending: i64 = conn.query_row(
        "SELECT count(*) FROM chunk WHERE status IN ('pending', 'failed', 'running')",
        [],
        |r| r.get(0),
    )?;
    Ok((docs, chunks, pending))
}

/// The SQLite implementation of the backend ports. Every operation runs on the
/// shared connection through [`with_conn`], so the mutex is never held by an
/// async task.
#[derive(Clone)]
pub struct SqliteStore {
    db: Shared,
}

impl SqliteStore {
    pub fn new(db: Shared) -> Self {
        Self { db }
    }

    /// The underlying connection. Tests use it for direct fixtures; production
    /// code should not need it once it has a `Store`.
    pub fn shared(&self) -> Shared {
        self.db.clone()
    }
}

/// Wraps a SQLite connection as a [`Store`] trait object. Tests and the SQLite
/// startup path both use this so the type is written once.
pub fn sqlite_store(db: Shared) -> Arc<dyn Store> {
    Arc::new(SqliteStore::new(db))
}

/// Runs a SQLite closure on the shared connection.
async fn sqlite<T, F>(db: &Shared, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
{
    with_conn(db, f).await
}

#[async_trait]
impl TextIndex for SqliteStore {
    async fn text_search(&self, user_id: i64, req: SearchRequest) -> Result<Option<Vec<TextRow>>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            crate::search::text_leg(conn, user_id, &req)
        })
        .await
    }
}

#[async_trait]
impl VectorIndex for SqliteStore {
    async fn vector_search(
        &self,
        user_id: i64,
        query: Vec<i8>,
        k: usize,
        min_distance: Option<f64>,
    ) -> Result<Vec<VectorMatch>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            vec::search(conn, user_id, &query, k, min_distance)
        })
        .await
    }

    async fn document_vectors(&self, user_id: i64, document_seq: i64) -> Result<Vec<Vec<i8>>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            vec::vectors_for_document(conn, user_id, document_seq)
        })
        .await
    }
}

#[async_trait]
impl Store for SqliteStore {
    async fn ensure_user(
        &self,
        issuer: String,
        subject: String,
        display_name: String,
    ) -> Result<User> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::ensure_user(conn, &issuer, &subject, &display_name)
        })
        .await
    }

    async fn create_api_key(&self, user_id: i64, name: String) -> Result<NewApiKey> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::create_api_key(conn, user_id, &name)).await
    }

    async fn api_key_user(&self, secret: String) -> Result<Option<User>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::api_key_user(conn, &secret)).await
    }

    async fn list_api_keys(&self, user_id: i64) -> Result<Vec<ApiKey>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::list_api_keys(conn, user_id)).await
    }

    async fn revoke_api_key(&self, user_id: i64, id: String) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::revoke_api_key(conn, user_id, &id)).await
    }

    async fn create_session(
        &self,
        user_id: i64,
        idle: Duration,
        max: Duration,
        auth_fingerprint: String,
    ) -> Result<NewSession> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::create_session(conn, user_id, idle, max, &auth_fingerprint)
        })
        .await
    }

    async fn session_record(&self, id: String, idle: Duration) -> Result<Option<Session>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::session_record(conn, &id, idle)).await
    }

    async fn rotate_session_csrf(&self, id: String) -> Result<Option<String>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::rotate_session_csrf(conn, &id)).await
    }

    async fn delete_session(&self, id: String) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::delete_session(conn, &id)).await
    }

    async fn capture(
        &self,
        cfg: Arc<Config>,
        user_id: i64,
        prepared: Prepared,
    ) -> Result<CaptureOutcome> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            crate::capture::capture(conn, &cfg, user_id, &prepared)
        })
        .await
    }

    async fn list_documents(
        &self,
        user_id: i64,
        limit: i64,
        offset: i64,
        filters: Filters,
    ) -> Result<Vec<Doc>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::list_documents(conn, user_id, limit, offset, &filters)
        })
        .await
    }

    async fn count_documents(&self, user_id: i64, filters: Filters) -> Result<u64> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::count_documents(conn, user_id, &filters)
        })
        .await
    }

    async fn get_document(&self, user_id: i64, id: String) -> Result<Option<DocBody>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::get_document(conn, user_id, &id)).await
    }

    async fn set_tier(
        &self,
        user_id: i64,
        id: String,
        target: crate::tier::StorageTier,
        expected_seq: Option<i64>,
    ) -> Result<Option<crate::tier::StorageTier>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::set_tier(conn, user_id, &id, target, expected_seq)
        })
        .await
    }

    async fn delete_document(
        &self,
        user_id: i64,
        id: String,
        expected_seq: Option<i64>,
    ) -> Result<Option<i64>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::delete_document(conn, user_id, &id, expected_seq)
        })
        .await
    }

    async fn delete_all_documents(&self, user_id: i64) -> Result<u64> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::delete_all_documents(conn, user_id)).await
    }

    async fn reset_deferred_reviews(&self, user_id: i64, now: String) -> Result<u64> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::reset_deferred_reviews(conn, user_id, &now)
        })
        .await
    }

    async fn requeue_user(&self, user_id: i64) -> Result<usize> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::requeue_user(conn, user_id)).await
    }

    async fn counts(&self) -> Result<Counts> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::counts(conn)).await
    }

    async fn claim_consolidation(&self, limit: usize, now: String) -> Result<Vec<Staged>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::claim_consolidation(conn, limit, &now)
        })
        .await
    }

    async fn schedule_consolidation(
        &self,
        document_id: String,
        until: Option<String>,
        expected_after: Option<String>,
        expected_seq: i64,
    ) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::schedule_consolidation(
                conn,
                &document_id,
                until.as_deref(),
                expected_after.as_deref(),
                expected_seq,
            )
        })
        .await
    }

    async fn consolidation_pipeline(&self, user_id: i64) -> Result<Option<String>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::consolidation_pipeline(conn, user_id)
        })
        .await
    }

    async fn save_consolidation_pipeline(&self, user_id: i64, pipeline: String) -> Result<()> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::save_consolidation_pipeline(conn, user_id, &pipeline)
        })
        .await
    }

    async fn claim_jobs(&self, kind: String, limit: usize) -> Result<Vec<PendingJob>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::claim_jobs(conn, &kind, limit)).await
    }

    async fn finish_summary(
        &self,
        document_id: String,
        body_hash: String,
        summary: String,
    ) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::finish_summary(conn, &document_id, &body_hash, &summary)
        })
        .await
    }

    async fn finish_categories(
        &self,
        document_id: String,
        body_hash: String,
        categories: Vec<crate::store::Category>,
    ) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::finish_categories(conn, &document_id, &body_hash, &categories)
        })
        .await
    }

    async fn category_counts(&self, user_id: i64) -> Result<Vec<crate::store::CategoryCount>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::category_counts(conn, user_id)).await
    }

    async fn fail_job(
        &self,
        document_id: String,
        kind: String,
        body_hash: String,
        attempts: i64,
        error: String,
    ) -> Result<()> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::fail_job(conn, &document_id, &kind, &body_hash, attempts, &error)
        })
        .await
    }

    async fn reset_running_jobs(&self) -> Result<usize> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::reset_running_jobs(conn)).await
    }

    async fn claim_chunks(&self, limit: usize) -> Result<Vec<PendingChunk>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::claim_chunks(conn, limit)).await
    }

    async fn mark_running(&self, chunks: Vec<PendingChunk>) -> Result<usize> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::mark_running(conn, &chunks)).await
    }

    async fn finish_chunk(&self, chunk: PendingChunk, vector: Vec<i8>) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::finish_chunk(conn, &chunk, &vector)).await
    }

    async fn fail_chunk(
        &self,
        chunk: PendingChunk,
        reason: String,
        max_attempts: i64,
        delay: Duration,
    ) -> Result<()> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::fail_chunk(conn, &chunk, &reason, max_attempts, delay)
        })
        .await
    }

    async fn reset_running(&self) -> Result<usize> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::reset_running(conn)).await
    }

    async fn documents_by_seq(
        &self,
        user_id: i64,
        seqs: Vec<i64>,
    ) -> Result<HashMap<i64, DocMeta>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            crate::search::documents(conn, user_id, &seqs)
        })
        .await
    }

    async fn chunks_by_id(&self, ids: Vec<i64>) -> Result<HashMap<i64, ChunkMatch>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| crate::search::chunks_by_id(conn, &ids)).await
    }

    fn backend(&self) -> &'static str {
        "sqlite"
    }

    async fn checkpoint(&self) -> Result<()> {
        let db = self.db.clone();
        sqlite(&db, move |conn| crate::sqlite::checkpoint(conn)).await
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn expect(dim: i64) -> Expect {
        Expect::new("test-model", dim)
    }

    #[test]
    fn creates_schema_and_reports_counts() {
        let conn = open_in_memory(&expect(8)).unwrap();
        assert_eq!(version(&conn).unwrap(), SCHEMA_VERSION);
        assert_eq!(counts(&conn).unwrap(), (0, 0, 0));
        assert_eq!(
            get_meta(&conn, KEY_EMBEDDING_MODEL).unwrap().as_deref(),
            Some("test-model")
        );
        assert_eq!(
            get_meta(&conn, KEY_EMBEDDING_DIM).unwrap().as_deref(),
            Some("8")
        );
    }

    #[test]
    fn migration_12_drops_the_attention_table() {
        let conn = open_in_memory(&expect(8)).unwrap();
        assert!(
            conn.prepare("SELECT * FROM document_event").is_err(),
            "client-reported attention is retired"
        );
    }

    #[test]
    fn migration_13_adds_the_consolidation_policy() {
        let conn = open_in_memory(&expect(8)).unwrap();
        // Schema v15 seeds a row for the seeded user; clear it so this test
        // still proves the table itself accepts a row for that user.
        conn.execute("DELETE FROM consolidation_policy WHERE user_id = 1", [])
            .unwrap();
        conn.execute(
            "INSERT INTO consolidation_policy (user_id, pipeline, updated_at)
             VALUES (1, '{}', '2026-01-01T00:00:00Z')",
            [],
        )
        .expect("the policy table exists with a cascade to the user");
    }

    #[test]
    fn migration_14_adds_the_capture_quality_numbers() {
        let conn = open_in_memory(&expect(8)).unwrap();
        conn.execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at)
             VALUES ('d1', 1, 1, 'x', 'h', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        // Pre-existing rows carry no reported numbers: every new column
        // defaults to NULL, which the policy reads as "not reported".
        let defaults: (Option<String>, Option<i64>, Option<f64>, Option<i64>) = conn
            .query_row(
                "SELECT quality_root, quality_chars, quality_link_density,
                        quality_paragraphs
                   FROM document WHERE id = 'd1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(defaults, (None, None, None, None));
        // And the columns accept and return reported values.
        conn.execute(
            "UPDATE document SET quality_root = 'main', quality_chars = 4200,
                    quality_link_density = 0.12, quality_paragraphs = 9
             WHERE id = 'd1'",
            [],
        )
        .unwrap();
        let stored: (String, i64, f64, i64) = conn
            .query_row(
                "SELECT quality_root, quality_chars, quality_link_density,
                        quality_paragraphs
                   FROM document WHERE id = 'd1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(stored, ("main".into(), 4200, 0.12, 9));
    }

    #[test]
    fn migration_15_seeds_a_policy_row_for_every_user() {
        let conn = open_in_memory(&expect(8)).unwrap();
        let seeded: String = conn
            .query_row(
                "SELECT pipeline FROM consolidation_policy WHERE user_id = 1",
                [],
                |r| r.get(0),
            )
            .expect("the seeded user has a stored policy row");
        let expected = serde_json::to_string(&crate::policy::default_pipeline()).unwrap();
        assert_eq!(seeded, expected);
    }

    #[test]
    fn migration_2_turns_manual_tags_into_topics() {
        register_extension().unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migration_1(&conn, &expect(8)).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        set_meta(&conn, KEY_SCHEMA_VERSION, "1").unwrap();
        conn.execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at)
             VALUES ('d1', 1, 1, 'x', 'h', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO document_tag (document_id, kind, label, created_at)
             VALUES ('d1', 'user', 'Machine Learning!', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        migration_2(&conn, &expect(8)).unwrap();
        migration_3(&conn, &expect(8)).unwrap();

        let tag: (String, String) = conn
            .query_row(
                "SELECT kind, label FROM document_tag WHERE document_id = 'd1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(tag, ("topic".into(), "machine-learning".into()));
        let topic: (String, String) = conn
            .query_row(
                "SELECT label, description FROM user_tag_variant
                 WHERE user_id = 1 AND kind = 'topic'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            topic,
            ("machine-learning".into(), "machine-learning".into())
        );
        let kinds: i64 = conn
            .query_row(
                "SELECT count(*) FROM user_tag_kind WHERE user_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kinds, 3);
    }

    #[test]
    fn migration_4_backfills_only_the_newest_row_per_url() {
        register_extension().unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migration_1(&conn, &expect(8)).unwrap();
        migration_2(&conn, &expect(8)).unwrap();
        migration_3(&conn, &expect(8)).unwrap();
        conn.pragma_update(None, "user_version", 3).unwrap();
        set_meta(&conn, KEY_SCHEMA_VERSION, "3").unwrap();
        for (id, seq, url) in [
            ("old-a", 1, Some("https://example.org/a")),
            ("new-a", 2, Some("https://example.org/a")),
            ("only-b", 3, Some("https://example.org/b")),
            ("unkeyed", 4, None),
        ] {
            conn.execute(
                "INSERT INTO document (id, seq, user_id, body, body_hash, url, captured_at, updated_at)
                 VALUES (?1, ?2, 1, 'x', ?3, ?4, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                rusqlite::params![id, seq, format!("hash-{id}"), url],
            )
            .unwrap();
        }

        migrate(&conn, &expect(8)).unwrap();

        assert_eq!(version(&conn).unwrap(), SCHEMA_VERSION);
        let key = |id: &str| -> Option<String> {
            conn.query_row(
                "SELECT external_id FROM document WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        };
        // The newest copy of a duplicated URL takes the key; the older copy and
        // the capture without a URL stay content-addressed.
        assert_eq!(key("old-a"), None);
        assert_eq!(key("new-a").as_deref(), Some("https://example.org/a"));
        assert_eq!(key("only-b").as_deref(), Some("https://example.org/b"));
        assert_eq!(key("unkeyed"), None);

        let duplicate = conn.execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, url, external_id,
                                   captured_at, updated_at)
             VALUES ('copy-a', 5, 1, 'x', 'hash-copy-a', 'https://example.org/a',
                     'https://example.org/a', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z')",
            [],
        );
        assert!(duplicate.is_err(), "the partial unique index must hold");
    }

    #[test]
    fn migration_8_moves_the_tag_queue_to_document_job() {
        register_extension().unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migration_1(&conn, &expect(8)).unwrap();
        migration_2(&conn, &expect(8)).unwrap();
        migration_3(&conn, &expect(8)).unwrap();
        migration_4(&conn, &expect(8)).unwrap();
        migration_5(&conn, &expect(8)).unwrap();
        migration_6(&conn, &expect(8)).unwrap();
        migration_7(&conn, &expect(8)).unwrap();
        conn.pragma_update(None, "user_version", 7).unwrap();
        set_meta(&conn, KEY_SCHEMA_VERSION, "7").unwrap();

        for (seq, (id, state, attempts, after)) in [
            ("done", "done", 1, None),
            ("failed", "failed", 2, Some("2026-01-01T00:00:00Z")),
            ("running", "running", 3, Some("2026-01-01T00:00:00Z")),
            ("skipped", "skipped", 0, None),
        ]
        .into_iter()
        .enumerate()
        {
            conn.execute(
                "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at,
                                       tag_state, tag_attempts, tag_after)
                 VALUES (?1, ?2, 1, 'x', 'h', '2026-01-01T00:00:00Z',
                         '2026-01-01T00:00:00Z', ?3, ?4, ?5)",
                rusqlite::params![id, seq as i64 + 1, state, attempts, after],
            )
            .unwrap();
        }

        migration_8(&conn, &expect(8)).unwrap();

        let job = |id: &str| -> (String, i64, Option<String>) {
            conn.query_row(
                "SELECT status, attempts, next_attempt FROM document_job
                 WHERE document_id = ?1 AND kind = 'tag'",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
        };
        assert_eq!(job("done"), ("done".into(), 1, None));
        assert_eq!(
            job("failed"),
            ("failed".into(), 2, Some("2026-01-01T00:00:00Z".into()))
        );
        // A claim interrupted by the upgrade is retried immediately, matching
        // `reset_running_jobs`.
        assert_eq!(job("running"), ("failed".into(), 3, None));
        assert_eq!(job("skipped"), ("skipped".into(), 0, None));

        assert!(
            conn.prepare("SELECT tag_state FROM document").is_err(),
            "the old tag columns are gone"
        );
    }

    #[test]
    fn migration_9_adds_summaries_and_queues_them_only_where_text_exists() {
        register_extension().unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for (version, migration) in [
            (1, migration_1 as Migration),
            (2, migration_2),
            (3, migration_3),
            (4, migration_4),
            (5, migration_5),
            (6, migration_6),
            (7, migration_7),
            (8, migration_8),
        ] {
            migration(&conn, &expect(8)).unwrap_or_else(|e| panic!("migration {version}: {e:#}"));
        }
        conn.pragma_update(None, "user_version", 8).unwrap();
        set_meta(&conn, KEY_SCHEMA_VERSION, "8").unwrap();

        for (seq, (id, words, tier)) in [
            ("prose", 10, "full"),
            ("archived", 10, "archived"),
            ("verbatim", 0, "full"),
            ("semantic", 10, "semantic"),
            ("stub", 10, "stub"),
        ]
        .into_iter()
        .enumerate()
        {
            conn.execute(
                "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at,
                                       word_count, storage_tier)
                 VALUES (?1, ?2, 1, 'x', 'h', '2026-01-01T00:00:00Z',
                         '2026-01-01T00:00:00Z', ?3, ?4)",
                rusqlite::params![id, seq as i64 + 1, words, tier],
            )
            .unwrap();
        }

        migrate(&conn, &expect(8)).unwrap();
        assert_eq!(version(&conn).unwrap(), SCHEMA_VERSION);

        let summary_state = |id: &str| -> String {
            conn.query_row(
                "SELECT status FROM document_job
                 WHERE document_id = ?1 AND kind = 'summary'",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        };
        // The body is still there, so the summary can be written now (full) or
        // after a restore (archived).
        assert_eq!(summary_state("prose"), "pending");
        assert_eq!(summary_state("archived"), "pending");
        // No text to summarise.
        assert_eq!(summary_state("verbatim"), "skipped");
        assert_eq!(summary_state("semantic"), "skipped");
        assert_eq!(summary_state("stub"), "skipped");

        let summary: Option<String> = conn
            .query_row("SELECT summary FROM document WHERE id = 'prose'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(summary, None);
    }

    #[test]
    fn migration_11_restores_archived_rows_and_drops_tagging() {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use std::io::Write as _;

        register_extension().unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for (version, migration) in [
            (1, migration_1 as Migration),
            (2, migration_2),
            (3, migration_3),
            (4, migration_4),
            (5, migration_5),
            (6, migration_6),
            (7, migration_7),
            (8, migration_8),
            (9, migration_9),
            (10, migration_10),
        ] {
            migration(&conn, &expect(8)).unwrap_or_else(|e| panic!("migration {version}: {e:#}"));
        }
        conn.pragma_update(None, "user_version", 10).unwrap();
        set_meta(&conn, KEY_SCHEMA_VERSION, "10").unwrap();

        let body = "Archived body that must come back.";
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(body.as_bytes()).unwrap();
        let compressed = encoder.finish().unwrap();
        conn.execute(
            "INSERT INTO document (id, seq, user_id, body, body_z, body_hash, captured_at,
                                   updated_at, word_count, chunk_count, embedded_count, storage_tier)
             VALUES ('d1', 1, 1, '', ?1, 'h', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z', 6, 1, 1, 'archived')",
            rusqlite::params![compressed],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO chunk (id, document_id, document_seq, ordinal, text, start, length)
             VALUES (1, 'd1', 1, 0, '', 0, ?1)",
            rusqlite::params![body.len() as i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO document_tag (document_id, kind, label, created_at)
             VALUES ('d1', 'topic', 'technology', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO document_job (document_id, kind, status)
             VALUES ('d1', 'tag', 'done')",
            [],
        )
        .unwrap();

        migration_11(&conn, &expect(8)).unwrap();

        let (restored, tier): (String, String) = conn
            .query_row(
                "SELECT body, storage_tier FROM document WHERE id = 'd1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(restored, body);
        assert_eq!(tier, "full");
        let chunk: String = conn
            .query_row("SELECT text FROM chunk WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chunk, body);
        let indexed: String = conn
            .query_row("SELECT body FROM document_fts WHERE rowid = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(indexed, body);

        assert!(conn.prepare("SELECT body_z FROM document").is_err());
        assert!(conn.prepare("SELECT * FROM document_tag").is_err());
        assert!(conn.prepare("SELECT * FROM retention_rule").is_err());
        assert!(conn.prepare("SELECT * FROM user_tag_kind").is_err());
        assert!(conn.prepare("SELECT * FROM user_topic").is_err());
        assert!(conn.prepare("SELECT retention_seeded FROM user").is_err());
        assert!(conn.prepare("SELECT taxonomy_seeded FROM user").is_err());
        assert!(conn.prepare("SELECT topics_seeded FROM user").is_err());
        let tier_index: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master
                 WHERE type = 'index' AND name = 'document_tier'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tier_index, 0);
        let tag_jobs: i64 = conn
            .query_row(
                "SELECT count(*) FROM document_job WHERE kind = 'tag'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tag_jobs, 0);
    }

    #[test]
    fn reopening_is_idempotent() {
        let dir = std::env::temp_dir().join(format!("mem2-schema-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        {
            let conn = open(path.to_str().unwrap(), &expect(8)).unwrap();
            conn.execute(
                "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at)
                 VALUES ('d1', 1, 1, 'x', 'h', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
        }
        let conn = open(path.to_str().unwrap(), &expect(8)).unwrap();
        assert_eq!(counts(&conn).unwrap().0, 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn refuses_a_database_from_another_schema_version() {
        let dir = std::env::temp_dir().join(format!("mem2-old-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        {
            register_extension().unwrap();
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
                .unwrap();
            conn.pragma_update(None, "user_version", (SCHEMA_VERSION + 1).to_string())
                .unwrap();
        }
        let err = open(path.to_str().unwrap(), &expect(8)).unwrap_err();
        assert!(err.to_string().contains("upgrade mem2"), "{err}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn refuses_a_different_model() {
        let dir = std::env::temp_dir().join(format!("mem2-model-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        drop(open(path.to_str().unwrap(), &expect(8)).unwrap());
        let err = open(path.to_str().unwrap(), &Expect::new("other", 8)).unwrap_err();
        assert!(err.to_string().contains("stored embeddings"), "{err}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn refuses_a_different_dimension() {
        let dir = std::env::temp_dir().join(format!("mem2-dim-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        drop(open(path.to_str().unwrap(), &expect(8)).unwrap());
        let err = open(path.to_str().unwrap(), &expect(16)).unwrap_err();
        assert!(err.to_string().contains("dimensional"), "{err}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn int8_vectors_round_trip_and_rank_by_cosine() {
        let conn = open_in_memory(&expect(4)).unwrap();
        // Query axis, stored vectors: one aligned but tiny (magnitude must not
        // matter under cosine), one half-aligned, one orthogonal.
        for (id, seq, v) in [
            (1i64, 1i64, vec![3i8, 0, 0, 0]),
            (2, 2, vec![0, 127, 0, 0]),
            (3, 3, vec![90, 90, 0, 0]),
        ] {
            conn.execute(
                "INSERT INTO chunk_vec (chunk_id, document_seq, user_id, embedding)
                 VALUES (?1, ?2, 1, vec_int8(?3))",
                rusqlite::params![id, seq, i8_slice_to_blob(&v)],
            )
            .unwrap();
        }
        let q = vec![127i8, 0, 0, 0];
        let mut stmt = conn
            .prepare(
                "SELECT chunk_id, document_seq, distance FROM chunk_vec
                 WHERE embedding MATCH vec_int8(?1) AND k = 3 ORDER BY distance",
            )
            .unwrap();
        let rows: Vec<(i64, i64, f64)> = stmt
            .query_map(rusqlite::params![i8_slice_to_blob(&q)], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap()
            .map(|x| x.unwrap())
            .collect();

        assert_eq!(rows.len(), 3);
        // Nearest first, and the metadata column comes back on the KNN row.
        assert_eq!(rows[0].0, 1);
        assert_eq!(rows[0].1, 1);
        assert!(rows[0].2 < 1e-6, "aligned vector: {}", rows[0].2);
        assert!(rows[1].0 == 3, "half-aligned next: {rows:?}");
        // Orthogonal vector is the worst cosine match: distance 1 - 0 = 1.
        assert!((rows[2].2 - 1.0).abs() < 1e-6, "orthogonal: {}", rows[2].2);
    }

    #[test]
    fn fts_rowid_is_document_seq() {
        let conn = open_in_memory(&expect(4)).unwrap();
        conn.execute(
            "INSERT INTO document_fts (rowid, body, title, document_id, domain, source_type, captured_at)
             VALUES (42, 'the quick brown fox jumps', 'fox', 'doc-a', 'example.com', 'web', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        let (rowid, doc): (i64, String) = conn
            .query_row(
                "SELECT rowid, document_id FROM document_fts WHERE document_fts MATCH 'quick brown' LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(rowid, 42);
        assert_eq!(doc, "doc-a");
    }

    #[test]
    fn trigram_matches_substrings() {
        let conn = open_in_memory(&expect(4)).unwrap();
        conn.execute(
            "INSERT INTO document_fts (rowid, body, title, document_id, domain, source_type, captured_at)
             VALUES (1, 'sensorfusion calibration notes', NULL, 'd', 'x.com', 'note', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        let hits: i64 = conn
            .query_row(
                "SELECT count(*) FROM document_fts WHERE document_fts MATCH 'nsorfus'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 1, "trigram should match inside a long token");
    }

    #[test]
    fn deleting_a_document_cascades_chunks() {
        let conn = open_in_memory(&expect(4)).unwrap();
        conn.execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, captured_at, updated_at)
             VALUES ('d', 1, 1, 'b', 'h', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length)
             VALUES ('d', 1, 0, 'b', 0, 1)",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM document WHERE id = 'd'", [])
            .unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM chunk", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
