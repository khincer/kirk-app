//! Per-field three-way merge used by sync.
//!
//! A field counts as changed on a side when that side's revision differs from
//! the base revision last acknowledged by the server. Nothing is ever silently
//! overwritten: concurrent edits of the same field keep the local value in the
//! merged item and report both values as a conflict.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::domain::{
    CategoryField, ChecklistEntryField, ChecklistField, FieldRevs, Item, ItemField, ItemFieldValue,
    OccurrenceField,
};
use super::hlc::Hlc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Local,
    Remote,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldConflict {
    pub field: ItemField,
    pub local_value: ItemFieldValue,
    pub remote_value: ItemFieldValue,
}

/// Same-field conflict on a category; values are the synced JSON encoding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CategoryFieldConflict {
    pub field: CategoryField,
    pub local_value: serde_json::Value,
    pub remote_value: serde_json::Value,
}

/// Same-field conflict on an occurrence state; values are the synced JSON
/// encoding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OccurrenceFieldConflict {
    pub field: OccurrenceField,
    pub local_value: serde_json::Value,
    pub remote_value: serde_json::Value,
}

/// Same-field conflict on a checklist; values are the synced JSON encoding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChecklistFieldConflict {
    pub field: ChecklistField,
    pub local_value: serde_json::Value,
    pub remote_value: serde_json::Value,
}

