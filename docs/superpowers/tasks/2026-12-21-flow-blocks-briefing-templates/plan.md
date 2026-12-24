# Composed briefing and four templates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A briefing that composes other flows' open items into sections. An approved-send stamp on runs. A per-outcome "move to" stage. A derived "Set without your approval" flag. Four new templates, which Describe can lay its answer over.

**Architecture:** Approval facts get one home (`automations/approval.rs`), and the move, the flag and `earlier_outcome` all read it. The composer lives in `automations/briefing.rs`: a pure `compose` over records, plus `render` into Blocks, called from `run.rs`. The four templates live in one JSON file that the UI imports and `describe.rs` reads with `include_str!`.

**Tech Stack:** Rust (Tauri, serde, `FakeRunner`), vanilla ES modules, `node --test`.

**Spec:** `docs/superpowers/tasks/2026-12-21-flow-blocks-briefing-templates/spec.md`. Builds on the channels, tracked-state, working-hours, outcome-actions and relevance children that are already on `feat/flow-blocks`. Reuse what they built and don't duplicate it.

Commit per task using the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`).

## Global Constraints

- Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.
- Every new field is added only when used (`skip_serializing_if`). Records without it load and serialize byte-identical. Old-shape fixtures stay unchanged, and new shapes get new fixtures (`UPDATE_CONTRACT_FIXTURES=1`).
- Rust: `cd src-tauri && PATH=$HOME/.cargo/bin:$PATH cargo test <filter>`, run outside the sandbox. JS: `node --test ui/test/<file>.test.mjs`.
- Use only `FakeRunner`, Graph endpoint fakes and the browser fake. Nothing sends real mail or Teams messages, and `live_*` tests are not run.
- Workspace changes from the UI go through `mutate`. A new operation fences on the revision, runs under the caller check and takes `STATE_LOCK` before the repository.
- Outcomes stay approval-only. Every template outcome is `ask_approval`.

## Review Focus

1. Approved reply and closing reply arrive in one sync batch, in either order. The item must end in the closing stage, and it is flagged only if no approval exists. Covered by Task 2.
2. A run from before the change has no `replySentAt`. A `twin_activity` with outcome `approved_sent` counts, and one with `unknown_outcome` does not. Covered by Task 1.
3. The user's own Done, from Inbox Done or the Tracked move, never flags. A flow edit that makes items done does flag when there was no approval. Covered by Task 3.
4. A briefing section points at a flow that was deleted or switched off. It must render "<name> is off" (or "A flow is off" when the name is unknown) and must not error. Covered by Task 7.
5. A kept post is also an FYI row of the same thread. It appears once, in the first section that claims it. Covered by Task 7.

---

## Task 1: Approval facts: `replySentAt` stamp and one latest-outcome selection

**Files:**
- Create: `src-tauri/src/workspace/automations/approval.rs`
- Modify: `src-tauri/src/workspace/automations/mod.rs`, `src-tauri/src/workspace/twin/digest.rs:2060-2090`, `src-tauri/src/workspace/automations/context.rs:490-510`
- Test: `src-tauri/src/workspace/automations/approval.rs`, `src-tauri/src/workspace/twin/digest.rs`, `ui/test/fixtures/contract/automation-run-approved.json`

**Interfaces:** This task produces the following.
```rust
pub struct RunFacts { pub run_id: String, pub outcome_id: Option<String>, pub approval_id: Option<String>, pub reply_sent_at: Option<i64> }
pub struct ApprovalIndex { /* (automationId, conversationKey) -> newest ok RunFacts; and -> earliest approved send of an approves-request outcome */ }
impl ApprovalIndex {
    pub fn from_records(runs: &[Record], activities: &[Record], flows: &[Automation]) -> Self; // pure
    pub fn load(repo: &Repository, conn: &str) -> Result<Self>;                              // one read of runs + activities
    pub fn latest(&self, flow: &str, key: &str) -> Option<&RunFacts>;
    pub fn approved_request_sent_at(&self, flow: &str, key: &str) -> Option<i64>;
}
pub fn latest_outcome_run(repo: &Repository, conn: &str, flow_id: &str, key: &str) -> Result<Option<Record>>;
```

- [ ] **Step 1: Write the failing tests.**
  - `approved_send_stamps_reply_sent_at`: the digest approved-send path with approval `ap1` sets `replySentAt` on the run whose `approvalId == "ap1"`. A dispatch that ends `unknown_outcome` leaves the run without the field.
  - `index_falls_back_to_approved_sent_activity`: a run with no stamp counts when there is an `approved_sent` activity for its `approvalId`, and does not count when the activity says `unknown_outcome`.
  - `approved_request_sent_at_counts_only_approves_request_outcomes`.
  - `latest_outcome_run_requires_outcome_reason`: keeps today's `earlier_outcome` filter, and the existing `earlier_outcome` tests pass unchanged.
- [ ] **Step 2: Run the tests.** Run `cargo test approval` and `cargo test approved_send_stamps`. Expected: FAIL (the module is missing).
- [ ] **Step 3: Implement.**
  - The stamp's value is the time captured before the first line is dispatched (`digest.rs:2062-2084`), not the `now()` after the sends. The stamp is written beside `mark_held_activity_resolved(.., "approved_sent")`, and only once the send ends `approved_sent`. Find the run by `approvalId` and only stamp the field (no other run field changes).
  - Rewrite `earlier_outcome` over `latest_outcome_run`.
  - `auto_sent_keys` (`inbox.rs:95`) stays in its batch form.
  - Add the new fixture `automation-run-approved.json`, an ok outcome run carrying `replySentAt`. Task 4 adds the kept `conversationKey` to it.
- [ ] **Step 4: Run the tests.** Run `cargo test approval`, `cargo test earlier_outcome` and the contract fixture tests. Expected: PASS, and the old `automation-run-*.json` fixtures are unchanged in `git diff`.

Test-first: yes — `approved_send_stamps_reply_sent_at`, `index_falls_back_to_approved_sent_activity` and `latest_outcome_run_requires_outcome_reason` fail before approval.rs and the stamp exist.

## Task 2: Outcome `moveTo` applied through the one stage resolver

**Files:**
- Modify: `src-tauri/src/workspace/automations/rules.rs:581` (`Outcome` and its validation), `src-tauri/src/workspace/automations/tracked.rs:103-115,383-420`, `src-tauri/src/workspace/automations/engine.rs:76-145`, `src-tauri/src/workspace/automations/describe.rs:296-308`, `ui/workspace/view-automations.js` (outcome editor, draft read/write)
- Test: `src-tauri/src/workspace/automations/tracked.rs`, `src-tauri/src/workspace/automations/engine.rs`, `src-tauri/src/workspace/automations/rules.rs`, `ui/test/automations.test.mjs`, `ui/test/fixtures/contract/automation-outcome-move.json`

**Interfaces:**
- Consumes `ApprovalIndex` from Task 1.
- Produces `Outcome.move_to: Option<String>` (serde `moveTo`).
- Produces `Track::target(&self, event: Event, over: Option<&str>) -> &Stage`. `over` is honored only for `Event::MyReply`.
- Produces `apply_messages(.., move_to: &HashMap<String, (String, i64)>)`, which maps a conversation key to (stage, replySentAt).

- [ ] **Step 1: Write the failing tests.**
  - `target_uses_override_only_for_my_reply`.
  - `move_to_unknown_stage_names_field`: `outcomes[0].moveTo` gets an error. `move_to_without_track_names_field`.
  - `sync_round_move_to_after_approved_send`: the first own message at or after `replySentAt` moves to "waiting-operator". An own message before the stamp uses `onMyReply`.
  - `approved_reply_sent_just_before_stamp_write_still_moves`: the approved reply syncs back with a Graph sent time a few seconds before the stamp write, but at or after the pre-dispatch `replySentAt`. It moves to "waiting-operator".
  - `sync_round_approved_and_closing_in_one_batch_both_orders`: a fake Graph returns the approved reply and "budget set" in one batch, in each order. Both end in "set". Neither order flags when an approval exists.
  - JS: the outcome editor round-trips `moveTo`, and `''` drops it.
- [ ] **Step 2: Run the tests.** Run `cargo test move_to` and `node --test ui/test/automations.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Both callers of `apply_messages` (`engine.rs:142` and `tracked.rs:383`) build the `move_to` map from the per-round `ApprovalIndex`. `ApprovalIndex::load` runs once, before the tracking loop, and nothing loads runs per conversation.
  - `apply_messages` stays pure.
  - The builder schema gets `moveTo` on outcomes.
  - Add the new fixture `automation-outcome-move.json`.
