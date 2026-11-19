import { useId, useState, type FormEvent } from "react";
import { useEnv } from "../../app/env";
import { ApiError, type Session } from "../../shared/api/types";
import { Icon } from "../../shared/ui/Icon";

type Mode = "sign-in" | "sign-up";

interface Props {
  session: Session;
  onSignedIn: (session: Session) => void;
  /** Running on in-memory sample data: sign-in is simulated. */
  sampleData: boolean;
}

const MIN_PASSWORD = 8;

interface FormError {
  text: string;
  /** Offer to switch to signing in (the account already exists). */
  offerSignIn?: boolean;
}

function errorText(err: unknown, mode: Mode): FormError {
  if (!(err instanceof ApiError)) return { text: "Something went wrong. Try again." };
  switch (err.code) {
    case "invalid_credentials":
      return { text: "That email and password don't match an account." };
    case "account_exists":
      return { text: "There's already an account with this email.", offerSignIn: true };
    case "email_not_confirmed":
      return mode === "sign-up"
        ? {
            text: "Account created. Check your inbox and confirm your email address, then sign in.",
            offerSignIn: true,
          }
        : { text: "Confirm your email first: open the link we sent to your inbox, then sign in." };
    case "weak_password":
      return { text: `Choose a stronger password. ${err.message}` };
    case "offline":
      return {
        text:
          mode === "sign-in"
            ? "You're offline. Signing in on a new device needs an internet connection."
            : "You're offline. Creating an account needs an internet connection.",
      };
    case "server":
      return { text: "The sign-in service isn't responding. Try again in a minute." };
    case "not_configured":
      return { text: "Sync is not configured in this build, so you can't sign in yet." };
    case "invalid_input":
      return { text: `Check the email address. ${err.message}` };
    default:
      return { text: err.message };
  }
}

export function SignInScreen({ session, onSignedIn, sampleData }: Props) {
  const { api } = useEnv();
  const headingId = useId();
  const errorId = useId();
  const [mode, setMode] = useState<Mode>("sign-in");
  const [showPassword, setShowPassword] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<FormError | null>(null);
  const notConfigured = session.state === "not_configured";
  const signingUp = mode === "sign-up";

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const email = String(data.get("email") ?? "");
    const password = String(data.get("password") ?? "");
    setBusy(true);
    setError(null);
    try {
      const next = signingUp ? await api.signUp(email, password) : await api.signIn(email, password);
      onSignedIn(next);
    } catch (err) {
      setError(errorText(err, mode));
      setBusy(false);
    }
  }

  function switchMode(next: Mode) {
    setMode(next);
    setError(null);
  }

  return (
    <main className="signin">
      <form
        className="signin-card"
        aria-labelledby={headingId}
        aria-describedby={error ? errorId : undefined}
        onSubmit={submit}
      >
        <p className="brand signin-brand">
          <span className="logo">
            <Icon name="spark" />
          </span>
          daymark
        </p>
        <h1 id={headingId}>{signingUp ? "Create your account" : "Your life, in view."}</h1>
        <p className="signin-lead">
          {signingUp
            ? "One account keeps your reminders in step on every device."
            : "A calm place for the things you want to remember."}
        </p>

        {notConfigured && (
          <div className="signin-notice" role="status">
            <strong>Sync is not configured</strong>
            <p>
              This build has no Supabase project. Set <code>KIRK_SUPABASE_URL</code> and{" "}
              <code>KIRK_SUPABASE_PUBLISHABLE_KEY</code> in <code>.env</code>, then rebuild daymark.
            </p>
          </div>
        )}
        {session.expired && !notConfigured && (
          <p className="signin-notice" role="status">
            Your session ended. Sign in again to keep syncing; nothing on this device was lost.
          </p>
        )}

        <fieldset className="signin-fields" disabled={notConfigured || busy}>
          <div className="field">
            <label htmlFor="email">Email address</label>
            <input
              id="email"
              name="email"
              type="email"
              autoComplete="username"
              spellCheck={false}
              enterKeyHint="next"
              required
            />
          </div>
          <div className="field">
            <label htmlFor={signingUp ? "new-password" : "current-password"}>Password</label>
            <input
              // A new id per mode keeps password managers from mixing up the two forms.
              key={mode}
              id={signingUp ? "new-password" : "current-password"}
              name="password"
              type={showPassword ? "text" : "password"}
              autoComplete={signingUp ? "new-password" : "current-password"}
              minLength={signingUp ? MIN_PASSWORD : undefined}
              aria-describedby={signingUp ? "password-hint" : undefined}
              enterKeyHint="done"
              required
            />
            {signingUp && (
              <p className="hint" id="password-hint">
                At least {MIN_PASSWORD} characters.
              </p>
            )}
            <label className="show-password">
              <input
                type="checkbox"
                checked={showPassword}
                onChange={(e) => setShowPassword(e.target.checked)}
              />
              Show password
            </label>
          </div>

          {error && (
            <p className="form-error" id={errorId} role="alert">
              {error.text}{" "}
              {error.offerSignIn && (
                <button type="button" className="inline-link" onClick={() => switchMode("sign-in")}>
                  Sign in instead
                </button>
              )}
            </p>
          )}

          <button className="primary" type="submit">
            {busy
              ? signingUp
                ? "Creating account…"
                : "Signing in…"
              : signingUp
                ? "Create account"
                : "Sign in"}
          </button>
        </fieldset>

        <p className="signin-switch">
          {signingUp ? "Already have an account?" : "New to daymark?"}{" "}
          <button
            type="button"
            className="inline-link"
            disabled={busy}
            onClick={() => switchMode(signingUp ? "sign-in" : "sign-up")}
          >
            {signingUp ? "Sign in" : "Create an account"}
          </button>
        </p>
        {sampleData && (
          <p className="signin-note">
            Sample mode: any email and a password of {MIN_PASSWORD} or more characters work. Nothing
            leaves this browser.
          </p>
        )}
      </form>
    </main>
  );
}
