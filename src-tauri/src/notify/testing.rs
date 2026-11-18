//! Test doubles for the notification ports.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::scheduler::{Notifier, Permission};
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
