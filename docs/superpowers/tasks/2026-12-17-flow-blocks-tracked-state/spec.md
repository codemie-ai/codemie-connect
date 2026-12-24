# Tracked items: lifecycle, stages, Inbox and Today — Spec

**Date**: 2026-12-17 · **Story**: ./story.md (child "tracked-state" of docs/stories/2026-12-17-reusable-flow-blocks) · **Size**: L (22) · **Branch**: feat/flow-blocks

## Intent

Workflows that handle conversations needing several replies have to follow each conversation until it is finished. Today the code gives them almost nothing to do that with:
- the only memory a conversation has is the last run's outcome (`context.rs:488`);
- "answered" means only that my message is the newest (`engine.rs:483`);
- the `automation_state` record has no per-thread state (`rules.rs:364`);
- every Inbox row (one per message) gets a single lane from a fixed chain (`inbox.rs:353-433`);
- the menu-bar count is `attention_count` (`inbox.rs:497`), kept equal to `selectors.js` `attentionMessages` by `ui/test/fixtures/attention-parity.json`.

This child adds a generic Track block that any workflow can use. Later children build on it: working hours, outcome actions, briefing and templates.

Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.

## Approach

1. **Track block on the workflow.** An optional `track` field on `Automation` (`rules.rs:32`) holds:
   - ordered stages, each with a label and a kind (needs us, waiting or done);
   - the stage each event moves the item to: my reply, their reply, an our-side reply, a closing phrase;
   - an "our side" list and the closing phrases;
   - an "anyone may close" switch (off by default);
   - a flag that sends needs-us items to Critical.

   Tracking is allowed on the `mail_from`, `chat_from` and `channel_message` triggers only.
2. **One stored tracked item per conversation.**
   - **Key and scope.** The item is a new `tracked_item` record. Its id and `conversationKey` are `prompts::conversation_key` (`prompts.rs:715`), the key that outcome memory, the cooldown, `held_back` and `automation_run.conversationKey` already use. It is never keyed by `inbox::thread_key`. Like `decision` records, it carries `connection_id` and `workspace_id` (`mod.rs:3620-3624`), and readers keep only the current connection's items.
   - **Creation.** One function, `open_tracked(flow, conversationKey, at, sourceId)`, creates the item in the flow's first needs-us stage. The sync pass calls it for a matching message, beside `engine.rs:549` `automations_after_sync`. Creation ignores the cooldown, the hourly cap (`rules.rs:10-11`) and Claude.
   - **No backfill.** The first-sync baseline applies, so a conversation is tracked only from messages that arrive after tracking is on.
   - **Ownership.** `tracked_owner(conversationKey)` answers which flow owns a conversation. Later children, and the Twin's deferral, read ownership only there; `workflow_claims` stays per round, for outcome runs.
   - **Moves.**
     - Every later message in the conversation moves the item, even one that does not pass the trigger's filters.
     - Each conversation's new messages are applied in `(at, id)` order.
     - A message is not an event when its `at` is earlier than the item's `lastMessageAt`, or its id equals `lastSourceId`. A pruned message that comes back, or a round processed twice, therefore moves nothing.
3. **Events.** One pure function of item, flow and message sorts each new message, checking in this order:
   1. **Acknowledgement**, judged by the existing `twin/triage.rs:279` `is_pure_ack`, made crate-visible. This is no event: no stage change and no run.
   2. **Closing phrase.** It counts only:
      - in a message from me or from someone on the flow's our-side list, unless the flow turns on "anyone may close";
      - in a message that asks no question (no `?`).
   3. **Mine** (`isMine`): my reply.
   4. **Our side**: from someone on the our-side list, newer than the other side's latest message.
   5. **Theirs**: from anyone else.

   **Text read.** The function reads the message's own text, never the raw preview. For mail, that is the text before the first quoted-history marker or signature delimiter (or the own text read on demand, `message_text.rs`).

   **Our-side matching.** A mail matches on address. A Teams message matches only on `fromId`, through one `person_matches` helper. `MessageIn::from_record` gains `from_id`. The display-name `sender_matches` (`rules.rs:1621`) is never used for this.
4. **One current-stage function.** Native `tracked::current_stage(item, flow, now) -> {stageId, kind, hidden}` resolves the stage:
   - the manual stage when set, otherwise the flow's stage;
   - `hidden` when the flow is switched off, when the item has been done for more than 7 days, or when it has been open with no new message for 30 days.

   It is called where `inbox::load_inputs` builds the projection inputs. Its result is written onto the projected rows as `trackedItemId`, `trackedFlow`, `trackedStage` and `trackedKind`. Everything reads only these row fields, never `tracked_item` directly:
   - the badge, the Tracked filter and Today;
   - `attention_count` and `attentionMessages`;
   - the later children (working hours, outcome actions).
