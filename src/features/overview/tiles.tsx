// The Overview bento tiles. Each tile is a labelled section built only from data the page loads.

import { useId, type ReactNode } from "react";
import type { Category, Item, Occurrence } from "../../shared/api/types";
import { formatDate, relativeDay } from "../../shared/time/calendar";
import { formatInstant, formatTime } from "../../shared/time/zones";
import { JpLabel } from "../../shared/ui/JpLabel";
import { StateMessage } from "../../shared/ui/StateMessage";
import { Timeline, type TimelineEntry } from "../../shared/ui/Timeline";
import type { DayCount } from "./week";

function Tile({
  className,
  title,
  jp,
  aside,
  children,
}: {
  className: string;
  title: string;
  jp: string;
  aside?: ReactNode;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <section className={`tile ${className}`} aria-labelledby={id}>
      <JpLabel text={jp} />
      <div className="tile-head">
        <h2 id={id}>{title}</h2>
        {aside}
      </div>
      {children}
    </section>
  );
}

export function DateTile({
  today,
  month,
  greeting,
  summary,
  detail,
}: {
  today: string;
  month: string;
  greeting: string;
  summary: string;
  detail: string;
}) {
  return (
    <section className="tile tile-date" aria-labelledby="summary-heading">
      <span className="sun" aria-hidden="true" />
      <JpLabel text={month} />
      <p className="date-weekday">
        {formatDate(today, { weekday: "long" })}, {formatDate(today, { month: "long" })}
      </p>
      <p className="date-num">{Number(today.slice(8, 10))}</p>
      <h1 className="date-greeting">{greeting}</h1>
      <h2 id="summary-heading" className="date-summary">
        {summary}
      </h2>
      <p className="date-detail">{detail}</p>
    </section>
  );
}

export interface NextUp {
  item: Item;
  at: string;
}

export function NextUpTile({
  next,
  categories,
  zone,
  now,
  onOpen,
}: {
  next: NextUp | undefined;
  categories: Category[];
  zone: string;
  now: Date;
  onOpen: (item: Item) => void;
}) {
  const category = next && categories.find((c) => c.id === next.item.categoryId);
  return (
    <Tile className="tile-next" title="Next up" jp="次">
      {next ? (
        <>
          <p className="next-time">{formatTime(next.at, zone)}</p>
          <button type="button" className="next-title" onClick={() => onOpen(next.item)}>
            {next.item.title}
          </button>
          <p className="tile-meta">
            {category ? `${category.name} · ` : ""}
            {relativeDay(next.at, zone, now)}
          </p>
        </>
      ) : (
        <p className="tile-empty">Your week is clear</p>
      )}
    </Tile>
  );
}

export function TodayTile({ entries }: { entries: TimelineEntry[] }) {
  return (
    <Tile className="tile-today" title="Today" jp="今日">
      {entries.length === 0 ? (
        <StateMessage kind="empty">Nothing on the calendar today. Add something with New reminder.</StateMessage>
      ) : (
        <Timeline label="Today" entries={entries} />
      )}
    </Tile>
  );
}

/** One occurrence to check off: a repeating item's checkbox marks only this occurrence. */
function CheckRow({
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

interface CheckListProps {
  occurrences: Occurrence[];
  categories: Category[];
  zone: string;
  nowMs: number;
  onToggle: (occurrence: Occurrence) => void;
}

function CheckList({ label, occurrences, categories, zone, nowMs, onToggle }: CheckListProps & { label: string }) {
  return (
    <ul className="tasks" aria-label={label}>
      {occurrences.map((o) => (
        <CheckRow
          key={`${o.item.id}-${o.at}`}
          occurrence={o}
          categories={categories}
          zone={zone}
          overdue={!o.completed && Date.parse(o.at) < nowMs}
          onToggle={onToggle}
        />
      ))}
    </ul>
  );
}

export function CheckInTile(props: CheckListProps) {
  const done = props.occurrences.filter((o) => o.completed).length;
  return (
    <Tile
      className="tile-checkin"
      title="Check-in"
      jp="確認"
      aside={
        props.occurrences.length > 0 && (
          <span className="tile-count">
            {done} of {props.occurrences.length} done
          </span>
        )
      }
    >
      {props.occurrences.length === 0 ? (
        <StateMessage kind="empty">Nothing to check off today.</StateMessage>
      ) : (
        <CheckList label="Check-in" {...props} />
      )}
    </Tile>
  );
}

/** Items from earlier days that are still open. The page leaves this tile out when there are none. */
export function OverdueTile(props: CheckListProps) {
  return (
    <Tile className="tile-overdue" title="Overdue" jp="期限">
      <CheckList label="Overdue" {...props} />
    </Tile>
  );
}

export function WeekTile({ days }: { days: DayCount[] }) {
  return (
    <Tile className="tile-week" title="This week" jp="今週">
      <ol className="week-days" aria-label="This week">
        {days.map((d) => (
          <li
            key={d.date}
            className={d.isToday ? "is-today" : undefined}
            aria-current={d.isToday ? "date" : undefined}
          >
            <span className="week-day">{d.weekday}</span>
            <span className="week-count">{d.count}</span>
            <span className="visually-hidden">{d.count === 1 ? " reminder" : " reminders"}</span>
          </li>
        ))}
      </ol>
    </Tile>
  );
}

export function SyncTile({ conflicts }: { conflicts: number }) {
  return (
    <Tile className="tile-sync" title="Sync review" jp="同期">
      {conflicts > 0 ? (
        <p>
          {conflicts} {conflicts === 1 ? "change disagrees" : "changes disagree"} between devices.{" "}
          <a href="#/sync">Compare the changes</a>
        </p>
      ) : (
        <p className="tile-empty">Every device agrees</p>
      )}
    </Tile>
  );
}
