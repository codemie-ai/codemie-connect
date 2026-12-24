# Workflow editor: wide panel with a step rail — Story

**Date**: 2026-12-22
**Status**: Approved
**Architecture review**: intent, 2026-12-22, 00a6ab5c5c7c
**Ticket**: —
**Mockup**: mockup.html — clickable mockup; style from ui/codemie-tokens.css, ui/workspace/workspace.css

---

## Context

- The workflow editor opens in a 720px dialog. Every step is a card that opens expanded with all its options, so the Budget requests editor is about 7,500px tall. Steps that don't apply stay in the page, hidden.
- The editor is redrawn in full on every structural change. Only the scroll position and focus come back after a redraw, and there is no idea of a "selected step".
- Saving sends the workflow to the app's core, which checks it, stops at the first problem and says "automation". The editor maps that one message onto one field. The only per-step marker today is the amber "unresolved" flag left by Build steps.
- Sending ("Ask me" / send automatically) is a choice on each outcome. Run now works only on a saved workflow, and it is hidden for workflows that only track items.
- The usability review found broken stage and section rows (move and delete buttons drop onto their own lines), "+ + Add step", "Help me write" overlapping its text box, a "DO" label that doesn't read as a heading, "Model of the default route" as jargon, and light-theme hints at 2.75:1 contrast. The editor is used by all 14 templates, Custom included.

---

## Complexity

**Size**: M (20/36) · **Recommended flow**: sdlc-standard

UI only, in one repository, but it reshapes the whole editor (rail, selected step, error targeting through a full redraw) and rewrites many tests tied to its markup; top of the M band, about 3–5 days.

---

## Story

**As a** Connect user who builds and edits workflows, **I want** an editor that shows my workflow as a short list of steps and opens one step at a time **so that** I can understand, fix and save a workflow without scrolling through every option of every step.

---

## Background

Workflows have grown into many building blocks: channels, tracking, working hours, outcomes, relevance and briefings. The editor shows all of them at once in a small dialog. People lose their place, can't tell which step a field belongs to, and find problems one save at a time. This matters now because the new building blocks have just shipped, and the editor is the only way to use them.

---

## Acceptance Criteria

