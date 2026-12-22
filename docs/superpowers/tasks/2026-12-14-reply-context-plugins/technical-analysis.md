# Technical Research

**Task**: plugins reply-drafts twin knowledge
**Generated**: 2026-12-14
**Research path**: filesystem

---

## 1. Original Context

Implement the approved design docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md (in repo /Users/Nikita_Levyankov/repos/codemie-ai/codemie-connect, branch feat/reply-context-plugins, cut from main). Read the design in full; it is the requirements.
Scope: codemie-connect core (reply-context plugin role and `reply_context` feature, Manifest `provides`, permission sheet lines, ctx.replyContext.provide/sent, per-source layers with order/on-off in Settings, the ask/answer shapes with 3 s timeouts, merge and budgets, private sources with organisation check, `<voice>`/`<facts>` blocks in all draft prompts incl. TWIN_REPLY_SYSTEM and AUTOMATION_SYSTEM, the cleanup pass, own-message examples, built-in "Reply skill (folder)" layer wrapping twin/pack.rs, citations, provenance, playbooks() picker in Communication Rules, Twin and automation paths with twin-rule-cases.json replay) and Knowledge 2.0 in /Users/Nikita_Levyankov/repos/codemie-ai/codemie-connect-marketplace/plugins/knowledge (currently 1.0.0 built for a different core feature `reply_context_provider` that main lacks).
Acceptance includes a real test reading three knowledge bases read-only: the user's personal knowledge base at the personal knowledge base folder (it currently fails to import via the Knowledge plugin on main — find why), /Users/Nikita_Levyankov/repos/codemie-ai/codemie-platform-wiki and /Users/Nikita_Levyankov/repos/codemie-ai/codemie-portfolio-wiki (private via wiki-extension.json). Never write to those.
Constraints: feat/workspace-next holds an older experimental version of a similar feature (src-tauri/src/workspace/voice/*, plugins/services/reply_context.rs); use it only for ideas, never merge it. Never use the name of the user's other app in any tracked file of codemie-connect or the marketplace; call it "the personal knowledge base".

---

## 2. Codebase Findings

Paths below are relative to `src-tauri/src/` unless they start with `ui/` or name the marketplace.

### Existing Implementations

**Purpose A: give every reply draft the user's style, playbooks and facts.**
- `workspace/twin/pack.rs` — the Reply skill pack (vault or standalone mode): `resolve_pack_with_home` (:456), `read_skill_md` (:939), `read_playbook` (:895), `ready_for_drafts` (:871), `save_playbook` (:962, writes into the pack). Consumers: `twin/engine.rs`, `ai_jobs.rs`, `automations/run.rs:924`, `twin/digest.rs:2819`.
- `workspace/twin/engine.rs:1300 build_twin_prompt_section` — builds the `twin` input: pinned `playbook` (cap 8,000 chars), up to 12 `availablePlaybooks` (3,000 each), up to 6 `contextFiles` (4,000 each), `skillInstructions` (SKILL.md). The manual draft calls it through `Core::draft_skill` (:1694; `None` unless `ready_for_drafts`). The Twin reply run calls it at :2348.
- `engine.rs:643 run_kb_presearch` / `kb_hits_block` — runs the vault's `scripts/kb.py` and returns a sanitized `<kb_hits>` block. Used by the manual draft and the Twin. The automation path does not call it.
- Manual draft path, `workspace/ai_jobs.rs:560 run_ai_draft`: `input["twin"]`, `input["kbHits"]`, system = `DRAFT_SYSTEM_MAIL|TEAMS` (`prompts.rs:131/145`) + `DRAFT_SKILL_RULES` (:156) + `DRAFT_REVISE_RULES`; `folder: None` (:612); `opts.use_skill == false` skips the skill. The same job serves draft, Draft options, Tell AI what to change (`revise`) and Regenerate.
- Twin path, `engine.rs:2321-2470`: system `TWIN_REPLY_SYSTEM` (`prompts.rs:267`), schema `TWIN_REPLY_SCHEMA` (:292, citations `{path, excerpt}`). **Run with `folder: Some(FolderRun{dir: pack.root, edit:false, extra_dirs})`** (:2368).
- Automation path, `workspace/automations/run.rs:922-1000`: resolves the pack when `a.read.knowledge_vault || a.deliver.stage_vault_note`. It mounts the pack as a `FolderRun` and puts no `twin`/`kbHits` in the input. System is `AUTOMATION_SYSTEM` (`prompts.rs:211`), or `REPORT_WORKFLOW_SYSTEM` (:336) when `deliver.report`. Both have a `draft` field. Workflow drafts set `playbook_used: "workflow"` (run.rs:308, :558).
- `pack.rs:272 discover_knowledge_vaults` / `:299 is_knowledge_plugin` — the folders granted to an enabled plugin with id `knowledge`/`obsidian` become candidate Reply-skill vaults. `choose_existing_vault` (:561) prefers a candidate with a `knowledge/` dir. Used by `resolve_pack` (:494, :527) and the inspect answer (`digest.rs:2819`).
- `marketplace/plugins/knowledge` 1.0.0 (`main.js` 1,700 lines): a frontmatter reader, people matching, rules (`to:/chat:/domain:/topic:/no-profile/everyone`), a style card from `ctx.replyContext.sent`, and fact scoring. It registers six ops through `ctx.replyContext.provide({status, export, context, facts, save, remove})` (main.js:1694). By default it writes into `Voice/` inside the granted folder (`uses.folders.write: true`).

**Purpose B: a plugin contributes to core on request (provider role).**
- `plugins/manager.rs:392 ask_widgets` — asks plugins in parallel, each with `tokio::time::timeout(PROVIDER_ANSWER=5s)` around `host.ask(plugin, target, args)`. It skips plugins that are not loaded or not granted, and records a timeout or error per item instead of failing.
- `plugins/services/deliver.rs:34` — the `deliver.provide/ready` registry (`Services.providers`), gated by `p.words("deliver_provider","kinds")`.
- `plugins/services/mod.rs:416-489` — the `ctx.<service>.<op>` dispatch. **There is no `replyContext` service on main** (grep of `replyContext|reply_context` in `.rs` hits only a test name, `prompts.rs:1968`).

**Purpose C: read the user's own sent messages.**
- Records carry `isMine` (mail `graph.rs:1930`, chat `:1969`, `:2040`). `plugins/services/echo_read.rs` serves `ctx.echo.read` sources/people from synced records (excludes `isMine` for people, :211). No sent-only API exists.

**Purpose D: tell inside from outside the organisation.**
- None found. Searched for `verifiedDomains`, `/organization` and `tenantId` in `workspace/`. Chat members are stored slimmed to `{userId, displayName}` (`graph.rs:2239 slim_chat`). `tenantId` appears only in a test fixture (:2504).

**Purpose E: show provenance and citations on a draft.**
- `ai_jobs.rs:640-649` — the draft record stores `options.skill`, `options.playbookUsed` and `options.citations`, plus `provenance` (`fn provenance` :1101). `prompts.rs:1074 cited_path_given` and `:1086 parse_draft` filter citations to paths given in `twin` / `<kb_hits>`, at most 6. `ui/workspace/view-inbox.js:562-576` shows "Drafted with your Reply skill · <playbook>" and the chips "Files your Reply skill drew on". `ui/workspace/view-automations.js:684` shows a playbook badge.

**Other touched code:** `plugins/manifest.rs` (`FEATURES` :21, `Manifest`/`Raw` :135/:160, `check_compat` :619); `plugins/capabilities.rs` (`CATALOG` :35, sheet lines per `uses` key :395, :499); `plugins/host/prelude.js`; `workspace/twin/rules.rs` (`CommRule.playbook` :118, `DEFAULT_PLAYBOOK="auto"` :13); `ui/workspace/view-automations.js:805-865` (rule editor, `playbookChoices(pack, current)` :820); `ui/workspace/twin-model.js:118 commRules`.

### Decisions Already in the Code
- Manual drafts are tool-free (`folder: None`, `ai_jobs.rs:612`). The Twin and automation runs mount the pack folder read-only (`engine.rs:2363`, `run.rs:955`). Reason recorded: "the run still gets no folder, no tools and no token" (ai_jobs.rs:583-585) applies to manual drafts only.
- Provider timeouts are 5 s (`manager.rs:58`). The design asks for 3 s per layer and a 3.5 s total.
- Send decisions take the playbook's values: `effective_threshold` (`engine.rs:371`, the max of the rule's and the playbook's `confidence_threshold`) and `playbook_says_single` (:357, `delivery` `single|email_plain`). Both look the slug up in `pack.playbooks` by bare slug. Rules store a bare slug or `auto`.
- Unknown `requires` features refuse install (`check_compat`, `ManifestError::Lacking`). `Raw` has no `provides` field and no `deny_unknown_fields`, so `provides` is silently ignored today.
- `uses.knowledge` is `Support::Blocking("Needs Connect's Knowledge engine (coming later)")` (`capabilities.rs:36`).
- Contract fixtures are written by Rust tests via `plugins/testkit.rs::contract_fixture` (`UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`).
- Tauri commands are registered inside `plugins::caller::app_page_only` (`lib.rs:270`).

### Task Statements Checked Against the Code
- "Knowledge 1.0.0 built for `reply_context_provider` that main lacks" — **holds**: `FEATURES = ["work","deliver","deliver_provider","echo"]` (manifest.rs:21). The manifest has `requires: ["reply_context_provider"]`.
- "the personal knowledge base folder fails to import via the Knowledge plugin on main — find why" — the first cause found is `check_compat` → `Lacking(["reply_context_provider"])`, so the plugin cannot install. Even if it installed, main has no `ctx.replyContext` service (services/mod.rs). Its settings also do not fit that folder's shape: `peopleFolder` defaults to `People` (matched case-insensitively; the folder has `people/`, 153 pages). Pages carry `type/id/aliases`, not `name`. Only 41 of 153 pages have `emails`/`email` and 1 has `aad_id`. `log.md` is over 200 KB. A cause inside the frontmatter reader is unverified: it was not run.
- "Draft runs stay tool-free (`folder: None`), as ai_jobs.rs builds them today" — **holds for manual drafts**. The Twin and automation runs are not tool-free (see above).
- "Twin's `availablePlaybooks` works today … model returns `playbookUsed`" — **holds** (`engine.rs:1377`, `prompts.rs:158`).
- "replay `twin-rule-cases.json` to identical send decisions" — **contradicted** as stated: the fixture holds rule records, messages and the rule `match_rule` picks (`twin/rules.rs:786-790`, `ui/test/twin-model.test.mjs:208`). It holds no send decisions or prompts.
- "Teams: every member … `tenantId`, synced with the chat" — **contradicted**: `slim_chat` keeps only `userId`/`displayName` (`graph.rs:2239`).
- "Graph `GET /organization` under the existing sign-in scopes" — **unverified**: no `/organization` call exists. The scopes in `graph.rs:49` (`User.Read` base) are in reach, but no recorded sample was found.
- "Manifest has no `provides` field today" — **holds**.
- Section 10b, keep `skill_learn_voice` writing playbooks into the pack — **keeps** `pack::save_playbook` in place (consumers: `workspace/mod.rs:1088`, `twin/digest.rs`).
- "feat/workspace-next holds voice/* and reply_context.rs" — **holds** (`git ls-tree feat/workspace-next`: `workspace/voice/{assemble,draft,facts,sent,terms,…}.rs`, `plugins/services/reply_context.rs`, `workspace/plugin_voice.rs`).
- "Never use the name of the user's other app" — **holds** for tracked plugin and test files in the marketplace (no match). The task's own path the personal knowledge base folder is the only place the word appears.

### Consumers of Changed Contracts
- `Manifest` / `FEATURES`: `install.rs`, `market.rs`, `commands.rs` (compat messages, tests at :1053), `capabilities.rs` sheet, and the `plugins-*.json` contract fixtures.
- Draft input `twin`/`kbHits` and `DRAFT_SKILL_RULES`: `ai_jobs.rs:593-619`, tests :2296-2621, and `prompts.rs` tests :2123-2270 (assert exact rule strings).
- `TWIN_REPLY_SYSTEM`/`SCHEMA` citations `{path, excerpt}`: `engine.rs:2398-2408` (`cited_path_given`), and the twin activity/approval records read by `digest.rs` and `ui/workspace/twin-model.js:523`.
- `DRAFT_SCHEMA.citations` (string paths) → `options.citations` → `view-inbox.js:575`, and the `draft-ai-skill.json` fixture (`ai_jobs.rs:2436`).
- `CommRule.playbook` values: `effective_threshold`, `playbook_says_single`, `build_twin_prompt_section`, the UI `playbookChoices`, and `twin-comm-rules.json` / `twin-rule-cases.json`.
- `AUTOMATION_SYSTEM`: `automations/run.rs:969` and the tests at `prompts.rs:2260-2313` and `run.rs:1666`. `REPORT_WORKFLOW_SYSTEM` also writes drafts and is not named by the task.
- `ctx.replyContext.*` in the marketplace: `plugins/knowledge/main.js:1404, 1694` and `tests/helpers/fake-ctx.mjs:46, 262`.

### Architecture and Layers Affected
- Plugin layer: manifest, capabilities sheet, services dispatch, manager calls, prelude.js.
- Workspace AI: prompts.rs, ai_jobs.rs, twin/engine.rs, twin/pack.rs, automations/run.rs.
- Graph sync: graph.rs (chat members, organization).
- UI: settings (plugins, Communication Rules editor), the Inbox draft view, the store's `mutate`.
- Marketplace plugin (JS) and its node tests.

### Integration Points
- Plugin host (QuickJS worker: `plugins/host/{mod,worker,bridge}.rs`) through `host.ask`.
- Microsoft Graph for chats/members and, newly, organization.
- Claude through `ClaudeRunner` (`ai/runner.rs`, `MAX_PARALLEL=2`).
- Local folders through `ctx.fs` (fs.rs refuses writes to hidden files; walks skip hidden names unless asked, :397).

### Patterns and Conventions
- Per-feature `uses` key → sheet line in `capabilities.rs` with `Support` status.
- Services enforce grants with `p.words(...)` / `permission(...)` errors.
- Prompt-injection defence by escaping tags (`‹instructions›`, tests `ai_jobs.rs:1940-2095`).
- Contract fixtures from real Rust calls.
- The Twin's risk gate is the `riskFlags` list (any flag holds the send).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md` — module map, caller checks, extension points.
- `.ai-run/guides/testing/testing-patterns.md` — contract fixtures (:194), FakeRunner, the browser E2E (:200), Echo contract tests (`plugins/services/contract_tests.rs`, :175).
- `.ai-run/guides/quality-gates.md` — `make check`.

### Architectural Decisions
- The design itself (`docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md`).
- The older design on feat/workspace-next: `docs/superpowers/specs/2026-11-25-reply-voice-design.md` (ideas only). Knowledge 1.0 `main.js` header cites it.

### Derived Conventions
- Data that a plugin owns lives under `<data>/plugins/data/<id>/` (`echo_read.rs:27`).
- Bounded caps everywhere (`cap_chars`) and a slug check (`pack::valid_slug`, :248).

---

## 4. Testing Landscape

### Existing Coverage
- `ai_jobs.rs` tests: the skill draft input (:2219-2420), kb.py presearch with a fake python (:2495-2640), injection defusing.
- `prompts.rs` tests on the system prompt strings and `parse_draft` citations.
- `engine.rs` tests on gates and riskFlags (:3451-4274).
- `manager.rs` ask_widgets timeouts (:1588, :1696, :1214).
- `deliver.rs` provider grants (:324, :382).
- `manifest.rs` requires/compat (:846-910).
- `rules.rs:790` twin-rule-cases fixture.
- UI: `ai-draft.test.mjs`, `twin-model.test.mjs`, `automations-controller.test.mjs`, `settings-plugins.test.mjs`.
- Marketplace: `tests/knowledge/{client,facts,folder,provider,style}.test.mjs` over `tests/helpers/fake-ctx.mjs`.

### Testing Framework and Patterns
- `cargo test` with `FakeRunner` and the `testkit` contract fixtures.
- `node:test` in `ui/test`, plus Playwright by hand.
- Marketplace: `scripts/check.sh` runs `node --check` and `node --test 'tests/**/*.test.mjs'`.

### Coverage Gaps
- No test runs the Knowledge plugin against Connect's real host. Its fake-ctx models the 1.0 `replyContext` ops that main lacks.
- No test replays send decisions across a prompt change.
- No test reads the three real knowledge bases.
- No organisation/tenant logic exists, so nothing tests it.

---

## 5. Configuration and Environment

### Environment Variables
- `UPDATE_CONTRACT_FIXTURES=1` (fixture regeneration). No env vars in the feature area.

### Configuration Files
- Plugin `echo-plugin.json` manifests.
- `AutopilotSettings.skill_pref` (records: `KIND_TWIN_SETTINGS`).
- Automation `read.knowledge_vault` / `extra_ref_dirs`.

### Feature Flags and Deployment Concerns
- `DraftOptions.use_skill` turns the skill off per draft.
- Knowledge bases on disk:
  - The personal base: a git repo with 1,185 `.md` files and a `people/` folder of 153 pages. Of those, 20 have Communication Style/Preferences sections, 2 have `not-same-as` and 1 has `aad_id`. It has no `knowledge/` dir and no playbooks folder.
  - Platform wiki: `knowledge/**`, 158 pages, frontmatter `id/title/kind/summary/audience/domains`, a `knowledge/people/` dir, and no `wiki-extension.json`.
  - Portfolio wiki: `knowledge/{agreements,clients,engagements,finances,notes,catalog}`, 115 pages. `wiki-extension.json` holds `{"title":"CodeMie client portfolio","private":true,"search":[…],"cite":[…]}`.

---

## 6. Risk Indicators

- The Twin and automation runs mount the pack folder (`engine.rs:2363`, `run.rs:955`), which contradicts the design constraint "draft runs stay tool-free". Speculative: the voice/facts conversion leaves those folder mounts to be decided.
- `pack.rs:494/527 discover_knowledge_vaults` auto-picks a folder granted to the `knowledge` plugin as the Reply skill vault and prefers one with `knowledge/` (both wikis have it). `save_playbook` and `skill_learn_voice` then write into it. This keeps an existing mechanism in place that can write into a knowledge base; see Task Statements.
- The `twin-rule-cases.json` replay as written in the design does not exist; the fixture covers rule matching only (`rules.rs:786`).
- The Teams organisation check needs `tenantId`, which `slim_chat` drops (`graph.rs:2239`). Mail needs a `/organization` read that does not exist.
- `effective_threshold` / `playbook_says_single` key on bare pack slugs. Rule values become `<pluginId>:<slug>`, which touches automatic-send gates.
- The citation shape differs per path: strings in `DRAFT_SCHEMA`, `{path, excerpt}` in `TWIN_REPLY_SCHEMA`. The design moves both to `{source, title}` and changes the fixtures and `view-inbox.js:575`.
- `PROVIDER_ANSWER` is 5 s and there is no total cap. The design wants 3 s per layer and a 3.5 s total.
- Prompt-string tests (`prompts.rs:2233-2313`) assert exact current wording.
- Knowledge 1.0 writes `Voice/` into the granted folder (`uses.folders.write: true`). 2.0 must be read-only for the three bases.
- `REPORT_WORKFLOW_SYSTEM` also produces drafts and is not named in the task.

---

## 7. Summary for Complexity Assessment

The task spans the plugin layer and the workspace AI layer.
- Plugin layer (`manifest.rs`, `capabilities.rs`, `services/mod.rs`, `manager.rs`, `host/prelude.js`): there is no `replyContext` service or `reply_context` feature on main. The `ask_widgets` and `deliver.provide` patterns (parallel `host.ask` with a timeout, a provider registry gated by sheet words) are the nearest templates.
- Workspace AI layer (`prompts.rs`, `ai_jobs.rs`, `twin/engine.rs`, `twin/pack.rs`, `automations/run.rs`): it already has one context source, the Reply skill pack. That pack feeds the `twin`/`kbHits` input through `build_twin_prompt_section` and `kb_hits_block`, and the send gates `effective_threshold` and `playbook_says_single` depend on it.
- Graph sync (`graph.rs`): the chat members it stores lack `tenantId`, and no organization read exists.
- UI: the Settings plugins page, the Communication Rules editor in `view-automations.js` and the Inbox draft view.
- Marketplace: a rewrite of the 1,700-line Knowledge `main.js` and its node tests.

The new parts:
- an organisation check;
- a provider call that carries message text;
- a cleanup pass;
- a sent-messages API;
- a draggable layer list.

The three draft paths are not uniform today:
- manual: tool-free, with `twin` and `kbHits`;
- Twin: folder mount, `twin` and `kbHits`, citations as `{path, excerpt}`;
- automation: folder mount and no skill input.

Test coverage is good around the current skill input, injection defence, provider timeouts and manifest compat. Contract fixtures are mandatory for shape changes. The main risks:
- The design's `twin-rule-cases.json` replay of send decisions has no existing basis.
- Automatic-send gates depend on playbook slugs that change format.
- The Reply-skill vault discovery can select a granted knowledge folder and write into it.
- The cause of the failed import of the personal knowledge base: the first cause is install refusal for the missing `reply_context_provider` feature, plus no `ctx.replyContext` service on main.

---

## 8. External References

- `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` — resolved; read in full. It is the requirements; it is not restated here.
- `/Users/Nikita_Levyankov/repos/codemie-ai/codemie-connect-marketplace/plugins/knowledge` — resolved.
  - `echo-plugin.json`: `version 1.0.0`, `"requires": ["reply_context_provider"]`, `"provides": ["reply-context"]`, `uses: {folders: {what: "knowledge folder", write: true}, claude: {}}`, settings `peopleFolder` ("People"), `voiceFolder` ("Voice"), `ownerPage`, `profileSections`, `aboutSections`.
  - `main.js:1694`: `ctx.replyContext.provide({status, export, context, facts, save, remove})`. `main.js:1404`: `ctx.replyContext.sent({channel:'all', days:90, limit:200})`.
  - Tests: `tests/knowledge/*.test.mjs`. Gate: `scripts/check.sh`.
- the personal knowledge base folder — resolved, read-only. Pages are at the root (`people/`, `projects/`, `clients/`, `finances/`, `agreements/`, `meetings/`, …). Person frontmatter example: `type: person`, `id`, `aliases:` list, `sources`, `updated_at`, `confidence`. The common sections include Overview, Roles And Background, Communication Preferences/Style, Anti-patterns (do not write), Example Exchange. `log.md` is over 200 KB.
- `/Users/Nikita_Levyankov/repos/codemie-ai/codemie-platform-wiki` — resolved. Pages under `knowledge/` with frontmatter `id, title, kind, summary, audience: [..], domains: [..], status, related`. No `wiki-extension.json`.
- `/Users/Nikita_Levyankov/repos/codemie-ai/codemie-portfolio-wiki` — resolved. `wiki-extension.json`: `"title": "CodeMie client portfolio", "private": true, "search": ["node","scripts/portfolio.mjs","search","--json"], "cite": [...]`. Pages under `knowledge/{agreements,clients,engagements,finances,notes,catalog}`.
- feat/workspace-next branch — resolved via `git ls-tree`. It has `src-tauri/src/workspace/voice/{assemble,copy,draft,facts,fake,mod,ops,refresh,sent,skills,terms}.rs`, `src-tauri/src/plugins/services/reply_context.rs` and `src-tauri/src/workspace/plugin_voice.rs`. Not read in depth; ideas only.

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- What happens today to a manifest carrying `uses.replyContext`: `capabilities::sheet` (`src-tauri/src/plugins/capabilities.rs:195`) maps every `uses` key through `support_for`; a key not in `CATALOG` (:35) returns `ManifestError::UnknownKey` and "refuses it all" (doc comment :194). Every non-`scripts`/`skills` value must be an object (:208-210). So the install/enable path refuses such a plugin before `check_compat` matters.
- Sheet keys are per top-level `uses` key: one `SheetLine {key, text, support}` per key (:211-215). Sub-flags such as `text`/`sent` are not separate sheet keys today; `describe(key, value)` renders one sentence per key. Agreement is stored per key (`install.rs:663-672`, `p.agreed` = sheet keys, `p.agreed_text` = key → text).
- Runtime grants: `Grants::from_uses` (`plugins/host/mod.rs:183`) derives only `events` from `uses`; the host JS learns no other grant from it. Per-service gating is done service-side from `Granted.uses` (`plugins/services/mod.rs`, see main analysis).
- Rust op: `plugins_request` op `set_enabled` (`plugins/commands.rs:597-604`), data `{id, enabled, agreed?, sheetHash?}` (table :15). Calls `install::enable` (`install.rs:637`): turning on re-computes the sheet; any line not yet agreed returns `NeedsConsent {lines, sheet, sheetHash}` (:654-662); otherwise flips `p.enabled` in the registry (:675). Turning off never asks.
- `install::set_enabled` (`install.rs:623`) is a consent-less wrapper used only by tests (`protocol.rs:765`, `manager.rs:1401`, `install.rs:1302+`). `manager.rs:967` `set_enabled` is a test-scaffold method.
- After the op: `set_enabled` is in the `changes` list (`commands.rs:141`), so on success `manager.on_registry_change()` runs (:186-189) → `PluginManager::reload` (`manager.rs:207`): loads enabled plugins, `unload` (:279) for ones now off → `services.forget(id)` (`services/mod.rs:353`), which drops that plugin's entries from `providers` (the `deliver.provide` registry) and its Today items. A plugin turned off therefore loses any registered provider; turning on reloads its host half, which must call `provide` again.
- UI: `setEnabled(id, enabled, el)` (`ui/workspace/settings-plugins.js:523`) sends `set_enabled`, shows the needs-consent dialog and retries with `agreed`+`sheetHash`, then `afterChange` (:484) reloads the installed list and toasts "<name> is on/off". The toggle is `data-action="plugin-enable"` in `installedRow` (:108) and `installedDetail` header (:294).
- Tauri command in `plugins/commands.rs` (module doc table :1-40 lists every op); registered inside `app_page_only` (`lib.rs:270`, entry :350); first statement `require_main_frame` (`commands.rs:74`). File/network ops run on the blocking pool via `dispatch_with`.
- UI callers: `ui/workspace/app.js:787` (plugins controller), `:808` (board controller), `:927` (`open_link`), `:990` (`address_answer`), `:3588` (`frame_files`); `ui/plugins/host.js`, `ui/plugins/market-smoke.js`. Tests: `ui/test/settings-plugins.test.mjs`, `plugin-bridge.test.mjs`, `market-smoke.test.mjs`, `browser/workspace-e2e.mjs`, fixture `ui/test/fixtures/workspace-fixture.mjs:1393`.
- Wired in `app.js:786-803`: `installedChanged(list)` updates `state.installedPlugins`, `pluginHost.sync(list)`, and makes meetings UIs `forgetKnowledge()`.
- Defined on synced Teams chat-message records at `workspace/graph.rs:1969`: `chatId` = the Graph chat id (source with `chat:` stripped), alongside `channel:"chat"`, `title`, `chatType`, `from`, `fromId`, `isMine`, `at`, `conversationId` (= `chat:<id>`), `text`.
- Consumers: Communication Rules matching (`workspace/twin/rules.rs:445, 471-476`, `normalize_chat_id` :315, match :569-580); automations thread lookup (`automations/context.rs:1201`); chat send review (`actions.rs:469`, `:741` requires `chatId`); UI `selectors.js:186` (falls back to `source` minus `chat:`); fixtures `twin-rule-cases.json`, `workspace-fixture.mjs`. Plugin-facing `ctx.echo.read` exposes chats as source ids `chat:<id>` (`plugins/services/echo_read.rs:1-16`), not a `chatId` filter.
- Only use: `/me/memberOf` in `Graph::discover_teams_channels` (`workspace/graph.rs:1240`), a fallback when `/me/joinedTeams` returns `permission_required`; filtered to groups whose `resourceProvisioningOptions` contains `"Team"`. Test `graph.rs:3180`. It lists the user's teams; it does not return tenant or organisation data.
- No `/organization` or `verifiedDomains` read exists anywhere in `src-tauri/src` (rg). `BASE_SCOPES` = `openid profile offline_access User.Read` (`graph.rs:49`).
- Chat member tenant data: the cached chat catalog keeps members slimmed to `{userId, displayName}`, at most 25 (`slim_chat`, `graph.rs:2219-2245`; comment: full member objects with tenant were dropped for size). `tenantId` is not stored. At Send, `actions.rs:461-469` re-reads `/chats/{id}?$expand=members` from Graph and passes the full `members` as review `recipients`.
- Unknown `uses` key refuses the whole manifest (`capabilities.rs:194`); consent is per top-level key.
- Turning off unloads and forgets providers (`services/mod.rs:353`); on/off is whole-plugin, stored in the registry `Installed.enabled`.
- Chat member tenant ids deliberately not cached (`graph.rs:2220-2221`).
- Spec §8 `chatId` filter: `chatId` exists on chat-message records (`graph.rs:1969`) — holds.
- Spec §4 "A newly installed provider is added off": today install turns the whole plugin on ("is installed and on", `settings-plugins.js:499`); the spec's per-layer off is separate from `enabled` — keeps `set_enabled` in place as the plugin-level switch.
- `plugins_request` responses (`installed`, `set_enabled`) → all UI callers above; contract fixtures rule in AGENTS.md applies to `plugins_request` shapes (fixture mechanism `plugins/testkit.rs:59`).
