# CodeMie CLI and update checks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Settings → CodeMie and the first-launch sheet show what is known in under half a second, and slow CLI reads stop running on every window focus. Connect calls the CLI's proxy commands the way CLI 0.17 expects. A Rust schedule checks for new versions of Connect and the CodeMie CLI. Updates appear in Inbox → Decisions and in one update center in Settings.

**Architecture:** Three layers.
1. **The runner** puts a time limit on every CLI process and keeps the CLI from updating itself.
2. **The page** (`ui/workspace/codemie/service.js`) reads in tiers, each with its own time-to-live (TTL). A cache of the last known values fills the page first, and boot finishes after the native file reads.
3. **A new Rust `updates` module** owns the version checks. It runs on a wall-clock schedule, keeps its state in a file, sends `updates:changed` and one OS notification per version. The page builds the Inbox items and the Settings rows from that state.

**Tech Stack:** Tauri 2.12 (Rust, tokio, reqwest 0.12 with rustls, libc 0.2), plain ES-module UI, `node:test`, the Playwright-core browser E2E (`ui/test/browser/workspace-e2e.mjs`), the status smoke (`CODEMIE_STATUS_SMOKE=status`).

**Spec:** `docs/superpowers/specs/2026-12-03-cli-and-app-updates-design.md`. It covers findings F1–F17, the proxy commands in §2.7, the target design in §6, the budgets in §6.7 and the decisions agreed in §9. Read it before your task.

## Global Constraints

**CLI versions and proxy commands**
- The bundled CLI pin is **0.17.2 or later**. The server refuses lower versions with HTTP 426.
- `MIN_CLI = '0.17.2'` lives in one place: `ui/workspace/codemie/model.js`.
- `codemie proxy connect` takes `--yes`, never `--silent`. `--silent` is removed on 2026-12-31.
- `codemie proxy clients --json` ids map to Connect app ids as follows: `claude-desktop`→`claude-desktop`, `vscode`→`vscode-copilot`, `vscode-claude-code`→`vscode-claude`, `codex-desktop`→`codex-desktop`. Other ids are ignored.

**Schedule and read TTLs**
- **Version schedule:** first check **30 s after launch**, then **every 6 h**. After a failure, retry after **15 min, then 1 h, then 6 h**. `updates_check { force: true }` ignores the schedule.
- **Read TTLs:** sign-in **10 min**, gateway and connected apps **2 min**, agents (`codemie list` with `codemie update --check` beside it) **6 h**.

**CLI processes**
- **Process limits:** `run_capture` **120 s**, `run_stream` **15 min**. A timeout kills the whole process group and returns code 124.
- Every CLI process Connect starts gets `CODEMIE_UPDATE_CHECK_INTERVAL=999999999999`.

**Update state, keys and copy**
- `updates.json` lives in the default folder (`default_root` in `lib.rs`), never in a data folder the person chose. A debug run with `CODEMIE_WORKSPACE_TEST_DIR` writes it there.
- **Update keys:** `update:app`, `update:cli`, `update:cli-done`, `update:agents`, `agent-old:<command>`.
- **Defer rules:** "Later" hides an item for **24 h**. "Skip this version" hides it until a newer version. A CLI below `MIN_CLI` and an agent below its minimum cannot be skipped.
- **Copy:** use the exact strings in spec §6.3 and §6.4, plus the sentences this plan gives. Settings says "Connect checks for updates every 6 hours."

**Rules for all code**
- **New Tauri commands:**
  - Register them inside `plugins::caller::app_page_only` in `src-tauri/src/lib.rs`.
  - Make `crate::plugins::caller::require_main_frame(&call)?;` their first statement, since they read the default folder.
  - Add them to the caller test in `src-tauri/src/plugins/caller.rs`.
- **Echo** is AGPL-3.0. Take nothing from its code; the spec records only its behaviour.
- **Testing:**
  - Use throwaway data roots only.
  - Never run `cargo test live_`.
  - If pty or HTTP tests fail inside the sandbox, run `cargo test` again outside it.
  - Load `.ai-run/guides/testing/testing-patterns.md` and `.ai-run/guides/architecture/architecture.md` before you start.
- **Commits:** Conventional Commits with scope `codemie` or `updates`, one or more per task, on `perf/cli-and-app-updates`. Never push or merge without the owner.

## Review Focus

1. **Offline at launch** (the npm registry or GitHub unreachable):
   - No banner and no notification.
   - The Settings row says "Couldn't check: <reason>. Connect tries again in 15 minutes."
   - The next attempt follows the backoff.
   - Test: Task 3, `offline_check_backs_off_and_says_when`.
