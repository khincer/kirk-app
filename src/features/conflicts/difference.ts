export interface Segments {
  before: string;
  changed: string;
  after: string;
}

/** Splits text into tokens that keep their separators, so cuts land on word edges. */
function tokens(text: string): string[] {
  return text.match(/\s+|[^\s,]+|,/g) ?? [];
}

/**
 * Finds the shared start and end of two values so the view can emphasise only
 * the part that differs.
 */
export function splitDifference(local: string, remote: string): { local: Segments; remote: Segments } {
  const a = tokens(local);
  const b = tokens(remote);
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let end = 0;
  while (
    end < a.length - start &&
    end < b.length - start &&
    a[a.length - 1 - end] === b[b.length - 1 - end]
  ) {
    end++;
  }
  const split = (t: string[]): Segments => ({
    before: t.slice(0, start).join(""),
    changed: t.slice(start, t.length - end).join(""),
    after: t.slice(t.length - end).join(""),
  });
  return { local: split(a), remote: split(b) };
}
