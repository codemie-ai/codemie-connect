# Channel blocks: Inbox channel reply, channels by name pattern, full channel and chat reads — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: reusable-flow-blocks

---

## Context

- Channels are synced only when named exactly, a name pattern matches nothing at sync, the cache keeps 25 posts and 25 replies per channel, and the Inbox prepares a chat reply for channel posts so replies fail.
- Part of the parent story's approach A: blocks added to Workflows and the step-pipeline editor on branch feat/workflow-outcomes; see the parent's Context and Decisions D1–D11.

---

## Complexity

**Size**: L (21/36) · **Recommended flow**: sdlc-standard

Graph channel discovery and full reads plus an Inbox fix, across sync, runs and UI.

---

## Story

**As** a Connect user who watches Teams channels, **I want** to reply to channel posts from the Inbox, watch channels by a name pattern and let a workflow read chosen channels and chats in full over a period **so that** channel flows see every relevant post and I can answer them where they were asked.

---

## Background

One of four children of the parent story; each block is generic and usable by any workflow, with the parent's worked examples as tests of fit.

---

## Acceptance Criteria

- [ ] AC12: Given a post in a channel, when the user replies to it from the Inbox, then the reply is posted in that channel thread (today it fails).
- [ ] AC10: Given a flow that names channels by pattern (for example "name ends with support") in chosen teams, when Connect syncs, then every joined channel whose name matches is watched, a newly created matching channel is picked up on the next catalog refresh, and the editor lists the channels the pattern matches now.
- [ ] AC11: Given a flow that reads chosen channels or chats over a period (for example the last day), when it runs, then it reads every post and reply in that period from Microsoft 365, not only the synced cache, within a stated cap per run (for example 200 posts per channel); when a channel is cut at the cap, the digest names that channel and the time it was read up to.
- [ ] AC22: Given Microsoft 365 refuses channel access (no admin consent), when a flow names channels, then the editor says channel flows can't run here and the flow saves without them; nothing fails silently.

---

## Out of Scope

- NG1: Everything the parent lists as out of scope, and the other children's criteria.

---

## Decisions

- D1: Inherited from the parent: D1–D11 — see ../../story.md.

---

## Open Questions

- None
