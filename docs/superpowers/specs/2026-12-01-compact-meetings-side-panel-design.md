# Compact Meetings side panel · design

**Reverted on 2026-12-02** by `2026-12-02-compact-meetings-revert-design.md`.

**Status:** approved by the user on 2026-12-01, after the builder check (no open questions), including the choices marked **[call]**. The user picked layout B from three clickable mockups, accepted the mockup of its other cases ("looks ok"), and picked build approach 1.
**Order:** first of four designs: Meetings, templates, models and harnesses, then Ask. Each gets its own design.
**Amends:** `2026-11-23-meetings-view-design.md` (the strip, panes, action items column, settings and links) and `2026-11-30-default-view-parity-design.md` § 5 (Compact's column, links and changing view).
**Mockups:** `meetings-compact-layouts.html` (option B) and `meetings-side-panel-cases.html`, in `.superpowers/brainstorm/94765-1796110968/content/` (local, git-ignored). Where a mockup and this document differ, this document wins.

Decisions are marked **[user]** (picked or accepted by the user) or **[call]** (the designer's call, for the user to check).

## Intent

The user wants Compact's Meetings page to take some ideas from Default. Compact keeps the summary and action items together, but hides Transcript, Notes and Files behind ⋯, so the transcript can't be read beside the summary. Edit leaves the summary for a separate Notes screen. The action items in the notes repeat the ones in the column.

The new layout keeps the summary in view. Action items, Transcript and Files share a panel beside it, and editing happens in place. The user didn't give a further reason; this intent comes from their request and choices.

## Goals

- Read the summary and the transcript side by side.
- Click a time in the summary to see that line in the transcript, without losing the summary.
- Edit a document with the transcript beside it.
- Reach Transcript and Files without ⋯.
- Keep every document tool Compact has today.

## Non-goals

- Changing Default, or a Meetings layout chosen separately from the app's view.
- Moving the panel to another part of the page, or showing two of its tabs at once.
- Changes to the meeting list, meeting records, transcripts, notes runs, rules, tasks, the task provider or plugin slots.
- Note templates and pinned tabs. They stay as they are; templates are the next design.

## Anti-goals

- **Lost text.** An unsaved edit survives every redraw, panel change, meeting change, window resize and view change.
- **The only copy of an action item hidden.** See § 6.
- **A lost place.** Using the panel never scrolls the summary or the editor, and the reverse.
- **A lost tool.** Every tool in § 5 stays within reach.
- **A changed Default.** Default's parity checks pass with no new allowed differences, except the settings card in § 7.

## Constraints

- `viewOf(settings)` stays the only test for which screens to draw. Default's markup, dock and v1 layout key don't change. Compact keeps `MEETINGS_DOCK` and its v2 key.
- The window stays plain ES modules, with pure views and models. Preference and panel rules go in pure modules.
- Workspace changes go through `mutate`. Panel preferences belong to this device and use browser storage. If storage fails, the panel works with the defaults.
- `origin/workspace-app` has four commits this branch lacks, and they conflict with it in 12 files, including `app.js` and `workspace.css`. Merge them first, as separate work, including any parity baseline changes their Tasks work needs. "No new allowed differences" below is measured from the merged result. **[call]**

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **1. The panel is part of Compact's meeting section** | Matches the mockups: the title and strip span both columns, and narrow tabs fit naturally. The panel needs its own resizing and saved state, and can't be dragged elsewhere. | **Picked by the user** |
| 2. The panel is a page section in the dock | Reuses the dock's resizing and storage. But the title and strip sit above the summary only, narrow tabs need special handling, the v2 layout must change, and the panel can be dragged away from its summary. | Not picked |
| One shared layout for Default and Compact | Changes to Compact could change Default. | Ruled out |

The layouts considered were **A** (everything in tabs: simple, but no side-by-side reading), **B** (picked by the user) and **C** (movable sections: flexible, but busy, and needs a wide window).

## Design

### 1. Layout **[user]**

```
┌ list ─┬ title                                                        ┐
│       │ date · Teams  (JV)(AB)(TM)(PN) 6 people                      │
│       │ run line, only during a run                                  │
│       │ [Formal][Short summary][More ▾]   [Copy][Edit][⋯][Side panel]│
│       ├ main area ──────────────────┬ Action items 2│Transcript│Files×│
│       │ summary, editor, or why     │ the panel tab's content         │
│       │ there is no transcript      │                                 │
└───────┴─────────────────────────────┴─────────────────────────────────┘
```

- **Header:** Default's faces and "N people" replace "with …" and open the same people popover. Share Default's renderer instead of copying it. The run line, plugin chips and plugin lines stay. The popover's task links open Action items.
- **Strip:** the summary tabs, More ▾ and the Copy / Make / Try again / "Writing…" rules stay. Edit is a visible button, shown only for a document's current version. "← Back to summary" and "Review N tasks" go.
- **Main area:** always the summary (including a plugin's minutes), the editor, Side by side, or today's explainer when there is no transcript.
- **Panel:** today's `actionItems`, `transcriptTab` and `filesTab`, with all their features: transcript search, speakers and "Who is this?", task actions and Undo, file previews. The Action items tab shows the number to review, whichever tab is open. There is no second "Action items" heading inside it; "+ Add" stays at the top.
- With no meeting selected, there is no panel.

### 2. Panel behaviour (wide)

"Wide" means the meeting section is at least 760 px, today's breakpoint, not the window.

- **Size:** 360 px to start, from 300 to 600 px. Drag the divider, or focus it and use ←/→ in 20 px steps. Double-click resets it. **[user]** for resizing, **[call]** for the numbers.
- **Room for the summary:** the main area never goes below 420 px. The panel is drawn narrower if it has to be, but its saved width doesn't change. **[call]**
- **Closing:** × closes the panel, and the main area takes the full width. "Side panel" then shows in the strip, with the number to review. **[user]** for closing, **[call]** for the count.
- **Saved on this device [user]:** `codemie.meetings.panel.v1` holds `{w, open, tab}`. `w` is saved on resize, `open` when the user closes or reopens the panel, and `tab` when they pick a tab. Check each field by itself: a bad one counts as not saved.
- **Nothing saved:** § 7's setting gives the missing `open` and `tab`. "Closed" means closed, with Action items as the tab once it is opened. "Transcript" and "Action items" mean open on that tab.
- **Opened for one meeting only [call]:** a time, task quote or link that shows a panel tab opens the panel if needed, for the current meeting. Nothing is saved. The next meeting uses the saved state. If the user picks a tab, closes the panel or reopens it, that action is saved as usual.

**Which tab shows when a meeting opens [user]:**

| Meeting | Tab |
|---|---|
| Has a document or plugin minutes | the saved tab, else the setting's |
| Has a transcript, but no document or minutes | Transcript. A tab picked here is for this meeting only and isn't saved. **[call]** |
| No transcript yet (`hasTranscript` is false), even with plugin minutes | Action items, the only tab. Picking it saves nothing. |

- The last row wins over the first. **[call]** A closed panel stays closed in all three cases.
- If notes arrive while the meeting is open, the tab doesn't change. If the first transcript arrives, Transcript and Files appear and the current tab stays. **[call]**
- While a transcript is being saved from Teams, the Transcript tab shows today's saving or error state.

### 3. Narrow **[user]**

Under 760 px, there is one column, with **Summary · Action items · Transcript · Files** above it. The divider, × and "Side panel" aren't drawn, and the saved `open` has no effect.

- It starts on Summary, also each time the section goes from wide to narrow. After that, the tab stays when the user opens another meeting. If that meeting doesn't have it, Summary shows. **[call]**
- Picking a panel tab saves `tab` by § 2's rules. Picking Summary saves nothing. Going back to wide uses § 2's rules. **[call]**
- A time opens Transcript, for this meeting only; Summary goes back to the same scroll position. Opening another meeting afterwards shows the tab from before the time was clicked.
- Choosing a summary tab or Edit shows Summary. Copy and Edit still act on the shown document, and their tooltips name it. **[call]**
- Before a transcript, the tabs aren't drawn: the explainer and action items are in one column, as today. **[call]**
- Esc outside a field, menu or dialog goes back to Summary. In a wide section it doesn't close the panel. **[call]**
- Resizing across 760 px never replaces the editor, its focus, its cursor or its text.

### 4. Editing in place **[user]**

- Edit, and any other way to start an edit in Compact, puts today's editor in the main area. The strip shows "Editing <name>", Cancel and Save, plus "Side panel" while the panel is closed. The summary tabs and ⋯ come back when the edit ends.
- The panel stays as it was and fully works: tabs, transcript search, task actions and resizing. If the panel is closed, starting an edit doesn't open it. **[call]** (The mockup opens Transcript to show the idea.)
- Saving, conflicts ("start again from it"), "Your earlier edit" and the discard question work as today. After Save or Cancel, the same document shows as the summary tab.
- Moving to another meeting or page keeps the edit. Coming back shows it again.
- There is still one edit at a time. In Compact, if another edit has unsaved changes, Edit first asks today's "Discard your changes?". Cancel keeps the first edit. Today that edit is replaced without asking. Default doesn't change. **[call]**
- A link or timestamp never closes an edit. A document link to the same meeting leaves the edit open and shows the toast "Save or cancel your edit first." **[call]**

### 5. The Notes screen goes; its tools stay **[user]**

| Tool on the Notes screen | New place in Compact |
|---|---|
| Document picker | Summary tabs and More ▾, which already list every document |
| New summary, and the Make notes form | ⋯ › Make notes with…, and "More options…" on the "No <name> yet" card; both open today's dialog |
| Copy | Copy in the strip |
| Edit | Edit in the strip, so it leaves ⋯ |
| Save a copy · Make again · Delete | ⋯, as now |
| Make it the main notes · Edit the template | added to ⋯ |
| Versions | ⋯ › "Versions…", when there is more than one |
| Side by side | ⋯ › "Side by side", when there are two or more documents |

⋯ no longer lists Transcript, Notes, Action items or Files. Its other items stay, including the folder actions, Download again, Import, hiding, Show in calendar and plugin items. Document tools act on the shown document, and aren't there for a plugin's minutes or a document not made yet.

- **Versions… [call]** puts a row above the document with today's version select and Close. An earlier version keeps its "You're reading version…" bar, with "Back to the current one" and "Use this version". Copy and Save a copy use the version shown. Edit isn't offered for an earlier version. Close goes back to the current one.
- **Side by side [call]** uses today's two document columns in the full width of the meeting section. The list folds as today, the panel is hidden without changing what's saved, and the strip shows "Side by side" and Done. Done or Esc goes back, and the list and panel return as they were. A time, or a link to a panel tab or document, ends Side by side first. In a narrow section, the two documents are stacked, as today.

### 6. Action items in the notes **[user, with a safety rule]**

In the summary, Compact folds the notes' own action items section under "Action items in these notes · N". It is closed when a document is first shown, and opens with a click. Whether it's open is kept per document until the app closes.

- The section starts at a heading whose whole text is "Action items" (any case), and ends before the next heading of the same or a higher level. N is its number of table body rows or top-level list items. Without either, no number shows. If there are several such sections, each folds.
- **Safety rule [call]:** the section folds only while the meeting has at least one task found in notes: a task of the meeting, from the active provider, with a transcript line (`line`) or quote (`quote`). Tasks the user added by hand have neither, so they don't count. Dismissed tasks don't count either. Without such a task the section shows in full, because it may be the only copy.
- Headings in other words or languages don't fold. **[call]**
- This changes only how the summary looks in Compact. It doesn't change the file, Copy, Save a copy, the editor, Side by side, earlier versions, plugin minutes or Default.

### 7. Settings **[user]**

In Settings › Meetings › Note templates, the "When you open a meeting" card replaces "Open a meeting on" and "Show action items beside the summary" with one choice:

> **Side panel starts on:** Action items | Transcript | Closed
> Used until you change the panel yourself. Choosing here starts it fresh.

Pinned summary tabs and "Used in Compact view." stay.

- **Native:** `MeetingSettings` gets `sidePanel`: `"items"` (the default), `"transcript"` or `"closed"`. Anything else is refused with "Choose Action items, Transcript or Closed." on field `sidePanel`. `openOn` and `actionItems` leave the snapshot, and an update that sends either is refused like any other unknown key.
- **Saved settings:** whenever stored settings without `sidePanel` are read, the old choices carry over, the first match winning: `actionItems: false` → `closed`; `openOn: "transcript"` → `transcript`; anything else → `items`. If `sidePanel` is there, the old keys are ignored. The next save writes only `sidePanel`. Reading never loses another meeting setting.
- **Starting fresh [call]:** after native saves a different choice, the window clears `open` and `tab` from the saved panel state and any tab opened for one meeting. The width stays. A refused save clears nothing.
- **Reset page layout [call]:** resetting the Meetings layout in Compact also clears all saved panel state, width included. Reset is available when either the page layout or the panel differs from its default. Default's reset doesn't touch the panel.

### 8. Links and changing view

The link format stays `#/meetings/<id>/<part>`. Compact reads every part, then writes `/summary`, because the panel's state is a preference, not part of the link. **[call]**

| Link or way in | Compact |
|---|---|
| `/summary`, none or unknown | The summary. The panel follows § 2; narrow shows Summary. |
| `/notes` **[user]** | The same as `/summary` |
| `/transcript`, `/files` | The summary, with that tab open for this meeting |
| `/tasks` | The same with Action items, and focus on its first row, or on "+ Add" when there are no rows |
| A time, or a task quote | Transcript, with that line highlighted and scrolled into view |
| Settings › Meetings' "open the latest document" | The summary tab of the document that action names, even when it's under More ▾ or isn't the main document |

- The part is used once, when the link arrives, so a redraw never opens the panel or moves focus. In a narrow section, the named tab shows. Before a transcript, a link to Transcript or Files shows the explainer.
- A notification, Today's card, Open notes in the calendar, or choosing a meeting in the list has no part. In a narrow section, the first three show Summary, and choosing in the list follows § 3.
- As now, if the user moves on before a transcript or document has loaded, the late answer doesn't take them back.

**Changing view** keeps the selected meeting, its filters, the document shown and any unsaved edit. Side by side ends first, as now.

- **Compact → Default:** Notes opens, with the same document. From a plugin's minutes or a document not made yet, Default keeps the document it had chosen. If a narrow section shows Action items, Transcript or Files, Default opens Tasks, Transcript or Files instead. An unsaved edit always opens Notes, with the edited document. **[call]** A wide panel's tab doesn't count, or almost every change would open Tasks.
- **Default → Compact:** Notes opens the summary with the same document. Transcript, Files and Tasks open that panel tab for this meeting, with no focus change. An unsaved edit opens in place, and in a narrow section Summary shows. **[call]**
- Each view's saved layout stays its own. Default never reads or writes the panel's saved state.

### 9. Loading, redraws and scrolling

- The page reads only what is on screen: the document shown, and a version or Side by side document when open; the files for the Files tab; the glossary for the Transcript tab. The transcript still loads as soon as it is saved, as now, because the summary and tasks use it. A closed panel reads nothing more, and a hidden one reads nothing until it shows.
- Today's loading, error and Try again states stay. An error in the panel never hides the summary, and the reverse.
- A redraw keeps separate scroll positions for the main area (per meeting and document) and for each panel tab (per meeting), until the app closes. Narrow and wide use the same positions.
- A redraw keeps focus. In the editor and in transcript search, it also keeps the cursor and the text. While the divider is being dragged, a redraw doesn't end the drag or change its width.
- A new highlighted line scrolls only the panel, and only once, not on every redraw.

### 10. Accessibility

- The summary tabs stay a tablist. The panel's tabs are a second one, labelled "Side panel", or "Meeting" when narrow, where Summary is the first tab. Each has one Tab stop and arrow-key movement, and is linked to its tab panel. In a wide section, the panel is an `aside` labelled "Side panel".
- The Action items tab is named "Action items, 2 to review", and "Side panel" is named "Show the side panel, 2 to review". With nothing to review, both leave out the count.
- The divider is a focusable vertical separator labelled "Resize the side panel", with its current, minimum and maximum width. Its maximum is the largest width that fits.
- × moves focus to "Side panel", and "Side panel" moves it to the open tab. A time moves focus to its line in the transcript. Closing Versions or Side by side moves focus to ⋯. Starting an edit focuses the editor; Save and Cancel move focus to Edit. The panel opening by a setting or at start never moves focus.
- Both themes keep today's focus rings, contrast and minimum text size. Nothing is cut off and the page doesn't scroll sideways at 1000, 1440 and 1680 px with the list open.

## How the work is split

| Part | Where |
|---|---|
| Panel rules: checking saved state, which tab shows, widths, wide and narrow | a new pure module in `ui/workspace/` |
| Compact's section, header, strip, menu and panel | `view-meetings.js`, `view-meeting-tabs.js`, `meeting-view-model.js` |
| Default's people renderer, moved without changing its output | from `view-meeting-sections.js` to a shared place |
| Actions, links, edits, loading and changing view | `meetings-controller.js`, `meetings-model.js`, and the wiring in `app.js` |
| Folding action items | a Compact-only option in `markdown.js`; everything else renders the same |
| The setting | `model.rs`, `library_ops.rs`, `view-settings-meetings.js`, `meetings-settings-controller.js` |
| Resetting the layout | `dock-controller.js`, `dock-view.js` and `settings-layout.js`, only as far as Reset needs |
| Sizes and the 760 px container rule | `workspace.css`, under Compact |

There is no new Tauri command, workspace operation, AI run or Microsoft permission. Remove code this change leaves unused, such as Compact's Notes pane, "← Back to summary" and "with …", but only once Default has no use for it.

## Documents to amend

- Add a dated note to both designs listed under **Amends**.
- Update Meetings in `.ai-run/guides/architecture/architecture.md`, and the checks in `.ai-run/guides/testing/testing-patterns.md` if their descriptions change.

## Done when

1. **Rules:** unit tests cover every row of the tab table, saved, missing and bad preferences, width limits, narrow tabs, tabs opened for one meeting, starting fresh and the page reset.
2. **Links, views and edits:** tests cover every row of the link table and every view change. They also cover edits in place: a conflict, the discard question, typing during a save, and a late answer.
3. **Tools:** tests find each tool in § 5 in its new place, and check which document and version it acts on.
4. **Folding:** tests cover tables, lists, nested headings, several sections, no tasks, only hand-added tasks, and tasks found in notes. They confirm the raw text and Default's output don't change.
5. **Native:** Rust tests cover the new choice, refused values, the removed keys, each carry-over and which wins, and that no other setting is lost. Regenerate and review `meeting-view-settings.json`, `meeting-rules-cases.json`, `changes-since.json` and any other contract fixture that changes.
6. **Browser, Compact:** both themes at 1000, 1440 and 1680 px, plus a meeting section on each side of 760 px. The checks cover ready, no notes, waiting, saving, failed, editing, Versions, Side by side, the panel closed, and narrow. They use real drags and keys, and check scrolling, focus and typing through redraws and resizes.
7. **Browser, Default:** its checks pass, and so does the parity set, with no new allowed difference except the settings card.
8. **Gates:** `make check`, the full browser run, and `make tour` with its Meetings and settings stops updated all pass. Nothing drives the user's real desktop.

## Left to the builder

- Module, function, action and CSS names.
- How the layout changes at 760 px, as long as the editor survives it and tabs that aren't shown can't be focused or read by a screen reader.
- How one-meeting tabs and scroll positions are held in view state.
- Exact spacing and icons, using Compact's existing sizes and components.
