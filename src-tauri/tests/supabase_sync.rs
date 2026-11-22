//! Integration tests against a running Supabase stack (local only).
//!
//! Skipped unless `KIRK_SUPABASE_URL` and `KIRK_SUPABASE_ANON_KEY` are set.
//! Set `KIRK_REQUIRE_SUPABASE=1` to fail instead of skipping. See
//! `docs/sync.md` for how to run them.

use std::collections::HashSet;

use chrono::{NaiveDate, TimeZone, Utc};
use kirk_app_lib::core::domain::{
    Item, ItemField, ItemFieldValue, ItemKind, OccurrenceField, OccurrenceState, TimeMode,
};
use kirk_app_lib::core::merge::Conflict;
use kirk_app_lib::core::recurrence::Recurrence;
use kirk_app_lib::core::store::{ConflictChoice, PushChange, RecordType, Store};
use kirk_app_lib::sync::{
    AuthClient, Session, SupabaseTransport, SyncEngine, SyncError, SyncTransport,
};
use uuid::Uuid;

struct Env {
    url: String,
    anon_key: String,
}

fn env() -> Option<Env> {
    let url = std::env::var("KIRK_SUPABASE_URL").unwrap_or_default();
    let anon_key = std::env::var("KIRK_SUPABASE_ANON_KEY").unwrap_or_default();
    if url.is_empty() || anon_key.is_empty() {
        assert!(
            std::env::var("KIRK_REQUIRE_SUPABASE").is_err(),
            "KIRK_REQUIRE_SUPABASE is set but the Supabase env vars are missing"
        );
        eprintln!("skipping: set KIRK_SUPABASE_URL and KIRK_SUPABASE_ANON_KEY to run");
        return None;
    }
    Some(Env { url, anon_key })
}

impl Env {
    fn auth(&self) -> AuthClient {
        AuthClient::new(&self.url, &self.anon_key).unwrap()
    }

    /// Signs up a fresh user; credentials are random per run.
    fn new_user(&self) -> (Session, String, String) {
        let email = format!("sync-{}@example.com", Uuid::new_v4());
        let password = Uuid::new_v4().to_string();
        let session = self.auth().sign_up(&email, &password).unwrap();
        (session, email, password)
    }

    fn transport(&self, session: &Session) -> SupabaseTransport {
        SupabaseTransport::new(&self.url, &self.anon_key, &session.access_token).unwrap()
    }
}

fn new_item(title: &str) -> Item {
    Item::new(
        ItemKind::Event,
        title,
        Utc.with_ymd_and_hms(2026, 5, 4, 16, 30, 0).unwrap(),
        chrono_tz::Europe::Madrid,
        TimeMode::Fixed,
    )
    .unwrap()
}

fn edit(store: &mut Store, id: Uuid, f: impl FnOnce(&mut Item)) {
    let mut item = store.get_item(id).unwrap().unwrap();
    f(&mut item);
    store.update_item(&item).unwrap();
}

/// Two devices of the same user, both holding `item` fully synced.
fn two_devices(env: &Env, session: &Session) -> (Store, Store, Item) {
    let transport = env.transport(session);
    let mut d1 = Store::open_in_memory().unwrap();
    let mut d2 = Store::open_in_memory().unwrap();
    let item = d1.create_item(&new_item("Dentist")).unwrap();
    SyncEngine::default()
        .sync_once(&mut d1, &transport)
        .unwrap();
    SyncEngine::default()
        .sync_once(&mut d2, &transport)
        .unwrap();
    assert_eq!(
        d2.get_item(item.id).unwrap().unwrap(),
        d1.get_item(item.id).unwrap().unwrap()
    );
    (d1, d2, item)
}

#[test]
fn auth_sign_up_sign_in_refresh_and_sign_out() {
    let Some(env) = env() else { return };
    let auth = env.auth();
    let (signed_up, email, password) = env.new_user();

    let session = auth.sign_in(&email, &password).unwrap();
    assert_eq!(session.user_id, signed_up.user_id);
    assert!(!session.expires_within(60));

    let refreshed = auth.refresh(&session.refresh_token).unwrap();
    assert_eq!(refreshed.user_id, session.user_id);
    // The refreshed token works against the Data API.
    env.transport(&refreshed).pull(0, 1).unwrap();

    assert!(matches!(
        auth.sign_in(&email, "wrong-password"),
        Err(SyncError::Auth { status: 400, .. })
    ));

    auth.sign_out(&refreshed.access_token).unwrap();
    assert!(matches!(
        auth.refresh(&refreshed.refresh_token),
        Err(SyncError::Auth { .. })
    ));
}

