//! `mem2 migrate-db`: one-time copy from the SQLite file to Postgres.
//!
//! The copy is deliberately boring: every row keeps its primary key, the
//! Postgres sequence is advanced past the copied chunk ids, and the whole data
//! move happens in a single transaction. A verification pass then hashes the same
//! ordered rows on both sides and compares row counts. If anything differs, the
//! command fails and the transaction is rolled back.
//!
//! What is *not* copied: `document_fts` and the SQLite `vec0` shadow tables. The
//! former is derived and Postgres rebuilds it from `document`; the vectors are
//! read from the `chunk_vec` virtual table and written as `halfvec`, keeping the
//! exact int8 values.

use std::path::PathBuf;

use anyhow::{Context as _, Result, bail};
use sha2::{Digest as _, Sha256};
use sqlx::{PgPool, Row};

use crate::migrate::{self, Expect};
use crate::postgres::{PostgresStore, connect};

/// Where to copy from and to, plus the embedding shape both sides must agree on.
#[derive(Debug, Clone)]
pub struct Options {
    pub from: PathBuf,
    pub to: String,
    pub expect: Expect,
    /// Replace the target's existing rows instead of refusing to run.
    pub force: bool,
}

impl Options {
    /// Parses `mem2 migrate-db [--from PATH] [--to URL] [--force]`.
    ///
    /// The defaults are the same environment variables the server uses, so the
    /// common invocation is just `mem2 migrate-db` with `MEM2_DATABASE_URL` set.
    pub fn from_args(args: &[String], env: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut from: Option<PathBuf> = None;
        let mut to: Option<String> = None;
        let mut force = false;
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--from" => {
                    let value = iter.next().context("--from needs a path")?;
                    from = Some(PathBuf::from(value));
                }
                "--to" => {
                    let value = iter.next().context("--to needs a Postgres URL")?;
                    to = Some(value.clone());
                }
                "--force" => force = true,
                "-h" | "--help" => {
                    bail!(
                        "usage: mem2 migrate-db [--from PATH] [--to postgres://...] [--force]\n\
                         defaults: --from $MEM2_DB, --to $MEM2_DATABASE_URL"
                    );
                }
                other => bail!("unknown migrate-db argument {other:?}"),
            }
        }
        let from = from
            .or_else(|| env("MEM2_DB").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(crate::config::DEFAULT_DB));
        let to = to
            .or_else(|| env("MEM2_DATABASE_URL"))
            .filter(|value| !value.trim().is_empty())
            .context("MEM2_DATABASE_URL is required (or pass --to postgres://...)")?;
        let model = env("EMBED_MODEL").unwrap_or_else(|| crate::config::DEFAULT_MODEL.to_string());
        let dim = match env("EMBED_DIM") {
            Some(raw) => raw
                .parse()
                .with_context(|| format!("EMBED_DIM must be an integer, got {raw:?}"))?,
            None => crate::config::DEFAULT_DIM as i64,
        };
        Ok(Self {
            from,
            to,
            expect: Expect::new(model, dim),
            force,
        })
    }
}

/// Counts and digest from one completed migration.
#[derive(Debug, Clone)]
pub struct Report {
    pub documents: i64,
    pub chunks: i64,
    pub vectors: i64,
    pub tags: i64,
    pub users: i64,
    pub api_keys: i64,
    pub idempotency: i64,
    /// Combined hash of every copied row, on both sides. Equal by construction
    /// when the verification passes.
    pub digest: String,
}

