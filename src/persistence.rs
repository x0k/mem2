//! Persistence ports.
//!
//! The rest of the service talks to [`Store`], not to SQLite. That keeps the
//! transaction boundaries in one place and makes a second backend possible without
//! every handler growing a `match` on the database type.
//!
//! The trait is deliberately at the use-case level (`capture`, `delete_document`,
//! `claim_chunks`) rather than one method per table. Capture, delete and queue
//! claims span several tables and have to be atomic; exposing CRUD primitives would
//! force every caller to reconstruct those transactions correctly.
//!
//! Search is split into [`TextIndex`] and [`VectorIndex`], exactly as the two legs
//! are merged in [`crate::search`]. A backend implements both, but the orchestration
//! and RRF fusion stay in one place.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use rusqlite::Connection;

use crate::Shared;
use crate::capture::{CaptureOutcome, Prepared};
use crate::config::Config;
use crate::migrate::with_conn;
use crate::search::{ChunkMatch, DocMeta, SearchRequest, TextRow};
use crate::store::{
    self, ApiKey, Counts, Doc, DocBody, NewApiKey, NewSession, PendingChunk, PendingTag, Session,
    Tag, TagCount, User,
};
use crate::vec;
use crate::vec::Match as VectorMatch;

/// Full-text search over one user's documents.
#[async_trait]
pub trait TextIndex: Send + Sync {
    /// `Ok(None)` means the query is unusable against the text index (for FTS5,
    /// every term is shorter than a trigram) rather than that nothing matched.
    async fn text_search(&self, user_id: i64, req: SearchRequest) -> Result<Option<Vec<TextRow>>>;
}

/// Nearest-neighbour search over one user's chunk vectors.
#[async_trait]
pub trait VectorIndex: Send + Sync {
    async fn vector_search(
        &self,
        user_id: i64,
        query: Vec<i8>,
        k: usize,
        min_distance: Option<f64>,
    ) -> Result<Vec<VectorMatch>>;
}

/// Everything the service needs from a database.
#[async_trait]
pub trait Store: TextIndex + VectorIndex {
    // ---- identity and API keys -------------------------------------------------

    async fn ensure_user(
        &self,
        issuer: String,
        subject: String,
        display_name: String,
    ) -> Result<User>;

    async fn create_api_key(&self, user_id: i64, name: String) -> Result<NewApiKey>;
    async fn api_key_user(&self, secret: String) -> Result<Option<User>>;
    async fn list_api_keys(&self, user_id: i64) -> Result<Vec<ApiKey>>;
    async fn revoke_api_key(&self, user_id: i64, id: String) -> Result<bool>;

    // ---- browser sessions ------------------------------------------------------

    async fn create_session(
        &self,
        user_id: i64,
        idle: Duration,
        max: Duration,
        auth_fingerprint: String,
    ) -> Result<NewSession>;
    async fn session_record(&self, id: String, idle: Duration) -> Result<Option<Session>>;
    async fn rotate_session_csrf(&self, id: String) -> Result<Option<String>>;
    async fn delete_session(&self, id: String) -> Result<bool>;

    // ---- capture and documents -------------------------------------------------

    /// Runs the whole capture workflow in one transaction: idempotency, content
    /// and URL dedupe, insert or refresh, and the idempotency record.
    async fn capture(
        &self,
        cfg: Arc<Config>,
        user_id: i64,
        prepared: Prepared,
    ) -> Result<CaptureOutcome>;

    async fn list_documents(
        &self,
        user_id: i64,
        limit: i64,
        offset: i64,
        domain: Option<String>,
        source_type: Option<String>,
    ) -> Result<Vec<Doc>>;

    async fn get_document(&self, user_id: i64, id: String) -> Result<Option<DocBody>>;
    async fn delete_document(&self, user_id: i64, id: String) -> Result<Option<i64>>;
    async fn requeue_user(&self, user_id: i64) -> Result<usize>;
    async fn counts(&self) -> Result<Counts>;

    // ---- tags ------------------------------------------------------------------

    async fn list_tags(&self, user_id: i64) -> Result<Vec<TagCount>>;
    async fn tags_for(&self, user_id: i64, ids: Vec<String>) -> Result<HashMap<String, Vec<Tag>>>;
    async fn rename_tag(&self, user_id: i64, kind: String, from: String, to: String)
    -> Result<u64>;
    async fn delete_tag(&self, user_id: i64, kind: String, label: String) -> Result<u64>;
    async fn add_document_tag(
        &self,
        user_id: i64,
        document_id: String,
        kind: String,
        label: String,
    ) -> Result<bool>;
    async fn remove_document_tag(
        &self,
        user_id: i64,
        document_id: String,
        kind: String,
        label: String,
    ) -> Result<bool>;

