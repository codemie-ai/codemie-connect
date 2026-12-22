# Marketplace migration for existing installs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On start, move Connect's own built-in `codemie` marketplace off `codemie-connect-marketplace` onto `codemie-connect-plugins`, then update the plugins installed from it once. Saved tokens, settings and agreements stay as they are.

**Architecture:** `market.rs` owns the constants, the target predicate and the re-point. The re-point is a variant of `refresh_with` that shares its body. `PluginManager` gets one method for the pause, update, reload and notify sequence that Settings uses, and one startup method that runs the re-point and then the updates. That startup method is called from one line after the first reload finishes.

**Tech Stack:** Rust (Tauri 2, tokio), `cargo test` with `FakeGit` (`src-tauri/src/plugins/testkit.rs`). Tests make no network calls.

**Spec:** `docs/superpowers/tasks/2026-12-18-todoist-tasks-marketplace-migration/spec.md`

Commit after each task, following the repository's existing convention. Run raw cargo from `src-tauri/` as `$HOME/.cargo/bin/cargo test <name>`.

## Global Constraints

- Target: market named `codemie`, `built_in: true`, git source whose place (`Source::same_place`, URL and ref, sign-in ignored) is `https://github.com/codemie-ai/codemie-connect-marketplace` with no ref. Any other entry stays untouched.
- The saved new source is `Source::codemie()`: no ref, `git_signin: false`.
- The migration fetch clones the pinned tag constant. `git clone --branch` takes a branch or tag, not a commit SHA (`git.rs:120-160`), so the pin must be a tag.
- Updates use kept consent (`agreement: None`) only. No permission line is agreed automatically.
- No UI change, no contract-fixture change, no Connect version bump, no stored "migrated" marker.
- Test fixtures leave out `connect.min` or set it ≤ `3.1.0` (the `CARGO_PKG_VERSION` admission reads). Old and new marketplaces each need their own `FakeGit` instance, because one instance serves one folder for any URL.

## Review Focus

- A user-added `codemie` (`built_in: false`) on the old URL: untouched (Task 1 test).
- An old entry with `git_signin: true`: migrated, saved with sign-in off (Task 1 test).
- An installed plugin whose market is `codemie` but whose source text is not the old one: not re-attributed (Task 1 test).
- The registry changes between the fetch and the lock, so the predicate fails under the lock: the tmp clone is discarded and nothing is saved (Task 1 test).
- A second start after success: `registry.json` and the plugin folders are byte-identical and git is not called (Task 3 test).

---

### Task 1: Re-point the built-in `codemie` market (shared `refresh_with` body)

**Files:**
- Modify: `src-tauri/src/plugins/market.rs:9-16` (module doc: name the one startup exception and `migrate_codemie`)
- Modify: `src-tauri/src/plugins/market.rs:516-589` (extract the shared body; add the migration)
- Modify: `src-tauri/src/plugins/registry.rs:31-32` (comment: the startup exception)
- Test: `src-tauri/src/plugins/market.rs` (`mod tests`)

**Interfaces:**
- Produces, in `market.rs`:
  - `pub const OLD_CODEMIE_URL: &str = "https://github.com/codemie-ai/codemie-connect-marketplace";`
  - `pub const CODEMIE_MIGRATION_TAG: &str` (the tag in `codemie-connect-plugins` that publishes Todoist 1.2.0)
  - `fn is_old_codemie(m: &Market) -> bool`
  - `pub fn migrate_codemie(paths: &PluginPaths, git: &dyn Git) -> Result<Option<Vec<String>>>`. It returns `None` when there is no target (nothing changed) and `Some(ids)` with the re-attributed plugin ids after a saved re-point. `ids` can be empty.

- [ ] **Step 1: Write the failing tests** in `market.rs` `mod tests`. Each test seeds the registry with `Registry::update` so that `codemie` is `built_in: true` on `OLD_CODEMIE_URL`. Plugins are installed from it through a `FakeGit` (old) serving a 1.1.0 catalog, and a second `FakeGit` (new) serves the 1.2.0 catalog.
  - `migrate_codemie_repoints_fetches_pinned_tag_and_reattributes`: returns `Some(["todoist"])`. The market source is `Source::codemie()` and `commit`/`fetched_at` are `Some`. `new.calls()` holds exactly one entry, with ref `Some(CODEMIE_MIGRATION_TAG)`. `installed["todoist"].source == Source::codemie().text()`. The old clone dir no longer exists and the new clone dir exists (AC1 re-point, AC9).
  - `migrate_codemie_without_plugins_repoints_without_fetch`: with no plugin from the old entry, the result is `Some([])`, `git.calls()` is empty, and `commit`, `fetched_at` and `declared` are `None`. A second call returns `None` (AC7).
  - `migrate_codemie_leaves_user_added_or_other_place_alone`: three cases each return `None` with `registry.json` bytes unchanged. The cases are `built_in: false` on the old URL, `built_in: true` with ref `Some("main")`, and `built_in: true` on another URL (AC3).
  - `migrate_codemie_ignores_signin_and_saves_it_off`: old source with `git_signin: true` is migrated, the saved source has `git_signin: false`, and the fetch used `GitAuth::None` (checked with `auth_calls()`) (AC8).
  - `migrate_codemie_fetch_failure_changes_nothing`: `new.fail_with("offline")` gives `Err`, `registry.json` bytes are unchanged and the old clone is still there (AC5).
  - `migrate_codemie_skips_plugin_from_other_source_text`: a plugin whose market is `codemie` and whose source text differs keeps its source.
