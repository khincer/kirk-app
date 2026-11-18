import { useState } from "react";
import { CategoriesPage } from "../features/categories/CategoriesPage";
import { ConflictsPage } from "../features/conflicts/ConflictsPage";
import { ReminderEditor } from "../features/reminders/editor/ReminderEditor";
import { OverviewPage } from "../features/reminders/OverviewPage";
import { RemindersPage } from "../features/reminders/RemindersPage";
import { useAsync } from "../shared/hooks/useAsync";
import { AppShell } from "./AppShell";
import { OpenEditorContext } from "./editor";
import { EnvProvider, useEnv, type AppEnv } from "./env";
import { useHashRoute } from "./routes";

interface Props {
  env: AppEnv;
  /** True when running on the in-memory sample data instead of the Rust core. */
  sampleData?: boolean;
}

export function App({ env, sampleData = false }: Props) {
  return (
    <EnvProvider env={env}>
      <Screens sampleData={sampleData} />
    </EnvProvider>
  );
}

function Screens({ sampleData }: { sampleData: boolean }) {
  const route = useHashRoute();
  const { api, version } = useEnv();
  const conflicts = useAsync(() => api.listConflicts(), [api, version]);
  // `undefined` = closed, `null` = new reminder, string = edit that item.
  const [editing, setEditing] = useState<string | null | undefined>(undefined);

  return (
    <OpenEditorContext.Provider value={setEditing}>
      <AppShell
        route={route}
        conflictCount={conflicts.data?.length ?? 0}
        sampleData={sampleData}
      >
        {route.page === "overview" && <OverviewPage />}
        {route.page === "reminders" && (
          <RemindersPage filter={route.filter} categoryId={route.categoryId} />
        )}
        {route.page === "categories" && <CategoriesPage />}
        {route.page === "conflicts" && <ConflictsPage />}
      </AppShell>
      {editing !== undefined && (
        <ReminderEditor itemId={editing} onClose={() => setEditing(undefined)} />
      )}
    </OpenEditorContext.Provider>
  );
}
