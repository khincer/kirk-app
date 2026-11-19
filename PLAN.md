# Offline-First Personal Organizer

## Summary
Build a private personal hub for Android and Windows, using Rust for app logic and a React + TypeScript UI inside Tauri v2. V1 covers reminders, events, and read-only GitHub tracking. Email inbox sync and specialized workflows stay out of v1.

## Data Model
- Entities: events, reminders, categories, sync state. Payments, birthdays, medical appointments, job applications, and email-linked reminders are modeled through shared categories and notes.
- Every record has a client-generated UUID, `user_id`, `created_at`, `updated_at`, and a `deleted_at` tombstone (no hard deletes until the tombstone has synced everywhere).
- Every syncable field carries its own revision (hybrid logical clock), so concurrent edits can be compared per field.
- Recurrence: daily, weekly on selected days, monthly on a day of month, yearly, each with an optional end date. Store as an RRULE subset so it can grow later. Each occurrence can be marked done on its own (synced as an `occurrence` record, see `docs/sync.md`); no other per-occurrence exceptions (moving or skipping one) in v1.
- Time: store instants in UTC plus an IANA time zone. Each item is either:
  - **Floating**: fires at the same wall-clock time wherever the user is (routines, medication).
  - **Fixed**: pinned to its original time zone (appointments, calls).
  - Each category defines a default; the user can override per item.

## Local Storage and Encryption
- Encrypted SQLite (SQLCipher via `rusqlite` with bundled SQLCipher).
- Database key is generated on first run and protected by the OS:
  - Android: Android Keystore through a small local Tauri plugin (`src-tauri/plugins/secure-store`): values sealed with a non-exportable AES-GCM Keystore key, ciphertext in app-private storage. The unprotected key file of the interim build is migrated and deleted on first start. Android backup is disabled (Keystore keys do not travel).
  - Windows: DPAPI (key file next to the database).
- A plaintext database from an older version is encrypted on first start without losing data; an inconsistent key/database state stops the start instead of creating an empty database.
- Build requirement: SQLCipher builds a vendored OpenSSL, which needs a native Perl (Strawberry Perl on Windows, not the Git Bash/MSYS Perl) plus `make` on Linux (MSVC's `nmake` on Windows); NASM is optional on Windows (faster assembly code). See `docs/storage.md`. Android links a static OpenSSL prebuilt in Docker (`docs/android.md`).
- The GitHub credential and the Supabase session are stored separately in the same OS-protected storage (Credential Manager on Windows, the Keystore vault on Android), never in the database or in Supabase.

## Sync (Supabase)
- Supabase Auth with email/password. Initial sign-in requires network access.
- Server data is readable by Supabase (no end-to-end encryption). Every table enforces Row Level Security on `user_id`; this is accepted for v1 and documented as a privacy tradeoff.
- Push: local changes go to a durable outbox table. Each outbox entry is idempotent (keyed by record ID + field revision) so retries after a dropped connection never double-apply.
- Pull: fetch changes since the last server cursor; apply per field.
- Conflict handling:
  - Concurrent edits to **different fields** merge automatically.
  - Concurrent edits to the **same field** keep both values and surface the record in a conflict list for manual resolution. Nothing is silently overwritten.
  - A delete concurrent with an edit is treated as a conflict, not a silent resurrection or loss.

## Notifications
- Reminders are scheduled locally and fire without network access.
- Android:
  - Uses Tauri's notification plugin scheduling: the next 14 days of occurrences (at most 50) are registered as OS alarms with stable ids (item id + occurrence date), so re-registering replaces instead of duplicating; alarms no longer wanted (done, completed, deleted, edited) are cancelled.
  - Exact alarms via the manifest (`SCHEDULE_EXACT_ALARM` on Android 12-12L, `USE_EXACT_ALARM` on 13+); `POST_NOTIFICATIONS` requested at runtime on 13+.
  - Re-register at start, after sync, after any edit, after a time-zone change, and hourly while open. Reboot: the plugin's `BOOT_COMPLETED` receiver re-arms stored alarms.
  - Known limitations: Doze may delay delivery; reminders beyond the 14-day window need the app to be opened; a zone change while the app is closed moves floating alarms only on next launch (`docs/android.md`).
- Windows:
  - The app runs as a system-tray process. Launching at login (autostart) is a user setting, off by default.
  - Tauri desktop notifications are immediate-only, so the tray process owns a scheduler that fires due reminders.
  - On startup, show any reminders that came due while the process was not running.
  - The UI shows a clear "reminders paused" state if the scheduler is not running.
- Re-register scheduled reminders whenever recurrence, time zone, or sync changes affect them.

## GitHub (Read-Only)
- Authenticate via a GitHub App using the device flow: no client secret in the binary.
- App permissions: read-only metadata and pull requests only.
- Show the user's repositories and PRs awaiting their review (search `review-requested:@me`).
- Cache the last results locally. When offline or when a refresh fails, show cached data with a "last updated" timestamp and a stale indicator.

## Sign-Out
- If the outbox has pending changes, show the count and offer: sync now, or discard them explicitly.
- After sign-out, wipe the local database, the database key, cached GitHub data, and the GitHub credential. The database file and key are deleted and replaced with a new file and a new key (`docs/storage.md`).

## UI
- Visual inspiration only: Soft UI dashboard style (card-based overview, clear navigation, responsive layouts). Do not import its component stack.
- Screens: overview dashboard, reminders/events list, item editor (recurrence, floating/fixed time), categories, conflict list, GitHub panel, settings (sync status, notification status, sign-out).

## Tests and Acceptance
- Create, edit, complete, delete, and categorize reminders/events while offline; data persists after restart.
- Queued changes sync after reconnecting; a retried push does not duplicate changes.
- Two devices offline:
  - Edit different fields of the same reminder → merged automatically.
  - Edit the same field → both values visible in the conflict list until resolved.
  - Edit on one, delete on the other → surfaced as a conflict.
- Recurrence: daily/weekly/monthly/yearly generate correct next occurrences, honor end dates, and handle month-end days (e.g. the 31st).
- Time zones: a floating reminder fires at the same local time after a zone change; a fixed one keeps its original instant.
- Android: reminders fire offline, and still fire after a device reboot (manual check, `docs/android.md`). The settings screen shows no tray or "start at login" controls.
- Windows: reminders fire while the tray process runs; missed reminders appear on next start; "reminders paused" shows when it is not running.
- GitHub: device-flow sign-in works; repositories and pending reviews load and refresh; offline shows cached data marked stale.
- Sign-in, sign-out, and per-user isolation (RLS) across devices; sign-out with pending changes warns, then wipes local data and keys.

## Assumptions
- V1 is for one private user. Previously synced data remains usable offline.
- "Email" means a reminder with a link or note, not inbox access.
- GitHub access is strictly read-only.
- Supabase can read synced data; RLS is the isolation boundary.
- Windows reminders require the tray process to be running.

## Key Learnings
1. Offline-first needs local storage plus a durable, idempotent sync queue; Supabase alone does not provide offline operation.
2. Per-field revisions are what make "merge different fields, flag same-field conflicts" possible; record-level timestamps are not enough.
3. Tauri's scheduled notifications differ by platform, so Windows background delivery is an explicit v1 requirement.
4. On Android only notifications sent through the notification plugin's `batch` command are persisted and re-armed after a reboot; its Rust `show()` is not.
5. Classic GitHub OAuth cannot give read-only access to private repos; a GitHub App can.
