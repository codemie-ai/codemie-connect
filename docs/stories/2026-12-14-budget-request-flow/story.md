# Workflow steps with checks and outcomes, built from a description — Story

**Date**: 2026-12-14
**Status**: Approved
**Architecture review**: intent, 2026-12-14, 1b89bddcca51
**Ticket**: —

---

## Context

- Workflows (automations) already run on new mail from listed senders with keywords, read the thread, the sender's recent mail and a knowledge folder, follow one instruction and write one reply that waits for the user's approval. About 70% of the budget-request flow fits today. Workflows are not released yet, so the editor can change shape freely.
- Missing for the budget flow: a "I'm in To / Cc" filter (recipients are stored but never matched), keywords limited to the subject (today they also match the body, so "budget" triggers falsely), a way to run an external check (Claude runs are kept without shell commands or global skills on purpose), more than one possible reply with its own recipients, and adding a person to a reply as a real Outlook @mention.
- Plugins can already run scripts from their own package with the user's approval on the permission sheet, so a plugin can wrap a command-line check (for example, whether a CodeMie project exists). No plugin can yet offer a check that a workflow calls and reads the result of.
- Workflows can be created only by filling the editor by hand; there is no AI help for writing instructions and no way to describe a flow in words. The Reply-context design (approved, in progress) already defines how drafts get the user's voice and knowledge; this story's replies use it.
- The mail body used by a run can fall back to the short preview when the full text is slow to load, which would hide an approval written lower in the mail.

---

## Complexity

**Size**: XL (27/36) · **Recommended flow**: split into children (see children/)

Four subsystems change at once (automations matching/run/outcomes, the mail reply path, a new plugin check role, and the rebuilt editor with AI help), with a persisted record change and new security surfaces (mail-derived plugin arguments, an added recipient).

**Children** (delivery order):
1. [Matching and conditional outcomes](children/budget-request-flow-matching-outcomes/story.md) — L, sdlc-standard
2. [Plugin check role and extract step](children/budget-request-flow-check-role/story.md) — L, sdlc-standard
3. [Step pipeline editor with AI builder](children/budget-request-flow-editor-ai/story.md) — M, sdlc-standard

---

## Story

**As a** Connect user who handles recurring requests by email (budget requests are the first example), **I want** to describe a flow in plain words, have the assistant lay it out as steps — when it runs, which mail it takes, what it reads, what it checks and which reply to send for each outcome — and refine each step with AI help **so that** Connect prepares the right reply for every request and I only review and press Send.

---

## Background

Every budget request today is handled by hand: find mails with "budget" in the subject addressed to me, compare the EPAM and CodeMie project codes, look for the budget owner's approval (or notice the requester is the owner), run a check that the CodeMie project exists, then write one of three replies — approve and @mention Oleksandr, ask the author to create the CodeMie project named after the EPAM project, or ask the owner to approve. Connect's workflows can do part of this, but cannot filter by recipient, run the check, choose between replies or tag a person. The same building blocks are what later flows (client-channel monitoring) and the chat builder will reuse.

---

## Acceptance Criteria

**Editor and AI help**

