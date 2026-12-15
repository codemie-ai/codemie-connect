# Verification scenarios — workflow-editor-ai

12 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| workflow-editor-ai_TC_001 | New workflow editor shows Describe the flow above the step pipeline with only steps in use | P1 | e2e_ui | AC1 |
| workflow-editor-ai_TC_002 | Build steps fills the budget flow and saves nothing | P1 | e2e_ui | AC2 |
| workflow-editor-ai_TC_003 | An ambiguous person is left empty, highlighted, with a hint naming what the description said | P1 | e2e_ui | AC3 |
| workflow-editor-ai_TC_004 | Help me write on Decide instructions offers a suggestion; Keep mine keeps, Accept replaces | P1 | e2e_ui | AC4 |
| workflow-editor-ai_TC_005 | Help me write on an outcome's When it applies and reply instruction changes only that outcome on Accept | P2 | e2e_ui | AC4 |
| workflow-editor-ai_TC_006 | A failed Help me write run shows an inline message and leaves the text | P2 | e2e_ui | AC4 |
| workflow-editor-ai_TC_007 | A Weekdays 09:00, read, Today card workflow shows only When, Read and Do and saves today's record shape | P1 | e2e_ui | AC5 |
| workflow-editor-ai_TC_008 | A workflow created in the editor saves off; turning it on adds its Today card | P1 | e2e_ui | AC6 |
| workflow-editor-ai_TC_009 | Editing an enabled workflow keeps it on | P2 | e2e_ui | AC6 |
| workflow-editor-ai_TC_010 | Build failure or a blank description leaves the form unchanged and says why | P1 | e2e_ui | AC7 |
| workflow-editor-ai_TC_011 | Outcomes are editable with only Ask me sending; adding Outcomes clears report and reply | P2 | e2e_ui | AC8 |
| workflow-editor-ai_TC_012 | An outcomes.<i> error focuses that outcome's card and a checks error the Check card | P2 | e2e_ui | AC8 |

### workflow-editor-ai_TC_001 — New workflow editor shows Describe the flow above the step pipeline with only steps in use

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Press New workflow / report → The editor opens with a 'Describe the flow' box and '✦ Build steps' above the step pipeline
2. Look at the visible step cards → When and Do show in pipeline order; steps not in use (Check, Decide, Outcomes) are hidden
3. Open '+ Add step' on a schedule workflow → It offers Read only (Check and Outcomes need a mail trigger)
4. Switch the trigger to a mail trigger and open '+ Add step' → It offers Check and Outcomes; choosing Outcomes shows an Outcomes card

- Verification: spec Behavior 'Pipeline', AC1: DOM order and visibility of the step cards and the Add step menu items
- Disposition: automate — run by verification

### workflow-editor-ai_TC_002 — Build steps fills the budget flow and saves nothing

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Type the budget flow description in 'Describe the flow' and press '✦ Build steps' → automation_describe is called with the description, chat ids and offered checks
2. Look at the filled pipeline → Mail trigger, subject-only keyword 'budget', 'I'm in To', reads, the projects check, three outcomes with conditions and reply instructions, and the @mention Maria with her address
3. Check what the bridge received → No automation_save was sent; the dialog stays open

- Verification: spec 'Build steps', AC2: field values after Build and the recorded bridge calls
- Disposition: automate — run by verification

### workflow-editor-ai_TC_003 — An ambiguous person is left empty, highlighted, with a hint naming what the description said

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Build the budget flow whose description names 'Olga' (two Olgas are known) → The second outcome's mention is empty, not a guessed address
2. Look at that field → It is marked unresolved and shows 'Description said: Olga' with both candidates

- Verification: spec 'Grounding', AC3: unresolved marker, hint text and select value
- Disposition: automate — run by verification

