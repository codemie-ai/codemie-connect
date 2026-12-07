# Tasks archive — design

**Date:** 2026-11-30 · **Prototype:** `prototypes/tasks-archive/` (local, git-ignored; port 5221, "A page")

## Why

The Done column fills up. Today it already hides tasks done more than `doneDays` days ago
(Settings › Meetings › Tasks, 7 / 14 / 30, default 14) behind "Show N older done tasks", and
dismissed suggestions sit in their own list under the board. The person wants done tasks put
away on their own after about two weeks, a way to put one away (or delete it) themselves, and
one button that shows what was put away.

## Goals

- Done tasks move to an **Archive** on their own `doneDays` days after they were done.
- **Archive** one done task (card hover button and card menu) or **Archive all N** (foot of the
  Done column, the cards it shows), each with Undo.
- An **Archive** button with a count in the Tasks header opens the Archive **as a page** in
  place of the board: back to Tasks, search, a person filter, tasks grouped by the month they
  were done, each row with **Restore** (back to Done) and **Delete for good** (Undo, as Delete
  has). "Delete everything in the archive…" behind a confirmation, no Undo.
- **Dismiss deletes** a suggestion (Undo as for Delete). The Dismissed list goes away.

## Non-goals

- No auto-delete of archived tasks and no archive for tasks that aren't done. A meeting's Tasks
  tab and `tasks.json` keep listing archived tasks as `done`; the tab's Dismiss goes through the
  same controller, so it deletes too.
- Dismissed tasks already stored stay stored and are shown nowhere (they still keep their
  transcript line from being suggested again).
- Today's Completed list leaves out archived tasks, as the board does.

## Approaches

1. **A field plus a rule (chosen).** `archivedAt` (archived by hand) and `restoredAt` (restored,
   which restarts the clock) on the task body; "archived" is worked out in the window: done and
   (`archivedAt` set, or `max(doneAt, restoredAt)` older than `doneDays`). No background job,
   the status stays `done`, so `tasks.json`, automations and Today read tasks as before.
2. **A new status `archived`.** A real column state; every reader of statuses (`tasks.json`,
   automations context, the meeting tab, Echo's shape) would need to learn it, and automatic
   archiving would need a background sweep. Rejected: more surface for the same screen.
3. **Pure view rule, no field.** Only automatic archiving; no manual Archive or Restore.
   Rejected: the person asked for both.

## Decisions

- Native `task_save` accepts `archivedAt` and `restoredAt` (whole seconds ≥ 0, or null). Both
  are null whenever the saved status isn't `done`, and a task that moves into Done starts with
  both null. History lines: "Archived", "Back from the archive".
- Dismiss calls `task_delete`, which already remembers a meeting task's transcript line on the
  meeting (`removedLines`), so notes made again don't suggest it again. No new marker.
- Restore puts the task back in Done with `restoredAt = now`, so it stays `doneDays` more days.
- The setting is reworded: "Archive done tasks after" (same `doneDays` key and values).
- The Archive page is view state (`state.tasks.archive`), not a route; opening Tasks from the
  menu shows the board. Its search and person filter are the board's `filterTasks`.
- An archived task's drawer says "Archived" and offers Restore.

## Left to the builder

Exact copy beyond the strings above, CSS for the archive rows (follow `.ws-task-row`), and
focus after each action (next row, else the search box).
