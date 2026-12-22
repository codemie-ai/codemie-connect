# Technical Research

**Task**: inbox needs-you count menubar tray badge sidebar badge triage categories critical needs-reply fyi low-priority decisions mark-done dismiss
**Generated**: 2026-12-21
**Research path**: filesystem

---

## 1. Original Context

There is a discrepancy in the menu bar / sidebar indicator of items requiring attention. The number doesn't match what is in the Inbox. Sidebar shows Inbox 94, but the Inbox view tabs show Critical 93, Needs reply 1, FYI 19, Low priority 6, Decisions 18 (All tab, Outlook/Teams filters). As a user this is completely confusing. In addition, 'mark as done' is absent on inbox items.

---

## 2. Codebase Findings

### Existing Implementations

**Purpose A: "How many things need me?" (one number in the sidebar, menu bar and Today)**
- `attentionMessages(s)`, `ui/workspace/selectors.js:72`: unacknowledged `critical` rows plus `reply` rows, collapsed one per Teams chat (`collapseChats`, `:44`). A chat that has a critical message counts once. Input is `visibleMessages` (`:29`). That excludes deleted, `isMine`, `threadAnswered`, archived and currently snoozed messages, and the Waiting exemption is not passed. It ignores the Inbox channel and search filters. **FYI, Low, Waiting and Decisions are never counted.**
  - Consumers: sidebar badge `ui/workspace/shell.js:121` (`counted.inbox`, which has no `countTitle` entry at `:129`, so the badge has no tooltip saying what it counts). Today `ui/workspace/view-today.js:130`, shown as the "Needs your reply" card and `Inbox · N` (`:455-461`) and as the "Need reply" stat (`:360`), both routing to `data-lane="reply"`. Status smoke `ui/workspace/status-smoke.js:74-82` (splits it into `needsReply` / `critical`).
- `inbox::attention_count`, `src-tauri/src/workspace/inbox.rs:497`: a native port of the same rule, kept equal by `ui/test/fixtures/attention-parity.json` (`ui/test/attention-parity.test.mjs`, `inbox.rs:726`).
  - Consumer: `Core::recount_menu_bar`, `src-tauri/src/workspace/menu_bar.rs:144`. It reports the `INBOX` source, labelled "Inbox: needs you" (`:358`).
- Menu bar total: `Sources::total`, `menu_bar.rs:92`. It sums **every source that is on: `INBOX` plus `TASKS`** (`menu_bar_tasks_count`, `:210`: open tasks due today or overdue). Tooltip `"{total} need you"` (`display`, `:122`), "99+" above 99. So the tray number can exceed the sidebar Inbox number by the due-task count.

**Purpose B: "How many are in each category?" (tab badges)**
- `inboxSections`, `ui/workspace/view-inbox.js:139`:
  - `rows` (`:147`) is `collapseChats(inLane(filteredMessages, lane))` per lane, plus Decisions = `decisions(s).length + decisionCount(updates)`.
  - `counts` (`:150`) overrides Critical with unacknowledged only. The comment there says it is "the same rule as the Inbox badge and the menu bar".
  - The tab list draws `counts` (`:182`), while the bulk bar and empty-tab hiding use `rows`.
- `filteredMessages`, `view-inbox.js:27`, passes `waiting: true` and applies the channel (`All/Outlook/Teams`) and search filters, plus the Show archived and Include snoozed toggles. The sidebar applies none of these.
- Reporter's numbers: Critical 93 + Needs reply 1 = 94, which is exactly the sidebar value. Arithmetically the badge equals the sum of the Critical and Needs reply tabs, and no label says so.

**Purpose C: "Mark an item as done"**
- Reader `Done` / `Restore`, the primary button at `view-inbox.js:309` (`readerActions`, `:298`). Action `message-archive`, `ui/workspace/app.js:2560`, calls `inbox_decision {action:'archive'|'restore'}` and native archives the whole thread. The button only appears after a row is opened in the reader.
- List rows (`listRow`, `view-inbox.js:197`) are a single `select-message` button with **no inline Done/dismiss action**.
- `Mark all as done`, a bulk bar action: `MARK_ALL_LANES = ['reply','waiting','fyi','low']` (`view-inbox.js:87`), `BULK_ACTIONS` (`:92`), `markAllIds` (`:97`), handler `app.js:2572` (`inbox_bulk_decision`, with an Undo toast). **It is excluded on Critical by design** ("Critical needs a review"). Native also skips critical ids in bulk archive with `review_required` (`src-tauri/src/workspace/mod.rs:2343`, the critical check in the loop).
- Acknowledge: opening a Critical row by click or arrow key auto-acknowledges it (`selectMessage`, `app.js:2317-2325`). Moving it out of Critical also acknowledges it (`app.js:2596-2600`). `message-ack` (`app.js:2609`) has a handler, but no renderer emits `data-action="message-ack"` (grep across `ui/workspace/*.js`). Native `acknowledge` sets `acknowledgedAt` on the decision (`mod.rs:~2298`). `acknowledgedAt` on messages is projected from the stored **incident** (`inbox.rs:470`).
- Single `archive` in `inbox_decision` (`mod.rs:2271`) has no critical guard. Lane moves out of Critical require `acknowledge:true` (`mod.rs:2255-2263`).

