//! Applying pulled server state, building push batches and resolving
//! conflicts. See `docs/sync.md` for the protocol these rules implement.

use std::collections::BTreeMap;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value as Json;
use uuid::Uuid;

use super::checklists::{query_checklist, query_entry, write_checklist, write_entry};
use super::{
    DATE_FORMAT, RecordType, STATE_LAST_HLC, STATE_SERVER_CURSOR, Store, StoreError, StoreResult,
    enqueue_outbox, get_state, parse_hlc, parse_hlc_col, parse_uuid, put_state, query_category,
    query_item, query_occurrence, write_category, write_item, write_occurrence,
};
use crate::core::domain::{
    Category, CategoryField, Checklist, ChecklistEntry, ChecklistEntryField, ChecklistField,
    FieldRevs, Item, ItemField, ItemFieldValue, ItemKind, OccurrenceField, OccurrenceState,
    TimeMode,
};
use crate::core::hlc::{Hlc, HlcClock};
use crate::core::merge::{
    CategoryFieldConflict, ChecklistEntryFieldConflict, ChecklistFieldConflict, Conflict,
    FieldConflict, OccurrenceFieldConflict, Side,
};

/// One field value as held by the server.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteFieldValue {
    pub record_type: RecordType,
    pub record_id: Uuid,
    pub field: String,
    /// Synced JSON encoding of the field (same encoding as the outbox).
    pub value: Json,
    pub rev: Hlc,
    pub server_seq: i64,
}

/// One field change ready to be pushed with compare-and-set semantics.
#[derive(Debug, Clone, PartialEq)]
pub struct PushChange {
    pub outbox_id: i64,
    pub record_type: RecordType,
    pub record_id: Uuid,
    pub field: String,
    pub value: Json,
    pub rev: Hlc,
    /// Server revision this change was made on top of; `None` if this device
    /// never saw a server revision for the field.
    pub base_rev: Option<Hlc>,
}

/// What [`Store::apply_remote`] did with a set of remote values.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ApplyReport {
    /// Remote values written into local records.
    pub applied: usize,
    /// Local pending changes the server turned out to already hold.
    pub acknowledged: usize,
    /// Conflicts opened (updates of an already open conflict not counted).
    pub conflicts: usize,
    /// Values of records not complete yet, held in staging.
    pub staged: usize,
    /// Values already known locally (or for unknown fields).
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    /// Keep the current local value.
    Local,
    /// Take the value the server holds.
    Remote,
}

const DELETED: &str = "deleted";

impl Store {
    /// Moves the server cursor forward to `seq`; it never moves back.
    /// Used to step past pulled rows that were not applied (unknown types).
    pub fn advance_server_cursor(&mut self, seq: i64) -> StoreResult<()> {
        let current = get_state(&self.conn, STATE_SERVER_CURSOR)?
            .and_then(|c| c.parse::<i64>().ok())
            .unwrap_or(0);
        if seq > current {
            put_state(&self.conn, STATE_SERVER_CURSOR, &seq.to_string())?;
        }
        Ok(())
    }

    /// Applies remote values (one or more pull pages) and advances the server
    /// cursor to the highest `server_seq` seen, all in one transaction.
    ///
    /// Per field, with `R` the remote revision:
    /// 1. `R` equals the base revision: already known, skipped.
    /// 2. A pending local change has revision `R`: the server already holds
    ///    it (a lost acknowledgement); it and older entries are acknowledged.
    /// 3. The field has pending changes or an open conflict:
    ///    equal values converge (pending changes dropped, `R` becomes the
    ///    base); different values open (or refresh) a conflict. The local
    ///    value, its pending changes and the base revision stay untouched.
    /// 4. Remote delete while other fields have pending local edits: a
    ///    delete-vs-edit conflict; the record stays alive locally.
    /// 5. Otherwise the remote value is applied and `R` becomes the base.
    ///
    /// Afterwards, a pending local delete of a record whose other fields
    /// changed remotely opens a delete-vs-edit conflict that holds the delete.
    ///
    /// Checklists and their entries never open delete-vs-edit conflicts; the
    /// tombstone loses instead, by writing `deleted = false` as a new local
    /// edit (fresh revision, queued for push):
    /// - an entry deleted remotely while it has pending local edits, or
    ///   deleted locally (pending) while the remote edited it, is restored;
    /// - a checklist deleted remotely while any of its live entries has
    ///   pending changes is restored;
    /// - once the whole batch is applied, a tombstoned checklist holding a
    ///   live entry that the batch created or edited concurrently with (or
    ///   after) the delete is restored (see `restore_parents_of`).
    ///
    /// A checklist deleted on one side while the other only edited the
    /// checklist itself stays deleted.
    pub fn apply_remote(&mut self, values: &[RemoteFieldValue]) -> StoreResult<ApplyReport> {
        let now = Utc::now().timestamp_millis();
        let mut records: BTreeMap<(RecordType, Uuid), BTreeMap<String, &RemoteFieldValue>> =
            BTreeMap::new();
        let mut max_seq: Option<i64> = None;
        for value in values {
            self.clock.receive(&value.rev, now);
            max_seq = max_seq.max(Some(value.server_seq));
            let fields = records
                .entry((value.record_type, value.record_id))
                .or_default();
            match fields.get(&value.field) {
                Some(seen) if seen.server_seq >= value.server_seq => {}
                _ => {
                    fields.insert(value.field.clone(), value);
                }
            }
        }

        let mut report = ApplyReport::default();
        let tx = self.conn.transaction()?;
        let mut local = LocalWrites {
            clock: &mut self.clock,
            now,
        };
        let mut changed_entries: Vec<(Uuid, Hlc)> = Vec::new();
        for ((record_type, record_id), fields) in &records {
            let newest = apply_record(
                &tx,
                &mut local,
                *record_type,
                *record_id,
                fields,
                &mut report,
            )?;
            if *record_type == RecordType::ChecklistEntry
                && let Some(rev) = newest
            {
                changed_entries.push((*record_id, rev));
            }
        }
        restore_parents_of(&tx, &mut local, &changed_entries)?;
        if let Some(seq) = max_seq {
            let current = get_state(&tx, STATE_SERVER_CURSOR)?
                .and_then(|c| c.parse::<i64>().ok())
                .unwrap_or(0);
            if seq > current {
                put_state(&tx, STATE_SERVER_CURSOR, &seq.to_string())?;
            }
            put_state(&tx, STATE_LAST_HLC, &self.clock.last().to_sortable_string())?;
        }
        tx.commit()?;
        Ok(report)
    }

