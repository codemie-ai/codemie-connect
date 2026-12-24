# Plugin check role and extract step Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An approved plugin offers named checks; an outcome workflow extracts a value from the trigger mail with a tool-free Claude run, asks the plugin, and feeds yes/no/error to Decide, the run log and the held approval.

**Architecture:** Plugin half: `uses.checks` key, `ctx.checks.provide` service, and one owner `PluginManager::ask_check` reached through a typed `PluginCaller::ask_check`. Workspace half: `automations/checks.rs` (`run_extract`, `run_checks`) called once from `run.rs::attempt` between `nothing_new` and the Decide `RunSpec`; results live on `RunLog` and `OutcomeRun`.

**Tech Stack:** Rust (Tauri, tokio, new `regex` crate), plugin JS prelude, vanilla JS UI with `node:test`.

**Spec:** `docs/superpowers/tasks/2026-12-15-workflow-check-role/spec.md` (Design items 1-10 are the source of every value below). Analysis: `technical-analysis.md` beside it.

## Global Constraints

- Commit per task using the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`).
- Cargo: `~/.cargo/bin/cargo` from `src-tauri/`. UI tests: `npm test` from the repo root.
- No test makes a real Graph or network call; Claude via `FakeRunner`, plugins via `plugins/testkit.rs` and `RecordedPluginCalls`. `live_*` tests are `#[ignore]` and hand-run.
- Never write the word for the other assistant product in code, docs or commits.
- Caps: ≤3 checks per workflow; label 40, input name/description 200, note 200, extracted value 200 chars; 30 s per check; extract run 60 s.
- Record/response shape changes regenerate fixtures: `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`, JSON committed with the change.
- Plugin-supplied text and mail values reach Claude only as `<item>` under `QUARANTINE_RULE`, through `sanitize_line` (`workspace/prompts.rs:47,637`).

## Review Focus

1. Second call to a plugin 1 s after a 30 s timeout while its script still runs: must wait inside its own 30 s, not answer "already running" (Task 4 test `abandoned_script_holds_the_plugin_guard`).
2. Mail value `--config=/x`, `$(rm -rf ~)`, quotes and spaces: one argv operand after `--` (Task 5 test).
3. Plugin disabled or un-approved between save and run: `error` "…not available…", Decide still runs (Task 4 test).
4. Owner's short follow-up reply in an answered thread: earlier `yes`/`no` reused, not re-checked to `error` (Task 8 test).
5. Stop pressed during the extract or a check: run ends stopped, no record, no Decide (Task 8 tests).

---

### Task 1: `checks` uses key and permission sheet line

**Files:** Modify `src-tauri/src/plugins/capabilities.rs` (`CATALOG` :35, sheet lines near :395), `src-tauri/Cargo.toml` (add `regex`).
**Produces:** manifest `uses.checks: {ids: [string]}`; `Granted.uses["checks"]` with agreed ids.

Test-first: yes — `checks_key_is_accepted_and_sheet_says_check_facts`

- [ ] Write the failing test: a manifest with `uses.checks.ids = ["project_exists"]` installs (no `UnknownKey`) and its sheet has the line `Check facts for your workflows: project_exists`; ids outside the manifest charset are refused.
- [ ] Add `checks` to `CATALOG` with a comment that it is Connect-only (not an Echo key) and the sheet line in Connect's words. Add `regex` to Cargo.toml. Regenerate `plugins-inspect.json`/`plugins-catalog.json` if they change.

### Task 2: `ctx.checks.provide` service

**Files:** Create `src-tauri/src/plugins/services/checks.rs`; modify `plugins/services/mod.rs` (dispatch :438/:489, `forget` :353-361), `plugins/host/prelude.js` (beside `deliver.provide` :308), `plugins/host/mod.rs:648`, `services/contract_tests.rs`.
**Produces:** `pub struct CheckDef { plugin: String, id: String, label: String, input: CheckInput, pattern: Option<regex::Regex> }`, `pub struct CheckInput { name: String, description: String, pattern: Option<String> }`; `Services::checks_of(plugin) -> Vec<CheckDef>`; `Services::check(plugin, id) -> Option<CheckDef>`. Host target name `"check:<id>"`.

Test-first: yes — `provide_refuses_undeclared_id_and_bad_pattern`

