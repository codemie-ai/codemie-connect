# Matching and Conditional Outcomes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Workflows filter mail by To/Cc and subject, pick one of several outcomes per mail, and hold a reply-all with a fixed Outlook @mention for the user's Send.

**Architecture:** New record fields in `automations/rules.rs`; Decide is a new schema in `prompts.rs`; the outcome reply goes through the existing Twin gate as a new `DispatchSurface` form sent by `finish_approval_send` with one `POST /replyAll` (Mail.Send only).

**Tech Stack:** Rust (Tauri), Microsoft Graph, vanilla JS UI, `cargo test`, `node --test`.

**Spec:** `docs/superpowers/tasks/2026-12-14-workflow-matching-outcomes/spec.md` (read it first; Behaviour N below means its numbered item).

Commit per task using the repository's existing convention. Rust tests run as `cd src-tauri && cargo test <name>`; UI tests as `node --test ui/test/<file>`.

## Global Constraints

- Graph calls stay GET and POST: no Mail.ReadWrite, no Outlook drafts, no PATCH or DELETE.
- No shell, global skills or MCP in Claude runs (`ai/command.rs` unchanged).
- `mail_reply` for non-outcome replies is unchanged (2–8 reply-all rule stays).
- The mentioned person comes only from `outcome.mention`, never from the mail or the run output.
- `sendMode` accepts only `ask_approval`.
- Tests use `FakeRunner`/`FakeGraph`; no task sends real mail.
- Regenerate contract fixtures with `cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures` in the task that changes a shape (AC13).

## Review Focus

- Recipient addresses in mixed case or with an alias: the To filter and the Send check must compare lower-cased sets (Task 3, Task 9 tests).
- Reply text containing `<script>`, `&`, `@Other Person` or the mention name twice: only the exact `@<name>` becomes an anchor, everything else is escaped (Task 7).
- Claude returns an outcome id not in the record: counts as none, no reply (Task 5).
- Two budget mails in one round, or a follow-up within 10 minutes in the same thread: both decided (Task 4).
- Recipients change between approval and Send (someone added to the thread): Send stops and shows the difference (Task 9).

---

### Task 1: Record shape and validation

**Files:** Modify `src-tauri/src/workspace/automations/rules.rs` (`Trigger` 51-87, `Deliver` 218-229, `normalize`/`validate` 381-750); Test: inline module there.

**Interfaces — Produces:**
```rust
pub enum RecipientFilter { Anywhere, To, ToOrCc }        // serde snake_case, default Anywhere
pub enum KeywordScope { SubjectAndBody, Subject }         // default SubjectAndBody
pub struct Mention { pub name: String, pub email: String }
pub struct Outcome { pub id: String, pub name: String, pub when: String,
    pub reply_instruction: String, pub send_mode: String, pub mention: Option<Mention> }
impl Automation { pub fn outcomes(&self) -> &[Outcome]; pub fn has_outcomes(&self) -> bool;
    pub fn send_mode_for(&self, outcome_id: Option<&str>) -> Option<&str> }
```
`trigger.recipientFilter`, `trigger.keywordScope`, top-level `outcomes` (camelCase JSON). `send_mode_for` returns the outcome's mode, or `writeReplyMode` for a record without outcomes (implicit default outcome).

Test-first: yes — `validate` rejects: recipientFilter/keywordScope on a non-mail trigger; `sendMode` other than `ask_approval`; `mention.email` failing the address check in `actions.rs:25-38`; an outcome record with `writeReplyMode`/`postTarget` present, or `draftReply`/`report` true; duplicate outcome ids. A record without the new fields round-trips unchanged and the v1 compat test (`rules.rs:1940`) passes.

- [ ] Write the failing tests, run, implement, run green. Make `send_mode_for` the only reader of the mode in `run.rs:329-336` and `current_workflow_rule` (`run.rs:521-545`). "Mail trigger" = `mail_from` event. Make the `actions.rs` address check `pub(in crate::workspace)` if needed.

### Task 2: The user's addresses

**Files:** Modify `src-tauri/src/workspace/graph.rs` (`PROFILE_PATH` :26, profile read :360/:854, mail record `to/cc` :1930).