- [ ] **Step 2: Run** `cargo test migrate_codemie`. Expected: compile FAIL (`migrate_codemie` not found).
- [ ] **Step 3: Implement.** Move `refresh_with`'s body from `Locked::take` onward into a private `fn record_fetch(paths, locked_market: &mut Market, fetched: Option<&Fetched>, declared: Option<String>) -> Result<Option<PathBuf>>`. It places the clone, sets `commit`, applies the `declared`/legacy-namespace rule (`:565-580`) and sets `fetched_at`. `refresh_with` keeps its behaviour by calling it. `migrate_codemie`:
  1. Load. Find `codemie` where `is_old_codemie` holds, or return `Ok(None)`. Carry-over = any installed plugin with `market == "codemie"` and `source == old.source.text()`.
  2. If there is carry-over, fetch `Source::Git { url: <codemie URL>, reference: Some(CODEMIE_MIGRATION_TAG), git_signin: false }` before taking the lock (`?` on failure).
  3. Take `Locked::take`. Re-check `is_old_codemie` on the locked entry, and if it fails discard the tmp dir and return `Ok(None)`. Record `old_dir = market.dir(paths)`. Set the source to `Source::codemie()`. With a fetch, call `record_fetch`. Without one, set `commit`/`fetched_at`/`declared` to `None`. Re-attribute the matching installed records. Call `save()`, and if it fails discard the placed clone and return the error. Drop the lock, then `discard(&old_dir)` when that path exists.
  Update the doc comments at `market.rs:9-16` and `registry.rs:31-32`: the startup re-point is the one exception to "fetched only when the user asks".
- [ ] **Step 4: Run** `cargo test migrate_codemie` and `cargo test market::`. Expected: PASS, including the existing refresh tests unchanged.

Test-first: yes — `market.rs::tests::migrate_codemie_repoints_fetches_pinned_tag_and_reattributes` fails to compile (no `migrate_codemie`).

### Task 2: One `PluginManager` method for the Settings retire-and-replace sequence

**Files:**
- Modify: `src-tauri/src/plugins/commands.rs:149-195` (`workspace_request` calls the new method for changing ops)
- Modify: `src-tauri/src/plugins/manager.rs` (new method beside `pause_plugin_scripts`, `:359-370`)
- Test: `src-tauri/src/plugins/manager.rs` (`mod tests`)

**Interfaces:**
- Produces: `pub async fn run_replacing<T: Send + 'static>(self: &Arc<Self>, work: impl FnOnce(&mut dyn FnMut(&str)) -> Result<T> + Send + 'static) -> Result<T>`. It runs `work` on a blocking thread and passes `work` a `before_retire` that pauses the target's scripts. When `work` succeeds and a pause was taken, it runs `self.reload().await` before resuming. On success it calls `on_registry_change()`. `ScriptPauseGuard` moves here from `commands.rs`.
- `workspace_request` keeps its `changes` and `listing` logic. For a changing op it calls `manager.run_replacing(|br| dispatch_with(..., br))`. Without a manager it keeps the current path, so the behaviour stays the same.

- [ ] **Step 1: Write the failing test** `run_replacing_updates_loaded_plugin_and_reloads_before_resume` in `manager.rs` tests. Using `Setup`, install `p` 1.0.0 (enabled) from a local market and reload. Bump the source to 1.1.0. Call `manager.run_replacing(move |br| install::update_with(&paths, "p", None, || br("p")))`. Assert `Outcome::Installed("p")`, that the loaded generation reports 1.1.0 after the await, and that the 1.0.0 folder is gone.
- [ ] **Step 2: Run** `cargo test run_replacing`. Expected: compile FAIL.
- [ ] **Step 3: Implement** `run_replacing` by moving the sequence from `commands.rs:151-195`. Use the existing `blocking(...)` helper (`storage/commands.rs:204`). Then have `workspace_request` call it.
- [ ] **Step 4: Run** `cargo test run_replacing` and `cargo test plugins::commands`. Expected: PASS.

