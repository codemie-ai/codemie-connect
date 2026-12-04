# Default view parity · design

**Status:** approved by the user on 2026-11-30, after the builder check. The user picked approach A, then ruled: *"keep in both views. default should be like original, it's just a matter of automation"*. So the Automations changes stay in both views, and Default otherwise follows the original.
**Baseline:** `origin/workspace-app` at `1969384` since 2026-12-01, and `ea5d251` before that. "The original" below means the app at the baseline commit. It was captured again from that commit's own `ui/`, because `workspace-app` gained the Tasks Archive (and Dismiss now deletes) and Echo 0.10.7's plugin API (`2026-11-30-tasks-archive-design.md`). Default has the Archive as the original does, and no allowance was added.
**Amends:** the "both views" decisions in `2026-11-22-workspace-next-rollout-design.md` and in the compact view, reply, meetings view, menu-bar count and Ask designs (see "Documents to amend").

## Intent

This branch changes screens for people who never asked for a change. The user wants the original app fully supported: *"all should be off by default to have fully support current view"*. With default settings, Connect looks and works like the original. The new screens live in Compact, and the new app-wide features are off until turned on.

## Goals

- **Default** draws the original Meetings, Today, reply and Tasks screens.
- **Compact** keeps the screens this branch has now.
- **Ask, quick capture and the menu-bar count** are off by default, in both views. Ask and the menu bar use the switches they already have.
- **Saved choices are kept.** Settings from the original app have none of these keys, so all three start off. An install that ran this branch may have saved `askInMenu: true` or `menuBar.replies: true`. Those stay on until the user turns them off.
- **In Default, no reply is sent without Review & send.**

## Non-goals

- A switch per changed screen (approach C).
- Removing features or deleting data: Ask history, Todoist, voice, automations and pins stay.
- Reverting bug fixes, performance work, native storage changes or new Settings pages, templates and automation choices.
- Changing Compact, apart from Ask, quick capture and the menu-bar count being off by default.

## Anti-goals

- Restoring whole files from the baseline, which would drop later fixes.
- A Teams or Outlook reply sent from Default by any route without the review dialog.
- Typed text, the selected meeting or an unsaved document edit lost when the view changes.
- A saved layout of one view overwritten by the other.
- A task accepted in Default that goes somewhere other than the active provider.
- A parity check that compares this branch with its own output.

## Constraints

- `viewOf(settings)` (`view-mode.js`) stays the only test for which screens to draw. The view applies at once, without a restart. The send guard also uses the view just requested (§ 7), because the saved setting changes a little later.
- Original markup is brought back as separate functions beside the Compact ones. Shared parts (documents, transcript, files, summaries, draft states) stay shared.
- Both views use the same records, native operations and controllers. There are no Default-only native operations.
- Changed native shapes regenerate their contract fixtures.

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **A. The view picks the screen; app-wide features get a switch** | Restores the whole original app. Four areas have two versions to maintain and test. | **Chosen by the user** |
| B. Only Ask and Meetings | Much smaller, but Today, Tasks, the menu bar and replies stay changed, including Teams sending on click. | Not chosen |
| C. A switch for every change | Most flexible, but too many combinations to test. | Not chosen |

## Design

### 1. Switches

| Feature | Setting | Default | Settings page |
|---|---|---|---|
| Ask | `askInMenu` (existing) | `true` → `false` | Layout › Menu, "Ask in the menu" |
| Menu-bar count | `menuBar.replies` (existing; the other three sources are already off) | `true` → `false` | Notifications › Menu bar |
| Quick capture | `captureEnabled` (new; it has no switch today) | `false` | Layout › Menu, "Quick capture" |

- Ask and the menu bar get no second switch, new key or migration. No release has shipped these keys, and `main` and `workspace-app` don't have them.
- The Ask and quick capture switches use the existing `setting-toggle` → `settings_update` flow.
- The shortcut list in Settings › Layout shows ⌘K and ⌘. only with Ask on, and ⌘N only with quick capture on.

### 2. Ask off

"Ask in the menu" now turns the whole feature on or off in the window. This replaces ruling 26 of the Ask design ("⌘K works either way"). The label stays, and its hint becomes "Also turns on ⌘K and the Ask page."

