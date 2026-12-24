# Verification scenarios — flow-blocks-tracked-state

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| flow-blocks-tracked-state_TC_001 | Tracked rows show a Flow · Stage badge and sit in the lane of their stage kind | P1 | e2e_ui | AC6 |
| flow-blocks-tracked-state_TC_002 | The Tracked filter lists tracked items grouped by flow, quiet ones marked | P1 | e2e_ui | AC6 |
| flow-blocks-tracked-state_TC_003 | Today's Tracked section lists needs-us items per flow and opens the conversation | P1 | e2e_ui | AC7, AC4 |
| flow-blocks-tracked-state_TC_004 | Mark done from the badge menu moves the item and updates lane, Today and the count without reload | P1 | e2e_ui | AC8, AC16, AC5 |
| flow-blocks-tracked-state_TC_005 | A tracked-critical row shows in Critical, is not linked to the Critical rules, and still counts when acknowledged | P2 | e2e_ui | AC6, AC15 |
| flow-blocks-tracked-state_TC_006 | A switched-off tracking flow hides only its tracking: the conversation stays in its normal lane and count | P1 | e2e_ui | AC6, AC9 |
| flow-blocks-tracked-state_TC_007 | Untracked Inbox rows keep their lanes and the count adds only the tracked needs-us items | P1 | e2e_ui | AC12, AC9 |
| flow-blocks-tracked-state_TC_008 | The project's existing browser run passes unchanged | P3 | e2e_ui | AC12 |
| flow-blocks-tracked-state_TC_009 | The flow editor's Track step builds the track block on a mail trigger and is not offered on a schedule | P2 | e2e_ui | AC11, AC5 |
| flow-blocks-tracked-state_TC_010 | A matching message opens one tracked item; a track-only flow never starts Claude | P1 | e2e_cli | AC1, AC10 |
| flow-blocks-tracked-state_TC_011 | One flow owns a conversation; ties go by name then id; delete releases, switch-off keeps | P1 | e2e_cli | AC2 |
| flow-blocks-tracked-state_TC_012 | Replies, our side, closing phrases and acknowledgements move the item as the flow names, idempotently | P1 | e2e_cli | AC3, AC5, AC14 |
| flow-blocks-tracked-state_TC_013 | Runs start only when the item ends the round needing us, on all three offer paths | P1 | e2e_cli | AC4 |
| flow-blocks-tracked-state_TC_014 | Manual moves, Inbox Done/Waiting and lane precedence through the workspace operation | P1 | e2e_cli | AC8, AC9, AC16 |
| flow-blocks-tracked-state_TC_015 | Attention parity fixture and untracked byte-stability hold in Rust and JS | P1 | e2e_cli | AC15, AC12, AC15: new parity cases pass in Rust and JS |

### flow-blocks-tracked-state_TC_001 — Tracked rows show a Flow · Stage badge and sit in the lane of their stage kind

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. open the Inbox Needs reply lane → the needs-us item's newest row is listed with the badge 'Budget requests · Needs you'
2. look for the item's older row → it keeps its own FYI lane and is not in Needs reply
3. open the Waiting lane → the waiting item's newest row (my own reply) is listed with the badge '· Waiting for operator'
4. check every open lane for the done item → its newest row is in no lane

- Verification: spec AC6 / story AC3; DOM of .ws-inbox-row and .ws-tracked-badge per lane
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_002 — The Tracked filter lists tracked items grouped by flow, quiet ones marked

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. click the Tracked chip → the list shows one group per flow, sorted by name, with item counts
2. read the Budget group → needs-us, waiting, done and quiet items are listed once each; the quiet one is marked quiet
3. look for the switched-off flow's conversation → it is not listed

- Verification: spec AC6 (mockup option C) and Retention: quiet stays in the filter, switched-off is hidden
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_003 — Today's Tracked section lists needs-us items per flow and opens the conversation

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. open Today → a Tracked section inside Needs your reply lists Budget requests and Access requests, needs-us items only
2. check the ordinary list → tracked needs-us rows are not listed twice
3. click the Budget item → the Inbox opens with that conversation selected in the reader

- Verification: spec AC7 / story AC4 (overdue items deferred to the working-hours child)
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_004 — Mark done from the badge menu moves the item and updates lane, Today and the count without reload

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. open the needs-us Budget item in the reader and open its badge menu → the menu lists the flow's stages with the current one checked, and Mark done
2. click Mark done → a tracked_move operation is sent with only {itemId, done: true} and the snapshot revision
3. look at Needs reply, Today and the sidebar Inbox count without reloading → the row left Needs reply, the Budget group left Today's Tracked section and the count dropped by one

- Verification: spec AC8, AC16 / story AC5 (notifications and the linked task deferred); bridge call log and DOM
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_005 — A tracked-critical row shows in Critical, is not linked to the Critical rules, and still counts when acknowledged

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. open the Critical lane → the Access item's row is listed with its badge
2. open it in the reader → the reason is plain text, not a link to the Critical rules
3. compare the sidebar count → the acknowledged tracked-critical item is counted once

- Verification: spec Approach 5 'Critical is display only' and AC15 case 3
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_006 — A switched-off tracking flow hides only its tracking: the conversation stays in its normal lane and count

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. open Needs reply → the switched-off flow's conversation is listed by its own lane, with no tracked badge
2. open Today → it is in the ordinary Needs your reply list, not in the Tracked section
3. compare the sidebar count → it counts as an ordinary reply

