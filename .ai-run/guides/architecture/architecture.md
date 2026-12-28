# Architecture

**Project**: CodeMie Connect
**Style**: Frontend installer orchestration (Option B) plus a native workspace service
**Languages**: Rust (backend) + Vanilla JS ESM (frontend)
**Framework**: Tauri v2 (2.12.6)

---

## Overview

CodeMie Connect is a Tauri v2 desktop app: the window (`ui/`, plain ES modules, no bundler) renders the Personal Workspace and Settings, and Rust (`src-tauri/src/`) owns the system commands, the workspace domain with its background jobs, Claude runs, the data folder and the plugin host. The legacy installer flow keeps its Engine in JS and calls thin Rust commands (Option B).

| Part | What it holds | Start here |
|---|---|---|
| `ui/workspace/` | the window: routing, pure views and models, controllers, the store | `ui/workspace/app.js::handle` |
| `ui/workspace/codemie/` | Settings → CodeMie: CLI state and calls, setup sheet, views | `ui/workspace/codemie/service.js::createCodemieService` |
| `ui/plugins/` | plugin frames, their MessageChannel and message schema | `ui/plugins/host.js::createPluginHost` |
| `ui/ (top level)` | legacy installer UI (Engine, handlers, renderer) and the CLI output parsers Settings reuses | `ui/engine.js::Engine` |
| `src-tauri/src/commands/` | installer and system commands: shell, PTY, runtime, PATH, logs, updater, smokes | `src-tauri/src/commands/runner.rs::run_capture` |
| `src-tauri/src/workspace/` | Core, SQLite repository, Graph sync, jobs, inbox, tasks | `src-tauri/src/workspace/mod.rs::Core.request` |
| `src-tauri/src/workspace/meetings/` | Teams transcripts, meeting folders, notes from templates | `src-tauri/src/workspace/meetings/record.rs::Core.meeting_lock` |
| `src-tauri/src/workspace/automations/` | automation rules, engine, runs and delivery to Today | `src-tauri/src/workspace/automations/engine.rs::automation_op` |
| `src-tauri/src/ai/` | Claude CLI discovery, profiles, the isolated runner | `src-tauri/src/ai/runner.rs::ClaudeRunner` |
| `src-tauri/src/storage/` | data-folder pointer, target checks, move, old copy, recovery commands | `src-tauri/src/storage/location.rs::LocationFile` |
| `src-tauri/src/updates/` | version checks for Connect and the CodeMie CLI on a Rust schedule, `updates.json`, the managed CLI copy's install | `src-tauri/src/updates/mod.rs::Updates` |
| `src-tauri/src/plugins/` | Echo-compatible plugins: manifest, marketplaces, install, caller checks, connect-plugin scheme | `src-tauri/src/plugins/caller.rs::require_main_frame` |
| `src-tauri/src/plugins/host/` | one QuickJS runtime per plugin and the JSON bridge | `src-tauri/src/plugins/host/mod.rs::PluginHost` |
| `src-tauri/src/plugins/services/` | Connect's side of the plugin ctx, with grant checks | `src-tauri/src/plugins/services/mod.rs::Granted` |
| `src-tauri/tests/` | integration tests: bundle resources, the published Echo plugins | `src-tauri/tests/bundle_resources.rs::resources_map` |

## Key abstractions

| Abstraction | What it is | Where |
|---|---|---|
| Core | the opened workspace: repository, Graph session, Claude runner, background loop | `src-tauri/src/workspace/mod.rs::Core` |
| Request / Operation | the typed `workspace_request` payload and its operations | `src-tauri/src/workspace/models.rs::Request` |
| WorkspaceError | the error that crosses IPC: `code`, `message`, optional `retry_after`, `class` and `field` | `src-tauri/src/workspace/models.rs::WorkspaceError` |
| Repository | SQLite store with the revision and operation reservations | `src-tauri/src/workspace/repository.rs::Repository` |
| ClaudeRunner | runs one Claude call; `CliRunner` in the app, `FakeRunner` in tests | `src-tauri/src/ai/runner.rs::ClaudeRunner` |
| Granted | what one loaded plugin may do: its package and the agreed `uses` keys | `src-tauri/src/plugins/services/mod.rs::Granted` |
| AppState | installer-side managed state: PATH, PTY, CLI detection, update check | `src-tauri/src/state.rs::AppState` |
| Terminals | the terminal dock's sessions: one PTY per tab, kept output, start again with `--continue` | `src-tauri/src/commands/terminal.rs::Terminals` |
| createStore | the window's store: snapshot, serialized mutations, queries | `ui/workspace/store.js::createStore` |

## Workspace boundary (Milestone 1)

