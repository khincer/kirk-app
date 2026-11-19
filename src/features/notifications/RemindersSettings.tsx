import type { NotificationStatus } from "../../shared/api/types";
import { Switch } from "../../shared/ui/Switch";
import { ReminderNotice } from "./ReminderNotice";
import type { ReminderSummary } from "./reminderText";

const PILL_TONE = { ok: "tone-green", attention: "tone-orange", off: "tone-gray" } as const;

interface AutostartSetting {
  /** `null` while loading. */
  enabled: boolean | null;
  error: string | null;
  onChange: (enabled: boolean) => void;
}

interface Props {
  /** `null` while the status loads. */
  status: NotificationStatus | null;
  summary: ReminderSummary | null;
  /** The "start at login" switch; omitted where the platform has no such setting. */
  autostart?: AutostartSetting;
}

/** Presentational: scheduler status, next reminder, and (desktop) the "start at login" switch. */
export function RemindersSettings({ status, summary, autostart }: Props) {
  const running = status?.state === "running";
  return (
    <>
      {status && summary && !running && (
        <ReminderNotice id="reminders-problem" summary={summary} urgent={status.state === "paused"} />
      )}
      <ul className="settings-list">
        <li className="setting">
          <div>
            <strong>Reminder delivery</strong>
            <p aria-live="polite">{summary ? (running ? summary.detail : summary.title) : "Checking…"}</p>
          </div>
          {summary && <span className={`pill ${PILL_TONE[summary.tone]}`}>{summary.label}</span>}
        </li>
        {autostart && (
          <li className="setting">
            <div>
              <strong id="pref-autostart">Start at login</strong>
              <p id="pref-autostart-desc">
                Open daymark in the tray when you sign in to Windows, so reminders arrive on time.
                {autostart.error && <span className="setting-error"> {autostart.error}</span>}
              </p>
            </div>
            <Switch
              checked={autostart.enabled ?? false}
              onChange={autostart.onChange}
              labelledBy="pref-autostart"
              describedBy="pref-autostart-desc"
            />
          </li>
        )}
      </ul>
    </>
  );
}