#[test]
fn users_only_see_and_write_their_own_rows() {
    let Some(env) = env() else { return };
    let (alice, ..) = env.new_user();
    let (bob, ..) = env.new_user();

    let mut alice_device = Store::open_in_memory().unwrap();
    let item = alice_device.create_item(&new_item("Private")).unwrap();
    let report = SyncEngine::default()
        .sync_once(&mut alice_device, &env.transport(&alice))
        .unwrap();
    assert_eq!(report.pushed, ItemField::ALL.len());

    // Bob pulls nothing of Alice's.
    let bob_transport = env.transport(&bob);
    assert!(bob_transport.pull(0, 1000).unwrap().values.is_empty());
    let mut bob_device = Store::open_in_memory().unwrap();
    SyncEngine::default()
        .sync_once(&mut bob_device, &bob_transport)
        .unwrap();
    assert!(bob_device.get_item(item.id).unwrap().is_none());

    // Bob cannot overwrite Alice's field even knowing its revision.
    let alice_title_rev = item.revs.get(ItemField::Title).unwrap().clone();
    let attack = PushChange {
        outbox_id: 0,
        record_type: RecordType::Item,
        record_id: item.id,
        field: "title".into(),
        value: serde_json::to_value(ItemFieldValue::Title("pwned".into())).unwrap(),
        rev: alice_title_rev.clone(),
        base_rev: Some(alice_title_rev),
    };
    let outcome = bob_transport.push(&[attack]).unwrap();
    assert_eq!(outcome.rejected.len(), 1);

    let alice_rows = env.transport(&alice).pull(0, 1000).unwrap().values;
    assert_eq!(alice_rows.len(), ItemField::ALL.len());
    let title = alice_rows.iter().find(|r| r.field == "title").unwrap();
    assert_eq!(
        title.value,
        serde_json::to_value(ItemFieldValue::Title("Private".into())).unwrap()
    );
}

#[test]
fn offline_edits_to_different_fields_on_two_devices_merge() {
    let Some(env) = env() else { return };
    let (session, ..) = env.new_user();
    let transport = env.transport(&session);
    let (mut d1, mut d2, item) = two_devices(&env, &session);

    // Both devices edit offline.
    edit(&mut d1, item.id, |i| i.title = "Dentist (moved)".into());
    edit(&mut d2, item.id, |i| {
        i.notes = Some("bring insurance card".into())
    });

    let engine = SyncEngine::default();
    engine.sync_once(&mut d1, &transport).unwrap();
    let report = engine.sync_once(&mut d2, &transport).unwrap();
    engine.sync_once(&mut d1, &transport).unwrap();

    assert_eq!(report.conflicts, 0);
    let on_d1 = d1.get_item(item.id).unwrap().unwrap();
    assert_eq!(on_d1.title, "Dentist (moved)");
    assert_eq!(on_d1.notes.as_deref(), Some("bring insurance card"));
    assert_eq!(on_d1, d2.get_item(item.id).unwrap().unwrap());
    for device in [&d1, &d2] {
        assert_eq!(device.pending_outbox_count().unwrap(), 0);
        assert!(device.list_conflicts().unwrap().is_empty());
    }
}

#[test]
fn same_field_conflict_is_surfaced_and_resolvable() {
    let Some(env) = env() else { return };
    let (session, ..) = env.new_user();
    let transport = env.transport(&session);
    let (mut d1, mut d2, item) = two_devices(&env, &session);

    edit(&mut d1, item.id, |i| i.title = "Dentist 10:00".into());
    edit(&mut d2, item.id, |i| i.title = "Dentist 11:00".into());

    let engine = SyncEngine::default();
    engine.sync_once(&mut d1, &transport).unwrap();
    let report = engine.sync_once(&mut d2, &transport).unwrap();

    assert_eq!(report.conflicts, 1);
    let conflicts = d2.list_conflicts().unwrap();
    assert_eq!(conflicts.len(), 1);
    match &conflicts[0].conflict {
        Conflict::Field(f) => {
            assert_eq!(f.local_value, ItemFieldValue::Title("Dentist 11:00".into()));
            assert_eq!(
                f.remote_value,
                ItemFieldValue::Title("Dentist 10:00".into())
            );
        }
        other => panic!("unexpected conflict {other:?}"),
    }
    assert_eq!(
        d2.get_item(item.id).unwrap().unwrap().title,
        "Dentist 11:00"
    );

    d2.resolve_conflict(conflicts[0].id, ConflictChoice::Local)
        .unwrap();
    let report = engine.sync_once(&mut d2, &transport).unwrap();
    assert_eq!((report.pushed, report.rejected), (1, 0));

    engine.sync_once(&mut d1, &transport).unwrap();
    assert_eq!(
        d1.get_item(item.id).unwrap().unwrap().title,
        "Dentist 11:00"
    );
    assert_eq!(d1.get_item(item.id).unwrap(), d2.get_item(item.id).unwrap());
}

