> Sliced from ../../technical-analysis.md for child `briefing-templates`. All slices are in the codemie-connect repository; every finding of the parent applies.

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

- Other consumers: `run.rs:226` (`ParsedWorkflowOutput::Relevance`), `:1403` (`read_posts`), `:1648` (SYSTEM/SCHEMA), `:1693` (`parse`), `:1909` (`mark_kept`), `:1920` (`track_needs_answer`); `engine.rs:1272,1316` (`sync_kept_marks`); `context.rs:599,1932` (`handle`, `read_posts`); `chats.rs:87,373` (`LinkCard`); `rules.rs:1510` (`relevance::validate`). `track_needs_answer` (`:328`) opens items through `tracked::open_tracked_replaying` (`:346`).
- `rules.rs:1258`: validation requires a prompt when `runs_claude() || track.is_none()`.
- `rules.rs:2320`: event matching skips flows that do not run Claude ("never starts a run").
- `engine.rs:1410`: `AutomationRunNow` refuses with "This flow only tracks; there is nothing to run."
- `describe.rs:49,1913`: docs and a test.
- `rules.rs:5665-5674`: tests.
- UI mirror `runsClaude` (`ui/workspace/view-automations.js:1636`) counts prompt, outcomes, `report/today/notify/createTasks/stageVaultNote` and `d.reply !== 'off'`. `tracksOnly` (`:1641`) adds `draftReply/writeReplyMode/postTarget`. `promptOptional` (`:2959`) uses it to label the instructions field "optional".
- Rust: no `move_to` or `moveTo` anywhere in `src-tauri/src` (searched `move_to|moveTo` in `*.rs`). The only hits are a test name (`engine.rs:2534`) and an unrelated local in `commands/status_smoke.rs:755`.
- UI: `moveTo` exists only as the Today-layout controller function `moveTo(id, x, y, orig)` (`ui/workspace/today-controller.js:152`, returned at `:449`) and a canvas call (`ui/sprite.js:29`). Neither relates to outcomes.
- `Outcome` (`automations/rules.rs:581`) has these fields today: `id`, `name`, `when`, `reply_instruction`, `send_mode`, `mention`, `approves_request`, `add_task`.
- Validation: `tracked.rs:759` returns the error "Choose one of the stages." on field `track.onMyReply`.
- UI: `TRACK_MOVES` (`ui/workspace/view-automations.js:1548`), plus draft read and write at `:1564` and `:1621`. Tests: `tracked.rs:1018`, `rules.rs:5622,5700`, `ui/test/automations.test.mjs:2141,2169`.
- `engine.rs:143`: sync round, after `apply_messages`.
- `engine.rs:1098`: `set_manual_first`.
- `engine.rs:1123`: `undo_manual_done`.
- `engine.rs:1304`: manual stage set.
- `tracked.rs:385`: `open_tracked_replaying`.
- Writers that call plain `save_tracked` and bypass the completing function: `open_tracked` (`:301`, opens in a needs-us stage) and `reconcile_for_flow` (`:608`). `reconcile_for_flow` runs on flow save (`engine.rs:1278`) and can move items when stages change. Tests call `save_tracked` directly at `engine.rs:2385,2413,2803,4811`.
- Module consumers: `rules.rs:7,1508,2677`, `describe.rs:251`, `mod.rs:30` (re-exports), `relevance.rs:346`, and `engine.rs` throughout (`:4`, `:57-183`, `:1088-1304`, `:1683`).
- `run.rs:1771` sets it only when the gate's outcome is `TwinOutcome::AutoSent { sent_lines > 0 }`, which means an automatic send during the run. `run.rs:1949` pushes it, next to `approval_held` (`:1948`).
- Approved replies: a reply held for approval leaves `delivered: ["approval_held"]` and an `approvalId` on the run. The user's approval moves the `twin_approval` record from `pending` to `dispatching` (`twin/digest.rs:1488-1494`). Nothing found writes `reply_sent` or changes `delivered` on the run afterwards (searched `"delivered"` writers: only `run.rs:1940-1955`, `repository.rs:1269` which removes `notification_queued`, and `changes.rs:1516` in a test).
- `rules.rs:1566`: "An outcome that approves a request cannot send on its own." So an `approves_request` outcome cannot reach `AutoSent`.
- Consumers: `inbox.rs:93-118` `auto_sent_keys`, which marks the conversations whose newest `ok` run per flow has an `outcomeId` and `reply_sent`. Tests: `inbox.rs:1548-1585`, `changes.rs:1073`, `run.rs:5996-7218`.
- `normalize` (`:969`) trims it and drops it when empty. `run.rs:1990,2159` copies it onto `automation_run.data.templateId`.
- Workflow templates (`ui/workspace/view-automations.js:112-185`: `daily-9am`, `friday-wins`, `pre-meeting-dossier`, `post-meeting-tasks`, `sla-watchdog`, `chats-digest`, `custom`) each set `templateId`.
- The test `ui/test/automations.test.mjs:1194` checks that it is saved.
- The name also appears in meetings: `meeting_notes {templateId}` (`meetings/notes_ops.rs:62`, `ui/workspace/meetings-controller.js:572`).
- Its only caller is `describe.rs:173`, inside `automation_describe`.
- UI caller `ui/workspace/automations-controller.js:373-390` sends `current` and then puts these back from the form after the result: `id, enabled, profile, model, cap, templateId, category, catchUp, extraRefDirs, track`.
- Tests: `describe.rs:913`, `:1458-1512`, `rules.rs:3478`.
- One stage resolver: `Track::target` is the only place an event becomes a stage (`tracked.rs:103`). The latest outcome is read only by `context.rs:490 earlier_outcome`, from runs that are `ok`, match automation and conversation key, and have `outcomeReason`; it returns `outcomeId`. It is used by `run.rs:1473` and `context.rs:209`. It is not used by tracking.
- `reply_sent` means "Connect sent it automatically" (`inbox.rs:93` doc). An approved send is recorded on `twin_approval` and `action` records, not on the run.
- A relevance digest always goes to Report and Today (`run.rs:1940`).
- Spec: "kept posts reuse `relevance::render_digest` (`relevance.rs:259`)". The function exists. It takes `&[Kept]` with `label`, which is not stored, and it emits its own "Links" and per-conversation headings and an empty-state paragraph.
- Spec: "A briefing without that section starts no Claude run (the `runs_claude` predicate)". Today `runs_claude` is true whenever `deliver.report` or `deliver.today` is set, and every existing template sets one of them. It keeps `rules.rs:1258/2320` and `engine.rs:1410` in place.
- Spec: "`moveTo` … instead of `onMyReply`". `moveTo` does not exist on outcomes. `onMyReply` is applied in `apply_messages`, which has no repository access and does not read run outcomes. It holds `Track::target` and `apply_messages` in place (consumers: `engine.rs:142`).
- Spec: "the `tracked.rs` save function checks … `reply_sent` after the user approved or sent it". `reply_sent` is written only for automatic sends, and `approves_request` outcomes cannot send automatically (`rules.rs:1566`). The spec names one save function; there are two writers, `save_tracked_completing` and `save_tracked` (used by `open_tracked` and `reconcile_for_flow`).
- `Outcome`: `rules.rs` validation, `describe.rs:296-308`, `engine.rs:1570` (send-revision compare), the UI outcome editor and the contract fixtures.
- `Track`/`TrackedItem`: `engine.rs` sync and manual paths, `relevance.rs:346`, UI `TRACK_MOVES`.
- `delivered[]`: `inbox.rs auto_sent_keys`, `repository.rs:1269`.
