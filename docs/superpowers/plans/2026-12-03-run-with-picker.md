# "Run with" picker Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a person choose the profile and model for a draft, meeting notes or an Ask question where they start it, either once or for all jobs of that kind.

**Architecture:**
- Native: `ai_draft`, `meeting_notes` and `ask_start` accept an optional `run: {profile, model}`. It is validated, stored in the job payload, and overlaid on the route at resolve time, keeping the row's fallback, the same way an automation pin is.
- Window: one shared pure control (`run-with.js` model and view) is used by the Draft options popover, the Make notes form and the Ask page box. "All of that kind" saves the route through the existing Settings › AI save.

**Tech Stack:** Rust (Tauri v2) in `src-tauri/`, plain ES modules in `ui/`, node:test, Playwright browser sets, `make tour`.

**Spec:** `docs/superpowers/specs/2026-12-03-run-with-picker-design.md`

## Global Constraints

- **Git:**
  - Local commits only: no push, PR, branch or worktree.
  - No `git reset`, `stash`, `clean`, `checkout --`, `restore` or amend.
  - Stage files by name.
  - Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Name rule:** run the forbidden-name grep given in your dispatch before every commit. It must print nothing.
- **Copy (exact):**
  - "Run with: <Profile> · <Model>"
  - "Default for <job>"
  - "Profile default"
  - "Use for:", "This time", "All mail drafts", "All chat drafts", "All meeting notes", "All Ask answers"
  - "Harness: Claude Code"
  - the run-log word "chosen"
  - Statuses and "(not ready)" reuse Settings › AI's copy.
- **Native contract:**
  - Optional `run: {profile, model}` on `ai_draft`, `meeting_notes` and `ask_start`. An empty or absent `model` means the profile default.
  - An invalid value gets a `validation` error with `field: "run"`, before anything is written.
  - The payload key is `run`.
  - Regenerate the contract fixtures and commit the JSON (see `.ai-run/guides/testing/testing-patterns.md`).
- **Project rules:**
  - Claude runs go through `ClaudeRunner`, and tests use `FakeRunner`.
  - Workspace changes go through the store's `mutate`.
  - Statuses come from detection (`ai_status`), never a paid call.
- **Unchanged:** automations, Summarize, voice, plugins, the menu's Ask field and the ✦ quick draft link.
- **Test data:** use invented people.
- **Builds and tests:**
  - Raw cargo runs from `src-tauri/` (`~/.cargo/bin/cargo`).
  - Browser sets: `PLAYWRIGHT_CORE=$(ls -d ~/.npm/_npx/*/node_modules/playwright-core | head -1) WORKSPACE_E2E_ONLY=<set> node ui/test/browser/workspace-e2e.mjs`.

## Review Focus

1. **A chosen profile that stops being ready between opening the picker and Draft:** the run falls back as the row says, and the run log records `fallbackFrom` and "chosen". Pinned in Task 1, Step 1.
2. **"This time" never changes Settings › AI:** after a one-off draft, `ai_status` and `settings.ai.routes` are byte-identical. Pinned in Task 1, Step 1 and Task 3, Step 1.
3. **Typed text survives opening and closing the control:** the draft instructions, the notes wishes and the Ask question. Pinned in Task 3, Step 1.
4. **A model that isn't offered** (a stale list) is refused natively with `field: "run"`, and the window shows the error inline. Pinned in Task 1, Step 1 and Task 3, Step 1.
5. **Batch "Make notes for N"** ignores the picker and uses the route: no `run` is sent. Pinned in Task 3, Step 1.

---

### Task 1: Native — an optional `run` on three requests

**Files:**
- Modify:
  - `src-tauri/src/workspace/ai.rs` (a helper `chosen(settings, key, run) -> AiSettings` or equivalent beside `pinned()` in `automations/run.rs`; move the shared overlay so both use it)
  - `src-tauri/src/workspace/ai_jobs.rs` (`ai_draft` request and `run_ai_draft` resolve, ~285–305)
  - `src-tauri/src/workspace/meetings/notes_ops.rs` (request) and `notes_job.rs:~400` (resolve)
  - `src-tauri/src/workspace/ask/ops.rs` (`ask_start`, and the resolve at ~588)
  - the run-ledger entry, to add `chosen: true` where the run log is written
- Test: the existing test modules of those files, and the contract fixtures

**Interfaces:**
- Produces:
  - The requests accept `run: {profile: string, model?: string}`.
  - The job payload carries `run`.
  - The ledger entry has `chosen: true` when `run` was given.
  - Errors: `validation` with `field: "run"`.

- [ ] **Step 1: Write the failing tests**