- Verification: user decision 2026-12-18; spec Retention 'switched off: hidden from lanes, Today and the count' read as hiding the tracking only
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_007 — Untracked Inbox rows keep their lanes and the count adds only the tracked needs-us items

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. open the Inbox without tracked records and note every lane's rows and the sidebar count → baseline recorded
2. open it again with the tracked records added → every untracked row is in the same lane, and the count equals the baseline plus the needs-us tracked items plus the switched-off reply

- Verification: spec AC12 and AC9 (counted once per conversation)
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_008 — The project's existing browser run passes unchanged

**Preconditions**

- the project browser harness, unmodified
- PLAYWRIGHT_CORE set

1. run ui/test/browser/workspace-e2e.mjs (all default checks) → every check passes; workflows without tracking and untracked rows behave as before

- Verification: spec AC12; the harness exit code and its pass count
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_009 — The flow editor's Track step builds the track block on a mail trigger and is not offered on a schedule

**Preconditions**

- workspace window loaded in Chromium against the project browser harness (mocked native bridge)
- snapshot holds a Budget flow (Needs you -> Waiting for operator -> Set), an Access flow with Critical on, a switched-off Ops flow and the fixture workflows without tracking

1. create a mail workflow, add the Track step, add a stage, add a closing phrase and an our-side address, save → automation_save carries track with 4 stages, the phrase and the our-side person
2. switch a new workflow to a schedule trigger and open Add step → Track is not offered

- Verification: spec Approach 1 and AC11 (tracking on the three message triggers only)
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_010 — A matching message opens one tracked item; a track-only flow never starts Claude

**Preconditions**

- repository checkout at the verified HEAD
- fakes only: FakeRunner, Graph endpoint fakes, no Microsoft tenant

1. run the sync-round tests track_only_flow_opens_item_without_run, baseline_round_opens_nothing, second_match_same_conversation_updates_item, run_now_refuses_a_track_only_flow, track_only_flow_never_offers_a_run, track_only_saves_without_prompt → all pass: one item in the first needs-us stage, none on the baseline round, a second message updates the same item, no run queued

- Verification: spec AC1, AC10 / story AC1, AC23; cargo test exit code per named test
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_011 — One flow owns a conversation; ties go by name then id; delete releases, switch-off keeps

**Preconditions**

- repository checkout at the verified HEAD
- fakes only: FakeRunner, Graph endpoint fakes, no Microsoft tenant

1. run owned_conversation_ignores_second_flow, same_round_tie_goes_to_name_then_id, deleting_flow_releases_conversation, switched_off_owner_keeps_item → all pass

- Verification: spec AC2
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_012 — Replies, our side, closing phrases and acknowledgements move the item as the flow names, idempotently

**Preconditions**

- repository checkout at the verified HEAD
- fakes only: FakeRunner, Graph endpoint fakes, no Microsoft tenant

1. run the classifier and move tests in automations::tracked (ack, closing from their side, question mark, quoted history, Teams same name other id, our-side address, our side before their latest, stage_since, closing sets done, manual holds through ack, re-added message, round applied twice) and engine closing_phrase_past_the_preview_is_read_from_the_own_text, their_acknowledgement_on_needs_us_item_queues_no_run, describe_lists_teams_senders_by_id_dedup → all pass

- Verification: spec AC3, AC5, AC14 / story AC2
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_013 — Runs start only when the item ends the round needing us, on all three offer paths

**Preconditions**

- repository checkout at the verified HEAD
- fakes only: FakeRunner, Graph endpoint fakes, no Microsoft tenant

1. run their_then_my_reply_same_round_no_run, unanswered_tick_skips_a_waiting_tracked_conversation, unanswered_reoffer_skipped_when_waiting, closing_phrase_drops_held_back_source_without_cooldown, tracked_critical_row_starts_no_critical_run → all pass

- Verification: spec AC4
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_014 — Manual moves, Inbox Done/Waiting and lane precedence through the workspace operation

**Preconditions**

- repository checkout at the verified HEAD
- fakes only: FakeRunner, Graph endpoint fakes, no Microsoft tenant

1. run tracked_move_rejects_unknown_stage, tracked_move_stale_revision_refused, tracked_move_writes_only_manual_fields, inbox_done_on_tracked_sets_first_done_stage, undo_of_inbox_done_reopens_the_tracked_item, mark_all_done_moves_the_tracked_item_and_undo_reopens_it, old_decision_loses_newer_wins, older_rows_keep_lane_last_row_reply, done_item_last_row_leaves_the_lanes, hidden_item_row_counts_as_untracked, hidden_when_flow_off_done_8d_or_quiet_30d, automation_enabled_or_track_change_resets, contract_fixture_changes_tracked_move → all pass

- Verification: spec AC8, AC9, AC16 / story AC5, AC6
- Disposition: automate — run by verification

### flow-blocks-tracked-state_TC_015 — Attention parity fixture and untracked byte-stability hold in Rust and JS

**Preconditions**

- repository checkout at the verified HEAD
- fakes only: FakeRunner, Graph endpoint fakes, no Microsoft tenant

1. run cargo attention_count_matches_the_shared_fixture, untracked_rows_unchanged, old_record_round_trips_byte_identical, prune_spares_open_item_last_source → all pass
2. run node --test ui/test/attention-parity.test.mjs → passes with the three new tracked cases and the unchanged older cases

- Verification: spec AC15 and AC12; the review's pending-stage-7 row
- Disposition: automate — run by verification

