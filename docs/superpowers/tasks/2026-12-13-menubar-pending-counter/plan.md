# Menubar Pending Counter Implementation Plan

> **For agentic workers:** Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show the active workspace's Inbox "needs you" count as text beside the menu bar tray icon, counted natively, through a list of counter sources summed into one total.

**Architecture:** A new native module `src-tauri/src/workspace/menu_bar.rs` holds the `Settings.menuBar` switches, the source list with its total, and the display rules. The Inbox count is a Rust port of `attentionMessages` in `inbox.rs`, which a shared fixture keeps equal to the JS version. `Core::emit("workspace:changed")` sets a dirty flag. The background loop then recounts when that flag is set, and every 30 ticks. The tray (built with an id) is updated only when its text changes.

**Tech Stack:** Rust (Tauri 2.12 tray API), vanilla JS views, `node:test`, `cargo test`.

**Spec:** `docs/superpowers/tasks/2026-12-13-menubar-pending-counter/spec.md` (story `story.md` AC1–AC12)

## Global Constraints

- Commit per task, following the repository's existing convention (`.ai-run/guides/standards/git-workflow.md`). Before each commit, run the project's banned-word check; it must print nothing.
- Inbox source id `"inbox"`, label `"Inbox: needs you"`. Tooltip `"{N} need you"` (exact N). Default tooltip `"CodeMie Connect"`. Title `"99+"` above 99.
- The window sends no count. Add no Tauri command and no `workspace_request` operation for counts. Leave `backgroundThrottling` / `tauri.conf.json` unchanged. Leave the 300 s hidden sync floor (`sync_interval_with_autopilot`) unchanged.
- Leave `attentionMessages`, the tray menu items, the icon image, the Dock and plugin code unchanged.
- UI writes go through the store's `mutate('settings_update', …)`.

## Review Focus

- A stored `Settings` JSON from before this change, with no `menuBar`, must decode with `show = true` and `off = []`. Pinned in Task 1.
- An empty `conversationId` on a chat message falls back to `source`, as JS `||` does. Pinned in Task 2's fixture.
- With no active connection, or no visible account, the Inbox count is unknown, not 0. The tray then shows nothing. Pinned in Task 4.
- A source id in `off` that is not registered must not break the total. Pinned in Task 3.
- A burst of recounts with the same text must not call `set_title` again. Pinned in Task 3 through `Display` equality, which Task 4 relies on.

---

### Task 1: `Settings.menuBar` switches

**Files:** Create `src-tauri/src/workspace/menu_bar.rs` (declare `pub mod menu_bar;` in `workspace/mod.rs:11-29`). Modify `workspace/models.rs:231-289` (`Settings` field and `Default`) and `workspace/mod.rs:1605-1611` (`update_settings`). Regenerate `ui/test/fixtures/contract/*.json`.

**Interfaces — Produces:**
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MenuBarSettings { pub show: bool, pub off: Vec<String> } // Default: show true, off []
impl MenuBarSettings { pub fn apply(&mut self, data: &Value) -> Result<()>; pub fn is_on(&self, id: &str) -> bool }
```
Add `pub menu_bar: MenuBarSettings` to `Settings`. It serializes as `menuBar`.

Test-first: yes. The failing tests: `settings_update {menuBar:{off:["inbox"]}}` persists across a fresh `Repo::settings()` read; `{menuBar:{show:false}}` persists; a stored Settings JSON without `menuBar` decodes to `show == true, off == []`; `{menuBar:{show:"x"}}` returns a `validation` error and leaves the settings unchanged.

- [ ] Write the four tests in `menu_bar.rs` `#[cfg(test)] mod tests`, using `test_core` the way the existing `update_settings` tests do. Run `cd src-tauri && cargo test menu_bar`. They should fail to compile.
- [ ] Implement the struct and `apply`. `show` must be a bool when present. `off` must be an array of strings when present, and replaces the old list. Anything else gives `WorkspaceError::new("validation", …)`. In `update_settings`, apply `data.get("menuBar")` right after the meetings branch (line 1609), so that a refused value aborts the whole update.
- [ ] Run `cargo test menu_bar` and expect a pass. Then run `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` and stage the changed JSON.

### Task 2: Native port of `attentionMessages`, held equal by a shared fixture

**Files:** Modify `src-tauri/src/workspace/inbox.rs` (new fn and its tests). Create `ui/test/fixtures/attention-parity.json` and `ui/test/attention-parity.test.mjs`.

**Interfaces — Produces:** `pub fn attention_count(messages: &[Record], now: i64) -> u32` in `inbox.rs`. It takes records that are already projected (with `data.lane` set).

Rules, mirroring `ui/workspace/selectors.js:18-67`:
- A message is visible when `kind == "message"`, it is not `deleted`, its `lifecycle != "archived"`, and it does not have `snoozedUntil > now`.
- The key of a chat (`channel == "chat"`) is `"chat:" + (conversationId if non-empty, else source)`. Any other message's key is its `id`.
- Critical keys are the distinct keys of visible messages with `lane == "critical"` and no `acknowledgedAt`.
- Reply keys are the distinct keys of `lane == "reply"` messages whose key is not a critical key.
- The result is the number of critical keys plus the number of reply keys. Order does not matter.

