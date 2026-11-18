import { useEffect, useId, useMemo, useRef, useState } from "react";
import { useEnv } from "../../../app/env";
import type { Category } from "../../../shared/api/types";
import { useAsync } from "../../../shared/hooks/useAsync";
import { formatInstant, listZones, weekdayOf } from "../../../shared/time/zones";
import {
  draftFromItem,
  draftToInput,
  newDraft,
  previewInput,
  validateDraft,
  type Draft,
  type DraftField,
  type RepeatPreset,
} from "./draft";
import { EditorForm, fieldId, type PreviewState } from "./EditorForm";

const FIELD_ORDER: DraftField[] = [
  "title",
  "date",
  "time",
  "zone",
  "weekdays",
  "monthDay",
  "yearDay",
  "until",
];

interface Props {
  /** Item to edit, or null to create one. */
  itemId: string | null;
  onClose: () => void;
}

/** Modal editor for a reminder or event. */
export function ReminderEditor({ itemId, onClose }: Props) {
  const { api, zone, now, version } = useEnv();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const titleId = useId();

  const categories = useAsync(() => api.listCategories(), [api, version]);
  const item = useAsync(
    () => (itemId ? api.getItem(itemId) : Promise.resolve(null)),
    [api, itemId],
  );

  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
  }, []);

  const heading = !itemId
    ? "New reminder"
    : item.data?.kind === "event"
      ? "Edit event"
      : "Edit reminder";

  return (
    <dialog
      ref={dialogRef}
      className="editor-dialog"
      aria-labelledby={titleId}
      onClose={onClose}
    >
      <h2 id={titleId}>{heading}</h2>
      {item.status === "error" ? (
        <div className="state">
          <p>This reminder could not be opened: {item.error.message}</p>
          <button type="button" className="button" onClick={() => dialogRef.current?.close()}>
            Close
          </button>
        </div>
      ) : item.status === "loading" ? (
        <p className="state">Opening the reminder…</p>
      ) : (
        <EditorBody
          key={itemId ?? "new"}
          initial={item.data ? draftFromItem(item.data, zone()) : newDraft(now(), zone())}
          itemId={itemId}
          categories={categories.data ?? []}
          close={() => dialogRef.current?.close()}
        />
      )}
    </dialog>
  );
}

interface BodyProps {
  initial: Draft;
  itemId: string | null;
  categories: Category[];
  close: () => void;
}

function EditorBody({ initial, itemId, categories, close }: BodyProps) {
  const { api, zone, changed } = useEnv();
  const idPrefix = useId();
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState<Set<DraftField>>(new Set());
  const [submitted, setSubmitted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [preview, setPreview] = useState<PreviewState>({ status: "loading" });
  const zones = useMemo(() => listZones(), []);

  const allErrors = validateDraft(draft);
  const visibleErrors = Object.fromEntries(
    Object.entries(allErrors).filter(([field]) => submitted || touched.has(field as DraftField)),
  );

  const previewKey = JSON.stringify(previewInput(draft, zone()));
  useEffect(() => {
    const input = previewInput(draft, zone());
    if (!input) {
      setPreview({ status: "incomplete" });
      return;
    }
    let active = true;
    setPreview((p) => (p.status === "ready" ? p : { status: "loading" }));
    const timer = setTimeout(() => {
      api.nextOccurrences({ draft: input, count: 3 }).then(
        (dates) =>
          active &&
          setPreview({ status: "ready", dates: dates.map((d) => formatInstant(d, zone())) }),
        (err: Error) => active && setPreview({ status: "error", message: err.message }),
      );
    }, 150);
    return () => {
      active = false;
      clearTimeout(timer);
    };
    // Re-run only when the schedule itself changes, not on every keystroke in the title.
  }, [api, previewKey]);

  function update(patch: Partial<Draft>) {
    setDraft((d) => ({ ...d, ...patch }));
  }

  function changeCategory(categoryId: string) {
    setDraft((d) => {
      if (d.timeModeChosen) return { ...d, categoryId };
      const category = categories.find((c) => c.id === categoryId);
      return { ...d, categoryId, timeMode: category?.defaultTimeMode ?? "floating" };
    });
  }

  function changeRepeat(repeat: RepeatPreset) {
    setDraft((d) => {
      if (!d.date) return { ...d, repeat };
      // Start the new preset from the chosen date.
      const day = String(Number(d.date.slice(8, 10)));
      return {
        ...d,
        repeat,
        weekdays: d.repeat === "weekly" ? d.weekdays : [weekdayOf(d.date)],
        monthDay: d.repeat === "monthly" ? d.monthDay : day,
        yearMonth: d.repeat === "yearly" ? d.yearMonth : String(Number(d.date.slice(5, 7))),
        yearDay: d.repeat === "yearly" ? d.yearDay : day,
      };
    });
  }

  function blur(field: DraftField) {
    setTouched((t) => (t.has(field) ? t : new Set(t).add(field)));
  }

  async function submit() {
    setSubmitted(true);
    const first = FIELD_ORDER.find((f) => allErrors[f]);
    if (first) {
      document.getElementById(fieldId(idPrefix, first))?.focus();
      return;
    }
    setSaving(true);
    setFormError(null);
    try {
      const input = draftToInput(draft, zone());
      if (itemId) await api.updateItem(itemId, input);
      else await api.createItem(input);
      changed();
      close();
    } catch (err) {
      setFormError(`Not saved: ${(err as Error).message}`);
    } finally {
      setSaving(false);
    }
  }

  async function remove() {
    if (!itemId) return;
    try {
      await api.deleteItem(itemId);
      changed();
      close();
    } catch (err) {
      setFormError(`Not deleted: ${(err as Error).message}`);
    }
  }

  const deleteControls = itemId ? (
    confirmDelete ? (
      <span className="confirm-delete" role="group" aria-label="Confirm delete">
        <button type="button" className="button danger" onClick={remove}>
          Delete for good
        </button>
        <button type="button" className="button" onClick={() => setConfirmDelete(false)} autoFocus>
          Keep it
        </button>
      </span>
    ) : (
      <button type="button" className="button quiet-danger" onClick={() => setConfirmDelete(true)}>
        Delete
      </button>
    )
  ) : undefined;

  return (
    <EditorForm
      idPrefix={idPrefix}
      draft={draft}
      errors={visibleErrors}
      categories={categories}
      zones={zones}
      preview={preview}
      saving={saving}
      formError={formError}
      isNew={!itemId}
      onChange={update}
      onCategoryChange={changeCategory}
      onRepeatChange={changeRepeat}
      onBlurField={blur}
      onSubmit={submit}
      onCancel={close}
      deleteControls={deleteControls}
    />
  );
}