- [ ] **Step 4: Add a measurement test.** Add `#[ignore] measure_tracking_pass_2000_runs`, which seeds 50 flows with 2,000 runs and prints how long one round's tracking pass takes. Run it by hand with `--ignored --nocapture` and put the number in the task report.
- [ ] **Step 5: Run the tests.** Run the Step 2 commands. Expected: PASS, with old outcome fixtures unchanged.

Test-first: yes — `sync_round_approved_and_closing_in_one_batch_both_orders`, `sync_round_move_to_after_approved_send` and `target_uses_override_only_for_my_reply` fail before the override exists.

## Task 3: Derived "Set without your approval" flag, retention and clear operation

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs:144-168,463-483` (`flag_cleared_at`, the hide rule), `src-tauri/src/workspace/automations/engine.rs:171-187` (`delete_old_done`), `:1200-1310` (new operation), `src-tauri/src/workspace/models.rs:136`, `src-tauri/src/workspace/mod.rs:2053`, `src-tauri/src/workspace/inbox.rs:585-610`, `ui/workspace/selectors.js:88-92`, `ui/workspace/view-inbox.js:310-320`, `ui/workspace/view-today.js`, `ui/workspace/app.js` (action routing), `ui/workspace/workspace.css`
- Test: `src-tauri/src/workspace/automations/approval.rs`, `src-tauri/src/workspace/inbox.rs`, `src-tauri/src/workspace/automations/engine.rs`, `ui/test/tracked-badge.test.mjs`, `ui/test/fixtures/contract/changes-tracked-flag.json`

**Interfaces:**
- Produces `pub fn unapproved(item: &TrackedItem, flow: &Automation, approved_at: Option<i64>, now: i64) -> bool` in approval.rs. It is true when all of these hold:
  - the shown stage is done;
  - `manual_stage_id` did not cause the done;
  - the flow has an `approves_request` outcome;
  - `approved_at` is not ≤ `done_at`;
  - `flag_cleared_at` is unset.
- Produces `Operation::TrackedFlagClear { itemId }` (op name `tracked_flag_clear`).
- Produces the row field `trackedFlag: "unapproved"`.

- [ ] **Step 1: Write the failing tests.**
  - `own_done_never_flags`, for both the Tracked move and Inbox Done.
  - `sync_done_without_approval_flags`.
  - `approval_before_done_does_not_flag`.
  - `flow_edit_making_done_flags`, through `reconcile_for_flow`.
  - `flagged_done_not_hidden_or_deleted_until_cleared`: at 8 days the item is still there. After the clear it is deleted at `flagClearedAt` + 7 days.
  - `tracked_flag_clear_stale_revision_refused` and `tracked_flag_clear_writes_only_flag_cleared_at`.
  - JS: the badge shows "Set without your approval" with the red class for `trackedFlag`, in the Tracked filter and in Today.
- [ ] **Step 2: Run the tests.** Run `cargo test flag` and `node --test ui/test/tracked-badge.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The projection builds one `ApprovalIndex::from_records` beside `auto_sent_keys` and sets `trackedFlag`.
  - `current_stage` does not hide a flagged done item.
  - `delete_old_done` keeps it and counts retention from `flag_cleared_at` once the flag is cleared.
  - The chip's clear button routes `data-action="tracked-flag-clear"` through `mutate`.
  - No notification is sent.
  - Add the new fixture `changes-tracked-flag.json`. `changes-tracked-*.json` and `attention-parity.json` stay unchanged.
