# Verification scenarios — flow-blocks-relevance

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| flow-blocks-relevance_TC_001 | Held mail a flow never claims goes back to the Communication Rule (judged not relevant, flow off, flow deleted) | P1 | e2e_cli | AC2, AC9 |
| flow-blocks-relevance_TC_002 | The Twin keeps its saved vault paths working | P1 | e2e_cli | AC5, AC9 |
| flow-blocks-relevance_TC_003 | Old cooldown (held_back) entries survive a flow switch-off and load unchanged | P1 | e2e_cli | AC9 |
| flow-blocks-relevance_TC_004 | A re-saved old vault-reading flow still mounts the Twin's extra folders | P1 | e2e_cli | AC5, AC9 |
| flow-blocks-relevance_TC_005 | Fail-closed holds stop an automatic send (failed, missing or unresolved library check, failed custom-check call) | P1 | e2e_cli | AC6 |
| flow-blocks-relevance_TC_006 | A meaning batch answer without exactly its ids fails closed | P1 | e2e_cli | AC2 |
| flow-blocks-relevance_TC_007 | An IBAN followed by words is detected by the personal-data check | P1 | e2e_cli | AC6 |
| flow-blocks-relevance_TC_008 | Pattern filters match only when every filter holds; invalid patterns are refused naming the field | P2 | e2e_cli | AC1 |
| flow-blocks-relevance_TC_009 | Meaning match: a waiting message does nothing until judged; a judged match runs, tracks and claims next round within cap and cooldown | P2 | e2e_cli | AC2 |
| flow-blocks-relevance_TC_010 | Relevance run keeps only read posts and links; digest leads with links and opens none | P2 | e2e_cli | AC3 |
| flow-blocks-relevance_TC_011 | Kept posts show as FYI in the Inbox naming every flow; chatter keeps its lane | P2 | e2e_cli | AC4 |
| flow-blocks-relevance_TC_012 | Saved check sets: users listed, in-use delete refused, templates create or reuse the named set; free checks spend no AI | P2 | e2e_cli | AC7, AC8 |
| flow-blocks-relevance_TC_013 | Knowledge folder picks mount without the old vault read | P2 | e2e_cli | AC5 |
| flow-blocks-relevance_TC_014 | Describe rebuild keeps the new keys and contract fixtures are current | P2 | e2e_cli | AC9 |
| flow-blocks-relevance_TC_015 | Workspace UI (automations editor, Inbox, Settings, Reports) renders against the fake bridge in both themes | P2 | e2e_ui | AC10 |

### flow-blocks-relevance_TC_001 — Held mail a flow never claims goes back to the Communication Rule (judged not relevant, flow off, flow deleted)

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → the Communication Rule acts on the mail once the flow judges it not relevant, is switched off or is deleted

- Verification: User decision: keep old behaviour; spec Approach 2 Lifecycle. Tests: a_judged_no_hands_the_mail_back_to_the_rule, waiting_mail_goes_back_to_the_rule_when_its_flow_is_off_or_deleted, meaning_pending_of_outcome_flow_is_claimed, a_release_for_one_flow_is_not_offered_to_another
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_002 — The Twin keeps its saved vault paths working

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → a saved vaultRoot written another way resolves to the canonical Knowledge pick; an unmatched saved vault keeps reading its old vault

- Verification: User decision: keep old behaviour; spec Approach 5 Old records. Tests: saved_vault_shown_as_matching_canonical_pick, unmatched_saved_vault_keeps_reading_old_vault, twin::pack::tests
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_003 — Old cooldown (held_back) entries survive a flow switch-off and load unchanged

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → held-back mail survives off and on; the saved held_back form loads as cooldown pending and round-trips byte identical

- Verification: User decision: keep old behaviour; spec Approach 2 One pending set. Tests: a_held_back_mail_survives_a_flow_switched_off_and_on, held_back_entries_survive_flow_off_and_cache_and_prune_returns_what_it_drops, old_held_back_state_loads_as_cooldown_pending, old_held_back_state_round_trips_byte_identical
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_004 — A re-saved old vault-reading flow still mounts the Twin's extra folders

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → the run mount includes the Twin's extra folders read-only for the re-saved vault pick

- Verification: User decision: keep old behaviour; spec Approach 5. Tests: the_twin_vault_pick_keeps_the_twins_extra_folders, the_twin_vault_pick_keeps_its_extra_folders_without_a_mode_or_root
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_005 — Fail-closed holds stop an automatic send (failed, missing or unresolved library check, failed custom-check call)

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → no send is made; the outcome is held for approval with the check named

- Verification: Spec Approach 6 Holds. Tests: auto_send_held_when_library_check_failed, auto_send_held_when_library_check_has_no_result, auto_send_held_when_set_id_unresolved, auto_send_held_when_custom_check_call_fails, save_refuses_unknown_set_id
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_006 — A meaning batch answer without exactly its ids fails closed

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → nothing is cached or counted; the batch is retried with backoff and split after a second failure

