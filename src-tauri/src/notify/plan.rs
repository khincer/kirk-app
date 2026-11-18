//! Pure scheduling core: which occurrences are due now, how they are shown,
//! and when to look again. No clock, store or threads: everything comes in
//! as arguments, so every rule is tested with fixed instants.

use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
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

    #[test]
    fn prune_keeps_everything_the_lookback_can_reach() {
        let policy = Policy::default();
        let now = utc(2026, 11, 18, 10, 0);
        assert!(policy.prune_before(now) < now - policy.lookback);
    }
}