- [ ] Write the failing test: id not in agreed `uses.checks.ids` → refused; `pattern: "(?=x)"` (lookaround) → refused at provide; label of 60 chars stored as 40, description sanitised and capped at 200; `forget(plugin)` empties `checks_of`.
- [ ] Implement: prelude registers `providers.set('check:'+id, run)` and sends `checks.provide(id, {label, input})`; Rust compiles `pattern` once via `RegexBuilder` with `size_limit(1 << 20)`, anchored for full match. Add the Echo parity case or an explicit Connect-only exclusion in `contract_tests.rs` (and `tests/echo_plugins.rs` if it enumerates ctx members).

### Task 3: List offered checks for the UI

**Files:** Modify `plugins/manager.rs` (beside `ask_widgets` :392), `plugins/commands.rs` (op beside `ask_widgets` :127), contract fixture `ui/test/fixtures/contract/plugins-list-checks.json`.
**Produces:** `PluginManager::list_checks(&self) -> Vec<OfferedCheck>`, `OfferedCheck { plugin, id, label, input: {name, description} }` (camelCase JSON); `plugins_request` op `list_checks` → `{checks: [...]}`.

Test-first: yes — `list_checks_skips_off_and_unapproved_plugins`

- [ ] Write the failing test: with the testkit, an approved loaded plugin's check is listed; the same plugin turned off, or with `checks` not agreed, lists nothing.
- [ ] Implement with the same loaded/granted filter as `ask_widgets`; add the fixture.

### Task 4: `ask_check` — the single owner of a check call

**Files:** Modify `plugins/manager.rs`, `workspace/plugin_data.rs:30` (trait), `plugins/manager.rs:74` (`ManagerCaller`), `workspace/meetings/notes_tests.rs:2236` (`RecordedPluginCalls` gains `ask_check` and `check_defs`). Test plugin builder in `plugins/testkit.rs`.
**Produces:**
```rust
pub struct CheckAnswer { pub result: CheckResultKind, pub note: String } // Yes | No | Error
// PluginCaller
fn ask_check(&self, plugin: &str, id: &str, value: &str, cancel: CancellationToken)
    -> BoxFuture<'static, Option<CheckAnswer>>; // None = cancelled
fn check_defs(&self, plugin: &str, id: &str) -> Option<CheckDef>; // None = not loaded/granted/agreed/provided
```
`PluginManager::ask_check(plugin, id, value, deadline: Instant, cancel)`; per-plugin `tokio::sync::Mutex` guard map. `RecordedPluginCalls` answers `check_defs` from a configured map and records each `ask_check` call; Tasks 7 and 8 get every `CheckDef` only through `check_defs`.

Test-first: yes — `abandoned_script_holds_the_plugin_guard` (plus the three tests below)

- [ ] Write the failing tests in `manager.rs` with a testkit check plugin (readonly script, `{timeout: 25}` unless stated). All four are `#[cfg(unix)]`, like the existing script tests (`manager.rs:1358`):
  - `ask_check_errors_for_not_loaded_not_granted_not_agreed_not_provided` — each gives `Error` with a distinct reason, no `LOAD_WAIT` (returns in <1 s); `check_defs` returns `None` for the same four cases and `Some` for a provided check.
  - `ask_check_validates_answer_shape` — `{result:"maybe"}` → `Error`; note of 500 chars → 200.
  - `abandoned_script_holds_the_plugin_guard` — script sleeps 40 s and this test's check calls it with `{timeout: 45}`, so the host is still running at the 30 s deadline; first call `Error` at 30 s ("didn't answer within 30 s"); second call 1 s later never answers "already running" (it waits inside its own 30 s).
  - `ask_check_returns_none_on_cancel` — cancelling during the guard wait returns `None` promptly.
- [ ] Implement in order: loaded → granted → id in agreed `uses.checks.ids` → provided. The deadline covers guard wait and answer. The guard is moved into a spawned task that awaits `host.ask(plugin, "check:<id>", json!([value]))` and drops it only when the host answers or the plugin stops; the caller awaits a oneshot with `timeout_at(deadline)` and `select!` on `cancel`. `check_defs` uses the same four-step order over `Services::check`.

### Task 5: Argument safety and the `.ps1` value path

