# Compact Meetings Side Panel Implementation Plan

**Reverted on 2026-12-02** by `2026-12-02-compact-meetings-revert-design.md`.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Compact's Meetings page keeps the summary in view, with Action items, Transcript and Files in a side panel, and documents are edited in place.

**Architecture:** A new pure module holds the panel's rules and its saved state. The Compact view draws both the wide and the narrow tab rows, and a CSS container query shows one of them, so crossing 760 px never redraws the editor. A small DOM module handles the divider and watches the width. The Notes screen's tools move before the screen goes, so every commit keeps every tool.

**Tech Stack:** plain ES modules, `node:test`, Playwright browser checks, Rust (serde), CSS container queries. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-01-compact-meetings-side-panel-design.md` (approved). Read it with this plan; § numbers below refer to it.

## Global Constraints

- **Before Task 1:** `origin/workspace-app` is merged into `feat/workspace-next` as separate work, and `make check` and the `parity` set pass. If not, stop and report. The merge isn't part of this plan. Find code by the names given here, not by line number.
- Before code work, load `.ai-run/guides/architecture/architecture.md`, `development/development-practices.md` and `testing/testing-patterns.md`. Before committing, load `standards/git-workflow.md`.
- Default's markup, dock, v1 key and behavior don't change. Each task keeps `meeting-sections.test.mjs` passing. `viewOf(settings)` stays the only view test.
- Compact keeps `MEETINGS_DOCK` and its v2 key. There is no new Tauri command, workspace operation, AI run, Microsoft permission or dependency.
- Panel numbers: width 360 (300–600), main area at least 420, key step 20, divider 7, narrow under 760 px. Storage key: `codemie.meetings.panel.v1`.
- Copy: "Side panel starts on", "Action items | Transcript | Closed", "Used until you change the panel yourself. Choosing here starts it fresh.", "Choose Action items, Transcript or Closed.", "Action items in these notes · N", "Save or cancel your edit first.", "Versions…", "Side by side", "Done".
- Every user or provider value in a template goes through `escapeHtml` (`e`). Workspace changes go through `mutate`.
- Invented people only in tests and fixtures. Keep other assistants' names out of tracked files and commits (`git grep` before each commit).
- Never drive the user's real desktop. Approval to run this plan covers its local commits, but not a push, PR or publish. End each commit message with the session's attribution line. The first commit also adds the design and this plan.

## Review Focus

1. **A link names a meeting that's gone:** Connect shows the first meeting, and its panel isn't opened or changed by the link. (Task 6)
2. **The edited document is deleted by something else:** the editor and its text stay, and the text can be copied. (Task 3)
3. **Browser storage refuses a write:** the panel still changes and keeps the change until the app closes. (Task 1)
4. **"## Action items" appears inside a code block in the notes:** it neither starts nor ends a folded section. (Task 2)
5. **Layouts are locked:** resizing the panel is refused, with the usual nudge. Tabs, open and close still work. (Task 7)

## Files

| File | Responsibility |
|---|---|
| Create `ui/workspace/meeting-panel-model.js` | Pure rules: saved state, starting tab, shown tab, widths |
| Create `ui/workspace/meeting-panel-dom.js` | Divider drag and keys, width observer |
| `ui/workspace/view-meetings.js`, `view-meeting-tabs.js`, `meeting-view-model.js` | Compact's header, strip, main area, ⋯ and panel |
| `ui/workspace/view-meeting-sections.js` | Takes `peopleStack` from `view-meeting-tabs.js`, with the same output |
| `ui/workspace/meetings-model.js`, `meetings-controller.js` | View state, links, edits, loading and changing view |
| `ui/workspace/markdown.js` | `fold` option |
| `ui/workspace/view-settings-meetings.js`, `meetings-settings-controller.js` | The new choice |
| `ui/workspace/dock-controller.js`, `dock-view.js`, `app.js` | Reset, wiring, redraw and scroll. `settings-layout.js` needs no edit: its Reset is always enabled and uses the same `dock-reset`. |
| `src-tauri/src/workspace/meetings/{model,library_ops}.rs` | `sidePanel`, and carrying old settings over |

---

### Task 1: The panel's rules and the setting

**Files:**
- Create: `ui/workspace/meeting-panel-model.js`, `ui/test/meeting-panel-model.test.mjs`
- Modify: `src-tauri/src/workspace/meetings/model.rs`, `src-tauri/src/workspace/meetings/library_ops.rs`, `ui/workspace/view-settings-meetings.js`, `ui/workspace/meetings-settings-controller.js`, `ui/workspace/app.js`
- Test: `ui/test/settings-meetings.test.mjs`, the Rust `mod tests` in both files, and the contract fixtures

**Interfaces — produces** (`meeting-panel-model.js`; a tab is `'items' | 'transcript' | 'files'`):
- `PANEL_KEY`, and `PANEL = { w: 360, min: 300, max: 600, main: 420, step: 20, grip: 7, narrow: 760 }`
- `readPanel(text: string|null) -> {w?: number, open?: boolean, tab?: string}`
- `panelStore(storage) -> { get(), set(patch), fresh(), reset(), changed(): boolean }`. It keeps the state in memory and also writes it to storage, ignoring storage errors. `fresh()` drops `open` and `tab`; `reset()` drops everything. `changed()` is true if any field is saved.
- `panelDefaults(saved, setting) -> { open: boolean, tab, w }`
- `panelTabs(hasTranscript: boolean) -> tab[]`
- `startTab(saved, setting, { has, made }) -> tab`, where `has` means there is a transcript and `made` means there is a document or plugin minutes
- `savesPick({ has, made }) -> boolean`, which is `has && made`
- `maxPanel(sectionWidth) -> number` and `fitPanel(w, sectionWidth) -> number`
- The settings controller takes a new dependency, `panelFresh()`.
- Native `MeetingSettings.side_panel: String` (`sidePanel` on the wire). `open_on` and `action_items` go.

- [ ] **Step 1: Write the failing model tests**

```js
test('each saved field is checked by itself', () => {
  assert.deepEqual(readPanel('{"w":420,"open":false,"tab":"files"}'), { w: 420, open: false, tab: 'files' });
  assert.deepEqual(readPanel('{"w":9000,"open":"no","tab":"files"}'), { tab: 'files' });
  for (const bad of [null, '', '[]', 'null', '{']) assert.deepEqual(readPanel(bad), {});
});
test('the setting fills in only what is missing', () => {
  assert.deepEqual(panelDefaults({}, 'closed'), { open: false, tab: 'items', w: 360 });
  assert.deepEqual(panelDefaults({}, 'transcript'), { open: true, tab: 'transcript', w: 360 });
  assert.deepEqual(panelDefaults({}, 'unknown'), { open: true, tab: 'items', w: 360 });
  assert.deepEqual(panelDefaults({ open: true, w: 500 }, 'closed'), { open: true, tab: 'items', w: 500 });
});
test('the starting tab follows the meeting; no transcript wins over plugin minutes', () => {
  const saved = { tab: 'files' };
  assert.equal(startTab(saved, 'items', { has: true, made: true }), 'files');
  assert.equal(startTab(saved, 'items', { has: true, made: false }), 'transcript');
  assert.equal(startTab(saved, 'transcript', { has: false, made: true }), 'items');
  assert.deepEqual(panelTabs(false), ['items']);
  assert.deepEqual([[true, true], [true, false], [false, true]].map(([has, made]) => savesPick({ has, made })), [true, false, false]);
});
test('the drawn width leaves 420 px for the main area', () => {
  assert.equal(fitPanel(600, 1200), 600);
  assert.equal(fitPanel(600, 900), 473);
  assert.equal(fitPanel(100, 900), 300);
  assert.equal(maxPanel(760), 333);
});
test('storage that fails still leaves a working panel', () => {
  const store = panelStore({ getItem() { throw new Error('x'); }, setItem() { throw new Error('x'); }, removeItem() { throw new Error('x'); } });
  store.set({ w: 500, open: false, tab: 'files' });
  assert.deepEqual(store.get(), { w: 500, open: false, tab: 'files' });
  store.fresh();
  assert.deepEqual([store.get(), store.changed()], [{ w: 500 }, true]);
  store.reset();
  assert.deepEqual([store.get(), store.changed()], [{}, false]);
});
```

- [ ] **Step 2: Run** `node --test ui/test/meeting-panel-model.test.mjs`. Expected: FAIL, module not found.
- [ ] **Step 3: Implement the module.** `readPanel` drops a `w` outside 300–600. **Run Step 2 again.** Expected: PASS.
- [ ] **Step 4: Write the failing Rust tests** in `model.rs`

```rust
#[test]
fn side_panel_carries_the_old_choices_over() {
    for (old, want) in [
        (json!({"actionItems": false, "openOn": "transcript"}), "closed"),
        (json!({"actionItems": true, "openOn": "transcript"}), "transcript"),
        (json!({"openOn": "notes"}), "items"),
        (json!({}), "items"),
        (json!({"sidePanel": "items", "actionItems": false}), "items"),
    ] {
        let mut stored = old.clone();
        stored["doneDays"] = json!(30);
        stored["summaryTabs"] = json!(["short-summary"]);
        let s: MeetingSettings = serde_json::from_value(stored).unwrap();
        assert_eq!(s.side_panel, want, "{old}");
        assert_eq!((s.done_days, s.summary_tabs.len()), (30, 1));
        let out = serde_json::to_value(&s).unwrap();
        assert!(out.get("openOn").is_none() && out.get("actionItems").is_none());
    }
}
#[test]
fn side_panel_is_checked_and_the_old_keys_are_refused() {
    let mut s = MeetingSettings::default();
    s.apply(&json!({"sidePanel": "closed"})).unwrap();
    let e = s.apply(&json!({"sidePanel": "left"})).unwrap_err();
    assert_eq!((e.field.as_deref(), e.message.as_str()), (Some("sidePanel"), "Choose Action items, Transcript or Closed."));
    assert!(s.apply(&json!({"openOn": "summary"})).is_err());
    assert!(s.apply(&json!({"actionItems": true})).is_err());
    assert_eq!(s.side_panel, "closed");
}
```

Remove the old keys' assertions from the existing tests, and make `view_of` in `library_ops.rs` return `sidePanel` and `summaryTabs`. Its update sends `"sidePanel": "transcript"`.

- [ ] **Step 5: Run** `cd src-tauri && cargo test side_panel`. Expected: it doesn't compile, because there is no field `side_panel`.
- [ ] **Step 6: Implement.** Add `side_panel`, with default `"items"`. Read through serde's `remote = "Self"` so no setting is listed twice:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, remote = "Self")]
pub struct MeetingSettings { /* fields */ }

impl Serialize for MeetingSettings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        MeetingSettings::serialize(self, s)
    }
}
impl<'de> Deserialize<'de> for MeetingSettings {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let mut v = Value::deserialize(d)?;
        carry_side_panel(&mut v);
        MeetingSettings::deserialize(v).map_err(serde::de::Error::custom)
    }
}
```

