# Step pipeline editor with AI builder Implementation Plan

> **For agentic workers:** implement task-by-task; steps use `- [ ]` tracking.

**Goal:** Rebuild the workflow editor as a step pipeline with a "Describe the flow" builder and "✦ Help me write", backed by two tool-free sync ops.
**Architecture:** Native: `validate_tolerating`, a shared Today-card rule, one filtered known-people function, and two read-style ops (`automation_describe`, `automation_help_write`) answered in `Core::request` before the mutation lock, like `ai_test`/`skill_learn_voice`. UI: `automationEditor` renders step cards over the existing `auto-*` FormData model; editor-only state lives in a controller object passed through `editorCtx`.
**Tech Stack:** Rust (Tauri, `ClaudeRunner`/`FakeRunner`), plain JS string views, `node --test`.
**Spec:** `docs/superpowers/tasks/2026-12-15-workflow-editor-ai/spec.md` (read it with this plan). Arch-review plan notes land in: timeouts → Tasks 4, 5; Help bounding → Task 8; Claude route → Tasks 7, 8; 4,000-char cap → Tasks 5, 8; scoped repo guard → Task 3.

Commit per task using the repository's existing convention. Cargo runs from `src-tauri/` as `~/.cargo/bin/cargo`.

## Global Constraints
- Never write the withheld product name anywhere.
- No change to the `Automation` record shape or validate rules; only error field names `outcomes.<i>` change.
- Claude only through `ClaudeRunner`; tests use `FakeRunner`; `live_*` tests are `#[ignore]`, run by hand. No real Graph or network calls in tests. Tests that run real scripts are `#[cfg(unix)]`.
- Both ops: `folder: None`, `cap_usd: None`, `Purpose::Automation`, schema constant in `prompts.rs`, all user/record text through `sanitize_*` under `QUARANTINE_RULE`, never mutate, Tauri caller check first inside `app_page_only`.
- After a response shape change, `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` and commit the JSON.
- Copy fixed by spec: "Describe the flow", "✦ Build steps", "+ Add step", "✦ Help me write", "Accept", "Keep mine", "Couldn't build the steps", "Ask me", "Send automatically" (disabled).

## Review Focus
- A Build result arriving after the dialog closed or a second Build started must be dropped (Task 7 test).
- A name shared by two addresses, or seen only as an inbound sender, stays unresolved with candidates (Task 4 test).
- Model output carrying `extraRefDirs`, another profile or cap never reaches the form (Task 4 test).
- Adding Outcomes to a workflow with `report: true` saves without a hidden report error (Task 6 test).
- A Decide suggestion over 4,000 chars never enters the form (Task 5 schema, Task 8 trim test).

---

### Task 1: `validate_tolerating` and indexed outcome errors
**Files:** Modify `src-tauri/src/workspace/automations/rules.rs:670-1025` (validate; outcome sites ~884-905); tests in its test module (:1851+).
**Interfaces:** Produces `pub struct Slot { pub field: String, pub index: Option<usize>, pub part: Option<String> }` and `pub fn validate_tolerating(a: &Automation, skip: &[Slot]) -> Result<()>`; `validate(a)` = `validate_tolerating(a, &[])`.

Test-first: yes — `outcome_errors_name_their_index` (bad mention on the second outcome fails at field `outcomes.1`) and `tolerating_a_mention_still_checks_later_rules` (skip `{outcomes,1,mention}` with an empty mention plus 4 checks still fails at `checks`).
- [ ] Write both tests; run `cargo test automations::rules`; expect FAIL.
- [ ] The four `invalid_at("outcomes", …)` sites use `format!("outcomes.{i}")`; each per-slot check (sender entry, outcome mention, chat id, check entry) is skipped only for a listed slot. Update the existing assertions on field `outcomes`.
- [ ] Run `cargo test automations::rules`; expect PASS.

### Task 2: Today-card rule shared by Save and Toggle
**Files:** Modify `src-tauri/src/workspace/automations/engine.rs:765-802` (Save) and `:832-846` (Toggle); tests in the same file.
**Interfaces:** Produces `fn place_today_card(r: &mut Repository, a: &Automation) -> Result<bool>` (add unless present, removed by the user while delivery stayed on, or layout full); called when `enabled` goes false→true with `deliver.today`.

