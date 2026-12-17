# Verification scenarios — todoist-tasks-provider-read

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| todoist-tasks-provider-read_TC_001 | Today shows only provider tasks due today or overdue, and Open tasks counts every open provider task | P1 | e2e_ui | AC1 |
| todoist-tasks-provider-read_TC_002 | Tasks lists every open provider task once, in To do, and hides Connect's own tasks | P1 | e2e_ui | AC2, AC3 |
| todoist-tasks-provider-read_TC_003 | No control on Today or Tasks changes a provider task or adds one; a line says changes come with sync | P1 | e2e_ui | AC5 |
| todoist-tasks-provider-read_TC_004 | A provider that cannot be read leaves Today and Tasks on Connect's list and Settings says it could not be read | P1 | e2e_ui | AC4 |
| todoist-tasks-provider-read_TC_005 | Picking Connect's own list in Settings › Tasks saves the choice and brings Connect's list back unchanged without a reload | P1 | e2e_ui | AC3, AC7 |
| todoist-tasks-provider-read_TC_006 | A read that changes the list or fails updates an open Today and Tasks without a reload | P2 | e2e_ui | AC7 |
| todoist-tasks-provider-read_TC_007 | Without a task provider Today, Tasks and Settings › Tasks behave as on main | P2 | e2e_ui | AC6 |
| todoist-tasks-provider-read_TC_008 | Settings › General › Menu bar has a Tasks due or overdue switch that saves | P2 | e2e_ui |  |
| todoist-tasks-provider-read_TC_009 | A meeting page shows the provider tasks that carry its meetingId, read-only | P2 | e2e_ui |  |
| todoist-tasks-provider-read_TC_010 | Reminder and menu-bar count include provider tasks due today or overdue, including no-owner tasks, and wait for the first read before noon | P1 | e2e_cli | AC1, AC9 |
| todoist-tasks-provider-read_TC_011 | A read that errors, is wrong-shaped or stale leaves Connect's list in use | P1 | e2e_cli | AC4 |
| todoist-tasks-provider-read_TC_012 | Native task operations refuse provider ids and write nothing | P1 | e2e_cli | AC8 |
| todoist-tasks-provider-read_TC_013 | Without a provider the reminder and menu bar behave as on main; with one, Connect's records stay untouched and the snapshot and delta carry taskProvider | P2 | e2e_cli | AC6, AC3 |
| todoist-tasks-provider-read_TC_014 | Todoist 1.1.0's list answer has the item shape the native mapping reads | P2 | e2e_cli |  |
| todoist-tasks-provider-read_TC_015 | Todoist live read against the real API | P3 | e2e_cli | AC2 |

### todoist-tasks-provider-read_TC_001 — Today shows only provider tasks due today or overdue, and Open tasks counts every open provider task

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- taskProvider in use with five tasks: due today, overdue, due in the future, undated, and one due today with no owner

1. open Today → the Tasks card lists the due-today, overdue and no-owner due-today tasks, not the future or undated ones
2. read the Open tasks stat → it shows 5, the number of open provider tasks

- Verification: spec Behavior 4; assert the Tasks card rows and the Open tasks stat text
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_002 — Tasks lists every open provider task once, in To do, and hides Connect's own tasks

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- Connect's own commitment records exist
- taskProvider in use; one provider task carries the meetingId of a Connect-made task

1. open Tasks → one To do column lists every provider task exactly once
2. look for Connect's own task titles → none of Connect's own tasks show; the task that carries a meetingId shows once, as the provider's
3. read the navigation's to-review badge → it shows no review count

- Verification: spec Behavior 5 and 10; count cards by data-task id and title
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_003 — No control on Today or Tasks changes a provider task or adds one; a line says changes come with sync

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- taskProvider in use

1. open Today and look at the Tasks card → no checkbox, no Add task; a line says changes to these tasks come with sync
2. open Tasks, click a provider task card and try to drag it → no editor opens, no Add task button, nothing is draggable, no task_save or task_delete is sent; the page names sync

- Verification: spec Behavior 6; assert absent controls and the mock's recorded bridge calls
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_004 — A provider that cannot be read leaves Today and Tasks on Connect's list and Settings says it could not be read

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- Connect's own commitment records exist
- taskProvider state unreadable, not in use

1. open Today and Tasks → both open and show Connect's own tasks
2. open Settings › Tasks → the Task list section names the provider and says Connect couldn't read its tasks; it does not say no tasks and shows no raw error

- Verification: spec Behavior 3 and 9; story AC4
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_005 — Picking Connect's own list in Settings › Tasks saves the choice and brings Connect's list back unchanged without a reload

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- Connect's own commitment records exist
- taskProvider in use

