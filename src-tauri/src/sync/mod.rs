//! Supabase sync: transport port and adapters, auth client, session
//! management, the sync engine and the live sync worker.
//!
//! The engine only talks to the [`SyncTransport`] port, so it is unit-tested
//! against an in-memory server and runs against Supabase through
//! [`SupabaseTransport`]. HTTP calls are blocking: from async code (Tauri
//! commands) run them on a blocking thread (`spawn_blocking`).

pub mod auth;
pub mod authed;
pub mod clock;
pub mod config;
pub mod engine;
pub mod live;
pub mod schedule;
pub mod secrets;
pub mod session;
pub mod supabase;
pub mod transport;

#[cfg(test)]
mod memory;
#[cfg(test)]
mod testing;

pub use auth::{AuthApi, AuthClient, Session};
pub use authed::{AuthedTransport, TokenTransport};
pub use clock::{Clock, SystemClock};
pub use config::SupabaseConfig;
pub use engine::{StoreAccess, SyncEngine, SyncReport};
pub use live::{LiveSync, LiveSyncConfig, SignOutError, SignOutMode, SyncState, SyncStatus};
pub use schedule::{Cadence, RoundOutcome, Schedule};
#[cfg(windows)]
pub use secrets::KeyringBlob;
pub use secrets::{MemorySecretStore, SecretError, SecretStore, StoredSession, VaultSecretStore};
pub use session::{Identity, Restore, SessionManager};
pub use supabase::SupabaseTransport;
pub use transport::{ChangeKey, PulledBatch, PushOutcome, SyncTransport};

use crate::core::store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// The server could not be reached (no connection, DNS, timeout). The
    /// app treats this as "offline", not as a failure.
    #[error("network error: {0}")]
    Network(String),
    /// Credentials or tokens were rejected (wrong password, expired or
    /// revoked token, account already exists, ...). `code` is the Supabase
    /// Auth `error_code` when the server sent one.
    #[error("authentication failed ({status}): {message}")]
    Auth {
        status: u16,
        code: Option<String>,
        message: String,
    },
    /// The server failed or is rate limiting (5xx, 429); retry later.
    #[error("server error {status}: {body}")]
    Server { status: u16, body: String },
    /// Any other non-2xx response.
    #[error("HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("unexpected server response: {0}")]
    Protocol(String),
    #[error("not signed in")]
    NotSignedIn,
    #[error("the local store is unavailable")]
    StoreUnavailable,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Secrets(#[from] SecretError),
}

impl SyncError {
    pub fn is_network(&self) -> bool {
        matches!(self, Self::Network(_))
    }

    /// An HTTP 401: the access token was not accepted.
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Auth { status: 401, .. })
    }

    pub fn is_auth(&self) -> bool {
        matches!(self, Self::Auth { .. })
    }

    /// The Supabase Auth `error_code`, if any.
    pub fn auth_code(&self) -> Option<&str> {
        match self {
            Self::Auth { code, .. } => code.as_deref(),
            _ => None,
        }
    }
}

impl From<reqwest::Error> for SyncError {
    fn from(err: reqwest::Error) -> Self {
        // A body that does not decode is the server's fault, not the network's.
        if err.is_decode() {
            return Self::Protocol(err.without_url().to_string());
        }
        // `without_url` keeps query strings (cursors) out of error messages.
        Self::Network(err.without_url().to_string())
    }
}

pub type SyncResult<T> = Result<T, SyncError>;