    async fn claim_tags(&self, limit: usize) -> Result<Vec<PendingTag>>;
    async fn finish_tags(
        &self,
        document_id: String,
        body_hash: String,
        tags: Vec<Tag>,
    ) -> Result<bool>;
    async fn fail_tags(
        &self,
        document_id: String,
        body_hash: String,
        attempts: i64,
        error: String,
    ) -> Result<()>;
    async fn reset_running_tags(&self) -> Result<usize>;

    // ---- embedding queue -------------------------------------------------------

    async fn claim_chunks(&self, limit: usize) -> Result<Vec<PendingChunk>>;
    async fn mark_running(&self, chunks: Vec<PendingChunk>) -> Result<usize>;
    async fn finish_chunk(&self, chunk: PendingChunk, vector: Vec<i8>) -> Result<bool>;
    async fn fail_chunk(
        &self,
        chunk: PendingChunk,
        reason: String,
        max_attempts: i64,
        delay: Duration,
    ) -> Result<()>;
    async fn reset_running(&self) -> Result<usize>;

    // ---- search support --------------------------------------------------------

    async fn documents_by_seq(&self, user_id: i64, seqs: Vec<i64>)
    -> Result<HashMap<i64, DocMeta>>;

    async fn chunks_by_id(&self, ids: Vec<i64>) -> Result<HashMap<i64, ChunkMatch>>;

    // ---- maintenance -----------------------------------------------------------

    /// Short backend name, for `/health` and startup logs.
    fn backend(&self) -> &'static str;

    /// Flushes anything a graceful shutdown should flush. SQLite checkpoints its
    /// WAL; Postgres has nothing to do because a committed transaction is already
    /// durable.
    async fn checkpoint(&self) -> Result<()> {
        Ok(())
    }
}

/// The SQLite implementation. It owns the same [`Shared`] connection the rest of
/// the service used before this port existed, and runs every operation through
/// [`with_conn`] so the mutex is never held by an async task.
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
        domain: Option<String>,
        source_type: Option<String>,
    ) -> Result<Vec<Doc>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::list_documents(
                conn,
                user_id,
                limit,
                offset,
                domain.as_deref(),
                source_type.as_deref(),
            )
        })
        .await
    }

    async fn get_document(&self, user_id: i64, id: String) -> Result<Option<DocBody>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::get_document(conn, user_id, &id)).await
    }

    async fn delete_document(&self, user_id: i64, id: String) -> Result<Option<i64>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::delete_document(conn, user_id, &id)).await
    }

    async fn requeue_user(&self, user_id: i64) -> Result<usize> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::requeue_user(conn, user_id)).await
    }

    async fn counts(&self) -> Result<Counts> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::counts(conn)).await
    }

    async fn list_tags(&self, user_id: i64) -> Result<Vec<TagCount>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::list_tags(conn, user_id)).await
    }

    async fn tags_for(&self, user_id: i64, ids: Vec<String>) -> Result<HashMap<String, Vec<Tag>>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::tags_for(conn, user_id, &ids)).await
    }

    async fn rename_tag(
        &self,
        user_id: i64,
        kind: String,
        from: String,
        to: String,
    ) -> Result<u64> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::rename_tag(conn, user_id, &kind, &from, &to)
        })
        .await
    }

    async fn delete_tag(&self, user_id: i64, kind: String, label: String) -> Result<u64> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::delete_tag(conn, user_id, &kind, &label)
        })
        .await
    }

    async fn add_document_tag(
        &self,
        user_id: i64,
        document_id: String,
        kind: String,
        label: String,
    ) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::add_document_tag(conn, user_id, &document_id, &kind, &label)
        })
        .await
    }

    async fn remove_document_tag(
        &self,
        user_id: i64,
        document_id: String,
        kind: String,
        label: String,
    ) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::remove_document_tag(conn, user_id, &document_id, &kind, &label)
        })
        .await
    }

    async fn claim_tags(&self, limit: usize) -> Result<Vec<PendingTag>> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::claim_tags(conn, limit)).await
    }

    async fn finish_tags(
        &self,
        document_id: String,
        body_hash: String,
        tags: Vec<Tag>,
    ) -> Result<bool> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::finish_tags(conn, &document_id, &body_hash, &tags)
        })
        .await
    }

    async fn fail_tags(
        &self,
        document_id: String,
        body_hash: String,
        attempts: i64,
        error: String,
    ) -> Result<()> {
        let db = self.db.clone();
        sqlite(&db, move |conn| {
            store::fail_tags(conn, &document_id, &body_hash, attempts, &error)
        })
        .await
    }

    async fn reset_running_tags(&self) -> Result<usize> {
        let db = self.db.clone();
        sqlite(&db, move |conn| store::reset_running_tags(conn)).await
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
        sqlite(&db, move |conn| crate::migrate::checkpoint(conn)).await
    }
}
