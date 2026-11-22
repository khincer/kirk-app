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
    expect(screen.queryByRole("button", { name: /rename|delete list/i })).not.toBeInTheDocument();
    expect(await screen.findByText("No needs noted.")).toBeInTheDocument();
  });

  it("nav shows Shopping and Needs", async () => {
    await setup("#/");
    const nav = screen.getByRole("navigation", { name: "Main" });
    expect(within(nav).getByRole("link", { name: /^Shopping/ })).toHaveAttribute("href", "#/shopping");
    expect(within(nav).getByRole("link", { name: /^Needs/ })).toHaveAttribute("href", "#/needs");
  });

  it("lists show how many entries are left", async () => {
    const { user } = await setup("#/shopping");
    await openNewList(user, "Hardware");
    await addEntry(user, "Nails");
    await user.click(screen.getByRole("link", { name: "All lists" }));
    expect(await screen.findByText("1 left")).toBeInTheDocument();
  });
});
