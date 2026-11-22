// In-memory adapter: lets the UI run in a plain browser (`pnpm dev`) and in
// tests. It mirrors the rules of the Rust command layer
// (src-tauri/src/commands/service.rs); it does not persist anything, and
// sign-in and sync are simulated (any email, a password of 8+ characters).

import {
  ApiError,
  type Capabilities,
  type Category,
  type Checklist,
  type ChecklistEntry,
  type ChecklistKind,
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
  type Session,
  type SignOutMode,
  type SyncStatus,
  type NotificationState,
  type NotificationStatus,
  type GitHubData,
  type GitHubPullRequest,
  type GitHubRepo,
  type GitHubStatus,
} from "./types";
import { addDays, formatInstant, isValidZone, utcToWallClock, wallClockToUtc } from "../time/zones";
import {
  nextOccurrence,
  nextPendingOccurrence,
  occurrenceDate,
  occurrencesBetween,
} from "./inMemoryOccurrences";

type StoredItem = Omit<Item, "startsAt" | "dueAt"> & { deleted: boolean };

interface StoredConflict {
  conflict: Conflict;
  /** Applies the chosen side to the record. */
  apply: (keep: ConflictKeep) => void;
}

/** A stored list; its position is its index in `InMemoryState.checklists`. */
export interface StoredChecklist {
  id: string;
  kind: ChecklistKind;
  name: string;
}

/** A stored entry; its position is its index among the entries of its list. */
export interface StoredEntry {
  id: string;
  checklistId: string;
  text: string;
  done: boolean;
}

/** Same id as the Rust core's `NEEDS_LIST_ID`. */
export const NEEDS_LIST_ID = "6e656564-7300-4000-8000-000000000001";

export interface InMemoryState {
  categories: Category[];
  /** Absent means none yet; the needs list is added on creation. */
  checklists?: StoredChecklist[];
  entries?: StoredEntry[];
  items: StoredItem[];
  conflicts: StoredConflict[];
}

export interface InMemoryOptions {
  now?: () => Date;
  currentZone?: () => string;
  /** Builds the initial data; defaults to an empty store. */
  seed?: (ctx: SeedContext) => InMemoryState;
  /** Starts signed in as this email (default `you@example.com`); `null` starts signed out. */
  signedInAs?: string | null;
  /** `false` simulates a build without Supabase settings. */
  configured?: boolean;
  /** Shared and mutable: set `online` to `false` to simulate losing the connection. */
  network?: { online: boolean };
  /** Simulated sync this long after a change; `null` turns it off. Default 2000 ms. */
  autoSyncMs?: number | null;
  /**
   * Simulated reminder scheduler: its state (default `running`) and the
   * "start at login" setting (default off). `nextAt` is computed from the
   * items and published after every change, like the Rust scheduler does.
   */
  reminders?: { state?: NotificationState; autostart?: boolean };
  /** Simulated platform; defaults to the Windows desktop build. */
  capabilities?: Capabilities;
  /** Simulates a project with email confirmation: new accounts must confirm before signing in. */
  emailConfirmation?: boolean;
  /**
   * Simulated GitHub. `configured` (default true) mirrors a build with a
   * GitHub App client id; `connected` starts connected with sample data.
   * After connecting, the sample code counts as entered `authorizeAfterMs`
   * later (default 4000 ms); `null` waits for `simulateGitHubAuthorized()`.
   * Refreshing while `network.online` is false keeps the data and marks it stale.
   */
  github?: { configured?: boolean; connected?: boolean; authorizeAfterMs?: number | null };
  /** Opens external links; defaults to a new browser tab. */
  openUrl?: (url: string) => void;
}

/** The in-memory adapter plus hooks for driving its simulations. */
export type InMemoryApi = OrganizerApi & {
  /** Completes a pending simulated GitHub sign-in as if the code was entered. */
  simulateGitHubAuthorized(): void;
};

/** The code the simulated GitHub sign-in shows. */
export const SAMPLE_GITHUB_CODE = "WDJB-MJHT";
export const SAMPLE_GITHUB_LOGIN = "you-on-github";

/** Minimum password length the simulated sign-in accepts. */
export const SAMPLE_PASSWORD_MIN = 8;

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

