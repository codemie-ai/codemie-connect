# Windows parity for `workspace-app`: implementation plan

**Goal:** Make the `workspace-app` branch work fully on Windows 10/11 x64, at the same level as on macOS, and keep it that way with Windows quality gates in CI.

**Source:** A full test pass on Windows Server 2025 (10.0.26100, WebView2 158, Rust 1.100.1 MSVC, Node 24.13) on 2026-11-30, at `workspace-app` @ `1969384`. It combined three things:
- the quality gates;
- a run of the real debug app (CDP-driven, on a throw-away `CODEMIE_WORKSPACE_TEST_DIR`);
- a static audit of every Windows code path.

**Tech stack:** Rust (Tauri v2, windows-sys, portable-pty, tokio), vanilla ES modules, node:test.

---

## 1. Test report (what was run, what happened)

### Quality gates on Windows

| Gate | Result | Notes |
|---|---|---|
| `cargo fmt --check` | ✅ pass | |
| `cargo clippy --all-targets -- -D warnings` | ❌ 13 errors | Dead code that only macOS uses: `ai/stream.rs` (StreamParser and others), `terminal_launch.rs` `command_script`/`session_script`, `storage/commands.rs` `reveal_command`. Unused `mut` at `storage/migrate.rs:598` and `workspace/paths.rs:44`. CI runs clippy on macOS only. |
| `cargo test` (lib) | ❌ does not compile (16 errors) | Unix-only test helpers without a `cfg(unix)` gate: `std::os::unix`, `Permissions::from_mode`, `libc::kill/getpgid`. Found in `workspace/analytics/{cli.rs:530-673, tests.rs:493, app_tests.rs:325, live_tests.rs}`, `workspace/meetings/{glossary.rs:454-467, notes_tests.rs:1466-1502}`. **No Rust unit test runs on Windows.** |
| `cargo test --test bundle_resources` | ❌ 1 of 3 fail | `windows_bundle_ships_only_the_shims_and_the_runtime_key` (a `cfg(windows)` test) rejects `bin/proxy-daemon.cmd`, which CLI 0.16.3 added. The test was never run. |
| `npm test` | ❌ 1132 pass / 10 fail / 1 skip | All 10 failures are test portability. 6 macOS shim tests have no `skip` on win32 (symlinks are checked out as text, `symlinkSync` EPERM). 2 `settings-menu` tests hard-code `⌘` while `platform.js` renders `Ctrl+` on Windows. 2 `generate-release-manifest` tests fake `gh` with a `#!/bin/sh` file. |
| `build-installer.ps1` | ⚠️ | It calls `npx tauri build`, but `@tauri-apps/cli` is not a repo dependency (CI installs it globally), so a fresh checkout resolves the unrelated npm package `tauri`. The release build `npx @tauri-apps/cli@2.12.2 build --bundles nsis` ran out of disk on the test machine ("no space on device" with about 6 GB of `target/` on a 70 GB C:). **The NSIS installer was not verified here**; that is part of Task 1.5's CI job. |

### Real app on Windows (debug build, isolated data folder)

