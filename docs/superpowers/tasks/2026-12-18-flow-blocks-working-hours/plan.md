# Response limits in working hours: Implementation Plan

> **For agentic workers:** use superpowers:subagent-driven-development or superpowers:executing-plans to carry out this plan one task at a time. Steps use the `- [ ]` checkbox syntax.

**Goal:** Add workspace working hours, a per-flow response limit on tracked items (time chip, "30 min left" and "Overdue" notifications), and a "mentions count at once" switch.

**Architecture:** One Rust working-time module serves the projection, the once-a-minute deadline check and free slots. `tracked.rs` stores the clock start (`needsUsSince`), and its single deadline reader feeds both the projection and the check. The window only sums the projected spans.

**Tech stack:** Rust (chrono, chrono_tz, serde) and vanilla JS views with `node --test`.

**Spec:** `docs/superpowers/tasks/2026-12-18-flow-blocks-working-hours/spec.md`. Research is in `technical-analysis.md` in the same directory.

## Global Constraints

- Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.
- Run cargo from `src-tauri/` with `PATH=$HOME/.cargo/bin:$PATH`. Full test runs need `ZDOTDIR` set to an empty directory, outside the sandbox. Do not run the `live_*` tests.
- No test sends real mail, Teams messages or OS notifications. Use `FakeRunner` and the existing fakes.
- New record fields use `skip_serializing_if`, so stored items without them stay byte-stable. Rows without a limit carry no new fields.
- A changed response shape requires regenerating the contract fixtures (`UPDATE_CONTRACT_FIXTURES=1`, see `.ai-run/guides/testing/testing-patterns.md`) and committing them in the same task.
- Limit bounds: 15 to 2400 working minutes. Default hours: Mon–Fri 09:00–18:00. Days are ISO numbers, 1 = Monday to 7 = Sunday. Horizon: 3 years. "Near" is 30 minutes before the due moment. Window-end grace: 5 minutes.
- Commit after each task, following the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`).

## Review Focus

- A daylight-saving day inside a span: the deadline moves by working minutes, not by wall-clock hours (Task 1 test).
- An app closed overnight: the moment arrives at 07:30 before work starts and nothing is sent until 09:00. "Near" is skipped once the item is overdue (Task 6 test).
- A limit edited while items are open: the new due moment gives a new job key, so the user is warned again (Task 6 test).
- Inbox Done, then the client writes again days later: the item is not overdue on arrival (Task 3 test).
- An our-side colleague @mentions the user: the item needs us, it is not done (Task 4 test).

---

### Task 1: The WorkingHours type, the working-time function and the setting

**Files:**
- Create: `src-tauri/src/workspace/working_hours.rs`
- Modify: `src-tauri/src/workspace/mod.rs` (add the `mod` declaration; `settings_update` near `:2098-2103`)
- Modify: `src-tauri/src/workspace/models.rs:271-330` (`Settings` and its `Default`)
- Test: `src-tauri/src/workspace/working_hours.rs` (`#[cfg(test)]`), `src-tauri/src/workspace/mod.rs` tests

**Interfaces (produces):**
```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingHours { pub days: Vec<u8>, pub start: String, pub end: String } // Default: [1..=5], "09:00", "18:00"
pub struct Deadline { pub due_at: i64, pub near_at: Option<i64> } // near_at is None when limit_mins <= 30
pub const GRACE_SECS: i64 = 300;
pub fn validate(h: &WorkingHours, field: &str) -> Result<()>;          // names `field`, e.g. "workingHours.days"
pub fn deadline(h: &WorkingHours, zone: Tz, start: i64, limit_mins: i64) -> Option<Deadline>;
pub fn spans(h: &WorkingHours, zone: Tz, from: i64, to: i64) -> Vec<(i64, i64)>;
pub fn sendable(h: &WorkingHours, zone: Tz, moment: i64, now: i64) -> bool; // inside hours, or moment <= now < moment + GRACE_SECS
```
`Settings.working_hours: WorkingHours` is always serialized, because the window reads it.

