# Testing Patterns

**Project**: CodeMie Connect
**Rust tests**: `cargo test` — inline `#[cfg(test)]` modules
**JS tests**: `node --test` — `ui/test/*.test.mjs`

---

## Overview

Two suites run in CI: `node:test` files in `ui/test/` (pure UI modules, controllers over fakes, contract-fixture parity) and `cargo test` in `src-tauri/` (unit tests beside the code, integration tests in `src-tauri/tests/`). Rust tests write the JSON contract fixtures that the UI tests and the browser mock read; the Playwright browser run, the live Claude tests and the smoke modes are run by hand.

| Part | What it holds | Start here |
|---|---|---|
| `ui/test/` | node:test suites, one file per module | `package.json::test` |
| `ui/test/fixtures/` | snapshot builders and the contract JSON | `ui/test/fixtures/workspace-fixture.mjs::buildSnapshot` |
| `ui/test/browser/` | Chromium run of the real ui/ against a mocked native bridge | `ui/test/browser/workspace-e2e.mjs::WORKSPACE_E2E_ONLY` |
| `ui/test/tools/` | replays a captured setup transcript into fixtures | `ui/test/tools/replay-capture.mjs::FIXTURE_DIR` |
| `src-tauri/src/ (mod tests)` | unit tests next to the code, `test_core` for workspace tests | `src-tauri/src/workspace/mod.rs::test_core` |
| `src-tauri/src/testing.rs` | doubles for the integration tests (test-support feature) | `src-tauri/src/testing.rs::claude_profile` |
| `src-tauri/tests/` | integration tests: bundle resources, the published Echo plugins, Connect's own plugins, an external private marketplace | `src-tauri/tests/echo_plugins.rs::CONNECT_ECHO_PLUGINS_DIR` |

## Key abstractions

| Abstraction | What it is | Where |
|---|---|---|
| test_core | a `Core` over a temp folder with a scripted runner and fixed profiles | `src-tauri/src/workspace/mod.rs::test_core` |
| FakeRunner | scripted Claude outcomes; records each `RunSpec` | `src-tauri/src/ai/fake.rs::FakeRunner` |
| contract_fixture | checks or writes `ui/test/fixtures/contract/<name>` | `src-tauri/src/plugins/testkit.rs::contract_fixture` |
| buildSnapshot | synthetic snapshot for UI tests | `ui/test/fixtures/workspace-fixture.mjs::buildSnapshot` |
| fakeService | Settings → CodeMie service stand-in | `ui/test/codemie-fakes.mjs::fakeService` |

## Organization and naming

```
src-tauri/src/commands/
  runner.rs         unix-only mod tests — shell execution (real login shell)
  logger.rs         #[cfg(test)] mod tests — log line formatting, CLI debug log path
  inspector.rs      #[cfg(test)] mod tests — probes
src-tauri/src/workspace/meetings/
  tests.rs, notes_tests.rs   test modules declared in meetings/mod.rs
src-tauri/tests/
  bundle_resources.rs, echo_plugins.rs, codemie_plugins.rs, private_marketplace.rs   integration tests (test-support feature)
  codemie_e2e.rs    the native half of ui/test/browser/codemie-e2e.mjs, which starts it (#[ignore])

ui/test/
  engine.test.mjs   Engine orchestration (step sequencing, gates, fatal logic)
  models.test.mjs   StepStatus, STATUS_META, makeStep normalization
  workspace.test.mjs  Workspace store, calendar geometry, formatting, selectors and view rendering
  meetings-model.test.mjs, meetings-controller.test.mjs, settings-meetings.test.mjs, tasks-*.test.mjs
                    Meetings page, Settings › Meetings and the Tasks board (models, views, controllers over fakes)
  fixtures/workspace-fixture.mjs  Synthetic snapshot (invented people, relative times) for unit and browser tests
  browser/workspace-e2e.mjs       Chromium run of the real ui/ with a MOCKED native bridge
  browser/meetings-checks.mjs, browser/meetings-settings-checks.mjs   its Meetings and Settings › Meetings checks
  browser/layout-checks.mjs       its flexible-layout scenarios E1–E8 (Today grid, page sections, menus)
  browser/updates-checks.mjs      its updates checks (Decisions, the bell, Settings → Updates, the install)
  browser/codemie-e2e.mjs         the CodeMie plugin with Connect's REAL plugin manager and service, on a fake CodeMie
  browser/codemie-fake-server.mjs, browser/codemie-fake/   that CodeMie, checked by codemie-fake-server.test.mjs
```

### Naming Conventions

| Element | Pattern | Example |
|---|---|---|
| Rust test fns | `snake_case describing behavior` | `run_capture_runs_via_shell_and_captures_stdout` |
| JS test names | plain string describing behavior | `'fatal failure halts and marks remaining SKIPPED'` |
| JS test files | `<module>.test.mjs` | `engine.test.mjs` |

