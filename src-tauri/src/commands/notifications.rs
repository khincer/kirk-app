//! Reminder notification and "start at login" commands.

use tauri::State;

use super::AppState;
use crate::notify::{NotificationStatus, Reminders};

pub fn notification_status(reminders: Option<&dyn Reminders>) -> NotificationStatus {
    reminders.map_or_else(NotificationStatus::paused, Reminders::status)
}

/// What this build can do that the UI adapts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// Runs as a tray process (close keeps it running, Quit from the tray).
    pub tray: bool,
    /// Has the "start at login" setting (`get_autostart`/`set_autostart`).
    pub autostart: bool,
    /// Reminders are scheduled with the OS and fire while the app is closed.
    pub system_scheduled_reminders: bool,
}

impl Capabilities {
    pub const fn current() -> Self {
        Self {
            tray: cfg!(desktop),
            autostart: cfg!(desktop),
            system_scheduled_reminders: cfg!(mobile),
        }
    }
}

#[tauri::command]
pub fn get_capabilities() -> Capabilities {
    Capabilities::current()
}

#[tauri::command]
pub fn get_notification_status(state: State<'_, AppState>) -> NotificationStatus {
    notification_status(state.notify.as_deref())
}

/// Desktop only (`tauri-plugin-autostart`).
#[cfg(desktop)]
pub mod autostart {
    use tauri::AppHandle;
    use tauri_plugin_autostart::ManagerExt;

    use crate::commands::error::{CommandError, CommandResult, ErrorCode};

    fn platform(err: impl std::fmt::Display) -> CommandError {
        CommandError::new(
            ErrorCode::Platform,
            format!("start at login could not be changed: {err}"),
        )
    }

    /// Whether daymark starts (in the tray) when the user signs in to Windows.
    #[tauri::command]
    pub fn get_autostart(app: AppHandle) -> CommandResult<bool> {
        app.autolaunch().is_enabled().map_err(platform)
    }

    /// Turns "start at login" on or off; returns the new setting.
    #[tauri::command]
    pub fn set_autostart(app: AppHandle, enabled: bool) -> CommandResult<bool> {
        let launcher = app.autolaunch();
        if enabled {
            launcher.enable().map_err(platform)?;
        } else {
            launcher.disable().map_err(platform)?;
        }
        launcher.is_enabled().map_err(platform)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::commands::dto::{ItemInput, ItemKindDto, TimeModeDto};
    use crate::commands::service;
    use crate::core::store::Store;
    use crate::notify::testing::FakeNotifier;
    use crate::notify::{FixedZone, NotificationState, Policy, Scheduler, SchedulerConfig};
    use crate::sync::clock::ManualClock;

    #[test]
    fn without_a_scheduler_reminders_are_paused() {
        let status = notification_status(None);
        assert_eq!(status.state, NotificationState::Paused);
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            serde_json::json!({ "state": "paused", "nextAt": null })
        );
    }

    #[test]
    fn capabilities_follow_the_build_platform() {
        let caps = Capabilities::current();
        assert_eq!(caps.tray, cfg!(desktop));
        assert_eq!(caps.autostart, cfg!(desktop));
        assert_eq!(caps.system_scheduled_reminders, cfg!(mobile));
        assert_eq!(
            serde_json::to_value(caps).unwrap(),
            serde_json::json!({
                "tray": cfg!(desktop),
                "autostart": cfg!(desktop),
                "systemScheduledReminders": cfg!(mobile),
            })
        );
    }

    #[test]
    fn a_mutation_command_wakes_the_scheduler() {
        let start = Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap();
        let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let clock = Arc::new(ManualClock::at(start.timestamp_millis()));
        let notifier = FakeNotifier::new(store.clone());
        let scheduler = Scheduler::new(SchedulerConfig {
            store: store.clone(),
            notifier: notifier.clone(),
            zone: Arc::new(FixedZone(chrono_tz::UTC)),
            clock: clock.clone(),
            policy: Policy::default(),
            // Long enough that only a wake-up can explain a prompt notification.
            max_sleep: Duration::from_secs(30),
            on_status: Box::new(|_| {}),
        });
        let worker = scheduler.spawn_worker().unwrap();
        let state = AppState::new(store.clone(), None).with_reminders(scheduler.clone());
        wait_until(|| store.lock().unwrap().notify_last_run().unwrap().is_some());

        // The first pass ran at 08:00:00; pretend it was 30 s earlier so a
        // reminder at 08:00 falls inside the next window.
        store
            .lock()
            .unwrap()
            .record_notify_run(
                &[],
                start - TimeDelta::seconds(30),
                start - TimeDelta::days(8),
            )
            .unwrap();
        clock.advance(TimeDelta::minutes(1).num_milliseconds());
        let input = ItemInput {
            kind: ItemKindDto::Reminder,
            title: "Just now".into(),
            notes: None,
            category_id: None,
            local_date: "2026-11-18".into(),
            local_time: "08:00".into(),
            time_zone: "UTC".into(),
            time_mode: TimeModeDto::Fixed,
            recurrence: None,
        };
        state
            .mutate(|store| service::create_item(store, &input, "UTC", start))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while notifier.shown().is_empty() {
            assert!(Instant::now() < deadline, "the scheduler was not woken");
            std::thread::sleep(Duration::from_millis(5));
        }

        scheduler.shutdown();
        worker.join().unwrap();
        assert_eq!(
            notifier.shown(),
            vec![("Just now".into(), "Due at 08:00".into())]
        );
    }

    fn wait_until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
