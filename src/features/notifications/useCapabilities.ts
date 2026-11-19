import { useEffect, useState } from "react";
import { useEnv } from "../../app/env";
import type { Capabilities } from "../../shared/api/types";

/** What this build can do; `null` while loading (show nothing platform-specific yet). */
export function useCapabilities(): Capabilities | null {
  const { api } = useEnv();
  const [capabilities, setCapabilities] = useState<Capabilities | null>(null);

  useEffect(() => {
    let active = true;
    api
      .getCapabilities()
      .then((caps) => {
        if (active) setCapabilities(caps);
      })
      // Unknown: offer nothing platform-specific.
      .catch(() => {
        if (active) setCapabilities({ tray: false, autostart: false, systemScheduledReminders: false });
      });
    return () => {
      active = false;
    };
  }, [api]);

  return capabilities;
}
