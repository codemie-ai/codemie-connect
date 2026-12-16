# Analytics page: dark-theme buttons and the periodic blink

Size M (complexity-assessment.json, 18). UI only: no native response shape, no contract fixture.

## Problem

1. In dark theme the session drawer's tabs (Trace, Tokens & cost, Tools) paint as light buttons. The tab bar `.ws-tabs.ws-an-dtabs` (`ui/workspace/view-analytics-session.js:340`) has no background, border or colour rule: `.ws-tabs` has no rule anywhere, and `.ws-an-dtabs button` sets only font size and padding (`ui/workspace/workspace.css:3749-3750`). The selected-tab styling exists only under `.ws-an-tabs button` (`workspace.css:3557-3560`). No `color-scheme` is set on the root, so any native control without an author background gets the light system face (analysis section 2, Purpose A).
2. The page dims and redraws every few seconds. Analytics has no polling of its own. During a fetch, each new `done` step on `workspace:analytics` calls `reload()` (`analytics-controller.js:209-224`). `loadView()` sets `data.loading`, redraws, runs the CLI read for seconds, then redraws (`:92-113`). With a summary on screen the body gets `.ws-an-loading` (opacity .45, `workspace.css:3611`; `view-analytics.js:452`). A first-open history read plans 31 windows, so this repeats about 31 times, which matches "each several seconds, for a second". Any render with the drawer open also replays its slide and fade-in (`workspace.css:3731`), because `render()` rebuilds the DOM. The dim and the drawer animation are code-confirmed, but the cause has not been confirmed by running the app (see Verification order and Risks).

## Goals

- Dark and light theme both apply to every Analytics control, and unstyled native controls follow the theme.
- A background reload of data already on screen does not dim or flash the page, and the drawer animates only when it opens.

## Acceptance criteria

- AC1: In dark theme the drawer tabs have a transparent resting background, muted text, no light fill. Hover raises the text colour. The selected tab (`aria-selected=true`) is marked by an underline in `--ws-accent`, as `.ws-dock-tab` does (`workspace.css:827-831`). Everything uses `--ws-*` tokens, so light theme restyles through `:root.light` with no `.light` special case.
- AC2: `:root` sets `color-scheme:dark` and `:root.light` sets `color-scheme:light` in `workspace.css`. Native selects, search inputs, scrollbars and a classless `<button>` follow the active theme.
- AC3: One rule for which AI-summary reads are background. `loadView` and `reload` take an option `background`, default false (not named `quiet`: that already means "no toast" in this file). Only the two `progressed()` calls to `reload()` (`analytics-controller.js:219,224`) pass true. Every other caller stays asked-for. Then:
  - A background read never sets `data.loading`, so a summary already on screen stays undimmed.
  - Every read that is still current clears `data.loading` at its end, background or not, so a background read that supersedes an asked-for one ends the dim.
  - In `reload()` an asked-for ask folded into a running pass keeps the next pass asked-for (the flag is ORed, not overwritten), so it keeps its dim.
  - A failed background read keeps the summary on screen and sets no error; the next asked-for read shows the error as today. A `needs_cli` answer still updates the status as today.
- AC4: A reload the user asks for (changing a filter, range, agent, project or mode) still dims the existing content until the answer lands. Where there is no summary yet, the existing loading state shows as before. `loadApp()` is unchanged: all its callers are asked-for. Refresh and Retry call `startFetch()`, not `loadView()`; their feedback is the progress line while the fetch runs and the toast when it ends, not a dim.
- AC5: The drawer's slide and fade-in plays once, when a session is opened. The animation moves from `.ws-an-drawer` (`workspace.css:3731`) to a modifier class the view emits only while `ui.drawer.enter` is true. `openSession` sets `enter`, so a second session opened while one is open replays it, as today. `enter` is cleared after the first `redraw()` that actually drew (a render skipped for a layout drag or recovery, `app.js:451-455`, does not clear it). Redraws while the drawer stays open (reloads, store events, the minute tick) do not replay it. The modifier sits above the reduced-motion rule (`workspace.css:3864`) with specificity no higher than it, or that rule targets the modifier, so `prefers-reduced-motion` stays honoured.
- AC6: Progress display, the toast at the end of a fetch, the stale-data refresh on open, "later read wins" and the folding of overlapping reloads behave as today (AC3 adds only the asked-for flag to the fold).
- AC7: Checked in both themes: the drawer tabs (computed colours of resting and selected tabs differ from the browser default), and a fetch with several progress steps and the drawer open shows no dim and no drawer replay between steps. With `prefers-reduced-motion` emulated, the opened drawer's computed `animation-name` is `none`. In the hand-run browser check (`ui/test/browser/analytics-checks.mjs`) this reads `getComputedStyle(.ws-an-body).opacity` and `document.getAnimations()` between progress events; the mocked bridge must emit progress at a pace that exposed the old dim.
- AC8: Controller tests in `ui/test/analytics-controller.test.mjs` cover: a background step with a summary on screen leaves `data.loading` false; a filter change while a background read is in flight ends with `data.loading` false and the answer shown; a background step while an asked-for read is in flight keeps the dim until the background read lands, then clears it; an asked-for ask folded into a background pass keeps its dim; a failed background read keeps the summary and sets no error.

