# Reply context slice 2a: voice layers on manual drafts — Implementation Plan

> **For agentic workers:** Use superpowers:subagent-driven-development or superpowers:executing-plans, task by task. Steps use `- [ ]`.

**Goal:** Manual drafts (`run_ai_draft`) take their voice from an ordered, per-workspace layer list (built-in Reply skill, plugin sources, Your messages, Connect defaults), merged under per-layer caps into `<voice>`/`<facts>`, cleaned, cited `{source,title}` and recorded in `provenance.voice`.

**Architecture:** New module `src-tauri/src/workspace/voice/` (layers, ask, merge, render, examples, cleanup). The slice-1 gather gets the private bar. The pack selection is extracted from `build_twin_prompt_section` so the Twin and the built-in layer render one value. UI adds a Settings › Replies tab and composer provenance.

**Tech Stack:** Rust (tokio, serde_json), Tauri, vanilla JS UI, `node:test`.

**Spec:** `docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/spec.md` (cites design `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` §n). Analysis: `technical-analysis.md` in the same folder. Paths are under `src-tauri/src/` unless they start with `ui/`.

## Global Constraints

- Commit per task using the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`); subjects ≤ 100 characters; no push.
- Rust tests: `cd src-tauri && cargo test <name>`; UI tests: `node --test ui/test/<file>`.
- When a native response or record shape changes: `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`, commit the JSON with the task.
- UI workspace writes go through the store's `mutate` (operation id + revision). Claude runs through `ClaudeRunner`; tests use `FakeRunner`.
- Twin reply jobs, automation runs, the voice learner and the playbook picker do not change (2b). Draft runs stay `folder: None`, one Claude run per draft.
- No Microsoft token or plugin secret in layer, ask, provenance or snapshot types. No code from feat/workspace-next. Never name the user's other app in any tracked file.
- Budgets (plugin layers + Your messages only): voice 9,000, facts 2,500; style 1,500; person 3,000/600; playbooks 1,500 (`auto`: name, audience, first 300 chars each); rules 1,200; examples 1,200, each 400; cut at a line end with "…". Built-in layer: today's caps (`twin/engine.rs:1300-1390`).
- Gather deadline unchanged: source 3 s, total 3.5 s.

## Review Focus

1. Plugin answer text containing `</voice>`, `</facts>` or `<fact` must not close or open a block — escaped (Task 7).
2. A plugin uninstalled while its entry is on, or a listing call that fails, must read as private/off, never as on (Task 3).
3. A text whose only newline is at index 0, or a single line longer than its cap, must still cut to non-empty text ending "…" (Task 1).
4. Cleanup on mixed Cyrillic/Latin drafts and on quoted text must not strip a greeting that is mid-paragraph (Task 8).
5. An old draft with path-string citations, and one with `{source,title}`, both render chips (Task 12).

---

### Task 1: Gather private bar and slice-1 caps (CR-014, CR-015, CR-016)

**Files:** Modify `workspace/reply_context/mod.rs:44-148`, `workspace/reply_context/validate.rs:9,~86,162`.

**Interfaces:** Produces `Skip::Private` (`reason() == "private"`); `gather_reply_context` skips every `SourceUse { private: true, .. }` before asking, whatever `use_for`.

Test-first: yes — `private_source_is_never_asked_under_either_use_for` (fake `PluginCaller` counts calls: 0; result row `Skipped(Skip::Private)`), `cut_keeps_text_when_first_newline_is_at_zero` (CR-015), `every_answer_string_is_capped` (CR-016: person.name/reference, rule.why, fact.title/reference, playbook slug/name/audience/language/delivery each over cap → cut), and for CR-014 either `budget_total_bounds_the_gather` or delete `Budget.total` with its uses.

- [ ] Write the four tests; run; expect FAIL.
- [ ] Add `Skip::Private` and the bar at the top of the per-source loop (`mod.rs:143`), keeping the org rule for 2c. Fix `cut()` so index 0 newline falls back to a char cut. Add caps to `CAPS` (builder picks values, ≤ 200 for names/slugs, ≤ 500 for references/why). Resolve CR-014. Remove dead_code allows on `UseFor::Everyone` (`:44`) and `Skip::reason` (`:70`) once used.
- [ ] Run `cargo test reply_context`; PASS. Commit.

### Task 2: CR-009 — registry read off the async thread

**Files:** Modify `plugins/manager.rs:410-464`.

Test-first: yes — `reply_ready_does_not_block_the_runtime` (current-thread runtime; a concurrent task completes while the registry read runs) fails before the fix. `text_is_stripped_right_after_the_grant_is_withdrawn` (`manager.rs:2027`) stays unchanged and passing.

- [ ] Write the test; FAIL. Move `Registry::load` + `Granted::of` in `reply_ready` into `tokio::task::spawn_blocking`, still read per ask. Run `cd src-tauri && cargo test manager`; PASS. Commit.

### Task 3: Layer list storage and the one reader

**Files:** Create `workspace/voice/mod.rs`, `workspace/voice/layers.rs`. Modify `workspace/plugin_data.rs:47-71` (trait), `plugins/manager.rs` (impl from `services/reply_context.rs:107-124`), `workspace/mod.rs` (ops `voice_layers`, `voice_layers_set`, following `autopilot_set` in `twin/digest.rs:834`).

**Interfaces — Produces:**

```rust
pub const KIND_VOICE_LAYERS: &str = "voice_layers"; // one local record per workspace, id "layers"
pub struct ReplySourceInfo { pub plugin: String, pub source: String, pub name: String, pub private: Option<bool>,
                             pub install: String /* registry install identity: install time + version */ }
