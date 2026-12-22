# Verification scenarios — flow-blocks-briefing-templates

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| flow-blocks-briefing-templates_TC_001 | New workflow offers the ten templates and no SLA watchdog | P1 | e2e_ui | AC4 |
| flow-blocks-briefing-templates_TC_002 | Budget requests template pre-fills checks, outcomes, move-to stages and Track, and is editable | P1 | e2e_ui | AC4, AC5 |
| flow-blocks-briefing-templates_TC_003 | Client support channels template tracks support channels within working hours and starts no Claude run | P1 | e2e_ui | AC4 |
| flow-blocks-briefing-templates_TC_004 | Relevant-only channels template is a weekday schedule with chosen channels and a relevance description | P1 | e2e_ui | AC4 |
| flow-blocks-briefing-templates_TC_005 | Morning briefing links its flow sections to saved flows once and asks when it cannot tell | P1 | e2e_ui | AC1, AC4 |
| flow-blocks-briefing-templates_TC_006 | A briefing section whose flow is switched off is marked in the editor | P2 | e2e_ui | AC4 |
| flow-blocks-briefing-templates_TC_007 | A briefing without a Group chats section saves without a prompt | P1 | e2e_ui | AC3 |
| flow-blocks-briefing-templates_TC_008 | The Briefing step adds, moves and removes sections, at most ten | P2 | e2e_ui |  |
| flow-blocks-briefing-templates_TC_009 | The Tracked filter shows the red flag chip and opening the flagged item offers Clear | P1 | e2e_ui | AC6 |
| flow-blocks-briefing-templates_TC_010 | Today lists the flagged item with the red chip and Clear removes the flag | P1 | e2e_ui | AC6 |
| flow-blocks-briefing-templates_TC_011 | A briefing run shows Connect's sections with linked item lines and a task line | P1 | e2e_ui | AC1, AC3 |
| flow-blocks-briefing-templates_TC_012 | Describe lays its answer over the Budget requests base template | P2 | e2e_ui | AC4 |
| flow-blocks-briefing-templates_TC_013 | Saved SLA watchdog and old Morning brief flows still open and save unchanged | P1 | e2e_ui | AC4, AC7 |
| flow-blocks-briefing-templates_TC_014 | A briefing run in the real app composes each item once over the window, with no Claude call without Group chats | P1 | e2e_ui | AC1, AC2, AC3 |
| flow-blocks-briefing-templates_TC_015 | A budget mail in the real app is held, moves on the approved send, and flags a set without approval | P1 | e2e_ui | AC5, AC6 |

### flow-blocks-briefing-templates_TC_001 — New workflow offers the ten templates and no SLA watchdog

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in

1. open Automations, Workflows tab → the template grid shows
2. read the template cards in order → exactly: 09:00 Daily plan & prep, Friday weekly wins, Pre-meeting dossier, After the meeting: tasks, Daily chats digest, Budget requests, Client support channels, Relevant-only channels, Morning briefing, Custom workflow; no SLA watchdog

- Verification: spec Approach 8: template card names and ids in the grid
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_002 — Budget requests template pre-fills checks, outcomes, move-to stages and Track, and is editable

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in

1. open the Budget requests template → the inline check set 'Budget request fields' is created or reused (pattern, three required fields, plain-words owner approval)
2. look at the outcomes → three outcomes, all Ask me; Approve is ticked 'approves a request', mentions the operator and cannot be sent automatically; each has its After this reply, move to stage
3. look at Track → needs you, waiting for the operator, waiting for the requester, budget set; closing phrase 'budget set'; Critical on
4. rename it, add a sender domain, save → the saved flow keeps every template block with the edits; reopening the template reuses the same check set

- Verification: spec Approach 8 Budget requests; automation_save payload and check_set_save calls
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_003 — Client support channels template tracks support channels within working hours and starts no Claude run

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in

1. open the Client support channels template → the prompt is marked optional; the track limit reads 240
2. save it → channel name rule ends with 'support', 240 working-minute limit, Mon-Fri 09:00-19:00, mentions at once, empty prompt

- Verification: spec Approach 8 Client support channels; saved payload
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_004 — Relevant-only channels template is a weekday schedule with chosen channels and a relevance description

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in

1. open the Relevant-only channels template → relevance is on with its description and the 'Teams channels I choose' picker is shown
2. save it → weekday schedule, relevance description, report and Today delivery

- Verification: spec Approach 8 Relevant-only channels; saved payload
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_005 — Morning briefing links its flow sections to saved flows once and asks when it cannot tell

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in
- saved flows: one Budget requests, one Client support channels (switched off), two Relevant-only

