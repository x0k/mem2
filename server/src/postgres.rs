//! Postgres backend: `sqlx` pool, `pg_trgm` text search, `pgvector` halfvec KNN.
//!
//! The schema mirrors the SQLite one where it matters (the same `seq` join key,
//! the same queue states, the same `body_hash` tag guard) while using the
//! server's own machinery for the two indexes: a trigram GIN index for substring
//! search and an HNSW index over `halfvec` for semantic search. Everything above
//! [`crate::persistence::Store`] stays backend-agnostic.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use sqlx::postgres::{PgPoolOptions, PgRow};
use sqlx::{PgPool, Row};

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
use crate::tier::{self, StorageTier, TierError};
use crate::vec::Match as VectorMatch;

/// A Postgres-backed [`Store`].
#[derive(Clone)]
pub struct PostgresStore {
    pool: PgPool,
}

impl PostgresStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Connects and migrates, the constructor production uses.
    pub async fn connect(url: &str, expect: &Expect) -> Result<Self> {
        connect(url, expect).await
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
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

/// Connects, migrates and validates a Postgres database.
pub async fn connect(url: &str, expect: &Expect) -> Result<PostgresStore> {
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect(url)
        .await
        .with_context(|| "connect to Postgres")?;
    migrate(&pool, expect).await?;
    Ok(PostgresStore::new(pool))
}

/// Total row counts, used by `/health`.
pub async fn counts(pool: &PgPool) -> Result<Counts> {
    let mut c = Counts::default();
    let rows = sqlx::query("SELECT status, count(*)::bigint AS n FROM chunk GROUP BY status")
        .fetch_all(pool)
        .await
        .context("count chunks")?;
    for row in rows {
        let status: String = row.try_get("status")?;
        let n: i64 = row.try_get("n")?;
        match status.as_str() {
            store::STATUS_PENDING => c.pending = n,
            store::STATUS_RUNNING => c.running = n,
            store::STATUS_EMBEDDED => c.embedded = n,
            store::STATUS_FAILED => c.failed = n,
            store::STATUS_DEAD => c.dead = n,
            other => bail!("unknown chunk status {other:?}"),
        }
    }
    c.chunks = c.pending + c.running + c.embedded + c.failed + c.dead;
    c.documents = sqlx::query_scalar::<_, i64>("SELECT count(*)::bigint FROM document")
        .fetch_one(pool)
        .await
        .context("count documents")?;
    Ok(c)
}

/// Ordered schema migrations. Version 1 is the initial schema; a future change
/// appends a new version instead of editing this one.
const MIGRATIONS: &[i64] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17];

/// Applies every migration newer than the database's recorded version.
pub async fn migrate(pool: &PgPool, expect: &Expect) -> Result<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS __mem2_migrations (
           version bigint PRIMARY KEY,
           applied_at text NOT NULL
         )",
    )
    .execute(pool)
    .await
    .context("create migration table")?;

    let current: i64 =
        sqlx::query_scalar("SELECT COALESCE(max(version), 0)::bigint FROM __mem2_migrations")
            .fetch_one(pool)
            .await
            .context("read schema version")?;
    if current > SCHEMA_VERSION {
        bail!(
            "database is at schema version {current}, this binary understands {SCHEMA_VERSION}; \
             upgrade mem2 instead of downgrading the database"
        );
    }

    if current < SCHEMA_VERSION {
        sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_trgm")
            .execute(pool)
            .await
            .context("enable pg_trgm (extension creation needs a privileged role)")?;
        sqlx::query("CREATE EXTENSION IF NOT EXISTS vector")
            .execute(pool)
            .await
            .context("enable pgvector (extension creation needs a privileged role)")?;

        let mut tx = pool.begin().await.context("begin migration transaction")?;
        for &target in MIGRATIONS {
            if current < target {
                apply_migration(&mut tx, target, expect).await?;
                set_meta_tx(&mut tx, KEY_SCHEMA_VERSION, &target.to_string()).await?;
                record(&mut tx, target).await?;
            }
        }
        tx.commit().await.context("commit migrations")?;
    }

    verify_meta(pool, expect).await?;
    verify_vec(pool, expect).await?;
    Ok(())
}

