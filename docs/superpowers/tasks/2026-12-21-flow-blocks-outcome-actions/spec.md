# Outcome actions: tasks and who sends — Spec

**Date**: 2026-12-21 · **Story**: ./story.md (child "outcome-actions" of docs/stories/2026-12-17-reusable-flow-blocks) · **Size**: L (21) · **Branch**: feat/flow-blocks · **Builds on**: tracked-state, working-hours, channels

Paths are relative to `src-tauri/src/workspace/` unless they start with `ui/`.

## Intent

Today:
- tasks come only from report workflows, deduplicated by text (`run.rs:1527-1558`), and no flow ever closes one;
- an outcome reply is always held for approval (`rules.rs:1219-1224`, `run.rs:578`, `run.rs:621`);
- a Communication Rule on Auto sends in any conversation unless an outcome workflow claimed that message in the same round (`twin/engine.rs:2219`).

This child lets an outcome add a task that follows the tracked conversation. It makes rules on Auto only draft where a workflow tracks the conversation, and it lets an outcome send automatically through the existing send checks.

## What can send without asking

After this change, exactly three things send without approval:
1. **Workflow replies in `auto_confident` mode.** Unchanged (parent D9), and never on channel flows (channels AC9).
2. **Communication Rules on Auto.** Unchanged, except in conversations a workflow tracks.
3. **New: an outcome set to "Send automatically"** (stored as `auto_confident`).
   - What it sends: one reply-all mail to the trigger mail's people plus the outcome's own @mention person. Outcome replies are mail only (`run.rs:581-588`).
   - Where it is not allowed:
     - an outcome ticked "approves a request";
     - a channel flow;
     - a workflow that reads `read.knowledgeVault` or `extraRefDirs`.
   - What it must pass: every check in `gate_and_dispatch` (`twin/engine.rs:3136-3269`). These are the loop guard, the hourly and daily caps, Autopilot armed, workflow still on and the outcome still set to send, confidence ≥ 0.85 with no risk flags, quiet hours, active call, the `mail_send` permission, the mailing-list and large-recipient holds, and the live collision lock, including Stage 6's newer-message hold.
   - It is also held when:
     - Reply-To is present and differs from From;
     - a recipient other than the outcome's own mention person appears nowhere earlier in the conversation;
     - a check the outcome's flow uses could not run.
   - The run starts no sooner than 60 s after the trigger mail arrived (Approach 3).

   Any hold becomes an approval card with its reason.

Nothing else sends on its own.

## Approach

1. **Outcome fields.**
   - `sendMode` accepts `auto_confident`, the word `send_mode_for` already serves for `writeReplyMode` (`rules.rs:856-873`). The editor labels it "Send automatically". New outcomes default to `ask_approval` ("Ask me").
   - `approvesRequest` is the "approves a request" tick.
   - `addTask` is the "add a task" switch. It is a new outcome field; the same name in `meetings-controller.js:1035` is unrelated.
2. **Decide reports confidence and risk flags** for outcomes. `ParsedWorkflowOutput::confidence` and `risk_flags` return `None` / `[]` for outcomes today (`run.rs:335-349`), so every automatic outcome reply would be held. A missing confidence still counts as 0 and holds.
3. **Automatic send.**
   - **A typed workflow context reaches the gate.** `GatedReply` gains `workflow: Option<WorkflowGate { automation_id, outcome_id, hold }>`.
     - It is filled where the run calls the gate (`run.rs:1424`) and is `None` on the Twin's own path (`twin/engine.rs:2891`).
     - `current_send_rule` branches on it instead of the `workflow:` id prefix, and passes `outcome_id` to `current_workflow_rule` (`run.rs:781-804`), which reads `send_mode_for(Some(outcome))`.
     - Stage 5 tests `workflow.hold` first and holds with its reason. That is how a run-decided hold (a check that could not run) shows its own reason, not "The workflow changed while this reply was being written".
     - The rule id `workflow:<id>` stays on `twin_activity`, so nothing stored migrates.
   - **When the rule is Auto.** `plan_outcome_reply` builds the rule with `ActionMode::Auto` only when the chosen outcome is `auto_confident` and the workflow is on.
   - **One body for both sends.** An automatic outcome send posts the same body an approved one does. One surface-neutral function, `reply_html(text, mention, anchorId)`, is used by both:
     - the approved-card send (`twin/digest.rs:1995`);
     - the gate, which takes the anchor from `approval_fields.anchorId`.

     For `MailOutcome`, `post_auto_body` adds the `Auto-Submitted` and `X-Auto-Response-Suppress` properties, as the Twin's own automatic mail does (`twin/engine.rs:1436-1449`). It keeps the explicit recipients and an empty Cc.
   - **Switching back to "Ask me" stops a send under way.** `sends_changed` (`automations/engine.rs:1047-1068`) also compares each outcome's `sendMode` and `approvesRequest` by outcome id. A switch to "Ask me" therefore bumps the send revision, and `check_send_revision` stops the POST.
   - **Settle.** A workflow with at least one `auto_confident` outcome queues its run due at the trigger's arrival plus `settle_secs` (60, `run.rs:817`), not now (`engine.rs:212-225`). The run never sleeps, so the shared background lane is not held. A newer message from the other side is caught by Stage 6's existing hold, "New messages arrived before the reply was sent" (`twin/engine.rs:3481-3516`).
   - **Checks.** A check that could not run sets `workflow.hold`. A check that ran and failed is not a reason to hold, because Decide already used its result.
   - **Recipients.** The Reply-To and unknown-recipient holds also go into `workflow.hold`. They are decided from the synced trigger mail and the conversation before the gate is called.
