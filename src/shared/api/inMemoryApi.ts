// In-memory adapter: lets the UI run in a plain browser (`pnpm dev`) and in
// tests. It mirrors the rules of the Rust command layer
// (src-tauri/src/commands/service.rs); it does not persist or sync anything.

import {
  ApiError,
  type Category,
  type CategoryInput,
  type Conflict,
  type ConflictKeep,
  type ConflictSide,
  type Item,
  type ItemFilter,
  type ItemInput,
  type ListQuery,
  type OccurrencesQuery,
  type OrganizerApi,
  type Recurrence,
} from "./types";
import {
  addDays,
  formatInstant,
  isValidZone,
  nextOccurrence,
  utcToWallClock,
  wallClockToUtc,
} from "../time/zones";

type StoredItem = Omit<Item, "startsAt" | "dueAt"> & { deleted: boolean };

interface StoredConflict {
  conflict: Conflict;
  /** Applies the chosen side to the record. */
  apply: (keep: ConflictKeep) => void;
}

export interface InMemoryState {
  categories: Category[];
  items: StoredItem[];
  conflicts: StoredConflict[];
}

export interface InMemoryOptions {
  now?: () => Date;
  currentZone?: () => string;
  /** Builds the initial data; defaults to an empty store. */
  seed?: (ctx: SeedContext) => InMemoryState;
}

export interface SeedContext {
  /** Today's date in the current zone, `YYYY-MM-DD`. */
  today: string;
  zone: string;
  newId: () => string;
}

const UPCOMING_DAYS = 7;
const MAX_PREVIEW = 20;

function newId(): string {
  return crypto.randomUUID();
}

function invalid(message: string): never {
  throw new ApiError("invalid_input", message);
}

function validation(message: string): never {
  throw new ApiError("validation", message);
}

function checkRecurrence(recurrence: Recurrence | null | undefined): void {
  if (!recurrence) return;
  switch (recurrence.frequency) {
    case "weekly":
      if (recurrence.weekdays.length === 0) {
        validation("invalid recurrence: weekly recurrence needs at least one weekday");
      }
      break;
    case "monthly":
      if (!(recurrence.day >= 1 && recurrence.day <= 31)) {
        validation("invalid recurrence: monthly day must be within 1..=31");
      }
      break;
    case "yearly": {
      const probe = new Date(Date.UTC(2000, recurrence.month - 1, recurrence.day));
      if (probe.getUTCMonth() !== recurrence.month - 1 || probe.getUTCDate() !== recurrence.day) {
        validation("invalid recurrence: yearly month/day is not a calendar date");
      }
      break;
    }
  }
  if (recurrence.until && !isDate(recurrence.until)) invalid(`invalid date: ${recurrence.until}`);
}

function isDate(s: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(s)) return false;
  const [y, m, d] = s.split("-").map(Number);
  const t = new Date(Date.UTC(y, m - 1, d));
  return t.getUTCFullYear() === y && t.getUTCMonth() === m - 1 && t.getUTCDate() === d;
}

function isTime(s: string): boolean {
  const match = /^(\d{2}):(\d{2})$/.exec(s);
  return !!match && Number(match[1]) < 24 && Number(match[2]) < 60;
}