    /// Latest pending change per field, oldest first, excluding fields held
    /// by an open conflict. Older entries for the same field are superseded
    /// and get acknowledged together with the latest one.
    pub fn push_batch(&self, limit: usize) -> StoreResult<Vec<PushChange>> {
        let mut stmt = self.conn.prepare(
            "SELECT o.id, o.record_type, o.record_id, o.field, o.rev, o.value, b.rev
             FROM outbox o
             LEFT JOIN base_revs b ON b.record_id = o.record_id AND b.field = o.field
             WHERE o.id = (SELECT MAX(id) FROM outbox o2
                           WHERE o2.record_id = o.record_id AND o2.field = o.field)
               AND NOT EXISTS (SELECT 1 FROM conflicts c
                               WHERE c.record_id = o.record_id AND c.field = o.field)
             ORDER BY o.id
             LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt
            .query_map([limit], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, record_type, record_id, field, rev, value, base)| {
                Ok(PushChange {
                    outbox_id: id,
                    record_type: parse_record_type(&record_type)?,
                    record_id: parse_uuid(2, &record_id)?,
                    field,
                    value: serde_json::from_str(&value)?,
                    rev: parse_hlc(&rev)?,
                    base_rev: base.as_deref().map(parse_hlc).transpose()?,
                })
            })
            .collect()
    }

    /// Resolves an open conflict by writing the chosen value as a new local
    /// edit whose base is the server revision, so the next push succeeds.
    /// Pending changes of that field are dropped: the choice supersedes them.
    pub fn resolve_conflict(
        &mut self,
        conflict_id: i64,
        choice: ConflictChoice,
    ) -> StoreResult<()> {
        let row = self
            .conn
            .query_row(
                "SELECT record_type, record_id, field, remote_value, remote_rev
                 FROM conflicts WHERE id = ?1",
                [conflict_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?
            .ok_or(StoreError::ConflictNotFound(conflict_id))?;
        let (record_type, record_id, field, remote_value, remote_rev) = row;
        let (Some(field), Some(remote_value)) = (field, remote_value) else {
            return Err(StoreError::UnresolvableConflict(conflict_id));
        };
        let record_type = parse_record_type(&record_type)?;
        let record_id = parse_uuid(1, &record_id)?;
        let remote_rev = remote_rev.as_deref().map(parse_hlc).transpose()?;

        let mut record = load_record(&self.conn, record_type, record_id)?
            .ok_or(StoreError::NotFound(record_id))?;
        let chosen = match choice {
            ConflictChoice::Local => record.value(&field)?.clone(),
            ConflictChoice::Remote => serde_json::from_str(&remote_value)?,
        };

        let rev = self.tick();
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM outbox WHERE record_id = ?1 AND field = ?2",
            params![record_id.to_string(), field],
        )?;
        set_base_rev(&tx, record_id, &field, remote_rev.as_ref())?;
        record.values.insert(field.clone(), chosen.clone());
        record.revs.insert(field.clone(), rev.clone());
        save_record(&tx, record_type, record_id, &record)?;
        enqueue_outbox(
            &tx,
            record_type,
            record_id,
            &field,
            &rev,
            &chosen.to_string(),
        )?;
        tx.execute("DELETE FROM conflicts WHERE id = ?1", [conflict_id])?;
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(())
    }
}

/// Type-erased view of one record: synced JSON value and revision per field.
#[derive(Debug, Clone, PartialEq)]
struct FieldMap {
    values: BTreeMap<String, Json>,
    revs: BTreeMap<String, Hlc>,
}

impl FieldMap {
    fn value(&self, field: &str) -> StoreResult<&Json> {
        self.values
            .get(field)
            .ok_or_else(|| StoreError::InvalidRemote(format!("missing field {field}")))
    }
}

struct PendingChange {
    id: i64,
    rev: Hlc,
}

fn field_names(record_type: RecordType) -> Vec<&'static str> {
    match record_type {
        RecordType::Item => ItemField::ALL.into_iter().map(ItemField::as_str).collect(),
        RecordType::Category => CategoryField::ALL
            .into_iter()
            .map(CategoryField::as_str)
            .collect(),
        RecordType::Occurrence => OccurrenceField::ALL
            .into_iter()
            .map(OccurrenceField::as_str)
            .collect(),
        RecordType::Checklist => ChecklistField::ALL
            .into_iter()
            .map(ChecklistField::as_str)
            .collect(),
        RecordType::ChecklistEntry => ChecklistEntryField::ALL
            .into_iter()
            .map(ChecklistEntryField::as_str)
            .collect(),
    }
}

fn deleted_json(record_type: RecordType, deleted: bool) -> Json {
    match record_type {
        RecordType::Item => {
            serde_json::to_value(ItemFieldValue::Deleted(deleted)).unwrap_or(Json::Bool(deleted))
        }
        RecordType::Category
        | RecordType::Occurrence
        | RecordType::Checklist
        | RecordType::ChecklistEntry => Json::Bool(deleted),
    }
}

/// An occurrence state from its synced JSON fields (revisions not set).
fn occurrence_from_map(id: Uuid, map: &FieldMap) -> StoreResult<OccurrenceState> {
    let text = |field: OccurrenceField| -> StoreResult<String> {
        Ok(serde_json::from_value(map.value(field.as_str())?.clone())?)
    };
    let flag = |field: OccurrenceField| -> StoreResult<bool> {
        Ok(serde_json::from_value(map.value(field.as_str())?.clone())?)
    };
    let item_id = text(OccurrenceField::ItemId)?;
    let date = text(OccurrenceField::OccurrenceDate)?;
    Ok(OccurrenceState {
        id,
        item_id: Uuid::parse_str(&item_id)
            .map_err(|_| StoreError::InvalidRemote(format!("invalid item id {item_id:?}")))?,
        date: chrono::NaiveDate::parse_from_str(&date, DATE_FORMAT)
            .map_err(|_| StoreError::InvalidRemote(format!("invalid date {date:?}")))?,
        completed: flag(OccurrenceField::Completed)?,
        deleted: flag(OccurrenceField::Deleted)?,
        revs: FieldRevs::new(),
    })
}

