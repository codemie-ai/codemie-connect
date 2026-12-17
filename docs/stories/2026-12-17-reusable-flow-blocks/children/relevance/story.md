# Matching, relevance and reusable checks — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: reusable-flow-blocks

---

## Context

- Matching is keywords only (meaning exists only in Communication Rules), workflows read one vault through a separate setting, and field checks are written into each workflow's instructions.
- Part of the parent story's approach A: blocks added to Workflows and the step-pipeline editor on branch feat/workflow-outcomes; see the parent's Context and Decisions D1–D11.

---

## Complexity

**Size**: L (24/36) · **Recommended flow**: sdlc-standard

Regex filters, a batched model check with caps, a relevance step, link previews and a check library.

---

## Story

**As** a Connect user who builds workflows over busy mail, chats and channels, **I want** cheap pattern filters, an optional cheapest-model meaning match, a relevance step with link-first digests, my Knowledge folders and a library of generic checks I can reuse **so that** workflows react only to what matters to me without costly AI calls.

---

## Background

One of four children of the parent story; each block is generic and usable by any workflow, with the parent's worked examples as tests of fit.

---

## Acceptance Criteria

- [ ] AC13: Given a flow with pattern filters (regular expressions on subject, body or sender), when a message arrives, then it matches only when the patterns match, at no AI cost; an invalid pattern is refused when the flow is saved.
- [ ] AC14: Given a flow with "match by meaning" turned on (off by default) and a short description with up to five examples, when messages pass the flow's other filters, then the cheapest model judges them in one batch after the sync, each message once per flow version, below the user's own drafts in priority and within an hourly cap shown in Settings; when the cap is reached, the remaining messages wait for the next hour.
- [ ] AC15: Given a relevant-only flow over a set of channels or chats with a description of what matters (and optionally knowledge pages to match against), when it runs, then it keeps only the posts that match, and its digest leads with the links shared (title and one-line preview) and lists the kept posts per channel (D2).
- [ ] AC16: Given a relevant-only flow with "Also show in the Inbox" on, when a post is kept, then it appears in the Inbox as FYI tagged with the flow's name, and the flow can be set to add a tracked item when a kept post needs an answer.
- [ ] AC18: Given the Knowledge plugin holds one or more folders, when a workflow ticks "Knowledge", then it can read those folders (the user picks which), without a separate vault setting; an existing workflow's vault becomes the matching Knowledge folder pick and the old vault read is no longer offered.
- [ ] AC24: Given the check library, when the user adds a check to a workflow, then they can pick a generic check type — pattern present or absent (regular expression), required field present, personal data found, or a custom check in plain words — configure it, and give it a name; its result (pass, fail with the reason) reaches the Decide step and shows on the approval and in the run log.
- [ ] AC25: Given a set of configured checks saved under a name (for example "Budget request fields"), when the user builds another workflow, then they can pick that set as is or copy and change it; changing a saved set shows which workflows use it.
- [ ] AC26: Given only free checks (pattern, required field, personal data) on a workflow, when it runs, then no AI cost is spent on checks; a custom plain-words check uses the cheapest model and only on messages that passed the filters.

---

## Out of Scope

- NG1: Everything the parent lists as out of scope, and the other children's criteria.

---

## Decisions

- D1: Inherited from the parent: D1–D11 — see ../../story.md.

---

## Open Questions

- None
