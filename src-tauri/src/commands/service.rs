//! Command logic over a [`Store`], free of any Tauri runtime so it can be
//! unit-tested with an in-memory store. `now` is injected for the same reason.

use std::collections::{BTreeSet, HashSet};

use chrono::{
    DateTime, Days, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Offset, SecondsFormat,
    TimeDelta, TimeZone, Utc,
};
use chrono_tz::Tz;
use uuid::Uuid;

use super::dto::*;
use super::error::{CommandError, CommandResult, ErrorCode};
use super::seed::seed_needs_list;
use crate::core::domain::{
    Category, CategoryField, Checklist, ChecklistEntry, ChecklistEntryField, ChecklistField,
    ChecklistKind, FieldRevs, Item, ItemField, ItemFieldValue, ItemKind, NEEDS_LIST_ID,
    OccurrenceField, TimeMode,
};
use crate::core::merge::{Conflict, Side};
use crate::core::position::between_unique;
use crate::core::recurrence::{
    Frequency, Recurrence, Weekday, next_occurrence, next_pending_occurrence, occurrence_date,
};
use crate::core::store::{ConflictChoice, RecordType, Store, StoreError};

/// Upper bound for occurrence previews.
const MAX_PREVIEW: usize = 20;
/// Upper bound for occurrences of one item in a range query.
const MAX_IN_RANGE: usize = 500;
/// Length of the "upcoming" window after today, in days.
const UPCOMING_DAYS: u64 = 7;

// ----- items -----

pub fn list_items(
    store: &Store,
    query: &ListQuery,
    now: DateTime<Utc>,
) -> CommandResult<Vec<ItemDto>> {
    let tz = parse_tz(&query.current_tz)?;
    let category = query.category_id.as_deref().map(parse_id).transpose()?;
    let today = now.with_timezone(&tz).date_naive();
    let tomorrow_start = local_midnight(tz, today, 1)?;
    let window_end = local_midnight(tz, today, 1 + UPCOMING_DAYS)?;
    let done = store.completed_occurrences()?;

    let mut rows: Vec<(Option<DateTime<Utc>>, Item)> = store
        .list_items()?
        .into_iter()
        .filter(|item| category.is_none() || item.category_id == category)
        .map(|item| (due_at(&item, now, tz, &done), item))
        .filter(|(due, item)| match query.filter {
            ItemFilter::All => true,
            ItemFilter::Completed => item.completed,
            _ if item.completed => false,
            ItemFilter::Overdue => due.is_some_and(|d| d < now),
            ItemFilter::Today => due.is_some_and(|d| d >= now && d < tomorrow_start),
            ItemFilter::Upcoming => due.is_some_and(|d| d >= tomorrow_start && d < window_end),
        })
        .collect();
    // Due items first, soonest first; ended recurrences last.
    rows.sort_by(|(a, x), (b, y)| (a.is_none(), a, &x.title).cmp(&(b.is_none(), b, &y.title)));
    Ok(rows
        .into_iter()
        .map(|(due, item)| item_dto(&item, due))
        .collect())
}

pub fn get_item(
    store: &Store,
    id: &str,
    current_tz: &str,
    now: DateTime<Utc>,
) -> CommandResult<ItemDto> {
    let tz = parse_tz(current_tz)?;
    let item = live_item(store, parse_id(id)?)?;
    current_dto(store, &item, now, tz)
}

pub fn create_item(
    store: &mut Store,
    input: &ItemInput,
    current_tz: &str,
    now: DateTime<Utc>,
) -> CommandResult<ItemDto> {
    let tz = parse_tz(current_tz)?;
    let item = item_from_input(Uuid::new_v4(), input)?;
    check_category(store, item.category_id)?;
    let stored = store.create_item(&item)?;
    current_dto(store, &stored, now, tz)
}

pub fn update_item(
    store: &mut Store,
    id: &str,
    input: &ItemInput,
    current_tz: &str,
    now: DateTime<Utc>,
) -> CommandResult<ItemDto> {
    let tz = parse_tz(current_tz)?;
    let existing = live_item(store, parse_id(id)?)?;
    let mut item = item_from_input(existing.id, input)?;
    item.completed = existing.completed;
    if item.category_id != existing.category_id {
        check_category(store, item.category_id)?;
    }
    let stored = store.update_item(&item)?;
    current_dto(store, &stored, now, tz)
}

pub fn set_completed(
    store: &mut Store,
    id: &str,
    completed: bool,
    current_tz: &str,
    now: DateTime<Utc>,
) -> CommandResult<ItemDto> {
    let tz = parse_tz(current_tz)?;
    let mut item = live_item(store, parse_id(id)?)?;
    item.completed = completed;
    let stored = store.update_item(&item)?;
    current_dto(store, &stored, now, tz)
}

