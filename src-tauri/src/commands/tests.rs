//! Command-layer tests: inner functions over an in-memory store, no Tauri
//! runtime involved.

use chrono::{DateTime, TimeZone, Utc};
use serde_json::json;

use super::dto::*;
use super::error::ErrorCode;
use super::seed::{DEFAULT_CATEGORIES, seed_default_categories};
use super::service;
use crate::core::domain::{ItemField, ItemFieldValue, OccurrenceField, OccurrenceState};
use crate::core::hlc::Hlc;
use crate::core::store::{RecordType, RemoteFieldValue, Store};

const MADRID: &str = "Europe/Madrid";

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

/// Tuesday 2026-11-17 10:00 in Madrid (UTC+1).
fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 17, 9, 0, 0).unwrap()
}

fn input(title: &str, date: &str, time: &str) -> ItemInput {
    ItemInput {
        kind: ItemKindDto::Reminder,
        title: title.into(),
        notes: None,
        category_id: None,
        local_date: date.into(),
        local_time: time.into(),
        time_zone: MADRID.into(),
        time_mode: TimeModeDto::Floating,
        recurrence: None,
    }
}

fn create(store: &mut Store, input: &ItemInput) -> ItemDto {
    service::create_item(store, input, MADRID, now()).unwrap()
}

fn list(store: &Store, filter: ItemFilter) -> Vec<String> {
    let query = ListQuery {
        filter,
        category_id: None,
        current_tz: MADRID.into(),
    };
    service::list_items(store, &query, now())
        .unwrap()
        .into_iter()
        .map(|i| i.title)
        .collect()
}

#[test]
fn create_item_converts_wall_clock_to_utc_and_round_trips() {
    let mut store = store();
    let mut draft = input("  Dentist  ", "2026-11-20", "09:30");
    draft.time_mode = TimeModeDto::Fixed;
    draft.notes = Some("  bring card ".into());
    let item = create(&mut store, &draft);

    assert_eq!(item.title, "Dentist");
    assert_eq!(item.notes.as_deref(), Some("bring card"));
    assert_eq!(item.starts_at, "2026-11-20T08:30:00Z");
    assert_eq!(item.local_date, "2026-11-20");
    assert_eq!(item.local_time, "09:30");
    assert_eq!(item.time_zone, MADRID);
    assert_eq!(item.time_mode, TimeModeDto::Fixed);
    assert_eq!(item.due_at.as_deref(), Some("2026-11-20T08:30:00Z"));

    let loaded = service::get_item(&store, &item.id, MADRID, now()).unwrap();
    assert_eq!(loaded, item);
}

#[test]
fn create_item_rejects_blank_title_with_validation_code() {
    let mut store = store();
    let err = service::create_item(
        &mut store,
        &input("   ", "2026-11-20", "09:00"),
        MADRID,
        now(),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::Validation);
}

