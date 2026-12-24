# Architecture review: Reusable flow blocks (story)

## Verdict

Yes, the story solves the problem it was written for. Its criteria give any user the blocks for request, channel-watch, relevant-only and briefing flows, and none of the findings below shows a reachable path to wrong data, a breach or a flow that cannot work. The recommendation is **approve**. Still, ten medium points should be settled in the story before it moves on. Each one is a one-line edit. Most of them come from new blocks placed beside mechanisms Connect already has, where the story does not say what happens to the old one. One of them (AR-10) needs an answer from the requester. Only the intent lens was in this profile, so confidence is medium.

No common root: the findings share a theme (a new block beside an old one, with the old one left undecided), but each has its own fix and no single decision would remove them together.

## Findings

**AR-1 (medium). A tracked stage is a second state the user can set on a conversation, beside the Inbox's own lane choice, and the two manual moves disagree.**
The user drags a tracked client question to Done in the Inbox. The row leaves the lane, but Today's Tracked section still lists it, the menu-bar count still includes it, an Overdue notification arrives later, and its linked task stays open. It comes from D3 (user): "Inbox badge, lane by stage, Tracked filter", together with AC6's order "the manual override wins, then tracked stages". The Inbox lane follows the Inbox decision, while Today, the count, notifications and task closing follow the stage. Fix: in AC5, say that moving a tracked row in the Inbox *is* the manual stage move, and drop the separate override for tracked rows from AC6.

**AR-2 (medium). Every later message in a tracked thread re-runs the flow's Decide step and can hold a new reply.**
The operator writes "budget set". The item moves to "set", and a few minutes later a draft asking the requester for missing details waits in approvals for a request that is already closed. The requester's "thanks" can do the same. It comes from the previous story's D14 (a new message in an answered thread runs the workflow again once the 10-minute cooldown has passed), which this story leaves in force for tracked flows. Fix: in AC2, say that a message which only moves a tracked item's stage starts no outcome run.

**AR-3 (medium). The response limit does not say when its clock starts, and matching by meaning can run hours after a message arrives.**
A budget request found by meaning waits two hours behind the hourly cap. It then either shows the full four hours although the requester has already waited two, or shows up already red, so the 30-minutes-left notification never comes. It comes from D4 and D5 (both user). Fix: in AC7, say the limit counts from arrival, and that a late match with under 30 minutes left gets its notification when it is matched.

**AR-4 (medium). The period read of a channel has a cap with no value and no sign when a run hits it.**
On a busy support channel, the relevant-only digest and the morning briefing look complete, but posts past the cap were never read, and a question meant for the user is missing without any notice. Fix: state the cap in AC11, and have the digest name each channel that was cut and the time it was read back to.

**AR-5 (medium). A Communication Rule in Auto mode can answer a tracked channel thread and take it out of Needs reply.**
A client asks a question in a support channel that also has an Auto rule. The Twin posts an answer as the user, the tracked item moves to "waiting for the client", and the user never sees the question or a time chip for it. It comes from D9 (PO): "Existing auto-send paths ... are left as they are". The previous story's rule that the workflow wins over a Communication Rule covers mail only. Fix: add to D9 that a conversation a flow tracks is skipped by Auto mode (drafted for review instead) on mail, chats and channels alike. Whether "no auto-approval" was meant to cover this is a question for the requester (see Open questions).

**AR-6 (medium). Matching by meaning becomes a second classifier beside the topic check in Communication Rules, and NG5 keeps that check with no reason given.**
The user sets the hourly matching cap in Settings and expects it to limit what matching costs. Communication Rules still judge every message separately, one uncapped call at a time, in the same background queue. Beyond that, nothing changes for the user; the cost is two prompts and two cost controls to keep in line. It comes from NG5 (no reason, no owner) beside D5 (user). Folding the topic check in later is a code change with no stored data to move, so waiting makes it only a little dearer. Fix: give NG5 its reason, or narrow it so the topic check calls the new matcher with its topics as the description.

**AR-7 (medium). The working-hours response limit sits beside the wall-clock "unanswered" trigger and the SLA watchdog template, and nothing decides what happens to them.**
A user with both the SLA watchdog and the new Client support channels template gets two alerts for the same client message, on two different clocks. One comes after 30 minutes at night or on a Sunday, even when a colleague on the our-side list has already answered. AC20 also does not say whether the four new templates join or replace the ones offered today. Fix: add a decision on the unanswered trigger (use working hours and the our-side list when its workflow tracks, or keep it as is, with the reason), and say in AC20 whether SLA watchdog stays, is rebuilt on a response limit, or is retired.