`fn carry_side_panel(v: &mut Value)` sets `sidePanel` by § 7, only when it's missing. The calls inside both impls must use serde's generated inherent functions; the tests would overflow the stack if they called themselves.

- [ ] **Step 7: Run** `cd src-tauri && cargo test side_panel && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture && git diff --stat -- ../ui/test/fixtures/contract`. Expected: PASS, and the only differences are `sidePanel` replacing the two old keys, in `meeting-view-settings.json`, `meeting-rules-cases.json` and `changes-since.json`. If another file has the same change, keep it. If anything else changed, find out why before going on.
- [ ] **Step 8: Write the failing settings tests** in `settings-meetings.test.mjs`
  - `'the card has one Side panel choice'`: `meetingViewCard` contains "Side panel starts on", its hint, "Used in Compact view." and three `data-action="meetings-settings-side-panel"` buttons with `data-v` `items`, `transcript` and `closed`. The saved one has `aria-pressed="true"`. "Open a meeting on" and "Show action items beside the summary" are gone.
  - `'a saved change starts the panel fresh; a refused one and the same choice don’t'`: after `closed` is saved, the mutation is `['settings_update', { meetings: { sidePanel: 'closed' } }]` and `panelFresh` has run once. After a refusal with field `meetings.sidePanel`, or a click on the current choice, it still has run only once.
