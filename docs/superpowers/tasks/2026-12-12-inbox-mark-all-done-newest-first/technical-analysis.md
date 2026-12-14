# Technical Research

**Task**: inbox triage mark-all-done ordering
**Generated**: 2026-12-12
**Research path**: filesystem

---

## 1. Original Context

"there is a need to add mark all as done in inbox, so that it's possible to mark all items as processed an start from scratch. also for inbox there is a need to reverse order of messages. so that once reply is needed it will be on top, similar to how outlook is done"

---

## 2. Codebase Findings

### Existing Implementations

**Purpose A: "Mark one item as processed/done"**
- Reader "Done"/"Restore" button: `ui/workspace/view-inbox.js:153`. It sends `data-action="message-archive"`, which has the title "Archive in Connect". It shows only in the reading pane for the selected message. The list rows have no Done control (`listRow`, `view-inbox.js:94-115`).
- Handler: `ui/workspace/app.js:2327-2332`. It calls `decideRow(id, {action:'archive'|'restore'})` and then shows the toast "Marked done.".
- `decideRow` / `rowMessages`: `app.js:2109-2126`. One row can stand for every listed message of a Teams chat in the same lane. The handler awaits one `store.mutate('inbox_decision', …)` per message, one after another, and renders once at the end.
- Native op `Core::inbox_decision`: `src-tauri/src/workspace/mod.rs:1748-1838`. It is dispatched at `mod.rs:1456` and declared as the `Operation::InboxDecision` variant at `models.rs:107`. On every call it reads `account_workspace_records` for the whole account and workspace, runs `inbox::project` over all of them, and then looks for the one id (`mod.rs:1752-1762`). It checks `source_permitted` and `record_selected`. It writes or updates one `decision` record, keyed by the message id: `"archive"` sets `lifecycle:"archived"` and `"restore"` sets `"open"` (`mod.rs:1797-1798`). It accepts one `id` only. No bulk form exists.
- Projection `project_in_memory`: `src-tauri/src/workspace/inbox.rs:87`. It copies `decision.lifecycle` onto `message.data.lifecycle` (`inbox.rs:~470`). A new message has no decision, so it lands as `open`.
- Consumers of `lifecycle == "archived"`:
  - `selectors.js:22` hides archived messages from every list.
  - `automations/context.rs:886,1389,1421` and `automations/engine.rs:502` exclude archived messages from automation context and triggers.
  - `analytics/app.rs:172` counts archived or acknowledged decisions as "inbox handled".
  - `repository.rs:1326` deletes cached message and event rows that have an archived or resolved decision once their source is deselected.
- Sibling bulk pattern: Tasks has "Archive all N" (`view-tasks.js:135`, `tasks-controller.js:182-192`). It runs `Promise.all` of per-item `task_save` mutations and shows an Undo toast that restores each item. No native bulk operation exists for it.

**Purpose B: "Newest / needs-reply message on top"**
- The list order is already newest first. `visibleMessages` sorts by `b.data.at - a.data.at` (`selectors.js:18-25`), and `filteredMessages` calls it, with the doc comment "newest first" (`view-inbox.js:23-29`). `collapseChats` (`selectors.js:35`) requires newest-first input and keeps the newest message of each chat as the row. Lanes are tabs, and "Needs reply" is the first tab and the default (`selectors.js:8`, `app.js:94 lane:'reply'`).
- The reading-pane thread order is oldest first. `conversation()` sorts ascending (`selectors.js:195-200`). `reader()` shows `fullThread.slice(-12)`, which is the newest 12 messages oldest→newest, with the reply form after them (`view-inbox.js:137-167`). The CSS is `.ws-thread{display:grid;gap:10px}` (`workspace.css:1060`).
- Native order: `automations/context.rs:890` sorts reply-lane messages newest first.

**Other touched code**
- `ensureSelection` (`app.js:647-654`) selects `items[0]` of the current lane once the selected item is gone.
- `state.inboxLimit` is 200 by default. The "Show more" button adds 200 (`app.js:94,2324`; `view-inbox.js:67`).
- Lane counts in `inboxSections` (`view-inbox.js:58`).

