# Provider tasks on Today and Tasks (read path) Implementation Plan

> **For agentic workers:** Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** While a task provider is registered and the user has not picked "Connect's own list", its open tasks are the one list Today, Tasks, Open tasks, the menu-bar count and the due-today reminder use. Connect's records stay untouched.

**Architecture:** Core holds the mapped provider list in memory (new `workspace/task_provider.rs`) and fills it from a spawned, single-flight `tasks:list` ask through two new `PluginCaller` methods. The list reaches the window whole as `taskProvider` in the Snapshot and in the `changes_since` tail, never as `records`. The UI reads tasks only through `tasksOf(s)`.

**Tech Stack:** Rust (Tauri core, `cargo test` from `src-tauri/`), vanilla JS UI (`node --test ui/test/`), JSON contract fixtures.

**Spec:** `docs/superpowers/tasks/2026-12-17-todoist-tasks-provider-read/spec.md` (read it with this plan).

Commit per task using the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`).

## Global Constraints

- `settings.meetings.taskList = "provider" | "connect"`, default `"provider"`. `settings.meetings` is the only home of task settings.
- `taskProvider = null | { plugin, name, state: "read" | "unreadable", readAt?, inUse, tasks: [...] }`. It is sent only while `personal` is the active workspace.
- Task body fields: `id, text, notes, due, owner, ownerName, status, meetingId, url, labels, updatedAt, providerKind, providerSource`.
- Wrong shape: more than 5,000 items, any `text` over 2,000 chars, or any `notes` over 20,000 chars. A wrong-shaped answer is a failed read.
- Reads: on activation and every 60 ticks, spawned (never awaited in the round), with a 10 s deadline. Single-flight. Only the answer of the latest read started is applied.
- Reminder wait cut-off: 12:00 in the workspace time zone. Menu-bar source label: "Tasks due or overdue". Tooltip stays "N need you".
- Provider tasks are never written to the repository, never put in `records`, and never cached across a failed read or a restart.
- After any snapshot, delta or settings shape change: `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`, then commit the JSON with the task.

## Open risks settled (spec "Known gaps")

- **Requests per `list`:** Todoist 1.1.0 `list` (`codemie-connect-marketplace/plugins/todoist/main.js:372-375`) pages `GET /tasks` at 200 per page (`PAGE`, `:206`) until `next_cursor` is empty, up to 100 pages (`:207-208`). With Show = project it also looks up the project once and keeps it in `project.json`. So one read costs ceil(open tasks / 200) requests, at least 1. One read every 60 ticks (1 s ticks, `mod.rs:1042`) is 15 reads per 15 minutes. Under the 5,000-item cap that is at most 25 pages × 15 = 375 requests, below about 1,000. **The cadence of 60 ticks stands.** Two backoffs keep it under the limit outside the cap (Task 3):
  - Above 5,000 items the plugin still fetches up to 100 pages before Connect rejects the answer. After a wrong-shaped answer over the item cap, the next read waits 900 ticks.
  - A `rate_limited:<n>` error (`main.js:176-188`) delays the next read by at least `n` seconds.
- **`due.date` with a time:** `fromTodoist` passes `item.due?.date` raw (`main.js:158`). Todoist API v1 sends `YYYY-MM-DD` for all-day tasks. Timed tasks get `YYYY-MM-DDTHH:MM:SS`, which is floating, or the same with `Z` when the task has a fixed zone. The mapping handles all three (Task 3).
- **`owner`:** the plugin sends `owner` as `{name, address}` or null (`main.js:143,161`), not a string. The mapping maps it as follows:
  - `owner` becomes `address`, else `name`, else `"You"`;
  - `ownerName` becomes `name`.

  This keeps Rust `is_mine` (`tasks.rs:114`) and the JS `isMine` (`tasks-model.js:47`) working on one string rule.

## Review Focus

- A provider that answers once and then fails: views, the badge and the menu bar fall back to Connect's list in the same update (Task 3 test `failed_read_clears_list`).
- An old slow read landing after a newer failure must not bring the list back (Task 3 test `stale_answer_dropped`).
- Switching to a work workspace: no `taskProvider`, and the reminder stays quiet (Task 4 test `non_personal_has_no_provider`).
- A UI path not on Today or Tasks (the inbox "Add a task", the commitment dialog, undo) saving a provider id with text (Task 5 test `save_with_provider_id_and_text_refused`).
- A timed task due today at 23:30 UTC in a UTC+3 zone lands on tomorrow (Task 3 mapping test `due_with_z_uses_workspace_zone`).

---

## Task 1: PluginCaller methods for the task provider

**Files:**
- Modify: `src-tauri/src/workspace/plugin_data.rs:43-94`
- Modify: `src-tauri/src/plugins/manager.rs:95-135` (ManagerCaller), `:432-453` (new `ask_tasks` beside `ask_reply_source`)
- Test: `src-tauri/src/plugins/manager.rs` (tests module, next to the `task_provider` test at `:1183`)

**Interfaces:** Produces `PluginCaller::task_provider(&self) -> Option<(String, Vec<String>)>` (default `None`) and `PluginCaller::ask_tasks(&self, plugin: &str, op: &str, args: Value, deadline: Instant) -> BoxFuture<'static, Result<Value, AskError>>` (default `Err(NotLoaded)`).

