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
  completed: boolean;
  /** Next due instant (RFC 3339 UTC); past for overdue one-off items, null once a recurrence ended. */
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

export interface Conflict {
  id: number;
  recordType: "item" | "category";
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

export type ErrorCode = "validation" | "not_found" | "invalid_input" | "unresolvable" | "storage";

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
  deleteItem(id: string): Promise<void>;
  /** Next `count` occurrences (RFC 3339 UTC) of a stored item or an unsaved draft. */
  nextOccurrences(query: OccurrencesQuery): Promise<string[]>;
  listCategories(): Promise<Category[]>;
  createCategory(input: CategoryInput): Promise<Category>;
  updateCategory(id: string, input: CategoryInput): Promise<Category>;
  deleteCategory(id: string): Promise<void>;
  listConflicts(): Promise<Conflict[]>;
  resolveConflict(id: number, keep: ConflictKeep): Promise<void>;
}
