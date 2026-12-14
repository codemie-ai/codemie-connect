# Step pipeline editor with AI builder — Story

**Date**: 2026-12-14
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: budget-request-flow

---

## Context

- The workflow editor today is one long dialog form; Workflows are not released yet, so it can change shape freely.
- After the first two slices the workflow record carries recipient and subject-only matching, checks and outcomes, but the editor cannot edit them.
- Small tool-free Claude runs already write drafts and summaries; nothing helps write a workflow's instructions or build a workflow from a description.

---

## Complexity

**Size**: M (18/36) · **Recommended flow**: sdlc-standard

UI rebuild of one editor plus two tool-free AI helpers validated against the existing save path.

---

## Story

**As a** Connect user, **I want** to describe my flow in plain words, have the editor lay it out as steps, and refine any instruction with AI help **so that** setting up a flow like budget requests takes minutes and reads the way I think about it.

---

## Background

Last slice of the parent story. Layout as chosen in mockup-options.html, Q1, option B. The back-and-forth chat builder is the next story and reuses this slice's validated shape.

---

## Acceptance Criteria

- [ ] AC1: Given the workflow editor, when a workflow opens, then it shows a "Describe the flow" box above a step pipeline (When → Match → Read → Check → Decide → Outcomes) where only steps in use are shown and optional steps are added with "+ Add step".
- [ ] AC2: Given the user typed the budget flow in plain words, when they press "Build steps", then every step is filled — trigger, subject-only "budget", "I'm in To", reads, the check, and three outcomes with conditions, reply instructions and the @mention — and nothing is saved until the user presses Save.
- [ ] AC3: Given the description names a person, sender or check Connect cannot find, when steps are built, then that field is left empty and marked for the user to pick; no address is guessed.
- [ ] AC4: Given any free-text field, when the user presses "✦ Help me write", then a clearer version is offered beside their text with Accept or Keep mine; their text is never replaced without that choice.
- [ ] AC5: Given a simple scheduled workflow (Weekdays 09:00 → read chats → Today card), when it is built in the editor, then it shows only those three steps and runs as scheduled workflows do today.
- [ ] AC6: Given a newly saved workflow, when it is saved, then it starts switched off.
- [ ] AC7: Given Build steps returns something invalid or fails, when the user presses it, then the editor keeps what was there and says it could not build the steps.

---

## Out of Scope

- NG1: Multi-turn chat builder and Claude-facing API.
- NG2: Testing a workflow on the last 7 days.

---

## Decisions

- D1: Inherited from the parent: D1, D6, D7 — see ../../story.md.

---

## Open Questions

- None
