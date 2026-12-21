# Inbox attention count that explains itself, and Done on every item: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep the counting rule. Expose it as a split `{critical, reply, total}` on every surface: sidebar, tabs, Today, menu bar title, tooltip and menu. Add Done to every message row and to Critical's bulk bar, and have native acknowledge Critical incidents inside the archive write.

**Architecture:** One split function on each side: `attentionSplit` (JS) and `inbox::attention_count -> Attention` (Rust), pinned by the parity fixture. The menu bar keeps the split in `Sources`. The workspace builds the whole tray menu (count rows, then recorder rows, then Open/Quit), and one redraw writer handles it. Row, reader and bulk archive share one native step that writes decisions and acknowledges incidents in a single transaction.

**Tech Stack:** vanilla ES modules + `node:test` (ui/), Rust + Tauri 2 + SQLite (src-tauri/).

**Spec:** `docs/superpowers/tasks/2026-12-21-inbox-badge-count-mismatch/spec.md` (story AC1–AC19, D1–D10; review AR-1..AR-7 already folded into the spec).

Commit per task using the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`).

## Global Constraints

- Exact copy:
  - sidebar tooltip `"N critical + M needs reply"`
  - menu title `"<inbox> · <n> task"`, or `"tasks"` when n≠1
  - tooltip `"N in Inbox need you (C critical + R needs reply)"`, or `"Inbox: nothing needs you"`, then `"T tasks due today or overdue"`, joined with `" · "`
  - menu rows `"Inbox: needs you"`, `"Critical"`, `"Needs reply"`, `"Tasks due today or overdue"`
  - Today label `"Needs you"`, subtitle `"Critical and needs reply"`
  - Due option `"Due today or overdue"`
- Rule: `reply` counts only Needs reply conversations whose chat has no unacknowledged Critical message (D6). `total = critical + reply`.
- Sidebar, menu bar and Today are always unfiltered. Only the tabs follow the filters.
- Workspace writes go through `store.mutate`. A tray click is handled in `tray_menu_event` on the main thread, never through `tray_act`.
- The tray reads counts from the `menu_bar` mutex only, never while holding `repo()` or `menu_bar_shown`. Settings are read first and released.
- `notification_open_payload` (`mod.rs:3004-3009`) is unchanged. The tray builds its own payload. No contract fixture covers this payload (checked `ui/test/fixtures`), so none is regenerated.
- Undo toasts stack (`ui.js:109` appends). Each Undo restores only the ids its own Done changed.

## Review Focus

1. Two Done presses in a row, then Undo on the first toast, restores the first thread only (Task 8 test).
2. Bulk Done over a conversation holding Critical messages under two incidents acknowledges both (Task 7 test).
3. A header-row click while the Inbox count is Unknown opens the Inbox without a lane and does not fall back to Needs reply (Task 6 test).
4. With the Outlook filter on, Mark all as done on Critical leaves Teams Critical untouched (AC13, Task 8 test).
5. An unknown Tasks count shows its row without a number, never "0" (Task 5 test).

---

### Task 1: One split counting rule, JS and native in parity

**Files:**
- Modify: `ui/workspace/selectors.js:44-80`
- Modify: `src-tauri/src/workspace/inbox.rs:490-520`
- Modify: `src-tauri/src/workspace/menu_bar.rs:180`
- Modify: `ui/test/fixtures/attention-parity.json`
- Test: `ui/test/attention-parity.test.mjs`
- Test: `src-tauri/src/workspace/inbox.rs` (tests at `:726`)

**Interfaces:**
- Produces:
  - `attentionSplit(messages) -> {critical, reply, total}` (selectors.js). Input is the same as `attentionMessages`. `attentionMessages` keeps returning rows.
  - Rust `#[derive(Debug, Clone, Copy, PartialEq, Default)] pub struct Attention { pub critical: u32, pub reply: u32 }` with `fn total(&self) -> u32`.
  - `inbox::attention_count(messages, now) -> Attention`.

