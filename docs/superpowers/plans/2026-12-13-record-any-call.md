# Record Now for Any Call Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record any call (Zoom, Google Meet, Slack, a browser) on demand. Make the Record entry point easy to find.

**Architecture:**
- A new recorder path, `Recorder::record_any`, starts a part at once, with no call detection.
- That part's second track comes from a new `Capture::open_any` opener: on macOS a global tap that leaves Connect out, on Windows a loopback of the default output.
- The part ends by itself 60 s after other apps let go of the microphone, which a new `MicApps` probe reports.
- The UI swaps the icon-only mic for a labelled Record button. It adds a Meetings header button and a one-time hint.

**Tech Stack:** Rust (Tauri 2, objc2/CoreAudio, `windows` crate, cpal), vanilla JS UI, node:test, the Playwright browser checks.

**Spec:** `docs/superpowers/specs/2026-12-11-meeting-recording-design.md`, section "Addendum (2026-12-13): Record now for any call, and a Record button people find". It is the authority for every exact string and number below.

## Global Constraints

- The repository is public. Put no company or client names in new text: code, tests, fixtures, docs or commit messages.
- Echo is AGPL. Use its ideas, never its code.
- Never run `cargo test live_` and never `-- --ignored` broadly. Run a single ignored test by its exact name, only where a step says so.
- Raw `cargo` runs from `src-tauri/`; `make` targets run from the repo root. Full `cargo test` needs the sandbox off. Three timing tests can flake under load: `commands::runner` stream_timeout, `ai::runner` run_success and `plugins::services::scripts` timeout_kills_the_group. Rerun them alone.
- Everything new shows and works only while `feature_active("recording")` (Rust) / the recorder view is not `hidden` (JS).
- UI writes go through the store's `mutate`, never a direct invoke.
- When a native response shape changes, regenerate the contract fixtures (`UPDATE_CONTRACT_FIXTURES=1 cargo test --lib contract_fixture` from `src-tauri/`) and commit the JSON.
- Exact strings, from the spec addendum:
  - "Record now"
  - "Zoom, Google Meet or any call"
  - "Record next Teams call"
  - "Cancel “Record next Teams call”"
  - "Record a call"
  - "New: record any call from here: Zoom, Google Meet, Teams."
  - "Got it"
  - ad-hoc titles "<App> call · HH:MM" and "Call · HH:MM"
  - the tray items "Record now" and "Record next Teams call"
- Exact values: the any-call part auto-stops 60 s after the last app other than Connect lets go of the mic, and only if one held it during the part. Its stop reason is `call_ended`.
- Commits are Conventional Commits and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Commits in this worktree need the sandbox off (`.git/worktrees` writes).

## Review Focus

- **Record now before anyone joins:** no app holds the mic, so the part must not auto-stop until one has held it and let go.
- **A Teams call that starts and ends during an any-call part** must not end the part, and must not change which meeting a later Teams call records into.
- **Record now while a Teams call is on** must behave exactly like today's Record: Teams tap, window reader, the call's meeting.
- **Connect itself holds the mic while recording.** The mic-app probe must leave Connect's own process out, or the part never ends.
- **The labelled Record button at 1000 px** must not push the top bar into horizontal overflow, in either theme.

---

### Task 1: Native Record now (recorder, sink, act, tray)

**Files:**
- Modify:
  - `src-tauri/src/recording/mod.rs`: `record_any`, `any_tick`, the part kind, the guards, `Capture.open_any`, `MicApps`.
  - `src-tauri/src/recording/arms.rs`: `ArmBy::Any`.
  - `src-tauri/src/recording/setup.rs`: the `record_any` action.
  - `src-tauri/src/recording/tray.rs`: the menu items.
  - `src-tauri/src/recording/watch.rs`: call `any_tick` each step.
  - `src-tauri/src/recording/capture/mod.rs`: an `any_sources` stub.
  - `src-tauri/src/workspace/mod.rs`: the `RecorderSink for Core` additions.
  - `src-tauri/src/workspace/meetings/adhoc.rs`: the title label.
  - `src-tauri/src/lib.rs`: wiring, and the tray's `rec:record_any`.
- Test: the existing `#[cfg(test)]` modules beside each file (`recording/mod.rs` `mod tests` with `testkit`, `setup.rs`, `tray.rs`, `adhoc.rs`).