Test-first: yes — `manager.rs::tests::run_replacing_updates_loaded_plugin_and_reloads_before_resume` fails to compile (no `run_replacing`).

### Task 3: Run the migration once after the first reload, then update once

**Files:**
- Modify: `src-tauri/src/plugins/manager.rs:255-273` (one call after `first.await`; new method)
- Test: `src-tauri/src/plugins/manager.rs` (`mod tests`)

**Interfaces:**
- Consumes: `market::migrate_codemie` (Task 1), `PluginManager::run_replacing` (Task 2).
- Produces: `pub async fn migrate_codemie_market(self: &Arc<Self>, git: Arc<dyn Git + Send + Sync>)`. In `start`, it runs as `running.migrate_codemie_market(Arc::new(CliGit::default())).await;` right after `first.await`, before the tick loop.

- [ ] **Step 1: Write the failing tests** in `manager.rs` tests, set up as in Task 1, with the old and new `FakeGit` instances and plugins installed and loaded through `Setup`:
  - `migrate_codemie_market_updates_todoist_keeping_token_settings_and_grants` (AC1): `todoist` 1.1.0 is enabled, with a file under the private `credentials/plugins/todoist/`, `data/todoist/settings.json`, `installed_at` set to a fixed string and one withdrawn grant. After the call: version `1.2.0`, `market == "codemie"`, source is the new text, still enabled, and the same `installed_at` and `withdrawn`. The token and settings files are byte-identical.
  - `migrate_codemie_market_updates_every_plugin_from_old_entry` (AC2): plugin `other` 1.0.0, with 1.1.0 offered, is updated too. Plugin `gone`, which the new catalog does not list, is re-attributed and stays at its version.
  - `migrate_codemie_market_leaves_refused_updates_for_the_badge` (AC6): the new 1.2.0 adds a `uses` line, so the update returns `NeedsConsent`. A second plugin has `connect.min: "9.0.0"`, so admission refuses it. Both stay at their version, enabled, settings kept, and attributed to the new source. A second call makes no `FakeGit` calls and does not change the version.
  - `migrate_codemie_market_second_start_is_a_no_op` (AC4): after one successful call, snapshot the bytes of `registry.json`, the installed plugin folders, settings and credentials. A second call leaves them byte-identical and makes no git call.
- [ ] **Step 2: Run** `cargo test migrate_codemie_market`. Expected: compile FAIL.
- [ ] **Step 3: Implement.**
  - Run `market::migrate_codemie` in `blocking(...)`. Log `Err` as a warning and return. On `None`, return.
  - For each id in `Some(ids)` that the new catalog offers at a newer version, decided by the check the installed view uses (`commands.rs:866`), call `run_replacing` with `install::update_with(paths, id, None, before_retire)`. On `NeedsConsent`, `Err` or a busy result, log at info and continue. Make no retry and store nothing.
  - If no update ran `run_replacing` successfully, call `on_registry_change()` once.
  - Add the one-line call in `start`.
- [ ] **Step 4: Run** `cargo test migrate_codemie_market` and `cargo test plugins::`. Expected: PASS.

Test-first: yes — `manager.rs::tests::migrate_codemie_market_updates_todoist_keeping_token_settings_and_grants` fails to compile (no `migrate_codemie_market`).

---

## Negative-constraint pass

- Only Connect's own entry (NG2, Behavior 1, AC3): Task 1 `is_old_codemie` plus the `leaves_user_added_or_other_place_alone` and `skips_plugin_from_other_source_text` tests.
- No auto-agreed consent: Task 3 passes `agreement: None` only, and the AC6 test checks that.
- No fetch when nothing carries over, and no network call: Task 1 `without_plugins_repoints_without_fetch`.
- No default-branch fetch: Task 1 asserts the pinned ref, and the saved source has no ref.
- Sign-in flag not carried over: Task 1 `ignores_signin_and_saves_it_off`.
- No separate fetch-and-swap: Task 1 shares `record_fetch` with `refresh_with`.
- Not `install::update` with one reload at the end: Task 3 goes through `run_replacing` (Task 2).
- Not during start or beside the first reload: Task 3 runs the call after `first.await`.
- No stored marker and no retry of updates: Task 3 decides from registry state, and the AC6 second-call test covers the no-retry rule.
- No UI, contract-fixture or version change: no task touches `ui/`, the fixtures, `Cargo.toml` or `tauri.conf.json`.
- No general auto-update: Task 3 updates only the ids `migrate_codemie` returns, once.
