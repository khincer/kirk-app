// Time zone helpers built on Intl. The real occurrence math lives in Rust;
// `nextOccurrence` mirrors it so the in-memory adapter behaves the same in a
// plain browser and in tests. Temporal would be the natural tool, but Node 24
// (the test runtime) does not ship it yet.

import type { Recurrence, TimeMode, Weekday } from "../api/types";

export function currentZone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
}

let zoneCache: string[] | null = null;

/** Every IANA zone the runtime knows, sorted. */
export function listZones(): string[] {
  if (!zoneCache) {
    const intl = Intl as unknown as { supportedValuesOf?: (key: string) => string[] };
    const zones = intl.supportedValuesOf?.("timeZone") ?? [];
    zoneCache = Array.from(new Set([...zones, "UTC"])).sort();
  }
  return zoneCache;
}

export function isValidZone(zone: string): boolean {
  if (!zone) return false;
  try {
    new Intl.DateTimeFormat("en", { timeZone: zone });
    return true;
  } catch {
    return false;
  }
}

/** Formats an instant for display in `zone`, e.g. "Thu 20 Nov, 09:30". */
export function formatInstant(iso: string, zone: string): string {
  return new Intl.DateTimeFormat(undefined, {
    weekday: "short",
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
    timeZone: zone,
  }).format(new Date(iso));
}

/** Time of day only, e.g. "09:30". */
export function formatTime(iso: string, zone: string): string {
  return new Intl.DateTimeFormat(undefined, {
    hour: "2-digit",
    minute: "2-digit",
    timeZone: zone,
  }).format(new Date(iso));
}

// ----- wall clock <-> UTC -----

const partsFormatters = new Map<string, Intl.DateTimeFormat>();

function partsFormatter(zone: string): Intl.DateTimeFormat {
  let f = partsFormatters.get(zone);
  if (!f) {
    f = new Intl.DateTimeFormat("en-US", {
      timeZone: zone,
      hourCycle: "h23",
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
    partsFormatters.set(zone, f);
  }
  return f;
}

function wallParts(ms: number, zone: string): Record<string, number> {
  const out: Record<string, number> = {};
  for (const p of partsFormatter(zone).formatToParts(new Date(ms))) {
    if (p.type !== "literal") out[p.type] = Number(p.value);
  }
  return out;
}

/** UTC offset of `zone` at instant `ms`, in milliseconds. */
function offsetAt(ms: number, zone: string): number {
  const p = wallParts(ms, zone);
  return Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second) - Math.floor(ms / 1000) * 1000;
}

function toIso(ms: number): string {
  return new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
}

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * Resolves a wall-clock date and time in `zone` to an RFC 3339 UTC instant.
 * A time skipped by a DST gap moves forward by the gap length.
 */
export function wallClockToUtc(date: string, time: string, zone: string): string {
  return toIso(wallClockMs(date, time, zone));
}

function wallClockMs(date: string, time: string, zone: string): number {
  const [y, m, d] = date.split("-").map(Number);
  const [h, mi] = time.split(":").map(Number);
  const wall = Date.UTC(y, m - 1, d, h, mi);
  const first = offsetAt(wall, zone);
  const guess = wall - first;
  const second = offsetAt(guess, zone);
  if (second === first) return guess;
  const retry = wall - second;
  // In a DST gap neither offset round-trips; keep the earlier-offset reading.
  return offsetAt(retry, zone) === second ? retry : guess;
}

export function utcToWallClock(iso: string, zone: string): { date: string; time: string } {
  const p = wallParts(Date.parse(iso), zone);
  return {
    date: `${p.year}-${pad(p.month)}-${pad(p.day)}`,
    time: `${pad(p.hour)}:${pad(p.minute)}`,
  };
}

// ----- plain dates -----

interface PlainDate {
  y: number;
  m: number;
  d: number;
}

function parseDate(s: string): PlainDate {
  const [y, m, d] = s.split("-").map(Number);
  return { y, m, d };
}

function formatDate({ y, m, d }: PlainDate): string {
  return `${String(y).padStart(4, "0")}-${pad(m)}-${pad(d)}`;
}

export function addDays(date: string, days: number): string {
  const { y, m, d } = parseDate(date);
  const t = new Date(Date.UTC(y, m - 1, d + days));
  return formatDate({ y: t.getUTCFullYear(), m: t.getUTCMonth() + 1, d: t.getUTCDate() });
}

const WEEKDAY_BY_INDEX: Weekday[] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

export function weekdayOf(date: string): Weekday {
  const { y, m, d } = parseDate(date);
  return WEEKDAY_BY_INDEX[new Date(Date.UTC(y, m - 1, d)).getUTCDay()];
}

/** `day` in the given month, clamped to the month's last day. */
function clamped(y: number, m: number, day: number): string {
  const last = new Date(Date.UTC(y, m, 0)).getUTCDate();
  return formatDate({ y, m, d: Math.min(day, last) });
}

function candidateOnOrAfter(recurrence: Recurrence, from: string): string {
  const { y, m } = parseDate(from);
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

export interface Schedulable {
  localDate: string;
  localTime: string;
  timeZone: string;
  timeMode: TimeMode;
  recurrence?: Recurrence | null;
}

const MAX_CANDIDATES = 100_000;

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
  const untilMs = recurrence.until
    ? wallClockMs(addDays(recurrence.until, 1), "00:00", item.timeZone) - 1000
    : Infinity;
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
