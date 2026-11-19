//! Pure scheduling core: which occurrences are due now, how they are shown,
//! and when to look again. No clock, store or threads: everything comes in
//! as arguments, so every rule is tested with fixed instants.

use std::collections::HashSet;

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use uuid::Uuid;

use crate::core::domain::{Item, ItemKind};
use crate::core::recurrence::{next_occurrence, next_pending_occurrence, occurrence_date};

/// One occurrence of one item: the unit that is notified exactly once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Occurrence {
    pub item_id: Uuid,
    pub at: DateTime<Utc>,
}

/// Tuning knobs of the scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Oldest occurrence still shown after the app was not running.
    pub lookback: TimeDelta,
    /// An occurrence older than this when found is "missed", not "on time".
    pub grace: TimeDelta,
    /// Up to this many missed occurrences are shown one by one; more are
    /// collapsed into a single summary.
    pub max_missed_individual: usize,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            lookback: TimeDelta::days(7),
            grace: TimeDelta::minutes(5),
            max_missed_individual: 3,
        }
    }
}

impl Policy {
    /// Fired-log rows older than this instant can never be due again.
    pub fn prune_before(&self, now: DateTime<Utc>) -> DateTime<Utc> {
        now - self.lookback - TimeDelta::days(1)
    }
}

/// Something to show to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Occurrence {
        item_id: Uuid,
        kind: ItemKind,
        title: String,
        at: DateTime<Utc>,
        /// Came due a while ago (the app was not running, or the device slept).
        missed: bool,
    },
    /// Many missed occurrences, shown as one notification.
    MissedSummary { count: usize },
}

/// The outcome of one scheduler pass.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    pub notices: Vec<Notice>,
    /// Occurrences to record as fired (every due one, shown or summarized).
    pub fired: Vec<Occurrence>,
    /// Next occurrence of any item strictly after `now`.
    pub next_at: Option<DateTime<Utc>>,
}

/// Upper bound on occurrences examined per item and pass.
const MAX_PER_ITEM: usize = 10_000;

/// Computes what to notify at `now`.
///
/// - `last_run`: when the previous pass ran (persisted). `None` means this
///   device never ran the scheduler: nothing historical is shown.
/// - Due occurrences are those in `(max(last_run, now - lookback), now]`
///   that are not in `fired`.
/// - Completed and deleted items never notify, nor do occurrences marked
///   done (`done`: item id and occurrence date). `current_tz` resolves
///   floating items; fixed items keep their own zone.
pub fn plan(
    items: &[Item],
    now: DateTime<Utc>,
    current_tz: Tz,
    last_run: Option<DateTime<Utc>>,
    fired: &HashSet<Occurrence>,
    done: &HashSet<(Uuid, NaiveDate)>,
    policy: &Policy,
) -> Plan {
    let live: Vec<&Item> = items
        .iter()
        .filter(|i| !i.completed && !i.deleted)
        .collect();
    let is_done =
        |item: &Item, at| done.contains(&(item.id, occurrence_date(item, at, current_tz)));
    let next_at = live
        .iter()
        .filter_map(|item| {
            next_pending_occurrence(item, now, current_tz, |date| {
                done.contains(&(item.id, date))
            })
        })
        .min();

    let Some(last_run) = last_run else {
        return Plan {
            next_at,
            ..Plan::default()
        };
    };
    let from = last_run.max(now - policy.lookback);

    let mut due: Vec<(&Item, Occurrence)> = Vec::new();
    for item in &live {
        let mut after = from;
        for _ in 0..MAX_PER_ITEM {
            let Some(at) = next_occurrence(item, after, current_tz) else {
                break;
            };
            if at > now {
                break;
            }
            let occurrence = Occurrence {
                item_id: item.id,
                at,
            };
            if !fired.contains(&occurrence) && !is_done(item, at) {
                due.push((item, occurrence));
            }
            after = at;
        }
    }
    due.sort_by_key(|(_, o)| (o.at, o.item_id));

    let late_before = now - policy.grace;
    let (missed, on_time): (Vec<_>, Vec<_>) = due.iter().partition(|(_, o)| o.at < late_before);

    let notice = |item: &Item, o: &Occurrence, missed: bool| Notice::Occurrence {
        item_id: item.id,
        kind: item.kind,
        title: item.title.clone(),
        at: o.at,
        missed,
    };
    let mut notices = Vec::new();
    if missed.len() > policy.max_missed_individual {
        notices.push(Notice::MissedSummary {
            count: missed.len(),
        });
    } else {
        notices.extend(missed.iter().map(|(i, o)| notice(i, o, true)));
    }
    notices.extend(on_time.iter().map(|(i, o)| notice(i, o, false)));

    Plan {
        notices,
        fired: due.into_iter().map(|(_, o)| o).collect(),
        next_at,
    }
}

