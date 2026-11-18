import { useState, type FormEvent } from "react";
import { useEnv } from "../../app/env";
import type { Category, TimeMode } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { StateMessage } from "../../shared/ui/StateMessage";
import { CategoryRow } from "./CategoryRow";

export function CategoriesPage() {
  const { api, version, changed } = useEnv();
  const categories = useAsync(() => api.listCategories(), [api, version]);
  const [name, setName] = useState("");
  const [mode, setMode] = useState<TimeMode>("floating");
  const [nameError, setNameError] = useState<string | null>(null);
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

  async function add(event: FormEvent) {
    event.preventDefault();
    if (!name.trim()) {
      setNameError("A category needs a name.");
      document.getElementById("new-category-name")?.focus();
      return;
    }
    setNameError(null);
    if (await run(() => api.createCategory({ name, defaultTimeMode: mode }), "Not added")) {
      setName("");
    }
  }

  const rename = (c: Category, newName: string) =>
    run(
      () => api.updateCategory(c.id, { name: newName, defaultTimeMode: c.defaultTimeMode }),
      `${c.name} was not renamed`,
    );
  const changeMode = (c: Category, defaultTimeMode: TimeMode) =>
    void run(
      () => api.updateCategory(c.id, { name: c.name, defaultTimeMode }),
      `${c.name} was not updated`,
    );
  const remove = (c: Category) =>
    void run(() => api.deleteCategory(c.id), `${c.name} was not deleted`);

  return (
    <>
      <header className="page-header">
        <div>
          <h1>Categories</h1>
          <p className="page-sub">
            A category's default time sets new reminders to floating or fixed. You can still
            change it per reminder.
          </p>
        </div>
      </header>

      <form className="card add-category" onSubmit={add} noValidate>
        <div className="field">
          <label htmlFor="new-category-name">New category</label>
          <input
            id="new-category-name"
            value={name}
            onChange={(e) => setName(e.target.value)}
            autoComplete="off"
            aria-invalid={nameError ? true : undefined}
            aria-describedby={nameError ? "new-category-error" : undefined}
          />
          {nameError && (
            <p id="new-category-error" className="field-error">
              <span className="field-error-mark" role="img" aria-label="Error">
                !
              </span>{" "}
              {nameError}
            </p>
          )}
        </div>
        <div className="field">
          <label htmlFor="new-category-mode">Default time</label>
          <select
            id="new-category-mode"
            value={mode}
            onChange={(e) => setMode(e.target.value as TimeMode)}
          >
            <option value="floating">Floating</option>
            <option value="fixed">Fixed</option>
          </select>
        </div>
        <button type="submit" className="button primary">
          Add category
        </button>
      </form>

      {error && <StateMessage kind="error">{error}</StateMessage>}

      <section className="card">
        {categories.status === "error" ? (
          <StateMessage kind="error">
            Categories could not be loaded: {categories.error.message}
          </StateMessage>
        ) : !categories.data ? (
          <StateMessage kind="loading">Loading categories…</StateMessage>
        ) : categories.data.length === 0 ? (
          <StateMessage kind="empty">No categories yet. Add the first one above.</StateMessage>
        ) : (
          <ul className="category-list" aria-label="Categories">
            {categories.data.map((c) => (
              <CategoryRow
                key={`${c.id}-${c.name}`}
                category={c}
                onRename={rename}
                onModeChange={changeMode}
                onDelete={remove}
              />
            ))}
          </ul>
        )}
      </section>
    </>
  );
}
