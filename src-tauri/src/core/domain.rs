//! Domain model: categories, reminders/events and their per-field revisions.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::hlc::Hlc;
use super::recurrence::Recurrence;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    Reminder,
    Event,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reminder => "reminder",
            Self::Event => "event",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Reminder, Self::Event]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

impl TimeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::Fixed => "fixed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Floating, Self::Fixed]
            .into_iter()
            .find(|m| m.as_str() == s)
    }
}

/// How an item's wall-clock time reacts to the user changing time zones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeMode {
    /// Same wall-clock time wherever the user is (routines, medication).
    Floating,
    /// Pinned to the item's original time zone (appointments, calls).
    Fixed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("title must not be empty")]
    EmptyTitle,
    #[error("category name must not be empty")]
    EmptyCategoryName,
    #[error("checklist name must not be empty")]
    EmptyChecklistName,
    #[error("entry text must not be empty")]
    EmptyEntryText,
    #[error("invalid recurrence: {0}")]
    InvalidRecurrence(String),
}

/// Per-field revision map. `F` is the field enum of the record type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldRevs<F: Ord>(BTreeMap<F, Hlc>);

impl<F: Ord + Copy> FieldRevs<F> {
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub fn get(&self, field: F) -> Option<&Hlc> {
        self.0.get(&field)
    }

    pub fn set(&mut self, field: F, rev: Hlc) {
        self.0.insert(field, rev);
    }

    pub fn remove(&mut self, field: F) {
        self.0.remove(&field);
    }

    pub fn iter(&self) -> impl Iterator<Item = (F, &Hlc)> {
        self.0.iter().map(|(f, h)| (*f, h))
    }
}

impl<F: Ord + Copy> Default for FieldRevs<F> {
    fn default() -> Self {
        Self::new()
    }
}

/// Syncable fields of a [`Category`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CategoryField {
    Name,
    DefaultTimeMode,
    Deleted,
}

impl CategoryField {
    pub const ALL: [CategoryField; 3] = [Self::Name, Self::DefaultTimeMode, Self::Deleted];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::DefaultTimeMode => "default_time_mode",
            Self::Deleted => "deleted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub id: Uuid,
    pub name: String,
    pub default_time_mode: TimeMode,
    /// Tombstone: categories are never hard-deleted before sync.
    pub deleted: bool,
    pub revs: FieldRevs<CategoryField>,
}

impl Category {
    pub fn new(
        name: impl Into<String>,
        default_time_mode: TimeMode,
    ) -> Result<Self, ValidationError> {
        let category = Self {
            id: Uuid::new_v4(),
            name: name.into(),
            default_time_mode,
            deleted: false,
            revs: FieldRevs::new(),
        };
        category.validate()?;
        Ok(category)
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::EmptyCategoryName);
        }
        Ok(())
    }

    /// JSON encoding of a single field value (used for the outbox).
    pub fn field_json(&self, field: CategoryField) -> serde_json::Value {
        match field {
            CategoryField::Name => serde_json::json!(self.name),
            CategoryField::DefaultTimeMode => serde_json::json!(self.default_time_mode),
            CategoryField::Deleted => serde_json::json!(self.deleted),
        }
    }
}

/// Fixed id of the single "Needs" list, so every device converges on one row.
pub const NEEDS_LIST_ID: Uuid = uuid::uuid!("6e656564-7300-4000-8000-000000000001");
pub const NEEDS_LIST_NAME: &str = "needs";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecklistKind {
    /// A user-created shopping list.
    Shop,
    /// The single built-in "Needs" list.
    Needs,
}

impl ChecklistKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shop => "shop",
            Self::Needs => "needs",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Shop, Self::Needs]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

/// Syncable fields of a [`Checklist`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ChecklistField {
    Kind,
    Name,
    Position,
    Deleted,
}

impl ChecklistField {
    pub const ALL: [ChecklistField; 4] = [Self::Kind, Self::Name, Self::Position, Self::Deleted];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kind => "kind",
            Self::Name => "name",
            Self::Position => "position",
            Self::Deleted => "deleted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checklist {
    pub id: Uuid,
    pub kind: ChecklistKind,
    pub name: String,
    /// Fractional-index sort key.
    pub position: String,
    pub deleted: bool,
    pub revs: FieldRevs<ChecklistField>,
}

