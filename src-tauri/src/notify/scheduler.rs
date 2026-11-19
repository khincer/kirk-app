//! The reminder scheduler: one worker thread that runs the pure core
//! ([`super::plan`]) against the store and shows what is due.
//!
//! - It sleeps until the next occurrence, at most `max_sleep` (so clock and
//!   time zone changes are picked up), or until [`Scheduler::wake`] is
//!   called (after a local edit or a sync round).
//! - Each pass records what it fired and its own time in one store
//!   transaction, then shows the notifications with the store lock released.
//!   Recording first means a crash can drop a notification but never repeat
//!   one.
//! - The status is "paused" whenever the worker thread is not running.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;
use serde::Serialize;

use super::plan::{self, Occurrence, Policy};
use crate::core::store::Store;
use crate::sync::{Clock, StoreAccess, SyncResult};

/// Whether this device lets the app show notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    /// The platform has no notification support.
    Unsupported,
}

/// Port: shows a notification right away.
pub trait Notifier: Send + Sync {
    fn permission(&self) -> Permission;
    fn show(&self, title: &str, body: &str) -> Result<(), String>;
}

/// Port: the device's current time zone.
pub trait ZoneSource: Send + Sync {
    fn current(&self) -> Tz;
}

/// The operating system's zone; UTC if it cannot be read.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemZone;

impl ZoneSource for SystemZone {
    fn current(&self) -> Tz {
        iana_time_zone::get_timezone()
            .ok()
            .and_then(|name| name.parse().ok())
            .unwrap_or(Tz::UTC)
    }
}

/// Always the same zone (tests).
#[derive(Debug, Clone, Copy)]
pub struct FixedZone(pub Tz);

