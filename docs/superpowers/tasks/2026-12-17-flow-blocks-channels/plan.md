# Channel blocks Implementation Plan

> **For agentic workers:** Use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Inbox replies to channel posts land in the channel thread; workflows watch channels by name rule through one selector; workflows read chosen chats and channels in full over a period, with Connect-written cut lines.

**Architecture:** One `ChannelSelector` in `automations/rules.rs` owns which channels a trigger covers (run-time match, watched set, needs-catalog). `graph.rs` resolves the watched set through it and refreshes the catalog ahead of that. `automations/chats.rs` becomes the one conversation reader for chats and `channel:<team>:<channel>` ids, with one new Graph channel fetcher.

**Tech Stack:** Rust (Tauri, tokio, serde), vanilla JS (`node --test`), browser fake.

**Spec:** `docs/superpowers/tasks/2026-12-17-flow-blocks-channels/spec.md` (read it with this plan).

Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`. Raw `cargo` runs from `src-tauri/`. Commit per task using the repository's existing convention.

## Global Constraints

- Tests use Graph endpoint fakes, `FakeRunner` and the browser fake; nothing sends real mail or Teams messages; `live_*` tests are not run.
- New fields are additive with `skip_serializing_if` empty so older records stay byte-stable; regenerate contract fixtures (`UPDATE_CONTRACT_FIXTURES=1`) and commit the JSON in the task that changes a shape.
- Validation sentences name the field (`invalid_at`, `rules.rs:499`); builder schema keys must equal record keys (`describe.rs:1119`).
- Limits: 20 chosen conversations; `chatsDays` 1–7; 300 messages per conversation; 40 Microsoft calls per channel; 120 s per whole read; 60,000 prompt characters shared; 8 pictures per run; 20 channels added per account by rules, plain names and team-only entries; catalog max age 1800 s; name-rule text 1–100 chars.
- No regex/wildcards, no "any team" name rule, no name rules for Communication Rules targets or the Read item, no change to the sync cache limits (`graph.rs:35`).

## Review Focus

- A trigger with only name rules must not fire on other watched channels (empty `channels` must not mean "all" when patterns exist).
- A refresh where one team's channel list fails (503) must keep that team's catalog entries and watched channels.
- A saved plain name like "General" in several teams must not be watched anywhere unless unique or inside the trigger's picked teams.
- A read cut by the character budget must not mark dropped lines as covered silently; the cut line names the oldest line shown.
- A tenant that later grants channel consent must clear the stored refusal on the next successful listing, so the editor stops removing picks.

---

### Task 1: Inbox replies to channel posts as `channel_reply`

**Files:**
- Modify: `ui/workspace/twin-model.js:211-234` (export `isChannelPost(message)` returning `surface(message).isChannel`)
- Modify: `ui/workspace/app.js:2877`
- Modify: `ui/test/browser/workspace-e2e.mjs:476`
- Test: `ui/test/twin-model.test.mjs`

Test-first: yes — `isChannelPost` is true for a message with `source: 'channel:t1:c1:r1'` and for `data.chatKind: 'team_channel'`, false for a group chat and for mail.

- [ ] Write the failing test; run `node --test ui/test/twin-model.test.mjs` (FAIL: not exported).
- [ ] Export `isChannelPost`; in `prepareReply` choose `mail ? 'mail_reply' : isChannelPost(m) ? 'channel_reply' : 'chat_reply'`. Teach the browser fake `channel_reply` and the `channel_send` permission so a missing permission returns the `actions.rs:568-575` error.
- [ ] Re-run; PASS.

### Task 2: `ChannelSelector` and `trigger.channelPatterns`

**Files:**
- Modify: `automations/rules.rs:68-232` (Trigger/RawTrigger field), `rules.rs:1361-1407` (replace `channel_matches`), validation near `rules.rs:1035`
- Modify: `automations/describe.rs` (schema key)
- Modify: `ui/test/fixtures/contract/automation*.json`, `ui/test/fixtures/contract/automation-describe.json`
- Test: `automations/rules.rs` tests

**Interfaces (produces):**
```rust
pub enum PatternMatch { StartsWith, EndsWith, Contains, Is }   // serde snake_case
pub struct ChannelPattern { pub teams: Vec<String>, #[serde(rename="match")] pub kind: PatternMatch, pub text: String }
pub struct CatalogChannel { pub team_id: String, pub channel_id: String, pub name: String }
pub struct ChannelSelector<'a> { /* channels, patterns */ }
impl ChannelSelector<'_> {
  pub fn from_trigger(t: &Trigger) -> ChannelSelector<'_>;
  pub fn covers(&self, team: &str, channel: &str, name: &str) -> bool;
  pub fn needs_catalog(&self) -> bool;          // any pattern, plain name, or team-only entry
  pub fn resolve(&self, catalog: &[CatalogChannel]) -> Vec<(String, String)>;
}
```

Test-first: yes — `only_name_rules_never_cover_other_channels`: patterns `[{teams:["T"], ends_with, "support"}]`, empty channels → `covers("T","c1","Acme Support")` true, `covers("T","c2","General")` false, `covers("U","c3","x-support")` false; `empty_selector_covers_everything`; `plain_name_resolves_only_when_unique_or_in_picked_teams` ("General" in T and U, no picks → none; with pick `T:c9` → T's General only); validation rejects empty `teams`, text of 0 or 101 chars, naming `trigger.channelPatterns[0].text`.

- [ ] Write failing tests; `cargo test --lib automations::rules` (FAIL).
- [ ] Implement; comparisons ignore case; team-only entry (`T` with no `:`) covers every channel of T; `message_matches` calls `covers` with `MessageIn` team/channel/name.
- [ ] Add the describe key; regenerate fixtures; `cargo test --lib automations` PASS.

### Task 3: Watched set resolved through the selector, capped at 20

**Files:**
- Modify: `graph.rs:2083-2134`
- Test: `graph.rs` tests

**Interfaces:** Consumes Task 2. Produces `pub struct Watched { pub pairs: Vec<(String,String)>, pub needs_catalog: bool, pub over_cap: Vec<(String,String)> }`; `watched_channels_for_connection(repo, cid) -> Result<Watched>`; `const MAX_RULE_CHANNELS: usize = 20`.

Test-first: yes — automations deserialise through the typed `Automation`; with a catalog of 25 channels ending "support", exact pick `T:c1` plus a rule: `pairs` holds the pick plus the first 20 rule matches with no duplicates, `over_cap` holds the remaining 4 (pick not counted); comm-rule targets unchanged; a rule-only automation and no catalog gives `needs_catalog: true`, empty pairs.

- [ ] Write failing test; implement (exact picks first, then rule/plain/team-only additions in catalog order until the cap); update the caller at `graph.rs:823`. Remove the raw-JSON trigger parsing. PASS.

### Task 4: Catalog refresh by age, per-team merge, new-match notification

**Files:**
- Modify: `graph.rs:35-44` (add `CHANNEL_CATALOG_MAX_AGE: i64 = 1800`), `graph.rs:822-838`, `graph.rs:1242-1378`
- Test: `graph.rs` tests

Test-first: yes — (a) `needs_catalog` with empty watched set and missing catalog → discovery runs and the matching channel is synced in the same round; (b) catalog aged 1801 s refreshes, 1799 s does not; no automation needing it → no refresh; (c) team U returns 503 on refresh → U's earlier entries stay, its matched channel stays watched; (d) a refresh that adds `T:c7` to a rule's matches enqueues exactly one `notification` job naming the channel label and the flow name; a second identical refresh enqueues none.

- [ ] Write failing tests.
- [ ] Before the `!watched.is_empty()` guard, if `needs_catalog` and the catalog is missing or `updated_at` older than max age, call `discover_channels_when_due`, then re-run `watched_channels_for_connection` after the refresh so new matches sync in this round. In `discover_teams_channels`, merge per team: keep prior `values`/`teams` entries for teams whose call failed. Diff resolved matches before/after per automation and enqueue `new_job("notification", "channels:<automationId>:<team>:<channel>", …)` as `run.rs:1535-1544` does, when settings allow notifications. PASS.

### Task 5: Stored channel refusal per connection

**Files:**
- Modify: `models.rs:222-252` (`Connection.refused: Vec<String>`, `#[serde(default, skip_serializing_if = "Vec::is_empty")]`)
- Modify: `graph.rs:1213-1279` (set/clear), `mod.rs` `graph_connect` (declined consent)
- Modify: contract fixtures that carry the connection
- Test: `graph.rs` tests, `mod.rs` tests

