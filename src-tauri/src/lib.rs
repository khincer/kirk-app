pub mod commands;
pub mod core;
pub mod sync;

use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager};

use crate::commands::{AppState, seed_default_categories};
use crate::core::store::Store;
use crate::sync::{
    AuthClient, Cadence, LiveSync, LiveSyncConfig, SessionManager, SupabaseConfig,
    SupabaseTransport, SyncEngine, SystemClock, TokenTransport, secrets,
};

/// File name of the local database inside the app data directory.
const DB_FILE: &str = "organizer.db";

/// Tauri event carrying [`sync::SyncStatus`].
pub const SYNC_STATUS_EVENT: &str = "sync-status";

/// Wires the live sync to Supabase, or returns `None` when this build has
/// no Supabase URL/key (the UI then shows "Sync is not configured").
fn live_sync(
    store: Arc<Mutex<Store>>,
    app: tauri::AppHandle,
) -> Result<Option<Arc<LiveSync>>, sync::SyncError> {
    let Some(config) = SupabaseConfig::from_env() else {
        return Ok(None);
    };
    let clock = Arc::new(SystemClock);
    let auth = AuthClient::new(&config.url, &config.anon_key)?;
    let session = SessionManager::new(
        Arc::new(auth),
        secrets::platform_secret_store(),
        clock.clone(),
    );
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
        seed: seed_default_categories,
        on_status: Box::new(move |status| {
            let _ = app.emit(SYNC_STATUS_EVENT, status);
        }),
    })))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            // No encryption key yet: SQLCipher lands in a later slice.
            // Default categories are created after an account's first sync
            // (see `LiveSyncConfig::seed`), not here, so a second device does
            // not race the first one with its own copies.
            let store = Arc::new(Mutex::new(Store::open(dir.join(DB_FILE), None)?));
            let sync = live_sync(store.clone(), app.handle().clone())?;
            if let Some(sync) = &sync {
                // Loads the stored session (no network) and schedules the
                // first round; the worker refreshes the token if needed.
                if let Err(err) = sync.start() {
                    eprintln!("could not restore the session: {err}");
                }
                sync.spawn_worker();
            }
            app.manage(AppState::new(store, sync));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_items,
            commands::get_item,
            commands::create_item,
            commands::update_item,
            commands::set_completed,
            commands::delete_item,
            commands::next_occurrences,
            commands::list_categories,
            commands::create_category,
            commands::update_category,
            commands::delete_category,
            commands::list_conflicts,
            commands::resolve_conflict,
            commands::account::get_session,
            commands::account::get_sync_status,
            commands::account::sign_in,
            commands::account::sign_up,
            commands::account::sign_out_preview,
            commands::account::sign_out,
            commands::account::sync_now,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
