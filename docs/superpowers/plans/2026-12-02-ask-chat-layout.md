# Ask as a chat page Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Redraw the Ask page as two panes (Chats and Ask), with chat-style turns and the box pinned to the bottom. Behaviour doesn't change.

**Architecture:**
- Only the markup in `ui/workspace/view-ask.js` changes, plus its CSS in `ui/workspace/workspace.css`.
- In `app.js`, only `askWide` changes, because the Chats pane now shows in both views.
- `ask-controller.js`, `ask-model.js`, native code, routes and actions stay as they are. Every `data-action` name, input id and accessible name that works today stays.

**Tech Stack:** plain ES modules, node:test, Playwright browser sets.

**Spec:** `docs/superpowers/specs/2026-12-02-ask-chat-layout-design.md`

## Global Constraints

- **Git:**
  - Local commits only on `feat/workspace-next`: no push, PR, branch or worktree.
  - No `git reset`, `stash`, `clean`, `checkout --`, `restore` or amend.
  - Stage files by name.
  - Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Name rule:** run the forbidden-name grep given in your dispatch before every commit. It must print nothing.
- **Look only.** No streaming, model picker, tools, attachments, or changes to the limits (30 days, 50 chats, 20 turns), the controller, native code or routes. Ask doesn't become a dock page.
- **Keep every existing behaviour and name:**
  - The actions `ask-stop`, `ask-retry`, `ask-again`, `ask-settings`, `ask-cite`, `ask-new`, `ask-back` and `ask-follow-up`, plus the Add as task / Open / Draft a reply actions.
  - The input `#ask-follow-up`, Stop's name "Stop" with `aria-keyshortcuts="Meta+Period"`, and `role="status"` on the answering line.
  - Each turn stays an `article` labelled by its question, and the page region stays labelled "Ask".
- **Copy:**
  - Unchanged: "Answering with <profile> · N s", "Stopped.", "Ask again", "Couldn’t answer: …", "Try again", "Check Settings › AI", "Ask a follow-up…" and the privacy line text.
  - The history groups stay Today, Yesterday, This week and Earlier, as today. (Ruling: the mockup's "Older" was illustrative; look-only keeps today's copy.)
  - New copy, limited to this list:
    - the pane titles "Chats" and "Ask"
    - "Chats" as the folded menu's name (replacing "History ▾")
    - the aria-label "New chat" on the "+" button, which keeps `data-action="ask-new"`
- **Fonts and tokens:** the UI font stays `--font-ui` (mono). Use the CodeMie and workspace tokens and the existing pane, chip and button classes before adding new ones.
- **Test data:** use invented people in tests.
- **Browser sets:** `PLAYWRIGHT_CORE=$(ls -d ~/.npm/_npx/*/node_modules/playwright-core | head -1) WORKSPACE_E2E_ONLY=ask node ui/test/browser/workspace-e2e.mjs`.

## Review Focus

1. **Text typed in the box, then the answer arrives** (a redraw from running to done): the text and focus stay. Pinned in Task 2, Step 1.
2. **A long chat, 20 turns:** the box stays pinned and visible, and only the conversation scrolls. Pinned in Task 2, Step 1.
3. **Stop by keyboard while answering:** ⌘. still stops, and the Stop button in the box is reachable by Tab. Pinned in Task 2, Step 1.
4. **Deleting the open chat from the Chats pane's ⋯:** the page behaves as today. The pane only re-skins the existing delete. Pinned by the existing ask browser checks, which must still pass in Task 2.
5. **Narrow window, 1000 px in Compact:** Chats folds into the "Chats" menu, and the menu lists the same links and deletes. Pinned in Task 1, Step 1 and Task 2, Step 1.

---

### Task 1: The page markup

**Files:**
- Modify: `ui/workspace/view-ask.js`. Functions: `askPage`, `historyList`, `turnBlock`, `runningBlock`, `answerBlock`, `actionsRow`, `box` and `privacyLine` (their markup only). `ui/workspace/app.js` changes `askWide` (line ~2336).
- Test: `ui/test/view-ask.test.mjs`

**Interfaces:**
- Produces markup that Task 2 styles:
  - `section.ws-ask-page` contains `nav.ws-ask-chats.ws-pane` (when `wide`) and `div.ws-ask-pane.ws-pane`.
  - Each has a `.ws-ask-pane-head` (the pane title, then the buttons).
  - The Ask pane holds `div.ws-ask-scroll > div.ws-ask-col` (the turns) and, after it, `div.ws-ask-dock` (the box, the busy reason, errors, then `p.ws-ask-fine` with the privacy line).
  - Turns: `.ws-ask-q` is the question bubble, and `.ws-ask-a` holds `.ws-ask-mark` and `.ws-ask-a-body` (answer, `.ws-ask-sources` chips, `.ws-ask-acts` actions with the meta in `.ws-ask-meta`, follow-ups).
- `askWide(s)` returns true when the main area is at least `1100` px wide, in either view.