Test-first: yes — `joinedTeams` 403 then `memberOf` 403 → `refused == ["channels"]`; a 5xx leaves it empty; a later successful listing clears it; a connect requesting `channels` whose granted scopes lack `ChannelMessage.Read.All` sets it; a connection that never enabled channels stays empty.

- [ ] Write failing tests; implement; regenerate fixtures; PASS.

### Task 6: `read.channels` and approval-only modes for channel flows

**Files:**
- Modify: `automations/rules.rs:266-280, 546-548, 985-1050`
- Modify: `automations/describe.rs`, contract fixtures `automation*.json`, `automation-describe.json`
- Test: `automations/rules.rs` tests

Test-first: yes — `read.channels` entries must parse with `parse_channel_ref` (error names `read.channels[0]`); `chats.len() + channels.len() > 20` is refused naming `read.channels`; `chatsDays` normalises to 1 when only channels are chosen; with `read.channels` non-empty or any `trigger.channelPatterns`, `deliver.writeReplyMode = "auto_confident"` is refused naming `deliver.writeReplyMode`, and any outcome `sendMode` outside `ask_approval`/`draft_only` is refused naming `outcomes[i].sendMode`.

- [ ] Write failing tests; implement; add schema key; regenerate fixtures; PASS.

### Task 7: Graph channel period fetcher with a call budget