Test-first: yes — `ask_tasks_reaches_the_list_provider`: a loaded plugin that calls `ctx.tasks.provide({list})` answers `ask_tasks(id, "list", {}, now+10s)` with its value. An unloaded plugin, or a pending reload, answers `NotLoaded`. `task_provider()` returns `None` when the provider registered no `list`.

- [ ] Write the test using the host-ask fixture shape at `plugins/host/mod.rs:1375-1452`. Run `cargo test ask_tasks_reaches`. Expect a compile failure.
- [ ] Add both trait methods with their defaults. Implement them on `ManagerCaller` through `Weak::upgrade`, the way `ask_reply_source` does.
- [ ] Add `PluginManager::ask_tasks`. It returns `NotLoaded` while `reloads_pending() > 0` or the plugin is not in `loaded` (the same check as `reply_ready`, without the grant read). It then calls `host.ask_by(plugin, &format!("tasks:{op}"), args, deadline)` and maps errors with `ask_error`.
- [ ] `task_provider()` returns `services.task_provider()` and keeps it only when its ops contain `"list"`.
- [ ] Run the test and expect PASS. Existing `PluginCaller` test implementations compile unchanged.

## Task 2: The `taskList` setting

**Files:**
- Modify: `src-tauri/src/workspace/meetings/model.rs:355-390` (field), `:569` (apply key)
- Test: `src-tauri/src/workspace/meetings/model.rs` tests; settings contract fixtures under `ui/test/fixtures/contract/`

**Interfaces:** Produces `MeetingSettings.task_list: String` (serde `taskList`, default `"provider"`).

Test-first: yes — `task_list_defaults_to_provider_and_accepts_connect`: the default is `"provider"`, applying `{taskList:"connect"}` stores `"connect"`, and `{taskList:"other"}` is a validation error on field `taskList`.

- [ ] Write the test. Run it and expect FAIL.
- [ ] Add the field with default `"provider"`. Add an apply arm that accepts only `provider` or `connect`, with the message "Choose the provider or Connect's own list."
- [ ] Run the test and expect PASS. Regenerate the contract fixtures.

## Task 3: The in-memory provider list (map, validate, read, state)

**Files:**
- Create: `src-tauri/src/workspace/task_provider.rs`
- Modify: `src-tauri/src/workspace/mod.rs:175` (new `Core.task_provider: Mutex<ProviderList>` field, initialised in `Core::new`), `:1048-1134` (background round hook), module declaration
- Test: `src-tauri/src/workspace/task_provider.rs` (`#[cfg(test)] mod tests` with a fake `PluginCaller`)