/// Same-field conflict on a checklist entry; values are the synced JSON
/// encoding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChecklistEntryFieldConflict {
    pub field: ChecklistEntryField,
    pub local_value: serde_json::Value,
    pub remote_value: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Conflict {
    /// The same field was changed on both sides to different values.
    Field(FieldConflict),
    /// One side deleted the record while the other edited it.
    DeleteVsEdit {
        deleted_side: Side,
        edited_fields: Vec<ItemField>,
    },
    /// [`Conflict::Field`] for a category.
    CategoryField(CategoryFieldConflict),
    /// [`Conflict::DeleteVsEdit`] for a category.
    CategoryDeleteVsEdit {
        deleted_side: Side,
        edited_fields: Vec<CategoryField>,
    },
    /// [`Conflict::Field`] for the done state of one occurrence.
    OccurrenceField(OccurrenceFieldConflict),
    /// [`Conflict::DeleteVsEdit`] for the done state of one occurrence (its
    /// item was deleted on one device while the occurrence was marked on the
    /// other).
    OccurrenceDeleteVsEdit {
        deleted_side: Side,
        edited_fields: Vec<OccurrenceField>,
    },
    /// [`Conflict::Field`] for a checklist. Checklists have no delete-vs-edit
    /// conflict: sync restores the tombstoned side instead.
    ChecklistField(ChecklistFieldConflict),
    /// [`Conflict::Field`] for a checklist entry (no delete-vs-edit conflict
    /// either: the edit wins).
    ChecklistEntryField(ChecklistEntryFieldConflict),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergeOutcome {
    pub item: Item,
    pub conflicts: Vec<Conflict>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MergeError {
    #[error("cannot merge different records: local {local}, remote {remote}")]
    IdMismatch { local: Uuid, remote: Uuid },
}

/// Merges `remote` into `local` given the `base` revisions last acknowledged
/// by the server for this record.
pub fn merge_item(
    local: &Item,
    remote: &Item,
    base: &FieldRevs<ItemField>,
) -> Result<MergeOutcome, MergeError> {
    if local.id != remote.id {
        return Err(MergeError::IdMismatch {
            local: local.id,
            remote: remote.id,
        });
    }
    let changed = |item: &Item, field: ItemField| item.revs.get(field) != base.get(field);

    let mut merged = local.clone();
    let mut conflicts = Vec::new();

    for field in ItemField::ALL {
        if !changed(remote, field) {
            continue; // Local value (changed or not) already in `merged`.
        }
        let remote_value = remote.field_value(field);
        let remote_rev = remote.revs.get(field).cloned();
        if !changed(local, field) {
            merged.set_field_value(remote_value);
            set_rev(&mut merged.revs, field, remote_rev);
            continue;
        }
        let local_value = local.field_value(field);
        if local_value == remote_value {
            let newest = local.revs.get(field).cloned().max(remote_rev);
            set_rev(&mut merged.revs, field, newest);
        } else {
            conflicts.push(Conflict::Field(FieldConflict {
                field,
                local_value,
                remote_value,
            }));
        }
    }

    let deleted_here = |item: &Item| item.deleted && changed(item, ItemField::Deleted);
    let edited_fields = |item: &Item| -> Vec<ItemField> {
        ItemField::ALL
            .into_iter()
            .filter(|&f| f != ItemField::Deleted && changed(item, f))
            .collect()
    };
    match (deleted_here(local), deleted_here(remote)) {
        (true, false) => {
            let edited = edited_fields(remote);
            if !edited.is_empty() {
                conflicts.push(Conflict::DeleteVsEdit {
                    deleted_side: Side::Local,
                    edited_fields: edited,
                });
            }
        }
        (false, true) => {
            let edited = edited_fields(local);
            if !edited.is_empty() {
                // Keep the record alive locally until the user resolves it.
                merged.deleted = local.deleted;
                set_rev(
                    &mut merged.revs,
                    ItemField::Deleted,
                    local.revs.get(ItemField::Deleted).cloned(),
                );
                conflicts.push(Conflict::DeleteVsEdit {
                    deleted_side: Side::Remote,
                    edited_fields: edited,
                });
            }
        }
        _ => {}
    }

    Ok(MergeOutcome {
        item: merged,
        conflicts,
    })
}

fn set_rev(revs: &mut FieldRevs<ItemField>, field: ItemField, rev: Option<Hlc>) {
    match rev {
        Some(rev) => revs.set(field, rev),
        None => revs.remove(field),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::{ItemKind, TimeMode};
    use crate::core::hlc::Hlc;
    use chrono::{TimeZone, Utc};

    fn rev(wall_ms: i64, node: &str) -> Hlc {
        Hlc {
            wall_ms,
            counter: 0,
            node: node.into(),
        }
    }

    /// A synced record: every field at the same base revision.
    fn base_item() -> Item {
        let mut item = Item::new(
            ItemKind::Reminder,
            "Pay rent",
            Utc.with_ymd_and_hms(2026, 2, 1, 9, 0, 0).unwrap(),
            chrono_tz::Europe::Madrid,
            TimeMode::Fixed,
        )
        .unwrap();
        for field in ItemField::ALL {
            item.revs.set(field, rev(1, "server"));
        }
        item
    }

    fn edit(item: &Item, value: ItemFieldValue, at: Hlc) -> Item {
        let mut next = item.clone();
        next.revs.set(value.field(), at);
        next.set_field_value(value);
        next
    }

    fn local_rev() -> Hlc {
        rev(10, "local")
    }

    fn remote_rev() -> Hlc {
        rev(20, "remote")
    }

    #[test]
    fn unchanged_on_both_sides_returns_local_without_conflicts() {
        let base = base_item();
        let out = merge_item(&base, &base, &base.revs).unwrap();
        assert_eq!(out.item, base);
        assert!(out.conflicts.is_empty());
    }

    #[test]
    fn rejects_records_with_different_ids() {
        let a = base_item();
        let b = base_item();
        assert_eq!(
            merge_item(&a, &b, &a.revs).unwrap_err(),
            MergeError::IdMismatch {
                local: a.id,
                remote: b.id
            }
        );
    }

    #[test]
    fn remote_only_change_is_taken_with_its_revision() {
        let base = base_item();
        let remote = edit(
            &base,
            ItemFieldValue::Title("Pay rent today".into()),
            remote_rev(),
        );
        let out = merge_item(&base, &remote, &base.revs).unwrap();
        assert_eq!(out.item.title, "Pay rent today");
        assert_eq!(out.item.revs.get(ItemField::Title), Some(&remote_rev()));
        assert!(out.conflicts.is_empty());
    }

    #[test]
    fn local_only_change_is_kept() {
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Completed(true), local_rev());
        let out = merge_item(&local, &base, &base.revs).unwrap();
        assert!(out.item.completed);
        assert_eq!(out.item.revs.get(ItemField::Completed), Some(&local_rev()));
        assert!(out.conflicts.is_empty());
    }

    #[test]
    fn edits_to_different_fields_merge_automatically() {
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Title("Rent".into()), local_rev());
        let remote = edit(
            &base,
            ItemFieldValue::Notes(Some("IBAN in email".into())),
            remote_rev(),
        );
        let out = merge_item(&local, &remote, &base.revs).unwrap();
        assert_eq!(out.item.title, "Rent");
        assert_eq!(out.item.notes.as_deref(), Some("IBAN in email"));
        assert_eq!(out.item.revs.get(ItemField::Title), Some(&local_rev()));
        assert_eq!(out.item.revs.get(ItemField::Notes), Some(&remote_rev()));
        assert!(out.conflicts.is_empty());
    }

    #[test]
    fn same_field_with_different_values_is_a_conflict_keeping_both() {
        let base = base_item();
        let local = edit(
            &base,
            ItemFieldValue::Title("Rent (local)".into()),
            local_rev(),
        );
        let remote = edit(
            &base,
            ItemFieldValue::Title("Rent (remote)".into()),
            remote_rev(),
        );
        let out = merge_item(&local, &remote, &base.revs).unwrap();
        assert_eq!(
            out.conflicts,
            vec![Conflict::Field(FieldConflict {
                field: ItemField::Title,
                local_value: ItemFieldValue::Title("Rent (local)".into()),
                remote_value: ItemFieldValue::Title("Rent (remote)".into()),
            })]
        );
        // Nothing overwritten: the local value and revision stay in place.
        assert_eq!(out.item.title, "Rent (local)");
        assert_eq!(out.item.revs.get(ItemField::Title), Some(&local_rev()));
    }

    #[test]
    fn same_field_with_identical_values_is_not_a_conflict() {
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Completed(true), local_rev());
        let remote = edit(&base, ItemFieldValue::Completed(true), remote_rev());
        let out = merge_item(&local, &remote, &base.revs).unwrap();
        assert!(out.conflicts.is_empty());
        assert!(out.item.completed);
        // Both sides converge on the greatest revision.
        assert_eq!(out.item.revs.get(ItemField::Completed), Some(&remote_rev()));
    }

    #[test]
    fn multiple_same_field_conflicts_are_all_reported() {
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Title("A".into()), local_rev());
        let local = edit(&local, ItemFieldValue::Notes(Some("a".into())), local_rev());
        let remote = edit(&base, ItemFieldValue::Title("B".into()), remote_rev());
        let remote = edit(
            &remote,
            ItemFieldValue::Notes(Some("b".into())),
            remote_rev(),
        );
        let out = merge_item(&local, &remote, &base.revs).unwrap();
        let fields: Vec<ItemField> = out
            .conflicts
            .iter()
            .map(|c| match c {
                Conflict::Field(f) => f.field,
                other => panic!("unexpected conflict {other:?}"),
            })
            .collect();
        assert_eq!(fields, vec![ItemField::Title, ItemField::Notes]);
    }

    #[test]
    fn local_delete_versus_remote_edit_is_a_conflict() {
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Deleted(true), local_rev());
        let remote = edit(&base, ItemFieldValue::Title("Rent v2".into()), remote_rev());
        let out = merge_item(&local, &remote, &base.revs).unwrap();
        assert_eq!(
            out.conflicts,
            vec![Conflict::DeleteVsEdit {
                deleted_side: Side::Local,
                edited_fields: vec![ItemField::Title],
            }]
        );
        // The remote edit is preserved, and the local delete is not lost.
        assert_eq!(out.item.title, "Rent v2");
        assert!(out.item.deleted);
    }

    #[test]
    fn remote_delete_versus_local_edit_is_a_conflict_without_losing_the_edit() {
        let base = base_item();
        let local = edit(
            &base,
            ItemFieldValue::Notes(Some("call landlord".into())),
            local_rev(),
        );
        let remote = edit(&base, ItemFieldValue::Deleted(true), remote_rev());
        let out = merge_item(&local, &remote, &base.revs).unwrap();
        assert_eq!(
            out.conflicts,
            vec![Conflict::DeleteVsEdit {
                deleted_side: Side::Remote,
                edited_fields: vec![ItemField::Notes],
            }]
        );
        // No silent loss: the record stays alive locally until resolved.
        assert!(!out.item.deleted);
        assert_eq!(
            out.item.revs.get(ItemField::Deleted),
            Some(&rev(1, "server"))
        );
        assert_eq!(out.item.notes.as_deref(), Some("call landlord"));
    }

    #[test]
    fn delete_without_concurrent_edit_applies_cleanly() {
        let base = base_item();
        let remote = edit(&base, ItemFieldValue::Deleted(true), remote_rev());
        let out = merge_item(&base, &remote, &base.revs).unwrap();
        assert!(out.conflicts.is_empty());
        assert!(out.item.deleted);
    }

    #[test]
    fn delete_on_both_sides_is_not_a_conflict() {
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Deleted(true), local_rev());
        let remote = edit(&base, ItemFieldValue::Deleted(true), remote_rev());
        let out = merge_item(&local, &remote, &base.revs).unwrap();
        assert!(out.conflicts.is_empty());
        assert!(out.item.deleted);
    }

    #[test]
    fn edits_on_the_deleting_side_do_not_count_as_delete_conflicts() {
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Title("x".into()), local_rev());
        let local = edit(&local, ItemFieldValue::Deleted(true), local_rev());
        let out = merge_item(&local, &base, &base.revs).unwrap();
        assert!(out.conflicts.is_empty());
        assert!(out.item.deleted);
    }

    #[test]
    fn missing_base_revision_counts_as_changed() {
        // A record never acknowledged by the server: every field is "new".
        let base = base_item();
        let local = edit(&base, ItemFieldValue::Title("L".into()), local_rev());
        let remote = edit(&base, ItemFieldValue::Title("R".into()), remote_rev());
        let out = merge_item(&local, &remote, &FieldRevs::new()).unwrap();
        // Only the title differs; other fields are identical so no conflict.
        assert_eq!(out.conflicts.len(), 1);
    }
}