### Decisions Already in the Code
- "Done" means archive within Connect and nothing in Microsoft 365 changes (`view-inbox.js:1-2`: "nothing here changes the mailbox or chat"). The alternative would be mark-read or move in Outlook. No reason is recorded beyond that comment.
- Decisions are stored per message, keyed by the message id, and scoped by connection and workspace (`mod.rs:1824-1833`). There is no lane-level or time-based "archived before T" watermark. A new message in an archived conversation gets no decision and shows as `open`.
- The convention for per-row bulk actions is a client-side loop over single-item operations (`decideRow`, `archiveAll` in Tasks). `decideRow` runs sequentially. Tasks runs in parallel through the store queue, which still sends one operation at a time (architecture guide R1).
- `inbox_decision` is in `REBASE_SAFE` (`store.js:31`) and has no `OPTIMISTIC` preview (`app.js:79-87`). Every write therefore waits for native before the list changes.
- A critical-lane move requires `acknowledge` (`mod.rs:1779-1788`). Archive has no such guard.
- The list sort (newest first) and the thread sort (oldest first, chat-style) are separate functions and were chosen separately. No reason is recorded for the thread order.

### Task Statements Checked Against the Code
- "add mark all as done in inbox": holds. No mark-all control or bulk operation exists. Single-item Done exists (`view-inbox.js:153`, `mod.rs:1797`). It keeps the per-message `decision` record mechanism in place, along with its consumers (analytics `app.rs:172`, repository GC `repository.rs:1326`, automation filters).
- "mark all items as processed and start from scratch": the scope of "all" is unresolved in the code. The list is per lane (`view-inbox.js:59`), also filtered by channel and search (`view-inbox.js:27-28`) and capped by `inboxLimit`. The Decisions lane is not messages at all.
- "reverse order of messages … reply needed on top, similar to Outlook": contradicted for the message list. The list is already newest first (`selectors.js:24`), and a test asserts it: "attention lists critical first, then replies, newest first" (`ui/test/workspace.test.mjs:660`). The statement holds for the reading-pane thread, which is oldest first (`selectors.js:199`). The thread is the only inbox ordering that is "chronological". Whether Outlook's conversation reading pane shows newest on top cannot be checked in this repository.

### Consumers of Changed Contracts
- `conversation()` (`selectors.js:195`). Consumers:
  - `view-inbox.js:137` (the reader, and `summaryOffered(thread)` at `:187`)
  - `app.js:1276` (draft thread ids)
  - `status-smoke.js:136,256`
  - the test `workspace.test.mjs:666`
  - `summary-state.js` (`summaryOffered`), which receives the thread array
  Any of these may assume ascending order. Whether they do was not verified beyond `slice(-12)` in the reader.
- `visibleMessages` / `collapseChats`. Consumers: `view-inbox.js:25`, `app.js:649,2115`, `shell.js:120` (the nav badge through `attentionMessages`), `view-today.js:130`, `status-smoke.js:66-129`. `collapseChats` relies on newest-first input (`selectors.js:31`).
- `inbox_decision` request shape. Consumers: `app.js:2122` and the e2e mock `ui/test/browser/workspace-e2e.mjs:367-374` (which handles `archive`, `restore`, `lane`, `snooze` and `acknowledge` per id). No contract fixture covers it: there is no `inbox-*.json` in `ui/test/fixtures/contract/`.

### Architecture and Layers Affected
- UI view: `ui/workspace/view-inbox.js` (list header, reader).
- UI controller and selectors: `ui/workspace/app.js` (`handle`, `decideRow`), `ui/workspace/selectors.js`.
- Store: `ui/workspace/store.js` (`mutate` queue, `REBASE_SAFE`).
- Native workspace op: `src-tauri/src/workspace/mod.rs::inbox_decision`, `models.rs::Operation`.
- Projection: `src-tauri/src/workspace/inbox.rs`.

### Integration Points
- No Microsoft Graph call for Done. It is local SQLite only.
- Change log and deltas: a changed decision brings its whole conversation back, re-projected by `inbox::project_with`. A delta with more than 2000 records resets to a full snapshot (architecture guide R1b).