- [ ] **Write the failing tests.** Each of these sets a deadline from a start time and a limit, with Kyiv as the zone and the default hours:
  - `deadline_spans_night_and_weekend`: Friday 16:00 + 240 min gives Monday 11:00.
  - `deadline_across_dst`: the last Sunday of March and of October, still 9 h of working time per day, with the due moment's wall-clock time correct.
  - `start_before_inside_after_hours`: 07:00 counts from 09:00, and 19:00 counts from 09:00 the next working day.
  - `near_is_30_min_before_and_absent_at_30`.
  - `due_at_window_end`: 14:00 + 240 gives 18:00 that day. `sendable` is true at 18:04 and false at 18:06.
  - `no_working_minute_returns_none`: empty days.
  - `validate_rejects_empty_days_and_start_not_before_end`.
  - In `mod.rs`, `settings_update_validates_working_hours`: an error that names the field, and a valid value is saved.
- [ ] Run `cargo test working_hours settings_update`. The tests are expected to fail because the module does not exist.
- [ ] **Implement.**
  - Walk forward from one working window to the next. Build each window with `local(zone, day, min)` the way `slots.rs` does, and stop at the 3-year horizon.
  - `settings_update` reads `data["workingHours"]`, deserializes it, calls `validate(.., "workingHours")` and then assigns it.
  - Settings blobs saved without the field load the default (`#[serde(default)]` is already on `Settings`).
- [ ] Run the tests again until they pass. Then regenerate the contract fixtures that carry settings (`changes-since.json`, `changes-tracked-move.json`) and add `workingHours` to `ui/test/fixtures/workspace-fixture.mjs:141`.

Test-first: yes — the working-time tests above (a night and weekend, DST, before/inside/after hours, the 30-minute boundary, the window end, no working minute) and the native settings validation (AC10, AC12).

### Task 2: Track fields and their validation

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs:59-79` (`Track`), `:530-595` (`validate`)
- Test: `src-tauri/src/workspace/automations/tracked.rs` tests; `ui/test/fixtures/contract/automation*.json`, `automation-describe.json` if they are regenerated

**Interfaces:**
- Consumes: Task 1's `WorkingHours` and `validate`.
- Produces these `Track` fields:
  - `limit_mins: Option<i64>`
  - `working_hours: Option<WorkingHours>`
  - `mentions_at_once: bool`, skipped when false

  It also produces `pub fn hours_in_effect<'a>(t: &'a Track, ws: &'a WorkingHours) -> &'a WorkingHours`.

- [ ] **Write the failing tests:**
  - `track_limit_bounds`: 14 and 2401 fail on `track.limitMins`, and 15 and 2400 pass.
  - `track_override_validated`: fails on `track.workingHours.days`.
  - `mention_switch_rejected_on_mail`: fails on `track.mentionsAtOnce`.
  - `old_track_serializes_unchanged`: the round trip of a track without the new fields is byte-equal.
  - `override_replaces_workspace_hours` (AC8).
- [ ] Run `cargo test tracked::`. The tests are expected to fail.
- [ ] Add the fields and the validation rules. "A limit or switch on a flow without `track`" cannot be represented natively, so the editor enforces it in Task 9. Run the `describe.rs:1119` key-parity test and regenerate the automation fixtures only if their output changes.

Test-first: yes — the bounds, override, mail-trigger and byte-stability tests (AC8, AC10, AC11).

### Task 3: The stored clock start and the one deadline reader

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs`. The changes cover `TrackedItem` (`:120-136`), `open_tracked` (`:222-231`), `apply_messages` (`:286-300`), `set_manual` (`:338-355`), `reconcile_for_flow` (`:409-428`), and a new function next to `current_stage` (`:310`).
- Test: `src-tauri/src/workspace/automations/tracked.rs` tests