`ui/workspace/` owns Today, Calendar, Inbox and Settings (workspaces are hidden until redesigned: Connect boots into `personal`, and `WORKSPACES_HIDDEN` in `src-tauri/src/workspace/mod.rs` pauses other workspaces' schedules and critical alerts; their data and operations stay). `workspace_request` accepts a typed operation, workspace ID, expected snapshot revision and unique operation ID; native SQLite remains authoritative. `src-tauri/src/workspace/` owns credential storage, Graph HTTP/PKCE, canonical provider records, policy fencing, reviewed actions and durable sync/reminder/schedule jobs. Provider tokens never enter the renderer. Microsoft sessions use Connect-owned private cache files on macOS, following Echo/CLI browser-PKCE behavior; Windows keeps a DPAPI-protected file. No automatic credential import or Keychain access. This domain intentionally lives natively because it must work while views are hidden and must enforce policy before HTTP dispatch and result commit.

**Microsoft sources are automatic.** Sign-in requests `calendar`, `mail` and `chats` read capabilities by default, binds the default workspace (and unbound or same-account workspaces) with `sources = {"all": true}`, and queues a forced sync. `all` means every calendar in the calendars catalog, Outlook Inbox + Sent, and recently active Teams chats. Legacy explicit selections still validate but are upgraded to `all` on open. Write capabilities (`calendar_write`, `mail_send`, `chat_send`) are opt-in toggles that trigger a fresh consent. Each sync round: calendars catalog → one `/me/chats?$expand=lastMessagePreview` discovery (members via a separate `$expand=members` read every 30 min) → calendarView per calendar (at most every 5 min unless forced) → mail delta → messages only for chats whose last-message id changed (cursor `chat:{id}` = `previewId|maxLastModified`). Profile fields and the 120×120 photo (data URL, ≤256 KB) refresh at sign-in and daily; a photo failure never fails sign-in. The sign-in browser tab is `src-tauri/src/workspace/callback.html`, served with a nonce-only CSP.

**Frontend modules** (plain ES modules, no bundler, every template escapes provider text):

| Module | Responsibility |
|---|---|
| `app.js` | Controller: routing, shell (sidebar profile, sync status), actions, forms, notes autosave, live minute re-render; delegates `cm-*` actions to `codemie/controller.js` |
| `codemie/` | Settings → CodeMie (Overview, Profiles, Coding agents, Connected apps, Health), the guided setup sheet and the Today setup card: `service.js` (CLI state and every CLI/native call, logged in "What CodeMie ran"), `model.js` (pure derivations), `setup-session.js` (answers `codemie setup` through `setup-driver.js`), pure `view-*.js` renderers, `controller.js` |
| `morph.js` | How `render()` draws: the new shell and page are parsed off the page and drawn over it with `morphChildren`, which keeps every node whose tag and attributes are the same (hover, the pointer, focus, scroll, animations and pictures survive a background redraw) and changes texts in place. An element whose attributes a script changed is replaced; fields, frames, `contenteditable` and templates are always drawn anew |
| `store.js` | Serialized mutations against native revisions; `escapeHtml` |
| `calendar-model.js` | Pure calendar geometry: view days, coverage, event spans in the workspace zone, overlap columns, free slots |
| `format.js` | Zone-aware date/time labels, initials, avatar colours (numbers < 1e11 are epoch seconds, else ms) |
| `selectors.js` | Snapshot projections: messages, attention, decisions, connection state, chat titles |
| `ui.js` / `icons.js` | CodeMie components (button variants, switch, checkbox, modal, toast, segmented, badge, avatar) and stroke icons |
| `terminal-dock.js`, `terminal-model.js` | Connect's terminal: a dock under the page (outside what `app.js` redraws, like the plugin layer) with a tab per Claude Code session, drawn with xterm.js; the model holds the tabs, the output offsets, Mac keys, links and colours. Rust runs the sessions (`commands/terminal.rs`): a plugin's `ctx.claude.session` and Settings → CodeMie's Start coding open there; the window can type into, resize, start again, close or move a tab to Terminal.app, never name a program |
| `view-today.js`, `view-calendar.js`, `view-inbox.js`, `view-settings.js` | Pure HTML renderers for each route |
| `view-tasks.js`, `tasks-model.js`, `tasks-controller.js` | Tasks page (board, list, drawer): pure renderer, pure model (status, owner, filters, order) and the controller for moves, drag and drop and Undo. Tasks are `commitment` records written by `task_save` / `task_delete` (`src-tauri/src/workspace/tasks.rs`, which also keeps each meeting folder's `tasks.json` and queues the 09:00 due-today reminder) |
| `view-meetings.js`, `view-meeting-tabs.js`, `meetings-model.js`, `meetings-controller.js`, `markdown.js` | Meetings page (the list with the meetings on now on top (`onNow`: by the calendar or being recorded; Today's accent, amber in the last five minutes, red while recorded), its Needs you card, days that fold and hidden meetings; the meeting with its people popover and four tabs, shown once it has a transcript; the calendar badge and event card, Today's card): pure renderers, the pure model (`meetingState`, lanes, `listModel` / `listOrder`, `resolveTemplate`, `parseGlossary` / `parseTags` mirroring native) and the controller for every `meeting-*` / `doc-*` action. Hidden meetings are a window preference (`codemie.meetings.hidden`: ids and event `seriesId`s), not native data: they leave the list, the sidebar count and Today, never Calendar or the round. `markdown.js` renders notes, escaping first (`front: 'tags'`, `dropTitle` for the notes page) |
| `transcript-window.js` | Long transcripts drawn a window at a time: past `CHUNK` (100) rows, `linesBox` (pure, called by the Transcript tab's views) puts each 100 rows in a `<template>` inside a box of their estimated height; `transcriptWindows` (app.js) fills the chunks near the view as the person scrolls and empties far ones, keeps measured heights, holds the line at the top of the view through a page render (`capture` / `settle`) and draws a task's line before it is scrolled to (`reveal`); focus in a chunk draws the chunks beside it, so Tab goes on (`focused`), and "Show every line" (view `trWhole`) draws a long one whole for a screen reader, the keyboard or copying. The live box while recording shows the newest `LIVE_SHOWN` (200) lines; read up, it goes on from the reader's first line (at most `LIVE_KEEP`, 600) and `live-scroll.js` holds their line by its number |
| `view-settings-meetings.js`, `settings-meetings-editors.js`, `meetings-settings-controller.js` | Settings › Meetings (Transcripts & folders, Note templates, Automatic rules, Glossary & tags, Tasks): pure panels, the live editors (template editor, Markdown editors, rule tester) the controller patches in place while the person types, and the `meetings-settings-*` actions |
| `today-grid.js` | Pure Today grid: 12 columns of 56 px rows, packing (`compact`, `moveItem`, `resizeItem`, `placeAtTop`, `removeItem`), the built-in layouts (`PRESETS`: Default, Focus, Meeting day), `todayOf` (the saved `today`, or the grid an older `layout` and `widgetWidths` stand for) and `payloadOf` (what `layout_save` gets) |
| `today-controller.js`, `today-edit-view.js` | Today arranged by hand: `createTodayController` runs every `today-*` action (Customize, gallery, widget ⋯ menu, options, rename, saved layouts, lock, Undo and Redo, keys), each change one `layout_save` of the whole grid; `attachTodayDrag` wires the header drag, edge resize, gallery drag, grip keys and title double-click. `today-edit-view.js` is Customize mode's pure markup (edit bar, layouts menu, gallery, ⋯ menu, options panel, add tile) |
| `press.js` | `trackPress`: a press that becomes a drag for mouse, pen and touch (pen and touch after a long press), Escape cancels, the click after a drag is swallowed; `autoScroll` near a scroller's edges. Today and the page sections drag through it |
| `dock-model.js`, `dock-view.js`, `dock-controller.js` | Page sections on Calendar, Meetings, Inbox and Automations: the pure model (a stored layout checked against the page's `*_DOCK` definition, dividers, moving tabs, collapse, maximize, swap, `loadDock` / `saveDock`), the pure `renderDock`, and `attachDock` (the `dock-*` actions, divider and tab drags, keys) |
| `settings-layout.js` | Settings → Layout (pure): lock and handles, Today layouts, page layouts, side menus, keyboard shortcuts; its buttons reuse the `today-layout-*`, `dock-reset`, `sidebar-toggle` and `settings-menu-toggle` actions |

**Where layouts are stored.** The Today grid lives with the workspace in native storage: `layout_save {today, layout}`, which `src-tauri/src/workspace/today.rs::valid_today` checks whole (refused as `validation` "Invalid Today layout.", field `today`). Page sections, the lock, handles and both menus are preferences of this Mac in localStorage: `codemie.layout.<page>.v1`, `codemie.layout.locked`, `codemie.layout.handles`, `codemie.sidebar.collapsed`, `codemie.sidebar.folded` (the main menu's Work, AI and Plugins groups folded by hand), `codemie.settings.folded`, `codemie.settings.menu`.

### Meetings and tasks

Native code is `src-tauri/src/workspace/meetings/` (transcripts, folders, notes) and `workspace/tasks.rs` (the board); spec `docs/superpowers/specs/2026-11-17-meetings-transcripts-tasks-design.md`, plan `docs/superpowers/plans/2026-11-17-meetings-transcripts-tasks.md`. The visual reference, `prototypes/meetings/`, is local and git-ignored (`prototypes/` in `.gitignore`), so it is not in a clone.

- **Records.** `meeting` is account-bound like its event (same id, `source = calendar:<id>`, purged on disconnect; folders stay on disk): state, transcript ids, folder, documents (`docs`, `main`), `saveError` (the last save from Teams; `cancelled` when the person stopped it, which the round then never retries) and `notesError` (the last notes run), each cleared by its own step working, `pendingNotes` (a Make notes whose save failed for a reason that passes: queued once by the next save that works), `removedLines`. Older records' single `lastError` is split once when read (`split_legacy_error`; the UI's `meetingErrors` reads it the same way). `note_template` (built-ins `meeting-notes`, `short-summary` merged with overrides, which say `edited`; the person's own and skills) and `meeting_rule` are local to the active workspace. Tasks are `commitment` records (see the Tasks row above). The snapshot adds `noteTemplates` (all templates) and `meetingsRoot {path, isDefault}`.
- **Jobs.** `transcript_check` (`transcript_check:<meetingId>:<slot>`), `transcript_download` (`transcript_download:auto:<meetingId>:<slot>` from the round, `transcript_download:<operationId>` for Try again / Download again), `meeting_notes` (`meeting_notes:<operationId>`, deduped on `notesKey` among queued and running jobs; automatic `meeting_notes:auto:<meetingId>`, which a failed notes job doesn't stand in for; `meeting_notes:after-save:<jobId>` for `pendingNotes`; *Make notes for all* marks its jobs `batch`, claimed after drafts, summaries and notes for one meeting and before background Claude work), and the 09:00 `notification` keyed `tasks_due:<date>`. `slot = now / (checkEveryMin·60)`: a check that didn't get through runs again next slot; a failed save does only for `throttled`, `offline`, `provider` and (once Microsoft is signed in again) `needs_login`, within a day after the meeting. `folder_unwritable`, `transcript_missing` and a save the person stopped wait for the person. Transcript lists are read page by page (`@odata.nextLink`, at most ten pages).
- **Operations.** `meeting_check`, `meeting_download`, `meeting_import`, `meeting_speakers`, `meeting_notes`, `meeting_set`, `meeting_doc`, `template_save`, `template_delete`, `meeting_rule_save`, `meeting_rule_delete` (answers the body; Undo saves it back), `meeting_rule_order`, `meeting_text_save`, `task_save`, `task_delete`; read-only `meeting_read {part: transcript|files|file|doc}`, `meeting_text`, `meeting_skills`, `meetings_reveal`. Settings › Meetings saves through `settings_update {meetings: {…}}` (`MeetingSettings::apply`: camelCase fields, one checked at a time, refusals carry `field`). Errors added: `transcript_blocked`, `transcript_missing`, `folder_missing`, `folder_unwritable`, `skill_missing`, `too_large`, `unreadable`. `meeting_text` answers `{text, path, linked, cut}`: a glossary or tag list that exists but can't be read is `unreadable`, one over 100 KB comes back cut (`cut: true`), and `meeting_text_save` refuses to write over either, so Settings shows them read-only.
- **Meetings root.** `~/CodeMie Connect/Meetings` by default, made on the first save. A custom root (picked with the `meetings_root_pick` Tauri command, saved with `settings_update {meetings: {root}}`) must already exist; a missing or read-only one is `folder_unwritable` (“choose the folder again”). New meetings go to the root of the moment; saved ones keep their folders. A root change copies `glossary.md` and `tags.md` into the new root when it has none (never over one it has); `settings_update` then answers `texts {copied, kept, failed}` and the toast says which. Folder names follow `folderPattern` (`echo` `YYYY-MM-DD_HHMMSS-<slug>`, `date-title`, `title-date`; slug ≤ 60 characters, `-2`, `-3` on a collision).
- **Folder files** (Echo-compatible): `transcript.vtt` (kept with `keepVtt`), `transcript.md`, `segments.json`, `meeting.json`, `meta.json` (snake_case), `notes.md` (the main document) and `notes.<template>.md`, `notes-history/` (`keepVersions`; a document file the record doesn't know, e.g. after signing out and back in, moves there before a run or *Make main* would write or rename over it), `tasks.json` (Echo's `actions.json` shape), `run.log`. `glossary.md` and `tags.md` live in the root unless `glossarySource` is `file` (then the two linked files are only read).
- **Contract fixtures.** `meeting-records.json`, `meeting-transcript.json`, `meeting-files.json` (`contract_fixtures_match_the_real_meetings`), `meeting-notes-job.json`, `meeting-ready.json`, `note-templates.json`, `meeting-rules-cases.json`, `glossary-parse.json` (`contract_fixtures_match_the_real_meeting_notes`), `task-records.json`, `task-delete.json` (`contract_fixtures_match_the_real_tasks`).

Visual values follow `prototypes/milestone-1/CODEMIE-DESIGN-SPEC.md` (extracted from `codemie-ui`): GeistMono UI, 28 px buttons, 32×16 switches, 16 px checkboxes, 8 px dialogs over a 50% scrim.

Settings → CodeMie is native (`ui/workspace/codemie/`). It runs the CLI through `run_capture` / `run_stream`, uses the PTY only for `codemie setup`, and asks Rust only for what the CLI cannot tell it (`read_codemie_profiles`, `codemie_url_check`, `codemie_org_defaults`, `codemie_app_states`, `open_agent_in_terminal`). The legacy `renderer.js` installer UI is no longer mounted in Settings; it serves smoke/probe mode and the storage-recovery page only. The CodeMie runtime downloads in the background on first launch. Preserve the installer contracts and original CLI/profile/PATH ownership. Workspace storage failure leaves existing tools accessible; runtime failure leaves the local workspace usable.

Workspace presentation, source access and pinned-profile revisions are separate. Account-bound sources are canonical; workspace decisions remain local. Background jobs recheck account generation, policy, selected sources, claim attempt and current schedule/rule before acting. Calendar cursors and completed resource rounds commit together. Unknown send/OS outcomes are never blindly retried.

### Meeting recording (`src-tauri/src/recording/`)

On-device recording and transcription of Teams calls; spec `docs/superpowers/specs/2026-12-11-meeting-recording-design.md`, plan `docs/superpowers/plans/2026-12-11-meeting-recording.md`, measured budgets and by-eye checks `docs/superpowers/specs/2026-12-11-meeting-recording-results.md`.

| Module | Owns |
|---|---|
| `recording/mod.rs` | `Recorder`: the call it follows, arms, one recording at a time, Record / Join & record / Stop / Cancel, the snapshot's `RecorderState`, `RecorderEvent`s to its sink (`Core`) |
| `recording/detect/` | A Teams call from the microphone Teams holds (`macos.rs`, `windows.rs`); `fake.rs` |
| `recording/teams_ui/` | Reading Teams' call window (title, people, mute, who speaks, sharing) under a CPU budget (`BUDGET_SHARE`); `fake.rs` |
| `recording/capture/` | Two tracks, `mic.wav` and `remote.wav` (Teams' audio by process tap on macOS 14.2+, loopback on Windows), sample-aligned; `recover` closes parts a crash left open; `fake.rs` |
| `recording/speech/` | NeMo-Speech.cpp loaded at first use (`nemo.rs`), the models downloaded at setup and checked by SHA-256 (`models.rs`, `<data>/models/`), echo cancelling (`aec.rs`), the utterance cutter (`vad.rs`); `fake` engine and diarizer |
| `recording/live.rs`, `transcribe.rs` | The live pass during the call and the speech thread that runs it and the queued final passes, at the lowest priority |
| `recording/finish.rs`, `voices.rs` | The final pass: echo out, utterances, decode, diarize, name the voices, write the text |
| `recording/arms.rs`, `matching.rs`, `watch.rs`, `tray.rs`, `permissions.rs`, `settings.rs`, `setup.rs` | Arms, call-to-meeting matching, the once-a-second watcher, the tray menu, OS permissions, `settings.meetings.recording`, and the window's setup actions (permissions, models, Try it) |
| `workspace/meetings/adhoc.rs`, `sources.rs`, `dedupe.rs` | Recorded parts on meeting records (`call:<stamp>` for a call with no calendar meeting), the Transcript tab's sources (Teams, Recording, Best of both), and tasks found again not duplicated |

- **Feature gate.** Nothing runs, and the window shows nothing, until a plugin turns on the `recording` feature: the Meeting Recorder plugin (`meeting-recorder`, `connect.features` in its manifest; `plugins/features.rs::FEATURES`). Rust asks `Core::feature_active("recording")` (`RecorderSink::active`), the window `featureOn(state, 'recording')` (`ui/workspace/selectors.js`). A recording going when it turns off closes at the watcher's next step (`StopReason::FeatureOff`, `feature_off`) and its final pass waits until the feature is on again; until it closes, the top bar's pill, the tray's Stop and `recording_act` Stop and Cancel stay.
- **Data layout.** Audio and work files (`mic.wav`, `remote.wav`, `meta.json`, `live.jsonl`, `speaking.jsonl`, `transcribe.error`) live in the part's work folder `<data>/recordings/<stamp>/`; the text goes to the meeting folder's `recording/<stamp>/`. Audio never goes to the meetings folder or the snapshot.
- **Crash-loop guard.** A final pass counts an attempt before it decodes; a part whose passes stopped Connect `finish::MAX_ATTEMPTS` (2) times fails (`finish::crashed`) and is not handed out again. At start the `recorder-recover` thread (`lib.rs`) closes parts left open and settles parts left `transcribing`; Record, Join & record and `check_ready` wait up to 2 s for it, and the tray refuses Record and Join & record at once until it is done.
- **Events.** `recording:live` (`{meetingId, stamp, lines}`) carries live lines to the window only; the other recorder events change records and send `workspace:changed`. Plugins get `recording_started`, `recording_stopped` and `transcribed` (`plugins/capabilities.rs`).
- **Packaging.** The speech libraries are bundled with the app: `scripts/stage-speech.sh` and `tauri.speech.macos.json` (Contents/Frameworks, signed with the app; checked by `scripts/check-speech-bundle.sh`), `scripts/stage-speech.ps1` and `tauri.speech.windows.json` (the Vulkan build in `speech\` next to the exe, the CPU build in `speech\cpu\`; `nemo.rs::windows_speech_dir` picks the CPU build when the system's `vulkan-1.dll` doesn't load). The scripts keep the pinned archives in `assets/<os>/speech-downloads/`, which is all CI caches (keyed by the pinned SHA-256s); with `CI` set every stage checks the SHA-256 and extracts again, so nothing is built or signed from a restored folder. `build.rs` weak-links CoreAudio so Connect starts before macOS 14.2. A build without the libraries runs; only transcription is off.

## Milestone 2 boundaries: `ai/`, `storage/`, `plugins/`

Spec: `prototypes/milestone-2/DESIGN.md`; plugin contract: `prototypes/milestone-2/PLUGIN-ENGINE.md`; evidence: `VALIDATION.md` and `PLUGIN-CONFORMANCE.md` next to them.

| Module | Owns | Does not own |
|---|---|---|
| `src-tauri/src/ai/` | Finding Claude Code CLIs (`discover`), reporting which AI profiles are usable (`profiles`: the user's own Claude Code, or a `codemie-claude` profile from `~/.codemie/codemie-cli.config.json`; secrets never read), and running Claude headless and tool-free (`command`, `runner`, `stream`) | What to ask Claude, or what happens to the answer |
| `src-tauri/src/workspace/` (`prompts`, `automations/`) | Prompts for drafts, summaries and automations, the `ai_draft` / `ai_summarize` / `automation_run` jobs, drafts and summaries as records, automation rules, runs and delivery to Today. Nothing is sent: a draft only fills the reply box | Running the CLI (`ai::runner`) |
| `src-tauri/src/storage/` | The user-chosen data folder: `location.json` pointer and root resolution, target validation (cloud folders, network volumes, exFAT, free space), move and adopt (`migrate`), the old copy a move leaves (`old_copy`), and the Settings and recovery commands (`commands`) | The workspace schema |
| `src-tauri/src/plugins/` | Echo-compatible plugins: manifest and permission sheet (`manifest`, `capabilities`), marketplaces over git (`market`, `git`), install, update and remove (`install`, `registry`, `tree`), the QuickJS host (`host/`), Connect's side of `ctx` (`services/`), the manager that loads enabled plugins, the `connect-plugin://` scheme (`protocol`) and caller checks (`caller`), Connect features a plugin turns on (`features`: the manifest's `connect.features`, a "Turns on" sheet line, `Core::feature_active` and the snapshot's `features`; the built-in `codemie` marketplace sits beside `onetest`); `plugins_request` and `plugin_call` (`commands`) | Plugin UI code, which runs in the frame (`ui/plugins/`) |

Frontend counterparts: `ui/workspace/settings-ai.js`, `draft-state.js`, `summary-state.js`, `view-automations.js` and `automations-controller.js` (pure state and renderers), `settings-storage.js` and `data-location-flow.js`, `settings-plugins.js` and `today-plugins.js`, and `ui/plugins/host.js` (frame management in the window). The Claude chooser (`ai-chooser.js`) is shared by Inbox, Today and Settings. Detection (`ai::profiles`) calls a CodeMie profile ready once `codemie-claude` and the profile exist; Settings → Claude and the chooser take the active CodeMie profile's sign-in from Settings → CodeMie (`withCodemieSignIn` over `codemie/controller.js` `signIn()`), so one profile never shows two readiness states, and a profile that needs sign-in offers CodeMie's browser sign-in (`cm-profile-login`). The CodeMie setup sheet opens only after the workspace opens, never over the recovery page (which closes it), and not in the marketplace smoke (`CODEMIE_PLUGIN_SMOKE`), which runs no CodeMie CLI command.

### Updates (`src-tauri/src/updates/`)

`Updates`, managed by Tauri even when no workspace opened (the recovery page), owns the version checks (spec `docs/superpowers/specs/2026-12-03-cli-and-app-updates-design.md` §6.2):

- **Schedule.** Connect's release manifest, npm's latest CLI and `codemie --version`, side by side: 30 s after launch, then every 6 h; after a failed check 15 min, 1 h, then 6 h. `updates_check {force: true}` (Check now) ignores the schedule; one check runs at a time and a request during it gets the one after it.
- **State.** `<default folder>/updates.json` (`state.rs::UpdatesFile`: versions, `checkedAt`, `attemptedAt`, `failures`, `lastError`, `notified`, `deferred`), never in a data folder the person chose. A failed source's `error` is one sentence (`RELEASES`, `NPM`); the sentence with the reason goes to the session log (`commands::logger::write_line`). Check times later than the launch are dropped at launch.
- **Commands and event.** `updates_status` (the state at once), `updates_check {force}`, `updates_defer {key, until?, skipVersion?}`, each `require_main_frame` first; `updates:changed` carries `UpdatesView` after every change. Connect's own install is `commands/app_updater.rs::download_and_install`.
- **Managed CLI copy.** When a check finds a newer CLI and the CLI is Connect's own copy, the schedule installs it while `Busy` is false. The person's own npm CLI is only reported.

**Three busy holders, one writer each.** The exit gate is `workspace::exit_allowed`. On macOS: no window operation, and no update unless its new app is in place; a scheduled install doesn't hold Connect open, since it stages in its own folder, switches with one atomic rename and the next launch removes what a quit left (`runtime.rs` `mac`). Elsewhere a scheduled install holds it open too: the Windows CLI swap is two renames and `remove_leftovers` deletes `.old-cli`.

| Holder | Flag | Writer | Readers |
|---|---|---|---|
| The window's CodeMie operation (setup, an install) | `Core.installer_busy` | `workspace_installer_busy` (`codemie/service.js` guard, legacy `renderer.js`) | exit gate, the update (refuses, then waits after the swap), the schedule's `Busy`, `storage::commands::ensure_can_restart` |
| The schedule's CLI install | `Updates::cli_installing` | `install_if_due`, around `(deps.install)(version)` | exit gate (off macOS), the update (refuses, then waits after the swap) |
| Connect's own update | `app_updater::UPDATE_HELD` (process-wide), with `Core.quitting_for_update` once the new app is in place | `download_and_install` (compare-and-swap; a second press is refused) | exit gate, the schedule's `Busy`, `ensure_can_restart` |

After the swap, `download_and_install` (`restart_when_free`) waits while a window operation or the schedule's install runs, says so once through `engine:update-progress {id, message}`, then asks to quit; when an operation starts as it asks, the exit gate refuses and it waits and asks again, so the command never answers. The wait has no time limit: a guided setup waits for the person.

### Data root and private root

`storage::location` resolves a data root and a private root (DESIGN.md §8). By default both are `~/Library/Application Support/com.epam.codemie.installer/workspace/`; when the user moves the data, the data root is `<picked folder>/CodeMie Connect Data/` (marked by `.codemie-connect.json`, with its own lock so two Macs cannot share one drive) and the private root stays where it was.

| Root | Holds |
|---|---|
| Data root (movable) | `workspace.sqlite` (+ WAL/SHM), `ai-staging/`, `plugins/` (packages in `installed/<id>/<version>/`, plugin data, registry) and automation run output |
| Private root (never moves) | `credentials/` (Microsoft and CodeMie sign-in), plugin secrets (written `0600`), `codemie/` (tools the user let run, skills Connect installed, and in `last.json` the server signed in to last with a hash of the account), `owner.lock`, `window.json` and `location.json` |

Credentials and plugin secrets therefore never land in a cloud-synced or external folder; target validation also refuses cloud-synced folders, network volumes and exFAT, and checks free space. A move copies and verifies, swaps the pointer, then leaves the old copy for the user to remove. Contract fixtures `location-*.json` and `check-*.json` pin the commands' responses.

### Plugin host and isolation

A plugin has two halves. Its host half (`main.js`) runs in Rust; its client half (`client.js`) runs in the UI.

- **Host half.** One QuickJS runtime on its own OS thread per plugin (`host/worker.rs`), so a stuck plugin holds up no other. Only JSON text crosses the bridge (`host/bridge.rs`, `prelude.js`); bridge functions never throw and never call back into JavaScript. Every entry into JS is a turn with a budget: a 5 s slice of the plugin's JavaScript, counted in the CPU time its thread got so a busy machine doesn't spend it, and 10 s in all, where the sync host services it called count by the clock; 20 s by the clock at most, and by the clock alone where the CPU clock can't be read (30 s call limit, and a call still queued behind another turn is dropped instead of stopping the plugin; awaiting a host call such as `claude.run` or `scripts.run` does not count, bounded overall by the 61 min `host_wait`). A plugin that overruns is faulted: its runtime is dropped, waiting callers hear `timeout`, and it is rebuilt on next use or after a backoff (30 s, doubling to 10 min) so its timers resume. JSON crossing the boundary is capped at 16 MB (R35).
- **Services.** `plugins/services/` implements Connect's `ctx`: scoped store and cache, files (in folders the user gave the plugin; never a hidden one, nor one that is, holds or lies in one of Connect's own: `<data root>/plugins`, the private root, the speech models and the programs Connect starts, `PluginPaths::own`), `http` (hosts the plugin declared, nothing private), notifications, settings (secrets in the private root), Claude runs (tool-free, or with read or edit tools in a folder the user gave the plugin; a folder whose `.claude/settings.json` or `settings.local.json` names a key or credential helper, or an `env` variable that would send the run elsewhere — `ANTHROPIC_*`, `AWS_*`, `CLAUDE_CODE_USE_*`, proxies, `CLAUDE_CONFIG_DIR` and the like — is refused; telemetry and other `env` pass, `services/claude.rs::refuse_redirecting`), package scripts (`services/scripts.rs`: runs scripts declared in `uses.scripts` inside their skill folder via their shebang interpreter, one in-flight run per script, ≤ 100 args ≤ 32 KB each, 1 MB stdout/stderr caps, up to 3600 s timeout, environment stripped of `CLAUDE*`/`ANTHROPIC*` with `ECHO_PLUGIN_SCRIPT=1`, `ECHO_PLUGIN_CACHE=<store>/cache`, and `PATH` starting with Connect's `codemie`, Connect's Node and npm's global bin), git in those folders (`vault_git.rs`), one web page from an address the user typed (`web.rs`), deliveries to Today, `echo.read`, Microsoft 365 reads (`m365.rs`), events, sign-in (GitHub reads `gh auth token` only after the user presses Sign in). A service checks the plugin's grants on every call.
- **CodeMie.** `ctx.codemie.call(op, args)` (`services/codemie/`): Connect holds the sign-in (`session.rs`) and offers a fixed list of named calls (`OPS`; the doc of `mod.rs` has the table and says how to add one), so a plugin gets no header, no session and no way to name an address. Each call is checked in this order: the agreed part of `uses.codemie` (`chat`, `files`, `skills`, `analytics`), the plugin's page on screen when it changes something, or tells somebody something, the arguments, and for some a yes in Connect's own dialog. For that Rust answers the window `{confirm: {token, kind, facts}}` instead of `{value}`; `ui/plugins/codemie.js` shows the dialog (`codemie-dialogs.js`, `codemie-skill-dialogs.js`) and sends the choice back with the token, and the frame hears of neither. `main.js` has the same call for the four ops in `HOST_HALF` (`host_half.rs`), which only read, 4 at once; any other is `permission`, and a failure has one of the host half's six codes (`api.rs`, `From<Fail>`).
- **Client half.** Each plugin UI is an `<iframe sandbox="allow-scripts">` (opaque origin, no `allow-same-origin`) whose `src` is `connect-plugin://<id>/…`, on Windows `http://connect-plugin.<id>.plugin.localhost/…` (R30: macOS 13.3 or newer and Windows with WebView2 122 or newer, never Linux; plugin pages stay shut where the network can't be closed to them, `frame_network.rs`). The window asks for the form of the address, or why there are no pages (`plugins_request` `frames`). On Windows `frame_webview2.rs` starts the browser without any network, for all of Connect: a page of Connect's that needs something from the web gets it through Rust. Its arguments aren't made for production, so Connect asks the browser at every start whether it has a network. Under `cargo tauri dev` on Windows the window's own page comes over the network, so plugin pages stay shut there; use a built app. The browser's own keys, menu and drops are kept quiet in the window and in each frame (`ui/plugins/frame/browser.js`). Each plugin is its own origin with its own CSP; files come from the plugin's active version only; Connect's shim is served from `__host/`.
- **Bridge rules.** The frame and the window talk over a `MessageChannel` made afresh on each load; messages are versioned, have exactly the documented fields, and anything else is dropped (`ui/plugins/frame/messages.js`). The window never takes a plugin id from a message: the channel names the frame. A frame can call only its own plugin's host-half commands. Inside a frame `__TAURI__` and `__TAURI_INTERNALS__` are absent, `ipc://` fetches fail and `parent.document` throws; `plugins::caller` also refuses `Origin: null` and non-main-page callers in sensitive commands. This is checked by the isolation smoke, not assumed.
- **Permission sheets.** Installing or updating reads the manifest's `uses`, and `capabilities` builds a sheet listing every capability with its Connect status (supported, partial with its limit, unsupported), naming each `uses.scripts` program (and its timeout when over 300 s). The user agrees to the sheet; the backend recomputes it and compares `sheetHash`, so an install or update that changed since the sheet was shown is refused and shown again. An update that changes what the plugin asks for, or any file in a skill folder holding a declared script, needs a new agreement.

Plugin ids are lowercase (`valid_id`), because they are also URL hosts.

### Where Milestone 2 differs from Echo

Connect implements plugin engine 1.0 (PLUGIN-ENGINE.md §10) and gives plugins what Echo 0.10.7 does (`manifest::ECHO_COMPAT`): `engine` is checked, and a manifest whose `echo` range needs a newer Echo is refused with "needs a newer Connect". Knowledge (`obsidian` 1.0.1 and 1.1.0) runs unmodified on it.

- **Host half, Echo 0.10's members.** `crypto.sha256`; `store.update` and `store.walk`; `fs` writes guarded by `ifSha` or `createNew` (`cas.rs`), `stat`, `search`, `append`, `copyIn`, strict reads and `walk {sha}`, never into a hidden file or a skill (`hidden.rs`); `markdown(md, opts)` and `markdown.links`; `git.info/status/log/show/commit/init`; `web.read` and `http.askAddress` (the address typed in Connect's own box); `claude.run` in a granted folder (`read`, `edit`, or `copy` into a snapshot under the plugin's cache), with keys and `claude.stop`; `system.pickFiles` (handles, never paths); `echo.read('calls' | 'source' | 'me' | 'recording' | 'dictionary')` from Connect's saved meetings and glossary (`workspace/plugin_calls.rs`; the grant `calls` alone reads `source` for `call:` ids only; a `thread` or `client` filter finds no call, Connect having neither); `echo.read('people')` as Echo 0.10.1's row (`places`, `reports_to`, `reports` and the rest), from who wrote and who was in the meetings, with no place in any thread, so Knowledge 1.1.0's person pages write nothing; `m365.search/mailThread/chat` from synced mail and Teams chats (`workspace/plugin_m365.rs`); `threads.get/set/list` (`services/threads.rs`: custom scopes in `scopes.json` + `threads/<id>.json` and read-only `watch-<ns>-<code>` auto-scopes from `<ns>.watch`); parameterized widget evaluation `ask_widgets` (`manager.rs`) for `dashboards` and `widgets[].params`; events `minutes_written` (after a notes run writes the main notes) and `transcribed` (after a transcript is saved). Connect says it gives plugins Echo 0.10.7's API (`manifest::ECHO_COMPAT`); of what Echo added after 0.10.1 it has section settings, plugin dashboards, parameterized scorecard widgets and `thread.profile` scope slots (Client half, below), not `ctx.expose`/`ctx.plugins`, `ctx.files.text`, `ctx.speech`, `ctx.store.copyIn`/`usage`, or `ctx.claude.run`'s `images`, `onText`, `resume`, `store` and `tools: "files"`; `uses.speech` and `uses.plugins` are refused as unknown, and `network.web` is a sheet line marked partial (unsupported when it is all the plugin asks for).
- **Client half.** `ctx.claude.session` (Claude Code in Connect's terminal dock, in the folder, as in Echo's panel; refused on Windows, where the dock starts nothing, `Terminals::start`; started from a clean environment plus the login shell's exports, `commands/terminal.rs::command`), `installSkill/removeSkill` (after Connect's own confirmation, `skills.rs`), `system.reveal`, `onFileDrop`, `ui.sheet`, and `slots`: a meeting's page is Echo's call page (`where().view === 'calls'`); the frame draws `call.header`, `call.menu` and `call.minutes` and the window shows them as text only; a sheet opened while the plugin's page isn't on screen lays its frame over the window; `echo://call/<folder>` opens that meeting. `thread.profile` renders inside the plugin's sandboxed frame when configuring a custom scope on a plugin dashboard (`#/boards/<plugin>/<dashboard>`, `view-plugin-board.js`); `client.profile` is accepted, not drawn. A Settings section that names its manifest settings (`ctx.settings.section({settings, settingsAt, changed})`, Echo 0.10.7) gets Connect's fields for them above or below its frame, which then takes the height it draws; Settings → Plugins → the plugin says "Set in <section>" for those while the plugin is on and its frame has loaded, and draws its other text and on/off settings itself (`plugins_request` `set_setting`; secrets and folders are not set there). A plugin's card on that page can hold settings too (`ctx.settings.add({render, settings, changed})`): one it names with `draw: false` it draws itself and has no field of Connect's while the plugin is on and its frame has loaded; Connect draws all others under the card. A save tells the frame, and the section or card hears `changed(key)`.
- **Connect's words and look.** Echo's plugins say "Echo" for the app they run in. The frame reads Connect instead in the plugin's own phrases only: `host_phrases` (`plugins/phrases.rs`) collects the text around each "Echo" in the package's scripts, and the shim rewrites text nodes and `title`/`aria-label`/`placeholder` that match one (`ui/plugins/frame/host-words.js`), never inside text boxes, code or `[contenteditable]`, nor a vault page's own text (Knowledge's `.kn-doc`, `.kn-props`, `.kn-tree`); Settings' summaries use the same words. Files a plugin writes keep its words. Knowledge 1.0.x to 1.2.x also get `skins/obsidian.css`, which restyles its components in Connect's look and is checked against the published `knowledge.css` (`ui/test/knowledge-skin.test.mjs`).
- **Error texts are Echo's words**, which plugins match by regex (`/is there already/`, `/changed since( you read it)?/`, `/not UTF-8/i`, `/hidden/`, `/isn't installed/`, `/isn't connected/`, `/may reach only/`, `/the run's key is busy/`, `/isn't a skill .* added/`); `services/contract_tests.rs` runs each regex against Connect's real message.
- **Still Echo-only.** `sessions`, `channel`, `agent`, `clients`, `threads.setStage`, `view`, `knowledge` and `claude.hasPlugin/installPlugin` are `undefined`, so plugins feature-detect them; `terminal` is `false`. `echo.read('threads')` is `[]`; `threads_changed` is not sent. `call_started`, `call_ended`, `recording_started` and `recording_stopped` are sent while a plugin has meeting recording on (`recording/`), and `echo.read('recording')` reports the recorder. A plugin that calls an Echo-only member without a check fails to load with a clear `unsupported:` message (Telegram today; its fix is in the plugin). Page widgets on Today are text only. Deliveries to mail and Teams are held on Today with Copy; Connect never sends them. Knowledge 1.0.x gets Connect's look from `ui/plugins/frame/skins/obsidian.css`, restyling only.

---

## Structure and boundaries

### Rules
- R1. Put Personal Workspace domain code (Microsoft sign-in and sync, records, jobs, meetings, tasks, automations) in `src-tauri/src/workspace/` and reach it from the window through the `workspace_request` command, which hands a typed `Request` to `Core::request`; installer and CLI system calls stay in `src-tauri/src/commands/` (the workspace keeps running while its views are hidden). Evidence: `src-tauri/src/workspace/mod.rs::workspace_request`
- R2. Keep the installer step flow in JS (`ui/engine.js`, `ui/handlers.js`, Option B) and load the legacy installer UI (`ui/renderer.js`) through `initLegacyTools`, which `boot` does for smoke and probe runs and `recoveryAction` for the recovery page's tools; the window's page is `ui/workspace/app.js`, the module `ui/index.html` loads. Evidence: `ui/workspace/app.js::boot`
- R3. Keep Microsoft credentials in Rust: the refresh token is a `Credential` written to `credentials/graph-<connection id>.json` by `cache_path`, and `models::Connection`, which the snapshot carries to the window, holds account and sync fields and no token field. Evidence: `src-tauri/src/workspace/credentials.rs::cache_path`
- R4. Put credentials and plugin secrets under `CorePaths.private`, which a data-folder move leaves in place; movable data goes under `CorePaths.data`. Evidence: `src-tauri/src/workspace/paths.rs::CorePaths`

### Constraints
| Do not | Do instead | Why | Evidence |
|---|---|---|---|
| Add a token or secret field to a snapshot type (`Connection`, `Settings`, `Record`) | Keep it in `workspace/credentials.rs` or the plugin secret store under the private root | the snapshot crosses IPC into the webview | `src-tauri/src/workspace/models.rs::Connection` |
| Move installer Engine orchestration into Rust | Add a thin command in `src-tauri/src/commands/` and call it from the JS handler | Option B keeps the tested Engine and its approval gate in JS | `ui/engine.js::Engine` |

### Read first
| When you are | Exemplar | Why this one | Tests |
|---|---|---|---|
| adding a workspace feature end to end | `src-tauri/src/workspace/tasks.rs::Core.task_op` | newest complete feature: operation dispatch, meeting-folder lock, repository write, history | `src-tauri/src/workspace/tasks.rs::task_delete_returns_the_body_and_save_restores_it` |

---

## Component Responsibilities

| Component | Responsibility | Depends on |
|---|---|---|
| `engine.js` | Step sequencing, approval gates, fatal/non-fatal logic | handlers.js, models.js |
| `handlers.js` | Per-step logic — calls `runner-bridge.js` for system ops | runner-bridge.js |
| `runner-bridge.js` | Tauri `invoke()` / `listen()` wrappers | Tauri IPC |
| `renderer.js` | Legacy installer UI (home/wizard/connect views, Engine construction), loaded by `initLegacyTools` for smoke/probe runs and the recovery tools | engine.js, runner-bridge.js |
| `commands/runner.rs` | `run_capture`, `run_stream`, `run_fresh_env` — login-shell exec | tokio, state.rs |
| `commands/inspector.rs` | `check_git/node/npm/codemie`, `check_profile_status` | runner.rs |
| `commands/runtime.rs` | `runtime_ready`, `ensure_runtime`, `update_cli` — Node from nodejs.org (pinned SHA-256 in runtime.json) into `runtime/node-<v>`, the CLI via `npm ci` with the embedded `assets/codemie-cli` lock into `runtime/cli-<v>`, `node`/`cli` links switched atomically; `update_cli` installs a newer npm release in the background; stale dirs removed at launch; the legacy adapter gates CLI-dependent boot on it | reqwest, sha2, state.rs |
| `state.rs` | `AppState` — PTY handle, remembered PATH dirs, `bundled_injected`, `existing_cli_detected` (the user's own CLI: no download) | pty.rs |
| `error.rs` | `InstallerError` (thiserror) → serializes to String for IPC | — |

## Patterns in use

### Rules
- R1. Send a workspace mutation through `store.mutate`: it queues calls and sends them one at a time, each with a new `operationId` UUID and the snapshot's `expectedRevision`, and reads a fresh snapshot after the queue, so the UI renders what native storage kept. Between two queued writes, a `REBASE_SAFE` next one is sent on the read-only `revision` operation instead of a full snapshot. Evidence: `ui/workspace/store.js::createStore`
- R1a. Give an operation a preview (`createStore(invoke, { optimistic: { op: (snapshot, data) => snapshot } })`, in `app.js`) when its click must show at once: the store lays the change over the snapshot until a read asked after the write lands, and takes it back if native refuses. The map is `OPTIMISTIC` in `app.js`: tasks (`tasks-model.js::previewTaskSave`, including a new task under the write's operation id, `previewTaskDelete`) and meetings (`meetings-model.js::previewMeetingSet`, `previewMeetingDoc` for Make main and delete, `previewRun` for Make notes and Download again, `previewJobCancel` for Stop). A previewed write settles when native answers, so a controller moves focus at once and shows its toast on that answer (a refused step never shows a success); `app.js` `mutate` redraws again on `store.idle()`, when the queue's read has landed. Evidence: `ui/workspace/store.js::createStore`
- R1b. Read what changed, not the whole workspace: `createStore(invoke, { deltas: true })` (app.js) sends `changes_since {revision, scope}` once it holds a snapshot and applies the answer with `changes.js::applyChanges`; it reads the full `snapshot` at first, on `{reset: true}` and on any error. Native keeps a change log (`changes` table, filled by triggers on `records` and `jobs`, a message's conversation kept; pruned to 100k revisions or 24 h, whichever keeps less, in `background_round`; `changes_meta.changes_from`, never a column on `meta`, whose three-value insert every older build runs; no `SCHEMA_VERSION` bump; a catalog written again unchanged is not written), and `changes.rs::changes_since` sends the changed records as the snapshot shows them (shared `visible_where` queries; a changed message, decision, incident or summary brings its whole conversation, projected by `inbox::project_with`), `removed` keys, automation runs whole (`replace`), changed jobs (the whole list, `jobsAll`, when one went), and the small parts whole; a changed chats catalog re-projects every chat (at most 25 messages each); it resets on another scope (`scope_hash_of`), a pruned revision, a `rule` change, an incident whose message is gone, or over 2000 records. `store.refreshAfter` lets changes heard while its read is on its way share one more read. `changes.rs::a_delta_applied_to_a_snapshot_is_the_next_snapshot` is the parity test; `changes-since.json` the contract fixture. Measured on 18 MB (debug): snapshot 1.2–1.4 s / 15 MB, task delta 7 ms, 50-mail delta 33 ms, quiet sync round 29 ms, sync round with chat activity 205 ms / 1.3 MB. Evidence: `src-tauri/src/workspace/changes.rs::Core.changes_since`
- R2. Add an operation to `REBASE_SAFE` when its outcome does not depend on the revision the person saw; the store then retries it once after `stale_view`, with the same operation id, on the fresh snapshot. Evidence: `ui/workspace/store.js::REBASE_SAFE`
- R3. Keep `view-*.js`, `*-model.js` and `shell.js` pure (state in, HTML string or value out, provider text through `escapeHtml`) so `node:test` can import them; `app.js` reads `document` at import and wires them to the DOM. Evidence: `ui/workspace/shell.js::renderShell`
- R4. Give a new control a `data-action` with its feature's prefix (`task`, `meeting-`, `doc-`, `meetings-settings-`, `cm-`, `plugin`, `automation`) and handle it in that feature's controller, made by a `create…Controller` factory that receives `state`, `snap`, `mutate`, `render` and `toast`; `handle` in `app.js` routes by prefix. Evidence: `ui/workspace/app.js::handle`
- R5. Run a Claude prompt through `Core`'s `Arc<dyn ClaudeRunner>` with a `RunSpec`; `build_command` makes the call headless and tool-free (`--tools ""`, `--strict-mcp-config`, `--no-session-persistence`). Evidence: `src-tauri/src/ai/command.rs::build_command`
- R6. Build a CodeMie CLI command string in `cliCommands` and pass each interpolated value through `assertSafe`, because `run_capture` and `run_stream` hand the string unchecked to `/bin/zsh -lc` or `cmd.exe /c`. Evidence: `ui/workspace/codemie/cli.js::cliCommands`

### Constraints
| Do not | Do instead | Why | Evidence |
|---|---|---|---|
| Call `invoke` from a `view-*.js` renderer | Call the controller, which calls the store or `codemie/service.js` | views stay importable by `node:test` | `ui/workspace/codemie/service.js::createCodemieService` |
| Spawn `claude` with `Command::new` | Go through `ClaudeRunner` (`CliRunner` in the app, `FakeRunner` in tests) | the runner holds the isolation flags, the two-run limit and cancellation | `src-tauri/src/ai/runner.rs::ClaudeRunner` |

### Read first
| When you are | Exemplar | Why this one | Tests |
|---|---|---|---|
| adding a page controller | `ui/workspace/tasks-controller.js::createTasksController` | injected store, render, modal and toast; Undo through `mutate` | `ui/test/tasks-controller.test.mjs::harness` |
| adding a Settings → CodeMie CLI call | `ui/workspace/codemie/service.js::createCodemieService` | `run()` logs to "What CodeMie ran", throws a sentence on a non-zero exit, tells Rust the installer is busy | `ui/test/codemie-service.test.mjs::harness` |

---

## Request flow

Frontend→backend: `invoke('<command_name>', { arg })` via Tauri IPC; the workspace window's invoke is wrapped by `withAppOrigin`.
Backend→frontend: `app.emit("<area>:<event>", payload)` events, e.g. `engine:cmd-line` from `src-tauri/src/commands/runner.rs::run_stream`, `workspace:analytics` (`{running, done, total, label, failedDays}`, the failed days as `[{day, reason}]`), which the analytics fetch sends after each window it reads and when it ends (`src-tauri/src/workspace/analytics/fetch.rs::Core.emit_progress`), `updates:changed` (`UpdatesView`, `src-tauri/src/updates/mod.rs::Updates.emit`) and `engine:update-progress` (`{id, percent}` while Connect's update downloads, `{id, message}` while its restart waits, `src-tauri/src/commands/app_updater.rs::download_and_install`).

Commands are registered in `src-tauri/src/lib.rs::run`, inside `plugins::caller::app_page_only(tauri::generate_handler![…])`. The update commands `updates_status`, `updates_check` and `updates_defer` answer from the managed `updates::Updates`; Connect's own install is `commands::app_updater::download_and_install` (see Updates above).

| ✅ DO | ❌ DON'T |
|---|---|
| Call installer system ops via `invoke()` in `runner-bridge.js` (legacy installer) or `codemie/service.js` (Settings → CodeMie) | Import Node/OS APIs directly in frontend JS |
| Add new Rust commands to a module file + register them in `lib.rs` | Move installer Engine orchestration into Rust |
| Use `CmdResult<T>` in `src-tauri/src/commands/` and `workspace::models::Result<T>` in workspace, storage and plugins commands | Return raw `String` errors from commands |

### Rules
- R1. Reach native workspace state with `store.mutate` or `store.query`, which call `invoke('workspace_request', {request})`; `withAppOrigin` adds the page's `Origin` header, which `require_main_frame` checks after Tauri falls back to postMessage. Evidence: `ui/workspace/app-invoke.js::withAppOrigin`
- R2. `workspace_request` runs `require_main_frame(&call)?` first; `Core::request` then answers read-only operations (`snapshot`, `revision`, `changes_since`, `ai_status`, `ai_usage`, `meeting_read`, `meeting_text`, `message_text` (an Outlook message's short text and short sanitized HTML, both read once and kept as a `message_text` record that no snapshot or delta carries; the window draws the HTML in a no-script sandboxed frame, `ui/workspace/mail-frame.js`, whose links reach the navigation guard as `connect-link:` new-window requests, `src-tauri/src/navigation.rs::LINK_SCHEME`), the analytics operations `analytics_status`, `analytics_refresh`, `analytics_retry`, `analytics_view`, `analytics_session`, `analytics_report` and `analytics_app`, …) before it takes the mutation lock and the revision fence. The analytics ones carry no operation id: `analytics_refresh` and `analytics_retry` start the background fetch (one at a time) and answer at once. Evidence: `src-tauri/src/workspace/mod.rs::Core.request`
- R3. A mutation reserves its operation id and bumps the revision in `check_request` before asynchronous work; a repeated id with the same content returns the stored result through `operation_result` instead of running again, and other content under that id is `conflict`. Evidence: `src-tauri/src/workspace/repository.rs::Repository.check_request`
- R4. Queue Claude work as a job keyed by its source (`queue_ai_job` reuses a queued or running job with the same key) that the background loop claims; the operation returns at once and the UI follows the job in the snapshot. Evidence: `src-tauri/src/workspace/ai_jobs.rs::queue_ai_job`
- R5. Branch on `code` of a workspace error in the UI (`stale_view`, `storage_unavailable`, `needs_login`, `validation`, `conflict`) and show `message` as written; `storage_unavailable` from a workspace call opens the recovery page. The Analytics page's errors stay on that page: `needs_cli`, `cli_incompatible` (the CLI answers in a format this Connect doesn't read), `analytics_unavailable` (its files in `<data root>/analytics/` can't be read or written), `cli_failed` and `timeout`. Evidence: `ui/workspace/app.js::watched`

### Constraints
| Do not | Do instead | Why | Evidence |
|---|---|---|---|
| Await Graph or Claude inside a synchronous mutation | Queue a job and return | the mutation lock holds the person's other edits behind it | `src-tauri/src/workspace/mod.rs::Core.request` |

### Read first
| When you are | Exemplar | Why this one | Tests |
|---|---|---|---|
| tracing a workspace request end to end | `src-tauri/src/workspace/mod.rs::Core.request` | read-only answers, mutation lock, revision fence, dispatch, operation result | `src-tauri/src/workspace/mod.rs::runtime_io_failure_reports_storage_unavailable` |

---

## Error Handling Pattern

`InstallerError` (thiserror) is the error type of the installer commands in `src-tauri/src/commands/`. It serializes to a plain String so the frontend receives a readable message — mirrors the Electron app's `throw new Error(msg)` pattern. Workspace, storage and plugins commands return `WorkspaceError` (`code`, `message`, optional `retry_after`, `class`, `field`) instead.

- Definition: `src-tauri/src/error.rs::InstallerError`
- Alias: `pub type CmdResult<T> = Result<T, InstallerError>` — `src-tauri/src/error.rs::CmdResult`
- Usage: fallible commands return `CmdResult<T>`; infallible ones return `T` directly

---

## State Pattern

`AppState` is managed via Tauri's `manage()` call in `src-tauri/src/lib.rs::run` and injected into commands via `State<'_, AppState>`; `WorkspaceState` (the opened `Core`) and `PluginManager` are managed the same way.

- `remembered` — `Vec<String>` of PATH dirs discovered during the session; used by `run_fresh_env` so a just-installed binary is found without restart
- `pty` — `Option<(String, PtyHandle)>`: the active pseudo-terminal and its id

Reference: `src-tauri/src/state.rs::AppState`

---

## Extension points

1. Create or extend a file in `src-tauri/src/commands/` (installer and CLI system ops) or in the owning module (`workspace/`, `storage/`, `plugins/`).
2. Annotate the function with `#[tauri::command]`.
3. Return `T` (infallible) or `CmdResult<T>` (fallible) in `commands/`; `workspace::models::Result<T>` elsewhere.
4. Register it in `lib.rs` `run`, inside the `generate_handler!` list that `app_page_only` wraps.
5. Call it from JS: `runner-bridge.js` for the legacy installer, `codemie/service.js` for Settings → CodeMie, the store for workspace data.
6. Add a unit test in the same Rust module under `#[cfg(test)]`.

### Rules
- R1. Make `require_main_frame(&call)?;` the first statement of a command that reads or changes workspace, plugin, data-folder or update state, and list it in `every_guarded_command_checks_its_caller_first`, which checks `storage/commands.rs`, `workspace_request`, `plugins/commands.rs`, `updates/mod.rs` (`updates_status`, `updates_check`, `updates_defer`) and `download_and_install`, `check_for_update`. Evidence: `src-tauri/src/plugins/caller.rs::require_main_frame`
- R2. Add a workspace operation as a variant of `models::Operation` (sent in snake_case), dispatch it in `Core::request` (a read-only one before the mutation lock), and add it to `REBASE_SAFE` in `store.js` when its outcome does not depend on the revision the person saw. Evidence: `src-tauri/src/workspace/models.rs::Operation`
- R3. Route a plugin `ctx` service in `HostServices for Services` and check the agreed `uses` key with `Granted::needs` before acting; a plugin's own checks are no protection. Evidence: `src-tauri/src/plugins/services/mod.rs::Granted.needs`

### Read first
| When you are | Exemplar | Why this one | Tests |
|---|---|---|---|
| adding a data-folder command | `src-tauri/src/storage/commands.rs::storage_status` | caller check, main-window check, blocking work off the async runtime | `src-tauri/src/plugins/caller.rs::every_guarded_command_checks_its_caller_first` |

---

## Configuration

| Config | Location | Access |
|---|---|---|
| Install steps | `config/steps.yaml` (macOS) and `config/steps-windows.yaml` (Windows), embedded via `include_str!` | `src-tauri/src/steps.rs::get_steps` |
| Smoke mode flags | `CODEMIE_SMOKE`, `CODEMIE_PROBE_SMOKE`, `CODEMIE_PLUGIN_SMOKE`, `CODEMIE_STATUS_SMOKE` env vars | read by `src-tauri/src/commands/smoke.rs::smoke_mode`; the plugin and status smokes start in `src-tauri/src/lib.rs::run` |
| Session log | `~/Library/Logs/CodeMie/codemie_wizard.log` (Windows: `%USERPROFILE%\AppData\Local\CodeMie\Logs`) | `src-tauri/src/commands/logger.rs::log_path` |
| Pinned runtime | `runtime.json` (Node version and SHA-256s, CLI package and version) | `scripts/stage-runtime.sh`, `build-installer.sh`; the app embeds `assets/codemie-cli/package.json` and `package-lock.json` (`src-tauri/src/commands/runtime.rs::CLI_PACKAGE_LOCK`) |
| Test data folder | `CODEMIE_WORKSPACE_TEST_DIR` (debug builds) | `src-tauri/src/lib.rs::run` |

## Examples

### A workspace operation

Source: `src-tauri/src/workspace/tasks.rs::Core.task_op`

```rust
    pub(in crate::workspace) fn task_op(&self, req: &Request) -> Result<Value> {
        let (w, _) = self.active_workspace(req, false)?;
        // Same order as the other meeting-folder writers: their lock, then the repository.
        let _folders = self.meeting_lock();
        let mut r = self.repo()?;
        match req.op {
            Operation::TaskSave => {
                let mut data = req.data.clone();
                if let (Some(fields), Some(op)) = (data.as_object_mut(), &req.operation_id) {
                    // A new task takes the operation's id, so a retried request makes one task.
                    if fields.get("id").is_none_or(Value::is_null) {
                        fields.insert("id".into(), op.clone().into());
                    }
                }
                let task = task_save(&mut r, &w.id, &data, now())?;
                Ok(json!({"id": task.id}))
            }
            Operation::TaskDelete => {
                let id = required(&req.data, "id", ID_MAX)?;
                let body = task_delete(&mut r, &w.id, id)?;
```

### A serialized mutation

Source: `ui/workspace/store.js::createStore.mutate`

```js
  function mutate(op, data = {}, workspaceId, { retry = REBASE_SAFE.has(op) } = {}) {
    const run = async () => {
      if (!state) await refresh();
      const operationId = crypto.randomUUID();
      const send = () => invoke('workspace_request', {
        request: {
          op,
          data,
          workspaceId: workspaceId ?? state.snapshot.settings.activeWorkspace,
          expectedRevision: state.snapshot.revision,
          operationId,
        },
      });
      try {
        // A background sync moved the revision. Rebase onto the fresh snapshot with the same
        // operation ID; a sync writing record after record can move it again in between, so a
        // few times. A refused attempt reserves nothing natively.
        for (let attempt = 1; ; attempt++) {
          try {
            return await send();
```

## Common pitfalls

| Symptom | Cause | Fix | Evidence |
|---|---|---|---|
| A save fails with `stale_view` right after a background sync | the sync bumped the revision and the operation is not in `REBASE_SAFE` | refresh and let the person review, or add the operation to `REBASE_SAFE` when its outcome does not depend on what they saw | `ui/workspace/store.js::REBASE_SAFE` |
| A command is refused when called from a plugin page or with no `Origin` | `require_main_frame` accepts Connect's own page origin only | call it from Connect's page through the `withAppOrigin` invoke | `src-tauri/src/plugins/caller.rs::require_main_frame` |
| A bundle builds with `errors: 0` but Node cannot resolve its files | a glob key in `bundle.resources` flattens the tree onto file names | map each source to its target; `tests/bundle_resources.rs` checks the map | `src-tauri/tests/bundle_resources.rs::resources_map` |
| A plugin call fails with a permission error although the plugin asked for it | the person did not agree to that `uses` key on the permission sheet | update the plugin and agree to the new sheet | `src-tauri/src/plugins/services/mod.rs::Granted.needs` |

## Quick reference

| Task | Do | Where |
|---|---|---|
| Add a workspace operation | variant in `Operation`, dispatch in `Core::request`, decide `REBASE_SAFE`, test with `mutation` | `src-tauri/src/workspace/models.rs::Operation` |
| Add an installer or system command | function in `commands/`, register in `run`, wrapper in `runner-bridge.js` | `src-tauri/src/lib.rs::run` |
| Add a Settings → CodeMie CLI call | command string in `cliCommands`, run through `run()` in the service | `ui/workspace/codemie/cli.js::cliCommands` |
| Add a plugin ctx service | route it in `HostServices for Services`, check `Granted::needs` | `src-tauri/src/plugins/services/mod.rs::Granted.needs` |
| Read the plugin host design | packages, host half, client half, limits | `prototypes/milestone-2/DESIGN.md` § 7. Plugin host |
| Read the meetings design | transcript states, folder and files, templates | `docs/superpowers/specs/2026-11-17-meetings-transcripts-tasks-design.md` § Transcript states |