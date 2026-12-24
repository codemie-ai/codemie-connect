# Outcome actions: tasks and who sends — Implementation Plan

**Goal:** Outcomes can add a conversation-linked task (closed when the tracked stage turns done) and can "Send automatically" through the existing gate; rules on Auto only draft in tracked conversations.
**Architecture:** Outcome fields in `rules.rs`; a typed `WorkflowGate` on `GatedReply` carries outcome id and run-decided holds into Stage 5; tasks link by `conversationKey`+`automationId`; completion lives in one `tracked.rs` save function.
**Spec:** `docs/superpowers/tasks/2026-12-21-flow-blocks-outcome-actions/spec.md` (read with this plan). Paths relative to `src-tauri/src/workspace/` unless `ui/`.

## Global Constraints
- Commit per task using the repository's existing convention.
- Cargo: `PATH=$HOME/.cargo/bin:$PATH cargo test --manifest-path src-tauri/Cargo.toml <filter>`, outside the sandbox. JS: `node --test ui/test/<file>.test.mjs`.
- `FakeRunner`, Graph endpoint fakes, browser fake only. No real mail/Teams; never run `live_*`.
- New fields `skip_serializing_if` default; old-shape records and fixtures byte-identical (AC8). Changed shapes: regenerate with `UPDATE_CONTRACT_FIXTURES=1` and commit the JSON in the same task.
- `tracked_item` and `automation_run` shapes do not change. Mode word is `auto_confident` only.

## Review Focus
- A reused check result (`CheckResult.reused`, `checks.rs:143-170`): yes/no counts as ran; `Error` is never reused, so it holds — pinned in Task 4.
- Chat `conversationId` may carry a `chat:` prefix: Task 8 reads a stored chat record first and builds its fixture from it.
- Outcome switched to "Ask me" while Stage 6 runs — pinned in Task 6.
- Decide returns no `confidence` — counts as 0 (Task 2) and holds (Task 3).
- Done task, outcome chosen again after the tracked item expired — found via task fields, not the item (Task 9).

---

### Task 1: Outcome fields and validation
**Files:**
- Modify: `automations/rules.rs:528-539` (Outcome), `automations/rules.rs:1182-1224` (validate)
- Modify: `automations/describe.rs` (builder schema)
- Test: `automations/rules.rs`, `automations/describe.rs`
- Modify: `ui/test/fixtures/contract/automation.json`, `ui/test/fixtures/contract/automation-describe.json`

**Interfaces — Produces:** `Outcome { approves_request: bool, add_task: bool }` (serde `approvesRequest`, `addTask`, skipped when false); `send_mode` accepts `ask_approval|auto_confident`.

Test-first: yes — `outcome_auto_refused_when_approves_request`, `outcome_auto_refused_on_channel_flow`, `outcome_auto_refused_with_knowledge_vault`, `outcome_auto_refused_with_extra_ref_dirs`, `add_task_refused_without_track`, `outcome_unknown_send_mode_refused` (each asserts the error names the field, e.g. `outcomes[0].sendMode`), `outcome_without_new_fields_round_trips_byte_identical`, existing `builder_schema_properties_are_automation_keys` (`describe.rs:1127`) fails until schema gains the two keys.

- [ ] Write tests; run, expect FAIL. Implement fields and rules in `validate`; add keys to the builder schema; regenerate fixtures; run, expect PASS.

### Task 2: Decide reports confidence and riskFlags for outcomes
**Files:**
- Modify: `prompts.rs:318` (`OUTCOME_SCHEMA` gains `confidence` and `riskFlags`), the Decide output parser at `prompts.rs:1428` (absent keys parse as `None` / `[]`), `automations/run.rs:226` (`OutcomeRun`), `automations/run.rs:335-349`
- Test: `prompts.rs` (`decision_schema_asks_for_an_outcome_id_or_null_a_reason_and_a_reply`, `prompts.rs:2838`), `automations/run.rs`
- Modify: `ui/test/fixtures/contract/automation-run-outcome.json`
- FakeRunner outcome replies checked against the new schema (keep them valid; add `confidence`/`riskFlags` only where a test needs them): `run.rs` tests `an_outcome_run_decides_with_the_outcome_schema_and_logs_the_decision` (`:3521`, asserts `prompts::schema(OUTCOME_SCHEMA)`), `no_outcome_or_an_unknown_one_prepares_nothing_and_logs_the_reason` (`:3595`), `a_second_mail_in_the_thread_is_told_the_earlier_outcome` (`:3637`), `an_outcome_run_never_decides_from_the_preview_and_gives_up_after_one_retry` (`:3711`), `contract_fixture_matches_a_real_outcome_run` (`:4647`), `run_outcome` helper (`:6286`) and its callers `:6303`, `:6381`, `:6405`, `contract_fixture_matches_a_real_outcome_approval` (`:6468`), `check_error_still_holds_outcome_approval` (`:6674`)

