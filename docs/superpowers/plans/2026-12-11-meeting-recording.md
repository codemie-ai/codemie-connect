# Meeting Recording Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record the Teams calls the user chooses on macOS and Windows, transcribe them on the computer, and make notes and tasks from the Teams transcript, the recording or the best of both. The feature is turned on by the Meeting Recorder plugin from the new `codemie-connect-plugins` repo.

**Architecture:**
- A new `src-tauri/src/recording/` module owns call detection, arms, capture, the Teams window reader and speech. It runs on its own threads and talks to `workspace::Core` through a `RecorderSink` trait.
- Meetings gain recording sources and a deterministic "Best of both" builder (`workspace/meetings/sources.rs`), plus a task dedupe guard (`workspace/meetings/dedupe.rs`).
- The UI is native Connect: the top-bar recorder, the popup cards, Meetings tabs, Settings › Recording and the setup sheet.
- One gate decides everything: `Core::feature_active("recording")`. It reads `connect.features` from installed plugin manifests.

**Tech Stack:**
- Rust (Tauri 2.11).
- Audio: Core Audio process taps and AX via `objc2-*` crates; WASAPI and UI Automation via `windows` 0.62; `cpal` (mic); `hound` (WAV); `aec3` (echo cancellation).
- Speech runtime chosen in Task 1: sherpa-onnx, NeMo-Speech.cpp or whisper.cpp. Parakeet TDT 0.6B v3 is the main model.
- Vanilla JS webview with `node:test` browser checks.

**Spec:** `docs/superpowers/specs/2026-12-11-meeting-recording-design.md` (read it first; section numbers below are its §).
**Prototype:** `prototypes/meeting-recording/` (`index.html` main window, `popup.html` popup and tray). Serve it with the "meeting-recording-prototype" launch entry (port 5217). UI tasks match its look and wording.

## Global Constraints

- **Clean-room.** Echo (`../echo`, AGPL-3.0) is read for approach only: never copy its code, tests or fixtures. Dependencies must be MIT, BSD, Apache-2.0, ISC, Zlib, Unlicense or MPL-2.0. Each one is added to `THIRD-PARTY-NOTICES` in its own task, with model licenses (Parakeet CC-BY-4.0, with attribution).
- **Branch.** `feat/meeting-recording`, cut from `feat/meeting-popup` after the popup's uncommitted edits are committed there. Commits use the project's `type(scope): subject` format (`.ai-run/guides/standards/git-workflow.md`).
- **Platforms.** Recording needs macOS 14.2+ or Windows build 19041+. Connect's own minimum stays macOS 10.15; older systems see "Recording needs macOS 14.2 or later".
- **Teams only.** Bundle ids `com.microsoft.teams2` and `com.microsoft.teams`; Windows processes `ms-teams.exe`, `Teams.exe` and their WebView2 children.
- **Privacy.** Audio never leaves the computer. The only network use is downloading models from Hugging Face, each checked by SHA-256. No audio, file paths of audio, or Microsoft tokens enter the snapshot.
- **Gating.** Every recording surface (detector, popup cards, top bar, tray, Meetings sources UI, Settings › Recording) checks `feature_active("recording")`. With the plugin off, Connect behaves exactly as today.
- **Opt-in.** A recording starts only after `Arms::take` succeeds. Nothing records a call nobody chose.
- **Project rules** (AGENTS.md):
  - Workspace changes from the UI go through the store's `mutate`.
  - A new Tauri command starts with the caller check and is registered inside `app_page_only` in `lib.rs`.
  - A changed response shape regenerates `ui/test/fixtures/contract/*.json` in the same commit.
  - Claude runs go through `ClaudeRunner`, and tests use `FakeRunner`.
- **Gates per task:** `make fmt-check`, `make lint`, `make test`. Full `cargo test` runs unsandboxed: pty, HTTP and DMG tests fail in the sandbox.
- **Wording.** UI text says "CodeMie Connect", never "Echo". Use the prototype's wording.
- **Performance budgets** (spec §13, verified in Task 10):
  - idle detection ≤ 0.5% CPU;
  - recording ≤ 2% CPU;
  - Teams CPU at most +3% with the reader on;
  - live transcription ≤ 15% of one core on Apple Silicon;
  - final pass ≤ 5 min (Apple Silicon) or ≤ 15 min (Windows CPU) per call-hour;
  - ≤ 1.2 GB peak memory;
  - ad-hoc popup ≤ 2.5 s after Teams takes the mic.

## Review Focus

1. **Bluetooth headset switch mid-call** (AirPods take over input and output). Both tracks keep recording, staying aligned with at most one gap at the switch, and Teams' audio is untouched. Test: `planned_reopen_at_new_rate_keeps_alignment` (Task 4).
2. **Teams drops the mic for a moment** (rejoin, Teams restart, network blip). A gap under 12 s stays one recording; a longer gap ends it, and Record again makes part 2 of the same meeting. Tests: `rejoin_within_grace_is_one_call`, `second_part_joins_the_same_meeting` (Task 3).
3. **The Mac sleeps, or Connect quits or crashes, mid-recording.** The part closes with reason `computer_slept` or `quit`; a killed process's WAV headers are repaired at start and transcription resumes once. Tests: `wall_clock_jump_closes_with_computer_slept` (Task 3), `repair_fixes_a_killed_writers_header`, `recovery_transcribes_once` (Task 4).
4. **Teams UI in another language, or a Teams update renames elements.** The reader fails open: mute is no longer followed after 5 s, names fall back to "Speaker N", the recording continues, and at most one log line is written per call. Test: `reader_without_elements_fails_open_and_logs_once` (Task 6).
5. **Permission revoked or disk full while recording.** The track writes digital zeros or fails. After 5 min of zeros the track restarts at most 10 times. On a write error the track stops, the other keeps going, and the meeting shows "Your microphone wasn't captured" or "Teams audio wasn't captured" with the reason. Tests: `zeros_for_five_minutes_restart_the_track`, `write_error_stops_one_track_and_flags_it` (Task 4).

---

### Task 1: Spike — pick the speech runtime and prove capture

Throwaway code that measures, plus a decision record. No product code.

**Files:**
- Create: `docs/superpowers/specs/2026-12-11-meeting-recording-spike.md` (decision record: tables of numbers, chosen runtime, chosen VAD and diarizer, licenses).
- Scratch (not committed): `$TMPDIR/rec-spike/` (a cargo workspace with one bin per candidate).

**Interfaces:**
- Produces: the decision record's **Engine** row (runtime crate, model files with URLs and SHA-256, the `Engine::decode` call shape, thread count) and **Diarizer** row. Task 7 builds exactly what it names.

