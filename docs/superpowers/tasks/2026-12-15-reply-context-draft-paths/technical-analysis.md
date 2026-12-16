# Technical Research

**Task**: reply-context drafts twin voice
**Generated**: 2026-12-15
**Research path**: filesystem

---

## 1. Original Context

Slice 2 of the approved design docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md, on branch feat/reply-context-plugins (continue on it; slice 1 — the core reply-context plugin role — is committed there; its run records are in docs/superpowers/tasks/2026-12-14-reply-context-plugins/ — spec.md, plan.md, technical-analysis.md, code-review-final.json). Read the design doc in full: it is the requirements source; slice 2 is everything in it that is core-side drafting and not slice 1 or Knowledge 2.0.
Slice 2 = core draft paths: Settings › Replies › Your voice layers UI (order, new providers added off, fixed bottom layers "Your messages" and "Connect defaults", per-source "Use for" defaulting to my organisation, failing closed); merge rules and budget (9,000 chars voice, 2,500 facts) with <voice>/<facts> prompt blocks carrying layer rank; the cleanup pass (em-dash, greeting, sign-off, exclamation checks + phrase-flag riskFlags); own-examples from ctx.replyContext.sent; the built-in "Reply skill (folder)" layer wrapping twin/pack.rs; citations {source,title} and provenance; the playbook picker (auto = model picks from offered playbooks); wiring into manual drafts and Twin/automation runs; the Send-time recheck of recipients before any private source is used.
Open items from slice 1 to address: measure what tenant Graph reports for B2B guests before relying on it; GET /organization under User.Read untested live; no draft path may use private sources until the Send recheck exists; the slice-1 temporary dead_code allows (org_for, validate.rs, internal.rs, UseFor::Everyone, Skip::reason) should be removed as their callers land; review follow-ups CR-007..CR-016 from slice 1 that touch these paths (e.g. CR-014 Budget.total, CR-015 cut() at index 0, CR-016 uncapped strings, CR-009 blocking registry read, CR-012 teamsId substring match).
Out of scope: Knowledge 2.0 in the marketplace (slice 3) and the knowledge-folder must-fix for slice 3. Do not use feat/workspace-next code, only ideas. Never use the name of the user's other app in any tracked file, comment, test, fixture, doc or commit message (say "the personal knowledge base"); this applies to technical-analysis.md too — never write that name. Never write to the user's personal knowledge base, ../codemie-platform-wiki or ../codemie-portfolio-wiki. Do not push or open PRs. Keep commit subjects at 100 characters or fewer.

---

## 2. Codebase Findings

Paths below are under `src-tauri/src/` unless they start with `ui/`.

### Existing Implementations

**Purpose A — ask the user's reply-context sources for one draft (slice 1, built, not wired)**
- `workspace/reply_context/mod.rs:114` `Core::gather_reply_context(ask, sources: Vec<SourceUse>, recipients)` → `GatherResult {answers, sources: [{id "<plugin>:<source>", Answered{ms} | Skipped(Skip)}]}`. Consumers: tests only (`#[allow(dead_code)]` at :113). Rules: one deadline `entry + min(source 3 s, total 3.5 s)` (:131, CR-014), private + `UseFor::Organisation` source skipped on `External`/`OrgUnknown` verdict (:143-148), invalid answers → `Skip::Invalid`.
- `SourceUse {plugin, source, private, use_for}` (:50) is built by the caller; nothing builds it from settings today. `UseFor::Everyone` (:44) and `Skip::reason()` (:70) carry dead_code allows.
- `workspace/reply_context/validate.rs`: `validate_answer` (:162) with `CAPS` (:9) per §3; `Answer {style, person{name,writing,about,reference}, playbooks[AnswerPlaybook{item, markdown}], rules[{text,why}], facts[{title,reference,text}], never}`. `cut()` (:~86) cuts at last newline (CR-015: empty when newline at 0). Uncapped: person.name/ref, rule.why, fact.title/ref, playbook slug/name/audience/language/delivery (CR-016). No dead_code allow in this file at HEAD.
- Source list: `plugins/services/reply_context.rs:107` `reply_sources(plugin)`, `:115` `reply_plugins()`, `:120` `reply_has_playbooks()` — only its own tests and `manager.rs:440` call them.
- `plugins/manager.rs:413` `ask_reply_source` (strips `text` unless the registry grants it; `reply_ready` :452 does a sync `Registry::load` per ask, CR-009); `:424` `list_playbooks` (no cache) — called from `PluginCaller` impl `:135` and tests only; no workspace caller.