/// Marks one occurrence of a recurring item done (or not done again) without
/// touching the rest of the series. `occurrence_at` must be one of the
/// item's occurrences as computed in `current_tz`.
pub fn set_occurrence_completed(
    store: &mut Store,
    id: &str,
    occurrence_at: &str,
    completed: bool,
    current_tz: &str,
    now: DateTime<Utc>,
) -> CommandResult<ItemDto> {
    let tz = parse_tz(current_tz)?;
    let at = parse_instant(occurrence_at)?;
    let item = live_item(store, parse_id(id)?)?;
    if item.recurrence.is_none() {
        return Err(CommandError::invalid_input(
            "only repeating items have occurrences; mark the item itself done",
        ));
    }
    if next_occurrence(&item, at - TimeDelta::nanoseconds(1), tz) != Some(at) {
        return Err(CommandError::invalid_input(format!(
            "not an occurrence of this item: {occurrence_at}"
        )));
    }
    store.set_occurrence_completed(item.id, occurrence_date(&item, at, tz), completed)?;
    current_dto(store, &item, now, tz)
}

/// Tombstones the item (and its occurrence states); it stays stored until
/// the delete has synced.
pub fn delete_item(store: &mut Store, id: &str) -> CommandResult<()> {
    let item = live_item(store, parse_id(id)?)?;
    store.soft_delete_item(item.id)?;
    Ok(())
}

pub fn next_occurrences(
    store: &Store,
    query: &OccurrencesQuery,
    now: DateTime<Utc>,
) -> CommandResult<Vec<String>> {
    let tz = parse_tz(&query.current_tz)?;
    let item = match (&query.draft, &query.item_id) {
        (Some(draft), _) => {
            let mut item = item_from_input(Uuid::new_v4(), draft)?;
            // A preview does not need a title yet.
            if item.title.is_empty() {
                item.title = "Preview".into();
            }
            item.validate()
                .map_err(crate::core::store::StoreError::from)?;
            item
        }
        (None, Some(id)) => live_item(store, parse_id(id)?)?,
        (None, None) => {
            return Err(CommandError::invalid_input("pass an item id or a draft"));
        }
    };
    let mut out = Vec::new();
    let mut after = now;
    while out.len() < query.count.min(MAX_PREVIEW) {
        let Some(next) = next_occurrence(&item, after, tz) else {
            break;
        };
        out.push(iso(next));
        after = next;
    }
    Ok(out)
}

/// Every occurrence of every live item with `from <= at < to`, earliest
/// first (ties by title), each with its own done state. Completed items are
/// included: the views show them as done.
pub fn occurrences_in_range(
    store: &Store,
    query: &OccurrenceRangeQuery,
    now: DateTime<Utc>,
) -> CommandResult<Vec<OccurrenceDto>> {
    let tz = parse_tz(&query.current_tz)?;
    let from = parse_instant(&query.from)?;
    let to = parse_instant(&query.to)?;
    let done = store.completed_occurrences()?;
    let mut rows: Vec<(DateTime<Utc>, OccurrenceDto)> = Vec::new();
    for item in store.list_items()? {
        let dto = item_dto(&item, due_at(&item, now, tz, &done));
        // `next_occurrence` is strictly "after", so start just before `from`.
        let mut after = from - TimeDelta::nanoseconds(1);
        for _ in 0..MAX_IN_RANGE {
            match next_occurrence(&item, after, tz) {
                Some(at) if at < to => {
                    let completed = item.completed
                        || (item.recurrence.is_some()
                            && done.contains(&(item.id, occurrence_date(&item, at, tz))));
                    rows.push((
                        at,
                        OccurrenceDto {
                            item: dto.clone(),
                            at: iso(at),
                            completed,
                        },
                    ));
                    after = at;
                }
                _ => break,
            }
        }
    }
    rows.sort_by(|(a, x), (b, y)| (a, &x.item.title).cmp(&(b, &y.item.title)));
    Ok(rows.into_iter().map(|(_, o)| o).collect())
}

// ----- categories -----

pub fn list_categories(store: &Store) -> CommandResult<Vec<CategoryDto>> {
    Ok(store.list_categories()?.iter().map(category_dto).collect())
}

pub fn create_category(store: &mut Store, input: &CategoryInput) -> CommandResult<CategoryDto> {
    let category = Category::new(input.name.trim(), time_mode(input.default_time_mode))
        .map_err(crate::core::store::StoreError::from)?;
    Ok(category_dto(&store.create_category(&category)?))
}

pub fn update_category(
    store: &mut Store,
    id: &str,
    input: &CategoryInput,
) -> CommandResult<CategoryDto> {
    let mut category = live_category(store, parse_id(id)?)?;
    category.name = input.name.trim().to_owned();
    category.default_time_mode = time_mode(input.default_time_mode);
    Ok(category_dto(&store.update_category(&category)?))
}

/// Tombstones the category. Items keep their reference; the UI shows them
/// without a category.
pub fn delete_category(store: &mut Store, id: &str) -> CommandResult<()> {
    let category = live_category(store, parse_id(id)?)?;
    store.soft_delete_category(category.id)?;
    Ok(())
}

// ----- checklists -----

const NEEDS_LIST_LOCKED: &str = "the Needs list cannot be renamed, deleted or reordered";

/// Shopping lists by position; the Needs list has its own command.
pub fn list_checklists(store: &Store) -> CommandResult<Vec<ChecklistDto>> {
    shop_lists(store)?
        .iter()
        .map(|list| checklist_dto(store, list))
        .collect()
}

