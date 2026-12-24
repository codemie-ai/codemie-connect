# Lens: intent

## What I looked at

- Profile `story`. Artifact: `docs/stories/2026-12-22-workflow-editor-ux/story.md` (AC1-AC18, NG1-NG5, D1-D6).
- Facts layer: `technical-analysis.md` (Existing Implementations, Decisions Already in the Code, Task Statements).
- Other documents describing the change: `mockup-options.html` (Option A, the story's source), and the analysis's
  "Original Context" (the task as first stated). These are what Part D compares.
- Code read to verify findings (windows only):
  - `ui/workspace/view-automations.js`: 98 (SEND_MODES), 1512 (editor state), 1674 (tracksOnly), 2095-2143 (aiSection, error helpers), 2618-2631 (unresolved marks), 2854-2891 (outcome card, outcomeActions), 3040-3116 (autoBlock, Do step, composition).
  - `ui/workspace/automations-controller.js`: 230-292 (runNow, save).
  - `ui/workspace/workspace.css`: 121-125 and 276-283 (fonts, hint colour).
  - `src-tauri/src/workspace/automations/rules.rs`: 1385-1424 (validate_tolerating).
  - `flow-templates.js` sendMode and approvesRequest, and the native `automation_run_now` refusal of track-only flows (`engine.rs:3128`).
- No injected instructions found in the artifacts.

## Errors in the analysis

- **"same … saved records" is checked only against layout.** Task Statements says the record shape is "untouched by layout as long as `auto-*` names stay". It does not say that today's editor already rewrites some records when you save without changes:
  - a flow saved with a reply draft and a post "opens as the post; saving keeps the post alone" (`view-automations.js:3078`);
  - a channel flow whose channels Microsoft refused is saved off (`automations-controller.js:277-284`).

  AC16 was written on that unstated premise (PUR-4).
- **The Do step's own sending control is not linked to the sending purpose.** The analysis lists `SEND_MODES` (`VA:98`, "Hold for my approval" / "Send when confident, hold the rest") for `auto-reply-mode`. It treats the flow-level "When sending replies" as meeting only the per-outcome `sendMode`. That makes three controls for one purpose (REU-1).
- **The model name behind "Same as default (…)" is not known in every case.** For "Same as default (…)" the analysis records today's labels but not that the editor holds no model name in two cases:
  - Claude Code ("Account default", no `defaultModel`, `VA:2118-2119`; the only `defaultModel` readers are CodeMie profiles: `ai-chooser.js:12`, `settings-ai.js:134`);
  - no route chosen yet ("chosen on first use", `VA:2112`).

  See PUR-6.
- **Build's "unresolved" marks are listed only as a precedent.** The analysis names them as "the closest existing dot-like marker". It does not name what a one-step-at-a-time editor does to them (PUR-2).

## Findings

### PUR-1 | One "When sending replies" setting cannot apply to "every outcome that sends": the motivating template is always "Mixed" or refused

- Anchor: AC6, D3
- Evidence:
  - AC6: "applies to every outcome that sends … Given an existing workflow whose outcomes are set differently, then it reads 'Mixed: set per outcome'".
  - `outcomeActions` refuses "Send automatically" per outcome when `approvesRequest` is ticked ("always waits for you", `VA:2882-2885`).
  - It also refuses it for the whole flow by `autoBlock`: not mail, Teams channels, knowledge vault or folders (`VA:3052-3054`).
  - Budget requests has an outcome with `approvesRequest: true` (`flow-templates.js:69-70`).
  - A new outcome defaults to `ask_approval` (`VA:1530`).
- Established by: read
- Consequence:
  - In Budget requests (the template the Context section measures), choosing "Send automatically" either sets the Approve outcome to auto, which the rule forbids, or leaves it on Ask. If it stays on Ask, the reopened flow reads "Mixed: set per outcome", so the setting never shows what the user chose.
  - Adding an outcome to an all-auto flow flips the setting to Mixed.
  - On a flow with Teams channels, the setting offers a choice that every outcome refuses.
  - All of this lands on users of the outcome templates, the first time they use the new control.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC6:
  - "An outcome ticked 'Approves a request' always waits and does not count towards Mixed; the setting says so (as the mockup's hint does)."
  - "When the flow rules out sending automatically, the setting is shown off with the reason."
  - "An outcome added later takes the setting's value."

### PUR-2 | Build's "couldn't fill this in" marks disappear into unselected steps; no criterion keeps them reachable

- Anchor: AC1, AC7, NG5
- Evidence:
  - `unresolvedAttrs` / `unresolvedText` mark fields Build left empty, inside the step that owns them (`VA:2624-2631`). They are stored in `editorState.unresolved` (`VA:1512`, `AC:387`).
  - Today every step is open (`VA:2729`), so the marks are on screen.
  - AC7 gives rail dots only to "required things missing" found on save.
  - NG5: "Describe / Build steps behaviour. Only its place moves".
- Established by: read for the marks; inferred from AC1 (one step's form shown at a time) for their loss
- Consequence:
  - After Build steps, the user sees step 1. Fields Build could not resolve in, say, Track or Outcomes are behind steps nobody marked.
  - `validate_tolerating` waves those slots through (`rules.rs:1389-1391`), so the flow can save with them still unresolved.
  - The facet "Build tells me what to finish" is solved today and lost after the change. This is ground (e): it has no criterion.
- Status: on paper
- Cost now: document edit
- Minimal change: add a criterion: "After Build steps, a step with a field Build couldn't fill carries the unresolved mark in the rail until the field is filled."

### PUR-3 | AC7 does not say which problems are "listed at once", so the complaint "problems one save at a time" can remain

- Anchor: AC7, AC9, D2; Background ("find problems one save at a time")
- Evidence:
  - AC7: "required things missing (for example an empty From, an unnamed stage, a step with no source)".
  - The core has 71 `invalid_at` rules and returns the first one only (`rules.rs:1391`).
  - Even "required" is conditional there: the prompt is required only when `runs_claude() || track.is_none()` and not on a briefing that needs no Claude (`rules.rs:1399-1408`).
  - AC9 shows a core refusal as one item, which takes one save each.
- Established by: read
- Consequence:
  - AC7 can be met by checking the three named examples (ground (c)/(f)).
  - Any rule the editor does not mirror still comes back one per save, as in Background.
  - How many problems the user meets serially depends on an unwritten list.
- Status: on paper
- Cost now: document edit
- Minimal change: in AC7, replace "for example …" with the rule set: "every rule the core checks that depends only on the form (empty, missing, out of range), listed in the spec". Add: "a problem the core alone can find shows as in AC9".

### REU-1 | Sending choice: three controls with three vocabularies for one purpose

- Anchor: AC6, D3; the Do step (not named in the story)
- Evidence:
  - New flow-level "When sending replies": "Ask me first / Send automatically".
  - Per outcome, moved under More options: "Ask me" / "Send automatically" (`VA:2885`).
  - The Do step's "Sending" for reply/post: "Hold for my approval" / "Send when confident, hold the rest" (`VA:98`, `VA:3076`).
- Established by: read
- Consequence:
  - The user has to learn that "Ask me first", "Ask me" and "Hold for my approval" are the same thing, and which of the three is in charge on a given flow.
  - The per-outcome concept stays as a hidden second place to set the same thing (D3 keeps it in the record, which is fine). The story names no rule for which control wins on screen.
  - The consequence for outcome flows is PUR-1. Here it is the vocabulary and the control the story did not name.
- Status: on paper
- Cost now: document edit
- Minimal change: add one line to AC6: "uses the same two labels as the Do step's Sending and the per-outcome choice", or name the Do step's label as out of scope in NG.

### REU-2 | The editor's pre-check is a second validator beside the core's, with nothing keeping the two in step (decided by the user)

- Anchor: D2 (— user), NG1, AC7, AC9
- Evidence:
  - D2: "The editor checks required fields itself before saving … the core keeps the final say".
  - The core rules are conditional (`rules.rs:1399-1408`).
  - The UI already mirrors parts of them by hand, for example `promptOptional` from `runsClaude` and `briefingChats` with the comment "native's `runs_claude`" (`VA:3041-3042`).
- Established by: read
- Consequence:
  - The added part is a JS copy of core rules. If the copy is stricter than the core, the editor blocks a save the core would take, and nothing overrides it: a regression from today, where the core decides. If it is looser, the result is PUR-3.
  - Every later core rule change needs the copy changed too.
  - D2 itself is not contested here. Its unstated half is parity.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC7: "The editor never refuses a workflow the core would save: each pre-check is covered by a test that runs the same draft through the core's validate and expects the same field."

### PUR-4 | AC16 asks for a record the current editor does not produce

- Anchor: AC16
- Evidence:
  - AC16: "save it without changes … the stored workflow is the same as before the redesign".
  - Today a reply-and-post flow is saved as the post alone (`VA:3078`).
  - A channel flow with refused channels is saved with its channels dropped and turned off (`AC:277-284`).
- Established by: read
- Consequence: Read literally, AC16 is ground (d): it conflicts with how the product behaves. Either it fails on those flows, or someone "fixes" these deliberate rewrites in a UI-only change.
- Status: on paper
- Cost now: document edit
- Minimal change: change AC16's "the same as before the redesign" to "the same as the current editor saves it".

### PUR-5 | "Save and run" has no abnormal case: saved but not run

- Anchor: AC11, D4
- Evidence:
  - `runNow` returns without running when `claudeReadyFor` is not met. That covers the case where the user cancels `ensureClaudeChoice` (`AC:233-239`).
  - Native refuses run-now for track-only flows (`engine.rs:3128`). The editor judges `tracksOnly` (`VA:1674`) on the draft while it is edited.
  - A channel flow can be saved off (`AC:284`).
- Established by: read
- Consequence:
  - The user presses one button. The save happens but the run does not, and AC11 does not say whether the editor stays open, closes, or says the flow was saved but not run.
  - The likely result is a closed editor with no run and no sentence saying why.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC11: "If the save succeeds but the run does not start (Claude not chosen or not ready, or the core refuses), the editor closes with 'Saved. Not run: <reason>'."

### PUR-6 | "Same as default (<model name>)" has no name to show for Claude Code or an unset route

- Anchor: AC5
- Evidence:
  - Claude Code profiles carry no `defaultModel` (`VA:2118-2119` shows "Account default").
  - With no route chosen, the label is "chosen on first use" (`VA:2112`).
  - The mockup's example is "Default · Claude Code" with a model name filled in (`mockup-options.html:463`).
- Established by: read
- Consequence: On the most common setup (Claude Code), AC5 cannot be met as written. The implementer will either invent a model name or show "Same as default ()".
- Status: on paper
- Cost now: document edit
- Minimal change: AC5: "Same as default (<model name>, or the profile's name when its model is not known)".

### PUR-7 | The rail has no place for the workflow's Name, so its problem has no step to dot

- Anchor: AC1, AC7, AC8
- Evidence:
  - AC1 lists only "Describe the flow", the steps and "Add step".
  - The Name field sits outside the steps today (`VA:3102`).
  - An empty name is the core's first rule (`rules.rs:1393-1397`).
  - The mockup puts Name in the panel header (`mockup-options.html:480,507`).
- Established by: read
- Consequence: AC7's "steps that have problems carry a dot" and AC8's "selects that step" have no answer for the Name field.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC1: "The workflow's name is in the panel header, always visible".

### DEC-1 | NG1 keeps the core's "automation" sentences while AC7 promises "workflow": the summary will use both words

- Anchor: NG1, AC7, AC9
- Evidence:
  - NG1: no change to the core "including its own messages".
  - The core says "Give the automation a name", "Write the instructions for the automation" (`rules.rs:1396,1406`). The analysis counts 65 uses of "automation" in `rules.rs`.
  - AC9 shows core messages in the same summary.
- Established by: read
- Consequence:
  - The same rule reads "workflow" when the editor catches it and "automation" when the core does.
  - The "workflow" wording problem from the usability review stays for every core-only rule.
  - No follow-up names the core rewording. A later rewording also has to change the `fieldForError` regexes (`VA:~1990-2003`), which the new summary will depend on as well.
- Status: on paper
- Cost now: document edit
- Minimal change: either name a follow-up ticket for the core sentences in NG1, or add to AC9 "a core message is shown with 'automation' read as 'workflow'".

### CON-1 | Hint contrast is fixed only inside the editor, though the failing colour is a shared token

- Anchor: AC14, NG2
- Evidence:
  - `.ws-field-hint{color:var(--ws-faint)}` (`workspace.css:279`).
  - The light `--ws-faint:#999999` is 2.75:1 (analysis, `CSS:82`). The same token colours placeholders (`CSS:282`) on every screen.
  - NG2 rules out changing "the look of other screens".
- Established by: read
- Consequence:
  - The fix for one screen becomes an editor-only override: a second hint colour.
  - Every other form in the app keeps 2.75:1 hints.
  - A later global fix has to find and remove the override.
  - No follow-up is named.
- Status: on paper
- Cost now: document edit
- Minimal change: either let AC14 change the light `--ws-faint` token (exempting it from NG2), or name the app-wide contrast follow-up in NG2.

### CON-2 | AC15's "text boxes included" goes beyond D5 and contradicts its own premise

- Anchor: AC15, D5
- Evidence:
  - D5 (— user) is to "keep the CodeMie look the rest of the app uses; the mockup's sans type is not taken".
  - Text boxes app-wide are sans today: `.ws-textarea{font-family:var(--font-sans)}` (`workspace.css:281`). Other content is sans too (analysis, `CSS:610,632,733`).
  - AC15 adds "in one typeface throughout, text boxes included".
- Established by: read
- Consequence: The editor would become the one screen with monospace text boxes, including the 4,000-character Instructions box. That is not "the look the rest of the app uses". The requester answered a sans-versus-mono question about the mockup, not this one.
- Status: on paper
- Cost now: document edit
- Minimal change: change AC15 to "uses the app's typefaces as other screens do (text boxes as elsewhere)", or ask the requester whether monospace text boxes are meant.

## Decision register

| # | What | Who | Reason | Holds? | Makes dearer later | Verdict | If changed: touches |
|---|---|---|---|---|---|---|---|
| D1 | Wide panel, step rail, one step's form at a time | user | mockup Q1 chosen | Yes; needs PUR-2 and PUR-7 to keep what all-open cards gave | Nothing | Sound | AC1-AC3 |
| D2 | Editor pre-checks, core has the final say | user | list all without core change | Partly: the rule set and parity are unstated (PUR-3, REU-2) | A JS copy of the core rules that every core rule change has to follow | Acceptable, with a risk (no parity test or rule list) | AC7, AC9 |
| D3 | One flow-level sending setting; records stay per outcome | user | simpler choice, no data change | Partly: approves-request, autoBlock and new outcomes are not covered (PUR-1); a third vocabulary next to the Do step (REU-1) | A display concept above the record. Cheap to change while unbuilt | Acceptable, with a risk | AC6, outcome card, Do step |
| D4 | "Save and run" in the footer, hidden for track-only | user | Run now needs a saved id | Partly: no case for saved but not run (PUR-5) | Nothing | Acceptable, with a risk | AC11 |
| D5 | Keep the CodeMie (mono) look | user | consistency with the app | Yes for UI text; "text boxes included" in AC15 goes beyond it (CON-2) | Nothing | Sound; AC15 to align | AC15 |
| D6 | "All 14 templates" | PO | 14 entries in `WORKFLOW_TEMPLATES` | Partly: the 14 include Custom (9 + 4 flow templates + custom). Context's "14 templates and custom workflows" counts Custom twice | Nothing | Sound (wording) | Context line |
| NG1 | No core change, messages included | user | UI-only | Keeps "automation" sentences in the new summary (DEC-1) and a serial validator under the summary (PUR-3) | Summary and regex mapping become new consumers of the core sentences | Acceptable, with a risk: no follow-up for the wording | AC7, AC9 |
| NG2 | No change to the typeface or the look of other screens | PO | scope | Forces an editor-only contrast override (CON-1) | A second hint colour to remove later | Acceptable, with a risk: no contrast follow-up | AC14, tokens |
| NG3 | No new step types, outcomes or templates | PO | scope | Yes | Nothing | Sound | - |
| NG4 | Run now on the list unchanged | PO | scope | Yes; AC11 reuses it | Nothing | Sound | - |
| NG5 | Describe/Build behaviour unchanged, only moved | PO | scope | Partly: moving to one-step view hides Build's unresolved marks (PUR-2) | Nothing | Acceptable, with a risk | rail markers |
| R1 (recovered) | Keep the whole-editor innerHTML re-render from FormData | code (`AC:338`), no reason recorded | - | AC3 (titles update while typing without losing focus) and AC2 (selection kept) rest on it. How it is cut is `arch-lens-design`'s question | Every new piece of state (selected step, More options open, rail scroll) has to survive a full re-render | Acceptable, with a risk (passed on) | AC2, AC3, AC8 |
| R2 (recovered) | Hidden-but-present steps keep their values in the form | code (`VA:2912-2919`) | one FormData | The rail reuses it for navigation. The analysis notes that `fieldShown` cannot tell "hidden by navigation" from "not applicable" | Error targeting has to select the step first (AC8) | Acceptable, with a risk (passed on) | AC2, AC8, AC9 |
| R3 (recovered) | Keep the per-outcome `sendMode` record under a flow-level control | D3 | records unchanged | See PUR-1 | See D3 | See D3 | AC6 |

## Facets

| Facet | Criteria | Behaviour (described) | First step lost | Verdict |
|---|---|---|---|---|
| See the workflow as a short list of steps | AC1, AC3 | Rail with numbered sentence titles; first step selected | Name has no place in the rail (PUR-7) | partly |
| Move between steps without losing work | AC2, AC17, AC18 | Rail and Previous/Next; edits kept; keyboard reach | - | solved (on paper) |
| Less to read per step | AC4, AC5, AC13 | More options with a count; plain model label | "Same as default (<model>)" has no model for Claude Code (PUR-6) | partly |
| Find and fix every problem at once | AC7-AC10 | Summary, field marks, rail dots, jump | The rule set is unnamed; core-only rules still come one per save; mixed "automation"/"workflow" (PUR-3, REU-2, DEC-1) | partly |
| Choose how replies are sent, once | AC6 | One flow setting; Mixed for older flows | Approves-request outcome, autoBlock and new outcome make it read Mixed or offer a refused choice (PUR-1); a third label set next to the Do step (REU-1) | partly |
| Run a workflow from the editor | AC11 | Save and run; hidden for track-only | Saved but not run has no outcome (PUR-5) | partly |
| Build tells me what is left to fill | none | Unresolved marks inside steps, now one step shown | First view after Build shows step 1 only (PUR-2) | not solved |
| Layout and readability fixes | AC12-AC15 | Inline rows, one plus, Help me write in the label row, hints follow state, 4.5:1, one typeface | Contrast fixed only in the editor (CON-1); mono text boxes unlike the rest of the app (CON-2) | partly |
| Saved data unchanged | AC16, D3 | Save without changes keeps the record | AC16 compares to a baseline the current editor does not meet (PUR-4) | on paper only until reworded |
| What the system holds for this purpose after the change | (none explicit) | One editor surface (rail panel), not two. Two validators (editor pre-check, core). Sending in three controls (flow setting, per-outcome under More options, Do step). Per-step markers: error dots, plus Build's amber marks with no rail mark | Second validator without parity (REU-2); three sending controls (REU-1); amber marks not on the rail (PUR-2) | partly |
| All templates and custom flows covered | D6, AC1 | 13 templates + Custom | - | not verifiable here (needs per-template checks) |

## Part D - documents against documents

Documents: the story, the mockup (Option A), and the task as first stated (the analysis's Original Context / `original_task`).

- **Convergence:**
  - rail with numbered sentence titles and error dots;
  - "Describe the flow" at the top and "Add step" at the bottom;
  - Previous/Next;
  - More options;
  - "Same as default (…)";
  - the summary that says "workflow";
  - Required marks;
  - the layout fixes;
  - 4.5:1 hints.
- **Divergence, recorded:**
  - The mockup's footer has "Run now" and "Save workflow"; the story has "Save and run" (D4).
  - The mockup and the first task statement use sans type; the story keeps mono (D5).
  - The first task statement says "ten templates"; the story says 14 (D6).

  The Original Context in `technical-analysis.md` is not marked superseded on these three points. If it is read as current, an implementer builds a sans editor with "Run now".
- **Divergence, not recorded:**
  - The mockup's sending hint makes an exception: "Replies go out on their own, except Approve: it approves a request, so it always waits for you" (`mockup-options.html:433`). AC6 dropped it. If the mockup is right, PUR-1 closes with one sentence. If the story is right, Budget requests reads "Mixed" forever.
  - The mockup puts the workflow's Name in the panel header (`:480,507`); the story never places it (PUR-7).
  - The mockup carries the outcomes inside the "Decide" step (`:419-433`), while AC6 says "under the outcomes". This does not matter while the setting stays next to the outcome list, wherever that list sits.
- **Contradiction:**
  - AC15 "text boxes included" vs D5 "the look the rest of the app uses": the rest of the app's text boxes are sans (CON-2).
  - AC16 "same as before the redesign" vs the current editor's own save rewrites (PUR-4).
- **Absence:**
  - The story has no criterion for Build's unresolved marks (PUR-2).
  - The Complexity section is still a placeholder ("[set in Step 6]"). This is a process state, not a finding.

## Passed on

- arch-lens-design: how the rail, the selected-step state and the More options state survive the whole-editor innerHTML re-render (`AC:338`, R1).
- arch-lens-design: whether the editor leaves the shared `openModal` (`ui.js:161`) or gets a new size, and the `fieldShown` hidden-by-navigation vs not-applicable split (R2).
- arch-lens-design: where the pre-check rules live, and how they share code with `toAutomation`'s `invalidAt` checks (`VA:1861`).
- arch-lens-runtime: the two calls in "Save and run" (`automation_save` then `automation_run_now`), what happens on a revision conflict between them, and a run that starts on a flow saved off (`AC:284`).

## Not verified

- Whether every one of the 14 template entries opens in the new rail with the right step set. This needs a per-template render check (the e2e suite covers "six templates", `workspace-e2e.mjs:3438`).
- The 4.5:1 target for each hint colour pair in both themes. Only the light `--ws-faint` on `#FBFBFB` (2.75:1) and `--ws-muted` (5.55:1) are measured, from the analysis's usability report.
- Whether the step-circle clipping is a WKWebView-only bug that a rail would remove. It was not reproduced in Chromium, per the analysis. Deciding it needs a run in the app's webview.
- Whether any template other than Budget requests has a mix of approves-request and plain outcomes. Only `flow-templates.js` was searched.
