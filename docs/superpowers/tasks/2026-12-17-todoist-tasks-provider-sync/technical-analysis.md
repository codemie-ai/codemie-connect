# Technical Research — Two-way task sync with the task provider

**Task**: outbox, sync job, per-field merge, column retention and provider states in codemie-connect
**Generated**: 2026-12-17 (sliced from the task-provider child's technical-analysis.md)
**Research path**: filesystem (scoped workspace)

Workspace root: `/Users/Nikita_Levyankov/repos/codemie-ai`

| Repo id | Path | Revision | Impact |
|---|---|---|---|
| codemie-connect | `codemie-connect` | `9212714a` on `feat/reply-context-plugins`; tree identical to `origin/main` `fe82f386` | affected: no outbox, sync or provider states |
| codemie-connect-marketplace | `codemie-connect-marketplace` | — | reference only: Todoist 1.1.0 error prefixes |

---

## 1. Original Context

Slice of the task-provider child: queue Connect edits, creates and dismissals in an outbox, push and pull on a sync job with per-field merge and column retention, and surface missing/rejected token and offline states without losing or duplicating changes. Builds on `todoist-tasks-provider-read` (active provider, provider tasks shown).

---

## 2. Codebase Findings

### Existing Implementations

- Prior art on `origin/feat/workspace-next` (`1f374796`), introduced by `b345e226`:
  - `src-tauri/src/workspace/task_provider/{sync,outbox,merge,handled}.rs` — every edit saved locally and queued in an outbox; `task_sync` job pushes ≤50 entries/pass, pulls `changedSince` at most every 60 s; three-way per-field merge against `remote.base`, provider-deleted wins; states Local/Ready/Syncing/Offline/RateLimited/NeedsToken/off.
  - UI: `ui/workspace/task-target.js`; browser checks `tasks-provider-checks.mjs`.
- On main: none.
- Local tasks on main: `src-tauri/src/workspace/tasks.rs:1-40` — statuses review/todo/doing/waiting/done/dismissed; `task_save`, `task_delete`.

### Decisions Already in the Code
- None on main for sync; workspace-next sends only tasks past To review and keeps the column locally.

### Task Statements Checked Against the Code
- None beyond the parent's; sync never reached main.

### Consumers of Changed Contracts
- Tasks records — `workspace/tasks.rs` (`task_save`, `task_delete`), `tasks-controller.js`, fixtures `task-records.json`, `task-delete.json`.
- Settings snapshot — provider state shown in Settings › Tasks; `settings` contract fixtures.

### Architecture and Layers Affected
- Workspace core: tasks core, a sync job, outbox and remote base persistence.
- UI: Settings › Tasks state, Tasks actions.

### Integration Points
- Plugin secrets stored under the private root (`workspace/paths.rs:38`); tokens stay out of snapshot types and the webview.
- Provider ops `create`, `update`, `complete`, `remove`, `changedSince` through the `tasks.` service arm.

### Patterns and Conventions
- Workspace writes via store `mutate`.
- Contract fixtures regenerated when a native response shape changes.

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md` (private root, snapshot rules), `testing/testing-patterns.md`.

### Architectural Decisions
- Microsoft tokens and plugin secrets live under the private root, never in snapshot types or the webview.

### Derived Conventions
- None beyond the above.

---

## 4. Testing Landscape

### Existing Coverage
- None on main for sync.
- Workspace-next only: `task_provider/fake.rs` `FakeProvider`, `tasks-provider-checks.mjs`.

### Testing Framework and Patterns
- `cargo test` from `src-tauri/`; `node --test`; browser run via playwright-core.

### Coverage Gaps
- No test template on main for outbox replay, duplicate-create prevention, column retention or provider-deleted wins.

---

## 5. Configuration and Environment

### Environment Variables
- None found.

### Configuration Files
- Outbox and remote base cache under the data root (none on main).

### Feature Flags and Deployment Concerns
- None.

---

## 6. Risk Indicators

- Writes to the user's external task data: duplicate creates or lost edits are user-visible.
- Token missing/rejected and offline states have no pattern on main; secrets must stay under the private root.
- Workspace-next's sync and merge are on a branch 587 commits from main; reference only.

---

## 7. Summary for Complexity Assessment

Main has no outbox, sync job, merge or provider states. Prior art (outbox, `task_sync`, three-way merge, provider states) exists only on the drifted `feat/workspace-next`. Touched layers: workspace tasks core, persistence, Settings › Tasks UI. No test template on main for the sync edge cases.

---

## 8. External References

- `codemie-connect-marketplace/plugins/todoist` (reference only) — error prefixes such as `needs_token:` at about `main.js` lines 190-205.
- `feat/workspace-next` `docs/superpowers/specs/2026-11-23-task-provider-design.md` (reference only).

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- State: `ProviderList` (43-66), held as `Core.task_provider: Mutex<ProviderList>` (`workspace/mod.rs:208`, default at `:595`). Fields: `plugin`, `state: ReadState {Pending, Read, Unreadable}`, `read_at`, `tasks: Vec<Value>`, `seq`, `in_flight`, `good_since_start`, `not_before` (backoff), `active`, `owed`, `chosen` (taskList == provider), `personal`, `zone`.
- Round: `maybe_read_provider` (188) runs on every background tick (`workspace/mod.rs:1131`). It calls `provider_round` (210), which reads `settings.meetings.task_list` and `active_workspace` every round. A read starts when the provider becomes active, every `READ_TICKS = 60`, or when one is owed, but never while one is in flight or before `not_before`. A change of provider resets the list. The ask is `caller.ask_tasks(plugin,"list",{},now+10s)` and is wrapped in `tokio::time::timeout(DEADLINE)`.
- Test seam: `tests::Fake` (378-418), a `PluginCaller` whose `ask_tasks` returns `pending()`. Tests drive the round through `provider_answer`. `tests::{items, read, Fake}` is reused by `tasks.rs:1624-1709`, `changes.rs:398` and `menu_bar.rs:623`.
- Defined at `workspace/meetings/model.rs:383` as `MeetingSettings.task_list: String`. The default is `"provider"` (`:416`). Validation at `:624-631` uses `one_of(["provider","connect"])` with the message "Choose the provider or Connect's own list." The test is at `:687-694`.
- Rust reads it only in `task_provider.rs:234` (`l.chosen = … == "provider"`). Tests set it at `tasks.rs:1629,1652`, `changes.rs:403` and `menu_bar.rs:628`.
- UI: `ui/workspace/view-settings-meetings.js:368-371` holds the Settings › Tasks radios. They appear only when `s.taskProvider` is non-null, and anything other than `connect` shows as `provider`. The write goes through `mutate('settings_update',{meetings:{taskList}})` (asserted in `ui/test/settings-meetings.test.mjs:648-651`).
- Contract fixtures carry `"taskList": "provider"`: `ui/test/fixtures/contract/changes-since.json:347,716,1113` and `meeting-rules-cases.json:386`. The browser mock validates it at `ui/test/browser/workspace-e2e.mjs:282`, and the browser check is at `ui/test/browser/meetings-settings-checks.mjs:351-363`.
- no provider is registered for a name. The prelude answers `!not_found nothing provides “tasks:<op>”` (`plugins/host/prelude.js:413-416`).
- the plugin stopped or was unloaded (`stopped()` `mod.rs:664`; `unload` doc `:523`).
- the manager has gone (`plugins/manager.rs:84`, a different path that applies only to `call_plugin`).
- No code tells a provider-reported `not_found:` apart from a host `not_found` (plugin stopped or op not provided). Both arrive as `AskError::Error(String)`, differing only in a `plugin_error: ` versus `not_found: ` prefix. `AskError` (`workspace/plugin_data.rs:115-120`) has `Timeout`, `Error(String)` and `NotLoaded`.
- `PluginCaller::task_provider` (`plugins/manager.rs:133-139`) reports a provider only when its ops include `list`. `Services::task_provider` (`plugins/services/tasks.rs:63`) picks the lowest plugin id. `OPS` (tasks.rs:10-18) is `status, list, changedSince, create, update, complete, remove`.
- `ask_tasks` (`manager.rs:479-491`) returns `NotLoaded` while any reload is pending. It sends `tasks:{op}` with no retry.
- Provider tasks live in memory only. `refuse_provider_id` (`workspace/tasks.rs:716-725`) rejects `task_save`/`task_delete` for a provider id with "Changes to it come with sync."
- Spec: an `update`/`complete`/`remove` "answered with `not_found` is dropped". Todoist's `remove` catches its own 404 and answers `{removed:true}` (main.js:466-476). `complete` answers `not_found` only when the task cannot be read after closing (455-466). `update` GETs first and throws `not_found` on a 404 (432).
- Spec: "the read mapping does not yet keep [key] (`task_provider.rs:148-179`)". **Holds**.
- Spec: "reads them with `list` every 60 ticks … hides Connect-made tasks while a provider is in use". **Holds**: `READ_TICKS`, and `ui/workspace/tasks-model.js:28-31` `tasksOf`.
- Plugin `list` answers `{tasks:[…]}` (main.js:372-375), but `checked` needs a bare array (`task_provider.rs:113`). The host test plugin returns `[1]` (`manager.rs:1238`). **Unverified** whether anything unwraps `tasks`. Nothing found in the core does.
- `provider_view` → snapshot `taskProvider` (`workspace/mod.rs:1425`), delta (`workspace/changes.rs:317`), `models.rs:412`, `repository.rs:863`. UI readers: `ui/workspace/changes.js:8` (WHOLE key), `tasks-model.js:25-31`, `view-tasks.js:45`, `view-settings-meetings.js:368`.
- `provider_tasks_read` → due-today reminder (`tasks.rs:666`) and menu-bar count (`menu_bar.rs:215`).
- `provider_awaiting_first_read` → reminder wait until noon (`tasks.rs:639`).
- `provider_owns` → `refuse_provider_id` → `task_op` (`tasks.rs:730`).