2. **A Mac asleep for days, or a clock jump:** one overdue check on wake, not a burst. The scheduler compares the wall-clock `next_check_at` once a minute instead of sleeping 6 h.
   - Test: Task 3, `long_sleep_runs_one_overdue_check`.
3. **A CLI that never exits** (a proxy prompt, a dead network):
   - It is killed with its children at the limit.
   - The run reads "CodeMie didn't answer within 2 minutes."
   - Test: Task 1, `capture_kills_the_process_group_at_the_limit`.
4. **The person's own CLI older than 0.17.0**, which lacks `proxy clients` and `--yes`:
   - Connected apps fall back to the file check.
   - Settings and the Inbox say the CLI is too old, with an Update button that cannot be skipped.
   - Tests: Task 1, `old_cli_falls_back_to_file_check` and `cli_below_minimum_needs_attention`.
5. **An update arriving while setup or an install runs** (`installer_busy`):
   - The managed CLI update waits for a later tick.
   - Connect's Install refuses with a sentence.
   - Tests: Task 3, `managed_update_waits_while_busy`; Task 4, `install_refuses_while_busy`.

---

## File Structure

| File | Responsibility | Task |
|---|---|---|
| `runtime.json`, `assets/codemie-cli/package.json`, `assets/codemie-cli/package-lock.json` | the CLI pin | 1 |
| `src-tauri/src/commands/runner.rs` | time limits, process group, `CODEMIE_UPDATE_CHECK_INTERVAL` | 1 |
| `ui/workspace/codemie/cli.js`, `parse.js`, `catalog.js`, `model.js`, `service.js` | `--yes`, `proxyClients`, disconnect for all apps, `MIN_CLI`, `isConfigured` | 1 |
| `ui/renderer.js` (legacy recovery tools) | `--yes` on its two connect commands | 1 |
| `ui/workspace/codemie/service.js`, `controller.js`, `model.js` | tiered reads, cache, focus | 2 |
| `ui/workspace/status-smoke.js`, `ui/workspace/app.js` (smoke hook) | boot budget | 2 |
| `src-tauri/src/updates/state.rs` (create) | `UpdatesFile`: load and save, schedule maths, the notify-once rule (pure) | 3 |
| `src-tauri/src/updates/mod.rs` (create) | `Updates` service: tick loop, app and CLI checks, managed CLI install, commands, event | 3 |
| `src-tauri/src/commands/runtime.rs` | `install_cli_version`; old CLI folders cleared when the person has their own CLI | 3 |
| `src-tauri/src/lib.rs`, `state.rs`, `plugins/caller.rs` | start the service, register the commands, drop `last_update_check` | 3 |
| `src-tauri/src/commands/app_updater.rs` | timeouts, streamed download, codesign Team ID, progress, notes | 4 |
| `scripts/generate-release-manifest.mjs` | `notes` from the release body | 4 |
| `ui/workspace/updates-model.js` (create) | `updateItems(updates, cm, now)` | 5 |
| `ui/workspace/view-inbox.js`, `shell.js`, `view-settings.js`, `app.js`, `codemie/view-overview.js` | Decisions rows, bell, update center, banner removed, notification route | 5 |

`ui/app-updater-utils.mjs` stays because `ui/renderer.js` imports it. Only `app.js` stops using it.

---

### Task 1: CLI foundation: a supported pin, time-limited calls, current proxy commands

Fixes F4 (the pin), F5, F6, F15, F16 and F17.

**Files:**
- Modify:
  - `runtime.json` (`cliVersion`), `assets/codemie-cli/package.json`, `assets/codemie-cli/package-lock.json`
  - `src-tauri/src/commands/runner.rs` (`shell_cmd_for`, `capture_command`, `run_stream`)
  - `ui/workspace/codemie/cli.js` (`proxyConnect`, new `proxyClients`)
  - `ui/workspace/codemie/parse.js` (new `parseProxyClients`)
  - `ui/workspace/codemie/catalog.js` (`APPS[].disconnectFlag`, its comment)
  - `ui/workspace/codemie/model.js` (`MIN_CLI`, `isConfigured`, `appState`, `attention`)
  - `ui/workspace/codemie/service.js` (`refreshGateway`)
  - `ui/renderer.js` (the two `proxy connect --claude-desktop` commands)
  - `src-tauri/src/commands/codemie_apps.rs` (header comment only: it is now the fallback)
- Test: `ui/test/shim.test.mjs`, the `#[cfg(test)]` module of `runner.rs`, `ui/test/codemie-foundation.test.mjs`, `ui/test/codemie-model.test.mjs`, `ui/test/codemie-service.test.mjs`