- [ ] **Step 9: Implement both.** The action compares with the current choice before it saves, and calls `panelFresh()` after a save that worked. In `app.js`, create `const meetingPanel = panelStore(…)` next to `dockStorage`, and pass `panelFresh: () => { meetingPanel.fresh(); state.meetings.panel = null; }`. If storage has no access at all, the store must still be created. Until Task 5, the old Compact page reads its settings as `summary` and `true`.
- [ ] **Step 10: Run** `npm test && make fmt-check lint && (cd src-tauri && cargo test meeting)`. Update tests that set or expect `openOn` or `actionItems` only where they check the setting itself; Task 5 replaces the pane tests. Expected: PASS.
- [ ] **Step 11: Commit** `feat(meetings): one Side panel setting that keeps the old choices`

### Task 2: Fold the action items in the notes

**Files:**
- Modify: `ui/workspace/markdown.js`, `ui/workspace/view-meeting-tabs.js`, `ui/workspace/meeting-view-model.js`, `ui/workspace/meetings-model.js`, `ui/workspace/meetings-controller.js`, `ui/workspace/workspace.css`
- Test: `ui/test/markdown.test.mjs`, `ui/test/meeting-view.test.mjs`, `ui/test/meetings-controller.test.mjs`

**Interfaces — produces:**
- `renderMarkdown(md, { …, fold = null })`, where `fold` is `{ heading: 'action items', open: number[], attrs: (index: number) => string }`. `attrs` returns attributes that are already escaped.
- `foldsItems(mc) -> boolean` in `meeting-view-model.js`
- View state `foldOpen: {}`, from `"<meetingId>:<docId>"` to the open section numbers, and the action `meeting-fold-items`

- [ ] **Step 1: Write the failing tests**

```js
const FOLD = { heading: 'action items', open: [], attrs: i => `data-fold="${i}"` };
const folds = md => renderMarkdown(md, { fold: FOLD });
test('an action items section folds up to the next heading of its level or higher', () => {
  const html = folds('## ACTION ITEMS\n- a\n  - nested\n- b\n### Later\n- c\n## Decisions\n- d');
  assert.match(html, /<button[^>]*aria-expanded="false"[^>]*data-fold="0"[^>]*>Action items in these notes · 3</);
  assert.ok(html.indexOf('Later') < html.indexOf('</section>') && html.indexOf('Decisions') > html.indexOf('</section>'));
});
test('N counts table rows, and nothing shows without rows or items', () => {
  assert.match(folds('## Action items\n| Owner | Action |\n|---|---|\n| Ann | x |\n| Sam | y |'), /these notes · 2</);
  assert.match(folds('## Action items\nNone.'), /these notes</);
});
test('several sections fold one by one; other headings and code blocks don’t', () => {
  assert.equal(folds('## Action items\n- a\n## Next\n## Action items\n- b').match(/data-fold=/g).length, 2);
  assert.doesNotMatch(folds('## Action items for Ann\n- a'), /data-fold/);
  assert.doesNotMatch(folds('```\n## Action items\n- a\n```'), /data-fold/);
  const inside = folds('## Action items\n- a\n```\n## Decisions\n```\n- z\n## Real');
  assert.ok(inside.indexOf('z') < inside.indexOf('</section>') && inside.indexOf('Real') > inside.indexOf('</section>'));
});
test('without the option nothing changes', () => {
  assert.equal(renderMarkdown('## Action items\n- a'), renderMarkdown('## Action items\n- a', { fold: null }));
  assert.doesNotMatch(renderMarkdown('## Action items\n- a'), /aria-expanded/);
});
```

In `meeting-view.test.mjs`, `'the summary folds only with a task found in the notes'`: `foldsItems` is false with no tasks, with a hand-added task (neither `line` nor `quote`), with a dismissed task, and with another provider's task. It is true with `line: 0`, and with a non-empty `quote`. Also check that the summary folds, but Side by side, an earlier version, plugin minutes and Default's Notes don't.

In the controller test, `'an opened fold stays open for that document'`: `meeting-fold-items` adds or removes the section number under that key only, and draws once.

- [ ] **Step 2: Run** `node --test ui/test/markdown.test.mjs ui/test/meeting-view.test.mjs ui/test/meetings-controller.test.mjs`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** Find sections where the block parser reads headings, so code blocks are already handled. Each section is `<section class="ws-md-fold">`, with a button and a body that is `hidden` while closed. Copy "Action items in these notes" from the Global Constraints. The count uses every table and top-level list in the section: table rows if there are any, otherwise list items. `foldsItems` uses the active provider's tasks that the action items list already uses. `summaryPane` passes `fold` for the current version only.
- [ ] **Step 4: Run** Step 2's command and `node --test ui/test/meeting-sections.test.mjs`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(meetings): fold the notes' action items when Connect has them as tasks`