### Rules
- R1. Put a JS test at `ui/test/<module>.test.mjs`: `npm test` runs the glob `ui/test/*.test.mjs`, so a file in a subfolder (`ui/test/browser/`) or without the `.test.mjs` suffix is not run. Evidence: `package.json::test`
- R2. Put Rust unit tests in a `#[cfg(test)] mod tests` inside the file under test; a module whose tests outgrow it keeps them in a sibling file declared `#[cfg(test)] mod tests;`, as `workspace/meetings/` does. Evidence: `src-tauri/src/workspace/meetings/tests.rs::contract_fixtures_match_the_real_meetings`
- R3. Put a test that needs crate internals from outside the crate in `src-tauri/tests/` and take its doubles from `app_lib::testing`, which exists with the `test-support` feature that the crate's own dev-dependency turns on. Evidence: `src-tauri/Cargo.toml::test-support`

---

## Running Tests

| Action | Command |
|---|---|
| All Rust tests | `cd src-tauri && cargo test` |
| Single Rust test | `cd src-tauri && cargo test <test_fn_name>` |
| All JS tests | `npm test` |
| Single JS file | `node --test ui/test/engine.test.mjs` |

---

## Rust Test Pattern

`commands/` tests run against the real system: tests that invoke `capture()` run actual shell commands via `/bin/zsh -lc`. Workspace, AI and plugin tests use doubles instead (see Mocking).

- Runner tests: `src-tauri/src/commands/runner.rs::run_capture_runs_via_shell_and_captures_stdout` — `#[tokio::test]` for async
- Logger tests: `src-tauri/src/commands/logger.rs::cli_debug_log_is_the_dated_file_under_codemie_logs` — synchronous `#[test]`
- Runtime tests: `src-tauri/src/commands/runtime.rs` (`mod tests`) — helpers take explicit paths, so tests lay out versioned dirs and links in tempdirs; no network

| ✅ DO | ❌ DON'T |
|---|---|
| Use `#[tokio::test]` for async command tests | Mix sync and async in the same test |
| Test behavior via real shell output | Mock the shell — test value is lost |
| Assert specific exit codes and trimmed stdout | Assert against raw untrimmed output |

---

## JS Test Pattern

JS tests use the `node:test` built-in runner with `node:assert/strict`. No test framework dependency.

Engine tests inject a synthetic `emit` function and stub `handlers` to verify orchestration behavior without Tauri — see `ui/test/engine.test.mjs::mkSteps`.

The macOS shim (`assets/macos/bin/codemie`) is executed in `ui/test/shim.test.mjs` under a throwaway `HOME` with a fake linked runtime, never against the real one.

Approval gate tests (`ignore()` / `approve()`) use a `setTimeout` shim to yield before calling the gate — see the approval-gate tests in `ui/test/engine.test.mjs`, which drive `ui/engine.js::Engine.approve`.

| ✅ DO | ❌ DON'T |
|---|---|
| Stub `emit` to capture events; assert on event names | Test Tauri `invoke()` — that's handler/integration territory |
| Use `assert.deepStrictEqual` for arrays | Use `==` loose equality |

---

## Writing New Tests

**Rust**: add a `#[cfg(test)]` block inside the same file as the code under test. For async commands use `#[tokio::test]`.

**JS**: add a `*.test.mjs` file under `ui/test/`. Import the module under test with a relative path. Use `node:test` and `node:assert`.

## Test shape

### Rules
- R1. Test a workspace UI controller through its factory with fakes for `mutate`, `render`, `openModal` and `toast`, asserting on the recorded calls and on the snapshot the fake `mutate` changed, as `harness` does; `node:test` cannot load `app.js`. Evidence: `ui/test/tasks-controller.test.mjs::harness`
- R2. Test a workspace operation in Rust over `test_core(tempdir, Arc::new(FakeRunner::new(...)), ready())`, building the request with `mutation(&core, Operation::…, data)` (a fresh operation id and the current revision) and calling `core.request`. Evidence: `src-tauri/src/workspace/ai.rs::mutation`

### Read first
| When you are | Exemplar | Why this one | Tests |
|---|---|---|---|
| testing a workspace operation | `src-tauri/src/workspace/ai.rs::mutation` | builds a request with a fresh operation id and the current revision | `src-tauri/src/workspace/tasks.rs::task_delete_returns_the_body_and_save_restores_it` |
| testing a page controller | `ui/test/tasks-controller.test.mjs::harness` | fakes record `mutate` calls and apply them to the snapshot | exemplar is a test |

## Fixtures and factories