async fn apply_migration(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    version: i64,
    expect: &Expect,
) -> Result<()> {
    match version {
        1 => {
            // schema_sql interpolates only `dim`, an i64 validated at startup.
            sqlx::raw_sql(sqlx::AssertSqlSafe(schema_sql(expect.dim)))
                .execute(&mut **tx)
                .await
                .context("create postgres schema")?;
            set_meta_tx(tx, KEY_EMBEDDING_MODEL, &expect.model).await?;
            set_meta_tx(tx, KEY_EMBEDDING_DIM, &expect.dim.to_string()).await?;
        }
        2 => {
            sqlx::raw_sql(
                "CREATE TABLE user_topic (
                   user_id     bigint  NOT NULL REFERENCES \"user\" (id) ON DELETE CASCADE,
                   label       text    NOT NULL,
                   description text    NOT NULL,
                   position    integer NOT NULL,
                   PRIMARY KEY (user_id, label)
                 );
                 CREATE INDEX user_topic_order ON user_topic (user_id, position);
                 ALTER TABLE \"user\" ADD COLUMN topics_seeded boolean NOT NULL DEFAULT false;",
            )
            .execute(&mut **tx)
            .await
            .context("create user_topic")?;

            // Manual tags become topics: the label joins the owner's list and the
            // documents keep it as a regular topic tag.
            let manual = sqlx::query(
                "SELECT d.user_id, t.document_id, t.label, t.created_at
                 FROM document_tag t JOIN document d ON d.id = t.document_id
                 WHERE t.kind = 'user'",
            )
            .fetch_all(&mut **tx)
            .await
            .context("read manual tags")?;
            let mut positions: HashMap<i64, i64> = HashMap::new();
            for row in manual {
                let user_id: i64 = row.try_get("user_id")?;
                let document_id: String = row.try_get("document_id")?;
                let raw: String = row.try_get("label")?;
                let created_at: String = row.try_get("created_at")?;
                let Some(label) = migrate_label(&raw) else {
                    continue;
                };
                sqlx::query(
                    "INSERT INTO document_tag (document_id, kind, label, created_at)
                     VALUES ($1, 'topic', $2, $3) ON CONFLICT DO NOTHING",
                )
                .bind(&document_id)
                .bind(&label)
                .bind(&created_at)
                .execute(&mut **tx)
                .await
                .context("convert manual tag")?;
                let next = positions.entry(user_id).or_insert(0);
                if *next >= MIGRATE_MAX_TOPICS {
                    continue;
                }
                let added = sqlx::query(
                    "INSERT INTO user_topic (user_id, label, description, position)
                     VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                )
                .bind(user_id)
                .bind(&label)
                .bind(&label)
                .bind(1000 + *next)
                .execute(&mut **tx)
                .await
                .context("add former manual tag to topics")?
                .rows_affected();
                if added > 0 {
                    *next += 1;
                }
            }
            sqlx::query("DELETE FROM document_tag WHERE kind = 'user'")
                .execute(&mut **tx)
                .await
                .context("drop manual tags")?;
        }
        3 => {
            sqlx::raw_sql(
                "CREATE TABLE user_tag_kind (
                   user_id      bigint  NOT NULL REFERENCES \"user\" (id) ON DELETE CASCADE,
                   kind         text    NOT NULL,
                   title        text    NOT NULL,
                   instructions text    NOT NULL,
                   required     boolean NOT NULL,
                   position     integer NOT NULL,
                   PRIMARY KEY (user_id, kind)
                 );
                 CREATE INDEX user_tag_kind_order ON user_tag_kind (user_id, position);
                 CREATE TABLE user_tag_variant (
                   user_id     bigint  NOT NULL,
                   kind        text    NOT NULL,
                   label       text    NOT NULL,
                   description text    NOT NULL,
                   position    integer NOT NULL,
                   PRIMARY KEY (user_id, kind, label),
                   FOREIGN KEY (user_id, kind)
                     REFERENCES user_tag_kind (user_id, kind) ON DELETE CASCADE
                 );
                 CREATE INDEX user_tag_variant_order
                   ON user_tag_variant (user_id, kind, position);
                 ALTER TABLE \"user\"
                   ADD COLUMN taxonomy_seeded boolean NOT NULL DEFAULT false;",
            )
            .execute(&mut **tx)
            .await
            .context("create taxonomy tables")?;

            let users: Vec<i64> = sqlx::query_scalar("SELECT id FROM \"user\"")
                .fetch_all(&mut **tx)
                .await
                .context("read taxonomy users")?;
            for user_id in users {
                let rows = sqlx::query(
                    "SELECT label, description FROM user_topic
                     WHERE user_id = $1 ORDER BY position, label",
                )
                .bind(user_id)
                .fetch_all(&mut **tx)
                .await
                .context("read topics to migrate")?;
                let topics: Vec<(String, String)> = rows
                    .into_iter()
                    .map(|row| Ok((row.try_get("label")?, row.try_get("description")?)))
                    .collect::<Result<Vec<_>>>()?;

                let topic_instructions = if topics.iter().any(|(label, _)| label == "other") {
                    "Choose the single main topic of this captured text. Pick the closest label; use `other` only when none of the topics fit."
                } else {
                    "Choose the single main topic of this captured text. Pick the closest label."
                };
                // The tuple is (kind, title, instructions, required, variants); a
                // named struct would not make the migration clearer.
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
                for (position, (kind, title, instructions, required, variants)) in
                    kinds.iter().enumerate()
                {
                    sqlx::query(
                        "INSERT INTO user_tag_kind
                           (user_id, kind, title, instructions, required, position)
                         VALUES ($1, $2, $3, $4, $5, $6)",
                    )
                    .bind(user_id)
                    .bind(kind)
                    .bind(title)
                    .bind(instructions)
                    .bind(required)
                    .bind(position as i32)
                    .execute(&mut **tx)
                    .await
                    .with_context(|| format!("migrate kind {kind}"))?;
                    for (variant_position, (label, description)) in variants.iter().enumerate() {
                        sqlx::query(
                            "INSERT INTO user_tag_variant
                               (user_id, kind, label, description, position)
                             VALUES ($1, $2, $3, $4, $5)",
                        )
                        .bind(user_id)
                        .bind(kind)
                        .bind(label)
                        .bind(description)
                        .bind(variant_position as i32)
                        .execute(&mut **tx)
                        .await
                        .with_context(|| format!("migrate variant {label}"))?;
                    }
                }
            }
            sqlx::query("UPDATE \"user\" SET taxonomy_seeded = topics_seeded")
                .execute(&mut **tx)
                .await
                .context("carry taxonomy seed marker")?;
        }
        4 => {
            // Client-chosen identity; NULL means the row is content-addressed by
            // body_hash. Backfill only the newest row per URL so the unique index
            // cannot trip over duplicated URLs from before dedupe existed.
            sqlx::raw_sql(
                "ALTER TABLE document ADD COLUMN external_id text;
                 UPDATE document d SET external_id = d.url
                  WHERE d.url IS NOT NULL
                    AND octet_length(d.url) <= 2048
                    AND d.seq = (SELECT max(d2.seq) FROM document d2
                                  WHERE d2.user_id = d.user_id AND d2.url = d.url);
                 CREATE UNIQUE INDEX document_external_id
                   ON document (user_id, external_id) WHERE external_id IS NOT NULL;",
            )
            .execute(&mut **tx)
            .await
            .context("add document.external_id")?;
        }
        5 => {
            // Storage tiers. `body` stays NOT NULL with an empty string for a
            // discarded body; `body_z` holds the gzipped body of an `archived`
            // document.
            sqlx::raw_sql(
                "ALTER TABLE document ADD COLUMN storage_tier text NOT NULL DEFAULT 'full';
                 ALTER TABLE document ADD COLUMN body_z bytea;
                 CREATE INDEX document_tier
                   ON document (user_id, storage_tier, captured_at);",
            )
            .execute(&mut **tx)
            .await
            .context("add document.storage_tier")?;
        }
        6 => {
            sqlx::raw_sql(
                "CREATE TABLE retention_rule (
                   id          text   NOT NULL PRIMARY KEY,
                   user_id     bigint NOT NULL REFERENCES \"user\" (id) ON DELETE CASCADE,
                   name        text   NOT NULL,
                   after_days  bigint NOT NULL,
                   target_tier text   NOT NULL,
                   filters     text   NOT NULL DEFAULT '{}',
                   enabled     boolean NOT NULL DEFAULT true,
                   created_at  text   NOT NULL
                 );
                 CREATE INDEX retention_rule_user ON retention_rule (user_id, enabled);",
            )
            .execute(&mut **tx)
            .await
            .context("create retention_rule")?;
        }
        7 => {
            sqlx::raw_sql(
                "ALTER TABLE \"user\"
                   ADD COLUMN retention_seeded boolean NOT NULL DEFAULT false;",
            )
            .execute(&mut **tx)
            .await
            .context("add retention seed marker")?;
        }
        8 => {
            // One queue row per (document, stage). A future stage is a new kind,
            // not another four columns on `document`.
            sqlx::raw_sql(
                "CREATE TABLE document_job (
                   document_id  text    NOT NULL REFERENCES document (id) ON DELETE CASCADE,
                   kind         text    NOT NULL,
                   status       text    NOT NULL DEFAULT 'pending',
                   attempts     integer NOT NULL DEFAULT 0,
                   next_attempt text,
                   error        text,
                   body_hash    text,
                   PRIMARY KEY (document_id, kind)
                 );
                 CREATE INDEX document_job_queue
                   ON document_job (kind, status, next_attempt);
                 INSERT INTO document_job
                   (document_id, kind, status, attempts, next_attempt, error)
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
            .execute(&mut **tx)
            .await
            .context("move tag queue to document_job")?;
        }
        9 => {
            // The preview a document keeps at every tier, plus a summary job for
            // rows that still have text. See the SQLite migration for why
            // `archived` is queued and the text-less tiers are skipped.
            sqlx::raw_sql(
                "ALTER TABLE document ADD COLUMN summary text;
                 INSERT INTO document_job (document_id, kind, status)
                   SELECT id, 'summary',
                          CASE WHEN word_count > 0 AND storage_tier IN ('full', 'archived')
                               THEN 'pending' ELSE 'skipped' END
                   FROM document;",
            )
            .execute(&mut **tx)
            .await
            .context("add document summaries")?;
        }
        10 => {
            // Encounter tracking. See the SQLite migration for the policy; the
            // columns and the event table are the same shape.
            sqlx::raw_sql(
                "ALTER TABLE document ADD COLUMN seen_count bigint NOT NULL DEFAULT 1;
                 ALTER TABLE document ADD COLUMN last_seen_at text;
                 UPDATE document SET last_seen_at = captured_at;
                 ALTER TABLE document ADD COLUMN consolidate_after text;
                 CREATE INDEX document_consolidate ON document (consolidate_after)
                   WHERE consolidate_after IS NOT NULL;
                 CREATE TABLE document_event (
                   document_id text NOT NULL REFERENCES document (id) ON DELETE CASCADE,
                   kind        text NOT NULL,
                   PRIMARY KEY (document_id, kind)
                 );",
            )
            .execute(&mut **tx)
            .await
            .context("add encounter tracking")?;
        }
        11 => {
            // Retire tagging, taxonomy and retention. Rows still holding a
            // gzipped body return to `full`: the body and the chunk text are
            // restored (the trigram index follows `body`), then the tag and
            // retention tables and seed markers are dropped.
            let archived = sqlx::query(
                "SELECT id, body_z FROM document
                 WHERE storage_tier = 'archived'",
            )
            .fetch_all(&mut **tx)
            .await
            .context("read archived documents")?;
            for row in archived {
                let id: String = row.try_get("id")?;
                // Parity with SQLite: a NULL body_z restores as an empty
                // body at `full` rather than stranding the row at the
                // retired `archived` tier.
                let body_z: Option<Vec<u8>> = row.try_get("body_z")?;
                let body = match body_z.as_deref() {
                    Some(bytes) => crate::tier::decompress(bytes)?,
                    None => String::new(),
                };
                sqlx::query("UPDATE document SET body = $2, storage_tier = 'full' WHERE id = $1")
                    .bind(&id)
                    .bind(&body)
                    .execute(&mut **tx)
                    .await
                    .context("restore archived document")?;
                sqlx::query(
                    "UPDATE chunk SET text = substring($2 from start + 1 for length)
                     WHERE document_id = $1",
                )
                .bind(&id)
                .bind(&body)
                .execute(&mut **tx)
                .await
                .context("restore archived chunk text")?;
            }

            sqlx::raw_sql(
                "DELETE FROM document_job WHERE kind = 'tag';
                 DROP TABLE IF EXISTS document_tag;
                 DROP TABLE IF EXISTS user_tag_variant;
                 DROP TABLE IF EXISTS user_tag_kind;
                 DROP TABLE IF EXISTS user_topic;
                 DROP TABLE IF EXISTS retention_rule;
                 DROP INDEX IF EXISTS document_tag_label;
                 DROP INDEX IF EXISTS document_tier;
                 ALTER TABLE document DROP COLUMN body_z;
                 ALTER TABLE \"user\" DROP COLUMN retention_seeded;
                 ALTER TABLE \"user\" DROP COLUMN taxonomy_seeded;
                 ALTER TABLE \"user\" DROP COLUMN topics_seeded;",
            )
            .execute(&mut **tx)
            .await
            .context("drop tagging and retention structures")?;
        }
        12 => {
            // Consolidation counts captures, not client-reported signals.
            sqlx::raw_sql("DROP TABLE IF EXISTS document_event;")
                .execute(&mut **tx)
                .await
                .context("drop attention events")?;
        }
        13 => {
            // The per-user consolidation graph. (Schema v15 supersedes the
            // original missing-row-means-default convention.)
            sqlx::raw_sql(
                "CREATE TABLE consolidation_policy (
                   user_id    bigint NOT NULL PRIMARY KEY
                              REFERENCES \"user\" (id) ON DELETE CASCADE,
                   pipeline   text   NOT NULL,
                   updated_at text   NOT NULL
                 );",
            )
            .execute(&mut **tx)
            .await
            .context("create consolidation_policy")?;
        }
        14 => {
            // The readability numbers the extension computed in the page.
            // `NULL` means the capture carried none.
            sqlx::raw_sql(
                "ALTER TABLE document ADD COLUMN quality_root text;
                 ALTER TABLE document ADD COLUMN quality_chars bigint;
                 ALTER TABLE document ADD COLUMN quality_link_density double precision;
                 ALTER TABLE document ADD COLUMN quality_paragraphs bigint;",
            )
            .execute(&mut **tx)
            .await
            .context("add capture quality numbers")?;
        }
        15 => {
            // Every user gets a stored policy row, seeded with the built-in
            // default (see the sqlite migration with the same number).
            let default = serde_json::to_string(&crate::policy::default_pipeline())
                .context("serialise the default consolidation policy")?;
            sqlx::query(
                "INSERT INTO consolidation_policy (user_id, pipeline, updated_at)
                 SELECT id, $1, $2 FROM \"user\"
                 WHERE id NOT IN (SELECT user_id FROM consolidation_policy)",
            )
            .bind(default)
            .bind(crate::time::now_iso())
            .execute(&mut **tx)
            .await
            .context("seed consolidation policies for existing users")?;
        }
        16 => {
            // Per-document categories from the fixed-question categorization
            // job (see the sqlite migration with the same number).
            sqlx::raw_sql(
                "CREATE TABLE document_category (
                   document_id text NOT NULL REFERENCES document (id) ON DELETE CASCADE,
                   kind        text NOT NULL,
                   label       text NOT NULL,
                   PRIMARY KEY (document_id, kind)
                 );
                 CREATE INDEX document_category_label ON document_category (kind, label);
                 INSERT INTO document_job (document_id, kind, status)
                   SELECT id, 'categorize',
                          CASE WHEN word_count > 0 AND storage_tier = 'full'
                               THEN 'pending' ELSE 'skipped' END
                   FROM document;",
            )
            .execute(&mut **tx)
            .await
            .context("add document categories")?;
        }
        17 => {
            // Revoked API keys are deleted outright instead of kept
            // as tombstones (see the sqlite migration with the same
            // number).
            sqlx::raw_sql(
                "DELETE FROM api_key WHERE revoked_at IS NOT NULL;
                 ALTER TABLE api_key DROP COLUMN revoked_at;",
            )
            .execute(&mut **tx)
            .await
            .context("drop api_key.revoked_at")?;
        }
        other => bail!("unknown migration {other}"),
    }
    Ok(())
}

async fn record(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, version: i64) -> Result<()> {
    sqlx::query("INSERT INTO __mem2_migrations (version, applied_at) VALUES ($1, $2)")
        .bind(version)
        .bind(crate::time::now_iso())
        .execute(&mut **tx)
        .await
        .with_context(|| format!("record migration {version}"))?;
    Ok(())
}

async fn set_meta_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &str,
    value: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO meta (key, value) VALUES ($1, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(key)
    .bind(value)
    .execute(&mut **tx)
    .await
    .with_context(|| format!("write meta.{key}"))?;
    Ok(())
}

async fn verify_meta(pool: &PgPool, expect: &Expect) -> Result<()> {
    let version = meta_value(pool, KEY_SCHEMA_VERSION)
        .await?
        .context("database is missing meta.schema_version; start with a fresh database")?;
    if version != SCHEMA_VERSION.to_string() {
        bail!(
            "database schema marker is {version}, expected {SCHEMA_VERSION}; \
             upgrade mem2 or start with a fresh database"
        );
    }

    let model = meta_value(pool, KEY_EMBEDDING_MODEL)
        .await?
        .context("database is missing meta.embedding_model; start with a fresh database")?;
    if model != expect.model {
        bail!(
            "stored embeddings were made with {model:?} but EMBED_MODEL is {:?}. \
             Start with a fresh database and capture again.",
            expect.model
        );
    }

    let dim = meta_value(pool, KEY_EMBEDDING_DIM)
        .await?
        .context("database is missing meta.embedding_dim; start with a fresh database")?;
    let stored: i64 = dim
        .parse()
        .with_context(|| format!("meta.embedding_dim = {dim:?} is not an integer"))?;
    if stored != expect.dim {
        bail!(
            "stored vectors are {stored}-dimensional but EMBED_DIM is {}; refusing to start",
            expect.dim
        );
    }
    Ok(())
}

