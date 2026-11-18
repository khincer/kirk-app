import { useOpenEditor } from "../../app/editor";
import { useEnv } from "../../app/env";
import { agendaHref } from "../../app/routes";
import type { Category, Item, Occurrence } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { formatDate, relativeDay, todayIn } from "../../shared/time/calendar";
import type { ReactNode } from "react";
import { formatInstant, formatTime, utcToWallClock } from "../../shared/time/zones";
import { Icon, type IconName } from "../../shared/ui/Icon";
import { PageHeading } from "../../shared/ui/PageHeading";
import { StateMessage } from "../../shared/ui/StateMessage";
import { Timeline } from "../../shared/ui/Timeline";
import { dayRange, timelineEntries } from "../agenda/dayPlan";
import { RemindersPausedNotice } from "../notifications/RemindersPausedNotice";
import { useReminderActions } from "../reminders/useReminderActions";

function greeting(hour: number): string {
  if (hour < 12) return "Good morning";
  if (hour < 18) return "Good afternoon";
  return "Good evening";
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export function OverviewPage() {
  const { api, zone, now, version } = useEnv();
  const openEditor = useOpenEditor();
  const { toggleAt, error: actionError } = useReminderActions();
  const tz = zone();
  const today = todayIn(tz, now());
  const data = useAsync(
    () =>
      Promise.all([
        api.occurrencesInRange(dayRange(today, today, tz)),
        api.listItems({ filter: "overdue" }),
        api.listItems({ filter: "upcoming" }),
        api.listCategories(),
        api.listConflicts(),
      ]).then(([todays, overdue, upcoming, categories, conflicts]) => ({
        todays,
        overdue,
        upcoming,
        categories,
        conflicts,
      })),
    [api, version, today, tz],
  );

  const hour = Number(utcToWallClock(now().toISOString(), tz).time.slice(0, 2));
  const open = (item: Item) => openEditor({ itemId: item.id });

  const heading = (
    <>
      <PageHeading
        eyebrow={formatDate(today, { weekday: "long", month: "long", day: "numeric", year: "numeric" })}
        title={greeting(hour)}
        lead="A little clarity for everything on your mind."
        action={
          <button type="button" className="primary" onClick={() => openEditor({ itemId: null })}>
            <Icon name="plus" />
            New reminder
          </button>
        }
      />
      <RemindersPausedNotice />
    </>
  );

  if (data.status === "error") {
    return (
      <>
        {heading}
        <StateMessage kind="error">Your day could not be loaded: {data.error.message}</StateMessage>
      </>
    );
  }
  if (!data.data) {
    return (
      <>
        {heading}
        <StateMessage kind="loading">Gathering your day…</StateMessage>
      </>
    );
  }

  const { todays, overdue, upcoming, categories, conflicts } = data.data;
  const openToday = todays.filter((o) => !o.completed);
  const doneToday = todays.length - openToday.length;
  const overdueEarlier = overdue.filter((i) => !todays.some((o) => o.item.id === i.id));
  const checkIn: Occurrence[] = [
    ...overdueEarlier.map((item) => ({ item, at: item.dueAt!, completed: item.completed })),
    ...todays,
  ];
  const checkInDone = checkIn.filter((o) => o.completed).length;
  const nowMs = now().getTime();
  const nextUp = [...openToday.map((o) => ({ item: o.item, at: o.at })), ...upcoming.map((i) => ({ item: i, at: i.dueAt! }))]
    .filter((o) => Date.parse(o.at) >= nowMs)
    .sort((a, b) => (a.at < b.at ? -1 : 1))[0];
  const week = [...openToday.map((o) => o.item), ...upcoming];
  const weekCategories = new Set(week.map((i) => i.categoryId).filter(Boolean)).size;

  return (
    <>
      {heading}
      {actionError && <StateMessage kind="error">{actionError}</StateMessage>}

      <section className="card welcome" aria-labelledby="summary-heading">
        <h2 id="summary-heading">
          {overdue.length > 0
            ? `${plural(overdue.length, "overdue item", "overdue items")} to catch up on.`
            : openToday.length === 0
              ? "Nothing left for today."
              : `${plural(openToday.length, "thing", "things")} today, with room to breathe.`}
        </h2>
        <p>
          {overdue.length > 0
            ? `Start there. ${plural(
                openToday.filter((o) => Date.parse(o.at) >= now().getTime()).length,
                "more is",
                "more are",
              )} due later today.`
            : openToday.length === 0
              ? `${plural(upcoming.length, "item is", "items are")} coming up in the next 7 days.`
              : "Start with what matters most."}
        </p>
      </section>

      <div className="grid stats">
        <Stat icon="calendar" tone="blue" label="Today" value={String(todays.length)}
          foot={`${openToday.length} open · ${doneToday} done`} />
        <Stat icon="clock" tone="orange" label="This week" value={String(week.length)}
          foot={`Across ${plural(weekCategories, "category", "categories")}`} />
        <Stat icon="check" tone="green" label="Next up" value={nextUp ? nextUp.item.title : "Nothing"} small
          foot={nextUp ? `${relativeDay(nextUp.at, tz, now())} · ${formatTime(nextUp.at, tz)}` : "Your week is clear"} />
        <Stat icon="refresh" tone="purple" label="Sync review" value={String(conflicts.length)}
          foot={conflicts.length > 0 ? <a href="#/sync">Compare the changes</a> : "Every device agrees"} />
      </div>

      <div className="grid split">
        <section className="card" aria-labelledby="glance-heading">
          <div className="card-head">
            <div>
              <h2 id="glance-heading">Today at a glance</h2>
              <p>Your day, without the noise</p>
            </div>
            <a className="link" href={agendaHref(today)}>
              Open agenda
            </a>
          </div>
          {todays.length === 0 ? (
            <StateMessage kind="empty">Nothing on the calendar today. Add something with New reminder.</StateMessage>
          ) : (
            <Timeline label="Today" entries={timelineEntries(todays, categories, tz, open)} />
          )}
        </section>

        <section className="card" aria-labelledby="checkin-heading">
          <div className="card-head">
            <div>
              <h2 id="checkin-heading">Quick check-in</h2>
              <p>Small wins count</p>
            </div>
            {checkIn.length > 0 && (
              <span className="pill tone-green">
                {checkInDone} of {checkIn.length} done
              </span>
            )}
          </div>
          {checkIn.length === 0 ? (
            <StateMessage kind="empty">Nothing to check off today.</StateMessage>
          ) : (
            <ul className="tasks" aria-label="Check-in">
              {checkIn.map((occurrence) => (
                <CheckInRow
                  key={`${occurrence.item.id}-${occurrence.at}`}
                  occurrence={occurrence}
                  categories={categories}
                  zone={tz}
                  overdue={!occurrence.completed && Date.parse(occurrence.at) < nowMs}
                  onToggle={(o) => void toggleAt(o.item, o.at, o.completed)}
                />
              ))}
            </ul>
          )}
        </section>
      </div>
    </>
  );
}

function Stat({
  icon,
  tone,
  label,
  value,
  foot,
  small = false,
}: {
  icon: IconName;
  tone: string;
  label: string;
  value: string;
  foot: ReactNode;
  small?: boolean;
}) {
  return (
    <section className="card stat" aria-label={label}>
      <span className={`stat-icon tone-${tone}`}>
        <Icon name={icon} />
      </span>
      <div className="stat-text">
        <p className="stat-label">{label}</p>
        <p className={`stat-value${small ? " is-text" : ""}`}>{value}</p>
        <p className="stat-foot">{foot}</p>
      </div>
    </section>
  );
}

/** One occurrence to check off: a repeating item's checkbox marks only this occurrence. */
function CheckInRow({
  occurrence,
  categories,
  zone,
  overdue,
  onToggle,
}: {
  occurrence: Occurrence;
  categories: Category[];
  zone: string;
  overdue: boolean;
  onToggle: (occurrence: Occurrence) => void;
}) {
  const { item, at, completed } = occurrence;
  const category = categories.find((c) => c.id === item.categoryId);
  return (
    <li className={`task${completed ? " is-done" : ""}`}>
      <label className="check-target">
        <input
          type="checkbox"
          className="check"
          checked={completed}
          onChange={() => onToggle(occurrence)}
          aria-label={`Mark "${item.title}" as ${completed ? "not done" : "done"}`}
        />
      </label>
      <div className="task-text">
        <span>{item.title}</span>
        <small>
          {category ? `${category.name} · ` : ""}
          {overdue ? (
            <span className="overdue-text">Overdue, {formatInstant(at, zone)}</span>
          ) : (
            formatTime(at, zone)
          )}
        </small>
      </div>
    </li>
  );
}