### Patterns and Conventions
- A new operation is a variant in `models::Operation` (snake_case), dispatched in `Core::request`, with a `REBASE_SAFE` decision in `store.js` (guide R2, `architecture.md:285`).
- A new control gets a `data-action` handled in `app.js::handle`. Inbox actions have no prefix-routed controller; they are inline cases (`app.js:2324-2360`).
- Undo toast pattern: `toast(msg, 'info', {label:'Undo', run})` (`tasks-controller.js:190`).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md`: store `mutate` (R1), optimistic previews (R1a), deltas (R1b), `REBASE_SAFE` (R2), and how to add an operation (`:285`, `:374`).
- `.ai-run/guides/testing/testing-patterns.md:200`: the browser e2e uses a mocked bridge.
- `prototypes/milestone-2/DESIGN.md`: Inbox drafting spec. It says nothing on list or thread order.

### Architectural Decisions
- `view-inbox.js:1-2`: lanes are Connect-only decisions and the mailbox or chat is unchanged. `inbox.rs:1`: human decisions are kept separate from provider revisions.

### Derived Conventions
- Bulk actions loop over single-item operations on the client, and Undo restores each item.

---

## 4. Testing Landscape

### Existing Coverage
- `ui/test/workspace.test.mjs`:
  - `:660`: newest-first attention order
  - `:669`: `collapseChats`
  - `:727`: filter by channel and search
  - `:976-1007`: reader and dock rendering
- `ui/test/browser/workspace-e2e.mjs:2393`: archive through the mock hides the row. `:1998`: chat count badge.
- `src-tauri/src/workspace/inbox.rs` tests: lane routing for channel messages only.
- `analytics/app_tests.rs:402,411,616`: archived decisions are counted.

### Testing Framework and Patterns
- JS: `node --test` `.mjs` files with `buildSnapshot(...)` fixtures. Browser: Playwright-core against a mocked native bridge.
- Rust: `#[test]` with `tempfile` plus `Repository::open`. The guide's reference is `tasks.rs::task_delete_returns_the_body_and_save_restores_it`.

### Coverage Gaps
- No Rust test for `Core::inbox_decision`; a search for `inbox_decision` in Rust tests returned nothing.
- No test asserts the reader's thread order or the `slice(-12)` window.
- No contract fixture for `inbox_decision`.

---

## 5. Configuration and Environment

### Environment Variables
None found for the inbox.

### Configuration Files
None found. Settings › Queues holds the rules (`rule` records with `lane:"critical"`).

### Feature Flags and Deployment Concerns
`WORKSPACES_HIDDEN = true` (`mod.rs:2300`): only `personal` is active. Nothing else found.

---

## 6. Risk Indicators

- What "order" means is ambiguous. The list is already newest first (`selectors.js:24`, test `workspace.test.mjs:660`), and only the reader thread is oldest first (`selectors.js:199`). See Task Statements.
- Bulk cost: each `inbox_decision` reloads and projects every account and workspace record (`mod.rs:1752-1756`). A client loop over N messages (`decideRow` style) therefore costs N full projections, sent one at a time through the store queue. Mark-all can cover hundreds of messages (`inboxLimit` 200 and up).
- The scope of "all" is undefined against the lane, channel, search, snoozed and `inboxLimit` filters, and the Critical lane has acknowledge semantics (`mod.rs:1779`). Archive skips that guard.
- Side effects through existing consumers: analytics "inbox handled" counts (`analytics/app.rs:172`) and repository GC of archived rows (`repository.rs:1326`). Archived items also drop out of automation and Twin context (`context.rs:886`).
- "Start from scratch" is not stored anywhere. Per-message decisions mean archiving all messages does not hide new messages in the same conversations (`inbox.rs` projection).
- Speculative: changing the `conversation()` order would reach its consumers (`app.js:1276`, `status-smoke.js`, `summaryOffered`) unless only the reader reverses its copy.
- `inbox_decision` has no `OPTIMISTIC` preview, so a large batch shows no change until native answers.

---

## 7. Summary for Complexity Assessment