4. **Rules in tracked conversations.**
   - **Where the check lives.** It lives once, in `current_send_rule`'s non-workflow branch (`twin/engine.rs:356-366`). It looks up `tracked_owner(repo, conn, PERSONAL, &prompts::conversation_key(source))`. That is the key tracked items are stored under, not the Twin's `canonical_conv_id`, which differs for channel posts (`twin/engine.rs:270-280`).
   - **What it does.** A rule on Auto with a stored item is returned as Draft.
   - **What the user gets.** In `execute_twin_job` (`twin/engine.rs:2832`), a Draft rule makes a reply draft for approval in the Inbox (`twin/engine.rs:2918-2947`), as story AC27 words it.
   - **Unchanged.** `twin_after_sync` is left as it is.
   - **Precedence.** A workflow claim in the same round wins ("Handled by workflow", `twin/engine.rs:2219`), and the tracked check applies otherwise.
   - **Which items count.** Any stored item counts, including done, quiet or switched-off ones. Nothing in this path changes the item, its lane or its chip.
5. **Tasks.**
   - **Who may add them.** `addTask` is accepted only on a workflow with `track`, because the tracked item is what completes the task.
   - **What is created.** When the chosen outcome has `addTask`, the run creates a task through `tasks::task_save`, which must now store two fields it drops today: `conversationKey` and `automationId`. The task's text is `"<outcome name>: <subject>"`, or the subject alone when the name is blank. Its `sourceId` is the trigger message.
   - **When the outcome is chosen again,** the run finds the task by `conversationKey` and `automationId`:
     - open → nothing;
     - done → reopened to To do;
     - dismissed → nothing;
     - none found (deleted) → a fresh task only if that conversation and flow's `automation_run` records list fewer than 2 `createdTaskIds`.

     `tracked_item` gains nothing, and the run never writes it.
   - **Completion.** Completion lives in one `tracked.rs` function that every writer of a tracked item saves through: `track_round`, `tracked_inbox_move`, `TrackedMove` and `tracked_inbox_undo_done` (`automations/engine.rs:48-132, 884-1099`). It compares the stored stage kind with the new one. On entering done, it marks the linked open task done. This covers flow moves and manual moves alike (tracked-state CR-008, task half). A stage change never reopens a task.
   - **Lock order.** At those entry points: `meeting_lock`, then `STATE_LOCK`, then the repository. At the run's commit, `meeting_lock` is taken when the chosen outcome has `addTask`, as it already is for `deliver.createTasks` (`run.rs:1481-1485`).
6. **Recording.**
   - The run record already stores `outcomeId`, `conversationKey` and `delivered`, with `reply_sent` or `approval_held` (`run.rs:1575-1610`). The hold reason is on the approval card.
   - The Inbox badge of a tracked row reads the latest run of that conversation, as `earlier_outcome` does (`context.rs:488`). When that run's outcome was `auto_confident` and `reply_sent`, the badge shows "Sent automatically".
   - The stage still moves through the normal "my reply" event when the sent mail syncs back.