### workflow-editor-ai_TC_004 — Help me write on Decide instructions offers a suggestion; Keep mine keeps, Accept replaces

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. In a built outcome workflow, type own Decide instructions and press '✦ Help me write' → A suggestion appears beside the text with Accept and Keep mine; the text is unchanged
2. Press Keep mine → The suggestion is gone and the text is still the user's
3. Press Help me write again, then Accept → The instructions now hold the suggestion

- Verification: spec 'Help me write', AC4: textarea value before and after each choice
- Disposition: automate — run by verification

### workflow-editor-ai_TC_005 — Help me write on an outcome's When it applies and reply instruction changes only that outcome on Accept

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Press '✦ Help me write' beside outcome 1's 'When it applies' → A suggestion appears for that field with Accept / Keep mine
2. Press Accept → Outcome 1's condition holds the suggestion; other outcomes are unchanged
3. Press Help me write beside outcome 2's reply instruction, then Accept → Only outcome 2's reply instruction changes

- Verification: spec 'Help me write', AC4: outcome textarea values
- Disposition: automate — run by verification

### workflow-editor-ai_TC_006 — A failed Help me write run shows an inline message and leaves the text

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Make the Help run fail and press '✦ Help me write' on Decide instructions → An inline 'Couldn't write a suggestion' message shows with the reason
2. Look at the instructions → The user's text is unchanged; no Accept is offered

- Verification: spec 'Help me write' failure sentence
- Disposition: automate — run by verification

### workflow-editor-ai_TC_007 — A Weekdays 09:00, read, Today card workflow shows only When, Read and Do and saves today's record shape

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Open the '09:00 Daily plan' template → The pipeline shows only When, Read and Do
2. Save → automation_save gets a schedule trigger at 09:00 on weekdays with reads and Today delivery, the same shape as before

- Verification: spec AC5: visible steps and the saved record
- Disposition: automate — run by verification

### workflow-editor-ai_TC_008 — A workflow created in the editor saves off; turning it on adds its Today card

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Create and save a workflow from a template → automation_save has enabled false; the row shows off; no Today card is added
2. Turn the workflow on with its switch → automation_toggle enabled true; the active layout now holds the Automation results card

- Verification: spec 'Off on create', AC6: saved record, row state and workspace layout
- Disposition: automate — run by verification

### workflow-editor-ai_TC_009 — Editing an enabled workflow keeps it on

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Open an existing enabled workflow, change its name and save → automation_save has enabled true

- Verification: spec 'Off on create': editing keeps the record's state
- Disposition: automate — run by verification

### workflow-editor-ai_TC_010 — Build failure or a blank description leaves the form unchanged and says why

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Type a name and instructions, make Build fail, press '✦ Build steps' → Inline 'Couldn't build the steps' with the reason shows
2. Look at the form → Name and instructions are as typed; nothing was saved
3. Clear the description and press Build steps → The validation reason shows and the form is unchanged

- Verification: spec 'Build steps' failure, AC7
- Disposition: automate — run by verification

### workflow-editor-ai_TC_011 — Outcomes are editable with only Ask me sending; adding Outcomes clears report and reply

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. After Build, edit outcome 1's name, condition, reply instruction and mention → The edits are kept and Save sends them in outcomes[0]
2. Look at Sending → 'Ask me' is selected; 'Send automatically' is shown disabled
3. On a mail workflow with Publish a report on, add the Outcomes step → Report and Reply or post leave Do; Today, notification and vault note remain

- Verification: spec 'Outcomes editable' and 'Pipeline', AC8
- Disposition: automate — run by verification

### workflow-editor-ai_TC_012 — An outcomes.<i> error focuses that outcome's card and a checks error the Check card

**Preconditions**

- Connect window opened against the mocked native bridge with the contract fixtures
- Automations page, Workflows tab

1. Save a built outcome workflow when native answers a validation error on outcomes.1 → The error shows in outcome 2's card and focus moves there
2. Save when native answers a validation error on checks → The error shows in the Check card

- Verification: spec 'Form model' errorTarget mapping, AC8
- Disposition: automate — run by verification

