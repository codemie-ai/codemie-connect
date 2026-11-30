# Tasks archive Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Done tasks leave the board for an Archive page after `doneDays` days or by hand, can be restored or deleted for good, and Dismiss deletes a suggestion.

**Architecture:** Two optional fields on the task body (`archivedAt`, `restoredAt`) saved by native `task_save`; "archived" is a pure rule in `tasks-model.js`. The Archive is view state of the Tasks page (`state.tasks.archive`), drawn by `view-tasks.js`, driven by `tasks-controller.js` through the existing `task_save` / `task_delete`.

**Tech Stack:** Rust (Tauri v2, serde_json), vanilla ES modules, node:test, Playwright browser checks.

**Spec:** `docs/superpowers/specs/2026-11-30-tasks-archive-design.md`

## Global Constraints

- Branch `workspace-app`; Conventional Commit subjects ≤ 100 characters; raw `cargo` from `src-tauri/`.
- `archivedAt` / `restoredAt`: whole epoch seconds ≥ 0 or null; validation error `field` is the key, message "Choose when the task was archived." / "Choose when the task came back from the archive.".
- Copy: "Archive", "Archive all N", "Done tasks move to the Archive after N days.", "Archived “…”", "Back in Done: “…”", "Dismissed “…”", "Delete N archived tasks?", "They’re deleted for good and can’t be restored. Tasks on the board aren’t touched.", setting "Archive done tasks after", native message "Archive done tasks after 1 to 365 days.".
- History lines: "Archived", "Back from the archive".
- After a record shape change: `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture` (singular, so `contract_fixture_changes_since` runs too), commit the JSON.
- Plan review (2026-11-30) folded in: the list view drops archived tasks; the Archive reuses `filterTasks` (no `filterArchive`); Today's Completed list skips archived tasks; the drawer shows "Archived" with Restore; the browser archive check runs after the Owed-to-me check.
- Full `cargo test` needs to run outside the sandbox (pty/HTTP tests).

## Review Focus

- A task restored from the archive months after it was done stays on the board for `doneDays` more days (restoredAt restarts the clock) — model test in Task 2.
- Undo of Archive / Restore puts back the exact previous `archivedAt` and `restoredAt`, not new times — controller tests in Task 3.
- A done task moved to To do and back to Done starts a fresh clock: native clears both fields, and so does the preview — Rust test in Task 1, preview test in Task 2.
- "Archive all N" with board filters on archives only the N cards the Done column shows — controller test in Task 3.
- Dismissed tasks stored before this change appear neither on the board nor in the Archive — model test in Task 2.

---

### Task 1: Native archive fields and setting wording

**Files:**
- Modify: `src-tauri/src/workspace/tasks.rs` (`task_save`, module doc, tests incl. `contract_fixtures_match_the_real_tasks`)
- Modify: `src-tauri/src/workspace/meetings/model.rs:462` (message)
- Modify: `ui/test/browser/workspace-e2e.mjs:222` (mock message), `:972-1005` (mock `task_save` clears the fields when not done)
- Regenerate: `ui/test/fixtures/contract/task-records.json`, `task-delete.json`

**Interfaces:**
- Produces: task body fields `archivedAt: number|null`, `restoredAt: number|null` (seconds).

- [ ] **Step 1: Write the failing test** `task_save_keeps_archive_times_only_while_done` in `tasks.rs` tests: save a done task with `archivedAt: at` → stored `archivedAt == at`, history ends "Archived" (given as `log`); save `{archivedAt: null, restoredAt: at+10}` → stored; `{archivedAt: "x"}` → `validation`, `field == "archivedAt"`; `{restoredAt: -1}` → `field == "restoredAt"`; move to `todo` → both null; back to `done` → both null.
- [ ] **Step 2: Run** `cd src-tauri && cargo test task_save_keeps_archive_times` — FAIL (fields ignored).
- [ ] **Step 3: Implement** in `task_save`: parse each key when given (`as_i64` ≥ 0, else `invalid`); after the status is decided, set both to null when `status != "done"` or `previous != "done"` and the key wasn't given. Update the module doc's body list. Change the `doneDays` message in `model.rs` and the mock.
- [ ] **Step 4:** In `contract_fixtures_match_the_real_tasks`, save `{"id": "task-done", "archivedAt": at + 400, "log": "Archived"}` before reading; run `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`, then `cargo test tasks::` and `cargo test meetings::` — PASS.
- [ ] **Step 5: Commit** `feat(tasks): keep archivedAt and restoredAt on done tasks`