impl ZoneSource for FixedZone {
    fn current(&self) -> Tz {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationState {
    Running,
    /// The scheduler thread is not running: reminders will not fire.
    Paused,
    PermissionDenied,
    Unsupported,
}

/// Payload of the `notification-status` event and `get_notification_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationStatus {
    pub state: NotificationState,
    /// RFC 3339 instant of the next reminder or event.
    pub next_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl NotificationStatus {
    pub fn paused() -> Self {
        Self {
            state: NotificationState::Paused,
            next_at: None,
            message: None,
        }
    }
}

pub type StatusSink = Box<dyn Fn(&NotificationStatus) + Send + Sync>;

pub struct SchedulerConfig {
    pub store: Arc<Mutex<Store>>,
    pub notifier: Arc<dyn Notifier>,
    pub zone: Arc<dyn ZoneSource>,
    pub clock: Arc<dyn Clock>,
    pub policy: Policy,
    /// Longest sleep between passes.
    pub max_sleep: Duration,
    /// Receives every status change (the Tauri `notification-status` event).
    pub on_status: StatusSink,
}

impl SchedulerConfig {
    pub const DEFAULT_MAX_SLEEP: Duration = Duration::from_secs(60);
}

#[derive(Debug, Clone)]
struct Inner {
    next_at: Option<DateTime<Utc>>,
    permission: Permission,
    message: Option<String>,
}

pub struct Scheduler {
    store: Arc<Mutex<Store>>,
    notifier: Arc<dyn Notifier>,
    zone: Arc<dyn ZoneSource>,
    clock: Arc<dyn Clock>,
    policy: Policy,
    max_sleep: Duration,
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

const READ_FAILED: &str = "Reminders could not be read on this device. Daymark will try again.";

impl Scheduler {
    pub fn new(config: SchedulerConfig) -> Arc<Self> {
        Arc::new(Self {
            store: config.store,
            notifier: config.notifier,
            zone: config.zone,
            clock: config.clock,
            policy: config.policy,
            max_sleep: config.max_sleep,
            on_status: config.on_status,
            inner: Mutex::new(Inner {
                next_at: None,
                permission: Permission::Granted,
                message: None,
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

    /// One pass: fires what is due and returns the next occurrence.
    pub fn tick(&self) -> SyncResult<Option<DateTime<Utc>>> {
        let result = self.pass();
        {
            let mut inner = lock(&self.inner);
            match &result {
                Ok(next_at) => {
                    inner.next_at = *next_at;
                    inner.message = None;
                }
                Err(err) => {
                    eprintln!("reminder scheduler: {err}");
                    inner.message = Some(READ_FAILED.into());
                }
            }
        }
        self.publish();
        result
    }

    fn pass(&self) -> SyncResult<Option<DateTime<Utc>>> {
        let now = self.now();
        let tz = self.zone.current();
        let policy = self.policy;
        let (items, last_run, fired, done) = self.store.with_store(|store| {
            Ok((
                store.list_items()?,
                store.notify_last_run()?,
                store.fired_since(now - policy.lookback)?,
                store.completed_occurrences()?,
            ))
        })?;
        let fired: HashSet<Occurrence> = fired
            .into_iter()
            .map(|(item_id, at)| Occurrence { item_id, at })
            .collect();

        let plan = plan::plan(&items, now, tz, last_run, &fired, &done, &policy);

        let record: Vec<_> = plan.fired.iter().map(|o| (o.item_id, o.at)).collect();
        self.store
            .with_store(|store| store.record_notify_run(&record, now, policy.prune_before(now)))?;

        // The store lock is released: showing a notification may be slow.
        let permission = self.notifier.permission();
        lock(&self.inner).permission = permission;
        if permission == Permission::Granted {
            for notice in &plan.notices {
                let (title, body) = plan::render(notice, tz);
                if let Err(err) = self.notifier.show(&title, &body) {
                    eprintln!("could not show a notification: {err}");
                }
            }
        }
        Ok(plan.next_at)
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
            .name("reminders".into())
            .spawn(move || me.worker_loop());
        if spawned.is_err() {
            self.running.store(false, Ordering::SeqCst);
        }
        self.publish();
        spawned
    }

    fn worker_loop(&self) {
        /// Marks the scheduler paused when the thread ends, even by a panic.
        struct Running<'a>(&'a Scheduler);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                self.0.running.store(false, Ordering::SeqCst);
                self.0.publish();
            }
        }
        let _running = Running(self);

        while !self.stop.load(Ordering::SeqCst) {
            let next_at = self.tick().ok().flatten();
            let wait = match next_at {
                Some(at) => {
                    let ms = (at.timestamp_millis() - self.clock.now_ms()).max(1);
                    Duration::from_millis(ms as u64).min(self.max_sleep)
                }
                None => self.max_sleep,
            };
            let mut woken = lock(&self.woken);
            if !*woken && !self.stop.load(Ordering::SeqCst) {
                woken = self
                    .wake
                    .wait_timeout(woken, wait)
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0;
            }
            *woken = false;
        }
    }

    /// Stops the worker after its current pass.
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
    use crate::notify::testing::FakeNotifier;
    use crate::sync::clock::ManualClock;
    use chrono::{TimeDelta, TimeZone};
    use chrono_tz::UTC;

    struct Rig {
        scheduler: Arc<Scheduler>,
        store: Arc<Mutex<Store>>,
        clock: Arc<ManualClock>,
        notifier: Arc<FakeNotifier>,
        events: Arc<Mutex<Vec<NotificationStatus>>>,
    }

    impl Rig {
        fn new() -> Self {
            let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
            let clock = Arc::new(ManualClock::at(start().timestamp_millis()));
            let notifier = FakeNotifier::new(store.clone());
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink = events.clone();
            let scheduler = Scheduler::new(SchedulerConfig {
                store: store.clone(),
                notifier: notifier.clone(),
                zone: Arc::new(FixedZone(UTC)),
                clock: clock.clone(),
                policy: Policy::default(),
                max_sleep: Duration::from_millis(20),
                on_status: Box::new(move |status| lock(&sink).push(status.clone())),
            });
            Self {
                scheduler,
                store,
                clock,
                notifier,
                events,
            }
        }

        fn add(&self, title: &str, at: DateTime<Utc>, recurrence: Option<Recurrence>) -> Item {
            let mut item = Item::new(ItemKind::Reminder, title, at, UTC, TimeMode::Fixed).unwrap();
            item.recurrence = recurrence;
            lock(&self.store).create_item(&item).unwrap()
        }

        fn advance(&self, delta: TimeDelta) {
            self.clock.advance(delta.num_milliseconds());
        }

        fn shown(&self) -> Vec<(String, String)> {
            self.notifier.shown()
        }
    }

    fn start() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap()
    }

    #[test]
    fn fires_a_due_reminder_exactly_once() {
        let rig = Rig::new();
        rig.add("Call mom", start() + TimeDelta::minutes(1), None);

        // First run on this device: nothing yet, but the next instant is known.
        assert_eq!(
            rig.scheduler.tick().unwrap(),
            Some(start() + TimeDelta::minutes(1))
        );
        assert!(rig.shown().is_empty());

        rig.advance(TimeDelta::minutes(1));
        assert_eq!(rig.scheduler.tick().unwrap(), None);
        assert_eq!(
            rig.shown(),
            vec![("Call mom".into(), "Due at 08:01".into())]
        );

        rig.advance(TimeDelta::seconds(30));
        rig.scheduler.tick().unwrap();
        assert_eq!(rig.shown().len(), 1);
        assert!(!rig.notifier.store_was_locked_while_showing());
    }

    #[test]
    fn an_occurrence_marked_done_ahead_of_time_does_not_fire() {
        let rig = Rig::new();
        let pills = rig.add(
            "Pills",
            start() + TimeDelta::minutes(1),
            Some(Recurrence::daily()),
        );
        rig.scheduler.tick().unwrap();
        lock(&rig.store)
            .set_occurrence_completed(pills.id, start().date_naive(), true)
            .unwrap();

        rig.advance(TimeDelta::minutes(1));
        // Already done today: the next reminder is tomorrow's.
        assert_eq!(
            rig.scheduler.tick().unwrap(),
            Some(start() + TimeDelta::days(1) + TimeDelta::minutes(1))
        );
        assert!(rig.shown().is_empty());
    }

    #[test]
    fn a_fired_occurrence_is_not_repeated_after_a_restart() {
        let rig = Rig::new();
        rig.add("Call mom", start() + TimeDelta::minutes(1), None);
        rig.scheduler.tick().unwrap();
        rig.advance(TimeDelta::minutes(1));
        rig.scheduler.tick().unwrap();

        // Same store, new scheduler, and the clock went back a bit.
        let again = Scheduler::new(SchedulerConfig {
            store: rig.store.clone(),
            notifier: rig.notifier.clone(),
            zone: Arc::new(FixedZone(UTC)),
            clock: Arc::new(ManualClock::at(
                (start() + TimeDelta::seconds(30)).timestamp_millis(),
            )),
            policy: Policy::default(),
            max_sleep: Duration::from_millis(20),
            on_status: Box::new(|_| {}),
        });
        again.tick().unwrap();
        rig.advance(TimeDelta::minutes(5));
        rig.scheduler.tick().unwrap();
        assert_eq!(rig.shown().len(), 1);
    }

    #[test]
    fn reminders_missed_while_not_running_are_summarized_on_start() {
        let rig = Rig::new();
        rig.add(
            "Pills",
            start() - TimeDelta::days(20),
            Some(Recurrence::daily()),
        );
        // The app last ran 10 days ago.
        lock(&rig.store)
            .record_notify_run(
                &[],
                start() - TimeDelta::days(10),
                start() - TimeDelta::days(30),
            )
            .unwrap();

        rig.scheduler.tick().unwrap();
        // The lookback reaches back 7 days (exclusive): 08:00 today is on
        // time, the 6 earlier days are summarized.
        assert_eq!(
            rig.shown(),
            vec![
                (
                    "You missed 6 reminders".into(),
                    "They came due while daymark was not running. Open daymark to review them."
                        .into()
                ),
                ("Pills".into(), "Due at 08:00".into()),
            ]
        );
    }

    #[test]
    fn a_new_install_does_not_fire_history() {
        let rig = Rig::new();
        rig.add("Old", start() - TimeDelta::hours(2), None);
        rig.scheduler.tick().unwrap();
        assert!(rig.shown().is_empty());
        assert_eq!(lock(&rig.store).notify_last_run().unwrap(), Some(start()));
    }

    #[test]
    fn after_a_wipe_history_is_not_fired_again() {
        let rig = Rig::new();
        rig.scheduler.tick().unwrap();
        lock(&rig.store).wipe_all().unwrap();
        // Another account's data arrives with past items.
        rig.add("Theirs", start() - TimeDelta::hours(1), None);
        rig.advance(TimeDelta::minutes(1));
        rig.scheduler.tick().unwrap();
        assert!(rig.shown().is_empty());
    }

    #[test]
    fn permission_denied_shows_nothing_and_says_so() {
        let rig = Rig::new();
        *lock(&rig.notifier.permission) = Permission::Denied;
        rig.add("Hidden", start() + TimeDelta::minutes(1), None);
        rig.scheduler.tick().unwrap();
        rig.advance(TimeDelta::minutes(1));
        rig.scheduler.tick().unwrap();
        assert!(rig.shown().is_empty());

        let worker = rig.scheduler.spawn_worker().unwrap();
        assert_eq!(
            rig.scheduler.status().state,
            NotificationState::PermissionDenied
        );
        rig.scheduler.shutdown();
        worker.join().unwrap();
    }

    #[test]
    fn status_is_paused_until_the_worker_runs_and_after_it_stops() {
        let rig = Rig::new();
        rig.add("Next", start() + TimeDelta::hours(1), None);
        assert_eq!(rig.scheduler.status(), NotificationStatus::paused());

        let worker = rig.scheduler.spawn_worker().unwrap();
        wait_until(|| rig.scheduler.status().next_at.is_some());
        assert_eq!(
            rig.scheduler.status(),
            NotificationStatus {
                state: NotificationState::Running,
                next_at: Some("2026-11-18T09:00:00Z".into()),
                message: None,
            }
        );

        rig.scheduler.shutdown();
        worker.join().unwrap();
        assert_eq!(rig.scheduler.status().state, NotificationState::Paused);
        let events = lock(&rig.events).clone();
        assert_eq!(events.last().unwrap().state, NotificationState::Paused);
        assert!(events.iter().any(|e| e.state == NotificationState::Running));
    }

    #[test]
    fn the_worker_fires_when_woken_after_an_edit() {
        let rig = Rig::new();
        let worker = rig.scheduler.spawn_worker().unwrap();
        wait_until(|| lock(&rig.store).notify_last_run().unwrap().is_some());

        rig.add("Edited", start() + TimeDelta::seconds(30), None);
        rig.scheduler.wake();
        wait_until(|| rig.scheduler.status().next_at.is_some());
        rig.advance(TimeDelta::minutes(1));
        rig.scheduler.wake();
        wait_until(|| !rig.shown().is_empty());

        rig.scheduler.shutdown();
        worker.join().unwrap();
        assert_eq!(rig.shown(), vec![("Edited".into(), "Due at 08:00".into())]);
    }

    fn wait_until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