- [ ] **Step 4: Run the tests.** Run the Step 2 commands plus `node --test ui/test/attention-parity.test.mjs`. Expected: PASS.

Test-first: yes — `own_done_never_flags`, `sync_done_without_approval_flags` and `flagged_done_not_hidden_or_deleted_until_cleared` fail before the projection and retention change.

## Task 4: Kept posts store `conversationKey`; per-item kept line

**Files:**
- Modify: `src-tauri/src/workspace/automations/relevance.rs:69-81,191,259-323`
- Test: `src-tauri/src/workspace/automations/relevance.rs`, `ui/test/fixtures/contract/automation-run-approved.json`

**Interfaces:**
- Produces `Kept.conversation_key: Option<String>` (serde `conversationKey`), written by `validate_kept` from the read post's thread using `prompts::conversation_key`.
- Produces `pub fn kept_line(k: &Kept) -> Block`. `render_digest` now calls it and its output is unchanged.

- [ ] **Step 1: Write the failing tests.**
  - `validate_kept_writes_thread_key`: a channel reply post gets `chat:channel:<team>:<channel>:<root>`.
  - `render_digest_output_unchanged`: snapshot of the current blocks.
  - `old_kept_without_key_round_trips`.
- [ ] **Step 2: Run the tests.** Run `cargo test relevance`. Expected: FAIL.
- [ ] **Step 3: Implement.** Make the change and add a kept `conversationKey` to `automation-run-approved.json`. `automation-run-kept.json` stays unchanged.
- [ ] **Step 4: Run the tests.** Run `cargo test relevance`. Expected: PASS.

