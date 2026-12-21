---
schema_version: 1
id: todoist-tasks-provider-role
parent: todoist-plugin-fix
repository: codemie-connect
depends_on: []
---
# Task-provider role and load-time requirement check — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: todoist-tasks

---

## Context

- The installed Todoist plugin (1.1.0) fails to load since 2026-12-15 because it asks Connect for a task-provider capability that the current app (built from `main`) does not offer. That capability existed only on `feat/workspace-next` and never reached `main`.
- On `main` a plugin has no way to register as a task provider: there is no task-provider capability and no tasks role.
- Connect loads a turned-on plugin without checking again that it still offers what the plugin requires, so a missing capability surfaces as a raw script error.
- This slice adds the task-provider role as a Connect-wide plugin role and the load-time requirement check. Showing provider tasks comes in `todoist-tasks-provider-read`; two-way sync in `todoist-tasks-provider-sync`.

---

## Complexity

**Size**: M (18/36) · **Recommended flow**: sdlc-standard

component_scope: Base L: plugin host prelude (ctx.tasks), new tasks service plus Services dispatch arm and ; file_change_estimate: About 8-10 modified (prelude.js, services/mod.rs, manifest.rs, manager.rs, capabilities.rs

---

## Story

**As a** Connect user who keeps my tasks in a task app, **I want** Connect to accept a plugin that registers as my task provider, and to say plainly when a plugin needs something Connect doesn't offer, **so that** a task-provider plugin loads and a plugin that can't run tells me why.

---

## Background

A task-provider plugin can only work if Connect lets it take the role. This slice delivers that role and the requirement check at every load, which turns today's raw error into a message naming what is missing. It is the base the read and sync slices build on.

---

## Acceptance Criteria

- [ ] AC1: Given a turned-on plugin that requires the task-provider capability and offers tasks, when Connect starts, then Settings → Plugins shows it as loaded, with no error.
- [ ] AC2 (negative): Given a turned-on plugin requires a capability this Connect doesn't offer, when Connect starts, then the plugin isn't run, and Settings → Plugins says it didn't load because Connect lacks that named capability, not a raw script error.
- [ ] AC3 (negative): Given a turned-on plugin that does not declare the tasks role tries to register as a task provider, when Connect loads it, then Connect refuses the registration, the plugin is not used as a task provider, and Connect's own tasks are unaffected.

---

## Out of Scope

- NG1: Task providers other than Todoist; the capability is general, but no other provider ships.
- NG2: Other features that exist only on `feat/workspace-next`; only the task-provider capability is brought to main.
- Showing provider tasks on Today and Tasks and Settings › Tasks (child `todoist-tasks-provider-read`), and two-way sync (child `todoist-tasks-provider-sync`).
- The Todoist plugin itself (child `todoist-tasks-todoist-plugin`) and the marketplace migration (child `todoist-tasks-marketplace-migration`).

---

## Decisions

- D1: What should this story deliver? → Restore Todoist fully: bring the task-provider capability to main, written against main's current plugin host; move Todoist into `codemie-connect-plugins`; Todoist tasks on Today again, two-way — user
- D4: Is the capability Connect-wide or Todoist-specific? → Connect-wide (a plugin role any plugin can fill, one active at a time), with Todoist the only provider shipped — proposed by PO: matches how the earlier task provider and main's reply-context role are shaped (technical-analysis.md §2)
- D5: Does Connect check a plugin's requirements when loading it, not only when installing it? → Yes, at every load (AC2) — proposed by PO: today's gap turns a missing capability into a raw error (technical-analysis.md §6)

---

## Open Questions

- None

---

## Constraints

- Repository: `codemie-connect` (plugin host, manifest features and roles, plugin services, Settings → Plugins). Source: technical-analysis.md §2.
- Dependency: none; this slice lands first. `todoist-tasks-provider-read` depends on it.
- `feat/workspace-next` holds the earlier design and code as a reference; it has drifted far from main, so the role is written against main's current plugin host (D1), following main's reply-context role.
- The parent's end-to-end check (upgrade a real install with Todoist 1.1.0 and confirm parent AC1, AC2 and AC6 together) lives in the parent's Constraints.
