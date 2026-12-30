# Leave Is Not a Meeting Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Leave (Outlook `showAs: "oof"`) is not counted or treated as a meeting anywhere in the app.

**Architecture:** Build on the uncommitted fix in the working tree (`git diff HEAD`); do not redo it. One leave predicate per language (Rust `meeting_alert::is_leave`, JS `isLeave`), applied to each remaining consumer.

**Tech Stack:** Rust (Tauri), plain JS, `cargo test`, `node --test`.

**Spec:** none; requirements are summarised below. Research: `technical-analysis.md` beside this plan.

Commit per task using the repository's existing convention.

## Acceptance criteria

- A leave entry is absent from meeting counts, reminders, automations, recorder menu and "soon" pill, tray, transcript watch, plugin `meeting_soon` and plugin sources, Meetings page and analytics meeting counts.
- AI calendar sections still include timed leave, labelled out of office and not a meeting.
- Leave stays on the calendar and schedule and still blocks free time; real meetings are unaffected.
- A leave record with a recording, transcript or notes stays reachable.
- No event dialog button leads to "no longer in your calendar".

## Global Constraints

- Follow `AGENTS.md` and `.ai-run/guides/`; surgical changes.
- Leave is `showAs == "oof"` only.
- Leave `twin/engine.rs` `has_active_calendar_call`, `slots.rs` and `freeSlots` unchanged.
- No native response shape changes, so no contract fixtures change.
- Known failures without this work: 7 Rust tests (`ai::` CLI discovery, `plugins::services::scripts`) and 2 clippy warnings (`analytics/app.rs`, `meetings/sources.rs`).

## Review Focus

- A leave record holding only settings or a `none` check: hidden (Task 3).
- A leave record with a transcript or recording but no notes: still listed and counted (Tasks 3, 4).
- "Vacation" entered as `busy`: still a meeting (Task 1).
- A record whose event left the calendar cannot be classified: still listed (Task 3).
- All-day leave never reached the AI calendar sections; it still does not (Task 2).

---

### Task 1: Native matching, tray, transcript watch and plugin outputs

**Files:**
- Modify: `src-tauri/src/workspace/meeting_alert.rs:394-402`
- Modify: `src-tauri/src/workspace/automations/rules.rs:1311-1317`
- Modify: `src-tauri/src/workspace/meetings/watch.rs:73-81`
- Modify: `src-tauri/src/workspace/mod.rs:891-916`
- Modify: `src-tauri/src/workspace/plugin_data.rs:278-284`
- Test: `src-tauri/src/workspace/meetings/watch.rs`
- Test: `src-tauri/src/workspace/plugin_data.rs`

**Produces:** `pub fn is_leave(event: &Record) -> bool` in `meeting_alert`.

Test-first: yes — a timed `oof` event with a Teams `joinUrl`, starting in 5 minutes, is not a `watch::teams_meeting`, not in `teams_coming_up`, not in `plugin_sources()`, and `announce_meetings` tells nothing; the same event as `busy` passes all four.

- [ ] Write those tests; run `cargo test --lib` (from `src-tauri/`) filtered to them; expect FAIL.
- [ ] Add `is_leave`; use it in `attended` and `active_calendar_event` in place of the inline literals, and exclude leave in `teams_meeting` (and its doc comment) and `teams_coming_up`.
- [ ] In `plugin_sources_of`, drop records with `kind == "event"` that are leave. This one filter covers `meeting_soon`, and the sources list, `source` by id and people. Leave `sources_changed` (`plugin_data.rs:425`) as is, so a plugin learns that an event turned into leave.
- [ ] Rerun the tests; expect PASS.

### Task 2: AI calendar sections label leave

**Files:**
- Modify: `src-tauri/src/workspace/automations/context.rs:731-734,1351-1354`
- Modify: `src-tauri/src/workspace/prompts.rs:253`
- Test: `src-tauri/src/workspace/automations/context.rs`

**Consumes:** `meeting_alert::is_leave`.

Test-first: yes — with `calendar_today`, `calendar_week` and `calendar_prep` on, a timed `oof` event's block contains `Status: out of office (leave), not a meeting`, a normal event's block does not, and an all-day `oof` event is absent.

- [ ] Write the test beside `calendar_today_lists_timed_meetings_of_the_local_day_only`; run it; expect FAIL.
- [ ] Push that exact line after `Title:` in `event_block` and in the `calendar_prep` block when `is_leave`. Do not filter leave out.
- [ ] Append to the `prompts.rs:253` bullet: an item with that status is time the person is away; do not count or list it as a meeting.
- [ ] Rerun `cargo test --lib calendar_`; expect PASS.

### Task 3: Recorder menu, Meetings page records and "Show in Meetings"

**Files:**
- Modify: `ui/workspace/recorder-model.js:32-40`
- Modify: `ui/workspace/meetings-model.js:239-240,408`
- Modify: `ui/workspace/view-calendar.js:327-333`
- Test: `ui/test/recorder.test.mjs`
- Test: `ui/test/workspace.test.mjs`

**Produces:** `export const isListed = (data, rec)` in `meetings-model.js`: for leave, true only when `rec.data` has a non-empty `docs`, `recordings` or `transcriptIds`, or has `imported` or `folder`; otherwise `!!rec || meetingLike(data)`.

Test-first: yes — a leave with a Teams link gives `recorderView` kind `idle` and empty `upcoming`; a leave with a `{state: 'none', template: 'x'}` record is not in `meetingItems` and its `eventActions` has no `meeting-open`; with `transcriptIds` or `recordings` it has both; a record without its event stays listed.

- [ ] Write the tests; run `node --test ui/test/recorder.test.mjs ui/test/workspace.test.mjs`; expect FAIL.
- [ ] Filter `isLeave` out in `teamsMeetings`; use `isListed` at `meetings-model.js:408`.
- [ ] In `eventActions`, for leave also require `isListed` with the event's meeting record.
- [ ] Rerun; expect PASS.

### Task 4: Analytics meeting counts

**Files:**
- Modify: `src-tauri/src/workspace/analytics/app.rs:149-153`
- Test: `src-tauri/src/workspace/analytics/app_tests.rs`

**Consumes:** `meeting_alert::is_leave`; the content rule of Task 3's `isListed`.

Test-first: yes — a contentless meeting record whose event is leave does not raise `outcomes.meetings`; one with `transcriptIds` does.

- [ ] Write the test; run `cargo test --lib analytics`; expect FAIL.
- [ ] Exclude from `Ledger.meetings` the records whose id is a leave event's id and that hold none of `docs`, `recordings`, `transcriptIds`, `imported`, `folder`.
- [ ] Rerun; expect PASS.
