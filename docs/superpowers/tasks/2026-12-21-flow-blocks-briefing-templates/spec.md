# Composed briefing and four templates — Spec

**Date**: 2026-12-21 · **Story**: ./story.md (child "briefing-templates", last child of docs/stories/2026-12-17-reusable-flow-blocks) · **Size**: M (19) · **Branch**: feat/flow-blocks · **Builds on**: channels, tracked-state, working-hours, outcome-actions, relevance

Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.

## Intent

Today:
- the templates are a daily plan, a chats digest and an SLA watchdog (`ui/workspace/view-automations.js:112-184`);
- nothing reads another flow's open items;
- reads are fixed sections (`context.rs:133`), and "FYI" is only an Inbox lane;
- a flow has one "after my reply" stage;
- nothing flags an item that was closed without the user's approval;
- a run never records that the reply it held was approved and sent. `reply_sent` is written only for automatic sends (`run.rs:1942-1955`). The approved send writes only a `twin_activity` with `approved_sent` and the `approvalId` (`twin/digest.rs:2062-2086`).

This child adds:
- a briefing that composes the other flows' items into sections;
- an approved-send stamp on the run;
- an optional per-outcome stage to move to after the reply;
- a "set without your approval" flag;
- four new templates.

## Approach

1. **Briefing sections.** A scheduled flow can hold `briefing.sections`, an ordered list. Each section has a title and one source:
   - **a flow**: that flow's tracked items that need us (overdue first) and its flagged items, read through `tracked::current_stage` (hidden items are left out), plus the `kept[]` posts of its runs that are new in the window;
   - **Needs reply**;
   - **Tasks due**;
   - **FYI**: Inbox rows in lane `fyi`, newest 25. This is a new source;
   - **Group chats**: the chosen chats and channels.

   **One selection per read.** The Needs reply and Tasks due reads, and the new FYI read, each expose a selection that returns records (`context.rs:1085-1124`, `:1657-1690`):
   - `context::build` maps those records to prompt blocks, as it does now;
   - the briefing maps them to lines.

   The filters are not copied.

   **Reads.**
   - A briefing's section sources are its only reads.
   - `read.chats` and `read.channels` are the parameters of the Group chats section.
   - Validation rejects any other `read.*` on a flow with briefing sections.

   **Cuts.** When the FYI newest-25 cut or the 7-day cap drops items, the section ends with a line saying so, as `render_digest` does for kept posts.
2. **Each item once.**
   - One key function decides the key for every source:
     - a message, a tracked item, an FYI row and a kept post are keyed by `prompts::conversation_key`;
     - a task is keyed by its id.
   - A kept post uses its stored `conversationKey`. A run without one falls back to the post's Inbox row (`relevance.rs:366`).
   - Connect walks the sections in order, and each item goes to the first section that claims it.
   - A task whose `conversationKey` is already placed is skipped.
   - Empty sections are left out.
3. **Window.**
   - Things the user must act on show in every briefing until they are handled: tracked items that need us, flagged items and tasks due.
   - Stream sources (messages, FYI, chats and kept posts) use the existing fresh window: the last ok run's coverage, `SYNC_LAG_SECS` and the `given` set (`coverage.rs:13-30`).
     - The briefing passes the ids of the records it placed into coverage `given`.
     - FYI joins `STREAM_SECTIONS` and `CACHE_SECTIONS`.
   - The only new window rules are a 7-day cap and a 24-hour first run.
4. **Who writes it.**
   - The composer lives in its own module.
   - Connect renders every section as Blocks: one line per item, linked to its conversation or task. Kept posts use a per-item line split out of `relevance::render_digest` (`relevance.rs:259-323`).
   - Claude writes only the Group chats summary. Its input holds only the chosen chats, quarantined as in the chats digest, and the run uses no tools.
   - **Starting a run.** `runs_claude` keeps its meaning, "starts a run" (`rules.rs:1084-1096`). Inside the run, a briefing without a Group chats section renders and commits beside the existing nothing-new path, with no Claude call. The prompt is optional for a flow with briefing sections and no Group chats section, in `rules.rs:1258` and the UI's `promptOptional`.
   - **When the summary fails.** The Group chats section fails on its own and reads "Chats summary unavailable". The run still delivers its Connect sections and stays ok. The chats' coverage is not advanced, so the next run reads them again.
   - Delivery is report, Today and notify, as today.
5. **Approved and sent.**
   - The approved-send path (`twin/digest.rs`) finds the run by `approvalId` and stamps `replySentAt` on it.
   - A run from before this change has no stamp. It falls back to a `twin_activity` with that `approvalId` and outcome `approved_sent`.
   - A partial send (`unknown_outcome`) does not count.
   - This one predicate, "the run's held reply was approved and sent", is what the move and the flag read.
