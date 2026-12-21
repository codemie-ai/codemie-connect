# Task-provider role and load-time admission check: Implementation Plan

> **For agentic workers:** use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Add a Connect-wide task-provider role (`tasks_provider` feature, `provides: ["tasks"]`, `ctx.tasks.provide`, `tasks.*` service, one active provider via a reader). Also re-run install admission at every load, so a plugin that needs something Connect lacks is refused with the install sentence.
**Architecture:** One `ROLES` table drives `check_compat`. One `install::admission` function is shared by `admit`, `Granted::of` (the load path) and `features::active`. `Granted` carries `provides`. A new `services/tasks.rs` follows `reply_context.rs`: a per-plugin `BTreeMap` on `Services`, cleared in `forget`.
**Tech stack:** Rust (tokio tests, `services::testing::Env`, `manager` `Setup::install`) and the QuickJS prelude.
**Spec:** `spec.md` (this directory). **Analysis:** `technical-analysis.md`.

Commit per task using the repository's existing convention. Run raw `cargo test` from `src-tauri/`.

## Global constraints
- The seven op names live only on the host: `status, list, changedSince, create, update, complete, remove`.
- Load refusals reuse `install::sentence(..)` text and go through `problem()` → `loadError`. There is no new field and no new wording.
- There is no consent gate (no sheet line, no `uses.tasks`), no user choice of provider, and no path into `workspace/tasks.rs`.

## Review focus
- A provider calls `tasks.provide` again after a restart. Its ops are replaced and it is still the provider (T3 and T4 tests).
- A second provider registers. It loads with no error and is recorded but not active (T3 test).
- A plugin that was already installed and now fails admission. It lands in `problems()` and leaves no `Granted` in `Services` (T2 test).
- `tasks.provide` is called with an empty list or an unknown name. The call is refused as `bad`, and nothing is recorded (T3 test).
- A plugin that fails admission has `connect.features` on. They are not counted as active (T2 test).

---

## Task 1: `tasks_provider` feature and a role table in `check_compat`

**Files:**
- Modify: `src-tauri/src/plugins/manifest.rs:33-39` (FEATURES gets `"tasks_provider"`, so the array length becomes 6)
- Modify: `src-tauri/src/plugins/manifest.rs:173` (doc comment)
- Modify: `src-tauri/src/plugins/manifest.rs:690-696` (role rule)
- Test: `src-tauri/src/plugins/manifest.rs` (tests module, ~906-1015)

**Produces:** `const ROLES: [(&str /*role*/, &str /*feature*/, Option<&str> /*uses key*/); 2]` = `("reply-context","reply_context",Some("replyContext"))`, `("tasks","tasks_provider",None)`.

Test-first: yes. A manifest with `provides:["tasks"]` and no `requires:["tasks_provider"]` must fail `check_compat` with `Invalid("providing \"tasks\" needs requires \"tasks_provider\"")`. It fails today because the call returns `Ok`.

- [ ] Write the tests:
  - `provides_tasks_needs_requires_tasks_provider` covers AC6.
  - `requires_tasks_provider_is_a_feature_connect_has`: `requires:["tasks_provider"]` together with `provides:["tasks"]` gives `Ok`.
  - The existing reply-context refusal test must keep its exact message.
- [ ] Run `cargo test plugins::manifest` and confirm the new tests fail.
- [ ] Replace the inline reply-context branch with a loop over `ROLES`. Build the message as `providing "{role}" needs requires "{feature}"`, adding ` and uses "{key}"` when the role has a uses key. This keeps the reply-context text byte-identical. Change the doc comment at `:173` to say that the role is checked against `ROLES` and gates `tasks.provide`.
- [ ] Run `cargo test plugins::manifest` and confirm it passes.

## Task 2: One admission check for install, load and `features::active`

**Files:**
- Modify: `src-tauri/src/plugins/install.rs:86-97` (new fn; `admit` calls it)
- Modify: `src-tauri/src/plugins/services/mod.rs:161-166` (`Granted::of` calls it after the id check)
- Modify: `src-tauri/src/plugins/features.rs:106`
- Test: `src-tauri/src/plugins/install.rs`, `src-tauri/src/plugins/manager.rs` (tests, near 1145), `src-tauri/src/plugins/features.rs` (tests, ~365-432)
- Modify (only if the asserted text changes): `src-tauri/src/plugins/manager.rs:1486`, `src-tauri/tests/echo_plugins.rs:624-630`