Test-first: yes — every parity case gains `"split": {"critical":…, "reply":…}`, and a new case has one chat with an unacknowledged Critical message and a reply message, expecting `{critical:1, reply:0}`. The JS and Rust parity tests fail until both return the split.

- [ ] Add the split expectations and the overlap case to the fixture. Assert `attentionSplit` and `attention_count` against it in both tests. Run `node --test ui/test/attention-parity.test.mjs` and `cargo test attention` from `src-tauri/`. Expect FAIL.
- [ ] Implement both. Collapse per chat first, then any chat with an unacknowledged Critical message counts under `critical`. `menu_bar.rs:180` uses `.total()` for now (Task 4 stores the split).
- [ ] Re-run both commands. Expect PASS, including the existing ordering tests at `workspace.test.mjs:663-685`.

### Task 2: Sidebar tooltip, Today "Needs you", status smoke

**Files:**
- Modify: `ui/workspace/shell.js:121-135`
- Modify: `ui/workspace/view-today.js:130,242,360,455-461`
- Modify: `ui/workspace/status-smoke.js:74-82,123`
- Test: `ui/test/shell-nav.test.mjs`
- Test: `ui/test/workspace.test.mjs`

**Interfaces:**
- Consumes: `attentionSplit` (Task 1), always over unfiltered `visibleMessages`.

Test-first: yes — shell-nav: 93 critical and 1 reply render badge `94` with `title="93 critical + 1 needs reply"`. workspace: Today's card and stat read "Needs you" and "Critical and needs reply" and show `total`. Their `data-lane` is `critical` when critical > 0 and `reply` otherwise. The widget picker and the Inbox pin use the same label.

- [ ] Write the tests and run `node --test ui/test/shell-nav.test.mjs ui/test/workspace.test.mjs`. Expect FAIL.
- [ ] Add a `countTitle.inbox` from the split. Replace Today's label, count and `data-lane`. Today keeps listing rows from `attentionMessages`. Status smoke reads `critical` and `needsReply` from the split.
- [ ] Re-run. Expect PASS.

### Task 3: Inbox tabs: counted marks, legend, "x of y"

**Files:**
- Modify: `ui/workspace/view-inbox.js:139-190`
- Test: `ui/test/workspace.test.mjs`

**Interfaces:**
- Consumes: `attentionSplit` over `filteredMessages` (x) and over the unfiltered visible messages (y).

Test-first: yes — with the All filter, the Critical tab shows `split.critical` and Needs reply shows `split.reply`. Both carry a counted mark (class `ws-tab-counted`). FYI, Low, Waiting and Decisions carry none. The legend line is present. With the Outlook filter, or with search, Show archived or Include snoozed, the counted tabs read "x of y". A Critical row that has been seen stays listed and is not counted.

- [ ] Write the tests and run `node --test ui/test/workspace.test.mjs`. Expect FAIL.
- [ ] Remove the hand-written Critical count (`:150`). Draw x and y for the counted tabs, writing "x of y" only when x ≠ y or a filter is active. Add the legend copy: counted tabs make up the Inbox badge and the menu bar, a conversation in both counts once under Critical, and seen Critical items stay listed but are not counted. Uncounted tabs keep their row counts.
- [ ] Re-run. Expect PASS.

### Task 4: Menu bar title and tooltip from the split

**Files:**
- Modify: `src-tauri/src/workspace/menu_bar.rs:62-245`
- Test: `src-tauri/src/workspace/menu_bar.rs` (tests `:356+`)

**Interfaces:**
- Consumes: `Attention` (Task 1).
- Produces:
  - `Sources::report_split(&mut self, a: Attention)`, which also reports `INBOX` as `Known(a.total())`
  - `Sources::split(&self) -> Option<Attention>`, which is `None` while INBOX is Unknown
  - `Sources::count(&self, id: &str) -> Count`
  - `display(sources: &Sources, s: &MenuBarSettings) -> Display`, replacing `display(total, s)`

