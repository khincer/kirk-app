import { useEnv } from "../../app/env";
import { useOpenEditor } from "../../app/editor";
import { remindersHref } from "../../app/routes";
import type { ItemFilter } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { StateMessage } from "../../shared/ui/StateMessage";
import { ReminderList } from "./ReminderList";
import { useReminderActions } from "./useReminderActions";

const FILTERS: { value: ItemFilter; label: string; empty: string }[] = [
  { value: "today", label: "Today", empty: "Nothing else is due today." },
  { value: "upcoming", label: "Upcoming", empty: "Nothing is due in the next 7 days." },
  { value: "overdue", label: "Overdue", empty: "Nothing is overdue." },
  { value: "all", label: "All", empty: "No reminders yet. Add one with New reminder." },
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

  return (
    <>
      <header className="page-header">
        <h1>Reminders</h1>
        <button type="button" className="button primary" onClick={() => openEditor(null)}>
          New reminder
        </button>
      </header>

      <div className="list-controls">
        <nav aria-label="Filter reminders" className="filters">
          {FILTERS.map((f) => (
            <a
              key={f.value}
              href={remindersHref(f.value, categoryId)}
              aria-current={f.value === filter ? "page" : undefined}
            >
              {f.label}
            </a>
          ))}
        </nav>
        <div className="field inline">
          <label htmlFor="category-filter">Category</label>
          <select
            id="category-filter"
            value={categoryId ?? ""}
            onChange={(e) => {
              window.location.hash = remindersHref(filter, e.target.value || null);
            }}
          >
            <option value="">All categories</option>
            {(categories.data ?? []).map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </div>
      </div>

      {actionError && <StateMessage kind="error">{actionError}</StateMessage>}

      <section className="card list-card">
        {items.status === "error" ? (
          <StateMessage kind="error">
            Reminders could not be loaded: {items.error.message}
          </StateMessage>
        ) : !items.data ? (
          <StateMessage kind="loading">Loading reminders…</StateMessage>
        ) : items.data.length === 0 ? (
          <StateMessage kind="empty">
            {categoryId ? "Nothing in this category for this view." : current.empty}
          </StateMessage>
        ) : (
          <ReminderList
            label={current.label}
            items={items.data}
            categories={categories.data ?? []}
            zone={zone()}
            now={now()}
            onToggle={toggle}
            onOpen={(item) => openEditor(item.id)}
          />
        )}
      </section>
    </>
  );
}
