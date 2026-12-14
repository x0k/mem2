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
    ApiKey, Category, Counts, Doc, DocBody, NewApiKey, NewSession, PendingChunk, PendingJob,
    Session, Staged, User,
};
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

    /// The stored vectors of one document's embedded chunks, in chunk order.
    /// Empty for a document with no embedded chunks (not yet embedded,
    /// `verbatim`, or reduced to `stub`); a `semantic` document keeps its
    /// vectors, so it still answers. This is what makes related-document
    /// lookup a pure index query: the document's own chunks are the queries,
    /// so no embedding-endpoint call is needed.
    async fn document_vectors(&self, user_id: i64, document_seq: i64) -> Result<Vec<Vec<i8>>>;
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

    /// Counts one user's documents narrowed by the same filters
    /// [`Store::list_documents`] accepts, before limit/offset — the
    /// `total` a paged listing reports alongside its pages.
    async fn count_documents(&self, user_id: i64, filters: Filters) -> Result<u64>;

    async fn get_document(&self, user_id: i64, id: String) -> Result<Option<DocBody>>;
    /// Moves a document along the storage ladder. `None` means the document does
    /// not exist; an illegal or unready move is a [`crate::tier::TierError`].
    async fn set_tier(
        &self,
        user_id: i64,
        id: String,
        target: crate::tier::StorageTier,
        expected_seq: Option<i64>,
    ) -> Result<Option<crate::tier::StorageTier>>;
    /// Deletes one document with its chunks, vectors and FTS row. When
    /// `expected_seq` is given, the delete only lands if the row is still
    /// at that `seq` — the consolidation worker passes the seq it claimed,
    /// so a re-capture between the claim and the delete is never removed
    /// on a stale decision (the same guard `set_tier` applies). `None`
    /// deletes unconditionally, for an explicit user delete. Returns the
    /// removed row's `seq`, or `None` when the row was absent or superseded.
    async fn delete_document(
        &self,
        user_id: i64,
        id: String,
        expected_seq: Option<i64>,
    ) -> Result<Option<i64>>;
    /// Deletes every document owned by `user_id`, with their chunks, vectors
    /// and idempotency records. Returns the number of documents removed.
    async fn delete_all_documents(&self, user_id: i64) -> Result<u64>;
    /// Makes every deferred review of `user_id` due now: rows whose
    /// `consolidate_after` is still in the future are set to `now`. Settled
    /// rows (`consolidate_after` is null) and already-due rows are untouched.
    /// Returns the number of rows reset.
    async fn reset_deferred_reviews(&self, user_id: i64, now: String) -> Result<u64>;
    async fn requeue_user(&self, user_id: i64) -> Result<usize>;
    async fn counts(&self) -> Result<Counts>;

    // ---- encounters ------------------------------------------------------------

    /// Documents that are due for review, with their encounter evidence.
    async fn claim_consolidation(&self, limit: usize, now: String) -> Result<Vec<Staged>>;
    /// Sets the review deadline: `None` settles, `Some(until)` postpones.
    /// Compare-and-swap on the claimed snapshot (`expected_after` +
    /// `expected_seq`): returns whether the row still matched, so a stale
    /// decision cannot overwrite a re-capture's fresh deadline.
    async fn schedule_consolidation(
        &self,
        document_id: String,
        until: Option<String>,
        expected_after: Option<String>,
        expected_seq: i64,
    ) -> Result<bool>;
    /// The user's stored consolidation graph. Rows are seeded at user
    /// creation, so `None` only means the row is somehow missing.
    async fn consolidation_pipeline(&self, user_id: i64) -> Result<Option<String>>;
    async fn save_consolidation_pipeline(&self, user_id: i64, pipeline: String) -> Result<()>;

    // ---- document job queue ----------------------------------------------------

    /// Claims up to `limit` due jobs of one kind and snapshots their body hash.
    async fn claim_jobs(&self, kind: String, limit: usize) -> Result<Vec<PendingJob>>;
    /// Finishes a `summary` job and stores the preview on the document.
    async fn finish_summary(
        &self,
        document_id: String,
        body_hash: String,
        summary: String,
    ) -> Result<bool>;
    /// Finishes a `categorize` job and replaces the document's category labels.
    async fn finish_categories(
        &self,
        document_id: String,
        body_hash: String,
        categories: Vec<Category>,
    ) -> Result<bool>;
    /// Category labels in use by this user, with document counts.
    async fn category_counts(&self, user_id: i64) -> Result<Vec<crate::store::CategoryCount>>;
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
