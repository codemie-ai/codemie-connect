# Ask: answers keep running in the background · design

**Status:** approved by the user on 2026-12-02.
**Amends:** `2026-11-26-ask-capture-design.md` ruling 16 ("One Ask run at a time, app-wide"), § 5 (the field while answering) and § 6 (the snapshot's `running`). It builds on `2026-12-02-ask-chat-layout-design.md`.

## Intent

The user said Ask "shouldn't stop running answer, it should allow to finish and run in parallel in background". Leaving a chat, asking something else, or pressing ⌘. somewhere else must not stop an answer that is still running. Several answers can run at once, each in its own chat. **[user]**

## Goals

- **Answers run in the background.**
  - Leaving a chat doesn't stop its answer.
  - The menu's Ask field, ⌘K and the Chats pane's "+" start a new chat while others are still answering.
- **At most 2 answers at once, app-wide. [call, approved; changed to 2 on 2026-12-02 by the user]**
  - Changed to 2 on 2026-12-02 by the user: the job runner runs at most 2 Claude jobs at once, shared with drafts, summaries, notes and automations, so an answer can still wait for a slot.
  - A third question is refused inline: "Connect is answering 2 questions. Wait for one to finish."
  - Nothing is stopped to make room.
- **Within one chat, one answer at a time.** That chat's follow-up box stays disabled with today's reason ("Connect is still answering. Stop it or wait.") until its answer ends.
- **Progress in the Chats pane and the "Chats ▾" menu.**
  - A chat with an answer queued or running shows a small spinner with the accessible text "Answering".
  - A chat whose newest answer ended (done or failed) while you weren't looking at it shows a dot with the accessible text "New answer".
  - Opening the chat clears the dot.
  - Which answers you've seen is kept per device in browser storage, as other view preferences are. If storage fails, no dots show.
- **Stop.** Stop and ⌘. stop only the answer of the chat on screen.
  - The Stop button shows in that chat's box while its answer runs.
  - ⌘. with the menu's Ask field focused (not on the Ask page) stops nothing.
  - On a chat with no answer running, ⌘. does nothing.
- **The menu's Ask field.** While answers run elsewhere, it still accepts a question, unless 2 are running. It shows "Answering…" only while the chat it last opened is answering. Otherwise it shows its normal placeholder.
- **Unchanged.** Deleting a chat still cancels that chat's own answer first. Delete all and the voice-copy deletions still stop every running answer. Start-up still settles turns left queued or running whose job is gone.

## Non-goals

- Queueing questions beyond 3, or a cap setting.
- Notifications outside the window when a background answer ends.
- More than one answer at a time inside one chat.
- Any change to the answer's content, cites, actions or limits (30 days, 50 chats, 20 turns).

## Constraints

- The job runner already starts each claimed job in its own task (`Core::spawn_claimed`). Nothing in the runner changes.
- The native refusal moves from "any `ask` job queued or running" to two checks, both before anything is written:
  - this thread has a queued or running `ask` job: code `busy`, with today's copy. (Build ruling Q1: the job, not the turn state, so a turn left running by a crash can't block the chat; start-up settles that turn.)
  - 3 `ask` jobs are queued or running: code `busy_limit`, with the new copy.
- The snapshot's `ask.running` (one object or `null`) becomes `ask.running: [{threadId, turnId, jobId, startedAt}]`, newest first, empty when none. This is a native response shape change, so regenerate the contract fixtures and commit the JSON with the change.
- `job_cancel` and the Stop action are unchanged. The window passes the chat's own `jobId`.
- Workspace changes still go through the store's `mutate`.

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **1. Change the native busy rule and make `running` a list; the window reads the list** | Small native change. One shape change with fixtures. The window's four readers of `running` move to "the running entry for this chat". | **Chosen** |
| 2. Keep `running` as the newest only, and add `runningThreads` | No break in shape, but two fields say overlapping things, and readers would mix them up. | Not chosen |
| 3. Queue questions natively, one run at a time | Nothing runs in parallel, which isn't what the user asked for. | Ruled out |

## Left to the builder

- The spinner and dot styling, from existing tokens and classes.
- The storage key name for seen answers. It follows the existing per-device preference keys.