fn load_record(
    conn: &Connection,
    record_type: RecordType,
    id: Uuid,
) -> StoreResult<Option<FieldMap>> {
    let mut map = FieldMap {
        values: BTreeMap::new(),
        revs: BTreeMap::new(),
    };
    match record_type {
        RecordType::Item => {
            let Some(item) = query_item(conn, id)? else {
                return Ok(None);
            };
            for field in ItemField::ALL {
                map.values.insert(
                    field.as_str().into(),
                    serde_json::to_value(item.field_value(field))?,
                );
            }
            for (field, rev) in item.revs.iter() {
                map.revs.insert(field.as_str().into(), rev.clone());
            }
        }
        RecordType::Category => {
            let Some(category) = query_category(conn, id)? else {
                return Ok(None);
            };
            for field in CategoryField::ALL {
                map.values
                    .insert(field.as_str().into(), category.field_json(field));
            }
            for (field, rev) in category.revs.iter() {
                map.revs.insert(field.as_str().into(), rev.clone());
            }
        }
        RecordType::Occurrence => {
            let Some(occurrence) = query_occurrence(conn, id)? else {
                return Ok(None);
            };
            for field in OccurrenceField::ALL {
                map.values
                    .insert(field.as_str().into(), occurrence.field_json(field));
            }
            for (field, rev) in occurrence.revs.iter() {
                map.revs.insert(field.as_str().into(), rev.clone());
            }
        }
        RecordType::Checklist => {
            let Some(list) = query_checklist(conn, id)? else {
                return Ok(None);
            };
            for field in ChecklistField::ALL {
                map.values
                    .insert(field.as_str().into(), list.field_json(field));
            }
            for (field, rev) in list.revs.iter() {
                map.revs.insert(field.as_str().into(), rev.clone());
            }
        }
        RecordType::ChecklistEntry => {
            let Some(entry) = query_entry(conn, id)? else {
                return Ok(None);
            };
            for field in ChecklistEntryField::ALL {
                map.values
                    .insert(field.as_str().into(), entry.field_json(field));
            }
            for (field, rev) in entry.revs.iter() {
                map.revs.insert(field.as_str().into(), rev.clone());
            }
        }
    }
    Ok(Some(map))
}

fn save_record(
    conn: &Connection,
    record_type: RecordType,
    id: Uuid,
    map: &FieldMap,
) -> StoreResult<()> {
    match record_type {
        RecordType::Item => {
            let mut item = Item::new(
                ItemKind::Reminder,
                "placeholder",
                DateTime::UNIX_EPOCH,
                chrono_tz::UTC,
                TimeMode::Floating,
            )?;
            item.id = id;
            for field in ItemField::ALL {
                let value: ItemFieldValue =
                    serde_json::from_value(map.value(field.as_str())?.clone())?;
                if value.field() != field {
                    return Err(StoreError::InvalidRemote(format!(
                        "value for {} encodes {:?}",
                        field.as_str(),
                        value.field()
                    )));
                }
                item.set_field_value(value);
                if let Some(rev) = map.revs.get(field.as_str()) {
                    item.revs.set(field, rev.clone());
                }
            }
            write_item(conn, &item)
        }
        RecordType::Category => {
            let mut category = Category::new("placeholder", TimeMode::Floating)?;
            category.id = id;
            category.name =
                serde_json::from_value(map.value(CategoryField::Name.as_str())?.clone())?;
            category.default_time_mode = serde_json::from_value(
                map.value(CategoryField::DefaultTimeMode.as_str())?.clone(),
            )?;
            category.deleted =
                serde_json::from_value(map.value(CategoryField::Deleted.as_str())?.clone())?;
            for field in CategoryField::ALL {
                if let Some(rev) = map.revs.get(field.as_str()) {
                    category.revs.set(field, rev.clone());
                }
            }
            write_category(conn, &category)
        }
        RecordType::Occurrence => {
            let mut occurrence = occurrence_from_map(id, map)?;
            for field in OccurrenceField::ALL {
                if let Some(rev) = map.revs.get(field.as_str()) {
                    occurrence.revs.set(field, rev.clone());
                }
            }
            write_occurrence(conn, &occurrence)
        }
        RecordType::Checklist => {
            let decode = |field: ChecklistField| map.value(field.as_str()).cloned();
            let mut list = Checklist {
                id,
                kind: serde_json::from_value(decode(ChecklistField::Kind)?)?,
                name: serde_json::from_value(decode(ChecklistField::Name)?)?,
                position: serde_json::from_value(decode(ChecklistField::Position)?)?,
                deleted: serde_json::from_value(decode(ChecklistField::Deleted)?)?,
                revs: FieldRevs::new(),
            };
            for field in ChecklistField::ALL {
                if let Some(rev) = map.revs.get(field.as_str()) {
                    list.revs.set(field, rev.clone());
                }
            }
            write_checklist(conn, &list)
        }
        RecordType::ChecklistEntry => {
            let decode = |field: ChecklistEntryField| map.value(field.as_str()).cloned();
            let mut entry = ChecklistEntry {
                id,
                checklist_id: serde_json::from_value(decode(ChecklistEntryField::ChecklistId)?)?,
                text: serde_json::from_value(decode(ChecklistEntryField::Text)?)?,
                done: serde_json::from_value(decode(ChecklistEntryField::Done)?)?,
                position: serde_json::from_value(decode(ChecklistEntryField::Position)?)?,
                deleted: serde_json::from_value(decode(ChecklistEntryField::Deleted)?)?,
                revs: FieldRevs::new(),
            };
            for field in ChecklistEntryField::ALL {
                if let Some(rev) = map.revs.get(field.as_str()) {
                    entry.revs.set(field, rev.clone());
                }
            }
            write_entry(conn, &entry)
        }
    }
}

