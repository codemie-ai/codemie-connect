# Workflow editor: wide panel with a step rail — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the 720px workflow editor dialog with a near-full-window panel: a step rail, one selected step's form, More options, a single sending setting, an all-problems pre-check that is never stricter than the core, and Save and run. UI only.

**Architecture:** The panel is a `.ws-modal` dialog sharing one close/submit helper with `openModal`. One `editorLayout(draft, ctx)` decides steps, fields and More options; unselected steps stay `hidden` in the form, so FormData and records don't change. `editorProblems` checks the record `toAutomation` produces and names record paths. A parity fixture written by Rust proves it.

**Tech Stack:** Vanilla ES modules (HTML-string views), `node:test`, Playwright browser checks, Rust `cargo test` contract fixtures.

**Spec:** `docs/superpowers/tasks/2026-12-22-workflow-editor-ux/spec.md` (with AC1–AC19 in `story.md`). Mockup: `docs/stories/2026-12-22-workflow-editor-ux/mockup.html`. Wording, placeholders and sending details are as the mockup draws them.

Abbreviations: `VA` = `ui/workspace/view-automations.js`, `AC` = `ui/workspace/automations-controller.js`, `CSS` = `ui/workspace/workspace.css`.

Commit per task using the repository's existing convention. UI tests: `node --test ui/test/<file>`. Rust: `cd src-tauri && cargo test <name>`. Regenerate fixtures: `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`, then commit the JSON.

## Global Constraints

- Rust non-test code, stored records and core messages stay unchanged (NG1). Core refusal text is shown exactly as sent, "automation" included.
- `openModal` markup and behaviour stay unchanged (S2).
- Editor-authored messages say "workflow", one plain sentence each. Examples: "Give this Done stage a name." under the field, "Name stage 4 (Done)" in the rail.
- The light `--ws-faint` becomes `#6B6B6B`. That is the only change outside the editor (AC14, NG2).
- Problem shape: `{ field: string /* record path as the core names it */, message: string, target?: string /* editor id, finer than field */, source: 'editor' | 'core' }`.
- `auto-*` ids and `automation-*` actions stay the error-target and dispatch contract.

## Review Focus

1. A redraw hides the selected step (kind change, remove step, Build). The nearest shown step must be selected and `lastProblem` reset. Test in Task 5.
2. Typing in a field after a failed Save. The caret, IME and undo must survive because only the patch path runs. Test in Task 7 (a browser check that the caret position is unchanged).
3. Pressing Save and Save and run together, or pressing Enter during a save, must not create two records. Test in Task 1 (both commit buttons disabled).
4. A core refusal on a field that is not shown. It must get a footer line and count. Test in Task 7.
5. Clicking inside More options, for example adding a pattern row, must not fold it. Test in Task 8.

---

### Task 1: Shared dialog wiring helper

**Files:**
- Modify: `ui/workspace/ui.js:161-225`
- Test: `ui/test/ui-dialog.test.mjs` (Create)

**Interfaces:** Produces `wireDialog(dialog, { onSubmit, onClose, beforeClose?, validate = true, guard = false, commitSelector = '[type=submit]' }) -> void`. It owns close buttons (`[data-modal-close]`), `cancel` (Escape), backdrop mousedown, `beforeClose`, `close` cleanup with `closeHook`, and submit. While a submit is in flight, every `commitSelector` button is disabled and further submits are ignored. `validate:false` skips `checkValidity`. `openModal` calls it with its current options.

- [ ] Write `ui-dialog.test.mjs` over a fake dialog/form (an `addEventListener` registry, `querySelectorAll`). Assert: (a) a second submit while the first `onSubmit` promise is pending does not call `onSubmit`, and both commit buttons are `disabled`; (b) `beforeClose` returning false vetoes the Escape, Close and backdrop paths; (c) `validate:false` calls `onSubmit` with an invalid control present.
- [ ] Run it. It fails: `wireDialog` is not exported.
- [ ] Extract the helper from `openModal` (`ui.js:172-219`) and make `openModal` call it. Run the test and the existing suites. They pass.

Test-first: yes — `ui-dialog.test.mjs` fails because `wireDialog` is missing, then because a pending submit lets a second one through.

### Task 2: Rust parity fixture for the pre-check

**Files:**
- Modify: `src-tauri/src/workspace/automations/rules.rs` (tests module only, beside `contract_fixtures_match_the_briefing_shape` at :3874)
- Create: `ui/test/fixtures/contract/editor-precheck-cases.json` (generated)

