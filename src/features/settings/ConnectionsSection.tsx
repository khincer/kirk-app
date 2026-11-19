import { Icon } from "../../shared/ui/Icon";

export function ConnectionsSection() {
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
              <p>Not set up. Sign-in arrives in a later update; until then everything stays here.</p>
            </div>
          </div>
          <span className="pill tone-gray">Coming soon</span>
        </li>
      </ul>
    </section>
  );
}
