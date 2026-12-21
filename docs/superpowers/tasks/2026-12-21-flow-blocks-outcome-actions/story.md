# Outcome actions: tasks and who sends — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: reusable-flow-blocks
**Depends on**: Tracked items (children/tracked-state)

---

## Context

- Tasks can be created only by report workflows and never closed by a flow; outcome replies always wait for approval; Communication Rules on Auto send regardless of workflows.
- Part of the parent story's approach A: blocks added to Workflows and the step-pipeline editor on branch feat/workflow-outcomes; see the parent's Context and Decisions D1–D11.

---

## Complexity

**Size**: L (21/36) · **Recommended flow**: sdlc-standard

Outcome-created tasks plus changes to the Twin send gates for rules and automatic outcome sends.

---

## Story

**As** a Connect user who wants some flows to act on their own, **I want** outcomes that create and close Connect tasks, Communication Rules that only draft in tracked conversations, and outcomes that may send automatically through the Autopilot checks **so that** routine replies can be automated safely while the rest waits for me.

---

## Background

One of the children of the parent story (tracked items were split into three); each block is generic and usable by any workflow.

---

## Acceptance Criteria

- [ ] AC17: Given an outcome that says "add a task", when that outcome is chosen, then a Connect task is created linked to the conversation, and it is completed when the tracked item reaches done; no task is duplicated for the same conversation.
- [ ] AC27: Given a conversation a workflow tracks and a Communication Rule on Auto for it, when a new message arrives, then the rule prepares a draft for approval instead of sending, and the tracked item and its time chip stay visible.
- [ ] AC28: Given an outcome whose send mode is "Send automatically", when that outcome is chosen, then its reply goes out through the Autopilot checks and caps (settle time, hourly cap, collision check) without waiting for approval, the run log and the tracked item record it, and a reply the checks hold back waits for approval instead; "Ask me" is the default for every new outcome.

---

## Out of Scope

- NG1: Everything the parent lists as out of scope, and the other children's criteria.

---

## Decisions

- D1: Inherited from the parent: D1–D11 — see ../../story.md.

---

## Open Questions

- None