Use `FakeRunner` and invented content.
- `a_draft_with_run_uses_that_profile_and_model`
- `a_draft_with_run_and_no_model_uses_the_profile_default`
- `run_with_an_unknown_profile_is_refused_on_field_run_and_writes_nothing`
- `run_with_a_model_the_profile_does_not_offer_is_refused`
- `a_chosen_profile_not_ready_at_run_time_falls_back_by_the_row_and_records_fallbackFrom_and_chosen`
- `run_never_changes_settings`: settings JSON before equals after.
- The same "uses that profile" test for `meeting_notes` and for `ask_start`, including an Ask follow-up.
- `no_run_resolves_by_the_route_as_before`

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && ~/.cargo/bin/cargo test --lib run_` (and the module names). Expected: FAIL.

- [ ] **Step 3: Implement**

- Parse and validate `run` in each request handler, against `self.profiles.profiles()` and each profile's `models`.
- Store `run` in the payload.
- In each resolve caller, overlay it with the shared helper.
- Set `chosen` in the ledger.

- [ ] **Step 4: Regenerate the fixtures and run the gates**

Run:
- `cd src-tauri && ~/.cargo/bin/cargo test --lib contract_fixture`: regenerate as the testing guide says, then expect none stale.
- `make check`, which includes `npm test`. The window doesn't send `run` yet, so nothing in the window should break.

- [ ] **Step 5: Commit**

`feat(ai): an optional run profile and model on drafts, meeting notes and Ask`

### Task 2: Window — the shared "Run with" control (pure)

**Files:**
- Create: `ui/workspace/run-with.js` (model and view, pure). Test: `ui/test/run-with.test.mjs`

**Interfaces:**
- Consumes:
  - `ai_status` profiles (`{id, provider, state, models, defaultModel}`)
  - `settings.ai`
  - `settings-ai.js` helpers `providerLabel`, `profileName`, `modelLabel`, `routeState`, `nextAiSettings`, by import
- Produces:
  - `runChoice(settings, profiles, purpose, pick) -> {label, status, profileOptions, modelOptions, use, run}`. Here `pick = {profile, model, use: 'once'|'all'}` and `run` is the request value: `null` for "Default for <job>".
  - `runWithControl(choice, {id, open, jobLabel, allLabel}) -> html`
  - `routeSave(settings, purpose, pick) -> nextAiSettings` for "All of that kind"

- [ ] **Step 1: Write the failing tests**

- **The closed label:**
  - With no pick it shows the route resolved now, e.g. "Run with: Claude Code · Profile default".
  - A fallback shows the "Using fallback" chip.
- **The options:**
  - The profile options list "Default for mail drafts" first, then every profile, with "(not ready)" on those that aren't ready.
  - The model options are "Profile default" plus the chosen profile's models.
  - Changing the profile resets an unoffered model to "Profile default".
- **Use for:**
  - "This time" gives `run` and leaves `routeSave` unused.
  - "All mail drafts" gives `routeSave` equal to `nextAiSettings` with only `routes.mail_draft` changed.
- **"Harness: Claude Code"** is in the open markup.
- **Escaping:** profile and model names are escaped.

- [ ] **Step 2: Run them to see them fail**

Run: `node --test ui/test/run-with.test.mjs`. Expected: FAIL (the module doesn't exist).

- [ ] **Step 3: Implement `run-with.js`** with the existing select, radio and chip classes.

- [ ] **Step 4: Run the tests**

Run: `npm test`. Expected: 0 failed.

- [ ] **Step 5: Commit**

`feat(ai): a shared Run with control for profile and model`

### Task 3: Wire the control into Draft options, Make notes and the Ask box

**Files:**
- Modify:
  - `ui/workspace/view-reply-parts.js` (`draftPopover`), `ui/workspace/app.js` (draft popover state and `startDraft`), `ui/workspace/draft-state.js` (`draftRequest` gains `run`)
  - `ui/workspace/view-meeting-tabs.js` (`makeNotesForm` side column), `ui/workspace/meetings-controller.js` (`makeNotes`)
  - `ui/workspace/view-ask.js` (`box`), `ui/workspace/ask-controller.js` (send)
  - `ui/workspace/workspace.css`
  - `ui/workspace/tour/script.js` (one new stop per place, after T90)
- Test:
  - unit tests: `ui/test/view-ask.test.mjs`, `ui/test/ask-controller.test.mjs`, the draft popover and meetings controller tests
  - browser checks: `ui/test/browser/reply-checks.mjs`, `meetings-checks.mjs`, `ask-checks.mjs`, plus the browser mock (accept `run`, refuse an unoffered model with `field: "run"`)
  - guides: `.ai-run/guides/architecture/architecture.md` and `testing-patterns.md` (one line each)

**Interfaces:**
- Consumes:
  - Task 1's `run` request field and its `field: "run"` error.
  - Task 2's `runChoice`, `runWithControl` and `routeSave`.

- [ ] **Step 1: Write the failing tests**

In each of the three places, in both views:
- **The control:** it shows the route label. Opening it keeps the typed instructions, wishes or question.
- **This time:** choosing a profile and model, then Draft, Make notes or Ask, sends `run` once.
  - The next start sends no `run`.
  - `ai_settings_save` is never called.
- **All of that kind:** "All meeting notes" calls the Settings › AI save with only `routes.meeting` changed, then sends no `run`. Settings › AI then shows the new row.
- **An unoffered model:** a native `field: "run"` refusal shows inline next to the control.
- **Batch:** "Make notes for N" sends no `run`.
- **The menu field and the quick draft link:** the menu's Ask field and the ✦ quick draft link send no `run`.

- [ ] **Step 2: Run them to see them fail**

Run: the unit files, then the browser sets `reply`, `meetings` and `ask`. Expected: the new checks FAIL.

- [ ] **Step 3: Implement**

- Hold the pick in each place's existing transient view state, the one that already holds the popover or form values.
- Pass `run` only when "This time" has a pick.
- For "All", call the Settings › AI save path, then start without `run`.
- Add the three tour stops, with titles naming the place.

- [ ] **Step 4: Run the gates and the tour**

Run:
- `npm test`
- the browser sets `reply`, `meetings`, `meetings-view`, `ask`, `compact`, `layout`, `parity` and `ai-routes`
- `make tour`

Expected: 0 failed apart from known, named flakes, and every tour stop passes.

- [ ] **Step 5: Commit**

`feat(ai): Run with in Draft options, Make notes and the Ask box`
