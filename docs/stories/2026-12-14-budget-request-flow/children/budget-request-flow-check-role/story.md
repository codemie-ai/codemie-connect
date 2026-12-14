# Plugin check role and extract step — Story

**Date**: 2026-12-14
**Status**: Approved
**Ticket**: —
**Parent**: ../../story.md
**Feature**: budget-request-flow

---

## Context

- Plugins already run scripts from their own package with the user's approval on the permission sheet, and offer roles to Connect (for example reply context, deliver providers) that core calls through the plugin manager.
- No plugin can offer a check that a workflow calls; Claude runs stay without shell commands or global skills by design.
- Outcomes and a single Decide exist after the first slice; a check result has nowhere to go yet.

---

## Complexity

**Size**: L (22/36) · **Recommended flow**: sdlc-standard

A new plugin role (manifest, permission sheet, ctx service) plus an extract step and untrusted values crossing into plugin scripts.

---

## Story

**As a** Connect user, **I want** a workflow to run a check offered by an installed plugin — such as "does this CodeMie project exist" — on a value taken from the mail, and give the result to the decision **so that** my flow can rely on facts outside the mail without Claude running commands.

---

## Background

Second slice of the parent story. The CodeMie project-check plugin itself is a separate marketplace item; this slice ships the role and is verified with a local test plugin that answers like it.

---

## Acceptance Criteria

- [ ] AC1: Given an installed plugin that offers a check and was approved on its permission sheet, when the user adds a check to a workflow, then they can pick it and name which value from the mail it takes; unapproved or uninstalled checks are not offered.
- [ ] AC2: Given a workflow with a check, when it runs on a mail, then a tool-free extract step first pulls the named value from the mail, the value is passed to the plugin as an argument (never through a shell), and the result — yes, no or error with a short note — is given to the decision and shown in the run log.
- [ ] AC3: Given the check fails, times out or the value is not found in the mail, when the workflow runs, then the run continues with "error" and its reason, and a reply still waits for approval saying the project could not be verified; the request is never skipped silently.
- [ ] AC4: Given the check says the CodeMie project does not exist, when the budget workflow runs, then the "Projects misaligned" outcome is chosen.
- [ ] AC5: Given a mail whose text tries to inject shell syntax or extra arguments into the value, when the check runs, then the plugin receives it as one plain argument and nothing else runs.
- [ ] AC6: Given a check is slow, when other drafts are waiting, then the check does not hold one of Claude's run slots while it waits.

---

## Out of Scope

- NG1: The CodeMie project-check plugin itself (marketplace).
- NG2: Plugin steps that change marks, states or send anything.

---

## Decisions

- D1: Inherited from the parent: D2, D10, D11, D16 — see ../../story.md.

---

## Open Questions

- None