#[test]
fn create_item_rejects_unparseable_input() {
    let mut store = store();
    let mut bad_zone = input("a", "2026-11-20", "09:00");
    bad_zone.time_zone = "Mars/Olympus".into();
    let bad_date = input("a", "2026-02-30", "09:00");
    let bad_time = input("a", "2026-11-20", "25:00");
    for draft in [bad_zone, bad_date, bad_time] {
        let err = service::create_item(&mut store, &draft, MADRID, now()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{draft:?}");
    }
}

#[test]
fn create_item_rejects_unknown_category() {
    let mut store = store();
    let mut draft = input("a", "2026-11-20", "09:00");
    draft.category_id = Some(uuid::Uuid::new_v4().to_string());
    let err = service::create_item(&mut store, &draft, MADRID, now()).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
}

#[test]
fn recurrence_round_trips_including_inclusive_until_date() {
    let mut store = store();
    let mut draft = input("Rent", "2026-01-31", "08:00");
    draft.recurrence = Some(RecurrenceDto {
        frequency: FrequencyDto::Monthly { day: 31 },
        until: Some("2027-03-31".into()),
    });
    let item = create(&mut store, &draft);
    assert_eq!(item.recurrence, draft.recurrence);
    // Next occurrence after Nov 17 is Nov 30 (month-end clamp), 08:00 Madrid.
    assert_eq!(item.due_at.as_deref(), Some("2026-11-30T07:00:00Z"));
}

#[test]
fn invalid_recurrence_is_a_validation_error() {
    let mut store = store();
    let mut draft = input("a", "2026-11-20", "09:00");
    draft.recurrence = Some(RecurrenceDto {
        frequency: FrequencyDto::Weekly { weekdays: vec![] },
        until: None,
    });
    let err = service::create_item(&mut store, &draft, MADRID, now()).unwrap_err();
    assert_eq!(err.code, ErrorCode::Validation);
}

#[test]
fn recurrence_dto_uses_a_flat_tagged_json_shape() {
    let dto = RecurrenceDto {
        frequency: FrequencyDto::Weekly {
            weekdays: vec![WeekdayDto::Mon, WeekdayDto::Fri],
        },
        until: None,
    };
    let value = serde_json::to_value(&dto).unwrap();
    assert_eq!(
        value,
        json!({"frequency": "weekly", "weekdays": ["mon", "fri"], "until": null})
    );
    let parsed: RecurrenceDto =
        serde_json::from_value(json!({"frequency": "yearly", "month": 2, "day": 29})).unwrap();
    assert_eq!(parsed.frequency, FrequencyDto::Yearly { month: 2, day: 29 });
    assert_eq!(parsed.until, None);
}

#[test]
fn list_filters_split_items_by_due_time() {
    let mut store = store();
    create(&mut store, &input("Yesterday", "2026-11-16", "09:00"));
    create(&mut store, &input("Earlier today", "2026-11-17", "08:00"));
    create(&mut store, &input("Later today", "2026-11-17", "18:00"));
    create(&mut store, &input("Tomorrow", "2026-11-18", "09:00"));
    create(&mut store, &input("In a week", "2026-11-24", "09:00"));
    create(&mut store, &input("Next month", "2026-12-20", "09:00"));
    let done = create(&mut store, &input("Done", "2026-11-17", "20:00"));
    service::set_completed(&mut store, &done.id, true, MADRID, now()).unwrap();

    assert_eq!(
        list(&store, ItemFilter::Overdue),
        ["Yesterday", "Earlier today"]
    );
    assert_eq!(list(&store, ItemFilter::Today), ["Later today"]);
    assert_eq!(
        list(&store, ItemFilter::Upcoming),
        ["Tomorrow", "In a week"]
    );
    assert_eq!(list(&store, ItemFilter::Completed), ["Done"]);
    assert_eq!(list(&store, ItemFilter::All).len(), 7);
}

#[test]
fn recurring_items_are_due_at_their_next_occurrence() {
    let mut store = store();
    let mut daily = input("Pills", "2026-01-01", "21:00");
    daily.recurrence = Some(RecurrenceDto {
        frequency: FrequencyDto::Daily,
        until: None,
    });
    create(&mut store, &daily);
    assert_eq!(list(&store, ItemFilter::Today), ["Pills"]);
    assert!(list(&store, ItemFilter::Overdue).is_empty());
}

#[test]
fn list_can_filter_by_category() {
    let mut store = store();
    let cat = service::create_category(
        &mut store,
        &CategoryInput {
            name: "Medical".into(),
            default_time_mode: TimeModeDto::Fixed,
        },
    )
    .unwrap();
    let mut a = input("A", "2026-11-18", "09:00");
    a.category_id = Some(cat.id.clone());
    create(&mut store, &a);
    create(&mut store, &input("B", "2026-11-18", "09:00"));

    let query = ListQuery {
        filter: ItemFilter::All,
        category_id: Some(cat.id),
        current_tz: MADRID.into(),
    };
    let titles: Vec<_> = service::list_items(&store, &query, now())
        .unwrap()
        .into_iter()
        .map(|i| i.title)
        .collect();
    assert_eq!(titles, ["A"]);
}

#[test]
fn update_item_changes_fields_and_keeps_completion() {
    let mut store = store();
    let item = create(&mut store, &input("Old", "2026-11-18", "09:00"));
    service::set_completed(&mut store, &item.id, true, MADRID, now()).unwrap();
    let updated = service::update_item(
        &mut store,
        &item.id,
        &input("New", "2026-11-19", "10:15"),
        MADRID,
        now(),
    )
    .unwrap();
    assert_eq!(updated.title, "New");
    assert_eq!(updated.local_time, "10:15");
    assert!(updated.completed);
}

#[test]
fn delete_item_tombstones_and_hides_it() {
    let mut store = store();
    let item = create(&mut store, &input("Gone", "2026-11-18", "09:00"));
    service::delete_item(&mut store, &item.id).unwrap();
    assert!(list(&store, ItemFilter::All).is_empty());
    let err = service::get_item(&store, &item.id, MADRID, now()).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    // The tombstone is still stored so it can sync.
    let id = uuid::Uuid::parse_str(&item.id).unwrap();
    assert!(store.get_item(id).unwrap().unwrap().deleted);
}

#[test]
fn missing_and_malformed_ids_map_to_error_codes() {
    let mut store = store();
    let missing = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        service::delete_item(&mut store, &missing).unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(
        service::delete_item(&mut store, "nope").unwrap_err().code,
        ErrorCode::InvalidInput
    );
}

#[test]
fn category_crud() {
    let mut store = store();
    let cat = service::create_category(
        &mut store,
        &CategoryInput {
            name: " Gym ".into(),
            default_time_mode: TimeModeDto::Floating,
        },
    )
    .unwrap();
    assert_eq!(cat.name, "Gym");

    let renamed = service::update_category(
        &mut store,
        &cat.id,
        &CategoryInput {
            name: "Sport".into(),
            default_time_mode: TimeModeDto::Fixed,
        },
    )
    .unwrap();
    assert_eq!(renamed.name, "Sport");
    assert_eq!(renamed.default_time_mode, TimeModeDto::Fixed);
    assert_eq!(service::list_categories(&store).unwrap(), vec![renamed]);

    let err = service::create_category(
        &mut store,
        &CategoryInput {
            name: "  ".into(),
            default_time_mode: TimeModeDto::Fixed,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::Validation);

    service::delete_category(&mut store, &cat.id).unwrap();
    assert!(service::list_categories(&store).unwrap().is_empty());
}

#[test]
fn seeding_creates_defaults_once() {
    let mut store = store();
    assert_eq!(seed_default_categories(&mut store).unwrap(), 5);
    assert_eq!(seed_default_categories(&mut store).unwrap(), 0);

    let cats = service::list_categories(&store).unwrap();
    let names: Vec<_> = cats.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Birthdays",
            "Email follow-ups",
            "Job applications",
            "Medical",
            "Payments"
        ]
    );
    let mode = |name: &str| {
        cats.iter()
            .find(|c| c.name == name)
            .unwrap()
            .default_time_mode
    };
    assert_eq!(mode("Medical"), TimeModeDto::Fixed);
    assert_eq!(mode("Birthdays"), TimeModeDto::Floating);
}