### Task 2: Archive rule in the model

**Files:**
- Modify: `ui/workspace/tasks-model.js`
- Test: `ui/test/tasks-model.test.mjs`

**Interfaces:**
- Produces:
  - `isArchived(record, doneDays = 14, now = Date.now()) -> boolean`
  - `splitDone(records, doneDays, now) -> {shown, archived}` (was `{shown, older}`)
  - `archivedTasks(snapshot, now = Date.now()) -> Record[]` (newest `doneAt` first; uses `settings.meetings.doneDays ?? 14`)
  - `filterArchive(records, {q, person}, me, {meetingTitle}) -> Record[]` (q over text, notes, owner name/key, meeting title; person as `filterTasks`)
  - `archiveGroups(records, zone) -> [{key: 'YYYY-MM', label: 'November 2026', items}]` by `doneAt` month in `zone`
  - `newTasksView()` gains `archive: false, archiveQ: '', archivePerson: ''`, loses `showOlder`, `showDismissed`
  - `previewTaskSave` keeps/clears the two fields as Task 1 does

- [ ] **Step 1: Write failing tests**: done 15 days ago → archived; done 2 days ago with `archivedAt` → archived; done 30 days ago with `restoredAt` 1 day ago → not archived; `todo` with `archivedAt` → not; `dismissed` → in neither `splitDone` list nor `archivedTasks`; `archiveGroups` of Nov and Oct tasks → two groups, newest first, labels "November 2026", "October 2026"; `filterArchive` by q "pilot" and by person; `previewTaskSave({id, status:'todo'})` on an archived task → both fields null; existing "Show older" test rewritten for `archived`.
- [ ] **Step 2: Run** `node --test ui/test/tasks-model.test.mjs` — FAIL.
- [ ] **Step 3: Implement** the functions above (`doneAt` already gives ms; clock = `max(doneAt(r), restoredAt*1000)`).
- [ ] **Step 4: Run** the same — PASS.
- [ ] **Step 5: Commit** `feat(tasks): work out which done tasks are archived`

### Task 3: Controller actions

**Files:**
- Modify: `ui/workspace/tasks-controller.js`
- Test: `ui/test/tasks-controller.test.mjs`

**Interfaces:**
- Consumes: Task 2's functions; `confirmModal({title, text, confirm, variant, onConfirm})` injected (new factory option, default no-op).
- Produces actions: `tasks-archive` (open page: `archive = true`, clears `archiveQ`, `archivePerson`, `drawer`, `quickAdd`; focus `[data-action="tasks-archive-close"]`), `tasks-archive-close` (focus `[data-action="tasks-archive"]`), `tasks-archive-person` (select value), `task-archive`, `task-archive-all`, `task-unarchive`, `tasks-archive-empty`. Removes `tasks-older`, `tasks-dismissed`, `task-restore`.

- [ ] **Step 1: Write failing tests** (harness with `now = NOW`):
  - `task-archive` on `task-pilot` → `task_save {id, archivedAt: NOW/1000|0, log: 'Archived'}`; toast "Archived “Draft the January pilot plan”" with Undo → `task_save {id, archivedAt: null, restoredAt: null, log: 'Back from the archive'}` (the values before).
  - `task-archive-all` with `filters.who = 'others'` → one save per Done card shown, none for others; toast "Archived 1 done task".
  - `task-unarchive` on `task-room` → `{id, archivedAt: null, restoredAt: NOW/1000|0, log: 'Back from the archive'}`; toast "Back in Done: …"; Undo sends the previous values with log 'Archived'.
  - `task-dismiss` on `task-bug` → `task_delete {id}`; toast "Dismissed “…”" whose Undo saves the returned body.
  - `tasks-archive-empty` → `confirmModal` title "Delete 1 archived task?"; `onConfirm` → one `task_delete` per archived task, also when `archiveQ` filters some out.
  - Deleting the last archive row focuses `#tasks-archive-search`.