pub fn create_checklist(store: &mut Store, input: &ChecklistInput) -> CommandResult<ChecklistDto> {
    let last = shop_lists(store)?.pop();
    let position = between_unique(last.as_ref().map(|l| l.position.as_str()), None);
    let list = Checklist::new(ChecklistKind::Shop, input.name.trim(), position)
        .map_err(StoreError::from)?;
    let list = store.create_checklist(&list)?;
    checklist_dto(store, &list)
}

pub fn rename_checklist(
    store: &mut Store,
    id: &str,
    input: &ChecklistInput,
) -> CommandResult<ChecklistDto> {
    let mut list = editable_checklist(store, parse_id(id)?)?;
    list.name = input.name.trim().to_owned();
    let list = store.update_checklist(&list)?;
    checklist_dto(store, &list)
}

/// Tombstones the list. Its entries stay as they are: they are only
/// reachable through the list.
pub fn delete_checklist(store: &mut Store, id: &str) -> CommandResult<()> {
    let list = editable_checklist(store, parse_id(id)?)?;
    store.soft_delete_checklist(list.id)?;
    Ok(())
}

/// Moves the list right after `after_id`, or to the top when `None`.
pub fn reorder_checklist(
    store: &mut Store,
    id: &str,
    after_id: Option<&str>,
) -> CommandResult<ChecklistDto> {
    let mut list = editable_checklist(store, parse_id(id)?)?;
    let others: Vec<Checklist> = shop_lists(store)?
        .into_iter()
        .filter(|l| l.id != list.id)
        .collect();
    let positions: Vec<&str> = others.iter().map(|l| l.position.as_str()).collect();
    let target = drop_target(&others, after_id, list.id, |l| l.id, "checklist")?;
    if let Some(position) = position_for(&positions, &target) {
        list.position = position;
    }
    let list = store.update_checklist(&list)?;
    checklist_dto(store, &list)
}

/// The Needs list, created (or restored from a tombstone) on demand, and
/// whether that wrote anything.
pub fn get_needs_list(store: &mut Store) -> CommandResult<(ChecklistDto, bool)> {
    let mut wrote = seed_needs_list(store)?;
    let mut list = store
        .get_checklist(NEEDS_LIST_ID)?
        .ok_or_else(|| CommandError::not_found("the Needs list is missing"))?;
    if list.deleted {
        list.deleted = false;
        list = store.update_checklist(&list)?;
        wrote = true;
    }
    Ok((checklist_dto(store, &list)?, wrote))
}

pub fn list_checklist_entries(
    store: &Store,
    checklist_id: &str,
) -> CommandResult<Vec<ChecklistEntryDto>> {
    let list = live_checklist(store, parse_id(checklist_id)?)?;
    Ok(store.list_entries(list.id)?.iter().map(entry_dto).collect())
}

pub fn create_checklist_entry(
    store: &mut Store,
    checklist_id: &str,
    text: &str,
) -> CommandResult<ChecklistEntryDto> {
    let list = live_checklist(store, parse_id(checklist_id)?)?;
    let last = store.list_entries(list.id)?.pop();
    let position = between_unique(last.as_ref().map(|e| e.position.as_str()), None);
    let entry = ChecklistEntry::new(list.id, text.trim(), position).map_err(StoreError::from)?;
    Ok(entry_dto(&store.create_entry(&entry)?))
}

pub fn update_checklist_entry_text(
    store: &mut Store,
    id: &str,
    text: &str,
) -> CommandResult<ChecklistEntryDto> {
    let mut entry = live_entry(store, parse_id(id)?)?;
    entry.text = text.trim().to_owned();
    Ok(entry_dto(&store.update_entry(&entry)?))
}

pub fn set_checklist_entry_done(
    store: &mut Store,
    id: &str,
    done: bool,
) -> CommandResult<ChecklistEntryDto> {
    let mut entry = live_entry(store, parse_id(id)?)?;
    entry.done = done;
    Ok(entry_dto(&store.update_entry(&entry)?))
}

/// Moves the entry right after `after_id` within its list, or to the top
/// when `None`.
pub fn reorder_checklist_entry(
    store: &mut Store,
    id: &str,
    after_id: Option<&str>,
) -> CommandResult<ChecklistEntryDto> {
    let mut entry = live_entry(store, parse_id(id)?)?;
    let others: Vec<ChecklistEntry> = store
        .list_entries(entry.checklist_id)?
        .into_iter()
        .filter(|e| e.id != entry.id)
        .collect();
    let positions: Vec<&str> = others.iter().map(|e| e.position.as_str()).collect();
    let target = drop_target(&others, after_id, entry.id, |e| e.id, "entry")?;
    if let Some(position) = position_for(&positions, &target) {
        entry.position = position;
    }
    Ok(entry_dto(&store.update_entry(&entry)?))
}

pub fn delete_checklist_entry(store: &mut Store, id: &str) -> CommandResult<()> {
    let entry = live_entry(store, parse_id(id)?)?;
    store.soft_delete_entry(entry.id)?;
    Ok(())
}

/// Tombstones every done entry of the list; returns how many.
pub fn clear_done_checklist_entries(store: &mut Store, checklist_id: &str) -> CommandResult<u32> {
    let list = live_checklist(store, parse_id(checklist_id)?)?;
    let cleared = store.soft_delete_done_entries(list.id)?;
    Ok(u32::try_from(cleared).unwrap_or(u32::MAX))
}