**Interfaces:** Produces the fixture `[{ rule: string, record: object, accepted: bool, field: string|null }]`. Model it on `contract_fixtures_hold_the_twin_rule_cases` (`twin/rules.rs:786-1024`) and `plugins/testkit.rs:59 contract_fixture`.

- [ ] Add `contract_fixtures_hold_the_editor_precheck_cases`. Start from one valid base record per trigger kind (mail, chat, channel, schedule, meeting, plus Track and Briefing). For every pre-check rule, make a pair: one record at the rule's edge that the core accepts, and one just past it that the core refuses. Each refused record has exactly one defect. Run each record through the save path at `engine.rs:1235-1239` (deserialise, `normalize()`, `validate()`). Assert each verdict, and on refusal assert the core's `field` equals the expected one. Then write the fixture.
- [ ] The pre-check rule set covers the core rules whose inputs come only from the form:
  - `name` (rules.rs:1394), `prompt` required and ≤4,000 (:1404, :1410)
  - `days`, `time`, `everyMins` 15–720, `windowEnd` (:1431-1478)
  - `senders` (:1500-1538), `channels` (:1549), `trigger.channelPatterns[i].teams/text` (:1556, :1563), `keywords` (:1570)
  - `unansweredMins` 5–720 (:1579), `beforeMins` 1–240 (:1587)
  - `trigger.patterns` count and text (:1617, :1626)
  - `meaning.description/examples` (:1271, :1282)
  - `briefing.sections` count, title and source (:1306, :1328, :1335)
  - `outcomes[i].addTask` needs Track (:1736)
  - `checks` ≤3 (:1763), `libraryChecks[i].set` (:1804)
  - `read` days (:1864, :1870), folders ≤20 (:1881), chats and channels ≤20 (:1892), the cap 0.01–100 (~:1928)
  - `track.*` in `tracked.rs:796-853`: stages 2–8, needs-you plus done, names 1–40, closing phrases, our side, `limitMins` 15–2400

  Left out: rules the editor cannot reach. These are enum tokens its selects never produce (:1417, :1695, :1833), ids it generates (:1321, :1689, tracked :819), list membership (:1902, :1915), and applicability that `toAutomation` drops or the UI disables (:1261, :1300, :1611, :1637, :1645, :1661, :1668, :1681). The core-refusal path (Task 7) still catches these. If one of them turns out to be reachable from the form, move it into the set.
- [ ] Run `cargo test contract_fixtures_hold_the_editor_precheck_cases`. It fails because the fixture is missing. Regenerate it, and the test passes.

Test-first: yes — the new Rust test fails on the missing fixture and on any case whose verdict or field differs from the expected one.

### Task 3: `editorProblems` and the parity test

**Files:**
- Create: `ui/workspace/automation-problems.js`
- Modify: `VA:1861-1932` (`toAutomation`: move the Chats digest check at :1931 out of it; export `whole` and the cap parse for reuse)
- Test: `ui/test/editor-problems.test.mjs` (Create), `ui/test/automations.test.mjs` (adjust the chats-digest throw test)

**Interfaces:**
- Produces `editorProblems(record, { conversion = [], templateId } = {}) -> Problem[]`. One problem per failed Task 2 rule, `source:'editor'`, with `target` set when finer than `field` (for example a stage index). The Chats digest "Choose at least one Teams chat to summarize." rule runs when `templateId === 'chats-digest'`.
- Produces `conversionProblems(draft) -> Problem[]`. It covers the not-a-number and reply-and-post-both-set checks and collects them through the same helpers without throwing.
- Produces `draftProblems(draft) -> Problem[]`. When `conversionProblems` returns problems, it returns only those, because there is no record. Otherwise it returns `editorProblems(toAutomation(draft), { conversion: [], templateId: draft.templateId })`.

- [ ] Write `editor-problems.test.mjs`. It loads `editor-precheck-cases.json`. For each case, an accepted record yields `[]` and a refused one yields exactly one problem whose `field` equals the case's `field`. Add a case for the chats-digest editor-only rule and one for each conversion problem.
- [ ] Run it. It fails: the module is missing.
- [ ] Implement it. Run this test and `automations.test.mjs`. They pass.

Test-first: yes — each fixture case fails until its rule exists with the core's field and exact edge.

### Task 4: `editorLayout` as the single layout source

**Files:**
- Modify: `VA:2050-2084` (`fieldShown`), `VA:2921-3116` (`automationEditor` step order and presence, :2934-2943, :3104-3113)
- Test: `ui/test/automations.test.mjs`

