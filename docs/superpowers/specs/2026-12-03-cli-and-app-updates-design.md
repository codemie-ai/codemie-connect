# CodeMie CLI management and update checks: analysis and design

Branch `perf/cli-and-app-updates`, cut from `workspace-app` at 53c673e (Connect 3.0.0). Measured on 2026-12-03 on the owner's Mac (Apple silicon, the person's own npm CodeMie CLI 0.17.x linked to a checkout, nine coding agents and frameworks installed).

## 1. What is wrong, in short

1. **One CodeMie refresh starts 5 CLI processes and takes about 12 s**, and Connect does it on launch, on every return to the window (throttled to once per 5 s) and after every operation. That comes to about 200 Node processes, 8 minutes of process time and 40 network update checks an hour for someone who switches to Connect every 90 s.
2. **`codemie list` alone takes 6–10 s.** The CLI starts each agent and framework with `--version`, one after another. Connect then runs `codemie update --check` (2–3 s, one `npm view` per agent) **after** it, not beside it.
3. **Launch decisions wait for the slowest read.** The first-launch sheet decision, the Overview, the Today card and the tab dots all wait for `service.boot()`, which waits for `list` and then `update --check`. In the real app the CodeMie boot took **62.5 s**: 11 s of CLI work and a 50 s stall while the window's JavaScript was throttled (the screen was locked; see 3.3).
4. **Update checks are tied to the window, not to time.**
   - The app checks for a new Connect only at launch, at most once a day (localStorage). A Connect left open for days never checks again.
   - "Check now" goes through a second, in-memory 24 h throttle in Rust, so after the launch check it says "You have the latest version." without asking anyone.
   - A failed check counts as a check, so a launch while offline means no answer for 24 h.
5. **A fresh Mac signs in with a CLI the server refuses.** `runtime.json` pins CLI 0.16.3 on every branch. The CodeMie server has refused CLIs below 0.17.2 with HTTP 426 since 2026-11-24. First launch installs 0.16.3, opens the setup sheet, then installs the latest in the background, racing the person's sign-in.
6. **No update ever reaches the Inbox.**
   - Connect updates show as a banner on every page, dismissed per session.
   - CLI updates sit in a folded "CodeMie CLI" row under Settings → CodeMie → Overview.
   - Agent updates are in the Coding agents tab.
   - There are no notifications, no "skip this version", no release notes and no progress percent (the UI ignores the `percent` Rust sends).

## 2. How it works today

### 2.1 Launch (`ui/workspace/codemie/service.js::boot`)

```
runtime_ready → check_handshake_state → codemie_org_defaults          (sequential, native, ms)
load({force}):
  read_codemie_profiles                                                (native file read)
  ∥ check_profile_status        → zsh -lc 'codemie profile status'     (≈0.65 s, network)
  ∥ codemie_app_states                                                 (native)
  ∥ readAgents: codemie list    (≈6–10 s)  THEN  codemie update --check (≈2–3 s, network)
  ∥ codemie proxy status --json (≈0.5 s)
afterReady (not awaited): codemie --version (≈0.45 s); update_cli (managed copy only: registry + npm install)
controller.boot → shouldAutoOpen(cm) → first-launch sheet
```

