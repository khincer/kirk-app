//! Picks the platform adapters for the secrets and the reminders.
//!
//! | | database key | Supabase session, GitHub token | reminders |
//! |---|---|---|---|
//! | Windows | DPAPI key file | Credential Manager | in-process [`Scheduler`] |
//! | Android | Keystore vault | Keystore vault | OS alarms via [`Registrar`] |
//! | other desktop (CI) | unprotected file | memory | in-process [`Scheduler`] |

use std::path::Path;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter};

use crate::NOTIFICATION_STATUS_EVENT;
use crate::core::keys::KeyStore;
use crate::core::store::Store;
use crate::github::TokenStore;
#[cfg(desktop)]
use crate::notify::{Policy, Scheduler, SchedulerConfig};
#[cfg(target_os = "android")]
use crate::notify::{Registrar, RegistrarConfig, Window};
use crate::notify::{Reminders, SystemZone};
use crate::sync::{SecretStore, SystemClock};

/// Where this platform keeps each secret.
pub struct SecureStores {
    pub database_key: Arc<dyn KeyStore>,
    pub session: Arc<dyn SecretStore>,
    pub github_token: Arc<dyn TokenStore>,
}

/// `dir` is the app data directory (next to the database).
#[cfg(not(target_os = "android"))]
pub fn secure_stores(_app: &AppHandle, dir: &Path) -> SecureStores {
    SecureStores {
        database_key: crate::keys::platform_key_store(dir),
        session: crate::sync::secrets::platform_secret_store(),
        github_token: crate::github::platform_token_store(),
    }
}

/// Everything in the Android Keystore vault. The interim unprotected key
/// file of earlier builds is migrated into it on first load.
#[cfg(target_os = "android")]
pub fn secure_stores(app: &AppHandle, dir: &Path) -> SecureStores {
    use crate::github::VaultTokenStore;
    use crate::keys::{FileKeyStore, KEY_FILE, Scheme, VaultKeyStore};
    use crate::sync::VaultSecretStore;
    use crate::vault::{PluginVault, Vault, names};

    let vault: Arc<dyn Vault> = Arc::new(PluginVault::new(app));
    let legacy = FileKeyStore::new(dir.join(KEY_FILE), Scheme::Unprotected);
    SecureStores {
        database_key: Arc::new(VaultKeyStore::new(
            vault.clone(),
            names::DATABASE_KEY,
            Some(legacy),
        )),
        session: Arc::new(VaultSecretStore::new(
            vault.clone(),
            names::SUPABASE_SESSION,
        )),
        github_token: Arc::new(VaultTokenStore::new(vault, names::GITHUB_TOKEN)),
    }
}

fn status_sink(app: &AppHandle) -> crate::notify::scheduler::StatusSink {
    let emitter = app.clone();
    Box::new(move |status| {
        let _ = emitter.emit(NOTIFICATION_STATUS_EVENT, status);
    })
}

/// Desktop: the in-process scheduler; its first pass shows reminders missed
/// while the app was closed.
#[cfg(desktop)]
pub fn start_reminders(store: Arc<Mutex<Store>>, app: &AppHandle) -> Arc<dyn Reminders> {
    let scheduler = Scheduler::new(SchedulerConfig {
        store,
        notifier: Arc::new(crate::notify::desktop::TauriNotifier::new(app.clone())),
        zone: Arc::new(SystemZone),
        clock: Arc::new(SystemClock),
        policy: Policy::default(),
        max_sleep: SchedulerConfig::DEFAULT_MAX_SLEEP,
        on_status: status_sink(app),
    });
    if let Err(err) = scheduler.spawn_worker() {
        eprintln!("could not start the reminder scheduler: {err}");
    }
    scheduler
}

/// Android: registers upcoming occurrences as OS alarms now and after every
/// change. Needs [`crate::notify::android::init`] to be registered.
#[cfg(target_os = "android")]
pub fn start_reminders(store: Arc<Mutex<Store>>, app: &AppHandle) -> Arc<dyn Reminders> {
    let alarms = crate::notify::android::AndroidAlarms::new(app)
        .expect("notify::android::init() is registered in run()");
    let registrar = Registrar::new(RegistrarConfig {
        store,
        alarms: Arc::new(alarms),
        zone: Arc::new(SystemZone),
        clock: Arc::new(SystemClock),
        window: Window::default(),
        poll: RegistrarConfig::DEFAULT_POLL,
        refresh: RegistrarConfig::DEFAULT_REFRESH,
        on_status: status_sink(app),
    });
    if let Err(err) = registrar.spawn_worker() {
        eprintln!("could not start the reminder registration: {err}");
    }
    registrar
}
