# Ask parallel answers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let up to 3 Ask answers run at once, each in its own chat, so that leaving a chat or pressing ⌘. elsewhere never stops an answer.

**Architecture:**
- Native: `ask_submit`'s busy check becomes per thread plus a cap of 3, and the snapshot's `ask.running` becomes a list.
- Window: every reader of `running` asks for "the entry for this chat".
- The Chats pane and menu show spinners and unseen dots. Seen answers are kept in browser storage.

**Tech Stack:** Rust (Tauri v2) in `src-tauri/`, plain ES modules in `ui/`, node:test, Playwright browser sets.

**Spec:** `docs/superpowers/specs/2026-12-02-ask-parallel-answers-design.md`

## Global Constraints

- **Git:**
  - Local commits only on `feat/workspace-next`: no push, PR, branch or worktree.
  - No `git reset`, `stash`, `clean`, `checkout --`, `restore` or amend.
  - Stage files by name.
  - Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Name rule:** run the forbidden-name grep given in your dispatch before every commit. It must print nothing.
- **Copy (exact):**
  - Cap refusal: "Connect is answering 3 questions. Wait for one to finish." (code `busy_limit`).
  - Same-chat refusal: today's `BUSY` copy (code `busy`).
  - Accessible texts: "Answering" (spinner) and "New answer" (dot).
- **Snapshot shape:** `ask.running` is `[{threadId, turnId, jobId, startedAt}]`, newest first, `[]` when none. Regenerate the contract fixtures with the change and commit the JSON (see `.ai-run/guides/testing/testing-patterns.md`).
- **Claude runs** go through `ClaudeRunner`, and tests use `FakeRunner`. Workspace changes go through the store's `mutate`.
- **Test data:** use invented people.
- **Builds and tests:** raw cargo runs from `src-tauri/` (`~/.cargo/bin/cargo`). Browser sets: `PLAYWRIGHT_CORE=$(ls -d ~/.npm/_npx/*/node_modules/playwright-core | head -1) WORKSPACE_E2E_ONLY=<set> node ui/test/browser/workspace-e2e.mjs`.

## Review Focus

1. **Two answers that finish in the opposite order to how they started:** each chat shows its own answer, and neither chat's box stays disabled. Pinned in Task 1, Step 1 and Task 2, Step 1.
2. **⌘. on chat B while chat A answers:** A keeps running. Pinned in Task 2, Step 1.
3. **Deleting a chat whose answer runs while another chat answers:** only that chat's job is cancelled. Pinned in Task 1, Step 1.
4. **Browser storage throwing:** the Chats pane draws with no dots and no error. Pinned in Task 2, Step 1.
5. **A start-up with two turns left running:** both are settled. Pinned in Task 1, Step 1.

---

### Task 1: Native — a cap of 3, one per chat, and `running` as a list

