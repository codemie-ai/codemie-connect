# Response limits in working hours — Spec

**Date**: 2026-12-18 · **Story**: ./story.md (child "working-hours" of docs/stories/2026-12-17-reusable-flow-blocks) · **Size**: L (21) · **Branch**: feat/flow-blocks · **Builds on**: tracked-state (docs/superpowers/tasks/2026-12-17-flow-blocks-tracked-state/spec.md)

## Intent

A user who promises answers "within 4 working hours" has no way to see or be warned about that promise today:
- there is no working-hours setting;
- weekdays are hard-coded in the free-slot logic (`prompts.rs:28-29`, `slots.rs:60`) and in Today's free time (`ui/workspace/view-today.js:108-109`);
- the only wait limit is a wall-clock `unansweredMins` from 5 to 720 minutes (`rules.rs:860`).

This child adds:
- working hours;
- a response limit for each flow on tracked items, shown as a time chip;
- two notifications, one at 30 minutes left and one at overdue;
- an @mention switch that puts a conversation in "needs us" at once.

It also takes on two follow-ups deferred from tracked-state:
- CR-017: overdue items in Today's Tracked section;
- the notification half of CR-008: pending notifications follow a manual stage.

Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.

## Approach

1. **Working hours setting.** Settings gains working hours: days, a start time and an end time, with the start before the end on the same day. The time zone is the existing `Settings.time_zone` (`models.rs:273`). The default is Mon–Fri 09:00–18:00, the same as today's free-slot hours. Free-slot proposals and Today's free time ("free until", "Workday over") read this setting instead of their constants, so with the default nothing changes. `settings_update` validates working hours natively, as it already validates the time zone (`mod.rs:2098-2102`).
2. **Per-flow fields.** Three optional fields go on the flow's `track` block:
   - a response limit, in working minutes;
   - an override of days, start and end, in the same time zone;
   - a "mentions count at once" switch.
