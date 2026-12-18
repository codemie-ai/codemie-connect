# Tracked items Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A generic Track block: one stored `tracked_item` per conversation, moved by who replies, projected onto Inbox rows, counts and Today.
**Architecture:** New native module `automations/tracked.rs` holds the model helpers, the pure event classifier, item store functions and `current_stage`. The sync round applies items before matching; the Inbox projection writes row fields every reader uses.
**Tech Stack:** Rust (Tauri), vanilla JS UI, `node --test`, `cargo test`.
**Spec:** `docs/superpowers/tasks/2026-12-17-flow-blocks-tracked-state/spec.md` (read it; the plan does not repeat its rules).

Commit per task using the repository's existing convention. Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`. Rust: `cd src-tauri && PATH=$HOME/.cargo/bin:$PATH cargo test <filter>`; JS: `node --test ui/test/<file>`. Each task: write the named tests, see them fail, implement, see them pass. Regenerate contract fixtures with `UPDATE_CONTRACT_FIXTURES=1` and commit them in the task that changes the shape. Claude only through `FakeRunner`; no real mail or Teams; `live_*` not run.

## Global Constraints
- Fields added only when used (`skip_serializing_if`); untracked flows and rows serialize byte-identically (AC12); existing parity cases unchanged.
- Limits: stages 2–8 (≥1 `needs_us`, ≥1 `done`, unique ids, label 1–40); closing phrases ≤10, 1–100 chars; our side ≤20; triggers `mail_from`/`chat_from`/`channel_message` only.
- Item key = `prompts::conversation_key`; `inbox::thread_key` untouched. Items carry `connection_id`/`workspace_id`.
- Hidden: flow off, done >7 days, open with no message for 30 days. Done items deleted 7 days after `doneAt`.

## Review Focus
- Mail reply quoting "budget set" in history: own-text strip must drop it (Task 2 test).
- Same Teams display name, different `fromId`: not our side (Task 2 test).
- Their reply then my reply in one round: item ends waiting, no run (Task 4 test).
- Account switch: other connection's items invisible (Task 6 test).
- Held-back source whose item became done: dropped, `held_back` emptied (Task 4 test).

---

### Task 1: Track model, validation, `runs_claude()`

**Files:**
- Create: `src-tauri/src/workspace/automations/tracked.rs`
- Modify: `src-tauri/src/workspace/automations/mod.rs`
- Modify: `src-tauri/src/workspace/automations/rules.rs:32-60,924-940`
- Modify: `src-tauri/src/workspace/automations/describe.rs`
- Modify: `ui/test/fixtures/contract/automation-describe.json`
- Test: `src-tauri/src/workspace/automations/rules.rs`
- Test: `ui/test/fixtures/contract/automation.json`

**Interfaces — Produces:** `Track { stages: Vec<Stage{id,label,kind}>, on_my_reply/on_their_reply/on_our_side_reply/on_closing_phrase: Option<String>, our_side: Vec<Person{name, address: Option, user_id: Option}>, closing_phrases: Vec<String>, anyone_may_close: bool, critical: bool }` (camelCase serde); `StageKind::{NeedsUs,Waiting,Done}` (`needs_us|waiting|done`); `Automation.track: Option<Track>`; `Track::target(&self, Event) -> &Stage` (unset → first stage of kind per spec); `Automation::runs_claude(&self) -> bool`.

Test-first: yes — `track_validation_names_field` (1 stage, no done stage, dup id, 41-char label, unknown transition id, 11 phrases, 21 people, track on a `critical` trigger) each fail naming the field; `track_only_saves_without_prompt`; `old_record_round_trips_byte_identical`; `transition_defaults_pick_first_of_kind`.

- [ ] Write the tests, see them fail, implement, see them pass. Extend the builder schema until `describe.rs:1119` key parity passes.

### Task 2: Pure event classifier and person matching

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs`
- Modify: `src-tauri/src/workspace/twin/triage.rs:279`
- Modify: `src-tauri/src/workspace/automations/rules.rs:1990`
- Test: `src-tauri/src/workspace/automations/tracked.rs`

**Interfaces — Produces:** `is_pure_ack` made `pub(crate)`; `MessageIn.from_id: Option<String>` read from `fromId`; `enum Event { Ack, Closing, Mine, OurSide, Theirs }`; `classify(item: &TrackedItem, track: &Track, m: &MessageIn, text: &str) -> Event` in the spec's order; `own_text(m: &MessageIn) -> String` (mail: cut at the first `-----Original Message-----`, `From:` header line, `On … wrote:` or `\n-- \n`); `person_matches(p: &Person, m: &MessageIn) -> bool` (mail: address, case-insensitive; Teams: `user_id == from_id` only, never `sender_matches`).

Test-first: yes — `thanks_is_ack`, `closing_from_their_side_ignored_unless_anyone_may_close`, `closing_with_question_mark_ignored`, `quoted_history_phrase_ignored`, `teams_same_name_other_id_is_theirs`, `our_side_mail_matches_address`, `our_side_before_their_latest_is_not_our_side`.

- [ ] Write the tests, see them fail, implement, see them pass.

### Task 3: Item store: open, own, move, current stage

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs`
- Test: `src-tauri/src/workspace/automations/tracked.rs`