Test-first: yes — `validate_kept_writes_thread_key` fails before the field exists.

## Task 5: One record selection per read; FYI as a stream and cache section

**Files:**
- Modify: `src-tauri/src/workspace/automations/context.rs:131-153,1085-1124,1657-1690`, `src-tauri/src/workspace/automations/coverage.rs:13-30`
- Test: `src-tauri/src/workspace/automations/context.rs`, `src-tauri/src/workspace/automations/coverage.rs`

**Interfaces:** This task produces three selections, each returning records plus whether they were cut.
- `pub(super) fn select_needs_reply(repo, conn, win: &Fresh) -> Result<(Vec<Record>, bool)>`
- `pub(super) fn select_tasks_due(repo, conn, now) -> Result<(Vec<Record>, bool)>`
- `pub(super) fn select_fyi(repo, conn, win: &Fresh) -> Result<(Vec<Record>, bool)>`: Inbox rows in lane `fyi`, newest 25.
- Coverage section key `"fyi"`, added to `STREAM_SECTIONS` and `CACHE_SECTIONS`.

- [ ] **Step 1: Write the failing tests.**
  - `select_fyi_newest_25_and_cut_flag`.
  - `fyi_row_stored_late_within_sync_lag_is_new`.
  - The existing `needs_reply` and `tasks_due` prompt-block tests pass unchanged, which proves `context::build` maps the selections the same way.
- [ ] **Step 2: Run the tests.** Run `cargo test context` and `cargo test coverage`. Expected: FAIL.
- [ ] **Step 3: Implement.** Split each read into a select step and a map step. Copy no filters.
- [ ] **Step 4: Run the tests.** Run the Step 2 commands. Expected: PASS.

Test-first: yes — `select_fyi_newest_25_and_cut_flag` and `fyi_row_stored_late_within_sync_lag_is_new` fail before `select_fyi` exists.

## Task 6: `automation.briefing` model, validation and editor

**Files:**
- Modify: `src-tauri/src/workspace/automations/rules.rs` (the `Automation` field, validation, the prompt rule at `:1258`), `src-tauri/src/workspace/automations/describe.rs:1375-1389` (not-builder list), `ui/workspace/view-automations.js` (draft read/write, `promptOptional:2959`, the sections editor), `ui/workspace/automations-controller.js`
- Test: `src-tauri/src/workspace/automations/rules.rs`, `ui/test/automations.test.mjs`, `ui/test/fixtures/contract/automation-briefing.json`

