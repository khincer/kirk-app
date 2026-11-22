// Port between the UI and the organizer core. Shapes mirror the Rust DTOs
// in src-tauri/src/commands/dto.rs (camelCase JSON).

export type ItemKind = "reminder" | "event";
export type TimeMode = "floating" | "fixed";
export type Weekday = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";

export type Frequency =
  | { frequency: "daily" }
  | { frequency: "weekly"; weekdays: Weekday[] }
  | { frequency: "monthly"; day: number }
  | { frequency: "yearly"; month: number; day: number };

/** `until` is an inclusive `YYYY-MM-DD` date in the item's own zone. */
export type Recurrence = Frequency & { until?: string | null };

export interface ItemInput {
  kind: ItemKind;
  title: string;
  notes?: string | null;
  categoryId?: string | null;
  /** `YYYY-MM-DD` */
  localDate: string;
  /** `HH:MM` */
  localTime: string;
  /** IANA zone of the wall-clock values (the current zone for floating items). */
  timeZone: string;
  timeMode: TimeMode;
  recurrence?: Recurrence | null;
}

export interface Item {
  id: string;
  kind: ItemKind;
  title: string;
  notes: string | null;
  categoryId: string | null;
  /** First occurrence, RFC 3339 UTC. */
  startsAt: string;
  localDate: string;
  localTime: string;
  timeZone: string;
  timeMode: TimeMode;
  recurrence: Recurrence | null;
  /** A one-off item is done; a repeating one has ended as a whole (occurrences are marked one by one). */
  completed: boolean;
  /**
   * Next due instant (RFC 3339 UTC): past for overdue one-off items, the next
   * occurrence not marked done for repeating ones, null once a recurrence ended.
   */
  dueAt: string | null;
}

export type ItemFilter = "all" | "today" | "upcoming" | "overdue" | "completed";

export interface ListQuery {
  filter: ItemFilter;
  categoryId?: string | null;
}

export interface Category {
  id: string;
  name: string;
  defaultTimeMode: TimeMode;
}

export interface CategoryInput {
  name: string;
  defaultTimeMode: TimeMode;
}

export type ChecklistKind = "shop" | "needs";

export interface Checklist {
  id: string;
  kind: ChecklistKind;
  name: string;
  position: string;
  openCount: number;
}

export interface ChecklistEntry {
  id: string;
  checklistId: string;
  text: string;
  done: boolean;
  position: string;
}

export interface Conflict {
  id: number;
  /** `occurrence`: the done state of one occurrence of a repeating item. */
  recordType: "item" | "category" | "occurrence" | "checklist" | "checklistEntry";
  recordId: string;
  recordTitle: string;
  fieldLabel: string;
  localValue: string;
  remoteValue: string;
  resolvable: boolean;
  /** `field`: same field changed on both devices; `deleteVsEdit`: one deleted, the other edited. */
  kind: ConflictKind;
  /** For delete-vs-edit conflicts, the device that deleted the record. */
  deletedOn: ConflictSide | null;
}

export type ConflictKind = "field" | "deleteVsEdit";
export type ConflictSide = "local" | "remote";

/** Which device's version to keep when resolving. */
export type ConflictKeep = ConflictSide;

export type OccurrencesQuery =
  | { itemId: string; count: number }
  | { draft: ItemInput; count: number };

/** Instants are RFC 3339; `from` is inclusive, `to` exclusive. */
export interface OccurrenceRangeQuery {
  from: string;
  to: string;
}

/** One occurrence of a live item. */
export interface Occurrence {
  item: Item;
  /** RFC 3339 UTC. */
  at: string;
  /** This occurrence is done (a repeating item's occurrences are marked one by one). */
  completed: boolean;
}

export type ErrorCode =
  | "validation"
  | "not_found"
  | "invalid_input"
  | "unresolvable"
  | "storage"
  | "invalid_credentials"
  | "account_exists"
  | "weak_password"
  | "email_not_confirmed"
  | "auth"
  | "offline"
  | "server"
  | "not_configured"
  | "not_signed_in"
  | "sync_incomplete"
  | "platform";

