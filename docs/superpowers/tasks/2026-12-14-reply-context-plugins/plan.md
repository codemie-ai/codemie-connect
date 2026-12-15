# Reply-context plugins, slice 1 (core role) Implementation Plan

> **For agentic workers:** Use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Plugins can declare the reply-context role, users can withdraw `text` per key, and core can ask sources in parallel within 3.5 s, keeping private sources from external recipients. No draft uses it yet.
**Architecture:** Plugin side (manifest, sheet, consent, `ctx.replyContext` service, one-source ask behind `PluginCaller`); workspace side (answer validator, organisation cache, catalog verdicts, pure `is_internal`, gather fan-out).
**Tech Stack:** Rust (tokio, serde_json), QuickJS prelude, vanilla JS UI, `cargo test`, `node:test`.
**Spec:** `docs/superpowers/tasks/2026-12-14-reply-context-plugins/spec.md` (all copy, caps and rules are there verbatim; do not re-derive).

## Global Constraints
- Paths are relative to `src-tauri/src/` unless they start with `ui/`. Raw `cargo` runs from `src-tauri/`.
- Commit per task using the repository's existing convention.
- No draft prompt, draft input, Twin or automation path changes (AC11). No new Tauri command.
- No change to pack folder discovery or `save_playbook`. `reply_context_provider` stays an unknown requirement.
- Regenerate contract fixtures (`UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`) for every changed native shape, in the task that changes it.
- The word "the other app" appears in no added or changed tracked file (case-insensitive).

## Review Focus
- Turning the plugin off then on, or updating it, with `text` withdrawn: `text` stays off (Task 3 test).
- A gather entered while a reload is pending must not wait `LOAD_WAIT` (Task 12 test).
- Chat with an empty member list, or summary from before the change, is external (Task 11 test).
- Account switch: a cached organisation of connection A never judges connection B (Task 9 test).
- A second `provide` without `playbooks` clears the old JS function (Task 5 test).

---

### Task 1: `reply_context` feature and `provides`
**Files:** Modify `plugins/manifest.rs` (`FEATURES` :21, `Manifest`/`Raw` :135/:160, `check_compat` :619; tests near :846-910).
**Interfaces:** Produces `Manifest.provides: Vec<String>`.
Test-first: yes — `provides_reply_context_needs_requires_and_uses` fails: manifest with `provides:["reply-context"]` and no `requires`/`uses.replyContext` is accepted today.
- [ ] Tests: refuse without `requires:["reply_context"]`; refuse without `uses.replyContext`; accept with both; refuse `"Bad_Role"` and 9 entries; `requires:["reply_context_provider"]` still `Lacking`.
- [ ] Add `"reply_context"` to `FEATURES`; `Raw.provides` (serde default); validate `[a-z-]`, ≤8; compat error when `reply-context` lacks the pair. `provides` is never a gate elsewhere.

### Task 2: Permission sheet lines
**Files:** Modify `plugins/capabilities.rs` (`CATALOG` :35, `sheet` :195-219, `describe`).
**Interfaces:** Produces sheet keys `replyContext`, `replyContext.text`, `replyContext.sent`.
Test-first: yes — `reply_context_sheet_has_three_lines` fails with `UnknownKey("replyContext")`.
- [ ] Test asserts the three `SheetLine` keys and the spec §"Permission sheet" copy exactly; sub-lines appear only when `uses.replyContext.text`/`.sent` is truthy.
- [ ] Add the `CATALOG` entry; `sheet` emits sub-keys for `replyContext` only.

