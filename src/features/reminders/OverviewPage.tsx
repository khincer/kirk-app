import { useEnv } from "../../app/env";
import { useOpenEditor } from "../../app/editor";
import { remindersHref } from "../../app/routes";
import type { Category, Item, ItemFilter } from "../../shared/api/types";
import { useAsync, type AsyncState } from "../../shared/hooks/useAsync";
import { StateMessage } from "../../shared/ui/StateMessage";
import { ConflictsBanner } from "../conflicts/ConflictsBanner";
import { ReminderList } from "./ReminderList";
import { useReminderActions } from "./useReminderActions";

/** Rows shown per card before "See all". */
const CARD_LIMIT = 5;

export function OverviewPage() {
  const { api, zone, now, version } = useEnv();
  const openEditor = useOpenEditor();
  const { toggle, error } = useReminderActions();
  const overdue = useAsync(() => api.listItems({ filter: "overdue" }), [api, version]);
  const today = useAsync(() => api.listItems({ filter: "today" }), [api, version]);
  const upcoming = useAsync(() => api.listItems({ filter: "upcoming" }), [api, version]);
  const categories = useAsync(() => api.listCategories(), [api, version]);
  const conflicts = useAsync(() => api.listConflicts(), [api, version]);

  const dateLine = new Intl.DateTimeFormat(undefined, {
    weekday: "long",
    day: "numeric",
    month: "long",
    timeZone: zone(),
  }).format(now());

  const card = (
    filter: ItemFilter,
    title: string,
    state: AsyncState<Item[]>,
    empty: string,
    className: string,
  ) => (
    <OverviewCard
      filter={filter}
      title={title}
      state={state}
      empty={empty}
      className={className}
      categories={categories.data ?? []}
      zone={zone()}
      now={now()}
      onToggle={toggle}
      onOpen={(item) => openEditor(item.id)}
    />
  );

  return (
    <>
      <header className="page-header">
        <div>
          <h1>Overview</h1>
          <p className="page-sub">
            {dateLine}, {zone()}
          </p>
        </div>
        <button type="button" className="button primary" onClick={() => openEditor(null)}>
          New reminder
        </button>
      </header>

      {conflicts.data && conflicts.data.length > 0 && (
        <ConflictsBanner count={conflicts.data.length} />
      )}
      {error && <StateMessage kind="error">{error}</StateMessage>}

      <div className="overview-grid">
        {card("today", "Today", today, "Nothing else is due today.", "card-today")}
        {card("overdue", "Overdue", overdue, "Nothing is overdue.", "card-overdue")}
        {card(
          "upcoming",
          "Next 7 days",
          upcoming,
          "Nothing is due in the next 7 days.",
          "card-upcoming",
        )}
      </div>
    </>
  );
}

interface CardProps {
  filter: ItemFilter;
  title: string;
  state: AsyncState<Item[]>;
  empty: string;
  className: string;
  categories: Category[];
  zone: string;
  now: Date;
  onToggle: (item: Item) => void;
  onOpen: (item: Item) => void;
}

function OverviewCard({ filter, title, state, empty, className, ...rest }: CardProps) {
  const headingId = `overview-${filter}`;
  const items = state.data;
  return (
    <section className={`card overview-card ${className}`} aria-labelledby={headingId}>
      <header className="card-header">
        <h2 id={headingId}>{title}</h2>
        {items && <span className="count">{items.length}</span>}
      </header>
      {state.status === "error" ? (
        <StateMessage kind="error">Could not load this list: {state.error.message}</StateMessage>
      ) : !items ? (
        <StateMessage kind="loading">Loading…</StateMessage>
      ) : items.length === 0 ? (
        <StateMessage kind="empty">{empty}</StateMessage>
      ) : (
        <>
          <ReminderList label={title} items={items.slice(0, CARD_LIMIT)} {...rest} />
          {items.length > CARD_LIMIT && (
            <a className="see-all" href={remindersHref(filter)}>
              Show all {items.length}
            </a>
          )}
        </>
      )}
    </section>
  );
}