The task touches the Inbox UI view (`ui/workspace/view-inbox.js`), the app controller and selectors (`app.js`, `selectors.js`), and possibly the native workspace operation layer (`src-tauri/src/workspace/mod.rs::inbox_decision`, `models.rs::Operation`, `store.js::REBASE_SAFE`). "Done" today is a per-message, local-only `decision` record with `lifecycle:"archived"`. It is reached only from the reader's Done button and is applied per message by `decideRow`. No bulk Inbox operation exists. The nearest sibling is Tasks' "Archive all", which loops over single-item mutations on the client and offers an Undo toast.

On ordering: the message list is already newest first and a unit test pins that order. The only oldest-first inbox ordering is the reading-pane thread (`conversation()`, ascending; the reader shows the last 12). The ordering request therefore contradicts the code for the list and matches it only for the thread, and the spec needs to settle which one is meant. `conversation()` has consumers beyond the reader.

Test coverage is uneven. The JS selector and view tests and the browser e2e mock cover archive and the list order. Nothing tests `Core::inbox_decision` natively, and no contract fixture exists for it. The main risks:
- each `inbox_decision` call projects the whole workspace, so a naive mark-all costs N full projections;
- "all" has no defined scope across lanes, filters and the Critical acknowledge rule;
- the existing consumers of archived decisions (analytics counts, repository GC, automation context) are affected.

---

## 8. External References

None named by the task.

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- `archiveAll()` — `ui/workspace/tasks-controller.js:181-191` (spec cites 182-192). Steps today:
- `shown(status)` — `tasks-controller.js:77-84`: filters `tasksOf(snap())` by the page's `ui().filters` (via `filterTasks`), by status, sorts with `sortTasks`; for `done` additionally keeps only `splitDone(...).shown` (items within `settings.meetings.doneDays ?? 14`). So "Archive all" covers what the column shows, filters included.
- `toast(message, tone='info', action=null)` — `ui/workspace/ui.js:109-138`. `action = { label, run }` adds one button; clicking removes the toast and runs `Promise.resolve().then(action.run)`, a rejection becomes an error toast. With an action the toast lives 10 s (else 6 s); at most 3 toasts are kept (oldest dropped). Injected into the Tasks controller by `app.js:1490-1496` (`createTasksController({ state, snap, mutate, render, openModal, confirmModal, toast, ... })`); also injected into meetings, meetings-settings, today, dock and terminal-dock controllers.
- Tasks bulk archive is a client loop of per-item `task_save` mutations, not a native bulk op — no reason recorded. `task_save` has an optimistic preview (`app.js:80`, `previewTaskSave`), so each item shows archived at once.
- `mutate` passed to the controller is `app.js:249-265`: wraps `store.mutate`, then `render()` in `finally` (when no modal open) plus a post-`store.idle()` render. So `Promise.all` of N calls triggers N renders.
- `store.mutate` (`ui/workspace/store.js:137-147`) queues each op; `drain()` (`:185+`) sends them serially, each with its own `operationId` and `expectedRevision`, rebasing on `stale_view` for ops in `REBASE_SAFE` (`:31`; includes both `task_save` and `inbox_decision`). For ops with a preview, the caller's promise resolves when native answers, before the follow-up read.
- Spec: "A toast reports how many messages were marked done and offers Undo. Undo restores exactly the messages that action archived. This is the pattern Tasks uses (`tasks-controller.js:182-192`)" — holds for the toast/Undo shape (count message, `{label:'Undo', run}`, Undo limited to captured items). Line range is off by one (actual 181-191).
- `createTasksController` — consumed only by `ui/workspace/app.js:37,1490`. `quoted` imported by `meetings-controller.js:12`, `meetings-settings-controller.js:13`.
- `task-archive-all` action — emitted by `ui/workspace/view-tasks.js:135` (button "Archive all N", shown when Done has items), routed via `app.js:2159` (`action.startsWith('task') → tasksUi.handle`) to `tasks-controller.js:339`.
- Nothing in the Inbox path consumes `tasks-controller.js` today; the Inbox Done path is `decideRow` at `app.js:2119-2127` (serial `store.mutate('inbox_decision')` loop, single render at end).