## Verification order

1. Before the code change, run the debug app (`CODEMIE_WORKSPACE_TEST_DIR`, project guide) and watch the blink twice: with a fetch running, and with the fetch idle. Record both.
2. After the change, repeat both observations in dark and light theme.
3. If the blink persists with the fetch idle, the cause is the store-redraw path. The follow-up is "skip store redraws with an empty delta" (`store.js` `tell()` and the subscribe guard, `app.js:3514-3539`). It is a separate change, out of this one. The implementer reports the finding in the handoff and the requester decides whether to open it.
4. Because the root `color-scheme` reaches other pages and the meeting popup, also look at one non-Analytics page with a scrollbar and a select (Settings) and at the meeting popup (`ui/meeting-alert.html`, loads `workspace.css`), in both themes. The per-element `color-scheme` rules (`workspace.css:287-288, 1849-1850, 2562, 3052`) stay as they are.

## Decisions

- Underline-style drawer tabs over the pill look of `.ws-an-tabs`: the existing padding `8px 8px 10px` was written for underline tabs, and the drawer sits on `--ws-card`, where a second pill container adds noise.
- `color-scheme` on the root token blocks over a per-component fix: one rule closes the class of bug the task describes ("some buttons are light"), and `:root.light` is already the theme switch.
- Fixing the dim in the controller (background versus asked-for reloads) over changing `render()` or `store.tell()`: the dim is the cause that is confirmed in code, and the render path serves every page.
- The blink fix stays Analytics-only, and the cross-page empty-delta redraw skip is a separate follow-up if the blink persists, over bringing it into this change — user
- A `background` option, default false, over a `quiet` option or a default-background read: the name `quiet` is taken, and a false default keeps every future filter handler dimmed without remembering to ask.
- A failed background read keeps the summary on screen over blanking it as `loadView` does today: blanking is the sudden page change the task complains about.
- Keep the dim for user-asked reloads over removing it everywhere: it is the only feedback a filter change gives while the CLI runs. Refresh and Retry keep the progress line and the end-of-fetch toast as their feedback.
- Keep one reload per fetch step over reducing the reload count: the "each new step reads the stored sessions again" decision (`analytics-controller.js:207-208`) is not in question, and the visible flash is what is being removed.
- Animate the drawer on open only, with a one-shot `ui.drawer.enter` flag set by `openSession` and cleared after the first redraw that drew, over removing the animation: the slide is part of the drawer's design.
- Keep the flag per Analytics drawer over a marker in `render()` for any drawer already on screen: the marker would also fix the task drawer and Thread Inspector, but it touches every page's render path, which is out of scope. It is the follow-up if another drawer is reported to replay.
- Verify Analytics in both themes, plus Settings and the meeting popup by eye, over auditing every page's classless buttons: the task is about Analytics, and the root `color-scheme` is the only change that reaches the rest.

## Non-goals

- Changing `render()` in `app.js`, the store's `tell()`, or `workspace:changed` handling for other pages.
- Skipping store-triggered redraws whose delta is empty.
- Reducing how many CLI reads a fetch triggers, or batching progress steps.
- Restyling the page-level tabs, filters or other Analytics controls that already have dark styling.
- Auditing or restyling controls on other pages.
- Any native (Rust) change, response shape or contract fixture.

## Risks

- The blink is not reproduced by eye. If it persists after AC3 and AC5, the next suspect is store-driven full redraws (`workspace:changed` bursts during a sync, `app.js:3514-3539`), which this spec leaves out on purpose (user decision); Verification order steps 1-3 decide it.
- Charts are refilled after each render (`drawAnalyticsCharts`, `app.js:1472`) and could flash on a redraw. Not measured.
- Root `color-scheme` changes scrollbars and native selects on every page in dark theme, and may change scrollbar width. Covered by Verification order step 4. Plugin frames set their own `color-scheme:dark` (`workspace.css:1849`) and are expected to be unaffected.
- With the dim gone, each background step still spawns a CLI read (about 31 on a first-open history fetch) with no visible cue. Unchanged cost; not measured.
- Other drawers (task drawer, Thread Inspector) keep replaying on store redraws.
