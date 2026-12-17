# Channel blocks: Inbox channel reply, channels by name pattern, full channel and chat reads — Spec

**Date**: 2026-12-17 · **Story**: ./story.md (child "channels" of docs/stories/2026-12-17-reusable-flow-blocks) · **Size**: L (21) · **Branch**: feat/flow-blocks

## Intent

Channel flows (the client-support and relevant-only templates come later) need three things. They must see every relevant post. They must watch channels by a name rule rather than exact picks. And the user must be able to answer a channel post where it was asked. Today:
- the Inbox prepares a chat reply for channel posts, so the reply fails (`ui/workspace/app.js:2877`; `actions.rs:485-530` already has `channel_reply`);
- a name in `trigger.channels` matches at run time (`rules.rs:1361`) but is never synced (`graph.rs:2083-2134`);
- the channel list is fetched only when it is missing (`graph.rs:822-831`);
- sync keeps 25 posts and 25 replies (`graph.rs:35`).

Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.

## Approach

Build on what exists rather than adding new parallel mechanisms:
1. The Inbox chooses `channel_reply` for channel posts, using the existing channel-post test (`twin-model.js` `isChannel`, or one shared helper) rather than a third inline check.
2. **One channel selector** in `automations/rules.rs` decides which channels a trigger covers. It is built from the typed trigger (`channels` plus `channelPatterns`) and answers three questions:
   - Does it cover a given team, channel and name? This is run-time matching. It means "any channel Connect watches" only when both lists are empty.
   - Which catalogued channels does it resolve to? This is the watched set.
   - Does it need the catalog? It does when it has a name rule, a plain name or a team-only entry.

   `watched_channels_for_connection` reads automations through the typed trigger and this selector. It stops reading the raw JSON. The name comparison lives only in the selector.
3. **Catalog refresh.** Before the sync round resolves the watched set, it asks whether any enabled selector needs the catalog. If one does, it refreshes the catalog when it is missing or older than `CHANNEL_CATALOG_MAX_AGE` (1800 s, a new constant beside `CHANNEL_DISCOVERY_RETRY`, `graph.rs:43-44`), even when the watched set is empty. A refresh merges per team: a team whose channel list failed keeps its earlier entries.
4. **One "Teams conversations I choose" read.** It generalises `automations/chats.rs`; it is not a copy. `read.chats` and the new `read.channels` are read by the same reader with:
   - one period (`chatsDays`, 1–7);
   - one cap rule;
   - one picture budget (8 per run) and one character budget;
   - one coverage vocabulary. Existing unprefixed chat ids keep their meaning; channel lines are keyed `channel:<team>:<channel>`.

   Each line carries its thread root, keyed like the Inbox conversation key `channel:{team}:{channel}:{root}` (`graph.rs:2046`). The only new Microsoft code is one channel fetcher beside `chat_messages_since` (`graph.rs:1169`). A later move to delta paging would touch only that fetcher.

