// The in-memory adapter simulates the Rust occurrence math for browser mode.
// These golden vectors are also checked by src-tauri/src/commands/golden.rs,
// so both implementations are proven to agree.

import { describe, expect, it } from "vitest";
import golden from "../../../fixtures/recurrence-cases.json";
import { createInMemoryApi } from "./inMemoryApi";
import type { ItemInput } from "./types";

interface Case {
  name: string;
  item: Omit<ItemInput, "kind" | "title">;
  currentTz: string;
}

const input = (item: Case["item"]): ItemInput => ({ ...item, kind: "reminder", title: "Golden" });

const api = (now: string, zone: string) =>
  createInMemoryApi({ now: () => new Date(now), currentZone: () => zone, autoSyncMs: null });

describe("golden occurrence vectors", () => {
  const next = golden.next as (Case & { after: string; expected: string[]; ends?: boolean })[];
  const range = golden.range as (Case & { from: string; to: string; expected: string[] })[];

  it.each(next.map((c) => [c.name, c] as const))("next: %s", async (_, c) => {
    const got = await api(c.after, c.currentTz).nextOccurrences({
      draft: input(c.item),
      count: c.expected.length + 1,
    });
    expect(got.slice(0, c.expected.length)).toEqual(c.expected);
    expect(got.length === c.expected.length).toBe(c.ends ?? false);
  });

  it.each(range.map((c) => [c.name, c] as const))("range: %s", async (_, c) => {
    const memory = api(c.from, c.currentTz);
    await memory.createItem(input(c.item));
    const got = await memory.occurrencesInRange({ from: c.from, to: c.to });
    expect(got.map((o) => o.at)).toEqual(c.expected);
  });
});
