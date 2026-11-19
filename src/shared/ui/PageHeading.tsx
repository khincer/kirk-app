import type { ReactNode } from "react";

/** Eyebrow, page title, one line of context and an optional action. */
export function PageHeading({
  eyebrow,
  title,
  lead,
  action,
}: {
  eyebrow: string;
  title: string;
  lead: ReactNode;
  action?: ReactNode;
}) {
  return (
    <header className="heading">
      <div>
        <p className="eyebrow">{eyebrow}</p>
        <h1>{title}</h1>
        <p className="lead">{lead}</p>
      </div>
      {action}
    </header>
  );
}