- [ ] **Step 2: Run** `node --test ui/test/tasks-controller.test.mjs` — FAIL.
- [ ] **Step 3: Implement**; `shown('done')` always uses `splitDone(...).shown`; `landingAfter` on the archive page picks the next/previous row's `[data-archived="id"] [data-action="task-open"]`, else `#tasks-archive-search`; Dismiss reuses Delete's flow with "Dismissed".
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(tasks): archive, restore and dismiss actions`

### Task 4: Board, Archive page and wiring

**Files:**
- Modify: `ui/workspace/view-tasks.js`, `ui/workspace/workspace.css` (`.ws-task-*` block), `ui/workspace/app.js` (pass `confirmModal`; debounced `tasks-archive-search` input like `tasks-search`; `route('tasks')` sets `state.tasks.archive = false`), `ui/workspace/view-settings-meetings.js:335` (wording), `ui/workspace/tasks-controller.js` (drop `.ws-task-col-more` from the drop anchor)
- Test: `ui/test/workspace.test.mjs` (tasks render tests ~1230-1340)

**Interfaces:**
- Consumes: Tasks 2–3. Markup hooks the tests and the browser checks use: `[data-action="tasks-archive"]` with the count, `.ws-task-col[data-col="done"] [data-action="task-archive-all"]`, `[data-action="task-archive"][data-id]` on done cards and in their menu, `.ws-tasks-archive`, `#tasks-archive-search`, `select[data-action="tasks-archive-person"]`, rows `[data-archived="<id>"]` with `task-open`, `task-unarchive`, `task-delete`.

- [ ] **Step 1: Write failing render tests**: header has Archive with count 1 (`task-room`); no `tasks-older`, no `tasks-dismissed`; Done column has "Archive all 1" and the hint linking `data-tab="meetings-tasks"`; `task-pilot` card has `task-archive`; `tasksPage(s, tasksCtx({archive: true}))` shows `.ws-tasks-archive` with the "November 2026"-style group label, a `[data-archived="task-room"]` row with Restore and Delete, no board; with `archiveQ: 'zzz'` the empty text "Nothing in the archive matches". Replace the "dismissed tasks are listed" test with "a dismissed task is shown nowhere".
- [ ] **Step 2: Run** `node --test ui/test/workspace.test.mjs` — FAIL.
- [ ] **Step 3: Implement** the view (prototype layout "A page"), CSS (rows like `.ws-task-row`, actions shown on hover/focus; remove `.ws-task-dismissed*`, `.ws-task-col-more`, `.ws-task-list-more`), app.js wiring, setting wording ("Archive done tasks after", "They move to the Archive on the Tasks page and stay in the meeting’s tasks.json.").
- [ ] **Step 4: Run** `npm test` — PASS.
- [ ] **Step 5: Commit** `feat(tasks): Archive page and Done column archive controls`

### Task 5: Browser checks and gates

**Files:**
- Modify: `ui/test/browser/workspace-e2e.mjs` (Tasks section ~2963-2972)

- [ ] **Step 1:** Replace the dismiss/Restore check: Dismiss `task-bug` → card gone, toast Undo brings it back to review. Add: archive `task-pilot` from its card → gone from Done; open Archive → rows `task-pilot`, `task-room`; Restore `task-room` → back on the board in Done; screenshot `${tag}-tasks-archive`.
- [ ] **Step 2: Run** (outside the sandbox) `WORKSPACE_E2E_ONLY=… PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs` for the Tasks set, or the full run if Tasks has no set of its own — PASS.
- [ ] **Step 3: Run** `make fmt-check`, `make lint`, `npm test`, `cd src-tauri && cargo test` (outside the sandbox) — all PASS.
- [ ] **Step 4: Commit** `test(tasks): browser checks for the archive`