fn shop_lists(store: &Store) -> CommandResult<Vec<Checklist>> {
    Ok(store
        .list_checklists()?
        .into_iter()
        .filter(|l| l.kind == ChecklistKind::Shop)
        .collect())
}

fn live_checklist(store: &Store, id: Uuid) -> CommandResult<Checklist> {
    store
        .get_checklist(id)?
        .filter(|l| !l.deleted)
        .ok_or_else(|| CommandError::not_found(format!("list not found: {id}")))
}

/// A live shopping list; the Needs list is rejected as a validation error.
fn editable_checklist(store: &Store, id: Uuid) -> CommandResult<Checklist> {
    if id == NEEDS_LIST_ID {
        return Err(CommandError::new(ErrorCode::Validation, NEEDS_LIST_LOCKED));
    }
    live_checklist(store, id)
}

/// A live entry of a live list: an entry whose list is deleted is not found.
fn live_entry(store: &Store, id: Uuid) -> CommandResult<ChecklistEntry> {
    let entry = store
        .get_entry(id)?
        .filter(|e| !e.deleted)
        .ok_or_else(|| CommandError::not_found(format!("entry not found: {id}")))?;
    live_checklist(store, entry.checklist_id)
        .map_err(|_| CommandError::not_found(format!("entry not found: {id}")))?;
    Ok(entry)
}

/// Where a reordered record lands among its siblings.
enum Drop {
    /// Dropped after itself: nothing moves.
    Stay,
    Top,
    /// After the sibling at this index.
    After(usize),
}

/// Resolves `after_id` against `others` (the siblings without the moved
/// record).
fn drop_target<T>(
    others: &[T],
    after_id: Option<&str>,
    moved: Uuid,
    id_of: impl Fn(&T) -> Uuid,
    what: &str,
) -> CommandResult<Drop> {
    let Some(after_id) = after_id else {
        return Ok(Drop::Top);
    };
    let after = parse_id(after_id)?;
    if after == moved {
        return Ok(Drop::Stay);
    }
    others
        .iter()
        .position(|o| id_of(o) == after)
        .map(Drop::After)
        .ok_or_else(|| CommandError::not_found(format!("{what} not found: {after}")))
}

/// The sort key for `target`, or `None` when the record stays.
///
/// Siblings that share the anchor's key (written by two devices offline)
/// are skipped: the record lands after all of them, before the next
/// distinct key, so `between` never gets two equal keys.
fn position_for(others: &[&str], target: &Drop) -> Option<String> {
    match target {
        Drop::Stay => None,
        Drop::Top => Some(between_unique(None, others.first().copied())),
        Drop::After(i) => {
            let anchor = others[*i];
            let next = others[i + 1..].iter().copied().find(|k| *k != anchor);
            Some(between_unique(Some(anchor), next))
        }
    }
}

fn checklist_dto(store: &Store, list: &Checklist) -> CommandResult<ChecklistDto> {
    let open = store
        .list_entries(list.id)?
        .iter()
        .filter(|e| !e.done)
        .count();
    Ok(ChecklistDto {
        id: list.id.to_string(),
        kind: match list.kind {
            ChecklistKind::Shop => ChecklistKindDto::Shop,
            ChecklistKind::Needs => ChecklistKindDto::Needs,
        },
        name: list.name.clone(),
        position: list.position.clone(),
        open_count: u32::try_from(open).unwrap_or(u32::MAX),
    })
}

fn entry_dto(entry: &ChecklistEntry) -> ChecklistEntryDto {
    ChecklistEntryDto {
        id: entry.id.to_string(),
        checklist_id: entry.checklist_id.to_string(),
        text: entry.text.clone(),
        done: entry.done,
        position: entry.position.clone(),
    }
}

// ----- conflicts -----

pub fn list_conflicts(store: &Store) -> CommandResult<Vec<ConflictDto>> {
    store
        .list_conflicts()?
        .into_iter()
        .map(|stored| {
            let (record_type, record_title, zone) = match stored.record_type {
                RecordType::Item => {
                    let item = store.get_item(stored.record_id)?;
                    (
                        RecordTypeDto::Item,
                        item.as_ref()
                            .map_or_else(|| "Unknown item".into(), |i| i.title.clone()),
                        item.map_or(chrono_tz::UTC, |i| i.time_zone),
                    )
                }
                RecordType::Category => (
                    RecordTypeDto::Category,
                    store
                        .get_category(stored.record_id)?
                        .map_or_else(|| "Unknown category".into(), |c| c.name),
                    chrono_tz::UTC,
                ),
                RecordType::Occurrence => (
                    RecordTypeDto::Occurrence,
                    occurrence_title(store, stored.record_id)?,
                    chrono_tz::UTC,
                ),
                RecordType::Checklist => (
                    RecordTypeDto::Checklist,
                    checklist_title(store, stored.record_id)?,
                    chrono_tz::UTC,
                ),
                RecordType::ChecklistEntry => (
                    RecordTypeDto::ChecklistEntry,
                    store
                        .get_entry(stored.record_id)?
                        .map_or_else(|| "Unknown entry".into(), |e| e.text),
                    chrono_tz::UTC,
                ),
            };
            let (field_label, local_value, remote_value) =
                describe_conflict(store, &stored.conflict, zone)?;
            let deleted_on = deleted_side(&stored.conflict).map(|side| match side {
                Side::Local => ConflictSideDto::Local,
                Side::Remote => ConflictSideDto::Remote,
            });
            Ok(ConflictDto {
                id: stored.id,
                record_type,
                record_id: stored.record_id.to_string(),
                record_title,
                field_label,
                local_value,
                remote_value,
                resolvable: stored.field.is_some(),
                kind: if deleted_on.is_some() {
                    ConflictKindDto::DeleteVsEdit
                } else {
                    ConflictKindDto::Field
                },
                deleted_on,
            })
        })
        .collect()
}