### Task 3: Edit in place

**Files:**
- Modify: `ui/workspace/view-meetings.js`, `ui/workspace/view-meeting-tabs.js`, `ui/workspace/meetings-controller.js`, `ui/workspace/meetings-model.js`, `ui/workspace/workspace.css`
- Test: `ui/test/meeting-view.test.mjs`, `ui/test/meetings-controller.test.mjs`

**Interfaces — produces:**
- `editing` also holds `name: string` and `original: string`. `editDirty(ed) -> boolean` in `meetings-model.js` is true with a conflict, with "Your earlier edit" (`mine`), or when `draft !== original`.
- `tabForDoc(id, docId) -> string | null` in the controller gives the key of the summary tab for that document, also under More ▾.
- `editorPane(p, mc) -> string` in `view-meeting-tabs.js` works without the document's record.

- [ ] **Step 1: Write the failing controller tests**
  - `'Edit in Compact stays in the summary'`: after `meeting-edit-tab`, `pane` is `'summary'`, `docView[id]` and `summaryTab[id]` name the edited document, `editing.original === editing.draft`, and `#meeting-doc-editor` is focused. A second document under More ▾ works the same way.
  - `'another Edit asks before it replaces unsaved text, in Compact only'`: with a changed draft, Edit on another document, and on one in another meeting, opens "Discard your changes?" and leaves `editing` as it was. Confirming starts the new edit. With an unchanged draft it starts at once. In Default, the edit is replaced without asking, as now. A second Edit of the same document focuses the editor and keeps its text.
  - `'a save moves what counts as unsaved'`: after text is typed during a save, `original` is the text that was sent and `editDirty` is true. Starting again from the newer text sets `original` to it, and "Your earlier edit" keeps `editDirty` true.
  - `'Save and Cancel go back to the same document and focus Edit'`, including when one was used from the keyboard. A conflict or a failed save keeps the editor.
  - `'the edit survives its document being deleted'`: remove the document from the record. `editing.draft` stays, `doc-edit-copy` copies it, and Save shows the existing error without closing the edit.
  - `'a late document answer starts no edit after the person moved on'` keeps the existing check.
- [ ] **Step 2: Write the failing view tests:** while editing, the strip has "Editing <name>", Cancel and Save, but no summary tablist and no ⋯. The editor replaces the summary. A conflict, "Your earlier edit" and a deleted document each still draw the editor, and the deleted one also offers to copy the edit. When not editing, Edit shows for a document's current version, but not for a plugin's minutes, a document not made yet or an earlier version. Edit and Copy name the document in their `title`. Edit isn't in ⋯.
- [ ] **Step 3: Run** `node --test ui/test/meetings-controller.test.mjs ui/test/meeting-view.test.mjs`. Expected: the new tests FAIL.
- [ ] **Step 4: Implement.** Keep one `startEdit` and one `saveEdit`. Check for unsaved text before reading the new document, and again when its text arrives. `changeView('compact')` with an unsaved edit gives `pane: 'summary'`, and Default still gets `'notes'` with `docView` set. Escape in the editor keeps today's Cancel.
- [ ] **Step 5: Run** Step 3's command and `node --test ui/test/meeting-sections.test.mjs`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(meetings): edit a document where Compact shows it`

### Task 4: Move the other document tools

**Files:**
- Modify: `ui/workspace/view-meetings.js`, `ui/workspace/view-meeting-tabs.js`, `ui/workspace/meetings-controller.js`, `ui/workspace/meetings-model.js`, `ui/workspace/workspace.css`
- Test: `ui/test/meeting-view.test.mjs`, `ui/test/meetings-controller.test.mjs`

**Interfaces — produces:** view state `versionsFor: string | null` (`"<meetingId>:<docId>"`); the actions `meeting-versions` and `meeting-versions-close`; and `comparePane(p, mc) -> string`. Side by side still uses `compare`, `compareWith` and `setCompare`.