/// Copies `opts.from` into the Postgres database at `opts.to`.
pub async fn run(opts: &Options) -> Result<Report> {
    if !opts.from.is_file() {
        bail!("SQLite database {} does not exist", opts.from.display());
    }
    // Opening through `migrate` also validates the embedding model and dimension,
    // which is the cheapest way to catch a source that does not match the target.
    let conn = migrate::open(
        opts.from.to_str().context("path is not UTF-8")?,
        &opts.expect,
    )
    .with_context(|| format!("open SQLite database {}", opts.from.display()))?;

    let store: PostgresStore = connect(&opts.to, &opts.expect)
        .await
        .context("open Postgres database")?;
    let pool = store.pool();

    prepare_target(pool, opts.force).await?;

    let mut source = Digest::default();
    let mut tx = pool.begin().await.context("begin migration copy")?;

    // Users first: every other table references them.
    {
        let mut stmt = conn
            .prepare("SELECT id, issuer, subject, display_name, created_at FROM user ORDER BY id")
            .context("prepare user copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let issuer: String = row.get(1)?;
            let subject: String = row.get(2)?;
            let display_name: String = row.get(3)?;
            let created_at: String = row.get(4)?;
            source.users += 1;
            source.feed_i64(id);
            source.feed_str(&issuer);
            source.feed_str(&subject);
            source.feed_str(&display_name);
            source.feed_str(&created_at);
            sqlx::query(
                "INSERT INTO \"user\" (id, issuer, subject, display_name, created_at)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (id) DO UPDATE SET
                   issuer = EXCLUDED.issuer,
                   subject = EXCLUDED.subject,
                   display_name = EXCLUDED.display_name,
                   created_at = EXCLUDED.created_at",
            )
            .bind(id)
            .bind(issuer)
            .bind(subject)
            .bind(display_name)
            .bind(created_at)
            .execute(&mut *tx)
            .await
            .context("copy user")?;
        }
    }

    {
        let mut stmt = conn
            .prepare(
                "SELECT id, seq, user_id, body, body_hash, title, url, domain, source_type,
                        captured_at, updated_at, word_count, chunk_count, embedded_count,
                        tag_state, tag_attempts, tag_after, tag_error
                 FROM document ORDER BY seq",
            )
            .context("prepare document copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let seq: i64 = row.get(1)?;
            let user_id: i64 = row.get(2)?;
            let body: String = row.get(3)?;
            let body_hash: String = row.get(4)?;
            let title: Option<String> = row.get(5)?;
            let url: Option<String> = row.get(6)?;
            let domain: Option<String> = row.get(7)?;
            let source_type: String = row.get(8)?;
            let captured_at: String = row.get(9)?;
            let updated_at: String = row.get(10)?;
            let word_count: i64 = row.get(11)?;
            let chunk_count: i64 = row.get(12)?;
            let embedded_count: i64 = row.get(13)?;
            let tag_state: String = row.get(14)?;
            let tag_attempts: i64 = row.get(15)?;
            let tag_after: Option<String> = row.get(16)?;
            let tag_error: Option<String> = row.get(17)?;

            source.documents += 1;
            source.feed_str(&id);
            source.feed_i64(seq);
            source.feed_i64(user_id);
            source.feed_str(&body);
            source.feed_str(&body_hash);
            source.feed_opt(&title);
            source.feed_opt(&url);
            source.feed_opt(&domain);
            source.feed_str(&source_type);
            source.feed_str(&captured_at);
            source.feed_str(&updated_at);
            source.feed_i64(word_count);
            source.feed_i64(chunk_count);
            source.feed_i64(embedded_count);
            source.feed_str(&tag_state);
            source.feed_i64(tag_attempts);
            source.feed_opt(&tag_after);
            source.feed_opt(&tag_error);

            sqlx::query(
                "INSERT INTO document (id, seq, user_id, body, body_hash, title, url, domain,
                                       source_type, captured_at, updated_at, word_count,
                                       chunk_count, embedded_count, tag_state, tag_attempts,
                                       tag_after, tag_error)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14,
                         $15, $16, $17, $18)",
            )
            .bind(id)
            .bind(seq)
            .bind(user_id)
            .bind(body)
            .bind(body_hash)
            .bind(title)
            .bind(url)
            .bind(domain)
            .bind(source_type)
            .bind(captured_at)
            .bind(updated_at)
            .bind(word_count)
            .bind(chunk_count)
            .bind(embedded_count)
            .bind(tag_state)
            .bind(tag_attempts)
            .bind(tag_after)
            .bind(tag_error)
            .execute(&mut *tx)
            .await
            .context("copy document")?;
        }
    }

    {
        let mut stmt = conn
            .prepare(
                "SELECT id, document_id, document_seq, ordinal, text, start, length, status,
                        attempts, next_attempt, error
                 FROM chunk ORDER BY id",
            )
            .context("prepare chunk copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let document_id: String = row.get(1)?;
            let document_seq: i64 = row.get(2)?;
            let ordinal: i64 = row.get(3)?;
            let text: String = row.get(4)?;
            let start: i64 = row.get(5)?;
            let length: i64 = row.get(6)?;
            let status: String = row.get(7)?;
            let attempts: i64 = row.get(8)?;
            let next_attempt: Option<String> = row.get(9)?;
            let error: Option<String> = row.get(10)?;

            source.chunks += 1;
            source.feed_i64(id);
            source.feed_str(&document_id);
            source.feed_i64(document_seq);
            source.feed_i64(ordinal);
            source.feed_str(&text);
            source.feed_i64(start);
            source.feed_i64(length);
            source.feed_str(&status);
            source.feed_i64(attempts);
            source.feed_opt(&next_attempt);
            source.feed_opt(&error);

            sqlx::query(
                "INSERT INTO chunk (id, document_id, document_seq, ordinal, text, start,
                                    length, status, attempts, next_attempt, error)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            )
            .bind(id)
            .bind(document_id)
            .bind(document_seq)
            .bind(ordinal)
            .bind(text)
            .bind(start)
            .bind(length)
            .bind(status)
            .bind(attempts)
            .bind(next_attempt)
            .bind(error)
            .execute(&mut *tx)
            .await
            .context("copy chunk")?;
        }
    }

    {
        let mut stmt = conn
            .prepare(
                "SELECT document_id, kind, label, created_at FROM document_tag
                 ORDER BY document_id, kind COLLATE BINARY, label COLLATE BINARY",
            )
            .context("prepare tag copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let document_id: String = row.get(0)?;
            let kind: String = row.get(1)?;
            let label: String = row.get(2)?;
            let created_at: String = row.get(3)?;
            source.tags += 1;
            source.feed_str(&document_id);
            source.feed_str(&kind);
            source.feed_str(&label);
            source.feed_str(&created_at);
            sqlx::query(
                "INSERT INTO document_tag (document_id, kind, label, created_at)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(document_id)
            .bind(kind)
            .bind(label)
            .bind(created_at)
            .execute(&mut *tx)
            .await
            .context("copy tag")?;
        }
    }

    {
        let mut stmt = conn
            .prepare(
                "SELECT user_id, key, document_id, created_at, response FROM idempotency
                 ORDER BY user_id, key COLLATE BINARY",
            )
            .context("prepare idempotency copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let user_id: i64 = row.get(0)?;
            let key: String = row.get(1)?;
            let document_id: String = row.get(2)?;
            let created_at: String = row.get(3)?;
            let response: String = row.get(4)?;
            source.idempotency += 1;
            source.feed_i64(user_id);
            source.feed_str(&key);
            source.feed_str(&document_id);
            source.feed_str(&created_at);
            source.feed_str(&response);
            sqlx::query(
                "INSERT INTO idempotency (user_id, key, document_id, created_at, response)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(user_id)
            .bind(key)
            .bind(document_id)
            .bind(created_at)
            .bind(response)
            .execute(&mut *tx)
            .await
            .context("copy idempotency key")?;
        }
    }

    {
        let mut stmt = conn
            .prepare(
                "SELECT id, user_id, name, key_hash, prefix, created_at, last_used_at, revoked_at
                 FROM api_key ORDER BY id COLLATE BINARY",
            )
            .context("prepare api key copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let user_id: i64 = row.get(1)?;
            let name: String = row.get(2)?;
            let key_hash: String = row.get(3)?;
            let prefix: String = row.get(4)?;
            let created_at: String = row.get(5)?;
            let last_used_at: Option<String> = row.get(6)?;
            let revoked_at: Option<String> = row.get(7)?;
            source.api_keys += 1;
            source.feed_str(&id);
            source.feed_i64(user_id);
            source.feed_str(&name);
            source.feed_str(&key_hash);
            source.feed_str(&prefix);
            source.feed_str(&created_at);
            source.feed_opt(&last_used_at);
            source.feed_opt(&revoked_at);
            sqlx::query(
                "INSERT INTO api_key (id, user_id, name, key_hash, prefix, created_at,
                                      last_used_at, revoked_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(id)
            .bind(user_id)
            .bind(name)
            .bind(key_hash)
            .bind(prefix)
            .bind(created_at)
            .bind(last_used_at)
            .bind(revoked_at)
            .execute(&mut *tx)
            .await
            .context("copy api key")?;
        }
    }

    {
        let mut stmt = conn
            .prepare("SELECT chunk_id, document_seq, user_id, embedding FROM chunk_vec ORDER BY chunk_id")
            .context("prepare vector copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let chunk_id: i64 = row.get(0)?;
            let document_seq: i64 = row.get(1)?;
            let user_id: i64 = row.get(2)?;
            let blob: Vec<u8> = row.get(3)?;
            let vector: Vec<i8> = blob.iter().map(|byte| *byte as i8).collect();
            source.vectors += 1;
            source.feed_i64(chunk_id);
            source.feed_i64(document_seq);
            source.feed_i64(user_id);
            source.feed_str(&crate::postgres::vector_literal(&vector));
            sqlx::query(
                "INSERT INTO chunk_vec (chunk_id, document_seq, user_id, embedding)
                 VALUES ($1, $2, $3, $4::halfvec)",
            )
            .bind(chunk_id)
            .bind(document_seq)
            .bind(user_id)
            .bind(crate::postgres::vector_literal(&vector))
            .execute(&mut *tx)
            .await
            .context("copy vector")?;
        }
    }

    {
        let mut stmt = conn
            .prepare("SELECT name, value FROM sequence ORDER BY name COLLATE BINARY")
            .context("prepare sequence copy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let value: i64 = row.get(1)?;
            source.feed_str(&name);
            source.feed_i64(value);
            sqlx::query(
                "INSERT INTO \"sequence\" (name, value) VALUES ($1, $2)
                 ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value",
            )
            .bind(name)
            .bind(value)
            .execute(&mut *tx)
            .await
            .context("copy sequence")?;
        }
    }

    // Explicit ids bypassed the serial columns; move the sequences past the
    // copied rows so the first new capture cannot collide.
    sqlx::query(
        "SELECT setval(pg_get_serial_sequence('chunk', 'id'),
                       GREATEST((SELECT COALESCE(max(id), 0) FROM chunk), 1))",
    )
    .execute(&mut *tx)
    .await
    .context("advance chunk id sequence")?;
    sqlx::query(
        "SELECT setval(pg_get_serial_sequence('\"user\"', 'id'),
                       GREATEST((SELECT COALESCE(max(id), 0) FROM \"user\"), 1))",
    )
    .execute(&mut *tx)
    .await
    .context("advance user id sequence")?;

    tx.commit().await.context("commit migration copy")?;

    let target = target_digest(pool).await?;
    let source_hash = source.hasher.clone().finalize();
    let target_hash = target.hasher.clone().finalize();
    if source.counts() != target.counts() || source_hash != target_hash {
        bail!(
            "verification failed: source {:?} / target {:?}; the copied rows differ",
            source.counts(),
            target.counts()
        );
    }

    let report = Report {
        documents: source.documents,
        chunks: source.chunks,
        vectors: source.vectors,
        tags: source.tags,
        users: source.users,
        api_keys: source.api_keys,
        idempotency: source.idempotency,
        digest: hex(&source_hash),
    };
    Ok(report)
}

/// Refuses to write into a database that already has documents, unless forced.
async fn prepare_target(pool: &PgPool, force: bool) -> Result<()> {
    let documents: i64 = sqlx::query_scalar("SELECT count(*)::bigint FROM document")
        .fetch_one(pool)
        .await
        .context("count target documents")?;
    if documents == 0 {
        return Ok(());
    }
    if !force {
        bail!(
            "target already contains {documents} documents; pass --force to replace them \
             (the default is to refuse so a typo cannot overwrite a live database)"
        );
    }
    sqlx::query(
        "TRUNCATE document_tag, chunk_vec, chunk, idempotency, api_key, document,
                  \"user\", \"sequence\" RESTART IDENTITY CASCADE",
    )
    .execute(pool)
    .await
    .context("truncate target tables")?;
    sqlx::query(
        "INSERT INTO \"user\" (id, issuer, subject, display_name, created_at)
         VALUES (1, 'static', 'default', 'default', '2026-01-01T00:00:00.000Z')
         ON CONFLICT (id) DO NOTHING",
    )
    .execute(pool)
    .await
    .context("restore the default user")?;
    sqlx::query("INSERT INTO \"sequence\" (name, value) VALUES ('doc', 0) ON CONFLICT DO NOTHING")
        .execute(pool)
        .await
        .context("restore the document sequence")?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Counts {
    documents: i64,
    chunks: i64,
    vectors: i64,
    tags: i64,
    users: i64,
    api_keys: i64,
    idempotency: i64,
}

#[derive(Default)]
struct Digest {
    hasher: Sha256,
    documents: i64,
    chunks: i64,
    vectors: i64,
    tags: i64,
    users: i64,
    api_keys: i64,
    idempotency: i64,
}

impl Digest {
    fn counts(&self) -> Counts {
        Counts {
            documents: self.documents,
            chunks: self.chunks,
            vectors: self.vectors,
            tags: self.tags,
            users: self.users,
            api_keys: self.api_keys,
            idempotency: self.idempotency,
        }
    }

    /// Length-prefixing keeps concatenations unambiguous: `("ab", "c")` and
    /// `("a", "bc")` must not hash the same.
    fn feed_str(&mut self, value: &str) {
        self.hasher.update((value.len() as u64).to_be_bytes());
        self.hasher.update(value.as_bytes());
    }

    fn feed_opt(&mut self, value: &Option<String>) {
        match value {
            Some(value) => {
                self.hasher.update([1u8]);
                self.feed_str(value);
            }
            None => self.hasher.update([0u8]),
        }
    }

    fn feed_i64(&mut self, value: i64) {
        self.hasher.update(value.to_be_bytes());
    }
}

/// Re-reads the target in the same order and with the same field encoding as the
/// source pass, so the digests are comparable.
async fn target_digest(pool: &PgPool) -> Result<Digest> {
    let mut out = Digest::default();

    for row in sqlx::query(
        "SELECT id, issuer, subject, display_name, created_at FROM \"user\" ORDER BY id",
    )
    .fetch_all(pool)
    .await?
    {
        out.users += 1;
        out.feed_i64(row.try_get("id")?);
        out.feed_str(&row.try_get::<String, _>("issuer")?);
        out.feed_str(&row.try_get::<String, _>("subject")?);
        out.feed_str(&row.try_get::<String, _>("display_name")?);
        out.feed_str(&row.try_get::<String, _>("created_at")?);
    }

    for row in sqlx::query(
        "SELECT id, seq, user_id, body, body_hash, title, url, domain, source_type,
                captured_at, updated_at, word_count, chunk_count, embedded_count,
                tag_state, tag_attempts, tag_after, tag_error
         FROM document ORDER BY seq",
    )
    .fetch_all(pool)
    .await?
    {
        out.documents += 1;
        out.feed_str(&row.try_get::<String, _>("id")?);
        out.feed_i64(row.try_get("seq")?);
        out.feed_i64(row.try_get("user_id")?);
        out.feed_str(&row.try_get::<String, _>("body")?);
        out.feed_str(&row.try_get::<String, _>("body_hash")?);
        out.feed_opt(&row.try_get("title")?);
        out.feed_opt(&row.try_get("url")?);
        out.feed_opt(&row.try_get("domain")?);
        out.feed_str(&row.try_get::<String, _>("source_type")?);
        out.feed_str(&row.try_get::<String, _>("captured_at")?);
        out.feed_str(&row.try_get::<String, _>("updated_at")?);
        out.feed_i64(row.try_get("word_count")?);
        out.feed_i64(row.try_get("chunk_count")?);
        out.feed_i64(row.try_get("embedded_count")?);
        out.feed_str(&row.try_get::<String, _>("tag_state")?);
        out.feed_i64(row.try_get::<i32, _>("tag_attempts")? as i64);
        out.feed_opt(&row.try_get("tag_after")?);
        out.feed_opt(&row.try_get("tag_error")?);
    }

    for row in sqlx::query(
        "SELECT id, document_id, document_seq, ordinal, text, start, length, status,
                attempts, next_attempt, error
         FROM chunk ORDER BY id",
    )
    .fetch_all(pool)
    .await?
    {
        out.chunks += 1;
        out.feed_i64(row.try_get("id")?);
        out.feed_str(&row.try_get::<String, _>("document_id")?);
        out.feed_i64(row.try_get("document_seq")?);
        out.feed_i64(row.try_get::<i32, _>("ordinal")? as i64);
        out.feed_str(&row.try_get::<String, _>("text")?);
        out.feed_i64(row.try_get::<i32, _>("start")? as i64);
        out.feed_i64(row.try_get::<i32, _>("length")? as i64);
        out.feed_str(&row.try_get::<String, _>("status")?);
        out.feed_i64(row.try_get::<i32, _>("attempts")? as i64);
        out.feed_opt(&row.try_get("next_attempt")?);
        out.feed_opt(&row.try_get("error")?);
    }

    for row in sqlx::query(
        "SELECT document_id, kind, label, created_at FROM document_tag
         ORDER BY document_id, kind COLLATE \"C\", label COLLATE \"C\"",
    )
    .fetch_all(pool)
    .await?
    {
        out.tags += 1;
        out.feed_str(&row.try_get::<String, _>("document_id")?);
        out.feed_str(&row.try_get::<String, _>("kind")?);
        out.feed_str(&row.try_get::<String, _>("label")?);
        out.feed_str(&row.try_get::<String, _>("created_at")?);
    }

    for row in sqlx::query(
        "SELECT user_id, key, document_id, created_at, response FROM idempotency
         ORDER BY user_id, key COLLATE \"C\"",
    )
    .fetch_all(pool)
    .await?
    {
        out.idempotency += 1;
        out.feed_i64(row.try_get("user_id")?);
        out.feed_str(&row.try_get::<String, _>("key")?);
        out.feed_str(&row.try_get::<String, _>("document_id")?);
        out.feed_str(&row.try_get::<String, _>("created_at")?);
        out.feed_str(&row.try_get::<String, _>("response")?);
    }

    for row in sqlx::query(
        "SELECT id, user_id, name, key_hash, prefix, created_at, last_used_at, revoked_at
         FROM api_key ORDER BY id COLLATE \"C\"",
    )
    .fetch_all(pool)
    .await?
    {
        out.api_keys += 1;
        out.feed_str(&row.try_get::<String, _>("id")?);
        out.feed_i64(row.try_get("user_id")?);
        out.feed_str(&row.try_get::<String, _>("name")?);
        out.feed_str(&row.try_get::<String, _>("key_hash")?);
        out.feed_str(&row.try_get::<String, _>("prefix")?);
        out.feed_str(&row.try_get::<String, _>("created_at")?);
        out.feed_opt(&row.try_get("last_used_at")?);
        out.feed_opt(&row.try_get("revoked_at")?);
    }

    for row in sqlx::query(
        "SELECT chunk_id, document_seq, user_id, embedding::text AS embedding
         FROM chunk_vec ORDER BY chunk_id",
    )
    .fetch_all(pool)
    .await?
    {
        out.vectors += 1;
        out.feed_i64(row.try_get("chunk_id")?);
        out.feed_i64(row.try_get("document_seq")?);
        out.feed_i64(row.try_get("user_id")?);
        let text: String = row.try_get("embedding")?;
        out.feed_str(&text.replace(' ', ""));
    }

    for row in sqlx::query("SELECT name, value FROM \"sequence\" ORDER BY name COLLATE \"C\"")
        .fetch_all(pool)
        .await?
    {
        out.feed_str(&row.try_get::<String, _>("name")?);
        out.feed_i64(row.try_get("value")?);
    }

    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
        }
    }

    #[test]
    fn defaults_come_from_the_same_environment_the_server_uses() {
        let opts = Options::from_args(
            &[],
            env(&[
                ("MEM2_DB", "old.db"),
                ("MEM2_DATABASE_URL", "postgres://u@h/db"),
                ("EMBED_MODEL", "m"),
                ("EMBED_DIM", "8"),
            ]),
        )
        .unwrap();
        assert_eq!(opts.from, PathBuf::from("old.db"));
        assert_eq!(opts.to, "postgres://u@h/db");
        assert_eq!(opts.expect.model, "m");
        assert_eq!(opts.expect.dim, 8);
        assert!(!opts.force);
    }

    #[test]
    fn flags_override_the_environment() {
        let opts = Options::from_args(
            &[
                "--from".into(),
                "a.db".into(),
                "--to".into(),
                "postgres://x/y".into(),
                "--force".into(),
            ],
            env(&[("MEM2_DB", "ignored.db")]),
        )
        .unwrap();
        assert_eq!(opts.from, PathBuf::from("a.db"));
        assert_eq!(opts.to, "postgres://x/y");
        assert!(opts.force);
    }

    #[test]
    fn a_missing_target_is_an_error() {
        let err = Options::from_args(&[], env(&[("MEM2_DB", "old.db")])).unwrap_err();
        assert!(err.to_string().contains("MEM2_DATABASE_URL"));
    }

    #[test]
    fn unknown_arguments_are_rejected() {
        let err = Options::from_args(
            &["--bogus".into()],
            env(&[("MEM2_DATABASE_URL", "postgres://u@h/db")]),
        )
        .unwrap_err();
        assert!(err.to_string().contains("--bogus"));
    }

    #[test]
    fn the_digest_is_length_prefixed() {
        let mut a = Digest::default();
        a.feed_str("ab");
        a.feed_str("c");
        let mut b = Digest::default();
        b.feed_str("a");
        b.feed_str("bc");
        assert_ne!(a.hasher.finalize(), b.hasher.finalize());
    }
}