**Files:**
- Modify: `src-tauri/src/workspace/ask/ops.rs` (`ask_submit`'s busy check, ~line 309; a new `BUSY_LIMIT` const beside `BUSY`), `src-tauri/src/workspace/ask/mod.rs` (`snapshot`, ~line 34)
- Test: the existing test modules in those files; the contract fixtures `ui/test/fixtures/contract/ask-states.json` and any other fixture that holds `ask.running`

**Interfaces:**
- Produces:
  - `ask.running: Vec<{threadId, turnId, jobId, startedAt}>`, newest first.
  - `ask_submit` refuses with code `busy` (this thread has a queued or running turn) or `busy_limit` (3 `ask` jobs queued or running), checking the same thread first.

- [ ] **Step 1: Write the failing tests**

In `ask/ops.rs` tests:
- `a_second_chat_can_ask_while_the_first_answers`: submit in thread A, then a new question with no thread. The second is accepted, and two `ask` jobs are queued.
- `a_follow_up_in_a_chat_that_is_answering_is_refused_busy`: code `busy`.
- `a_fourth_answer_is_refused_with_the_limit`: three accepted, the fourth refused with code `busy_limit` and the exact copy. No job or turn is written for it.
- `deleting_one_answering_chat_cancels_only_its_job`: two running. Delete A, so A's job is cancelled and B's is still queued or running.
- `start_up_settles_every_turn_left_running`: two turns left running with no live job. Both are settled, as one was before.

In `ask/mod.rs` tests: update `running_names_the_queued_or_running_turn` to `running_lists_every_queued_or_running_turn_newest_first`. Two running turns in two threads give a 2-entry array ordered by `startedAt` descending, and idle gives `[]`.

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && ~/.cargo/bin/cargo test --lib ask::`. Expected: the new tests FAIL.

- [ ] **Step 3: Implement**

- `ask_submit`: when `threadId` is given and that thread has a turn queued or running, return `busy`. Then, if 3 `ask` jobs are queued or running, return `busy_limit`.
- `snapshot`: collect every queued or running turn into the array instead of `max_by_key`.
- Update the existing tests that asserted the old app-wide refusal (e.g. around lines 1285 and 1296) to the new rule.

- [ ] **Step 4: Regenerate the fixtures and run the gates**

Run:
- `cd src-tauri && ~/.cargo/bin/cargo test --lib contract_fixture`: regenerate as the testing guide says, then re-run until none are stale.
- `cd src-tauri && ~/.cargo/bin/cargo test --lib ask::`: PASS.

The window still reads the old shape until Task 2, so `npm test` may fail on Ask readers. Note any such failures in the report for Task 2. Don't fix window code here.

- [ ] **Step 5: Commit**

`feat(ask): up to three answers at once, one per chat, and running as a list`. Stage the files and fixture JSON by name.

### Task 2: Window — read the list, per-chat Stop, spinners and dots

**Files:**
- Modify:
  - `ui/workspace/ask-model.js` (`fieldRunning`, line ~103; new helpers)
  - `ui/workspace/ask-controller.js` (line ~195 `run`, line ~260 `stop`, and the seen-answers storage)
  - `ui/workspace/app.js` (⌘. guard, line ~2414)
  - `ui/workspace/view-ask.js` (`runningBlock` line ~153, `box` line ~246, `askPage` line ~279, the chat rows in the history list)
  - `ui/workspace/workspace.css` (spinner and dot)
- Test: `ui/test/ask-model.test.mjs`, `ui/test/ask-controller.test.mjs`, `ui/test/view-ask.test.mjs`, `ui/test/browser/ask-checks.mjs`, and the browser mock that serves `ask.running` (update it to the array)

**Interfaces:**
- Consumes: Task 1's `ask.running` array and the `busy_limit` code.
- Produces, in `ask-model.js`:
  - `runningFor(snap, threadId) -> entry | null`
  - `anyRunning(snap) -> boolean`
  - `atLimit(snap) -> boolean` (true when `running.length >= 3`)
  - `unseen(snap, threadId, seen) -> boolean`, where `seen` is `{[threadId]: lastSeenTurnId}`

- [ ] **Step 1: Write the failing tests**

Unit tests:
- `runningFor` returns the chat's entry or `null`. `atLimit` is true at 3.
- **View:**
  - With chat A running and chat B open, B's box is enabled, has no Stop, and offers the send button.
  - A's row in the Chats pane has the spinner with the text "Answering".
  - With A open, A's box has Stop with A's `data-job`.
  - A chat whose last turn is done, and whose turn id isn't in `seen`, shows the dot "New answer". Opening it, by the controller marking it seen, removes the dot.
  - At the limit, submitting from the box or the menu field shows "Connect is answering 3 questions. Wait for one to finish."
- **Controller:**
  - `stop()` with no `jobId` stops the open chat's entry only, and does nothing when the open chat isn't running.
  - Seen answers: storage that throws on read and on write leaves `seen` as `{}`, with no exception.

Browser, both views:
- Start answers in two chats (mock). Each shows its own state, and the spinner is on both rows.
- ⌘. on chat B leaves A's job uncancelled (assert via `calls`).
- Finish A while B is open, and A's row shows the dot.

- [ ] **Step 2: Run them to see them fail**

Run: `node --test ui/test/ask-model.test.mjs ui/test/ask-controller.test.mjs ui/test/view-ask.test.mjs`. Expected: the new tests FAIL.

- [ ] **Step 3: Implement**

- Replace every `snap.ask.running` reader with the helpers.
- ⌘. on the Ask page stops `runningFor(snap, state.ask.threadId)`, and does nothing otherwise (including with the menu field focused).
- The menu field shows "Answering…" only while the chat it last opened is answering, and otherwise accepts a question unless `atLimit`.
- Mark the open chat's newest turn as seen whenever it is drawn done or failed.
- Store `seen` under a per-device key next to the existing view preference keys, wrapped in try/catch.

- [ ] **Step 4: Run the gates and the tour**

Run:
- `npm test`
- the browser sets `ask`, `layout`, `compact` and `parity`
- `make tour`

Expected: 0 failed. Update tour stops T73–T78 only where they assumed one app-wide answer.

- [ ] **Step 5: Commit**

`feat(ask): answers keep running in other chats, with a spinner and a dot`. Stage the files by name.