### Decisions Already in the Code
- "Needs you" = critical-unacknowledged ∪ reply, one per chat. This was chosen in story `docs/stories/2026-12-13-menubar-pending-counter/story.md` (AC2: the menu bar equals the sidebar badge). The alternative, a total across all lanes, was not taken. No reason is recorded beyond "items that ask something of the user" (`selectors.js:68`).
- Critical tab badge = unacknowledged only, but the Critical list shows acknowledged rows too (`rows` vs `counts`, `view-inbox.js:147-150`). The badge and the row count can differ on Critical.
- The sidebar, menu bar and Today counts are unfiltered. The tab counts follow the window's channel and search filters.
- Bulk Done is excluded from Critical, in both the UI (`MARK_ALL_LANES`) and native (`review_required`). The reason recorded is that Critical "needs a review".
- JS/native parity convention: any change to the counting rule must change `attentionMessages` and `attention_count` together and update `attention-parity.json`.
- Snapshot/delta shape: `changes-since.json` is a contract fixture (AGENTS.md: regenerate when a response shape changes).

### Task Statements Checked Against the Code
- "Sidebar shows Inbox 94 … tabs show Critical 93, Needs reply 1, …": **holds**. 94 = 93 + 1 by `attentionMessages` (`selectors.js:72`). FYI, Low and Decisions are excluded by that rule.
- "The number doesn't match what is in the Inbox": **contradicted as arithmetic** (the badge matches Critical + Needs reply). It **holds as presentation**: no label or tooltip on the sidebar badge (`shell.js:129`) and Today's "Needs your reply" label (`view-today.js:455-461`) both present the critical+reply sum as replies.
- "menu bar … indicator": the menu bar total can differ from the sidebar because it adds `TASKS` (`menu_bar.rs:92,210`). Whether the user's menu bar showed 94 is **unverified**, and nothing in reach records it.
- "'mark as done' is absent on inbox items": **partly contradicted**. Done exists in the reader (`view-inbox.js:309`) and as bulk on Reply/Waiting/FYI/Low. It **holds** for list rows (no inline action) and for the Critical tab (no bulk Done, and native skips critical in bulk). The Critical tab holds 93 of the 94.

### Consumers of Changed Contracts
Anything that changes the counting rule reaches all of these:
- `attentionMessages`:
  - `shell.js:121`
  - `view-today.js:130,242,360,457-461`
  - `status-smoke.js:74-82,123`
  - `ui/test/attention-parity.test.mjs`
  - `ui/test/workspace.test.mjs:663-685`
- `attention_count`:
  - `menu_bar.rs:180`
  - `inbox.rs:726-891` tests
  - the shared fixture `ui/test/fixtures/attention-parity.json`
- `MARK_ALL_LANES` / `BULK_ACTIONS` / `markAllIds`:
  - `app.js:2572`
  - `ui/test/workspace.test.mjs:1163-1230`, including the test "Mark all as done is absent on Critical" at `:1217`
- Native `inbox_bulk_decision` critical skip: `mod.rs:2343+`.

### Architecture and Layers Affected
- UI renderers: `shell.js` (sidebar), `view-inbox.js` (tabs, rows, reader, bulk bar), `view-today.js`.
- UI selectors/controller: `selectors.js`, `app.js` action switch.
- Native: `workspace/inbox.rs` (projection, count), `workspace/menu_bar.rs` (tray sources), `workspace/mod.rs` (`inbox_decision`, `inbox_bulk_decision`).

### Integration Points
- Window → native through `store.mutate('inbox_decision' | 'inbox_bulk_decision')` (operation id + revision). The change log (`changes.rs`) triggers `recount_menu_bar`.
- The tray title and tooltip go through `render_menu_bar` (`menu_bar.rs`).