**Files:** Modify `plugins/services/scripts.rs` (options parse :342-363, env build :153-215, command :792); test plugin in `plugins/testkit.rs` (check script forwards the value to a second program after `--`; that program prints its argv one per line).

Test-first: yes — `check_value_reaches_script_as_one_operand`

- [ ] Write the failing tests: `#[cfg(unix)] check_value_reaches_script_as_one_operand`: for values `--config=/x`, `a b "c"`, `$(touch /tmp/pwn); x`, `-n`, `` `id` ``, the second program's argv is exactly `["--", <value>]` and no marker file exists. `#[cfg(unix)] check_value_option_sets_env_not_argv`: `scripts.run(..., [], {checkValue: "v"})` → script env has `CONNECT_CHECK_VALUE=v`, argv empty. `#[cfg(windows)] ps1_check_reads_connect_check_value` with a `.ps1` fixture echoing `$env:CONNECT_CHECK_VALUE`.
- [ ] Add the Connect-only `checkValue` option (string, ≤200 chars, no NUL) that sets `CONNECT_CHECK_VALUE` in the stripped env.

### Task 6: `Automation.checks` record and validation

**Files:** Modify `workspace/automations/rules.rs` (:32-52, `validate` :865-895), `ui/workspace/view-automations.js:1441` (normalise `checks`), `ui/test/fixtures/contract/automation*.json`.
**Produces:** `pub struct CheckRef { pub plugin: String, pub id: String }`; `Automation.checks: Vec<CheckRef>` (`#[serde(default)]`).

Test-first: yes — `validate_checks`

- [ ] Write the failing test: 4 checks refused; duplicate `{plugin,id}` refused; checks on a workflow with no outcomes refused; 3 unique on an outcome workflow accepted; old records without `checks` load.
- [ ] Implement and regenerate fixtures.

### Task 7: Extract step

**Files:** Create `workspace/automations/checks.rs` (register in `automations/mod.rs`); modify `workspace/prompts.rs` (new `EXTRACT_SYSTEM` + schema beside `OUTCOME_SYSTEM` :259-284).
**Consumes:** `CheckDef` via `PluginCaller::check_defs` (Task 4).
**Produces:**
```rust
pub struct CheckResult { pub plugin: String, pub id: String, pub label: String,
    pub value: Option<String>, pub result: CheckResultKind, pub note: String, pub reused: bool }
pub enum Extracted { Values(HashMap<String, Option<String>>, f64 /*cost*/), Failed(f64), Stopped }
pub async fn run_extract(core: &Core, a: &Automation, trigger: &MailText, defs: &[CheckDef], cap_usd: f64, cancel: &CancellationToken) -> Extracted;
pub fn accept_value(raw: Option<&str>, def: &CheckDef) -> Option<String>;
```
`run_extract` is not called from `attempt` in this task; Task 8 wires it.

Test-first: yes — `accept_value_rules`

- [ ] Write the failing tests: `accept_value_rules`: >200 chars, null, pattern partial match, leading `-` without a pattern that matches it → `None`; `-X1` with pattern `-X\d` → `Some`. FakeRunner tests calling `run_extract` directly: `extract_is_tool_free_and_reads_trigger_only` (RunSpec `folder: None`, input has only the trigger message, descriptions as quarantined `<item>`s, timeout 60 s); `extract_invalid_json_is_failed` (returns `Failed`, which Task 8 maps to "the value could not be read from the mail").
- [ ] Implement.

### Task 8: `run_checks` and wiring into the run

**Files:** Modify `workspace/automations/checks.rs`, `run.rs` (`attempt` after `nothing_new` :1087, Decide `RunSpec` cap :1150, `log.cost_usd` :1178, `RunLog` :47-108, `OutcomeRun`, held approval fields :252-260,1386-1393), `context.rs` (`earlier_outcome` :442-460), fixtures `automation-run-outcome.json` and the held approval fixture.
**Produces:** `pub async fn run_checks(core: &Core, a: &Automation, trigger: &MailText, earlier: &[CheckResult], cap_usd: f64, cancel: &CancellationToken) -> Option<(Vec<CheckResult>, f64)>` (None = stopped; f64 = extract cost); `RunLog.checks`, `OutcomeRun.checks`, approval `checks: [{id,label,value,result,note}]`; `earlierOutcome.checks`. `run_checks` gets defs through `check_defs`, calls `run_extract` internally (skipping it when every check is reused), maps `Failed` to `error` "the value could not be read from the mail" and `Stopped` to `None`. `attempt` is wired once, here, with a single `run_checks` call.