- [ ] **Step 1: Update and add the unit tests**

Keep every existing assertion on actions, names, copy, escaping and states. Update only where the structure moves. Replace the test `wide Default draws the history column; Compact and narrow Default draw "History ▾" and "New ask"` with:
- `wide draws the Chats pane with "+" (aria-label "New chat", data-action "ask-new") in both views`
- `narrow folds the chats into a "Chats" menu in the Ask pane's head, with the same links and ⋯ deletes, and "+" beside it`

Add:
- `the question is a .ws-ask-q bubble and the answer sits in .ws-ask-a with a .ws-ask-mark`
- `the sources are chips in .ws-ask-sources, and the meta line sits in .ws-ask-acts as .ws-ask-meta`
- `while answering, Stop (data-action "ask-stop", aria-keyshortcuts "Meta+Period", name "Stop") is inside the box form, and the input is disabled with its reason`, plus its converse: `when idle the box shows the send button named "Ask" and no Stop`
- `the privacy line is p.ws-ask-fine after the box`
- `Back is a button in the Ask pane's head, still named "Back to <page>"`

- [ ] **Step 2: Run them to see them fail**

Run: `node --test ui/test/view-ask.test.mjs`. Expected: the new and replaced tests FAIL, and the rest pass.

- [ ] **Step 3: Implement the markup**

- Move the running block's Stop into `box()` when `snap.ask.running` is set.
- Draw the send button as an icon button, keeping `data-action="ask-follow-up"` and the accessible name "Ask".
- Change `askWide` to drop the `viewOf(...) === 'default'` condition.

- [ ] **Step 4: Run the tests**

Run: `npm test`. Expected: 0 failed.

- [ ] **Step 5: Commit**

`feat(ask): draw Ask as a Chats pane and a chat pane`, with the files staged by name.

### Task 2: The look, the browser checks and the tour

**Files:**
- Modify: `ui/workspace/workspace.css` (the `.ws-ask-*` rules, ~85 of them), `ui/test/browser/ask-checks.mjs`, `ui/workspace/tour/script.js` (T73–T78 only if a selector or picture needs it)

**Interfaces:**
- Consumes: Task 1's classes.

- [ ] **Step 1: Write the failing browser checks**

Run each in Compact and Default, at 1400 and at 1000:
- **Layout at 1400:**
  - `.ws-ask-chats` and `.ws-ask-pane` are side by side.
  - `.ws-ask-col` is at most `720px` wide and centred in its pane (left and right gaps differ by at most 2px).
  - `.ws-ask-q` is right-aligned: its right edge is within 2px of `.ws-ask-col`'s right edge.
- **At 1000 in Compact:** there is no `.ws-ask-chats`, the "Chats" menu exists, and opening it lists the seeded chats.
- **Pinned box:**
  - Open a seeded chat with 20 turns (add one to the ask seed if none exists, with invented content).
  - The `.ws-ask-dock` box bottom stays within the pane's bottom 24px, and `.ws-ask-scroll` is the element that scrolls (`scrollHeight > clientHeight`).
- **Typed text survives:**
  - On the queued seeded chat, type `follow up text` into `#ask-follow-up` once it's enabled. If it's disabled while running, use a done chat and trigger `__refresh()` instead.
  - The value and focus stay after the redraw.
- **Stop:**
  - On the answering chat, `[data-action="ask-stop"]` is inside `form.ws-ask-page-box` and is reachable by Tab from the input.
  - ⌘. sends the same call as before. Assert via `calls`, as the existing Stop check does.

- [ ] **Step 2: Run them to see them fail**

Run: the `ask` browser set. Expected: the new checks FAIL.

- [ ] **Step 3: Write the CSS**

Follow the spec and the mockups in `.superpowers/brainstorm/79807-1796229352/content/` (`ask-chat-layouts.html` option C and `ask-chat-states.html`):
- **Panes:** reuse the dock's pane look (rounded border, tab head).
- **Chats pane:** about 240px wide.
- **Conversation:** a centred column, at most 720px.
- **Question bubble:** a light grey bubble with radius `14px 14px 4px 14px`.
- **Answer:** no bubble, and a 22px round mark using the purple-to-blue accent gradient.
- **Chips:** pill-shaped and outlined.
- **Actions line:** muted, with the meta pushed right.
- **Box:** rounded at 14px with a soft shadow, holding a round 26px send/Stop button.
- **Privacy line:** centred 10–11px fine print under the box.

Use Compact's and Default's tokens. Remove `.ws-ask-*` rules that no longer match any markup.

- [ ] **Step 4: Run the gates and the tour**

Run:
- `npm test`
- the browser sets `ask`, `compact`, `layout` and `parity` (expected: 0 failed; Ask isn't in parity's page list, so no new allowed differences)
- `make tour` (expected: every stop passes, including T73–T78)

- [ ] **Step 5: Commit**

`style(ask): chat bubbles, a pinned box and a Chats pane`, with the files staged by name.