### Rules
- R1. Write a native response the UI depends on to `ui/test/fixtures/contract/` with `contract_fixture` from a real call in a Rust test; UI tests and the browser mock read that JSON, and the Rust test fails while the file is stale. Evidence: `src-tauri/src/plugins/testkit.rs::contract_fixture`
- R2. Build UI test state with `buildSnapshot(now, options)` and the `with…` helpers (`withTasks`, `withMeetings`, `withAutomations`), which merge the contract records, rather than hand-written snapshots. Evidence: `ui/test/fixtures/workspace-fixture.mjs::withTasks`
- R3. Use invented people and mapped paths in fixtures (`MEETINGS_ROOT` is under `/Users/taylor`), not real accounts or home folders. Evidence: `ui/test/fixtures/workspace-fixture.mjs::MEETINGS_ROOT`

## Mocking

### Rules
- R1. Stand in for Claude with `FakeRunner` (scripted outcomes, recorded `RunSpec`s) and for the Microsoft reads an AI run makes with `ai_jobs::FakeGraph`; `test_core` wires both into the `Core` a workspace test opens. Evidence: `src-tauri/src/ai/fake.rs::FakeRunner`
- R2. Fake Settings → CodeMie with `fakeService` from `ui/test/codemie-fakes.mjs`, which records each call by name. Evidence: `ui/test/codemie-fakes.mjs::fakeService`
- R3. Keep `commands/runner.rs` tests on the real login shell, asserting the exit code and trimmed stdout; they compile under `#[cfg(all(test, unix))]`. Evidence: `src-tauri/src/commands/runner.rs::run_capture_runs_via_shell_and_captures_stdout`

### Constraints
| Do not | Do instead | Why | Evidence |
|---|---|---|---|
| Start `claude` from a test | `FakeRunner` through `test_core`; real runs only in the `#[ignore]` `live_*` tests | a real run spends tokens and needs a signed-in Claude | `src-tauri/src/ai/runner.rs::live_native_isolated_run` |

## Database testing

### Rules
- R1. Test repository and workspace code against real SQLite in a `tempfile::tempdir()` through `test_core`, which puts the data and private roots in that folder; a test does not open the person's data folder. Evidence: `src-tauri/src/workspace/mod.rs::test_core`

## Test environment

### Rules
- R1. Point `CONNECT_ECHO_PLUGINS_DIR` at an echo-plugins checkout to run `tests/echo_plugins.rs` for real; when the folder is missing, its tests print `skipped:` and pass. Evidence: `src-tauri/tests/echo_plugins.rs::CONNECT_ECHO_PLUGINS_DIR`
- R1a. Point `CONNECT_CODEMIE_PLUGINS_DIR` at a codemie-connect-plugins checkout to run `tests/codemie_plugins.rs` (Meeting Recorder installed from it turns `recording` on); when it is unset, it prints `skipped:` and passes. Evidence: `src-tauri/tests/codemie_plugins.rs::meeting_recorder_turns_recording_on`
- R2. Point `CONNECT_PRIVATE_MARKETPLACE_DIR` at any external marketplace checkout to run `tests/private_marketplace.rs` (optional `CONNECT_PRIVATE_MARKETPLACE_ENV` loads a `KEY=value` fake-CLI environment file for `status`/`check` script runs; optional `CONNECT_PRIVATE_MARKETPLACE_KNOWN` lists `plugin:widget` refusals from known upstream plugin bugs); when `CONNECT_PRIVATE_MARKETPLACE_DIR` is unset, it prints `skipped:` and passes. Evidence: `src-tauri/tests/private_marketplace.rs::private_marketplace_plugins_install_load_tick_and_check`

---

## Milestone 2 test patterns

**Live `#[ignore]` tests.** `src-tauri/src/ai/runner.rs` has real one-word Claude prompts (`live_native_isolated_run`, `live_codemie_isolated_run`) that need a signed-in Claude and are never part of `cargo test`. Run them by hand: `cd src-tauri && cargo test live_ -- --ignored`. Nothing else in the suite spends tokens or touches the network.

**Live analytics tests.** `src-tauri/src/workspace/analytics/live_tests.rs` has seven `#[ignore]` `live_*` tests that run Connect's real analytics backend (a `Core` with the real `CodemieCli`) against the `codemie` on `PATH` and this Mac's own agent logs: a first open of 91 UTC days, numbers and a trace against direct CLI calls, a terminal launch, Connect's own runs, a stop and restart, and an old CLI (`live_old_cli_shows_needs_cli`, which takes the `codemie` in `~/.npm-global/bin`). They start no Claude and spend no tokens, but a first open takes minutes and up to 6 GB per CLI call. Put a CLI build that has `analytics view` first on `PATH` and run them one at a time: `cd src-tauri && PATH=<folder of that codemie>:$PATH cargo test analytics::live_tests -- --ignored --nocapture --test-threads=1` (or name one test; `cargo test live_ -- --ignored` runs them along with the Claude ones). They print counts, sums and session ids only; the shared first open stays in `$TMPDIR/connect-analytics-live/`, a copy of this Mac's sessions: delete it when done.

