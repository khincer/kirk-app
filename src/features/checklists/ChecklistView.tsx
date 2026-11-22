import { useId, useState, type FormEvent } from "react";
import { useEnv } from "../../app/env";
import type { ChecklistEntry } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { Icon } from "../../shared/ui/Icon";
import { StateMessage } from "../../shared/ui/StateMessage";
import { EntryRow } from "./EntryRow";

interface Props {
  checklistId: string;
  title: string;
  emptyText?: string;
  canClearDone?: boolean;
}

/** Open entries first, done entries sunk to the bottom; each group keeps list order. */
function sinkDone(entries: ChecklistEntry[]): ChecklistEntry[] {
  return [...entries.filter((e) => !e.done), ...entries.filter((e) => e.done)];
}

export function ChecklistView({
  checklistId,
  title,
  emptyText = "Nothing on this list yet.",
  canClearDone = true,
}: Props) {
  const { api, version, changed } = useEnv();
  const entries = useAsync(() => api.listEntries(checklistId), [api, version, checklistId]);
  const [text, setText] = useState("");
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const fieldId = useId();

  async function run(action: () => Promise<unknown>, failure: string): Promise<boolean> {
    setError(null);
    try {
      await action();
      changed();
      return true;
    } catch (err) {
      setError(`${failure}: ${(err as Error).message}`);
      return false;
    }
  }

  async function add(event: FormEvent) {
    event.preventDefault();
    const trimmed = text.trim();
    if (!trimmed) {
      setFieldError("Write something to add.");
      document.getElementById(fieldId)?.focus();
      return;
    }
    setFieldError(null);
    if (await run(() => api.createEntry(checklistId, trimmed), "Not added")) setText("");
  }

  const toggle = (entry: ChecklistEntry) =>
    void run(() => api.setEntryDone(entry.id, !entry.done), `"${entry.text}" was not updated`);
  const remove = (entry: ChecklistEntry) =>
    run(() => api.deleteEntry(entry.id), `"${entry.text}" was not removed`);

  const save = (entry: ChecklistEntry, newText: string) =>
    run(() => api.updateEntryText(entry.id, newText), `"${entry.text}" was not saved`);

  const rows = entries.data ? sinkDone(entries.data) : null;
  const hasDone = !!rows?.some((e) => e.done);

  /** Moves among the rows shown with the same done state. Up goes after the entry two above, or first. */
  function move(entry: ChecklistEntry, direction: "up" | "down") {
    const group = (rows ?? []).filter((e) => e.done === entry.done);
    const at = group.findIndex((e) => e.id === entry.id);
    const afterId =
      direction === "up" ? (group[at - 2]?.id ?? null) : (group[at + 1]?.id ?? null);
    void run(() => api.reorderEntry(entry.id, afterId), `"${entry.text}" was not moved`);
  }

  return (
    <section className="card checklist" aria-label={title}>
      <form className="add-entry" onSubmit={add} noValidate>
        <div className="field">
          <label htmlFor={fieldId}>Add an entry</label>
          <input
            id={fieldId}
            value={text}
            onChange={(e) => setText(e.target.value)}
            autoComplete="off"
            aria-invalid={fieldError ? true : undefined}
            aria-describedby={fieldError ? `${fieldId}-error` : undefined}
          />
          {fieldError && (
            <p id={`${fieldId}-error`} className="field-error">
              <span className="field-error-mark" role="img" aria-label="Error">
                !
              </span>{" "}
              {fieldError}
            </p>
          )}
        </div>
        <button type="submit" className="primary">
          <Icon name="plus" />
          Add
        </button>
      </form>

      {error && <StateMessage kind="error">{error}</StateMessage>}

      {entries.status === "error" ? (
        <StateMessage kind="error">Entries could not be loaded: {entries.error.message}</StateMessage>
      ) : !rows ? (
        <StateMessage kind="loading">Loading…</StateMessage>
      ) : rows.length === 0 ? (
        <StateMessage kind="empty">{emptyText}</StateMessage>
      ) : (
        <ul className="tasks" aria-label="Entries">
          {rows.map((entry) => {
            const group = rows.filter((e) => e.done === entry.done);
            const at = group.findIndex((e) => e.id === entry.id);
            return (
              <EntryRow
                key={entry.id}
                entry={entry}
                editing={editingId === entry.id}
                canMoveUp={at > 0}
                canMoveDown={at < group.length - 1}
                onToggle={toggle}
                onEdit={(e) => setEditingId(e.id)}
                onClose={() => setEditingId(null)}
                onSave={async (e, newText) => {
                  const ok = await save(e, newText);
                  if (ok) setEditingId(null);
                  return ok;
                }}
                onMove={move}
                onDelete={async (e) => {
                  if (await remove(e)) setEditingId(null);
                }}
              />
            );
          })}
        </ul>
      )}

      {canClearDone && hasDone && (
        <div className="checklist-foot">
          <button
            type="button"
            className="secondary"
            onClick={() => void run(() => api.clearDoneEntries(checklistId), "Not cleared")}
          >
            Clear done
          </button>
        </div>
      )}
    </section>
  );
}