// ----- account and sync (src-tauri/src/commands/account.rs, sync/live.rs) -----

export type SessionState = "signed_in" | "signed_out" | "not_configured";

export interface Session {
  state: SessionState;
  email: string | null;
  /** The server ended the previous session; the user has to sign in again. */
  expired: boolean;
}

export type SyncState = "idle" | "syncing" | "offline" | "error" | "signed_out" | "not_configured";

export interface SyncStatus {
  state: SyncState;
  /** RFC 3339 time of the last completed sync. */
  lastSyncedAt: string | null;
  /** Records with changes that have not reached the server. */
  pendingCount: number;
  conflictCount: number;
  message?: string;
}

export interface SignOutPreview {
  pendingCount: number;
  conflictCount: number;
}

/** `sync_first` refuses to sign out while changes remain unsynced. */
export type SignOutMode = "sync_first" | "discard";

// ----- reminder notifications (src-tauri/src/notify/scheduler.rs) -----

/**
 * `paused`: the scheduler is not running, so reminders will not fire.
 * `permission_denied`: the device blocks notifications for the app.
 */
export type NotificationState = "running" | "paused" | "permission_denied" | "unsupported";

/** What this build can do (`get_capabilities`, src-tauri/src/commands/notifications.rs). */
export interface Capabilities {
  /** Runs as a tray process: closing the window keeps it running. */
  tray: boolean;
  /** Has the "start at login" setting. */
  autostart: boolean;
  /** Reminders are scheduled with the OS and fire while the app is closed (Android). */
  systemScheduledReminders: boolean;
}

export interface NotificationStatus {
  state: NotificationState;
  /** RFC 3339 instant of the next reminder or event, if any. */
  nextAt: string | null;
  message?: string;
}

// ----- GitHub, read-only (src-tauri/src/github/service.rs) -----

export type GitHubState = "not_configured" | "disconnected" | "connecting" | "connected" | "error";

export interface GitHubStatus {
  state: GitHubState;
  login?: string;
  /** While connecting: the code to enter at `verificationUri`. */
  userCode?: string;
  verificationUri?: string;
  /** While connecting: RFC 3339 instant the code stops working. */
  expiresAt?: string;
  /** RFC 3339 time of the data shown. */
  lastUpdatedAt?: string;
  /** The last refresh failed, so the data shown is older than it should be. */
  stale: boolean;
  message?: string;
}

export interface GitHubConnectStart {
  userCode: string;
  verificationUri: string;
  expiresAt: string;
}

export interface GitHubRepo {
  id: number;
  /** `owner/name` */
  fullName: string;
  name: string;
  owner: string;
  private: boolean;
  htmlUrl: string;
  description: string | null;
  language: string | null;
  updatedAt: string;
}

export interface GitHubPullRequest {
  id: number;
  title: string;
  /** `owner/name` */
  repo: string;
  number: number;
  author: string | null;
  htmlUrl: string;
  updatedAt: string;
  draft: boolean;
}

export interface GitHubData {
  repos: GitHubRepo[];
  reviewQueue: GitHubPullRequest[];
  fetchedAt: string | null;
  stale: boolean;
}

export class ApiError extends Error {
  readonly code: ErrorCode;

  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = "ApiError";
    this.code = code;
  }
}

