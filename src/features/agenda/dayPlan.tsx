import type { Category, Item } from "../../shared/api/types";
import { occurrencesBetween } from "../../shared/time/calendar";
import { recurrenceSummary } from "../../shared/time/recurrence";
import { addDays, formatTime, wallClockToUtc } from "../../shared/time/zones";
import { CategoryPill } from "../../shared/ui/badges";
import { categoryTone } from "../../shared/ui/categoryTone";
import type { TimelineEntry } from "../../shared/ui/Timeline";

export interface Occurrence {
  item: Item;
  at: string;
}

/** Every occurrence on the calendar day `date` in `zone`, earliest first. */
export function occurrencesOn(items: Item[], date: string, zone: string): Occurrence[] {
  const from = wallClockToUtc(date, "00:00", zone);
  const to = wallClockToUtc(addDays(date, 1), "00:00", zone);
  return items
    .flatMap((item) => occurrencesBetween(item, from, to, zone).map((at) => ({ item, at })))
    .sort((a, b) => (a.at === b.at ? a.item.title.localeCompare(b.item.title) : a.at < b.at ? -1 : 1));
}

/** Timeline rows for a list of occurrences. */
export function timelineEntries(
  occurrences: Occurrence[],
  categories: Category[],
  zone: string,
  open: (item: Item) => void,
): TimelineEntry[] {
  return occurrences.map(({ item, at }) => {
    const category = categories.find((c) => c.id === item.categoryId);
    const detail = item.recurrence
      ? recurrenceSummary(item.recurrence)
      : item.kind === "event"
        ? "Event"
        : (item.notes ?? "Reminder");
    return {
      key: `${item.id}-${at}`,
      time: formatTime(at, zone),
      title: item.title,
      tone: categoryTone(item.categoryId),
      done: item.completed,
      onOpen: () => open(item),
      meta: (
        <>
          <CategoryPill category={category} />
          <span>{detail}</span>
        </>
      ),
    };
  });
}