**Interfaces — Produces:** `TrackedItem` (spec fields; record kind `tracked_item`, id = conversation key, scoped like `decision`); `open_tracked(repo, conn, ws, flow: &Automation, key: &str, at: i64, source_id: &str) -> Result<Option<TrackedItem>>` (None when owned); `tracked_owner(repo, conn, ws, key) -> Option<String>`; `apply_messages(item: &mut TrackedItem, flow: &Automation, msgs: &mut [MessageIn]) -> bool` (sort `(at,id)`; skip `at < lastMessageAt` or `id == lastSourceId`; a non-ack clears the manual stage; `stageSince` changes only on a kind change; `doneAt` set to the message's `at` on entering a done-kind stage and cleared on leaving one); `current_stage(item, flow: Option<&Automation>, now: i64) -> Current { stage_id, kind, hidden, quiet }`.

Test-first: yes — `second_match_same_conversation_updates_item`, `owned_conversation_ignores_second_flow`, `same_round_tie_goes_to_name_then_id`, `readded_old_message_no_move`, `round_applied_twice_no_move`, `manual_stage_holds_through_ack`, `stage_since_unchanged_within_kind`, `closing_phrase_sets_done_at_and_their_reply_clears_it`, `hidden_when_flow_off_done_8d_or_quiet_30d`.

- [ ] Write the tests, see them fail, implement, see them pass.

### Task 4: Sync round: tracking pass, run gate, cleanup, prune

**Files:**
- Modify: `src-tauri/src/workspace/automations/engine.rs:549-731`
- Modify: `src-tauri/src/workspace/automations/rules.rs:1699-1890`
- Modify: `src-tauri/src/workspace/repository.rs:301-309`
- Test: `src-tauri/src/workspace/automations/engine.rs`
- Test: `src-tauri/src/workspace/automations/rules.rs`
- Test: `src-tauri/src/workspace/repository.rs`

**Interfaces — Consumes:** Task 3 functions, `runs_claude()`. Order per round: tracking pass (open/apply, outside `message_matches`; first-sync baseline still applies) → skip set = tracked keys not ending in `needs_us` → `match_event_batch(.., skip: &HashSet<String>)` drops them on the new (:1699), held-back (:1855-1890) and unanswered (:1847) paths before cooldown, cap or held-back are touched → a flow with `!runs_claude()` never starts a run. The 7-day done deletion runs every round outside the new-message block (:599). `prune_messages` spares each open item's `lastSourceId`.

Test-first: yes — `track_only_flow_opens_item_without_run` (FakeRunner sees 0 calls), `their_then_my_reply_same_round_no_run`, `closing_phrase_drops_held_back_source_without_cooldown`, `unanswered_reoffer_skipped_when_waiting`, `quiet_round_deletes_old_done_items`, `baseline_round_opens_nothing`, `prune_spares_open_item_last_source`.

- [ ] Write the tests, see them fail, implement, see them pass.

### Task 5: Manual move operation and Inbox Done/Waiting

**Files:**
- Modify: `src-tauri/src/workspace/models.rs:85-133`
- Modify: `src-tauri/src/workspace/mod.rs:2042,3588-3628`
- Modify: `src-tauri/src/workspace/automations/engine.rs:739-843`
- Test: `src-tauri/src/workspace/automations/engine.rs`
- Test: `src-tauri/src/workspace/mod.rs`

**Interfaces — Produces:** `Operation::TrackedMove` routed to `automation_op`, input `{itemId, stageId}` or `{itemId, done: true}`; checks the stage exists in the owner flow; writes only `manualStageId`, `manualAt`, `doneAt`; fenced on `expected_revision`; `STATE_LOCK` before the repository; existing caller check. `set_manual_first(item, flow, kind: StageKind, now)` is shared with Inbox Done/Waiting on a tracked conversation (they still do what they do today). `automation_op` deletes a flow's items on delete or when `track` is removed.

Test-first: yes — `tracked_move_rejects_unknown_stage`, `tracked_move_stale_revision_refused`, `tracked_move_writes_only_manual_fields`, `inbox_done_on_tracked_sets_first_done_stage`, `deleting_flow_releases_conversation`, `switched_off_owner_keeps_item`.

- [ ] Write the tests, see them fail, implement, see them pass.

### Task 6: Native projection and count

**Files:**
- Modify: `src-tauri/src/workspace/inbox.rs:23-446,497-545`
- Modify: `src-tauri/src/workspace/mod.rs:2831-2854`
- Modify: `src-tauri/src/workspace/automations/engine.rs:673-677`
- Modify: `ui/test/fixtures/attention-parity.json`
- Test: `src-tauri/src/workspace/inbox.rs`

**Interfaces — Consumes:** `current_stage`. `load_inputs` loads the current connection's items and flows; rows get `trackedItemId/trackedFlow/trackedStage/trackedKind`, plus `trackedHidden`/`trackedQuiet` (each written only when true); only the `lastSourceId` row of a non-hidden item takes the stage lane (`reply`/`critical`, `waiting`, none); a decision wins only when newer than `openedAt` and `manualAt`; tracked critical sets `criticalRule: "tracked:<flowId>"` and is skipped by incident creation and the Critical-trigger set. `attention_count` counts a tracked row by kind, once per conversation key, ignoring `threadAnswered`, `isMine`, `acknowledgedAt`, and skips `trackedHidden` rows.

Test-first: yes — the three AC15 parity cases fail in `attention_count_matches_the_shared_fixture` first; `older_rows_keep_lane_last_row_reply`, `old_decision_loses_newer_wins`, `other_connection_items_ignored`, `tracked_critical_no_incident_no_trigger`, `hidden_item_row_has_no_lane_and_no_count`, `untracked_rows_unchanged`.

- [ ] Write the tests, see them fail, implement, see them pass. Regenerate snapshot fixtures that carry the new fields.

### Task 7: Delta re-projection

**Files:**
- Modify: `src-tauri/src/workspace/changes.rs:19-84`
- Create: `ui/test/fixtures/contract/changes-tracked-move.json`
- Test: `src-tauri/src/workspace/changes.rs`
- Test: `ui/test/changes.test.mjs`

Test-first: yes — `tracked_item_write_touches_conversation`, `deleted_item_still_maps`, `automation_enabled_or_track_change_resets`, `automation_prompt_change_no_reset`.

- [ ] Write the tests, see them fail, implement, see them pass.

### Task 8: Window: count, badge, Tracked filter, Today

**Files:**
- Modify: `ui/workspace/selectors.js:29-78`
- Modify: `ui/workspace/view-inbox.js`
- Modify: `ui/workspace/view-today.js`
- Modify: `ui/workspace/store.js`
- Modify: `ui/test/browser/workspace-e2e.mjs`
- Test: `ui/test/attention-parity.test.mjs`
- Test: `ui/test/workspace.test.mjs`
- Test: `ui/test/today-controller.test.mjs`

**Interfaces — Consumes:** row fields from Task 6, `tracked_move` from Task 5 sent through `mutate`. Inbox badge `Flow · Stage` with a move menu; "Tracked" filter grouped by flow, `trackedQuiet` items marked quiet; Today compact Tracked section of `needs_us` rows per flow, each jumping to its conversation; `attentionMessages` and Today skip `trackedHidden` rows; the browser fake accepts `tracked_move`. Readers use row fields only.

Test-first: yes — parity cases pass in JS (`attentionMessages` mirrors Task 6); `tracked_filter_groups_by_flow`, `tracked_filter_marks_quiet`, `badge_move_sends_tracked_move_mutation`, `today_tracked_lists_needs_us_only_from_row_fields`, `today_and_count_skip_tracked_hidden`.

- [ ] Write the tests, see them fail, implement, see them pass.

### Task 9: Editor Track step and our-side picker

**Files:**
- Modify: `ui/workspace/view-automations.js:1427,1636,1826`
- Modify: `ui/workspace/automations-controller.js`
- Modify: `src-tauri/src/workspace/automations/describe.rs:98-174`
- Modify: `ui/test/fixtures/contract/automation-describe.json`
- Test: `ui/test/automations.test.mjs`
- Test: `ui/test/automations-controller.test.mjs`
- Test: `src-tauri/src/workspace/automations/describe.rs`

**Interfaces — Produces:** Track step only on the three triggers; prompt optional when `!runsClaude`; `automation_describe` adds `teamsPeople: [{name, userId}]` collected on demand from cached chat and channel `fromId` (no new permission); picker offers mail `people` and `teamsPeople`.

Test-first: yes — `track_step_round_trips_draft`, `track_hidden_for_schedule_trigger`, `our_side_picker_offers_mail_and_teams_people`, `describe_lists_teams_senders_by_id_dedup`.

- [ ] Write the tests, see them fail, implement, see them pass.

---
negative-constraints: no backfill (T4 baseline) · never key by `thread_key` / not changed (T3, T6) · one flow per conversation (T3) · not display-name matching (T2) · no Critical alerts/reminders/triggers (T6) · no run when item not needs-us or track-only (T4) · no new permission (T9) · decision storage unchanged (T5) · no notifications or task links (none emitted) · no real mail/Teams (header).