**Interfaces:** This task produces the following.
```rust
pub struct Briefing { pub sections: Vec<Section> }            // 1-10
pub struct Section { pub id: String, pub title: String /*1-60*/, pub source: SectionSource }
pub enum SectionSource { Flow { flow: String }, Read { read: BriefRead } } // untagged: {"flow"} | {"read"}
pub enum BriefRead { NeedsReply, TasksDue, Fyi, Chats }          // camelCase
impl Automation { pub fn briefing_needs_claude(&self) -> bool }  // has a Chats section
```

- [ ] **Step 1: Write the failing tests.**
  - `briefing_section_limits_name_field`: covers 0 or 11 sections and a title of 0 or 61 characters, each with its field path.
  - `briefing_rejects_other_reads`: `read.calendar` on a briefing names `read.calendar`. `read.chats` and `read.channels` are allowed.
  - `briefing_without_chats_saves_without_prompt`.
  - `briefing_flow_id_shape_only`: an unknown but well-formed id is accepted.
  - `runs_claude` is unchanged, as the existing tests show.
  - JS: the draft round-trips `briefing`, and `promptOptional` is true with no Chats section.
- [ ] **Step 2: Run the tests.** Run `cargo test briefing` and `node --test ui/test/automations.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - `briefing` is not a builder key. Add it to the explicit not-builder list, so `builder_schema_properties_are_automation_keys` still checks every other key.
  - Add the new fixture `automation-briefing.json`.
- [ ] **Step 4: Run the tests.** Run the Step 2 commands plus `cargo test builder_schema_properties_are_automation_keys`. Expected: PASS.

Test-first: yes — `briefing_rejects_other_reads` and `briefing_without_chats_saves_without_prompt` fail before the model exists.

## Task 7: Composer `automations/briefing.rs`

**Files:**
- Create: `src-tauri/src/workspace/automations/briefing.rs`
- Modify: `src-tauri/src/workspace/automations/mod.rs`
- Test: `src-tauri/src/workspace/automations/briefing.rs`

**Interfaces:**
- Consumes the Task 5 selections, `Kept.conversation_key` and `kept_line` (Task 4), `current_stage` and `unapproved` (Task 3), and `ApprovalIndex`.
- Produces the following.
```rust
pub struct Window { pub fresh: Fresh, pub now: i64 }              // first run: 24 h; capped at 7 days
pub struct Composed { pub sections: Vec<Placed>, pub given: Vec<(String /*section key*/, String /*record id*/)>, pub chats: bool }
pub fn item_key(source: &Item) -> String;                         // conversation_key, or task id
pub fn compose(repo: &Repository, conn: &str, flow: &Automation, win: &Window) -> Result<Composed>;
pub fn render(c: &Composed, chats_summary: Option<Result<Vec<Block>, ()>>) -> Vec<Block>;
```

- [ ] **Step 1: Write the failing tests.**
  - `each_item_once_first_section_wins`: a kept post and an FYI row share a thread key and land under the earlier section only.
  - `task_with_placed_conversation_skipped`.
  - `empty_sections_left_out`.
  - `flow_section_needs_us_and_flagged_overdue_first`: hidden items and waiting items are absent, and a flagged line carries "Set without your approval".
  - `acted_on_items_repeat_stream_items_only_new`.
  - `off_or_unknown_flow_renders_one_line`: renders "Budget requests is off".
  - `fyi_cut_ends_with_showing_newest_25`.
  - `first_run_reads_24h_and_window_capped_7_days`: also asserts that when the 7-day cap drops a stream item, that section ends with the cut line.
- [ ] **Step 2: Run the tests.** Run `cargo test briefing::`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Walk the sections in order, keeping a placed-key set.
  - Each line links to its conversation or task.
  - Kept posts come from the source flow's runs that are new in the window. Without `conversationKey` they fall back to the Inbox row (`relevance.rs:366`).
- [ ] **Step 4: Run the tests.** Run `cargo test briefing::`. Expected: PASS.

Test-first: yes — `each_item_once_first_section_wins` and `off_or_unknown_flow_renders_one_line` fail before the module exists.

## Task 8: Run a briefing: Connect sections, Claude only for Group chats

**Files:**
- Modify: `src-tauri/src/workspace/automations/run.rs` (context build, the nothing-new path near `:1448`, `given` at `:1423-1427`, commit at `:1940-1955`)
- Test: `src-tauri/src/workspace/automations/run.rs`

**Interfaces:** Consumes `compose`, `render` and `Automation::briefing_needs_claude`. The run's Claude input for the chats is the existing chats-digest quarantine.

- [ ] **Step 1: Write the failing tests.** All use `FakeRunner`.
  - `briefing_without_chats_makes_no_claude_call`: the runner records zero calls, the run is ok, and report, Today and notify are delivered.
  - `briefing_claude_input_only_chats_and_tool_free`: the prompt contains the chat text and none of the tracked, flagged or FYI item text, and the run passes no tools.
  - `chats_summary_failure_keeps_sections_and_coverage`: the runner errors, the report reads "Chats summary unavailable", the other sections are present, the status is ok, and the chats coverage `to` and `given` are not advanced.
  - `briefing_records_placed_ids_in_given`.
- [ ] **Step 2: Run the tests.** Run `cargo test briefing_` in run.rs. Expected: FAIL.
- [ ] **Step 3: Implement.** Branch on `flow.briefing`. Read the current Claude-failure branch first: the spec leaves open what it delivers today. Item sections are never sent to Claude for rewording.
- [ ] **Step 4: Run the tests.** Run `cargo test run::`. Expected: PASS, with the existing run tests unchanged.

Test-first: yes — `briefing_without_chats_makes_no_claude_call` and `chats_summary_failure_keeps_sections_and_coverage` fail before the branch exists.

## Task 9: Template JSON, four new templates, SLA watchdog off the list, section linking

**Files:**
- Create: `ui/workspace/flow-templates.json`
- Modify: `ui/workspace/view-automations.js:112-185` (`WORKFLOW_TEMPLATES`), `ui/workspace/automations-controller.js:1129-1139`
- Test: `ui/test/automations.test.mjs:1177-1200`, `ui/test/automations-controller.test.mjs`

**Interfaces:**
- Produces the JSON shape `{ "<id>": { name, iconName, description, automation, checkSet? } }` for the ids `budget-requests`, `client-support`, `relevant-only` and `morning-briefing`.
- `view-automations.js` imports the file with `import T from './flow-templates.json' with { type: 'json' }`. This repository has no JSON-module import yet. If the webview's module loader refuses it, use a generated `flow-templates.js` re-export instead. Do not make a second copy.

- [ ] **Step 1: Write the failing tests.**
  - The template list equals, in order: daily-9am, friday-wins, pre-meeting-dossier, post-meeting-tasks, chats-digest, budget-requests, client-support, relevant-only, morning-briefing, custom. `TEMPLATES` (v1) is unchanged.
  - Budget requests is a mail trigger with match by meaning, and it carries `checkSet` "Budget request fields": a code-format pattern, amount, period and owner as required labels, and owner approval in plain words. Its outcomes are Approve (`approvesRequest`, @mention operator, `moveTo` waiting-operator), Ask for details and Ask the owner (both `moveTo` waiting-requester), all with `sendMode: ask_approval`. Its stages run needs-you → waiting-operator / waiting-requester → set, with closing phrase "budget set" and `critical: true`.
  - Client support is a channel trigger with name rule "ends with support", has `limitMins: 240`, hours Mon–Fri 09:00–19:00 and `mentionsAtOnce: true`, and `runsClaude` is false.
  - Relevant-only is on a weekday schedule with `read.channels`, a relevance description, report and Today.
  - Morning briefing runs at 08:00 on weekdays with `catchUp`, and its sections are, in order: Critical, Clients, Needs reply, Tasks due, Relevant, Group chats, FYI.
  - Controller: opening Morning briefing with exactly one flow per `templateId` stores those ids as `source.flow`. With zero or several, it opens a picker in the editor. A section whose stored flow is off or missing gets the editor's "off" mark.
- [ ] **Step 2: Run the tests.** Run `node --test ui/test/automations.test.mjs ui/test/automations-controller.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The link is made once, at `automation-template` open. Nothing looks up `templateId` at run time.
  - Remove only `sla-watchdog` from `WORKFLOW_TEMPLATES`. Saved flows are not migrated.
