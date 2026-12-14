# Verification scenarios — menubar-pending-counter

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| menubar-pending-counter_TC_001 | Settings General shows the menu bar count switch before the Inbox source row | P1 | e2e_ui | AC7 |
| menubar-pending-counter_TC_002 | Turning Inbox: needs you off saves through the store and reads off after a restart | P1 | e2e_ui | AC8 |
| menubar-pending-counter_TC_003 | Turning Show count in menu bar off saves through the store and reads off after a restart | P1 | e2e_ui | AC12 |
| menubar-pending-counter_TC_004 | With every source off the Inbox sidebar badge is unchanged | P2 | e2e_ui | AC9 |
| menubar-pending-counter_TC_005 | Turning the Inbox source back on removes it from the off list | P2 | e2e_ui |  |
| menubar-pending-counter_TC_006 | Native Inbox count equals the window's attentionMessages on the shared fixture | P1 | e2e_cli | AC2 |
| menubar-pending-counter_TC_007 | Menu bar switches persist in stored Settings and older settings read as on | P1 | e2e_cli | AC8, AC12 |
| menubar-pending-counter_TC_008 | Every source off or the show switch off gives no title | P2 | e2e_cli | AC9, AC12 |
| menubar-pending-counter_TC_009 | No number before the first Inbox count is ready | P2 | e2e_cli | AC10 |
| menubar-pending-counter_TC_010 | A test source with 2 beside Inbox 3 totals 5, and 3 when it is off | P1 | e2e_cli | AC11 |
| menubar-pending-counter_TC_011 | Above 99 the title reads 99+ and the tooltip keeps the exact count | P2 | e2e_cli | AC13 |
| menubar-pending-counter_TC_012 | Zero shows no title and a recount of 3 Inbox items gives title 3 | P1 | e2e_cli |  |
| menubar-pending-counter_TC_013 | A change recounts and a snooze ending counts again | P2 | e2e_cli | AC5 |
| menubar-pending-counter_TC_014 | Real tray shows the number, hides it at zero and reads N need you | P1 | e2e_ui | AC1, AC3, AC4, AC1: counter on with 3 Inbox items shows '3' beside the menu bar icon, AC3: with nothing needing the user, only the icon shows (no '0', no empty space), AC4: while a number shows, tooltip and screen reader read 'N need you' |
| menubar-pending-counter_TC_015 | Hidden window: a new item within one sync interval and a snooze end within 60 s | P1 | e2e_ui | AC6, AC6: hidden >=15 min with Background on, new item shows within one hidden sync interval and snooze end within 60 s, checked in a real-app run |

### menubar-pending-counter_TC_001 — Settings General shows the menu bar count switch before the Inbox source row

**Preconditions**

- the real ui/ window bundle in headless Chromium with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs), signed in
- stored settings have no menuBar key

1. open Settings > General → a 'Show count in menu bar' row with a switch is shown
2. read the rows below it → 'Inbox: needs you' follows the show row and has its own switch
3. read both switches → both read as on (an absent key means on)

- Verification: spec Design 4 and AC7; assert row order, switches and checked state
- Disposition: automate — run by verification

### menubar-pending-counter_TC_002 — Turning Inbox: needs you off saves through the store and reads off after a restart

**Preconditions**

- the real ui/ window bundle in headless Chromium with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs), signed in

1. turn the 'Inbox: needs you' switch off → settings_update is sent through mutate with menuBar.off = ['inbox'] and no error shows
2. open the window again with stored settings menuBar.off = ['inbox'] → the Inbox source switch reads off and the show switch reads on

- Verification: spec AC8 and Design 4; assert the recorded settings_update payload and the re-rendered switch
- Disposition: automate — run by verification

### menubar-pending-counter_TC_003 — Turning Show count in menu bar off saves through the store and reads off after a restart

**Preconditions**

- the real ui/ window bundle in headless Chromium with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs), signed in

1. turn the 'Show count in menu bar' switch off → settings_update is sent through mutate with menuBar.show = false
2. open the window again with stored settings menuBar.show = false → the show switch reads off

- Verification: spec AC12 and Design 4; assert payload and re-rendered switch
- Disposition: automate — run by verification

### menubar-pending-counter_TC_004 — With every source off the Inbox sidebar badge is unchanged

**Preconditions**

- the real ui/ window bundle in headless Chromium with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs), signed in
- the Inbox has items needing the user

1. note the Inbox sidebar badge with the menu bar switches on → the badge shows N
2. turn the Inbox source and the show switch off → the sidebar badge still shows N

