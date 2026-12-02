# Ask as a chat page · design

**Status:** approved by the user on 2026-12-02.
**Amends:** `2026-11-26-ask-capture-design.md` § 5 (the page) and § 7 (history), for the look only.
**Mockups:** `ask-chat-layouts.html` (option C picked) and `ask-chat-states.html` (accepted: "looks right"), in `.superpowers/brainstorm/79807-1796229352/content/` (local, git-ignored). Where a mockup and this document differ, this document wins.

## Intent

The user finds the Ask screen "looks really bad" and wants the approach used by CodeMie chats and ChatGPT-style chat apps. The scope is the look only, with no change in behaviour. **[user]** Today the page reads like a document:
- Each question is a bold heading, and each answer is plain text.
- The box sits mid-page.
- The column is narrow, with space wasted on the right.
- History is a small card or a "History ▾" menu.

## Goals

- **Layout C [user]:** two rounded panes with tab heads, like Meetings and Tasks.
  - **Chats** on the left: "+" for a new chat, and chats grouped Today, This week and Older. The open chat is highlighted, and each chat keeps ⋯ › Delete.
  - **Ask** on the right: the conversation in a centred column, at most about 720 px wide, with the box pinned to the bottom of the pane.
- **The way in [user]:** the Ask field stays at the top of the menu, with ⌘K, exactly as now. Pressing Enter opens the Chats page on the new chat, which is already answering. The route stays `#/ask/<thread>`.
- **Turns:**
  - The question is a right-aligned bubble.
  - The answer is plain text beside a small round mark, with no bubble.
  - Cite numbers stay inline. The sources become small chips under the answer.
  - The up-to-3 actions (Add as task, Open, Draft a reply) sit on one quiet line under the answer, with the meta ("14 s · from 12 tasks…") pushed right in muted text.
  - Follow-ups are small outlined chips.
- **States [user]:** same words and buttons as today.
  - **Answering:** three dots and "Answering with Claude Code · N s". Stop becomes a round square-icon button in the box, keeping its name "Stop", the ⌘. shortcut and the `ask-stop` action.
  - **Stopped:** "Stopped." with Ask again.
  - **Couldn't answer:** ✕ and the message, with Try again and Check Settings › AI.
- **Narrow window:** below the width where both panes fit, the Chats pane folds into "Chats ▾" in the Ask pane's head. This replaces "History ▾" and "New ask".
- **The privacy line** becomes the fine print under the box.
- **"← Back to …"** becomes a small back button in the Ask pane's head.
- **Compact and Default** use the same structure. Each uses its own tokens, and the UI font stays the mono `--font-ui`.

## Non-goals and anti-goals

- No streaming, model picker, tools, attachments, or changes to the limits (30 days, 50 chats, 20 turns), the controller, native code or routes.
- Ask doesn't become a dock page: no dragging or resizing of its panes.
- Anti-goals:
  - A lost feature or keyboard path: every action, link, shortcut and accessible name that works today keeps working.
  - A question typed in the box lost on redraw.
  - Ask looking like a different app from Meetings and Tasks.

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **1. Redraw `view-ask.js` and its CSS only, using the pane look of the dock** | Keeps the controller, model and routes untouched, as the look-only scope asks. The panes look like Meetings' but don't drag or resize. | **The one sensible way** |
| 2. Make Ask a dock page with Chats and Ask sections | Gains resizing and dragging, but changes dock layout keys, parity and behaviour. That is outside look-only. | Ruled out |

## Left to the builder

- Exact spacing and the folding width. Use the existing pane, chip and button classes before adding new ones.
- Tests:
  - Update the Ask unit and browser checks to the new markup, keeping every existing behaviour assertion.
  - Retake tour stops T73–T78 against the new look; `make tour` passes.
  - The Ask browser set runs in both views at 1000 and 1400.
