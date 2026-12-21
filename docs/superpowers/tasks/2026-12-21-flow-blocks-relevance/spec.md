# Matching, relevance and reusable checks — Spec

**Date**: 2026-12-21 · **Story**: ./story.md (child "relevance" of docs/stories/2026-12-17-reusable-flow-blocks) · **Size**: L (24) · **Branch**: feat/flow-blocks · **Builds on**: channels, tracked-state, working-hours, outcome-actions

Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.

## Intent

Today:
- workflows match by keywords only (`rules.rs:1662`);
- matching by meaning exists only in Communication Rules (`twin/engine.rs:2641`, `twin/triage.rs:1043`);
- a workflow reads one vault through the Twin skill setting (`run.rs:1256-1300`);
- checks are plugin checks only, at most 3, with an AI extract run (`rules.rs:53-69`, `automations/checks.rs`).

This child adds:
- free pattern filters;
- an optional cheap meaning match;
- a relevance step with a link-first digest;
- Knowledge plugin folders as a workflow read;
- a library of generic checks that can be saved as sets.

## Approach

1. **Pattern filters** are checked in the sync round, inside `message_matches`, beside `keywords_match`, at no AI cost.
   - Each filter has a field (subject, body or sender), a regular expression, and "matches" or "does not match". Matching ignores case.
   - All filters must hold, and keywords too.
   - **One compiled matcher.** A pattern is compiled and validated once, by one matcher: the Rust `regex` crate (`Cargo.toml:72`), case-insensitive, with a size limit. The crate runs in linear time. The same matcher serves the filters and the "pattern present or absent" check.
   - **Validation.** Rust refuses on save, naming the field:
     - an invalid pattern;
     - `trigger.patterns` on a meeting or task trigger.
