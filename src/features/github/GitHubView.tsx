import { useEffect, useId, useState, type MouseEvent, type ReactNode } from "react";
import type { GitHubData, GitHubPullRequest, GitHubRepo, GitHubStatus } from "../../shared/api/types";
import { formatTime } from "../../shared/time/zones";
import { Icon } from "../../shared/ui/Icon";
import { StateMessage } from "../../shared/ui/StateMessage";
import { syncedAgo } from "../account/syncText";
import type { GitHubAction } from "./useGitHub";

const DEVICE_PAGE = "https://github.com/login/device";

/** An external link that opens in the default browser instead of the webview. */
function ExternalLink({
  href,
  onOpen,
  className,
  children,
}: {
  href: string;
  onOpen: (url: string) => void;
  className?: string;
  children: ReactNode;
}) {
  const open = (e: MouseEvent<HTMLAnchorElement>) => {
    e.preventDefault();
    onOpen(href);
  };
  return (
    <a href={href} className={className} onClick={open} rel="noreferrer">
      {children}
    </a>
  );
}

export function NotConfiguredPanel() {
  return (
    <div className="status-bar">
      <span className="status-text">
        <Icon name="github" />
        <span>
          <strong>GitHub is not configured in this build</strong>
          <span>
            This copy of daymark was built without a GitHub App, so it cannot connect. Builds with a
            GitHub App client id show your repositories and review queue here.
          </span>
        </span>
      </span>
    </div>
  );
}

export function ConnectPanel({
  message,
  busy,
  onConnect,
}: {
  message?: string;
  busy: boolean;
  onConnect: () => void;
}) {
  const textId = useId();
  return (
    <div className="status-bar">
      <span className="status-text">
        <Icon name="github" />
        <span id={textId}>
          <strong>Not connected</strong>
          {message && <span className="setting-error">{message} </span>}
          <span>
            daymark only reads your repositories and the pull requests waiting for your review. It never
            changes anything on GitHub.
          </span>
        </span>
      </span>
      <button type="button" className="primary" onClick={onConnect} disabled={busy} aria-describedby={textId}>
        {busy ? "Connecting…" : "Connect GitHub"}
      </button>
    </div>
  );
}

export function DeviceCodePanel({
  status,
  zone,
  busy,
  onOpen,
  onCancel,
}: {
  status: GitHubStatus;
  zone: string;
  busy: boolean;
  onOpen: (url: string) => void;
  onCancel: () => void;
}) {
  const headingId = useId();
  const codeLabelId = useId();
  const [copied, setCopied] = useState(false);
  const code = status.userCode ?? "";
  const page = status.verificationUri ?? DEVICE_PAGE;

  useEffect(() => setCopied(false), [code]);

  async function copy() {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  }

  return (
    <section className="card device-card" aria-labelledby={headingId}>
      <h2 id={headingId}>Enter this code on GitHub</h2>
      <p className="device-steps">
        Open github.com/login/device, sign in to GitHub if asked, and type the code below. daymark
        finishes connecting on its own.
      </p>
      <p id={codeLabelId} className="device-code-label">
        Your code
      </p>
      <output className="device-code" aria-labelledby={codeLabelId}>
        {code}
      </output>
      {status.expiresAt && (
        <p className="hint">This code expires at {formatTime(status.expiresAt, zone)}.</p>
      )}
      <div className="actions">
        <button type="button" className="primary" onClick={() => onOpen(page)}>
          Open github.com/login/device
        </button>
        <button type="button" className="secondary" onClick={copy}>
          {copied ? "Copied" : "Copy code"}
        </button>
        <span className="spacer" />
        <button type="button" className="secondary" onClick={onCancel} disabled={busy}>
          Cancel
        </button>
      </div>
      <p className="hint" role="status">
        Waiting for the code to be entered…
      </p>
    </section>
  );
}

export function ConnectedBar({
  status,
  now,
  zone,
  busy,
  onDisconnect,
}: {
  status: GitHubStatus;
  now: Date;
  zone: string;
  busy: boolean;
  onDisconnect: () => void;
}) {
  return (
    <div className="status-bar">
      <span className="status-text">
        <Icon name="github" />
        <span>
          <strong>{status.login ? `Connected as ${status.login}` : "Connected to GitHub"}</strong>
          <span className="github-updated">
            {status.lastUpdatedAt
              ? `Last updated ${syncedAgo(status.lastUpdatedAt, now, zone)}`
              : "Not updated yet"}
            {status.stale && <span className="pill tone-orange">Out of date</span>}
          </span>
          {status.message && <span className="github-message">{status.message}</span>}
        </span>
      </span>
      <button type="button" className="quiet-danger" onClick={onDisconnect} disabled={busy}>
        Disconnect
      </button>
    </div>
  );
}