**Interfaces:**
- Consumes: Task 1's methods and Task 2's `task_list`.
- Produces:
  - `pub(crate) fn map_item(item: &Value, zone: chrono_tz::Tz) -> Option<Value>`
  - `Core::provider_tasks(&self) -> Option<Vec<Value>>`: `Some` only while the list is in use.
  - `Core::provider_view(&self) -> Value`: the `taskProvider` shape, or null.
  - `Core::provider_awaiting_first_read(&self) -> bool`
  - `Core::provider_owns(&self, id: &str) -> bool`

`ProviderList` holds:
- `plugin: Option<String>`
- `state: Read | Unreadable | Pending`
- `read_at: Option<i64>`
- `tasks: Vec<Value>`
- `seq: u64` (latest read started)
- `in_flight: bool`
- `good_since_start: bool`
- `not_before: i64` (backoff)

`in_use` is true when all of these hold:
- a provider is registered;
- `task_list == "provider"`;
- `state == Read`;
- `personal` is active.

`name` is the plugin id. `task_provider()` carries no display name.

Test-first: yes — `due_with_z_uses_workspace_zone` in the `task_provider.rs` tests module fails first. `map_item(&json!({"id":"1","text":"t","due":"2026-12-17T23:30:00Z"}), Europe/Moscow)` must give `due == "2026-12-18"`, and fails because `map_item` does not exist yet. The rest of the module's tests are written with it:
- mapping:
  - `due_all_day_kept`
  - `due_floating_time_takes_date`
  - `due_with_z_uses_workspace_zone`
  - `due_invalid_or_before_2000_is_null`
  - `empty_owner_is_you`
  - `owner_object_maps_address_and_name`
  - `kind_and_source_renamed`
  - `done_items_dropped`
- validation: `over_5000_items_is_unreadable`, `long_text_or_notes_is_unreadable`
- reads:
  - `failed_read_clears_list` (error, `Timeout`, wrong shape)
  - `stale_answer_dropped` (start read A, start read B, B fails, A answers: the list stays cleared)
  - `single_flight` (no second ask while one is in flight)
  - `reads_on_activation_and_every_60_ticks`: covers activation from `Pending` at tick 1 and re-activation after `taskList` returns to `"provider"`. Each asks `list` at once, without waiting for tick 60.
  - `rate_limited_delays_next_read`
  - `oversize_backs_off_900_ticks`
- `change_emits_once` (`workspace:changed` and `menu_bar_dirty` only when the tasks or the state change; an identical read emits nothing)

- [ ] Write the tests. Run `cargo test task_provider` and expect FAIL.
- [ ] Implement `map_item`. `due` takes one of these forms:
  - a 10-char `YYYY-MM-DD`;
  - a datetime with `Z` or an offset, converted to `zone`, then its date;
  - a floating datetime, whose first 10 chars are used.

  It is null when unparsable or when the year is before 2000 (`DUE_YEAR_MIN`). The other fields: `status:"todo"`, `kind` becomes `providerKind`, `source` becomes `providerSource`, and `key` is dropped.
- [ ] Implement validation and the read.
  - `Core::maybe_read_provider(self: &Arc<Self>, ticks: u64)` is called each round. It starts a read in two cases:
    - on activation: "a list-capable provider is registered and `task_list == "provider"`" turns true, compared with the previous round. This does not depend on `state`, so a `Pending` or `Unreadable` list is read at once.
    - on `ticks % 60 == 0`.

    It starts none while `in_flight`, or while `now() < not_before`.
  - The read is spawned with `tauri::async_runtime::spawn` and a 10 s deadline. The answer is applied only when its seq equals `seq`.
  - Any failure sets `Unreadable` and clears the tasks.
  - A provider that goes away resets the list to `Pending` with no tasks.
