# GitHub (read-only)

daymark shows the repositories you can read and the open pull requests
that ask for your review. Access is read-only and goes through a GitHub App
with the device flow: no client secret ships in the binary, and nothing is
ever written to GitHub.

## How it works

| piece | file | role |
|-------|------|------|
| config | `src-tauri/src/github/config.rs` | `KIRK_GITHUB_CLIENT_ID` from env, debug `.env`, or build |
| `GitHubApi` port | `src-tauri/src/github/api.rs` | device code, poll, refresh, login, repos, review queue |
| HTTP adapter | `src-tauri/src/github/http.rs` | blocking `reqwest` + pure response parsing |
| state machine | `src-tauri/src/github/service.rs` | connect, poll, refresh, cache, disconnect |
| token storage | `src-tauri/src/github/tokens.rs` | own secure-storage entry |
| cache | `github_cache` table in `core/store.rs` | last results, local only, never synced |
| commands | `src-tauri/src/commands/github.rs` | Tauri commands |
| UI | `src/features/github/` | GitHub page; `features/settings/ConnectionsSection.tsx` |

### Connecting (device flow)

1. `github_connect_start` calls `POST https://github.com/login/device/code`
   and returns `{userCode, verificationUri, expiresAt}`. The status becomes
   `connecting`.
2. The page shows the code large and copyable. The user clicks
   "Open github.com/login/device" (opened with `tauri-plugin-opener`, only on
   that click), signs in and types the code.
3. A background thread polls `POST https://github.com/login/oauth/access_token`
   every `interval` seconds (5 by default):
   - `authorization_pending`: keep waiting.
   - `slow_down`: the interval grows by 5 s (or to the `interval` GitHub sends).
   - `expired_token` / `token_expired`, or the code's `expires_in` passing: error, connect again.
   - `access_denied`: back to disconnected.
   - `device_flow_disabled`: error explaining that Device Flow must be enabled on the App.
   - other codes (`incorrect_client_credentials`, `incorrect_device_code`, ...): error.
   - network errors: keep polling until the code expires.
4. On success the token is stored and the first refresh runs.

`github_connect_cancel` stops waiting. Every connect, cancel and disconnect
bumps an internal epoch, so a late poll result or a refresh in flight is
dropped instead of storing a token or a cache after the user moved on.

### Status

`get_github_status` and the `github-status` event:
`{state: not_configured|disconnected|connecting|connected|error, login?, userCode?, verificationUri?, expiresAt?, lastUpdatedAt?, stale, message?}`.

### Data and refresh

`get_github_data` returns the cache `{repos, reviewQueue, fetchedAt, stale}`
without network access. `github_refresh` fetches:

- `GET /user` for the login shown on the page,
- `GET /user/repos?sort=updated&per_page=30`,
- `GET /search/issues?q=is:pull-request is:open review-requested:@me archived:false&sort=updated&per_page=30`.

Requests send `Accept: application/vnd.github+json`,
`X-GitHub-Api-Version: 2022-11-28` and the generic `User-Agent: daymark-desktop`.

Refreshes run on connect, at start-up when a token is stored, and every 10
minutes. Token use is serialized because a refresh rotates both tokens.

- The access token (`ghu_`, 8 hours) is refreshed shortly before it expires,
  and on a 401 it is refreshed once and the call retried once.
  Refreshing sends `client_id`, `grant_type=refresh_token` and the refresh
  token (`ghr_`); no client secret is needed for device-flow tokens.
- `bad_refresh_token` (or a second 401) means the sign-in is gone: the token
  and the cache are deleted and the page asks to connect again.
- Offline, rate limited (429, or 403 with `x-ratelimit-remaining: 0` or
  `retry-after`) or a 5xx: the cache is kept, `stale` is set and the page
  shows "Out of date" with the reason. The next successful refresh clears it.
  Search allows 30 requests per minute, far above one refresh every 10 minutes.

### Why `/user/repos` and not `/user/installations`

With a GitHub App user token, `GET /user/repos` already returns only the
repositories the user can access **and** the App is installed on, across all
installations, in one request that GitHub sorts by `updated`. The documented
alternative, `GET /user/installations` followed by
`GET /user/installations/{id}/repositories` per installation, needs N+1
requests and has no global "recently updated" order, so the app would have
to merge and sort pages itself. The single call is simpler and cheaper on
the rate limit.

Search requires an explicit `is:issue` or `is:pull-request` qualifier with
GitHub App user tokens (otherwise HTTP 422), so the query names
`is:pull-request`.

## Storage and sign-out

- The token is kept in its own secure-storage entry: Windows Credential
  Manager `com.kirk.organizer` / `github-token`, separate from the Supabase
  session. On Android it is the `github-token` entry of the secure-store
  plugin, sealed with an Android Keystore key (`docs/android.md`). Other
  desktop platforms (CI only) keep it in memory. It is never written to
  SQLite or Supabase, and `Debug`
  output never shows tokens or the device code.
- The cache is the `github_cache` table (migration 4), local only.
- `github_disconnect` deletes the token and the cache.
- Sign-out (PLAN.md "Sign-Out") wipes the store, which includes the cache,
  and then also disconnects GitHub, deleting the token. Signing in as a
  different account (which wipes the store) disconnects GitHub too.

## Setting up the GitHub App

1. GitHub > Settings > Developer settings > GitHub Apps > New GitHub App.
2. Homepage URL: anything (e.g. the repository). Callback URL: none.
   Webhook: off.
3. Repository permissions: **Metadata: read-only**, **Pull requests:
   read-only**. Nothing else.
4. Check **Enable Device Flow**. Without it every poll answers
   `device_flow_disabled`.
5. Leave "Expire user authorization tokens" on (the default): the app
   refreshes them.
6. Create the App, copy its **Client ID** (`Iv23...`) into
   `KIRK_GITHUB_CLIENT_ID` (see `.env.example`). Do not create a client secret
   for daymark; it is not used.
7. Install the App on your account and on any organization, choosing the
   repositories daymark should see.

The client id is resolved from the process environment, then (debug builds
only) the repository's `.env`, then the value compiled in with
`option_env!`. Without it, the page says "GitHub is not configured in this
build".

## Limitations

- Only repositories where the GitHub App is installed (and that you can
  access) appear, in the repository list and in the review queue. Install the
  App on an organization to see its repositories.
- The repository list shows the 30 most recently updated; the review queue
  the 30 most recently updated pull requests. There is no paging yet.
- On Linux/macOS (not shipped) the token is not persisted.
- Browser development (`pnpm dev`) uses a simulated GitHub with sample data;
  the code there counts as entered after a few seconds.
