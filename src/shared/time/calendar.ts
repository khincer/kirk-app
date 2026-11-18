// Calendar helpers for the agenda and list views, built on the zone helpers
// that mirror the Rust occurrence math.

import { addDays, nextOccurrence, utcToWallClock, weekdayOf, type Schedulable } from "./zones";

const WEEK_INDEX = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
/** Guards against runaway loops on dense recurrences. */
const MAX_IN_RANGE = 500;

/** The seven dates (Sunday first) of the week that contains `date`. */
export function weekDates(date: string): string[] {
  const start = addDays(date, -WEEK_INDEX.indexOf(weekdayOf(date)));
  return Array.from({ length: 7 }, (_, i) => addDays(start, i));
}

/** Occurrences (RFC 3339 UTC) with `from <= at < to`, past ones included. */
export function occurrencesBetween(
  item: Schedulable,
  from: string,
  to: string,
  currentTz: string,
): string[] {
  const toMs = Date.parse(to);
  const out: string[] = [];
  // nextOccurrence is strictly "after", so start one second early.
  let after = new Date(Date.parse(from) - 1000).toISOString();
  while (out.length < MAX_IN_RANGE) {
    const next = nextOccurrence(item, after, currentTz);
    if (!next || Date.parse(next) >= toMs) break;
    out.push(next);
    after = next;
  }
  return out;
}

/** Days between two `YYYY-MM-DD` dates. */
function dayDiff(from: string, to: string): number {
  return Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);
}

/** "Today", "Tomorrow", "In 3 days", "Yesterday", "5 days ago". */
export function relativeDay(iso: string, zone: string, now: Date): string {
  const today = utcToWallClock(now.toISOString(), zone).date;
  const diff = dayDiff(today, utcToWallClock(iso, zone).date);
  if (diff === 0) return "Today";
  if (diff === 1) return "Tomorrow";
  if (diff === -1) return "Yesterday";
  return diff > 0 ? `In ${diff} days` : `${-diff} days ago`;
}

/** Today's date in `zone`, `YYYY-MM-DD`. */
export function todayIn(zone: string, now: Date): string {
  return utcToWallClock(now.toISOString(), zone).date;
}

/** Calendar date of an instant in `zone`. */
export function dateOf(iso: string, zone: string): string {
  return utcToWallClock(iso, zone).date;
}

/** Formats a plain `YYYY-MM-DD` date without shifting it through a zone. */
export function formatDate(date: string, options: Intl.DateTimeFormatOptions): string {
  return new Intl.DateTimeFormat("en-US", { ...options, timeZone: "UTC" }).format(
    new Date(`${date}T12:00:00Z`),
  );
}
