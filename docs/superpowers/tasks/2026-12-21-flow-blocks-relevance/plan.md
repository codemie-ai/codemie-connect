# Matching, relevance and reusable checks — Implementation Plan

**Goal:** Pattern filters, a batched meaning match, a relevance step with a link-first digest and Inbox FYI, Knowledge folder reads, and a check library with saved sets, for Connect workflows.

**Spec:** `docs/superpowers/tasks/2026-12-21-flow-blocks-relevance/spec.md` (read with this plan). Analysis: `technical-analysis.md` beside it.

**Architecture:** Everything extends the native workflow engine in `src-tauri/src/workspace/automations/` (paths below are relative to `src-tauri/src/workspace/` unless they start with `ui/`). This builds on the channels, tracked-state, working-hours and outcome-actions children already on `feat/flow-blocks`. Reuse what they added (the shared channel reader, `open_tracked`, the 20-channel watched limit, outcome holds) and do not add a second copy.

**Global constraints**
- New fields are serde-default with `skip_serializing_if`, so old records load and serialize byte-identically. Old-shape contract fixtures stay unchanged. New-shape fixtures are added under `ui/test/fixtures/contract/` (regenerate with `UPDATE_CONTRACT_FIXTURES=1`) and committed with the task that changes the shape.
- Validation errors name the field (`invalid_at`). Claude runs only through `ClaudeRunner`, and tests use `FakeRunner`. Graph is faked by endpoint. No step sends real mail or Teams messages. `live_*` tests are not run.
- Cargo: `PATH=$HOME/.cargo/bin:$PATH cargo test <name>` from `src-tauri/`, run outside the sandbox. JS: `node --test ui/test/<file>.test.mjs`.
- Keep the lock order `meeting_lock` → `STATE_LOCK`. Leave the Communication Rules topic check and plugin checks (max 3) unchanged.
- Commit per task using the repository's existing convention.

**Review focus**
1. A batch answer with a missing, extra or duplicated id: the whole batch fails closed, nothing is cached and nothing is counted (T3).
2. A pending `meaning` entry whose flow is disabled, whose meaning version changed, or whose message was pruned: it is dropped, not run (T2/T4).
3. A kept post id or link that was not in the run's input: it is dropped before `kept[]` is written (T7).
4. A set id that no longer resolves on an auto-send flow: the send is held (T9).
5. A Knowledge pick whose grant was revoked: it is skipped and logged, and the run still completes (T6).

---

## Task 1: Pattern filters and the one compiled matcher
**Files:**
- Create: `automations/patterns.rs`
- Modify: `automations/mod.rs`
- Modify: `automations/rules.rs` (Trigger/RawTrigger, `message_matches:1717`, `validate:953`)
- Modify: `ui/workspace/view-automations.js`
- Test: `automations/patterns.rs`
- Test: `automations/rules.rs`
- Test: `ui/test/automations.test.mjs`
- Create: `ui/test/fixtures/contract/automation-patterns.json`

Test-first: yes — `pattern_filters_all_must_hold_with_keywords`, `negated_filter_rejects_match`, `filters_ignore_case`, `invalid_pattern_refused_naming_trigger_patterns`, `patterns_on_non_message_trigger_refused` (covers schedule, meeting and task triggers), `more_than_10_patterns_refused`, `compiled_size_limit_refused`; JS round-trip of `trigger.patterns` in `draftFromAutomation`/`toAutomation`.
- `patterns.rs`: `pub struct Matcher` with `pub fn compile(pattern: &str) -> Result<Matcher>`. It uses `regex::RegexBuilder` with case-insensitive matching and a `size_limit`, and `pub fn is_match(&self, text: &str) -> bool`. T9 uses the same matcher.
- Add `pub struct PatternFilter { field: Subject|Body|Sender, pattern, negate }` and `Trigger.patterns: Vec<PatternFilter>` (max 10). Evaluate the filters inside `message_matches`, after `keywords_match`. `validate` refuses `trigger.patterns` on every trigger that is not a mail, chat or channel trigger.
- Add editor rows for field, pattern and "does not match".

