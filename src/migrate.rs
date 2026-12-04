//! SQLite schema migrations, tracked in `PRAGMA user_version`.
//!
//! Each migration runs inside one transaction. A fresh database applies them all
//! in order, so there is a single schema to reason about and the upgrade path is
//! exercised by the same code that builds a new database.
//!
//! `vec0` is a virtual table, so [`open`] registers the sqlite-vec extension as
//! an automatic extension before any SQL runs; that also covers the connections
//! SQLite opens internally for `VACUUM` and `backup()`.

use anyhow::{Context as _, Result, bail};
use rusqlite::{Connection, Transaction};
use std::sync::{Arc, Mutex, OnceLock};

/// Schema version this binary writes. Stored in `PRAGMA user_version` (for the
/// migration ladder) and mirrored in `meta.schema_version` (for humans and
/// `sqlite3 data/mem2.db 'select * from meta'`).
pub const SCHEMA_VERSION: i64 = 6;

pub const KEY_SCHEMA_VERSION: &str = "schema_version";
pub const KEY_EMBEDDING_MODEL: &str = "embedding_model";
pub const KEY_EMBEDDING_DIM: &str = "embedding_dim";

/// What the running configuration expects stored vectors to be. Checked on every
/// boot: changing model or dimensionality invalidates every vector, and a silent
/// mismatch yields confidently wrong search results instead of an error.
#[derive(Debug, Clone)]
pub struct Expect {
    pub model: String,
    pub dim: i64,
}

impl Expect {
    pub fn new(model: impl Into<String>, dim: i64) -> Self {
        Self {
            model: model.into(),
            dim,
        }
    }
}

/// Base tables. `document.seq` is the join key that ties a row to its FTS rowid
/// and to its vec0 metadata, so keep it monotonic and never reused.
const MIGRATION_1: &str = r#"
CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE document (
  id             TEXT    NOT NULL PRIMARY KEY,
  seq            INTEGER NOT NULL,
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
  embedded_count INTEGER NOT NULL DEFAULT 0
);

CREATE UNIQUE INDEX document_seq   ON document (seq);
CREATE INDEX        document_hash  ON document (body_hash);
CREATE INDEX        document_time  ON document (captured_at);
CREATE INDEX        document_domain ON document (domain);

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
-- verbatim. [`crate::store::prune`] ages the table out; it is a library function
-- with no CLI subcommand yet, which is fine for a table this small.
CREATE TABLE idempotency (
  key         TEXT    NOT NULL PRIMARY KEY,
  document_id TEXT    NOT NULL,
  created_at  TEXT    NOT NULL,
  response    TEXT    NOT NULL
);
CREATE INDEX idempotency_time ON idempotency (created_at);
CREATE INDEX idempotency_doc  ON idempotency (document_id);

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

INSERT INTO meta (key, value) VALUES ('schema_version', '1');
"#;

/// Migration 2 creates the vector index. Its SQL depends on the configured
/// dimensionality, so it comes from [`create_vec_table`]; this only records the
/// version bump.
const MIGRATION_2_META: &str = "UPDATE meta SET value = '2' WHERE key = 'schema_version';";

/// Migration 3 adds the index capture needs.
///
/// Every capture asks "have we already stored this canonical URL?"
/// ([`crate::store::find_by_url`]) before it writes, and until now that was a
/// full scan of `document`: at 500 documents it cost nothing, at 20 000 it cost
/// ~7 ms per capture and made the whole insert path quadratic in corpus size
/// (measured: capture mean 0.98 ms → 11.74 ms, worst case 733 ms). Indexing
/// `(url, seq DESC)` answers the lookup — and its `ORDER BY seq DESC LIMIT 1` —
/// from the index alone. It is partial (`WHERE url IS NOT NULL`) because notes
/// have no URL, and indexing NULLs would only add size.
const MIGRATION_3: &str = r#"
CREATE INDEX IF NOT EXISTS document_url ON document (url, seq DESC) WHERE url IS NOT NULL;

UPDATE meta SET value = '3' WHERE key = 'schema_version';
"#;

/// Migration 4 adds the tagging queue and the tags themselves.
///
/// Tagging is asynchronous and best-effort, so its state lives beside the document
/// rather than in a second table: `tag_state` is the queue, `tag_attempts` and
/// `tag_after` are the retry policy, and `tag_error` is what the worker last saw.
/// `body_hash` is deliberately *not* duplicated here — the worker carries the hash
/// it claimed and only commits when `document.body_hash` still matches it, which is
/// how a refresh mid-tagging cannot attach tags to the old text.
///
/// `document_tag` is keyed by `(document_id, kind, label)`: the same label may mean
/// different things under different questions, and the filter uses only `label`.
const MIGRATION_4: &str = r#"
ALTER TABLE document ADD COLUMN tag_state    TEXT    NOT NULL DEFAULT 'pending';
ALTER TABLE document ADD COLUMN tag_attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE document ADD COLUMN tag_after    TEXT;
ALTER TABLE document ADD COLUMN tag_error    TEXT;

