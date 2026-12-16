# Reply context slice 2b: Twin and automation on the voice layers — Implementation Plan

> For agentic workers: implement task by task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Put Twin and reply/post automation runs on the 2a voice pipeline, add the grouped playbook picker, and keep Twin send decisions identical when only the built-in layer is on.

**Architecture:** Tasks 1-2 come first (arch review AR-1). They add one pack readiness check and one pure playbook-effects function, and they record a send-decision replay fixture against today's code. Later tasks then move the Twin and automations onto a shared voice function extracted from `Core::draft_voice`, and the fixture must keep passing.

**Tech Stack:** Rust (Tauri, tokio tests, `FakeRunner`, `test_core*`), vanilla JS UI (node:test), contract fixtures.

**Spec:** `docs/superpowers/tasks/2026-12-15-reply-context-twin-automation/spec.md` (items and ACs are cited as §n and ACn). Analysis: `technical-analysis.md` in the same folder. Paths are under `src-tauri/src/workspace/` unless they start with `ui/`. Run `cargo` from `src-tauri/`.

## Global Constraints
- Commit after each task, using the repository's existing convention.
- Only non-private sources are asked on any path. Microsoft tokens and plugin secrets never reach snapshot types or the webview (AC12).
- No tools on any reply run, and no extra Claude run per reply. Report automations keep `REPORT_WORKFLOW_SYSTEM` and their folder mount.
- Automation gate stays `workflow_comm_rule` (0.85, Single, `playbook_used: "workflow"`). The only new automation hold is never-list phrases.
- No code from feat/workspace-next. Tracked files never name the user's other app ("the personal knowledge base").
- After a response or record shape changes, regenerate fixtures with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` and commit the JSON in the same task.

## Review Focus
1. A rule edited mid-run to a plugin pin: the effects use the pin fixed before the run, and the gate's existing `rule.id`/mode checks still apply. Tested in Task 8.
2. Cancel during gather: after cancel no new plugin call starts, and a call already started may run to its host limit. Tested in Task 3.
3. A Cyrillic never-list phrase inside a longer Cyrillic word does not flag. Tested in Task 5.
4. Two layers offer the same prefixed id: the highest-ranked layer's part is used, with the highest threshold. Tested in Task 4.
5. Opening the picker while a Twin gather runs: the listing has its own short deadline and serves a fresh cache, so gathers keep their 3 s budget. Tested in Task 10.

---

### Task 1: One pack readiness function
**Files:** Modify `twin/pack.rs:871-877`, `twin/engine.rs:2286-2288`, `automations/run.rs:945-946`.
**Produces:** `pub enum PackReadiness { Ready, Empty, Unavailable(UnavailableReason) }`, with `UnavailableReason { Missing, Redirecting, Error(String) }` and `pub fn readiness(pack: &SkillPackStatus) -> PackReadiness` in `twin/pack.rs`.
**Test-first: yes** — `readiness_maps_every_pack_state`: usable→Ready, no playbooks→Empty, missing root→Unavailable(Missing), `refuse_redirecting` hit→Unavailable(Redirecting), read error→Unavailable(Error).
- [ ] Write the test and confirm it fails. Add the function, then replace the three call sites. Call-site mappings (PR-003):
  - Twin (`engine.rs:2286-2288`): `primary_usable` becomes `matches!(readiness, Ready | Empty)`. On `Unavailable(Error(e))` the Twin returns `e` as an error, so a pack error still fails the job as today's `?` does. Task 8 turns it into a `vault_unavailable` hold.
  - Drafts (`pack.rs:871-877`, today `ready_for_drafts`): `matches!(readiness, Ready)`. This keeps the content requirement and adds the redirect refusal, which `ready_for_drafts` lacks. That is a deliberate change: a redirecting pack no longer feeds drafts.
  - Automations (`run.rs:945-946`): keep today's truth table, expressed over `readiness`.
- [ ] Twin behaviour does not change, so the existing engine and run tests must still pass. Add `drafts_refuse_redirecting_pack` next to the existing `ready_for_drafts` tests in `twin/pack.rs`.

### Task 2: Pure playbook effects and the send-decision replay fixture (AC1)
**Files:** Modify `twin/engine.rs:356-379, 2385-2388, 2422-2428, 2448-2455, 2758-2764`. Create `ui/test/fixtures/contract/twin-send-decisions.json`.
**Produces:** `pub struct PlaybookEffects { threshold: f32, single: bool, vault_unavailable: bool, hold: Option<String> }` and `fn playbook_effects(inp: &EffectsInput) -> PlaybookEffects`. `EffectsInput` holds `pack, rule (pre-run), readiness, played: &str`. Task 8 adds the voice fields. Also `fn model_gate(effects, output) -> Option<String>`: the risk-flag and confidence checks moved out of `:2758-2764` with byte-identical messages.
**Test-first: yes** — `twin_send_decisions_replay` builds cases from pack state (usable, missing, empty, redirecting, error) × rule (thresholds 0.6/0.9, each `DeliveryShape`) × pin (`auto`, bare slug in the offered 12, bare slug outside the 12, unknown) × outcome (confidence 0.7/0.95, `playbookUsed`, 1 and 3 lines). For each case it records `{threshold, deliveryShape, joinedLines, send|hold, reasons}`. Without `UPDATE_CONTRACT_FIXTURES` it compares against the file.
- [ ] Extract the functions with no behaviour change. The job folds `effects.threshold` and delivery from the result, and the gate reads `effects`. Neither re-derives anything.
- [ ] Record the fixture on this code (`UPDATE_CONTRACT_FIXTURES=1 cargo test twin_send_decisions_replay`). It is frozen from here on. Tests `:4542` and `:5864` must stay green.

### Task 3: Shared voice function, typed built-in status, CR-020, CR-021
**Files:** Modify `ai_jobs.rs:1195-1340` (move the body into new `voice/pipeline.rs`), `voice/ask.rs:165-192`, `reply_context/mod.rs:113`.
**Produces:** `pub async fn assemble_voice(core, VoiceRequest { purpose: Purpose, person: Option<..>, channel, audience: Audience, pin: PlaybookRef, cancel: CancelToken }) -> VoiceAssembly { merged, rendered: Rendered { voice, facts }, builtin: BuiltinStatus, voice_given: bool, provenance }`. Also `enum BuiltinStatus { Off, Used, NotSetUp, Empty, Unavailable(UnavailableReason) }` and `Purpose::{Draft, Revise, Twin, Automation}` accepted by `build_ask`. `voice_given` is true when the merged parts hold a style, `person.writing`, a playbook or a rule. Examples alone or facts alone give false. Provenance rows are rendered from the typed status and are never read for decisions. `Audience` is a placeholder type here; Task 6 fills it.
**Test-first: yes** — four tests, each failing before the change:
- `cr021_builtin_error_skips_layer`: `draft_pack_selection` errors → the run continues, `builtin == Unavailable(Error)`, and the provenance row says `skipped: error`.
- `cr020_no_plugin_call_after_cancel`: a fake plugin counts calls, cancel fires after the first layer, and the count stays 1.
- `voice_given_false_for_examples_only` and `voice_given_false_for_facts_only`.
- [ ] Manual drafts call `assemble_voice` with no other change. The `ai_jobs.rs:2543-3500` voice tests must pass unchanged.

### Task 4: Plugin playbook threshold and delivery through merge, CR-030
**Files:** Modify `voice/merge.rs:93, 137, 259`, `reply_context/validate.rs:89,158`, `voice/layers.rs`.
**Produces:** `PlaybookPart { .., confidence_threshold: Option<f32>, delivery }`, carried from the validated answer.
**Test-first: yes** — two failing tests, both fail today because `PlaybookPart` has no threshold field and layer names are not checked:
- `duplicate_prefixed_id_uses_top_layer_and_max_threshold` (in the `voice/merge.rs` test module): two layers offer `p:reply` with 0.8 and 0.9 → asserts the merged playbook is the top-ranked layer's part and its `confidence_threshold == Some(0.9)`.
- `cr030_layer_names_reserved_and_unique` (in the `voice/layers.rs` test module): asserts that writing a plugin layer named like a core layer (e.g. `Reply skill`, `Your messages`) or a duplicate name is rejected or renamed on write, as the 2a finding states.
- [ ] Implement until both pass.

### Task 5: CR-022 and CR-028
**Files:** Modify `prompts.rs:139` (manual-draft prompts only), `voice/cleanup.rs:66`.
**Test-first: yes** — two failing tests: today the reply rule appears more than once in the manual-draft prompt, and phrase matching is substring-based:
- `cr022_manual_draft_prompt_has_one_reply_rule` (in the `prompts.rs` test module): asserts the rendered manual-draft prompt contains the reply rule exactly once, and that `TWIN_REPLY_SYSTEM` does not contain it.
- `cr028_phrase_matches_whole_words_only` (in the `voice/cleanup.rs` test module): with `never = ["кот"]`, asserts `котлета` does not flag and `кот пришёл` does. Add the same check for an ASCII phrase.
- [ ] Use Unicode word boundaries via the `regex` crate's `\b`, which is Unicode-aware by default, or an equivalent check on `char::is_alphanumeric` at both ends. Do not add a dependency if `regex` is absent.

### Task 6: Examples audience (§7, AC8)
**Files:** Modify `voice/examples.rs:45`, `voice/pipeline.rs`, `twin/digest.rs:1120-1128`. Callers build the audience before the run.
**Produces:** `enum Audience { OnlyPerson(PersonKey), Wider, Unknown }` and `fn audience_for_reply(surface: &DispatchSurface, source, sender) -> Audience`, built from `resolve_dispatch_surface(source)`. When the source mail has more than 8 unique recipients it returns `Wider`, even though dispatch (`actions.rs:806`) replies to the sender alone (PR-001). Also `fn audience_for_post(post_target) -> Audience`. `examples_for` returns nothing unless the audience is `OnlyPerson` of that same person.
**Test-first: yes** — `examples_only_for_exact_one_person`: 1:1 mail and a 1:1 chat get examples. Reply-all, a group chat, a channel post, mail with more than 8 recipients, an unknown chat type and a chat missing from the catalog get none. `approval_switch_to_reply_all_holds_for_fresh_draft`: approving a held reply with reply-all re-holds it with a fresh-draft reason and sends nothing.
- [ ] Manual drafts pass their audience too. This narrows 2a by design.

### Task 7: One citation type and its readers (§8, AC10)
**Files:** Modify `twin/engine.rs:64-67, 1405, 1463`, `twin/digest.rs:398-403, 2056-2066`, `inspect_automation_run`, `ui/workspace/twin-model.js:530-532`, `ui/workspace/view-reports.js:229,250`. Fixtures: `twin-approvals`, `twin-inspect`, the digest fixture.
**Produces:** `#[serde(untagged)] enum StoredCitation { Source { source, title }, Path { path, excerpt } }` and `fn citation_view(&StoredCitation) -> Value`. The view gives `{source,title}` for new citations and `{path,excerpt}` for old ones. `kbExcerpts` stops requiring `path`.
**Test-first: yes** — two failing tests: today a citation must carry `path`, so a `{source,title}` citation is dropped or fails to deserialize:
- `inspect_lists_new_and_old_citations` (Rust, in the `twin/engine.rs` test module next to the approve-send tests): approve-send writes a `{source,title}` citation into the activity; asserts the inspect view returns `{source,title}` for it and `{path,excerpt}` for a stored old-shape citation.
- `ui/test/twin-model.test.mjs`: asserts the inspector renders "source — title" for new citations and the passage for old ones.

