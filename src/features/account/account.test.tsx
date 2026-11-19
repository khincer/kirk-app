import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "../../app/App";
import { createInMemoryApi, defaultCategories, type InMemoryOptions } from "../../shared/api/inMemoryApi";
import type { ItemInput, OrganizerApi } from "../../shared/api/types";
import { memoryPreferenceStore } from "../../shared/preferences/preferences";

const ZONE = "Europe/Madrid";
const NOW = new Date("2026-11-17T09:00:00Z");

function setup(options: InMemoryOptions = {}) {
  const network = options.network ?? { online: true };
  const api = createInMemoryApi({
    now: () => NOW,
    currentZone: () => ZONE,
    autoSyncMs: null,
    seed: () => ({ categories: defaultCategories(), items: [], conflicts: [] }),
    ...options,
    network,
  });
  render(
    <App env={{ api, zone: () => ZONE, now: () => NOW, preferences: memoryPreferenceStore() }} />,
  );
  return { api, network, user: userEvent.setup() };
}

const reminder = (title: string): ItemInput => ({
  kind: "reminder",
  title,
  localDate: "2026-11-18",
  localTime: "09:00",
  timeZone: ZONE,
  timeMode: "floating",
});

async function signInForm() {
  return screen.findByRole("form", { name: "Your life, in view." });
}

async function openAccountSettings(user: ReturnType<typeof userEvent.setup>) {
  window.location.hash = "#/settings?section=account";
  return screen.findByRole("region", { name: "Account" }).catch(async () => {
    await user.click(screen.getByRole("link", { name: "Account" }));
    return screen.findByRole("region", { name: "Account" });
  });
}

async function addPendingChange(api: OrganizerApi, title = "Call the bank") {
  await api.createItem(reminder(title));
}

beforeEach(() => {
  window.location.hash = "";
});

