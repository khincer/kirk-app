import { useState } from "react";
import { useEnv } from "../../app/env";
import { Icon } from "../../shared/ui/Icon";
import { useToast } from "../../shared/ui/Toast";
import { useAccount } from "./account";
import { SignOutDialog } from "./SignOutDialog";
import { describeSync } from "./syncText";

const PILL_TONE = {
  ok: "tone-green",
  busy: "tone-blue",
  offline: "tone-gray",
  attention: "tone-orange",
  off: "tone-gray",
} as const;

export function AccountSection() {
  const { zone, now } = useEnv();
  const { session, status, syncNow, signedOut } = useAccount();
  const toast = useToast();
  const [signingOut, setSigningOut] = useState(false);
  const summary = describeSync(status, now(), zone());
  const syncing = status.state === "syncing";

  return (
    <section className="card" aria-labelledby="account-heading">
      <div className="card-head">
        <div>
          <h2 id="account-heading">Account</h2>
          <p>Your reminders sync to this account on every device you sign in to.</p>
        </div>
      </div>
      <ul className="settings-list">
        <li className="setting">
          <div>
            <strong>Signed in as</strong>
            <p className="account-email">{session.email}</p>
          </div>
        </li>
        <li className="setting">
          <div className="setting-with-icon">
            <Icon name="refresh" />
            <div>
              <strong>
                Sync <span className={`pill ${PILL_TONE[summary.tone]}`}>{summary.label}</span>
              </strong>
              <p role="status">{summary.detail}</p>
            </div>
          </div>
          <button
            type="button"
            className="secondary"
            disabled={syncing}
            onClick={() => void syncNow()}
          >
            {syncing ? "Syncing…" : "Sync now"}
          </button>
        </li>
        <li className="setting">
          <div>
            <strong>Sign out</strong>
            <p>Erases this device's copy of your data. Your account keeps everything that synced.</p>
          </div>
          <button type="button" className="secondary" onClick={() => setSigningOut(true)}>
            Sign out
          </button>
        </li>
      </ul>
      {signingOut && (
        <SignOutDialog
          onClose={() => setSigningOut(false)}
          onSignedOut={() => {
            toast("Signed out. This device's data was erased.");
            signedOut();
          }}
        />
      )}
    </section>
  );
}
