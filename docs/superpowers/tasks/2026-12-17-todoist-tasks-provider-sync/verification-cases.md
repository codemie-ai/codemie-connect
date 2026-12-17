# Verification scenarios — todoist-tasks-provider-sync

14 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| todoist-tasks-provider-sync_TC_001 | Completing, editing, removing and dismissing provider tasks each reach the provider once; a provider-side change appears after the next sync | P1 | e2e_cli | AC1 |
| todoist-tasks-provider-sync_TC_002 | A provider task moved to In progress or Waiting keeps its column across syncs and a restart, and no column is sent | P1 | e2e_cli | AC2 |
| todoist-tasks-provider-sync_TC_003 | A task added in Connect, or accepted from To review, is created in the provider exactly once; a To review suggestion is never sent | P1 | e2e_cli | AC3 |
| todoist-tasks-provider-sync_TC_004 | A pending Connect edit and a provider change to another field both show; on the same field Connect's value shows and is sent | P2 | e2e_cli | AC4 |
| todoist-tasks-provider-sync_TC_005 | A provider-coded not_found drops the change and the task leaves Connect; a host not_found or NotLoaded keeps it queued | P2 | e2e_cli | AC5 |
| todoist-tasks-provider-sync_TC_006 | Token problem or offline: Connect's tasks show, Settings shows the provider's sentence or offline, retries back off, and every change made meanwhile is sent exactly once | P1 | e2e_cli | AC6 |
| todoist-tasks-provider-sync_TC_007 | A refused change is dropped, the provider's value shows, Settings warns until the next good sync, and the other changes are sent | P2 | e2e_cli | AC7 |
| todoist-tasks-provider-sync_TC_008 | No token appears in the snapshot or the change delta in any provider state | P2 | e2e_cli | AC8 |
| todoist-tasks-provider-sync_TC_009 | With the provider off or Connect's list chosen, tasks behave as on main, nothing is created and held changes wait for the same provider | P2 | e2e_cli | AC9 |
| todoist-tasks-provider-sync_TC_010 | A task created while a non-personal workspace is active is never sent | P2 | e2e_cli | AC10 |
| todoist-tasks-provider-sync_TC_011 | A create answered after the deadline, or replayed after a restart, never produces a second create; the replay carries the same requestId and key | P2 | e2e_cli | AC11 |
| todoist-tasks-provider-sync_TC_012 | The provider-task operation refuses an id not in the current list, an unreadable list, or a provider not in use, and queues nothing | P2 | e2e_cli | AC12 |
| todoist-tasks-provider-sync_TC_013 | Settings > Tasks shows the token sentence, offline, the pending count and the refused warning | P1 | e2e_ui | AC6, AC7 |
| todoist-tasks-provider-sync_TC_014 | On the Tasks page a provider task's change goes to the provider-task operation, its owner, notes and archive controls are hidden, and Undo withdraws a pending change | P1 | e2e_ui | AC1 |

### todoist-tasks-provider-sync_TC_001 — Completing, editing, removing and dismissing provider tasks each reach the provider once; a provider-side change appears after the next sync

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. complete A, change only B's title, remove C, dismiss D through the provider-task operation → each request is accepted and queued; A, C and D hide at once
2. run one sync round → the fake receives exactly one complete(A), one update(B) carrying only text, one remove(C), one complete(D), then one list
3. change task B's due date inside the fake provider and run another round → no op is sent; B shows the provider's new due date

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC1, B2, B4
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_002 — A provider task moved to In progress or Waiting keeps its column across syncs and a restart, and no column is sent

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. move A to In progress and B to Waiting → both requests are accepted
2. run two sync rounds → A shows In progress and B Waiting; the fake received only list ops
3. restart Connect on the same data root and run a round → A and B keep their columns
4. try to move A to To review → the request is refused

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC2, B5
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_003 — A task added in Connect, or accepted from To review, is created in the provider exactly once; a To review suggestion is never sent

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. add a personal task in To do and a suggestion in To review → both are saved
2. run a sync round → exactly one create with the task's text and key = its record id; no create for the suggestion
3. run another round, then restart and run a round → no second create
4. accept the suggestion into To do and run a round → exactly one create for it

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC3, B6
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_004 — A pending Connect edit and a provider change to another field both show; on the same field Connect's value shows and is sent

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. queue a title edit on A while the provider is offline, change A's due date in the provider → the edit stays pending
2. let the provider recover and run a round → after the read A shows Connect's title and the provider's due
3. queue a title edit on B and change B's title in the provider, run a round → the update carrying Connect's title is sent and Connect's title shows

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC4, B4
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_005 — A provider-coded not_found drops the change and the task leaves Connect; a host not_found or NotLoaded keeps it queued

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. queue an edit on A; the fake answers the update with a host not_found (plugin stopped), then NotLoaded → the entry stays queued after each round
2. delete A in the fake and answer the update with not_found: coded → the entry is dropped and A is no longer shown

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC5, B8
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_006 — Token problem or offline: Connect's tasks show, Settings shows the provider's sentence or offline, retries back off, and every change made meanwhile is sent exactly once

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D
- one personal task already created and linked in the provider

