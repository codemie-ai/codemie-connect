# Inbox: Mark all as done, and the newest message first in the reading pane

## Intent

Users want to clear an Inbox tab in one step and start over. When they open a conversation, they also want the latest message and the reply box at the top, the way Outlook's reading pane works. The message list already shows the newest message first (`ui/workspace/selectors.js:18-25`, pinned by `ui/test/workspace.test.mjs:660`), so the list order stays as it is. The only part shown oldest first today is the reading-pane thread (`selectors.js:195-200`, shown through `view-inbox.js:137-167`).

## Behavior

### Mark all as done

- Each message tab except Critical and Decisions has a "Mark all as done" control in the list header. It shows the tab's count, the same number the tab badge already shows: `inboxSections` computes it from the filtered list, one row per collapsed chat (`ui/workspace/view-inbox.js:58`).
- Pressing it archives every message behind the tab's rows that matches the active channel and search filters, including rows beyond the "Show more" limit (`state.inboxLimit`). A collapsed Teams chat row covers every listed message of that chat in the tab, the same set `decideRow` covers today (`ui/workspace/app.js:2109-2126`).
- Mark-all covers exactly the messages the tab shows. Snoozed messages are included only when "Include snoozed" is on, and are then archived like the rest. N stays equal to the badge count.
- Messages that are already archived are left alone, even when "show archived" is on.
- Archiving here means what the reader's Done button already does: a Connect-only `decision` with `lifecycle:"archived"` (`src-tauri/src/workspace/mod.rs:1797`). Nothing changes in Outlook or Teams.
- A toast reports how many messages were marked done and offers Undo. Undo restores exactly the messages that action archived. This is the pattern Tasks uses (`ui/workspace/tasks-controller.js:182-192`).
- After the action, the tab is empty or shows its empty state. Selection falls back as `ensureSelection` already does (`app.js:647-654`).
- A message that arrives later, including one in a conversation that was archived, shows up as open. Decisions are stored per message (`src-tauri/src/workspace/inbox.rs`, analysis §2).

### Native bulk operation

Bulk archive and its Undo go through one store `mutate` call each. They do not run one `inbox_decision` call per message, because every such call reloads and recomputes the whole inbox (`mod.rs:1752-1756`). The bulk operation:
- takes a list of message ids and the action (`archive` | `restore`);
- validates every id against one projection, applying the same permission and selection checks per id as `inbox_decision` (`mod.rs:1748-1838`);
- skips ids it rejects; ids whose decision already has the target lifecycle; and, for `archive`, any id whose projected lane is `critical`, reported with code `review_required`. The window's id list is captured when the button is pressed and resent unchanged on rebase (`store.js:157-166`), and native `archive` has no lane guard (`mod.rs:1797`), so this native check is what enforces "mark-all skips Critical";
- writes the same `decision` records for the remaining ids in one transaction with one revision bump, so either all of them are committed or none are;
- returns `{changed:[ids], skipped:[{id, code}]}`. The toast count and the Undo id list come from `changed`.

It is registered the way any operation is: an `Operation` variant (`models.rs`), a dispatch in `Core::request`, and a `REBASE_SAFE` entry in `store.js:31` matching `inbox_decision`. Because this is a new native reply shape, it gets a contract fixture in `ui/test/fixtures/contract/`. The e2e mock (`ui/test/browser/workspace-e2e.mjs:367`) learns the new operation and returns the same reply shape.

### Reading-pane order

- The reader shows the newest message at the top and older ones below it, with the reply box above the thread.
- The window stays the newest 12 messages. Only the reader's own copy is reversed.
- `conversation()` keeps its ascending order, because `app.js:1276`, `status-smoke.js` and `summaryOffered` also use it.

## Acceptance criteria