describe("signed-out gate", () => {
  it("shows only the sign-in screen until the user signs in", async () => {
    const { user } = setup({ signedInAs: null });
    const form = await signInForm();
    expect(screen.queryByRole("navigation", { name: "Main" })).not.toBeInTheDocument();

    const email = within(form).getByLabelText("Email address");
    const password = within(form).getByLabelText("Password");
    expect(email).toHaveAttribute("type", "email");
    expect(email).toHaveAttribute("autocomplete", "username");
    expect(password).toHaveAttribute("type", "password");
    expect(password).toHaveAttribute("autocomplete", "current-password");
    expect(email).toBeRequired();
    expect(password).toBeRequired();

    await user.type(email, "me@example.com");
    await user.type(password, "long enough");
    await user.click(within(form).getByRole("button", { name: "Sign in" }));

    expect(await screen.findByRole("navigation", { name: "Main" })).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Your life, in view." })).not.toBeInTheDocument();
  });

  it("explains wrong credentials and keeps the screen", async () => {
    const { user } = setup({ signedInAs: null });
    const form = await signInForm();
    await user.type(within(form).getByLabelText("Email address"), "me@example.com");
    await user.type(within(form).getByLabelText("Password"), "short");
    await user.click(within(form).getByRole("button", { name: "Sign in" }));

    expect(await within(form).findByRole("alert")).toHaveTextContent(
      "That email and password don't match an account.",
    );
    expect(form).toHaveAccessibleDescription(/don't match an account/);
    expect(screen.queryByRole("navigation", { name: "Main" })).not.toBeInTheDocument();
  });

  it("says when signing in fails because the device is offline", async () => {
    const { user } = setup({ signedInAs: null, network: { online: false } });
    const form = await signInForm();
    await user.type(within(form).getByLabelText("Email address"), "me@example.com");
    await user.type(within(form).getByLabelText("Password"), "long enough");
    await user.click(within(form).getByRole("button", { name: "Sign in" }));

    expect(await within(form).findByRole("alert")).toHaveTextContent(/You're offline/);
  });

  it("shows that sync is not configured and disables the form", async () => {
    setup({ configured: false });
    const form = await signInForm();
    expect(within(form).getByText("Sync is not configured")).toBeInTheDocument();
    expect(within(form).getByLabelText("Email address")).toBeDisabled();
    expect(within(form).getByRole("button", { name: "Sign in" })).toBeDisabled();
  });
});

describe("create an account", () => {
  it("switches to sign-up with a new-password field and signs in", async () => {
    const { user } = setup({ signedInAs: null });
    const form = await signInForm();
    await user.click(within(form).getByRole("button", { name: "Create an account" }));

    const signUp = screen.getByRole("form", { name: "Create your account" });
    const password = within(signUp).getByLabelText("Password");
    expect(password).toHaveAttribute("autocomplete", "new-password");
    expect(password).toHaveAccessibleDescription("At least 8 characters.");

    await user.type(within(signUp).getByLabelText("Email address"), "new@example.com");
    await user.type(password, "a fresh password");
    await user.click(within(signUp).getByRole("button", { name: "Create account" }));

    expect(await screen.findByRole("navigation", { name: "Main" })).toBeInTheDocument();
  });

  it("asks to confirm the email when the server requires it, then to sign in", async () => {
    const { user } = setup({ signedInAs: null, emailConfirmation: true });
    const form = await signInForm();
    await user.click(within(form).getByRole("button", { name: "Create an account" }));
    const signUp = screen.getByRole("form", { name: "Create your account" });
    await user.type(within(signUp).getByLabelText("Email address"), "new@example.com");
    await user.type(within(signUp).getByLabelText("Password"), "a fresh password");
    await user.click(within(signUp).getByRole("button", { name: "Create account" }));

    expect(await within(signUp).findByRole("alert")).toHaveTextContent(
      /Check your inbox.*confirm.*then sign in/i,
    );
    await user.click(within(signUp).getByRole("button", { name: "Sign in instead" }));
    const signIn = screen.getByRole("form", { name: "Your life, in view." });
    // The fields keep what was typed for the sign-up.
    expect(within(signIn).getByLabelText("Email address")).toHaveValue("new@example.com");
    const password = within(signIn).getByLabelText("Password");
    await user.clear(password);
    await user.type(password, "a fresh password");
    await user.click(within(signIn).getByRole("button", { name: "Sign in" }));
    expect(await within(signIn).findByRole("alert")).toHaveTextContent(
      /Confirm your email first/,
    );
  });

  it("offers to sign in when the email already has an account", async () => {
    const { user, api } = setup();
    await screen.findByRole("navigation", { name: "Main" });
    await api.signOut("discard");
    const form = await signInForm();
    await user.click(within(form).getByRole("button", { name: "Create an account" }));
    const signUp = screen.getByRole("form", { name: "Create your account" });
    await user.type(within(signUp).getByLabelText("Email address"), "you@example.com");
    await user.type(within(signUp).getByLabelText("Password"), "a fresh password");
    await user.click(within(signUp).getByRole("button", { name: "Create account" }));

    expect(await within(signUp).findByRole("alert")).toHaveTextContent(/already an account/);
    await user.click(within(signUp).getByRole("button", { name: "Sign in instead" }));
    expect(screen.getByRole("form", { name: "Your life, in view." })).toBeInTheDocument();
  });
});

describe("sync indicator", () => {
  function indicator() {
    return screen.getByRole("button", { name: /^(Synced|Syncing|Offline|Not synced yet|Needs attention)/ });
  }

  it("follows the sync state and syncs when selected", async () => {
    const { api, network, user } = setup();
    await screen.findByRole("navigation", { name: "Main" });
    expect(indicator()).toHaveTextContent("Synced");

    await addPendingChange(api);
    await waitFor(() => expect(indicator()).toHaveTextContent("Not synced yet"));
    expect(indicator()).toHaveAccessibleDescription(/1 change waiting to sync/);

    network.online = false;
    await user.click(indicator());
    await waitFor(() => expect(indicator()).toHaveTextContent("Offline"));
    expect(indicator()).toHaveAccessibleDescription(/1 change will sync when you're back online/);

    network.online = true;
    await user.click(indicator());
    await waitFor(() => expect(indicator()).toHaveTextContent("Synced"));
    expect(indicator()).toHaveAccessibleDescription(/Synced just now/);
  });

  it("asks for attention while changes wait for review", async () => {
    setup({
      seed: () => ({
        categories: defaultCategories(),
        items: [],
        conflicts: [
          {
            conflict: {
              id: 1,
              recordType: "item",
              recordId: "x",
              recordTitle: "Dentist",
              fieldLabel: "Title",
              localValue: "A",
              remoteValue: "B",
              resolvable: true,
              kind: "field",
              deletedOn: null,
            },
            apply: () => {},
          },
        ],
      }),
    });
    await screen.findByRole("navigation", { name: "Main" });
    expect(indicator()).toHaveTextContent("Needs attention");
  });
});

describe("settings account section", () => {
  it("shows the account, the sync status and syncs on demand", async () => {
    const { api, user } = setup();
    await screen.findByRole("navigation", { name: "Main" });
    await addPendingChange(api);
    const section = await openAccountSettings(user);

    expect(within(section).getByText("you@example.com")).toBeInTheDocument();
    expect(within(section).getByText("1 change waiting to sync.")).toBeInTheDocument();
    await user.click(within(section).getByRole("button", { name: "Sync now" }));
    expect(await within(section).findByText("Synced just now.")).toBeInTheDocument();
  });
});

describe("sign-out dialog", () => {
  async function openSignOut(user: ReturnType<typeof userEvent.setup>) {
    const section = await openAccountSettings(user);
    await user.click(within(section).getByRole("button", { name: "Sign out" }));
    return screen.findByRole("dialog");
  }

  it("with nothing pending asks for a simple confirmation", async () => {
    const { user } = setup();
    await screen.findByRole("navigation", { name: "Main" });
    const dialog = await openSignOut(user);

    expect(dialog).toHaveAccessibleName("Sign out of daymark?");
    expect(await within(dialog).findByText(/This device's copy is erased/)).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Discard and sign out" })).not.toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();

    await user.click(within(dialog).getByRole("button", { name: "Sign out" }));
    expect(await signInForm()).toBeInTheDocument();
  });

  it("with pending changes offers to sync first or discard", async () => {
    const { api, user } = setup();
    await screen.findByRole("navigation", { name: "Main" });
    await addPendingChange(api);
    const dialog = await openSignOut(user);

    expect(await within(dialog).findByText("1 change")).toBeInTheDocument();
    expect(dialog).toHaveAccessibleName("Sign out with unsynced changes?");
    expect(within(dialog).getByRole("button", { name: "Discard and sign out" })).toHaveClass("danger");

    await user.click(within(dialog).getByRole("button", { name: "Sync now, then sign out" }));
    expect(await signInForm()).toBeInTheDocument();
    expect(await api.listItems({ filter: "all" })).toHaveLength(0);
    expect((await api.getSession()).state).toBe("signed_out");
  });

  it("keeps everything when syncing first fails offline, then discards on request", async () => {
    const { api, network, user } = setup();
    await screen.findByRole("navigation", { name: "Main" });
    await addPendingChange(api, "Unsynced errand");
    network.online = false;
    const dialog = await openSignOut(user);
    await within(dialog).findByText("1 change");

    await user.click(within(dialog).getByRole("button", { name: "Sync now, then sign out" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/could not sync/);
    expect(await api.listItems({ filter: "all" })).toHaveLength(1);
    expect((await api.getSession()).state).toBe("signed_in");

    await user.click(within(dialog).getByRole("button", { name: "Discard and sign out" }));
    expect(await signInForm()).toBeInTheDocument();
    expect(await api.listItems({ filter: "all" })).toHaveLength(0);
  });
});
