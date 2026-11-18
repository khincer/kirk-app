import { useEnv } from "../../app/env";
import { Icon } from "../../shared/ui/Icon";
import { useAccount } from "./account";
import { describeSync } from "./syncText";

/** Top bar sync state. Selecting it syncs now. */
export function SyncIndicator() {
  const { zone, now } = useEnv();
  const { status, syncNow } = useAccount();
  const summary = describeSync(status, now(), zone());
  const busy = status.state === "syncing";

  return (
    <button
      type="button"
      className="sync-indicator"
      data-tone={summary.tone}
      title={`${summary.detail} Select to sync now.`}
      aria-describedby="sync-indicator-detail"
      aria-disabled={busy || undefined}
      onClick={() => {
        if (!busy) void syncNow();
      }}
    >
      <span className={busy ? "sync-icon is-spinning" : "sync-icon"}>
        <Icon name="refresh" />
      </span>
      <span>{summary.label}</span>
      <span className="visually-hidden" id="sync-indicator-detail">
        {summary.detail} Select to sync now.
      </span>
    </button>
  );
}
