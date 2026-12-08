//! Storage tiers: how much of a memory is kept once it is no longer hot.
//!
//! The ladder is monotone. Each step only removes data, so no transition ever
//! has to reconstruct something that a previous step discarded:
//!
//! ```text
//! full  ──► archived ──► semantic ──► stub
//!  │          │            │
//!  │          │            └─ body gone, vectors kept
//!  │          └─ body gzipped, FTS row gone, vectors kept
//!  └─ body, FTS row, chunk text, vectors
//! ```
//!
//! `archived` is the only reversible step above `full`: the body is still there
//! (compressed) and chunk boundaries are kept, so a promotion refills the chunk
//! text with `substr(body, start + 1, length)` and reinserts the FTS row without
//! calling the embedding API. `semantic` and `stub` delete the body and cannot be
//! undone; only a fresh capture brings the text back.
//!
//! `semantic` deliberately keeps the chunk rows even though their `text` is
//! empty: `chunk_vec` is keyed by `chunk.id`, and keeping the geometry prevents
//! rowid reuse from attaching an old vector to a new chunk.

use anyhow::{Context as _, Result};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{Read, Write};

/// How much of one document is stored. The declaration order is the ladder
/// order, so `tier < target` means "moving forward".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageTier {
    /// Everything: body, FTS row, chunk text and vectors.
    Full,
    /// Compressed body and vectors; no FTS row, no chunk text.
    Archived,
    /// Vectors only; the body and chunk text are gone.
    Semantic,
    /// The document row, hashes and tags only.
    Stub,
}

impl StorageTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Archived => "archived",
            Self::Semantic => "semantic",
            Self::Stub => "stub",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "full" => Some(Self::Full),
            "archived" => Some(Self::Archived),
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
    #[error("{0:?} is not a storage tier; expected full, archived, semantic or stub")]
    Unknown(String),
    #[error("cannot move a {from} document to {to}: its text is already gone")]
    Irreversible { from: StorageTier, to: StorageTier },
    #[error(
        "only {embedded} of {chunks} chunks are embedded; full coverage is required before \
         dropping the text index"
    )]
    NotEmbedded { embedded: i64, chunks: i64 },
    #[error(
        "this document has no chunks, so semantic search could not find it; archive it or \
         forget it with the stub tier instead"
    )]
    NoChunks,
}

/// The transitions the ladder permits.
///
/// `full` and `archived` can move forward to any later tier. `archived` can also
/// move back to `full`, because its body is still there. `semantic -> stub` is
/// the only move out of `semantic`; everything else would need text that no
/// longer exists.
pub fn can_move(from: StorageTier, to: StorageTier) -> bool {
    use StorageTier::*;
    match (from, to) {
        (a, b) if a == b => true,
        (Full, _) | (Archived, Full | Semantic | Stub) | (Semantic, Stub) => true,
        _ => false,
    }
}

/// Gzip-compresses a body for the `archived` tier.
pub fn compress(body: &str) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(body.as_bytes())
        .context("compress document body")?;
    encoder.finish().context("finish compressed body")
}

/// Reverses [`compress`].
pub fn decompress(bytes: &[u8]) -> Result<String> {
    let mut decoder = GzDecoder::new(bytes);
    let mut body = String::new();
    decoder
        .read_to_string(&mut body)
        .context("decompress document body")?;
    Ok(body)
}

/// The body a reader should see for a stored row.
///
/// A plain body means `full`; a compressed one means `archived`; neither means
/// the text was discarded by `semantic` or `stub`.
pub fn visible_body(body: &str, body_z: Option<&[u8]>) -> Result<Option<String>> {
    if !body.is_empty() {
        return Ok(Some(body.to_string()));
    }
    match body_z {
        Some(bytes) => Ok(Some(decompress(bytes)?)),
        None => Ok(None),
    }
}

/// Rebuilds one chunk's text from the document body.
///
/// `chunk.start`/`chunk.length` are character offsets into the stored body. An
/// `archived` document keeps the offsets but not the text, so search can still
/// produce a snippet after decompressing the body once per document.
pub fn slice_chars(body: &str, start: i64, length: i64) -> String {
    let start = usize::try_from(start).unwrap_or(0);
    let length = usize::try_from(length).unwrap_or(0);
    body.chars().skip(start).take(length).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ladder_is_monotone_and_only_archived_reverses() {
        assert!(can_move(StorageTier::Full, StorageTier::Archived));
        assert!(can_move(StorageTier::Full, StorageTier::Stub));
        assert!(can_move(StorageTier::Archived, StorageTier::Full));
        assert!(can_move(StorageTier::Archived, StorageTier::Semantic));
        assert!(can_move(StorageTier::Semantic, StorageTier::Stub));
        assert!(!can_move(StorageTier::Semantic, StorageTier::Full));
        assert!(!can_move(StorageTier::Semantic, StorageTier::Archived));
        assert!(!can_move(StorageTier::Stub, StorageTier::Full));
        assert!(!can_move(StorageTier::Stub, StorageTier::Semantic));
    }

    #[test]
    fn a_body_survives_a_compression_round_trip() {
        let body = "a memory with\n\nparagraph breaks and ünïcode".repeat(20);
        let compressed = compress(&body).unwrap();
        assert!(compressed.len() < body.len());
        assert_eq!(decompress(&compressed).unwrap(), body);
    }

    #[test]
    fn chunk_offsets_are_characters_not_bytes() {
        let body = "αβγ hello wörld";
        assert_eq!(slice_chars(body, 4, 5), "hello");
        assert_eq!(slice_chars(body, 0, 3), "αβγ");
        // A stale or corrupt offset degrades to an empty excerpt instead of
        // panicking inside a search.
        assert_eq!(slice_chars(body, 10_000, 5), "");
        assert_eq!(slice_chars(body, -1, 2), "αβ");
    }

    #[test]
    fn a_missing_body_stays_missing() {
        assert_eq!(visible_body("", None).unwrap(), None);
        assert_eq!(
            visible_body("plain", None).unwrap().as_deref(),
            Some("plain")
        );
        let z = compress("zipped").unwrap();
        assert_eq!(
            visible_body("", Some(&z)).unwrap().as_deref(),
            Some("zipped")
        );
    }
}
