import { useEffect, useState } from "react";
import type { ItemFilter } from "../shared/api/types";

export type Route =
  | { page: "overview" }
  | { page: "reminders"; filter: ItemFilter; categoryId: string | null }
  | { page: "categories" }
  | { page: "conflicts" };

const FILTERS: ItemFilter[] = ["today", "upcoming", "overdue", "all", "completed"];

/** Hash routes keep the app a static bundle that works inside the Tauri webview. */
export function parseRoute(hash: string): Route {
  const [path, search = ""] = hash.replace(/^#/, "").split("?");
  const params = new URLSearchParams(search);
  switch (path) {
    case "/reminders": {
      const filter = params.get("filter") as ItemFilter | null;
      return {
        page: "reminders",
        filter: filter && FILTERS.includes(filter) ? filter : "today",
        categoryId: params.get("category"),
      };
    }
    case "/categories":
      return { page: "categories" };
    case "/conflicts":
      return { page: "conflicts" };
    default:
      return { page: "overview" };
  }
}

export function remindersHref(filter: ItemFilter, categoryId?: string | null): string {
  const params = new URLSearchParams({ filter });
  if (categoryId) params.set("category", categoryId);
  return `#/reminders?${params}`;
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