**Purpose B — decide whether recipients are inside the organisation**
- `workspace/reply_context/internal.rs:37` `is_internal(org, &Recipients)` → `Internal|External|OrgUnknown`; `Recipients::{Mail{domains, own_domain}, Chat{verdict}, Channel{team_tenant, membership_type, member_of_only}}` (:17, dead_code allow :16 — no non-test constructor). `chat_internal` (:93) checks `graphCount` only when non-null (CR-013).
- `workspace/org.rs:85` `org_for(conn)` (dead_code allow :84, but called by `gather_within` :138), `:97` `refresh_org` (Graph `/organization`).
- `workspace/graph.rs:2272` `member_verdict` → chat `memberVerdict {tenants, missingTenant, judged, graphCount (members@odata.count), at (i64), v}`; written at `:961`, merged `:2265`/`:2304`.

**Purpose C — write the draft with the user's voice (today: Reply skill pack only)**
- Manual drafts: `workspace/ai_jobs.rs:560` `run_ai_draft` — one function for ✦ draft, options, Tell AI (`opts.revise` → `DRAFT_REVISE_RULES`) and Regenerate. `opts.use_skill` (`prompts.rs:455`, request `useSkill`) gates `draft_skill`; adds `input.twin`, `input.kbHits`, `DRAFT_SKILL_RULES` (`prompts.rs:157`); system is `DRAFT_SYSTEM_MAIL`/`DRAFT_SYSTEM_TEAMS` (`prompts.rs:406`); `folder: None`. Stores `options.skill`, `options.playbookUsed`, `options.citations` (path strings) and `provenance` from `ai_jobs.rs:1101` (`profile, model, durationMs, costUsd, messageIds, partialText, at`).
- `workspace/twin/engine.rs:1694` `draft_skill` → `DraftSkill {twin, kb_hits}` (:1290) when `pack::ready_for_drafts` (`pack.rs:871`).
- `engine.rs:1300` `build_twin_prompt_section`: pinned playbook markdown ≤ 8,000; `availablePlaybooks` first 12, each with markdown ≤ 3,000; `contextFiles` ≤ 6 × 4,000; `skillInstructions` (SKILL.md). `kb_hits_block` :712 / `run_kb_presearch` :643 (pack `scripts/kb.py`).
- Twin: `engine.rs:2035` `run_twin_reply_job` sets `ctx.input.twin` (:2365) and `kbHits`, system `TWIN_REPLY_SYSTEM` (`prompts.rs:267`), **`folder: Some(pack root, edit false)` when `primary_usable`** (:2370); after the run `effective_threshold` (:371, used :2423) and `playbook_says_single` (:357, used :2462) read `pack.playbooks` by slug against `rule.playbook`/`playbookUsed`; adds `vault_unavailable` (:2499) / `unresolved_placeholder` (:2725) to `risk_flags`; posts lines directly via `graph_reads.post` (:3128), not through `prepare_action`.
- Automation: `workspace/automations/run.rs:969` `AUTOMATION_SYSTEM` (`prompts.rs:211`); **`folder` is the pack root when `a.read.knowledge_vault`** (:940-960); write-reply mode routes through the Twin gates (test :3376).
- Parsing: `prompts.rs:1088` `parse_draft(structured, twin, kb_hits)` keeps `playbookUsed` only if it is a slug in `twin.playbook`/`availablePlaybooks`, citations only if `cited_path_given` (:1074) — path-based. `reported_risk_flags` :1264.
- Voice learner: `VOICE_LEARN_SYSTEM` (`prompts.rs:297`), `twin/digest.rs` — design §10b keeps it unchanged.

