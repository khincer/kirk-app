import { useId, type FormEvent, type ReactNode } from "react";
import type { Category, Weekday } from "../../../shared/api/types";
import { Icon } from "../../../shared/ui/Icon";
import { MONTHS, WEEKDAYS } from "../../../shared/time/recurrence";
import type { Draft, DraftErrors, DraftField, RepeatPreset } from "./draft";

export type PreviewState =
  | { status: "incomplete" }
  | { status: "loading" }
  | { status: "error"; message: string }
  | { status: "ready"; dates: string[] };

interface Props {
  idPrefix: string;
  draft: Draft;
  errors: DraftErrors;
  categories: Category[];
  zones: string[];
  preview: PreviewState;
  saving: boolean;
  formError: string | null;
  isNew: boolean;
  onChange: (patch: Partial<Draft>) => void;
  onCategoryChange: (categoryId: string) => void;
  onRepeatChange: (repeat: RepeatPreset) => void;
  onBlurField: (field: DraftField) => void;
  onSubmit: () => void;
  onCancel: () => void;
  deleteControls?: ReactNode;
}

export function fieldId(prefix: string, field: DraftField): string {
  return `${prefix}-${field}`;
}

const REPEAT_OPTIONS: { value: RepeatPreset; label: string }[] = [
  { value: "none", label: "Does not repeat" },
  { value: "daily", label: "Daily" },
  { value: "weekly", label: "Weekly" },
  { value: "monthly", label: "Monthly" },
  { value: "yearly", label: "Yearly" },
];

function FieldError({ id, message }: { id: string; message?: string }) {
  if (!message) return null;
  return (
    <p id={id} className="field-error">
      <span className="field-error-mark" role="img" aria-label="Error">
        !
      </span>{" "}
      {message}
    </p>
  );
}

/** Wires a control to its error message: aria-invalid and aria-describedby only while invalid. */
function errorProps(id: string, message: string | undefined, hintId?: string) {
  const describedBy = [message ? `${id}-error` : null, hintId].filter(Boolean).join(" ");
  return {
    "aria-invalid": message ? (true as const) : undefined,
    "aria-describedby": describedBy || undefined,
  };
}

