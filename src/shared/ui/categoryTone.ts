export const TONES = ["blue", "orange", "green", "purple", "teal", "rose"] as const;
export type Tone = (typeof TONES)[number] | "gray";

/** Stable colour for a category, derived from its id (FNV-1a hash). */
export function categoryTone(categoryId: string | null | undefined): Tone {
  if (!categoryId) return "gray";
  let hash = 0x811c9dc5;
  for (let i = 0; i < categoryId.length; i++) {
    hash ^= categoryId.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return TONES[(hash >>> 0) % TONES.length];
}
