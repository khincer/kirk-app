import type { Item, ItemInput, ItemKind, Recurrence, TimeMode, Weekday } from "../../../shared/api/types";
import { isValidZone, utcToWallClock, weekdayOf } from "../../../shared/time/zones";

export type RepeatPreset = "none" | "daily" | "weekly" | "monthly" | "yearly";

/** Editor form state; every input is kept as the string the control holds. */
export interface Draft {
  kind: ItemKind;
  title: string;
  notes: string;
  categoryId: string;
  date: string;
  time: string;
  timeMode: TimeMode;
  /** True once the user picked floating/fixed themselves; category changes stop overriding it. */
  timeModeChosen: boolean;
  zone: string;
  repeat: RepeatPreset;
  weekdays: Weekday[];
  monthDay: string;
  yearMonth: string;
  yearDay: string;
  until: string;
}

export type DraftField =
  | "title"
  | "date"
  | "time"
  | "zone"
  | "weekdays"
  | "monthDay"
  | "yearDay"
  | "until";

export type DraftErrors = Partial<Record<DraftField, string>>;

/** A new draft due at the next full hour in `zone`. */
export function newDraft(now: Date, zone: string): Draft {
  const nextHour = new Date(now.getTime() + 3_600_000);
  const { date, time } = utcToWallClock(nextHour.toISOString(), zone);
  return {
    kind: "reminder",
    title: "",
    notes: "",
    categoryId: "",
    date,
    time: `${time.slice(0, 2)}:00`,
    timeMode: "floating",
    timeModeChosen: false,
    zone,
    repeat: "none",
    weekdays: [weekdayOf(date)],
    monthDay: String(Number(date.slice(8, 10))),
    yearMonth: String(Number(date.slice(5, 7))),
    yearDay: String(Number(date.slice(8, 10))),
    until: "",
  };
}

/** Moves a fresh draft to `date`, keeping its repeat presets in step. */
export function withDate(draft: Draft, date: string): Draft {
  const day = String(Number(date.slice(8, 10)));
  return {
    ...draft,
    date,
    weekdays: [weekdayOf(date)],
    monthDay: day,
    yearMonth: String(Number(date.slice(5, 7))),
    yearDay: day,
  };
}

export function draftFromItem(item: Item, currentZone: string): Draft {
  const base = newDraft(new Date(item.startsAt), item.timeZone);
  const r = item.recurrence;
  return {
    ...base,
    kind: item.kind,
    title: item.title,
    notes: item.notes ?? "",
    categoryId: item.categoryId ?? "",
    date: item.localDate,
    time: item.localTime,
    timeMode: item.timeMode,
    timeModeChosen: true,
    zone: item.timeMode === "fixed" ? item.timeZone : currentZone,
    repeat: r ? r.frequency : "none",
    weekdays: r?.frequency === "weekly" ? r.weekdays : [weekdayOf(item.localDate)],
    monthDay: r?.frequency === "monthly" ? String(r.day) : base.monthDay,
    yearMonth: r?.frequency === "yearly" ? String(r.month) : base.yearMonth,
    yearDay: r?.frequency === "yearly" ? String(r.day) : base.yearDay,
    until: r?.until ?? "",
  };
}

function intIn(value: string, min: number, max: number): number | null {
  if (!/^\d+$/.test(value.trim())) return null;
  const n = Number(value);
  return n >= min && n <= max ? n : null;
}

function daysInMonth(month: number): number {
  // A leap year accepts Feb 29, matching the Rust validation.
  return new Date(Date.UTC(2000, month, 0)).getUTCDate();
}

export function validateDraft(draft: Draft): DraftErrors {
  const errors: DraftErrors = {};
  if (!draft.title.trim()) errors.title = "Add a title.";
  if (!draft.date) errors.date = "Pick a date.";
  if (!draft.time) errors.time = "Pick a time.";
  if (draft.timeMode === "fixed" && !isValidZone(draft.zone)) {
    errors.zone = "Pick a time zone from the list, for example Europe/Madrid.";
  }
  if (draft.repeat === "weekly" && draft.weekdays.length === 0) {
    errors.weekdays = "Pick at least one day.";
  }
  if (draft.repeat === "monthly" && intIn(draft.monthDay, 1, 31) === null) {
    errors.monthDay = "Enter a day from 1 to 31.";
  }
  if (draft.repeat === "yearly") {
    const month = intIn(draft.yearMonth, 1, 12) ?? 1;
    if (intIn(draft.yearDay, 1, daysInMonth(month)) === null) {
      errors.yearDay = `Enter a day from 1 to ${daysInMonth(month)}.`;
    }
  }
  if (draft.repeat !== "none" && draft.until && draft.date && draft.until < draft.date) {
    errors.until = "The end date must be on or after the start date.";
  }
  return errors;
}

function recurrenceOf(draft: Draft): Recurrence | null {
  const until = draft.until || null;
  switch (draft.repeat) {
    case "none":
      return null;
    case "daily":
      return { frequency: "daily", until };
    case "weekly":
      return { frequency: "weekly", weekdays: draft.weekdays, until };
    case "monthly":
      return { frequency: "monthly", day: Number(draft.monthDay), until };
    case "yearly":
      return { frequency: "yearly", month: Number(draft.yearMonth), day: Number(draft.yearDay), until };
  }
}

/** Command input for the draft. Floating items are authored in the current zone. */
export function draftToInput(draft: Draft, currentZone: string): ItemInput {
  return {
    kind: draft.kind,
    title: draft.title.trim(),
    notes: draft.notes.trim() || null,
    categoryId: draft.categoryId || null,
    localDate: draft.date,
    localTime: draft.time,
    timeZone: draft.timeMode === "fixed" ? draft.zone : currentZone,
    timeMode: draft.timeMode,
    recurrence: recurrenceOf(draft),
  };
}

/** Input for the occurrence preview, or null while the schedule is incomplete. */
export function previewInput(draft: Draft, currentZone: string): ItemInput | null {
  const { title: _title, ...scheduleErrors } = validateDraft(draft);
  if (Object.keys(scheduleErrors).length > 0) return null;
  return draftToInput(draft, currentZone);
}
