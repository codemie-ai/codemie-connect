# Analytics dark-theme tabs and the periodic blink: implementation plan

Spec: `spec.md` (AC1-AC8, Verification order). Analysis: `technical-analysis.md`. UI only: no Rust, no contract fixture.
Commit per task using the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`). Stage only the files a task names: never `.codemie/codemie-cli.config.json`, `assets/macos/speech*` or `docs/superpowers/2026-11-20-analytics-rulings.md`. Never run `cargo test live_`.
Unit tests: `node --test ui/test/<file>` from the repo root. Browser run (outside the sandbox): `WORKSPACE_E2E_ONLY=analytics PLAYWRIGHT_CORE=... node ui/test/browser/workspace-e2e.mjs`.
Out of scope (spec non-goals): `render()` in `app.js`, `store.js` `tell()`, empty-delta redraw skip, fewer CLI reads, native code.

## Task 1: Baseline by-eye run before any code change

Files: none (notes only, not committed).
Test-first: no — observation only; it decides whether the blink has a cause outside this change.

- Build the debug .app per `.ai-run/guides/testing/testing-patterns.md`, start it with `CODEMIE_WORKSPACE_TEST_DIR` and a seeded example, open Analytics.
- Watch the blink twice and note each: (a) with a fetch running (Refresh, or first open on stale data), (b) with the fetch idle. Also note whether the drawer slides in again on each blink when a session is open, and the look of the drawer tabs in dark theme.
- Keep the notes for the handoff and for Task 6.

## Task 2: Drawer tabs and root `color-scheme` (AC1, AC2)

Files: `ui/workspace/workspace.css`, `ui/test/browser/analytics-checks.mjs`.
Test-first: yes — extend check A8 (`analytics-checks.mjs:234-239`, after the tab clicks) to assert that `getComputedStyle(document.documentElement).colorScheme` equals the theme, that a resting `[data-action="analytics-session-tab"]` has a transparent background, and that the selected tab's `::after` background resolves to `--ws-accent`; it fails today because the buttons paint the browser face.

- Add `color-scheme:dark` to the `:root{` block (`workspace.css:6`) and `color-scheme:light` to `:root.light{` (`:65`). Leave the per-element rules (`:287`, `:1849`, `:2562`, `:3052`) alone.
- Replace `.ws-an-dtabs button{...}` (`:3750`) with an underline tab modelled on `.ws-dock-tab` (`:827-831`): `border:0`, `background:none`, `color:var(--ws-muted)`, `cursor:pointer`, keep the existing `font-size:13px;padding:8px 8px 10px`; `:hover` raises colour to `--ws-text`; `[aria-selected=true]` sets `--ws-text` and a 2px `--ws-accent` underline via `::after`; `:focus-visible` outline `--ws-focus`. Tokens only, no `.light` rule.

## Task 3: Background reloads do not dim (AC3, AC4, AC6, AC8)

Files: `ui/workspace/analytics-controller.js`, `ui/test/analytics-controller.test.mjs`.
Test-first: yes — five tests in `analytics-controller.test.mjs` using `harness()` with a gated `analytics_view` answer (a function returning a pending promise): (1) a background step with a summary on screen leaves `ctl.data.loading` false; (2) a filter change while a background read is in flight ends with `loading` false and the new answer shown; (3) a background step during an asked-for read keeps `loading` true until the background read lands, then false; (4) an asked-for `reload()` folded into a background pass makes the next pass asked-for (dims); (5) a failing background read keeps `ctl.data.summary` and leaves `data.error` empty, while a `needs_cli` answer still sets the status. They fail today: there is no `background` option.

- `loadView(opts)` (`analytics-controller.js:92-113`): add `{background = false} = {}`. When background: do not set `data.loading`, clear the error, or redraw before the read; on a current failed read keep `data.summary`, set no `data.error`, still apply `needs_cli`. Every current read still ends with `data.loading = false` and a redraw, background or not. Asked-for behaviour is unchanged (including the `summary = null` error branch).
- `reload({background = false} = {})` (`:134-156`): keep a flag for the next pass that an asked-for ask folded in (`again = true` plus the flag ORed, not overwritten); each pass calls `loadView({background})` with the first pass's option, later passes asked-for if any folded ask was asked-for.
- `progressed()` (`:219`, `:224`): both `reload()` calls become `reload({background: true})`. Nothing else changes: `open`, filters, range, mode, `loadApp` stay asked-for; Refresh and Retry keep the progress line and the toast.

## Task 4: The drawer slides in only when opened (AC5)

Files: `ui/workspace/workspace.css`, `ui/workspace/view-analytics-session.js`, `ui/workspace/view-analytics.js`, `ui/workspace/analytics-controller.js`, `ui/test/analytics-session.test.mjs`, `ui/test/analytics-controller.test.mjs`.
Test-first: yes — session test: `sessionDrawer(detail, {enter: true})` output contains the `ws-an-drawer-in` class on the `<aside>`, and without `enter` it does not (also for the loading and error shells); controller test: `openSession` sets `ui().drawer.enter`, the first `viewData()` after it reports `enter` true and clears it, later `viewData()` calls report false (reloads, tab changes), and opening a second session while one is open sets it again. They fail today: no such flag or class exists.

- `workspace.css:3731`: drop `animation:ws-task-drawer-in .18s ease` from `.ws-an-drawer`; add `.ws-an-drawer-in{animation:ws-task-drawer-in .18s ease}` directly after it, a single class so it has the same specificity as the reduced-motion rule. Change `:3864` to target `.ws-an-drawer-in{animation:none}` (keep `.ws-an-chev` part). Keyframes stay shared with `.ws-task-drawer`.
- `view-analytics-session.js:97-99` `shell(head, body, enter)` adds the modifier class; its three callers in `sessionDrawer` (`:330-343`) pass `ui.enter`. `view-analytics.js:422-429` `drawerOf` passes `enter: data.enter`.
- Controller: `openSession` (`:230`) builds `ui().drawer` with `enter: true`. `render()` returns nothing whether it drew or not, so the flag is consumed where a draw reads the page data: `viewData()` (`:392`) returns `enter` from `ui().drawer?.enter` and clears it, so a render skipped for a layout drag or recovery (`app.js:451-455`) never reaches it and keeps the flag. `app.js` is not edited.

## Task 5: Browser check for a fetch with the drawer open (AC7)

Files: `ui/test/browser/workspace-e2e.mjs` (mock `analytics_view`, `:178`), `ui/test/browser/analytics-checks.mjs`.
Test-first: no — a hand-run check over behaviour Tasks 3 and 4 already unit-test; prove it bites by running it once with `background: true` removed from `progressed()`.

- Mock: let `analytics_view` wait `analytics.viewDelayMs` (the mock already awaits async ops, `workspace-e2e.mjs:1675`) so each read outlasts a frame; pass about 250 ms from `analyticsChecks`'s `answers()` for this check only (steps are 350 ms apart, `:174`).
- New check A11 per theme: open Sessions, open a session, click Refresh, and sample every ~50 ms until the fetch ends: `getComputedStyle(.ws-an-body).opacity` stays `1`, and `document.getAnimations()` holds no animation on `.ws-an-drawer` after the first 400 ms. A filter change still reaches opacity below 1 while its read is pending (AC4).
- With `page.emulateMedia({reducedMotion:'reduce'})`, a freshly opened drawer's computed `animation-name` is `none`.

## Task 6: By-eye run after the change, both themes

Files: none.
Test-first: no — observation; the spec's Verification order steps 2-4.

- In the debug .app repeat Task 1's two observations (fetch running, fetch idle) in dark and light theme, with the drawer open and closed; confirm the drawer tabs look right in both themes.
- Look at Settings (a scrollbar and a select) and the meeting popup (`ui/meeting-alert.html`) in both themes for the root `color-scheme` side effects (scrollbar width, select popup, plugin frames unchanged).
- If the blink persists with the fetch idle, do not touch `render()` or `store.js`: report it in the handoff as the follow-up "skip store redraws with an empty delta" (`store.js` `tell()`, subscribe guard `app.js:3514-3539`) for the requester to decide.
