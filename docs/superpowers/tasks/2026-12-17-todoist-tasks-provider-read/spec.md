# Provider tasks on Today and Tasks (read path) — Spec

**Story**: `story.md` (this directory) · **Size**: L (21/36) · **Analysis**: `technical-analysis.md` · **Builds on**: `../2026-12-17-todoist-tasks-provider-role/spec.md`

## Intent

The role slice lets a plugin register as the task provider (`Services::task_provider()`, `plugins/services/tasks.rs:63`), but nothing reads its tasks yet. Today, Tasks, the Open tasks stat and the due-today reminder read only Connect's own `commitment` records (`view-today.js:131,353-366,468-476`; `tasks.rs:617-668`). The menu-bar count counts only Inbox (`menu_bar.rs:62-63`, `mod.rs:585-587`). This slice makes the active provider's open tasks the one task list Connect shows while it is in use. Connect's own list comes back, untouched, when it is not. Writing changes back is the sync slice.

## Behavior

1. **Which list is in use.** A new setting holds the user's choice. Its default is "the provider": when `task_provider()` returns a plugin, its tasks are the list. Picking "Connect's own list" in Settings › Tasks is remembered, and picking the provider again undoes it. When no provider is registered (plugin off, unloaded or refused), Connect's list is in use whatever the setting says. Provider tasks belong to the personal workspace, where Connect's tasks are (`tasks.rs:618`). `taskProvider` is sent only while personal is the active workspace.
2. **Reading.** The core reads through two new `PluginCaller` methods. Both have defaults that return not-loaded or empty, so existing test implementations stay as they are:
   - `task_provider() -> Option<(String, Vec<String>)>`;
   - one generic `ask_tasks(plugin, op, args, deadline)` that goes through `host.ask_by(plugin, "tasks:<op>", …)`.

   A provider without `list` counts as not registered. Reads happen when a provider becomes active (it registers, or the setting turns to "provider") and every 60 ticks of the background round (`mod.rs:1035-1048`). Each read is spawned, never awaited in the round, with a 10 s deadline. Reads are single-flight: no new read starts while one is in flight. Only the answer of the latest read started is applied.

   An answer is wrong-shaped when it has more than 5,000 items, or when any `text` is over 2,000 characters or any `notes` is over 20,000. A wrong-shaped answer is a failed read.

   One native mapping turns each item into the task body that every consumer reads:
   - `due` is `YYYY-MM-DD`: the date part, in the workspace time zone, or null when invalid;
   - `owner` is "You" when empty;
   - `status` is `todo`;
   - the item's own `kind` and `source` are kept as `providerKind` and `providerSource`;
   - items with `done: true` are dropped.

   The list is held in memory and never written to the workspace repository, so Connect's own records are untouched (story AC3).
3. **Failure.** If the read errors, times out, or answers in the wrong shape, the provider list is cleared, and Connect's own list shows until the next good read (story AC4). The same applies before the first good read after start.
4. **Today.** While the provider list is in use, the Tasks card shows only provider tasks due today or overdue: the due date (date part) is on or before today in the workspace time zone. Open tasks shows the number of open provider tasks (story AC1).
5. **Tasks.** Every open provider task is listed once, in To do (story AC2). Columns are kept by the sync slice.
6. **Read-only.** While the provider list is in use, the controls for ticking a task done, dragging, editing, dismissing and "Add task" are hidden or disabled. A line says changes come with sync. Every native task operation in `workspace/tasks.rs` refuses an id that is in the provider list, with a plain message. This covers `task_save`, which otherwise creates a new local task for an unknown id that carries text (`tasks.rs:212-243`).
7. **Reminder.** `due_today_reminders` counts provider tasks due today when the provider list is in use, and Connect's otherwise. Both use the mapped body from Behavior 2. Until the first good read since start, the reminder does not decide the day while the setting is "provider" and a provider is registered. That wait ends at 12:00 in the workspace time zone; after that, Connect's list decides the day.
8. **Menu bar.** A "Tasks due or overdue" source is always registered. It reports `Unknown` while Connect's list is in use, and `Unknown` adds nothing. While the provider list is in use, `recount_menu_bar` counts the provider tasks due today or overdue; the 30-tick recount covers midnight. A read that changes the list marks the menu bar dirty. Settings › General › Menu bar gains one switch row for the source (`view-settings.js:185-189`). The tooltip keeps its form "N need you". Local-only users see no change.
9. **Settings › Tasks.** The provider section goes at the top of the existing Tasks tab (`view-settings.js:33`), not in a second tab. `settings.meetings` stays the one home of task settings. The section names the active provider plugin and offers "Connect's own list". It shows whether the provider's tasks were read, with the time of the last good read, or that they could not be read. It never shows "no tasks" for a failed read and never shows a raw error.
10. **One reader.** `tasksOf(s)` (`tasks-model.js:24`) is the only reader of the task list. It returns `taskProvider.tasks` when `inUse` is true, and Connect's `commitment` records otherwise. Every reader that filters `kind === 'commitment'` goes through it: `shell.js:123`, `meetings-model.js:509,515`, `twin-model.js:394`, `view-inbox.js:363`, `view-today.js:131` and `status-smoke.js:84`.
    - Meeting pages show the provider tasks whose `meetingId` is that meeting.
    - The navigation's "to review" badge counts the review tasks of the list in use, so it is 0 while a provider is in use.

New shapes. Core fills `taskProvider`. It goes in the request Snapshot and in the `changes_since` tail, beside `features` and `recorder` (`changes.rs:313-318`). `workspace:changed` is emitted only when the list or the state changes. Provider tasks are never rows in `records`.

