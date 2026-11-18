//! Recurrence presets (an RRULE subset) and next-occurrence computation.

use std::collections::BTreeSet;

use chrono::{
    DateTime, Datelike, Days, LocalResult, Months, NaiveDate, NaiveDateTime, Offset, TimeDelta,
    TimeZone, Utc,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use super::domain::{Item, TimeMode, ValidationError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Frequency {
    Daily,
    Weekly {
        weekdays: BTreeSet<Weekday>,
    },
    /// Days past the end of a shorter month clamp to its last day.
    Monthly {
        day: u8,
    },
    /// Feb 29 clamps to Feb 28 in non-leap years.
    Yearly {
        month: u8,
        day: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recurrence {
    pub frequency: Frequency,
    /// Inclusive end instant; no occurrence after it.
    pub until: Option<DateTime<Utc>>,
}

impl Recurrence {
    pub fn daily() -> Self {
        Self {
            frequency: Frequency::Daily,
            until: None,
        }
    }

    pub fn weekly(weekdays: impl IntoIterator<Item = Weekday>) -> Result<Self, ValidationError> {
        Self::checked(Frequency::Weekly {
            weekdays: weekdays.into_iter().collect(),
        })
    }

    pub fn monthly(day: u8) -> Result<Self, ValidationError> {
        Self::checked(Frequency::Monthly { day })
    }

    pub fn yearly(month: u8, day: u8) -> Result<Self, ValidationError> {
        Self::checked(Frequency::Yearly { month, day })
    }

    fn checked(frequency: Frequency) -> Result<Self, ValidationError> {
        let recurrence = Self {
            frequency,
            until: None,
        };
        recurrence.validate()?;
        Ok(recurrence)
    }

    pub fn with_until(mut self, until: DateTime<Utc>) -> Self {
        self.until = Some(until);
        self
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        let invalid = |msg: &str| Err(ValidationError::InvalidRecurrence(msg.to_owned()));
        match &self.frequency {
            Frequency::Daily => Ok(()),
            Frequency::Weekly { weekdays } if weekdays.is_empty() => {
                invalid("weekly recurrence needs at least one weekday")
            }
            Frequency::Weekly { .. } => Ok(()),
            Frequency::Monthly { day } if !(1..=31).contains(day) => {
                invalid("monthly day must be within 1..=31")
            }
            Frequency::Monthly { .. } => Ok(()),
            Frequency::Yearly { month, day } => {
                // A leap year accepts every real calendar date, including Feb 29.
                match NaiveDate::from_ymd_opt(2000, u32::from(*month), u32::from(*day)) {
                    Some(_) => Ok(()),
                    None => invalid("yearly month/day is not a calendar date"),
                }
            }
        }
    }

    /// Encodes the recurrence as an RFC 5545 RRULE value.
    ///
    /// Month-end clamping is expressed as `BYMONTHDAY=28,..,D;BYSETPOS=-1`,
    /// which picks the last existing day not after `D` in every month.
    pub fn to_rrule(&self) -> String {
        let mut rule = match &self.frequency {
            Frequency::Daily => "FREQ=DAILY".to_owned(),
            Frequency::Weekly { weekdays } => {
                let days: Vec<&str> = weekdays.iter().map(|d| d.rrule_code()).collect();
                format!("FREQ=WEEKLY;BYDAY={}", days.join(","))
            }
            Frequency::Monthly { day } => format!("FREQ=MONTHLY;{}", by_month_day(*day, 28)),
            Frequency::Yearly { month, day } => {
                let shortest = if *month == 2 { 28 } else { u8::MAX };
                format!(
                    "FREQ=YEARLY;BYMONTH={month};{}",
                    by_month_day(*day, shortest)
                )
            }
        };
        if let Some(until) = self.until {
            rule.push_str(&format!(";UNTIL={}", until.format("%Y%m%dT%H%M%SZ")));
        }
        rule
    }

    /// Smallest candidate date on or after `from` for this frequency.
    fn candidate_on_or_after(&self, from: NaiveDate) -> Option<NaiveDate> {
        match &self.frequency {
            Frequency::Daily => Some(from),
            Frequency::Weekly { weekdays } => (0..7)
                .filter_map(|offset| from.checked_add_days(Days::new(offset)))
                .find(|d| weekdays.contains(&Weekday::from(d.weekday()))),
            Frequency::Monthly { day } => {
                let this_month = clamped_date(from.year(), from.month(), *day)?;
                if this_month >= from {
                    return Some(this_month);
                }
                let next = from.with_day(1)?.checked_add_months(Months::new(1))?;
                clamped_date(next.year(), next.month(), *day)
            }
            Frequency::Yearly { month, day } => {
                let this_year = clamped_date(from.year(), u32::from(*month), *day)?;
                if this_year >= from {
                    return Some(this_year);
                }
                clamped_date(from.year() + 1, u32::from(*month), *day)
            }
        }
    }
}

impl Weekday {
    fn rrule_code(self) -> &'static str {
        match self {
            Self::Mon => "MO",
            Self::Tue => "TU",
            Self::Wed => "WE",
            Self::Thu => "TH",
            Self::Fri => "FR",
            Self::Sat => "SA",
            Self::Sun => "SU",
        }
    }
}

impl From<chrono::Weekday> for Weekday {
    fn from(day: chrono::Weekday) -> Self {
        match day {
            chrono::Weekday::Mon => Self::Mon,
            chrono::Weekday::Tue => Self::Tue,
            chrono::Weekday::Wed => Self::Wed,
            chrono::Weekday::Thu => Self::Thu,
            chrono::Weekday::Fri => Self::Fri,
            chrono::Weekday::Sat => Self::Sat,
            chrono::Weekday::Sun => Self::Sun,
        }
    }
}

fn by_month_day(day: u8, shortest_month_len: u8) -> String {
    if day <= shortest_month_len {
        return format!("BYMONTHDAY={day}");
    }
    let days: Vec<String> = (shortest_month_len..=day).map(|d| d.to_string()).collect();
    format!("BYMONTHDAY={};BYSETPOS=-1", days.join(","))
}

/// `day` in the given month, clamped to the month's last day.
fn clamped_date(year: i32, month: u32, day: u8) -> Option<NaiveDate> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let last = first.checked_add_months(Months::new(1))?.pred_opt()?;
    first.with_day(u32::from(day).min(last.day()))
}

/// Resolves a local wall-clock time in `tz` to an instant.
///
/// Ambiguous times (DST overlap) resolve to the earliest instant. Nonexistent
/// times (DST gap) are shifted forward by the gap length, i.e. interpreted with
/// the UTC offset in effect just before the gap (RFC 5545 behavior).
fn resolve_local(tz: Tz, local: NaiveDateTime) -> Option<DateTime<Utc>> {
    match tz.from_local_datetime(&local) {
        LocalResult::Single(t) => Some(t.with_timezone(&Utc)),
        LocalResult::Ambiguous(a, b) => Some(a.min(b).with_timezone(&Utc)),
        LocalResult::None => {
            let before_gap = local.checked_sub_signed(TimeDelta::days(1))?;
            let offset = tz.offset_from_local_datetime(&before_gap).earliest()?.fix();
            let utc = local
                .checked_sub_signed(TimeDelta::seconds(i64::from(offset.local_minus_utc())))?;
            Some(Utc.from_utc_datetime(&utc))
        }
    }
}

/// Upper bound on candidate dates examined; guards against unbounded loops.
const MAX_CANDIDATES: usize = 100_000;

/// Returns the first occurrence of `item` strictly after `after`, or `None`
/// if the item does not recur again (non-recurring and past, or past `until`).
///
/// The wall-clock time and the first eligible date come from `starts_at`
/// expressed in the item's own `time_zone`. `Fixed` items resolve that wall
/// time in their own zone; `Floating` items resolve it in `current_tz`.
/// Occurrences are pattern dates on or after the start date.
pub fn next_occurrence(item: &Item, after: DateTime<Utc>, current_tz: Tz) -> Option<DateTime<Utc>> {
    let zone = match item.time_mode {
        TimeMode::Fixed => item.time_zone,
        TimeMode::Floating => current_tz,
    };
    let anchor = item.starts_at.with_timezone(&item.time_zone).naive_local();
    let time = anchor.time();

    let Some(recurrence) = &item.recurrence else {
        let instant = resolve_local(zone, anchor)?;
        return (instant > after).then_some(instant);
    };

    // Start a day early in local terms so offset differences cannot skip a date.
    let after_local = after.with_timezone(&zone).date_naive().pred_opt()?;
    let mut from = anchor.date().max(after_local);
    for _ in 0..MAX_CANDIDATES {
        let date = recurrence.candidate_on_or_after(from)?;
        let instant = resolve_local(zone, date.and_time(time))?;
        if recurrence.until.is_some_and(|until| instant > until) {
            return None;
        }
        if instant > after {
            return Some(instant);
        }
        from = date.succ_opt()?;
    }
    None
}

/// The calendar date of the occurrence of `item` at `at`: its wall-clock
/// date in the zone it resolves in (the item's own zone when fixed,
/// `current_tz` when floating). This is how an occurrence is identified
/// (see [`crate::core::domain::OccurrenceState`]).
pub fn occurrence_date(item: &Item, at: DateTime<Utc>, current_tz: Tz) -> NaiveDate {
    let zone = match item.time_mode {
        TimeMode::Fixed => item.time_zone,
        TimeMode::Floating => current_tz,
    };
    at.with_timezone(&zone).date_naive()
}

/// Like [`next_occurrence`], skipping occurrences whose date `is_done`.
pub fn next_pending_occurrence(
    item: &Item,
    after: DateTime<Utc>,
    current_tz: Tz,
    is_done: impl Fn(NaiveDate) -> bool,
) -> Option<DateTime<Utc>> {
    let mut after = after;
    for _ in 0..MAX_CANDIDATES {
        let at = next_occurrence(item, after, current_tz)?;
        if !is_done(occurrence_date(item, at, current_tz)) {
            return Some(at);
        }
        after = at;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::{ItemKind, TimeMode};
    use chrono::TimeZone;
    use chrono_tz::{America::New_York, Europe::Madrid, UTC};

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    fn item(starts_at: DateTime<Utc>, tz: Tz, mode: TimeMode, rec: Option<Recurrence>) -> Item {
        let mut item = Item::new(ItemKind::Reminder, "r", starts_at, tz, mode).unwrap();
        item.recurrence = rec;
        item
    }

    #[test]
    fn non_recurring_item_occurs_once() {
        let it = item(utc(2026, 1, 10, 7, 0), UTC, TimeMode::Fixed, None);
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 1, 0, 0), UTC),
            Some(utc(2026, 1, 10, 7, 0))
        );
        assert_eq!(next_occurrence(&it, utc(2026, 1, 10, 7, 0), UTC), None);
    }

    #[test]
    fn daily_fixed_returns_next_day_at_same_local_time() {
        // 08:00 in Madrid (UTC+1 in winter).
        let it = item(
            utc(2026, 1, 10, 7, 0),
            Madrid,
            TimeMode::Fixed,
            Some(Recurrence::daily()),
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 1, 0, 0), UTC),
            Some(utc(2026, 1, 10, 7, 0))
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 15, 7, 30), UTC),
            Some(utc(2026, 1, 16, 7, 0))
        );
    }

    #[test]
    fn daily_fixed_follows_local_time_across_dst_change() {
        // Madrid switches to UTC+2 on 2026-03-29: 08:00 local becomes 06:00Z.
        let it = item(
            utc(2026, 1, 10, 7, 0),
            Madrid,
            TimeMode::Fixed,
            Some(Recurrence::daily()),
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 3, 29, 0, 0), UTC),
            Some(utc(2026, 3, 29, 6, 0))
        );
    }

    #[test]
    fn weekly_picks_next_selected_weekday() {
        // 2026-01-05 is a Monday.
        let rec = Recurrence::weekly([Weekday::Mon, Weekday::Wed]).unwrap();
        let it = item(utc(2026, 1, 5, 9, 0), UTC, TimeMode::Fixed, Some(rec));
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 5, 10, 0), UTC),
            Some(utc(2026, 1, 7, 9, 0))
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 7, 9, 0), UTC),
            Some(utc(2026, 1, 12, 9, 0))
        );
    }

    #[test]
    fn weekly_never_occurs_before_start_date() {
        // Starts on Wednesday 2026-01-07; only Mondays selected.
        let rec = Recurrence::weekly([Weekday::Mon]).unwrap();
        let it = item(utc(2026, 1, 7, 9, 0), UTC, TimeMode::Fixed, Some(rec));
        assert_eq!(
            next_occurrence(&it, utc(2025, 12, 1, 0, 0), UTC),
            Some(utc(2026, 1, 12, 9, 0))
        );
    }

    #[test]
    fn weekly_rejects_empty_weekday_set() {
        assert!(Recurrence::weekly([]).is_err());
    }

    #[test]
    fn monthly_day_31_clamps_to_month_end() {
        let rec = Recurrence::monthly(31).unwrap();
        let it = item(utc(2026, 1, 31, 10, 0), UTC, TimeMode::Fixed, Some(rec));
        assert_eq!(
            next_occurrence(&it, utc(2026, 2, 1, 0, 0), UTC),
            Some(utc(2026, 2, 28, 10, 0))
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 2, 28, 10, 0), UTC),
            Some(utc(2026, 3, 31, 10, 0))
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 4, 1, 0, 0), UTC),
            Some(utc(2026, 4, 30, 10, 0))
        );
    }

    #[test]
    fn monthly_starting_after_day_moves_to_next_month() {
        let rec = Recurrence::monthly(15).unwrap();
        let it = item(utc(2026, 1, 20, 10, 0), UTC, TimeMode::Fixed, Some(rec));
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 1, 0, 0), UTC),
            Some(utc(2026, 2, 15, 10, 0))
        );
    }

    #[test]
    fn monthly_rejects_out_of_range_days() {
        assert!(Recurrence::monthly(0).is_err());
        assert!(Recurrence::monthly(32).is_err());
        assert!(Recurrence::monthly(1).is_ok());
    }

    #[test]
    fn yearly_feb_29_clamps_in_non_leap_years() {
        let rec = Recurrence::yearly(2, 29).unwrap();
        let it = item(utc(2028, 2, 29, 12, 0), UTC, TimeMode::Fixed, Some(rec));
        assert_eq!(
            next_occurrence(&it, utc(2028, 3, 1, 0, 0), UTC),
            Some(utc(2029, 2, 28, 12, 0))
        );
        assert_eq!(
            next_occurrence(&it, utc(2031, 3, 1, 0, 0), UTC),
            Some(utc(2032, 2, 29, 12, 0))
        );
    }

    #[test]
    fn yearly_rejects_impossible_dates() {
        assert!(Recurrence::yearly(13, 1).is_err());
        assert!(Recurrence::yearly(0, 1).is_err());
        assert!(Recurrence::yearly(4, 31).is_err());
        assert!(Recurrence::yearly(2, 30).is_err());
        assert!(Recurrence::yearly(2, 29).is_ok());
    }

    #[test]
    fn until_is_inclusive_and_stops_recurrence() {
        let rec = Recurrence::daily().with_until(utc(2026, 1, 12, 7, 0));
        let it = item(utc(2026, 1, 10, 7, 0), UTC, TimeMode::Fixed, Some(rec));
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 11, 7, 0), UTC),
            Some(utc(2026, 1, 12, 7, 0))
        );
        assert_eq!(next_occurrence(&it, utc(2026, 1, 12, 7, 0), UTC), None);
    }

    #[test]
    fn floating_keeps_wall_clock_time_in_current_zone() {
        // Authored at 08:00 Madrid; the user is now in New York (UTC-5).
        let it = item(
            utc(2026, 1, 10, 7, 0),
            Madrid,
            TimeMode::Floating,
            Some(Recurrence::daily()),
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 15, 0, 0), New_York),
            Some(utc(2026, 1, 15, 13, 0))
        );
    }

    #[test]
    fn fixed_keeps_original_instant_after_zone_change() {
        let it = item(
            utc(2026, 1, 10, 7, 0),
            Madrid,
            TimeMode::Fixed,
            Some(Recurrence::daily()),
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 1, 15, 0, 0), New_York),
            Some(utc(2026, 1, 15, 7, 0))
        );
    }

    #[test]
    fn dst_gap_shifts_forward() {
        // New York springs forward on 2026-03-08: 02:30 does not exist.
        // 02:30 EST on 2026-03-07 is 07:30Z.
        let it = item(
            utc(2026, 3, 7, 7, 30),
            New_York,
            TimeMode::Fixed,
            Some(Recurrence::daily()),
        );
        // The missing 02:30 is shifted forward by the gap: 03:30 EDT = 07:30Z.
        assert_eq!(
            next_occurrence(&it, utc(2026, 3, 7, 8, 0), UTC),
            Some(utc(2026, 3, 8, 7, 30))
        );
        // Next day is a normal 02:30 EDT = 06:30Z.
        assert_eq!(
            next_occurrence(&it, utc(2026, 3, 8, 7, 30), UTC),
            Some(utc(2026, 3, 9, 6, 30))
        );
    }

    #[test]
    fn dst_overlap_picks_earliest_instant() {
        // New York falls back on 2026-11-01: 01:30 happens twice; EDT (05:30Z) first.
        let it = item(
            utc(2026, 10, 31, 5, 30),
            New_York,
            TimeMode::Fixed,
            Some(Recurrence::daily()),
        );
        assert_eq!(
            next_occurrence(&it, utc(2026, 10, 31, 6, 0), UTC),
            Some(utc(2026, 11, 1, 5, 30))
        );
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn occurrence_date_is_the_wall_clock_date_where_the_occurrence_resolves() {
        // 23:30 in Madrid on Jan 10 is 22:30Z; in New York it is still 17:30 on Jan 10.
        let mut it = item(
            utc(2026, 1, 10, 22, 30),
            Madrid,
            TimeMode::Fixed,
            Some(Recurrence::daily()),
        );
        let at = next_occurrence(&it, utc(2026, 1, 11, 0, 0), New_York).unwrap();
        assert_eq!(at, utc(2026, 1, 11, 22, 30));
        assert_eq!(occurrence_date(&it, at, New_York), date(2026, 1, 11));

        // A floating occurrence keeps its date when seen from another zone,
        // although its instant moves: the Jan 10 one is 22:30Z from Madrid
        // and 04:30Z the next day from New York.
        it.time_mode = TimeMode::Floating;
        let in_madrid = next_occurrence(&it, utc(2026, 1, 10, 0, 0), Madrid).unwrap();
        let in_new_york = next_occurrence(&it, utc(2026, 1, 10, 0, 0), New_York).unwrap();
        assert_eq!(in_madrid, utc(2026, 1, 10, 22, 30));
        assert_eq!(in_new_york, utc(2026, 1, 11, 4, 30));
        assert_eq!(occurrence_date(&it, in_madrid, Madrid), date(2026, 1, 10));
        assert_eq!(
            occurrence_date(&it, in_new_york, New_York),
            date(2026, 1, 10)
        );
    }

    #[test]
    fn next_pending_occurrence_skips_done_dates() {
        let it = item(
            utc(2026, 1, 10, 7, 0),
            UTC,
            TimeMode::Fixed,
            Some(Recurrence::daily()),
        );
        let done = [date(2026, 1, 15), date(2026, 1, 16)];
        assert_eq!(
            next_pending_occurrence(&it, utc(2026, 1, 15, 0, 0), UTC, |d| done.contains(&d)),
            Some(utc(2026, 1, 17, 7, 0))
        );
        assert_eq!(
            next_pending_occurrence(&it, utc(2026, 1, 15, 0, 0), UTC, |_| false),
            Some(utc(2026, 1, 15, 7, 0))
        );
        // Every remaining occurrence done: nothing pending.
        let ended = item(
            utc(2026, 1, 10, 7, 0),
            UTC,
            TimeMode::Fixed,
            Some(Recurrence::daily().with_until(utc(2026, 1, 11, 7, 0))),
        );
        assert_eq!(
            next_pending_occurrence(&ended, utc(2026, 1, 9, 0, 0), UTC, |_| true),
            None
        );
    }

    #[test]
    fn to_rrule_encodes_presets() {
        assert_eq!(Recurrence::daily().to_rrule(), "FREQ=DAILY");
        assert_eq!(
            Recurrence::weekly([Weekday::Wed, Weekday::Mon])
                .unwrap()
                .to_rrule(),
            "FREQ=WEEKLY;BYDAY=MO,WE"
        );
        assert_eq!(
            Recurrence::monthly(15).unwrap().to_rrule(),
            "FREQ=MONTHLY;BYMONTHDAY=15"
        );
        // Clamping to month end is expressed with BYSETPOS=-1.
        assert_eq!(
            Recurrence::monthly(31).unwrap().to_rrule(),
            "FREQ=MONTHLY;BYMONTHDAY=28,29,30,31;BYSETPOS=-1"
        );
        assert_eq!(
            Recurrence::yearly(7, 4).unwrap().to_rrule(),
            "FREQ=YEARLY;BYMONTH=7;BYMONTHDAY=4"
        );
        assert_eq!(
            Recurrence::yearly(2, 29).unwrap().to_rrule(),
            "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=28,29;BYSETPOS=-1"
        );
        assert_eq!(
            Recurrence::daily()
                .with_until(utc(2026, 12, 31, 23, 59))
                .to_rrule(),
            "FREQ=DAILY;UNTIL=20261231T235900Z"
        );
    }
}
