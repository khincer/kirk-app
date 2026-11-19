import { useEffect, useState } from "react";
import { useEnv } from "../../app/env";
import type { NotificationStatus } from "../../shared/api/types";

/** The reminder scheduler status, kept current by its status events; `null` while loading. */
export function useNotificationStatus(): NotificationStatus | null {
  const { api } = useEnv();
  const [status, setStatus] = useState<NotificationStatus | null>(null);

  useEffect(() => {
    let active = true;
    const unsubscribe = api.onNotificationStatus((next) => {
      if (active) setStatus(next);
    });
    api
      .getNotificationStatus()
      .then((s) => {
        if (active) setStatus(s);
      })
      // A status that cannot be read is treated as not running.
      .catch(() => {
        if (active) setStatus({ state: "paused", nextAt: null });
      });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [api]);

  return status;
}