**Interfaces:**
- Consumes `check_compat` (T1) and `features::check(m, connect_version) -> Result<(), String>`.
- Produces `pub fn admission(m: &Manifest, connect_version: &str) -> Result<(), String>`. It runs `check_compat`, then `features::check`, and maps each error through `sentence(..)`.

Test-first: yes. A turned-on plugin installed through `Setup::install` with `requires:["sessions"]` must not load. Today it loads, or fails with a script error.

- [ ] Write the tests:
  - `manager`: `a_plugin_needing_a_feature_connect_lacks_is_not_run`. It asserts that `loaded()` excludes the plugin, that `problems()["needy"] == "It needs sessions, which Connect doesn't have."`, and that `services.granted("needy")` is an error (nothing was registered). Covers AC2.
  - `install`: `todoist_manifest_passes_admission`. The manifest has `requires:["tasks_provider"]`, `provides:["tasks"]`, `uses:{network:{hosts:["api.todoist.com"]}}` and `engine:">=1.0"`, and `admission(&m, env!("CARGO_PKG_VERSION"))` must be `Ok`. Covers AC9.
  - `features`: `a_plugin_refused_by_admission_counts_no_features`. The plugin turns on `recording` (sheet agreed) and also has `requires:["sessions"]`, and `active()` must not contain `recording`. Covers AC8.
- [ ] Run the three tests and confirm they fail.
- [ ] Add `admission`. Replace the pair at `install.rs:95-97` with `admission(m, env!("CARGO_PKG_VERSION")).map_err(|s| WorkspaceError::new("incompatible", s))?`. In `Granted::of`, return `Err(why)` from `admission` before building `Granted`. The refusal then goes through the existing `manager.rs:309-311` `problem()` path, before `services.register`. In `features::active`, replace `check(..)` with `install::admission(&m, connect_version)`.
- [ ] Check every `loadError` reader for prefix parsing: `settings-plugins.js:110,128,326`, `ui/plugins/host.js:121`, `ui/workspace/view-plugin-board.js:15`, `meetings-controller.js:168`, `meetings-settings-controller.js:56`. Change them only if one breaks on a sentence that has no `code: ` prefix.
- [ ] Run `cargo test plugins::` and confirm it passes. If the `echo107` (`manager.rs:1486`) or telegram (`tests/echo_plugins.rs:626`, needs `CONNECT_ECHO_PLUGINS_DIR`) assertion now gets an admission sentence, update the expected text to that sentence.

## Task 3: `Granted.provides`, the `tasks.provide` service and the `task_provider()` reader

**Files:**
- Create: `src-tauri/src/plugins/services/tasks.rs`
- Modify: `src-tauri/src/plugins/services/mod.rs`
  - `:57-76` and `:181-193`: add `pub provides: Vec<String>`, filled from `m.provides`
  - `:276`, `:302`: add a `tasks` map
  - `:365-374`: `forget`
  - `~:452`: dispatch arm `n if n.starts_with("tasks.")`
  - `:658-670`: Env literal, plus an `Env::provider(id, provides: &[&str]) -> Arc<Granted>` helper
- Test: `src-tauri/src/plugins/services/tasks.rs` (`#[cfg(test)]`, via `testing::Env`)

**Produces:**
- `pub const OPS: [&str; 7]` in `services/tasks.rs`.
- `tasks: Mutex<BTreeMap<String, Vec<String>>>` on `Services`.
- `pub fn call(s: &Services, p: &Granted, name: &str, args: &Value) -> Result<Value, HostError>`.
- `impl Services { pub fn task_provider(&self) -> Option<(String, Vec<String>)> }` returns the lowest plugin id with its ops.

Test-first: yes. `env.call("todo","tasks.provide",json!([["list","status"]]))` must answer `Ok` and leave `task_provider() == Some(("todo", ["status","list"]))`. Today it fails with `unsupported`.

