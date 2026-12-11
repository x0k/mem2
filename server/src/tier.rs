//! Storage tiers: how much of a memory is kept once it is no longer hot.
//!
//! The ladder is monotone. Each step only removes data, so no transition ever
//! has to reconstruct something a previous step discarded:
//!
//! ```text
//! full ──► semantic ──► stub
//!  │          │
//!  │          └─ body gone, vectors kept
//!  └─ body, FTS row, chunk text, vectors
//! ```
//!
//! `semantic` deliberately keeps the chunk rows even though their `text` is
//! empty: `chunk_vec` is keyed by `chunk.id`, and keeping the geometry prevents
//! rowid reuse from attaching an old vector to a new chunk.

use anyhow::{Context as _, Result};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::Read;
use utoipa::ToSchema;

/// How much of one document is stored. The declaration order is the ladder
/// order, so `tier < target` means "moving forward".
#[derive(ToSchema, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageTier {
    /// Everything: body, FTS row, chunk text and vectors.
    Full,
    /// Vectors and the gist; the body and chunk text are gone.
    Semantic,
    /// The document row, hashes and summary only.
    Stub,
}

impl StorageTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Semantic => "semantic",
            Self::Stub => "stub",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "full" => Some(Self::Full),
            "semantic" => Some(Self::Semantic),
            "stub" => Some(Self::Stub),
            _ => None,
        }
    }
}

impl fmt::Display for StorageTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for StorageTier {
    type Err = TierError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw).ok_or_else(|| TierError::Unknown(raw.to_string()))
    }
}

/// A transition the ladder does not allow.
#[derive(Debug, thiserror::Error)]
pub enum TierError {
    #[error("{0:?} is not a storage tier; expected full, semantic or stub")]
    Unknown(String),
    #[error("cannot move a {from} document to {to}: its text is already gone")]
    Irreversible { from: StorageTier, to: StorageTier },
    #[error(
        "only {embedded} of {chunks} chunks are embedded; full coverage is required before \
         dropping the text index"
    )]
    NotEmbedded { embedded: i64, chunks: i64 },
    #[error(
        "this document has no chunks, so semantic search could not find it; leave it at full \
         or forget it with the stub tier"
    )]
    NoChunks,
    #[error("this document has no summary, so a semantic pointer would leave it unfindable")]
    NoSummary,
}

/// The transitions the ladder permits.
///
/// `full` can move forward to any later tier. `semantic -> stub` is the only
/// move out of `semantic`; anything else would need text that no longer exists.
pub fn can_move(from: StorageTier, to: StorageTier) -> bool {
    use StorageTier::*;
    match (from, to) {
        (a, b) if a == b => true,
        (Full, _) | (Semantic, Stub) => true,
        _ => false,
    }
}

/// Reverses the compression used by the retired `archived` tier.
///
/// Only the version-11 migration calls this: it restores rows written by an
/// earlier schema before dropping the `body_z` column.
pub(crate) fn decompress(bytes: &[u8]) -> Result<String> {
    let mut decoder = GzDecoder::new(bytes);
    let mut body = String::new();
    decoder
        .read_to_string(&mut body)
        .context("decompress document body")?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ladder_only_moves_forward() {
        assert!(can_move(StorageTier::Full, StorageTier::Semantic));
        assert!(can_move(StorageTier::Full, StorageTier::Stub));
        assert!(can_move(StorageTier::Semantic, StorageTier::Stub));
        assert!(!can_move(StorageTier::Semantic, StorageTier::Full));
        assert!(!can_move(StorageTier::Stub, StorageTier::Full));
        assert!(!can_move(StorageTier::Stub, StorageTier::Semantic));
    }

    #[test]
    fn every_tier_round_trips_through_its_name() {
        for tier in [StorageTier::Full, StorageTier::Semantic, StorageTier::Stub] {
            assert_eq!(StorageTier::parse(tier.as_str()), Some(tier));
        }
        assert_eq!(StorageTier::parse("archived"), None);
    }
}