1. On the Reply-needed, Waiting, FYI and Low tabs, a "Mark all as done (N)" control appears, where N equals the tab's badge count. The control is hidden when N is 0.
2. The Critical and Decisions tabs show no such control.
3. Pressing it archives every not-yet-archived message in the current tab that matches the channel and search filters, including messages beyond the Show-more limit and every message behind a collapsed chat row. Snoozed messages are included only when "Include snoozed" is on.
4. Messages in other tabs, and messages excluded by the channel or search filter, are unchanged.
5. The work goes to native as one bulk mutation, not one per message. Its Undo is also one mutation. The writes are committed in one transaction: all or none.
6. The toast's Undo restores exactly the ids native reported as `changed` for that action, and nothing else.
7. Nothing is sent to Microsoft 365.
8. A message received after mark-all appears as open in its tab.
9. The reading pane lists the newest message first and shows the reply box above the thread, still limited to the newest 12 messages.
10. `conversation()` still returns ascending order, and its other consumers behave as before.
11. The message list order is unchanged (newest first, per `workspace.test.mjs:660`).
12. Tests cover:
    - the bulk operation in Rust: archive, restore, rejected ids skipped, a Critical id skipped with `review_required`, an already-archived id skipped, and atomic writes;
    - a contract fixture for the `{changed, skipped}` reply;
    - the control's visibility and count in the view tests;
    - the reader's order;
    - a browser e2e mark-all with Undo.

## Non-goals

- Changing the message list order or the order of the tabs.
- Archiving Critical items in bulk, or skipping their acknowledge step.
- Marking messages read, moving them, or any other change in Outlook or Teams.
- A "start from scratch" marker that hides future messages in archived conversations.
- Mark-all across every tab at once.
- Changing `conversation()` or its non-reader consumers.
- A confirmation dialog.
- An optimistic preview for the bulk operation.

## Decisions

- Reverse only the reader's copy of the thread (newest first, reply box on top), over reversing `conversation()` or the list. Question: which order does "reverse the order" mean? — user
- Scope is the current tab with the active channel and search filters, ignoring the Show-more limit, over only the loaded rows or every tab. Question: what does "all" cover? — user
- "Start from scratch" means the current tab, not every tab. Question: how far does clearing reach? — user
- Mark-all skips Critical, and the Critical tab gets no button, over archiving Critical without acknowledge. Question: are Critical items included? — user
- The button count is the tab badge count (collapsed rows), over a raw message count. Question: what number does the button show? — user
- Done stays a Connect-only archive, over marking read or moving the message in Microsoft 365. Question: what does "processed" do to the mailbox?
- New messages after mark-all arrive as open, through the existing per-message decisions, over a stored time watermark. Question: what happens to later messages in a cleared conversation?
- An Undo toast, over a confirm dialog. Question: how is an accidental clear recovered?
- One native bulk operation, over a client loop of `inbox_decision` calls. Question: how is a large batch kept from recomputing the inbox N times?
- Already-archived messages are skipped by mark-all and left out of its Undo, over re-archiving them. Question: what happens to archived items shown with "show archived"?
- The Decisions tab gets no button, over treating pending decisions as messages. Question: does mark-all apply to Decisions?
- Native skips Critical ids on bulk archive, over trusting the window's id list. Question: where is "mark-all skips Critical" enforced?
- Native reports `{changed, skipped}` and Undo uses `changed`, over a client-side "not yet archived" filter. Question: how does Undo stay exact when the snapshot is stale?
- Snoozed messages are archived when "Include snoozed" is on, over always leaving them snoozed. Question: are shown snoozed messages part of "all"? — user
- Restore one message at a time after the Undo toast closes, over a bulk restore kept for the last mark-all. Question: how is a late-noticed mark-all recovered? — user, answers AR-3

## Assumptions and risks

- The analytics "inbox handled" count (`analytics/app.rs:172`) rises by the number archived.
- Archived messages leave automation context (`automations/context.rs:886`).
- Their cached rows become eligible for cleanup once their source is deselected (`repository.rs:1326`).
- A large bulk change can exceed the 2000-record delta limit and fall back to a full snapshot (architecture guide R1b). This is acceptable.
- After the 10-second Undo toast has closed or been pushed out (`ui.js:109-138`), recovery from an unwanted mark-all is Restore on each message, one at a time. The user accepted this, and no bulk restore is added.