3. **One working-time function in Rust.** It takes the hours in effect (the flow's override, else the setting) together with the resolved zone. Given a clock start and a limit, it returns the due moment and the moment 30 minutes before it. It also returns the working spans (start and end of each working window) between two moments.
   - It steps window by window up to a hard horizon of 3 years. When no working minute exists (for example, days emptied by hand), it returns "no deadline", and the item gets no chip and no notification.
   - It is the only working-time logic. The window does no zone arithmetic: it sums the projected spans (item 5).
4. **When the clock starts: one stored field, one reader.**
   - `tracked_item` gains an optional `needsUsSince`. The `tracked.rs` mutators write it wherever the shown stage's kind changes into needs us from another kind:
     - for a message, the time the message arrived;
     - for a manual move, the current time.

     A move from one needs-us stage to another, or a later message from the other side, never writes it.
   - Undoing an Inbox Done keeps the clock the item had before the Done.
   - One `tracked::clock_start(item, flow)`, next to `current_stage` (`tracked.rs:310`), is the only reader. When the field is absent it falls back to `stage_since`, so no stored item needs migrating.
   - The limit applies only while the current stage is a needs-us stage that is not hidden. A waiting or done stage, manual or not, stops it.
5. **Projection.**
   - Next to `trackedStage`, rows in tracked conversations gain stable fields:
     - `trackedDueAt`;
     - `trackedClockStart`, for the hover in AC3;
     - `trackedSpans`, the working spans from the clock start to 7 days past the later of the due moment and the projection time.
   - These fields are added only when the flow has a limit. The window works out "left" and "overdue" by summing how the spans overlap with the current time.
   - Lanes, `attention_count` and `attentionMessages` do not change: an overdue item stays in Needs reply.
   - A change to working hours or to the time zone forces the full-snapshot reset, because settings are not an Inbox kind (`changes.rs:20-29`). A change to a flow's `track` already does so (tracked-state).
6. **Notifications come from a deadline check, not queued future jobs.**
   - Once a minute, on the worker's own timer and not the sync round, a check goes through each open, shown, needs-us item that has a limit. It computes the two moments from `clock_start` and the hours in effect now.
   - It enqueues an ordinary `notification` due now only when all of these hold:
     - a moment has passed;
     - the current time is inside working hours;
     - focus and quiet hours are off;
     - for "near", the item is not already overdue.
   - The job's key is `tracked:<connection>:<conversationKey>:<dueAt>:near|over`. Because job keys are unique (`repository.rs:143`), the key is the "already sent" marker. A changed deadline gives a new key, so a changed limit, new hours or a restarted clock are warned about again.
   - Nothing is enqueued for "near" when the limit is 30 minutes or less.
   - A deadline exactly at the end of a working window (14:00 + 4 h = 18:00) is sent if the check runs within 5 minutes after it, otherwise at the next start of working hours.
   - `deliver_notification` and the job store are unchanged.
   - Tracked notifications of one flow and one moment kind share a `payload.notificationKey` (`mod.rs:2701-2702`), so many threads falling due together show as one updating OS entry.
7. **Mentions.**
   - The switch uses the trigger's existing mention predicate (`mentionsMe` or a name alias, `rules.rs:1761`), so there is one meaning of "mentions me".
   - With the switch on, `trigger_fires` (`rules.rs:1729-1763`) accepts a mentioning message even when the keyword or sender filters would reject it. The flow's chosen channels, chats and surface still apply. Because `opens_tracked` is `trigger_fires`, the message opens the item and is offered to the flow's run under tracked-state's rules (AC4 there).
   - In `classify` (`tracked.rs:494`), a mention from anyone but the user is checked after an acknowledgement and a closing phrase, and before our side. It moves the item to the first needs-us stage, so an our-side colleague who @mentions the user hands the thread to them.
   - The clock starts only when the item was not already in needs us (item 4).
   - The switch is rejected on a mail trigger, because mail never sets `mentionsMe` (`graph.rs:2223`).
8. **Today.** Today's Tracked section lists overdue items first, each with its red chip. The tile reads "N need us · M overdue" (mockup-options.html, Q2, option A).

Rejected:
- Overdue moving an item to Critical (mockup option B).
- Limits on waiting stages.
- A time zone for each flow.
- Queuing future notification jobs when an item enters needs us. They get lost when the deadline changes, nothing gates them on working hours, and they crowd Activity.
- Working out the clock start again from `stage_since` and `manual_at` in each reader.
- A JS copy of the working-time math.

## Acceptance criteria

- AC1: Given working hours in Settings (days, start and end in the workspace time zone) and a flow with a response limit, when a tracked item needs us, then its row shows "<time> left", amber under 30 minutes, and red "Overdue <time>" after the limit. The time is counted in working hours from the arrival of the first message that made the item need us, not from when the flow matched it. (story AC7)
- AC2: These cases set the deadline as follows:
  - A later message from the other side while the item still needs us does not move it.
  - A manual move into needs us starts the clock at that moment.
  - A manual Done followed by a new message from the other side starts the clock at that message, so the item is not overdue on arrival.
  - Undoing an Inbox Done keeps the clock the item had before.
- AC3: Overdue time is working time. Hovering the chip shows "Due <time>: <limit> working hours from <time>".
- AC4: Given a tracked item within 30 minutes of its limit, and again when it becomes overdue, the user gets one notification each time, and none outside working hours.
  - A moment that passes while the app is closed, or while focus or quiet hours are on, is sent at the first check after that ends, inside working hours.
  - "30 min left" is never sent once the item is overdue.

  (story AC8)
- AC5: No notification is sent when, at the check, the item is no longer in needs us, is hidden, or its deadline has changed. (tracked-state CR-008, notifications)
- AC6: Given a flow with "mentions count at once" on:
  - A message that mentions the user in a conversation the flow watches puts the item in needs us right away, even when the keyword or sender filters would skip it. This holds for a message from an our-side colleague too.
  - The clock starts from that message only when the item was not already in needs us.
  - An acknowledgement that mentions the user does not reopen the item.

  (story AC9)
- AC7: Today's Tracked section lists overdue items first with their red chip, and its header counts both the items that need us and the overdue ones. (tracked-state CR-017)
- AC8: A flow's own override of days, start and end replaces the workspace hours for that flow only.
- AC9: Free-slot proposals, Today's free time and "Workday over" all use the workspace working hours (days, start and end). With the default Mon–Fri 09:00–18:00, weekday free slots are unchanged; on days outside working hours (weekends by default) Today shows no free time and "Workday over" — decided by the user at code review, 2026-12-21.
- AC10: Validation names the field for each of these, both in the editor and natively in `settings_update`:
  - a limit outside 15 to 2400 working minutes;
  - no working days;
  - a start that is not before the end;
  - a limit or mention switch on a flow without `track`;
  - the mention switch on a mail trigger.
- AC11: Saved settings, workflows and tracked items without the new fields load, behave and serialize exactly as before. Rows without a limit carry no new fields. The existing parity and contract fixture cases pass unchanged. New fixture cases inject the current time.
- AC12: Working-time tests cover:
  - a span across a night and a weekend;
  - a daylight-saving change;
  - a start before, inside and after working hours;
  - the 30-minute boundary;
  - a deadline exactly at the end of a working window;
  - hours with no working minute.

  Tests use `FakeRunner` and fakes. Nothing sends real mail, Teams messages or OS notifications.
- AC13: The chip, the Today section and the menu bar update without a reload after a manual stage change, a change to a flow's limit, or a change to working hours or the time zone. The chip refreshes at least once a minute while the window is open.

## Non-goals

- Everything the parent story lists as out of scope, and the other children's criteria. (story NG1)
- The linked task following a manual stage (CR-008, task half). That belongs to the outcome-actions child.
- Response limits or chips on waiting or done stages.
- Overdue changing the lane, the menu-bar count or the Critical lane, or creating incidents or reminders.
- A separate time zone for working hours or for each flow.
- Working hours that run past midnight, and holidays.
- Changing the `unansweredMins` trigger or the SLA watchdog template.
- Working hours suppressing notifications other than tracked ones.

## New data shapes

These are added only when used. One `WorkingHours` type serves both Settings and Track:

```
WorkingHours: { "days": [1..7], "start": "HH:MM", "end": "HH:MM" }
settings.workingHours: WorkingHours            // default Mon–Fri 09:00–18:00
automation.track += { "limitMins"?: 15..2400, "workingHours"?: WorkingHours, "mentionsAtOnce"?: true }
tracked_item += { "needsUsSince"?: <epoch> }    // absent → stageSince
projected rows (tracked, flow with limit): "trackedDueAt", "trackedClockStart", "trackedSpans": [[start, end], ...]
```

Contracts that change: the settings fixtures, `automation*.json`, `automation-describe.json` (key-parity test `describe.rs:1119`) and the snapshot or delta fixtures that carry tracked rows. The editor gains the three fields on the Track step. Settings gains a Working hours section.

## Decisions

- Count the limit from the first message that needs us, with follow-ups not moving the deadline, over restarting on each follow-up. Q1 asked which. The AC7 wording was followed over the mockup's 14:10 numbers. — product-owner stand-in, answers Q1
- A mention puts the item in needs us at once, bypassing keyword and sender filters, with the usual limit running from it, over making it due at once. Q2 asked which. AC9's wording was followed over the complexity file's "due at once" paraphrase. — product-owner stand-in, answers Q2
- Free-slot proposals use the working-hours setting, over keeping their constants. (story D1: parent D7)
- One workspace setting with an optional per-flow override. (story D1: parent D7)
- The Settings time zone is used, over a separate working-hours or per-flow zone.
- The default is Mon–Fri 09:00–18:00, matching today's free-slot hours, over the worked example's 09–19 (a flow override can set that).
- The override covers days, start and end only, over also allowing a time zone.
- The start is before the end on the same day, over shifts that run past midnight.
- The limit applies to needs-us stages only, over waiting stages too.
- The limit runs from 15 to 2400 working minutes, over no bounds.
- No "30 min left" notification is sent when the limit is 30 minutes or less, over sending one right away.
- Overdue time is shown in working time, over wall-clock time.
- A stored `needsUsSince`, written by the `tracked.rs` mutators and read only by `clock_start`, over working the clock start out from `stage_since` and `manualAt` in each reader. — product-owner stand-in, answers AR-2
- Undoing an Inbox Done keeps the earlier clock, over restarting it. — product-owner stand-in, answers AR-2
- A once-a-minute deadline check that enqueues notifications due now, keyed by the due moment, over queuing future jobs when an item enters needs us. — product-owner stand-in, answers AR-1
- A deadline at the very end of a working window is sent within a 5-minute grace, else at the next start of working hours, over sending it outside hours.
- Focus and quiet hours delay a tracked warning until they end, over dropping it as other notifications are dropped today. — product-owner stand-in, answers AR-5
- Rows carry stable `trackedDueAt`, `trackedClockStart` and `trackedSpans`, and the window sums the spans, over minutes left frozen at projection time. — product-owner stand-in, answers AR-3
- Projected spans for the window, over a JS working-time copy checked by a parity fixture.
- A change to working hours or the time zone forces the full-snapshot reset, over a settings-only delta. — product-owner stand-in, answers AR-3
- Overdue items go first in Today's Tracked section, over a separate Overdue section.
- An acknowledgement that mentions the user stays a non-event, over a mention always winning.
- A mention bypasses the keyword and sender filters but not the flow's channel, chat or surface selection, over a mention anywhere.
- The mention switch reuses the trigger's `mention_or_name` predicate (`mentionsMe` or a name alias), over a second `mentionsMe`-only predicate. — product-owner stand-in, answers AR-4
- A mention-opened item is matched by `trigger_fires` and so is offered to the flow's run, over opening the item without a run. — product-owner stand-in, answers AR-4
- In `classify`, a mention from anyone but the user comes after an acknowledgement and before our side, over our side closing a mention. — product-owner stand-in, answers AR-4
- The mention switch is rejected on mail triggers, over a switch that never acts there. — product-owner stand-in, answers AR-4
- Today's free time and "Workday over" read the working-hours setting, over keeping their own 09:00–18:00. — product-owner stand-in, answers AR-6
- One `WorkingHours` type for Settings and Track, passed with the resolved zone, over two literals.
- The working-time function has a 3-year horizon and returns "no deadline" when no working minute exists, over an unbounded loop.
- Tracked notifications of one flow and moment kind share one OS entry, over one entry per thread.
- CR-008's task half goes to the outcome-actions child, over building it here.

## Open risks

- Up to one minute of delay before a warning, the length of the check's cadence. The worker timer's actual period is not verified.
- The check is a pass over open items with a limit every minute, under the repository lock. It is bounded by the horizon, but its cost with many items is not measured.
- Daylight-saving and boundary cases have no existing test pattern.
- The mention switch also counts name aliases, as the existing trigger filter does, so a message that only names the user counts.