fn pending_changes(
    conn: &Connection,
    id: Uuid,
) -> StoreResult<BTreeMap<String, Vec<PendingChange>>> {
    let mut stmt =
        conn.prepare("SELECT id, field, rev FROM outbox WHERE record_id = ?1 ORDER BY id")?;
    let rows = stmt
        .query_map([id.to_string()], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                parse_hlc_col(2, &r.get::<_, String>(2)?)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut pending: BTreeMap<String, Vec<PendingChange>> = BTreeMap::new();
    for (id, field, rev) in rows {
        pending
            .entry(field)
            .or_default()
            .push(PendingChange { id, rev });
    }
    Ok(pending)
}

fn base_revs(conn: &Connection, id: Uuid) -> StoreResult<BTreeMap<String, Hlc>> {
    let mut stmt = conn.prepare("SELECT field, rev FROM base_revs WHERE record_id = ?1")?;
    let rows = stmt
        .query_map([id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                parse_hlc_col(1, &r.get::<_, String>(1)?)?,
            ))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(rows)
}

fn set_base_rev(conn: &Connection, id: Uuid, field: &str, rev: Option<&Hlc>) -> StoreResult<()> {
    match rev {
        Some(rev) => conn.execute(
            "INSERT INTO base_revs (record_id, field, rev) VALUES (?1, ?2, ?3)
             ON CONFLICT (record_id, field) DO UPDATE SET rev = excluded.rev",
            params![id.to_string(), field, rev.to_sortable_string()],
        )?,
        None => conn.execute(
            "DELETE FROM base_revs WHERE record_id = ?1 AND field = ?2",
            params![id.to_string(), field],
        )?,
    };
    Ok(())
}

/// Open conflicts of a record, keyed by field, with their stored detail.
fn open_conflicts(conn: &Connection, id: Uuid) -> StoreResult<BTreeMap<String, (i64, Conflict)>> {
    let mut stmt = conn.prepare(
        "SELECT field, id, detail FROM conflicts WHERE record_id = ?1 AND field IS NOT NULL",
    )?;
    let rows = stmt
        .query_map([id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(field, id, detail)| Ok((field, (id, serde_json::from_str(&detail)?))))
        .collect()
}

fn field_conflict(
    record_type: RecordType,
    field: &str,
    local: &Json,
    remote: &Json,
) -> StoreResult<Conflict> {
    let unknown = || StoreError::InvalidRemote(format!("unknown field {field}"));
    Ok(match record_type {
        RecordType::Item => Conflict::Field(FieldConflict {
            field: ItemField::parse(field).ok_or_else(unknown)?,
            local_value: serde_json::from_value(local.clone())?,
            remote_value: serde_json::from_value(remote.clone())?,
        }),
        RecordType::Category => Conflict::CategoryField(CategoryFieldConflict {
            field: CategoryField::parse(field).ok_or_else(unknown)?,
            local_value: local.clone(),
            remote_value: remote.clone(),
        }),
        RecordType::Occurrence => Conflict::OccurrenceField(OccurrenceFieldConflict {
            field: OccurrenceField::parse(field).ok_or_else(unknown)?,
            local_value: local.clone(),
            remote_value: remote.clone(),
        }),
        RecordType::Checklist => Conflict::ChecklistField(ChecklistFieldConflict {
            field: ChecklistField::parse(field).ok_or_else(unknown)?,
            local_value: local.clone(),
            remote_value: remote.clone(),
        }),
        RecordType::ChecklistEntry => Conflict::ChecklistEntryField(ChecklistEntryFieldConflict {
            field: ChecklistEntryField::parse(field).ok_or_else(unknown)?,
            local_value: local.clone(),
            remote_value: remote.clone(),
        }),
    })
}

/// The delete-vs-edit conflict for `record_type`, or `None` for checklists
/// and entries, which never conflict on a delete (see [`apply_record`]).
fn delete_conflict(
    record_type: RecordType,
    deleted_side: Side,
    edited: &[String],
) -> Option<Conflict> {
    Some(match record_type {
        RecordType::Item => Conflict::DeleteVsEdit {
            deleted_side,
            edited_fields: edited.iter().filter_map(|f| ItemField::parse(f)).collect(),
        },
        RecordType::Category => Conflict::CategoryDeleteVsEdit {
            deleted_side,
            edited_fields: edited
                .iter()
                .filter_map(|f| CategoryField::parse(f))
                .collect(),
        },
        RecordType::Occurrence => Conflict::OccurrenceDeleteVsEdit {
            deleted_side,
            edited_fields: edited
                .iter()
                .filter_map(|f| OccurrenceField::parse(f))
                .collect(),
        },
        RecordType::Checklist | RecordType::ChecklistEntry => return None,
    })
}

/// Inserts the conflict for `(record_id, field)` or, if one is open, replaces
/// its detail and remote side.
fn upsert_conflict(
    conn: &Connection,
    record_type: RecordType,
    id: Uuid,
    field: &str,
    detail: &Conflict,
    remote_value: &Json,
    remote_rev: Option<&Hlc>,
) -> StoreResult<()> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    conn.execute(
        "INSERT INTO conflicts (record_type, record_id, field, detail, remote_value, remote_rev, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (record_id, field) WHERE field IS NOT NULL DO UPDATE SET
             detail = excluded.detail,
             remote_value = excluded.remote_value,
             remote_rev = excluded.remote_rev",
        params![
            record_type.as_str(),
            id.to_string(),
            field,
            serde_json::to_string(detail)?,
            remote_value.to_string(),
            remote_rev.map(Hlc::to_sortable_string),
            now
        ],
    )?;
    Ok(())
}

/// Clock access for the local writes sync makes while applying a batch
/// (restoring a tombstoned checklist or entry).
struct LocalWrites<'a> {
    clock: &'a mut HlcClock,
    now: i64,
}

impl LocalWrites<'_> {
    /// Sets `deleted = false` on `record` with a fresh revision (newer than
    /// every remote revision received) and queues it for push. The caller
    /// saves `record`.
    fn restore(
        &mut self,
        tx: &Connection,
        record_type: RecordType,
        id: Uuid,
        record: &mut FieldMap,
    ) -> StoreResult<()> {
        let rev = self.clock.tick(self.now);
        let value = deleted_json(record_type, false);
        record.values.insert(DELETED.into(), value.clone());
        record.revs.insert(DELETED.into(), rev.clone());
        enqueue_outbox(tx, record_type, id, DELETED, &rev, &value.to_string())?;
        Ok(())
    }
}

/// Whether any locally live entry of checklist `id` has pending outbox
/// rows. Tombstoned entries (e.g. cleared done ones) never hold the list.
fn entries_pending(tx: &Connection, id: Uuid) -> StoreResult<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM outbox o
                        JOIN checklist_entries e ON e.id = o.record_id
                        WHERE e.checklist_id = ?1 AND e.deleted = 0)",
        [id.to_string()],
        |r| r.get(0),
    )?)
}

/// Whether the latest pending outbox change of checklist `id` deletes it.
fn delete_pending(tx: &Connection, id: Uuid) -> StoreResult<bool> {
    let latest: Option<String> = tx
        .query_row(
            "SELECT value FROM outbox WHERE record_id = ?1 AND field = ?2
             ORDER BY id DESC LIMIT 1",
            params![id.to_string(), DELETED],
            |r| r.get(0),
        )
        .optional()?;
    // Compare parsed JSON: a `String` compared to a `Json` matches a JSON
    // string, not the stored JSON text.
    let deleted = deleted_json(RecordType::Checklist, true);
    Ok(latest
        .and_then(|v| serde_json::from_str::<Json>(&v).ok())
        .is_some_and(|v| v == deleted))
}

/// Restores the tombstoned checklist of each live entry in `entries` (with
/// the newest revision the batch applied to it) when the entry change is
/// concurrent with or newer than the delete: the delete is still a local
/// pending change, or the entry revision is newer than the checklist's
/// `deleted` revision. An entry the deleting device had already seen is
/// older than its delete, so a device pulling both (e.g. a fresh install)
/// keeps the list deleted.
///
/// Remaining window: if the deleting device already pushed its delete
/// without having pulled an entry created earlier in wall time on another
/// device, that entry's revision is older than the delete and it stays
/// hidden with the list.
fn restore_parents_of(
    tx: &Connection,
    local: &mut LocalWrites<'_>,
    entries: &[(Uuid, Hlc)],
) -> StoreResult<()> {
    for (entry_id, entry_rev) in entries {
        let entry_id = *entry_id;
        let Some(entry) = query_entry(tx, entry_id)? else {
            continue;
        };
        if entry.deleted {
            continue;
        }
        let parent = entry.checklist_id;
        let Some(mut list) = load_record(tx, RecordType::Checklist, parent)? else {
            continue;
        };
        if list.value(DELETED)? != &deleted_json(RecordType::Checklist, true) {
            continue;
        }
        let newer = list
            .revs
            .get(DELETED)
            .is_none_or(|deleted| entry_rev > deleted);
        if !newer && !delete_pending(tx, parent)? {
            continue;
        }
        local.restore(tx, RecordType::Checklist, parent, &mut list)?;
        save_record(tx, RecordType::Checklist, parent, &list)?;
    }
    Ok(())
}

