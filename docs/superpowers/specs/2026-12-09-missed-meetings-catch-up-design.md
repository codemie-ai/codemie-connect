# Catch up on meetings Connect missed — design

Date: 2026-12-09 · Status: draft for approval · Area: `src-tauri/src/workspace/meetings/`, `ui/workspace/` (Meetings page)

## Why

On Dec 8 Connect didn't run at all (no log lines, no synced records, no jobs that day). All 12 Teams meetings of that day stayed unchecked, and on Dec 9 they show as "Nobody transcribed this meeting" with only *Import file*, although Teams has the transcripts. The round only asks Teams about a meeting from 5 minutes after its start until 2 hours after its end (`round.rs::checkable`, `transcripts.rs::STOP_AFTER`), and only while Connect runs.

The same happens on a larger scale after a vacation: two weeks away, laptop closed, and on return the person wants to go through the meetings they missed, pick the ones that matter and get them into Knowledge.

Knowledge (the `obsidian` plugin, 1.3.1) only hears about a meeting when notes are written (`minutes_written`); a saved transcript alone doesn't reach it. Saving a transcript is a couple of Graph calls and a folder on disk; making notes is a Claude run. So the cheap step can be automatic and the costly step is the person's choice.

## Goals

- Every Teams meeting whose check window passed while Connect wasn't watching is checked once Connect watches again, whatever the length of the gap (a night, two weeks), and its transcript saved when Teams has one.
- The person picks, in one dialog, which transcripts without notes get notes, and where the notes go in Knowledge.
- A meeting Connect never checked says so and offers *Check now*, at any age.

## Non-goals

