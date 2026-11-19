import { isTauri } from "@tauri-apps/api/core";
import { createInMemoryApi, demoSeed } from "./inMemoryApi";
import { createTauriApi } from "./tauriApi";
import type { OrganizerApi } from "./types";
import { currentZone } from "../time/zones";

/**
 * Inside the Tauri webview the Rust core is the source of truth. In a plain
 * browser (`pnpm dev`) there is no backend, so the UI runs on sample data
 * held in memory and lost on reload, starting at a simulated sign-in.
 */
export function selectApi(): { api: OrganizerApi; source: "tauri" | "memory" } {
  if (isTauri()) {
    return { api: createTauriApi(currentZone), source: "tauri" };
  }
  return {
    api: createInMemoryApi({ currentZone, seed: demoSeed, signedInAs: null }),
    source: "memory",
  };
}
