import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "../../app/App";
import { createInMemoryApi, defaultCategories } from "../../shared/api/inMemoryApi";

const ZONE = "Europe/Madrid";
const NOW = new Date("2026-11-17T09:00:00Z");

beforeEach(() => {
  window.location.hash = "";
});

type User = ReturnType<typeof userEvent.setup>;

async function setup(hash: string) {
  window.location.hash = hash;
  const api = createInMemoryApi({
    now: () => NOW,
    currentZone: () => ZONE,
    autoSyncMs: null,
    seed: () => ({ categories: defaultCategories(), items: [], conflicts: [] }),
  });
  render(<App env={{ api, zone: () => ZONE, now: () => NOW }} />);
  await screen.findByRole("navigation", { name: "Main" });
  return { api, user: userEvent.setup() };
}

async function openNewList(user: User, name: string) {
  await user.type(await screen.findByLabelText("New list"), name);
  await user.click(screen.getByRole("button", { name: "Add list" }));
  const index = await screen.findByRole("list", { name: "Lists" });
  await user.click(within(index).getByRole("link", { name: new RegExp(name) }));
  await screen.findByRole("heading", { level: 1, name });
}

async function addEntry(user: User, text: string) {
  await user.type(screen.getByLabelText("Add an entry"), text);
  await user.click(screen.getByRole("button", { name: "Add" }));
  await screen.findByText(text);
}

const rowTexts = () =>
  within(screen.getByRole("list", { name: "Entries" }))
    .getAllByRole("listitem")
    .map((r) => r.textContent);