/// How far ahead occurrences are handed to a platform scheduler (Android
/// alarms), which fires them while the app is not running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Occurrences in `(now, now + horizon]` are registered.
    pub horizon: TimeDelta,
    /// At most this many (the earliest), to stay far below the platform's
    /// alarm limit.
    pub max: usize,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            horizon: TimeDelta::days(14),
            max: 50,
        }
    }
}

/// One occurrence to register with a platform scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upcoming {
    /// Stable notification id ([`notification_id`]).
    pub id: i32,
    pub item_id: Uuid,
    /// The occurrence date (how occurrences are identified).
    pub date: NaiveDate,
    pub at: DateTime<Utc>,
    pub kind: ItemKind,
    pub title: String,
}

/// The notification id of one occurrence: a 31-bit FNV-1a hash of the item
/// id and the occurrence date, never 0. It only depends on those two, so
/// registering the same occurrence again (after an edit, a sync round or a
/// zone change) replaces its alarm. Do not change the formula: alarms
/// registered by an older version would no longer be cancelled.
pub fn notification_id(item_id: Uuid, date: NaiveDate) -> i32 {
    const OFFSET: u32 = 0x811c_9dc5;
    const PRIME: u32 = 0x0100_0193;
    let days = date.num_days_from_ce().to_le_bytes();
    let hash = item_id
        .as_bytes()
        .iter()
        .chain(days.iter())
        .fold(OFFSET, |hash, byte| {
            (hash ^ u32::from(*byte)).wrapping_mul(PRIME)
        });
    // Masked to 31 bits, so the cast is lossless and the id positive.
    match (hash & 0x7fff_ffff) as i32 {
        0 => 1,
        id => id,
    }
}

/// The occurrences to register at `now`: every occurrence in the window
/// that is not marked done, of items that are neither completed nor
/// deleted, earliest first, at most `window.max`. Floating items resolve in
/// `current_tz`, fixed items in their own zone. If two occurrences ever hash
/// to the same id, only the earlier one is kept.
pub fn upcoming(
    items: &[Item],
    now: DateTime<Utc>,
    current_tz: Tz,
    done: &HashSet<(Uuid, NaiveDate)>,
    window: &Window,
) -> Vec<Upcoming> {
    let until = now + window.horizon;
    let mut all = Vec::new();
    for item in items.iter().filter(|i| !i.completed && !i.deleted) {
        let mut after = now;
        // At most `max` per item can make the cut.
        let mut taken = 0;
        while taken < window.max {
            let Some(at) = next_occurrence(item, after, current_tz) else {
                break;
            };
            if at > until {
                break;
            }
            after = at;
            let date = occurrence_date(item, at, current_tz);
            if done.contains(&(item.id, date)) {
                continue;
            }
            taken += 1;
            all.push(Upcoming {
                id: notification_id(item.id, date),
                item_id: item.id,
                date,
                at,
                kind: item.kind,
                title: item.title.clone(),
            });
        }
    }
    all.sort_by_key(|u| (u.at, u.item_id));
    let mut ids = HashSet::new();
    all.retain(|u| ids.insert(u.id));
    all.truncate(window.max);
    all
}

