// Workspace controller: routing, native snapshot rendering and actions. Settings → CodeMie is
// codemie/controller.js; the legacy installer UI (ui/renderer.js) only serves smoke/probe mode
// and the storage-recovery page.
import { createStore, escapeHtml as e, refreshDelay } from './store.js';
import { updateItems, decisionCount, laterUntil, newerApp, updatesSignature } from './updates-model.js';
import { icon } from './icons.js';
import { badge, button, toast, openModal, confirmModal, onModalOpen, onModalClose, field, textInput, textArea, select, checkbox, controlSelector, soleMatch } from './ui.js';
import { calendarWindow, calendarCoverage, calendarIds, calendarCatalog, calendarColors } from './calendar-model.js';
import { active, decisions, connectionState, records, LANES, messageTitle, collapseChats, messageKey, conversation, draftKeyOf, draftJob, latestDraft, savedReply, summaryKeyOf, summaryJob, summaryFor } from './selectors.js';
import { askCommitment, askCommitmentId } from './summary-state.js';
import { dayKey, dateFromKey, lastFolder, zonedParts } from './format.js';
import { today, drawnGrid, tileDefs } from './view-today.js';
import { createTodayController, attachTodayDrag, newTodayView } from './today-controller.js';
import { GRID, todayOf } from './today-grid.js';
import { activateTab, loadDock, saveDock, setCollapsed, visibleTabs } from './dock-model.js';
import { attachDock } from './dock-controller.js';
import { calendar, eventDetails, eventActions, HOUR_HEIGHT, CALENDAR_DOCK } from './view-calendar.js';
import { inbox, filteredMessages, markAllIds, snoozeUntil, draftChecks, INBOX_DOCK, effectiveLane, lanesDialogBody, lanesFromForm, readerThread } from './view-inbox.js';
import { markDone } from './inbox-done.js';
import { createMessageTexts, frameHtml, textKey } from './message-text.js';
import { fillMailFrames, refitMailFrames } from './mail-frame.js';
import {
  optionsKey, readOptions, pickOption, draftRequest, reconcile, answer, replyBox, runningLabel, chooseOption, draftChoices, draftGaps, unfinishedParts, claudeAvailable, claudeCheck,
  anyVoiceLayerOn, withSkillOption, claudeText,
} from './draft-state.js';
import { settings, settingsTabFor, SETTINGS_GROUPS, SETTINGS_MENU } from './view-settings.js';
import { renderMarkdown } from './markdown.js';
import { trackPress } from './press.js';
import { createCodemieService, prefCache } from './codemie/service.js';
import { createCodemieController } from './codemie/controller.js';
import { createRunLog } from './codemie/run-log.js';
import { createSetupSession } from './codemie/setup-session.js';
import { startSetup, cancelSetup } from '../setup-driver.js';
import { automations, AUTOMATION_TABS, AUTOMATIONS_DOCK, hubTab } from './view-automations.js';
import { createAutomationsController, notificationTarget, newAutomationsState, HUB_ACTIONS } from './automations-controller.js';
import { analyticsView, analyticsCharts } from './view-analytics.js';
import { createAnalyticsController, attachAnalyticsTips } from './analytics-controller.js';
import { SESSIONS_PAGE } from './analytics-model.js';
import { tasksPage } from './view-tasks.js';
import { createTasksController, attachBoardDrag, saveTask } from './tasks-controller.js';
import { newTasksView, previewTaskDelete, previewTaskSave, tasksOf } from './tasks-model.js';
import { meetings, shownCall, MEETINGS_DOCK } from './view-meetings.js';
import { createMeetingsController } from './meetings-controller.js';
import { createMeetingsSettingsController, newMeetingsSettingsView } from './meetings-settings-controller.js';
import { HASH_ROUTES, meetingHash, newMeetingsView, parseHash, previewJobCancel, previewMeetingDoc, previewMeetingSet, previewRun } from './meetings-model.js';
import { renderShell, terminalButton, groupFolded, NAV_GROUPS } from './shell.js';
import { createTerminalDock } from './terminal-dock.js';
import { Terminal } from '../vendor/xterm.mjs';
import { FitAddon } from '../vendor/addon-fit.mjs';
import { nextAiSettings, withCodemieSignIn, LOGIN_STEPS } from './settings-ai.js';
import { chooserBody, CHOOSER_TITLE } from './ai-chooser.js';
import { applyOpenTarget, bootWorkspace, notificationWorkspaceToSelect } from './boot.js';
import { recoveryPage, firstReport, USE_DEFAULT_WARNING } from './recovery.js';
import { formatBytes, removeOldBody, useDefaultBody } from './settings-storage.js';
import { createVoiceController, newVoiceState, voiceBanner } from './settings-voice.js';
import { createDataLocationFlow } from './data-location-flow.js';
import { withAppOrigin } from './app-invoke.js';
import { pluginUrls } from '../plugins/frame-url.js';
import { createPluginHost, internalRoute, openableUrl } from '../plugins/host.js';
import { createCodemieDialogs } from '../plugins/codemie-dialogs.js';
import { createPluginsController } from './settings-plugins.js';
import { createRecordingController } from './recording-settings-controller.js';
import { clockOf, recorderView } from './recorder-model.js';
import { popLines, chooseBody, CHOOSE_TITLE } from './view-recorder.js';
import { holdAt, liveScroll } from './live-scroll.js';
import { transcriptWindows } from './transcript-window.js';
import { morphChildren } from './morph.js';
import { liveRows } from './view-meeting-sources.js';
import { modelProgress, progressText, setupSheet } from './view-recording-setup.js';
import { pluginWidgetCatalog, parseLayoutId, heldText, textOfHtml } from './today-plugins.js';
import { pluginBoards, renderPluginBoard } from './view-plugin-board.js';
import { createPluginBoardController } from './plugin-board-controller.js';
import { IS_WINDOWS, MENU_BAR, keyLetter } from './platform.js';
import { quietBrowser } from '../plugins/frame/browser.js';

const ROUTES = HASH_ROUTES;
const root = document.getElementById('workspace-app');
const legacy = document.getElementById('app');
const rawInvoke = window.__TAURI__?.core?.invoke;
const invoke = rawInvoke && withAppOrigin(rawInvoke, location.origin);
// Any workspace call that finds the data folder unusable switches to the recovery page.
const watched = invoke && (async (cmd, args) => {
  try {
    return await invoke(cmd, args);
  } catch (err) {
    if (err?.code === 'storage_unavailable') showRecovery(err);
    throw err;
  }
});
// These writes show the moment they are asked (tasks: Accept, Dismiss, a move, a date, a new
// one; meetings: the switch and template, Make main, delete a document, Make notes, Try again,
// Stop); the snapshot after the write confirms them, and a refused one is taken back.
const OPTIMISTIC = {
  task_save: previewTaskSave,
  task_delete: previewTaskDelete,
  meeting_set: previewMeetingSet,
  meeting_doc: previewMeetingDoc,
  meeting_notes: previewRun('meeting_notes'),
  meeting_download: previewRun('transcript_download'),
  job_cancel: previewJobCancel,
};
// A read with a snapshot in hand asks only what changed since it (changes.js).
const store = invoke ? createStore(watched, { optimistic: OPTIMISTIC, deltas: true }) : null;

const state = {
  route: 'today', settingsTab: 'general', settingsQuery: '',
  calendarMode: localPref('codemie.calendar.mode', 'week'), calendarDate: new Date(),
  lanePrefs: localJson('codemie.inbox.lanes', null), lane: effectiveLane(localJson('codemie.inbox.lanes', null)), channel: 'all', search: '', showArchived: false, showSnoozed: false, inboxLimit: 200, selectedMessage: null, selectedKey: null,
  // The composer's Reply all choice ({id, all}) for the message open, when the person made one.
  replyAllChoice: null,
  appVersion: '', updateStatus: '', updateBusy: false,
  // Connect's update schedule (Rust `updates_status`, then `updates:changed`): null until read.
  // `updatesChecking`: "Check now" was pressed and its check hasn't answered.
  updates: null, updatesChecking: false,
  ai: { status: 'idle', profiles: [], settings: { defaultProfile: null, routes: {} }, usage: null, error: '', tests: {}, testModels: {} },
  // Settings → General → Data location: the `data_location_get` answer (null until read).
  storage: { info: null, error: '', restarting: false },
  // Reply drafts: this session's reply-box decisions per draft key (see `replyBox`), the open
  // options popover, and failed drafts the user dismissed.
  drafts: {}, summaryUi: {}, draftPopover: null, draftDismissed: localJson('codemie.draft.dismissed', []),
  // The full text of the Outlook messages the reader showed, by message and revision
  // (message-text.js): read once per session from what native keeps.
  messageTexts: {},
  // Automations: the open tab, the Audit Log pages read with `automation_runs` (null until read),
  // the catch-up, the reply skill, the open Thread Inspector and text typed into the hub.
  automations: newAutomationsState(),
  // Settings → Replies → Your voice: the layers native listed (null until read).
  voice: newVoiceState(),
  // Tasks: board or list, filters, the open drawer and quick add (view state only; tasks are native's).
  tasks: newTasksView(localPref('codemie.tasks.view', 'board')),
  // Meetings: the list's filter and search, the selected meeting and tab, the hidden list, the
  // document editor (view state only; meetings are native's). The calendar's "Only meetings with
  // transcripts" and the legend groups turned off.
  meetings: newMeetingsView({ hidden: localJson('codemie.meetings.hidden', null), gapSeen: localJson('codemie.meetings.gapSeen', 0), batchVault: localJson('codemie.meetings.batchVault', ''), recNotesClosed: localJson('codemie.meetings.recNotesClosed', []) }),
  calendarTranscripts: localPref('codemie.calendar.transcripts', 'false') === 'true', calendarLegend: {},
  // Settings › Meetings: the template being edited, refusals by field, the glossary and tags as
  // typed, the rule tester (view state only; settings, templates and rules are native's).
  meetingsSettings: newMeetingsSettingsView(),
  // Today: Customize mode, undo and redo, the open options panel, the gallery search, renaming.
  today: newTodayView(),
  // Plugins: the page open under #/p/<id>/<activity>/<route>, the dashboard open under
  // #/boards/<id>/<dashboard>, the Settings → Plugins path ({id, section}), what is installed,
  // and the text of page widgets their frames drew.
  pluginPage: null, pluginBoard: null, pluginPath: null, installedPlugins: [], pluginsKnown: false, widgetText: {}, todayWidgetUi: {},
};
let pluginHost = null;
// Connect's terminal dock (terminal-dock.js), made with the plugin host.
let terminalDock = null;
/** The meeting the Meetings page shows, as plugins' call slots get it (Echo's call), or null. */
let pluginCall = null;
let lastPluginTheme = '';
let lastMailTheme = '';
const drawnWidgets = new Map();
// Settings → CodeMie: the CLI state behind it, "What CodeMie ran", the guided-setup session
// (`codemie setup` in a headless PTY) and the controller that owns actions, sheet and banners.
const codemieRunLog = createRunLog();
const codemieSetup = createSetupSession({
  // The PTY bridge and xterm load on first use: neither is needed until someone sets up CodeMie.
  startSetup: async opts => {
    const [{ pty }, { Terminal }] = await Promise.all([import('../runner-bridge.js'), import('../vendor/xterm.mjs')]);
    return startSetup(opts, { spawnPty: pty.spawnPty, input: pty.input, kill: pty.kill, Terminal, suspendPtyInput: () => {}, resumePtyInput: () => {} });
  },
  cancelSetup,
  readProfiles: () => invoke('read_codemie_profiles'),
});
const codemieService = createCodemieService({
  invoke: (cmd, args) => invoke(cmd, args),
  listen: (event, fn) => window.__TAURI__.event.listen(event, fn),
  runLog: codemieRunLog,
  platform: /^Win/i.test(navigator.platform || '') ? 'windows' : 'macos',
  setupRunning: () => codemieSetup.running(),
  // What the last launch read, drawn at once while the CLI is asked again.
  cache: prefCache('codemie.cache.v1', localPref, setLocalPref),
});
const codemie = createCodemieController({
  state, service: codemieService, session: codemieSetup, runLog: codemieRunLog,
  render: () => render(), route: (name, tab) => route(name, tab),
  openModal, confirmModal, toast,
  writeText: text => navigator.clipboard.writeText(text),
  localPref, setLocalPref, store, invoke: (cmd, args) => invoke(cmd, args),
  canRender: () => ready && !recovering && !modalOpen(),
  editing: () => editing() && !!document.activeElement?.closest('.ws-settings-content,#cm-sheet-host'),
  claudeReady: () => claudeProfileReady(),
  // Health lists meeting recording's missing permissions while a plugin turns recording on.
  recordingHealth: () => (snap()?.features?.includes('recording') ? state.recording?.status : null),
  // A CodeMie change that alone moves the update items (an agent update found, the CLI version)
  // redraws the bell, Decisions and the Settings dot on any page.
  updatesMoved: () => drawnUpdates !== null && updatesSignature(updatesNow()) !== drawnUpdates,
  redrawUpdates: () => updatesChanged(),
});
codemie.busy = () => codemieSetup.running() || codemieService.busy();
// Settings → Claude detects CodeMie profiles natively (cached for 30 s): a profile added, renamed,
// removed or made active in Settings → CodeMie is detected again at once, so both tabs agree.
let codemieProfilesSeen = null;
codemieService.subscribe(() => {
  const cm = codemieService.state;
  if (!cm.loaded) return;
  const seen = JSON.stringify([cm.profiles.map(p => p.name), cm.config.active]);
  if (codemieProfilesSeen !== null && seen !== codemieProfilesSeen && ready && !recovering) {
    if (aiTabOpen()) loadAi().catch(() => {});
    else readClaude({ now: true, detect: true });
  }
  codemieProfilesSeen = seen;
});

/** A Claude profile that can be used already brings AI tools to this Mac (see the Today setup card). */
function claudeProfileReady() {
  return state.ai.status === 'ready' && Array.isArray(state.ai.profiles) && state.ai.profiles.some(p => p.state === 'ready');
}
let legacyModule;
let ready = false;
// Focus that only moved into a plugin's frame and back never left Connect: refreshing then would
// redraw the page between a click's mousedown and mouseup, and the click would be lost.
let focusInPluginFrame = false;
let deferredNotification;
let calendarScrollKey = '';
let noteTimer;
let searchTimer;
let taskSearchTimer;
let meetingSearchTimer;
let gallerySearchTimer;
let analyticsSearchTimer;
// A card is being dragged on the Tasks board: updates wait until it is dropped.
let taskDrag = false;
// A Today widget is being moved, resized or dragged in, a section's divider or tab is held, or a
// menu edge is: every render waits until its drop has been saved (or refused) and drawn, so what
// was moved by hand is not redrawn under the pointer. Set by holdLayout, which counts the holds.
let layoutDrag = false;
let layoutHolds = 0;
// The mouse button is down: an update redrawn between a click's mousedown and mouseup would
// replace the control under the pointer and lose the click, so it waits for the mouseup.
let pressing = false;
const replyInFlight = new Set();
// Replies on their way: Send closes the review at once, and Microsoft is asked and the reply sent
// in the background. Action id → {sourceId, onSent, note}, until its record says how it went.
const sending = new Map();
const asksSaving = new Set();
const KEEP_FOCUS = new Set(['ai-draft-pick', 'ai-draft-context', 'ai-draft-original', 'summary-toggle', 'automation-kind', 'run-toggle', 'automation-rule-filter', 'automation-pick-playbook', 'select-report', 'dock-tab', 'sidebar-toggle', 'sidebar-fold', 'settings-group', 'settings-groups-all', 'settings-menu-toggle', 'layout-handles', 'analytics-step', 'analytics-step-toggle', 'analytics-session-tab']);
let lastDraftSignature = '';
// Updates that arrived while held (the draft options popover open, a card or widget dragged, the
// mouse button down); shown once that ends.
let heldRender = false;

/** Holds renders while a layout drag is on (`on`) and lets one go (`!on`). Holds are counted
 *  across Today, the page sections and the menu edges, so letting one go doesn't let renders
 *  through under another; when the last is let go, the render held meanwhile runs. */
function holdLayout(on) {
  layoutHolds = Math.max(0, layoutHolds + (on ? 1 : -1));
  layoutDrag = layoutHolds > 0;
  if (!layoutDrag && heldRender && !modalOpen()) render().catch(fail);
}

function localPref(key, fallback) {
  try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; }
}
function localJson(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key)) ?? fallback; } catch { return fallback; }
}
function setLocalPref(key, value) {
  try { localStorage.setItem(key, value); } catch { /* preference only */ }
}
function hiddenCalendars() {
  try { return new Set(JSON.parse(localStorage.getItem('codemie.calendar.hidden') || '[]')); } catch { return new Set(); }
}

const snap = () => store.get().snapshot;
const auth = () => ({ authPending: !!store.get()?.authPending, authError: store.get()?.authError || null });
const current = () => active(snap());
const getRecord = (kind, id) => snap().records.find(r => r.kind === kind && r.id === id);
const modalOpen = () => !!document.querySelector('.ws-modal[open]');
const editing = () => document.activeElement?.matches?.('input:not([type=checkbox]):not([type=radio]),textarea,select');
const fail = err => (err?.code === 'storage_unavailable' ? showRecovery(err) : toast(err?.message || String(err), 'error'));

async function mutate(op, data = {}, workspaceId) {
  const scope = workspaceId ?? [...document.querySelectorAll('.ws-modal[open]')].at(-1)?.dataset.workspaceId;
  try {
    return await store.mutate(op, data, scope);
  } catch (err) {
    // Surfaces through the shared error toast, including from modal submit handlers.
    if (err?.code === 'stale_view') err.message = 'Your inbox or calendar updated while this was open. Review the latest details and try again.';
    throw err;
  } finally {
    if (ready && !modalOpen()) await render();
    flushNotification();
    // A write shown by its preview settles when native answers, before the snapshot after it
    // lands. Draw that one too: a focused field (the drawer's owner, say) holds back the
    // store's own redraw, and what native added (the task's history) would wait for the next.
    store.idle().then(() => { if (ready && !modalOpen()) render(); }).catch(() => {});
  }
}

