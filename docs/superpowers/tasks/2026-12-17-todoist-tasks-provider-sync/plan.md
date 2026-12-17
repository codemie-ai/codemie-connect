# Two-way task sync with the task provider — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Connect's edits, creates, dismissals and column moves of provider tasks reach the active provider exactly once through one sync round (push, then `list`), with token/offline states in Settings › Tasks.
**Architecture:** Bookkeeping rows (kind `task_sync`) in the repository's `records` table, unversioned and hidden from snapshot and delta. `provider_round` starts one spawned round under `ProviderList`'s existing `seq`/`in_flight`/`not_before`. Creates and linked-copy edits are derived at push time, so no record writer changes. `provider_view` composes the shown list.
**Tech stack:** Rust (`src-tauri/`, `cargo test`), vanilla JS UI (`node --test`), contract fixtures.
**Spec:** `spec.md` (this directory). Commit per task using the repository's existing convention.

## Global Constraints
- At most 50 entries per round, pushed in order, then one `list`. Backoff doubles from 30 s to 10 min, resets on a good round. `rate_limited:<n>` waits n, capped at 3600 s.
- Provider codes match only at the start of the plugin message: `needs_token:`, `offline:`, `rate_limited:<n>:`, `refused:`, `not_found:`.
- Store at most 200 characters of a provider id. Escape the token sentence and cap it at 200 characters.
- Copy: "N changes waiting to be sent". "Todoist didn't accept a change to '<task>'" ("Todoist" = the provider name).
- Lock order: take `ProviderList` last. Copy the flags out and release it before `meeting_lock` or `repo()`.
- No token in the snapshot, the delta or the webview. Columns, owners, notes and labels are never sent.

## Transaction finding (settles the spec's Known gap 4)
The two cannot share a transaction today. `task_save` writes through `Repository::put_record` (`repository.rs:916-922`), which opens and commits its own `self.db.transaction()` with a `bump`. Every `Repository` method owns its own transaction, and none takes an outer one. With the derived-create design, no `task_save`/`task_delete` caller needs a bookkeeping write:
- creates and linked-copy edits are derived from the records at push time;
- the only "task change → row" pairs are the provider-task operation (entry + column row) and activation (period + link resets). These write only bookkeeping rows.

The plan therefore adds one `Repository::put_bookkeeping(puts, deletes)` that writes every row of a change in one transaction with no bump. B1's "same transaction" holds for every row-causing change, and `task_save` is left untouched.

## Row layout (kind `task_sync`, `workspace_id` personal, `connection_id` '')
| id | body |
|---|---|
| `e:<plugin>:<entryId>` | `{plugin, op: update\|complete\|remove, taskId, fields:{text?,due?}, state: pending\|sent, at}` |
| `l:<plugin>:<recordId>` | `{plugin, recordId, requestId, providerId?, state: sent\|confirmed, sent:{text,due,status}}` |
| `c:<plugin>:<providerId>` | `{plugin, status: todo\|doing\|waiting}` |
| `p:<plugin>` | `{plugin, periods:[{from, to?}]}` |

Mapping to workspace-next: its states map as Ready→`read`, NeedsToken→`token`, Offline→`offline`, RateLimited→`slowed`, Syncing→`read` with `pending>0`, Local→`pending`. Its outbox entry's `{id, op, taskId, fields}` keeps the same names.

## Review Focus
1. An edit queued while a round awaits must survive. Entries are deleted by id only (Task 5 test `edit_during_push_survives`).
2. A record edited between becoming eligible and its create being sent goes out with its current values (Task 6 `create_carries_values_at_push_time`).
3. When a provider sentence contains another code mid-text, only the first prefix counts (Task 1 `classify_matches_only_at_start`).
4. A restart mid-create replays the same `requestId` and key and never sends a second create while the first is in flight (Task 6 `restart_replays_same_request_id`).
5. After a switch back to `provider`, the old list stays hidden until the activation read lands (Task 4 `reactivation_clears_stale_list`).

---