#[test]
fn seeding_never_resurrects_deleted_defaults_or_runs_over_user_categories() {
    let mut store = store();
    seed_default_categories(&mut store).unwrap();
    let id = DEFAULT_CATEGORIES[0].0;
    service::delete_category(&mut store, id).unwrap();
    assert_eq!(seed_default_categories(&mut store).unwrap(), 0);
    assert_eq!(service::list_categories(&store).unwrap().len(), 4);

    let mut other = Store::open_in_memory().unwrap();
    service::create_category(
        &mut other,
        &CategoryInput {
            name: "Mine".into(),
            default_time_mode: TimeModeDto::Fixed,
        },
    )
    .unwrap();
    assert_eq!(seed_default_categories(&mut other).unwrap(), 0);
}

#[test]
fn next_occurrences_previews_a_draft_without_saving_it() {
    let store = store();
    let mut draft = input("", "2028-02-29", "12:00");
    draft.recurrence = Some(RecurrenceDto {
        frequency: FrequencyDto::Yearly { month: 2, day: 29 },
        until: None,
    });
    let query = OccurrencesQuery {
        item_id: None,
        draft: Some(draft),
        count: 3,
        current_tz: MADRID.into(),
    };
    let next = service::next_occurrences(&store, &query, now()).unwrap();
    assert_eq!(
        next,
        [
            "2028-02-29T11:00:00Z",
            "2029-02-28T11:00:00Z",
            "2030-02-28T11:00:00Z"
        ]
    );
    assert!(list(&store, ItemFilter::All).is_empty());
}

