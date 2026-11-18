//! Session and sync commands. Network work (sign-in, sync, sign-out) runs on
//! a blocking thread so the webview's IPC stays responsive.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;

use super::AppState;
use super::error::{CommandError, CommandResult};
use crate::sync::{LiveSync, SignOutMode, SyncState, SyncStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    SignedIn,
    SignedOut,
    NotConfigured,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDto {
    pub state: SessionState,
    pub email: Option<String>,
    /// The server ended the previous session (sign in again).
    pub expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignOutPreviewDto {
    /// Records with changes not on the server yet.
    pub pending_count: u64,
    pub conflict_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignOutModeDto {
    SyncFirst,
    Discard,
}

pub fn session_dto(live: Option<&LiveSync>) -> SessionDto {
    let Some(live) = live else {
        return SessionDto {
            state: SessionState::NotConfigured,
            email: None,
            expired: false,
        };
    };
    match live.session().identity() {
        Some(identity) => SessionDto {
            state: SessionState::SignedIn,
            email: Some(identity.email),
            expired: false,
        },
        None => SessionDto {
            state: SessionState::SignedOut,
            email: None,
            expired: live.session().expired(),
        },
    }
}

pub fn sync_status(live: Option<&LiveSync>) -> SyncStatus {
    match live {
        Some(live) => live.status(),
        None => SyncStatus::of(SyncState::NotConfigured),
    }
}

fn live(state: &AppState) -> CommandResult<Arc<LiveSync>> {
    state.sync.clone().ok_or_else(CommandError::not_configured)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|err| CommandError::storage(format!("background task failed: {err}")))?
}

#[tauri::command]
pub fn get_session(state: State<'_, AppState>) -> SessionDto {
    session_dto(state.sync.as_deref())
}

#[tauri::command]
pub fn get_sync_status(state: State<'_, AppState>) -> SyncStatus {
    sync_status(state.sync.as_deref())
}

#[tauri::command]
pub async fn sign_in(
    state: State<'_, AppState>,
    email: String,
    password: String,
) -> CommandResult<SessionDto> {
    let live = live(&state)?;
    blocking(move || {
        live.sign_in(&email, &password)?;
        Ok(session_dto(Some(&live)))
    })
    .await
}

#[tauri::command]
pub async fn sign_up(
    state: State<'_, AppState>,
    email: String,
    password: String,
) -> CommandResult<SessionDto> {
    let live = live(&state)?;
    blocking(move || {
        live.sign_up(&email, &password)?;
        Ok(session_dto(Some(&live)))
    })
    .await
}

#[tauri::command]
pub fn sign_out_preview(state: State<'_, AppState>) -> CommandResult<SignOutPreviewDto> {
    let live = live(&state)?;
    let status = live.status();
    Ok(SignOutPreviewDto {
        pending_count: live.pending_changes()?,
        conflict_count: status.conflict_count,
    })
}

#[tauri::command]
pub async fn sign_out(state: State<'_, AppState>, mode: SignOutModeDto) -> CommandResult<()> {
    let live = live(&state)?;
    let mode = match mode {
        SignOutModeDto::SyncFirst => SignOutMode::SyncFirst,
        SignOutModeDto::Discard => SignOutMode::Discard,
    };
    blocking(move || Ok(live.sign_out(mode)?)).await
}

#[tauri::command]
pub async fn sync_now(state: State<'_, AppState>) -> CommandResult<SyncStatus> {
    let live = live(&state)?;
    blocking(move || Ok(live.sync_now())).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_configuration_the_session_is_not_configured() {
        let dto = session_dto(None);
        assert_eq!(dto.state, SessionState::NotConfigured);
        assert_eq!(
            serde_json::to_value(&dto).unwrap(),
            serde_json::json!({ "state": "not_configured", "email": null, "expired": false })
        );
        assert_eq!(sync_status(None).state, SyncState::NotConfigured);
    }

    #[test]
    fn sign_out_mode_parses_from_snake_case() {
        let mode: SignOutModeDto = serde_json::from_str("\"sync_first\"").unwrap();
        assert_eq!(mode, SignOutModeDto::SyncFirst);
        let mode: SignOutModeDto = serde_json::from_str("\"discard\"").unwrap();
        assert_eq!(mode, SignOutModeDto::Discard);
    }
}