- [ ] **Step 1: Write the failing view tests:** one check per row of § 5's table. For the second document's tab, each action has that document's `data-doc` or `data-template`. "Versions…" needs two versions, "Side by side" needs two documents, and "Make it the main notes" isn't offered for the main document. Plugin minutes and a document not made yet have no document tools. Versions shows the select and Close, and an earlier version keeps its bar with both buttons. Side by side replaces the strip's tabs and buttons with "Side by side" and Done, and draws two documents.
- [ ] **Step 2: Write the failing controller tests**
  - `'Copy and Save a copy use the version shown'`, and Close goes back to the current version and focuses ⋯.
  - `'Side by side ends with Done, Esc, a time or a link to a panel tab or document'`: each way, `compare` is false and the list is as it was before. If the list was already folded, it stays folded. Done and Esc focus ⋯. Esc in a field, menu or dialog doesn't end it.
  - `'load reads what is shown'`: the earlier version shown, or both Side by side documents, and no others.
- [ ] **Step 3: Run** `node --test ui/test/meetings-controller.test.mjs ui/test/meeting-view.test.mjs`. Expected: the new tests FAIL.
- [ ] **Step 4: Implement** using `docParts`, `docCard` and the existing `doc-*` actions. Opening another meeting or document, or starting an edit, closes Versions. The Notes screen stays until Task 5.
- [ ] **Step 5: Run** Step 3's command and `node --test ui/test/meeting-sections.test.mjs`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(meetings): versions, Side by side and the other document tools without the Notes screen`

### Task 5: The side panel replaces the panes

**Files:**
- Modify: `ui/workspace/view-meetings.js`, `ui/workspace/view-meeting-tabs.js`, `ui/workspace/view-meeting-sections.js`, `ui/workspace/meeting-view-model.js`, `ui/workspace/meetings-model.js`, `ui/workspace/meetings-controller.js`, `ui/workspace/app.js`, `ui/workspace/workspace.css`
- Test: `ui/test/meeting-view.test.mjs`, `ui/test/meeting-sections.test.mjs`, `ui/test/meetings-controller.test.mjs`

**Interfaces:**
- Consumes: Task 1's module. The controller takes a new dependency, `panel` (a `panelStore`, kept in memory only by default). The view gets `ctx.panelSaved` (`panel.get()`).
- Produces view state:
  - `panel: null | { id, tab, show: boolean }`, for the meeting shown. `show` opens a closed panel for this meeting only.
  - `narrow: { on: false, tab: 'summary', now: null }`. The tab shown is `now ?? tab`, where a tab is `'summary'` or a panel tab. `now` is for this meeting only.
- Produces `panelView(p, mc) -> { open, tab, tabs, narrowTab }` in `meeting-view-model.js`, which both the view and the controller use.
- Produces controller methods `resized(width: number) -> boolean` (true when it crossed 760 px; it never draws) and `showPanel(id, tab)` (for this meeting only). Also the actions `meeting-panel-tab` (`data-tab`), `meeting-panel-open`, `meeting-panel-close` and `meeting-narrow-tab` (`data-tab`).
- Produces `peopleStack(p, mc)` in `view-meeting-tabs.js`, moved from `view-meeting-sections.js` without changes.
- Produces markup. Later tasks use these names:
  - `.ws-mtg-body[data-panel="open|closed"][data-narrow="summary|side"]` with the style `--ws-mtg-panel-w:<saved px>px`
  - inside it, `.ws-mtg-narrow-tabs`, `.ws-mtg-main`, `.ws-mtg-grip` and `aside.ws-mtg-side`

- [ ] **Step 1: Write the failing controller tests**
  - `'a picked tab carries to the next meeting, and one picked before notes doesn’t'`: with notes, pick Files; the next meeting with notes shows Files, and `tab` is saved. In a meeting with a transcript but no notes, the tab starts as Transcript. Pick Files there, and nothing new is saved. Before a transcript, the tab is Action items and nothing is saved.
  - `'what arrives while the meeting is open doesn’t change the tab'`, for notes and for the first transcript. After notes arrive, a tab picked is saved.
  - `'showPanel opens for this meeting only'`: from closed, `showPanel(id, 'transcript')` gives open and Transcript, and the store is unchanged. The next meeting is closed. With `showPanel`, picking a tab saves only `tab`, × saves `open: false`, and reopening saves `open: true`.
  - `'narrow tabs'`:
    - `resized(700)` returns true and shows Summary. `resized(650)` returns false. Going wide and back to narrow shows Summary again.
    - A tab picked stays for the next meeting, or Summary shows if that meeting doesn't have it. Picking a panel tab saves it by the same rules; picking Summary saves nothing.
    - After a time, `now` is Transcript, and the next meeting goes back to the tab before it.
    - A summary tab or Edit shows Summary.
    - Esc shows Summary, but not from a field, menu or dialog, and does nothing when wide.
  - `'load reads the panel only when it shows'`: check which parts are read when the panel is closed, on each wide tab, on narrow Summary and on each narrow panel tab. The transcript is still read once it has been saved.
  - `'focus'`: × focuses "Side panel", "Side panel" focuses the open tab, and a person's tasks in the people popover open Action items for this meeting only and focus its first row, or "+ Add".
