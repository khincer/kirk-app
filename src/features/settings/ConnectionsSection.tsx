import { settingsHref } from "../../app/routes";
import { Icon } from "../../shared/ui/Icon";
import { useAccount } from "../account/account";

export function ConnectionsSection() {
  const { session } = useAccount();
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
              <p>Not connected. Read-only access to repositories and reviews is coming.</p>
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
