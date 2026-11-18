import { useState } from "react";
import { useEnv } from "../../app/env";
import type { Item } from "../../shared/api/types";

/** Completing/reopening a reminder from any list, with an error the view can show. */
export function useReminderActions() {
  const { api, changed } = useEnv();
  const [error, setError] = useState<string | null>(null);

  async function toggle(item: Item) {
    setError(null);
    try {
      await api.setCompleted(item.id, !item.completed);
      changed();
    } catch (err) {
      setError(`"${item.title}" was not updated: ${(err as Error).message}`);
    }
  }

  return { toggle, error };
}
