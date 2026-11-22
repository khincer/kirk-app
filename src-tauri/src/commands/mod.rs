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

pub use seed::{seed_default_categories, seed_defaults};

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
        self.after_local_edit();
        Ok(result)
    }

    fn after_local_edit(&self) {
        if let Some(sync) = &self.sync {
            sync.local_edit();
        }
        if let Some(notify) = &self.notify {
            notify.wake();
        }
    }

    /// The Needs list. Usually a plain read; the edit hooks run only when
    /// the list had to be seeded or restored.
    fn needs_list(&self) -> CommandResult<ChecklistDto> {
        let (list, wrote) = service::get_needs_list(&mut *self.lock()?)?;
        if wrote {
            self.after_local_edit();
        }
        Ok(list)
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
pub fn list_checklists(state: State<'_, AppState>) -> CommandResult<Vec<ChecklistDto>> {
    service::list_checklists(&*state.lock()?)
}

#[tauri::command]
pub fn create_checklist(
    state: State<'_, AppState>,
    input: ChecklistInput,
) -> CommandResult<ChecklistDto> {
    state.mutate(|store| service::create_checklist(store, &input))
}

#[tauri::command]
pub fn rename_checklist(
    state: State<'_, AppState>,
    id: String,
    input: ChecklistInput,
) -> CommandResult<ChecklistDto> {
    state.mutate(|store| service::rename_checklist(store, &id, &input))
}

#[tauri::command]
pub fn delete_checklist(state: State<'_, AppState>, id: String) -> CommandResult<()> {
    state.mutate(|store| service::delete_checklist(store, &id))
}

#[tauri::command]
pub fn reorder_checklist(
    state: State<'_, AppState>,
    id: String,
    after_id: Option<String>,
) -> CommandResult<ChecklistDto> {
    state.mutate(|store| service::reorder_checklist(store, &id, after_id.as_deref()))
}

#[tauri::command]
pub fn get_needs_list(state: State<'_, AppState>) -> CommandResult<ChecklistDto> {
    state.needs_list()
}

#[tauri::command]
pub fn list_checklist_entries(
    state: State<'_, AppState>,
    checklist_id: String,
) -> CommandResult<Vec<ChecklistEntryDto>> {
    service::list_checklist_entries(&*state.lock()?, &checklist_id)
}

#[tauri::command]
pub fn create_checklist_entry(
    state: State<'_, AppState>,
    checklist_id: String,
    text: String,
) -> CommandResult<ChecklistEntryDto> {
    state.mutate(|store| service::create_checklist_entry(store, &checklist_id, &text))
}

#[tauri::command]
pub fn update_checklist_entry_text(
    state: State<'_, AppState>,
    id: String,
    text: String,
) -> CommandResult<ChecklistEntryDto> {
    state.mutate(|store| service::update_checklist_entry_text(store, &id, &text))
}

#[tauri::command]
pub fn set_checklist_entry_done(
    state: State<'_, AppState>,
    id: String,
    done: bool,
) -> CommandResult<ChecklistEntryDto> {
    state.mutate(|store| service::set_checklist_entry_done(store, &id, done))
}

#[tauri::command]
pub fn reorder_checklist_entry(
    state: State<'_, AppState>,
    id: String,
    after_id: Option<String>,
) -> CommandResult<ChecklistEntryDto> {
    state.mutate(|store| service::reorder_checklist_entry(store, &id, after_id.as_deref()))
}

#[tauri::command]
pub fn delete_checklist_entry(state: State<'_, AppState>, id: String) -> CommandResult<()> {
    state.mutate(|store| service::delete_checklist_entry(store, &id))
}

#[tauri::command]
pub fn clear_done_checklist_entries(
    state: State<'_, AppState>,
    checklist_id: String,
) -> CommandResult<u32> {
    state.mutate(|store| service::clear_done_checklist_entries(store, &checklist_id))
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
