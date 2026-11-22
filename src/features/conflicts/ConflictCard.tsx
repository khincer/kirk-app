import type { Conflict, ConflictKeep } from "../../shared/api/types";
import { splitDifference, type Segments } from "./difference";

interface Props {
  conflict: Conflict;
  busy: boolean;
  onResolve: (conflict: Conflict, keep: ConflictKeep) => void;
}

const RECORD_KINDS: Record<Conflict["recordType"], string> = {
  item: "Reminder",
  category: "Category",
  // The record title names the day, e.g. "Pills, Tue 17 Nov 2026".
  occurrence: "One day of a repeating reminder",
  checklist: "List",
  checklistEntry: "List entry",
};

function Value({ segments }: { segments: Segments }) {
  return (
    <p className="version-value">
      {segments.before}
      {segments.changed && <mark>{segments.changed}</mark>}
      {segments.after}
    </p>
  );
}

/** One record that two devices disagree on, with both versions side by side. */
export function ConflictCard({ conflict, busy, onResolve }: Props) {
  const headingId = `conflict-${conflict.id}`;
  const recordKind = RECORD_KINDS[conflict.recordType];
  const deletion = conflict.kind === "deleteVsEdit";
  const diff = splitDifference(conflict.localValue, conflict.remoteValue);

  const actions = !conflict.resolvable ? (
    <p className="hint">
      An older version recorded this conflict without the field it belongs to, so it cannot be
      resolved here.
    </p>
  ) : deletion && conflict.deletedOn ? (
    <div className="actions">
      <button
        type="button"
        className="secondary"
        disabled={busy}
        aria-describedby={headingId}
        // The editing device's version keeps the record alive.
        onClick={() => onResolve(conflict, conflict.deletedOn === "local" ? "remote" : "local")}
      >
        Keep it
      </button>
      <button
        type="button"
        className="secondary"
        disabled={busy}
        aria-describedby={headingId}
        onClick={() => onResolve(conflict, conflict.deletedOn!)}
      >
        Delete it
      </button>
    </div>
  ) : (
    <div className="actions">
      <button
        type="button"
        className="secondary"
        disabled={busy}
        aria-describedby={headingId}
        onClick={() => onResolve(conflict, "local")}
      >
        Keep this device's
      </button>
      <button
        type="button"
        className="secondary"
        disabled={busy}
        aria-describedby={headingId}
        onClick={() => onResolve(conflict, "remote")}
      >
        Keep the other device's
      </button>
    </div>
  );

  return (
    <article className="conflict" aria-labelledby={headingId}>
      <h3 id={headingId}>
        {conflict.recordTitle}
        <span className="conflict-field">
          {recordKind} · {deletion ? "Deleted or edited" : conflict.fieldLabel}
        </span>
      </h3>
      <p className="conflict-note">
        {deletion
          ? "Deleted on one device, edited on the other."
          : `The ${conflict.fieldLabel.toLowerCase()} changed on both devices while offline.`}
      </p>
      <dl className="versions">
        <div className="version">
          <dt>This device</dt>
          <dd>
            <Value segments={diff.local} />
          </dd>
        </div>
        <div className="version">
          <dt>Other device</dt>
          <dd>
            <Value segments={diff.remote} />
          </dd>
        </div>
      </dl>
      {actions}
    </article>
  );
}