Test-first: yes — `toggling_a_new_today_workflow_on_adds_its_card` (saved with `enabled:false` adds no card; toggle on adds it) and `a_duplicate_saved_off_adds_no_card`.
- [ ] Write tests; run `cargo test automations::engine`; expect FAIL.
- [ ] Extract the Save block into `place_today_card`; call it from Save (existing `was_on` condition) and from Toggle on off→on.
- [ ] Run `cargo test automations::engine`; expect PASS.

### Task 3: Known people from one filtered function
**Files:** Create `src-tauri/src/workspace/automations/known.rs`; modify `automations/mod.rs`; lift logic from `plugins/services/echo_read.rs:182-221`.
**Interfaces:** Produces `pub struct KnownPerson { pub name: String, pub address: String, pub outbound: bool }` (outbound = user wrote to or met them) and `Core::known_people(&self) -> Result<Vec<KnownPerson>>`.

Test-first: yes — `known_people_skip_deleted_unselected_and_unpermitted_records` (from/to/cc and event organizer/attendees collected; deleted, unselected, unpermitted, unavailable sources and own address excluded; cap 200 after filtering) and `no_connection_gives_an_empty_list`.
- [ ] Write tests; run `cargo test automations::known`; expect FAIL.
- [ ] Implement in one scoped `repo()` block like `twin/digest.rs:3239-3256`, never across an await; dedupe by lower-case address.
- [ ] Run `cargo test automations::known`; expect PASS.

### Task 4: `automation_describe` op
**Files:** Create `src-tauri/src/workspace/automations/describe.rs`; modify `workspace/models.rs:84` (`Operation::AutomationDescribe`), `workspace/mod.rs:1083-1093` (dispatch before the lock), `workspace/prompts.rs` (`DESCRIBE_SYSTEM`, `DESCRIBE_SCHEMA`); fixture `ui/test/fixtures/contract/automation-describe.json`.
**Interfaces:** Consumes Tasks 1 and 3. Request `{description, checks:[{plugin,id,label}], chats:[id], current?}` → `{automation, unresolved:[{field,index?,part?,hint}], people:[{name,address}]}`; `DESCRIBE_TIMEOUT` = 120 s.

Test-first: yes — FakeRunner tests `describe_fills_the_budget_flow` (subject-only "budget", recipientFilter To, reads, check, three outcomes, mention resolved by address, `enabled:false`, nothing stored), `describe_leaves_shared_or_inbound_only_names_unresolved` (hint lists candidates), `describe_clears_unknown_chats_checks_and_non_mail_outcomes`, `describe_keeps_profile_cap_refdirs_template_of_current`, `describe_rejects_untolerated_errors_as_invalid_output`, `describe_is_tool_free_and_records_ai_run`, `builder_schema_properties_are_automation_keys`.
- [ ] Write tests; run `cargo test automations::describe`; expect FAIL.
- [ ] Implement: schema = name, trigger, read without `extraRefDirs`, prompt (maxLength 4000), deliver, outcomes, checks; ground (match by address; ambiguous or inbound-only name unresolved; unknown chat/check cleared; outcomes/checks on a non-mail trigger cleared); lay over `current` or `newAutomationDraft` defaults; `normalize` then `validate_tolerating(unresolved)`; other error → `InvalidOutput`.
- [ ] Add `#[ignore] live_describe_budget_flow`; regenerate fixtures; run `cargo test automations::describe` and `cargo test contract_fixtures`; expect PASS.

### Task 5: `automation_help_write` op
**Files:** Create `src-tauri/src/workspace/automations/help_write.rs`; modify `models.rs` (`Operation::AutomationHelpWrite`), `mod.rs` dispatch, `prompts.rs` (`HELP_WRITE_SYSTEM`, `HELP_WRITE_SCHEMA`); fixture `automation-help-write.json`.
**Interfaces:** `{kind:"prompt"|"outcomeWhen"|"replyInstruction", text, context:{name,trigger,outcomeName?}}` → `{text}`; `HELP_WRITE_TIMEOUT` = 60 s.

Test-first: yes — `help_write_returns_a_suggestion_without_mutating`, `help_write_rejects_unknown_kind`, `help_write_prompt_schema_caps_at_4000`, `help_write_empty_output_is_invalid_output`.
- [ ] Write tests; run `cargo test automations::help_write`; expect FAIL.
- [ ] Implement following `ai_test`; regenerate fixtures; run tests and `cargo test contract_fixtures`; expect PASS.