- [ ] **Step 2: Write the failing view tests:** check § 1 and § 10.
  - The header has the faces and popover, and not "with …" or "Review N tasks". ⋯ has none of the four panes.
  - The wide tablist is "Side panel", and the narrow one is "Meeting", with Summary first. Each has one Tab stop. Each tab controls an `id` that exists, and the tab panels are named by `aria-label`, so both tablists can use them.
  - With 2 to review, the names are "Action items, 2 to review" and "Show the side panel, 2 to review". With 0, they leave out the count.
  - The divider is a focusable vertical separator, with `aria-valuemin="300"` and `aria-valuenow`. The panel has one "Action items" label, and "+ Add" at its top.
  - There is no panel without a meeting, or in Side by side. While editing, the panel and (when closed) "Side panel" are there.
  - Before a transcript, the wide main area has the explainer and the panel has only Action items. Narrow has no tabs, and shows both in one column.
  - While the transcript is saving, or couldn't be saved, the Transcript tab shows today's states.
  - Default's header HTML is the same as before the move. Save it as a string before moving `peopleStack`, and compare.
- [ ] **Step 3: Run** `node --test ui/test/meetings-controller.test.mjs ui/test/meeting-view.test.mjs ui/test/meeting-sections.test.mjs`. Expected: the new tests FAIL.
- [ ] **Step 4: Implement.**
  - `pick`, `open` and `ensureSelection` set `panel` when the meeting shown changes, and not on a redraw. If `narrow.tab` is a panel tab that the meeting has, that tab is also `panel.tab`, so both layouts share one panel body.
  - `aside.ws-mtg-side` is drawn when the panel is open, or when narrow shows a panel tab.
  - The CSS does all the layout, in the meeting section's existing container:

```css
.ws-mtg-body[data-panel="open"]{grid-template-columns:minmax(420px,1fr) 7px min(var(--ws-mtg-panel-w),calc(100cqw - 427px))}
.ws-mtg-narrow-tabs{display:none}
@container (max-width:759px){
  .ws-mtg-body,.ws-mtg-body[data-panel="open"]{grid-template-columns:minmax(0,1fr)}
  .ws-mtg-narrow-tabs{display:flex}
  .ws-mtg-grip,.ws-mtg-side-tabs,.ws-mtg-panel-open{display:none}
  .ws-mtg-body[data-narrow="summary"]>.ws-mtg-side,.ws-mtg-body[data-narrow="side"]>.ws-mtg-main{display:none}
}
```

  Scope the new rules to `#workspace-app[data-view="compact"]`, and let the explainer and action items share one column before a transcript. `--ws-mtg-panel-w` is always a checked number. Replace today's 300/280 px column and its 760 px rule. Keep `columnOn` and other code only where Default needs it, then remove Compact's Notes pane, "← Back to summary", "with …" (`withLine`) and "Review N tasks", with their tests. Rewrite the old pane tests in `meetings-controller.test.mjs` to § 2 and § 3; don't just delete them.
- [ ] **Step 5: Run** `npm test`. Expected: PASS, apart from link and change-view tests that still expect the old panes. List those in the task report, because Task 6 replaces them. No other test may fail.
- [ ] **Step 6: Commit** `feat(meetings): a side panel for action items, the transcript and files in Compact`

### Task 6: Links, changing view and Reset

**Files:**
- Modify: `ui/workspace/meetings-model.js`, `ui/workspace/meetings-controller.js`, `ui/workspace/meetings-settings-controller.js`, `ui/workspace/dock-controller.js`, `ui/workspace/dock-view.js`, `ui/workspace/view-meetings.js`, `ui/workspace/app.js`
- Test: `ui/test/meetings-model.test.mjs`, `ui/test/meetings-controller.test.mjs`, `ui/test/settings-meetings.test.mjs`, `ui/test/dock-model.test.mjs`, `ui/test/meeting-view.test.mjs`

**Interfaces:**
- Consumes: `showPanel`, `tabForDoc`, `panelView`, and the `panel` store.
- Produces:
  - `linkPanel(part) -> tab | null` in `meetings-model.js`: `transcript` and `files` give themselves, `tasks` gives `items`, and anything else gives `null`.
  - `meetingHash(id, pane, 'compact')`, which always ends in `/summary`
  - `open(id, pane = null, line = null, { docId = null } = {})`, also on `openMeeting`
  - `renderDock(page, def, layout, renderTab, { …, changed = false })`: Reset is enabled when the layout differs or `changed` is true. Compact's `meetings()` passes whether `ctx.panelSaved` has any field.
  - `attachDock({ …, extra: page => ({ get(), reset(), restore(saved) }) | null })`
- In Compact, `v.pane` is a link part that hasn't been used yet. It becomes `'summary'` once used.

- [ ] **Step 1: Write the failing link tests:** one for each row of § 8's link table, both wide and narrow, both when the window starts (`ensureSelection`) and through `open()`. Each checks the document, the panel tab, that nothing was saved, and the focus.

```js
test('Compact reads every part and writes only the summary', () => {
  assert.deepEqual(['summary', 'notes', 'transcript', 'files', 'tasks', 'people'].map(linkPanel), [null, null, 'transcript', 'files', 'items', null]);
  for (const pane of ['transcript', 'files', null]) assert.equal(meetingHash('m 1', pane, 'compact'), '#/meetings/m%201/summary');
});
```

  Also check these:
  - `'a link is used once'`: after × and a redraw, the panel stays closed, and focus doesn't move again.
  - `'a link to a meeting that’s gone changes no panel'`: with `selected: 'gone'` and `pane: 'transcript'`, the first meeting shows with its usual panel, and `pane` is `'summary'`.
  - Before a transcript, a link to Transcript or Files shows the explainer.
  - A notification, Today's card and the calendar show Summary when narrow. A meeting chosen in the list keeps the narrow tab.
  - During an edit of the same meeting, a document link keeps the edit and shows "Save or cancel your edit first." A time or panel link keeps the edit and opens the panel. A link to another meeting keeps the edit until the user comes back.
  - A late transcript answer after a move changes nothing.
