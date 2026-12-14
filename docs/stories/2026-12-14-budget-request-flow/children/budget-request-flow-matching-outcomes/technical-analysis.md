> Sliced from ../../technical-analysis.md for child `matching-outcomes`. All slices live in the codemie-connect repository, so every finding of the parent applies; read the sections named in the child story's Context first.

# Technical Research

**Task**: automations workflows rules trigger mail subject recipient twin autopilot reply draft send skill allowed-tools bash codemie cli knowledge vault thread history
**Generated**: 2026-12-14
**Research path**: filesystem

---

## 1. Original Context

User request (verbatim): let's design approach how I can implement automation in connect that is more advanced that current one and do it in simple way. my flow is the following
1. I monitor emails and check once that have budget in title and where I in to as well.
2. for each such email if it's new, I look at content and check epam and project codemie codes, and approval from budget owner. Projects should match, approval from budget owner should be in place, if requestor is budget owner, it's - autoapprove
3. After that I need to run claude skill (global) that checks that codemie project exists in codemie
4. if all good, I reply and tag Oleksandr (see my communication preferences in my personal knowledge base) and send email
5. if projects are misaligned, I reply to author asking to create project in codemie named after project in epam
6. if no budget owner approval - I ask for approval
7. check few recent email threads and personal knowledge/communication to build picture.
I want to be able to cover such flows by connect capabilities.

Context for the analyst: an unapproved design docs/superpowers/specs/2026-12-11-flows-design.md proposes a large 'Flows' concept (merging Workflows/automations and Communication Rules/Twin; match by meaning, marks, track states, skill commands via allowed-tools Bash patterns, plugin steps). An approved design docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md (in progress on this branch) adds a reply-context plugin role. Research what EXISTS today on main for: automations/workflows (rules.rs, triggers on new mail, subject/keyword filters, To/CC recipient filters, read sets, instructions, actions draft/send reply/tasks, writeReplyMode), how a run is built (ai/command.rs FOLDER_READ_TOOLS, dontAsk, whether global ~/.claude skills or Bash/CLI can be used), Twin/Communication Rules auto-reply and Autopilot gates, mail reply send path with mention/CC of a person, thread history reading (recent threads with sender), knowledge vault/plugin access, and how a run can branch on outcome (one prompt deciding between approve/misaligned/ask-for-approval replies). Identify the smallest gap set to make this budget flow work end to end with drafts the user confirms. Never write the word for the user's personal assistant app in output; call it 'personal knowledge base'.

Scope updates from the coordinator (user): (a) the capability must be general — a user describes a flow and Connect runs it; budget requests and client-channel monitoring in Teams (unanswered client posts, SLA, who on our side answered) are the two worked examples; cover Teams channel sync/watched channels, unanswered detection, Inbox lanes/marks, notifications. (b) Flows should ideally be created through a chat-like interface where Claude crafts the flow from building blocks (triggers, filters, reads, checks/skills, actions) via a Connect API; cover the Ask/chat surface, tool/MCP surface exposed to Claude runs, plugin ctx APIs, automation record validation, and how a Claude run could create or edit an automation record safely.

---

## 2. Codebase Findings

Branch `feat/reply-context-plugins` differs from `main` only by the design doc `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md`; all code below is main.

### Existing Implementations

