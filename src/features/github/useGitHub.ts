import { useCallback, useEffect, useState } from "react";
import { useEnv } from "../../app/env";
import type { GitHubData, GitHubStatus } from "../../shared/api/types";

/** The GitHub connection status, kept current by its events; `null` while loading. */
export function useGitHubStatus(): GitHubStatus | null {
  const { api } = useEnv();
  const [status, setStatus] = useState<GitHubStatus | null>(null);

  useEffect(() => {
    let active = true;
    const unsubscribe = api.onGitHubStatus((next) => {
      if (active) setStatus(next);
    });
    api
      .getGitHubStatus()
      .then((s) => {
        if (active) setStatus(s);
      })
      .catch((err: Error) => {
        if (active) setStatus({ state: "error", stale: false, message: err.message });
      });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [api]);

  return status;
}

export type GitHubAction = "connect" | "cancel" | "refresh" | "disconnect";

export interface GitHubController {
  status: GitHubStatus | null;
  /** Cached results while connected; `null` otherwise or while loading. */
  data: GitHubData | null;
  busy: GitHubAction | null;
  /** The last action that failed, in words. */
  error: string | null;
  connect: () => Promise<void>;
  cancel: () => Promise<void>;
  refresh: () => Promise<void>;
  /** Resolves `true` once disconnected. */
  disconnect: () => Promise<boolean>;
  open: (url: string) => void;
}

/** Container logic for the GitHub page: status, cached data and actions. */
export function useGitHub(): GitHubController {
  const { api } = useEnv();
  const status = useGitHubStatus();
  const [data, setData] = useState<GitHubData | null>(null);
  const [busy, setBusy] = useState<GitHubAction | null>(null);
  const [error, setError] = useState<string | null>(null);

  const hasData = status?.state === "connected" || status?.state === "error";
  const version = `${status?.lastUpdatedAt ?? ""}|${status?.stale ?? false}`;

  useEffect(() => {
    if (!hasData) {
      setData(null);
      return;
    }
    let active = true;
    api
      .getGitHubData()
      .then((d) => {
        if (active) setData(d);
      })
      .catch((err: Error) => {
        if (active) setError(err.message);
      });
    return () => {
      active = false;
    };
  }, [api, hasData, version]);

  const run = useCallback(async (action: GitHubAction, work: () => Promise<unknown>) => {
    setBusy(action);
    setError(null);
    try {
      await work();
      return true;
    } catch (err) {
      setError((err as Error).message);
      return false;
    } finally {
      setBusy(null);
    }
  }, []);

  return {
    status,
    data,
    busy,
    error,
    connect: async () => {
      await run("connect", () => api.githubConnectStart());
    },
    cancel: async () => {
      await run("cancel", () => api.githubConnectCancel());
    },
    refresh: async () => {
      await run("refresh", async () => setData(await api.githubRefresh()));
    },
    disconnect: () => run("disconnect", () => api.githubDisconnect()),
    open: (url) => {
      api.openExternal(url).catch((err: Error) => setError(err.message));
    },
  };
}
