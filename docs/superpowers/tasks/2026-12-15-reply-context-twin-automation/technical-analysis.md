# Technical Research

**Task**: twin automation voice playbook
**Generated**: 2026-12-15
**Research path**: filesystem

---

## 1. Original Context

Slice 2b of the approved design docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md, on branch feat/reply-context-plugins (continue on it). Slice 1 (core reply-context plugin role) and slice 2a (voice layers on manual drafts; run records in docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/) are committed there. Slice 2b = move the Twin and automation (auto-reply) runs onto the same voice layers that manual drafts now use (read_layers, merge and budget, <voice>/<facts> blocks, built-in Reply skill layer via the shared pack selection, own examples, cleanup pass, {source,title} citations, provenance.voice), and add the playbook picker (auto = the model picks from the offered playbooks; playbookUsed bare vs <plugin>:<slug>). Must preserve effective_threshold and playbook_says_single behaviour exactly, proven by a replay fixture comparing today's Twin/automation decisions with the new path. Still non-private sources only (private sources wait for the Send-time recipient recheck in 2c). Revisit before this slice the open risk that Your messages examples may carry 1:1 text into a reply-all to outside recipients. Consider the 2a fix-later findings that touch these paths (CR-020 gather ignores cancel token, CR-021 built-in layer error fails the whole draft, CR-022 one-reply rule dropped from draft prompts, CR-028 phrase flag matches inside words, CR-030 layer names not reserved/unique; listed in docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/code-review-final.json). Out of scope: 2c (private sources, Send recheck, B2B guest tenant, live /organization check, Recipients dead_code allow) and slice 3 (Knowledge 2.0 in the marketplace). Do not use feat/workspace-next code, only ideas. Never use the name of the user's other app in any written file (say "the personal knowledge base").

---

## 2. Codebase Findings

Paths under `src-tauri/src/workspace/` unless they start with `ui/`.

### Existing Implementations

**Purpose A: the Twin writes an automatic reply in the user's voice and decides send / hold.**
- `twin/engine.rs:2285-2470` (`execute_twin_job` stage 3-5): resolves the pack (`reply_skill_pack`), `primary_usable` = primary available + root dir + `refuse_redirecting`; `kb_hits_block` presearch; `ctx.input["twin"] = build_twin_prompt_section(...)` (`:2329`), `ctx.input["kbHits"]` (`:2331`); system `TWIN_REPLY_SYSTEM`; **`folder: Some(FolderRun{pack.root, extra_dirs})`** (`:2333`) - the Twin run is a tool run over the pack folder, unlike 2a manual drafts (`folder: None`).
- `build_twin_prompt_section` `twin/engine.rs:1291-1355`: JSON section from `select_pack(pack, rule, None)` (kb hits passed separately): `ruleId, targetKind, deliveryShape, playbookPreference, confidenceThreshold, skillMode, primaryAvailable, playbook (+sourceExcerpt), availablePlaybooks[{slug,path,name,audience,language,delivery,markdown}], contextFiles, skillInstructions`. Production caller only `:2329`; test `:6178`.
- `effective_threshold` `twin/engine.rs:370-379`: max of `rule.confidence_threshold` and `confidence_threshold` of every **pack.playbooks** entry (whole pack, not just the 12 offered) whose slug == `playbook_used` or == pinned `rule.playbook` (when not `auto`). Applied only `if primary_usable` (`:2385-2388`) by overwriting `rule.confidence_threshold`; gate uses `max(current rule, g.rule)` (`:2720`) and holds when `confidence < threshold` (`:2760`).
- `playbook_says_single` `twin/engine.rs:356-366`: slug = pinned rule playbook else `playbook_used`; true when that pack playbook's `delivery` is `single` or `email_plain`. Used only for `DeliveryShape::PlaybookDefault` and only `primary_usable && ...` (`:2422-2428`); mail or single joins lines, burst truncates to `MAX_BURST_LINES`.
- `parse_twin_model_outcome`/`:740-790`: `playbook_used` sanitized only (not checked against offered; empty → `"auto"`); citations `{path, excerpt}` ≤ 10, then filtered by `prompts::cited_path_given` (`prompts.rs:1062`) against the `twin` section paths and kb-hit notes (`engine.rs:2364-2372`).
- `!primary_usable` adds risk flag `vault_unavailable` (`:2448-2455`), which holds any auto-send.
- Twin Draft-mode record: `ai_draft_record` with options `{twin:true, ruleId, playbookUsed, confidence}` (`:2486-2492`), no `citations`, no `provenance.voice`.
- Tests: `the_playbooks_higher_confidence_threshold_holds_a_reply_the_rule_would_send` (`engine.rs:4542`), `a_playbook_that_delivers_single_sends_one_message_where_the_rule_leaves_it_the_choice` (`:5864`).

