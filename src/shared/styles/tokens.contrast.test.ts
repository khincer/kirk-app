import { describe, expect, it } from "vitest";
// @ts-expect-error type error without @types/node package (same as vite.config.ts)
import { readFileSync } from "node:fs";

// Vitest stubs CSS imports (even `?raw`) as empty, so the file is read from disk;
// Vitest runs from the repository root.
const css: string = readFileSync("src/shared/styles/tokens.css", "utf8");

/** Custom properties declared directly in a CSS block, as name -> value. */
function declarations(block: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const match of block.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out[match[1]] = match[2].trim();
  return out;
}

/** The body of the first `selector { ... }` block after `from`, braces balanced. */
function blockAfter(source: string, from: number): string {
  const open = source.indexOf("{", from);
  let depth = 0;
  for (let i = open; i < source.length; i++) {
    if (source[i] === "{") depth++;
    if (source[i] === "}" && --depth === 0) return source.slice(open + 1, i);
  }
  throw new Error("unbalanced CSS");
}

const lightTokens = declarations(blockAfter(css, css.indexOf(":root")));
const darkMedia = blockAfter(css, css.indexOf("@media (prefers-color-scheme: dark)"));
const darkTokens = { ...lightTokens, ...declarations(blockAfter(darkMedia, darkMedia.indexOf(":root"))) };

function luminance(hex: string): number {
  const value = hex.replace("#", "");
  if (!/^[0-9a-f]{6}$/i.test(value)) throw new Error(`not a 6-digit hex colour: ${hex}`);
  const [r, g, b] = [0, 2, 4].map((i) => {
    const c = parseInt(value.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(fg: string, bg: string): number {
  const [a, b] = [luminance(fg), luminance(bg)].sort((x, y) => y - x);
  return (a + 0.05) / (b + 0.05);
}

const tones = ["blue", "orange", "green", "purple", "teal", "rose", "gray"];
const pairs: [fg: string, bg: string, min: number][] = [
  ["--text", "--page", 4.5],
  ["--text", "--tile", 4.5],
  ["--text-2", "--tile", 4.5],
  ["--muted", "--tile", 4.5],
  ["--muted", "--page", 4.5],
  ["--sun-text", "--tile", 4.5],
  ["--sun-text", "--page", 4.5],
  ["--on-primary", "--primary", 4.5],
  ["--toast-text", "--toast-bg", 4.5],
  ["--danger", "--tile", 4.5],
  ...tones.map((t): [string, string, number] => [`--${t}-fg`, `--${t}-bg`, 4.5]),
];

describe.each([
  ["light", lightTokens],
  ["dark", darkTokens],
])("%s tokens", (_name, theme) => {
  it("pass AA", () => {
    for (const [fg, bg, min] of pairs) {
      expect(theme[fg], `${fg} is defined`).toBeDefined();
      expect(theme[bg], `${bg} is defined`).toBeDefined();
      expect(contrast(theme[fg], theme[bg]), `${fg} on ${bg}`).toBeGreaterThanOrEqual(min);
    }
  });
});