7. **Editor.**
   - Each outcome card gets a send-mode choice ("Ask me" / "Send automatically"), the tick and the task switch.
   - "Send automatically" is disabled while the tick is on, on channel flows, and on flows that read the knowledge vault or extra folders.
   - When "Send automatically" is chosen, a plain warning says the reply goes out without asking.

Rejected:
- a second set of send checks for workflows;
- completing tasks from raw messages instead of `current_stage`;
- tasks on untracked flows (nothing would complete them);
- skipping the confidence check for outcomes;
- a new mode word beside `auto_confident`;
- the outcome id carried as approval-field JSON, with holds expressed as a Draft rule;
- the task link on the tracked item;
- a sleep in the run for the settle.

## Acceptance criteria

- AC1: An outcome with "add a task" on a tracking flow, when chosen, creates one Connect task titled "<outcome name>: <subject>" (or the subject alone), linked to the trigger message and the conversation. Choosing it again while the task is open creates nothing. A done task is reopened. A dismissed task stays dismissed. A deleted task is created fresh at most once per conversation. (story AC17)
- AC2: When the tracked item's current stage becomes a done stage, by a message or by a manual move, its linked open task is marked done. (story AC17)
- AC3: In a conversation with a stored tracked item, a Communication Rule on Auto makes a reply draft for approval in the Inbox instead of sending (`current_send_rule` returns Draft; `execute_twin_job` makes the draft). The item's badge, lane and time chip are unchanged. A workflow claim in the same round still wins. Tested on a mail, a chat and a channel post. (story AC27)
- AC4: An outcome set to "Send automatically" sends its reply-all mail without approval only when all of these hold:
  - its run started no sooner than 60 s after the trigger;
  - it passed every check and hold listed under "What can send without asking".

  The posted body holds the mention anchor and both automatic-reply properties. Any hold becomes an approval card with its own reason; a newer message from the other side shows Stage 6's "New messages arrived before the reply was sent". When the outcome is switched to "Ask me" between Stage 5 and the POST, nothing is sent. (story AC28)
- AC5: The run log records an automatic send or a hold. A tracked row whose latest run sent automatically shows "Sent automatically" on its badge. (story AC28)
- AC6: New outcomes default to "Ask me". (story AC28)
- AC7: Validation names the field when any of these is set:
  - `auto_confident` on an outcome ticked "approves a request";
  - `auto_confident` on a channel flow;
  - `auto_confident` on a workflow with `read.knowledgeVault` or `extraRefDirs`;
  - `addTask` on a flow without `track`;
  - an unknown send mode.

  The editor disables the refused options and warns when "Send automatically" is chosen.
- AC8: Saved workflows, outcomes, tracked items and tasks without the new fields load, behave and serialize exactly as before. Old-shape contract and parity fixtures stay unchanged; new shapes get regenerated fixtures.
- AC9: Tests use `FakeRunner`, Graph endpoint fakes and the browser fake. Nothing sends real mail or Teams messages, and the `live_*` tests are not run.

## Non-goals

- Everything the parent story lists as out of scope, and the other children's criteria. (story NG1)
- Completing a task by hand moving the conversation's stage. The task follows the conversation, not the reverse.
- A stage change reopening a done task.
- Automatic sends from outcomes on chat or channel triggers.
- Changing `auto_confident` workflow replies, or rules on Auto outside tracked conversations (parent D9).
- A per-outcome confidence threshold or settle time.
- Per-outcome "after this reply, move to" stages.
- The Budget template. Its approve outcome comes pre-ticked "approves a request", and that is tested in the briefing-templates child (its AC20). This child provides the tick, its validation and the editor control.

## New data shapes

These are added only when used:

```
outcome += { "sendMode": "ask_approval"|"auto_confident", "approvesRequest"?: true, "addTask"?: true }
task (commitment) += { "conversationKey"?, "automationId"? }     // stored by task_save
Decide output (outcomes) += { "confidence": 0..1, "riskFlags": [] }
```

`tracked_item` and `automation_run` do not change shape. `GatedReply.workflow` is in memory only.

Contracts that change:
- contract fixtures `automation*.json`, `automation-describe.json` (key-parity test `describe.rs:1119`), `automation-run-*.json`, and the task fixtures;
- the outcome cards in `ui/workspace/view-automations.js` (`outcomesFromForm`, which hard-codes `sendMode: 'ask_approval'`).