async fn meta_value(pool: &PgPool, key: &str) -> Result<Option<String>> {
    sqlx::query_scalar("SELECT value FROM meta WHERE key = $1")
        .bind(key)
        .fetch_optional(pool)
        .await
        .with_context(|| format!("read meta.{key}"))
}

/// Proves the extension can actually do a halfvec cosine KNN round trip.
async fn verify_vec(pool: &PgPool, expect: &Expect) -> Result<()> {
    // A zero vector has no direction, and pgvector reports its cosine distance as
    // NaN. A unit basis vector exercises the same cast and operator with a finite
    // answer.
    let mut probe = vec![0.0f32; expect.dim as usize];
    probe[0] = 1.0;
    let literal = literal(&probe);
    let row = sqlx::query("SELECT ($1::halfvec <=> $1::halfvec)::float8 AS d")
        .bind(&literal)
        .fetch_one(pool)
        .await
        .context("pgvector halfvec probe")?;
    let distance: f64 = row.try_get("d")?;
    if !distance.is_finite() {
        bail!("pgvector returned a non-finite distance");
    }
    Ok(())
}

/// The complete Postgres schema for a given vector width.
fn schema_sql(dim: i64) -> String {
    format!(
        r#"
CREATE TABLE meta (
  key   text PRIMARY KEY,
  value text NOT NULL
);

CREATE TABLE "user" (
  id           bigserial PRIMARY KEY,
  issuer       text NOT NULL,
  subject      text NOT NULL,
  display_name text NOT NULL,
  created_at   text NOT NULL,
  UNIQUE (issuer, subject)
);
INSERT INTO "user" (id, issuer, subject, display_name, created_at)
VALUES (1, 'static', 'default', 'default', '2026-01-01T00:00:00.000Z');
SELECT setval(pg_get_serial_sequence('"user"', 'id'), 1);

CREATE TABLE document (
  id             text    NOT NULL PRIMARY KEY,
  seq            bigint  NOT NULL,
  user_id        bigint  NOT NULL REFERENCES "user" (id) ON DELETE CASCADE,
  body           text    NOT NULL,
  body_hash      text    NOT NULL,
  title          text,
  url            text,
  domain         text,
  source_type    text    NOT NULL DEFAULT 'note',
  captured_at    text    NOT NULL,
  updated_at     text    NOT NULL,
  word_count     bigint  NOT NULL DEFAULT 0,
  chunk_count    bigint  NOT NULL DEFAULT 0,
  embedded_count bigint  NOT NULL DEFAULT 0,
  tag_state      text    NOT NULL DEFAULT 'pending',
  tag_attempts   integer NOT NULL DEFAULT 0,
  tag_after      text,
  tag_error      text,
  search         tsvector
    GENERATED ALWAYS AS (to_tsvector('simple', coalesce(title, '') || ' ' || body)) STORED
);

CREATE UNIQUE INDEX document_seq ON document (seq);
CREATE INDEX document_search ON document USING gin (search);
CREATE INDEX document_text_trgm ON document
  USING gin ((body || ' ' || coalesce(title, '')) gin_trgm_ops);
CREATE INDEX document_hash_user ON document (user_id, body_hash);
CREATE INDEX document_time_user ON document (user_id, captured_at);
CREATE INDEX document_domain_user ON document (user_id, domain);
CREATE INDEX document_user_seq ON document (user_id, seq DESC);
CREATE INDEX document_url_user ON document (user_id, url, seq DESC) WHERE url IS NOT NULL;
CREATE INDEX document_tag_state ON document (tag_state, tag_after);

CREATE TABLE chunk (
  id           bigserial PRIMARY KEY,
  document_id  text    NOT NULL REFERENCES document (id) ON DELETE CASCADE,
  document_seq bigint  NOT NULL,
  ordinal      integer NOT NULL,
  text         text    NOT NULL,
  start        integer NOT NULL,
  length       integer NOT NULL,
  status       text    NOT NULL DEFAULT 'pending',
  attempts     integer NOT NULL DEFAULT 0,
  next_attempt text,
  error        text,
  UNIQUE (document_id, ordinal)
);

CREATE INDEX chunk_status ON chunk (status, next_attempt);
CREATE INDEX chunk_doc ON chunk (document_seq, id);

CREATE TABLE "sequence" (
  name  text   NOT NULL PRIMARY KEY,
  value bigint NOT NULL
);
INSERT INTO "sequence" (name, value) VALUES ('doc', 0);

CREATE TABLE idempotency (
  user_id     bigint NOT NULL REFERENCES "user" (id) ON DELETE CASCADE,
  key         text   NOT NULL,
  document_id text   NOT NULL,
  created_at  text   NOT NULL,
  response    text   NOT NULL,
  PRIMARY KEY (user_id, key)
);
CREATE INDEX idempotency_time ON idempotency (created_at);
CREATE INDEX idempotency_doc ON idempotency (document_id);

CREATE TABLE document_tag (
  document_id text NOT NULL REFERENCES document (id) ON DELETE CASCADE,
  kind        text NOT NULL,
  label       text NOT NULL,
  created_at  text NOT NULL,
  PRIMARY KEY (document_id, kind, label)
);
CREATE INDEX document_tag_label ON document_tag (label, document_id);

CREATE TABLE api_key (
  id           text NOT NULL PRIMARY KEY,
  user_id      bigint NOT NULL REFERENCES "user" (id) ON DELETE CASCADE,
  name         text NOT NULL,
  key_hash     text NOT NULL UNIQUE,
  prefix       text NOT NULL,
  created_at   text NOT NULL,
  last_used_at text,
  revoked_at   text
);
CREATE INDEX api_key_user ON api_key (user_id, created_at);

CREATE TABLE web_session (
  id               text NOT NULL PRIMARY KEY,
  user_id          bigint NOT NULL REFERENCES "user" (id) ON DELETE CASCADE,
  csrf_hash        text NOT NULL,
  auth_fingerprint text NOT NULL DEFAULT '',
  created_at       text NOT NULL,
  last_seen_at     text NOT NULL,
  expires_at       text NOT NULL
);
CREATE INDEX web_session_user   ON web_session (user_id, created_at);
CREATE INDEX web_session_expiry ON web_session (expires_at);

CREATE TABLE chunk_vec (
  chunk_id     bigint PRIMARY KEY REFERENCES chunk (id) ON DELETE CASCADE,
  document_seq bigint NOT NULL,
  user_id      bigint NOT NULL REFERENCES "user" (id) ON DELETE CASCADE,
  embedding    halfvec({dim}) NOT NULL
);
CREATE INDEX chunk_vec_embedding ON chunk_vec USING hnsw (embedding halfvec_cosine_ops);
CREATE INDEX chunk_vec_user ON chunk_vec (user_id);
"#
    )
}

