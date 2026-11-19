import { useState } from "react";
import { useEnv } from "../../app/env";
import type { Item } from "../../shared/api/types";
import { formatInstant } from "../../shared/time/zones";
import { useToast } from "../../shared/ui/Toast";

/**
 * Completing/reopening from any list, with an error the view can show.
 *
 * A one-off item is done as a whole. A repeating item is done one occurrence
 * at a time: `toggle` marks the occurrence it is next due at, `toggleAt` a
 * given one. Marking an occurrence done offers Undo.
 */
export function useReminderActions() {
  const { api, zone, changed } = useEnv();
  const toast = useToast();
  const [error, setError] = useState<string | null>(null);

  async function run(item: Item, update: () => Promise<unknown>, message: string, undo?: () => void) {
    setError(null);
    try {
      await update();
      changed();
      toast(message, undo && { label: "Undo", run: undo });
    } catch (err) {
      setError(`"${item.title}" was not updated: ${(err as Error).message}`);
    }
  }

  async function setOccurrence(item: Item, at: string, completed: boolean) {
    const when = formatInstant(at, zone());
    await run(
      item,
      () => api.setOccurrenceCompleted(item.id, at, completed),
      completed ? `"${item.title}" marked done for ${when}` : `"${item.title}" is open again`,
      completed ? () => void setOccurrence(item, at, false) : undefined,
    );
  }

  /** The item as a whole (a one-off, or a repeating series that has ended). */
  async function setItem(item: Item) {
    await run(
      item,
      () => api.setCompleted(item.id, !item.completed),
      item.completed ? `"${item.title}" is open again` : `"${item.title}" marked done`,
    );
  }

  /** Toggles the occurrence `at` (currently done if `completed`) of an item. */
  async function toggleAt(item: Item, at: string, completed: boolean) {
    if (item.recurrence && !item.completed) return setOccurrence(item, at, !completed);
    return setItem(item);
  }

  /** Toggles a list row: a repeating item's next pending occurrence, or the item itself. */
  async function toggle(item: Item) {
    if (item.recurrence && !item.completed && item.dueAt) return setOccurrence(item, item.dueAt, true);
    return setItem(item);
  }

  return { toggle, toggleAt, error };
}
