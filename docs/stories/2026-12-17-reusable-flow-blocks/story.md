# Reusable flow blocks: tracked items, channel reads, relevance and a composed briefing — Story

**Date**: 2026-12-17
**Status**: Approved
**Architecture review**: intent, 2026-12-17, 4770bac21e28
**Ticket**: —

---

## Context

- Workflows on this branch already have: mail filters (recipient, subject-only keywords), outcomes with one Decide per mail, plugin checks, held reply-all with a real Outlook @mention, a step-pipeline editor with "Describe the flow" and "Help me write", and templates (09:00 Daily plan, Daily chats digest, SLA watchdog).
- A conversation's only memory across runs is the last run's outcome. "Unanswered" means only "my message is newer"; there is no notion of who else answered, no state per conversation, and no working hours (weekdays are hard-coded in two places).
- Channels are synced only when named exactly; a name pattern silently matches nothing at sync. Each channel keeps 25 posts and 25 replies per post, so a run cannot read a channel in full over a period; chat reads (up to 20 chats, 1–7 days) exist for chats only.
- Matching by meaning exists only inside Communication Rules (a topic check). Every Claude task shares two slots; background runs go one at a time.
- Workflows read one knowledge folder through the reply skill-pack setting, separate from the folders the Knowledge plugin already holds. Replying to a channel post from the Inbox fails because the Inbox always prepares a chat reply. Tasks can be created only by report workflows, not by outcomes, and are never closed by a flow.
- The Inbox shows one lane per item with no tags; the menu-bar count and a JS parity fixture depend on how lanes are chosen.

---

## Complexity

**Size**: XL (29/36) · **Recommended flow**: split into children (see children/)

New per-conversation state across Inbox, Today and the menu-bar count, new Graph channel discovery and full reads, a batched model check, and four templates on top: more than one sprint.

**Children** (delivery order):
1. [Channel blocks](children/channels/story.md) — L, sdlc-standard
2. [Tracked items: lifecycle, stages, Inbox and Today](children/tracked-state/story.md) — L, sdlc-standard
3. [Response limits in working hours](children/working-hours/story.md) — L, sdlc-standard (depends on 2)
4. [Outcome actions: tasks and who sends](children/outcome-actions/story.md) — L, sdlc-standard (depends on 2)
5. [Matching, relevance and reusable checks](children/relevance/story.md) — L, sdlc-standard
6. [Composed briefing and four templates](children/briefing-templates/story.md) — M, sdlc-standard (depends on 1–5)

---

## Story

**As a** Connect user who handles recurring requests and conversations in mail, Teams chats and channels, **I want** general building blocks — follow a conversation through stages, read and filter channels, time limits in working hours, tasks from outcomes and a briefing that gathers everything — that I can combine into my own flows **so that** Connect keeps track of what needs me without one-off features for each kind of request.

---

## Background

People bring their own ways of working: approving budget requests, answering clients in support channels, skimming community chats for the questions that matter, starting the day with one briefing. Today each would need a custom feature. These blocks make them configurations: four ready-made templates (budget requests, client support channels, relevant-only channels, morning briefing) show how, and any user can adjust them or build others from the same blocks.

---

## Acceptance Criteria

**Tracked items (D1, D3)**

- [ ] AC1: Given a workflow with tracking on and stage labels set (for example "needs you" → "waiting for the operator" → "set"), when it matches a conversation, then that conversation becomes a tracked item in the flow's first "needs us" stage, once per conversation, and a new message in it updates the same item instead of adding another.
- [ ] AC2: Given a tracked item, when the user replies, when the other side replies, when someone on the flow's "our side" list replies after the other side's latest message, or when a message contains one of the flow's closing phrases (for example "budget set"), then the item moves to the stage the flow names for that event; a short acknowledgement ("thanks", "ok") does not reopen it, and a message that leaves an item done (a closing phrase, a thanks) never starts a new outcome draft.
- [ ] AC3: Given a tracked item, when the user looks at the Inbox, then its row shows a badge with the flow and stage, its lane follows the stage kind (needs us → Needs reply, or Critical when the flow says so; waiting → Waiting; done → leaves the lanes), and a "Tracked" filter lists all tracked items grouped by flow (mockup-options.html, Q1, option C).
- [ ] AC4: Given tracked items that need the user or are overdue, when the user opens Today, then a compact Tracked section lists them per flow, and each opens its conversation.
- [ ] AC5: Given a tracked item, when the user moves it to another stage or marks it done by hand, then that choice wins over the flow until a new message arrives, and it applies everywhere: the Inbox lane, Today's Tracked section, the menu-bar count, pending notifications and the linked task.
- [ ] AC6: Given a tracked item a manual Inbox lane override exists for, when lanes are worked out, then the manual override wins, then tracked stages, then today's rules; the menu-bar count includes tracked items that need the user, counted once per conversation.