1. open Settings › Tasks → the Task list section is at the top with the provider chosen and the time of the last good read
2. pick Connect's own list → settings_update carries meetings.taskList = connect
3. native reports the provider list no longer in use (mock mirrors the Core) and the user opens Tasks → Connect's own tasks show as before, with Add task, without a page reload

- Verification: spec Behavior 1 and 9; recorded settings_update and the Tasks board
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_006 — A read that changes the list or fails updates an open Today and Tasks without a reload

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- taskProvider in use; Tasks page open

1. a new read adds a provider task and workspace:changed is emitted → the new task appears on Tasks without a reload
2. the next read fails (state unreadable, not in use) → Tasks shows Connect's own list without a reload

- Verification: spec Shapes: taskProvider carried whole in the changes_since tail; changes.js WHOLE
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_007 — Without a task provider Today, Tasks and Settings › Tasks behave as on main

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- Connect's own commitment records exist
- taskProvider null

1. open Today → Connect's open tasks show with Add task, no sync line
2. open Tasks → the full board with Add task shows Connect's tasks
3. open Settings › Tasks → no Task list provider section

- Verification: spec AC6
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_008 — Settings › General › Menu bar has a Tasks due or overdue switch that saves

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active

1. open Settings › General → a Tasks due or overdue switch row is in the Menu bar section, on by default
2. turn it off → settings_update records the tasks source as off

- Verification: spec Behavior 8 (Settings › General › Menu bar gains one switch row)
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_009 — A meeting page shows the provider tasks that carry its meetingId, read-only

**Preconditions**

- the real ui/ served locally in headless Chromium against the project's mocked native bridge
- personal workspace active
- meetings present; taskProvider in use with a task carrying one meeting's id

1. open that meeting's Tasks tab → the provider task shows with no done, status or edit controls and no add-task form; a line says changes come with sync

- Verification: spec Behavior 10 (meeting pages show provider tasks by meetingId) and Behavior 6
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_010 — Reminder and menu-bar count include provider tasks due today or overdue, including no-owner tasks, and wait for the first read before noon

**Preconditions**

- the change built from the checkout; the workspace Core opened over a temp folder by the project's test harness (test_core), no real data folder

1. run the reminder and menu-bar checks on the Core with a provider registered → the reminder counts provider tasks due today including no-owner ones; the menu-bar source counts due or overdue provider tasks
2. start before 12:00 with no read yet, then a good read → the reminder waits and decides the day on the provider's tasks; after 12:00 without a read Connect's list decides

- Verification: spec Behavior 7 and 8; cargo test of the named workspace Core tests
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_011 — A read that errors, is wrong-shaped or stale leaves Connect's list in use

**Preconditions**

- the change built from the checkout; the workspace Core opened over a temp folder by the project's test harness (test_core), no real data folder

1. answer the read with an error, over 5,000 items, or over-long text or notes → the provider list is cleared and marked unreadable, Connect's list is in use
2. answer an older read after a newer one; start a read while one is in flight → the stale answer is dropped; no second read starts

- Verification: spec Behavior 2 and 3
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_012 — Native task operations refuse provider ids and write nothing

**Preconditions**

- the change built from the checkout; the workspace Core opened over a temp folder by the project's test harness (test_core), no real data folder

1. call task_save with a provider id and text while the provider list is in use → refused with a plain message; no record is written
2. call the operations with a local id → they work as before

- Verification: spec Behavior 6
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_013 — Without a provider the reminder and menu bar behave as on main; with one, Connect's records stay untouched and the snapshot and delta carry taskProvider

**Preconditions**

- the change built from the checkout; the workspace Core opened over a temp folder by the project's test harness (test_core), no real data folder

1. run the Core with no provider → reminder unchanged, the tasks source reports Unknown
2. read a provider list → the snapshot and changes_since tail carry taskProvider; no provider task becomes a record; non-personal workspaces get none

- Verification: spec Behavior 1, 2, 8 and Shapes
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_014 — Todoist 1.1.0's list answer has the item shape the native mapping reads

**Preconditions**

- the Todoist 1.1.0 plugin loaded read-only in node with a fake ctx whose http.fetch answers a two-page Todoist /tasks list locally; a placeholder token setting

1. call the registered list op → it answers {tasks:[…]} with every item from both pages; each has id, text, notes, due as YYYY-MM-DD or null, done, kind, owner, source, meetingId, url, labels, updatedAt
2. check a checked item and an owner/meeting marker → done is true for the checked item; owner and meetingId come from the description markers

- Verification: spec Behavior 2 mapping inputs; plugin main.js fromTodoist
- Disposition: automate — run by verification

### todoist-tasks-provider-read_TC_015 — Todoist live read against the real API

**Preconditions**

- a real Todoist account token in the plugin settings

1. let the Core read the provider list from Todoist → the open Todoist tasks appear in the provider list

- Verification: parent end-to-end check; needs the real Todoist API
- Disposition: automate — run by verification