**Purpose B: an automation writes a reply / post that may auto-send.**
- `automations/run.rs:921-1000`: pack resolved only when `a.read.knowledge_vault || a.deliver.stage_vault_note`; mounted as `folder` when `knowledge_vault` and usable. **No `twin` section, no kb hits, no pack selection** in the automation input; system `AUTOMATION_SYSTEM` (or `REPORT_WORKFLOW_SYSTEM` for reports).
- Gate: `workflow_comm_rule` (`run.rs:551-565`) hard-codes `playbook: "workflow"`, `delivery_shape: Single`, `confidence_threshold: 0.85`; `workflow_output` (`:297-315`) sets `playbook_used: "workflow"`, `citations: []`. `effective_threshold`/`playbook_says_single` are **not called** on the automation path; it goes through `gate_and_dispatch` (`engine.rs:2676`).
- Draft text comes from `AUTOMATION_SCHEMA` field `draft` (`prompts.rs:243`), which has no `playbookUsed`/`citations`.
- Trigger conversation via `prompts::draft_context` (`automations/context.rs:527`), `draftReply` input flag (`context.rs:192`).

**Purpose C: voice layers on a draft (built in 2a, manual drafts only).**
- `Core::draft_voice` `ai_jobs.rs:1195-1340`: `read_layers` (`voice/layers.rs:321`) over `reply_source_listing` (`layers.rs:502`); `build_ask` (`voice/ask.rs:165`, purpose `draft|revise` only, `:192`); built-in via `draft_pack_selection` (`twin/engine.rs:1664`) joined with `gather_reply_context(ask, sources, Recipients::Chat{verdict:None})` (`ai_jobs.rs:1270-1282`); per-layer `LayerInput` with `LayerCaps::builtin()`/`plugin()`; `examples_for` (`voice/examples.rs`); `merge(inputs, parse_playbook_ref(rule.playbook))` (`voice/merge.rs:445`); `render` (`voice/render.rs`). Then `parse_voice_draft` (`prompts.rs:1085`) keeps `playbookUsed` only if in `merged.offered.playbooks`, citations `{source,title}` ≤ 6 only if offered; `cleanup(&text, channel, never)` (`ai_jobs.rs:638`); `provenance.voice` (`:668`).
- `PlaybookPart` (`voice/merge.rs:93`) carries `delivery` but **no confidence threshold**; plugin answers' `confidenceThreshold` is validated (`reply_context/validate.rs:89,158`) but not carried into merge.
- `MergedPlaybook.id`: bare slug for core layers, `<plugin>:<slug>` for plugin layers (`merge.rs:259`).

**Purpose D: user picks a playbook per Communication Rule.**
- `ui/workspace/view-automations.js:820-824` `playbookChoices`: `auto` + pack playbooks only; used at `:865` (rule edit) and `:968` (new rule). Rule `playbook` is a free string, default `auto` (`twin/rules.rs:22`).
- `PluginManager::list_playbooks` (`plugins/manager.rs:441`, validated, never cached) has **no production caller**; `PluginCaller::list_playbooks` default returns `NotLoaded` with `#[allow(dead_code)]` (`plugin_data.rs:79-88`).

**Purpose E: own examples must not leak into the wrong audience.**
- `examples_for` (`voice/examples.rs:45`): `SentChannel::All`, mail by the person's address in recipients, Teams only in 1:1 chats holding that teamsId (CR-012); no check of the current reply's recipients. 2a spec decision accepted this risk "for 2a, revisit before 2b" (`draft-paths/decisions.jsonl:2`).

**Other touched code**: `prompts.rs:210-252` (`AUTOMATION_SYSTEM`), `:266-286` (`TWIN_REPLY_SYSTEM`, references `twin`, `kbHits`, file paths, `{path,excerpt}` citations), `:287` `TWIN_REPLY_SCHEMA`; `voice/cleanup.rs:66` (phrase `contains`); `twin/selection.rs:109` `select_pack` (first 12 playbooks).

