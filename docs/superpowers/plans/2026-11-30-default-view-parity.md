# Default View Parity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Before each task, read `AGENTS.md` and the guides it names for that work.

**Goal:** With default settings, Connect looks and works like `workspace-app` at `ea5d251`. Compact keeps this branch's screens. Ask, ⌘N and the menu-bar count are off until turned on.

**Architecture:** `viewOf(settings)` picks the screen. The original Meetings and reply screens return as separate view modules that share controllers and native operations with Compact. A small reply gate remembers any switch to Default during a send, and one sender checks it before each confirm. Ask and the menu-bar count keep their existing switches, with the defaults changed to off. Only quick capture gets a new switch. A fixture captured from the baseline's own `ui/` checks that Default matches it.

**Tech Stack:** Rust (Tauri v2), `cargo test`; vanilla JS ES modules, `node:test`; Playwright (`playwright-core`) against the mocked bridge.

**Spec:** `docs/superpowers/specs/2026-11-30-default-view-parity-design.md`

## Global Constraints

- **Branch:** stay on `feat/workspace-next`. Don't push or edit PR #91. Make one commit per task, with the commit attribution trailer current when you commit. Never touch `.codemie/codemie-cli.config.json`. Stage files by name.
- **Baseline:** `ea5d251`. Read it with `git show "ea5d251:<path>"`. Port single functions and rules; never restore a whole file.
- **View:** screens use only `viewOf(settings)`. Only the reply gate also uses the requested view.
- **Compact** must not change, apart from Ask, quick capture and the menu-bar count being off by default.
- **Automations:** the page, its editor and Today's automations card keep this branch's version in both views. There is one template list.
- **Sending:** in Default, only "Send reply" in Review & send may call `action_confirm` for a reply. Never send to a real account.
- **Default after a send:** the text and saved draft stay, Restore is cleared, and the toast shows. Recipients aren't marked "(new)". Return cancels the dialog.
- **Defaults:** `askInMenu: false`, `menuBar.replies: false`, `captureEnabled: false`. Only `captureEnabled` is new. Don't add another Ask or menu-bar switch, or a migration. Saved values stay as they are.
- **Code:** views stay pure, text from outside goes through `e()`, and workspace writes go through `mutate`. Native response changes regenerate the contract fixtures.
- **Private names:** don't name or read any other assistant project in code, docs or commits.
- **Real desktop:** no clicks on the real desktop. `make tour` is allowed because its window stays invisible and unfocused.

**Commands** (zsh; `npm`, `node` and `make` run from the repo root)

```zsh
export PATH="$HOME/.cargo/bin:$PATH"
export PLAYWRIGHT_CORE="$HOME/.npm/_npx/e41f203b7505f1fb/node_modules/playwright-core"
(cd src-tauri && cargo test <filter>)                 # RUST <filter>
node --test ui/test/<file>.test.mjs                   # JS <file>
WORKSPACE_E2E_ONLY=<set> node ui/test/browser/workspace-e2e.mjs   # E2E <set>, outside the sandbox
(cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures)   # FIXTURES
```

"PASS" means exit code 0. Until Task 10, the `compact C0` size check may fail, because `default-sizes.json` is re-recorded only after parity passes. Report it by name and allow no other new failure. The known failures are `ai::profiles::tests::detects_native_and_codemie_states_and_caches`, layout E1 and Today's "Draft reply … label shows on hover". Rerun a flaky check once and report both results.

## Review Focus

Each line has a test in the task named:

1. A review opened from a Compact send has expired: native's message shows, the text stays, and nothing is sent or retried (Task 6).
2. Saving the reply fails during a view change: the text appears in the other view's box and the error shows (Task 7).
3. The saved v1 Meetings layout is damaged or names unknown sections: Meetings opens with the designed layout, and v2 doesn't change (Task 5).
4. Ask is turned off on its page while Today is hidden: the first visible page opens, not Today (Task 3).
5. "By date" is saved, then the user changes view or provider: each combination shows an available view and keeps the saved choice (Task 8).

## File Structure

| File | Responsibility |
|---|---|
| `ui/test/browser/parity-checks.mjs` (new) | captures screens and compares them with the baseline |
| `ui/test/browser/parity-allowed.mjs` (new) | named differences the spec allows |
| `ui/test/fixtures/default-parity.json` (new) | records captured from `ea5d251` |
| `ui/workspace/view-meeting-sections.js` (new) | Default's Meetings page, header, menu and sections |
| `ui/workspace/view-meeting-tasks.js` (new) | Default's Tasks section |
| `ui/workspace/reply-gate.js` (new) | remembers a switch to Default during a send |
| `ui/workspace/reply-send.js` (new) | the one reply send flow, with its dependencies passed in |
| `ui/workspace/view-reply-default.js` (new) | Default's message actions and reply form |
| `src-tauri/src/workspace/{models,mod,menu_bar}.rs`, `ask/mod.rs` | new defaults, the quick capture setting, the plain menu-bar icon |
| `ui/workspace/{app,ask-model,shell,settings-layout}.js` | feature switches, choosing the screen, wiring |
| `ui/workspace/{meetings-controller,meetings-model,view-meetings,view-meeting-tabs}.js` | navigation for each view, shared exports |
| `ui/workspace/{view-inbox,view-today,today-edit-view,tasks-dates-model,view-tasks,menu-bar,view-settings,view-settings-meetings}.js` | the remaining differences between views |
| `ui/workspace/workspace.css` | original rules, under `#workspace-app[data-view="default"]` when Compact uses the same class |

---

### Task 1: Merge the baseline