/** Everything the UI needs from the organizer core. */
export interface OrganizerApi {
  listItems(query: ListQuery): Promise<Item[]>;
  getItem(id: string): Promise<Item>;
  createItem(input: ItemInput): Promise<Item>;
  updateItem(id: string, input: ItemInput): Promise<Item>;
  setCompleted(id: string, completed: boolean): Promise<Item>;
  /** Marks one occurrence (`occurrenceAt`, RFC 3339) of a repeating item done or not done. */
  setOccurrenceCompleted(id: string, occurrenceAt: string, completed: boolean): Promise<Item>;
  deleteItem(id: string): Promise<void>;
  /** Next `count` occurrences (RFC 3339 UTC) of a stored item or an unsaved draft. */
  nextOccurrences(query: OccurrencesQuery): Promise<string[]>;
  /** Every occurrence of every live item in the range, earliest first, past ones included. */
  occurrencesInRange(query: OccurrenceRangeQuery): Promise<Occurrence[]>;
  listCategories(): Promise<Category[]>;
  createCategory(input: CategoryInput): Promise<Category>;
  updateCategory(id: string, input: CategoryInput): Promise<Category>;
  deleteCategory(id: string): Promise<void>;
  listChecklists(): Promise<Checklist[]>;
  createChecklist(name: string): Promise<Checklist>;
  renameChecklist(id: string, name: string): Promise<Checklist>;
  deleteChecklist(id: string): Promise<void>;
  /** Moves the list after `afterId`, or to the top when `null`. */
  reorderChecklist(id: string, afterId: string | null): Promise<Checklist>;
  getNeedsList(): Promise<Checklist>;
  listEntries(checklistId: string): Promise<ChecklistEntry[]>;
  createEntry(checklistId: string, text: string): Promise<ChecklistEntry>;
  updateEntryText(id: string, text: string): Promise<ChecklistEntry>;
  setEntryDone(id: string, done: boolean): Promise<ChecklistEntry>;
  /** Moves the entry after `afterId`, or to the top when `null`. */
  reorderEntry(id: string, afterId: string | null): Promise<ChecklistEntry>;
  deleteEntry(id: string): Promise<void>;
  /** Deletes the done entries of a list and returns how many were removed. */
  clearDoneEntries(checklistId: string): Promise<number>;
  listConflicts(): Promise<Conflict[]>;
  resolveConflict(id: number, keep: ConflictKeep): Promise<void>;

  getSession(): Promise<Session>;
  signIn(email: string, password: string): Promise<Session>;
  /** Creates the account and signs in. */
  signUp(email: string, password: string): Promise<Session>;
  signOutPreview(): Promise<SignOutPreview>;
  /** Signs out and erases this device's data. */
  signOut(mode: SignOutMode): Promise<void>;
  syncNow(): Promise<SyncStatus>;
  getSyncStatus(): Promise<SyncStatus>;
  /** Calls `listener` on every sync status change; returns an unsubscribe function. */
  onSyncStatus(listener: (status: SyncStatus) => void): () => void;

  /** Platform capabilities; the UI hides what the build does not have. */
  getCapabilities(): Promise<Capabilities>;
  getNotificationStatus(): Promise<NotificationStatus>;
  /** Calls `listener` on every reminder scheduler status change; returns an unsubscribe function. */
  onNotificationStatus(listener: (status: NotificationStatus) => void): () => void;
  /** Whether daymark starts in the tray when the user signs in. */
  getAutostart(): Promise<boolean>;
  /** Turns "start at login" on or off; resolves with the new setting. */
  setAutostart(enabled: boolean): Promise<boolean>;

  getGitHubStatus(): Promise<GitHubStatus>;
  /** Calls `listener` on every GitHub status change; returns an unsubscribe function. */
  onGitHubStatus(listener: (status: GitHubStatus) => void): () => void;
  /** Starts the device-flow sign-in; the core polls until it completes. */
  githubConnectStart(): Promise<GitHubConnectStart>;
  githubConnectCancel(): Promise<GitHubStatus>;
  /** Deletes the GitHub token and the cached results. */
  githubDisconnect(): Promise<GitHubStatus>;
  /** The cached results (no network). */
  getGitHubData(): Promise<GitHubData>;
  /** Fetches fresh results; on failure resolves with the cache marked stale. */
  githubRefresh(): Promise<GitHubData>;
  /** Opens an https link in the default browser. */
  openExternal(url: string): Promise<void>;
}
