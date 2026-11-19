import { useState } from "react";
import { useEnv } from "../../app/env";
import { Icon } from "../../shared/ui/Icon";
import { PageHeading } from "../../shared/ui/PageHeading";
import { DisconnectDialog } from "./DisconnectDialog";
import { GitHubView } from "./GitHubView";
import { useGitHub } from "./useGitHub";

/** Container: read-only GitHub, connected through the device flow. */
export function GitHubPage() {
  const { now, zone } = useEnv();
  const github = useGitHub();
  const [confirming, setConfirming] = useState(false);
  const state = github.status?.state;
  const canRefresh = state === "connected" || (state === "error" && !!github.status?.login);

  return (
    <>
      <PageHeading
        eyebrow="Developer life"
        title="GitHub"
        lead="Your repositories and review queue, gathered in one place."
        action={
          canRefresh && (
            <button
              type="button"
              className="secondary"
              onClick={github.refresh}
              disabled={github.busy === "refresh"}
            >
              <Icon name="refresh" />
              {github.busy === "refresh" ? "Refreshing…" : "Refresh"}
            </button>
          )
        }
      />
      <GitHubView
        status={github.status}
        data={github.data}
        busy={github.busy}
        error={github.error}
        now={now()}
        zone={zone()}
        onConnect={github.connect}
        onCancel={github.cancel}
        onAskDisconnect={() => setConfirming(true)}
        onOpen={github.open}
      />
      {confirming && (
        <DisconnectDialog onConfirm={github.disconnect} onClose={() => setConfirming(false)} />
      )}
    </>
  );
}
