// Occurrence math for the in-memory adapter only (browser mode and tests).
// In the Tauri app the Rust core (src-tauri/src/core/recurrence.rs) is the
// single source of truth and the UI asks it through commands. This
// simulation is kept in step with it by the shared golden vectors in
// fixtures/recurrence-cases.json (recurrenceGolden.test.ts here,
// src-tauri/src/commands/golden.rs there).

import { addDays, utcToWallClock, wallClockToUtc, weekdayOf } from "../time/zones";
import type { Recurrence, TimeMode } from "./types";

export interface Schedulable {
  localDate: string;
  localTime: string;
  timeZone: string;
  timeMode: TimeMode;
  recurrence?: Recurrence | null;
}

/** Upper bound on candidate dates examined; guards against unbounded loops. */
const MAX_CANDIDATES = 100_000;
/** Upper bound for occurrences of one item in a range query. */
const MAX_IN_RANGE = 500;

const wallClockMs = (date: string, time: string, zone: string) =>
  Date.parse(wallClockToUtc(date, time, zone));

const toIso = (ms: number) => new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");

/** `day` in the given month, clamped to the month's last day. */
function clamped(y: number, m: number, day: number): string {
  const last = new Date(Date.UTC(y, m, 0)).getUTCDate();
  return `${String(y).padStart(4, "0")}-${String(m).padStart(2, "0")}-${String(Math.min(day, last)).padStart(2, "0")}`;
}

/** Smallest candidate date on or after `from` for this recurrence. */
function candidateOnOrAfter(recurrence: Recurrence, from: string): string {
  const [y, m] = from.split("-").map(Number);
  switch (recurrence.frequency) {
    case "daily":
      return from;
    case "weekly": {
      for (let i = 0; i < 7; i++) {
        const date = addDays(from, i);
        if (recurrence.weekdays.includes(weekdayOf(date))) return date;
      }
      return addDays(from, 7);
    }
    case "monthly": {
      const here = clamped(y, m, recurrence.day);
      if (here >= from) return here;
      return m === 12 ? clamped(y + 1, 1, recurrence.day) : clamped(y, m + 1, recurrence.day);
    }
    case "yearly": {
      const here = clamped(y, recurrence.month, recurrence.day);
      return here >= from ? here : clamped(y + 1, recurrence.month, recurrence.day);
    }
  }
}

/**
 * First occurrence strictly after `after`, or null. Fixed items resolve their
 * wall-clock time in their own zone, floating items in `currentTz`.
 */
export function nextOccurrence(item: Schedulable, after: string, currentTz: string): string | null {
  const zone = item.timeMode === "fixed" ? item.timeZone : currentTz;
  const afterMs = Date.parse(after);
  const { recurrence } = item;
  if (!recurrence) {
    const at = wallClockMs(item.localDate, item.localTime, zone);
    return at > afterMs ? toIso(at) : null;
  }
  // The end date is inclusive: the last second of that day in the item's own zone.
  const untilMs = recurrence.until
    ? wallClockMs(addDays(recurrence.until, 1), "00:00", item.timeZone) - 1000
    : Infinity;
  // Start a day early in local terms so offset differences cannot skip a date.
  const afterLocal = addDays(utcToWallClock(after, zone).date, -1);
  let from = item.localDate > afterLocal ? item.localDate : afterLocal;
  for (let i = 0; i < MAX_CANDIDATES; i++) {
    const date = candidateOnOrAfter(recurrence, from);
    const at = wallClockMs(date, item.localTime, zone);
    if (at > untilMs) return null;
    if (at > afterMs) return toIso(at);
    from = addDays(date, 1);
  }
  return null;
}

/**
 * The calendar date that identifies an occurrence: its wall-clock date in the
 * zone it resolves in (own zone when fixed, `currentTz` when floating).
 */
export function occurrenceDate(item: Schedulable, at: string, currentTz: string): string {
  return utcToWallClock(at, item.timeMode === "fixed" ? item.timeZone : currentTz).date;
}

/** Like `nextOccurrence`, skipping occurrences whose date `isDone`. */
export function nextPendingOccurrence(
  item: Schedulable,
  after: string,
  currentTz: string,
  isDone: (date: string) => boolean,
): string | null {
  let from = after;
  for (let i = 0; i < MAX_CANDIDATES; i++) {
    const at = nextOccurrence(item, from, currentTz);
    if (!at || !isDone(occurrenceDate(item, at, currentTz))) return at;
    from = at;
  }
  return null;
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
  let after = toIso(Date.parse(from) - 1000);
  while (out.length < MAX_IN_RANGE) {
    const next = nextOccurrence(item, after, currentTz);
    if (!next || Date.parse(next) >= toMs) break;
    out.push(next);
    after = next;
  }
  return out;
}
