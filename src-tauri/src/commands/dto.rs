//! Data transfer objects exchanged with the UI (camelCase JSON).
//!
//! Internal core types never cross the command boundary: ids are strings,
//! instants are RFC 3339 UTC strings, wall-clock values are `YYYY-MM-DD` and
//! `HH:MM` strings and time zones are IANA names.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKindDto {
    Reminder,
    Event,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimeModeDto {
    Floating,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WeekdayDto {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "frequency",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FrequencyDto {
    Daily,
    Weekly { weekdays: Vec<WeekdayDto> },
    Monthly { day: u8 },
    Yearly { month: u8, day: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurrenceDto {
    #[serde(flatten)]
    pub frequency: FrequencyDto,
    /// Inclusive last date (`YYYY-MM-DD`) in the item's own time zone.
    #[serde(default)]
    pub until: Option<String>,
}

/// What the editor sends to create or update an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemInput {
    pub kind: ItemKindDto,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub category_id: Option<String>,
    /// Wall-clock date of the first occurrence, `YYYY-MM-DD`.
    pub local_date: String,
    /// Wall-clock time of the first occurrence, `HH:MM`.
    pub local_time: String,
    /// IANA zone the wall-clock values are expressed in. For floating items
    /// this is the zone the user is in while editing.
    pub time_zone: String,
    pub time_mode: TimeModeDto,
    #[serde(default)]
    pub recurrence: Option<RecurrenceDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDto {
    pub id: String,
    pub kind: ItemKindDto,
    pub title: String,
    pub notes: Option<String>,
    pub category_id: Option<String>,
    /// First occurrence, RFC 3339 UTC.
    pub starts_at: String,
    pub local_date: String,
    pub local_time: String,
    pub time_zone: String,
    pub time_mode: TimeModeDto,
    pub recurrence: Option<RecurrenceDto>,
    /// A one-off item is done; for a recurring item, the whole series has
    /// ended (single occurrences are marked done on their own).
    pub completed: bool,
    /// When the item is due next, RFC 3339 UTC: the single instant of a
    /// one-off item (even if past), or the next occurrence of a recurring
    /// one that is not marked done. `None` once a recurrence has ended.
    pub due_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemFilter {
    All,
    Today,
    /// Due after today, within the next 7 days.
    Upcoming,
    Overdue,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListQuery {
    pub filter: ItemFilter,
    #[serde(default)]
    pub category_id: Option<String>,
    pub current_tz: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryDto {
    pub id: String,
    pub name: String,
    pub default_time_mode: TimeModeDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryInput {
    pub name: String,
    pub default_time_mode: TimeModeDto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordTypeDto {
    Item,
    Category,
    /// The done state of one occurrence of a recurring item.
    Occurrence,
    /// A shopping list or the Needs list.
    Checklist,
    /// One entry of a checklist.
    ChecklistEntry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChecklistKindDto {
    Shop,
    Needs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistDto {
    pub id: String,
    pub kind: ChecklistKindDto,
    /// For the Needs list this is the stored constant; the UI shows its own
    /// title.
    pub name: String,
    pub position: String,
    /// Entries not done yet.
    pub open_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistInput {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistEntryDto {
    pub id: String,
    pub checklist_id: String,
    pub text: String,
    pub done: bool,
    pub position: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDto {
    pub id: i64,
    pub record_type: RecordTypeDto,
    pub record_id: String,
    /// Item title or category name, for display.
    pub record_title: String,
    /// Human label of the contested field ("Title", "Deletion", ...).
    pub field_label: String,
    /// Display text of this device's value.
    pub local_value: String,
    /// Display text of the other device's value.
    pub remote_value: String,
    /// `false` for legacy conflicts that carry no field to resolve.
    pub resolvable: bool,
    pub kind: ConflictKindDto,
    /// For delete-vs-edit conflicts: the device that deleted the record.
    pub deleted_on: Option<ConflictSideDto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictKindDto {
    /// The same field holds a different value on each device.
    Field,
    /// One device deleted the record while the other edited it.
    DeleteVsEdit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictSideDto {
    /// This device.
    Local,
    /// The other device.
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictKeep {
    /// Keep this device's value.
    Local,
    /// Keep the other device's value.
    Remote,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OccurrencesQuery {
    /// Preview a stored item...
    #[serde(default)]
    pub item_id: Option<String>,
    /// ...or an unsaved editor draft (takes precedence).
    #[serde(default)]
    pub draft: Option<ItemInput>,
    pub count: usize,
    pub current_tz: String,
}

/// Every occurrence of every live item with `from <= at < to`, past ones
/// included (for the agenda and the overview).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OccurrenceRangeQuery {
    /// RFC 3339 instant, inclusive.
    pub from: String,
    /// RFC 3339 instant, exclusive.
    pub to: String,
    pub current_tz: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OccurrenceDto {
    pub item: ItemDto,
    /// RFC 3339 UTC.
    pub at: String,
    /// This occurrence is done: marked done on its own for a recurring
    /// item, the item's own `completed` for a one-off.
    pub completed: bool,
}