## Task 2: One pending set generalising `held_back`
**Files:**
- Modify: `automations/rules.rs` (`State` `:626`, `held_back` uses `:1504-1633`, `:1977-2041`)
- Modify: `automations/engine.rs` (`automations_after_sync:721`, round guard `:773`, batch `:853-867`, claims `:878-906`)
- Modify: `twin/engine.rs:2281-2289`
- Test: `automations/rules.rs`
- Test: `automations/engine.rs`
- Create: `ui/test/fixtures/contract/automation-state-pending.json`

Test-first: yes — `old_held_back_state_loads_as_cooldown_pending`, `old_held_back_state_round_trips_byte_identical`, `pending_dropped_on_prune_disable_delete_version_change_account_change`, `round_runs_with_released_pending_and_no_new_messages`, `released_pending_feeds_track_round_and_match_event_batch`, `meaning_pending_of_outcome_flow_is_claimed`. The existing `held_back` tests are kept, renamed only where they assert on the field.
- `State.pending: BTreeMap<String /*flowId*/, Vec<Pending{source_id, reason: Cooldown|Meaning, since, version: Option<String>}>>`. The old `held_back` deserializes as `Cooldown` entries.
- **Serialization (AC9):** `Cooldown` entries are always written back under the existing `held_back` key, in its existing shape. Only `Meaning` entries are written under `pending`, and only when there are any. A State that holds only old held-back entries therefore saves exactly as before.
- Add `fn released(&self, judged: &dyn Fn(&str,&str)->Option<bool>) -> Vec<..>`. The round builds the `EventBatch` from the new messages plus the released entries, under the existing locks. That keeps the cooldown, `HOURLY_CAP`, the tracked-skip set and the claims unchanged.

## Task 3: Batch meaning judge (function, no queue)
**Files:**
- Modify: `twin/triage.rs` (beside `build_topic_relevance_prompt:1043`)
- Test: `twin/triage.rs`

Test-first: yes — `batch_prompt_quarantines_each_message_and_sanitizes`, `batch_answer_with_exact_ids_returns_verdicts`, `batch_answer_missing_id_fails_closed`, `batch_answer_extra_or_duplicate_id_fails_closed`, `batch_text_says_each_message_judged_alone`, `item_text_capped_at_2000_chars`.
- `pub fn build_meaning_batch_prompt(description:&str, examples:&[String], items:&[(String,String)]) -> String`
- `pub fn meaning_batch_schema() -> Value`
- `pub async fn judge_batch(runner:&dyn ClaudeRunner, ..., items:&[(String,String)], timeout: Duration) -> Result<Vec<Verdict{id,relevant,reason}>>`. It is tool-free, uses the Haiku model and reuses `sanitize_line`/`sanitize_text`. Rust assigns the ids, and any id-set mismatch returns `Err`.

## Task 4: Meaning match: record, cache, job, cap
**Files:**
- Create: `automations/meaning.rs`
- Modify: `automations/mod.rs`
- Modify: `automations/rules.rs` (`Automation.meaning`, validate)
- Modify: `repository.rs` (`claim_ready:1854`, all three kind clauses `:1865`)
- Modify: `mod.rs` (job dispatch `:1374`, `:1958`; Settings snapshot)
- Modify: `ui/workspace/view-automations.js`
- Modify: `ui/workspace/view-settings.js`
- Test: `automations/meaning.rs`
- Test: `repository.rs`
- Create: `ui/test/fixtures/contract/automation-meaning.json`
- Modify: the Settings snapshot contract fixture (new-shape copy, old unchanged)