## Task 1: Provider problem classifier and host `not_found` as `NotLoaded`
**Files:**
- Create: `src-tauri/src/workspace/task_sync/mod.rs`, `src-tauri/src/workspace/task_sync/problems.rs`
- Modify: `src-tauri/src/workspace/mod.rs` (declare `mod task_sync`)
- Modify: `src-tauri/src/plugins/manager.rs:479-493`
- Modify: `src-tauri/src/workspace/task_provider.rs:89-105,276-282`
- Test: `src-tauri/src/workspace/task_sync/problems.rs`, `src-tauri/src/plugins/manager.rs` tests

**Produces:** `pub(crate) enum Problem { Token(String), Offline, RateLimited(i64), Refused(String), Gone, Retry }` and `pub(crate) fn classify(e: &AskError) -> Problem`.
- `Gone` is only a `plugin_error: not_found:` error.
- `Retry` covers a timeout, `NotLoaded`, a host `not_found:` and an uncoded error.

Test-first: yes — `classify_matches_only_at_start` in `problems.rs` asserts:
- `AskError::Error("plugin_error: offline: needs_token: x")` gives `Offline`;
- `"plugin_error: not_found: gone"` gives `Gone`;
- `"not_found: todoist has stopped"`, `"not_found: nothing provides “tasks:update”"`, `"not_found: \"todoist\" isn't on in Connect"` and `NotLoaded` each give `Retry`;
- `"plugin_error: rate_limited:9000: x"` gives `RateLimited(3600)`.

It fails today because `classify` does not exist. In `manager.rs`, `ask_tasks_host_not_found_is_not_loaded` asserts that a host `ErrorCode::NotFound` maps to `AskError::NotLoaded`. It fails because `ask_error` turns it into `Error`.
- [ ] Write both tests and run `cargo test classify ask_tasks_host` (expect a compile error or FAIL).
- [ ] Implement `classify`. In `ask_tasks` only, map `ErrorCode::NotFound` to `NotLoaded` and leave `ask_error` unchanged. Replace the read's `rate_limited()` (`task_provider.rs:100-105`) with `classify`. Expect `rate_limited_delays_next_read` to pass once its error strings are given the `plugin_error: ` prefix.
- [ ] Run `cargo test task_provider classify` and expect PASS.

## Task 2: Bookkeeping rows and the one-transaction writer
**Files:**
- Create: `src-tauri/src/workspace/task_sync/store.rs`
- Modify: `src-tauri/src/workspace/repository.rs:787` (add `'task_sync'` to `NOT IN`) and `:933-939` (add the method next to `put_record_unversioned`)
- Modify: `src-tauri/src/workspace/changes.rs:194` (add `"task_sync"`)
- Test: `src-tauri/src/workspace/task_sync/store.rs`

**Produces:**
- `Repository::put_bookkeeping(&mut self, puts: &[Record], deletes: &[(&str /*kind*/, &str /*id*/)]) -> Result<()>`: one transaction, no `bump`.
- In `store.rs`: `entries(r, plugin) -> Vec<Entry>` in `at` order, `links(r, plugin)`, `columns(r, plugin)`, `periods(r, plugin)`, plus row constructors per the layout table above. They live with the typed `Entry`, `Link`, `Column` and `Periods` structs (serde, camelCase).

Test-first: yes — `bookkeeping_is_unversioned_and_hidden` in `store.rs` writes an entry and a link with `put_bookkeeping`, then asserts:
- the revision is unchanged;
- the snapshot records hold no `task_sync`;
- `changes_since` returns no `task_sync` row;
- the rows survive reopening the repository.

It fails today because `put_bookkeeping` does not exist.
- [ ] Write the test and see it FAIL. Implement. Run `cargo test task_sync::store` and expect PASS.

## Task 3: Provider-task operation, coalescing, Undo and the native refusal
**Files:**
- Modify: `src-tauri/src/workspace/models.rs:156-157` (add `ProviderTask`)
- Modify: `src-tauri/src/workspace/mod.rs:2053` (dispatch)
- Modify: `src-tauri/src/workspace/tasks.rs:717-725` (refusal message)
- Create: `src-tauri/src/workspace/task_sync/op.rs`
- Test: `src-tauri/src/workspace/task_sync/op.rs`, `src-tauri/src/workspace/tasks.rs` tests

