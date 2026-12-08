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
    self, ApiKey, Counts, Doc, DocBody, NewApiKey, NewSession, PendingChunk, PendingJob,
    RetentionRule, RetentionRuleDraft, Session, Tag, TagCount, User,
};
use crate::taxonomy::{self, TagKind, TagVariant};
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

/// Claims the one-time default policy for a user and inserts it. The claim is a
/// single conditional update, so two concurrent first requests cannot both seed.
/// A failed insert releases the claim so the next request can retry.
async fn seed_retention_if_needed(pool: &PgPool, user_id: i64) -> Result<()> {
    let claimed: Option<i64> = sqlx::query_scalar(
        "UPDATE \"user\" SET retention_seeded = true
         WHERE id = $1 AND retention_seeded = false
         RETURNING id",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .context("claim retention seed")?;
    if claimed.is_none() {
        return Ok(());
    }
    // An upgraded archive may already have hand-written rules. Keep them: the
    // starter policy is for users who never configured retention, not a reset.
    let has_rules: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM retention_rule WHERE user_id = $1)")
            .bind(user_id)
            .fetch_one(pool)
            .await
            .context("check retention rules before seeding")?;
    if has_rules {
        return Ok(());
    }

    let now = crate::time::now_iso();
    for draft in crate::retention::default_rules() {
        let filters =
            serde_json::to_string(&draft.filters).context("serialize default rule filters")?;
        let result = sqlx::query(
            "INSERT INTO retention_rule
               (id, user_id, name, after_days, target_tier, filters, enabled, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(user_id)
        .bind(&draft.name)
        .bind(draft.after_days)
        .bind(draft.target_tier.as_str())
        .bind(filters)
        .bind(draft.enabled)
        .bind(&now)
        .execute(pool)
        .await
        .with_context(|| format!("insert default retention rule {}", draft.name));
        if let Err(error) = result {
            let _ = sqlx::query("UPDATE \"user\" SET retention_seeded = false WHERE id = $1")
                .bind(user_id)
                .execute(pool)
                .await;
            return Err(error);
        }
    }
    Ok(())
}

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
const MIGRATIONS: &[i64] = &[1, 2, 3, 4, 5, 6, 7, 8, 9];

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
            sqlx::raw_sql(&schema_sql(expect.dim))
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
                let Some(label) = crate::config::normalize_topic_label(&raw) else {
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
                if *next >= crate::config::MAX_TOPICS as i64 {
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
                let topics: Vec<crate::config::Topic> = rows
                    .into_iter()
                    .map(|row| {
                        Ok(crate::config::Topic {
                            label: row.try_get("label")?,
                            description: row.try_get("description")?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;

                let kinds = crate::taxonomy::default_tag_kinds(&topics);
                for (position, kind) in kinds.iter().enumerate() {
                    sqlx::query(
                        "INSERT INTO user_tag_kind
                           (user_id, kind, title, instructions, required, position)
                         VALUES ($1, $2, $3, $4, $5, $6)",
                    )
                    .bind(user_id)
                    .bind(&kind.kind)
                    .bind(&kind.title)
                    .bind(&kind.instructions)
                    .bind(kind.required)
                    .bind(position as i32)
                    .execute(&mut **tx)
                    .await
                    .with_context(|| format!("migrate kind {}", kind.kind))?;
                    for (variant_position, variant) in kind.variants.iter().enumerate() {
                        sqlx::query(
                            "INSERT INTO user_tag_variant
                               (user_id, kind, label, description, position)
                             VALUES ($1, $2, $3, $4, $5)",
                        )
                        .bind(user_id)
                        .bind(&kind.kind)
                        .bind(&variant.label)
                        .bind(&variant.description)
                        .bind(variant_position as i32)
                        .execute(&mut **tx)
                        .await
                        .with_context(|| format!("migrate variant {}", variant.label))?;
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
        sql.push_str(&format!(
            " ORDER BY
                (CASE WHEN coalesce(title, '') ILIKE ANY ($2::text[]) THEN 1 ELSE 0 END) DESC,
                ts_rank(search, plainto_tsquery('simple', ${index})) DESC,
                similarity(body, ${index}) DESC,
                seq DESC
              LIMIT ${next}",
            next = index + 1
        ));

        let mut statement = sqlx::query(&sql).bind(user_id).bind(&patterns);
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
             RETURNING id, display_name, retention_seeded",
        )
        .bind(&issuer)
        .bind(&subject)
        .bind(&display_name)
        .bind(crate::time::now_iso())
        .fetch_one(&self.pool)
        .await
        .context("ensure user")?;
        let id: i64 = row.try_get("id")?;
        // A first login materialises the starter retention policy too, so the
        // archive begins maintaining itself without a visit to the retention page.
        if !row.try_get::<bool, _>("retention_seeded")? {
            seed_retention_if_needed(&self.pool, id).await?;
        }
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
                revoked_at: None,
            },
        })
    }

    async fn api_key_user(&self, secret: String) -> Result<Option<User>> {
        let hash = store::hash_api_key(&secret);
        let row = sqlx::query(
            "SELECT u.id, u.issuer, u.subject, u.display_name, k.id AS key_id
             FROM api_key k JOIN \"user\" u ON u.id = k.user_id
             WHERE k.key_hash = $1 AND k.revoked_at IS NULL",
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
            "SELECT id, user_id, name, prefix, created_at, last_used_at, revoked_at
             FROM api_key WHERE user_id = $1 ORDER BY created_at DESC, id DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .context("list api keys")?;
        rows.into_iter().map(api_key_from_row).collect()
    }

    async fn revoke_api_key(&self, user_id: i64, id: String) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE api_key SET revoked_at = $1
             WHERE id = $2 AND user_id = $3 AND revoked_at IS NULL",
        )
        .bind(crate::time::now_iso())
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

        if let Some(key) = prepared.idempotency_key.as_deref() {
            if let Some((document_id, response)) = sqlx::query_as::<_, (String, String)>(
                "SELECT document_id, response FROM idempotency WHERE user_id = $1 AND key = $2",
            )
            .bind(user_id)
            .bind(key)
            .fetch_optional(&mut *tx)
            .await
            .context("look up idempotency key")?
            {
                let mut result =
                    match serde_json::from_str::<crate::store::CaptureResult>(&response) {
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
        }

        if let Some(external_id) = prepared.external_id.as_deref() {
            if let Some((id, _seq, stored_hash)) =
                find_by_external_id(&mut tx, user_id, external_id).await?
            {
                if stored_hash == prepared.body_hash {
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
                insert_rows(&mut tx, &id, new_seq, user_id, &prepared, &chunks).await?;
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
        }

        if prepared.external_id.is_none() {
            if let Some((id, _seq)) = find_by_hash(&mut tx, user_id, &prepared.body_hash).await? {
                let result =
                    stored_result(&mut tx, user_id, &id, crate::store::MatchedBy::ContentHash)
                        .await?;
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
        }

        let chunks = prepared.chunks(&cfg)?;
        let id = uuid::Uuid::now_v7().to_string();
        let seq = next_seq(&mut tx).await?;
        insert_rows(&mut tx, &id, seq, user_id, &prepared, &chunks).await?;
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
        let tags = (!filters.tags.is_empty()).then(|| filters.tags.clone());
        let all_tags = filters.tag_mode == crate::search::TagMode::All;
        let rows = sqlx::query(
            "SELECT d.id, d.seq, d.title, d.url, d.external_id, d.domain, d.source_type,
                    d.captured_at, d.updated_at, d.word_count, d.chunk_count, d.embedded_count,
                    d.storage_tier, d.summary
             FROM document d
             WHERE d.user_id = $1
               AND ($2::text IS NULL OR d.domain = $2)
               AND ($3::text IS NULL OR lower(d.source_type) = $3)
               AND ($4::text IS NULL OR d.captured_at >= $4)
               AND ($5::text IS NULL OR d.captured_at <= $5)
               AND ($6::text[] IS NULL OR
                    CASE WHEN $7::boolean THEN
                      (SELECT count(DISTINCT lower(t.label)) FROM document_tag t
                       WHERE t.document_id = d.id AND lower(t.label) = ANY($6))
                        = cardinality($6)
                    ELSE
                      EXISTS (SELECT 1 FROM document_tag t
                              WHERE t.document_id = d.id AND lower(t.label) = ANY($6))
                    END)
               AND ($8::text IS NULL OR d.external_id = $8)
               AND ($9::text IS NULL OR d.url = $9)
             ORDER BY d.seq DESC LIMIT $10 OFFSET $11",
        )
        .bind(user_id)
        .bind(filters.domain)
        .bind(filters.source_type)
        .bind(filters.since)
        .bind(filters.until)
        .bind(tags)
        .bind(all_tags)
        .bind(filters.external_id)
        .bind(filters.url)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .context("list documents")?;
        let mut docs = rows
            .into_iter()
            .map(doc_from_row)
            .collect::<Result<Vec<_>>>()?;
        let ids: Vec<String> = docs.iter().map(|d| d.id.clone()).collect();
        let mut tags = tags_for(&self.pool, user_id, &ids).await?;
        for doc in &mut docs {
            doc.tags = tags.remove(&doc.id).unwrap_or_default();
        }
        Ok(docs)
    }

    async fn get_document(&self, user_id: i64, id: String) -> Result<Option<DocBody>> {
        let row = sqlx::query(
            "SELECT id, seq, body, body_z, storage_tier, title, url, external_id, domain,
                    source_type, captured_at, updated_at, word_count, chunk_count, embedded_count,
                    summary
             FROM document WHERE id = $1 AND user_id = $2",
        )
        .bind(&id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .context("look up document")?;
        let Some(row) = row else {
            return Ok(None);
        };
        let mut doc_body = doc_body_from_row(row)?;
        let mut tags = tags_for(&self.pool, user_id, std::slice::from_ref(&id)).await?;
        doc_body.tags = tags.remove(&id).unwrap_or_default();
        Ok(Some(doc_body))
    }

    async fn set_tier(
        &self,
        user_id: i64,
        id: String,
        target: StorageTier,
    ) -> Result<Option<StorageTier>> {
        let mut tx = self.pool.begin().await.context("begin tier change")?;
        // Lock the row for the whole move: a concurrent capture (which also
        // updates `document`) or a second tier change must not interleave with
        // the coverage check and make the stored tier disagree with its rows.
        let row = sqlx::query(
            "SELECT seq, body, body_z, storage_tier FROM document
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
        let body: String = row.try_get("body")?;
        let body_z: Option<Vec<u8>> = row.try_get("body_z")?;
        let raw_tier: String = row.try_get("storage_tier")?;
        let from = StorageTier::parse(&raw_tier).unwrap_or(StorageTier::Full);
        if from == target {
            return Ok(Some(from));
        }
        if !tier::can_move(from, target) {
            return Err(TierError::Irreversible { from, to: target }.into());
        }

        if target == StorageTier::Archived || target == StorageTier::Semantic {
            let chunks: i64 =
                sqlx::query_scalar("SELECT count(*)::bigint FROM chunk WHERE document_id = $1")
                    .bind(&id)
                    .fetch_one(&mut *tx)
                    .await
                    .context("count chunks")?;
            if target == StorageTier::Semantic && chunks == 0 {
                return Err(TierError::NoChunks.into());
            }
            if chunks > 0 {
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
            }
        }

        let body = tier::visible_body(&body, body_z.as_deref())?;
        match target {
            StorageTier::Full => {
                let body = body.context("archived document has no body to restore")?;
                sqlx::query(
                    "UPDATE document SET body = $2, body_z = NULL, storage_tier = 'full'
                     WHERE id = $1 AND user_id = $3",
                )
                .bind(&id)
                .bind(&body)
                .bind(user_id)
                .execute(&mut *tx)
                .await
                .context("restore document body")?;
                sqlx::query(
                    "UPDATE chunk SET text = substr($2, start + 1, length)
                     WHERE document_id = $1",
                )
                .bind(&id)
                .bind(&body)
                .execute(&mut *tx)
                .await
                .context("restore chunk text")?;
            }
            StorageTier::Archived => {
                let body = body.context("document has no body to archive")?;
                let compressed = tier::compress(&body)?;
                sqlx::query(
                    "UPDATE document SET body = '', body_z = $2, storage_tier = 'archived'
                     WHERE id = $1 AND user_id = $3",
                )
                .bind(&id)
                .bind(compressed)
                .bind(user_id)
                .execute(&mut *tx)
                .await
                .context("archive document body")?;
                sqlx::query("UPDATE chunk SET text = '' WHERE document_id = $1")
                    .bind(&id)
                    .execute(&mut *tx)
                    .await
                    .context("blank chunk text")?;
            }
            StorageTier::Semantic => {
                sqlx::query(
                    "UPDATE document SET body = '', body_z = NULL, storage_tier = 'semantic'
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
                    "UPDATE document SET body = '', body_z = NULL, storage_tier = 'stub',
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
                 WHERE document_id = $1 AND kind = $2 AND status IN ('pending', 'failed')",
            )
            .bind(&id)
            .bind(store::JOB_SUMMARY)
            .execute(&mut *tx)
            .await
            .context("skip summary job without text")?;
        }
        tx.commit().await.context("commit tier change")?;
        Ok(Some(target))
    }

    async fn delete_document(&self, user_id: i64, id: String) -> Result<Option<i64>> {
        let Some((seq, _)) = find_document(&self.pool, user_id, &id).await? else {
            return Ok(None);
        };
        let mut tx = self.pool.begin().await.context("begin delete")?;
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

    async fn retention_users(&self) -> Result<Vec<i64>> {
        sqlx::query_scalar("SELECT DISTINCT user_id FROM retention_rule WHERE enabled")
            .fetch_all(&self.pool)
            .await
            .context("read retention owners")
    }

    async fn list_retention_rules(&self, user_id: i64) -> Result<Vec<RetentionRule>> {
        let rows = sqlx::query(
            "SELECT id, name, after_days, target_tier, filters, enabled
             FROM retention_rule WHERE user_id = $1
             ORDER BY after_days, name",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .context("list retention rules")?;
        rows.into_iter()
            .map(|row| {
                let raw_tier: String = row.try_get("target_tier")?;
                let raw_filters: String = row.try_get("filters")?;
                Ok(RetentionRule {
                    id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    after_days: row.try_get("after_days")?,
                    target_tier: StorageTier::parse(&raw_tier).unwrap_or(StorageTier::Full),
                    filters: serde_json::from_str(&raw_filters).unwrap_or_default(),
                    enabled: row.try_get("enabled")?,
                })
            })
            .collect()
    }

    async fn replace_retention_rules(
        &self,
        user_id: i64,
        drafts: Vec<RetentionRuleDraft>,
    ) -> Result<Vec<RetentionRule>> {
        let mut tx = self.pool.begin().await.context("begin retention replace")?;
        // Only an id this user already owns may survive the replacement.
        let existing: Vec<String> =
            sqlx::query_scalar("SELECT id FROM retention_rule WHERE user_id = $1")
                .bind(user_id)
                .fetch_all(&mut *tx)
                .await
                .context("read existing rule ids")?;
        sqlx::query("DELETE FROM retention_rule WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .context("clear retention rules")?;
        let now = crate::time::now_iso();
        // A repeated id would hit the primary key; treat it as a new rule.
        let mut kept = std::collections::HashSet::new();
        for draft in drafts {
            let id = draft
                .id
                .filter(|id| existing.contains(id) && kept.insert(id.clone()))
                .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
            let filters =
                serde_json::to_string(&draft.filters).context("serialize rule filters")?;
            sqlx::query(
                "INSERT INTO retention_rule
                   (id, user_id, name, after_days, target_tier, filters, enabled, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(id)
            .bind(user_id)
            .bind(&draft.name)
            .bind(draft.after_days)
            .bind(draft.target_tier.as_str())
            .bind(filters)
            .bind(draft.enabled)
            .bind(&now)
            .execute(&mut *tx)
            .await
            .with_context(|| format!("insert retention rule {}", draft.name))?;
        }
        tx.commit().await.context("commit retention replace")?;
        self.list_retention_rules(user_id).await
    }

    async fn counts(&self) -> Result<Counts> {
        counts(&self.pool).await
    }

    async fn list_tags(&self, user_id: i64) -> Result<Vec<TagCount>> {
        let rows = sqlx::query(
            "SELECT t.kind, t.label, count(*)::bigint AS n
             FROM document_tag t JOIN document d ON d.id = t.document_id
             WHERE d.user_id = $1
             GROUP BY t.kind, t.label ORDER BY t.kind, n DESC, t.label",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .context("list tags")?;
        rows.into_iter()
            .map(|row| {
                Ok(TagCount {
                    kind: row.try_get("kind")?,
                    label: row.try_get("label")?,
                    count: row.try_get("n")?,
                })
            })
            .collect()
    }

    async fn tags_for(&self, user_id: i64, ids: Vec<String>) -> Result<HashMap<String, Vec<Tag>>> {
        tags_for(&self.pool, user_id, &ids).await
    }

    async fn list_tag_kinds(&self, user_id: i64, defaults: Vec<TagKind>) -> Result<Vec<TagKind>> {
        let seeded: bool = sqlx::query_scalar("SELECT taxonomy_seeded FROM \"user\" WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .context("read taxonomy seed marker")?
            .unwrap_or(false);
        let existing = query_tag_kinds(&self.pool, user_id).await?;
        if seeded && !existing.is_empty() {
            return Ok(existing);
        }

        let kinds = taxonomy::seed_kinds(existing, &defaults, seeded);
        write_tag_kinds(&self.pool, user_id, &kinds).await?;
        Ok(kinds)
    }

    async fn replace_tag_kinds(&self, user_id: i64, kinds: Vec<TagKind>) -> Result<Vec<TagKind>> {
        write_tag_kinds(&self.pool, user_id, &kinds).await?;
        query_tag_kinds(&self.pool, user_id).await
    }

    async fn rename_tag(
        &self,
        user_id: i64,
        kind: String,
        from: String,
        to: String,
    ) -> Result<u64> {
        if from == to {
            return Ok(0);
        }
        let mut tx = self.pool.begin().await.context("begin tag rename")?;
        sqlx::query(
            "DELETE FROM document_tag t USING document d
             WHERE t.document_id = d.id AND d.user_id = $1
               AND t.kind = $2 AND t.label = $3",
        )
        .bind(user_id)
        .bind(&kind)
        .bind(&to)
        .execute(&mut *tx)
        .await
        .context("clear renamed tag target")?;
        let changed = sqlx::query(
            "UPDATE document_tag t SET label = $3 FROM document d
             WHERE t.document_id = d.id AND d.user_id = $1
               AND t.kind = $2 AND t.label = $4",
        )
        .bind(user_id)
        .bind(&kind)
        .bind(&to)
        .bind(&from)
        .execute(&mut *tx)
        .await
        .context("rename tag")?
        .rows_affected();
        tx.commit().await.context("commit tag rename")?;
        Ok(changed)
    }

    async fn delete_tag(&self, user_id: i64, kind: String, label: String) -> Result<u64> {
        let changed = sqlx::query(
            "DELETE FROM document_tag t USING document d
             WHERE t.document_id = d.id AND d.user_id = $1
               AND t.kind = $2 AND t.label = $3",
        )
        .bind(user_id)
        .bind(&kind)
        .bind(&label)
        .execute(&self.pool)
        .await
        .context("delete tag")?
        .rows_affected();
        Ok(changed)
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

    async fn finish_tags(
        &self,
        document_id: String,
        body_hash: String,
        tags: Vec<Tag>,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.context("begin tag finish")?;
        if !finish_job(&mut tx, &document_id, store::JOB_TAG, &body_hash).await? {
            tx.commit().await.context("commit skipped tag finish")?;
            return Ok(false);
        }
        // A tagging pass replaces every label on the document; the topic list is
        // the only user-managed vocabulary.
        sqlx::query("DELETE FROM document_tag WHERE document_id = $1")
            .bind(&document_id)
            .execute(&mut *tx)
            .await?;
        let now = crate::time::now_iso();
        for tag in tags {
            sqlx::query(
                "INSERT INTO document_tag (document_id, kind, label, created_at)
                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(&document_id)
            .bind(&tag.kind)
            .bind(&tag.label)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await.context("commit tag finish")?;
        Ok(true)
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
                    tags: Vec::new(),
                },
            );
        }
        Ok(out)
    }

    async fn chunks_by_id(&self, ids: Vec<i64>) -> Result<HashMap<i64, ChunkMatch>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        // An archived document blanked its chunk text but kept the body
        // (compressed) and the chunk offsets, so the snippet can be rebuilt here.
        let rows = sqlx::query(
            "SELECT c.document_seq, c.ordinal, c.text, c.start, c.length,
                    d.body, d.body_z
             FROM chunk c JOIN document d ON d.id = c.document_id
             WHERE c.id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;
        let mut bodies: HashMap<i64, Option<String>> = HashMap::new();
        let mut out = HashMap::new();
        for row in rows {
            let seq: i64 = row.try_get("document_seq")?;
            let text: String = row.try_get("text")?;
            let text = if text.is_empty() {
                let body: String = row.try_get("body")?;
                let body_z: Option<Vec<u8>> = row.try_get("body_z")?;
                let body = bodies
                    .entry(seq)
                    .or_insert_with(|| tier::visible_body(&body, body_z.as_deref()).ok().flatten());
                body.as_deref()
                    .map(|body| {
                        tier::slice_chars(
                            body,
                            row.try_get::<i32, _>("start").unwrap_or(0) as i64,
                            row.try_get::<i32, _>("length").unwrap_or(0) as i64,
                        )
                    })
                    .unwrap_or_default()
            } else {
                text
            };
            out.insert(
                seq,
                ChunkMatch {
                    ordinal: row.try_get::<i32, _>("ordinal")? as i64,
                    text,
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

async fn find_document(pool: &PgPool, user_id: i64, id: &str) -> Result<Option<(i64, String)>> {
    Ok(
        sqlx::query_as("SELECT seq, body_hash FROM document WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .fetch_optional(pool)
            .await?,
    )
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
) -> Result<()> {
    let now = crate::time::now_iso();
    let (words, job_status) = match prepared.processing {
        store::Processing::Prose => (
            crate::chunk::word_count(&prepared.body) as i64,
            store::JOB_PENDING,
        ),
        store::Processing::Verbatim => (0, store::JOB_SKIPPED),
    };
    sqlx::query("DELETE FROM document_tag WHERE document_id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO document (id, seq, user_id, body, body_z, body_hash, title, url, external_id,
                               domain, source_type, captured_at, updated_at, word_count,
                               chunk_count, embedded_count, storage_tier, summary)
         VALUES ($1, $2, $3, $4, NULL, $5, $6, $7, $8, $9, $10, $11, $11, $12, $13, 0, 'full', NULL)
         ON CONFLICT (id) DO UPDATE SET
           seq            = EXCLUDED.seq,
           user_id        = EXCLUDED.user_id,
           body           = EXCLUDED.body,
           body_z         = NULL,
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
           summary        = NULL",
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
    .execute(&mut **tx)
    .await
    .context("insert document row")?;

    // A refresh replaces the body, so every result derived from the old text is no
    // longer true. Resetting the jobs here (inside the capture transaction) means
    // each worker's body-hash guard is a second line of defence, not the only one.
    for kind in [store::JOB_TAG, store::JOB_SUMMARY] {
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
        .bind(kind)
        .bind(job_status)
        .execute(&mut **tx)
        .await
        .with_context(|| format!("reset {kind} job"))?;
    }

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

async fn tags_for(
    pool: &PgPool,
    user_id: i64,
    ids: &[String],
) -> Result<HashMap<String, Vec<Tag>>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(
        "SELECT t.document_id, t.kind, t.label
         FROM document_tag t JOIN document d ON d.id = t.document_id
         WHERE t.document_id = ANY($1) AND d.user_id = $2
         ORDER BY t.kind, t.label",
    )
    .bind(ids)
    .bind(user_id)
    .fetch_all(pool)
    .await
    .context("read tags")?;
    let mut out: HashMap<String, Vec<Tag>> = HashMap::new();
    for row in rows {
        out.entry(row.try_get("document_id")?)
            .or_default()
            .push(Tag {
                kind: row.try_get("kind")?,
                label: row.try_get("label")?,
            });
    }
    Ok(out)
}

async fn query_tag_kinds(pool: &PgPool, user_id: i64) -> Result<Vec<TagKind>> {
    let rows = sqlx::query(
        "SELECT kind, title, instructions, required FROM user_tag_kind
         WHERE user_id = $1
         ORDER BY position, kind",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .context("list kinds")?;
    let mut kinds: Vec<TagKind> = rows
        .into_iter()
        .map(|row| {
            Ok(TagKind {
                kind: row.try_get("kind")?,
                title: row.try_get("title")?,
                instructions: row.try_get("instructions")?,
                required: row.try_get("required")?,
                variants: Vec::new(),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let rows = sqlx::query(
        "SELECT kind, label, description FROM user_tag_variant
         WHERE user_id = $1
         ORDER BY kind, position, label",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .context("list variants")?;
    let mut by_kind: HashMap<String, Vec<TagVariant>> = HashMap::new();
    for row in rows {
        by_kind
            .entry(row.try_get("kind")?)
            .or_default()
            .push(TagVariant {
                label: row.try_get("label")?,
                description: row.try_get("description")?,
            });
    }
    for kind in &mut kinds {
        kind.variants = by_kind.remove(&kind.kind).unwrap_or_default();
    }
    Ok(kinds)
}

async fn write_tag_kinds(pool: &PgPool, user_id: i64, kinds: &[TagKind]) -> Result<()> {
    let mut tx = pool.begin().await.context("begin taxonomy replace")?;
    sqlx::query("DELETE FROM user_tag_variant WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .context("clear variants")?;
    sqlx::query("DELETE FROM user_tag_kind WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .context("clear kinds")?;
    for (position, kind) in kinds.iter().enumerate() {
        sqlx::query(
            "INSERT INTO user_tag_kind
               (user_id, kind, title, instructions, required, position)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(user_id)
        .bind(&kind.kind)
        .bind(&kind.title)
        .bind(&kind.instructions)
        .bind(kind.required)
        .bind(position as i32)
        .execute(&mut *tx)
        .await
        .with_context(|| format!("insert kind {}", kind.kind))?;
        for (variant_position, variant) in kind.variants.iter().enumerate() {
            sqlx::query(
                "INSERT INTO user_tag_variant
                   (user_id, kind, label, description, position)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(user_id)
            .bind(&kind.kind)
            .bind(&variant.label)
            .bind(&variant.description)
            .bind(variant_position as i32)
            .execute(&mut *tx)
            .await
            .with_context(|| format!("insert variant {}", variant.label))?;
        }
    }
    sqlx::query("UPDATE \"user\" SET taxonomy_seeded = true WHERE id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .context("mark taxonomy seeded")?;
    tx.commit().await.context("commit taxonomy replace")?;
    Ok(())
}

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
        tags: Vec::new(),
    })
}

fn doc_body_from_row(row: PgRow) -> Result<DocBody> {
    let chunk_count: i64 = row.try_get("chunk_count")?;
    let embedded_count: i64 = row.try_get("embedded_count")?;
    let tier: String = row.try_get("storage_tier")?;
    let body: String = row.try_get("body")?;
    let body_z: Option<Vec<u8>> = row.try_get("body_z")?;
    Ok(DocBody {
        id: row.try_get("id")?,
        seq: row.try_get("seq")?,
        body: crate::tier::visible_body(&body, body_z.as_deref())?,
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
        tags: Vec::new(),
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
        revoked_at: row.try_get("revoked_at")?,
    })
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
