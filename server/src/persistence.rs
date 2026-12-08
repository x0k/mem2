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

use crate::capture::{CaptureOutcome, Prepared};
use crate::config::Config;
use crate::search::{ChunkMatch, DocMeta, Filters, SearchRequest, TextRow};
use crate::store::{
    ApiKey, Counts, Doc, DocBody, NewApiKey, NewSession, PendingChunk, PendingJob, RetentionRule,
    RetentionRuleDraft, Session, Tag, TagCount, User,
};
use crate::taxonomy::TagKind;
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

    /// Lists one user's documents, newest first, narrowed by the same filters
    /// `/search` accepts.
    async fn list_documents(
        &self,
        user_id: i64,
        limit: i64,
        offset: i64,
        filters: Filters,
    ) -> Result<Vec<Doc>>;

    async fn get_document(&self, user_id: i64, id: String) -> Result<Option<DocBody>>;
    /// Moves a document along the storage ladder. `None` means the document does
    /// not exist; an illegal or unready move is a [`crate::tier::TierError`].
    async fn set_tier(
        &self,
        user_id: i64,
        id: String,
        target: crate::tier::StorageTier,
    ) -> Result<Option<crate::tier::StorageTier>>;
    async fn delete_document(&self, user_id: i64, id: String) -> Result<Option<i64>>;
    /// Deletes every document owned by `user_id`, with their chunks, vectors,
    /// tags and idempotency records. Returns the number of documents removed.
    async fn delete_all_documents(&self, user_id: i64) -> Result<u64>;
    async fn requeue_user(&self, user_id: i64) -> Result<usize>;
    async fn counts(&self) -> Result<Counts>;

    // ---- retention -------------------------------------------------------------

    /// Users with at least one enabled retention rule.
    async fn retention_users(&self) -> Result<Vec<i64>>;
    async fn list_retention_rules(&self, user_id: i64) -> Result<Vec<RetentionRule>>;
    /// Replaces the caller's rule list atomically and returns the stored rows.
    async fn replace_retention_rules(
        &self,
        user_id: i64,
        rules: Vec<RetentionRuleDraft>,
    ) -> Result<Vec<RetentionRule>>;

    // ---- tags ------------------------------------------------------------------

    async fn list_tags(&self, user_id: i64) -> Result<Vec<TagCount>>;
    async fn tags_for(&self, user_id: i64, ids: Vec<String>) -> Result<HashMap<String, Vec<Tag>>>;
    /// The caller's tag kinds. `defaults` seeds a taxonomy that was never edited.
    async fn list_tag_kinds(&self, user_id: i64, defaults: Vec<TagKind>) -> Result<Vec<TagKind>>;
    async fn replace_tag_kinds(&self, user_id: i64, kinds: Vec<TagKind>) -> Result<Vec<TagKind>>;
    async fn rename_tag(&self, user_id: i64, kind: String, from: String, to: String)
    -> Result<u64>;
    async fn delete_tag(&self, user_id: i64, kind: String, label: String) -> Result<u64>;

    // ---- document job queue ----------------------------------------------------

    /// Claims up to `limit` due jobs of one kind and snapshots their body hash.
    async fn claim_jobs(&self, kind: String, limit: usize) -> Result<Vec<PendingJob>>;
    /// Finishes a `tag` job and replaces the document's labels in one transaction.
    async fn finish_tags(
        &self,
        document_id: String,
        body_hash: String,
        tags: Vec<Tag>,
    ) -> Result<bool>;
    /// Finishes a `summary` job and stores the preview on the document.
    async fn finish_summary(
        &self,
        document_id: String,
        body_hash: String,
        summary: String,
    ) -> Result<bool>;
    async fn fail_job(
        &self,
        document_id: String,
        kind: String,
        body_hash: String,
        attempts: i64,
        error: String,
    ) -> Result<()>;
    async fn reset_running_jobs(&self) -> Result<usize>;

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
