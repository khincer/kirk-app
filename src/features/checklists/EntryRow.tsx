import type { ChecklistEntry } from "../../shared/api/types";
import { Icon } from "../../shared/ui/Icon";

interface Props {
  entry: ChecklistEntry;
  onToggle: (entry: ChecklistEntry) => void;
  onDelete: (entry: ChecklistEntry) => void;
}

export function EntryRow({ entry, onToggle, onDelete }: Props) {
  return (
    <li className={`task${entry.done ? " is-done" : ""}`}>
      <label className="check-target">
        <input
          type="checkbox"
          className="check"
          checked={entry.done}
          onChange={() => onToggle(entry)}
          aria-label={`Mark "${entry.text}" as ${entry.done ? "not done" : "done"}`}
        />
      </label>
      <div className="task-text">
        <span>{entry.text}</span>
      </div>
      <button
        type="button"
        className="icon-button"
        onClick={() => onDelete(entry)}
        aria-label={`Remove "${entry.text}"`}
      >
        <Icon name="close" />
      </button>
    </li>
  );
}
