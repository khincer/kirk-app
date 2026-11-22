import { useEnv } from "../../app/env";
import { useAsync } from "../../shared/hooks/useAsync";
import { PageHeading } from "../../shared/ui/PageHeading";
import { StateMessage } from "../../shared/ui/StateMessage";
import { ChecklistView } from "../checklists/ChecklistView";

export function NeedsPage() {
  const { api } = useEnv();
  const needs = useAsync(() => api.getNeedsList(), [api]);

  return (
    <>
      <PageHeading eyebrow="Notes" title="Needs" lead="Things you need to get, with no list or date." />
      {needs.status === "error" ? (
        <StateMessage kind="error">Needs could not be loaded: {needs.error.message}</StateMessage>
      ) : !needs.data ? (
        <StateMessage kind="loading">Loading…</StateMessage>
      ) : (
        <ChecklistView checklistId={needs.data.id} title="Needs" emptyText="No needs noted." />
      )}
    </>
  );
}