### Decisions Already in the Code
- Twin runs mount the pack folder (tools) and instruct the model to read playbooks/vault files; manual drafts are tool-free. Design constraint "Draft runs stay tool-free" (§Constraints) - reason for the Twin's folder: none found beyond `TWIN_REPLY_SYSTEM` text.
- Threshold/delivery are looked up by slug in the full `pack.playbooks`, not in what was offered; Twin `playbook_used` is not validated against the offer, manual `playbookUsed` is (`prompts.rs:1091-1100`).
- Automation auto-reply uses a synthetic rule (0.85, Single, `workflow`) and never consults a playbook.
- 2a decision: "In 2a the layer list drives manual drafts only, over also switching the Twin's pack use" (draft-paths `spec.md` Decisions). Built-in layer keeps today's sizes (12×3,000 playbooks etc.), plugin budget 9,000/2,500 only for plugin layers + examples.
- Built-in layer contributes no never-list (2a decision), so cleanup is a no-op for built-in-only users.
- `playbookUsed` bare for built-in, prefixed for plugin (2a decision; `ask.rs:28-38`).
- UI reads both citation shapes (`view-inbox.js:576-580` `citationText`).

### Task Statements Checked Against the Code
- "Preserve effective_threshold and playbook_says_single exactly" - holds for the Twin (`engine.rs:356-379`); for **automation**, neither is called today (`run.rs:551-565`), so "today's automation decisions" are the fixed 0.85/Single rule.
- "proven by a replay fixture comparing today's Twin/automation decisions" - `twin-rule-cases.json` exists (`ui/test/fixtures/contract/`, written by `twin/rules.rs:788-1024`) but holds **rule matching** (`match_rule`) and record readability cases, not threshold/delivery/send decisions. No decision replay fixture found.
- "built-in Reply skill layer via the shared pack selection" - holds: `draft_pack_selection` and `build_twin_prompt_section` both use `select_pack` (`engine.rs:1297,1687`); Twin passes kb hits separately.
- "own examples, cleanup pass, {source,title} citations, provenance.voice" on Twin/automation - none exist there today; Twin citations are `{path, excerpt}` (`engine.rs:64-67`).
- "playbook picker (auto = model picks from the offered playbooks)" - Twin already does this from `availablePlaybooks` (pack only); manual drafts do it from `<playbook>` blocks.
- "Still non-private sources only" - holds: gather bars private with `Skip::Private` (2a).
- CR-020/021/022/028/030 - all `status: wont-fix`, `action: fix-later` in `code-review-final.json`; CR-020 at `ai_jobs.rs:1255` (gather without cancel), CR-021 `let builtin = builtin?;` (`ai_jobs.rs:1283`), CR-022 `prompts.rs:139` (no one-reply rule while `rule_meta` renders burst; on the Twin, burst is a valid output shape), CR-028 `voice/cleanup.rs:66`, CR-030 `voice/merge.rs:137`.
- "Do not use feat/workspace-next code" / naming rule - process constraints, not code facts.

### Consumers of Changed Contracts
- `TwinCitation {path, excerpt}`: activity record `engine.rs:1405`, approval record `:1463`; `twin/digest.rs:2056-2066` builds `kbExcerpts` **requiring `path`** (non-path citations are dropped); `ui/workspace/twin-model.js:530-532`, `ui/workspace/view-reports.js:229,250` ("Knowledge & style excerpts"); fixtures `twin-approvals.json`, `twin-inspect.json`.
- `playbookUsed` / `playbook_used`: `effective_threshold`, `playbook_says_single`, activity `:1399`, approval `:1457`, Twin draft options `:2490`; UI `view-inbox.js:562` (twinLabel), `view-automations.js:684` (badge), `twin-model.js` `playbook`.
- `TWIN_REPLY_SYSTEM`/`AUTOMATION_SYSTEM` text: tests asserting they do **not** contain `<voice>`/`lower "rank"` and do contain `twin.skillInstructions` (`prompts.rs:1967-1977`, `:2496`, `:2535-2536`); `TWIN_REPLY_SCHEMA`, `AUTOMATION_SCHEMA` (`automation-run-*.json` fixtures).
- `cited_path_given` (`prompts.rs:1062`): only caller `engine.rs:2366` plus tests `prompts.rs:2245-2287`.
- `build_ask` purpose: today `draft|revise`; design allows `automation|twin` (§2).
- `PluginCaller::list_playbooks`: no caller; `playbookChoices` reads `pack.playbooks`.