**Interfaces:**
- **Runner:**
  - `pub const CAPTURE_LIMIT: Duration` (120 s) and `pub const STREAM_LIMIT: Duration` (15 min).
  - `async fn capture_command_within(command: Command, limit: Duration) -> CaptureResult`.
  - On timeout, `code` is 124 and `stderr` ends with `CodeMie didn't answer within <n> minutes.` `run_stream` sends the same sentence as a `stderr` line and returns 124.
- **CLI commands:**
  - `cliCommands(platform).proxyConnect(flags, profile)` ends with `--profile <p> --yes` plus the closed-stdin suffix.
  - `cliCommands(platform).proxyClients` is `codemie proxy clients --json` with the closed-stdin suffix.
- **Parsing:** `parseProxyClients(stdout) -> Record<appId, boolean> | null`.
  - It maps ids as Global Constraints says.
  - It returns `null` when there is no JSON with a `clients` array, as with an old CLI's "unknown command".
- **State:**
  - `cm.clients: Record<appId, boolean> | null`, which starts as `null` in `emptyCodemie()`.
  - `refreshGateway()` runs `proxyStatus` and `proxyClients` in parallel and sets `cm.gateway` and `cm.clients`.
- **Model:**
  - `isConfigured(cm, app) -> boolean` returns `cm.clients?.[app.id] ?? !!app.configured`. `appState` and the `gateway-stopped` rule in `attention` use it.
  - `export const MIN_CLI = '0.17.2'`.
  - `cliBelowMinimum(cm) -> boolean` compares `cm.runtime.version` numerically and returns false when the version is unknown.
  - `attention` adds the item below. It cannot be dismissed.

    ```js
    { key: 'cli-old',
      title: `CodeMie CLI ${v} is too old`,
      text: 'The CodeMie server accepts 0.17.2 or later, so sign-in, coding agents and connected apps fail until it is updated.',
      action: { label: 'Update', action: 'cm-cli-update' } }
    ```

    Wire `cm-cli-update` to `service.updateCli()` in the controller if no action of that name exists.
- **Catalog:** `APPS` disconnect flags are `--claude-desktop`, `--vscode`, `--vscode-claude-code` and `--codex-desktop`. The comment says CLI 0.17 can undo all four.

- [ ] **Step 1: Write the failing tests.**
  - **Pin** (`ui/test/shim.test.mjs`): `runtime.json pins a CLI the CodeMie server accepts (0.17.2 or later)`. Parse `cliVersion` and assert it is ≥ 0.17.2, with the message `cliVersion <v> is below 0.17.2`.
  - **Runner** (`runner.rs` tests):
    - `shell_cmd_sets_update_check_interval`: `echo $CODEMIE_UPDATE_CHECK_INTERVAL` prints `999999999999`.
    - `capture_kills_the_process_group_at_the_limit`:
      - Run `sleep 300 & echo $! > <tmp>/pid; sleep 300` with a 1 s limit.
      - Assert `code == 124` and a return within 3 s.
      - Assert `kill -0 <pid>` fails afterwards.
    - `capture_within_the_limit_is_unchanged`: `echo hi` gives code 0 and `hi\n`.
  - **Commands** (`codemie-foundation.test.mjs`): `proxyConnect` ends `--profile prod --yes < /dev/null` and contains no `--silent`; `proxyClients` is exact.
  - **Parse** (`codemie-foundation.test.mjs`):
    - `parseProxyClients` maps the four ids from a sample shaped like spec §2.7, and ignores `vscode-insiders` and `omp`.
    - It returns `null` for `error: unknown command 'clients'`.
  - **Model** (`codemie-model.test.mjs`):
    - `clients_answer_overrides_the_file_check`: `cm.clients = {'claude-desktop': false}` and `app.configured = true` give `not_set`.
    - `old_cli_falls_back_to_file_check`: `cm.clients = null` uses `configured`.
    - `cli_below_minimum_needs_attention`: version `0.16.9` gives the `cli-old` item with no `dismissKey`. Versions `0.17.2` and `null` give none.
    - Every `APPS` entry has a `disconnectFlag`.
  - **Service** (`codemie-service.test.mjs`): `gateway_refresh_reads_status_and_clients_together`. Both captures start before either resolves, and `state.clients` is set afterwards.
- [ ] **Step 2: Run them.**
  - Run `node --test ui/test/shim.test.mjs ui/test/codemie-foundation.test.mjs ui/test/codemie-model.test.mjs ui/test/codemie-service.test.mjs`.
  - Run `cd src-tauri && cargo test commands::runner`, with a 10 s guard on the hanging test.
  - Expected: the new tests FAIL.
- [ ] **Step 3: Pin the CLI.**
  - Set `cliVersion` to the newest 0.17.x on npm (`npm view @codemieai/code version`; 0.17.5 on 2026-12-03).
  - Run `scripts/stage-runtime.sh --force`, which rewrites the two `assets/codemie-cli` files.
