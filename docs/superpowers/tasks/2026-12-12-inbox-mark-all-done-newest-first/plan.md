# Inbox Mark-all-done and Newest-first Reader Implementation Plan

> **For agentic workers:** Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** A "Mark all as done (N)" control per Inbox tab, backed by one atomic native bulk operation with an exact Undo, and a reading pane that shows the newest message first.

**Architecture:** New workspace operation `inbox_bulk_decision` (Rust, one projection, one transaction, `{changed, skipped}` reply). The UI computes the tab's id set from one shared selector, sends one `mutate`, and builds the toast and Undo from `changed`. The reader reverses only its own copy of the thread.

**Tech Stack:** Rust (Tauri, rusqlite), vanilla JS ES modules, `node:test`, Playwright-core e2e.

**Spec:** `docs/superpowers/tasks/2026-12-12-inbox-mark-all-done-newest-first/spec.md`

Commit per task using the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`).

## Global Constraints

- Nothing goes to Microsoft 365. Done stays a Connect-only `decision` record with `lifecycle:"archived"`.
- `conversation()` (`ui/workspace/selectors.js:195-200`) and the list order (`selectors.js:18-25`) do not change.
- No confirmation dialog and no optimistic preview for the bulk operation.
- Critical and Decisions tabs get no control. Native skips Critical ids on `archive` with code `review_required`.

## Review Focus

- Empty `ids` → `{changed:[], skipped:[]}`, no revision bump (Task 1 test).
- Duplicate ids in one request → reported once in `changed` (Task 1 test).
- "Show archived" on → N counts archived rows (badge parity), but mark-all sends only non-archived ids (Task 2 test).
- A chat row collapsed over 3 messages → all 3 ids sent (Task 2 test).
- `skipped` non-empty and `changed` empty → toast says nothing was marked done and offers no Undo (Task 3).

---

### Task 1: Native `inbox_bulk_decision` operation

**Files:**
- Modify: `src-tauri/src/workspace/models.rs:107` (add `InboxBulkDecision` after `InboxDecision`)
- Modify: `src-tauri/src/workspace/mod.rs:1456` (dispatch), `mod.rs:1748-1768` (extract shared check), new method after `inbox_decision`
- Modify: `src-tauri/src/workspace/repository.rs:793-799` (add `put_records` beside `put_record`)
- Create: `ui/test/fixtures/contract/inbox-bulk-decision.json` (generated)
- Test: `#[cfg(test)]` module in `mod.rs`, using `test_core`

**Interfaces:**
- Produces: operation `inbox_bulk_decision`, request data `{ids: string[], action: "archive"|"restore"}`, reply `{changed: string[], skipped: [{id, code}]}`. Skip codes: `not_found`, `permission_required`, `review_required` (archive of a projected `critical` lane), `unchanged` (decision already has the target lifecycle).
- Produces: `Repository::put_records(&mut self, records: &[Record]) -> Result<()>` — one transaction, one `bump`, using module-level `put_record(tx, r)` (`repository.rs:1933`).
- Produces: `fn inbox_source_check(source: &Record, c: &Connection, w: &Workspace) -> Result<()>` (the `source_permitted`/`record_selected` check now at `mod.rs:1763-1768`), called by both `inbox_decision` and the bulk op. Adjust the parameter types to what `active_workspace` returns.

Test-first: yes — `inbox_bulk_decision` tests fail because the operation does not exist.

- [ ] **Step 1: Write the failing tests** in `mod.rs` tests: `bulk_archive_writes_decisions_and_reports_changed`, `bulk_restore_reopens_changed_ids`, `bulk_skips_unknown_and_unselected_ids` (codes `not_found`, `permission_required`), `bulk_archive_skips_critical_with_review_required`, `bulk_skips_already_archived_as_unchanged`, `bulk_empty_ids_changes_nothing` (snapshot revision unchanged), `bulk_dedupes_ids`, `bulk_writes_are_atomic` (assert one revision bump for N ids via the repository revision before/after), `bulk_rejects_unknown_action` (`validation`). Add `contract_fixtures_match_the_real_inbox_bulk_decision` writing the reply of one archive call with one changed and one `review_required` skip to `inbox-bulk-decision.json`.
- [ ] **Step 2:** `cd src-tauri && cargo test bulk_` → FAIL (unknown operation).
- [ ] **Step 3: Implement.** `fn inbox_bulk_decision(&self, req: &Request) -> Result<Value>`: `needs_login` as in `inbox_decision`; read `action` (only `archive`/`restore`, else `validation`); project once (`mod.rs:1752-1756`); for each distinct id, find the message, run `inbox_source_check`, apply the Critical and `unchanged` skips, build the decision record exactly as `mod.rs:1770-1774,1833-1842` (existing data or the default open data, `lifecycle` set). Write all via `put_records` only when non-empty. Replace `mod.rs:1763-1768` with a call to `inbox_source_check`. Do not route `lane`/`snooze`/`acknowledge` through the bulk op.
- [ ] **Step 4:** `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures_match_the_real_inbox_bulk_decision`, then `cargo test bulk_ inbox` → PASS. Commit the JSON with the change.