### Task 8: Twin run on the shared pipeline (§2, §4, §5; AC1, AC3-AC7, AC13)
**Files:** Modify `twin/engine.rs:1291-1355` (delete `build_twin_prompt_section`), `:2285-2470`, `:740-790`, the `playbook_effects` from Task 2, and `prompts.rs:266-287` (`TWIN_REPLY_SYSTEM`, `TWIN_REPLY_SCHEMA`), `:1062` (`cited_path_given`, delete if unused).
**Consumes:** `readiness`, `assemble_voice`, `BuiltinStatus`, `PlaybookPart` thresholds, `Audience`, `StoredCitation`.
**Interfaces:** `EffectsInput` gains `builtin: BuiltinStatus`, `voice_given: bool`, `offered: &[MergedPlaybook]`. The rules:
- A bare `playbookUsed` or bare pin is looked up in the full pack whenever the pack resolves, whatever the layer's on state.
- A bare pin whose pack does not resolve holds with `vault_unavailable`.
- A prefixed id counts only when it was offered. When it was, the threshold is max(rule, part) and `single`/`email_plain` delivery joins the lines.
- A prefixed pin whose layer is on but gave no answer holds. A pin whose layer is off, private or uninstalled uses the rule's own values.
- `builtin == Unavailable(_)` holds with `vault_unavailable`. `Empty` sends with the rule's values.
- With the built-in layer on, `NotSetUp` and `Unavailable(Missing)` hold with `vault_unavailable`, as they do today (PR-002).
- `!voice_given` holds.
The pin is `rule.playbook` read before the run. The gate keeps `max(current rule, pre-run)` and does not re-read the pin.