**Interfaces — Produces:** `pub(in crate::workspace) fn my_addresses(c: &Connection) -> Vec<String>` — lower-cased primary `mail` plus `proxyAddresses` entries with `smtp:` prefix stripped (case-insensitive), deduped; primary only when the profile has none. Stored on the connection when the profile is read.

Test-first: yes — profile JSON with `proxyAddresses: ["SMTP:A@x.com","smtp:alias@x.com","X500:/o=..."]` yields `["a@x.com","alias@x.com"]`; profile without the field yields the primary only.

- [ ] Add `proxyAddresses` to the `$select`; write tests, implement, green.

### Task 3: Recipient filter and subject-only keywords

**Files:** Modify `rules.rs` (`MessageIn` 309-329, `from_record` 1259, `message_matches` 1021-1058, `keywords_match` 972).

**Interfaces — Consumes:** Task 1 enums, Task 2 `my_addresses`. **Produces:** `MessageIn.to: Vec<String>`, `MessageIn.cc: Vec<String>` (lower-cased); `message_matches` takes `me: &[String]`.

Test-first: yes — AC1: user only in Cc → `To` no match, `ToOrCc` match, `Anywhere` match; alias in To matches `To`; mixed-case address matches. AC2: "budget" in body only → `Subject` no match, in subject → match; default scope keeps body match.

- [ ] Tests, implement, green. Update every `message_matches` caller (`engine.rs:458-519`).

### Task 4: Re-offer held-back mail and per-conversation cooldown

**Files:** Modify `rules.rs` (refusal 888-903, `match_event_batch` 1062-1227, `State` 272-305).

Test-first: yes — for an outcome workflow: two matching mails from different conversations in one round both get offered (second on a later round when the first is running); a mail in the same conversation within 600 s is held, then offered after the cooldown; a held-back mail is not offered after 14-day retention; a mail already run is never offered again after restart (AC3). Non-outcome workflows keep today's drop-once behaviour (existing test `rules.rs:2129-2142` unchanged).

- [ ] Tests, implement, green. Held-back sources go into a pending set in `State` (with timestamp, pruned at retention, cleared in `forget`/`follow_account`); cooldown key is `(automation id, conversation_key)` for outcome workflows; in-progress refusal and hourly cap unchanged.

### Task 5: Decide and earlier outcome

**Files:** Modify `src-tauri/src/workspace/prompts.rs` (`AUTOMATION_SCHEMA` :255, `parse_automation` :1203), `automations/context.rs` (`build` :171), `automations/run.rs` (963-1000, run log).

**Interfaces — Produces:** `OUTCOME_SCHEMA` (`outcomeId: string|null, reason, reply?`) and `pub struct Decision { pub outcome_id: Option<String>, pub reason: String, pub reply: Option<String> }` from `parse_decision(raw, &[Outcome]) -> Result<Decision>`; unknown id → `None`. Run record gains `outcomeId`, `outcomeName`, `outcomeReason`, `reply`. `fn earlier_outcome(repo, automation_id, conversation_key) -> Option<(String, String)>` reads the newest `automation_run` of this workflow in that conversation.

Test-first: yes — with `FakeRunner`: outcome run uses `OUTCOME_SCHEMA` and the prompt lists each outcome's id, name, `when`, `replyInstruction` inside the untrusted-text wrapping; chosen id is in the run log with reason and reply (AC5); `null` or unknown id → no reply, reason logged (AC6); a second mail in the same thread has the earlier outcome and reason in the prompt (AC4); own messages never trigger (existing `is_mine` test).

- [ ] Tests, implement, green. Regenerate contract fixtures.

### Task 6: No decision from the preview

**Files:** Modify `src-tauri/src/workspace/ai_jobs.rs` (`full_mail_texts` 775-834), `automations/run.rs`, `rules.rs` State (one-retry marker).

Test-first: yes — outcome workflow: throttled, deadline-missed or empty `uniqueBody` read → no Claude call, run log "could not read <subject>", mail re-offered next round once; second failure → given up, failure notification raised (existing path `run.rs:2476-2571`). A summary job still falls back to the preview (existing test `ai_jobs.rs:2701` unchanged).

- [ ] Tests, implement, green. Expose from `full_mail_texts` whether each text is full or preview instead of silently substituting.

### Task 7: Mention and HTML converter