**P1 — Notice new mail with "budget" in the subject that is addressed to me**
- `Trigger::Event{event: mail_from, senders, keywords, scope, mention_or_name, unanswered_mins}` — `src-tauri/src/workspace/automations/rules.rs:51-87`. Matching `message_matches` `rules.rs:1021-1058`: skips `is_mine`; `mail_from` requires `channel=="mail"` and `sender_matches` (address, `@domain`, bare domain; empty `senders` matches nobody for mail — `sender_matches` iterates `any` over an empty list). Keywords: case-insensitive whole-word match over `title + " " + text` (`keywords_match` `rules.rs:972`), not subject-only. Max 20 keywords / 60 chars (`rules.rs:666`).
- To/Cc filter: none found. `MessageIn` (`rules.rs:309-329`) carries no recipients. Mail records do store `to`, `cc` (`src-tauri/src/workspace/graph.rs:1930`, from `toRecipients,ccRecipients` in the delta `$select` `graph.rs:1068`); `actions.rs:66` counts them (`unique_mail_recipients`) for reply-all choice.
- "New once": `State.seen_messages` / `fired_sources` dedupe, cooldown, hourly cap, no-overlap (`rules.rs:272-305`, `888-947`, `match_event_batch` `rules.rs:1062`).

**P2 — Read the mail body and judge codes/approval; branch into one of three replies**
- Run input: `context::build` `src-tauri/src/workspace/automations/context.rs:171`; trigger thread via `trigger_conversation` `context.rs:520` (uses `prompts::draft_context`/`reply_thread`). Trigger mail full text read as `uniqueBody` (`ai_jobs.rs:461-475`, exercised in `run.rs:2378`); deadline 12 s, falls back to the stored `bodyPreview` (`ai_jobs.rs:456-459`).
- Output: one structured answer per run — `AUTOMATION_SCHEMA` `src-tauri/src/workspace/prompts.rs:255` (`title, summary_markdown, items, draft?, confidence, riskFlags`); report variant `REPORT_WORKFLOW_SCHEMA`. Branching is only in prose inside one `draft`; no outcome/label field, no "no reply" decision field other than omitting `draft` (`plan_reply` returns `ReplyPlan::None`, `run.rs:357-359`).

**P3 — Run a global Claude skill that calls a CLI (`codemie` project check)**
- `build_command` `src-tauri/src/ai/command.rs:118-220`: no folder → `--tools ""`, `--disable-slash-commands`, `--setting-sources ""`. Folder run → `--tools Read,Grep,Glob,Skill` (`FOLDER_READ_TOOLS` `command.rs:31`), `--permission-mode dontAsk`, `--setting-sources project`, empty MCP config, `--add-dir` for reference folders. Test asserts `~/.claude` settings never load (`command.rs:404-406`).
- Folder exists for an automation only when `read.knowledgeVault` and the Reply skill pack root is usable (`run.rs:922-961`); skills visible are the vault's project skills, not `~/.claude/skills`. No `Bash`, no `--allowedTools`. None found for running a CLI from a workflow.
- Plugins: `ctx.claude.run` (`src-tauri/src/plugins/services/claude.rs:1-12,241-260`) — tool-free without `folder`, read/edit tools with it; `ctx.claude.installSkill` writes `~/.claude/skills/<name>/SKILL.md` after user confirm (`plugins/services/skills.rs:1-6`) — installs, never executes.

**P4 — Reply to the sender and tag/CC a person; send after my confirmation**
- `Deliver{draft_reply, write_reply_mode: auto_confident|ask_approval|draft_only, post_target, notify, today, report, create_tasks, stage_vault_note}` `rules.rs:218-229`, validated `rules.rs:712-750` (reply modes only for message triggers or with `postTarget`).
- `plan_reply` `src-tauri/src/workspace/automations/run.rs:320-392`: `draft_only`/none → Inbox draft; `ask_approval`/`auto_confident` → Twin gate (`WorkflowSend`, `workflow_comm_rule` threshold 0.85, `run.rs:549-562`); held items become `twin_approval` records resolved by `TwinApprovalResolve` (`models.rs` Operation list). `auto_confident` sends only when enabled and gate passes.
- Mail send: `prepare_action` `src-tauri/src/workspace/actions.rs:229`; `mail_reply` body is `{"comment": text}` to `/reply` or `/replyAll` (`actions.rs:361-396`, endpoint `actions.rs:40`); reply-all auto when 2–8 recipients (`resolve_mail_reply_all` `actions.rs:80`). Recipients are re-read from Graph and shown in the review (`actions.rs:383-395`, re-checked `actions.rs:696-717`). Adding a To/Cc recipient (e.g. Oleksandr) or an Outlook `mentions` entry: none found; only a follow-up of my own mail sets `toRecipients/ccRecipients` (`actions.rs:357`). Twin mail dispatch uses the same endpoint (`twin/engine.rs:937,1098`).