**Test-first: yes**, with each test failing before the change:
- `twin_send_decisions_replay` still passes with only the built-in layer on, now driven through the new path.
- `twin_run_is_tool_free_with_voice_input`: `folder: None`, no `twin` or `kbHits`, `<voice>` present (AC3).
- AC4: a bare slug outside the offered 12 raises the threshold, and a prefixed id that was not offered is dropped.
- AC5: a plugin playbook threshold 0.95 holds a 0.9 reply, and its `single` delivery joins the lines. A bare pin still holds with the built-in layer off. A pinned plugin layer that times out holds.
- AC6: holds for built-in redirecting, built-in error, examples only, facts only, built-in not ready, and defaults only. Sends with the built-in layer off plus a plugin voice, and with an empty pack.
- AC7: a never-list phrase becomes a `riskFlags` entry and holds the send.
- AC13: citations are capped at 6 and must be offered; activity, approval and Twin draft records carry `provenance.voice`; a prompt test asserts the `prompts.rs:279` clause names `<voice>` and `<facts>`.
- `rule_changed_mid_run_to_plugin_pin_uses_pre_run_pin`.
- [ ] Update the prompt tests at `prompts.rs:1967-1977, 2496, 2535-2536` to the new text, then regenerate the Twin fixtures.

### Task 9: Reply/post automations on the shared pipeline (§3, AC2, AC3, AC13)
**Files:** Modify `automations/run.rs:297-315, 921-1000` (`workflow_comm_rule` unchanged), `prompts.rs:210-252` (`AUTOMATION_SYSTEM`), `:243` (`AUTOMATION_SCHEMA`: add `playbookUsed`, `citations`), `automations/context.rs:192, 527`, the automation editor in `ui/workspace/view-automations.js`. Fixtures: `automation-run-*`.
**Produces:** `fn writes_reply_or_post(a: &Automation) -> bool`, checked before the run. For reply/post runs:
- `assemble_voice` is called with `Purpose::Automation` and pin `auto`. A post with no trigger message has person `None`, no examples, and `postTarget`'s channel.
- "Knowledge vault" asks the built-in layer. Extra folders are dropped and the run has `folder: None`.
- Cleanup flags join `workflow_output.risk_flags`.
- Run records get `citations` and `provenance.voice`.
**Test-first: yes**
- `automation_gate_ignores_named_playbook`: the model names a pack playbook with threshold 0.99 and `single`, and the decision stays 0.85 / one message / `workflow`.
- `automation_never_list_phrase_holds`.
- `reply_automation_with_vault_mounts_nothing` and `report_automation_keeps_folder` (AC3).
- `post_without_trigger_asks_person_null`.
- `automation_prompt_has_279_clause`.
- UI test: the vault and extra-folder settings show only on report automations.

