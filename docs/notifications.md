# Reminder notifications

Reminders and events are notified locally, without network access. On
Windows the app process does the scheduling, so **reminders only fire while
daymark is running** (in the window or in the tray). Android is not built
yet; it will use the notification plugin's own scheduling (see PLAN.md).

## How it works

| piece | file | role |
|-------|------|------|
| scheduling core | `src-tauri/src/notify/plan.rs` | pure: what is due, what was missed, when to wake next |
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

## Tray and start at login (Windows)

- Closing the window hides it to the tray; the scheduler keeps running.
  "Quit" in the tray menu exits. Left-click or "Open daymark" shows the window.
- A second launch focuses the running window (`tauri-plugin-single-instance`).
- "Start at login" (`tauri-plugin-autostart`, commands `get_autostart` and
  `set_autostart`) is **off by default** and only changed by the user in
  Settings. When on, Windows starts daymark with `--autostart`, and it opens
  in the tray without showing the window.

## Not done yet

- Clicking a notification does not focus the window (the desktop plugin has
  no click callback on Windows).
- Android scheduling, exact alarms and reboot handling (PLAN.md).
