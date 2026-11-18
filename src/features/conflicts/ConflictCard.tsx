import type { Conflict, ConflictKeep } from "../../shared/api/types";

interface Props {
  conflict: Conflict;
  busy: boolean;
  onResolve: (conflict: Conflict, keep: ConflictKeep) => void;
}

/** One contested field, with both values side by side. */
export function ConflictCard({ conflict, busy, onResolve }: Props) {
  const headingId = `conflict-${conflict.id}`;
  const kind = conflict.recordType === "item" ? "Reminder" : "Category";
  return (
    <article className="card conflict" aria-labelledby={headingId}>
      <h2 id={headingId}>
        {conflict.recordTitle}
        <span className="conflict-field">
          {kind}, {conflict.fieldLabel}
        </span>
      </h2>
      <dl className="sides">
        <div className="side">
          <dt>This device</dt>
          <dd>{conflict.localValue}</dd>
        </div>
        <div className="side">
          <dt>Other device</dt>
          <dd>{conflict.remoteValue}</dd>
        </div>
      </dl>
      {conflict.resolvable ? (
        <div className="conflict-actions">
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => onResolve(conflict, "local")}
            aria-describedby={headingId}
          >
            Keep this device's
          </button>
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => onResolve(conflict, "remote")}
            aria-describedby={headingId}
          >
            Keep the other device's
          </button>
        </div>
      ) : (
        <p className="hint">
          An older version recorded this conflict without the field it belongs to, so it cannot be
          resolved here.
        </p>
      )}
    </article>
  );
}
