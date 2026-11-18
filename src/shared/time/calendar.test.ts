import { describe, expect, it } from "vitest";
import { relativeDay, weekDates } from "./calendar";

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

describe("relativeDay", () => {
  it("names nearby days in plain words", () => {
    expect(relativeDay("2026-11-17T17:00:00Z", ZONE, NOW)).toBe("Today");
    expect(relativeDay("2026-11-18T08:00:00Z", ZONE, NOW)).toBe("Tomorrow");
    expect(relativeDay("2026-11-20T08:00:00Z", ZONE, NOW)).toBe("In 3 days");
    expect(relativeDay("2026-11-16T08:00:00Z", ZONE, NOW)).toBe("Yesterday");
    expect(relativeDay("2026-11-12T08:00:00Z", ZONE, NOW)).toBe("5 days ago");
  });
});
