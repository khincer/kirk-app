//! Live sync and session integration tests against a running Supabase stack.
//!
//! Skipped unless `KIRK_SUPABASE_URL` and `KIRK_SUPABASE_ANON_KEY` are set;
//! `KIRK_REQUIRE_SUPABASE=1` turns a skip into a failure. Each run creates a
//! few throwaway users (four sign-ups/sign-ins in total, well under the local
//! auth rate limit).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{TimeZone, Utc};
use kirk_app_lib::commands::seed_default_categories;
use kirk_app_lib::core::domain::{Item, ItemKind, TimeMode};
use kirk_app_lib::core::store::Store;
use kirk_app_lib::sync::{
    AuthClient, Cadence, LiveSync, LiveSyncConfig, MemorySecretStore, Restore, SecretStore,
    SessionManager, SignOutMode, SupabaseTransport, SyncEngine, SyncState, SystemClock,
    TokenTransport,
};
use uuid::Uuid;

struct Env {
    url: String,
    anon_key: String,
}

fn env() -> Option<Env> {
    let url = std::env::var("KIRK_SUPABASE_URL").unwrap_or_default();
    let anon_key = std::env::var("KIRK_SUPABASE_ANON_KEY").unwrap_or_default();
    if url.is_empty() || anon_key.is_empty() {
        assert!(
            std::env::var("KIRK_REQUIRE_SUPABASE").is_err(),
            "KIRK_REQUIRE_SUPABASE is set but the Supabase env vars are missing"
        );
        eprintln!("skipping: set KIRK_SUPABASE_URL and KIRK_SUPABASE_ANON_KEY to run");
        return None;
    }
    Some(Env { url, anon_key })
}

/// A short cadence so the worker reacts within the test's patience.
fn fast() -> Cadence {
    Cadence {
        debounce_ms: 100,
        max_debounce_ms: 500,
        interval_ms: 60_000,
        backoff_initial_ms: 200,
        backoff_max_ms: 1_000,
    }
}

struct Device {
    live: Arc<LiveSync>,
    store: Arc<Mutex<Store>>,
    secrets: Arc<MemorySecretStore>,
}

impl Env {
    fn session(&self, secrets: Arc<MemorySecretStore>) -> SessionManager {
        SessionManager::new(
            Arc::new(AuthClient::new(&self.url, &self.anon_key).unwrap()),
            secrets,
            Arc::new(SystemClock),
        )
    }

    fn device(&self) -> Device {
        self.device_with(Arc::new(MemorySecretStore::new()))
    }

    fn device_with(&self, secrets: Arc<MemorySecretStore>) -> Device {
        let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let (url, key) = (self.url.clone(), self.anon_key.clone());
        let live = LiveSync::new(LiveSyncConfig {
            store: store.clone(),
            session: Arc::new(self.session(secrets.clone())),
            connect: Box::new(move || {
                Ok(Box::new(SupabaseTransport::unauthenticated(&url, &key)?)
                    as Box<dyn TokenTransport>)
            }),
            clock: Arc::new(SystemClock),
            cadence: fast(),
            engine: SyncEngine::default(),
            seed: seed_default_categories,
            on_status: Box::new(|_| {}),
        });
        Device {
            live,
            store,
            secrets,
        }
    }
}

fn credentials() -> (String, String) {
    (
        format!("live-{}@example.com", Uuid::new_v4()),
        Uuid::new_v4().to_string(),
    )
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

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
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

    fn has(&self, id: Uuid) -> bool {
        self.store.lock().unwrap().get_item(id).unwrap().is_some()
    }
}

#[test]
fn live_sync_pushes_edits_and_a_second_device_pulls_them() {
    let Some(env) = env() else { return };
    let (email, password) = credentials();

    let laptop = env.device();
    let laptop_worker = laptop.live.spawn_worker();
    laptop.live.sign_up(&email, &password).unwrap();
    wait_until("first sync on the laptop", || {
        laptop.live.status().last_synced_at.is_some()
    });

    let dentist = laptop.add("Dentist");
    let rent = laptop.add("Pay rent");
    wait_until("edits pushed by the worker", || {
        let status = laptop.live.status();
        status.pending_count == 0 && status.state == SyncState::Idle
    });

    let phone = env.device();
    let phone_worker = phone.live.spawn_worker();
    phone.live.sign_in(&email, &password).unwrap();
    wait_until("phone pulled the items", || {
        phone.has(dentist.id) && phone.has(rent.id)
    });
    // Defaults came from the laptop; the phone did not add its own copies.
    wait_until("phone idle", || {
        phone.live.status().state == SyncState::Idle
    });
    let phone_store = phone.store.lock().unwrap();
    assert_eq!(phone_store.list_categories().unwrap().len(), 5);
    assert_eq!(phone_store.pending_outbox_count().unwrap(), 0);
    drop(phone_store);

    for device in [&laptop, &phone] {
        device.live.shutdown();
    }
    laptop_worker.join().unwrap();
    phone_worker.join().unwrap();
}

#[test]
fn session_survives_a_restart_and_refreshes_from_the_secret_store() {
    let Some(env) = env() else { return };
    let (email, password) = credentials();
    let secrets = Arc::new(MemorySecretStore::new());
    let identity = env
        .session(secrets.clone())
        .sign_up(&email, &password)
        .unwrap();

    // Restart with a valid token: no network needed.
    let restarted = env.session(secrets.clone());
    assert_eq!(
        restarted.restore().unwrap(),
        Restore::Ready(identity.clone())
    );

    // Restart after the access token expired: the stored refresh token is
    // exchanged and the rotated one replaces it.
    let mut stored = secrets.load().unwrap().unwrap();
    let old_refresh = stored.refresh_token.clone();
    stored.expires_at = Some(0);
    secrets.save(&stored).unwrap();
    let restarted = env.session(secrets.clone());
    assert_eq!(
        restarted.restore().unwrap(),
        Restore::Ready(identity.clone())
    );
    assert_ne!(secrets.load().unwrap().unwrap().refresh_token, old_refresh);

    // The refreshed token works for sync on a device built from it.
    let device = env.device_with(secrets.clone());
    assert_eq!(device.live.start().unwrap(), Some(identity));
    assert_eq!(
        device.live.run_round(),
        kirk_app_lib::sync::RoundOutcome::Success
    );
}

#[test]
fn sign_out_syncs_first_then_wipes_and_revokes() {
    let Some(env) = env() else { return };
    let (email, password) = credentials();
    let device = env.device();
    device.live.sign_up(&email, &password).unwrap();
    let refresh_token = device.secrets.load().unwrap().unwrap().refresh_token;
    let item = device.add("Last edit before signing out");
    assert!(device.live.pending_changes().unwrap() > 0);

    device.live.sign_out(SignOutMode::SyncFirst).unwrap();

    let store = device.store.lock().unwrap();
    assert!(store.get_item(item.id).unwrap().is_none());
    assert!(store.list_categories().unwrap().is_empty());
    assert_eq!(store.pending_outbox_count().unwrap(), 0);
    assert_eq!(store.owner_user_id().unwrap(), None);
    drop(store);
    assert_eq!(device.secrets.load().unwrap(), None);
    assert_eq!(device.live.status().state, SyncState::SignedOut);
    // Revoked on the server.
    let auth = AuthClient::new(&env.url, &env.anon_key).unwrap();
    assert!(auth.refresh(&refresh_token).unwrap_err().is_auth());

    // The edit made it to the server before the wipe.
    let again = env.device();
    again.live.sign_in(&email, &password).unwrap();
    again.live.run_round();
    assert!(again.has(item.id));
}