**Consumes:** Task 2 `put_bookkeeping` and `entries`.

**Produces:** `Core::provider_task_op(&self, req) -> Result<Value>` for `provider_task {id, status?|text?|due?|remove?|withdraw?:entryId}`.
- It refuses unless `provider_owns(id)` holds. That already fails closed when the list is unreadable or not in use.
- It accepts only status, text, due, remove and withdraw. Any other field is a validation error.
- `status` → `done`/`dismissed` gives a `complete` entry. `remove` gives a `remove` entry. `todo|doing|waiting` writes a column row only. `review` is refused.
- Text and due coalesce into the task's pending `update` entry. A `sent` entry is never rewritten.
- The column row and the entry are written in one `put_bookkeeping` call.
- `withdraw` deletes the entry only while it is `pending`, else it is refused.
- The answer is `{entryId?}`.
- The native refusal reads "This task comes from your task provider. Change it with provider_task." It must name the provider operation. Keep it short.

Test-first: yes — `provider_task_refuses_unknown_id_and_queues_nothing` in `op.rs`:
- with a read list `items(2)`, `{id:"zz", status:"done"}` errs and `entries` is empty;
- with the list unreadable, `{id:"t0"}` errs;
- `{id:"t0", text:"a"}` then `{id:"t0", due:"2027-01-01"}` gives one entry `{op:update, fields:{text:"a",due:"2027-01-01"}}`;
- `{id:"t0", owner:"x"}` errs;
- `{id:"t1", status:"doing"}` gives a column row and no entry.

It fails today because `Operation::ProviderTask` does not exist. Also `withdraw_only_while_pending`.
- [ ] Write the tests and see them FAIL. Implement. Update the expected message in the `refuse_provider_id` tests (`tasks.rs:1624-1709`). Run `cargo test task_sync::op tasks::` and expect PASS.

## Task 4: On-periods, link reset, identity hold and the stale list
**Files:**
- Modify: `src-tauri/src/workspace/task_provider.rs:214-257`
- Test: `src-tauri/src/workspace/task_provider.rs` tests

**Consumes:** Task 2 `store`.

**Produces:** `provider_round` returns an `Activation { plugin, on: bool }` change in addition to the read decision. After releasing `ProviderList`, the caller writes the change with `put_bookkeeping`:
- **on:** open a period `{from: now}` and reset every link's `sent` to the record's current text/due/status;
- **off:** close the open period.

`ProviderList.held` is true while the provider, `chosen` and the rows' plugin disagree. Rows of other plugins are never read, sent or deleted. On activation, clear `tasks` and set `state` to `Pending` until the read lands (CR-015).

Test-first: yes — `reactivation_clears_stale_list` asserts:
- after a good read of `items(2)`, `set_task_list("connect")` then `"provider"` and one `provider_round` leaves `provider_view()["tasks"] == []` with state `pending`;
- the `p:todo` row holds two periods, the first closed.

It fails today because nothing clears tasks on reactivation and no periods are stored. Also `other_identity_rows_held`: entries for `e:other:*` stay stored and unsent while `todo` is active.
- [ ] Write the tests and see them FAIL. Implement. Run `cargo test task_provider` and expect PASS.