```
settings.meetings.taskList = "provider" | "connect"          // default "provider"
taskProvider = null | { plugin, name, state: "read" | "unreadable", readAt?, inUse,
                        tasks: [{ id, text, notes, due, owner, status, meetingId, url,
                                  labels, updatedAt, providerKind, providerSource }] }
```

The settings contract fixtures and the snapshot and delta contract fixtures are regenerated.

## Acceptance criteria

- AC1: Given the active provider has tasks due today, overdue, future and undated, when the user opens Today, then the Tasks card shows only the due-today and overdue ones, and Open tasks, the menu-bar count and the due-today reminder include them, including tasks with no owner (story AC1).
- AC2: Given a provider is in use, when the user opens Tasks, then every open task the provider returns is listed (story AC2).
- AC3: Given a provider is in use, when the user opens Today or Tasks, then only the provider's list shows and each task appears once. A task made in Connect that the provider returns, such as one carrying a `meetingId`, appears once, as the provider's. When the user picks "Connect's own list" or turns the plugin off, Connect's own list comes back unchanged (story AC3).
- AC4: Given the provider errors or does not answer, when the user opens Today or Tasks, then both open and show Connect's own tasks, and Settings › Tasks says the provider's tasks could not be read (story AC4).
- AC5: Given a provider is in use, then no control on Today or Tasks changes a provider task or adds a task, and a line says changes come with sync.
- AC6: Given no provider is in use, then Today, Tasks, Open tasks, the reminder and the menu-bar count behave as on main.
- AC7: Given an open window, when a read changes the list, fails, or the list in use is switched, then Today and Tasks update without a reload.
- AC8: Given a provider is in use, when any native task operation names a provider task id, then it is refused and nothing is written to the repository.
- AC9: Given the app starts before 12:00 with a provider registered, when the first good read comes after the 09:00 round, then the reminder for that day is decided on the provider's tasks.

## Non-goals

- Task providers other than Todoist. The capability is general, but no other provider ships (story NG1).
- Other features that exist only on `feat/workspace-next` (story NG2).
- Sending Connect's changes to the provider, the named token and offline states, and replay of queued changes (story NG3).
- Keeping a provider task's column across reads.
- The Todoist plugin itself and the marketplace migration (story NG4).
- Caching the last good provider list across a failed read or a restart.
- Any write of provider tasks into the workspace repository.

## Decisions

- Provider used automatically until the user picks "Connect's own list", which is remembered, over a choice the user must make first — whether a turned-on provider needs setup. Stand-in (product owner).
- Provider tasks with no owner count as mine for the reminder, over the owner filter — whose tasks the reminder counts. Stand-in (product owner).
- Read-only provider tasks until sync, over local edits that the next read loses — what the user can do with provider tasks in this slice. Stand-in (product owner).
- Any failed read shows Connect's list, over keeping the last good provider list — AC4's reading. Stand-in (product owner).
- Provider tasks held in memory and carried whole in a Core-filled `taskProvider` field of the snapshot and delta, over rows in `snapshot.records` — where the read list lives. Gate stand-in, answers AR-1.
- `tasksOf(s)` as the only reader of the task list, over an in-use check in each reader — how views choose the list. Gate stand-in, answers AR-1.
- Read on activation and every 60 ticks, single-flight, latest answer wins, 10 s deadline, over a read every round — when the provider is asked. Gate stand-in, answers AR-3.
- Native task operations refuse provider ids, over hidden controls alone — how read-only is enforced. Gate stand-in, answers AR-4.
- One native item-to-task mapping (date-part due, empty owner as "You"), over per-consumer rules — how a provider item becomes a task. Gate stand-in, answers AR-5.
- The reminder waits for the first good read until 12:00, over deciding the day on Connect's list at start — when the reminder decides the day. Gate stand-in, answers AR-2.
- A "Tasks due or overdue" menu-bar source always registered, reporting `Unknown` while Connect's list is in use, with its own Settings row, over registering it only while a provider is in use — how the stand-in's "only while a provider is in use" is met, since sources cannot be removed. Stand-in (product owner), answers AR-6.
- Menu-bar tasks count follows the personal provider list whatever workspace is active — stand-in (product owner), answers CR-001.
- The provider section at the top of the existing Tasks tab, with `settings.meetings` owning task settings, over a second Settings › Tasks — where the choice lives. Gate stand-in, answers AR-7.
- Provider tasks only in the personal workspace, over every workspace — where provider tasks show. Gate stand-in, answers AR-8.
- Connect-made tasks not yet in the provider are hidden while it is in use, over showing them beside the provider's list — the sync slice sends them, and showing both breaks "one list" (story D12). Gate stand-in.
- Meeting pages show provider tasks by `meetingId` and the review badge counts the list in use, over keeping Connect's tasks there — what other task readers show with a provider.
- Open tasks counts all open provider tasks, over only due today and overdue — what the stat means with a provider.
- Every provider task goes in To do, over mapping columns — Tasks layout before sync.

## Known gaps and risks

- Tasks created in Connect (by hand or from meetings) while a provider is in use are kept but not shown until the sync slice sends them (follows from D12).
- On a flaky connection the list can switch between the provider's and Connect's on each round.
- The deadline and the background round interval set how fast a change in Todoist shows up.
- Unverified: how many HTTP requests Todoist 1.1.0's `list` makes (it pages `/tasks`) and Todoist's per-user limit (believed to be about 1,000 requests per 15 minutes). At one read a minute, that limit holds below about 60 pages per read. The plan checks both before fixing the cadence.
- Unverified: whether Todoist's `due.date` carries a time for timed tasks. The mapping takes the date part either way.
