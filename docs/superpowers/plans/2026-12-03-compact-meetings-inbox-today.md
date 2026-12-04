# Compact Meetings like Default, two-line Compact Inbox rows, Today in-place reply Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:**
- Compact's meeting page uses Default's structure with smaller text.
- Compact Inbox rows show the last message on a second line.
- Today's "Needs your reply" rows open in place in Default too.

**Architecture:**
- **Task 1:** `viewOf` no longer splits the meeting page. Compact renders Default's meeting view inside its dock, and `html[data-view="compact"]` tokens scale it. Compact-only meeting markup, state and checks are removed.
- **Task 2:** extends the Compact Inbox row.
- **Task 3:** lets Default's Today rows use the in-place path that Compact already has (`attention-open`, `openRow`), with Default's own reply form.

**Tech Stack:** plain ES modules in `ui/`, node:test, Playwright browser sets, `make tour`.

**Spec:** `docs/superpowers/specs/2026-12-03-compact-meetings-inbox-today-design.md`

## Global Constraints

- **Git:**
  - Local commits only: no push, PR, branch or worktree.
  - No `git reset`, `stash`, `clean`, `checkout --`, `restore`, rebase or amend.
  - Stage files by name.
  - Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Name rule:** run the forbidden-name grep given in your dispatch before every commit. It must print nothing.
- **Default stays the same,** except for item 3: Today's rows open in place in Default. Record that one Default difference in `ui/test/browser/parity-allowed.mjs` and in the parity design's § 9 list. Nothing else may add a Default difference.
- **Workspace changes** go through the store's `mutate`. Typed text survives redraws.
- **The UI font** stays `--font-ui`. Use the existing tokens and classes before new ones.
- **Test data:** use invented people.
- **Browser sets:** `PLAYWRIGHT_CORE=$(ls -d ~/.npm/_npx/*/node_modules/playwright-core | head -1) WORKSPACE_E2E_ONLY=<set> node ui/test/browser/workspace-e2e.mjs`.

## Review Focus

1. **Old Compact meeting links** (`#/meetings/<id>/tasks`, `/transcript`, `/notes`) open the matching Default tab in Compact, never a blank page. Pinned in Task 1.
2. **Text typed in a Compact meeting edit,** then a redraw or a view change, is kept. Pinned in Task 1.
3. **A long last message, emoji, or right-to-left text** in a Compact Inbox row stays on one line with an ellipsis, and the age and ⋯ stay visible. Pinned in Task 2.
4. **In Default Today:** typing a reply in place, then opening another row, keeps the first text, and only one row is open. Pinned in Task 3.
5. **Default Today's "Draft reply"** starts the draft in place, and never sends twice. Pinned in Task 3.

---

### Task 1: Compact meetings draw Default's meeting view, smaller

**Files:**
- Modify: `ui/workspace/view-meetings.js`, `ui/workspace/view-meeting-tabs.js`, `ui/workspace/view-meeting-sections.js`, `ui/workspace/meetings-controller.js`, `ui/workspace/meetings-model.js` (links), `ui/workspace/workspace.css` (Compact token overrides for the meeting page only), and the Compact-only settings rows in `ui/workspace/view-settings-meetings.js`
- Test:
  - unit tests: the meetings view and controller tests
  - browser checks: `ui/test/browser/meetings-checks.mjs` (its Compact block) and `meetings-view-checks.mjs`
  - tour: `ui/workspace/tour/script.js` stops T14–T18, T41–T49 and T92, where they assume Compact's strip or column; `tour/coverage.js`; `ui/test/tour.test.mjs`
  - guides: `.ai-run/guides/*` lines about Compact meetings

**Interfaces:**
- Produces: in Compact, the meeting section has the same DOM as Default's: the tabs Notes, Transcript, Tasks and Files.
  - The Compact strip and column classes (`.ws-mtg-strip`, the action-items column) are no longer drawn.
  - "Run with" stays in the Make notes form, since the form is shared.

- [ ] **Step 1: Write the failing tests**
  - In Compact at 1400, a ready meeting shows `[role=tab]` "Notes", "Transcript", "Tasks" and "Files", plus Default's document tools. There is no strip or action-items column.
  - The computed sizes are: title 20px, `.ws-md` 13px, and tab text at `--ws-fs-secondary`.
  - In Default, the meeting DOM and sizes are unchanged (parity).
  - The old links `#/meetings/<id>/tasks|transcript|notes` open the matching tab in Compact.
  - An edit's typed text survives a redraw and a Compact ⇄ Default switch.
- [ ] **Step 2: Run them to see them fail**
- [ ] **Step 3: Implement.**
  - Remove the Compact branch of the meeting page and render Default's view.
  - Add the Compact-only token overrides.
  - Hide the Compact-strip settings in Compact.
  - Delete the Compact-only meetings code and its tests that are now dead.
- [ ] **Step 4: Run the gates.**
  - `npm test`
  - the browser sets `meetings`, `meetings-view`, `meetings-settings`, `compact`, `parity` (no new allowed differences), `layout` and `plugins`
  - `make tour`

  Re-record `default-sizes.json` only if Compact-only screens change, as the testing guide says.
