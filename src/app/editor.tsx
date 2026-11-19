import { createContext, useContext } from "react";

/** What the editor opens on: an existing item, or a new one optionally on a given date. */
export type EditorTarget = { itemId: string } | { itemId: null; date?: string };

export const OpenEditorContext = createContext<(target: EditorTarget) => void>(() => {});

export function useOpenEditor() {
  return useContext(OpenEditorContext);
}