Test-first: yes — title and tooltip for each case:
- both sources on (`"94 · 3 tasks"`)
- tasks off (`"94"`)
- Inbox 120 (`"99+ · 1 task"`, with the exact split in the tooltip)
- Inbox 0 with tasks due (title `"3 tasks"`, tooltip `"Inbox: nothing needs you · 3 tasks due today or overdue"`)
- Inbox source off (no "need you" in the tooltip)
- tasks Unknown (no tasks part)

- [ ] Write the tests and run `cargo test menu_bar` from `src-tauri/`. Expect FAIL.
- [ ] Implement it. `recount_menu_bar` calls `report_split`, and `menu_bar_display` passes `&Sources`. Leave out a part that is zero, off or Unknown. When nothing is left, there is no title.
- [ ] Re-run. Expect PASS.

### Task 5: The workspace composes the tray menu; one redraw writer

**Files:**
- Modify: `src-tauri/src/recording/tray.rs:41-134`
- Modify: `src-tauri/src/workspace/menu_bar.rs`
- Modify: `src-tauri/src/workspace/mod.rs:3344-3375,3492-3545`
- Test: `src-tauri/src/workspace/menu_bar.rs`
- Test: `src-tauri/src/recording/tray.rs` (existing tests)

**Interfaces:**
- Produces:
  - `recording::tray::recorder_rows(state: &TrayState) -> Vec<Item>`: today's `tray_menu` without the trailing separator, Open or Quit. It is empty when `!shown(state)`. `item` becomes `pub(crate)`.
  - `menu_bar::CountRows { settings: MenuBarSettings, split: Option<Attention>, tasks: Count }`, deriving `PartialEq`.
  - `menu_bar::tray_menu(rows: &CountRows, rec: &TrayState) -> Vec<Item>`, ordered as count rows, separator, recorder rows, separator, `show`, `quit`. The Quit label keeps "Quit (saves the recording)" while recording.
  - Click ids: `inbox:open`, `inbox:critical`, `inbox:reply`, `tasks:due`.

Test-first: yes — the menu rows for each Task 4 case:
- rows follow `show` and the per-source off list
- a known zero shows "0"
- an Unknown source shows its label with no number
- `CountRows` with only different counts compare unequal

The existing recorder menu tests are re-pointed to `recorder_rows`.

- [ ] Write the tests and run `cargo test tray` and `cargo test menu_bar`. Expect FAIL.
- [ ] Implement both functions. Number rows as `"Critical  12"`, and indent the Critical and Needs reply rows under the header.
- [ ] In `follow_recording_in_tray`, read settings with `repo()` and release it, then clone `split` and `tasks` from the `menu_bar` mutex alone. Rebuild with `set_menu` when `(TrayState, CountRows)` differs from the last shown pair. `setup_tray` builds its first menu through `menu_bar::tray_menu`.
- [ ] Re-run. Expect PASS.

### Task 6: Tray row clicks open the target tab; Tasks "Due today or overdue"

**Files:**
- Modify: `src-tauri/src/workspace/mod.rs:3401-3445`
- Modify: `src-tauri/src/workspace/menu_bar.rs:210-234`
- Modify: `ui/workspace/app.js:3316-3353`
- Modify: `ui/workspace/tasks-model.js:330`
- Modify: `ui/workspace/view-tasks.js:93`
- Create: `ui/test/fixtures/tasks-due-today.json`
- Test: `ui/test/tasks-model.test.mjs`
- Test: `ui/test/workspace.test.mjs`
- Test: `src-tauri/src/workspace/menu_bar.rs`