### Architecture and Layers Affected
- Engine: `twin/engine.rs` (Twin job, gate), `automations/run.rs` (workflow run, plan_reply).
- Voice: `voice/{ask,merge,render,cleanup,examples,layers}.rs`, `ai_jobs.rs::draft_voice`.
- Prompts: `prompts.rs` system prompts, schemas, parsers.
- Plugins: `plugins/manager.rs::list_playbooks`, `plugin_data.rs::PluginCaller`.
- UI: `view-automations.js` (rule picker, inspector), `twin-model.js`, `view-reports.js`, `view-inbox.js`.

### Integration Points
- `gather_reply_context` (`reply_context/mod.rs:113`) → plugin host `replyContext.contribute` (3 s per layer, 3.5 s whole).
- `kb.py` presearch via `kb_hits_block`; Graph full mail texts (`full_mail_texts`).
- `ClaudeRunner` (`MAX_PARALLEL = 2`), `FolderRun` mounts.

### Patterns and Conventions
- Per-layer `LayerInput` + `LayerCaps` (no branching on layer kind); one pack selection rendered twice.
- Tauri commands: caller check first, register in `app_page_only`; UI writes through `mutate` (AGENTS.md).
- Contract fixtures regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.

---

## 3. Documentation Findings

### Guides and Architecture Docs
`.ai-run/guides/` present: `architecture/architecture.md`, `development/development-practices.md`, `testing/testing-patterns.md`, `quality-gates.md`, `standards/git-workflow.md`, `project.md`. Testing guide: FakeRunner, `contract_fixture`, `test_core`.

### Architectural Decisions
Design §4 (playbooks merge "exactly as the Twin's availablePlaybooks works today"), §9 (built-in layer), §10a (citations), Build order step 5 ("Twin and automation paths on the same gather function, with `twin-rule-cases.json` replayed to identical send decisions when only the built-in layer is on"). 2a `spec.md` Decisions list (see above).

### Derived Conventions
Provenance rows `{plugin,name,rank,parts,ms|skipped}`; skip reasons strings (`private`, `not ready`, `error`).

---

## 4. Testing Landscape

### Existing Coverage
- Twin: `twin/engine.rs` tests (threshold `:4542`, single delivery `:5864`, citations filter, kbHits `:5021`, section `:5786`, `:6178`).
- Automation: `automations/run.rs` tests (`:1664` system, `:2397` draftReply, `:3233`/`:3949` vault mount).
- Voice: `voice/merge.rs` (budgets, pin, offered), `voice/layers.rs`, `ai_jobs.rs:2543-3500` (voice drafts, playbookUsed/citations filtering).
- Rule matching fixture `twin-rule-cases.json` + `ui/test/twin-model.test.mjs`.

### Testing Framework and Patterns
`cargo test` (tokio tests, `pin_now`, `test_core_with_twin_rule`, `FakeRunner::push_json`, `FakeGraph::answer`); node:test for UI with contract fixtures.

### Coverage Gaps
- No fixture of Twin/automation send decisions (threshold, delivery, hold reasons) across rules × playbooks.
- No test of Twin with plugin layers, examples, or cleanup; no test for picker grouping by plugin.

---

## 5. Configuration and Environment

### Environment Variables
`UPDATE_CONTRACT_FIXTURES` (fixture regeneration); `CONNECT_ECHO_PLUGINS_DIR` (echo plugin tests).

### Configuration Files
Layer list per workspace local record `voice_layers` (`voice/layers.rs:15`); Communication Rules local records (`twin/rules.rs`); Autopilot settings (`skill_pref`, armed).

### Feature Flags and Deployment Concerns
None found beyond the layer on/off state and rule `mode`.

---

## 6. Risk Indicators

