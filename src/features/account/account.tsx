import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useEnv } from "../../app/env";
import type { Session, SyncState, SyncStatus } from "../../shared/api/types";

interface AccountValue {
  session: Session;
  status: SyncStatus;
  /** Runs a sync now; resolves when it finished (whatever the outcome). */
  syncNow: () => Promise<void>;
  /** Called after a successful sign-out (local data is gone). */
  signedOut: () => void;
}

const AccountContext = createContext<AccountValue | null>(null);

export function useAccount(): AccountValue {
  const value = useContext(AccountContext);
  if (!value) throw new Error("useAccount must be used inside <AccountGate>");
  return value;
}

const UNKNOWN: SyncStatus = { state: "idle", lastSyncedAt: null, pendingCount: 0, conflictCount: 0 };

interface GateProps {
  /** Shown while signed out. */
  signIn: (session: Session, onSignedIn: (session: Session) => void) => ReactNode;
  children: ReactNode;
}

/**
 * Loads the session and follows sync status events. Signed out (or sync not
 * configured) shows the sign-in screen; signed in shows the app.
 */
export function AccountGate({ signIn, children }: GateProps) {
  const { api, changed } = useEnv();
  const [session, setSession] = useState<Session | null>(null);
  const [status, setStatus] = useState<SyncStatus>(UNKNOWN);
  const [loadError, setLoadError] = useState<string | null>(null);
  const lastState = useRef<SyncState | null>(null);

  useEffect(() => {
    let active = true;
    api
      .getSession()
      .then((s) => active && setSession(s))
      .catch((err: Error) => active && setLoadError(err.message));
    api
      .getSyncStatus()
      .then((s) => active && setStatus(s))
      .catch(() => {});
    const unsubscribe = api.onSyncStatus((next) => {
      if (!active) return;
      // A finished round may have pulled changes: every view refetches.
      if (lastState.current === "syncing" && next.state !== "syncing") changed();
      // The server may have ended the session.
      if (next.state === "signed_out" && lastState.current !== "signed_out") {
        api.getSession().then((s) => active && setSession(s)).catch(() => {});
      }
      lastState.current = next.state;
      setStatus(next);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [api, changed]);

  const syncNow = useCallback(async () => {
    try {
      setStatus(await api.syncNow());
    } catch {
      // The status event already carries the outcome.
    }
  }, [api]);

  const signedOut = useCallback(() => {
    setSession({ state: "signed_out", email: null, expired: false });
    window.location.hash = "";
    changed();
  }, [changed]);

  const onSignedIn = useCallback(
    (next: Session) => {
      setSession(next);
      changed();
      api.getSyncStatus().then(setStatus).catch(() => {});
    },
    [api, changed],
  );

  const value = useMemo(
    () => (session ? { session, status, syncNow, signedOut } : null),
    [session, status, syncNow, signedOut],
  );

  if (loadError) {
    return (
      <main className="signin">
        <p className="state state-error" role="alert">
          Daymark could not start: {loadError}
        </p>
      </main>
    );
  }
  if (!value) {
    return (
      <main className="signin" aria-busy="true">
        <p className="state" role="status">
          Opening daymark…
        </p>
      </main>
    );
  }
  if (value.session.state !== "signed_in") return <>{signIn(value.session, onSignedIn)}</>;
  return <AccountContext.Provider value={value}>{children}</AccountContext.Provider>;
}