function RepoItem({
  repo,
  now,
  zone,
  onOpen,
}: {
  repo: GitHubRepo;
  now: Date;
  zone: string;
  onOpen: (url: string) => void;
}) {
  return (
    <li className="repo">
      <div className="repo-head">
        <ExternalLink href={repo.htmlUrl} onOpen={onOpen} className="repo-name">
          {repo.fullName}
        </ExternalLink>
        <span className={`pill ${repo.private ? "tone-blue" : "tone-green"}`}>
          {repo.private ? "Private" : "Public"}
        </span>
      </div>
      {repo.description && <p className="repo-description">{repo.description}</p>}
      <p className="repo-foot">
        {repo.language && <span>{repo.language}</span>}
        <span>Updated {syncedAgo(repo.updatedAt, now, zone)}</span>
      </p>
    </li>
  );
}

function PullRequestItem({
  pr,
  now,
  zone,
  onOpen,
}: {
  pr: GitHubPullRequest;
  now: Date;
  zone: string;
  onOpen: (url: string) => void;
}) {
  return (
    <li className="pr">
      <div>
        <ExternalLink href={pr.htmlUrl} onOpen={onOpen} className="pr-title">
          {pr.title}
        </ExternalLink>
        <p className="pr-meta">
          <span>{`${pr.repo}#${pr.number}`}</span>
          {pr.author && <span>by {pr.author}</span>}
          <span>Updated {syncedAgo(pr.updatedAt, now, zone)}</span>
        </p>
      </div>
      {pr.draft && <span className="pill tone-gray">Draft</span>}
    </li>
  );
}

export function GitHubCards({
  data,
  now,
  zone,
  onOpen,
}: {
  data: GitHubData | null;
  now: Date;
  zone: string;
  onOpen: (url: string) => void;
}) {
  const reposId = useId();
  const queueId = useId();
  const loading = <StateMessage kind="loading">Loading the saved results…</StateMessage>;
  return (
    <div className="grid split">
      <section className="card" aria-labelledby={reposId}>
        <div className="card-head">
          <div>
            <h2 id={reposId}>Your repositories</h2>
            <p>Recently updated</p>
          </div>
        </div>
        {!data ? (
          loading
        ) : data.repos.length === 0 ? (
          <StateMessage kind="empty">
            {data.fetchedAt
              ? "No repositories yet. daymark only sees repositories where its GitHub App is installed."
              : "Repositories show up after the first refresh."}
          </StateMessage>
        ) : (
          <ul className="repo-list">
            {data.repos.map((repo) => (
              <RepoItem key={repo.id} repo={repo} now={now} zone={zone} onOpen={onOpen} />
            ))}
          </ul>
        )}
      </section>
      <section className="card" aria-labelledby={queueId}>
        <div className="card-head">
          <div>
            <h2 id={queueId}>Review queue</h2>
            <p>Pull requests waiting for your review</p>
          </div>
          {data && data.reviewQueue.length > 0 && (
            <span className="pill tone-orange">{data.reviewQueue.length} open</span>
          )}
        </div>
        {!data ? (
          loading
        ) : data.reviewQueue.length === 0 ? (
          <StateMessage kind="empty">Nothing is waiting for your review.</StateMessage>
        ) : (
          <ul className="pr-list">
            {data.reviewQueue.map((pr) => (
              <PullRequestItem key={pr.id} pr={pr} now={now} zone={zone} onOpen={onOpen} />
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

export interface GitHubViewProps {
  status: GitHubStatus | null;
  data: GitHubData | null;
  busy: GitHubAction | null;
  error: string | null;
  now: Date;
  zone: string;
  onConnect: () => void;
  onCancel: () => void;
  onAskDisconnect: () => void;
  onOpen: (url: string) => void;
}

/** Presentational: one panel per connection state. */
export function GitHubView({
  status,
  data,
  busy,
  error,
  now,
  zone,
  onConnect,
  onCancel,
  onAskDisconnect,
  onOpen,
}: GitHubViewProps) {
  const errorBanner = error && <StateMessage kind="error">{error}</StateMessage>;
  if (!status) return <StateMessage kind="loading">Checking GitHub…</StateMessage>;
  switch (status.state) {
    case "not_configured":
      return <NotConfiguredPanel />;
    case "connecting":
      return (
        <>
          {errorBanner}
          <DeviceCodePanel status={status} zone={zone} busy={busy === "cancel"} onOpen={onOpen} onCancel={onCancel} />
        </>
      );
    case "disconnected":
      return (
        <>
          {errorBanner}
          <ConnectPanel message={status.message} busy={busy === "connect"} onConnect={onConnect} />
        </>
      );
    case "error":
    case "connected":
      // A failed sign-in has no account behind it yet: offer to connect again.
      if (status.state === "error" && !status.login && !status.lastUpdatedAt) {
        return (
          <>
            {errorBanner}
            <ConnectPanel message={status.message} busy={busy === "connect"} onConnect={onConnect} />
          </>
        );
      }
      return (
        <>
          {errorBanner}
          <ConnectedBar
            status={status}
            now={now}
            zone={zone}
            busy={busy === "disconnect"}
            onDisconnect={onAskDisconnect}
          />
          <GitHubCards data={data} now={now} zone={zone} onOpen={onOpen} />
        </>
      );
  }
}
