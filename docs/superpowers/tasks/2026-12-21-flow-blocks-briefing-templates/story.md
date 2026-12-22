# Composed briefing and four ready-made templates — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: reusable-flow-blocks
**Depends on**: Tracked items (children/tracked-state, children/working-hours, children/outcome-actions); also uses children/channels and children/relevance

---

## Context

- Templates exist for a daily plan, a chats digest and an SLA watchdog; none composes other flows' items.
- Part of the parent story's approach A: blocks added to Workflows and the step-pipeline editor on branch feat/workflow-outcomes; see the parent's Context and Decisions D1–D11.

---

## Complexity

**Size**: M (19/36) · **Recommended flow**: sdlc-standard

A composing briefing over the other blocks plus four templates.

---

## Story

**As** a Connect user who wants to start from working examples, **I want** a morning briefing that gathers every flow's open items into sections, and templates for budget requests, client support channels, relevant-only channels and the briefing **so that** I can set up my flows in minutes and adjust them.

---

## Background

One of four children of the parent story; each block is generic and usable by any workflow, with the parent's worked examples as tests of fit.

---

## Acceptance Criteria

- [ ] AC19: Given a briefing workflow with sections chosen from flows (for example Critical ← budget requests, Clients ← client channels, Relevant ← relevant-only flows) and from existing reads (Needs reply, Tasks due, FYI, group chats digest), when it runs, then each item appears in exactly one section (the first that claims it), sections with nothing are left out, and it covers everything since the previous briefing (first run: 24 hours, at most 7 days).
- [ ] AC20: Given the template list, when the user starts a new workflow, then four templates are offered — Budget requests, Client support channels, Relevant-only channels, Morning briefing — each pre-filled with the blocks above and editable; "Describe the flow" can produce the same shapes. Client support channels replaces the SLA watchdog template; an existing SLA watchdog workflow keeps working unchanged.
- [ ] AC21: Given the Budget requests template, when a matching mail arrives, then the flow runs its saved check set (code format by pattern, amount, period and owner as required fields, owner approval as a plain-words check), chooses approve-and-@mention-the-operator, ask for missing details, or ask the owner to approve, holds the reply for approval, and tracks the item needs you → waiting for the operator / waiting for the requester → set; an item set without the user's approval is flagged. There is no automatic approval.

---

## Out of Scope

- NG1: Everything the parent lists as out of scope, and the other children's criteria.

---

## Decisions

- D1: Inherited from the parent: D1–D11 — see ../../story.md.

---

## Open Questions

- None