/// Needs the `occurrence` record type on the server
/// (`supabase/migrations/*_occurrence_record_type.sql`).
#[test]
fn completed_occurrences_sync_as_their_own_records_and_converge() {
    let Some(env) = env() else { return };
    let (session, ..) = env.new_user();
    let transport = env.transport(&session);
    let mut daily = new_item("Pills");
    daily.recurrence = Some(Recurrence::daily());
    let mut d1 = Store::open_in_memory().unwrap();
    let mut d2 = Store::open_in_memory().unwrap();
    let item = d1.create_item(&daily).unwrap();
    let engine = SyncEngine::default();
    engine.sync_once(&mut d1, &transport).unwrap();
    engine.sync_once(&mut d2, &transport).unwrap();

    // Both devices mark the same day done, and each another day.
    let day = |d| NaiveDate::from_ymd_opt(2026, 5, d).unwrap();
    d1.set_occurrence_completed(item.id, day(5), true).unwrap();
    d1.set_occurrence_completed(item.id, day(6), true).unwrap();
    d2.set_occurrence_completed(item.id, day(5), true).unwrap();
    d2.set_occurrence_completed(item.id, day(7), true).unwrap();

    engine.sync_once(&mut d1, &transport).unwrap();
    let report = engine.sync_once(&mut d2, &transport).unwrap();
    engine.sync_once(&mut d1, &transport).unwrap();

    assert_eq!(report.conflicts, 0);
    let expected = HashSet::from([(item.id, day(5)), (item.id, day(6)), (item.id, day(7))]);
    for device in [&d1, &d2] {
        assert_eq!(device.completed_occurrences().unwrap(), expected);
        assert!(device.list_conflicts().unwrap().is_empty());
        assert_eq!(device.pending_outbox_count().unwrap(), 0);
    }
    let rows = transport.pull(0, 1000).unwrap().values;
    let occurrence_rows = rows
        .iter()
        .filter(|r| r.record_type == RecordType::Occurrence)
        .count();
    assert_eq!(occurrence_rows, 3 * OccurrenceField::ALL.len());
    assert!(
        rows.iter()
            .any(|r| r.record_id == OccurrenceState::id_for(item.id, day(5)))
    );
}

#[test]
fn stale_push_is_rejected_and_retry_is_idempotent() {
    let Some(env) = env() else { return };
    let (session, ..) = env.new_user();
    let transport = env.transport(&session);
    let (mut d1, _d2, item) = two_devices(&env, &session);
    let original_title_rev = item.revs.get(ItemField::Title).unwrap().clone();

    // d1 moves the title forward on the server.
    edit(&mut d1, item.id, |i| i.title = "v2".into());
    let batch = d1.push_batch(10).unwrap();
    let first = transport.push(&batch).unwrap();
    assert_eq!(first.accepted.len(), 1);
    // Retrying the same change (lost response) is accepted again, no-op.
    let retry = transport.push(&batch).unwrap();
    assert_eq!(retry.accepted, first.accepted);
    let rows = transport.pull(0, 1000).unwrap().values;
    assert_eq!(rows.len(), ItemField::ALL.len(), "retry wrote nothing new");

    // A change based on the old revision is stale.
    let stale = PushChange {
        outbox_id: 0,
        record_type: RecordType::Item,
        record_id: item.id,
        field: "title".into(),
        value: serde_json::to_value(ItemFieldValue::Title("v2-stale".into())).unwrap(),
        rev: kirk_app_lib::core::hlc::Hlc {
            wall_ms: Utc::now().timestamp_millis(),
            counter: 0,
            node: "stale-device".into(),
        },
        base_rev: Some(original_title_rev),
    };
    let outcome = transport.push(&[stale]).unwrap();
    assert!(outcome.accepted.is_empty());
    assert_eq!(outcome.rejected.len(), 1);
    let title = transport
        .pull(0, 1000)
        .unwrap()
        .values
        .into_iter()
        .find(|r| r.field == "title")
        .unwrap();
    assert_eq!(
        title.value,
        serde_json::to_value(ItemFieldValue::Title("v2".into())).unwrap()
    );
}
