# Verification scenarios — inbox-badge-count-mismatch

12 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| inbox-badge-count-mismatch_TC_001 | Sidebar Inbox badge shows the total and explains its split, matching the counted tabs | P1 | e2e_ui | AC1, AC3 |
| inbox-badge-count-mismatch_TC_002 | Counted tabs carry a mark and a legend; uncounted tabs do not | P1 | e2e_ui | AC2 |
| inbox-badge-count-mismatch_TC_003 | Source filter, search and Include snoozed show counted tabs as x of y; Show archived is the uncounted archive view; badge keeps the total | P1 | e2e_ui | AC4 |
| inbox-badge-count-mismatch_TC_004 | Opening a Critical item keeps it listed as seen and drops every count together | P1 | e2e_ui | AC8 |
| inbox-badge-count-mismatch_TC_005 | Row Done removes its thread without opening, selecting or acknowledging another row, and Undo restores the count | P1 | e2e_ui | AC9, AC10, AC12 |
| inbox-badge-count-mismatch_TC_006 | Done on a Critical row, reader Done with Undo, and Undo brings Critical back seen and uncounted | P1 | e2e_ui | AC9, AC12, D8 |
| inbox-badge-count-mismatch_TC_007 | Mark all as done on Critical under the Outlook filter leaves Teams Critical items alone | P1 | e2e_ui | AC11, AC13, AC12 |
| inbox-badge-count-mismatch_TC_008 | An emptied lane offers no Mark all as done | P2 | e2e_ui | AC16 |
| inbox-badge-count-mismatch_TC_009 | Today's Needs you card and stat equal the badge, are labelled for Critical and needs reply, and lead to Critical then Needs reply | P1 | e2e_ui | AC7 |
| inbox-badge-count-mismatch_TC_010 | Menu bar open targets land on the right Inbox lane or Tasks due filter with filters cleared | P1 | e2e_ui | AC19 |
| inbox-badge-count-mismatch_TC_011 | Menu bar title, tooltip and menu rows show Inbox and tasks apart, 99+, tasks never as need you | P1 | e2e_ui | AC5, AC6, AC15, AC17, AC19 |
| inbox-badge-count-mismatch_TC_012 | Done acknowledges the Critical alert natively and a later Critical message alerts again | P2 | e2e_ui | AC14, AC18 |

### inbox-badge-count-mismatch_TC_001 — Sidebar Inbox badge shows the total and explains its split, matching the counted tabs

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. Open the window on Today and read the sidebar Inbox badge and its tooltip → badge reads 5, tooltip reads "1 critical + 4 needs reply"
2. Open the Inbox with the All filter and no search → Critical tab shows 1 and Needs reply tab shows 4; badge equals their sum

- Verification: story AC1, AC3: compare the badge text and title with the counted tab badges
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_002 — Counted tabs carry a mark and a legend; uncounted tabs do not

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. Open the Inbox and inspect the lane tabs → Critical and Needs reply carry the counted mark and title; FYI, Low priority, Waiting and Decisions carry none
2. Read the legend line under the tabs → it says marked tabs make up the Inbox badge and menu bar, a conversation in both counts once under Critical, and seen Critical items stay listed but are not counted

- Verification: story AC2, spec Behaviour: Counts (window)
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_003 — Source filter, search and Include snoozed show counted tabs as x of y; Show archived is the uncounted archive view; badge keeps the total

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. Switch the Inbox filter to Outlook → Critical reads "1 of 1", Needs reply reads "2 of 4"; sidebar badge stays 5
2. Switch to All and type a search matching one Needs reply mail → Needs reply reads "1 of 4"; badge stays 5
3. Clear the search, mark the Room booking mail done, then turn on Show archived → tabs show plain archived counts (Needs reply "1", no "x of y"), no tab carries the counted mark, the legend reads "Archived — not counted", and the badge stays 4
4. Turn Show archived off, snooze the Priya roadmap mail, then turn on Include snoozed → the Needs reply tab reads "x of y" with x <= y, and the badge is the same before and after the toggle

- Verification: story AC4; user decision on the run (option A): Show archived is the archive view, Include snoozed keeps x of y with x <= y
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_004 — Opening a Critical item keeps it listed as seen and drops every count together

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. Open the Inbox on Critical and click the Critical row → the reader opens the message
2. Read the Critical list, the Critical tab and the sidebar badge → the row stays listed with a Seen flag; the Critical tab shows no count; the badge drops from 5 to 4