- [ ] **Step 5: Commit:** `feat(meetings): Compact draws Default's meeting screen with smaller text`

### Task 2: Compact Inbox rows on two lines

**Files:**
- Modify: the Compact Inbox row in `ui/workspace/view-inbox.js` (`.ws-inbox-row-compact`) and `ui/workspace/workspace.css`
- Test: the inbox unit tests, and `ui/test/browser/compact-checks.mjs` (or wherever the Compact Inbox rows are checked)

**Interfaces:**
- Produces: in Compact, each Inbox row has a header line and a `.ws-crow-last` line, "<Sender>: <text>".
  - The sender prefix is left out when it equals the header name.

- [ ] **Step 1: Write the failing tests**
  - **A group chat row:** line 1 has the chat name, "· Teams chat" and the critical chip, with the age and ⋯ on the right. Line 2 is "<Sender>: <last text>".
  - **A 1:1 chat or a mail:** line 2 has no prefix when the sender is the header name.
  - **A long line, emoji or RTL text** stays on one line with an ellipsis. The age and ⋯ stay visible at 1000 px.
  - **Text is escaped.**
  - **Default's Inbox rows** are unchanged.
- [ ] **Step 2: Run them to see them fail**
- [ ] **Step 3: Implement**
- [ ] **Step 4: Run the gates:** `npm test`, and the browser sets `compact`, `parity`, `reply` and `layout`
- [ ] **Step 5: Commit:** `feat(inbox): Compact rows show the last message on a second line`

### Task 3: Today rows: "Reply inline" in place, or "Reply", in both views

**Files:**
- Modify: `ui/workspace/view-today.js` (`messageRow`: two row actions beside "Draft reply"; the in-place block for Default), the Today handlers in `ui/workspace/app.js` (a new `today-reply-inline` action that reuses the `attention-open` path, and `open-message` for "Reply"), and the in-place row (`openRow`), so that Default renders Default's reply form
- Also: `ui/test/browser/parity-allowed.mjs` (one allowance for the row actions and the in-place row), `docs/superpowers/specs/2026-11-30-default-view-parity-design.md` (§ "Needs your reply" in Default, and the § 9 list), and tour stop T85 (its title and checks) plus one new stop showing "Reply inline" open in Default
- Test: the Today unit tests, and `ui/test/browser/reply-checks.mjs` and `layout-checks.mjs` (the Today blocks)

**Interfaces:**
- Consumes: the existing `attention-open`, `openRow(…, { today: true })`, and Default's reply form from `view-reply-default.js`.

- [ ] **Step 1: Write the failing tests.** In both views:
  - **A row click keeps the current flow:** Default goes to Inbox; Compact opens in place.
  - **The two actions:** each row has "Reply inline" and "Reply" as buttons with those accessible names, reachable by Tab.
  - **"Reply inline":**
    - It opens the row in place with no route change, showing the thread and the view's composer. Default's has Save draft and Review & send.
    - A second click closes it.
    - Opening another row closes the first and keeps its typed text.
    - Review & send sends once.
  - **"Reply"** goes to the message in Inbox.
  - **"Draft reply"** behaves as before.
- [ ] **Step 2: Run them to see them fail**
- [ ] **Step 3: Implement.** Add the one parity allowance, and update T85, the parity design text and the new tour stop.
- [ ] **Step 4: Run the gates and the tour:**
  - `npm test`
  - the browser sets `reply`, `layout`, `compact` and `parity`
  - `make tour`
- [ ] **Step 5: Commit:** `feat(today): Reply inline, or Reply in Inbox, on every row in both views`

### Task 4: A quieter "Run with" (the user's screenshot feedback)

**Files:**
- Modify: `ui/workspace/run-with.js` (the closed label and the status), the places that place it (`view-ask.js` box, `view-reply-parts.js` Draft options, `view-meeting-tabs.js` Make notes), and `ui/workspace/workspace.css`
- Test: `ui/test/run-with.test.mjs`, `view-ask.test.mjs`, and the ask, reply and meetings browser checks that read the label

- [ ] **Step 1: Write the failing tests.**
  - **Closed label:** a ghost chip in meta size. "Run with" is muted, and the choice is in normal weight (not bold), e.g. "CodeMie · cdme".
  - **No "Profile default":** the closed label never contains "Profile default". A picked model shows after the profile.
  - **Status:**
    - It is a dot with an accessible name and a title of "Working", "Using fallback" or "Not working". The visible pill appears only for "Not working" and "Choose a profile".
    - The dot's colour comes from the existing success, warning and error tokens.
  - **In Ask:** the chip is inside `form.ws-ask-page-box`, left of the send/Stop button. The busy reason and the privacy line below the box are centred.
  - **In Draft options and Make notes:** the chip is left-aligned with the form's labels.
- [ ] **Step 2: Run them to see them fail**
- [ ] **Step 3: Implement.** Keep the open control (Harness, Profile, Model, Use for) as it is.
- [ ] **Step 4: Run the gates:**
  - `npm test`
  - the browser sets `ask`, `reply`, `meetings` and `parity`
  - `make tour`. Stops T91–T93 are updated to the new label.
- [ ] **Step 5: Commit:** `style(ai): a quieter Run with chip, status as a dot, inside the Ask box`