6. **After this reply, move to.**
   - An outcome gets an optional `moveTo` stage of its flow.
   - When the conversation's latest run chose an outcome with `moveTo` and its reply was approved and sent (item 5), that stage is used instead of `onMyReply`. It applies to the user's first own message in that conversation at or after `replySentAt`.
   - Validation names the field when `moveTo` is unknown or set without `track`.
7. **Set without your approval.**
   - **Derived, not stored.** The flag is derived in the tracked row projection, beside the auto-sent chip (`inbox.rs:95-119`).
   - **When it shows.** All three must hold:
     - the shown stage is done;
     - the done stage was not the user's own move;
     - the flow has an outcome ticked "approves a request", and no run of such an outcome in that conversation was approved and sent (item 5) before `doneAt`.
   - **The user's own move never flags.** The user's own move to done (Tracked filter, Inbox Done) never flags.
   - **What the user sees.** Rows project `trackedFlag: "unapproved"`. That shows as a red "Set without your approval" chip in the Tracked filter, in Today's Tracked section and in the briefing's section for that flow.
   - **Clearing.** A new workspace operation stores `flagClearedAt`; nothing else about the flag is stored. The operation takes `{itemId}`, fences on the revision, runs under the caller check and takes `STATE_LOCK` before the repository. No notification is sent.
   - **Retention.** A done item that holds the flag is neither hidden nor deleted until the user clears it. After the clear, the normal 7-day retention runs from `flagClearedAt`.
8. **Templates.** After the change, the new-workflow list is:
   - 09:00 Daily plan & prep;
   - Friday weekly wins;
   - Pre-meeting dossier;
   - After the meeting: tasks;
   - Daily chats digest;
   - Budget requests;
   - Client support channels;
   - Relevant-only channels;
   - Morning briefing;
   - Custom workflow.

   SLA watchdog leaves the list. The v1 `TEMPLATES` list and saved flows are not touched.

   The four new templates:
   - **Budget requests**:
     - trigger: a mail trigger with match by meaning;
     - checks: an inline set "Budget request fields", created or reused on first use. It holds the code format (pattern), amount, period and owner (required fields by label) and owner approval (plain words);
     - outcomes:
       - Approve: pre-ticked "approves a request", @mention operator, moves to "waiting for the operator";
       - Ask for details: moves to "waiting for the requester";
       - Ask the owner: moves to "waiting for the requester";
     - every outcome is "Ask me";
     - tracking: needs you → waiting for the operator / waiting for the requester → set, with closing phrase "budget set" and Critical on.
   - **Client support channels**:
     - trigger: channel name rule "ends with support" in teams the user picks;
     - tracking: an our-side list the user fills, a 240 working-minute limit, its own hours Mon–Fri 09–19, mentions count at once;
     - it only tracks and starts no Claude run.
   - **Relevant-only channels**: a weekday schedule, `read.channels` the user picks, a relevance description, report and Today.
   - **Morning briefing**: 08:00 on weekdays, catch up on. Its sections are Critical ← Budget requests, Clients ← Client support channels, Needs reply, Tasks due, Relevant ← Relevant-only channels, Group chats and FYI.
     - **Linking sections to flows.** The link is made once, when the template is opened in the editor:
       - flows are picked by `templateId`;
       - when there are several or none, the editor asks;
       - the chosen `source.flow` ids are stored. Nothing is looked up by `templateId` at run time.
     - **A missing or switched-off flow.** A section whose flow is unknown or switched off renders one line ("Budget requests is off"), and the editor marks it. Validation checks only the id's shape.
9. **Describe.**
   - **One template source.** The bodies of the four new templates live in one JSON file. The JS imports it, and `describe.rs` reads it with `include_str!`.
   - **The base template.** The builder may name one of the four as `baseTemplate`. Connect lays the builder's output over that template's blocks (stages, checks, sections, ticks and `moveTo`).
   - **Precedence.** Builder output wins over `current`, and `current` wins over the template.
   - **Outcome fields.** The template's outcome ticks (`approvesRequest`) and `moveTo` are carried by template outcome position or id, not by name (today's name match is at `describe.rs:289-292`). Validation rejects a `budget-requests` build that has no outcome ticked "approves a request".
   - **The editor.** The UI's restore list (`automations-controller.js:389-390`) leaves out `track` when the result names a `baseTemplate`.
   - **New flows.** A new flow built over a base template takes that template's `templateId`.
   - **Track.** The builder still never writes Track (`describe.rs:250`).

## Acceptance criteria