CREATE INDEX IF NOT EXISTS document_tag_state ON document (tag_state, tag_after);

CREATE TABLE document_tag (
  document_id TEXT    NOT NULL REFERENCES document (id) ON DELETE CASCADE,
  kind        TEXT    NOT NULL,
  label       TEXT    NOT NULL,
  created_at  TEXT    NOT NULL,
  PRIMARY KEY (document_id, kind, label)
);

CREATE INDEX IF NOT EXISTS document_tag_label ON document_tag (label, document_id);

UPDATE meta SET value = '4' WHERE key = 'schema_version';
"#;

/// Migration 5 makes memory multi-user.
///
/// `document` has to be rebuilt rather than altered: SQLite refuses
/// `ALTER TABLE ... ADD COLUMN ... REFERENCES` when the default is not NULL, and
/// every existing row belongs to the default user, so the column is both NOT NULL
/// and has a non-NULL default. The rebuild copies every row and recreates the
/// indexes with `user_id` first, which is the column every scoped lookup filters
/// on. Foreign keys are disabled around this migration by [`migrate`]: dropping
/// the old table with them on would cascade into `chunk` and `document_tag` and
/// delete the data we are trying to keep.
///
/// `chunk_vec` is rebuilt separately in [`migration_5_vec`] because its SQL needs
/// the configured dimensionality.
const MIGRATION_5: &str = r#"
CREATE TABLE user (
  id           INTEGER PRIMARY KEY,
  issuer       TEXT NOT NULL,
  subject      TEXT NOT NULL,
  display_name TEXT NOT NULL,
  created_at   TEXT NOT NULL,
  UNIQUE (issuer, subject)
);

INSERT INTO user (id, issuer, subject, display_name, created_at)
VALUES (1, 'static', 'default', 'default', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
ON CONFLICT (id) DO NOTHING;

CREATE TABLE document_new (
  id             TEXT    NOT NULL PRIMARY KEY,
  seq            INTEGER NOT NULL,
  user_id        INTEGER NOT NULL DEFAULT 1 REFERENCES user (id) ON DELETE CASCADE,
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

INSERT INTO document_new (
  id, seq, user_id, body, body_hash, title, url, domain, source_type, captured_at,
  updated_at, word_count, chunk_count, embedded_count, tag_state, tag_attempts,
  tag_after, tag_error
)
SELECT id, seq, 1, body, body_hash, title, url, domain, source_type, captured_at,
       updated_at, word_count, chunk_count, embedded_count, tag_state, tag_attempts,
       tag_after, tag_error
FROM document;

DROP TABLE document;
ALTER TABLE document_new RENAME TO document;

CREATE UNIQUE INDEX document_seq  ON document (seq);
CREATE INDEX        document_hash ON document (user_id, body_hash);
CREATE INDEX        document_time ON document (user_id, captured_at);
CREATE INDEX        document_domain ON document (user_id, domain);
CREATE INDEX        document_user_seq ON document (user_id, seq DESC);
CREATE INDEX        document_url ON document (user_id, url, seq DESC) WHERE url IS NOT NULL;
CREATE INDEX        document_tag_state ON document (tag_state, tag_after);

-- Idempotency keys are the client's, so two users may legitimately use the same
-- one. The primary key carries the owner; the old rows belong to the default user.
CREATE TABLE idempotency_new (
  user_id     INTEGER NOT NULL DEFAULT 1 REFERENCES user (id) ON DELETE CASCADE,
  key         TEXT    NOT NULL,
  document_id TEXT    NOT NULL,
  created_at  TEXT    NOT NULL,
  response    TEXT    NOT NULL,
  PRIMARY KEY (user_id, key)
);

INSERT INTO idempotency_new (user_id, key, document_id, created_at, response)
SELECT 1, key, document_id, created_at, response FROM idempotency;

DROP TABLE idempotency;
ALTER TABLE idempotency_new RENAME TO idempotency;
CREATE INDEX idempotency_time ON idempotency (created_at);
CREATE INDEX idempotency_doc  ON idempotency (document_id);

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

UPDATE meta SET value = '5' WHERE key = 'schema_version';
"#;

/// Browser sessions. The primary key is the SHA-256 of the cookie value, so a
/// database leak does not hand out working sessions. `csrf_hash` is the SHA-256
/// of the CSRF token the SPA keeps in memory; the plaintext is never stored.
/// `expires_at` is the absolute lifetime, `last_seen_at` the idle clock.
const MIGRATION_6: &str = r#"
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

UPDATE meta SET value = '6' WHERE key = 'schema_version';
"#;

const MIGRATIONS: &[(i64, &str)] = &[(1, MIGRATION_1)];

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

/// Opens (creating if needed), migrates and validates the database at `path`.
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

    let fresh = version(&conn)? == 0;
    migrate(&conn, expect)?;
    if fresh {
        seed_meta(&conn, expect)?;
    }
    verify_meta(&conn, expect)?;
    verify_vec(&conn, expect)?;
    Ok(conn)
}

pub fn version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?)
}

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

    // Migration 5 rebuilds tables that other tables reference. With foreign keys
    // on, `DROP TABLE document` performs an implicit DELETE whose cascade would
    // erase every chunk and tag. The pragma cannot change inside a transaction, so
    // it is toggled around the whole migration.
    let fk_was_on = conn.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i64>(0))? != 0;
    let rebuilding = from < 5;
    if rebuilding && fk_was_on {
        conn.execute_batch("PRAGMA foreign_keys = OFF")
            .context("disable foreign keys for migration")?;
    }

    let result = apply_migrations(conn, expect, from);
    match result {
        Ok(()) => {
            if rebuilding && fk_was_on {
                conn.execute_batch("PRAGMA foreign_keys = ON")
                    .context("restore foreign keys after migration")?;
            }
            Ok(())
        }
        Err(e) => {
            if rebuilding && fk_was_on {
                let _ = conn.execute_batch("PRAGMA foreign_keys = ON");
            }
            Err(e)
        }
    }
}

