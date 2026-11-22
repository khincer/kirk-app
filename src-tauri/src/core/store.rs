//! SQLite persistence with per-field revisions and a durable, idempotent outbox.
//!
//! Every local mutation runs in one transaction that writes the record, bumps
//! the HLC revision of each changed field, appends one outbox entry per changed
//! field and persists the clock, so a crash can never leave them out of step.

use std::collections::HashSet;
use std::path::Path;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use chrono_tz::Tz;
use rusqlite::types::{Type, Value};
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use uuid::Uuid;

use super::domain::{
    Category, CategoryField, FieldRevs, Item, ItemField, ItemKind, OccurrenceField,
    OccurrenceState, TimeMode, ValidationError,
};
use super::hlc::{Hlc, HlcClock};
use super::merge::Conflict;

mod checklists;
mod protected;
mod remote;

pub use protected::{BACKUP_SUFFIX, EXPORT_SUFFIX};
pub use remote::{ApplyReport, ConflictChoice, PushChange, RemoteFieldValue};

pub use super::keys::EncryptionKey;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The key does not decrypt the database (or the file is not a
    /// database). Nothing was written to the file.
    #[error("the database could not be decrypted with the stored key")]
    WrongKey,
    /// The database files and the key do not fit together (for example an
    /// encrypted database without a key). Nothing was deleted.
    #[error("the local database files are in an unexpected state: {0}")]
    FileState(String),
    /// Encrypting a plaintext database produced a copy that does not match
    /// the original; the original was kept.
    #[error("encrypting the local database failed verification: {0}")]
    Migration(String),
    #[error(transparent)]
    Key(#[from] super::keys::KeyError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("record not found: {0}")]
    NotFound(Uuid),
    #[error("record already exists: {0}")]
    AlreadyExists(Uuid),
    #[error("conflict not found: {0}")]
    ConflictNotFound(i64),
    #[error("conflict {0} has no field to resolve (recorded before sync tracking)")]
    UnresolvableConflict(i64),
    #[error("invalid remote data: {0}")]
    InvalidRemote(String),
    #[error(transparent)]
    Validation(#[from] ValidationError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RecordType {
    Item,
    Category,
    /// The done state of one occurrence of a recurring item.
    Occurrence,
    Checklist,
    ChecklistEntry,
}

impl RecordType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Item => "item",
            Self::Category => "category",
            Self::Occurrence => "occurrence",
            Self::Checklist => "checklist",
            Self::ChecklistEntry => "checklist_entry",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Item,
            Self::Category,
            Self::Occurrence,
            Self::Checklist,
            Self::ChecklistEntry,
        ]
        .into_iter()
        .find(|t| t.as_str() == s)
    }
}

/// One pending field change waiting to be pushed to the server.
#[derive(Debug, Clone, PartialEq)]
pub struct OutboxEntry {
    pub id: i64,
    pub record_type: RecordType,
    pub record_id: Uuid,
    pub field: String,
    pub rev: Hlc,
    /// JSON-encoded field value.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredConflict {
    pub id: i64,
    pub record_type: RecordType,
    pub record_id: Uuid,
    /// The field the conflict is about (`deleted` for delete-vs-edit).
    /// `None` only for conflicts saved through [`Store::save_conflicts`].
    pub field: Option<String>,
    pub conflict: Conflict,
}

/// Ordered schema migrations; `PRAGMA user_version` records how many ran.
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE categories (
    id                    TEXT PRIMARY KEY NOT NULL,
    name                  TEXT NOT NULL,
    name_rev              TEXT,
    default_time_mode     TEXT NOT NULL,
    default_time_mode_rev TEXT,
    deleted               INTEGER NOT NULL DEFAULT 0,
    deleted_rev           TEXT
);

CREATE TABLE items (
    id              TEXT PRIMARY KEY NOT NULL,
    kind            TEXT NOT NULL,
    kind_rev        TEXT,
    title           TEXT NOT NULL,
    title_rev       TEXT,
    notes           TEXT,
    notes_rev       TEXT,
    category_id     TEXT,
    category_id_rev TEXT,
    starts_at       TEXT NOT NULL,
    starts_at_rev   TEXT,
    time_zone       TEXT NOT NULL,
    time_zone_rev   TEXT,
    time_mode       TEXT NOT NULL,
    time_mode_rev   TEXT,
    recurrence      TEXT,
    recurrence_rev  TEXT,
    completed       INTEGER NOT NULL DEFAULT 0,
    completed_rev   TEXT,
    deleted         INTEGER NOT NULL DEFAULT 0,
    deleted_rev     TEXT
);
CREATE INDEX items_live_by_start ON items (deleted, starts_at);

CREATE TABLE outbox (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    record_type TEXT NOT NULL,
    record_id   TEXT NOT NULL,
    field       TEXT NOT NULL,
    rev         TEXT NOT NULL,
    value       TEXT NOT NULL,
    UNIQUE (record_id, field, rev)
);

-- Field revisions last acknowledged by the server (the merge base).
CREATE TABLE base_revs (
    record_id TEXT NOT NULL,
    field     TEXT NOT NULL,
    rev       TEXT NOT NULL,
    PRIMARY KEY (record_id, field)
);