**Interfaces:**
- Produces `editorLayout(draft, ctx) -> [{ key, shown: bool, fields: string[] /* editor ids */, more: string[] /* editor ids under More options */ }]`, in the order when → match → read → check → decide → outcomes → briefing → track → do.
- Produces `problemStep(problem, layout) -> key | 'name' | null`, through `fieldId`.
- `fieldShown(draft, id, ai)` becomes "some shown step lists `id`".

- [ ] Write failing tests. Instructions (`auto-prompt`) belong to `decide` when there are outcomes and to `do` otherwise. `auto-unanswered` is shown only where `fieldShown` shows it today. Profile, model, own hours, catch-up, relevance, patterns and meaning are listed in `more`. `problemStep({field:'track.stages'})` returns `'track'`. Every `WORKFLOW_TEMPLATES` entry (14) gets the same `fieldShown` answers as before for its fields. Snapshot the current answers in the test before the change.
- [ ] Implement it. `automationEditor` iterates `editorLayout`. Run the tests. They pass.

Test-first: yes — `editorLayout is not a function`, then the field-to-step assertions.

### Task 5: Panel shell, rail and selected step

**Files:**
- Modify: `ui/workspace/ui.js` (add `openPanel`), `AC:317-350` (`newEditorState`, `refreshEditor`), `AC:483-531` (`openEditor`), `AC:1142-1147` (`handle`), `VA:2599`, `VA:2694-2810` (summaries become rail titles), `VA:2726-2733` (`stepCard`), `VA:2898-3116`
- Test: `ui/test/automations.test.mjs`, `ui/test/automations-controller.test.mjs`, `ui/test/browser/workflow-editor-checks.mjs` (Create; imported and run from `ui/test/browser/workspace-e2e.mjs` the way `automationsV2Checks` is), `ui/test/browser/workspace-e2e.mjs:3400-3570`, `ui/test/browser/automations-v2-checks.mjs`

**Interfaces:**
- Produces `openPanel({ name, body, footer, workspaceId, onSubmit, beforeClose }) -> dialog`, a `<dialog class="ws-modal ws-auto-panel">` built on `wireDialog(..., { validate:false, commitSelector:'[data-commit]' })`. Its structure:
  - header: the name field `auto-name`
  - `.ws-auto-rail` (`role="listbox"`, `aria-label="Steps"`): Describe the flow, then one option per shown step, then Add step
  - `.ws-auto-pane`: the selected step, then Previous / Next
  - sticky `.ws-auto-footer`
- `editorState` gains `selected, openMore:Set, lastProblem, saveAttempted, railTop, paneTop, problems:[], core:[], saving, snapshot`.
- Produces `stepTitle(key, draft) -> { text, placeholder? }`, for example "When: an Outlook mail arrives from a sender". A missing value renders as `<span class="ws-auto-ph">no sender yet</span>`.
- Rail actions: `automation-select-step` (`data-step`), `automation-step-prev` / `automation-step-next`. ArrowUp and ArrowDown on the rail move between steps (AC18).

- [ ] Rewrite the markup-coupled assertions (analysis §2 Consumers). Steps become `<section class="ws-auto-step" data-step id="auto-step-<key>">`. Only the selected one lacks `hidden`. The rail lists titles with step numbers. Add failing tests:
  - AC1: Describe first, first step selected, name in the header
  - AC2: selecting keeps the other steps' values in FormData
  - S3: `refreshEditor` restores `selected`, `openMore`, rail and pane scroll, focus and caret, and falls back to the nearest shown step when the selected one is hidden
  - AC19: the `data-unresolved` mark on rail items
  - AC16: extend the round-trips at `automations.test.mjs:1292` to all 14 templates through the new markup
- [ ] Remove the `.ws-auto-step` branch in `handle` (`AC:1144-1147`), because steps are no longer `<details>`.
- [ ] In `workflow-editor-checks.mjs`, add the S3 check: Build, Help me write, add or remove a step, outcome, stage or section, and a kind change each keep the selection, rail scroll and caret.
- [ ] Implement it. Run both unit files. They pass.

Test-first: yes — `automations.test.mjs` fails because there is no rail and the first step is not selected, and the controller test fails on the selection fallback after a kind change.

### Task 6: Discard guard

**Files:**
- Modify: `AC:483-531` (`openEditor` passes `beforeClose`)
- Test: `ui/test/automations-controller.test.mjs`, `ui/test/browser/workflow-editor-checks.mjs`

