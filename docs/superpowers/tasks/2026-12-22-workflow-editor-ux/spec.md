# Workflow editor: wide panel with a step rail — Spec

**Story**: story.md (approved, AC1–AC20, D1–D15) · **Mockup**: docs/stories/2026-12-22-workflow-editor-ux/mockup.html · **Size**: M

## Intent

People lose their place in a 7,500px-tall dialog and find problems one save at a time. The editor becomes a wide panel: a rail of steps on the left, one step's form on the right, every form-only problem shown at once. UI only: the Rust flow model, its checks and its messages stay as they are.

## Today (from technical-analysis.md)

- The editor is one HTML string from `automationEditor` (`ui/workspace/view-automations.js:2921-3116`), steps are always-open `<details>` cards (`:2726-2733`), and steps that do not apply stay in the DOM `hidden` so FormData keeps their values (`:2912-2919`).
- `refreshEditor` (`ui/workspace/automations-controller.js:338-350`) replaces `#automation-editor` innerHTML on every structural change and puts back only body scrollTop and focus.
- Core validation stops at the first failure (`src-tauri/src/workspace/automations/rules.rs:1390`). `errorTarget`/`fieldId`/`fieldForError`/`fieldShown` (`view-automations.js:2004-2087`) map that one error to one field. The client has 6 `invalidAt` checks inside `toAutomation` (`:1861`).
- Send mode is stored per outcome (`outcomes[i].sendMode`, `:1703`). Run now needs a saved id and is hidden when only tracking (`:1132`, `automations-controller.js:236-242`).
- `openModal` (`ui/workspace/ui.js:161`) is shared by every dialog: an `h2` title header, one error line, and a footer with Cancel and one submit button.
- The editor closes unasked on Escape, Close, Cancel and a backdrop click: `openModal` offers a `beforeClose` hook (`ui.js:172-182`) and `openEditor` sets none.

## Design

1. **Shell.** The editor gets its own panel, not a change to `openModal`'s markup: a `<dialog class="ws-modal ws-auto-panel">`, near-full-window, with the name field in the header, a rail, a form pane and a sticky footer. Being a `.ws-modal` keeps the app's dialog contract (action dispatch, `modalOpen`, workspace scope, close on navigation; `app.js:263,268,2392,2915,2936`). Close, Cancel, backdrop, Escape, `beforeClose`, `closeHook` and the submit wiring move into one helper in `ui.js` that `openModal` and the panel both call; `openModal`'s markup and behaviour stay as they are (S2). While either commit (Save, Save and run) is in flight, both commit buttons are disabled and Enter starts nothing. The panel's submit skips the browser's constraint check; a range or length rule a control held becomes an `editorProblems` item. **Discard guard:** the panel's `beforeClose` asks before closing when the serialised `editorDraft(form)` differs from the one taken right after the editor first renders, or while Build or Help me write is running. It applies to Cancel, Close, Escape and the backdrop alike.
2. **Selection through the redraw.** The controller's `editorState` holds the selected step, the open More options sections, the last visited problem, whether a Save was attempted, the rail scrollTop and the form-pane scrollTop. `refreshEditor` restores all of them, plus focus. Steps that are not selected stay in the form as hidden, the same way inapplicable steps are kept today. So FormData, `editorDraft` and `toAutomation`, and with them the saved record, are unchanged. Typing takes a second, narrow path: on `input`, the problem list is recomputed and only the rail titles, rail badges, footer count and the `.ws-field-error`/`aria-invalid` nodes are patched, never the focused control (precedent: the chats counter, `app.js:3000-3005`). `refreshEditor` stays for structural changes.
3. **Two kinds of hidden.** `fieldShown` answers only "does this field apply to this draft". A problem whose field applies but sits in a step that is not selected, or inside a closed More options, is reached by selecting that step and opening the section, then focusing the field. One function, `editorLayout(draft, ctx)`, returns the steps in order with whether each shows, its fields and its More options fields; `automationEditor`, the rail, the problem's step lookup, `fieldShown` and the More options count (AC4) all read it.
4. **One pre-check.** `toAutomation` keeps only its conversion checks (not a number; reply and post both set), as today, so Build steps, Duplicate and the smoke run behave as before (`automations-controller.js:248,279,371-376`). `editorProblems` checks the record `toAutomation` produces against every core rule whose inputs are all in the form, adds the conversion problems collected by calling the same helpers (`whole`, the cap parse) without throwing, and returns a list of `{field, message}` with `field` the record path the core names. The Chats digest "pick at least one chat" check (`view-automations.js:1931`) moves into this list as its one editor-only rule. `save` calls it first and refuses on a non-empty list. Pre-check problems and core refusals reach a field and a step the same way: `fieldId`, `fieldShown`, `editorLayout`. The rail badges, the footer count, the inline messages, "Go to next problem" and the save gate all read from this list. It is computed again on every input once Save has been attempted (AC10).
5. **Core refusals.** After the pre-check passes, a core error is mapped as it is today and added to the list as one more problem (AC9). Its text is shown as the core sent it (NG1). It stays in the list until its field is edited or the next Save; it counts and shows, but never blocks Save. A core refusal that maps to no shown field gets a line in the footer beside the problem count and counts in the total.
6. **Sending setting.** "When sending replies" is a control the view derives from the outcomes' `sendMode` values, with Mixed when they differ. Picking an option writes every outcome that sends, through the existing per-outcome inputs, which now sit under each outcome's More options.
7. **Save and run.** Order: the problem list is empty, then the `claudeReadyFor`/`ensureClaudeChoice` gate on `toAutomation(draft)` with the answer remembered, then the save with the same checks as Save; a failed save keeps the editor open as Save does. On success it runs when the gate passed and `tracksOnly(saved record)` is false; otherwise it closes with "Saved. Not run: <reason>", using any `automation_run_now` refusal message as the reason (AC11). `runNow` (`automations-controller.js:236-243`) splits into the gate and `startRun(rec)`, which the list's Run now and Save and run both call; the list's Run now behaves as before. The button shows only while the draft is not track-only.