- [ ] Run the tests and expect PASS.

## Task 4: `taskProvider` in the snapshot and the delta

**Files:**
- Modify: `src-tauri/src/workspace/models.rs:387-410` (add `task_provider: Value` to `Snapshot`), `src-tauri/src/workspace/repository.rs:861` (default null), `src-tauri/src/workspace/mod.rs:1417-1418`, `src-tauri/src/workspace/changes.rs:313-318`
- Modify: `ui/workspace/changes.js:8` (add `'taskProvider'` to `WHOLE`)
- Test: `src-tauri/src/workspace/changes.rs` tests (key lists at `:539`, `:1064`), `ui/test/changes.test.mjs`; snapshot and delta contract fixtures

**Interfaces:** Consumes `Core::provider_view()`. Produces `snapshot.taskProvider` and `delta.taskProvider`.

Test-first: yes — `snapshot_and_delta_carry_task_provider` in the `changes.rs` tests module fails first. It sets a fake provider and applies one good read of task `"p1"`. It then asserts these on both the `snapshot` and the `changes_since` answers, and fails because neither has the key:
- `taskProvider.inUse == true`;
- `taskProvider.tasks[0].id == "p1"`;
- no `records` entry has id `"p1"`.

The other tests:
- With no provider, `taskProvider` is null.
- `non_personal_has_no_provider`: a work workspace gives null.
- JS, in `ui/test/changes.test.mjs`: `applyChanges` replaces `taskProvider` whole.

- [ ] Write the tests and expect FAIL.
- [ ] Fill the field in both builders and add it to `WHOLE`.
- [ ] Run the tests and expect PASS. Regenerate the contract fixtures.

## Task 5: Native task operations refuse provider ids

**Files:**
- Modify: `src-tauri/src/workspace/tasks.rs:705-725` (`task_op`, before the match)
- Modify: `src-tauri/src/workspace/mod.rs:1739-1752` and `:1783-1789` (the `commitment` branches of LocalSave and LocalDelete)
- Test: `src-tauri/src/workspace/tasks.rs` tests

**Interfaces:** Consumes `Core::provider_owns(id)`.

Test-first: yes — `save_with_provider_id_and_text_refused` in the `tasks.rs` tests module fails first. A provider is in use with task `"p1"`. Each of these requests with `{id:"p1", text:"x"}` must give a `validation` error with the message "This task comes from your task provider. Changes to it come with sync.":
- `task_save`
- `task_delete`
- `local_save{kind:"commitment"}`
- `local_delete{kind:"commitment"}`

No record `"p1"` may be written, and the revision must not move. Today `task_save` creates a local task, so the test fails. The other tests:
- `local_ids_unaffected`.

- [ ] Write the tests and expect FAIL.
- [ ] Add the check at the three entry points, after the active workspace is resolved. Take the id from `req.data["id"]`.
- [ ] Run the tests and expect PASS.

## Task 6: Due-today reminder on the list in use

**Files:**
- Modify: `src-tauri/src/workspace/tasks.rs:617-668` (`due_today_reminders`)
- Test: `src-tauri/src/workspace/tasks.rs` tests

**Interfaces:** Consumes `provider_tasks()` and `provider_awaiting_first_read()`. The latter is true when all of these hold:
- the setting is `provider`;
- a provider is registered;
- there has been no good read since start.

Test-first: yes — `reminder_counts_provider_tasks_due_today_including_no_owner` in the `tasks.rs` tests module fails first. A provider is in use with two tasks due today, one owned by "You" and one with no owner. There are no local tasks. At 09:00 `due_today_reminders` must queue one notification titled "2 tasks due today". It fails because the reminder reads only local `commitment` records. The other tests:
- `reminder_counts_provider_tasks_due_today_including_no_owner` (AC1)
- `reminder_waits_for_first_read_before_noon`: at 09:30 with no read, no day is decided and no notification is sent. A good read at 10:00 makes the next round notify (AC9).
- `reminder_uses_connect_after_noon_without_read`
- `reminder_unchanged_without_provider` (AC6)

