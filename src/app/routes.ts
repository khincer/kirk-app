import { useEffect, useState } from "react";
import type { ItemFilter } from "../shared/api/types";

export type SettingsSection = "preferences" | "account" | "categories" | "connections";

export type Route =
  | { page: "overview" }
  | { page: "agenda"; day: string | null }
  | { page: "reminders"; filter: ItemFilter; categoryId: string | null }
  | { page: "sync" }
  | { page: "github" }
  | { page: "settings"; section: SettingsSection };

export const PAGE_LABELS: Record<Route["page"], string> = {
  overview: "Overview",
  agenda: "Agenda",
  reminders: "Reminders",
  sync: "Sync review",
  github: "GitHub",
  settings: "Settings",
};

const FILTERS: ItemFilter[] = ["all", "today", "upcoming", "overdue", "completed"];
const SECTIONS: SettingsSection[] = ["preferences", "account", "categories", "connections"];

/** Hash routes keep the app a static bundle that works inside the Tauri webview. */
export function parseRoute(hash: string): Route {
  const [path, search = ""] = hash.replace(/^#/, "").split("?");
  const params = new URLSearchParams(search);
  switch (path) {
    case "/agenda": {
      const day = params.get("day");
      return { page: "agenda", day: day && /^\d{4}-\d{2}-\d{2}$/.test(day) ? day : null };
    }
    case "/reminders": {
      const filter = params.get("filter") as ItemFilter | null;
      return {
        page: "reminders",
        filter: filter && FILTERS.includes(filter) ? filter : "all",
        categoryId: params.get("category"),
      };
    }
    case "/sync":
    case "/conflicts":
      return { page: "sync" };
    case "/github":
      return { page: "github" };
    case "/settings": {
      const section = params.get("section") as SettingsSection | null;
      return {
        page: "settings",
        section: section && SECTIONS.includes(section) ? section : "preferences",
      };
    }
    default:
      return { page: "overview" };
  }
}

export function remindersHref(filter: ItemFilter, categoryId?: string | null): string {
  const params = new URLSearchParams({ filter });
  if (categoryId) params.set("category", categoryId);
  return `#/reminders?${params}`;
}

export function agendaHref(day?: string): string {
  return day ? `#/agenda?day=${day}` : "#/agenda";
}

export function settingsHref(section: SettingsSection): string {
  return `#/settings?section=${section}`;
}

export function useHashRoute(): Route {
  const [route, setRoute] = useState(() => parseRoute(window.location.hash));
  useEffect(() => {
    const onChange = () => setRoute(parseRoute(window.location.hash));
    window.addEventListener("hashchange", onChange);
    return () => window.removeEventListener("hashchange", onChange);
  }, []);
  return route;
}
