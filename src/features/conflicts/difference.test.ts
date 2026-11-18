import { describe, expect, it } from "vitest";
import { splitDifference } from "./difference";

describe("splitDifference", () => {
  it("isolates the words that differ between two values", () => {
    expect(splitDifference("Thu 19 Nov, 09:30", "Thu 19 Nov, 11:00")).toEqual({
      local: { before: "Thu 19 Nov, ", changed: "09:30", after: "" },
      remote: { before: "Thu 19 Nov, ", changed: "11:00", after: "" },
    });
  });

  it("marks only the added words when one value extends the other", () => {
    const parts = splitDifference("Bring the card", "Bring the card and the X-rays");
    expect(parts.local).toEqual({ before: "Bring the card", changed: "", after: "" });
    expect(parts.remote).toEqual({
      before: "Bring the card",
      changed: " and the X-rays",
      after: "",
    });
  });

  it("marks everything when nothing is shared", () => {
    expect(splitDifference("Reminder", "Event")).toEqual({
      local: { before: "", changed: "Reminder", after: "" },
      remote: { before: "", changed: "Event", after: "" },
    });
  });
});
