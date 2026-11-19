//! Test doubles for the notification ports.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrono_tz::Tz;

use super::alarms::{Alarm, Alarms};
use super::scheduler::{Notifier, Permission, ZoneSource};
use crate::core::store::Store;

/// Records what it shows, and whether `store` was locked meanwhile.
pub struct FakeNotifier {
    pub permission: Mutex<Permission>,
    pub shown: Mutex<Vec<(String, String)>>,
    store: Arc<Mutex<Store>>,
    store_locked_while_showing: AtomicBool,
}

impl FakeNotifier {
    pub fn new(store: Arc<Mutex<Store>>) -> Arc<Self> {
        Arc::new(Self {
            permission: Mutex::new(Permission::Granted),
            shown: Mutex::new(Vec::new()),
            store,
            store_locked_while_showing: AtomicBool::new(false),
        })
    }

    pub fn shown(&self) -> Vec<(String, String)> {
        self.shown.lock().unwrap().clone()
    }

    pub fn store_was_locked_while_showing(&self) -> bool {
        self.store_locked_while_showing.load(Ordering::SeqCst)
    }
}

impl Notifier for FakeNotifier {
    fn permission(&self) -> Permission {
        *self.permission.lock().unwrap()
    }

    fn show(&self, title: &str, body: &str) -> Result<(), String> {
        if self.store.try_lock().is_err() {
            self.store_locked_while_showing
                .store(true, Ordering::SeqCst);
        }
        self.shown.lock().unwrap().push((title.into(), body.into()));
        Ok(())
    }
}

/// A platform alarm scheduler in memory: what is registered, by id.
pub struct FakeAlarms {
    pub permission: Mutex<Permission>,
    pub registered: Mutex<BTreeMap<i32, Alarm>>,
    /// Ids passed to `cancel`, in order.
    pub cancelled: Mutex<Vec<i32>>,
    /// When set, every call fails with this message.
    pub fail: Mutex<Option<String>>,
    store: Arc<Mutex<Store>>,
    store_locked_while_called: AtomicBool,
}

impl FakeAlarms {
    pub fn new(store: Arc<Mutex<Store>>) -> Arc<Self> {
        Arc::new(Self {
            permission: Mutex::new(Permission::Granted),
            registered: Mutex::new(BTreeMap::new()),
            cancelled: Mutex::new(Vec::new()),
            fail: Mutex::new(None),
            store,
            store_locked_while_called: AtomicBool::new(false),
        })
    }

    pub fn alarms(&self) -> Vec<Alarm> {
        let mut alarms: Vec<_> = self.registered.lock().unwrap().values().cloned().collect();
        alarms.sort_by_key(|a| (a.at, a.id));
        alarms
    }

    pub fn store_was_locked_while_called(&self) -> bool {
        self.store_locked_while_called.load(Ordering::SeqCst)
    }

    fn enter(&self) -> Result<(), String> {
        if self.store.try_lock().is_err() {
            self.store_locked_while_called.store(true, Ordering::SeqCst);
        }
        match self.fail.lock().unwrap().clone() {
            Some(message) => Err(message),
            None => Ok(()),
        }
    }
}

impl Alarms for FakeAlarms {
    fn permission(&self) -> Permission {
        *self.permission.lock().unwrap()
    }

    fn pending(&self) -> Result<Vec<i32>, String> {
        self.enter()?;
        Ok(self.registered.lock().unwrap().keys().copied().collect())
    }

    fn schedule(&self, alarms: &[Alarm]) -> Result<(), String> {
        self.enter()?;
        let mut registered = self.registered.lock().unwrap();
        for alarm in alarms {
            registered.insert(alarm.id, alarm.clone());
        }
        Ok(())
    }

    fn cancel(&self, ids: &[i32]) -> Result<(), String> {
        self.enter()?;
        let mut registered = self.registered.lock().unwrap();
        for id in ids {
            registered.remove(id);
        }
        self.cancelled.lock().unwrap().extend_from_slice(ids);
        Ok(())
    }
}

/// A device zone that tests can change.
pub struct MovableZone(pub Mutex<Tz>);

impl MovableZone {
    pub fn new(tz: Tz) -> Arc<Self> {
        Arc::new(Self(Mutex::new(tz)))
    }

    pub fn set(&self, tz: Tz) {
        *self.0.lock().unwrap() = tz;
    }
}

impl ZoneSource for MovableZone {
    fn current(&self) -> Tz {
        *self.0.lock().unwrap()
    }
}