fn apply_migrations(conn: &Connection, expect: &Expect, from: i64) -> Result<()> {
    let tx = conn
        .unchecked_transaction()
        .context("begin migration transaction")?;
    for (target, sql) in MIGRATIONS {
        if from < *target {
            tx.execute_batch(sql)
                .with_context(|| format!("apply migration {target}"))?;
            record(&tx, *target)?;
        }
    }
    if from < 2 {
        tx.execute_batch(&create_vec_table(expect.dim))
            .context("apply migration 2 (chunk_vec)")?;
        tx.execute_batch(MIGRATION_2_META)
            .context("apply migration 2 (meta)")?;
        record(&tx, 2)?;
    }
    if from < 3 {
        tx.execute_batch(MIGRATION_3)
            .context("apply migration 3 (document_url index)")?;
        record(&tx, 3)?;
    }
    if from < 4 {
        tx.execute_batch(MIGRATION_4)
            .context("apply migration 4 (tagging)")?;
        record(&tx, 4)?;
    }
    if from < 5 {
        tx.execute_batch(MIGRATION_5)
            .context("apply migration 5 (users)")?;
        tx.execute_batch(&migration_5_vec(expect.dim))
            .context("apply migration 5 (chunk_vec user metadata)")?;
        record(&tx, 5)?;
    }
    if from < 6 {
        tx.execute_batch(MIGRATION_6)
            .context("apply migration 6 (web sessions)")?;
        record(&tx, 6)?;
    }
    tx.commit().context("commit migrations")?;
    Ok(())
}

fn record(tx: &Transaction<'_>, target: i64) -> Result<()> {
    tx.pragma_update(None, "user_version", target.to_string())
        .with_context(|| format!("record migration {target}"))?;
    Ok(())
}

fn seed_meta(conn: &Connection, expect: &Expect) -> Result<()> {
    set_meta(conn, KEY_EMBEDDING_MODEL, &expect.model)?;
    set_meta(conn, KEY_EMBEDDING_DIM, &expect.dim.to_string())?;
    Ok(())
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
        .ok())
}

