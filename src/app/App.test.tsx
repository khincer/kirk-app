import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "./App";
import {
  createInMemoryApi,
  defaultCategories,
  itemDateConflict,
  itemDeleteConflict,
  itemTextConflict,
  type InMemoryState,
} from "../shared/api/inMemoryApi";

const ZONE = "Europe/Madrid";
/** Tuesday 17 Nov 2026, 10:00 in Madrid. */
const NOW = new Date("2026-11-17T09:00:00Z");

type SeedItem = InMemoryState["items"][number];
type User = ReturnType<typeof userEvent.setup>;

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

const categoryId = (name: string) => defaultCategories().find((c) => c.name === name)!.id;

async function renderApp(build: (state: InMemoryState) => void = () => {}) {
  const api = createInMemoryApi({
    now: () => NOW,
    currentZone: () => ZONE,
    autoSyncMs: null,
    seed: () => {
      const state: InMemoryState = { categories: defaultCategories(), items: [], conflicts: [] };
      build(state);
      return state;
    },
  });
  render(<App env={{ api, zone: () => ZONE, now: () => NOW }} />);
  // The app opens once the session has loaded.
  await screen.findByRole("navigation", { name: "Main" });
  return { api, user: userEvent.setup() };
}

function mainNav() {
  return screen.getByRole("navigation", { name: "Main" });
}

async function goTo(user: User, page: string) {
  await user.click(within(mainNav()).getByRole("link", { name: new RegExp(`^${page}`) }));
}

async function filterBy(user: User, label: string) {
  const nav = screen.getByRole("navigation", { name: "Filter by status" });
  await user.click(within(nav).getByRole("link", { name: label }));
}

async function openNewReminder(user: User) {
  await user.click(screen.getByRole("button", { name: "New reminder" }));
  return screen.findByRole("dialog", { name: "New reminder" });
}

beforeEach(() => {
  window.location.hash = "";
});

describe("navigation", () => {
  it("shows the brand and no breadcrumb", async () => {
    await renderApp();
    expect(screen.getByRole("link", { name: "daymark" })).toHaveAttribute("href", "#/");
    expect(screen.queryByText("Workspace")).not.toBeInTheDocument();
  });

  it("names every rail item for screen readers", async () => {
    await renderApp();
    for (const name of ["Overview", "Agenda", "Reminders", "GitHub", "Sync review", "Settings"]) {
      expect(within(mainNav()).getByRole("link", { name: new RegExp(`^${name}`) })).toBeInTheDocument();
    }
  });
});