- [ ] AC1: Given the workflow editor, when the user opens a new workflow, then it shows a "Describe the flow" box above a step pipeline (When → Match → Read → Check → Decide → Outcomes) where only the steps in use are shown and optional steps are added with "+ Add step" (mockup-options.html, Q1, option B).
- [ ] AC2: Given the user typed the budget flow in plain words into "Describe the flow", when they press "Build steps", then every step is filled — new-mail trigger, "budget" in the subject only, "I'm in To", reads of the thread, the sender's recent mail and the knowledge folder, the CodeMie project check, and three outcomes with their conditions, reply instructions and @mention — and nothing is saved until the user presses Save.
- [ ] AC3: Given the description names a person, chat or sender Connect cannot find among the user's synced people and mail, when the steps are built, then that field is left empty and marked for the user to pick; no address is guessed.
- [ ] AC4: Given any free-text field (Decide instructions, an outcome's "When it applies" or reply instruction), when the user presses "✦ Help me write", then a clearer version is offered beside their text and they choose Accept or Keep mine; their text is never replaced without that choice.
- [ ] AC5: Given a simple scheduled workflow (Weekdays 09:00 → read chats → Today card), when it is built in the editor, then it has only those three steps and behaves as scheduled workflows do today.
- [ ] AC6: Given a newly saved workflow, when it is saved, then it starts switched off until the user turns it on.

**Matching**

- [ ] AC7: Given a workflow with "Only when I'm in: To", when a mail arrives where the user is only in Cc, then the workflow does not run; with "To or Cc" it does.
- [ ] AC8: Given keywords set to "Subject only", when a mail has "budget" only in its body, then the workflow does not run; when "budget" is in the subject, it runs.
- [ ] AC9: Given a message the workflow already handled, when the same message is seen again (a re-sync or restart), then no second reply is prepared.
- [ ] AC9a: Given a thread the workflow already answered, when a new message arrives in it (the owner writes "approved"), then the workflow runs again and its decision knows the earlier outcome.

**Check step**

- [ ] AC10: Given an installed plugin that offers a check (for example "CodeMie project exists"), when the user adds a Check step, then they pick that check and say which value from the mail it takes (the CodeMie project code), and the check's result — yes, no or error, with its short note — is given to the Decide step and shown in the run log.
- [ ] AC11: Given the check fails or times out, when the workflow runs, then the run continues with the result "error" and its reason, the Decide step sees that the check could not be done, and the run log says so.
- [ ] AC12: Given a plugin whose check the user has not approved on its permission sheet, when the user builds a workflow, then that check is not offered.

**Decide and outcomes**

- [ ] AC13: Given a budget mail where the EPAM and CodeMie codes match, the project exists and the budget owner approved (or the requester is the budget owner), when the workflow runs, then the "All good" outcome is chosen and its reply @mentions Oleksandr as a real Outlook mention, adds him to To, keeps everyone already on the thread (reply-all, whatever its size), and waits in the approval queue; the person tagged is the one set in the outcome, never one named in the mail.
- [ ] AC14: Given a budget mail whose EPAM and CodeMie projects do not match, or whose CodeMie project the check says does not exist, when the workflow runs, then the "Projects misaligned" outcome is chosen and its reply asks the author to create a CodeMie project named after the EPAM project.
- [ ] AC14a: Given the check returns an error or no CodeMie code is found in the mail, when the workflow runs, then a reply still waits for approval and says the project could not be verified; the request is never skipped silently.
- [ ] AC15: Given a budget mail with no budget-owner approval where the requester is not the owner, when the workflow runs, then the "No owner approval" outcome is chosen and its reply asks for the owner's approval.
- [ ] AC16: Given a mail where no outcome applies, when the workflow runs, then no reply is prepared and the run log names the reason.
- [ ] AC17: Given the full text of the mail cannot be read, when the workflow runs, then it does not decide from the short preview; it prepares no reply and the run log says the mail could not be read.
- [ ] AC18: Given any outcome's reply, when the user opens it in the approval queue, then they see which outcome was chosen and why, the check result, and the exact recipients, and nothing is sent until they press Send.
- [ ] AC19: Given an outcome's send setting, when the user opens it, then "Ask me" is selected and "Send automatically" is shown as not yet available.

---

## Out of Scope

- NG1: The back-and-forth chat builder and exposing the building blocks to Claude as an API (next story).
- NG2: Client-channel blocks: "our side answered" list, channels by name pattern, response time in working hours, Inbox marks and states, the channel-reply fix (next story).
- NG3: Sending automatically from any outcome; the setting is the existing reply mode per outcome, but only "Ask me" is offered.
- NG8: The CodeMie project-check plugin itself (a separate marketplace item, D16).
- NG4: A scheduled workflow that works through matching items one by one; budget mails use the new-mail trigger.
- NG5: Matching by meaning, testing a workflow on the last 7 days, and sharing a workflow as a plugin.
- NG6: Claude runs executing shell commands or global skills; external checks run only as plugin checks.
- NG7: Teams @mentions in outcomes; outcomes reply to mail only in this story.

---

## Decisions

- D1: What does this story deliver? → Building blocks configured in the editor; the chat builder and Claude-facing API come next — user (narrowed by D6).
- D2: How does a flow run a CLI or skill check? → Through a check offered by a plugin, which already runs scripts from its package with the user's approval; Claude runs stay without shell commands — user.
- D3: Which blocks are in scope? → Budget-flow blocks only (recipient filter, subject-only match, plugin check, outcomes); client-channel blocks are the next story — user.
- D4: How do replies go out? → Every outcome waits for approval now; the send setting is stored per outcome so a later story can automate trusted ones — user.
- D5: What does "tag Oleksandr" mean? → A real Outlook @mention in the body; the person is added to To; the reply goes to everyone already on the thread and removes nobody — user (matches how the user's current assistant writes these mails).
- D6: How much AI help? → "✦ Help me write" on every free-text field and "Describe the flow" that fills all steps in one pass; multi-turn chat comes next — user.
- D7: Editor layout → Option B, a step pipeline showing only the steps in use, with "+ Add step" and the Describe box above (mockup-options.html, Q1) — user.
- D8: Who picks the outcome? → One Claude decision per mail, from the mail, the thread, the reads and the check result, against each outcome's "When it applies"; at most one outcome per mail — proposed by PO: keeps one run per mail and matches how Workflows decide today.
- D9: Whose voice do outcome replies use? → The same reply context as every other draft (Reply-context design), so the user's communication preferences apply — proposed by PO: one voice pipeline, from the approved Reply-context design.
- D10: What happens when the check says no or fails? → "Projects misaligned" also covers "the CodeMie project does not exist"; a check error (or no code found in the mail) still prepares a reply that waits for approval and says the project could not be verified, so nothing is silently skipped — user delegated, PO answer (architecture review finding 1).
- D11: How does the check get its input from a free-text mail? → A small tool-free extract step pulls the values each check names (for example the CodeMie code) before Decide; the value is passed to the plugin as an argument, never through a shell — user delegated, PO answer (review finding 2).
- D12: How does the per-outcome send setting relate to the workflow's reply mode? → It is the existing reply mode moved onto each outcome, same values and same Autopilot gate; only "Ask me" is offered now; an existing workflow's reply mode becomes its single default outcome's value — user delegated, PO answer (review finding 3; refines D4).
- D13: Who may add a recipient, and is it reply-all? → The @mentioned person is fixed by the user in the outcome and never taken from the mail or the run's output; outcome replies always reply to all, whatever the thread size — user delegated, PO answer (review finding 4; extends D5).
- D14: A new message arrives in a thread the workflow already answered → the workflow runs again on that new message, and Decide is told the earlier outcome; the same message never runs twice — user delegated, PO answer (review finding 5).
- D15: What about the unapproved Flows design and Communication Rules? → This story supersedes its check and creation parts (shell-command checks, Describe it); the rest stays parked. When a Communication Rule and a workflow with outcomes match the same mail, the workflow's outcome wins and the rule's draft is skipped and logged — user delegated, PO answer (review finding 6).
- D16: Is the CodeMie project-check plugin built here? → No; it is a separate small item in the plugin marketplace. This story ships the check role and is verified with a local test plugin that answers like the CodeMie check — user delegated, PO answer (review finding 7).

---

## Open Questions

- None
