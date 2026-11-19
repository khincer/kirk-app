import type { SyncStatus } from "../../shared/api/types";

/** Visual weight of the sync indicator. */
export type SyncTone = "ok" | "busy" | "offline" | "attention" | "off";

export interface SyncSummary {
  /** One or two words for the top bar. */
  label: string;
  /** One sentence for the tooltip and Settings. */
  detail: string;
  tone: SyncTone;
}

export function changes(n: number): string {
  return n === 1 ? "1 change" : `${n} changes`;
}

const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto" });

/** "just now", "5 minutes ago", "yesterday", or a date for anything older than a week. */
export function syncedAgo(iso: string, now: Date, zone: string): string {
  const seconds = Math.round((now.getTime() - Date.parse(iso)) / 1000);
  if (seconds < 60) return "just now";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return relative.format(-minutes, "minute");
  const hours = Math.round(minutes / 60);
  if (hours < 24) return relative.format(-hours, "hour");
  const days = Math.round(hours / 24);
  if (days < 7) return relative.format(-days, "day");
  return `on ${new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", timeZone: zone }).format(new Date(iso))}`;
}

export function describeSync(status: SyncStatus, now: Date, zone: string): SyncSummary {
  const waiting = status.pendingCount;
  switch (status.state) {
    case "syncing":
      return { label: "Syncing", detail: "Sending and receiving changes.", tone: "busy" };
    case "offline":
      return {
        label: "Offline",
        detail:
          waiting > 0
            ? `Offline. ${changes(waiting)} will sync when you're back online.`
            : "Offline. New changes will sync when you're back online.",
        tone: "offline",
      };
    case "error":
      return {
        label: "Needs attention",
        detail: status.message ?? "The last sync failed. Daymark will try again shortly.",
        tone: "attention",
      };
    case "signed_out":
      return { label: "Signed out", detail: "Sign in to sync this device.", tone: "off" };
    case "not_configured":
      return { label: "Sync off", detail: "Sync is not configured in this build.", tone: "off" };
    case "idle":
      if (status.conflictCount > 0) {
        return {
          label: "Needs attention",
          detail: `${changes(status.conflictCount)} to review in Sync review before they can sync.`,
          tone: "attention",
        };
      }
      if (waiting > 0) {
        return { label: "Not synced yet", detail: `${changes(waiting)} waiting to sync.`, tone: "busy" };
      }
      return {
        label: "Synced",
        detail: status.lastSyncedAt
          ? `Synced ${syncedAgo(status.lastSyncedAt, now, zone)}.`
          : "Everything on this device is synced.",
        tone: "ok",
      };
  }
}