5. **Inbox projection.** Untracked rows keep today's chain unchanged, and `thread_key` is unchanged. A row belongs to an item when `conversation_key(row)` equals the item's key.
   - **Which row carries the lane.** Only the row named by the item's `lastSourceId` carries the stage's lane: needs us → `reply` (or `critical` when the flag is set), waiting → `waiting`, done → no lane. Older rows keep today's lane.
   - **Which Inbox state still wins.** An Inbox decision on the row wins only when it is newer than the item's `openedAt` and `manualAt`.
   - **Inbox actions.** On a tracked conversation, Inbox Done sets the item's manual stage to the first done stage, and Inbox Waiting sets it to the first waiting stage. Both actions also do what they do today.
   - **Counting.** Both counts take a tracked row by its stage kind, keyed by its conversation key. They ignore `threadAnswered`, `isMine` and `acknowledgedAt` for that row.
   - **Critical is display only.** A tracked-critical row gets `criticalRule: "tracked:<flowId>"` and is left out of incident and reminder creation (`mod.rs:2831-2854`) and out of the Critical-trigger set (`engine.rs:673-677`). The reason: alerts and reminders would bypass the working-hours child's rules, and a tracked-critical flow could feed itself.
6. **Runs. One order per sync round.**
   1. A separate pass, outside `message_matches`, applies every new message of every tracked conversation to its item.
   2. The set of conversations whose item does not end the round in a needs-us stage is passed into `match_event_batch` (`rules.rs:1699`).
   3. The matcher drops those sources on all three offer paths: the new message, the held-back re-offer (`rules.rs:1855-1890`) and the unanswered re-offer (`rules.rs:1847`). It does so before any cooldown or cap is counted and before anything is held back.

   One predicate, `runs_claude()` (true when the prompt is non-empty or any deliver option or outcome is set), is shared by:
   - validation: the prompt is required only when the predicate is true (`rules.rs:932-937`);
   - the run gate;
   - the editor;
   - the builder schema.

   A track-only flow never starts a run.

Rejected:
- deriving the stage from messages on every projection (a first match and a manual stage both need stored memory);
- keeping the stage in Inbox decisions (those are per message and set by the user);
- free stages with no kind (lanes and the count need the kind);
- one item per flow and conversation (two badges, two stages);
- keying the item by `inbox::thread_key` (every path it joins uses `conversation_key`);
- each reader re-applying "manual or flow stage" itself (four copies, and the counts drift).

## Acceptance criteria

- AC1: Given a workflow with tracking on and stage labels set (for example "needs you" → "waiting for the operator" → "set"), when it matches a conversation, then that conversation becomes a tracked item in the flow's first "needs us" stage, once per conversation, and a new message in it updates the same item instead of adding another. (story AC1)
- AC2: A conversation is owned by one flow: the one whose match came first.
  - A tie in the same sync round goes to the flow whose name sorts first, ignoring case, then by id. This is the order the workflow list shows.
  - A second flow that matches an owned conversation creates no item, shows no badge and never moves its stage.
  - Deleting the owner, or turning its tracking off, releases the conversation. A switched-off owner keeps it.
- AC3: Given a tracked item, a message moves it to the stage the flow names for that event:
  - when the user replies;
  - when the other side replies;
  - when someone on the flow's "our side" list replies after the other side's latest message;
  - when a message from the user or from someone on the "our side" list contains one of the flow's closing phrases (for example "budget set") and asks no question, or a message from anyone does when the flow's "anyone may close" switch is on.

  A short acknowledgement ("thanks", "ok") does not reopen it, and a message that leaves an item done (a closing phrase, a thanks) never starts a new outcome draft.
- AC4: A tracking flow with Claude steps starts a run only when its item ends the round in a needs-us stage. This holds for new messages, held-back re-offers and unanswered re-offers alike. A dropped source uses no cooldown or cap and is not held back.
- AC5: Our-side people are picked from people known from mail (`automations/known.rs:38`) and from people already seen posting in synced Teams chats and channels, collected on demand in `automation_describe`. A mail matches on the address, a Teams message only on `fromId` (`graph.rs:2273,2312`). Two Teams posters with the same display name but different ids are told apart. No new Microsoft permission is asked for.
- AC6: Given a tracked item, when the user looks at the Inbox, then its row shows a badge with the flow and stage, its lane follows the stage kind (needs us → Needs reply, or Critical when the flow says so; waiting → Waiting; done → leaves the lanes), and a "Tracked" filter lists all tracked items grouped by flow (mockup-options.html, Q1, option C). (story AC3)
- AC7: Given tracked items in a needs-us stage, when the user opens Today, a compact Tracked section lists them per flow, and each one jumps to its conversation in the Inbox.
- AC8: Moving a tracked item by hand:
  - The user moves it to another stage, or marks it done, from its Inbox badge or the Tracked filter. Inbox Done and Waiting on a tracked conversation do the same, to the first done or first waiting stage.
  - That choice wins over the flow until the next message that is not an acknowledgement.
  - It applies to the Inbox lane, Today's Tracked section and the menu-bar count.
  - It is its own workspace operation, taking only `{itemId, stageId | done}`. Rust checks that the stage exists in the owning flow, writes only `manualStageId`, `manualAt` and `doneAt`, and fences on `expected_revision`, under the `workspace_request` caller check. `STATE_LOCK` is taken before the repository, as in `automation_op` (`engine.rs:739-741`).