pub fn resolve_conflict(store: &mut Store, id: i64, keep: ConflictKeep) -> CommandResult<()> {
    let choice = match keep {
        ConflictKeep::Local => ConflictChoice::Local,
        ConflictKeep::Remote => ConflictChoice::Remote,
    };
    store.resolve_conflict(id, choice)?;
    Ok(())
}

fn describe_conflict(
    store: &Store,
    conflict: &Conflict,
    zone: Tz,
) -> CommandResult<(String, String, String)> {
    Ok(match conflict {
        Conflict::Field(c) => (
            item_field_label(c.field).into(),
            item_value_text(store, &c.local_value, zone)?,
            item_value_text(store, &c.remote_value, zone)?,
        ),
        Conflict::DeleteVsEdit {
            deleted_side,
            edited_fields,
        } => {
            let edited: Vec<&str> = edited_fields.iter().map(|f| item_field_label(*f)).collect();
            delete_vs_edit(*deleted_side, &edited)
        }
        Conflict::CategoryField(c) => (
            category_field_label(c.field).into(),
            json_text(&c.local_value),
            json_text(&c.remote_value),
        ),
        Conflict::CategoryDeleteVsEdit {
            deleted_side,
            edited_fields,
        } => {
            let edited: Vec<&str> = edited_fields
                .iter()
                .map(|f| category_field_label(*f))
                .collect();
            delete_vs_edit(*deleted_side, &edited)
        }
        Conflict::OccurrenceField(c) => (
            occurrence_field_label(c.field).into(),
            occurrence_value_text(c.field, &c.local_value),
            occurrence_value_text(c.field, &c.remote_value),
        ),
        Conflict::OccurrenceDeleteVsEdit {
            deleted_side,
            edited_fields,
        } => {
            let edited: Vec<&str> = edited_fields
                .iter()
                .map(|f| occurrence_field_label(*f))
                .collect();
            delete_vs_edit(*deleted_side, &edited)
        }
        Conflict::ChecklistField(c) => (
            checklist_field_label(c.field).into(),
            checklist_value_text(c.field, &c.local_value),
            checklist_value_text(c.field, &c.remote_value),
        ),
        Conflict::ChecklistEntryField(c) => (
            checklist_entry_field_label(c.field).into(),
            checklist_entry_value_text(c.field, &c.local_value),
            checklist_entry_value_text(c.field, &c.remote_value),
        ),
    })
}

/// The list's name; the Needs list is shown under its own title.
fn checklist_title(store: &Store, id: Uuid) -> CommandResult<String> {
    Ok(match store.get_checklist(id)? {
        None => "Unknown list".into(),
        Some(list) if list.kind == ChecklistKind::Needs => "Needs".into(),
        Some(list) => list.name,
    })
}

fn checklist_field_label(field: ChecklistField) -> &'static str {
    match field {
        ChecklistField::Kind => "Type",
        ChecklistField::Name => "Name",
        ChecklistField::Position => "Order",
        ChecklistField::Deleted => "Deleted",
    }
}

fn checklist_entry_field_label(field: ChecklistEntryField) -> &'static str {
    match field {
        ChecklistEntryField::ChecklistId => "List",
        ChecklistEntryField::Text => "Text",
        ChecklistEntryField::Done => "Done",
        ChecklistEntryField::Position => "Order",
        ChecklistEntryField::Deleted => "Deleted",
    }
}

fn checklist_value_text(field: ChecklistField, value: &serde_json::Value) -> String {
    match field {
        ChecklistField::Deleted => flag_text(value, "Deleted", "Not deleted"),
        _ => json_text(value),
    }
}

fn checklist_entry_value_text(field: ChecklistEntryField, value: &serde_json::Value) -> String {
    match field {
        ChecklistEntryField::Deleted => flag_text(value, "Deleted", "Not deleted"),
        ChecklistEntryField::Done => flag_text(value, "Done", "Not done"),
        _ => json_text(value),
    }
}

/// A boolean in words; anything else as plain JSON text.
fn flag_text(value: &serde_json::Value, yes: &str, no: &str) -> String {
    match value {
        serde_json::Value::Bool(true) => yes.into(),
        serde_json::Value::Bool(false) => no.into(),
        _ => json_text(value),
    }
}

