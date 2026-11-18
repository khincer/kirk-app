import type { ReactNode } from "react";
import { useEnv } from "./env";
import { PAGE_LABELS, type Route } from "./routes";
import { SyncIndicator } from "../features/account/SyncIndicator";
import { Icon, type IconName } from "../shared/ui/Icon";

interface NavLink {
  page: Route["page"];
  href: string;
  label: string;
  short: string;
  icon: IconName;
}

const WORKSPACE: NavLink[] = [
  { page: "overview", href: "#/", label: "Overview", short: "Home", icon: "home" },
  { page: "agenda", href: "#/agenda", label: "Agenda", short: "Agenda", icon: "calendar" },
  { page: "reminders", href: "#/reminders", label: "Reminders", short: "Reminders", icon: "check" },
  { page: "github", href: "#/github", label: "GitHub", short: "GitHub", icon: "github" },
  { page: "sync", href: "#/sync", label: "Sync review", short: "Sync", icon: "refresh" },
];
const SETTINGS: NavLink = {
  page: "settings",
  href: "#/settings",
  label: "Settings",
  short: "Settings",
  icon: "settings",
};
/** GitHub stays reachable on phones through Settings, Connections. */
const MOBILE: NavLink[] = [...WORKSPACE.filter((l) => l.page !== "github"), SETTINGS];

/** A visible number plus a spoken "2 due", kept as separate nodes so the name keeps its spaces. */
function count(n: number, what: string, className: string) {
  return (
    <>
      <span className={className} aria-hidden="true">
        {n}
      </span>{" "}
      <span className="visually-hidden">
        {n} {what}
      </span>
    </>
  );
}

interface Props {
  route: Route;
  conflictCount: number;
  dueCount: number;
  sampleData: boolean;
  children: ReactNode;
}

/** Sidebar and breadcrumb on wide screens, bottom bar under 760px. */
export function AppShell({ route, conflictCount, dueCount, sampleData, children }: Props) {
  const { zone, now } = useEnv();
  const dateLine = new Intl.DateTimeFormat("en-US", {
    weekday: "long",
    month: "long",
    day: "numeric",
    timeZone: zone(),
  }).format(now());

  const badge = (page: Route["page"]) => {
    if (page === "reminders" && dueCount > 0) return count(dueCount, "due", "badge-count");
    if (page === "sync" && conflictCount > 0) return count(conflictCount, "to review", "badge-count");
    return null;
  };

  const link = (l: NavLink) => (
    <li key={l.page}>
      <a href={l.href} aria-current={route.page === l.page ? "page" : undefined}>
        <Icon name={l.icon} />
        <span>{l.label}</span> {badge(l.page)}
      </a>
    </li>
  );

  return (
    <div className="shell">
      <aside className="sidebar">
        <a className="brand" href="#/">
          <span className="logo">
            <Icon name="spark" />
          </span>
          daymark
        </a>
        <nav aria-label="Main" className="sidebar-nav">
          <p className="nav-label" id="nav-workspace">
            Workspace
          </p>
          <ul className="nav" aria-labelledby="nav-workspace">
            {WORKSPACE.map(link)}
          </ul>
          <div className="sidebar-bottom">
            <p className="nav-label" id="nav-preferences">
              Preferences
            </p>
            <ul className="nav" aria-labelledby="nav-preferences">
              {link(SETTINGS)}
            </ul>
            {sampleData && (
              <p className="nav-note">Sample data in this browser. Changes are lost on reload.</p>
            )}
          </div>
        </nav>
      </aside>

      <div className="main">
        <header className="topbar">
          <p className="crumb">
            Workspace <span aria-hidden="true">/</span>{" "}
            <strong>{PAGE_LABELS[route.page]}</strong>
          </p>
          <div className="topbar-tools">
            <p className="topbar-date">{dateLine}</p>
            <SyncIndicator />
          </div>
        </header>
        <main className="page" key={route.page}>
          {children}
        </main>
      </div>

      <nav className="mobile-nav" aria-label="Mobile">
        <ul>
          {MOBILE.map((l) => (
            <li key={l.page}>
              <a href={l.href} aria-current={route.page === l.page ? "page" : undefined}>
                <Icon name={l.icon} />
                <span>{l.short}</span>{" "}
                {l.page === "sync" &&
                  conflictCount > 0 &&
                  count(conflictCount, "to review", "dot-count")}
              </a>
            </li>
          ))}
        </ul>
      </nav>
    </div>
  );
}
