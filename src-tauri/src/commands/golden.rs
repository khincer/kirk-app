//! Golden occurrence vectors shared with the in-memory adapter of the UI
//! (`fixtures/recurrence-cases.json`, also read by
//! `src/shared/api/recurrenceGolden.test.ts`), so both implementations are
//! proven to agree.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

use super::dto::*;
use super::service;
use crate::core::store::Store;

const CASES: &str = include_str!("../../../fixtures/recurrence-cases.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cases {
    next: Vec<NextCase>,
    range: Vec<RangeCase>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NextCase {
    name: String,
    item: Value,
    current_tz: String,
    after: String,
    expected: Vec<String>,
    #[serde(default)]
    ends: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RangeCase {
    name: String,
    item: Value,
    current_tz: String,
    from: String,
    to: String,
    expected: Vec<String>,
}

fn cases() -> Cases {
    serde_json::from_str(CASES).expect("fixtures/recurrence-cases.json is valid")
}

/// The fixture's editor input, with the fields every case shares.
fn input(item: &Value) -> ItemInput {
    let mut item = item.clone();
    let object = item.as_object_mut().expect("item is an object");
    object.insert("kind".into(), "reminder".into());
    object.insert("title".into(), "Golden".into());
    serde_json::from_value(item).expect("item is an ItemInput")
}

fn instant(iso: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(iso)
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn next_occurrences_match_the_golden_vectors() {
    let store = Store::open_in_memory().unwrap();
    for case in cases().next {
        // One more than expected, to check where the series ends.
        let query = OccurrencesQuery {
            item_id: None,
            draft: Some(input(&case.item)),
            count: case.expected.len() + 1,
            current_tz: case.current_tz.clone(),
        };
        let got = service::next_occurrences(&store, &query, instant(&case.after)).unwrap();
        assert_eq!(
            &got[..case.expected.len().min(got.len())],
            case.expected.as_slice(),
            "{}",
            case.name
        );
        assert!(got.len() >= case.expected.len(), "{}: too few", case.name);
        assert_eq!(got.len() == case.expected.len(), case.ends, "{}", case.name);
    }
}

#[test]
fn occurrences_in_range_match_the_golden_vectors() {
    for case in cases().range {
        let mut store = Store::open_in_memory().unwrap();
        service::create_item(&mut store, &input(&case.item), &case.current_tz, Utc::now()).unwrap();
        let query = OccurrenceRangeQuery {
            from: case.from.clone(),
            to: case.to.clone(),
            current_tz: case.current_tz.clone(),
        };
        let got: Vec<String> = service::occurrences_in_range(&store, &query, Utc::now())
            .unwrap()
            .into_iter()
            .map(|o| o.at)
            .collect();
        assert_eq!(got, case.expected, "{}", case.name);
    }
}