**Interfaces:** Consumes `openPanel`'s `beforeClose` and `editorState.snapshot = JSON.stringify(editorDraft(form))`, taken right after the first render. `beforeClose` confirms via `confirmModal` when the draft differs or `editorState.busy` is set.

- [ ] Write a failing controller test. An unchanged draft closes without asking. A changed draft, or a busy one, calls `confirmModal`, and declining it keeps the editor open. Add S4 browser checks for Cancel, Close, Escape and backdrop, one each.
- [ ] Implement it. Run the tests. They pass.

Test-first: yes — a changed draft closes without `confirmModal` being called.

### Task 7: Problems UI: save gate, badges, footer, jump, typing patch

**Files:**
- Modify: `AC:274-292` (`save`), `AC:505-513` (`onSubmit` jump), `ui/workspace/app.js:2991-3009` (route `input` inside `#automation-editor` to the controller's `onEditorInput`), `VA:2087` (`errorTarget` returns a Problem), `VA:2137-2142` (`invalid`, `errorText` take the list, add "Required")
- Test: `ui/test/automations.test.mjs`, `ui/test/automations-controller.test.mjs`, `ui/test/browser/workflow-editor-checks.mjs`

**Interfaces:**
- Consumes `draftProblems`, `editorLayout` and `problemStep`.
- Produces `onEditorInput(form)`. It recomputes problems when `saveAttempted` is set, drops each `core` problem whose field was edited, and patches only rail titles, rail badges, the footer count, the "Fix <n> problems to save" note, and the `.ws-field-error`/`aria-invalid` nodes. It never touches the focused control.
- Produces `nextProblem()`, bound to the `automation-next-problem` action. It starts from `lastProblem` and wraps after the last problem.

- [ ] Write failing tests:
  - AC7: before a Save, no problem shows. After a failed Save, every problem shows inline with "Required", rail badges carry counts and the first problem's subtitle, the footer reads "<n> problems to fix" plus the note, and there is no top banner. A missing name counts in the footer but has no rail badge.
  - AC8: next-problem order and wrap. Picking a marked rail step focuses its first problem.
  - AC9: a core refusal after the pre-check passes is added with `source:'core'` and its text as sent, is counted, and does not block the next Save.
  - AC9 (unmapped): a core refusal that maps to no shown field gets a footer line and counts.
  - AC10: fixing a field updates its message and both counts with no Save.
  - Browser check: typing after a failed Save keeps the caret.
- [ ] Implement it. Run the tests. They pass.

Test-first: yes — after a failed Save with two empty required fields, the render shows one error instead of two badges and the "2 problems to fix" footer.

### Task 8: More options, model label, sending setting

**Files:**
- Modify: `VA:2108-2135` (`aiSection`), `VA:2688` (own-hours area), `VA:2326-2351` (pattern, relevance and meaning rows), `VA:2866-2896` (`outcomeActions`), `VA:3109` (outcomes summary), `AC:1142-1147` (`handle`)
- Test: `ui/test/automations.test.mjs`, `ui/test/automations-controller.test.mjs`

**Interfaces:**
- More options is `<details class="ws-auto-more" data-more="<step>">` with "More options · <n> set". Its open state is kept in `editorState.openMore`, and `handle` must not fold it.
- Produces `sendingSetting(draft, ctx) -> { value: 'ask_approval' | 'auto_confident' | 'mixed', autoBlocked?: reason }`. Approval outcomes are left out of the Mixed calculation.
- Action `automation-sending` writes every outcome that sends, through its existing `auto-outcome-<i>-send` input, and those inputs now sit in each outcome's More options. A new outcome takes the setting's value, or Ask me first when the setting is Mixed. Ticking "Approves a request" sets that outcome to Ask me first.

- [ ] Write failing tests:
  - AC4: More options is closed with a set count, and the essential fields come first. A click inside it, such as adding a pattern row, leaves it open.
  - AC5: "Same as default (<model>)", or "Same as default (<profile>)" when the model is not known. "Model of the default route" never appears.
  - AC6: Mixed reads "Mixed: set per outcome" and cannot be picked. Picking an option applies to every outcome that sends. A blocked "Send automatically" shows off with its reason. Saving keeps each outcome's `sendMode` exactly. The outcomes summary no longer appends "Ask me".
  - Update the pinned labels at `automations.test.mjs:296, 1370, 1644, 2311`.
- [ ] Implement it. Run the tests. They pass.

Test-first: yes — no `.ws-auto-more` is rendered, and "Model of the default route" is still present.

### Task 9: Save and run

**Files:**
- Modify: `AC:236-243` (`runNow`), `AC:274-292` (`save`), `AC:483-531` (footer button `data-commit data-action="automation-save-run"`)
- Test: `ui/test/automations-controller.test.mjs`

**Interfaces:**
- Produces `runGate(rec) -> Promise<{ ok: true } | { ok: false, reason }>`, the `claudeReadyFor`/`ensureClaudeChoice` part.
- Produces `startRun(rec) -> Promise<void>`, the `automation_run_now` mutate and its toast.
- `runNow(id)` becomes `runGate` plus `startRun`, and its behaviour is unchanged (NG4).
- The button shows only while `!tracksOnly(toAutomation(draft))`. If the draft does not convert, it is shown.

- [ ] Write failing tests for this order: problems listed, then `runGate(toAutomation(draft))`, then save, then run only when the gate passed and `!tracksOnly(saved)`. A cancelled choice toasts "Saved. Not run: you cancelled the choice of Claude.", and an `automation_run_now` refusal toasts "Saved. Not run: <its message>". A failed save keeps the editor open. A track-only draft has no button. The existing list Run now tests stay unchanged.
- [ ] Implement it. Run the tests. They pass.

Test-first: yes — the `automation-save-run` action is unhandled.

### Task 10: Layout, type and contrast fixes

**Files:**
- Modify: `CSS:76-90` (light `--ws-faint: #6B6B6B`), `CSS:121-122, 276-296, 410-425, 1638-1702` (panel, rail, pane, footer, `.ws-auto-stage` one-line grid, Help in label row), `VA:2668-2718` (stage and section rows), `VA:2833` (`helpBlock` moves into the label row), `VA:3085-3088` (Add step: icon only, text "Add step"), `VA:2688` (own-hours hint follows the switch)
- Test: `ui/test/automations.test.mjs`, `ui/test/browser/workflow-editor-checks.mjs`

**Interfaces:** Inside `.ws-auto-panel`, labels, help text and titles keep `--font-ui`. Text boxes use `--font-sans`, as they do on other screens (AC15). Nothing else changes outside the editor except `--ws-faint`.

- [ ] Write failing unit tests:
  - AC13: Add step markup contains exactly one plus. "✦ Help me write" sits inside the instructions `<label>` row. With own hours on, the "Off: the workspace hours…" hint is absent.
  - AC14: a test reads `workspace.css` and asserts the light `--ws-faint` is `#6B6B6B`.
  - Update `automations.test.mjs:1517, 1562` for "Add step".
- [ ] Add browser checks:
  - S1: all 14 templates in both themes at the narrowest width, with no overflow and no console error
  - AC12: stage and section rows stay on one line (same `offsetTop` for name, kind, up, down, delete)
  - AC18: rail arrows, More options and the footer are reachable by keyboard with visible focus
- [ ] Implement it. Run the unit tests. They pass.

Test-first: yes — the Add step markup has two plus signs and `--ws-faint` is `#999999`.

---

## Negative-constraint pass

| Constraint (spec) | Honored by | Violated by |
|---|---|---|
| No core change to storing, checking, running or messages (NG1) | T2 touches only the `#[cfg(test)]` module | none |
| Core text shown as sent, no client rewording | T7 | none |
| `openModal` markup unchanged (S2) | T1 extracts wiring only | none |
| No typeface or look change on other screens except the hint colour (NG2) | T10 scopes to `.ws-auto-panel` | none |
| No new step types, outcomes or templates (NG3) | all | none |
| List Run now unchanged (NG4) | T9 split keeps behaviour, existing tests kept | none |
| Build behaviour unchanged (NG5); `toAutomation` keeps only conversion checks | T3 (only the chats-digest check moves, per spec Design 4) | none |
| No stored flow-level send field; Mixed not pickable | T8 | none |
| Unselected steps not removed from the DOM | T5 | none |
| No per-keystroke `refreshEditor` | T7 patch path | none |
| No top error banner | T7 | none |
| Problems not flagged before a Save attempt (except core refusals) | T7 | none |
| Core refusals never block Save | T7 | none |
| Pre-check never stricter than the core (single named exception) | T2, T3 | none |
| "Model of the default route" never shown | T8 | none |
| Save and run not offered for track-only | T9 | none |
| No auto-close without asking on a changed draft | T6 | none |

Plan notes from the architecture review: More options must not fold (T8 `handle`). The selected-step fallback goes in T5's `refreshEditor` and the S3 check.