impl Checklist {
    pub fn new(
        kind: ChecklistKind,
        name: impl Into<String>,
        position: impl Into<String>,
    ) -> Result<Self, ValidationError> {
        let list = Self {
            id: Uuid::new_v4(),
            kind,
            name: name.into(),
            position: position.into(),
            deleted: false,
            revs: FieldRevs::new(),
        };
        list.validate()?;
        Ok(list)
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::EmptyChecklistName);
        }
        Ok(())
    }

    /// JSON encoding of a single field value (used for the outbox).
    pub fn field_json(&self, field: ChecklistField) -> serde_json::Value {
        match field {
            ChecklistField::Kind => serde_json::json!(self.kind.as_str()),
            ChecklistField::Name => serde_json::json!(self.name),
            ChecklistField::Position => serde_json::json!(self.position),
            ChecklistField::Deleted => serde_json::json!(self.deleted),
        }
    }
}

/// Syncable fields of a [`ChecklistEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ChecklistEntryField {
    ChecklistId,
    Text,
    Done,
    Position,
    Deleted,
}

impl ChecklistEntryField {
    pub const ALL: [ChecklistEntryField; 5] = [
        Self::ChecklistId,
        Self::Text,
        Self::Done,
        Self::Position,
        Self::Deleted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ChecklistId => "checklist_id",
            Self::Text => "text",
            Self::Done => "done",
            Self::Position => "position",
            Self::Deleted => "deleted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChecklistEntry {
    pub id: Uuid,
    pub checklist_id: Uuid,
    pub text: String,
    pub done: bool,
    /// Fractional-index sort key.
    pub position: String,
    pub deleted: bool,
    pub revs: FieldRevs<ChecklistEntryField>,
}

impl ChecklistEntry {
    pub fn new(
        checklist_id: Uuid,
        text: impl Into<String>,
        position: impl Into<String>,
    ) -> Result<Self, ValidationError> {
        let entry = Self {
            id: Uuid::new_v4(),
            checklist_id,
            text: text.into(),
            done: false,
            position: position.into(),
            deleted: false,
            revs: FieldRevs::new(),
        };
        entry.validate()?;
        Ok(entry)
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.text.trim().is_empty() {
            return Err(ValidationError::EmptyEntryText);
        }
        Ok(())
    }

    /// JSON encoding of a single field value (used for the outbox).
    pub fn field_json(&self, field: ChecklistEntryField) -> serde_json::Value {
        match field {
            ChecklistEntryField::ChecklistId => serde_json::json!(self.checklist_id),
            ChecklistEntryField::Text => serde_json::json!(self.text),
            ChecklistEntryField::Done => serde_json::json!(self.done),
            ChecklistEntryField::Position => serde_json::json!(self.position),
            ChecklistEntryField::Deleted => serde_json::json!(self.deleted),
        }
    }
}

/// Syncable fields of an [`Item`]. Each one carries its own HLC revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ItemField {
    Kind,
    Title,
    Notes,
    CategoryId,
    StartsAt,
    TimeZone,
    TimeMode,
    Recurrence,
    Completed,
    Deleted,
}

impl ItemField {
    pub const ALL: [ItemField; 10] = [
        Self::Kind,
        Self::Title,
        Self::Notes,
        Self::CategoryId,
        Self::StartsAt,
        Self::TimeZone,
        Self::TimeMode,
        Self::Recurrence,
        Self::Completed,
        Self::Deleted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kind => "kind",
            Self::Title => "title",
            Self::Notes => "notes",
            Self::CategoryId => "category_id",
            Self::StartsAt => "starts_at",
            Self::TimeZone => "time_zone",
            Self::TimeMode => "time_mode",
            Self::Recurrence => "recurrence",
            Self::Completed => "completed",
            Self::Deleted => "deleted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }
}

/// The value of one [`ItemField`]; used by merge conflicts and the outbox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ItemFieldValue {
    Kind(ItemKind),
    Title(String),
    Notes(Option<String>),
    CategoryId(Option<Uuid>),
    StartsAt(DateTime<Utc>),
    TimeZone(Tz),
    TimeMode(TimeMode),
    Recurrence(Option<Recurrence>),
    Completed(bool),
    Deleted(bool),
}

