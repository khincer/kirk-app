import { useEffect, useId, useRef, useState } from "react";
import { useEnv } from "../../app/env";
import { ApiError, type SignOutMode, type SignOutPreview } from "../../shared/api/types";
import { Icon } from "../../shared/ui/Icon";
import { changes } from "./syncText";

interface Props {
  onClose: () => void;
  onSignedOut: () => void;
}

function failureText(err: unknown, pending: number): string {
  if (err instanceof ApiError && err.code === "sync_incomplete") {
    return `${changes(pending)} could not sync. Check your connection and try again, or discard them.`;
  }
  if (err instanceof ApiError && err.code === "offline") {
    return "You're offline, so nothing could sync. Try again when you're connected, or discard the changes.";
  }
  return `Sign-out did not finish: ${(err as Error).message}`;
}

/** Native modal: warns about unsynced changes before erasing this device. */
export function SignOutDialog({ onClose, onSignedOut }: Props) {
  const { api } = useEnv();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const titleId = useId();
  const textId = useId();
  const [preview, setPreview] = useState<SignOutPreview | null>(null);
  const [busy, setBusy] = useState<SignOutMode | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
    // React's autoFocus runs before showModal, so the safe action is focused here.
    cancelRef.current?.focus();
    let active = true;
    api
      .signOutPreview()
      .then((p) => active && setPreview(p))
      .catch((err: Error) => active && setError(err.message));
    return () => {
      active = false;
    };
  }, [api]);

  const close = () => dialogRef.current?.close();

  async function signOut(mode: SignOutMode) {
    setBusy(mode);
    setError(null);
    try {
      await api.signOut(mode);
      onSignedOut();
    } catch (err) {
      const latest = await api.signOutPreview().catch(() => preview);
      if (latest) setPreview(latest);
      setError(failureText(err, latest?.pendingCount ?? 0));
      setBusy(null);
    }
  }

  const pending = preview?.pendingCount ?? 0;
  const conflicts = preview?.conflictCount ?? 0;

  return (
    <dialog
      ref={dialogRef}
      className="modal confirm-modal"
      aria-labelledby={titleId}
      aria-describedby={textId}
      onClose={onClose}
      onCancel={(e) => {
        if (busy) e.preventDefault();
      }}
    >
      <div className="modal-head">
        <h2 id={titleId}>{pending > 0 ? "Sign out with unsynced changes?" : "Sign out of daymark?"}</h2>
        <button type="button" className="close" aria-label="Close" onClick={close} disabled={!!busy}>
          <Icon name="close" />
        </button>
      </div>

      {!preview && !error ? (
        <p className="state" role="status" id={textId}>
          Checking for unsynced changes…
        </p>
      ) : (
        <div id={textId} className="confirm-text">
          {pending > 0 ? (
            <>
              <p>
                <strong>{changes(pending)}</strong> on this device {pending === 1 ? "hasn't" : "haven't"}{" "}
                reached your account yet. Signing out erases everything stored on this device.
              </p>
              {conflicts > 0 && (
                <p>
                  {changes(conflicts)} {conflicts === 1 ? "is" : "are"} waiting in Sync review and can't
                  sync until you choose a version.
                </p>
              )}
            </>
          ) : (
            <p>
              Your reminders stay in your account. This device's copy is erased, and you'll need to sign
              in again to see them here.
            </p>
          )}
        </div>
      )}

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}

      <div className="modal-actions">
        {pending > 0 && (
          <button type="button" className="danger" disabled={!!busy} onClick={() => signOut("discard")}>
            {busy === "discard" ? "Signing out…" : "Discard and sign out"}
          </button>
        )}
        <span className="spacer" />
        <button ref={cancelRef} type="button" className="secondary" disabled={!!busy} onClick={close}>
          Cancel
        </button>
        {pending > 0 ? (
          <button
            type="button"
            className="primary"
            disabled={!!busy}
            onClick={() => signOut("sync_first")}
          >
            {busy === "sync_first" ? "Syncing…" : "Sync now, then sign out"}
          </button>
        ) : (
          <button
            type="button"
            className="primary"
            disabled={!!busy || !preview}
            onClick={() => signOut("sync_first")}
          >
            {busy ? "Signing out…" : "Sign out"}
          </button>
        )}
      </div>
    </dialog>
  );
}