#[test]
fn next_occurrences_for_a_stored_item_respects_until() {
    let mut store = store();
    let mut draft = input("Standup", "2026-11-18", "09:00");
    draft.recurrence = Some(RecurrenceDto {
        frequency: FrequencyDto::Daily,
        until: Some("2026-11-19".into()),
    });
    let item = create(&mut store, &draft);
    let query = OccurrencesQuery {
        item_id: Some(item.id),
        draft: None,
        count: 5,
        current_tz: MADRID.into(),
    };
    let next = service::next_occurrences(&store, &query, now()).unwrap();
    assert_eq!(next, ["2026-11-18T08:00:00Z", "2026-11-19T08:00:00Z"]);
}

#[test]
fn floating_occurrences_follow_the_current_zone() {
    let store = store();
    let draft = input("Pills", "2026-11-20", "08:00");
    let query = OccurrencesQuery {
        item_id: None,
        draft: Some(draft),
        count: 1,
        current_tz: "America/New_York".into(),
    };
    // 08:00 wall clock in New York (UTC-5).
    assert_eq!(
        service::next_occurrences(&store, &query, now()).unwrap(),
        ["2026-11-20T13:00:00Z"]
    );
}

// ----- per-occurrence completion -----

fn daily(title: &str, date: &str, time: &str) -> ItemInput {
    let mut draft = input(title, date, time);
    draft.recurrence = Some(RecurrenceDto {
        frequency: FrequencyDto::Daily,
        until: None,
    });
    draft
}

/// `(at, completed)` of every occurrence from Nov 17 to Nov 19 (Madrid days).
fn three_days(store: &Store) -> Vec<(String, bool)> {
    let query = OccurrenceRangeQuery {
        from: "2026-11-16T23:00:00Z".into(),
        to: "2026-11-19T23:00:00Z".into(),
        current_tz: MADRID.into(),
    };
    service::occurrences_in_range(store, &query, now())
        .unwrap()
        .into_iter()
        .map(|o| (o.at, o.completed))
        .collect()
}

fn set_occurrence(store: &mut Store, id: &str, at: &str, completed: bool) -> ItemDto {
    service::set_occurrence_completed(store, id, at, completed, MADRID, now()).unwrap()
}

#[test]
fn done_on_a_recurring_occurrence_marks_only_that_one() {
    let mut store = store();
    let pills = create(&mut store, &daily("Pills", "2026-11-01", "21:00"));
    assert_eq!(pills.due_at.as_deref(), Some("2026-11-17T20:00:00Z"));

    let updated = set_occurrence(&mut store, &pills.id, "2026-11-17T20:00:00Z", true);

    // The series goes on; it is next due at the following occurrence.
    assert!(!updated.completed);
    assert_eq!(updated.due_at.as_deref(), Some("2026-11-18T20:00:00Z"));
    assert_eq!(
        three_days(&store),
        [
            ("2026-11-17T20:00:00Z".to_owned(), true),
            ("2026-11-18T20:00:00Z".to_owned(), false),
            ("2026-11-19T20:00:00Z".to_owned(), false),
        ]
    );
    assert!(list(&store, ItemFilter::Today).is_empty());
    assert_eq!(list(&store, ItemFilter::Upcoming), ["Pills"]);
    assert!(list(&store, ItemFilter::Completed).is_empty());
}

