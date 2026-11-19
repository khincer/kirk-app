import { describe, expect, it } from "vitest";
import type { Item, Occurrence } from "../../shared/api/types";
import { japaneseMonth, nextDates, weekCounts } from "./week";

const item = { id: "i1", title: "Take vitamin D" } as Item;
const occ = (at: string, completed = false): Occurrence => ({ item, at, completed });

describe("japaneseMonth", () => {
  it("names the month in Japanese", () => {
    expect(japaneseMonth("2026-01-05")).toBe("一月");
    expect(japaneseMonth("2026-11-19")).toBe("十一月");
    expect(japaneseMonth("2026-12-31")).toBe("十二月");
  });
});

describe("nextDates", () => {
  it("lists consecutive dates across a month end", () => {
    expect(nextDates("2026-11-29", 4)).toEqual(["2026-11-29", "2026-11-30", "2026-12-01", "2026-12-02"]);
  });
});

describe("weekCounts", () => {
  it("counts a daily repeat on every day", () => {
    // 08:00 in Madrid (UTC+1 in November) on seven consecutive days from 2026-11-19.
    const daily = nextDates("2026-11-19", 7).map((d) => occ(`${d}T07:00:00Z`));
    expect(weekCounts(daily, "2026-11-19", "Europe/Madrid").map((d) => d.count)).toEqual([1, 1, 1, 1, 1, 1, 1]);
  });

  it("includes completed occurrences", () => {
    const counts = weekCounts([occ("2026-11-19T07:00:00Z", true)], "2026-11-19", "Europe/Madrid");
    expect(counts[0].count).toBe(1);
  });

  it("counts across the DST change", () => {
    // 2026-10-25 is the change in Europe/Madrid; 2026-10-25T23:30:00Z is local 2026-10-26 00:30.
    const counts = weekCounts([occ("2026-10-25T23:30:00Z")], "2026-10-24", "Europe/Madrid");
    expect(counts.find((d) => d.date === "2026-10-26")!.count).toBe(1);
    expect(counts.find((d) => d.date === "2026-10-25")!.count).toBe(0);
    expect(counts[0]).toMatchObject({ date: "2026-10-24", weekday: "Sat", isToday: true });
    expect(counts.filter((d) => d.isToday)).toHaveLength(1);
  });
});
