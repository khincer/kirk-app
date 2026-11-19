import { describe, expect, it } from "vitest";
import type { SyncStatus } from "../../shared/api/types";
import { describeSync, syncedAgo } from "./syncText";

const NOW = new Date("2026-11-17T09:00:00Z");
const ZONE = "Europe/Madrid";

function status(extra: Partial<SyncStatus>): SyncStatus {
  return { state: "idle", lastSyncedAt: null, pendingCount: 0, conflictCount: 0, ...extra };
}

describe("describeSync", () => {
  it("says synced with the time of the last sync", () => {
    const s = describeSync(status({ lastSyncedAt: "2026-11-17T08:55:00Z" }), NOW, ZONE);
    expect(s).toEqual({ label: "Synced", detail: "Synced 5 minutes ago.", tone: "ok" });
  });

  it("does not claim synced while changes are waiting", () => {
    expect(describeSync(status({ pendingCount: 1 }), NOW, ZONE).label).toBe("Not synced yet");
  });

  it("treats offline as a normal state with the waiting count", () => {
    const s = describeSync(status({ state: "offline", pendingCount: 3 }), NOW, ZONE);
    expect(s.label).toBe("Offline");
    expect(s.detail).toBe("Offline. 3 changes will sync when you're back online.");
  });

  it("asks for attention on errors and on conflicts", () => {
    const failed = describeSync(status({ state: "error", message: "Server down." }), NOW, ZONE);
    expect(failed).toMatchObject({ label: "Needs attention", detail: "Server down.", tone: "attention" });
    const conflict = describeSync(status({ conflictCount: 1 }), NOW, ZONE);
    expect(conflict.label).toBe("Needs attention");
    expect(conflict.detail).toMatch(/1 change to review/);
  });
});

describe("syncedAgo", () => {
  it("uses words for recent times and a date for older ones", () => {
    expect(syncedAgo("2026-11-17T08:59:30Z", NOW, ZONE)).toBe("just now");
    expect(syncedAgo("2026-11-17T06:00:00Z", NOW, ZONE)).toBe("3 hours ago");
    expect(syncedAgo("2026-11-16T09:00:00Z", NOW, ZONE)).toBe("yesterday");
    expect(syncedAgo("2026-11-01T09:00:00Z", NOW, ZONE)).toBe("on Nov 1");
  });
});
