# Verification scenarios — workflow-editor-ux

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| workflow-editor-ux_TC_001 | Template opens as a wide panel with the name in the header, a rail and the first step selected | P1 | e2e_ui | AC1 |
| workflow-editor-ux_TC_002 | Picking steps and Previous / Next keep unsaved edits in other steps | P1 | e2e_ui | AC2 |
| workflow-editor-ux_TC_003 | Rail title follows typing without losing focus | P1 | e2e_ui | AC3 |
| workflow-editor-ux_TC_004 | Advanced options sit behind a closed More options with a count; default model wording | P2 | e2e_ui | AC4, AC5 |
| workflow-editor-ux_TC_005 | One When sending replies setting drives every outcome that sends | P1 | e2e_ui | AC6 |
| workflow-editor-ux_TC_006 | A failed Save shows every problem at once and Go to next problem cycles | P1 | e2e_ui | AC7, AC8, AC10 |
| workflow-editor-ux_TC_007 | A refusal from the core shows at its field and does not lose the draft | P1 | e2e_ui | AC9 |
| workflow-editor-ux_TC_008 | Save and run saves then runs; cancelling the Claude choice saves without running; track-only hides it | P1 | e2e_ui | AC11 |
| workflow-editor-ux_TC_009 | All 14 templates fit the narrowest width in both themes; stage and section rows on one line | P1 | e2e_ui | AC12, S1 |
| workflow-editor-ux_TC_010 | Editor polish: one plus on Add step, Help me write in the label row, hint colour and typeface | P2 | e2e_ui | AC13, AC14, AC15 |
| workflow-editor-ux_TC_011 | Saving an existing workflow unchanged stores the same workflow | P1 | e2e_ui | AC16 |
| workflow-editor-ux_TC_012 | Each way to close asks before discarding a changed draft and closes an unchanged one | P1 | e2e_ui | AC17, S4 |
| workflow-editor-ux_TC_013 | Keyboard reaches the rail, moves with Up and Down, opens More options and reaches the footer with visible focus | P1 | e2e_ui | AC18 |
| workflow-editor-ux_TC_014 | Build steps marks a step it could not fill as unresolved until the field is filled | P2 | e2e_ui | AC19 |
| workflow-editor-ux_TC_015 | Other dialogs that use openModal keep their markup | P2 | e2e_ui | S2 |

### workflow-editor-ux_TC_001 — Template opens as a wide panel with the name in the header, a rail and the first step selected

**Preconditions**

- the workspace UI on the mocked bridge, 1000 px wide, Automations > Workflows

1. open the Budget requests template → the editor fills most of the window; the name field sits in the header
2. read the rail → Describe the flow first, then numbered steps with sentence titles such as 'When: an Outlook mail arrives from a sender'
3. read the selection → the first step is selected and only its form shows
4. open the Custom workflow template (it has steps left to add) → an Add step control follows the numbered steps and the first step is selected

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC1
- Disposition: automate — run by verification

### workflow-editor-ux_TC_002 — Picking steps and Previous / Next keep unsaved edits in other steps

**Preconditions**

- Budget requests template open in the editor

1. edit a reply instruction in Outcomes → the field holds the edit
2. pick Do in the rail, then Previous and Next → each step's form shows and the rail marks it selected
3. return to Outcomes → the edit is still there

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC2
- Disposition: automate — run by verification

### workflow-editor-ux_TC_003 — Rail title follows typing without losing focus

**Preconditions**

- Budget requests template open, step Match selected

1. type a sender into the sender field → the Match title in the rail names the sender as typed
2. check the focus → the cursor stays in the sender field at the end of the text

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC3
- Disposition: automate — run by verification

### workflow-editor-ux_TC_004 — Advanced options sit behind a closed More options with a count; default model wording

**Preconditions**

- Budget requests template open

1. open the Match and Decide steps → their advanced options are inside a closed More options control that shows how many are set
2. look at the model control → it reads 'Same as default (<name>)' and the editor never shows 'Model of the default route'

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC4, AC5
- Disposition: automate — run by verification

### workflow-editor-ux_TC_005 — One When sending replies setting drives every outcome that sends

**Preconditions**

- Budget requests template open, Outcomes selected

1. read the setting → Ask me first / Send automatically, and Mixed is not pickable
2. set one outcome's own choice differently under More options → the setting reads 'Mixed: set per outcome'
3. pick Send automatically → every outcome that sends follows; the outcome ticked Approves a request stays Ask me first
4. add an outcome → it takes the setting's value; the selected step and rail scroll survive the redraw

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC6, spec S3
- Disposition: automate — run by verification

