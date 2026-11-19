# Reminder notifications

Reminders and events are notified locally, without network access. On
Windows the app process does the scheduling, so **reminders only fire while
daymark is running** (in the window or in the tray). On Android the app
hands the upcoming occurrences to the OS alarm scheduler, so they fire while
daymark is closed (see [Android](#android)).

## How it works

| piece | file | role |
|-------|------|------|
| scheduling core | `src-tauri/src/notify/plan.rs` | pure: what is due, what was missed, when to wake next, what to register as Android alarms |
| scheduler worker | `src-tauri/src/notify/scheduler.rs` | thread that runs the core against the store |
| `Notifier` adapter | `src-tauri/src/notify/desktop.rs` | shows notifications via `tauri-plugin-notification` |
| tray process | `src-tauri/src/desktop.rs` | tray icon, close-to-tray, single instance |
| fired log | `notify_fired`, `notify_state` tables in `core/store.rs` | local only, never synced |

Each pass of the scheduler:

1. Reads the live items, the time of the previous pass and the fired log.
2. Computes every occurrence in `(max(previous pass, now - 7 days), now]`
   that is not in the fired log. Each occurrence of an item notifies:
   `starts_at` for one-off items, every recurrence for repeating ones.
   Completed and deleted items never notify, nor do occurrences of a
   repeating item that were marked done on their own (ahead of time, or on
   another device). Floating items use the device's current time zone,
   fixed items their own zone.
3. Records those occurrences and the pass time in one transaction, and
   prunes log rows older than 8 days (outside every future window).
4. Releases the store lock, then shows the notifications.

Recording before showing means a crash can drop a notification but never
repeat one. Each `(item, occurrence instant)` is shown once.

The worker sleeps until the next occurrence, at most 60 s (so clock and time
zone changes are picked up), and wakes early after every mutation command
(create, update, complete, delete, conflict resolution) and after every sync
status change that is not "syncing" (a finished round, a sign-out wipe).

## Missed reminders

- Occurrences that came due while the app was closed (or the device slept)
  are shown on the next pass. Anything more than 5 minutes late is "missed".
- Up to 3 missed occurrences are shown one by one ("Missed at 09:00"); more
  are collapsed into one notification: "You missed N reminders".
- Missed occurrences older than 7 days are not shown, nor are missed
  occurrences already marked done.
- On a new install, or after sign-out wipes the store, the scheduler has no
  previous pass: nothing historical is shown, only what comes due from then on.

## Status

`get_notification_status` and the `notification-status` event:
`{state: running|paused|permission_denied|unsupported, nextAt, message?}`.

- `paused`: the worker thread is not running (not started or ended). The UI
  shows "Reminders paused" in Settings and as a banner on the overview.
- `permission_denied`: the plugin reports notifications as not allowed.
  On Windows the plugin always reports "granted", so turning notifications
  off in the Windows settings is not detected.
- `nextAt`: the next occurrence of any live item that is not marked done.

The UI reads `get_capabilities` (`{tray, autostart,
systemScheduledReminders}`) and only shows the tray hint and the "Start at
login" switch where the build has them, never on Android.

## Tray and start at login (Windows)

- Closing the window hides it to the tray; the scheduler keeps running.
  "Quit" in the tray menu exits. Left-click or "Open daymark" shows the window.
- A second launch focuses the running window (`tauri-plugin-single-instance`).
- "Start at login" (`tauri-plugin-autostart`, commands `get_autostart` and
  `set_autostart`) is **off by default** and only changed by the user in
  Settings. When on, Windows starts daymark with `--autostart`, and it opens
  in the tray without showing the window.

## Android

Android stops background threads of apps that are not in use, so the
in-process scheduler is not used there. Instead the alarm registrar
(`src-tauri/src/notify/alarms.rs`, adapter `notify/android.rs`) registers
OS alarms through the Kotlin side of `tauri-plugin-notification`.

- **What is registered:** `plan::upcoming` lists every occurrence in the
  next **14 days**, at most **50** (the earliest), of items that are neither
  completed nor deleted, skipping occurrences marked done. Floating items
  resolve in the device's current zone, fixed items in their own zone.
- **Ids:** each occurrence gets a stable notification id, a 31-bit FNV-1a
  hash of the item id and the occurrence date (`plan::notification_id`, the
  formula is pinned by a test). Registering the same occurrence again
  (after an edit, a sync round or a zone change) replaces its alarm.
- **Each pass** cancels every pending alarm whose id is no longer wanted
  (completed occurrence, completed or deleted item, edited time), then
  registers the wanted ones.
- **When:** at start, after every mutation command and every sync status
  change that is not "syncing" (same hooks as on desktop), when the device
  zone changes while the app runs (checked every 60 s), after a failed
  pass, and every hour so the window moves forward while the app stays open.
- **Missed reminders:** the OS shows a due alarm itself; there is no
  "you missed N reminders" summary on Android.
- **Status:** `running` while the registrar runs and notifications are
  allowed; `permission_denied` when they are not (alarms stay registered, so
  they show once the user allows notifications); `paused` when its worker
  is not running. A failed registration sets `message`.
- **Permissions:** `POST_NOTIFICATIONS` (Android 13+) is requested on the
  first pass through the plugin. Exact alarms: the app manifest declares
  `SCHEDULE_EXACT_ALARM` (Android 12-12L, `maxSdkVersion=32`) and
  `USE_EXACT_ALARM` (Android 13+, granted at install for reminder and
  calendar apps; Google Play reviews its use). Without exact-alarm access
  the plugin falls back to inexact alarms. Alarms use `allowWhileIdle`.
- **Reboot:** handled by the plugin. Its `BOOT_COMPLETED` receiver re-arms
  every stored alarm, and shows those that came due while the device was off
  15 s after boot. This only covers alarms in the plugin's storage, which the
  plugin's Rust `show()` does not write; that is why the registrar uses the
  plugin's `batch` command through a second binding to its Kotlin class
  (details in `notify/android.rs`).

Limitations (also in `docs/android.md`):

- **Doze** and battery optimizations can delay alarms; idle alarms are
  rate-limited by Android (roughly one per app every 9 minutes).
- Only the next 14 days (at most 50 occurrences) are registered. If daymark
  is not opened for longer, later reminders do not fire until it is opened.
- A time zone change while daymark is closed does not move floating alarms
  until daymark runs again.
- Edits synced from another device are registered on this device only
  after daymark runs and syncs.

## Not done yet

- Clicking a notification does not focus the window (the desktop plugin has
  no click callback on Windows).
