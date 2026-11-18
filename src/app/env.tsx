import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";
import type { OrganizerApi } from "../shared/api/types";
import { localPreferenceStore, type PreferenceStore } from "../shared/preferences/preferences";

export interface AppEnv {
  api: OrganizerApi;
  /** IANA zone the user is in right now. */
  zone: () => string;
  now: () => Date;
  /** Device preferences; defaults to localStorage. */
  preferences?: PreferenceStore;
}

interface EnvValue extends Required<AppEnv> {
  /** Increments after every successful change so every view refetches. */
  version: number;
  changed: () => void;
}

const EnvContext = createContext<EnvValue | null>(null);

export function EnvProvider({ env, children }: { env: AppEnv; children: ReactNode }) {
  const [version, setVersion] = useState(0);
  const changed = useCallback(() => setVersion((v) => v + 1), []);
  const preferences = useMemo(() => env.preferences ?? localPreferenceStore(), [env.preferences]);
  const value = useMemo(
    () => ({ ...env, preferences, version, changed }),
    [env, preferences, version, changed],
  );
  return <EnvContext.Provider value={value}>{children}</EnvContext.Provider>;
}

export function useEnv(): EnvValue {
  const value = useContext(EnvContext);
  if (!value) throw new Error("useEnv must be used inside <EnvProvider>");
  return value;
}
