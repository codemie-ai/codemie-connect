# Technical Research

**Task**: calendar meetings out-of-office
**Generated**: 2026-12-30
**Research path**: filesystem

---

## 1. Original Context

"check implemetation correctness". What is being checked: an uncommitted fix (see `git diff` against HEAD on branch fix/leave-not-counted-as-meeting) for the user's request "Fix that vacation or any leave counts as a meeting in this app". Acceptance criteria: a calendar entry that is leave (Outlook showAs "oof") is not counted or treated as a meeting anywhere in the app (counts, time in meetings, Up next, Meetings page, reminders, recorder, automations, AI/plugin outputs that speak of meetings); it still shows on the calendar and still blocks free time; real meetings are unaffected. Sweep every consumer of calendar events in ui/ and src-tauri/src/ (not only the ones the diff touched) and report which treat an event as a meeting and whether the diff covers them. Known and deliberately left alone: twin/engine.rs has_active_calendar_call (pause autopilot in calls) still treats a timed leave as a call.

---

## 2. Codebase Findings

### Existing Implementations

No shared "is this a meeting" predicate exists. Each consumer filters `event` records itself. The leave test is `showAs == "oof"`: `isLeave` (`ui/workspace/calendar-model.js:164`) in JS, inline literals in Rust.

**A. Covered by the diff**

| Consumer | Where | Feeds |
|---|---|---|
| `todayModel` `meetings` list | `ui/workspace/view-today.js:121-130` | day summary, "Meetings left", "In meetings", Up next / Happening now / Next, tomorrow's first |
| `meetingLike` | `ui/workspace/meetings-model.js:240`, applied at `:408` only when the event has no meeting record | Meetings page, nav badge (`shell.js:125`), Today "From your meetings", calendar transcript badges and legend counts, event dialog "Transcript & notes", meeting settings previews, picker |
| `attended` | `src-tauri/src/workspace/meeting_alert.rs:396` | via `alertable`: meeting popup, `events_now` (`mod.rs:232`); via `calendar_now` (`mod.rs:239`): Record now / call-to-meeting matching |
| `active_calendar_event` | `src-tauri/src/workspace/automations/rules.rs:1311` | `meeting_soon`, `meeting_ended` automation triggers |

**B. Treats a leave as a meeting, not covered by the diff**

| Consumer | Where | What happens with a leave | Needs |
|---|---|---|---|
| AI context `calendarToday`, `calendarWeek`, `calendarPrep` | `automations/context.rs:796`, `:1266`, `:1306` | filters only allDay, cancelled, declined. A timed leave goes to the model. `prompts.rs:253` calls these "today's meetings, upcoming meetings ... or the week's meetings". Neither `event_block` nor the prep block writes `showAs`, so the model sees only title, time and people. Used by the preset automations at `view-automations.js:107,118,129,181,201` | timed oof |
| Plugin event `meeting_soon` | `workspace/plugin_data.rs:444` (`announce_meetings`, called `mod.rs:1138`) | filters only `cancelled`. Leave (timed or all-day) starting within 10 min is announced as a meeting. Declined and all-day are not filtered either | any oof |
| Plugin sources | `plugins/services/echo_read.rs:92,132` | every `event` record has `kind: "meeting"` | any oof |
| Top-bar recorder | `ui/workspace/recorder-model.js:32` (`teamsMeetings`), used `:85` and `:121` | a leave entry appears under "Teams meetings today" (`view-recorder.js:113`) and can put the top bar into the `soon` state | oof with Teams link or `isOnlineMeeting` |
| Menu bar / tray upcoming | `workspace/mod.rs:892` (`teams_coming_up`, used `:3553`) | listed as a coming Teams meeting. Filters only the link and `cancelled` | oof with a Teams `joinUrl` |
| Transcript watch and round | `meetings/watch.rs:75` (`teams_meeting`), used by `meetings/round.rs:61,202,288` | Teams is asked for a transcript; `meetings/save.rs` `run_transcript_check` then stores a `meeting` record. With a record, `meetings-model.js:408` skips `meetingLike`, so the leave shows on the Meetings page and in its counts; `meeting_transcript_ready` and analytics work from these records | timed oof with `joinUrl` |
| Meeting records that already exist | `meetings-model.js:408` | a leave with a stored record (made before the fix, or by the row above) still shows | stored record |

**C. Other event readers**

- Free time, unchanged and still blocked by leave: `freeSlots` / `blocksWorkday` (`calendar-model.js:167,177`), `slots.rs:32,44`, draft `freeSlots` (`prompts.rs:771`).
- Calendar display, unchanged: `view-calendar.js` grid, month, agenda, mini-month busy days; Today's Schedule (`view-today.js` `scheduleCard` uses `timed`).
- Reminders: the popup is in A. "Remind me" (`view-calendar.js:333` in the event dialog; `mod.rs:2455` `event_reminder`) is user-chosen and works for any event. Up next no longer offers it for leave.
- Diagnostic only: `status-smoke.js:83` `todayEvents.timed` still counts leave (`remaining` does not).
- Left alone by the task: `twin/engine.rs:1131`.
- By meeting id only, no classification: `tasks-model.js:80,363`, `plugin_calls.rs:235` (records with folders), `recording/setup.rs:449`, `mod.rs:246`, `automations/run.rs:185`.

### Decisions Already in the Code

