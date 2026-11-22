import { useState } from "react";
import { AccountGate } from "../features/account/account";
import { SignInScreen } from "../features/account/SignInScreen";
import { AgendaPage } from "../features/agenda/AgendaPage";
import { SyncReviewPage } from "../features/conflicts/SyncReviewPage";
import { NeedsPage } from "../features/needs/NeedsPage";
import { GitHubPage } from "../features/github/GitHubPage";
import { OverviewPage } from "../features/overview/OverviewPage";
import { ReminderEditor } from "../features/reminders/editor/ReminderEditor";
import { RemindersPage } from "../features/reminders/RemindersPage";
import { SettingsPage } from "../features/settings/SettingsPage";
import { ShoppingPage } from "../features/shopping/ShoppingPage";
import { useAsync } from "../shared/hooks/useAsync";
import { IconSprite } from "../shared/ui/Icon";
import { ToastProvider } from "../shared/ui/Toast";
import { AppShell } from "./AppShell";
import { OpenEditorContext, type EditorTarget } from "./editor";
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
      <ToastProvider>
        <IconSprite />
        <AccountGate
          signIn={(session, onSignedIn) => (
            <SignInScreen session={session} onSignedIn={onSignedIn} sampleData={sampleData} />
          )}
        >
          <Screens sampleData={sampleData} />
        </AccountGate>
      </ToastProvider>
    </EnvProvider>
  );
}

function Screens({ sampleData }: { sampleData: boolean }) {
  const route = useHashRoute();
  const { api, version } = useEnv();
  const conflicts = useAsync(() => api.listConflicts(), [api, version]);
  const attention = useAsync(
    () =>
      Promise.all([api.listItems({ filter: "overdue" }), api.listItems({ filter: "today" })]).then(
        ([overdue, today]) => overdue.length + today.length,
      ),
    [api, version],
  );
  const [editing, setEditing] = useState<EditorTarget | null>(null);

  return (
    <OpenEditorContext.Provider value={setEditing}>
      <AppShell
        route={route}
        conflictCount={conflicts.data?.length ?? 0}
        dueCount={attention.data ?? 0}
        sampleData={sampleData}
      >
        {route.page === "overview" && <OverviewPage />}
        {route.page === "agenda" && <AgendaPage day={route.day} />}
        {route.page === "reminders" && (
          <RemindersPage filter={route.filter} categoryId={route.categoryId} />
        )}
        {route.page === "sync" && <SyncReviewPage />}
        {route.page === "github" && <GitHubPage />}
        {route.page === "shopping" && <ShoppingPage listId={route.listId} />}
        {route.page === "needs" && <NeedsPage />}
        {route.page === "settings" && <SettingsPage section={route.section} />}
      </AppShell>
      {editing && <ReminderEditor target={editing} onClose={() => setEditing(null)} />}
    </OpenEditorContext.Provider>
  );
}
