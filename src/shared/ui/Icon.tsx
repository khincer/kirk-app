// Inline SVG sprite: square-cap ink strokes (Brush design), plus the red sun brand mark.

/** The brand mark: the red sun, one flat circle. Decorative; the brand name is the text beside it. */
export function BrandMark() {
  return (
    <svg className="brand-mark" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <circle cx="12" cy="12" r="12" />
    </svg>
  );
}

export type IconName =
  | "home"
  | "calendar"
  | "check"
  | "github"
  | "refresh"
  | "settings"
  | "plus"
  | "cart"
  | "bookmark"
  | "clock"
  | "close"
  | "chevron-left"
  | "chevron-right";

/** Rendered once at the app root; every <Icon> references a symbol from it. */
export function IconSprite() {
  return (
    <svg aria-hidden="true" className="sprite">
      <symbol id="i-home" viewBox="0 0 24 24">
        <path d="M3 10 12 3l9 7v11h-6v-7H9v7H3z" />
      </symbol>
      <symbol id="i-calendar" viewBox="0 0 24 24">
        <path d="M3 5h18v16H3zM16 3v4M8 3v4M3 10h18" />
      </symbol>
      <symbol id="i-check" viewBox="0 0 24 24">
        <path d="m5 12 4 4L19 6" />
      </symbol>
      <symbol id="i-github" viewBox="0 0 24 24">
        <path d="M9 19c-4.3 1.4-4.3-2.5-6-3m12 6v-3.9a3.4 3.4 0 0 0-.9-2.6c3-.3 6.1-1.5 6.1-6.8a5.3 5.3 0 0 0-1.4-3.7 4.9 4.9 0 0 0-.1-3.7s-1.2-.4-3.8 1.4a13.3 13.3 0 0 0-6.9 0C5.4.9 4.2 1.3 4.2 1.3a4.9 4.9 0 0 0-.1 3.7 5.3 5.3 0 0 0-1.4 3.7c0 5.3 3.1 6.5 6.1 6.8A3.4 3.4 0 0 0 8 18.1V22" />
      </symbol>
      <symbol id="i-refresh" viewBox="0 0 24 24">
        <path d="M20 7v5h-5M4 17v-5h5" />
        <path d="M5.6 9A7 7 0 0 1 18 6l2 2M4 16l2 2a7 7 0 0 0 12.4-3" />
      </symbol>
      <symbol id="i-settings" viewBox="0 0 24 24">
        <path d="M4 7h10M18 7h2M4 17h4M12 17h8M14 4v6h4V4zM8 14v6h4v-6z" />
      </symbol>
      <symbol id="i-plus" viewBox="0 0 24 24">
        <path d="M12 5v14M5 12h14" />
      </symbol>
      <symbol id="i-cart" viewBox="0 0 24 24">
        <path d="M3 4h3l2.5 11h10L21 8H7M9 20h.01M18 20h.01" />
      </symbol>
      <symbol id="i-bookmark" viewBox="0 0 24 24">
        <path d="M6 3h12v18l-6-4-6 4z" />
      </symbol>
      <symbol id="i-clock" viewBox="0 0 24 24">
        <circle cx="12" cy="12" r="9" />
        <path d="M12 7v5l3 2" />
      </symbol>
      <symbol id="i-close" viewBox="0 0 24 24">
        <path d="M6 6l12 12M18 6 6 18" />
      </symbol>
      <symbol id="i-chevron-left" viewBox="0 0 24 24">
        <path d="m15 5-7 7 7 7" />
      </symbol>
      <symbol id="i-chevron-right" viewBox="0 0 24 24">
        <path d="m9 5 7 7-7 7" />
      </symbol>
    </svg>
  );
}

export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" aria-hidden="true" focusable="false">
      <use href={`#i-${name}`} />
    </svg>
  );
}
