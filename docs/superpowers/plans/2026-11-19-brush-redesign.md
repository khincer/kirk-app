# Brush Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give daymark its own "Brush" identity (ink and paper, one red sun, vertical Japanese labels, Japanese serif and sans), turn the Overview into a bento grid, the sidebar into an icon rail, ship a new app icon, and stop the Android header drawing under the status bar.

**Architecture:** Re-theme in place. New tokens in `tokens.css` (light and dark via `prefers-color-scheme`), `app.css` reworked section by section, `AppShell` becomes an icon rail, `OverviewPage` is split into a data hook plus tile components. Android gets native inset padding in `MainActivity` and per-theme window backgrounds. The app icon has one SVG master that `tauri icon` renders to every size.

**Tech Stack:** React 19 + TypeScript, plain CSS, Vitest + Testing Library, Tauri v2 (Windows NSIS/MSI, Android), Kotlin for `MainActivity`, `@fontsource` fonts.

**Spec:** `docs/superpowers/specs/2026-11-19-brush-redesign-design.md` (read it first; every value below comes from it). Mockups: `docs/design/brush-directions-mockup.html` (option B), `docs/design/app-icon-concepts.html` (concept 1).

## Global Constraints

- antislop is active in "during" mode: no em dash in any UI text, no gradients or glow, no decorative dots, red only where the spec lists it.
- Every text pair passes WCAG AA (4.5:1 normal, 3:1 for 18px+ or 14px+ bold) in BOTH themes.
- Tap targets at least 44px; every control reachable by keyboard; visible focus = `2px solid var(--sun-text)` outline, offset 2px.
- No horizontal overflow from 360px wide up.
- Tile radius 4px, button radius 4px, dialog radius 6px; the only shadow is on dialogs.
- Fonts ship inside the app; no font CDN at run time.
- Japanese labels are real words from the spec, rendered with `lang="ja"` and `aria-hidden="true"` (the English heading carries the meaning).
- Behaviour unchanged: same routes, commands, data, sync and notifications. The only new data call is `occurrencesInRange` for the week tile.
- Commits: conventional commits, no AI attribution or Co-Authored-By lines. Never commit `.codegraph/` or `.superpowers/`.
- Build Rust and Android from PowerShell, not Git Bash. Android build uses the symlink workaround in `docs/android.md`.
- Use the khincer GitHub account only through `GH_TOKEN=$(gh auth token -u khincer)`; never switch the global gh account.

## Review Focus

1. **Soft keyboard on Android** covering the reminder editor fields once insets are applied: the content padding must grow to the keyboard height (IME inset), so the focused field stays visible. Pinned in Task 8.
2. **Long titles** (120+ characters, no spaces) in Next up, Today and Overdue tiles: text wraps or clamps inside the tile, never widens the grid. Pinned in Task 5 (CSS + browser check at 360px).
3. **Busy day** (20 items today): the Today and Check-in tiles grow in height instead of clipping; the page scrolls. Pinned in Task 5.
4. **Brand-new account with no data:** every tile shows its empty text, Overdue is absent, Next up reads "Your week is clear", week counts are all 0. Pinned in Task 5 test `shows honest empty tiles with no data`.
5. **Time zone and DST:** week counts and the red "today" use the user's zone, including the week that crosses the DST change (Europe/Madrid, 2026-10-25). Pinned in Task 4 test `counts across the DST change`.

---

### Task 0: Branch

