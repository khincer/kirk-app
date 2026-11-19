import type { ReactNode } from "react";
import { JpLabel } from "./JpLabel";

/** Eyebrow, page title, one line of context, an optional action and an optional Japanese label. */
export function PageHeading({
  eyebrow,
  title,
  lead,
  action,
  jp,
}: {
  eyebrow: string;
  title: string;
  lead: ReactNode;
  action?: ReactNode;
  /** A real Japanese word for the page, shown vertically beside the title. */
  jp?: string;
}) {
  return (
    <header className={`heading${jp ? " has-jp" : ""}`}>
      {jp && <JpLabel text={jp} />}
      <div>
        <p className="eyebrow">{eyebrow}</p>
        <h1>{title}</h1>
        <p className="lead">{lead}</p>
      </div>
      {action}
    </header>
  );
}