- [ ] Write the tests and expect FAIL.
- [ ] Return early, before the bookkeeping record is written, when `provider_awaiting_first_read()` is true and the local hour is before 12. Take the candidate bodies from `provider_tasks()` when it is `Some`, else from the local records (unchanged). Apply the same open/due/`is_mine` filter to the bodies.
- [ ] Run the tests and expect PASS.

## Task 7: Menu-bar source "Tasks due or overdue"

**Files:**
- Modify: `src-tauri/src/workspace/menu_bar.rs:63` (add `pub const TASKS: &str = "tasks"`), `:141-197` (report TASKS)
- Modify: `src-tauri/src/workspace/mod.rs:584-588` (register TASKS, "Tasks due or overdue"), `ui/workspace/view-settings.js:185-189` (second source row, `data-source="tasks"`)
- Test: `src-tauri/src/workspace/menu_bar.rs` tests (`:313-420`), `ui/test/workspace.test.mjs` (settings rows)

**Interfaces:** Consumes `provider_tasks()`.

Test-first: yes — `tasks_source_counts_due_or_overdue_provider_tasks` in the `menu_bar.rs` tests module fails first. A provider is in use with tasks due yesterday, today, tomorrow and undated. After `recount_menu_bar`, the `tasks` source must report `Count::Known(2)`. It fails because the `tasks` source is neither registered nor counted. The other tests:
- `tasks_source_unknown_without_provider` (the total equals main's)
- `tasks_source_counts_due_or_overdue_provider_tasks` (future and undated tasks are excluded)
- `tasks_source_off_reports_unknown`
- JS: the menu-bar settings render a toggle with `data-source="tasks"` that is unchecked when `off` includes `tasks`.

- [ ] Write the tests and expect FAIL.
- [ ] In `recount_menu_bar`, report TASKS as `Known(n)` while `provider_tasks()` is `Some` and the source is on. `n` counts tasks with `due <= today` in the workspace zone. Otherwise report `Unknown`. The Inbox path is unchanged.
- [ ] Add the Settings row with the text "Your provider's tasks due today or overdue." The existing `menu-bar-toggle` handler (`app.js:2469-2473`) reads `data-source`. Confirm it needs no change.
- [ ] Run the tests and expect PASS.

## Task 8: `tasksOf` as the only reader of the task list

**Files:**
- Modify: `ui/workspace/tasks-model.js:24`
- Modify: `ui/workspace/shell.js:123`, `ui/workspace/meetings-model.js:509,515`, `ui/workspace/twin-model.js:394`, `ui/workspace/view-inbox.js:363`, `ui/workspace/view-today.js:131`, `ui/workspace/status-smoke.js:84`
- Test: `ui/test/tasks-model.test.mjs`, `ui/test/shell-nav.test.mjs`, `ui/test/meetings-model.test.mjs`, `ui/test/status-smoke.test.mjs`

**Interfaces:**
- Produces `tasksOf(s)`. When `s.taskProvider?.inUse`, it returns each provider task as `{id, kind:'commitment', source:'plugin:<plugin>', provider:true, updatedAt, data: task}`. Otherwise it returns the `commitment` records as today.
- Produces `providerInUse(s) -> boolean`.

Test-first: yes — `tasksOf_returns_provider_tasks_when_in_use` in `ui/test/tasks-model.test.mjs` fails first. The snapshot has one local `commitment` `"c1"` and `taskProvider {inUse:true, plugin:"todoist", tasks:[{id:"p1"}]}`. `tasksOf(s)` must return exactly one item, with `id "p1"`, `provider true` and `source "plugin:todoist"`. It fails because `tasksOf` returns `"c1"`. The other tests:
- `tasksOf_returns_provider_tasks_when_in_use`
- `tasksOf_returns_commitments_when_not_in_use_or_unreadable` (AC3, AC4)
- `meetingTasks_uses_provider_meetingId` (each task appears once)
- `review_badge_is_zero_with_provider`
- status-smoke counts the list in use

- [ ] Write the tests and expect FAIL.
- [ ] Change `tasksOf`, add `providerInUse`, and route the seven readers through `tasksOf`.
- [ ] Run `node --test ui/test/` and expect PASS.

## Task 9: Today and Tasks in provider mode (read-only)

**Files:**
- Modify: `ui/workspace/view-today.js:353-366` (Open tasks), `:468-500` (Tasks card)
- Modify: `ui/workspace/view-tasks.js` (board render)
- Modify: `ui/workspace/tasks-controller.js` (drag and edit entry points)
- Test: `ui/test/workspace.test.mjs`, `ui/test/tasks-controller.test.mjs`

**Interfaces:** Consumes `providerInUse(s)` and `tasksOf(s)`.

Test-first: yes — `today_provider_card_shows_due_today_and_overdue_only` in `ui/test/workspace.test.mjs` fails first. The provider is in use with tasks due today, yesterday, tomorrow and undated. The rendered Today Tasks card must list only the first two titles, and the Open tasks stat must read 4. It fails because Today reads local `commitment` records. The other tests:
- `today_provider_card_shows_due_today_and_overdue_only`: tasks dated today, yesterday, tomorrow and undated are given. Only the first two are shown. Open tasks counts all four (AC1).
- `tasks_board_lists_every_provider_task_once_in_todo` (AC2)
- `provider_mode_hides_controls_and_shows_sync_line`: there is no `commitment-toggle`, no `commitment-add` form, no dismiss control, and no drag or edit affordance. The line "Changes to these tasks come with sync." is present (AC5).
- `controller_ignores_drag_edit_and_dismiss_on_provider_tasks`

- [ ] Write the tests and expect FAIL.
- [ ] Today filters `due <= today` with `m.zone` while in provider mode. It renders the rows without the checkbox and the Add task menu. Tasks renders only the To do column, with cards that are not draggable, not editable and have no dismiss control. Guard the controller's move, edit and dismiss handlers on `r.provider`.
- [ ] Run `node --test ui/test/` and expect PASS.

## Task 10: Provider section in Settings › Tasks

**Files:**
- Modify: `ui/workspace/view-settings-meetings.js:478` (`tasksPanel`, provider section first)
- Test: `ui/test/settings-meetings.test.mjs`

**Interfaces:** Consumes `s.taskProvider` and `settings.meetings.taskList`. It writes with `settings_update {meetings:{taskList}}` through the existing settings path.

Test-first: yes — `shows_could_not_be_read_when_unreadable_without_no_tasks_or_raw_error` in `ui/test/settings-meetings.test.mjs` fails first. The `meetings-tasks` tab is rendered with `taskProvider {state:"unreadable", plugin:"todoist", name:"todoist", tasks:[]}`. The rendered HTML must:
- contain "Connect couldn't read your provider's tasks";
- contain neither "No tasks" nor any error text.

It fails because the tab has no provider section. The other tests:
- `tasks_tab_names_provider_and_offers_connect_list`
- `shows_last_read_time_when_read`
- `shows_could_not_be_read_when_unreadable_without_no_tasks_or_raw_error` (AC4)
- `no_section_without_provider`
- `choosing_connect_sends_taskList_connect`

- [ ] Write the tests and expect FAIL.
- [ ] Render the section:
  - a radio or switch between "<name>" and "Connect's own list";
  - a status line: "Read at HH:MM", or "Connect couldn't read your provider's tasks. Connect's own list shows meanwhile."

  The section is hidden when `taskProvider` is null.
- [ ] Run `node --test ui/test/` and expect PASS.
