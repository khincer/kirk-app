import { describe, expect, it } from "vitest";
import { defaultCategories } from "../api/inMemoryApi";
import { TONES, categoryTone } from "./categoryTone";

describe("categoryTone", () => {
  it("always gives the same category the same tone", () => {
    const id = "0b8e3a52-6c1f-4d6e-9f0a-1a2b3c4d5e03";
    expect(categoryTone(id)).toBe(categoryTone(id));
    expect(TONES).toContain(categoryTone(id));
  });

  it("uses a neutral tone when there is no category", () => {
    expect(categoryTone(null)).toBe("gray");
  });

  it("spreads the default categories over several tones", () => {
    const tones = new Set(defaultCategories().map((c) => categoryTone(c.id)));
    expect(tones.size).toBeGreaterThanOrEqual(3);
  });
});