**Files:**
- Modify (conflicts): `ui/workspace/draft-state.js`, `ui/workspace/view-meeting-tabs.js`, `ui/test/workspace.test.mjs`, `ui/test/ai-draft.test.mjs`
- Commit: the spec and this plan

- [ ] **Step 1:** Run `git status --short`. Expected: only the spec and this plan. Stop if anything else is changed. Commit both as `docs: default view parity design and plan`.
- [ ] **Step 2:** Run `git fetch origin workspace-app`, then `git rev-parse origin/workspace-app`. If it isn't `ea5d251…`, still merge `ea5d251` and report the newer commits. Run `git merge --no-ff ea5d251 -m "merge: workspace-app into feat/workspace-next"`. Expected: conflicts in the four files above.
- [ ] **Step 3:** Resolve them by keeping both sides. Keep this branch's "AI" wording and fallback behaviour, plus the baseline's named CLI error and "Update CodeMie" action. Keep every test from both sides. If both sides changed the same label, use this branch's label.
- [ ] **Step 4:** Run `npm test` and `RUST ai::stream`. Expected: PASS, including the baseline's new tests. Run `git diff --check`. Expected: no output.
- [ ] **Step 5:** Stage the four files and finish the merge with `git commit --no-edit`. Check that `git merge-base --is-ancestor ea5d251 HEAD` exits 0.

---

### Task 2: Capture the parity baseline

**Files:**
- Create: `ui/test/browser/parity-checks.mjs`, `ui/test/browser/parity-allowed.mjs`, `ui/test/fixtures/default-parity.json`, `ui/test/parity.test.mjs`
- Modify: `ui/test/browser/workspace-e2e.mjs` (the served `UI` folder and the list of check sets)

**Interfaces:**
- Produces:
  - `compareRecords(base, now, allowed) -> { failures: string[], unused: string[] }`
  - `ALLOWED: Array<{ id: string, reason: string, screens: string[], drop?: (row, side: 'base'|'now') => boolean, boxes?: false }>`
  - `E2E parity`, and `PARITY_SCREENS=a,b`, which compares only those screens
  - `PARITY_UI=<dir>`, which serves another `ui/` folder while the harness, mock and fixture data stay this branch's
  - `PARITY_WRITE=ea5d251`, which writes the fixture
- A row is `{ tag, role, name, action, text, box: [x, y, w, h] | null }`. `box` is set for sections, headings, rows, forms, buttons and fields, and rounded to whole pixels.

- [ ] **Step 1: Write failing tests** in `parity.test.mjs`:

```js
const row = (text, box = [0, 0, 10, 10]) => ({ tag: 'button', role: 'button', name: text, action: 'x', text, box });
test('a changed text, control or box fails and names its screen', () => {
  for (const now of [[row('B')], [{ ...row('A'), action: 'y' }], [row('A', [0, 0, 11, 10])]])
    assert.match(compareRecords({ 'inbox@1440/dark': [row('A')] }, { 'inbox@1440/dark': now }, []).failures.join(), /inbox@1440\/dark/);
});
test('a missing screen fails', () => assert.equal(compareRecords({ 'today@1000/light': [] }, {}, []).failures.length, 1));
test('an allowed row passes only on its own screens', () => {
  const allow = [{ id: 'new', reason: '§ 9', screens: ['today'], drop: (r, side) => side === 'now' && r.text === 'New' }];
  assert.deepEqual(compareRecords({ 'today@1000/light': [] }, { 'today@1000/light': [row('New')] }, allow), { failures: [], unused: [] });
  assert.equal(compareRecords({ 'inbox@1000/light': [] }, { 'inbox@1000/light': [row('New')] }, allow).failures.length, 1);
});
test('an allowance that matches nothing is reported', () => {
  assert.deepEqual(compareRecords({}, {}, [{ id: 'old', reason: '§ 9', screens: ['today'], drop: () => true }]).unused, ['old']);
});
```

- [ ] **Step 2:** Run `JS parity`. Expected: FAIL, module not found.
- [ ] **Step 3: Implement.** Use `FIXED_NOW`, the light and dark themes, and widths 1000, 1440 and 1680. Navigate only by hash and by clicks on controls both versions have. Settings pass no `view` and none of the new keys. Capture these screens:
  - `menu`, `today`, `today-customize`, `inbox-mail`, `inbox-chat`
  - `meeting-notes`, `meeting-transcript`, `meeting-tasks`, `meeting-files`, `meeting-no-notes`, `meeting-upcoming`
  - `tasks-board`, `tasks-list`, `calendar`, `analytics`
  - `automations-empty`, `automations-list`, `automations-gallery`, `automations-editor`
  - one `settings-<tab>` for each tab in the baseline's Settings menu, including `settings-microsoft`

  Store each different record once, by its SHA-256 hash, with a map from `<screen>@<width>/<theme>` to that hash. Add `"commit": "ea5d251"` at the top of the file. The writer refuses to run unless `PARITY_UI` is set and isn't this checkout's `ui/`, and `PARITY_WRITE` is `ea5d251`. Keep fixture data readable by both versions: add no branch-only records. For branch-only automations, use the same original automation on both sides.
- [ ] **Step 4:** Run `JS parity`. Expected: PASS.
- [ ] **Step 5:** Capture from the baseline:

```zsh
D=$(mktemp -d); git archive ea5d251 ui | tar -x -C "$D"
diff <(git show "ea5d251:ui/workspace/app.js") "$D/ui/workspace/app.js"   # no output
PARITY_UI="$D/ui" PARITY_WRITE=ea5d251 WORKSPACE_E2E_ONLY=parity node ui/test/browser/workspace-e2e.mjs
PARITY_UI="$D/ui" WORKSPACE_E2E_ONLY=parity node ui/test/browser/workspace-e2e.mjs
```

