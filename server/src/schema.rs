//! The database schema contract shared by both backends.
//!
//! Each backend keeps an ordered migration list and a recorded schema version.
//! The list describes the current shape; code that existed only to upgrade an
//! old iteration is not carried along.

/// Schema version this binary creates and accepts.
pub const SCHEMA_VERSION: i64 = 12;

pub const KEY_SCHEMA_VERSION: &str = "schema_version";
pub const KEY_EMBEDDING_MODEL: &str = "embedding_model";
pub const KEY_EMBEDDING_DIM: &str = "embedding_dim";

/// What the running configuration expects stored vectors to be. Checked on every
/// boot: changing model or dimensionality invalidates every vector, and a silent
/// mismatch yields confidently wrong search results instead of an error.
#[derive(Debug, Clone)]
pub struct Expect {
    pub model: String,
    pub dim: i64,
}

impl Expect {
    pub fn new(model: impl Into<String>, dim: i64) -> Self {
        Self {
            model: model.into(),
            dim,
        }
    }
}
