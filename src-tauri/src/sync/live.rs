//! Live sync: owns the session, the sync cadence and the sync status.
//!
//! Threads and locks:
//! - One worker thread ([`LiveSync::spawn_worker`]) sleeps on a condvar
//!   until the [`Schedule`] says a round is due, then runs it.
//! - `round` serializes rounds, sign-in store claims and sign-out wipes, so
//!   a wipe never races a round that is applying pulled data. "Sync now"
//!   and "sync, then sign out" run their round on the caller's thread under
//!   the same lock.
//! - The store mutex is taken only around each store read or write
//!   ([`SyncEngine::sync_with`]), never across HTTP, so UI commands are not
//!   blocked by a slow network.
//! - Lock order: `round` → `store` / `schedule` / `status` (the last three
//!   are never nested).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::{SecondsFormat, TimeZone, Utc};
use serde::Serialize;

use super::authed::{AuthedTransport, TokenTransport};
use super::clock::Clock;
use super::engine::{StoreAccess, SyncEngine};
use super::schedule::{Cadence, RoundOutcome, Schedule};
use super::session::{Identity, SessionManager};
use super::{SyncError, SyncResult};
use crate::core::store::{Store, StoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    Idle,
    Syncing,
    Offline,
    Error,
    SignedOut,
    NotConfigured,
}

