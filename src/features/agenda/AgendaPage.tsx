import { useOpenEditor } from "../../app/editor";
import { useEnv } from "../../app/env";
import { agendaHref } from "../../app/routes";
import type { Item } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { dateOf, formatDate, todayIn, weekDates } from "../../shared/time/calendar";
import { addDays, formatTime } from "../../shared/time/zones";
import { DateBadge } from "../../shared/ui/badges";
import { Icon } from "../../shared/ui/Icon";
import { PageHeading } from "../../shared/ui/PageHeading";
import { StateMessage } from "../../shared/ui/StateMessage";
import { Timeline } from "../../shared/ui/Timeline";
import { dayRange, occurrencesOn, timelineEntries } from "./dayPlan";

const COMING_UP = 5;

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export function AgendaPage({ day }: { day: string | null }) {
  const { api, zone, now, version } = useEnv();
  const openEditor = useOpenEditor();
  const tz = zone();
  const today = todayIn(tz, now());
  const selected = day ?? today;
  const week = weekDates(selected);

  const weekStart = week[0];
  const data = useAsync(
    () =>
      Promise.all([
        api.occurrencesInRange(dayRange(weekStart, addDays(weekStart, 6), tz)),
        api.listItems({ filter: "upcoming" }),
        api.listCategories(),
      ]).then(([occurrences, upcoming, categories]) => ({ occurrences, upcoming, categories })),
    [api, version, weekStart, tz],
  );

  const open = (item: Item) => openEditor({ itemId: item.id });
  const go = (date: string) => {
    window.location.hash = agendaHref(date);
  };

  const heading = (
    <PageHeading
      eyebrow="Your calendar"
      title="Agenda"
      jp="予定"
      lead="Everything happening, organized around your life."
      action={
        <button
          type="button"
          className="primary"
          onClick={() => openEditor({ itemId: null, date: selected })}
        >
          <Icon name="plus" />
          Add to agenda
        </button>
      }
    />
  );

  if (data.status === "error") {
    return (
      <>
        {heading}
        <StateMessage kind="error">The agenda could not be loaded: {data.error.message}</StateMessage>
      </>
    );
  }
  if (!data.data) {
    return (
      <>
        {heading}
        <StateMessage kind="loading">Loading your week…</StateMessage>
      </>
    );
  }

  const { occurrences, upcoming, categories } = data.data;
  const perDay = week.map((date) => occurrencesOn(occurrences, date, tz));
  const weekTotal = perDay.reduce((n, list) => n + list.length, 0);
  const dayItems = perDay[week.indexOf(selected)];
  const range = `${formatDate(week[0], { month: "short", day: "numeric" })} to ${formatDate(week[6], {
    month: "short",
    day: "numeric",
  })}`;
  const selectedLabel = formatDate(selected, { weekday: "long", month: "long", day: "numeric" });

  return (
    <>
      {heading}

      <section className="card week-card" aria-labelledby="week-heading">
        <div className="card-head">
          <div>
            <h2 id="week-heading">{range}</h2>
            <p>{plural(weekTotal, "thing", "things")} on your calendar</p>
          </div>
          <div className="week-tools">
            <button
              type="button"
              className="icon-button"
              aria-label="Previous week"
              onClick={() => go(addDays(selected, -7))}
            >
              <Icon name="chevron-left" />
            </button>
            <button
              type="button"
              className="secondary"
              onClick={() => go(today)}
              disabled={week.includes(today)}
            >
              This week
            </button>
            <button
              type="button"
              className="icon-button"
              aria-label="Next week"
              onClick={() => go(addDays(selected, 7))}
            >
              <Icon name="chevron-right" />
            </button>
          </div>
        </div>
        <div className="week" role="group" aria-label="Days of the week">
          {week.map((date, i) => (
            <button
              key={date}
              type="button"
              className={`day${date === today ? " is-today" : ""}`}
              aria-pressed={date === selected}
              aria-label={`${formatDate(date, { weekday: "long", month: "long", day: "numeric" })}, ${plural(perDay[i].length, "item", "items")}`}
              onClick={() => go(date)}
            >
              <span>{formatDate(date, { weekday: "short" })}</span>
              <strong>{Number(date.slice(8, 10))}</strong>
              <i className={perDay[i].length > 0 ? "has-items" : ""} aria-hidden="true" />
            </button>
          ))}
        </div>
      </section>

      <div className="grid split">
        <section className="card" aria-labelledby="day-heading">
          <div className="card-head">
            <div>
              <h2 id="day-heading">{selectedLabel}</h2>
              <p>{plural(dayItems.length, "item", "items")}</p>
            </div>
            {selected !== today && (
              <a className="link" href={agendaHref(today)}>
                Back to today
              </a>
            )}
          </div>
          {dayItems.length === 0 ? (
            <StateMessage kind="empty">
              Nothing planned for this day. Add something with Add to agenda.
            </StateMessage>
          ) : (
            <Timeline label={selectedLabel} entries={timelineEntries(dayItems, categories, tz, open)} />
          )}
        </section>

        <section className="card" aria-labelledby="coming-heading">
          <div className="card-head">
            <div>
              <h2 id="coming-heading">Coming up</h2>
              <p>The next few days</p>
            </div>
          </div>
          {upcoming.length === 0 ? (
            <StateMessage kind="empty">Nothing due in the next 7 days.</StateMessage>
          ) : (
            <ul className="tasks" aria-label="Coming up">
              {upcoming.slice(0, COMING_UP).map((item) => {
                const category = categories.find((c) => c.id === item.categoryId);
                return (
                  <li key={item.id} className="task">
                    <DateBadge iso={item.dueAt!} zone={tz} categoryId={item.categoryId} />
                    <div className="task-text">
                      <button type="button" className="task-title" onClick={() => open(item)}>
                        {item.title}
                      </button>
                      <small>
                        {formatDate(dateOf(item.dueAt!, tz), { weekday: "short" })}{" "}
                        · {formatTime(item.dueAt!, tz)}
                        {category ? ` · ${category.name}` : ""}
                      </small>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </section>
      </div>
    </>
  );
}
