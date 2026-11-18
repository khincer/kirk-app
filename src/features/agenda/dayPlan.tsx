import type { Category, Item, Occurrence } from "../../shared/api/types";
import { recurrenceSummary } from "../../shared/time/recurrence";
import { addDays, formatTime, wallClockToUtc } from "../../shared/time/zones";
import { CategoryPill } from "../../shared/ui/badges";
import { categoryTone } from "../../shared/ui/categoryTone";
import type { TimelineEntry } from "../../shared/ui/Timeline";

/** The instants that bound the calendar days `first` to `last` in `zone`. */
export function dayRange(first: string, last: string, zone: string) {
  return {
    from: wallClockToUtc(first, "00:00", zone),
    to: wallClockToUtc(addDays(last, 1), "00:00", zone),
  };
}

/** The occurrences on the calendar day `date` in `zone` (input is sorted, so is the output). */
export function occurrencesOn(occurrences: Occurrence[], date: string, zone: string): Occurrence[] {
  const { from, to } = dayRange(date, date, zone);
  return occurrences.filter((o) => Date.parse(o.at) >= Date.parse(from) && Date.parse(o.at) < Date.parse(to));
}

/** Timeline rows for a list of occurrences. */
export function timelineEntries(
  occurrences: Occurrence[],
  categories: Category[],
  zone: string,
  open: (item: Item) => void,
): TimelineEntry[] {
  return occurrences.map(({ item, at, completed }) => {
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
      done: completed,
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
