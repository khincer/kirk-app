# Sync protocol

Devices sync with Supabase one **field** at a time. Each field has a hybrid
logical clock revision (`rev`), so edits to different fields of a record never
collide, and edits to the same field are detected instead of overwritten.

## Server: `public.field_values`

One row per `(user_id, record_type, record_id, field)`:

| column       | meaning                                                        |
|--------------|----------------------------------------------------------------|
| `value`      | JSON encoding of the field (same encoding as the local outbox) |
| `rev`        | HLC revision, encoded so text order equals clock order         |
| `server_seq` | value of one global sequence, renewed on every accepted write  |

- Row Level Security: a user reads only rows where `user_id = auth.uid()`.
  There is no delete: deletions are a `deleted` field (tombstone).
- `anon` has no access. `authenticated` gets `select` on the table and
  `execute` on `push_changes`, nothing else. Clients cannot insert or update
  rows directly, so the compare-and-set rules below cannot be bypassed.
- Writes: `public.push_changes` (SECURITY INVOKER, the exposed RPC) delegates
  to `private.push_changes_impl` (SECURITY DEFINER, in the unexposed `private`
  schema). The definer function scopes every statement to `auth.uid()`;
  `server_seq` and `updated_at` are set by the server.

Record types (`record_type`, checked by the server):

| type         | fields                                                                     |
|--------------|----------------------------------------------------------------------------|
| `item`       | `kind`, `title`, `notes`, `category_id`, `starts_at`, `time_zone`, `time_mode`, `recurrence`, `completed`, `deleted` |
| `category`   | `name`, `default_time_mode`, `deleted`                                     |
| `occurrence` | `item_id`, `occurrence_date`, `completed`, `deleted`                       |

An `occurrence` record is the done state of **one occurrence** of a repeating
item. Its id is a UUID v5 of the item id and the occurrence date
(`OccurrenceState::id_for`), so two devices that complete the same occurrence
write the same rows and converge without a conflict; different occurrences
are different records and never conflict. Undoing is a normal edit of
`completed`, so the same occurrence toggled differently on two devices is a
same-field conflict like any other. The occurrence date is the wall-clock
date where the occurrence resolves (the item's zone when fixed, the device's
zone when floating), not the UTC instant: a floating occurrence moves in UTC
when seen from another zone, but keeps its date. Deleting an item tombstones
its occurrence records in the same transaction. On a repeating item the item's
own `completed` means the whole series has ended.

Migrations: `supabase/migrations/*_sync_schema.sql`,
`supabase/migrations/*_close_direct_write_bypass.sql`,
`supabase/migrations/*_occurrence_record_type.sql`.
SQL tests: `supabase/tests/*.test.sql` (`supabase test db`).

## Push: compare-and-set per field

`POST /rest/v1/rpc/push_changes` with
`{"changes": [{record_type, record_id, field, value, rev, base_rev}]}`.
`base_rev` is the server revision the device last saw for that field
(`null` if it never saw one). For each change, under a row lock:

| server row                    | result                                    |
|-------------------------------|-------------------------------------------|
| none, `base_rev` is null      | insert, new `server_seq` → **accepted**   |
| `rev = change.rev`            | nothing (retry) → **accepted**            |
| `rev = base_rev`              | update, new `server_seq` → **accepted**   |
| anything else                 | untouched → **rejected** (stale base)     |

The response is `{"accepted": [keys], "rejected": [keys]}`, where a key is
`{record_type, record_id, field, rev}`. Because a retry of an already-stored
revision is accepted without writing, a push whose response was lost can be
repeated safely.

The client pushes only the **latest** pending change per field (older ones are
superseded). On acceptance, that entry and all older entries of the field are
removed from the outbox and its `rev` becomes the field's base revision.

## Pull: cursor on `server_seq`

`GET /rest/v1/field_values?server_seq=gt.{cursor}&order=server_seq.asc&limit=N`

The client reads pages until one is shorter than `N`. Each page is applied in
one SQLite transaction that also advances the stored cursor, so a crash never
skips or half-applies a page. Records that arrive split across pages are held
in `remote_staging` until every field is present.