- Twin run is a folder (tool) run reading files the model chooses; `<voice>` text-only input differs from today's mounted-folder behaviour - parity of send decisions depends on what the model sees (`engine.rs:2333`, `TWIN_REPLY_SYSTEM`).
- `effective_threshold`/`playbook_says_single` key on bare pack slugs in the full pack; a prefixed or filtered `playbookUsed` (as `parse_voice_draft` does) changes threshold lookup silently (`engine.rs:356-379`, `prompts.rs:1091`).
- Plugin playbook `confidenceThreshold` is dropped before merge (`merge.rs:93`, `validate.rs:89`).
- Speculative: the decision replay fixture does not exist yet; `twin-rule-cases.json` covers rule matching only.
- Automation has no threshold/delivery from playbooks today; "preserve" for automation means the fixed 0.85/Single rule (`run.rs:551-565`).
- `{source,title}` citations break `digest.rs:2056` `kbExcerpts` (requires `path`) and the Twin inspector/approval UI.
- Examples are selected by person only, independent of the reply's audience; Twin auto-sends without user review (`voice/examples.rs:45`; see Existing Implementations, Purpose E).
- CR-021 on the Twin path would fail an auto-reply job when `draft_pack_selection` errors; CR-022 interacts with Twin burst delivery (Twin legitimately returns 1-3 lines); CR-028 phrase false positives become Twin `riskFlags` that hold sends.
- `vault_unavailable` flag tied to `primary_usable`; meaning when the built-in layer is turned off in the list is undefined.
- `list_playbooks` has no caller; picker needs a new read path (Tauri command / workspace op, contract fixture).

---

## 7. Summary for Complexity Assessment

The slice touches the two auto-send engines (`twin/engine.rs::execute_twin_job`, `automations/run.rs`), the voice modules built in 2a (`voice/*`, `ai_jobs.rs::draft_voice`), system prompts and schemas in `prompts.rs`, the plugin playbooks listing (`plugins/manager.rs`, `plugin_data.rs`) and four UI files (rule picker in `view-automations.js`, `twin-model.js`, `view-reports.js`, `view-inbox.js`), plus contract fixtures (`twin-approvals`, `twin-inspect`, `automation-run-*`). The 2a voice pipeline is a reusable pattern, but it lives as a private method on the manual-draft path and is shaped around `DraftOptions`/`purpose: draft|revise`.

Novelty is concentrated in decision parity: the Twin today runs with the pack folder mounted, validates neither `playbookUsed` nor the offer, and derives threshold/delivery from bare pack slugs; automation uses a fixed 0.85/Single rule and no playbook at all. Citations change shape and their downstream reader (`digest.rs` `kbExcerpts`) requires `path`. Plugin playbook thresholds are validated but not carried through merge.

Test posture is good for individual Twin behaviours (FakeRunner tests for threshold and single delivery) and for the 2a voice pieces, but there is no decision replay fixture; the existing `twin-rule-cases.json` covers rule matching only. Key risks: auto-send parity, examples leaking into wider audiences on unreviewed sends, and the fix-later CR findings becoming hold/failure behaviours on the Twin.

---

## 8. External References

- `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` - resolved. §4 playbooks: "`auto` → every layer's offered playbooks, higher layers first, as a list the model picks from, exactly as the Twin's `availablePlaybooks` works today: the model returns `playbookUsed` (`<source>:<slug>`), and the Twin takes the confidence threshold and delivery shape from that choice (`effective_threshold`, `playbook_says_single`). Manual and automation drafts pick the same way. This keeps today's send decisions when only the built-in layer is on." §4 model rules added to `AUTOMATION_SYSTEM` and `TWIN_REPLY_SYSTEM`. §5: rule `playbook` = `auto` or `<pluginId>:<slug>`, picker grouped by plugin, `playbooks()` ≤ 50 `[{slug,name,audience,language,delivery,confidenceThreshold}]` cached by core, refreshed on reload or picker open; "Without a playbook, the rule's own values apply." §7: phrase match → Twin `riskFlags`. §9: `twin`, `kbHits` input fields go away. §10a: citations `{source,title}` ≤ 6. Build step 5: replay `twin-rule-cases.json` to identical send decisions with only the built-in layer on. Open risk: "Converting the Twin prompt from `twin`/`kbHits` to `<voice>`/`<facts>` touches automatic sends."
- `docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/spec.md` - resolved; 2a scope and Decisions (layer list drives manual drafts only; built-in keeps today's sizes; playbookUsed bare for built-in).
- `docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/code-review-final.json` - resolved; CR-020/021/022/028/030 texts as summarized in Section 2.
- `docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/decisions.jsonl:2` - open risk "Your messages 1:1 text in reply-all to outside recipients accepted for 2a, revisit before 2b".