**Purpose D — the user's own earlier messages**
- `workspace/plugin_m365.rs:62` `plugin_sent(filter)` (backs `ctx.replyContext.sent`): `isMine` filter (:89), scans all `message` records (CR-011), `teamsId` matched by `chatId.contains` (:110, CR-012). No core-internal examples builder exists.

**Purpose E — order/enable sources, Use for, new-provider banner**: none found. Searched `ui/workspace/view-settings.js` (`SETTINGS_TABS` :17 has no Replies tab), `workspace/models.rs:236` `Settings`, registry, `local_records` kinds for "layer", "useFor", "voice".

**Purpose F — playbook picker on Communication Rules**
- `ui/workspace/view-automations.js:820` `playbookChoices(pack, current)` = `auto` + pack playbooks; used at :865 (rule row) and :968 (new rule). `twin/rules.rs:117` `playbook` default `"auto"`, `normalize` (:151) only trims — no format check.

**Purpose G — cleanup / never-write checks**: none found. Searched for em-dash replacement, greeting/sign-off stripping and phrase lists in `prompts.rs` (`clean_output`), `twin/`. Only prompt text ("No greeting and no sign-off", `prompts.rs:150`) and `twin/triage.rs` (`only_acknowledges`).

**Purpose H — Send-time recipient recheck**
- `workspace/actions.rs:231` `prepare_action` computes reply recipients from the source message (`reply_recipients` :172, `reply_all_recipients` :180, `follow_up_recipients` :209) into the review record; request carries `sourceId` + `body`, no draft id. `confirm_action` :507 returns before `finish_action` :584 → `check_destination` :687 re-reads Graph and rejects (`conflict`) when recipients/members/membershipType differ from the review.

**Purpose I — ask fields (language, terms, person)**: none found. `twin/triage.rs:711` has a private `is_cyrillic_char`; no language detector or term extractor.

**Other touched code**: `ui/workspace/view-inbox.js` `provenanceRow` :596, `twinLabel` :562, `skillLabel` :570, citation chips :575 ("Files your Reply skill drew on", strings only), `useSkill` checkbox :511; `ui/workspace/draft-state.js` `useSkill` :32-70, `provenanceLabel` :183; `ui/workspace/view-automations.js:684` `playbookUsed` badge; `ui/workspace/settings-plugins.js` (slice-1 grant switch).

### Decisions Already in the Code
- Gather never waits for Graph or a plugin reload; org verdict judged once per gather from cache (`reply_context/mod.rs:133`).
- Private check is a pure function over caller-resolved recipients; unknown → external; consumer accounts never internal (`internal.rs:42`).
- Own-domain fallback only for work accounts; `shared` channels external (slice-1 spec decisions).
- Playbook choice is validated against offered slugs, dropped silently otherwise (`prompts.rs:1112`).
- Convention: workspace UI writes via store `mutate`; native shape changes regenerate `ui/test/fixtures/contract/` (`plugins/testkit.rs::contract_fixture`); new Tauri commands in `app_page_only` with caller check first (AGENTS.md).
- Data direction: Twin threshold/delivery read from `SkillPackStatus.playbooks` by bare slug; plugin playbooks are `<plugin>:<slug>` and live only in gather answers — no stored index from slug to plugin playbook.
- Drafts store `options.citations` as file path strings; design wants `{source,title}`.