Test-first: yes — `meaning_only_on_mail_chat_channel_triggers`, `meaning_description_1_500_examples_max_5`, `meaning_version_is_description_plus_examples`, `message_passing_filters_enters_pending_meaning_not_run`, `judged_once_per_flow_version_source_cached`, `meaning_judge_claimed_below_interactive_and_one_background` (shaped like `interactive_ai_jobs_are_claimed_before_automation_runs`), `batch_bounded_20_items`, `failed_batch_not_counted_not_cached_retried_1_5_15_min_then_split`, `cap_100_flow_message_pairs_per_hour_rest_wait`, `settings_snapshot_reports_hour_use`.
- `Automation.meaning: Option<Meaning{description, examples}>`.
- The `meaning_result` record is keyed `(flow, version, source)` with `{relevant, reason, at}` and is pruned with the message.
- `JOB_MEANING_JUDGE = "meaning_judge"` runs `triage::judge_batch` with a 60 s timeout.
- Add an editor toggle "match by meaning" (off by default), and show the hour use in Settings.

## Task 5: Judged matches re-enter; late opens replay
**Files:**
- Modify: `automations/engine.rs`
- Modify: `automations/tracked.rs` (`open_tracked`, `open_tracked_among:307`)
- Test: `automations/engine.rs`
- Test: `automations/tracked.rs`

Test-first: yes — `judged_match_runs_tracks_and_claims_next_round`, `judged_burst_for_one_flow_respects_hourly_cap_and_cooldown`, `unjudged_message_opens_nothing_and_starts_nothing`, `late_open_replays_newer_cached_messages_to_current_stage`.
- Add `pub(super) fn open_tracked_replaying(core, a, source, at) -> Result<..>`. It calls `open_tracked`, then runs `apply_messages` over the conversation's cached messages newer than the source, in the same transaction. T7 uses it too.

## Task 6: Knowledge folders as a workflow read
**Files:**
- Modify: `automations/rules.rs` (`ReadSet.knowledgeFolders`, limit `:1362`, auto-send block `:1245`)
- Modify: `automations/run.rs:1454-1499`
- Modify: `twin/pack.rs` (`discover_knowledge_vaults:272`, canonical helper)
- Modify: `automations/describe.rs:223-226`
- Modify: `ui/workspace/view-automations.js`
- Modify: `ui/workspace/automations-controller.js`
- Test: `automations/run.rs`
- Test: `automations/rules.rs`
- Test: `twin/pack.rs`
- Test: `ui/test/automations.test.mjs`

Test-first: yes — `picks_mount_first_as_dir_rest_as_extras_without_knowledge_vault`, `picks_plus_extra_ref_dirs_limit_20`, `stage_vault_note_writes_first_pick`, `revoked_pick_skipped_and_logged`, `picks_block_send_automatically`, `reads_private_folders_shared_by_validate_and_lay_over`, `saved_vault_shown_as_matching_canonical_pick`, `unmatched_saved_vault_keeps_reading_old_vault`, `picks_stored_canonical`; JS checks that the old vault is not offered as a new pick and is reported as still in use.
- `pub fn reads_private_folders(a:&Automation)->bool` lives in `rules.rs`, and `may_send_alone` calls it.
- Picks list only `discover_knowledge_vaults`. The Meetings vault is untouched.

## Task 7: Relevance step, `kept[]` and the digest
**Files:**
- Create: `automations/relevance.rs`
- Modify: `automations/mod.rs`
- Modify: `automations/rules.rs` (`Automation.relevance`)
- Modify: `automations/run.rs` (output schema, record `kept`)
- Modify: `automations/tracked.rs:644` (`trackable(&Automation)`, `validate:655`)
- Modify: `automations/describe.rs` (lay_over uses new `trackable`)
- Modify: `ui/workspace/view-reports.js`
- Modify: `ui/workspace/view-automations.js`
- Test: `automations/relevance.rs`
- Test: `automations/run.rs`
- Test: `automations/tracked.rs`
- Test: `ui/test/view-reports.test.mjs`
- Create: `ui/test/fixtures/contract/automation-run-kept.json`

