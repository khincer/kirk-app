// Time zone and calendar-date helpers for display and editing, built on Intl.
// Occurrences come from the core (src-tauri/src/core/recurrence.rs); only the
// in-memory adapter simulates them (../api/inMemoryOccurrences.ts). Temporal
// would be the natural tool, but Node 24 (the test runtime) does not ship it yet.

import type { Weekday } from "../api/types";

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