### Task 3: Per-key consent (`withdrawn`, `set_grant`)
**Files:** Modify `plugins/registry.rs:209` (`Installed`), `plugins/install.rs` (:358-379, :500-510, :564-575, :637-682), `plugins/services/mod.rs:160-185` (`Granted::of`), `plugins/commands.rs` (op table :15, dispatch ~:597, `changes` :141); fixture via `plugins/testkit.rs`.
**Interfaces:** Produces `Installed.withdrawn: Vec<String>` (serde default); `install::set_grant(id, key, on, agreed: Option<Vec<String>>, sheet_hash: Option<String>) -> Result<Outcome>` returning `NeedsConsent{lines,sheet,sheetHash}` like `enable`; `Granted::of` strips withdrawn sub-flags from `uses`.
Test-first: yes — `withdrawn_text_survives_enable_and_update` fails: no `withdrawn` field.
- [ ] Tests: off → `Granted` lacks `uses.replyContext.text`; enable and update with full agreement keep it off; `new_lines` treats withdrawn as agreed; on → `NeedsConsent` with one line, then with agreement removes it; other keys refused.
- [ ] Implement; add `set_grant` to `changes`; regenerate `plugins-*` fixtures (op + `withdrawn`).

### Task 4: Card switch for `text`
**Files:** Modify `ui/workspace/settings-plugins.js` (`installedDetail` :294, `setEnabled` :523 pattern); Test `ui/test/settings-plugins.test.mjs`.
**Interfaces:** Consumes `set_grant` (Task 3).
Test-first: yes — `text switch sends set_grant and retries with consent` fails: no switch rendered.
- [ ] Render "Reads the message you're replying to" switch only when the plugin's sheet has `replyContext.text`; checked unless in `withdrawn`; reuse the needs-consent dialog and `afterChange`.

### Task 5: `ctx.replyContext.provide` registry
**Files:** Create `plugins/services/reply_context.rs`; modify `plugins/services/mod.rs` (dispatch :416-489, `forget` :353), `plugins/host/prelude.js` (pattern at :308-311).
**Interfaces:** Produces `Services::reply_sources(plugin) -> Vec<SourceDecl{id,name,private}>` and `Services::reply_plugins() -> Vec<String>`.
Test-first: yes — `provide_rejects_without_agreed_uses` fails: no `replyContext` service.
- [ ] Tests (AC4): 9 sources, bad id, duplicate id, missing `contribute`, no agreed `uses.replyContext` each error and keep prior registration; valid second call replaces; omitted `sources` → one source named after the plugin; `forget` empties it. JS test: JS provider map replaced only after Rust accepts, so a call without `playbooks` clears it.
- [ ] Gate like `deliver.rs:37-47`.

### Task 6: `ctx.replyContext.sent`
**Files:** Modify `workspace/plugin_m365.rs` (Core method on `plugin_connection` :37 and `plugin_messages` :48); `reply_context.rs` delegates after checking the `sent` grant.
**Interfaces:** Produces `Core::plugin_sent(filter: Value) -> Result<Value>` → `{messages:[{channel,at,text,subject,to,chatType}]}`.
Test-first: yes — `sent_returns_only_mine_newest_first` fails: method missing.
- [ ] Tests (AC5): only `isMine`; `channel`/`days` (1-180, default 90)/`limit` (1-200, default 100)/`person`/`chatId` filters; text sanitized, cut at 2,000; `to` has no addresses; refused without grant; "Microsoft 365 isn't connected" when signed out. Never calls Graph.
- [ ] Record ms for `days:180, limit:200` on a year-sized fake store in the test output.

### Task 7: Answer and `playbooks()` validation
**Files:** Create `workspace/reply_context/{mod,validate}.rs`.
**Interfaces:** Produces `const CAPS: &[(&str, usize)]` (one table, read by validator and tests); `validate_answer(Value) -> Result<Answer, Invalid>`; `validate_playbooks(Value) -> Vec<PlaybookItem>` (≤50). `PlaybookItem{slug,name,audience,language,delivery,confidence_threshold}`. `playbooks()` results are never cached: no static, field or store holds them; every caller gets a fresh call.
Test-first: yes — `caps_every_limit_from_table` fails: module missing.
- [ ] Tests (AC7, AC10) iterate `CAPS`: cut at a line end, extra items dropped, unknown fields dropped, `never` phrases ≤80 or named checks with optional `:mail`/`:teams`, malformed → `Invalid`.