fn apply_record(
    tx: &Connection,
    local: &mut LocalWrites<'_>,
    record_type: RecordType,
    id: Uuid,
    remote: &BTreeMap<String, &RemoteFieldValue>,
    report: &mut ApplyReport,
) -> StoreResult<Option<Hlc>> {
    let known = field_names(record_type);
    let mut remote: Vec<&RemoteFieldValue> = remote.values().copied().collect();
    // Fields this build does not know (a newer client wrote them) are ignored.
    let received = remote.len();
    remote.retain(|v| known.contains(&v.field.as_str()));
    report.skipped += received - remote.len();

    let Some(mut record) = load_record(tx, record_type, id)? else {
        return stage_new_record(tx, record_type, id, &remote, report);
    };
    let original = record.clone();
    let mut base = base_revs(tx, id)?;
    let base_before = base.clone();
    let pending = pending_changes(tx, id)?;
    let open = open_conflicts(tx, id)?;
    let locally_edited: Vec<String> = pending.keys().filter(|f| *f != DELETED).cloned().collect();
    let mut remote_edited: Vec<String> = Vec::new();
    let mut newest_applied: Option<Hlc> = None;

    for r in remote {
        let field = r.field.as_str();
        if base.get(field) == Some(&r.rev) {
            report.skipped += 1;
            continue;
        }
        let entries = pending.get(field);
        if let Some(pos) = entries.and_then(|e| e.iter().position(|p| p.rev == r.rev)) {
            // Rule 2: our own change, already on the server.
            let last_id = entries.map_or(0, |e| e[pos].id);
            tx.execute(
                "DELETE FROM outbox WHERE record_id = ?1 AND field = ?2 AND id <= ?3",
                params![id.to_string(), field, last_id],
            )?;
            base.insert(field.into(), r.rev.clone());
            report.acknowledged += 1;
            continue;
        }
        let local_value = record.value(field)?.clone();
        if entries.is_some() || open.contains_key(field) {
            // Rule 3.
            if local_value == r.value {
                tx.execute(
                    "DELETE FROM outbox WHERE record_id = ?1 AND field = ?2",
                    params![id.to_string(), field],
                )?;
                tx.execute(
                    "DELETE FROM conflicts WHERE record_id = ?1 AND field = ?2",
                    params![id.to_string(), field],
                )?;
                record.revs.insert(field.into(), r.rev.clone());
                base.insert(field.into(), r.rev.clone());
                report.acknowledged += 1;
                continue;
            }
            if field != DELETED {
                remote_edited.push(field.into());
            }
            let detail = match open.get(field) {
                // Keep a delete-vs-edit description; refresh field values.
                Some((
                    _,
                    detail @ (Conflict::DeleteVsEdit { .. }
                    | Conflict::CategoryDeleteVsEdit { .. }
                    | Conflict::OccurrenceDeleteVsEdit { .. }),
                )) => detail.clone(),
                _ => field_conflict(record_type, field, &local_value, &r.value)?,
            };
            if !open.contains_key(field) {
                report.conflicts += 1;
            }
            upsert_conflict(tx, record_type, id, field, &detail, &r.value, Some(&r.rev))?;
            continue;
        }
        if field == DELETED && r.value == deleted_json(record_type, true) && local_value != r.value
        {
            // Rule 4. Checklists and entries restore themselves instead of
            // conflicting: the restore is based on the remote revision.
            let restore = match record_type {
                RecordType::ChecklistEntry => !locally_edited.is_empty(),
                RecordType::Checklist => entries_pending(tx, id)?,
                _ => false,
            };
            if restore {
                base.insert(field.into(), r.rev.clone());
                local.restore(tx, record_type, id, &mut record)?;
                continue;
            }
            if !locally_edited.is_empty()
                && let Some(detail) = delete_conflict(record_type, Side::Remote, &locally_edited)
            {
                upsert_conflict(tx, record_type, id, field, &detail, &r.value, Some(&r.rev))?;
                report.conflicts += 1;
                continue;
            }
        }
        // Rule 5.
        record.values.insert(field.into(), r.value.clone());
        record.revs.insert(field.into(), r.rev.clone());
        base.insert(field.into(), r.rev.clone());
        if field != DELETED {
            remote_edited.push(field.into());
        }
        newest_applied = newest_applied.max(Some(r.rev.clone()));
        report.applied += 1;
    }

    let deletes_pending = pending_changes(tx, id)?.contains_key(DELETED);
    if deletes_pending
        && record.value(DELETED)? == &deleted_json(record_type, true)
        && !remote_edited.is_empty()
        && !open_conflicts(tx, id)?.contains_key(DELETED)
    {
        if record_type == RecordType::ChecklistEntry {
            // The remote edit wins over the pending local delete.
            local.restore(tx, record_type, id, &mut record)?;
        } else if let Some(detail) = delete_conflict(record_type, Side::Local, &remote_edited) {
            upsert_conflict(
                tx,
                record_type,
                id,
                DELETED,
                &detail,
                &deleted_json(record_type, false),
                base.get(DELETED),
            )?;
            report.conflicts += 1;
        }
    }

    if record != original {
        save_record(tx, record_type, id, &record)?;
    }
    for (field, rev) in &base {
        if base_before.get(field) != Some(rev) {
            set_base_rev(tx, id, field, Some(rev))?;
        }
    }
    Ok(newest_applied)
}