Test-first: yes — `checks_run_sequentially_and_reach_record_and_approval` (plus the tests below)

- [ ] Write the failing tests with FakeRunner and `RecordedPluginCalls`:
  - `checks_run_sequentially_and_reach_record_and_approval` (AC2, AC7): one `ask_check` per check in order with the extracted value; record and held approval carry `checks`.
  - `check_error_still_holds_outcome_approval` (AC3): plugin missing → `error` with reason; Decide picks an outcome → held approval with draft and `checks[0].result == "error"`.
  - `earlier_yes_or_no_is_reused_error_is_not` (Review Focus 4): same conversation and workflow; `no` reused without a call, `error` re-called.
  - `extract_stop_ends_run_stopped`: Stop during the extract run → no record, no `ask_check`, no Decide.
  - `stop_during_check_leaves_no_record_and_no_decide`.
  - `decide_cap_is_cap_minus_extract_cost` (floor 0.01) and record `cost_usd` = sum of both runs.
  - `#[cfg(unix)] check_wait_holds_no_claude_permit` (AC6): a check held open by the test plugin's script while a second automation's FakeRunner run completes; `#[cfg(unix)]` like the existing script tests (`manager.rs:1358`).
- [ ] Implement: calls happen after locks are dropped and before any `run_claude_reported`; skipped/failed records also carry `checks`.

### Task 9: Checks in Decide's input and prompt

**Files:** Modify `workspace/automations/context.rs` (beside `outcome_block` :429-475), `workspace/prompts.rs` (`OUTCOME_SYSTEM` :259-282, tests :2598-2607), `run.rs` (append after `run_checks`).
**Consumes:** `CheckResult` (Task 7).
**Produces:** `pub fn check_items(results: &[CheckResult]) -> String` in `context.rs`, beside `outcome_block`.

Test-first: yes — `check_items_are_quarantined`

- [ ] Write the failing test (AC4): a `no` result appears in Decide input as `<item kind="check">` with label, value, result, note, sanitised; `OUTCOME_SYSTEM` lists the `checks` key and the rule: when a check result is `error`, still choose the outcome that fits and say in the reply that "<label>" could not be verified.
- [ ] Implement; `context::build` is unchanged — `attempt` appends `check_items(&results)` to the already-built Decide input after `run_checks`.

### Task 10: UI — run detail, approval card, editor Checks section

**Files:** Modify `ui/workspace/view-automations.js` (run detail :455-470, approval :675-694, editor), `ui/workspace/automations-controller.js` (calls `plugins_request` `list_checks`); tests in `ui/test/`.

Test-first: yes — `node:test` checks rendering and editor toggles

- [ ] Write the failing tests: run detail and approval card render each check's label, value, result and note from the regenerated fixtures; editor shows one toggle per offered check with its input description, disables a 4th toggle, and shows a saved check whose plugin is gone as "unavailable".
- [ ] Implement; saving goes through the store's `mutate`, not a direct invoke.

### Task 11: Hand-run live test for wording and outcome choice

**Files:** Modify `run.rs` tests beside existing `live_*` tests.

Test-first: no — the task is itself two `#[ignore]` live tests, run by hand

- [ ] Add `#[ignore] live_check_no_picks_projects_misaligned` (budget outcomes, check `no` → "Projects misaligned") and `#[ignore] live_check_error_reply_says_could_not_be_verified`; run by hand only.

---

**Negative constraints honoured:** Claude never runs commands (Task 7 `folder: None`); value never via a shell (Task 5); no Claude permit while waiting (Tasks 4, 8); no parallel checks, ≤3 (Tasks 6, 8); checks only on outcome workflows (Task 6); checks never act — role answers only (Task 2); `error` never reused (Task 8); extract reads the trigger message, not the thread (Task 7); no `LOAD_WAIT` in `ask_check` (Task 4); `.ps1` value not on argv (Task 5); test plugin not shipped (testkit only); Stop never turns into check errors (Task 8); run never skipped silently on check failure (Task 8).