#[test]
fn undoing_reopens_the_occurrence() {
    let mut store = store();
    let pills = create(&mut store, &daily("Pills", "2026-11-01", "21:00"));
    set_occurrence(&mut store, &pills.id, "2026-11-17T20:00:00Z", true);
    let reopened = set_occurrence(&mut store, &pills.id, "2026-11-17T20:00:00Z", false);
    assert_eq!(reopened.due_at.as_deref(), Some("2026-11-17T20:00:00Z"));
    assert!(three_days(&store).iter().all(|(_, done)| !done));
    assert_eq!(list(&store, ItemFilter::Today), ["Pills"]);
}

#[test]
fn completing_a_later_occurrence_keeps_the_next_one_due() {
    let mut store = store();
    let pills = create(&mut store, &daily("Pills", "2026-11-01", "21:00"));
    let updated = set_occurrence(&mut store, &pills.id, "2026-11-18T20:00:00Z", true);
    assert_eq!(updated.due_at.as_deref(), Some("2026-11-17T20:00:00Z"));
    let list = service::list_items(
        &store,
        &ListQuery {
            filter: ItemFilter::All,
            category_id: None,
            current_tz: MADRID.into(),
        },
        now(),
    )
    .unwrap();
    assert_eq!(list[0].due_at.as_deref(), Some("2026-11-17T20:00:00Z"));
}

#[test]
fn one_off_items_report_their_own_completion_in_ranges() {
    let mut store = store();
    let call = create(&mut store, &input("Call", "2026-11-18", "09:00"));
    service::set_completed(&mut store, &call.id, true, MADRID, now()).unwrap();
    assert_eq!(
        three_days(&store),
        [("2026-11-18T08:00:00Z".to_owned(), true)]
    );
}

#[test]
fn occurrence_completion_needs_a_live_recurring_item_and_a_real_occurrence() {
    let mut store = store();
    let call = create(&mut store, &input("Call", "2026-11-18", "09:00"));
    let pills = create(&mut store, &daily("Pills", "2026-11-01", "21:00"));
    let attempt = |store: &mut Store, id: &str, at: &str| {
        service::set_occurrence_completed(store, id, at, true, MADRID, now())
            .unwrap_err()
            .code
    };
    assert_eq!(
        attempt(&mut store, &call.id, "2026-11-18T08:00:00Z"),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        attempt(&mut store, &pills.id, "2026-11-17T20:30:00Z"),
        ErrorCode::InvalidInput,
        "not an occurrence instant"
    );
    assert_eq!(
        attempt(&mut store, &pills.id, "yesterday"),
        ErrorCode::InvalidInput
    );
    service::delete_item(&mut store, &pills.id).unwrap();
    assert_eq!(
        attempt(&mut store, &pills.id, "2026-11-17T20:00:00Z"),
        ErrorCode::NotFound
    );
}

#[test]
fn deleting_a_recurring_item_tombstones_its_occurrences() {
    let mut store = store();
    let pills = create(&mut store, &daily("Pills", "2026-11-01", "21:00"));
    set_occurrence(&mut store, &pills.id, "2026-11-17T20:00:00Z", true);
    service::delete_item(&mut store, &pills.id).unwrap();
    assert!(store.completed_occurrences().unwrap().is_empty());
    assert!(three_days(&store).is_empty());
}

#[test]
fn occurrence_conflicts_name_the_item_and_the_day() {
    let mut store = store();
    let pills = create(&mut store, &daily("Pills", "2026-11-01", "21:00"));
    set_occurrence(&mut store, &pills.id, "2026-11-17T20:00:00Z", true);
    let ids: Vec<i64> = store
        .outbox_batch(100)
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    store.ack_outbox(&ids).unwrap();
    // Undone here, marked done again on the other device.
    set_occurrence(&mut store, &pills.id, "2026-11-17T20:00:00Z", false);
    let item_id = uuid::Uuid::parse_str(&pills.id).unwrap();
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 17).unwrap();
    store
        .apply_remote(&[RemoteFieldValue {
            record_type: RecordType::Occurrence,
            record_id: OccurrenceState::id_for(item_id, date),
            field: OccurrenceField::Completed.as_str().into(),
            value: json!(true),
            rev: remote_rev(1),
            server_seq: 1,
        }])
        .unwrap();

    let conflicts = service::list_conflicts(&store).unwrap();
    assert_eq!(conflicts.len(), 1);
    let c = &conflicts[0];
    assert_eq!(c.record_type, RecordTypeDto::Occurrence);
    assert_eq!(
        c.record_id,
        OccurrenceState::id_for(item_id, date).to_string()
    );
    assert_eq!(c.record_title, "Pills, Tue 17 Nov 2026");
    assert_eq!(c.field_label, "Completion");
    assert_eq!(c.local_value, "Not done");
    assert_eq!(c.remote_value, "Done");
    assert_eq!(c.kind, ConflictKindDto::Field);
    assert!(c.resolvable);
    assert_eq!(
        serde_json::to_value(c).unwrap()["recordType"],
        json!("occurrence")
    );

    service::resolve_conflict(&mut store, c.id, ConflictKeep::Remote).unwrap();
    assert!(three_days(&store)[0].1, "the other device's Done is kept");
}