### Task 6: Pipeline view, editable outcomes, off on create
**Files:** Modify `ui/workspace/view-automations.js:1407-2010` (`newAutomationDraft`, `draftFromAutomation`, `editorDraft`, `toAutomation`, `automationEditor`; replace `outcomesSection`/`checksSection`; `FIELD_IDS`/`errorTarget`), `ui/workspace/workspace.css` (`ws-auto-step*`); tests `ui/test/automations.test.mjs`.
**Interfaces:** `automationEditor(draft, {…, editor})` with `editor = {added:Set, unresolved:[], suggestion:null, busy:null, generation:0, people:[]}`; inputs `auto-outcome-<i>-name|when|reply|mention` plus hidden `auto-outcome-<i>-id`; `data-action` `automation-add-step`, `automation-add-outcome`, `automation-remove-outcome`.

Test-first: yes — `pipeline_shows_only_when_read_do_for_a_daily_today_workflow` (AC5; saved payload equals today's), `add_step_offers_check_and_outcomes_only_for_mail`, `outcome_cards_round_trip_through_formdata`, `adding_outcomes_clears_report_reply_and_post_target`, `do_step_with_outcomes_shows_only_today_notify_vault`, `send_mode_offers_only_ask_me`, `error_outcomes_1_targets_second_outcome_card`, `checks_error_targets_check_card`, `unresolved_field_is_highlighted_with_hint`, `mention_shows_address_beside_name`, `new_draft_and_templates_start_off_and_saved_records_keep_state`.
- [ ] Write tests; run `node --test ui/test/automations.test.mjs`; expect FAIL.
- [ ] Implement step cards (When, Match, Read, Check, Decide, Outcomes, Do) with one-line summaries; keep `shownIf` for hidden family fields; mint outcome id on add; `newAutomationDraft` sets `enabled:false`. Existing `auto-*` assertions keep passing.
- [ ] Run the test file; expect PASS.

### Task 7: Build steps in the controller
**Files:** Modify `ui/workspace/automations-controller.js:204,277-339`; tests `ui/test/automations-controller.test.mjs`; mock answer in `ui/test/browser/workspace-e2e.mjs:587`.
**Interfaces:** Consumes Task 4 via `store.query('automation_describe', …)` and Task 6's `editor` ctx.

Test-first: yes — `build_fills_the_form_unsaved_and_marks_unresolved`, `build_failure_keeps_form_and_says_couldnt_build_the_steps`, `stale_build_result_is_dropped_after_close_or_rebuild`, `build_disables_button_and_pipeline_while_running`, `build_handles_needs_choice_with_ensureClaudeChoice`, `save_clears_editor_state`.
- [ ] Write tests; run `node --test ui/test/automations-controller.test.mjs`; expect FAIL.
- [ ] Implement: send description, `list_checks` result, `namedChats` ids and the current draft; on success re-render from the returned automation, set `editor.unresolved`/`people`, clear suggestions, bump generation.
- [ ] Run the test file; expect PASS.

### Task 8: Help me write in the controller
**Files:** Modify `ui/workspace/automations-controller.js`, `ui/workspace/view-automations.js` (button and suggestion block beside Decide instructions, outcome "When it applies", reply instruction); tests `ui/test/automations-controller.test.mjs`.
**Interfaces:** Consumes Task 5; `data-action` `automation-help`, `automation-help-accept`, `automation-help-keep`; suggestion keyed `{fieldId, outcomeId}`.

Test-first: yes — `help_shows_suggestion_beside_text_and_changes_only_on_accept`, `keep_mine_dismisses`, `only_one_help_run_per_editor`, `help_failure_leaves_text_with_inline_message`, `accepted_prompt_is_trimmed_to_4000`, `suggestion_discarded_on_rebuild`.
- [ ] Write tests; run the test file; expect FAIL.
- [ ] Implement with `ensureClaudeChoice` before the call and the generation check on return; run; expect PASS.

## Negative-constraint pass
- No record-shape or validate-rule change: Task 1 renames error fields only.
- No guessed address: Task 4 grounding; Task 3 is the only people source and feeds the picker (Task 6).
- Text never replaced without Accept: Task 8.
- Build never changes profile, cap, reference folders, template: Task 4.
- No "Send automatically": Task 6 shows it disabled.
- Multi-turn builder, Claude-facing API, 7-day test, contacts store, per-request cancel, Help on other fields, word diff: no task adds them.
- Nothing saved until Save; new workflows off: Tasks 4, 6, 7.
- Tool-free, no mutation: Tasks 4, 5.