1. open the Morning briefing template → 08:00 weekdays, catch up on; sections Critical, Clients, Needs reply, Tasks due, Relevant, Group chats, FYI
2. look at the flow sections → Critical and Clients point at the one saved flow of their template; Relevant (two candidates) says 'Choose a flow'
3. choose a Relevant flow and save → briefing.sections store the chosen flow ids in order; no other read.* is saved

- Verification: spec Approach 8 Morning briefing, 'Linking sections to flows'
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_006 — A briefing section whose flow is switched off is marked in the editor

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in
- the saved Client support channels flow is switched off

1. open the Morning briefing template → the Clients section shows 'Client support channels is off'

- Verification: spec Approach 8 'A missing or switched-off flow'
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_007 — A briefing without a Group chats section saves without a prompt

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in

1. open Morning briefing, remove the Group chats section and clear the instructions → the instructions field is labelled optional
2. save → the save goes through with an empty prompt and six sections, none reading chats

- Verification: spec AC3 and Approach 4 'Starting a run'; the mock answers save validation as rules.rs does for this case
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_008 — The Briefing step adds, moves and removes sections, at most ten

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in

1. open Morning briefing and move the first section down, then back up → the order follows each move
2. add sections up to ten → Add section is no longer offered at ten
3. remove one → Add section is offered again

- Verification: spec New data shapes: briefing.sections 1-10; editor controls from the diff
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_009 — The Tracked filter shows the red flag chip and opening the flagged item offers Clear

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in
- a tracked item at its done stage with trackedFlag 'unapproved', rows taken from the native contract fixture changes-tracked-flag.json

1. open Inbox and turn on the Tracked filter → the item shows a red 'Set without your approval' chip
2. open the flagged item → its conversation opens in the reader with the chip and a Clear button

- Verification: spec Approach 7 'What the user sees' and 'Clearing'
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_010 — Today lists the flagged item with the red chip and Clear removes the flag

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in
- the same flagged item as TC_009

1. open Today → the Tracked section shows the item with the red chip and '1 set without your approval'
2. open the item from Today → its conversation opens in the reader with the chip and Clear
3. press Clear → tracked_flag_clear is sent for the item, no notification, and the chip leaves the reader and Today

- Verification: spec Approach 7; AC6 'until the user clears it'
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_011 — A briefing run shows Connect's sections with linked item lines and a task line

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in
- the Morning briefing flow and its run answer from the native contract fixtures automation-briefing.json and automation-run-briefing.json

1. run the briefing and open the run → sections Critical, Needs reply, Tasks due and FYI show, with no empty Group chats section
2. look at the lines → the flagged item reads 'Set without your approval'; message lines are link buttons; the task line opens the task; no raw links

- Verification: spec Approach 4 'Who writes it'; AC1 empty sections left out
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_012 — Describe lays its answer over the Budget requests base template

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in
- automation_describe answers from the native contract fixture automation-describe-base-template.json

1. start a new workflow, describe a budget-request flow and Build steps → Track, the approves-a-request tick and move-to stages come in; the 'Budget request fields' set is created or reused
2. save → templateId is budget-requests; Track has four stages; every outcome is Ask me

- Verification: spec Approach 9 Describe
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_013 — Saved SLA watchdog and old Morning brief flows still open and save unchanged

**Preconditions**

- the real ui/ served locally against the project's mocked native bridge (ui/test/browser harness), isolated fixture data, no Microsoft sign-in
- saved flows of templateId sla-watchdog and morning-brief in the old shape

1. open each from the Workflows list and save without edits → no Briefing step; trigger, read, prompt, deliver and templateId come back as they were, with no new fields

- Verification: spec AC4 last bullet and AC7
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_014 — A briefing run in the real app composes each item once over the window, with no Claude call without Group chats

**Preconditions**

- the native app with an isolated data folder (CODEMIE_WORKSPACE_TEST_DIR) and fake Graph data

1. run a briefing whose sections overlap (a flow item that is also a Needs reply message) → the item appears once, in the first section; empty sections are left out
2. run again without new messages → tracked, flagged and due items repeat; stream items do not
3. run a briefing with no Group chats section; then one whose chats summary fails → no Claude call; the failed summary reads 'Chats summary unavailable' while the other sections deliver

- Verification: spec AC1-AC3; run.rs and briefing.rs through the running app
- Disposition: automate — run by verification

### flow-blocks-briefing-templates_TC_015 — A budget mail in the real app is held, moves on the approved send, and flags a set without approval

**Preconditions**

- the native app with an isolated data folder and Graph fakes; no real mail sent

1. a matching budget mail arrives → the check set runs, an outcome is chosen and its reply is held for approval
2. approve and send the reply → the run is stamped replySentAt and the item moves to that outcome's move-to stage on the next own message
3. a closing reply sets it without an approved approve-outcome reply → the item shows 'Set without your approval'

- Verification: spec AC5, AC6; approval.rs, engine.rs, twin/digest.rs through the running app
- Disposition: automate — run by verification