Expected: the second run compares the baseline with itself and passes with an empty `ALLOWED`. If it doesn't, fix the capture's timing. Don't loosen the comparison.
- [ ] **Step 6:** Run `E2E parity` on this branch. Expected: FAIL, at least on `menu`, `today`, `inbox-mail`, `meeting-notes` and `tasks-board`. Save the output with the task report; later tasks work through it. Add allowances only for § 9 items. Each needs a `reason` that quotes its § 9 line, and `drop` must match only those rows. Use `boxes: false` only when an allowed row moves the rows after it. Don't add `parity` to the full run yet.
- [ ] **Step 7:** Commit: `test(parity): capture the original screens from workspace-app and compare Default with them`.

---

### Task 3: Turn off Ask and quick capture by default

**Files:**
- Modify: `src-tauri/src/workspace/models.rs` (`Settings`), `src-tauri/src/workspace/mod.rs` (`update_settings`), `ui/workspace/{ask-model,capture-model,shell,settings-layout,app}.js`
- Test: the test module in `src-tauri/src/workspace/ask/mod.rs`, `ui/test/ask-model.test.mjs`, `ui/test/settings-menu.test.mjs`, `ui/test/browser/{ask,layout}-checks.mjs`, `ui/test/browser/workspace-e2e.mjs` (the mock's `settings_update`)
- Regenerate: the contract fixtures

**Interfaces:**
- Consumes: the existing `askInMenu` setting, the snapshot's `ask.inMenu`, and the `setting-toggle` action. The Ask operations and the snapshot's `ask` fields don't change.
- Produces:
  - `Settings.capture_enabled: bool` (`captureEnabled`, default false), changed with `settings_update {captureEnabled: <bool>}`; values that aren't booleans are ignored, as for `askInMenu`
  - `askInMenu(snap) -> boolean`, true only when `snap.ask.inMenu === true`. It is the one check for the field, rail button, ⌘K, ⌘. and the Ask page
  - `captureOn(snap) -> boolean`, true only when `snap.settings.captureEnabled === true`
  - `allowedRoute(route, snap) -> route`, which turns `'ask'` into `firstVisiblePage(hiddenPages)` while Ask is off. Put it in `shell.js`, which already imports `ask-model.js`, to avoid a circular import
  - `shortcutsFor(settings) -> Array<[keys, text]>`, exported from `settings-layout.js`

- [ ] **Step 1: Write failing Rust tests.** Replace `old_settings_read_ask_in_menu_true` with `ask_is_off_unless_it_was_saved_on`. `Settings::default()` and settings without the key give `ask_in_menu == false` and a snapshot `inMenu` of false. A saved `askInMenu: true` stays true. Make `ask_in_menu_changes_with_settings_update` turn it on, then off. Add `capture_is_off_by_default_and_changes_with_settings_update`.
- [ ] **Step 2: Write failing JS tests:**

```js
const snap = (inMenu, settings = {}) => ({ settings: { hiddenPages: [], ...settings }, ask: { inMenu } });
test('Ask is off unless its existing switch is on', () => {
  assert.equal(askInMenu({}), false);
  assert.equal(askInMenu(snap(false)), false);
  assert.equal(askInMenu(snap(true)), true);
});
test('with Ask off, #/ask opens the first visible page', () => {
  assert.equal(allowedRoute('ask', snap(false)), 'today');
  assert.equal(allowedRoute('ask', snap(false, { hiddenPages: ['today'] })), firstVisiblePage(['today']));
  assert.equal(allowedRoute('ask', snap(true)), 'ask');
  assert.equal(allowedRoute('inbox', snap(false)), 'inbox');
});
test('the shortcut list follows the switches', () => {
  const texts = s => shortcutsFor(s).map(([, text]) => text);
  for (const t of ['Ask', 'Stop an answer', 'Quick capture']) assert.ok(!texts({}).includes(t));
  assert.ok(texts({ askInMenu: true }).includes('Ask') && texts({ askInMenu: true }).includes('Stop an answer'));
  assert.ok(texts({ captureEnabled: true }).includes('Quick capture'));
});
```

  In `settings-menu.test.mjs`, check that "Ask in the menu" and "Quick capture" are unticked by default and ticked when saved as true. There is exactly one Ask switch, with `data-key="askInMenu"` and the hint "Also turns on ⌘K and the Ask page." Quick capture's hint is "Add a task or a note with ⌘N."
- [ ] **Step 3:** Run `RUST workspace::ask`, `JS ask-model` and `JS settings-menu`. Expected: FAIL.
- [ ] **Step 4: Implement.**
  - Set `ask_in_menu` to false in `Settings::default()` and add `capture_enabled`. In the window, replace each `!== false` default for `askInMenu` with `=== true`.
  - Use `allowedRoute` when starting, on hash changes and in `route()`. Also use it when a new snapshot turns Ask off while its page is open. Replace the hash so Back doesn't return to Ask.
  - Check `askInMenu(snap())` before the ⌘K and ⌘. handlers, and `captureOn(snap())` before the ⌘N handler. While a feature is off, its keys must return without `preventDefault`. ⌘K in the terminal dock doesn't change.
  - When quick capture is turned off, close an open bar with `captureUi.close({ refocus: false })` and keep its text. `openCapture` itself has no check, so Ask's "Add as task" still works.
- [ ] **Step 5:** Update the browser checks. Existing Ask and capture checks start with `settings.askInMenu`, `ask.inMenu` and `settings.captureEnabled` all true. Ask Q3 and layout E13 now check that ⌘K does nothing while Ask is off; E13 starts with it off, turns it on, then off again. Add these checks:
  - By default, in both views, there is no Ask field or rail button. ⌘K, ⌘. and ⌘N events keep `defaultPrevented === false`, and `#/ask/x` opens Today.
  - Turning Ask off from a second update while its page is open and Today is hidden opens the first visible page. Turning it back on shows the old threads, including an answer that finished while it was off.
  - Turning quick capture on makes ⌘N open the bar. With Ask on and quick capture off, "Add as task" still opens it.
- [ ] **Step 6:** Run `FIXTURES`, `RUST workspace::`, `npm test`, `E2E ask`, `E2E layout`, and `E2E parity` with `PARITY_SCREENS=menu`. Expected: PASS, apart from the known failures. Check that the contract fixtures change only `askInMenu`, `inMenu` and `captureEnabled`.
- [ ] **Step 7:** Commit: `feat(ask): Ask's existing switch is off by default and covers ⌘K, and quick capture gets one`.

---

### Task 4: Draw the original Meetings sections

**Files:**
- Create: `ui/workspace/view-meeting-sections.js`, `ui/workspace/view-meeting-tasks.js`, `ui/test/meeting-sections.test.mjs`
- Modify: `ui/workspace/view-meetings.js` and `ui/workspace/view-meeting-tabs.js` (export shared helpers), `ui/workspace/meetings-model.js`, `ui/workspace/workspace.css`

**Interfaces:**
- Produces:
  - `MEETING_SECTIONS = ['notes', 'transcript', 'tasks', 'files']` in `meetings-model.js`
  - `MEETING_SECTIONS_DOCK`, an exact copy of the baseline's `MEETINGS_DOCK` (version 1), and `meetingSections(s, ctx) -> html`, both in `view-meeting-sections.js`
  - `sectionTasks(p, mc, { alone = false } = {}) -> html` in `view-meeting-tasks.js`
  - `minutesLine(text) -> string`
- `ctx.taskTarget: { label: string }` names the active provider. The current section is `state.meetings.pane`; there is no second field for it.
- Tasks actions: `task-accept` and `meeting-tasks-accept` (Task 5 wires both).

- [ ] **Step 1: Write failing tests** with `withMeetings(buildSnapshot(...))`:
  - The dock's section ids are `mtg-list, mtg-notes, mtg-transcript, mtg-tasks, mtg-files`, and it has no `version`.
  - A ready meeting shows the people faces, its ⋯ menu and "Review 2 tasks" while Tasks is out of view. It has no `.ws-mtg-strip` or `.ws-mtg-items`. The result is the same for every `openOn`, `actionItems` and `summaryTabs` value.
  - With Local, Tasks shows "Accept all 2", `data-action="task-accept"` and `data-action="task-status"`.
  - With a fake provider named "Todoist", it shows "Add 2 to Todoist" and a done box for each accepted task. `data-action="task-status"` isn't shown.
  - `minutesLine('a\n\n  b') === 'a b'`. A 301-character line becomes 300 characters ending in "…". During a notes run, a plugin with two items gets two lines.
  - A failed meeting has exactly one "Try again". The Make notes card is the original one.
  - A plugin name and a task containing `<img onerror=x>` are escaped.
- [ ] **Step 2:** Run `JS meeting-sections`. Expected: FAIL, module not found.
- [ ] **Step 3: Implement.** Port `meetings`, `meetingHeader`, `peopleStack`, `meetingMenu` and `tabBody` from the baseline's `view-meetings.js`, and `tasksTab` from its `view-meeting-tabs.js`. Export and reuse this branch's shared helpers: the list, context, documents, transcript, files, people, run line and one-"Try again" logic. Where the original Make notes card differs, add a Default version beside the shared one. `view-meetings.js` must not import either new file. Port the CSS those functions need. Put a rule under `#workspace-app[data-view="default"]` whenever its class also appears in Compact, and use the existing `--ws-*` tokens when their Default values match the original sizes.
- [ ] **Step 4:** Run `JS meeting-sections` and `npm test`. Expected: PASS, with no change to the Compact tests.
- [ ] **Step 5:** Commit: `feat(meetings): the original Notes, Transcript, Tasks and Files sections for Default`.

---

### Task 5: Use the original Meetings page in Default

**Files:**
- Modify: `ui/workspace/app.js` (`DOCKS`, `docks`, drawing, start and hash handling), `ui/workspace/meetings-controller.js`, `ui/workspace/meetings-model.js`, `ui/workspace/view-settings-meetings.js`
- Test: `ui/test/meetings-controller.test.mjs`, `ui/test/meetings-model.test.mjs`, `ui/test/dock-model.test.mjs`, `ui/test/settings-meetings.test.mjs`, `ui/test/browser/{meetings,meetings-view,meetings-settings,layout}-checks.mjs`

**Interfaces:**
- Consumes: Task 4's exports, and `activeTaskTarget`'s `add(ids) -> { done, failed: [{ id, message }] }`.
- Produces:
  - `paneForView(pane, view) -> pane | null`. In Default, `summary` becomes `notes`, the four sections stay as they are, and anything else becomes null. Compact returns any name in `PANES` unchanged, and null otherwise.
  - `meetingsUi.changeView(view: 'default' | 'compact')`, and `meetingsUi.follow(fresh)`, which is the baseline's `follow`
- `DOCKS.meetings` becomes a getter, so every reader uses the current view's dock. Before the first snapshot, it uses the saved view mirror. `dockLayouts` is keyed by `${page}.v${def.version || 1}`.

- [ ] **Step 1: Write failing model and controller tests:**

```js
test('each view maps the pane it is given', () => {
  assert.deepEqual(['summary', 'notes', 'transcript', 'tasks', 'files', 'nope', null].map(p => paneForView(p, 'default')),
    ['notes', 'notes', 'transcript', 'tasks', 'files', null, null]);
  assert.equal(paneForView('summary', 'compact'), 'summary');
});
```

  Controller tests with a fake dock that records `show` calls, in Default:
  - With Transcript shown, choosing another meeting in the list keeps `pane === 'transcript'` and makes no `show` call.
  - With no section in the link, the pane comes from the fake dock's visible section and there is no `show` call. `openOn` is ignored.
  - `open(other)` gives `notes` and one `show('mtg-notes')`. `open(same)` keeps Transcript. `open(other, 'files')` shows Files. `open(other, 'nope')` gives Notes.
  - A `/tasks` link stays on Tasks with `actionItems` on. `/summary` opens Notes.
  - `changeView('default')` from Summary gives Notes. From Transcript, it gives Transcript. The selected meeting, filters, chosen document and unsaved edit all stay. With an unsaved edit open, both directions give `notes`.
  - `changeView('compact')` from Tasks follows the existing `/tasks` rule.
  - Accepting one task calls `taskTarget.add([id])`. Accepting all calls it once with every task in To review. A failed task stays in To review and its message shows. This is the same with Local and with a provider.
  - `setCompare(true)` collapses the list in both docks, unless the list shares its pane with a meeting section.
- [ ] **Step 2: Write failing layout tests.** Saved v1 and v2 layouts load into their own docks, and saving one leaves the other's string unchanged. Damaged v1 JSON, or v1 JSON with only unknown sections, gives Default its designed layout and leaves v2 unchanged. With no v1 layout, `codemie.meetings.wide = 'true'` collapses Default's list. With no v2 layout, Compact still uses `legacyMeetingsLayout`.
- [ ] **Step 3:** Run the four JS test files. Expected: FAIL.
- [ ] **Step 4: Implement.**
  - In app.js, draw `meetingSections` in Default and `meetings` in Compact.
  - Call `changeView` once when a snapshot's view differs from the one last drawn. Do this before drawing, and never on the first draw.
  - Port the baseline's `follow` and `showTab` behaviour for Default only. Moving or choosing a section also goes through `follow`. Restore `meeting-tab` and `meeting-tasks-accept`.
  - In Default, `load()` reads every visible section's data, and opening a transcript line or document shows its section first. Esc and ←/→ don't use the Compact pane rules.
  - `meetingHash` gets `paneForView(...) || 'notes'` in Default. Compact's fallback doesn't change.
  - In Settings › Meetings, add "Used in Compact view." to the "When you open a meeting" card and to the pin items in template menus.
- [ ] **Step 5:** Update the browser checks. `meetings-view` runs only in Compact, and the check that both views share markup goes. Adapt the baseline's Meetings and layout scenarios (`git show "ea5d251:ui/test/browser/meetings-checks.mjs"` and `layout-checks.mjs`) for Default. Add these checks, in both themes and at all three widths where they cover layout:
  - dragging sections in both views, then reloading, keeps v1 and v2 separate
  - choosing meetings in the list, and starting without a section in the link, leave the v1 string unchanged
  - every link in the spec's table works, in both views
  - an unsaved document edit survives Default → Compact → Default
  - accepting one task and all tasks works with Local and with the fake provider
- [ ] **Step 6:** Run `npm test`, `E2E meetings`, `E2E meetings-view`, `E2E meetings-settings`, `E2E layout`, `E2E compact`, and `E2E parity` with `PARITY_SCREENS=meeting-notes,meeting-transcript,meeting-tasks,meeting-files,meeting-no-notes,meeting-upcoming`. Expected: PASS, apart from `compact C0`.
- [ ] **Step 7:** Commit: `feat(meetings): Default opens the original sections, and Compact keeps the summary-first page`.

---

### Task 6: Require review for every Default send

**Files:**
- Create: `ui/workspace/reply-gate.js`, `ui/workspace/reply-send.js`, `ui/test/reply-send.test.mjs`
- Modify: `ui/workspace/app.js` (`setView`, snapshot updates, `reviewAction`, `submitForm`'s `reply` case, `sendReply`, `mailConfirm`)

**Interfaces:**
- Produces:

```js
// reply-gate.js. `saved()` returns viewOf(the current settings).
createReplyGate({ saved }) -> {
  request(view) -> token,       // called synchronously, before settings_update is queued
  settle(token),                // the save worked or failed; only the newest token clears the requested view
  observe(view),                // called for each new snapshot's view
  isDefault() -> boolean,       // saved() or the requested view is 'default'
  start() -> { mustReview() -> boolean },  // once true for a send, always true
}
// reply-send.js
createReplySender({ gate, save, mutate, review, confirmMail, afterSent, status }) -> { send(m, body) -> Promise }
```

- `review(result, m)` opens `reviewAction` with Default's after-send steps. `confirmMail(result, m, { onSend })` shows Compact's short confirmation. `onSend` returns `'sent'` or `'review'`. On `'review'`, `confirmMail` closes first, then calls `review(result, m)`.
- The gate counts each time Default is chosen: in `request('default')`, and when `observe` sees the view change to Default. `mustReview()` becomes true if `isDefault()` is true or that count has changed since `start()`. This catches Default → Compact between two checks.

- [ ] **Step 1: Write failing gate tests:**
  - If the saved view is Compact and Default was requested, `isDefault()` is true. After a failed save and `settle(token)`, it's false, but a send already started still needs review.
  - Requesting Default and then Compact between two checks still makes a send already started need review. A send started after both have settled doesn't.
  - Settling an older token doesn't clear a newer request. A snapshot that changes to Default and back makes a send already started need review.
- [ ] **Step 2: Write failing sender tests** using promises the test resolves by hand and an ordered list of calls:

| Case | Expected |
|---|---|
| Default, Teams and Outlook | `save, action_prepare, review`; no `action_confirm` |
| Compact Teams | `save, action_prepare, action_confirm, afterSent` |
| Compact Outlook | `save, action_prepare, confirmMail`; then, after its Send, `action_confirm, afterSent` |
| Default requested during `save` or during `action_prepare`, while `saved()` is still Compact, for each channel | `review`; no `action_confirm` or `confirmMail` |
| `action_prepare` has answered but its caller is still waiting for the read; Default is requested, and the save then fails or Compact is requested again | `review`; no `action_confirm` |
| Default requested with `confirmMail` open, then its Send | `'review'`; no `action_confirm` |
| `save` or `action_prepare` fails | an error status, with no dialog and no confirm |
| Default requested after Compact's `action_confirm` was queued | that confirm goes ahead once; no second one |

  For the Compact → review case, also test that when `action_confirm` fails with `review_expired`, the dialog shows native's message, the text stays, and there is no retry or second `action_prepare`.
- [ ] **Step 3:** Run `JS reply-send`. Expected: FAIL, module not found.
- [ ] **Step 4: Implement.** In `send`, call `gate.start()` before the first `await`, and `mustReview()` after `action_prepare`. Then call `mustReview()` again immediately before each `mutate('action_confirm', …)`, including in `onSend`. There must be no `await` between that check and the `mutate` call.

  In app.js:
  - `setView` flushes a pending Compact save, calls `gate.request(view)`, applies the view, then queues `settings_update`. It calls `settle` when that finishes. If it fails, it applies `viewOf(snap().settings)` again, redraws and shows the error.
  - Every new snapshot calls `gate.observe(viewOf(snapshot.settings))`, including snapshots that don't cause a redraw.
  - `sendReply` calls only `sender.send`, so no other code confirms a new reply. `reviewAction` takes `{ onSent }` again. For a reply, `onSent` clears only `state.drafts[key].restore`, and the existing toast stays. Actions reopened from Decisions still use `reviewAction`.
  - The unfinished-choices button reads "Review anyway" when `gate.isDefault()` is true or the reply is an email, and "Send anyway" for Compact Teams. Keep `guardedSend`'s check for a send already in progress.
- [ ] **Step 5:** Run `JS reply-send` and `npm test`. Expected: PASS. Run `rg -n "action_confirm" ui/workspace --glob '*.js'`. Expected: only the sender and `reviewAction` call it. If it appears anywhere else, check that no reply can reach that call.
- [ ] **Step 6:** Commit: `fix(reply): Default always reviews a reply, even when the view changes mid-send`.

---

### Task 7: Restore the original reply form and Today

**Files:**
- Create: `ui/workspace/view-reply-default.js`, `ui/test/reply-default.test.mjs`
- Modify: `ui/workspace/view-inbox.js`, `ui/workspace/view-today.js`, `ui/workspace/today-edit-view.js`, `ui/workspace/view-settings.js`, `ui/workspace/app.js`, `ui/workspace/workspace.css`
- Test: `ui/test/workspace.test.mjs`, `ui/test/browser/{reply,compact}-checks.mjs`, `ui/test/browser/workspace-e2e.mjs`

**Interfaces:**
- Consumes: Task 6's `gate`, the sender, and the existing `queueReplySave(m, text)` and `state.replyCarry`.
- Produces: `defaultReadActions(s, m, state) -> html`, `defaultReplyForm(s, m, zone, state) -> html` and `todayHeaderMenu(t, { locked }) -> html` (the original Today ⋯ menu).

- [ ] **Step 1: Write failing view tests:**
  - In Default, the reader shows Open in Outlook/Teams, Done or Restore, Snooze, Summarize, the lane choice, Add a task, and Acknowledge only for an unacknowledged critical message.
  - Default's form has "Draft with AI", `data-action="draft-save"` and a `type="submit"` "Review & send" button. It has no `reply-send`, `ai-draft-quick`, `ai-draft-change` or `.ws-reply-status`. If sending isn't allowed, it shows "Copy reply" and "Reply in Outlook" or "Reply in Teams". With no AI ready, it shows "Set up Claude". Compact's form doesn't change.
  - Default's Today has a separate Customize button and the original ⋯ menu. While locked, it also has Unlock. Its rows use `open-message`, and none has `attention-open`, even when `todayOpen` is set. Compact's Today doesn't change.
  - In Default, the four permission and sending lines in Settings match the baseline exactly: "Send Outlook replies you wrote and reviewed in Connect.", "Reply in existing Teams chats after review.", "Every action is shown for review before anything is sent." and "Connect never sends without your review." Compact keeps its current lines.
- [ ] **Step 2:** Run `JS reply-default` and `JS workspace`. Expected: FAIL.
- [ ] **Step 3: Implement the views.** Port the baseline's reader actions, `replyForm`, `draftTrigger` and Today header. Reuse this branch's draft, error, provenance and summary parts. Port the needed CSS using Task 4's scoping rule. `view-inbox.js` may import `view-reply-default.js`, but not the other way round; pass shared pieces in, or move them to a third module that both import.
- [ ] **Step 4: Implement the behaviour.**
  - Restore `draft-save`. It saves through `queueReplySave`, sets `field.defaultValue`, and shows "Draft saved on this device."
  - While `gate.isDefault()` is true, typing starts no autosave timer, and `flushReplySave` doesn't save. It puts unsaved text in `state.replyCarry` instead. A save already in the queue still finishes. When changing from Compact, `setView` flushes **before** `gate.request`. If that save fails, the text stays in `replyCarry` and the error shows.
  - In Default, the reply box's ⌘↩ handler returns before `preventDefault`. The draft popover keeps its own ⌘↩. `draftAnchor` finds "Draft with AI" in Default.
  - In Default, `draft-reply` and `open-message` open the message in Inbox, as in the baseline. On a change to Default, close an open Today row after keeping its text. A view change closes an open draft popover, but a running draft carries on.
- [ ] **Step 5:** Update the browser checks. Checks for the new composer and Today's open rows run only in Compact, and the check that both views share the reply bar goes. Adapt the baseline's reply and Today checks for Default. Add these checks:
  - In Default, with Teams and with Outlook, clicking, submitting the form and calling `sendReply` from a stale Compact button each make no `action_confirm` call until "Send reply" is clicked. ⌘↩ opens nothing and sends nothing. Cancel and Return make no call and keep the text.
  - After "Send reply", there is exactly one `action_confirm`. The text and its saved draft stay, Restore is gone, the toast shows, and no recipient is marked "(new)".
  - Switch to Default from Settings while the mock holds each of these steps: the save, `action_prepare`, and the read after it. Each one opens Review & send. Cover the open Outlook confirmation by requesting the view through the dev hook.
  - Text typed in each view survives a change to the other, including when the mock refuses the save. The error then shows.
  - In Default, 3 seconds after typing (longer than the autosave delay), and after changing message, page and window visibility, there is no `draft_save`. Save draft makes exactly one.
  - In both views, an automation's draft still appears. With voice on, its Context says so.
- [ ] **Step 6:** Run `npm test`, `E2E reply`, `E2E compact`, `E2E voice`, and `E2E parity` with `PARITY_SCREENS=today,today-customize,inbox-mail,inbox-chat,settings-microsoft`. Run the full browser run in the background, because the main Today and Inbox checks are in `workspace-e2e.mjs`. Expected: PASS, apart from the failures named above.
- [ ] **Step 7:** Commit: `feat(inbox): Default gets back Review & send, Save draft and the original Today`.

---

### Task 8: Restore the original Tasks page for Local

**Files:**
- Modify: `ui/workspace/tasks-dates-model.js`, `ui/workspace/view-tasks.js`
- Test: the existing unit tests for both, plus `ui/test/browser/{tasks-dates,tasks-provider}-checks.mjs`

**Interfaces:**
- Produces: `viewsFor(s)` and `shownView(v, s)` keep their signatures and now also use `viewOf(s.settings)`.

- [ ] **Step 1: Write failing tests.** Build `s` with `settings.view` and `taskProvider.active`. In each case, `v` is `{ view: 'dates', providerView: null }` and must be unchanged afterwards:

| View | Provider | `viewsFor` ids | `shownView` |
|---|---|---|---|
| default | local | `board, list` | `board` |
| compact | local | `board, list, dates` | `dates` |
| default | `plugin:todoist` | `dates, list` | `dates` |
| compact | `plugin:todoist` | `dates, list` | `dates` |

  In Default with Local, Board and List both show the board description, and there is no `.ws-tasks-status`. With a provider, the status line and ⋯ menu show in both views.
- [ ] **Step 2:** Run the two unit test files. Expected: FAIL on the first row and on the status line.
- [ ] **Step 3: Implement** the table above. Only a click on a view button may save a view choice.
- [ ] **Step 4:** Run By date's Local browser checks only in Compact, and keep its provider checks in both views. Add a check that goes through all four combinations in one session, starting from a saved "By date" choice. Each shows the table's view and leaves the saved choice unchanged.
- [ ] **Step 5:** Run `npm test`, `E2E tasks-dates`, `E2E tasks-provider`, `E2E settings-tasks`, and `E2E parity` with `PARITY_SCREENS=tasks-board,tasks-list`. Expected: PASS.
- [ ] **Step 6:** Commit: `feat(tasks): Default shows the original Board and List for tasks on this Mac`.

---

### Task 9: Menu-bar count off by default

**Files:**
- Modify: `src-tauri/src/workspace/menu_bar.rs`, and two lines of text in `ui/workspace/menu-bar.js`
- Test: the tests in `menu_bar.rs`, `ui/test/menu-bar.test.mjs`, `ui/test/browser/menu-bar-checks.mjs`
- Regenerate: the contract fixtures

**Interfaces:**
- Consumes: the four existing source switches and `MenuBar.counted` (the chosen sources). There are no new settings or snapshot fields.

- [ ] **Step 1: Write failing Rust tests:**
  - `no_source_is_counted_by_default`: the default, and settings without `menuBar`, have all four sources off. A saved `{"replies":true}` stays on.
  - `with_no_source_the_tray_is_plain_even_when_something_needs_fixing`: with waiting replies and a fix, `tray_view` equals `TrayView { title: None, amber: false, tooltip: "CodeMie Connect".into(), rows: vec![] }`. `sources`, `fixes` and `new_meetings` are still filled in.
  - With any one source chosen, a fix still turns the icon amber and adds its row, even when that source's count is 0.
  - Changing `menuBar.replies` through `settings_update` updates `FakeTray` both ways. Seen marks made with no source chosen still apply, so items already seen don't count later.
- [ ] **Step 2:** Run `RUST workspace::menu_bar`. Expected: FAIL.
- [ ] **Step 3: Implement.** Set `replies` to false in `MenuBarSettings::default()`. In `compute`, when `counted` is empty, set `amber` to false and `tooltip` to "CodeMie Connect". `rows` returns nothing when `counted` is empty, because otherwise fixes would still appear in the menu. Where existing tests rely on the old default, choose `replies` in their setup.
- [ ] **Step 4:** Keep the Settings card's switches and list of fixes. With no source chosen, `statusLine` returns "Nothing is counted. The icon stays plain." The footer reads "Amber means something needs fixing, such as a sign-in or a plugin token. It shows only while at least one of these is on." Write the failing tests for both first. Update the card's unit and browser checks so all four switches start off and a fix is still listed. Turning on "replies" sends `settings_update {menuBar: {replies: true}}` and shows the "Now: …" line. Other existing cases start with `replies: true`.
- [ ] **Step 5:** Run `FIXTURES`, `RUST workspace::`, `npm test` and `E2E menu-bar`. Expected: PASS, apart from the known failure.
- [ ] **Step 6:** Commit: `feat(menu-bar): nothing is counted by default, and no chosen source means the plain icon and menu`.

---

### Task 10: Full parity, tour, docs and final checks

**Files:**
- Modify: `ui/test/browser/{parity-allowed,workspace-e2e}.mjs`, `ui/test/fixtures/default-sizes.json`, `scripts/tour/seed.mjs`, `ui/workspace/tour/{script,coverage}.js`, `ui/test/tour*.test.mjs`, `.ai-run/guides/architecture/architecture.md`, `.ai-run/guides/testing/testing-patterns.md`
- Amend with a dated note: the rollout overview (`2026-11-22-workspace-next-rollout-design.md`), and the `2026-11-22-compact-view`, `2026-11-22-reply`, `2026-11-23-meetings-view`, `2026-11-23-task-provider`, `2026-11-24-menu-bar-count` and `2026-11-26-ask-capture` designs in `docs/superpowers/specs/`

- [ ] **Step 1: Pass full parity.** Run `E2E parity`. For each failure, restore the original, or add an allowance that names its § 9 line. If restoring it would undo a fix, stop and ask the user before adding it to § 9 or `ALLOWED`. Any code fix needs a failing test first. Finish with no failures and no unused allowances. Then add `parity` to the full run. The fixture's `commit` must still be `ea5d251`, and `git log --oneline -- ui/test/fixtures/default-parity.json` must show only Task 2's commit.
- [ ] **Step 2: Re-record the size check,** only after Step 1 passes. Run `WORKSPACE_E2E_SIZES=write WORKSPACE_E2E_ONLY=compact node ui/test/browser/workspace-e2e.mjs`, then run `E2E compact` without writing. Expected: PASS, including C0.
- [ ] **Step 3: Update the tour, tests first.** The seed already sets `askInMenu` and the menu-bar sources to true. Add `captureEnabled: true`, and have `tour-seed.test.mjs` check it. Each stop that checks the new Meetings, reply, Today or Local By date screens uses `view: 'compact'`. Its selectors change only where Compact's page structure needs it, and it must still check the same feature. Run `rg -n "id: 'T8[4-7]'" ui/workspace/tour/script.js` to check that these ids are free, then add:
  - T84: Default's Meetings sections, with no strip or action items column
  - T85: Default's Today, with Customize and rows that don't open in place
  - T86: Default's reply form, with Save draft and Review & send; it doesn't press Send
  - T87: with `askInMenu`, `captureEnabled` and all four menu-bar sources set to false, there's no Ask field and the menu-bar view is plain; `after` turns them back on

  Add a coverage row for each, then run `npm test` and `make tour`. Expected: every stop passes, and no coverage row is red. Look at the T84–T87 screenshots.
- [ ] **Step 4: Update the docs.** Add this line under the status of each design listed above, filling in what changed: `**Amended 2026-11-30:** <what now applies only in Compact or is off by default>. See 2026-11-30-default-view-parity-design.md.` Don't change the rest of those designs. In the guides, update only the parts about choosing a view, the Meetings layout, the send flow and `E2E parity`, including how to capture a new baseline.
- [ ] **Step 5: Run the final checks.** Run `make check`, then the full browser run in the background without `WORKSPACE_E2E_ONLY`. Expected: PASS, apart from the known failures, each reported by name with its output. If `make check` stops at the known Rust failure, also run `(cd src-tauri && cargo test -- --skip ai::profiles::tests::detects_native_and_codemie_states_and_caches)` and report both results. Check that `git diff ea5d251 --stat -- .codemie` shows only changes that were there before Task 1. Run `git diff --check`. Expected: no output.
- [ ] **Step 6:** Commit: `test: full Default parity, tour stops and amended designs`. Report the allowance list, the known failures, the T84–T87 screenshots, and anything not checked. The real desktop menu bar stays unchecked until a separately announced pass. Don't push.

## Spec Coverage

| Spec | Tasks |
|---|---|
| §§ 1–3 Switches, Ask and quick capture off | 3 |
| § 4 Menu-bar count off | 9 |
| § 5 Meetings | 4, 5 |
| § 6 Today | 7 |
| § 7 Reply, send guard and permission text | 6, 7 |
| § 8 Tasks | 8 |
| § 9, the Automations ruling and the parity baseline | 2, 10 |
| Merge, tour, documents to amend, checks | 1, 10 |