- Verification: story AC8, D5
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_005 — Row Done removes its thread without opening, selecting or acknowledging another row, and Undo restores the count

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)
- one Teams group chat is also triaged Critical and unacknowledged (for the last steps)

1. On Needs reply, note the selected row, then press Done on the Priya roadmap row (not the selected one) → the row leaves the list, a "Marked done." toast offers Undo, Needs reply drops to 3 and the badge to 4
2. Check the reader and the selection → the same row as before is selected and shown; the Done row was never opened
3. Press Undo → the row is back in Needs reply; Needs reply reads 4 and the badge 5
4. On Critical with two unacknowledged items, open one and press its row Done → the other Critical item stays unacknowledged: the Critical tab still counts it

- Verification: story AC9, AC10, AC12; spec Done: row Done is a sibling of select
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_006 — Done on a Critical row, reader Done with Undo, and Undo brings Critical back seen and uncounted

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. On Critical, press the row's Done → the row leaves, Undo is offered, Critical tab count goes away and the badge drops by one
2. Press Undo → the Critical row is back flagged Seen and the badge stays one lower
3. Open the Critical row and press Done in the reader → the row leaves and a "Marked done." toast offers Undo
4. Press Undo → the row comes back

- Verification: story AC9, AC12, D8, D9 (window side; native acknowledge is a separate scenario)
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_007 — Mark all as done on Critical under the Outlook filter leaves Teams Critical items alone

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)
- one Teams group chat is also triaged Critical and unacknowledged

1. Open Critical with All: two Critical items, the badge counts both → Critical tab reads 2
2. Switch to Outlook and press Mark all as done → a toast offers Undo; the Outlook Critical item leaves; the bulk write names only the Outlook message
3. Switch to All → the Teams Critical item is still listed and counted; the badge dropped by one
4. Press Undo → the Outlook item returns seen and uncounted

- Verification: story AC11, AC13; recorded inbox_bulk_decision ids
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_008 — An emptied lane offers no Mark all as done

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. Open Low priority and press Mark all as done → its only item leaves
2. Look at the Low priority bulk bar → no Mark all as done is offered

- Verification: story AC16
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_009 — Today's Needs you card and stat equal the badge, are labelled for Critical and needs reply, and lead to Critical then Needs reply

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. Open Today and read the attention card and the Day at a glance stat → card titled "Needs you" with subtitle "Critical and needs reply"; card action and stat show 5, equal to the badge
2. Click the card's Inbox action → Inbox opens on the Critical tab
3. Acknowledge the Critical item, return to Today and click it again → Inbox opens on Needs reply
4. Open the Inbox list's dock menu → the pin entry is labelled "Needs you"

- Verification: story AC7, D7
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_010 — Menu bar open targets land on the right Inbox lane or Tasks due filter with filters cleared

**Preconditions**

- Connect window served with the mocked native bridge and the synthetic workspace fixture (1 unacknowledged Critical mail, 4 Needs reply conversations)

1. With the Outlook filter and a search on, send the window the open event for the Critical row → Inbox opens on Critical with the All filter and an empty search
2. Send the open event for the Needs reply row → Inbox opens on Needs reply
3. Send the open event for Tasks due today or overdue → Tasks opens with Due set to "Due today or overdue"

- Verification: story AC19 (window side: the workspace:notification-open payload the tray handler emits)
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_011 — Menu bar title, tooltip and menu rows show Inbox and tasks apart, 99+, tasks never as need you

**Preconditions**

- native macOS menu bar (tray) of the running Connect app

1. Look at the menu bar with both sources on → "<inbox> · <n> tasks", Inbox part equals the sidebar badge
2. Turn the tasks source off → only the Inbox number shows
3. With more than 99 attention items → Inbox part reads 99+, tooltip gives the exact split
4. With Inbox 0 and tasks due, or Inbox off → tooltip names tasks as tasks, never as need you
5. Click the Critical, Needs reply and Tasks rows and the header → Connect comes to the front on that target

- Verification: story AC5, AC6, AC15, AC17, AC19 on the native tray
- Disposition: automate — run by verification

### inbox-badge-count-mismatch_TC_012 — Done acknowledges the Critical alert natively and a later Critical message alerts again

**Preconditions**

- native workspace core with alert jobs (real Connect app)

1. Mark a Critical item with an unacknowledged alert done from the row → the alert is acknowledged and its queued reminder does not fire
2. A new critical message arrives in that conversation → it raises a new alert and counts again
3. New messages arrive in other chats → the done item does not return

- Verification: story AC14, AC18 on the native side
- Disposition: automate — run by verification