Fixture shape: `{ "records": [<snapshot record>…], "expected": <n> }`. It must cover:
- unacknowledged critical
- acknowledged critical
- reply
- `snoozedUntil: 4102444800` (still snoozed)
- `snoozedUntil: 1` (snooze ended)
- archived
- deleted
- one chat with 3 reply messages
- one chat with a critical and a reply message
- a chat with `conversationId: ""`
- `fyi` / `waiting` lanes

Test-first: yes. The failing test: the node test asserts `attentionMessages({records}).length === expected`. The cargo test `attention_count_matches_the_shared_fixture` reads the same file with `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/test/fixtures/attention-parity.json"))` and asserts `attention_count(&records, now()) == expected`. Also `a_snooze_ending_counts_again`: the same message gives 0 at `now < snoozedUntil` and 1 at `now > snoozedUntil`.

- [ ] Write the fixture and both tests. Run `node --test ui/test/attention-parity.test.mjs`. It should pass, which confirms the fixture against the JS rule. Run `cargo test attention_count`. It should fail, because the fn is missing.
- [ ] Implement `attention_count`. Run both again and expect a pass.

### Task 3: Source list, total and display rules

**Files:** Modify `src-tauri/src/workspace/menu_bar.rs`.

**Interfaces — Produces:**
```rust
#[derive(Debug, Clone, Copy, PartialEq)] pub enum Count { Unknown, Known(u32) }
pub struct Sources { /* Vec<(id, label, Count)>, registration order */ }
impl Sources {
    pub fn register(&mut self, id: &str, label: &str);   // starts Unknown; re-register is a no-op
    pub fn report(&mut self, id: &str, count: Count);     // unregistered id: ignored
    pub fn total(&self, s: &MenuBarSettings) -> u32;     // sum of Known where s.is_on(id); Unknown adds 0
}
#[derive(Debug, Clone, PartialEq)] pub struct Display { pub title: Option<String>, pub tooltip: String }
pub fn display(total: u32, s: &MenuBarSettings) -> Display;
pub const INBOX: &str = "inbox";
```
`display` gives `title: Some(n or "99+")` and `tooltip: "{total} need you"` only when `s.show && total >= 1`. In every other case it gives `title: None` and `tooltip: "CodeMie Connect"`.

Test-first: yes. The failing tests:
- AC11: inbox 3 + a test source 2 gives 5. With the test source in `off` it gives 3.
- AC10: an Unknown inbox gives total 0, `title == None`.
- AC3: total 0 gives no title and the default tooltip.
- AC13: 142 gives `"99+"` and `"142 need you"`. 99 gives `"99"`.
- AC12: `show: false` with total 5 gives no title.
- AC9: every source off gives no title.
- `off: ["ghost"]` leaves the total unchanged.
- Two `display` calls with equal inputs give equal `Display`.

- [ ] Write the tests. Run `cargo test menu_bar` and expect a compile failure.
- [ ] Implement. Run it again and expect a pass.

### Task 4: Native recount and tray wiring

**Files:** Modify `src-tauri/src/workspace/mod.rs`:
- `Core` fields and constructor: add `menu_bar: Mutex<Sources>` (with `INBOX` registered at construction, so it starts Unknown), `menu_bar_dirty: AtomicBool` (initially `true`) and `menu_bar_shown: Mutex<Option<Display>>`.
- `emit`, at `:599-603`.
- `background_round`, at `:645-729`.
- `setup_tray`, at `:2728-2777`.

Modify `menu_bar.rs` too. Its `impl Core` block holds the recount and render.

**Interfaces:**
- Consumes `attention_count` (Task 2), `Sources`/`display`/`MenuBarSettings` (Tasks 1, 3).
- Produces `pub const TRAY_ID: &str = "main"`.
- Produces `impl Core { pub(crate) fn recount_menu_bar(&self) -> Result<()>; fn render_menu_bar(&self) }`.

`recount_menu_bar` steps:
1. Take `scope = r.snapshot_scope()?` (see `repository.rs:722`).
2. If `scope.visible` is `None`, report `Count::Unknown`.
3. Otherwise read records the way `refresh_incidents` does at `mod.rs:2216-2227`: the full branch only, meaning `provider_records(&c.id, "message")`, plus `workspace_decisions`, plus the chat-lanes catalog, then `inbox::load_inputs`. Do not use `project_all` or the snapshot.
4. Drop the repo guard.
5. Run `inbox::project_in_memory(&scope.active, &c, …)` and keep the records where `record_selected(m, &scope.active) && source_permitted(m, &c)`.
6. Report `Known(attention_count(…, now()))`.
7. Call `render_menu_bar`.

Time `recount_menu_bar` with `std::time::Instant`. Log `eprintln!("menu bar: recount took {} ms over {} messages", …)` once for the first recount after launch, and again for any recount that takes over 250 ms. This keeps the 30-tick recount from filling the log.