fn verify_meta(conn: &Connection, expect: &Expect) -> Result<()> {
    if let Some(v) = get_meta(conn, KEY_SCHEMA_VERSION)? {
        let too_new = v
            .parse::<i64>()
            .map(|v| v > SCHEMA_VERSION)
            .unwrap_or(false);
        if too_new {
            bail!("meta.schema_version = {v} is newer than this binary supports");
        }
    }

    match get_meta(conn, KEY_EMBEDDING_MODEL)? {
        // Hand-made or very old file: adopt the running configuration, the
        // dimension check below still has to pass.
        None => seed_meta(conn, expect)?,
        Some(model) if model != expect.model => bail!(
            "stored embeddings were made with {model:?} but EMBED_MODEL is {:?}. \
             Start with a fresh MEM2_DB and capture again: there is no re-embedding \
             command yet.",
            expect.model
        ),
        Some(_) => {}
    }

    if let Some(dim) = get_meta(conn, KEY_EMBEDDING_DIM)? {
        let stored: i64 = dim
            .parse()
            .with_context(|| format!("meta.embedding_dim = {dim:?} is not an integer"))?;
        if stored != expect.dim {
            bail!(
                "stored vectors are {stored}-dimensional but EMBED_DIM is {}; refusing to \
                 start because every similarity score would be meaningless. \
                 Re-embed or use a fresh MEM2_DB.",
                expect.dim
            );
        }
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
        .ok();

    let declared = match declared {
        None => {
            conn.execute_batch(&create_vec_table(expect.dim))
                .context("create missing chunk_vec")?;
            return verify_vec_roundtrip(conn, expect);
        }
        Some(sql) => sql,
    };

    if !declared.contains(&format!("int8[{}]", expect.dim)) {
        bail!(
            "chunk_vec was built for a different vector size than EMBED_DIM={}; \
             run `DROP TABLE chunk_vec;` on this database and restart, or start with a \
             fresh MEM2_DB",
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
    create_vec_table_named(dim, "chunk_vec")
}

fn create_vec_table_named(dim: i64, name: &str) -> String {
    format!(
        r#"CREATE VIRTUAL TABLE {name} USING vec0(
  chunk_id INTEGER PRIMARY KEY,
  document_seq integer,
  user_id integer,
  embedding int8[{dim}] distance_metric=cosine
)"#
    )
}

/// Rebuilds `chunk_vec` with the `user_id` metadata column migration 5 needs.
///
/// The KNN prefilter compares metadata columns for equality before ranking, so
/// scoping a vector search costs no extra query and cannot leak another user's
/// chunks into the candidate set. Existing vectors are copied across by looking up
/// the owner through `document.seq`; orphaned vectors (whose document is gone) are
/// deliberately dropped.
fn migration_5_vec(dim: i64) -> String {
    // vec0 shadow tables do not follow an `ALTER TABLE ... RENAME` cleanly, so the
    // old rows are parked in an ordinary table and the virtual table is created
    // under its final name. `v.embedding` comes back as the raw int8 blob, which
    // has to be tagged again with `vec_int8()` on the way back in.
    format!(
        "CREATE TABLE chunk_vec_migrate (\n\
           chunk_id     INTEGER PRIMARY KEY,\n\
           document_seq INTEGER NOT NULL,\n\
           user_id      INTEGER NOT NULL,\n\
           embedding    BLOB    NOT NULL\n\
         );\n\
         INSERT INTO chunk_vec_migrate (chunk_id, document_seq, user_id, embedding)\n\
         SELECT v.chunk_id, v.document_seq, d.user_id, v.embedding\n\
         FROM chunk_vec v JOIN document d ON d.seq = v.document_seq;\n\
         DROP TABLE chunk_vec;\n\
         {};\n\
         INSERT INTO chunk_vec (chunk_id, document_seq, user_id, embedding)\n\
         SELECT chunk_id, document_seq, user_id, vec_int8(embedding)\n\
         FROM chunk_vec_migrate;\n\
         DROP TABLE chunk_vec_migrate;",
        create_vec_table(dim)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::DEFAULT_USER_ID;

    fn expect(dim: i64) -> Expect {
        Expect::new("test-model", dim)
    }

    #[test]
    fn migrates_and_reports_counts() {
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
    fn reopening_is_idempotent() {
        let dir = std::env::temp_dir().join(format!("mem2-migrate-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        {
            let conn = open(path.to_str().unwrap(), &expect(8)).unwrap();
            conn.execute(
                "INSERT INTO document (id, seq, body, body_hash, captured_at, updated_at)
                 VALUES ('d1', 1, 'x', 'h', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
        }
        let conn = open(path.to_str().unwrap(), &expect(8)).unwrap();
        assert_eq!(counts(&conn).unwrap().0, 1);
        std::fs::remove_dir_all(dir).ok();
    }

    /// Exercises the upgrade path the same code uses in the field: a database
    /// left at version 2 gains the URL index, the tag tables and the user columns
    /// on the next start, and keeps the rows it already had.
    #[test]
    fn upgrading_from_version_2_adds_later_schema_and_backfills_users() {
        let dir = std::env::temp_dir().join(format!("mem2-up-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");

        {
            register_extension().unwrap();
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA foreign_keys = ON;",
            )
            .unwrap();
            // Build the version-2 schema explicitly: applying today's migration 1
            // would already include columns that arrived later.
            conn.execute_batch(MIGRATION_1).unwrap();
            conn.execute_batch(
                "CREATE VIRTUAL TABLE chunk_vec USING vec0(
                   chunk_id INTEGER PRIMARY KEY,
                   document_seq integer,
                   embedding int8[8] distance_metric=cosine
                 );",
            )
            .unwrap();
            conn.execute_batch(MIGRATION_2_META).unwrap();
            conn.execute(
                "INSERT INTO document (id, seq, body, body_hash, url, captured_at, updated_at)
                 VALUES ('d1', 1, 'x', 'h', 'https://example.com/a', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", "2").unwrap();
            conn.execute(
                "UPDATE meta SET value = '2' WHERE key = 'schema_version'",
                [],
            )
            .unwrap();
        }

        let conn = open(path.to_str().unwrap(), &expect(8)).unwrap();
        assert_eq!(version(&conn).unwrap(), SCHEMA_VERSION);
        assert_eq!(
            get_meta(&conn, KEY_SCHEMA_VERSION).unwrap(),
            Some(SCHEMA_VERSION.to_string())
        );
        let indexed: i64 = conn
            .query_row(
                "SELECT count(*) FROM pragma_index_list('document') WHERE name = 'document_url'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexed, 1, "migration 3 must add document_url");
        let tag_table: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'document_tag'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tag_table, 1, "migration 4 must add document_tag");
        assert_eq!(counts(&conn).unwrap().0, 1, "existing rows survive");
        let owner: i64 = conn
            .query_row("SELECT user_id FROM document WHERE id = 'd1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(owner, 1, "migration 5 backfills rows to the default user");
        let users: i64 = conn
            .query_row("SELECT count(*) FROM user WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(users, 1, "the default user exists");
        std::fs::remove_dir_all(dir).ok();
    }

    /// The migration that adds users rebuilds `document` and `chunk_vec`; the
    /// upgrade must keep every child row and every vector, and tag them with the
    /// default owner.
    #[test]
    fn upgrading_from_version_4_keeps_chunks_tags_and_vectors() {
        let dir = std::env::temp_dir().join(format!("mem2-up4-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        let vector = vec![3i8; 8];

        {
            register_extension().unwrap();
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
                .unwrap();
            conn.execute_batch(MIGRATION_1).unwrap();
            conn.execute_batch(
                "CREATE VIRTUAL TABLE chunk_vec USING vec0(
                   chunk_id INTEGER PRIMARY KEY,
                   document_seq integer,
                   embedding int8[8] distance_metric=cosine
                 );",
            )
            .unwrap();
            conn.execute_batch(MIGRATION_2_META).unwrap();
            conn.execute_batch(MIGRATION_3).unwrap();
            conn.execute_batch(MIGRATION_4).unwrap();
            conn.execute(
                "INSERT INTO document (id, seq, body, body_hash, captured_at, updated_at)
                 VALUES ('d1', 1, 'x', 'h', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chunk (id, document_id, document_seq, ordinal, text, start, length, status)
                 VALUES (1, 'd1', 1, 0, 'x', 0, 1, 'embedded')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO document_tag (document_id, kind, label, created_at)
                 VALUES ('d1', 'topic', 'technology', '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chunk_vec (chunk_id, document_seq, embedding)
                 VALUES (1, 1, vec_int8(?1))",
                [i8_slice_to_blob(&vector)],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", "4").unwrap();
            conn.execute(
                "UPDATE meta SET value = '4' WHERE key = 'schema_version'",
                [],
            )
            .unwrap();
        }

        let conn = open(path.to_str().unwrap(), &expect(8)).unwrap();
        let (owner, seq, chunks, tags): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT d.user_id, d.seq,
                        (SELECT count(*) FROM chunk WHERE document_id = d.id),
                        (SELECT count(*) FROM document_tag WHERE document_id = d.id)
                 FROM document d WHERE d.id = 'd1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(owner, DEFAULT_USER_ID);
        assert_eq!(seq, 1);
        assert_eq!(chunks, 1, "chunks survive the document rebuild");
        assert_eq!(tags, 1, "tags survive the document rebuild");

        let (vector_owner, stored): (i64, Vec<u8>) = conn
            .query_row(
                "SELECT user_id, embedding FROM chunk_vec WHERE chunk_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(vector_owner, DEFAULT_USER_ID, "vectors get their owner");
        assert_eq!(stored, i8_slice_to_blob(&vector), "the vector is unchanged");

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
            "INSERT INTO document (id, seq, body, body_hash, captured_at, updated_at)
             VALUES ('d', 1, 'b', 'h', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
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
