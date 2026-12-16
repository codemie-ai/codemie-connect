# Technical Research

**Task**: analytics dark-theme styles polling refresh
**Generated**: 2026-12-14
**Research path**: codegraph

---

## 1. Original Context

"Let's improve UI/UX for the Analytics page:
* I see currently problems with dark theme that some buttons are light, we need to revisit UI config and styles and make it fully applied properly, see screenshot [screenshot description: in dark theme, inside the Analytics page's session-detail side panel, the tab buttons 'Trace', 'Tokens & cost', 'Tools' render as light-grey/white filled buttons with near-white text (low contrast), while the rest of the page is dark];
* for some reason I see the page refresh each several seconds and blink — like for a second it is just refreshing — we need to investigate the issue, specify and fix."

Context: CodeMie Connect, a Tauri v2 desktop app (Rust backend in src-tauri/, JavaScript webview UI). Analytics page has AI (CLI) analytics and App analytics tabs (Overview, Efficiency, ...), filters (Today, Agent All), session detail panel with Trace / Tokens & cost / Tools tabs. Be sure to cover: where dark-theme tokens/CSS variables/styles are defined and how the Analytics page's buttons/tabs/controls are styled (which ones lack dark styling, button-like elements missing a class or using browser-default styles), and what triggers periodic re-render/refetch/polling/auto-refresh of the Analytics page (timers, setInterval, workspace snapshot/revision events, store subscriptions, full re-render via innerHTML, loading-state toggles that blank the page), and how that interacts with the store's change-log reads.

feature_area: analytics dark-theme styles polling refresh

---

## 2. Codebase Findings

### Existing Implementations

**Purpose A: Analytics page controls look right in dark theme.**
- Theme tokens: `ui/workspace/workspace.css:6-64` `:root{--ws-*}` holds the DARK values (default); `:root.light{...}` at `:65-116` overrides them. Chart colours `--ws-an-*` at `:3541-3542` (dark default, `.light` override). Base tokens `--color-bg-page` come from `ui/codemie-tokens.css` (`:root.dark` at line 84).
- Theme class: `applyTheme()` `ui/workspace/app.js:267` puts `light` or `dark` on `<html>`; called from every `render()` (`app.js:474`) and from `store.subscribe` (`app.js:3515`). `ui/theme-init.js:19` sets it before first paint.
- No `color-scheme` is set on `:root` or `html` (searched `ui/*.css`, `ui/*.js`, `workspace.css`). `color-scheme:dark` appears only on date/time inputs (`workspace.css:287`, `:2562`, `:3052`) and plugin frames (`:1849`). A native `<button>` with no author background therefore paints the light system face.
- Global button base: `:where(#workspace-app,.ws-modal) :where(button,input,select,textarea){font:inherit;color:inherit}` (`workspace.css:121`). It sets text colour only (inherited, near-white in dark) and no background or border.
- The drawer tab bar: `view-analytics-session.js:340` renders `<div class="ws-tabs ws-an-dtabs" role="tablist">` with classless `<button type="button" role="tab" aria-selected data-action="analytics-session-tab">` for Trace, Tokens & cost, Tools (`SESSION_TABS`). Rules that match it:
  - `.ws-tabs` has NO rule anywhere in `ui/` (searched all `*.css` and `*.js`; it appears only as a class string in the two view files).
  - `.ws-an-dtabs{margin:18px 0 0}` and `.ws-an-dtabs button{font-size:13px;padding:8px 8px 10px}` (`workspace.css:3749-3750`) set margin, font size and padding only.
  - Background, border, radius and `aria-selected` styling exist only under `.ws-an-tabs button` (`workspace.css:3557-3560`), scoped to the page-level tab bar and not to `.ws-an-dtabs`.
  - Net: the drawer's tab buttons get the browser-default face (light) with inherited near-white text. This matches the screenshot description.
- Page-level analogues that do have dark-aware styling: `.ws-an-tabs button` (Overview/Efficiency/Sessions, `view-analytics.js:111`), `.ws-an-mode button` (AI/App switch, `workspace.css:3547-3551`), `.ws-segmented button` (`workspace.css:326-329`, used by `seg()` at `view-analytics.js:62` and `view-analytics-app.js:36`), `.ws-an-sh button` (`:3697`), `.ws-an-fbtn` (`:3563`), `.ws-an-clear`, `.ws-an-row-btn`, `.ws-an-srow`, `.ws-an-cell-link`, `.ws-an-tl-pick`, `.ws-an-chev`, `.ws-an-sd-link`, `.ws-an-idbtn` (`:3740`).
- Classless `<button>` elements in the analytics views (found by searching `<button` in `view-analytics*.js`): `view-analytics-session.js:340` (drawer tabs, the only one with no matching element rule), `view-analytics.js:63`, `:83`, `:112`, `view-analytics-app.js:36` (each covered by a parent-scoped rule listed above), `view-analytics.js:372` (`.ws-an-sh button`, covered).
- Other analytics button classes (`ws-btn`, `ws-btn-secondary|ghost|sm|icon`, `ws-menu-item`, `ws-link`) are defined in `workspace.css:244+` with `--ws-secondary-*` tokens and are used in both themes.

**Purpose B: the Analytics page stays steady and does not blink.**
Everything below redraws the page through `render()` (`app.js:450`), which replaces the whole shell with `shell()` -> `root.innerHTML = shellMarkup()` (`app.js:311-314`) and then `page.innerHTML = html` (`app.js:524-527`). The Analytics page has no partial update. `drawAnalyticsCharts()` (`app.js:1472`) fills `.ws-an-chart` boxes after each render.

Triggers that reach `render()` while `state.route === 'analytics'`:
- `store.subscribe` listener (`app.js:3514-3539`) calls `render()` on every store `tell()`. It has no check of whether the snapshot changed for the Analytics page. It skips only for a modal, a held render (drag, popover, pressing) or typing in a field.
- `workspace:changed` and `connection:changed` events (`app.js:3570`) feed `scheduleRefresh` (`app.js:3561`): at most one `store.refreshAfter` per `refreshDelay` (`store.js:36`, 150-300 ms). `refreshAfter` (`store.js:126`) -> `refresh()` (`store.js:111`) -> `read()` (`store.js:89`, a `changes_since` delta when `deltas` is on, else a full snapshot) -> `tell()` whenever a read lands and no write is queued. `tell()` fires the listeners even if the delta was empty.
- Native `workspace:changed` emitters (30+ sites): Graph sync including `note_read` per request while a sync job holds a claim (`graph.rs:584`, `:440`), `ai_jobs.rs:746,770`, `actions.rs`, `meetings/save.rs`, `meetings/notes_job.rs`, `twin/digest.rs`, `twin/engine.rs:3084`, `plugin_data.rs:141-156`, `menu_bar.rs`, `workspace/mod.rs:755,857,1625`. `Core::emit` (`workspace/mod.rs:613`) also marks the menu bar dirty.
- `window` focus (`app.js:3598-3603`) -> `store.refresh()` -> `tell()` -> `render()`.
- `scheduleMinuteRender` (`app.js:3090-3097`): `render()` once a minute on `today|calendar|automations|meetings|analytics`, if no modal and not editing.
- `codemie/controller.js:81-91` `scheduleRender`: re-renders any page (250 ms spacing) when the update items move (`updatesMoved()`).
- `setInterval`: `authTimer` 1500 ms `store.refresh()` only while `authPending` (`app.js:3617`); `tick` 30 s (moves the now-line, no render, `app.js:3079`); `draftTick` 1 s (`app.js:1400`, not read for this analysis). `meeting-alert.js:59` `setInterval(draw,15000)` is outside the Analytics page.
- `matchMedia('(prefers-color-scheme: dark)')` change (`app.js:3609`) -> `render()`.
- Analytics controller (`ui/workspace/analytics-controller.js`, created at `app.js:1463`), `redraw()` = `render()` when on the page:
  - `open()` (route enter `app.js:724`, boot `app.js:3554`): `readStatus` + redraw, `startFetch('analytics_refresh')` if data is older than `STALE_MS` = 15 min (`analytics-model.js:11,74`) and none is running, then `loadView()`.
  - `loadView()` (`:92-113`): sets `data.loading = true`, `redraw()`, awaits `analytics_view` (spawns a `codemie analytics view` CLI process, `cli.rs:279`), sets `data.loading = false`, `redraw()`. Renders `view-analytics.js:452` emit `class="ws-an-body ws-an-loading"` when `data.loading && data.summary`. CSS `.ws-an-loading{opacity:.45;transition:opacity .2s}` (`workspace.css:3611`). Because each `redraw()` rebuilds the DOM, the element is created already dimmed or already clear, so the transition does not run: the body switches between 100% and 45% opacity for the duration of the CLI call.
  - `reload()` (`:134`) = `readStatus` then `loadView`; repeated asks are folded into one more pass.
  - `progressed()` (`:209`) on the native `workspace:analytics` event (`fetch.rs:35,453`, emitted at fetch start, per window and at end): the end of a fetch -> `reload()`; a new `progress.done` step -> `reload()`; the same `done` -> `redraw()` only. A first-open history read plans 31 windows (`fetch.rs` tests: `first_open_plans_91_utc_days_in_three_day_windows`), so up to about 31 reload cycles, each dimmed during its CLI call. A Refresh reads yesterday and today (`plan_refresh`).
  - `loadApp()` (`:117`): `data.app.loading = true`, redraw, query `analytics_app`, redraw. It dims `.ws-an-loading` around the App answer (`view-analytics.js:415`). Reads `repo()` ledger and the CLI summary (`analytics/app.rs:73-109`).
  - `openSession` / `closeSession` / `drawer(change)`: each redraws. Drawer open state lives in `data.session` and `ui().drawer`.
- Drawer animation: `.ws-an-drawer{... animation:ws-task-drawer-in .18s ease}` (`workspace.css:3731`; keyframes `:2598` translate 24 px and fade from opacity 0). `render()` recreates the `<aside>`, so every render while a session is open replays the slide and fade-in. `.ws-an-scrim` has no animation. `captureScroll()` keeps `.ws-an-db` and `.ws-an-side` scroll positions for the same session id (`app.js:351-353`).
- Native polling for Analytics: none found. No Rust timer calls the analytics operations. `analytics_*` ops are request-driven (`analytics/mod.rs:46-70`), and a fetch emits only `workspace:analytics` (`fetch.rs:461`). The analytics fetch writes the analytics store directory, not the workspace repository, and emits no `workspace:changed`.

**Purpose C: store change-log reads.**
- `createStore(invoke, {deltas})` (`ui/workspace/store.js:47`): `read()` asks native `changes_since {revision, scope}` and applies it with `applyChanges` (`ui/workspace/changes.js`), falling back to `snapshot` on a reset. Reads asked later win (`n <= applied` is dropped); changes heard during a read share one follow-up read (`store.js:116-135`). `query()` (`store.js:231`) sends read-only ops (the analytics ones) straight to `workspace_request` outside the write queue and revision fence.
- Analytics ops run before the mutation lock and carry no revision (`analytics/mod.rs:44-45`). They do not change the snapshot revision.
- Interaction: the store's reads and the analytics controller are independent. Both end in `render()`. The store path ends in `tell()` -> `store.subscribe` -> `render()`; the controller path in `redraw()` -> `render()`. Neither knows the other's state: a store-triggered `render()` while `data.loading` is true draws the dimmed body again.

Other touched code: `ui/workspace/view-analytics-session.js` (drawer: `sessionDrawer` `:330`, `shell` `:98`), `ui/workspace/view-analytics.js` (`analyticsView` `:433`, `tabs` `:111`, `filters` `:122`), `ui/workspace/view-analytics-app.js`, `ui/workspace/analytics-model.js`, `ui/workspace/analytics-charts.js`.

### Decisions Already in the Code

- Full-page innerHTML re-render is the app's single update mechanism (`app.js:450-569`); focus, caret, open `details[data-menu]`, reply box, notes and scroll are saved and restored around it (`app.js:456-472`, `:535-547`). Recorded reason: none found for Analytics specifically.
- Loading shows as a dim of the existing content, not a blank (`view-analytics.js:452`; `loadApp` comment: "What was shown stays (dimmed) until the new answer comes", `analytics-controller.js:115`). Alternative: a spinner or skeleton. Stored/read direction: n/a.
- A fetch step triggers a reload of stored sessions: "each new step reads the stored sessions again; the end reads them once more" (`analytics-controller.js:207-208`). Alternative: read only at the end.
- Stale threshold 15 minutes with a quiet refresh on open (`analytics-model.js:11`, `analytics-controller.js:174`; copy at `view-analytics.js:106`).
- Tab-bar convention: segmented controls use `.ws-segmented button` (`workspace.css:326`); the Analytics page-level tabs use `.ws-an-tabs button`; the AI/App switch uses `.ws-an-mode button`. Each style is scoped to a parent class, and plain `<button>` has no dark default (no global `color-scheme`, no global `button` background).
- Theme convention: dark values in `:root`, `:root.light` overrides, components use `var(--ws-*)`; light-only exceptions are written as `.light .x` (for example `workspace.css:162,288`).
- Ledger/workspace data: Analytics App tab reads Connect's records through `repo()` and the launch log (`analytics/app.rs:87-92`), unrelated to the store's delta reads.

### Task Statements Checked Against the Code

- "in dark theme ... tab buttons 'Trace', 'Tokens & cost', 'Tools' render as light-grey/white filled buttons with near-white text": holds. `.ws-an-dtabs button` has no background, border or colour rule, `.ws-tabs` has none either, and the only text colour is inherited (`workspace.css:121,3749-3750`; `view-analytics-session.js:340`). Not verified by eye (screenshot not in reach, only its description).
- "some buttons are light" (plural, page-wide): partly holds. In the analytics views, no other classless button without an element rule was found (list in Section 2, Purpose A). Not verified by eye for controls rendered by other modules, for example native `<select>` or `<input type=search>` (`#analytics-search`, `.ws-search`, `.ws-an-search`).
- "revisit UI config and styles and make it fully applied properly": no analytics-specific theme config exists; the only theme "config" is the `:root` / `:root.light` token blocks and `applyTheme` (`app.js:267`).
- "page refresh each several seconds and blink ... for a second": holds as a render pattern, with several candidate sources (Section 2, Purpose B). Which one is the person's cause is unverified: no timer was found that targets Analytics on a several-second period. The sources with a several-second cadence are `workspace:analytics` progress steps during a fetch (each CLI window takes seconds) and `workspace:changed` bursts during a sync (up to 3 reads/s).
- "investigate, specify and fix": no statement about existing code to check.

### Consumers of Changed Contracts

Shared things the task could change, with their consumers found by searching for the name:
- `.ws-an-dtabs` / `.ws-tabs`: used only at `view-analytics-session.js:340` (`.ws-tabs`: also `view-analytics.js:112`, where `.ws-an-tabs` styles it). Tests reference the buttons by `data-action="analytics-session-tab"` (`ui/test/analytics-session.test.mjs:270`, `ui/test/browser/analytics-checks.mjs:234-239`), not by class.
- `.ws-an-loading`: set at `view-analytics.js:415` (App tab inner) and `:452` (body). Consumers: CSS `workspace.css:3611` only; no test or script reads it (`ui/test` search for `ws-an-loading`: none).
- `render()` (`app.js:450`): 1 caller path per trigger listed in Purpose B; analytics-controller's `render` dependency is the same function (`app.js:1464`).
- `.ws-an-drawer` animation `ws-task-drawer-in`: shared keyframes with `.ws-task-drawer` (`workspace.css:2597-2599`, `:3731`, `:3924`).
- `data.loading`, `data.app.loading`: set in `analytics-controller.js:94,111,119,125,128,294`; read in `view-analytics.js:415,452` and `view-analytics-session.js` (drawer `loading` is separate: `open.loading` at `view-analytics.js:428`).
- `store.subscribe` listener (`app.js:3514`): the single consumer of the store's `tell()`, unchanged by analytics.

### Architecture and Layers Affected

- UI view layer: `ui/workspace/view-analytics*.js` (pure HTML-string renderers).
- UI controller layer: `ui/workspace/analytics-controller.js` (state + events, injectable deps).
- UI shell and store: `ui/workspace/app.js` (`render`, timers, listeners), `ui/workspace/store.js`, `ui/workspace/changes.js`.
- Styles: `ui/workspace/workspace.css` (tokens at top, analytics block at about `:3541-3909`), `ui/codemie-tokens.css`, `ui/styles.css`.
- Native: `src-tauri/src/workspace/analytics/{mod,fetch,app,cli,store}.rs` (request-driven, emits `workspace:analytics`); `workspace/mod.rs` `emit`.

### Integration Points

- Native events: `workspace:analytics` (analytics-controller), `workspace:changed` and `connection:changed` (app.js store refresh).
- Native ops through `store.query`: `analytics_status`, `analytics_view`, `analytics_session`, `analytics_app`, `analytics_refresh`, `analytics_retry`, `analytics_report`. Each `analytics_view`/`analytics_session` runs the `codemie analytics view` CLI.
- Contract fixtures: `ui/test/fixtures/contract/analytics-*.json` (read by UI tests and the browser mock).

### Patterns and Conventions

- Views are `(ui, data) => html string`; actions are `data-action` + `data-value` routed by `app.js:2179`.
- Controller deps are injected so `node:test` can drive them (`analytics-controller.js:38`).
- Response-shape changes need regenerated contract fixtures (AGENTS.md rule). The two items in scope change no response shape.

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md`, `development/development-practices.md`, `testing/testing-patterns.md`, `quality-gates.md` exist. The architecture guide has no section on theming or on the Analytics page's render path.
- `docs/superpowers/specs/2026-11-19-analytics-design.md:98` describes the drawer's three tabs; `docs/superpowers/2026-11-20-analytics-rulings.md` (untracked) holds rulings. Neither mentions loading or dimming, refresh cadence or drawer tab styling (searched `dim|opacity|flicker|blink|loading|dark`).

### Architectural Decisions
- None found for dark-theme rules or render-throttling on Analytics.

### Derived Conventions
- See "Decisions Already in the Code".

---

## 4. Testing Landscape

### Existing Coverage
- `ui/test/analytics-controller.test.mjs`: controller state, reload, fetch events, drawer open/close.
- `ui/test/analytics-view.test.mjs`, `analytics-app.test.mjs`, `analytics-session.test.mjs`, `analytics-model.test.mjs`: renderers and model; the session test asserts the tab markup (`:270`).
- `ui/test/browser/analytics-checks.mjs` (Playwright, mocked native bridge, hand-run): runs dark and light at 1000/1440/1680 px with screenshots (A1-A10), including the drawer tabs (`:230-239`) and A4 Refresh with three progress events. It takes screenshots and checks overlap, but no check asserts computed colours of the tab buttons or counts renders.
- Rust: `src-tauri/src/workspace/analytics/tests.rs` (fetch plan, events, status), with `FakeAnalyticsCli`.

### Testing Framework and Patterns
- `node --test ui/test/*.test.mjs` (`npm test`); browser run `WORKSPACE_E2E_ONLY=analytics PLAYWRIGHT_CORE=... node ui/test/browser/workspace-e2e.mjs` (outside the sandbox); `cargo test` from `src-tauri/`. The `live_` tests are run by hand (and `cargo test live_` is not to be run per project notes).

### Coverage Gaps
- No test reads computed styles of analytics buttons; the dark-theme gap was not caught by A8 screenshots.
- No test counts `render()` calls or asserts the dim/animation behaviour. Codegraph reports `analyticsCharts` (`view-analytics.js:458`) with no covering unit test.

---

## 5. Configuration and Environment

### Environment Variables
- `CODEMIE_WORKSPACE_TEST_DIR` (by-eye runs), `WORKSPACE_E2E_ONLY`, `PLAYWRIGHT_CORE` (browser run). None governs theme or polling.

### Configuration Files
- Theme: workspace setting `settings.theme` (`system|light|dark`) in the workspace snapshot, set by `mutate('settings_update', {theme})` (`app.js:3615`) and the Settings theme choice (`view-settings.js:279`). Sync cadence `settings.syncEveryMin` (`workspace/mod.rs` test at `:3063`).
- Analytics staleness: constants in `ui/workspace/analytics-model.js` (`STALE_MS`, `SESSIONS_PAGE`). Native fetch plan constants in `analytics/fetch.rs`.
- Preferences persisted in localStorage by `savePrefs` (`analytics-controller.js:59`).

### Feature Flags and Deployment Concerns
- None for Analytics. The CLI needs `codemie analytics view` support (`cli_supports_view`, `analytics/mod.rs:169`); otherwise the page shows `needs_cli`.

---

## 6. Risk Indicators

- `.ws-tabs` is a class with no rule (`view-analytics-session.js:340`, `view-analytics.js:112`); the drawer tabs depend on a parent-scoped selector that does not exist for `.ws-an-dtabs`. Same pattern (parent-scoped button styling, no global dark default) may exist in other pages' classless buttons; only the analytics views were audited.
- No `color-scheme` at `:root`: any unstyled native control (button, `<select>`, scrollbar, search input) renders in light system chrome in dark theme (`workspace.css`, `ui/*.css`).
- Full innerHTML re-render on every `store.subscribe` tell, minute tick, focus, and CLI-status event (`app.js:450-569`); with the session drawer open, each one replays `ws-task-drawer-in` (`workspace.css:3731`).
- `loadView()` dims the body and redraws twice per cycle (`analytics-controller.js:92-113`); `progressed()` calls `reload()` on every new `done` step (`:209-224`), so a multi-window fetch repeats the dim/clear cycle at the pace of the CLI windows.
- Each `analytics_view` and `analytics_session` call spawns a CLI process (`cli.rs:279`); duration of the dim equals the process time, not measured here.
- `store.refresh` / `tell()` redraw even when the delta is empty (`store.js:111-114`); a sync round can produce about 3 redraws/s of the Analytics page.
- The cause the person sees ("each several seconds") is unverified by running the app; the candidate sources are listed in Section 2. A by-eye run needs a debug .app (project memory: Connect by-eye testing) and was not done.
- Speculative: a fix to the drawer tab styling is CSS-only, and a fix to the blink touches the render path that all pages share (`app.js:450`) or the analytics controller (`analytics-controller.js`), where `ui/test/analytics-controller.test.mjs` pins the redraw sequence.
- Speculative: browser checks A8 and A10 take screenshots for review; a computed-style or render-count assertion would be new test code.
- An existing mechanism for the same purpose that a task statement keeps in place: the dim-and-redraw loading state (`.ws-an-loading`, see "Decisions Already in the Code") and the full-page re-render on store events, both unchanged by the task's wording.

---

## 7. Summary for Complexity Assessment

Two UI-only problems, no native response shape or contract fixture involved. The dark-theme defect is localised to the session drawer's tab bar: `.ws-an-dtabs` (`view-analytics-session.js:340`, `workspace.css:3749-3750`) has no background, border or colour rules, `.ws-tabs` has none anywhere, and no global `color-scheme` exists, so the buttons paint with the browser default face. The rest of the analytics views' buttons are styled through parent-scoped classes; no other analytics button without an element rule was found. Theme tokens are `:root` (dark) and `:root.light` in `workspace.css`.

The blink has no single timer behind it. The Analytics page redraws through the app-wide full-page innerHTML `render()` and is reached from the store (`workspace:changed` bursts at up to 3 reads/s, window focus, a minute tick, update-item changes) and from the analytics controller (`open`, `loadView`, `loadApp`, `progressed` on each fetch step). `loadView()` toggles `.ws-an-loading` (opacity .45) around a CLI-process read, and any render with the session drawer open replays its slide-in animation. Which of these the person sees was not reproduced; it needs a by-eye run.

Layers: CSS, the view modules, the analytics controller, and possibly the shared render path in `app.js` and `store.js`. Test posture: unit tests cover the controller and renderers, and the hand-run Playwright suite covers both themes with screenshots, with no computed-style or render-count checks. Risk factors: the shared `render()` path serves every page; the unverified cause of the blink; the dark-theme pattern (scoped button rules, no global `color-scheme`) may exist outside Analytics.

---

## 8. External References

None named by the task. The screenshot was given as a description only; no file path was supplied, so it was not opened.
