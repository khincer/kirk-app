import { useState, type FormEvent } from "react";
import { useEnv } from "../../app/env";
import type { Category, TimeMode } from "../../shared/api/types";
import { useAsync } from "../../shared/hooks/useAsync";
import { Icon } from "../../shared/ui/Icon";
import { StateMessage } from "../../shared/ui/StateMessage";
import { useToast } from "../../shared/ui/Toast";
import { CategoryRow } from "./CategoryRow";

export function CategoriesSection() {
  const { api, version, changed } = useEnv();
  const toast = useToast();
  const categories = useAsync(() => api.listCategories(), [api, version]);
  const [name, setName] = useState("");
  const [mode, setMode] = useState<TimeMode>("floating");
  const [nameError, setNameError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function run(action: () => Promise<unknown>, failure: string, done: string): Promise<boolean> {
    setError(null);
    try {
      await action();
      changed();
      toast(done);
      return true;
    } catch (err) {
      setError(`${failure}: ${(err as Error).message}`);
      return false;
    }
  }

  async function add(event: FormEvent) {
    event.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) {
      setNameError("A category needs a name.");
      document.getElementById("new-category-name")?.focus();
      return;
    }
    setNameError(null);
    if (
      await run(
        () => api.createCategory({ name: trimmed, defaultTimeMode: mode }),
        "Not added",
        `${trimmed} added`,
      )
    ) {
      setName("");
    }
  }

  const rename = (c: Category, newName: string) =>
    run(
      () => api.updateCategory(c.id, { name: newName, defaultTimeMode: c.defaultTimeMode }),
      `${c.name} was not renamed`,
      `Renamed to ${newName.trim()}`,
    );
  const changeMode = (c: Category, defaultTimeMode: TimeMode) =>
    void run(
      () => api.updateCategory(c.id, { name: c.name, defaultTimeMode }),
      `${c.name} was not updated`,
      `${c.name} now defaults to ${defaultTimeMode} time`,
    );
  const remove = (c: Category) =>
    void run(() => api.deleteCategory(c.id), `${c.name} was not deleted`, `${c.name} deleted`);

  return (
    <section className="card" aria-labelledby="categories-heading">
      <div className="card-head">
        <div>
          <h2 id="categories-heading">Categories</h2>
          <p>
            A category's default time sets new reminders to floating or fixed. You can still change
            it per reminder.
          </p>
        </div>
      </div>

      <form className="add-category" onSubmit={add} noValidate>
        <div className="field">
          <label htmlFor="new-category-name">New category</label>
          <input
            id="new-category-name"
            value={name}
            placeholder="e.g. Car"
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
        <button type="submit" className="primary">
          <Icon name="plus" />
          Add category
        </button>
      </form>

      {error && <StateMessage kind="error">{error}</StateMessage>}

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
  );
}