- [ ] **Step 4: Implement the runner.**
  - **Unix:**
    - Call `Command::process_group(0)`.
    - Wrap the wait in `tokio::time::timeout`.
    - On timeout, run `libc::killpg(pgid, libc::SIGKILL)` and reap the child.
  - **Windows:** use `kill_on_drop(true)` plus `taskkill /T /F /PID <pid>`.
  - In `shell_cmd_for`, add `c.env("CODEMIE_UPDATE_CHECK_INTERVAL", "999999999999")`.
- [ ] **Step 5: Implement the JS interfaces above.** In `ui/renderer.js`, append ` --yes` to both `codemie proxy connect --claude-desktop` strings.
- [ ] **Step 6: Run all checks.**
  - Run Step 2's commands, then `node --test ui/test/*.test.mjs`, `make lint`, and `make build-fast` (`Done. All assertions passed.`).
  - Expected: PASS.
- [ ] **Step 7: Run the browser E2E.**
  - Run `PLAYWRIGHT_CORE=/Users/Vadym_Vlasenko/.npm/_npx/db89d7302a373f10/node_modules/playwright-core node ui/test/browser/workspace-e2e.mjs`.
  - Mock `codemie proxy clients --json` in the bridge where `proxy status` is mocked.
  - Expected: every check passes. Update the connected-apps checks that assumed no Disconnect for the three apps.
- [ ] **Step 8: Commit.** Two commits: the pin, then the runner and proxy changes.

```bash
git add runtime.json assets/codemie-cli/package.json assets/codemie-cli/package-lock.json ui/test/shim.test.mjs
git commit -m "fix(codemie): bundle a CLI the CodeMie server accepts (0.17.2 or later)"
git add src-tauri/src/commands/runner.rs src-tauri/src/commands/codemie_apps.rs ui/workspace/codemie ui/renderer.js ui/test
git commit -m "fix(codemie): time-limit CLI calls and follow CLI 0.17's proxy commands"
```

---

### Task 2: Fast tiered CodeMie reads with a last-known cache and a boot budget

Fixes F1, F2 and F3. Holds the speed budgets from spec §6.7.

**Files:**
- Modify:
  - `ui/workspace/codemie/service.js`: `load`, `readAgents`, `boot`, the `createCodemieService` options.
  - `ui/workspace/codemie/controller.js`: the service construction, `boot`, `onFocus`.
  - `ui/workspace/codemie/model.js` (`emptyCodemie`), `ui/workspace/status-smoke.js`.
  - `ui/workspace/app.js`: the status smoke `setup` hook only.
- Test: `ui/test/codemie-service.test.mjs` (the `harness()` gains `cache`), `ui/test/codemie-controller.test.mjs`, `ui/test/status-smoke.test.mjs`

**Interfaces:**
- Consumes: `refreshGateway` from Task 1, which reads status and clients.
- **Cache:** `createCodemieService({ ..., cache })` takes `cache` as `{ get(): object|null, set(obj): void }`.
  - The default is in memory.
  - The controller passes one backed by `localStorage` key `codemie.cache.v1`. It stores `agents`, `gateway`, `clients`, `auth`, `version` and `readAt`.
- **Reads:** `load({ force = false, tiers })` takes `tiers` as a subset of `['config', 'auth', 'gateway', 'agents']`.
  - `force` reads every tier.
  - Otherwise `config` (profiles and apps, native) is always read. `auth` and `agents` are read only when older than their TTL.
  - `gateway` (status and clients) is read without `force` only when `tiers` includes it and it is older than 2 min. The controller's `onFocus` passes `tiers: ['gateway']` only while Settings → CodeMie Overview or Connected apps is the page on screen (spec §6.1). Boot and `force` read it every time.
- **New state:**
  - `cm.readAt = { auth, gateway, agents }` in ms, `null` until read.
  - `cm.cached = true` until the first live slow-tier read replaces cached values.
- **Boot:** `boot()` resolves after the cache is applied and `config` is read. The slow tiers start afterwards and are not awaited.
- **Smoke:** `status-smoke.js` fails the verdict when `setup.bootWaitMs > 1500`. The node test `boot_resolves_before_slow_reads` proves that boot waits for no CLI call.
- Removes: `RELOAD_MS` and the serial `list` → `update --check`.