/// The item's title and the day of the occurrence, e.g. "Pills, Tue 17 Nov 2026".
fn occurrence_title(store: &Store, id: Uuid) -> CommandResult<String> {
    let Some(occurrence) = store.get_occurrence(id)? else {
        return Ok("Unknown occurrence".into());
    };
    let title = store
        .get_item(occurrence.item_id)?
        .map_or_else(|| "Unknown item".into(), |i| i.title);
    Ok(format!(
        "{title}, {}",
        occurrence.date.format("%a %-d %b %Y")
    ))
}

fn occurrence_field_label(field: OccurrenceField) -> &'static str {
    match field {
        OccurrenceField::ItemId => "Reminder",
        OccurrenceField::OccurrenceDate => "Date",
        OccurrenceField::Completed => "Completion",
        OccurrenceField::Deleted => "Deleted",
    }
}

fn occurrence_value_text(field: OccurrenceField, value: &serde_json::Value) -> String {
    match (field, value) {
        (OccurrenceField::Completed, serde_json::Value::Bool(true)) => "Done".into(),
        (OccurrenceField::Completed, serde_json::Value::Bool(false)) => "Not done".into(),
        _ => json_text(value),
    }
}

/// The side that deleted the record, for delete-vs-edit conflicts only.
fn deleted_side(conflict: &Conflict) -> Option<Side> {
    match conflict {
        Conflict::DeleteVsEdit { deleted_side, .. }
        | Conflict::CategoryDeleteVsEdit { deleted_side, .. }
        | Conflict::OccurrenceDeleteVsEdit { deleted_side, .. } => Some(*deleted_side),
        Conflict::Field(_)
        | Conflict::CategoryField(_)
        | Conflict::OccurrenceField(_)
        | Conflict::ChecklistField(_)
        | Conflict::ChecklistEntryField(_) => None,
    }
}

fn delete_vs_edit(deleted_side: Side, edited: &[&str]) -> (String, String, String) {
    let deleted = "Deleted".to_owned();
    let changed = format!("Edited: {}", edited.join(", "));
    match deleted_side {
        Side::Local => ("Deletion".into(), deleted, changed),
        Side::Remote => ("Deletion".into(), changed, deleted),
    }
}

fn item_field_label(field: ItemField) -> &'static str {
    match field {
        ItemField::Kind => "Type",
        ItemField::Title => "Title",
        ItemField::Notes => "Notes",
        ItemField::CategoryId => "Category",
        ItemField::StartsAt => "Date and time",
        ItemField::TimeZone => "Time zone",
        ItemField::TimeMode => "Time zone handling",
        ItemField::Recurrence => "Repeat",
        ItemField::Completed => "Completed",
        ItemField::Deleted => "Deleted",
    }
}

fn category_field_label(field: CategoryField) -> &'static str {
    match field {
        CategoryField::Name => "Name",
        CategoryField::DefaultTimeMode => "Default time zone handling",
        CategoryField::Deleted => "Deleted",
    }
}

fn item_value_text(store: &Store, value: &ItemFieldValue, zone: Tz) -> CommandResult<String> {
    let yes_no = |flag: bool, yes: &str, no: &str| if flag { yes } else { no }.to_owned();
    Ok(match value {
        ItemFieldValue::Kind(ItemKind::Reminder) => "Reminder".into(),
        ItemFieldValue::Kind(ItemKind::Event) => "Event".into(),
        ItemFieldValue::Title(t) => t.clone(),
        ItemFieldValue::Notes(n) => n.clone().unwrap_or_else(|| "No notes".into()),
        ItemFieldValue::CategoryId(None) => "No category".into(),
        ItemFieldValue::CategoryId(Some(id)) => store
            .get_category(*id)?
            .map_or_else(|| "Unknown category".into(), |c| c.name),
        ItemFieldValue::StartsAt(at) => format!(
            "{} ({})",
            at.with_timezone(&zone).format("%Y-%m-%d %H:%M"),
            zone.name()
        ),
        ItemFieldValue::TimeZone(tz) => tz.name().into(),
        ItemFieldValue::TimeMode(mode) => time_mode_label(*mode).into(),
        ItemFieldValue::Recurrence(None) => "Does not repeat".into(),
        ItemFieldValue::Recurrence(Some(r)) => recurrence_summary(&recurrence_dto(r, zone)),
        ItemFieldValue::Completed(c) => yes_no(*c, "Completed", "Not completed"),
        ItemFieldValue::Deleted(d) => yes_no(*d, "Deleted", "Not deleted"),
    })
}

fn json_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(true) => "Yes".into(),
        serde_json::Value::Bool(false) => "No".into(),
        other => other.to_string(),
    }
}

fn time_mode_label(mode: TimeMode) -> &'static str {
    match mode {
        TimeMode::Floating => "Floating",
        TimeMode::Fixed => "Fixed",
    }
}

