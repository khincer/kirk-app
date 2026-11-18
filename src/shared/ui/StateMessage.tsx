import type { ReactNode } from "react";

/** Loading, empty and error placeholders: say what is happening and what to do next. */
export function StateMessage({
  kind,
  children,
  action,
}: {
  kind: "loading" | "empty" | "error";
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className={`state state-${kind}`} role={kind === "error" ? "alert" : "status"}>
      <p>{children}</p>
      {action}
    </div>
  );
}
