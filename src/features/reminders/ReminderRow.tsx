import type { Category, Item } from "../../shared/api/types";
import { relativeDay } from "../../shared/time/calendar";
import { recurrenceSummary } from "../../shared/time/recurrence";
import { formatTime } from "../../shared/time/zones";
import { CategoryPill, DateBadge } from "../../shared/ui/badges";

interface Props {
  item: Item;
  category: Category | null;
  zone: string;
  now: Date;
  onToggle: (item: Item) => void;
  onOpen: (item: Item) => void;
}

/** One reminder: done checkbox, when it is due (in the current zone), what it is, how it repeats. */
export function ReminderRow({ item, category, zone, now, onToggle, onOpen }: Props) {
  const overdue = !item.completed && item.dueAt !== null && Date.parse(item.dueAt) < now.getTime();
  const shown = item.dueAt ?? item.startsAt;
  const when = item.dueAt ? (overdue ? "Overdue" : relativeDay(shown, zone, now)) : "Ended";
  const state = item.completed ? " is-done" : overdue ? " is-overdue" : "";

  return (
    <li className={`reminder${state}`}>
      {/* The label widens the hit area to 44px around the small checkbox. */}
      <label className="check-target">
        <input
          type="checkbox"
          className="check"
          checked={item.completed}
          onChange={() => onToggle(item)}
          aria-label={`Mark "${item.title}" as ${item.completed ? "not done" : "done"}`}
        />
      </label>
      <DateBadge iso={shown} zone={zone} categoryId={item.categoryId} />
      <div className="reminder-main">
        {/* Stretched over the row so a click anywhere but the checkbox opens the editor. */}
        <button type="button" className="reminder-title" onClick={() => onOpen(item)}>
          {item.title}
        </button>
        <p className="meta">
          <span>{formatTime(shown, zone)}</span>
          {item.kind === "event" && <span>Event</span>}
          {item.recurrence && <span>{recurrenceSummary(item.recurrence)}</span>}
          <span title={modeHint(item)}>
            {item.timeMode === "fixed" ? `Fixed, ${item.timeZone}` : "Floating"}
          </span>
        </p>
      </div>
      <div className="reminder-pills">
        <CategoryPill category={category} />
        <span className={`pill ${overdue ? "tone-rose" : "tone-gray"}`}>{when}</span>
      </div>
    </li>
  );
}

function modeHint(item: Item): string {
  return item.timeMode === "fixed"
    ? `Stays at ${item.localTime} in ${item.timeZone}`
    : `${item.localTime} wherever you are`;
}
