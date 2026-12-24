# Technical Research

**Task**: ui workspace view-automations automations-controller editor ai describe help prompts ai_jobs
**Generated**: 2026-12-15
**Research path**: filesystem

---

## 1. Original Context

Story (approved): Step pipeline editor with AI builder — child 3 of docs/stories/2026-12-14-budget-request-flow/story.md (parent D1, D6, D7 apply). Full text: docs/superpowers/tasks/2026-12-15-workflow-editor-ai/story.md. Layout chosen: docs/stories/2026-12-14-budget-request-flow/mockup-options.html option B (#q1-b and #q1-b-daily).
As a Connect user, I want to describe my flow in plain words, have the editor lay it out as steps, and refine any instruction with AI help so that setting up a flow like budget requests takes minutes.
AC1: the editor shows a "Describe the flow" box above a step pipeline (When → Match → Read → Check → Decide → Outcomes); only steps in use are shown; optional steps added with "+ Add step".
AC2: typing the budget flow in plain words and pressing "Build steps" fills every step — trigger, subject-only "budget", "I'm in To", reads, the check, three outcomes with conditions, reply instructions and the @mention — nothing saved until Save.
AC3: a person, sender or check the description names that Connect cannot find is left empty and marked for the user to pick; no address is guessed.
AC4: "✦ Help me write" on any free-text field offers a clearer version beside the user's text with Accept / Keep mine; never replaced without that choice.
AC5: a simple scheduled workflow (Weekdays 09:00 → read chats → Today card) shows only those three steps and runs as today.
AC6: a newly saved workflow starts switched off.
AC7: Build steps returning something invalid or failing keeps the editor as it was and says it could not build the steps.
NG: multi-turn chat builder and Claude-facing API; testing on last 7 days.
Children 1 and 2 already on this branch added: Trigger recipientFilter/keywordScope, outcomes[] {id,name,when,replyInstruction,sendMode,mention{name,email}}, Automation.checks [{plugin,id}], list_checks, read-only outcomes and a minimal Checks toggle in today's editor (ui/workspace/view-automations.js, automations-controller.js). Research: the current editor's structure and rendering, how the UI saves (store mutate, AutomationSave normalize+validate), how tool-free Claude runs are made from the UI (ai_jobs.rs, draft helpers, prompts.rs, job priorities), how people/senders/contacts can be resolved (synced people, mail senders) for AC3, CSS/tokens used, and the UI test harness (node tests, browser run, contract fixtures). Never write the withheld product name.

---

## 2. Codebase Findings

### Existing Implementations

**Purpose A: edit a workflow in a form (AC1, AC5).**
- `ui/workspace/view-automations.js:1882` `automationEditor(draft, {zone, ai, error, chats, checks})` returns one HTML string of fieldsets: Name; **When** (five families as a segmented control `FAMILIES`, schedule days/time/interval/catch-up, event select, scope, senders, channels, keywords, mail-only "Only when I'm in" `RECIPIENT_FILTERS` and "Subject only" switch, mention-or-name, unanswered wait); **Read** (13 `READS` checkboxes + `chatPicker` :1787); **Instructions** textarea `auto-prompt` (4,000 cap, live count); **Claude** `aiSection` :1708; **Deliver and act** (report/today/notify/vault, Reply or post, Sending); read-only **Outcomes** `outcomesSection` :1829 (round-tripped through hidden `auto-outcomes` JSON); **Checks** `checksSection` :1858 (comment: "child 3 replaces this section"), shown only when outcomes exist. Every family's fields are always rendered, hidden via `shownIf` :1743, so switching keeps values.
- State model: `draftFromAutomation` :1418 (record → draft), `editorDraft(FormData)` :1505 (form → draft), `toAutomation` :1578 (draft → `automation_save` payload, throws `{code:'validation', field}` for bad numbers/post target/chat count). `fieldShown` :1667 and `errorTarget` :1687 map native errors to visible fields via `FIELD_IDS` :1659 and regex `ERROR_FIELDS` :1633 (no entry for `outcomes` or `checks`).
- Controller: `ui/workspace/automations-controller.js:299` `openEditor` (loads `ai_status`, then `request('list_checks')` :305, opens `openModal` size `lg`, submit "Create workflow"/"Save changes"); `refreshEditor` :284 re-renders the body from the form on `data-action="automation-form"` / `automation-kind` changes, restoring focus/scroll; `save` :247.
- Consumers: `toAutomation`/`duplicateDraft` also used by `duplicate` :219; `draftFromAutomation`/`newAutomationDraft` by templates (`WORKFLOW_TEMPLATES` :105, `TEMPLATES` :180) and the list rows; tests `ui/test/automations.test.mjs` (~30 `automationEditor` assertions), browser `ui/test/browser/workspace-e2e.mjs:587,3282,3347` and `automations-v2-checks.mjs`.

**Purpose B: turn plain words into a workflow (AC2, AC7).** None found. Searched "Describe", "Build steps", "describe it", builder/schema names in `ui/` and `src-tauri/src`. Closest: templates (static), and the Decide/extract runs (`prompts.rs` `OUTCOME_SYSTEM` :259, `EXTRACT_SYSTEM` :291) which consume, not produce, a workflow. Parent D15 says this story supersedes the unapproved Flows "Describe it" part.

**Purpose C: rewrite a user's text with AI, user keeps the choice (AC4).** Nearest mechanisms, all for reply drafts:
- `ai_draft` with `revise` (`ai_jobs.rs:493`, `REVISE_RULE`/`DRAFT_REVISE_RULES` `prompts.rs:177,181`), quick revisions `draft-state.js:94` `QUICK_REVISIONS`, and `wordDiff(before, after)` `draft-state.js:100` (word LCS diff, null above 4M cells). These are queued jobs tied to a `message` source (`queue_ai_job` :508 requires `sourceId` of a message record, needs Microsoft login).
- `applyDraftResult`/`restoreText` (`draft-state.js:294,300`) handle not overwriting a dirty reply box.
- "✦ Help me write": none found.

**Purpose D: run a small tool-free Claude call from the UI and wait for the answer.**
- Synchronous, read-style ops (no operation id, no revision fence) answered in `Core::request` before the mutation lock: `ai_test` (`workspace/ai.rs:286`, `mod.rs:1083`) and `skill_learn_voice` (`twin/digest.rs:3218`, `mod.rs:1092`). Pattern: `self.route(Purpose)` (`ai.rs:150`) → `RunSpec{purpose, system, input, schema: Some(prompts::schema(..)), timeout, cap_usd: None, staging_root, folder: None}` → `self.runner.run(spec, &profile, self.ai_cancel.child_token(), ..)` → `record_ai_run` ledger → parse structured output, `InvalidOutput` on empty. UI calls it with `store.query('skill_learn_voice', …)` (`automations-controller.js:876`) and shows the result in a review modal before any save ("does not mutate until saved", test `digest.rs:4498`).
- Queued jobs: `run_claude`/`run_claude_reported` (`ai_jobs.rs:868,888`) for `ai_draft`, `ai_summarize`, `automation_run`, `meeting_notes`; dispatched in `mod.rs:974-980`.
- Tool-free: `ai/command.rs:142-157` — with `spec.folder == None` every run gets `--tools ""`, `--strict-mcp-config` with empty MCP, `--setting-sources ""`, `--safe-mode`. Test `checks.rs:435 extract_is_tool_free_and_reads_trigger_only`.
- Routes: `Purpose` enum `models.rs:303` = MailDraft, ChatDraft, Summary, Automation, Plugin, Meeting. `chosen_profile` → `needs_choice` when unset (`ai_jobs.rs:527`); UI has `ensureClaudeChoice` (`automations-controller.js:204`).
- Job priorities (queued only): `repository.rs:1708-1726` `claim_ready` — notifications first, person-asked work (drafts, summaries, one meeting's notes) second, batch notes third, background (`automation_run`, `twin_reply`, auto notes) last; Claude jobs at most 2 running, at most 1 background. Sync ops bypass this queue.

**Purpose E: resolve a named person/sender/check to a real identity (AC3).**
- No contacts/people sync: no `/me/people`, `/contacts` or `person` record kind (searched `graph.rs`, `repository.rs`, `mod.rs`).
- Data in the snapshot that carries names+addresses: `message` records `from`, `fromAddress`, `to`/`cc` arrays of Graph `emailAddress{name,address}` (`graph.rs:1930`); `event` records `organizer`, `attendees[{name,address,type,response}]` up to 50 (`graph.rs:1880-1892`); `catalog` id `chats` members `{userId, displayName}` only, no email (`graph.rs:2235-2240`); `s.connection` (`displayName`, `userId`, email).
- UI helpers: `namedChats(s)` `view-automations.js:928` (chat labels from catalog + message senders); `senders(d)` in `ui/workspace/twin-model.js:180` extracts lower-case sender emails/ids from a message.
- Checks: `list_checks` (`plugins/commands.rs:137`) returns `{checks:[{plugin,id,label,input:{name,description}}]}` (fixture `ui/test/fixtures/contract/plugins-list-checks.json`).
- Mention email validity enforced natively: `validate` `rules.rs:903` via `actions::address`.

**Other touched code.** `ui/workspace/workspace.css` (243 `ws-auto*` rules; tokens `--ws-accent` :23/:81, `--ws-text`, `--ws-card`, `.ws-spinner` :379); `src-tauri/src/workspace/automations/engine.rs:743` save handler.

### Decisions Already in the Code
- Save path: `automation_save` → `serde_json` into `Automation` → `a.normalize()` (`rules.rs:507`) → `validate` (`rules.rs:670`) → id from operation id when empty (`engine.rs:743-760`). The editor relies on native for most validation ("everything else the backend checks", `view-automations.js:1576`).
- `enabled` defaults: `Automation::default` `enabled: true` (`rules.rs:336`); `draftFromAutomation` sets `enabled: a.enabled !== false` (:1434), so `newAutomationDraft` starts **on**; only `duplicateDraft` (:1475) forces off. The create toast already handles an off record (`automations-controller.js:325`).
- Today card is added at save only when `a.enabled && a.deliver.today && !was_on` (`engine.rs:774`); the `AutomationToggle` branch (`engine.rs:~833`) is the other place.
- Outcomes exclude old reply fields and `report` (`rules.rs:878-887`); `sendMode` must be `ask_approval` (:896); outcome ids unique; mention email must pass the address check; checks ≤3, unique, unique id across plugins, only with outcomes (:916-944). No check found that outcomes require a `mail_from` trigger. `validate` requires a non-empty `prompt` for every workflow (:678).
- `recipientFilter`/`keywordScope` only on `mail_from` (both `eventTrigger` :1565 and native).
- Editor re-renders from FormData (not from a JS state object); hidden fields carry non-visible state (outcomes JSON, ref dirs, template id).
- UI writes go through injected `mutate`; plugin calls through injected `request` (`automations-controller.js:89`, test :267); new controls use `data-action` with the `automation` prefix (architecture guide R4).
- Sync AI ops use `cap_usd: None` and the route of an existing `Purpose`; `skill_learn_voice` reuses MailDraft/ChatDraft rather than a new purpose.

### Task Statements Checked Against the Code
- "Children 1 and 2 added recipientFilter/keywordScope, outcomes[], checks, list_checks, read-only outcomes and a minimal Checks toggle" — holds (`rules.rs:46-56,296-323`, `view-automations.js:1447-1467,1813-1873`, `plugins/commands.rs:137`).
- "Workflows are not released yet, so it can change shape freely" (story Context) — unverified in code; `WORKFLOW_TEMPLATES`, the list, Run log and Today card all read `automation` records today.
- "how tool-free Claude runs are made from the UI (ai_jobs.rs …)" — partly contradicted: `ai_jobs.rs` jobs need a message `sourceId`; UI-initiated wait-for-answer runs are the read-style ops `ai_test`/`skill_learn_voice` (Purpose D).
- "synced people" for AC3 — contradicted: no people/contacts store exists; only names/addresses embedded in message, event and chat-catalog records (Purpose E).
- AC5 "runs as today" — keeps the existing schedule/read/deliver path (`toAutomation` schedule branch, `read.chats`, `deliver.today`) in place.
- AC6 "newly saved workflow starts switched off" — contradicted by current default (new drafts `enabled: true`, `rules.rs:336`, `view-automations.js:1434`); the Today-card-on-save rule depends on `enabled`.
- Mockup B lists a "Do" step after Outcomes ("→ one card per outcome → Do", simple flow "Do (a card on Today)"); AC1's list ends at Outcomes.

### Consumers of Changed Contracts
- `automationEditor` / `editorDraft` / `draftFromAutomation` / `toAutomation` field names (`auto-*`): `automations-controller.js` (openEditor, refreshEditor, save, duplicate), `ui/test/automations.test.mjs`, `ui/test/automations-controller.test.mjs`, `ui/test/browser/workspace-e2e.mjs` (selectors + saved payload at :3282/:3347), `automations-v2-checks.mjs`.
- `FIELD_IDS`/`ERROR_FIELDS` ids: `errorTarget` → openEditor focus/scroll (:317-320).
- `checksSection`/`outcomesSection`: only `automationEditor`.
- `Automation` record shape: unchanged by research; consumers include `engine.rs`, `run.rs`, contract fixtures `automation*.json`.
- `Operation` enum (`models.rs:84`): adding a variant touches `Core::request` dispatch and contract fixtures if a response shape is introduced.

### Architecture and Layers Affected
- UI view: `view-automations.js` editor section (:1407-2010). UI controller: `automations-controller.js` editor (:277-339). UI model helpers: `draft-state.js` (wordDiff, provider labels).
- Native request layer: `workspace/mod.rs` `Core::request` read-style branch; `workspace/models.rs` `Operation`, `Purpose`.
- Native AI: `ai/command.rs` RunSpec, `workspace/ai.rs` route/ledger, `workspace/prompts.rs` system/schema constants.
- Native validation: `automations/rules.rs` normalize/validate, `automations/engine.rs` save.

### Integration Points
- `store.query` / `store.mutate` → `invoke('workspace_request')` (`ui/workspace/store.js`), `require_main_frame` first.
- Plugins: `plugins_request list_checks` via injected `request`.
- Claude CLI via `ClaudeRunner` (`self.runner`), `FakeRunner` in tests.

### Patterns and Conventions
- Pure string-template views with `e()` escaping, `field`, `select`, `textInput`, `textArea`, `toggle`, `checkbox` helpers; `shownIf` to keep hidden values.
- Read-style AI op: route → RunSpec with JSON schema constant in `prompts.rs` → runner → `record_ai_run` → parse → `InvalidOutput`.
- Untrusted text into prompts through `prompts::sanitize_line`/`sanitize_text` and `QUARANTINE_RULE` (`prompts.rs:47`).
- Review-before-save modal (learn voice → review → save).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md` — Request flow R1-R3 (read-only ops before the mutation lock), Patterns R1/R4 (`store.mutate`, `data-action` prefixes), "A workspace operation" example (:307).
- `.ai-run/guides/testing/testing-patterns.md` — node tests, contract fixtures (:194), browser E2E (:200), `WORKSPACE_E2E_ONLY`.
- `.ai-run/guides/quality-gates.md` — `make test` runs both halves.
- Parent story `docs/stories/2026-12-14-budget-request-flow/story.md` D1, D6, D7, D10-D16.

### Architectural Decisions
- D6: "✦ Help me write" on every free-text field and "Describe the flow" fills all steps in one pass; multi-turn next.
- D7: Option B pipeline, only steps in use, "+ Add step", Describe box above.
- D13: @mentioned person fixed by the user in the outcome, never from the mail or run output.
- D15: this story supersedes the Flows "Describe it" part.
- AGENTS.md: Claude only through `ClaudeRunner`; tests use `FakeRunner`; regenerate contract fixtures after a response shape change.

### Derived Conventions
- Comments cite spec/story items (`AC11`, `DESIGN item 9`, `NG2`) next to the code they justify.

---

## 4. Testing Landscape

### Existing Coverage
- `ui/test/automations.test.mjs` (1,527 lines): editor HTML, draft round-trips, `toAutomation`, `fieldForError`, run log, checks display.
- `ui/test/automations-controller.test.mjs` (780 lines): harness with injected fakes; `list_checks` through `request` (:267).
- `ui/test/ai-draft.test.mjs`: draft-state helpers incl. revise/wordDiff.
- Rust: `rules.rs` validate tests (:1851-2197), `ai.rs:578` ai_test with FakeRunner, `digest.rs:4498` learn voice no-mutate, `checks.rs:435` tool-free extract.
- Browser: `workspace-e2e.mjs` mock answers `automation_save` (:587); `automations-v2-checks.mjs`.

### Testing Framework and Patterns
- `node --test` (`ui/test/*.test.mjs`), `cargo test` in `src-tauri/`; `FakeRunner::new(vec![Ok(..)])` / `FakeRunner::gated` for Claude; contract fixtures via `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`; Playwright run by hand outside the sandbox.

### Coverage Gaps
- No tests for any builder or rewrite op (none exists).
- No test asserts the `enabled` default of a new workflow.
- `errorTarget` has no mapping for `outcomes`/`checks` fields.

---

## 5. Configuration and Environment

### Environment Variables
- `UPDATE_CONTRACT_FIXTURES`, `PLAYWRIGHT_CORE`, `WORKSPACE_E2E_ONLY` (tests only). None in the feature path.

### Configuration Files
- `settings.ai` (`AiSettings{defaultProfile, routes: Purpose→Route}`, `models.rs:324`) governs which profile runs.

### Feature Flags and Deployment Concerns
- None found. Outcome "Send automatically" is shown disabled (`OUTCOME_SEND_MODES`), native rejects it.

---

## 6. Risk Indicators

- Speculative: no people/contacts store exists; AC3 resolution can only draw on names/addresses inside message, event and chat-catalog records (Purpose E); chat members carry no email.
- No existing builder or rewrite op; nearest sync pattern is `skill_learn_voice`/`ai_test` (Purpose D). Rewrite mechanism for reply drafts (`ai_draft revise`) is source-bound and queued (Purpose C).
- No `Purpose` route for an editor helper; existing sync ops borrow MailDraft/ChatDraft or a test purpose.
- AC6 conflicts with current defaults (`enabled: true` in `rules.rs:336` and `draftFromAutomation`); Today card is added at save only when enabled (`engine.rs:774`).
- Editor is form-driven (FormData round-trip, hidden fields); a builder result filling every step must pass through `editorDraft`/`refreshEditor` or replace that model; `auto-*` ids are pinned by ~30 node assertions and browser checks.
- `errorTarget` cannot place `outcomes`/`checks` validation errors at a field today.
- Mockup B includes a "Do" step not named in AC1.
- `validate` requires a non-empty `prompt` for every workflow, including outcome workflows.
- view-automations.js is 2,010 lines; editor section ~600.

---

## 7. Summary for Complexity Assessment

The change sits in two layers. UI: the workflow editor (`automationEditor` and its draft model in `ui/workspace/view-automations.js`, ~600 lines) and its controller (`openEditor`/`refreshEditor`/`save` in `automations-controller.js`). Today the editor is one long modal form, rebuilt from FormData on each change. Hidden fields carry state that is not shown. Outcomes are read-only and Checks is a minimal toggle. Native: tool-free Claude calls that the window waits on. The codebase already has this pattern in the read-style ops `ai_test` and `skill_learn_voice`: route → RunSpec with a schema constant in `prompts.rs` → `runner.run` → ledger → parse, with `--tools ""` always applied for non-folder runs. The queued `ai_jobs.rs` path is tied to a message source and is not that pattern. Saving stays on `automation_save` → `normalize` + `validate`, which already enforces the outcome, mention-email and check rules.

Novelty: nothing in the product turns plain words into a workflow or offers a "Help me write" for arbitrary text. The nearest pieces are reply-draft revision (`ai_draft revise`, `wordDiff`) and the review-before-save flow of Learn my voice. There is no people or contacts store. Names and addresses exist only inside message (`from`, `fromAddress`, `to`, `cc`), event (`attendees`, `organizer`) and chat-catalog (`members` without email) records. Checks resolve against `list_checks`.

Tests: strong node coverage of the editor's HTML and draft round-trips (~30 assertions on `auto-*` ids), a controller harness with injected fakes, Rust validation tests, and `FakeRunner` tests for sync AI ops. The browser mock answers `automation_save`. There are gaps around a new editor shape and any new op, and no test asserts the new-workflow `enabled` default, which AC6 reverses. Key risks: AC6 against current defaults and the Today-card-on-save rule, AC3 with no contact store, the form-driven editor model against a pipeline layout, the missing error-field mapping for outcomes/checks, and the "Do" step in the mockup that AC1 does not name.

---

## 8. External References

- `docs/superpowers/tasks/2026-12-15-workflow-editor-ai/story.md` — resolved. AC1-AC7 as quoted in Section 1; Context: "The workflow editor today is one long dialog form; Workflows are not released yet, so it can change shape freely"; Size M (18/36), sdlc-standard.
- `docs/stories/2026-12-14-budget-request-flow/story.md` — resolved. D1: building blocks in the editor; chat builder and Claude-facing API next. D6: "'✦ Help me write' on every free-text field and 'Describe the flow' that fills all steps in one pass; multi-turn chat comes next". D7: "Option B, a step pipeline showing only the steps in use, with '+ Add step' and the Describe box above". D13: the @mentioned person is fixed by the user in the outcome and never taken from the mail or the run's output.
- `docs/stories/2026-12-14-budget-request-flow/mockup-options.html#q1-b` — resolved. "'Describe the flow' on top … '✦ Build steps' fills the pipeline below (When → Match → Read → Check → Decide → one card per outcome → Do). Only the steps in use are shown; '+ Add step' between steps adds a Check, Outcomes or Read. Each step shows a one-line summary; click it to edit it in place. '✦ Help me write' sits by every free-text field; the 'All good' reply instruction shows it open. In When, pick Schedule to see days, time and 'every N min until'."
- `#q1-b-daily` — resolved. "A short workflow stays short: When (weekdays 09:00) → Read (Teams chats) → Do (a card on Today). No Match, Check or Outcomes until you add them."
