# Technical Research

**Task**: menubar tray icon badge counter inbox reply pending tauri tray plugins ctx services snapshot
**Generated**: 2026-12-13
**Research path**: filesystem

---

## 1. Original Context

Add support for displaying the number of pending items to reply to in the macOS menubar (tray icon badge/title count), similar to how another desktop assistant app shows a menubar badge. It needs to be flexible and extensible, and it should support plugins later so that they can also contribute a counter to the menubar. IMPORTANT rule for all output: never write the word "[redacted]" in any file; describe borrowed behaviour neutrally.

---

## 2. Codebase Findings

### Existing Implementations

**Purpose A: "Show me how many things wait for my reply"**
- `attentionMessages(s)`: `ui/workspace/selectors.js:60`. Rules: visible messages (not deleted, not archived, not snoozed), lane `critical` and not `acknowledgedAt` first, then lane `reply`; Teams chats collapsed to one row per chat (`collapseChats`, `messageKey`). A chat with a critical message is counted once as critical.
  - Consumers: sidebar Inbox count `ui/workspace/shell.js:120` (`replies = attentionMessages(s).length`, shown as `ws-count`, or a dot in the 64 px rail); Today "Need reply" stat and "Inbox · N" button `ui/workspace/view-today.js:130,242,360,461`; `pickDraftTarget` `ui/workspace/status-smoke.js:122`.
- `counts(s)`: `ui/workspace/status-smoke.js:64`: `needsReply` = attention rows whose lane is `reply` only (critical excluded); `critical` separately; `inbox` per-lane counts. Used by the status smoke only.
- Inbox lane tab counts: `ui/workspace/view-inbox.js:177` (`counts[key]`, per lane, chats collapsed).
- So the UI already has two definitions of "pending reply": critical+reply (sidebar, Today) and reply-only (smoke `needsReply`).
- Lane assignment is native: `inbox::project_in_memory` `src-tauri/src/workspace/inbox.rs:85` writes `data.lane` (`reply`/`critical`/`waiting`/`fyi`/`low`) into message records during projection. Callers: snapshot `workspace/repository.rs:724`, deltas `workspace/changes.rs:260`, critical alerts `workspace/mod.rs:2312`, incident check `workspace/mod.rs:2113`, automations `workspace/automations/context.rs:877`. Native code counts no reply total anywhere; the critical-alert round (`mod.rs:2295-2330`) is the only native consumer that filters projected lanes (`lane == "critical"`, not `isMine`, source available).

**Purpose B: "Show the count in the macOS menu bar"**
- `setup_tray`: `src-tauri/src/workspace/mod.rs:2808`, called once from `lib.rs:210`. `TrayIconBuilder::new()` (no id), tooltip "CodeMie Connect", menu Open/Quit, macOS monochrome template icon `icons/tray-template.png` with `icon_as_template(true)`. The handle is not stored and no code updates the tray after build.
- No title, badge or Dock badge code anywhere (searched `set_title` on tray, `set_badge_count`, `set_badge_label`, `badge` in `src-tauri/src` and `ui/`). The `set_title` hits in `plugins/manager.rs:801,865` and `storage/commands.rs:642` are dialog/window titles.
- Tauri in lock is 2.12.6 (`Cargo.toml` says `2.11.2`, feature `tray-icon`). Available: `TrayIconBuilder::with_id` / `.title()`, `TrayIcon::set_title(Option<S>)` (Windows unsupported; Linux shows only with icon), `AppHandle::tray_by_id`, `Window::set_badge_count`/`set_badge_label` (Dock).

