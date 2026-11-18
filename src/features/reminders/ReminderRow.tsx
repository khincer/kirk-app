import type { Item } from "../../shared/api/types";
import { recurrenceSummary } from "../../shared/time/recurrence";
import { formatTime, utcToWallClock, addDays } from "../../shared/time/zones";

interface Props {
  item: Item;
  categoryName: string | null;
  zone: string;
  now: Date;
  onToggle: (item: Item) => void;
  onOpen: (item: Item) => void;
}

function dayLabel(iso: string, zone: string, now: Date): string {
  const day = utcToWallClock(iso, zone).date;
  const today = utcToWallClock(now.toISOString(), zone).date;
  if (day === today) return "Today";
  if (day === addDays(today, 1)) return "Tomorrow";
  if (day === addDays(today, -1)) return "Yesterday";
  return new Intl.DateTimeFormat(undefined, {
    weekday: "short",
    day: "numeric",
    month: "short",
    timeZone: zone,
  }).format(new Date(iso));
}

/** One reminder: when it is due (in the current zone), what it is, and how it repeats. */
export function ReminderRow({ item, categoryName, zone, now, onToggle, onOpen }: Props) {
  const overdue = !item.completed && item.dueAt !== null && Date.parse(item.dueAt) < now.getTime();
  const shown = item.dueAt ?? item.startsAt;
  const state = item.completed ? "is-done" : overdue ? "is-overdue" : "";

  return (
    <li className={`reminder ${state}`}>
      {/* The label widens the hit area to 44px around the small checkbox. */}
      <label className="check-target">
        <input
          type="checkbox"
          checked={item.completed}
          onChange={() => onToggle(item)}
          aria-label={`Mark "${item.title}" as ${item.completed ? "not done" : "done"}`}
        />
      </label>
      <div className="when">
        <span className="when-time">{formatTime(shown, zone)}</span>
        <span className="when-day">{item.dueAt ? dayLabel(shown, zone, now) : "Ended"}</span>
      </div>
      <div className="what">
        <button type="button" className="reminder-title" onClick={() => onOpen(item)}>
          {item.title}
        </button>
        <p className="meta">
          {overdue && <span className="status-overdue">Overdue</span>}
          {item.kind === "event" && <span>Event</span>}
          {categoryName && <span>{categoryName}</span>}
          {item.recurrence && <span>{recurrenceSummary(item.recurrence)}</span>}
          <span className="mode" title={modeHint(item)}>
            {item.timeMode === "fixed" ? `Fixed, ${item.timeZone}` : "Floating"}
          </span>
        </p>
      </div>
    </li>
  );
}

function modeHint(item: Item): string {
  return item.timeMode === "fixed"
    ? `Stays at ${item.localTime} in ${item.timeZone}`
    : `${item.localTime} wherever you are`;
}