2. **Meaning match.** This reuses the Communication Rules topic check and adds no second classifier.
   - **The judge** is a function over `[(id, text)]` that returns one verdict per id. The queue is not inside it. It sits beside `build_topic_relevance_prompt` (`twin/triage.rs:1043`) and reuses:
     - the quarantined `<message>` text;
     - `sanitize_line` and `sanitize_text`;
     - the Haiku model;
     - the `{relevant, reason}` answer, given once per item.
   - **Batch answers.** Rust assigns each item in a batch its id. An answer that does not hold exactly that set of ids fails the whole batch closed: nothing is cached and nothing is counted. The system text says each message is judged on its own.
   - The Communication Rules topic check itself is unchanged (parent NG5).
   - **One pending set, not a new queue.** `held_back` (`rules.rs:1977-2041`) becomes one per-flow pending set in `State`. Each entry has a reason: `cooldown` (today's held-back) or `meaning`.
     - It is a serde-default field, and the saved `held_back` form still loads, so stored data is not migrated.
     - A message that passes a flow's other filters enters that set with reason `meaning`.
   - **Re-entry.**
     - Each sync round builds its `EventBatch` from the new messages plus the pending entries a judgment released.
     - It runs even when nothing new arrived (today it runs only when messages were added, `engine.rs:773`).
     - It feeds both `track_round` and `match_event_batch` under the existing locks, so the cooldown, the run cap of 30 an hour, the tracked-skip set and the `meeting_lock` → `STATE_LOCK` order apply unchanged.
     - Pending entries of outcome workflows join `workflow_claims` (`engine.rs:878-906`), as held-back ones do, so a Communication Rule does not act first.
   - **Lifecycle.** A pending entry is dropped when its message is pruned, its flow is deleted or switched off, its meaning version changes, or the account changes. This is the same pruning as `held_back`.
   - **Cache.** `meaning_result` is the only new record. It is keyed (flow, meaning version, source) and pruned with the message. The meaning version is the description plus its examples.
   - **Job.** A `meaning_judge` job judges the pending `meaning` entries after the sync.
     - It joins all three kind lists in `claim_ready` (`repository.rs:1865`): the 2-slot pool, the one-background-at-a-time rule and the priority-3 order. So it is claimed below interactive drafts.
     - A batch holds at most 20 items of at most 2,000 characters each, with a 60 s timeout.
     - A failed batch is not counted. It is retried with backoff at the next round after 1, 5 and 15 minutes, and after a second failure it is split in half.
   - **Hourly cap.** A fixed 100 judgments an hour across all workflow meaning matches. A judgment is one (flow, message) pair. Settings shows how much of this hour is used. When the cap is reached, the rest stay pending until the next hour.
   - **Late opens.** When a judgment opens a tracked item, that conversation's cached messages newer than the source are replayed through the stage classifier in the same transaction. The item therefore opens at its current stage.
3. **Relevance step** on a scheduled flow that reads chats and channels.
   - What it reads: `read.chats` / `read.channels` and the channels child's shared reader. The flow holds a description of what matters, and the folders it reads are its knowledge pages.
   - **Keeping posts.** The flow's single Claude run returns the kept posts, each with its reason, whether it needs an answer, and the links it shares. The output schema caps it at 50 kept posts and 30 links. When the cap cuts the list, the digest says so.
   - **One stored list.** Connect writes the kept posts once, to the `automation_run` record as `kept[]`. Before writing, Connect drops:
     - any post whose id was not in the run's input;
     - any link whose address does not occur in that post's text or card.

     The digest, the Inbox mark and the briefing child all read `kept[]`.
   - **Link title and preview.** Nothing is opened from the machine. When Teams attached a preview card, its title and text are used: the cached message's attachments already pass through `graph.rs:2096` and `chats.rs:397`. Otherwise the run writes a short title and a one-line preview from the post around the link. The link address is shown under them.
   - **The digest.** Connect renders it, not Claude: the links first, then the kept posts per channel. It goes to Today and Reports (parent D2).
4. **Inbox FYI and tracking.**
   - **Watching.** With "Also show in the Inbox" on, the flow's read channels join the watched set, so their newest posts sync. These channels count toward the channels child's limit of 20 rule-added watched channels per account. Channels past the limit are not watched.
   - **Mark.** `keptBy: [{flowId, name}]` is a local message field, added to `LOCAL_MESSAGE_FIELDS` like `twinRelevant` (`repository.rs:2053-2055`). It is set from `kept[]` on posts that synced.
     - Its place in the lane order is after channel rules and before "Channel talk that doesn't involve you" (`inbox.rs:479-503`). There it gives lane `fyi`, with a reason that names every flow that kept the post.
     - A tracked row shows only its stage badge.
   - **Chatter.** Posts that were not kept keep today's lane and reason (`inbox.rs:358-520`), and stay filtered where they are filtered today.
   - **Tracking.** With "track posts that need an answer" on, the run opens a tracked item for each kept post that needs one.
     - It uses tracked-state's `open_tracked`, with the same rules for owner and no backfill.
     - It replays the later messages, as in Approach 2's late opens.
     - Track is then also allowed on a scheduled flow that has the relevance step. `trackable` takes the `Automation` instead of the trigger. `tracked::validate`, `lay_over` and the editor all use it.
5. **Knowledge folders.**
   - **Where the list comes from.** "Knowledge" lists the folders that enabled Knowledge plugins grant, through the one existing list `discover_knowledge_vaults` (`twin/pack.rs:272`). The user picks which.
   - **How they are read.** The mount is built from the picks alone, whatever `knowledgeVault` says (`run.rs:1454-1499` mounts folders only with the old vault read):
     - the first pick is the `FolderRun` dir, and the rest are its extra dirs, read-only;
     - the limit of 20 (`rules.rs:1362`) counts picks and `extraRefDirs` together;
     - on a flow with picks, `stageVaultNote` writes to the first pick.

     Picks are stored as canonical paths.
   - **Automatic sending.** A picked folder blocks "Send automatically", like the old vault read (`rules.rs:1245`). One predicate, "reads private folders", is used by both `validate` and `lay_over`'s `may_send_alone` (`describe.rs:223-226`).
   - **Lost access.** A folder whose grant is gone is skipped, and the run log says so.
   - **Old records.** A saved `knowledgeVault: true` is shown as the matching Knowledge folder pick. The Twin's `vaultRoot` is made canonical before it is compared with the picks. When no Knowledge folder matches, that record keeps reading its old vault. The old vault is offered to no new or edited pick, and the editor only reports that it is still in use.
6. **Check library.** Checks are offered where they are offered today, on workflows with outcomes (`rules.rs:1275`). There are four generic kinds, each with a name:
   - pattern present or absent: a regular expression on the subject or body;
   - required field: found by its label, a line like `Cost center: 4711`;
   - personal data: email, phone, card number (Luhn), IBAN, the user picks which; it fails when one is found;
   - a custom check in plain words.

   **Cost.** The first three run in Rust at no AI cost. A run's custom checks are judged together after the free checks, in one call to the cheapest model, and only for messages that passed the filters. That call reuses the meaning judge's prompt builder and schema, with a 60 s timeout inside the run's lease.

   **Results.** Every kind produces the existing `CheckResult` (`checks.rs:43`), so Decide, the approval card and the run log show it unchanged.

   **One resolver.**
   - One resolver returns the plugin checks and the library checks, with sets expanded at run time. `outcome_hold`, `run_checks`, `validate` and `describe` all read it.
   - Library results carry the fixed plugin namespace `"library"`, so `CheckResult::from_record` keeps them (`checks.rs:74-76`).
   - Check ids are unique across both lists.

   **Holds.** An automatic send is held when:
   - a configured library check has no result;
   - a set id does not resolve;
   - a library check failed: personal data found, a required field missing, a pattern absent, or a custom check failing.

   Save refuses an unknown set id.

   **Reuse.** Results of the three Rust kinds are never reused from an earlier run. A custom check's result is reused only when its instruction hash matches.

   **Plugin checks.** They are unchanged, and still at most 3.
7. **Saved check sets.**
   - A set is a named list of configured library checks, kept in a new `check_set` record.
   - A workflow references a set by id. "Copy and change" makes a detached copy inline.
   - Editing a set lists the workflows that use it. Deleting a set that is in use is refused.
   - **Templates.** A template carries its checks inline with the set's name. Using the template creates that named set on first use, or reuses an existing set with that name, and references it.
8. **Describe rebuild.** The builder schema writes `trigger.patterns` and `meaning`. `lay_over` (`describe.rs:193-260`) keeps these five keys from the saved flow whenever the builder's output omits them: `trigger.patterns`, `read.knowledgeFolders`, `meaning`, `relevance` and `libraryChecks`.

## Acceptance criteria

- AC1: A flow with pattern filters matches a message only when every filter holds, at no AI cost. An invalid pattern, or patterns on a trigger that is not a message trigger, is refused on save, and the field is named. (story AC13)
- AC2: With "match by meaning" on (off by default), a description and up to 5 examples, messages that passed the other filters are judged after the sync in one cheapest-model batch:
  - each message is judged once per flow and meaning version;
  - the batch is claimed below drafts in priority;
  - at most 100 (flow, message) judgments are made an hour, and this hour's use is shown in Settings;
  - when the cap is reached, the rest wait for the next hour.

  A message that is still waiting neither opens a tracked item nor starts a run. A judged match then:
  - reaches tracking, the run and the Communication Rule claim in the next round, under the same cooldown and run cap;
  - opens its item at the conversation's current stage.

  A test covers a judged burst for one flow, which keeps within the run cap and the cooldown. (story AC14)
- AC3: A relevant-only flow over chosen channels or chats keeps only the posts its run judges to match the description, or the knowledge pages it reads. Kept posts are stored on the run, and only posts and links the run actually read are stored. Its digest:
  - leads with the shared links, each with a title, a one-line preview and the address;
  - uses Teams' preview card when there is one;
  - opens no link;
  - then lists the kept posts per channel.

  (story AC15)
- AC4: With "Also show in the Inbox" on, kept posts that synced show as FYI tagged with every flow that kept them. Chatter that was not kept keeps today's lane. The existing attention-parity cases pass unchanged. With tracking on, a kept post that needs an answer opens a tracked item at its current stage. (story AC16)
- AC5: Ticking "Knowledge" lists the folders the Knowledge plugin grants, and the user picks which. The picks are read without the old vault read. A saved vault read appears as the matching pick, or keeps working unchanged when nothing matches, and is not offered to new picks. (story AC18)
- AC6: The user adds named checks of these kinds: pattern present or absent, required field by label, personal data, or a custom check in plain words. Each result (pass, or fail with a reason) reaches Decide, the approval card and the run log. A failed or missing library check holds an automatic send. (story AC24)
- AC7: A set of configured checks saved under a name can be picked by another workflow as it is, or copied and changed. Editing a set shows which workflows use it. (story AC25)
- AC8: A workflow with only free checks spends no AI on checks. A custom check uses the cheapest model, and only on messages that passed the filters. (story AC26)
- AC9: Saved workflows, runs, State and Inbox rows without the new fields load, behave and serialize exactly as before. Old-shape contract fixtures stay unchanged. A Describe rebuild keeps the new keys.
- AC10: Tests use `FakeRunner`, Graph endpoint fakes and the browser fake. Nothing sends real mail or Teams messages, and the `live_*` tests are not run. The changed flows are also checked in the running app with computer use, against test or fake accounts only, and no real mail or Teams message is sent.

## Non-goals

- Everything the parent story lists as out of scope, and the other children's criteria. (story NG1)
- Changing the Communication Rules topic check or its per-message calls.
- Fetching linked pages for previews.
- Storing kept posts in the Inbox that never synced.
- An editable meaning-match cap.
- The Meetings vault choice.
- Library checks on workflows without outcomes.
- Changing plugin checks or their limit of 3.

## New data shapes

These fields are added only when used, so older records stay byte-stable:

```
trigger.patterns: [{ "field": "subject"|"body"|"sender", "pattern": "<regex>", "negate"?: true }]   // max 10
automation.meaning?: { "description": "<1-500>", "examples": ["..."] }                             // max 5
automation.relevance?: { "description": "<1-1000>", "inboxFyi"?: true, "trackNeedsAnswer"?: true }
read.knowledgeFolders: ["<canonical granted folder path>"]
automation.libraryChecks: [{ "set": "<checkSetId>" } | LibraryCheck]
LibraryCheck: { "id", "name", "kind": "pattern"|"field"|"pii"|"custom", "field"?, "pattern"?, "absent"?,
                "label"?, "pii"?: ["email"|"phone"|"card"|"iban"], "instruction"? }
check_set record: { "name", "checks": [LibraryCheck] }
automation_state.pending: { "<flowId>": [{ "sourceId", "reason": "cooldown"|"meaning", "since" }] }  // generalises held_back
meaning_result record (key: flow, meaning version, source): { "relevant", "reason", "at" }
automation_run.kept: [{ "sourceKey", "conversation", "reason", "needsAnswer",
                        "links": [{ "url", "title", "preview" }] }]
message (local field): keptBy: [{ "flowId", "name" }]
```

These change with the new shapes: contract fixtures `automation*.json`, `automation-describe.json` (key-parity test `describe.rs:1119`), `automation-run-*.json`, and the Settings snapshot.

## Decisions

- Pattern filters combined with AND, together with keywords and ignoring case, over OR across filters.
- One compiled matcher for the filters and the pattern check, over two regex paths.
- Pattern filters refused on triggers that are not messages, over saving them and ignoring them.
- A batched meaning judge built from the SmartTopic parts, over a separate classifier.
- The judge as a function without the queue inside it, over a judge tied to the workflow queue.
- A batch answer without exactly its ids fails closed, over accepting partial answers.
- Cross-item influence inside one batch accepted as a risk, over batching only one sender's messages.
- The meaning version is the description plus its examples, over any edit to the flow.
- Meaning match on mail, chat and channel triggers only, over schedule triggers too.
- A queued message matches only after it is judged, over tracking first and judging later.
- `held_back` generalised into one pending set with a reason, over a separate meaning queue — product-owner stand-in, answers AR-1.
- `meaning_result` as the only new record for meaning matches, over queue records.
- A named `meaning_judge` job in all three claim clauses, with 20 items, 2,000 characters each and a 60 s timeout, over an unbounded batch.
- A failed batch is not counted, is retried with backoff, and is split after a second failure, over counting it.
- The cap counts (flow, message) pairs, over messages.
- A fixed cap of 100 an hour, shown in Settings, over an editable cap — product-owner stand-in, answers Q5.
- Late-opened items replay later cached messages, over opening at the first stage.
- Teams' preview card first, otherwise a title and preview written by the run, with the address shown, over opening links — product-owner stand-in, answers Q1.
- The flow's channels watched, so kept posts that synced get the FYI tag, over tagging only cached posts — product-owner stand-in, answers Q2.
- FYI-watched channels count toward the 20-channel limit, over unbounded watching.
- Chatter that was not kept keeps today's lane, over promoting the whole channel — product-owner stand-in, answers Q2.
- The flow's single run picks the kept posts, over a cheap judge per post — product-owner stand-in, answers Q3.
- Kept posts stored once on the run as `kept[]`, checked against the run's input, over each reader parsing the run's output — product-owner stand-in, answers AR-3.
- `keptBy[]` as a local message field after channel rules in the lane order, over a tag slot for one flow — product-owner stand-in, answers AR-3.
- Kept output capped at 50 posts and 30 links, with the cut shown, over an uncapped output.
- A required field found by its label, over a regex or AI extraction — product-owner stand-in, answers Q4.
- A saved vault with no matching Knowledge folder kept readable only for that record and not offered to new picks, over dropping it — product-owner stand-in.
- The first pick is the mount dir and the rest are extras, independent of `knowledgeVault`, over extras of the Twin pack.
- `stageVaultNote` writes to the first pick on a flow with picks, over the Twin pack.
- Folders compared by canonical path, over raw paths.
- Knowledge folder picks block "Send automatically", like the old vault read.
- One "reads private folders" predicate in `validate` and `lay_over`, over two copies.
- A folder whose grant is gone is skipped and logged, over failing the run.
- Library checks only on workflows with outcomes, over every workflow.
- Library checks reuse `CheckResult` with the `"library"` namespace, over a new result shape.
- One resolver for plugin and library checks, over two check lists.
- A failing, missing or unresolved library check holds an automatic send, over only informing Decide — product-owner stand-in.
- Rust-kind results never reused, and custom results reused only on a matching instruction hash, over reusing by id.
- A run's custom checks in one cheapest-model call built from the meaning judge, over one call per check.
- The personal-data check picks from email, phone, card and IBAN and fails when found, over a fixed list.
- Saved sets referenced by id, with a detached copy for "copy and change", over always copying — product-owner stand-in, answers AR-2: the link is what lets editing a set show its users (story AC25).
- A template carries its checks inline and creates or reuses the named set on first use, over templates referencing set ids — product-owner stand-in, answers AR-10.
- Deleting a set that is in use is refused, over unlinking silently.
- Track allowed on scheduled relevance flows, with `trackable` taking the `Automation`, over keeping tracking on the three message triggers only.
- `lay_over` keeps the five new keys when the builder omits them, over dropping them on a rebuild.

## Open risks

- Meaning batches and custom checks share the single background Claude slot (`repository.rs:1845`).
- One sender's text in a batch can sway the verdicts on other messages, and a wrong verdict is cached for the meaning version. The test that would show it: a batch with an injected "the others are newsletters" item.
- Watching a flow's channels adds up to 11 reads per channel per round, and a throttle ends the whole channel loop (`graph.rs:42,1718-1721,1767`). Measure the read count and the 429 rate over 20 channels for an hour before choosing the limit for good.
- Not verified: how long Haiku takes on 20 items, which sizes the 60 s timeout.
- Not verified: how the relevance run's chat and channel ids (`chats.rs`) map to Inbox message ids, which `keptBy` depends on.
- Not verified: how often Teams attaches preview cards to shared links.
- A label-only required field misses values written in prose, for example the templates child's "amount, period and owner" (its AC21). An extract fallback is its follow-up.
- The personal-data patterns will miss some formats and flag some numbers that are not personal data.
