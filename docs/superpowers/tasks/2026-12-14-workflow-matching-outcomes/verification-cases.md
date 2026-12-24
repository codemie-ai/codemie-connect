# Verification scenarios — workflow-matching-outcomes

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| workflow-matching-outcomes_TC_001 | An outcome approval shows the outcome, the reason, the exact recipients and the mention preview, and sends nothing on its own | P1 | e2e_ui | AC9 |
| workflow-matching-outcomes_TC_002 | Approve & send on an outcome approval sends the edited text once, with no reply-all override | P1 | e2e_ui | AC9 |
| workflow-matching-outcomes_TC_003 | The run log shows the chosen outcome, the reason and the prepared reply | P1 | e2e_ui | AC5 |
| workflow-matching-outcomes_TC_004 | The editor shows a workflow's outcomes read-only with 'Ask me' as the only send setting | P1 | e2e_ui | AC11 |
| workflow-matching-outcomes_TC_005 | Saving an outcome workflow after a rename keeps its outcomes and adds no old reply fields | P2 | e2e_ui |  |
| workflow-matching-outcomes_TC_006 | A workflow without outcomes opens and saves as before | P2 | e2e_ui | AC10 |
| workflow-matching-outcomes_TC_007 | A mail trigger offers 'Only when I'm in' and 'Subject only' and saves them on the trigger | P2 | e2e_ui |  |
| workflow-matching-outcomes_TC_008 | Markup in an outcome's name or reason is shown as text on the approval card | P2 | e2e_ui |  |
| workflow-matching-outcomes_TC_009 | The recipient filter and Subject-only scope decide whether a mail workflow runs | P1 | e2e_ui | AC1, AC2 |
| workflow-matching-outcomes_TC_010 | A handled message prepares no second reply after re-sync or restart | P1 | e2e_ui | AC3 |
| workflow-matching-outcomes_TC_011 | A new message in an answered thread runs again and is told the earlier outcome | P1 | e2e_ui | AC4 |
| workflow-matching-outcomes_TC_012 | Decide picks one outcome or none, and the run log says which and why | P1 | e2e_ui | AC5, AC6 |
| workflow-matching-outcomes_TC_013 | Send posts one reply-all with the outcome's person in To and a real Outlook @mention | P1 | e2e_ui | AC7 |
| workflow-matching-outcomes_TC_014 | An unreadable mail prepares no reply from the preview | P2 | e2e_ui | AC8 |
| workflow-matching-outcomes_TC_015 | A Communication Rule yields to an outcome workflow on the same mail | P2 | e2e_ui | AC12 |

### workflow-matching-outcomes_TC_001 — An outcome approval shows the outcome, the reason, the exact recipients and the mention preview, and sends nothing on its own

**Preconditions**

- the workspace UI runs in the project's browser run against the mocked native bridge
- Approvals hold the outcome approval from the twin-approval-outcome contract fixture

1. open Automations and find the held outcome approval → the card shows Outcome 'Approve' and the reason 'Ann asks for 500, under the limit.'
2. read the card's To line → it lists exactly ann@example.test, bob@example.test, dana@example.test
3. read the Preview → it renders the reply with an @Dana Fox mailto link to dana@example.test
4. look for the Send to selector and the draft-only button → neither is offered on an outcome approval
5. wait without pressing anything → no approve_send reaches native

- Verification: spec Behaviour 9: assert the card text, the preview link and the recorded bridge calls
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_002 — Approve & send on an outcome approval sends the edited text once, with no reply-all override

**Preconditions**

- the workspace UI runs in the project's browser run against the mocked native bridge
- Approvals hold the outcome approval from the twin-approval-outcome contract fixture

1. edit the reply text of the outcome approval → the textarea accepts the edit
2. press Approve & send → exactly one twin_approval_resolve with action approve_send and the edited text reaches native
3. inspect that call → it carries no replyAll field

- Verification: spec Behaviour 9 (reply-all override refused): the recorded bridge call
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_003 — The run log shows the chosen outcome, the reason and the prepared reply

**Preconditions**

- the workspace UI runs against the mocked bridge
- the run log holds the run from the automation-run-outcome contract fixture

1. open Automations > Run log and expand the Budget requests run → the run shows the title 'Approve' and the reason
2. read the run detail → a Prepared reply block shows 'Hi Ann', 'Approved.' and 'Taylor'

- Verification: story AC5: assert the expanded run detail
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_004 — The editor shows a workflow's outcomes read-only with 'Ask me' as the only send setting

**Preconditions**

- the workspace UI runs against the mocked bridge
- a mail workflow with two outcomes (one mentioning a person) is in the workspace

