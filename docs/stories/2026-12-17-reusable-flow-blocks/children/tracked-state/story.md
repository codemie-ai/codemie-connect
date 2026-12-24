# Tracked items: lifecycle, stages, Inbox and Today — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: reusable-flow-blocks

---

## Context

- A conversation's only memory is the last outcome; unanswered means only that my message is newer; the Inbox has one lane per item and no tags; the menu-bar count and its JS parity fixture depend on lane choice.
- Part of the parent story's approach A: blocks added to Workflows and the step-pipeline editor on branch feat/workflow-outcomes; see the parent's Context and Decisions D1–D11.

---

## Complexity

**Size**: L (22/36) · **Recommended flow**: sdlc-standard

A new per-conversation record that changes Inbox lane precedence, the menu-bar count and Today.

---

## Story

**As** a Connect user whose workflows handle conversations that take several replies, **I want** each conversation a workflow cares about to be tracked through stages that move by who replies, shown in the Inbox and on Today **so that** nothing that needs me slips.

---

## Background

One of the children of the parent story (tracked items were split into three); each block is generic and usable by any workflow.

---

## Acceptance Criteria

- [ ] AC1: Given a workflow with tracking on and stage labels set (for example "needs you" → "waiting for the operator" → "set"), when it matches a conversation, then that conversation becomes a tracked item in the flow's first "needs us" stage, once per conversation, and a new message in it updates the same item instead of adding another.
- [ ] AC2: Given a tracked item, when the user replies, when the other side replies, when someone on the flow's "our side" list replies after the other side's latest message, or when a message contains one of the flow's closing phrases (for example "budget set"), then the item moves to the stage the flow names for that event; a short acknowledgement ("thanks", "ok") does not reopen it, and a message that leaves an item done (a closing phrase, a thanks) never starts a new outcome draft.
- [ ] AC3: Given a tracked item, when the user looks at the Inbox, then its row shows a badge with the flow and stage, its lane follows the stage kind (needs us → Needs reply, or Critical when the flow says so; waiting → Waiting; done → leaves the lanes), and a "Tracked" filter lists all tracked items grouped by flow (mockup-options.html, Q1, option C).
- [ ] AC4: Given tracked items that need the user, when the user opens Today, then a compact Tracked section lists them per flow, and each opens its conversation. (Overdue items join this section with the working-hours child — decided by the user, 2026-12-18.)
- [ ] AC5: Given a tracked item, when the user moves it to another stage or marks it done by hand, then that choice wins over the flow until a new message arrives, and it applies to the Inbox lane, Today's Tracked section and the menu-bar count. (Pending notifications and the linked task follow the same current stage in the working-hours and outcome-actions children — decided by the user, 2026-12-18.)
- [ ] AC6: Given a tracked item a manual Inbox lane override exists for, when lanes are worked out, then the manual override wins, then tracked stages, then today's rules; the menu-bar count includes tracked items that need the user, counted once per conversation.
- [ ] AC23: Given a flow that only tracks and marks (no reply, report or Claude step), when it matches, then no Claude run starts.

---

## Out of Scope

- NG1: Everything the parent lists as out of scope, and the other children's criteria.

---

## Decisions

- D1: Inherited from the parent: D1–D11 — see ../../story.md.

---

## Open Questions

- None
