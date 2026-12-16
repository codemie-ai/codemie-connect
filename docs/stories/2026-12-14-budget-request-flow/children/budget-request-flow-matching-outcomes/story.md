# Matching and conditional outcomes — Story

**Date**: 2026-12-14
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: budget-request-flow

---

## Context

- A workflow today runs on new mail from listed senders with keywords (matched in subject and body), reads the thread and related mail, follows one instruction and prepares one reply whose send mode is the workflow's reply mode (auto with Autopilot, ask approval, draft only).
- Mail recipients are stored on synced mail but never matched; keywords cannot be limited to the subject.
- Dedupe is per message; a new message in a thread already answered is not tied to the earlier answer.
- A mail reply sends only the reply text to the thread; it cannot add a person or an Outlook @mention, and reply-all is used only for threads of 2–8 addresses.
- The mail body a run sees can fall back to the short preview.

---

## Complexity

**Size**: L (23/36) · **Recommended flow**: sdlc-standard

Rules, engine, run, the mail reply path and the approval queue change together, with a persisted record shape change.

---

## Story

**As a** Connect user handling budget requests by email, **I want** a workflow to take only mails addressed to me with "budget" in the subject, decide which of several outcomes applies, and prepare that outcome's reply — reply-all, with the person I chose @mentioned — for my approval **so that** each request gets the right answer without me writing it.

---

## Background

First slice of the parent story: the record and runtime foundation. Checks (next slice) and the editor with AI (last slice) build on the outcome shape this slice defines. Until the editor slice lands, outcomes are set through the workflow record and shown read-only where the editor cannot yet edit them.

---

## Acceptance Criteria

- [ ] AC1: Given a workflow with "Only when I'm in: To", when a mail arrives where the user is only in Cc, then the workflow does not run; with "To or Cc" it does; with "Anywhere" it behaves as today.
- [ ] AC2: Given keywords set to "Subject only", when "budget" is only in the body, then the workflow does not run; when it is in the subject, it runs.
- [ ] AC3: Given a message the workflow already handled, when it is seen again (re-sync, restart), then no second reply is prepared.
- [ ] AC4: Given a thread the workflow already answered, when a new message arrives in it, then the workflow runs again and its decision is told the earlier outcome.
- [ ] AC5: Given a workflow with outcomes, when it runs on a mail, then exactly one outcome is chosen from the mail, thread and reads against each outcome's "When it applies", or none; the chosen outcome, the reason and the prepared reply show in the run log.
- [ ] AC6: Given no outcome applies, when the workflow runs, then no reply is prepared and the run log says why.
- [ ] AC7: Given an outcome with a person to @mention, when its reply is prepared, then the reply goes to everyone already on the thread (whatever its size), the person is added to To unless already there, the body carries a real Outlook @mention of them, and the person always comes from the outcome, never from the mail or the run.
- [ ] AC8: Given the full text of the mail cannot be read, when a workflow with outcomes runs, then it prepares no reply from the preview and the run log says the mail could not be read; other readers keep today's behaviour.
- [ ] AC9: Given a prepared outcome reply, when the user opens it in the approval queue, then they see the outcome name, the reason and the exact recipients, and nothing is sent until they press Send.
- [ ] AC10: Given an existing workflow without outcomes, when it loads, then it behaves exactly as before; its reply mode becomes the reply mode of its single default outcome.
- [ ] AC11: Given an outcome, when its send setting is read, then only "Ask me" can be chosen; "Send automatically" is listed as not yet available.
- [ ] AC12: Given a Communication Rule and a workflow with outcomes match the same mail, when both would reply, then only the workflow's outcome reply is prepared and the rule logs that it was skipped.

---

## Out of Scope

- NG1: Plugin checks and the extract step (next slice).
- NG2: The step pipeline editor, Describe the flow and Help me write (last slice).
- NG3: Automatic sending from outcomes; Teams @mentions.

---

## Decisions

- D1: Inherited from the parent: D4, D5, D8, D12, D13, D14, D15 — see ../../story.md.

---

## Open Questions

- None