**Purpose C: "Let plugins contribute a counter"**
- Plugin page/section badges: client half `badgeOf` `ui/plugins/frame/shim.js:582` (number → "1".."99+", or a mark ≤8 chars from the plugin's `badge()` function); validated in `ui/plugins/frame/messages.js:141-142`; carried as `contribution.activities[].badge` to `ui/plugins/host.js:234,527`; summed by `rollUp` `ui/workspace/shell.js:33` (ints summed, capped "99+", else first mark) into sidebar rows (`pluginRows` `shell.js:81`). Computed inside plugin frames in the window, not in Rust.
- Plugin "asks you to decide" items: `ctx.inbox.set(key, {title, why, urgent, go, actions})` → `plugin_item` record `<plugin>:inbox:<key>` (`src-tauri/src/plugins/services/today.rs:3`, routed `services/mod.rs:435`); shown by `ui/workspace/today-plugins.js:110`; native reads `core.plugin_records("plugin_item")` `plugins/manager.rs:1015`. Not counted in any total today.
- Plugin widget/work providers: `Provided` in `services/today.rs:22`, asked by manager on load/refresh/`changed()`. A host-side (Rust-reachable) provider pattern.

**Other touched code**
- `Core::emit` `workspace/mod.rs:599` emits `{"changed":true}`; `workspace:changed` is emitted after syncs, actions, AI jobs, plugin data (`actions.rs:571`, `graph.rs:440,584`, `ai_jobs.rs:746`, `plugin_data.rs:141`).
- `background_round` `workspace/mod.rs:645`: native loop that runs while the window is hidden.
- `Settings` `workspace/models.rs:236` (`background`, `notifications`, `meeting_popup`, …): the existing home for user toggles.

### Decisions Already in the Code
- Tray is built once, without an id, and never mutated (`mod.rs:2816`): alternative `with_id` + `tray_by_id`. No recorded reason.
- macOS tray uses a template icon so AppKit tints it (`mod.rs:2845` comment); a drawn badge on the image would lose template tinting. The title text sits beside the icon.
- Counts are derived in the window from the snapshot (`selectors.js` "Read-only projections … shared by every view"); native stores lanes per record and holds no aggregates. A native count would need projection of all selected messages (as `repository.rs:724` does for a snapshot, measured 1.2–1.4 s on 18 MB per architecture guide R1b) or the critical round's narrower read.
- Convention: backend→frontend events `app.emit("<area>:<event>")`; frontend→native via `workspace_request` operations or Tauri commands that start with the caller check and are registered inside `app_page_only` (`lib.rs`; AGENTS.md rule).
- Convention: plugin ctx services route in `HostServices for Services` and check `Granted::needs` (guide "Extension points" R3).
- Plugin badge format convention: "1".."99", "99+", or short mark (`shim.js:582`, `rollUp`).

### Task Statements Checked Against the Code
- "display the number of pending items to reply to": two counts exist for this (critical+reply in sidebar/Today; reply-only `needsReply`). Which one is meant is not settled by code.
- "macOS menubar (tray icon badge/title count)": the tray exists (`setup_tray`); a badge drawn on the tray icon has no Tauri API, while title text does (`set_title`). Holds for title; unverified for an icon-drawn badge.
- "similar to how another desktop assistant app shows a menubar badge": outside this repository; unverified.
- "support plugins later … contribute a counter": keeps in place the existing plugin `badge()` mechanism (frame-computed, consumed by `shell.js` sidebar) and `plugin_item` records; both are counter-like sources plugins already supply.

### Consumers of Changed Contracts
- `setup_tray` (`mod.rs:2808`): only caller `lib.rs:210`. Menu event ids `show`/`quit` used inside it only.
- `attentionMessages`: `shell.js:120`, `view-today.js:130`, `status-smoke.js:79,122`; tests `ui/test/shell-nav.test.mjs`, `workspace.test.mjs`, `status-smoke.test.mjs`.
- Plugin `contribution` message shape (`messages.js:141` uses `exactly(x, ['id','label','badge'])`): any new field is rejected unless added there; consumers `host.js:234`, `shell.js:pluginRows`, `ui/test/shim.test.mjs`, `plugin-bridge.test.mjs`.
- `Settings` struct: crosses IPC in the snapshot; contract fixtures under `ui/test/fixtures/contract/` must be regenerated when its shape changes (AGENTS.md rule).

### Architecture and Layers Affected
- Native shell: `lib.rs` setup, `workspace/mod.rs::setup_tray`.
- Native workspace: `inbox.rs` projection, `Core::emit`, `background_round`, `Settings`.
- Window UI: `selectors.js`, `shell.js`, `app.js` (renders shell per snapshot).
- Plugins: client half (`ui/plugins/frame/shim.js`, `messages.js`, `host.js`) and host half (`plugins/services/today.rs`, `mod.rs`).

### Integration Points
- Tauri tray API (`tauri::tray`), Dock badge API on windows.
- `workspace:changed` event and the store's snapshot/delta reads (`ui/workspace/store.js`).
- Plugin manager (`plugins/manager.rs`) providers and `plugin_records`.

### Patterns and Conventions
- Caller check + `app_page_only` registration for new Tauri commands; `workspace_request` read-only ops answered before the mutation lock (`mod.rs::Core.request`).
- `Granted::needs` for any new ctx service; Echo-compatible error texts (`services/contract_tests.rs`).
- Views are pure, importable by `node:test`; only controllers call `invoke` (guide).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md`: module map, plugin services (lines 140–155), events (224), extension points (274–286, 377). No mention of tray or menu bar.
- `.ai-run/guides/testing/testing-patterns.md`: contract fixtures, browser E2E.
- `prototypes/milestone-2/DESIGN.md`, `PLUGIN-ENGINE.md`: no tray/badge mention.

### Architectural Decisions
- Native workspace "must work while views are hidden" (architecture guide line 48).
- Snapshot carries no secrets (R3); deltas via `changes_since` (R1b).

### Derived Conventions
- Counts capped at "99+" in UI badges (`rollUp`, `badgeOf`).

---

## 4. Testing Landscape

### Existing Coverage
- `ui/test/shell-nav.test.mjs`: sidebar counts and `rollUp` roll-ups. `ui/test/status-smoke.test.mjs`: `counts`. `ui/test/workspace.test.mjs`: selectors. `ui/test/shim.test.mjs`, `plugin-bridge.test.mjs`: plugin contributions/badges.
- Rust: `inbox.rs` tests (lane routing, `inbox.rs:509+`); `services/today.rs` tests (`plugin_item`).

### Testing Framework and Patterns
- JS: `node:test` `.mjs` files; Playwright browser E2E with a mocked native bridge (`ui/test/browser/`).
- Rust: `cargo test`, `test_core` with `FakeRunner`/`FakeGraph` (`workspace/mod.rs`, `test-support` feature).

### Coverage Gaps
- `setup_tray` has no tests; tray behaviour is untested and needs a real app run.

---

## 5. Configuration and Environment

### Environment Variables
- None found for tray or counts.

### Configuration Files
- `src-tauri/Cargo.toml` (`tauri` feature `tray-icon`); `src-tauri/capabilities/default.json` (`core:default`; no tray permission entries); `src-tauri/icons/tray-template.png`.

### Feature Flags and Deployment Concerns
- User toggles live in `Settings` (`models.rs:236`). `WORKSPACES_HIDDEN` (`workspace/mod.rs`) pauses non-`personal` workspaces. Windows tray title unsupported (`set_title` doc).

---

## 6. Risk Indicators

- Two existing definitions of "pending reply" (critical+reply vs reply-only), see Existing Implementations A.
- Counts live only in the window JS; with Background on the window hides (`lib.rs:261`) and whether its JS keeps updating while hidden is not verified in code.
- Speculative: a native count would repeat the lane projection outside the snapshot path, which is the costly part (R1b measurements).
- The tray handle is not kept (`setup_tray`, no id); any later update needs a way to reach it.
- Template-tinted icon (`mod.rs:2845`) limits drawing a badge into the image.
- Plugin counters already exist as frame-computed `badge()` (window only) and native `plugin_item` records; a task statement keeps both in place, see Task Statements.
- `contribution` shape is strictly validated (`messages.js:141`); a new plugin field needs that and its tests changed.
- No tray tests; GUI verification is manual.

---

## 7. Summary for Complexity Assessment

The task touches the native shell (`setup_tray` in `workspace/mod.rs`, `lib.rs`), the window's snapshot selectors and shell (`selectors.js`, `shell.js`, `app.js`), and, for the extensibility part, the plugin client half (`shim.js`, `messages.js`, `host.js`) and possibly host half (`plugins/services`). The tray exists but is built once without an id and never updated; Tauri 2.12.6 offers `TrayIcon::set_title` (macOS/Linux) and Dock `set_badge_count`, none used today.

The "pending reply" count already exists in the window in two forms (`attentionMessages` = unacknowledged critical + reply with chats collapsed, shown in the sidebar and Today; `needsReply` = reply only, in the status smoke). Lanes are assigned natively during projection; native code holds no aggregate. Plugins already supply counters as page badges (`badge()` in the frame, summed by `rollUp`) and as `plugin_item` records.

Test posture: UI selectors, sidebar counts and plugin badges are covered by `node:test`; the tray is not covered at all. Main risks: which count is meant, where the count is computed (window vs native) given the hidden-window case, reaching the tray handle, and the strictly validated plugin contribution shape.

---

## 8. External References

None named by the task (the other desktop app is referenced by behaviour only; no path or URL given).

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- `Settings` — `src-tauri/src/workspace/models.rs:231-262`. Derives `Debug, Clone, Serialize, Deserialize`; container attrs `#[serde(rename_all = "camelCase")]` and `#[serde(default)]` (line 232-233). No `deny_unknown_fields`. Fields are flat scalars (`theme`, `time_zone`, `background`, `launch_at_login`, `critical_repeat`, `sync_days`, `sync_every_min`, `notifications`, `notification_preview`, `meeting_popup`, `meeting_popup_min`, `quiet_start`, `quiet_end`, `client_id`, `tenant`, `active_workspace`, `active_connection`, `notification_permission`, `focus_until`) plus two nested structs: `ai: AiSettings` (`models.rs:313-314`, `#[serde(rename_all="camelCase", default)]`) and `meetings: MeetingSettings` (`workspace/meetings/model.rs:270-305`, same attrs, own `Default` at `:306`, and an `apply(&Value)` validator).
- `impl Default for Settings` — `models.rs:263-289`. Booleans default `false` except `critical_repeat: true`; `background: false`; `sync_every_min: 1`; `sync_days: 30`. Because of the container `#[serde(default)]`, any field missing from stored JSON takes the value from this `Default` impl, and unknown stored keys are ignored.
- Storage — `workspace/repository.rs`: one JSON blob in `meta.settings` (row `id=1`). `encode`/`decode` are `serde_json::to_string`/`from_str` (`repository.rs:17-26`); a decode failure maps to error `storage` "Workspace data needs recovery". Seeded with `encode(&Settings::default())` on `INSERT OR IGNORE` (`:163-166`). Read via `Repo::settings()` (`:511`); written via `Repo::settings_update(&Settings)` (`:893-900`), which also bumps `meta.revision` by 1. No migration exists for settings fields; shape evolution relies on `#[serde(default)]`.
- Write path — `Operation::SettingsUpdate` (`models.rs:95`) → dispatcher `workspace/mod.rs:1264-1272` → `Core::update_settings(&Value)` (`mod.rs:1605-1747`). It reads current settings, applies each recognised camelCase key with explicit `data["key"].as_bool()/as_str()/as_i64()` branches (e.g. `background` at ~`:1627`, `notifications`, `notificationPreview`, `meetingPopup`, `criticalRepeat`, `focusUntil`, `capabilities`), validates some (theme, timeZone, syncDays, syncEveryMin), side-effects others (`launchAtLogin` toggles autostart), then `r.settings_update(&s)`. **A key with no branch is silently ignored** — there is no generic merge. Meetings are applied first so a refused meeting value aborts the whole update. The caller then emits `workspace:changed` (`mod.rs:~1603`).
- UI write path — `ui/workspace/app.js:2262` `case 'setting-toggle': mutate('settings_update', { [el.dataset.key]: el.checked })` (reverts the checkbox on error); other settings cases `app.js:2252-2266, 2554-2555`. The UI sends through the store's `mutate`, per AGENTS.md.
- UI read path — `Snapshot.settings: Settings` (`models.rs:358-361`, `Snapshot` is `Serialize`, camelCase) carries the whole struct into the webview. Settings › General renders toggles in `generalPanel` (`ui/workspace/view-settings.js:155-170`); "Keep running in the `${MENU_BAR}`" toggle at `:165` (`data-key: 'background'`); notifications toggles at `:304-305`; background hint at `:287`. Today reads `s.settings.focusUntil` in `view-today.js:352,379`.
- `lib.rs:240-268` `on_window_event`: on `CloseRequested` for the main window, if `settings().background` is true (and not quitting for update) it calls `prevent_close()` + `window.hide()`; else asks `may_exit()` or exits. The meeting popup window (`meeting_alert::LABEL`) is excluded. `Settings.background` is read fresh from the repo each time (no cache).
- `lib.rs:178` reads settings for `updates::notices_allowed`. Tray built once by `workspace::setup_tray(app)?` at `lib.rs:210` (Cargo `tauri` features `["tray-icon"]`, `Cargo.toml:48`).
- Tauri's field (`tauri-utils` 2.10.3 locked, `Cargo.lock:4849-4850`; doc read from the registry copy at `~/.cargo/registry/src/index.crates.io-*/tauri-utils-2.10.x/src/config.rs:2244-2260, 1860-1871`): `background_throttling: Option<BackgroundThrottlingPolicy>`, default `None`. Doc: "By default, browsers use a suspend policy that will throttle timers and even unload the whole tab (view) to free resources after roughly 5 minutes when a view became minimized or hidden." Values `disabled | suspend | throttle` (camelCase). Platform: "macOS: Supported since version 14.0+", "Linux / Windows / Android: Unsupported. Workarounds like a pending WebLock transaction might suffice."
- Story context "Settings has no menubar section yet" — holds: no menubar/counter field in `Settings`, no such row in `view-settings.js`; the only menubar-related setting is `background` ("Keep running in the menu bar", `view-settings.js:165`).
- Story context "With Background on, the window hides" — holds (`lib.rs:256-257`, `window.hide()`).
- Rust: `repository.rs:53,165,511,893` and tests `:2150,2445,2542,2684,2875,3006`; `models.rs:361` (`Snapshot`); `mod.rs:1605` (`update_settings`); `lib.rs:178,256`; `changes.rs:307,532,1053,1371-1372` (delta "small parts" include `settings`; a test overrides `clientId`); `storage/commands.rs:605`; `plugin_m365.rs:39,61`; `plugin_calls.rs:288`; `ai.rs:258,267`; `ai_jobs.rs:524,580,671`; `meetings/save.rs:189`, `meetings/round.rs:126`; `updates/mod.rs:1207` (tests); tests in `inbox.rs:510`, `automations/engine.rs`, `echo_read.rs:697`, `meeting_alert/tests.rs:427,456`.
- UI: `view-settings.js:165,287,304-305`, `view-today.js:352,379`, `app.js:2252-2266,2554-2555`.
