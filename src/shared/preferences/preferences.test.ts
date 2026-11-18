import { describe, expect, it } from "vitest";
import { DEFAULT_PREFERENCES, localPreferenceStore } from "./preferences";

function fakeStorage(): Storage {
  const data = new Map<string, string>();
  return {
    get length() {
      return data.size;
    },
    clear: () => data.clear(),
    getItem: (k) => data.get(k) ?? null,
    key: (i) => [...data.keys()][i] ?? null,
    removeItem: (k) => void data.delete(k),
    setItem: (k, v) => void data.set(k, v),
  };
}

describe("localPreferenceStore", () => {
  it("round-trips preferences through storage", () => {
    const storage = fakeStorage();
    const store = localPreferenceStore(() => storage);
    store.save({ nativeNotifications: false, windowsBackground: true });
    expect(localPreferenceStore(() => storage).load()).toEqual({
      nativeNotifications: false,
      windowsBackground: true,
    });
  });

  it("falls back to defaults when storage is unavailable or holds junk", () => {
    const blocked = localPreferenceStore(() => {
      throw new Error("blocked");
    });
    expect(blocked.load()).toEqual(DEFAULT_PREFERENCES);
    expect(() => blocked.save(DEFAULT_PREFERENCES)).not.toThrow();

    const storage = fakeStorage();
    storage.setItem("daymark.preferences", "{not json");
    expect(localPreferenceStore(() => storage).load()).toEqual(DEFAULT_PREFERENCES);
  });
});
