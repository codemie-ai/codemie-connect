# Response limits in working hours — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: reusable-flow-blocks
**Depends on**: Tracked items (children/tracked-state)

---

## Context

- There are no working-hours settings; weekdays are hard-coded in two places; unanswered waits are wall-clock minutes (5–720).
- Part of the parent story's approach A: blocks added to Workflows and the step-pipeline editor on branch feat/workflow-outcomes; see the parent's Context and Decisions D1–D11.

---

## Complexity

**Size**: L (21/36) · **Recommended flow**: sdlc-standard

A new setting, working-hours time math and notifications on top of tracked items.

---

## Story

**As** a Connect user who promises answers within working hours, **I want** a working-hours setting and per-flow response limits that show as time chips and notify me when close and when missed **so that** I answer in time without watching a clock.

---

## Background

One of the children of the parent story (tracked items were split into three); each block is generic and usable by any workflow.

---

## Acceptance Criteria

- [ ] AC7: Given working hours set in Settings (days and start/end times, in the workspace time zone) and a flow with a response limit (for example 4 working hours), when a tracked item needs us, then its row shows "<time> left", amber under 30 minutes, and "Overdue <time>" in red after the limit, counting working hours only from the arrival of the message that made the item need us, not from when the flow matched it (mockup-options.html, Q2, option A).
- [ ] AC8: Given a tracked item within 30 minutes of its limit, and again when it becomes overdue, when that moment comes, then the user gets one notification each time, and none outside working hours.
- [ ] AC9: Given a message that @mentions the user in a watched conversation, when the flow says mentions count at once, then the item needs us immediately regardless of the other filters.

---

## Out of Scope

- NG1: Everything the parent lists as out of scope, and the other children's criteria.

---

## Decisions

- D1: Inherited from the parent: D1–D11 — see ../../story.md.

---

## Open Questions

- None
