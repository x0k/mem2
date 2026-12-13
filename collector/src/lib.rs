//! mem2-collect library: configuration, extraction, sources and the HTTP
//! client shared by the daemon binary (`mem2-collect`) and its tests.
//!
//! The collector is a *client* of mem2, never part of the server: it runs
//! on the user's machine, reads their files/mail/feeds, extracts text
//! locally, and posts captures to `POST /documents` with stable
//! `external_id`s so re-imports update in place.

pub mod chats;
pub mod client;
pub mod config;
pub mod extract;
pub mod feeds;
pub mod imap;
pub mod mail;
pub mod service;
pub mod sources;
pub mod state;
pub mod text;
pub mod tools;
pub mod youtube;
