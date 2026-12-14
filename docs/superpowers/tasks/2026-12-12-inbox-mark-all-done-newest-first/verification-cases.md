# Verification scenarios — inbox-mark-all-done-newest

11 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| inbox-mark-all-done-newest_TC_001 | Mark all as done shows the tab's badge count on Reply, FYI and Low, and hides on an empty Waiting tab | P1 | e2e_ui | AC1 |
| inbox-mark-all-done-newest_TC_002 | Critical and Decisions tabs show no Mark all control | P1 | e2e_ui | AC2 |
| inbox-mark-all-done-newest_TC_003 | Mark all on Reply archives every message of the tab, including both messages behind the collapsed chat, in one bulk write; Undo restores exactly those in one write | P1 | e2e_ui | AC3, AC4, AC5, AC6, AC7, AC12e: browser e2e mark-all with Undo |
| inbox-mark-all-done-newest_TC_004 | Mark all covers messages beyond the Show-more limit | P2 | e2e_ui | AC3 |
| inbox-mark-all-done-newest_TC_005 | Channel filter limits Mark all to the shown channel | P2 | e2e_ui | AC3, AC4 |
| inbox-mark-all-done-newest_TC_006 | Search filter limits Mark all to matching messages | P2 | e2e_ui | AC3, AC4 |
| inbox-mark-all-done-newest_TC_007 | Snoozed messages are included only when Include snoozed is on | P2 | e2e_ui | AC3 |
| inbox-mark-all-done-newest_TC_008 | Already archived messages are left out of Mark all and its Undo, including in the Show archived view | P2 | e2e_ui | AC6 |
| inbox-mark-all-done-newest_TC_009 | A message arriving after Mark all shows up open in its tab | P2 | e2e_ui | AC8 |
| inbox-mark-all-done-newest_TC_010 | Reader lists the newest message first with the reply box above the thread, capped at 12 | P1 | e2e_ui | AC9 |
| inbox-mark-all-done-newest_TC_011 | Message list order stays newest first | P3 | e2e_ui | AC11 |

### inbox-mark-all-done-newest_TC_001 — Mark all as done shows the tab's badge count on Reply, FYI and Low, and hides on an empty Waiting tab

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. open Inbox, Reply tab → control reads 'Mark all as done (N)' with N equal to the Reply badge count (a collapsed chat counts once)
2. switch to FYI, then Low → control shows each tab's badge count
3. switch to Waiting (no messages) → no Mark all control

- Verification: compare control text with the tab's .ws-count badge per tab (spec AC1)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_002 — Critical and Decisions tabs show no Mark all control

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. open the Critical tab → no Mark all control
2. open the Decisions tab → no Mark all control

- Verification: count [data-action=inbox-mark-all] on each tab (spec AC2)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_003 — Mark all on Reply archives every message of the tab, including both messages behind the collapsed chat, in one bulk write; Undo restores exactly those in one write

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. press Mark all as done on Reply → one inbox_bulk_decision call with action archive listing every Reply message id, both chat messages included; no inbox_decision calls
2. observe the tab and toast → Reply list empty, control gone, toast 'Marked <changed> done.' with Undo; Critical, FYI and Low messages still open
3. press Undo → one inbox_bulk_decision call with action restore and ids equal to the archive call's changed list; rows return
4. inspect native ops sent → no operation other than the bulk decision and snapshot reads, so nothing goes to Microsoft 365

- Verification: record workspace_request ops through an init-script wrapper; read record lifecycles from the store (spec AC3-AC7)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_004 — Mark all covers messages beyond the Show-more limit

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages
- FYI tab holds more messages than the list limit

1. lower the list limit so the FYI tab shows a 'Show more' button → only part of the rows render
2. press Mark all as done → every FYI message, rendered or not, is archived; count in the control equals the badge

- Verification: inject extra FYI messages, set state.inboxLimit, read lifecycles (spec AC3)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_005 — Channel filter limits Mark all to the shown channel

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. on Reply, choose the Outlook (mail) channel → only mail rows listed; control count equals the filtered badge
2. press Mark all as done → Reply mail messages archived; Reply Teams chat messages remain open

- Verification: read lifecycles after the action (spec AC3, AC4)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_006 — Search filter limits Mark all to matching messages

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. on FYI, search for a word in one message → one row listed, control shows 1
2. press Mark all as done → only that message archived; other FYI messages remain open

- Verification: read lifecycles after the action (spec AC3, AC4)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_007 — Snoozed messages are included only when Include snoozed is on

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages
- one FYI message snoozed into the future

1. on FYI with Include snoozed off, press Mark all → snoozed message not in the bulk ids and stays open
2. Undo, turn Include snoozed on, press Mark all → snoozed message is in the bulk ids and archived

- Verification: inspect the bulk call ids and lifecycles (spec AC3)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_008 — Already archived messages are left out of Mark all and its Undo, including in the Show archived view

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. archive one FYI message, then press Mark all and Undo → the pre-archived id is not in the archive or restore ids; after Undo it is still archived
2. turn Show archived on (it lists archived messages only) and press Mark all if offered → no archived id is sent and the archived message stays archived

- Verification: bulk call ids and lifecycles (spec Behavior, AC6)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_009 — A message arriving after Mark all shows up open in its tab

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. Mark all on FYI → FYI tab empty
2. a new FYI message arrives in an archived conversation and the window refreshes → it is listed on FYI as open, and Mark all shows (1)

- Verification: push a record into the mock and emit workspace:changed (spec AC8)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_010 — Reader lists the newest message first with the reply box above the thread, capped at 12

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages
- one mail conversation with 15 messages

1. open the newest message of the conversation → reply box precedes the thread in the reader
2. read the thread bubbles → 12 bubbles, timestamps in descending order, the newest first

- Verification: DOM order of .ws-thread bubbles and the reply form (spec AC9)
- Disposition: automate — run by verification

### inbox-mark-all-done-newest_TC_011 — Message list order stays newest first

**Preconditions**

- workspace UI loaded against the project's mocked native bridge
- fixture inbox: Critical, Reply (with a collapsed two-message Teams chat), FYI, Low messages

1. open Reply and FYI tabs → rows ordered by received time, newest at the top

- Verification: compare row ids against the store's message times (spec AC11)
- Disposition: automate — run by verification

