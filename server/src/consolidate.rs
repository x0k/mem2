//! Consolidation: deciding how much of an encounter to keep.
//!
//! Capture stores everything for a short staging window. When that window
//! expires, this worker makes the decision the capture path deliberately
//! deferred: keep the text, or reduce the row to a pointer plus the gist the
//! summary worker already wrote.
//!
//! The policy is the practical part of a familiar fact about memory: what is
//! kept is what was encountered again. A document that was captured twice keeps
//! its text. Everything else loses the body but keeps the source (URL, title,
//! domain, gist, vectors), which is what the archive is for.
//!
//! Two safety rules matter more than the policy itself:
//!
//! - **Never drop text without a gist.** A pointer with no summary and no body
//!   cannot be found again, which is the one thing the service exists to prevent.
//!   Without a summary the worker defers and retries.
//! - **Never make a document invisible.** `semantic` requires full embedding
//!   coverage; otherwise the worker defers rather than discarding the text index.
//!
//! The moves reuse [`crate::tier`], so consolidation is just another caller of
//! the same monotone ladder; `semantic` is the settled pointer.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use tokio::sync::watch;

use crate::persistence::Store;
use crate::store::Staged;
use crate::tier::StorageTier;
use crate::time;

/// Documents read per tick. Small enough that one slow backend call does not
/// hold the worker for long.
const BATCH: usize = 200;

/// What to do with one expired staging window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Attention was observed: keep the row at its current fidelity.
    Keep,
    /// No attention and everything needed for a pointer exists: settle at this
    /// tier.
    Demote(StorageTier),
    /// Missing a summary or embeddings. Keep the text and look again later.
    Defer,
}

/// The policy, with no I/O so it can be tested directly.
///
/// `seen_count >= 2` is the only retention signal: the same page was captured
/// again. That is enough, because at tens of captures a day a repeat is a real
/// choice, and the server can observe it without client-reported telemetry.
pub fn decide(staged: &Staged) -> Decision {
    // A tier at or beyond `semantic` has already dropped its text; there is
    // nothing left to consolidate, only a stale staging window to close. This
    // also covers a move that happened while the window was open.
    if matches!(
        staged.storage_tier,
        StorageTier::Semantic | StorageTier::Stub
    ) {
        return Decision::Keep;
    }
    if staged.seen_count >= 2 {
        return Decision::Keep;
    }
    // A chunkless document is verbatim: it has no search surface to drop and
    // never gets a summary. There is nothing to demote, so close the window.
    if staged.chunks == 0 {
        return Decision::Keep;
    }
    // A gist is the whole point of a pointer. Without one, keeping the body is
    // the only way the source remains findable later.
    if !staged.has_summary {
        return Decision::Defer;
    }
    // A chunkful document without vectors would become invisible at `semantic`.
    if staged.embedded < staged.chunks {
        return Decision::Defer;
    }
    Decision::Demote(StorageTier::Semantic)
}

/// The background worker. Like the embedding worker, it ticks once at startup
/// and then on an interval, so a window that expired while the process was down
/// is handled immediately.
pub struct Worker {
    store: Arc<dyn Store>,
    interval: Duration,
    retry: Duration,
    shutdown: watch::Receiver<bool>,
}

impl Worker {
    pub fn new(
        store: Arc<dyn Store>,
        interval: Duration,
        retry: Duration,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            store,
            interval,
            retry,
            shutdown,
        }
    }

    pub async fn run(mut self) {
        loop {
            if *self.shutdown.borrow() {
                return;
            }
            match self.tick().await {
                Ok(0) => {}
                Ok(settled) => tracing::info!(documents = settled, "consolidated documents"),
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "consolidation tick failed")
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(self.interval) => {}
                changed = self.shutdown.changed() => {
                    if changed.is_err() || *self.shutdown.borrow() {
                        return;
                    }
                }
            }
        }
    }

    async fn tick(&self) -> Result<usize> {
        let now = time::now_iso();
        let staged = self.store.claim_consolidation(BATCH, now).await?;
        let mut settled = 0;
        for doc in staged {
            match decide(&doc) {
                Decision::Keep => {
                    self.store
                        .schedule_consolidation(doc.id.clone(), None)
                        .await?;
                    settled += 1;
                }
                Decision::Demote(tier) => {
                    match self.store.set_tier(doc.user_id, doc.id.clone(), tier).await {
                        Ok(Some(_)) => {
                            self.store
                                .schedule_consolidation(doc.id.clone(), None)
                                .await?;
                            settled += 1;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            // A concurrent capture or tier move can make the
                            // target unreachable. Defer rather than fight it.
                            tracing::debug!(
                                id = %doc.id,
                                error = format!("{error:#}"),
                                "consolidation move refused; deferring"
                            );
                            self.defer(&doc.id).await?;
                        }
                    }
                }
                Decision::Defer => {
                    // Do not touch the tier while waiting. `semantic` and
                    // `stub` have no text left for the summary worker, which
                    // only claims `full` documents: a row deferred for a missing
                    // summary would then never get one. Leaving the body intact
                    // keeps both the text index and the summary job alive.
                    self.defer(&doc.id).await?;
                }
            }
        }
        Ok(settled)
    }

    async fn defer(&self, id: &str) -> Result<()> {
        let until = time::in_secs(self.retry.as_secs() as i64);
        self.store
            .schedule_consolidation(id.to_string(), Some(until))
            .await
            .context("defer consolidation")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged(seen_count: i64, has_summary: bool, chunks: i64, embedded: i64) -> Staged {
        Staged {
            id: "doc".into(),
            user_id: 1,
            seen_count,
            has_summary,
            chunks,
            embedded,
            storage_tier: StorageTier::Full,
        }
    }

    #[test]
    fn a_single_encounter_with_a_gist_becomes_a_pointer() {
        assert_eq!(
            decide(&staged(1, true, 4, 4)),
            Decision::Demote(StorageTier::Semantic)
        );
    }

    #[test]
    fn a_repeat_capture_keeps_the_text() {
        assert_eq!(decide(&staged(2, true, 4, 4)), Decision::Keep);
    }

    #[test]
    fn no_gist_defers_instead_of_losing_the_source() {
        assert_eq!(decide(&staged(1, false, 4, 4)), Decision::Defer);
    }

    #[test]
    fn incomplete_embeddings_defer() {
        assert_eq!(decide(&staged(1, true, 4, 2)), Decision::Defer);
    }

    #[test]
    fn a_chunkless_document_is_left_alone_even_without_a_gist() {
        // Verbatim documents never get a summary; they also have nothing to drop.
        assert_eq!(decide(&staged(1, false, 0, 0)), Decision::Keep);
    }

    #[test]
    fn a_document_already_below_the_text_tiers_only_needs_settling() {
        let mut doc = staged(1, true, 4, 4);
        doc.storage_tier = StorageTier::Stub;
        assert_eq!(decide(&doc), Decision::Keep);
        doc.storage_tier = StorageTier::Semantic;
        assert_eq!(decide(&doc), Decision::Keep);
    }
}
