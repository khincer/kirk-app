import { useEnv } from "../../app/env";
import { useToast } from "../../shared/ui/Toast";
import { describeReminders } from "../notifications/reminderText";
import { RemindersSettings } from "../notifications/RemindersSettings";
import { useAutostart } from "../notifications/useAutostart";
import { useNotificationStatus } from "../notifications/useNotificationStatus";

/** Container for the reminder status and the "start at login" setting. */
export function PreferencesSection() {
  const { zone, now } = useEnv();
  const toast = useToast();
  const status = useNotificationStatus();
  const autostart = useAutostart();
  const summary = status ? describeReminders(status, now(), zone()) : null;

  async function setAutostart(on: boolean) {
    if (await autostart.set(on)) toast(`Start at login turned ${on ? "on" : "off"}`);
  }

  return (
    <section className="card" aria-labelledby="prefs-heading">
      <div className="card-head">
        <div>
          <h2 id="prefs-heading">Reminders and notifications</h2>
          <p>Reminders are shown on this device, even offline.</p>
        </div>
      </div>
      <RemindersSettings
        status={status}
        summary={summary}
        autostart={autostart.enabled}
        autostartError={autostart.error}
        onAutostartChange={(on) => void setAutostart(on)}
      />
      <p className="hint section-note">
        Reminders fire while daymark runs. Closing the window keeps it in the tray; choose Quit from
        the tray icon to stop it.
      </p>
    </section>
  );
}
