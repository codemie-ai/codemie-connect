# Telling Calls Apart Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Recordings end with their own call and Record now never files a new call under a meeting still on the calendar. A killed AI run says it was stopped from outside.

**Architecture:** One-shot reads of the Teams call window (`TeamsUi::locate`, `timer_s`, `people`) feed the existing calendar match at call start, on a rejoin and on Record. A part's reader facts catch a window switch. Record and Record now answer `choose` when unsure, and the UI shows a chooser.

**Tech Stack:** Rust (Tauri 2), vanilla JS webview, node:test, the Playwright browser run.

**Spec:** `docs/superpowers/specs/2026-12-15-telling-calls-apart-design.md`

## Global Constraints

- No full `cargo test` on this Mac. Use targeted `cargo test --lib <module>` runs and CI. Never `cargo test live_`.
- The repo is public: no company or client names.
- An unknown window read keeps today's behaviour.
- Each commit ends with the Co-Authored-By line.

## Review Focus

- Teams' compact view: a different title, same timer. It must never cut a recording.
- A real drop and rejoin of the same meeting stays one recording.
- Join & record's arm keeps its meeting, whatever the window says.
- The tray's Record now while unsure opens the window's chooser and never records into a guess.
- A run Connect cancelled or timed out keeps its own class and message.

---

### Task 1: Killed runs say so
**Files:** `src-tauri/src/ai/runner.rs` (unix `run_one`), `src-tauri/src/ai/stream.rs`.
- [ ] Pure `stopped_from_outside(signal: Option<i32>) -> bool` and `KILLED_MESSAGE`. Tests: a signal → true, none → false.
- [ ] `run_one` keeps `child.wait()`'s status. On an `Err` of class `Failed` with a signal, set the message to `KILLED_MESSAGE`. Every failed run logs `ai: run ended without an answer (<status>, <ms> ms): <stderr tail, one line, ≤400 chars>`.
- [ ] A unix runner test with a stand-in that runs `kill -9 $$` (CI).

### Task 2: Read the call window at call start
**Files:** `src-tauri/src/recording/mod.rs`, `matching.rs`.
- [ ] `CallSeen {title, began, people}` and `Recorder::read_call(now) -> Option<CallSeen>`, which needs the reader setting on. `CallInfo.window: Option<String>` (serde skip).
- [ ] `call_started` reads before its turn and passes the title and `began` to `meeting_for_call`. `Other`/`Unmatched` with a title name the ad-hoc call from the window (`clean_title`).
- [ ] Tests with `FakeUi`: a title naming the meeting → the meeting; another title → an ad-hoc call titled from it; unreadable → time match.

### Task 3: Rejoin needs the same call
**Files:** `detect/mod.rs`, `watch.rs`, `mod.rs`.
- [ ] `CallEvent::Resumed { released }` when held again after a release of at least `RELEASE_MS`, inside the grace. Tracker tests.
- [ ] `Recorder::call_resumed(released, now)`: read the window; when it's a different call (`same_call` false), `call_ended(released)` then start the new call. Tests: same title stays one part; another title closes at the release and starts a new call; an older timer with another title stays one.

### Task 4: Window switch while recording
**Files:** `mod.rs` (`call_tick`), `watch.rs`.
- [ ] Each second, with a Teams-call part recording, read the reader's `wiring.call`. A different title and `began` after the part's start → close at `began`, then start a new call. Tests: compact view (same timer) never cuts; a new title with a new timer cuts.

### Task 5: Record and Record now ask when unsure
**Files:** `mod.rs`, `setup.rs` (`act`), `workspace/mod.rs` (tray).
- [ ] `record_now`/`record_any` return `Option<Choose>`. `act` adds `choose` and takes `asNew`. The tray emits `recording:choose` and shows the window.
- [ ] Tests: a Zoom call with a meeting on → choose; `asNew` → ad-hoc; `meetingId` → that meeting; a confirmed Teams call → no ask; Join & record's arm → no ask.

### Task 6: The chooser in the window
**Files:** `ui/workspace/view-recorder.js`, `recording-settings-controller.js`, the event wiring, `workspace.css`.
- [ ] "What are you recording?": the new call, the meetings, Cancel. It opens from the op's answer and from `recording:choose`.
- [ ] node tests for the view and the controller. Browser flow: Record now with a meeting on → chooser → New call.

### Task 7: Docs and gates
- [ ] Results doc: known limits and checks. `npm test`, `cargo fmt --check`, targeted `cargo test --lib recording:: ai::`, clippy, the browser run.

### Task 8: Real app
- [ ] Build Connect Test. With Teams "Meet now" calls, check: a new call right after a recorded one is a new recording; Record now during a scheduled meeting asks; a killed run shows the new message. Screenshots, both themes for the chooser.
