//! The sync port: how the engine pushes changes and pulls server state.

use uuid::Uuid;

use super::SyncResult;
use crate::core::hlc::Hlc;
use crate::core::store::{PushChange, RecordType, RemoteFieldValue};

/// Identifies one pushed field change: `(record, field, rev)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChangeKey {
    pub record_type: RecordType,
    pub record_id: Uuid,
    pub field: String,
    pub rev: Hlc,
}

impl ChangeKey {
    pub fn of(change: &PushChange) -> Self {
        Self {
            record_type: change.record_type,
            record_id: change.record_id,
            field: change.field.clone(),
            rev: change.rev.clone(),
        }
    }
}

/// Server verdict for a pushed batch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushOutcome {
    /// Stored (or already stored: idempotent retry).
    pub accepted: Vec<ChangeKey>,
    /// Stale base revision: the client must pull before pushing again.
    pub rejected: Vec<ChangeKey>,
}

/// One pulled page. `values` holds only the rows this client understands;
/// `max_seq` is the highest `server_seq` among all rows returned, known or
/// not, so the cursor moves past record types added by newer clients.
/// `None` means the server had nothing after the cursor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PulledBatch {
    pub values: Vec<RemoteFieldValue>,
    pub max_seq: Option<i64>,
    /// How many rows the server returned, before unknown ones were dropped.
    /// A count below the requested limit means the server is caught up.
    pub raw_count: usize,
}

pub trait SyncTransport {
    /// Pushes field changes with per-field compare-and-set on `base_rev`.
    fn push(&self, changes: &[PushChange]) -> SyncResult<PushOutcome>;

    /// Returns up to `limit` rows with `server_seq > cursor`, ordered by
    /// `server_seq`. Rows of unknown record types are dropped from `values`
    /// but still count towards `max_seq`.
    fn pull(&self, cursor: i64, limit: usize) -> SyncResult<PulledBatch>;
}