- [ ] **Step 4: Run the tests.** Run the Step 2 commands. Expected: PASS.

Test-first: yes — the template-list and Morning-briefing linking tests fail before the JSON and the controller change exist.

## Task 10: Describe lays its answer over `baseTemplate`

**Files:**
- Modify: `src-tauri/src/workspace/automations/describe.rs:173,212-312,1375-1389`, `src-tauri/src/workspace/automations/rules.rs:1554-1576`, `ui/workspace/automations-controller.js:373-390`
- Test: `src-tauri/src/workspace/automations/describe.rs`, `ui/test/automations-controller.test.mjs`, `ui/test/fixtures/contract/automation-describe-base-template.json`

**Interfaces:**
- Consumes `ui/workspace/flow-templates.json` via `include_str!("../../../../ui/workspace/flow-templates.json")`.
- Produces builder output `baseTemplate?: "budget-requests"|"client-support"|"relevant-only"|"morning-briefing"`.
- Produces `fn lay_over(built: Built, current: Option<Automation>, base: Option<&Automation>) -> Automation`.

- [ ] **Step 1: Write the failing tests.**
  - `base_template_lays_stages_checks_sections_ticks_move_to`.
  - `precedence_builder_then_current_then_template`.
  - `ticks_carried_by_position_not_name`: when the builder renames Approve, `approvesRequest` and `moveTo` are kept.
  - `budget_build_without_approves_request_rejected`.
  - `new_flow_over_base_takes_template_id`.
  - `builder_never_writes_track`: Track comes only from the template or `current`.
  - JS: when the result has `baseTemplate`, the restore list leaves out `track`.
  - Update `builder_schema_properties_are_automation_keys` with `baseTemplate` as a named builder-only exemption.