- [ ] **Step 1: Write the failing tests** in `ui/test/codemie-service.test.mjs`. Slow captures return promises that the test resolves.
  - `boot_resolves_before_slow_reads`:
    - `codemie list` is pending; `boot()` settles with `state.loaded === true`.
    - `run_capture:codemie list` was started.
  - `boot_draws_from_cache`: the cached `agents`, `gateway` and `clients` are in state after `boot()`, and `state.cached === true`.
  - `focus_reads_only_files_within_ttls`:
    - After a full load, advance 90 s and call `load()`. Only `read_codemie_profiles` and `codemie_app_states` run.
    - At 10 min 1 s, `check_profile_status` runs.
    - With no `tiers`, the gateway is never read on focus.
  - `gateway_reads_on_focus_only_while_its_view_is_open`: `load({ tiers: ['gateway'] })` reads status and clients at 2 min 1 s, not at 90 s.
  - `agents_read_list_and_update_check_side_by_side`
  - `agents_reread_after_six_hours_or_force`
  - `an_hour_of_focus_stays_within_budget`: 40 `load()` calls, 90 s apart.
    - The CodeMie pages are closed (no `tiers`).
    - At most 10 `run_capture` or `check_profile_status` calls in all. Sign-in is read every 10 min (6 reads), with no gateway or agents reads.
    - Zero `codemie update --check`.
  - Rewrite `load_reads_everything_once` for TTLs instead of the 5 s throttle.
  - In `status-smoke.test.mjs`: `setup_over_budget_fails_the_verdict` and `setup_within_budget_passes`.
