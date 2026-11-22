//! One sync round: pull, push, settle rejections.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Mutex;

use super::transport::{ChangeKey, SyncTransport};
use super::{SyncError, SyncResult};
use crate::core::store::{Store, StoreResult};

/// Short, scoped access to the store. A round locks it only around each
/// store read or write, never across a network call, so the UI keeps
/// working while a round waits on the server.
pub trait StoreAccess {
    fn with_store<R>(&self, f: impl FnOnce(&mut Store) -> StoreResult<R>) -> SyncResult<R>;
}

impl StoreAccess for Mutex<Store> {
    fn with_store<R>(&self, f: impl FnOnce(&mut Store) -> StoreResult<R>) -> SyncResult<R> {
        let mut store = self.lock().map_err(|_| SyncError::StoreUnavailable)?;
        Ok(f(&mut store)?)
    }
}

/// Exclusive access for callers that own the store outright.
struct Exclusive<'a>(RefCell<&'a mut Store>);

impl StoreAccess for Exclusive<'_> {
    fn with_store<R>(&self, f: impl FnOnce(&mut Store) -> StoreResult<R>) -> SyncResult<R> {
        Ok(f(&mut self.0.borrow_mut())?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncEngine {
    /// Field values requested per pull page.
    pub page_size: usize,
    /// Field changes sent per push call.
    pub push_batch_size: usize,
}

impl Default for SyncEngine {
    fn default() -> Self {
        Self {
            page_size: 500,
            push_batch_size: 200,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SyncReport {
    /// Remote field values received.
    pub pulled: usize,
    /// Local changes the server accepted.
    pub pushed: usize,
    /// Local changes the server rejected for a stale base.
    pub rejected: usize,
    /// Conflicts opened during this round.
    pub conflicts: usize,
}

impl SyncEngine {
    /// Runs one sync round:
    /// 1. pull every page since the cursor and apply it (the store persists
    ///    the cursor in the same transaction as each page);
    /// 2. push the outbox in batches, each change carrying its base revision;
    /// 3. acknowledge accepted changes;
    /// 4. if any change was rejected, pull again: the store turns each
    ///    rejected change into an acknowledgement (server already holds the
    ///    same value) or a conflict that holds it out of later pushes.
    ///
    /// Rejected entries are never deleted here; they stay in the outbox until
    /// acknowledged or superseded by `Store::resolve_conflict`.
    pub fn sync_once(
        &self,
        store: &mut Store,
        transport: &dyn SyncTransport,
    ) -> SyncResult<SyncReport> {
        self.sync_with(&Exclusive(RefCell::new(store)), transport)
    }

    /// [`Self::sync_once`] over a shared store, locking it per step. Local
    /// edits made between steps are safe: acknowledging removes only entries
    /// up to the pushed one, so a newer edit of the same field stays queued
    /// (based on the revision just acknowledged), and a pulled value meets
    /// a newer pending edit exactly as if the edit had come first. Callers
    /// must not run two rounds on the same store at once.
    pub fn sync_with(
        &self,
        store: &impl StoreAccess,
        transport: &dyn SyncTransport,
    ) -> SyncResult<SyncReport> {
        let mut report = SyncReport::default();
        self.pull_all(store, transport, &mut report)?;
        loop {
            let batch = store.with_store(|s| s.push_batch(self.push_batch_size))?;
            if batch.is_empty() {
                break;
            }
            let outcome = transport.push(&batch)?;
            let accepted: HashSet<ChangeKey> = outcome.accepted.into_iter().collect();
            let rejected: HashSet<ChangeKey> = outcome.rejected.into_iter().collect();
            let accepted_ids: Vec<i64> = batch
                .iter()
                .filter(|change| accepted.contains(&ChangeKey::of(change)))
                .map(|change| change.outbox_id)
                .collect();
            store.with_store(|s| s.ack_outbox(&accepted_ids))?;
            report.pushed += accepted_ids.len();
            let rejected_count = batch
                .iter()
                .filter(|change| rejected.contains(&ChangeKey::of(change)))
                .count();
            report.rejected += rejected_count;
            if rejected_count > 0 {
                self.pull_all(store, transport, &mut report)?;
            }
            if accepted_ids.is_empty() {
                // No progress: whatever is left is retried next round.
                break;
            }
        }
        Ok(report)
    }

    fn pull_all(
        &self,
        store: &impl StoreAccess,
        transport: &dyn SyncTransport,
        report: &mut SyncReport,
    ) -> SyncResult<()> {
        let page_size = self.page_size.max(1);
        loop {
            let cursor = match store.with_store(|s| s.server_cursor())? {
                Some(cursor) => cursor.parse::<i64>().map_err(|_| {
                    SyncError::Protocol(format!("invalid stored cursor {cursor:?}"))
                })?,
                None => 0,
            };
            let batch = transport.pull(cursor, page_size)?;
            let Some(max_seq) = batch.max_seq else {
                return Ok(());
            };
            if max_seq <= cursor || batch.values.iter().any(|v| v.server_seq <= cursor) {
                return Err(SyncError::Protocol(
                    "pull returned values at or before the cursor".into(),
                ));
            }
            let applied = store.with_store(|s| {
                let applied = s.apply_remote(&batch.values)?;
                // Rows of unknown record types are not applied, but the
                // cursor must still move past them.
                s.advance_server_cursor(max_seq)?;
                Ok(applied)
            })?;
            report.pulled += batch.values.len();
            report.conflicts += applied.conflicts;
            if batch.raw_count < page_size {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::{
        Checklist, ChecklistEntry, ChecklistField, ChecklistKind, Item, ItemField, ItemFieldValue,
        ItemKind, OccurrenceField, OccurrenceState, TimeMode,
    };
    use crate::core::merge::{ChecklistFieldConflict, Conflict, OccurrenceFieldConflict, Side};
    use crate::core::store::{ConflictChoice, RecordType, RemoteFieldValue};
    use crate::sync::memory::MemoryTransport;
    use crate::sync::transport::PulledBatch;
    use chrono::{TimeZone, Utc};

    fn engine() -> SyncEngine {
        SyncEngine::default()
    }

    fn new_item(title: &str) -> Item {
        Item::new(
            ItemKind::Reminder,
            title,
            Utc.with_ymd_and_hms(2026, 4, 1, 9, 0, 0).unwrap(),
            chrono_tz::Europe::Madrid,
            TimeMode::Fixed,
        )
        .unwrap()
    }

    /// Two devices that both hold `item`, fully synced through `server`.
    fn two_synced_devices(server: &MemoryTransport) -> (Store, Store, Item) {
        let mut a = Store::open_in_memory().unwrap();
        let mut b = Store::open_in_memory().unwrap();
        let item = a.create_item(&new_item("Pay rent")).unwrap();
        engine().sync_once(&mut a, server).unwrap();
        engine().sync_once(&mut b, server).unwrap();
        assert_eq!(b.get_item(item.id).unwrap().unwrap().title, "Pay rent");
        (a, b, item)
    }

    fn edit(store: &mut Store, id: uuid::Uuid, f: impl FnOnce(&mut Item)) {
        let mut item = store.get_item(id).unwrap().unwrap();
        f(&mut item);
        store.update_item(&item).unwrap();
    }

    #[test]
    fn shared_store_is_unlocked_during_network_calls() {
        struct Probe<'a> {
            store: &'a Mutex<Store>,
            server: MemoryTransport,
            edited: std::cell::Cell<bool>,
        }
        impl SyncTransport for Probe<'_> {
            fn push(
                &self,
                changes: &[crate::core::store::PushChange],
            ) -> SyncResult<crate::sync::PushOutcome> {
                // A UI command can edit while the push is in flight.
                let mut store = self.store.try_lock().expect("store locked during push");
                if !self.edited.replace(true) {
                    store.create_item(&new_item("Added mid-push")).unwrap();
                }
                drop(store);
                self.server.push(changes)
            }
            fn pull(&self, cursor: i64, limit: usize) -> SyncResult<PulledBatch> {
                assert!(self.store.try_lock().is_ok(), "store locked during pull");
                self.server.pull(cursor, limit)
            }
        }
        let store = Mutex::new(Store::open_in_memory().unwrap());
        store
            .lock()
            .unwrap()
            .create_item(&new_item("First"))
            .unwrap();
        let probe = Probe {
            store: &store,
            server: MemoryTransport::new(),
            edited: std::cell::Cell::new(false),
        };

        engine().sync_with(&store, &probe).unwrap();

        // The edit made mid-push was queued and pushed in the same round.
        assert_eq!(store.lock().unwrap().pending_outbox_count().unwrap(), 0);
        assert_eq!(probe.server.row_count(), 2 * ItemField::ALL.len());
    }

    #[test]
    fn first_sync_pushes_everything_and_second_device_receives_it() {
        let server = MemoryTransport::new();
        let (a, b, item) = two_synced_devices(&server);
        assert_eq!(a.pending_outbox_count().unwrap(), 0);
        assert_eq!(server.row_count(), ItemField::ALL.len());
        let on_b = b.get_item(item.id).unwrap().unwrap();
        assert_eq!(on_b, a.get_item(item.id).unwrap().unwrap());
    }

    #[test]
    fn edits_to_different_fields_on_two_devices_merge() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_synced_devices(&server);
        edit(&mut a, item.id, |i| i.title = "Pay rent (March)".into());
        edit(&mut b, item.id, |i| i.notes = Some("IBAN in email".into()));

        engine().sync_once(&mut a, &server).unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        assert_eq!(report.conflicts, 0);
        for store in [&a, &b] {
            let merged = store.get_item(item.id).unwrap().unwrap();
            assert_eq!(merged.title, "Pay rent (March)");
            assert_eq!(merged.notes.as_deref(), Some("IBAN in email"));
            assert!(store.list_conflicts().unwrap().is_empty());
            assert_eq!(store.pending_outbox_count().unwrap(), 0);
        }
        assert_eq!(a.get_item(item.id).unwrap(), b.get_item(item.id).unwrap());
    }

    #[test]
    fn same_field_edit_conflicts_on_second_device_and_resolution_pushes() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_synced_devices(&server);
        edit(&mut a, item.id, |i| i.title = "From A".into());
        edit(&mut b, item.id, |i| i.title = "From B".into());

        engine().sync_once(&mut a, &server).unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();

        assert_eq!(report.conflicts, 1);
        assert_eq!(report.pushed, 0, "the conflicting change is held");
        assert_eq!(b.get_item(item.id).unwrap().unwrap().title, "From B");
        let conflict = b.list_conflicts().unwrap().remove(0);
        assert!(matches!(
            &conflict.conflict,
            Conflict::Field(f) if f.field == ItemField::Title
                && f.local_value == ItemFieldValue::Title("From B".into())
                && f.remote_value == ItemFieldValue::Title("From A".into())
        ));

        b.resolve_conflict(conflict.id, ConflictChoice::Local)
            .unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();
        assert_eq!((report.pushed, report.rejected), (1, 0));
        assert_eq!(b.pending_outbox_count().unwrap(), 0);

        engine().sync_once(&mut a, &server).unwrap();
        assert_eq!(a.get_item(item.id).unwrap().unwrap().title, "From B");
        assert!(a.list_conflicts().unwrap().is_empty());
    }

    #[test]
    fn delete_versus_edit_is_a_conflict_not_a_silent_loss() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_synced_devices(&server);
        a.soft_delete_item(item.id).unwrap();
        edit(&mut b, item.id, |i| i.notes = Some("still needed".into()));

        engine().sync_once(&mut a, &server).unwrap();
        engine().sync_once(&mut b, &server).unwrap();

        let on_b = b.get_item(item.id).unwrap().unwrap();
        assert!(!on_b.deleted, "B keeps the edited record alive");
        let conflicts = b.list_conflicts().unwrap();
        assert_eq!(
            conflicts[0].conflict,
            Conflict::DeleteVsEdit {
                deleted_side: Side::Remote,
                edited_fields: vec![ItemField::Notes],
            }
        );

        // Keeping the record pushes the undelete on top of the delete.
        b.resolve_conflict(conflicts[0].id, ConflictChoice::Local)
            .unwrap();
        engine().sync_once(&mut b, &server).unwrap();
        engine().sync_once(&mut a, &server).unwrap();
        let on_a = a.get_item(item.id).unwrap().unwrap();
        assert!(!on_a.deleted);
        assert_eq!(on_a.notes.as_deref(), Some("still needed"));
    }

    #[test]
    fn local_delete_versus_remote_edit_holds_the_delete_until_resolved() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_synced_devices(&server);
        edit(&mut a, item.id, |i| i.title = "Renamed".into());
        b.soft_delete_item(item.id).unwrap();

        engine().sync_once(&mut a, &server).unwrap();
        engine().sync_once(&mut b, &server).unwrap();

        let conflicts = b.list_conflicts().unwrap();
        assert!(matches!(
            conflicts[0].conflict,
            Conflict::DeleteVsEdit {
                deleted_side: Side::Local,
                ..
            }
        ));
        engine().sync_once(&mut a, &server).unwrap();
        assert!(
            !a.get_item(item.id).unwrap().unwrap().deleted,
            "delete not pushed yet"
        );

        b.resolve_conflict(conflicts[0].id, ConflictChoice::Local)
            .unwrap();
        engine().sync_once(&mut b, &server).unwrap();
        engine().sync_once(&mut a, &server).unwrap();
        assert!(a.get_item(item.id).unwrap().unwrap().deleted);
    }

    // ----- per-occurrence completion -----

    fn day(d: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(2026, 4, d).unwrap()
    }

    /// Two devices that both hold a synced daily `item`.
    fn two_devices_with_daily_item(server: &MemoryTransport) -> (Store, Store, Item) {
        let mut a = Store::open_in_memory().unwrap();
        let mut b = Store::open_in_memory().unwrap();
        let mut item = new_item("Pills");
        item.recurrence = Some(crate::core::recurrence::Recurrence::daily());
        let item = a.create_item(&item).unwrap();
        engine().sync_once(&mut a, server).unwrap();
        engine().sync_once(&mut b, server).unwrap();
        (a, b, item)
    }

    fn sync_all(a: &mut Store, b: &mut Store, server: &MemoryTransport) {
        engine().sync_once(a, server).unwrap();
        engine().sync_once(b, server).unwrap();
        engine().sync_once(a, server).unwrap();
    }

    #[test]
    fn a_completed_occurrence_syncs_to_the_other_device() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_devices_with_daily_item(&server);
        a.set_occurrence_completed(item.id, day(3), true).unwrap();
        sync_all(&mut a, &mut b, &server);

        let id = OccurrenceState::id_for(item.id, day(3));
        assert!(b.get_occurrence(id).unwrap().unwrap().completed);
        assert_eq!(b.get_occurrence(id).unwrap(), a.get_occurrence(id).unwrap());
        assert_eq!(
            server.row_count(),
            ItemField::ALL.len() + OccurrenceField::ALL.len()
        );
        // Undo on B reaches A as a normal field edit.
        b.set_occurrence_completed(item.id, day(3), false).unwrap();
        sync_all(&mut a, &mut b, &server);
        assert!(!a.get_occurrence(id).unwrap().unwrap().completed);
        assert!(a.list_conflicts().unwrap().is_empty());
    }

    #[test]
    fn two_devices_completing_the_same_occurrence_converge_without_a_conflict() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_devices_with_daily_item(&server);
        a.set_occurrence_completed(item.id, day(3), true).unwrap();
        b.set_occurrence_completed(item.id, day(3), true).unwrap();

        engine().sync_once(&mut a, &server).unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        assert_eq!(report.conflicts, 0);
        for store in [&a, &b] {
            assert!(store.list_conflicts().unwrap().is_empty());
            assert_eq!(store.pending_outbox_count().unwrap(), 0);
            assert_eq!(
                store.completed_occurrences().unwrap(),
                std::collections::HashSet::from([(item.id, day(3))])
            );
        }
        // One record on the server, not one per device.
        assert_eq!(
            server.row_count(),
            ItemField::ALL.len() + OccurrenceField::ALL.len()
        );
    }

    #[test]
    fn different_occurrences_completed_on_two_devices_merge() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_devices_with_daily_item(&server);
        a.set_occurrence_completed(item.id, day(3), true).unwrap();
        b.set_occurrence_completed(item.id, day(4), true).unwrap();
        sync_all(&mut a, &mut b, &server);

        let both = std::collections::HashSet::from([(item.id, day(3)), (item.id, day(4))]);
        for store in [&a, &b] {
            assert!(store.list_conflicts().unwrap().is_empty());
            assert_eq!(store.completed_occurrences().unwrap(), both);
        }
    }

    #[test]
    fn undo_versus_redo_of_the_same_occurrence_is_a_same_field_conflict() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_devices_with_daily_item(&server);
        a.set_occurrence_completed(item.id, day(3), true).unwrap();
        sync_all(&mut a, &mut b, &server);
        // Offline: A undoes it; B undoes and then redoes it.
        a.set_occurrence_completed(item.id, day(3), false).unwrap();
        b.set_occurrence_completed(item.id, day(3), false).unwrap();
        b.set_occurrence_completed(item.id, day(3), true).unwrap();

        engine().sync_once(&mut a, &server).unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();

        assert_eq!(report.conflicts, 1);
        let conflict = b.list_conflicts().unwrap().remove(0);
        assert_eq!(conflict.record_type, RecordType::Occurrence);
        assert_eq!(
            conflict.conflict,
            Conflict::OccurrenceField(OccurrenceFieldConflict {
                field: OccurrenceField::Completed,
                local_value: serde_json::json!(true),
                remote_value: serde_json::json!(false),
            })
        );
        // Nothing overwritten until the user chooses.
        let id = OccurrenceState::id_for(item.id, day(3));
        assert!(b.get_occurrence(id).unwrap().unwrap().completed);

        b.resolve_conflict(conflict.id, ConflictChoice::Remote)
            .unwrap();
        sync_all(&mut a, &mut b, &server);
        for store in [&a, &b] {
            assert!(!store.get_occurrence(id).unwrap().unwrap().completed);
            assert!(store.list_conflicts().unwrap().is_empty());
        }
    }

    #[test]
    fn deleting_the_item_tombstones_its_occurrences_on_every_device() {
        let server = MemoryTransport::new();
        let (mut a, mut b, item) = two_devices_with_daily_item(&server);
        a.set_occurrence_completed(item.id, day(3), true).unwrap();
        sync_all(&mut a, &mut b, &server);

        a.soft_delete_item(item.id).unwrap();
        sync_all(&mut a, &mut b, &server);

        let id = OccurrenceState::id_for(item.id, day(3));
        assert!(b.get_item(item.id).unwrap().unwrap().deleted);
        assert!(b.get_occurrence(id).unwrap().unwrap().deleted);
        assert!(b.completed_occurrences().unwrap().is_empty());
        assert!(b.list_conflicts().unwrap().is_empty());
    }

    #[test]
    fn retry_after_dropped_ack_is_idempotent() {
        let server = MemoryTransport::new();
        let mut a = Store::open_in_memory().unwrap();
        let item = a.create_item(&new_item("Once")).unwrap();

        server.drop_next_push_response();
        assert!(engine().sync_once(&mut a, &server).is_err());
        assert_eq!(
            a.pending_outbox_count().unwrap(),
            ItemField::ALL.len() as u64
        );
        let seq_after_first_push = server.last_seq();

        let report = engine().sync_once(&mut a, &server).unwrap();

        assert_eq!(a.pending_outbox_count().unwrap(), 0);
        assert_eq!(report.rejected, 0);
        assert_eq!(server.row_count(), ItemField::ALL.len());
        assert_eq!(
            server.last_seq(),
            seq_after_first_push,
            "nothing written twice"
        );
        assert_eq!(a.item_base_revs(item.id).unwrap(), item.revs);
    }

    #[test]
    fn pull_follows_pages_until_a_short_page() {
        let server = MemoryTransport::new();
        let mut a = Store::open_in_memory().unwrap();
        let item = a.create_item(&new_item("Paged")).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        let mut b = Store::open_in_memory().unwrap();
        let small = SyncEngine {
            page_size: 3,
            push_batch_size: 200,
        };
        let report = small.sync_once(&mut b, &server).unwrap();

        assert_eq!(report.pulled, ItemField::ALL.len());
        assert_eq!(
            server.pull_calls().into_iter().skip(1).collect::<Vec<_>>(),
            vec![(0, 3), (3, 3), (6, 3), (9, 3)]
        );
        assert_eq!(b.get_item(item.id).unwrap().unwrap().title, "Paged");
    }

    #[test]
    fn cursor_advances_past_unknown_rows() {
        /// Serves one batch holding only a row of an unknown type, then
        /// nothing more.
        struct OnlyUnknown;
        impl SyncTransport for OnlyUnknown {
            fn push(
                &self,
                _: &[crate::core::store::PushChange],
            ) -> SyncResult<crate::sync::PushOutcome> {
                unreachable!()
            }
            fn pull(&self, cursor: i64, _: usize) -> SyncResult<PulledBatch> {
                Ok(PulledBatch {
                    values: Vec::new(),
                    max_seq: (cursor < 9).then_some(9),
                    raw_count: usize::from(cursor < 9),
                })
            }
        }
        let mut store = Store::open_in_memory().unwrap();

        engine().sync_once(&mut store, &OnlyUnknown).unwrap();

        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("9"));
    }

    #[test]
    fn cursor_is_persisted_across_restarts() {
        let server = MemoryTransport::new();
        let mut a = Store::open_in_memory().unwrap();
        a.create_item(&new_item("Persisted")).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.db");
        {
            let mut b = Store::open(&path, None).unwrap();
            engine().sync_once(&mut b, &server).unwrap();
        }
        let mut b = Store::open(&path, None).unwrap();
        assert_eq!(
            b.server_cursor().unwrap(),
            Some(server.last_seq().to_string())
        );
        let calls_before = server.pull_calls().len();
        let report = engine().sync_once(&mut b, &server).unwrap();
        assert_eq!(report.pulled, 0);
        assert_eq!(server.pull_calls()[calls_before].0, server.last_seq());
    }

    // ----- checklists -----

    /// Two devices that both hold a synced shopping list with two entries
    /// ("milk" before "eggs"); "milk" is done.
    fn two_devices_with_list(
        server: &MemoryTransport,
    ) -> (Store, Store, Checklist, ChecklistEntry, ChecklistEntry) {
        let mut a = Store::open_in_memory().unwrap();
        let mut b = Store::open_in_memory().unwrap();
        let list = a
            .create_checklist(&Checklist::new(ChecklistKind::Shop, "Groceries", "a0").unwrap())
            .unwrap();
        let mut milk = ChecklistEntry::new(list.id, "milk", "a0").unwrap();
        milk.done = true;
        let milk = a.create_entry(&milk).unwrap();
        let eggs = a
            .create_entry(&ChecklistEntry::new(list.id, "eggs", "a1").unwrap())
            .unwrap();
        engine().sync_once(&mut a, server).unwrap();
        engine().sync_once(&mut b, server).unwrap();
        (a, b, list, milk, eggs)
    }

    /// Asserts both devices hold identical copies of the list and its
    /// entries, with no conflicts and nothing left to push.
    fn assert_converged(a: &Store, b: &Store, list: uuid::Uuid, entries: &[uuid::Uuid]) {
        for store in [a, b] {
            assert!(store.list_conflicts().unwrap().is_empty());
            assert_eq!(store.pending_outbox_count().unwrap(), 0);
        }
        assert_eq!(
            a.get_checklist(list).unwrap(),
            b.get_checklist(list).unwrap()
        );
        for &id in entries {
            assert_eq!(a.get_entry(id).unwrap(), b.get_entry(id).unwrap());
        }
    }

    /// A migration that adds a record type resets the pull cursor to 0
    /// (docs/sync.md). Pulling everything again must be a no-op for what the
    /// device already holds, including its pending edits.
    #[test]
    fn pull_after_cursor_reset_converges() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        untick(&mut a, milk.id);
        engine().sync_once(&mut a, &server).unwrap();
        let mut pending = b.get_entry(eggs.id).unwrap().unwrap();
        pending.text = "free-range eggs".into();
        b.update_entry(&pending).unwrap();

        b.set_server_cursor("0").unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        assert_eq!(report.conflicts, 0);
        assert!(report.pulled > 0, "everything was pulled again");
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id]);
        assert!(!b.get_entry(milk.id).unwrap().unwrap().done);
        assert_eq!(
            a.get_entry(eggs.id).unwrap().unwrap().text,
            "free-range eggs"
        );
    }

    #[test]
    fn checklist_syncs_to_second_device() {
        let server = MemoryTransport::new();
        let (a, b, list, milk, eggs) = two_devices_with_list(&server);

        let on_b = b.get_checklist(list.id).unwrap().unwrap();
        assert_eq!(on_b.name, "Groceries");
        let texts: Vec<String> = b
            .list_entries(list.id)
            .unwrap()
            .into_iter()
            .map(|e| e.text)
            .collect();
        assert_eq!(texts, vec!["milk", "eggs"]);
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id]);
    }

    fn untick(store: &mut Store, id: uuid::Uuid) {
        let mut entry = store.get_entry(id).unwrap().unwrap();
        entry.done = false;
        store.update_entry(&entry).unwrap();
    }

    fn assert_entry_live_and_undone(a: &Store, b: &Store, id: uuid::Uuid) {
        for store in [a, b] {
            let entry = store.get_entry(id).unwrap().unwrap();
            assert!(!entry.deleted, "the edit wins over the tombstone");
            assert!(!entry.done);
        }
    }

    #[test]
    fn clear_done_vs_untick_keeps_entry() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        a.soft_delete_entry(milk.id).unwrap();
        untick(&mut b, milk.id);

        engine().sync_once(&mut a, &server).unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        assert_eq!(report.conflicts, 0);
        assert_entry_live_and_undone(&a, &b, milk.id);
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id]);
    }

    #[test]
    fn clear_done_vs_untick_keeps_entry_when_untick_syncs_first() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        a.soft_delete_entry(milk.id).unwrap();
        untick(&mut b, milk.id);

        engine().sync_once(&mut b, &server).unwrap();
        let report = engine().sync_once(&mut a, &server).unwrap();
        engine().sync_once(&mut b, &server).unwrap();

        assert_eq!(report.conflicts, 0);
        assert_entry_live_and_undone(&a, &b, milk.id);
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id]);
    }

    fn assert_list_restored_with(a: &Store, b: &Store, list: uuid::Uuid, added: uuid::Uuid) {
        for store in [a, b] {
            assert!(!store.get_checklist(list).unwrap().unwrap().deleted);
            assert!(
                store
                    .list_entries(list)
                    .unwrap()
                    .iter()
                    .any(|e| e.id == added)
            );
        }
    }

    /// Syncs `first`, `second`, `first`, `second`; no round opens a conflict.
    fn sync_alternating(first: &mut Store, second: &mut Store, server: &MemoryTransport) {
        for _ in 0..2 {
            for store in [&mut *first, &mut *second] {
                let report = engine().sync_once(store, server).unwrap();
                assert_eq!(report.conflicts, 0);
            }
        }
    }

    #[test]
    fn needs_list_created_on_both_converges() {
        use crate::commands::seed::seed_needs_list;
        use crate::core::domain::NEEDS_LIST_ID;

        let server = MemoryTransport::new();
        let mut a = Store::open_in_memory().unwrap();
        let mut b = Store::open_in_memory().unwrap();
        assert!(seed_needs_list(&mut a).unwrap());
        assert!(seed_needs_list(&mut b).unwrap());

        sync_alternating(&mut a, &mut b, &server);

        for store in [&a, &b] {
            let lists = store.list_checklists().unwrap();
            assert_eq!(lists.len(), 1);
            assert_eq!(lists[0].id, NEEDS_LIST_ID);
            assert_eq!(lists[0].kind, ChecklistKind::Needs);
            assert!(store.list_conflicts().unwrap().is_empty());
            assert_eq!(store.pending_outbox_count().unwrap(), 0);
        }
        assert_eq!(
            a.get_checklist(NEEDS_LIST_ID).unwrap(),
            b.get_checklist(NEEDS_LIST_ID).unwrap()
        );
    }

    #[test]
    fn delete_list_vs_offline_add_restores_list() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        a.soft_delete_checklist(list.id).unwrap();
        let bread = b
            .create_entry(&ChecklistEntry::new(list.id, "bread", "a2").unwrap())
            .unwrap();

        sync_alternating(&mut a, &mut b, &server);

        assert_list_restored_with(&a, &b, list.id, bread.id);
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id, bread.id]);
    }

    #[test]
    fn delete_list_vs_offline_add_restores_list_when_add_syncs_first() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        a.soft_delete_checklist(list.id).unwrap();
        let bread = b
            .create_entry(&ChecklistEntry::new(list.id, "bread", "a2").unwrap())
            .unwrap();

        sync_alternating(&mut b, &mut a, &server);

        assert_list_restored_with(&a, &b, list.id, bread.id);
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id, bread.id]);
    }

    fn assert_list_deleted_on_both(a: &Store, b: &Store, list: uuid::Uuid) {
        for store in [a, b] {
            assert!(store.get_checklist(list).unwrap().unwrap().deleted);
        }
    }

    #[test]
    fn delete_list_vs_clear_done_keeps_list_deleted() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        a.soft_delete_checklist(list.id).unwrap();
        b.soft_delete_entry(milk.id).unwrap();

        sync_alternating(&mut a, &mut b, &server);

        assert_list_deleted_on_both(&a, &b, list.id);
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id]);
    }

    #[test]
    fn delete_list_vs_clear_done_keeps_list_deleted_when_clear_syncs_first() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        a.soft_delete_checklist(list.id).unwrap();
        b.soft_delete_entry(milk.id).unwrap();

        sync_alternating(&mut b, &mut a, &server);

        assert_list_deleted_on_both(&a, &b, list.id);
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id]);
    }

    #[test]
    fn fresh_device_does_not_restore_a_deleted_list() {
        let server = MemoryTransport::new();
        let mut a = Store::open_in_memory().unwrap();
        let list = a
            .create_checklist(&Checklist::new(ChecklistKind::Shop, "Groceries", "a0").unwrap())
            .unwrap();
        let entry = a
            .create_entry(&ChecklistEntry::new(list.id, "milk", "a0").unwrap())
            .unwrap();
        engine().sync_once(&mut a, &server).unwrap();
        a.soft_delete_checklist(list.id).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        let mut c = Store::open_in_memory().unwrap();
        engine().sync_once(&mut c, &server).unwrap();
        engine().sync_once(&mut a, &server).unwrap();

        for store in [&a, &c] {
            assert!(store.get_checklist(list.id).unwrap().unwrap().deleted);
        }
        assert_converged(&a, &c, list.id, &[entry.id]);
    }

    #[test]
    fn add_then_delete_on_same_device_keeps_list_deleted() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, milk, eggs) = two_devices_with_list(&server);
        let bread = a
            .create_entry(&ChecklistEntry::new(list.id, "bread", "a2").unwrap())
            .unwrap();
        a.soft_delete_checklist(list.id).unwrap();

        engine().sync_once(&mut a, &server).unwrap();
        engine().sync_once(&mut b, &server).unwrap();

        for store in [&a, &b] {
            assert!(store.get_checklist(list.id).unwrap().unwrap().deleted);
        }
        assert_converged(&a, &b, list.id, &[milk.id, eggs.id, bread.id]);
    }

    #[test]
    fn same_field_edit_raises_checklist_conflict() {
        let server = MemoryTransport::new();
        let (mut a, mut b, list, _, _) = two_devices_with_list(&server);
        for (store, name) in [(&mut a, "From A"), (&mut b, "From B")] {
            let mut renamed = store.get_checklist(list.id).unwrap().unwrap();
            renamed.name = name.into();
            store.update_checklist(&renamed).unwrap();
        }

        engine().sync_once(&mut a, &server).unwrap();
        let report = engine().sync_once(&mut b, &server).unwrap();

        assert_eq!(report.conflicts, 1);
        let conflicts = b.list_conflicts().unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].record_type, RecordType::Checklist);
        assert_eq!(
            conflicts[0].conflict,
            Conflict::ChecklistField(ChecklistFieldConflict {
                field: ChecklistField::Name,
                local_value: serde_json::json!("From B"),
                remote_value: serde_json::json!("From A"),
            })
        );
        assert_eq!(b.get_checklist(list.id).unwrap().unwrap().name, "From B");
    }

    #[test]
    fn stale_push_is_rejected_then_settled_by_pulling_again() {
        let server = MemoryTransport::new();
        let (mut a, _b, item) = two_synced_devices(&server);
        edit(&mut a, item.id, |i| i.title = "Mine".into());
        // Another device writes the same field between A's pull and push.
        server.write_before_next_push(RemoteFieldValue {
            record_type: RecordType::Item,
            record_id: item.id,
            field: "title".into(),
            value: serde_json::to_value(ItemFieldValue::Title("Theirs".into())).unwrap(),
            rev: crate::core::hlc::Hlc {
                wall_ms: 4_000_000_000_000,
                counter: 0,
                node: "other".into(),
            },
            server_seq: 0,
        });

        let report = engine().sync_once(&mut a, &server).unwrap();

        assert_eq!(report.rejected, 1);
        assert_eq!(report.conflicts, 1);
        assert_eq!(a.list_conflicts().unwrap().len(), 1);
        assert_eq!(a.get_item(item.id).unwrap().unwrap().title, "Mine");
        // Still pending but held: the next round does not push it again.
        assert_eq!(a.pending_outbox_count().unwrap(), 1);
        let pushes = server.push_calls();
        engine().sync_once(&mut a, &server).unwrap();
        assert_eq!(server.push_calls(), pushes);
    }
}
