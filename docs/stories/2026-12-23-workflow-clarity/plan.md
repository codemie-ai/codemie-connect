# Workflow setup in one sentence — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or superpowers:executing-plans, task by task.

**Goal:** A Teams channel-tracking workflow opens as one plain sentence beside the conversations it would show now, and the live workflow agrees with that preview.

**Architecture:** One Rust path turns channel posts into tracked items; the sync round, turning a workflow on and a new read-only `automation_preview` operation all use it. The window adds a sentence view over the existing editor form: every step input stays in the form, hidden, so `editorDraft` / `toAutomation` do not change shape. No JS copy of the classifier.

**Tech Stack:** Rust (Tauri v2, SQLite), plain JS ES modules, `cargo test`, `node --test`.

**Spec:** `story.md` beside this file; look and wording: `mockup.html`.

Paths: `auto/` = `src-tauri/src/workspace/automations/`, `ws/` = `src-tauri/src/workspace/`. Line numbers are as of a69f4df9.

## Global Constraints

- Built on the current branch (`feat/workflow-outcomes`, #110). Commit per task using the repository's existing convention.
- **Order: 2, 8, 4, 3, 9 (Rust half), then 5, 6, 7, 9 (window half), 10.** The noise fixes come first.
- "Channel tracking" means trigger `channel_message` with a Track block. Every other workflow keeps the step editor as it is (NG3).
- The team is `track.ourSide`, at most 20, per workflow (D1). Teams posts match on `userId` only.
- `automation_preview` is a `workspace_request` operation: the caller check is already that command's first statement. It writes no record of its own and goes through `store.query`; saves still go through `mutate`.
- Tests use `FakeRunner` and `FakeGraph`. No network, no real names. After a response shape changes: `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture`, and commit the JSON.
- Never hold a `repo()` guard across `.await`. Escape provider text with `escapeHtml`.
- **Confirmed (D10 to D12):** AC17 to AC20 are in scope. Task 1 is done in #110. Task 2 also covers AC20: `opener` skips a thread started by the user or `track.ourSide` until someone else writes in it, with a test for the sync round and `replay`.

## Review Focus

- A channel page holding more messages than Connect keeps: a second round writes nothing and starts nothing (Task 1).
- Microsoft slows down halfway through 25 channels: what was read shows, the rest is named as missing (Task 3).
- The team changes on a workflow that is already on: its open items follow without waiting for a new message (Task 4).
- Two people with the same display name: two cards, told apart, never merged (Task 6).
- An older preview answer arriving after a newer edit: ignored (Task 7).

---

### Task 1: Read new replies in old threads (AC17): DONE in #110 (323d6f35)

`sync_watched_channels` reads `/teams/{t}/channels/{c}/messages?$top=50&$expand=replies` and judges a thread by its replies; the per-thread read stays as a fallback for posts that arrive without `replies`. At most `CHANNEL_KEEP_MESSAGES` are stored per round, and `CHANNEL_RUN_MAX_AGE` in `rules.rs` stops old posts from starting runs. `channel_page_url` and `channel_thread_records` were NOT extracted: the first task that needs them (Task 3) extracts them from the sync, with no behaviour change. Line numbers in `graph.rs` and `rules.rs` below may be off by up to 100.

### Task 2: One path from posts to a tracked item — S

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs:274-334`
- Modify: `src-tauri/src/workspace/automations/engine.rs:49-151`, `:303`
- Test: `src-tauri/src/workspace/automations/tracked.rs`

**Interfaces:** Produces, in `tracked.rs`:
- `pub(super) fn opener<'m, 'a>(flows: &[&'a Automation], batch: &EventBatch<'_>, msgs: &'m [MessageIn]) -> Option<(&'m MessageIn, Vec<&'a Automation>)>`
- `pub(super) fn replay(flow: &Automation, batch: &EventBatch<'_>, msgs: &mut [MessageIn], move_to: &MoveTo) -> Option<TrackedItem>`: sort by `(at, id)`, find the opener, build the item, `apply_messages`. No store.

Test-first: yes — `replay_matches_the_sync_round`: for question only, question + team answer, question + outsider answer, answer + new question, `replay` gives the same `stage_id`, `needs_us_since` and `last_source_id` as `automations_after_sync` stores.

- [ ] Write the test; it fails to compile.
- [ ] Split the pure item construction out of `open_tracked`; make `track_round` call `opener`; add `replay`; make `me_aliases` `pub(super)`. No behaviour change. `cargo test tracked` and `cargo test engine`: PASS.

### Task 3: `automation_preview` (AC5, AC7, AC9, AC11, AC12, AC13) — L

**Files:**
- Create: `src-tauri/src/workspace/automations/preview.rs`
- Create: `ui/test/fixtures/contract/automation-preview.json`
- Modify: `src-tauri/src/workspace/automations/mod.rs`
- Modify: `src-tauri/src/workspace/models.rs:140-144`
- Modify: `src-tauri/src/workspace/mod.rs:150`, `:568`, `:1497`
- Modify: `src-tauri/src/workspace/graph.rs:832`, `:868`, `:2443`
- Modify: `.ai-run/guides/architecture/architecture.md`
- Test: `src-tauri/src/workspace/automations/preview.rs`

**Interfaces:**
- Consumes: Task 1's `channel_page_url`, `channel_thread_records`; Task 2's `replay`.
- Produces: `Operation::AutomationPreview`, request `{automation, refresh: bool}`, answer:

```json
{"days": 14, "retryAt": null, "notChecked": ["meaning"],
 "channels": [{"id": "team:channel", "label": "", "state": "ok|missing", "reason": "throttled|permission_required|over_cap|…"}],
 "conversations": [{"key": "", "channel": "", "by": "", "text": "", "at": 0, "url": "", "state": "waiting|answered|elsewhere",
   "late": false, "waitedMins": 0, "answeredBy": "", "trackedBy": "", "ask": {"userId": "", "name": ""}}],
 "people": [{"userId": "", "name": "", "address": "", "channels": 0}]}
```

Test-first: yes — `preview_and_live_agree`: the same `FakeGraph` pages through `automation_preview` and through sync + `automations_after_sync` give the same set of waiting keys.

- [ ] Write that test and: `edits_do_not_read_again` (`refresh: false` with a new team makes no Graph call; a new channel makes one), `a_slowdown_names_the_missing_channels`, `one_refused_channel_does_not_hide_the_rest`, `a_channel_only_writer_is_offered`, `an_outsider_reply_asks`, `late_ones_come_first`, `contract_fixture_automation_preview`. Run `cargo test preview`: FAIL.
- [ ] **Channels:** give `watched_channels_for_connection` an inner form taking an optional draft that stands in, switched on, for the saved flow of its id. Preview the draft's `resolve`d channels; those outside the watched pairs are `missing` / `over_cap`. An empty selector previews nothing. With no catalog and `refresh`, call `refresh_channel_catalog` first.
- [ ] **Reads:** four at a time (`futures_util` `buffer_unordered`), one per channel, no lock held. Keep pages or errors in a `Core` memory map keyed by connection, team and channel. `refresh: true` clears it and reads all; `false` reads only channels not in it. After `throttled`, start no more reads, mark the rest `throttled` and set `retryAt`. A sign-in or permission failure for the whole account is returned as the operation's error.
- [ ] **Classification:** records → drop deleted → `MessageIn::from_record` → group by conversation → `replay` with the draft switched on. Use one helper for the period, `now - 86400 * sync_days.clamp(1, 14)`, here and in the channel sync, and return it as `days`. A stored item of this flow with a manual stage and no newer message keeps that stage. One owned by another flow is `elsewhere` with its name. Lateness is `tracked_deadline`; `waitedMins` sums `working_hours::spans` from `needs_us_since`. Sort late first, then longest wait.
- [ ] **ask:** the last message's sender when it has a user id and is not me, not the opener's sender and not on the team.
- [ ] **people:** senders in the pages read plus `teams_people()`, one per `userId`, without me; `channels` counts channels they replied in within the period; most first, then by name. `address` is filled only when exactly one mail person and one Teams person share the name; it is for search and display, never for matching.
- [ ] Generate the fixture, add the module to the architecture guide. `cargo test preview`: PASS.

### Task 4: Turning on or changing a workflow applies it to stored posts (AC13) — M

Today only messages new to the cache open items, so a channel another workflow already watches would show nothing after turning on.

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs:623-675`
- Modify: `src-tauri/src/workspace/automations/engine.rs:1239-1314`, `:1416-1435`
- Test: `src-tauri/src/workspace/automations/engine.rs`

**Interfaces:** Consumes Task 2's `replay`. Produces `tracked::replay_stored(repo, conn, ws, flow, batch, since, move_to) -> Result<()>`.

Test-first: yes — `turning_on_tracks_channels_already_read`.

- [ ] Write it plus `a_team_change_moves_open_items` (add the last replier: the item leaves needs-us), `a_manual_stage_survives_a_save`, `another_flows_conversation_is_left_alone`, `turning_on_queues_no_claude_run`. Run: FAIL.
- [ ] After a save or toggle that leaves a channel-tracking flow on and changed `enabled`, `trigger` or `track`: replay the cached messages of covered channels in the period. Open unowned conversations; for this flow's own items replace the stage and clock fields, keeping manual fields. No replay result leaves an item as it is. Skip flows with `meaning`, which needs Claude's judgment. `cargo test engine`: PASS.

## Layout change for Tasks 5, 6, 7 and 10 (story D14, AC1 to AC4, AC21)

`mockup-panel.html` replaces the clickable-sentence layout of `mockup.html` in the tasks below. Where they disagree, this section wins.

- **Frame, the same for every workflow:** the name, "What should it do?" (today's `auto-describe` and Build steps, renamed "Fill in the settings"), the preview under it, a compact settings area beside it, and a footer with one plain sentence and the actions. The footer sentence is text, not buttons.
- **Settings are a list of sections, not a fixed form.** One small registry: each section has a key, a label, when it applies, how it draws, and what it says when it blocks turning on. A workflow kind names its sections and, optionally, its preview. Channel tracking uses: channels, team, time limit, alerts. No plug-in system and no speculative sections: only these four are built.
- Every section edits the existing `auto-*` inputs, so `editorDraft` and `toAutomation` keep their shape and Advanced shows the same draft.
- The settings area wraps under the description when the window is narrow. It must hold a longer section, such as the open people list, without pushing the footer away.
- Follow the app's own components and tokens where they differ from the mockup. Exact sizes, wording and placement are free (D14); the acceptance criteria are not.
- Alerts: today a time limit always alerts the user. A switch needs a stored field, so say in the task whether it is added or the sentence only states the alert.

### Task 5: The sentence, its channel and time editors, Advanced (AC1–AC4) — L

**Files:**
- Create: `ui/workspace/workflow-sentence.js`
- Modify: `ui/workspace/view-automations.js:1517`, `:2636`, `:3261-3482`
- Modify: `ui/workspace/automations-controller.js:391-506`, `:593-648`, `:714-812`, `:1530-1645`
- Modify: `ui/workspace/workspace.css:1660-1710`
- Modify: `.ai-run/guides/architecture/architecture.md`
- Test: `ui/test/workflow-sentence.test.mjs`, `ui/test/automations-controller.test.mjs`

**Interfaces:** Produces, pure: `isChannelTracking(record)`, `sentenceParts(record, {catalog, workspaceHours})` → `[{text, edit?: 'channels'|'team'|'time', bad?}]`, `sentenceView(record, ctx)`. Editor state gains `view: 'steps' | 'sentence'` (default `'steps'`) and `open: '' | 'channels' | 'team' | 'time'`.

Test-first: yes — `sentenceParts` for the `client-support` template names channel count, team, limit and what it sends.

- [ ] Write it plus: each of prompt, outcomes, report, Today card, notification, tasks, vault note, reply or post is named when set; filters (senders, keywords, meaning, mentions) are named; no limit reads "never late"; the controller lands on `sentence` for a saved flow, a template and after Build; Advanced and back keep every draft field. `node --test ui/test/workflow-sentence.test.mjs`: FAIL.
- [ ] Wording follows the mockup, corrected for what Connect does: with a limit it says "It notifies me 30 minutes before and when it is late", and "It never sends anything to the client" only when no outcome, reply or post is set. AC3 needs no diff against the description: every such part is always named.
- [ ] In `sentence` view, render the rail and steps inside a `hidden` wrapper. `triggerChannels` is drawn once: in the open channel editor, else in Match. Time offers 1, 2, 4, 8 and 16 hours; other limits, and the hours themselves, are in Advanced. Changes go through `refreshEditor(form, change)`; typing in a name rule patches only the sentence.
- [ ] A problem whose field the sentence view does not hold switches to `steps` before `goToProblem`. Tests: PASS.

### Task 6: The team cards (AC5–AC8) — M

**Files:**
- Modify: `ui/workspace/workflow-sentence.js`, `ui/workspace/automations-controller.js`, `ui/workspace/workspace.css`
- Test: `ui/test/workflow-sentence.test.mjs`, `ui/test/automations-controller.test.mjs`

**Interfaces:** Consumes Task 3's `people`. Produces `teamCards(people, ourSide, find)`, `withTeamToggled(track, person)` → `{track}` or `{refused}`.

Test-first: yes — `withTeamToggled` refuses a 21st person with "Use up to 20 people for our side." and changes nothing.

- [ ] Write it plus: one card per `userId`; two people with one name stay two cards, with address or channel count telling them apart; order and the two headings; search by name and address; saved people missing from `people` still show. FAIL first.
- [ ] Cards are `<button aria-pressed>` with `avatar()` initials (no photo reads). Say "You always count. This list belongs to this workflow only." Save `{name, userId}`. A saved person with only an address is listed apart as "Added by email; can't be matched in Teams channels", with Remove. PASS.

### Task 7: The preview pane (AC9–AC12, AC16) — M

**Files:**
- Modify: `ui/workspace/workflow-sentence.js`, `ui/workspace/automations-controller.js`, `ui/workspace/workspace.css`
- Modify: `ui/test/browser/workspace-e2e.mjs:705`, `ui/test/browser/workflow-editor-checks.mjs`
- Test: `ui/test/workflow-sentence.test.mjs`, `ui/test/automations-controller.test.mjs`

**Interfaces:** Consumes Task 3's answer. Produces `previewView(preview, {loading, error})`; editor state `preview: {data, loading, error, load}`.

Test-first: yes — with zero waiting and one missing channel, `previewView` names the channel and does not contain "Every client has an answer".

- [ ] Write it plus: late first, answered folded with a count, `elsewhere` folded with the owner, `notChecked` stated; the controller queries once with `refresh: true` on open and `refresh: false` 300 ms after a change; an older answer is dropped; "Yes, add" adds `ask` to the team. FAIL first.
- [ ] Keep the last list, marked "Updating", while a query runs. A slowdown says when to retry; "Read again" sends `refresh: true`. A draft that does not convert keeps the last answer. Redraw only the preview node, so focus and caret stay.
- [ ] Two columns become one, preview under the sentence, by container query at 880 px. Closing an inline editor returns focus to its sentence part. Add browser checks that reach and change each part by keyboard at 1000 px and 600 px, answered from the fixture. PASS.

### Task 8: Thanks and "it works" are not waiting (AC18) — M

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs:146-174`, `:434-488`, `:737-768`
- Test: `src-tauri/src/workspace/automations/tracked.rs`

Test-first: yes — a table in `settled_messages_close_answered_threads`, run through `replay`.

- [ ] Rows, English, Russian and Ukrainian: question → team answer → "I'll try it" → "Thank you, that helped" = done; question → "It works now, thanks" with no answer = done; question → outsider answer → "Thanks!" = waiting; answer → "Thanks, but it still fails" = waiting; answer → second question → "thanks in advance" = waiting; "not solved" = waiting; a lone "Thanks all" opens nothing. FAIL first.
- [ ] Add `fn settled(text) -> Option<Settled>` (`Thanks`, `Solved`): word-boundary phrase lists, at most 200 characters, never with a question mark, a request cue or a trouble cue (not, but, still, error and their translations). Leave `is_pure_ack` alone; the reply rules use it.
- [ ] Channel posts from others only. `Solved` closes. `Thanks` closes only when the team answered after the client last asked: keep optional `answeredAt` and `askedAt` on `TrackedItem`, skipped when unset. `opener` passes over settled posts. Mail and chat tests stay unchanged and PASS.

### Task 9: "Not a client question" (AC19) — M

**Files:**
- Modify: `src-tauri/src/workspace/automations/tracked.rs:65-96`, `:627`, `src-tauri/src/workspace/automations/preview.rs`
- Modify: `ui/workspace/view-automations.js:1605-1682`, `ui/workspace/workflow-sentence.js`, `ui/workspace/automations-controller.js`
- Test: `src-tauri/src/workspace/automations/tracked.rs`, `ui/test/automations-controller.test.mjs`

**Interfaces:** Produces `track.setAside: [{conversation, at}]`, skipped when empty; preview state `set_aside`.

Test-first: yes — `set_aside_until_a_new_message`: done while the last message is at or before `at`, needs-us after a later question.

- [ ] Write it plus: the mark survives the editor form round trip, works before the first save, and moves an existing live item on save. FAIL first.
- [ ] `replay`, `track_round` and `reconcile_for_flow` apply it through one helper using `set_manual_first(Done)`. On save drop entries older than 30 days and keep the newest 200. The button is on every waiting row; marked ones fold with Undo. PASS.

### Task 10: Turn on, blocked with a reason (AC14, AC15) — M

**Files:**
- Modify: `ui/workspace/workflow-sentence.js`, `ui/workspace/view-automations.js:1105-1142`, `ui/workspace/automations-controller.js:289-312`, `:714-812`, `:1495`
- Test: `ui/test/workflow-sentence.test.mjs`, `ui/test/automations-controller.test.mjs`, `ui/test/automations.test.mjs`

**Interfaces:** Produces `turnOnBlock(record, channelContext)` → sentence or `''`.

Test-first: yes — each reason: channel access refused or off, nothing chosen, no channel matches, every match over the 50-channel limit, no team member with a `userId`.

- [ ] Write it plus: the list switch refuses with the reason and springs back; turning off is never blocked; an edited workflow that was on and is now blocked saves off and says so; the row of an enabled flow matching nothing says "Matches no channel", but not before the channel list is loaded. FAIL first.
- [ ] Add "Turn on" / "Turn off" beside Save in the sentence view: it saves with `enabled` changed, through the normal submit. When blocked it is disabled with the sentence beside it (`aria-describedby`). Workflows already on are not switched off by the update. PASS.

---

## Negative constraints checked

- NG1: team only in `track.ourSide` (6). NG2: no chat (5). NG3: `isChannelTracking` gates every UI change (5, 10). NG4: the preview has no reply control (7).
- "Never shows nobody is waiting" for unread channels: 3, 7. "Without saving": 3, 7. "Saving it switched off is still allowed": 10.

## Left out

- Photos on cards: initials meet AC5 without a new permission.
- Paging past the 50 threads Microsoft returns per channel, or past the first page of a thread's inline replies.
- A team answer older than the period is not read, so thanks after it can still show as waiting.
- Enforcing AC14 in Rust: it would refuse saves of workflows already on.
- Judging "match by meaning" in the preview: it costs Claude runs, so the preview says it is not checked.