## Applying remote values (`Store::apply_remote`)

For each remote field with revision `R`:

1. `R` is the field's base revision → already known, skipped.
2. A pending local change has revision `R` → the server already holds it (lost
   acknowledgement); it and older entries for the field are acknowledged.
3. The field has pending local changes, or an open conflict:
   - same value → converged: pending changes dropped, `R` becomes the base;
   - different value → a **conflict** is opened (or its remote side
     refreshed). The local value, its pending changes and the base revision
     are left untouched.
4. Remote delete while other fields have pending local edits → a
   **delete-vs-edit conflict**; the record stays alive locally.
5. Otherwise → the remote value is applied and `R` becomes the base.

After that, a pending local delete of a record whose other fields changed
remotely opens a delete-vs-edit conflict that holds the delete.

Every remote revision also advances the local clock (`HlcClock::receive`), so
later local edits sort after anything already seen.

## Conflicts and the rejected-entry rule

A field with an open conflict is **held**: its pending changes stay in the
outbox (they still count as pending, e.g. for the sign-out warning) but are
not pushed.

`SyncEngine::sync_once` runs: pull all pages → push batches → acknowledge
accepted keys → if anything was rejected, pull again. **The engine never
deletes a rejected entry.** After the second pull, each rejected entry is in
exactly one of these states:

- acknowledged and removed (the server already held the same value, rule 2 or
  the converged case of rule 3);
- held by a conflict (different value, rule 3) until the user resolves it;
- still pending and not held (the server moved again between pull and push);
  it is retried next round.

`Store::resolve_conflict(id, Local | Remote)` writes the chosen value (the
current local value, or the server value stored with the conflict) as a new
local edit whose base is the server revision stored with the conflict. It
drops the field's previous pending changes and closes the conflict, so the
next push is accepted.

## Auth

`AuthClient` talks to Supabase Auth (GoTrue) with email/password:
`sign_up` (needs email confirmation disabled, as in the local stack),
`sign_in` (`/auth/v1/token?grant_type=password`), `refresh`, `sign_out`.
It sits behind the `AuthApi` port. HTTP calls are blocking, so Tauri
commands run them with `spawn_blocking`.

Errors are classified (`SyncError`): `Network` (unreachable, treated as
offline), `Auth` (credentials or token rejected; carries Supabase's
`error_code`), `Server` (5xx, 429), `Http` (other 4xx), `Protocol`.

### Session (`SessionManager`)

- **Sign-in / sign-up** store the session through the `SecretStore` port.
- **Start**: the stored session is loaded without a network call, so the app
  opens signed in even offline. The first sync round refreshes the token if
  it expired. A refresh that fails for lack of network keeps the identity
  ("offline"); a refresh the server rejects ends the session: the stored
  session is removed, local data is kept, and the UI asks to sign in again.
- **Refresh**: 60 s before expiry, and once after an HTTP 401 from the Data
  API (then the call is retried once). Refreshes are serialized because
  refresh tokens rotate.
- **Sign-out** revokes the session on the server when its access token is
  still valid (best effort; offline is ignored) and removes it locally.

### Session storage (`SecretStore`)

Stored: user id, email, refresh token, and the access token with its expiry
(so a restart within the hour needs no refresh; it is dropped if the
platform refuses its size and re-obtained by refreshing).

| platform | store |
|----------|-------|
| Windows | Windows Credential Manager via `keyring` (`windows-native`), one generic credential `com.kirk.organizer` / `supabase-session`, protected by DPAPI |
| Android | the `supabase-session` entry of the local secure-store plugin: JSON sealed with a non-exportable AES-GCM key in the Android Keystore (`docs/android.md`); no size cap, so the access token is always kept |
| other desktop (CI only) | memory only: every launch needs a sign-in |

## Live sync (`LiveSync`)

One worker thread runs rounds when the `Schedule` says so:

| trigger | when |
|---------|------|
| sign-in, app start (signed in) | immediately |
| local change (any mutation command) | 2 s after the last change, at most 10 s after the first |
| periodic | every 2 minutes |
| "Sync now" | immediately, on the caller's thread, ignoring backoff |