- As now, the menu field and rail button are not drawn.
- ⌘K and ⌘. are not handled and their default is not prevented. ⌘K in the terminal dock still works.
- `#/ask` and `#/ask/<id>` open the first visible page. If Ask is turned off while its page is open, the window goes there too.
- Native Ask operations don't change. An answer already running finishes and is saved. History is kept and shows again when Ask is turned on.
- The Ask row in Settings › AI stays, as a route setting.

### 3. Quick capture off

- ⌘N is not handled and its default is not prevented. If the bar is open when the switch goes off, it closes and keeps its text in the window's state.
- Ask's "Add as task" still opens the capture bar while Ask is on, because the user clicked it. The switch controls the ⌘N shortcut.
- `capture_parse` and `note_append` are unchanged.

### 4. Menu-bar count off

- With none of the four sources chosen, which is now the default, the menu-bar icon is the original: the template glyph, no number, no amber, the tooltip "CodeMie Connect", and a menu with only "Open CodeMie Connect" and "Quit CodeMie Connect".
- Choosing any source brings back this branch's number, amber and menu rows.
- This means amber shows only while a source is chosen, although the menu-bar design said it could never be turned off. Amber was not in the original. Settings still lists what needs fixing. With no source chosen, its status line reads "Nothing is counted. The icon stays plain." The card's footer reads "Amber means something needs fixing, such as a sign-in or a plugin token. It shows only while at least one of these is on."
- The choice is made in native code where the menu-bar data is computed, so it holds while the window is hidden. A change applies on the next refresh, which the settings change already triggers.
- Seen marks keep updating, so choosing a source later doesn't flood the count with old items.

### 5. Meetings

| | Default | Compact |
|---|---|---|
| Sections | list, Notes, Transcript, Tasks, Files; each can be moved | list and one meeting section |
| Opens on | the original's rules (see "Opening") | "Open a meeting on" |
| Tasks | Tasks section | action items column or pane |
| Header | people faces, "Review N tasks", ⋯ | "with …"; ⋯ in the strip |
| Pinned tabs, "Make <name>" strip | no | yes |
| Plugin minutes | every item during a notes run, each on one line of up to 300 characters, as in the original | each plugin's first line, and pinnable tabs |
| Layout key | `codemie.layout.meetings.v1` | `codemie.layout.meetings.v2` |

**Layouts.** There are two dock definitions, and the view picks one. Everything that reads or writes the Meetings layout uses the picked one: drawing, dragging, showing a tab, collapsing, resetting, and Settings › Layout. The in-memory cache is keyed by definition as well as page. Default reads and writes v1, with the original's `codemie.meetings.wide` fallback, so an arrangement still saved there comes back. Compact keeps v2 and still takes the list's width and fold from v1 when it has no v2 layout. After that, neither changes the other.

**Links.** The hash format stays the same.

| Link | Default | Compact |
|---|---|---|
| `/notes`, `/transcript`, `/files` | that section, brought into view | that pane |
| `/tasks` | Tasks section | as today |
| `/summary` | Notes | Summary |
| none or unknown | see "Opening" | "Open a meeting on" |

A transcript line or document link keeps its target in both views.

**Opening, in Default** (as in the original):
- Choosing another meeting in the list keeps the current section, so Transcript can be read across several meetings. It doesn't change the saved layout.
- Opening the app, or Meetings, with no section in the link uses the section the saved layout shows. It doesn't bring Notes into view or change the saved layout.
- Opening a different meeting from elsewhere in Connect (`open()`) without a section goes to Notes and brings it into view. Opening the same meeting keeps its section.
- A link that names a section brings that section into view. An unknown section counts as none.

**Changing view** keeps the selected meeting, its filters, the document shown and any unsaved edit. Going to Default, Summary becomes Notes and the other panes become the section of the same name. Going to Compact, each section becomes the pane of the same name, and Tasks follows the `/tasks` rule. If an unsaved document edit is open, the Notes section or pane opens with it.

**Tasks in Default.**
- With Local: the original rows, status choices, Accept and "Accept all N".
- With a provider: Accept and "Accept all N" call the same `activeTaskTarget` that Compact's column uses. "Accept all N" reads "Add N to <provider>". Accepted rows have a done box, and the status choice for Local's columns is not drawn. Failures keep their rows and show the native message. The other row actions use the existing provider-aware operations.