impl ItemFieldValue {
    pub fn field(&self) -> ItemField {
        match self {
            Self::Kind(_) => ItemField::Kind,
            Self::Title(_) => ItemField::Title,
            Self::Notes(_) => ItemField::Notes,
            Self::CategoryId(_) => ItemField::CategoryId,
            Self::StartsAt(_) => ItemField::StartsAt,
            Self::TimeZone(_) => ItemField::TimeZone,
            Self::TimeMode(_) => ItemField::TimeMode,
            Self::Recurrence(_) => ItemField::Recurrence,
            Self::Completed(_) => ItemField::Completed,
            Self::Deleted(_) => ItemField::Deleted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: Uuid,
    pub kind: ItemKind,
    pub title: String,
    pub notes: Option<String>,
    pub category_id: Option<Uuid>,
    /// Instant of the first occurrence, in UTC.
    pub starts_at: DateTime<Utc>,
    /// IANA zone the item was authored in.
    pub time_zone: Tz,
    pub time_mode: TimeMode,
    pub recurrence: Option<Recurrence>,
    pub completed: bool,
    /// Tombstone: items are never hard-deleted before sync.
    pub deleted: bool,
    pub revs: FieldRevs<ItemField>,
}

impl Item {
    /// Creates a new item with a client-generated UUID v4 and no revisions yet.
    pub fn new(
        kind: ItemKind,
        title: impl Into<String>,
        starts_at: DateTime<Utc>,
        time_zone: Tz,
        time_mode: TimeMode,
    ) -> Result<Self, ValidationError> {
        let item = Self {
            id: Uuid::new_v4(),
            kind,
            title: title.into(),
            notes: None,
            category_id: None,
            starts_at,
            time_zone,
            time_mode,
            recurrence: None,
            completed: false,
            deleted: false,
            revs: FieldRevs::new(),
        };
        item.validate()?;
        Ok(item)
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.title.trim().is_empty() {
            return Err(ValidationError::EmptyTitle);
        }
        if let Some(recurrence) = &self.recurrence {
            recurrence.validate()?;
        }
        Ok(())
    }

    pub fn field_value(&self, field: ItemField) -> ItemFieldValue {
        match field {
            ItemField::Kind => ItemFieldValue::Kind(self.kind),
            ItemField::Title => ItemFieldValue::Title(self.title.clone()),
            ItemField::Notes => ItemFieldValue::Notes(self.notes.clone()),
            ItemField::CategoryId => ItemFieldValue::CategoryId(self.category_id),
            ItemField::StartsAt => ItemFieldValue::StartsAt(self.starts_at),
            ItemField::TimeZone => ItemFieldValue::TimeZone(self.time_zone),
            ItemField::TimeMode => ItemFieldValue::TimeMode(self.time_mode),
            ItemField::Recurrence => ItemFieldValue::Recurrence(self.recurrence.clone()),
            ItemField::Completed => ItemFieldValue::Completed(self.completed),
            ItemField::Deleted => ItemFieldValue::Deleted(self.deleted),
        }
    }

    pub fn set_field_value(&mut self, value: ItemFieldValue) {
        match value {
            ItemFieldValue::Kind(v) => self.kind = v,
            ItemFieldValue::Title(v) => self.title = v,
            ItemFieldValue::Notes(v) => self.notes = v,
            ItemFieldValue::CategoryId(v) => self.category_id = v,
            ItemFieldValue::StartsAt(v) => self.starts_at = v,
            ItemFieldValue::TimeZone(v) => self.time_zone = v,
            ItemFieldValue::TimeMode(v) => self.time_mode = v,
            ItemFieldValue::Recurrence(v) => self.recurrence = v,
            ItemFieldValue::Completed(v) => self.completed = v,
            ItemFieldValue::Deleted(v) => self.deleted = v,
        }
    }
}

/// Syncable fields of an [`OccurrenceState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum OccurrenceField {
    ItemId,
    OccurrenceDate,
    Completed,
    Deleted,
}

impl OccurrenceField {
    pub const ALL: [OccurrenceField; 4] = [
        Self::ItemId,
        Self::OccurrenceDate,
        Self::Completed,
        Self::Deleted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ItemId => "item_id",
            Self::OccurrenceDate => "occurrence_date",
            Self::Completed => "completed",
            Self::Deleted => "deleted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }
}

/// Namespace of the deterministic occurrence ids (UUID v5).
const OCCURRENCE_NAMESPACE: Uuid = Uuid::from_u128(0x6f1d_2c3a_9b4e_4f7a_8c21_5d0e_3b9a_7c64);

/// The done state of one occurrence of a recurring item, synced as its own
/// record so different occurrences never conflict.
///
/// An occurrence is identified by its item and its calendar date (in the
/// zone the occurrence resolves in: the item's own zone for fixed items, the
/// current zone for floating ones). A recurrence has at most one occurrence
/// per date, and the date, unlike the UTC instant, stays the same when a
/// floating item is seen from another time zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OccurrenceState {
    /// [`OccurrenceState::id_for`] of `item_id` and `date`, so two devices
    /// completing the same occurrence converge on one record.
    pub id: Uuid,
    pub item_id: Uuid,
    pub date: NaiveDate,
    pub completed: bool,
    /// Tombstone: set when the item is deleted.
    pub deleted: bool,
    pub revs: FieldRevs<OccurrenceField>,
}

impl OccurrenceState {
    pub fn id_for(item_id: Uuid, date: NaiveDate) -> Uuid {
        let name = format!("{item_id}/{}", date.format("%Y-%m-%d"));
        Uuid::new_v5(&OCCURRENCE_NAMESPACE, name.as_bytes())
    }

