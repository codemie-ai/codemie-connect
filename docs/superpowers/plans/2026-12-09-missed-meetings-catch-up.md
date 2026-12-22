# Missed Meetings Catch-up Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Teams meetings whose transcript window passed while Connect wasn't watching are checked once Connect is back, their transcripts saved, and the person picks in one dialog which get notes (and which Knowledge vault they go to).

**Architecture:** A per-account `meetings-watch` cursor records when the round last watched, a gap waiting to be caught up, and the last caught-up gaps. The round finds a gap, waits for a successful sync, then queues one `transcript_check` per missed meeting in one transaction; checks mark records `missed`. The snapshot carries `meetingsWatch`; the Meetings page shows a catch-up line, *Check now* for never-checked meetings, and a "Make notes for…" picker.

**Tech Stack:** Rust (Tauri v2, rusqlite, serde_json, tokio tests), vanilla JS UI (`node --test`, Playwright browser checks).

**Spec:** `docs/superpowers/specs/2026-12-09-missed-meetings-catch-up-design.md`

## Global Constraints

- Branch `feat/missed-meetings-catch-up` (from `main`). No commits or pushes unless the person asks: every "Commit" step below is replaced by "leave the change staged-ready" in this session.
- Cursor resource name: `meetings-watch`. JSON keys camelCase: `watchedAt`, `waiting {from,to,backfill}`, `gaps [{from,to,at,count}]` (at most 10, newest last).
- Write `watchedAt` only when `now - watchedAt >= 60`. Gap threshold: `now - watchedAt > 2 × slot length` (`checkEveryMin × 60`).
- First run (no cursor): `waiting = {from: now − 14 days, to: now, backfill: true}`; backfill catches up only meetings with **no** meeting record.
- Catch-up waits until `connection.last_sync > waiting.to`, or 30 minutes after `waiting.to` (so a persistently failing sync resource can't block it).
- Missed check job key `transcript_check:missed:<meetingId>:<to>`; retry key `transcript_check:missed:<meetingId>:<slot>`; payload `{meetingId, title, missed: {from, to, at}}`.
- Retryable codes: `round.rs::RETRYABLE` (`throttled`, `offline`, `provider`, `needs_login`); retry window `RETRY_FOR` (24 h) after `missed.at`.
- Window preferences: `codemie.meetings.gapSeen` (number, newest closed `at`), `codemie.meetings.batchVault` (vault id, `off`, or absent).
- After a record or response shape change, regenerate contract fixtures with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` (from `src-tauri/`) and keep the JSON with the change.
- Rust commands run from `src-tauri/`; full `cargo test` runs outside the sandbox (pty/HTTP tests). Focused `cargo test --lib <filter>` runs inside it.

## Review Focus

- A two-week gap after a vacation (~100 missed meetings, one 429 mid-batch): every meeting ends `downloaded` or real `none` within a day, never stuck "Catching up…" — pinned in Task 3 (`a_throttled_missed_check_is_tried_again_for_a_day`).
- Connect restarts mid-catch-up: the gap is neither lost nor queued twice — pinned in Task 2 (`a_gap_is_queued_once_even_when_rounds_repeat`).
- Wake from sleep with the network down: no catch-up until a sync succeeds — pinned in Task 2 (`catch_up_waits_for_a_sync_after_the_gap`).
- A lunch-break gap after an unclosed vacation gap: the line widens, the vacation meetings stay in "Missed" — pinned in Task 5 (`catchUpLine joins unclosed gaps`).
- Existing round tests (rounds at `at + 25h` etc.) keep passing: test connections have no `last_sync`, so catch-up never fires there — pinned by running the whole `meetings::tests` module in Task 2.

---

### Task 1: The watch cursor and the `missed` record field

**Files:**
- Create: `src-tauri/src/workspace/meetings/watch.rs`
- Modify: `src-tauri/src/workspace/meetings/mod.rs` (declare `pub(crate) mod watch;`)
- Modify: `src-tauri/src/workspace/meetings/model.rs` (`MeetingRecord`)
- Modify: `src-tauri/src/workspace/repository.rs` (new `commit_watch`)

**Interfaces:**
- Produces (watch.rs):
  - `pub const RESOURCE: &str = "meetings-watch";`
  - `#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)] #[serde(rename_all = "camelCase", default)] pub struct Watch { pub watched_at: Option<i64>, pub waiting: Option<Span>, pub gaps: Vec<Gap> }`
  - `pub struct Span { pub from: i64, pub to: i64, pub backfill: bool }` (backfill skipped when false)
  - `pub struct Gap { pub from: i64, pub to: i64, pub at: i64, pub count: usize }`
  - `pub fn read(r: &Repository, cid: &str) -> Result<Option<Watch>>` (None when no cursor; unparsable cursor → `Some(Watch::default())`)
  - `impl Watch { pub fn push_gap(&mut self, gap: Gap) }` — appends, keeps the last 10.
- Produces (model.rs): `pub struct Missed { pub from: i64, pub to: i64, pub at: i64 }` (camelCase, Default, PartialEq) and on `MeetingRecord`: `#[serde(default, skip_serializing_if = "Option::is_none")] pub missed: Option<Missed>`.
- Produces (repository.rs): `pub fn commit_watch(&mut self, cid: &str, watch: &Watch, jobs: &[Job], bump: bool) -> Result<()>` — one transaction: upsert cursor `(cid, RESOURCE, serde_json::to_string(watch))`, `INSERT OR IGNORE` each job (same SQL as `enqueue`), `bump(&tx)` when `bump`.

- [ ] **Step 1: Write the failing tests** in `watch.rs` `#[cfg(test)] mod tests` using `crate::workspace::meetings::tests::{env, ACCT}` (make them `pub(crate)` if needed):
  - `watch_round_trips_through_the_cursor`: `commit_watch(ACCT, &Watch{watched_at: Some(100), waiting: Some(Span{from:1,to:2,backfill:true}), gaps: vec![]}, &[], false)` then `read(..)` returns the same value; the raw cursor JSON contains `"watchedAt":100` and `"backfill":true`.
  - `push_gap_keeps_the_last_ten`: push 12 gaps with `at` 1..=12 → `gaps.len()==10`, first `at==3`, last `at==12`.
  - `commit_watch_writes_jobs_and_cursor_together`: commit with one job → `jobs()` holds it, cursor holds the watch; committing again with the same job key adds no second job.
  - In `meetings/tests.rs`: `a_missed_record_round_trips`: a `MeetingRecord{missed: Some(Missed{from:1,to:2,at:3}), ..}` serializes with `"missed":{"from":1,"to":2,"at":3}`; a record without it has no `missed` key.
- [ ] **Step 2: Run** `cargo test --lib meetings::watch` and `cargo test --lib a_missed_record_round_trips` — expect FAIL (missing module/field).
- [ ] **Step 3: Implement** the types, `read`, `push_gap`, `commit_watch` (reuse the cursor upsert SQL at `repository.rs:1372`).
- [ ] **Step 4: Run** the same tests — expect PASS. Run `cargo test --lib meetings::` — expect the existing fixtures unchanged (field skipped when None).

### Task 2: The round watches, finds gaps and catches them up

**Files:**
- Modify: `src-tauri/src/workspace/meetings/round.rs`
- Modify: `src-tauri/src/workspace/meetings/watch.rs` (pure helpers)
- Test: `src-tauri/src/workspace/meetings/tests.rs`

**Interfaces:**
- Consumes: Task 1 (`Watch`, `Span`, `Gap`, `read`, `commit_watch`, `Missed`).
- Produces (watch.rs, pure):
  - `pub fn teams_meeting(event: &Record) -> bool` — `checkable` without its time test (link, not all-day, not cancelled, not declined). `round::checkable` calls it.
  - `pub fn missed_in(span: &Span, event: &Record, record: Option<&MeetingRecord>) -> bool` — `teams_meeting(event)`; `end > 0`; `span.from < end + STOP_AFTER <= span.to`; when `span.backfill`, `record.is_none()`; otherwise record absent or state in `Upcoming | Pending | None`.
  - `pub fn step(watch: Option<Watch>, now: i64, slot_len: i64, newest_checked: Option<i64>) -> (Watch, bool)` — returns the next watch and whether it must be written with a bump. Rules: `None` → `{watched_at: now, waiting: Some(Span{from: now-14*86400, to: now, backfill: true})}`, bump. Gap (`now - watched_at > 2*slot_len`) → widen/create `waiting` (earliest `from`, latest `to`, `backfill` kept only if both were backfill), `watched_at = now`, bump. Otherwise `watched_at = now` only when `now - watched_at >= 60`, no bump. (`newest_checked` is unused by the 14-day rule; drop the parameter if nothing needs it.)
- Produces (round.rs): inside `meetings_round_at`, after the guards and before the normal checks: read the watch, `step`, and when `waiting` is set and (`c.last_sync > waiting.to` or `now - waiting.to >= 1800`): collect missed meetings over the events/records the round already loaded, build jobs (key `transcript_check:missed:<id>:<to>`, payload with `missed {from, to, at: now}`), `push_gap` when there is at least one, set `waiting = None`, and `commit_watch(.., bump: true)`. The give-up loop skips ids queued this round.

- [ ] **Step 1: Write the failing tests** in `meetings/tests.rs` (helper `synced(core, at)` sets the connection's `last_sync = Some(at)`; helper `watch(core) -> Watch`):
  - `the_first_round_looks_back_14_days_for_meetings_never_checked`: events ended 1 day ago (no record), 3 days ago (record `none`, `checked_at` set), 20 days ago (no record), 30 min ago (no record); round at `now`, `synced(now+1)`, round at `now+15` → exactly one `transcript_check:missed:` job, for the 1-day one; `watch.gaps == [Gap{from: now-14d, to: now, count: 1, ..}]`, `waiting == None`.
  - `catch_up_waits_for_a_sync_after_the_gap`: cursor `watched_at = now-3d`, event ended 1 day ago without record; round at `now` with `last_sync = now-3d` → no missed job and `waiting.from == now-3d`; round at `now+600` → still none; `synced(now+700)`, round at `now+720` → one missed job. Variant: no sync but round at `now+1800` → one missed job.
  - `a_gap_is_queued_once_even_when_rounds_repeat`: after the catch-up round, two more rounds (same and later time, still synced) → still one missed job for the meeting; `gaps.len()==1`.
  - `a_meeting_whose_window_is_still_open_is_left_to_the_normal_round`: gap ending now, event ended 30 min ago → no `:missed:` job, a normal `transcript_check:<id>:<slot>` job.
  - `a_gap_with_no_missed_meeting_is_not_kept`: gap with no events → `gaps` empty, `waiting` None.
  - `short_breaks_are_not_gaps`: rounds 5 min apart (slot 5 min) → `waiting` stays None; the cursor's `watchedAt` moves only when ≥ 60 s passed.
  - `watching_stops_while_signed_out`: connection status `needs_login` → round leaves `watchedAt` unchanged.
- [ ] **Step 2: Run** `cargo test --lib meetings::tests::` filtered by those names — expect FAIL.
- [ ] **Step 3: Implement** `teams_meeting`, `missed_in`, `step` in `watch.rs`; wire them into `meetings_round_at`; make `checkable` use `teams_meeting`.
- [ ] **Step 4: Run** the new tests — PASS. Run `cargo test --lib meetings::` — every existing round test still PASS (test connections have no `last_sync`).

### Task 3: Missed checks mark the record, retry, and saves retry from the catch-up

**Files:**
- Modify: `src-tauri/src/workspace/meetings/save.rs` (`run_transcript_check`)
- Modify: `src-tauri/src/workspace/meetings/round.rs` (`retry_due`, missed-check retry)
- Test: `src-tauri/src/workspace/meetings/tests.rs`

**Interfaces:**
- Consumes: Task 1 `Missed`; Task 2 job payload.
- Produces: `run_transcript_check` sets `m.missed = Some(Missed{from,to,at})` from `job.payload["missed"]` when present (kept when absent). `pub(super) fn retry_due(m, now)` measures `RETRY_FOR` from `max(end, m.missed.map(|x| x.at))`. New `pub(super) fn missed_retry_due(m: &MeetingRecord, now: i64) -> bool` — `m.missed` set, `m.state == None`, `m.error` code in `RETRYABLE`, `now - missed.at < RETRY_FOR`. The round queues `transcript_check:missed:<id>:<slot>` (payload carries the record's `missed`) for each such meeting not busy, at most `ROUND_LIMIT` per round.

- [ ] **Step 1: Write the failing tests:**
  - `a_missed_check_marks_the_meeting_and_saves_its_transcript`: event ended 3 days ago, `teams(..)` answers; run the Task 2 catch-up and `run_jobs` → record `state == Downloaded`, `missed.at == <catch-up time>`, `transcript.md` in the folder.
  - `a_missed_meeting_without_transcript_is_none`: list answers `[]` → `state == None`, `missed` set, `error == None`.
  - `a_throttled_missed_check_is_tried_again_for_a_day`: lookup answers a 429 (`FakeGraph` throttled answer as in `found_in_teams`) → `state None`, `error.code == "throttled"`; round 5 min later → a `transcript_check:missed:<id>:<slot>` job; at `missed.at + 25h` → no new job.
  - `a_failed_save_of_a_missed_meeting_is_retried_for_a_day_after_the_catch_up`: record `available`, `end = now-3d`, `missed.at = now-1h`, `save_error.code = "offline"` → the round queues `transcript_download:auto:`; with `missed.at = now-25h` it doesn't.
- [ ] **Step 2: Run** them — FAIL.
- [ ] **Step 3: Implement** as in Interfaces.
- [ ] **Step 4: Run** them and `cargo test --lib meetings::` — PASS.

### Task 4: `meetingsWatch` in the snapshot and deltas, and the contract fixtures

**Files:**
- Modify: `src-tauri/src/workspace/models.rs` (`Snapshot.meetings_watch: Option<Value>`), `src-tauri/src/workspace/repository.rs:737` (`meetings_watch: None`)
- Modify: `src-tauri/src/workspace/mod.rs:999` (fill), `src-tauri/src/workspace/changes.rs:313` (delta) and its test merge list (~line 988)
- Modify: `ui/workspace/changes.js:8` (`WHOLE` gains `'meetingsWatch'`)
- Modify: `ui/test/fixtures/workspace-fixture.mjs` (`meetingsWatch: null` default)
- Test: `src-tauri/src/workspace/meetings/tests.rs` (`contract_fixtures_match_the_real_meetings` + new fixture), `src-tauri/src/workspace/changes.rs` tests

**Interfaces:**
- Produces: `Core::shown_meetings_watch(&self) -> Option<Value>` in `meetings/watch.rs` (as `impl Core`): for the active connected account, `{watchedAt, waiting, gaps}` from the cursor; `None` otherwise. Snapshot key `meetingsWatch`.
- Produces fixture `ui/test/fixtures/contract/meetings-watch.json`: the snapshot's `meetingsWatch` after a catch-up of one meeting; `meeting-records.json` gains a `missed` record (`m-missed`).

- [ ] **Step 1: Write the failing tests:** in `changes.rs` tests, `changes_since_carries_the_meetings_watch` (after a catch-up commit the delta's `meetingsWatch.gaps` has one entry, and the full snapshot's equals the delta's); in `meetings/tests.rs`, extend `contract_fixtures_match_the_real_meetings` with a caught-up meeting `m-missed` and add `contract_fixture("meetings-watch.json", &snapshot["meetingsWatch"])`.
- [ ] **Step 2: Run** — FAIL (no field / stale fixture).
- [ ] **Step 3: Implement**, then `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` to write the JSON.
- [ ] **Step 4: Run** `cargo test contract_fixtures` and `npm test` — PASS (the UI contract parity tests read the new fixture).

### Task 5: Meetings model — never-checked meetings, the catch-up line, the picker list

**Files:**
- Modify: `ui/workspace/meetings-model.js`
- Test: `ui/test/meetings-model.test.mjs`

**Interfaces:**
- Produces:
  - `meetingItems` items gain `unchecked: boolean` and `missed: {from,to,at} | null` (`rec.data.missed`). `unchecked` = ended Teams meeting (has link, online, not declined/cancelled/all-day), state `none`, and (no record, or `checkedAt == null`, or `checkedAt * 1000 < end`, or `missed` with an error whose retries ran out).
  - `meetingState`: a record with `missed`, state `none`, a retryable `error.code` and `now - missed.at*1000 < 24h` reads `pending`.
  - `export const RETRYABLE = ['throttled', 'offline', 'provider', 'needs_login']`.
  - `export function catchUpLine(s, gapSeen, items, now) -> null | {from, to, total, found, toDo, busy}` — gaps with `at > (gapSeen || 0)`; `from` earliest, `to` latest (ms); `total` sum of `count`; meetings = items whose `missed.at > gapSeen`; `found` = those with state `available|downloaded|ready|failed`; `toDo` = ids with `available|downloaded`, not running, not paused; `busy` = `waiting` set or any of them `run` is a `transcript_check`/`transcript_download`. `null` when no unclosed gap.
  - `export function pickerGroups(model, line) -> {missed: item[], earlier: item[]}` — from `model.needs` filtered as `makeAll` does today, newest first; `missed` = ids in `line?.toDo`.
- [ ] **Step 1: Write the failing tests** (`buildSnapshot` + records): `unchecked marks ended Teams meetings Connect never checked` (no record; record checked before end; real none checked after end → false; in-person → false); `a missed check that didn't get through reads pending for a day`; `catchUpLine joins unclosed gaps` (two gaps, gapSeen between them → only the newer; gapSeen 0 → span of both, total summed); `catchUpLine is busy while missed checks run`; `pickerGroups puts the line's meetings first`.
- [ ] **Step 2: Run** `node --test ui/test/meetings-model.test.mjs` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.

### Task 6: Meetings views — Check now, the catch-up line, the picker body

**Files:**
- Modify: `ui/workspace/view-meetings.js` (`primaryAction`, list header, Needs you button label)
- Modify: `ui/workspace/view-meeting-tabs.js` (explanation box)
- Create: `ui/workspace/view-meeting-picker.js` (pure `pickerBody`)
- Modify: `ui/workspace/workspace.css` (or the meetings stylesheet the page uses) for the line and picker rows
- Test: `ui/test/workspace.test.mjs` (or the file that already tests `primaryAction`)

**Interfaces:**
- Consumes: Task 5 (`unchecked`, `catchUpLine`, `pickerGroups`).
- Produces:
  - `primaryAction`: `case 'none'` with `m.unchecked && m.ended` → `button('Check now', {action: 'meeting-check', iconName: 'refresh', variant: 'ghost', attrs: id, size})`.
  - Explanation box for `none` + `unchecked`: heading "Connect wasn't watching when this meeting ended", text "Teams may still have its transcript. Connect looks for it once you ask.", actions **Check now** (primary) and *Import transcript file*.
  - The list renders, above the Needs you card, `<section class="ws-mtg-catchup">` from `catchUpLine`: busy → "Catching up on {total} meetings from while Connect was off ({span})…"; done with found → "Connect was off {span} · {found} of {total} meetings had transcripts" + `button('Choose notes', {action: 'meeting-choose-notes', size: 'sm'})` when `toDo.length`; none found → "… · none of the {total} meetings had a transcript"; close `button` `data-action="meeting-gap-close"` with `aria-label="Close"`. `{span}`: under 24 h `Dec 8, 08:00 – Dec 9, 10:44`, else `Dec 8 – Dec 22`, in the snapshot's time zone.
  - The Needs you card's `Make notes for ${n}` becomes `Make notes…` (`meeting-make-all`), shown when `toDo.length >= 1`.
  - `export function pickerBody(s, groups, { ticked: Set<string>, vaults: [{id,name}], vault: string|null, zone }) -> string`: two `<fieldset>` groups ("Missed while Connect was off", "Earlier without notes"), each with All/None buttons (`data-action="picker-all|picker-none" data-group`), a row per meeting `<label><input type="checkbox" name="pick" value="<id>"> title · date · template name</label>`; a vault `<select name="vault">` with "Each meeting's own vault" (value ''), each vault, "Don't send to Knowledge" (`off`) — omitted when `vaults` is empty; a `<p class="ws-hint" data-vault-hint>` placeholder.
- [ ] **Step 1: Write the failing tests:** `primaryAction offers Check now for a meeting Connect never checked`; `the catch-up line says what Connect caught up` (busy, found, none-found strings and the Choose notes button presence); `pickerBody ticks the given meetings and lists vaults` (checked inputs match `ticked`; no select without vaults).
- [ ] **Step 2: Run** the test file — FAIL.
- [ ] **Step 3: Implement** views and styles (reuse existing tokens/classes of `.ws-mtg-needs`).
- [ ] **Step 4: Run** — PASS.

### Task 7: Meetings controller — Choose notes, closing the line, the picker dialog

**Files:**
- Modify: `ui/workspace/meetings-controller.js`
- Test: `ui/test/meetings-controller.test.mjs`

**Interfaces:**
- Consumes: Tasks 5–6.
- Produces actions: `meeting-choose-notes` → `pickNotes({ from: 'line' })`; `meeting-make-all` → `pickNotes({ from: 'card' })`; `meeting-gap-close` → save pref `codemie.meetings.gapSeen` = newest unclosed `at`, render; `picker-all` / `picker-none` (in the dialog) tick/untick the group's boxes.
- `async function pickNotes({ from })`: `await loadKnowledge()` for vaults (as `makeNotesDialog` does); `ticked` = line's `toDo` when `from === 'line'`, else every listed id; `openModal({title: 'Make notes for…', body: pickerBody(..), submit: 'Make notes', variant: 'magic', size: 'lg', onSubmit})`. The submit label tracks the count (`Make notes for N`), disabled at 0. The vault select starts at pref `codemie.meetings.batchVault`, else ''. The hint shows "{k} of these won't go to Knowledge: no vault set" when vault is '' and k picked meetings resolve to no vault (no `rec.data.knowledgeVault`, no matching rule vault, no `settings.meetings.defaultKnowledgeVault`). `onSubmit`: save `batchVault`; `eachMeeting(picked, m => makeNotes(m.id, { templateId: resolveTemplate(...).id, wishes: '', findTasks: true, remember: false, batch: true, ...(vault ? { knowledgeVault: vault } : {}) }))`; one `batchToast` as `makeAll` does today.
- [ ] **Step 1: Write the failing tests:** `Choose notes opens the picker with the missed meetings ticked`; `Make notes… ticks every transcript without notes`; `the picker makes notes only for the ticked meetings, each with its own template` (fake `mutate` sees `meeting_notes` for exactly the ticked ids, `batch: true`, no `knowledgeVault`); `a vault picked in the picker goes with every meeting` (`knowledgeVault: 'v1'`, pref saved); `closing the catch-up line remembers the newest gap`.
- [ ] **Step 2: Run** `node --test ui/test/meetings-controller.test.mjs` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS; then `npm test` — PASS.

### Task 8: Browser checks and the full gates

**Files:**
- Modify: `ui/test/browser/meetings-checks.mjs`, `ui/test/fixtures/workspace-fixture.mjs` (a fixture with one unclosed gap: two missed meetings with transcripts, one without)

- [ ] **Step 1: Add browser checks:** the catch-up line shows "2 of 3 meetings had transcripts"; Choose notes opens "Make notes for…" with two ticked boxes; unticking one and submitting sends one `meeting_notes`; ✕ hides the line after reload; a never-checked meeting's tab shows Check now.
- [ ] **Step 2: Run** the meetings browser checks (command in `testing-patterns.md` § browser run) — PASS.
- [ ] **Step 3: Run** `cargo fmt --check`, `cargo clippy -D warnings` (from `src-tauri/`), `npm test`, and the full `cargo test` outside the sandbox — all PASS (known pty/HTTP failures inside the sandbox don't count).

### Task 9: Check it in the real app with computer use

- [ ] **Step 1:** Build a debug bundle under a second identity so the person's own Connect keeps its data: `cd src-tauri && CI=true cargo tauri build --debug --bundles app --no-sign --config '{"identifier":"com.epam.codemie.connectlook","productName":"Connect Look"}'` (outside the sandbox).
- [ ] **Step 2:** Run it against a throwaway data folder (`CODEMIE_WORKSPACE_TEST_DIR=<scratch>/workspace`) seeded with a signed-in fake account, events from "yesterday" without records, and a `meetings-watch` cursor two days old; or, only with the person's go-ahead, the person's own Connect build from this branch.
- [ ] **Step 3:** With computer use, check: the catch-up line appears and finishes; Choose notes opens the picker with the missed ones ticked; a never-checked meeting shows Check now and "Connect wasn't watching…"; closing the line keeps it closed after a restart. Screenshots as proof.
- [ ] **Step 4:** Remove the Connect Look bundle and its caches (`~/Library/Caches|WebKit/com.epam.codemie.connectlook`).
