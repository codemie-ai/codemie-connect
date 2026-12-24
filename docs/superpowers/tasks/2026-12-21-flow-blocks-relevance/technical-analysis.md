> Sliced from ../../technical-analysis.md for child `relevance`. All slices are in the codemie-connect repository; every finding of the parent applies.

# Technical Research

**Task**: automations workflows inbox channels tracked-items briefing relevance meaning-match knowledge tasks working-hours
**Generated**: 2026-12-17
**Research path**: filesystem

---

## 1. Original Context

Reusable workflow building blocks for Connect, so any user can build request, channel-watch, relevant-only and briefing flows — one user's own flows are worked examples, not the design target. Decided: approach A (grow Workflows on this branch: add blocks to the engine and the step-pipeline editor, ship flows as ready-made templates; not the full Flows redesign in docs/superpowers/specs/2026-12-11-flows-design.md, which is a source of ideas only; not flows-as-plugins). No auto-approval anywhere. Out of scope: a CodeMie project-check plugin and Todoist (Todoist is always an optional plugin; state and tasks live in Connect).
Generic capabilities to add: C1 Inbox channel-reply fix (ui/workspace/app.js prepares chat_reply for channel posts; actions.rs channel_reply exists); C2 workflows read the folders the Knowledge plugin already has (today ReadSet.knowledge_vault mounts the legacy twin skill pack root via twin/pack.rs SkillSourcePref, separate from plugin folder grants in plugins/services/fs.rs granted_roots and the reply-context role); C3 match by meaning (described intent + examples) beyond keywords; C4 channels by name pattern, auto-picking up new ones (graph.rs watched_channels_for_connection syncs exact refs only); C5 read chosen channels/chats in full over a period (ReadSet.chats reads chats only via automations/chats.rs; overnightMessages = 14h/25 previews); C6 relevance step keeping only posts that match a description or knowledge pages; C7 link previews in digests; C8 tracked items: per-thread state machine changed by who replies, with an "our side" list (unanswered is isMine only in engine.rs unanswered_messages_at; earlierOutcome is the only thread memory); C9 working-hours response limit with near/missed notifications (unansweredMins 5–720 wall-clock); C10 outcomes that create/close Connect tasks (deliver.createTasks exists); C12 reusable instruction packs for field checks; C13 a briefing that composes other flows' open items into sections (templates 09:00 Daily plan, Daily chats digest; coverage.rs; Reports & Briefings tab view-reports.js).
Worked examples: budget requests (mail detected by meaning, field checks, outcomes approve+@mention operator / ask for details / ask owner, states needs-you → waiting-operator|waiting-requester → set, flagged if set without approval); client support channels (name ends with "support", answered only by an our-side list after the client's latest post, 4 working hours Mon–Fri 09–19, @mention counts at once, Inbox Needs reply + "client" tag); relevant-only channels (keep questions matching a description/practices, link-first digest); morning briefing (08:00 weekdays, since last, sections Critical/Clients/Needs reply/Tasks/Relevant/Group digest/FYI, one place per item).
Research the current code for each capability: what exists, where it would plug in, records and contract fixtures affected, Inbox projection (workspace/inbox.rs lanes, decisions), Today/notifications, Tasks model, working-hours settings, Graph channel APIs used (joinedTeams, channel messages/replies, permissions), job priorities and Claude slot limits (ai/runner.rs MAX_PARALLEL), and the step editor (view-automations.js, automations-controller.js, describe.rs schema). Never write the name of the user's personal assistant app.

---

## 2. Codebase Findings

Paths below are relative to `src-tauri/src/workspace/` unless they start with `ui/`.

### Existing Implementations

**C1 Reply to a channel post from the Inbox**
- `ui/workspace/app.js:2877` `prepareReply` sends `kind: mail ? 'mail_reply' : 'chat_reply'`: every Teams item, channel posts too, goes as `chat_reply`.
- `actions.rs:155,375,485-525` already accept `channel_reply`. It needs `channel == "chat"` and (`source` starts with `channel:` or `chatKind == "team_channel"`), takes the team, channel and root ids, posts to `channel_reply_endpoint` (`actions.rs:51`), and needs the `channel_send` capability (`graph.rs:64`, `ChannelMessage.Send`). Tested at `actions.rs:969,1073-1116,1261`.
- The browser fake `ui/test/browser/workspace-e2e.mjs:476` only knows `chat_reply` and `mail_reply` permissions.

**C2 Knowledge folders a workflow reads**
- `run.rs:1256-1300`: `read.knowledgeVault` (or `stageVaultNote`) resolves **one** pack from `autopilot.skill_pref` (`twin/pack.rs:132` `SkillSourcePref {mode, vaultRoot, extraDirs}`), adds `read.extraRefDirs` (max 20, `rules.rs:1032`), and mounts it as `FolderRun{dir: pack.root, edit:false}`. Runs that write a reply or post (`voice_run`, `run.rs:1231`) get no folder.
- `twin/pack.rs:272` `discover_knowledge_vaults` already lists the folders granted to enabled Knowledge plugins (id `knowledge`/`obsidian` or manifest `uses.knowledge`) via `plugins/services/fs.rs:46` `granted_roots`. `resolve_pack_with_home` (`pack.rs:494,527`) picks **one** of them only when the Twin pref has no explicit vault. Other consumers of `granted_roots`: `plugins/protocol.rs:65,353` (frame image route).
- `reply_context/mod.rs`: plugin "sources" asked per reply under a 3 s / 3.5 s budget. They serve drafts and are not a workflow read.
- Meetings keep their own knowledge-vault choice (`meetings/model.rs:211,383` `default_knowledge_vault`, `notes_job.rs:831`). This is a third, separate selection.

**C3/C6 Matching by meaning and relevance**
- Workflows: only deterministic matching. `rules.rs:1314` `keywords_match` (whole words; empty list matches all), `sender_matches`, `recipient_matches`, `channel_matches`, `message_matches` (`rules.rs:1383`, skips `is_mine`), `match_event_batch` (`rules.rs:1433`). Keyword scope `subject` exists only for `mail_from`.
- Communication Rules already do a semantic check: `twin/rules.rs:74` `RelevanceMode::SmartTopic` with `CommRule.topics`. `twin/engine.rs:2641` runs `build_topic_relevance_prompt` (`twin/triage.rs:1043`) as a tool-free Haiku run with `topic_check_schema` `{relevant, reason}`, quarantined `<message>` text, and `TOPIC_CHECK_TIMEOUT`. There are no examples, no batching and no cache: one call per message inside a `twin_reply` job.
- None found for "relevance against knowledge pages" (searched `relevance`, `knowledge`, `topic` under `automations/`).

**C4 Channels by name pattern**
- `graph.rs:2083` `watched_channels_for_connection`: the union of enabled `comm_rule` channel `targetRef`s and enabled automations' `trigger.channels`, both exact `team:channel` refs (`parse_channel_ref`, `graph.rs:2068`).
- `rules.rs:1361` `channel_matches` already compares a trigger entry to the ref, a ref prefix, **`channel_name` or title (exact, case-insensitive)**. A name entry matches, but it is never synced because the watched set parses refs only.
- The catalog (`catalog/channels` record) is discovered only when it is missing (`graph.rs:823-831` → `discover_channels_when_due`, retried every 1800 s after a failure, `graph.rs:44`) or by the manual `sources_more` (`mod.rs:1877`). New channels are not picked up on their own. Readers: `ui/workspace/view-automations.js:977` `channelChoices`, `repository.rs:2168`.

**C5 Reading chats or channels in full over a period**
- `automations/chats.rs`: `read.chats` (max 20 ids, `chatsDays` 1–7, `rules.rs:268-280`) are read from Graph when the run starts, in up to 6 pages of 50 (`chats.rs:16`) and 8 pictures. Coverage keeps only ids and times (`coverage.rs:154` `chat_message_key`, `CHAT_OVERLAP_SECS` 300).
- Channels: there is no equivalent read item. The sync stores only `$top=25` roots and `$top=25` replies per root (`graph.rs:1424,1487`, `CHAT_KEEP_MESSAGES`=25 at `graph.rs:35`) inside the sync window.
- `context.rs:1526` `overnight_messages`: last 14 h, inbound, newest 25, `PREVIEW_CHARS` previews.

**C7 Link previews**
- None found in automations or the Inbox (searched `og:title`, `unfurl`, `linkPreview`). The nearest code is `plugins/services/web_page.rs`, an HTML-to-Markdown reader for `ctx.web` that does no fetching itself. Chat lines keep link addresses (`chats.rs` header).

**C8 Per-thread tracked state**
- `engine.rs:483` `unanswered_messages_at`: "answered" means the latest `isMine` message in the same `prompts::conversation_key` (`prompts.rs:715`; channel `conversationId` = `channel:{team}:{channel}:{root}`, `graph.rs:2046`) is newer. There is no "our side" list. `isMine` comes from comparing `fromId` / address with the signed-in user (`graph.rs:1951,1990`).
- `context.rs:488` `earlier_outcome`: the newest ok `automation_run` with the same `conversationKey` (written at `run.rs:1581`). It gives Decide the outcome id, the reason and the checks.
- `rules.rs:364` `State` (`automation_state` record) holds per-automation and per-source bookkeeping (`fired_source_at`, `held_back`, `fired_conversation`, `unread_retry`). None of it is per-thread business state.
- Inbox: decisions (`lane`, `waitingSince`, `lifecycle`, `snoozedUntil`) drive the Waiting lane and "new reply while waiting" (`inbox.rs:355-366`).

**C9 Working-hours limit**
- None found for working hours in settings (searched `working_hours`, `workingHours`, `workHours`, `business_hours`). Related code: `twin/rules.rs:193` `quiet_hours`, which suppresses notifications (`run.rs:3816`). `slots.rs:18` `free_slots` assumes Mon–Fri with constants `SLOT_DAY_START_MIN/END` in `prompts.rs:~900`. `unansweredMins` is a wall-clock value from 5 to 720 (`rules.rs:860`), and the look-back is `max(wait+1h, 12h)` (`rules.rs:24`).

**C10 Tasks from outcomes**
- `run.rs:1502` creates tasks only from a report's `suggestedTasks`, needs `deliver.report` (`rules.rs:1002`), and dedups against open task text. `tasks.rs:27` `KIND="commitment"`, `STATUSES` review/todo/doing/waiting/done/dismissed, `task_save` (`tasks.rs:203`) with a `sourceId` field. Nothing in automations closes a task (searched `task_save` callers in `automations/`).

**C12 Reusable instruction packs**
- Twin playbooks (`twin/pack.rs` `PlaybookDoc`, Studio panel `view-automations.js:1145`) apply to voice and reply only. Outcome `when` / `replyInstruction` and `checks` (`CheckRef`, max 3, `rules.rs:61`) are written per workflow. None found for a shared instruction pack used across workflows.

**C13 Composed briefing**
- Templates in `ui/workspace/view-automations.js:105-230`: `daily-9am` (09:00 weekdays, calendar/needsReply/overnight/tasksDue/twinActivity → report+today+notify), `chats-digest` (18:00), `morning-brief` (08:45), and others. Reads are fixed sections (`context.rs:131` `SECTIONS`, 19 keys). `coverage.rs:13` `STREAM_SECTIONS` makes a run read only what is new since the last run.
- Reports render from stored blocks (`ui/workspace/view-reports.js:25`). Nothing reads another workflow's open items (searched `automation_run` readers in `context.rs`).

### Decisions Already in the Code
- Outcomes accept only `send_mode == "ask_approval"` (`rules.rs:~925`). Outcomes exclude `writeReplyMode`/`postTarget`/`draftReply`/`report` (`rules.rs:~907`). In the UI, Check and Outcomes are offered only on a mail trigger (`view-automations.js:1924`).
- Auto-send paths still exist elsewhere: `writeReplyMode: auto_confident` (`view-automations.js:94`) and Communication Rules `ActionMode::Auto` (`twin/rules.rs:84`).
- Claude runs: `MAX_PARALLEL = 2` (`ai/runner.rs:12`). Job claim order (`repository.rs:1845`): notification and reminder first; interactive work next; batch notes; then background (`automation_run`, `twin_reply`, auto notes) last, **at most one background Claude job at a time**. The reason is recorded in the doc comment.
- Every Claude call goes through `ClaudeRunner`, and tests use `FakeRunner` (AGENTS.md).
- Matching runs in the sync round (`engine.rs:547` `automations_after_sync`). The first round is a baseline; the cooldown is 600 s; the hourly cap is 30 (`rules.rs:10-11`).
- Channel reading is opt-in through capability `channels` (Team.ReadBasic.All, Channel.ReadBasic.All, ChannelMessage.Read.All; `graph.rs:74`). On a 403 from `joinedTeams`, discovery falls back to `memberOf` (test `graph.rs:3347`).
- The Inbox lane has a single value (`r.data["lane"]`, `inbox.rs:446`) with precedence: automated → waiting-new-reply → manual decision → critical rule → reply-in-waiting → mine → channel rules → direct. There is no tag field (searched `tags` in `inbox.rs`, `view-inbox.js`).

### Task Statements Checked Against the Code
- "app.js prepares chat_reply for channel posts; actions.rs channel_reply exists": **holds** (`app.js:2877`, `actions.rs:485`).
- "knowledge_vault mounts the legacy twin skill pack root ... separate from plugin folder grants": **holds in part**. The pack can itself resolve to a Knowledge-plugin-granted folder (`pack.rs:494,527`), but only one, and only when the Twin pref names no vault.
- "watched_channels_for_connection syncs exact refs only": **holds** (`graph.rs:2083`). `channel_matches` already accepts a name (`rules.rs:1361`).
- "ReadSet.chats reads chats only; overnightMessages = 14h/25 previews": **holds** (`rules.rs:268`, `context.rs:1534,1550`).
- "unanswered is isMine only; earlierOutcome is the only thread memory": **holds** (`engine.rs:511-540`, `context.rs:488`). Inbox decisions are a second, user-set per-message memory.
- "unansweredMins 5–720 wall-clock": **holds** (`rules.rs:860`).
- "deliver.createTasks exists": **holds**, and it is tied to `report` (`rules.rs:1002`).
- "No auto-approval anywhere": **keeps in place** `auto_confident` and comm-rule `auto` (consumers: `twin/engine.rs` send gates, `view-automations.js:94,846`).
- "Todoist out of scope; tasks live in Connect": **holds**. Tasks are local `commitment` records.
- "not the full Flows redesign": the spec's `item_mark`, `answeredBy[]` and meaning cache **do not exist** in code (searched).

### Consumers of Changed Contracts
- `Automation` / `ReadSet` / `Trigger` / `Deliver` serde shape: `describe.rs` builder schema (test `describe.rs:1119` asserts that schema keys equal automation keys), `ui/workspace/view-automations.js` `draftFromAutomation:1427` / `toAutomation:1636` / `READ_KEYS:1826`, `graph.rs:2117-2130` (reads `trigger.channels` raw JSON), contract fixtures `ui/test/fixtures/contract/automation*.json` (`engine.rs:1967`), `automation-describe.json`.
- `automation_run` record fields (`conversationKey`, `outcomeId`, `checks`, `createdTaskIds`): `context.rs:488`, `view-automations.js:446-530`, `view-reports.js`, fixtures `automation-run-*.json`, `automation-runs-page.json`.
- Inbox `lane` / `reason` / `lifecycle`: `inbox.rs:497` `attention_count` → `menu_bar.rs:176`, `ui/workspace/selectors.js` `attentionMessages` (parity test `ui/test/attention-parity.test.mjs` + `fixtures/attention-parity.json`), `engine.rs:503` critical set, `changes.rs` delta projection.
- `channels` catalog: `view-automations.js:977`, `repository.rs:2168`, `graph.rs:823`.
- `granted_roots`: `twin/pack.rs:286`, `plugins/protocol.rs:353`.

### Architecture and Layers Affected
- Native workflow engine: `automations/rules.rs` (model, validate, match), `engine.rs` (sync-round hooks), `run.rs` (execution, delivery), `context.rs` / `chats.rs` / `coverage.rs` (reads), `describe.rs` (builder schema).
- Sync and Graph: `graph.rs` (channel discovery and sync, mappers).
- Projection: `inbox.rs`, `menu_bar.rs`, `changes.rs`.
- Domain: `tasks.rs`, `twin/pack.rs`, `twin/triage.rs`.
- UI: `ui/workspace/view-automations.js`, `automations-controller.js`, `app.js`, `view-inbox.js`, `view-reports.js`.

### Integration Points
- Graph: `/me/joinedTeams`, `/teams/{id}/channels?$select=id,displayName,membershipType`, `/teams/{t}/channels/{c}/messages?$top=25`, `.../messages/{root}/replies?$top=25`, chat messages (chats.rs), channel reply post (`actions.rs:51`).
- Claude CLI via `ClaudeRunner` (2 slots). Plugins via check role (`automations/checks.rs`) and the Knowledge plugin folder grants.

### Patterns and Conventions
- Validation sentences name a field (`invalid_at`, `rules.rs:499`); `validate_tolerating` takes the builder's unresolved slots.
- Raw and typed deserialize with aliases for record migration (`RawTrigger`, `rules.rs:150`); new fields use `skip_serializing_if` defaults so older records stay byte-stable.
- UI: `data-action` with prefix `automation`, routed by the `create…Controller` factory (architecture guide R4). Workspace changes go through `mutate`.
- Tool-free classifier: quarantined `<message>`, JSON schema, Haiku model (`twin/engine.rs:2641`).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md` (automations module line 23, R1/R1b/R4), `development/development-practices.md`, `testing/testing-patterns.md` (contract fixture regeneration), `quality-gates.md`.
- `docs/superpowers/specs/2026-12-11-flows-design.md`: ideas source (section 8).
- `docs/stories/2026-12-14-budget-request-flow/` (story, technical analysis, 3 children: matching-outcomes, check-role, editor-ai). This is the predecessor work already on this branch.

### Architectural Decisions
- Background Claude work is serialized (one at a time) so it never blocks interactive drafts (`repository.rs:1838-1843`).
- Outcomes are approval-only (validated). Reply-context sources stay inside a 3.5 s budget.
- Contract fixtures are regenerated and committed with any response shape change (AGENTS.md).

### Derived Conventions
- Each read item is a `ReadSet` flag or list, plus a `SECTIONS` key, plus a `READS` label in the UI, plus a builder schema key.

---

## 4. Testing Landscape

### Existing Coverage
- Rust unit and async tests: `rules.rs` 39, `engine.rs` 32, `run.rs` 79, `describe.rs` 16, `context.rs` 10, `chats.rs` 4, `coverage.rs` 3, `inbox.rs` 5, `tasks.rs` 12, `actions.rs` channel_reply (969, 1073), `graph.rs` channel discovery and sync (3347, 3584, 3806), `twin/triage.rs` topic prompt (1693).
- JS: `ui/test/automations.test.mjs`, `automations-controller.test.mjs`, `view-reports.test.mjs`, `tasks-*.test.mjs`, `today-*.test.mjs`, `attention-parity.test.mjs`. Browser: `ui/test/browser/automations-v2-checks.mjs`, `workspace-e2e.mjs`.

### Testing Framework and Patterns
- `cargo test` with `tempfile` cores and `FakeRunner` (`ai/fake.rs`). Graph calls are faked by endpoint (`graph.rs` tests). Contract fixtures are checked with `UPDATE_CONTRACT_FIXTURES=1`. JS uses `node --test` on `.mjs` files.

### Coverage Gaps
- No test sends a Teams channel post through the Inbox reply box (`app.js:2877`).
- No test covers `channel_matches` by name feeding the watched set, or catalog refresh when channels are added.
- Nothing tests per-thread state or working hours, because neither exists.

---

## 5. Configuration and Environment

### Environment Variables
- `UPDATE_CONTRACT_FIXTURES` (tests). No env vars found for the automation domain.

### Configuration Files
- Settings record (`notifications`, time zone); `twin_settings` (`quietHours`, autopilot caps, `skillPref`); per-plugin `folders.json` grants.

### Feature Flags and Deployment Concerns
- Microsoft capabilities `channels`, `channel_send`, `chat_send` and `mail_send` are opt-in and use progressive consent (`graph.rs:55-170`). A tenant may refuse `joinedTeams` (memberOf fallback).

---

## 6. Risk Indicators

- Speculative: C1 also needs `channel_send` consent; the Inbox currently assumes `chat_send` (`workspace-e2e.mjs:476`).
- C2: three separate vault selections exist (Twin `skillPref`, Knowledge plugin grants, the Meetings `defaultKnowledgeVault`). See Existing Implementations C2.
- C3/C6: a semantic topic check already exists in Communication Rules (`SmartTopic`, `twin/engine.rs:2641`). A second classifier in workflows would be a parallel mechanism for the same purpose. Every per-item Claude call competes for one background slot (`repository.rs:1845`) out of `MAX_PARALLEL=2`.
- C4: `trigger.channels` is read as raw JSON in `graph.rs:2121`. A pattern entry would be silently ignored by sync while `channel_matches` already matches names. Catalog discovery runs only when the catalog is missing.
- C5: channel history kept by sync is capped at 25 roots and 25 replies per root (`graph.rs:35`), so "in full over a period" is not available from the cache.
- C8: the only notion of "answered" is `isMine` per conversation key; no per-thread state record exists, and the Inbox has one lane and no tags (`inbox.rs:446`). Changing lane precedence touches `attention_count`, the menu bar and the JS parity fixture.
- C9: no working-hours settings exist; the `slots.rs` Mon–Fri constants are the only working-day logic.
- C10: task creation is coupled to `report` (`rules.rs:1002`) and is impossible on outcome workflows, which forbid `report` (`rules.rs:~907`).
- "No auto-approval anywhere" keeps `auto_confident` and comm-rule `auto` in place (see Task Statements).
- Contract fixtures `automation*.json`, `automation-describe.json` and `automation-run-*.json` change with any record shape change. `describe.rs:1119` fails if schema and record keys diverge.
- Large files: `run.rs` 6.9k lines, `rules.rs` 3.6k, `view-automations.js` 2.3k.

---

## 7. Summary for Complexity Assessment

Thirteen capabilities touch every layer of the workflow stack: the record model and validation (`automations/rules.rs`), sync-round matching (`engine.rs`), run execution and reads (`run.rs`, `context.rs`, `chats.rs`, `coverage.rs`), Graph channel sync (`graph.rs`), the Inbox projection and attention count (`inbox.rs`, `menu_bar.rs`, `selectors.js` parity), Tasks (`tasks.rs`), Knowledge pack resolution (`twin/pack.rs`), the AI builder schema (`describe.rs`) and the step editor (`view-automations.js`, `automations-controller.js`). Some capabilities are one-line wiring over existing code: C1 (`channel_reply` exists, and the UI picks the wrong kind), parts of C2 (`discover_knowledge_vaults` exists) and part of C4 (`channel_matches` already matches names). Others have no foundation: per-thread tracked state with an "our side" list (C8), working-hours settings (C9), link previews (C7), composed briefings over other flows' items (C13), reusable instruction packs (C12) and task closing (C10).

The new ideas are meaning matching with examples (a Haiku topic classifier exists only in Communication Rules), a per-conversation state record that sits alongside Inbox decisions, and name-pattern channel discovery that refreshes the catalog. All Claude work shares 2 slots, and background runs are serialized to one, so per-item classification adds load to that queue. Every serialized record change drags contract fixtures and the builder-schema key test with it.

Testing is strong around existing automations (about 190 Rust tests across the module, JS view and controller tests, browser checks) and Graph channel sync. Nothing tests the Inbox channel reply path. Tracked state, working hours, link previews and briefing composition are untested because they do not exist. Key risks: duplicate mechanisms (semantic relevance, vault selection, auto-send paths kept alongside "no auto-approval"), the 25-message channel cache limiting "read in full", and a change to Inbox lane precedence reaching the menu-bar count and the parity fixture.

---

## 8. External References

- `docs/superpowers/specs/2026-12-11-flows-design.md` (resolved; named as a source of ideas only). Relevant points:
  - Record sections When / Match / Mark / Track / Read / Skill / Do. Limits: "at most one meaning match per flow, at most 5 examples, at most 8 track states".
  - Meaning: "Cheap filters (surface, sender, channel, keywords) run first ... one batched Claude call judges the new items against every enabled flow's meaning description and returns `{flowId, sourceId, match, why}` ... small model, no tools ... 30 s timeout ... cached per (flow, source) ... per-hour cap".
  - Marks: an `item_mark` per (flow, conversation) holding lane, tag, SLA due time, counts and state. Precedence: "manual lane override (`decisions`) → flow marks → today's rules"; a mark lifts an item past the automated-sender and channel filtering.
  - Track: "my reply → `waiting`; their reply → back to the first state; a reply by someone on `answeredBy[]` after the other side's latest message → `done`". SLA uses working hours from Settings, with a notification when within 30 min.
  - "A flow whose Do has only Mark, Track, notify or Today card does not start a Claude run". Only one flow replies per conversation per message.
  - Channel name pattern "matches against the joined-channels catalog ... matched channels join the watched set".
  - Prerequisite fix: "must prepare `channel_reply` for channel sources".
- `docs/stories/2026-12-14-budget-request-flow/` (resolved; the predecessor story on this branch): outcomes, checks, recipient filter and editor AI are already built.

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- What `sanitize` does: `<` becomes `‹`, `>` becomes `›`; control characters and `invisible()` characters (`prompts.rs:730`: U+200B–200F, U+202A–202E bidi overrides, U+2060–2069, U+061C, U+FEFF, U+FFF9–FFFB, tag chars U+E0000–E007F) are dropped; the result is trimmed and then capped by `cap_chars` (`prompts.rs:765`), which keeps at most `cap` chars, the last being `…`, which counts toward the cap.
- A separate function, `clean_output` (`prompts.rs:788`, `pub(super)`), cleans Claude's own output. It keeps angle brackets, and the UI escapes them on display.
- `checks.rs:298-299` builds the extract trigger block: subject through `sanitize_line(…,300)`, body through `sanitize_text(…, MAX_MESSAGE_CHARS)`.
- `checks.rs:308-310` builds the check_input item: id at 100, name at 200, description at 200.
- `context.rs:458-465` (`check_item_block`) gives Decide each check's label at 40, value at 200 (or "not found") and note at 200.
- `context.rs:1049/1056` builds the message title at 300 and the body via `sanitize_text`.
- `context.rs:579-581` handles chat lines: from at 120, text at `CHAT_LINE_CHARS`.
- `context.rs:179/186` gives the automation name at 80 and the prompt at `PROMPT_MAX`.
- `context.rs:436-439` handles outcome id, name, when and reply_instruction.
- `run.rs:693,711-712,1093-1095,1722,1730` handles flow and outcome names, the subject, task titles and log lines.
- `tracked.rs:258` gives the flow name at 80 in the task "Done" log.
- `plugins/services/checks.rs:79,106,122-123` handles the plugin check note (`NOTE_CAP` 200), the label at 40, and the input name and description at 200.
- `plugins/manager.rs:701` gives the check error message at 200.
- Tests: `prompts.rs:2055-2084` covers angle brackets, controls, bidi and zero-width characters, the cap with `…`, and U+2028/2029 and CRLF handling in `sanitize_text`.
- Its only production caller is `open_tracked_among` (`tracked.rs:307`). That function sorts the matched flows by lowercased name, then id, and the first flow that opens wins.
- Its only production caller in turn is `automations/engine.rs:115`, on the event path. For each new conversation with no item, the first message whose `matched` openers pass `rules::opens_tracked` (`rules.rs:1811`) gets an item. `opens_tracked` means `a.track.is_some() && trigger_fires(a, ChannelSelector::from_trigger(&a.trigger), batch, critical_ids, m)`, so opening is gated by the flow's trigger filters only.
- After opening, `engine.rs:118-127` sets title and channel, then calls `apply_messages` and `save_tracked_completing`.
- Tests: `tracked.rs:1003,1022,1045` (open_tracked) and `:1081,1087` (open_tracked_among tie-break). `tracked.rs` has 37 tests in total.
- `CheckResultKind` is defined at `plugins/services/checks.rs:42`: `Yes | No | Error`, serialized in lowercase, and re-exported via `workspace/plugin_data.rs:15`.
- `approval_json` (`checks.rs:63`): `{id,label,value,result,note}`.
- Producer: `run_checks` (`checks.rs:150`). It reuses the latest non-Error result for the same `(plugin,id)` from `earlier`, marked `reused: true`. Otherwise it runs one extract run (`run_extract`, 60 s timeout, tool-free, trigger mail only) and then `PluginCaller::ask_check` for each check. Every failure becomes an `Error` with one of the reasons `NOT_AVAILABLE`, `NOT_FOUND` or `NOT_READ`. It returns `None` when Stop fires.
- `run.rs:1395-1422`: `earlier` comes from `context::earlier_outcome(…).checks`. `run_checks` results go to `context::check_items` and then `built.input["checks"]`, and `log.checks` is set.
- `run.rs:71,112` (`RunLog.checks`): written as `checks[]` of `record_json` on the `automation_run` record when the list is non-empty.
- `run.rs:233` (`OutcomeRun.checks`) and `run.rs:635`: the held approval's `fields["checks"]` gets `approval_json`.
- `run.rs:736` (`outcome_hold`): any `Error` result, or a configured `CheckRef` with no result, holds auto-send with the message "Check \"…\" could not run".
- `context.rs:448/458` (`check_items`, `check_item_block`): `<item kind="check">` blocks for Decide.
- `context.rs:484,512` (`EarlierOutcome.checks` via `from_record`).
- UI: `ui/workspace/view-automations.js:452-470` (`checkRow`, `checksBlock`, `CHECK_RESULT` maps yes/no/error) renders the run detail (`:492`) and the approval (`:729`), reading `label||id`, `result`, `value` and `note`.
- Tests: `checks.rs:399-598` has 5 tests: accept_value, extract tool-free, invalid JSON, cancel, and a missing plugin check def.
- Check inputs reach Claude only from the trigger mail (subject and body), never from the thread (`checks.rs:1-5`, `:32-34`).
- AC16, "add a tracked item when a kept post needs an answer": today the only path into `open_tracked` is the `engine.rs:115` event loop, gated by `opens_tracked` (trigger filters plus `a.track`). No relevance or AI result feeds it. Holds as "a mechanism exists". Nothing calls it from a run or digest path.