**Plugin minutes in Default.** Minutes can now be 20,000 characters with line breaks. Default folds each item's whitespace into one line, cuts it to the original 300 characters and shows every item.

**Kept from this branch:** one "Try again" after a failed run that reuses its options, finding meetings that end early, and changes showing at once. They are in shared or native code. Where the calmer Make notes card differs visually, Default draws the original card.

**Settings › Meetings.** The "When you open a meeting" card and the pin items in template menus are gone in both views (2026-12-03 ruling, see § 9): nothing reads their saved values, which stay stored. Note templates is the original's again.

### 6. Today

- **Header in Default:** Customize and the original ⋯ menu (layouts, Add widget, Lock), with Unlock beside them while locked. Compact keeps its one ⋯ menu and its header.
- **"Needs your reply" in Default:** a click opens the message in Inbox (`open-message`). "Draft reply" opens it in Inbox and starts the draft, as in the original. Each row also has "Reply inline" and "Reply" beside "Draft reply", on hover and focus (2026-12-03-compact-meetings-inbox-today-design.md § 3, see § 9). "Reply" opens the message in Inbox with its reply box. A row opens in place only after "Reply inline": the last messages of the thread, then Default's own reply form (Save draft, Review & send), with the same send guards; "Reply inline" again, the open row's line or Esc closes it. Compact keeps opening rows in place on a click.
- **Changing to Default** closes an open Today row after keeping its text (§ 7).
- The grid and saved Today layouts are shared, as now.

### 7. Reply

**Default** restores the original reader and reply form:
- The header has Open in Outlook/Teams, Done or Restore, Snooze, Summarize, the lane choice, Add a task and, when it applies, Acknowledge.
- The form has "Draft with AI" with its options, the draft states, Save draft and Review & send. Without permission to send, it has Copy reply and Reply in Outlook/Teams.
- It has no change line, ✦ link, reply status line or autosave while typing. Only Save draft and Review & send save text the user typed. ⌘↩ in the reply box does not send. The draft popover keeps its own ⌘↩.

**Compact** keeps its composer, autosave, Teams send on click and short Outlook confirmation.

**Sending from Default**
1. Submitting the form checks for unfinished choices, as in the original ("Review anyway").
2. It saves the text through the shared save queue, then calls `action_prepare`.
3. It opens the existing `reviewAction` dialog: account, recipients, full text. As in the original, recipients aren't marked as new. `newRecipients` is used only by Compact's confirmation.
4. Only "Send reply" in that dialog calls `action_confirm`. Cancel keeps the text. Return in the dialog cancels, as this branch does now.
5. After sending, Default does what the original does: the text and its saved draft stay, Restore is cleared and the original toast shows. `afterSent` (which clears the box) is used only by Compact. A send that started in Compact but was moved to review also follows Default's rule.

**Guard.** `sendReply` is the one entry point for a reply, whoever calls it: a button, a stale Compact button, ⌘↩ or a later caller. It covers Teams and Outlook.
- **What counts as Default:** either the saved view (`viewOf`) or the view just requested is Default. `setView` records the requested view before it queues the settings change, because the snapshot can still say Compact until that write is read back. If saving the view fails, the requested view is cleared and the old view is drawn again.
- **A send must be reviewed** if Default applies when it starts or at any later check, or if Default was chosen at any time between checks, even briefly. Once that is true, it stays true for that send, even if the view goes back to Compact. A Default send never becomes a Compact send.
- **When it is checked:** at the start, after `action_prepare`, and immediately before every reply `action_confirm` is queued. This includes the Send button of Compact's short Outlook confirmation. If review is now needed, that confirmation closes and Review & send opens for the same prepared action. If the action has expired, the text stays and the user sends again.
- **After the confirm is queued**, a view change doesn't recall it. The user clicked Send in Compact before choosing Default.
- Native checks (nonce, expiry, recipients from Microsoft) are unchanged.

