# Compact Meetings revert, search and smaller header Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put Meetings back to the workspace-app state (06111ca) with plugin templates kept, make the list's search always shown, and shrink Compact's meeting header and summary fonts to Compact's tokens.

**Architecture:**
- Task 1 is a `git revert` series of the side panel and text-loss commits, newest first, with conflicts resolved in favour of the plugin templates edits.
- Task 2 changes the list header in `view-meetings.js`.
- Task 3 is Compact-only CSS in `workspace.css`, scoped under `html[data-view="compact"]` / `#workspace-app[data-view="compact"]`.

**Tech Stack:** plain ES modules in `ui/`, node:test, Playwright browser sets, Rust (Tauri v2) in `src-tauri/`.

**Spec:** `docs/superpowers/specs/2026-12-02-compact-meetings-revert-design.md`

## Global Constraints

- **Git:**
  - Local commits only on `feat/workspace-next`: no push, PR, branch or worktree.
  - No `git reset`, `stash`, `clean`, `checkout --` or `restore`, and no amend.
  - Stage files by name. `git revert --no-commit` with explicit conflict resolution is allowed in Task 1.
  - Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Name rule:** run the forbidden-name grep given in your dispatch before every commit. It must print nothing.
- **Workspace changes** go through the store's `mutate`. After a native response or record shape changes, regenerate the contract fixtures and commit the JSON with the change (see `.ai-run/guides/testing/testing-patterns.md`).
- **Default:** no change beyond the always-shown search. Its parity checks pass with the allowed differences as at 06111ca, plus that one.
- **Keep the plugin templates edits:**
  - `docTemplateKind`, `templateLinkLabel` and the `isPluginTemplate` import in `meetings-model.js`.
  - "From plugins" in the template menu, the plugin badge in Make notes and `fromPlugin` in `view-meeting-tabs.js`.
  - The templates changes in `view-meetings.js`, the settings files and the tour stops T88–T90.
- **Test data:** use invented people in tests.
- **Browser sets:** `PLAYWRIGHT_CORE=$(ls -d ~/.npm/_npx/*/node_modules/playwright-core | head -1) WORKSPACE_E2E_ONLY=<set> node ui/test/browser/workspace-e2e.mjs`. cargo is at `~/.cargo/bin`, and raw cargo runs from `src-tauri/`.
- **Desktop:** don't drive the real desktop. `make tour` is headless and allowed.

## Review Focus

1. **A meeting-view settings file saved by this branch with `sidePanel`** loads after the revert, without error, using `actionItems`/`openOn` or their defaults. Pinned in Task 1, Step 3.
2. **A plugin template's document after the revert** still says "Plugin template" and offers "View the template", not "Edit the template". Pinned by the existing templates tests, which must still pass in Task 1, Step 5.
3. **Old links `#/meetings/<id>/transcript|tasks|notes`** open in Compact as they did at 06111ca, with no blank page. Pinned by the restored 06111ca tour stops and meetings browser checks (Task 1, Step 5).
4. **Typing in the always-shown search, then a background refresh,** keeps the typed text and the focus. Pinned in Task 2, Step 1.
5. **A long meeting title in Compact at 1000 px** wraps at the new 20 px size without covering the actions. Pinned in Task 3, Step 1.

---

### Task 1: Revert the side panel and text-loss work

**Files:**
- Revert:
  - the 19 side panel commits `003d6e9 d03d918 c16c294 9b0c1c6 1cd7fe3 0efd346 2c96d19 798c67d 1c3c4e3 ff49061 0de38bd 29b9f95 9020da2 75ab0ed cb36084 44ca295 f627c3a ed7313a b213c9c`
  - the text-loss commits `1802dd3 8f3d0de c41f9d0 de6fa30 cab91a9`
  - The reverts run newest first: `cab91a9` back to `003d6e9`.
- Keep, with this header line added under the title: `**Reverted on 2026-12-02** by \`2026-12-02-compact-meetings-revert-design.md\`.`
  - `docs/superpowers/specs/2026-12-01-compact-meetings-side-panel-design.md`
  - `docs/superpowers/plans/2026-12-01-compact-meetings-side-panel.md`