**Files:** Create `src-tauri/src/workspace/automations/mention.rs`; fixture `src-tauri/src/workspace/automations/testdata/outcome-reply.html`.

**Interfaces — Produces:** `pub fn reply_html(text: &str, mention: Option<&Mention>, anchor_id: &str) -> String`; `pub fn new_anchor_id() -> String` (`OWAAM` + 32 uppercase hex).

Test-first: yes — AC14: fixed text and id reproduce the fixture byte for byte (`<p>` per paragraph, `<a href="mailto:<email>" id="OWAAM<hex>">@<Name></a>`); only exact `@<Name>` converts, `@Other` stays escaped text; text without the mention gets a first paragraph starting with the anchor; `<script>`, `&`, `"` escaped; name escaped in the anchor.

- [ ] Tests, implement, green.

### Task 8: Outcome reply held for approval

**Files:** Modify `automations/run.rs` (`plan_reply` 320-392, 549-562), `src-tauri/src/workspace/actions.rs` (`reply_all_recipients` 180-205), `twin/engine.rs` (`DispatchSurface` :108).

**Interfaces — Consumes:** Tasks 1, 2, 5. **Produces:** `DispatchSurface::MailOutcome { provider_id, conversation_id, mention: Option<Mention>, recipients: Vec<String> }`; approval record fields `outcomeId`, `outcomeName`, `outcomeReason`, `recipients`, `anchorId` (from `new_anchor_id()`, generated once), `replyHtml` (`reply_html` of the stored text with the outcome's mention and `anchorId`); `reply_all_recipients_for(message, me: &[String]) -> Vec<Value>` (old fn becomes a wrapper with the single address, so non-outcome callers are unchanged).

Test-first: yes — outcome decision → one `twin_approval` with outcome fields and recipients = reply-all set minus my addresses plus the person (not duplicated when already in To), regardless of thread size (AC7, AC9); nothing dispatched; a non-outcome workflow's `plan_reply` output unchanged (AC10).

- [ ] Tests, implement, green. Regenerate contract fixtures.

### Task 9: Send the outcome reply

**Files:** Modify `twin/digest.rs` (`twin_approval_resolve` 1035-1139, 1345-1391, `finish_approval_send` 1564-1763); `actions.rs` (`check_destination` 686-723 logic reused).

Test-first: yes — with `FakeGraph`: Send with text equal to the stored text re-reads the trigger, then posts exactly one `POST /me/messages/{id}/replyAll` with `{comment: reply_html(stored text, mention, stored anchorId), message: {toRecipients}}`; Send with edited text that differs from the stored text → no POST, the approval now holds the edited text and its re-rendered `replyHtml` (same `anchorId`) and is returned for review, and a second Send with that text posts; recipients that changed since approval → no POST, error lists the difference; `replyAll` override refused; `draft_only` refused and the workflow record unchanged (`hold_automation_sends` not called); no PATCH/DELETE request recorded.

- [ ] Tests, implement, green.

### Task 10: Communication Rule yields to a queued outcome run

**Files:** Modify `automations/engine.rs` (`automations_after_sync` :524), `twin/engine.rs` (`twin_after_sync` :1808).

**Interfaces — Produces:** per-round claim map `message id -> (workflow id, name)` written only for runs actually queued.

Test-first: yes — AC12: rule and outcome workflow match one mail → only the workflow run queued, Twin activity "skipped: handled by workflow <name>"; workflow match held back → rule drafts as today. The Twin does not call workflow matching.

- [ ] Tests, implement, green.

### Task 11: UI — approval details and read-only outcomes

**Files:** Modify `ui/workspace/twin-model.js`, `ui/workspace/automations-controller.js`, `ui/workspace/view-automations.js`; Test `ui/test/automations.test.mjs`, `ui/test/twin-model.test.mjs`.

Test-first: yes — approval with outcome fields renders outcome name, reason, exact recipients and the HTML preview from the approval's `replyHtml` field (no JS escaper); no "Draft only" or reply-all toggle for it (AC9); editor shows outcomes read-only with send setting "Ask me" and "Send automatically — not yet available" (AC11); recipient filter ("Only when I'm in: Anywhere / To / To or Cc") and "Subject only" selects shown for mail triggers and saved via `mutate`.

- [ ] Tests (using regenerated contract fixtures), implement, green.