    pub fn new(item_id: Uuid, date: NaiveDate, completed: bool) -> Self {
        Self {
            id: Self::id_for(item_id, date),
            item_id,
            date,
            completed,
            deleted: false,
            revs: FieldRevs::new(),
        }
    }

    /// JSON encoding of a single field value (used for the outbox).
    pub fn field_json(&self, field: OccurrenceField) -> serde_json::Value {
        match field {
            OccurrenceField::ItemId => serde_json::json!(self.item_id.to_string()),
            OccurrenceField::OccurrenceDate => {
                serde_json::json!(self.date.format("%Y-%m-%d").to_string())
            }
            OccurrenceField::Completed => serde_json::json!(self.completed),
            OccurrenceField::Deleted => serde_json::json!(self.deleted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::recurrence::Recurrence;
    use chrono::TimeZone;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, d).unwrap()
    }

    #[test]
    fn occurrence_id_is_a_deterministic_v5_uuid_of_item_and_date() {
        let item = Uuid::new_v4();
        let id = OccurrenceState::id_for(item, day(20));
        assert_eq!(id.get_version_num(), 5);
        // Two devices completing the same occurrence name the same record.
        assert_eq!(OccurrenceState::id_for(item, day(20)), id);
        assert_ne!(OccurrenceState::id_for(item, day(21)), id);
        assert_ne!(OccurrenceState::id_for(Uuid::new_v4(), day(20)), id);
        let state = OccurrenceState::new(item, day(20), true);
        assert_eq!(state.id, id);
        assert!(state.completed && !state.deleted);
    }

    #[test]
    fn occurrence_fields_encode_as_plain_json() {
        let item = Uuid::new_v4();
        let state = OccurrenceState::new(item, day(20), true);
        assert_eq!(
            state.field_json(OccurrenceField::ItemId),
            serde_json::json!(item.to_string())
        );
        assert_eq!(
            state.field_json(OccurrenceField::OccurrenceDate),
            serde_json::json!("2026-11-20")
        );
        assert_eq!(
            state.field_json(OccurrenceField::Completed),
            serde_json::json!(true)
        );
        assert_eq!(
            state.field_json(OccurrenceField::Deleted),
            serde_json::json!(false)
        );
        for field in OccurrenceField::ALL {
            assert_eq!(OccurrenceField::parse(field.as_str()), Some(field));
        }
    }

    fn sample() -> Item {
        Item::new(
            ItemKind::Reminder,
            "Take pills",
            Utc.with_ymd_and_hms(2026, 1, 1, 8, 0, 0).unwrap(),
            chrono_tz::Europe::Madrid,
            TimeMode::Floating,
        )
        .unwrap()
    }

    #[test]
    fn new_item_gets_v4_uuid_and_defaults() {
        let a = sample();
        let b = sample();
        assert_ne!(a.id, b.id);
        assert_eq!(a.id.get_version_num(), 4);
        assert!(!a.completed);
        assert!(!a.deleted);
        assert_eq!(a.notes, None);
        assert_eq!(a.recurrence, None);
    }

    #[test]
    fn rejects_blank_title() {
        let err = Item::new(
            ItemKind::Event,
            "   ",
            Utc::now(),
            chrono_tz::UTC,
            TimeMode::Fixed,
        )
        .unwrap_err();
        assert_eq!(err, ValidationError::EmptyTitle);

        let mut item = sample();
        item.title = String::new();
        assert_eq!(item.validate(), Err(ValidationError::EmptyTitle));
    }

    #[test]
    fn rejects_blank_category_name() {
        assert_eq!(
            Category::new("", TimeMode::Fixed).unwrap_err(),
            ValidationError::EmptyCategoryName
        );
        let cat = Category::new("Health", TimeMode::Floating).unwrap();
        assert_eq!(cat.id.get_version_num(), 4);
        assert!(cat.validate().is_ok());
    }

    #[test]
    fn field_values_round_trip_for_every_field() {
        let source = {
            let mut i = sample();
            i.kind = ItemKind::Event;
            i.title = "Dentist".into();
            i.notes = Some("bring card".into());
            i.category_id = Some(Uuid::new_v4());
            i.starts_at = Utc.with_ymd_and_hms(2027, 5, 2, 9, 30, 0).unwrap();
            i.time_zone = chrono_tz::America::New_York;
            i.time_mode = TimeMode::Fixed;
            i.recurrence = Some(Recurrence::daily());
            i.completed = true;
            i.deleted = true;
            i
        };
        let mut target = sample();
        for field in ItemField::ALL {
            let value = source.field_value(field);
            assert_eq!(value.field(), field);
            target.set_field_value(value);
        }
        target.id = source.id;
        assert_eq!(target, source);
    }

    #[test]
    fn field_revs_track_each_field_independently() {
        let mut revs = FieldRevs::new();
        let rev = Hlc {
            wall_ms: 1,
            counter: 0,
            node: "a".into(),
        };
        revs.set(ItemField::Title, rev.clone());
        assert_eq!(revs.get(ItemField::Title), Some(&rev));
        assert_eq!(revs.get(ItemField::Notes), None);
    }

    #[test]
    fn checklist_rejects_blank_name() {
        assert_eq!(
            Checklist::new(ChecklistKind::Shop, "   ", "a0").unwrap_err(),
            ValidationError::EmptyChecklistName
        );
    }

    #[test]
    fn entry_rejects_blank_text() {
        assert_eq!(
            ChecklistEntry::new(Uuid::new_v4(), "", "a0").unwrap_err(),
            ValidationError::EmptyEntryText
        );
    }

    #[test]
    fn checklist_fields_round_trip() {
        for f in ChecklistField::ALL {
            assert_eq!(ChecklistField::parse(f.as_str()), Some(f));
        }
        for f in ChecklistEntryField::ALL {
            assert_eq!(ChecklistEntryField::parse(f.as_str()), Some(f));
        }
        for k in [ChecklistKind::Shop, ChecklistKind::Needs] {
            assert_eq!(ChecklistKind::parse(k.as_str()), Some(k));
        }
    }

    #[test]
    fn new_entry_is_not_done() {
        let e = ChecklistEntry::new(Uuid::new_v4(), "milk", "a0").unwrap();
        assert!(!e.done);
        assert!(!e.deleted);
    }
}
