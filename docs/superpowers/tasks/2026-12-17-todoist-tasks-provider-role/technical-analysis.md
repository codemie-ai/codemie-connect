# Technical Research

**Task**: plugins tasks-provider plugin-host manifest-requires
**Generated**: 2026-12-17T15:44:09Z
**Research path**: filesystem (worktree `todoist-provider-role`, HEAD `fe82f386` = origin/main)

---

## 1. Original Context

(verbatim requirements — read the approved story at /Users/Nikita_Levyankov/repos/codemie-ai/codemie-connect/.claude/worktrees/todoist-provider-role/docs/superpowers/tasks/2026-12-17-todoist-tasks-provider-role/story.md; it is the task: "Task-provider role and load-time requirement check" — add the Connect-wide tasks_provider feature / tasks role so a plugin can register as the task provider via ctx.tasks.provide({status,list,changedSince,create,update,complete,remove}), with the tasks.* service arm and forget-on-unload; and re-check a plugin's manifest `requires` at every load so a plugin needing a capability Connect lacks isn't run and Settings → Plugins names the missing capability instead of a raw script error. Prior art for the provider role exists only on branch feat/workspace-next (far drifted); main's reply-context role is the nearest pattern.)

Story ACs: AC1 a plugin requiring the task-provider capability loads with no error; AC2 a plugin requiring a capability Connect lacks is not run and Settings → Plugins names it; AC3 a plugin not declaring the tasks role is refused registration, Connect's own tasks unaffected. D4: Connect-wide role, "one active at a time". D5: check at every load.

---

## 2. Codebase Findings

### Existing Implementations

**Purpose A — a plugin registers as a provider of something Connect asks it for.**
- Reply-context role: `src-tauri/src/plugins/services/reply_context.rs:26-45` `replyContext.provide` — gate is `uses.replyContext` (agreed `uses` key), not `provides`; stores `Registration{sources,playbooks}` per plugin in `Services.reply_context` (`services/mod.rs:276`, a BTreeMap: many plugins at once, no single-active rule). Readers: `Services::reply_sources/reply_plugins/reply_has_playbooks` (`reply_context.rs:110-130`) → `manager.rs:436-500` (`ask_reply_source`, `list_playbooks`, `reply_sources`) → caller trait `manager.rs:108-130` → `workspace/reply_context/`. Distance: same shape (declarations host-side, functions in the worker), different domain.
- Prelude side: `host/prelude.js:193` `providers` Map; `:317-341` `ctx.replyContext.provide` calls `direct('replyContext.provide')` first (host refusal throws before any provider is stored), then sets `replyContext.source:<id>`; host asks via `host.ask_by(plugin, "<provider>")` (`manager.rs:448-452`).
- Deliver provider: `services/deliver.rs:35-69` `deliver.provide(kind)` gated by `uses.deliver_provider.kinds`; one provider per kind, last registration wins (`providers.insert`). Prelude `prelude.js:306-315`.
- Today/work providers: `prelude.js:289-302`, `Services.today` (`services/mod.rs:274`).
- Unload cleanup: `Services::forget` `services/mod.rs:365-374` drops providers, today, reply_context; called from `manager.rs:318` (failed load) and `manager.rs:342` (unload).
- Prior art (not on main): `origin/feat/workspace-next` `1f374796` — `services/tasks.rs` (`OPS` = status, list, changedSince, create, update, complete, remove; `tasks.provide` refused unless `Granted::provides("tasks")`; ops recorded in `Services.task_plugins`; `ops_of`), `manifest.rs` `FEATURES` incl. `tasks_provider`, `ROLES = ["tasks","reply-context"]`, `capabilities.rs:183-233` a sheet line per role (`provides_<role>` key, agreed like `uses`), `prelude.js:314-329` `ctx.tasks.provide` → providers `tasks:<op>`.
- On main: no `tasks_provider`, `ctx.tasks`, `tasks.` arm, `task_plugins` or role list (searched `src-tauri/src`, `ui/`).

**Purpose B — Connect refuses a plugin needing something it lacks, and says what.**
- `manifest.rs:666-697` `check_compat`: engine range, `echo` range, `requires` ⊄ `FEATURES` → `ManifestError::Lacking` ("it needs X, which Connect doesn't have", `:60-61`); `provides reply-context` needs `requires reply_context` + `uses.replyContext` (`:690-696`). Only caller outside tests: `install.rs:95` in `admit` (install/update), followed by `features::check` (`install.rs:96`).
- `features.rs:93-117` `active` re-runs `features::check` per enabled plugin (for `connect.features`, e.g. `recording`) — the only per-enabled-plugin re-check; it does not call `check_compat` and does not block load.
- Load path: `manager.rs:308-326` `load` → `Granted::of` (`services/mod.rs:158-194`: `parse_manifest` + id match, no compat check) → `host.load`; failure → `problem()` (`manager.rs:351-355`, logs "didn't load", stores reason).
- Display: `commands.rs:198, 205-216` `with_load_errors` sets `loadError` (strips a leading `<ErrorCode>: `) → `ui/workspace/settings-plugins.js:110` "Didn't load" badge, `:128` row text, `:326` "Its host half didn't load, so it isn't running: …". `commands.rs:889` `problem` is set only when files can't be read.
- Script-error blame: `prelude.js:68-105` `ECHO_ONLY` turns a TypeError on an Echo-only member into a named `unsupported` error; `tasks` is not listed, so a missing `ctx.tasks` surfaces as the raw TypeError.

**Purpose C — Connect's own tasks.** `src-tauri/src/workspace/tasks.rs` (records + `tasks.json`). No plugin path reaches it today.

**Other touched code**: `capabilities.rs:56,160,362-365` — `"tasks"` there is `uses.echo.write: tasks` (Echo thread tasks, "not provided in Connect"), unrelated to a provider role. `host/mod.rs:730-737` test `HostServices` stub answers `widgets.provide`, `deliver.provide`, `replyContext.provide`.

### Decisions Already in the Code
- Compatibility is judged at install only; load trusts the registry (`install.rs:95` vs `manager.rs:308-313`). Reason: none found.
- `requires` names are engine features (`manifest.rs:33-39`: work, deliver, deliver_provider, echo, reply_context); `connect.features` is a separate list (`features.rs:24-28`: recording) with its own `check`. Two "feature" vocabularies.
- `provides` is parsed and format-validated (`manifest.rs:312-320`, ≤8 names a-z/-), no role whitelist; doc says "validated, never a gate" (`:173`). Read only by `check_compat` (`:690`). `Granted` (`services/mod.rs:57-77`) carries neither `provides` nor `requires`.
- Convention for gating a provider call: the agreed `uses` key on `Granted` (`reply_context.rs:29`, `deliver.rs:38-40`), refused with `permission(...)`. Workspace-next instead gated on `provides` agreed via a sheet line.
- Convention for registering: host records declarations in a `Mutex<BTreeMap>` on `Services`, prelude keeps functions in `providers`, `forget` removes on unload.
- Multiple providers: reply-context allows many; deliver is last-wins per kind. No "one active" mechanism exists.
- Load-error text flows as a plain string from `problem()` to `loadError`; no structured "missing capability" field.

### Task Statements Checked Against the Code
- "There is no task-provider capability and no tasks role on main" — holds (searches above).
- "Connect loads a turned-on plugin without checking again" — holds (`manager.rs:308-326`, `Granted::of`).
- "Missing capability surfaces as a raw script error" — holds for `ctx.tasks` (`prelude.js:68-80` lacks `tasks`); the exact Todoist 1.1.0 text is unverified (installed package not read; a recorded log line would settle it).
- "Prior art exists only on feat/workspace-next" — holds (`origin/feat/workspace-next`; `git grep` on main empty).
- "main's reply-context role is the nearest pattern" — holds; note it gates on `uses.replyContext`, not on `provides` (`reply_context.rs:29`).
- D4 "one active at a time" — no existing mechanism enforces single-active for any role; reply-context keeps many (`services/mod.rs:276`).
- AC3 "plugin that does not declare the tasks role" — `provides` is not on `Granted`, so no current call-time check can read it.
- NG2 "only the task-provider capability is brought over" — workspace-next's role-on-sheet (`provides_<role>` sheet key) is a separate mechanism from the capability; unverified which is in scope.

### Consumers of Changed Contracts
- `manifest::FEATURES` (private const) — read only by `check_compat` (`manifest.rs:684`); tests `manifest.rs:906-1015`.
- `check_compat` — `install.rs:95` (admit), tests `manifest.rs:911,933,983`, `install.rs:1119`, `commands.rs:1089` (message text asserted).
- `Granted` struct literal — `services/mod.rs:181` (`of`), `services/mod.rs:658` (test `Env::plugin_with`); readers across all `services/*.rs`.
- `Services` struct/`new`/`forget` — `services/mod.rs:261-374`; `forget` callers `manager.rs:318,342`.
- `HostServices::sync` dispatch — `services/mod.rs:424-462`; fake stub `host/mod.rs:730`.
- `manager.problems()` text — `commands.rs:198`; asserted in `manager.rs:1158,1486`, `features.rs:424`, `tests/codemie_plugins.rs:61`, `tests/echo_plugins.rs:624-628` (telegram exact text; runs only when `CONNECT_ECHO_PLUGINS_DIR` exists).
- `loadError` — `settings-plugins.js:110,128,326`; `ui/test/settings-plugins.test.mjs`, `market-smoke`, `plugin-board`, `plugin-bridge` tests.
- `prelude.js` `ctx` object — every plugin worker.

### Architecture and Layers Affected
- Plugin manifest/compat: `manifest.rs`, `install.rs`, `features.rs`.
- Plugin services: `services/mod.rs` (Granted, Services, dispatch), a sibling of `services/reply_context.rs`.
- Plugin host: `host/prelude.js`, `host/mod.rs` test stub.
- Plugin manager: `manager.rs` load/problem.
- Commands/UI: `commands.rs` `with_load_errors`, `ui/workspace/settings-plugins.js`.

### Integration Points
- `services` → `host` (`ask_by` provider calls) → worker `providers` map.
- `manager` → `Core` caller trait (`manager.rs:108-130`) for reply-context; no tasks path to `workspace/tasks.rs`.
- Consumer outside repo: Todoist plugin (codemie-connect-plugins; not present in `plugins/` of the local checkout: only `knowledge`, `meeting-recorder`).

### Patterns and Conventions
- New ctx service: route in `HostServices for Services`, check grants (`.ai-run/guides/architecture/architecture.md:399`).
- Service module: `pub fn call(s,&Granted,name,args)` + `_ => unsupported(name)` (`reply_context.rs:26-60`).
- Errors: `permission(...)`, `bad(...)`; user sentences via `install::sentence`.

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md:124,160-176,296-399` — plugin module map, services, extension points.
- `prototypes/milestone-2/PLUGIN-ENGINE.md:49,205,270` — `requires`: "a host lacking one does not offer the plugin and names what is missing"; hosts "read engine and requires, and refuse a plugin that needs more than it has".
- `.ai-run/guides/testing/testing-patterns.md`, `.ai-run/guides/quality-gates.md` (`make check`, `make test`).

### Architectural Decisions
- Contract fixtures must be regenerated when a `plugins_request` response shape changes (AGENTS.md Critical Rules).
- Prior reply-context design: `docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/`.

### Derived Conventions
- Provider-role triple: manifest gate (`check_compat`) + service gate (`uses`) + prelude `provide` storing worker functions; cleanup in `forget`.

---

## 4. Testing Landscape

### Existing Coverage
- `services/reply_context.rs` tests (via `testing::Env`), `manifest.rs:906-1015` (requires/provides), `install.rs`/`commands.rs` refusal text, `manager.rs:1145-1165,1470-1495` load problems, `features.rs:365-432` reply-context plugin install+load, `host/mod.rs:1440-1490` provider asks, `ui/test/settings-plugins.test.mjs` loadError rendering.

### Testing Framework and Patterns
- `cargo test` (tokio tests), `node:test` for `ui/test/*.mjs`. `manager.rs:1057-1120` `Setup::install` writes manifest + registry directly (bypasses `admit`) — a way to put a lacking-`requires` plugin on disk. `services::testing::Env::plugin/plugin_with` (`services/mod.rs:639-669`) build `Granted` literals. `FakeRunner` for Claude.

### Coverage Gaps
- No test of load with a `requires` Connect lacks (no such path exists).
- No tasks service, prelude `ctx.tasks`, or `forget` coverage for tasks.

---

## 5. Configuration and Environment

### Environment Variables
- `CONNECT_ECHO_PLUGINS_DIR` (`tests/echo_plugins.rs:4,50`) gates published-plugin integration tests.

### Configuration Files
- Plugin registry (`plugins/` under the data root, `registry.rs`); manifests `plugin.json` / `echo-plugin.json`.

### Feature Flags and Deployment Concerns
- `connect.features` (`features.rs`) is the runtime feature gate for Connect parts; `requires` FEATURES is a compile-time list. No env flags involved.

---

## 6. Risk Indicators

- Two "feature" vocabularies (`manifest::FEATURES` for `requires`, `features::FEATURES` for `connect.features`); the task's "tasks_provider feature" fits the former (see Decisions).
- `Granted` lacks `provides`; AC3's role check has no data at call time today (`services/mod.rs:57-77`).
- Role-gate mechanism differs: main gates on `uses` keys, workspace-next on agreed `provides` sheet lines (see Decisions; NG2 statement).
- D4 "one active at a time" has no precedent mechanism (reply-context many, deliver last-wins).
- Adding a load-time check changes `problems()` text that tests assert (`manager.rs:1486`, `tests/echo_plugins.rs:624-628`) and the `loadError` path; a plugin already installed with a now-lacking feature would stop loading.
- `features::active` (`features.rs:93-117`) re-checks only `connect.features`; a plugin refused at load could still count its features as active — existing mechanism kept in place, see Existing Implementations B.
- Speculative: contract fixtures under `ui/test/fixtures/contract/` change only if the listing shape changes.
- Todoist plugin manifest not in the local plugins checkout; its exact `requires`/`provides`/`uses` unverified.

---

## 7. Summary for Complexity Assessment

The task touches the plugin manifest/compat layer (`manifest.rs`, possibly `install.rs`/`features.rs`), plugin services (`services/mod.rs` Granted/Services/dispatch/forget plus a new sibling of `reply_context.rs`), the QuickJS prelude (`prelude.js`), the manager load path (`manager.rs:308-359`), and the load-error display (`commands.rs:205-216`, `settings-plugins.js`). The surface is concentrated in `src-tauri/src/plugins/`.

Novelty is low-to-moderate: main has a complete provider-role pattern (reply-context, deliver) and workspace-next holds a near-complete tasks implementation, but main's role gate uses `uses` keys while workspace-next used `provides` on `Granted` and the sheet, which main does not carry. "One active at a time" and a load-time compat re-check have no existing mechanism. The load check reuses `check_compat` and the existing `problem()` → `loadError` → "Didn't load" path.

Test posture is good around the analogues (reply-context service, manifest compat, manager load problems, Settings UI), with `Setup::install` able to place an incompatible plugin without `admit`. Risks: asserted load-problem strings, `Granted` literal sites, and the `features::active` vs load divergence.

---

## 8. External References

- `story.md` (run_dir) — resolved; ACs, NG1/NG2, D1/D4/D5 summarized in Section 1.
- `origin/feat/workspace-next` (`1f374796`) — resolved via `git show`: `services/tasks.rs` (`OPS` list; `tasks.provide` refused with "<id> doesn't provide tasks (provides in its manifest)" unless `Granted::provides("tasks")`; records ops in `task_plugins`; `ops_of`; dropped by `forget`), `manifest.rs:25,31` (`tasks_provider` in FEATURES; `ROLES = ["tasks","reply-context"]`), `capabilities.rs:183-233` (role sheet line, key `provides_<role>`), `prelude.js:314-329` (`ctx.tasks.provide(ops)` → `direct('tasks.provide')(names)` → providers `tasks:<op>`).
- Todoist plugin in `codemie-connect-plugins` — unresolved locally: `plugins/` holds only `knowledge`, `meeting-recorder`.