CREATE TABLE sync_state (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

CREATE TABLE conflicts (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    record_id  TEXT NOT NULL,
    detail     TEXT NOT NULL,
    created_at TEXT NOT NULL
);
"#,
    r#"
-- Sync conflicts know which field they block and what the server holds, so
-- they can be resolved into a new edit whose base is the server revision.
ALTER TABLE conflicts ADD COLUMN record_type  TEXT NOT NULL DEFAULT 'item';
ALTER TABLE conflicts ADD COLUMN field        TEXT;
ALTER TABLE conflicts ADD COLUMN remote_value TEXT;
ALTER TABLE conflicts ADD COLUMN remote_rev   TEXT;
CREATE UNIQUE INDEX conflicts_open_field ON conflicts (record_id, field)
    WHERE field IS NOT NULL;

-- Fields of records not known locally yet, held until every field arrived
-- (a pull page or a push batch may split a record).
CREATE TABLE remote_staging (
    record_type TEXT NOT NULL,
    record_id   TEXT NOT NULL,
    field       TEXT NOT NULL,
    value       TEXT NOT NULL,
    rev         TEXT NOT NULL,
    PRIMARY KEY (record_id, field)
);
"#,
    r#"
-- Local reminder notifications (device-only, never synced): occurrences
-- already shown, keyed by item and occurrence instant (Unix ms), and the
-- scheduler's own state (time of its last pass).
CREATE TABLE notify_fired (
    item_id       TEXT NOT NULL,
    occurrence_ms INTEGER NOT NULL,
    PRIMARY KEY (item_id, occurrence_ms)
);
CREATE INDEX notify_fired_by_time ON notify_fired (occurrence_ms);

CREATE TABLE notify_state (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
"#,
    r#"
-- Last GitHub results (device-only, never synced): one JSON snapshot of the
-- repositories and review queue, shown while offline or rate limited.
CREATE TABLE github_cache (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
"#,
    r#"
-- Done state of single occurrences of recurring items, synced as records of
-- type `occurrence`. The id is derived from (item_id, occurrence_date), so
-- devices completing the same occurrence write the same record.
CREATE TABLE occurrences (
    id                  TEXT PRIMARY KEY NOT NULL,
    item_id             TEXT NOT NULL,
    item_id_rev         TEXT,
    occurrence_date     TEXT NOT NULL,
    occurrence_date_rev TEXT,
    completed           INTEGER NOT NULL DEFAULT 0,
    completed_rev       TEXT,
    deleted             INTEGER NOT NULL DEFAULT 0,
    deleted_rev         TEXT
);
CREATE INDEX occurrences_by_item ON occurrences (item_id);
"#,
    r#"
-- Undated checklists (shopping lists and the single "Needs" list) and their
-- entries, synced as records of type `checklist` and `checklist_entry`.
CREATE TABLE checklists (
    id           TEXT PRIMARY KEY NOT NULL,
    kind         TEXT NOT NULL,
    kind_rev     TEXT,
    name         TEXT NOT NULL,
    name_rev     TEXT,
    position     TEXT NOT NULL,
    position_rev TEXT,
    deleted      INTEGER NOT NULL DEFAULT 0,
    deleted_rev  TEXT
);

CREATE TABLE checklist_entries (
    id               TEXT PRIMARY KEY NOT NULL,
    checklist_id     TEXT NOT NULL,
    checklist_id_rev TEXT,
    text             TEXT NOT NULL,
    text_rev         TEXT,
    done             INTEGER NOT NULL DEFAULT 0,
    done_rev         TEXT,
    position         TEXT NOT NULL,
    position_rev     TEXT,
    deleted          INTEGER NOT NULL DEFAULT 0,
    deleted_rev      TEXT
);
CREATE INDEX checklist_entries_by_list ON checklist_entries (checklist_id);

-- A migration that adds a record type resets the pull cursor to 0: rows of
-- types this device did not know were skipped, and re-pulling is idempotent
-- (docs/sync.md). A new database has no cursor and keeps none.
UPDATE sync_state SET value = '0' WHERE key = 'server_cursor';
"#,
];

const STATE_NODE_ID: &str = "node_id";
const STATE_LAST_HLC: &str = "last_hlc";
const STATE_SERVER_CURSOR: &str = "server_cursor";
const STATE_OWNER_USER_ID: &str = "owner_user_id";
const STATE_DEFAULTS_SEEDED: &str = "defaults_seeded";
const STATE_LAST_SYNCED_AT: &str = "last_synced_at";
/// Key in `notify_state`: Unix ms of the scheduler's last pass.
const NOTIFY_LAST_RUN: &str = "last_run_ms";
/// Key in `github_cache`: the last fetched snapshot.
const GITHUB_SNAPSHOT: &str = "snapshot";

pub struct Store {
    conn: Connection,
    clock: HlcClock,
    /// Set for a store opened with [`Store::open_protected`]: its file and
    /// key are replaced on [`Store::wipe_all`].
    protected: Option<protected::Protected>,
}

impl Store {
    /// Opens (creating if needed) the database at `path` and runs migrations.
    ///
    /// With a key the file is SQLCipher-encrypted: the key is applied first
    /// and checked before anything is written, so a wrong key fails with
    /// [`StoreError::WrongKey`] and leaves the file as it was. Without a key
    /// the file is plaintext (tests only; the app uses
    /// [`Store::open_protected`]).
    pub fn open(path: impl AsRef<Path>, key: Option<&EncryptionKey>) -> StoreResult<Self> {
        let conn = Connection::open(path)?;
        if let Some(key) = key {
            apply_key(&conn, key)?;
        }
        Self::init(conn)
    }

    pub fn open_in_memory() -> StoreResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> StoreResult<Self> {
        migrate(&mut conn)?;
        let node = match get_state(&conn, STATE_NODE_ID)? {
            Some(node) => node,
            None => {
                let node = Uuid::new_v4().to_string();
                put_state(&conn, STATE_NODE_ID, &node)?;
                node
            }
        };
        let clock = match get_state(&conn, STATE_LAST_HLC)? {
            Some(last) => HlcClock::resume(Hlc {
                node,
                ..parse_hlc(&last)?
            }),
            None => HlcClock::new(node),
        };
        Ok(Self {
            conn,
            clock,
            protected: None,
        })
    }

    pub fn schema_version(&self) -> StoreResult<u32> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    pub fn node_id(&self) -> &str {
        &self.clock.last().node
    }

    fn tick(&mut self) -> Hlc {
        self.clock.tick(Utc::now().timestamp_millis())
    }

    // ----- items -----

    pub fn create_item(&mut self, item: &Item) -> StoreResult<Item> {
        item.validate()?;
        if self.get_item(item.id)?.is_some() {
            return Err(StoreError::AlreadyExists(item.id));
        }
        let rev = self.tick();
        let mut stored = item.clone();
        stored.revs = FieldRevs::new();
        for field in ItemField::ALL {
            stored.revs.set(field, rev.clone());
        }
        let tx = self.conn.transaction()?;
        write_item(&tx, &stored)?;
        for field in ItemField::ALL {
            let value = serde_json::to_string(&stored.field_value(field))?;
            enqueue_outbox(
                &tx,
                RecordType::Item,
                stored.id,
                field.as_str(),
                &rev,
                &value,
            )?;
        }
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(stored)
    }

    /// Applies the field values of `item` to the stored record. Revisions on
    /// `item` are ignored: the store assigns new ones to changed fields only.
    pub fn update_item(&mut self, item: &Item) -> StoreResult<Item> {
        item.validate()?;
        let existing = self
            .get_item(item.id)?
            .ok_or(StoreError::NotFound(item.id))?;
        if !ItemField::ALL
            .into_iter()
            .any(|f| existing.field_value(f) != item.field_value(f))
        {
            return Ok(existing);
        }
        let rev = self.tick();
        let tx = self.conn.transaction()?;
        let updated = write_item_changes(&tx, existing, item, &rev)?;
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(updated)
    }

    /// Tombstones the item and, in the same transaction, the done states of
    /// its occurrences.
    pub fn soft_delete_item(&mut self, id: Uuid) -> StoreResult<Item> {
        let existing = self.get_item(id)?.ok_or(StoreError::NotFound(id))?;
        if existing.deleted {
            return Ok(existing);
        }
        let mut deleted = existing.clone();
        deleted.deleted = true;
        let occurrences = self.item_occurrences(id)?;
        let rev = self.tick();
        let tx = self.conn.transaction()?;
        let updated = write_item_changes(&tx, existing, &deleted, &rev)?;
        for occurrence in occurrences.into_iter().filter(|o| !o.deleted) {
            let mut tombstone = occurrence.clone();
            tombstone.deleted = true;
            write_occurrence_changes(&tx, occurrence, &tombstone, &rev)?;
        }
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(updated)
    }

    /// Returns the item even if it is tombstoned.
    pub fn get_item(&self, id: Uuid) -> StoreResult<Option<Item>> {
        query_item(&self.conn, id)
    }

    /// Live (non-tombstoned) items ordered by `starts_at`.
    pub fn list_items(&self) -> StoreResult<Vec<Item>> {
        let sql = format!(
            "SELECT {} FROM items WHERE deleted = 0 ORDER BY starts_at, id",
            item_columns()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let items = stmt
            .query_map([], item_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(items)
    }

    // ----- occurrence states -----

    /// Marks one occurrence of a live item done or not done. The first change
    /// of an occurrence creates its record; later ones are field edits (an
    /// undo is `completed = false`, not a deletion).
    pub fn set_occurrence_completed(
        &mut self,
        item_id: Uuid,
        date: NaiveDate,
        completed: bool,
    ) -> StoreResult<OccurrenceState> {
        if !self.get_item(item_id)?.is_some_and(|i| !i.deleted) {
            return Err(StoreError::NotFound(item_id));
        }
        let id = OccurrenceState::id_for(item_id, date);
        let Some(existing) = self.get_occurrence(id)? else {
            let rev = self.tick();
            let mut stored = OccurrenceState::new(item_id, date, completed);
            for field in OccurrenceField::ALL {
                stored.revs.set(field, rev.clone());
            }
            let tx = self.conn.transaction()?;
            write_occurrence(&tx, &stored)?;
            for field in OccurrenceField::ALL {
                let value = stored.field_json(field).to_string();
                enqueue_outbox(
                    &tx,
                    RecordType::Occurrence,
                    stored.id,
                    field.as_str(),
                    &rev,
                    &value,
                )?;
            }
            put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
            tx.commit()?;
            return Ok(stored);
        };
        let mut wanted = existing.clone();
        wanted.completed = completed;
        wanted.deleted = false;
        if wanted == existing {
            return Ok(existing);
        }
        let rev = self.tick();
        let tx = self.conn.transaction()?;
        let updated = write_occurrence_changes(&tx, existing, &wanted, &rev)?;
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(updated)
    }

    /// Returns the occurrence state even if it is tombstoned.
    pub fn get_occurrence(&self, id: Uuid) -> StoreResult<Option<OccurrenceState>> {
        query_occurrence(&self.conn, id)
    }

    /// `(item id, occurrence date)` of every live occurrence marked done.
    pub fn completed_occurrences(&self) -> StoreResult<HashSet<(Uuid, NaiveDate)>> {
        let sql = format!(
            "SELECT {} FROM occurrences WHERE deleted = 0 AND completed = 1",
            occurrence_columns()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let done = stmt
            .query_map([], occurrence_from_row)?
            .map(|row| row.map(|o| (o.item_id, o.date)))
            .collect::<Result<_, _>>()?;
        Ok(done)
    }

    /// Every occurrence state of an item, tombstoned ones included.
    fn item_occurrences(&self, item_id: Uuid) -> StoreResult<Vec<OccurrenceState>> {
        let sql = format!(
            "SELECT {} FROM occurrences WHERE item_id = ?1 ORDER BY occurrence_date",
            occurrence_columns()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map([item_id.to_string()], occurrence_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    // ----- categories -----

    pub fn create_category(&mut self, category: &Category) -> StoreResult<Category> {
        category.validate()?;
        if self.get_category(category.id)?.is_some() {
            return Err(StoreError::AlreadyExists(category.id));
        }
        let rev = self.tick();
        let mut stored = category.clone();
        stored.revs = FieldRevs::new();
        for field in CategoryField::ALL {
            stored.revs.set(field, rev.clone());
        }
        let tx = self.conn.transaction()?;
        write_category(&tx, &stored)?;
        for field in CategoryField::ALL {
            let value = stored.field_json(field).to_string();
            enqueue_outbox(
                &tx,
                RecordType::Category,
                stored.id,
                field.as_str(),
                &rev,
                &value,
            )?;
        }
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(stored)
    }

    /// Applies the field values of `category`; revisions on it are ignored.
    pub fn update_category(&mut self, category: &Category) -> StoreResult<Category> {
        category.validate()?;
        let existing = self
            .get_category(category.id)?
            .ok_or(StoreError::NotFound(category.id))?;
        let changed: Vec<CategoryField> = CategoryField::ALL
            .into_iter()
            .filter(|&f| existing.field_json(f) != category.field_json(f))
            .collect();
        if changed.is_empty() {
            return Ok(existing);
        }
        let rev = self.tick();
        let mut updated = existing;
        updated.name = category.name.clone();
        updated.default_time_mode = category.default_time_mode;
        updated.deleted = category.deleted;
        for &field in &changed {
            updated.revs.set(field, rev.clone());
        }
        let tx = self.conn.transaction()?;
        write_category(&tx, &updated)?;
        for field in changed {
            let value = updated.field_json(field).to_string();
            enqueue_outbox(
                &tx,
                RecordType::Category,
                updated.id,
                field.as_str(),
                &rev,
                &value,
            )?;
        }
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn soft_delete_category(&mut self, id: Uuid) -> StoreResult<Category> {
        let mut category = self.get_category(id)?.ok_or(StoreError::NotFound(id))?;
        category.deleted = true;
        self.update_category(&category)
    }

    pub fn get_category(&self, id: Uuid) -> StoreResult<Option<Category>> {
        query_category(&self.conn, id)
    }

    /// Live (non-tombstoned) categories ordered by name.
    pub fn list_categories(&self) -> StoreResult<Vec<Category>> {
        let sql = format!(
            "SELECT {} FROM categories WHERE deleted = 0 ORDER BY name, id",
            category_columns()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let categories = stmt
            .query_map([], category_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(categories)
    }

    // ----- outbox and sync state -----

    pub fn pending_outbox_count(&self) -> StoreResult<u64> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get(0))?;
        Ok(count as u64)
    }

    /// Oldest pending outbox entries first.
    pub fn outbox_batch(&self, limit: usize) -> StoreResult<Vec<OutboxEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, record_type, record_id, field, rev, value FROM outbox ORDER BY id LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let entries = stmt
            .query_map([limit], |row| {
                let record_type: String = row.get(1)?;
                Ok(OutboxEntry {
                    id: row.get(0)?,
                    record_type: RecordType::parse(&record_type).ok_or_else(|| {
                        conversion_error(1, format!("unknown record type {record_type}"))
                    })?,
                    record_id: parse_uuid(2, &row.get::<_, String>(2)?)?,
                    field: row.get(3)?,
                    rev: parse_hlc_col(4, &row.get::<_, String>(4)?)?,
                    value: row.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(entries)
    }

    /// Removes acknowledged entries and records their revisions as the
    /// server-acknowledged base revisions. Older entries for the same field
    /// are removed too: the server now holds a newer value, so they are
    /// superseded. Unknown ids are ignored, so a retried acknowledgement is
    /// harmless.
    pub fn ack_outbox(&mut self, ids: &[i64]) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        {
            let mut select =
                tx.prepare("SELECT record_id, field, rev FROM outbox WHERE id = ?1")?;
            // The server holds exactly the acknowledged revision, so the base
            // is set unconditionally (even if a remote revision sorted higher).
            let mut upsert_base = tx.prepare(
                "INSERT INTO base_revs (record_id, field, rev) VALUES (?1, ?2, ?3)
                 ON CONFLICT (record_id, field) DO UPDATE SET rev = excluded.rev",
            )?;
            let mut delete =
                tx.prepare("DELETE FROM outbox WHERE record_id = ?1 AND field = ?2 AND id <= ?3")?;
            for id in ids {
                let entry = select
                    .query_row([id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })
                    .optional()?;
                if let Some((record_id, field, rev)) = entry {
                    upsert_base.execute(params![record_id, field, rev])?;
                    delete.execute(params![record_id, field, id])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Base revisions last acknowledged by the server for an item.
    pub fn item_base_revs(&self, id: Uuid) -> StoreResult<FieldRevs<ItemField>> {
        let mut stmt = self
            .conn
            .prepare("SELECT field, rev FROM base_revs WHERE record_id = ?1")?;
        let mut revs = FieldRevs::new();
        let rows = stmt.query_map([id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                parse_hlc_col(1, &r.get::<_, String>(1)?)?,
            ))
        })?;
        for row in rows {
            let (field, rev) = row?;
            if let Some(field) = ItemField::parse(&field) {
                revs.set(field, rev);
            }
        }
        Ok(revs)
    }

    pub fn server_cursor(&self) -> StoreResult<Option<String>> {
        get_state(&self.conn, STATE_SERVER_CURSOR)
    }

    pub fn set_server_cursor(&mut self, cursor: &str) -> StoreResult<()> {
        put_state(&self.conn, STATE_SERVER_CURSOR, cursor)
    }

    /// Records with at least one pending change (what the user thinks of as
    /// "unsynced changes"), including changes held by a conflict.
    pub fn pending_record_count(&self) -> StoreResult<u64> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(DISTINCT record_id) FROM outbox", [], |r| {
                    r.get(0)
                })?;
        Ok(count as u64)
    }

    pub fn conflict_count(&self) -> StoreResult<u64> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM conflicts", [], |r| r.get(0))?;
        Ok(count as u64)
    }

    /// The account whose data this database holds; `None` until the first
    /// sign-in (or after [`Store::wipe_all`]).
    pub fn owner_user_id(&self) -> StoreResult<Option<Uuid>> {
        get_state(&self.conn, STATE_OWNER_USER_ID)?
            .map(|id| {
                Uuid::parse_str(&id)
                    .map_err(|_| StoreError::InvalidRemote(format!("invalid owner id {id:?}")))
            })
            .transpose()
    }

    pub fn set_owner_user_id(&mut self, user_id: Uuid) -> StoreResult<()> {
        put_state(&self.conn, STATE_OWNER_USER_ID, &user_id.to_string())
    }

    /// Whether the default categories were offered to this account already.
    pub fn defaults_seeded(&self) -> StoreResult<bool> {
        Ok(get_state(&self.conn, STATE_DEFAULTS_SEEDED)?.is_some())
    }

    pub fn mark_defaults_seeded(&mut self) -> StoreResult<()> {
        put_state(&self.conn, STATE_DEFAULTS_SEEDED, "1")
    }

    /// RFC 3339 time of the last completed sync round.
    pub fn last_synced_at(&self) -> StoreResult<Option<String>> {
        get_state(&self.conn, STATE_LAST_SYNCED_AT)
    }

    pub fn set_last_synced_at(&mut self, at: &str) -> StoreResult<()> {
        put_state(&self.conn, STATE_LAST_SYNCED_AT, at)
    }

    /// Deletes every record (items, categories, occurrence states,
    /// checklists and their entries), pending
    /// change, conflict, base revision, all
    /// sync state (cursor, owner, clock), the notification log and the
    /// GitHub cache, then compacts the file so deleted
    /// pages do not linger on disk. The device gets a new HLC node id.
    ///
    /// A store opened with [`Store::open_protected`] then also deletes its
    /// database file and key and continues in place with a new key and a
    /// new, empty file (PLAN.md "Sign-Out").
    pub fn wipe_all(&mut self) -> StoreResult<()> {
        let node = Uuid::new_v4().to_string();
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM items;
             DELETE FROM categories;
             DELETE FROM occurrences;
             DELETE FROM checklists;
             DELETE FROM checklist_entries;
             DELETE FROM outbox;
             DELETE FROM base_revs;
             DELETE FROM conflicts;
             DELETE FROM remote_staging;
             DELETE FROM sync_state;
             DELETE FROM notify_fired;
             DELETE FROM notify_state;
             DELETE FROM github_cache;",
        )?;
        put_state(&tx, STATE_NODE_ID, &node)?;
        tx.commit()?;
        self.clock = HlcClock::new(node);
        self.conn.execute_batch("VACUUM")?;
        // A protected store also starts over with a new file and key.
        self.reset_protected_files()
    }

    // ----- notification log (local only, not synced) -----

    /// When the reminder scheduler last ran on this device; `None` on a new
    /// install or after a wipe.
    pub fn notify_last_run(&self) -> StoreResult<Option<DateTime<Utc>>> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM notify_state WHERE key = ?1",
                [NOTIFY_LAST_RUN],
                |r| r.get(0),
            )
            .optional()?;
        Ok(value
            .and_then(|v| v.parse::<i64>().ok())
            .and_then(DateTime::from_timestamp_millis))
    }

    /// Occurrences `(item id, instant)` recorded as fired at or after `since`.
    pub fn fired_since(&self, since: DateTime<Utc>) -> StoreResult<Vec<(Uuid, DateTime<Utc>)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_id, occurrence_ms FROM notify_fired WHERE occurrence_ms >= ?1")?;
        let rows = stmt
            .query_map([since.timestamp_millis()], |r| {
                let id: String = r.get(0)?;
                let ms: i64 = r.get(1)?;
                let at = DateTime::from_timestamp_millis(ms)
                    .ok_or_else(|| conversion_error(1, format!("invalid instant {ms}")))?;
                Ok((parse_uuid(0, &id)?, at))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Records one scheduler pass in one transaction: the occurrences it
    /// fired, its time, and drops log rows older than `prune_before` (they
    /// are outside every future window, so the log stays bounded).
    pub fn record_notify_run(
        &mut self,
        fired: &[(Uuid, DateTime<Utc>)],
        ran_at: DateTime<Utc>,
        prune_before: DateTime<Utc>,
    ) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        for (id, at) in fired {
            tx.execute(
                "INSERT OR IGNORE INTO notify_fired (item_id, occurrence_ms) VALUES (?1, ?2)",
                params![id.to_string(), at.timestamp_millis()],
            )?;
        }
        tx.execute(
            "DELETE FROM notify_fired WHERE occurrence_ms < ?1",
            [prune_before.timestamp_millis()],
        )?;
        tx.execute(
            "INSERT INTO notify_state (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![NOTIFY_LAST_RUN, ran_at.timestamp_millis().to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    // ----- GitHub cache (local only, not synced) -----

    /// The last GitHub snapshot (JSON owned by `crate::github`), if any.
    pub fn github_cache(&self) -> StoreResult<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM github_cache WHERE key = ?1",
                [GITHUB_SNAPSHOT],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_github_cache(&mut self, snapshot: &str) -> StoreResult<()> {
        self.conn.execute(
            "INSERT INTO github_cache (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![GITHUB_SNAPSHOT, snapshot],
        )?;
        Ok(())
    }

    pub fn clear_github_cache(&mut self) -> StoreResult<()> {
        self.conn.execute("DELETE FROM github_cache", [])?;
        Ok(())
    }

    // ----- conflicts -----

    pub fn save_conflicts(&mut self, record_id: Uuid, conflicts: &[Conflict]) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        for conflict in conflicts {
            tx.execute(
                "INSERT INTO conflicts (record_id, detail, created_at) VALUES (?1, ?2, ?3)",
                params![record_id.to_string(), serde_json::to_string(conflict)?, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Open (unresolved) conflicts, oldest first.
    pub fn list_conflicts(&self) -> StoreResult<Vec<StoredConflict>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, record_type, record_id, field, detail FROM conflicts ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // A conflict of a record type this build does not know (stored by a
        // newer build) is not shown here.
        rows.into_iter()
            .filter_map(|(id, record_type, record_id, field, detail)| {
                let record_type = RecordType::parse(&record_type)?;
                Some((|| -> StoreResult<StoredConflict> {
                    Ok(StoredConflict {
                        id,
                        record_type,
                        record_id: parse_uuid(2, &record_id)?,
                        field,
                        conflict: serde_json::from_str(&detail)?,
                    })
                })())
            })
            .collect()
    }
}

/// Applies `key` as the first statement on `conn` and checks that it
/// decrypts the file by reading the schema. Reads only, so a wrong key
/// leaves the file as it was.
pub(super) fn apply_key(conn: &Connection, key: &EncryptionKey) -> StoreResult<()> {
    let cipher: Option<String> = conn
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .optional()?;
    if cipher.is_none() {
        return Err(StoreError::FileState(
            "this build has no SQLCipher; refusing to store data unencrypted".into(),
        ));
    }
    let statement = zeroize::Zeroizing::new(format!(
        "PRAGMA key = \"{}\";",
        key.raw_key_literal().as_str()
    ));
    conn.execute_batch(&statement)?;
    match conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    }) {
        Ok(_) => Ok(()),
        Err(err) if err.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) => {
            Err(StoreError::WrongKey)
        }
        Err(err) => Err(err.into()),
    }
}

fn migrate(conn: &mut Connection) -> StoreResult<()> {
    let tx = conn.transaction()?;
    let current: u32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (index + 1) as u32)?;
    }
    tx.commit()?;
    Ok(())
}

fn get_state(conn: &Connection, key: &str) -> StoreResult<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM sync_state WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

fn put_state(conn: &Connection, key: &str, value: &str) -> StoreResult<()> {
    conn.execute(
        "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

/// Appends an outbox entry; returns `false` if the same
/// `(record_id, field, rev)` key was already queued.
fn enqueue_outbox(
    conn: &Connection,
    record_type: RecordType,
    record_id: Uuid,
    field: &str,
    rev: &Hlc,
    value: &str,
) -> StoreResult<bool> {
    let inserted = conn.execute(
        "INSERT OR IGNORE INTO outbox (record_type, record_id, field, rev, value)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            record_type.as_str(),
            record_id.to_string(),
            field,
            rev.to_sortable_string(),
            value
        ],
    )?;
    Ok(inserted == 1)
}

fn query_item(conn: &Connection, id: Uuid) -> StoreResult<Option<Item>> {
    let sql = format!("SELECT {} FROM items WHERE id = ?1", item_columns());
    Ok(conn
        .query_row(&sql, [id.to_string()], item_from_row)
        .optional()?)
}

/// Writes the fields of `item` that differ from `existing` with revision
/// `rev` and queues them; returns the updated record.
fn write_item_changes(
    conn: &Connection,
    existing: Item,
    item: &Item,
    rev: &Hlc,
) -> StoreResult<Item> {
    let changed: Vec<ItemField> = ItemField::ALL
        .into_iter()
        .filter(|&f| existing.field_value(f) != item.field_value(f))
        .collect();
    let mut updated = existing;
    for &field in &changed {
        updated.set_field_value(item.field_value(field));
        updated.revs.set(field, rev.clone());
    }
    write_item(conn, &updated)?;
    for field in changed {
        let value = serde_json::to_string(&updated.field_value(field))?;
        enqueue_outbox(
            conn,
            RecordType::Item,
            updated.id,
            field.as_str(),
            rev,
            &value,
        )?;
    }
    Ok(updated)
}

/// [`write_item_changes`] for an occurrence state.
fn write_occurrence_changes(
    conn: &Connection,
    existing: OccurrenceState,
    wanted: &OccurrenceState,
    rev: &Hlc,
) -> StoreResult<OccurrenceState> {
    let changed: Vec<OccurrenceField> = OccurrenceField::ALL
        .into_iter()
        .filter(|&f| existing.field_json(f) != wanted.field_json(f))
        .collect();
    let mut updated = existing;
    updated.completed = wanted.completed;
    updated.deleted = wanted.deleted;
    for &field in &changed {
        updated.revs.set(field, rev.clone());
    }
    write_occurrence(conn, &updated)?;
    for field in changed {
        let value = updated.field_json(field).to_string();
        enqueue_outbox(
            conn,
            RecordType::Occurrence,
            updated.id,
            field.as_str(),
            rev,
            &value,
        )?;
    }
    Ok(updated)
}

fn query_occurrence(conn: &Connection, id: Uuid) -> StoreResult<Option<OccurrenceState>> {
    let sql = format!(
        "SELECT {} FROM occurrences WHERE id = ?1",
        occurrence_columns()
    );
    Ok(conn
        .query_row(&sql, [id.to_string()], occurrence_from_row)
        .optional()?)
}

fn query_category(conn: &Connection, id: Uuid) -> StoreResult<Option<Category>> {
    let sql = format!(
        "SELECT {} FROM categories WHERE id = ?1",
        category_columns()
    );
    Ok(conn
        .query_row(&sql, [id.to_string()], category_from_row)
        .optional()?)
}

// ----- row encoding -----

fn rev_column(field: &str) -> String {
    format!("{field}_rev")
}

fn columns(fields: impl Iterator<Item = &'static str>) -> String {
    let mut cols = vec!["id".to_owned()];
    for field in fields {
        cols.push(field.to_owned());
        cols.push(rev_column(field));
    }
    cols.join(", ")
}

fn item_columns() -> String {
    columns(ItemField::ALL.into_iter().map(ItemField::as_str))
}

fn category_columns() -> String {
    columns(CategoryField::ALL.into_iter().map(CategoryField::as_str))
}

fn occurrence_columns() -> String {
    columns(
        OccurrenceField::ALL
            .into_iter()
            .map(OccurrenceField::as_str),
    )
}

const DATE_FORMAT: &str = "%Y-%m-%d";

fn write_occurrence(conn: &Connection, occurrence: &OccurrenceState) -> StoreResult<()> {
    let mut values = vec![Value::Text(occurrence.id.to_string())];
    for field in OccurrenceField::ALL {
        values.push(match field {
            OccurrenceField::ItemId => Value::Text(occurrence.item_id.to_string()),
            OccurrenceField::OccurrenceDate => {
                Value::Text(occurrence.date.format(DATE_FORMAT).to_string())
            }
            OccurrenceField::Completed => Value::Integer(i64::from(occurrence.completed)),
            OccurrenceField::Deleted => Value::Integer(i64::from(occurrence.deleted)),
        });
        values.push(rev_value(occurrence.revs.get(field)));
    }
    upsert(conn, "occurrences", &occurrence_columns(), values)
}

fn occurrence_from_row(row: &Row<'_>) -> rusqlite::Result<OccurrenceState> {
    Ok(OccurrenceState {
        id: parse_text(row, "id", |s| Uuid::parse_str(s).ok())?,
        item_id: parse_text(row, "item_id", |s| Uuid::parse_str(s).ok())?,
        date: parse_text(row, "occurrence_date", |s| {
            NaiveDate::parse_from_str(s, DATE_FORMAT).ok()
        })?,
        completed: row.get("completed")?,
        deleted: row.get("deleted")?,
        revs: read_revs(row, OccurrenceField::ALL, OccurrenceField::as_str)?,
    })
}

fn upsert(conn: &Connection, table: &str, cols: &str, values: Vec<Value>) -> StoreResult<()> {
    let placeholders: Vec<String> = (1..=values.len()).map(|i| format!("?{i}")).collect();
    let sql = format!(
        "INSERT OR REPLACE INTO {table} ({cols}) VALUES ({})",
        placeholders.join(", ")
    );
    conn.execute(&sql, params_from_iter(values))?;
    Ok(())
}

fn rev_value(rev: Option<&Hlc>) -> Value {
    rev.map_or(Value::Null, |r| Value::Text(r.to_sortable_string()))
}

fn opt_text(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::Text)
}

fn format_instant(at: DateTime<Utc>) -> String {
    // Fixed width so lexicographic order equals chronological order.
    at.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn item_field_value(item: &Item, field: ItemField) -> StoreResult<Value> {
    Ok(match field {
        ItemField::Kind => Value::Text(item.kind.as_str().to_owned()),
        ItemField::Title => Value::Text(item.title.clone()),
        ItemField::Notes => opt_text(item.notes.clone()),
        ItemField::CategoryId => opt_text(item.category_id.map(|id| id.to_string())),
        ItemField::StartsAt => Value::Text(format_instant(item.starts_at)),
        ItemField::TimeZone => Value::Text(item.time_zone.name().to_owned()),
        ItemField::TimeMode => Value::Text(item.time_mode.as_str().to_owned()),
        ItemField::Recurrence => opt_text(
            item.recurrence
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        ),
        ItemField::Completed => Value::Integer(i64::from(item.completed)),
        ItemField::Deleted => Value::Integer(i64::from(item.deleted)),
    })
}

fn write_item(conn: &Connection, item: &Item) -> StoreResult<()> {
    let mut values = vec![Value::Text(item.id.to_string())];
    for field in ItemField::ALL {
        values.push(item_field_value(item, field)?);
        values.push(rev_value(item.revs.get(field)));
    }
    upsert(conn, "items", &item_columns(), values)
}

fn write_category(conn: &Connection, category: &Category) -> StoreResult<()> {
    let mut values = vec![Value::Text(category.id.to_string())];
    for field in CategoryField::ALL {
        values.push(match field {
            CategoryField::Name => Value::Text(category.name.clone()),
            CategoryField::DefaultTimeMode => {
                Value::Text(category.default_time_mode.as_str().to_owned())
            }
            CategoryField::Deleted => Value::Integer(i64::from(category.deleted)),
        });
        values.push(rev_value(category.revs.get(field)));
    }
    upsert(conn, "categories", &category_columns(), values)
}

// ----- row decoding -----

fn conversion_error(column: usize, message: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, Type::Text, message.into())
}

fn column_index(row: &Row<'_>, name: &str) -> rusqlite::Result<usize> {
    row.as_ref().column_index(name)
}

fn parse_uuid(column: usize, s: &str) -> rusqlite::Result<Uuid> {
    Uuid::parse_str(s).map_err(|e| conversion_error(column, e.to_string()))
}

fn parse_hlc_col(column: usize, s: &str) -> rusqlite::Result<Hlc> {
    s.parse()
        .map_err(|e: super::hlc::ParseHlcError| conversion_error(column, e.to_string()))
}

fn parse_hlc(s: &str) -> StoreResult<Hlc> {
    Ok(parse_hlc_col(0, s)?)
}

fn read_revs<F: Ord + Copy>(
    row: &Row<'_>,
    fields: impl IntoIterator<Item = F>,
    name: fn(F) -> &'static str,
) -> rusqlite::Result<FieldRevs<F>> {
    let mut revs = FieldRevs::new();
    for field in fields {
        let column = rev_column(name(field));
        if let Some(rev) = row.get::<_, Option<String>>(column.as_str())? {
            revs.set(field, parse_hlc_col(column_index(row, &column)?, &rev)?);
        }
    }
    Ok(revs)
}

fn parse_text<T>(
    row: &Row<'_>,
    name: &str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    let raw: String = row.get(name)?;
    parse(&raw).ok_or_else(|| {
        let index = column_index(row, name).unwrap_or(0);
        conversion_error(index, format!("invalid value {raw:?} in column {name}"))
    })
}

fn item_from_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    let recurrence = row
        .get::<_, Option<String>>("recurrence")?
        .map(|json| serde_json::from_str(&json))
        .transpose()
        .map_err(|e| {
            conversion_error(column_index(row, "recurrence").unwrap_or(0), e.to_string())
        })?;
    let category_id = row
        .get::<_, Option<String>>("category_id")?
        .map(|s| parse_uuid(column_index(row, "category_id")?, &s))
        .transpose()?;
    Ok(Item {
        id: parse_text(row, "id", |s| Uuid::parse_str(s).ok())?,
        kind: parse_text(row, "kind", ItemKind::parse)?,
        title: row.get("title")?,
        notes: row.get("notes")?,
        category_id,
        starts_at: parse_text(row, "starts_at", |s| {
            DateTime::parse_from_rfc3339(s)
                .ok()
                .map(|t| t.with_timezone(&Utc))
        })?,
        time_zone: parse_text(row, "time_zone", |s| s.parse::<Tz>().ok())?,
        time_mode: parse_text(row, "time_mode", TimeMode::parse)?,
        recurrence,
        completed: row.get("completed")?,
        deleted: row.get("deleted")?,
        revs: read_revs(row, ItemField::ALL, ItemField::as_str)?,
    })
}

fn category_from_row(row: &Row<'_>) -> rusqlite::Result<Category> {
    Ok(Category {
        id: parse_text(row, "id", |s| Uuid::parse_str(s).ok())?,
        name: row.get("name")?,
        default_time_mode: parse_text(row, "default_time_mode", TimeMode::parse)?,
        deleted: row.get("deleted")?,
        revs: read_revs(row, CategoryField::ALL, CategoryField::as_str)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::{
        Checklist, ChecklistEntry, ChecklistField, ChecklistKind, ItemFieldValue, ItemKind,
        TimeMode,
    };
    use crate::core::merge::FieldConflict;
    use crate::core::recurrence::Recurrence;
    use chrono::{NaiveDate, TimeZone, Utc};
    use std::collections::HashSet;

    fn new_item(title: &str, day: u32) -> Item {
        Item::new(
            ItemKind::Reminder,
            title,
            Utc.with_ymd_and_hms(2026, 3, day, 9, 0, 0).unwrap(),
            chrono_tz::Europe::Madrid,
            TimeMode::Floating,
        )
        .unwrap()
    }

    fn full_item() -> Item {
        let mut item = new_item("Dentist", 4);
        item.kind = ItemKind::Event;
        item.notes = Some("bring insurance card".into());
        item.category_id = Some(Uuid::new_v4());
        item.time_mode = TimeMode::Fixed;
        item.recurrence = Some(Recurrence::monthly(31).unwrap());
        item
    }

    #[test]
    fn wipe_all_empties_every_table_and_starts_a_new_node() {
        let mut store = Store::open_in_memory().unwrap();
        let owner = Uuid::new_v4();
        store.set_owner_user_id(owner).unwrap();
        store.mark_defaults_seeded().unwrap();
        store.set_last_synced_at("2026-11-18T10:00:00Z").unwrap();
        let item = store.create_item(&new_item("Private", 4)).unwrap();
        store
            .create_category(&Category::new("Work", TimeMode::Fixed).unwrap())
            .unwrap();
        store.set_server_cursor("42").unwrap();
        let list = store
            .create_checklist(&shop_list("Groceries", "U"))
            .unwrap();
        store
            .create_entry(&ChecklistEntry::new(list.id, "Milk", "U").unwrap())
            .unwrap();
        store
            .save_conflicts(
                item.id,
                &[Conflict::DeleteVsEdit {
                    deleted_side: crate::core::merge::Side::Remote,
                    edited_fields: vec![ItemField::Notes],
                }],
            )
            .unwrap();
        let old_node = store.node_id().to_owned();

        store.wipe_all().unwrap();

        assert!(store.list_items().unwrap().is_empty());
        assert!(store.get_item(item.id).unwrap().is_none());
        assert!(store.list_categories().unwrap().is_empty());
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        assert_eq!(store.conflict_count().unwrap(), 0);
        assert_eq!(store.server_cursor().unwrap(), None);
        assert_eq!(store.owner_user_id().unwrap(), None);
        assert!(!store.defaults_seeded().unwrap());
        assert_eq!(store.last_synced_at().unwrap(), None);
        assert_eq!(store.item_base_revs(item.id).unwrap(), FieldRevs::new());
        assert_ne!(store.node_id(), old_node);
        assert!(store.get_checklist(list.id).unwrap().is_none());
        assert_every_table_wiped(&store);
        // Still usable afterwards.
        store.create_item(&new_item("Next", 5)).unwrap();
    }

    /// Every table is empty after a wipe, except `sync_state`, which holds
    /// only the new node id. Enumerates the schema so a new table cannot be
    /// missed by `wipe_all`.
    fn assert_every_table_wiped(store: &Store) {
        let mut stmt = store
            .conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap();
        let tables: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            tables.iter().any(|t| t == "checklist_entries"),
            "{tables:?}"
        );
        for table in &tables {
            let rows: i64 = store
                .conn
                .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |r| {
                    r.get(0)
                })
                .unwrap();
            let expected = if table == "sync_state" { 1 } else { 0 };
            assert_eq!(rows, expected, "rows left in {table}");
        }
        let kept: String = store
            .conn
            .query_row("SELECT key FROM sync_state", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, STATE_NODE_ID);
    }

    #[test]
    fn wipe_all_persists_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        {
            let mut store = Store::open(&path, None).unwrap();
            store.create_item(&new_item("Private", 4)).unwrap();
            store.wipe_all().unwrap();
        }
        let store = Store::open(&path, None).unwrap();
        assert!(store.list_items().unwrap().is_empty());
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
    }

    #[test]
    fn owner_user_id_round_trips() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.owner_user_id().unwrap(), None);
        let owner = Uuid::new_v4();
        store.set_owner_user_id(owner).unwrap();
        assert_eq!(store.owner_user_id().unwrap(), Some(owner));
    }

    #[test]
    fn pending_record_count_counts_records_not_fields() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.pending_record_count().unwrap(), 0);
        let item = store.create_item(&new_item("One", 4)).unwrap();
        store.create_item(&new_item("Two", 5)).unwrap();
        let mut edited = item.clone();
        edited.title = "One, edited".into();
        store.update_item(&edited).unwrap();
        assert_eq!(store.pending_record_count().unwrap(), 2);
        assert!(store.pending_outbox_count().unwrap() > 2);
    }

    fn shop_list(name: &str, position: &str) -> Checklist {
        Checklist::new(ChecklistKind::Shop, name, position).unwrap()
    }

    fn entry_ids(store: &Store, list: Uuid) -> Vec<Uuid> {
        store
            .list_entries(list)
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect()
    }

    #[test]
    fn checklist_crud_enqueues_every_field() {
        let mut store = Store::open_in_memory().unwrap();
        let list = store
            .create_checklist(&shop_list("Groceries", "m"))
            .unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 4);
        assert_eq!(store.get_checklist(list.id).unwrap(), Some(list.clone()));
        assert!(list.revs.get(ChecklistField::Name).is_some());
        assert!(matches!(
            store.create_checklist(&list),
            Err(StoreError::AlreadyExists(_))
        ));
        store.soft_delete_checklist(list.id).unwrap();
        assert!(store.list_checklists().unwrap().is_empty());
        assert!(store.get_checklist(list.id).unwrap().unwrap().deleted);
    }

    #[test]
    fn update_checklist_enqueues_only_changed_fields() {
        let mut store = Store::open_in_memory().unwrap();
        let mut list = store
            .create_checklist(&shop_list("Groceries", "m"))
            .unwrap();
        let before = store.pending_outbox_count().unwrap();
        assert_eq!(store.update_checklist(&list).unwrap(), list);
        assert_eq!(store.pending_outbox_count().unwrap(), before);
        list.name = "Market".into();
        let updated = store.update_checklist(&list).unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), before + 1);
        assert_eq!(
            store.get_checklist(list.id).unwrap().unwrap().name,
            "Market"
        );
        assert!(updated.revs.get(ChecklistField::Name) > updated.revs.get(ChecklistField::Kind));
    }

    #[test]
    fn list_checklists_orders_by_position() {
        let mut store = Store::open_in_memory().unwrap();
        let b = store.create_checklist(&shop_list("B", "b")).unwrap();
        let c = store.create_checklist(&shop_list("C", "c")).unwrap();
        let a = store.create_checklist(&shop_list("A", "a")).unwrap();
        let ids: Vec<Uuid> = store
            .list_checklists()
            .unwrap()
            .iter()
            .map(|l| l.id)
            .collect();
        assert_eq!(ids, vec![a.id, b.id, c.id]);
    }

    #[test]
    fn entries_crud_and_tombstones() {
        let mut store = Store::open_in_memory().unwrap();
        let list = store
            .create_checklist(&shop_list("Groceries", "m"))
            .unwrap();
        let other = store.create_checklist(&shop_list("Other", "n")).unwrap();
        let outbox = store.pending_outbox_count().unwrap();
        let second = store
            .create_entry(&ChecklistEntry::new(list.id, "Milk", "b").unwrap())
            .unwrap();
        let first = store
            .create_entry(&ChecklistEntry::new(list.id, "Eggs", "a").unwrap())
            .unwrap();
        store
            .create_entry(&ChecklistEntry::new(other.id, "Salt", "a").unwrap())
            .unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), outbox + 15);
        assert_eq!(entry_ids(&store, list.id), vec![first.id, second.id]);

        let mut done = first.clone();
        done.done = true;
        let before = store.pending_outbox_count().unwrap();
        store.update_entry(&done).unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), before + 1);
        assert!(store.get_entry(first.id).unwrap().unwrap().done);

        store.soft_delete_entry(second.id).unwrap();
        assert_eq!(entry_ids(&store, list.id), vec![first.id]);
        assert!(store.get_entry(second.id).unwrap().unwrap().deleted);
    }

    #[test]
    fn migration_upgrades_existing_db() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kirk.db");
        {
            let conn = Connection::open(&path).unwrap();
            let previous = MIGRATIONS.len() - 1;
            for sql in &MIGRATIONS[..previous] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", previous as u32)
                .unwrap();
            conn.execute(
                "INSERT INTO categories (id, name, default_time_mode) VALUES (?1, 'Home', 'floating')",
                [Uuid::new_v4().to_string()],
            )
            .unwrap();
        }
        let mut store = Store::open(&path, None).unwrap();
        assert_eq!(store.schema_version().unwrap(), MIGRATIONS.len() as u32);
        assert_eq!(store.list_categories().unwrap().len(), 1);
        let list = store
            .create_checklist(&shop_list("Groceries", "m"))
            .unwrap();
        store
            .create_entry(&ChecklistEntry::new(list.id, "Milk", "a").unwrap())
            .unwrap();
        assert_eq!(store.list_entries(list.id).unwrap().len(), 1);
    }

    /// Rows of record types a device did not know were skipped on pull; the
    /// migration that adds checklists pulls everything again.
    #[test]
    fn checklist_migration_resets_pull_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kirk.db");
        {
            let conn = Connection::open(&path).unwrap();
            let previous = MIGRATIONS.len() - 1;
            assert!(MIGRATIONS[previous].contains("CREATE TABLE checklists"));
            for sql in &MIGRATIONS[..previous] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", previous as u32)
                .unwrap();
            put_state(&conn, STATE_SERVER_CURSOR, "42").unwrap();
        }
        let store = Store::open(&path, None).unwrap();
        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("0"));
    }

    #[test]
    fn checklist_migration_on_a_new_database_stores_no_cursor() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.server_cursor().unwrap(), None);
    }

    #[test]
    fn open_in_memory_runs_migrations() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.schema_version().unwrap(), MIGRATIONS.len() as u32);
        assert!(!store.node_id().is_empty());
    }

    fn test_key(byte: u8) -> EncryptionKey {
        EncryptionKey::from_bytes([byte; 32])
    }

    #[test]
    fn encrypted_file_has_no_plaintext_and_needs_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        {
            let mut store = Store::open(&path, Some(&test_key(7))).unwrap();
            store.create_item(&new_item("Secret dentist", 4)).unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.starts_with(b"SQLite format 3"));
        assert!(
            !bytes
                .windows(b"Secret dentist".len())
                .any(|w| w == b"Secret dentist"),
            "item title is visible in the file"
        );
        assert!(Store::open(&path, None).is_err());

        let store = Store::open(&path, Some(&test_key(7))).unwrap();
        assert_eq!(store.list_items().unwrap()[0].title, "Secret dentist");
    }

    #[test]
    fn wrong_key_is_reported_and_leaves_the_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        {
            let mut store = Store::open(&path, Some(&test_key(7))).unwrap();
            store.create_item(&new_item("Private", 4)).unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let err = Store::open(&path, Some(&test_key(8))).err().unwrap();
        assert!(matches!(err, StoreError::WrongKey), "got {err:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        // A plaintext database opened with a key is not decryptable either.
        let plain = dir.path().join("plain.sqlite");
        Store::open(&plain, None).unwrap();
        let err = Store::open(&plain, Some(&test_key(7))).err().unwrap();
        assert!(matches!(err, StoreError::WrongKey), "got {err:?}");
    }

    #[test]
    fn create_and_get_item_round_trips_every_field() {
        let mut store = Store::open_in_memory().unwrap();
        let item = full_item();
        let stored = store.create_item(&item).unwrap();
        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert_eq!(loaded, stored);
        assert_eq!(loaded.title, "Dentist");
        assert_eq!(loaded.recurrence, item.recurrence);
        assert_eq!(loaded.time_zone, chrono_tz::Europe::Madrid);
        for field in ItemField::ALL {
            assert!(
                loaded.revs.get(field).is_some(),
                "missing rev for {field:?}"
            );
        }
    }

    #[test]
    fn create_enqueues_one_outbox_entry_per_field() {
        let mut store = Store::open_in_memory().unwrap();
        store.create_item(&new_item("a", 1)).unwrap();
        assert_eq!(
            store.pending_outbox_count().unwrap(),
            ItemField::ALL.len() as u64
        );
    }

    #[test]
    fn create_rejects_invalid_item_and_duplicates() {
        let mut store = Store::open_in_memory().unwrap();
        let mut bad = new_item("a", 1);
        bad.title = " ".into();
        assert!(matches!(
            store.create_item(&bad),
            Err(StoreError::Validation(_))
        ));
        assert_eq!(store.pending_outbox_count().unwrap(), 0);

        let item = new_item("a", 1);
        store.create_item(&item).unwrap();
        assert!(
            matches!(store.create_item(&item), Err(StoreError::AlreadyExists(id)) if id == item.id)
        );
    }

    #[test]
    fn update_bumps_only_changed_field_revisions() {
        let mut store = Store::open_in_memory().unwrap();
        let created = store.create_item(&new_item("a", 1)).unwrap();
        let before = store.pending_outbox_count().unwrap();

        let mut edited = created.clone();
        edited.title = "b".into();
        let updated = store.update_item(&edited).unwrap();

        assert_eq!(updated.title, "b");
        assert!(updated.revs.get(ItemField::Title) > created.revs.get(ItemField::Title));
        assert_eq!(
            updated.revs.get(ItemField::Notes),
            created.revs.get(ItemField::Notes)
        );
        assert_eq!(store.pending_outbox_count().unwrap(), before + 1);
        assert_eq!(store.get_item(created.id).unwrap().unwrap(), updated);
    }

    #[test]
    fn update_without_changes_is_a_no_op() {
        let mut store = Store::open_in_memory().unwrap();
        let created = store.create_item(&new_item("a", 1)).unwrap();
        let before = store.pending_outbox_count().unwrap();
        assert_eq!(store.update_item(&created).unwrap(), created);
        assert_eq!(store.pending_outbox_count().unwrap(), before);
    }

    #[test]
    fn update_ignores_caller_supplied_revisions() {
        let mut store = Store::open_in_memory().unwrap();
        let created = store.create_item(&new_item("a", 1)).unwrap();
        let mut forged = created.clone();
        forged.revs = FieldRevs::new();
        let updated = store.update_item(&forged).unwrap();
        assert_eq!(updated.revs, created.revs);
    }

    #[test]
    fn update_and_delete_unknown_item_fail_with_not_found() {
        let mut store = Store::open_in_memory().unwrap();
        let item = new_item("a", 1);
        assert!(matches!(store.update_item(&item), Err(StoreError::NotFound(id)) if id == item.id));
        assert!(matches!(
            store.soft_delete_item(item.id),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn soft_deleted_items_are_tombstoned_and_hidden_from_list() {
        let mut store = Store::open_in_memory().unwrap();
        let keep = store.create_item(&new_item("keep", 2)).unwrap();
        let gone = store.create_item(&new_item("gone", 1)).unwrap();
        let before = store.pending_outbox_count().unwrap();

        let deleted = store.soft_delete_item(gone.id).unwrap();
        assert!(deleted.deleted);

        let ids: Vec<Uuid> = store.list_items().unwrap().iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![keep.id]);
        assert!(store.get_item(gone.id).unwrap().unwrap().deleted);
        assert_eq!(store.pending_outbox_count().unwrap(), before + 1);
    }

    #[test]
    fn list_items_is_ordered_by_start() {
        let mut store = Store::open_in_memory().unwrap();
        let late = store.create_item(&new_item("late", 20)).unwrap();
        let early = store.create_item(&new_item("early", 3)).unwrap();
        let ids: Vec<Uuid> = store.list_items().unwrap().iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![early.id, late.id]);
    }

    #[test]
    fn categories_support_crud_and_tombstones() {
        let mut store = Store::open_in_memory().unwrap();
        let health = store
            .create_category(&Category::new("Health", TimeMode::Floating).unwrap())
            .unwrap();
        let work = store
            .create_category(&Category::new("Appointments", TimeMode::Fixed).unwrap())
            .unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 6);

        let mut renamed = health.clone();
        renamed.name = "Medication".into();
        let renamed = store.update_category(&renamed).unwrap();
        assert!(renamed.revs.get(CategoryField::Name) > health.revs.get(CategoryField::Name));
        assert_eq!(
            renamed.revs.get(CategoryField::DefaultTimeMode),
            health.revs.get(CategoryField::DefaultTimeMode)
        );
        assert_eq!(
            store.get_category(health.id).unwrap().unwrap().name,
            "Medication"
        );

        store.soft_delete_category(work.id).unwrap();
        let names: Vec<String> = store
            .list_categories()
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, vec!["Medication".to_owned()]);
        assert!(store.get_category(work.id).unwrap().unwrap().deleted);
    }

    #[test]
    fn outbox_insert_is_idempotent_per_record_field_and_rev() {
        let store = Store::open_in_memory().unwrap();
        let id = Uuid::new_v4();
        let rev = Hlc {
            wall_ms: 5,
            counter: 0,
            node: "n".into(),
        };
        assert!(enqueue_outbox(&store.conn, RecordType::Item, id, "title", &rev, "\"x\"").unwrap());
        assert!(
            !enqueue_outbox(&store.conn, RecordType::Item, id, "title", &rev, "\"x\"").unwrap()
        );
        assert_eq!(store.pending_outbox_count().unwrap(), 1);

        let newer = Hlc { wall_ms: 6, ..rev };
        assert!(
            enqueue_outbox(&store.conn, RecordType::Item, id, "title", &newer, "\"y\"").unwrap()
        );
        assert_eq!(store.pending_outbox_count().unwrap(), 2);
    }

    #[test]
    fn outbox_batch_and_ack_drain_queue_and_record_base_revisions() {
        let mut store = Store::open_in_memory().unwrap();
        let item = store.create_item(&new_item("a", 1)).unwrap();

        let batch = store.outbox_batch(3).unwrap();
        assert_eq!(batch.len(), 3);
        assert!(batch.windows(2).all(|w| w[0].id < w[1].id));
        assert!(
            batch
                .iter()
                .all(|e| e.record_id == item.id && e.record_type == RecordType::Item)
        );
        let title = store
            .outbox_batch(100)
            .unwrap()
            .into_iter()
            .find(|e| e.field == "title")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<ItemFieldValue>(&title.value).unwrap(),
            ItemFieldValue::Title("a".into())
        );

        let all: Vec<i64> = store
            .outbox_batch(100)
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect();
        store.ack_outbox(&all).unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        // Acking again (a retried response) is harmless.
        store.ack_outbox(&all).unwrap();

        let base = store.item_base_revs(item.id).unwrap();
        assert_eq!(base, item.revs);
    }

    #[test]
    fn server_cursor_round_trips() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.server_cursor().unwrap(), None);
        store.set_server_cursor("cursor-1").unwrap();
        store.set_server_cursor("cursor-2").unwrap();
        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("cursor-2"));
    }

    #[test]
    fn conflicts_are_stored_and_listed() {
        let mut store = Store::open_in_memory().unwrap();
        let id = Uuid::new_v4();
        let conflict = Conflict::Field(FieldConflict {
            field: ItemField::Title,
            local_value: ItemFieldValue::Title("a".into()),
            remote_value: ItemFieldValue::Title("b".into()),
        });
        store
            .save_conflicts(id, std::slice::from_ref(&conflict))
            .unwrap();
        let listed = store.list_conflicts().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].record_id, id);
        assert_eq!(listed[0].conflict, conflict);
    }

    #[test]
    fn data_persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kirk.db");

        let (item, category, node, last_rev) = {
            let mut store = Store::open(&path, None).unwrap();
            let category = store
                .create_category(&Category::new("Health", TimeMode::Floating).unwrap())
                .unwrap();
            let mut item = full_item();
            item.category_id = Some(category.id);
            let item = store.create_item(&item).unwrap();
            store.set_server_cursor("c-42").unwrap();
            let last = item.revs.get(ItemField::Title).cloned().unwrap();
            (item, category, store.node_id().to_owned(), last)
        };

        let mut store = Store::open(&path, None).unwrap();
        assert_eq!(store.get_item(item.id).unwrap().unwrap(), item);
        assert_eq!(store.get_category(category.id).unwrap().unwrap(), category);
        assert_eq!(store.pending_outbox_count().unwrap(), 13);
        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("c-42"));
        assert_eq!(store.node_id(), node);

        // The clock resumes: new revisions sort after everything persisted.
        let mut edited = item.clone();
        edited.title = "after reopen".into();
        let edited = store.update_item(&edited).unwrap();
        assert!(edited.revs.get(ItemField::Title).unwrap() > &last_rev);
    }

    #[test]
    fn migrations_are_idempotent_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kirk.db");
        let item = {
            let mut store = Store::open(&path, None).unwrap();
            store.create_item(&new_item("a", 1)).unwrap()
        };
        for _ in 0..3 {
            let store = Store::open(&path, None).unwrap();
            assert_eq!(store.schema_version().unwrap(), MIGRATIONS.len() as u32);
            assert_eq!(store.list_items().unwrap(), vec![item.clone()]);
        }
    }

    // ----- notification log -----

    fn at(h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 18, h, mi, 0).unwrap()
    }

    #[test]
    fn notify_run_starts_empty() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.notify_last_run().unwrap(), None);
        assert!(store.fired_since(at(0, 0)).unwrap().is_empty());
    }

    #[test]
    fn notify_run_records_fired_occurrences_and_last_run() {
        let mut store = Store::open_in_memory().unwrap();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        store
            .record_notify_run(&[(a, at(9, 0)), (b, at(9, 0))], at(9, 1), at(0, 0))
            .unwrap();
        // Recording the same occurrence again is a no-op, not an error.
        store
            .record_notify_run(&[(a, at(9, 0))], at(9, 2), at(0, 0))
            .unwrap();

        assert_eq!(store.notify_last_run().unwrap(), Some(at(9, 2)));
        let mut fired = store.fired_since(at(8, 0)).unwrap();
        fired.sort();
        let mut expected = vec![(a, at(9, 0)), (b, at(9, 0))];
        expected.sort();
        assert_eq!(fired, expected);
        assert_eq!(store.fired_since(at(9, 0)).unwrap().len(), 2);
        assert!(store.fired_since(at(9, 1)).unwrap().is_empty());
    }

    #[test]
    fn notify_run_prunes_old_rows() {
        let mut store = Store::open_in_memory().unwrap();
        let id = Uuid::new_v4();
        store
            .record_notify_run(&[(id, at(1, 0)), (id, at(5, 0))], at(5, 0), at(0, 0))
            .unwrap();
        store.record_notify_run(&[], at(6, 0), at(2, 0)).unwrap();
        assert_eq!(store.fired_since(at(0, 0)).unwrap(), vec![(id, at(5, 0))]);
    }

    #[test]
    fn notify_log_is_not_synced() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .record_notify_run(&[(Uuid::new_v4(), at(9, 0))], at(9, 0), at(0, 0))
            .unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
    }

    #[test]
    fn wipe_all_clears_the_notify_log() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .record_notify_run(&[(Uuid::new_v4(), at(9, 0))], at(9, 1), at(0, 0))
            .unwrap();
        store.wipe_all().unwrap();
        assert_eq!(store.notify_last_run().unwrap(), None);
        assert!(store.fired_since(at(0, 0)).unwrap().is_empty());
    }

    // ----- occurrence states -----

    fn daily_item(title: &str) -> Item {
        let mut item = new_item(title, 4);
        item.recurrence = Some(Recurrence::daily());
        item
    }

    fn march(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
    }

    fn occurrence_entries(store: &Store) -> Vec<OutboxEntry> {
        store
            .outbox_batch(1000)
            .unwrap()
            .into_iter()
            .filter(|e| e.record_type == RecordType::Occurrence)
            .collect()
    }

    #[test]
    fn completing_one_occurrence_leaves_the_others() {
        let mut store = Store::open_in_memory().unwrap();
        let item = store.create_item(&daily_item("Pills")).unwrap();

        let state = store
            .set_occurrence_completed(item.id, march(5), true)
            .unwrap();

        assert_eq!(state.id, OccurrenceState::id_for(item.id, march(5)));
        assert!(state.completed);
        assert_eq!(
            store.completed_occurrences().unwrap(),
            HashSet::from([(item.id, march(5))])
        );
        assert_eq!(store.get_occurrence(state.id).unwrap(), Some(state));
        let other = OccurrenceState::id_for(item.id, march(6));
        assert_eq!(store.get_occurrence(other).unwrap(), None);
        assert!(!store.get_item(item.id).unwrap().unwrap().completed);
    }

    #[test]
    fn completing_queues_the_record_and_undoing_is_a_field_edit() {
        let mut store = Store::open_in_memory().unwrap();
        let item = store.create_item(&daily_item("Pills")).unwrap();

        let done = store
            .set_occurrence_completed(item.id, march(5), true)
            .unwrap();
        let entries = occurrence_entries(&store);
        assert_eq!(entries.len(), OccurrenceField::ALL.len());
        assert!(entries.iter().all(|e| e.record_id == done.id));

        let undone = store
            .set_occurrence_completed(item.id, march(5), false)
            .unwrap();
        assert!(!undone.completed);
        assert_eq!(undone.id, done.id);
        assert!(
            undone.revs.get(OccurrenceField::Completed) > done.revs.get(OccurrenceField::Completed)
        );
        assert_eq!(
            undone.revs.get(OccurrenceField::ItemId),
            done.revs.get(OccurrenceField::ItemId)
        );
        let entries = occurrence_entries(&store);
        assert_eq!(entries.len(), OccurrenceField::ALL.len() + 1);
        assert_eq!(entries.last().unwrap().field, "completed");
        assert_eq!(entries.last().unwrap().value, "false");
        assert!(store.completed_occurrences().unwrap().is_empty());

        // The same state again is a no-op.
        store
            .set_occurrence_completed(item.id, march(5), false)
            .unwrap();
        assert_eq!(
            occurrence_entries(&store).len(),
            OccurrenceField::ALL.len() + 1
        );
    }

    #[test]
    fn occurrences_of_unknown_or_deleted_items_are_refused() {
        let mut store = Store::open_in_memory().unwrap();
        assert!(matches!(
            store.set_occurrence_completed(Uuid::new_v4(), march(5), true),
            Err(StoreError::NotFound(_))
        ));
        let item = store.create_item(&daily_item("Gone")).unwrap();
        store.soft_delete_item(item.id).unwrap();
        assert!(matches!(
            store.set_occurrence_completed(item.id, march(5), true),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn deleting_an_item_tombstones_its_occurrences() {
        let mut store = Store::open_in_memory().unwrap();
        let item = store.create_item(&daily_item("Pills")).unwrap();
        let other = store.create_item(&daily_item("Gym")).unwrap();
        let done = store
            .set_occurrence_completed(item.id, march(5), true)
            .unwrap();
        let undone = store
            .set_occurrence_completed(item.id, march(6), false)
            .unwrap();
        let kept = store
            .set_occurrence_completed(other.id, march(5), true)
            .unwrap();

        store.soft_delete_item(item.id).unwrap();

        for id in [done.id, undone.id] {
            assert!(store.get_occurrence(id).unwrap().unwrap().deleted);
        }
        assert!(!store.get_occurrence(kept.id).unwrap().unwrap().deleted);
        assert_eq!(
            store.completed_occurrences().unwrap(),
            HashSet::from([(other.id, march(5))])
        );
        let tombstones: Vec<Uuid> = occurrence_entries(&store)
            .into_iter()
            .filter(|e| e.field == "deleted" && e.value == "true")
            .map(|e| e.record_id)
            .collect();
        assert_eq!(tombstones.len(), 2);
        assert!(tombstones.contains(&done.id) && tombstones.contains(&undone.id));
    }

    #[test]
    fn occurrence_states_persist_and_are_wiped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        let (item, state) = {
            let mut store = Store::open(&path, None).unwrap();
            let item = store.create_item(&daily_item("Pills")).unwrap();
            let state = store
                .set_occurrence_completed(item.id, march(5), true)
                .unwrap();
            (item, state)
        };
        let mut store = Store::open(&path, None).unwrap();
        assert_eq!(store.get_occurrence(state.id).unwrap(), Some(state.clone()));

        store.wipe_all().unwrap();
        assert_eq!(store.get_occurrence(state.id).unwrap(), None);
        assert!(store.completed_occurrences().unwrap().is_empty());
        assert!(store.get_item(item.id).unwrap().is_none());
    }

    // ----- GitHub cache -----

    #[test]
    fn github_cache_round_trips_and_clears() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.github_cache().unwrap(), None);
        store.set_github_cache(r#"{"repos":[1]}"#).unwrap();
        store.set_github_cache(r#"{"repos":[2]}"#).unwrap();
        assert_eq!(
            store.github_cache().unwrap().as_deref(),
            Some(r#"{"repos":[2]}"#)
        );
        store.clear_github_cache().unwrap();
        assert_eq!(store.github_cache().unwrap(), None);
    }

    #[test]
    fn github_cache_is_not_synced_and_is_wiped() {
        let mut store = Store::open_in_memory().unwrap();
        store.set_github_cache("{}").unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        store.wipe_all().unwrap();
        assert_eq!(store.github_cache().unwrap(), None);
    }
}