## Acceptance criteria

- AC1–AC19 as written in story.md, each one carried unchanged. (story AC1, AC2, AC3, AC4, AC5, AC6, AC7, AC8, AC9, AC10, AC11, AC12, AC13, AC14, AC15, AC16, AC17, AC18, AC19)
- AC20: the pre-check is never stricter than the core, with one named exception. A Rust test runs the save path (deserialise, `normalize()`, `validate()`) on a set of records and writes each verdict and the core's `field` to a contract fixture under `ui/test/fixtures/contract/`, following `twin-rule-cases.json`. Per pre-check rule it holds a pair: one record the core accepts at the edge of the rule, one it refuses just past it, each refused record with exactly one defect. A UI test runs `editorProblems` on the same records: an accepted record gets no problem, and a refused one gets a problem whose field equals the core's. Outside parity, by name: the conversion checks (no record exists), and the Chats digest "pick at least one chat" check, the one editor-only rule and the only case where the editor is stricter than the core.
- S1: a browser check opens all 14 templates (Custom included) in both themes at the narrowest supported width, with no overflow and no console error. (story D6)
- S2: every other dialog that uses `openModal` keeps its markup; the existing `.ws-modal[open]` checks for them still pass.
- S3: the selected step, open More options, rail scroll, focus and caret position survive every redraw: Build, Help me write, add or remove a step, outcome, stage or section, and a kind change. When a redraw hides the selected step, the nearest shown step is selected.
- S4: with a changed draft, or while Build or Help me write runs, Cancel, Close, Escape and a backdrop click each ask before closing; with an unchanged draft each closes at once. One check per way to close.

## Non-goals

- Any change to how workflows are stored, checked or run in the core, including its messages; the core-lists-all-problems change is a follow-up. (story NG1)
- Changing the app's typeface or other screens, apart from the shared light-theme hint colour. (story NG2)
- New step types, outcomes or templates. (story NG3)
- Changing Run now on the workflow list. (story NG4)
- Changing Describe / Build steps behaviour beyond moving it to the top of the rail. (story NG5)
- Rewording the core's "automation" sentences on the client. The NG1 follow-up first gives every core refusal a `field`, then rewords, and retires the regex fallback (`view-automations.js:1984-2007`).

## Decisions

- A panel that is a `.ws-modal` dialog sharing a close and submit helper with `openModal`, over a separate shell outside the dialog contract or a new option on `openModal`. It answers how to get a name-in-header and a custom footer without changing every dialog — user, answers AR-3
- A discard guard on the panel's `beforeClose`, comparing the serialised editor draft with its first-render snapshot and asking while Build or Help me write runs, over relying on a guard the editor does not have. It answers when closing asks — user, answers AR-1
- Selection and disclosure state in `editorState`, restored by `refreshEditor`, over per-step rendering. This keeps the one-redraw model.
- A narrow per-input patch of rail titles, badges, counts and error nodes, over sending each keystroke through `refreshEditor`. It answers how AC3 and AC10 update while typing — user, answers AR-6
- Steps that are not selected stay hidden in the form, over removing them from the DOM. This keeps FormData and the saved record unchanged.
- One `editorLayout(draft, ctx)` for steps, fields and More options, over hand-kept copies in the markup, `fieldShown` and a field-to-step table — user, answers AR-10
- `editorProblems` checks the record `toAutomation` produces and names record paths, over a draft-based list keyed by editor ids that `toAutomation` throws on. It keeps one mapping path and leaves Build, Duplicate and the smoke run unchanged — user, answers AR-2
- Parity proven by a Rust-written contract fixture of draft records with core verdicts, over hand-copied expected messages in JS.
- Per-rule edge pairs with one defect each and the core's field asserted, over one refused case per rule. It answers how AC20 proves "never stricter" — user, answers AR-4
- Keep the Chats digest "pick at least one chat" check as the one editor-only rule named in AC20, over dropping it — user, answers AR-5
- Core refusal text shown as sent, over replacing "automation" on the client (NG1).
- A core refusal stays until its field is edited or the next Save and never blocks Save, over clearing it on any input or letting it block — user, answers AR-7
- A core refusal with no shown field gets a footer line and counts, over showing it nowhere — user, answers AR-8
- The sending setting derived from the per-outcome `sendMode` with no new stored field, over a flow-level field. Records stay unchanged.
- Save and run: problem list, then Claude choice on the converted draft, then save, then run only if the saved record runs, over the Claude choice before the pre-check — user, answers AR-9
- `runNow` split into the gate and `startRun(rec)` shared by both buttons, over a second copy in Save and run — user, answers AR-9

## Left to the planner

The exact list of core rules that depend only on the form (enumerated from `rules.rs`), the rail markup and its ARIA roles, the rewrites of tests tied to the old markup (about 40 assertions, analysis §2 Consumers), and the CSS for the panel and the stage/section rows. Also: More options must not fold on an action inside it (`automations-controller.js:1144-1147` closes every `<details>` ancestor except `.ws-auto-step`).
