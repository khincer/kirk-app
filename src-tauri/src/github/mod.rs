//! Read-only GitHub: device-flow sign-in through a GitHub App, the user's
//! repositories and the pull requests waiting for their review.
//!
//! [`GitHubService`] owns the connection state machine and only talks to the
//! [`GitHubApi`] port, so it is unit-tested against a fake and runs against
//! github.com through [`HttpGitHub`]. The token lives in its own secure
//! storage entry ([`TokenStore`]); the last results are cached in the local
//! store (never synced). HTTP calls are blocking: from async code (Tauri
//! commands) run them on a blocking thread (`spawn_blocking`).
//! See docs/github.md.

pub mod api;
pub mod config;
pub mod http;
pub mod model;
pub mod service;
pub mod tokens;

#[cfg(test)]
mod testing;

pub use api::GitHubApi;
pub use config::GitHubConfig;
pub use http::HttpGitHub;
pub use model::{DeviceCode, GitHubToken, PollOutcome, PullRequest, Repo, Snapshot, TokenGrant};
pub use service::{
    ConnectStart, GitHubData, GitHubService, GitHubServiceConfig, GitHubState, GitHubStatus,
    Sleeper, ThreadSleeper,
};
#[cfg(not(target_os = "android"))]
pub use tokens::platform_token_store;
pub use tokens::{MemoryTokenStore, TokenStore, VaultTokenStore};

use crate::core::store::StoreError;
use crate::sync::SecretError;

/// Why the device-flow sign-in stopped (the `error` of a token poll).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceFlowError {
    /// `expired_token` / `token_expired`: the code was not entered in time.
    #[error("the code expired")]
    Expired,
    /// `access_denied`: the user cancelled on github.com.
    #[error("access was denied")]
    Denied,
    /// `device_flow_disabled`: the GitHub App does not allow device flow.
    #[error("device flow is not enabled for this GitHub App")]
    Disabled,
    /// Any other error code (`incorrect_client_credentials`,
    /// `incorrect_device_code`, `unsupported_grant_type`, ...).
    #[error("GitHub refused the sign-in ({0})")]
    Other(String),
}

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    #[error("GitHub is not configured in this build")]
    NotConfigured,
    #[error("GitHub is not connected")]
    NotConnected,
    /// No connection, DNS failure or timeout.
    #[error("network error: {0}")]
    Network(String),
    /// HTTP 401: the access token was not accepted.
    #[error("GitHub did not accept the access token")]
    Unauthorized,
    /// The refresh token was rejected (`bad_refresh_token`) or is missing:
    /// the user has to connect again.
    #[error("the GitHub sign-in expired; connect again")]
    Reauthorize,
    /// HTTP 429, or 403 with `x-ratelimit-remaining: 0` or `retry-after`.
    #[error("GitHub rate limit reached")]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("device sign-in failed: {0}")]
    DeviceFlow(DeviceFlowError),
    #[error("GitHub returned HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("unexpected GitHub response: {0}")]
    Protocol(String),
    #[error(transparent)]
    Secrets(#[from] SecretError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the local store is unavailable")]
    StoreUnavailable,
}

impl GitHubError {
    pub fn is_network(&self) -> bool {
        matches!(self, Self::Network(_))
    }

    /// Worth retrying later without user action: keep the cache, mark it stale.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Network(_) | Self::RateLimited { .. } => true,
            Self::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }
}

impl From<reqwest::Error> for GitHubError {
    fn from(err: reqwest::Error) -> Self {
        // A body that does not decode is the server's fault, not the network's.
        if err.is_decode() {
            return Self::Protocol(err.without_url().to_string());
        }
        // `without_url` keeps query strings out of error messages.
        Self::Network(err.without_url().to_string())
    }
}

pub type GitHubResult<T> = Result<T, GitHubError>;