fn remote_rev(n: i64) -> Hlc {
    Hlc {
        wall_ms: 4_000_000_000_000 + n,
        counter: 0,
        node: "remote".into(),
    }
}

/// A store with one synced item whose title was then edited on both devices.
fn store_with_title_conflict() -> (Store, ItemDto) {
    let mut store = store();
    let item = create(&mut store, &input("Base", "2026-11-18", "09:00"));
    let ids: Vec<i64> = store
        .outbox_batch(100)
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    store.ack_outbox(&ids).unwrap();
    service::update_item(
        &mut store,
        &item.id,
        &input("Local title", "2026-11-18", "09:00"),
        MADRID,
        now(),
    )
    .unwrap();
    store
        .apply_remote(&[RemoteFieldValue {
            record_type: RecordType::Item,
            record_id: uuid::Uuid::parse_str(&item.id).unwrap(),
            field: ItemField::Title.as_str().into(),
            value: serde_json::to_value(ItemFieldValue::Title("Remote title".into())).unwrap(),
            rev: remote_rev(1),
            server_seq: 1,
        }])
        .unwrap();
    (store, item)
}

#[test]
fn list_conflicts_shows_both_values_for_display() {
    let (store, item) = store_with_title_conflict();
    let conflicts = service::list_conflicts(&store).unwrap();
    assert_eq!(conflicts.len(), 1);
    let c = &conflicts[0];
    assert_eq!(c.record_type, RecordTypeDto::Item);
    assert_eq!(c.record_id, item.id);
    assert_eq!(c.record_title, "Local title");
    assert_eq!(c.field_label, "Title");
    assert_eq!(c.local_value, "Local title");
    assert_eq!(c.remote_value, "Remote title");
    assert!(c.resolvable);
    assert_eq!(c.kind, ConflictKindDto::Field);
    assert_eq!(c.deleted_on, None);
}

/// A store with one synced item edited here and deleted on the other device.
fn store_with_delete_vs_edit_conflict() -> (Store, ItemDto) {
    let mut store = store();
    let item = create(&mut store, &input("Base", "2026-11-18", "09:00"));
    let ids: Vec<i64> = store
        .outbox_batch(100)
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    store.ack_outbox(&ids).unwrap();
    service::update_item(
        &mut store,
        &item.id,
        &input("Edited here", "2026-11-18", "09:00"),
        MADRID,
        now(),
    )
    .unwrap();
    store
        .apply_remote(&[RemoteFieldValue {
            record_type: RecordType::Item,
            record_id: uuid::Uuid::parse_str(&item.id).unwrap(),
            field: ItemField::Deleted.as_str().into(),
            value: serde_json::to_value(ItemFieldValue::Deleted(true)).unwrap(),
            rev: remote_rev(1),
            server_seq: 1,
        }])
        .unwrap();
    (store, item)
}

#[test]
fn delete_vs_edit_conflicts_say_which_device_deleted() {
    let (store, _) = store_with_delete_vs_edit_conflict();
    let conflicts = service::list_conflicts(&store).unwrap();
    assert_eq!(conflicts.len(), 1);
    let c = &conflicts[0];
    assert_eq!(c.kind, ConflictKindDto::DeleteVsEdit);
    assert_eq!(c.deleted_on, Some(ConflictSideDto::Remote));
    assert_eq!(c.remote_value, "Deleted");
    assert!(c.resolvable);
}