**Interfaces:**
- Consumes: `Sources::split` (Task 4) and the click ids (Task 5).
- Produces:
  - `menu_bar::tray_open_payload(id: &str, split: Option<Attention>) -> Option<Value>`:
    - `inbox:critical` gives `{"route":"inbox","lane":"critical"}`
    - `inbox:reply` gives lane `reply`
    - `inbox:open` gives `critical` if `critical > 0`, otherwise `reply`. When the split is `None` it gives `{"route":"inbox"}`
    - `tasks:due` gives `{"route":"tasks","due":"today"}`
    - any other id gives `None`
  - `menu_bar::due_today_or_overdue(tasks: &[Value], today: &str) -> u32`
  - JS `isDueTodayOrOverdue(task, today)` and Due value `'today'` (tasks-model.js)
  - Fixture: `{today, tasks:[…], expectedIds:[…]}`, covering due yesterday, due today, due tomorrow, no due date, and completed and due yesterday.

Test-first: yes — four tests:
- `tray_open_payload` for each id, including `inbox:open` with `None`
- `due_today_or_overdue` and the JS Due `'today'` filter both read `tasks-due-today.json` and match `expectedIds`, with the Rust side reading the file the way `inbox.rs:726` reads the parity fixture
- the Tasks Due select renders "Due today or overdue"
- `openNotification` with `{route:'inbox', lane:'reply'}` sets `state.lane = 'reply'`, and with `{route:'tasks', due:'today'}` sets the Tasks Due filter

- [ ] Write the tests and the fixture. Run `node --test ui/test/tasks-model.test.mjs ui/test/workspace.test.mjs` and `cargo test menu_bar`. Expect FAIL.
- [ ] In `tray_menu_event`, beside `show`, handle the `inbox:` and `tasks:` ids on the main thread: `show_main`, then `emit("workspace:notification-open", payload)`. `menu_bar_tasks_count` uses `due_today_or_overdue`. `openNotification` reads `lane` and `due`, applying `lane` only when it is `critical` or `reply`. If `openNotification` needs pure extraction to be testable, extract only the payload-to-state mapping (`applyOpenTarget(state, payload)`).
- [ ] Re-run. Expect PASS.

### Task 7: Native archive step acknowledges Critical in the same transaction

**Files:**
- Modify: `src-tauri/src/workspace/mod.rs:2271-2340,2343-2442,2863-2870,3584-3610`
- Modify: `src-tauri/src/workspace/repository.rs` (beside `commit_incident`, `:1676`)
- Test: `src-tauri/src/workspace/mod.rs` (tests near `:4608`, `:4666`)

**Interfaces:**
- Produces:
  - `Repository::put_records_acknowledging(&mut self, writes: &[Record], cid: &str, incidents: &[String], at: i64) -> Result<()>`. In one transaction it:
    - puts `writes`
    - sets `acknowledgedAt = at` and `acknowledgedBy = "done"` on each incident that exists, with a new revision
    - cancels the connection's queued jobs whose `payload.incidentId` is in `incidents`, with one UPDATE (`result = "Acknowledged"`)
  - `fn archive_incidents(items: &[Record], writes: &[Record]) -> Vec<String>`: the distinct `incidentId` of each written id whose message has projected lane `critical`, siblings included. It is empty for restore.

Test-first: yes — a new test, `bulk_archive_acknowledges_every_critical_incident`, plus three more:
- two Critical messages under different incidents, bulk archived: `changed` holds both, both incidents carry `acknowledgedAt`, and their queued jobs are `cancelled`
- Done on a Needs reply row whose thread holds an unacknowledged Critical message acknowledges that incident and cancels its jobs
- Done, then a Critical message at ack + 60 s: the attention count is 1 and a `critical:` job is queued
- Restore leaves `acknowledgedAt` set

`bulk_archive_skips_critical_with_review_required` (`:4666`) is inverted to `bulk_archive_includes_critical`. A further test: a done thread stays archived when another chat gets a message, and a new message in the same thread projects as open.

