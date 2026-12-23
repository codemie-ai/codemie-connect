# Matching and conditional outcomes — Spec

**Date**: 2026-12-14 · **Story**: story.md (child 1 of docs/stories/2026-12-14-budget-request-flow) · **Size**: L

## Intent

A workflow takes only mails addressed to the user with "budget" in the subject, picks one of several outcomes, and prepares that outcome's reply — reply-all, with a fixed person @mentioned — for the user's Send. This slice is the record shape and runtime; child 2 (checks) and child 3 (editor) build on the outcome shape defined here.

## Today (from technical-analysis.md)

- `MessageIn` (`rules.rs:309-329`) carries no recipients; mail records store `to`/`cc` (`graph.rs:1930`). Keywords match title + body (`rules.rs:972,1057`).
- Dedupe is per message (`rules.rs:272-305`). A run returns one `draft` (`prompts.rs:255`); `plan_reply` routes it through the Twin gate (`run.rs:320-392`).
- `mail_reply` sends `{comment}` to `/reply` or `/replyAll`; recipients are re-read from Graph at prepare and re-checked at confirm (`actions.rs:361-396,696-717`).
- The trigger mail's full text falls back to `bodyPreview` after 12 s (`ai_jobs.rs:456-459`).

## Record shape (new)

- `trigger.recipientFilter`: `anywhere` (default) | `to` | `to_or_cc`. `trigger.keywordScope`: `subject_and_body` (default) | `subject`. Both valid only on mail triggers.
- `outcomes[]`: `{ id, name, when, replyInstruction, sendMode, mention?: { name, email } }`. `sendMode` accepts only `ask_approval` for now; `id` is stable so later children can reference an outcome. `validate()` rejects a `mention.email` that fails the Send recipient address check (`actions.rs:25-38`).
- A record without `outcomes` is read as one implicit default outcome whose `sendMode` is the workflow's `writeReplyMode`; nothing is migrated on disk. A record with `outcomes` may not carry `writeReplyMode`, `draftReply`, `postTarget` or `report`; `validate()` rejects them. `plan_reply` and the send-time check read the send mode through one accessor that also yields the implicit default outcome's mode.

## Behaviour

1. **Recipient filter.** `to` runs only when one of the user's addresses is in To; `to_or_cc` also accepts Cc; `anywhere` is today's behaviour. The user's addresses are the signed-in account's primary address plus its proxy/alias addresses from the account profile Connect already reads, or the primary address alone if the profile does not provide them; today's `PROFILE_PATH` (`graph.rs:26`) does not select `proxyAddresses`, so its `$select` is extended. Group or distribution-list membership does not count. The same address set is used for the reply-all exclusion and the Send recipient check (9). (story AC1)
2. **Keyword scope.** `subject` matches keywords against the mail subject only. (story AC2)
3. **No repeats.** A message already handled never prepares a second reply, including after re-sync or restart. For a workflow with outcomes, a new mail held back (cooldown, run in progress, hourly cap) is offered again on later rounds, bounded by the 14-day tracking retention, instead of being dropped (`rules.rs:1193-1221`); the in-progress refusal and the hourly cap stay. (story AC3)
4. **Earlier outcome in the thread.** For a workflow with outcomes, the cooldown is per workflow and conversation instead of per workflow (`rules.rs:888-903`). The earlier outcome and reason are read from the newest run of this workflow whose source is in the same conversation. A new message in that thread that passes the trigger filters runs the workflow again, and Decide is told the earlier outcome. The user's own messages never trigger a run. (story AC4)
5. **Decide.** A workflow with outcomes makes one Claude decision per mail, from the mail, thread and reads against each outcome's `when`, returning one outcome id with a reason and a reply, or none with a reason. An id not in the record counts as none. The run log shows outcome, reason and reply. (story AC5)
6. **No outcome.** No reply is prepared; the run log gives the reason. (story AC6)
7. **The reply.** Always reply-all, whatever the thread size; the outcome's person is added to To unless already there.
   - All reply text, generated or edited, is HTML-escaped and a blank line starts a new paragraph; a single newline is a line break (`<br>`). The mention anchor is the only markup Connect inserts.
   - Claude writes `@<person display name>` where it addresses the person; Connect turns only that exact text into the anchor; any other `@text` stays plain. If absent, Connect adds a first paragraph starting with the mention.
   - The anchor is the form the user's current assistant has used in real sent mail: `<a href="mailto:<email>" id="OWAAM<32 uppercase hex>">@<Name></a>` inside its paragraph. Its href uses an address that passes the Send recipient check and its name is escaped. The exact sent-body form is a unit-tested fixture the converter must reproduce.
   - The person's name and email come only from the outcome record, never from the mail or the run. (story AC7)