Test-first: yes — `outcome_decide_schema_requires_confidence_and_risk_flags` (system prompt contains `"riskFlags"`, `"confidence"`), `outcome_confidence_and_flags_reach_workflow_output`, `outcome_missing_confidence_is_none_and_counts_as_zero` (`confidence()` is `None`; `workflow_output(...).confidence == 0.0`).

- [ ] Write tests; FAIL. Parse both into `OutcomeRun`; return them from `confidence()`/`risk_flags()`; update the FakeRunner replies listed above as needed; regenerate; PASS.

### Task 3: WorkflowGate on GatedReply and automatic outcome mode
**Files:**
- Modify: `twin/engine.rs:174-193` (GatedReply), `twin/engine.rs:347-367` (`current_send_rule`), Stage 5 at `twin/engine.rs:3173-3213`, callers at `:2832`, `:2891`
- Modify: `automations/run.rs:559-630` (`plan_outcome_reply`), `:781-804` (`current_workflow_rule`), `:1424`
- Test: `automations/run.rs`

**Interfaces — Produces:**
```rust
pub(in crate::workspace) struct WorkflowGate { pub automation_id: String, pub outcome_id: Option<String>, pub hold: Option<String> }
// GatedReply gains: pub(in crate::workspace) workflow: Option<WorkflowGate>
fn current_send_rule(r: &Repository, wid: &str, conn: &str, rule: &CommRule, source: &Record, workflow: Option<&WorkflowGate>) -> Result<Option<CommRule>>
pub(in crate::workspace) fn current_workflow_rule(r: &Repository, rule: &CommRule, source: &Record, outcome_id: Option<&str>) -> Result<Option<CommRule>>
```
`plan_outcome_reply` uses `ActionMode::Auto` only when the chosen outcome is `auto_confident` and the workflow is enabled. Stage 5 tests `workflow.hold` first and holds with that reason. Rule id `workflow:<id>` stays on `twin_activity`.

