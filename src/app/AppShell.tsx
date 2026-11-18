import type { ReactNode } from "react";
import type { Route } from "./routes";

const LINKS: { page: Route["page"]; href: string; label: string }[] = [
  { page: "overview", href: "#/", label: "Overview" },
  { page: "reminders", href: "#/reminders", label: "Reminders" },
  { page: "categories", href: "#/categories", label: "Categories" },
  { page: "conflicts", href: "#/conflicts", label: "Conflicts" },
];

interface Props {
  route: Route;
  conflictCount: number;
  sampleData: boolean;
  children: ReactNode;
}

/** Side navigation on wide screens, bottom bar on phones. */
export function AppShell({ route, conflictCount, sampleData, children }: Props) {
  return (
    <div className="shell">
      <nav className="nav" aria-label="Main">
        <ul>
          {LINKS.map((link) => (
            <li key={link.page}>
              <a href={link.href} aria-current={route.page === link.page ? "page" : undefined}>
                <span>{link.label}</span>
                {link.page === "conflicts" && conflictCount > 0 && (
                  <span className="nav-count">
                    {conflictCount}
                    <span className="visually-hidden"> unresolved</span>
                  </span>
                )}
              </a>
            </li>
          ))}
        </ul>
        {sampleData && (
          <p className="nav-note">
            Sample data in this browser. Changes are lost when you reload.
          </p>
        )}
      </nav>
      <main className="main">{children}</main>
    </div>
  );
}
