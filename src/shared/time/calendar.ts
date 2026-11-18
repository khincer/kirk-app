// Calendar helpers for the agenda and list views (display only; occurrences
// come from the core through `OrganizerApi.occurrencesInRange`).

import { addDays, utcToWallClock, weekdayOf } from "./zones";

const WEEK_INDEX = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/** The seven dates (Sunday first) of the week that contains `date`. */
export function weekDates(date: string): string[] {
  const start = addDays(date, -WEEK_INDEX.indexOf(weekdayOf(date)));
  return Array.from({ length: 7 }, (_, i) => addDays(start, i));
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
