// Overview helpers: the week tile's per-day counts and the date tile's month label.

import type { Occurrence } from "../../shared/api/types";
import { dateOf, formatDate } from "../../shared/time/calendar";
import { addDays } from "../../shared/time/zones";

const MONTHS = ["一月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "十一月", "十二月"];

/** The month of a `YYYY-MM-DD` date in Japanese, e.g. "十一月" for November. */
export function japaneseMonth(date: string): string {
  return MONTHS[Number(date.slice(5, 7)) - 1];
}

/** `count` consecutive `YYYY-MM-DD` dates starting at `date`. */
export function nextDates(date: string, count: number): string[] {
  return Array.from({ length: count }, (_, i) => addDays(date, i));
}

export interface DayCount {
  date: string;
  /** Short English weekday, e.g. "Thu". */
  weekday: string;
  count: number;
  isToday: boolean;
}

/** Occurrences per day for the seven days from `today`, by calendar date in `zone`, done ones included. */
export function weekCounts(occurrences: Occurrence[], today: string, zone: string): DayCount[] {
  const perDay = new Map<string, number>();
  for (const o of occurrences) {
    const day = dateOf(o.at, zone);
    perDay.set(day, (perDay.get(day) ?? 0) + 1);
  }
  return nextDates(today, 7).map((date) => ({
    date,
    weekday: formatDate(date, { weekday: "short" }),
    count: perDay.get(date) ?? 0,
    isToday: date === today,
  }));
}