/// Payload of the `sync-status` event and `get_sync_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub state: SyncState,
    /// RFC 3339 time of the last completed round.
    pub last_synced_at: Option<String>,
    /// Records with changes not on the server yet.
    pub pending_count: u64,
    pub conflict_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl SyncStatus {
    pub fn of(state: SyncState) -> Self {
        Self {
            state,
            last_synced_at: None,
            pending_count: 0,
            conflict_count: 0,
            message: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignOutMode {
    /// Push pending changes first; refuse to sign out if any remain.
    SyncFirst,
    /// Drop pending changes.
    Discard,
}

#[derive(Debug, thiserror::Error)]
pub enum SignOutError {
    /// "Sync first" could not push everything; nothing was wiped.
    #[error("{pending} changes have not synced yet")]
    Unsynced { pending: u64, status: SyncStatus },
    #[error(transparent)]
    Sync(#[from] SyncError),
}

pub type Connect = Box<dyn Fn() -> SyncResult<Box<dyn TokenTransport>> + Send + Sync>;
pub type StatusSink = Box<dyn Fn(&SyncStatus) + Send + Sync>;

pub struct LiveSyncConfig {
    pub store: Arc<Mutex<Store>>,
    pub session: Arc<SessionManager>,
    /// Opens a data API connection (no token yet).
    pub connect: Connect,
    pub clock: Arc<dyn Clock>,
    pub cadence: Cadence,
    pub engine: SyncEngine,
    /// Creates default records after an account's first successful sync
    /// (so they are only added when the server had none); returns how many.
    pub seed: fn(&mut Store) -> StoreResult<usize>,
    /// Receives every status change (the Tauri `sync-status` event).
    pub on_status: StatusSink,
}

pub struct LiveSync {
    store: Arc<Mutex<Store>>,
    session: Arc<SessionManager>,
    connect: Connect,
    clock: Arc<dyn Clock>,
    engine: SyncEngine,
    seed: fn(&mut Store) -> StoreResult<usize>,
    on_status: StatusSink,
    round: Mutex<()>,
    schedule: Mutex<Schedule>,
    wake: Condvar,
    status: Mutex<SyncStatus>,
    stop: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const SESSION_ENDED: &str = "Your session ended. Sign in again to keep syncing.";

impl LiveSync {
    pub fn new(config: LiveSyncConfig) -> Arc<Self> {
        Arc::new(Self {
            store: config.store,
            session: config.session,
            connect: config.connect,
            clock: config.clock,
            engine: config.engine,
            seed: config.seed,
            on_status: config.on_status,
            round: Mutex::new(()),
            schedule: Mutex::new(Schedule::new(config.cadence)),
            wake: Condvar::new(),
            status: Mutex::new(SyncStatus::of(SyncState::SignedOut)),
            stop: AtomicBool::new(false),
        })
    }

    pub fn session(&self) -> &SessionManager {
        &self.session
    }

    pub fn status(&self) -> SyncStatus {
        lock(&self.status).clone()
    }

    /// App start: picks up the stored session without a network call and
    /// schedules the first round, which refreshes the token if needed.
    pub fn start(&self) -> SyncResult<Option<Identity>> {
        let identity = self.session.load_cached()?;
        match &identity {
            Some(identity) => self.signed_in(identity)?,
            None => self.publish(SyncState::SignedOut, None),
        }
        Ok(identity)
    }

    pub fn sign_in(&self, email: &str, password: &str) -> SyncResult<Identity> {
        let identity = self.session.sign_in(email, password)?;
        self.signed_in(&identity)?;
        Ok(identity)
    }

    /// Creates the account and signs in.
    pub fn sign_up(&self, email: &str, password: &str) -> SyncResult<Identity> {
        let identity = self.session.sign_up(email, password)?;
        self.signed_in(&identity)?;
        Ok(identity)
    }

    fn signed_in(&self, identity: &Identity) -> SyncResult<()> {
        self.claim_store(identity)?;
        lock(&self.schedule).activate();
        self.publish(SyncState::Idle, None);
        self.wake.notify_all();
        Ok(())
    }

    /// Per-user isolation: local data of another account is wiped before
    /// this account uses the store.
    fn claim_store(&self, identity: &Identity) -> SyncResult<()> {
        let _round = lock(&self.round);
        self.store.with_store(|store| {
            match store.owner_user_id()? {
                Some(owner) if owner == identity.user_id => return Ok(()),
                Some(_) => store.wipe_all()?,
                None => {}
            }
            store.set_owner_user_id(identity.user_id)
        })
    }

    /// A local mutation happened: sync after the debounce.
    pub fn local_edit(&self) {
        lock(&self.schedule).local_edit(self.clock.now_ms());
        self.wake.notify_all();
        let SyncStatus { state, message, .. } = self.status();
        self.publish(state, message);
    }

    /// Runs a round now on the caller's thread and returns the result.
    pub fn sync_now(&self) -> SyncStatus {
        lock(&self.schedule).request_now();
        self.run_round();
        self.status()
    }

    pub fn run_round(&self) -> RoundOutcome {
        let _round = lock(&self.round);
        self.round_locked()
    }

    fn round_locked(&self) -> RoundOutcome {
        if self.session.identity().is_none() {
            lock(&self.schedule).deactivate();
            self.publish(SyncState::SignedOut, None);
            return RoundOutcome::Skipped;
        }
        lock(&self.schedule).begin();
        self.publish(SyncState::Syncing, None);

        let (outcome, state, message) = match self.sync_pass() {
            Ok(()) => (RoundOutcome::Success, SyncState::Idle, None),
            Err(err) if err.is_network() => (RoundOutcome::Offline, SyncState::Offline, None),
            Err(_) if self.session.identity().is_none() => {
                lock(&self.schedule).deactivate();
                (
                    RoundOutcome::Skipped,
                    SyncState::SignedOut,
                    Some(SESSION_ENDED.to_owned()),
                )
            }
            Err(err) => (RoundOutcome::Failed, SyncState::Error, Some(describe(&err))),
        };
        lock(&self.schedule).finish(self.clock.now_ms(), outcome);
        self.publish(state, message);
        self.wake.notify_all();
        outcome
    }

    fn sync_pass(&self) -> SyncResult<()> {
        let transport = AuthedTransport::new((self.connect)()?, &self.session);
        self.engine.sync_with(&*self.store, &transport)?;
        let seed = self.seed;
        let seeded = self.store.with_store(|store| {
            if store.defaults_seeded()? {
                return Ok(0);
            }
            let created = seed(store)?;
            store.mark_defaults_seeded()?;
            Ok(created)
        })?;
        if seeded > 0 {
            self.engine.sync_with(&*self.store, &transport)?;
        }
        let now = iso(self.clock.now_ms());
        self.store
            .with_store(|store| store.set_last_synced_at(&now))
    }

    /// Records with changes not on the server yet.
    pub fn pending_changes(&self) -> SyncResult<u64> {
        self.store.with_store(|store| store.pending_record_count())
    }

    /// Signs out and wipes local data and the stored session. With
    /// [`SignOutMode::SyncFirst`] a round runs first and nothing is wiped
    /// unless every change reached the server.
    pub fn sign_out(&self, mode: SignOutMode) -> Result<(), SignOutError> {
        let _round = lock(&self.round);
        if mode == SignOutMode::SyncFirst {
            if self.session.identity().is_some() {
                self.round_locked();
            }
            let pending = self.pending_changes()?;
            if pending > 0 {
                return Err(SignOutError::Unsynced {
                    pending,
                    status: self.status(),
                });
            }
        }
        lock(&self.schedule).deactivate();
        let wiped = self.store.with_store(|store| store.wipe_all());
        let signed_out = self.session.sign_out();
        self.publish(SyncState::SignedOut, None);
        wiped?;
        signed_out?;
        Ok(())
    }

    fn publish(&self, state: SyncState, message: Option<String>) {
        let counts = self.store.with_store(|store| {
            Ok((
                store.pending_record_count()?,
                store.conflict_count()?,
                store.last_synced_at()?,
            ))
        });
        let status = {
            let mut status = lock(&self.status);
            status.state = state;
            status.message = message;
            if let Ok((pending, conflicts, last_synced_at)) = counts {
                status.pending_count = pending;
                status.conflict_count = conflicts;
                status.last_synced_at = last_synced_at;
            }
            status.clone()
        };
        (self.on_status)(&status);
    }

    pub fn spawn_worker(self: &Arc<Self>) -> JoinHandle<()> {
        let me = self.clone();
        std::thread::Builder::new()
            .name("live-sync".into())
            .spawn(move || me.worker_loop())
            .expect("failed to start the sync thread")
    }

    fn worker_loop(&self) {
        loop {
            {
                let mut schedule = lock(&self.schedule);
                loop {
                    if self.stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let now = self.clock.now_ms();
                    schedule = match schedule.due_at() {
                        Some(at) if at <= now => break,
                        Some(at) => {
                            let wait = Duration::from_millis((at - now) as u64);
                            self.wake
                                .wait_timeout(schedule, wait)
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .0
                        }
                        None => self
                            .wake
                            .wait(schedule)
                            .unwrap_or_else(|poisoned| poisoned.into_inner()),
                    };
                }
            }
            self.run_round();
        }
    }

    /// Stops the worker after its current round.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _schedule = lock(&self.schedule);
        self.wake.notify_all();
    }
}

fn iso(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// A short explanation for the UI; technical detail stays in the logs.
fn describe(err: &SyncError) -> String {
    match err {
        SyncError::Server { status: 429, .. } => {
            "The sync server is busy. Daymark will try again shortly.".into()
        }
        SyncError::Server { .. } => {
            "The sync server ran into a problem. Daymark will try again shortly.".into()
        }
        SyncError::Store(_) | SyncError::StoreUnavailable => {
            "Changes on this device could not be read for syncing.".into()
        }
        SyncError::Secrets(_) => "Your sign-in could not be saved on this device.".into(),
        SyncError::Auth { .. } => "The server refused this account's changes.".into(),
        SyncError::Protocol(_) | SyncError::Http { .. } => {
            "The sync server sent an unexpected reply. Daymark will try again shortly.".into()
        }
        SyncError::Network(_) | SyncError::NotSignedIn => err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::commands::seed_default_categories;
    use crate::core::domain::{Item, ItemKind, TimeMode};
    use crate::sync::clock::{ManualClock, SystemClock};
    use crate::sync::secrets::{MemorySecretStore, SecretStore};
    use crate::sync::testing::{FakeAuth, FakeServer};

    const EMAIL: &str = "me@example.com";
    const PASSWORD: &str = "correct horse";

    struct Device {
        live: Arc<LiveSync>,
        store: Arc<Mutex<Store>>,
        secrets: Arc<MemorySecretStore>,
        events: Arc<Mutex<Vec<SyncStatus>>>,
    }

    struct World {
        clock: Arc<dyn Clock>,
        auth: Arc<FakeAuth>,
        server: Arc<FakeServer>,
    }

    impl World {
        fn new(clock: Arc<dyn Clock>) -> Self {
            let auth = Arc::new(FakeAuth::new(clock.clone()));
            auth.add_user(EMAIL, PASSWORD);
            let server = FakeServer::new(auth.clone());
            Self {
                clock,
                auth,
                server,
            }
        }

        fn manual() -> Self {
            Self::new(Arc::new(ManualClock::at(1_800_000_000_000)))
        }

        fn device(&self, cadence: Cadence) -> Device {
            self.device_with(Arc::new(MemorySecretStore::new()), cadence)
        }

        fn device_with(&self, secrets: Arc<MemorySecretStore>, cadence: Cadence) -> Device {
            let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
            let session = Arc::new(SessionManager::new(
                self.auth.clone(),
                secrets.clone(),
                self.clock.clone(),
            ));
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink = events.clone();
            let server = self.server.clone();
            let live = LiveSync::new(LiveSyncConfig {
                store: store.clone(),
                session,
                connect: Box::new(
                    move || Ok(Box::new(server.connect()) as Box<dyn TokenTransport>),
                ),
                clock: self.clock.clone(),
                cadence,
                engine: SyncEngine::default(),
                seed: seed_default_categories,
                on_status: Box::new(move |status| sink.lock().unwrap().push(status.clone())),
            });
            Device {
                live,
                store,
                secrets,
                events,
            }
        }
    }

    fn reminder(title: &str) -> Item {
        Item::new(
            ItemKind::Reminder,
            title,
            Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap(),
            chrono_tz::Europe::Madrid,
            TimeMode::Floating,
        )
        .unwrap()
    }

    impl Device {
        fn add(&self, title: &str) -> Item {
            let item = self
                .store
                .lock()
                .unwrap()
                .create_item(&reminder(title))
                .unwrap();
            self.live.local_edit();
            item
        }

        fn titles(&self) -> Vec<String> {
            let store = self.store.lock().unwrap();
            store
                .list_items()
                .unwrap()
                .into_iter()
                .map(|i| i.title)
                .collect()
        }

        fn states(&self) -> Vec<SyncState> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .map(|s| s.state)
                .collect()
        }
    }

    #[test]
    fn sign_in_claims_the_store_and_a_round_pushes_and_seeds() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        let identity = device.live.sign_in(EMAIL, PASSWORD).unwrap();
        assert_eq!(
            device.store.lock().unwrap().owner_user_id().unwrap(),
            Some(identity.user_id)
        );
        device.add("Call the bank");

        assert_eq!(device.live.run_round(), RoundOutcome::Success);

        let status = device.live.status();
        assert_eq!(status.state, SyncState::Idle);
        assert_eq!(status.pending_count, 0);
        assert!(status.last_synced_at.is_some());
        // Default categories were created after the first sync and pushed.
        assert_eq!(
            device
                .store
                .lock()
                .unwrap()
                .list_categories()
                .unwrap()
                .len(),
            5
        );
        assert!(world.server.rows_of(identity.user_id).row_count() > 0);
        assert!(
            device
                .states()
                .ends_with(&[SyncState::Syncing, SyncState::Idle])
        );
    }

    #[test]
    fn a_second_device_pulls_and_does_not_duplicate_defaults() {
        let world = World::manual();
        let first = world.device(Cadence::default());
        first.live.sign_in(EMAIL, PASSWORD).unwrap();
        first.add("Dentist");
        first.live.run_round();

        let second = world.device(Cadence::default());
        second.live.sign_in(EMAIL, PASSWORD).unwrap();
        second.live.run_round();

        assert_eq!(second.titles(), vec!["Dentist".to_owned()]);
        let store = second.store.lock().unwrap();
        assert_eq!(store.list_categories().unwrap().len(), 5);
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
    }

    #[test]
    fn offline_round_is_offline_not_an_error_and_keeps_changes() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        device.live.sign_in(EMAIL, PASSWORD).unwrap();
        device.add("Offline edit");
        world.server.set_offline(true);

        assert_eq!(device.live.run_round(), RoundOutcome::Offline);
        let status = device.live.status();
        assert_eq!(status.state, SyncState::Offline);
        assert_eq!(status.message, None);
        assert_eq!(status.pending_count, 1);

        world.server.set_offline(false);
        assert_eq!(device.live.sync_now().state, SyncState::Idle);
        assert_eq!(device.live.status().pending_count, 0);
    }

    #[test]
    fn offline_start_keeps_the_identity_and_syncs_once_back_online() {
        let world = World::manual();
        let secrets = Arc::new(MemorySecretStore::new());
        let earlier = world.device_with(secrets.clone(), Cadence::default());
        let identity = earlier.live.sign_in(EMAIL, PASSWORD).unwrap();
        // Token long expired and no network at the next start.
        let mut stored = secrets.load().unwrap().unwrap();
        stored.expires_at = Some(0);
        secrets.save(&stored).unwrap();
        world.auth.set_offline(true);

        let device = world.device_with(secrets.clone(), Cadence::default());
        assert_eq!(device.live.start().unwrap(), Some(identity.clone()));
        assert_eq!(device.live.run_round(), RoundOutcome::Offline);
        assert_eq!(device.live.status().state, SyncState::Offline);
        assert_eq!(device.live.session().identity(), Some(identity));

        world.auth.set_offline(false);
        assert_eq!(device.live.run_round(), RoundOutcome::Success);
    }

    #[test]
    fn a_rejected_session_signs_out_but_keeps_local_data() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        device.live.sign_in(EMAIL, PASSWORD).unwrap();
        device.add("Unsynced");
        world.auth.reject_all_access_tokens();
        world.auth.revoke_all_refresh_tokens();

        assert_eq!(device.live.run_round(), RoundOutcome::Skipped);
        let status = device.live.status();
        assert_eq!(status.state, SyncState::SignedOut);
        assert_eq!(status.message.as_deref(), Some(SESSION_ENDED));
        assert_eq!(
            device.titles(),
            vec!["Unsynced".to_owned()],
            "nothing wiped"
        );
        assert_eq!(device.secrets.load().unwrap(), None);
    }

    #[test]
    fn sign_out_sync_first_pushes_then_wipes() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        let identity = device.live.sign_in(EMAIL, PASSWORD).unwrap();
        device.add("Must reach the server");
        assert_eq!(device.live.pending_changes().unwrap(), 1);

        device.live.sign_out(SignOutMode::SyncFirst).unwrap();

        let server_rows = world.server.rows_of(identity.user_id);
        assert!(server_rows.row_count() > 0, "pushed before wiping");
        assert!(device.titles().is_empty());
        let store = device.store.lock().unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        assert_eq!(store.owner_user_id().unwrap(), None);
        assert!(store.list_categories().unwrap().is_empty());
        drop(store);
        assert_eq!(device.secrets.load().unwrap(), None);
        assert_eq!(device.live.status().state, SyncState::SignedOut);
        assert_eq!(world.auth.count("sign_out"), 1, "session revoked");
    }

    #[test]
    fn sign_out_sync_first_offline_refuses_and_keeps_everything() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        device.live.sign_in(EMAIL, PASSWORD).unwrap();
        device.add("Stuck offline");
        world.server.set_offline(true);

        let err = device.live.sign_out(SignOutMode::SyncFirst).unwrap_err();
        match err {
            SignOutError::Unsynced { pending, status } => {
                assert_eq!(pending, 1);
                assert_eq!(status.state, SyncState::Offline);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(device.titles(), vec!["Stuck offline".to_owned()]);
        assert!(device.secrets.load().unwrap().is_some());
        assert!(device.live.session().identity().is_some());
    }

    #[test]
    fn sign_out_discard_wipes_without_pushing() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        let identity = device.live.sign_in(EMAIL, PASSWORD).unwrap();
        device.add("Throw away");

        device.live.sign_out(SignOutMode::Discard).unwrap();

        assert_eq!(world.server.rows_of(identity.user_id).push_calls(), 0);
        assert!(device.titles().is_empty());
        assert_eq!(device.live.pending_changes().unwrap(), 0);
        assert_eq!(device.secrets.load().unwrap(), None);
        assert_eq!(device.live.run_round(), RoundOutcome::Skipped);
    }

    #[test]
    fn a_different_user_on_the_same_device_starts_from_an_empty_store() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        device.live.sign_in(EMAIL, PASSWORD).unwrap();
        device.add("Alice's secret");
        // Alice's session disappears without a sign-out (e.g. it was
        // removed from Credential Manager); her data is still local.
        device.secrets.clear().unwrap();
        world.auth.add_user("bob@example.com", "bobs password");

        let bob = device
            .live
            .sign_in("bob@example.com", "bobs password")
            .unwrap();

        assert!(device.titles().is_empty());
        let store = device.store.lock().unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        assert_eq!(store.owner_user_id().unwrap(), Some(bob.user_id));
    }

    #[test]
    fn the_same_user_signing_in_again_keeps_local_data() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        device.live.sign_in(EMAIL, PASSWORD).unwrap();
        device.add("Keep me");
        device.live.sign_in(EMAIL, PASSWORD).unwrap();
        assert_eq!(device.titles(), vec!["Keep me".to_owned()]);
    }

    #[test]
    fn start_without_a_session_is_signed_out() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        assert_eq!(device.live.start().unwrap(), None);
        assert_eq!(device.live.status().state, SyncState::SignedOut);
    }

    #[test]
    fn status_serializes_for_the_ui() {
        let status = SyncStatus {
            state: SyncState::NotConfigured,
            last_synced_at: Some("2026-11-18T10:00:00Z".into()),
            pending_count: 2,
            conflict_count: 1,
            message: None,
        };
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            serde_json::json!({
                "state": "not_configured",
                "lastSyncedAt": "2026-11-18T10:00:00Z",
                "pendingCount": 2,
                "conflictCount": 1,
            })
        );
    }

    // ----- worker thread (real time, short cadence) -----

    fn fast() -> Cadence {
        Cadence {
            debounce_ms: 40,
            max_debounce_ms: 200,
            interval_ms: 60_000,
            backoff_initial_ms: 50,
            backoff_max_ms: 200,
        }
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn worker_syncs_on_sign_in_and_after_debounced_edits() {
        let world = World::new(Arc::new(SystemClock));
        let device = world.device(fast());
        let worker = device.live.spawn_worker();
        let identity = device.live.sign_in(EMAIL, PASSWORD).unwrap();
        let rows = world.server.rows_of(identity.user_id);
        wait_until("first round", || {
            device.live.status().last_synced_at.is_some()
        });
        let pushes_after_sign_in = rows.push_calls();

        device.add("One");
        device.add("Two");
        device.add("Three");
        wait_until("edits pushed", || device.live.status().pending_count == 0);
        wait_until("round finished", || {
            device.live.status().state == SyncState::Idle
        });

        assert_eq!(
            rows.push_calls(),
            pushes_after_sign_in + 1,
            "three quick edits, one push"
        );
        device.live.shutdown();
        worker.join().unwrap();
    }

    #[test]
    fn worker_retries_with_backoff_until_the_server_is_back() {
        let world = World::new(Arc::new(SystemClock));
        let device = world.device(fast());
        world.server.set_offline(true);
        let worker = device.live.spawn_worker();
        device.live.sign_in(EMAIL, PASSWORD).unwrap();
        wait_until("offline", || {
            device.live.status().state == SyncState::Offline
        });

        world.server.set_offline(false);
        wait_until("synced", || device.live.status().last_synced_at.is_some());
        device.live.shutdown();
        worker.join().unwrap();
        let offline_rounds = device
            .states()
            .iter()
            .filter(|s| **s == SyncState::Offline)
            .count();
        assert!(offline_rounds >= 1);
    }

    #[test]
    fn shutdown_stops_an_idle_worker() {
        let world = World::manual();
        let device = world.device(Cadence::default());
        let worker = device.live.spawn_worker();
        device.live.shutdown();
        worker.join().unwrap();
    }
}