`render_menu_bar` steps:
1. Read `settings().menu_bar`.
2. Compute `display(total, …)`.
3. If the result equals `menu_bar_shown`, return.
4. Otherwise call `app.tray_by_id(TRAY_ID)` and then `set_title(d.title)` and `set_tooltip(Some(d.tooltip))`, and store the result.
5. When `self.app` is None (tests), only store the result.

Wiring:
- In `emit`, `if event == "workspace:changed" { menu_bar_dirty.store(true) }`.
- In `background_round`, after the sync block (`:719-722`): `if self.menu_bar_dirty.swap(false, SeqCst) || ticks.is_multiple_of(30) { if let Err(e) = self.recount_menu_bar() { eprintln!("menu bar: recount failed: {}", e.message) } }`.
- The settings switches reach the tray through the emit at `:1602`.
- `setup_tray`: change `TrayIconBuilder::new()` to `TrayIconBuilder::with_id(TRAY_ID)`. Change nothing else.

The tray checks for AC6, AC3 and AC1 happen in the flow's feature-verification stage, as a real-app run, and are not a step here. That run covers: Background on, the window hidden for at least 15 minutes, a newly arrived item, a snooze ending, the title cleared at 0, and the tooltip.

Test-first: yes. The failing tests are in `menu_bar.rs`, using `test_core` and seeding messages the way `hidden_workspaces_schedules_and_incidents_pause` (`mod.rs:3440`) does:
- `recount_counts_the_active_workspace_inbox`: 2 reply messages, one of them a chat, plus 1 critical. After `recount_menu_bar()`, the inbox count is `Known(3)` and `menu_bar_shown` is `title "3"`, tooltip `"3 need you"`.
- `recount_without_an_account_is_unknown`: no active connection gives `Count::Unknown` and `title None`.
- `emit_changed_marks_the_menu_bar_dirty`.

- [ ] Write the tests. Run `cargo test menu_bar` and expect a failure.
- [ ] Implement the fields, `emit`, the round hook, recount (with its timing log), render and `with_id`. Run `cargo test menu_bar` and expect a pass. Then run `cargo test` for the whole crate (the `Core` constructor changed), and expect a pass.
- [ ] Time the recount on the largest local data set:
  1. Run `cd src-tauri && cargo tauri dev`, using the existing data folder.
  2. Wait for the first `menu bar: recount took … ms over … messages` line.
  3. Record the ms and the message count in the task's implementation report.
  4. Compare the ms with the 1.2–1.4 s full-snapshot projection (architecture guide R1b). If the recount is above 250 ms, flag it in the report. Do not change the design.

### Task 5: Settings › General menu bar section

**Files:**
- Modify `ui/workspace/view-settings.js:156-169`. Add the rows after the "Keep running in the menu bar" row at `:165`.
- Modify `ui/workspace/app.js:2262`. Add a case beside `setting-toggle`.
- Add tests in `ui/test/settings-menu.test.mjs`.

The section has these rows:
- `Show count in ${MENU_BAR}`, with `toggle({action:'menu-bar-toggle', checked: menuBar.show !== false, attrs:{'data-key':'show', 'aria-label':…}})`.
- A hardcoded source row, `Inbox: needs you`, with `data-key: 'source', data-source: 'inbox'`, checked when `!(menuBar.off || []).includes('inbox')`.

Read `s.settings.menuBar || {}`, so that old snapshots render as on.

`app.js` case `'menu-bar-toggle'`:
- For `show`, call `mutate('settings_update', { menuBar: { show: el.checked } })`.
- For `source`, compute `off` from the current `snapshot.settings.menuBar.off` with the id added or removed, then call `mutate('settings_update', { menuBar: { off } })`.
- In both branches, revert `el.checked` on error, the way `setting-toggle` does.

Test-first: yes. The failing tests render `settings(...)` on the General tab and check that:
- "Show count in" comes before "Inbox: needs you".
- Both toggles are checked when `menuBar` is absent.
- The Inbox toggle is unchecked with `off: ['inbox']`.

- [ ] Write the tests. Run `node --test ui/test/settings-menu.test.mjs` and expect a failure.
- [ ] Implement the view rows and the `app.js` case. Run the tests again and expect a pass.

## Negative-constraint pass

- **The window sends no count.** No task adds a command or an operation for it. Tasks 2 and 4 count natively.
- **Background throttling is left as it is.** No task touches `tauri.conf.json`.
- **No change to the sync floor or to Microsoft 365 rounds.** Task 4 only reads in the existing loop.
- **NG1, no plugin counters.** Nothing touches plugin code. Task 3 provides `register` only.
- **NG2, no Dock badge.** Task 4 updates the tray only.
- **NG3, no icon drawing.** Task 4 sets title and tooltip only. The icon code is unchanged.
- **NG4, no per-source numbers.** Task 3 produces a single total.
- **NG5, Inbox rule unchanged.** `attentionMessages` is not edited, and Task 2 is a port.
- **NG6, tray menu unchanged.** Task 4 changes only `with_id`.
- **Source rows are not rendered from the registered list, and there is no remove.** Task 5's row is hardcoded, and Task 3 has no `remove`.
- **No "0" or empty title at zero.** Task 3's `display` returns `None`.