#[test]
fn resolving_delete_vs_edit_with_the_deleting_side_deletes_the_item() {
    let (mut store, item) = store_with_delete_vs_edit_conflict();
    let id = service::list_conflicts(&store).unwrap()[0].id;
    service::resolve_conflict(&mut store, id, ConflictKeep::Remote).unwrap();
    assert!(service::list_conflicts(&store).unwrap().is_empty());
    let err = service::get_item(&store, &item.id, MADRID, now()).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[test]
fn resolving_delete_vs_edit_with_the_editing_side_keeps_the_item() {
    let (mut store, item) = store_with_delete_vs_edit_conflict();
    let id = service::list_conflicts(&store).unwrap()[0].id;
    service::resolve_conflict(&mut store, id, ConflictKeep::Local).unwrap();
    assert!(service::list_conflicts(&store).unwrap().is_empty());
    let loaded = service::get_item(&store, &item.id, MADRID, now()).unwrap();
    assert_eq!(loaded.title, "Edited here");
}

#[test]
fn conflict_dto_serializes_kind_and_deleted_side_in_camel_case() {
    let (store, _) = store_with_delete_vs_edit_conflict();
    let c = &service::list_conflicts(&store).unwrap()[0];
    let value = serde_json::to_value(c).unwrap();
    assert_eq!(value["kind"], json!("deleteVsEdit"));
    assert_eq!(value["deletedOn"], json!("remote"));
}

#[test]
fn resolve_conflict_keeping_remote_applies_it_and_closes_the_conflict() {
    let (mut store, item) = store_with_title_conflict();
    let id = service::list_conflicts(&store).unwrap()[0].id;
    service::resolve_conflict(&mut store, id, ConflictKeep::Remote).unwrap();
    assert!(service::list_conflicts(&store).unwrap().is_empty());
    let loaded = service::get_item(&store, &item.id, MADRID, now()).unwrap();
    assert_eq!(loaded.title, "Remote title");
}

#[test]
fn resolve_conflict_keeping_local_keeps_it() {
    let (mut store, item) = store_with_title_conflict();
    let id = service::list_conflicts(&store).unwrap()[0].id;
    service::resolve_conflict(&mut store, id, ConflictKeep::Local).unwrap();
    assert!(service::list_conflicts(&store).unwrap().is_empty());
    let loaded = service::get_item(&store, &item.id, MADRID, now()).unwrap();
    assert_eq!(loaded.title, "Local title");
}

#[test]
fn resolving_unknown_conflict_is_not_found() {
    let mut store = store();
    let err = service::resolve_conflict(&mut store, 42, ConflictKeep::Local).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[test]
fn recurrence_summary_text() {
    use super::service::recurrence_summary;
    let summary = |frequency, until: Option<&str>| {
        recurrence_summary(&RecurrenceDto {
            frequency,
            until: until.map(String::from),
        })
    };
    assert_eq!(summary(FrequencyDto::Daily, None), "Every day");
    assert_eq!(
        summary(
            FrequencyDto::Weekly {
                weekdays: vec![WeekdayDto::Mon, WeekdayDto::Wed]
            },
            None
        ),
        "Every week on Mon, Wed"
    );
    assert_eq!(
        summary(FrequencyDto::Monthly { day: 31 }, None),
        "Every month on the 31st"
    );
    assert_eq!(
        summary(FrequencyDto::Monthly { day: 22 }, Some("2027-01-01")),
        "Every month on the 22nd, until 2027-01-01"
    );
    assert_eq!(
        summary(FrequencyDto::Yearly { month: 2, day: 29 }, None),
        "Every year on Feb 29"
    );
}

#[test]
fn command_error_serializes_as_code_and_message() {
    let err = super::error::CommandError::not_found("missing");
    assert_eq!(
        serde_json::to_value(err).unwrap(),
        json!({"code": "not_found", "message": "missing"})
    );
}