- No setting for a look-back period. Catch-up runs from the moment Connect last watched (the person's own call: "from last sync").
- No new automatic notes. Automatic notes keep their rules: within 2 days of the end (`notes_job.rs::AUTO_WINDOW`), or when the meeting's own switch asks.
- No change to the normal 2-hour watch, its 25-per-round limit or its slot keys.
- Calendar backfill only for a gap. The part of a gap before the regular sync's window (7 days before the 1st of the current month) is refreshed once, at most 124 days of it, before the gap is caught up (§2). Nothing older, and nothing outside a gap.
- No catch-up card on Today, no new sidebar count. Caught-up transcripts count in Needs you as every transcript without notes does.

## Anti-goals

- A catch-up must never start a Claude run the person didn't choose (a rule or a meeting switch that already asks for notes counts as a choice, as today).
- The first run after this ships must not check every meeting back to Oct 26: meetings from before Connect watched aren't "missed".
- A gap must be caught up exactly once: not lost when Connect quits halfway through, not queued twice.

## Approaches

**What is automatic.** (1) Save every missed transcript, the person picks which get notes — *chosen*: the list already shows which meetings Teams transcribed, and nothing costly runs unasked. (2) The person picks first, then Connect checks only those — dropped: picking blind, since nobody knows which meetings were transcribed until Connect asks Teams.

**How Connect knows what it missed.** (a) Store when Connect last watched Teams, per account; a gap catches up the meetings whose window closed in it — *chosen* (the person's suggestion). (b) A look-back setting (e.g. 24 h) — the person's first idea, dropped: wrong for a two-week vacation and one more setting to tune. (c) Treat every ended Teams meeting without a record as missed — dropped: on first run it backfills everything since Oct 26.

**Where the picking happens.** (A) A picker dialog, opened from a catch-up line and from Needs you — *chosen*: rows stay free of controls, as the calmer Meetings page decided. (B) Checkboxes in the Needs you card's rows — dropped: puts controls back into rows and changes the list's keyboard and click behaviour.

## Design

### 1. When Connect last watched

- Per connection, a cursor (`cursors` table, resource `meetings-watch`) holds JSON `{"watchedAt": <unix s>, "waiting": {"from", "to"} | null, "gaps": [{"from", "to", "at", "count"}, …]}`. `waiting` is a gap found but not yet caught up (§2); `gaps` are the last 10 caught-up gaps that had at least one missed meeting, newest last. A gap with no missed meeting isn't kept.
- The round writes `watchedAt = now` whenever it gets past its guards (account connected, calendar and transcripts permitted, personal workspace active and bound to the account). To keep writes few, it writes when `now - watchedAt >= 60`. Time spent signed out or with transcripts off is therefore a gap too, and is caught up when they're back. Signing out deletes the account's cursors (`purge_connection`) and its meeting records, so a new sign-in starts as a new account.
- **First round without the cursor** (the first run after this ships, and a new account): a one-time look back over the last 14 days. Every Teams meeting (as in §2) that ended in that time, whose window is over and that has **no meeting record at all** (Connect never checked it), is caught up as one gap `{from: now - 14 days, to: now}`. Meetings from before Connect watched and meetings it did check aren't touched, and nothing older than 14 days. For this account that catches up Dec 8 (and any other unchecked day in the two weeks) by itself.

### 2. Catching up a gap

- **Finding a gap.** When a round sees `now - watchedAt > 2 × slot length` (`checkEveryMin`, so 10–60 min), it writes `waiting = {from: watchedAt, to: now}` (or widens an existing `waiting`: earliest `from`, latest `to`) together with `watchedAt = now`. Connect is watching again from here; only the gap is left to catch up.
- **Waiting for the calendar.** The round catches up `waiting` only once the account has synced since the gap ended (`Connection.last_sync > waiting.to`, set by `graph.rs` when a sync round succeeds). The meetings round runs before the first sync after a start or a wake (`mod.rs::background_round`), so without this wait it would read the calendar from before the gap and skip meetings created or moved meanwhile; a sync that succeeds also means the network is back. When the gap starts before the regular sync's window, that sync never reads its older part: the round first queues one `calendar_window` refresh of it (key `calendar-window:catch-up:<to>`, at most 124 days, ending where the regular window starts; `waiting.windowQueued` marks it queued) and waits until that job ends. A refresh that fails (offline) lets the gap go with what the calendar has.
- **Missed meetings.** Events with a Teams link, not all-day, cancelled or declined (as `checkable`, without its time test), whose window closed inside the gap — `from < end + STOP_AFTER <= to` — and whose meeting record is absent or in `upcoming`, `pending` or `none`. Also, from the gap's end to the round that catches it up, meetings with no record at all: the sync after the gap brought them in only once their window had closed, so the normal round no longer checks them. Meetings whose window is still open are left to the normal round.
- **Queueing.** All missed meetings are queued at once (no `ROUND_LIMIT`) as `transcript_check` jobs keyed `transcript_check:missed:<meetingId>:<to>` with payload `{meetingId, title, missed: {from, to, at}}`. The jobs, `waiting = null` and the new entry in `gaps` (`{from, to, at: now, count}`) are written in one transaction, so a crash leaves either all of it or none of it.
- The same round's give-up loop (`pending` → `none` two hours after the end) skips the meetings it just queued.
- **Load.** The job runner's existing pacing and `throttled` handling apply. If it would run a two-week batch (~100 checks) all at once, the jobs get staggered `due_at` — builder's call after reading the runner.

### 3. The check and the save of a missed meeting

- `run_transcript_check` works as today; with `missed` in the payload it also writes `missed: {from, to, at}` on the meeting record (camelCase, kept by later writes). Nothing found → `none` (the window is over); found → `available` and its save queued; refused → `blocked`.
- Catch-up checks are background work: `claim_ready` takes `transcript_check:missed:` jobs after everything the person asked for (with automation runs) and runs two at most at once, so a backlog after a long break never fills the worker pool.
- **A missed check that didn't get through** (`throttled`, `offline`, `provider`, `needs_login` — e.g. one 429 in a large batch makes `graph.rs::check_backoff` fail the rest as `throttled`) leaves the record `none` with that error and `missed` set. The round checks such a meeting again in its next slot (`transcript_check:missed:<meetingId>:<slot>`), for a day after `missed.at`, as it does for failed saves. Until then the UI shows it as still being checked, not "Nobody transcribed". After the day it reads as a meeting Connect never checked (§5), with *Check now*.
- A save that fails with a reason that passes (`throttled`, `offline`, `provider`, `needs_login`) is tried again by the round for a day after `max(end, missed.at)` instead of after the end (`round.rs::retry_due`), so a caught-up meeting from two weeks ago isn't given up on at once.
- After the save, plugins hear `transcribed` as today.

### 4. The snapshot

- The snapshot adds `meetingsWatch: {watchedAt, waiting, gaps}` for the connected account (`null` without one).
- The meeting record gains `missed`. Contract fixtures for meeting records and the snapshot are regenerated and committed with the change.

### 5. A meeting Connect never checked

- `meetingState` (UI) and the explanation box (`view-meeting-tabs.js`) tell `none` after a check from `none` without one: a Teams meeting that ended with no record, a record whose `checkedAt` is before its end, or a missed check whose retries ran out (§3). These say "Connect wasn't watching when this meeting ended" with **Check now** (primary) and *Import transcript file*. A real `none` keeps "Nobody transcribed this meeting".
- **Check now** also shows in the list's primary action for that case. Native already accepts `meeting_check` at any age.

### 6. The catch-up line on the Meetings page

One line above the Needs you card for the gaps the person hasn't closed yet: every entry of `gaps` with `at` after the window preference `codemie.meetings.gapSeen` (like `codemie.meetings.hidden`), shown as one span from the earliest `from` to the latest `to`. Closing it sets `gapSeen` to the newest `at`. So a lunch break or a night after a vacation widens the line instead of replacing it, and the vacation's meetings stay in the picker's first group until the person closes the line.

```
While checks run:  Catching up on 12 meetings from while Connect was off (Dec 8, 08:00 – Dec 9, 10:44)…
Done:              Connect was off Dec 8, 08:00 – Dec 9, 10:44 · found transcripts for 5 of 12 meetings   [Choose notes]  [×]
None found:        Connect was off Dec 8, 08:00 – Dec 9, 10:44 · found no transcripts in 12 meetings · 1 couldn’t be read   [×]
```

- **Found, not had.** The line says what Connect found. Meetings it couldn't read (Teams refused this account, or the check never got through and stopped retrying) are counted apart ("· 1 couldn’t be read"), as the meeting detail tells blocked from no transcript.

- **Which meetings.** Those whose record has `missed.at` after `gapSeen`.
- **"Catching up…"** while any `transcript_check` or `transcript_download` job for one of them is queued or running, or `waiting` is set, and only while reading transcripts is on (native doesn't catch up while it is off). Otherwise the line is done. This goes by jobs, not counts, so a check that never writes a record (the event gone, a job cancelled) doesn't keep it spinning.
- **The total** ("of 12") is the sum of the gaps' `count`.
- **Choose notes** shows while at least one of them has a transcript without notes and isn't hidden: the picker takes its meetings from the Needs you card, which leaves hidden meetings out. The counts include hidden meetings.
- **Times:** a span shorter than a day shows times; a longer one shows dates only.

### 7. The picker dialog: "Make notes for…"

```
Make notes for…
  Missed while Connect was off                         [All] [None]
  [x] Slow horses sync          Mon, Dec 8, 09:30 · Meeting notes
  [x] CodeMie: Daily sync       Mon, Dec 8, 10:30 · Short summary
  Earlier without notes                                [All] [None]
  [ ] AI/Run planning           Thu, Dec 4, 14:00 · Meeting notes
  …
  Knowledge vault: [Work ▾]   (or "Don't send to Knowledge")
                                         [Cancel]  [Make notes for 2]
```

- Lists the Needs you card's transcripts without notes (`available` / `downloaded`, not running, not paused, hidden meetings and the search left out — the same set `makeAll` uses today), newest first, in two groups: the missed meetings of the line (§6), then the rest.
- Opened from *Choose notes*: the missed ones ticked. Opened from the Needs you card, whose "Make notes for N" becomes "Make notes…": all ticked, so one more click keeps today's behaviour.
- Each meeting uses its own template (`resolveTemplate`), with tasks, as a batch (`batch: true`) — what `makeAll` does today.
- **The vault select** first shows "Each meeting's own vault": nothing is sent, and native picks as today (`notes_job.rs` order: job, meeting, rule, Settings' default). Picking a vault, or "Don't send to Knowledge" (`off`), sends it as `knowledgeVault` with every picked meeting's notes. That is the person's explicit choice for this batch, so it wins over meeting and rule vaults, as the job's value does in native today. Native's order doesn't change.
- **No default vault.** This account has no default vault set, so "Each meeting's own vault" sends notes without a meeting or rule vault nowhere. When that applies to any picked meeting, the dialog says so under the select ("3 of these won't go to Knowledge: no vault set"). The select remembers the person's last pick (window preference `codemie.meetings.batchVault`). With no Knowledge plugin installed the select doesn't show. Without a vault list (the lookup failed) a remembered *Don’t send to Knowledge* still goes with every meeting, so native never falls back to the default vault against that choice.
- Submit closes the dialog and shows one batch toast, as `makeAll` does.

## Calls made after the builder check (the designer's, for the person to check)

1. A missed check that fails for a reason that passes is retried for a day, like a save (§3).
2. Catch-up waits for the first successful sync after the gap (§2).
3. The first run looks back 14 days for meetings Connect never checked, so Dec 8 is caught up by itself (§1).
4. Gaps the person hasn't closed add up into one line instead of replacing each other (§1, §6).
5. The dialog's vault select sends nothing by default; a vault picked there wins for that batch (§7).

## Left to the builder

- The exact 60 s write throttle and gap threshold, if the round's timing suggests better ones.
- Staggering `due_at` for large catch-ups (§2).
- How the vault list is loaded for the dialog (reuse `loadKnowledge`).
- Copy details, keyboard handling and focus in the dialog, following the existing modals.
- Which existing tests to extend: `meetings/tests.rs`, the round's tests, the meetings model/controller tests and the Meetings browser checks.
