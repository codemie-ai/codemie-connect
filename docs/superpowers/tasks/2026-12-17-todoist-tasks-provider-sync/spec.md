# Two-way task sync with the task provider — Spec

**Story**: `story.md` (this directory) · **Size**: L (21/36) · **Analysis**: `technical-analysis.md` · **Builds on**: `../2026-12-17-todoist-tasks-provider-read/spec.md`

## Intent

The read slice shows the active provider's open tasks read-only. It reads them with `list` every 60 ticks, and since 7dd17c1e it also accepts Todoist's `{tasks:[…]}` answer. It keeps the list in memory, refuses provider ids in every native task operation, and hides Connect-made tasks while a provider is in use. This slice lifts the read-only rule. Connect's edits, creates and dismissals reach the provider once, and the provider's changes keep arriving through the read. A token or connection problem is shown in Settings and loses no work. The op shapes are Todoist 1.1.0's `create`, `update`, `complete` and `remove`, with the error prefixes `needs_token:`, `offline:`, `rate_limited:<n>:`, `refused:` and `not_found:` (`codemie-connect-marketplace/plugins/todoist/main.js:172-205,404-482`, reference only).

## Behavior

1. **Bookkeeping.**
   - **Where it lives.** Sync bookkeeping is stored as rows in the repository database, outside the snapshot, with no revision bump (as `REMINDER_KIND`, `tasks.rs:63-64`). A row is written in the same transaction as the task change that causes it. It survives a restart.
   - **Rows.** Every row is stamped with the provider identity (the plugin id):
     - an **outbox entry** for a change to a provider task: `update` (text, due), `complete` (done and Dismiss) or `remove`;
     - a **link** from a local record to its provider id, with the values last sent and the create's `requestId`;
     - a **column row** for each provider task (B5);
     - the provider's **on-periods**: the start and end of each time it was registered with `taskList` = `provider`.
   - **Why not a job.** The outbox is not a job kind. Its entries need ordering and coalescing per task, an overlay on the shown list, and the same `requestId` on a resend after a crash, which jobs do not give.
2. **Sync round.** One sync round is the unit of work. `provider_round` starts it as one spawned task under the read loop's existing `seq`, `in_flight` and `not_before`.
   - **Order.** A round pushes up to 50 entries in order, then does one `list`.
   - **Failures.** A retryable failure ends the push (head of line). Only `refused:` and a provider-coded `not_found:` skip to the next entry.
   - **Backoff.** Every retryable failure sets `not_before` by one named backoff, doubling from 30 s to 10 min. A good round resets it. `rate_limited:<n>` waits `n`, capped at 1 h.
   - **Token problem.** `needs_token:` holds pushes until a good read or a settings change.
   - **In flight.** A push stays in flight until the ask resolves, not until the 10 s core deadline. While it does, no new round starts.
   - **Entries.** Each entry carries its id as `requestId`. An answered entry is deleted by its id and never by rewriting a copy taken before an await.
   - **Rounds.** A round runs when entries or derived changes are pending, or on the read slice's activation or 60-tick cadence.
3. **Pull.** Provider changes arrive through the round's `list`. A task missing from the answer was completed or deleted in the provider and leaves Connect.
4. **Merge.** While an entry is pending or sent, the shown provider task carries the entry's fields over the provider's values, field by field. The overlay stays until a read that started after the entry's answer is applied. A done, dismissed or removed task hides at once. When Connect and the provider changed the same field, Connect's value wins, because it is sent last. An entry is dropped only on a **provider-coded** `not_found` (a plugin error whose message starts with `not_found:`). A dropped `complete` or `remove` keeps its task hidden until the next good read.
5. **Columns.** Moving a provider task between To do, In progress and Waiting writes its column row. Each read applies the row, and the column is never sent. Rows for ids no longer in a good read are pruned. A provider task cannot be moved to To review.
6. **Creates.** Creates are derived at push time from the records, by one predicate. A record is sent when all of these hold:
   - its stored `workspace_id` is personal, decided from the stored record and never from the request;
   - it is a commitment in To do, In progress, Waiting or Done;
   - it has no link for this provider identity;
   - its `createdAt` falls in one of this identity's on-periods.

   This covers tasks added by hand, accepted from To review, or put in To do or later by a meeting's action items (`meetings/notes_job.rs:741`). No writer needs a hook (closes CR-010). The create carries the record's values at push time, and a Done record is created and then completed.

   Before the ask, a link row with a new `requestId` is stored as `sent`. A resend after a crash reuses that `requestId` and key. The answer's provider id, capped at 200 characters, completes the link. The link stays `sent`, and the record is never created again, until a read shows a task carrying its key (the read mapping keeps `key`). Suggestions in To review are never sent (story AC2, D9).
