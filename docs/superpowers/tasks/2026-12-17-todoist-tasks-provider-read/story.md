---
schema_version: 1
id: todoist-tasks-provider-read
parent: todoist-plugin-fix
repository: codemie-connect
depends_on: [todoist-tasks-provider-role]
---
# Provider tasks on Today and Tasks (read path) — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: todoist-tasks

---

## Context

- On `main`, Today and Tasks show only Connect's own tasks (commitments). The Open tasks number, the menu-bar count and due-today reminders count only those.
- There is no Settings › Tasks surface and no way to choose which task list Connect uses.
- `todoist-tasks-provider-role` lets a plugin register as the task provider; nothing yet reads its tasks.
- This slice makes the active provider's tasks the task list Connect shows. Sending changes back comes in `todoist-tasks-provider-sync`.

---

## Complexity

**Size**: L (21/36) · **Recommended flow**: sdlc-standard

component_scope: Several consumers of task records change together: the workspace tasks core (due-today rem; technical_risk: Closest pattern is the task_provider module on feat/workspace-next, which is 587 commits d

---

## Story

**As a** Connect user who keeps my tasks in a task app, **I want** Today and Tasks to show the tasks my task-provider plugin supplies, **so that** I see my real task list in Connect without keeping two lists.

---

## Background

With the role in place, Connect needs to read the provider's tasks and put them where the user looks: Today, Tasks, the counts and the reminders. One provider is active at a time, chosen in Settings › Tasks, and turning it off brings Connect's own list back.

---

## Acceptance Criteria

- [ ] AC1: Given the active task provider has tasks due today, overdue tasks, future tasks and tasks with no due date, when the user opens Today, then Today shows only the provider's tasks due today and the overdue ones, and the Open tasks number, the menu-bar count and due-today reminders include those tasks.
- [ ] AC2: Given a task provider is active, when the user opens Tasks, then every open task the provider returns is listed.
- [ ] AC3: Given a task provider is turned on, when the user opens Today or Tasks, then the provider's list is the one task list: every task shows once, Connect-made tasks included. When the user turns the provider off, Connect's own task list comes back as it was.
- [ ] AC4 (negative): Given the active provider returns an error or no answer when Connect asks for its tasks, when the user opens Today or Tasks, then both still open and show Connect's own tasks, and Settings › Tasks shows that the provider's tasks could not be read, not an empty list presented as "no tasks" and not a raw error.

---

## Out of Scope

- NG1: Task providers other than Todoist; the capability is general, but no other provider ships.
- NG2: Other features that exist only on `feat/workspace-next`; only the task-provider capability is brought to main.
- Sending Connect's changes to the provider, the named token/offline states and replay of queued changes (child `todoist-tasks-provider-sync`).
- The Todoist plugin itself (child `todoist-tasks-todoist-plugin`) and the marketplace migration (child `todoist-tasks-marketplace-migration`).

---

## Decisions

- D2: Which Todoist tasks appear on Today? → Due today and overdue only; Tasks lists all open tasks in the plugin's Show scope — user
- D4: Is the capability Connect-wide or Todoist-specific? → Connect-wide (a plugin role any plugin can fill, one active at a time), with Todoist the only provider shipped — proposed by PO: matches how the earlier task provider and main's reply-context role are shaped (technical-analysis.md §2)
- D11: Do the Open tasks number, menu-bar count and reminders include Todoist tasks? → Yes (AC1) — proposed by PO: architecture review, the story's purpose is "Today shows what is due"
- D12: While Todoist is turned on, what do Today and Tasks show? → Todoist replaces Connect's tasks, as in 1.1.0; one provider is active at a time; turning it off brings Connect's own list back (AC3) — user

---

## Open Questions

- None

---

## Constraints

- Repository: `codemie-connect` (tasks core, menu-bar count, reminders, Today/Tasks UI, Settings › Tasks). Source: technical-analysis.md §2.
- Dependency: `todoist-tasks-provider-role` lands first. `todoist-tasks-provider-sync` depends on this slice.
- `feat/workspace-next` holds the earlier Settings › Tasks and provider selection as a reference only; written against main (D1 in the parent).
- The parent's end-to-end check (upgrade a real install with Todoist 1.1.0 and confirm parent AC1, AC2 and AC6 together) lives in the parent's Constraints.
