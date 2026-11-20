import { useOpenEditor } from "../../app/editor";
import { useEnv } from "../../app/env";
import type { Item, Occurrence } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { todayIn } from "../../shared/time/calendar";
import { utcToWallClock } from "../../shared/time/zones";
import { Icon } from "../../shared/ui/Icon";
import { StateMessage } from "../../shared/ui/StateMessage";
import { dayRange, occurrencesOn, timelineEntries } from "../agenda/dayPlan";
import { RemindersPausedNotice } from "../notifications/RemindersPausedNotice";
import { useReminderActions } from "../reminders/useReminderActions";
import { CheckInTile, DateTile, NextUpTile, OverdueTile, SyncTile, TodayTile, WeekTile } from "./tiles";
import { japaneseMonth, nextDates, weekCounts } from "./week";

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
  const lastDay = nextDates(today, 7)[6];
  const data = useAsync(
    () =>
      Promise.all([
        api.occurrencesInRange(dayRange(today, lastDay, tz)),
        api.listItems({ filter: "overdue" }),
        api.listItems({ filter: "upcoming" }),
        api.listCategories(),
        api.listConflicts(),
      ]).then(([week, overdue, upcoming, categories, conflicts]) => ({
        week,
        overdue,
        upcoming,
        categories,
        conflicts,
      })),
    [api, version, today, lastDay, tz],
  );

  const hour = Number(utcToWallClock(now().toISOString(), tz).time.slice(0, 2));
  const open = (item: Item) => openEditor({ itemId: item.id });
  const toolbar = (
    <>
      <div className="overview-bar">
        <button type="button" className="primary" onClick={() => openEditor({ itemId: null })}>
          <Icon name="plus" />
          New reminder
        </button>
      </div>
      <RemindersPausedNotice />
    </>
  );

  // The toolbar stays at the same place in every state, so it is not remounted when data arrives.
  if (data.status === "error") {
    return (
      <>
        {toolbar}
        <StateMessage kind="error">Your day could not be loaded: {data.error.message}</StateMessage>
      </>
    );
  }
  if (!data.data) {
    return (
      <>
        {toolbar}
        <StateMessage kind="loading">Gathering your day…</StateMessage>
      </>
    );
  }

  const { week, overdue, upcoming, categories, conflicts } = data.data;
  const nowMs = now().getTime();
  const todays = occurrencesOn(week, today, tz);
  const openToday = todays.filter((o) => !o.completed);
  // Earlier days only: today's late occurrences stay in Today and Check-in, never twice.
  const overdueEarlier: Occurrence[] = overdue
    .filter((i) => !todays.some((o) => o.item.id === i.id))
    .map((item) => ({ item, at: item.dueAt!, completed: item.completed }));
  const nextUp = [
    ...openToday.map((o) => ({ item: o.item, at: o.at })),
    ...upcoming.map((i) => ({ item: i, at: i.dueAt! })),
  ]
    .filter((o) => Date.parse(o.at) >= nowMs)
    .sort((a, b) => (a.at < b.at ? -1 : 1))[0];
  const laterToday = openToday.filter((o) => Date.parse(o.at) >= nowMs).length;

  const summary =
    overdue.length > 0
      ? `${plural(overdue.length, "overdue item", "overdue items")} to catch up on.`
      : openToday.length === 0
        ? "Nothing left for today."
        : `${plural(openToday.length, "thing", "things")} today, with room to breathe.`;
  const detail =
    overdue.length > 0
      ? `Start there. ${plural(laterToday, "more is", "more are")} due later today.`
      : openToday.length === 0
        ? `${plural(upcoming.length, "item is", "items are")} coming up in the next 7 days.`
        : "Start with what matters most.";
  const toggle = (o: Occurrence) => void toggleAt(o.item, o.at, o.completed);

  return (
    <>
      {toolbar}
      {actionError && <StateMessage kind="error">{actionError}</StateMessage>}
      <div className="bento">
        <DateTile today={today} month={japaneseMonth(today)} greeting={greeting(hour)} summary={summary} detail={detail} />
        <NextUpTile next={nextUp} categories={categories} zone={tz} now={now()} onOpen={open} />
        <TodayTile entries={timelineEntries(todays, categories, tz, open)} />
        <CheckInTile occurrences={todays} categories={categories} zone={tz} nowMs={nowMs} onToggle={toggle} />
        {overdueEarlier.length > 0 && (
          <OverdueTile occurrences={overdueEarlier} categories={categories} zone={tz} nowMs={nowMs} onToggle={toggle} />
        )}
        <WeekTile days={weekCounts(week, today, tz)} />
        <SyncTile conflicts={conflicts.length} />
      </div>
    </>
  );
}