- [ ] **Step 1:** From the repo root, `git fetch origin`, then `git switch -c feat/brush-redesign` from the current branch `chore/android-release-signing` (PR #9 must land first; its signing change is needed to install release builds). The uncommitted rename (`tauri.conf.json`, `strings.xml`, `.gitignore`) and `docs/design/*`, `docs/superpowers/*` come along.
- [ ] **Step 2:** Commit the rename and the design docs.

```bash
git add src-tauri/tauri.conf.json src-tauri/gen/android/app/src/main/res/values/strings.xml .gitignore docs/design docs/superpowers
git commit -m "chore: rename the product to daymark and add the Brush design"
```

---

### Task 1: Tokens, fonts, contrast test

**Files:**
- Modify: `src/shared/styles/tokens.css` (full rewrite)
- Modify: `src/main.tsx` (font imports)
- Modify: `package.json` (font packages)
- Create: `src/shared/styles/tokens.contrast.test.ts`

**Interfaces:**
- Produces CSS custom properties used by every later task. Names: `--page --tile --tile-2 --line --text --text-2 --muted --sun --sun-text --on-primary --primary --focus --scrim --toast-bg --toast-text --danger --danger-soft --serif --sans --radius --radius-dialog` and the category tones `--{blue,orange,green,purple,teal,rose,gray}-{fg,bg,dot}` (names kept so `tone-*` classes keep working).
- Old names that `app.css` still uses (`--bg`, `--surface`, `--surface-2`, `--accent*`, `--primary-from/to`, `--shadow`) stay defined as aliases until Task 6 removes their last use.

- [ ] **Step 1: Write the failing test** `src/shared/styles/tokens.contrast.test.ts`

It reads `tokens.css` as text and extracts the `:root` block and the `@media (prefers-color-scheme: dark)` block. A helper `contrast(fg, bg)` computes the WCAG 2 ratio from hex values (relative luminance, sRGB linearisation). Assertions, one `it` per theme (`"light tokens pass AA"`, `"dark tokens pass AA"`):

```ts
const pairs: [fg: string, bg: string, min: number][] = [
  ["--text", "--page", 4.5], ["--text", "--tile", 4.5],
  ["--text-2", "--tile", 4.5], ["--muted", "--tile", 4.5], ["--muted", "--page", 4.5],
  ["--sun-text", "--tile", 4.5], ["--sun-text", "--page", 4.5],
  ["--on-primary", "--primary", 4.5], ["--toast-text", "--toast-bg", 4.5],
  ["--danger", "--tile", 4.5],
  ...["blue", "orange", "green", "purple", "teal", "rose", "gray"]
    .map((t) => [`--${t}-fg`, `--${t}-bg`, 4.5] as [string, string, number]),
];
for (const [fg, bg, min] of pairs) expect(contrast(theme[fg], theme[bg]), `${fg} on ${bg}`).toBeGreaterThanOrEqual(min);
```

- [ ] **Step 2: Run it to verify it fails**

Run: `pnpm vitest run src/shared/styles/tokens.contrast.test.ts`
Expected: FAIL (missing `--page`, `--tile`, `--sun-text`).

- [ ] **Step 3: Rewrite `tokens.css`**

Dark values exactly from the spec: page `#0b0b0c`, tile `#18181a`, tile-2 `#1e1e21`, line `#2c2c30`, text (paper) `#ece8e1`, text-2 `#c9c4bb`, muted `#a19c94`, sun `#e3392b`, sun-text `#ff6f60`; primary = `#ece8e1` with on-primary `#111113`.
Light starting values from the spec: page `#f4f1ea`, tile `#ffffff`, line `#e2ddd3`, text `#141414`, text-2 `#4a4640`, muted `#5f5a52`, sun `#d93425`, sun-text `#b8261a`; primary = `#141414` with on-primary `#f4f1ea`. Tune only where the test fails.
Category tones: low-saturation ink-wash fills (dark: fills near `#1e1e21` tinted by hue; light: fills near `#f4f1ea` tinted by hue), with `-fg` tuned until the test passes. `--serif: "Shippori Mincho", "Yu Mincho", serif; --sans: "Zen Kaku Gothic New", "Yu Gothic UI", system-ui, sans-serif;` `--radius: 4px; --radius-dialog: 6px;`. `color-scheme: light dark` stays.

- [ ] **Step 4: Add fonts**

`pnpm add @fontsource/shippori-mincho @fontsource/zen-kaku-gothic-new`. In `src/main.tsx` import only `shippori-mincho/700.css`, `shippori-mincho/800.css`, `zen-kaku-gothic-new/400.css`, `500.css`, `700.css`. Run `pnpm build` and compare `dist/` size with `main` (record both). If the increase is over 6 MB, import the `latin-*` subset files instead and rely on the `Yu Mincho` / `Yu Gothic UI` fallback for the kanji; write which one you chose in the commit body.

- [ ] **Step 5: Run the tests**

Run: `pnpm test`
Expected: the contrast tests PASS; all existing tests still PASS.

- [ ] **Step 6: Commit**

```bash
git add src/shared/styles/tokens.css src/shared/styles/tokens.contrast.test.ts src/main.tsx package.json pnpm-lock.yaml
git commit -m "feat(ui): add Brush colour tokens and Japanese fonts"
```

---

### Task 2: Icon set and brand mark

**Files:**
- Modify: `src/shared/ui/Icon.tsx`
- Modify: `src/shared/styles/app.css` (`.icon` rule)

**Interfaces:**
- Produces: `IconName` without `"spark"`; new `<BrandMark />` export (an inline SVG red sun circle, `aria-hidden="true"`, sized by CSS `.brand-mark`).
- Consumes: `--sun` from Task 1.

- [ ] **Step 1:** Remove `spark` from `IconName` and the sprite; replace every `<Icon name="spark" />` (AppShell brand, SignInScreen brand) with `<BrandMark />`. Run `pnpm tsc --noEmit`: it must report no errors (the compiler finds every leftover use).
- [ ] **Step 2:** Redraw the sprite paths for square ends: `home` = `M3 10 12 3l9 7v11h-6v-7H9v7H3z`, `calendar` = `M3 5h18v16H3zM16 3v4M8 3v4M3 10h18`, `settings` = `M4 7h10M18 7h2M4 17h4M12 17h8M14 4v6h4V4zM8 14v6h4v-6z` (sliders, from the mockup); others keep their geometry. In `app.css`, `.icon` gets `stroke-linecap: square; stroke-linejoin: miter; stroke-width: 1.6; fill: none; stroke: currentColor`.
- [ ] **Step 3:** Run `pnpm test`. Expected: PASS.
- [ ] **Step 4: Commit** `feat(ui): square-cap icon set and red sun brand mark`

---

### Task 3: Icon rail, top bar, phone bar

**Files:**
- Modify: `src/app/AppShell.tsx`
- Modify: `src/shared/styles/app.css` (shell, sidebar, topbar, mobile-nav sections)
- Test: `src/app/App.test.tsx`

**Interfaces:**
- Consumes: `BrandMark`, `Icon` (Task 2).
- Keeps: `<nav aria-label="Main">` with links whose accessible names stay "Overview", "Agenda", "Reminders 2 due", "GitHub", "Sync review 1 to review", "Settings" (the existing `goTo` and count tests rely on them). The label text stays in the DOM as `.visually-hidden`, and a `.rail-tip` span shows it on hover and focus (`aria-hidden="true"`).

- [ ] **Step 1: Write the failing tests** in `App.test.tsx`, describe `"navigation"`:

```ts
it("shows the brand and no breadcrumb", async () => {
  await renderApp();
  expect(screen.getByRole("link", { name: "daymark" })).toHaveAttribute("href", "#/");
  expect(screen.queryByText("Workspace")).not.toBeInTheDocument();
});
it("names every rail item for screen readers", async () => {
  await renderApp();
  for (const name of ["Overview", "Agenda", "Reminders", "GitHub", "Sync review", "Settings"])
    expect(within(mainNav()).getByRole("link", { name: new RegExp(`^${name}`) })).toBeInTheDocument();
});
```

- [ ] **Step 2:** Run `pnpm vitest run src/app/App.test.tsx -t navigation`. Expected: FAIL on the brand link name (it is currently "daymark" plus the logo span) or on "Workspace".
- [ ] **Step 3:** In `AppShell`: the rail is 72px wide. Top: the brand link (`aria-label="daymark"`, `<BrandMark />`). Then the five workspace links, then Settings pinned to the bottom (`margin-top: auto`). Each link: 44×44px, the icon, a `.visually-hidden` label (with the count text), a `.rail-tip` tooltip, and an `.rail-count` (aria-hidden) for counts. Active (`aria-current="page"`): `--text` icon on `--tile-2` with a 2px `--text` line beside it. Remove the "Workspace"/"Preferences" labels and the breadcrumb; the top bar keeps the page title as plain text, the date and `SyncIndicator`. Phones (<760px): hide the rail and keep the existing `.mobile-nav` markup, restyled with the tokens.
- [ ] **Step 4:** Run `pnpm test`. Expected: PASS, including the existing count tests ("Reminders 2 due", "Sync review 1 to review").
- [ ] **Step 5:** Run `pnpm dev`, open `http://localhost:1420` in sample mode, and check: Tab reaches every rail link with a visible outline and tooltip; the window at 1280px and at 360px (bottom bar, no overflow) in light and dark.
- [ ] **Step 6: Commit** `feat(ui): icon rail navigation`

---

### Task 4: Overview helpers (week counts, Japanese month)

**Files:**
- Create: `src/features/overview/week.ts`
- Create: `src/features/overview/week.test.ts`

**Interfaces:**
- Produces:
  - `japaneseMonth(date: string): string`: `"2026-11-19"` → `"十一月"`; months 1..12 → `一月 二月 三月 四月 五月 六月 七月 八月 九月 十月 十一月 十二月`.
  - `nextDates(date: string, count: number): string[]`: consecutive `YYYY-MM-DD` dates starting at `date`, by calendar arithmetic (no zone).
  - `weekCounts(occurrences: Occurrence[], today: string, zone: string): { date: string; weekday: string; count: number; isToday: boolean }[]`: 7 entries starting at `today`, `weekday` short English (`"Thu"`), each occurrence counted on `dateOf(o.at, zone)`, completed ones included.

- [ ] **Step 1: Write the failing tests**

```ts
it("names the month in Japanese", () => {
  expect(japaneseMonth("2026-01-05")).toBe("一月");
  expect(japaneseMonth("2026-11-19")).toBe("十一月");
  expect(japaneseMonth("2026-12-31")).toBe("十二月");
});
it("lists consecutive dates across a month end", () => {
  expect(nextDates("2026-11-29", 4)).toEqual(["2026-11-29", "2026-11-30", "2026-12-01", "2026-12-02"]);
});
it("counts a daily repeat on every day", () => {
  // seven occurrences of one item, 08:00 local each day from 2026-11-19
  expect(weekCounts(daily, "2026-11-19", "Europe/Madrid").map((d) => d.count)).toEqual([1, 1, 1, 1, 1, 1, 1]);
});
it("counts across the DST change", () => {
  // 2026-10-25 is the change in Europe/Madrid; an occurrence at 2026-10-25T23:30:00Z is local 2026-10-26 00:30
  const counts = weekCounts([occ("2026-10-25T23:30:00Z")], "2026-10-24", "Europe/Madrid");
  expect(counts.find((d) => d.date === "2026-10-26")!.count).toBe(1);
  expect(counts[0]).toMatchObject({ date: "2026-10-24", weekday: "Sat", isToday: true });
});
```

- [ ] **Step 2:** Run `pnpm vitest run src/features/overview/week.test.ts`. Expected: FAIL (module missing).
- [ ] **Step 3:** Implement the three functions in `week.ts` (reuse `dateOf` and `formatDate` from `src/shared/time/calendar.ts`).
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5: Commit** `feat(overview): week counts and Japanese month helpers`

---

### Task 5: Overview bento

**Files:**
- Modify: `src/features/overview/OverviewPage.tsx` (data loading and grid only)
- Create: `src/features/overview/tiles.tsx` (`DateTile`, `NextUpTile`, `TodayTile`, `CheckInTile`, `OverdueTile`, `WeekTile`, `SyncTile`)
- Create: `src/shared/ui/JpLabel.tsx`
- Modify: `src/shared/styles/app.css` (overview section; remove `.stats`, `.stat*`, `.welcome`)
- Test: `src/app/App.test.tsx` (describe `"overview and agenda"`)

**Interfaces:**
- Consumes: `weekCounts`, `nextDates`, `japaneseMonth` (Task 4); `dayRange`, `timelineEntries` (`src/features/agenda/dayPlan.tsx`); `api.occurrencesInRange({ from, to })`.
- Produces: `JpLabel({ text }: { text: string })` → `<span className="jp-label" lang="ja" aria-hidden="true">{text}</span>` (vertical, `--sun-text`, `--serif` 700). Task 6 uses it.

- [ ] **Step 1: Write the failing tests**

```ts
it("summarises today from real data and checks items off", ...) // existing test, unchanged: must still pass
it("shows each tile with its own heading", async () => {
  await renderApp((s) => s.items.push(seedItem("Pick up the prescription", { localTime: "16:30" })));
  for (const name of ["Next up", "Today", "Check-in", "This week", "Sync review"])
    expect(await screen.findByRole("heading", { name })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "New reminder" })).toBeInTheDocument();
});
it("lists earlier overdue items once, in Overdue only", async () => {
  await renderApp((s) => s.items.push(seedItem("Reply to the landlord", { localDate: "2026-11-16", localTime: "18:00" })));
  const overdue = await screen.findByRole("list", { name: "Overdue" });
  expect(within(overdue).getByText("Reply to the landlord")).toBeInTheDocument();
  expect(within(screen.getByRole("region", { name: "Check-in" })).queryByText("Reply to the landlord")).not.toBeInTheDocument();
});
it("counts a daily reminder on every day of the week tile", async () => {
  await renderApp((s) => s.items.push(seedItem("Take vitamin D", { localTime: "20:00", recurrence: { frequency: "daily" } })));
  const week = await screen.findByRole("list", { name: "This week" });
  expect(within(week).getAllByText("1")).toHaveLength(7);
});
it("shows honest empty tiles with no data", async () => {
  await renderApp();
  expect(await screen.findByText("Your week is clear")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Overdue" })).not.toBeInTheDocument();
  expect(screen.getByText("Every device agrees")).toBeInTheDocument();
});
```

(Check `seedItem`'s option names in the file before writing; use whatever it accepts for recurrence.)

- [ ] **Step 2:** Run `pnpm vitest run src/app/App.test.tsx -t "overview"`. Expected: the new tests FAIL.
- [ ] **Step 3:** Rebuild `OverviewPage`: load the data as today plus `occurrencesInRange(dayRange(today, last, tz))` with `last = nextDates(today, 7)[6]`. Above the grid: one row with the "New reminder" button and `<RemindersPausedNotice />`. Grid: 6 columns ≥1100px, 2 columns 760–1099px, 1 column below; tile spans and Japanese labels from the spec table: Date 3×2 (`japaneseMonth(today)`; greeting is the page `h1`; the summary line is the existing `h2` text; red sun and brush texture), Next up 3×2 `次`, Today 3×3 `今日` (`Timeline` list labelled "Today"), Check-in 3×2 `確認` (today's occurrences only, list labelled "Check-in", "n of m done"), Overdue 3×1 `期限` (`overdueEarlier` with checkboxes, list labelled "Overdue", omitted when empty), This week 3×1 `今週` (list labelled "This week", today's count in `--sun-text`), Sync review 3×1 `同期`. Each tile is a `<section aria-labelledby>` with an `h2`. Brush texture: one CSS background SVG (`feTurbulence`, opacity ≤ 0.22), on the Date tile only. Long titles: `overflow-wrap: anywhere`; Next up title clamped to 3 lines. Tiles grow with content (`grid-auto-rows: minmax(118px, auto)`).
- [ ] **Step 4:** Run `pnpm test`. Expected: PASS.
- [ ] **Step 5:** Browser check in sample mode at 1280, 900 and 360px, light and dark: no overflow with a 120-character title and with 20 items today (add them in the sample editor); every tile readable; the sun appears once.
- [ ] **Step 6: Commit** `feat(overview): bento dashboard`

---

### Task 6: Restyle the remaining screens

**Files:**
- Modify: `src/shared/ui/PageHeading.tsx` (optional `jp?: string` prop rendering `<JpLabel>`)
- Modify: `src/features/agenda/AgendaPage.tsx`, `src/features/reminders/RemindersPage.tsx`, `src/features/conflicts/SyncReviewPage.tsx`, `src/features/settings/SettingsPage.tsx` (pass `jp`: `予定`, `備忘`, `同期`, `設定`; GitHub gets none)
- Modify: `src/shared/styles/app.css` (all remaining sections, removing the old alias tokens)
- Modify: `src/shared/styles/tokens.css` (delete the aliases from Task 1)

**Interfaces:**
- Consumes: `JpLabel` (Task 5), tokens (Task 1).

- [ ] **Step 1:** Add `jp` to `PageHeading` and pass it from the four pages.
- [ ] **Step 2:** Restyle, in this order, checking each in the browser in both themes: page headings, buttons (primary = `--primary`/`--on-primary`, secondary = hairline `--line`), form fields, the reminder editor dialog (radius 6px, the only shadow), sign-in screen (brand mark, serif title), agenda, reminders list and filters, categories, GitHub view, sync review cards, settings, toasts, notices, badges and pills (no glow, radius 4px), focus outlines.
- [ ] **Step 3:** Remove the alias tokens; `rg -n "var\(--(bg|surface|surface-2|accent|accent-text|accent-soft|primary-from|primary-to|shadow)\)" src` must print nothing.
- [ ] **Step 4:** Run `pnpm test` and `pnpm build`. Expected: PASS, build succeeds.
- [ ] **Step 5: Commit** `feat(ui): Brush styling for every screen`

---

### Task 7: App icon

**Files:**
- Create: `src-tauri/icons/source/daymark-icon.svg` (master, 1024×1024 viewBox)
- Create: `src-tauri/icons/source/daymark-icon-foreground.svg`, `daymark-icon-monochrome.svg` (Android adaptive layers)
- Regenerated: `src-tauri/icons/*`, `src-tauri/gen/android/app/src/main/res/mipmap-*/*`
- Modify: `src-tauri/gen/android/app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml` (and `_round`) to add `<monochrome>`

- [ ] **Step 1:** Draw the master from concept 1: ink square `#111113` full bleed, the grey dry-brush stroke (`#8c8a86`, ~75% opacity) across the lower third as a filled path with ragged edges, the red sun `#e3392b` above it. No SVG filters (resvg and Android vector drawables do not support them). Foreground: the stroke and sun only, inside the central 66% (adaptive safe zone). Monochrome: the same shapes in one colour.
- [ ] **Step 2:** Render the master to PNG 1024px and run `pnpm tauri icon src-tauri/icons/source/daymark-icon.png` from PowerShell. Check `git status`: `icons/icon.ico`, `icons/*.png` and the Android `mipmap-*` files changed. If the Android files did not change, copy them from `src-tauri/icons/android/` into `gen/android/app/src/main/res/`.
- [ ] **Step 3:** Set the adaptive icon XML: background `#111113`, foreground from the foreground layer, monochrome from the monochrome layer.
- [ ] **Step 4:** Check the tray icon still loads (`pnpm tauri dev`, then look at the tray) and the Windows window icon.
- [ ] **Step 5: Commit** `feat: Sun and stroke app icon for Windows and Android`

---

### Task 8: Android insets and window background

**Files:**
- Modify: `src-tauri/gen/android/app/src/main/java/com/kirk/organizer/MainActivity.kt`
- Modify: `src-tauri/gen/android/app/src/main/res/values/themes.xml`, `values-night/themes.xml`
- Modify: `docs/android.md` (new "Edge to edge" section; remove the CI line only if it is no longer true)

- [ ] **Step 1:** In `MainActivity.onCreate`, after `super.onCreate`, apply insets to `findViewById<View>(android.R.id.content)` with `ViewCompat.setOnApplyWindowInsetsListener`: padding left/top/right = `systemBars() or displayCutout()` insets; bottom = `max(systemBars.bottom, ime().bottom)`; return `WindowInsetsCompat.CONSUMED`. Keep `enableEdgeToEdge()` before `super.onCreate`.
- [ ] **Step 2:** In both `themes.xml`, add `<item name="android:windowBackground">` = `#f4f1ea` (values) and `#0b0b0c` (values-night), through `colors.xml` entries `daymark_paper` and `daymark_ink`.
- [ ] **Step 3:** Build the release APK (commands in `docs/android.md`, Release build), `adb install -r` it on the phone (same signing key as the installed release, so no uninstall).
- [ ] **Step 4:** On the phone check, light and dark, portrait and landscape, gesture and 3-button navigation: the top bar starts below the status bar; the bottom bar sits above the navigation bar; the status-bar icons are readable; opening the reminder editor and focusing the last field keeps it visible above the keyboard (Review Focus 1); the launcher shows the new icon and the themed (monochrome) icon when themed icons are on.
- [ ] **Step 5:** Document the inset behaviour and the window background in `docs/android.md`.
- [ ] **Step 6: Commit** `fix(android): keep the header clear of the status bar`

---

### Task 9: Delivery

- [ ] **Step 1:** Run `pnpm test`, `pnpm build`, and `cargo test` in `src-tauri` from PowerShell. Expected: all PASS.
- [ ] **Step 2:** Run the antislop Delivery Gate (all four blocks) and write the PASS/FAIL report with evidence, including the recorded click-through of every control in both themes at 1280px and 360px. Fix any FAIL before going on.
- [ ] **Step 3:** Build the Windows installer, uninstall the old `kirk-app` install (Settings > Apps), install the new `daymark` one, confirm the data and sign-in are still there (data lives under `%LOCALAPPDATA%\com.kirk.organizer`, which does not change).
- [ ] **Step 4:** Push the branch and open the PR (khincer account), title `feat: Brush redesign`.
