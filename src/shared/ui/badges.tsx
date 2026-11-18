import type { Category } from "../api/types";
import { utcToWallClock } from "../time/zones";
import { formatDate } from "../time/calendar";
import { categoryTone } from "./categoryTone";

/** Category name in its stable colour. */
export function CategoryPill({ category }: { category: Category | null | undefined }) {
  if (!category) return null;
  return <span className={`pill tone-${categoryTone(category.id)}`}>{category.name}</span>;
}

/** Day number over the short month, tinted with the item's category colour. */
export function DateBadge({
  iso,
  zone,
  categoryId,
}: {
  iso: string;
  zone: string;
  categoryId: string | null;
}) {
  const date = utcToWallClock(iso, zone).date;
  return (
    <span className={`date-badge tone-${categoryTone(categoryId)}`} aria-hidden="true">
      <b>{Number(date.slice(8, 10))}</b>
      <small>{formatDate(date, { month: "short" })}</small>
    </span>
  );
}
