//! Local persistence of checklists and their entries (shopping lists and the
//! "Needs" list). Mirrors the category functions: one transaction per
//! mutation, one HLC tick, one outbox entry per changed field.

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row};
use uuid::Uuid;

use super::{
    RecordType, STATE_LAST_HLC, Store, StoreError, StoreResult, columns, enqueue_outbox,
    parse_text, put_state, read_revs, rev_value, upsert,
};
use crate::core::domain::{
    Checklist, ChecklistEntry, ChecklistEntryField, ChecklistField, ChecklistKind, FieldRevs,
};

impl Store {
    pub fn create_checklist(&mut self, list: &Checklist) -> StoreResult<Checklist> {
        list.validate()?;
        if self.get_checklist(list.id)?.is_some() {
            return Err(StoreError::AlreadyExists(list.id));
        }
        let rev = self.tick();
        let mut stored = list.clone();
        stored.revs = FieldRevs::new();
        for field in ChecklistField::ALL {
            stored.revs.set(field, rev.clone());
        }
        let tx = self.conn.transaction()?;
        write_checklist(&tx, &stored)?;
        for field in ChecklistField::ALL {
            let value = stored.field_json(field).to_string();
            enqueue_outbox(
                &tx,
                RecordType::Checklist,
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

    pub fn update_checklist(&mut self, list: &Checklist) -> StoreResult<Checklist> {
        list.validate()?;
        let existing = self
            .get_checklist(list.id)?
            .ok_or(StoreError::NotFound(list.id))?;
        let changed: Vec<ChecklistField> = ChecklistField::ALL
            .into_iter()
            .filter(|&f| existing.field_json(f) != list.field_json(f))
            .collect();
        if changed.is_empty() {
            return Ok(existing);
        }
        let rev = self.tick();
        let mut updated = existing;
        updated.kind = list.kind;
        updated.name = list.name.clone();
        updated.position = list.position.clone();
        updated.deleted = list.deleted;
        for &field in &changed {
            updated.revs.set(field, rev.clone());
        }
        let tx = self.conn.transaction()?;
        write_checklist(&tx, &updated)?;
        for field in changed {
            let value = updated.field_json(field).to_string();
            enqueue_outbox(
                &tx,
                RecordType::Checklist,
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

    pub fn soft_delete_checklist(&mut self, id: Uuid) -> StoreResult<()> {
        let mut list = self.get_checklist(id)?.ok_or(StoreError::NotFound(id))?;
        list.deleted = true;
        self.update_checklist(&list).map(|_| ())
    }

    pub fn get_checklist(&self, id: Uuid) -> StoreResult<Option<Checklist>> {
        query_checklist(&self.conn, id)
    }

    /// Live (non-tombstoned) checklists ordered by position.
    pub fn list_checklists(&self) -> StoreResult<Vec<Checklist>> {
        let sql = format!(
            "SELECT {} FROM checklists WHERE deleted = 0 ORDER BY position, id",
            checklist_columns()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let lists = stmt
            .query_map([], checklist_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(lists)
    }

    pub fn create_entry(&mut self, entry: &ChecklistEntry) -> StoreResult<ChecklistEntry> {
        entry.validate()?;
        if self.get_entry(entry.id)?.is_some() {
            return Err(StoreError::AlreadyExists(entry.id));
        }
        let rev = self.tick();
        let mut stored = entry.clone();
        stored.revs = FieldRevs::new();
        for field in ChecklistEntryField::ALL {
            stored.revs.set(field, rev.clone());
        }
        let tx = self.conn.transaction()?;
        write_entry(&tx, &stored)?;
        for field in ChecklistEntryField::ALL {
            let value = stored.field_json(field).to_string();
            enqueue_outbox(
                &tx,
                RecordType::ChecklistEntry,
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

    pub fn update_entry(&mut self, entry: &ChecklistEntry) -> StoreResult<ChecklistEntry> {
        entry.validate()?;
        let existing = self
            .get_entry(entry.id)?
            .ok_or(StoreError::NotFound(entry.id))?;
        let changed: Vec<ChecklistEntryField> = ChecklistEntryField::ALL
            .into_iter()
            .filter(|&f| existing.field_json(f) != entry.field_json(f))
            .collect();
        if changed.is_empty() {
            return Ok(existing);
        }
        let rev = self.tick();
        let mut updated = existing;
        updated.checklist_id = entry.checklist_id;
        updated.text = entry.text.clone();
        updated.done = entry.done;
        updated.position = entry.position.clone();
        updated.deleted = entry.deleted;
        for &field in &changed {
            updated.revs.set(field, rev.clone());
        }
        let tx = self.conn.transaction()?;
        write_entry(&tx, &updated)?;
        for field in changed {
            let value = updated.field_json(field).to_string();
            enqueue_outbox(
                &tx,
                RecordType::ChecklistEntry,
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

    pub fn soft_delete_entry(&mut self, id: Uuid) -> StoreResult<()> {
        let mut entry = self.get_entry(id)?.ok_or(StoreError::NotFound(id))?;
        entry.deleted = true;
        self.update_entry(&entry).map(|_| ())
    }

    /// Tombstones every live done entry of one checklist in a single
    /// transaction with one HLC tick. Returns how many were tombstoned.
    pub fn soft_delete_done_entries(&mut self, checklist_id: Uuid) -> StoreResult<usize> {
        let done: Vec<ChecklistEntry> = self
            .list_entries(checklist_id)?
            .into_iter()
            .filter(|e| e.done)
            .collect();
        if done.is_empty() {
            return Ok(0);
        }
        let rev = self.tick();
        let tx = self.conn.transaction()?;
        let count = done.len();
        for mut entry in done {
            entry.deleted = true;
            entry.revs.set(ChecklistEntryField::Deleted, rev.clone());
            write_entry(&tx, &entry)?;
            let value = entry.field_json(ChecklistEntryField::Deleted).to_string();
            enqueue_outbox(
                &tx,
                RecordType::ChecklistEntry,
                entry.id,
                ChecklistEntryField::Deleted.as_str(),
                &rev,
                &value,
            )?;
        }
        put_state(&tx, STATE_LAST_HLC, &rev.to_sortable_string())?;
        tx.commit()?;
        Ok(count)
    }

    pub fn get_entry(&self, id: Uuid) -> StoreResult<Option<ChecklistEntry>> {
        query_entry(&self.conn, id)
    }

    /// Live entries of one checklist ordered by position.
    pub fn list_entries(&self, checklist_id: Uuid) -> StoreResult<Vec<ChecklistEntry>> {
        let sql = format!(
            "SELECT {} FROM checklist_entries WHERE checklist_id = ?1 AND deleted = 0 \
             ORDER BY position, id",
            entry_columns()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let entries = stmt
            .query_map([checklist_id.to_string()], entry_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(entries)
    }
}

fn checklist_columns() -> String {
    columns(ChecklistField::ALL.into_iter().map(ChecklistField::as_str))
}

fn entry_columns() -> String {
    columns(
        ChecklistEntryField::ALL
            .into_iter()
            .map(ChecklistEntryField::as_str),
    )
}

pub(super) fn query_checklist(conn: &Connection, id: Uuid) -> StoreResult<Option<Checklist>> {
    let sql = format!(
        "SELECT {} FROM checklists WHERE id = ?1",
        checklist_columns()
    );
    Ok(conn
        .query_row(&sql, [id.to_string()], checklist_from_row)
        .optional()?)
}

pub(super) fn query_entry(conn: &Connection, id: Uuid) -> StoreResult<Option<ChecklistEntry>> {
    let sql = format!(
        "SELECT {} FROM checklist_entries WHERE id = ?1",
        entry_columns()
    );
    Ok(conn
        .query_row(&sql, [id.to_string()], entry_from_row)
        .optional()?)
}

pub(super) fn write_checklist(conn: &Connection, list: &Checklist) -> StoreResult<()> {
    let mut values = vec![Value::Text(list.id.to_string())];
    for field in ChecklistField::ALL {
        values.push(match field {
            ChecklistField::Kind => Value::Text(list.kind.as_str().to_owned()),
            ChecklistField::Name => Value::Text(list.name.clone()),
            ChecklistField::Position => Value::Text(list.position.clone()),
            ChecklistField::Deleted => Value::Integer(i64::from(list.deleted)),
        });
        values.push(rev_value(list.revs.get(field)));
    }
    upsert(conn, "checklists", &checklist_columns(), values)
}

pub(super) fn write_entry(conn: &Connection, entry: &ChecklistEntry) -> StoreResult<()> {
    let mut values = vec![Value::Text(entry.id.to_string())];
    for field in ChecklistEntryField::ALL {
        values.push(match field {
            ChecklistEntryField::ChecklistId => Value::Text(entry.checklist_id.to_string()),
            ChecklistEntryField::Text => Value::Text(entry.text.clone()),
            ChecklistEntryField::Done => Value::Integer(i64::from(entry.done)),
            ChecklistEntryField::Position => Value::Text(entry.position.clone()),
            ChecklistEntryField::Deleted => Value::Integer(i64::from(entry.deleted)),
        });
        values.push(rev_value(entry.revs.get(field)));
    }
    upsert(conn, "checklist_entries", &entry_columns(), values)
}

fn checklist_from_row(row: &Row<'_>) -> rusqlite::Result<Checklist> {
    Ok(Checklist {
        id: parse_text(row, "id", |s| Uuid::parse_str(s).ok())?,
        kind: parse_text(row, "kind", ChecklistKind::parse)?,
        name: row.get("name")?,
        position: row.get("position")?,
        deleted: row.get("deleted")?,
        revs: read_revs(row, ChecklistField::ALL, ChecklistField::as_str)?,
    })
}

fn entry_from_row(row: &Row<'_>) -> rusqlite::Result<ChecklistEntry> {
    Ok(ChecklistEntry {
        id: parse_text(row, "id", |s| Uuid::parse_str(s).ok())?,
        checklist_id: parse_text(row, "checklist_id", |s| Uuid::parse_str(s).ok())?,
        text: row.get("text")?,
        done: row.get("done")?,
        position: row.get("position")?,
        deleted: row.get("deleted")?,
        revs: read_revs(row, ChecklistEntryField::ALL, ChecklistEntryField::as_str)?,
    })
}