**Changing view with text in the box.** Pending autosaves are flushed before redrawing. The same conversation's text appears in the other view's box, from the saved reply or `replyCarry`. If a save fails, the text stays in `replyCarry` and the error shows. From then on, Default schedules no autosave. An open draft popover closes. A draft that is already running carries on and appears in either view.

**Permission text.** In Default, the Microsoft 365 reply permissions and the lines about sending use the original wording: every reply is reviewed first. Compact keeps its own wording, including that Teams replies "go at once". Each view then says what its Send button does.

Voice stays off until set up. If it is on, it shapes drafts in both views, and the draft's Context shows that.

### 8. Tasks

- **Default with Local:** the original page, with Board and List, its description, and no By date or status line. A saved "By date" choice shows as Board without being overwritten, so Compact still opens By date.
- **Default with a provider:** this branch's By date and List, with the status line and its ⋯ menu. A provider has no Board, and these controls show whether its sync works. This is the one screen where Default isn't the original, and only after the user turns on a provider.
- **Compact:** unchanged.

### 9. Other differences in Default

With default settings, these may differ from the original:
- new Settings pages, cards and switches;
- new templates and automation choices the user has to pick;
- error messages and fixes;
- the Automations page, its editor and Today's automations card, which keep this branch's version in both views, including Morning briefing in place of Morning brief (the user's ruling);
- Return cancelling the review dialog, a safety fix already on this branch (§ 7).
- the "Run with" control in the Make notes form's side column, closed, with its status chip (`make-notes-run-with`), because Compact and Default use the same control (2026-12-03-run-with-picker-design.md, approved by the user's delegation);
- the "Run with" control in the Draft options popover, closed and open, drawn in Default too (the popover is shared by both views; same design, same approval). The `parity` set does not record an open popover, so this is checked by the `reply` set (R39).
- a plugin's minutes (its `call.minutes` text) as a document in the Notes section's document picker, after the meeting's own documents, in both views (2026-12-03-compact-meetings-inbox-today-design.md § 1, the user's ruling in Task 1's fix round). The `parity` screens load no plugin, so it needs no entry in `parity-allowed.mjs` (one nothing needs fails the run); the `meetings-view` set checks it (V9).
- "Reply inline" and "Reply" on each "Needs your reply" row on Today, and the row opened in place with Default's own reply form once "Reply inline" is used (`today-reply-actions`; 2026-12-03-compact-meetings-inbox-today-design.md § 3, the user's ruling, 2026-12-03). Nothing else on Today changes until the person picks "Reply inline". The `parity` screens never click it, so the open row is checked by the `reply` set (R40).
- the "When you open a meeting" card and the templates' "Pin as a summary tab" item, removed from Settings › Note templates in both views (same ruling): nothing reads `openOn`, `actionItems` or `summaryTabs` any more, which stay stored. This returns that screen to the original, so its earlier allowances (`open-meeting-card`, `template-pins`) are gone.

Nothing else on an existing screen may differ. If implementation turns up another visible difference, Default goes back to the original. If that would undo a fix, the difference is reported to the user and added to this list. Hidden menu pages are opt-in and work in both views.

## Order

1. Merge `origin/workspace-app` (at least `ea5d251`) into the branch, then capture the parity baseline (below). A preview of the merge shows conflicts in `draft-state.js`, `view-meeting-tabs.js`, `ui/test/workspace.test.mjs` and `ui/test/ai-draft.test.mjs`. Both sides' fixes are kept.
2. Ask and quick capture switches.
3. Meetings.
4. Reply and Today together, because Today uses the Inbox composer.
5. Tasks.
6. Menu-bar switch.
7. Tour, documents and the full set of checks.

## Verification

