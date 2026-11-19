import { describe, expect, it } from "vitest";
import { occurrencesBetween, relativeDay, weekDates } from "./calendar";

const ZONE = "Europe/Madrid";
/** Tuesday 17 Nov 2026, 10:00 in Madrid. */
const NOW = new Date("2026-11-17T09:00:00Z");

describe("weekDates", () => {
  it("returns the Sunday-to-Saturday week around a date", () => {
    expect(weekDates("2026-11-17")).toEqual([
      "2026-11-15",
      "2026-11-16",
      "2026-11-17",
      "2026-11-18",
      "2026-11-19",
      "2026-11-20",
      "2026-11-21",
    ]);
    expect(weekDates("2026-11-15")[0]).toBe("2026-11-15");
    expect(weekDates("2026-11-21")[6]).toBe("2026-11-21");
  });
});

describe("occurrencesBetween", () => {
  const base = {
    localDate: "2026-11-02",
    localTime: "07:00",
    timeZone: ZONE,
    timeMode: "floating" as const,
  };

  it("lists every occurrence of a recurring item inside the range", () => {
    const gym = {
      ...base,
      recurrence: { frequency: "weekly" as const, weekdays: ["mon" as const, "wed" as const] },
    };
    expect(
      occurrencesBetween(gym, "2026-11-14T23:00:00Z", "2026-11-21T23:00:00Z", ZONE),
    ).toEqual(["2026-11-16T06:00:00Z", "2026-11-18T06:00:00Z"]);
  });

  it("includes a one-off item only when it falls inside the range, past or not", () => {
    const once = { ...base, localDate: "2026-11-16", recurrence: null };
    expect(occurrencesBetween(once, "2026-11-14T23:00:00Z", "2026-11-21T23:00:00Z", ZONE)).toEqual(
      ["2026-11-16T06:00:00Z"],
    );
    expect(occurrencesBetween(once, "2026-11-17T00:00:00Z", "2026-11-21T23:00:00Z", ZONE)).toEqual(
      [],
    );
  });
});

describe("relativeDay", () => {
  it("names nearby days in plain words", () => {
    expect(relativeDay("2026-11-17T17:00:00Z", ZONE, NOW)).toBe("Today");
    expect(relativeDay("2026-11-18T08:00:00Z", ZONE, NOW)).toBe("Tomorrow");
    expect(relativeDay("2026-11-20T08:00:00Z", ZONE, NOW)).toBe("In 3 days");
    expect(relativeDay("2026-11-16T08:00:00Z", ZONE, NOW)).toBe("Yesterday");
    expect(relativeDay("2026-11-12T08:00:00Z", ZONE, NOW)).toBe("5 days ago");
  });
});
