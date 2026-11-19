import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "../../app/App";
import { createInMemoryApi, defaultCategories, type InMemoryOptions } from "../../shared/api/inMemoryApi";
import type { NotificationStatus } from "../../shared/api/types";
import { describeReminders } from "./reminderText";

const ZONE = "Europe/Madrid";
/** Tuesday 17 Nov 2026, 10:00 in Madrid. */
const NOW = new Date("2026-11-17T09:00:00Z");

beforeEach(() => {
  window.location.hash = "";
});

async function setup(options: InMemoryOptions = {}) {
  const api = createInMemoryApi({
    now: () => NOW,
    currentZone: () => ZONE,
    autoSyncMs: null,
    seed: ({ newId }) => ({
      categories: defaultCategories(),
      items: [
        {
          id: newId(),
          kind: "reminder",
          title: "Water the plants",
          notes: null,
          categoryId: null,
          localDate: "2026-11-18",
          localTime: "09:30",
          timeZone: ZONE,
          timeMode: "floating",
          recurrence: null,
          completed: false,
          deleted: false,
        },
      ],
      conflicts: [],
    }),
    ...options,
  });
  render(<App env={{ api, zone: () => ZONE, now: () => NOW }} />);
  await screen.findByRole("navigation", { name: "Main" });
  return { api, user: userEvent.setup() };
}

async function openSettings(user: ReturnType<typeof userEvent.setup>) {
  const nav = screen.getByRole("navigation", { name: "Main" });
  await user.click(within(nav).getByRole("link", { name: /^Settings/ }));
  return screen.findByRole("region", { name: "Reminders and notifications" });
}

describe("reminder status text", () => {
  const status = (s: Partial<NotificationStatus>): NotificationStatus => ({
    state: "running",
    nextAt: null,
    ...s,
  });

  it("names the next reminder relative to today", () => {
    expect(describeReminders(status({ nextAt: "2026-11-18T08:30:00Z" }), NOW, ZONE)).toMatchObject({
      label: "On",
      tone: "ok",
      detail: expect.stringMatching(/^Next reminder: tomorrow at 09:30/i),
    });
    expect(describeReminders(status({}), NOW, ZONE).detail).toBe("No upcoming reminders.");
  });

  it("explains each state that keeps reminders from arriving", () => {
    expect(describeReminders(status({ state: "paused" }), NOW, ZONE)).toMatchObject({
      label: "Paused",
      tone: "attention",
      title: "Reminders paused",
    });
    expect(describeReminders(status({ state: "permission_denied" }), NOW, ZONE)).toMatchObject({
      label: "Blocked",
      tone: "attention",
    });
    expect(describeReminders(status({ state: "unsupported" }), NOW, ZONE).label).toBe("Not available");
  });
});

describe("reminders and notifications settings", () => {
  it("shows that reminders are running and when the next one is", async () => {
    const { user } = await setup();
    const section = await openSettings(user);

    expect(await within(section).findByText("On")).toBeInTheDocument();
    expect(within(section).getByText(/Next reminder: tomorrow at 09:30/i)).toBeInTheDocument();
    expect(within(section).queryByRole("alert")).not.toBeInTheDocument();
  });

  it("warns clearly when reminders are paused", async () => {
    const { user } = await setup({ reminders: { state: "paused" } });
    const section = await openSettings(user);

    const alert = await within(section).findByRole("alert");
    expect(alert).toHaveTextContent("Reminders paused");
    expect(alert).toHaveTextContent(/will not appear/);
  });

  it("explains how to allow notifications when they are blocked", async () => {
    const { user } = await setup({ reminders: { state: "permission_denied" } });
    const section = await openSettings(user);

    expect(await within(section).findByText("Blocked")).toBeInTheDocument();
    expect(within(section).getByText(/Allow notifications for daymark/)).toBeInTheDocument();
  });

  it("follows status changes after an edit", async () => {
    const { api, user } = await setup();
    const section = await openSettings(user);
    await within(section).findByText(/Next reminder: tomorrow/i);

    await api.createItem({
      kind: "reminder",
      title: "Sooner",
      localDate: "2026-11-17",
      localTime: "18:00",
      timeZone: ZONE,
      timeMode: "floating",
    });
    // 24-hour or 12-hour clock, depending on the runtime's locale.
    expect(
      await within(section).findByText(/Next reminder: today at (18:00|0?6:00\W*p\W*m)/i),
    ).toBeInTheDocument();
  });

  it("turns start at login on and off, off by default", async () => {
    const { api, user } = await setup();
    const section = await openSettings(user);

    const toggle = await within(section).findByRole("switch", { name: "Start at login" });
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "false"));
    expect(toggle).toHaveAccessibleDescription(/tray/);

    await user.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
    expect(await api.getAutostart()).toBe(true);

    toggle.focus();
    await user.keyboard(" ");
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "false"));
    expect(await api.getAutostart()).toBe(false);
  });

  it("hides the tray and start-at-login on a build without them (Android)", async () => {
    const { user } = await setup({
      capabilities: { tray: false, autostart: false, systemScheduledReminders: true },
    });
    const section = await openSettings(user);
    expect(await within(section).findByText(/arrive even when daymark is closed/)).toBeInTheDocument();
    expect(within(section).queryByRole("switch", { name: "Start at login" })).not.toBeInTheDocument();
    expect(within(section).queryByText(/tray/i)).not.toBeInTheDocument();
  });

  it("does not point at the tray when reminders are paused on a build without one", () => {
    const paused: NotificationStatus = { state: "paused", nextAt: null };
    expect(describeReminders(paused, NOW, ZONE, false).detail).not.toMatch(/tray/);
    expect(describeReminders(paused, NOW, ZONE).detail).toMatch(/tray/);
  });

  it("does not offer placeholder notification switches", async () => {
    const { user } = await setup();
    const section = await openSettings(user);
    await within(section).findByRole("switch", { name: "Start at login" });
    expect(within(section).getAllByRole("switch")).toHaveLength(1);
    expect(within(section).queryByText(/Coming soon/)).not.toBeInTheDocument();
  });
});

describe("overview", () => {
  it("shows a compact banner while reminders are paused", async () => {
    await setup({ reminders: { state: "paused" } });
    const banner = await screen.findByRole("alert", { name: "Reminders paused" });
    expect(within(banner).getByRole("link", { name: "Check settings" })).toHaveAttribute(
      "href",
      "#/settings?section=preferences",
    );
  });

  it("shows no banner while reminders run", async () => {
    await setup();
    await screen.findByText("Water the plants");
    expect(screen.queryByRole("alert", { name: "Reminders paused" })).not.toBeInTheDocument();
  });
});