7. **Local copies.** The local record of a sent task stays in the workspace records as it is. It comes back when the provider is turned off. While the provider is on (B1), a linked record whose text, due or status differs from its link's last-sent values is sent as an `update` or `complete`. That is derived by the same push and covers edits made while Connect's list shows after a failed read. When the provider turns on, the last-sent values are reset to the record's current values, so edits made while it was off are not sent.
8. **Problems.** Provider codes are classified by one function that matches only at the start of the plugin's message. The read's `rate_limited` parse moves onto it.
   - **Retryable**, the entry is kept: `needs_token:`, `offline:`, `rate_limited:`, a timeout, an uncoded error, a host `not_found` (plugin stopped, reloading, op missing), `NotLoaded`, and a provider whose ops list lacks the op (held, shown as pending). In `ask_tasks` only, `ErrorCode::NotFound` maps to `AskError::NotLoaded`; other callers keep `ask_error` (`plugins/manager.rs:176-181`).
   - **Refused:** `refused:` drops that entry only, the task shows the provider's value, and a warning is recorded.
   - A failed read still shows Connect's list (read spec B3).
9. **Settings › Tasks.** The read slice's `state` gains the reasons `token`, `offline` and `slowed`, and `readAt` stays the last good sync time.
   - **Token problem:** the provider's own sentence after `needs_token:`, escaped and capped at 200 characters.
   - **Pending count:** "N changes waiting to be sent".
   - **Refused change:** "Todoist didn't accept a change to '<task>'", shown until the next successful sync. "Todoist" is the provider's name.

   Tokens never enter the snapshot, the delta or the webview.
10. **Addressing.** The window has one function that routes a task change by `task.provider` to the native operation or to the provider-task operation (via store `mutate`).
    - **Accepted fields.** The provider operation accepts column/status, text, due and remove.
    - **Id check.** It refuses an id unless `provider_owns(id)` holds when the change is queued, and it fails closed when the list is unreadable or not in use (`task_provider.rs:361-364`). Linked-copy edits (B7) are derived by the core, never sent through it.
    - **Hidden controls.** Owner, notes, archive and order controls are hidden on provider tasks.
    - **Undo.** Undo withdraws a still-pending entry and is offered only while the entry is pending.
    - **Native refusal.** Native operations keep refusing provider ids, now with a message that names the provider operation (closes CR-018).
    - **Stale list.** Switching `taskList` back to `provider` clears the old list until the activation read lands (closes CR-015).
    - **Drawer.** Opening a provider task opens its drawer (closes CR-019).
11. **Shown list.** Core composes the shown list in `provider_view`, and `tasksOf` stays a selector over `taskProvider.tasks`. The list holds:
    - provider tasks, with the overlay and columns;
    - the personal records that wait to be created;
    - To review suggestions.

    Linked local copies are left out, and each item carries `provider: true|false`. The review badge counts the suggestions again.
12. **Provider identity.** Entries, links and column rows are used only with the identity they carry. While another provider or none is registered, or `taskList` is `connect`, they are held, never sent and never discarded. Held entries are counted as pending in Settings. They are sent when the same identity is on again.

New shapes. The bookkeeping row layout is left to the plan; it adopts `feat/workspace-next`'s entry shape and state names where this spec does not contradict them, and records the mapping.