- [ ] **Step 1:** Build test fixtures from openly licensed speech: LibriSpeech test-clean (en, CC-BY-4.0) and Common Voice (uk, ru, CC0). Write a two-track "call" for each case: me plus 2 remote voices, 10 min, as mic.wav and remote.wav at 16 kHz. Add a "speakers" variant: remote mixed into mic at −12 dB, delayed 120 ms. Keep the reference text.
- [ ] **Step 2:** Run each candidate on every fixture on the M-series Mac and on a Windows x64 laptop CPU-only:
  - sherpa-onnx with Parakeet-TDT-0.6B-v3 int8, Silero VAD, and pyannote-seg plus embedding diarization;
  - NeMo-Speech.cpp 0.2.0 with Parakeet v3 and Sortformer;
  - whisper.cpp with large-v3-turbo q5_0.

  Record WER, RTF, CPU %, peak RSS, download size, diarization error, Windows build steps, and every license.
- [ ] **Step 3:** Prove capture on this Mac, macOS 14.2+:
  - A Core Audio process tap on a running Teams call records only Teams.
  - Read Teams' process "running input" once a second and measure coreaudiod CPU.
  - Find the mute button and the participant tiles by AX, then re-read only them. Measure Teams CPU with Activity Monitor sampling over 5 min, comparing reads at 500 ms against no reads.

  On Windows, prove WASAPI loopback of Teams' device, the Teams capture session read, and a UIA mute read.
- [ ] **Step 4:** Write the decision record. Pick the runtime with the best WER at RTF ≤ 0.15 on Apple Silicon and ≤ 0.5 on the Windows CPU. Ties go to the simpler Windows build. State the numbers that set "live-capable" (spec §7).
- [ ] **Step 5:** Commit the record: `git add docs/superpowers/specs/2026-12-11-meeting-recording-spike.md && git commit -m "docs(recording): pick the speech runtime from measured runs"`.

---

### Task 2: Plugins repo and the feature switch

**Files:**
- Create the repo `/Users/Vadym_Vlasenko/AI/projects/other/codemie-connect-plugins/` (`git init`; Apache-2.0 `LICENSE`). Files:
  - `echo-marketplace.json`, `README.md`, `AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`), `.gitignore`;
  - `.ai-run/guides/plugins/plugin-development.md`, `scripts/check.sh`, `tests/manifest.test.mjs`;
  - `plugins/meeting-recorder/{echo-plugin.json, icon.svg, README.md, agent/CLAUDE.md}`.
- Create: `src-tauri/src/plugins/features.rs`.
- Modify:
  - `src-tauri/src/plugins/manifest.rs` (`Manifest` at :135 gains `connect`);
  - `src-tauri/src/plugins/capabilities.rs` (sheet "Turns on" block);
  - `src-tauri/src/plugins/manager.rs` (`features()`);
  - `src-tauri/src/plugins/market.rs` and `registry.rs` (built-in `codemie` marketplace beside `onetest` at registry.rs:28-30);
  - `src-tauri/src/workspace/plugin_data.rs` (`PluginCaller::features`);
  - `src-tauri/src/workspace/mod.rs` (`Core::feature_active`, snapshot `features`);
  - `ui/workspace/settings-plugins.js` ("Turns on" line on the plugin row and the sheet).
- Test: `src-tauri/src/plugins/features.rs` (`#[cfg(test)]`), `ui/test/plugins-features.test.mjs`, and the contract fixtures.

**Interfaces:**
- Produces:
  - `pub struct ConnectBlock { pub min: Option<String>, pub features: Vec<String> }`;
  - `Manifest.connect: Option<ConnectBlock>` (`#[serde(default)]`);
  - `pub const FEATURES: &[FeatureDef]`, with `FeatureDef { id: &'static str, label: &'static str, sheet: &'static [&'static str] }`, holding only `recording`;
  - `pub fn check(m: &Manifest, connect_version: &str) -> Result<(), String>`. It returns `Err("Needs a newer Connect")` for an unknown feature or an unmet `min`, and is called where install already checks `ECHO_COMPAT`.
- Also produces:
  - `PluginManager::features(&self) -> BTreeSet<String>`: plugins that are installed, enabled and agreed;
  - `trait PluginCaller { fn features(&self) -> BTreeSet<String> { BTreeSet::new() } }`;
  - `Core::feature_active(&self, id: &str) -> bool`;
  - the snapshot field `features: string[]`;
  - the UI helper `featureOn(state, 'recording')` in `ui/workspace/selectors.js`.

- [ ] **Step 1: Write the failing Rust tests in `features.rs`:**
  - `manifest_without_connect_has_no_features`;
  - `manifest_with_recording_turns_it_on`: parse the repo's real manifest text from the spec §1 and assert `features == {"recording"}` after install and enable;
  - `unknown_feature_needs_a_newer_connect`: assert `check(..) == Err("Needs a newer Connect")`;
  - `min_above_this_connect_needs_a_newer_connect`;
  - `disabled_plugin_turns_nothing_on`;
  - `echo_fields_still_parse_with_connect_block`: a manifest with `uses`, `settings` and `connect` parses, and the `uses` sheet is unchanged.
- [ ] **Step 2:** Run `cd src-tauri && cargo test plugins::features`. Expected: FAIL (module missing).
- [ ] **Step 3:** Implement the `ConnectBlock`, `FEATURES`, `check`, `PluginManager::features`, `PluginCaller::features` and `Core::feature_active` signatures above, plus the "Turns on" sheet lines from spec §1. Add the built-in marketplace `codemie` = `codemie-ai/codemie-connect-plugins`, fetched only on the user's ask like `onetest`.
- [ ] **Step 4:** Run `cargo test plugins` and regenerate the contract fixtures (`.ai-run/guides/testing/testing-patterns.md`). Expected: PASS, with the `features` field in the fixtures.
- [ ] **Step 5: UI test `ui/test/plugins-features.test.mjs`:**
  - `featureOn is false without the plugin`;
  - `plugin row says Turns on: Meeting recording · Set up`;
  - `install sheet lists Turns on before the uses lines`.

  Implement it in `settings-plugins.js` and `selectors.js`. Run `npm test`: PASS.
