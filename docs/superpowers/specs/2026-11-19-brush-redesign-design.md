# daymark "Brush" redesign

Date: 2026-11-19. Status: draft for approval (builder check done).

## Intent

The current UI reads as a generic generated dashboard: left sidebar with text,
four equal stat cards, blue-purple primary, Inter, a sparkle logo. Swap the name
and it could be any app. The owner wants daymark to have its own identity: a
bento dashboard with a Japanese editorial look taken from their reference
(greyscale photography, one red sun circle, vertical red kanji and katakana,
small serif text, dry-brush ink texture, generous white space).

Success: opening daymark feels calm and specific to it; the next thing due is
the obvious focal point; the app works the same as today on Windows and
Android, in light and dark.

## Goals

- New visual language ("Brush") across every screen: colour, type, icons,
  surfaces.
- Overview becomes a bento grid whose tiles are sized by what they hold.
- Navigation becomes an icon rail (wide screens) and stays a bottom icon bar
  (phones).
- Light and dark themes, both following the system setting.
- New app icon (concept "Sun and stroke") on Windows and Android.
- Product renamed to daymark (already done in `tauri.conf.json` and Android
  `strings.xml`).
- Android: the app's header no longer draws under the system status bar, and
  the bottom bar no longer draws under the gesture bar.

## Non-goals

- No behaviour changes: same routes, data, commands, sync, notifications.
- No new features or new data on the dashboard (no invented metrics).
- No bento on list-type pages; a list of reminders stays a list.
- No in-app theme toggle (the owner chose "keep system settings").

## Anti-goals (failure even if it works)

- Red used everywhere. Red marks only: the next thing due (the sun), overdue
  text, the Japanese labels, the brand mark. Buttons and links are ink/paper.
- Decorative Japanese. Every Japanese label is a real word matching its tile;
  English stays the primary text, so nobody needs to read Japanese.
- Fake data on the dashboard. Every tile shows real values or an honest empty
  state.
- A light mode that is an afterthought, or any text below WCAG AA in either
  theme.

## Decisions made with the owner

| Decision | Choice |
| --- | --- |
| Direction | B, "Brush" (editorial, close to the reference) over A, "Sumi" (quiet) |
| Navigation | Icon rail instead of text; name shown on hover and focus; counts on Reminders and Sync review |
| Theme | Follow the system: light and dark |
| App icon | Concept 1, "Sun and stroke": red sun over one dry-brush stroke on ink |
| Name | daymark |

Reference mockups: `docs/design/brush-directions-mockup.html` (option B is the
chosen one) and `docs/design/app-icon-concepts.html` (concept 1).

## Approaches considered

1. **Re-theme in place (chosen).** Replace the tokens in
   `src/shared/styles/tokens.css`, rework `app.css` section by section, restructure
   `OverviewPage` into the bento and `AppShell` into the rail. Keeps the plain-CSS
   stack, the component structure and the tests' role/text queries.
2. **Move to a utility framework or CSS modules while redesigning.** More churn
   (every component rewritten), new tooling, no user-visible gain. Rejected.
3. **New parallel component set behind a flag.** Doubles the UI to maintain for
   a single-user app with no rollout risk to manage. Rejected.

## Design

### Palette (2 core colours + 1 accent, R-29)

Dark ("ink"):

| Token | Value | Use |
| --- | --- | --- |
| page / bg | `#0b0b0c` | window background |
| tile | `#18181a` | bento tiles, cards |
| tile-2 | `#1e1e21` | hover, active rail item |
| line | `#2c2c30` | hairlines |
| paper (text) | `#ece8e1` | primary text, primary button fill |
| paper-2 | `#c9c4bb` | secondary text |
| muted | `#a19c94` | tertiary text |
| sun | `#e3392b` | the sun circle, brand mark (fills only) |
| sun-text | `#ff6f60` | red text: kanji labels, overdue |

Light ("paper"): the same roles inverted: page `#f4f1ea` (warm paper), tile
`#ffffff`, line `#e2ddd3`, text `#141414`, secondary `#4a4640`, muted
`#5f5a52`, sun `#d93425`, sun-text `#b8261a`. Exact light values are tuned by
the builder to pass AA; the roles are fixed.

Category colours: categories keep their stored tone names, but the tones become
quiet ink-wash variants (low-saturation fills, readable text) so seven
categories do not break the two-colour palette. My call; see "Left to the
builder" for the exact values.

### Type

- **Shippori Mincho** (700/800): headings, the date numeral, times, the
  Japanese labels. A Japanese serif, so kanji and Latin letters match; it is the
  "small serif" voice of the reference.
- **Zen Kaku Gothic New** (400/500/700): all UI text. A Japanese sans that
  pairs with Mincho and keeps body text readable at small sizes.
- Both bundled locally (no runtime font CDN; the app is offline-first),
  from the `@fontsource` npm packages (SIL Open Font License), subset to the
  weights above. My call.
- Times and numbers use tabular figures.

### Identity motif

The red sun (one circle, flat fill, no glow) plus one dry-brush ink stroke.
The sun appears once per screen at most: on the Overview it sits in the date
tile; the app icon and the rail's brand mark use it too.

### Surfaces and shape

- Tiles: flat fill, no shadow, radius 4px. Dialogs: radius 6px and the only
  shadow (elevation reason: they sit above the page).
- Buttons: radius 4px. Primary = paper fill with ink text (dark) / ink fill
  with paper text (light). No arrows, no glow, no gradients.
- Dry-brush texture: one SVG turbulence layer, only on the Overview date tile,
  at low opacity. Nowhere else.

### Navigation (`AppShell`)

