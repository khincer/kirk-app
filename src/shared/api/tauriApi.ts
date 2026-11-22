import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ApiError,
  type Capabilities,
  type Category,
  type Checklist,
  type ChecklistEntry,
  type CategoryInput,
  type Conflict,
  type ConflictKeep,
  type ErrorCode,
  type GitHubConnectStart,
  type GitHubData,
  type GitHubStatus,
  type Item,
  type ItemInput,
  type ListQuery,
  type NotificationStatus,
  type Occurrence,
  type OccurrenceRangeQuery,
  type OccurrencesQuery,
  type OrganizerApi,
  type Session,
  type SignOutMode,
  type SignOutPreview,
  type SyncStatus,
} from "./types";

/** Rust commands reject with `{ code, message }`; anything else is a transport failure. */
function toApiError(err: unknown): ApiError {
  if (err && typeof err === "object" && "code" in err && "message" in err) {
    const { code, message } = err as { code: ErrorCode; message: string };
    return new ApiError(code, message);
  }
  return new ApiError("storage", String(err));
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (err) {
    throw toApiError(err);
  }
}

function subscribe<T>(event: string, listener: (payload: T) => void): () => void {
  // `listen` resolves asynchronously; unsubscribing before it does still detaches.
  const unlisten = listen<T>(event, (e) => listener(e.payload));
  return () => {
    void unlisten.then((stop) => stop());
  };
}

/** Adapter over the Tauri commands in src-tauri/src/commands. */
export function createTauriApi(currentZone: () => string): OrganizerApi {
  return {
    listItems: (query: ListQuery) =>
      call<Item[]>("list_items", { query: { ...query, currentTz: currentZone() } }),
    getItem: (id) => call<Item>("get_item", { id, currentTz: currentZone() }),
    createItem: (input: ItemInput) =>
      call<Item>("create_item", { input, currentTz: currentZone() }),
    updateItem: (id, input) =>
      call<Item>("update_item", { id, input, currentTz: currentZone() }),
    setCompleted: (id, completed) =>
      call<Item>("set_completed", { id, completed, currentTz: currentZone() }),
    setOccurrenceCompleted: (id, occurrenceAt, completed) =>
      call<Item>("set_occurrence_completed", {
        id,
        occurrenceAt,
        completed,
        currentTz: currentZone(),
      }),
    deleteItem: (id) => call<void>("delete_item", { id }),
    nextOccurrences: (query: OccurrencesQuery) =>
      call<string[]>("next_occurrences", { query: { ...query, currentTz: currentZone() } }),
    occurrencesInRange: (query: OccurrenceRangeQuery) =>
      call<Occurrence[]>("occurrences_in_range", { query: { ...query, currentTz: currentZone() } }),
    listCategories: () => call<Category[]>("list_categories"),
    createCategory: (input: CategoryInput) => call<Category>("create_category", { input }),
    updateCategory: (id, input) => call<Category>("update_category", { id, input }),
    deleteCategory: (id) => call<void>("delete_category", { id }),
    listChecklists: () => call<Checklist[]>("list_checklists"),
    createChecklist: (name) => call<Checklist>("create_checklist", { input: { name } }),
    renameChecklist: (id, name) => call<Checklist>("rename_checklist", { id, input: { name } }),
    deleteChecklist: (id) => call<void>("delete_checklist", { id }),
    reorderChecklist: (id, afterId) => call<Checklist>("reorder_checklist", { id, afterId }),
    getNeedsList: () => call<Checklist>("get_needs_list"),
    listEntries: (checklistId) => call<ChecklistEntry[]>("list_checklist_entries", { checklistId }),
    createEntry: (checklistId, text) =>
      call<ChecklistEntry>("create_checklist_entry", { checklistId, text }),
    updateEntryText: (id, text) => call<ChecklistEntry>("update_checklist_entry_text", { id, text }),
    setEntryDone: (id, done) => call<ChecklistEntry>("set_checklist_entry_done", { id, done }),
    reorderEntry: (id, afterId) => call<ChecklistEntry>("reorder_checklist_entry", { id, afterId }),
    deleteEntry: (id) => call<void>("delete_checklist_entry", { id }),
    clearDoneEntries: (checklistId) =>
      call<number>("clear_done_checklist_entries", { checklistId }),
    listConflicts: () => call<Conflict[]>("list_conflicts"),
    resolveConflict: (id: number, keep: ConflictKeep) =>
      call<void>("resolve_conflict", { id, keep }),

    getSession: () => call<Session>("get_session"),
    signIn: (email, password) => call<Session>("sign_in", { email, password }),
    signUp: (email, password) => call<Session>("sign_up", { email, password }),
    signOutPreview: () => call<SignOutPreview>("sign_out_preview"),
    signOut: (mode: SignOutMode) => call<void>("sign_out", { mode }),
    syncNow: () => call<SyncStatus>("sync_now"),
    getSyncStatus: () => call<SyncStatus>("get_sync_status"),
    onSyncStatus: (listener) => subscribe<SyncStatus>("sync-status", listener),

    getCapabilities: () => call<Capabilities>("get_capabilities"),
    getNotificationStatus: () => call<NotificationStatus>("get_notification_status"),
    onNotificationStatus: (listener) =>
      subscribe<NotificationStatus>("notification-status", listener),
    getAutostart: () => call<boolean>("get_autostart"),
    setAutostart: (enabled) => call<boolean>("set_autostart", { enabled }),

    getGitHubStatus: () => call<GitHubStatus>("get_github_status"),
    onGitHubStatus: (listener) => subscribe<GitHubStatus>("github-status", listener),
    githubConnectStart: () => call<GitHubConnectStart>("github_connect_start"),
    githubConnectCancel: () => call<GitHubStatus>("github_connect_cancel"),
    githubDisconnect: () => call<GitHubStatus>("github_disconnect"),
    getGitHubData: () => call<GitHubData>("get_github_data"),
    githubRefresh: () => call<GitHubData>("github_refresh"),
    async openExternal(url) {
      // Only web links leave the app.
      if (!/^https:\/\//.test(url)) throw new ApiError("invalid_input", `not a web link: ${url}`);
      try {
        await openUrl(url);
      } catch (err) {
        throw new ApiError("platform", `the link could not be opened: ${String(err)}`);
      }
    },
  };
}