Test-first: yes — `relevance_only_on_schedule_flow_reading_chats_or_channels`, `kept_drops_post_ids_not_in_input`, `kept_drops_links_not_in_post_text_or_card`, `output_capped_50_posts_30_links_and_cut_flagged`, `preview_card_title_text_preferred_over_run_written`, `digest_links_first_then_posts_per_channel`, `digest_goes_to_today_and_reports`, `schedule_relevance_flow_is_trackable`, `track_needs_answer_opens_via_replay`, `no_link_is_fetched` (FakeRunner and fake Graph see no URL request).
- `Automation.relevance: Option<Relevance{description, inbox_fyi, track_needs_answer}>` with a description of 1–1000.
- `pub fn validate_kept(raw:&Value, input:&[ReadPost]) -> (Vec<Kept>, bool /*cut*/)`
- `pub fn render_digest(kept:&[Kept]) -> Vec<Block>`: Connect renders it, not Claude.

## Task 8: Inbox FYI mark and watched channels
**Files:**
- Modify: `repository.rs:2055` (`LOCAL_MESSAGE_FIELDS` + `keptBy`)
- Modify: `inbox.rs:479-503`
- Modify: `changes.rs`
- Modify: `graph.rs` (`watched_channels_for_connection`, channels-child limit)
- Modify: `automations/relevance.rs` (`fn inbox_message_id`)
- Modify: `ui/workspace/view-inbox.js:28-32`
- Modify: `ui/workspace/selectors.js`
- Test: `inbox.rs`
- Test: `graph.rs`
- Test: `automations/relevance.rs`
- Test: `ui/test/attention-parity.test.mjs` (existing cases unchanged)

Test-first: yes — `kept_source_key_resolves_channel_reply_to_inbox_id`, `kept_source_key_resolves_chat_post_to_inbox_id`, `kept_by_set_from_kept_on_synced_posts_only`, `kept_by_survives_sync`, `kept_post_lane_fyi_reason_names_every_flow`, `kept_by_after_channel_rules_before_channel_talk`, `unkept_chatter_keeps_today_lane`, `tracked_row_shows_stage_badge_only`, `inbox_fyi_channels_count_toward_20_limit`; the existing attention-parity fixture passes unchanged.
- **Step 1, verify the id mapping first.** `chats.rs:334-363` and the shared channel reader carry the raw Graph message id. Compare that id with the id of the Inbox message record that sync writes for the same post (`graph.rs:1951-1990` mappers), for one chat post and one channel reply. Use the result to decide what `kept[].sourceKey` holds.
  - If the record id is derived directly from the Graph id: `fn inbox_message_id(kept:&Kept) -> Option<String>` applies that derivation.
  - Fallback: resolve through a lookup of cached message records by `(conversationId, Graph message id)`, with the conversation key built as in `graph.rs:2046`.
  - A post that resolves to nothing is treated as not synced and gets no `keptBy`.

## Task 9: Check library, resolver and holds
**Files:**
- Create: `automations/library.rs`
- Modify: `automations/mod.rs`
- Modify: `automations/rules.rs` (`libraryChecks`, id uniqueness `:1284-1300`, outcomes-only `:1275`)
- Modify: `automations/checks.rs` (`run_checks:148`, reuse `:158-176`)
- Modify: `automations/run.rs` (`outcome_hold:734`)
- Modify: `twin/triage.rs` (optional quarantined `<message>` block in the batch builder)
- Modify: `ui/workspace/view-automations.js`
- Test: `automations/library.rs`
- Test: `automations/run.rs`
- Test: `automations/checks.rs`
- Test: `twin/triage.rs`
- Create: `ui/test/fixtures/contract/check-set.json`