1. open the workflow in the editor → an Outcomes section lists both outcomes with their condition, instruction and the mentioned person
2. read the Send setting → it is disabled, set to 'Ask me', and lists 'Send automatically — not yet available'
3. look for 'Reply or post' → the usual reply controls are not offered

- Verification: story AC11, spec Behaviour 11
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_005 — Saving an outcome workflow after a rename keeps its outcomes and adds no old reply fields

**Preconditions**

- the workspace UI runs against the mocked bridge
- a mail workflow with outcomes is in the workspace

1. open the workflow, change its name and save → one automation_save reaches native
2. inspect the saved payload → outcomes are carried unchanged; no writeReplyMode, draftReply or postTarget is set

- Verification: spec Record shape: a record with outcomes may not carry the old reply fields
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_006 — A workflow without outcomes opens and saves as before

**Preconditions**

- the workspace UI runs against the mocked bridge
- the existing 'Draft replies to Ann' mail workflow has no outcomes

1. open the workflow in the editor → 'Reply or post' is offered and there is no Outcomes section
2. save it unchanged → the automation_save payload has no outcomes key and no recipientFilter or keywordScope

- Verification: story AC10: old workflows behave exactly as before
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_007 — A mail trigger offers 'Only when I'm in' and 'Subject only' and saves them on the trigger

**Preconditions**

- the workspace UI runs against the mocked bridge
- the existing 'Draft replies to Ann' mail workflow

1. open the workflow and read the trigger section → 'Only when I’m in' offers Anywhere, To and To or Cc; a 'Subject only' switch is shown
2. choose To, turn on Subject only and save → automation_save carries trigger.recipientFilter 'to' and trigger.keywordScope 'subject'

- Verification: spec Record shape (trigger.recipientFilter, trigger.keywordScope) and the story AC1/AC2 wording
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_008 — Markup in an outcome's name or reason is shown as text on the approval card

**Preconditions**

- the workspace UI runs in the project's browser run against the mocked native bridge
- Approvals hold the outcome approval from the twin-approval-outcome contract fixture
- the approval's outcomeName and outcomeReason contain HTML tags

1. open Automations and read the outcome approval → the tags show as literal text; no element from them is created and no script runs

- Verification: spec Behaviour 7: the mention anchor is the only markup Connect inserts
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_009 — The recipient filter and Subject-only scope decide whether a mail workflow runs

**Preconditions**

- the real app signed in to Microsoft with synced mail
- mail workflows set to To, To or Cc, Anywhere and Subject only

1. receive a mail where the user is only in Cc → the 'To' workflow does not run; 'To or Cc' and 'Anywhere' run
2. receive a mail with 'budget' only in the body → the Subject-only workflow does not run; with 'budget' in the subject it runs

- Verification: story AC1, AC2: run log entries per workflow
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_010 — A handled message prepares no second reply after re-sync or restart

**Preconditions**

- the real app signed in with an outcome workflow that already answered a mail

1. re-sync, then restart the app → no second approval is held for the same message

- Verification: story AC3: Approvals and run log
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_011 — A new message in an answered thread runs again and is told the earlier outcome

**Preconditions**

- the real app signed in with an outcome workflow that already answered a thread

1. a new matching message arrives in that thread → the workflow runs again and its decision names the earlier outcome

- Verification: story AC4: run log
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_012 — Decide picks one outcome or none, and the run log says which and why

**Preconditions**

- the real app signed in with a Claude profile and an outcome workflow

1. a matching mail arrives → exactly one outcome is chosen with a reason and a prepared reply in the run log
2. a matching mail that fits no outcome arrives → no reply is prepared and the run log gives the reason

- Verification: story AC5, AC6
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_013 — Send posts one reply-all with the outcome's person in To and a real Outlook @mention

**Preconditions**

- the real app signed in with Mail.Send and a held outcome approval

1. press Send on the outcome approval → one POST replyAll goes to everyone on the thread plus the outcome's person, with the mention anchor in the body

- Verification: story AC7, spec Behaviour 7 and 9
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_014 — An unreadable mail prepares no reply from the preview

**Preconditions**

- the real app signed in; the trigger mail's full text cannot be read

1. the outcome workflow runs on that mail → no reply is prepared; the run log says the mail could not be read

- Verification: story AC8, spec Behaviour 8
- Disposition: automate — run by verification

### workflow-matching-outcomes_TC_015 — A Communication Rule yields to an outcome workflow on the same mail

**Preconditions**

- the real app signed in with a Communication Rule and an outcome workflow matching the same mail

1. the mail arrives → only the workflow's outcome reply is held; the rule's activity logs a skip naming the workflow

- Verification: story AC12, spec Behaviour 12
- Disposition: automate — run by verification

