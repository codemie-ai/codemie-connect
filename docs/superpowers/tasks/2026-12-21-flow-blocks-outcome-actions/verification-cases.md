# Verification scenarios — flow-blocks-outcome-actions

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| flow-blocks-outcome-actions_TC_001 | A new outcome on a mail flow defaults to Ask me and saves without the new fields | P1 | e2e_ui | AC6, AC8 |
| flow-blocks-outcome-actions_TC_002 | Choosing Send automatically shows the plain warning and the Add a task switch saves addTask | P1 | e2e_ui | AC7, AC1 |
| flow-blocks-outcome-actions_TC_003 | An outcome ticked approves a request can never be set to Send automatically | P1 | e2e_ui | AC7 |
| flow-blocks-outcome-actions_TC_004 | Send automatically is refused on channel flows and on flows reading the knowledge vault or extra folders | P1 | e2e_ui | AC7 |
| flow-blocks-outcome-actions_TC_005 | Add a task is offered only on a flow that tracks | P2 | e2e_ui | AC7 |
| flow-blocks-outcome-actions_TC_006 | A tracked Inbox row whose latest run sent automatically shows Sent automatically | P2 | e2e_ui | AC5 |
| flow-blocks-outcome-actions_TC_007 | An outcome set to Send automatically sends one reply-all mail after the 60 s settle once every check passes | P1 | e2e_cli | AC4, AC5 |
| flow-blocks-outcome-actions_TC_008 | Validation refuses auto on ticked outcomes, channel flows and vault or extra-folder flows, addTask without Track and unknown send modes | P1 | e2e_cli | AC7 |
| flow-blocks-outcome-actions_TC_009 | Reply-To, new-recipient and could-not-run check holds become approval cards with their reasons | P1 | e2e_cli | AC4 |
| flow-blocks-outcome-actions_TC_010 | Every gate_and_dispatch hold applies to automatic outcome sends, and a switch to Ask me stops a send under way | P2 | e2e_cli | AC4 |
| flow-blocks-outcome-actions_TC_011 | Add a task creates one titled linked task, follows open, done, dismissed and deleted states, and completes when the item reaches done | P1 | e2e_cli | AC1, AC2 |
| flow-blocks-outcome-actions_TC_012 | A Communication Rule on Auto drafts instead of sending in a tracked mail, chat or channel conversation | P1 | e2e_cli | AC3 |
| flow-blocks-outcome-actions_TC_013 | A Build rebuild keeps a same-named outcome's send mode and both ticks, dropping the task tick without Track and auto where no longer allowed | P1 | e2e_cli | AC7, AC8 |
| flow-blocks-outcome-actions_TC_014 | Old outcomes, tasks and records without the new fields round-trip unchanged and contract fixtures are current | P2 | e2e_cli | AC8, AC5 |
| flow-blocks-outcome-actions_TC_015 | The full browser run shows no new failures beyond the known baseline | P2 | e2e_ui |  |

### flow-blocks-outcome-actions_TC_001 — A new outcome on a mail flow defaults to Ask me and saves without the new fields

**Preconditions**

- the workspace UI runs in Chromium against the project's mocked native bridge (ui/test/browser harness)
- no real Graph, mail or Teams calls are possible
- the workflow editor is open on a tracked mail outcome flow

1. add an outcome on the Outcomes step → its Sending select shows Ask me; no auto warning is shown
2. save the workflow → the saved outcome has sendMode ask_approval and no approvesRequest or addTask keys

- Verification: spec Approach 1 and 7: read the outcome card's select value and the automation_save payload recorded by the mock bridge
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_002 — Choosing Send automatically shows the plain warning and the Add a task switch saves addTask

**Preconditions**

- the workspace UI runs in Chromium against the project's mocked native bridge (ui/test/browser harness)
- no real Graph, mail or Teams calls are possible
- the editor is open on a tracked mail outcome flow

1. pick Send automatically on an outcome → a warning says the reply goes out without asking
2. turn on Add a task and save → the saved outcome has sendMode auto_confident and addTask true

- Verification: spec Approach 7: check the ws-auto-warning note and the automation_save payload
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_003 — An outcome ticked approves a request can never be set to Send automatically

**Preconditions**

- the workspace UI runs in Chromium against the project's mocked native bridge (ui/test/browser harness)
- no real Graph, mail or Teams calls are possible
- the editor is open on a tracked mail outcome flow

1. tick Approves a request on an outcome → the Send automatically option is disabled and the hint names the tick
2. choose Send automatically first, then tick Approves a request, and save → the saved outcome has approvesRequest true and sendMode ask_approval

- Verification: user decision Q1 and spec Approach 7: option disabled state, hint text, saved payload
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_004 — Send automatically is refused on channel flows and on flows reading the knowledge vault or extra folders

**Preconditions**

- the workspace UI runs in Chromium against the project's mocked native bridge (ui/test/browser harness)
- no real Graph, mail or Teams calls are possible
- outcome flows that read Teams channels, the knowledge vault, or an extra folder