1. the fake answers needs_token: with a missing-token sentence → state token, syncMessage is that sentence; Connect's own tasks show; a retry time is set
2. the fake answers needs_token: with a rejected-token sentence → syncMessage changes to the second sentence
3. the fake answers offline: → state offline
4. meanwhile edit a provider task and the linked local copy's title → both are held
5. the provider recovers and a round runs, then another → each change is sent exactly once; no repeat on the next round

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC6, B2, B7, B9
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_007 — A refused change is dropped, the provider's value shows, Settings warns until the next good sync, and the other changes are sent

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. queue edits on A and B; the fake answers A's update with refused: → A shows the provider's title; B's update is sent
2. read the Settings state → refused names A's text
3. run another good round → the refused warning is gone

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC7, B8, B9
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_008 — No token appears in the snapshot or the change delta in any provider state

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. drive the provider through read, token, offline and refused states and take the snapshot each time → taskProvider carries only plugin, name, state, inUse, tasks, readAt, syncMessage, retryAt, pending, pendingIds, refused and similar view keys; no field named token or secret and no planted token value

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC8, B9
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_009 — With the provider off or Connect's list chosen, tasks behave as on main, nothing is created and held changes wait for the same provider

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. queue an edit on A, then switch taskList to connect and add a personal task → the edit is held; no sync round starts; nothing is sent
2. switch taskList back to provider and run a round → the held edit is sent once; the task added while off is not created

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC9, B12
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_010 — A task created while a non-personal workspace is active is never sent

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. add a task in a non-personal workspace and run rounds → no create is sent

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC10, B6
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_011 — A create answered after the deadline, or replayed after a restart, never produces a second create; the replay carries the same requestId and key

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. add a task; the fake holds the create's answer past 10 s → no new round starts while it is in flight
2. restart Connect before the answer is stored and run a round → exactly one create is sent, with the same requestId and key as the first
3. run another round → no create

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC11, B6
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_012 — The provider-task operation refuses an id not in the current list, an unreadable list, or a provider not in use, and queues nothing

**Preconditions**

- personal workspace active
- taskList = provider
- a fake Todoist plugin is the registered task provider with open tasks A, B, C, D

1. send a change for an unknown id → refused; no entry
2. make the read fail and send a change for A → refused; no entry
3. switch taskList to connect and send a change for A → refused; no entry

- Verification: Core harness over a temp data root (test_core) with a fake Todoist plugin answering the 1.1.0 shapes (list -> {tasks:[...]}, coded errors), driven through workspace requests and sync rounds; run in a temp copy of HEAD; spec AC12, B10
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_013 — Settings > Tasks shows the token sentence, offline, the pending count and the refused warning

**Preconditions**

- the mocked snapshot carries a task provider in each state

1. open Settings > Tasks with state token and a provider sentence → the sentence shows
2. open it with state offline and pending 3 → offline shows and '3 changes waiting to be sent'
3. open it with refused {text} → 'Todoist didn't accept a change to '<task>'' shows

- Verification: Browser run of the real ui/ in Chromium against the repo's mocked native bridge (ui/test/browser/workspace-e2e.mjs), with a check set added in a temp copy of HEAD; screenshots per check; spec B9
- Disposition: automate — run by verification

### todoist-tasks-provider-sync_TC_014 — On the Tasks page a provider task's change goes to the provider-task operation, its owner, notes and archive controls are hidden, and Undo withdraws a pending change

**Preconditions**

- the mocked snapshot carries provider tasks with provider: true

1. open the Tasks page and open a provider task's drawer → the drawer opens without owner, notes or archive controls
2. mark the provider task done → the bridge receives provider_task {id, status: done}, not task_save
3. click Undo in the toast while the entry is pending → the bridge receives provider_task {withdraw: entryId}

- Verification: Browser run of the real ui/ in Chromium against the repo's mocked native bridge (ui/test/browser/workspace-e2e.mjs), with a check set added in a temp copy of HEAD; screenshots per check; spec B10
- Disposition: automate — run by verification