- [ ] **Step 6: Create the plugins repo.**
  - Write the manifest exactly as spec §1.
  - Add `tests/manifest.test.mjs` with:
    - `every plugin folder id equals its manifest id and marketplace id`;
    - `manifests keep Echo's rules`: id `^[a-z0-9-]{1,40}$`, name ≤ 60, version `X.Y.Z`, summary ≤ 240, icon `.svg` ≤ 16 KB, `uses` keys only from Echo's documented list;
    - `connect.features are known to Connect`: the list is copied into the test as `["recording"]`.
  - `scripts/check.sh` runs `node --check` on js files, `node --test tests/`, and `echoctl plugin check --json plugins/*` when `$ECHOCTL` is set.
  - `README.md` explains both apps; Echo ignores the `connect` block.
  - Run `scripts/check.sh`: exit 0. With `ECHOCTL` pointing at a local Echo build, Echo's check passes too.
- [ ] **Step 7:** Install the plugin in Connect from a local folder marketplace pointing at the repo (`market::add` folder path) in a `src-tauri/tests/` integration test, `codemie_plugins.rs`. It reads the path from `CONNECT_CODEMIE_PLUGINS_DIR` and prints `skipped:` when that is unset, like `echo_plugins.rs`. Assert `feature_active("recording")` after install and enable.
- [ ] **Step 8: Commit both repos.**
  - Connect: `feat(plugins): let a plugin turn on a Connect feature`.
  - Plugins repo: `Meeting Recorder 1.0.0: turns on meeting recording in Connect`.

---

### Task 3: Recorder core — call detection, arms, matching, events

**Files:**
- Create in `src-tauri/src/recording/`:
  - `mod.rs` (`Recorder`, `RecorderState`, `RecorderSink`);
  - `arms.rs`;
  - `detect/mod.rs`, `detect/macos.rs`, `detect/windows.rs`, `detect/fake.rs`;
  - `matching.rs`;
  - `settings.rs` (`RecordingSettings`);
  - `watch.rs` (the watcher thread).
- Create: `src-tauri/src/workspace/meetings/adhoc.rs`.
- Modify:
  - `src-tauri/src/lib.rs` (`mod recording`; start the watcher when `feature_active`);
  - `src-tauri/src/workspace/mod.rs` (implement `RecorderSink` for `Core`; snapshot `recorder`);
  - `src-tauri/src/workspace/meetings/model.rs` (`MeetingSettings.recording`, `MeetingRecord.adhoc`, `recordings`);
  - `src-tauri/src/workspace/plugin_calls.rs` (send `call_started`, `call_ended`, `recording_started`, `recording_stopped`);
  - `src-tauri/src/plugins/services/echo_read.rs:13,55` (`recording` reads the real state);
  - `src-tauri/src/plugins/capabilities.rs:339-366` (those events are now sent).
- Test: inline `#[cfg(test)]` in each new file; `src-tauri/src/plugins/services/contract_tests.rs` (recording read shape).

**Interfaces:**
- Consumes: `Core::feature_active` (Task 2).
- Produces:
  - `pub struct RecordingSettings`, with the fields of spec §10 Settings and these defaults:
    ```rust
    calendar: When /* Ask */, other_calls: When /* Ask */, remind_tell: true,
    follow_mute: true, read_names: true, live: Live /* Adaptive */,
    languages: Vec<String> /* empty = detect */, aec: true,
    both: Both /* Combined */, wait_teams_min: 15, keep_audio: false
    ```
    with `enum When { Ask, Always, Manual }`, `enum Live { Adaptive, During, After }` and `enum Both { Combined, TeamsFirst, Ask }`.
  - `pub struct Arm { pub meeting_id: Option<String>, pub start: Option<i64>, pub end: Option<i64>, pub at: i64, pub by: ArmBy }`, with `enum ArmBy { Record, JoinRecord, Always }`.
  - `pub struct Arms`, with `fn set(&self, a: Arm)`, `fn cancel(&self)` and `fn take(&self, now: i64, call: &CallInfo) -> Option<Arm>`. It is single-use; `ARM_EXPIRES_S = 900`, except that an arm waiting for its meeting lives until `end`.
  - `pub trait CallDetector: Send { fn teams_mic(&mut self) -> bool; }`.
  - `pub struct CallTracker`, with `fn step(&mut self, now_ms: i64, held: bool) -> Option<CallEvent>`, `RELEASE_MS = 2_000` and `REJOIN_MS = 10_000`.
  - `enum CallEvent { Started { at: i64 }, Ended { at: i64 } }`.
  - `pub fn meeting_for_call(start: i64, events: &[Record], title: Option<&str>, began: Option<i64>) -> Match`, with `enum Match { Meeting(String), Other, Unmatched }` and the constants `MATCH_EARLY_MIN = 10`, `MATCH_LATE_MIN = 30`, `RUNNING_MAX_H = 2`.
  - `pub enum RecorderState { Idle { call: Option<CallInfo> }, Armed(Arm), Recording { stamp: String, meeting_id: String, since: i64, live: LiveState }, Transcribing { stamp: String, meeting_id: String, progress: f32 } }`, serialized camelCase into the snapshot as `recorder`.
  - `pub struct CallInfo { pub stamp: String, pub started: i64, pub title: Option<String>, pub people: Vec<String>, pub meeting_id: Option<String> }`.
  - `pub enum LiveState { Live, Paused(PauseWhy /* Sharing | Busy */), After }`.
  - `pub enum RecorderEvent { Offer(CallInfo), Started { stamp: String, meeting_id: String }, Stopped { stamp: String, reason: StopReason }, Transcribed { stamp: String, ok: bool }, Problem { stamp: String, track: String, reason: String } }`, with `StopReason { User, CallEnded, ComputerSlept, Quit, Failed }`.
  - `pub trait RecorderSink: Send + Sync { fn events_now(&self, now: i64) -> Vec<Record>; fn settings(&self) -> RecordingSettings; fn active(&self) -> bool; fn emit(&self, e: RecorderEvent); fn ensure_adhoc(&self, stamp: &str, title: Option<&str>, people: &[String], start: i64) -> String; }`.
  - `Recorder::{record_now(meeting: Option<String>), join_record(meeting_id), stop(), cancel()}`, used by Tasks 5 and 9.
  - `pub fn stamp(at: i64) -> String`, giving `YYYY-MM-DD_HHMMSS` in local time.

