import { useState } from "react";
import { useEnv } from "../../app/env";
import type { Conflict, ConflictKeep } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { PageHeading } from "../../shared/ui/PageHeading";
import { StateMessage } from "../../shared/ui/StateMessage";
import { useToast } from "../../shared/ui/Toast";
import { ConflictCard } from "./ConflictCard";

function resolvedMessage(conflict: Conflict, keep: ConflictKeep): string {
  if (conflict.kind === "deleteVsEdit") {
    return keep === conflict.deletedOn ? `"${conflict.recordTitle}" deleted` : `"${conflict.recordTitle}" kept`;
  }
  return keep === "local" ? "Kept this device's version" : "Kept the other device's version";
}

export function SyncReviewPage() {
  const { api, version, changed } = useEnv();
  const toast = useToast();
  const conflicts = useAsync(() => api.listConflicts(), [api, version]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function resolve(conflict: Conflict, keep: ConflictKeep) {
    setBusy(true);
    setError(null);
    try {
      await api.resolveConflict(conflict.id, keep);
      changed();
      toast(resolvedMessage(conflict, keep));
    } catch (err) {
      setError(`Not resolved: ${(err as Error).message}`);
    } finally {
      setBusy(false);
    }
  }

  const count = conflicts.data?.length ?? 0;

  return (
    <>
      <PageHeading
        eyebrow="Offline changes"
        title="Sync review"
        jp="同期"
        lead="Two devices changed the same thing while one was offline. Nothing was overwritten."
        action={
          conflicts.data && (
            <span className={`pill ${count > 0 ? "tone-orange" : "tone-green"}`}>
              {count > 0 ? `${count} to review` : "All resolved"}
            </span>
          )
        }
      />
      {error && <StateMessage kind="error">{error}</StateMessage>}
      <section className="card" aria-labelledby="sync-heading">
        <div className="card-head">
          <div>
            <h2 id="sync-heading">Choose which version to keep</h2>
            <p>The version you keep syncs to your other devices.</p>
          </div>
        </div>
        {conflicts.status === "error" ? (
          <StateMessage kind="error">
            Changes to review could not be loaded: {conflicts.error.message}
          </StateMessage>
        ) : !conflicts.data ? (
          <StateMessage kind="loading">Checking for changes to review…</StateMessage>
        ) : count === 0 ? (
          <StateMessage kind="empty">Nothing to review. Your devices agree on everything.</StateMessage>
        ) : (
          <div className="conflicts">
            {conflicts.data.map((c) => (
              <ConflictCard key={c.id} conflict={c} busy={busy} onResolve={resolve} />
            ))}
          </div>
        )}
      </section>
    </>
  );
}
