STATUS: DONE_WITH_CONCERNS
commit: a8c8edea
files: src-tauri/src/workspace/inbox.rs, src-tauri/src/workspace/mod.rs, src-tauri/src/workspace/automations/engine.rs, src-tauri/src/workspace/automations/mod.rs, ui/test/fixtures/attention-parity.json
tests: older_rows_keep_lane_last_row_reply, old_decision_loses_newer_wins, other_connection_items_ignored, tracked_critical_no_incident_no_trigger, hidden_item_row_has_no_lane_and_no_count, untracked_rows_unchanged; three AC15 records in attention-parity.json (attention_count_matches_the_shared_fixture)
test_command: cd src-tauri && PATH=$HOME/.cargo/bin:$PATH cargo test workspace::inbox; full `cargo test`; `cargo clippy -- -D warnings`; `npm test`

## TDD evidence
- RED: `cargo test workspace::inbox` EXIT=101 (a stub `raises_alerts` = today's `lane == "critical"` so the tests compiled). Failures: parity `left: 8 right: 9`; old_decision_loses_newer_wins `left: "fyi" right: "reply"`; older_rows_keep_lane_last_row_reply `"fyi"` vs `"reply"`; tracked_critical `"fyi"` vs `"critical"`; hidden `trackedHidden Null` vs `true`; untracked_rows_unchanged (tracked row equal to plain). Expected: no projection of tracked items yet. other_connection_items_ignored passed already: it guards the scoping (review focus) against regressions.
- GREEN: same command EXIT=0, 11 passed. Full cargo test: 1952 passed, 5 failed, all known environmental (commands::runner::tests::* x4, updates::tests::a_panicking_round_ends_and_the_schedule_goes_on). Clippy EXIT=0. cargo fmt applied.
- `UPDATE_CONTRACT_FIXTURES=1 cargo test contract`: no fixture changed (no snapshot fixture has a tracked_item, and untracked rows are unchanged). So no contract fixtures are committed.
- `npm test`: 1607 pass, 1 fail: `attentionMessages counts the shared parity fixture` (actual 8, expected 9). This is the expected failure until Task 8 updates the JS `attentionMessages`. No JS was changed.

## Interfaces produced
- `inbox::InboxInputs.tracked: HashMap<String, (TrackedItem, Option<Automation>)>`, keyed by conversation key and filled by `load_inputs` from `list_tracked(repo, c.id, w.id)` plus the workspace's `automation` records.
- Row fields, written only on rows of a tracked conversation: `trackedItemId` (= conversation key), `trackedFlow` (flow id), `trackedStage`, `trackedKind` (`needs_us|waiting|done`). `trackedHidden` and `trackedQuiet` are written only when true.
- Lane: only the `lastSourceId` row of a non-hidden item takes the stage lane. `needs_us` gives `reply`, or `critical` when `track.critical`. `waiting` gives `waiting`. `done` sets no stage lane. The reason is `Tracked by <flow name>: <stage label>`.
- A decision on that row wins only if `decisionAt > openedAt && decisionAt > manualAt`. Lifecycle and snooze still come from the decision, so Inbox Done still archives the row.
- `pub fn inbox::raises_alerts(m: &Record) -> bool`: true for `lane == "critical"` unless `criticalRule` starts with `tracked:`. Used by the incident candidates (mod.rs `refresh_incidents`) and the Critical-trigger set (engine.rs `unanswered_messages_at`).
- `attention_count`: a row with `trackedItemId` counts when its `trackedKind == "needs_us"`, once per `trackedItemId`. It still respects deleted, archived and snoozed, ignores `isMine`, `threadAnswered` and `acknowledgedAt`, and never counts `trackedHidden` rows. The total is today's count plus the set of tracked items. Task 8 must port this rule exactly to `attentionMessages`.

## Renames
None.

## Reused
- `prompts::conversation_key`: the row-to-item key (the spec forbids `thread_key`).
- `automations::current_stage`: the only place the stage is resolved.
- `automations::list_tracked`: already scoped by connection and workspace, which hides the other account's items.

## Standards applied
- Fields are added only when used, and untracked rows serialize byte-identically (AC12, tested by untracked_rows_unchanged).
- Existing parity records are unchanged. Only records were appended, plus `expected` going from 7 to 9 and an extended `_comment`.
- Surgical edits; testing-patterns parity and contract-fixture rules followed.

## Rulings
- Ruling: a done stage sets no lane, and the last row keeps today's chain lane — the dispatch lists the lanes as "reply/critical, waiting, none" — cost if wrong: in the window a done item's last row may still sit in its old lane until JS hides `trackedKind: done` rows (Task 8). The count already excludes it.
- Ruling: tracked fields go on every selected row of the conversation, not just the lane row — the badge and the Tracked filter need them on whichever row the list shows. Hidden items' rows also carry the fields, plus `trackedHidden`.
- Ruling: a hidden tracked row is skipped from the count entirely, including any lane it has from today's chain — per the dispatch ("skips trackedHidden rows") and the spec (switched-off flows are hidden from the count).
- Ruling: a losing (old) decision is ignored only for lane and reason; lifecycle and snooze still follow it — otherwise Inbox Done (decision plus manual move in the same second, not "newer") would un-archive the row.
- Ruling: incidentId is still computed the old way for tracked-critical rows; only `criticalRule` changes to `tracked:<flowId>`.
- Ruling: the decision test uses a shared predicate `raises_alerts`, tested in inbox.rs, instead of a Core-level incident test — the task names inbox.rs as the test file.

## Concerns
- File outside the list: `src-tauri/src/workspace/automations/mod.rs` (one line). `tracked` is a private module, so inbox.rs needed `current_stage`, `list_tracked` and `TrackedItem` re-exported `pub(in crate::workspace)`.
- engine.rs and mod.rs line numbers differ from the dispatch. The edits are the Critical-trigger set in `unanswered_messages_at` and the `critical` closure in `refresh_incidents`.
- JS `ui/workspace/view-inbox.js:260` treats any non-`manual` `criticalRule` as a Critical-rule link, which would also catch `tracked:` rules. That is for Task 8 or the UI tasks.
- `node --test ui/test/attention-parity.test.mjs` (and therefore `npm test`) fails on the new cases until Task 8.