8. **Unreadable mail.** For a workflow with outcomes, no decision is ever made from the preview. A read that failed because of throttling or the deadline, or returned an empty body, is offered once more on the next sync; if it fails again, Connect gives up, logs it naming the mail and raises the existing failure notification. Other readers keep today's fallback. (story AC8)
9. **Approval queue and Send.** The held approval carries `outcomeId`, `outcomeName`, `outcomeReason` (child 2 adds the check result beside them) and shows them with the recipients: `reply_all_recipients(trigger, my addresses)` plus the outcome's person. The preview is rendered from the same body that is sent.
   - Send is one `POST /me/messages/{id}/replyAll` under the existing Mail.Send permission, body `{comment: <HTML reply>, message: {toRecipients: <the full computed reply-all set plus the outcome's person>}}`. It runs as a mail-outcome form of the held-reply dispatch target inside `finish_approval_send`.
   - Immediately before it, Connect re-reads the trigger mail and checks that `reply_all_recipients(fresh trigger, my addresses)` plus the person equals the list shown, compared as sets of lower-cased addresses the way `check_destination` does (`actions.rs:686-723`). On a mismatch it stops and shows the difference.
   - For an outcome approval the reply-all override is refused, the mention/HTML step runs on the text being sent (edited or not), and "Draft only" is unavailable. Nothing is sent until the user presses Send. (story AC9)
10. **Old workflows.** A workflow without outcomes behaves exactly as before. (story AC10)
11. **Send setting.** "Ask me" is the only choice; "Send automatically" is listed as not yet available. Outcomes show read-only in the editor. (story AC11)
12. **Communication Rule overlap.** The Communication Rule yields only when an enabled workflow with outcomes queued its run for that mail: automations record the claim (message id → workflow) for the round, and the Twin reads it rather than re-evaluating workflow triggers. The rule's skip entry names the workflow. A held-back match lets the rule draft as today. (story AC12)

## Acceptance criteria

- AC1–AC12 as in story.md, made specific by Behaviour 1–12 above. (story AC1, AC2, AC3, AC4, AC5, AC6, AC7, AC8, AC9, AC10, AC11, AC12)
- AC13: Contract fixtures are regenerated for every changed response shape; the v1 compat test still passes.
- AC14: The mention converter reproduces the recorded sent-body fixture exactly.

## Non-goals

- Plugin checks and the extract step. (story NG1)
- The step pipeline editor, Describe the flow and Help me write; outcomes are not editable in the UI. (story NG2)
- Automatic sending from outcomes; Teams @mentions. (story NG3)
- Any change to `mail_reply` for non-outcome replies (the 2–8 reply-all rule stays).
- Shell commands, global skills or MCP in Claude runs.
- No Mail.ReadWrite, no Outlook drafts, no Graph PATCH or DELETE.
- Group or distribution-list membership as "the user is in To".
- A test-send step.

## Decisions

- Send as one Mail.Send `POST /replyAll` with the person in `toRecipients`, inside the held-reply dispatch after a fresh-read recipient check, over createReplyAll + PATCH + read-back under Mail.ReadWrite. Answers: how is the reply sent? — user, answers AR-1
- Offer an unreadable (throttled, timed-out or empty) mail once more on the next sync, then give up with a failure notification, over giving up at once. Answers: what happens to a mail that cannot be read? — user, answers AR-8
- Convert only an exact `@<display name>` with a first-paragraph fallback, over always placing the mention in a fixed spot. Answers: where does the mention go? — user
- A Communication Rule skip is logged with the workflow's name. Answers: how is the skip reported? — user
- The user's addresses are the primary address plus profile proxy/alias addresses, over the primary only or group membership. Answers: which addresses count as "me"? — user, answers AR-7
- Re-offer held-back new mail and cool down per workflow and conversation, over dropping held-back mail with a per-workflow cooldown. Answers: what happens to a mail held back? — user, answers AR-2
- The Communication Rule yields only when the workflow's run was queued for that mail, over yielding on any match. Answers: when does the rule yield? — user, answers AR-2
- "Draft only" is unavailable for outcome approvals and the reply-all override is refused, over letting them bypass the outcome reply. Answers: what do the queue's controls do on an outcome? — user, answers AR-5
- A record with outcomes may not carry the old reply fields, and the send mode is read through one accessor, over leaving them undefined. Answers: how do old reply fields coexist with outcomes? — user, answers AR-6
- D13: the mentioned person comes only from the outcome record. (story D1)
- Read old records as an implicit default outcome, over migrating stored records. Answers: how do existing workflows get outcomes?
- New thread messages must still pass the trigger filters, over re-running on any message in an answered thread. Answers: what re-triggers a thread?
- The earlier outcome is read from the run log, over storing it in automation state. Answers: where does the thread memory live?
- Recipient filter and keyword scope only on mail triggers, over every trigger. Answers: where do the new filters apply?

## Risks

- Until child 3, outcomes can only be set by writing the record; the end-to-end path is checked by tests and fixtures.
- Mention notification is not verified live in Connect; the user confirms on first real use.
- Whether `/replyAll` with `message.toRecipients` keeps the quoted original is unverified; the user confirms on first real use.
- An unreadable mail gets one more try on the next sync; after that it is given up and only the failure notification and run log record it.
