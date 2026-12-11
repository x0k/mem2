//! mem2 — a private, searchable second memory service in one binary.
//!
//! The layout is deliberately flat and the dependency direction is one-way:
//!
//! ```text
//! main  ->  http, embed, sqlite, config
//! http  ->  capture, search, store, ui, error, auth
//! capture, search, embed  ->  store, vec, chunk, url, time
//! store, vec, sqlite      ->  rusqlite / sqlite-vec
//! ```
//!
//! Nothing in the leaf modules knows HTTP exists, which is why every storage and
//! ranking behaviour is unit-testable without a server, and why the benchmark can
//! drive the same code the API does.
//!
//! One process, one SQLite file:
//! - [`schema`] defines the current schema contract;
//! - [`sqlite`] owns the SQLite schema and the single shared connection;
//! - [`store`] is the only place that writes document/chunk rows;
//! - [`vec`] is the only place that touches the vector index;
//! - [`embed`] talks to the embeddings endpoint and drains the chunk queue;
//! - [`capture`] and [`search`] are the two use cases;
//! - [`http`] is a thin translation layer between JSON and those.

pub mod auth;
pub mod capture;
pub mod categorize;
pub mod chunk;
pub mod config;
pub mod consolidate;
pub mod decide;
pub mod discover;
pub mod embed;
pub mod error;
pub mod http;
pub mod persistence;
pub mod policy;
pub mod postgres;
pub mod schema;
pub mod search;
pub mod sqlite;
pub mod store;
pub mod summary;
pub mod tier;
pub mod time;
pub mod ui;
pub mod url;
pub mod vec;

pub use sqlite::Shared;

/// Crate version, from `Cargo.toml`, reported by `/health` and the CLI.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Version of the API schema (`info.version` in the OpenAPI document),
/// independent of the crate version: bump only on incompatible schema changes.
pub const OPENAPI_VERSION: &str = "1";