- AC1: Given a briefing whose sections come from flows (for example Critical ← budget requests, Clients ← client channels, Relevant ← relevant-only flows) and from Needs reply, Tasks due, FYI and Group chats, when it runs:
  - each item appears in exactly one section, the first that claims it;
  - sections with nothing are left out;
  - it covers everything since the previous briefing, including rows stored late within the sync lag (first run: 24 hours, at most 7 days).

  (story AC19)
- AC2: Tracked items that need us, flagged items and tasks due appear in every briefing until they are handled. Messages, kept posts, FYI and chats appear only when new since the last briefing.
- AC3: Connect writes every section line.
  - A briefing without a Group chats section saves without a prompt, runs, and makes no Claude call.
  - A failed chats summary still delivers the other sections and leaves the chats for the next run.
- AC4: When the user starts a new workflow, four new templates are offered beside the kept ones: Budget requests, Client support channels, Relevant-only channels and Morning briefing.
  - Each comes pre-filled with the blocks above and is editable.
  - Describe, given a matching description, produces the same shapes, Track and the "approves a request" tick included, by laying its answer over the template it names.
  - Client support channels replaces the SLA watchdog template.
  - Saved SLA watchdog, daily-9am and old morning-brief flows keep running unchanged.

  (story AC20)
- AC5: Given the Budget requests template, when a matching mail arrives, the flow:
  - runs its saved check set;
  - chooses approve-and-@mention-the-operator, ask for missing details, or ask the owner to approve;
  - holds the reply for approval;
  - tracks the item needs you → waiting for the operator / waiting for the requester → set, through each outcome's "move to", applied once the approved reply is sent.

  Its approve outcome is pre-ticked "approves a request", so it can never send automatically. Every outcome is "Ask me". A sync-round test covers the approved reply and a closing reply arriving in one batch, in both orders. (story AC21)
- AC6: An item that reaches set without an approved and sent "approves a request" reply in its conversation, and not by the user's own move, shows the red "Set without your approval" chip in the Tracked filter, in Today and in the briefing until the user clears it. It is not hidden or deleted before the clear. (story AC21)
- AC7: Saved workflows, outcomes, tracked items and runs without the new fields load, behave and serialize exactly as before. Old-shape contract and parity fixtures stay unchanged, and new shapes get new fixtures. The key-parity test `builder_schema_properties_are_automation_keys` (`describe.rs:1282-1389`) passes, with `baseTemplate` as a named builder-only exemption.
- AC8: Tests use `FakeRunner`, Graph endpoint fakes and the browser fake. Nothing sends real mail or Teams messages, and the `live_*` tests are not run.

## Non-goals

- Everything the parent lists as out of scope, and the other children's criteria. (story NG1)
- Any automatic approval of a request.
- An AI fallback for required fields written in prose.
- The builder writing Track stages or briefing sections itself.
- Migrating or changing saved SLA watchdog, daily-9am or morning-brief flows.
- Removing templates other than SLA watchdog.
- A notification when an item is flagged.
- Claude rewording the briefing's item sections.

## New data shapes

These fields are added only when used (`skip_serializing_if`):

```
automation.briefing: { "sections": [{ "id", "title": "<1-60>",
    "source": { "flow": "<automationId>" } | { "read": "needsReply"|"tasksDue"|"fyi"|"chats" } }] }   // 1-10
outcome += { "moveTo"?: "<stageId>" }
automation_run += { "replySentAt"?: <epoch> }            // stamped by the approved send
automation_run.kept[] += { "conversationKey"? }          // written by validate_kept
tracked_item += { "flagClearedAt"?: <epoch> }
projected rows (tracked) += "trackedFlag"?: "unapproved"
builder output += "baseTemplate"?: "budget-requests"|"client-support"|"relevant-only"|"morning-briefing"
```

These change with the new shapes:
- `automation*.json` and `automation-describe.json`;
- the `automation-run-*.json` fixtures, plus a new one with `replySentAt` and a kept `conversationKey`;
- the tracked snapshot and delta fixtures;
- the template-id test (`ui/test/automations.test.mjs:1177`).

## For the plan

- One `latest_outcome_run(repo, flow_id, key)` in `automations/` serves `earlier_outcome`, the move and the flag. Today this selection exists twice, with different filters (`context.rs:495-505`, `inbox.rs:95-108`). `auto_sent_keys` keeps its batch form.
- The two callers of `apply_messages` (`engine.rs:142`, `tracked.rs:383`) compute `move_to` per conversation and pass it to `Track::target(event, override)` for the my-reply event only. `apply_messages` stays pure, and `target` stays the one resolver.
- No run scans per conversation inside the sync round. Once per round, before the tracking loop, load an index from (automationId, conversationKey) to the newest ok run's `{outcomeId, approvalId, replySentAt}`, and pass it in. That loop runs under `meeting_lock` and `STATE_LOCK` (`engine.rs:76-145`). Measure the pass on a profile with about 2,000 runs.
- The composer goes in `automations/briefing.rs`:
  - `compose(repo, flow, window) -> sections`, pure over records;
  - `render(sections) -> Blocks`;
  - both called from `run.rs`.

  Split a per-item kept-post line out of `relevance::render_digest`, which takes an unstored label and emits its own headings and empty state.
