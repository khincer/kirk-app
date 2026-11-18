import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "./App";
import {
  createInMemoryApi,
  defaultCategories,
  itemTextConflict,
  type InMemoryState,
} from "../shared/api/inMemoryApi";

const ZONE = "Europe/Madrid";
/** Tuesday 17 Nov 2026, 10:00 in Madrid. */
const NOW = new Date("2026-11-17T09:00:00Z");

type SeedItem = InMemoryState["items"][number];

function seedItem(title: string, extra: Partial<SeedItem> = {}): SeedItem {
  return {
    id: crypto.randomUUID(),
    kind: "reminder",
    title,
    notes: null,
    categoryId: null,
    localDate: "2026-11-17",
    localTime: "18:00",
    timeZone: ZONE,
    timeMode: "floating",
    recurrence: null,
    completed: false,
    deleted: false,
    ...extra,
  };
}

function renderApp(build: (state: InMemoryState) => void = () => {}) {
  const api = createInMemoryApi({
    now: () => NOW,
    currentZone: () => ZONE,
    seed: () => {
      const state: InMemoryState = { categories: defaultCategories(), items: [], conflicts: [] };
      build(state);
      return state;
    },
  });
  render(<App env={{ api, zone: () => ZONE, now: () => NOW }} />);
  return { api, user: userEvent.setup() };
}

async function goTo(user: ReturnType<typeof userEvent.setup>, page: string) {
  const nav = screen.getByRole("navigation", { name: "Main" });
  await user.click(within(nav).getByRole("link", { name: new RegExp(`^${page}`) }));
}

beforeEach(() => {
  window.location.hash = "";
});

describe("reminders", () => {
  it("creates a reminder that shows up in today's list", async () => {
    const { user } = renderApp();
    await goTo(user, "Reminders");
    await user.click(screen.getByRole("button", { name: "New reminder" }));

    const dialog = await screen.findByRole("dialog", { name: "New reminder" });
    await user.type(within(dialog).getByLabelText("Title"), "Call the bank");
    fireEvent.change(within(dialog).getByLabelText("Time"), { target: { value: "17:30" } });
    await user.click(within(dialog).getByRole("button", { name: "Save reminder" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const list = await screen.findByRole("list", { name: "Today" });
    expect(await within(list).findByText("Call the bank")).toBeInTheDocument();
  });

  it("refuses to save without a title and says why", async () => {
    const { user } = renderApp();
    await goTo(user, "Reminders");
    await user.click(screen.getByRole("button", { name: "New reminder" }));
    const dialog = await screen.findByRole("dialog", { name: "New reminder" });

    await user.click(within(dialog).getByRole("button", { name: "Save reminder" }));

    const title = within(dialog).getByLabelText("Title");
    expect(title).toHaveAttribute("aria-invalid", "true");
    expect(title).toHaveAccessibleDescription(/add a title/i);
    expect(title).toHaveFocus();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("moves a completed reminder from Today to Completed", async () => {
    const { user } = renderApp((s) => s.items.push(seedItem("Water the plants")));
    await goTo(user, "Reminders");

    const today = await screen.findByRole("list", { name: "Today" });
    await user.click(
      await within(today).findByRole("checkbox", { name: 'Mark "Water the plants" as done' }),
    );
    await waitFor(() =>
      expect(within(today).queryByText("Water the plants")).not.toBeInTheDocument(),
    );

    await user.click(screen.getByRole("link", { name: "Completed" }));
    const completed = await screen.findByRole("list", { name: "Completed" });
    expect(await within(completed).findByText("Water the plants")).toBeInTheDocument();
    expect(
      within(completed).getByRole("checkbox", { name: 'Mark "Water the plants" as not done' }),
    ).toBeChecked();
  });

  it("summarises recurrence and time zone handling on each row", async () => {
    const { user } = renderApp((s) => {
      s.items.push(
        seedItem("Transfer the rent", {
          localDate: "2026-01-31",
          recurrence: { frequency: "monthly", day: 31 },
        }),
        seedItem("Sister's birthday", {
          localDate: "2028-02-29",
          timeMode: "fixed",
          recurrence: { frequency: "yearly", month: 2, day: 29 },
        }),
      );
    });
    await goTo(user, "Reminders");
    await user.click(screen.getByRole("link", { name: "All" }));
    const list = await screen.findByRole("list", { name: "All" });

    const rent = (await within(list).findByText("Transfer the rent")).closest("li")!;
    expect(within(rent).getByText("Every month on the 31st")).toBeInTheDocument();
    expect(within(rent).getByText("Floating")).toBeInTheDocument();

    const birthday = within(list).getByText("Sister's birthday").closest("li")!;
    expect(within(birthday).getByText("Every year on Feb 29")).toBeInTheDocument();
    expect(within(birthday).getByText(`Fixed, ${ZONE}`)).toBeInTheDocument();
  });

  it("defaults floating or fixed time from the chosen category", async () => {
    const { user } = renderApp();
    await goTo(user, "Reminders");
    await user.click(screen.getByRole("button", { name: "New reminder" }));
    const dialog = await screen.findByRole("dialog", { name: "New reminder" });

    expect(within(dialog).getByRole("radio", { name: /^Floating/ })).toBeChecked();
    expect(within(dialog).queryByLabelText("Time zone")).not.toBeInTheDocument();

    await user.selectOptions(within(dialog).getByLabelText("Category"), "Medical");
    expect(within(dialog).getByRole("radio", { name: /^Fixed/ })).toBeChecked();
    expect(within(dialog).getByLabelText("Time zone")).toHaveValue(ZONE);

    await user.selectOptions(within(dialog).getByLabelText("Category"), "Birthdays");
    expect(within(dialog).getByRole("radio", { name: /^Floating/ })).toBeChecked();
  });

  it("previews the next three occurrences while editing", async () => {
    const { user } = renderApp();
    await goTo(user, "Reminders");
    await user.click(screen.getByRole("button", { name: "New reminder" }));
    const dialog = await screen.findByRole("dialog", { name: "New reminder" });

    await user.selectOptions(within(dialog).getByLabelText("Repeat"), "Daily");
    const preview = await within(dialog).findByRole("list", { name: "Next dates" });
    await waitFor(() => expect(within(preview).getAllByRole("listitem")).toHaveLength(3));
  });
});

describe("conflicts", () => {
  it("resolving a conflict removes it from the list", async () => {
    const { user } = renderApp((s) => {
      const item = seedItem("Dentist check-up", { notes: "Bring the insurance card" });
      s.items.push(item);
      s.conflicts.push(itemTextConflict(1, item, "notes", "Bring the X-rays too"));
    });

    expect(await screen.findByText(/1 change from another device/)).toBeInTheDocument();
    await goTo(user, "Conflicts");

    const card = await screen.findByRole("article", { name: /Dentist check-up/ });
    expect(within(card).getByText("Bring the insurance card")).toBeInTheDocument();
    expect(within(card).getByText("Bring the X-rays too")).toBeInTheDocument();

    await user.click(within(card).getByRole("button", { name: "Keep the other device's" }));

    await waitFor(() => expect(card).not.toBeInTheDocument());
    expect(await screen.findByText(/Nothing to resolve/)).toBeInTheDocument();
  });
});