After a failed round the next one waits 5 s, doubling up to 5 minutes;
success resets it. A network failure sets the state to `offline`, not
`error`.

Locking: a round locks the store only around each store read or write
(`SyncEngine::sync_with`), never across HTTP, so UI commands keep working
during a slow round. Rounds, sign-in store claims and sign-out wipes share
one `round` lock, so a wipe never races a round.

Status is emitted as the Tauri event `sync-status` and returned by
`get_sync_status`:
`{state: idle|syncing|offline|error|signed_out|not_configured, lastSyncedAt,
pendingCount, conflictCount, message?}`. `pendingCount` counts records with
unsynced changes (including changes held by a conflict).

Default categories are created after an account's **first successful sync**
(only if the server had none), not at app start, so a second device does
not create its own copies.

### Sign-out and per-user isolation

- `sign_out("sync_first")` runs a round and refuses (`sync_incomplete`) if
  any change is still pending; nothing is wiped. `sign_out("discard")` wipes
  right away.
- Wiping (`Store::wipe_all`) deletes items, categories, occurrence states, outbox, base
  revisions, conflicts, staging, all sync state (cursor, owner, clock) and
  the local reminder log (see `notifications.md`), then `VACUUM`s the file.
  The app's store (opened with `Store::open_protected`) then deletes the
  database file and its key and continues in place with a new key and an
  empty file, behind the same `Arc<Mutex<Store>>` the sync worker, reminder
  scheduler and GitHub service share (see `storage.md`). The stored session
  is removed too.
- The store records its owner (`owner_user_id`). If a different user signs in
  on a device that still holds another user's data, it is wiped first.

### Commands

`get_session`, `sign_up`, `sign_in`, `sign_out_preview` (pending count),
`sign_out(mode)`, `sync_now`, `get_sync_status`.

## Configuration

The Supabase URL and the publishable key come from `KIRK_SUPABASE_URL` and
`KIRK_SUPABASE_PUBLISHABLE_KEY` (the legacy `KIRK_SUPABASE_ANON_KEY` is still
accepted). Order: process environment, then (debug builds only) the
repository's `.env`, then the values compiled in (`option_env!`). From `.env`
only these three variables are read; anything else, such as a secret key, is
ignored. Without a URL and a key the app shows "Sync is not configured". See
`.env.example`.

### Running against the local stack

```powershell
# from the repo root, with `supabase start` running
$vars = @{}
supabase status -o env | ForEach-Object {
  if ($_ -match '^([A-Z_]+)="?([^"]*)"?$') { $vars[$matches[1]] = $matches[2] }
}
$env:KIRK_SUPABASE_URL = $vars['API_URL']
$env:KIRK_SUPABASE_ANON_KEY = $vars['ANON_KEY']
pnpm tauri dev
```

The local stack has email confirmation off, so "Create an account" signs in
right away. Its auth rate limit is 30 sign-ins/sign-ups per 5 minutes.

## Running the tests

```powershell
# SQL-level tests (RLS isolation, CAS rules, idempotent retry)
supabase test db

# Rust unit tests (in-memory server) + integration tests (local stack)
$vars = @{}
supabase status -o env | ForEach-Object {
  if ($_ -match '^([A-Z_]+)="?([^"]*)"?$') { $vars[$matches[1]] = $matches[2] }
}
$env:KIRK_SUPABASE_URL = $vars['API_URL']
$env:KIRK_SUPABASE_ANON_KEY = $vars['ANON_KEY']
$env:KIRK_REQUIRE_SUPABASE = '1'   # fail instead of skipping
cd src-tauri; cargo test
```

Integration tests: `tests/supabase_sync.rs` (transport, RLS, conflicts) and
`tests/live_sync.rs` (live worker push and pull across two devices, session
restore from the secret store, sign-out sync then wipe and revoke). Each run
creates throwaway users.

Without `KIRK_SUPABASE_URL` and `KIRK_SUPABASE_ANON_KEY`, the integration
tests return early with a "skipping" message. Keys are only read from the
environment; none are stored in the repository.