```
taskProvider.state = "pending" | "read" | "token" | "offline" | "slowed" | "unreadable"
taskProvider += { syncMessage?, retryAt?, pending: number, refused?: { text } }
taskProvider.tasks[i] += { provider: boolean }
```

The snapshot, delta, `task-provider.json`, `task-records.json` and `task-delete.json` contract fixtures are regenerated wherever their shapes change.

## Acceptance criteria

- AC1: Given a provider task is shown, when the user completes it, edits its title or due date, removes it, or dismisses it, then the next sync sends one `complete`, `update` (changed fields only), `remove` or `complete` respectively. A change the provider reports appears after the next sync (story AC1).
- AC2: Given a provider task is moved to In progress or Waiting, when later syncs run, including after a restart, then it stays in that column, and nothing about the column is sent (story AC1).
- AC3: Given a provider is in use, when the user adds a task, accepts one from To review, or a meeting's action items put a task in To do or later, then the next sync sends exactly one `create`. A further sync, a replay after a lost answer, or a restart sends no second create. A task still in To review, including a meeting action item left there, is never sent (story AC2).
- AC4: Given a pending edit to a field and a provider change to another field of the same task, when the read lands, then both show. When both changed the same field, Connect's value shows and is sent.
- AC5: Given a pending change to a task deleted in the provider, when the push gets a provider-coded `not_found`, then the change is dropped and the task leaves Connect. A host `not_found` (plugin stopped, reloading, op missing) or `NotLoaded` keeps the change queued.
- AC6: Given the provider answers `needs_token:` or `offline:`, or does not answer, when a sync runs, then:
  - Connect's own tasks show;
  - Settings shows the provider's sentence for a token problem, and that sentence differs for a missing and a rejected token, or Settings shows offline;
  - retries follow the backoff;
  - every change made meanwhile, including edits to local copies of sent tasks, is sent once the problem clears, exactly once (story AC3).
- AC7: Given the provider answers `refused:` for one change, then that change is dropped and the task shows the provider's value. Settings shows "Todoist didn't accept a change to '<task>'" until the next successful sync, and the other queued changes are sent.
- AC8: Given any state, then no token appears in the snapshot, the delta or the webview.
- AC9: Given no provider is in use, or the provider is turned off or switched to Connect's list, then tasks behave as on main. No record meets the create predicate, and held entries are not sent until the same provider is on again.
- AC10: Given a task is created while a non-personal workspace is active, then it is never sent to the provider.
- AC11: Given a create whose answer comes after the 10 s deadline, or a restart after a create was sent but before its answer was stored, then Connect sends no second create while the first may still run. A replay after the restart carries the same `requestId` and key. Proven with a Fake provider that answers late and with a restart replay.
- AC12: Given the window names a provider id that is not in the current list, or the list is unreadable or not in use, then the provider-task operation refuses it and nothing is queued.

## Non-goals

- Task providers other than Todoist; the capability is general, but no other provider ships (story NG1).
- Other features that exist only on `feat/workspace-next`; only the task-provider capability is brought to main (story NG2).
- The provider role and load check, and reading provider tasks into Today and Tasks (story NG3).
- The Todoist plugin itself and the marketplace migration (story NG4).
- Sending Connect tasks created outside the provider's on-periods.
- Sending columns, owners, notes edits or Todoist kind labels to the provider.
- Reopening a completed provider task from Connect.
- A `changedSince` cursor or a stored copy of the provider list.
- Showing the last good provider list during a failure.

## Decisions