- [ ] **Step 2: Run them.** `node --test ui/test/codemie-service.test.mjs ui/test/status-smoke.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement the interfaces above.**
  - Keep the single-flight and `queued` behaviour for `force`.
  - Write the cache after each slow tier.
  - `controller.boot` stays as it is. It now resumes after the fast tier, so the first-launch sheet decision comes at once.
- [ ] **Step 4: Run all checks.**
  - Run `node --test ui/test/*.test.mjs` and the browser E2E (as in Task 1).
  - Expected: PASS. The CodeMie welcome, expired-banner and CLI-card checks still pass.
- [ ] **Step 5: Measure the budget.**
  - Replay the scratch harness `/private/tmp/claude-501/s/994260574147/scratchpad/codemie-perf.mjs` against the branch.
  - Expected: boot ≤ 0.5 s, 0 processes for a focus inside the TTLs, and at most 10 CLI processes an hour.
  - Put the numbers in the commit body.
- [ ] **Step 6: Commit**

```bash
git add ui/workspace/codemie ui/workspace/status-smoke.js ui/workspace/app.js ui/test
git commit -m "perf(codemie): read in tiers from a last-known cache; no slow CLI reads on focus"
```

---

### Task 3: Rust update service: schedule, state file, commands, and CLI updates

Fixes F4 (the second install), F7, F8, F12 and F14.

**Files:**
- Create: `src-tauri/src/updates/state.rs`, `src-tauri/src/updates/mod.rs`
- Modify:
  - `src-tauri/src/lib.rs`: add `mod updates;`, start and manage the service, register the commands.
  - `src-tauri/src/state.rs`: remove `last_update_check`.
  - `src-tauri/src/commands/app_updater.rs`:
    - Make `fetch_manifest`, `is_newer_version` and the base URL `pub(crate)`.
    - `check_for_update` returns `updates::check(force=true)`'s `app.latest`.
    - Remove `should_check` and `CHECK_INTERVAL`.
  - `src-tauri/src/commands/runtime.rs`:
    - Add `pub(crate) async fn install_cli_version(version: &str) -> CmdResult<String>`, split from `check_and_update_cli`.
    - `REGISTRY_LATEST` becomes `pub(crate)`.
    - `remove_stale` also runs when `existing_cli`.
  - `src-tauri/src/plugins/caller.rs`: the caller test.
  - `ui/workspace/codemie/service.js`:
    - `afterReady` no longer invokes `update_cli`.
    - `checkCli` invokes `updates_check {force:true}`; no `self-update --check`.
    - Listen for `updates:changed`, then copy `cli.current`, `cli.latest` and `checkedAt * 1000` into `cm.runtime`.
  - `ui/workspace/codemie/view-overview.js`: `cliCard` copy.
- Test: inline tests in `state.rs` and `mod.rs`, `ui/test/codemie-service.test.mjs`, `ui/test/codemie-views.test.mjs`, contract fixture `ui/test/fixtures/contract/updates-status.json`

**Interfaces:**
- **`UpdatesFile`** (JSON is camelCase; times are unix seconds):
  - `app: { current, latest, url, notes }`
  - `cli: { current, latest, own, updatedFrom, updatedAt }`
  - `checkedAt`, `attemptedAt`, `failures: u32`, `lastError`
  - `notified: BTreeMap<key, version>`
  - `deferred: BTreeMap<key, { until?: i64, skip?: String }>`
  - It is saved to `<default_root>/updates.json` with a temp-file write and a rename.
- **`UpdatesView`:** the file without `notified`, plus `checking: bool`, `nextCheckAt: i64` and `installable: bool`. `installable` stays `true` until Task 4.
- **Pure functions** (`state.rs`):
  - `next_check_at(f: &UpdatesFile, started_at: i64) -> i64`
  - `should_notify(f, key, version) -> bool`: false if already notified for that version or if that version is skipped.
  - `load(path) -> UpdatesFile`: a missing, corrupt or wrong-shaped file gives `UpdatesFile::default()`.
  - `save(path, &UpdatesFile)`
- **Service:** `Updates::start(app, default_root, deps: UpdateDeps)`.
  - `UpdateDeps` holds `busy`, `install` and `notify` closures, `manifest_url`, `registry_url`, and the `http` client. Tests set every field.
  - A tokio task ticks every 60 s and checks when `now >= next_check_at`.
  - It is single-flight: a request during a check runs once after it.
  - It is always managed, so `updates_status` answers. The tick loop does not run when `commands::status_smoke::running().is_some()` or `commands::smoke::run().is_some()`.
- **Check:**
  - **App:** the manifest through `fetch_manifest`.
  - **CLI current version:** `codemie --version` through `runner::capture` (time-limited).
  - **CLI latest version:** GET `registry_url` with a 10 s connect and 30 s read limit.
  - **Own CLI flag:** `cli.own` is `AppState.existing_cli_detected`.
  - **Managed copy:** after a successful check, if `!cli.own && latest > current && !busy()`, it runs `install(latest)`, sets `updatedFrom` and `updatedAt`, and emits. While busy, a later tick tries again.
- **Commands** (each takes `call: tauri::ipc::Request<'_>`):
  - `updates_status() -> UpdatesView`
  - `updates_check(force: bool) -> UpdatesView`: waits for the check.
  - `updates_defer(key: String, until: Option<i64>, skip_version: Option<String>) -> UpdatesView`
- **Event:** `updates:changed`, carrying an `UpdatesView`.
- **`cliCard` copy:**
  - Connect's copy: `"<v>, kept up to date by Connect · Checked <ago>"`.
  - The person's own copy: `"<v>, your npm copy"`, plus `" · <latest> is available"`.
  - Remove the line "New versions install in the background when Connect starts".

- [ ] **Step 1: Write the failing tests in `state.rs`.**
  - `first_check_is_30_s_after_launch`
  - `next_check_is_6_h_after_success`
  - `failures_back_off_15_min_1_h_6_h`
  - `long_sleep_runs_one_overdue_check`
  - `should_notify_once_per_version_and_never_for_a_skipped_one`
  - `bad_state_file_reads_as_empty`: covers missing, `not json` and `{"app": 5}`.
  - `save_then_load_round_trips`
- [ ] **Step 2: Write the failing tests in `mod.rs`.**
  - Serve the answers from a `tokio::net::TcpListener` on `127.0.0.1:0`, as `app_updater.rs::manifest_is_fetched_over_http` does. Add no new dev-dependency.
  - Tests:
    - `force_check_ignores_the_schedule`
    - `offline_check_backs_off_and_says_when`: `failures == 1`, `lastError` is set, and `nextCheckAt == attemptedAt + 900`.
    - `managed_update_installs_latest_after_a_check`
    - `managed_update_waits_while_busy`
    - `own_cli_is_never_installed_by_the_schedule`
    - `contract_fixtures_updates_status`: a fixed state through `crate::plugins::testkit::contract_fixture("updates-status.json", &value)`.
- [ ] **Step 3: Write the failing JS tests.**
  - `ready_runtime_does_not_install_on_launch`: `boot()` never invokes `update_cli`.
  - `updates_changed_sets_cli_version`
  - `own_cli_check_uses_updates_check`
  - The `cliCard` copy in `codemie-views.test.mjs`.
- [ ] **Step 4: Run them.** Run `cd src-tauri && cargo test updates`, then `node --test ui/test/codemie-service.test.mjs ui/test/codemie-views.test.mjs`. Expected: compile errors, then FAIL.
- [ ] **Step 5: Implement the interfaces above.**
  - In `lib.rs`, start the service after `app.manage(workspace_state)`.
  - `busy` reads `core.installer_busy`, or is `|| false` when Core did not open.
  - `install` wraps `runtime::imp::install_cli_version`.
  - `notify` is a no-op until Task 5.
- [ ] **Step 6: Run all checks.**
  - Rust: `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures_updates_status`, then `cargo test updates`, `cargo test caller` and `cargo test runtime`.
  - JS: `node --test ui/test/*.test.mjs`.
  - Lint: `make lint`.
  - Expected: PASS and exit 0.
- [ ] **Step 7: Commit**

```bash
git add src-tauri/src/updates src-tauri/src/lib.rs src-tauri/src/state.rs src-tauri/src/commands/app_updater.rs src-tauri/src/commands/runtime.rs src-tauri/src/plugins/caller.rs ui/workspace/codemie ui/test
git commit -m "feat(updates): check Connect and the CodeMie CLI on a Rust schedule; update Connect's CLI copy from it"
```

---

### Task 4: Safe Connect self-update, with progress and What's new

Fixes F9 and F10, and agreed decision 4.

**Files:**
- Modify:
  - `src-tauri/src/commands/app_updater.rs`: limits, streamed download, codesign, `tokio::time::sleep`, busy refusal, `notes`.
  - `src-tauri/src/updates/mod.rs`: `installable`, and keep `app.notes`.
  - `scripts/generate-release-manifest.mjs`: `gh release view <tag> --json assets,body`; `notes` is the trimmed body, at most 8 000 characters, left out when empty.
  - `ui/workspace/app.js`: `state.updates` from `updates_status` at boot and from `updates:changed` (Task 5 builds on it); the `update-install` progress shows `percent`; the What's new sheet.
- Test: inline tests in `app_updater.rs`, `ui/test/generate-release-manifest.test.mjs`, the browser E2E

**Interfaces:**
- **Codesign:**
  - `parse_team_id(codesign_stderr: &str) -> Option<String>` reads the `TeamIdentifier=` line; `not set` gives `None`.
  - `running_team_id() -> Option<String>` runs `codesign -dv --verbose=2 <running bundle>`.
  - `verify_same_team(new_app: &Path, team: &str) -> CmdResult<()>` runs `codesign --verify --deep --strict`, then compares the team.
  - `installable` is `running_team_id().is_some()` on macOS and `true` elsewhere.
- **Manifest:** `parse_manifest(text, platform) -> (version, url, Option<notes>)`. `buildManifest({ tag, assetNames, body })` adds `notes`.
- **Progress:** `engine:update-progress {id, percent}` drives the text `Downloading <version> · <percent>%`, then `Installing…`.
- **Refusals:**
  - Unsigned build: "This copy of Connect isn't signed, so it can't update itself. Download <version> from the releases page."
  - Team mismatch: "The downloaded app isn't signed by the same team as this one, so Connect didn't install it."
  - Busy: "Connect is installing CodeMie tools. Update when that finishes."
- **What's new:** when `appVersion` differs from the `codemie.app.whatsNewShown` pref and `updates.app.notes` exists for this version, open the sheet "What's new in CodeMie Connect <version>" once, then set the pref. With no notes, set the pref and show nothing.

- [ ] **Step 1: Write the failing tests.**
  - `parse_team_id_reads_the_identifier` (both cases)
  - `install_refuses_when_not_installable`
  - `install_refuses_while_busy`
  - `download_streams_to_a_file_with_percent` (1 MB from a local listener)
  - `manifest_fetch_times_out`: the limits are fields that tests lower.
  - `parse_manifest_reads_optional_notes`
  - `buildManifest adds notes only when the body has text`
  - Browser: `${theme} updates: What's new opens once after an update`
- [ ] **Step 2: Run them.** Run `cd src-tauri && cargo test app_updater`, then `node --test ui/test/generate-release-manifest.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement the interfaces above.**
  - The manifest client uses `Client::builder().connect_timeout(10 s).timeout(30 s)`.
  - The download reads with `response.chunk()` in a loop, with a 30 s limit per chunk, into a file in the temp dir.
  - `install_app_from_dmg` calls `verify_same_team` before `replace_app_bundle`.
- [ ] **Step 4: Run** the Rust tests, `node --test ui/test/*.test.mjs`, the browser E2E and `make lint`. Expected: PASS.
- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/commands/app_updater.rs src-tauri/src/updates/mod.rs scripts/generate-release-manifest.mjs ui/workspace/app.js ui/test
git commit -m "fix(updates): verify the new app's signing team, stream the download, show progress and What's new"
```

---

### Task 5: Updates in Inbox → Decisions and one update center in Settings

Fixes F11, and agreed decisions 1–3.

**Files:**
- Create: `ui/workspace/updates-model.js`, `ui/test/updates-model.test.mjs`
- Modify:
  - `ui/workspace/view-inbox.js`: `decisionList` draws update rows first; the Decisions count includes them.
  - `ui/workspace/shell.js`: the bell count.
  - `ui/workspace/view-settings.js`: `updatesPanel`.
  - `ui/workspace/app.js`:
    - Actions `update-later` and `update-skip` call `updates_defer`.
    - `update-check` calls `updates_check {force:true}`.
    - Remove the banner (`CodeMie Connect … is available`) and the `shouldCheckForAppUpdate` gate.
    - `openNotification` handles `route === 'decisions'`.
    - The Settings dot.
  - `src-tauri/src/updates/mod.rs`: the real `notify`.
- Test: `ui/test/updates-model.test.mjs`, `mod.rs` tests, `ui/test/browser/workspace-e2e.mjs` (mock `updates_status` from the contract fixture)

**Interfaces:**
- Consumes: `UpdatesView` (Task 3), `state.updates` and the `update-install` progress text (Task 4, keep both), `cm.agents` and `cliBelowMinimum` (Tasks 1 and 2).
- **Inbox items:** `updateItems(updates, cm, nowMs) -> Array<{ key, title, text, version?, actions, quiet? }>`.
  - `actions` is a subset of `'install' | 'update-cli' | 'review-agents' | 'later' | 'skip'`.
  - Keys and titles follow the table in spec §6.3.
  - An item is left out when `deferred[key].until*1000 > nowMs` or `deferred[key].skip === version`.
  - `update:cli-done` shows for 24 h after `cli.updatedAt`.
  - `update:cli` for a CLI below `MIN_CLI`, and `agent-old:<command>`, have no `skip`.
- **OS notification:** after each check, for `update:app` and `update:cli` (own copy only), when newer and `should_notify` passes, and only while `settings.notifications` is on, show one OS notification:
  - The title is the item's title.
  - The body is "Open Inbox → Decisions to update when it suits you."
  - The extra is `route = "decisions"`.
  - Afterwards, record `notified[key] = version`.
- **Settings:**
  - Three rows, CodeMie Connect, CodeMie CLI and Coding agents, with the copy and buttons of spec §6.4.
  - While a check runs, the row says "Checking…".
  - After a failure it says "Couldn't check: <lastError>. Connect tries again in <n> minutes."
  - The Settings dot shows while `updateItems` returns a non-quiet item.

- [ ] **Step 1: Write the failing tests** in `updates-model.test.mjs`:
  - `app_update_item_with_later_and_skip`
  - `later_hides_for_24_h`
  - `skip_hides_until_a_newer_version`
  - `managed_cli_update_is_a_quiet_done_item_for_24_h`
  - `cli_below_minimum_cannot_be_skipped`
  - `agent_below_minimum_cannot_be_skipped`
  - `no_items_when_everything_is_current`

  And the Rust test `notifies_once_per_version`, with the notifier injected.
- [ ] **Step 2: Write the failing browser checks.**
  - `${theme} updates: Decisions leads with the Connect update and the bell counts it`
  - `${theme} updates: Later hides it and sends updates_defer with until`
  - `${theme} updates: Settings shows Connect, CLI and agents with when each was checked`
  - `${theme} updates: Check now sends updates_check force and shows Checking… then the result`
  - `${theme} updates: a failed check says why and when Connect tries again`
  - `${theme} updates: no update banner on Today`
  - Screenshots: `${theme}-updates-decisions` and `${theme}-updates-center`.
- [ ] **Step 3: Run them.** Expected: FAIL.
- [ ] **Step 4: Implement the interfaces above.**
- [ ] **Step 5: Run all checks.**
  - Run `node --test ui/test/*.test.mjs`, `cd src-tauri && cargo test updates`, the browser E2E and `make lint`.
  - Expected: all pass with no page errors.
- [ ] **Step 6: Commit**

```bash
git add ui/workspace/updates-model.js ui/workspace/view-inbox.js ui/workspace/shell.js ui/workspace/view-settings.js ui/workspace/app.js src-tauri/src/updates/mod.rs ui/test
git commit -m "feat(updates): updates in Inbox Decisions and one update center in Settings; notify once per version"
```

---

## After the five tasks: whole-branch check

These steps are not a separate task. The controller runs them after the final review.

1. Run `make check`; expected exit 0. If pty or HTTP tests fail inside the sandbox, run Rust tests again outside it.
2. Run the browser E2E; expected: all checks pass.
3. Run the real app:
   - Build the debug `.app`.
   - Run it with `CODEMIE_STATUS_SMOKE=status` on a throwaway `CODEMIE_WORKSPACE_TEST_DIR`, once with the window in front and once with the screen locked.
   - Expected: `bootWaitMs` ≤ 1500 both times.

## Not covered by this plan

- **F13** (`.zprofile` errors in CLI output): the cause is on the Mac, not in Connect.
- **The CLI team's asks** (spec §7). When `--json` output for `list` lands, Task 2's `readAgents` gets cheaper with no other change.
- **Offering `--overwrite`** when an app already has someone else's settings. Today the CLI's own message is shown. This would be a follow-up.
- **tauri-plugin-updater** and **plugin update items** (spec §8).