Test-first: yes — `pattern_present_absent_uses_patterns_matcher`, `required_field_found_by_label`, `pii_email_phone_card_luhn_iban_fails_when_found`, `free_checks_spend_no_ai` (FakeRunner call count 0), `custom_checks_one_haiku_call_after_free_checks_only_for_matched`, `custom_check_message_stays_in_sanitized_message_block`, `results_namespace_library_survive_from_record`, `ids_unique_across_plugin_and_library`, `library_only_on_outcome_workflows`, `rust_kind_results_never_reused`, `custom_reused_only_on_instruction_hash_match`, `check_set_record_reads_and_expands`. Each hold gets its own test: `auto_send_held_when_library_check_has_no_result`, `auto_send_held_when_library_check_failed`, `auto_send_held_when_set_id_unresolved`, `auto_send_held_when_custom_check_call_fails`.
- The `check_set` record type `{name, checks: [LibraryCheck]}` is introduced here, with its read. T10 adds save, delete, users, copy and templates.
- `pub fn resolve_checks(core, a) -> Result<Resolved{plugin: Vec<CheckRef>, library: Vec<LibraryCheck>, unresolved_sets: Vec<String>}>`. `outcome_hold`, `run_checks`, `validate` and `describe` all read it.
- Custom checks reuse T3's prompt builder and schema with a 60 s timeout inside the run's lease. The inputs map as follows:
  - `items` = `(check id, instruction)`;
  - the trigger message (subject through `sanitize_line`, body through `sanitize_text`) goes in one quarantined `<message>` block, through a `message: Option<&str>` parameter added to `build_meaning_batch_prompt`;
  - the description is a fixed text, so the message never sits outside the quarantine.

## Task 10: Saved check sets and templates
**Files:**
- Modify: `automations/library.rs` (set save, delete and users)
- Modify: `automations/mod.rs` (set operations)
- Modify: `ui/workspace/view-automations.js` (set picker, "Copy and change", users list, templates `:105-230`)
- Modify: `ui/workspace/automations-controller.js`
- Test: `automations/library.rs`
- Test: `ui/test/automations-controller.test.mjs`

Test-first: yes — `save_refuses_unknown_set_id`, `delete_set_in_use_refused`, `set_users_lists_referencing_workflows`, `copy_and_change_detaches_inline`, `template_creates_named_set_on_first_use_or_reuses_existing`.

## Task 11: Describe rebuild keeps the new keys
**Files:**
- Modify: `automations/describe.rs` (`lay_over:193-260`, schema)
- Test: `automations/describe.rs` (key parity `:1119`)
- Create: `ui/test/fixtures/contract/automation-describe-v2.json` (new-shape copy of `automation-describe.json`; the old fixture stays unchanged)

Test-first: yes — `builder_schema_writes_patterns_and_meaning`, `lay_over_keeps_patterns_knowledge_folders_meaning_relevance_library_checks_when_omitted`, `lay_over_keeps_track_on_schedule_relevance_flow`; the schema key-parity test is updated.

---

**Negative-constraint pass**
- No second classifier, and the CR topic check is unchanged: T3 adds a beside-function and leaves `build_topic_relevance_prompt` and its callers untouched.
- No separate meaning queue: T2/T4 use `State.pending` plus the one `meaning_result` record.
- No message waiting for a judgment tracks or runs: T4/T5 (`unjudged_message_opens_nothing_and_starts_nothing`).
- No linked page is fetched: T7 (`no_link_is_fetched`).
- Kept posts that never synced are not stored in the Inbox: T8 (`synced_posts_only`).
- The cap cannot be edited: T4 shows it in Settings read-only.
- The Meetings vault choice is not touched: T6.
- Library checks are not offered on workflows without outcomes: T9.
- Plugin checks and their limit of 3 do not change: T9 keeps the `CheckRef` path.
- Old-shape fixtures do not change: Global constraints; every task adds new-shape fixtures only.
- No real mail or Teams messages are sent: Global constraints.
- No auto-approval is added: every new hold in T9 only holds.