export function createInMemoryApi(options: InMemoryOptions = {}): InMemoryApi {
  const now = options.now ?? (() => new Date());
  const zone = options.currentZone ?? (() => Intl.DateTimeFormat().resolvedOptions().timeZone);
  const state: InMemoryState = options.seed
    ? options.seed({ today: utcToWallClock(now().toISOString(), zone()).date, zone: zone(), newId })
    : { categories: [], items: [], conflicts: [] };

  const nowIso = () => now().toISOString();

  // ----- checklists: array order is the display order -----
  function ensureNeedsList() {
    state.checklists ??= [];
    state.entries ??= [];
    if (!state.checklists.some((l) => l.id === NEEDS_LIST_ID)) {
      state.checklists.unshift({ id: NEEDS_LIST_ID, kind: "needs", name: "Needs" });
    }
  }
  ensureNeedsList();
  const lists = () => state.checklists!;
  const allEntries = () => state.entries!;
  const pos = (index: number) => String(index).padStart(6, "0");

  function listDto(list: StoredChecklist): Checklist {
    return {
      ...list,
      position: pos(lists().indexOf(list)),
      openCount: allEntries().filter((e) => e.checklistId === list.id && !e.done).length,
    };
  }

  function entriesOf(checklistId: string): StoredEntry[] {
    return allEntries().filter((e) => e.checklistId === checklistId);
  }

  function entryDto(entry: StoredEntry): ChecklistEntry {
    return { ...entry, position: pos(entriesOf(entry.checklistId).indexOf(entry)) };
  }

  function liveList(id: string): StoredChecklist {
    const list = lists().find((l) => l.id === id);
    if (!list) throw new ApiError("not_found", `checklist not found: ${id}`);
    return list;
  }

  function liveEntry(id: string): StoredEntry {
    const entry = allEntries().find((e) => e.id === id);
    if (!entry) throw new ApiError("not_found", `checklist entry not found: ${id}`);
    return entry;
  }

  function shopList(id: string): StoredChecklist {
    const list = liveList(id);
    if (list.kind === "needs") validation("the needs list cannot be renamed, deleted or reordered");
    return list;
  }

  function nonBlank(value: string, what: string): string {
    const trimmed = value.trim();
    if (!trimmed) validation(`${what} must not be empty`);
    return trimmed;
  }

  /** Moves `item` right after `afterId` (or first when null) within `group`. */
  function moveWithin<T extends { id: string }>(all: T[], group: T[], item: T, afterId: string | null) {
    if (afterId !== null && (afterId === item.id || !group.some((g) => g.id === afterId))) {
      throw new ApiError("not_found", `reorder anchor not found: ${afterId}`);
    }
    all.splice(all.indexOf(item), 1);
    if (afterId === null) {
      const first = group.find((g) => g.id !== item.id);
      all.splice(first ? all.indexOf(first) : all.length, 0, item);
    } else {
      all.splice(all.findIndex((g) => g.id === afterId) + 1, 0, item);
    }
  }
  /** Occurrences of repeating items marked done, as `itemId/YYYY-MM-DD`. */
  const done = new Set<string>();
  const doneKey = (item: StoredItem, at: string) => `${item.id}/${occurrenceDate(item, at, zone())}`;
  const isDone = (item: StoredItem) => (date: string) => done.has(`${item.id}/${date}`);

  // ----- simulated account and sync -----
  const configured = options.configured ?? true;
  const network = options.network ?? { online: true };
  const autoSyncMs = options.autoSyncMs === undefined ? 2000 : options.autoSyncMs;
  const initialEmail = options.signedInAs === undefined ? "you@example.com" : options.signedInAs;
  let email: string | null = configured ? initialEmail : null;
  /** Account whose data the state holds (survives a session that expired). */
  let owner: string | null = email;
  const accounts = new Set<string>(email ? [email] : []);
  /** Accounts created on a project with email confirmation, not confirmed yet. */
  const unconfirmed = new Set<string>();
  const pending = new Set<string>();
  const listeners = new Set<(status: SyncStatus) => void>();
  let autoSync: ReturnType<typeof setTimeout> | undefined;
  let status: SyncStatus = {
    state: !configured ? "not_configured" : email ? "idle" : "signed_out",
    lastSyncedAt: email ? nowIso() : null,
    pendingCount: 0,
    conflictCount: state.conflicts.length,
  };

  function publish(next: Partial<SyncStatus>) {
    status = {
      ...status,
      message: undefined,
      ...next,
      pendingCount: pending.size,
      conflictCount: state.conflicts.length,
    };
    const snapshot = { ...status };
    listeners.forEach((listener) => listener(snapshot));
  }

  // ----- simulated reminder scheduler -----
  const reminderState: NotificationState = options.reminders?.state ?? "running";
  let autostart = options.reminders?.autostart ?? false;
  const reminderListeners = new Set<(status: NotificationStatus) => void>();

  function reminderStatus(): NotificationStatus {
    const nextAt =
      state.items
        .filter((i) => !i.deleted && !i.completed)
        .map((i) => nextPendingOccurrence(i, nowIso(), zone(), isDone(i)))
        .filter((at): at is string => at !== null)
        .sort()[0] ?? null;
    return { state: reminderState, nextAt };
  }

  function publishReminders() {
    const snapshot = reminderStatus();
    reminderListeners.forEach((listener) => listener(snapshot));
  }

  /** Records a local change, like the outbox does, and schedules a sync. */
  function touched(id: string) {
    publishReminders();
    if (!email) return;
    pending.add(id);
    publish({});
    if (autoSyncMs !== null) {
      clearTimeout(autoSync);
      autoSync = setTimeout(() => void runSync(), autoSyncMs);
    }
  }

  async function runSync(): Promise<SyncStatus> {
    if (!email) {
      publish({ state: configured ? "signed_out" : "not_configured" });
      return { ...status };
    }
    publish({ state: "syncing" });
    await Promise.resolve();
    if (!network.online) {
      publish({ state: "offline" });
    } else {
      pending.clear();
      publish({ state: "idle", lastSyncedAt: nowIso() });
    }
    return { ...status };
  }

  function wipe() {
    state.items = [];
    state.categories = [];
    state.checklists = [];
    state.entries = [];
    ensureNeedsList();
    state.conflicts = [];
    done.clear();
    pending.clear();
    owner = null;
  }

  function session(): Session {
    if (!configured) return { state: "not_configured", email: null, expired: false };
    return email
      ? { state: "signed_in", email, expired: false }
      : { state: "signed_out", email: null, expired: false };
  }

  async function startSession(address: string, password: string, create: boolean) {
    if (!configured) throw new ApiError("not_configured", "sync is not configured in this build");
    if (!network.online) throw new ApiError("offline", "network error: connection refused");
    const normalized = address.trim().toLowerCase();
    if (create && accounts.has(normalized)) {
      throw new ApiError("account_exists", "User already registered");
    }
    if (password.length < SAMPLE_PASSWORD_MIN) {
      if (create) throw new ApiError("weak_password", "Password should be at least 8 characters.");
      throw new ApiError("invalid_credentials", "Invalid login credentials");
    }
    if (create && options.emailConfirmation) {
      accounts.add(normalized);
      unconfirmed.add(normalized);
      throw new ApiError("email_not_confirmed", "confirm your email address, then sign in");
    }
    if (unconfirmed.has(normalized)) {
      throw new ApiError("email_not_confirmed", "Email not confirmed");
    }
    accounts.add(normalized);
    // Per-user isolation: another account's data never stays on the device.
    if (owner && owner !== normalized) wipe();
    owner = normalized;
    email = normalized;
    // The first sync of an empty device brings the account's categories.
    if (state.categories.length === 0) state.categories = defaultCategories();
    publish({ state: "idle", lastSyncedAt: nowIso() });
    return session();
  }

  function dueAt(item: StoredItem): string | null {
    if (!item.recurrence) return nextOccurrence(item, "0001-01-01T00:00:00Z", zone());
    return nextPendingOccurrence(item, nowIso(), zone(), isDone(item));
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

  // ----- simulated GitHub -----
  const githubConfigured = options.github?.configured ?? true;
  const authorizeAfterMs =
    options.github?.authorizeAfterMs === undefined ? 4000 : options.github.authorizeAfterMs;
  const openUrl =
    options.openUrl ??
    ((url: string) => {
      window.open(url, "_blank", "noopener,noreferrer");
    });
  const githubListeners = new Set<(status: GitHubStatus) => void>();
  const emptyGitHub = (): GitHubData => ({ repos: [], reviewQueue: [], fetchedAt: null, stale: false });
  let githubData = emptyGitHub();
  let githubStatus: GitHubStatus = {
    state: githubConfigured ? "disconnected" : "not_configured",
    stale: false,
  };
  let authorizeTimer: ReturnType<typeof setTimeout> | undefined;

  function publishGitHub(next: GitHubStatus) {
    githubStatus = next;
    const snapshot = { ...next };
    githubListeners.forEach((listener) => listener(snapshot));
  }

  function githubSnapshot(): GitHubData {
    return { ...githubData, stale: githubStatus.stale };
  }

  function fetchGitHub(): GitHubData {
    if (!network.online) {
      publishGitHub({
        ...githubStatus,
        state: "connected",
        stale: true,
        message: "You're offline. Showing the last saved results.",
      });
      return githubSnapshot();
    }
    const fetchedAt = isoSeconds(now());
    githubData = {
      repos: sampleRepos(now()),
      reviewQueue: samplePullRequests(now()),
      fetchedAt,
      stale: false,
    };
    publishGitHub({ state: "connected", login: SAMPLE_GITHUB_LOGIN, lastUpdatedAt: fetchedAt, stale: false });
    return githubSnapshot();
  }

  function authorizeGitHub() {
    if (githubStatus.state !== "connecting") return;
    clearTimeout(authorizeTimer);
    fetchGitHub();
  }

  function forgetGitHub() {
    clearTimeout(authorizeTimer);
    githubData = emptyGitHub();
    publishGitHub({ state: githubConfigured ? "disconnected" : "not_configured", stale: false });
  }

  if (githubConfigured && options.github?.connected) fetchGitHub();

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
      touched(item.id);
      return toDto(item);
    },

    async updateItem(id, input) {
      const existing = liveItem(id);
      const item = fromInput(id, input);
      checkTitle(item);
      if (item.categoryId !== existing.categoryId) checkCategory(item.categoryId);
      Object.assign(existing, { ...item, completed: existing.completed });
      touched(id);
      return toDto(existing);
    },

    async setCompleted(id, completed) {
      const item = liveItem(id);
      item.completed = completed;
      touched(id);
      return toDto(item);
    },

    async setOccurrenceCompleted(id, occurrenceAt, completed) {
      const item = liveItem(id);
      if (!item.recurrence) {
        invalid("only repeating items have occurrences; mark the item itself done");
      }
      const at = Date.parse(occurrenceAt);
      if (Number.isNaN(at)) invalid(`invalid instant: ${occurrenceAt}`);
      const next = nextOccurrence(item, new Date(at - 1000).toISOString(), zone());
      if (next === null || Date.parse(next) !== at) {
        invalid(`not an occurrence of this item: ${occurrenceAt}`);
      }
      const key = doneKey(item, next);
      if (completed) done.add(key);
      else done.delete(key);
      touched(id);
      return toDto(item);
    },

    async deleteItem(id) {
      liveItem(id).deleted = true;
      // Like the core, deleting the item tombstones its occurrence states.
      for (const key of [...done]) if (key.startsWith(`${id}/`)) done.delete(key);
      touched(id);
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

    async occurrencesInRange({ from, to }) {
      return state.items
        .filter((i) => !i.deleted)
        .flatMap((item) => {
          const dto = toDto(item);
          return occurrencesBetween(item, from, to, zone()).map((at) => ({
            item: dto,
            at,
            completed: item.completed || (!!item.recurrence && done.has(doneKey(item, at))),
          }));
        })
        .sort((a, b) =>
          a.at === b.at ? a.item.title.localeCompare(b.item.title) : a.at < b.at ? -1 : 1,
        );
    },

    async listCategories() {
      return [...state.categories].sort((a, b) => a.name.localeCompare(b.name));
    },

    async createCategory(input: CategoryInput) {
      const name = input.name.trim();
      if (!name) validation("category name must not be empty");
      const category = { id: newId(), name, defaultTimeMode: input.defaultTimeMode };
      state.categories.push(category);
      touched(category.id);
      return { ...category };
    },

    async updateCategory(id, input) {
      const category = liveCategory(id);
      const name = input.name.trim();
      if (!name) validation("category name must not be empty");
      Object.assign(category, { name, defaultTimeMode: input.defaultTimeMode });
      touched(id);
      return { ...category };
    },

    async deleteCategory(id) {
      liveCategory(id);
      state.categories = state.categories.filter((c) => c.id !== id);
      touched(id);
    },

    async listChecklists() {
      return lists()
        .filter((l) => l.kind === "shop")
        .map(listDto);
    },

    async createChecklist(name) {
      const list: StoredChecklist = { id: newId(), kind: "shop", name: nonBlank(name, "list name") };
      lists().push(list);
      touched(list.id);
      return listDto(list);
    },

    async renameChecklist(id, name) {
      const list = shopList(id);
      list.name = nonBlank(name, "list name");
      touched(id);
      return listDto(list);
    },

    async deleteChecklist(id) {
      const list = shopList(id);
      state.checklists = lists().filter((l) => l !== list);
      state.entries = allEntries().filter((e) => e.checklistId !== id);
      touched(id);
    },

    async reorderChecklist(id, afterId) {
      const list = shopList(id);
      moveWithin(lists(), lists(), list, afterId);
      touched(id);
      return listDto(list);
    },

    async getNeedsList() {
      return listDto(liveList(NEEDS_LIST_ID));
    },

    async listEntries(checklistId) {
      liveList(checklistId);
      return entriesOf(checklistId).map(entryDto);
    },

    async createEntry(checklistId, text) {
      liveList(checklistId);
      const entry: StoredEntry = { id: newId(), checklistId, text: nonBlank(text, "entry text"), done: false };
      allEntries().push(entry);
      touched(entry.id);
      return entryDto(entry);
    },

    async updateEntryText(id, text) {
      const entry = liveEntry(id);
      entry.text = nonBlank(text, "entry text");
      touched(id);
      return entryDto(entry);
    },

    async setEntryDone(id, isDone) {
      const entry = liveEntry(id);
      entry.done = isDone;
      touched(id);
      return entryDto(entry);
    },

    async reorderEntry(id, afterId) {
      const entry = liveEntry(id);
      moveWithin(allEntries(), entriesOf(entry.checklistId), entry, afterId);
      touched(id);
      return entryDto(entry);
    },

    async deleteEntry(id) {
      const entry = liveEntry(id);
      state.entries = allEntries().filter((e) => e !== entry);
      touched(id);
    },

    async clearDoneEntries(checklistId) {
      liveList(checklistId);
      const removed = entriesOf(checklistId).filter((e) => e.done);
      state.entries = allEntries().filter((e) => !removed.includes(e));
      removed.forEach((e) => touched(e.id));
      return removed.length;
    },

    async listConflicts() {
      return state.conflicts.map((c) => ({ ...c.conflict }));
    },

    async resolveConflict(id, keep) {
      const index = state.conflicts.findIndex((c) => c.conflict.id === id);
      if (index < 0) throw new ApiError("not_found", `conflict not found: ${id}`);
      const [resolved] = state.conflicts.splice(index, 1);
      resolved.apply(keep);
      touched(resolved.conflict.recordId);
    },

    async getSession() {
      return session();
    },

    signIn: (address, password) => startSession(address, password, false),
    signUp: (address, password) => startSession(address, password, true),

    async signOutPreview() {
      return { pendingCount: pending.size, conflictCount: state.conflicts.length };
    },

    async signOut(mode: SignOutMode) {
      if (mode === "sync_first") {
        await runSync();
        if (pending.size > 0) {
          throw new ApiError("sync_incomplete", `${pending.size} changes have not synced yet`);
        }
      }
      clearTimeout(autoSync);
      wipe();
      // Sign-out also forgets GitHub: its token and cached results.
      forgetGitHub();
      email = null;
      publish({ state: "signed_out" });
    },

    syncNow: () => runSync(),

    async getSyncStatus() {
      return { ...status };
    },

    onSyncStatus(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },

    async getCapabilities() {
      return {
        ...(options.capabilities ?? { tray: true, autostart: true, systemScheduledReminders: false }),
      };
    },

    async getNotificationStatus() {
      return reminderStatus();
    },

    onNotificationStatus(listener) {
      reminderListeners.add(listener);
      return () => reminderListeners.delete(listener);
    },

    async getAutostart() {
      return autostart;
    },

    async setAutostart(enabled) {
      autostart = enabled;
      return autostart;
    },

    async getGitHubStatus() {
      return { ...githubStatus };
    },

    onGitHubStatus(listener) {
      githubListeners.add(listener);
      return () => githubListeners.delete(listener);
    },

    async githubConnectStart() {
      if (!githubConfigured) throw new ApiError("not_configured", "GitHub is not configured in this build");
      if (!network.online) throw new ApiError("offline", "network error: connection refused");
      const start = {
        userCode: SAMPLE_GITHUB_CODE,
        verificationUri: "https://github.com/login/device",
        expiresAt: isoSeconds(new Date(now().getTime() + 15 * 60_000)),
      };
      githubData = emptyGitHub();
      publishGitHub({ state: "connecting", ...start, stale: false });
      clearTimeout(authorizeTimer);
      if (authorizeAfterMs !== null) authorizeTimer = setTimeout(authorizeGitHub, authorizeAfterMs);
      return start;
    },

    async githubConnectCancel() {
      if (githubStatus.state === "connecting") forgetGitHub();
      return { ...githubStatus };
    },

    async githubDisconnect() {
      forgetGitHub();
      return { ...githubStatus };
    },

    async getGitHubData() {
      return githubSnapshot();
    },

    async githubRefresh() {
      if (githubStatus.state !== "connected" && githubStatus.state !== "error") {
        throw new ApiError("not_signed_in", "GitHub is not connected");
      }
      return fetchGitHub();
    },

    async openExternal(url) {
      openUrl(url);
    },
  };
  return Object.assign(api, { simulateGitHubAuthorized: authorizeGitHub });
}