- [ ] **Step 2: Run the tests.** Run `cargo test describe` and `node --test ui/test/automations-controller.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Parse the JSON once (`OnceLock`).
  - Validation names the field when a `budget-requests` build has no approves-request outcome.
  - Add the new fixture `automation-describe-base-template.json`. The existing describe fixtures stay unchanged.
- [ ] **Step 4: Run the tests.** Run the Step 2 commands. Expected: PASS.

Test-first: yes — `ticks_carried_by_position_not_name` and `precedence_builder_then_current_then_template` fail before `lay_over` takes a base.

## Negative constraints

| Constraint (spec) | Honored by |
|---|---|
| No automatic approval of a request | Every outcome in Task 9 is `ask_approval`. Task 10 validation rejects a budget build without the tick, and `rules.rs:1566` stays. |
| No AI fallback for prose-only required fields | The Task 9 check set uses label checks only. |
| Builder never writes Track or briefing sections | Task 10 `builder_never_writes_track`. Task 6 keeps `briefing` off the builder schema. |
| Saved SLA watchdog, daily-9am and morning-brief flows are not migrated, and only SLA watchdog is removed | Task 9 list test. `TEMPLATES` is unchanged. |
| No notification when an item is flagged | Task 3 stores only `flagClearedAt` and queues no notification. |
| Claude does not reword item sections | Task 8 `briefing_claude_input_only_chats_and_tool_free`. |
| Flag not stored, filters not copied, no run-time `templateId` lookup, `runs_claude` unchanged, no per-conversation run scans in the sync round | Tasks 3, 5, 9, 6 and 2 respectively. |
| No real mail or Teams sends, and `live_*` tests are not run | Global Constraints. All tests use fakes. |
