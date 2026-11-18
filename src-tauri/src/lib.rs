pub mod commands;
pub mod core;
pub mod sync;

use tauri::Manager;

use crate::commands::{AppState, seed_default_categories};
use crate::core::store::Store;

/// File name of the local database inside the app data directory.
const DB_FILE: &str = "organizer.db";

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            // No encryption key yet: SQLCipher lands in a later slice.
            let mut store = Store::open(dir.join(DB_FILE), None)?;
            seed_default_categories(&mut store)?;
            app.manage(AppState::new(store));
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
