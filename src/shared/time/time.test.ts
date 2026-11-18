import { describe, expect, it } from "vitest";
import { recurrenceSummary } from "./recurrence";
import { wallClockToUtc, utcToWallClock } from "./zones";

describe("recurrenceSummary", () => {
  it("describes each preset in plain English", () => {
    expect(recurrenceSummary(null)).toBe("Does not repeat");
    expect(recurrenceSummary({ frequency: "daily" })).toBe("Every day");
    expect(recurrenceSummary({ frequency: "weekly", weekdays: ["wed", "mon"] })).toBe(
      "Every week on Mon, Wed",
    );
    expect(recurrenceSummary({ frequency: "monthly", day: 31 })).toBe("Every month on the 31st");
    expect(recurrenceSummary({ frequency: "monthly", day: 2 })).toBe("Every month on the 2nd");
    expect(recurrenceSummary({ frequency: "monthly", day: 13 })).toBe("Every month on the 13th");
    expect(recurrenceSummary({ frequency: "yearly", month: 2, day: 29 })).toBe(
      "Every year on Feb 29",
    );
  });

  it("mentions the end date", () => {
    expect(recurrenceSummary({ frequency: "daily", until: "2027-01-31" })).toBe(
      "Every day, until 2027-01-31",
    );
  });
});

describe("zone conversion", () => {
  it("converts wall-clock time in a zone to UTC and back", () => {
    expect(wallClockToUtc("2026-11-20", "09:30", "Europe/Madrid")).toBe("2026-11-20T08:30:00Z");
    expect(wallClockToUtc("2026-07-20", "09:30", "Europe/Madrid")).toBe("2026-07-20T07:30:00Z");
    expect(utcToWallClock("2026-11-20T08:30:00Z", "Europe/Madrid")).toEqual({
      date: "2026-11-20",
      time: "09:30",
    });
  });
});
