import { useId, useState, type FormEvent } from "react";
import type { Category, TimeMode } from "../../shared/api/types";

interface Props {
  category: Category;
  onRename: (category: Category, name: string) => Promise<boolean>;
  onModeChange: (category: Category, mode: TimeMode) => void;
  onDelete: (category: Category) => void;
}

export function CategoryRow({ category, onRename, onModeChange, onDelete }: Props) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(category.name);
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const baseId = useId();

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!name.trim()) {
      setError("A category needs a name.");
      return;
    }
    if (await onRename(category, name)) {
      setEditing(false);
      setError(null);
    }
  }

  return (
    <li className="category-row">
      {editing ? (
        <form className="category-rename" onSubmit={save} noValidate>
          <label htmlFor={`${baseId}-name`} className="visually-hidden">
            New name for {category.name}
          </label>
          <input
            id={`${baseId}-name`}
            value={name}
            onChange={(e) => setName(e.target.value)}
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? `${baseId}-error` : undefined}
            autoFocus
          />
          <button type="submit" className="button primary">
            Save
          </button>
          <button
            type="button"
            className="button"
            onClick={() => {
              setEditing(false);
              setName(category.name);
              setError(null);
            }}
          >
            Cancel
          </button>
          {error && (
            <p id={`${baseId}-error`} className="field-error">
              <span className="field-error-mark" role="img" aria-label="Error">
                !
              </span>{" "}
              {error}
            </p>
          )}
        </form>
      ) : (
        <span className="category-name">{category.name}</span>
      )}

      <div className="field inline">
        <label htmlFor={`${baseId}-mode`}>Default time</label>
        <select
          id={`${baseId}-mode`}
          value={category.defaultTimeMode}
          onChange={(e) => onModeChange(category, e.target.value as TimeMode)}
        >
          <option value="floating">Floating</option>
          <option value="fixed">Fixed</option>
        </select>
      </div>

      {confirming ? (
        <div className="category-confirm" role="group" aria-label={`Delete ${category.name}?`}>
          <p>Reminders in {category.name} keep their dates and lose the category.</p>
          <button type="button" className="button danger" onClick={() => onDelete(category)}>
            Delete {category.name}
          </button>
          <button type="button" className="button" onClick={() => setConfirming(false)} autoFocus>
            Keep it
          </button>
        </div>
      ) : (
        !editing && (
          <div className="category-actions">
            <button
              type="button"
              className="button"
              onClick={() => setEditing(true)}
              aria-label={`Rename ${category.name}`}
            >
              Rename
            </button>
            <button
              type="button"
              className="button quiet-danger"
              onClick={() => setConfirming(true)}
              aria-label={`Delete ${category.name}`}
            >
              Delete
            </button>
          </div>
        )
      )}
    </li>
  );
}