- Test: `src-tauri/src/workspace/meetings/model.rs` (unit test module)

**Interfaces:**
- Produces: the meetings window code as at 06111ca, plus the templates edits. Tasks 2–3 edit `view-meetings.js`, `view-meeting-tabs.js` and `workspace.css` on top of it.

- [ ] **Step 1: Record BASE and check the commit list**

Run: `git log --oneline 06111ca..cab91a9`. Expected: exactly the 24 commits listed above. If it shows others, stop and report.

- [ ] **Step 2: Revert newest first, without committing**

Run: `git revert --no-commit cab91a9 de6fa30 c41f9d0 8f3d0de 1802dd3 b213c9c ed7313a f627c3a 44ca295 cb36084 75ab0ed 9020da2 29b9f95 0de38bd ff49061 1c3c4e3 798c67d 2c96d19 0efd346 1cd7fe3 9b0c1c6 c16c294 d03d918 003d6e9`

On each conflict:
- Keep every plugin templates and tour-fix line (from Global Constraints).
- Drop every side panel line.
- Then `git add <file>` each resolved file and run `git revert --continue`. Repeat until the sequence ends.

Afterwards, `git diff 06111ca -- ui/workspace ui/test src-tauri/src/workspace/meetings` must show only templates and tour-fix changes. Inspect it.

Keep the two side panel docs: restore them from HEAD with `git show HEAD:<path> > <path>` and add the "Reverted" line.

- [ ] **Step 3: Write the stored-settings test**

