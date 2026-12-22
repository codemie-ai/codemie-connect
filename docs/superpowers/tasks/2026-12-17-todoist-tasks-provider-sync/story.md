---
schema_version: 1
id: todoist-tasks-provider-sync
parent: todoist-plugin-fix
repository: codemie-connect
depends_on: [todoist-tasks-provider-read]
---
# Two-way task sync with the task provider — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: todoist-tasks

---

## Context

- After `todoist-tasks-provider-read`, Connect shows the provider's tasks but changes made in Connect stay in Connect, and changes made in the task app appear only when Connect reads the list again.
- On `main` there is no outbox, sync job, merge of concurrent changes or provider state (missing token, rejected token, offline). That design exists only on `feat/workspace-next`.
- This slice makes the task list two-way: Connect's edits, creates and dismissals reach the provider once, the provider's changes reach Connect, and problems are shown without losing work.

---

## Complexity

**Size**: L (21/36) · **Recommended flow**: sdlc-standard

component_scope: Several new pieces that main does not have: an outbox, a task_sync job, a three-way per-fi; technical_risk: The base score is M because a reference design exists on feat/workspace-next, but none of 

---

## Story

**As a** Connect user who keeps my tasks in a task app, **I want** what I change in Connect and what I change in my task app to reach the other side, **so that** both lists stay the same without my keeping them in step.

---

## Background

A read-only list is half of what Todoist 1.1.0 did. This slice delivers the write side: changes queued in Connect and sent on the next sync, provider changes pulled in, columns kept, no duplicate creates, and a clear state in Settings when the provider can't be reached or its token is wrong.

---

## Acceptance Criteria

- [ ] AC1: Given a provider task is shown in Connect, when the user completes it, edits its title or due date, or removes it, then Connect sends that change to the provider on the next sync; a change the provider reports appears in Connect after the next sync. Moving a task between To do, In progress and Waiting keeps its column across syncs; dismissing it removes it from Connect and asks the provider to close it.
- [ ] AC2: Given the user creates a task in Connect (by hand or from a meeting's action items) while a provider is turned on, when it syncs, then Connect asks the provider to create it once, and syncing again sends no second create. Only tasks in To do or later are sent, never suggestions still in To review.
- [ ] AC3 (negative): Given the provider reports a missing or rejected token, or can't reach its service, when a sync runs, then Connect's own tasks still show, Settings shows the provider's problem (missing token, rejected token, or offline), and changes made in Connect meanwhile are sent once the problem clears, without being lost or duplicated.

---

## Out of Scope

- NG1: Task providers other than Todoist; the capability is general, but no other provider ships.
- NG2: Other features that exist only on `feat/workspace-next`; only the task-provider capability is brought to main.
- The provider role and load check (child `todoist-tasks-provider-role`) and reading provider tasks into Today and Tasks (child `todoist-tasks-provider-read`).
- The Todoist plugin itself (child `todoist-tasks-todoist-plugin`) and the marketplace migration (child `todoist-tasks-marketplace-migration`).

---

## Decisions

- D1: What should this story deliver? → Restore Todoist fully: bring the task-provider capability to main, written against main's current plugin host; move Todoist into `codemie-connect-plugins`; Todoist tasks on Today again, two-way — user
- D9: Which Connect tasks go to Todoist? → Those in To do or later, never suggestions in To review (AC2) — proposed by PO: architecture review
- D10: What happens to a Todoist task's column and to Dismiss? → Columns To do / In progress / Waiting are kept across syncs; Dismiss closes it in Todoist (AC1) — proposed by PO: architecture review

---

## Open Questions

- None

---

## Constraints

- Repository: `codemie-connect` (tasks core, outbox and sync job, provider states, Settings › Tasks). Source: technical-analysis.md §2.
- Dependency: `todoist-tasks-provider-read` lands first. `todoist-tasks-todoist-plugin` depends on this slice.
- Provider tokens stay under the private root, out of snapshot types and the webview; Settings shows only the provider's state.
- `feat/workspace-next` holds the earlier outbox, sync and merge design as a reference only; written against main (D1).
- The parent's end-to-end check (upgrade a real install with Todoist 1.1.0 and confirm parent AC1, AC2 and AC6 together) lives in the parent's Constraints.
