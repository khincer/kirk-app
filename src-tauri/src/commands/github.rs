//! Read-only GitHub commands. Network and keyring work runs on a blocking
//! thread so the webview's IPC stays responsive.

use std::sync::Arc;

use tauri::State;

use super::AppState;
use super::account::blocking;
use super::error::CommandResult;
use crate::github::{
    ConnectStart, GitHubData, GitHubError, GitHubService, GitHubState, GitHubStatus,
};

pub fn github_status(github: Option<&GitHubService>) -> GitHubStatus {
    github.map_or_else(
        || GitHubStatus::of(GitHubState::NotConfigured),
        GitHubService::status,
    )
}

fn service(state: &AppState) -> CommandResult<Arc<GitHubService>> {
    state
        .github
        .clone()
        .ok_or_else(|| GitHubError::NotConfigured.into())
}

#[tauri::command]
pub fn get_github_status(state: State<'_, AppState>) -> GitHubStatus {
    github_status(state.github.as_deref())
}

/// Starts the device flow; polling continues in the background and is
/// reported through the `github-status` event.
#[tauri::command]
pub async fn github_connect_start(state: State<'_, AppState>) -> CommandResult<ConnectStart> {
    let github = service(&state)?;
    blocking(move || Ok(github.connect_start()?)).await
}

#[tauri::command]
pub fn github_connect_cancel(state: State<'_, AppState>) -> CommandResult<GitHubStatus> {
    Ok(service(&state)?.cancel_connect())
}

/// Deletes the GitHub token and the cached results.
#[tauri::command]
pub async fn github_disconnect(state: State<'_, AppState>) -> CommandResult<GitHubStatus> {
    let github = service(&state)?;
    blocking(move || Ok(github.disconnect()?)).await
}

#[tauri::command]
pub fn get_github_data(state: State<'_, AppState>) -> CommandResult<GitHubData> {
    match state.github.as_deref() {
        Some(github) => Ok(github.data()?),
        None => Ok(GitHubData::default()),
    }
}

#[tauri::command]
pub async fn github_refresh(state: State<'_, AppState>) -> CommandResult<GitHubData> {
    let github = service(&state)?;
    blocking(move || Ok(github.refresh()?)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::error::{CommandError, ErrorCode};
    use crate::github::DeviceFlowError;

    #[test]
    fn without_a_service_github_is_not_configured() {
        assert_eq!(github_status(None).state, GitHubState::NotConfigured);
    }

    #[test]
    fn github_errors_map_to_ui_codes() {
        let code = |err: GitHubError| CommandError::from(err).code;
        assert_eq!(code(GitHubError::NotConfigured), ErrorCode::NotConfigured);
        assert_eq!(
            CommandError::from(GitHubError::NotConfigured).message,
            "GitHub is not configured in this build"
        );
        assert_eq!(code(GitHubError::NotConnected), ErrorCode::NotSignedIn);
        assert_eq!(
            code(GitHubError::Network("down".into())),
            ErrorCode::Offline
        );
        assert_eq!(code(GitHubError::Reauthorize), ErrorCode::Auth);
        assert_eq!(
            code(GitHubError::DeviceFlow(DeviceFlowError::Denied)),
            ErrorCode::Auth
        );
        assert_eq!(
            code(GitHubError::RateLimited {
                retry_after_secs: None
            }),
            ErrorCode::Server
        );
        assert_eq!(code(GitHubError::StoreUnavailable), ErrorCode::Storage);
    }
}
