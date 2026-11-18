import { createContext, useContext } from "react";

/** Opens the reminder editor: an item id to edit, or null for a new reminder. */
export const OpenEditorContext = createContext<(itemId: string | null) => void>(() => {});

export function useOpenEditor() {
  return useContext(OpenEditorContext);
}