export function createInMemoryApi(options: InMemoryOptions = {}): OrganizerApi {
  const now = options.now ?? (() => new Date());
  const zone = options.currentZone ?? (() => Intl.DateTimeFormat().resolvedOptions().timeZone);
  const state: InMemoryState = options.seed
    ? options.seed({ today: utcToWallClock(now().toISOString(), zone()).date, zone: zone(), newId })
    : { categories: [], items: [], conflicts: [] };

  const nowIso = () => now().toISOString();

  function dueAt(item: StoredItem): string | null {
    const after = item.recurrence ? nowIso() : "0001-01-01T00:00:00Z";
    return nextOccurrence(item, after, zone());
  }

  function toDto(item: StoredItem): Item {
    const { deleted: _deleted, ...rest } = item;
    return {
      ...rest,
      startsAt: wallClockToUtc(item.localDate, item.localTime, item.timeZone),
      dueAt: dueAt(item),
    };
  }

  function liveItem(id: string): StoredItem {
    const item = state.items.find((i) => i.id === id && !i.deleted);
    if (!item) throw new ApiError("not_found", `item not found: ${id}`);
    return item;
  }

  function liveCategory(id: string): Category {
    const category = state.categories.find((c) => c.id === id);
    if (!category) throw new ApiError("not_found", `category not found: ${id}`);
    return category;
  }

  /** Parses and checks an editor input; the title is checked separately. */
  function fromInput(id: string, input: ItemInput): StoredItem {
    if (!isValidZone(input.timeZone)) invalid(`unknown time zone: ${input.timeZone}`);
    if (!isDate(input.localDate)) invalid(`invalid date: ${input.localDate}`);
    if (!isTime(input.localTime)) invalid(`invalid time: ${input.localTime}`);
    checkRecurrence(input.recurrence);
    const notes = input.notes?.trim();
    return {
      id,
      kind: input.kind,
      title: input.title.trim(),
      notes: notes ? notes : null,
      categoryId: input.categoryId ?? null,
      localDate: input.localDate,
      localTime: input.localTime,
      timeZone: input.timeZone,
      timeMode: input.timeMode,
      recurrence: input.recurrence ?? null,
      completed: false,
      deleted: false,
    };
  }

  function checkTitle(item: StoredItem) {
    if (!item.title) validation("title must not be empty");
  }

  function checkCategory(id: string | null) {
    if (id && !state.categories.some((c) => c.id === id)) invalid(`unknown category: ${id}`);
  }

  function matches(filter: ItemFilter, item: StoredItem, due: string | null): boolean {
    if (filter === "all") return true;
    if (filter === "completed") return item.completed;
    if (item.completed || !due) return false;
    const today = utcToWallClock(nowIso(), zone()).date;
    const tomorrowStart = wallClockToUtc(addDays(today, 1), "00:00", zone());
    const windowEnd = wallClockToUtc(addDays(today, 1 + UPCOMING_DAYS), "00:00", zone());
    const dueMs = Date.parse(due);
    const nowMs = now().getTime();
    switch (filter) {
      case "overdue":
        return dueMs < nowMs;
      case "today":
        return dueMs >= nowMs && dueMs < Date.parse(tomorrowStart);
      case "upcoming":
        return dueMs >= Date.parse(tomorrowStart) && dueMs < Date.parse(windowEnd);
    }
  }

  const api: OrganizerApi = {
    async listItems({ filter, categoryId }: ListQuery) {
      return state.items
        .filter((i) => !i.deleted && (!categoryId || i.categoryId === categoryId))
        .map((item) => ({ item, dto: toDto(item) }))
        .filter(({ item, dto }) => matches(filter, item, dto.dueAt))
        .map(({ dto }) => dto)
        .sort((a, b) => {
          if (a.dueAt === b.dueAt) return a.title.localeCompare(b.title);
          if (!a.dueAt) return 1;
          if (!b.dueAt) return -1;
          return a.dueAt < b.dueAt ? -1 : 1;
        });
    },

    async getItem(id) {
      return toDto(liveItem(id));
    },

    async createItem(input) {
      const item = fromInput(newId(), input);
      checkTitle(item);
      checkCategory(item.categoryId);
      state.items.push(item);
      return toDto(item);
    },

    async updateItem(id, input) {
      const existing = liveItem(id);
      const item = fromInput(id, input);
      checkTitle(item);
      if (item.categoryId !== existing.categoryId) checkCategory(item.categoryId);
      Object.assign(existing, { ...item, completed: existing.completed });
      return toDto(existing);
    },

    async setCompleted(id, completed) {
      const item = liveItem(id);
      item.completed = completed;
      return toDto(item);
    },

    async deleteItem(id) {
      liveItem(id).deleted = true;
    },

    async nextOccurrences(query: OccurrencesQuery) {
      const item = "draft" in query ? fromInput("draft", query.draft) : liveItem(query.itemId);
      const out: string[] = [];
      let after = nowIso();
      while (out.length < Math.min(query.count, MAX_PREVIEW)) {
        const next = nextOccurrence(item, after, zone());
        if (!next) break;
        out.push(next);
        after = next;
      }
      return out;
    },

    async listCategories() {
      return [...state.categories].sort((a, b) => a.name.localeCompare(b.name));
    },

    async createCategory(input: CategoryInput) {
      const name = input.name.trim();
      if (!name) validation("category name must not be empty");
      const category = { id: newId(), name, defaultTimeMode: input.defaultTimeMode };
      state.categories.push(category);
      return { ...category };
    },

    async updateCategory(id, input) {
      const category = liveCategory(id);
      const name = input.name.trim();
      if (!name) validation("category name must not be empty");
      Object.assign(category, { name, defaultTimeMode: input.defaultTimeMode });
      return { ...category };
    },

    async deleteCategory(id) {
      liveCategory(id);
      state.categories = state.categories.filter((c) => c.id !== id);
    },

    async listConflicts() {
      return state.conflicts.map((c) => ({ ...c.conflict }));
    },

    async resolveConflict(id, keep) {
      const index = state.conflicts.findIndex((c) => c.conflict.id === id);
      if (index < 0) throw new ApiError("not_found", `conflict not found: ${id}`);
      state.conflicts[index].apply(keep);
      state.conflicts.splice(index, 1);
    },
  };
  return api;
}

// ----- seed data -----

/** Builds a field conflict on an item whose value is a plain string field. */
export function itemTextConflict(
  id: number,
  item: StoredItem,
  field: "title" | "notes",
  remoteValue: string,
): StoredConflict {
  const local = item[field] ?? "";
  return {
    conflict: {
      id,
      recordType: "item",
      recordId: item.id,
      recordTitle: item.title,
      fieldLabel: field === "title" ? "Title" : "Notes",
      localValue: local || "No notes",
      remoteValue,
      resolvable: true,
      kind: "field",
      deletedOn: null,
    },
    apply: (keep) => {
      if (keep === "remote") item[field] = remoteValue;
    },
  };
}

