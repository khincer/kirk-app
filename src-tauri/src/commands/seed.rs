//! Default categories created on first run.

use uuid::Uuid;

use crate::core::domain::{Category, FieldRevs, TimeMode};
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
