pub mod commands;
pub mod core;
#[cfg(desktop)]
pub mod desktop;
pub mod github;
pub mod keys;
pub mod notify;
pub mod platform;
pub mod sync;
pub mod tls;
pub mod vault;

use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager};

use crate::commands::{AppState, seed_defaults};
use crate::core::store::Store;
use crate::github::{
    GitHubConfig, GitHubService, GitHubServiceConfig, HttpGitHub, ThreadSleeper, TokenStore,
};
use crate::notify::Reminders;
use crate::sync::{
    AuthClient, Cadence, LiveSync, LiveSyncConfig, SecretStore, SessionManager, SupabaseConfig,
    SupabaseTransport, SyncEngine, SyncState, SystemClock, TokenTransport,
};

/// File name of the local database inside the app data directory.
const DB_FILE: &str = "organizer.db";

/// Tauri event carrying [`sync::SyncStatus`].
pub const SYNC_STATUS_EVENT: &str = "sync-status";

/// Tauri event carrying [`notify::NotificationStatus`].
pub const NOTIFICATION_STATUS_EVENT: &str = "notification-status";

/// Tauri event carrying [`github::GitHubStatus`].
pub const GITHUB_STATUS_EVENT: &str = "github-status";

/// The read-only GitHub connection. Without a client id it still exists,
/// reports "not configured", and can clear a stored token on sign-out.
fn github(
    store: Arc<Mutex<Store>>,
    tokens: Arc<dyn TokenStore>,
    app: &tauri::AppHandle,
) -> Result<Arc<GitHubService>, github::GitHubError> {
    let emitter = app.clone();
    let service = GitHubService::new(GitHubServiceConfig {
        client_id: GitHubConfig::from_env().map(|config| config.client_id),
        api: Arc::new(HttpGitHub::new()?),
        tokens,
        store,
        clock: Arc::new(SystemClock),
        sleeper: Arc::new(ThreadSleeper),
        on_status: Box::new(move |status| {
            let _ = emitter.emit(GITHUB_STATUS_EVENT, status);
        }),
    });
    if service.is_configured() {
        // Restores a stored token (no network); the worker refreshes now
        // and every 10 minutes.
        service.start();
        service.spawn_worker();
    }
    Ok(service)
}

/// Wires the live sync to Supabase, or returns `None` when this build has
/// no Supabase URL/key (the UI then shows "Sync is not configured").
fn live_sync(
    store: Arc<Mutex<Store>>,
    secrets: Arc<dyn SecretStore>,
    app: tauri::AppHandle,
    reminders: Arc<dyn Reminders>,
) -> Result<Option<Arc<LiveSync>>, sync::SyncError> {
    let Some(config) = SupabaseConfig::from_env() else {
        return Ok(None);
    };
    let clock = Arc::new(SystemClock);
    let auth = AuthClient::new(&config.url, &config.anon_key)?;
    let session = SessionManager::new(Arc::new(auth), secrets, clock.clone());
    let SupabaseConfig { url, anon_key } = config;
    Ok(Some(LiveSync::new(LiveSyncConfig {
        store,
        session: Arc::new(session),
        connect: Box::new(move || {
            Ok(
                Box::new(SupabaseTransport::unauthenticated(&url, &anon_key)?)
                    as Box<dyn TokenTransport>,
            )
        }),
        clock,
        cadence: Cadence::default(),
        engine: SyncEngine::default(),
        seed: seed_defaults,
        on_status: Box::new(move |status| {
            // A finished round may have applied remote changes, and a
            // sign-out wipes the store: let the reminders recompute.
            if status.state != SyncState::Syncing {
                reminders.wake();
            }
            let _ = app.emit(SYNC_STATUS_EVENT, status);
        }),
    })))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Single instance must be the first plugin: a second launch only
    // focuses the running window.
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            desktop::show_main(app)
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg(desktop::AUTOSTART_ARG)
                .build(),
        )
        .on_window_event(desktop::on_window_event);
    let builder = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init());
    // Android: Keystore-backed secrets, and the alarm binding for reminders.
    #[cfg(target_os = "android")]
    let builder = builder
        .plugin(tauri_plugin_secure_store::init())
        .plugin(notify::android::init());
    builder
        .setup(|app| {
            // Before anything can open an HTTPS connection (sync, GitHub).
            tls::init()?;
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            // Encrypted with a key kept by the platform key store; a
            // plaintext database from an older version is encrypted here.
            // Any problem stops the start instead of creating an empty
            // database next to data that could not be opened.
            // Default categories are created after an account's first sync
            // (see `LiveSyncConfig::seed`), not here, so a second device does
            // not race the first one with its own copies.
            let secure = platform::secure_stores(app.handle(), &dir);
            let store = Store::open_protected(dir.join(DB_FILE), secure.database_key).inspect_err(
                |err| {
                    eprintln!(
                        "could not open the local database in {}: {err}",
                        dir.display()
                    );
                },
            )?;
            let store = Arc::new(Mutex::new(store));
            let reminders = platform::start_reminders(store.clone(), app.handle());
            let sync = live_sync(
                store.clone(),
                secure.session,
                app.handle().clone(),
                reminders.clone(),
            )?;
            if let Some(sync) = &sync {
                // Loads the stored session (no network) and schedules the
                // first round; the worker refreshes the token if needed.
                if let Err(err) = sync.start() {
                    eprintln!("could not restore the session: {err}");
                }
                sync.spawn_worker();
            }
            let github = github(store.clone(), secure.github_token, app.handle())?;
            app.manage(
                AppState::new(store, sync)
                    .with_reminders(reminders)
                    .with_github(github),
            );
            #[cfg(desktop)]
            {
                desktop::install_tray(app)?;
                if !desktop::launched_at_login() {
                    desktop::show_main(app.handle());
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_items,
            commands::get_item,
            commands::create_item,
            commands::update_item,
            commands::set_completed,
            commands::set_occurrence_completed,
            commands::delete_item,
            commands::next_occurrences,
            commands::occurrences_in_range,
            commands::list_categories,
            commands::create_category,
            commands::update_category,
            commands::delete_category,
            commands::list_checklists,
            commands::create_checklist,
            commands::rename_checklist,
            commands::delete_checklist,
            commands::reorder_checklist,
            commands::get_needs_list,
            commands::list_checklist_entries,
            commands::create_checklist_entry,
            commands::update_checklist_entry_text,
            commands::set_checklist_entry_done,
            commands::reorder_checklist_entry,
            commands::delete_checklist_entry,
            commands::clear_done_checklist_entries,
            commands::list_conflicts,
            commands::resolve_conflict,
            commands::account::get_session,
            commands::account::get_sync_status,
            commands::account::sign_in,
            commands::account::sign_up,
            commands::account::sign_out_preview,
            commands::account::sign_out,
            commands::account::sync_now,
            commands::notifications::get_notification_status,
            commands::notifications::get_capabilities,
            commands::github::get_github_status,
            commands::github::github_connect_start,
            commands::github::github_connect_cancel,
            commands::github::github_disconnect,
            commands::github::get_github_data,
            commands::github::github_refresh,
            #[cfg(desktop)]
            commands::notifications::autostart::get_autostart,
            #[cfg(desktop)]
            commands::notifications::autostart::set_autostart,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