- Verification: Spec Approach 2 Batch answers. Tests: batch_answer_missing_id_fails_closed, batch_answer_extra_or_duplicate_id_fails_closed, batch_answer_with_exact_ids_returns_verdicts, failed_batch_not_counted_not_cached_retried_1_5_15_min_then_split
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_007 — An IBAN followed by words is detected by the personal-data check

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → the personal-data check fails with IBAN found; non-ASCII IBAN-like text does not panic

- Verification: Spec Approach 6 personal data. Tests: iban_followed_by_words_is_found, pii_email_phone_card_luhn_iban_fails_when_found, non_ascii_iban_like_text_does_not_panic
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_008 — Pattern filters match only when every filter holds; invalid patterns are refused naming the field

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → match only when all filters and keywords hold; save refused naming trigger.patterns

- Verification: Spec Approach 1. Tests: pattern_filters_all_must_hold_with_keywords, a_body_pattern_reads_the_full_mail_text, invalid_pattern_refused_naming_trigger_patterns, patterns_on_non_message_trigger_refused, more_than_10_patterns_refused
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_009 — Meaning match: a waiting message does nothing until judged; a judged match runs, tracks and claims next round within cap and cooldown

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → waiting message starts no run; judged match tracks, runs and claims; burst stays in run cap and cooldown; judge claimed below drafts

- Verification: Spec Approach 2. Tests: message_passing_filters_enters_pending_meaning_not_run, judged_match_runs_tracks_and_claims_next_round, judged_burst_for_one_flow_respects_hourly_cap_and_cooldown, meaning_judge_claimed_below_interactive_and_one_background, round_runs_with_released_pending_and_no_new_messages
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_010 — Relevance run keeps only read posts and links; digest leads with links and opens none

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → kept[] holds only input posts and links in their text or card; digest links first, preview card preferred; no link fetched

- Verification: Spec Approach 3. Tests: kept_drops_post_ids_not_in_input, kept_drops_links_not_in_post_text_or_card, preview_card_title_text_preferred_over_run_written, digest_links_first_then_posts_per_channel, digest_goes_to_today_and_reports, no_link_is_fetched
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_011 — Kept posts show as FYI in the Inbox naming every flow; chatter keeps its lane

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → kept synced posts get lane fyi naming every flow; unkept chatter keeps today's lane

- Verification: Spec Approach 4. Tests: inbox_fyi_run_marks_kept_posts_that_synced, kept_post_lane_fyi_reason_names_every_flow, unkept_chatter_keeps_today_lane, kept_by_after_channel_rules_before_channel_talk, kept_posts_open_nothing_without_track_needs_answer
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_012 — Saved check sets: users listed, in-use delete refused, templates create or reuse the named set; free checks spend no AI

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → set users listed; delete refused while in use; template reuses set; free checks make no Claude call; custom checks one cheapest-model call

- Verification: Spec Approach 6 and 7. Tests: set_users_lists_referencing_workflows, delete_set_in_use_refused, template_creates_named_set_on_first_use_or_reuses_existing, free_checks_spend_no_ai, custom_checks_one_haiku_call_after_free_checks_only_for_matched
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_013 — Knowledge folder picks mount without the old vault read

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → first pick is the run dir, rest are read-only extras; limit 20; stageVaultNote writes to first pick; builder never offers the old vault

- Verification: Spec Approach 5. Tests: picks_mount_first_as_dir_rest_as_extras_without_knowledge_vault, picks_plus_extra_ref_dirs_limit_20, stage_vault_note_writes_first_pick, builder_picks_offered_knowledge_folders_never_the_old_vault, reads_private_folders_shared_by_validate_and_lay_over
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_014 — Describe rebuild keeps the new keys and contract fixtures are current

**Preconditions**

- Core opened by test_core with FakeRunner and FakeGraph; no live Microsoft tenant, no real Claude model

1. run the named fakes-based end-to-end tests through Core (cargo test, src-tauri) → every named test reports ok, exit 0
2. inspect the asserted outcome → lay_over keeps the five keys; contract fixture tests pass without UPDATE_CONTRACT_FIXTURES

- Verification: Spec Approach 8. Tests: lay_over_keeps_patterns_knowledge_folders_meaning_relevance_library_checks_when_omitted, contract_fixtures
- Disposition: automate — run by verification

### flow-blocks-relevance_TC_015 — Workspace UI (automations editor, Inbox, Settings, Reports) renders against the fake bridge in both themes

**Preconditions**

- ui/ served on loopback with the mocked native bridge and contract fixtures

1. run ui/test/browser/workspace-e2e.mjs with the mocked native bridge → all checks pass except the 4 known pre-existing baseline failures (Analytics A5 KPI notes; Updates no update banner on Today, dark and light)
2. inspect the screenshots for the automations pages → no horizontal overflow, no page errors

- Verification: Testing guide Browser E2E; no real mail or Teams message is sent.
- Disposition: automate — run by verification