**Interfaces:**
- Produces:
  - `pub type MicApps = Box<dyn Fn() -> Vec<Option<String>> + Send + Sync>;` gives one entry per app other than Connect that holds the mic now, `Some(name)` when the spec's table names it.
  - `Recorder::set_mic_apps(&self, f: MicApps)` is set once. Without it, the probe answers empty.
  - `pub fn record_any(&self, meeting: Option<String>) -> Result<()>`.
  - `pub fn any_tick(&self, at: i64)`, with `at` in Unix seconds, is called by the watcher each step while the feature is on.
  - `Capture { root, open, open_any }`: `open_any` has the same type as `open`.
  - `pub fn any_sources() -> capture::Result<capture::Sources>` in `capture/mod.rs`. In this task its body is `system_sources()`, and Task 2 replaces it.
  - `RecorderSink::calendar_now(&self, now: i64) -> Vec<Record>` returns every calendar meeting, not only Teams, that is not cancelled, declined or all-day, on the visible calendars, and starts in `matching::window(now)`.
  - `RecorderSink::ensure_adhoc(&self, stamp, title, people, start, label: &str)` gains `label`: "Teams call" for Teams calls, "<App> call" or "Call" for any-calls.
  - `adhoc_title(title, label, start, zone)` returns the title, or else `"{label} · {HH:MM}"`.
  - `ArmBy::Any`.

- [ ] **Step 1: Write the failing tests** in `recording/mod.rs` `mod tests`, using `testkit::recorder` and a fake `MicApps` (a shared `Arc<Mutex<Vec<Option<String>>>>`):
  - `record_any_starts_at_once_into_a_new_call_meeting`: no call and no calendar meeting. A part is recording right away, `Started` is emitted, and `ensure_adhoc` gets the label "Call".
  - `record_any_names_the_one_app_holding_the_mic`: `[Some("Zoom")]` gives the label "Zoom call". `[Some("Zoom"), Some("Slack")]`, `[None]` and `[]` each give "Call".
  - `record_any_joins_the_calendar_meeting_on_now`: `calendar_now` returns a non-Teams event that started 5 min ago. The part's `meeting_id` is that event's id, and `ensure_adhoc` is not called.
  - `record_any_with_a_teams_call_on_records_that_call`: after `call_started`, `record_any(None)` behaves like `record_now(None)`. It records the call's meeting, `by == ArmBy::Record`, and starts the reader.
  - `teams_call_ending_leaves_an_any_part_recording`: start `record_any`, then `call_started` and `call_ended`. The part still records, and the next Teams call's meeting is its own.
  - `any_part_stops_60s_after_the_mic_is_let_go`: holders `[Some("Zoom")]` at t, then `[]` from t+10. `any_tick(t+69)` still records, and `any_tick(t+70)` closes it with `StopReason::CallEnded` and `at = t+10`.
  - `any_part_without_a_mic_holder_never_stops_by_itself`: `[]` throughout, `any_tick` at t+3600, and it still records.
  - `any_part_keeps_going_when_the_mic_comes_back`: `[]` for 30 s after a hold, then `[Some("Zoom")]` again. No stop at t+70.
  - `record_any_refuses_like_record`: the feature off gives `recording_off`, recording gives `busy`, and quitting gives `quitting`.
  - `any_part_opens_open_any_and_no_reader`: with a `Capture` whose `open` panics and `open_any` returns fake sources, the part captures and no `UiMaker` call happens.
- [ ] **Step 2: Write the failing tests** in the other files:
  - `setup.rs`: `act_record_any_starts_a_part`.
  - `tray.rs`: the idle menu lists `item("rec:record_any", "Record now", true)` before `item("rec:record", "Record next Teams call", true)`. With a Teams call on, it lists "Record this call" and no Record now.
  - `adhoc.rs`: `adhoc_title(None, "Zoom call", start, zone) == "Zoom call · HH:MM"`, and the Teams default is unchanged ("Teams call · HH:MM").
