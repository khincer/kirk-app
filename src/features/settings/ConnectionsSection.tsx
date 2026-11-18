import { settingsHref } from "../../app/routes";
import { Icon } from "../../shared/ui/Icon";
import type { GitHubStatus } from "../../shared/api/types";
import { useAccount } from "../account/account";
import { useGitHubStatus } from "../github/useGitHub";

function githubText(status: GitHubStatus | null): string {
  switch (status?.state) {
    case undefined:
      return "Checking the connection…";
    case "not_configured":
      return "GitHub is not configured in this build.";
    case "connecting":
      return "Connecting. Enter the code shown on the GitHub page.";
    case "connected":
      return status.login ? `Connected as ${status.login}.` : "Connected.";
    case "error":
      return status.login
        ? `Connected as ${status.login}, but the last refresh failed.`
        : "The last connection attempt failed.";
    case "disconnected":
      return "Not connected. Connect to see your repositories and review queue (read-only).";
  }
}

export function ConnectionsSection() {
  const { session } = useAccount();
  const github = useGitHubStatus();
  return (
    <section className="card" aria-labelledby="connections-heading">
      <div className="card-head">
        <div>
          <h2 id="connections-heading">Connected services</h2>
          <p>Accounts daymark reads from or syncs with.</p>
        </div>
      </div>
      <ul className="settings-list">
        <li className="setting">
          <div className="setting-with-icon">
            <Icon name="github" />
            <div>
              <strong>GitHub</strong>
              <p>{githubText(github)}</p>
            </div>
          </div>
          <a className="secondary" href="#/github">
            Open GitHub
          </a>
        </li>
        <li className="setting">
          <div className="setting-with-icon">
            <Icon name="refresh" />
            <div>
              <strong>Sync across devices</strong>
              <p>Signed in as {session.email}. Sync status and sign-out live under Account.</p>
            </div>
          </div>
          <a className="secondary" href={settingsHref("account")}>
            Open Account
          </a>
        </li>
      </ul>
    </section>
  );
}
