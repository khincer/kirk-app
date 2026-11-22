//! In-memory server implementing the same compare-and-set rules as
//! `public.push_changes`, for engine unit tests.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use serde_json::Value as Json;
use uuid::Uuid;

use super::transport::{ChangeKey, PulledBatch, PushOutcome, SyncTransport};
use super::{SyncError, SyncResult};
use crate::core::hlc::Hlc;
use crate::core::store::{PushChange, RecordType, RemoteFieldValue};

type Key = (RecordType, Uuid, String);

struct Row {
    value: Json,
    rev: Hlc,
    seq: i64,
}

#[derive(Default)]
struct State {
    rows: BTreeMap<Key, Row>,
    last_seq: i64,
    drop_next_push_response: bool,
    before_next_push: Vec<RemoteFieldValue>,
    pull_calls: Vec<(i64, usize)>,
    push_calls: usize,
}

#[derive(Default)]
pub struct MemoryTransport {
    state: Mutex<State>,
}

impl MemoryTransport {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// The next push is applied, but its response is lost.
    pub fn drop_next_push_response(&self) {
        self.state().drop_next_push_response = true;
    }

    /// Writes `value` (as another device would) right before the next push.
    pub fn write_before_next_push(&self, value: RemoteFieldValue) {
        self.state().before_next_push.push(value);
    }

    pub fn pull_calls(&self) -> Vec<(i64, usize)> {
        self.state().pull_calls.clone()
    }

    pub fn push_calls(&self) -> usize {
        self.state().push_calls
    }

    pub fn row_count(&self) -> usize {
        self.state().rows.len()
    }

    pub fn last_seq(&self) -> i64 {
        self.state().last_seq
    }
}

impl State {
    fn write(&mut self, key: Key, value: Json, rev: Hlc) {
        self.last_seq += 1;
        let seq = self.last_seq;
        self.rows.insert(key, Row { value, rev, seq });
    }

    fn compare_and_set(&mut self, change: &PushChange) -> bool {
        let key = (change.record_type, change.record_id, change.field.clone());
        match self.rows.get(&key) {
            None if change.base_rev.is_none() => {}
            None => return false,
            Some(row) if row.rev == change.rev => return true,
            Some(row) if Some(&row.rev) == change.base_rev.as_ref() => {}
            Some(_) => return false,
        }
        self.write(key, change.value.clone(), change.rev.clone());
        true
    }
}

impl SyncTransport for MemoryTransport {
    fn push(&self, changes: &[PushChange]) -> SyncResult<PushOutcome> {
        let mut state = self.state();
        state.push_calls += 1;
        for v in std::mem::take(&mut state.before_next_push) {
            state.write((v.record_type, v.record_id, v.field), v.value, v.rev);
        }
        let mut outcome = PushOutcome::default();
        for change in changes {
            if state.compare_and_set(change) {
                outcome.accepted.push(ChangeKey::of(change));
            } else {
                outcome.rejected.push(ChangeKey::of(change));
            }
        }
        if std::mem::take(&mut state.drop_next_push_response) {
            return Err(SyncError::Network("connection reset".into()));
        }
        Ok(outcome)
    }

    fn pull(&self, cursor: i64, limit: usize) -> SyncResult<PulledBatch> {
        let mut state = self.state();
        state.pull_calls.push((cursor, limit));
        let mut rows: Vec<RemoteFieldValue> = state
            .rows
            .iter()
            .filter(|(_, row)| row.seq > cursor)
            .map(|((record_type, record_id, field), row)| RemoteFieldValue {
                record_type: *record_type,
                record_id: *record_id,
                field: field.clone(),
                value: row.value.clone(),
                rev: row.rev.clone(),
                server_seq: row.seq,
            })
            .collect();
        rows.sort_by_key(|r| r.server_seq);
        rows.truncate(limit);
        Ok(PulledBatch {
            max_seq: rows.last().map(|r| r.server_seq),
            raw_count: rows.len(),
            values: rows,
        })
    }
}