## Task 5: The sync round — push in order, backoff, then `list`
**Files:**
- Create: `src-tauri/src/workspace/task_sync/round.rs`
- Modify: `src-tauri/src/workspace/task_provider.rs:43-66,192-311` (`ProviderList` gains `backoff: i64`, `token_hold: bool`, `answered: Vec<Entry>` (each answered entry's `taskId`, `op` and `fields`, cleared when a read is applied), `refused: Option<String>`, `problem: Option<Problem>`)
- Test: `src-tauri/src/workspace/task_sync/round.rs`, with a scripted `PluginCaller` there (per-op answer queue, optional late answer through a oneshot)

**Consumes:** Task 1 `classify`, Task 2 `store`, Task 4 `held`.

**Produces:** `maybe_read_provider` spawns `run_round(core, seq, plugin)`, which pushes then does the read. The push is not wrapped in the 10 s timeout, so `in_flight` stays set until the ask resolves. The read keeps `DEADLINE`.

Push:
- Take up to 50 pending entries in order. Each is sent as `ask_tasks(op, {id: taskId, ...fields, requestId: entryId})` and marked `sent` first.
- On `Ok`, copy the entry into `answered`, then delete its row by id. `Gone` (B4) or `Refused` also delete the entry by id. `Refused` sets `refused` to the task text.
- `Retry`, `Offline`, `Token` and `RateLimited` stop the push. They set `not_before` from `backoff` (30 s, doubling to 600 s) or from the `rate_limited` n (≤3600). `Token` sets `token_hold`.
- A good `list` resets `backoff`, `token_hold` and `refused`. A settings change clears `token_hold`.

A round runs when entries are pending, or derived changes are pending (Task 6), or a read is due.

Test-first: yes — `retryable_failure_ends_push_and_backs_off`: three pending entries, the first answered `plugin_error: offline: no network`.
- Asserts one ask, all three entries kept, `not_before == T+30`.
- The next failure gives `T+30+60`.
- A good round sends all three in order and resets backoff.

It fails today because rounds never push. Also:
- `edit_during_push_survives`: an entry added while the first ask is pending remains after the answer.
- `host_not_found_keeps_entry`: one case each for "has stopped", "nothing provides", "isn't on in Connect" and `NotLoaded` (plan note).
- `refused_drops_one_and_sends_rest`.
- `provider_not_found_drops_entry` (AC5).
- `no_round_while_push_in_flight`.
- [ ] Write the tests and see them FAIL. Implement. Run `cargo test task_sync::round task_provider` and expect PASS.

## Task 6: Derived creates and linked-copy edits
**Files:**
- Create: `src-tauri/src/workspace/task_sync/derive.rs`
- Modify: `src-tauri/src/workspace/task_provider.rs:152-183` (`map_item` keeps `key`)
- Modify: `src-tauri/src/workspace/task_sync/round.rs`
- Test: `src-tauri/src/workspace/task_sync/derive.rs`

**Consumes:** Task 2, Task 4 periods, Task 5 round.

**Produces:** `fn creates(records: &[Record], links, periods) -> Vec<Record>`. A record qualifies when all of these hold:
- the stored `workspace_id == "personal"`;
- `status_of` is `todo|doing|waiting|done`;
- it has no link for this plugin;
- `createdAt` falls in a period.

`fn linked_edits(records, links) -> Vec<(Link, update|complete)>` finds links that are `confirmed` and whose `sent` differs from the record. The round pushes these before the stored entries. For a create:
1. store the link `{requestId: new, state: sent}` first, or reuse the existing one on a resend;
2. ask `create {text, due, key: recordId, requestId}`, and follow with `complete` when the record is Done;
3. store `providerId` capped at 200 characters.

A link becomes `confirmed` when a good read shows an item with `key == recordId`. A link that is `sent` with a `providerId`, or still in flight, is never created again.

Test-first: yes — `create_sent_once_across_replay` in `derive.rs`: a personal todo record created in-period.
- A round sends one `create` with `key` = record id.
- The answer is lost (timeout). The next round, after it resolves late, sends no second `create`.
- After `Core` is rebuilt over the same dir with the link `sent` and no `providerId`, the resend carries the identical `requestId`.

It fails today because nothing derives creates. Also:
- `restart_replays_same_request_id`;
- `review_and_other_workspace_never_sent` (AC2/AC10: a `review` record and a `work`-workspace todo produce no ask);
- `created_outside_period_not_sent`;
- `create_carries_values_at_push_time` (an edit after eligibility is in the create);
- `linked_copy_edit_sent_after_outage` (AC6);
- `done_record_created_then_completed`.
- [ ] Write the tests and see them FAIL. Implement. Run `cargo test task_sync` and expect PASS.

## Task 7: Shown list, overlay, columns and provider state in `provider_view`
**Files:**
- Modify: `src-tauri/src/workspace/task_provider.rs:330-352`
- Modify: `src-tauri/src/workspace/mod.rs:1425`
- Modify: `src-tauri/src/workspace/changes.rs:317`
- Test: `src-tauri/src/workspace/task_provider.rs` tests
- Modify: `ui/test/fixtures/contract/task-provider.json`, `task-records.json`, `task-delete.json`, `changes-since.json`

**Consumes:** Tasks 2-6. Read the rows with `repo()` before taking `ProviderList`.

**Produces:** `provider_view` composes the list:
- provider tasks with pending/sent entry fields laid over them;
- done/removed hidden;
- `answered` entries (their stored `taskId`, `op` and `fields`) kept overlaid until the next applied read;
- each column row's status applied;
- rows for ids missing from a good read pruned;
- personal records awaiting create and `review` records added as `provider:false`;
- linked copies omitted.

It also adds `state` ∈ `pending|read|token|offline|slowed|unreadable`, `syncMessage` (token sentence ≤200 chars), `retryAt`, `pending` (entries + derived + held), `pendingIds` (the ids of stored entries still `pending`) and `refused:{text}`. Each item carries `provider` and `readAt`, which stays the last good sync. Regenerate the fixtures with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` and commit the JSON.

Test-first: yes — `overlay_and_columns_compose_the_shown_list`:
- after a read of `p1`/`p2`, a pending `update{text:"Mine"}` on `p1` and a provider read where `p1.due` changed show `p1` with text "Mine" and the new due (AC4);
- a column row `doing` on `p2` shows `status:"doing"` after a restart (AC2);
- a pending `complete` hides `p2`;
- a personal unlinked todo shows with `provider:false`.

It fails today because `provider_view` returns `l.tasks` as read. Also:
- `token_state_shows_sentence_without_secrets` (AC6/AC8): the view's keys are exactly the listed set, `pendingIds` included;
- `refused_shown_until_good_sync`.
- [ ] Write the tests and see them FAIL. Implement. Regenerate the fixtures. Run `cargo test` from `src-tauri/` and `node --test ui/test` and expect PASS.

## Task 8: Window router, provider-task controls and Settings › Tasks
**Files:**
- Modify: `ui/workspace/tasks-model.js:24-31` (`tasksOf` stays a selector over `taskProvider.tasks` when in use; the review badge counts `provider:false` review items)
- Modify: `ui/workspace/tasks-controller.js`, `ui/workspace/app.js`, `ui/workspace/meetings-controller.js`, `ui/workspace/automations-controller.js` (each `mutate('task_save'|'task_delete')` site calls the router)
- Modify: `ui/workspace/view-tasks.js`
- Modify: `ui/workspace/view-settings-meetings.js:368-371`
- Test: `ui/test/workspace.test.mjs`, `ui/test/settings-meetings.test.mjs`

**Produces:** `export function saveTask(store, task, change)` in `tasks-controller.js`:
- `task.provider` set → `mutate('provider_task', {id, ...change})`, otherwise the existing native op;
- `remove` maps from delete.

Provider tasks:
- owner, notes, archive and order controls are hidden;
- Undo is offered only while the answer's `entryId` is in `taskProvider.pendingIds` and calls `withdraw`;
- opening a provider task opens its drawer.

Settings shows:
- the token sentence, escaped;
- "Offline", or "Slowed" with `retryAt`;
- "N changes waiting to be sent";
- "Todoist didn't accept a change to '<task>'" using `taskProvider.name`.

Test-first: yes — `saveTask routes provider tasks to provider_task` in `workspace.test.mjs`:
- a `{provider:true}` task's status change calls `mutate('provider_task', {id:'p1', status:'done'})`;
- a native task calls `mutate('task_save', …)`;
- Undo is offered while the answered `entryId` is in `taskProvider.pendingIds` and not once it leaves the list.

It fails today because `saveTask` does not exist. Also, in `settings-meetings.test.mjs`, `shows token sentence, pending count and refused change`: with `taskProvider {state:'token', syncMessage:'<b>x', pending:3, refused:{text:'Pay'}}` the HTML holds `&lt;b&gt;x`, "3 changes waiting to be sent" and "Todoist didn't accept a change to 'Pay'".
- [ ] Write the tests and see them FAIL. Implement. Run `node --test ui/test` and expect PASS.
