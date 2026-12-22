# Technical Research

**Task**: automations workflow editor view-automations automations-controller workspace.css validation step cards
**Generated**: 2026-12-22
**Research path**: filesystem

---

## 1. Original Context

Redesign the CodeMie Connect Workflows (automations) editor as "Option A — wide panel with a step rail" (mockup: docs/stories/2026-12-22-workflow-editor-ux/mockup-options.html, #q1-a). Near-full-window panel replacing the current 720px dialog; left rail: "Describe the flow" at top, numbered steps with sentence titles ("Do: add a card on Today") and error dots, dashed "Add step" at bottom; right: the selected step's form with Previous/Next; sticky footer (problem count, Cancel, Run now, Save workflow). Sans type inside the editor; advanced options behind "More options" (Claude profile/model, own working hours, catch-up, relevance examples/patterns/meaning); model reads "Same as default (…)"; "When sending replies: Ask me first" as its own setting under outcomes; validation lists every problem at once (top summary + inline), says "workflow", marks Required fields, jumps to the field; layout fixes (Track stage / Briefing section rows inline with move/delete, Help me write in the label row, no doubled plus in "+ Add step", hints that follow their control's state, light-theme hint contrast ≥4.5:1). UI only — same behaviour and saved records, no native flow model change. Applies to all ten templates and custom flows. Usability evidence: /private/tmp/claude-501/s/137527650935/scratchpad/ux/report.md. Key files: ui/workspace/view-automations.js, ui/workspace/automations-controller.js, ui/workspace/workspace.css, ui/codemie-tokens.css, tests in ui/test/ (automations*.test.mjs, browser/workspace-e2e.mjs). Record how the editor is rendered and re-rendered today (dialog, step cards as <details>, state held by the controller, how validation errors come back from native and are mapped to fields, Describe/Help me write, Run now), what tests pin the current DOM/labels, and risks of the redesign.

---

## 2. Codebase Findings

Paths relative to the worktree root. `VA` = `ui/workspace/view-automations.js`, `AC` = `ui/workspace/automations-controller.js`, `CSS` = `ui/workspace/workspace.css`.

### Existing Implementations

**Purpose 1 — an editor surface to build/edit a workflow**
- `openModal` `ui/workspace/ui.js:161` — generic `<dialog class="ws-modal ws-modal-${size}">` with `<form novalidate>`, header (title/subtitle/close), `.ws-modal-body`, one `.ws-modal-error` line, footer (`footerExtra`, Cancel, one submit). Submit runs `onSubmit(FormData, dialog)`; `false` keeps it open; a throw shows in `.ws-modal-error`. Shared by every dialog in the app (meetings, rules, confirm, AI choice…).
- `openEditor` `AC:483-531` — loads `ai_status`, `list_checks`, pack; resets `editorState`/`editorChannels`; calls `openModal({size:'lg', submit: creating ? 'Create workflow' : 'Save changes', title 'New workflow / report' | 'Edit “name”' | 'New workflow: <template>'})`, body `<div class="ws-auto-editor" id="automation-editor">`; adds class `ws-auto-modal`; focuses `#auto-senders` when `needsSenders`. Callers: `automation-new` `AC:1154`, `automation-template` `AC:1166`, edit `AC:1211`.
- `.ws-modal-lg{width:min(720px,…)}` `CSS:415`; `.ws-auto-modal .ws-modal-body{gap:0}` `CSS:1639`.

**Purpose 2 — show the flow as steps and navigate them**
- `automationEditor(draft, ctx)` `VA:2921-3116` — returns hidden inputs, `describeBox`, `<fieldset class="ws-auto-pipeline" id="auto-pipeline">` (disabled + `aria-busy` while Build/Help runs), Name field, `.ws-auto-steps` with `step()` per key in order when → match → read → check → decide → outcomes → briefing → track → addStep → do (`VA:3105-3113`).
- `stepCard` `VA:2726-2733` — `<details class="ws-auto-step" id="auto-step-<key>" data-step open [hidden]>` with `<summary class="ws-auto-step-head">` = `STEP_LABELS[key]` (`VA:2599`, "When"/"Do"…) + `.ws-auto-step-what` summary sentence; body ends with step-level `errorText`. Always `open`. Steps that don't apply render `hidden` (kept in DOM so FormData keeps their values; doc comment `VA:2912-2919`, `shownIf` `VA:2143`).
- Summaries: `whenSummary` 2735, `matchSummary` 2746, `readSummary` 2780, `doSummary` 2795, `briefingSummary` 2694, outcomes summary inline at `VA:3109` (appends "Ask me"/"Some send automatically").
- Numbering: CSS counter `::before` at `left:-36px` (`CSS:1650-1652`); fold marker hidden (`CSS:1653-1654`).
- Add step: `<details class="ws-menu ws-auto-add-step">` with `icon('plus')` + text `+ Add step` (`VA:3085-3088`); options from `addable` (`VA:2943`, `ADDABLE_STEPS`).
- `handle()` `AC:1142-1147` closes any `<details>` ancestor of a clicked control except `.ws-auto-step` (comment: folding would lose scroll).

**Purpose 3 — editor state and re-render**
- State lives in the form DOM: `editorDraft(FormData)` `VA:1727` reads every `auto-*` input; `toAutomation(draft)` `VA:1907` converts to the record. Controller-only state `editorState = newEditorState()` (`AC:317`: `added` steps, `busy`, `generation`, `unresolved`, `people`, `teamsPeople`, `suggestion`, `buildError`), plus `offeredChecks`, `editorChannels`.
- `refreshEditor(form, change, error)` `AC:338-350` — rebuilds draft from FormData + `change`, saves focused control selector and `.ws-modal-body` scrollTop, replaces `#automation-editor` innerHTML wholesale, restores scroll and focus. Triggered by `data-action="automation-form"` (`AC:1250`), `automation-kind`, add/remove step/outcome/stage/section, Build, Help.

**Purpose 4 — validation shown at fields**
- Client throws: `invalidAt(field,msg)` `VA:1861`, 6 uses in `toAutomation` (interval, postTarget, capUsd, chats-digest read).
- Native: `validate_tolerating` `src-tauri/src/workspace/automations/rules.rs:1390` returns the **first** failing rule via `invalid_at(field, msg)` (`rules.rs:993`); messages say "automation" (`rules.rs:1396`, `:1406`, `:1683`, `:2045-2049`; 65 occurrences of "automation" in the file).
- Mapping: `save` `AC:274-292` → `errorTarget(err, draft, ai)` `VA:2087` → `fieldId(err.field)` `VA:2021` (FIELD_IDS/TRACK_FIELD_IDS + regex for outcomes, channel rules, library checks, patterns, meaning, briefing sections, relevance) or `fieldForError(message)` `VA:2004` (regex table `ERROR_FIELDS`) → kept only if `fieldShown(draft,id,ai)` `VA:2050`. Non-mapped errors fall through to `.ws-modal-error`.
- Rendering: `invalid(id)` adds `aria-invalid`/`aria-describedby`; `errorText(id)` adds `<p class="ws-field-error" id="<id>-error" role="alert">` (`VA:2137-2142`). One `error` object → one field at a time.
- Jump: `onSubmit` `AC:505-513` re-renders with the error, `scrollIntoView({block:'center'})`, focuses first control in target.
- Unresolved (Build) marks: `unresolvedAt/unresolvedAttrs/unresolvedText` `VA:2624-2635`, `data-unresolved` amber borders (`CSS:1659-1662`). Closest existing "dot"-like per-step marker.
- Required markers: none found (searched "Required", `required` attr in VA editor helpers).

**Purpose 5 — AI help: Describe/Build and Help me write**
- `describeBox` `VA:2898` (label, textarea `auto-describe`, "✦ Build steps" `automation-build`, spinner, `buildError`). `buildSteps` `AC:362-424` → `store.query('automation_describe', …)`, generation-guarded, merges result over form-only fields, may `mutate('check_set_save')`.
- `helpBlock` `VA:2833` renders "✦ Help me write" in `.ws-auto-help` **below** the textarea (`margin-top:-2px`, `CSS:1670`), suggestion Accept/Keep. `helpWrite`/`helpResolve` `AC:442-488` → `automation_help_write`. Used for `prompt` (instructions, `VA:~3060`) and per-outcome `when`/`reply` (`VA:2866-2868`).

**Purpose 6 — Run now**
- Only on list rows: `automationRow` `VA:1132` (`automation-run`, hidden when `tracksOnly(a)`, disabled while running) → `runNow(id)` `AC:236-242` which needs a **saved** record id (`automation(id)`), checks `claudeReadyFor`, `mutate('automation_run_now',{id})`. Not available inside the editor today.

**Purpose 7 — model/profile, advanced options, send mode**
- `aiSection` `VA:2108-2135`: Profile options `Default · <route>`; Model default `Model of the default route`, disabled when no profile (`VA:2117,2131`); with a profile `Account default` / `Profile default (model)`; cost cap disabled for Claude Code (`capOff` `VA:2103`).
- Send mode is **per outcome**: `outcomeActions` `VA:2880-2896` select `auto-outcome-<i>-send` with "Ask me"/"Send automatically", refused reasons (`autoBlock` `VA:~3066`, approvesRequest); stored as `outcomes[i].sendMode` (`VA:1485`, `1703`, default `ask_approval` `1530`). `SEND_MODES` `VA:98` ("Hold for my approval") is for reply/post `auto-reply-mode`.
- Own working hours: `auto-track-hours-own` switch with static hint "Off: the workspace hours from Settings apply." `VA:2688`. Catch-up: `auto-catchup` `VA:2990`. Patterns/meaning/relevance rows: `patternRows` 2326, `relevanceRows` 2340, `meaningRows` 2351.

**Other touched code**
- Track stages / Briefing sections rows: `.ws-form-row ws-auto-stage` with 3–6 children (`VA:2668-2672`, `VA:2709-2718`); `.ws-form-row` is a 2-column grid (`CSS:296`); `.ws-auto-stage` has no own rule.
- Fonts: `--font-ui: var(--font-mono)` `ui/codemie-tokens.css:16`; applied to `#workspace-app,.ws-modal` `CSS:121`; textarea sans `CSS:281`; hints `.ws-field-hint{font-size:11px;color:var(--ws-faint)}` `CSS:279`; light `--ws-faint:#999999` `CSS:82`, `--ws-muted:#666666` `CSS:81`.
- Templates: `WORKFLOW_TEMPLATES` `VA:116-176` = 9 literal + `FLOW_TEMPLATES` (`VA:113`, from generated `ui/workspace/flow-templates.js`: budget-requests, client-support, relevant-only, morning-briefing) + `custom` = 14 entries.

### Decisions Already in the Code
- Whole-editor innerHTML re-render from FormData on any structural change (`AC:338`); no per-step render or virtual DOM. Reason: none recorded beyond doc comments.
- Hidden-but-present steps so switching back keeps typed values and `editorDraft` reads one FormData (`VA:2912-2919`). A rail showing only the selected step would rely on the same hidden pattern.
- Errors arrive one at a time from native (serial `return Err`), `ctx.error` is a single `{field,message}`. Alternative (list) not present anywhere; data needed as a list is stored/returned as one.
- Step cards stay open on control clicks, by design (`AC:1144-1147`).
- Busy lock = `disabled` fieldset (a disabled fieldset submits nothing, `AC:503`).
- Convention: every change goes through `mutate` / `store.query` (AGENTS.md); editor ids `auto-*`, actions `automation-*` via `data-action`.
- Convention for icon notes: `.ws-inline-note` (used at `VA:3080`).
- Other workspace surfaces use `--font-sans` for content (`CSS:610,632,733,744,748`).

### Task Statements Checked Against the Code
- "replacing the current 720px dialog" — holds (`CSS:415`, `AC:500`).
- "step cards as <details>" — holds (`VA:2729`).
- "state held by the controller" — partly: values live in the form DOM; controller holds only `editorState` & context (`AC:317-337`).
- "validation errors come back from native and are mapped to fields" — holds, one at a time (`rules.rs:1390`, `VA:2087`).
- "validation lists every problem at once" with "UI only … no native flow model change" — native returns only the first failure; the client has 6 `invalidAt` checks. Keeps the serial native validator in place (consumers: `AC:save`, `meetings-settings-controller.js:85` pattern, contract tests). Whether listing all is possible without native change is not established by the code.
- "says 'workflow'" — native sentences say "automation" (`rules.rs:1396,1406,1683,2045-2049`), and `fieldForError` regexes match those sentences (`VA:~1990-2003`); unit tests assert exact sentences (`automations.test.mjs:289,1668,1814`).
- "'When sending replies: Ask me first' as its own setting under outcomes" — contradicted by the model: send mode is per outcome (`outcomes[i].sendMode`, `VA:1703`); per-outcome refusal rules (`approvesRequest`, `autoBlock`). A flow-level control keeps that per-outcome mechanism in place.
- "Run now" in the editor footer — no in-editor Run now exists; `runNow(id)` needs a saved id and is hidden for `tracksOnly` flows (`VA:1132`, `AC:236`).
- "model reads 'Same as default (…)'" — today "Model of the default route"/"Account default"/"Profile default (…)" (`VA:2117-2120`).
- "Applies to all ten templates" — contradicted: `WORKFLOW_TEMPLATES` has 14 entries incl. Custom (`VA:116-176`); the e2e comment says "six templates" (`workspace-e2e.mjs:3438`). Which are counted as "ten" is unverified.
- "same … saved records" — record shape comes from `toAutomation`/`editorDraft`, untouched by layout as long as `auto-*` names stay; contract fixtures under `ui/test/fixtures/contract/`.
- Mockup `#q1-a` exists (`mockup-options.html:298`).

### Consumers of Changed Contracts
- `openModal` (`ui.js:161`): every dialog in the app; changing it affects meetings, rules, confirm, AI-choice dialogs. `.ws-modal[open]` selectors used throughout `workspace-e2e.mjs` and `automations-v2-checks.mjs:27` (overflow check on `.ws-modal[open] .ws-modal-body`).
- `refreshEditor` scroller lookup `body.closest('.ws-modal-body')` (`AC:344`); `onSubmit` `dialog.querySelector('form')` (`AC:508`).
- `#automation-editor`: `AC:339,498`; `automations-controller.test.mjs:829-836` fake form; `workspace-e2e.mjs:3430` `editorOpen`.
- `<details … data-step … id="auto-step-*">` & `.ws-auto-step-what`: `automations.test.mjs:1466,1504-1509,1943`; `automations-controller.test.mjs:1056-1059,1139,1141,1149,1269,1282`; `fieldId` targets `auto-step-check|outcomes|track|briefing` (`VA:2016-2047`); `AC:1147`.
- Labels pinned: "+ Add step" (`automations.test.mjs:1517,1562`), "Default · Claude Code" (`:296`), "Ask me" option (`:1370,1644,2311`), "Describe the flow"/"✦ Build steps" (`:1530-1534`), "Save changes" (controller test `:1469-1480` refers to set dialog), submit via `.ws-modal[open] button[type=submit]` (`workspace-e2e.mjs:3534`).
- Error DOM: `aria-invalid="true"` + `.ws-field-error` text + focus on the field (`automations.test.mjs:288-289,1813-1814,2274`; `workspace-e2e.mjs:3535-3537`).
- `errorTarget`/`fieldForError`: 26 / 13 assertions in `automations.test.mjs`.

### Architecture and Layers Affected
- UI view: `VA` (`automationEditor`, `stepCard`, `aiSection`, `outcomeActions`, `trackStepBody`, `briefingBody`, `helpBlock`, `describeBox`, `errorTarget` family).
- UI controller: `AC` (`openEditor`, `refreshEditor`, `save`, `handle`, `runNow`, `buildSteps`, `helpWrite`).
- Shared UI shell: `ui/workspace/ui.js` `openModal`.
- Styles: `CSS` editor block 1638-1702, modal 410-425, form controls 276-296, tokens `ui/codemie-tokens.css`.
- Native (read-only for this task): `rules.rs` validation.

### Integration Points
- `mutate('automation_save'|'automation_run_now'|'check_set_save')`, `store.query('automation_describe'|'automation_help_write'|'ai_status')`, `request('list_checks')`.
- `claudeReadyFor` / `ensureClaudeChoice` gate Build, Help, Run now.

### Patterns and Conventions
- HTML-string views with `field`, `select`, `textInput`, `textArea`, `toggle`, `button`, `icon` helpers; `data-action` dispatch to `handle`.
- `auto-*` ids are the error-target contract; `fieldShown` must agree with what is visible.

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md`, `development/development-practices.md`, `testing/testing-patterns.md`, `quality-gates.md` exist (not covering the editor layout specifically).

### Architectural Decisions
- Inline doc comments: `VA:2912-2919` (hidden steps keep values), `AC:1144-1146` (step card stays open), `AC:500-503` (busy fieldset), `VA:2103` (cap off for Claude Code).

### Derived Conventions
- Sentence-case labels, curly quotes, "✦" for AI actions, toasts for success.

---

## 4. Testing Landscape

### Existing Coverage
- `ui/test/automations.test.mjs` (2586 lines): editor HTML regex tests — steps shown, add-step offers, outcomes cards, Do step, error targets (`:195,292,1348,1558,1624,1648,1661,1671,1790,2261`), round-trips (`:1292,1320,1439,2154,2342,2488,2501`).
- `ui/test/automations-controller.test.mjs` (1505): Build (`:820+`), Help (`:965+`), step show/hide after Build.
- `ui/test/browser/workspace-e2e.mjs` (4221): editor flows `:3400-3570` at 1440/1000/1680 in dark/light, `noOverflow`, screenshots, error focus.
- `ui/test/browser/automations-v2-checks.mjs`: overflow on `.ws-modal[open] .ws-modal-body`.

### Testing Framework and Patterns
- `node:test` with string/regex assertions over rendered HTML; controller tests use fake form/FormData objects; Playwright headless Chromium against a mocked native bridge (`make test-js`, `make test-ui`, Makefile:91-99).

### Coverage Gaps
- No test for focus/scroll restore in `refreshEditor` beyond the e2e error focus.
- No contrast or font assertions; no WKWebView run (UX report: clipping not reproducible in Chromium).

---

## 5. Configuration and Environment

### Environment Variables
None found for the editor.

### Configuration Files
- `ui/codemie-tokens.css` (fonts), `CSS` theme vars (`:76-90` light).

### Feature Flags and Deployment Concerns
None found.

---

## 6. Risk Indicators

- Whole-innerHTML re-render (`AC:338`) on every structural change: a rail + selected-step pane must survive re-render (selected step, rail scroll, focus) — today only `.ws-modal-body` scrollTop and focus are restored.
- Speculative: showing one step at a time relies on non-selected steps staying in the form as `hidden`; `fieldShown` (`VA:2050`) treats hidden-by-applicability differently from hidden-by-navigation, so error targeting and jump-to-field would need to select the step first.
- "List every problem at once" vs serial native validation (`rules.rs:1390`) under a "no native change" constraint — see Task Statements.
- "workflow" wording vs native "automation" sentences, which `fieldForError` regexes and unit tests match.
- Flow-level "Ask me first" vs per-outcome `sendMode` with per-outcome refusal rules (`VA:2880`).
- In-editor Run now has no existing path for unsaved drafts; `runNow` needs a saved id and is hidden for track-only flows.
- `openModal` is shared app-wide; widening/restructuring it affects every dialog and many `.ws-modal[open]` e2e selectors.
- ~40 unit/controller assertions pin `<details data-step>`, `.ws-auto-step-what`, "+ Add step", "Default · Claude Code", "Ask me" markup (Section 2 Consumers).
- Template count "ten" vs 14 entries in `WORKFLOW_TEMPLATES`.
- WKWebView rendering of `<details>`/pseudo-elements is untested by Chromium-only browser runs.
- `--font-ui` mono is global (`tokens:16`); scoping sans to `.ws-auto-editor` touches inputs/selects that inherit `font:inherit` (`CSS:122`).

---

## 7. Summary for Complexity Assessment

The change is UI-only across four files: `view-automations.js` (the `automationEditor` composition, `stepCard`, summaries, `aiSection`, `outcomeActions`, Track/Briefing rows, `helpBlock`, describe box, error helpers), `automations-controller.js` (`openEditor`, `refreshEditor`, submit/error jump, possibly `runNow` wiring), `workspace.css` (editor block 1638-1702, modal sizes, hint tokens) and possibly `ui.js` `openModal`, which every dialog shares. The editor is rendered as one HTML string, re-rendered wholesale from FormData on every structural change, with all inapplicable steps kept hidden in the DOM; validation arrives one native error at a time and is mapped to a single field via `fieldId`/`fieldForError`/`fieldShown`.

Novelty: a step rail with selection state, per-step error dots and a problem summary are new patterns in this codebase; the nearest existing per-step marker is the Build "unresolved" amber flag. Several requested behaviours meet existing contracts: serial native validation with "automation" wording, per-outcome send mode, Run now requiring a saved record, and the template count (14 in code vs "ten").

Tests are dense and markup-coupled: `automations.test.mjs` and `automations-controller.test.mjs` assert `<details data-step>`, summary spans, labels and error DOM by regex; `workspace-e2e.mjs` drives the editor through `.ws-modal[open]`, `#automation-editor`, `button[type=submit]` and overflow checks in two themes at three widths. Expect broad test churn; WKWebView behaviour remains unverified by the Chromium runs.

---

## 8. External References

- `docs/stories/2026-12-22-workflow-editor-ux/mockup-options.html` — resolved (57 KB); `#q1-a` article at line 298 ("Open full screen" link at 305). Not otherwise transcribed here.
- `/private/tmp/claude-501/s/137527650935/scratchpad/ux/report.md` — resolved. Facts used: Budget editor 7,505 px tall in a 720 px modal; every step `open` (`VA:2729`); `.ws-auto-stage` reuses 2-col `.ws-form-row` so trash/▲/▼ wrap (#2); errors one per save, messages say "automation" (#3); step kind 11 px muted 72 px column (#4); "+ + Add step" from `icon('plus')` + "+ Add step" (`VA:3086`); Help me write overlaps textarea by 2 px (`CSS:1670`); "Model of the default route" disabled with no reason; own-working-hours hint contradicts state (`VA:2688`); light hints `#999` on `#FBFBFB` = 2.75:1, `--ws-muted #666` = 5.55:1 (#15); outcomes summary appends "Ask me" as if a fourth outcome (#6); step circle clipping not reproduced in Chromium, suspected WKWebView `<details>` `::before` (`CSS:1651-1652`).