- [ ] **Step 2: Write the failing tests for document links and changing view**
  - Settings' "Open the meeting" passes the id of the document it previews (`found.doc.id`), and opens that document's summary tab, even under More ▾ or when it isn't the main one. In Default it opens Notes on that document. The "Open meeting" button in the "Try a template" toast has no document yet, so it opens the summary as `/notes` does.
  - For each line of § 8's "Changing view": wide always opens Notes. Narrow Action items, Transcript and Files open the Default section with the matching name. An unsaved edit always opens Notes with the edited document. Plugin minutes, and a document not made yet, keep Default's document. From Default, each section opens as § 8 says, with no focus change and nothing saved. Notes shows `docView[id]`, or the main document, through `tabForDoc`. An unsaved edit opens in place, and narrow shows Summary.
- [ ] **Step 3: Write the failing Reset tests:** in Compact, Reset on the Meetings page and in Settings › Layout clears `w`, `open`, `tab`, `state.meetings.panel` and the page layout. Undo brings the saved panel and the layout back. Reset is available when only the panel has changed, and resets it. In Default, Reset doesn't change the panel and isn't made available by it. Other pages work as before.
- [ ] **Step 4: Run** `npm test`. Expected: the new tests, and those Task 5 listed, FAIL.
- [ ] **Step 5: Implement.** Use a link part only once the meeting it names is shown. If that meeting is gone, drop the part. Pass `docId` through both `openMeeting` functions in `app.js`. In `dock-reset`, `extra` is part of the change and its Undo, even when the layout itself is the same. `app.js`'s `extra` returns the panel only for Meetings while Compact is on screen, and `null` otherwise. `showFocusLine` now checks the panel tab shown instead of `pane === 'transcript'`.
- [ ] **Step 6: Run** `npm test`. Expected: PASS, with no failures.
- [ ] **Step 7: Commit** `feat(meetings): links, view changes and Reset follow the side panel`

### Task 7: Resizing, narrow windows, scrolling and focus

**Files:**
- Create: `ui/workspace/meeting-panel-dom.js`, `ui/test/meeting-panel-dom.test.mjs`
- Modify: `ui/workspace/app.js`, `ui/workspace/workspace.css`
- Test: `ui/test/browser/meetings-view-checks.mjs`

**Interfaces:**
- Consumes: `trackPress`, `holdLayout`, `fitPanel`, `maxPanel`, the `panel` store, `meetingsUi.resized`, and Task 5's markup.
- Produces:
  - `gripKey(key, shown, sectionWidth) -> number | null`: ← makes the panel 20 px wider and → makes it 20 px narrower, within the limits. Other keys give `null`.
  - `attachMeetingPanel(doc, { panel, resized, dragging, locked, nudge }) -> { drawn() }`. `app.js` calls `drawn()` after each Meetings draw.

- [ ] **Step 1: Write the failing unit tests**

```js
test('the divider’s keys move it 20 px within its limits', () => {
  assert.equal(gripKey('ArrowLeft', 360, 1200), 380);
  assert.equal(gripKey('ArrowRight', 310, 1200), 300);
  assert.equal(gripKey('ArrowLeft', 470, 900), 473);
  assert.equal(gripKey('Enter', 360, 1200), null);
});
```

- [ ] **Step 2: Run** `node --test ui/test/meeting-panel-dom.test.mjs`. Expected: FAIL, module not found.
- [ ] **Step 3: Implement the DOM module.**
  - A drag uses `trackPress` with the `ew` cursor and changes only `--ws-mtg-panel-w` and `aria-valuenow`. It saves `w` at the end; Escape goes back to the starting width. `dragging(true/false)` holds redraws.
  - The keys and double-click (360) save at once. When locked, drags, keys and double-click call `nudge()` and change nothing.
  - `drawn()` observes the new section with one `ResizeObserver`, and updates `aria-valuemax` and `aria-valuenow` (the width drawn, not the saved one).
  - When `resized(width)` returns true, set `data-narrow` and each narrow tab's `aria-selected` and `tabindex` directly, without a redraw. If focus was on something now hidden, move it to the tab shown. Never move it from the editor.
  - **Run Step 2 again.** Expected: PASS.
- [ ] **Step 4: Write the failing browser checks** in `meetings-view-checks.mjs`, with real pointers and keys. Cover wide, plus meeting sections of 759 and 760 px:
  - **Divider:** dragging, the keys and double-click change it; the width is back after a reload; the main area is at least 420 px, and a smaller window doesn't change the saved width. A snapshot update during a drag doesn't end it. When locked, resizing is refused, but tabs, × and "Side panel" work.
  - **Editor at 760 px:** focus the editor, type, select a range, scroll, then cross 760 px both ways. It is the same DOM element (put a marker property on it), with the same text, selection, scroll position and focus.
  - **Redraws:** send a snapshot update while the editor, and then transcript search, has focus. The text, cursor, focus and the editor's scroll position stay.
  - **Scrolling:** the main area (per meeting and document) and each panel tab (per meeting) go back to their own positions after a redraw, a tab change, opening another meeting and coming back, and crossing 760 px. A time doesn't scroll the summary. Its line is highlighted, focused and scrolled to once; after the user scrolls away, a redraw doesn't go back to it.
  - **Focus and keys:** every focus move in § 10, with arrow keys in both tablists. Hidden tabs and panels can't be reached with Tab, and aren't in the accessibility tree.
