# Telling calls apart — design (2026-12-15)

An addendum to `2026-12-11-meeting-recording-design.md` and the Record now addendum.

## Why

The owner tested on 2026-12-15. A recorded calendar meeting ended about 30 minutes early. Connect then filed the next call under it.

- 11:01:32: Teams let go of the mic, and the meeting was over.
- 11:01:40: Teams took the mic again for the next call. That was within the 10 s rejoin grace, so the tracker kept one call. The recording would have run on into the next call; the owner stopped it by hand at 11:01:37.
- 11:07:58: Record now. The call was still "the meeting's", and the meeting was still on the calendar until 11:30. So the part went into that meeting.

Connect matched calls by time only. The Teams call window tells them apart: its title names the meeting or the chat, and its timer starts at zero for a new call. Echo works the same way: a call is a calendar meeting's only when its window names that meeting.

## Decisions (owner, 2026-12-15)

1. **Record now while a meeting is on: read the call, ask if unsure.** Connect reads the Teams call window.
   - Its title names the meeting: the call records into that meeting.
   - Its title names something else (people, a chat, Meet now): a new call, named from the window, with its people.
   - Connect can't tell (Zoom, Meet, a window it can't read) and a calendar meeting is on now: a small chooser asks, "new call" or the meeting.
2. **Call end: the Teams window tells calls apart.** Connect still stops about 12 s after Teams lets go of the mic. A call taken within that time is a rejoin only when the window shows the same call. Otherwise the recording ends at the hang-up, and the new call is a call of its own. A recording also ends when the window moves to another call while the mic stays held.
3. **Killed AI runs say so.** A run killed by a signal Connect didn't send now gets its own message: "Claude was stopped by another program on this computer, such as security software." The class is still `failed`. The log keeps the exit status and the end of the error text.
4. Validation includes a test copy built on this Mac (an app build, not the full test suite) and real Teams calls by computer use.

## Behaviour

The window is read only while the reader may read Teams at all: the "follow Teams' mute" or "read names" setting is on. Reading it means one search of Teams' windows, capped near a second, done with no recorder lock held. A read that fails is "unknown"; unknown always keeps today's behaviour.

1. **Call start.** The window's title and timer join the calendar match (`matching::meeting_for_call`, title and `began`):
   - A title naming a meeting on at the time: that meeting.
   - A title naming none of them: `Other`, a call of its own, titled from the window with " | Microsoft Teams" taken off, and its people kept.
   - Unknown: time only, as before.
2. **Rejoin.** Teams takes the mic again after a release of at least 2 s, inside the grace. The window is read:
   - the title is the same, or unknown: the same call, as before;
   - the title differs: a new call, unless the timer says the call began before the release (the compact view of the same call). The old call ends at the release, closing its recording there. The new call starts now under the call-start rules.
3. **Window switch while recording.** While a Teams call's part records, its reader re-reads the window. When the title differs from the call's **and** the timer says the call began after the part started, the call changed. The part closes when the new call began, and the new call starts. A title change alone never cuts: Teams' compact view keeps the timer.
4. **Record this call (a Teams call on).** The call's window is read again.
   - The window confirms a meeting or names another call: as matched.
   - An arm's meeting (Join & record): as matched.
   - Unknown, with a calendar meeting on now: ask.
   - Otherwise: as matched.
5. **Record now (no Teams call).**
   - A calendar meeting on now (from 10 min before its start until its end): ask.
   - None: a new call, as before.
   - The rule "the last Record now meeting still on is a second part of it" becomes part of asking.
6. **Asking.** The op answers `{choose: {call, meetings: [{id, title, start, end}]}}` instead of starting. The window shows "What are you recording?" with one button for the new call, one per meeting and Cancel. The choice is sent again as `meetingId`, or as `asNew: true` (a new ad-hoc call). From the tray, the window comes forward with the same chooser (`recording:choose`).

## Not in scope

- No stop at the scheduled end: meetings run over.
- No join-link or Graph lookups of the call.
- The reader's budget and hold-offs are unchanged.
