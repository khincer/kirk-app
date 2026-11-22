import { describe, expect, it } from "vitest";
import { createInMemoryApi } from "./inMemoryApi";
import { ApiError } from "./types";

const api = () => createInMemoryApi({ autoSyncMs: null });

describe("in-memory checklists", () => {
  it("creates list and entries in order", async () => {
    const a = api();
    const list = await a.createChecklist("  Supermarket ");
    expect(list).toMatchObject({ kind: "shop", name: "Supermarket", openCount: 0 });
    const milk = await a.createEntry(list.id, "Milk");
    const eggs = await a.createEntry(list.id, "Eggs");
    expect((await a.listEntries(list.id)).map((e) => e.text)).toEqual(["Milk", "Eggs"]);
    await a.reorderEntry(eggs.id, null);
    expect((await a.listEntries(list.id)).map((e) => e.id)).toEqual([eggs.id, milk.id]);
    const lists = await a.listChecklists();
    expect(lists.find((l) => l.id === list.id)?.openCount).toBe(2);
  });

  it("rejects blank entry text with validation", async () => {
    const a = api();
    const list = await a.createChecklist("Home");
    await expect(a.createEntry(list.id, "   ")).rejects.toMatchObject({ code: "validation" });
    await expect(a.createChecklist(" ")).rejects.toBeInstanceOf(ApiError);
  });

  it("clearDoneEntries removes only done", async () => {
    const a = api();
    const list = await a.createChecklist("Home");
    const one = await a.createEntry(list.id, "One");
    await a.createEntry(list.id, "Two");
    await a.setEntryDone(one.id, true);
    expect(await a.clearDoneEntries(list.id)).toBe(1);
    expect((await a.listEntries(list.id)).map((e) => e.text)).toEqual(["Two"]);
  });

  it("getNeedsList returns the same list every call", async () => {
    const a = api();
    const first = await a.getNeedsList();
    const second = await a.getNeedsList();
    expect(first.id).toBe(second.id);
    expect(first.kind).toBe("needs");
    expect((await a.listChecklists()).filter((l) => l.kind === "needs")).toHaveLength(1);
  });

  it("needs list cannot be deleted", async () => {
    const a = api();
    const needs = await a.getNeedsList();
    await expect(a.deleteChecklist(needs.id)).rejects.toMatchObject({ code: "validation" });
    await expect(a.renameChecklist(needs.id, "x")).rejects.toMatchObject({ code: "validation" });
    await expect(a.reorderChecklist(needs.id, null)).rejects.toMatchObject({ code: "validation" });
  });

  it("deleting a list hides it and its entries", async () => {
    const a = api();
    const list = await a.createChecklist("Gone");
    await a.createEntry(list.id, "x");
    await a.deleteChecklist(list.id);
    expect((await a.listChecklists()).some((l) => l.id === list.id)).toBe(false);
    await expect(a.listEntries(list.id)).rejects.toMatchObject({ code: "not_found" });
  });
});