describe("reminder editor", () => {
  it("creates a reminder that shows up in today's list", async () => {
    const { user } = await renderApp();
    await goTo(user, "Reminders");
    const dialog = await openNewReminder(user);

    await user.type(within(dialog).getByLabelText("Title"), "Call the bank");
    fireEvent.change(within(dialog).getByLabelText("Time"), { target: { value: "17:30" } });
    await user.click(within(dialog).getByRole("button", { name: "Save reminder" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await screen.findByText("Reminder added to your list")).toBeInTheDocument();
    await filterBy(user, "Today");
    const list = await screen.findByRole("list", { name: "Today" });
    expect(await within(list).findByText("Call the bank")).toBeInTheDocument();
  });

  it("refuses to save without a title and says why", async () => {
    const { user } = await renderApp();
    await goTo(user, "Reminders");
    const dialog = await openNewReminder(user);

    await user.click(within(dialog).getByRole("button", { name: "Save reminder" }));

    const title = within(dialog).getByLabelText("Title");
    expect(title).toHaveAttribute("aria-invalid", "true");
    expect(title).toHaveAccessibleDescription(/add a title/i);
    expect(title).toHaveFocus();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("closes from the close button without saving", async () => {
    const { user, api } = await renderApp();
    const dialog = await openNewReminder(user);
    await user.type(within(dialog).getByLabelText("Title"), "Draft only");
    await user.click(within(dialog).getByRole("button", { name: "Close" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await api.listItems({ filter: "all" })).toHaveLength(0);
  });

  it("edits an existing reminder opened from its row", async () => {
    const { user } = await renderApp((s) => s.items.push(seedItem("Water the plants")));
    await goTo(user, "Reminders");

    await user.click(await screen.findByRole("button", { name: "Water the plants" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit reminder" });
    const title = within(dialog).getByLabelText("Title");
    expect(title).toHaveValue("Water the plants");
    expect(within(dialog).getByLabelText("Date")).toHaveValue("2026-11-17");
    expect(within(dialog).getByLabelText("Time")).toHaveValue("18:00");

    await user.clear(title);
    await user.type(title, "Water the balcony plants");
    await user.click(within(dialog).getByRole("button", { name: "Save changes" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const list = await screen.findByRole("list", { name: "All" });
    expect(await within(list).findByText("Water the balcony plants")).toBeInTheDocument();
    expect(within(list).queryByText("Water the plants")).not.toBeInTheDocument();
  });

  it("deletes a reminder after confirming", async () => {
    const { user, api } = await renderApp((s) => s.items.push(seedItem("Old errand")));
    await goTo(user, "Reminders");
    await user.click(await screen.findByRole("button", { name: "Old errand" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit reminder" });

    await user.click(within(dialog).getByRole("button", { name: "Delete" }));
    await user.click(within(dialog).getByRole("button", { name: "Delete for good" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await api.listItems({ filter: "all" })).toHaveLength(0);
    expect(await screen.findByText(/No reminders yet/)).toBeInTheDocument();
  });

  it("defaults floating or fixed time from the chosen category", async () => {
    const { user } = await renderApp();
    const dialog = await openNewReminder(user);

    expect(within(dialog).getByRole("radio", { name: /^Floating/ })).toBeChecked();
    expect(within(dialog).queryByLabelText("Time zone")).not.toBeInTheDocument();

    await user.selectOptions(within(dialog).getByLabelText("Category"), "Medical");
    expect(within(dialog).getByRole("radio", { name: /^Fixed/ })).toBeChecked();
    expect(within(dialog).getByLabelText("Time zone")).toHaveValue(ZONE);

    await user.selectOptions(within(dialog).getByLabelText("Category"), "Birthdays");
    expect(within(dialog).getByRole("radio", { name: /^Floating/ })).toBeChecked();
  });

  it("offers weekday chips for weekly repeats and previews the next three dates", async () => {
    const { user } = await renderApp();
    const dialog = await openNewReminder(user);

    await user.selectOptions(within(dialog).getByLabelText("Repeat"), "Weekly");
    expect(within(dialog).getByRole("checkbox", { name: "Tuesday" })).toBeChecked();
    await user.click(within(dialog).getByRole("checkbox", { name: "Friday" }));

    const preview = await within(dialog).findByRole("list", { name: "Next dates" });
    await waitFor(() => expect(within(preview).getAllByRole("listitem")).toHaveLength(3));
    expect(within(dialog).getByLabelText("Ends on (optional)")).toBeInTheDocument();
  });
});

describe("reminders list", () => {
  it("completes a reminder from the list and shows it under Completed", async () => {
    const { user } = await renderApp((s) => s.items.push(seedItem("Water the plants")));
    await goTo(user, "Reminders");
    await filterBy(user, "Today");

    const today = await screen.findByRole("list", { name: "Today" });
    await user.click(
      await within(today).findByRole("checkbox", { name: 'Mark "Water the plants" as done' }),
    );
    expect(await screen.findByText('"Water the plants" marked done')).toBeInTheDocument();
    await waitFor(() =>
      expect(within(today).queryByText("Water the plants")).not.toBeInTheDocument(),
    );

    await filterBy(user, "Completed");
    const completed = await screen.findByRole("list", { name: "Completed" });
    expect(
      await within(completed).findByRole("checkbox", { name: 'Mark "Water the plants" as not done' }),
    ).toBeChecked();
  });

  it("splits reminders into Overdue, Upcoming and Completed", async () => {
    const { user } = await renderApp((s) =>
      s.items.push(
        seedItem("Pay the electricity bill", { localDate: "2026-11-16" }),
        seedItem("Dentist appointment", { localDate: "2026-11-19" }),
        seedItem("Send the tax form", { localDate: "2026-11-14", completed: true }),
      ),
    );
    await goTo(user, "Reminders");

    await filterBy(user, "Overdue");
    const overdue = await screen.findByRole("list", { name: "Overdue" });
    expect(await within(overdue).findByText("Pay the electricity bill")).toBeInTheDocument();
    expect(within(overdue).getAllByRole("listitem")).toHaveLength(1);
    expect(within(overdue).getByText("Overdue")).toBeInTheDocument();

    await filterBy(user, "Upcoming");
    const upcoming = await screen.findByRole("list", { name: "Upcoming" });
    expect(await within(upcoming).findByText("Dentist appointment")).toBeInTheDocument();
    expect(within(upcoming).getByText("In 2 days")).toBeInTheDocument();
    expect(within(upcoming).getAllByRole("listitem")).toHaveLength(1);

    await filterBy(user, "Completed");
    const completed = await screen.findByRole("list", { name: "Completed" });
    expect(await within(completed).findByText("Send the tax form")).toBeInTheDocument();
    expect(within(completed).getAllByRole("listitem")).toHaveLength(1);
  });

  it("filters by category chips built from the real categories", async () => {
    const { user, api } = await renderApp((s) =>
      s.items.push(
        seedItem("Transfer the rent", { categoryId: categoryId("Payments") }),
        seedItem("Gym"),
      ),
    );
    await api.createCategory({ name: "Car", defaultTimeMode: "floating" });
    await goTo(user, "Reminders");

    const chips = screen.getByRole("navigation", { name: "Filter by category" });
    expect(await within(chips).findByRole("link", { name: "Car" })).toBeInTheDocument();
    await user.click(within(chips).getByRole("link", { name: "Payments" }));

    const list = await screen.findByRole("list", { name: "All, Payments" });
    expect(within(list).getByText("Transfer the rent")).toBeInTheDocument();
    expect(within(list).queryByText("Gym")).not.toBeInTheDocument();
    expect(within(list).getByText("Payments")).toHaveClass("pill");
  });

  it("summarises recurrence and time zone handling on each row", async () => {
    const { user } = await renderApp((s) => {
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
    const list = await screen.findByRole("list", { name: "All" });

    const rent = (await within(list).findByText("Transfer the rent")).closest("li")!;
    expect(within(rent).getByText("Every month on the 31st")).toBeInTheDocument();
    expect(within(rent).getByText("Floating")).toBeInTheDocument();

    const birthday = within(list).getByText("Sister's birthday").closest("li")!;
    expect(within(birthday).getByText("Every year on Feb 29")).toBeInTheDocument();
    expect(within(birthday).getByText(`Fixed, ${ZONE}`)).toBeInTheDocument();
  });

  it("counts what is due today or overdue in the sidebar", async () => {
    await renderApp((s) =>
      s.items.push(
        seedItem("Today thing"),
        seedItem("Late thing", { localDate: "2026-11-10" }),
        seedItem("Later thing", { localDate: "2026-11-25" }),
      ),
    );
    expect(
      await within(mainNav()).findByRole("link", { name: "Reminders 2 due" }),
    ).toBeInTheDocument();
  });
});

describe("overview and agenda", () => {
  it("summarises today from real data and checks items off", async () => {
    const { user } = await renderApp((s) =>
      s.items.push(
        seedItem("Pick up the prescription", { localTime: "16:30" }),
        seedItem("Water the plants", { localTime: "08:30", completed: true }),
      ),
    );

    expect(await screen.findByRole("heading", { name: "Good morning" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: /1 thing today/ })).toBeInTheDocument();
    expect(screen.getByText("1 of 2 done")).toBeInTheDocument();
    const glance = screen.getByRole("list", { name: "Today" });
    expect(within(glance).getAllByRole("listitem")).toHaveLength(2);

    const checkIn = screen.getByRole("list", { name: "Check-in" });
    await user.click(
      within(checkIn).getByRole("checkbox", { name: 'Mark "Pick up the prescription" as done' }),
    );
    expect(await screen.findByText("2 of 2 done")).toBeInTheDocument();
  });

  it("shows each tile with its own heading", async () => {
    await renderApp((s) => s.items.push(seedItem("Pick up the prescription", { localTime: "16:30" })));
    for (const name of ["Next up", "Today", "Check-in", "This week", "Sync review"]) {
      expect(await screen.findByRole("heading", { name })).toBeInTheDocument();
    }
    expect(screen.getByRole("button", { name: "New reminder" })).toBeInTheDocument();
  });

  it("lists earlier overdue items once, in Overdue only", async () => {
    await renderApp((s) =>
      s.items.push(seedItem("Reply to the landlord", { localDate: "2026-11-16", localTime: "18:00" })),
    );
    const overdue = await screen.findByRole("list", { name: "Overdue" });
    expect(within(overdue).getByText("Reply to the landlord")).toBeInTheDocument();
    expect(
      within(screen.getByRole("region", { name: "Check-in" })).queryByText("Reply to the landlord"),
    ).not.toBeInTheDocument();
  });

  it("counts a daily reminder on every day of the week tile", async () => {
    await renderApp((s) =>
      s.items.push(seedItem("Take vitamin D", { localTime: "20:00", recurrence: { frequency: "daily" } })),
    );
    const week = await screen.findByRole("list", { name: "This week" });
    expect(within(week).getAllByText("1")).toHaveLength(7);
  });

  it("marks today in the week tile without relying on colour", async () => {
    await renderApp();
    const week = await screen.findByRole("list", { name: "This week" });
    const days = within(week).getAllByRole("listitem");
    expect(days[0]).toHaveAttribute("aria-current", "date");
    expect(days.filter((d) => d.hasAttribute("aria-current"))).toHaveLength(1);
  });

  it("shows honest empty tiles with no data", async () => {
    await renderApp();
    expect(await screen.findByText("Your week is clear")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Overdue" })).not.toBeInTheDocument();
    expect(screen.getByText("Every device agrees")).toBeInTheDocument();
  });

  it("shows the selected day's items, including repeats, in the agenda", async () => {
    const { user } = await renderApp((s) =>
      s.items.push(
        seedItem("Gym", {
          localDate: "2026-11-02",
          localTime: "07:00",
          recurrence: { frequency: "weekly", weekdays: ["mon", "thu"] },
        }),
        seedItem("Dentist appointment", { localDate: "2026-11-19", localTime: "10:30" }),
      ),
    );
    await goTo(user, "Agenda");

    const days = await screen.findByRole("group", { name: "Days of the week" });
    expect(within(days).getByRole("button", { name: /Tuesday, November 17/ })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await user.click(within(days).getByRole("button", { name: /Thursday, November 19, 2 items/ }));

    const day = await screen.findByRole("list", { name: "Thursday, November 19" });
    const titles = within(day)
      .getAllByRole("button")
      .map((b) => b.textContent);
    expect(titles).toEqual(["Gym", "Dentist appointment"]);
  });
});

describe("repeating reminders", () => {
  const vitamins = () =>
    seedItem("Take vitamin D", {
      localDate: "2026-11-01",
      localTime: "21:00",
      recurrence: { frequency: "daily" },
    });
  /** Tuesday 17 Nov and Wednesday 18 Nov 2026 in Madrid. */
  const TUESDAY = { from: "2026-11-16T23:00:00Z", to: "2026-11-17T23:00:00Z" };
  const WEDNESDAY = { from: "2026-11-17T23:00:00Z", to: "2026-11-18T23:00:00Z" };
  const doneOn = async (api: Awaited<ReturnType<typeof renderApp>>["api"], day: typeof TUESDAY) =>
    (await api.occurrencesInRange(day)).map((o) => o.completed);

  it("Done in the list marks only that occurrence and moves on to the next one", async () => {
    const { user, api } = await renderApp((s) => s.items.push(vitamins()));
    await goTo(user, "Reminders");
    await filterBy(user, "Today");
    const today = await screen.findByRole("list", { name: "Today" });

    await user.click(
      await within(today).findByRole("checkbox", { name: 'Mark "Take vitamin D" as done' }),
    );

    expect(await screen.findByText(/"Take vitamin D" marked done for/)).toBeInTheDocument();
    await waitFor(() => expect(within(today).queryByText("Take vitamin D")).not.toBeInTheDocument());
    expect(await doneOn(api, TUESDAY)).toEqual([true]);
    expect(await doneOn(api, WEDNESDAY)).toEqual([false]);

    await filterBy(user, "Upcoming");
    const upcoming = await screen.findByRole("list", { name: "Upcoming" });
    const row = (await within(upcoming).findByText("Take vitamin D")).closest("li")!;
    expect(within(row).getByText("Tomorrow")).toBeInTheDocument();
    expect(within(row).getByRole("checkbox")).not.toBeChecked();

    await filterBy(user, "Completed");
    expect(await screen.findByText("Nothing completed yet.")).toBeInTheDocument();
  });

  it("Undo reopens the occurrence that was just marked done", async () => {
    const { user, api } = await renderApp((s) => s.items.push(vitamins()));
    await goTo(user, "Reminders");
    await filterBy(user, "Today");
    const today = await screen.findByRole("list", { name: "Today" });
    await user.click(
      await within(today).findByRole("checkbox", { name: 'Mark "Take vitamin D" as done' }),
    );
    await waitFor(() => expect(within(today).queryByText("Take vitamin D")).not.toBeInTheDocument());

    await user.click(await screen.findByRole("button", { name: "Undo" }));

    // The emptied list was replaced by a message; it comes back with the reminder.
    const reopened = await screen.findByRole("list", { name: "Today" });
    expect(await within(reopened).findByText("Take vitamin D")).toBeInTheDocument();
    expect(await doneOn(api, TUESDAY)).toEqual([false]);
    expect(await screen.findByText('"Take vitamin D" is open again')).toBeInTheDocument();
  });

  it("checks one occurrence off in the overview and can uncheck it", async () => {
    const { user, api } = await renderApp((s) => s.items.push(vitamins()));

    const checkIn = await screen.findByRole("list", { name: "Check-in" });
    expect(screen.getByText("0 of 1 done")).toBeInTheDocument();
    await user.click(
      within(checkIn).getByRole("checkbox", { name: 'Mark "Take vitamin D" as done' }),
    );
    expect(await screen.findByText("1 of 1 done")).toBeInTheDocument();
    expect(await doneOn(api, WEDNESDAY)).toEqual([false]);

    await user.click(
      await within(checkIn).findByRole("checkbox", { name: 'Mark "Take vitamin D" as not done' }),
    );
    expect(await screen.findByText("0 of 1 done")).toBeInTheDocument();
    expect(await doneOn(api, TUESDAY)).toEqual([false]);
  });

  it("shows each day's own done state in the agenda", async () => {
    const { user, api } = await renderApp((s) => s.items.push(vitamins()));
    const [item] = await api.listItems({ filter: "all" });
    await api.setOccurrenceCompleted(item.id, "2026-11-17T20:00:00Z", true);
    await goTo(user, "Agenda");

    const tuesday = await screen.findByRole("list", { name: "Tuesday, November 17" });
    expect(
      within(tuesday).getByRole("button", { name: /^Take vitamin D\s*\(done\)$/ }),
    ).toBeInTheDocument();

    const days = screen.getByRole("group", { name: "Days of the week" });
    await user.click(within(days).getByRole("button", { name: /Wednesday, November 18/ }));
    const wednesday = await screen.findByRole("list", { name: "Wednesday, November 18" });
    expect(within(wednesday).getByRole("button", { name: "Take vitamin D" })).toBeInTheDocument();
  });

  it("refuses to mark a single occurrence of a one-off reminder", async () => {
    const { api } = await renderApp((s) => s.items.push(seedItem("Call the bank")));
    const [item] = await api.listItems({ filter: "all" });
    await expect(api.setOccurrenceCompleted(item.id, item.dueAt!, true)).rejects.toMatchObject({
      code: "invalid_input",
    });
  });
});

describe("sync review", () => {
  it("shows both versions of a field and keeps the other device's", async () => {
    const { user, api } = await renderApp((s) => {
      const item = seedItem("Dentist appointment", { notes: "Bring the insurance card" });
      s.items.push(item);
      s.conflicts.push(itemTextConflict(1, item, "notes", "Bring the insurance card and X-rays"));
    });

    expect(
      await within(mainNav()).findByRole("link", { name: "Sync review 1 to review" }),
    ).toBeInTheDocument();
    await goTo(user, "Sync review");

    const card = await screen.findByRole("article", { name: /Dentist appointment/ });
    expect(within(card).getByText("Reminder · Notes")).toBeInTheDocument();
    const [local, remote] = within(card).getAllByRole("definition");
    expect(within(card).getByText("This device")).toBeInTheDocument();
    expect(within(card).getByText("Other device")).toBeInTheDocument();
    expect(local).toHaveTextContent("Bring the insurance card");
    expect(remote.querySelector("mark")).toHaveTextContent("and X-rays");
    expect(within(card).queryByRole("button", { name: /both/i })).not.toBeInTheDocument();

    await user.click(within(card).getByRole("button", { name: "Keep the other device's" }));

    await waitFor(() => expect(card).not.toBeInTheDocument());
    expect(await screen.findByText(/Nothing to review/)).toBeInTheDocument();
    expect(within(mainNav()).getByRole("link", { name: "Sync review" })).toBeInTheDocument();
    const [item] = await api.listItems({ filter: "all" });
    expect(item.notes).toBe("Bring the insurance card and X-rays");
  });

  it("explains a conflict about one day of a repeating reminder", async () => {
    const { user } = await renderApp((s) => {
      s.conflicts.push({
        conflict: {
          id: 7,
          recordType: "occurrence",
          recordId: crypto.randomUUID(),
          recordTitle: "Take vitamin D, Tue 17 Nov 2026",
          fieldLabel: "Completion",
          localValue: "Not done",
          remoteValue: "Done",
          resolvable: true,
          kind: "field",
          deletedOn: null,
        },
        apply: () => {},
      });
    });
    await goTo(user, "Sync review");

    const card = await screen.findByRole("article", { name: /Take vitamin D, Tue 17 Nov 2026/ });
    expect(
      within(card).getByText("One day of a repeating reminder · Completion"),
    ).toBeInTheDocument();
    expect(
      within(card).getByText("The completion changed on both devices while offline."),
    ).toBeInTheDocument();
    const [local, remote] = within(card).getAllByRole("definition");
    expect(local).toHaveTextContent("Not done");
    expect(remote).toHaveTextContent("Done");
  });

  it("keeps this device's date when chosen", async () => {
    const { user, api } = await renderApp((s) => {
      const item = seedItem("Pay the electricity bill", { localDate: "2026-11-18" });
      s.items.push(item);
      s.conflicts.push(
        itemDateConflict(2, item, { localDate: "2026-11-20", localTime: "18:00" }, ZONE),
      );
    });
    await goTo(user, "Sync review");
    const card = await screen.findByRole("article", { name: /Pay the electricity bill/ });
    expect(within(card).getByText("Reminder · Date and time")).toBeInTheDocument();

    await user.click(within(card).getByRole("button", { name: "Keep this device's" }));
    await waitFor(() => expect(card).not.toBeInTheDocument());
    const [item] = await api.listItems({ filter: "all" });
    expect(item.localDate).toBe("2026-11-18");
  });

  it("resolves deleted-versus-edited with Keep it or Delete it", async () => {
    const { user, api } = await renderApp((s) => {
      const kept = seedItem("Follow up on the application");
      const gone = seedItem("Cancel the gym plan");
      s.items.push(kept, gone);
      s.conflicts.push(
        itemDeleteConflict(1, kept, "remote", ["Notes"]),
        itemDeleteConflict(2, gone, "local", ["Title"]),
      );
    });
    await goTo(user, "Sync review");

    const keepCard = await screen.findByRole("article", { name: /Follow up on the application/ });
    expect(
      within(keepCard).getByText("Deleted on one device, edited on the other."),
    ).toBeInTheDocument();
    expect(
      within(keepCard).queryByRole("button", { name: /device's/ }),
    ).not.toBeInTheDocument();
    await user.click(within(keepCard).getByRole("button", { name: "Keep it" }));
    await waitFor(() => expect(keepCard).not.toBeInTheDocument());

    const deleteCard = screen.getByRole("article", { name: /Cancel the gym plan/ });
    await user.click(within(deleteCard).getByRole("button", { name: "Delete it" }));
    await waitFor(() => expect(deleteCard).not.toBeInTheDocument());

    const titles = (await api.listItems({ filter: "all" })).map((i) => i.title);
    expect(titles).toEqual(["Follow up on the application"]);
  });
});

describe("settings", () => {
  async function openCategories(user: User) {
    await goTo(user, "Settings");
    const sections = screen.getByRole("navigation", { name: "Settings sections" });
    await user.click(within(sections).getByRole("link", { name: "Categories" }));
    return screen.findByRole("list", { name: "Categories" });
  }

  it("adds, renames, re-defaults and deletes categories", async () => {
    const { user, api } = await renderApp();
    expect(within(mainNav()).queryByRole("link", { name: /Categories/ })).not.toBeInTheDocument();
    await openCategories(user);

    await user.click(screen.getByRole("button", { name: "Add category" }));
    expect(screen.getByLabelText("New category")).toHaveAccessibleDescription(/needs a name/);

    await user.type(screen.getByLabelText("New category"), "Car");
    await user.selectOptions(screen.getByRole("combobox", { name: "Default time" }), "Fixed");
    await user.click(screen.getByRole("button", { name: "Add category" }));
    const list = screen.getByRole("list", { name: "Categories" });
    expect(await within(list).findByText("Car")).toBeInTheDocument();

    await user.click(within(list).getByRole("button", { name: "Rename Car" }));
    const rename = within(list).getByLabelText("New name for Car");
    await user.clear(rename);
    await user.type(rename, "Car and bike");
    await user.click(within(list).getByRole("button", { name: "Save" }));
    expect(await within(list).findByText("Car and bike")).toBeInTheDocument();

    await user.selectOptions(
      within(list).getByRole("combobox", { name: "Default time for Car and bike" }),
      "Floating",
    );
    await waitFor(async () => {
      const car = (await api.listCategories()).find((c) => c.name === "Car and bike");
      expect(car?.defaultTimeMode).toBe("floating");
    });

    await user.click(within(list).getByRole("button", { name: "Delete Car and bike" }));
    await user.click(within(list).getByRole("button", { name: "Delete Car and bike" }));
    await waitFor(() => expect(within(list).queryByText("Car and bike")).not.toBeInTheDocument());
  });

  it("offers only real settings switches", async () => {
    const { user } = await renderApp();
    await goTo(user, "Settings");

    expect(await screen.findByRole("switch", { name: "Start at login" })).toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: /cellular|birthday|payment/i })).not.toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: "Native notifications" })).not.toBeInTheDocument();
  });
});

describe("github", () => {
  it("shows a not-connected state without pretend data", async () => {
    const { user } = await renderApp();
    await goTo(user, "GitHub");

    expect(await screen.findByText("Not connected")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Connect GitHub" })).toBeEnabled();
    expect(screen.queryByRole("region", { name: "Your repositories" })).not.toBeInTheDocument();
    expect(screen.queryByText(/Reviewed this week/)).not.toBeInTheDocument();
  });
});
