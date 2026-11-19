import { Icon } from "../../shared/ui/Icon";
import { PageHeading } from "../../shared/ui/PageHeading";
import { StateMessage } from "../../shared/ui/StateMessage";

/** GitHub is not built yet: show where it will live, without pretend data. */
export function GitHubPage() {
  return (
    <>
      <PageHeading
        eyebrow="Developer life"
        title="GitHub"
        lead="Your repositories and review queue, gathered in one place."
      />

      <div className="status-bar">
        <span className="status-text">
          <Icon name="github" />
          <span>
            <strong>Not connected</strong>
            <span id="github-coming">
              GitHub sign-in is coming in a later update. It will only read your repositories and
              the pull requests waiting for your review.
            </span>
          </span>
        </span>
        {/* TODO: start the GitHub device-flow sign-in once it exists. */}
        <button type="button" className="secondary" disabled aria-describedby="github-coming">
          Connect GitHub
        </button>
      </div>

      <div className="grid split">
        <section className="card" aria-labelledby="repos-heading">
          <div className="card-head">
            <div>
              <h2 id="repos-heading">Your repositories</h2>
              <p>Recently updated</p>
            </div>
          </div>
          <StateMessage kind="empty">Your repositories will show up here once GitHub is connected.</StateMessage>
        </section>
        <section className="card" aria-labelledby="queue-heading">
          <div className="card-head">
            <div>
              <h2 id="queue-heading">Review queue</h2>
              <p>Pull requests waiting for your eyes</p>
            </div>
          </div>
          <StateMessage kind="empty">
            Pull requests that ask for your review will show up here.
          </StateMessage>
        </section>
      </div>
    </>
  );
}
