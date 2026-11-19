//! Reminders on platforms whose OS schedules notifications (Android).
//!
//! Android stops background threads of apps that are not in use, so an
//! in-process scheduler like [`super::scheduler`] cannot be relied on. The
//! [`Registrar`] instead hands the upcoming occurrences
//! ([`super::plan::upcoming`]) to the platform's alarm scheduler through the
//! [`Alarms`] port; the OS shows them even when the app is not running.
//!
//! - Each pass reads the store, registers every upcoming occurrence (same
//!   occurrence, same id: registering again replaces it) and cancels every
//!   pending alarm that is no longer wanted (completed occurrence, completed
//!   or deleted item, edited time).
//! - A pass runs when the worker starts, on [`Registrar::wake`] (after a
//!   local edit or a sync round), when the device zone changes, after a
//!   failed pass, and every `refresh` so the window moves forward while the
//!   app stays open.
//! - The status is "paused" whenever the worker thread is not running.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;

use super::plan::{self, Window};
use super::scheduler::{NotificationState, NotificationStatus, Permission, StatusSink, ZoneSource};
use crate::core::store::Store;
use crate::sync::{Clock, StoreAccess};

/// One notification for the platform to show at `at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alarm {
    pub id: i32,
    pub at: DateTime<Utc>,
    pub title: String,
    pub body: String,
}

/// Port: the platform's notification scheduler.
pub trait Alarms: Send + Sync {
    /// May ask the user (Android 13+ `POST_NOTIFICATIONS`).
    fn permission(&self) -> Permission;
    /// Ids of alarms registered earlier that have not fired yet.
    fn pending(&self) -> Result<Vec<i32>, String>;
    /// Registers `alarms`, replacing any pending alarm with the same id.
    fn schedule(&self, alarms: &[Alarm]) -> Result<(), String>;
    /// Cancels the pending alarms with these ids.
    fn cancel(&self, ids: &[i32]) -> Result<(), String>;
}

pub struct RegistrarConfig {
    pub store: Arc<Mutex<Store>>,
    pub alarms: Arc<dyn Alarms>,
    pub zone: Arc<dyn ZoneSource>,
    pub clock: Arc<dyn Clock>,
    pub window: Window,
    /// How often the worker checks the zone and the refresh deadline.
    pub poll: Duration,
    /// Longest time between two passes.
    pub refresh: Duration,
    /// Receives every status change (the Tauri `notification-status` event).
    pub on_status: StatusSink,
}

impl RegistrarConfig {
    pub const DEFAULT_POLL: Duration = Duration::from_secs(60);
    pub const DEFAULT_REFRESH: Duration = Duration::from_secs(60 * 60);
}

#[derive(Debug, Clone)]
struct Inner {
    next_at: Option<DateTime<Utc>>,
    permission: Permission,
    message: Option<String>,
    /// Zone and time (Unix ms) of the last successful pass.
    last_zone: Option<Tz>,
    last_pass_ms: Option<i64>,
}

pub struct Registrar {
    store: Arc<Mutex<Store>>,
    alarms: Arc<dyn Alarms>,
    zone: Arc<dyn ZoneSource>,
    clock: Arc<dyn Clock>,
    window: Window,
    poll: Duration,
    refresh: Duration,
    on_status: StatusSink,
    inner: Mutex<Inner>,
    woken: Mutex<bool>,
    wake: Condvar,
    running: AtomicBool,
    stop: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const REGISTER_FAILED: &str =
    "Reminders could not be registered with the system. Daymark will try again.";

impl Registrar {
    pub fn new(config: RegistrarConfig) -> Arc<Self> {
        Arc::new(Self {
            store: config.store,
            alarms: config.alarms,
            zone: config.zone,
            clock: config.clock,
            window: config.window,
            poll: config.poll,
            refresh: config.refresh,
            on_status: config.on_status,
            inner: Mutex::new(Inner {
                next_at: None,
                permission: Permission::Granted,
                message: None,
                last_zone: None,
                last_pass_ms: None,
            }),
            woken: Mutex::new(false),
            wake: Condvar::new(),
            running: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        })
    }