**Response time in working hours (D4)**

- [ ] AC7: Given working hours set in Settings (days and start/end times, in the workspace time zone) and a flow with a response limit (for example 4 working hours), when a tracked item needs us, then its row shows "<time> left", amber under 30 minutes, and "Overdue <time>" in red after the limit, counting working hours only from the arrival of the message that made the item need us, not from when the flow matched it (mockup-options.html, Q2, option A).
- [ ] AC8: Given a tracked item within 30 minutes of its limit, and again when it becomes overdue, when that moment comes, then the user gets one notification each time, and none outside working hours.
- [ ] AC9: Given a message that @mentions the user in a watched conversation, when the flow says mentions count at once, then the item needs us immediately regardless of the other filters.

**Channels**

- [ ] AC10: Given a flow that names channels by pattern (for example "name ends with support") in chosen teams, when Connect syncs, then every joined channel whose name matches is watched, a newly created matching channel is picked up on the next catalog refresh, and the editor lists the channels the pattern matches now.
- [ ] AC11: Given a flow that reads chosen channels or chats over a period (for example the last day), when it runs, then it reads every post and reply in that period from Microsoft 365, not only the synced cache, within a stated cap per run (for example 200 posts per channel); when a channel is cut at the cap, the digest names that channel and the time it was read up to.
- [ ] AC12: Given a post in a channel, when the user replies to it from the Inbox, then the reply is posted in that channel thread (today it fails).

**Matching and relevance (D5)**

- [ ] AC13: Given a flow with pattern filters (regular expressions on subject, body or sender), when a message arrives, then it matches only when the patterns match, at no AI cost; an invalid pattern is refused when the flow is saved.
- [ ] AC14: Given a flow with "match by meaning" turned on (off by default) and a short description with up to five examples, when messages pass the flow's other filters, then the cheapest model judges them in one batch after the sync, each message once per flow version, below the user's own drafts in priority and within an hourly cap shown in Settings; when the cap is reached, the remaining messages wait for the next hour.
- [ ] AC15: Given a relevant-only flow over a set of channels or chats with a description of what matters (and optionally knowledge pages to match against), when it runs, then it keeps only the posts that match, and its digest leads with the links shared (title and one-line preview) and lists the kept posts per channel (D2).
- [ ] AC16: Given a relevant-only flow with "Also show in the Inbox" on, when a post is kept, then it appears in the Inbox as FYI tagged with the flow's name, and the flow can be set to add a tracked item when a kept post needs an answer.

**Reusable checks (D10)**

- [ ] AC24: Given the check library, when the user adds a check to a workflow, then they can pick a generic check type — pattern present or absent (regular expression), required field present, personal data found, or a custom check in plain words — configure it, and give it a name; its result (pass, fail with the reason) reaches the Decide step and shows on the approval and in the run log.
- [ ] AC25: Given a set of configured checks saved under a name (for example "Budget request fields"), when the user builds another workflow, then they can pick that set as is or copy and change it; changing a saved set shows which workflows use it.
- [ ] AC26: Given only free checks (pattern, required field, personal data) on a workflow, when it runs, then no AI cost is spent on checks; a custom plain-words check uses the cheapest model and only on messages that passed the filters.

**Who sends (D11)**

- [ ] AC27: Given a conversation a workflow tracks and a Communication Rule on Auto for it, when a new message arrives, then the rule prepares a draft for approval instead of sending, and the tracked item and its time chip stay visible.
- [ ] AC28: Given an outcome whose send mode is "Send automatically", when that outcome is chosen, then its reply goes out through the Autopilot checks and caps (settle time, hourly cap, collision check) without waiting for approval, the run log and the tracked item record it, and a reply the checks hold back waits for approval instead; "Ask me" is the default for every new outcome.

**Tasks and knowledge**

- [ ] AC17: Given an outcome that says "add a task", when that outcome is chosen, then a Connect task is created linked to the conversation, and it is completed when the tracked item reaches done; no task is duplicated for the same conversation.
- [ ] AC18: Given the Knowledge plugin holds one or more folders, when a workflow ticks "Knowledge", then it can read those folders (the user picks which), without a separate vault setting; an existing workflow's vault becomes the matching Knowledge folder pick and the old vault read is no longer offered.