**Real Echo plugins (`src-tauri/tests/echo_plugins.rs`).** The published plugins are never copied into this repo. The tests read them from `CONNECT_ECHO_PLUGINS_DIR` (a marketplace folder or its `plugins/`; default `$HOME/AI/projects/other/echo-plugins/plugins`), and skip with a message when it is missing. The conformance tests install the four plugins into a temp data root and load them in the real host with the real services over a real `Core`; only things outside Connect are faked (Claude by `FakeRunner`, whose `on_run` hook edits the folder a run was given; the folder and file pickers by `Picked`; web pages by `HttpClient::canned`). Knowledge has a test per flow (reads; writes with git history and picked files; Claude in the vault and in a copy; a web page; Connect's meetings into a vault) and `knowledge_full_flow_in_connect`, which chains them. `testing::signed_in`, `testing::saved_meeting` and `testing::minutes_written` give a test core a Microsoft account, a meeting with saved notes and the event a notes run sends. `my_vault_reads_in_connect` is `#[ignore]`: it runs Knowledge over a copy of a real vault the developer names (`KN_MY_VAULT=<copy> cargo test --test echo_plugins my_vault -- --ignored --nocapture`) and prints counts and timings only.

**Echo's contract.** `src-tauri/src/plugins/services/contract_tests.rs` runs each regex the plugin matches errors by in QuickJS against Connect's real message, and compares each answer's keys and types with what echo-plugins' `tests/helpers/fake-ctx.mjs` gives (`testing::shape`, or `has_shape` where Connect's answer says more). A new member or a changed message gets its case there.

**CodeMie for plugins.** `src-tauri/src/plugins/services/codemie/testing.rs` has a small CodeMie server on this computer with invented people (`Server::codemie_with`, `Answer`); `signed_in(&server, "mira")` gives an `Env` with that account and the plugin `codemie`, which has every part of the grant, so no test reaches a real server or the user's sign-in. `testing::call` is a call from the plugin's page, `env.call_async(id, "codemie.call", json!([op, args]))` one from its host half. Put `MARK` in every field of an answer that a plugin must not get. The servers listen on loopback: run these tests outside the sandbox. In the window, `ui/test/plugin-codemie*.test.mjs` open the dialogs over `mini-dom.mjs` with the facts of `codemie-dialog-facts.mjs`; compare elements with `sameElement` from `mini-dom.mjs`, never with `assert.equal`, which prints both whole documents when it fails and can take all memory.

**`test-support` feature.** `app_lib::testing` (`FakeRunner` for Claude, `FakeGh`, an offline HTTP client that records requests, a folder picker, `Core`) exists only with `--features test-support`. The crate lists itself as a dev-dependency with that feature, so `cargo test` has it and the app build never does. Integration tests use it; unit tests use `#[cfg(test)]` helpers (`plugins::testkit`, `ai::fake`).

**Smoke modes** (debug builds, run the real native app; the isolation smoke needs `CODEMIE_WORKSPACE_TEST_DIR=$(mktemp -d)/workspace`, the marketplace smoke makes its own temp data root, so the user's data is never touched; the status smoke opens the user's own data folder unless `CODEMIE_WORKSPACE_TEST_DIR` is set; each writes a JSON report in `$TMPDIR` and quits with an exit code).

| Mode | What it proves |
|---|---|
| `CODEMIE_PLUGIN_SMOKE=isolation ./target/debug/app` | In a real sandboxed `connect-plugin://` frame, `__TAURI__` and `__TAURI_INTERNALS__` are absent, `fetch('ipc://…')` fails, `parent.document` throws, its policy refuses media, objects and another plugin's files, and nothing the frame or a frame inside it tries reaches a listener on this computer, while the same from the main window does. Report: `connect-plugin-isolation.json`. Run it after any change to the frame, CSP, scheme, `frame_network.rs`, `frame_webview2.*` or caller checks; CI runs it in the apps it built, for macOS and for Windows. On Windows nothing arrives from the main window either, and no link may start another program; run it there by `scripts\plugin-frames-windows.ps1`, which leaves out one barrier at a time (`CODEMIE_PLUGIN_SMOKE_WITHOUT`, debug builds) to show that the listener hears and the smoke notices |
| `CODEMIE_PLUGIN_SMOKE=<marketplace folder>` | Installs every plugin the marketplace offers into a fresh temp data root (agreeing to sheets by hash, only in this mode), loads them, opens each page and Settings section, then tells every frame a meeting's page shows (`SMOKE_CALL`) so their `call.*` slots draw, and reports what loaded and why the rest did not. Pass fake CLI variables (`CODEMIE_BIN`, state/log paths) in the launch environment when testing plugins whose package scripts talk to an external CLI. Report: `connect-plugin-smoke.json`. Exit 0 pass, 1 fail, 2 window never reported, 3 cannot run. Telegram is an expected, named failure. On Windows it opens each view in both themes, keeps a picture of each in the folder `CODEMIE_PLUGIN_SMOKE_PICTURES` and presses real keys in a page (`ui/plugins/windows-smoke.js`); `scripts\plugin-pages-windows.ps1` runs it with the test plugins of `ui/test/fixtures/plugins` |
| `CODEMIE_STATUS_SMOKE=status` | The real app boots as the user's own launch does (their data folder unless `CODEMIE_WORKSPACE_TEST_DIR` is set), waits for the workspace, the first sync and the plugin manager, and reports the version, Claude profiles and routes, the data folder, plugins, workspace counts, what needs attention and whether the CodeMie setup sheet would open. Report: `connect-status-smoke.json`, statuses, counts, lengths, timings and ids only (e-mail addresses `<redacted>`, the home folder `~`, no message, draft or summary text). Exit 0 pass, 1 fail, 2 nothing reported in time, 3 cannot run (also beside a running Connect) |
| `CODEMIE_STATUS_SMOKE=live` | The status report, then one AI draft (discarded), one thread summary (removed) and one Morning brief run (an automation it made is deleted) through the UI's workspace ops; fails on any send op or a change in outgoing actions. Runs Claude three times: only with the owner's approval |
| `CODEMIE_STATUS_SMOKE=move:<folder>`, `=default` | On a test data root only (refused without `CODEMIE_WORKSPACE_TEST_DIR`): the data-folder check and move into `<folder>`, or "Use the default folder", without the restart; a `status` run after each shows the rows the next start opens |
| `CODEMIE_SMOKE=1`, `CODEMIE_PROBE_SMOKE=1` | The installer renderer and PTY wiring, and a detection-only probe (existing) |

The status checks for Claude (`ai_status`, `ai_usage`) are read-only by construction: they list profiles and read this month's usage, never send a prompt. Only `ai_test`, which the user starts, runs Claude.

**Connect's terminal (`src-tauri/src/commands/terminal.rs`).** Its tests open real PTYs and run small system programs (`/bin/cat`, `/bin/pwd`, `/bin/sleep`, `/bin/sh -c`), never `claude`: typing reaches the program, output is kept and offset, starting again adds the resume words, closing ends the process, a missing program ends with 127, and the session starts from a clean environment with nothing the login shell prints. A sandbox that forbids `openpty` fails them with "Operation not permitted". The dock's logic without a DOM is `ui/test/terminal-model.test.mjs`.

**Contract fixtures.** The JSON in `ui/test/fixtures/contract/` is written by Rust tests and read by UI tests and the browser mock, so the mock cannot drift from the real responses. After changing a response or record shape run `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`, then commit the JSON; without the variable the tests fail when the files are stale. Sets: `changes-since.json` (`workspace::changes::tests::contract_fixture_changes_since`: a snapshot, the delta after a task save and delete, a meeting change, a queued job and a new mail in a Waiting conversation, and the snapshot after; `ui/test/changes.test.mjs` applies it; what varies per run is pinned), `ai-*`, `draft-*`, `summary`, `job-ai-draft-*`, `job-ai-summarize-*`, `automation*`, `location-*`, `check-*`, `plugins-*`, `codemie-*` (`codemie-dialogs.json`: what every dialog of `ctx.codemie` is asked to say, `<kind>` and other forms as `<kind>:<form>`; `services/codemie/contract.rs` fails for a kind of `ui/plugins/codemie-facts.js` without an entry; `codemie-skill-file.json`: a skill's file beside the user's copy, with two folders and with one), `meeting-*`, `note-templates`, `glossary-parse`, `analytics-*` (`analytics::tests::contract_fixtures_match_the_real_analytics`, `analytics::app_tests::contract_fixture_analytics_app`), `task-*` (`task-records.json`: task bodies as `task_save` stores them; `task-delete.json`: the `task_delete` answer Undo saves back), `today-layout` (`today-layout.json`: a workspace's `layout`, `widgetWidths` and `today` after `layout_save`, written by `contract_fixtures_match_the_today_layout` in `workspace/today.rs`; `today-grid.test.mjs` checks that `todayOf` reads it back).

**Meetings and tasks fixtures.** `contract_fixtures_match_the_real_meetings` writes `meeting-records.json` (records pending, available, downloaded, blocked, none, ready, failed, and ready after a failed Download again: `saveError` beside the notes), `meeting-transcript.json` and `meeting-files.json` (`meeting_read` answers); `contract_fixtures_match_the_real_meeting_notes` writes `meeting-notes-job.json` (a running `meeting_notes` job with `step`/`steps`), `meeting-ready.json` (two documents), `note-templates.json` (the snapshot's `noteTemplates`), `meeting-rules-cases.json` (settings, templates, rules and cases with the expected template, reason and automatic notes) and `glossary-parse.json` (the example glossary and tag list with native's parse, and `tagEdges`: tag lines whose blanks differ between Rust and JavaScript, a byte order mark among them); `contract_fixtures_match_the_real_tasks` writes `task-records.json` and `task-delete.json`. `withMeetings` / `withTasks` in `workspace-fixture.mjs` build the UI fixture from them, and the browser mock answers every meeting, template, rule, glossary and task operation in their shapes (refusals with `field`). **Parity tests** keep the JS mirrors of native logic honest: `meetings-model.test.mjs` checks `resolveTemplate` against every case in `meeting-rules-cases.json` and `parseGlossary` / `parseTags` against `glossary-parse.json`; `settings-meetings.test.mjs` checks the folder-name preview against folder.rs's rules (Unicode letters kept, cut at 60, `meeting` when empty) and that Restore the example writes native's example texts.

**Pure-module rule.** `ui/workspace/app.js` touches `document` at import, so it cannot be loaded by `node:test`. Logic that needs a test lives in pure modules (`draft-state.js`, `summary-state.js`, `settings-ai.js`, `settings-storage.js`, `data-location-flow.js`, `automations-controller.js`, `settings-plugins.js`, `today-plugins.js`, `tasks-model.js`, `tasks-controller.js`, `meetings-model.js`, `meetings-controller.js`, `meetings-settings-controller.js`, `settings-meetings-editors.js`, `markdown.js`, `view-*.js`, `calendar-model.js`, `selectors.js`, `today-grid.js`, `today-edit-view.js`, `today-controller.js`, `dock-model.js`, `dock-view.js`, `dock-controller.js`, `settings-layout.js`, `press.js`, `morph.js`) that take state and return values or HTML; `app.js` only wires them to the DOM. The controllers' `attach*` functions and `press.js` take the document (or the press's event) as an argument, so their tests pass a fake one.

**Browser E2E.** `PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core node ui/test/browser/workspace-e2e.mjs` (screenshots in `output/playwright/workspace-e2e/`; binds loopback, so run it outside the sandbox). It drives the real `ui/` against a mocked native bridge in both themes at 1000/1440/1680 px: Today, Calendar, Inbox with AI drafts and summaries, Settings (Claude, Storage, Plugins), automations, and the plugin frames. `ui/test/browser/plugins-checks.mjs` holds its plugin checks, `meetings-checks.mjs` the Meetings page, calendar badges and Today card, `meetings-settings-checks.mjs` Settings › Meetings, `analytics-checks.mjs` the Analytics page (A1–A10, the `analytics_*` operations answered from the `analytics-*.json` contract fixtures and a fetch acted out with `workspace:analytics` events), `updates-checks.mjs` the updates (Inbox → Decisions, the bell, Settings → Updates, What's new, the install's progress and refusals; `updates_status` answered from `updates-status.json`, the download acted out with `__updateProgress`, `__updateWaiting` and `__updateFail`), and `layout-checks.mjs` the flexible layout's scenarios E1–E8 (Today moved and resized by pen, mouse, touch and keys, Customize, saved and older layouts, the lock, page sections, the folding and shrinking menus; screenshots `layout-*`), each with no horizontal overflow at each width; `WORKSPACE_E2E_ONLY=plugins|meetings|meetings-settings|layout|analytics|updates` runs one set alone. `open({ workspace })` merges fields into the active workspace before the page loads (a saved `today`, or an older `layout` and `widgetWidths`); the mock records `layout_save` (and other writes) in `window.__bridgeCalls`, which a check set reads through its `calls(page, op)`, and keeps the workspaces in sessionStorage, so a `page.reload()` opens what was saved. It proves UI behaviour only, not native storage, Graph or Claude.

**CodeMie plugin end to end.** `CONNECT_CODEMIE_PLUGINS_DIR=<codemie-connect-plugins checkout> PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core node ui/test/browser/codemie-e2e.mjs` runs the plugin's real files in Connect's real window code and frame shim. What the window asks of plugins goes to `src-tauri/tests/codemie_e2e.rs`: the real plugin manager, plugin host and CodeMie service with a temporary home and data folder, on loopback behind a random token, ended when the run's pipe to it closes. The rest of Connect gets small fixed answers. The CodeMie it signs in to is `codemie-fake-server.mjs`: three invented people (a member, a project admin, an administrator), chats, skills and reports; `control` breaks connections, holds answers, ends sessions and turns features off, and words in a message choose the answer (`two tools`, `slow`, `long`, `break`). The run builds the test with `cargo test`; `CODEMIE_E2E_HARNESS=<path of the built codemie_e2e-… program>` starts that one instead. `CODEMIE_E2E_ONLY=<words of a scene's name>` runs the sign-in and those scenes. It fails on any console error, on a request of the frame for anything but its own files, on a cookie, a token or an address of the server's API in what the window received or the log holds, and when the first page (300 ms), a long chat opened for the first time (300 ms), 60 turns the page has (100 ms) or a task while a 50 KB answer arrives (50 ms) take longer. It also prints the memory of the native half; pictures and the log go to `output/playwright/codemie-e2e/`. Without `CONNECT_CODEMIE_PLUGINS_DIR` it prints `skipped:`. It binds loopback: run it outside the sandbox. It doesn't open Connect's own windows, so links, the real folder picker and `connect-plugin://` in WebKit stay for a check by hand.

**Meeting recording.** The recorder's tests run on fakes and never touch a device, Teams or the models: `recording/detect/fake.rs::FakeDetector` (calls start and end on cue), `recording/capture/fake.rs::Fake` (sources that hand out generated audio; `until` waits for a condition, 10 s at most), `recording/teams_ui/fake.rs` (`FakeUi`, `FakeClock`: the call window's people, mute and speakers), `recording/speech/mod.rs::fake` (`FakeEngine`, `FakeDiarizer`; `finish::testkit` writes parts and scripts utterances), `recording/setup.rs::fake::FakeSystem` (permissions) and `recording/mod.rs::FakeSink` (the `Core` side: settings, events, `active`). The `#[ignore]` tests are run by hand only:

| Test | Needs | Run |
|---|---|---|
| `speech::nemo::real_model_transcribes_fixture`, `finish::real_model_final_pass` | the speech libraries (`scripts/stage-speech.sh`), both GGUF models, a fixture folder with `mic.wav`, `remote.wav`, `ref_mic.txt`, `ref_remote.txt` | `CODEMIE_SPEECH_LIB_DIR=<repo>/assets/macos/speech SPEECH_TEST_MODELS=<models dir> SPEECH_TEST_FIXTURE=<fixture dir> cargo test real_model_ -- --ignored --nocapture` |
| `speech::aec::three_hour_call_stays_within_a_few_blocks_of_memory` | a release build (about 70 min in debug) | `cargo test --release --lib three_hour_call -- --ignored --nocapture` |
| `recording::perf_tests::rec_perf_idle_detection`, `rec_perf_without_live`, `rec_perf_with_live` (spec §13's budgets: CPU and peak memory, macOS and Windows; a number that isn't read prints `-`, never a verdict; fake engine unless the two speech variables are set; `SPEECH_TEST_FIXTURE` looped as the call, written to WAVs and fed from disk so the peak memory is Connect's, `REC_PERF_MIC=mic_speakers.wav` for a speakers call, `REC_PERF_MINUTES`, default 10; `[mem]` lines give the memory at each model load). The names avoid `live_`, so `cargo test live_` doesn't run them | a release build; the real engine also needs the libraries and models above. The test puts the libraries where a release build looks: a `target/release/Frameworks` link on macOS, a copy of `assets\windows\speech` (with `cpu\`) as `target\release\deps\speech\` on Windows | `cargo test --release --lib rec_perf -- --ignored --nocapture --test-threads=1` (`--exact recording::perf_tests::rec_perf_with_live` alone for its own peak memory) |
| `detect::macos::probe_teams_mic_on_this_mac`, `teams_ui::macos::probe_teams_window_on_this_mac` | Teams on this Mac (Accessibility for the second; it never prompts) | `cargo test recording::detect::macos -- --ignored --nocapture` (or `recording::teams_ui::macos`) |

Name the test you run: never `cargo test live_ -- --ignored`, which also starts the live Claude and analytics tests. The model download tests (`speech::models`) serve on loopback, so run them outside the sandbox. The recording browser checks run alone with `RECORDING_ONLY=1 WORKSPACE_E2E_ONLY=meetings PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs` (`ui/test/browser/meetings-checks.mjs`). `PLAYWRIGHT_CORE` must be a playwright-core whose version expects the Chromium build installed in `~/Library/Caches/ms-playwright/` (`chromium-<build>`); another version fails at launch with "Executable doesn't exist".

---

## What Is Not Tested Automatically

The genuine install operations (the first-launch runtime download in `ensure_runtime`, `codemie setup`, the `~/.zprofile` edits of `persist_to_zprofile`) and network actions (`proxy connect`, analytics) are not run by `npm test` or `cargo test`. Verify them by hand in the app. Smoke modes (`CODEMIE_SMOKE=1`, `CODEMIE_PROBE_SMOKE=1`) provide a non-destructive integration check for the renderer and PTY wiring — see the Smoke modes table above.

## Examples

### A controller harness over fakes

Source: `ui/test/tasks-controller.test.mjs::harness`

```js
function harness({ answers = {}, snapshot = withTasks(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW) } = {}) {
  const calls = { mutate: [], render: 0, toasts: [], modals: [], meetings: [], focus: [] };
  const state = { route: 'tasks', tasks: newTasksView() };
  const ctl = createTasksController({
    state,
    snap: () => snapshot,
    mutate: async (op, data) => {
      calls.mutate.push([op, data]);
      const stored = snapshot.records.find(r => r.kind === 'commitment' && r.id === data.id);
      if (op === 'task_save' && stored) {
        const { log, ...fields } = data;
        Object.assign(stored.data, fields, fields.status ? { done: fields.status === 'done' } : {});
      }
      if (op === 'task_delete') snapshot.records = snapshot.records.filter(r => r !== stored);
      return typeof answers[op] === 'function' ? answers[op](data) : answers[op] ?? { id: data.id || 'task-new' };
    },
    render: async () => { calls.render++; },
    openModal: options => { calls.modals.push(options); return { querySelector: () => null }; },
    confirmModal: options => { calls.modals.push(options); },
    toast: (message, tone, action) => calls.toasts.push({ message, tone, action }),
```

### Checking a contract fixture

Source: `src-tauri/src/plugins/testkit.rs::contract_fixture`

```rust
pub fn contract_fixture(name: &str, value: &Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/test/fixtures/contract");
    let text = serde_json::to_string_pretty(value).unwrap() + "\n";
    let path = dir.join(name);
    if std::env::var("UPDATE_CONTRACT_FIXTURES").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, &text).unwrap();
    } else {
        let saved = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            saved, text,
            "{name} is stale: run UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures"
        );
    }
}
```

## Common pitfalls

| Symptom | Cause | Fix | Evidence |
|---|---|---|---|
| `cargo test` fails with `<name> is stale: run UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` | a native response or record shape changed | regenerate the fixtures and commit the JSON with the change | `src-tauri/src/plugins/testkit.rs::contract_fixture` |
| A test that imports `app.js` fails under `node:test` | `app.js` reads `window` and `document` at import | move the logic into a pure module and test that | `ui/workspace/app.js::rawInvoke` |
| `tests/echo_plugins.rs` passes but tested nothing | the plugins folder is missing, so each test prints `skipped:` and returns | set `CONNECT_ECHO_PLUGINS_DIR` | `src-tauri/tests/echo_plugins.rs::CONNECT_ECHO_PLUGINS_DIR` |
| The browser run fails at start inside the agent sandbox | it serves `ui/` on a loopback port | run it outside the sandbox with `PLAYWRIGHT_CORE` set | `ui/test/browser/workspace-e2e.mjs::WORKSPACE_E2E_ONLY` |

## Quick reference

| Task | Do | Where |
|---|---|---|
| Run one JS test file | `node --test ui/test/<name>.test.mjs` | `package.json::test` |
| Run one Rust test | `cd src-tauri && cargo test <name>` | `Makefile::test-rust` |
| Regenerate contract fixtures | `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`, commit the JSON | `src-tauri/src/plugins/testkit.rs::contract_fixture` |
| Run the live Claude tests | `cd src-tauri && cargo test live_ -- --ignored` (spends tokens) | `src-tauri/src/ai/runner.rs::live_native_isolated_run` |
| Run one browser check set | `WORKSPACE_E2E_ONLY=meetings PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs` (`analytics` for the Analytics page) | `ui/test/browser/workspace-e2e.mjs::WORKSPACE_E2E_ONLY` |
| Run the CodeMie plugin end to end | `CONNECT_CODEMIE_PLUGINS_DIR=… PLAYWRIGHT_CORE=… node ui/test/browser/codemie-e2e.mjs` (`CODEMIE_E2E_ONLY=skill` for some scenes) | `src-tauri/tests/codemie_e2e.rs::codemie_e2e` |
| Run the real-model recording tests | `cd src-tauri && CODEMIE_SPEECH_LIB_DIR=… SPEECH_TEST_MODELS=… SPEECH_TEST_FIXTURE=… cargo test real_model_ -- --ignored --nocapture` | `src-tauri/src/recording/finish.rs::real_model_final_pass` |
| Run the recording browser checks | `RECORDING_ONLY=1 WORKSPACE_E2E_ONLY=meetings PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs` | `ui/test/browser/meetings-checks.mjs::recordingChecks` |
| Run the live analytics tests | `cd src-tauri && PATH=<folder of a codemie with analytics view>:$PATH cargo test analytics::live_tests -- --ignored --nocapture --test-threads=1` | `src-tauri/src/workspace/analytics/live_tests.rs` |