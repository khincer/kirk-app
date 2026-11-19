//! Tauri commands over the local [`Store`] and the live sync.
//!
//! Each command locks the managed store and delegates to [`service`], which
//! holds the logic and is unit-tested without a Tauri runtime. Commands that
//! change data notify the sync worker and the reminder scheduler afterwards,
//! with the lock released.

pub mod account;
pub mod dto;
pub mod error;
pub mod github;
pub mod notifications;
pub mod seed;
pub mod service;

#[cfg(test)]
mod golden;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard};

use chrono::Utc;
use tauri::State;

use crate::core::store::Store;
use crate::github::GitHubService;
use crate::notify::Reminders;
use crate::sync::LiveSync;
use dto::*;
use error::{CommandError, CommandResult};

pub use seed::seed_default_categories;

/// Managed state: the single local store, the live sync that shares it
/// (when Supabase is configured), the reminder scheduler and GitHub.
pub struct AppState {
    store: Arc<Mutex<Store>>,
    sync: Option<Arc<LiveSync>>,
    notify: Option<Arc<dyn Reminders>>,
    github: Option<Arc<GitHubService>>,
}

impl AppState {
    pub fn new(store: Arc<Mutex<Store>>, sync: Option<Arc<LiveSync>>) -> Self {
        Self {
            store,
            sync,
            notify: None,
            github: None,
        }
    }

    pub fn with_github(mut self, github: Arc<GitHubService>) -> Self {
        self.github = Some(github);
        self
    }

    /// The reminder scheduler (desktop) or alarm registrar (Android).
    pub fn with_reminders(mut self, reminders: Arc<dyn Reminders>) -> Self {
        self.notify = Some(reminders);
        self
    }

    fn lock(&self) -> CommandResult<MutexGuard<'_, Store>> {
        self.store
            .lock()
            .map_err(|_| CommandError::storage("the local store is unavailable"))
    }

    /// Runs a mutation, then (with the lock released) schedules a sync and
    /// lets the reminder scheduler recompute what is due.
    fn mutate<T>(&self, f: impl FnOnce(&mut Store) -> CommandResult<T>) -> CommandResult<T> {
        let result = f(&mut *self.lock()?)?;
        if let Some(sync) = &self.sync {
            sync.local_edit();
        }
        if let Some(notify) = &self.notify {
            notify.wake();
        }
        Ok(result)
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
    state.mutate(|store| service::create_item(store, &input, &current_tz, Utc::now()))
}

#[tauri::command]
pub fn update_item(
    state: State<'_, AppState>,
    id: String,
    input: ItemInput,
    current_tz: String,
) -> CommandResult<ItemDto> {
    state.mutate(|store| service::update_item(store, &id, &input, &current_tz, Utc::now()))
}

#[tauri::command]
pub fn set_completed(
    state: State<'_, AppState>,
    id: String,
    completed: bool,
    current_tz: String,
) -> CommandResult<ItemDto> {
    state.mutate(|store| service::set_completed(store, &id, completed, &current_tz, Utc::now()))
}

#[tauri::command]
pub fn set_occurrence_completed(
    state: State<'_, AppState>,
    id: String,
    occurrence_at: String,
    completed: bool,
    current_tz: String,
) -> CommandResult<ItemDto> {
    state.mutate(|store| {
        service::set_occurrence_completed(
            store,
            &id,
            &occurrence_at,
            completed,
            &current_tz,
            Utc::now(),
        )
    })
}

#[tauri::command]
pub fn delete_item(state: State<'_, AppState>, id: String) -> CommandResult<()> {
    state.mutate(|store| service::delete_item(store, &id))
}

#[tauri::command]
pub fn next_occurrences(
    state: State<'_, AppState>,
    query: OccurrencesQuery,
) -> CommandResult<Vec<String>> {
    service::next_occurrences(&*state.lock()?, &query, Utc::now())
}

#[tauri::command]
pub fn occurrences_in_range(
    state: State<'_, AppState>,
    query: OccurrenceRangeQuery,
) -> CommandResult<Vec<OccurrenceDto>> {
    service::occurrences_in_range(&*state.lock()?, &query, Utc::now())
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
    state.mutate(|store| service::create_category(store, &input))
}

#[tauri::command]
pub fn update_category(
    state: State<'_, AppState>,
    id: String,
    input: CategoryInput,
) -> CommandResult<CategoryDto> {
    state.mutate(|store| service::update_category(store, &id, &input))
}

#[tauri::command]
pub fn delete_category(state: State<'_, AppState>, id: String) -> CommandResult<()> {
    state.mutate(|store| service::delete_category(store, &id))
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
    state.mutate(|store| service::resolve_conflict(store, id, keep))
}
