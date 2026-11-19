import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "../../app/App";
import {
  createInMemoryApi,
  defaultCategories,
  SAMPLE_GITHUB_CODE,
  SAMPLE_GITHUB_LOGIN,
  type InMemoryOptions,
} from "../../shared/api/inMemoryApi";
import { memoryPreferenceStore } from "../../shared/preferences/preferences";

const ZONE = "Europe/Madrid";
/** Tuesday 17 Nov 2026, 10:00 in Madrid. */
const NOW = new Date("2026-11-17T09:00:00Z");

beforeEach(() => {
  window.location.hash = "";
});

async function setup(options: InMemoryOptions = {}) {
  const opened: string[] = [];
  const network = options.network ?? { online: true };
  const api = createInMemoryApi({
    now: () => NOW,
    currentZone: () => ZONE,
    autoSyncMs: null,
    seed: () => ({ categories: defaultCategories(), items: [], conflicts: [] }),
    openUrl: (url) => opened.push(url),
    network,
    ...options,
    github: { authorizeAfterMs: null, ...options.github },
  });
  render(<App env={{ api, zone: () => ZONE, now: () => NOW, preferences: memoryPreferenceStore() }} />);
  await screen.findByRole("navigation", { name: "Main" });
  return { api, opened, network, user: userEvent.setup() };
}

type User = ReturnType<typeof userEvent.setup>;

async function openGitHub(user: User) {
  const nav = screen.getByRole("navigation", { name: "Main" });
  await user.click(within(nav).getByRole("link", { name: /^GitHub/ }));
  return screen.findByRole("heading", { level: 1, name: "GitHub" });
}

async function openConnections(user: User) {
  const nav = screen.getByRole("navigation", { name: "Main" });
  await user.click(within(nav).getByRole("link", { name: /^Settings/ }));
  await user.click(screen.getByRole("link", { name: "Connections" }));
  return screen.findByRole("region", { name: "Connected services" });
}

describe("GitHub page", () => {
  it("says when this build has no GitHub App", async () => {
    const { user } = await setup({ github: { configured: false } });
    await openGitHub(user);

    expect(await screen.findByText("GitHub is not configured in this build")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Connect GitHub" })).not.toBeInTheDocument();
  });

  it("connects through the device code and shows repositories and reviews", async () => {
    const { api, opened, user } = await setup();
    await openGitHub(user);
    await user.click(await screen.findByRole("button", { name: "Connect GitHub" }));

    const code = await screen.findByLabelText("Your code");
    expect(code).toHaveTextContent(SAMPLE_GITHUB_CODE);
    expect(screen.getByText(/expires at 10:15/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Copy code" }));
    expect(await navigator.clipboard.readText()).toBe(SAMPLE_GITHUB_CODE);
    expect(screen.getByRole("button", { name: "Copied" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Open github.com/login/device" }));
    expect(opened).toEqual(["https://github.com/login/device"]);

    act(() => api.simulateGitHubAuthorized());

    expect(await screen.findByText(`Connected as ${SAMPLE_GITHUB_LOGIN}`)).toBeInTheDocument();
    const repos = await screen.findByRole("region", { name: "Your repositories" });
    expect(within(repos).getByRole("link", { name: /daymark/ })).toBeInTheDocument();
    expect(within(repos).getAllByText("Private").length).toBeGreaterThan(0);
    expect(within(repos).getByText("Public")).toBeInTheDocument();

    const queue = screen.getByRole("region", { name: "Review queue" });
    const pr = within(queue).getByRole("link", { name: /Retry the sync push after a timeout/ });
    expect(within(queue).getByText(`${SAMPLE_GITHUB_LOGIN}/daymark#142`)).toBeInTheDocument();
    expect(within(queue).getByText(/sam-lee/)).toBeInTheDocument();
    expect(within(queue).getByText("Draft")).toBeInTheDocument();

    await user.click(pr);
    expect(opened[opened.length - 1]).toBe(`https://github.com/${SAMPLE_GITHUB_LOGIN}/daymark/pull/142`);
  });

  it("cancels a pending connect", async () => {
    const { user } = await setup();
    await openGitHub(user);
    await user.click(await screen.findByRole("button", { name: "Connect GitHub" }));
    await screen.findByLabelText("Your code");

    await user.click(screen.getByRole("button", { name: "Cancel" }));

    expect(await screen.findByRole("button", { name: "Connect GitHub" })).toBeEnabled();
    expect(screen.queryByLabelText("Your code")).not.toBeInTheDocument();
  });

  it("keeps the saved results and marks them stale when a refresh fails", async () => {
    const { network, user } = await setup({ github: { connected: true } });
    await openGitHub(user);
    await screen.findByText(`Connected as ${SAMPLE_GITHUB_LOGIN}`);
    expect(screen.getByText(/Last updated just now/)).toBeInTheDocument();
    expect(screen.queryByText("Out of date")).not.toBeInTheDocument();

    network.online = false;
    await user.click(screen.getByRole("button", { name: "Refresh" }));

    expect(await screen.findByText("Out of date")).toBeInTheDocument();
    expect(screen.getByText(/You're offline. Showing the last saved results./)).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Your repositories" })).toHaveTextContent("daymark");

    network.online = true;
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    await waitFor(() => expect(screen.queryByText("Out of date")).not.toBeInTheDocument());
  });

  it("disconnects only after confirming", async () => {
    const { api, user } = await setup({ github: { connected: true } });
    await openGitHub(user);
    await user.click(await screen.findByRole("button", { name: "Disconnect" }));

    const dialog = await screen.findByRole("dialog", { name: "Disconnect GitHub?" });
    await user.click(within(dialog).getByRole("button", { name: "Keep connected" }));
    expect(screen.getByText(`Connected as ${SAMPLE_GITHUB_LOGIN}`)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Disconnect" }));
    const again = await screen.findByRole("dialog", { name: "Disconnect GitHub?" });
    await user.click(within(again).getByRole("button", { name: "Disconnect GitHub" }));

    expect(await screen.findByRole("button", { name: "Connect GitHub" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Your repositories" })).not.toBeInTheDocument();
    expect((await api.getGitHubData()).repos).toEqual([]);
  });

  it("shows empty states for an account with nothing to show", async () => {
    const { user } = await setup();
    await openGitHub(user);
    expect(await screen.findByText(/only reads your repositories/)).toBeInTheDocument();
  });
});

describe("GitHub connection in Settings", () => {
  it("shows the real connection state", async () => {
    const { user } = await setup({ github: { connected: true } });
    const section = await openConnections(user);
    expect(await within(section).findByText(`Connected as ${SAMPLE_GITHUB_LOGIN}.`)).toBeInTheDocument();
  });

  it("says when GitHub is not connected", async () => {
    const { user } = await setup();
    const section = await openConnections(user);
    expect(await within(section).findByText(/^Not connected\./)).toBeInTheDocument();
    expect(within(section).getByRole("link", { name: "Open GitHub" })).toHaveAttribute("href", "#/github");
  });

  it("says when this build cannot connect", async () => {
    const { user } = await setup({ github: { configured: false } });
    const section = await openConnections(user);
    expect(
      await within(section).findByText("GitHub is not configured in this build."),
    ).toBeInTheDocument();
  });
});

describe("sign-out", () => {
  it("also forgets GitHub", async () => {
    const api = createInMemoryApi({ autoSyncMs: null, github: { connected: true } });
    expect((await api.getGitHubStatus()).state).toBe("connected");
    await api.signOut("discard");
    expect((await api.getGitHubStatus()).state).toBe("disconnected");
    expect((await api.getGitHubData()).repos).toEqual([]);
  });
});
