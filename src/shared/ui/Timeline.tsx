import type { ReactNode } from "react";
import type { Tone } from "./categoryTone";

export interface TimelineEntry {
  key: string;
  time: string;
  title: string;
  tone: Tone;
  meta: ReactNode;
  done?: boolean;
  onOpen: () => void;
}

/** A day laid out on a rail: time, a dot in the category colour, then the item. */
export function Timeline({ label, entries }: { label: string; entries: TimelineEntry[] }) {
  return (
    <ol className="timeline" aria-label={label}>
      {entries.map((e) => (
        <li key={e.key} className={`trow${e.done ? " is-done" : ""}`}>
          <span className="time">{e.time}</span>
          <span className={`rail tone-${e.tone}`} aria-hidden="true">
            <b />
          </span>
          <div className="event">
            <button type="button" className="event-title" onClick={e.onOpen}>
              {e.title}
              {e.done && <span className="visually-hidden"> (done)</span>}
            </button>
            <div className="meta">{e.meta}</div>
          </div>
        </li>
      ))}
    </ol>
  );
}