## For the plan

- List the Decide schema, the `FakeRunner` fixtures and the `automation-run` fixtures that change when outcomes report confidence and `riskFlags`. Add a test that a missing confidence holds (`run.rs:376-395` treats it as 0).
- Before writing the AC3 tests, read one stored chat message record to see whether `conversationId` already carries a `chat:` prefix. If it does, the AC3 chat test must use such a record.
- Test whether a check result reused from an earlier run of the same conversation (`CheckResult.reused`) counts as "ran" for an automatic send. Hold when it does not.

## Decisions

- An "approves a request" tick that rules out Send automatically, pre-ticked on the Budget approve outcome, over allowing auto on any outcome — user, answers Q1.
- A plain warning in the editor when Send automatically is chosen, over no warning — user, answers Q1.
- A 60 s settle before an automatic send, holding the reply if the other side wrote anything newer, over no wait — product-owner stand-in, answers Q2.
- A completed task stays done and is reopened only when the outcome is chosen again, over reopening it when the stage reopens — product-owner stand-in, answers Q3.
- A dismissed task is never brought back, and a deleted one is recreated at most once per conversation, over recreating it each time — product-owner stand-in, answers Q3.
- Task text "<outcome name>: <subject>", with nothing to configure, over editor-written or Claude-written text — product-owner stand-in, answers Q4.
- Completing a task by hand leaves the conversation's stage alone, over moving it to done — product-owner stand-in, answers Q5.
- Decide reports confidence and risk flags for outcomes, over skipping the confidence check.
- The workflow's existing 0.85 threshold, over a per-outcome threshold.
- A check that could not run holds the reply, and a failed check does not, over holding on any failed check.
- Any stored tracked item makes rules on Auto draft, over only shown items.
- "Add a task" only on tracking flows, over untracked flows too.
- The task link on the task (`conversationKey`, `automationId`), with the recreate count and the send badge read from run records, over fields on the tracked item — product-owner stand-in, answers AR-6.
- Automatic sends recorded on the run, with the stage moved by the normal "my reply" event, over moving it at send time.
- Existing auto-send paths left as they are (story D1: parent D9).
- A typed `WorkflowGate` on `GatedReply`, over the outcome id as approval-field JSON and holds as a Draft rule — product-owner stand-in, answers AR-5.
- One `reply_html` body with automatic-reply properties for approved and automatic outcome sends, over the gate's plain-text fallback — product-owner stand-in, answers AR-1.
- The tracked check only in `current_send_rule`, keyed by `prompts::conversation_key`, over a second check in `twin_after_sync` — product-owner stand-in, answers AR-2.
- A reply draft for approval in a tracked conversation, as story AC27 words it, over an approval card with a reason — answers AR-2.
- Auto refused on workflows that read the knowledge vault or extra folders, over allowing it with a recipient hold only — product-owner stand-in, answers AR-3.
- Holding when Reply-To differs from From or a recipient is new to the conversation, over the list and size holds only — product-owner stand-in, answers AR-3.
- The outcome's own mention person exempt from the new-recipient hold, over holding every outcome with a mention.
- Outcome `sendMode` and `approvesRequest` counted as send changes, over only `enabled`, `writeReplyMode` and `postTarget` — product-owner stand-in, answers AR-4.
- Task completion in one `tracked.rs` save function with the lock order meeting_lock → STATE_LOCK → repository, over completion at each writer — product-owner stand-in, answers AR-7.
- The settle as a deferred run due time, with Stage 6's existing newer-message hold, over a sleep in the run and a second check — answers AR-8.
- `auto_confident` for outcomes, labelled "Send automatically", over a new word `auto_send` — answers AR-9.
- The Budget pre-tick tested in briefing-templates, over a criterion here — answers AR-10.

## Open risks

- Not verified: how long a run takes. With the run due 60 s after the trigger, the settle adds that minute.
- A Decide confidence is new, so how well it is calibrated is unknown. Too many held replies would show up as approval cards, not as wrong sends.
- An outcome without the tick can still word an approval. The tick depends on the user setting it honestly.
- A crafted mail can raise Decide's confidence. The deterministic limits are the recipient hold and the no-folder rule.
- Not verified: how long `automation_run` records are kept. That bounds how far back the recreate count reaches.
- Rules on Auto send again once a done item is deleted (7 days) or its flow loses Track.
