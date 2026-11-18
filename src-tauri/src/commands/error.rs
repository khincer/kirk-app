//! Serializable error returned by every command: `{ code, message }`.

use serde::Serialize;

use crate::core::store::StoreError;
use crate::github::GitHubError;
use crate::sync::{SignOutError, SyncError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The input broke a domain rule (empty title, bad recurrence, ...).
    Validation,
    /// The record does not exist or is deleted.
    NotFound,
    /// The input could not be parsed (bad id, date, time zone, ...).
    InvalidInput,
    /// The conflict cannot be resolved from this device.
    Unresolvable,
    /// Database or internal failure.
    Storage,
    /// Email and password do not match an account.
    InvalidCredentials,
    /// Sign-up with an email that already has an account.
    AccountExists,
    /// The password does not meet the server's rules.
    WeakPassword,
    /// The account exists but its email address is not confirmed yet
    /// (after sign-up on a project with email confirmation, or signing in
    /// before clicking the link).
    EmailNotConfirmed,
    /// Any other rejection by the auth server.
    Auth,
    /// The server could not be reached.
    Offline,
    /// The server failed or is rate limiting.
    Server,
    /// No Supabase URL/key in this build.
    NotConfigured,
    NotSignedIn,
    /// Sign-out with "sync first" left changes unsynced; nothing was wiped.
    SyncIncomplete,
    /// The operating system refused the request (e.g. start at login).
    Platform,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandError {
    pub code: ErrorCode,
    pub message: String,
}

impl CommandError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn storage(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Storage, message)
    }
}

impl From<StoreError> for CommandError {
    fn from(err: StoreError) -> Self {
        let code = match &err {
            StoreError::Validation(_) => ErrorCode::Validation,
            StoreError::NotFound(_) | StoreError::ConflictNotFound(_) => ErrorCode::NotFound,
            StoreError::UnresolvableConflict(_) => ErrorCode::Unresolvable,
            StoreError::AlreadyExists(_) | StoreError::InvalidRemote(_) => ErrorCode::InvalidInput,
            StoreError::WrongKey
            | StoreError::FileState(_)
            | StoreError::Migration(_)
            | StoreError::Key(_)
            | StoreError::Io(_)
            | StoreError::Sqlite(_)
            | StoreError::Json(_) => ErrorCode::Storage,
        };
        Self::new(code, err.to_string())
    }
}

impl From<SyncError> for CommandError {
    fn from(err: SyncError) -> Self {
        let err = match err {
            SyncError::Store(store) => return store.into(),
            other => other,
        };
        let code = match &err {
            SyncError::Network(_) => ErrorCode::Offline,
            SyncError::Auth { code, status, .. } => match code.as_deref() {
                Some("invalid_credentials" | "invalid_grant") => ErrorCode::InvalidCredentials,
                Some("user_already_exists" | "email_exists") => ErrorCode::AccountExists,
                Some("weak_password") => ErrorCode::WeakPassword,
                Some("email_not_confirmed") => ErrorCode::EmailNotConfirmed,
                Some("validation_failed" | "email_address_invalid") => ErrorCode::InvalidInput,
                None if *status == 400 => ErrorCode::InvalidCredentials,
                _ => ErrorCode::Auth,
            },
            SyncError::Server { .. } | SyncError::Http { .. } | SyncError::Protocol(_) => {
                ErrorCode::Server
            }
            SyncError::NotSignedIn => ErrorCode::NotSignedIn,
            SyncError::Store(_) | SyncError::StoreUnavailable | SyncError::Secrets(_) => {
                ErrorCode::Storage
            }
        };
        let message = match &err {
            SyncError::Auth { message, .. } => message.clone(),
            other => other.to_string(),
        };
        Self::new(code, message)
    }
}

impl From<GitHubError> for CommandError {
    fn from(err: GitHubError) -> Self {
        let err = match err {
            GitHubError::Store(store) => return store.into(),
            other => other,
        };
        let code = match &err {
            GitHubError::Store(_) => ErrorCode::Storage,
            GitHubError::NotConfigured => ErrorCode::NotConfigured,
            GitHubError::NotConnected => ErrorCode::NotSignedIn,
            GitHubError::Network(_) => ErrorCode::Offline,
            GitHubError::Unauthorized | GitHubError::Reauthorize | GitHubError::DeviceFlow(_) => {
                ErrorCode::Auth
            }
            GitHubError::RateLimited { .. }
            | GitHubError::Http { .. }
            | GitHubError::Protocol(_) => ErrorCode::Server,
            GitHubError::Secrets(_) | GitHubError::StoreUnavailable => ErrorCode::Storage,
        };
        Self::new(code, err.to_string())
    }
}

impl From<SignOutError> for CommandError {
    fn from(err: SignOutError) -> Self {
        match err {
            SignOutError::Unsynced { .. } => Self::new(ErrorCode::SyncIncomplete, err.to_string()),
            SignOutError::Sync(sync) => sync.into(),
        }
    }
}

impl CommandError {
    pub fn not_configured() -> Self {
        Self::new(
            ErrorCode::NotConfigured,
            "sync is not configured in this build",
        )
    }
}

pub type CommandResult<T> = Result<T, CommandError>;

#[cfg(test)]
mod tests {
    use super::*;

    fn auth(status: u16, code: Option<&str>) -> SyncError {
        SyncError::Auth {
            status,
            code: code.map(str::to_owned),
            message: "server says no".into(),
        }
    }

    #[test]
    fn sync_errors_map_to_ui_codes() {
        let code = |err: SyncError| CommandError::from(err).code;
        assert_eq!(code(SyncError::Network("down".into())), ErrorCode::Offline);
        assert_eq!(
            code(auth(400, Some("invalid_credentials"))),
            ErrorCode::InvalidCredentials
        );
        assert_eq!(
            code(auth(422, Some("user_already_exists"))),
            ErrorCode::AccountExists
        );
        assert_eq!(
            code(auth(422, Some("weak_password"))),
            ErrorCode::WeakPassword
        );
        assert_eq!(code(auth(403, Some("signup_disabled"))), ErrorCode::Auth);
        assert_eq!(
            code(auth(400, Some("email_not_confirmed"))),
            ErrorCode::EmailNotConfirmed
        );
        assert_eq!(
            code(SyncError::Server {
                status: 503,
                body: String::new()
            }),
            ErrorCode::Server
        );
        assert_eq!(code(SyncError::NotSignedIn), ErrorCode::NotSignedIn);
        assert_eq!(
            CommandError::from(auth(400, Some("invalid_credentials"))).message,
            "server says no"
        );
    }

    #[test]
    fn error_codes_serialize_in_snake_case() {
        let json = serde_json::to_value(CommandError::not_configured()).unwrap();
        assert_eq!(json["code"], "not_configured");
        let json = serde_json::to_value(ErrorCode::InvalidCredentials).unwrap();
        assert_eq!(json, "invalid_credentials");
    }
}