`app.js` starts `codemie.boot()` without awaiting it, so the workspace draws. Everything CodeMie draws (the sheet, the Overview, the Today card, the dots, Settings → Claude's sign-in state) waits for `cm.loaded`.

### 2.2 Every window focus

`app.js` focus → `codemie.onFocus()` → `service.load()`. If 5 s have passed since the last read, it runs the whole read again: 5 processes, about 12 s and one network update check.

### 2.3 How a CLI call runs (`src-tauri/src/commands/runner.rs`)

- `run_capture` / `run_stream` run `/bin/zsh -lc "<cmd>"`, a login shell.
- There is **no timeout**: `Command::output()` waits for the process forever.
- The person's own CLI checks for updates of itself once a day on any command that is not `--json`, then silently runs `npm install -g` (up to 60 s). It does this unless the CLI carries Connect's `codemie-connect.json` marker (`codemie-code/src/utils/cli-updater.ts::checkAndPromptForUpdate`). Connect's background reads trigger it.
- On this Mac each call also prints `.zprofile` errors (`/opt/homebrew/bin/brew` missing) into stderr. "What CodeMie ran" shows them.

### 2.4 CLI copies and updates

| Case | Detected by | Update check | Update |
|---|---|---|---|
| Connect's copy (`~/Library/Application Support/CodeMie/runtime/cli → cli-<v>`) | `runtime_ready` | `update_cli` on **every launch**: GET registry `/@codemieai/code/latest`, no cache | silent `npm install` of the latest, link switched atomically |
| The person's own npm CLI (`existing_cli_detected`) | `check_handshake_state` (file probe, no spawn) | only on "Check for updates": `codemie self-update --check` (CLI start + `npm view`) | "Install X now" → `codemie self-update`, then the `npm link` / PATH-shadow diagnosis |

`remove_stale` runs only on the managed path. On a Mac with its own CLI, old `cli-<v>` folders stay (this Mac keeps `cli-0.17.4` beside `cli-0.17.5`).

### 2.5 Connect's own updates (`commands/app_updater.rs`, `app.js::checkAppUpdate`)

- **Check:** `manifest.json` from the latest GitHub release (`version`, `platforms[...].url`). `reqwest::Client::new()` sets no timeout.
- **Throttles:** two of them, both 24 h. One is `codemie.app.lastUpdateCheck.<version>` in localStorage, checked at launch only. The other is `AppState.last_update_check` in memory, checked on every call, "Check now" included.
- **Install:**
  1. The whole DMG is read into memory.
  2. It is mounted, and the bundle copied next to the running app with `ditto` and swapped in.
  3. The new app is relaunched after this process exits.
  4. **The new bundle's signature is not checked**, beyond what Gatekeeper does at launch.
- **Progress:** Rust emits `{id, percent}`; the UI reads `p.message`, so it says "Downloading update…" with no number.
- **Where it shows:** a banner on every page while an update exists (dismissed per session) and Settings → Updates ("Connect checks for updates once a day.").

### 2.6 Inbox

The Inbox has Outlook and Teams lanes plus **Decisions**: prepared actions, and jobs that failed or are blocked. It has no app or system items. The bell in the top bar opens Inbox → Decisions and shows their count (`shell.js`), so an update item there also reaches the bell without new chrome. OS notifications exist (`tauri-plugin-notification`). A click carries extras, `route` among them, to `workspace:notification-open`.

### 2.7 Connected apps and the CLI's proxy commands

Checked against the CLI's source at v0.16.3, v0.17.2, v0.17.5 and main on 2026-12-03. The proxy commands were redesigned in 0.17.0 (codemie-code #831, one daemon for every client; #837, the new command set).

| What Connect runs | Where | State in CLI 0.17.x | Action |
|---|---|---|---|
| `codemie proxy connect <flags> --profile <p> --silent` | `codemie/cli.js::proxyConnect` | `--silent` is **deprecated** ("Same as --yes") and **removed on 2026-12-31**. After that date every "Connect apps" action fails with an unknown option | use `--yes` (there since 0.17.0) |
| `codemie proxy connect --claude-desktop` (no `--yes`, stdin open) | legacy recovery tools, `ui/renderer.js` | works; a confirmation prompt would wait for input | add `--yes` |
| `codemie proxy disconnect <flag>` only for the Codex app | `codemie/catalog.js::APPS` ("only where CLI 0.16.3 can undo it") | since 0.17.0 `disconnect` also takes `--claude-desktop`, `--vscode` and `--vscode-claude-code` | offer Disconnect for all four apps |
| connected state read from the apps' files, mirroring the 0.16 connectors | `commands/codemie_apps.rs` ("The CLI has no command that says so") | since 0.17.0 `codemie proxy clients --json` says so: `{clients:[{id, connected, found, configLocation, note}]}`, ids `claude-desktop`, `vscode`, `vscode-claude-code`, `codex-desktop` (plus Insiders and `omp`). The Claude Desktop rule changed in 0.17.4 (EPMCDME-17708): an applied gateway config **or** a CodeMie entry beside another applied config | read `proxy clients --json` with the gateway (~0.6 s); keep the file check as the instant first answer and the fallback for an older CLI |
| `codemie proxy status --json`, `proxy start --profile`, `proxy restart --profile` | `cli.js` | unchanged: `status`, `port`, `profile` are still in the JSON | none |
| `proxy status --deep`, `proxy inspect desktop`, `proxy connect desktop|vscode`, per-connector analytics flags | not used | deprecated or removed | none |

Because 0.16.x has neither `--yes` nor `proxy clients`, and the server refuses it anyway, a CLI below 0.17.2 is treated as **too old**: Settings and the Inbox say so with an Update button, and it cannot be skipped.

## 3. Measurements

### 3.1 Single commands

Timed as Connect runs them (`/bin/zsh -lc`, stdout and stderr piped, outside the sandbox, `CODEMIE_UPDATE_CHECK_INTERVAL` set so the CLI could not update itself during the test):

| Command | Time | Network |
|---|---|---|
| login shell `true` | 17 ms | – |
| `codemie --version` | 450 ms (the same as calling `node codemie.js` directly) | – |
| `codemie profile status` | 640–680 ms | CodeMie server |
| `codemie proxy status --json` | 480–500 ms | – |
| `codemie list` | **5.4–10.5 s** (8.4 s typical, piped) | models.dev, api.github.com |
| `codemie update --check` | **2.0–3.5 s** | npm registry, one `npm view` per agent |
| `codemie self-update --check` | 790–890 ms | npm registry via `npm view` |
| GET `registry.npmjs.org/@codemieai/code/latest` from curl | 380–580 ms | npm registry |

### 3.2 What Settings → CodeMie does with them

These numbers come from the real `service.js` against a fake bridge using the latencies above. The scratch harness is `codemie-perf.mjs`, in the session's scratchpad:

| Scenario | Result |
|---|---|
| Launch, own CLI, one profile | `boot()` resolves at **11.9 s**; 7 CLI processes, 13 s of process time |
| One window focus | **5 processes, 11.7 s**, one network update check |
| One hour, back to Connect every 90 s | **201 processes, 503 s of process time, 40 network checks** |
| First launch, fresh Mac | the sheet can open at 0.3 s; runtime ready at ~46 s (45 s simulated download); then `list`, `update --check`, `--version` and **a second npm install** (`update_cli`, pinned 0.16.3 → latest) |
| CLI card → Check for updates (own CLI) | 1.4 s: `--version`, `self-update --check`, `--version` |

### 3.3 The real app

The status smoke ran on a throwaway data folder: the existing debug build of `workspace-app`, `CODEMIE_STATUS_SMOKE=status`, `CODEMIE_WORKSPACE_TEST_DIR` set, and the person's real CLI read-only. Two runs gave `setup.bootWaitMs` of **62 512 ms** and about the same.

The process list was sampled every 250 ms during a third run:

- `proxy status`, `profile status` and `list` start at 1.0 s.
- `list` ends at 10.1 s, after starting `codemie-opencode`, `gemini`, `opencode`, `openwiki`, `copilot` and `codegraph` with `--version`, one at a time.
- `update --check` starts only at **60.2 s**. It ends at 63.3 s, with its own `--version` calls and 7 `npm view` calls in parallel.
- `codemie --version` runs at 64.0 s.

During the 50 s gap:

- The app had **no child processes**.
- A stack sample showed its main thread and tokio workers idle.
- The screen was locked (`CGSSessionScreenIsLocked = true`), so the window was hidden.

The `list` → `update --check` chain is driven by the webview's JavaScript, and WebKit throttles the JavaScript of hidden pages. The window has no `backgroundThrottling` setting, so WebKit uses its own suspend policy. With the window on screen the same chain would take about 12 s.

**Open check:** rerun the status smoke with the screen unlocked and the window in front to confirm the throttling share.

The lesson holds either way. **Work that must happen while the window is hidden belongs in Rust, not in page JavaScript.**

### 3.4 Browser checks on the starting point

`node ui/test/browser/workspace-e2e.mjs` (mocked bridge, dark and light, 1000–1680 px) passed **467 of 467** on 53c673e, the CodeMie welcome, expired-sign-in, CLI card and merge flows included. The mocked bridge answers at once, so these checks prove layout and flow, not speed. Speed is covered by 3.2 and 3.3, and the plan adds budgets that fail when it slips.

## 4. Findings, ranked

| # | Finding | Evidence | Weight |
|---|---|---|---|
| F1 | Every focus re-reads everything: 5 processes, ~12 s, a network check | `controller.js::onFocus`, `service.js::load`, 3.2 | High: CPU, battery, network and the "slow" feeling |
| F2 | The sheet decision, the Overview and the Today card wait for `list` + `update --check` | `service.js::boot`, `controller.js::boot`, 3.2, 3.3 | High: about 12 s of "loading"; 62 s while the window is hidden |
| F3 | `list` and `update --check` run one after the other | `service.js::readAgents` | Medium: 2–3 s per read |
| F4 | The pinned CLI 0.16.3 is below the server's minimum of 0.17.2, and a second install follows it. The first-launch sheet says "CodeMie 0.16.3 ready" | `runtime.json`, `service.js::afterReady`, HTTP 426 seen since 2026-11-24, screenshot `dark-codemie-welcome.png` | High: a fresh Mac's first sign-in can fail |
| F5 | No timeout on any CLI call | `runner.rs::capture_command` | High: one hung CLI (a dead proxy, a prompt) freezes that Settings area for good |
| F6 | The person's own CLI silently updates itself during Connect's background reads, about +60 s once a day | `cli-updater.ts`, `bin/codemie.js` | Medium |
| F7 | "Check now" for Connect does not check within 24 h of the last check | `app_updater.rs::check_for_update` | High: a wrong "You have the latest version." |
| F8 | Connect checks for its own update only at launch; a failure counts as a check | `app.js:3146`, `app-updater-utils.mjs`, `check_for_update` | Medium |
| F9 | The downloaded app's signature is not verified before it replaces the running bundle; the manifest URL can be overridden by `CODEMIE_INSTALLER_BASE_URL` | `app_updater.rs::replace_app_bundle` | High (security) |
| F10 | The update progress percent is never shown; the whole DMG is held in memory; `std::thread::sleep` inside an async command | `app.js` `update-install`, `download_and_install` | Low |
| F11 | Updates are spread over a banner, a folded row and a tab; nothing in the Inbox; no notification, snooze, skip or release notes | 2.5, 2.6 | Medium (UX) |
| F12 | CLI orchestration runs in page JavaScript, which WebKit throttles while the window is hidden | 3.3 | Medium |
| F13 | `.zprofile` errors land in the CLI output Connect shows | 2.3 | Low |
| F14 | Old `cli-<v>` folders stay when the person has their own CLI | 2.4 | Low |
| F15 | "Connect apps" passes `--silent`, which CLI 0.17 removes on 2026-12-31 | 2.7 | High: Connect apps stops working on that date |
| F16 | Connected state is re-implemented from 0.16's file formats; the CLI's rule for Claude Desktop changed in 0.17.4, and the CLI now reports it itself | 2.7 | Medium: a wrong "Connected" or "Not connected" |
| F17 | Disconnect is offered only for the Codex app, though 0.17 can undo all four | 2.7 | Low (UX) |

## 5. What Echo does (behaviour only)

Echo is AGPL-3.0. Only its behaviour was studied, never its code. Read from onetest-ai/echo at commit 0c892ca, 0.10.12.

- **Its own app:**
  - A background thread checks GitHub releases at launch, then every 6 h, whatever the window does.
  - An installable build only: dev builds never get an offer.
  - The person is told by an OS notification that installs on click, a tray item ("Update to X…"), a Settings row ("Echo checks for updates every 6 hours.") and an Inbox item.
  - Echo saves its state before quitting to update and refuses while a call is recording.
  - It checks the new app's codesign Team ID before the swap.
  - A one-time "What's new in Echo X" opens after the restart.
  - Weak spots: the result lives in memory only, there is no quick retry after a failure, no snooze or skip, and no progress.
- **Claude Code:**
  - Echo never chases the latest version. It knows a minimum and nags only below it, with the reason.
  - It finds the binary without a login shell (PATH plus known folders).
  - `--version` runs with a 15 s limit and the whole process group is killed on timeout.
  - The last result comes back at once with `checking: true`. At most one re-check runs at a time, and a request that arrives during one queues a single follow-up ("again"). Results are cached for 10 minutes.
- **The Inbox ("Needs you"):**
  - Items are derived from state each time, never stored, under stable keys (`update`, `plugin-update:<id>`, `claude-old:<profile>`), so nothing is announced twice.
  - An item leaves when its cause goes away.
  - A generation number tells the window to refetch only on change.
- **Plugin catalogs:** a cheap check (only the commit SHA) comes before the download. Catalogs are cached on disk with `fetched_at` and the Echo version that read them, and count as stale after 30 minutes or an upgrade.

**What Connect takes:**

- checks owned by Rust on a timer;
- the last-known state returned at once;
- single-flight refresh;
- hard time limits;
- derived Inbox items with stable keys;
- a minimum version rather than always the latest;
- the signature check;
- "What's new".

**What Connect does better than Echo:** state saved to disk (latest version, last check, notified, snoozed, skipped), a quick retry after a failure, "Later" and "Skip this version", and a visible progress percent.

## 6. Target design

### 6.1 Principles

1. **Show what is known, refresh behind it.** Every CodeMie surface draws from the last-known state at once. A refresh never blocks a decision that a file read can make.
2. **Price each read and read it only as often as it changes:**
   - **Native file reads** (profiles, apps, CLI version from `package.json`) are free: read them on launch and on focus.
   - **Sign-in** (`profile status`, ~0.65 s, network): on launch, then at most every 10 min on focus, and after sign-in operations.
   - **Gateway** (`proxy status`, ~0.5 s): when Connected apps or the Overview is open, at most every 2 min, and after gateway or app operations.
   - **Agents** (`list` + `update --check`, ~9 s, in parallel): on launch after the fast tier, then at most every 6 h, after install, update or remove, and on "Check for updates".
   - **Versions** (Connect manifest, CLI registry): owned by Rust, 30 s after launch, then every 6 h, on a manual check, with retries after a failure.
3. **Connect owns update decisions.** CLI calls run by Connect set `CODEMIE_UPDATE_CHECK_INTERVAL` far in the future, so the person's own CLI never self-updates in the middle of a Connect read. Connect tells them about the update in the Inbox instead.
4. **Every process has a time limit**: captured reads 2 minutes (`codemie doctor` included), streamed installs 15 minutes. On timeout the whole process group is killed and the person gets a sentence, not a spinner.
5. **Background schedules live in Rust**, so a hidden or locked window changes nothing.

### 6.2 Version checks, owned by Rust (`src-tauri/src/updates/`)

- **State on disk:** `<app config dir>/updates.json` holds `app {current, latest, url, notes}`, `cli {current, latest, own}`, `checkedAt`, `lastError`, `failures`, `notified {key: version}`, `deferred {key: {until | skip: version}}`.
- **Schedule:**
  - The first check runs 30 s after launch, then every 6 h.
  - After a failure it retries in 15 min, then 1 h, then 6 h.
  - `updates_check {force: true}` (Check now) ignores the schedule.
- **Commands:** `updates_status` (the state at once), `updates_check`, `updates_defer {key, until?, skipVersion?}`.
- **Event:** `updates:changed`.
- **Notifications:** one OS notification per update key and version, when notifications are on. A click opens Inbox → Decisions.
- **The managed CLI updates itself here:** in the background, only while nothing CodeMie runs (`installer_busy` off, no setup), at most once per check. It is no longer started from page JavaScript on every launch.

### 6.3 Inbox items (derived, never stored)

`updates-model.js::updateItems(updates, cm, now)` builds the items under stable keys:

| Key | Title | Actions |
|---|---|---|
| `update:app` | "CodeMie Connect 3.1.0 is available" | Update… · Later · Skip this version |
| `update:cli` (own CLI) | "CodeMie CLI 0.17.6 is available" | Update · Later · Skip this version |
| `update:cli-done` (managed copy) | "CodeMie CLI updated to 0.17.6" (quiet, leaves after 24 h) | – |
| `agent-old:<command>` | "Claude Code needs an update" (below the CLI's minimum) | Update; cannot be skipped |
| `update:agents` | "3 coding agent updates" | Review (opens Settings → CodeMie → Coding agents) · Later |

- The items lead the Decisions lane, and the lane count includes them.
- "Later" defers an item 24 h; "Skip this version" hides it until a newer version.
- An item leaves when its cause goes away (the installed version reaches the offered one).

### 6.4 Settings → Updates, one place for all updates

| Row | Shows | Buttons |
|---|---|---|
| CodeMie Connect | `3.0.0 · Checked 2 h ago` or `3.1.0 is available` | Check now · Install 3.1.0 · What's new |
| CodeMie CLI | `0.17.5, kept up to date by Connect` or `0.17.5, your npm copy · 0.17.6 is available` | Update |
| Coding agents | `2 updates` | Review → Coding agents |

- The row text says "Connect checks for updates every 6 hours."
- While an update installs, the row shows `Downloading 3.1.0 · 42%`, then `Installing…`.
- The banner on every page goes. A Settings dot and the Inbox item replace it. A banner stays only when a version below the minimum stops something working (an agent too old; a CLI the server refuses).
- After a Connect update, a one-time "What's new in CodeMie Connect 3.1.0" sheet opens, showing the `notes` the release manifest carries.

### 6.5 Settings → CodeMie reads (`service.js`)

- **Boot:**
  1. Fill `cm` from `codemie.cache.v1` (localStorage: agents, gateway, auth, version and the time of each).
  2. Run the fast tier (profiles, apps, handshake, org).
  3. Resolve `boot()`: the sheet decision, Overview, Today card and dots are ready in under 0.5 s.
  4. Run the slow tiers in the background.
- **Focus:** the fast tier, plus sign-in when 10 min have passed, plus the gateway when 2 min have passed and an app is connected. No `list` and no `update --check`.
- **Agents:** `list` and `update --check` run in parallel, at most every 6 h, or forced.
- Each row says how old its data is ("Checked 2 h ago"). A spinner shows only on the row being refreshed.

### 6.6 Connect's app update, made safe

- **HTTP:** time limits on connect (10 s) and read (30 s). The download streams to a file.
- **Progress:** `{id, percent}` reaches the row.
- **Signature:** before the swap, the new bundle must pass `codesign --verify --deep --strict` with the **same Team ID as the running app** (`codesign -dv` → `TeamIdentifier`). An unsigned running app (a dev build) is never offered an install, which is Echo's "installable build only" rule.
- **Refusal:** no install while `installer_busy` is on (setup or a CLI install).

### 6.7 Budgets (what "fast" means here)

| Moment | Today | Target |
|---|---|---|
| Sheet decision and Overview drawn after launch | 11.9 s (62 s hidden) | ≤ 0.5 s |
| CLI processes at launch | 7 | ≤ 4, all after the first paint |
| CLI processes per focus | 5 | 0 (1 when sign-in is 10 min old) |
| CLI processes per hour (focus every 90 s) | 201 | ≤ 10 |
| Network update checks per hour | 40 | ≤ 1 (every 6 h, plus manual) |
| "Check now" for Connect | may not check | always checks, ≤ 10 s, or says why it couldn't |

## 7. Asks for the CLI team (codemie-code)

1. `--json` on `list`, `update --check`, `profile status` and `self-update --check`. A `--json` call already skips the update check and the migration chatter, and Connect would stop parsing printed text.
2. `list`: check agents and frameworks in parallel and cache `--version` per binary path and modification time. It takes 6–10 s today because each `--version` runs one after another.
3. A documented switch to turn off the CLI's own update check for a host app, e.g. `CODEMIE_NO_UPDATE_CHECK=1`. Connect uses `CODEMIE_UPDATE_CHECK_INTERVAL` until then.
4. `list --json` with each agent's npm package name, so Connect can check the registry itself without `update --check`.

## 8. Not in this work

- Moving to tauri-plugin-updater: it would need new release artifacts and signing keys. The same-Team-ID check closes the risk now.
- Spawning without the login shell. The shell brings PATH and proxy exports, and here it costs 17 ms. Revisit if field logs show slow shells.
- Plugin update items in the Inbox. They follow the same `updateItems` shape later.
- Windows. The updater keeps its NSIS path; the new schedule and Inbox items apply there too.

## 9. Decisions (agreed with the owner on 2026-12-03)

1. **Connect's own CLI copy** installs new versions silently, when nothing CodeMie runs, and leaves a quiet "updated" item in the Inbox.
2. **The person's own npm CLI** no longer updates itself during Connect's background reads. Connect offers the update in the Inbox instead.
3. **The Connect update banner on every page** is replaced by the Inbox item and a Settings dot. A banner stays only for a version too old to work.
4. **"What's new":** the release manifest carries `notes`, read from the GitHub release body by `generate-release-manifest.mjs`, with no workflow change. An empty body shows no sheet.
