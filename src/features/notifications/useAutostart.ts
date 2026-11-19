import { useCallback, useEffect, useState } from "react";
import { useEnv } from "../../app/env";

interface Autostart {
  /** `null` while loading. */
  enabled: boolean | null;
  error: string | null;
  /** Resolves with whether the change was applied. */
  set: (enabled: boolean) => Promise<boolean>;
}

/** The "start at login" setting. */
export function useAutostart(): Autostart {
  const { api } = useEnv();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    api
      .getAutostart()
      .then((on) => {
        if (active) setEnabled(on);
      })
      .catch((err: Error) => {
        if (active) setError(err.message);
      });
    return () => {
      active = false;
    };
  }, [api]);

  const set = useCallback(
    async (on: boolean) => {
      try {
        setEnabled(await api.setAutostart(on));
        setError(null);
        return true;
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        return false;
      }
    },
    [api],
  );

  return { enabled, error, set };
}