### Task Statements Checked Against the Code
- "gather + is_internal built in slice 1, not wired" — holds (`mod.rs:113`, `internal.rs:16`).
- "dead_code allows: org_for, validate.rs, internal.rs, UseFor::Everyone, Skip::reason" — holds for org.rs:84, internal.rs:16, mod.rs:44, :70 and also gather :113; **contradicted for validate.rs** (no allow there at HEAD).
- Design §4 "rules added to both draft system prompts, `AUTOMATION_SYSTEM` and `TWIN_REPLY_SYSTEM`" — contradicted in part: manual drafts use `DRAFT_SYSTEM_MAIL`/`DRAFT_SYSTEM_TEAMS` + `DRAFT_SKILL_RULES`; prompts.rs tests (:2233-2270, :2489) assert current `twin`/`kbHits` wording.
- Constraint "Draft runs stay tool-free (`folder: None`), as `ai_jobs.rs` builds them today" — holds for `ai_jobs.rs:610`; contradicted for Twin (`engine.rs:2370`) and automation (`run.rs:940`), which mount the pack folder read-only.
- §4 "`auto`: name, audience and first 300 characters … as today's `availablePlaybooks`" — contradicted: today 12 × markdown ≤ 3,000 (`engine.rs:1338`).
- Build step 5 "`twin-rule-cases.json` replayed to identical send decisions" — contradicted: the fixture (`twin/rules.rs:1021`) holds rule-match expectations (`expected` rule id), not send decisions.
- §4 "If the recipients change before Send … second confirmation" — mail/chat recipients are derived from the message, not user-edited; they change via reply-all/follow-up or Graph state; `check_destination` already rejects drift after confirm, asynchronously.
- §9 built-in layer keeps `effective_threshold`/`playbook_says_single` behaviour — keeps those mechanisms in place (consumers: `run_twin_reply_job`, workflow reply tests).
- B2B guest tenant reporting; `GET /organization` under `User.Read` — unverified; nothing in reach (no recorded Graph sample in fixtures). A live Graph capture would settle both.
- "No draft path may use private sources until the Send recheck exists" — holds today: no caller of the gather.

### Consumers of Changed Contracts
- `input.twin` / `kbHits`: `ai_jobs.rs:592-619`, `engine.rs:2365`, `parse_draft`/`cited_path_given` (`prompts.rs:1074-1135`), prompts tests, ai_jobs tests (:2250-2600), engine tests (:5821).
- `options.citations` / `playbookUsed` / `skill`: `view-inbox.js:562-576`, `view-automations.js:684`, fixtures `draft-ai-skill.json`, `draft-ai.json`, `draft-ai-chat.json`, `twin-approvals.json`, `automation-run-draft.json`.
- `provenance`: `view-inbox.js:356/597`, `draft-state.js:183`, `ai_jobs.rs:1101`.
- Comm rule `playbook`: `twin/rules.rs:117/151`, `engine.rs:357/371/1321`, `view-automations.js:820/865/968/992/1023`, fixture `twin-comm-rules.json`.
- `Answer`/`CAPS`: `reply_context/mod.rs`, validate tests, `manager.rs:446`.

### Architecture and Layers Affected
- Native workspace: `reply_context/`, `ai_jobs.rs`, `prompts.rs`, `twin/engine.rs`, `twin/pack.rs`, `automations/run.rs`, `actions.rs`, `org.rs`, `graph.rs`, `plugin_m365.rs`, `models.rs`.
- Plugins: `plugins/manager.rs`, `plugins/services/reply_context.rs`, `install.rs` (new-provider state).
- UI: `view-settings.js`, `view-inbox.js`, `draft-state.js`, `view-automations.js`, `automations-controller.js`, `store.js`.

### Integration Points
- Graph: `/organization`, chat members (`graph.rs:45` `CHAT_MEMBERS`, `$expand=members`, no `$count`), live recheck in `check_destination`.
- Plugin host: `host.ask_by` per source, `replyContext.playbooks`.
- Claude: `ClaudeRunner`, `MAX_PARALLEL = 2` (`ai/runner.rs`); tests use `FakeRunner`.

### Patterns and Conventions
`PluginCaller` trait (`workspace/plugin_data.rs:51`) for core→plugin calls with fakes; `contract_fixture`; `prompts::sanitize_text`/`sanitize_line`/`cap_chars` (`prompts.rs:574-613`) for prompt text; `WorkspaceError::new(code, message)`; tests in `#[cfg(test)] mod tests` beside code.

---

## 3. Documentation Findings

### Guides and Architecture Docs
`.ai-run/guides/architecture/architecture.md` (module map; drafts in `workspace/prompts`, `automations/`, UI `draft-state.js`, `view-automations.js`), `.ai-run/guides/testing/testing-patterns.md` (contract fixtures, browser E2E), `development-practices.md`, `quality-gates.md`. Slice 1 records: `docs/superpowers/tasks/2026-12-14-reply-context-plugins/spec.md` (non-goals list slice-2 items), `code-review-final.json` (CR-007..CR-016, all `fix-later`).