**Interfaces (produces):**
- `TrackedItem.needs_us_since: Option<i64>` (`needsUsSince`, skipped when it is None).
- `pub fn clock_start(item: &TrackedItem, flow: Option<&Automation>, now: i64) -> Option<i64>`. It returns `Some(needs_us_since.unwrap_or(stage_since))` only while `current_stage` is a needs-us stage that is not hidden.
- `pub fn tracked_deadline(item, flow: Option<&Automation>, ws: &WorkingHours, zone: Tz, now: i64) -> Option<(i64 /*clock start*/, Deadline)>`. It returns None when the flow has no `limit_mins`.

- [ ] **Write the failing tests:**
  - `follow_up_does_not_move_clock`.
  - `manual_move_into_needs_us_starts_clock_now`.
  - `manual_done_then_their_message_starts_clock_at_message`. The item is not overdue at that message's time.
  - `undo_inbox_done_keeps_clock`.
  - `absent_field_falls_back_to_stage_since`.
  - `waiting_or_hidden_has_no_deadline`.
- [ ] Run `cargo test tracked::`. The tests are expected to fail.
- [ ] **Implement.** Every mutator compares the shown kind before and after the change, where "shown" means the manual stage when one is set, else the stored stage. It writes `needs_us_since` only when that kind changes from something else into NeedsUs:
  - `m.at` for a message;
  - `now` for a manual move or a reconcile;
  - `at` in `open_tracked`.

  `undo_manual_done` writes nothing.

Test-first: yes — the clock-start cases of AC2 and the needs-us-only rule.

### Task 4: Mentions count at once

**Files:**
- Modify: `src-tauri/src/workspace/automations/rules.rs:1729-1763` (`trigger_fires`, plus a new shared predicate)
- Modify: `src-tauri/src/workspace/automations/tracked.rs:46-55` (`Event`), `:86-103` (`target`), `:268` (`apply_messages`), `:494-516` (`classify`)
- Modify: `src-tauri/src/workspace/automations/engine.rs:126` (pass `batch.me_aliases`)
- Test: `src-tauri/src/workspace/automations/rules.rs` and `tracked.rs` tests

**Interfaces:**
- Produces `pub fn mentions_me(m: &MessageIn, aliases: &[String]) -> bool`, which is `m.mentions_me || matches_name_alias(&m.mention_text, aliases)`. Both the `mention_or_name` filter and the switch use it.
- Produces `Event::Mention`, which targets the first needs-us stage.
- `classify` and `apply_messages` gain the parameter `aliases: &[String]`.

- [ ] **Write the failing tests:**
  - `mention_bypasses_keywords_and_senders_not_channel`: opens on a watched channel and does not open on another channel.
  - `our_side_mention_needs_us`.
  - `ack_with_mention_is_ack`.
  - `mention_already_needs_us_keeps_clock`, which uses Task 3.
  - `switch_off_unchanged`.
- [ ] Run `cargo test rules:: tracked::`. The tests are expected to fail.
- [ ] **Implement.**
  - In `trigger_fires`, when `a.track` has `mentions_at_once` and `mentions_me` is true, evaluate `message_matches` with empty `senders` and `keywords`. First confirm that `sender_matches` treats an empty list as "any". The selector and the surface still apply.
  - In `classify`, the order becomes: ack, closing, mine, then `Mention` (when the switch is on, the message is not mine and `mentions_me` holds), then our side, then theirs.

Test-first: yes — the mention bypass, our-side precedence, acknowledgement and clock tests (AC6).

### Task 5: Projected deadline fields and a reset on an hours change

**Files:**
- Modify: `src-tauri/src/workspace/inbox.rs:28-68` (`load_inputs` and `InboxInputs`), `:296` (`now_ts`), `:532-543` (the tracked fields)
- Modify: `src-tauri/src/workspace/repository.rs:68-78` (`scope_hash_of`)
- Test: `src-tauri/src/workspace/inbox.rs`, `src-tauri/src/workspace/changes.rs` tests; the tracked contract fixtures

