---
schema_version: 1
id: todoist-tasks-marketplace-migration
parent: todoist-plugin-fix
repository: codemie-connect
depends_on: [todoist-tasks-todoist-plugin]
---
# Marketplace migration for existing installs — Story

**Date**: 2026-12-17
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: todoist-tasks

---

## Context

- Connect's built-in `codemie` marketplace is now `codemie-connect-plugins`, but only new installs get it. An existing install keeps `codemie` pointing at the old repository (`codemie-connect-marketplace`), because Connect keeps a marketplace name already in the registry as the user's.
- Existing users have Todoist 1.1.0 installed from that old `codemie` entry, with a saved token and settings.
- Todoist 1.2.0 is published in `codemie-connect-plugins` by `todoist-tasks-todoist-plugin`.

---

## Complexity

**Size**: M (18/36) · **Recommended flow**: sdlc-standard

[Rationale set in Step 6]

---

## Story

**As a** Connect user who installed Todoist from the old built-in marketplace, **I want** Connect to move me to the current marketplace on upgrade, **so that** Todoist works again without my setting it up from scratch.

---

## Background

Without a migration, existing users stay on the old marketplace and the broken Todoist 1.1.0. This slice re-points the built-in `codemie` entry on upgrade and updates the plugins installed from it, keeping what the user already saved.

---

## Acceptance Criteria

- [ ] AC1: Given an existing install whose `codemie` marketplace points at the old repository and has Todoist 1.1.0 turned on with a saved token, when the user upgrades Connect, then `codemie` points at the current plugins marketplace, Todoist is updated to 1.2.0 from there, and it stays turned on with the saved token and settings, without being set up again.
- [ ] AC2: Given other plugins were installed from the old `codemie` marketplace, when the user upgrades Connect, then they are updated automatically from the new marketplace, the same way, keeping their settings.
- [ ] AC3 (negative): Given the user added their own marketplace under the name `codemie` (not Connect's built-in entry), when the user upgrades Connect, then that marketplace and the plugins installed from it are left untouched.
- [ ] AC4 (negative): Given an install that was already re-pointed, when Connect starts again, then nothing is re-pointed or reinstalled and no saved setting changes.

---

## Out of Scope

- The task-provider capability (children `todoist-tasks-provider-role`, `todoist-tasks-provider-read`, `todoist-tasks-provider-sync`) and the Todoist plugin, including reading back tasks 1.1.0 created (child `todoist-tasks-todoist-plugin`).
- Marketplaces other than Connect's built-in `codemie` entry.

---

## Decisions

- D3: How does an existing install move over? → Automatically on upgrade: re-point `codemie` to `codemie-connect-plugins`, update Todoist, keep its token and settings — user
- D7: What version does the moved plugin get? → 1.2.0, so the automatic update in AC1 is an upgrade over 1.1.0 — proposed by PO: the update must be newer than the installed 1.1.0
- D13: What happens to other plugins installed from the old `codemie` marketplace when it is re-pointed? → Updated automatically, like Todoist; no one else has them installed (AC2) — user

---

## Open Questions

- None

---

## Constraints

- Repository: `codemie-connect` (plugin registry and marketplace handling). Source: parent technical-analysis.md §2.
- Dependency: `todoist-tasks-todoist-plugin` — lands only once Todoist 1.2.0 is published in `codemie-connect-plugins` (parent AC6, D3).
- The parent's end-to-end check (upgrade a real install with Todoist 1.1.0 and confirm parent AC1, AC2 and AC6 together) lives in the parent's Constraints.
