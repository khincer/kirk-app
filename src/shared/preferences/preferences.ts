// Device-level preferences. They are saved on this device only and are not
// wired to notification delivery yet.

export interface Preferences {
  nativeNotifications: boolean;
  windowsBackground: boolean;
}

export const DEFAULT_PREFERENCES: Preferences = {
  nativeNotifications: true,
  windowsBackground: true,
};

export interface PreferenceStore {
  load(): Preferences;
  save(preferences: Preferences): void;
}

const KEY = "daymark.preferences";

/** Backed by localStorage; any storage failure falls back to defaults. */
export function localPreferenceStore(storage: () => Storage = () => window.localStorage): PreferenceStore {
  return {
    load() {
      try {
        const raw = storage().getItem(KEY);
        if (!raw) return { ...DEFAULT_PREFERENCES };
        const parsed: unknown = JSON.parse(raw);
        if (!parsed || typeof parsed !== "object") return { ...DEFAULT_PREFERENCES };
        const p = parsed as Partial<Record<keyof Preferences, unknown>>;
        return {
          nativeNotifications:
            typeof p.nativeNotifications === "boolean"
              ? p.nativeNotifications
              : DEFAULT_PREFERENCES.nativeNotifications,
          windowsBackground:
            typeof p.windowsBackground === "boolean"
              ? p.windowsBackground
              : DEFAULT_PREFERENCES.windowsBackground,
        };
      } catch {
        return { ...DEFAULT_PREFERENCES };
      }
    },
    save(preferences) {
      try {
        storage().setItem(KEY, JSON.stringify(preferences));
      } catch {
        // Private mode or blocked storage: keep the choice for this session only.
      }
    },
  };
}

/** Keeps preferences in memory; used by tests. */
export function memoryPreferenceStore(initial: Preferences = DEFAULT_PREFERENCES): PreferenceStore {
  let current = { ...initial };
  return {
    load: () => ({ ...current }),
    save: (p) => {
      current = { ...p };
    },
  };
}