### Architectural Decisions
Design doc "Designer's call" items (§1, §3, §4 Use for, §10a citations, §10b learner). Slice-1 spec decisions: `sent` not withdrawable; ask defined but not built from a message; pack discovery unchanged.

### Derived Conventions
Comments name the spec section they implement ("spec 5.2"); refusals are plain-language `WorkspaceError` messages.

---

## 4. Testing Landscape

### Existing Coverage
- `reply_context/mod.rs` tests (fake `PluginCaller`: answer, hang, claim-at-deadline, private skips); `internal.rs`, `validate.rs`, `org.rs`, `graph.rs:2592` member verdict tests.
- `ai_jobs.rs` tests: skill drafts, playbookUsed, citations (:2250-2600); `prompts.rs` tests assert system-prompt wording; `twin/engine.rs` tests (auto-send gates, `sent_graph_posts`); `automations/run.rs` workflow reply tests (:3376-4553); `actions.rs` reply prepare/confirm tests (:776-1397).
- UI: `ui/test/ai-draft.test.mjs`, `twin-model.test.mjs`, `automations.test.mjs`, `settings-plugins.test.mjs`, browser `workspace-e2e.mjs`.

### Testing Framework and Patterns
`cargo test` (tokio, `FakeRunner`, `FakeGraph` in `ai_jobs.rs:~200-415`), `node:test` UI, Playwright by hand; `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.

### Coverage Gaps
No tests for: layer settings, merge/budget, `<voice>`/`<facts>`, cleanup checks, own examples, language/terms, Send recheck of private-source drafts, Twin send decisions across playbook sources (no decision-replay fixture exists). `a_year_of_messages_reads_fast` asserts no bound (CR-011).

---

## 5. Configuration and Environment

### Environment Variables
None in the feature area. `UPDATE_CONTRACT_FIXTURES` for fixtures only.

### Configuration Files
`workspace/models.rs:236` `Settings` (`active_connection`, `ai`); comm rules and autopilot as local records (`twin/rules.rs`, `load_autopilot_settings`); plugin registry (`plugins/registry.rs`).

### Feature Flags and Deployment Concerns
No flags. `useSkill` request option is the only per-draft toggle. Plugin secrets/tokens kept under the private root.

---

## 6. Risk Indicators

- Twin and automation runs mount the pack folder (`engine.rs:2370`, `run.rs:940`) — conflicts with the design's tool-free constraint; see Task Statements.
- Twin send decisions depend on bare pack slugs (`engine.rs:357/371`); `<plugin>:<slug>` values and existing `auto`/slug rules must keep these working; no send-decision replay fixture exists (`twin-rule-cases.json` is rule matching only).
- Send recheck: `confirm_action` returns before `check_destination`; actions carry no draft id, so nothing links a sent reply to the private sources a draft used (`actions.rs:231/507/687`). Twin bypasses `prepare_action` (`engine.rs:3128`).
- Teams internal verdict comes from a cached `memberVerdict` refreshed for 50 newest chats every 30 min; `graphCount` always null (CR-013); B2B guest tenant unmeasured.
- Prompt wording is asserted verbatim in `prompts.rs` tests; changing `twin`/`kbHits` to `<voice>`/`<facts>` touches many assertions and four system prompts, not two.
- Citation shape change (paths → `{source,title}`) touches `parse_draft`, UI chips and 5+ contract fixtures.
- CR-016 uncapped strings and CR-015 `cut()` become prompt-facing once answers enter `<voice>`.
- CR-009 sync registry read per source under the 3 s budget; CR-014 `Budget.total` unused.
- Speculative: layer/Use-for storage and new-provider "off" state have no existing home (`Settings`, registry or a local record kind).
- No language detector or term extractor exists; ask fields are new code.
- The design names an Echo-defined `CATALOG` clash risk for `replyContext` keys (slice-1 spec open risk).

---

## 7. Summary for Complexity Assessment

Slice 2 touches every reply-drafting layer: the native gather (`workspace/reply_context/`), prompt construction and parsing (`prompts.rs`, four system prompts and `DRAFT_SKILL_RULES`), all three draft runners (`ai_jobs.rs::run_ai_draft`, `twin/engine.rs::run_twin_reply_job`, `automations/run.rs`), the Twin's send-decision helpers (`effective_threshold`, `playbook_says_single`), the reply send pipeline (`actions.rs` prepare/confirm/check_destination), plugin-side source listing (`plugins/manager.rs`, `services/reply_context.rs`), and UI in Settings, the composer provenance/citations, and the Communication Rules editor. Slice 1 left the gather, `is_internal`, validation and org cache built but uncalled; the Reply skill pack path (`twin` + `kbHits` input) is the only voice mechanism wired today and is what the built-in layer must reproduce.

Novel work with no existing code: layer settings storage and UI (no Replies tab), merge and budget, `<voice>`/`<facts>` rendering, the cleanup pass, core own-examples, ask building (language, terms, person), and a draft-to-send link for the private-source recheck. Several design statements diverge from the code: Twin and automation runs mount the pack folder, today's `availablePlaybooks` is 12 × 3,000 characters, manual drafts use separate system prompts, and `twin-rule-cases.json` does not hold send decisions.

Test posture is strong around existing paths (ai_jobs, engine, run.rs, actions, prompts wording assertions, contract fixtures) and slice-1 units, which means wide fixture and assertion churn; there is no test for Twin send decisions across playbook sources, nor for any slice-2 behaviour. Key risks: preserving Twin auto-send decisions, private-source leakage before a reliable Send-time link exists, cached Teams member verdicts with unmeasured B2B guest tenants, and open slice-1 follow-ups (CR-009, -012, -013, -014, -015, -016) that become reachable once answers enter prompts.

---

## 8. External References

- `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` — resolved, read in full. Slice-2 facts: budget voice ≤ 9,000 / facts ≤ 2,500 (style 1,500; person 3,000/600; playbooks 1,500, `auto` = name, audience, first 300 chars each; rules 1,200; examples 1,200, each 400; facts 2,500), cut at line end with "…"; merge: highest style/person, pinned playbook only else offered list, rules/facts higher first, never = union; new provider added **off** at bottom with banner; fixed bottom layers "Your messages", "Connect defaults"; private Use for default org, unknown → external; Send recheck message "This draft used notes from Portfolio, and a recipient is outside your organisation", Twin never auto-sends (riskFlags); cleanup named checks em-dash/greeting/sign-off/exclamation (scoped `:mail`/`:teams`), phrases flag only; provenance `voice {layers[{plugin,name,rank,parts,ms|skipped}], playbook, examples, facts, cut, cleaned, flagged}`; citations `{source,title}` ≤ 6; built-in layer on, alone, at top for existing users; examples: ≤ 4 own messages, 180 days, ≤ 400 chars.
- `docs/superpowers/tasks/2026-12-14-reply-context-plugins/` — resolved: `spec.md` (slice-2 non-goals, open risks: B2B guests, cached Teams verdict), `code-review-final.json` (CR-007..016 all `wont-fix`/`fix-later`; CR-013 asks whether member count is meant inert before private sources are wired).
- feat/workspace-next design (ideas only) — not read, per task.

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- **Record builder**: `workspace/ai.rs:201` `Core::ai_run_record(spec, outcome, error, elapsed, ref_id) -> Record`. It sets `kind:"ai_run"`, `source:"ai"`, `connection_id`/`workspace_id` None, a fresh `id` and `revision`. Its `data` has exactly these fields: `purpose` (from `RunSpec.purpose`), `profile`, `model` (from the outcome, falling back to the spec), `status` (`"ok"` or the `wire_name` of the error class), `durationMs`, `tokens{input,output,cacheRead,cacheCreation}` (null when there is no outcome), `costUsd`, `refId`, `month` (`YYYY-MM` in the settings time zone) and `at`. It stores **no** `system`, `input`, prompt or answer text.
- **Writers**: `workspace/ai.rs:163` `record_ai_run` (takes a `Result`), `:182` `record_run` (takes an outcome and/or an error, and keeps the cost even when the answer was unusable), and `:194` `put_ai_run`. A ledger failure is only logged (`"ai: cannot record usage"`) and never fails the caller.
- **Storage**: `workspace/repository.rs:859` `Repository::put_ai_run` writes in its own transaction and **does not bump the revision**. A 400-day retention delete runs when the repository opens (`repository.rs:30` `AI_RUN_RETENTION_DAYS`, `:211`).
- `workspace/mod.rs:978` dispatches `"ai_draft"` to `workspace/ai_jobs.rs:560` `run_ai_draft`. The purpose is `channel.draft_purpose()` (`workspace/prompts.rs:400`: Mail→`MailDraft`, Teams→`ChatDraft`). `RunSpec.purpose = wire_name(purpose)`, which gives `"mail_draft"` or `"chat_draft"` (`ai_jobs.rs:602`).
- The run goes through `run_claude(&run, spec, &profile, &draft_id, parse)` (`ai_jobs.rs:617`), with `draft_id = "ai:<draft_key>"`. Then `run_claude_reported` (`:857`) opens a `LedgerEntry` (`:870`, struct at `:955`). `close()` records the outcome, and `Drop` records `status:"cancelled"` when the entry was never closed. So every manual draft run writes exactly one `ai_run`, with `refId = "ai:<key>"` and `purpose` `mail_draft`/`chat_draft`. The `system` text, which is where `<voice>`/`<facts>` would go, lives only in `RunSpec` and is not copied into the record.
- The `ai_test` Settings run uses purpose `"test"` (`ai.rs:301`, `:329`).
- The plugin route (`workspace/plugin_data.rs:340-349`) has purpose `plugin`, sets `refId = "plugin:<id>"` and adds `data.plugin` and `data.tools`.
- The Twin writes in `twin/engine.rs:2258` and `:2394` (`refId = job.id`) and in `twin/digest.rs:2730` and `:3345`.
- The ledger holds metadata only. It records no message, prompt or answer content, and its log line omits message content (`ai.rs:161-162` comment, and the `data` shape above).
- `ai_run` writes are not workspace changes. They do not bump the revision (`repository.rs:857-858`), and the change feed drops them (`workspace/changes.rs:192-195` filters `"automation_state" | "twin_state" | "ai_run"`). The `AiTest` op bypasses the operation-id and revision fence for this reason (`workspace/mod.rs:1085-1086`).
- A cancelled or dropped run still counts, through `LedgerEntry::Drop` (`ai_jobs.rs:981-993`).
- A caller adds extra fields by mutating `record.data` before `put_ai_run`. The plugin route does this (`plugin_data.rs:347-348`), and it is the only existing example of extra fields.
- `repository.rs:883` `ai_usage(month)` groups by `$.profile` and sums `$.costUsd` for a `$.month`. `ai.rs` `ai_usage` op → `ui/workspace/app.js:1058`, `:1085` (Settings usage).
- `workspace/analytics/app.rs:147` reads `records_updated_between("ai_run", …)`. `feature_of` (`app.rs:31-39`) maps `"mail_draft" | "chat_draft"` to the `draft` feature and feeds `perSentUsd`. `recent[]` rows are the raw `data` plus `id`, `at` and `feature` (`app.rs:345-356`). These go to `ui/workspace/view-analytics-app.js:125` `recentCard` and `ui/workspace/analytics-controller.js`. `costUsd`, `status`, `profile`, `model` and `at` are read.
- `workspace/changes.rs:194` excludes `ai_run` from sync.
- Tests read `ai_run` through `records_of_kind("ai_run")`: `ai_jobs.rs:1369` (draft asserts `refId:"ai:m3"`, `purpose:"mail_draft"`, `status`, `costUsd` at `:1504-1510`; cancelled at `:1825`, `:1860`; count at `:1745`), `ai.rs:578`, `:614`, `:666`, `plugins/services/claude.rs:625`, `plugins/manager.rs:1269`, `automations/run.rs:1600`, `analytics/app_tests.rs:55`, `:528`, `analytics/live_tests.rs:772`, and the `testing.rs:81` `records()` helper.