- [ ] **Step 3: Run them to verify they fail.** Run `cargo test --lib recording:: workspace::meetings::adhoc` from `src-tauri/`. Expected: compile errors or failures for the new names.
- [ ] **Step 4: Implement** the Interfaces above:
  - An any-call part is a `Part` with `by: ArmBy::Any`, plus `held: bool` and `released: Option<i64>`.
  - It never sets or clears `Inner.call`, and never changes `Inner.meeting`.
  - `call_ended` closes the part only when its `by != ArmBy::Any`.
  - `start()` takes the opener and whether to start the reader. An any-call part uses `open_any` and no reader.
  - `any_tick` reads `MicApps` with no lock held, then applies the 60 s rule under `turn`.
  - `record_any` reads `MicApps` once for the label.
  - Matching uses `meeting_for_call(now, &sink.calendar_now(now), None, None)`.
  - `act` maps `"record_any"` to `record_any(meeting)`.
  - The tray's `rec:record_any` calls `record_any(None)`, off the main thread the way `rec:record` does.
  - `lib.rs` sets `open_any: Box::new(recording::capture::any_sources)`.
  - The watcher calls `recorder.any_tick(wall_s)` after the call tracker's step.
- [ ] **Step 5: Run the tests to verify they pass.** Run the same command: all pass. Then run `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` from `src-tauri/`, and the full `cargo test` with the sandbox off.
- [ ] **Step 6: Regenerate the contract fixtures** if any response shape changed, and commit with `feat(recording): record any call on demand`.

### Task 2: Platform audio and mic probe for any call

**Files:**
- Modify:
  - `src-tauri/src/recording/capture/mod.rs`: the real body of `any_sources`.
  - `src-tauri/src/recording/capture/tap_macos.rs`: `SystemTap` and `Tap::open_global(exclude)`.
  - `src-tauri/src/recording/capture/loopback_windows.rs`: the default-output loopback.
  - `src-tauri/src/recording/detect/mod.rs`: `mic_apps`, `app_name`.
  - `src-tauri/src/recording/detect/macos.rs` and `src-tauri/src/recording/detect/windows.rs`: platform mic holders.
  - `src-tauri/src/lib.rs`: `set_mic_apps`.
- Test: `detect/mod.rs` tests (the name table), and `capture/tests.rs` or `tap_macos.rs` tests (one `#[ignore]` hardware test).

**Interfaces:**
- Consumes: `MicApps`, `Recorder::set_mic_apps`, `any_sources`, all from Task 1.
- Produces:
  - `pub fn app_name(id: &str) -> Option<&'static str>` is pure. It takes a macOS bundle id or a lowercase Windows exe and follows the spec addendum's table exactly; bundle ids match by prefix.
  - `pub fn mic_apps() -> Vec<Option<String>>` is the platform probe. It leaves out every process whose pid is Connect's own (`std::process::id()`) and caches its answer for `ANSWER_FOR`, the way `teams_mic` does.

- [ ] **Step 1: Write the failing tests:**
  - `app_name_follows_the_table`: every row of the spec's table, plus `com.google.Chrome` → None, `chrome.exe` → None, `com.microsoft.teams2.helper.renderer` → Teams, and `webexhost.exe` → Webex.
  - `#[ignore] system_tap_hears_another_process`: macOS only. It opens `SystemTap`, plays a 1 kHz tone with `afplay` (a WAV the test writes to a temp dir), and asserts it heard sound within 3 s.
- [ ] **Step 2: Run them to verify they fail.** Run `cargo test --lib recording::detect`. Expected: `app_name` is not defined.
- [ ] **Step 3: Implement:**
  - **macOS:**
    - `Tap::open_global(exclude: &[AudioObjectID])` builds on `CATapDescription::initMonoGlobalTapButExcludeProcesses`. Connect's own process object comes from translating `std::process::id()` with `kAudioHardwarePropertyTranslatePIDToProcessObject`.
    - `SystemTap: Source` reopens on failure, like `TeamsTap`.
    - `mic_apps` lists the process objects with running input (`piri`), reads each one's pid (`ppid`) and bundle id (`pbid`), skips Connect's pid, and maps the bundle id through `app_name`.
  - **Windows:**
    - A loopback of the default output endpoint that follows a default change. Reuse `TeamsLoopback`'s machinery with a target chooser, not a copy.
    - `mic_apps` lists active capture sessions' pids (not Connect's) and maps the exe names through `app_name`.
  - **`any_sources`:** `Sources { mic: Mic::new(), remote: SystemTap or the default-output loopback }`, with the same macOS 14.2 guard as `system_sources`.
  - **`lib.rs`:** `recorder.set_mic_apps(Box::new(recording::detect::mic_apps))`.
