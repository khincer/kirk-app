//! Supabase sync: transport port and adapters, auth client and sync engine.
//!
//! The engine only talks to the [`SyncTransport`] port, so it is unit-tested
//! against an in-memory server and runs against Supabase through
//! [`SupabaseTransport`]. HTTP calls are blocking: from async code (Tauri
//! commands) run them on a blocking thread (`spawn_blocking`).

pub mod auth;
pub mod engine;
pub mod supabase;
pub mod transport;

#[cfg(test)]
mod memory;

pub use auth::{AuthClient, Session};
pub use engine::{SyncEngine, SyncReport};
pub use supabase::SupabaseTransport;
pub use transport::{ChangeKey, PushOutcome, SyncTransport};

use crate::core::store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("network error: {0}")]
    Network(String),
    #[error("unexpected server response: {0}")]
    Protocol(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<reqwest::Error> for SyncError {
    fn from(err: reqwest::Error) -> Self {
        // `without_url` keeps query strings (cursors) out of error messages.
        Self::Network(err.without_url().to_string())
    }
}

pub type SyncResult<T> = Result<T, SyncError>;