### Task 8: One-source ask with deadline
**Files:** Modify `plugins/manager.rs`, `plugins/host/mod.rs` (:321-405 claim), `workspace/plugin_data.rs:30` (`PluginCaller`).
**Interfaces:** Consumes `validate_playbooks`/`PlaybookItem` (Task 7) and the JS `playbooks` registered by Task 5. Produces `PluginCaller::ask_reply_source(plugin, source_id, ask: Value, deadline: Instant) -> BoxFuture<Result<Value, AskError{Timeout,Error,NotLoaded}>>`; strips `ask.text` unless the current installed record grants it. Produces `PluginCaller::list_playbooks(plugin, deadline: Instant) -> BoxFuture<Result<Vec<PlaybookItem>, AskError>>`: calls the plugin's registered `playbooks` under the same deadline/claim rules, passes the result through `validate_playbooks`, caches nothing; a plugin without `playbooks` returns an empty list.
Test-first: yes — `expired_queued_call_never_starts` fails: no method.
- [ ] Tests: no `LOAD_WAIT`; queued call claimed at deadline never runs; started call left to the host limit; `text` stripped right after `set_grant` off (AC3, AC8).
- [ ] Test `list_playbooks_validates_and_never_caches` (AC10): a fake plugin returning 60 items, one malformed, yields ≤50 valid items; a second call after the plugin changes its answer returns the new list (proves no cache).

### Task 9: Organisation data per connection
**Files:** Create `workspace/org.rs`; modify `workspace/graph.rs` (sign-in, start, connection change hooks).
**Interfaces:** Produces `Org{tenant_id, verified_domains, consumer: bool}`; `Core::org_for(conn_id) -> Option<Org>` (cache read, never awaits Graph).
Test-first: yes — `org_cache_is_keyed_by_connection` fails: module missing.
- [ ] `GET /organization` off the gather path at the three moments, retried on failure; tests for pending → `None`, switch → no cross-use.

### Task 10: Catalog verdict fields
**Files:** Modify `workspace/graph.rs` (`refresh_chat_members` :930, `slim_chat` :2222, `merge_chats` :2248, channels catalog :1327-1331; extend test near :2502).
**Interfaces:** Produces chat `memberVerdict{tenants,missingTenant,judged,graphCount,at,v:1}` and team `tenantId` in the channels catalog.
Test-first: yes — `merge_chats_keeps_member_verdict` fails: field dropped.
- [ ] Compute summary from every member returned; copy in `slim_chat` and both `merge_chats` branches; regenerate catalog fixtures.

### Task 11: `is_internal`
**Files:** Create `workspace/reply_context/internal.rs`.
**Interfaces:** Produces `is_internal(org: Option<&Org>, r: &Recipients) -> Verdict{Internal, External, OrgUnknown}` where `Recipients = Mail{domains, own_domain} | Chat{verdict: Option<Value>} | Channel{team_tenant: Option<String>, membership_type, member_of_only: bool}`.
Test-first: yes — every AC9 case as one test row fails: function missing.
- [ ] Pure; fails closed per spec §4.

### Task 12: Gather
**Files:** Modify `workspace/reply_context/mod.rs`.
**Interfaces:** Consumes Tasks 7, 8, 9, 11. Produces `Core::gather_reply_context(ask: Value, sources: Vec<SourceUse{plugin, source, private, use_for}>, recipients: Recipients) -> GatherResult{answers, sources:[{id, status: Answered{ms}|Skipped(reason)}]}`.
Test-first: yes — `gather_returns_within_3500ms_with_hung_plugin` fails: function missing.
- [ ] Tests (AC6, AC8, AC9 tail): 3 s per source, 3.5 s total from entry, three timing cases; one failure does not fail the gather; no ask contains another answer; private source skipped with `external recipient`/`organisation unknown` unless `use_for` is everyone.
