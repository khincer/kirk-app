import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";

/** A single follow-up the toast offers, such as Undo. */
export interface ToastAction {
  label: string;
  run: () => void;
}

type Say = (message: string, action?: ToastAction) => void;

const ToastContext = createContext<Say>(() => {});

const VISIBLE_MS = 2600;
/** Long enough to reach the action. */
const VISIBLE_WITH_ACTION_MS = 6000;

/** Short confirmations after an action, announced politely to screen readers. */
export function ToastProvider({ children }: { children: ReactNode }) {
  const [message, setMessage] = useState("");
  const [action, setAction] = useState<ToastAction | null>(null);
  const [visible, setVisible] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

  const say = useCallback<Say>((text, next) => {
    setMessage(text);
    setAction(next ?? null);
    setVisible(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setVisible(false), next ? VISIBLE_WITH_ACTION_MS : VISIBLE_MS);
  }, []);

  useEffect(() => () => clearTimeout(timer.current), []);

  const act = () => {
    if (!action) return;
    setVisible(false);
    setAction(null);
    action.run();
  };

  return (
    <ToastContext.Provider value={say}>
      {children}
      <div className={`toast${visible ? " is-visible" : ""}${visible && action ? " has-action" : ""}`}>
        {/* The live region stays mounted so updates are announced. */}
        <span role="status" aria-live="polite">
          {visible ? message : ""}
        </span>
        {visible && action && (
          <button type="button" className="toast-action" onClick={act}>
            {action.label}
          </button>
        )}
      </div>
    </ToastContext.Provider>
  );
}

export function useToast() {
  return useContext(ToastContext);
}
