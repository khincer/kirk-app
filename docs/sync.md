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

Migrations: `supabase/migrations/*_sync_schema.sql`,
`supabase/migrations/*_close_direct_write_bypass.sql`.
SQL tests: `supabase/tests/sync_schema.test.sql` (`supabase test db`).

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
`sign_up` (local/testing only: needs email confirmation disabled),
`sign_in` (`/auth/v1/token?grant_type=password`), `refresh`, `sign_out`.
Sessions live in memory only; secure persistence is a later slice. HTTP calls
are blocking, so async callers (Tauri commands) should use `spawn_blocking`.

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

Without `KIRK_SUPABASE_URL` and `KIRK_SUPABASE_ANON_KEY`, the integration
tests return early with a "skipping" message. Keys are only read from the
environment; none are stored in the repository.