    pub fn status(&self) -> NotificationStatus {
        let inner = lock(&self.inner).clone();
        let state = if !self.running.load(Ordering::SeqCst) {
            NotificationState::Paused
        } else {
            match inner.permission {
                Permission::Granted => NotificationState::Running,
                Permission::Denied => NotificationState::PermissionDenied,
                Permission::Unsupported => NotificationState::Unsupported,
            }
        };
        NotificationStatus {
            state,
            next_at: inner
                .next_at
                .map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true)),
            message: inner.message,
        }
    }

    fn publish(&self) {
        (self.on_status)(&self.status());
    }

    fn now(&self) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(self.clock.now_ms()).unwrap_or_else(Utc::now)
    }

    /// One pass: registers what is upcoming, cancels what is not, and
    /// returns the next occurrence.
    pub fn register(&self) -> Result<Option<DateTime<Utc>>, String> {
        let tz = self.zone.current();
        let result = self.pass(tz);
        {
            let mut inner = lock(&self.inner);
            match &result {
                Ok(next_at) => {
                    inner.next_at = *next_at;
                    inner.message = None;
                    inner.last_zone = Some(tz);
                    inner.last_pass_ms = Some(self.clock.now_ms());
                }
                Err(err) => {
                    eprintln!("reminder registration: {err}");
                    inner.message = Some(REGISTER_FAILED.into());
                    inner.last_pass_ms = None;
                }
            }
        }
        self.publish();
        result
    }

    fn pass(&self, tz: Tz) -> Result<Option<DateTime<Utc>>, String> {
        let now = self.now();
        let (items, done) = self
            .store
            .with_store(|store| Ok((store.list_items()?, store.completed_occurrences()?)))
            .map_err(|err| err.to_string())?;
        let upcoming = plan::upcoming(&items, now, tz, &done, &self.window);

        // The store lock is released: platform calls may be slow.
        let permission = self.alarms.permission();
        lock(&self.inner).permission = permission;
        let wanted: HashSet<i32> = upcoming.iter().map(|u| u.id).collect();
        let stale: Vec<i32> = self
            .alarms
            .pending()?
            .into_iter()
            .filter(|id| !wanted.contains(id))
            .collect();
        if !stale.is_empty() {
            self.alarms.cancel(&stale)?;
        }
        let alarms: Vec<Alarm> = upcoming
            .iter()
            .map(|u| {
                let (title, body) = plan::render_upcoming(u, tz);
                Alarm {
                    id: u.id,
                    at: u.at,
                    title,
                    body,
                }
            })
            .collect();
        if !alarms.is_empty() {
            self.alarms.schedule(&alarms)?;
        }
        Ok(upcoming.first().map(|u| u.at))
    }

    /// Whether a pass is due without a wake-up: the zone changed, the last
    /// pass failed, or it is older than `refresh` (or in the future after a
    /// clock change).
    fn stale(&self) -> bool {
        let inner = lock(&self.inner).clone();
        let (Some(zone), Some(last)) = (inner.last_zone, inner.last_pass_ms) else {
            return true;
        };
        let elapsed = self.clock.now_ms() - last;
        zone != self.zone.current()
            || elapsed < 0
            || elapsed >= i64::try_from(self.refresh.as_millis()).unwrap_or(i64::MAX)
    }

    /// Makes the worker run a pass now (after an edit or a sync round).
    pub fn wake(&self) {
        *lock(&self.woken) = true;
        self.wake.notify_all();
    }

    pub fn spawn_worker(self: &Arc<Self>) -> std::io::Result<JoinHandle<()>> {
        self.stop.store(false, Ordering::SeqCst);
        self.running.store(true, Ordering::SeqCst);
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("reminder-alarms".into())
            .spawn(move || me.worker_loop());
        if spawned.is_err() {
            self.running.store(false, Ordering::SeqCst);
        }
        self.publish();
        spawned
    }

    fn worker_loop(&self) {
        /// Marks the registrar paused when the thread ends, even by a panic.
        struct Running<'a>(&'a Registrar);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                self.0.running.store(false, Ordering::SeqCst);
                self.0.publish();
            }
        }
        let _running = Running(self);

        let mut due = true;
        while !self.stop.load(Ordering::SeqCst) {
            if due {
                let _ = self.register();
            }
            let mut woken = lock(&self.woken);
            if !*woken && !self.stop.load(Ordering::SeqCst) {
                woken = self
                    .wake
                    .wait_timeout(woken, self.poll)
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0;
            }
            let was_woken = std::mem::take(&mut *woken);
            drop(woken);
            due = was_woken || self.stale();
        }
    }

    /// Stops the worker after its current pass. Registered alarms stay.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::core::domain::{Item, ItemKind, TimeMode};
    use crate::core::recurrence::Recurrence;
    use crate::notify::plan::notification_id;
    use crate::notify::scheduler::NotificationState;
    use crate::notify::testing::{FakeAlarms, MovableZone};
    use crate::sync::clock::ManualClock;
    use chrono::{NaiveDate, TimeDelta, TimeZone};
    use chrono_tz::{America::New_York, Europe::Madrid, UTC};

    struct Rig {
        registrar: Arc<Registrar>,
        store: Arc<Mutex<Store>>,
        clock: Arc<ManualClock>,
        zone: Arc<MovableZone>,
        alarms: Arc<FakeAlarms>,
        events: Arc<Mutex<Vec<NotificationStatus>>>,
    }

    fn start() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 18, 10, 0, 0).unwrap()
    }

    impl Rig {
        fn new() -> Self {
            let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
            let clock = Arc::new(ManualClock::at(start().timestamp_millis()));
            let zone = MovableZone::new(UTC);
            let alarms = FakeAlarms::new(store.clone());
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink = events.clone();
            let registrar = Registrar::new(RegistrarConfig {
                store: store.clone(),
                alarms: alarms.clone(),
                zone: zone.clone(),
                clock: clock.clone(),
                window: Window {
                    horizon: TimeDelta::days(3),
                    max: 50,
                },
                poll: Duration::from_millis(10),
                refresh: Duration::from_secs(3600),
                on_status: Box::new(move |status| sink.lock().unwrap().push(status.clone())),
            });
            Self {
                registrar,
                store,
                clock,
                zone,
                alarms,
                events,
            }
        }

        fn add(&self, title: &str, at: DateTime<Utc>, daily: bool, mode: TimeMode) -> Item {
            let mut item = Item::new(ItemKind::Reminder, title, at, UTC, mode).unwrap();
            if daily {
                item.recurrence = Some(Recurrence::daily());
            }
            self.store.lock().unwrap().create_item(&item).unwrap()
        }

        fn at(&self) -> Vec<(String, DateTime<Utc>)> {
            self.alarms
                .alarms()
                .into_iter()
                .map(|a| (a.title, a.at))
                .collect()
        }
    }

    fn utc(d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, d, h, 0, 0).unwrap()
    }

    fn nov(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, d).unwrap()
    }

    #[test]
    fn registers_the_upcoming_occurrences_with_their_text_and_ids() {
        let rig = Rig::new();
        let pills = rig.add("Pills", utc(1, 8), true, TimeMode::Fixed);
        rig.add("Past", utc(18, 9), false, TimeMode::Fixed);

        assert_eq!(rig.registrar.register().unwrap(), Some(utc(19, 8)));
        assert_eq!(
            rig.alarms.alarms(),
            (19..=21)
                .map(|d| Alarm {
                    id: notification_id(pills.id, nov(d)),
                    at: utc(d, 8),
                    title: "Pills".into(),
                    body: "Due at 08:00".into(),
                })
                .collect::<Vec<_>>()
        );
        assert!(!rig.alarms.store_was_locked_while_called());
    }

    #[test]
    fn re_registering_cancels_what_is_no_longer_due_and_keeps_the_rest() {
        let rig = Rig::new();
        let pills = rig.add("Pills", utc(1, 8), true, TimeMode::Fixed);
        let call = rig.add("Call", utc(19, 12), false, TimeMode::Fixed);
        rig.registrar.register().unwrap();
        assert_eq!(rig.alarms.alarms().len(), 4);

        {
            let mut store = rig.store.lock().unwrap();
            store
                .set_occurrence_completed(pills.id, nov(20), true)
                .unwrap();
            store.soft_delete_item(call.id).unwrap();
        }
        rig.registrar.register().unwrap();
        assert_eq!(
            rig.at(),
            vec![("Pills".into(), utc(19, 8)), ("Pills".into(), utc(21, 8))]
        );
        let mut cancelled = rig.alarms.cancelled.lock().unwrap().clone();
        cancelled.sort();
        let mut expected = vec![
            notification_id(pills.id, nov(20)),
            notification_id(call.id, nov(19)),
        ];
        expected.sort();
        assert_eq!(cancelled, expected);

        // A completed item cancels everything it had.
        let mut item = rig
            .store
            .lock()
            .unwrap()
            .get_item(pills.id)
            .unwrap()
            .unwrap();
        item.completed = true;
        rig.store.lock().unwrap().update_item(&item).unwrap();
        assert_eq!(rig.registrar.register().unwrap(), None);
        assert!(rig.alarms.alarms().is_empty());
    }

    #[test]
    fn permission_denied_is_reported_and_alarms_stay_registered() {
        let rig = Rig::new();
        *rig.alarms.permission.lock().unwrap() = Permission::Denied;
        rig.add("Pills", utc(1, 8), true, TimeMode::Fixed);
        let worker = rig.registrar.spawn_worker().unwrap();
        wait_until(|| rig.registrar.status().state == NotificationState::PermissionDenied);
        // Registered anyway, so they show once the user allows notifications.
        assert_eq!(rig.alarms.alarms().len(), 3);
        rig.registrar.shutdown();
        worker.join().unwrap();
    }

    #[test]
    fn a_platform_failure_is_reported_and_retried_on_the_next_pass() {
        let rig = Rig::new();
        rig.add("Pills", utc(1, 8), true, TimeMode::Fixed);
        *rig.alarms.fail.lock().unwrap() = Some("alarm service down".into());
        assert!(rig.registrar.register().is_err());
        let status = rig.registrar.status();
        assert!(status.message.unwrap().contains("could not be registered"));

        *rig.alarms.fail.lock().unwrap() = None;
        rig.registrar.register().unwrap();
        assert_eq!(rig.registrar.status().message, None);
        assert_eq!(rig.alarms.alarms().len(), 3);
    }

    #[test]
    fn status_is_paused_until_the_worker_runs_and_after_it_stops() {
        let rig = Rig::new();
        rig.add("Pills", utc(1, 8), true, TimeMode::Fixed);
        assert_eq!(rig.registrar.status(), NotificationStatus::paused());

        let worker = rig.registrar.spawn_worker().unwrap();
        wait_until(|| rig.registrar.status().next_at.is_some());
        assert_eq!(
            rig.registrar.status(),
            NotificationStatus {
                state: NotificationState::Running,
                next_at: Some("2026-11-19T08:00:00Z".into()),
                message: None,
            }
        );
        rig.registrar.shutdown();
        worker.join().unwrap();
        assert_eq!(rig.registrar.status().state, NotificationState::Paused);
        let events = rig.events.lock().unwrap().clone();
        assert_eq!(events.last().unwrap().state, NotificationState::Paused);
    }

    #[test]
    fn the_worker_re_registers_after_a_wake() {
        let rig = Rig::new();
        let worker = rig.registrar.spawn_worker().unwrap();
        wait_until(|| rig.registrar.status().state == NotificationState::Running);
        assert!(rig.alarms.alarms().is_empty());

        rig.add("Edited", utc(19, 9), false, TimeMode::Fixed);
        rig.registrar.wake();
        wait_until(|| rig.alarms.alarms().len() == 1);
        rig.registrar.shutdown();
        worker.join().unwrap();
    }

    #[test]
    fn the_worker_re_registers_floating_items_after_a_zone_change() {
        let rig = Rig::new();
        rig.add("Floating", utc(1, 8), true, TimeMode::Floating);
        rig.add("Fixed", utc(1, 8), true, TimeMode::Fixed);
        let worker = rig.registrar.spawn_worker().unwrap();
        wait_until(|| rig.alarms.alarms().len() == 6);

        // No wake-up: the worker notices the new zone by itself.
        rig.zone.set(New_York);
        wait_until(|| rig.at().contains(&("Floating".into(), utc(19, 13))));
        let at = rig.at();
        assert!(at.contains(&("Fixed".into(), utc(19, 8))));
        assert!(!at.contains(&("Floating".into(), utc(19, 8))));
        // Same occurrences, same ids: replaced, not duplicated.
        assert_eq!(at.len(), 6);
        rig.registrar.shutdown();
        worker.join().unwrap();
        let _ = Madrid;
    }

    #[test]
    fn the_worker_refreshes_periodically_so_the_window_moves_forward() {
        let rig = Rig::new();
        rig.add("Pills", utc(1, 8), true, TimeMode::Fixed);
        let worker = rig.registrar.spawn_worker().unwrap();
        wait_until(|| rig.alarms.alarms().len() == 3);

        // Two days later (the app stayed open), without any edit.
        rig.clock.advance(TimeDelta::days(2).num_milliseconds());
        wait_until(|| rig.at().first().map(|(_, at)| *at) == Some(utc(21, 8)));
        assert_eq!(rig.at().last().unwrap().1, utc(23, 8));
        rig.registrar.shutdown();
        worker.join().unwrap();
    }

    fn wait_until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
