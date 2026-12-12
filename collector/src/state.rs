//! Local collector state: which file contents and feed items were already
//! captured successfully.
//!
//! The server dedupes by `external_id` anyway; this file exists so later
//! polls can skip unchanged files without re-extracting them — the expensive
//! part is OCR/Whisper, and re-running either on every poll for a whole
//! vault would be untenable. A missing or corrupt state file is never
//! fatal: the collector starts fresh and the server answers `duplicate`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    #[serde(default)]
    pub sources: BTreeMap<String, SourceState>,
    /// Dry runs must never record files as captured: a simulated
    /// success would otherwise poison later real runs into skipping
    /// items that were never sent. Runtime-only, never persisted.
    #[serde(skip)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceState {
    /// external_id -> what was captured for it.
    #[serde(default)]
    pub files: BTreeMap<String, FileState>,
    /// See `State::dry_run`: dry runs record nothing.
    #[serde(skip)]
    pub dry_run: bool,
    /// Opaque per-source cursors: feed `etag`/`last_modified`, IMAP
    /// `uidvalidity`/`last_uid`.
    #[serde(default)]
    pub kv: BTreeMap<String, String>,
}

/// What was captured for one external_id. For files this is the source
/// bytes' size/mtime (fast poll check) and content hash (checked when
/// size/mtime moved, e.g. an editor preserved both).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileState {
    pub size: u64,
    pub mtime_ns: i128,
    pub hash: String,
}

impl State {
    pub fn load(path: &Path) -> Result<State> {
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<State>(&bytes) {
                Ok(mut s) if s.version == 1 => Ok(std::mem::take(&mut s)),
                Ok(_) => {
                    tracing::warn!(
                        path = %path.display(),
                        "state file has an unknown version; starting fresh (server-side dedupe still applies)"
                    );
                    Ok(State {
                        version: 1,
                        ..Default::default()
                    })
                }
                Err(e) => {
                    tracing::warn!(
                        path = %path.display(),
                        error = %e,
                        "state file is unreadable; starting fresh (server-side dedupe still applies)"
                    );
                    Ok(State {
                        version: 1,
                        ..Default::default()
                    })
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State {
                version: 1,
                ..Default::default()
            }),
            Err(e) => Err(e).with_context(|| format!("read state {}", path.display())),
        }
    }

    /// Write atomically (temp file + rename) so a crash mid-write cannot
    /// corrupt the only record of what was already OCR'd.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).ok();
        }
        let json = serde_json::to_string_pretty(self).context("serialize collector state")?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).with_context(|| format!("write {}", tmp.display()))?;
        // On Windows the destination is momentarily unreplaceable while
        // an antivirus scanner or indexer holds it open (sharing
        // violation); retry briefly instead of losing the whole poll's
        // progress. The tmp file is rewritten by the next save anyway.
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            match std::fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                Err(e) if attempt < 5 && e.kind() == std::io::ErrorKind::PermissionDenied => {
                    std::thread::sleep(std::time::Duration::from_millis(100 * attempt as u64));
                }
                Err(e) => {
                    return Err(e)
                        .with_context(|| format!("replace state file {}", path.display()));
                }
            }
        }
    }

    pub fn source(&mut self, name: &str) -> &mut SourceState {
        let dry_run = self.dry_run;
        self.sources
            .entry(name.to_string())
            .or_insert_with(|| SourceState {
                dry_run,
                ..Default::default()
            })
    }
}

impl SourceState {
    /// True when the file at `path` is byte-identical to what was captured:
    /// first the cheap size+mtime check, and the caller verifies the hash
    /// when that misses.
    pub fn file_unchanged(&self, external_id: &str, size: u64, mtime_ns: i128) -> bool {
        match self.files.get(external_id) {
            Some(f) => f.size == size && f.mtime_ns == mtime_ns,
            None => false,
        }
    }

    pub fn record_file(&mut self, external_id: &str, size: u64, mtime_ns: i128, hash: String) {
        if self.dry_run {
            return;
        }
        self.files.insert(
            external_id.to_string(),
            FileState {
                size,
                mtime_ns,
                hash,
            },
        );
    }

    pub fn touch_file(&mut self, external_id: &str, size: u64, mtime_ns: i128) {
        if self.dry_run {
            return;
        }
        if let Some(f) = self.files.get_mut(external_id) {
            f.size = size;
            f.mtime_ns = mtime_ns;
        }
    }

    pub fn seen(&self, external_id: &str, hash: &str) -> bool {
        self.files
            .get(external_id)
            .map(|f| f.hash == hash)
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_disk() {
        let dir = std::env::temp_dir().join(format!("mem2-collect-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");

        let mut s = State {
            version: 1,
            ..Default::default()
        };
        s.source("vault")
            .record_file("vault:a.md", 10, 123, "abc".into());
        s.source("vault").kv.insert("etag".into(), "\"tag\"".into());
        s.save(&path).unwrap();

        let loaded = State::load(&path).unwrap();
        let src = &loaded.sources["vault"];
        assert!(src.file_unchanged("vault:a.md", 10, 123));
        assert!(!src.file_unchanged("vault:a.md", 11, 123));
        assert!(src.seen("vault:a.md", "abc"));
        assert_eq!(src.kv["etag"], "\"tag\"");

        std::fs::write(&path, "{not json").unwrap();
        let loaded = State::load(&path).unwrap();
        assert!(loaded.sources.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