In `meetings/model.rs`'s test module, add `a_saved_side_panel_setting_still_loads`.
- Feed the settings reader the JSON `{"actionItems":"column","openOn":"summary","sidePanel":"transcript"}` (use the module's existing load or parse entry point).
- Assert that it parses.
- Assert that `actionItems` and `openOn` keep `"column"` and `"summary"`.

- [ ] **Step 4: Run it**

Run: `cd src-tauri && ~/.cargo/bin/cargo test --lib a_saved_side_panel_setting_still_loads`. Expected: PASS. If it fails, make the reader ignore unknown keys, and re-run.

- [ ] **Step 5: Run the gates**

Run:
- `make check` (expected exit 0)
- `cd src-tauri && ~/.cargo/bin/cargo test --lib contract_fixture` (expected: none stale; regenerate per the testing guide if stale and commit the JSON)
- the browser sets `meetings`, `meetings-view`, `meetings-settings`, `layout`, `compact`, `plugins` and `parity` (each expected: 0 failed)

Expected parity: no allowed differences beyond 06111ca's `parity-allowed.mjs`.

- [ ] **Step 6: Run the tour**

Run: `make tour`. Expected: every stop passes; the stop count may differ from 90. Paste the report path in the task report.

- [ ] **Step 7: Commit**

```bash
# run the forbidden-name grep from your dispatch: it must print nothing
git add <every resolved file by name> docs/superpowers/specs/2026-12-01-compact-meetings-side-panel-design.md docs/superpowers/plans/2026-12-01-compact-meetings-side-panel.md
git commit -m "revert(meetings): take out Compact's side panel and the fixes built on it

Back to workspace-app's Meetings (06111ca); plugin templates stay.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

### Task 2: The meetings list's search is always shown

**Files:**
- Modify: `ui/workspace/view-meetings.js` (list header, around the `search` const), `ui/workspace/meetings-controller.js` (`meeting-search-open` and `/` handling), `ui/workspace/meetings-model.js` (`searchOpen`, if nothing else uses it)
- Test: `ui/test/meeting-view.test.mjs` (or the test file holding the list header tests at 06111ca), `ui/test/browser/meetings-checks.mjs`, `ui/test/browser/parity-allowed.mjs`

**Interfaces:**
- Consumes: Task 1's `view-meetings.js`.
- Produces: `markMatch(text: string, q: string) => string` in `view-meetings.js`. It returns HTML-escaped text with each case-insensitive match of the trimmed `q` wrapped in `<mark>`.

- [ ] **Step 1: Write the failing tests**

Unit:
- `the search field is drawn with an empty query`: the list HTML for `v.q = ''`, `searchOpen: false` contains `id="meetings-search"` and the placeholder `Search titles and people`, and contains no `data-action="meeting-search-open"`.
- `markMatch marks every match and escapes the rest`: `markMatch('Philips <b> philips', 'PHIL')` returns `'<mark>Phil</mark>ips &lt;b&gt; <mark>phil</mark>ips'`, and `markMatch('Sync', '')` returns `'Sync'`.
- `rows mark the query in the title`: with `q = 'philips'`, the row for an invented meeting "Philips pilot kickoff" contains `<mark>Philips</mark>`.

Browser (both views):
- Type `phil` into `#meetings-search`, call `__refresh()`, and assert that the input still holds `phil` and is `document.activeElement`.
- Press `/` with focus in the page body, and assert that `#meetings-search` is focused.

- [ ] **Step 2: Run them to see them fail**

Run: `node --test ui/test/meeting-view.test.mjs`. Expected: the three new tests FAIL.

- [ ] **Step 3: Implement**

- Draw the `<label class="ws-search">…</label>` always.
- Remove the 🔍 button and the `meeting-search-open` action. `/` focuses the field instead of opening it.
- Remove `searchOpen` if it is now unused.
- Use `markMatch` on the row title and on the people names the search matches.
- Add the one Default allowed difference ("the meetings list's search field is always shown") to `parity-allowed.mjs` in the file's existing format.

- [ ] **Step 4: Run the tests**

Run: `npm test`, and the browser sets `meetings`, `meetings-view` and `parity`. Expected: 0 failed.

- [ ] **Step 5: Commit**

`feat(meetings): the list's search is always there, and marks what matches`, with the files staged by name.

### Task 3: Compact's meeting header and summary use Compact's sizes

**Files:**
- Modify: `ui/workspace/workspace.css`. Base rules: `.ws-mtg-head-copy h2` (fixed 24px sans, ~line 2598), `.ws-md`, `.ws-md h2` and `.ws-md h3` (~lines 2769–2771), and `.ws-mtg-head` gap and margin. Add only Compact-scoped overrides; Default's rules stay byte-identical.
- Test: `ui/test/browser/meetings-checks.mjs` (Compact block), `ui/workspace/tour/script.js` only if a stop's picture now matches another's.

**Interfaces:**
- Consumes: Task 1's markup classes (`.ws-mtg-head`, `.ws-mtg-head-copy h2`, `.ws-md`).

- [ ] **Step 1: Write the failing browser check**

In Compact at 1400, open a ready seeded meeting and assert the computed styles:
- `.ws-mtg-head-copy h2`: `font-size` `20px` and `font-family` equal to `getComputedStyle(document.body).fontFamily`.
- `.ws-md`: `font-size` `13px`.
- `.ws-md h2`: `font-size` `15px` (that is, `var(--ws-fs-heading-lg)`).
- `.ws-mtg-head`: `margin-bottom` `≤ 8px`.

In Compact at 1000, give the meeting a 120-character invented title and assert that the title's bounding box doesn't overlap the head's `.ws-actions` box.

In Default at 1400, assert that the title is still `24px`.

- [ ] **Step 2: Run it to see it fail**

Run the `meetings` browser set. Expected: the new Compact assertions FAIL (title 24px).

- [ ] **Step 3: Implement the Compact overrides**

Scope them under `#workspace-app[data-view="compact"]`:
- Title: `font-family: var(--font-ui); font-size: var(--ws-fs-title); line-height: 26px; letter-spacing: 0`.
- Head: `gap: 4px; margin-bottom: 8px`.
- `.ws-md`: `font-size: var(--ws-fs-body); line-height: var(--ws-lh-body)`.
- `.ws-md h2`: `font-size: var(--ws-fs-heading-lg); line-height: 22px`.
- `.ws-md h3`: `font-size: var(--ws-fs-heading-sm)`.

- [ ] **Step 4: Run the gates and the tour**

Run the browser sets `meetings`, `meetings-view`, `layout`, `compact` and `parity`, then `make tour`. Expected: 0 failed, and every tour stop passes.

- [ ] **Step 5: Commit**

`style(meetings): Compact's meeting header and summary use Compact's type sizes`, with the files staged by name.
