import type { ReactNode } from "react";
import type { ReminderSummary } from "./reminderText";

const NOTICE_TONE = { ok: "tone-green", attention: "tone-orange", off: "tone-gray" } as const;

/** A tinted block that explains a reminder problem; `urgent` announces it right away. */
export function ReminderNotice({
  id,
  summary,
  urgent,
  action,
}: {
  id: string;
  summary: ReminderSummary;
  urgent: boolean;
  action?: ReactNode;
}) {
  return (
    <div
      className={`notice ${NOTICE_TONE[summary.tone]}`}
      role={urgent ? "alert" : undefined}
      aria-labelledby={`${id}-title`}
    >
      <p>
        <strong id={`${id}-title`}>{summary.title}</strong>
        {summary.detail}
      </p>
      {action}
    </div>
  );
}