**Files:**
- Modify: `graph.rs` beside `chat_messages_since` (`graph.rs:1169-1207`)
- Test: `graph.rs` tests

**Interfaces (produces):** `pub(in crate::workspace) async fn channel_messages_since(&self, c: &Connection, team: &str, channel: &str, since: i64, max_calls: usize, max_messages: usize) -> Result<(Vec<Value>, Option<&'static str>)>` — messages oldest first, each with `replyToId`; an out-of-period root of an in-period reply is included with `"context": true`; the second value is `Some("calls")` or `Some("cap")` when stopped early.

**Assumption (spec Open risk 1, unverified):** that a reply bumps its root's `lastModifiedDateTime`. It is held in `const ROOT_BUMPED_BY_REPLY: bool = false`. While false (the shipped default), the fetcher does not trust the bump: after the in-period roots it keeps paging older roots and fetching their replies, newest first, until the 40-call budget is spent. Running out of budget with roots still unvisited records `Some("calls")`. While true, paging stops at the first page with no root modified at or after `since`. Flip the constant only after the spec's check: a call-recording Graph fake plus one read-only run against a test tenant showing that replies bump the root.

Test-first: yes — a call-recording fake: roots page newest first (`/messages?$top=50`, then `@odata.nextLink`); one `/replies` call per visited root; an old root with a new reply yields the root as context plus the reply. With the bump flag true, paging stops at a page with no root modified at or after `since`. With the flag false, the reply is still found when the fake leaves the old root's `lastModifiedDateTime` unchanged by the reply, and the read stops at 40 calls with `Some("calls")` while roots remain. 60 active roots stop at exactly 40 calls with `Some("calls")`. 350 messages keep the newest 300 with `Some("cap")`.

- [ ] Write failing test; implement (reuse `graph_reads.get`, `validate_graph_url`, `segment`); PASS.

### Task 8: One conversation reader for chats and channels

**Files:**
- Modify: `automations/chats.rs` (rename `ChatRead`→`ConversationRead` with `conversation`, `label`, `cut: Option<ReadCut>`; `ChatLine.thread: Option<String>`, `ChatLine.context: bool`; `read_chosen_chats`→`read_chosen_conversations`)
- Modify: `automations/run.rs:1084-1173`, `automations/context.rs:139, 556-617`, `automations/coverage.rs` (callers)
- Test: `automations/run.rs` tests (extend `chosen_chats_are_read_from_microsoft_for_the_period_in_full`, `run.rs:2194`)

**Interfaces:** Consumes Task 6 `read.channels`, Task 7 fetcher. Produces `pub struct ReadCut { pub conversation: String, pub label: String, pub read_back_to: i64, pub reason: &'static str }` (reasons `cap|calls|deadline|budget`); consts `MAX_MESSAGES = 300`, `CHANNEL_CALLS = 40`, `READ_DEADLINE_SECS = 120`.

Test-first: yes — a run with one chat and one channel reads both in chosen order; channel lines carry `thread = "channel:T:C:<root>"` and label `Team · #channel` from the catalog; coverage keys use `channel:T:C` and existing chat ids are unchanged; a 403 channel is read as its error; channels not permitted or refused yields that channel's error, not a run failure; a paused-clock fake past 120 s cuts the remaining conversations with reason `deadline`; pictures stay 8 per run across both.