- [ ] **Step 1: Write the failing tests.**
  - `arms.rs`:
    - `an_arm_is_taken_once`;
    - `an_arm_expires_after_15_min`;
    - `an_arm_waiting_for_its_meeting_lives_until_it_ends`;
    - `a_failed_start_still_uses_up_the_arm`.
  - `detect/mod.rs`: `mic_held_starts_a_call`, `release_for_2s_ends_it`, `rejoin_within_grace_is_one_call`. For the last, held, then released for 8 s, then held again, must give exactly one `Started` and no `Ended`.
  - `matching.rs`:
    - `call_10_min_early_matches`, `call_31_min_late_doesnt`;
    - `inside_a_running_meeting_under_2h_matches`;
    - `title_naming_another_meeting_is_other`;
    - `timer_says_began_11_min_before_is_other`;
    - `armed_meeting_ignores_other_calls`.
  - `mod.rs`, using a fake detector, a fake sink and a fake clock:
    - `unchosen_call_is_only_offered`: an `Ask` setting gives a `RecorderEvent::Offer`, never a recording;
    - `always_setting_records_matched_meeting`;
    - `stop_holds_until_the_call_ends`: after Stop, the same call never re-arms;
    - `second_part_joins_the_same_meeting`;
    - `one_recording_at_a_time`;
    - `wall_clock_jump_closes_with_computer_slept`, triggered by a jump over 30 s;
    - `inactive_feature_does_nothing`.
- [ ] **Step 2:** Run `cargo test recording::`. Expected: FAIL (module missing).
- [ ] **Step 3:** Implement the signatures above.
  - macOS detector: Core Audio process object list filtered by the Teams bundle ids, reading "running input", with the query cached 750 ms and one shared query.
  - Windows detector: capture endpoints, `IAudioSessionManager2` sessions whose pid is in Teams' tree (cached 2 s), active state.
  - The watcher thread ticks every 250 ms, works once a second, and runs at low priority.
  - `ensure_adhoc` writes a local meeting record `call:<stamp>` (spec §2).
  - Emit the plugin events and make `echo.read recording` truthful.
- [ ] **Step 4:** Run `cargo test recording:: plugins::services`. Expected: PASS. Then regenerate the contract fixtures (`recorder`, `meetings.recording` settings, `adhoc`, `recordings`).
- [ ] **Step 5:** Commit: `feat(recording): detect Teams calls, arm and match them to meetings`.

---

### Task 4: Capture — two aligned tracks, permissions, packaging

**Files:**
- Create in `src-tauri/src/recording/capture/`:
  - `mod.rs` (`Chunk`, `Source`, `SourceHealth`, `Track`, `Session`);
  - `wav.rs` (`TrackWriter`, `repair_wav`);
  - `mic.rs` (cpal);
  - `tap_macos.rs` (process tap plus private aggregate device);
  - `loopback_windows.rs`;
  - `priority.rs`.
- Also create: `src-tauri/src/recording/permissions.rs`, `src-tauri/Info.plist`, `src-tauri/Entitlements.plist`.
- Modify:
  - `src-tauri/tauri.conf.json` (`bundle.macOS.entitlements`; Tauri merges `src-tauri/Info.plist`);
  - `src-tauri/Cargo.toml` (`cpal`, `hound`, `objc2-core-audio`, `objc2-av-foundation`, and `windows` features `Win32_Media_Audio` and `Win32_System_Com`);
  - `src-tauri/tests/bundle_resources.rs`;
  - `THIRD-PARTY-NOTICES`;
  - `src-tauri/src/recording/mod.rs` (start and stop a `Session` on the arm taken and on call end).
- Test: inline tests with fake sources, and `bundle_resources.rs`.

**Interfaces:**
- Consumes: `Recorder` states and `stamp` (Task 3).
- Produces:
  - `pub struct Chunk { pub epoch: u64, pub rate: u32, pub samples: Vec<f32> }`;
  - `pub enum SourceHealth { Ok, Reopen, Restart(String) }`;
  - `pub trait Source: Send { fn poll(&mut self) -> SourceHealth; fn drain(&mut self, out: &mut Vec<Chunk>); fn reopen(&mut self) -> Result<()>; }`;
  - `pub struct Session` with `fn start(work: &Path, sources: Sources, mute: Arc<AtomicBool>, t0: Instant) -> Result<Session>` and `fn stop(self, reason: StopReason) -> SessionMeta`. Stop halts all tracks before finishing any, and finishes each even if another failed.
  - `pub fn work_dir(data_root: &Path, stamp: &str) -> PathBuf`, which is `<data>/recordings/<stamp>/`. It is never reused, and never in the meetings folder (spec decision 11).
  - The part's `meta.json` shape:
    ```rust
    SessionMeta { start, end, reason, tracks: [TrackStats { name, samples, gaps, restarts, error: Option<String> }], audio: "kept" | "deleted" | "present" }
    ```
  - `pub fn repair_wav(p: &Path) -> io::Result<bool>`;
  - the constants `RATE = 16_000`, `GAP_TOLERANCE_MS = 200`, `BACKOFF = 1..=30 s`, `PLANNED_MAX = 3 per 30 s`, `ZEROS_RESTART_S = 300`, `ZEROS_RESTARTS_MAX = 10`, `MIC_FALLBACK_S = 10`;
  - `permissions::report() -> Vec<Permission { id, state, fix }>`, with ids `microphone`, `system_audio` and `accessibility`, and `permissions::request(id)`.
  - `pub fn recover(home: &Path) -> Vec<PathBuf>`: the parts to transcribe at start (repaired, no transcript, no `transcribe.error`).
  - `Recorder::set_manual_mute(on: bool)`. It is ORed with the reader's mute into the session's `mute` flag; the top-bar popover's "Mute recording of my mic" uses it.

- [ ] **Step 1: Write the failing tests** (fake `Source`s that emit sine chunks at chosen rates and times):
  - `tracks_share_t0_and_stay_sample_aligned`;
  - `gap_over_200ms_is_padded_with_zeros`;
  - `planned_reopen_at_new_rate_keeps_alignment`: 48 kHz, then a reopen at 44.1 kHz; both tracks end within 1 sample-block of each other;
  - `failures_back_off_planned_reopens_dont`;
  - `muted_mic_writes_zeros`;
  - `manual_mute_or_reader_mute_zeros_the_mic`;
  - `zeros_for_five_minutes_restart_the_track`;
  - `write_error_stops_one_track_and_flags_it`;
  - `stop_finishes_every_track_even_if_one_failed`;
  - `repair_fixes_a_killed_writers_header`;
  - `recovery_transcribes_once`: a part with `transcribe.error` or a transcript is skipped.
  - In `bundle_resources.rs`: `info_plist_has_microphone_and_audio_capture_strings` and `entitlements_allow_audio_input`.