### Task 2: Shared tab selector and the Mark-all control

**Files:**
- Modify: `ui/workspace/view-inbox.js:23-29` (new exports), `:58-59` (use them), list header in `inboxSections`
- Test: `ui/test/workspace.test.mjs`

**Interfaces:**
- Produces: `laneMessages(s, state, lane) -> Message[]` = `filteredMessages(s, state)` filtered by `m.data.lane === lane` (uncollapsed). Used for the count at `:58`, the rows at `:59`.
- Produces: `markAllIds(s, state) -> string[]` = `laneMessages(s, state, state.lane)` minus `lifecycle === 'archived'`, ids only; `[]` for `critical` and `decisions`.
- Produces: control `button(\`Mark all as done (${N})\`, { action: 'inbox-mark-all' })` where N = `counts[state.lane]`; rendered only when lane is `reply|waiting|fyi|low` and N > 0.

Test-first: yes — view tests fail because `markAllIds` and the control do not exist.

- [ ] **Step 1: Write failing tests** with `buildSnapshot`: control text `Mark all as done (N)` equals the tab badge on `reply`, `waiting`, `fyi`, `low`; absent on `critical`, `decisions`, and when N is 0; `markAllIds` honours channel and search filters, ignores `inboxLimit` (fixture with more rows than the limit), includes every message behind a collapsed chat row, includes snoozed only when `showSnoozed`, excludes archived when `showArchived` is on.
- [ ] **Step 2:** `node --test ui/test/workspace.test.mjs` → FAIL.
- [ ] **Step 3: Implement** the two selectors and the control; switch `:58-59` to `laneMessages`. Existing test `workspace.test.mjs:660` must keep passing.
- [ ] **Step 4:** `node --test ui/test/workspace.test.mjs` → PASS.

### Task 3: Mark-all controller, Undo, store and e2e mock

**Files:**
- Modify: `ui/workspace/store.js:31` (add `'inbox_bulk_decision'` to `REBASE_SAFE`)
- Modify: `ui/workspace/app.js:2324-2360` (new `inbox-mark-all` case beside `message-archive`)
- Modify: `ui/test/browser/workspace-e2e.mjs:367-374` (mock handles `inbox_bulk_decision`, returning `{changed, skipped}` with the same skip rules for archived and critical) plus one new check near `:2393`

**Interfaces:**
- Consumes: `markAllIds` (Task 2); operation and reply (Task 1).

Test-first: yes — the new e2e check (press "Mark all as done", rows gone, toast "Marked N done." with Undo, Undo brings exactly those rows back, a pre-archived row stays archived) fails before the handler exists.

- [ ] **Step 1:** Write the e2e check and the mock branch; run `WORKSPACE_E2E_ONLY=inbox PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs` (use the set name the file defines for inbox checks) → FAIL.
- [ ] **Step 2: Implement** the case: `const r = await store.mutate('inbox_bulk_decision', { ids: markAllIds(snap(), state), action: 'archive' })`, render, then if `r.changed.length` toast `Marked ${n} done.` with `{ label: 'Undo', run: () => store.mutate('inbox_bulk_decision', { ids: r.changed, action: 'restore' }) }` (pattern `tasks-controller.js:181-191`), else toast `Nothing to mark done.`. Selection falls back through `ensureSelection`. Use the same mutate/render wrapper the other inbox cases use. Leave `decideRow` and `message-archive` unchanged.
- [ ] **Step 3:** Re-run the e2e set and `node --test ui/test/` → PASS.

### Task 4: Reader shows newest first, reply box on top

**Files:**
- Modify: `ui/workspace/view-inbox.js:137-167` (`reader()`)
- Test: `ui/test/workspace.test.mjs` (near the reader tests at `:976-1007`)

Test-first: yes — a reader test with a 14-message thread asserts the first rendered message is the newest, the 12th is the 3rd oldest, the oldest two are absent, and the reply form precedes the first message in the HTML.

- [ ] **Step 1:** Write the test; `node --test ui/test/workspace.test.mjs` → FAIL.
- [ ] **Step 2:** In `reader()`, render `fullThread.slice(-12).reverse()` and move the reply form above the thread. Pass the unreversed `fullThread` to `summaryOffered` and anything else as today. Do not touch `conversation()`.
- [ ] **Step 3:** Re-run → PASS, including the existing `conversation()` test at `:666`.
