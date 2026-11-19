import { useEnv } from "../../app/env";
import { useToast } from "../../shared/ui/Toast";
import { describeReminders } from "../notifications/reminderText";
import { RemindersSettings } from "../notifications/RemindersSettings";
import { useAutostart } from "../notifications/useAutostart";
import { useCapabilities } from "../notifications/useCapabilities";
import { useNotificationStatus } from "../notifications/useNotificationStatus";

/** Container for the reminder status and, on desktop, the "start at login" setting. */
export function PreferencesSection() {
  const caps = useCapabilities();
  return (
    <section className="card" aria-labelledby="prefs-heading">
      <div className="card-head">
        <div>
          <h2 id="prefs-heading">Reminders and notifications</h2>
          <p>Reminders are shown on this device, even offline.</p>
        </div>
      </div>
      {caps && (caps.autostart ? <WithAutostart tray={caps.tray} /> : <Reminders tray={caps.tray} />)}
      {caps?.tray && (
        <p className="hint section-note">
          Reminders fire while daymark runs. Closing the window keeps it in the tray; choose Quit
          from the tray icon to stop it.
        </p>
      )}
      {caps?.systemScheduledReminders && (
        <p className="hint section-note">
          Reminders are handed to the system, so they arrive even when daymark is closed. Open
          daymark at least every two weeks to keep later reminders scheduled.
        </p>
      )}
    </section>
  );
}

function useSummary(tray: boolean) {
  const { zone, now } = useEnv();
  const status = useNotificationStatus();
  return { status, summary: status ? describeReminders(status, now(), zone(), tray) : null };
}

function Reminders({ tray }: { tray: boolean }) {
  const { status, summary } = useSummary(tray);
  return <RemindersSettings status={status} summary={summary} />;
}

/** Only mounted where the build has the setting, so it is never queried elsewhere. */
function WithAutostart({ tray }: { tray: boolean }) {
  const toast = useToast();
  const { status, summary } = useSummary(tray);
  const autostart = useAutostart();

  async function setAutostart(on: boolean) {
    if (await autostart.set(on)) toast(`Start at login turned ${on ? "on" : "off"}`);
  }

  return (
    <RemindersSettings
      status={status}
      summary={summary}
      autostart={{
        enabled: autostart.enabled,
        error: autostart.error,
        onChange: (on) => void setAutostart(on),
      }}
    />
  );
}
