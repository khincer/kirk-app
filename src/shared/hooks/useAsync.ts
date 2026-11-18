import { useEffect, useState, type DependencyList } from "react";

export type AsyncState<T> =
  | { status: "loading"; data?: T }
  | { status: "error"; error: Error; data?: T }
  | { status: "ready"; data: T };

/**
 * Runs `load` whenever `deps` change. Keeps the previous data while a reload
 * is in flight so lists do not flash empty after every change.
 */
export function useAsync<T>(load: () => Promise<T>, deps: DependencyList): AsyncState<T> {
  const [state, setState] = useState<AsyncState<T>>({ status: "loading" });

  useEffect(() => {
    let active = true;
    setState((prev) => ({ status: "loading", data: prev.data }));
    load().then(
      (data) => active && setState({ status: "ready", data }),
      (error: unknown) =>
        active &&
        setState((prev) => ({
          status: "error",
          error: error instanceof Error ? error : new Error(String(error)),
          data: prev.data,
        })),
    );
    return () => {
      active = false;
    };
  }, deps);

  return state;
}