/// Stages values of a record not known locally and materializes the record
/// once every field has arrived; returns the newest revision written then.
fn stage_new_record(
    tx: &Connection,
    record_type: RecordType,
    id: Uuid,
    remote: &[&RemoteFieldValue],
    report: &mut ApplyReport,
) -> StoreResult<Option<Hlc>> {
    for r in remote {
        tx.execute(
            "INSERT INTO remote_staging (record_type, record_id, field, value, rev)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (record_id, field) DO UPDATE SET value = excluded.value, rev = excluded.rev",
            params![
                record_type.as_str(),
                id.to_string(),
                r.field,
                r.value.to_string(),
                r.rev.to_sortable_string()
            ],
        )?;
    }
    let mut stmt =
        tx.prepare("SELECT field, value, rev FROM remote_staging WHERE record_id = ?1")?;
    let staged = stmt
        .query_map([id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                parse_hlc_col(2, &r.get::<_, String>(2)?)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut map = FieldMap {
        values: BTreeMap::new(),
        revs: BTreeMap::new(),
    };
    for (field, value, rev) in staged {
        map.values
            .insert(field.clone(), serde_json::from_str(&value)?);
        map.revs.insert(field, rev);
    }
    if !field_names(record_type)
        .iter()
        .all(|f| map.values.contains_key(*f))
    {
        report.staged += remote.len();
        return Ok(None);
    }
    save_record(tx, record_type, id, &map)?;
    for (field, rev) in &map.revs {
        set_base_rev(tx, id, field, Some(rev))?;
    }
    tx.execute(
        "DELETE FROM remote_staging WHERE record_id = ?1",
        [id.to_string()],
    )?;
    report.applied += remote.len();
    Ok(map.revs.values().max().cloned())
}

fn parse_record_type(s: &str) -> StoreResult<RecordType> {
    RecordType::parse(s)
        .ok_or_else(|| StoreError::InvalidRemote(format!("unknown record type {s}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::{
        Category, CategoryField, Checklist, ChecklistEntry, ChecklistEntryField, ChecklistField,
        ChecklistKind, Item, ItemField, ItemFieldValue, ItemKind, TimeMode,
    };
    use crate::core::merge::{Conflict, FieldConflict, Side};
    use chrono::{TimeZone, Utc};
    use serde_json::json;

    fn rev(wall_ms: i64, node: &str) -> Hlc {
        Hlc {
            wall_ms,
            counter: 0,
            node: node.into(),
        }
    }

    /// Far in the future so remote revisions sort after local ones.
    fn remote_rev(n: i64) -> Hlc {
        rev(4_000_000_000_000 + n, "remote")
    }

    fn new_item(title: &str) -> Item {
        Item::new(
            ItemKind::Reminder,
            title,
            Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap(),
            chrono_tz::Europe::Madrid,
            TimeMode::Floating,
        )
        .unwrap()
    }

    fn item_value(value: ItemFieldValue) -> Json {
        serde_json::to_value(value).unwrap()
    }

    fn remote(
        id: Uuid,
        field: ItemField,
        value: ItemFieldValue,
        rev: Hlc,
        seq: i64,
    ) -> RemoteFieldValue {
        RemoteFieldValue {
            record_type: RecordType::Item,
            record_id: id,
            field: field.as_str().into(),
            value: item_value(value),
            rev,
            server_seq: seq,
        }
    }

    fn all_fields(item: &Item, rev: Hlc, first_seq: i64) -> Vec<RemoteFieldValue> {
        ItemField::ALL
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                remote(
                    item.id,
                    f,
                    item.field_value(f),
                    rev.clone(),
                    first_seq + i as i64,
                )
            })
            .collect()
    }

    /// A store holding `item` fully synced (no pending changes).
    fn synced_store(title: &str) -> (Store, Item) {
        let mut store = Store::open_in_memory().unwrap();
        let item = store.create_item(&new_item(title)).unwrap();
        let ids: Vec<i64> = store
            .outbox_batch(100)
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect();
        store.ack_outbox(&ids).unwrap();
        (store, item)
    }

    #[test]
    fn unknown_record_is_created_when_all_fields_arrive() {
        let mut store = Store::open_in_memory().unwrap();
        let item = new_item("From server");
        let report = store
            .apply_remote(&all_fields(&item, remote_rev(1), 1))
            .unwrap();

        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert_eq!(loaded.title, "From server");
        assert_eq!(loaded.revs.get(ItemField::Title), Some(&remote_rev(1)));
        assert_eq!(report.applied, ItemField::ALL.len());
        assert_eq!(store.item_base_revs(item.id).unwrap(), loaded.revs);
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("10"));
    }

    #[test]
    fn split_record_is_staged_until_complete() {
        let mut store = Store::open_in_memory().unwrap();
        let item = new_item("Split");
        let values = all_fields(&item, remote_rev(1), 1);
        let (first, rest) = values.split_at(4);

        let report = store.apply_remote(first).unwrap();
        assert_eq!(report.staged, 4);
        assert!(store.get_item(item.id).unwrap().is_none());
        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("4"));

        store.apply_remote(rest).unwrap();
        assert_eq!(store.get_item(item.id).unwrap().unwrap().title, "Split");
    }

    #[test]
    fn remote_only_change_is_applied_becomes_base_and_advances_clock() {
        let (mut store, item) = synced_store("a");
        let r = remote_rev(5);
        store
            .apply_remote(&[remote(
                item.id,
                ItemField::Title,
                ItemFieldValue::Title("b".into()),
                r.clone(),
                20,
            )])
            .unwrap();

        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert_eq!(loaded.title, "b");
        assert_eq!(loaded.revs.get(ItemField::Title), Some(&r));
        assert_eq!(
            store.item_base_revs(item.id).unwrap().get(ItemField::Title),
            Some(&r)
        );

        // The local clock moved past the remote revision.
        let mut edited = loaded.clone();
        edited.notes = Some("later".into());
        let edited = store.update_item(&edited).unwrap();
        assert!(edited.revs.get(ItemField::Notes).unwrap() > &r);
    }

    #[test]
    fn already_known_revision_is_skipped() {
        let (mut store, item) = synced_store("a");
        let values = all_fields(&item, item.revs.get(ItemField::Title).unwrap().clone(), 1);
        let report = store.apply_remote(&values).unwrap();
        assert_eq!(report.skipped, ItemField::ALL.len());
        assert_eq!(report.applied, 0);
    }

    #[test]
    fn local_dirty_field_is_kept_when_remote_changes_another_field() {
        let (mut store, item) = synced_store("a");
        let mut edited = item.clone();
        edited.title = "local".into();
        store.update_item(&edited).unwrap();

        store
            .apply_remote(&[remote(
                item.id,
                ItemField::Notes,
                ItemFieldValue::Notes(Some("remote".into())),
                remote_rev(1),
                30,
            )])
            .unwrap();

        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert_eq!(loaded.title, "local");
        assert_eq!(loaded.notes.as_deref(), Some("remote"));
        assert!(store.list_conflicts().unwrap().is_empty());
        let batch = store.push_batch(10).unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].field, "title");
        assert_eq!(batch[0].base_rev.as_ref(), item.revs.get(ItemField::Title));
    }

    #[test]
    fn same_field_divergence_opens_a_conflict_and_holds_the_local_change() {
        let (mut store, item) = synced_store("a");
        let mut edited = item.clone();
        edited.title = "local".into();
        store.update_item(&edited).unwrap();

        let report = store
            .apply_remote(&[remote(
                item.id,
                ItemField::Title,
                ItemFieldValue::Title("remote".into()),
                remote_rev(1),
                30,
            )])
            .unwrap();

        assert_eq!(report.conflicts, 1);
        assert_eq!(store.get_item(item.id).unwrap().unwrap().title, "local");
        let conflicts = store.list_conflicts().unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].field.as_deref(), Some("title"));
        assert_eq!(
            conflicts[0].conflict,
            Conflict::Field(FieldConflict {
                field: ItemField::Title,
                local_value: ItemFieldValue::Title("local".into()),
                remote_value: ItemFieldValue::Title("remote".into()),
            })
        );
        // Held: still pending, but not offered for push.
        assert_eq!(store.pending_outbox_count().unwrap(), 1);
        assert!(store.push_batch(10).unwrap().is_empty());
    }

    #[test]
    fn identical_values_are_acknowledged_without_conflict() {
        let (mut store, item) = synced_store("a");
        let mut edited = item.clone();
        edited.completed = true;
        store.update_item(&edited).unwrap();

        let r = remote_rev(1);
        let report = store
            .apply_remote(&[remote(
                item.id,
                ItemField::Completed,
                ItemFieldValue::Completed(true),
                r.clone(),
                30,
            )])
            .unwrap();

        assert_eq!(report.acknowledged, 1);
        assert!(store.list_conflicts().unwrap().is_empty());
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        assert_eq!(
            store
                .item_base_revs(item.id)
                .unwrap()
                .get(ItemField::Completed),
            Some(&r)
        );
        assert_eq!(
            store
                .get_item(item.id)
                .unwrap()
                .unwrap()
                .revs
                .get(ItemField::Completed),
            Some(&r)
        );
    }

    #[test]
    fn own_write_echoed_back_acknowledges_the_pending_entry() {
        // The push was applied by the server but its response was lost.
        let mut store = Store::open_in_memory().unwrap();
        let item = store.create_item(&new_item("mine")).unwrap();
        let own_rev = item.revs.get(ItemField::Title).unwrap().clone();

        let report = store
            .apply_remote(&all_fields(&item, own_rev.clone(), 1))
            .unwrap();

        assert_eq!(report.acknowledged, ItemField::ALL.len());
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        assert_eq!(store.item_base_revs(item.id).unwrap(), item.revs);
        assert_eq!(store.get_item(item.id).unwrap().unwrap(), item);
    }

    #[test]
    fn remote_delete_versus_local_edit_is_a_conflict_and_keeps_the_record() {
        let (mut store, item) = synced_store("a");
        let mut edited = item.clone();
        edited.notes = Some("call landlord".into());
        store.update_item(&edited).unwrap();

        store
            .apply_remote(&[remote(
                item.id,
                ItemField::Deleted,
                ItemFieldValue::Deleted(true),
                remote_rev(1),
                30,
            )])
            .unwrap();

        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert!(!loaded.deleted);
        let conflicts = store.list_conflicts().unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(
            conflicts[0].conflict,
            Conflict::DeleteVsEdit {
                deleted_side: Side::Remote,
                edited_fields: vec![ItemField::Notes],
            }
        );
        // The local edit itself is not in conflict and can still be pushed.
        assert_eq!(store.push_batch(10).unwrap().len(), 1);
    }

    #[test]
    fn local_delete_versus_remote_edit_is_a_conflict_and_holds_the_delete() {
        let (mut store, item) = synced_store("a");
        store.soft_delete_item(item.id).unwrap();

        store
            .apply_remote(&[remote(
                item.id,
                ItemField::Title,
                ItemFieldValue::Title("renamed".into()),
                remote_rev(1),
                30,
            )])
            .unwrap();

        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert_eq!(loaded.title, "renamed");
        assert!(loaded.deleted);
        let conflicts = store.list_conflicts().unwrap();
        assert_eq!(
            conflicts[0].conflict,
            Conflict::DeleteVsEdit {
                deleted_side: Side::Local,
                edited_fields: vec![ItemField::Title],
            }
        );
        assert!(store.push_batch(10).unwrap().is_empty(), "delete is held");
    }

    #[test]
    fn resolving_with_local_value_queues_an_edit_based_on_the_remote_revision() {
        let (mut store, item) = synced_store("a");
        let mut edited = item.clone();
        edited.title = "local".into();
        store.update_item(&edited).unwrap();
        let r = remote_rev(1);
        store
            .apply_remote(&[remote(
                item.id,
                ItemField::Title,
                ItemFieldValue::Title("remote".into()),
                r.clone(),
                30,
            )])
            .unwrap();
        let conflict = store.list_conflicts().unwrap().remove(0);

        store
            .resolve_conflict(conflict.id, ConflictChoice::Local)
            .unwrap();

        assert!(store.list_conflicts().unwrap().is_empty());
        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert_eq!(loaded.title, "local");
        assert!(loaded.revs.get(ItemField::Title).unwrap() > &r);
        let batch = store.push_batch(10).unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].base_rev, Some(r));
        assert_eq!(
            batch[0].value,
            item_value(ItemFieldValue::Title("local".into()))
        );
        assert_eq!(store.pending_outbox_count().unwrap(), 1);
    }

    #[test]
    fn resolving_with_remote_value_adopts_it() {
        let (mut store, item) = synced_store("a");
        store.soft_delete_item(item.id).unwrap();
        store
            .apply_remote(&[remote(
                item.id,
                ItemField::Title,
                ItemFieldValue::Title("renamed".into()),
                remote_rev(1),
                30,
            )])
            .unwrap();
        let conflict = store.list_conflicts().unwrap().remove(0);

        store
            .resolve_conflict(conflict.id, ConflictChoice::Remote)
            .unwrap();

        let loaded = store.get_item(item.id).unwrap().unwrap();
        assert!(!loaded.deleted, "remote side never deleted it");
        let batch = store.push_batch(10).unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].field, "deleted");
        assert_eq!(
            batch[0].base_rev.as_ref(),
            item.revs.get(ItemField::Deleted)
        );
    }

    #[test]
    fn list_conflicts_skips_unknown_record_types() {
        let store = Store::open_in_memory().unwrap();
        store
            .conn
            .execute(
                "INSERT INTO conflicts (record_type, record_id, field, detail, created_at)
                 VALUES ('widget', ?1, 'title', '{}', '2026-01-01T00:00:00.000Z')",
                [Uuid::new_v4().to_string()],
            )
            .unwrap();

        assert!(store.list_conflicts().unwrap().is_empty());
    }

    #[test]
    fn resolving_unknown_conflict_fails() {
        let mut store = Store::open_in_memory().unwrap();
        assert!(matches!(
            store.resolve_conflict(99, ConflictChoice::Local),
            Err(super::super::StoreError::ConflictNotFound(99))
        ));
    }

    #[test]
    fn push_batch_coalesces_to_latest_change_and_ack_drops_superseded_entries() {
        let mut store = Store::open_in_memory().unwrap();
        let item = store.create_item(&new_item("v1")).unwrap();
        let mut edited = item.clone();
        edited.title = "v2".into();
        let edited = store.update_item(&edited).unwrap();

        let batch = store.push_batch(100).unwrap();
        assert_eq!(batch.len(), ItemField::ALL.len());
        let title = batch.iter().find(|c| c.field == "title").unwrap();
        assert_eq!(
            title.rev,
            edited.revs.get(ItemField::Title).unwrap().clone()
        );
        assert_eq!(title.base_rev, None);

        let ids: Vec<i64> = batch.iter().map(|c| c.outbox_id).collect();
        store.ack_outbox(&ids).unwrap();
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
        assert_eq!(store.item_base_revs(item.id).unwrap(), edited.revs);
    }

    #[test]
    fn category_same_field_divergence_is_a_conflict() {
        let mut store = Store::open_in_memory().unwrap();
        let cat = store
            .create_category(&Category::new("Health", TimeMode::Floating).unwrap())
            .unwrap();
        let ids: Vec<i64> = store
            .outbox_batch(100)
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect();
        store.ack_outbox(&ids).unwrap();
        let mut renamed = cat.clone();
        renamed.name = "Local".into();
        store.update_category(&renamed).unwrap();

        store
            .apply_remote(&[RemoteFieldValue {
                record_type: RecordType::Category,
                record_id: cat.id,
                field: CategoryField::Name.as_str().into(),
                value: json!("Remote"),
                rev: remote_rev(1),
                server_seq: 7,
            }])
            .unwrap();

        let conflicts = store.list_conflicts().unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].record_type, RecordType::Category);
        assert_eq!(store.get_category(cat.id).unwrap().unwrap().name, "Local");

        store
            .resolve_conflict(conflicts[0].id, ConflictChoice::Remote)
            .unwrap();
        assert_eq!(store.get_category(cat.id).unwrap().unwrap().name, "Remote");
    }

    fn ack_all(store: &mut Store) {
        let ids: Vec<i64> = store
            .outbox_batch(100)
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect();
        store.ack_outbox(&ids).unwrap();
    }

    /// A store holding a fully synced shopping list.
    fn synced_list() -> (Store, Checklist) {
        let mut store = Store::open_in_memory().unwrap();
        let list = store
            .create_checklist(&Checklist::new(ChecklistKind::Shop, "Groceries", "a0").unwrap())
            .unwrap();
        ack_all(&mut store);
        (store, list)
    }

    fn list_deleted(id: Uuid, rev: Hlc, seq: i64) -> RemoteFieldValue {
        RemoteFieldValue {
            record_type: RecordType::Checklist,
            record_id: id,
            field: DELETED.into(),
            value: json!(true),
            rev,
            server_seq: seq,
        }
    }

    fn entry_fields(entry: &ChecklistEntry, rev: Hlc, first_seq: i64) -> Vec<RemoteFieldValue> {
        ChecklistEntryField::ALL
            .into_iter()
            .enumerate()
            .map(|(i, f)| RemoteFieldValue {
                record_type: RecordType::ChecklistEntry,
                record_id: entry.id,
                field: f.as_str().into(),
                value: entry.field_json(f),
                rev: rev.clone(),
                server_seq: first_seq + i as i64,
            })
            .collect()
    }

    #[test]
    fn remote_list_delete_without_pending_entries_applies() {
        let (mut store, list) = synced_list();
        store
            .apply_remote(&[list_deleted(list.id, remote_rev(1), 10)])
            .unwrap();

        assert!(store.get_checklist(list.id).unwrap().unwrap().deleted);
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
    }

    #[test]
    fn remote_list_delete_wins_over_a_local_rename() {
        let (mut store, list) = synced_list();
        let mut renamed = list.clone();
        renamed.name = "Market".into();
        store.update_checklist(&renamed).unwrap();

        store
            .apply_remote(&[list_deleted(list.id, remote_rev(1), 10)])
            .unwrap();

        let loaded = store.get_checklist(list.id).unwrap().unwrap();
        assert!(loaded.deleted);
        assert_eq!(loaded.name, "Market");
        assert!(store.list_conflicts().unwrap().is_empty());
    }

    #[test]
    fn new_entry_and_list_delete_in_one_batch_restore_the_list() {
        let (mut store, list) = synced_list();
        let entry = ChecklistEntry::new(list.id, "bread", "a0").unwrap();
        let mut batch = entry_fields(&entry, remote_rev(2), 20);
        batch.push(list_deleted(list.id, remote_rev(1), 10));

        let report = store.apply_remote(&batch).unwrap();

        assert_eq!(report.conflicts, 0);
        let loaded = store.get_checklist(list.id).unwrap().unwrap();
        assert!(!loaded.deleted);
        assert!(loaded.revs.get(ChecklistField::Deleted).unwrap() > &remote_rev(2));
        assert_eq!(store.list_entries(list.id).unwrap().len(), 1);
        let push = store.push_batch(10).unwrap();
        assert_eq!(push.len(), 1);
        assert_eq!(push[0].field, DELETED);
        assert_eq!(push[0].value, json!(false));
        assert_eq!(push[0].base_rev, Some(remote_rev(1)));
    }

    #[test]
    fn remote_entry_edit_in_a_deleted_list_restores_the_list() {
        let (mut store, list) = synced_list();
        let entry = store
            .create_entry(&ChecklistEntry::new(list.id, "bread", "a0").unwrap())
            .unwrap();
        ack_all(&mut store);
        store
            .apply_remote(&[list_deleted(list.id, remote_rev(1), 10)])
            .unwrap();
        assert!(store.get_checklist(list.id).unwrap().unwrap().deleted);

        store
            .apply_remote(&[RemoteFieldValue {
                record_type: RecordType::ChecklistEntry,
                record_id: entry.id,
                field: ChecklistEntryField::Done.as_str().into(),
                value: json!(true),
                rev: remote_rev(2),
                server_seq: 11,
            }])
            .unwrap();

        assert!(!store.get_checklist(list.id).unwrap().unwrap().deleted);
        assert_eq!(
            store.push_batch(10).unwrap()[0].base_rev,
            Some(remote_rev(1))
        );
    }

    #[test]
    fn deleted_entry_in_a_batch_keeps_the_list_deleted() {
        // Only live entries pull their list back.
        let (mut store, list) = synced_list();
        let entry = ChecklistEntry::new(list.id, "bread", "a0").unwrap();
        let mut batch = entry_fields(&entry, remote_rev(2), 20);
        batch.retain(|v| v.field != DELETED);
        batch.push(RemoteFieldValue {
            record_type: RecordType::ChecklistEntry,
            record_id: entry.id,
            field: DELETED.into(),
            value: json!(true),
            rev: remote_rev(2),
            server_seq: 30,
        });
        batch.push(list_deleted(list.id, remote_rev(1), 10));

        store.apply_remote(&batch).unwrap();

        assert!(store.get_checklist(list.id).unwrap().unwrap().deleted);
        assert_eq!(store.pending_outbox_count().unwrap(), 0);
    }

    #[test]
    fn cursor_only_moves_forward() {
        let mut store = Store::open_in_memory().unwrap();
        let item = new_item("x");
        store
            .apply_remote(&all_fields(&item, remote_rev(1), 50))
            .unwrap();
        store
            .apply_remote(&[remote(
                item.id,
                ItemField::Title,
                ItemFieldValue::Title("y".into()),
                remote_rev(2),
                3,
            )])
            .unwrap();
        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("59"));
    }
}