**Briefing (composition)**

- [ ] AC19: Given a briefing workflow with sections chosen from flows (for example Critical ← budget requests, Clients ← client channels, Relevant ← relevant-only flows) and from existing reads (Needs reply, Tasks due, FYI, group chats digest), when it runs, then each item appears in exactly one section (the first that claims it), sections with nothing are left out, and it covers everything since the previous briefing (first run: 24 hours, at most 7 days).

**Templates and worked examples**

- [ ] AC20: Given the template list, when the user starts a new workflow, then four templates are offered — Budget requests, Client support channels, Relevant-only channels, Morning briefing — each pre-filled with the blocks above and editable; "Describe the flow" can produce the same shapes. Client support channels replaces the SLA watchdog template; an existing SLA watchdog workflow keeps working unchanged.
- [ ] AC21: Given the Budget requests template, when a matching mail arrives, then the flow runs its saved check set (code format by pattern, amount, period and owner as required fields, owner approval as a plain-words check), chooses approve-and-@mention-the-operator, ask for missing details, or ask the owner to approve, holds the reply for approval, and tracks the item needs you → waiting for the operator / waiting for the requester → set; an item set without the user's approval is flagged. There is no automatic approval.

**Negative and limits**

- [ ] AC22: Given Microsoft 365 refuses channel access (no admin consent), when a flow names channels, then the editor says channel flows can't run here and the flow saves without them; nothing fails silently.
- [ ] AC23: Given a flow that only tracks and marks (no reply, report or Claude step), when it matches, then no Claude run starts.

---

## Out of Scope

- NG1: The CodeMie project-check plugin, and Todoist (an optional plugin that may mirror Connect tasks later).
- NG2: The full Flows redesign (merging Workflows and Communication Rules, sharing flows as plugins); its ideas are used here as blocks.
- NG3: Any automatic approval of a request (a flow never approves on the requester's behalf).
- NG4: The multi-turn chat builder.
- NG5: Changing Communication Rules' own topic check (it keeps its own per-message calls; the new hourly cap covers workflow meaning matches only).

---

## Decisions

- D1: How do tracked items model state? → One fixed lifecycle (needs us → waiting on them → done, plus overdue) with labels and transitions each flow sets — user.
- D2: Where do relevant-only results go? → A scheduled link-first digest to Today and Reports, with an optional switch to put each kept post in the Inbox as FYI and to track ones that need an answer — user.
- D3: Where do tracked items show? → Inbox badge, lane by stage, "Tracked" filter, plus a Tracked section on Today (mockup-options.html, Q1, option C) — user.
- D4: How does a response limit show? → Row chip "<time> left" / amber / red "Overdue", working hours only, notification at 30 minutes left and at overdue (mockup-options.html, Q2, option A) — user.
- D5: How is matching kept cheap? → Pattern (regex) filters are first-class and free; matching by meaning is optional per flow, off by default, uses the cheapest model, only on messages that passed the filters, batched after sync with an hourly cap — user.
- D6: Where do flow state and tasks live? → In Connect (tracked items, Connect tasks); Todoist stays an optional plugin — user.
- D7: Working hours → one workspace setting (days, start, end, time zone) used by every flow, with an optional per-flow override; free-slot proposals use it too, and tracked-item notifications go out only inside working hours — proposed by PO: one place to change, matches the Settings time zone already used by schedules (architecture review).
- D8: Who is "our side"? → An optional list per workflow, set only when that workflow needs it, picked from known people (address or Teams user); no shared list in Settings — user.
- D10: Reusable checks? → Yes: a library of generic, customizable checks a workflow picks and configures, never tied to one flow — pattern present/absent (regular expression), required field present (value extracted from the message), personal data found (PII), and a custom check written in plain words (judged by the cheapest model, only when picked). A named set of configured checks can be saved and reused by any workflow; budget checks are just one such set — user.
- D11: Who may send on their own? → In a conversation a workflow tracks, Communication Rules never send on their own; they draft for approval. A workflow itself may be automated: an outcome's send mode can be set to "Send automatically", which goes through the existing Autopilot checks and caps; "Ask me" stays the default — user.
- D9: Existing auto-send paths (workflow auto-confident replies, Communication Rules auto mode) are left as they are — proposed by PO: "no automatic approval" refers to approving requests, not to these opt-in send modes.

---

## Open Questions

- None