### workflow-editor-ux_TC_006 — A failed Save shows every problem at once and Go to next problem cycles

**Preconditions**

- a new Custom workflow open with nothing filled in

1. before saving → no problem is flagged
2. press Save → the save does not go ahead; 'Fix <n> problems to save' by Save, '<n> problems to fix' in the footer, the name marked Required, rail badges on steps with problems, no banner
3. press Go to next problem repeatedly → the cursor moves to each problem field in turn and wraps to the first after the last
4. fix the name → its message goes and both counts drop at once without another Save

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC7, AC8, AC10
- Disposition: automate — run by verification

### workflow-editor-ux_TC_007 — A refusal from the core shows at its field and does not lose the draft

**Preconditions**

- the mocked core refuses the save with a field error while the editor's own checks pass

1. fill a valid workflow and press Save → the core's message shows under the matching field, counts in the footer, its step is marked in the rail and selected
2. look at the draft → nothing typed is lost and the editor stays open

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC9
- Disposition: automate — run by verification

### workflow-editor-ux_TC_008 — Save and run saves then runs; cancelling the Claude choice saves without running; track-only hides it

**Preconditions**

- no default Claude chosen for one case; Claude chosen for the other

1. with Claude chosen, fill a workflow and press Save and run → it saves, then runs once, and the editor closes
2. with no Claude chosen, press Save and run and cancel the Claude choice → the workflow is saved, not run, and the toast reads 'Saved. Not run: you cancelled the choice of Claude.'
3. open a workflow that only tracks → Save and run is not offered

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC11
- Disposition: automate — run by verification

### workflow-editor-ux_TC_009 — All 14 templates fit the narrowest width in both themes; stage and section rows on one line

**Preconditions**

- dark and light themes, 1000 px wide

1. open each of the 14 templates and every step → no horizontal overflow in the panel, rail, pane or footer and no console error
2. look at the Track stage rows and Briefing section rows → name, kind, move up, move down and delete sit on one line

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC12, spec S1
- Disposition: automate — run by verification

### workflow-editor-ux_TC_010 — Editor polish: one plus on Add step, Help me write in the label row, hint colour and typeface

**Preconditions**

- Custom workflow open, light theme

1. read Add step → one plus sign
2. look at Help me write in the Do step → it sits in the label row and does not overlap the text box
3. read the hint colour → #6B6B6B on white (at least 4.5:1)
4. compare fonts → labels use the app's typeface and text boxes the same font as text boxes elsewhere

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC13, AC14, AC15
- Disposition: automate — run by verification

### workflow-editor-ux_TC_011 — Saving an existing workflow unchanged stores the same workflow

**Preconditions**

- an existing saved workflow in the list

1. open it and press Save without changes → the save request carries the same fields as the stored workflow

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC16
- Disposition: automate — run by verification

### workflow-editor-ux_TC_012 — Each way to close asks before discarding a changed draft and closes an unchanged one

**Preconditions**

- a workflow open in the editor

1. unchanged: Cancel, Close, Escape, backdrop → each closes at once
2. changed: Cancel, Close, Escape, backdrop → each asks 'Discard your changes?' and Keep editing keeps the edit

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC17, spec S4
- Disposition: automate — run by verification

### workflow-editor-ux_TC_013 — Keyboard reaches the rail, moves with Up and Down, opens More options and reaches the footer with visible focus

**Preconditions**

- Budget requests template open

1. Tab from the name field into the rail → a rail step gets visible focus
2. press Down and Up → the selection moves between steps
3. reach More options and press Enter → it opens with visible focus
4. Tab through the footer → every footer button gets visible focus

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC18
- Disposition: automate — run by verification

### workflow-editor-ux_TC_014 — Build steps marks a step it could not fill as unresolved until the field is filled

**Preconditions**

- a new workflow open; the mocked Build answers with a flow that leaves a field unfilled

1. describe the flow and press Build steps → the step with the unfilled field carries the unresolved mark in the rail
2. fill the field → the mark goes

- Verification: browser harness on a mocked native bridge (fakes only); expected results from story AC19
- Disposition: automate — run by verification

### workflow-editor-ux_TC_015 — Other dialogs that use openModal keep their markup

**Preconditions**

- the workspace UI on the mocked bridge

1. open another openModal dialog (a new workflow rule or task) and the discard confirm → it keeps the h2 title header, one error line and a footer with Cancel and one submit button, without the panel's class
2. run the harness's existing .ws-modal[open] checks → they pass

- Verification: browser harness on a mocked native bridge (fakes only); expected results from spec S2
- Disposition: automate — run by verification