1. open an outcome flow that reads a Teams channel → Send automatically is disabled and the hint says the flow involves Teams channels
2. open an outcome flow that reads the knowledge vault, then one with an extra folder → Send automatically is disabled and the hint names the vault or extra folders

- Verification: spec What can send without asking, Where it is not allowed: option disabled state and hint text
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_005 — Add a task is offered only on a flow that tracks

**Preconditions**

- the workspace UI runs in Chromium against the project's mocked native bridge (ui/test/browser harness)
- no real Graph, mail or Teams calls are possible
- a mail outcome flow without a Track step

1. open the Outcomes step of a flow without Track → no Add a task switch is shown on the outcome cards

- Verification: spec Approach 5 Who may add them: count of the task switch
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_006 — A tracked Inbox row whose latest run sent automatically shows Sent automatically

**Preconditions**

- the workspace UI runs in Chromium against the project's mocked native bridge (ui/test/browser harness)
- no real Graph, mail or Teams calls are possible
- a tracked mail row marked trackedAutoSent by native and one not marked

1. open the Inbox → the marked row's badge reads '<flow> · <stage> · Sent automatically'; the unmarked row's badge has no such suffix

- Verification: spec Approach 6: badge text of the tracked rows
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_007 — An outcome set to Send automatically sends one reply-all mail after the 60 s settle once every check passes

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the native tests for the auto-send path: sends when all checks pass, the posted body, the settle due time, ask-only runs due now → all pass: the faked Graph POST carries the mention anchor and Auto-Submitted / X-Auto-Response-Suppress; the run is due at arrival + 60 s; the run log records reply_sent

- Verification: cargo test over FakeRunner and Graph fakes; exit code and per-test result lines
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_008 — Validation refuses auto on ticked outcomes, channel flows and vault or extra-folder flows, addTask without Track and unknown send modes

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the native validation tests for the refused combinations → all pass: each save is refused naming the field

- Verification: cargo test of rules.rs validation; exit code and per-test result lines
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_009 — Reply-To, new-recipient and could-not-run check holds become approval cards with their reasons

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the native tests for the Reply-To, unknown-recipient, mention exemption, seen-earlier recipient, errored, failed and reused check cases → all pass: held cases make an approval card with their own reason, the exempt and seen-earlier cases send, a failed check does not hold, a reused result counts as ran

- Verification: cargo test over fakes; exit code and per-test result lines
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_010 — Every gate_and_dispatch hold applies to automatic outcome sends, and a switch to Ask me stops a send under way

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the native tests for caps, loop guard, quiet hours, active call, permission, mailing-list and large-list holds, collision lock, Stage 6 newer message, Autopilot off, workflow off, Ask me, low or missing confidence, risk flags, the switch after Stage 5 and a live user reply → all pass: each is held or sends nothing; the Stage 6 case shows 'New messages arrived before the reply was sent'

- Verification: cargo test over fakes; exit code and per-test result lines
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_011 — Add a task creates one titled linked task, follows open, done, dismissed and deleted states, and completes when the item reaches done

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the native task tests → all pass: title '<outcome>: <subject>', open creates nothing, done reopens, dismissed stays, deleted recreated at most once, done by message or manual move completes the task, undo or stage change never reopens it

- Verification: cargo test over fakes; exit code and per-test result lines
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_012 — A Communication Rule on Auto drafts instead of sending in a tracked mail, chat or channel conversation

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the native tracked-rule tests → all pass: tracked mail, chat and channel conversations draft; any stored item counts; untracked still sends; a workflow claim still wins

- Verification: cargo test over fakes; exit code and per-test result lines
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_013 — A Build rebuild keeps a same-named outcome's send mode and both ticks, dropping the task tick without Track and auto where no longer allowed

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the native describe rebuild tests → all pass: same-named outcomes keep sendMode, approvesRequest and addTask; addTask dropped without Track; auto dropped on a channel-reading rebuild

- Verification: user decision on rebuild; cargo test of describe.rs; exit code and result lines
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_014 — Old outcomes, tasks and records without the new fields round-trip unchanged and contract fixtures are current

**Preconditions**

- the native workspace engine runs under cargo test with FakeRunner and Graph endpoint fakes
- no live Microsoft tenant; live_* tests not run

1. run the round-trip, task_save, contract fixture and tracked-row auto-sent tests without UPDATE_CONTRACT_FIXTURES → all pass and no fixture file changes in git

- Verification: cargo test exit code; git status of ui/test/fixtures/contract afterwards
- Disposition: automate — run by verification

### flow-blocks-outcome-actions_TC_015 — The full browser run shows no new failures beyond the known baseline

**Preconditions**

- the workspace UI runs in Chromium against the project's mocked native bridge (ui/test/browser harness)
- no real Graph, mail or Teams calls are possible

1. run ui/test/browser/workspace-e2e.mjs in full → every check passes except the 4 known baseline failures (Analytics A5 KPI notes; Updates no update banner on Today, dark and light)

- Verification: harness pass/fail lines compared to the caller's recorded baseline
- Disposition: automate — run by verification