- Older Connect tasks are hidden while a provider is in use, not sent: only tasks created or accepted while it is on go to the provider, over copying every open task once. Answers which local tasks are sent. Stand-in (product owner).
- A change to a linked local copy made while Connect's list shows during a failure is sent to its provider task, over keeping it local. Answers what happens to changes made during a failure. Stand-in (product owner).
- One token state that shows the provider's own sentence, over Connect matching the wording or a new `no_token:` code. Answers how missing and rejected tokens are told apart. Stand-in (product owner).
- A refused change reverts to the provider's value with a visible warning until the next successful sync, over retrying it forever or dropping it silently. Answers what the user sees for a permanent refusal. Stand-in (product owner).
- Pull stays the read slice's `list` read, over a `changedSince` cursor with a stored copy. Answers how provider changes arrive.
- Per-field merge by sending only the changed fields and showing them over the provider's values, over a three-way merge against a stored remote base. Answers how concurrent changes combine.
- Connect's pending value wins a same-field conflict, over the provider's value. Answers which edit wins.
- Only a provider-coded `not_found` drops an entry, and host `not_found` is retryable, over any `not_found` dropping it. Answers what "deleted in the provider wins" means. Gate stand-in, answers AR-2.
- Columns are Connect-only rows, over sending Todoist labels. Answers how columns are kept (D10).
- Dismiss sends `complete`, over `remove`. Answers what Dismiss does in the provider (D10).
- One sync round (push in order, then `list`) under the read loop's flags with one named backoff, over a separate push loop. Answers when and how changes are sent. Gate stand-in, answers AR-1.
- Bookkeeping as repository rows written in the task's transaction, over files under the data root. Answers where sync state lives. Gate stand-in, answers AR-6.
- Creates derived at push time by one predicate, over a hook at every writer. Answers how Connect-made tasks are found. Gate stand-in, answers AR-6.
- Only personal records are ever sent, over any workspace. Answers which workspace reaches the provider. Gate stand-in, answers AR-3.
- The provider-task operation checks `provider_owns` and fails closed, over trusting the window. Answers how a provider id is checked. Gate stand-in, answers AR-4.
- No live Todoist check: a persisted `requestId` with a create held in flight until it resolves, and confirmation by key on a read, over a test-account check before the plan. Answers how "exactly one create" is guarded. Gate stand-in, answers AR-5.
- Core composes the shown list, replacing the read slice's B10 badge rule and D12, over a union in each reader. Answers where the list is composed. Gate stand-in, answers AR-7.
- Rows stamped with the plugin id, and held, not sent or discarded, while that identity is not on, over unkeyed rows. Answers what happens to pending work when the provider changes or is turned off. Gate stand-in, answers AR-8.
- One provider state extended with reasons, over a second `sync` field. Answers how provider health is reported. Gate stand-in, answers AR-9.
- One window router by `task.provider`, with owner, notes, archive and order hidden and Undo withdrawing a pending entry, over a branch at each call site. Answers how provider edits leave the window. Gate stand-in, answers AR-10.
- To review suggestions show beside provider tasks while a provider is in use, over staying hidden. Answers how suggestions can be accepted (D9).
- Create key = local record id, with the link stored, over a new key. Answers how duplicate creates are prevented.

## Known gaps and risks

- Unverified: Todoist's `X-Request-Id` deduplication. Whether a repeated `POST /tasks` within a window is collapsed, and for how long, has not been checked.
- Unverified: `openByKey` lists only open tasks of the project (`main.js:331-345`). A replay after the task was closed or moved out of the project is not adopted and makes a second task. AC11 narrows the window but does not close it.
- Assumption: the marketplace-migration child keeps the plugin id `todoist`. If it changes, links and columns no longer match, and a re-key is needed.
- Unverified: whether `task_save` and a bookkeeping write can share one SQLite transaction today, because `task_save` takes `&mut Repository`.
- Unverified: Todoist's rate limit against one push plus one list per round. It decides the 50-entry cap. Also unmeasured: the snapshot cost of counting pending entries at about 1,000.

## Plan notes

- **Lock order.** `ProviderList` is taken last and never held while taking `meeting_lock` or `repo()`: copy the flags out and release it first.
- **Host `not_found` tests.** One test each for "has stopped", "nothing provides", "isn't on in Connect" and `NotLoaded`, each keeping the entry.
- **Create after an edit.** A test for an edit made between a record becoming eligible and its create being sent.