// PluginCaller: fn reply_sources(&self) -> Vec<ReplySourceInfo> { Vec::new() }
pub enum LayerKey { Builtin, Source { plugin: String, source: String }, Examples, Defaults }
pub enum UseFor { Organisation, Everyone } // reuse reply_context::UseFor
pub struct Layer { pub key: LayerKey, pub name: String, pub on: bool, pub private: bool,
                   pub use_for: UseFor, pub banner: bool, pub rank: usize }
pub fn read_layers(repo: &Repository, wid: &str, listing: &[ReplySourceInfo]) -> Vec<Layer>;
```

Rules (spec Scope 1-3): absent/unreadable record → defaults (Builtin on at top alone, Examples off + banner, Defaults on) and `log::warn!`; listed source with no entry → off, bottom of plugin layers, banner; entry whose stored `private` differs from the listing, or whose stored `install` differs from the listing's, or whose plugin is absent from the listing → off + banner, and it stays off on later reads (even if the plugin is listed again or the private value flips back) until the next `voice_layers_set`; `private: None` or missing from listing → private; missing `useFor` → Organisation; Defaults always on, always last; Examples always just above Defaults. `voice_layers_set` takes order + on/off + useFor + `seen` (clears banners), stores each source entry's `private` and `install` from the live listing at write time, and rejects turning Defaults off. Response carries no secrets.

Test-first: yes — in `layers.rs` tests: `absent_list_reads_as_defaults`, `unreadable_list_reads_as_defaults_and_logs`, `new_source_is_off_at_bottom_with_banner`, `private_flip_resets_to_off`, `uninstalled_plugin_entry_resets_to_off`, `reinstalled_plugin_entry_resets_to_off` (install identity changed, plugin listed again → off + banner), `set_refreshes_private_and_install_from_listing` (after a flip, `voice_layers_set` turns the entry back on and it reads on), `unknown_privacy_counts_as_private`, `missing_use_for_reads_as_organisation`, `order_and_on_state_survive_reload` (AC2), `defaults_cannot_be_turned_off`.

- [ ] Write tests; FAIL. Implement; PASS. Add `voice_layers` response to contract fixtures; regenerate; commit.

### Task 4: Playbook reference and ask builder

**Files:** Create `workspace/voice/ask.rs`. Reuse `twin/triage.rs:711` `is_cyrillic_char` (make it `pub(crate)`), no second detector.

**Interfaces — Produces:**

```rust
pub enum PlaybookRef { Auto, Builtin(String), Plugin { plugin: String, slug: String } }
pub fn parse_playbook_ref(s: &str) -> PlaybookRef; // "auto"/"" → Auto, "a:b" → Plugin, else Builtin
pub fn build_ask(msg: &Record, opts: &DraftOptions, rule: Option<&CommRule>) -> Value;
// fields: purpose ("draft"|"revise"), channel, chat, person, subject, language, terms (≤20),
// playbook ("auto" unless Plugin → "<plugin>:<slug>"), text (stripped later per grant by the host)
```

Test-first: yes — `bare_rule_slug_asks_plugins_auto`, `plugin_slug_passes_as_is`, `revise_sets_purpose_revise`, `language_follows_latin_cyrillic_rule` (§2), `terms_capped_at_20`.

- [ ] Write tests; FAIL. Implement; PASS. Commit.

### Task 5: Extract the pack selection shared with the Twin

**Files:** Create `workspace/twin/selection.rs`; modify `twin/engine.rs:1290-1393` (`build_twin_prompt_section`, `draft_skill`).

**Interfaces — Produces:** `pub struct PackSelection { skill_md: Option<String>, context_files: Vec<(String /*title*/, String)>, pinned: Option<PinnedPlaybook /* incl. source_excerpt */>, available: Vec<PlaybookPreview>, rule_meta: Option<RuleMeta /* delivery_shape, confidence_threshold, playbook_preference */>, kb_hits: Vec<KbHit> }` and `pub fn select_pack(pack: &SkillPackStatus, rule: Option<&CommRule>, kb_hits: Vec<KbHit>) -> PackSelection`, applying today's caps (pinned 8,000; 12 × 3,000; 6 × 4,000; `SKILL_MD_MAX_CHARS`). `build_twin_prompt_section` becomes a renderer of `PackSelection`.

Test-first: yes — `twin_section_is_byte_identical_after_extraction`: snapshot today's `build_twin_prompt_section` JSON for a pack with SKILL.md, 7 context files, 13 playbooks, a pinned playbook with `sourceExcerpt` and a rule; write the expected JSON first from HEAD, then refactor. Existing engine tests (:5821) stay green.

- [ ] Capture the snapshot test at HEAD (passes), add `select_pack` test `selection_applies_todays_caps` (FAIL: symbol missing). Extract; both PASS. Commit.

### Task 6: Own-sent selection, CR-012 and examples

**Files:** Modify `workspace/plugin_m365.rs:62-151`, `workspace/repository.rs` (bounded query); create `workspace/voice/examples.rs`.

**Interfaces — Produces:** `pub fn own_sent(repo, filter: &SentFilter, since_ms: i64, limit: usize) -> Result<Vec<Record>>` — kind `message`, `isMine`, `at ≥ since`, newest first, SQL `LIMIT` (plan note: no full scan under the lock). `plugin_sent` keeps its projection over it. Teams match (CR-012): a 1:1 chat whose members hold `teamsId`. `pub fn examples_for(repo, person: Option<&Person>, window_ids: &HashSet<String>) -> Vec<Example>`: ≤ 4, 180 days, each ≤ 400 chars, none in the window, empty without a person.

Test-first: yes — `teams_id_matches_one_to_one_members_not_chat_id_substring` (CR-012, fails at HEAD), `own_sent_is_bounded_and_newest_first`, `examples_skip_window_and_cap_at_four_of_400`, `no_person_no_examples`, and give `a_year_of_messages_reads_fast` an explicit bound.

- [ ] Write tests; FAIL. Implement; PASS; `plugin_sent` tests unchanged. Commit.

### Task 7: Merge, per-layer budget and `<voice>`/`<facts>` rendering

**Files:** Create `workspace/voice/merge.rs`, `workspace/voice/render.rs`.

**Interfaces:**
- Consumes: `GatherResult` (Task 1), `PackSelection` (Task 5), `Vec<Example>` (Task 6), `Vec<Layer>` (Task 3), `PlaybookRef` (Task 4).
- Produces: `pub struct LayerCaps { style, person, person_about, playbooks, playbook_preview, rules, facts, examples, example }` with `LayerCaps::plugin()` (§4 table) and `LayerCaps::builtin()` (today's numbers); `pub fn merge(layers: Vec<LayerInput>, pinned: PlaybookRef) -> Merged` where `Merged { style, person, playbooks, rules, facts, never, examples, cut: Vec<(String /*layer*/, Vec<String> /*parts*/)>, offered: Offered }`; `pub struct Offered { pub playbooks: Vec<String> /* playbook ids: bare slug or <plugin>:<slug> */, pub facts: Vec<Citation> }` with `pub struct Citation { pub source: String, pub title: String }`, built by `merge` from the playbooks and facts that survive the budget; `pub fn render(m: &Merged) -> (String /*<voice>*/, Option<String> /*<facts>*/)`.

Rules: style from highest layer; person from highest that returned one; built-in context files kept as titled items whatever style wins; pinned built-in slug → only that playbook; rules/facts higher layers first, lower dropped first over budget; `never` union; plugin layers + examples jointly ≤ voice 9,000 / facts 2,500; no branch on layer kind — caps come from `LayerInput.caps`. Render: layers with `plugin` and `rank`, then `<examples>`; all text through `prompts::sanitize_text` and `<`/`>` escaped.

Test-first: yes — `style_and_person_from_highest_layer`, `lower_layer_rules_dropped_first` (AC6), `never_is_union`, `plugin_style_above_builtin_keeps_context_files`, `pinned_pack_slug_pins_only_builtin_playbook`, `plugin_budget_9000_2500_cut_at_line_end_with_ellipsis_and_recorded`, `builtin_layer_keeps_todays_sizes`, `answer_text_cannot_close_voice_or_facts` (Review Focus 1), `offered_lists_surviving_playbooks_and_fact_source_titles`.

- [ ] Write tests; FAIL. Implement; PASS. Commit.

### Task 8: Cleanup pass

**Files:** Create `workspace/voice/cleanup.rs`; validate.rs reads the same table for `never` entries.

**Interfaces — Produces:** `pub const NAMED_CHECKS: &[(&str, fn(&str) -> String)]` (`em-dash`, `greeting`, `sign-off`, `exclamation`); `pub fn cleanup(text: &str, channel: Channel, never: &[String]) -> Cleaned { text, original, cleaned: Vec<String>, flagged: Vec<String> }` — pure. Named checks optionally scoped `:mail`/`:teams`; literal phrases never rewritten, only flagged.

Test-first: yes — `scoped_check_rewrites_only_on_its_channel`, `phrase_only_flags`, `original_text_kept`, `mid_paragraph_greeting_word_untouched` (Review Focus 4), `validate_accepts_named_checks_from_the_table`.

- [ ] Write tests; FAIL. Implement; PASS. Commit.

### Task 9: Draft prompt rules and parsing

**Files:** Modify `workspace/prompts.rs:150-160,400-460,1074-1135,1264` and its tests (:2233-2270, :2489).

**Interfaces — Consumes:** `Offered` and `Citation` (Task 7), `parse_playbook_ref` (Task 4). **Produces:** `DRAFT_SYSTEM_MAIL`/`DRAFT_SYSTEM_TEAMS` carry the §4 model rules (replacing `DRAFT_SKILL_RULES` on manual drafts only; `TWIN_REPLY_SYSTEM`, `AUTOMATION_SYSTEM` unchanged); `DraftOptions.use_voice` with serde alias `useSkill`; `parse_voice_draft(structured, offered: &Offered) -> ParsedDraft` — citations `{source,title}` ≤ 6, each matching an `offered.facts` entry or an `offered.playbooks` id else dropped; `playbookUsed` via `parse_playbook_ref`, kept only if in `offered.playbooks`, bare slug for built-in, `<plugin>:<slug>` for plugin. Existing `parse_draft` stays for the Twin.

Test-first: yes — `use_skill_reads_as_use_voice`, `citations_are_source_title_capped_at_6_and_offered_only`, `builtin_playbook_used_stays_bare_slug`, `twin_and_automation_prompts_unchanged`; update wording assertions for the draft prompts.

- [ ] Write tests; FAIL. Implement; PASS. Commit.

### Task 10: Wire voice into `run_ai_draft`

**Files:** Modify `workspace/ai_jobs.rs:560-660,1101`, `workspace/org.rs:84` (drop allow), `workspace/reply_context/mod.rs:113` (drop allow); `ui/test/fixtures/contract/draft-ai*.json`.

**Interfaces — Consumes:** Tasks 1-9. Flow: `read_layers` (with `PluginCaller::reply_sources`) → if `use_voice` and any layer on: `tokio::join!(run_kb_presearch, gather_reply_context(ask, sources, Recipients::Chat { verdict: None }))` (plan note: concurrent) → `select_pack` → `examples_for` (if Examples on) → `merge` → `render` → input `voice`/`facts` (no `twin`, no `kbHits`) → one run, `folder: None` → `parse_voice_draft` → `cleanup` → store `options.citations`, `options.playbookUsed`, `options.original`, `riskFlags` (`never_phrase:<phrase>`), `provenance.voice { layers[{plugin,name,rank,parts,ms|skipped}], playbook, examples, facts, cut, cleaned, flagged }`. Caller filters nothing; gather is the only producer of skip rows. `ai_run` record gets no voice fields.

Test-first: yes — with `FakeRunner` + fake `PluginCaller`: `builtin_only_draft_matches_todays_skill_content` (AC1: SKILL.md, titled context files, pinned with `sourceExcerpt`, rule meta, kb hits inside `<voice>`/`<facts>`, same sizes), `unticked_use_voice_has_no_voice_facts_twin_or_kbhits` (AC11), `slow_failing_invalid_sources_skipped_by_deadline_draft_goes_ahead` (AC12), `kb_presearch_and_gather_run_concurrently` (slow fake for each; elapsed ≈ max), `private_source_never_asked_on_draft` (AC5), `unreadable_layer_list_drafts_with_defaults`, `provenance_voice_shape`, `ai_run_ledger_has_no_voice_text` (AC10), `run_stays_folder_none`.

- [ ] Write tests; FAIL. Implement; PASS. Regenerate contract fixtures; `cargo clippy` clean with allows removed. Commit.

### Task 11: Settings › Replies › Your voice

**Files:** Create `ui/workspace/settings-voice.js`, `ui/test/settings-voice.test.mjs`; modify `ui/workspace/view-settings.js:17` (`SETTINGS_TABS` gains `replies`), `ui/workspace/store.js` (ops via `mutate`), banner entry point in the inbox/settings view.

Behaviour: rows top to bottom; drag reorders built-in and plugin rows only; toggles; Connect defaults toggle disabled; private rows show **Use for** (organisation default / everyone) and "Not used in drafts yet: private sources wait for a recipient check"; banner until the tab is opened (`voice_layers_set` with `seen`). Names rendered as text (`textContent`), never markup.

Test-first: yes — `renders_layers_in_order_with_fixed_bottom_rows`, `reorder_sends_mutate_with_new_order`, `defaults_toggle_disabled`, `private_row_shows_use_for_and_note`, `banner_clears_on_open`, `plugin_names_render_as_text`.

- [ ] Write tests against the `voice_layers` contract fixture; FAIL. Implement; PASS. Commit.

### Task 12: Composer — Use my voice, Voice line, citations, Show original

**Files:** Modify `ui/workspace/view-inbox.js:511,562-597`, `ui/workspace/draft-state.js:32-70,183`; test `ui/test/ai-draft.test.mjs`.

Behaviour: checkbox label **Use my voice**, request field `useVoice`, remembered `useSkill` read as alias; shown when any layer is on (from `voice_layers`, not `draftSkillReady`). Provenance row "Voice: …" with Context ▾ listing layers (rank, parts/ms or skipped reason), playbook, examples, facts, cut, cleaned, flagged; **Show original** shows `options.original`. `never_phrase` risk flag shows "Contains a phrase you never use: <phrase>". Citation chips accept strings and `{source,title}`.

Test-first: yes — `use_voice_label_and_alias`, `checkbox_hidden_when_no_layer_on`, `voice_line_and_context_list`, `show_original_toggles_text`, `phrase_flag_line`, `chips_render_both_citation_shapes` (Review Focus 5).

- [ ] Write tests on the regenerated `draft-ai*.json` fixtures; FAIL. Implement; PASS. Commit.

---

## Negative-constraint pass

| Constraint (spec) | Honoured by | Violated by none because |
|---|---|---|
| Twin, automation, playbook picker unchanged (Non-goals) | Task 5 byte-identical test; Task 9 `twin_and_automation_prompts_unchanged` | Task 10 touches only `run_ai_draft` |
| Private source never asked in 2a, whatever Use for | Task 1 gather bar; Task 10 test | Caller never filters (Task 10) |
| Caller filters nothing; gather sole producer of skip rows | Task 1, Task 10 | — |
| No extra Claude run, no tools on drafts (`folder: None`) | Task 10 `run_stays_folder_none` | — |
| No stored rule migrates | Task 4 parses at read time | No task writes comm rules |
| Learner unchanged | none touches `twin/digest.rs` voice learner | — |
| `Recipients` dead_code allow stays | Task 10 removes only gather/org_for allows | — |
| Connect defaults cannot be turned off | Task 3, Task 11 | — |
| Built-in layer not through `validate_answer`, no never-list | Tasks 5, 7 | — |
| Phrases never rewritten | Task 8 | — |
| CR-009 text grant not cached | Task 2 keeps per-ask read | — |
| `ai_run` keeps no voice/fact text | Task 10 test | — |
| No tokens/secrets in snapshot; no workspace-next code; never name the other app | Global Constraints; Task 3 response shape | — |