/** Builds a conflict on an item's first date: this device and the other device disagree. */
export function itemDateConflict(
  id: number,
  item: StoredItem,
  remote: { localDate: string; localTime: string },
  zone: string,
): StoredConflict {
  const describe = (date: string, time: string) =>
    formatInstant(wallClockToUtc(date, time, item.timeZone), zone);
  return {
    conflict: {
      id,
      recordType: "item",
      recordId: item.id,
      recordTitle: item.title,
      fieldLabel: "Date and time",
      localValue: describe(item.localDate, item.localTime),
      remoteValue: describe(remote.localDate, remote.localTime),
      resolvable: true,
      kind: "field",
      deletedOn: null,
    },
    apply: (keep) => {
      if (keep === "remote") Object.assign(item, remote);
    },
  };
}

/** Builds a delete-vs-edit conflict: `deletedOn` deleted the item, the other side edited it. */
export function itemDeleteConflict(
  id: number,
  item: StoredItem,
  deletedOn: ConflictSide,
  editedFields: string[],
): StoredConflict {
  const edited = `Edited: ${editedFields.join(", ")}`;
  return {
    conflict: {
      id,
      recordType: "item",
      recordId: item.id,
      recordTitle: item.title,
      fieldLabel: "Deletion",
      localValue: deletedOn === "local" ? "Deleted" : edited,
      remoteValue: deletedOn === "remote" ? "Deleted" : edited,
      resolvable: true,
      kind: "deleteVsEdit",
      deletedOn,
    },
    apply: (keep) => {
      if (keep === deletedOn) item.deleted = true;
    },
  };
}

/** Default categories, matching the Rust seed (src-tauri/src/commands/seed.rs). */
export function defaultCategories(): Category[] {
  return [
    { id: "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e01", name: "Payments", defaultTimeMode: "floating" },
    { id: "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e02", name: "Birthdays", defaultTimeMode: "floating" },
    { id: "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e03", name: "Medical", defaultTimeMode: "fixed" },
    { id: "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e04", name: "Job applications", defaultTimeMode: "fixed" },
    { id: "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e05", name: "Email follow-ups", defaultTimeMode: "floating" },
  ];
}

/** Sample data for running the UI in a browser, dated relative to today. */
export function demoSeed({ today, zone, newId: id }: SeedContext): InMemoryState {
  const categories = defaultCategories();
  const cat = (name: string) => categories.find((c) => c.name === name)!.id;
  const item = (
    title: string,
    dayOffset: number,
    time: string,
    extra: Partial<StoredItem> = {},
  ): StoredItem => ({
    id: id(),
    kind: "reminder",
    title,
    notes: null,
    categoryId: null,
    localDate: addDays(today, dayOffset),
    localTime: time,
    timeZone: zone,
    timeMode: "floating",
    recurrence: null,
    completed: false,
    deleted: false,
    ...extra,
  });
  const dentist = item("Dentist appointment", 1, "10:30", {
    kind: "event",
    categoryId: cat("Medical"),
    timeMode: "fixed",
    notes: "Bring the insurance card",
  });
  const electricity = item("Pay the electricity bill", 0, "09:00", {
    categoryId: cat("Payments"),
  });
  const followUp = item("Follow up on the backend role application", 3, "10:00", {
    categoryId: cat("Job applications"),
    timeMode: "fixed",
  });
  const items: StoredItem[] = [
    electricity,
    item("Reply to the landlord about the lease", -1, "18:00", {
      categoryId: cat("Email follow-ups"),
    }),
    item("Pick up the prescription", 0, "16:30", { categoryId: cat("Medical") }),
    item("Take vitamin D", -30, "21:00", { recurrence: { frequency: "daily" } }),
    item("Water the plants", 0, "08:30", { completed: true }),
    dentist,
    followUp,
    item("Transfer the rent", -60, "08:00", {
      categoryId: cat("Payments"),
      recurrence: { frequency: "monthly", day: 31 },
    }),
    item("Gym", -14, "07:00", {
      recurrence: { frequency: "weekly", weekdays: ["mon", "wed", "fri"] },
    }),
    item("Sister's birthday", 0, "09:00", {
      categoryId: cat("Birthdays"),
      localDate: "2024-02-29",
      recurrence: { frequency: "yearly", month: 2, day: 29 },
    }),
    item("Send the tax form", -3, "12:00", { completed: true }),
  ];
  return {
    categories,
    items,
    conflicts: [
      itemTextConflict(1, dentist, "notes", "Bring the insurance card and the X-rays"),
      itemDateConflict(2, electricity, { localDate: addDays(today, 2), localTime: "09:00" }, zone),
      itemDeleteConflict(3, followUp, "remote", ["Notes"]),
    ],
  };
}