### Task 10: Playbooks read path and cache (§6, backend)
**Files:** Modify `plugins/manager.rs:441`, `plugin_data.rs:79-88` (drop `dead_code`), `lib.rs` (register inside `app_page_only`), plus the new command or workspace op. Fixture: new `plugin-playbooks.json`.
**Produces:** a `playbooks()` response `[{plugin, entries: [{slug,name,audience,language,delivery,confidenceThreshold}]}]`, capped at 50 entries. It lists only plugins with at least one on, non-private layer. The caller check is the command's first statement. Core caches the listing, serves it cache-first, and refreshes on plugin reload or when the picker opens and the cache is stale. Each listing call has its own short deadline (≤1 s).
**Test-first: yes**
- `playbooks_filters_off_and_private_layers_and_caps_50`.
- `playbooks_serves_fresh_cache_without_plugin_call`.
- `playbooks_listing_deadline_does_not_delay_gather`: a slow fake listing and a concurrent gather both finish within their budgets.
- The contract fixture test.

### Task 11: Grouped picker UI (§6, AC9)
**Files:** Modify `ui/workspace/view-automations.js:820-824, 865, 968` and the matching `ui/test` file.
**Test-first: yes** — the picker shows `auto`, then the pack playbooks, then one group per plugin from the fixture. A saved `<plugin>:<slug>` round-trips through `mutate`. A stored pin missing from the listing is still shown as selected, labelled unavailable. The backend fallback for a pin whose layer is off, private or uninstalled is covered by AC9 in Task 8's effects tests. Add `pin_of_off_layer_uses_rule_values` there if it is not already present.
- [ ] Opening the picker triggers a refresh only when the cache is stale.

## Negative-constraint pass
- No private sources (§Scope, AC12): the gather keeps `Skip::Private` (Tasks 3, 10). The picker excludes private layers (Task 10).
- No tools on reply runs: Tasks 8 and 9 set `folder: None`. Only report automations keep the mount (Task 9).
- No extra Claude run: Tasks 8 and 9 reuse the single run.
- Automation decisions unchanged apart from never-list phrases: Task 9 leaves the gate untouched and AC2 tests it. Automations never pass `"workflow"` as the pin (Task 9).
- No per-run "Use my voice" on the Twin: Task 8 follows the layer list.
- Voice learner unchanged beyond reading the new citation shape: Task 7 only adds the reader.
- Report automations unchanged: Task 9's predicate.
- No 2c work (Send recheck, `Recipients` dead_code allow, guest tenant, `/organization`), no slice 3, no feat/workspace-next code: no task touches them.
- Tokens and secrets stay out of the webview: Task 10's response carries display fields only.
