import type { Category, Item } from "../../shared/api/types";
import { ReminderRow } from "./ReminderRow";

interface Props {
  label: string;
  items: Item[];
  categories: Category[];
  zone: string;
  now: Date;
  onToggle: (item: Item) => void;
  onOpen: (item: Item) => void;
}

export function ReminderList({ label, items, categories, zone, now, onToggle, onOpen }: Props) {
  const names = new Map(categories.map((c) => [c.id, c.name]));
  return (
    <ul className="reminder-list" aria-label={label}>
      {items.map((item) => (
        <ReminderRow
          key={item.id}
          item={item}
          categoryName={item.categoryId ? (names.get(item.categoryId) ?? null) : null}
          zone={zone}
          now={now}
          onToggle={onToggle}
          onOpen={onOpen}
        />
      ))}
    </ul>
  );
}