/// Title and body of an upcoming occurrence, as shown when it fires.
pub fn render_upcoming(upcoming: &Upcoming, tz: Tz) -> (String, String) {
    render(
        &Notice::Occurrence {
            item_id: upcoming.item_id,
            kind: upcoming.kind,
            title: upcoming.title.clone(),
            at: upcoming.at,
            missed: false,
        },
        tz,
    )
}

/// Title and body of a notice, with times in `tz`.
pub fn render(notice: &Notice, tz: Tz) -> (String, String) {
    match notice {
        Notice::Occurrence {
            kind,
            title,
            at,
            missed,
            ..
        } => {
            let time = at.with_timezone(&tz).format("%H:%M");
            let body = match (kind, missed) {
                (_, true) => format!("Missed at {time}"),
                (ItemKind::Reminder, false) => format!("Due at {time}"),
                (ItemKind::Event, false) => format!("Starts at {time}"),
            };
            (title.clone(), body)
        }
        Notice::MissedSummary { count } => (
            format!("You missed {count} reminders"),
            "They came due while daymark was not running. Open daymark to review them.".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::TimeMode;
    use crate::core::recurrence::Recurrence;
    use chrono::TimeZone;
    use chrono_tz::{America::New_York, Europe::Madrid, UTC};

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    fn reminder(title: &str, at: DateTime<Utc>) -> Item {
        Item::new(ItemKind::Reminder, title, at, UTC, TimeMode::Fixed).unwrap()
    }

    fn daily(title: &str, at: DateTime<Utc>) -> Item {
        let mut item = reminder(title, at);
        item.recurrence = Some(Recurrence::daily());
        item
    }

    fn run(items: &[Item], now: DateTime<Utc>, last_run: DateTime<Utc>) -> Plan {
        plan(
            items,
            now,
            UTC,
            Some(last_run),
            &HashSet::new(),
            &HashSet::new(),
            &Policy::default(),
        )
    }

    fn titles(plan: &Plan) -> Vec<String> {
        plan.notices
            .iter()
            .map(|n| match n {
                Notice::Occurrence { title, .. } => title.clone(),
                Notice::MissedSummary { count } => format!("summary:{count}"),
            })
            .collect()
    }

    #[test]
    fn one_shot_fires_when_its_instant_passes() {
        let item = reminder("Call mom", utc(2026, 11, 18, 9, 0));
        let before = run(
            std::slice::from_ref(&item),
            utc(2026, 11, 18, 8, 59),
            utc(2026, 11, 18, 8, 58),
        );
        assert!(before.notices.is_empty());
        assert_eq!(before.next_at, Some(utc(2026, 11, 18, 9, 0)));

        let at = run(
            std::slice::from_ref(&item),
            utc(2026, 11, 18, 9, 0),
            utc(2026, 11, 18, 8, 59),
        );
        assert_eq!(
            at.notices,
            vec![Notice::Occurrence {
                item_id: item.id,
                kind: ItemKind::Reminder,
                title: "Call mom".into(),
                at: utc(2026, 11, 18, 9, 0),
                missed: false,
            }]
        );
        assert_eq!(
            at.fired,
            vec![Occurrence {
                item_id: item.id,
                at: utc(2026, 11, 18, 9, 0)
            }]
        );
        assert_eq!(at.next_at, None);
    }

    #[test]
    fn recurring_item_fires_each_occurrence_and_wakes_for_the_next() {
        let item = daily("Pills", utc(2026, 11, 1, 8, 0));
        let plan = run(
            std::slice::from_ref(&item),
            utc(2026, 11, 18, 8, 1),
            utc(2026, 11, 18, 7, 59),
        );
        assert_eq!(titles(&plan), vec!["Pills"]);
        assert_eq!(plan.fired[0].at, utc(2026, 11, 18, 8, 0));
        assert_eq!(plan.next_at, Some(utc(2026, 11, 19, 8, 0)));
    }

    #[test]
    fn completed_and_deleted_items_never_notify() {
        let mut done = reminder("Done", utc(2026, 11, 18, 9, 0));
        done.completed = true;
        let mut gone = daily("Gone", utc(2026, 11, 1, 9, 0));
        gone.deleted = true;
        let plan = run(
            &[done, gone],
            utc(2026, 11, 18, 9, 0),
            utc(2026, 11, 18, 8, 0),
        );
        assert!(plan.notices.is_empty());
        assert!(plan.fired.is_empty());
        assert_eq!(plan.next_at, None);
    }

    #[test]
    fn events_notify_too() {
        let mut event = reminder("Dentist", utc(2026, 11, 18, 9, 0));
        event.kind = ItemKind::Event;
        let plan = run(&[event], utc(2026, 11, 18, 9, 0), utc(2026, 11, 18, 8, 0));
        assert_eq!(titles(&plan), vec!["Dentist"]);
        assert_eq!(
            render(&plan.notices[0], UTC),
            ("Dentist".into(), "Starts at 09:00".into())
        );
    }

    #[test]
    fn already_fired_occurrences_are_not_repeated() {
        let item = reminder("Once", utc(2026, 11, 18, 9, 0));
        let fired = HashSet::from([Occurrence {
            item_id: item.id,
            at: utc(2026, 11, 18, 9, 0),
        }]);
        // Even if the last run went backwards (clock change), it fires once.
        let plan = plan(
            &[item],
            utc(2026, 11, 18, 9, 1),
            UTC,
            Some(utc(2026, 11, 18, 8, 0)),
            &fired,
            &HashSet::new(),
            &Policy::default(),
        );
        assert!(plan.notices.is_empty());
        assert!(plan.fired.is_empty());
    }

    #[test]
    fn occurrences_before_the_last_run_are_not_repeated() {
        let item = reminder("Once", utc(2026, 11, 18, 9, 0));
        let plan = run(&[item], utc(2026, 11, 18, 9, 2), utc(2026, 11, 18, 9, 1));
        assert!(plan.notices.is_empty());
    }

    #[test]
    fn first_run_shows_no_history() {
        let items = [
            reminder("Old", utc(2026, 11, 17, 9, 0)),
            daily("Daily", utc(2026, 11, 1, 7, 0)),
        ];
        let plan = plan(
            &items,
            utc(2026, 11, 18, 9, 0),
            UTC,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &Policy::default(),
        );
        assert!(plan.notices.is_empty());
        assert!(plan.fired.is_empty());
        assert_eq!(plan.next_at, Some(utc(2026, 11, 19, 7, 0)));
    }

    #[test]
    fn a_few_missed_reminders_are_shown_one_by_one() {
        let items = [
            reminder("A", utc(2026, 11, 18, 6, 0)),
            reminder("B", utc(2026, 11, 18, 7, 0)),
        ];
        let plan = run(&items, utc(2026, 11, 18, 9, 0), utc(2026, 11, 17, 22, 0));
        assert_eq!(titles(&plan), vec!["A", "B"]);
        assert!(matches!(
            plan.notices[0],
            Notice::Occurrence { missed: true, .. }
        ));
        assert_eq!(
            render(&plan.notices[0], Madrid),
            ("A".into(), "Missed at 07:00".into())
        );
    }

    #[test]
    fn many_missed_reminders_collapse_into_one_summary() {
        // A daily reminder missed for 30 days: only the last 7 days count.
        let item = daily("Pills", utc(2026, 10, 1, 8, 0));
        let on_time = reminder("Now", utc(2026, 11, 18, 9, 0));
        let plan = run(
            &[item, on_time],
            utc(2026, 11, 18, 9, 0),
            utc(2026, 10, 19, 9, 0),
        );
        assert_eq!(titles(&plan), vec!["summary:7", "Now"]);
        // Every summarized occurrence is recorded, so none fires again.
        assert_eq!(plan.fired.len(), 8);
        assert_eq!(
            render(&plan.notices[0], UTC).0,
            "You missed 7 reminders".to_owned()
        );
    }

    #[test]
    fn lookback_caps_how_far_back_missed_reminders_go() {
        let old = reminder("Too old", utc(2026, 11, 10, 9, 0));
        let recent = reminder("Recent", utc(2026, 11, 12, 9, 0));
        let plan = run(
            &[old, recent],
            utc(2026, 11, 18, 10, 0),
            utc(2026, 11, 1, 0, 0),
        );
        assert_eq!(titles(&plan), vec!["Recent"]);
    }

    #[test]
    fn floating_follows_the_current_zone_and_fixed_keeps_its_instant() {
        // Both authored at 08:00 in Madrid (07:00Z). The user is now in New York.
        let mut floating = daily("Floating", utc(2026, 11, 1, 7, 0));
        floating.time_zone = Madrid;
        floating.time_mode = TimeMode::Floating;
        let mut fixed = daily("Fixed", utc(2026, 11, 1, 7, 0));
        fixed.time_zone = Madrid;
        fixed.time_mode = TimeMode::Fixed;
        let items = [floating, fixed];

        let at = |now, last| {
            plan(
                &items,
                now,
                New_York,
                Some(last),
                &HashSet::new(),
                &HashSet::new(),
                &Policy::default(),
            )
        };
        // 07:00Z: the fixed one (08:00 Madrid).
        let morning = at(utc(2026, 11, 18, 7, 0), utc(2026, 11, 18, 6, 59));
        assert_eq!(titles(&morning), vec!["Fixed"]);
        // 08:00 New York = 13:00Z: the floating one.
        assert_eq!(morning.next_at, Some(utc(2026, 11, 18, 13, 0)));
        let later = at(utc(2026, 11, 18, 13, 0), utc(2026, 11, 18, 12, 59));
        assert_eq!(titles(&later), vec!["Floating"]);
    }

    #[test]
    fn next_at_is_the_earliest_upcoming_occurrence() {
        let items = [
            reminder("Later", utc(2026, 11, 20, 9, 0)),
            daily("Soon", utc(2026, 11, 1, 18, 0)),
            reminder("Past", utc(2026, 11, 1, 9, 0)),
        ];
        let plan = run(&items, utc(2026, 11, 18, 10, 0), utc(2026, 11, 18, 9, 59));
        assert_eq!(plan.next_at, Some(utc(2026, 11, 18, 18, 0)));
    }

    fn nov(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, day).unwrap()
    }

    fn run_with_done(
        items: &[Item],
        now: DateTime<Utc>,
        last_run: DateTime<Utc>,
        done: &HashSet<(Uuid, NaiveDate)>,
    ) -> Plan {
        plan(
            items,
            now,
            UTC,
            Some(last_run),
            &HashSet::new(),
            done,
            &Policy::default(),
        )
    }

    #[test]
    fn completed_occurrences_do_not_notify_and_next_at_skips_them() {
        let item = daily("Pills", utc(2026, 11, 1, 8, 0));
        let done = HashSet::from([(item.id, nov(18)), (item.id, nov(19))]);
        let plan = run_with_done(
            std::slice::from_ref(&item),
            utc(2026, 11, 18, 8, 1),
            utc(2026, 11, 18, 7, 59),
            &done,
        );
        assert!(plan.notices.is_empty());
        assert!(plan.fired.is_empty());
        assert_eq!(plan.next_at, Some(utc(2026, 11, 20, 8, 0)));
        // Other items' occurrences on the same day still notify.
        let other = daily("Water", utc(2026, 11, 1, 8, 0));
        let plan = run_with_done(
            &[item, other],
            utc(2026, 11, 18, 8, 1),
            utc(2026, 11, 18, 7, 59),
            &done,
        );
        assert_eq!(titles(&plan), vec!["Water"]);
    }

    #[test]
    fn missed_reminder_catch_up_ignores_completed_occurrences() {
        // Seven missed occurrences (Nov 12 to 18), five of them already done.
        let item = daily("Pills", utc(2026, 10, 1, 8, 0));
        let done: HashSet<_> = (13..=17).map(|d| (item.id, nov(d))).collect();
        let plan = run_with_done(
            &[item],
            utc(2026, 11, 18, 9, 0),
            utc(2026, 11, 10, 9, 0),
            &done,
        );
        assert_eq!(titles(&plan), vec!["Pills", "Pills"]);
        let at: Vec<_> = plan.fired.iter().map(|o| o.at).collect();
        assert_eq!(at, vec![utc(2026, 11, 12, 8, 0), utc(2026, 11, 18, 8, 0)]);
        assert!(
            plan.notices
                .iter()
                .all(|n| matches!(n, Notice::Occurrence { missed: true, .. }))
        );
    }

    fn soon(items: &[Item], now: DateTime<Utc>, tz: Tz, window: Window) -> Vec<Upcoming> {
        upcoming(items, now, tz, &HashSet::new(), &window)
    }

    fn week(max: usize) -> Window {
        Window {
            horizon: TimeDelta::days(7),
            max,
        }
    }

    #[test]
    fn upcoming_lists_occurrences_inside_the_window_in_order() {
        let pills = daily("Pills", utc(2026, 11, 1, 8, 0));
        let call = reminder("Call", utc(2026, 11, 19, 7, 0));
        let far = reminder("Far", utc(2026, 11, 26, 9, 0));
        let past = reminder("Past", utc(2026, 11, 18, 9, 0));
        let list = soon(
            &[pills.clone(), call.clone(), far, past],
            utc(2026, 11, 18, 10, 0),
            UTC,
            week(50),
        );
        let at: Vec<_> = list.iter().map(|u| (u.title.as_str(), u.at)).collect();
        // Today's 08:00 is past; the window ends at Nov 25 10:00 (inclusive).
        let mut expected = vec![("Call", utc(2026, 11, 19, 7, 0))];
        expected.extend((19..=25).map(|d| ("Pills", utc(2026, 11, d, 8, 0))));
        expected.sort_by_key(|(_, at)| *at);
        assert_eq!(at, expected);
        assert_eq!(list[0].item_id, call.id);
        assert_eq!(list[1].date, nov(19));
        assert_eq!(list[1].kind, ItemKind::Reminder);
        assert_eq!(list[1].id, notification_id(pills.id, nov(19)));
    }

    #[test]
    fn upcoming_stops_at_the_limit_keeping_the_earliest() {
        let items = [
            daily("A", utc(2026, 11, 1, 9, 0)),
            daily("B", utc(2026, 11, 1, 8, 0)),
            daily("C", utc(2026, 11, 1, 7, 0)),
        ];
        let list = soon(&items, utc(2026, 11, 18, 10, 0), UTC, week(5));
        let titles: Vec<_> = list.iter().map(|u| u.title.as_str()).collect();
        assert_eq!(titles, vec!["C", "B", "A", "C", "B"]);
        assert!(soon(&items, utc(2026, 11, 18, 10, 0), UTC, week(0)).is_empty());
    }

    #[test]
    fn upcoming_skips_done_occurrences_and_completed_or_deleted_items() {
        let pills = daily("Pills", utc(2026, 11, 1, 8, 0));
        let mut done_item = daily("Done", utc(2026, 11, 1, 8, 0));
        done_item.completed = true;
        let mut gone = reminder("Gone", utc(2026, 11, 19, 8, 0));
        gone.deleted = true;
        let done = HashSet::from([(pills.id, nov(19)), (pills.id, nov(21))]);
        let list = upcoming(
            &[pills, done_item, gone],
            utc(2026, 11, 18, 10, 0),
            UTC,
            &done,
            &week(50),
        );
        let dates: Vec<_> = list.iter().map(|u| u.date).collect();
        assert_eq!(dates, vec![nov(20), nov(22), nov(23), nov(24), nov(25)]);
    }

    #[test]
    fn upcoming_resolves_floating_in_the_current_zone_and_fixed_in_its_own() {
        // Both authored at 08:00 in Madrid; the device is now in New York.
        let mut floating = reminder("Floating", utc(2026, 11, 19, 7, 0));
        floating.time_zone = Madrid;
        floating.time_mode = TimeMode::Floating;
        let mut fixed = reminder("Fixed", utc(2026, 11, 19, 7, 0));
        fixed.time_zone = Madrid;
        let items = [floating.clone(), fixed.clone()];
        let list = soon(&items, utc(2026, 11, 18, 10, 0), New_York, week(50));
        let at: Vec<_> = list.iter().map(|u| (u.title.as_str(), u.at)).collect();
        assert_eq!(
            at,
            vec![
                ("Fixed", utc(2026, 11, 19, 7, 0)),
                // 08:00 New York.
                ("Floating", utc(2026, 11, 19, 13, 0)),
            ]
        );
        // The same occurrence date keeps the same id after the zone change,
        // so re-registering replaces the alarm instead of adding one.
        let before = soon(&items, utc(2026, 11, 18, 10, 0), Madrid, week(50));
        let id =
            |list: &[Upcoming], item: Uuid| list.iter().find(|u| u.item_id == item).unwrap().id;
        assert_eq!(id(&before, floating.id), id(&list, floating.id));
        assert_eq!(id(&before, fixed.id), id(&list, fixed.id));
    }

    #[test]
    fn notification_ids_are_stable_positive_and_distinct() {
        let item = Uuid::parse_str("6f1c1a52-5b7e-4a43-9d3e-2f0b7c1d9a10").unwrap();
        let other = Uuid::parse_str("0b8e9d1f-1c2a-4f6b-8e3d-7a5c4b2e1f00").unwrap();
        // Pinned: an id must not change between releases, or alarms
        // registered by an older version could no longer be cancelled.
        assert_eq!(notification_id(item, nov(18)), 606_171_723);
        let mut seen = HashSet::new();
        for id in [item, other] {
            for offset in 0..366 {
                let date = nov(1) + TimeDelta::days(offset);
                let n = notification_id(id, date);
                assert!(n > 0);
                assert_eq!(n, notification_id(id, date));
                assert!(seen.insert(n), "duplicate id {n}");
            }
        }
    }

    #[test]
    fn upcoming_ids_are_unique() {
        let items: Vec<_> = (0..20)
            .map(|h| daily("Many", utc(2026, 11, 1, h, 0)))
            .collect();
        let list = soon(&items, utc(2026, 11, 18, 0, 0), UTC, week(500));
        assert_eq!(list.len(), 140);
        let ids: HashSet<_> = list.iter().map(|u| u.id).collect();
        assert_eq!(ids.len(), list.len());
    }

    #[test]
    fn an_upcoming_occurrence_renders_like_an_on_time_notice() {
        let item = reminder("Call mom", utc(2026, 11, 19, 9, 0));
        let list = soon(&[item], utc(2026, 11, 18, 10, 0), UTC, week(50));
        assert_eq!(
            render_upcoming(&list[0], Madrid),
            ("Call mom".into(), "Due at 10:00".into())
        );
    }

    #[test]
    fn prune_keeps_everything_the_lookback_can_reach() {
        let policy = Policy::default();
        let now = utc(2026, 11, 18, 10, 0);
        assert!(policy.prune_before(now) < now - policy.lookback);
    }
}
