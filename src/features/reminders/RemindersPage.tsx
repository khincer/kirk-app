import { useEnv } from "../../app/env";
import { useOpenEditor } from "../../app/editor";
import { remindersHref } from "../../app/routes";
import type { ItemFilter } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { categoryTone } from "../../shared/ui/categoryTone";
import { Icon } from "../../shared/ui/Icon";
import { PageHeading } from "../../shared/ui/PageHeading";
import { StateMessage } from "../../shared/ui/StateMessage";
import { ReminderRow } from "./ReminderRow";
import { useReminderActions } from "./useReminderActions";

const FILTERS: { value: ItemFilter; label: string; empty: string }[] = [
  { value: "all", label: "All", empty: "No reminders yet. Add the first one with New reminder." },
  { value: "today", label: "Today", empty: "Nothing else is due today." },
  { value: "upcoming", label: "Upcoming", empty: "Nothing is due in the next 7 days." },
  { value: "overdue", label: "Overdue", empty: "Nothing is overdue. Nice." },
  { value: "completed", label: "Completed", empty: "Nothing completed yet." },
];

export function RemindersPage({
  filter,
  categoryId,
}: {
  filter: ItemFilter;
  categoryId: string | null;
}) {
  const { api, zone, now, version } = useEnv();
  const openEditor = useOpenEditor();
  const { toggle, error: actionError } = useReminderActions();
  const items = useAsync(
    () => api.listItems({ filter, categoryId }),
    [api, filter, categoryId, version],
  );
  const categories = useAsync(() => api.listCategories(), [api, version]);
  const current = FILTERS.find((f) => f.value === filter)!;
  const category = categories.data?.find((c) => c.id === categoryId);
  const listLabel = category ? `${current.label}, ${category.name}` : current.label;

  return (
    <>
      <PageHeading
        eyebrow="Stay on top of things"
        title="Reminders"
        jp="備忘"
        lead="Small nudges for the things that matter."
        action={
          <button type="button" className="primary" onClick={() => openEditor({ itemId: null })}>
            <Icon name="plus" />
            New reminder
          </button>
        }
      />

      <nav aria-label="Filter by status" className="filters">
        {FILTERS.map((f) => (
          <a
            key={f.value}
            className="filter"
            href={remindersHref(f.value, categoryId)}
            aria-current={f.value === filter ? "page" : undefined}
          >
            {f.label}
          </a>
        ))}
      </nav>
      <nav aria-label="Filter by category" className="filters">
        <a
          className="filter"
          href={remindersHref(filter)}
          aria-current={!categoryId ? "page" : undefined}
        >
          All categories
        </a>
        {(categories.data ?? []).map((c) => (
          <a
            key={c.id}
            className="filter"
            href={remindersHref(filter, c.id)}
            aria-current={c.id === categoryId ? "page" : undefined}
          >
            <span className={`dot tone-${categoryTone(c.id)}`} aria-hidden="true" />
            {c.name}
          </a>
        ))}
      </nav>

      {actionError && <StateMessage kind="error">{actionError}</StateMessage>}

      <section className="card" aria-labelledby="reminders-heading">
        <div className="card-head">
          <div>
            <h2 id="reminders-heading">{listLabel}</h2>
            <p>
              {items.data
                ? `${items.data.length} ${items.data.length === 1 ? "reminder" : "reminders"}`
                : "Loading"}
            </p>
          </div>
        </div>
        {items.status === "error" ? (
          <StateMessage kind="error">
            Reminders could not be loaded: {items.error.message}
          </StateMessage>
        ) : !items.data ? (
          <StateMessage kind="loading">Loading reminders…</StateMessage>
        ) : items.data.length === 0 ? (
          <StateMessage kind="empty">
            {category ? `Nothing in ${category.name} for this view.` : current.empty}
          </StateMessage>
        ) : (
          <ul className="reminder-list" aria-label={listLabel}>
            {items.data.map((item) => (
              <ReminderRow
                key={item.id}
                item={item}
                category={categories.data?.find((c) => c.id === item.categoryId) ?? null}
                zone={zone()}
                now={now()}
                onToggle={toggle}
                onOpen={(i) => openEditor({ itemId: i.id })}
              />
            ))}
          </ul>
        )}
      </section>
    </>
  );
}
