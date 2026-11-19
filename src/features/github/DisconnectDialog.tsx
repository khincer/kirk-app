import { useEffect, useId, useRef, useState } from "react";
import { Icon } from "../../shared/ui/Icon";

interface Props {
  /** Resolves `true` once disconnected. */
  onConfirm: () => Promise<boolean>;
  onClose: () => void;
}

/** Native modal confirming that the GitHub sign-in and saved results are deleted. */
export function DisconnectDialog({ onConfirm, onClose }: Props) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const keepRef = useRef<HTMLButtonElement>(null);
  const titleId = useId();
  const textId = useId();
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
    // React's autoFocus runs before showModal, so the safe action is focused here.
    keepRef.current?.focus();
  }, []);

  const close = () => dialogRef.current?.close();

  async function confirm() {
    setBusy(true);
    const done = await onConfirm();
    setBusy(false);
    if (done) close();
  }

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
        <h2 id={titleId}>Disconnect GitHub?</h2>
        <button type="button" className="close" aria-label="Close" onClick={close} disabled={busy}>
          <Icon name="close" />
        </button>
      </div>
      <div id={textId} className="confirm-text">
        <p>
          daymark deletes its GitHub sign-in and the saved repositories and reviews from this device.
          Nothing changes on GitHub. You can connect again at any time.
        </p>
      </div>
      <div className="modal-actions">
        <span className="spacer" />
        <button ref={keepRef} type="button" className="secondary" onClick={close} disabled={busy}>
          Keep connected
        </button>
        <button type="button" className="danger" onClick={confirm} disabled={busy}>
          {busy ? "Disconnecting…" : "Disconnect GitHub"}
        </button>
      </div>
    </dialog>
  );
}