/// Short English description, e.g. "Every month on the 31st".
pub fn recurrence_summary(recurrence: &RecurrenceDto) -> String {
    let mut text = match &recurrence.frequency {
        FrequencyDto::Daily => "Every day".to_owned(),
        FrequencyDto::Weekly { weekdays } => {
            let days: BTreeSet<WeekdayDto> = weekdays.iter().copied().collect();
            let names: Vec<&str> = days.into_iter().map(weekday_short).collect();
            format!("Every week on {}", names.join(", "))
        }
        FrequencyDto::Monthly { day } => format!("Every month on the {}", ordinal(*day)),
        FrequencyDto::Yearly { month, day } => {
            format!("Every year on {} {day}", month_short(*month))
        }
    };
    if let Some(until) = &recurrence.until {
        text.push_str(&format!(", until {until}"));
    }
    text
}

fn ordinal(n: u8) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

fn weekday_short(day: WeekdayDto) -> &'static str {
    match day {
        WeekdayDto::Mon => "Mon",
        WeekdayDto::Tue => "Tue",
        WeekdayDto::Wed => "Wed",
        WeekdayDto::Thu => "Thu",
        WeekdayDto::Fri => "Fri",
        WeekdayDto::Sat => "Sat",
        WeekdayDto::Sun => "Sun",
    }
}

fn month_short(month: u8) -> &'static str {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    MONTHS
        .get(usize::from(month).wrapping_sub(1))
        .copied()
        .unwrap_or("?")
}

// ----- mapping -----

fn item_from_input(id: Uuid, input: &ItemInput) -> CommandResult<Item> {
    let tz = parse_tz(&input.time_zone)?;
    let date = parse_date(&input.local_date)?;
    let time = NaiveTime::parse_from_str(&input.local_time, "%H:%M")
        .map_err(|_| CommandError::invalid_input(format!("invalid time: {}", input.local_time)))?;
    let starts_at = local_to_utc(tz, date.and_time(time))?;
    let recurrence = input
        .recurrence
        .as_ref()
        .map(|r| recurrence_from_dto(r, tz))
        .transpose()?;
    let notes = input
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned);
    Ok(Item {
        id,
        kind: match input.kind {
            ItemKindDto::Reminder => ItemKind::Reminder,
            ItemKindDto::Event => ItemKind::Event,
        },
        title: input.title.trim().to_owned(),
        notes,
        category_id: input.category_id.as_deref().map(parse_id).transpose()?,
        starts_at,
        time_zone: tz,
        time_mode: time_mode(input.time_mode),
        recurrence,
        completed: false,
        deleted: false,
        revs: FieldRevs::new(),
    })
}

fn item_dto(item: &Item, due: Option<DateTime<Utc>>) -> ItemDto {
    let local = item.starts_at.with_timezone(&item.time_zone);
    ItemDto {
        id: item.id.to_string(),
        kind: match item.kind {
            ItemKind::Reminder => ItemKindDto::Reminder,
            ItemKind::Event => ItemKindDto::Event,
        },
        title: item.title.clone(),
        notes: item.notes.clone(),
        category_id: item.category_id.map(|id| id.to_string()),
        starts_at: iso(item.starts_at),
        local_date: local.format("%Y-%m-%d").to_string(),
        local_time: local.format("%H:%M").to_string(),
        time_zone: item.time_zone.name().to_owned(),
        time_mode: match item.time_mode {
            TimeMode::Floating => TimeModeDto::Floating,
            TimeMode::Fixed => TimeModeDto::Fixed,
        },
        recurrence: item
            .recurrence
            .as_ref()
            .map(|r| recurrence_dto(r, item.time_zone)),
        completed: item.completed,
        due_at: due.map(iso),
    }
}

fn recurrence_from_dto(dto: &RecurrenceDto, tz: Tz) -> CommandResult<Recurrence> {
    let frequency = match &dto.frequency {
        FrequencyDto::Daily => Frequency::Daily,
        FrequencyDto::Weekly { weekdays } => Frequency::Weekly {
            weekdays: weekdays.iter().map(|d| weekday(*d)).collect(),
        },
        FrequencyDto::Monthly { day } => Frequency::Monthly { day: *day },
        FrequencyDto::Yearly { month, day } => Frequency::Yearly {
            month: *month,
            day: *day,
        },
    };
    // The end date is inclusive: the last instant of that day in `tz`.
    let until = match &dto.until {
        Some(date) => {
            let next_day = parse_date(date)?
                .checked_add_days(Days::new(1))
                .ok_or_else(|| CommandError::invalid_input("end date out of range"))?;
            Some(local_to_utc(tz, next_day.and_time(NaiveTime::MIN))? - TimeDelta::seconds(1))
        }
        None => None,
    };
    Ok(Recurrence { frequency, until })
}

fn recurrence_dto(recurrence: &Recurrence, tz: Tz) -> RecurrenceDto {
    let frequency = match &recurrence.frequency {
        Frequency::Daily => FrequencyDto::Daily,
        Frequency::Weekly { weekdays } => FrequencyDto::Weekly {
            weekdays: weekdays.iter().map(|d| weekday_dto(*d)).collect(),
        },
        Frequency::Monthly { day } => FrequencyDto::Monthly { day: *day },
        Frequency::Yearly { month, day } => FrequencyDto::Yearly {
            month: *month,
            day: *day,
        },
    };
    RecurrenceDto {
        frequency,
        until: recurrence
            .until
            .map(|u| u.with_timezone(&tz).format("%Y-%m-%d").to_string()),
    }
}