**AR-8 (medium). Workflows can now read the Knowledge plugin's folders, and the story does not say what happens to the knowledge vault that saved workflows already carry.**
After the update, a workflow that read the user's notes through the old vault setting either shows two knowledge options in the editor, or quietly runs without its folder. Fix: in AC18, say that an existing vault becomes the matching Knowledge folder pick and the old vault read is no longer offered.

**AR-9 (medium). Working hours become a third time window, beside quiet hours and the free slots that are fixed to Monday to Friday.**
A user who works Sunday to Thursday sets that in Settings. Tracked items count on those days, but the free slots Connect proposes stay Monday to Friday. It comes from D7 (PO). Fix: in D7, say that free slots use the setting, and that a tracked-item notification goes out only inside working hours and outside quiet hours.

**AR-10 (medium, needs the requester). Reusable instruction packs, one of the capabilities the task asked for, have neither a criterion nor a non-goal.**
A user building a second request flow has to retype the field checks they wrote for budget requests. The requester cannot tell from the story whether shared checks were dropped on purpose. Question for the requester: should shared instruction packs ship in this story? Then add a criterion, or an out-of-scope line.

## For the plan

- The Inbox reply box needs a prompt to grant channel-send permission. Today's prompt only knows Teams chat and Outlook, and it would label channel sending "Reply in Outlook". The browser test fake also needs the channel reply permission (AC12).
- Recognise short acknowledgements and closing phrases with a phrase list, not a Claude run, so a flow that only tracks keeps AC23's promise. Test that such a flow starts no Claude call.

## Also noted

- The four new templates sit beside "09:00 Daily plan & prep" and an older hidden "Morning brief" with almost the same name. AC20 can say which briefing template is offered.
- AC6 puts tracked stages ahead of "today's rules", and today the first of those rules sends automated senders to Low. A tracked request sent from a form address therefore leaves Low. That is probably intended, and a word in AC6 would confirm it.
- The Flows design spec is still marked "awaiting approval", while this story realises its Track, Mark and Meaning ideas in a different shape. A note in the spec pointing here would stop a later reader taking its shapes as the plan.
- The per-outcome send setting kept by the previous story "so a later story can automate trusted ones" stays unused under NG3, and no later story owns it.
- The technical analysis lists the old "Morning brief" as an offered template, though Workflows no longer shows it. It also leaves out that the unanswered trigger already backs the SLA watchdog, and that the re-run on each new message is a recorded decision (previous story D14).

## Decision register

**Reconsider:** none.

**Acceptable, with a risk:**
- NG5 (topic check unchanged; not marked who decided). It bears on the purpose: it keeps an older matcher beside the new one for the same need. The PO should state the reason (AR-6).
- Kept without a decision: the wall-clock, own-reply-only "unanswered" trigger and the SLA watchdog. This bears on the purpose: two meanings of "waited too long" (AR-7).
- D3 (user): adds a second state the user can set, which Today, the count and tasks read (AR-1).
- D7 (PO): a third time window (AR-9).
- D9 (PO): the reason holds, but channels have no precedence rule (AR-5).
- NG2 (user): the full Flows redesign is parked with no owner.
- The previous story's D14: re-running on each new message does not suit tracked threads (AR-2).

**Sound:** D1, D2, D4, D5, D6, D8 (user); NG1, NG3, NG4 (user); background Claude work running one at a time (code), which AC14's "below the user's own drafts" relies on.

## Open questions

1. Should shared instruction packs for field checks ship in this story, or be named out of scope? (requester)
2. Did "no auto-approval" mean only approving requests, as D9 reads it, or also that nothing is ever sent unreviewed on a conversation a flow tracks? (requester)
3. Is the SLA watchdog template kept, rebuilt on a response limit, or retired?

## Not verified

- Whether Microsoft 365 lets a channel's posts and replies be read by time for AC11, or a period read means paging back from the newest. A measured read of a busy channel against the cap would decide it.
- Whether the hourly meaning cap keeps up with the number of matching messages. A day's count of messages that pass each flow's filters would decide it.
- How AC2 spots a short acknowledgement without a Claude run (see "For the plan").
- The design and runtime lenses were not in this profile. Not reviewed: how tracked items are stored and how lane order changes reach the parity fixture, the Microsoft 365 load of period reads, the notification timer across restarts and sleep, and the trust boundary for channel text and link previews fed to the matcher.