- [ ] Write failing tests; implement; PASS (`cargo test --lib automations`).

### Task 9: Budget cuts, `readCuts`, coverage of shown lines only

**Files:**
- Modify: `automations/context.rs:556-617`, `automations/run.rs:1146-1162` and the `automation_run` write (`run.rs:~1581`)
- Modify: `ui/workspace/view-automations.js:446-530` (run log), `ui/workspace/view-reports.js` (report)
- Modify: fixtures `automation-run-*.json`, `automation-runs-page.json`
- Test: `automations/run.rs` tests, `ui/test/view-reports.test.mjs`, `ui/test/automations.test.mjs`

Test-first: yes — 20 conversations of long lines: lines over the shared 60,000 budget are dropped, a `budget` cut names the oldest line shown, and coverage `given` holds only shown lines; `automation_run.readCuts` stores `{conversation,label,readBackTo,reason}`; the run log and the report render `"<label>: read back to <local time> only — <reason>"` with reasons "message limit reached", "call limit reached", "time limit reached", "too long to show in full", from the record, not from Claude's output; no cuts → field absent.

- [ ] Write failing tests; implement; regenerate fixtures; PASS.

### Task 10: Flow editor channel picker, name rules and refresh

**Files:**
- Create: `ui/workspace/channel-picker.js` (`channelChoices` and the `sources_more` refresh moved from `view-automations.js:978-1008` / `automations-controller.js:929-941`)
- Modify: `ui/workspace/view-automations.js:978-1008, 1427, 1636, 1826, 2203`, `ui/workspace/automations-controller.js:929-941`
- Test: `ui/test/automations.test.mjs`, `ui/test/automations-controller.test.mjs`

Test-first: yes — trigger channels render as picks from the catalog (not free text); a name rule round-trips through `draftFromAutomation`/`toAutomation` as `channelPatterns`; under each rule the editor lists matched catalog channels, "No channel matches yet" when none, and marks channels left out by the 20 cap; a saved ambiguous plain name shows as an "is" rule asking for teams; the Read item offers channel picks into `read.channels`; the refresh button calls `sources_more` and re-renders. The rule dialog keeps working through the shared helper. `overCapChannels(automations, catalog)` returns the same 4 over-cap channels as Task 3's test for the same 25-channel scenario.

- [ ] Write failing tests; implement (UI match preview mirrors `ChannelSelector` semantics: case-insensitive starts/ends/contains/is within chosen teams). The over-cap marks come from `overCapChannels(automations, catalog)` in `channel-picker.js`, which copies Task 3's rule: exact picks first and not counted, then rule, plain-name and team-only additions in catalog order across all enabled automations in record order, up to 20. PASS with `node --test ui/test/automations*.test.mjs`.

### Task 11: Refused channels in the flow editor and rule dialog

**Files:**
- Modify: `ui/workspace/view-automations.js`, `ui/workspace/automations-controller.js:929-941`
- Test: `ui/test/automations-controller.test.mjs`, `ui/test/automations.test.mjs`

Test-first: yes — with `connection.refused` containing `channels`, editing a flow with channel picks and a name rule shows "Channel flows can't run here" naming each pick and rule; saving re-reads the refusal, removes them and keeps the rest; if the refusal has cleared, saving removes nothing; the Communication Rules dialog shows the same notice for channel targets; with channels never enabled (no refusal) the flow editor offers to turn them on, as the rule dialog does.

- [ ] Write failing tests; implement; PASS.

## Negative-constraint pass

- No "any team" / no regex or wildcards: Task 2 validation and `PatternMatch` enum.
- No name rules for Communication Rules or the Read item: Tasks 3 (comm rules exact only), 6 (`read.channels` exact refs), 10.
- Not two copies of the comparison / no raw-JSON reader: Task 3 removes raw parsing; Task 10 UI preview is display only.
- No refresh every round; no extra refresh without a needing workflow: Task 4 tests (b).
- Not a copied channel read, no `channelsDays`: Tasks 6, 8.
- Sync cache limits unchanged, no stored read history: no task changes `CHAT_KEEP_MESSAGES` or the sync `$top` limits, and none stores lines.
- No automatic send for channel flows: Task 6.
- Cut line not written by Claude: Task 9.
- "Refused" is not "never turned on": Tasks 5, 11.
- No real mail/Teams, no `live_*`: Global Constraints; all tests on fakes.
