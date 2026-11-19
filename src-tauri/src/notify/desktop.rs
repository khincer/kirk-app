//! Tauri adapter for the [`Notifier`] port (`tauri-plugin-notification`).
//!
//! Desktop notifications are immediate-only, which is why the scheduler
//! lives in this process. On Windows the plugin always reports the
//! permission as granted; turning notifications off in the system settings
//! cannot be detected from here.

use tauri::plugin::PermissionState;
use tauri::{AppHandle, Runtime};
use tauri_plugin_notification::NotificationExt;

use super::scheduler::{Notifier, Permission};

pub struct TauriNotifier<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> TauriNotifier<R> {
    pub fn new(app: AppHandle<R>) -> Self {
        Self { app }
    }
}

fn permission(state: tauri_plugin_notification::Result<PermissionState>) -> Permission {
    match state {
        Ok(PermissionState::Granted) => Permission::Granted,
        Ok(_) => Permission::Denied,
        Err(_) => Permission::Unsupported,
    }
}

impl<R: Runtime> Notifier for TauriNotifier<R> {
    fn permission(&self) -> Permission {
        let notification = self.app.notification();
        match notification.permission_state() {
            Ok(PermissionState::Prompt | PermissionState::PromptWithRationale) => {
                permission(notification.request_permission())
            }
            state => permission(state),
        }
    }

    fn show(&self, title: &str, body: &str) -> Result<(), String> {
        self.app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .map_err(|err| err.to_string())
    }
}