**P5 — Build a picture from recent threads and my communication preferences**
- Read set `ReadSet` `rules.rs:184-206`: `triggerConversation`, `mailFromSenderDays` (≤30, `sender_mail` `context.rs:911` — cached mail from the same address, newest first, capped `MAX_SENDER_MAIL`), `needsReply`, `waiting`, `twinActivity`, `knowledgeVault`, `extraRefDirs` (added to the pack's `extra_dirs`, `run.rs:925-931`), `chats` (≤20 chat ids, ≤7 days).
- Reply skill pack / playbooks / voice: `twin/pack.rs`, ops `SkillPackStatus, SkillPlaybookSave, SkillContextSave, SkillRefFolderAdd, SkillLearnVoice`. The approved reply-context design reworks this into plugin layers (design §9 "Today's Reply skill pack becomes a built-in layer").

**P6 — Watch client Teams channels for unanswered posts / SLA / who answered**
- Watched channels: `watched_channels_for_connection` `graph.rs:2062` = channels named by enabled `comm_rule` (targetKind channel) or by enabled automation `trigger.channels`; synced by `sync_watched_channels` `graph.rs:1359` (needs `channels` permission), stores root + replies with `replyToId` (`graph.rs:1487-1530`).
- Trigger `channel_message` + `channels` + `unansweredMins` (≤12 h, `rules.rs:24`, test `rules.rs:1488`). Unanswered = no message of mine later in the same `conversation_key` (`engine.rs:458-519`, `prompts.rs:547`). "Answered by a colleague / our side": none found — only `isMine`; Teams records carry display name and `fromId`, no address (`rules.rs:1692` test name).
- Template `sla-watchdog` (critical + 30 min unanswered → notify + draft) `ui/workspace/view-automations.js:146-155`.

**P7 — Inbox lanes, marks, notifications**
- Lanes `critical|reply|fyi|low|waiting`, reasons per lane: `inbox::project_with` `src-tauri/src/workspace/inbox.rs:71-470`; lane rules (records with `lane:"critical"`) `inbox.rs:232`; decisions via `InboxDecision/InboxBulkDecision`. Marks/tags/tracked states set by an automation: none found (proposed in flows-design §3).
- Notifications: `deliver.notify` (quiet hours honoured, tests `run.rs:2913,2994`); failure notifications `run.rs:2476-2571`; menu-bar needs-you count (`624da2f4`); held-approval count on the Automations nav (`ui/workspace/shell.js:128-129`).

**P8 — Create/edit a flow by describing it in chat**
- Save path: `Operation::AutomationSave` → `normalize()` + `validate()` (`engine.rs:684-700`, `rules.rs:381,514`), max 50 (`engine.rs:19`); UI sends through the store's `mutate`. UI templates `WORKFLOW_TEMPLATES`/`TEMPLATES` `view-automations.js:100,175`; editor opens a draft from a template (`automations-controller.js:932-935`).
- AI-assisted "describe it": none found in this repo. Ask/chat page: none found in `ui/workspace` (NAV `shell.js:12` has no Ask); capability strings in `plugins/capabilities.rs:117,375` suggest it lives in a marketplace plugin — not verified here.
- Tools/MCP exposed to Claude runs: none (`--strict-mcp-config` with `{"mcpServers":{}}` everywhere, `command.rs:33`). Plugin ctx has no automation read/write service (grep of `plugins/services/*.rs` for `automation`: only a markdown comment).

### Decisions Already in the Code
- Runs never load the user's `~/.claude` settings, hooks, or MCP; "a run fed with other people's messages gets no `permissions.allow`" — `command.rs:101-107`. Alternative (allowlisted Bash) is only proposed (flows-design §4a).
- Every outbound reply or post from a workflow goes through the Twin's single gate (`plan_reply` comment `run.rs:315-319`; tests `run.rs:3376,3676`). `ask_approval` and bracketed-gap `auto_confident` both hold (`run.rs:3487`).
- Mail reply text is `comment` only; recipients come from Graph at prepare and confirm time and must match the review (`actions.rs:696-717`) — recipients are not author-controlled.
- Keyword matching is whole-word over subject+body (`rules.rs:971-982`), not subject-only.
- Unanswered is per-user (`isMine`), not per-team (`engine.rs:483-496`).
- Plugin `deliver` to mail/teams only messages the user themself, held for Confirm; plugin-named recipients ignored (`plugins/services/deliver.rs:1-6`).
- Automation records live in the `personal` workspace as local `automation` records; contract fixtures must be regenerated when response shapes change (AGENTS.md rule; test `run.rs:3073,3492`).

### Task Statements Checked Against the Code
- "check ones that have budget in title" — contradicted in part: keywords match title or body (`rules.rs:1057`).
- "where I am in To" — no filter exists; `to`/`cc` are stored on the record (`graph.rs:1930`) but not in `MessageIn`.
- "for each such email if it's new" — holds: dedupe via `State` (`rules.rs:272-305`).
- "run claude skill (global)" — contradicted for today's runs: global skills and Bash are excluded (`command.rs:31,404-406`).
- "reply and tag Oleksandr … and send" — send-after-confirm holds (`ask_approval`/draft); adding him as recipient or Outlook mention: none found (`actions.rs:361-396`). Plain text "@Oleksandr" in body is possible.
- "one prompt deciding between approve/misaligned/ask-for-approval" — holds only as free text in one `draft`; no outcome field to route recipients/actions (`prompts.rs:255`).
- "personal knowledge/communication" — partially holds via `knowledgeVault` + `extraRefDirs` (`run.rs:922-961`); whether the personal knowledge base folder is the pack root is unverified (user setup).
- Context claim "flows-design unapproved; reply-context design approved, in progress" — holds: only the reply-context doc is in the branch diff; flows-design is untracked (git status).
- Flows-design §9 prerequisite "Inbox reply box always prepares chat_reply for Teams" — holds on main (`ui/workspace/app.js:2696`).
- Scope (b) "Connect exposes an API Claude uses to craft the flow" — no such API or tool surface exists (P8).

### Consumers of Changed Contracts
Contracts the gap set would touch, with current readers:
- `Automation` / `Trigger` / `ReadSet` / `Deliver` JSON: `rules.rs` (validate, match), `engine.rs` (save, matching, unanswered), `context.rs` (build), `run.rs` (plan_reply, folder), `graph.rs:2062` (reads `trigger.channels` raw JSON), UI `view-automations.js`, `automations-controller.js`, tests `ui/test/automations*.test.mjs`, contract fixtures (`run.rs:3073,3492`), v1 compat test `rules.rs:1940`.
- `MessageIn`: `rules.rs` matching, `engine.rs:458-519`, `rules.rs:1259 from_record`.
- `AUTOMATION_SCHEMA` / `parse_automation`: `run.rs:963-1000`, `prompts.rs:2312-2436` tests.
- `build_command`/`FolderRun`: automations `run.rs:956`, Twin `twin/engine.rs:2370`, plugins `plugins/services/claude.rs:241`, tests `command.rs:384-506`.
- `mail_reply` prepare/confirm review: Inbox UI `app.js:2696`, Twin dispatch `twin/engine.rs:937,1098`, `plan_reply`.

### Architecture and Layers Affected
- Native workspace domain: `workspace/automations/{rules,engine,context,run}.rs`, `workspace/actions.rs`, `workspace/twin/{engine,rules,pack}.rs`, `workspace/graph.rs`, `workspace/inbox.rs`, `workspace/prompts.rs`.
- AI runner: `ai/command.rs`.
- Plugin services: `plugins/services/{claude,skills,m365,echo_read,deliver}.rs`.
- UI: `ui/workspace/view-automations.js`, `automations-controller.js`, `app.js`, `shell.js`.

### Integration Points
- Microsoft Graph: mail delta, `uniqueBody`, `/reply`, `/replyAll`, Teams channel messages/replies, `joinedTeams`.
- Claude CLI / `codemie-claude` profiles (`--profile`, `--max-budget-usd`).
- Bundled CodeMie CLI (`codemie`) — not invoked from any Claude run today.

### Patterns and Conventions
- Workspace changes via `workspace_request` typed `Operation` + store `mutate` (op id, revision).
- Validation errors `invalid_at(field, msg)` (`rules.rs:373`).
- Claude through `ClaudeRunner`; tests with `FakeRunner` recording `RunSpec`.
- Untrusted text wrapped in `<item>`/`<instructions>` blocks with sanitize (`context.rs:180-183`).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md` — module map; automations row; plugin "Still Echo-only" list.
- `.ai-run/guides/testing/testing-patterns.md` — `test_core`, `FakeRunner`, contract fixtures.

### Architectural Decisions
- `docs/superpowers/specs/2026-12-11-flows-design.md` (unapproved, untracked): flow record, meaning match, marks, skill commands via `allowed-tools` Bash prefix patterns approved per flow (§4a), Describe it + Test on 7 days (§5), Comm Rules as preset (§6), channel_reply prerequisite (§9).
- `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` (approved, branch): reply-context plugin role, Reply skill pack as built-in layer, Knowledge 2.0.

### Derived Conventions
- New run capabilities are expressed as `RunSpec` fields with matching `command.rs` tests asserting exact args.

---

## 4. Testing Landscape

### Existing Coverage
- `rules.rs` tests: validation, sender/domain/keyword matching, scope, mention, unanswered cap, dedupe/cooldown (`rules.rs:1417-2412`).
- `engine.rs:1956,2070` unanswered waits; `run.rs` 40+ async tests incl. Twin-gate routing (`3376`), drafts (`2386`), notifications, contract fixtures.
- `command.rs:384-506` exact CLI args; `actions.rs:776` reply-all rule; `graph.rs:3320` watched channels.
- UI: `ui/test/automations.test.mjs`, `automations-controller.test.mjs`, `twin-model.test.mjs`.

### Testing Framework and Patterns
`cargo test` inline modules, `test_core`, `FakeRunner`, `FakeGraph`; `node --test`; contract JSON in `ui/test/fixtures/contract/`.

### Coverage Gaps
- No test of recipient (To/Cc) filtering — feature absent.
- No test of a Claude run executing a CLI — feature absent.
- No test of adding recipients to a `mail_reply`.

---

## 5. Configuration and Environment

### Environment Variables
`CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` and no-update-check set per run; profile env vars removed (`command.rs:205-213`).

### Configuration Files
`~/.codemie/codemie-cli.config.json` (profiles, read by `ai/profiles.rs`); Reply skill pack preference in `twin_settings` (`skill_pref`).

### Feature Flags and Deployment Concerns
Graph write capabilities `mail_send`, `chat_send` are opt-in consents; `channels` read permission needed for watched channels (`graph.rs:1369`). `WORKSPACES_HIDDEN` limits to `personal`.

---

## 6. Risk Indicators

- Speculative: a To/Cc trigger filter needs `to`/`cc` carried into `MessageIn` (`rules.rs:1259`) — stored data exists, matcher does not.
- Speculative: the three-way outcome needs either recipient changes per outcome (add Oleksandr) or a structured outcome field; today `mail_reply` cannot add recipients (`actions.rs:361-396`) and the schema has no outcome (`prompts.rs:255`).
- Running a global skill that calls `codemie` contradicts the recorded isolation decision (`command.rs:101-107`); flows-design §4a is the only proposed mechanism and is unapproved.
- Mail body read falls back to `bodyPreview` (≈255 chars) after 12 s (`ai_jobs.rs:456-459`) — approval text may be missing.
- Keyword "budget" also matches body text (`rules.rs:1057`) — false triggers.
- Client-channel "who on our side answered" has no data notion of "our side" (Teams has no addresses; unanswered is `isMine` only, `engine.rs:483`).
- Reply skill pack / knowledge vault is being reworked by the approved reply-context design (§9) — `read.knowledgeVault` semantics may move under it.
- Twin gate (`twin_approval`) and Communication Rules overlap with flows-design §6; keeping workflows' `writeReplyMode` keeps that gate as the send path (see Task Statements).
- No API/tool surface for Claude to create automations (P8); a chat-crafted flow would cross the `AutomationSave` validation boundary and the "no MCP in runs" decision.
- Inbox channel replies prepare `chat_reply` (`app.js:2696`) — channel-monitoring drafts sent from Inbox fail.

---

## 7. Summary for Complexity Assessment

The budget flow is mostly expressible by today's workflow automation: a `mail_from` event trigger (senders must be listed, e.g. `@epam.com`) with keyword `budget`, `triggerConversation` + `mailFromSenderDays` + `knowledgeVault`/`extraRefDirs` reads, one instruction that judges codes/approval and writes one reply, and `writeReplyMode: ask_approval` or `draft_only` so the user confirms. Layers touched by the gaps: automations rules/engine/context/run, prompts schema, `actions.rs` mail reply, `ai/command.rs`, and the automations UI; the client-channel example adds `graph.rs`/`engine.rs` unanswered logic and Inbox.

Gaps found against today's code: (1) no To/Cc-includes-me filter (data stored, not matched); subject-only match absent; (2) no CLI/skill execution in runs — global `~/.claude` skills and Bash are excluded by design; (3) mail reply cannot add a recipient (Oleksandr) or a real mention; (4) no structured outcome to drive different recipients/actions per branch; (5) unanswered is per-user, no "our side"; (6) no marks/tracked states; (7) no Describe-it / chat creation, no tool/MCP surface, no plugin ctx for automations. Items 3–4 and 2 are the novel ones; 2 reverses a recorded security decision.

Test posture is strong (inline Rust tests with `FakeRunner`, exact-arg command tests, contract fixtures), so changes to `Automation` JSON or responses need fixture regeneration. Key risks: isolation reversal for CLI calls, overlap with the unapproved Flows design and the in-progress reply-context design, and the preview-only fallback for mail bodies.

---

## 8. External References

- `docs/superpowers/specs/2026-12-11-flows-design.md` — resolved (untracked in repo). §4a: skills declare `allowed-tools` Bash prefix patterns (`Bash(codemie sdk projects get:*)`); refused first words include shells, interpreters, `env`, `eval`, `sudo`, `curl`, `wget`, `nc`; approved per flow (`commands[]` + SKILL.md hash); run adds `Bash` and `--allowedTools` patterns with mode `dontAsk`; edit runs never get commands; output (exit code, first 2 KB) in run log. §5: Describe it → validated flow record opened for review, nothing saved until Save; Test on last 7 days; new flows start off. §9: Inbox must prepare `channel_reply` for channel sources.
- `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` — resolved (committed on branch, `65443920`): adds a reply-context plugin role; §9 Reply skill pack becomes a built-in layer; §10 Knowledge 2.0 in marketplace; §8 `ctx.replyContext.sent`.
- The personal knowledge base (communication preferences) — not a path named; unverified, location depends on the user's Reply skill pack / reference folders.
