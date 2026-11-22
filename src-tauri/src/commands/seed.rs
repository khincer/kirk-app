//! Default categories created on first run.

use uuid::Uuid;

use crate::core::domain::{
    Category, Checklist, ChecklistKind, FieldRevs, NEEDS_LIST_ID, NEEDS_LIST_NAME, TimeMode,
};
use crate::core::store::{Store, StoreResult};

/// Fixed ids, so two devices seeding offline create the same records and
/// converge on sync instead of duplicating them.
pub const DEFAULT_CATEGORIES: [(&str, &str, TimeMode); 5] = [
    (
        "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e01",
        "Payments",
        TimeMode::Floating,
    ),
    (
        "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e02",
        "Birthdays",
        TimeMode::Floating,
    ),
    (
        "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e03",
        "Medical",
        TimeMode::Fixed,
    ),
    (
        "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e04",
        "Job applications",
        TimeMode::Fixed,
    ),
    (
        "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e05",
        "Email follow-ups",
        TimeMode::Floating,
    ),
];

/// Creates the default categories when the store has no live categories.
/// A default that exists (even as a tombstone) is never recreated, so the
/// call is idempotent and never resurrects a category the user deleted.
/// Returns how many categories were created.
pub fn seed_default_categories(store: &mut Store) -> StoreResult<usize> {
    if !store.list_categories()?.is_empty() {
        return Ok(0);
    }
    let mut created = 0;
    for (id, name, mode) in DEFAULT_CATEGORIES {
        let id = Uuid::parse_str(id).expect("default category ids are valid UUIDs");
        if store.get_category(id)?.is_some() {
            continue;
        }
        store.create_category(&Category {
            id,
            name: name.to_owned(),
            default_time_mode: mode,
            deleted: false,
            revs: FieldRevs::new(),
        })?;
        created += 1;
    }
    Ok(created)
}

/// Creates the single "Needs" list when this store has never seen it. Like
/// the default categories it has a fixed id, so devices seeding offline
/// converge; a tombstone is left alone (`get_needs_list` restores it).
/// Returns whether the list was created.
pub fn seed_needs_list(store: &mut Store) -> StoreResult<bool> {
    if store.get_checklist(NEEDS_LIST_ID)?.is_some() {
        return Ok(false);
    }
    store.create_checklist(&Checklist {
        id: NEEDS_LIST_ID,
        kind: ChecklistKind::Needs,
        name: NEEDS_LIST_NAME.to_owned(),
        position: "U".to_owned(),
        deleted: false,
        revs: FieldRevs::new(),
    })?;
    Ok(true)
}

/// Everything created after an account's first sync. Returns how many
/// records were created.
pub fn seed_defaults(store: &mut Store) -> StoreResult<usize> {
    let categories = seed_default_categories(store)?;
    let needs = usize::from(seed_needs_list(store)?);
    Ok(categories + needs)
}
