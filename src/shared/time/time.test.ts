import { describe, expect, it } from "vitest";
import { recurrenceSummary } from "./recurrence";
import { nextOccurrence, wallClockToUtc, utcToWallClock } from "./zones";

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

describe("nextOccurrence", () => {
  const base = {
    localDate: "2026-01-31",
    localTime: "10:00",
    timeZone: "UTC",
    timeMode: "fixed" as const,
  };

  it("clamps monthly day 31 to the end of shorter months", () => {
    const item = { ...base, recurrence: { frequency: "monthly" as const, day: 31 } };
    expect(nextOccurrence(item, "2026-02-01T00:00:00Z", "UTC")).toBe("2026-02-28T10:00:00Z");
    expect(nextOccurrence(item, "2026-02-28T10:00:00Z", "UTC")).toBe("2026-03-31T10:00:00Z");
  });

  it("clamps Feb 29 to Feb 28 in non-leap years", () => {
    const item = {
      ...base,
      localDate: "2028-02-29",
      localTime: "12:00",
      recurrence: { frequency: "yearly" as const, month: 2, day: 29 },
    };
    expect(nextOccurrence(item, "2028-03-01T00:00:00Z", "UTC")).toBe("2029-02-28T12:00:00Z");
  });

  it("honours the inclusive end date", () => {
    const item = {
      ...base,
      localDate: "2026-01-10",
      recurrence: { frequency: "daily" as const, until: "2026-01-11" },
    };
    expect(nextOccurrence(item, "2026-01-10T10:00:00Z", "UTC")).toBe("2026-01-11T10:00:00Z");
    expect(nextOccurrence(item, "2026-01-11T10:00:00Z", "UTC")).toBeNull();
  });

  it("keeps floating items on the wall clock of the current zone", () => {
    const item = {
      localDate: "2026-01-10",
      localTime: "08:00",
      timeZone: "Europe/Madrid",
      timeMode: "floating" as const,
      recurrence: { frequency: "daily" as const },
    };
    expect(nextOccurrence(item, "2026-01-15T00:00:00Z", "America/New_York")).toBe(
      "2026-01-15T13:00:00Z",
    );
    const fixed = { ...item, timeMode: "fixed" as const };
    expect(nextOccurrence(fixed, "2026-01-15T00:00:00Z", "America/New_York")).toBe(
      "2026-01-15T07:00:00Z",
    );
  });

  it("returns a one-off item's instant only when it is still ahead", () => {
    const item = { ...base, recurrence: null };
    expect(nextOccurrence(item, "2026-01-01T00:00:00Z", "UTC")).toBe("2026-01-31T10:00:00Z");
    expect(nextOccurrence(item, "2026-02-01T00:00:00Z", "UTC")).toBeNull();
  });
});
