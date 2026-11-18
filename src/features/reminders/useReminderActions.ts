import { useState } from "react";
import { useEnv } from "../../app/env";
import type { Item } from "../../shared/api/types";
import { useToast } from "../../shared/ui/Toast";

/** Completing/reopening a reminder from any list, with an error the view can show. */
export function useReminderActions() {
  const { api, changed } = useEnv();
  const toast = useToast();
  const [error, setError] = useState<string | null>(null);

  async function toggle(item: Item) {
    setError(null);
    try {
      await api.setCompleted(item.id, !item.completed);
      changed();
      toast(item.completed ? `"${item.title}" is open again` : `"${item.title}" marked done`);
    } catch (err) {
      setError(`"${item.title}" was not updated: ${(err as Error).message}`);
    }
  }

  return { toggle, error };
}