// ----- GitHub sample data -----

/** RFC 3339 without milliseconds, like the Rust core sends. */
function isoSeconds(date: Date): string {
  return date.toISOString().replace(/\.\d{3}Z$/, "Z");
}

function hoursBefore(now: Date, hours: number): string {
  return isoSeconds(new Date(now.getTime() - hours * 3_600_000));
}

export function sampleRepos(now: Date): GitHubRepo[] {
  const repo = (
    id: number,
    owner: string,
    name: string,
    isPrivate: boolean,
    language: string | null,
    hours: number,
    description: string | null,
  ): GitHubRepo => ({
    id,
    fullName: `${owner}/${name}`,
    name,
    owner,
    private: isPrivate,
    htmlUrl: `https://github.com/${owner}/${name}`,
    description,
    language,
    updatedAt: hoursBefore(now, hours),
  });
  return [
    repo(1, SAMPLE_GITHUB_LOGIN, "daymark", true, "Rust", 2, "A calm organizer for reminders and events."),
    repo(2, "gentle-labs", "field-notes", false, "TypeScript", 26, "Notes collected while building."),
    repo(3, SAMPLE_GITHUB_LOGIN, "budget-sheet", true, null, 80, null),
  ];
}

export function samplePullRequests(now: Date): GitHubPullRequest[] {
  return [
    {
      id: 11,
      title: "Retry the sync push after a timeout",
      repo: `${SAMPLE_GITHUB_LOGIN}/daymark`,
      number: 142,
      author: "sam-lee",
      htmlUrl: `https://github.com/${SAMPLE_GITHUB_LOGIN}/daymark/pull/142`,
      updatedAt: hoursBefore(now, 1),
      draft: false,
    },
    {
      id: 12,
      title: "Update the onboarding copy",
      repo: "gentle-labs/field-notes",
      number: 54,
      author: "priya",
      htmlUrl: "https://github.com/gentle-labs/field-notes/pull/54",
      updatedAt: hoursBefore(now, 30),
      draft: true,
    },
  ];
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
  const supermarket: StoredChecklist = { id: id(), kind: "shop", name: "Supermarket" };
  const entry = (text: string, done = false): StoredEntry => ({
    id: id(),
    checklistId: supermarket.id,
    text,
    done,
  });
  return {
    categories,
    items,
    checklists: [{ id: NEEDS_LIST_ID, kind: "needs", name: "Needs" }, supermarket],
    entries: [
      entry("Milk"),
      entry("Bread"),
      entry("Coffee", true),
      { id: id(), checklistId: NEEDS_LIST_ID, text: "New phone charger", done: false },
    ],
    conflicts: [
      itemTextConflict(1, dentist, "notes", "Bring the insurance card and the X-rays"),
      itemDateConflict(2, electricity, { localDate: addDays(today, 2), localTime: "09:00" }, zone),
      itemDeleteConflict(3, followUp, "remote", ["Notes"]),
    ],
  };
}