- AC9: Given a tracked item a manual Inbox lane override exists for, when lanes are worked out, then the manual override wins, then tracked stages, then today's rules; the menu-bar count includes tracked items that need the user, counted once per conversation. (story AC6) Only an override newer than the item's `openedAt` and `manualAt` counts as one here.
- AC10: Given a flow that only tracks and marks (no reply, report or Claude step), when it matches, then no Claude run starts. (story AC23)
- AC11: Validation names the field when any of these fails:
  - stages: 2 to 8, at least one needs-us and one done, unique ids, labels of 1 to 40 characters;
  - every transition names an existing stage;
  - closing phrases: at most 10, each 1 to 100 characters;
  - our side: at most 20 people;
  - tracking on any trigger other than the three allowed.

  A track-only flow saves without a prompt and with nothing to deliver.
- AC12: Saved workflows without `track`, and Inbox rows in untracked conversations, behave and serialize exactly as before. The existing parity fixture cases pass unchanged.
- AC13: Tests use `FakeRunner`, Graph endpoint fakes and the browser fake. Nothing sends real mail or real Teams messages.
- AC14: Two cases leave the stage unchanged:
  - a pruned message re-added in a later round;
  - a round processed twice.

  Messages arriving in one round are applied in `(at, id)` order.
- AC15: New parity-fixture cases, passing in both Rust and JS:
  - a manual needs-us stage after my own reply counts once;
  - Inbox Done on a needs-us item drops it from the count and from Today;
  - an acknowledged tracked-critical row still counts while its stage needs us.
- AC16: A manual stage change, a flow switched off, tracking turned off and the 7-day deletion all update the window's lanes and badge without a reload, matching the menu bar.

## Non-goals

- Everything the parent story lists as out of scope, and the other children's criteria. (story NG1)
- Pending notifications and the linked task following a manual stage. The working-hours and outcome-actions children add both, and both must read the row fields from Approach 4.
- Per-outcome "after this reply, move to" stages. The outcome-actions and briefing-templates children (Budget template) can add them later as an optional field.
- Response limits, overdue chips and working hours (working-hours child). Overdue items in Today's Tracked section arrive with that child.
- Tracking conversations from before tracking was turned on.
- Looking up Teams identities for mail contacts, or any new directory permission.
- Several flows tracking one conversation.
- Changing `inbox::thread_key` or how existing Inbox decisions are stored.
- Critical alerts, reminders or Critical-trigger runs for tracked items.

## New data shapes

These fields are added only when used, so saved records stay byte-stable:

```
automation.track: { "stages": [{ "id": "<id>", "label": "<1-40>", "kind": "needs_us"|"waiting"|"done" }],
                    "onMyReply": "<stageId>", "onTheirReply": "<stageId>",
                    "onOurSideReply": "<stageId>", "onClosingPhrase": "<stageId>",
                    "ourSide": [{ "name": "...", "address": "<email>?", "userId": "<teams id>?" }],
                    "closingPhrases": ["..."], "anyoneMayClose": false, "critical": false }
tracked_item (id = conversationKey; connection_id, workspace_id set):
              { "automationId", "conversationKey", "stageId", "stageSince", "openedAt",
                "lastMessageAt", "lastSourceId", "title", "channel",
                "manualStageId"?, "manualAt"?, "doneAt"? }
projected message rows (tracked conversations only):
              "trackedItemId", "trackedFlow", "trackedStage", "trackedKind"
```

When a transition is not set, it defaults to the first stage of the matching kind: my reply → waiting, their reply → needs us, our-side reply → done, closing phrase → done.

**`stageSince`** is the `at` of the message that moved the item into a stage of a different kind. It does not change on a move between two stages of the same kind or on an acknowledgement. A manual move sets only `manualAt`.

**Retention and cleanup.**
- Done items stay in the Tracked filter for 7 days after `doneAt`, then are deleted. This deletion runs on every sync round, outside the new-message block (`engine.rs:599`), so a quiet account is cleaned up too.
- An open item with no new message for 30 days is hidden from lanes, Today and the count. It stays in the Tracked filter, marked quiet.
- When a flow is deleted or its tracking is turned off, `automation_op` deletes its items.
- While a flow is switched off, its items are hidden from lanes, Today and the count.
- Pruning (`repository.rs:301-309`) spares the message named by an open item's `lastSourceId`, as it spares decisions.

