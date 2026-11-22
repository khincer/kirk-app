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
  canClearDone?: boolean;
}

/** Open entries first, done entries sunk to the bottom; each group keeps list order. */
function sinkDone(entries: ChecklistEntry[]): ChecklistEntry[] {
  return [...entries.filter((e) => !e.done), ...entries.filter((e) => e.done)];
}

export function ChecklistView({ checklistId, title, canClearDone = true }: Props) {
  const { api, version, changed } = useEnv();
  const entries = useAsync(() => api.listEntries(checklistId), [api, version, checklistId]);
  const [text, setText] = useState("");
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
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
    void run(() => api.deleteEntry(entry.id), `"${entry.text}" was not removed`);

  const rows = entries.data ? sinkDone(entries.data) : null;
  const hasDone = !!rows?.some((e) => e.done);
  const emptyText = title === "Needs" ? "No needs noted." : "Nothing on this list yet.";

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
          {rows.map((entry) => (
            <EntryRow key={entry.id} entry={entry} onToggle={toggle} onDelete={remove} />
          ))}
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