- [ ] **Step 5: Run** `PLAYWRIGHT_CORE=<path to playwright-core> WORKSPACE_E2E_ONLY=meetings-view node ui/test/browser/workspace-e2e.mjs`. Expected: the new checks FAIL. Run it outside the sandbox, as the testing guide says.
- [ ] **Step 6: Implement in `app.js`.** Keep scroll positions in maps that last until the app closes, not only in `captureScroll`. Save them on scroll and before each draw, as `main|<meeting>|<document>` and `<tab>|<meeting>`, and restore them when that content shows. Give `.ws-mtg-main` and `.ws-mtg-side` a `data-scroll` with that key. Save the editor's `scrollTop` as `editor|<meeting>|<document>`, and drop it when the edit ends. Don't save a 0 from something hidden. Make each transcript line focusable with `tabindex="-1"` in Compact only, and have `showFocusLine` focus and scroll to a new line once, inside the panel only. Default keeps its own scroll handling.
- [ ] **Step 7: Run** Steps 2 and 5 again, then `npm test`. Expected: PASS, with no failures.
- [ ] **Step 8: Commit** `feat(meetings): resize the side panel, and keep edits, focus and scrolling in place`

### Task 8: Check everything and update the docs

**Files:**
- Modify: `ui/test/browser/{meetings-view,meetings,meetings-default,meetings-settings,layout,compact,tasks-provider}-checks.mjs` and `workspace-e2e.mjs`, only where they expect the old panes or settings; `ui/test/browser/parity-allowed.mjs`, only for the settings card; `ui/workspace/tour/{script,runner}.js` and `ui/test/tour.test.mjs`; both designs listed under **Amends**; `.ai-run/guides/architecture/architecture.md`; `.ai-run/guides/testing/testing-patterns.md`

- [ ] **Step 1: Extend the Compact browser checks** to the rest of the spec's "Done when" item 6: ready, no notes, waiting, saving, failed, editing (with a conflict), Versions, Side by side, the panel closed, and narrow. Use both themes at 1000, 1440 and 1680 px, with the list open. At each, check `document.documentElement.scrollWidth <= innerWidth`, that no visible button in the meeting section is cut off, and that visible text is at least 10.5 px. Save a screenshot, and look at each one.
- [ ] **Step 2: Update the checks that expect the old panes.** Find them with `grep -rnE "openOn|actionItems:|meeting-back|meeting-pane|Review [0-9N]+ task|ws-mtg-items" ui/test/browser ui/workspace/tour`. Change each to check the same thing in the new layout. Don't remove a check unless the spec removes what it checks. Leave Default's checks alone, apart from the settings card and setup code that used the old keys.
- [ ] **Step 3: Update the tour** so its Meetings and settings stops show the panel, Transcript beside the summary, editing in place, and the new setting. Update the number of stops everywhere if it changes.
- [ ] **Step 4: Run the browser sets one by one:** Step 5 of Task 7's command, with `WORKSPACE_E2E_ONLY` set to `meetings`, `meetings-view`, `meetings-settings`, `layout`, `compact`, `tasks-provider` and `parity`. Expected: no failed checks, and no new allowed difference except the settings card. Don't record the parity baseline again.
- [ ] **Step 5: Update the docs.** Add a note dated with the day of the change to both designs, saying what changed and linking to this spec. In the architecture guide, update Meetings (modules, the panel's storage, the setting, links). In the testing guide, update the descriptions of any checks that changed. Check `git grep -nE "open_on|openOn|columnOn|withLine"`: what's left must be for Default or for carrying old settings over.
- [ ] **Step 6: Run the gates, in this order:**
  1. `make check`: exit 0. Earlier plans list one profile test that fails on this Mac even without changes (`ai::profiles::tests::detects_native_and_codemie_states_and_caches`; see `docs/superpowers/plans/2026-11-25-reply-voice.md`). If it fails, run it alone on the commit before Task 1 and report both results. Don't call the gate passed.
  2. The full browser run, without `WORKSPACE_E2E_ONLY` (over 10 minutes, so run it in the background): no failed checks.
  3. `make tour`: every stop passes. Look at the Meetings and settings screenshots in its report.
- [ ] **Step 7: Commit** `test(meetings): cover the side panel everywhere, and update the guides`
- [ ] **Step 8: Report** the results with their real numbers, the screenshots, anything skipped, and how each Review Focus item was tested. Don't push.

---

## Spec coverage

| Spec | Tasks |
|---|---|
| § 1 Layout, § 2 Panel behaviour | 1, 5, 7 |
| § 3 Narrow | 5, 6, 7 |
| § 4 Editing in place | 3, 6, 7 |
| § 5 Document tools | 3, 4, 5 |
| § 6 Folded action items | 2 |
| § 7 Setting and Reset | 1, 6 |
| § 8 Links and changing view | 3, 6 |
| § 9 Loading, redraws and scrolling | 4, 5, 7 |
| § 10 Accessibility | 3, 4, 5, 7, 8 |
| Documents, Done when | 8 |