#[async_trait]
impl TextIndex for PostgresStore {
    async fn text_search(&self, user_id: i64, req: SearchRequest) -> Result<Option<Vec<TextRow>>> {
        let terms = crate::search::terms(&req.q);
        if terms.is_empty() {
            return Ok(None);
        }
        let patterns: Vec<String> = terms
            .iter()
            .map(|term| {
                format!(
                    "%{}%",
                    term.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            })
            .collect();
        let query = req.q.clone();

        let mut sql = String::from(
            "SELECT seq, body, title FROM document
             WHERE user_id = $1
               AND chunk_count > 0
               AND (body || ' ' || coalesce(title, '')) ILIKE ALL ($2::text[])",
        );
        let mut index = 3;
        if req.filters.source_type.is_some() {
            sql.push_str(&format!(" AND source_type = ${index}"));
            index += 1;
        }
        if req.filters.domain.is_some() {
            sql.push_str(&format!(" AND domain = ${index}"));
            index += 1;
        }
        if req.filters.since.is_some() {
            sql.push_str(&format!(" AND captured_at >= ${index}"));
            index += 1;
        }
        if req.filters.until.is_some() {
            sql.push_str(&format!(" AND captured_at <= ${index}"));
            index += 1;
        }
        if req.filters.external_id.is_some() {
            sql.push_str(&format!(" AND external_id = ${index}"));
            index += 1;
        }
        if req.filters.url.is_some() {
            sql.push_str(&format!(" AND url = ${index}"));
            index += 1;
        }
        // Facet semantics (see `Filters::passes`): OR within a kind, AND across.
        for _ in req.filters.category_groups() {
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM document_category c
                              WHERE c.document_id = document.id AND c.kind = ${index} AND c.label = ANY(${}))",
                index + 1
            ));
            index += 2;
        }
        sql.push_str(&format!(
            " ORDER BY
                (CASE WHEN coalesce(title, '') ILIKE ANY ($2::text[]) THEN 1 ELSE 0 END) DESC,
                ts_rank(search, plainto_tsquery('simple', ${index})) DESC,
                similarity(body, ${index}) DESC,
                seq DESC
              LIMIT ${next}",
            next = index + 1
        ));

        // `sql` interpolates only $n placeholder indices; values are bound.
        let mut statement = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .bind(&patterns);
        if let Some(value) = &req.filters.source_type {
            statement = statement.bind(value);
        }
        if let Some(value) = &req.filters.domain {
            statement = statement.bind(value);
        }
        if let Some(value) = &req.filters.since {
            statement = statement.bind(value);
        }
        if let Some(value) = &req.filters.until {
            statement = statement.bind(value);
        }
        if let Some(value) = &req.filters.external_id {
            statement = statement.bind(value);
        }
        if let Some(value) = &req.filters.url {
            statement = statement.bind(value);
        }
        for (kind, labels) in req.filters.category_groups() {
            statement = statement.bind(kind).bind(labels);
        }
        statement = statement
            .bind(&query)
            .bind(crate::search::TEXT_CANDIDATES as i64);

        let rows = statement
            .fetch_all(&self.pool)
            .await
            .context("run text search")?;
        let out = rows
            .into_iter()
            .map(|row| {
                let seq: i64 = row.try_get("seq")?;
                let body: String = row.try_get("body")?;
                Ok(TextRow {
                    seq,
                    snippet: excerpt(&body, &terms),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(out))
    }
}

#[async_trait]
impl VectorIndex for PostgresStore {
    async fn vector_search(
        &self,
        user_id: i64,
        query: Vec<i8>,
        k: usize,
        min_distance: Option<f64>,
    ) -> Result<Vec<VectorMatch>> {
        let k = k.clamp(1, 4096) as i64;
        let literal = vector_literal(&query);
        let rows = if let Some(max) = min_distance {
            sqlx::query(
                "SELECT chunk_id, document_seq,
                        (embedding <=> $1::halfvec)::float8 AS distance
                 FROM chunk_vec
                 WHERE user_id = $2 AND (embedding <=> $1::halfvec) <= $4
                 ORDER BY embedding <=> $1::halfvec
                 LIMIT $3",
            )
            .bind(&literal)
            .bind(user_id)
            .bind(k)
            .bind(max)
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(
                "SELECT chunk_id, document_seq,
                        (embedding <=> $1::halfvec)::float8 AS distance
                 FROM chunk_vec
                 WHERE user_id = $2
                 ORDER BY embedding <=> $1::halfvec
                 LIMIT $3",
            )
            .bind(&literal)
            .bind(user_id)
            .bind(k)
            .fetch_all(&self.pool)
            .await
        }
        .context("run vector search")?;

        rows.into_iter()
            .map(|row| {
                Ok(VectorMatch {
                    chunk_id: row.try_get("chunk_id")?,
                    document_seq: row.try_get("document_seq")?,
                    distance: row.try_get("distance")?,
                })
            })
            .collect()
    }

    async fn document_vectors(&self, user_id: i64, document_seq: i64) -> Result<Vec<Vec<i8>>> {
        // Read the vectors back as text: `finish_chunk` stored the int8
        // components as integer-valued halfvec entries, and integers up to
        // 2048 are exact in fp16, so the text form parses back to the
        // original components (see `parse_vector_literal`).
        let rows = sqlx::query(
            "SELECT v.embedding::text AS embedding
             FROM chunk_vec v JOIN chunk c ON c.id = v.chunk_id
             WHERE v.document_seq = $1 AND v.user_id = $2
             ORDER BY c.ordinal, c.id",
        )
        .bind(document_seq)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .context("read document vectors")?;
        rows.iter()
            .map(|row| {
                let text: String = row.try_get("embedding")?;
                parse_vector_literal(&text)
            })
            .collect()
    }
}

#[async_trait]
impl Store for PostgresStore {
    async fn ensure_user(
        &self,
        issuer: String,
        subject: String,
        display_name: String,
    ) -> Result<User> {
        let row = sqlx::query(
            "INSERT INTO \"user\" (issuer, subject, display_name, created_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (issuer, subject) DO UPDATE SET display_name = EXCLUDED.display_name
             RETURNING id, display_name",
        )
        .bind(&issuer)
        .bind(&subject)
        .bind(&display_name)
        .bind(crate::time::now_iso())
        .fetch_one(&self.pool)
        .await
        .context("ensure user")?;
        let id: i64 = row.try_get("id")?;
        // Every user has a policy row, seeded with the built-in default.
        let default = serde_json::to_string(&crate::policy::default_pipeline())
            .context("serialise the default consolidation policy")?;
        sqlx::query(
            "INSERT INTO consolidation_policy (user_id, pipeline, updated_at)
             VALUES ($1, $2, $3)
             ON CONFLICT (user_id) DO NOTHING",
        )
        .bind(id)
        .bind(default)
        .bind(crate::time::now_iso())
        .execute(&self.pool)
        .await
        .context("seed consolidation policy")?;
        Ok(User {
            id,
            issuer,
            subject,
            display_name: row.try_get("display_name")?,
        })
    }

    async fn create_api_key(&self, user_id: i64, name: String) -> Result<NewApiKey> {
        let secret = format!("mem2_{}", uuid::Uuid::new_v4().simple());
        let prefix: String = secret.chars().take(store::API_KEY_PREFIX_CHARS).collect();
        let id = uuid::Uuid::now_v7().to_string();
        let created_at = crate::time::now_iso();
        let hash = store::hash_api_key(&secret);
        sqlx::query(
            "INSERT INTO api_key (id, user_id, name, key_hash, prefix, created_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(&id)
        .bind(user_id)
        .bind(&name)
        .bind(&hash)
        .bind(&prefix)
        .bind(&created_at)
        .execute(&self.pool)
        .await
        .context("insert api key")?;
        Ok(NewApiKey {
            secret,
            key: ApiKey {
                id,
                user_id,
                name,
                prefix,
                created_at,
                last_used_at: None,
            },
        })
    }

    async fn api_key_user(&self, secret: String) -> Result<Option<User>> {
        let hash = store::hash_api_key(&secret);
        let row = sqlx::query(
            "SELECT u.id, u.issuer, u.subject, u.display_name, k.id AS key_id
             FROM api_key k JOIN \"user\" u ON u.id = k.user_id
             WHERE k.key_hash = $1",
        )
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await
        .context("look up api key")?;
        let Some(row) = row else {
            return Ok(None);
        };
        let key_id: String = row.try_get("key_id")?;
        sqlx::query("UPDATE api_key SET last_used_at = $1 WHERE id = $2")
            .bind(crate::time::now_iso())
            .bind(key_id)
            .execute(&self.pool)
            .await
            .context("stamp api key use")?;
        Ok(Some(User {
            id: row.try_get("id")?,
            issuer: row.try_get("issuer")?,
            subject: row.try_get("subject")?,
            display_name: row.try_get("display_name")?,
        }))
    }

    async fn list_api_keys(&self, user_id: i64) -> Result<Vec<ApiKey>> {
        let rows = sqlx::query(
            "SELECT id, user_id, name, prefix, created_at, last_used_at
             FROM api_key WHERE user_id = $1 ORDER BY created_at DESC, id DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .context("list api keys")?;
        rows.into_iter().map(api_key_from_row).collect()
    }

    async fn revoke_api_key(&self, user_id: i64, id: String) -> Result<bool> {
        let changed = sqlx::query("DELETE FROM api_key WHERE id = $1 AND user_id = $2")
            .bind(&id)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .context("revoke api key")?
            .rows_affected();
        Ok(changed > 0)
    }

    async fn create_session(
        &self,
        user_id: i64,
        idle: Duration,
        max: Duration,
        auth_fingerprint: String,
    ) -> Result<NewSession> {
        let now = crate::time::now_iso();
        let idle_cutoff = crate::time::in_secs(-(idle.as_secs() as i64));
        sqlx::query("DELETE FROM web_session WHERE expires_at <= $1 OR last_seen_at <= $2")
            .bind(&now)
            .bind(&idle_cutoff)
            .execute(&self.pool)
            .await
            .context("purge expired sessions")?;

        let id = session_secret();
        let csrf = session_secret();
        let expires_at = crate::time::in_secs(max.as_secs() as i64);
        sqlx::query(
            "INSERT INTO web_session
                 (id, user_id, csrf_hash, auth_fingerprint, created_at, last_seen_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $5, $6)",
        )
        .bind(store::hash_secret(&id))
        .bind(user_id)
        .bind(store::hash_secret(&csrf))
        .bind(&auth_fingerprint)
        .bind(&now)
        .bind(&expires_at)
        .execute(&self.pool)
        .await
        .context("insert session")?;
        Ok(NewSession {
            id,
            csrf,
            expires_at,
        })
    }

    async fn session_record(&self, id: String, idle: Duration) -> Result<Option<Session>> {
        let hash = store::hash_secret(&id);
        let now = crate::time::now_iso();
        let idle_cutoff = crate::time::in_secs(-(idle.as_secs() as i64));
        let row = sqlx::query(
            "SELECT u.id, u.issuer, u.subject, u.display_name, s.csrf_hash,
                    s.auth_fingerprint, s.expires_at
             FROM web_session s JOIN \"user\" u ON u.id = s.user_id
             WHERE s.id = $1 AND s.expires_at > $2 AND s.last_seen_at > $3",
        )
        .bind(&hash)
        .bind(&now)
        .bind(&idle_cutoff)
        .fetch_optional(&self.pool)
        .await
        .context("look up session")?;
        let Some(row) = row else {
            return Ok(None);
        };
        sqlx::query("UPDATE web_session SET last_seen_at = $1 WHERE id = $2")
            .bind(&now)
            .bind(&hash)
            .execute(&self.pool)
            .await
            .context("touch session")?;
        Ok(Some(Session {
            user: User {
                id: row.try_get("id")?,
                issuer: row.try_get("issuer")?,
                subject: row.try_get("subject")?,
                display_name: row.try_get("display_name")?,
            },
            csrf_hash: row.try_get("csrf_hash")?,
            auth_fingerprint: row.try_get("auth_fingerprint")?,
            expires_at: row.try_get("expires_at")?,
        }))
    }

    async fn rotate_session_csrf(&self, id: String) -> Result<Option<String>> {
        let csrf = session_secret();
        let changed = sqlx::query("UPDATE web_session SET csrf_hash = $1 WHERE id = $2")
            .bind(store::hash_secret(&csrf))
            .bind(store::hash_secret(&id))
            .execute(&self.pool)
            .await
            .context("rotate session csrf")?
            .rows_affected();
        Ok((changed > 0).then_some(csrf))
    }

    async fn delete_session(&self, id: String) -> Result<bool> {
        let changed = sqlx::query("DELETE FROM web_session WHERE id = $1")
            .bind(store::hash_secret(&id))
            .execute(&self.pool)
            .await
            .context("delete session")?
            .rows_affected();
        Ok(changed > 0)
    }

    async fn capture(
        &self,
        cfg: Arc<Config>,
        user_id: i64,
        prepared: Prepared,
    ) -> Result<CaptureOutcome> {
        let mut tx = self.pool.begin().await.context("begin capture")?;
        let consolidate_after = crate::time::now_iso();

        if let Some(key) = prepared.idempotency_key.as_deref()
            && let Some((document_id, response)) = sqlx::query_as::<_, (String, String)>(
                "SELECT document_id, response FROM idempotency WHERE user_id = $1 AND key = $2",
            )
            .bind(user_id)
            .bind(key)
            .fetch_optional(&mut *tx)
            .await
            .context("look up idempotency key")?
        {
            let mut result = match serde_json::from_str::<crate::store::CaptureResult>(&response) {
                Ok(result) => result,
                Err(_) => {
                    stored_result(
                        &mut tx,
                        user_id,
                        &document_id,
                        crate::store::MatchedBy::IdempotencyKey,
                    )
                    .await?
                }
            };
            result.matched_by = crate::store::MatchedBy::IdempotencyKey;
            tx.commit().await.context("commit idempotent replay")?;
            return Ok(CaptureOutcome {
                result,
                chunks: Vec::new(),
            });
        }

        if let Some(external_id) = prepared.external_id.as_deref()
            && let Some((id, _seq, stored_hash)) =
                find_by_external_id(&mut tx, user_id, external_id).await?
        {
            if stored_hash == prepared.body_hash {
                mark_seen(&mut tx, &id, &consolidate_after, &prepared).await?;
                let result =
                    stored_result(&mut tx, user_id, &id, crate::store::MatchedBy::ExternalId)
                        .await?;
                record_idempotency(
                    &mut tx,
                    user_id,
                    prepared.idempotency_key.as_deref(),
                    &result,
                )
                .await?;
                tx.commit().await.context("commit keyed duplicate")?;
                return Ok(CaptureOutcome {
                    result,
                    chunks: Vec::new(),
                });
            }

            let chunks = prepared.chunks(&cfg)?;
            delete_document_rows(&mut tx, &id).await?;
            let new_seq = next_seq(&mut tx).await?;
            insert_rows(
                &mut tx,
                &id,
                new_seq,
                user_id,
                &prepared,
                &chunks,
                &consolidate_after,
            )
            .await?;
            let result = crate::store::CaptureResult {
                id: id.clone(),
                seq: new_seq,
                status: "updated".into(),
                chunk_count: chunks.len(),
                word_count: prepared.word_count(),
                duplicate: false,
                matched_by: crate::store::MatchedBy::ExternalId,
                embedded: chunks.is_empty(),
            };
            record_idempotency(
                &mut tx,
                user_id,
                prepared.idempotency_key.as_deref(),
                &result,
            )
            .await?;
            tx.commit().await.context("commit keyed update")?;
            return Ok(CaptureOutcome { result, chunks });
        }

        if prepared.external_id.is_none()
            && let Some((id, _seq)) = find_by_hash(&mut tx, user_id, &prepared.body_hash).await?
        {
            mark_seen(&mut tx, &id, &consolidate_after, &prepared).await?;
            let result =
                stored_result(&mut tx, user_id, &id, crate::store::MatchedBy::ContentHash).await?;
            record_idempotency(
                &mut tx,
                user_id,
                prepared.idempotency_key.as_deref(),
                &result,
            )
            .await?;
            tx.commit().await.context("commit duplicate capture")?;
            return Ok(CaptureOutcome {
                result,
                chunks: Vec::new(),
            });
        }

        let chunks = prepared.chunks(&cfg)?;
        let id = uuid::Uuid::now_v7().to_string();
        let seq = next_seq(&mut tx).await?;
        insert_rows(
            &mut tx,
            &id,
            seq,
            user_id,
            &prepared,
            &chunks,
            &consolidate_after,
        )
        .await?;
        let result = crate::store::CaptureResult {
            id: id.clone(),
            seq,
            status: "created".into(),
            chunk_count: chunks.len(),
            word_count: prepared.word_count(),
            duplicate: false,
            matched_by: crate::store::MatchedBy::None,
            embedded: chunks.is_empty(),
        };
        record_idempotency(
            &mut tx,
            user_id,
            prepared.idempotency_key.as_deref(),
            &result,
        )
        .await?;
        tx.commit().await.context("commit new document")?;
        Ok(CaptureOutcome { result, chunks })
    }

    async fn list_documents(
        &self,
        user_id: i64,
        limit: i64,
        offset: i64,
        filters: Filters,
    ) -> Result<Vec<Doc>> {
        let (mut sql, groups, index) = filtered_document_sql(
            "d.id, d.seq, d.title, d.url, d.external_id, d.domain, d.source_type,
                    d.captured_at, d.updated_at, d.word_count, d.chunk_count, d.embedded_count,
                    d.storage_tier, d.summary",
            &filters,
        );
        sql.push_str(&format!(
            " ORDER BY d.seq DESC LIMIT ${index} OFFSET ${}",
            index + 1
        ));
        // `sql` interpolates only $n placeholder indices; values are bound.
        let mut statement = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .bind(filters.domain)
            .bind(filters.source_type)
            .bind(filters.since)
            .bind(filters.until)
            .bind(filters.external_id)
            .bind(filters.url);
        for (kind, labels) in &groups {
            statement = statement.bind(kind).bind(labels);
        }
        let rows = statement
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .context("list documents")?;
        let mut documents: Vec<Doc> = rows
            .into_iter()
            .map(doc_from_row)
            .collect::<Result<_, _>>()?;
        let ids: Vec<String> = documents.iter().map(|doc| doc.id.clone()).collect();
        let by_document = categories_for(&self.pool, &ids).await?;
        for doc in &mut documents {
            if let Some(found) = by_document.get(&doc.id) {
                doc.categories = found.clone();
            }
        }
        Ok(documents)
    }

    async fn count_documents(&self, user_id: i64, filters: Filters) -> Result<u64> {
        let (sql, groups, _index) = filtered_document_sql("count(*) AS total", &filters);
        // `sql` interpolates only $n placeholder indices; values are bound.
        let mut statement = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(user_id)
            .bind(filters.domain)
            .bind(filters.source_type)
            .bind(filters.since)
            .bind(filters.until)
            .bind(filters.external_id)
            .bind(filters.url);
        for (kind, labels) in &groups {
            statement = statement.bind(kind).bind(labels);
        }
        let row = statement
            .fetch_one(&self.pool)
            .await
            .context("count documents")?;
        let total: i64 = row.try_get("total")?;
        Ok(u64::try_from(total).unwrap_or(0))
    }

    async fn get_document(&self, user_id: i64, id: String) -> Result<Option<DocBody>> {
        let row = sqlx::query(
            "SELECT id, seq, body, storage_tier, title, url, external_id, domain,
                    source_type, captured_at, updated_at, word_count, chunk_count, embedded_count,
                    summary
             FROM document WHERE id = $1 AND user_id = $2",
        )
        .bind(&id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .context("look up document")?;
        let mut document = row.map(doc_body_from_row).transpose()?;
        if let Some(doc) = &mut document {
            let by_document = categories_for(&self.pool, std::slice::from_ref(&doc.id)).await?;
            if let Some(found) = by_document.get(&doc.id) {
                doc.categories = found.clone();
            }
        }
        Ok(document)
    }

    async fn set_tier(
        &self,
        user_id: i64,
        id: String,
        target: StorageTier,
        expected_seq: Option<i64>,
    ) -> Result<Option<StorageTier>> {
        let mut tx = self.pool.begin().await.context("begin tier change")?;
        // Lock the row for the whole move: a concurrent capture (which also
        // updates `document`) or a second tier change must not interleave with
        // the coverage check and make the stored tier disagree with its rows.
        let row = sqlx::query(
            "SELECT seq, storage_tier, summary FROM document
             WHERE id = $1 AND user_id = $2
             FOR UPDATE",
        )
        .bind(&id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .context("read document for tier change")?;
        let Some(row) = row else {
            return Ok(None);
        };
        let seq: i64 = row.try_get("seq")?;
        let raw_tier: String = row.try_get("storage_tier")?;
        let summary: Option<String> = row.try_get("summary")?;
        // A consolidation decision taken on an older snapshot must not move
        // a body a re-capture has since replaced.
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

        // `semantic` makes the document invisible to full text search. Only allow
        // it when the semantic leg covers every chunk; otherwise the document
        // would have no searchable surface left. `stub` is exempt: it is the
        // explicit "forget the content" move.
        if target == StorageTier::Semantic {
            let chunks: i64 =
                sqlx::query_scalar("SELECT count(*)::bigint FROM chunk WHERE document_id = $1")
                    .bind(&id)
                    .fetch_one(&mut *tx)
                    .await
                    .context("count chunks")?;
            if chunks == 0 {
                return Err(TierError::NoChunks.into());
            }
            let embedded: i64 = sqlx::query_scalar(
                "SELECT count(*)::bigint FROM chunk_vec WHERE document_seq = $1",
            )
            .bind(seq)
            .fetch_one(&mut *tx)
            .await
            .context("count embedded chunks")?;
            if embedded < chunks {
                return Err(TierError::NotEmbedded { embedded, chunks }.into());
            }
            // Defense in depth for the worker's gist guard, rechecked live
            // under the row lock (see the SQLite `set_tier`).
            if summary.as_deref().is_none_or(|gist| gist.trim().is_empty()) {
                return Err(TierError::NoSummary.into());
            }
        }

        match target {
            StorageTier::Full => {
                // Unreachable: the ladder never moves backwards.
            }
            StorageTier::Semantic => {
                sqlx::query(
                    "UPDATE document SET body = '', storage_tier = 'semantic'
                     WHERE id = $1 AND user_id = $2",
                )
                .bind(&id)
                .bind(user_id)
                .execute(&mut *tx)
                .await
                .context("discard document body")?;
                sqlx::query("UPDATE chunk SET text = '' WHERE document_id = $1")
                    .bind(&id)
                    .execute(&mut *tx)
                    .await
                    .context("blank chunk text")?;
            }
            StorageTier::Stub => {
                // The chunks are gone, so the counts describe nothing.
                sqlx::query(
                    "UPDATE document SET body = '', storage_tier = 'stub',
                                         chunk_count = 0, embedded_count = 0
                     WHERE id = $1 AND user_id = $2",
                )
                .bind(&id)
                .bind(user_id)
                .execute(&mut *tx)
                .await
                .context("discard document body")?;
                // `chunk_vec` cascades from the chunk rows.
                sqlx::query("DELETE FROM chunk WHERE document_id = $1")
                    .bind(&id)
                    .execute(&mut *tx)
                    .await
                    .context("delete chunk rows")?;
            }
        }
        // A summary needs the text. Once the text is gone the job can never run, so
        // mark it skipped instead of leaving a pending row the worker will never
        // see. A claim already in flight is left alone: its result is still valid.
        if matches!(target, StorageTier::Semantic | StorageTier::Stub) {
            sqlx::query(
                "UPDATE document_job SET status = 'skipped', next_attempt = NULL, error = NULL
                 WHERE document_id = $1 AND kind IN ($2, $3) AND status IN ('pending', 'failed')",
            )
            .bind(&id)
            .bind(store::JOB_SUMMARY)
            .bind(store::JOB_CATEGORIZE)
            .execute(&mut *tx)
            .await
            .context("skip text-derived jobs without text")?;
        }
        tx.commit().await.context("commit tier change")?;
        Ok(Some(target))
    }

    async fn delete_document(
        &self,
        user_id: i64,
        id: String,
        expected_seq: Option<i64>,
    ) -> Result<Option<i64>> {
        let mut tx = self.pool.begin().await.context("begin delete")?;
        // Lock the row inside the transaction and compare `seq` there, so a
        // re-capture cannot slip between the check and the deletes below
        // (mirrors the SQLite free function and `set_tier`).
        let seq: Option<i64> = sqlx::query_scalar(
            "SELECT seq FROM document WHERE id = $1 AND user_id = $2 FOR UPDATE",
        )
        .bind(&id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .context("read document for delete")?;
        let Some(seq) = seq else {
            return Ok(None);
        };
        if expected_seq.is_some_and(|expected| expected != seq) {
            return Ok(None);
        }
        sqlx::query("DELETE FROM chunk WHERE document_id = $1")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM idempotency WHERE user_id = $1 AND document_id = $2")
            .bind(user_id)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM document WHERE id = $1 AND user_id = $2")
            .bind(&id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await.context("commit delete")?;
        Ok(Some(seq))
    }

    async fn delete_all_documents(&self, user_id: i64) -> Result<u64> {
        let mut tx = self.pool.begin().await.context("begin delete all")?;
        // `chunk_vec` and `document_tag` cascade from the rows this removes.
        sqlx::query(
            "DELETE FROM chunk WHERE document_id IN (SELECT id FROM document WHERE user_id = $1)",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .context("delete chunks")?;
        sqlx::query("DELETE FROM idempotency WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .context("delete idempotency records")?;
        let deleted = sqlx::query("DELETE FROM document WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .context("delete document rows")?
            .rows_affected();
        tx.commit().await.context("commit delete all")?;
        Ok(deleted)
    }

    async fn reset_deferred_reviews(&self, user_id: i64, now: String) -> Result<u64> {
        let reset = sqlx::query(
            "UPDATE document SET consolidate_after = $2
             WHERE user_id = $1 AND consolidate_after IS NOT NULL AND consolidate_after > $2",
        )
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .context("reset deferred reviews")?
        .rows_affected();
        Ok(reset)
    }

    async fn requeue_user(&self, user_id: i64) -> Result<usize> {
        let mut tx = self.pool.begin().await.context("begin requeue")?;
        let n = sqlx::query(
            "UPDATE chunk SET status = 'pending', next_attempt = NULL, attempts = 0, error = NULL
             WHERE status <> 'pending'
               AND document_id IN (
                     SELECT id FROM document WHERE user_id = $1 AND storage_tier = 'full')",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?
        .rows_affected() as usize;
        sqlx::query(
            "DELETE FROM chunk_vec WHERE chunk_id IN (
                 SELECT c.id FROM chunk c JOIN document d ON d.id = c.document_id
                 WHERE d.user_id = $1 AND d.storage_tier = 'full')",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE document SET embedded_count = 0
             WHERE user_id = $1 AND storage_tier = 'full'",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await.context("commit requeue")?;
        Ok(n)
    }

    async fn counts(&self) -> Result<Counts> {
        counts(&self.pool).await
    }

    async fn claim_consolidation(&self, limit: usize, now: String) -> Result<Vec<Staged>> {
        let rows = sqlx::query(
            "SELECT d.id, d.user_id, d.seen_count, d.title, d.url, d.domain,
                    d.source_type, d.captured_at, d.last_seen_at, d.word_count, d.summary,
                    left(d.body, $3::int) AS body_excerpt,
                    d.chunk_count, d.embedded_count, d.storage_tier,
                    d.quality_root, d.quality_chars, d.quality_link_density,
                    d.quality_paragraphs, d.seq, d.consolidate_after,
                    (cj.status IN ('pending', 'running', 'failed')) AS categorize_pending
               FROM document d
               LEFT JOIN document_job cj
                 ON cj.document_id = d.id AND cj.kind = 'categorize'
              WHERE d.consolidate_after IS NOT NULL
                AND d.consolidate_after <= $1
              ORDER BY d.consolidate_after, d.seq
              LIMIT $2",
        )
        .bind(&now)
        .bind(limit as i64)
        .bind(crate::store::CONSOLIDATION_EXCERPT_CHARS as i64)
        .fetch_all(&self.pool)
        .await
        .context("claim consolidation")?;
        let mut staged: Vec<Staged> = rows
            .into_iter()
            .map(|row| {
                let tier: String = row.try_get("storage_tier")?;
                Ok(Staged {
                    id: row.try_get("id")?,
                    user_id: row.try_get("user_id")?,
                    seq: row.try_get("seq")?,
                    consolidate_after: row.try_get("consolidate_after")?,
                    seen_count: row.try_get("seen_count")?,
                    title: row.try_get("title")?,
                    url: row.try_get("url")?,
                    domain: row.try_get("domain")?,
                    source_type: row.try_get("source_type")?,
                    captured_at: row.try_get("captured_at")?,
                    last_seen_at: row.try_get("last_seen_at")?,
                    word_count: row.try_get("word_count")?,
                    summary: row.try_get("summary")?,
                    body_excerpt: row.try_get("body_excerpt")?,
                    chunks: row.try_get("chunk_count")?,
                    embedded: row.try_get("embedded_count")?,
                    storage_tier: StorageTier::parse(&tier).unwrap_or(StorageTier::Full),
                    quality_root: row.try_get("quality_root")?,
                    quality_chars: row.try_get("quality_chars")?,
                    quality_link_density: row.try_get("quality_link_density")?,
                    quality_paragraphs: row.try_get("quality_paragraphs")?,
                    categories: Vec::new(),
                    categorize_pending: row
                        .try_get::<Option<bool>, _>("categorize_pending")?
                        .unwrap_or(false),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let ids: Vec<String> = staged.iter().map(|doc| doc.id.clone()).collect();
        let by_document = categories_for(&self.pool, &ids).await?;
        for doc in &mut staged {
            if let Some(found) = by_document.get(&doc.id) {
                doc.categories = found.clone();
            }
        }
        Ok(staged)
    }

    async fn schedule_consolidation(
        &self,
        document_id: String,
        until: Option<String>,
        expected_after: Option<String>,
        expected_seq: i64,
    ) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE document SET consolidate_after = $2
              WHERE id = $1 AND seq = $3
                AND consolidate_after IS NOT DISTINCT FROM $4",
        )
        .bind(&document_id)
        .bind(until)
        .bind(expected_seq)
        .bind(expected_after)
        .execute(&self.pool)
        .await
        .context("schedule consolidation")?;
        Ok(result.rows_affected() > 0)
    }

    async fn consolidation_pipeline(&self, user_id: i64) -> Result<Option<String>> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT pipeline FROM consolidation_policy WHERE user_id = $1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await
                .context("read consolidation policy")?;
        Ok(row.map(|(pipeline,)| pipeline))
    }

    async fn save_consolidation_pipeline(&self, user_id: i64, pipeline: String) -> Result<()> {
        sqlx::query(
            "INSERT INTO consolidation_policy (user_id, pipeline, updated_at)
             VALUES ($1, $2, $3)
             ON CONFLICT (user_id) DO UPDATE SET
               pipeline = EXCLUDED.pipeline,
               updated_at = EXCLUDED.updated_at",
        )
        .bind(user_id)
        .bind(&pipeline)
        .bind(crate::time::now_iso())
        .execute(&self.pool)
        .await
        .context("save consolidation policy")?;
        Ok(())
    }

    async fn claim_jobs(&self, kind: String, limit: usize) -> Result<Vec<PendingJob>> {
        let mut tx = self.pool.begin().await.context("begin job claim")?;
        let rows = sqlx::query(
            "SELECT j.document_id, j.kind, d.user_id, d.body, d.body_hash, d.title, d.url,
                    j.attempts
             FROM document_job j JOIN document d ON d.id = j.document_id
             WHERE j.kind = $1
               AND j.status IN ('pending', 'failed')
               AND d.storage_tier = 'full'
               AND (j.next_attempt IS NULL OR j.next_attempt <= $2)
             ORDER BY d.seq DESC LIMIT $3
             FOR UPDATE OF j SKIP LOCKED",
        )
        .bind(&kind)
        .bind(crate::time::now_iso())
        .bind(limit as i64)
        .fetch_all(&mut *tx)
        .await
        .context("claim jobs")?;
        let found: Vec<PendingJob> = rows
            .into_iter()
            .map(|row| {
                Ok(PendingJob {
                    document_id: row.try_get("document_id")?,
                    kind: row.try_get("kind")?,
                    user_id: row.try_get("user_id")?,
                    body: row.try_get("body")?,
                    body_hash: row.try_get("body_hash")?,
                    title: row.try_get("title")?,
                    url: row.try_get("url")?,
                    attempts: row.try_get::<i32, _>("attempts")? as i64 + 1,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if !found.is_empty() {
            let ids: Vec<String> = found.iter().map(|job| job.document_id.clone()).collect();
            // Snapshot the body hash on the job so finish/fail can reject a result
            // for a body that a capture refreshed while the call was in flight.
            sqlx::query(
                "UPDATE document_job AS j
                    SET status = 'running',
                        attempts = j.attempts + 1,
                        body_hash = d.body_hash
                   FROM document d
                  WHERE d.id = j.document_id AND j.kind = $1 AND j.document_id = ANY($2)",
            )
            .bind(&kind)
            .bind(&ids)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await.context("commit job claim")?;
        Ok(found)
    }

    async fn finish_summary(
        &self,
        document_id: String,
        body_hash: String,
        summary: String,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.context("begin summary finish")?;
        if !finish_job(&mut tx, &document_id, store::JOB_SUMMARY, &body_hash).await? {
            tx.commit().await.context("commit skipped summary finish")?;
            return Ok(false);
        }
        sqlx::query("UPDATE document SET summary = $2 WHERE id = $1")
            .bind(&document_id)
            .bind(&summary)
            .execute(&mut *tx)
            .await
            .context("store document summary")?;
        tx.commit().await.context("commit summary finish")?;
        Ok(true)
    }

    async fn finish_categories(
        &self,
        document_id: String,
        body_hash: String,
        categories: Vec<store::Category>,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.context("begin categories finish")?;
        if !finish_job(&mut tx, &document_id, store::JOB_CATEGORIZE, &body_hash).await? {
            tx.commit()
                .await
                .context("commit skipped categories finish")?;
            return Ok(false);
        }
        sqlx::query("DELETE FROM document_category WHERE document_id = $1")
            .bind(&document_id)
            .execute(&mut *tx)
            .await
            .context("clear previous categories")?;
        for category in &categories {
            sqlx::query(
                "INSERT INTO document_category (document_id, kind, label)
                 VALUES ($1, $2, $3)",
            )
            .bind(&document_id)
            .bind(&category.kind)
            .bind(&category.label)
            .execute(&mut *tx)
            .await
            .with_context(|| format!("store {} category", category.kind))?;
        }
        tx.commit().await.context("commit categories finish")?;
        Ok(true)
    }

    async fn category_counts(&self, user_id: i64) -> Result<Vec<store::CategoryCount>> {
        let rows = sqlx::query(
            "SELECT c.kind, c.label, count(*)::bigint AS count
               FROM document_category c
               JOIN document d ON d.id = c.document_id
              WHERE d.user_id = $1
              GROUP BY c.kind, c.label
              ORDER BY c.kind, c.label",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .context("read category counts")?;
        rows.into_iter()
            .map(|row| {
                Ok(store::CategoryCount {
                    kind: row.try_get("kind")?,
                    label: row.try_get("label")?,
                    count: row.try_get("count")?,
                })
            })
            .collect()
    }

    async fn fail_job(
        &self,
        document_id: String,
        kind: String,
        body_hash: String,
        attempts: i64,
        error: String,
    ) -> Result<()> {
        let policy = store::job_policy(&kind)?;
        let dead = attempts >= policy.max_attempts;
        let state = if dead {
            store::JOB_DEAD
        } else {
            store::JOB_FAILED
        };
        let after = if dead {
            None
        } else {
            let index = (attempts - 1).clamp(0, policy.backoff_secs.len() as i64 - 1) as usize;
            Some(crate::time::in_secs(policy.backoff_secs[index]))
        };
        sqlx::query(
            "UPDATE document_job SET status = $1, next_attempt = $2, error = $3,
                                     body_hash = NULL
             WHERE document_id = $4 AND kind = $5 AND body_hash = $6 AND status = 'running'
               AND EXISTS (SELECT 1 FROM document d
                            WHERE d.id = $4 AND d.body_hash = $6)",
        )
        .bind(state)
        .bind(after)
        .bind(error)
        .bind(&document_id)
        .bind(&kind)
        .bind(&body_hash)
        .execute(&self.pool)
        .await
        .context("record job failure")?;
        Ok(())
    }

    async fn reset_running_jobs(&self) -> Result<usize> {
        Ok(sqlx::query(
            "UPDATE document_job SET status = 'failed', next_attempt = NULL
             WHERE status = 'running'",
        )
        .execute(&self.pool)
        .await?
        .rows_affected() as usize)
    }

    async fn claim_chunks(&self, limit: usize) -> Result<Vec<PendingChunk>> {
        let mut tx = self.pool.begin().await.context("begin chunk claim")?;
        let rows = sqlx::query(
            "SELECT c.id, c.document_id, c.document_seq, c.ordinal, c.text, c.attempts, d.user_id
             FROM chunk c JOIN document d ON d.id = c.document_id
             WHERE d.storage_tier = 'full'
               AND ((c.status = 'pending' AND (c.next_attempt IS NULL OR c.next_attempt <= $2))
                    OR (c.status = 'failed' AND c.next_attempt <= $2))
             ORDER BY c.document_seq, c.ordinal
             LIMIT $1
             FOR UPDATE OF c SKIP LOCKED",
        )
        .bind(limit as i64)
        .bind(crate::time::now_iso())
        .fetch_all(&mut *tx)
        .await
        .context("claim chunks")?;
        let found: Vec<PendingChunk> = rows
            .into_iter()
            .map(|row| {
                Ok(PendingChunk {
                    id: row.try_get("id")?,
                    document_id: row.try_get("document_id")?,
                    document_seq: row.try_get("document_seq")?,
                    ordinal: row.try_get::<i32, _>("ordinal")? as i64,
                    text: row.try_get("text")?,
                    attempts: row.try_get::<i32, _>("attempts")? as i64,
                    user_id: row.try_get("user_id")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let lease = crate::time::in_secs(3600);
        for chunk in &found {
            sqlx::query(
                "UPDATE chunk SET status = 'running', next_attempt = $3
                 WHERE id = $1 AND document_seq = $2 AND status IN ('pending', 'failed')",
            )
            .bind(chunk.id)
            .bind(chunk.document_seq)
            .bind(&lease)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await.context("commit chunk claim")?;
        Ok(found)
    }

    async fn mark_running(&self, chunks: Vec<PendingChunk>) -> Result<usize> {
        if chunks.is_empty() {
            return Ok(0);
        }
        let ids: Vec<i64> = chunks.iter().map(|c| c.id).collect();
        let seqs: Vec<i64> = chunks.iter().map(|c| c.document_seq).collect();
        Ok(sqlx::query(
            "UPDATE chunk c SET status = 'running', next_attempt = $3
             FROM unnest($1::bigint[], $2::bigint[]) AS t(id, seq)
             WHERE c.id = t.id AND c.document_seq = t.seq
               AND c.status IN ('pending', 'failed')",
        )
        .bind(&ids)
        .bind(&seqs)
        .bind(crate::time::in_secs(3600))
        .execute(&self.pool)
        .await?
        .rows_affected() as usize)
    }

    async fn finish_chunk(&self, chunk: PendingChunk, vector: Vec<i8>) -> Result<bool> {
        let mut tx = self.pool.begin().await.context("begin finish_chunk")?;
        let stored = sqlx::query(
            "UPDATE chunk SET status = 'embedded', error = NULL, next_attempt = NULL,
                    attempts = attempts + 1
             WHERE id = $1 AND document_seq = $2",
        )
        .bind(chunk.id)
        .bind(chunk.document_seq)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if stored == 0 {
            tx.commit().await.context("commit discarded embedding")?;
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO chunk_vec (chunk_id, document_seq, user_id, embedding)
             VALUES ($1, $2, $3, $4::halfvec)
             ON CONFLICT (chunk_id) DO UPDATE SET
               document_seq = EXCLUDED.document_seq,
               user_id = EXCLUDED.user_id,
               embedding = EXCLUDED.embedding",
        )
        .bind(chunk.id)
        .bind(chunk.document_seq)
        .bind(chunk.user_id)
        .bind(vector_literal(&vector))
        .execute(&mut *tx)
        .await?;
        refresh_embedded_count(&mut tx, &chunk.document_id).await?;
        tx.commit().await.context("commit finish_chunk")?;
        Ok(true)
    }

    async fn fail_chunk(
        &self,
        chunk: PendingChunk,
        reason: String,
        max_attempts: i64,
        delay: Duration,
    ) -> Result<()> {
        let dead = chunk.attempts + 1 >= max_attempts;
        let next = if dead {
            None
        } else {
            Some(crate::time::in_secs(delay.as_secs().max(1) as i64))
        };
        let trimmed: String = reason.chars().take(400).collect();
        let mut tx = self.pool.begin().await.context("begin fail_chunk")?;
        sqlx::query(
            "UPDATE chunk
             SET status = $2, error = $3, attempts = attempts + 1, next_attempt = $4
             WHERE id = $1 AND document_seq = $5",
        )
        .bind(chunk.id)
        .bind(if dead {
            store::STATUS_DEAD
        } else {
            store::STATUS_FAILED
        })
        .bind(trimmed)
        .bind(next)
        .bind(chunk.document_seq)
        .execute(&mut *tx)
        .await?;
        refresh_embedded_count(&mut tx, &chunk.document_id).await?;
        tx.commit().await.context("commit fail_chunk")?;
        Ok(())
    }

    async fn reset_running(&self) -> Result<usize> {
        Ok(sqlx::query(
            "UPDATE chunk SET status = 'pending', next_attempt = NULL WHERE status = 'running'",
        )
        .execute(&self.pool)
        .await?
        .rows_affected() as usize)
    }

    async fn documents_by_seq(
        &self,
        user_id: i64,
        seqs: Vec<i64>,
    ) -> Result<HashMap<i64, DocMeta>> {
        if seqs.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query(
            "SELECT id, seq, title, url, external_id, domain, source_type, captured_at, summary
             FROM document WHERE user_id = $1 AND seq = ANY($2)",
        )
        .bind(user_id)
        .bind(&seqs)
        .fetch_all(&self.pool)
        .await?;
        let mut out = HashMap::new();
        for row in rows {
            let seq: i64 = row.try_get("seq")?;
            out.insert(
                seq,
                DocMeta {
                    id: row.try_get("id")?,
                    seq,
                    title: row.try_get("title")?,
                    url: row.try_get("url")?,
                    external_id: row.try_get("external_id")?,
                    domain: row.try_get("domain")?,
                    source_type: row.try_get("source_type")?,
                    captured_at: row.try_get("captured_at")?,
                    summary: row.try_get("summary")?,
                    categories: Vec::new(),
                },
            );
        }
        let ids: Vec<String> = out.values().map(|doc| doc.id.clone()).collect();
        let by_document = categories_for(&self.pool, &ids).await?;
        for doc in out.values_mut() {
            if let Some(found) = by_document.get(&doc.id) {
                doc.categories = found.clone();
            }
        }
        Ok(out)
    }

    async fn chunks_by_id(&self, ids: Vec<i64>) -> Result<HashMap<i64, ChunkMatch>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query(
            "SELECT c.document_seq, c.ordinal, c.text
             FROM chunk c WHERE c.id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;
        let mut out = HashMap::new();
        for row in rows {
            let seq: i64 = row.try_get("document_seq")?;
            out.insert(
                seq,
                ChunkMatch {
                    ordinal: row.try_get::<i32, _>("ordinal")? as i64,
                    text: row.try_get("text")?,
                },
            );
        }
        Ok(out)
    }

    fn backend(&self) -> &'static str {
        "postgres"
    }
}

// ---- capture helpers ---------------------------------------------------------

async fn next_seq(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "UPDATE \"sequence\" SET value = value + 1 WHERE name = 'doc' RETURNING value",
    )
    .fetch_one(&mut **tx)
    .await?)
}

async fn find_by_hash(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    hash: &str,
) -> Result<Option<(String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT id, seq FROM document
         WHERE body_hash = $1 AND user_id = $2 AND external_id IS NULL
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(hash)
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Records another encounter of an existing document and makes it due for
/// another review. Shared by the duplicate and refresh paths of
/// [`PostgresStore::capture`].
async fn mark_seen(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: &str,
    consolidate_after: &str,
    prepared: &crate::capture::Prepared,
) -> Result<()> {
    sqlx::query(
        "UPDATE document
            SET seen_count = seen_count + 1,
                last_seen_at = $2,
                consolidate_after = $3,
                quality_root = COALESCE($4, quality_root),
                quality_chars = COALESCE($5, quality_chars),
                quality_link_density = COALESCE($6, quality_link_density),
                quality_paragraphs = COALESCE($7, quality_paragraphs)
          WHERE id = $1",
    )
    .bind(id)
    .bind(crate::time::now_iso())
    .bind(consolidate_after)
    .bind(prepared.quality_root.as_deref())
    .bind(prepared.quality_chars)
    .bind(prepared.quality_link_density)
    .bind(prepared.quality_paragraphs)
    .execute(&mut **tx)
    .await
    .context("mark document seen")?;
    Ok(())
}

async fn find_by_external_id(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    external_id: &str,
) -> Result<Option<(String, i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT id, seq, body_hash FROM document
         WHERE external_id = $1 AND user_id = $2
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(external_id)
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Marks a claimed job done unless the claimed body is gone.
///
/// The `body_hash` and `status = 'running'` conditions are the race guard: a
/// capture that refreshed the document has already reset the job and cleared the
/// artifacts derived from the old body, and this call must not resurrect them.
async fn finish_job(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    document_id: &str,
    kind: &str,
    body_hash: &str,
) -> Result<bool> {
    let changed = sqlx::query(
        "UPDATE document_job SET status = 'done', next_attempt = NULL, error = NULL,
                                 body_hash = NULL
         WHERE document_id = $1 AND body_hash = $2 AND kind = $3 AND status = 'running'
           AND EXISTS (SELECT 1 FROM document d
                        WHERE d.id = $1 AND d.body_hash = $2)",
    )
    .bind(document_id)
    .bind(body_hash)
    .bind(kind)
    .execute(&mut **tx)
    .await
    .context("mark job done")?
    .rows_affected();
    Ok(changed > 0)
}

async fn insert_rows(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: &str,
    seq: i64,
    user_id: i64,
    prepared: &Prepared,
    chunks: &[crate::chunk::Chunk],
    consolidate_after: &str,
) -> Result<()> {
    let now = crate::time::now_iso();
    let (words, job_status) = match prepared.processing {
        store::Processing::Prose => (
            crate::chunk::word_count(&prepared.body) as i64,
            store::JOB_PENDING,
        ),
        store::Processing::Verbatim => (0, store::JOB_SKIPPED),
    };
    sqlx::query(
        "INSERT INTO document (id, seq, user_id, body, body_hash, title, url, external_id,
                               domain, source_type, captured_at, updated_at, word_count,
                               chunk_count, embedded_count, storage_tier, summary,
                               seen_count, last_seen_at, consolidate_after,
                               quality_root, quality_chars, quality_link_density,
                               quality_paragraphs)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11, $12, $13, 0, 'full',
                 NULL, 1, $11, $14, $15, $16, $17, $18)
         ON CONFLICT (id) DO UPDATE SET
           seq            = EXCLUDED.seq,
           user_id        = EXCLUDED.user_id,
           body           = EXCLUDED.body,
           body_hash      = EXCLUDED.body_hash,
           title          = EXCLUDED.title,
           url            = EXCLUDED.url,
           external_id    = EXCLUDED.external_id,
           domain         = EXCLUDED.domain,
           source_type    = EXCLUDED.source_type,
           updated_at     = EXCLUDED.updated_at,
           word_count     = EXCLUDED.word_count,
           chunk_count    = EXCLUDED.chunk_count,
           embedded_count = 0,
           storage_tier   = 'full',
           summary        = NULL,
           seen_count     = document.seen_count + 1,
           last_seen_at   = EXCLUDED.last_seen_at,
           consolidate_after = EXCLUDED.consolidate_after,
           quality_root   = EXCLUDED.quality_root,
           quality_chars  = EXCLUDED.quality_chars,
           quality_link_density = EXCLUDED.quality_link_density,
           quality_paragraphs = EXCLUDED.quality_paragraphs",
    )
    .bind(id)
    .bind(seq)
    .bind(user_id)
    .bind(&prepared.body)
    .bind(&prepared.body_hash)
    .bind(&prepared.title)
    .bind(&prepared.url)
    .bind(&prepared.external_id)
    .bind(&prepared.domain)
    .bind(&prepared.source_type)
    .bind(&now)
    .bind(words)
    .bind(chunks.len() as i64)
    .bind(consolidate_after)
    .bind(&prepared.quality_root)
    .bind(prepared.quality_chars)
    .bind(prepared.quality_link_density)
    .bind(prepared.quality_paragraphs)
    .execute(&mut **tx)
    .await
    .context("insert document row")?;

    // A refresh replaces the body, so every result derived from the old text is no
    // longer true. Resetting the job here (inside the capture transaction) means
    // the worker's body-hash guard is a second line of defence, not the only one.
    sqlx::query(
        "INSERT INTO document_job (document_id, kind, status, attempts)
         VALUES ($1, $2, $3, 0)
         ON CONFLICT (document_id, kind) DO UPDATE SET
           status       = EXCLUDED.status,
           attempts     = 0,
           next_attempt = NULL,
           error        = NULL,
           body_hash    = NULL",
    )
    .bind(id)
    .bind(store::JOB_SUMMARY)
    .bind(job_status)
    .execute(&mut **tx)
    .await
    .context("reset summary job")?;

    // Categorization derives from the body like the summary: reset its job
    // and drop the previous labels in the same transaction (see sqlite.rs).
    sqlx::query(
        "INSERT INTO document_job (document_id, kind, status, attempts)
         VALUES ($1, $2, $3, 0)
         ON CONFLICT (document_id, kind) DO UPDATE SET
           status       = EXCLUDED.status,
           attempts     = 0,
           next_attempt = NULL,
           error        = NULL,
           body_hash    = NULL",
    )
    .bind(id)
    .bind(store::JOB_CATEGORIZE)
    .bind(job_status)
    .execute(&mut **tx)
    .await
    .context("reset categorize job")?;
    sqlx::query("DELETE FROM document_category WHERE document_id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await
        .context("clear stale categories")?;

    for c in chunks {
        sqlx::query(
            "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length, status)
             VALUES ($1, $2, $3, $4, $5, $6, 'pending')",
        )
        .bind(id)
        .bind(seq)
        .bind(c.ordinal as i64)
        .bind(&c.text)
        .bind(c.start as i64)
        .bind(c.length as i64)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn delete_document_rows(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    document_id: &str,
) -> Result<()> {
    sqlx::query("DELETE FROM chunk WHERE document_id = $1")
        .bind(document_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn record_idempotency(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    key: Option<&str>,
    result: &crate::store::CaptureResult,
) -> Result<()> {
    let Some(key) = key else {
        return Ok(());
    };
    let json = serde_json::to_string(result).context("serialize capture result")?;
    sqlx::query(
        "INSERT INTO idempotency (user_id, key, document_id, created_at, response)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, key) DO UPDATE SET
           document_id = EXCLUDED.document_id,
           created_at  = EXCLUDED.created_at,
           response    = EXCLUDED.response",
    )
    .bind(user_id)
    .bind(key)
    .bind(&result.id)
    .bind(crate::time::now_iso())
    .bind(json)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn stored_result(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    id: &str,
    matched_by: crate::store::MatchedBy,
) -> Result<crate::store::CaptureResult> {
    let row = sqlx::query(
        "SELECT id, seq, word_count, chunk_count, embedded_count
         FROM document WHERE id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| anyhow::anyhow!("capture refers to missing document {id}"))?;
    let chunk_count: i64 = row.try_get("chunk_count")?;
    let embedded_count: i64 = row.try_get("embedded_count")?;
    Ok(crate::store::CaptureResult {
        id: row.try_get("id")?,
        seq: row.try_get("seq")?,
        status: "duplicate".into(),
        chunk_count: chunk_count as usize,
        word_count: row.try_get::<i64, _>("word_count")? as usize,
        duplicate: true,
        matched_by,
        embedded: embedded_count == chunk_count,
    })
}

// ---- shared read helpers -----------------------------------------------------

async fn refresh_embedded_count(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    document_id: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE document SET embedded_count = (
             SELECT count(*) FROM chunk WHERE document_id = $1 AND status = 'embedded'
         ) WHERE id = $1",
    )
    .bind(document_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The filtered document listing's SQL up to (not including) `ORDER BY`:
/// `select` projected from `document d` narrowed by `filters`, the
/// category groups to bind after the seven fixed filter parameters, and
/// the next free placeholder index. Shared by the list and its count so
/// the total can never drift from the pages it totals.
fn filtered_document_sql(
    select: &str,
    filters: &Filters,
) -> (String, Vec<(String, Vec<String>)>, usize) {
    let mut sql = format!(
        "SELECT {select}
         FROM document d
         WHERE d.user_id = $1
           AND ($2::text IS NULL OR d.domain = $2)
           AND ($3::text IS NULL OR lower(d.source_type) = $3)
           AND ($4::text IS NULL OR d.captured_at >= $4)
           AND ($5::text IS NULL OR d.captured_at <= $5)
           AND ($6::text IS NULL OR d.external_id = $6)
           AND ($7::text IS NULL OR d.url = $7)"
    );
    let mut index = 8;
    for _ in filters.category_groups() {
        sql.push_str(&format!(
            " AND EXISTS (SELECT 1 FROM document_category c
                          WHERE c.document_id = d.id AND c.kind = ${index} AND c.label = ANY(${}))",
            index + 1
        ));
        index += 2;
    }
    (sql, filters.category_groups(), index)
}

/// Batch-reads stored categories for many documents, keyed by document id.
async fn categories_for(
    pool: &PgPool,
    document_ids: &[String],
) -> Result<std::collections::HashMap<String, Vec<store::Category>>> {
    if document_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let rows = sqlx::query(
        "SELECT document_id, kind, label FROM document_category
          WHERE document_id = ANY($1) ORDER BY document_id, kind",
    )
    .bind(document_ids)
    .fetch_all(pool)
    .await
    .context("read categories")?;
    let mut out: std::collections::HashMap<String, Vec<store::Category>> =
        std::collections::HashMap::new();
    for row in rows {
        let document_id: String = row.try_get("document_id")?;
        out.entry(document_id).or_default().push(store::Category {
            kind: row.try_get("kind")?,
            label: row.try_get("label")?,
        });
    }
    Ok(out)
}

fn doc_from_row(row: PgRow) -> Result<Doc> {
    let chunk_count: i64 = row.try_get("chunk_count")?;
    let embedded_count: i64 = row.try_get("embedded_count")?;
    let tier: String = row.try_get("storage_tier")?;
    Ok(Doc {
        id: row.try_get("id")?,
        seq: row.try_get("seq")?,
        title: row.try_get("title")?,
        url: row.try_get("url")?,
        external_id: row.try_get("external_id")?,
        domain: row.try_get("domain")?,
        source_type: row.try_get("source_type")?,
        captured_at: row.try_get("captured_at")?,
        updated_at: row.try_get("updated_at")?,
        word_count: row.try_get("word_count")?,
        chunk_count,
        embedded_count,
        embedded: embedded_count == chunk_count,
        storage_tier: StorageTier::parse(&tier).unwrap_or(StorageTier::Full),
        summary: row.try_get("summary")?,
        categories: Vec::new(),
    })
}

fn doc_body_from_row(row: PgRow) -> Result<DocBody> {
    let chunk_count: i64 = row.try_get("chunk_count")?;
    let embedded_count: i64 = row.try_get("embedded_count")?;
    let tier: String = row.try_get("storage_tier")?;
    let storage_tier = StorageTier::parse(&tier).unwrap_or(StorageTier::Full);
    let body: String = row.try_get("body")?;
    Ok(DocBody {
        id: row.try_get("id")?,
        seq: row.try_get("seq")?,
        // Only a `full` document still has text; the other tiers keep an empty
        // placeholder in the column.
        body: (storage_tier == StorageTier::Full).then_some(body),
        title: row.try_get("title")?,
        url: row.try_get("url")?,
        external_id: row.try_get("external_id")?,
        domain: row.try_get("domain")?,
        source_type: row.try_get("source_type")?,
        captured_at: row.try_get("captured_at")?,
        updated_at: row.try_get("updated_at")?,
        word_count: row.try_get("word_count")?,
        chunk_count,
        embedded_count,
        embedded: embedded_count == chunk_count,
        storage_tier: StorageTier::parse(&tier).unwrap_or(StorageTier::Full),
        summary: row.try_get("summary")?,
        categories: Vec::new(),
    })
}

/// 256 random bits as hex, the same shape the SQLite store mints.
fn session_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn api_key_from_row(row: PgRow) -> Result<ApiKey> {
    Ok(ApiKey {
        id: row.try_get("id")?,
        user_id: row.try_get("user_id")?,
        name: row.try_get("name")?,
        prefix: row.try_get("prefix")?,
        created_at: row.try_get("created_at")?,
        last_used_at: row.try_get("last_used_at")?,
    })
}

/// Parses pgvector's text output for a halfvec back into int8 components.
///
/// The stored components are the integers written by [`vector_literal`], held
/// as fp16: every integer up to 2048 is exact there, so rounding the parsed
/// floats recovers the originals. Output spelling (a trailing `.0` or not)
/// is pgvector's business; parsing floats makes this indifferent to it.
fn parse_vector_literal(text: &str) -> Result<Vec<i8>> {
    let body = text.trim().trim_start_matches('[').trim_end_matches(']');
    if body.trim().is_empty() {
        return Ok(Vec::new());
    }
    body.split(',')
        .map(|part| {
            let value: f64 = part
                .trim()
                .parse()
                .with_context(|| format!("parse stored vector component {part:?}"))?;
            if !value.is_finite() {
                bail!("stored vector component {part:?} is not finite");
            }
            Ok(value.round().clamp(-127.0, 127.0) as i8)
        })
        .collect()
}

/// pgvector's text input format for a halfvec.
pub(crate) fn vector_literal(v: &[i8]) -> String {
    let body = v
        .iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(",");
    format!("[{body}]")
}

pub(crate) fn literal(v: &[f32]) -> String {
    let body = v
        .iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(",");
    format!("[{body}]")
}

/// A short excerpt around the first matching term, with the same ellipsis markers
/// the FTS5 snippet uses. Postgres' `ts_headline` would be the alternative, but it
/// highlights, and the UI expects plain text.
fn excerpt(body: &str, terms: &[String]) -> String {
    const WINDOW: usize = 320;
    let lower = body.to_lowercase();
    let Some(mut byte_pos) = terms.iter().filter_map(|term| lower.find(term)).min() else {
        return body.chars().take(WINDOW).collect();
    };
    // Case folding can change the byte length on non-ASCII text, so a position
    // from the folded string is not guaranteed to be a boundary in the original.
    while byte_pos > 0 && !body.is_char_boundary(byte_pos) {
        byte_pos -= 1;
    }
    let char_pos = body[..byte_pos].chars().count();
    let start = char_pos.saturating_sub(WINDOW / 4);
    let end = (start + WINDOW).min(body.chars().count());
    let mut out: String = body
        .chars()
        .skip(start)
        .take(end - start)
        .collect::<String>();
    if start > 0 {
        out = format!(" … {out}");
    }
    if end < body.chars().count() {
        out.push_str(" … ");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::parse_vector_literal;

    #[test]
    fn stored_vectors_parse_back_to_their_int8_components() {
        // Integer spellings, decimal spellings and negative zero all come
        // back as the components `vector_literal` wrote.
        assert_eq!(
            parse_vector_literal("[127,0,-12,3]").unwrap(),
            vec![127, 0, -12, 3]
        );
        assert_eq!(
            parse_vector_literal("[127.0, 0, -12.0, 3]").unwrap(),
            vec![127, 0, -12, 3]
        );
        assert_eq!(parse_vector_literal("[]").unwrap(), Vec::<i8>::new());
        assert!(parse_vector_literal("[1,oops]").is_err());
    }
}
