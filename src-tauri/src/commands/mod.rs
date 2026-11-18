//! Tauri commands over the local [`Store`].
//!
//! Each command locks the managed store and delegates to [`service`], which
//! holds the logic and is unit-tested without a Tauri runtime.

pub mod dto;
pub mod error;
pub mod seed;
pub mod service;

#[cfg(test)]
mod tests;

use std::sync::{Mutex, MutexGuard};

use chrono::Utc;
use tauri::State;

use crate::core::store::Store;
use dto::*;
use error::{CommandError, CommandResult};

pub use seed::seed_default_categories;

/// Managed state: the single local store.
pub struct AppState(Mutex<Store>);

impl AppState {
    pub fn new(store: Store) -> Self {
        Self(Mutex::new(store))
    }

    fn lock(&self) -> CommandResult<MutexGuard<'_, Store>> {
        self.0
            .lock()
            .map_err(|_| CommandError::storage("the local store is unavailable"))
    }
}

#[tauri::command]
pub fn list_items(state: State<'_, AppState>, query: ListQuery) -> CommandResult<Vec<ItemDto>> {
    service::list_items(&*state.lock()?, &query, Utc::now())
}

#[tauri::command]
pub fn get_item(
    state: State<'_, AppState>,
    id: String,
    current_tz: String,
) -> CommandResult<ItemDto> {
    service::get_item(&*state.lock()?, &id, &current_tz, Utc::now())
}

#[tauri::command]
pub fn create_item(
    state: State<'_, AppState>,
    input: ItemInput,
    current_tz: String,
) -> CommandResult<ItemDto> {
    service::create_item(&mut *state.lock()?, &input, &current_tz, Utc::now())
}

#[tauri::command]
pub fn update_item(
    state: State<'_, AppState>,
    id: String,
    input: ItemInput,
    current_tz: String,
) -> CommandResult<ItemDto> {
    service::update_item(&mut *state.lock()?, &id, &input, &current_tz, Utc::now())
}

#[tauri::command]
pub fn set_completed(
    state: State<'_, AppState>,
    id: String,
    completed: bool,
    current_tz: String,
) -> CommandResult<ItemDto> {
    service::set_completed(&mut *state.lock()?, &id, completed, &current_tz, Utc::now())
}

#[tauri::command]
pub fn delete_item(state: State<'_, AppState>, id: String) -> CommandResult<()> {
    service::delete_item(&mut *state.lock()?, &id)
}

#[tauri::command]
pub fn next_occurrences(
    state: State<'_, AppState>,
    query: OccurrencesQuery,
) -> CommandResult<Vec<String>> {
    service::next_occurrences(&*state.lock()?, &query, Utc::now())
}

#[tauri::command]
pub fn list_categories(state: State<'_, AppState>) -> CommandResult<Vec<CategoryDto>> {
    service::list_categories(&*state.lock()?)
}

#[tauri::command]
pub fn create_category(
    state: State<'_, AppState>,
    input: CategoryInput,
) -> CommandResult<CategoryDto> {
    service::create_category(&mut *state.lock()?, &input)
}

#[tauri::command]
pub fn update_category(
    state: State<'_, AppState>,
    id: String,
    input: CategoryInput,
) -> CommandResult<CategoryDto> {
    service::update_category(&mut *state.lock()?, &id, &input)
}

#[tauri::command]
pub fn delete_category(state: State<'_, AppState>, id: String) -> CommandResult<()> {
    service::delete_category(&mut *state.lock()?, &id)
}

#[tauri::command]
pub fn list_conflicts(state: State<'_, AppState>) -> CommandResult<Vec<ConflictDto>> {
    service::list_conflicts(&*state.lock()?)
}

#[tauri::command]
pub fn resolve_conflict(
    state: State<'_, AppState>,
    id: i64,
    keep: ConflictKeep,
) -> CommandResult<()> {
    service::resolve_conflict(&mut *state.lock()?, id, keep)
}