- Wide screens (≥760px): 72px icon rail on the left. Top: brand mark (red sun).
  Then Overview, Agenda, Reminders, GitHub, Sync review; Settings pinned to the
  bottom. Active item: paper icon on tile-2 with a 2px paper line beside it
  (marks real state). Counts on Reminders (due) and Sync review (to review), as
  today. Each item has an accessible name with its count, a visible name on
  hover and keyboard focus, and a 44px target.
- The top bar stays (page title, date, sync indicator) but without the
  "Workspace /" breadcrumb.
- Phones (<760px): the existing bottom icon bar, restyled; GitHub still reached
  through Settings, as today.
- Icons: the existing set, redrawn with square caps and miter joins at 1.6
  stroke so they match the ink style instead of the default rounded-library
  look. The sparkle icon is removed (it was the old logo).

### Overview bento

Six-column grid on wide screens, single column on phones (tiles in the order
below). Tiles, all from data the page already loads:

| Tile | Size | Japanese label | Content |
| --- | --- | --- | --- |
| Date | 3×2 | 十一月 (month, vertical, from the real date) | weekday, big date numeral, greeting plus the existing summary line; the sun and brush texture |
| Next up | 3×2 | 次 | time large, title, category and relative day; empty: "Your week is clear" |
| Today | 3×3 | 今日 | today's timeline (existing `Timeline` data), done items struck through |
| Check-in | 3×2 | 確認 | the existing check-in list with checkboxes and "n of m done" |
| Overdue | 3×1 | 期限 | overdue items, oldest first; hidden when there are none |
| This week | 3×1 | 今週 | count per day for the next 7 days, today in red; built from the upcoming items already loaded |
| Sync review | 3×1 | 同期 | number to review with a link, or "Every device agrees" |

The four equal stat cards are removed; their content moves into the tiles
above. Loading, empty and error states stay as today, restyled.

Calls made after the builder check (my calls, open to the owner's veto):

- **This week** counts real occurrences: one extra read through the existing
  `occurrencesInRange` command for today plus the next 6 days, so repeating
  reminders count on every day they occur. The old "This week" stat used the
  single next `dueAt`, which undercounts repeats. This is a read of an
  existing command, not a behaviour change.
- **No duplicate rows.** Overdue holds items from earlier days only (today's
  `overdueEarlier`), each with its checkbox. Check-in holds today's
  occurrences only. Today's past-due occurrences stay in Today and Check-in,
  marked overdue in red, and never repeat in Overdue.
- **Header row kept.** Above the bento, one row keeps the "New reminder"
  button (same label, so the tests and the only create entry point stay) and
  the existing `RemindersPausedNotice`. The greeting and summary line move
  into the Date tile.

The month label is the real month in Japanese (一月 to 十二月), generated from
the date, not a fixed string.

### Other screens

Same palette, type, icons and surfaces; layouts unchanged: Agenda, Reminders,
GitHub, Sync review, Settings, sign-in, the reminder editor dialog, toasts,
notices. Each page heading gets its Japanese label (vertical, red) in the same
position: 予定 Agenda, 備忘 Reminders, GitHub (no label: it is a name), 同期
Sync review, 設定 Settings.

### App icon

Concept 1, "Sun and stroke": ink square `#111113`, a grey dry-brush stroke
across the lower third, the red sun `#e3392b` above it. One master SVG in
`src-tauri/icons/` (source of truth), rendered to a 1024px PNG, then
`pnpm tauri icon` generates every Windows and Android size. Android uses an
adaptive icon: ink background layer, sun and stroke as the foreground inside
the 66% safe zone, plus a monochrome layer (sun and stroke in one colour) for
themed icons. The in-app brand mark is the sun alone.

### Android insets

Cause: `MainActivity` calls `enableEdgeToEdge()` (required by targetSdk 35+),
so the WebView draws under the status bar and the gesture bar, and nothing
offsets it.

Fix, native: in `MainActivity`, apply the system-bar and display-cutout insets
as padding on the WebView's container, so web content starts below the status
bar and ends above the navigation bar. The strip behind each bar shows the
window background, set per theme (`values/themes.xml` paper, `values-night`
ink), so it matches the app; `enableEdgeToEdge()` already picks light or dark
status-bar icons from the system theme. The system bars stay transparent (edge-to-edge); only
`android:windowBackground` is set per theme (`values/themes.xml` paper
`#f4f1ea`, `values-night/themes.xml` ink `#0b0b0c`), no explicit status-bar
or navigation-bar colours. The CSS
`env(safe-area-inset-bottom)` padding on the mobile bar is kept harmlessly
(it resolves to 0 once the native padding applies).

Check on the phone: header fully below the status bar in light and dark,
portrait and landscape, with and without gesture navigation.

## Constraints

- Every text pair passes WCAG AA in both themes (checked with the contrast
  tool, not by eye).
- Keyboard: every control reachable, visible focus (2px sun-text outline).
- No horizontal overflow from 360px phones up.
- Existing tests keep passing; tests query by role and text, so class renames
  are fine, copy changes need test updates.
- Fonts and icons ship inside the app (offline-first).
- Generated Android files (`gen/android`) are edited only where this design
  says: `MainActivity.kt`, `themes.xml`, launcher resources.

## Left to the builder

- Exact light-theme values and the seven category tone values, within the
  roles above, tuned to pass AA.
- The exact SVG paths of the icon and brush texture, within the approved
  concept.
- How `app.css` is reorganised, as long as no patch scripts are used.
- Responsive breakpoints between phone and wide (tablet layout of the bento).

## Antislop

Mode: during. Design Read: personal reminders dashboard for one owner, in a
Japanese editorial "Brush" language, dial ENERGY 2 / RHYTHM 3 / MOTION 1
(hover and focus states only; no entrance animations). Bento is kept on
purpose: its tiles hold content of genuinely different sizes (R-05). The
Delivery Gate runs before delivery.