- [ ] Write the tests:
  - `provide_records_ops_in_host_order`: ops are stored filtered in `OPS` order.
  - `refused_without_provides_tasks`: `ErrorCode::Permission`, nothing recorded, `task_provider()` is `None`. Covers AC3.
  - `empty_or_unknown_op_is_bad`: `[]` and `["list","frobnicate"]` both give `bad`, and nothing is recorded.
  - `a_second_provider_is_recorded_not_active`: `"b-todo"` and `"a-todo"` both register, and `"a-todo"` is active. Covers AC4.
  - `a_repeat_call_replaces_its_own_ops`: `["list"]` followed by `["create"]` gives `Some(("todo", ["create"]))`, with no duplicates. Covers AC7.
  - `forget_passes_the_role_to_the_next`: forget the active plugin, then the reader returns the other one; forget that one too, and it returns `None`. Covers AC5.
- [ ] Run `cargo test plugins::services::tasks` and confirm it fails.
- [ ] Implement `tasks.provide`:
  1. Refuse with `permission("{id} doesn't provide tasks (provides in its manifest)")` unless `p.provides` contains `"tasks"`.
  2. Read `at(args,0)` as a string array. Refuse with `bad` when it is empty or holds a name outside `OPS`.
  3. Validate, then make a single `lock(&s.tasks).insert(p.id, ops)`, the same way as `reply_context.rs:43`.
  4. Answer with the ops.

  Every other `tasks.*` name gives `unsupported(name)`. `forget` adds `lock(&self.tasks).remove(id)`. `task_provider` reads `.iter().next()` under the lock.
- [ ] Run `cargo test plugins::` and confirm it passes.

## Task 4: `ctx.tasks.provide` in the prelude

**Files:**
- Modify: `src-tauri/src/plugins/host/prelude.js:316` (a new `tasks:` block after `deliver`, in the shape of `replyContext` at `:317-342`)
- Modify: `src-tauri/src/plugins/host/mod.rs:730` (FakeServices answers `"tasks.provide"` with `args[0]`)
- Test: `src-tauri/src/plugins/host/mod.rs` (beside `a_faulted_plugin_starts_again_on_its_own_and_its_timers_resume`, `:1305`), `src-tauri/src/plugins/manager.rs` (tests)

**Consumes:** `tasks.provide(ops: string[])` from T3.

Test-first: yes. A plugin whose `apply` calls `ctx.tasks.provide({list(){return [1]}})` must answer `host.ask("p","tasks:list",..)` with `[1]`. Today `apply` throws a TypeError because `ctx.tasks` is undefined.

- [ ] Write the tests:
  - host: `a_task_provider_answers_and_is_still_registered_after_a_restart`. The plugin calls `ctx.tasks.provide` in `apply` and has a `spin` command. Fault it with `spin` and wait for the restart. Then assert that `heard("tasks.provide").len() == 2` and that `tasks:list` still answers.
  - manager: `a_task_provider_plugin_loads_and_is_the_provider`. Install it with `requires:["tasks_provider"]` and `provides:["tasks"]`, then call `reload()`. Assert that it is in `loaded()`, that `problems()` is empty, and that `services.task_provider()` is `Some(("todo", ["status","list"]))`. Covers AC1.
- [ ] Run `cargo test plugins::host plugins::manager` and confirm it fails.
- [ ] Add the prelude code:
  1. `tasks.provide(ops)` checks each value with `fn('ctx.tasks.provide', f)`.
  2. It calls `direct('tasks.provide')(Object.keys(ops))`. The host call comes first, so a refusal throws before any change.
  3. It deletes the existing `tasks:` provider keys.
  4. It sets `providers.set(\`tasks:${op}\`, (...a) => apply(ops[op], ops, a))` for each op the host returned.

  The prelude keeps no op list of its own.
- [ ] Run `cargo test plugins::` and confirm it passes.

---

**Negative-constraint pass:**
- No other provider ships (NG1). No task adds one. The capability stays general.
- The workspace-next sheet line or `uses.tasks` is not brought over (NG2). T3 gates on `provides` only, and no task touches `capabilities.rs`.
- No display or sync (NG3). No task touches the Today, Tasks or Settings › Tasks views.
- The Todoist plugin and marketplace are not changed (NG4). Only the AC9 manifest test in T2 reads its fields.
- Nothing reaches `workspace/tasks.rs`. T3 records into `Services` only, and its AC3 test checks that nothing is recorded.
- There is no user choice of provider. T3's reader picks the lowest id.
- "No plugin's registration or load fails because another holds the role". T3 never refuses for an existing holder, which the AC4 test covers.
- "Not a new structured field" and "not new wording". T2 reuses `sentence` and the `loadError` string.
- "Prelude doesn't keep its own op list". T4 sends `Object.keys` and the host validates.