- Leave is `showAs == "oof"` only (`calendar-model.js:164`, `meeting_alert.rs:401`, `rules.rs:1316`). Leave entered as `busy` or `free` is treated as before. Reason: the task defines it so.
- All-day events are already excluded from meeting counts and triggers (`meetings-model.js:240`, `meeting_alert.rs:401`, `eventsOnDay` split). What the diff newly changes is timed oof, including multi-day timed spans (`calendar-model.js:108-126`).
- A stored meeting record overrides the event filter on the Meetings page (`meetings-model.js:408`).
- AI context, plugin, tray, recorder-menu and transcript-watch filters are each separate copies of the "attended" rule and do not call `attended`.
- Sync keeps `showAs` verbatim from Graph (`graph.rs:1058` `$select`, `:1919`).

### Task Statements Checked Against the Code

- "Not treated as a meeting anywhere": contradicted by every row of table B.
- "Still shows on the calendar": holds.
- "Still blocks free time": holds (`view-today.js:126` passes `timed`, which includes leave; `slots.rs:32`).
- "Real meetings are unaffected": holds for the changed predicates; each only adds an oof exclusion.
- `has_active_calendar_call` still treats timed leave as a call: holds (`twin/engine.rs:1131-1160`, excludes only cancelled, all-day, declined, free).
- Graph reports leave as `showAs: "oof"`: the repository uses that value in its filters and tests; nothing here records a live Graph response.

### Consumers of Changed Contracts

- `attended`: `alertable` (`meeting_alert.rs:391`) and `calendar_now` (`mod.rs:241`). `alertable`: `due` `:429`, popup refresh `:553`, `event_card` `:712`, `events_now`. All intend the new exclusion.
- `active_calendar_event`: `upcoming_meetings`, `ended_meetings`, called at `automations/engine.rs:332,355`.
- `meetingLike` / `meetingItems`: `view-calendar.js:332` still shows "Show in Meetings" for any non-all-day event with `joinUrl` or `isOnlineMeeting`. For a leave with no record, `meetingItems` now omits it, so `meetings-controller.js:364-368` toasts "This meeting is no longer in your calendar." The diff introduces this.
- `todayModel`: new `meetings` field; `timed` unchanged. Readers: `view-today.js` and `status-smoke.js`. `current`, `upcoming`, `remaining`, `busyMinutes` now exclude leave, as they expect.
- No native response shape changed, so no contract fixture is affected.

### Architecture and Layers Affected

- Webview view models (`ui/workspace`), native alert/recorder matching and automation triggers. Not changed: AI context builder, plugin services, tray, transcript watch.

### Integration Points

- Microsoft Graph calendarView (source of `showAs`); plugins (`meeting_soon`, sources); Claude runs (calendar context sections); Teams transcripts.

### Patterns and Conventions

- Predicates over `record.data` (`cancelled`, `allDay`, `response`), one per module; inline `#[cfg(test)]` or sibling tests; `node:test` over snapshot fixtures.

---

## 3. Documentation Findings

### Guides and Architecture Docs

`.ai-run/guides/` covers architecture, development, testing and quality gates. A search for leave / out-of-office / oof terms found no guide text about leave.

### Architectural Decisions

None recorded for leave. Doc comments in the diff state the new rule at `meeting_alert.rs:394`, `mod.rs:230,236`, `rules.rs:1319,1340`, `calendar-model.js:163`.

### Derived Conventions

`CLAUDE.md`/`AGENTS.md`: minimal changes; comments only where needed.

---

## 4. Testing Landscape

### Existing Coverage

- Added: `ui/test/workspace.test.mjs:611` (todayModel counts, free time, Meetings page), `rules.rs` `leave_neither_starts_nor_ends_as_a_meeting`, an oof case in `meeting_alert/tests.rs` `only_teams_meetings_pop_up`.
- Run during this research: `node --test ui/test/workspace.test.mjs ui/test/status-smoke.test.mjs` 168 pass; `cargo test --lib` filtered to leave_neither, only_teams_meetings_pop_up, calendar_now, free_slots 9 pass; `cargo fmt --check` clean. Full suite and clippy not run.

### Testing Framework and Patterns

`node:test` (`npm test`), `cargo test`; full gate `make check`.

### Coverage Gaps

No leave case for: rendered Today text and stats, `tomorrowFirst`, `calendar_now` (covered only through `attended`), AI calendar sections, `announce_meetings`, plugin sources, recorder menu, tray, transcript watch, event dialog actions, a leave with a stored meeting record.

---

## 5. Configuration and Environment

### Environment Variables

None involved.

### Configuration Files

None involved.

### Feature Flags and Deployment Concerns

Recorder surfaces exist only with the `recording` feature; transcript watch only with transcript permissions.

---

## 6. Risk Indicators

- Gaps, any timed leave: AI `calendarToday/Week/Prep` (`context.rs:796,1266,1306`); plugin `meeting_soon` (`plugin_data.rs:444`) and sources `kind: "meeting"` (`echo_read.rs:132`).
- Gaps, leave with Teams link: recorder menu and `soon` pill (`recorder-model.js:32`), tray (`mod.rs:892`), transcript watch (`watch.rs:75`), whose stored record puts it back on the Meetings page.
- Existing meeting records for leave still show (`meetings-model.js:408`).
- Introduced by the diff: "Show in Meetings" on such a leave (`view-calendar.js:332`) toasts "no longer in your calendar".
- Accepted by the task: autopilot call pause (`twin/engine.rs:1131`).
- Speculative: excluding leave outright from AI sections would also remove the fact that the person is away from briefs.

---

## 7. Summary for Complexity Assessment

The diff covers Today, the Meetings page (events without a record), popup, recorder matching and meeting automations; calendar display and free time are intact. 168 JS and 9 targeted Rust tests pass; format is clean.

The "anywhere in the app" criterion is not met: AI context, plugin outputs, recorder menu, tray and transcript watch apply their own filters. Each is a small predicate change across `ui/workspace` and `src-tauri/src` (workspace, automations, meetings, plugins); none has a leave test.

---

## 8. External References

None named by the task.