- [ ] Write the tests and run `cargo test inbox_` and `cargo test bulk_archive` from `src-tauri/`. Expect FAIL.
- [ ] Bulk: drop the `review_required` skip (`:2398-2401`) and pass `keep_critical = false`. Remove the parameter from `thread_lifecycle` if no caller is left. Single and bulk archive both end in `put_records_acknowledging(&writes, &c.id, &archive_incidents(&items, &writes), now())` under the repository guard already held. Single archive takes `self.repo()?` once for the write. The `acknowledge` and `acknowledge:true` paths keep `acknowledge_incident`.
- [ ] Episode guard (`:2863-2870`): when `previous.data["acknowledgedBy"] == "done"` the guard is `at > ack`. Otherwise it stays `at > ack + 900`. The `sourceAt` check is unchanged.
- [ ] Re-run, plus `cargo test` for `mod.rs`. Expect PASS.

### Task 8: Done on every row, Undo on reader Done, Mark all on Critical

**Files:**
- Create: `ui/workspace/inbox-done.js`
- Modify: `ui/workspace/view-inbox.js:87-100,197-230,298-312`
- Modify: `ui/workspace/app.js:2560-2577`
- Modify: `ui/workspace/workspace.css`
- Test: `ui/test/workspace.test.mjs` (`:1163-1230`)

**Interfaces:**
- Consumes: Task 7's native behaviour. The window sends no `acknowledge` flag.
- Produces: `markDone({ mutate, toast }, ids) -> Promise<void>`.
  - With one id it calls `inbox_decision {id, action:'archive'}`, and its Undo calls `inbox_decision {id, action:'restore'}`.
  - With more ids it calls `inbox_bulk_decision {ids, action:'archive'}`, and its Undo restores `r.changed`. When nothing changed it toasts "Nothing to mark done.".
  - Each call makes its own toast with label `Undo`.

Test-first: yes — six tests:
- every message row in Critical, Needs reply, Waiting, FYI and Low renders `<button data-action="message-done" data-id=…>` as a sibling of the `select-message` button, not inside it
- Decisions approval cards have no Done
- `MARK_ALL_LANES` includes `critical`, inverting the `:1217` test
- Mark all is hidden on an empty lane
- with the Outlook filter, `markAllIds` on Critical returns only Outlook ids
- `markDone` with a fake `mutate` and `toast`: two calls, then the first toast's `run()`, restores only the first id

- [ ] Write the tests and run `node --test ui/test/workspace.test.mjs`. Expect FAIL.
- [ ] Wrap the `listRow` select button and the new Done button in a container. Add a `message-done` case in app.js that calls `markDone` without `selectMessage`, so it does not select, open or acknowledge. Reader Done (archive) and `inbox-mark-all` call `markDone`. Reader Restore keeps its current toast. No confirmation on Critical.
- [ ] Re-run. Expect PASS.

---

## Negative-constraint pass

- No second native counter. Task 1 uses one `attention_count` that returns `Attention`, and the total is derived from it.
- No window-side acknowledge before archive. Task 8 sends no `acknowledge`, and Task 7 acknowledges natively in one transaction.
- No confirmation on bulk Critical Done (D3). Task 8 relies on Undo.
- Done does not open, select or acknowledge another row (AC10). In Task 8 `message-done` bypasses `selectMessage`.
- Sidebar and menu bar stay unfiltered. Tasks 2 and 4 use unfiltered inputs, and only Task 3 uses filtered x.
- Tasks are never worded "need you" (AC17). Task 4's tooltip tests check this.
- Tray counts are never read under `repo()` or `menu_bar_shown`. Task 5 reads them from the `menu_bar` mutex alone.
- Clicks never go through `tray_act`. Task 6 handles them in `tray_menu_event`.
- An Unknown count is never shown as 0. Task 5 shows no number and Task 4 leaves the part out.
- Restore does not un-acknowledge (AC12). Task 7 tests this.
- Non-goals hold:
  - no task changes Critical classification or which lanes are counted
  - no Done on Decisions approval cards (Task 8 test)
  - no segmented Due control, only a select option (Task 6)
  - no new keyboard shortcuts or swipe gestures
