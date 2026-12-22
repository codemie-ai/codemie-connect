# Technical Research — Provider tasks on Today and Tasks (read path)

**Task**: one active task provider, Settings › Tasks, provider tasks on Today/Tasks/counts/reminders in codemie-connect
**Generated**: 2026-12-17 (sliced from the task-provider child's technical-analysis.md)
**Research path**: filesystem (scoped workspace)

Workspace root: `/Users/Nikita_Levyankov/repos/codemie-ai`

| Repo id | Path | Revision | Impact |
|---|---|---|---|
| codemie-connect | `codemie-connect` | `9212714a` on `feat/reply-context-plugins`; tree identical to `origin/main` `fe82f386` | affected: Today/Tasks read only local tasks; no provider selection |

---

## 1. Original Context

Slice of the task-provider child: one active provider selected in a Settings › Tasks surface; provider tasks replace Connect's list on Today (due today and overdue), Tasks, Open tasks, menu-bar count and reminders; turning the provider off restores Connect's own list. Builds on `todoist-tasks-provider-role` (`ctx.tasks.provide`, `list`/`status` ops).

---

## 2. Codebase Findings

### Existing Implementations

- Prior art on `origin/feat/workspace-next` (`1f374796`), introduced by `b345e226`:
  - `src-tauri/src/workspace/task_provider/{mod,ops,keys,wire}.rs` — one active provider, `"local"` default or `"plugin:<id>"` (`TaskSettings.provider`); provider tasks cached and mapped to task records.
  - UI: `ui/workspace/settings-tasks.js`, `task-provider-watch.js`; browser checks `settings-tasks-checks.mjs`; design doc `docs/superpowers/specs/2026-11-23-task-provider-design.md`.
- On main: none.
- Local tasks on main: `src-tauri/src/workspace/tasks.rs:1-40` — `commitment` records, statuses review/todo/doing/waiting/done/dismissed. Today's Tasks card `ui/workspace/view-today.js:43-45,131,468-476` reads `records(s,'commitment')` only; "Open tasks" stat `view-today.js:353-366`.

### Decisions Already in the Code
- Today and Tasks read only local `commitment` records.
- Due-today reminders come from `due_today_reminders` in `workspace/tasks.rs`; menu-bar count from `workspace/mod.rs:4457`.

### Task Statements Checked Against the Code
- "doesn't show tasks correctly on Today" — Today reads only local `commitment` records.

### Consumers of Changed Contracts
- Tasks records — `workspace/tasks.rs` (`due_today_reminders`), `view-today.js`, `tasks-model.js`, `tasks-controller.js`, `view-tasks.js`, menu-bar count (`workspace/mod.rs:4457`), fixtures `task-records.json`.
- Settings snapshot — no `Settings.tasks` on main; `settings` contract fixtures.

### Architecture and Layers Affected
- Workspace core: `workspace/tasks.rs`, `workspace/mod.rs` (menu-bar count), settings models.
- UI: `view-today.js`, `view-tasks.js`, `tasks-model.js`, a Settings › Tasks surface.

### Integration Points
- Provider calls go through the `tasks.` service arm added in `todoist-tasks-provider-role`.

### Patterns and Conventions
- Tauri commands: caller check first, registered in `app_page_only`.
- Workspace writes via store `mutate`.
- Contract fixtures regenerated when a native response shape changes.

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md`, `testing/testing-patterns.md`; no task-provider text on main.

### Architectural Decisions
- None specific to this slice.

### Derived Conventions
- None beyond the above.

---

## 4. Testing Landscape

### Existing Coverage
- Local task records and Today/Tasks views through existing contract fixtures and `node --test` view tests.
- Workspace-next only: `task_provider/fake.rs` `FakeProvider`, `settings-tasks-checks.mjs`.

### Testing Framework and Patterns
- `cargo test` from `src-tauri/`; `node --test`; browser run via playwright-core; contract fixtures.

### Coverage Gaps
- No test for provider-fed tasks on Today, Tasks, counts or reminders.
- No fake provider on main.

---

## 5. Configuration and Environment

### Environment Variables
- None found.

### Configuration Files
- Settings snapshot gains the active provider choice (none on main).

### Feature Flags and Deployment Concerns
- None.

---

## 6. Risk Indicators

- Today/Tasks, counts and reminders read only local `commitment` records; several consumers change at once.
- A provider list replaces Connect's list, so turning it off must restore Connect's list untouched.
- Workspace-next's provider core is on a branch 587 commits from main; reference only.

---

## 7. Summary for Complexity Assessment

Main has no provider selection, no Settings › Tasks and no path for provider tasks into Today, Tasks, the Open tasks number, the menu-bar count or reminders; all read local `commitment` records. Prior art lives on the drifted `feat/workspace-next`. Touched layers: workspace tasks core and settings, Today/Tasks/Settings UI, contract fixtures.

---

## 8. External References

- `feat/workspace-next` `docs/superpowers/specs/2026-11-23-task-provider-design.md` (reference only).

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- Storage is `Services.tasks: Mutex<BTreeMap<String, Vec<String>>>` (`plugins/services/mod.rs:283`, initialised at `:310`). `forget(id)` removes the entry (`mod.rs:382`), so the next-lowest id becomes active. Dispatch is `n.starts_with("tasks.") => tasks::call` (`mod.rs:462`).
- The functions stay in the plugin worker. The prelude registers them as host providers named `tasks:<op>` (`plugins/host/prelude.js:317-331`) and drops any earlier `tasks:` keys first. The host reaches them with `host.ask(id, "tasks:list", args)` (tests at `plugins/host/mod.rs:1375-1452`). Nothing outside the tests issues a `tasks:<op>` ask.
- **Consumers of `task_provider()`**: only tests (`tasks.rs:83`, `plugins/manager.rs:1183`). No production caller. `PluginManager::services()` (`manager.rs:528`) is the public accessor.
- `MenuBarSettings {show, off: Vec<String>}` (`:17-60`) is stored as `Settings.menu_bar` (`workspace/models.rs:285`) and edited via `settings_update {menuBar}` through `apply` (`:33`). `off` is a list of source ids. An id that no source registers is ignored (`:20`, test `:398`).
- **Only one source is registered**: `INBOX = "inbox"` (`:63`), with the label "Inbox: needs you", in `Core::new` (`workspace/mod.rs:584-588`). The `Core.menu_bar` field is at `mod.rs:201`.
- **Triggers**: `Core::emit("workspace:changed")` sets `menu_bar_dirty` (`mod.rs:994-997`). The background round recounts when dirty or every 30 ticks (`mod.rs:1126-1130`). The recorder's tray thread calls `render_menu_bar` (`mod.rs:3515`).
- **UI consumers**: the Settings rows `menuBarRows` (`ui/workspace/view-settings.js:185-189`) hard-code a single source toggle `data-source="inbox"`. The toggle handler `ui/workspace/app.js:2469-2473` writes `menuBar.show` / `menuBar.off`.
- The caller abstraction is `trait PluginCaller` (`workspace/plugin_data.rs:43-92`): `call_plugin`, `ask_reply_source`, `reply_sources`, `list_playbooks` and `features`. Each defaults to `NotLoaded`/empty. `AskError {Timeout, Error(String), NotLoaded}` (`plugin_data.rs:98-105`). **The trait has no task method today.** It is stored in `Core.plugin_caller: OnceLock<Arc<dyn PluginCaller>>` (`mod.rs:175`) and set once (`plugin_data.rs:172`).
- Production implementation: `ManagerCaller(Weak<PluginManager>)` (`plugins/manager.rs:95-135`, set at `:220`). `PluginManager::ask_reply_source` (`:435-452`) works like this:
- It then calls `host.ask_by(plugin, "replyContext.source:<id>", ask, deadline)`. `ask_by` (`plugins/host/mod.rs:341`) claims a call still queued at the deadline so it never starts.
- **Consumers of the gather**: `workspace/voice/pipeline.rs:311` and `workspace/voice/playbooks.rs:410`. **Test implementations of `PluginCaller`**: `recording/setup.rs:674,792,828,859`, `workspace/ai_jobs.rs:2811,2877`, `workspace/meeting_alert/tests.rs:575` and the fakes in `reply_context/mod.rs` tests.
- The active provider is chosen implicitly (lowest plugin id, `tasks.rs:62-67`). The alternative, a stored user selection, is not present on main. No reason is recorded.
- Plugin asks from Core go through the `PluginCaller` trait (with a `Weak` reference to the manager to avoid an Arc cycle, `plugin_data.rs:41-42`), never through `PluginManager` directly.
- Spec: "`Services::task_provider()`, `plugins/services/tasks.rs:63`". **Holds.**
- Spec: "The menu-bar count counts only Inbox (`menu_bar.rs:62-63`, `mod.rs:585-587`)". **Holds**: `INBOX` is at `:63` and the registration at `mod.rs:585-586`.
- Spec: "Connect's core calls the provider's `list` op through the existing plugin caller (the pattern at `workspace/reply_context/mod.rs:147-163`)". **Holds in part.** The pattern is at those lines (caller lookup, lazy deadline ask). However, `PluginCaller` exposes no method that reaches a `tasks:<op>` provider; `ask_reply_source` hard-codes the `replyContext.source:` prefix (`manager.rs:448`). `call_plugin` goes to `PluginManager::call` with a command name, not a provider. A task ask has nothing to reuse as-is.
- `menu_bar::Sources` / `MenuBarSettings.off`: `Core::new`, `recount_menu_bar`, the tests at `menu_bar.rs:313-420`, and the UI at `view-settings.js:185-189` and `app.js:2469-2473`.
- `Services.tasks` / `task_provider()`: tests only (`tasks.rs`, `manager.rs:1183`, `host/mod.rs:1375+`).