**Interfaces:**
- Consumes Task 3's `tracked_deadline`.
- `InboxInputs` gains `hours: WorkingHours`, `zone: Tz` and `now: i64`. `load_inputs` fills them from `repo.settings()` and `now()`, and the projection uses `inputs.now` in place of `now()`.
- Rows of a flow with a limit gain:
  - `trackedDueAt`;
  - `trackedClockStart`;
  - `trackedSpans` as `[[s, e], ...]`, built with `spans(clock_start, max(due, now) + 7 days)`.

- [ ] **Write the failing tests:**
  - `limited_row_has_due_clock_spans`, with an injected `now`.
  - `unlimited_row_has_no_new_fields`.
  - `lanes_and_attention_unchanged_when_overdue`.
  - In `changes.rs`, `working_hours_or_zone_change_resets`.
- [ ] Run `cargo test inbox:: changes::`. The tests are expected to fail.
- [ ] **Implement.** `scope_hash_of` adds `{"zone": .., "hours": ..}` to its key only when either value differs from its default. This keeps today's hashes and fixtures unchanged. If `SnapshotScope` lacks the values, read them through `scope.settings`. Add a tracked-with-limit contract fixture case that pins `now`.

Test-first: yes — the projection fields, the no-limit stability case, the unchanged lanes, and the reset on an hours or zone change (AC1 native side, AC11, AC13).

### Task 6: The once-a-minute deadline check

**Files:**
- Modify: `src-tauri/src/workspace/automations/engine.rs` (new `tracked_deadlines_round`)
- Modify: `src-tauri/src/workspace/mod.rs:1139-1147` (call it when `ticks.is_multiple_of(60)`), `:2688-2690` (extract `fn quiet_or_focus(s: &Settings, now: i64) -> bool` and reuse it there)
- Test: `src-tauri/src/workspace/automations/engine.rs` tests

**Interfaces:**
- Produces a pure `fn deadline_jobs(items: &[TrackedItem], flows: &[Automation], s: &Settings, conn: &str, now: i64) -> Vec<Job>`. The caller `enqueue`s each job, and the unique key turns a repeat into a no-op.
- Each job is built with `new_job("notification", ..)`, due `now`:
  - key `tracked:<conn>:<conversationKey>:<dueAt>:near|over`;
  - payload title "30 min left" or "Overdue", with body = the item title;
  - `itemId` = `last_source_id`;
  - `automationId`;
  - `route: "inbox"`;
  - `notificationKey` = `tracked:<flowId>:near|over`.

- [ ] **Write the failing tests:**
  - `near_then_over_once_each`: two calls give one job per key.
  - `none_outside_hours_then_at_next_start`: after a closed night, nothing at 07:30 and both moments at 09:00, but "over" only, because near is skipped once overdue.
  - `held_during_focus_or_quiet`.
  - `none_when_not_needs_us_hidden_or_moved`: a changed limit produces a new key.
  - `no_near_when_limit_30`.
  - `window_end_grace`.
- [ ] Run `cargo test engine::`. The tests are expected to fail.
- [ ] Implement the pure function using `tracked_deadline`, `hours_in_effect` and `sendable`, and leave `deliver_notification` unchanged. The round takes the repository once and runs only for the active connection, in `PERSONAL`.

Test-first: yes — the near/over, working-hours gate, focus/quiet hold, AC5 skip, 30-minute limit and grace tests (AC4, AC5).

### Task 7: Free-slot proposals read the setting

**Files:**
- Modify: `src-tauri/src/workspace/slots.rs:15-26,60` (take `&WorkingHours` in place of `day_start_min`, `day_end_min` and the Mon–Fri check)
- Modify: `src-tauri/src/workspace/prompts.rs:28-29,900-908` (pass the settings hours, and delete the two constants)
- Test: `src-tauri/src/workspace/slots.rs` tests