### Patterns and Conventions
- Pure HTML renderers return strings, and actions go through `data-action`.
- New bulk actions are one `BULK_ACTIONS` entry (`view-inbox.js:89-91` comment).
- Workspace writes go through `mutate`, not a direct invoke (AGENTS.md).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md`: module map and the delta/change-log rules (R1b). It says nothing specific about the needs-you rule.
- `.ai-run/guides/quality-gates.md`: `make fmt-check`, `make lint`, `make test`.
- `.ai-run/guides/testing/testing-patterns.md`: contract fixtures.
- Prior story: `docs/stories/2026-12-13-menubar-pending-counter/` (story.md, technical-analysis.md).

### Architectural Decisions
- The prior story's Context says the Inbox sidebar badge counts "reply-lane items plus unacknowledged critical items, with each chat counted once". The user story there is worded as "waiting for my reply", while the count includes critical.

### Derived Conventions
- Comments tie the badge rules together (`view-inbox.js:148-149`, `inbox.rs:492-496`).

---

## 4. Testing Landscape

### Existing Coverage
- `ui/test/attention-parity.test.mjs` + `inbox.rs:726`: JS/native parity on the shared fixture.
- `ui/test/workspace.test.mjs`:
  - attention ordering and chat collapse (`:663-685`)
  - Mark all as done lanes and absence on Critical (`:1186-1230`)
  - lane layout (`:1096`)
  - the reader on Critical (`:1058-1087`)
- `ui/test/shell-nav.test.mjs:104`: sidebar counts present.
- `menu_bar.rs` unit tests for sources, total, display and tooltip (`:356-460`).
- `ui/test/settings-menu.test.mjs`: menu bar settings.

### Testing Framework and Patterns
- `node:test` over pure renderers with snapshot fixtures. Rust `cargo test` with temp SQLite. Run with `make test`.

### Coverage Gaps
- No test asserts that the sidebar badge has a tooltip or title, or what its label says.
- No test covers the relation between the sidebar badge and the tab badges.
- No test covers Today's "Needs your reply" count containing critical rows.
- No test for an inline row-level Done (none exists).

---

## 5. Configuration and Environment

### Environment Variables
None found in this domain.

### Configuration Files
- `Settings.menuBar` (`show`, per-source off list), `menu_bar.rs:15-60`, edited in `ui/workspace/view-settings.js`.
- Lane layout (shown, order, hideEmpty) is a window preference: `laneLayout` (`view-inbox.js:44`).

### Feature Flags and Deployment Concerns
- None found. `WORKSPACES_HIDDEN` (`mod.rs`) limits Connect to the `personal` workspace.

---

## 6. Risk Indicators

- Changing the counting rule must keep `attentionMessages` (JS) and `attention_count` (Rust) in parity, and the fixture `attention-parity.json` must change with them.
- Five consumers use `attentionMessages` today (sidebar, menu bar, Today card, Today stat, status smoke). A change in one place without the others re-creates a mismatch (see Consumers).
- The Critical badge counts unacknowledged messages while the Critical list shows all of them (`view-inbox.js:147-150`). Opening a row acknowledges it silently, so counts move on click.
- The menu bar total also adds `TASKS` (`menu_bar.rs:210`), so "matching the sidebar" is not guaranteed even with the same Inbox rule.
- Tab counts follow the channel and search filters but the sidebar does not, so the Outlook or Teams filter alone produces a visible mismatch.
- Bulk Done on Critical is blocked in two places (UI `MARK_ALL_LANES`, native `review_required` in `inbox_bulk_decision`). A task statement asking for Done on Critical meets an existing decision with a test asserting it (`workspace.test.mjs:1217`). See Task Statements.
- Speculative: an inline row action would sit inside the row's `<button>` (`listRow`). Nested interactive elements are invalid HTML, so the row markup is a constraint.
- 93 unacknowledged critical items suggests that Critical classification (`inbox.rs:239,371,434`, Queue rules) is broad for this user. It was not investigated further.

---

## 7. Summary for Complexity Assessment

The sidebar "Inbox 94" is `attentionMessages`: unacknowledged Critical plus Needs reply, one per chat. It equals the reporter's Critical 93 + Needs reply 1 exactly. The confusion is that nothing labels this. The sidebar badge has no tooltip, Today calls the same sum "Needs your reply", and FYI, Low, Waiting and Decisions are silently excluded. Two more mismatches are possible:
- the menu bar total adds due tasks;
- tab badges follow the channel and search filters while the sidebar does not.

"Mark as done" exists in two forms: Done in the reader after a row is opened, and bulk "Mark all as done" on Reply, Waiting, FYI and Low. There is none on the list rows, and bulk Done on Critical is blocked by design in both the UI and native, with a test asserting it. 93 of the 94 items are Critical.

The change surface is mostly UI renderers: `shell.js`, `view-inbox.js`, `view-today.js`, `selectors.js` and the `app.js` actions. If the counting rule itself changes, native `inbox.rs` and `menu_bar.rs` change too, under a JS/Rust parity fixture. If Critical becomes bulk-archivable, `mod.rs` `inbox_bulk_decision` changes. Test coverage is good for the counting rule and bulk Done, and missing for labels and tooltips and for cross-surface consistency. Nothing here is technically novel. The risk is keeping five consumers and two languages consistent.

---

## 8. External References

None named by the task.