- **Parity baseline.** `default-sizes.json` was created on this branch and re-recorded as its screens changed, so it can't prove parity. A new fixture is captured by running one capture script against the `ui/` folder extracted from `ea5d251`, using fixture data both versions can read. It records each screen's visible text, controls (role, name, action) and main box sizes, in both themes at the browser run's three widths. Its file names the baseline commit. It covers Today, Inbox with mail and with a chat, Meetings (with notes, without notes, and upcoming), Tasks (Board and List), the menu, Calendar, Analytics, Automations (empty, list, gallery and editor) and the Settings pages the original has, including the Microsoft 365 permissions. Each allowed difference is listed by name with its § 9 reason. The branch's own output never regenerates this fixture. `default-sizes.json` stays as a regression check and is re-recorded only after parity passes.
- **Rust tests:** the new defaults, and settings without these keys reading as off; saved `askInMenu: true` and `menuBar.replies: true` staying on; the quick capture setting; and the plain tray view with no source chosen while something needs fixing. Contract fixtures are regenerated.
- **JS tests:** the dock for each view, links, changing view, shown Tasks views, provider labels, shortcuts and the `sendReply` guard.
- **Browser checks:** both views, both themes and three widths.
  - In Default, every send route (click, form submit, ⌘↩) makes no `action_confirm` call before "Send reply" is clicked, and none on Cancel.
  - The same holds when a Compact send, Teams or Outlook, is overtaken by a change to Default: while saving, while preparing, during the read after preparing while the snapshot still says Compact, and with the short Outlook confirmation open. It also holds when saving the view then fails, or the view goes back to Compact.
  - In Default, choosing meetings in the list and starting without a section keep the section and leave the saved v1 layout unchanged. Opening another meeting from elsewhere goes to Notes.
  - Text typed in either view survives a view change. Default never autosaves.
  - Layouts v1 and v2 stay separate after dragging sections in both views.
  - In Default, accepting one task and all tasks works with Local and with a fake provider.
  - Ask and capture have no field, page or shortcut by default, and come back when turned on.
  - Existing checks for the new screens run in Compact. Checks for the original screens are adapted from the baseline. The old check that both views share Meetings markup goes.
- **Tour:** the seed turns on the three features for the stops that need them. Stops for the new screens use Compact. New stops cover the original Meetings, Today and reply in Default, and a default-settings stop shows no Ask. Coverage rows are updated.
- **Gates:** `make check`, the full browser run and `make tour`. The known failing profile test and flaky checks are reported by name, not hidden. Nothing is sent to a real account. Checks on the real desktop need a separate announcement.

## Documents to amend

Each gets a short dated note that links here, without rewriting its history: the rollout overview (Today's toolbar, reply in both views, Meetings), and the compact view, reply, meetings view, task provider, menu-bar count and Ask designs. The architecture and testing guides change only where they describe changed behaviour. PR #91's description is updated only if the user asks.

## Calls to check

The user approved approach A. These are my calls within it:

1. Ask and the menu bar reuse their existing switches, and only their defaults change. An install that ran this branch keeps its saved choices, so Ask or the count may need turning off there once.
2. "Ask in the menu" also controls ⌘K and the Ask page. An answer already running finishes. Deleting history from the window means turning Ask on.
3. With no menu-bar source chosen, amber is off too.
4. Quick capture's switch controls only ⌘N. Ask's "Add as task" still opens the bar.
5. Default keeps sent text in the reply box and doesn't mark new recipients, as in the original (the user's ruling). Return still cancels the review dialog, as a safety fix.
6. With a provider on, Default's Tasks page keeps By date and the provider status.
7. The former Compact-only Meetings settings ("When you open a meeting", the pin items) are removed in both views (2026-12-03 ruling); Note templates matches the original.
8. In Default, choosing another meeting keeps the current section, as in the original. Only opening a different meeting from elsewhere goes to Notes.
9. Once a send needs review, it keeps needing it, even if the view goes back to Compact.
10. Permission text in Settings follows the view, so it matches how replies are sent.
11. The parity baseline is fixed at `ea5d251`. Later changes to `workspace-app` need a deliberate re-capture from that branch.

## Ruling on Automations

This branch replaced the original "Morning brief" template (08:45) with "Morning briefing" (08:07), under the same id and on the Briefing AI route. It also changed text on the Automations page and Today's automations card. The user keeps this branch's Automations in both views. There is one template list, and existing automations don't change. The parity check lists these differences by name, and § 9's return-to-the-original rule doesn't apply to Automations.

## Left to the builder

- File and function names for the restored screens, and how their CSS is scoped, as long as Compact doesn't change.
- Whether the parity capture is a new browser-check file or a mode of the existing run.
- How meeting tab and pane state are stored, as long as the links and view-change rules hold.
- The exact labels for the new switches, following the Settings style.
- Splitting the steps in "Order" into tasks.