describe("Shopping and Needs pages", () => {
  it("create a shopping list and add entries", async () => {
    const { user } = await setup("#/shopping");
    await openNewList(user, "Supermarket");
    await addEntry(user, "Milk");
    await addEntry(user, "Eggs");

    expect(rowTexts()).toEqual(["Milk", "Eggs"]);
  });

  it("ticking an entry moves it to the bottom and Clear done removes it", async () => {
    const { user } = await setup("#/shopping");
    await openNewList(user, "Home");
    await addEntry(user, "Milk");
    await addEntry(user, "Eggs");

    await user.click(screen.getByRole("checkbox", { name: /Milk/ }));
    await waitFor(() => expect(rowTexts()).toEqual(["Eggs", "Milk"]));

    await user.click(screen.getByRole("button", { name: "Clear done" }));
    await waitFor(() => expect(screen.queryByText("Milk")).not.toBeInTheDocument());
    expect(screen.getByText("Eggs")).toBeInTheDocument();
  });

  it("blank entry is not added", async () => {
    const { user } = await setup("#/shopping");
    await openNewList(user, "Home");

    await user.type(screen.getByLabelText("Add an entry"), "   ");
    await user.click(screen.getByRole("button", { name: "Add" }));

    expect(await screen.findByText("Write something to add.")).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "Entries" })).not.toBeInTheDocument();
  });

  it("needs page has no rename or delete", async () => {
    await setup("#/needs");
    await screen.findByRole("heading", { level: 1, name: "Needs" });
    expect(await screen.findByLabelText("Add an entry")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /rename|delete list/i })).not.toBeInTheDocument();
    expect(await screen.findByText("No needs noted.")).toBeInTheDocument();
  });

  it("nav shows Shopping and Needs", async () => {
    await setup("#/");
    const nav = screen.getByRole("navigation", { name: "Main" });
    expect(within(nav).getByRole("link", { name: /^Shopping/ })).toHaveAttribute("href", "#/shopping");
    expect(within(nav).getByRole("link", { name: /^Needs/ })).toHaveAttribute("href", "#/needs");
  });

  async function openEdit(user: User, text: string) {
    await user.click(screen.getByRole("button", { name: `Edit "${text}"` }));
  }

  async function threeEntries(user: User) {
    await setupList(user);
  }

  async function setupList(user: User) {
    await openNewList(user, "Pantry");
    await addEntry(user, "Milk");
    await addEntry(user, "Eggs");
    await addEntry(user, "Rice");
  }

  it("edit an entry's text", async () => {
    const { user } = await setup("#/shopping");
    await threeEntries(user);

    await openEdit(user, "Eggs");
    const field = screen.getByLabelText("Text for Eggs");
    await user.clear(field);
    await user.type(field, "Free-range eggs{Enter}");

    await waitFor(() => expect(rowTexts()).toEqual(["Milk", "Free-range eggs", "Rice"]));
  });

  it("blank edit is rejected", async () => {
    const { user } = await setup("#/shopping");
    await threeEntries(user);

    await openEdit(user, "Eggs");
    await user.clear(screen.getByLabelText("Text for Eggs"));
    await user.click(screen.getByRole("button", { name: "Save" }));

    expect(await screen.findByText("An entry needs some text.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(rowTexts()).toEqual(["Milk", "Eggs", "Rice"]);
  });

  it("closes edit mode on Escape without saving", async () => {
    const { user } = await setup("#/shopping");
    await threeEntries(user);

    await openEdit(user, "Eggs");
    await user.type(screen.getByLabelText("Text for Eggs"), "xyz{Escape}");
    expect(screen.queryByLabelText("Text for Eggs")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: 'Edit "Eggs"' })).toBeInTheDocument();
    expect(rowTexts()).toEqual(["Milk", "Eggs", "Rice"]);
  });

  it("edit mode starts from the latest text", async () => {
    const { api, user } = await setup("#/shopping");
    await threeEntries(user);
    await openEdit(user, "Eggs");
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    // Another device renames the entry; a later refresh shows it.
    const pantry = (await api.listChecklists()).find((l) => l.name === "Pantry")!;
    const eggs = (await api.listEntries(pantry.id)).find((e) => e.text === "Eggs")!;
    await api.updateEntryText(eggs.id, "Brown eggs");
    await addEntry(user, "Bread");

    await openEdit(user, "Brown eggs");
    expect(screen.getByLabelText("Text for Brown eggs")).toHaveValue("Brown eggs");
  });

  it("move an entry down and up", async () => {
    const { user } = await setup("#/shopping");
    await threeEntries(user);

    await openEdit(user, "Milk");
    expect(screen.getByRole("button", { name: /Move "Milk" up/ })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: /Move "Milk" down/ }));
    await waitFor(() => expect(within(screen.getByRole("list", { name: "Entries" })).getAllByRole("listitem")[1]).toHaveTextContent("Milk"));
    await user.click(screen.getByRole("button", { name: /Move "Milk" down/ }));
    await waitFor(() => expect(screen.getByRole("button", { name: /Move "Milk" down/ })).toBeDisabled());

    await user.click(screen.getByRole("button", { name: /Move "Milk" up/ }));
    await user.click(screen.getByRole("button", { name: /Move "Milk" up/ }));
    await waitFor(() => expect(screen.getByRole("button", { name: /Move "Milk" up/ })).toBeDisabled());
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(rowTexts()).toEqual(["Milk", "Eggs", "Rice"]);
  });

  it("remove an entry from edit mode", async () => {
    const { user } = await setup("#/shopping");
    await threeEntries(user);

    await openEdit(user, "Eggs");
    await user.click(screen.getByRole("button", { name: 'Remove "Eggs"' }));

    await waitFor(() => expect(rowTexts()).toEqual(["Milk", "Rice"]));
  });

  it("rename a list", async () => {
    const { user } = await setup("#/shopping");
    await openNewList(user, "Pantry");

    await user.click(screen.getByRole("button", { name: "Rename list" }));
    const field = screen.getByLabelText("New name for Pantry");
    await user.clear(field);
    await user.type(field, "Weekly shop{Enter}");

    expect(await screen.findByRole("heading", { level: 1, name: "Weekly shop" })).toBeInTheDocument();
  });

  it("delete a list after confirming", async () => {
    const { user } = await setup("#/shopping");
    await openNewList(user, "Pantry");

    await user.click(screen.getByRole("button", { name: "Delete list" }));
    expect(screen.getByRole("heading", { level: 1, name: "Pantry" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Delete Pantry" }));

    expect(await screen.findByRole("heading", { level: 1, name: "Shopping" })).toBeInTheDocument();
    expect(screen.queryByText("That list is gone.")).not.toBeInTheDocument();
    expect(await screen.findByText("No lists yet. Add the first one above.")).toBeInTheDocument();
  });

  it("unknown list id shows the gone message", async () => {
    await setup("#/shopping?list=missing");
    expect(await screen.findByText("That list is gone.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "All lists" })).toHaveAttribute("href", "#/shopping");
  });

  it("lists show how many entries are left", async () => {
    const { user } = await setup("#/shopping");
    await openNewList(user, "Hardware");
    await addEntry(user, "Nails");
    await user.click(screen.getByRole("link", { name: "All lists" }));
    expect(await screen.findByText("1 left")).toBeInTheDocument();
  });
});