Test-first: yes — one test per gate check on an `auto_confident` outcome mail (each asserts no POST to the faked Graph send endpoint and an approval card with the gate's existing reason): `auto_outcome_sends_when_all_checks_pass` (one POST; the `automation_run` record has `delivered` `reply_sent` and the chosen `outcomeId`), `auto_outcome_held_by_loop_guard`, `_by_hourly_cap`, `_by_daily_cap`, `_when_autopilot_disarmed`, `_when_workflow_off`, `_when_outcome_set_to_ask_me`, `_below_confidence_085`, `_with_missing_confidence`, `_with_risk_flag`, `_in_quiet_hours`, `_during_active_call`, `_without_mail_send_permission`, `_for_mailing_list`, `_for_large_recipient_list`, `_by_collision_lock`, `_by_stage6_newer_message` (reason "New messages arrived before the reply was sent"), `ask_approval_outcome_never_auto`, `gate_hold_reason_from_workflow_gate`.

- [ ] Write tests; FAIL. Implement; PASS. Keep the Twin path passing `None`.

### Task 4: Run-decided holds (checks, Reply-To, new recipients)
**Files:**
- Modify: `automations/run.rs:632-651` (beside `outcome_recipients`), `automations/run.rs:1394-1424`
- Test: `automations/run.rs`

**Interfaces — Consumes:** `WorkflowGate.hold`. **Produces:** `fn outcome_hold(checks: &[CheckResult], source: &Record, thread: &[Record], recipients: &[String], mention: Option<&Mention>) -> Option<String>`.

Test-first: yes — `auto_outcome_held_when_check_errored`, `auto_outcome_not_held_when_check_ran_and_failed`, `auto_outcome_reused_check_counts_as_ran`, `auto_outcome_held_when_reply_to_differs_from_from`, `auto_outcome_held_for_recipient_new_to_conversation`, `auto_outcome_mention_person_exempt_from_new_recipient_hold`. Each hold asserts no POST and the card carries the hold's own reason.

- [ ] Write tests; FAIL. Implement; PASS.

### Task 5: One body for approved and automatic outcome sends
**Files:**
- Modify: `twin/engine.rs:1404-1452` (`post_body`/`post_auto_body` for `MailOutcome`), gate post at `:3545`, `twin/digest.rs:1995`
- Consumes: `automations/mention.rs:23` `reply_html(text, mention, anchor_id)`
- Test: `twin/engine.rs`

Test-first: yes — `auto_outcome_body_has_mention_anchor_and_auto_reply_headers` (posted body = `reply_html` output with `anchorId` from `approval_fields`; `Auto-Submitted` and `X-Auto-Response-Suppress` present; explicit recipients; empty Cc), `approved_outcome_send_uses_reply_html` (unchanged output).

- [ ] Write tests; FAIL. Implement; PASS.

### Task 6: Outcome send mode bumps the send revision
**Files:**
- Modify: `automations/engine.rs:1047-1068` (`sends_changed`)
- Test: `automations/engine.rs`, `twin/engine.rs`

Test-first: yes — `outcome_send_mode_change_bumps_send_revision`, `outcome_approves_request_change_bumps_send_revision`, `auto_outcome_switched_to_ask_me_after_stage5_sends_nothing` (switch between Stage 5 and POST; `check_send_revision` stops it).

- [ ] Write tests; FAIL. Compare `sendMode` and `approvesRequest` by outcome id; PASS.

### Task 7: Settle as a deferred due time
**Files:**
- Modify: `automations/engine.rs:212-225` (`enqueue_run`)
- Test: `automations/engine.rs`

Test-first: yes — `auto_outcome_run_due_at_trigger_plus_settle_secs` (job `due_at` = trigger arrival + 60), `ask_only_outcome_run_due_now`. No sleep anywhere in the run.

- [ ] Write tests; FAIL. Implement; PASS.

### Task 8: Rules on Auto draft in tracked conversations
**Files:**
- Modify: `twin/engine.rs:356-366` (non-workflow branch of `current_send_rule`)
- Test: `twin/engine.rs`

Test-first: yes — first read one stored chat message record (a `graph.rs` chat sync test fixture) to see whether `conversationId` has a `chat:` prefix and build the chat case from it. Tests: `auto_rule_drafts_in_tracked_mail_conversation`, `_in_tracked_chat`, `_in_tracked_channel_post` (each: no POST, a reply draft record from `execute_twin_job`, item badge/lane/chip unchanged), `auto_rule_drafts_for_done_quiet_or_switched_off_item` (one case each: done stage, quiet stage, item whose workflow is disabled), `workflow_claim_still_wins_in_tracked_conversation`, `auto_rule_sends_in_untracked_conversation`.

- [ ] Write tests; FAIL. Look up `tracked::tracked_owner(r, conn, PERSONAL, &prompts::conversation_key(source))`; on Some, return Auto as Draft. Leave `twin_after_sync` untouched. PASS.

### Task 9: Outcome tasks linked to the conversation
**Files:**
- Modify: `tasks.rs:203` (`task_save` keeps `conversationKey`, `automationId`)
- Modify: `automations/run.rs:1480-1560` (commit; take `meeting_lock` when the chosen outcome has `addTask`)
- Test: `tasks.rs`, `automations/run.rs`
- Modify: `ui/test/fixtures/contract/task-records.json` (only if a fixture record gains the fields), `automation-run-outcome.json`

Test-first: yes — `task_save_keeps_conversation_key_and_automation_id`, `add_task_outcome_creates_titled_task` (`"<name>: <subject>"`, subject alone when name blank, `sourceId` = trigger), `add_task_open_task_creates_nothing`, `add_task_reopens_done_task_to_todo`, `add_task_leaves_dismissed_task`, `add_task_recreates_deleted_task_once` (second deletion: none, counted from `automation_run.createdTaskIds`), `add_task_run_never_writes_tracked_item`.

- [ ] Write tests; FAIL. Implement lookup by the field pair; PASS.

### Task 10: Done stage completes the linked task
**Files:**
- Modify: `automations/tracked.rs:218` (save path), `automations/engine.rs:48-132`, `:886-930`, `:1071-1089`
- Test: `automations/tracked.rs`, `automations/engine.rs`

**Interfaces — Produces:** `pub fn save_tracked_completing(repo: &mut Repository, conn: &str, ws: &str, item: &TrackedItem, flow: Option<&Automation>) -> Result<()>` — compares stored vs new `current_stage` kind; on entering done marks the open task with this `conversationKey`+`automationId` done. All four writers save through it; lock order `meeting_lock` → `STATE_LOCK` → repository at each entry point.

Test-first: yes — `done_by_message_completes_linked_task`, `manual_move_to_done_completes_linked_task`, `undo_done_does_not_reopen_task`, `stage_change_out_of_done_never_reopens_task`, `completing_task_by_hand_leaves_stage`.

- [ ] Write tests; FAIL. Implement; PASS.

### Task 11: "Sent automatically" badge
**Files:**
- Modify: `inbox.rs:52-77` (inputs: latest run per conversation key, as `context.rs:488`), `inbox.rs:546-556` (set `trackedAutoSent: true` only when the latest run is an outcome run (`outcomeId` set) with `delivered` `reply_sent`; only automatic outcome sends write that, so the outcome's current `sendMode` is not read and a later switch to "Ask me" keeps the badge)
- Modify: `ui/workspace/selectors.js:88-92` (`trackedBadgeText`), `ui/workspace/view-inbox.js`
- Test: `inbox.rs`, Create: `ui/test/tracked-badge.test.mjs`

Test-first: yes — `tracked_row_marks_auto_sent_from_latest_run`, `tracked_row_not_marked_when_latest_run_held`, `tracked_row_keeps_auto_sent_after_outcome_switched_to_ask_me`; JS `badge shows Sent automatically`. Old fixtures (`changes-tracked-move.json`, attention parity) unchanged.

- [ ] Write tests; FAIL. Implement; PASS.

### Task 12: Editor controls
**Files:**
- Modify: `ui/workspace/view-automations.js:1477-1518` (new outcome default `ask_approval`), `:1645-1650` (`outcomesFromForm` reads mode, tick, task switch), outcome card render
- Test: `ui/test/automations.test.mjs`

Test-first: yes — `new outcome defaults to Ask me`, `outcomesFromForm keeps auto_confident, approvesRequest, addTask`, `Send automatically disabled when tick on / channel flow / knowledgeVault / extraRefDirs`, `task switch hidden without track`, `warning shown when Send automatically chosen` (copy: reply goes out without asking).

- [ ] Write tests; FAIL. Implement; PASS.

---

## Negative-constraint pass
- No auto on approvesRequest / channel flow / knowledge folders: Tasks 1, 12.
- No second set of send checks; every hold via `gate_and_dispatch`: Tasks 3-4.
- No new mode word: Task 1. No outcome id as approval JSON or holds as Draft rule: Task 3.
- No sleep for settle; no second newer-message check: Task 7, Stage 6 reused (Task 3).
- No task link on tracked item; run never writes it; `tracked_item`/`automation_run` shapes unchanged: Tasks 9, 11.
- `twin_after_sync` unchanged; rules on Auto outside tracked unchanged: Task 8 (`auto_rule_sends_in_untracked_conversation`).
- Stage change never reopens a task; task completion by hand leaves stage: Task 10.
- No outcome auto sends on chat/channel triggers: Task 1. `auto_confident` workflow replies unchanged: Task 3 leaves that path alone.
- No per-outcome threshold/settle/stage; no Budget template: no task adds them.
- No real sends; `live_*` not run: Global Constraints.