- [ ] AC1: Given any workflow (a template or a custom one), when I open it, then the editor fills most of the window. The workflow's name sits in its header and is marked like a field when it is missing. It has a rail on the left listing "Describe the flow" first, then each step numbered with a plain sentence title (for example "When: an Outlook mail arrives from a sender", "Do: add a card on Today"), then an "Add step" control. The form of the selected step is on the right, and the first step is selected.
- [ ] AC2: Given the editor is open, when I pick a step in the rail or use Previous / Next under the form, then that step's form shows on the right. The rail marks it as selected, and my unsaved edits in the other steps are kept.
- [ ] AC3: Given I change a field, when the change alters what the step does, then that step's title in the rail updates to match as I type, without losing focus or my place in the form.
- [ ] AC4: Given a step has advanced options (the Claude profile and model, the workflow's own working hours, catch-up on a missed run, relevance examples, pattern filters and matching by meaning), when its form opens, then those options are behind a closed "More options" control that shows how many are set. The essential fields show first.
- [ ] AC5: Given the model is left on the default, when I look at it, then it reads "Same as default (<model name>)", or "Same as default (<profile name>)" when the model is not known, and never "Model of the default route".
- [ ] AC6: Given a workflow has outcomes that can send replies, when I open the outcomes, then a single "When sending replies" setting (Ask me first / Send automatically) shows under the outcomes and applies to every outcome that sends. Given an existing workflow whose outcomes are set differently, then it reads "Mixed: set per outcome", and each outcome's own choice is under More options. An outcome ticked "Approves a request" always waits for me, does not count towards Mixed, and the setting says so. When the workflow rules out sending automatically (for example it reads Teams channels), "Send automatically" is shown off with the reason. An outcome added later takes the setting's value. Saving keeps each outcome's choice exactly as set. "Mixed" cannot be picked; picking Ask me first or Send automatically applies it to every outcome that sends. Ticking "Approves a request" sets that outcome to Ask me first. An outcome added while the setting reads Mixed starts on Ask me first.
- [ ] AC7: Given I try to save, when the editor finds required things missing — every rule the app checks that depends only on the form (for example an empty From, an unnamed stage, a step with no source) — then the save does not go ahead, a short note by the Save button says "Fix <n> problems to save", and the editor jumps to the first problem. Each problem shows under its own field in one plain sentence that says "workflow" where it names the workflow, with the field outlined and marked Required. Each step with problems carries a count badge in the rail, its subtitle names the first problem, and the footer shows "<n> problems to fix". No error banner sits at the top of the form. While I build, no problem is flagged; problems show only after a Save attempt, except one the app itself refused. The "Fix <n> problems to save" note stays after a failed Save and its count updates as I fix things. A missing value in a step title shows as a faint placeholder (for example "no sender yet", "unnamed stage"); only the rail subtitle and badge are red. A missing workflow name shows under the name field in the header and counts in the footer, with no rail badge. Messages read as in the mockup, for example "Give this Done stage a name." under the field and "Name stage 4 (Done)" in the rail.
- [ ] AC8: Given problems are showing, when I press "Go to next problem" in the footer or pick a marked step in the rail, then the editor selects that step, opens More options if the field is inside it, and puts the cursor in the field; pressing "Go to next problem" again moves on to the following problem. "Go to next problem" starts from the last problem I visited (by Save, the button or the rail) and goes back to the first after the last. Picking a rail step that has problems opens it with the cursor in its first problem field.
- [ ] AC9: Given the editor's own checks pass but the app still refuses the save for another reason, when the message comes back, then it shows under the matching field, counts in the footer, its step is marked in the rail, the editor jumps to it, and nothing is lost.
- [ ] AC10: Given I fix a problem, when the field becomes valid, then its message, the rail badge count and the footer count update at once, without another save.
- [ ] AC11: Given a workflow that runs by hand (not one that only tracks, nor one with outcomes), when I press "Save and run" in the footer, then it saves with the same checks as Save and runs the workflow once. The result shows as Run now on the list shows it. If the save succeeds but the run does not start (for example no Claude is chosen, or I cancel the choice), the editor closes and says "Saved. Not run: <reason>". Given a workflow that only tracks, then "Save and run" is not offered. Nor is it for a workflow with outcomes: it needs an email to decide on, so it is tried by testing it on a recent one. "Save and run" first offers the same Claude choice Run now offers on the list; cancelling it gives "Saved. Not run: you cancelled the choice of Claude."
- [ ] AC12: Given the Track stages or Briefing sections, when I look at a row, then its name, kind, move up, move down and delete sit on one line at the editor's narrowest supported width, in both themes.
- [ ] AC13: Given any step form, when I look at it, then "Add step" shows one plus sign, "Help me write" sits in the instructions label row without covering the text box, and each hint describes its control's current state (for example, no "Off" hint while the switch is on).
- [ ] AC14: Given the light theme, when I read hints and helper text in the editor or on any other screen that uses the shared hint colour, then they meet a contrast of at least 4.5:1. The shared light-theme hint colour becomes #6B6B6B (5.3:1 on white).
- [ ] AC15: Given the editor, when I look at its text, then labels, help text and step titles use the CodeMie typeface the rest of the app uses, and text boxes use the same font as text boxes on the app's other screens.
- [ ] AC16: Given I open an existing workflow and save it without changes, when it is saved, then the stored workflow is the same as the current editor saves it.
- [ ] AC17: Given I have unsaved changes, when I press Cancel or close the editor, then I am asked before they are thrown away, as today.
- [ ] AC18: Given I work only with the keyboard, when I move through the editor, then I can reach the rail, move between steps, open More options and reach the footer buttons, and focus is always visible. In the rail, Up and Down arrows move between steps.
- [ ] AC19: Given I used Build steps, when a step has a field Build couldn't fill, then that step carries the unresolved mark in the rail until the field is filled.
- [ ] AC20: Given a workflow the app would save, when I press Save, then the editor's own check never refuses it: each of its rules is tested against the app's own check on the same workflow.

---

## Out of Scope

- NG1: Any change to how workflows are stored, checked or run in the app's core, including its own messages. The editor's own checks come first; the core stays the final say. Follow-up story: the core lists every problem at once, in "workflow" wording, and the editor shows that list.
- NG2: Changing the app's typeface or the look of other screens (Inbox, Today, Settings, the workflow list, the template gallery), apart from the shared light-theme hint colour (AC14).
- NG3: New step types, new outcomes or new templates.
- NG4: Run now on the workflow list, which stays as it is.
- NG5: Describe / Build steps behaviour. Only its place moves, to the top of the rail.

---

## Decisions

- D1: How should the editor be laid out? → Option A, a wide panel with a step rail on the left and the selected step's form on the right (mockup-options.html, Q1) — user
- D2: How does "show every problem at once" work without changing the core? → The editor checks required fields itself before saving and marks all of them; the core keeps the final say, and anything it still refuses shows at its field — user
- D3: One sending setting or one per outcome? → One "When sending replies" setting under the outcomes for every outcome that sends; "Mixed: set per outcome" for older workflows, with each outcome's choice under More options; saved records unchanged — user
- D4: Run now inside the editor? → A "Save and run" footer button that saves with the same checks, then runs once; hidden for workflows that only track — user; also hidden for workflows with outcomes, which need an email — user, 2026-12-24
- D5: Typeface inside the editor? → Keep the CodeMie look the rest of the app uses; the mockup's sans type is not taken — user
- D6: How many templates are covered? → All 14 in the app today, not "ten" — proposed by PO: the template list in the code has 14 entries (technical-analysis.md)
- D7: How does the single sending setting treat approval outcomes and workflows that can't send automatically? → Approval outcomes always wait and don't count towards Mixed; a workflow that rules out sending automatically shows that option off with the reason; new outcomes take the setting's value (AC6) — proposed by PO: architecture review
- D8: What does "Save and run" do when the save works but the run doesn't start? → The editor closes and says "Saved. Not run: <reason>" (AC11) — proposed by PO: architecture review
- D9: What is a "no change" save compared against? → What the current editor saves, which already rewrites some records on purpose (AC16) — proposed by PO: architecture review
- D10: How are fields Build steps couldn't fill found when only one step shows? → The rail marks those steps until the fields are filled (AC19) — proposed by PO: architecture review
- D11: Should the core report every problem at once? → Not in this story: the editor covers every form-only rule, tested never to be stricter than the core, and the core change is a named follow-up — user
- D12: Which font for the editor's text boxes? → The same as text boxes on the app's other screens; everything around them stays CodeMie monospace (AC15) — user
- D13: Fix the light-theme hint colour only in the editor or app-wide? → The shared colour, for every screen (AC14) — user
- D14: How are save problems shown? → At their fields, as a count badge in the rail and "<n> problems to fix" with "Go to next problem" in the footer; no banner at the top of the form (AC7–AC10) — user
- D15: Details the accepted mockup settles (when problems show, next-problem order, placeholders, wording, sending details, Save and run cancel, hint colour, rail arrows) → as drawn in mockup.html, written into AC6–AC8, AC11, AC14, AC18 — user

---

## Open Questions

- None

---

## Sources

- Mockup options: `mockup-options.html` (Q1, Option A chosen)
- Usability review of the current editor, 2026-12-22 (screens captured in the browser test setup with test data)