**Contracts that change with this.**
- Contract fixtures: `automation*.json`, `automation-describe.json`, the workspace snapshot or delta fixtures that carry `tracked_item`, a new delta fixture for a manual stage change, and `attention-parity.json` (new tracked cases only).
- `changes.rs:19-84`:
  - `tracked_item` joins `INBOX`;
  - `touched` maps an item to its conversation (the record id is the key, so a deleted item still maps);
  - a write to an automation whose `enabled` or `track` changed returns the full-snapshot reset.
- The builder schema (`describe.rs`, key-parity test `describe.rs:1119`).
- The editor gains a Track step in `view-automations.js` / `automations-controller.js`.

## Decisions

- One owner per conversation (earliest match, then list order) over one item per flow — product-owner stand-in, answers Q1.
- One "after my reply" stage per flow over per-outcome stages — product-owner stand-in, answers Q2.
- Our-side picker from mail and seen Teams senders, matched by address or Teams id, over a directory lookup — product-owner stand-in, answers Q3.
- Track new messages only over a 24-hour backfill — product-owner stand-in, answers Q4.
- One native current-stage function projected onto rows, read by every reader, over each reader applying the rule — product-owner stand-in, answers AR-1.
- Inbox Done and Waiting on a tracked conversation set the item's manual stage, over a second Done and Waiting beside the stage — product-owner stand-in, answers AR-1.
- Only Inbox decisions newer than the item's `openedAt` or `manualAt` override the stage, over any decision at any age — product-owner stand-in, answers AR-1.
- Only the `lastSourceId` row carries the stage lane, over every row of the conversation — product-owner stand-in, answers AR-1.
- Closing phrases count only from me or the our-side list, with an "anyone may close" switch off by default, over any sender — product-owner stand-in, answers AR-2.
- A closing phrase in a message that asks a question does not count, over matching any occurrence — product-owner stand-in, answers AR-2.
- The classifier reads the message's own text, over the raw preview — product-owner stand-in, answers AR-2.
- Acknowledgements use the existing `is_pure_ack`, over a second list — product-owner stand-in, answers AR-2.
- Items applied first in their own pass, then needs-us-only sources passed to the matcher on all three offer paths, over a per-message gate — product-owner stand-in, answers AR-3.
- Moves applied in `(at, id)` order, with older or already-seen messages ignored, over applying every new id — product-owner stand-in, answers AR-4.
- The item keyed by `prompts::conversation_key`, with `thread_key` left unchanged (plan 2), over changing `thread_key` to delegate — product-owner stand-in, answers AR-5.
- The Critical flag is display only, over feeding incidents, reminders and Critical triggers.
- Tie order is the flow name, ignoring case, then id, over the engine's `updated_at` order.
- A deleted owner, or one with tracking turned off, releases the conversation, and a switched-off owner keeps it, over releasing on switch-off.
- Open items with no new message for 30 days are hidden, over keeping them in the count forever.
- Items scoped by connection and workspace like decisions, over unscoped items.
- `stageSince` is the arrival of the message that changed the stage kind, over the sync time.
- One `runs_claude()` predicate for validation, the run gate, the editor and the schema, over separate checks.
- Tracking on mail, chat and channel triggers only, over also critical and flagged.
- At least one needs-us and one done stage, at most 8, over free stage lists.
- A Critical flag per flow over per stage.
- A fixed built-in acknowledgement list over a configurable one.
- Runs start only when an item ends in needs us, over blocking only the done case.
- A manual stage holds until the next message that is not an acknowledgement, over any message.
- Done items kept 7 days, over keeping them forever.
- Items of deleted or untracked flows removed, and of switched-off flows hidden, over leaving them in the lanes.
- The story's AC5 narrowed to lanes, Today and count, with notifications and tasks left to later children, over building stubs now.
- A stored `tracked_item` record over a stage derived on projection.
- Tracked moves outside the cooldown and hourly cap, over sharing them.

## Open risks

- The Rust and JS attention counts must change together. Parity-fixture drift breaks the menu-bar count.
- Someone picked only by email is not recognised in Teams until they have been seen posting there.
- Each sync round does more work for every tracked conversation with new messages. Repository hold time with many open items has not been measured.
- Not verified: how often a pruned Teams message comes back through `lastModifiedDateTime` order. AC14 makes this harmless, not rare.
- Not verified: whether every mail account's sent mail reaches the cache as `isMine` in time for the "my reply" event.
- Done-item retention (7 days) differs from Tasks (14 days, a setting).