fn category_dto(category: &Category) -> CategoryDto {
    CategoryDto {
        id: category.id.to_string(),
        name: category.name.clone(),
        default_time_mode: match category.default_time_mode {
            TimeMode::Floating => TimeModeDto::Floating,
            TimeMode::Fixed => TimeModeDto::Fixed,
        },
    }
}

fn time_mode(mode: TimeModeDto) -> TimeMode {
    match mode {
        TimeModeDto::Floating => TimeMode::Floating,
        TimeModeDto::Fixed => TimeMode::Fixed,
    }
}

fn weekday(day: WeekdayDto) -> Weekday {
    match day {
        WeekdayDto::Mon => Weekday::Mon,
        WeekdayDto::Tue => Weekday::Tue,
        WeekdayDto::Wed => Weekday::Wed,
        WeekdayDto::Thu => Weekday::Thu,
        WeekdayDto::Fri => Weekday::Fri,
        WeekdayDto::Sat => Weekday::Sat,
        WeekdayDto::Sun => Weekday::Sun,
    }
}

fn weekday_dto(day: Weekday) -> WeekdayDto {
    match day {
        Weekday::Mon => WeekdayDto::Mon,
        Weekday::Tue => WeekdayDto::Tue,
        Weekday::Wed => WeekdayDto::Wed,
        Weekday::Thu => WeekdayDto::Thu,
        Weekday::Fri => WeekdayDto::Fri,
        Weekday::Sat => WeekdayDto::Sat,
        Weekday::Sun => WeekdayDto::Sun,
    }
}

// ----- helpers -----

/// When the item is due: the single instant of a one-off item (even if
/// past), or the next occurrence after `now` of a recurring one that is not
/// in `done` (item id and occurrence date).
fn due_at(item: &Item, now: DateTime<Utc>, tz: Tz, done: &Done) -> Option<DateTime<Utc>> {
    if item.recurrence.is_none() {
        return next_occurrence(item, DateTime::<Utc>::MIN_UTC, tz);
    }
    next_pending_occurrence(item, now, tz, |date| done.contains(&(item.id, date)))
}

type Done = HashSet<(Uuid, NaiveDate)>;

/// The item as the UI sees it now.
fn current_dto(store: &Store, item: &Item, now: DateTime<Utc>, tz: Tz) -> CommandResult<ItemDto> {
    let done = store.completed_occurrences()?;
    Ok(item_dto(item, due_at(item, now, tz, &done)))
}

fn live_item(store: &Store, id: Uuid) -> CommandResult<Item> {
    store
        .get_item(id)?
        .filter(|i| !i.deleted)
        .ok_or_else(|| CommandError::not_found(format!("item not found: {id}")))
}

fn live_category(store: &Store, id: Uuid) -> CommandResult<Category> {
    store
        .get_category(id)?
        .filter(|c| !c.deleted)
        .ok_or_else(|| CommandError::not_found(format!("category not found: {id}")))
}

fn check_category(store: &Store, id: Option<Uuid>) -> CommandResult<()> {
    match id {
        Some(id) => live_category(store, id)
            .map(|_| ())
            .map_err(|_| CommandError::invalid_input(format!("unknown category: {id}"))),
        None => Ok(()),
    }
}

pub fn parse_tz(name: &str) -> CommandResult<Tz> {
    name.parse::<Tz>()
        .map_err(|_| CommandError::invalid_input(format!("unknown time zone: {name}")))
}

fn parse_id(id: &str) -> CommandResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| CommandError::invalid_input(format!("invalid id: {id}")))
}

fn parse_date(date: &str) -> CommandResult<NaiveDate> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| CommandError::invalid_input(format!("invalid date: {date}")))
}

fn parse_instant(iso: &str) -> CommandResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(iso)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| CommandError::invalid_input(format!("invalid instant: {iso}")))
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Midnight `days_ahead` days after `date`, in `tz`.
fn local_midnight(tz: Tz, date: NaiveDate, days_ahead: u64) -> CommandResult<DateTime<Utc>> {
    let day = date
        .checked_add_days(Days::new(days_ahead))
        .ok_or_else(|| CommandError::invalid_input("date out of range"))?;
    local_to_utc(tz, day.and_time(NaiveTime::MIN))
}

/// Resolves a wall-clock time in `tz` the same way recurrence does: the
/// earlier instant in a DST overlap, shifted forward across a DST gap.
fn local_to_utc(tz: Tz, local: NaiveDateTime) -> CommandResult<DateTime<Utc>> {
    let resolved = match tz.from_local_datetime(&local) {
        LocalResult::Single(t) => Some(t.with_timezone(&Utc)),
        LocalResult::Ambiguous(a, b) => Some(a.min(b).with_timezone(&Utc)),
        LocalResult::None => local
            .checked_sub_signed(TimeDelta::days(1))
            .and_then(|before| tz.offset_from_local_datetime(&before).earliest())
            .and_then(|offset| {
                local.checked_sub_signed(TimeDelta::seconds(i64::from(
                    offset.fix().local_minus_utc(),
                )))
            })
            .map(|utc| Utc.from_utc_datetime(&utc)),
    };
    resolved.ok_or_else(|| CommandError::invalid_input("date and time out of range"))
}
