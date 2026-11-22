import { useId, useState, type FormEvent, type KeyboardEvent } from "react";
import type { ChecklistEntry } from "../../shared/api/types";

interface Props {
  entry: ChecklistEntry;
  editing: boolean;
  canMoveUp: boolean;
  canMoveDown: boolean;
  onToggle: (entry: ChecklistEntry) => void;
  onEdit: (entry: ChecklistEntry) => void;
  onClose: () => void;
  onSave: (entry: ChecklistEntry, text: string) => Promise<boolean>;
  onMove: (entry: ChecklistEntry, direction: "up" | "down") => void;
  onDelete: (entry: ChecklistEntry) => void;
}

export function EntryRow({
  entry,
  editing,
  canMoveUp,
  canMoveDown,
  onToggle,
  onEdit,
  onClose,
  onSave,
  onMove,
  onDelete,
}: Props) {
  const [text, setText] = useState(entry.text);
  const [error, setError] = useState<string | null>(null);
  const [wasEditing, setWasEditing] = useState(editing);
  const baseId = useId();

  // Each time edit mode opens, start from the current text: it may have
  // changed (e.g. synced from another device) since the row mounted.
  if (editing !== wasEditing) {
    setWasEditing(editing);
    if (editing) {
      setText(entry.text);
      setError(null);
    }
  }

  function close() {
    setError(null);
    onClose();
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!text.trim()) {
      setError("An entry needs some text.");
      return;
    }
    if (await onSave(entry, text.trim())) setError(null);
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape") close();
  }

  return (
    <li className={`task${entry.done ? " is-done" : ""}${editing ? " is-editing" : ""}`}>
      <label className="check-target">
        <input
          type="checkbox"
          className="check"
          checked={entry.done}
          onChange={() => onToggle(entry)}
          aria-label={`Mark "${entry.text}" as ${entry.done ? "not done" : "done"}`}
        />
      </label>
      {editing ? (
        <form className="entry-edit" onSubmit={save} onKeyDown={onKeyDown} noValidate>
          <label htmlFor={`${baseId}-text`} className="visually-hidden">
            Text for {entry.text}
          </label>
          <input
            id={`${baseId}-text`}
            value={text}
            onChange={(e) => setText(e.target.value)}
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? `${baseId}-error` : undefined}
            autoComplete="off"
            autoFocus
          />
          {error && (
            <p id={`${baseId}-error`} className="field-error">
              <span className="field-error-mark" role="img" aria-label="Error">
                !
              </span>{" "}
              {error}
            </p>
          )}
          <div className="entry-actions">
            <button type="submit" className="primary">
              Save
            </button>
            <button type="button" className="secondary" onClick={close}>
              Cancel
            </button>
            <button
              type="button"
              className="secondary"
              disabled={!canMoveUp}
              onClick={() => onMove(entry, "up")}
              aria-label={`Move "${entry.text}" up`}
            >
              Move up
            </button>
            <button
              type="button"
              className="secondary"
              disabled={!canMoveDown}
              onClick={() => onMove(entry, "down")}
              aria-label={`Move "${entry.text}" down`}
            >
              Move down
            </button>
            <button
              type="button"
              className="quiet-danger"
              onClick={() => onDelete(entry)}
              aria-label={`Remove "${entry.text}"`}
            >
              Remove
            </button>
          </div>
        </form>
      ) : (
        <button
          type="button"
          className="task-text entry-text"
          onClick={() => onEdit(entry)}
          aria-label={`Edit "${entry.text}"`}
        >
          <span>{entry.text}</span>
        </button>
      )}
    </li>
  );
}