- [ ] **Step 2:** Run `cargo test recording::capture --test bundle_resources`. Expected: FAIL.
- [ ] **Step 3:** Implement.
  - Callbacks only push into a lock-free ring buffer (`ringbuf` crate, MIT/Apache). The writer and supervisor threads call `priority::lower_current_thread()`: QoS utility on macOS, `THREAD_PRIORITY_BELOW_NORMAL` on Windows.
  - Mic: the device Teams uses (per-process input device on macOS, Teams' capture endpoint on Windows), falling back to default after 10 s. Silence after Teams releases the mic.
  - The macOS tap is private and unmuted, sits in a private aggregate device, and reopens when Teams' process set changes.
  - Windows: device loopback of Teams' render endpoint, following device switches.
  - The System Audio permission is checked by a 1.5 s probe tap.
- [ ] **Step 4:** Run `cargo test recording:: --test bundle_resources` and `make lint`. Expected: PASS. Then record a real 2-minute Teams test call on this Mac with a scratch example (`src-tauri/examples/rec_capture.rs`, not committed). Check both WAVs play, are aligned, and the mic is silent while muted (with the mute flag set by hand).
- [ ] **Step 5:** Commit: `feat(recording): capture the microphone and Teams audio in two aligned tracks`.

---

### Task 5: Popup — Record, Join & record, ad-hoc calls

**Files:**
- Modify:
  - `src-tauri/src/workspace/meeting_alert.rs` (`Alert` at :53, `Alerts::step` at :200, `popup_act` at :433);
  - `src-tauri/src/workspace/meeting_alert/tests.rs`;
  - `ui/workspace/view-meeting-alert.js`, `ui/workspace/meeting-alert.js`, `ui/workspace/meeting-alert.css`;
  - `ui/test/meeting-alert.test.mjs`;
  - the contract fixture `meeting-alert-state.json`.

**Interfaces:**
- Consumes: `Recorder::{record_now, join_record, stop, cancel}`, `RecorderEvent::Offer`, `RecordingSettings.calendar/other_calls/remind_tell` (Task 3), and `Core::feature_active` (Task 2).
- Produces:
  - `Alert` gains `kind: AlertKind { Meeting, Call }`, `in_call: bool`, `record: RecordOffer { Ask, Always, Off }`, and `phase: Phase { Offer, Waiting, Recording { since: i64 } }`.
  - `popup_act` gains the actions `join_record`, `record`, `not_now`, `cancel`, `stop` and `dont_record`.
  - Call cards are keyed `call:<stamp>` and hide after `CALL_OFFER_S = 120`. A recording card hides `RECORDING_CARD_S = 5` after it starts.

- [ ] **Step 1: Write the failing Rust tests:**
  - `meeting_card_offers_join_record_when_feature_on`;
  - `card_is_unchanged_when_feature_off`, which asserts today's exact buttons;
  - `in_call_meeting_offers_record`;
  - `always_meeting_says_recorded_when_you_join`;
  - `ask_shows_at_start_even_when_reminder_popup_is_off`;
  - `adhoc_offer_appears_once_per_call`;
  - `adhoc_offer_hides_after_120s`;
  - `join_record_opens_teams_and_arms_then_waits`;
  - `recording_card_hides_after_5s`;
  - `not_now_never_records`.
- [ ] **Step 2:** Run `cargo test meeting_alert`. Expected: FAIL.
- [ ] **Step 3:** Implement the card table of spec §4. Join & record calls the existing `graph::open_url` and then `Recorder::join_record`. Card text and layout follow `prototypes/meeting-recording/popup.html`.
- [ ] **Step 4: Browser checks in `meeting-alert.test.mjs`:**
  - `three buttons fit 372 px`;
  - `waiting card shows Cancel`;
  - `recording card shows the clock and Stop`;
  - `call card shows title and initials or 'Teams call · HH:MM'`.

  Run `npm test` and `cargo test meeting_alert`: PASS. Regenerate the fixture.
- [ ] **Step 5:** Commit: `feat(meetings): add Record and Join & record to the meeting popup and pop up ad-hoc calls`.

---

### Task 6: Teams window reader — mute, speaking ring, people, within a budget

**Files:**
- Create in `src-tauri/src/recording/teams_ui/`: `mod.rs` (`TeamsUi` trait, `Budget`, `ReaderLoop`), `macos.rs` (AX), `windows.rs` (UI Automation), `fake.rs`, `ring.rs` (calibration).
- Modify:
  - `src-tauri/src/recording/capture/mod.rs` (`mute` flag from the reader);
  - `src-tauri/src/recording/mod.rs` (start the reader with a session when `follow_mute || read_names`; the call timer and title go to `matching`);
  - `src-tauri/Cargo.toml` (`objc2-application-services` or the AX crate the spike used; `windows` feature `Win32_UI_Accessibility`).

**Interfaces:**
- Consumes: `Session` and its `mute` flag (Task 4); `matching::meeting_for_call` title and timer arguments (Task 3); a remote-track voice-activity flag `Arc<AtomicBool>`, set by the capture writer's energy detector in this task (it's replaced by Task 7's VAD with the same flag).
- Produces:
  - `pub trait TeamsUi: Send { fn locate(&mut self) -> Option<CallWindow>; fn muted(&mut self) -> Option<bool>; fn speaking(&mut self) -> Option<Vec<Tile>>; fn people(&mut self) -> Option<Vec<String>>; fn timer_s(&mut self) -> Option<u32>; fn sharing(&mut self) -> bool; }`, where `CallWindow { title: Option<String> }` and `Tile { name: String, classes: Vec<String> }`;
  - `pub struct Budget`, with `fn spent(&mut self, took: Duration, now: Instant)` and `fn stretch(&self, base: Duration) -> Duration`. It keeps the reader within `BUDGET_SHARE = 0.02` of wall time over `BUDGET_WINDOW_S = 60`.
  - Files `speaking.jsonl` (`{t, names[]}`), `people.json` and `mute.jsonl` (`{from, to}`) in the part folder.
  - `pub fn calibrate(tiles_over_time, voiced_spans) -> Option<String>` (the ring class), with `F1_MIN = 0.45`, `EXCLUSIVE_MIN = 0.6`, `SPEECH_MIN_S = 15` and `RUNNER_UP_ABSTAIN = 0.9`.
  - The constants `MUTE_EVERY_MS = 500`, `SPEAKING_EVERY_MS = 500` (only while the voice flag is set), `PEOPLE_EVERY_S = 60`, `FULL_READ_MIN_S = 30`, `HOLD_OFF_S = 30` and `MUTE_FAIL_OPEN_S = 5`.

- [ ] **Step 1: Write the failing tests** (fake `TeamsUi` with scripted answers and timings):
  - `mute_spans_zero_the_mic`;
  - `no_reads_while_nobody_speaks`: the voice flag is off, so the speaking-read count is 0;
  - `budget_stretches_intervals_over_2_percent`: each read takes 30 ms at 500 ms intervals, so the next interval is at least 1.5 s;
  - `share_ui_holds_every_reader_for_30s`;
  - `reader_without_elements_fails_open_and_logs_once`;
  - `cached_elements_are_reread_not_refound`: the locate count stays 1 over 60 s while the elements live;
  - `ring_class_needs_one_tile_at_a_time` and `ring_abstains_on_a_close_runner_up`.
- [ ] **Step 2:** Run `cargo test recording::teams_ui`. Expected: FAIL.
- [ ] **Step 3:** Implement.
  - macOS: set `AXManualAccessibility` on Teams. Find the call window, the mute button (by its element id) and the tiles once, keep the `AXUIElement`s, and re-read only their attributes. Re-locate when a read returns invalid, at most once every `FULL_READ_MIN_S`.
  - Windows: the same with cached UIA elements and `CacheRequest`.
  - Prefer element ids and roles over labels. Where only an English label works, log it once.
- [ ] **Step 4:** Run `cargo test recording::teams_ui`: PASS. Then, on a real call with 3+ people, measure Teams CPU with the reader on and off over 5 min each, and note the numbers in the spike record. Expected: at most +3%.
- [ ] **Step 5:** Commit: `feat(recording): follow Teams' mute and see who speaks, within a CPU budget`.

---

### Task 7: Speech — models, live and final pass, voices

**Files:**
- Create in `src-tauri/src/recording/speech/`:
  - `mod.rs` (`Engine`, `Piece`, `Transcriber`);
  - `<runtime>.rs` (as the spike chose);
  - `models.rs` (catalog, download, unload);
  - `vad.rs`, `guards.rs`, `aec.rs`.
- Create in `src-tauri/src/recording/`: `live.rs`, `finish.rs`, `voices.rs`.
- Modify: `src-tauri/Cargo.toml` (`aec3` and the runtime crate), `THIRD-PARTY-NOTICES`, and `src-tauri/src/recording/mod.rs` (`Transcribing` state, progress, yield to a new recording).
- Test: inline tests with a `FakeEngine` (returns scripted pieces), plus one `#[ignore]` real-model test `real_model_transcribes_fixture` run by hand.

**Interfaces:**
- Consumes:
  - from Task 1, the decision record's Engine row;
  - from Task 4, the `Session` part folder with `mic.wav`/`remote.wav`, and `SessionMeta`;
  - from Task 6, `speaking.jsonl` and `ring::calibrate`;
  - the glossary terms (`meetings/glossary.rs`).
- Produces:
  - `pub trait Engine: Send { fn decode(&mut self, pcm16k: &[f32], hint: Option<&str>) -> Result<Vec<Piece>>; }`, where `Piece { start: f64, end: f64, text: String, lang: Option<String> }`;
  - `pub trait Diarizer: Send { fn turns(&mut self, remote: &[f32]) -> Result<Vec<Turn { start, end, voice: u8 }>>; }`.
  - `models::{CATALOG, status(), download(id, on_progress) -> Result<PathBuf>, remove(id)}`. Downloads are resumable and SHA-256 checked; models unload after `UNLOAD_AFTER_S = 120`.
  - `vad::utterances(pcm, rate) -> Vec<Range<usize>>`, with `SILENCE_S = 0.8` and `FORCE_S = 25`.
  - `guards::{is_hallucination, is_word_list, drop_echo(me, remote), choose_hinted(plain, hinted, terms) -> Option<String>}`:
    - `drop_echo` drops a me-piece with ≥ 60% word overlap with remote within 4 s;
    - `choose_hinted` keeps the hinted text only at length ratio 0.6–1.8 (+80 chars), with no added terms, and only for utterances ≥ 1 s.
  - `aec::cancel(mic, remote) -> Option<Vec<f32>>`. It returns `None` when no echo is found: delay correlation < 0.35, gain < 0.05, or < 5 s of remote talk.
  - `live::LivePolicy { capable: bool }` with `fn run_now(&self, cpu_idle: f32, sharing: bool) -> bool` (needs idle ≥ 0.30 and not sharing), and `live::probe(engine) -> f32` (RTF on a 10 s clip with 2 threads; capable when ≤ 0.15 or a GPU backend). Live text goes to `live.jsonl`.
  - `finish::finish(work: &Path, meeting_dir: &Path, engine, diarizer, naming: &NamingInput) -> Result<Vec<RecSegment>>`.
    - Reads audio from the local work folder; writes the text files `segments.json`, `speakers.json` and `meta.json` into `meeting_dir/recording/<stamp>/`.
    - Deletes the WAVs unless `keep_audio`, noting it in `meta.json`.
    - Reuses live pieces whose audio AEC didn't change.
  - `RecSegment { start_ms: i64, end_ms: i64, track: Track /* Me|Remote */, voice: Option<u8>, name: String, name_from: NameFrom, text: String, lang: Option<String> }`, with `enum NameFrom { Me, Picked, TeamsTranscript, TeamsWindow, OneToOne, Unknown }`.
  - `voices::name_voices(input: &NamingInput) -> BTreeMap<u8, (String, NameFrom)>`. The first answer per voice wins, in this order: picked, Teams-transcript votes (≥ 60% of matched lines and ≥ 3 lines), ring votes, 1:1, then "Speaker N". `NamingInput { me: String, picked: BTreeMap<u8,String>, teams_votes: BTreeMap<u8,(String,f32,usize)>, ring_votes: BTreeMap<u8,BTreeMap<String,usize>>, one_to_one: Option<String> }`.

- [ ] **Step 1: Write the failing tests:**
  - `hallucination_lines_are_dropped`;
  - `word_lists_are_dropped`;
  - `echoed_me_lines_are_dropped`;
  - `hinted_decode_kept_only_when_it_agrees`;
  - `utterance_cut_on_0_8s_silence_and_forced_at_25s`;
  - `no_echo_found_returns_none`;
  - `live_runs_only_when_capable_idle_and_not_sharing`;
  - `final_pass_reuses_live_pieces`: the FakeEngine decode count for remote is 0 when live covered it;
  - `final_pass_yields_to_a_new_recording`;
  - `audio_deleted_after_transcript_unless_kept`;
  - `no_audio_is_ever_written_to_the_meeting_folder`;
  - `failure_writes_transcribe_error_and_is_not_retried`;
  - `naming_order_picked_beats_teams_beats_ring_beats_one_to_one`;
  - `download_checks_sha256_and_resumes`, against a local HTTP stub.
- [ ] **Step 2:** Run `cargo test recording::speech recording::live recording::finish recording::voices`. Expected: FAIL.
- [ ] **Step 3:** Implement on the runtime from Task 1.
  - Final pass: ≤ 4 threads at QoS utility; it pauses while `RecorderState::Recording`.
  - `Transcribing.progress` is decoded seconds over total seconds.
  - Emit the plugin event `transcribed { call: stamp, ok }`.
- [ ] **Step 4:** Run the tests: PASS. Then `cargo test real_model_transcribes_fixture -- --ignored` with the model downloaded: WER within 10% of the spike's number for the same fixture.
- [ ] **Step 5:** Commit: `feat(recording): transcribe on this computer, live when it can, and name the voices`.

---

### Task 8: Sources, Best of both, notes and tasks without duplicates

**Files:**
- Create: `src-tauri/src/workspace/meetings/sources.rs`, `src-tauri/src/workspace/meetings/dedupe.rs`.
- Modify:
  - `meetings/notes.rs`: `NOTES_SCHEMA` at :32 gains `sameAs`; `NotesRequest` at :67 gains `source` and `board`; `notes_input` at :89; `NoteTask` at :218 gains `same_as`; `tasks_from` at :541 runs the guard; a new `task_id_for`.
  - `meetings/notes_job.rs`: source choice; the `waitTeamsUntil` auto timing; the run log "Matched N tasks…"; the `teamsAfterNotes` banner flag.
  - `meetings/model.rs`: `DocVersion.source`, `MeetingRecord.{waitTeamsUntil, teamsAfterNotes, removedTitles, voiceNames}`.
  - `workspace/tasks.rs`: `task_delete` at :461 remembers the normalized title; tasks carry `source` and `evidence`.
  - The workspace ops `meeting_notes` (with a `source` param) and `meeting_voice_name`, in the same dispatch as the other meeting ops.
  - UI: `ui/workspace/view-meeting-tabs.js` (transcript source switch, speakers bar and picker, notes source chip, "Remake from ▾", the "Teams transcript is here" banner, task source chips and evidence, the "matched" line), `ui/workspace/view-meetings.js` (list source icons, the live row, the "Ad-hoc call" tag, the header recording chip), `ui/workspace/meetings-model.js`, `ui/workspace/meetings-controller.js`.
  - The contract fixtures.
- Test:
  - inline Rust tests in `sources.rs` and `dedupe.rs`;
  - `meetings/notes_tests.rs`;
  - `ui/test/meeting-sources.test.mjs`;
  - `ui/test/meetings-model.test.mjs`.

**Interfaces:**
- Consumes: `RecSegment`, `NameFrom` and `voices::name_voices` (Task 7); Teams `Segment` (`meetings/vtt.rs:17`) and `MeetingRecord.transcriptStart`.
- Produces:
  - `pub enum Source { Teams, Recording, Combined }` (serde lowercase: `teams`, `recording`, `combined`).
  - `pub fn offset_s(teams: &[Segment], rec: &[RecSegment], teams_start: i64) -> Option<f64>`: the best shift by word matching within ±120 s of `teams_start`; `None` under 20 matched words.
  - `pub fn coverage(teams_abs: &[Line], rec: &[Line]) -> Vec<(i64, i64)>`: each transcript's first-to-last span, minus gaps over `GAP_S = 30` where rec has speech.
  - `pub fn combine(teams_abs: &[Line], rec: &[Line]) -> Vec<Line>`, with `Line { at_ms, end_ms, name, text, from: Source }`, ordered by time.
  - `pub fn teams_votes(teams_abs, rec) -> BTreeMap<u8,(String,f32,usize)>`.
  - `pub fn task_id_for(meeting_id: &str, source: Source, line: usize) -> String`. `Source::Teams` returns `task_id(meeting_id, line)` unchanged.
  - `dedupe::normalize(title) -> BTreeSet<String>`: NFKC, lower case, no punctuation, minus a short en/uk/ru stop-word list.
  - `dedupe::same(new: &NoteTask, old: &Value) -> bool`: similarity ≥ 0.6, the same owner or one missing, and due dates equal or one missing.
  - `dedupe::removed(title, record) -> bool`.

- [ ] **Step 1: Write the failing Rust tests.**
  - `sources.rs`:
    - `offset_found_from_shared_words`;
    - `no_offset_under_20_matched_words`;
    - `recording_fills_before_teams_started`;
    - `recording_fills_a_30s_teams_gap_with_speech`;
    - `teams_wins_inside_coverage`;
    - `one_source_is_used_alone`;
    - `combined_lines_are_time_ordered`.
  - `dedupe.rs`:
    - `same_task_across_wording`: "Send the deck to Anna by Friday" ≈ "send deck to Anna", with the same owner;
    - `different_owner_is_a_different_task`;
    - `deleted_title_is_not_added_from_the_other_source`.
  - `notes_tests.rs`:
    - `model_same_as_attaches_evidence_not_a_task`;
    - `fuzzy_guard_catches_what_the_model_missed`;
    - `teams_task_ids_are_unchanged`;
    - `auto_notes_wait_for_teams_then_use_combined`;
    - `auto_notes_after_wait_use_recording`;
    - `late_teams_transcript_sets_the_banner_not_a_rerun`;
    - `notes_input_lists_the_board_and_deleted_tasks`;
    - `transcript_md_is_the_best_available_source_and_transcribed_fires_on_change`: recording-only gives the recording; adding Teams rewrites it as Best of both and fires once more (spec decision 13).
- [ ] **Step 2:** Run `cargo test meetings::`. Expected: FAIL.
- [ ] **Step 3:** Implement the signatures. The notes input lists `board` tasks as `{id, title, owner, due}` and deleted titles. The system prompt gains one sentence: "Tasks already on the board are listed; return a task only if it is new, or return it with sameAs set to that id." Evidence entries are `{source, at, quote}`. The run log line is exact: "Matched N tasks already on your board; not added again." When the Teams transcript arrives, recompute voice names with `teams_votes`.
- [ ] **Step 4: UI tests in `meeting-sources.test.mjs`:**
  - `source switch shows only with both sources`;
  - `best of both marks recording stretches`;
  - `who's this renames every line of the voice via mutate`;
  - `notes chip names the source`;
  - `remake menu lists available sources`;
  - `banner offers remake with both`;
  - `task shows source chip and evidence`;
  - `list row shows source icons and Ad-hoc tag`;
  - `live row and header chip while recording`;
  - `files tab lists recording parts and whether audio was kept`.

  Implement them to match `prototypes/meeting-recording/index.html` states 8 and 12–13. Run `npm test` and `cargo test meetings::`: PASS. Regenerate the fixtures.
- [ ] **Step 5:** Commit: `feat(meetings): make notes from the Teams transcript, the recording or both without duplicate tasks`.

---

### Task 9: Top bar, tray, Settings › Recording, setup sheet

**Files:**
- Create:
  - `ui/workspace/recorder-model.js` (pure state → view);
  - `ui/workspace/view-recorder.js` (centre control, idle mic menu, popover);
  - `ui/workspace/view-recording-setup.js`;
  - `ui/workspace/recording-settings-controller.js`;
  - `src-tauri/src/recording/tray.rs`;
  - `src-tauri/src/recording/setup.rs` (ops: status, download, test, permission request).
- Modify:
  - `ui/workspace/shell.js` (top bar at :149-158);
  - `ui/workspace/view-settings.js` and `ui/workspace/view-settings-meetings.js` (new page `recording` in the Meetings group);
  - `ui/workspace/app.js` (routes);
  - `src-tauri/src/workspace/mod.rs` (`setup_tray` at :2728 delegates menu and icon state to `recording::tray`);
  - the workspace ops dispatch (`recording_setup_status`, `recording_model_download` as a job, `recording_test`, `recording_permission_request`, and `recording_settings_save` through mutate);
  - the contract fixtures.
- Test:
  - `ui/test/recorder.test.mjs`;
  - `ui/test/settings-recording.test.mjs`;
  - `ui/test/recording-setup.test.mjs`;
  - inline Rust tests in `tray.rs` and `setup.rs`.

**Interfaces:**
- Consumes: the snapshot `recorder` (Task 3), `permissions::report/request` (Task 4), `models::{status, download, remove}` and `live::probe` (Task 7), `RecordingSettings` (Task 3), and `featureOn` (Task 2).
- Produces:
  - `recorderView(state, now) -> { kind: 'hidden'|'idle'|'soon'|'call'|'armed'|'recording'|'transcribing'|'problem', label, clock, actions[] }`;
  - `trayMenu(state) -> Vec<(id, label, enabled)>` and `tray_icon(state) -> TrayIcon { Plain, Armed, Recording }`;
  - the op `recording_test`, which returns `{ text, rtf, liveCapable }`.

- [ ] **Step 1: Write the failing tests.**
  - `recorder.test.mjs`:
    - `hidden when the feature is off`;
    - `idle shows the mic menu with Join & record for upcoming Teams meetings`;
    - `soon shows 3 min before to 4 min after`;
    - `call shows Record`;
    - `armed shows Cancel`;
    - `recording shows red clock and Stop and opens the popover`;
    - `not live-capable popover says transcript after the call`;
    - `paused while sharing`;
    - `transcribing shows percent`;
    - `problem opens Settings › Recording`.
  - `settings-recording.test.mjs`: every section and default of spec §10; `changes save through mutate`; `the names reader shows its cost note`; `a Parakeet attribution line`.
  - `recording-setup.test.mjs`:
    - `macOS lists three permissions, Windows one`;
    - `model download shows progress and resumes`;
    - `try it sets live-capable`;
    - `old macOS says 14.2 or later`;
    - `removing the plugin asks to remove the speech models`;
    - `keep running step ticks background and open at login, and saves them through mutate`;
    - `settings warn when background is off`;
    - `popover mute toggles manual mute`.
  - In the Health tests: `missing recording permissions show in Health with their fix`.
  - `tray.rs`:
    - `recording_menu_has_status_stop_and_quit_saves`;
    - `armed_icon_is_green_dot`;
    - `feature_off_menu_is_unchanged`.
- [ ] **Step 2:** Run `npm test` and `cargo test recording::tray recording::setup`. Expected: FAIL.
- [ ] **Step 3:** Implement to match the prototype (`index.html` states 2–11 and 14, `popup.html` tray states). Tray "Quit (saves the recording)" stops the session before exit through the existing `may_exit` path. The setup sheet opens once when `features` first contains `recording`.
- [ ] **Step 4:** Run `make test`: PASS. Regenerate the fixtures.
- [ ] **Step 5:** Commit: `feat(recording): show recording in the top bar and tray, with settings and setup`.

---

### Task 10: Hardening — budgets, Windows, docs, by-eye checks

**Files:**
- Create: `src-tauri/src/recording/perf_tests.rs` (committed `#[ignore]` tests `rec_perf_*`: a synthetic call through capture, live and the final pass, sampling Connect's CPU and peak memory), and `docs/superpowers/specs/2026-12-11-meeting-recording-results.md`.
- Modify:
  - `.ai-run/guides/architecture/architecture.md` (the recording module, the feature gate, `ECHO_COMPAT` line fix 0.10.1 → 0.10.7);
  - `.ai-run/guides/testing/testing-patterns.md` (fakes for detector, sources, reader and engine);
  - `THIRD-PARTY-NOTICES`;
  - `README.md` (Meeting recording section);
  - the plugins repo `README.md` (publishing to `codemie-ai/codemie-connect-plugins`).

- [ ] **Step 1:** Run `cargo test --release --lib rec_perf -- --ignored --nocapture --test-threads=1` on the Mac and the Windows laptop, and record every budget row of spec §13. Expected: all within budget; a miss blocks release and gets a fix commit in the owning task's module.
- [ ] **Step 2:** On Windows run `npm test`, `cargo test` and `cargo tauri build --bundles nsis`. Expected: PASS and an installer.
- [ ] **Step 3:** By eye on macOS, then Windows, in a debug build with a throwaway data folder (`CODEMIE_WORKSPACE_TEST_DIR`):
  - install the plugin from a local folder marketplace;
  - setup;
  - a real 1:1 call, a 5-person meeting, an ad-hoc call, Join & record;
  - headphones vs speakers;
  - an AirPods switch;
  - mute;
  - a screen share during recording, which must work first try;
  - sleep;
  - quit while recording;
  - Best of both on a meeting that also has a Teams transcript;
  - tasks not duplicated.

  Write the results into the results doc, with screenshots of both themes.
- [ ] **Step 4:** `make check`: PASS.
- [ ] **Step 5:** Commit: `docs(recording): record budgets, Windows run and by-eye results`.
- [ ] **Step 6:** Publishing is the owner's go-ahead only: creating the public GitHub repo `codemie-ai/codemie-connect-plugins`, pushing the plugins repo, and pushing or opening the Connect PR. Ask; don't do it unasked.