| Area | Result |
|---|---|
| Boot, workspace open, SQLite, storage status | ✅ `CODEMIE_STATUS_SMOKE=status` passes. The workspace opens, storage is ready, plugins settle, the window boots. |
| All 7 pages and 21 Settings tabs | ✅ Render with no JS exceptions and no horizontal overflow. Fonts, theme and layout are fine. |
| Tasks: create (Unicode), open drawer, mark done | ✅ |
| Show in File Explorer (data folder) | ✅ Opens Explorer with the folder selected. |
| Meetings folder default | ✅ `C:\Users\<you>\CodeMie Connect\Meetings` |
| Notifications: Allow, then Send test | ✅ The job succeeds ("OS submission requested"). The toast itself was not visually verified. |
| Close with "keep running" on (real WM_CLOSE) | ✅ The window hides and the process stays alive. |
| Second launch (single instance) | ✅ Hands off, exits 0, and the hidden window comes back. ⚠️ The second process creates a WebView2 first. With different WebView2 args it panics (exit 101, `0x8007139F`), because the plugin is registered inside `setup()` after the config window exists. |
| Claude: Settings → Claude → Test on a READY CodeMie profile | ❌ "Claude runs are not supported on Windows yet." The profile still says **Ready**, and the failed attempt counts as "1 run" in This month. |
| Global CodeMie CLI broken (`%APPDATA%\npm\codemie.cmd` points at a missing `bin\codemie.js`) | ❌ The app logs "Existing CodeMie CLI detected on PATH — using it instead of installing the bundled CLI". It never installs its own copy. Overview shows **"CodeMie CLI · 24.13.0"** (Node's version, parsed from the crash). The setup sheet shows "CodeMie 24.13.0 ready (your copy)". Health shows "CodeMie reported no checks" with 4 FAILED commands. Coding agents shows "could not list the agents. This usually clears up on its own". Analytics says the CLI "on this Mac" is too old. No repair action anywhere. |
| Setup sheet: Install agent | ⚠️ Fails clearly ("Claude Code was not installed — Cannot find module …"), but only offers Try again. |
| Plugins | ❌ Settings → Plugins offers marketplaces and installs, but frames are refused on Windows (`PLUGIN_FRAMES_SUPPORTED = cfg!(target_os = "macos")`). No notice is shown up front. |
| Wording | ⚠️ "Not on this Mac", "Show in Finder", "macOS Focus and Do Not Disturb", "Check Notification Center", "Keep running in the menu bar", "The macOS system proxy settings aren't used", "on this Mac" in about 40 places. |

### Not tested here, needs a manual pass (§6)
- Microsoft 365 sign-in and Graph sync. Needs a real account; the Windows code path uses reqwest and DPAPI.
- First launch with no global CLI. It downloads Node and the CLI into `%LOCALAPPDATA%\CodeMie\runtime` and writes `HKCU\Environment\PATH`. It was not run, so the user's PATH stayed untouched.
- Analytics and agent installs with a working CLI. Release-build console flashes. The signed installer and SmartScreen.

---

## 2. Global constraints

- Branch off `workspace-app`; PRs target `workspace-app` (`.ai-run/guides/project.md`). Conventional Commits.
- No behaviour change on macOS. Every new Windows branch sits behind `#[cfg(windows)]` or `IS_WINDOWS`. Shared logic stays shared.
- Each task adds or updates tests that **run on Windows** and lands green on the new Windows CI job (Task 1.5).
- Contract fixtures: after any response-shape change, run `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture` and commit the JSON.
- Never put user data into PATH or the registry from tests. Tests use temp dirs and injected env, the way `handshake::cli_exists_in` does.

## Review focus

- The broken-CLI fallback (Task 2.1) must never shadow a **working** user CLI. EPMCDME-15304 and 15257 regressions are the risk.
- The Windows Claude runner (Task 2.2) must kill the whole process tree on cancel or quit and pass no secret on the command line.
- Plugin isolation on WebView2 (Task 2.3) is security-sensitive: ruling R30, invoke-key injection into subframes.

---

## Phase 1: Make the gates honest on Windows (done on branch `ci/windows-quality-gates`)

**Result on Windows (2026-11-30):**
- `cargo fmt --check` passes, and so does `cargo clippy -- -D warnings`.
- `cargo test`: the lib has 775 passed, 0 failed, 9 ignored. Eight of those are ignored on Windows with a reason, and one was already ignored. `bundle_resources` passes 3 of 3, and `echo_plugins` passes 15.
- `npm test`: 1135 passed, 0 failed, 8 skipped. Seven are POSIX-only and one was already skipped.
- No contract fixture changes.
- The rebuilt app passes `CODEMIE_STATUS_SMOKE=status`.
- **Not run yet:** macOS (the changes there are test-only, behind `cfg!(windows)` branches, plus the shared `pin_paths` and memory-bomb tweaks) and the new Windows CI job itself.

Phase 1 found two problems beyond the test report:
- **Rust test executables couldn't start on Windows** (`STATUS_ENTRYPOINT_NOT_FOUND`). tauri-build embeds the Common Controls v6 manifest in the app only. `build.rs` now has the linker embed tauri-build's default manifest in every Windows MSVC executable (`src-tauri/windows-app-manifest.xml`). `mt.exe` confirms it is in `app.exe` and in the test binary.
- **Moving the data folder always failed on Windows** ("Connect couldn't save the copy of your workspace: Access is denied"). `storage::folders::flush` reopened the copied database read-only, and `FlushFileBuffers` needs write access. It now opens the file for writing on Windows. This was found by the migrate and old-copy tests.

### Task 1.1: Gate the Unix-only test helpers ✅
- [x] `analytics/cli.rs` tests (fake `#!/bin/sh` CLIs and signals) and `analytics/live_tests.rs` are `cfg(all(test, unix))`. Their Windows twins come with the Job Object work (Task 3.3).
- [x] `analytics/tests.rs` `view_reads_the_cli_output_from_a_file_not_stdout` has a `.cmd` twin on Windows.
- [x] Only the mode-bit parts of the glossary and notes "unreadable" tests are `cfg(unix)`; the rest runs on Windows. The symlinked-folder analytics test is `cfg(unix)`.
- [x] Path-shaped test assumptions use platform paths or `Path` comparison: logger, status smoke, marketplace local folder, location pointer, meeting settings, skill path, `"` in folder names, Git's `sh.exe`.
- [x] Folder times are set through a handle with backup semantics (`registry.rs` and `migrate.rs` test helpers).
- [x] The credential file the tests expect comes from `credentials::stored_path`. On Windows it is DPAPI `{cid}.credential` in the private root.
- [x] `plugins::testkit::pin_paths` replaces temp folders in JSON values, not in serialized text. On Windows that also turns the rest of the path to `/`, so the meeting and data-location fixtures match the macOS ones.
- [x] The plugin memory bomb allocates `Float64Array`s, so it reaches the 64 MB limit before the 0.3 s slice on slower machines.
- [x] `plugins/services/store.rs` `ensure_dirs` joins path components with `/`. This is the store bug from Task 2.3, now fixed.
- [x] Ignored on Windows, with reasons:
  - The three free-space tests (Task 3.6), plus the `check-tight.json` comparison.
  - The file-identity test (Task 4.3).
  - Four tests that delete or rename a folder SQLite holds open, which Windows refuses.

### Task 1.2: Windows clippy clean ✅
- [x] Items used only by the Unix Claude runner (`ai/stream.rs`, `ai/command.rs`) carry `cfg_attr(not(unix), allow(dead_code))`; **remove them in Task 2.2**. `terminal_launch.rs` scripts and `storage/commands.rs::reveal_command` carry `cfg_attr(not(target_os = "macos"), allow(dead_code))`.
- [x] `allow(unused_mut)` off Unix for the two `DirBuilder`s whose mode is set on Unix only.
- Note: CI lints `cargo clippy -- -D warnings`, without `--all-targets`, the same as the macOS job. Test code still has a few unused-variable warnings on Windows.

### Task 1.3: JS tests portable ✅
- [x] macOS shim: execution tests skip on Windows. The resources test accepts a symlink checked out as text (`core.symlinks=false`).
- [x] settings-menu: the expected shortcut is built from `platform.js`, so Windows checks `Ctrl+\` and `Ctrl+Shift+\`.
- [x] Generate-release-manifest CLI tests skip on Windows: they fake `gh` with a POSIX script, and the script runs only in the ubuntu release workflow. The pure `buildManifest` tests still run.

### Task 1.4: Bundle-resources test follows the CLI's bins ✅
- [x] Expects exactly a `bin/<name>.cmd` per bin in `assets/codemie-cli/package-lock.json` plus `bin/runtime-key`, so `proxy-daemon.cmd` passes.

### Task 1.5: Windows CI job and a build script that works on a fresh checkout ✅ (not yet run in CI)
- [x] `ci.yaml` job `Lint & Tests (Windows)` on `windows-latest`: write runtime-key, cache, clippy, `npm test`, `cargo test`, `build-installer.ps1` (NSIS and its assertions), then upload the unsigned installer (3 days).
- [x] `build-installer.ps1` calls `npx --yes @tauri-apps/cli@2.12.2`, the version CI pins.
- [ ] Optional: `CODEMIE_STATUS_SMOKE=status` on the Windows runner with `CODEMIE_WORKSPACE_TEST_DIR`.

---

## Phase 2: Blockers (core features unusable on Windows)

### Task 2.1: A broken global CLI must not block CodeMie (observed)
**Files:** `src-tauri/src/commands/handshake.rs:24-75`, `src-tauri/src/lib.rs:67-71`, `ui/workspace/codemie/service.js:184-188`, `ui/workspace/codemie/{model.js, view-overview.js, view-health*.js, view-sheet.js, controller.js}`

**Problem:** `find_working_global_codemie` only checks that the file exists ("version unknown — we never run the CLI"), although the comment in `lib.rs:67-69` says "Only a passing --version counts". A dangling npm shim therefore wins. Everything downstream then fails, and the UI shows Node's version as the CLI's.
**Done on branch `fix/windows-broken-global-cli`, and tested end to end in the real app on Windows** against a real broken install: an `npm link` junction to a checkout that no longer had `bin\codemie.js`.
- The app logs "A CodeMie CLI on PATH can't start (its script is missing) — using Connect's own copy instead" and runs Connect's own runtime.
- `codemie --version` gives 0.16.3, then 0.17.3 after the background update.
- Overview shows "CodeMie CLI · 0.17.3".
- `list`, `proxy status`, `update --check` and `doctor` complete.
- `codemie-claude` resolves to Connect's launcher.
- [x] Windows: an npm `.cmd` shim counts only while the script it runs (`"%dp0%\…js"` or `"%~dp0\…js"`) exists (`handshake::npm_shim_script_exists`). macOS already fails `exists()` on a dangling symlink.
- [x] A broken global CLI leaves `existing_cli_detected = false`, so Connect's runtime is used and installed if missing. The log says so.
- [x] `service.js`: `readVersion()` takes a version only from a run that exited 0. Neither it nor `checkCli()` takes the `Node.js vX` line of a crash.
- [x] **Found during the end-to-end test:** on Windows `check_profile_status` ran `codemie profile status` without `< NUL`. When the profile needed signing in again, the CLI spun forever, and with it CodeMie's whole load in Settings: the version was never read, the profile looked signed in, and everything after it waited. Now it is `< NUL`, like every other Windows call. The overview says "CodeMie sign-in expired … Sign in again".
- [x] Tests: Rust, a dangling npm shim for both the `%dp0%` and `%~dp0` forms, and a shim whose script is there. JS, a crash that ends with "Node.js v24.13.0" gives no version, and a version beside Node's line is the CLI's.
- [ ] Your terminal still runs the broken global copy. Connect appends its `bin` to PATH, behind `%APPDATA%\npm`. Overview, Health and the setup sheet could flag a broken global copy, offering to remove it (`npm rm -g @codemieai/code`) or reinstall it. "Terminal can use CodeMie" is not true while it is there.
- [ ] Defence in depth: a timeout, with tree kill, on Rust-side CLI captures (`check_profile_status`), so a CLI that hangs can't stall Settings. This needs the Job Object work (Task 3.3).

### Task 2.2: Claude runs on Windows (observed: "not supported on Windows yet")
**Files:** `src-tauri/src/ai/runner.rs:59-343` (split `unix_run` into a shared core plus `unix`/`windows` process modules), `src-tauri/src/ai/command.rs:83-138`, `src-tauri/src/ai/profiles.rs`, `src-tauri/src/ai/discover.rs`

Every AI feature depends on this: inbox drafts, summaries, Morning brief, automations, meeting notes, plugin `ctx.claude.run` and Settings → Claude → Test.
- [ ] Windows process control: put each run in a **Job Object** with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Cancel or quit then kills node and the claude child tree, replacing `process_group`/`killpg`. Use `CREATE_NO_WINDOW`. The private staging dir comes from `%LOCALAPPDATA%` and is not world-readable (default ACL).
- [ ] **Do not launch `.cmd` with these arguments.** Rust std rejects CR/LF in `.bat`/`.cmd` arguments (BatBadBut), and cmd.exe caps the line at 8191 chars; runs pass a multi-line `--system-prompt` and JSON. Resolve the launchers to `node.exe <entry.js>`:
  - for the bundled shim, `%LOCALAPPDATA%\CodeMie\runtime\<key>\node\node.exe …\@codemieai\code\bin\codemie-claude.js`;
  - for an npm `claude.cmd`, read the `.cmd`'s target `cli.js`;
  - prefer `claude.exe` when present.
- [ ] Move the long `--system-prompt` and the JSON settings into files in the run's staging dir, or stdin, on every platform. That keeps the command lines short and out of process listings.
- [ ] `stream.rs` is shared: no change beyond removing the Task 1.2 `allow`.
- [ ] Profiles: until the runner works, `ai::profiles` must not report `ready` on Windows, nor count failed or unsupported runs in usage.
- [ ] Tests (Windows): a fake `claude` (a tiny `node` script that echoes stream-json) driven through the real runner: success, cancel kills the tree (job), timeout, a multi-line prompt, a 20 KB prompt. Use `cfg(windows)` twins of `runner.rs`'s `cfg(all(test, unix))` tests.

### Task 2.3: Plugins on Windows: isolate or hide (verified: frames refused)
**Files:** `src-tauri/src/plugins/protocol.rs:36`, `src-tauri/src/navigation.rs:20-24`, `ui/plugins/frame-url.js:11-12`, `ui/workspace/settings-plugins.js`, `ui/workspace/shell.js`, `src-tauri/src/plugins/services/store.rs:100-167`
- [ ] **Short term (ship first):** on Windows, Settings → Plugins shows "Plugins aren't available on Windows yet". Marketplace Fetch and Install stay disabled, and nothing reaches the frame code. The `ctx.*` services stay compiled and tested.
- [x] **Store bug** (fixed in Phase 1): `ensure_dirs` (`store.rs:162-167`) joins the path components with `/`. A nested `ctx.store.write("a/b/c.json")` used to fail on Windows because `relative()` rejects `\`.
- [ ] On Windows, refuse `:` (alternate data streams) and reserved device names (`CON`, `NUL`, `COM1`…) in `relative()` and in meetings `plain_name` (`workspace/meetings/ops.rs:201-206`). Done for `relative()`.
- [x] **Long term (done 2026-12-28, `src-tauri/src/frame_webview2.rs`; the browser is started without a network, Connect's own copy of Tauri's script gives a frame no key, and a guard keeps it on its own files):** WebView2 isolation equal to macOS's. This needed ruling R30 revisited: wry injects the invoke key into subframes. The options are a separate webview per plugin page, or main-frame-only script injection via `AddScriptToExecuteOnDocumentCreated` plus a frame-origin check in `caller.rs`. The isolation smoke (`CODEMIE_PLUGIN_SMOKE=isolation`) must pass on Windows before `PLUGIN_FRAMES_SUPPORTED` turns on.

### Task 2.4: Terminal dock on Windows (needed once plugins or agents use it)
**Files:** `src-tauri/src/commands/terminal.rs:48-61, 459-480, 658-675`, `src-tauri/src/commands/pty.rs`, `src-tauri/src/commands/terminal_launch.rs:73-106`, `ui/workspace/terminal-dock.js`, `ui/workspace/terminal-model.js`, `ui/workspace/codemie/controller.js:31`
- [ ] `command()`: on Windows spawn the resolved program (see 2.2) directly in ConPTY (portable-pty already supports it), with no `/bin/zsh -f -c START`. Add a Windows `BASE_ENV` that keeps `SystemRoot`, `ComSpec`, `PATHEXT`, `APPDATA`, `LOCALAPPDATA`, `TEMP`, `TMP`, `USERPROFILE`, `HOMEDRIVE`, `HOMEPATH`, `PROCESSOR_ARCHITECTURE`, `NUMBER_OF_PROCESSORS`, `OS`.
- [ ] Open in Terminal: on Windows use `wt.exe -d <folder> <argv…>` with a fallback to `cmd /c start "" /D <folder> …`. Call `terminals.take()` only **after** the launch succeeds; today the tab is lost when it fails.
- [ ] Keys: `terminal-model.js` copy/clear/select-all and word navigation, plus the `terminal-dock.js` link click, should use `hasMod` and `MOD` (`metaKey` only today). On Windows, Ctrl+C with a selection copies and without one sends ^C.
- [ ] Then drop `OWN_TERMINAL = /Mac/` so CodeMie agents open in the dock on Windows too.
- [ ] Tests: `cfg(windows)` PTY tests with `cmd.exe /c echo`, `where`, `ping -n` (sleep), and an exit-code check.

---

## Phase 3: Major (degraded or wrong behaviour)

### Task 3.1: No console windows from a GUI app
**Files:** a new `src-tauri/src/commands/proc.rs` helper (`no_window(&mut Command)`), used in `ai/profiles.rs:238-247`, `workspace/analytics/cli.rs:148-156`, `plugins/git.rs:138-160`, `plugins/services/vault_git.rs:253-269`, `plugins/services/signin.rs:38-42`, `commands/runtime.rs:1212,1320,1442`, `commands/terminal_launch.rs:216`
- [x] Set `creation_flags(CREATE_NO_WINDOW)` on every Windows spawn of a console program. Only `runner.rs:46` and `inspector.rs:190` do it today. A release build otherwise flashes a console on each profile probe, git call and analytics export, and keeps one open during the first-launch npm install.
- [ ] A lint test: `grep`-style unit test that every `Command::new` in `src/` outside tests goes through the helper on Windows.

### Task 3.2: Claude/CodeMie discovery on Windows
**Files:** `src-tauri/src/ai/discover.rs:89-145`
- [x] **Security:** stop adding `/opt/homebrew/bin` and `/usr/local/bin` on Windows. They become `C:\opt\…` and `C:\usr\local\bin`, which any local user can create, and they are searched before `%APPDATA%\npm`. Limit the newest-`package.json` heuristic to real install layouts.
- [ ] On Windows, search `%USERPROFILE%\.codemie\agents`: npm puts the `.cmd` shims in the prefix root on Windows, not `bin\`.
- [ ] Tests: `cfg(windows)` discovery tests over temp dirs (`claude.exe`, `claude.cmd`, agents prefix, no planted dirs).

### Task 3.3: Kill analytics exports with their tree
**Files:** `src-tauri/src/workspace/analytics/cli.rs:155-156, 203-213`
- [x] Use a Job Object per call (shared with 2.2). Today `kill_on_drop` only kills the `cmd.exe` running `codemie.cmd`, so node keeps running after timeout or quit and can block a data-folder move. Done with `taskkill /T` (`child::kill_tree`), not a Job Object.

### Task 3.4: One home directory
**Files:** `src-tauri/src/commands/codemie_config.rs:230-236`, `src-tauri/src/commands/codemie_apps.rs:141-143` (and any `HOME` read)
- [x] On Windows use `USERPROFILE` first, matching Node's `os.homedir()` and `ai::discover::home_dir()`. Git Bash and corporate `H:` setups set `HOME`, and CodeMie profiles then read as "not configured".

### Task 3.5: Connected apps detection
**Files:** `src-tauri/src/commands/codemie_apps.rs:112-128`, `ui/workspace/codemie/view-apps.js`
- [ ] VS Code: also check `%ProgramFiles%\Microsoft VS Code` and the `HKLM`/`HKCU` Uninstall keys. Claude Desktop: also check the MSIX package (`Get-AppxPackage`-equivalent via `PackageManager` or the `%LOCALAPPDATA%\Packages\Claude_*` folder). Codex: verify the Windows location.
- [ ] Badge text: "Not on this computer".

### Task 3.6: Data-folder checks on Windows
**Files:** `src-tauri/src/storage/location.rs:257-271, 394-463`, `src-tauri/src/storage/commands.rs:46`, `src-tauri/src/storage/migrate.rs:153, 583-586`
- [x] Use `GetVolumeInformationW` (file-system name: refuse FAT32 and exFAT), `GetDriveTypeW` and UNC detection (refuse remote), and `GetDiskFreeSpaceExW` (free space; today it is always 0, so a move skips the space check).
- [ ] Cloud folders: OneDrive (`%OneDrive%`, `%OneDriveCommercial%`, Known-Folder-Move Documents and Desktop), `%USERPROFILE%\iCloudDrive`, Google Drive `G:\My Drive` and Dropbox.
- [ ] Refuse a data folder inside the install dir (`current_exe().parent()`, `%LOCALAPPDATA%\CodeMie Connect`), which an update or uninstall wipes.
- [ ] `copy_symlink`: copy the reparse point, or report it instead of silently dropping it.
- [x] Re-enable on Windows the tests Phase 1 marked `ignore` for this task: `storage::commands::tests::a_full_disk_is_named_more_precisely_than_the_status`, `storage::migrate::tests::{check_offers_the_modes_the_folder_allows, a_move_needs_twice_the_data_free}`, and the `check-tight.json` comparison that `contract_fixtures_match_the_real_data_location` skips on Windows. Drop the `cfg!(unix)` guards at `storage/commands.rs:46` and `storage/migrate.rs:153` once free space is real.

### Task 3.7: Single instance before the webview
**Files:** `src-tauri/src/lib.rs:105-116`
- [x] Register `tauri_plugin_single_instance` on the `Builder` (first plugin), so a second launch exits before it creates a WebView2. It currently panics (exit 101, `0x8007139F`) when its WebView2 arguments differ from the running instance's, and always starts a browser process. Keep the PATH-ordering concern from the existing comment: the callback only shows and focuses the window, which needs no PATH.
- [x] Test by hand: launch twice; the second exits 0 with no `Chrome_WidgetWin` log, and the first window comes forward.

### Task 3.8: Git marketplaces behind a corporate proxy
**Files:** `src-tauri/src/plugins/git.rs:79-89, 152-154`, `src-tauri/src/plugins/services/vault_git.rs:46`
- [ ] On Windows pass `-c http.sslBackend=schannel`, which `GIT_CONFIG_NOSYSTEM=1` otherwise drops. Use the shared `NULL_DEVICE` (`NUL`) for `core.hooksPath` in `vault_git.rs` (it is `/dev/null` today).

---

## Phase 4: Minor and polish

### Task 4.1: Platform wording
**Files:** `ui/workspace/platform.js` (add `DEVICE = IS_WINDOWS ? 'this computer' : 'this Mac'`, `TRAY = IS_WINDOWS ? 'the system tray' : 'the menu bar'`, `NOTIFICATION_CENTER`, `ALT = IS_WINDOWS ? 'Alt+' : '⌥'`), plus a Rust `platform_text` helper for native messages.
- [x] UI: "Show in Finder" (`view-meeting-tabs.js:637`); "Not on this Mac" (`codemie/view-apps.js`); "macOS Focus and Do Not Disturb" and "Managed by macOS" (`view-settings.js:274-287`); "Keep running in the menu bar" (`view-settings.js:161`); "Check Notification Center" (`app.js:2319`); "The macOS system proxy settings aren't used" (`settings-plugins.js:17`); "⌥-click" (`settings-layout.js:19`, `view-settings.js:128`, `view-meetings.js:289`); "Draft (⌘↵ or Ctrl+Enter)" (`view-inbox.js:303`); `/Users/you/...` placeholders (`view-settings-meetings.js:305`); the analytics toast; and every "this Mac" (about 40 sites, listed in the audit).
- [x] Native: "Sent to macOS", "this Mac", "another Mac", "in Finder" (`workspace/mod.rs:1773`, `storage/location.rs:351,355`, `workspace/paths.rs:91`, `storage/folders.rs:169`, `plugins/services/window.rs:58,163`, `meetings/glossary.rs:245`).
- [x] Copy the resolved config path, not a literal `~/.codemie/codemie-cli.config.json` (`codemie/controller.js:763`).

### Task 4.2: Tray and window
- [x] Tray: a left-click shows and focuses the window; `show_menu_on_left_click(false)` (`workspace/mod.rs:2186-2233`).

### Task 4.3: Smaller correctness items
- [x] `workspace/credentials.rs:117-118, 158-161`: map a missing Windows credential file to `needs_login`, not a generic I/O error.
- [ ] `plugins/services/settings.rs:110-146`: protect plugin secrets with DPAPI on Windows, as the Graph token is.
- [ ] `commands/logger.rs:33-49`: take the log dir from `%LOCALAPPDATA%` and use `Path::join`.
- [x] Explorer reveal (`storage/commands.rs:679-688`, `plugins/services/window.rs:147-152`): pass `/select,"<path>"` with `raw_arg`, or use `SHOpenFolderAndSelectItems`. Check paths with commas and spaces.
- [ ] `commands/pathman.rs:179-186`: at startup, merge the expanded `HKCU`/`HKLM` `Environment\Path`, so tools installed after login are found.
- [ ] `commands/smoke.rs:69-90`: on Windows, detect a running Connect through the single-instance mutex.
- [ ] Settings → Claude "This month": don't count failed or unsupported runs.
- [ ] `plugins/tree.rs:74-124` and `plugins/services/fs.rs:181-186`: a file identity check on Windows (volume serial number and file index from `GetFileInformationByHandle`, `FILE_FLAG_OPEN_REPARSE_POINT` for no-follow). Today a plugin file swapped after the walk is read. Re-enable `plugins::tree::tests::a_file_swapped_or_linked_after_the_walk_is_not_read`, which Phase 1 marked `ignore` on Windows.
- [x] `tauri.conf.json` `webviewInstallMode`: consider `downloadBootstrapper` for Windows 10 images without WebView2.
- [ ] Consider `app_local_data_dir()` for the default data root on Windows. Today the SQLite file sits in Roaming `%APPDATA%`. Needs a migration (adopt the old folder), so decide before the first Windows release of the workspace.

---

## 5. Suggested order and sizing

| Order | Tasks | Size | Why first |
|---|---|---|---|
| 1 | 1.1–1.5 | S–M | Without Windows gates every later fix can regress unseen. |
| 2 | 2.1 | S | Users with a stale global CLI can't use CodeMie at all, and the UI misreports the version. |
| 3 | 2.3 (short term), store bug, 3.2 security, 3.7 | S | Hides a dead feature; closes a planting risk and a crash. |
| 4 | 2.2 + 3.1 + 3.3 (shared Job Object and no-window helper) | L | Brings back every AI feature on Windows. |
| 5 | 3.4–3.6, 3.8 | M | Correct detection, storage safety, corporate networks. |
| 6 | 2.4 | M | Terminal dock (needed by plugins and agents on Windows). |
| 7 | 4.x | S–M | Wording and polish. |
| 8 | 2.3 (long term) | L | WebView2 plugin isolation, own design doc and security review. |

## 6. Verification on Windows (after the work)

- `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` (all pass), then `npm test`.
- `CODEMIE_WORKSPACE_TEST_DIR=<temp>\workspace CODEMIE_STATUS_SMOKE=status target\debug\app.exe` gives `pass: true`. With approval: `CODEMIE_STATUS_SMOKE=live`, which runs Claude three times.
- Manual, on a **clean Windows 10 and Windows 11 VM** (no Node, no global CLI):
  - install the NSIS build and check no console windows flash;
  - check the first launch downloads the runtime and that `HKCU\Environment\PATH` gets the app's `bin`;
  - walk the CodeMie setup sheet, then install Claude Code;
  - in Settings → Claude, Test returns a reply;
  - draft a reply, and get a summary, after Microsoft 365 sign-in;
  - Analytics shows sessions;
  - close with keep-running on goes to the tray, and a left-click restores;
  - a second launch focuses the first window;
  - uninstall removes the runtime and keeps `~\.codemie`.
- The broken-CLI case: point `%APPDATA%\npm\codemie.cmd` at a missing file. Connect then uses its own copy and offers Repair; Overview never shows Node's version.