Rejected:
- reading channels from the sync cache (capped at 25/25);
- refreshing the catalog every sync round (one call per team, up to 100, every round);
- wildcard or regex name rules (regex belongs to the relevance child's message filters);
- adding name rules to `graph.rs`'s raw reader beside `channel_matches` (two copies of the comparison);
- a separate channel Read item with its own period, caps and coverage.

## Acceptance criteria

- AC1: Given a Teams channel post in the Inbox, when the user replies, the review is prepared as `channel_reply` and the reply goes into that post's channel thread. Without the "Reply in Teams channels" (`channel_send`) permission, the error names that permission (`actions.rs:568-575`), not chat send. (story AC12)
- AC2: Given a workflow trigger with a channel name rule (one or more chosen teams plus "name starts with / ends with / contains / is" and text, ignoring case), when Connect syncs:
  - every catalogued channel in those teams whose name matches is watched, together with exact picks and with no duplicates;
  - the flow fires only on the channels its selector covers;
  - a trigger with only name rules never fires on other watched channels.

  A plain channel name already saved in `trigger.channels` is resolved only when it matches exactly one catalogued channel, or one within the teams of the trigger's exact picks. Otherwise it is not watched, and the editor shows it as an "is" rule that asks for teams. Name rules, plain names and team-only entries together add at most 20 channels per account. Channels past the cap are not watched. (story AC10)
- AC3: While at least one enabled workflow's selector needs the catalog, the channel catalog is refreshed when missing or older than 1800 s, before the watched set is resolved and even when it is empty. A new matching channel is therefore watched by the next sync after that refresh. With no such workflow there is no extra refresh. The flow editor's refresh button picks up new channels at once. When a refresh adds a channel to a rule's matches, the user gets one notification naming the channel and the flow. (story AC10)
- AC4: The flow editor shows, under each name rule, the channels it matches in the current catalog. If it matches none, it says so. It also marks channels left out by the 20-channel cap. (story AC10)
- AC5: A workflow can read up to 20 chosen conversations (chats and channels) over the one period of 1–7 days. At run start it reads every post and reply created in that period from Microsoft, including new replies to threads whose first post is older (that post is shown as context). Bounds per conversation:
  - at most 300 messages, newest kept (the chats' current 6 × 50);
  - for a channel, at most 40 Microsoft calls (root pages plus reply fetches).

  The whole read stops after 120 s. Claude sees the chosen conversations within one shared 60,000-character budget (`context.rs:561`). A channel Microsoft refuses is read as its error. Signing out, going offline or throttling stops the run, as for chats. (story AC11)
- AC6: A conversation is cut when its read stops early. That happens at the message cap, the call budget, the deadline, or when the character budget drops lines. The run then stores a cut line naming the conversation, the time of the oldest line shown and the reason. The report (when the flow writes one) and the run log render it, written by Connect and not by Claude. Coverage records only the lines shown. Lines dropped before the oldest line shown are knowingly skipped by later runs, and the cut line is how the user learns of them. (story AC11)
- AC7: Given Microsoft refused channel access for the connection, when the user edits a flow that names channels, the editor shows "Channel flows can't run here" and names each channel pick and name rule that saving will remove. Saving rechecks the stored refusal, then removes them and keeps the rest of the flow. The Communication Rules dialog shows the same notice for channel targets. If channels were simply never turned on, the flow editor offers to turn them on, as the rule dialog does today (`automations-controller.js:929-941`). (story AC22)
- AC8: All tests use Graph endpoint fakes, `FakeRunner` and the browser fake. No test or verification step sends real mail or real Teams messages, and the `live_*` tests are not part of this work. The browser fake learns `channel_reply` and `channel_send` (`ui/test/browser/workspace-e2e.mjs:476`).
- AC9: A workflow that reads channels or watches channels by a name rule accepts only "ask for approval" or "draft only" as its reply or post mode. Validation refuses `auto_confident` and any other automatic send mode for it, naming the field.

## Non-goals

- Everything the parent story lists as out of scope, and the other children's criteria. (story NG1)
- An "any team" option for name rules.
- Regular expressions or wildcards in channel names.
- Name rules for Communication Rules channel targets. A later change can call the same selector.
- Name rules in the Read item (it reads exact picks only). A later change can call the same selector.
- Raising the sync cache's limits or storing read channel history.

## New data shapes

Additive fields, omitted when empty so older records stay byte-stable:

```
trigger.channelPatterns: [{ "teams": ["<teamId>", ...], "match": "starts_with"|"ends_with"|"contains"|"is", "text": "<1-100 chars>" }]
read.channels: ["<teamId>:<channelId>", ...]   // counts toward the 20 chosen conversations; period is read.chatsDays
automation_run.readCuts: [{ "conversation": "<chat id | channel:<team>:<channel>>", "label": "<team · #channel | chat title>",
                            "readBackTo": <epoch secs>, "reason": "cap"|"calls"|"deadline"|"budget" }]
```

The channel refusal is stored once per connection and capability, next to the granted permissions. It is set only by a permission error after the memberOf fallback, or by a declined channel consent. Any later successful channel listing clears it.

Validation names the field, as `invalid_at` does (`rules.rs:499`). Contract fixtures `automation*.json`, `automation-run-*.json` and `automation-describe.json`, plus the builder schema (`describe.rs`, key-parity test at `describe.rs:1119`), change with them.

The flow editor gains a channel picker (trigger picks, name-rule teams, Read-item picks) and a refresh. Both reuse `channelChoices` (`view-automations.js:978`) and `sources_more`, moved into a shared helper, and replace the free-text field (`view-automations.js:2203`).

## Decisions

- Teams plus "starts with / ends with / contains / is" text, ignoring case, over wildcard or regex names — product-owner stand-in, answers Q1.
- Name rules limited to chosen teams over also offering "any team" — product-owner stand-in, answers Q1.
- Catalog refresh every 1800 s while a selector needs the catalog, over every 6 hours or every sync round — product-owner stand-in, answers Q2.
- Remove refused channel picks on save, after a notice naming them, over keeping them switched off — product-owner stand-in, answers Q3.
- Flows that read or watch channels by a name rule allow only approval or draft modes, over keeping automatic posting — user, answers AR-3.
- A notification when a refresh adds a channel to a rule's matches, over a run-log line only.
- One channel selector in rules.rs used by matching and by the watched set, over name rules added to both modules separately.
- One conversation read for chats and channels, over a copied channel read.
- Channels share `chatsDays` over a separate `channelsDays` (no case needs different periods).
- A cap of 300 messages per conversation for chats and channels, over a separate 200-message cap for channels.
- 40 calls per channel and a 120 s deadline for the whole read, over an unbounded read.
- One shared 60,000-character budget, with dropped lines named and knowingly skipped, over recording them as covered silently.
- Include in-period replies to older threads over reading only threads that start in the period.
- A fixed cut line written by Connect over leaving the cut to Claude's wording.
- The cut line also covers chats over channels only.
- Saved plain names resolved only when unique or within the trigger's picked teams, over resolving them across every team.
- At most 20 channels added by rules and plain names per account, over no limit.
- Team-only trigger entries are watched within that cap, over leaving them matched but unsynced.
- "Refused" means Microsoft said no, over also counting "never turned on".
- The refusal is stored per connection and read by flows and Communication Rules, over an in-memory flag for flows only.
- The Read item takes exact channel picks over also taking name rules.

## Open risks

- Not yet known: whether Microsoft's channel-message list filters by date, and whether delta returns roots that only gained replies. The check is a call-recording Graph fake plus one read-only run against a test tenant. The 40-call budget and 120 s deadline keep the read bounded either way.
- Each catalog refresh costs one call to list teams plus one per team (up to 100) every 30 minutes while a selector needs the catalog.
- Not verified: how a declined channel consent is recorded today.
- The outcome-actions child adds "Send automatically" for outcomes (parent D11). AC9 must hold for flows that read or watch channels.