- Say when FYI or a stream section is cut, with a "Showing the newest 25" line.
- Test that the briefing's Claude run is tool-free and that its input holds only the chosen chats, never the text of tracked, flagged or FYI items.
- Add `baseTemplate` to the named not-builder exemptions (`describe.rs:1375-1389`), so the first loop (`:1309-1314`) still checks every other key.

## Decisions

- Connect lists every item and Claude writes only the group-chats summary, over Claude writing the briefing — product-owner stand-in, answers Q1.
- Things to act on repeat until handled, and stream items show only when new, over showing everything once — product-owner stand-in, answers Q2.
- A per-outcome optional "move to" stage, over one waiting stage — product-owner stand-in, answers Q3.
- Only an approved and sent "approves a request" reply counts as approval, over any reply of mine — product-owner stand-in, answers Q4.
- A red chip until cleared, with no notification, over a notification — product-owner stand-in, answers Q4.
- Free label checks kept with no AI fallback, over an extract fallback — product-owner stand-in, answers Q5.
- Describe lays its answer over a named base template, over the builder writing stages — product-owner stand-in, answers Q6.
- A `replySentAt` stamp written by the approved send, with a `twin_activity` fallback for older runs, over readers joining `twin_activity` — product-owner stand-in, answers AR-1.
- The move applies to the user's first own message at or after `replySentAt`, over any later message — product-owner stand-in, answers AR-1.
- Flow sections show needs-us and flagged items, overdue first, over also showing waiting items.
- FYI is a new stream and cache source of Inbox FYI-lane rows, newest 25, over reusing overnightMessages — product-owner stand-in, answers AR-4.
- Each read exposes one record selection shared by the prompt and the briefing, over copying its filters — product-owner stand-in, answers AR-4.
- Stream sources use the existing coverage window, with the briefing's placed ids in `given`, over a separate window from `to` — product-owner stand-in, answers AR-4.
- A task whose conversation is already placed is skipped, over showing it twice.
- Items are deduplicated by one key function, conversation key or task id, over one key per section — product-owner stand-in, answers AR-8.
- Kept posts store their `conversationKey`, over deriving it from the Inbox row — product-owner stand-in, answers AR-8.
- Briefing sections are linked to flow ids once, when the template is opened, asking when it is ambiguous, over a lookup by `templateId` at run time — product-owner stand-in, answers AR-9.
- A section whose flow is off or unknown shows one line, over being left out silently — product-owner stand-in, answers AR-9.
- A briefing's section sources are its only reads, over a second read list — product-owner stand-in, answers AR-10.
- `runs_claude` stays "starts a run", and a briefing without Group chats skips the Claude call inside the run, over changing the predicate — product-owner stand-in, answers AR-6.
- A failed chats summary leaves the other sections delivered, over withholding the briefing — product-owner stand-in, answers AR-7.
- The flag is derived in the projection beside the auto-sent chip, with only `flagClearedAt` stored, over a stored check in the save function — product-owner stand-in, answers AR-5.
- The user's own move to done never flags, over flagging every done stage — product-owner stand-in, answers AR-5.
- A flagged done item is kept until cleared, then for 7 days, over normal retention — product-owner stand-in, answers AR-3.
- The new template id is `morning-briefing`, over reusing `morning-brief`.
- Only SLA watchdog is removed, and the other current templates (daily-9am included) stay beside the four new ones, over trimming the list — product-owner stand-in, answers AR-11.
- SLA watchdog is removed from the list only, over migrating saved flows.
- One JSON template file, imported by the JS and read by `describe.rs` with `include_str!`, over a native copy — product-owner stand-in, answers AR-2.
- Lay-over precedence is builder output, then `current`, then the template, over leaving the order unstated — product-owner stand-in, answers AR-2.
- Template outcome ticks and `moveTo` are carried by position or id, over matching by name — product-owner stand-in, answers AR-2.

## Open risks

- Not verified: whether `twin_activity` records are pruned. If they are, the fallback for runs from before the change loses its evidence.
- Not verified: clock skew between Graph's sent time and the local time of the approved send, which the move compares.
- Not verified: what `run.rs` delivers today when the Claude part fails after the context is built (`run.rs:1940-1955`). AC3 depends on that branch.
- A label-only required field misses values written in prose, so Decide may pick "ask for details" wrongly. Every reply waits for approval.