- [ ] **Step 4: Run the tests to verify they pass.**
  - Run `cargo test --lib recording::detect`.
  - Run the ignored test by its exact name once, with the sandbox off: `cargo test --lib system_tap_hears_another_process -- --ignored --exact`. If it can't be run here, record why in the report.
  - Type-check the Windows code in a scratch crate with only `windows` and `cpal` for `x86_64-pc-windows-msvc`. The whole app can't be checked here, because `ring` needs MSVC headers.
  - Then run fmt, clippy and the full `cargo test`.
- [ ] **Step 5: Commit** with `feat(recording): capture any call's audio and see which app holds the mic`.

### Task 3: A Record button people find (UI, checks, docs)

**Files:**
- Modify:
  - `ui/workspace/view-recorder.js`: `micMenu`, the labelled button and the hint.
  - `ui/workspace/recorder-model.js`: whatever the view needs.
  - `ui/workspace/recording-settings-controller.js`: the actions `rec-record-any` and `rec-hint-dismiss`.
  - `ui/workspace/view-meetings.js`: the `ws-mtg-head` "Record a call" button.
  - The CSS file the top bar's recorder styles live in.
  - `ui/test/browser/workspace-e2e.mjs`'s mock: answer `recording_act {action:'record_any'}`.
  - `docs/superpowers/specs/2026-12-11-meeting-recording-results.md`.
- Test: `ui/test/recorder.test.mjs`, `ui/test/meetings-*.test.mjs` (wherever the Meetings header is tested), and `ui/test/browser/meetings-checks.mjs` (`recordingChecks`).

**Interfaces:**
- Consumes: `recording_act {action: "record_any"}` from Task 1, answering `{recorder}`.

- [ ] **Step 1: Write the failing JS tests:**
  - Idle `micMenu` shows a labelled summary containing the text "Record". Its menu lists, in order:
    - "Record now", with "Zoom, Google Meet or any call" (`data-action="rec-record-any"`);
    - "Record next Teams call" (`rec-record`);
    - the Teams meetings;
    - "Recording settings".
  - Armed shows "Cancel “Record next Teams call”". Recording keeps the icon with the red dot and the Stop menu.
  - The Meetings header has "Record a call" (`rec-record-any`) while the view is idle or soon, and none while recording, armed or hidden.
  - The hint shows once while the button shows and the saved flag is unset. Got it (`rec-hint-dismiss`) and opening the Record menu each set the flag, and then it's gone.
- [ ] **Step 2: Run** `npm test` to verify the new tests fail.
- [ ] **Step 3: Implement.**
  - The hint flag lives in `localStorage`, under `codemie.recording.hint`, through `app.js`'s existing preference helpers.
  - Clicking `rec-record-any` calls `mutate('recording_act', {action: 'record_any'})`, exactly as `rec-record` does for `record`.
  - At 1000 px the button keeps its label, and the top bar must not overflow. Drop the sync status text first if room is short.
- [ ] **Step 4: Add browser checks** in `recordingChecks`, in both themes at 1000 and 1440 px:
  - the idle Record button and its open menu;
  - the hint;
  - Record now → the mock records "Zoom call · 14:05" → the red pill;
  - the Meetings header button.
  - Each check also asserts no horizontal overflow.
  - Screenshots go to `output/playwright/workspace-e2e/recording/`, named `record-button-idle`, `record-menu-open`, `record-hint`, `record-any-recording`, `meetings-record-a-call`, each with a `-dark`/`-light` and width suffix.
- [ ] **Step 5: Run** `npm test`, then `RECORDING_ONLY=1 WORKSPACE_E2E_ONLY=meetings PLAYWRIGHT_CORE=/Users/Vadym_Vlasenko/.npm/_npx/e41f203b7505f1fb/node_modules/playwright-core node ui/test/browser/workspace-e2e.mjs` (sandbox off), then the full `WORKSPACE_E2E_ONLY=meetings` and `layout` sets. All pass.
- [ ] **Step 6: Update the results doc.**
  - Add these by-eye items: Record now in a Zoom call, in a Google Meet in a browser, and with nothing else on; the auto-stop after leaving the call; the hint.
  - Add the addendum's three Known limits.
- [ ] **Step 7: Commit** with `feat(recording): a labelled Record button, Record a call on Meetings, and a one-time hint`.