function applyTheme(theme) {
  window.__cmTheme?.set(theme);
  const resolved = theme === 'system' ? (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light') : theme;
  document.documentElement.classList.remove('light', 'dark');
  document.documentElement.classList.add(resolved);
  if (pluginHost && resolved !== lastPluginTheme) {
    lastPluginTheme = resolved;
    pluginHost.setTheme(resolved);
  }
  const legacyToggle = document.getElementById('theme-toggle-input');
  if (legacyToggle) legacyToggle.checked = resolved === 'dark';
  // Messages' frames take the new theme's colours.
  if (resolved !== lastMailTheme) {
    lastMailTheme = resolved;
    drawMailFrames();
  }
}

// ---------------------------------------------------------------- shell

const shellMarkup = () => {
  const updates = updatesNow();
  // Every render draws the shell: what it drew of the update items, for `updatesMoved`.
  drawnUpdates = updatesSignature(updates);
  const currentPluginNav = state.route === 'plugin' && state.pluginPage
    ? { kind: 'activity', plugin: state.pluginPage.id, id: state.pluginPage.activity }
    : state.route === 'boards' && state.pluginBoard
      ? { kind: 'board', plugin: state.pluginBoard.id, id: state.pluginBoard.dashboard }
      : null;
  return renderShell({
    snapshot: snap(), route: state.route, resolvedDark: document.documentElement.classList.contains('dark'),
    terminals: terminalDock?.state(),
    plugins: {
      activities: pluginHost?.activities() || [],
      boards: pluginBoards(state.installedPlugins),
      current: currentPluginNav,
    },
    settingsDot: codemie.settingsDot() || decisionCount(updates) > 0, updates: decisionCount(updates),
    sidebarCollapsed: sidebarCollapsed(), sidebarFolded: sidebarFolded(),
    meetingsHidden: state.meetings.hidden,
    // Meeting recording, only while a plugin turns it on: the centre control and the mic menu.
    recorder: recordingShown(),
  });
};

/** The top bar's recorder, or null with recording off (the top bar as before); `hint` while the
 *  Record button's one-time hint is still wanted. */
function recordingShown() {
  const v = recorderView({ snapshot: snap(), recording: state.recording });
  return v.kind === 'hidden' ? null : { ...v, hint: !!recordingUi?.hint() };
}

/** The update items (Inbox → Decisions, the bell, the Settings dot), from the update schedule and
 *  the CodeMie state. */
const updatesNow = () => updateItems(state.updates, codemieService.state, Date.now());
// The update items the last render drew (`updatesSignature`); null before the first.
let drawnUpdates = null;

function banners(s) {
  const out = [];
  const conn = connectionState(s, auth());
  if (conn === 'needs_login' && state.route !== 'settings') {
    out.push(`<div class="ws-banner ws-banner-warning">${icon('alert')}<div><strong>Microsoft 365 needs you to sign in again</strong><p>Your calendar, Outlook and Teams come back as soon as you do. Notes and commitments are here meanwhile.</p></div><div class="ws-actions">${button('Sign in again', { action: 'graph-connect', variant: 'primary' })}</div></div>`);
  }
  if (conn === 'other_account') {
    out.push(`<div class="ws-banner">${icon('info')}<div><strong>This workspace belongs to another Microsoft account</strong><p>Its notes and commitments are available. Use it with the signed-in account instead?</p></div><div class="ws-actions">${button('Use current account', { action: 'graph-bind', variant: 'primary' })}</div></div>`);
  }
  // CodeMie: what needs the person (signed out, an agent too old, the gateway stopped). A newer
  // version is an Inbox → Decisions item and a Settings dot instead.
  out.push(codemie.banners(state.route));
  if (!(state.route === 'settings' && state.settingsTab === 'replies')) out.push(voiceBanner(state.voice));
  return out.join('');
}

// ---------------------------------------------------------------- render

// The live lines of a recording meeting stay at their newest line unless the person scrolled up.
const liveBoxes = liveScroll();
const transcripts = transcriptWindows();

function captureScroll() {
  const q = sel => root.querySelector(sel);
  liveBoxes.capture(root);
  transcripts.capture(root);
  return {
    main: q('.ws-main')?.scrollTop || 0,
    grid: q('.ws-tg-scroll')?.scrollTop,
    schedule: q('.ws-schedule-scroll')?.scrollTop,
    list: q('.ws-inbox-items')?.scrollTop || 0,
    reader: q('.ws-read')?.closest('.ws-reader')?.scrollTop || 0,
    readerId: q('.ws-read')?.dataset.messageId,
    nav: q('.ws-settings-sidebar')?.scrollTop || 0,
    menu: q('.ws-main-nav')?.scrollTop || 0,
    panels: q('.ws-settings-panels')?.scrollTop || 0,
    tab: q('.ws-settings-nav [aria-current=page]')?.dataset.tab,
    board: q('.ws-task-board')?.scrollLeft || 0,
    lanes: q('.ws-inbox-head .ws-lanes')?.scrollLeft || 0,
    drawer: q('.ws-task-drawer-body')?.scrollTop || 0,
    drawerId: state.tasks.drawer,
    // The Analytics session drawer and its side panel keep their place while the same session shows.
    anDrawer: q('.ws-an-db')?.scrollTop || 0,
    anSide: q('.ws-an-side')?.scrollTop || 0,
    anSession: q('.ws-an-drawer') ? analyticsUi?.data.session?.id : null,
    // The Thread Inspector keeps its place while the same event shows (a sync re-renders it).
    inspector: q('.ws-drawer-body')?.scrollTop || 0,
    inspectorId: q('.ws-drawer[data-event]')?.dataset.event,
    meetingList: q('.ws-mtg-list-body')?.scrollTop || 0,
    // Meetings: each meeting tab in view scrolls on its own, kept by meeting and tab.
    meetingTabs: Object.fromEntries([...root.querySelectorAll('.ws-mtg-detail[data-panel]')].map(el => [`${el.dataset.meeting}|${el.dataset.panel}`, el.scrollTop])),
    // Today: each tile's body scrolls on its own, kept by the tile's widget id.
    tiles: Object.fromEntries([...root.querySelectorAll('[data-tile] > .ws-tile-body')].map(body => [body.parentElement.dataset.tile, body.scrollTop])),
    // A row of page sections wider than the page scrolls sideways, kept by page; a section's body
    // scrolls on its own, kept by the page and tab it shows (the tab that labels it).
    dockRows: Object.fromEntries([...root.querySelectorAll('.ws-dock[data-page]')].map(row => [row.dataset.page, row.scrollLeft])),
    sections: Object.fromEntries([...root.querySelectorAll('.ws-dock .ws-pane-body')].map(body => [body.getAttribute('aria-labelledby'), body.scrollTop])),
  };
}

function restoreScroll(saved) {
  const q = sel => root.querySelector(sel);
  if (q('.ws-main')) q('.ws-main').scrollTop = saved.main;
  if (q('.ws-main-nav')) q('.ws-main-nav').scrollTop = saved.menu;
  if (q('.ws-task-board')) q('.ws-task-board').scrollLeft = saved.board;
  if (q('.ws-inbox-head .ws-lanes')) q('.ws-inbox-head .ws-lanes').scrollLeft = saved.lanes || 0;
  // These boxes stay on the page when another task, session, message or tab opens in them (render
  // keeps what didn't change): the same one keeps its place, another one starts at the top.
  if (q('.ws-task-drawer-body')) q('.ws-task-drawer-body').scrollTop = saved.drawerId === state.tasks.drawer ? saved.drawer : 0;
  if (saved.inspectorId && q('.ws-drawer[data-event]')?.dataset.event === saved.inspectorId) q('.ws-drawer-body').scrollTop = saved.inspector;
  const sameSession = !!saved.anSession && saved.anSession === analyticsUi?.data.session?.id;
  if (q('.ws-an-db')) q('.ws-an-db').scrollTop = sameSession ? saved.anDrawer : 0;
  if (q('.ws-an-side')) q('.ws-an-side').scrollTop = sameSession ? saved.anSide : 0;
  const grid = q('.ws-tg-scroll');
  if (grid) {
    const key = `${state.calendarMode}|${dayKey(state.calendarDate, undefined)}`;
    if (key !== calendarScrollKey || saved.grid === undefined) {
      calendarScrollKey = key;
      grid.scrollTop = Number(grid.dataset.scrollHour || 8) * HOUR_HEIGHT;
    } else {
      grid.scrollTop = saved.grid;
    }
  }
  const schedule = q('.ws-schedule-scroll');
  if (schedule) schedule.scrollTop = saved.schedule !== undefined ? saved.schedule : Number(schedule.dataset.scrollTo || 0);
  for (const body of root.querySelectorAll('[data-tile] > .ws-tile-body')) {
    const top = saved.tiles[body.parentElement.dataset.tile];
    if (top) body.scrollTop = top;
  }
  if (q('.ws-inbox-items')) q('.ws-inbox-items').scrollTop = saved.list;
  const reader = q('.ws-reader');
  if (reader) reader.scrollTop = saved.readerId && q('.ws-read')?.dataset.messageId === saved.readerId ? saved.reader : 0;
  if (q('.ws-settings-sidebar')) q('.ws-settings-sidebar').scrollTop = saved.nav;
  // Meetings: the list keeps its place; a meeting tab keeps its place unless another meeting opened.
  if (q('.ws-mtg-list-body')) q('.ws-mtg-list-body').scrollTop = saved.meetingList;
  liveBoxes.restore(root);
  for (const el of root.querySelectorAll('.ws-mtg-detail[data-panel]')) {
    const top = saved.meetingTabs[`${el.dataset.meeting}|${el.dataset.panel}`];
    if (top) el.scrollTop = top;
  }
  for (const row of root.querySelectorAll('.ws-dock[data-page]')) {
    const left = saved.dockRows[row.dataset.page];
    if (left) row.scrollLeft = left;
  }
  for (const body of root.querySelectorAll('.ws-dock .ws-pane-body')) {
    const top = saved.sections[body.getAttribute('aria-labelledby')];
    if (top) body.scrollTop = top;
  }
  if (q('.ws-settings-panels')) q('.ws-settings-panels').scrollTop = saved.tab === state.settingsTab ? saved.panels : 0;
  // A long transcript: its chunks near the view drawn, the line that was at the top back there.
  transcripts.settle(root);
}

// Layout preferences of this Mac: locked layouts hide the grips and handles; the handles show on
// hover (the default), always, or only in Customize.
function applyLayoutPrefs(locked) {
  const handles = localPref('codemie.layout.handles', 'hover');
  root.classList.toggle('ws-locked', locked);
  root.classList.toggle('ws-handles-always', handles === 'always');
  root.classList.toggle('ws-handles-customize', handles === 'customize');
  root.classList.toggle('ws-sidebar-collapsed', sidebarCollapsed());
}

// Narrower than 640 px, Today's widgets stack in one column (its CSS asks the page's width): no
// moves or resizes there.
function measureToday() {
  const page = root.querySelector('.ws-today-page');
  state.today.stacked = !!page && page.clientWidth < GRID.stackBelow;
}

/** Says `text` in a polite live region (a widget moved or resized). */
function announce(text) {
  let live = document.getElementById('ws-live');
  if (!live) {
    live = document.createElement('div');
    live.id = 'ws-live';
    live.className = 'ws-sr';
    live.setAttribute('role', 'status');
    live.setAttribute('aria-live', 'polite');
    document.body.append(live);
  }
  live.textContent = '';
  setTimeout(() => { live.textContent = text; }, 30);
}

// The page the last render drew.
let drawnPage = '';
async function render() {
  if (layoutDrag) {
    heldRender = true;
    return;
  }
  if (!store?.get() || recovering) return;
  const note = document.getElementById('today-note');
  const unsavedNote = note && note.value !== note.defaultValue ? { workspaceId: note.dataset.workspaceId, text: note.value } : null;
  const reply = document.getElementById('reply-body');
  const replyKey = reply?.closest('form')?.dataset.key;
  const unsavedReply = reply && reply.value !== reply.defaultValue ? { key: replyKey, text: reply.value } : null;
  // A reply box the user is in (or has typed in) is kept as it is, not recreated: its focus,
  // selection, undo history and IME composition survive the re-render around it.
  const keepReply = reply && (document.activeElement === reply || unsavedReply) ? reply : null;
  const focused = document.activeElement;
  const refocus = focused && focused !== document.body && root.contains(focused) ? controlSelector(focused) : null;
  // A field typed in keeps its caret (and selection) when the render puts focus back on it.
  const caret = refocus && typeof focused.selectionStart === 'number' ? { value: focused.value, range: [focused.selectionStart, focused.selectionEnd, focused.selectionDirection] } : null;
  heldRender = false;
  // A ⋯ menu or a folding section the user opened stays open through an update (a minute tick,
  // a new snapshot, a button clicked inside it).
  // On another page none does: the header's menus are there too.
  const page = JSON.stringify([state.route, state.settingsTab, state.pluginPath, state.pluginPage?.id, state.pluginPage?.activity, state.pluginBoard]);
  const openMenus = page === drawnPage ? [...root.querySelectorAll('details[open][data-menu]')].map(d => d.dataset.menu) : [];
  drawnPage = page;
  const saved = captureScroll();
  const s = snap();
  applyTheme(s.settings.theme);
  const locked = !!todayUi?.locked();
  applyLayoutPrefs(locked);
  // Find a setting starts empty each time Settings opens.
  if (state.route !== 'settings') state.settingsQuery = '';
  const ctx = {
    state, auth: auth(), hidden: hiddenCalendars(), banners: banners(s), plugins: pluginContext(), pluginsKnown: state.pluginsKnown,
    meetingsHidden: state.meetings.hidden,
    today: { ...state.today, locked },
    dock: { layouts: Object.fromEntries(Object.keys(DOCKS).map(page => [page, docks.get(page)])), locked },
    codemie: { panel: codemie.panel, headerActions: codemie.headerActions, tabDots: codemie.tabDots(), signIn: codemie.signIn() },
    // `installing`: how Connect's own install goes while it runs (Decisions shows it in its row).
    updates: { items: updatesNow(), cm: codemieService.state, installing: state.updateBusy ? state.updateStatus : '' },
    menu: { ...settingsMenu(), folded: foldedGroups(), query: state.settingsQuery },
    layout: layoutContext(),
    voice: state.voice,
    codemieCard: codemie.todayCard(),
    knowledgeVaults: meetingsSettingsUi?.knowledgeVaults() || [],
    recordingPlugin: (state.installedPlugins || []).find(p => (p.turnsOn || []).some(f => f.id === 'recording')),
  };
  // Settings › Recording and Health read the setup status once they are shown.
  if (recordingUi?.on() && state.route === 'settings' && ['meetings-recording', 'cm-health'].includes(state.settingsTab)) refreshRecording();
  if (state.route === 'inbox') ensureSelection(s);
  // A Reply all choice belongs to the message it was made for.
  if (state.replyAllChoice && state.replyAllChoice.id !== state.selectedMessage) state.replyAllChoice = null;
  // The hash names the meeting shown, also when the list picked it, and the tab chosen last, one
  // in view (`#/meetings/<id>/<tab>`, `#/automations/<tab>`).
  if (state.route === 'meetings') {
    meetingsUi.ensureSelection();
    meetingsUi.follow();
  }
  if (state.route === 'automations') automationsUi.follow()?.catch(fail);
  if (['meetings', 'automations'].includes(state.route) && location.hash !== routeHash()) history.replaceState(null, '', routeHash());
  if (['inbox', 'today', 'automations'].includes(state.route)) readClaude();
  const pageClass = `ws-page ws-page-${state.route}`;
  const html = state.route === 'today' ? today(s, ctx)
    : state.route === 'calendar' ? calendar(s, ctx)
      : state.route === 'inbox' ? inbox(s, ctx)
        : state.route === 'automations' ? automations(s, ctx)
          : state.route === 'analytics' ? analyticsView(state.analytics, { ...analyticsUi.viewData(), banners: ctx.banners, profileNames: state.ai.profiles })
          : state.route === 'tasks' ? tasksPage(s, ctx)
          : state.route === 'meetings' ? meetings(s, { ...ctx, reads: meetingsUi.data, glossary: meetingsUi.glossary(), knowledge: meetingsUi.knowledge(), callSlots: pluginHost?.callSlots() || [], liveFrom: id => liveBoxes.fromOf(id) })
          : state.route === 'plugin' ? pluginPageHtml()
            : state.route === 'boards' ? pluginBoardHtml(s)
              : settings(s, ctx);
  // The new shell and page are parsed off the page, then drawn over it: a reply box the person is
  // in is kept with everything else around it drawn anew; otherwise only what changed is replaced,
  // so a background redraw doesn't make the menu or the page blink under the pointer.
  const next = document.createElement('div');
  next.innerHTML = shellMarkup();
  Object.assign(next.querySelector('#workspace-page'), { className: pageClass, innerHTML: html });
  root.dataset.route = state.route;
  if (!(keepReply && state.route === 'inbox' && renderAround(root, next, keepReply))) morphChildren(root, next);
  if (unsavedNote?.workspaceId === current().id) {
    const fresh = document.getElementById('today-note');
    if (fresh) fresh.value = unsavedNote.text;
  }
  const freshReply = document.getElementById('reply-body');
  if (freshReply !== keepReply && unsavedReply && freshReply?.closest('form')?.dataset.key === unsavedReply.key) freshReply.value = unsavedReply.text;
  syncReplyBox(freshReply);
  // Messages' own HTML is written into its frames now that they are in the page, before the
  // scroll is put back, so each frame has its height first.
  if (state.route === 'inbox' && drawMailFrames()) queueMicrotask(() => render().catch(fail));
  for (const menu of openMenus) root.querySelector(`details[data-menu="${CSS.escape(menu)}"]`)?.setAttribute('open', '');
  if (state.route === 'inbox') rememberDraftBaseline(s);
  // So has a plugin's card: without it the page is too short for where it was scrolled to.
  pluginHost?.place();
  restoreScroll(saved);
  measureToday();
  // A background update keeps keyboard focus on the same control, and only on that one: when
  // the control is gone or no longer told apart from a sibling, focus is left alone.
  if (refocus && !root.contains(document.activeElement)) {
    const again = soleMatch(root, refocus);
    again?.focus({ preventScroll: true });
    if (again && caret && again.value === caret.value) {
      try { again.setSelectionRange(...caret.range); } catch { /* a field without a caret (number) */ }
    }
  }
  placeDraftPopover();
  syncLaneEdges(true);
  // Plugins' call slots follow the meeting the Meetings page shows (Echo's call page), told when
  // it changes.
  const call = state.route === 'meetings' ? shownCall(s, ctx) : null;
  if (JSON.stringify(call) !== JSON.stringify(pluginCall)) {
    pluginCall = call;
    pluginHost?.setCall(call);
  }
  showPluginView();
  if (state.route === 'today') drawPageWidgets(s);
  if (state.route === 'boards') boardUi.drawPageWidgets();
  if (state.route === 'analytics') drawAnalyticsCharts();
  if (state.route === 'meetings') {
    showFocusLine();
    meetingsUi.load().catch(fail);
  }
  if (state.route === 'settings' && state.settingsTab.startsWith('meetings-')) meetingsSettingsUi.load().catch(fail);
  // The reader's Outlook messages come with their preview; their full text follows. The tab's
  // first rows read ahead, so a message opened from them shows whole at once.
  const reading = inboxMessage(s);
  if (reading && store) messageTexts.want(readerThread(s, reading), { first: true });
  if (state.route === 'inbox' && store) messageTexts.want(filteredMessages(s, state).filter(m => m.data.lane === state.lane).slice(0, READ_AHEAD));
  lastDraftSignature = draftSignature(s);
  renderSheet();
  // A rail tooltip stays while the icon it names is still on the page.
  if (!tipFor?.isConnected) hideTip();
}

/** A transcript line a task quote or a note's time opened: scrolled to and highlighted a moment. */
let focusLineTimer = null;
function showFocusLine() {
  const line = state.meetings.focusLine;
  if (line === null || line === undefined || state.meetings.tab !== 'transcript') return;
  // In a long transcript the line may wait in a chunk not drawn yet.
  transcripts.reveal(root, `meeting-line-${line}`);
  const el = document.getElementById(`meeting-line-${line}`);
  if (!el) return;
  el.scrollIntoView({ block: 'center' });
  clearTimeout(focusLineTimer);
  focusLineTimer = setTimeout(() => {
    if (state.meetings.focusLine === line) state.meetings.focusLine = null;
    transcripts.unmark(root, `meeting-line-${line}`, 'ws-mtg-focus');
  }, 2600);
}

// The CodeMie setup sheet lives outside #workspace-app so a page re-render never replays its
// fade-in or loses what is typed in it: the element is created when the sheet opens, only its
// content is replaced while it stays open, and it is removed when it closes.
function renderSheet() {
  let host = document.getElementById('cm-sheet-host');
  const html = codemie.sheet() || recordingSheet();
  // Plugin frames lie in their own layer over the page: the sheet keeps them out of reach too.
  const pluginLayer = document.querySelector('.ws-plugin-layer');
  if (!html) {
    host?.querySelector('.cm-sheet')?.remove();
    root.inert = false;
    if (pluginLayer) pluginLayer.inert = false;
    coverPlugins();
    return;
  }
  if (!host) {
    host = document.createElement('div');
    host.id = 'cm-sheet-host';
    document.body.append(host);
  }
  let sheetEl = host.querySelector('.cm-sheet');
  const opening = !sheetEl;
  if (opening) {
    sheetEl = document.createElement('div');
    sheetEl.className = 'cm-sheet';
    host.append(sheetEl);
  }
  // A dialog: the page behind takes no focus, clicks or keys while it is open.
  root.inert = true;
  if (pluginLayer) pluginLayer.inert = true;
  const body = sheetEl.querySelector('.cm-stage-body');
  const scroll = body?.scrollTop || 0;
  const stepKey = sheetEl.querySelector('[data-step-key]')?.dataset.stepKey;
  const refocus = document.activeElement && sheetEl.contains(document.activeElement) ? controlSelector(document.activeElement) : null;
  sheetEl.innerHTML = html;
  const nextBody = sheetEl.querySelector('.cm-stage-body');
  if (nextBody && sheetEl.querySelector('[data-step-key]')?.dataset.stepKey === stepKey) nextBody.scrollTop = scroll;
  if (refocus) soleMatch(sheetEl, refocus)?.focus({ preventScroll: true });
  // Opening (or a focus left behind on a control that is gone): the panel takes focus.
  if (opening || !sheetEl.contains(document.activeElement)) sheetEl.querySelector('.cm-sheet-panel')?.focus({ preventScroll: true });
  coverPlugins();
}

const sheetOpen = () => !!document.querySelector('#cm-sheet-host .cm-sheet');

/** Tells the plugin frames which dialog has the keyboard: the one on top, else the sheet. */
function coverPlugins() {
  pluginHost?.cover([...document.querySelectorAll('.ws-modal[open]')].at(-1) || document.querySelector('#cm-sheet-host .cm-sheet'));
}

/** Set up recording, drawn in the CodeMie sheet's frame while it is open. */
function recordingSheet() {
  const sh = state.recording?.setup;
  return sh?.open && snap()?.features?.includes('recording') ? setupSheet(sh, state.recording.status, snap(), state.recording.error) : '';
}

/** Reads the recording setup status again (at most every 5 s) and redraws when it was read. */
function refreshRecording() {
  recordingUi?.refresh().then(read => { if (read && ready && !modalOpen()) render().catch(fail); }).catch(() => {});
}

/** A download's bytes, in place: the Settings row and the setup sheet's. */
function patchRecordingProgress(models) {
  for (const m of models) {
    const p = modelProgress(m);
    for (const el of document.querySelectorAll(`[data-model-bar="${CSS.escape(m.id)}"]`)) el.style.width = `${p.pct}%`;
    for (const el of document.querySelectorAll(`[data-model-pct="${CSS.escape(m.id)}"]`)) el.textContent = `${p.pct}%`;
    for (const el of document.querySelectorAll(`[data-model-bytes="${CSS.escape(m.id)}"]`)) el.textContent = progressText(m);
  }
  return true;
}

// ⌃` shows or hides the terminal (VS Code's key), from anywhere in the window.
document.addEventListener('keydown', ev => {
  if (!ev.ctrlKey || ev.metaKey || ev.altKey || (ev.code !== 'Backquote' && ev.key !== '`') || modalOpen()) return;
  if (!terminalDock?.state().count) return;
  ev.preventDefault();
  terminalDock.toggle();
});

if (IS_WINDOWS) quietBrowser(window, { find: true });

// A click anywhere outside an open CodeMie ⋯ menu closes it.
document.addEventListener('click', ev => {
  for (const menu of document.querySelectorAll('details.cm-menu[open]')) if (!menu.contains(ev.target)) menu.removeAttribute('open');
}, true);

// The setup sheet: Escape closes it (as its close button does), unless a dialog is open over it.
document.addEventListener('keydown', ev => {
  if (ev.key !== 'Escape' || !sheetOpen() || modalOpen()) return;
  ev.preventDefault();
  ev.stopPropagation();
  codemie.handle('cm-sheet-close', { dataset: {} }).catch(fail);
});

function ensureSelection(s) {
  if (state.lane === 'decisions') return;
  const items = collapseChats(filteredMessages(s, state).filter(m => m.data.lane === state.lane)).items;
  // Follow the conversation when a chat's newest message changes under the selection.
  const pick = items.find(m => m.id === state.selectedMessage) || items.find(m => messageKey(m) === state.selectedKey) || items[0];
  state.selectedMessage = pick?.id || null;
  state.selectedKey = pick ? messageKey(pick) : null;
}

// ---------------------------------------------------------------- navigation

async function savePendingNote() {
  clearTimeout(noteTimer);
  const el = document.getElementById('today-note');
  if (!el || el.value === el.defaultValue) return;
  await saveNote(el);
}

async function saveNote(el) {
  const wid = el.dataset.workspaceId;
  const id = el.dataset.recordId;
  const text = el.value;
  const label = document.getElementById('note-state');
  if (label) label.textContent = 'Saving…';
  try {
    if (!text.trim()) {
      if (id) await store.mutate('local_delete', { kind: 'note', id }, wid);
      el.dataset.recordId = '';
    } else {
      const result = await store.mutate('local_save', { kind: 'note', id: id || undefined, text }, wid);
      if (result?.id) el.dataset.recordId = result.id;
    }
    el.defaultValue = text;
    if (label) label.textContent = 'Saved just now';
  } catch (err) {
    if (label) label.textContent = 'Not saved';
    fail(err);
  }
}

async function route(name, tab, pluginPath = null) {
  await savePendingNote();
  state.meetings.rowMenu = null;
  // The Thread Inspector belongs to the Automations page: leaving it closes the drawer.
  if (name !== 'automations') state.automations.inspector = null;
  state.route = ROUTES.includes(name) ? name : 'today';
  // Tasks opens on the board; the Archive is a step inside the page.
  if (state.route === 'tasks') state.tasks.archive = false;
  if (tab && state.route === 'settings') state.settingsTab = settingsTabFor(tab);
  const onPluginsTab = state.route === 'settings' && state.settingsTab === 'plugins';
  state.pluginPath = onPluginsTab ? pluginPath : null;
  state.pluginPage = null;
  state.pluginBoard = null;
  if (onPluginsTab && !pluginPath) pluginsUi.ui.offer = null;
  if (state.pluginPath) {
    const { id, section } = state.pluginPath;
    history.replaceState(null, '', `#/settings/plugins/${encodeURIComponent(id)}${section ? `/${encodeURIComponent(section)}` : ''}`);
    await render();
    if (!section) pluginsUi.load().catch(fail);
    return;
  }
  if (tab && state.route === 'automations') showAutomationsTab(tab);
  if (state.route === 'meetings') meetingsUi.ensureSelection();
  history.replaceState(null, '', routeHash());
  await render();
  if (state.route === 'settings') codemie.onPageShown();
  const heading = root.querySelector('h1');
  heading?.setAttribute('tabindex', '-1');
  heading?.focus({ preventScroll: true });
  if (state.route === 'calendar') await ensureCalendarWindow();
  if (state.route === 'settings' && state.settingsTab === 'ai') loadAi().catch(fail);
  if (repliesTabOpen()) voiceUi.open().catch(fail);
  if (generalTabOpen()) loadStorage().catch(fail);
  if (runLogOpen()) automationsUi.loadRuns().catch(fail);
  if (onPluginsTab) pluginsUi.load().catch(fail);
  if (state.route === 'analytics') analyticsUi.open().catch(fail);
}

/** The hash of the page open now: `#/route/tab`, `#/meetings/<id>/<tab>` for a meeting. */
function routeHash() {
  if (state.route === 'meetings') return meetingHash(state.meetings.selected, state.meetings.tab);
  return `#/${state.route}${state.route === 'settings' ? `/${state.settingsTab}` : state.route === 'automations' && state.automations.tab !== 'catchup' ? `/${state.automations.tab}` : ''}`;
}

// ---------------------------------------------------------------- plugins

const PLUGIN_ID = /^[a-z][a-z0-9-]{1,40}$/;
const PLUGIN_ITEM = /^[a-z0-9][a-z0-9_.-]{0,63}$/i;
const ECHO_SETTINGS_SECTION = /^([a-z][a-z0-9-]{0,40}):([a-z0-9][a-z0-9_.-]{0,63})$/;

/** Opens a plugin's page: `#/p/<id>/<activity>[/<route>]`. */
async function routePlugin(id, activity, rest = '') {
  if (!PLUGIN_ID.test(id) || !PLUGIN_ITEM.test(activity)) return route('today');
  await savePendingNote();
  state.route = 'plugin';
  state.pluginPage = { id, activity, route: rest };
  state.pluginBoard = null;
  state.pluginPath = null;
  history.replaceState(null, '', `#/p/${id}/${activity}${rest ? `/${rest}` : ''}`);
  await render();
}

/** Opens a plugin's dashboard: `#/boards/<id>/<dashboard>`. */
async function routeBoard(id, dashboardId) {
  if (!PLUGIN_ID.test(id) || !PLUGIN_ITEM.test(dashboardId)) return route('today');
  await savePendingNote();
  state.route = 'boards';
  state.pluginBoard = { id, dashboard: dashboardId };
  state.pluginPage = null;
  state.pluginPath = null;
  history.replaceState(null, '', `#/boards/${id}/${dashboardId}`);
  await boardUi.open(id, dashboardId);
}

/** Opens a Connect hash: one of the app's routes, Settings → Plugins or a plugin's section, a
 *  plugin's dashboard, or a plugin's page. Anything else opens Today. */
function goHash(hash) {
  const [head, a, b, ...rest] = String(hash || '').replace(/^#\/?/, '').split('/');
  if (head === 'p') return routePlugin(a || '', b || '', rest.join('/'));
  if (head === 'boards') return routeBoard(a || '', b || '');
  if (head === 'settings' && a === 'plugins') {
    const id = b && PLUGIN_ID.test(decodeURIComponent(b)) ? decodeURIComponent(b) : null;
    const section = id && rest[0] && PLUGIN_ITEM.test(decodeURIComponent(rest[0])) ? decodeURIComponent(rest[0]) : null;
    return route('settings', 'plugins', id ? { id, section } : null);
  }
  if (head === 'settings') {
    const m = ECHO_SETTINGS_SECTION.exec(a || '');
    if (m) return route('settings', 'plugins', { id: m[1], section: m[2] });
    return route('settings', a);
  }
  if (head === 'meetings') {
    const target = parseHash(`#/${[head, a, b].filter(x => x !== undefined).join('/')}`);
    if (target.meetingId) return meetingsUi.open(target.meetingId, target.tab);
  }
  return route(ROUTES.includes(head) ? head : 'today', a);
}

const pluginsUi = createPluginsController({
  request: (op, data) => invoke('plugins_request', data === undefined ? { op } : { op, data }),
  render: () => { if (ready && !modalOpen()) render().catch(fail); },
  openModal,
  toast,
  installedChanged: list => {
    state.installedPlugins = list;
    state.pluginsKnown = true;
    pluginHost?.sync(list);
    meetingsUi?.forgetKnowledge();
    meetingsSettingsUi?.forgetKnowledge();
    if (state.route === 'boards' && state.pluginBoard) {
      boardUi.open(state.pluginBoard.id, state.pluginBoard.dashboard).catch(fail);
    }
  },
  navigate: path => route('settings', 'plugins', path),
  settingSaved: (id, key) => pluginHost?.settingSaved(id, key),
  setUpFeature: feature => { if (feature === 'recording') recordingUi?.setUp().catch(fail); },
  // Meeting Recorder removed: the next install sets recording up again, and the speech models
  // go when the person ticked it.
  featureRemoved: async (feature, { removeModels }) => {
    if (feature === 'recording') await recordingUi?.featureRemoved({ removeModels });
  },
  speechModelsSize: () => recordingUi?.modelsSize() || '',
});

const boardUi = createPluginBoardController({
  getInstalled: () => state.installedPlugins,
  getThreadProfiles: () => pluginHost?.threadProfiles() || [],
  request: (op, data) => invoke('plugins_request', data === undefined ? { op } : { op, data }),
  callPlugin: (id, command, args) => invoke('plugin_call', { id, command, args }),
  drawWidget: async (id, widget, data, size) => {
    if (!pluginHost) return undefined;
    const html = await pluginHost.draw(id, widget, data, size || 'M');
    return textOfHtml(html, text => new DOMParser().parseFromString(text, 'text/html'));
  },
  canDrawWidget: (id, widget) => !!pluginHost?.status(id)?.widgets?.includes(widget),
  render: () => { if (ready && !modalOpen()) return render(); return undefined; },
  openModal,
  toast,
});

/** Renders the currently open `#/boards/<id>/<dashboard>` page. */
function pluginBoardHtml(s) {
  const b = state.pluginBoard || { id: '', dashboard: '' };
  return renderPluginBoard({
    installed: state.installedPlugins,
    pluginsKnown: state.pluginsKnown,
    pluginId: b.id,
    dashboardId: b.dashboard,
    scopes: boardUi.state.scopes,
    activeScope: boardUi.state.activeScope,
    answers: boardUi.state.answers,
    loading: boardUi.state.loading,
    refreshing: boardUi.state.refreshing,
    error: boardUi.state.error,
    paramOverrides: boardUi.state.paramOverrides,
    widgetUi: boardUi.state.widgetUi,
    scopePanelOpen: boardUi.state.scopePanelOpen,
    profilePluginId: boardUi.state.profilePluginId,
    threadProfiles: pluginHost?.threadProfiles() || [],
    drawn: { ...state.widgetText, ...boardUi.state.drawn },
    zone: s?.settings?.timeZone,
  });
}

/** What the views need of the plugins: Settings' tab state and Today's widget catalog. */
function pluginContext() {
  return {
    ui: pluginsUi.ui,
    path: state.pluginPath,
    status: id => pluginHost?.status(id) || null,
    sections: pluginHost?.sections() || [],
    catalog: pluginWidgetCatalog(state.installedPlugins),
    drawn: state.widgetText,
    widgetUi: state.todayWidgetUi,
    routeOf: internalRoute,
  };
}

/** A plugin's page: the slot its frame is laid over, or why there is none. */
function pluginPageHtml() {
  const p = state.pluginPage;
  // Until Connect knows what is installed (just after start), the page is on its way.
  if (!state.pluginsKnown) return '<div class="ws-loading" role="status"><span class="ws-spinner"></span>Opening the plugin…</div>';
  const status = pluginHost?.status(p.id);
  const page = (pluginHost?.activities() || []).find(a => a.plugin === p.id && a.id === p.activity);
  if (page || (status && status.loaded && !status.ready && !status.error)) return `<div class="ws-plugin-page" data-plugin-slot="${e(p.id)}"></div>`;
  const why = !status ? 'Its plugin is off or not installed.' : status.error ? `Its plugin ${status.stopped ? 'isn’t running' : 'didn’t start'}: ${status.error}` : 'Its plugin doesn’t have this page any more.';
  return `<div class="ws-plugin-missing"><div class="ws-empty"><span class="ws-empty-icon">${icon('puzzle')}</span><strong>This page isn’t available</strong><p>${e(why)}</p><div class="ws-actions">${button('Settings → Plugins', { action: 'settings-tab', variant: 'primary', attrs: { 'data-tab': 'plugins' } })}</div></div></div>`;
}

/** Shows the plugin frame the current route needs (a page, a section, a card, a scope profile), or none. */
function showPluginView() {
  if (!pluginHost) return;
  const path = state.pluginPath;
  const p = state.pluginPage;
  const onPluginsTab = state.route === 'settings' && state.settingsTab === 'plugins';
  const profileTarget = state.route === 'boards' ? boardUi.activeThreadProfileTarget(pluginHost.threadProfiles()) : null;
  if (state.route === 'plugin' && p) pluginHost.show({ id: p.id, view: 'activity', activity: p.activity, route: p.route });
  else if (profileTarget) pluginHost.show(profileTarget);
  else if (onPluginsTab && path?.section) pluginHost.show({ id: path.id, view: 'section', section: path.section });
  else if (onPluginsTab && path?.id && pluginHost.status(path.id)?.card) pluginHost.show({ id: path.id, view: 'card' });
  else pluginHost.show(null);
}

/** Today's `page` widgets are drawn by their plugin's frame; their text is shown. */
function drawPageWidgets(s) {
  if (!pluginHost) return;
  for (const id of current().layout) {
    const at = parseLayoutId(id);
    const r = at && s.records.find(x => x.kind === 'plugin_widget' && x.id === `${at.plugin}:${at.widget}`);
    if (!r || r.data?.kind !== 'page') continue;
    // Drawn again when its data changes or its frame becomes able to draw it, never in a loop.
    const able = !!pluginHost.status(at.plugin)?.widgets?.includes(at.widget);
    const key = `${r.revision}:${able}`;
    if (drawnWidgets.get(id) === key) continue;
    drawnWidgets.set(id, key);
    const before = state.widgetText[id];
    pluginHost.draw(at.plugin, at.widget, r.data.data, 'M').then(html => {
      state.widgetText[id] = textOfHtml(html, text => new DOMParser().parseFromString(text, 'text/html'));
    }, err => {
      state.widgetText[id] = err.message;
    }).then(() => {
      if (state.widgetText[id] !== before && state.route === 'today' && !modalOpen() && !editing()) render().catch(fail);
    });
  }
}

let pluginRenderTimer = null;
/** A plugin's frame changed what it adds (a page, a section, a badge): drawn again soon. */
function pluginsChanged() {
  clearTimeout(pluginRenderTimer);
  pluginRenderTimer = setTimeout(() => {
    if (ready && !modalOpen() && !editing()) render().catch(fail);
  }, 60);
}

/** A plugin's page asked to open a link (ruling R41). The frame could forge the click, so Connect
 *  asks in its own dialog with the whole address as text; only Open there opens it, natively
 *  checked again. One at a time: a link asked for while a dialog is open is dropped. */
function confirmPluginLink(url, name, id) {
  if (modalOpen() || recovering) return;
  const where = url.startsWith('obsidian:') ? 'It opens in Obsidian.' : 'It opens in your browser.';
  openModal({
    title: 'Open this link?', size: 'sm', submit: 'Open', initialFocus: 'cancel', guard: true,
    body: `<p class="ws-modal-text">${e(name)} wants to open this address. ${where}</p>
      <p class="ws-link-confirm"><code class="ws-storage-path">${e(url)}</code></p>`,
    onSubmit: () => invoke('plugins_request', { op: 'open_link', data: { id, url } }),
  });
}

/** Closing a tab whose program still runs ends it: Connect asks first. Resolves to the answer. */
function confirmTerminalStop(info) {
  return new Promise(resolve => {
    let answered = false;
    openModal({
      title: `Stop ${info.program}?`, size: 'sm', submit: 'Stop and close', variant: 'danger', initialFocus: 'cancel',
      body: `<p class="ws-modal-text">${e(info.program)} is still running in ${e(info.title)}. Closing the tab stops it${info.resumable ? '; its conversation stays in Claude Code’s history' : ''}.</p>`,
      onSubmit: () => { answered = true; resolve(true); },
      onClose: () => { if (!answered) resolve(false); },
    });
  });
}

/** The dock showed, hid, resized or changed its tabs: the plugin frames follow the page, and the
 *  topbar's Terminal button says how many sessions run (the shell is drawn again only when the
 *  button comes or goes). */
let terminalHadTabs = false;
function terminalLayout() {
  pluginHost?.placeSoon();
  const t = terminalDock?.state();
  if (!t) return;
  const has = t.count > 0;
  if (has !== terminalHadTabs) {
    terminalHadTabs = has;
    if (ready) render().catch(fail);
    return;
  }
  const btn = root.querySelector('.ws-term-toggle');
  if (btn) btn.outerHTML = terminalButton(t);
}

/** A plugin's page asks to add a skill to the user's own Claude Code (or take out one it added):
 *  Connect asks first, showing the skill's name, description and place. Resolves to the answer,
 *  or to null while another dialog is open: nobody is asked then, as for a link. */
function confirmPluginSkill({ op, plugin, name, description = '', path = '', replaces = false }) {
  return new Promise(resolve => {
    if (modalOpen()) return resolve(null);
    if (recovering) return resolve(false);
    let answered = false;
    const done = yes => { if (!answered) { answered = true; resolve(yes); } };
    const adding = op === 'install';
    openModal({
      title: adding ? `Add /${name} to Claude Code?` : `Remove /${name} from Claude Code?`,
      size: 'sm', submit: adding ? (replaces ? 'Update skill' : 'Add skill') : 'Remove skill', variant: adding ? 'primary' : 'danger',
      initialFocus: 'cancel', guard: true,
      body: `<p class="ws-modal-text">${e(plugin)} ${adding ? 'wants to add a skill to your own Claude Code, for every session.' : 'wants to take out the skill it added to your Claude Code.'}</p>
        ${description ? `<p class="ws-modal-text"><strong>/${e(name)}</strong>: ${e(description)}</p>` : ''}
        <p class="ws-link-confirm"><code class="ws-storage-path">${e(path)}</code></p>`,
      onSubmit: () => done(true),
      onClose: () => done(false),
    });
  });
}

/** A plugin asks for the address of one web page to read (`http.askAddress`): Connect's own box,
 *  never the plugin's page. The answer goes to Rust, which lets that one read through: none while
 *  another dialog is open. */
function askPluginAddress({ ask, plugin }) {
  let answered = false;
  const answer = url => {
    if (answered) return;
    answered = true;
    invoke('plugins_request', { op: 'address_answer', data: { ask, url } }).catch(() => {});
  };
  if (modalOpen() || recovering) return answer(null);
  openModal({
    title: 'Read a web page', size: 'sm', submit: 'Read it', guard: true,
    body: `<p class="ws-modal-text">${e(plugin)} asks for the address of a web page to fetch once. Type or paste it:</p>
      <label class="ws-field"><span class="ws-field-label">Address</span><input class="ws-input" name="url" type="url" required maxlength="2000" autocomplete="off" spellcheck="false" placeholder="https://"></label>`,
    onSubmit: form => {
      const url = String(form.get('url') || '').trim();
      if (!/^https?:\/\/[^\s@]+$/i.test(url)) throw new Error('Type an address that starts with https:// or http://.');
      answer(url);
    },
    onClose: () => answer(null),
  });
}

async function pluginAction(action, el) {
  const id = el.dataset.pluginId;
  switch (action) {
    case 'plugin-page': return routePlugin(id, el.dataset.activity);
    case 'plugin-board': return routeBoard(id, el.dataset.dashboard);
    case 'plugin-open-link': {
      const url = openableUrl(el.dataset.url || '');
      if (!url) {
        toast('Connect opens only https:// and obsidian:// links.', 'warning');
        return undefined;
      }
      const name = (state.installedPlugins || []).find(p => p.id === id)?.name || id || 'Plugin';
      confirmPluginLink(url, name, id);
      return undefined;
    }
    case 'plugin-go': return goHash(el.dataset.go);
    case 'plugin-palette': return pluginHost?.runPalette(id, Number(el.dataset.index));
    case 'plugin-call-menu':
      // The ⋯ menu closes as the plugin's item runs in its page.
      el.closest('details.ws-menu')?.removeAttribute('open');
      return pluginHost?.runSlot(id, Number(el.dataset.index));
    case 'plugin-copy': {
      const text = heldText(snap(), el.dataset.id);
      if (text === null) return;
      await navigator.clipboard.writeText(text);
      return toast('Copied. Paste it where you want to send it.', 'success');
    }
    case 'plugin-command': {
      let args = null;
      try { args = JSON.parse(el.dataset.args || 'null'); } catch { /* none */ }
      await invoke('plugin_call', { id, command: el.dataset.command, args });
      toast('Done.', 'success');
      if (state.route === 'boards') await boardUi.reload();
      return store.refresh();
    }
    default:
      if (await pluginsUi.handle(action, el)) return;
      throw new Error('This action is not available. Refresh the view and try again.');
  }
}

// ---------------------------------------------------------------- Claude (AI)

let aiLoads = 0;
const repliesTabOpen = () => state.route === 'settings' && state.settingsTab === 'replies';
const voiceUi = store && createVoiceController({
  state: state.voice,
  query: (op, data) => store.query(op, data),
  mutate: (op, data) => store.mutate(op, data),
  render: async () => { if (!modalOpen()) await render(); },
});
const aiTabOpen = () => state.route === 'settings' && state.settingsTab === 'ai';

/** Detects the Claude profiles and reads this month's usage; the page shows a spinner on first load. */
async function loadAi() {
  const load = ++aiLoads;
  if (state.ai.status !== 'ready') state.ai.status = 'loading';
  if (aiTabOpen() && !modalOpen()) await render();
  try {
    const [status, usage] = await Promise.all([store.query('ai_status', { refresh: true }), store.query('ai_usage', {}).catch(() => null)]);
    if (load !== aiLoads) return;
    Object.assign(state.ai, { status: 'ready', profiles: status.profiles, settings: status.settings, usage, error: '' });
  } catch (err) {
    if (load !== aiLoads) return;
    Object.assign(state.ai, { status: 'error', error: err?.message || String(err) });
  }
  if (aiTabOpen() && !modalOpen()) await render();
}

async function saveAiSettings(next) {
  try {
    const result = await store.mutate('ai_settings_save', next);
    state.ai.settings = result.settings;
  } catch (err) {
    loadAi().catch(() => {});
    throw err;
  }
  if (!modalOpen()) await render();
}

async function testAiProfile(profileId) {
  state.ai.tests[profileId] = { busy: true };
  await render();
  try {
    const model = state.ai.testModels[profileId] || undefined;
    state.ai.tests[profileId] = await store.query('ai_test', { profileId, model });
    state.ai.usage = await store.query('ai_usage', {}).catch(() => state.ai.usage);
  } catch (err) {
    state.ai.tests[profileId] = { ok: false, message: err?.message || String(err) };
  }
  await render();
}

/**
 * Asks the owner which Claude writes for them (first use). Resolves to the chosen profile id,
 * or null when they cancel or nothing is ready. Call it when an AI op fails with `needs_choice`.
 */
let choiceInFlight = null;
export function ensureClaudeChoice() {
  if (!store) return Promise.resolve(null);
  choiceInFlight ||= askClaudeChoice().finally(() => { choiceInFlight = null; });
  return choiceInFlight;
}

async function askClaudeChoice() {
  let status;
  try {
    status = await store.query('ai_status', { refresh: true });
  } catch (err) {
    fail(err);
    return null;
  }
  Object.assign(state.ai, { status: 'ready', profiles: status.profiles, settings: status.settings });
  // A CodeMie profile Settings → CodeMie found signed out is not offered as ready.
  const offered = withCodemieSignIn(status.profiles, codemie.signIn());
  const anyReady = offered.some(p => p.state === 'ready');
  return new Promise(resolve => {
    let chosen = null;
    openModal({
      title: CHOOSER_TITLE, subtitle: anyReady ? 'Connect asks once. You can change it in Settings → Claude.' : '',
      body: chooserBody(offered), submit: anyReady ? 'Choose' : null, cancel: anyReady ? 'Cancel' : 'Close', size: 'md',
      onSubmit: async (_form, dialog) => {
        const id = dialog.dataset.choice;
        if (!id) throw new Error('Select a Claude to continue.');
        await saveAiSettings(nextAiSettings(state.ai.settings, state.ai.profiles, { field: 'default', value: id }));
        chosen = id;
      },
      onClose: () => resolve(chosen),
    });
  });
}

/** Runs an AI operation; when no Claude is chosen yet, asks once and retries. */
export async function withClaudeChoice(run) {
  try {
    return await run();
  } catch (err) {
    if (err?.code !== 'needs_choice' && err?.class !== 'needs_choice') throw err;
    if (!(await ensureClaudeChoice())) throw err;
    return run();
  }
}

let claudeRead = null;
let claudeReadAt = 0;
let claudeDetectAt = 0;
// Set by "Copy sign-in steps": the next time Connect gets focus it detects Claude again.
let claudeRecheck = false;

/**
 * Reads which Claude profiles are ready, so Inbox and Today offer drafts or "Set up Claude"
 * (when and whether to detect again: `claudeCheck`). True when it re-runs detection.
 */
function readClaude({ now = false, detect = false } = {}) {
  if (!store || claudeRead || state.ai.status === 'loading') return false;
  const nowMs = Date.now();
  const plan = claudeCheck({ status: state.ai.status, noneReady: state.ai.status === 'ready' && !claudeAvailable(state.ai), now, detect, nowMs, readAt: claudeReadAt, detectAt: claudeDetectAt });
  if (!plan.read) return false;
  claudeReadAt = nowMs;
  if (plan.detect) claudeDetectAt = nowMs;
  claudeRead = store.query('ai_status', { refresh: plan.detect }).then(status => {
    if (state.ai.status === 'loading') return;
    const changed = JSON.stringify([state.ai.profiles, state.ai.settings]) !== JSON.stringify([status.profiles, status.settings]);
    Object.assign(state.ai, { status: 'ready', profiles: status.profiles, settings: status.settings });
    if (changed && ['inbox', 'today', 'automations'].includes(state.route) && !modalOpen() && !editing() && !state.draftPopover) render();
  }).catch(() => { /* drafts stay offered; Settings → Claude explains problems */ }).finally(() => { claudeRead = null; });
  return plan.detect;
}

/**
 * Re-renders `container` to match `next` (a detached copy of what it should hold) around the
 * live `keep` element (the reply box): every node on the way down to it takes the new
 * attributes and every node beside it is replaced, so the list, the thread and the running,
 * confirm and provenance rows update while the box itself is never recreated. False (and
 * nothing changed) when `next` has no reply box for the same conversation.
 */
function renderAround(container, next, keep) {
  const twin = next.querySelector('#reply-body');
  if (!twin || !container.contains(keep) || twin.closest('form')?.dataset.key !== keep.closest('form')?.dataset.key) return false;
  const pathNew = [];
  for (let n = twin; n !== next; n = n.parentNode) pathNew.unshift(n);
  const pathLive = [];
  for (let n = keep; n !== container; n = n.parentNode) pathLive.unshift(n);
  if (pathNew.length !== pathLive.length || pathNew.some((n, i) => n.tagName !== pathLive[i].tagName)) return false;
  let live = container;
  let fresh = next;
  pathNew.forEach((freshChild, i) => {
    const liveChild = pathLive[i];
    for (const c of [...live.childNodes]) if (c !== liveChild) c.remove();
    let before = true;
    for (const c of [...fresh.childNodes]) {
      if (c === freshChild) before = false;
      else if (before) live.insertBefore(c, liveChild);
      else live.append(c);
    }
    for (const a of [...liveChild.attributes]) if (!freshChild.hasAttribute(a.name)) liveChild.removeAttribute(a.name);
    for (const a of [...freshChild.attributes]) if (liveChild.getAttribute(a.name) !== a.value) liveChild.setAttribute(a.name, a.value);
    live = liveChild;
    fresh = freshChild;
  });
  return true;
}

// ---------------------------------------------------------------- reply drafts (DESIGN 6.4)

const draftUi = key => (state.drafts[key] ||= {});
const claudeTextOf = key => claudeText(latestDraft(snap(), key), state.drafts[key]);
const rememberedOptions = channel => readOptions(localPref(optionsKey(channel), null), channel);
const syncDraftOptions = () => { state.draftOptions = { mail: rememberedOptions('mail'), chat: rememberedOptions('chat') }; };
syncDraftOptions();

/** Whether a draft would use the Reply skill (spec 5.2); null when the status could not be read. */
const replySkillStatus = async () => {
  if (!state.voice.layers) await store.query('voice_layers', {}).then(a => { if (Array.isArray(a?.layers)) state.voice.layers = a.layers; }, () => {});
  return anyVoiceLayerOn(state.voice.layers);
};
/** Writes the reader's message frames (mail-frame.js). A frame that could not be written shows
 *  its message's text from then on; true when one could not, so the page is drawn again. */
function drawMailFrames() {
  const failed = fillMailFrames(root, key => frameHtml(state.messageTexts, key));
  for (const key of failed) if (state.messageTexts[key]) state.messageTexts[key].htmlFailed = true;
  return failed.length > 0;
}
/** How many of the Inbox tab's first rows have their full text read before they are opened. */
const READ_AHEAD = 15;
/** Draws again for an answer the reader shows; one read ahead for the list waits until opened. */
const showsText = key => {
  const s = snap();
  const reading = s && inboxMessage(s);
  return !!reading && readerThread(s, reading).some(m => textKey(m) === key);
};
const messageTexts = createMessageTexts({ texts: state.messageTexts, query: (op, data) => store.query(op, data), render: key => { if (showsText(key)) render().catch(fail); } });
const inboxMessage = s => (state.route === 'inbox' && state.selectedMessage ? s.records.find(r => r.kind === 'message' && r.id === state.selectedMessage) : null);

/** What re-renders the open reply box even while the user types in it: its draft job and draft. */
function draftSignature(s) {
  const m = inboxMessage(s);
  if (!m) return '';
  const key = draftKeyOf(m);
  const job = draftJob(s, key);
  const summary = summaryFor(s, m);
  const sJob = summaryJob(s, summaryKeyOf(m));
  return [key, job?.id, job?.state, job?.payload?.startedAt, job?.payload?.runModel, latestDraft(s, key)?.revision,
    sJob?.id, sJob?.state, sJob?.payload?.startedAt, sJob?.payload?.runModel, summary?.revision, summary?.data.stale].join('|');
}

/**
 * A draft that arrived for the conversation whose reply box is open: fill the box or ask
 * (`reconcile`), and keep a saved reply in step after a fill. Runs on each new snapshot, before
 * any render. True when something changed.
 */
function applyArrivedDraft(s) {
  const m = inboxMessage(s);
  const field = document.getElementById('reply-body');
  if (!m || !field || field.closest('form')?.dataset.key !== draftKeyOf(m)) return false;
  const key = draftKeyOf(m);
  const next = reconcile({ ui: draftUi(key), ai: latestDraft(s, key), manual: savedReply(s, m), live: field.value });
  if (!next) return false;
  state.drafts[key] = next.ui;
  if (next.action === 'fill' && field.value !== next.text) {
    field.value = next.text;
    syncReplyBox(field);
  }
  if (next.save != null) saveReply(m, next.save).catch(fail);
  return true;
}

/** Remembers which text in the box came from Claude, so editing it later counts as the user's. */
function rememberDraftBaseline(s) {
  const m = inboxMessage(s);
  if (!m) return;
  const key = draftKeyOf(m);
  const ui = draftUi(key);
  const box = replyBox({ manual: savedReply(s, m), ai: latestDraft(s, key), ui });
  ui.baseline = box.fromAi ? box.text : null;
}

/** Queues a draft; the first draft without a chosen Claude opens the chooser, then retries once. */
async function startDraft(m, options, instructions = '', revise = null) {
  if (!m) throw new Error('This conversation is no longer available. Refresh and try again.');
  // A fresh draft is not a revision: its result offers no Undo revision.
  if (!revise) draftUi(draftKeyOf(m)).revising = null;
  try {
    await withClaudeChoice(() => mutate('ai_draft', draftRequest(m, options, instructions, revise)));
  } catch (err) {
    // Closing the chooser is an answer, not an error.
    if (err?.code === 'needs_choice' || err?.class === 'needs_choice') return;
    throw err;
  }
}

/** Queues a summary of the conversation of `m`; like a draft, the first one may ask which Claude. */
async function startSummary(m) {
  if (!m) throw new Error('This conversation is no longer available. Refresh and try again.');
  try {
    await withClaudeChoice(() => mutate('ai_summarize', { sourceId: m.id }));
  } catch (err) {
    if (err?.code === 'needs_choice' || err?.class === 'needs_choice') return;
    throw err;
  }
}

/** Saves the reply box for a conversation: one saved reply per conversation, none when empty. */
async function saveReply(m, text) {
  const threadIds = new Set(conversation(snap(), m).map(t => t.id));
  const previous = records(snap(), 'draft').filter(r => threadIds.has(r.data.sourceId) && !r.data.aiSuggested && r.data.sourceId !== m.id);
  for (const r of previous) await store.mutate('local_delete', { kind: 'draft', id: r.id });
  if (text.trim()) {
    await mutate('draft_save', { text, sourceId: m.id, sourceRevision: m.revision });
  } else {
    const own = records(snap(), 'draft').find(r => r.data.sourceId === m.id && !r.data.aiSuggested);
    if (own) await mutate('local_delete', { kind: 'draft', id: own.id });
  }
}

/**
 * Keeps the reply box in step with its text: it grows to fit a draft, and Claude's bracketed
 * choices still in it are re-read as the user types.
 */
function syncReplyBox(field) {
  if (!field) return;
  field.style.height = 'auto';
  field.style.height = `${Math.min(Math.max(field.scrollHeight + 2, 88), 360)}px`;
  const form = field.closest('form');
  const checks = form?.querySelector('[data-draft-checks]');
  if (!checks || !store?.get()) return;
  checks.innerHTML = draftChecks(field.value, claudeTextOf(form.dataset.key));
  checks.closest('.ws-draft-todo').hidden = !checks.innerHTML.trim() && !form.querySelector('.ws-draft-questions');
}

/** Anchors the options popover to Draft with AI, below it when it fits, else above. */
function placeDraftPopover() {
  const pop = document.getElementById('draft-options');
  const trigger = root.querySelector('[data-action="ai-draft-options"]');
  if (!pop || !trigger) return;
  const t = trigger.getBoundingClientRect();
  const margin = 12;
  const gap = 6;
  // Its full height even while a cap from an earlier placement makes it scroll.
  const height = Math.max(pop.offsetHeight, pop.scrollHeight + 2);
  const below = innerHeight - t.bottom - gap - margin;
  const above = t.top - gap - margin;
  // Where neither side fits it, the popover takes the roomier side and scrolls inside.
  const under = below >= height || below >= above;
  const room = Math.max(0, under ? below : above);
  const top = under ? t.bottom + gap : t.top - gap - Math.min(height, room);
  pop.style.top = `${Math.max(margin, top)}px`;
  pop.style.left = `${Math.max(margin, Math.min(t.right - pop.offsetWidth, innerWidth - margin - pop.offsetWidth))}px`;
  pop.style.maxHeight = `${room}px`;
}

async function openDraftPopover(m) {
  const ready = await replySkillStatus();
  // The read takes a moment: open nothing for a message the user has left meanwhile.
  if (state.draftPopover || state.route !== 'inbox' || state.selectedMessage !== m.id) return;
  const options = withSkillOption(rememberedOptions(m.data.channel), ready);
  state.draftPopover = { key: draftKeyOf(m), id: m.id, options, skillShown: ready === true, instructions: '' };
  await render();
  document.querySelector('#draft-options [data-action="ai-draft"]')?.focus();
}

/**
 * Closes the popover in place, so a click elsewhere still lands on what was under the
 * pointer; updates held while it was open render after that click (or at once from the
 * keyboard), then focus returns to Draft with AI.
 */
async function closeDraftPopover(focusTrigger = true) {
  if (!state.draftPopover) return;
  state.draftPopover = null;
  document.getElementById('draft-options')?.remove();
  root.querySelector('[data-action="ai-draft-options"]')?.setAttribute('aria-expanded', 'false');
  if (!focusTrigger) {
    if (heldRender) document.addEventListener('mouseup', () => setTimeout(flushHeldRender, 0), { once: true, capture: true });
    return;
  }
  if (heldRender) await render();
  root.querySelector('[data-action="ai-draft-options"]')?.focus();
}

function flushHeldRender() {
  if (!heldRender || state.draftPopover || modalOpen()) return;
  // Typing somewhere else (search, a note): the next update shows it instead.
  if (editing() && document.activeElement?.id !== 'reply-body') return;
  render().catch(fail);
}

function dismissDraftError(jobId) {
  state.draftDismissed = [...state.draftDismissed.filter(id => id !== jobId), jobId].slice(-50);
  setLocalPref('codemie.draft.dismissed', JSON.stringify(state.draftDismissed));
}

/** Review & send (or Copy) of a reply that still has a choice or gap Claude left asks first. */
function confirmUnfinished(parts, { submit, then }) {
  openModal({
    title: 'Finish your reply first?',
    subtitle: 'Claude left these for you to choose or fill in.',
    body: `<ul class="ws-draft-open-list">${parts.map(p => `<li><code>${e(p)}</code></li>`).join('')}</ul><p class="ws-muted ws-hint">Pick an option or fill in each one, or go on with the reply as it is.</p>`,
    submit,
    cancel: 'Edit reply',
    size: 'sm',
    onSubmit: async (_form, dialog) => {
      dialog.close();
      await then();
      return false;
    },
  });
}

/** Copies the reply, for when Connect may not send it (no Microsoft permission to reply). */
async function copyReply(m, text) {
  const where = m.data.channel === 'chat' ? 'Teams' : 'Outlook';
  try {
    await navigator.clipboard.writeText(text);
    toast(`Reply copied. Paste it in ${where}.`, 'success');
  } catch {
    toast('Could not copy. Select the text in the reply box and copy it.', 'error');
  }
}

/** Elapsed seconds of running drafts, updated in place (no re-render while the user types). */
function draftTick() {
  root.querySelectorAll('.ws-draft-running[data-started]').forEach(row => {
    const startedAt = Number(row.dataset.started);
    if (!startedAt) return;
    const { label, seconds } = runningLabel({ state: row.dataset.state, payload: { startedAt, profile: row.dataset.profile, model: row.dataset.model || null } }, { verb: row.dataset.verb || 'Drafting' });
    const text = row.querySelector('[data-draft-label]');
    const time = row.querySelector('[data-draft-seconds]');
    if (text && text.textContent !== label) text.textContent = label;
    if (time) time.textContent = seconds ? `${seconds} s` : '';
  });
}

async function ensureCalendarWindow(force = false) {
  const s = snap();
  if (!s.available || !calendarIds(s).length) return;
  const window = calendarWindow(state.calendarDate, state.calendarMode);
  if (!force && calendarCoverage(s, window)) return;
  await mutate('calendar_window', window).catch(fail);
}

function todayDate() {
  return dateFromKey(dayKey(Date.now(), snap().settings.timeZone));
}

async function setCalendar(date, mode) {
  state.calendarDate = date;
  if (mode) {
    state.calendarMode = mode;
    setLocalPref('codemie.calendar.mode', mode);
  }
  await render();
  await ensureCalendarWindow();
}

function stepCalendar(direction) {
  const d = new Date(state.calendarDate);
  if (state.calendarMode === 'month') d.setMonth(d.getMonth() + direction, 1);
  else d.setDate(d.getDate() + direction * ({ day: 1, week: 7, agenda: 14 }[state.calendarMode] || 7));
  return setCalendar(d);
}

// ---------------------------------------------------------------- automations (DESIGN 6.6)

const automationsUi = store && createAutomationsController({
  state, store, snap, mutate, route, render, openModal, confirmModal, toast, ensureClaudeChoice, modalOpen,
  writeText: text => navigator.clipboard.writeText(text),
  dock: dockFor('automations'),
  focus: selectors => focusFirst(selectors),
  connect: caps => connectMicrosoft(caps),
  pickFolder: () => invoke('pick_project_folder'),
});

/** Automations' tab `tab` (`runs` …), as a hash names it: the tab chosen last, shown in whichever
 *  section holds it. v1's `automations` and `templates` open Workflows. */
function showAutomationsTab(tab) {
  const [name, id] = AUTOMATION_TABS.find(([x]) => x === hubTab(tab));
  state.automations.tab = name;
  showDockTab('automations', id);
}
const runLogOpen = () => !!automationsUi?.runLogOpen();

// ---------------------------------------------------------------- analytics (spec 2026-11-19 analytics)

const analyticsUi = store && createAnalyticsController({
  state, query: (op, data) => store.query(op, data), render, toast,
  listen: (event, fn) => window.__TAURI__.event.listen(event, fn),
  writeText: text => navigator.clipboard.writeText(text),
  focus: focusFirst,
});
if (analyticsUi) attachAnalyticsTips(document);

/** The Analytics page's charts, drawn at the width their boxes got. */
function drawAnalyticsCharts() {
  const charts = analyticsCharts(state.analytics, analyticsUi.viewData({ consume: false }));
  for (const box of root.querySelectorAll('.ws-an-chart[data-chart]')) {
    const draw = charts[box.dataset.chart];
    if (draw) box.innerHTML = draw(box.clientWidth);
  }
}
let analyticsResize = null;
window.addEventListener('resize', () => {
  clearTimeout(analyticsResize);
  analyticsResize = setTimeout(() => { if (state.route === 'analytics') drawAnalyticsCharts(); }, 120);
});

// ---------------------------------------------------------------- tasks (spec "Tasks page")

/** The first of the selectors that finds a control takes focus. The page scrolls to it only for
 *  keyboard focus: a click (Accept, Delete) doesn't make the board jump. */
function focusFirst(selectors, { scroll = false } = {}) {
  for (const selector of [].concat(selectors)) {
    const el = root.querySelector(selector);
    el?.focus({ preventScroll: true });
    if (el && document.activeElement === el) {
      // `scroll`: the place itself is the point (e.g. "Who is this?" → the speaker list).
      if (scroll) el.scrollIntoView({ block: 'center' });
      else if (el.matches(':focus-visible')) el.scrollIntoView({ block: 'nearest' });
      return;
    }
  }
}

const tasksUi = store && createTasksController({
  state, snap, mutate, render, openModal, confirmModal, toast,
  openMeeting: (id, tab, line, src) => openMeeting(id, tab, line, src),
  openMessage: id => handle('open-message', { dataset: { id } }),
  focus: focusFirst,
  setPref: setLocalPref,
});
if (tasksUi) {
  attachBoardDrag(document, tasksUi, {
    dragging: on => {
      taskDrag = on;
      if (!on && heldRender && !modalOpen()) render().catch(fail);
    },
    fail,
  });
}

// ---------------------------------------------------------------- Today layout (spec "Interactions")

const todayUi = store && createTodayController({
  state, snap, mutate, render, toast, announce,
  prefs: { get: localPref, json: localJson, set: setLocalPref },
  focus: focusFirst,
});
if (todayUi) {
  // `dragging(false)` comes once the drop's save has settled; the updates held meanwhile show then.
  attachTodayDrag(document, todayUi, { dragging: holdLayout, fail });
}

// ---------------------------------------------------------------- page sections (spec "Page sections")

// Each page's sections are a preference of this Mac (`codemie.layout.<page>.v1`), read once and
// kept here. With nothing stored yet, Calendar takes the old calendar list choice
// (`codemie.calendar.sidebar`) and Meetings the old hidden list (`codemie.meetings.wide`), which
// are no longer written.
const DOCKS = { inbox: INBOX_DOCK, calendar: CALENDAR_DOCK, meetings: MEETINGS_DOCK, automations: AUTOMATIONS_DOCK };
const DOCK_LEGACY = {
  calendar: () => (localPref('codemie.calendar.sidebar', 'true') === 'false' ? { collapse: ['cal-side'] } : null),
  meetings: () => (localPref('codemie.meetings.wide', 'false') === 'true' ? { collapse: ['mtg-list'] } : null),
};
const dockStorage = { getItem: key => localStorage.getItem(key), setItem: (key, value) => localStorage.setItem(key, value) };
const dockLayouts = {};
const docks = {
  get: page => (dockLayouts[page] ||= loadDock(dockStorage, page, DOCKS[page], DOCK_LEGACY[page]?.() || null)),
  set: (page, layout) => {
    dockLayouts[page] = layout;
    saveDock(dockStorage, page, layout);
  },
};

/** Brings tab `tab` of `page` into view in the section that holds it, expanding that section;
 *  the caller draws the page. */
function showDockTab(page, tab) {
  const layout = docks.get(page);
  const shown = setCollapsed(activateTab(layout, tab), DOCKS[page], tab, false).layout;
  if (shown !== layout) docks.set(page, shown);
}

/** The sections of `page` as its controller uses them (see createMeetingsController). */
function dockFor(page) {
  return {
    layout: () => docks.get(page),
    collapse: (id, on) => dockUi.setCollapsed(page, id, on),
    visible: () => visibleTabs(docks.get(page)),
    show: id => showDockTab(page, id),
  };
}

/** Whether Today shows widget `id` now: in its grid, or as a card under it. */
function onToday(id) {
  const defs = tileDefs(pluginWidgetCatalog(state.installedPlugins || []));
  const drawn = drawnGrid(snap(), todayOf(current(), defs), defs, { pluginsKnown: !!state.pluginsKnown, meetingsHidden: state.meetings.hidden });
  return [...drawn.placed, ...drawn.below].some(it => it.id === id);
}

const dockUi = store && attachDock(document, {
  defs: DOCKS, render, toast, announce,
  // A tab a change brings into view (chosen, moved or expanded) is the page's tab chosen last,
  // which the hash names; the Run log reads its runs then.
  layouts: {
    get: docks.get,
    set: (page, layout) => {
      const was = visibleTabs(docks.get(page));
      docks.set(page, layout);
      const fresh = visibleTabs(layout).filter(tab => !was.includes(tab));
      if (page === 'meetings') meetingsUi.follow(fresh);
      if (page === 'automations') automationsUi.follow(fresh)?.catch(fail);
    },
  },
  // A divider or tab held: updates wait, as for Today's widgets, until the drop is drawn.
  dragging: holdLayout,
  locked: () => !!todayUi?.locked(),
  nudge: () => todayUi.handle('today-locked'),
  pin: id => todayUi.handle('today-add', { dataset: { id } }),
  onToday,
});

// ---------------------------------------------------------------- menus (spec "Menus")

// The main menu folds its groups and collapses to its 64 px icon rail, the Settings menu folds its
// groups and shrinks to a 58 px rail, and all are preferences of this Mac: `codemie.sidebar.collapsed`
// ("1"/"0"), `codemie.sidebar.folded` ({work, ai, plugins}: the folds clicked), `codemie.settings.folded`
// (the folded group names) and `codemie.settings.menu` ({collapsed, width}). The pages only read
// them (the views are pure); the changes below store and draw them.
const SIDEBAR_KEY = 'codemie.sidebar.collapsed';
const SIDEBAR_FOLDED_KEY = 'codemie.sidebar.folded';
const SIDEBAR_GROUPS = [...NAV_GROUPS.map(g => [g.id, g.label]), ['plugins', 'Plugins']];
const FOLDED_KEY = 'codemie.settings.folded';
const MENU_KEY = 'codemie.settings.menu';
/** The main menu edge is dragged this far (px) to collapse or expand it. */
const SIDEBAR_DRAG = 60;
/** The Settings menu edge dragged under this width (px) shrinks the menu to its rail. */
const SETTINGS_RAIL_AT = 150;

const sidebarCollapsed = () => localPref(SIDEBAR_KEY, '0') === '1';
/** The main menu's folds clicked so far: {work, ai, plugins} booleans (a missing one is the default). */
function sidebarFolded() {
  const saved = localJson(SIDEBAR_FOLDED_KEY, {});
  return Object.fromEntries(SIDEBAR_GROUPS.filter(([id]) => typeof saved?.[id] === 'boolean').map(([id]) => [id, saved[id]]));
}
const clampWidth = w => Math.min(SETTINGS_MENU.max, Math.max(SETTINGS_MENU.min, Math.round(Number(w)) || SETTINGS_MENU.def));
function settingsMenu() {
  const saved = localJson(MENU_KEY, null);
  return { collapsed: saved?.collapsed === true, width: clampWidth(saved?.width) };
}
function foldedGroups() {
  const saved = localJson(FOLDED_KEY, []);
  return Array.isArray(saved) ? saved.filter(name => SETTINGS_GROUPS.some(g => g.name === name)) : [];
}
const saveMenu = patch => setLocalPref(MENU_KEY, JSON.stringify({ ...settingsMenu(), ...patch }));
const saveFolded = names => setLocalPref(FOLDED_KEY, JSON.stringify(names));

/** What Settings → Layout shows: the preferences, the page layouts and the Today grid. */
function layoutContext() {
  if (state.route !== 'settings' || state.settingsTab !== 'layout') return undefined;
  const defs = tileDefs(pluginWidgetCatalog(state.installedPlugins || []));
  return {
    prefs: { locked: !!todayUi?.locked(), handles: localPref('codemie.layout.handles', 'hover'), sidebarCollapsed: sidebarCollapsed(), menuCollapsed: settingsMenu().collapsed },
    docks: { defs: DOCKS, layouts: Object.fromEntries(Object.keys(DOCKS).map(page => [page, docks.get(page)])) },
    today: todayOf(current(), defs),
  };
}

/** Folds or unfolds main menu group `id`, from how it is drawn now (Plugins folds by default with
 *  more than three plugins), and keeps the choice. */
async function foldSidebarGroup(id) {
  const label = SIDEBAR_GROUPS.find(([g]) => g === id)?.[1];
  if (!label) return;
  const saved = sidebarFolded();
  const plugins = new Set([
    ...(pluginHost?.activities() || []).map(a => a.plugin),
    ...pluginBoards(state.installedPlugins).map(b => b.plugin),
  ]).size;
  const fold = !groupFolded(id, saved, plugins);
  setLocalPref(SIDEBAR_FOLDED_KEY, JSON.stringify({ ...saved, [id]: fold }));
  announce(`${label} ${fold ? 'folded' : 'unfolded'}`);
  await render();
}

async function toggleSidebar(on = !sidebarCollapsed()) {
  setLocalPref(SIDEBAR_KEY, on ? '1' : '0');
  announce(on ? 'Main menu collapsed to icons' : 'Main menu expanded');
  await render();
}

async function setSettingsMenu(patch, say) {
  saveMenu(patch);
  if (say) announce(say);
  await render();
}
const shrinkSettingsMenu = (on = !settingsMenu().collapsed) => setSettingsMenu({ collapsed: on }, on ? 'Settings menu shrunk to icons' : 'Settings menu expanded');
const focusEdge = () => document.querySelector('.ws-settings-edge')?.focus();

/** Folds or unfolds Settings group `name`; with `only` (⌥-click) every other group folds. */
async function foldGroup(name, only) {
  const all = SETTINGS_GROUPS.map(g => g.name);
  if (!all.includes(name)) return;
  const folded = foldedGroups();
  const next = only ? all.filter(n => n !== name) : folded.includes(name) ? folded.filter(n => n !== name) : [...folded, name];
  saveFolded(next);
  announce(only ? `${name} is the only open group` : `${name} ${next.includes(name) ? 'folded' : 'unfolded'}`);
  await render();
}

/** Folds every group, or, when all are folded, unfolds them. */
async function foldAll() {
  const folded = foldedGroups();
  const fold = SETTINGS_GROUPS.some(g => !folded.includes(g.name));
  saveFolded(fold ? SETTINGS_GROUPS.map(g => g.name) : []);
  announce(fold ? 'All groups folded' : 'All groups unfolded');
  await render();
}

// A menu edge held: updates wait (as for a Today widget) until the drop is drawn. The drop asks
// for its render while the edge is still held, so it is drawn once, when the last hold lets go.
function dragSidebarEdge(ev, edge) {
  const was = sidebarCollapsed();
  const done = () => {
    edge.classList.remove('ws-active');
    holdLayout(false);
  };
  trackPress(ev, {
    cursor: 'ew',
    onStart: () => {
      holdLayout(true);
      edge.classList.add('ws-active');
    },
    onEnd: (_, { dx }) => {
      if (was ? dx >= SIDEBAR_DRAG : dx <= -SIDEBAR_DRAG) toggleSidebar(!was).catch(fail);
      else render().catch(fail);
      done();
    },
    onCancel: () => {
      render().catch(fail);
      done();
    },
  });
}

// The Settings menu follows the pointer between 200 and 400 px and turns into the rail under 150.
function dragSettingsEdge(ev, edge) {
  const layout = edge.closest('.ws-settings-layout');
  const aside = layout?.querySelector('.ws-settings-sidebar');
  if (!layout || !aside) return;
  const before = settingsMenu();
  const start = before.collapsed ? SETTINGS_MENU.rail : before.width;
  let width = start;
  let rail = before.collapsed;
  trackPress(ev, {
    threshold: 1, cursor: 'ew',
    onStart: () => {
      holdLayout(true);
      layout.classList.add('ws-resizing');
    },
    onMove: (_, { dx }) => {
      width = start + dx;
      rail = width < SETTINGS_RAIL_AT;
      aside.classList.toggle('ws-settings-rail', rail);
      layout.style.setProperty('--ws-settings-w', `${rail ? SETTINGS_MENU.rail : clampWidth(width)}px`);
    },
    onEnd: () => {
      if (rail !== before.collapsed) announce(rail ? 'Settings menu shrunk to icons' : 'Settings menu expanded');
      saveMenu({ collapsed: rail, width: rail ? before.width : clampWidth(width) });
      render().catch(fail);
      holdLayout(false);
    },
    onCancel: () => {
      render().catch(fail);
      holdLayout(false);
    },
  });
}

document.addEventListener('pointerdown', ev => {
  const edge = ready && ev.target.closest?.('.ws-sidebar-edge, .ws-settings-edge');
  if (!edge) return;
  if (edge.classList.contains('ws-sidebar-edge')) dragSidebarEdge(ev, edge);
  else dragSettingsEdge(ev, edge);
});

document.addEventListener('dblclick', ev => {
  if (!ready || !ev.target.closest?.('.ws-settings-edge')) return;
  setSettingsMenu({ collapsed: false, width: SETTINGS_MENU.def }, 'Settings menu width reset').then(focusEdge).catch(fail);
});

// ⌘\ collapses the main menu, ⌘⇧\ shrinks the Settings menu; on the Settings menu's edge,
// Enter toggles it and ← → resize it.
document.addEventListener('keydown', ev => {
  if (!ready || modalOpen() || sheetOpen() || ev.isComposing) return;
  if (ev.code === 'Backslash' && (ev.metaKey || ev.ctrlKey) && !ev.altKey) {
    if (!ev.shiftKey) {
      ev.preventDefault();
      toggleSidebar().catch(fail);
    } else if (state.route === 'settings') {
      ev.preventDefault();
      shrinkSettingsMenu().catch(fail);
    }
    return;
  }
  if (!ev.target.closest?.('.ws-settings-edge') || ev.metaKey || ev.ctrlKey || ev.altKey) return;
  const menu = settingsMenu();
  if (ev.key === 'Enter' || ev.key === ' ') {
    ev.preventDefault();
    shrinkSettingsMenu().then(focusEdge).catch(fail);
  } else if (ev.key === 'ArrowLeft' || ev.key === 'ArrowRight') {
    ev.preventDefault();
    const step = ev.key === 'ArrowLeft' ? -24 : 24;
    const next = menu.collapsed ? (step > 0 ? { collapsed: false } : null)
      : menu.width + step < SETTINGS_MENU.min ? { collapsed: true } : { width: clampWidth(menu.width + step) };
    if (next) setSettingsMenu(next, next.collapsed === undefined ? '' : next.collapsed ? 'Settings menu shrunk to icons' : 'Settings menu expanded').then(focusEdge).catch(fail);
  }
});

// A rail has no labels: a tooltip names the icon under the pointer (or the one focused by key).
let tipEl = null;
// The control the tooltip names.
let tipFor = null;
function hideTip() {
  tipEl?.remove();
  tipEl = null;
  tipFor = null;
}
function showTip(target) {
  const inRail = target.closest('.ws-sidebar-rail, .ws-settings-rail') || (target.closest('.ws-sidebar') && matchMedia('(max-width:1050px)').matches);
  if (!inRail || !target.dataset.tip) return hideTip();
  const box = target.getBoundingClientRect();
  hideTip();
  tipEl = document.createElement('div');
  tipEl.className = 'ws-tooltip';
  tipEl.setAttribute('role', 'tooltip');
  tipEl.textContent = target.dataset.tip;
  tipEl.style.left = `${Math.round(box.right + 8)}px`;
  tipEl.style.top = `${Math.round(box.top + box.height / 2)}px`;
  tipFor = target;
  document.body.append(tipEl);
}
document.addEventListener('pointerover', ev => {
  if (ev.pointerType === 'touch') return;
  const target = ev.target.closest?.('[data-tip]');
  if (target) showTip(target);
  else hideTip();
});
document.addEventListener('focusin', ev => {
  const target = ev.target.closest?.('[data-tip]');
  if (target?.matches(':focus-visible')) showTip(target);
});
document.addEventListener('focusout', hideTip);
document.addEventListener('pointerdown', hideTip, true);
document.documentElement.addEventListener('mouseleave', hideTip);

// ---------------------------------------------------------------- meetings (spec "Meetings page")

/** Saves `text` as a file in Downloads (the browser's download). */
function downloadText(name, text, type = 'text/markdown;charset=utf-8') {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

const meetingsUi = store && createMeetingsController({
  state, store, snap, mutate, render, route, openModal, confirmModal, toast,
  writeText: text => navigator.clipboard.writeText(text),
  downloadText,
  focus: focusFirst,
  setPref: setLocalPref,
  syncHash: () => { if (state.route === 'meetings') history.replaceState(null, '', routeHash()); },
  ensureClaudeChoice,
  moveTask: (id, status, options) => tasksUi.move(id, status, options),
  connect: capabilities => connectMicrosoft(capabilities),
  showEvent: async id => {
    const ev = getRecord('event', id);
    if (!ev) return toast('This meeting is no longer in your calendar.', 'error');
    state.calendarDate = dateFromKey(dayKey(ev.data.start, snap().settings.timeZone));
    await route('calendar');
    return eventDialog(getRecord('event', id));
  },
  canRender: () => ready && !modalOpen() && !editing() && !taskDrag,
  pluginCall: (command, args) => invoke('plugin_call', { id: 'obsidian', command, args }),
  openPlugin: (activity, rest = '') => routePlugin('obsidian', activity, rest),
  // The live lines read for the meeting being recorded start the top bar's popover too.
  onLive: payload => recordingUi?.live(payload),
  dock: dockFor('meetings'),
});

// ---------------------------------------------------------------- meeting recording

const recordingPrefs = { get: key => localPref(key, ''), set: setLocalPref };
/** Record's chooser: one at a time, the newest choice in it. */
function askWhatToRecord(choose) {
  document.querySelector('.rec-choose-modal')?.close();
  const dialog = openModal({ title: CHOOSE_TITLE, body: chooseBody(choose, snap()?.settings?.timeZone), submit: null, size: 'sm' });
  dialog.classList.add('rec-choose-modal');
}
const recordingUi = store && createRecordingController({
  state, snap, mutate, query: (op, data) => store.query(op, data), render, toast, route,
  openSettings: () => route('settings', 'meetings-recording'),
  openMeeting: id => meetingsUi.open(id),
  prefs: recordingPrefs,
  patch: patchRecordingProgress,
  ask: askWhatToRecord,
});
/** New live lines (`recording:live`): the popover's last three and the meeting's Transcript tab
 *  change in place, without drawing the page again. */
function liveHeard(payload) {
  const lastThree = recordingUi?.live(payload);
  const lines = meetingsUi?.liveHeard(payload);
  const set = (el, html) => {
    const stick = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
    el.innerHTML = html;
    if (stick) el.scrollTop = el.scrollHeight;
  };
  const view = recorderView({ snapshot: snap(), recording: state.recording });
  if (lastThree && (view.kind === 'recording' || view.kind === 'problem')) {
    const html = popLines(view);
    for (const el of document.querySelectorAll('.rec-pop-lines')) set(el, html);
  }
  const rec = snap()?.recorder;
  if (lines && rec?.state === 'recording' && rec.meetingId === payload.meetingId) {
    // At the newest line it follows them; read up, the person's line stays where it is.
    for (const el of document.querySelectorAll(`[data-live-lines="${CSS.escape(payload.meetingId)}"]`)) {
      const at = liveBoxes.note(el);
      el.innerHTML = liveRows(lines, rec.since, snap().settings?.timeZone, at === 'end' ? null : at.from);
      holdAt(el, at);
    }
  }
}
// Back in the window (after allowing a permission in System Settings, say): read the status again.
// (The recovery page and a restart have no snapshot: nothing to read.)
window.addEventListener('focus', () => { if (store?.get() && recordingUi?.on()) refreshRecording(); });
// The recording clock moves each second without redrawing the page.
setInterval(() => {
  const rec = store?.get()?.snapshot?.recorder;
  if (rec?.state !== 'recording') return;
  const text = clockOf(Date.now() / 1000 - rec.since);
  for (const el of document.querySelectorAll('[data-rec-clock]')) if (el.textContent !== text) el.textContent = text;
}, 1000);

// ---------------------------------------------------------------- Settings › Meetings

const meetingsSettingsUi = store && createMeetingsSettingsController({
  state, store, snap, mutate, render, route, openModal, confirmModal, toast,
  // The glossary saved as it is typed: no re-render under the caret (the store's update waits too).
  save: (op, data) => store.mutate(op, data),
  pluginCall: (command, args) => invoke('plugin_call', { id: 'obsidian', command, args }),
  patch: (selector, html) => {
    const el = root.querySelector(selector);
    if (el) el.outerHTML = html;
  },
  focus: focusFirst,
  writeText: text => navigator.clipboard.writeText(text),
  insertText: (selector, text) => {
    const field = root.querySelector(selector);
    if (!field) return null;
    field.focus({ preventScroll: true });
    field.setRangeText(text, field.selectionStart, field.selectionEnd, 'end');
    return field.value;
  },
  pickRoot: () => invoke('meetings_root_pick'),
  transcriptsOn: () => meetingsUi.transcriptsOn(),
  makeNotes: (id, options) => meetingsUi.makeNotes(id, options),
  guarded: (id, run) => meetingsUi.guarded(id, run),
  glossaryChanged: () => meetingsUi.forgetGlossary(),
  openMeeting: async (id, tab, ref) => {
    await meetingsUi.open(id, tab);
    if (ref) await meetingsUi.handle('meeting-goto-line', { dataset: { id, t: ref } });
  },
});

/** Opens the meeting saved in folder `folder` (a plugin's `echo://call/<folder>` link), or says
 *  Connect has no such meeting. */
function openMeetingFolder(folder) {
  const m = (snap().records || []).find(r => r.kind === 'meeting' && typeof r.data?.folder === 'string'
    && lastFolder(r.data.folder) === folder);
  if (!m) return toast('Connect has no meeting saved in that folder.', 'error');
  return openMeeting(m.id).catch(fail);
}

/** Opens a meeting on the Meetings page (`#/meetings/<id>/<tab>`; `line`: a transcript line in
 *  transcript `src`: teams, recording or best). */
function openMeeting(id, tab = 'notes', line = null, src = null) {
  return meetingsUi.open(id, tab, line, src);
}

// ---------------------------------------------------------------- dialogs

/** Add a task from an Inbox message: it lands in To do, with the message it came from. */
function commitmentDialog(source) {
  openModal({
    title: 'Add a task',
    subtitle: source ? `From ${source.data.from || 'a message'}` : '',
    body: `${field('What needs doing?', textArea(source ? `Reply to ${source.data.from || 'sender'}: ${messageTitle(source, snap())}` : '', { name: 'text', required: true, maxlength: 2000, rows: 3 }))}
      <div class="ws-form-row">${field('Owner', textInput({ name: 'owner', value: 'You', required: true, maxlength: 320 }))}${field('Due date', textInput({ name: 'due', type: 'date' }), 'Optional')}</div>
      ${source?.data.text ? `<blockquote class="ws-quote">${e(source.data.text.slice(0, 400))}</blockquote>` : ''}`,
    submit: 'Add task',
    onSubmit: async f => {
      await saveTask({ mutate }, null, { text: f.get('text'), owner: f.get('owner'), due: f.get('due') || null, status: 'todo', sourceId: source?.id || null, sourceRevision: source?.revision || null, quote: source?.data.text ? String(source.data.text).slice(0, 2000) : null });
      toast('Task added to To do.', 'success', { label: 'Open', run: () => route('tasks') });
    },
  });
}

function eventDialog(ev) {
  if (!ev) return toast('This event is no longer available. Refresh the calendar.', 'error');
  const d = ev.data;
  const dialog = openModal({
    title: d.title || 'Untitled event',
    body: eventDetails(snap(), ev),
    submit: null,
    cancel: 'Close',
    size: 'md',
    footerExtra: eventActions(snap(), ev),
  });
  dialog.classList.add('ws-event-modal');
  dialog.dataset.eventId = ev.id;
  dialog.style.setProperty('--event-color', calendarColors(snap()).get(d.calendarId) || 'var(--ws-accent)');
}

/** An open event card follows the snapshot (its Transcript & notes section: a run's step, a
 *  switch turned on) while the page behind it waits for the dialog to close. */
function refreshEventDialog() {
  const dialog = document.querySelector('.ws-event-modal[open][data-event-id]');
  const body = dialog?.querySelector('.ws-modal-body');
  if (!body) return;
  const ev = getRecord('event', dialog.dataset.eventId);
  if (!ev) return;
  const html = eventDetails(snap(), ev);
  if (body.dataset.html === html) return;
  const focused = body.contains(document.activeElement) ? controlSelector(document.activeElement) : null;
  const open = [...body.querySelectorAll('details[open][data-menu]')].map(x => x.dataset.menu);
  body.innerHTML = html;
  body.dataset.html = html;
  for (const menu of open) body.querySelector(`details[data-menu="${CSS.escape(menu)}"]`)?.setAttribute('open', '');
  if (focused) soleMatch(body, focused)?.focus({ preventScroll: true });
}

function newEventDialog() {
  const s = snap();
  const calendars = calendarCatalog(s).filter(c => c.canEdit !== false);
  if (!calendars.length) return toast('No editable calendar is available yet. Sync and try again.', 'error');
  const start = new Date(Math.ceil(Date.now() / 1_800_000) * 1_800_000);
  const end = new Date(start.getTime() + 1_800_000);
  const local = d => new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
  openModal({
    title: 'New event',
    subtitle: 'You review everything before it is created in Outlook.',
    body: `${field('Title', textInput({ name: 'title', required: true, maxlength: 250, placeholder: 'Add a title' }))}
      <div class="ws-form-row">${field('Starts', textInput({ name: 'start', type: 'datetime-local', value: local(start), required: true }))}${field('Ends', textInput({ name: 'end', type: 'datetime-local', value: local(end), required: true }))}</div>
      <div class="ws-form-row">${field('Calendar', select(calendars.map(c => [c.id, c.name]), calendars.find(c => c.isDefaultCalendar)?.id, { name: 'calendarId' }))}${field('Time zone', textInput({ name: 'timeZone', value: s.settings.timeZone, required: true }))}</div>
      ${checkbox({ name: 'isOnlineMeeting', label: 'Microsoft Teams meeting', checked: true })}
      ${field('Attendees', textInput({ name: 'attendees', placeholder: 'name@epam.com, …' }), 'Invitations are sent to everyone listed.')}
      ${field('Description', textArea('', { name: 'body', rows: 3 }))}`,
    submit: 'Review event',
    onSubmit: async (f, dialog) => {
      const data = Object.fromEntries(f);
      data.attendees = String(data.attendees || '').split(/[,;\s]+/).map(x => x.trim()).filter(Boolean);
      data.isOnlineMeeting = f.has('isOnlineMeeting');
      data.kind = 'event';
      data.startOffset = null;
      data.endOffset = null;
      const result = await mutate('action_prepare', data);
      dialog.close();
      reviewAction(result);
      return false;
    },
  });
}

/** Watches a send that went on its way in the background (`action_confirm` answered `dispatching`). */
function watchSend(actionId, { sourceId = null, onSent, event = false } = {}) {
  const note = toast(event ? 'Creating the event in Outlook…' : 'Sending…', 'info');
  sending.set(actionId, { sourceId, onSent, note, event });
  settleSends(snap());
}

/** Native writes a send's outcome within seconds; one still `dispatching` after this long never will. */
const SEND_STUCK_SECS = 120;

/**
 * Ends each watched send whose action record says how it went: the toast, and `onSent` for one
 * that went out. A record that is gone (another account or workspace now) or stuck says the
 * outcome is not known, so the reply is not held as "on its way" for the rest of the session.
 */
function settleSends(snapshot) {
  for (const [id, w] of sending) {
    const a = snapshot?.records?.find(r => r.kind === 'action' && r.id === id);
    const st = a?.data?.state;
    const since = a?.data?.dispatchedAt;
    const stuck = st === 'dispatching' && since != null && Date.now() / 1000 - since > SEND_STUCK_SECS;
    if (a && (st === 'dispatching' || st === 'prepared') && !stuck) continue;
    sending.delete(id);
    w.note?.remove();
    if (st === 'succeeded' || st === 'accepted') {
      w.onSent?.();
      toast(a.data.message || 'Sent.', 'success');
      // Refresh calendar after successful event creation so it appears immediately
      if (w.event) {
        ensureCalendarWindow(true).catch(() => {});
      }
    } else if (!a || stuck) toast('Connect could not tell whether it went out. Check Teams or Outlook before sending again.', 'error');
    else toast(a.data.message || 'It was not sent. Review it again.', 'error');
  }
}

function reviewAction(result, { onSent, sourceId = null } = {}) {
  const review = result.review || {};
  const people = review.recipients || review.attendees || [];
  openModal({
    title: 'Review before sending',
    subtitle: `${result.account || 'Microsoft 365'} · expires in 5 minutes`,
    body: `<div class="ws-review">
      <strong>${e(review.title || 'Reply')}</strong>
      ${review.start ? `<p>${e(review.start)} – ${e(review.end)} · ${e(review.timeZone)} · ${e(review.calendar)}</p>` : ''}
      ${review.invitesAttendees ? `<p class="ws-inline-note ws-warning">${icon('alert')}<span>Invitations will be sent to every attendee below.</span></p>` : ''}
      ${people.length ? `<div class="ws-field"><span class="ws-field-label">${review.attendees ? 'Attendees' : 'Recipients'}</span><div class="ws-chips">${people.map(r => `<span class="ws-chip">${e(r.emailAddress?.address || r.email || r.displayName || 'Participant')}</span>`).join('')}</div></div>` : ''}
      ${review.body ? `<div class="ws-event-preview">${e(review.body)}</div>` : ''}
      <p class="ws-muted ws-hint">Microsoft accepts the action for delivery; check Outlook or Teams for the outcome. Interrupted sends are never retried automatically.</p>
    </div>`,
    submit: review.start ? 'Create event' : 'Send reply',
    workspaceId: result.workspaceId,
    onSubmit: async () => {
      const r = await mutate('action_confirm', { actionId: result.actionId, nonce: result.nonce });
      // Claimed: the review closes now, and the outcome arrives on the action's record.
      if (r?.state === 'dispatching') return watchSend(result.actionId, { sourceId, onSent, event: !!review.start });
      onSent?.();
      toast(r?.message || 'Sent for delivery.', 'success');
    },
  });
}

function scheduleDialog() {
  const s = snap();
  openModal({
    title: 'Add a schedule',
    body: `<input type="hidden" name="kind" value="reminder">
      ${field('Label', textInput({ name: 'label', value: 'Plan my day', required: true, maxlength: 120 }))}
      <div class="ws-form-row">${field('Time', textInput({ name: 'time', type: 'time', value: '09:00', required: true }))}${field('Time zone', textInput({ name: 'timeZone', value: s.settings.timeZone, required: true }))}</div>
      ${checkbox({ name: 'weekdays', label: 'Weekdays only', checked: true })}
      <p class="ws-muted ws-hint">Runs while Connect is open or in the ${MENU_BAR}.</p>`,
    submit: 'Add schedule',
    onSubmit: async f => mutate('schedule_save', { kind: f.get('kind'), label: f.get('label'), time: f.get('time'), timeZone: f.get('timeZone'), weekdays: f.has('weekdays'), enabled: true }),
  });
}

/** View → Lanes…: show, hide and order the Inbox lanes, saved on this computer. */
function lanesDialog() {
  openModal({
    title: 'Inbox lanes',
    subtitle: 'Choose which lanes show as tabs, and their order.',
    body: lanesDialogBody(state.lanePrefs),
    submit: 'Save',
    footerExtra: button('Reset to default', { action: 'lanes-reset', variant: 'ghost' }),
    onSubmit: async f => {
      const shown = f.getAll('shown');
      if (!shown.length) throw new Error('Keep at least one lane shown.');
      state.lanePrefs = lanesFromForm(f.getAll('order'), shown, f.getAll('hideEmpty'));
      setLocalPref('codemie.inbox.lanes', JSON.stringify(state.lanePrefs));
      state.lane = effectiveLane(state.lanePrefs, state.lane);
      return render();
    },
  });
}

function ruleDialog() {
  openModal({
    title: 'Add a critical rule',
    body: `${field('Keyword or phrase', textInput({ name: 'keyword', required: true, maxlength: 200, placeholder: 'e.g. production down' }))}
      ${field('From (optional)', textInput({ name: 'sender', type: 'email', placeholder: 'name@epam.com' }), 'Leave empty to match anyone.')}`,
    submit: 'Add rule',
    onSubmit: async f => mutate('local_save', { kind: 'rule', text: `Critical: ${f.get('keyword')}`, keyword: f.get('keyword'), sender: f.get('sender'), lane: 'critical', enabled: true }),
  });
}

function disconnectDialog() {
  const c = snap().connection;
  if (!c) return toast('No Microsoft account is connected.');
  openModal({
    title: 'Sign out of Microsoft 365?',
    body: `<p class="ws-modal-text">Connect removes its sign-in for <strong>${e(c.email || c.displayName)}</strong> and stops syncing. Synchronized events and messages are deleted from this device. Your notes and commitments stay.</p>
      ${checkbox({ name: 'retain', label: 'Keep cached events and messages (read-only)' })}`,
    submit: 'Sign out',
    variant: 'danger',
    size: 'sm',
    onSubmit: async f => {
      await mutate('graph_disconnect', { retainCache: f.has('retain') });
      toast('Signed out of Microsoft 365.', 'success');
    },
  });
}

function reminderDialog(ev) {
  openModal({
    title: 'Remind me',
    subtitle: ev.data.title || 'Calendar event',
    body: `${field('When', select([[5, '5 minutes before'], [10, '10 minutes before'], [15, '15 minutes before'], [30, '30 minutes before']], 10, { name: 'minutes' }))}<p class="ws-muted ws-hint">Desktop reminders must be on in Settings → Notifications.</p>`,
    submit: 'Set reminder',
    size: 'sm',
    onSubmit: async f => {
      await mutate('schedule_save', { kind: 'event_reminder', eventId: ev.id, eventRevision: ev.revision, minutes: Number(f.get('minutes')) });
      toast('Reminder set.', 'success');
    },
  });
}

// ---------------------------------------------------------------- actions

async function connectMicrosoft(extra) {
  const c = snap().connection;
  const enabled = c && c.status !== 'disconnected' ? c.enabled : [];
  const capabilities = [...new Set(['calendar', 'mail', 'chats', ...enabled, ...[].concat(extra || [])])];
  await mutate('graph_connect', { capabilities });
  toast('A Microsoft sign-in page opened in your browser.');
}

/** Messages one list row stands for: every listed message of a Teams chat in the same lane. */
function rowMessages(id) {
  const m = getRecord('message', id);
  if (!m) return [];
  if (m.data.channel !== 'chat') return [m];
  const key = messageKey(m);
  return filteredMessages(snap(), state).filter(x => messageKey(x) === key && x.data.lane === m.data.lane);
}

/** Applies one Inbox decision to every message a row stands for, then renders once. */
async function decideRow(id, data, perMessage = () => ({})) {
  const targets = rowMessages(id);
  try {
    for (const m of targets) await store.mutate('inbox_decision', { ...data, ...perMessage(m), id: m.id });
  } finally {
    if (!modalOpen()) await render();
  }
  return targets.length;
}

function selectMessage(id) {
  const m = getRecord('message', id);
  state.selectedKey = m ? messageKey(m) : null;
  state.selectedMessage = id;
  // Opening a Critical message (a click or the arrow keys, never the automatic first row) is the
  // sign it was seen: it acknowledges the incident and cancels its repeat reminder.
  for (const x of m ? rowMessages(id) : []) {
    if (x.data.lane === 'critical' && !x.data.acknowledgedAt) store.mutate('inbox_decision', { id: x.id, action: 'acknowledge' }).catch(fail);
  }
  return render().then(() => root.querySelector('.ws-inbox-row.ws-selected')?.scrollIntoView({ block: 'nearest' }));
}

async function handle(action, el, ev) {
  if (action.startsWith('recovery-')) return recoveryAction(action);
  if (action.startsWith('today-')) return todayUi.handle(action, el, ev);
  if (action.startsWith('dock-')) return dockUi.handle(action, el, ev);
  // Data location works from the recovery page too, where there is no snapshot.
  if (action.startsWith('data-')) return storageAction(action, el);
  if (action.startsWith('automation') || action.startsWith('run-') || HUB_ACTIONS.has(action)) return automationsUi.handle(action, el);
  if (action.startsWith('analytics-')) return analyticsUi.handle(action, el);
  // Today's task rows open the task on the Tasks page.
  if (action === 'task-open-today') {
    await route('tasks');
    return tasksUi.openDrawer(el.dataset.id);
  }
  if (action.startsWith('meetings-settings-')) return meetingsSettingsUi.handle(action, el);
  if (action.startsWith('rec-')) {
    // A menu's button closes its menu; the popover's mute switch leaves it open.
    if (el.tagName === 'BUTTON') el.closest?.('details[open]')?.removeAttribute('open');
    return recordingUi?.handle(action, el);
  }
  if (action.startsWith('meeting-') || action.startsWith('doc-')) {
    // From the calendar's event card, a step that opens a dialog or the page closes the card first.
    const card = el.closest?.('.ws-event-modal');
    if (card && ['meeting-make-notes', 'meeting-import', 'meeting-open', 'meeting-retry', 'meeting-calendar'].includes(action)) card.close();
    // ⌥-click on a day of the Meetings list keeps only that day open.
    await meetingsUi.handle(action, el, { alt: !!ev?.altKey });
    if (card?.open) refreshEventDialog();
    return undefined;
  }
  if (action.startsWith('task')) return tasksUi.handle(action, el);
  if (action.startsWith('board-')) return boardUi.handle(action, el);
  if (action === 'pw-row-toggle' || action === 'pw-more') {
    const wk = el.dataset.widgetKey || '';
    if (wk.startsWith('board:')) return boardUi.handle(action, el);
    if (!state.todayWidgetUi[wk]) state.todayWidgetUi[wk] = { expandedRows: new Set(), showAll: false };
    if (action === 'pw-more') state.todayWidgetUi[wk].showAll = !state.todayWidgetUi[wk].showAll;
    else if (el.dataset.rowId) {
      const set = state.todayWidgetUi[wk].expandedRows;
      if (set.has(el.dataset.rowId)) set.delete(el.dataset.rowId);
      else set.add(el.dataset.rowId);
    }
    return render();
  }
  if (action.startsWith('plugin') || action.startsWith('market-')) return pluginAction(action, el);
  if (action.startsWith('cm-') && await codemie.handle(action, el)) return undefined;
  const id = el.dataset.id;
  const s = snap();
  switch (action) {
    case 'route':
      if (el.dataset.lane) {
        state.lane = el.dataset.lane;
        state.selectedMessage = null;
      }
      return route(el.dataset.route || 'today', el.dataset.tab);
    case 'sidebar-toggle': return toggleSidebar();
    case 'sidebar-fold': return foldSidebarGroup(el.dataset.group);
    case 'settings-group': return foldGroup(el.dataset.group, !!ev?.altKey);
    case 'settings-groups-all': return foldAll();
    case 'settings-menu-toggle': return shrinkSettingsMenu();
    case 'layout-lock': return todayUi.handle('today-lock');
    case 'layout-handles':
      if (['hover', 'always', 'customize'].includes(el.dataset.value)) setLocalPref('codemie.layout.handles', el.dataset.value);
      return render();
    case 'settings-tab':
      // A document's “Edit the template” opens that template; Note templates again leaves a clean editor.
      // From a dialog (Make notes) or the event card, the dialog closes first.
      document.querySelectorAll('.ws-modal[open]').forEach(d => d.close());
      if (el.dataset.template && meetingsSettingsUi) return meetingsSettingsUi.editTemplate(el.dataset.template);
      meetingsSettingsUi?.leaveEditor(el.dataset.tab);
      return route('settings', el.dataset.tab);
    case 'setup-tools': return route('settings', 'cm-overview');
    case 'voice-toggle': return voiceUi.toggle(Number(el.dataset.index), el.checked);
    case 'voice-use-for': return voiceUi.useFor(Number(el.dataset.index), el.value);
    case 'ai-refresh': return loadAi();
    case 'ai-test': return testAiProfile(el.dataset.profile);
    case 'ai-test-model': state.ai.testModels[el.dataset.profile] = el.value; return;
    case 'ai-default': return saveAiSettings(nextAiSettings(state.ai.settings, state.ai.profiles, { field: 'default', value: el.value }));
    case 'ai-route': return saveAiSettings(nextAiSettings(state.ai.settings, state.ai.profiles, { field: el.dataset.field, purpose: el.dataset.route, value: el.value }));
    case 'ai-copy-login':
      claudeRecheck = true;
      try {
        await navigator.clipboard.writeText(LOGIN_STEPS);
        return toast('Sign-in steps copied.', 'success');
      } catch {
        return toast(`Could not copy. ${LOGIN_STEPS}.`, 'error');
      }
    case 'ai-choose': {
      const dialog = el.closest('.ws-modal');
      dialog.dataset.choice = el.dataset.profile;
      dialog.querySelector('.ws-modal-error').textContent = '';
      dialog.querySelectorAll('[data-action="ai-choose"]').forEach(b => b.setAttribute('aria-pressed', String(b === el)));
      return;
    }
    case 'ai-open-settings':
      document.querySelectorAll('.ws-modal[open]').forEach(d => d.close());
      return route('settings', 'ai');
    case 'update-check': return checkUpdates();
    // An update item put off for a day, or until a version newer than this one.
    case 'update-later': return deferUpdate(el.dataset.key, { until: laterUntil() });
    case 'update-skip': return deferUpdate(el.dataset.key, { skipVersion: el.dataset.version });
    case 'update-whats-new': return whatsNewSheet(state.updates?.app);
    // One install at a time: pressed again while it runs (from anywhere), it shows how it goes.
    case 'update-install': if (state.updateBusy) return route('settings', 'updates');
      return confirmModal({
        title: 'Install update?', text: `Install CodeMie Connect ${newerApp(state.updates)} and restart. Your workspace and tool configuration are kept.`, confirm: 'Update and restart',
        // The dialog closes and Settings → Updates shows how the download goes (from Decisions too).
        onConfirm: () => {
          installAppUpdate().catch(fail);
          if (!(state.route === 'settings' && state.settingsTab === 'updates')) route('settings', 'updates').catch(fail);
        },
      });

    // Microsoft
    case 'graph-connect': return connectMicrosoft();
    case 'graph-cancel': await store.query('graph_cancel'); await store.refresh(); return render();
    case 'graph-disconnect': return disconnectDialog();
    case 'graph-bind': return mutate('graph_bind', { confirmReassignment: true });
    case 'graph-permission': {
      const cap = el.dataset.cap;
      const c = s.connection;
      if (el.checked) {
        el.checked = false;
        return confirmModal({ title: 'Allow this action?', text: 'Microsoft will open in your browser and ask you to approve the extra permission. Connect still shows every reply or event for review before sending.', confirm: 'Continue to Microsoft', onConfirm: () => connectMicrosoft(cap) });
      }
      return mutate('settings_update', { capabilities: c.enabled.filter(x => x !== cap) });
    }
    case 'send-enable': {
      const cap = el.dataset.cap;
      const what = cap === 'chat_send' ? 'Reply in Teams' : 'Reply in Outlook';
      return confirmModal({ title: `Turn on ${what}?`, text: 'Microsoft will open in your browser and ask you to approve sending once. Connect still shows every reply for review before it is sent. You can turn it off in Settings → Microsoft 365.', confirm: 'Continue to Microsoft', onConfirm: () => connectMicrosoft(cap) });
    }
    case 'sync': await mutate('sync_request'); return;
    case 'sync-days': return mutate('settings_update', { syncDays: Number(el.value) });
    case 'sync-every': return mutate('settings_update', { syncEveryMin: Number(el.value) });

    // Appearance & settings
    case 'theme': return mutate('settings_update', { theme: el.dataset.theme });
    case 'theme-toggle': return mutate('settings_update', { theme: document.documentElement.classList.contains('dark') ? 'light' : 'dark' });
    case 'terminal-toggle': return terminalDock?.toggle();
    case 'setting-toggle': return mutate('settings_update', { [el.dataset.key]: el.checked }).catch(err => { el.checked = !el.checked; throw err; });
    case 'menu-bar-toggle': {
      if (el.dataset.key === 'show') return mutate('settings_update', { menuBar: { show: el.checked } }).catch(err => { el.checked = !el.checked; throw err; });
      const id = el.dataset.source;
      const off = (snap()?.settings?.menuBar?.off || []).filter(x => x !== id);
      if (!el.checked) off.push(id);
      return mutate('settings_update', { menuBar: { off } }).catch(err => { el.checked = !el.checked; throw err; });
    }
    case 'zone-detect': await mutate('settings_update', { timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC' }); return toast('Time zone updated.', 'success');
    case 'focus': {
      const minutes = Number(el.dataset.minutes || 0);
      return mutate('settings_update', { focusUntil: minutes ? Math.floor(Date.now() / 1000) + minutes * 60 : null });
    }

    // Calendar
    case 'calendar-mode': return setCalendar(state.calendarDate, el.dataset.mode);
    case 'calendar-today': return setCalendar(todayDate());
    case 'calendar-prev': return stepCalendar(-1);
    case 'calendar-next': return stepCalendar(1);
    case 'calendar-goto': return setCalendar(dateFromKey(el.dataset.date), el.dataset.mode || (state.calendarMode === 'agenda' ? 'day' : undefined));
    case 'calendar-mini': {
      const d = new Date(state.calendarDate);
      d.setMonth(d.getMonth() + Number(el.dataset.step), 1);
      return setCalendar(d);
    }
    case 'calendar-refresh': await ensureCalendarWindow(true); return;
    case 'calendar-sidebar': {
      // The calendar list is the Calendars section: the button collapses or expands it.
      const side = docks.get('calendar').panes.find(p => p.tabs.includes('cal-side'));
      return dockUi.setCollapsed('calendar', 'cal-side', !side.collapsed);
    }
    case 'calendar-visibility': {
      const hidden = hiddenCalendars();
      if (el.checked) hidden.delete(id); else hidden.add(id);
      setLocalPref('codemie.calendar.hidden', JSON.stringify([...hidden]));
      return render();
    }
    case 'event': return eventDialog(getRecord('event', id));
    case 'calendar-transcripts':
      state.calendarTranscripts = el.checked;
      setLocalPref('codemie.calendar.transcripts', String(el.checked));
      return render();
    case 'calendar-legend':
      state.calendarLegend = { ...state.calendarLegend, [el.dataset.key]: !el.checked };
      return render();
    case 'join': await store.query('open_source', { id, kind: 'event', join: true }); return;
    case 'source': await store.query('open_source', { id, kind: el.dataset.kind, join: false }); return;
    case 'event-reminder': {
      const ev = getRecord('event', id);
      el.closest('dialog')?.close();
      return reminderDialog(ev);
    }
    case 'new-event': return newEventDialog();

    // Inbox
    case 'lane': state.lane = el.dataset.lane; state.selectedMessage = null; return render();
    case 'lanes-reset': {
      const list = el.closest('form').querySelector('.ws-lanes-edit');
      list.outerHTML = lanesDialogBody(null).replace(/^[^]*?(?=<ol)/, '');
      return undefined;
    }
    case 'inbox-lanes': el.closest('details')?.removeAttribute('open'); return lanesDialog();
    // In the Lanes dialog: move a row up or down, then keep the ends' arrows disabled.
    case 'lanes-move': {
      const li = el.closest('li');
      const to = Number(el.dataset.dir) < 0 ? li.previousElementSibling : li.nextElementSibling?.nextElementSibling;
      li.parentElement.insertBefore(li, to || null);
      const rows = [...li.parentElement.children];
      rows.forEach((row, i) => {
        row.querySelector('[data-dir="-1"]').disabled = i === 0;
        row.querySelector('[data-dir="1"]').disabled = i === rows.length - 1;
      });
      el.focus();
      return undefined;
    }
    // Instant, not smooth: every click re-renders right after, keeping the strip where it is then.
    case 'lanes-scroll': { const strip = el.parentElement.querySelector('.ws-lanes'); strip.scrollLeft += Number(el.dataset.dir) * strip.clientWidth * 0.7; syncLaneEdges(); return undefined; }
    case 'channel': state.channel = el.dataset.channel; state.selectedMessage = null; return render();
    case 'select-message': return selectMessage(id);
    // A row's Done: that row's thread only, without selecting, opening or acknowledging another.
    case 'message-done': return markDone({ mutate, toast }, [id]);
    case 'open-message': {
      const m = getRecord('message', id);
      if (m) {
        state.lane = m.data.lane || 'reply';
        state.channel = 'all';
        state.search = '';
        state.selectedMessage = id;
        state.selectedKey = messageKey(m);
      }
      return route('inbox');
    }
    case 'inbox-more': state.inboxLimit += 200; return render();
    case 'show-archived': state.showArchived = el.checked; return render();
    case 'show-snoozed': state.showSnoozed = el.checked; return render();
    case 'message-archive': {
      const m = getRecord('message', id);
      // Native marks the message's whole thread done (or back), so one request covers the row.
      if (m?.data.lifecycle !== 'archived') return markDone({ mutate, toast }, [id]);
      try {
        await store.mutate('inbox_decision', { id, action: 'restore' });
      } finally {
        if (!modalOpen()) await render();
      }
      return toast('Moved back to the Inbox.', 'success');
    }
    // Every message the tab shows, archived in one write; Undo restores exactly what changed.
    case 'inbox-mark-all': {
      el.closest('details')?.removeAttribute('open');
      return markDone({ mutate, toast }, markAllIds(snap(), state));
    }
    case 'message-snooze': {
      const until = snoozeUntil(el.dataset.preset);
      el.closest('details')?.removeAttribute('open');
      const critical = rowMessages(id).some(m => m.data.lane === 'critical');
      const run = () => decideRow(id, { action: 'snooze', until }, m => (m.data.lane === 'critical' ? { confirmGlobal: true } : {}));
      if (critical) {
        return confirmModal({ title: 'Pause critical reminders?', text: 'This pauses reminders for this incident until the chosen time. It does not acknowledge it.', confirm: 'Pause reminders', onConfirm: run });
      }
      await run();
      return toast('Snoozed.', 'success');
    }
    // The composer's Reply to sender / Reply all: kept for this message until another one opens.
    case 'inbox-reply-all':
      state.replyAllChoice = { id, all: el.value === 'all' };
      return undefined;
    // The reader's Move to ▾ menu. Moving a Critical message out is itself the sign it was seen,
    // so it acknowledges the incident (stops its pending reminder) with no extra step.
    case 'message-lane': {
      el.closest('details')?.removeAttribute('open');
      const lane = el.dataset.lane || el.value;
      if (getRecord('message', id)?.data.lane === lane) return undefined;
      await decideRow(id, { action: 'lane', lane }, x => (x.data.lane === 'critical' && lane !== 'critical' ? { acknowledge: true } : {}));
      return toast(`Moved to ${LANES.find(([k]) => k === lane)?.[1] || lane}.`, 'success');
    }
    case 'message-copy-link': {
      el.closest('details')?.removeAttribute('open');
      const url = getRecord('message', id)?.data.url;
      if (!url) return toast('This message has no link to copy.', 'info');
      await navigator.clipboard.writeText(url);
      return toast('Link copied.', 'success');
    }
    case 'message-ack': await decideRow(id, { action: 'acknowledge' }); return;
    case 'commitment': return commitmentDialog(id ? getRecord('message', id) : null);
    case 'draft-save': {
      const field = document.getElementById('reply-body');
      // One draft per conversation: replaces any draft kept against an older message of this chat.
      await saveReply(getRecord('message', id), field.value);
      field.defaultValue = field.value;
      return toast('Draft saved on this device.', 'success');
    }

    // Reply drafts with Claude
    case 'draft-reply': {
      const m = getRecord('message', id);
      if (!m) return toast('This message is no longer available. Refresh and try again.', 'error');
      Object.assign(state, { lane: m.data.lane || 'reply', channel: 'all', search: '', selectedMessage: id, selectedKey: messageKey(m) });
      await route('inbox');
      await startDraft(m, withSkillOption(rememberedOptions(m.data.channel), await replySkillStatus()));
      document.getElementById('reply-body')?.focus({ preventScroll: true });
      return;
    }
    case 'ai-draft-options': {
      if (state.draftPopover) return closeDraftPopover();
      return openDraftPopover(getRecord('message', id));
    }
    case 'ai-draft-pick': {
      const pop = state.draftPopover;
      const [field, value] = ['intent', 'tone', 'length'].map(f => [f, el.dataset[`draft${f[0].toUpperCase()}${f.slice(1)}`]]).find(([, v]) => v) || [];
      if (!pop || !field) return;
      pop.options = pickOption(pop.options, field, value);
      el.closest('.ws-draft-chips').querySelectorAll('button').forEach(b => b.setAttribute('aria-pressed', String(b === el)));
      const times = document.getElementById('draft-free-times');
      if (times) times.checked = pop.options.includeFreeTimes;
      return;
    }
    case 'ai-draft-free-times': if (state.draftPopover) state.draftPopover.options = { ...state.draftPopover.options, includeFreeTimes: el.checked }; return;
    case 'ai-draft-voice': if (state.draftPopover) state.draftPopover.options = { ...state.draftPopover.options, useVoice: el.checked }; return;
    case 'ai-draft-cancel': return closeDraftPopover();
    // The main half of Draft with AI: draft now with the remembered options.
    case 'ai-draft-now': {
      const m = getRecord('message', id);
      if (state.draftPopover) await closeDraftPopover(false);
      await startDraft(m, withSkillOption(rememberedOptions(m?.data.channel), await replySkillStatus()));
      document.getElementById('reply-body')?.focus({ preventScroll: true });
      return;
    }
    case 'ai-draft-more': {
      if (!state.draftPopover) return;
      state.draftPopover.more = !state.draftPopover.more;
      return render();
    }
    // Revise the draft in the box: what the field (or a quick chip) says should change.
    case 'ai-draft-revise': {
      const m = getRecord('message', id);
      const key = draftKeyOf(m);
      const field = document.getElementById('reply-body');
      const input = document.getElementById('draft-revise');
      const change = (el.dataset.change || input?.value || '').trim();
      if (!change) { input?.focus(); return; }
      const text = field?.value ?? '';
      if (!text.trim()) return toast('There is no draft to revise yet.', 'info');
      const ui = draftUi(key);
      // The box as it is now is where the revision starts; its result replaces it and offers Undo.
      ui.revising = text;
      ui.baseline = text;
      if (!el.dataset.change) ui.reviseText = '';
      if (text !== savedReply(s, m)?.data.text) await saveReply(m, text);
      const options = latestDraft(s, key)?.data.options || rememberedOptions(m.data.channel);
      return startDraft(m, options, '', { text, change });
    }
    case 'ai-draft': {
      const pop = state.draftPopover;
      if (!pop) return;
      const m = getRecord('message', pop.id);
      // A skill choice made earlier is kept while the box is not shown.
      setLocalPref(optionsKey(m?.data.channel), JSON.stringify({ ...rememberedOptions(m?.data.channel), ...pop.options }));
      syncDraftOptions();
      closeDraftPopover(false);
      await startDraft(m, pop.options, pop.instructions);
      document.getElementById('reply-body')?.focus({ preventScroll: true });
      return;
    }
    case 'ai-draft-stop':
      try {
        await mutate('job_cancel', { id });
      } catch (err) {
        // Finished a moment ago: its result (or error) is already on its way.
        if (err?.code !== 'conflict') throw err;
      }
      return;
    case 'ai-draft-retry': case 'ai-draft-choose': {
      const request = s.jobs.find(j => j.id === id)?.payload?.request || {};
      if (action === 'ai-draft-choose' && !(await ensureClaudeChoice())) return;
      dismissDraftError(id);
      return startDraft(getRecord('message', request.sourceId) || getRecord('message', state.selectedMessage), request, request.instructions);
    }
    case 'ai-draft-dismiss': dismissDraftError(id); return render();
    case 'ai-summarize': return startSummary(getRecord('message', id));
    case 'ai-summarize-retry': case 'ai-summarize-choose': {
      const job = s.jobs.find(j => j.id === id);
      if (action === 'ai-summarize-choose' && !(await ensureClaudeChoice())) return;
      dismissDraftError(id);
      return startSummary(getRecord('message', job?.payload?.request?.sourceId) || getRecord('message', state.selectedMessage));
    }
    // The reader's Summary ▴/▾ button shows or hides the summary panel under the row.
    case 'summary-toggle': {
      const ui = (state.summaryUi[el.dataset.key] ||= {});
      ui.collapsed = !ui.collapsed;
      return render();
    }
    case 'summary-ask-commit': {
      const key = el.dataset.key;
      const ask = getRecord('summary', key)?.data.asks?.find(x => askCommitmentId(key, x) === el.dataset.ask);
      if (!ask) return toast('This summary changed. Refresh and try again.', 'error');
      const id = askCommitmentId(key, ask);
      // An ask already added (or being added) is left alone: saving again would rewrite `done`.
      if (getRecord('commitment', id) || asksSaving.has(id)) return;
      asksSaving.add(id);
      try {
        await saveTask({ mutate }, null, askCommitment(key, ask));
      } finally {
        asksSaving.delete(id);
      }
      toast('Added to your tasks, in To do.', 'success');
      return;
    }
    case 'ai-draft-keep': case 'ai-draft-replace': case 'ai-draft-restore': case 'ai-draft-forget': {
      const m = getRecord('message', id);
      const key = draftKeyOf(m);
      const field = document.getElementById('reply-body');
      const choice = action.slice('ai-draft-'.length);
      const next = answer(draftUi(key), latestDraft(s, key), choice, field?.value ?? '');
      state.drafts[key] = next.ui;
      if (field && field.value !== next.text) field.value = next.text;
      if (next.save != null) await saveReply(m, next.save);
      else await render();
      document.getElementById('reply-body')?.focus({ preventScroll: true });
      return;
    }
    case 'ai-draft-context': {
      const ui = draftUi(el.dataset.key);
      ui.contextOpen = !ui.contextOpen;
      el.setAttribute('aria-expanded', String(ui.contextOpen));
      document.getElementById('draft-context')?.toggleAttribute('hidden', !ui.contextOpen);
      document.getElementById('draft-voice-context')?.toggleAttribute('hidden', !ui.contextOpen);
      return;
    }
    case 'ai-draft-original': {
      const ui = draftUi(el.dataset.key);
      ui.showOriginal = !ui.showOriginal;
      el.setAttribute('aria-expanded', String(ui.showOriginal));
      el.querySelector('span')?.replaceChildren(ui.showOriginal ? 'Hide original' : 'Show original');
      document.getElementById('draft-original')?.toggleAttribute('hidden', !ui.showOriginal);
      return;
    }
    case 'ai-draft-choice': case 'ai-draft-gap': {
      const field = document.getElementById('reply-body');
      if (!field) return;
      const index = Number(el.dataset.index);
      const aiText = claudeTextOf(field.closest('form').dataset.key);
      if (action === 'ai-draft-gap') {
        const gap = draftGaps(field.value, aiText)[index];
        field.focus();
        if (gap) field.setSelectionRange(gap.start, gap.end);
        return;
      }
      const choice = draftChoices(field.value, aiText)[index];
      if (!choice) return;
      field.value = chooseOption(field.value, index, el.dataset.option, aiText);
      field.focus();
      field.setSelectionRange(choice.start + el.dataset.option.length, choice.start + el.dataset.option.length);
      syncReplyBox(field);
      return;
    }
    case 'reply-copy': {
      const m = getRecord('message', id);
      const text = document.getElementById('reply-body')?.value || '';
      if (!text.trim()) throw new Error('Write a reply first.');
      const open = unfinishedParts(text, claudeTextOf(draftKeyOf(m)));
      if (open.length) return confirmUnfinished(open, { submit: 'Copy anyway', then: () => copyReply(m, text) });
      return copyReply(m, text);
    }
    case 'action-detail': {
      const r = getRecord('action', id);
      if (r.data.state === 'prepared') return reviewAction({ actionId: r.id, workspaceId: r.workspaceId, nonce: r.data.nonce, account: r.data.account, review: r.data.review }, { sourceId: r.data.sourceId || null });
      return openModal({ title: 'Action outcome', body: `${badge(r.data.state, 'warning')}<p class="ws-modal-text">${e(r.data.message || 'This action was interrupted. Check Outlook or Teams before trying again.')}</p>`, submit: null, cancel: 'Close', size: 'sm' });
    }

    // Commitments & notes
    // Today's checkbox: done, or back to To do.
    case 'commitment-toggle': return saveTask({ mutate }, tasksOf(snap()).find(r => r.id === id), { id, status: el.checked ? 'done' : 'todo' });
    case 'local-delete': return mutate('local_delete', { kind: el.dataset.kind, id });

    // Rules, schedules, jobs, notifications, data
    case 'rule-new': return ruleDialog();
    case 'schedule-new': return scheduleDialog();
    case 'schedule-delete': return mutate('schedule_delete', { id });
    case 'job-cancel': return mutate('job_cancel', { id });
    case 'job-retry': return mutate('job_retry', { id });
    case 'notification-permission': return mutate('notification_permission');
    case 'notification-test': await mutate('notification_test'); return toast('Test reminder queued. Check Notification Center.');
    case 'export': {
      const result = await store.query('export');
      const url = URL.createObjectURL(new Blob([JSON.stringify(result, null, 2)], { type: 'application/json' }));
      const a = document.createElement('a');
      a.href = url;
      a.download = 'codemie-workspace-export.json';
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      return;
    }
    default:
      throw new Error('This action is not available. Refresh the view and try again.');
  }
}

async function submitForm(form) {
  const f = new FormData(form);
  switch (form.dataset.form) {
    case 'commitment-add': {
      const text = String(f.get('text') || '').trim();
      if (!text) return form.querySelector('[name=text]').focus();
      await saveTask({ mutate }, null, { text, owner: 'You', due: f.get('due') || null, status: 'todo' });
      root.querySelector('[data-form=commitment-add] [name=text]')?.focus();
      return;
    }
    case 'task-quick': return tasksUi.quickAdd(form.dataset.col, Object.fromEntries(f));
    case 'today-layout-save':
      form.closest('details')?.removeAttribute('open');
      return todayUi.handle('today-layout-save', { dataset: { name: String(f.get('name') || '') } });
    case 'meeting-notes': case 'meeting-task': return meetingsUi.submit(form, f);
    case 'plugin-addresses': case 'plugin-setting': return pluginsUi.submit(form, f);
    case 'time-zone': await mutate('settings_update', { timeZone: String(f.get('timeZone')).trim() }); return toast('Time zone saved.', 'success');
    case 'quiet-hours': await mutate('settings_update', { quietStart: f.get('quietStart'), quietEnd: f.get('quietEnd') }); return toast('Quiet hours saved.', 'success');
    case 'mail-signature': await mutate('settings_update', { mailSignature: String(f.get('mailSignature') || '') }); return toast('Signature saved.', 'success');
    case 'registration':
      return confirmModal({ title: 'Change application registration?', text: 'You will need to sign in to Microsoft again.', confirm: 'Save and sign out', onConfirm: () => mutate('settings_update', { clientId: String(f.get('clientId')).trim(), tenant: String(f.get('tenant')).trim() }) });
    case 'reply': {
      const id = form.dataset.id;
      const key = form.dataset.key || id;
      // A re-render can replace the form mid-request; never prepare two sends for one reply.
      if (replyInFlight.has(key)) return undefined;
      if ([...sending.values()].some(w => w.sourceId === id)) return toast('Your reply is on its way.', 'info');
      const body = String(f.get('body') || '');
      const open = unfinishedParts(body, claudeTextOf(key));
      if (open.length) return confirmUnfinished(open, { submit: 'Review anyway', then: () => prepareReply(id, body) });
      replyInFlight.add(key);
      try {
        return await prepareReply(id, body);
      } finally {
        replyInFlight.delete(key);
      }
    }
    default: return undefined;
  }
}

async function prepareReply(id, body) {
  const m = getRecord('message', id);
  if (!body.trim()) throw new Error('Write a reply first.');
  const mail = m.data.channel === 'mail';
  // Reply all / Reply to sender goes along only when the person chose it; native decides otherwise.
  const chosen = mail && state.replyAllChoice?.id === id ? { replyAll: state.replyAllChoice.all === true } : {};
  // The draft is kept and the review prepared back to back: the store sends both, then reads once.
  // A review that was prepared opens even when keeping the draft failed.
  const [saved, prepared] = await Promise.allSettled([
    mutate('draft_save', { text: body, sourceId: id, sourceRevision: m.revision }),
    mutate('action_prepare', { kind: mail ? 'mail_reply' : 'chat_reply', sourceId: id, body, ...chosen }),
  ]);
  if (prepared.status === 'rejected') throw prepared.reason;
  if (saved.status === 'rejected') toast('Your reply was not kept as a draft, but its review is ready.', 'info');
  const key = draftKeyOf(m);
  return reviewAction(prepared.value, { sourceId: id, onSent: () => {
    // Once the reply is sent there is nothing left to restore, and the box no longer offers it.
    if (state.drafts[key]) state.drafts[key].restore = null;
    const field = document.getElementById('reply-body');
    if (field && field.closest('form')?.dataset.key === key && field.value.trim() === body.trim()) {
      field.value = '';
      syncReplyBox(field);
    }
  } });
}

// ---------------------------------------------------------------- events

// The Meetings list: right-click a row for its menu (Open, Hide, Show in calendar), kept inside
// the window; a click anywhere but an action closes it (an action closes it by itself).
document.addEventListener('contextmenu', ev => {
  const row = ev.target.closest?.('#workspace-app .ws-mtg-row[data-id]');
  if (!row || !meetingsUi) return;
  ev.preventDefault();
  const x = Math.max(8, Math.min(ev.clientX, window.innerWidth - 280));
  const y = Math.max(8, Math.min(ev.clientY, window.innerHeight - 180));
  meetingsUi.contextMenu(row.dataset.id, x, y).catch(fail);
});
document.addEventListener('click', ev => {
  if (!state.meetings.rowMenu || ev.target.closest?.('.ws-mtg-rowmenu')) return;
  state.meetings.rowMenu = null;
  // After the click's own action and default (a menu opening, a switch) have run.
  setTimeout(() => render().catch(fail), 0);
});

document.addEventListener('click', async ev => {
  const el = ev.target.closest('[data-action]');
  if (!el || !el.closest('#workspace-app,.ws-modal,#cm-sheet-host')) return;
  if (el.matches('input[type=checkbox],input[type=radio],select')) return;
  ev.preventDefault();
  if (el.disabled) return;
  const keepFocus = KEEP_FOCUS.has(el.dataset.action);
  if (!keepFocus) el.disabled = true;
  try {
    await handle(el.dataset.action, el, ev);
  } catch (err) {
    fail(err);
  } finally {
    el.disabled = false;
  }
});

document.addEventListener('change', async ev => {
  const el = ev.target;
  // Where the control is, read now: a field that changes as its panel closes (the task drawer on
  // Escape or Close) is gone from the page by the time the CodeMie check below answers.
  const inApp = !!el.closest?.('#workspace-app');
  try {
    if (el.closest?.('#workspace-app,.ws-modal,#cm-sheet-host') && await codemie.change(el)) return;
    if (el.matches('[data-action]') && (el.type === 'checkbox' || el.tagName === 'SELECT') && (el.closest('#workspace-app,.ws-modal') || (el.dataset.action.startsWith('rec-') && el.closest('#cm-sheet-host')))) {
      await handle(el.dataset.action, el);
    } else if (el.dataset?.change && inApp) {
      // Fields that save when they change (the task drawer's title, due date and notes).
      await handle(el.dataset.change, el);
    } else if (el.dataset?.make && inApp) {
      meetingsUi?.input(el);
    }
  } catch (err) {
    fail(err);
    await render();
  }
});

// Settings → Replies: drag a voice row to reorder it (the bottom rows stay put).
{
  let from = null;
  const rowOf = ev => ev.target.closest?.('.ws-voice-row');
  document.addEventListener('dragstart', ev => {
    const row = rowOf(ev);
    if (!row?.draggable) return;
    from = Number(row.dataset.index);
    ev.dataTransfer.effectAllowed = 'move';
    ev.dataTransfer.setData('text/plain', String(from));
  });
  document.addEventListener('dragover', ev => {
    if (from !== null && rowOf(ev)) ev.preventDefault();
  });
  document.addEventListener('drop', ev => {
    const row = rowOf(ev);
    if (from === null || !row) return;
    ev.preventDefault();
    const [a, b] = [from, Number(row.dataset.index)];
    from = null;
    voiceUi.move(a, b).catch(fail);
  });
  document.addEventListener('dragend', () => { from = null; });
}

document.addEventListener('submit', async ev => {
  const form = ev.target.closest('form[data-form]');
  if (!form || !form.closest('#workspace-app')) return;
  ev.preventDefault();
  const buttons = [...form.querySelectorAll('button[type=submit]')];
  buttons.forEach(b => { b.disabled = true; });
  try {
    await submitForm(form);
  } catch (err) {
    fail(err);
  } finally {
    buttons.forEach(b => { b.disabled = false; });
  }
});

document.addEventListener('input', ev => {
  if (codemie.input(ev.target)) return;
  // A list's find box (the workflow editor's chats): rows that don't match hide; ticked rows stay.
  if (ev.target.matches?.('[data-filter-list]')) {
    const list = document.getElementById(ev.target.getAttribute('aria-controls'));
    const q = ev.target.value.trim().toLowerCase();
    for (const row of list?.querySelectorAll('[data-filter-text]') || []) row.hidden = !!q && !row.dataset.filterText.includes(q) && !row.querySelector('input:checked');
    return;
  }
  if (ev.target.name === 'auto-chat') {
    const box = ev.target.closest('.ws-auto-chats');
    const n = box?.querySelectorAll('input[name="auto-chat"]:checked').length || 0;
    const count = box?.querySelector('[data-chats-count]');
    if (count) count.textContent = n ? `${n} chosen` : 'None chosen';
    return;
  }
  if (ev.target.matches?.('[data-settings-find]') && !ev.isComposing) {
    state.settingsQuery = ev.target.value;
    render().catch(fail);
    return;
  }
  if (ev.target.id === 'inbox-search') {
    state.search = ev.target.value;
    clearTimeout(searchTimer);
    const pos = ev.target.selectionStart;
    searchTimer = setTimeout(async () => {
      state.selectedMessage = null;
      await render();
      const input = document.getElementById('inbox-search');
      input?.focus();
      input?.setSelectionRange(pos, pos);
    }, 220);
  }
  if (ev.target.id === 'tasks-search' || ev.target.id === 'tasks-archive-search') {
    const id = ev.target.id;
    if (id === 'tasks-search') state.tasks.filters.q = ev.target.value;
    else state.tasks.archiveQ = ev.target.value;
    clearTimeout(taskSearchTimer);
    const pos = ev.target.selectionStart;
    taskSearchTimer = setTimeout(async () => {
      await render();
      const input = document.getElementById(id);
      input?.focus();
      input?.setSelectionRange(pos, pos);
    }, 220);
  }
  if (ev.target.id === 'analytics-search') {
    state.analytics.q = ev.target.value;
    clearTimeout(analyticsSearchTimer);
    const pos = ev.target.selectionStart;
    analyticsSearchTimer = setTimeout(async () => {
      state.analytics.shown = SESSIONS_PAGE;
      await render();
      const input = document.getElementById('analytics-search');
      input?.focus();
      input?.setSelectionRange(pos, pos);
    }, 220);
  }
  if (ev.target.id === 'meetings-search' || ev.target.id === 'meeting-transcript-search') {
    const which = ev.target.id;
    if (which === 'meetings-search') state.meetings.q = ev.target.value;
    else state.meetings.tq = ev.target.value;
    clearTimeout(meetingSearchTimer);
    const pos = ev.target.selectionStart;
    meetingSearchTimer = setTimeout(async () => {
      await render();
      const input = document.getElementById(which);
      input?.focus();
      input?.setSelectionRange(pos, pos);
    }, 220);
  }
  if (ev.target.id === 'today-gallery-search') {
    const value = ev.target.value;
    clearTimeout(gallerySearchTimer);
    gallerySearchTimer = setTimeout(() => todayUi.handle('today-gallery-search', { dataset: {}, value }).catch(fail), 150);
  }
  if (meetingsUi?.input(ev.target)) return;
  if (meetingsSettingsUi?.input(ev.target)) return;
  if (automationsUi?.input(ev.target)) return;
  if (ev.target.id === 'reply-body') syncReplyBox(ev.target);
  if (ev.target.id === 'auto-prompt') {
    const count = ev.target.closest('form')?.querySelector('[data-auto-count]');
    if (count) count.textContent = `${ev.target.value.length.toLocaleString('en-US')} / 4,000`;
  }
  if (ev.target.id === 'draft-revise') {
    const key = ev.target.closest('form')?.dataset.key;
    if (key) draftUi(key).reviseText = ev.target.value;
  }
  if (ev.target.id === 'draft-instructions' && state.draftPopover) {
    state.draftPopover.instructions = ev.target.value;
    const count = document.querySelector('[data-draft-count]');
    if (count) count.textContent = ev.target.value.length ? `${ev.target.value.length.toLocaleString('en-US')} / 1,000` : 'Optional';
  }
  if (ev.target.id === 'today-note') {
    clearTimeout(noteTimer);
    const label = document.getElementById('note-state');
    if (label) label.textContent = 'Editing…';
    const el = ev.target;
    noteTimer = setTimeout(() => saveNote(el), 900);
  }
});

// The draft options popover: Esc closes it, ⌘↵ drafts, Tab stays inside it.
document.addEventListener('keydown', ev => {
  const pop = state.draftPopover && document.getElementById('draft-options');
  if (!pop || modalOpen() || sheetOpen()) return;
  if (ev.key === 'Escape') {
    ev.preventDefault();
    ev.stopPropagation();
    closeDraftPopover();
  } else if (ev.key === 'Enter' && (ev.metaKey || ev.ctrlKey)) {
    ev.preventDefault();
    pop.querySelector('[data-action="ai-draft"]')?.click();
  } else if (ev.key === 'Tab') {
    const focusable = [...pop.querySelectorAll('button:not(:disabled),textarea,input')].filter(x => x.offsetParent !== null);
    const first = focusable[0];
    const last = focusable.at(-1);
    if (!pop.contains(document.activeElement)) {
      ev.preventDefault();
      first?.focus();
    } else if (ev.shiftKey && document.activeElement === first) {
      ev.preventDefault();
      last?.focus();
    } else if (!ev.shiftKey && document.activeElement === last) {
      ev.preventDefault();
      first?.focus();
    }
  }
}, true);

document.addEventListener('mousedown', ev => {
  if (ev.button === 0) pressing = true;
  if (state.draftPopover && !ev.target.closest('#draft-options, [data-action="ai-draft-options"]')) closeDraftPopover(false);
}, true);
// The click lands first; the updates held while the button was down render after it.
const released = () => {
  if (!pressing) return;
  pressing = false;
  setTimeout(() => { if (heldRender && !taskDrag) flushHeldRender(); }, 0);
};
document.addEventListener('mouseup', released, true);
window.addEventListener('blur', released);
document.addEventListener('dragstart', released, true);
window.addEventListener('resize', placeDraftPopover);
window.addEventListener('resize', measureToday);
window.addEventListener('resize', () => refitMailFrames(root));
document.addEventListener('scroll', placeDraftPopover, true);
// A long transcript draws the chunks the person scrolls to, once a frame.
let transcriptFrame = 0;
const followTranscripts = () => {
  if (transcriptFrame || !root.querySelector('.ws-mtg-lines-win')) return;
  transcriptFrame = requestAnimationFrame(() => {
    transcriptFrame = 0;
    transcripts.scrolled(root);
  });
};
document.addEventListener('scroll', followTranscripts, true);
window.addEventListener('resize', followTranscripts);
// Tab into a long transcript's last drawn button: the next chunk is drawn, so Tab goes on there.
document.addEventListener('focusin', ev => transcripts.focused(ev.target));
// Enter in "What should change?" revises the draft, as its Revise button does.
document.addEventListener('keydown', ev => {
  if (ev.key !== 'Enter' || ev.isComposing || ev.target?.id !== 'draft-revise') return;
  ev.preventDefault();
  ev.target.closest('.ws-draft-revise')?.querySelector('.ws-draft-revise-row [data-action="ai-draft-revise"]')?.click();
});

/** The Inbox lane strip: marks which side has hidden lanes (for the fade and the ‹ › buttons) and,
 *  after a render that changed the lane, brings the selected lane into view. */
let revealedLane = null;
function syncLaneEdges(reveal = false) {
  const strip = root.querySelector('.ws-lanes-strip');
  const lanes = strip?.querySelector('.ws-lanes');
  if (!lanes) return;
  // Only when the lane changed (or the strip first shows): the user's own scrolling is left alone.
  if (reveal && revealedLane !== state.lane) {
    revealedLane = state.lane;
    const on = lanes.querySelector('[aria-selected=true]');
    if (on && (on.offsetLeft < lanes.scrollLeft || on.offsetLeft + on.offsetWidth > lanes.scrollLeft + lanes.clientWidth)) {
      lanes.scrollLeft = on.offsetLeft - (lanes.clientWidth - on.offsetWidth) / 2;
    }
  }
  strip.classList.toggle('ws-more-left', lanes.scrollLeft > 2);
  strip.classList.toggle('ws-more-right', lanes.scrollLeft + lanes.clientWidth < lanes.scrollWidth - 2);
}
document.addEventListener('scroll', ev => { if (ev.target?.matches?.('.ws-inbox-head .ws-lanes')) syncLaneEdges(); }, true);
window.addEventListener('resize', () => syncLaneEdges());
// A mouse wheel turns vertically: over the lane strip it scrolls the strip sideways instead.
document.addEventListener('wheel', ev => {
  const lanes = ev.target.closest?.('.ws-inbox-head .ws-lanes');
  if (!lanes || lanes.scrollWidth <= lanes.clientWidth || Math.abs(ev.deltaX) > Math.abs(ev.deltaY)) return;
  ev.preventDefault();
  lanes.scrollLeft += ev.deltaY;
}, { passive: false });

// ⋯ and the other ws-menu menus: one open at a time; a click anywhere else closes it, and so
// does Escape, which puts focus back on its button.
document.addEventListener('toggle', ev => {
  const menu = ev.target;
  if (!menu.matches?.('details.ws-menu') || !menu.open) return;
  for (const other of document.querySelectorAll('details.ws-menu[open]')) if (other !== menu) other.removeAttribute('open');
  // The Record menu opened: its one-time hint goes, now and for good.
  if (menu.dataset.menu === 'rec-mic' && recordingUi?.menuOpened()) for (const el of document.querySelectorAll('.rec-hint')) el.remove();
  keepMenuKeys();
}, true);
document.addEventListener('click', ev => {
  for (const menu of document.querySelectorAll('details.ws-menu[open]')) if (!menu.contains(ev.target)) menu.removeAttribute('open');
}, true);
// Today's "+ Add task" row: opened by the person (a click or a key), its field takes focus. Not on
// the toggle a render's reopening fires, which would pull focus away from wherever it is.
document.addEventListener('click', ev => {
  const row = ev.target.closest?.('details.ws-task-add > summary');
  if (row && !row.parentElement.open) setTimeout(() => row.parentElement.querySelector('input[name="text"]')?.focus(), 0);
});
document.addEventListener('keydown', ev => {
  if (ev.key !== 'Escape' || ev.isComposing || ev.target?.closest?.('.ws-term')) return;
  const menu = document.querySelector('details.ws-menu[open]');
  if (!menu || (modalOpen() && !menu.closest('.ws-modal'))) return;
  ev.preventDefault();
  ev.stopImmediatePropagation();
  menu.removeAttribute('open');
  menu.querySelector('summary')?.focus();
}, true);
// Over a plugin's page an open menu has the keyboard, or Escape would go to the page: a frame that
// had it, or takes it by script, gives it back (heard on the window's `blur`, below). Tab out of the
// menu into the page closes the menu.
let tabbedAt = -Infinity;
document.addEventListener('keydown', ev => { if (ev.key === 'Tab') tabbedAt = performance.now(); }, true);
function keepMenuKeys() {
  const menu = root.querySelector('details.ws-menu[open]');
  if (!menu || modalOpen() || sheetOpen() || !document.activeElement?.matches?.('iframe[data-plugin-frame]')) return;
  if (performance.now() - tabbedAt < 1000) return menu.removeAttribute('open');
  focusInPluginFrame = document.hasFocus();
  menu.querySelector('summary')?.focus({ preventScroll: true });
}

// Tasks: Escape closes quick add, then the drawer; Enter adds a quick task or leaves the drawer's
// title or typed due date (which then saves).
document.addEventListener('keydown', ev => {
  if (!ready || !['tasks', 'meetings'].includes(state.route) || modalOpen() || sheetOpen() || ev.metaKey || ev.ctrlKey || ev.altKey) return;
  const field = document.activeElement?.closest?.('#workspace-app') ? document.activeElement : null;
  if (ev.key === 'Enter' && !ev.isComposing && ev.keyCode !== 229 && field?.dataset?.commit) {
    ev.preventDefault();
    field.blur();
    return;
  }
  if (state.route === 'meetings') {
    // Escape leaves the document editor (asking first when the edit isn't saved).
    if (ev.key === 'Escape' && !ev.isComposing && field?.id === 'meeting-doc-editor' && state.meetings.editing) {
      ev.preventDefault();
      meetingsUi.handle('doc-edit-cancel', { dataset: { id: state.meetings.editing.meetingId, doc: state.meetings.editing.docId } }).catch(fail);
    }
    return;
  }
  // A drawer field being edited saves (on its change or when it is left) before the drawer closes.
  if (ev.key === 'Escape' && (field?.dataset?.change || field?.dataset?.commit)) field.blur();
  tasksUi.key(ev).catch(fail);
});

// Automations: Escape closes the Thread Inspector (an open menu has closed first, above).
document.addEventListener('keydown', ev => {
  if (!ready || state.route !== 'automations' || modalOpen() || sheetOpen()) return;
  automationsUi.key(ev).catch(fail);
});

// Analytics: Escape closes the session drawer (an open menu has closed first, above).
document.addEventListener('keydown', ev => {
  if (!ready || state.route !== 'analytics' || modalOpen() || sheetOpen()) return;
  analyticsUi.key(ev).catch(fail);
});

// Settings › Meetings: Enter saves a typed field (a rule's text, a column name, a file path) by
// leaving it, as on the Tasks page. A Markdown editor keeps Enter for new lines.
document.addEventListener('keydown', ev => {
  if (!ready || state.route !== 'settings' || modalOpen() || sheetOpen() || ev.metaKey || ev.ctrlKey || ev.altKey) return;
  const field = document.activeElement?.closest?.('#workspace-app') ? document.activeElement : null;
  if (ev.key === 'Enter' && !ev.isComposing && ev.keyCode !== 229 && field?.tagName === 'INPUT' && field.dataset.commit) {
    ev.preventDefault();
    field.blur();
  }
});

// Today: ⌘Z undoes the last layout change and ⇧⌘Z redoes it, outside text fields, as the edit
// bar's Undo and Redo do (locked, they say so instead).
document.addEventListener('keydown', ev => {
  if (!ready || state.route !== 'today' || modalOpen() || sheetOpen() || editing() || ev.altKey || !(ev.metaKey || ev.ctrlKey) || keyLetter(ev) !== 'z') return;
  ev.preventDefault();
  todayUi.handle(ev.shiftKey ? 'today-redo' : 'today-undo').catch(fail);
});

// A field that saves when it is left (the drawer's typed due date): one save, with what it holds.
document.addEventListener('focusout', ev => {
  const el = ev.target;
  if (!el.dataset?.commit || !el.closest?.('#workspace-app')) return;
  handle(el.dataset.commit, el).catch(err => {
    fail(err);
    render().catch(() => {});
  });
});

document.addEventListener('keydown', ev => {
  if (!ready || modalOpen() || sheetOpen() || editing() || state.draftPopover || ev.metaKey || ev.ctrlKey || ev.altKey) return;
  if (state.route === 'calendar') {
    const keys = { t: () => setCalendar(todayDate()), ArrowLeft: () => stepCalendar(-1), ArrowRight: () => stepCalendar(1), d: () => setCalendar(state.calendarDate, 'day'), w: () => setCalendar(state.calendarDate, 'week'), m: () => setCalendar(state.calendarDate, 'month'), a: () => setCalendar(state.calendarDate, 'agenda') };
    // ←/→ on a divider, a section tab or a widget grip move that, not the week.
    if (ev.key.startsWith('Arrow') && ev.target.closest?.('.ws-split, [role=tab], .ws-tile-grip')) return;
    if (keys[ev.key]) {
      ev.preventDefault();
      keys[ev.key]().catch(fail);
    }
  } else if (state.route === 'meetings') {
    meetingsUi.key(ev).catch(fail);
  } else if (state.route === 'inbox' && ['ArrowDown', 'ArrowUp', 'j', 'k'].includes(ev.key)) {
    const rows = [...root.querySelectorAll('.ws-inbox-row')];
    if (!rows.length) return;
    const index = rows.findIndex(r => r.dataset.id === state.selectedMessage);
    const next = rows[Math.min(rows.length - 1, Math.max(0, index + (['ArrowDown', 'j'].includes(ev.key) ? 1 : -1)))];
    ev.preventDefault();
    selectMessage(next.dataset.id).catch(fail);
  }
});

// ---------------------------------------------------------------- live time

function tick() {
  if (!ready || !store.get()) return;
  const zone = snap().settings.timeZone;
  const p = zonedParts(Date.now(), zone);
  const nowMin = p.hour * 60 + p.minute;
  root.querySelectorAll('[data-now-line]').forEach(line => {
    const start = Number(line.dataset.startHour) * 60;
    line.style.top = `${(((nowMin - start) / 60) * Number(line.dataset.hourHeight)).toFixed(1)}px`;
  });
}

let minuteTimer;
function scheduleMinuteRender() {
  clearTimeout(minuteTimer);
  minuteTimer = setTimeout(async () => {
    if (ready && ['today', 'calendar', 'automations', 'meetings', 'analytics'].includes(state.route) && !modalOpen() && !editing()) await render().catch(() => {});
    scheduleMinuteRender();
  }, 60_000 - (Date.now() % 60_000) + 50);
}

// ---------------------------------------------------------------- notifications

function flushNotification() {
  if (deferredNotification && !modalOpen() && !legacyModule?.legacyToolsBusy()) {
    const next = deferredNotification;
    deferredNotification = null;
    queueMicrotask(() => openNotification(next).catch(fail));
  }
}

async function openNotification(payload) {
  if (modalOpen() || legacyModule?.legacyToolsBusy()) {
    deferredNotification = payload;
    toast('Finish your current dialog to open this notification.');
    return;
  }
  await savePendingNote();
  const select = notificationWorkspaceToSelect(payload, snap().settings.activeWorkspace);
  if (select) await mutate('workspace_select', { id: select });
  await store.refresh();
  if (payload.itemId) {
    const m = getRecord('message', payload.itemId);
    if (m) {
      Object.assign(state, { lane: m.data.lane || 'critical', channel: 'all', search: '', showArchived: m.data.lifecycle === 'archived', showSnoozed: m.data.snoozedUntil > Date.now() / 1000 });
      state.selectedMessage = m.id;
      state.selectedKey = messageKey(m);
    }
    return route('inbox');
  }
  if (payload.eventId) {
    await route('calendar');
    return eventDialog(getRecord('event', payload.eventId));
  }
  // Notes made by themselves (and anything else about a meeting): the meeting.
  if (payload.meetingId) return meetingsUi.open(payload.meetingId, 'notes');
  // Tasks due today, and the menu bar's count rows: an Inbox lane or the Tasks Due filter.
  const target = applyOpenTarget(state, payload);
  if (target) return route(target);
  // A new version of Connect or the CLI: Inbox → Decisions.
  if (payload.route === 'decisions') {
    Object.assign(state, { lane: 'decisions', selectedMessage: null });
    return route('inbox');
  }
  // A reply held for approval: the approval. An automation's result or failure: its run, open
  // in the Run log.
  const run = notificationTarget(payload);
  if (run?.approvalId) return automationsUi.openApproval(run.approvalId);
  if (run) return automationsUi.openRun(run.expanded[0], run.filter);
  return route('settings', 'activity');
}

// ---------------------------------------------------------------- recovery

let recovering = null;
// What the page shows: the `storage_status` result, the failing call's message (`cause`) and
// `restarting` once a restart was accepted.
let recoveryView = null;
let recoveryDeferred = false;
// The invoke watcher and the caller's catch both see the same failure: it is handled once.
const firstStorageReport = firstReport();

// The data folder can't be used (DESIGN 8): the workspace gives way to the recovery page until
// Connect restarts. A setup running in the CodeMie tools keeps its screen; one toast says why,
// and the page opens on the next failing call once the setup is done.
function showRecovery(err) {
  if (recovering) return recovering;
  if (!firstStorageReport(err)) return undefined;
  if (codemie.busy()) {
    if (!recoveryDeferred) toast(err?.message || String(err), 'error');
    recoveryDeferred = true;
    return undefined;
  }
  ready = false;
  recovering = (async () => {
    document.querySelectorAll('.ws-modal[open]').forEach(d => d.close());
    const status = await invoke('storage_status').catch(() => null);
    recoveryView = { ...status, cause: err?.message || '' };
    renderRecovery();
  })();
  return recovering;
}

function renderRecovery() {
  // Plugin frames lie in their own layer above the page: none may stay over the recovery card.
  pluginHost?.show(null);
  // Nor may the CodeMie setup sheet: it closes (stopping a setup that waits on the person).
  codemie.closeSheet().catch(() => {});
  document.querySelector('#cm-sheet-host .cm-sheet')?.remove();
  document.querySelector('.ws-plugin-layer')?.removeAttribute('inert');
  root.inert = false;
  coverPlugins();
  root.dataset.route = 'recovery';
  root.innerHTML = recoveryPage(recoveryView);
}

// Native accepted the restart and Connect is about to exit: the actions stay disabled.
async function restartWith(command) {
  await invoke(command);
  recoveryView = { ...recoveryView, restarting: true };
  renderRecovery();
}

async function recoveryAction(action) {
  if (recoveryView?.restarting) return;
  if (action === 'recovery-retry') return restartWith('app_relaunch');
  if (action === 'recovery-choose') return dataFlow.open({ recovery: true, info: { dataRoot: recoveryView?.dataRoot } });
  if (action === 'recovery-default') {
    const where = recoveryView?.defaultRoot ? `its default folder (${recoveryView.defaultRoot})` : 'its default folder';
    return confirmModal({
      title: 'Use the default folder?',
      text: `Connect will restart with the data in ${where}. Nothing is moved or deleted. ${USE_DEFAULT_WARNING}`,
      confirm: 'Use the default folder',
      initialFocus: 'cancel', guard: true,
      onConfirm: () => restartWith('data_location_use_default'),
    });
  }
  if (action === 'recovery-tools') {
    root.classList.add('hidden');
    legacy.classList.remove('hidden');
    legacyModule = await import('../renderer.js');
    await legacyModule.initLegacyTools();
  }
}

// ---------------------------------------------------------------- data location

let storageLoads = 0;
const generalTabOpen = () => state.route === 'settings' && state.settingsTab === 'general';

/** Reads where Connect keeps its data, for Settings → General. */
async function loadStorage() {
  const load = ++storageLoads;
  try {
    const info = await invoke('data_location_get');
    if (load !== storageLoads) return;
    Object.assign(state.storage, { info, error: '' });
  } catch (err) {
    if (load !== storageLoads) return;
    Object.assign(state.storage, { info: null, error: err?.message || String(err) });
  }
  if (generalTabOpen() && !modalOpen()) await render();
}

async function storageAction(action, el) {
  const info = state.storage.info;
  switch (action) {
    case 'data-refresh': return loadStorage();
    case 'data-copy-path':
      try {
        await navigator.clipboard.writeText(info.dataRoot);
        return toast('Folder path copied.', 'success');
      } catch {
        return toast(`Could not copy. The folder is ${info.dataRoot}`, 'error');
      }
    case 'data-reveal': return invoke('data_location_reveal', { which: el.dataset.which });
    case 'data-change': return dataFlow.open({ info });
    // Restarting or deleting is never the default button: Cancel has focus, and a click or Enter
    // in the first moments after the dialog opens does nothing.
    case 'data-default': return openModal({
      title: 'Use the default folder?', body: useDefaultBody(info), submit: 'Use the default folder and restart', size: 'md',
      initialFocus: 'cancel', guard: true,
      onSubmit: async () => {
        await invoke('data_location_use_default');
        state.storage.restarting = true;
      },
    });
    case 'data-remove-old': return openModal({
      title: 'Remove the old copy?', body: removeOldBody(info), submit: 'Remove old copy', variant: 'danger', size: 'md',
      initialFocus: 'cancel', guard: true,
      onSubmit: async () => {
        const { removedBytes } = await invoke('data_location_remove_old');
        toast(`Old copy removed. ${formatBytes(removedBytes)} freed.`, 'success');
        loadStorage().catch(fail);
      },
    });
    case 'data-choose': return dataFlow.choose();
    case 'data-back': return dataFlow.back();
    case 'data-cancel': return dataFlow.cancel();
    case 'data-restart': return dataFlow.restart();
    case 'data-quit': return dataFlow.quit();
    default: return undefined;
  }
}

// The change dialog (data-location-flow.js). Once the pointer names the new folder, the page
// behind it shows that Connect is restarting.
const dataFlow = createDataLocationFlow({
  invoke,
  onRestarting: flow => {
    if (flow.recovery) {
      recoveryView = { ...recoveryView, restarting: true };
      renderRecovery();
    } else {
      state.storage.restarting = true;
    }
  },
});

// ---------------------------------------------------------------- boot

/** "Check now": Rust checks Connect and the CLI at once, whatever its schedule says. The row says
 *  "Checking…" until it answers, then what it found or why it couldn't check. */
async function checkUpdates() {
  if (state.updatesChecking) return;
  Object.assign(state, { updatesChecking: true, updateStatus: '' });
  await render();
  try {
    state.updates = await invoke('updates_check', { force: true });
  } catch (err) {
    toast(err?.message || String(err), 'error');
  } finally {
    state.updatesChecking = false;
  }
  updatesChanged();
}

/** "Later" (`until`) or "Skip this version" (`skipVersion`) for an update item; Rust keeps it. */
async function deferUpdate(key, { until = null, skipVersion = null }) {
  state.updates = await invoke('updates_defer', { key, until, skipVersion });
  updatesChanged();
}

/** The update state moved: the bell, the Settings dot, Decisions and Settings → Updates follow,
 *  unless the person is in a dialog or typing (the next render brings it). */
function updatesChanged() {
  if (!ready || modalOpen()) return;
  if (state.draftPopover || taskDrag || layoutDrag || pressing) {
    heldRender = true;
    return;
  }
  if (!editing()) render().catch(fail);
}

/** Says how Connect's own update goes in Settings → Updates' row and its Decisions row. */
function showUpdateStatus(text) {
  state.updateStatus = text;
  const shown = (state.route === 'settings' && state.settingsTab === 'updates') || (state.route === 'inbox' && state.lane === 'decisions');
  if (shown && !modalOpen()) render().catch(fail);
}

/** Downloads and installs the newest Connect, then restarts. Rust refuses first when this copy
 *  isn't signed, the update runs already or CodeMie tools are installing, and holds its own flag
 *  while it works. A CodeMie install started meanwhile ends before the restart: Rust says so
 *  with a `message` instead of a percent. */
async function installAppUpdate() {
  // Never a second download beside the first, and never `updateBusy` cleared under it.
  if (state.updateBusy) return;
  const version = newerApp(state.updates);
  state.updateBusy = true;
  showUpdateStatus(`Downloading ${version}…`);
  try {
    const bridge = await import('../runner-bridge.js');
    await bridge.updater.downloadAndInstall(crypto.randomUUID(), p => {
      if (typeof p?.message === 'string') return showUpdateStatus(p.message);
      const percent = Math.max(0, Math.min(100, Math.floor(Number(p?.percent) || 0)));
      showUpdateStatus(percent >= 100 ? 'Installing…' : `Downloading ${version} · ${percent}%`);
    });
    // Not reached in the app: a successful install ends the process (Rust's `restart_when_free`).
    await bridge.updater.restartApp();
  } catch (err) {
    // Install is offered again beside the reason.
    state.updateBusy = false;
    showUpdateStatus(err?.message || String(err));
    throw err;
  }
}

// Set at the end of boot: What's new is decided from then on.
let whatsNewDue = false;

/** After an update, once: the notes of the release that runs now, from the manifest the last
 *  check read ("What's new"). A version with no notes there shows nothing and isn't looked at
 *  again. Time references in the notes stay text (in a meeting's notes they open the transcript).
 *  Nothing is decided before the update state is read (when `updates_status` failed at boot,
 *  `updates:changed` brings it) or over another dialog; it is decided again with the next change. */
function showWhatsNew() {
  const version = state.appVersion;
  if (!whatsNewDue || !version || !state.updates || modalOpen()) return;
  if (localPref('codemie.app.whatsNewShown', null) === version) return;
  const app = state.updates.app;
  if (app?.latest === version) whatsNewSheet(app);
  setLocalPref('codemie.app.whatsNewShown', version);
}

/** The "What's new" sheet for the release the last check read (`app.latest`), when it has notes. */
function whatsNewSheet(app) {
  const notes = typeof app?.notes === 'string' ? app.notes.trim() : '';
  if (!notes) return;
  const html = renderMarkdown(notes).replace(/<button type="button" class="ws-md-ts"[^>]*>([^<]*)<\/button>/g, '$1');
  openModal({ title: `What's new in CodeMie Connect ${app.latest}`, size: 'md', body: `<article class="ws-md ws-md-compact ws-whats-new">${html}</article>`, submit: 'Close', cancel: '' });
}

async function boot() {
  if (!invoke) {
    root.innerHTML = '<div class="ws-error-page"><h1>Open CodeMie Connect</h1><p>This is the desktop application interface. Native storage and integrations are available in the app.</p></div>';
    return;
  }
  root.innerHTML = `<div class="ws-loading" role="status"><span class="ws-spinner"></span>Opening your workspace…</div>`;
  const flags = await invoke('smoke_mode');
  if (flags.plugin === 'isolation') {
    const { runIsolationSmoke } = await import('../plugins/isolation-smoke.js');
    return runIsolationSmoke(invoke, { runId: flags.plugin_run_id });
  }
  // CODEMIE_PLUGIN_SMOKE=<marketplace folder>: the app boots as usual on the smoke's own data root,
  // then runs the marketplace smoke (ui/plugins/market-smoke.js) and quits.
  const marketSmoke = flags.plugin && flags.plugin !== 'isolation' ? flags.plugin : null;
  // CODEMIE_STATUS_SMOKE=status|live: the app boots as usual, then reports (status-smoke.js) and quits.
  const statusSmoke = ['status', 'live'].includes(flags.status) ? flags.status : null;
  if (flags.smoke || flags.probe) {
    root.classList.add('hidden');
    legacy.classList.remove('hidden');
    legacyModule = await import('../renderer.js');
    await legacyModule.initLegacyTools();
    return;
  }
  const hash = ['', ...location.hash.replace(/^#\/?/, '').split('/')];
  if (hash[1] === 'p' && PLUGIN_ID.test(hash[2] || '') && PLUGIN_ITEM.test(hash[3] || '')) {
    state.route = 'plugin';
    state.pluginPage = { id: hash[2], activity: hash[3], route: hash.slice(4).join('/') };
  } else if (hash[1] === 'boards' && PLUGIN_ID.test(hash[2] || '') && PLUGIN_ITEM.test(hash[3] || '')) {
    state.route = 'boards';
    state.pluginBoard = { id: hash[2], dashboard: hash[3] };
  } else {
    const target = parseHash(location.hash);
    if (target.route) state.route = target.route;
    // The hash's tab is shown in whichever section holds it.
    if (target.route === 'meetings') {
      if (target.meetingId) state.meetings.selected = target.meetingId;
      if (target.tab) {
        state.meetings.tab = target.tab;
        showDockTab('meetings', `mtg-${target.tab}`);
      }
    } else if (hash[2] && state.route === 'automations') showAutomationsTab(hash[2]);
    else if (state.route === 'settings' && ECHO_SETTINGS_SECTION.test(hash[2] || '')) {
      const m = ECHO_SETTINGS_SECTION.exec(hash[2]);
      state.settingsTab = 'plugins';
      state.pluginPath = { id: m[1], section: m[2] };
    } else if (hash[2]) state.settingsTab = settingsTabFor(hash[2]);
    if (state.route === 'settings' && hash[2] === 'plugins' && PLUGIN_ID.test(decodeURIComponent(hash[3] || ''))) {
      const section = decodeURIComponent(hash[4] || '');
      state.pluginPath = { id: decodeURIComponent(hash[3]), section: PLUGIN_ITEM.test(section) ? section : null };
    }
  }
  try {
    await store.refresh();
  } catch (err) {
    return showRecovery(err);
  }
  await bootWorkspace(store, snap());
  state.appVersion = await invoke('get_app_version').catch(() => '');
  // Connect's update schedule. Heard first: every change after that is sent, so a change heard
  // before the status answer is newer than it.
  let updatesHeard = false;
  await window.__TAURI__.event.listen('updates:changed', event => {
    updatesHeard = true;
    if (event?.payload) {
      state.updates = event.payload;
      showWhatsNew();
      updatesChanged();
    }
  });
  const updates = await invoke('updates_status').catch(() => null);
  if (!updatesHeard) state.updates = updates;
  // Plugin UIs: one sandboxed frame per enabled plugin with a client half, in a layer outside the
  // page the app redraws. A dev build may serve the frames from elsewhere (`pluginFrameBase`, the
  // browser E2E's stand-in for the connect-plugin scheme).
  const frameUrl = pluginUrls(flags.dev && typeof flags.pluginFrameBase === 'string'
    ? { address: `${flags.pluginFrameBase}{id}/` }
    : await invoke('plugins_request', { op: 'frames' }).catch(err => ({ why: err?.message || String(err) })));
  // The marketplace smoke keeps what the frames ask their host halves, and how it went.
  const smokeCalls = [];
  const smoke = marketSmoke ? await import('../plugins/market-smoke.js') : null;
  pluginHost = createPluginHost({
    invoke: smoke ? smoke.recordCalls(invoke, smokeCalls) : invoke,
    frameUrl,
    about: () => ({ name: 'CodeMie Connect', version: state.appVersion, engine: '1.0' }),
    theme: () => (document.documentElement.classList.contains('dark') ? 'dark' : 'light'),
    // A meeting's page is Echo's call page (`calls`) for plugins.
    whereNow: () => ({ view: state.route === 'meetings' && pluginCall ? 'calls' : state.route, section: state.route === 'settings' ? state.settingsTab : '', route: '' }),
    onChange: pluginsChanged,
    onGo: hash => { goHash(hash).catch(fail); },
    onNotice: (text, name) => toast(`${name}: ${text}`),
    onCopy: text => navigator.clipboard.writeText(text).then(() => toast('Copied.', 'success'), fail),
    onOpen: confirmPluginLink,
    confirmSkill: confirmPluginSkill,
    codemieDialogs: createCodemieDialogs({ openModal, canAsk: () => !recovering }),
    onSlots: () => { if (state.route === 'meetings') pluginsChanged(); },
    onCall: folder => openMeetingFolder(folder),
  }).mount(document.body);
  // Connect's terminal: Claude Code sessions (a plugin's "Ask the vault", a coding agent) in a
  // dock under the page, outside what the app redraws.
  terminalDock = createTerminalDock({
    invoke, listen: (name, fn) => window.__TAURI__.event.listen(name, fn), Terminal, FitAddon,
    confirmStop: confirmTerminalStop, toast, onLayout: terminalLayout,
  });
  terminalDock.mount(document.body).catch(() => {});
  lastPluginTheme = document.documentElement.classList.contains('dark') ? 'dark' : 'light';
  pluginsUi.loadInstalled().catch(() => {
    // Settings → Plugins says why; a plugin page opened at start says it isn't available.
    state.pluginsKnown = true;
    pluginsChanged();
  });
  if (snap().revision === 0) {
    const old = localPref('cm-theme', '');
    await store.mutate('settings_update', { theme: ['light', 'dark'].includes(old) ? old : 'system', timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC' });
  }
  onModalOpen(coverPlugins);
  onModalClose(() => {
    coverPlugins();
    if (modalOpen()) return;
    if (!editing()) render().catch(fail);
    flushNotification();
  });
  let lastPluginWidgetSig = '';
  const pluginWidgetSig = s => (s?.records || [])
    .filter(r => r.kind === 'plugin_widget')
    .map(r => `${r.id}:${r.revision}`)
    .sort()
    .join('|');
  lastPluginWidgetSig = pluginWidgetSig(snap());
  store.subscribe(result => {
    applyTheme(result.snapshot.settings.theme);
    // Another workspace is active: its own layer list is read before a toggle can save one.
    if (voiceUi?.follow(result.snapshot.settings.activeWorkspace) && ready && repliesTabOpen()) voiceUi.load().catch(fail);
    if (!ready) return;
    const nextWidgetSig = pluginWidgetSig(result.snapshot);
    if (nextWidgetSig !== lastPluginWidgetSig) {
      lastPluginWidgetSig = nextWidgetSig;
      if (state.route === 'boards' && !boardUi.state.refreshing) {
        boardUi.reload().catch(() => {});
      }
    }
    settleSends(result.snapshot);
    // Meeting Recorder turned recording on for the first time: Set up recording opens, once.
    recordingUi?.maybeSetUp(result.snapshot, recordingPrefs);
    // A recording started: its permissions say whether Teams' audio is heard (the amber problem).
    if (result.snapshot.recorder?.state === 'recording' && !state.recording.status) refreshRecording();
    // A run started, ended or was stored: the Run log reads its newest page again.
    automationsUi.snapshotChanged(result.snapshot)?.catch(() => {});
    // A draft that arrived for the open reply box is applied first, whatever is on screen.
    const arrived = applyArrivedDraft(result.snapshot);
    refreshEventDialog();
    if (modalOpen()) return;
    if (state.draftPopover || taskDrag || layoutDrag || pressing) {
      heldRender = true;
      return;
    }
    // While the user types a reply, only their own draft (its progress or result) re-renders
    // around the box; typing anywhere else waits for the next update.
    if (editing() && !(document.activeElement?.id === 'reply-body' && (arrived || draftSignature(result.snapshot) !== lastDraftSignature))) return;
    render();
  });
  state.calendarDate = todayDate();
  ready = true;
  recordingUi?.maybeSetUp(snap(), recordingPrefs);
  // CodeMie reads the CLI in the background; the workspace does not wait for it. The marketplace
  // smoke runs on its own data root and tests plugins only: it runs no CodeMie CLI command.
  // The status smoke says whether the first-launch sheet would open: the prefs before boot decide.
  const setupBefore = statusSmoke ? codemie.prefs() : null;
  const bootStarted = Date.now();
  let bootMs = null;
  const codemieBooted = marketSmoke ? null : codemie.boot().catch(fail).finally(() => { bootMs = Date.now() - bootStarted; });
  await render();
  if (aiTabOpen()) loadAi().catch(fail);
  if (repliesTabOpen()) voiceUi.open().catch(fail);
  else voiceUi?.load().catch(fail);
  if (generalTabOpen()) loadStorage().catch(fail);
  if (runLogOpen()) automationsUi.loadRuns().catch(fail);
  if (state.route === 'settings' && state.settingsTab === 'plugins') pluginsUi.load().catch(fail);
  if (state.route === 'analytics') analyticsUi.open().catch(fail);
  const listen = window.__TAURI__.event.listen;
  // A sync round emits one change per Graph request; read what changed about three times a second.
  // Every write announces its own change too: the write's own read, asked after that, brings it.
  let refreshTimer = null;
  let lastRefresh = 0;
  let heardAt = 0;
  const scheduleRefresh = () => {
    heardAt = performance.now();
    if (refreshTimer) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = null;
      lastRefresh = Date.now();
      store.refreshAfter(heardAt).catch(fail);
    }, refreshDelay(Date.now() - lastRefresh));
  };
  for (const name of ['workspace:changed', 'connection:changed']) await listen(name, scheduleRefresh);
  await listen('recording:live', event => liveHeard(event.payload || {}));
  // The tray's Record couldn't tell which call this is: the window asks.
  await listen('recording:choose', event => recordingUi?.choose(event.payload));
  // The plugin manager finished a reload: what loaded and what didn't (and why) is read again, so
  // frames, sidebar pages and "Didn’t load" follow without reopening Settings.
  // The snapshot is read again too, so its `features` follow a plugin turned on or off.
  await listen('plugins:reloaded', () => {
    if (recovering) return;
    pluginsUi.loadInstalled().catch(() => {});
    scheduleRefresh();
    // The reply sources may have changed: the layer list is read again.
    voiceUi?.forget();
    if (repliesTabOpen()) voiceUi.load().catch(fail);
  });
  await listen('workspace:quit-request', async () => {
    if (state.updateBusy) return toast('The update is in progress. Keep Connect open until it finishes.');
    if (legacyModule) await legacyModule.leaveLegacyTools();
    return codemie.onQuitRequest();
  });
  await listen('workspace:notification-open', event => openNotification(event.payload || {}).catch(fail));
  await listen('workspace:installer-settled', flushNotification);
  await listen('plugins:ask-address', event => askPluginAddress(event.payload || {}));
  // Files dropped on a plugin's page (its `ctx.onFileDrop`): Rust makes handles of that plugin's,
  // and the page gets those, never the paths. Not on Windows: there tasks and tiles are moved by the
  // browser's own drag and drop, and WebView2 has one or the other (`dragDropEnabled`).
  await listen('tauri://drag-drop', event => {
    const shown = pluginHost?.shown();
    const paths = Array.isArray(event.payload?.paths) ? event.payload.paths.filter(p => typeof p === 'string').slice(0, 50) : [];
    if (state.route !== 'plugin' || shown?.view !== 'activity' || !paths.length) return;
    invoke('plugins_request', { op: 'frame_files', data: { id: shown.id, paths } })
      .then(files => { if (pluginHost?.shown()?.id === shown.id) pluginHost.dropFiles(shown.id, files); })
      .catch(fail);
  });
  window.addEventListener('blur', () => setTimeout(() => {
    focusInPluginFrame = document.hasFocus() && !!document.activeElement?.matches?.('iframe[data-plugin-frame]');
    keepMenuKeys();
  }));
  window.addEventListener('focus', () => {
    if (focusInPluginFrame) {
      focusInPluginFrame = false;
      return;
    }
    store.refresh().catch(() => {});
    // Back from Terminal or another app: an agent or app may have changed.
    if (!marketSmoke) codemie.onFocus();
    // Back from Terminal or Settings: Claude may be signed in or set up now.
    if (readClaude({ now: true, detect: claudeRecheck })) claudeRecheck = false;
  });
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
    if (snap().settings.theme === 'system') {
      applyTheme('system');
      if (!modalOpen() && !editing()) render();
    }
  });
  window.addEventListener('cm-theme-change', event => mutate('settings_update', { theme: event.detail }).catch(fail));
  window.addEventListener('hashchange', () => { if (ready) goHash(location.hash).catch(fail); });
  const authTimer = setInterval(() => { if (store.get()?.authPending) store.refresh().catch(() => {}); }, 1500);
  setInterval(tick, 30_000);
  setInterval(draftTick, 1000);
  scheduleMinuteRender();
  window.addEventListener('pagehide', () => clearInterval(authTimer), { once: true });
  if (state.route === 'calendar') await ensureCalendarWindow();
  if (flags.dev) window.__workspace = { store, state, route, render, ensureClaudeChoice, withClaudeChoice, codemie, meetingsUi };
  if (smoke) {
    const windows = IS_WINDOWS ? await import('../plugins/windows-smoke.js') : null;
    const look = windows?.picture(invoke);
    const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
    const frameOf = id => document.querySelector(`iframe[data-plugin-frame="${CSS.escape(id)}"]`);
    const setTheme = theme => mutate('settings_update', { theme });
    const report = await smoke.runMarketSmoke({
      ...(windows && { themes: ['light', 'dark'], setTheme, look }),
      invoke, market: marketSmoke, runId: flags.plugin_run_id, host: pluginHost, calls: smokeCalls,
      refreshInstalled: async () => { await pluginsUi.loadInstalled(); return state.installedPlugins; },
      reloadPluginsUi: () => pluginsUi.load(),
      uiInstall: true,
      go: goHash, frameOf,
    });
    if (windows && !report.error) {
      for (const theme of ['light', 'dark']) await setTheme(theme).then(() => windows.around({ go: goHash, look, theme, wait }));
      report.manners = await windows.manners({ invoke, go: goHash, frameOf, calls: smokeCalls, wait }).catch(e => ({ pressed: false, heard: [], wrong: [String(e?.message || e)] }));
    }
    // Rust writes the verdict and quits.
    return invoke('smoke_plugins_report', { report });
  }
  if (statusSmoke) {
    const { runStatusSmoke, recordOps, setupFacts } = await import('./status-smoke.js');
    const ops = [];
    const report = await runStatusSmoke({
      invoke, store: createStore(recordOps(watched, ops)), ops, mode: statusSmoke,
      runId: flags.status_run_id, since: flags.status_started_at, ai: () => state.ai, hidden: hiddenCalendars,
      updates: () => decisionCount(updatesNow()),
      setup: async () => {
        const booted = await Promise.race([codemieBooted.then(() => true), new Promise(resolve => setTimeout(resolve, 120_000, false))]);
        const facts = setupFacts(codemie.service.state, setupBefore, codemie.prefs(), !!codemie.sheet());
        // From the start of codemie.boot() to its end: Connect never waits on a CLI call here.
        return { ...facts, booted, bootWaitMs: bootMs ?? Date.now() - bootStarted };
      },
    });
    // Rust adds its view, writes the verdict and quits.
    return invoke('smoke_status_report', { report });
  }
  whatsNewDue = true;
  showWhatsNew();
}

boot().catch(err => {
  window.__bootError = String(err?.stack || err);
  fail(err);
});