- Verification: spec AC9; compare the sidebar badge text before and after
- Disposition: automate — run by verification

### menubar-pending-counter_TC_005 — Turning the Inbox source back on removes it from the off list

**Preconditions**

- the real ui/ window bundle in headless Chromium with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs), signed in
- stored settings menuBar.off = ['inbox']

1. turn the 'Inbox: needs you' switch on → settings_update is sent with menuBar.off = [] (inbox removed)

- Verification: app.js menu-bar-toggle handler in the diff; assert payload
- Disposition: automate — run by verification

### menubar-pending-counter_TC_006 — Native Inbox count equals the window's attentionMessages on the shared fixture

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. run the Rust port over the shared attention-parity fixture → it gives the fixture's expected count
2. run the window's attentionMessages over the same fixture (node:test) → it gives the same count

- Verification: spec D8 and AC2; cargo test attention_count plus node --test ui/test/attention-parity.test.mjs
- Disposition: automate — run by verification

### menubar-pending-counter_TC_007 — Menu bar switches persist in stored Settings and older settings read as on

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. settings_update with menuBar.off = ['inbox'], then read stored settings → off holds inbox and show stays on
2. settings_update with menuBar.show = false, then read stored settings → show is false
3. decode stored settings without menuBar → show on, nothing off
4. settings_update with a malformed menuBar value → refused with validation and nothing changes

- Verification: spec Builder notes (settings_update survives a reload); cargo test settings_update_ and settings_stored_before
- Disposition: automate — run by verification

### menubar-pending-counter_TC_008 — Every source off or the show switch off gives no title

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. compute the display with every source off → no title, default tooltip
2. compute the display with show off and counts above zero → no title, default tooltip

- Verification: spec Design 3 display rules; cargo test every_source_off and show_off_hides
- Disposition: automate — run by verification

### menubar-pending-counter_TC_009 — No number before the first Inbox count is ready

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. compute the display with the Inbox count unknown → no title; the unknown count adds nothing
2. recount without an account → the Inbox count stays unknown

- Verification: spec AC10 and Decisions (unknown adds nothing); cargo test an_unknown_inbox and recount_without_an_account
- Disposition: automate — run by verification

### menubar-pending-counter_TC_010 — A test source with 2 beside Inbox 3 totals 5, and 3 when it is off

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. register a test source with 2 beside an Inbox count of 3 → total is 5
2. turn the test source off → total is 3

- Verification: spec AC11; cargo test the_total_sums_the_sources_that_are_on
- Disposition: automate — run by verification

### menubar-pending-counter_TC_011 — Above 99 the title reads 99+ and the tooltip keeps the exact count

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. compute the display for a total of 142 → title '99+', tooltip '142 need you'

- Verification: spec AC13; cargo test above_99
- Disposition: automate — run by verification

### menubar-pending-counter_TC_012 — Zero shows no title and a recount of 3 Inbox items gives title 3

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. compute the display for a total of 0 → no title, tooltip 'CodeMie Connect'
2. recount the active workspace with 3 items needing the user → title '3', tooltip '3 need you'

- Verification: spec Design 3 (display rules, native half of AC1, AC3, AC4); cargo test zero_shows_no_title and recount_counts_the_active_workspace_inbox
- Disposition: automate — run by verification

### menubar-pending-counter_TC_013 — A change recounts and a snooze ending counts again

**Preconditions**

- headless: no native window or tray is launched (user constraint); the native rule runs through its targeted cargo test from src-tauri/

1. emit workspace:changed → the menu bar is marked dirty
2. run the background round after a change → the Inbox source is recounted
3. let a snooze end → the item counts again

- Verification: spec Design 2; cargo test the_background_round_recounts, emit_changed_marks and a_snooze_ending_counts_again
- Disposition: automate — run by verification

### menubar-pending-counter_TC_014 — Real tray shows the number, hides it at zero and reads N need you

**Preconditions**

- the built app running with a real macOS menu bar

1. have 3 Inbox items need the user → '3' shows beside the menu bar icon; tooltip and screen reader read '3 need you'
2. clear them → only the icon shows, no '0' and no empty space

- Verification: spec AC1, AC3, AC4; real-app run of the native tray
- Disposition: automate — run by verification

### menubar-pending-counter_TC_015 — Hidden window: a new item within one sync interval and a snooze end within 60 s

**Preconditions**

- the built app running with Background on, window hidden 15 minutes

1. a new item needing the user arrives → the tray number updates within one hidden sync interval
2. a snooze ends → the tray number changes within 60 seconds

- Verification: spec AC6; real-app run
- Disposition: automate — run by verification

