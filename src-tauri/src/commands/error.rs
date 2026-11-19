//! Serializable error returned by every command: `{ code, message }`.

use serde::Serialize;

use crate::core::store::StoreError;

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
            StoreError::EncryptionUnsupported | StoreError::Sqlite(_) | StoreError::Json(_) => {
                ErrorCode::Storage
            }
        };
        Self::new(code, err.to_string())
    }
}

pub type CommandResult<T> = Result<T, CommandError>;
