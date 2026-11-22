import { useState, type FormEvent } from "react";
import { useEnv } from "../../app/env";
import { shoppingHref } from "../../app/routes";
import type { Checklist } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { Icon } from "../../shared/ui/Icon";
import { PageHeading } from "../../shared/ui/PageHeading";
import { StateMessage } from "../../shared/ui/StateMessage";
import { ChecklistView } from "../checklists/ChecklistView";

function FieldError({ id, children }: { id: string; children: string }) {
  return (
    <p id={id} className="field-error">
      <span className="field-error-mark" role="img" aria-label="Error">
        !
      </span>{" "}
      {children}
    </p>
  );
}

export function ShoppingPage({ listId }: { listId: string | null }) {
  const { api, version, changed } = useEnv();
  const lists = useAsync(() => api.listChecklists(), [api, version]);
  const [error, setError] = useState<string | null>(null);

  async function run(action: () => Promise<unknown>, failure: string): Promise<boolean> {
    setError(null);
    try {
      await action();
      changed();
      return true;
    } catch (err) {
      setError(`${failure}: ${(err as Error).message}`);
      return false;
    }
  }

  const list = listId ? lists.data?.find((l) => l.id === listId) : undefined;

  return (
    <>
      {!listId && (
        <PageHeading eyebrow="Lists" title="Shopping" lead="Lists with no dates. Tick things off as you go." />
      )}
      {error && <StateMessage kind="error">{error}</StateMessage>}
      {lists.status === "error" ? (
        <StateMessage kind="error">Lists could not be loaded: {lists.error.message}</StateMessage>
      ) : !lists.data ? (
        <StateMessage kind="loading">Loading lists…</StateMessage>
      ) : !listId ? (
        <ListIndex lists={lists.data} onCreate={(name) => run(() => api.createChecklist(name), "Not added")} />
      ) : !list ? (
        <StateMessage
          kind="empty"
          action={
            <a className="secondary" href={shoppingHref()}>
              All lists
            </a>
          }
        >
          That list is gone.
        </StateMessage>
      ) : (
        <>
          <ListHeader
            list={list}
            onRename={(name) => run(() => api.renameChecklist(list.id, name), "Not renamed")}
            onDelete={async () => {
              // Leave the list first so it never renders as "gone", then refresh.
              try {
                await api.deleteChecklist(list.id);
                window.addEventListener("hashchange", changed, { once: true });
                window.location.hash = shoppingHref();
              } catch (err) {
                setError(`Not deleted: ${(err as Error).message}`);
              }
            }}
          />
          <ChecklistView checklistId={list.id} title={list.name} />
        </>
      )}
    </>
  );
}

function ListIndex({
  lists,
  onCreate,
}: {
  lists: Checklist[];
  onCreate: (name: string) => Promise<boolean>;
}) {
  const [name, setName] = useState("");
  const [nameError, setNameError] = useState<string | null>(null);

  async function add(event: FormEvent) {
    event.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) {
      setNameError("A list needs a name.");
      document.getElementById("new-list-name")?.focus();
      return;
    }
    setNameError(null);
    if (await onCreate(trimmed)) setName("");
  }

  return (
    <section className="card" aria-label="Shopping lists">
      <form className="add-entry" onSubmit={add} noValidate>
        <div className="field">
          <label htmlFor="new-list-name">New list</label>
          <input
            id="new-list-name"
            value={name}
            placeholder="e.g. Supermarket"
            onChange={(e) => setName(e.target.value)}
            autoComplete="off"
            aria-invalid={nameError ? true : undefined}
            aria-describedby={nameError ? "new-list-error" : undefined}
          />
          {nameError && <FieldError id="new-list-error">{nameError}</FieldError>}
        </div>
        <button type="submit" className="primary">
          <Icon name="plus" />
          Add list
        </button>
      </form>

      {lists.length === 0 ? (
        <StateMessage kind="empty">No lists yet. Add the first one above.</StateMessage>
      ) : (
        <ul className="list-index" aria-label="Lists">
          {lists.map((l) => (
            <li key={l.id}>
              <a href={shoppingHref(l.id)}>
                <span className="list-index-name">{l.name}</span>
                <span className="list-index-count">{l.openCount} left</span>
              </a>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function ListHeader({
  list,
  onRename,
  onDelete,
}: {
  list: Checklist;
  onRename: (name: string) => Promise<boolean>;
  onDelete: () => void;
}) {
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(list.name);
  const [nameError, setNameError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!name.trim()) {
      setNameError("A list needs a name.");
      return;
    }
    if (await onRename(name.trim())) {
      setRenaming(false);
      setNameError(null);
    }
  }

  return (
    <>
      <PageHeading eyebrow="Shopping list" title={list.name} lead={`${list.openCount} left`} />
      <div className="list-manage">
        <a className="secondary" href={shoppingHref()}>
          <Icon name="chevron-left" />
          All lists
        </a>
        {renaming ? (
          <form className="category-rename" onSubmit={save} noValidate>
            <label htmlFor="rename-list" className="visually-hidden">
              New name for {list.name}
            </label>
            <input
              id="rename-list"
              value={name}
              onChange={(e) => setName(e.target.value)}
              aria-invalid={nameError ? true : undefined}
              aria-describedby={nameError ? "rename-list-error" : undefined}
              autoFocus
            />
            <button type="submit" className="primary">
              Save
            </button>
            <button
              type="button"
              className="secondary"
              onClick={() => {
                setRenaming(false);
                setName(list.name);
                setNameError(null);
              }}
            >
              Cancel
            </button>
            {nameError && <FieldError id="rename-list-error">{nameError}</FieldError>}
          </form>
        ) : confirming ? (
          <div className="category-confirm" role="group" aria-label={`Delete ${list.name}?`}>
            <p>This removes the list and everything on it.</p>
            <button type="button" className="danger" onClick={onDelete}>
              Delete {list.name}
            </button>
            <button type="button" className="secondary" onClick={() => setConfirming(false)} autoFocus>
              Keep it
            </button>
          </div>
        ) : (
          <div className="category-actions">
            <button type="button" className="secondary" onClick={() => setRenaming(true)}>
              Rename list
            </button>
            <button type="button" className="quiet-danger" onClick={() => setConfirming(true)}>
              Delete list
            </button>
          </div>
        )}
      </div>
    </>
  );
}