export function EditorForm({
  idPrefix,
  draft,
  errors,
  categories,
  zones,
  preview,
  saving,
  formError,
  isNew,
  onChange,
  onCategoryChange,
  onRepeatChange,
  onBlurField,
  onSubmit,
  onCancel,
  deleteControls,
}: Props) {
  const id = (field: DraftField) => fieldId(idPrefix, field);
  const zoneListId = useId();
  const kindName = useId();
  const modeName = useId();
  const category = categories.find((c) => c.id === draft.categoryId);
  const noun = draft.kind === "event" ? "event" : "reminder";

  function submit(event: FormEvent) {
    event.preventDefault();
    onSubmit();
  }

  return (
    <form className="editor" noValidate onSubmit={submit}>
      <div className="form-grid">
        <div className="field wide">
          <label htmlFor={id("title")}>Title</label>
          <input
            id={id("title")}
            value={draft.title}
            placeholder="e.g. Pay the electricity bill"
            onChange={(e) => onChange({ title: e.target.value })}
            onBlur={() => onBlurField("title")}
            autoComplete="off"
            required
            autoFocus
            {...errorProps(id("title"), errors.title)}
          />
          <FieldError id={`${id("title")}-error`} message={errors.title} />
        </div>

        <fieldset className="field">
          <legend>Type</legend>
          <div className="segmented">
            {(["reminder", "event"] as const).map((kind) => (
              <label key={kind} className="segment">
                <input
                  type="radio"
                  name={kindName}
                  value={kind}
                  checked={draft.kind === kind}
                  onChange={() => onChange({ kind })}
                />
                <span>{kind === "reminder" ? "Reminder" : "Event"}</span>
              </label>
            ))}
          </div>
        </fieldset>

        <div className="field">
          <label htmlFor={`${idPrefix}-category`}>Category</label>
          <select
            id={`${idPrefix}-category`}
            value={draft.categoryId}
            onChange={(e) => onCategoryChange(e.target.value)}
          >
            <option value="">No category</option>
            {categories.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </div>

        <div className="field">
          <label htmlFor={id("date")}>Date</label>
          <input
            id={id("date")}
            type="date"
            value={draft.date}
            onChange={(e) => onChange({ date: e.target.value })}
            onBlur={() => onBlurField("date")}
            required
            {...errorProps(id("date"), errors.date)}
          />
          <FieldError id={`${id("date")}-error`} message={errors.date} />
        </div>
        <div className="field">
          <label htmlFor={id("time")}>Time</label>
          <input
            id={id("time")}
            type="time"
            value={draft.time}
            onChange={(e) => onChange({ time: e.target.value })}
            onBlur={() => onBlurField("time")}
            required
            {...errorProps(id("time"), errors.time)}
          />
          <FieldError id={`${id("time")}-error`} message={errors.time} />
        </div>

        <fieldset className="field wide">
          <legend>When you travel</legend>
          <div className="choice-list">
            <label className="choice">
              <input
                type="radio"
                name={modeName}
                checked={draft.timeMode === "floating"}
                onChange={() => onChange({ timeMode: "floating", timeModeChosen: true })}
              />
              <span>
                <strong>Floating</strong>
                <span className="hint">Same clock time wherever you are, like medication.</span>
              </span>
            </label>
            <label className="choice">
              <input
                type="radio"
                name={modeName}
                checked={draft.timeMode === "fixed"}
                onChange={() => onChange({ timeMode: "fixed", timeModeChosen: true })}
              />
              <span>
                <strong>Fixed</strong>
                <span className="hint">Stays at this time in one zone, like an appointment.</span>
              </span>
            </label>
          </div>
          {category && !draft.timeModeChosen && (
            <p className="hint">
              {category.name} uses {category.defaultTimeMode} time by default.
            </p>
          )}
        </fieldset>

        {draft.timeMode === "fixed" && (
          <div className="field wide">
            <label htmlFor={id("zone")}>Time zone</label>
            <input
              id={id("zone")}
              list={zoneListId}
              value={draft.zone}
              onChange={(e) => onChange({ zone: e.target.value })}
              onBlur={() => onBlurField("zone")}
              autoComplete="off"
              spellCheck={false}
              required
              {...errorProps(id("zone"), errors.zone, `${id("zone")}-hint`)}
            />
            <datalist id={zoneListId}>
              {zones.map((z) => (
                <option key={z} value={z} />
              ))}
            </datalist>
            <p id={`${id("zone")}-hint`} className="hint">
              Type to search, for example "Lisbon" or "New_York".
            </p>
            <FieldError id={`${id("zone")}-error`} message={errors.zone} />
          </div>
        )}

        <div className="field">
          <label htmlFor={`${idPrefix}-repeat`}>Repeat</label>
          <select
            id={`${idPrefix}-repeat`}
            value={draft.repeat}
            onChange={(e) => onRepeatChange(e.target.value as RepeatPreset)}
          >
            {REPEAT_OPTIONS.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </select>
        </div>

        {draft.repeat !== "none" ? (
          <div className="field">
            <label htmlFor={id("until")}>Ends on (optional)</label>
            <input
              id={id("until")}
              type="date"
              value={draft.until}
              min={draft.date || undefined}
              onChange={(e) => onChange({ until: e.target.value })}
              onBlur={() => onBlurField("until")}
              {...errorProps(id("until"), errors.until)}
            />
            <FieldError id={`${id("until")}-error`} message={errors.until} />
          </div>
        ) : (
          <div aria-hidden="true" />
        )}

        {draft.repeat === "weekly" && (
          <fieldset
            className="field wide"
            id={id("weekdays")}
            tabIndex={-1}
            {...errorProps(id("weekdays"), errors.weekdays)}
          >
            <legend>Repeat on</legend>
            <div className="chips">
              {WEEKDAYS.map((day) => (
                <label key={day.value} className="chip">
                  <input
                    type="checkbox"
                    checked={draft.weekdays.includes(day.value)}
                    onChange={(e) =>
                      onChange({
                        weekdays: toggle(draft.weekdays, day.value, e.target.checked),
                      })
                    }
                    aria-label={day.long}
                  />
                  <span aria-hidden="true">{day.short}</span>
                </label>
              ))}
            </div>
            <FieldError id={`${id("weekdays")}-error`} message={errors.weekdays} />
          </fieldset>
        )}

        {draft.repeat === "monthly" && (
          <div className="field wide">
            <label htmlFor={id("monthDay")}>Day of the month</label>
            <input
              id={id("monthDay")}
              className="narrow"
              inputMode="numeric"
              value={draft.monthDay}
              onChange={(e) => onChange({ monthDay: e.target.value })}
              onBlur={() => onBlurField("monthDay")}
              {...errorProps(id("monthDay"), errors.monthDay, `${id("monthDay")}-hint`)}
            />
            <p id={`${id("monthDay")}-hint`} className="hint">
              Months without that day use their last day.
            </p>
            <FieldError id={`${id("monthDay")}-error`} message={errors.monthDay} />
          </div>
        )}

        {draft.repeat === "yearly" && (
          <>
            <div className="field">
              <label htmlFor={`${idPrefix}-yearMonth`}>Month</label>
              <select
                id={`${idPrefix}-yearMonth`}
                value={draft.yearMonth}
                onChange={(e) => onChange({ yearMonth: e.target.value })}
              >
                {MONTHS.map((m, i) => (
                  <option key={m} value={String(i + 1)}>
                    {m}
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label htmlFor={id("yearDay")}>Day</label>
              <input
                id={id("yearDay")}
                className="narrow"
                inputMode="numeric"
                value={draft.yearDay}
                onChange={(e) => onChange({ yearDay: e.target.value })}
                onBlur={() => onBlurField("yearDay")}
                {...errorProps(id("yearDay"), errors.yearDay)}
              />
              <FieldError id={`${id("yearDay")}-error`} message={errors.yearDay} />
            </div>
          </>
        )}

        <div className="field wide">
          <label htmlFor={`${idPrefix}-notes`}>
            Note or email link <span className="optional">(optional)</span>
          </label>
          <textarea
            id={`${idPrefix}-notes`}
            rows={3}
            placeholder="Add a note or paste a link to an email"
            value={draft.notes}
            onChange={(e) => onChange({ notes: e.target.value })}
          />
        </div>

        <Preview preview={preview} />
      </div>

      {formError && (
        <p className="form-error" role="alert">
          {formError}
        </p>
      )}

      <div className="modal-actions">
        {deleteControls}
        <span className="spacer" />
        <button type="button" className="secondary" onClick={onCancel}>
          Cancel
        </button>
        <button type="submit" className="primary" disabled={saving}>
          <Icon name="check" />
          {isNew ? `Save ${noun}` : "Save changes"}
        </button>
      </div>
    </form>
  );
}

function toggle(days: Weekday[], day: Weekday, on: boolean): Weekday[] {
  return on ? [...days.filter((d) => d !== day), day] : days.filter((d) => d !== day);
}

function Preview({ preview }: { preview: PreviewState }) {
  const headingId = useId();
  return (
    <section className="preview wide" aria-labelledby={headingId}>
      <h3 id={headingId}>Next dates</h3>
      {preview.status === "incomplete" && (
        <p className="hint">Fix the date and repeat settings above to see the next dates.</p>
      )}
      {preview.status === "loading" && <p className="hint">Working out the next dates…</p>}
      {preview.status === "error" && <p className="hint">{preview.message}</p>}
      {preview.status === "ready" &&
        (preview.dates.length === 0 ? (
          <p className="hint">This date has already passed, so nothing is scheduled.</p>
        ) : (
          <ol aria-labelledby={headingId} className="preview-list">
            {preview.dates.map((d) => (
              <li key={d}>{d}</li>
            ))}
          </ol>
        ))}
    </section>
  );
}
