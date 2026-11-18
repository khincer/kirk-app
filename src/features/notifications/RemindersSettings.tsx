import type { NotificationStatus } from "../../shared/api/types";
import { Switch } from "../../shared/ui/Switch";
import { ReminderNotice } from "./ReminderNotice";
import type { ReminderSummary } from "./reminderText";

const PILL_TONE = { ok: "tone-green", attention: "tone-orange", off: "tone-gray" } as const;

interface Props {
  /** `null` while the status loads. */
  status: NotificationStatus | null;
  summary: ReminderSummary | null;
  /** `null` while loading. */
  autostart: boolean | null;
  autostartError: string | null;
  onAutostartChange: (enabled: boolean) => void;
}

/** Presentational: scheduler status, next reminder, and the "start at login" switch. */
export function RemindersSettings({ status, summary, autostart, autostartError, onAutostartChange }: Props) {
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
        <li className="setting">
          <div>
            <strong id="pref-autostart">Start at login</strong>
            <p id="pref-autostart-desc">
              Open daymark in the tray when you sign in to Windows, so reminders arrive on time.
              {autostartError && <span className="setting-error"> {autostartError}</span>}
            </p>
          </div>
          <Switch
            checked={autostart ?? false}
            onChange={onAutostartChange}
            labelledBy="pref-autostart"
            describedBy="pref-autostart-desc"
          />
        </li>
      </ul>
    </>
  );
}