- [ ] Write `free_slots_follow_working_hours`: with Tue–Sat 10:00–19:00, no Monday slots and Saturday slots up to 19:00. Existing tests pass with the default hours. Run the test and expect it to fail. Then implement the change and run it again until it passes.

Test-first: yes — `free_slots_follow_working_hours` (AC9 Rust side).

### Task 8: The window: Settings section, chip, Today and free time

**Files:**
- Modify: `ui/workspace/view-settings.js` (near `:339`: a Working hours section with days, start and end)
- Modify: `ui/workspace/app.js:2851` (a `'working-hours'` save through `mutate('settings_update', {workingHours})`)
- Modify: `ui/workspace/selectors.js` (new `trackedDeadline`)
- Modify: `ui/workspace/view-inbox.js:32,313` (the chip)
- Modify: `ui/workspace/view-today.js:108-125,241-248,359,409` (hours from `s.settings.workingHours`), `:474-478` (overdue first and the header)
- Test: `ui/test/workspace.test.mjs`, `ui/test/today-*.test.mjs`

**Interfaces:** `export function trackedDeadline(d, nowMs) -> null | { leftMins, overdueMins, amber, label, title }`.
- It works only from `trackedSpans`, `trackedDueAt` and `trackedClockStart`, summing how the spans overlap with `[now, due]` or `[due, now]`. It does no zone arithmetic.
- `label` is "<time> left" or "Overdue <time>".
- `title` is "Due <time>: <limit> working hours from <time>".

- [ ] **Write the failing tests:**
  - `trackedDeadline` covering left, amber under 30 minutes, overdue counted in working time across a projected night, and the title text.
  - The Today Tracked section orders overdue items first, and its header reads "N need us · M overdue".
  - Today's free time and "Workday over" follow 10:00–19:00 hours, and the default output is unchanged.
  - The Settings form posts `workingHours`.
- [ ] Run `node --test ui/test/workspace.test.mjs ui/test/today-*.test.mjs`. The tests are expected to fail.
- [ ] **Implement.** The chip refreshes on the existing once-a-minute `workspace:changed` nudge (`mod.rs:1145`). First confirm that the Inbox and Today views re-render on that event, and add a 60 s timer only if they do not. Days other than the setting's count as non-working in free time.

Test-first: yes — the selector, Today ordering and header, free-time and settings-save tests (AC1, AC3, AC7, AC9, AC13).

### Task 9: Editor fields on the Track step

**Files:**
- Modify: `ui/workspace/view-automations.js:1548,1562,1597,2314` (draft, `toAutomation`, form read and Track step markup), plus the editor validation
- Test: `ui/test/automations.test.mjs` (near `:2057`)

- [ ] **Write the failing tests:**
  - A draft round trip of `limitMins`, `workingHours` and `mentionsAtOnce`.
  - Fields that were never set are omitted, so old flows produce identical output.
  - The editor rejects a limit outside 15 to 2400, empty override days and a start that is not before the end, each message naming its field.
  - The mention switch is hidden on a mail trigger, and the fields are hidden when tracking is off.

  Run the tests and expect them to fail, then implement and run them until they pass.

Test-first: yes — the editor round trip, omission and validation tests (AC8, AC10 editor side).

## Negative-constraint pass

- No queued future notification jobs. Task 6 enqueues jobs due now only.
- No JS working-time math. Task 8 only sums the projected spans.
- No re-derivation of the clock start in each reader. Task 3's `clock_start` and `tracked_deadline` are the only readers.
- Overdue does not change lanes, the menu-bar count or Critical. Task 5 tests this.
- No limits on waiting or done stages. Task 3 tests this.
- No per-flow time zone. Task 2's override covers days, start and end only.
- No shifts past midnight. Task 1's validation enforces this.
- No holidays.
- `unansweredMins` and the SLA template are untouched by every task.
- Working hours do not suppress other notifications. Task 6 gates only its own jobs, and `deliver_notification` is unchanged.
- The CR-008 task half is not built.
- No real mail, Teams messages or OS notifications. Every test builds jobs only.
