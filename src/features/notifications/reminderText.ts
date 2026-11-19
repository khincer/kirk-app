import type { NotificationStatus } from "../../shared/api/types";
import { relativeDay } from "../../shared/time/calendar";
import { formatInstant, formatTime } from "../../shared/time/zones";

/** Visual weight of the reminder status. */
export type ReminderTone = "ok" | "attention" | "off";

export interface ReminderSummary {
  /** One or two words for the status pill. */
  label: string;
  tone: ReminderTone;
  /** Headline of the status or of the warning. */
  title: string;
  /** What it means, and what to do about it. */
  detail: string;
}

function nextReminder(nextAt: string | null, now: Date, zone: string): string {
  if (!nextAt) return "No upcoming reminders.";
  const day = relativeDay(nextAt, zone, now);
  if (day === "Today" || day === "Tomorrow") {
    return `Next reminder: ${day.toLowerCase()} at ${formatTime(nextAt, zone)}`;
  }
  return `Next reminder: ${formatInstant(nextAt, zone)}`;
}

/**
 * `tray`: the build runs as a tray process (desktop); the "paused" advice
 * then points at the tray icon, otherwise at reopening the app.
 */
export function describeReminders(
  status: NotificationStatus,
  now: Date,
  zone: string,
  tray = true,
): ReminderSummary {
  const extra = status.message ? ` ${status.message}` : "";
  switch (status.state) {
    case "running":
      return {
        label: "On",
        tone: "ok",
        title: "Reminders are on",
        detail: [nextReminder(status.nextAt, now, zone), status.message].filter(Boolean).join(". "),
      };
    case "paused":
      return {
        label: "Paused",
        tone: "attention",
        title: "Reminders paused",
        detail:
          (tray
            ? "The reminder scheduler is not running, so alerts will not appear. Quit daymark from the tray icon and open it again."
            : "Reminders are not being scheduled, so new or changed ones may not appear. Close daymark and open it again.") +
          extra,
      };
    case "permission_denied":
      return {
        label: "Blocked",
        tone: "attention",
        title: "Notifications are blocked",
        detail: "Allow notifications for daymark in your system settings to see reminders." + extra,
      };
    case "unsupported":
      return {
        label: "Not available",
        tone: "off",
        title: "Notifications are not available",
        detail: "This device cannot show notifications." + extra,
      };
  }
}
