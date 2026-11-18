import { useState } from "react";
import { useEnv } from "../../app/env";
import type { Conflict, ConflictKeep } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { StateMessage } from "../../shared/ui/StateMessage";
import { ConflictCard } from "./ConflictCard";

export function ConflictsPage() {
  const { api, version, changed } = useEnv();
  const conflicts = useAsync(() => api.listConflicts(), [api, version]);
  const [busyId, setBusyId] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function resolve(conflict: Conflict, keep: ConflictKeep) {
    setBusyId(conflict.id);
    setError(null);
    try {
      await api.resolveConflict(conflict.id, keep);
      changed();
    } catch (err) {
      setError(`"${conflict.recordTitle}" was not resolved: ${(err as Error).message}`);
    } finally {
      setBusyId(null);
    }
  }

  return (
    <>
      <header className="page-header">
        <div>
          <h1>Conflicts</h1>
          <p className="page-sub">
            The same field changed here and on another device before they synced. Pick the value
            to keep; the other one is discarded.
          </p>
        </div>
      </header>

      {error && <StateMessage kind="error">{error}</StateMessage>}

      {conflicts.status === "error" ? (
        <StateMessage kind="error">
          Conflicts could not be loaded: {conflicts.error.message}
        </StateMessage>
      ) : !conflicts.data ? (
        <StateMessage kind="loading">Loading conflicts…</StateMessage>
      ) : conflicts.data.length === 0 ? (
        <StateMessage kind="empty">Nothing to resolve. Every change synced cleanly.</StateMessage>
      ) : (
        <div className="conflict-list">
          {conflicts.data.map((c) => (
            <ConflictCard key={c.id} conflict={c} busy={busyId === c.id} onResolve={resolve} />
          ))}
        </div>
      )}
    </>
  );
}
