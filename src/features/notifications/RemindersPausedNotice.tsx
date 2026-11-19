import { useEnv } from "../../app/env";
import { settingsHref } from "../../app/routes";
import { ReminderNotice } from "./ReminderNotice";
import { describeReminders } from "./reminderText";
import { useCapabilities } from "./useCapabilities";
import { useNotificationStatus } from "./useNotificationStatus";

/** Container: a compact overview banner, shown only while the reminder scheduler is not running. */
export function RemindersPausedNotice() {
  const { zone, now } = useEnv();
  const status = useNotificationStatus();
  const caps = useCapabilities();
  if (status?.state !== "paused" || !caps) return null;
  return (
    <ReminderNotice
      id="overview-reminders"
      summary={describeReminders(status, now(), zone(), caps.tray)}
      urgent
      action={
        <a className="link" href={settingsHref("preferences")}>
          Check settings
        </a>
      }
    />
  );
}
