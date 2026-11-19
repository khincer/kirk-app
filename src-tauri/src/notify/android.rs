//! Android adapter for the [`Alarms`] port, over the Kotlin side of
//! `tauri-plugin-notification`.
//!
//! The plugin's Rust API only exposes `show()` for one notification, which
//! schedules an alarm but does not record it in the plugin's notification
//! storage. Only stored notifications are listed as pending and are
//! re-armed by the plugin's `BOOT_COMPLETED` receiver after a reboot. The
//! plugin's `batch` command stores them, but it is only reachable from
//! JavaScript. So [`init`] binds a second handle to the plugin's Kotlin
//! class (`app.tauri.notification.NotificationPlugin`) under its own name
//! and calls the same commands the plugin's JavaScript API uses: `batch`,
//! `getPending`, `cancel`, `checkPermissions`, `requestPermissions`.
//!
//! Alarms are set with `allowWhileIdle`, so Doze delays them less (Android
//! still rate-limits idle alarms). Whether they are exact depends on the
//! exact-alarm permission declared in the app manifest; without it the
//! plugin falls back to inexact alarms (see docs/android.md).

use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder, PermissionState, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_notification::Schedule;

use super::alarms::{Alarm, Alarms};
use super::scheduler::Permission;

/// Name of the binding in the Tauri plugin registry.
const PLUGIN_NAME: &str = "reminder-alarms";

/// Holds the second handle to the notification plugin's Kotlin class.
struct Handle<R: Runtime>(PluginHandle<R>);

/// Registers the binding. Add it after `tauri_plugin_notification::init()`.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new(PLUGIN_NAME)
        .setup(|app, api| {
            let handle =
                api.register_android_plugin("app.tauri.notification", "NotificationPlugin")?;
            app.manage(Handle(handle));
            Ok(())
        })
        .build()
}

pub struct AndroidAlarms<R: Runtime> {
    handle: PluginHandle<R>,
}

impl<R: Runtime> AndroidAlarms<R> {
    /// `None` when [`init`] was not registered.
    pub fn new(app: &AppHandle<R>) -> Option<Self> {
        let handle = app.try_state::<Handle<R>>()?.0.clone();
        Some(Self { handle })
    }

    fn permission_state(&self, command: &str) -> Result<PermissionState, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Response {
            permission_state: PermissionState,
        }
        self.handle
            .run_mobile_plugin::<Response>(command, ())
            .map(|r| r.permission_state)
            .map_err(|err| err.to_string())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Notification<'a> {
    id: i32,
    title: &'a str,
    body: &'a str,
    schedule: Schedule,
    auto_cancel: bool,
}

#[derive(Serialize)]
struct Batch<'a> {
    notifications: Vec<Notification<'a>>,
}

#[derive(Serialize)]
struct Cancel<'a> {
    notifications: &'a [i32],
}

#[derive(Deserialize)]
struct Pending {
    id: i32,
}

fn schedule_at(alarm: &Alarm) -> Result<Schedule, String> {
    let date = time::OffsetDateTime::from_unix_timestamp(alarm.at.timestamp())
        .map_err(|err| err.to_string())?;
    Ok(Schedule::At {
        date,
        repeating: false,
        allow_while_idle: true,
    })
}

impl<R: Runtime> Alarms for AndroidAlarms<R> {
    fn permission(&self) -> Permission {
        let state = match self.permission_state("checkPermissions") {
            Ok(PermissionState::Prompt | PermissionState::PromptWithRationale) => {
                self.permission_state("requestPermissions")
            }
            state => state,
        };
        match state {
            Ok(PermissionState::Granted) => Permission::Granted,
            Ok(_) => Permission::Denied,
            Err(err) => {
                eprintln!("notification permission: {err}");
                Permission::Unsupported
            }
        }
    }

    fn pending(&self) -> Result<Vec<i32>, String> {
        self.handle
            .run_mobile_plugin::<Vec<Pending>>("getPending", ())
            .map(|pending| pending.into_iter().map(|p| p.id).collect())
            .map_err(|err| err.to_string())
    }

    fn schedule(&self, alarms: &[Alarm]) -> Result<(), String> {
        let notifications = alarms
            .iter()
            .map(|alarm| {
                Ok(Notification {
                    id: alarm.id,
                    title: &alarm.title,
                    body: &alarm.body,
                    schedule: schedule_at(alarm)?,
                    auto_cancel: true,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.handle
            .run_mobile_plugin::<serde_json::Value>("batch", Batch { notifications })
            .map(|_| ())
            .map_err(|err| err.to_string())
    }

    fn cancel(&self, ids: &[i32]) -> Result<(), String> {
        self.handle
            .run_mobile_plugin::<serde_json::Value>("cancel", Cancel { notifications: ids })
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}
