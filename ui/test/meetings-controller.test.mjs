// The Meetings controller with its store, dialogs and navigation faked: opening a meeting from
// anywhere, the Make notes dialog, Side by side, editing a document against its version, and the
// page's sections (the list's section and the meeting's: its header, strip, main area and panel).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createMeetingsController } from '../workspace/meetings-controller.js';
import { callOfMeeting, editDirty, listModel, listOrder, meetingItems, newMeetingsView } from '../workspace/meetings-model.js';
import { legacyMeetingsLayout, meetings, MEETINGS_DOCK } from '../workspace/view-meetings.js';
import { activateTab, dockStore, loadDock, moveTab, normalizeDock, paneOf, saveDock, setCollapsed, toggleMax, visibleTabs } from '../workspace/dock-model.js';
import { MEETING_SECTIONS_DOCK, meetingSections, meetingsDockOf, meetingsLegacyOf } from '../workspace/view-meeting-sections.js';
import { meetingContext } from '../workspace/view-meeting-tabs.js';
import { panelView, shownTab, summaryTabs } from '../workspace/meeting-view-model.js';
import { panelStore } from '../workspace/meeting-panel-model.js';
import { WIDGETS } from '../workspace/view-today.js';
import { newTasksView } from '../workspace/tasks-model.js';
import { activeTaskTarget, providerTaskTarget } from '../workspace/task-target.js';
import { buildSnapshot, withMeetings, meetingContract, meetingFolders } from './fixtures/workspace-fixture.mjs';

const NOW = Date.UTC(2026, 10, 18, 15, 20);
const snapshot = () => withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);

/** The page's sections as app.js keeps them, over `layout`: `collapse` changes it the way the
 *  section controller does; `calls` lists what was collapsed or expanded. */
function fakeDock(layout = normalizeDock(MEETINGS_DOCK, null)) {
  const calls = [];
  const dock = {
    layout: () => layout,
    collapse: async (id, on) => {
      calls.push([id, on]);
      layout = setCollapsed(layout, MEETINGS_DOCK, id, on).layout;
      return true;
    },
  };
  return { dock, calls, get layout() { return layout; } };
}
/** What the controller has read for a meeting: its transcript and documents, as native answers. */
const FOLDERS = meetingFolders(NOW);
const reads = id => ({ transcript: FOLDERS[id] ? { segments: FOLDERS[id].segments } : undefined, docs: Object.fromEntries(Object.entries(FOLDERS[id]?.docs || {}).map(([doc, text]) => [doc, { text }])) });
/** The Meetings page drawn with `layout` as its sections. */
const page = (s, view, layout) => meetings(s, { state: { meetings: { ...newMeetingsView(), ...view }, tasks: newTasksView() }, now: NOW, banners: '', reads, dock: { layouts: { meetings: layout }, locked: false } });
/** One section of a drawn page, from its tag to the next divider. */
const sectionOf = (html, id) => html.match(new RegExp(`<section class="ws-pane[^"]*" data-pane="${id}"[^]*?(?=<div class="ws-split"|$)`))?.[0] || '';

/** Default's sections as app.js keeps them, over `layout`: `shows` lists the sections brought
 *  into view (`dock.show`), `calls` what was collapsed or expanded. */
function sectionsDock(layout = normalizeDock(MEETING_SECTIONS_DOCK, null)) {
  const calls = [];
  const shows = [];
  const dock = {
    layout: () => layout,
    collapse: async (id, on) => {
      calls.push([id, on]);
      layout = setCollapsed(layout, MEETING_SECTIONS_DOCK, id, on).layout;
      return true;
    },
    visible: () => visibleTabs(layout),
    show: id => {
      shows.push(id);
      layout = setCollapsed(activateTab(layout, id), MEETING_SECTIONS_DOCK, id, false).layout;
    },
  };
  return { dock, calls, shows, get layout() { return layout; }, set layout(next) { layout = next; } };
}

/** A controller over fakes; `answers` maps an op to what it returns (a function of the data, a
 *  value, or an error to throw). `mode` is the view drawn (Compact unless a test says Default);
 *  `setMode` changes it, as app.js does before it calls `changeView`. As app.js's, `route` tells
 *  the controller that a page was opened, but not for a link it opens itself, and the Meetings
 *  page picks its meeting and is drawn. `routing(when)` can hold it `before` the page changes (a note being
 *  saved, say) and `after` that. */
function harness({ answers = {}, s = snapshot(), view = {}, dock, timer, taskTarget, canRender, choiceFree, panelInUse, focusFree, renderFree, panel, summaryInputs, routing = null, onRender = () => {}, mode = 'compact' } = {}) {
  const calls = { mutate: [], query: [], render: 0, toasts: [], modals: [], routes: [], focus: [], copied: [], saved: [], prefs: [] };
  const state = { route: 'meetings', meetings: { ...newMeetingsView(), ...view }, tasks: newTasksView() };
  const answer = (op, data) => {
    const a = answers[op];
    if (a instanceof Error) throw a;
    return typeof a === 'function' ? a(data) : a;
  };
  const ctl = createMeetingsController({
    state,
    snap: () => s,
    store: { query: async (op, data) => { calls.query.push([op, data]); return answer(op, data); } },
    mutate: async (op, data) => { calls.mutate.push([op, data]); return answer(op, data) ?? { queued: true, jobId: 'job-1' }; },
    render: async () => { calls.render++; onRender(); },
    route: async (name, tab, path, { link = false } = {}) => {
      calls.routes.push(tab ? [name, tab] : [name]);
      if (routing) await routing('before');
      state.route = name;
      if (!link) ctl.moved();
      if (name === 'meetings') {
        ctl.ensureSelection();
        ctl.drawn();
      }
      if (routing) await routing('after');
    },
    openModal: options => { calls.modals.push(options); return { querySelector: () => null, close() {} }; },
    confirmModal: options => { calls.modals.push(options); },
    toast: (message, tone, action) => calls.toasts.push({ message, tone, action }),
    writeText: async text => { calls.copied.push(text); },
    downloadText: (name, text) => calls.saved.push([name, text]),
    focus: (selector, opts) => { calls.focus.push(selector); if (opts) calls.focusOpts = opts; },
    setPref: (key, value) => calls.prefs.push([key, value]),
    now: () => NOW,
    view: () => mode,
    ...(dock ? { dock } : {}),
    ...(timer ? { timer } : {}),
    ...(canRender ? { canRender } : {}),
    ...(choiceFree ? { choiceFree } : {}),
    ...(panelInUse ? { panelInUse } : {}),
    ...(focusFree ? { focusFree } : {}),
    ...(renderFree ? { renderFree } : {}),
    ...(taskTarget ? { taskTarget } : {}),
    ...(panel ? { panel } : {}),
    ...(summaryInputs ? { summaryInputs } : {}),
  });
  const record = id => s.records.find(r => r.kind === 'meeting' && r.id === id);
  return { ctl, state, calls, s, record, setMode: next => { mode = next; } };
}
/** The tab that Compact's panel was opened on for the meeting shown alone; in Default, its pane. */
const opened = ({ state: { meetings: v }, mode }) => (mode?.() === 'default' ? v.pane : v.panel?.show && v.panel.id === v.selected ? v.panel.tab : null);
/** What `/tasks` and a person's tasks focus: the first row, else "+ Add". */
const FIRST_ROW = ['.ws-mtg-items .ws-mtg-item-open, .ws-mtg-items .ws-mtg-item-title', '.ws-mtg-items [data-action="meeting-item-add-open"]'];
const control = (dataset = {}, extra = {}) => ({ dataset, closest: () => null, ...extra });
const taskRecord = (s, id) => s.records.find(r => r.kind === 'commitment' && r.id === id);
const form = fields => {
  const f = new FormData();
  for (const [k, v] of Object.entries(fields)) f.append(k, v);
  return f;
};
const failure = (code, message = code) => Object.assign(new Error(message), { code });

test('open() shows the meeting in its lane, on the summary with its own panel; a part opens a panel tab, and a line Transcript', async () => {
  const { ctl, state, calls, s } = harness({ view: { filter: 'ready', q: 'philips' } });
  /** Where it is in the list, and what Compact shows of it. */
  const shown = () => {
    const { filter, showNone, q, selected, pane, panel } = state.meetings;
    ctl.ensureSelection();
    return [filter, showNone, q, selected, pane, panel.id === selected && panel.show ? panel.tab : null];
  };
  await ctl.open('mtg-critique', 'files');
  assert.deepEqual(shown(), ['all', false, '', 'mtg-critique', 'summary', 'files']);
  assert.deepEqual(calls.routes.at(-1), ['meetings']);
  // Another meeting without a part has its own panel; one without a transcript turns the switch on.
  await ctl.open('mtg-planning');
  assert.deepEqual(shown(), ['all', true, '', 'mtg-planning', 'summary', null]);
  // Upcoming meetings live under Upcoming.
  await ctl.open('ev-next');
  assert.deepEqual(shown(), ['upcoming', true, '', 'ev-next', 'summary', null]);
  // A lane that already shows the meeting stays.
  state.meetings.filter = 'ready';
  await ctl.open('mtg-philips', 'files');
  assert.deepEqual(shown(), ['ready', true, '', 'mtg-philips', 'summary', 'files']);
  // The same meeting again without a part keeps its panel; a task quote lands on its line.
  await ctl.open('mtg-philips');
  assert.deepEqual(shown().slice(3), ['mtg-philips', 'summary', 'files']);
  await ctl.open('mtg-philips', 'transcript', 3);
  assert.equal(state.meetings.focusLine, 3);
  assert.deepEqual(shown().slice(3), ['mtg-philips', 'summary', 'transcript']);
  // An unknown part (an old /people link) is the summary.
  await ctl.open('mtg-roadmap', 'people');
  assert.deepEqual(shown().slice(3), ['mtg-roadmap', 'summary', null]);
  // Another meeting picked from the list has its own panel too.
  await ctl.open('mtg-roadmap', 'files');
  await ctl.handle('meeting-select', control({ id: 'mtg-philips' }));
  assert.deepEqual(shown().slice(3), ['mtg-philips', 'summary', null]);
  // A meeting that is gone says so and leaves the page as it was.
  await ctl.open('gone');
  assert.equal(state.meetings.selected, 'mtg-philips');
  assert.match(calls.toasts.at(-1).message, /no longer/);
});

test('a /tasks link at the start opens Action items and asks for the focus once, in the next draw', () => {
  const h = harness({ view: { selected: 'mtg-philips', pane: 'tasks', tasksLink: true } });
  const { ctl, state, calls } = h;
  ctl.ensureSelection();
  assert.deepEqual([state.meetings.pane, opened(h), state.meetings.focusColumn, state.meetings.tasksLink, calls.focus], ['summary', 'items', true, false, []]);
  ctl.drawn('mtg-philips');
  assert.deepEqual([calls.focus, calls.focusOpts, state.meetings.focusColumn], [[FIRST_ROW], { scroll: true }, false]);
  // Once: the part is used, and a later draw with nothing newly arrived moves no focus.
  state.meetings.panel = { ...state.meetings.panel, show: false };
  ctl.ensureSelection();
  ctl.drawn('mtg-philips');
  assert.deepEqual([state.meetings.pane, opened(h), state.meetings.focusColumn, calls.focus.length], ['summary', null, false, 1]);
});

test('`tasks` that no link brought (Default’s section, on a page first drawn in Compact) opens Action items and takes no focus', () => {
  const h = harness({ view: { selected: 'mtg-philips', pane: 'tasks' } });
  h.ctl.ensureSelection();
  h.ctl.drawn('mtg-philips');
  assert.deepEqual([h.state.meetings.pane, opened(h), h.state.meetings.focusColumn, h.calls.focus], ['summary', 'items', false, []]);
});

test('open() on /tasks opens Action items and focuses them itself; a plain redraw of the same meeting never does', async () => {
  const h = harness();
  await h.ctl.open('mtg-philips', 'tasks');
  assert.deepEqual([h.state.meetings.pane, opened(h), h.calls.focus, h.calls.focusOpts], ['summary', 'items', [FIRST_ROW], { scroll: true }]);
  h.ctl.ensureSelection();
  h.ctl.drawn('mtg-philips');
  assert.deepEqual([opened(h), h.state.meetings.tasksLink, h.state.meetings.focusColumn, h.calls.focus.length], ['items', false, false, 1]);
});

test('make notes dialog preselects a template without a document when the meeting has some', async () => {
  const s = snapshot();
  const client = meetingContract().rules.noteTemplates.find(t => t.id === 'client');
  s.noteTemplates = [...s.noteTemplates, client];
  // Formal summary (a built-in) already has a document too, so My client recap is still the
  // first template without one.
  const meeting = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  meeting.data = {
    ...meeting.data,
    docs: [...meeting.data.docs, {
      id: 'formal-summary', name: 'Formal summary', template: 'formal-summary', file: 'notes.formal-summary.md',
      auto: false, createdAt: 0, updatedAt: 0, rev: 1, version: 1, versions: [], wishes: null,
    }],
  };
  const { ctl, calls } = harness({ s });
  // The Philips sync has Meeting notes, Short summary and Formal summary: My client recap is
  // offered first.
  await ctl.handle('meeting-make-notes', control({ id: 'mtg-philips' }));
  const another = calls.modals.at(-1);
  assert.equal(another.title, 'Another summary');
  assert.match(another.body, /name="template" value="client" checked/);
  assert.doesNotMatch(another.body, /value="meeting-notes" checked/);
  assert.match(another.body, /Made · adds version 2/);
  assert.match(another.body, /Your 3 documents stay as they are/);
  assert.doesNotMatch(another.body, /name="remember"/, 'no rule offer once there are documents');
  await another.onSubmit(form({ template: 'client', wishes: '  focus on the pilot ', findTasks: 'on' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', { meetingId: 'mtg-philips', templateId: 'client', wishes: 'focus on the pilot', findTasks: true, remember: false }]);
  // A first run preselects the template the meeting would use, and can remember it.
  await ctl.handle('meeting-make-notes', control({ id: 'mtg-roadmap' }));
  const first = calls.modals.at(-1);
  assert.equal(first.title, 'Make notes');
  assert.match(first.body, /name="template" value="meeting-notes" checked/);
  assert.match(first.body, /name="remember"/);
  await first.onSubmit(form({ template: 'short-summary', remember: 'on' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', { meetingId: 'mtg-roadmap', templateId: 'short-summary', wishes: '', findTasks: false, remember: true }]);
});

test('one header, above the strip, in the meeting section', () => {
  // Two sections: the list (pinned to Today) and the meeting; the layout is kept under v2.
  assert.equal(MEETINGS_DOCK.version, 2);
  assert.deepEqual(MEETINGS_DOCK.initial, [['mtg-list'], ['mtg-meeting']]);
  assert.deepEqual(Object.entries(MEETINGS_DOCK.tabs).map(([id, t]) => [id, t.title, t.icon, t.min, t.w, t.pin]), [
    ['mtg-list', 'Meetings', 'meetings', 260, 340, 'meetings'], ['mtg-meeting', 'Meeting', 'meetings', 420, 900, undefined],
  ]);
  assert.equal(MEETINGS_DOCK.tabs['mtg-list'].pinTitle, WIDGETS.meetings.title);
  const s = snapshot();
  const layout = normalizeDock(MEETINGS_DOCK, null);
  const [list, meeting] = layout.panes;
  const html = page(s, { selected: 'mtg-philips' }, layout);
  assert.equal((html.match(/<header class="ws-mtg-head">/g) || []).length, 1, 'one header');
  assert.match(sectionOf(html, meeting.id), /<div class="ws-pane-body"[^>]*><section class="ws-mtg-meeting-section" data-meeting="mtg-philips"><div class="ws-mtg-meeting"[^>]*>\s*<header class="ws-mtg-head">[^]*?<h2>Philips CodeMie conversations syncup<\/h2>[^]*?<div class="ws-mtg-strip">[^]*?<div class="ws-mtg-body"[^>]*><div class="ws-mtg-narrow-tabs"[^]*?<div class="ws-mtg-main[^"]*" role="tabpanel"/);
  assert.doesNotMatch(sectionOf(html, list.id), /ws-mtg-head|ws-mtg-strip/);
  assert.doesNotMatch(html, /class="ws-tab-count"/, 'no tab counts');
  // The list collapsed: the header stays in the meeting section.
  const folded = page(s, { selected: 'mtg-philips' }, setCollapsed(layout, MEETINGS_DOCK, 'mtg-list', true).layout);
  assert.match(sectionOf(folded, meeting.id), /<section class="ws-mtg-meeting-section"[^>]*>[^]*?<header class="ws-mtg-head">[^]*?<div class="ws-mtg-strip">/);
  // Banners sit at the top of the meeting section, above the header.
  const banner = meetings(s, { state: { meetings: { ...newMeetingsView(), selected: 'mtg-philips' }, tasks: newTasksView() }, now: NOW, banners: '<div class="ws-banner">Offline</div>', reads, dock: { layouts: { meetings: layout }, locked: false } });
  assert.match(sectionOf(banner, meeting.id), /<section class="ws-mtg-meeting-section"[^>]*><div class="ws-banner">Offline<\/div><div class="ws-mtg-meeting"/);
});

test('before a transcript the meeting section explains why, with the tasks in the panel; the strip holds only ⋯', () => {
  const s = snapshot();
  const layout = normalizeDock(MEETINGS_DOCK, null);
  const html = page(s, { selected: 'mtg-northwind', pane: 'notes' }, layout);
  const section = sectionOf(html, layout.panes[1].id);
  assert.match(section, /<div class="ws-mtg-main[^]*doesn’t share this transcript[^]*<aside class="ws-mtg-side"[^]*aria-label="Action items"/);
  const strip = section.match(/<div class="ws-mtg-strip">[^]*?(?=<div class="ws-mtg-body")/)?.[0] || '';
  assert.match(strip, /data-menu="meeting-mtg-northwind"/);
  assert.doesNotMatch(strip, /role="tablist"|meeting-back|meeting-copy-tab|meeting-make-tab/);
  assert.doesNotMatch(html, /class="ws-tab-count"|Review \d/);
});

test('the list toggle collapses and expands the meeting list section', async () => {
  const d = fakeDock();
  const { ctl, s } = harness({ dock: d.dock, view: { selected: 'mtg-philips' } });
  const toggle = html => html.match(/<button [^>]*data-action="meeting-list-toggle"[^>]*>/)?.[0] || '';
  assert.match(toggle(page(s, { selected: 'mtg-philips' }, d.layout)), /title="Hide the meeting list — more room for notes" aria-label="[^"]*" aria-pressed="true"/);
  await ctl.handle('meeting-list-toggle', control());
  assert.deepEqual(d.calls, [['mtg-list', true]]);
  assert.equal(paneOf(d.layout, 'mtg-list').collapsed, true);
  assert.match(toggle(page(s, { selected: 'mtg-philips' }, d.layout)), /title="Show the meeting list" aria-label="[^"]*" aria-pressed="false"/);
  await ctl.handle('meeting-list-toggle', control());
  assert.deepEqual(d.calls.at(-1), ['mtg-list', false]);
  assert.equal(paneOf(d.layout, 'mtg-list').collapsed, false);
});

test('compare mode collapses the list and gives it back afterwards', async () => {
  const d = fakeDock();
  const { ctl, state, calls } = harness({ dock: d.dock, view: { selected: 'mtg-philips', pane: 'notes' } });
  const listCollapsed = () => paneOf(d.layout, 'mtg-list').collapsed;
  await ctl.handle('meeting-compare', control({ v: '1' }));
  assert.deepEqual([state.meetings.compare, listCollapsed()], [true, true]);
  await ctl.handle('meeting-compare', control({ v: '0' }));
  assert.deepEqual([state.meetings.compare, listCollapsed()], [false, false]);
  // A list collapsed before stays collapsed.
  await d.dock.collapse('mtg-list', true);
  await ctl.handle('meeting-compare', control({ v: '1' }));
  await ctl.handle('meeting-compare', control({ v: '0' }));
  assert.deepEqual([state.meetings.compare, listCollapsed()], [false, true]);
  // Showing the list ends Side by side.
  await ctl.handle('meeting-compare', control({ v: '1' }));
  await ctl.handle('meeting-list-toggle', control());
  assert.deepEqual([state.meetings.compare, listCollapsed()], [false, false]);
  // In Default's Notes picking one document ends it too, and the list comes back.
  await ctl.handle('meeting-compare', control({ v: '1' }));
  await ctl.handle('doc-view', control({ id: 'mtg-philips', doc: 'short-summary' }));
  assert.deepEqual([state.meetings.compare, listCollapsed()], [false, false]);
  // The list sharing the Notes section: Side by side leaves that section open.
  const shared = fakeDock(moveTab(normalizeDock(MEETINGS_DOCK, null), MEETINGS_DOCK, 'mtg-list', { type: 'merge', pane: 'p2' }).layout);
  const h = harness({ dock: shared.dock, view: { selected: 'mtg-philips', pane: 'notes' } });
  await h.ctl.handle('meeting-compare', control({ v: '1' }));
  await h.ctl.handle('meeting-compare', control({ v: '0' }));
  assert.deepEqual(shared.calls, []);
  assert.deepEqual(calls.toasts.concat(h.calls.toasts), []);
});

test('load reads what shows: the summary’s document, the transcript with its glossary, the files', async () => {
  const answers = { meeting_read: data => (data.part === 'transcript' ? { segments: [] } : data.part === 'files' ? { files: [] } : { text: '# Notes' }), meeting_text: { text: '' } };
  const { ctl, calls, state } = harness({ answers, view: { selected: 'mtg-philips', pane: 'summary' } });
  const reads = () => calls.query.filter(([op]) => op === 'meeting_read').map(([, x]) => (x.docId ? `${x.part}:${x.docId}` : x.part));
  await ctl.load();
  assert.deepEqual(reads().sort(), ['doc:meeting-notes', 'transcript'], 'the main document, shown first');
  assert.ok(!calls.query.some(([op]) => op === 'meeting_text'), 'no glossary for the summary');
  assert.ok(calls.render > 0, 'drawn once read');
  // Another summary tab: its document.
  state.meetings.summaryTab = { 'mtg-philips': 'doc:short-summary' };
  await ctl.load();
  assert.deepEqual(reads().sort(), ['doc:meeting-notes', 'doc:short-summary', 'transcript']);
  // The panel's Transcript: the glossary; its Files: the files. An old pane changes nothing.
  state.meetings.pane = 'files';
  await ctl.load();
  assert.ok(!reads().includes('files') && !calls.query.some(([op]) => op === 'meeting_text'));
  ctl.ensureSelection();
  await ctl.handle('meeting-panel-tab', control({ tab: 'transcript' }));
  await ctl.load();
  assert.ok(calls.query.some(([op]) => op === 'meeting_text'), 'the glossary, for the transcript');
  await ctl.handle('meeting-panel-tab', control({ tab: 'files' }));
  await ctl.load();
  assert.deepEqual(reads().sort(), ['doc:meeting-notes', 'doc:short-summary', 'files', 'transcript']);
});

test('the strip: a summary tab shows its document, ←/→ move along the tabs, Copy, Make and Edit act on it', async () => {
  const answers = { meeting_read: data => ({ text: `# ${data.docId}` }) };
  const timers = [];
  const { ctl, state, calls } = harness({ answers, view: { selected: 'mtg-philips', pane: 'summary' }, timer: (fn, ms) => timers.push([fn, ms]) });
  // Esc has nothing to go back from in a wide section, with the panel on any tab.
  await ctl.handle('meeting-panel-tab', control({ tab: 'files' }));
  assert.equal(await ctl.key({ key: 'Escape', target: { closest: () => null } }), false);
  // A summary tab: chosen for this meeting; the panel stays as it was.
  state.meetings.pane = 'notes';
  await ctl.handle('meeting-summary-tab', control({ id: 'mtg-philips', key: 'doc:short-summary' }));
  assert.deepEqual([state.meetings.summaryTab['mtg-philips'], state.meetings.pane, state.meetings.panel.tab], ['doc:short-summary', 'summary', 'files']);
  // ←/→ on the tabs move between them.
  const tabs = { closest: sel => (sel.includes('ws-mtg-tabs') ? {} : null) };
  assert.equal(await ctl.key({ key: 'ArrowRight', target: tabs }), true);
  assert.equal(state.meetings.summaryTab['mtg-philips'], 'doc:meeting-notes', 'wraps to the first');
  // Copy: the shown tab's Markdown, "Copied" for 1.5 s.
  await ctl.handle('meeting-copy-tab', control({ id: 'mtg-philips', key: 'doc:short-summary' }));
  assert.deepEqual(calls.copied, ['# short-summary']);
  assert.equal(state.meetings.copied, 'mtg-philips:doc:short-summary');
  assert.equal(timers.at(-1)[1], 1500);
  await timers.at(-1)[0]();
  assert.equal(state.meetings.copied, null);
  // Make: one click, tasks found.
  await ctl.handle('meeting-make-tab', control({ id: 'mtg-philips', template: 'short-summary' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', { meetingId: 'mtg-philips', templateId: 'short-summary', wishes: '', findTasks: true, remember: false }]);
  // Edit: that document's editor, in the summary.
  await ctl.handle('meeting-edit-tab', control({ id: 'mtg-philips', doc: 'short-summary' }));
  assert.deepEqual([state.meetings.pane, state.meetings.docView['mtg-philips'], state.meetings.editing?.docId], ['summary', 'short-summary', 'short-summary']);
  assert.equal(calls.focus.at(-1), '#meeting-doc-editor');
});

test('the v1 layout is read once: the list’s width and fold, or the old wide preference', () => {
  const v1 = JSON.stringify({ panes: [{ id: 'p1', tabs: ['mtg-list'], active: 'mtg-list', w: 300, collapsed: false }, { id: 'p2', tabs: ['mtg-notes'], active: 'mtg-notes', w: 760, collapsed: false }, { id: 'p3', tabs: ['mtg-transcript', 'mtg-tasks', 'mtg-files'], active: 'mtg-transcript', w: 520, collapsed: false }], max: null });
  assert.deepEqual(legacyMeetingsLayout(v1, false), { widths: { 'mtg-list': 300 } });
  assert.deepEqual(legacyMeetingsLayout(v1.replace('"collapsed":false', '"collapsed":true'), false), { collapse: ['mtg-list'], widths: { 'mtg-list': 300 } });
  assert.deepEqual(legacyMeetingsLayout(null, true), { collapse: ['mtg-list'] });
  assert.equal(legacyMeetingsLayout(null, false), null);
  assert.equal(legacyMeetingsLayout('{', false), null);
  // Notes beside Transcript, the list at 300 px: two sections, the list at 300 px, nothing written to v1.
  const kept = new Map([['codemie.layout.meetings.v1', v1]]);
  const storage = { getItem: key => (kept.has(key) ? kept.get(key) : null), setItem: (key, value) => kept.set(key, value) };
  const first = loadDock(storage, 'meetings', MEETINGS_DOCK, legacyMeetingsLayout(kept.get('codemie.layout.meetings.v1'), false));
  assert.deepEqual(first.panes.map(p => [p.tabs, p.w, p.collapsed]), [[['mtg-list'], 300, false], [['mtg-meeting'], 900, false]]);
  saveDock(storage, 'meetings', setCollapsed(first, MEETINGS_DOCK, 'mtg-list', true).layout, MEETINGS_DOCK);
  assert.equal(kept.get('codemie.layout.meetings.v1'), v1, 'v1 untouched');
  assert.equal(paneOf(loadDock(storage, 'meetings', MEETINGS_DOCK, { widths: { 'mtg-list': 500 } }), 'mtg-list').collapsed, true, 'v2 wins once kept');
});

test('doc edit saves with the version it was opened on', async () => {
  const answers = { meeting_read: () => ({ text: '# Notes v1' }) };
  const { ctl, state, calls, record } = harness({ answers, view: { selected: 'mtg-philips', pane: 'notes' } });
  const doc = record('mtg-philips').data.docs.find(d => d.id === 'meeting-notes');
  assert.deepEqual([doc.version, doc.rev], [1, 1]);
  await ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.equal(state.meetings.editing.draft, '# Notes v1');
  assert.deepEqual(calls.focus.at(-1), '#meeting-doc-editor');
  // Meanwhile Claude writes version 2 (another window, a run).
  Object.assign(doc, { version: 2, rev: 2 });
  ctl.input({ id: 'meeting-doc-editor', value: '# Mine' });
  answers.meeting_doc = failure('conflict', 'The notes changed.');
  answers.meeting_read = () => ({ text: '# Newer' });
  await ctl.handle('doc-edit-save', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_doc', { meetingId: 'mtg-philips', docId: 'meeting-notes', action: 'edit', text: '# Mine', baseVersion: 1, baseRev: 1, baseCreatedAt: doc.createdAt }]);
  // Native refused: the newer text is shown, the person's edit stays, nothing is overwritten.
  const { editing } = state.meetings;
  assert.deepEqual([editing.draft, editing.conflict.text, editing.conflict.version, editing.conflict.rev], ['# Mine', '# Newer', 2, 2]);
  assert.equal(calls.mutate.filter(([op]) => op === 'meeting_doc').length, 1);
  // Starting again from the newer text bases the next save on it; the edit is kept to copy from.
  await ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.deepEqual([state.meetings.editing.draft, state.meetings.editing.mine, state.meetings.editing.conflict], ['# Newer', '# Mine', null]);
  delete answers.meeting_doc;
  ctl.input({ id: 'meeting-doc-editor', value: '# Newer, with mine' });
  await ctl.handle('doc-edit-save', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.deepEqual(calls.mutate.at(-1)[1], { meetingId: 'mtg-philips', docId: 'meeting-notes', action: 'edit', text: '# Newer, with mine', baseVersion: 2, baseRev: 2, baseCreatedAt: doc.createdAt });
  // Saved, and still open with "Your earlier edit" until the person discards it.
  assert.deepEqual([state.meetings.editing.mine, state.meetings.editing.original], ['# Mine', '# Newer, with mine']);
  assert.match(calls.toasts.at(-1).message, /Saved to notes\.md/);
});

test('needs_choice, blocked transcripts and missing folders lead to the next step', async () => {
  const answers = { meeting_notes: failure('needs_choice', 'Choose which Claude should write for you.') };
  const { ctl, calls } = harness({ answers });
  await ctl.handle('meeting-retry', control({ id: 'mtg-critique' }));
  const toast = calls.toasts.at(-1);
  assert.equal(toast.tone, 'error');
  assert.equal(toast.action.label, 'Open Settings › AI');
  await toast.action.run();
  assert.deepEqual(calls.routes.at(-1), ['settings', 'ai']);
  // Teams blocked the transcript: a ready message for the organizer, copied.
  await ctl.handle('meeting-copy-ask', control({ id: 'mtg-northwind' }));
  assert.match(calls.copied.at(-1), /^Hi Hannah, could you send me the transcript of “Northwind partnership call”/);
  // The folder is gone: Download again.
  await ctl.handle('meeting-download', control({ id: 'mtg-roadmap' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_download', { meetingId: 'mtg-roadmap' }]);
});

test('a failed step never ends with a success toast', async () => {
  const successes = calls => calls.toasts.filter(t => t.tone === 'success').map(t => t.message);
  // Make main when the folder is gone: the fix, and no “is now the main notes”.
  let h = harness({ answers: { meeting_doc: failure('folder_missing') } });
  await h.ctl.handle('doc-main', control({ id: 'mtg-philips', doc: 'short-summary' }));
  assert.deepEqual(successes(h.calls), []);
  assert.equal(h.calls.toasts.at(-1).tone, 'error');
  // Check all while Connect may not read transcripts: no “Checking Teams for n transcripts”.
  h = harness({ answers: { meeting_check: failure('permission_required') } });
  await h.ctl.handle('meeting-check-all', control({}));
  assert.deepEqual(successes(h.calls), []);
  assert.equal(h.calls.mutate.filter(([op]) => op === 'meeting_check').length, 1, 'stops at the first failure');
  // Make notes for all with no Claude chosen: no “Making notes for n meetings”, one chooser.
  h = harness({ answers: { meeting_notes: failure('needs_choice') } });
  await h.ctl.handle('meeting-make-all', control({}));
  assert.deepEqual(successes(h.calls), []);
  assert.equal(h.calls.mutate.filter(([op]) => op === 'meeting_notes').length, 1, 'stops at the first failure');
  // The second of three can't be queued: no plain success; the others still are.
  let n = 0;
  h = harness({ answers: { meeting_notes: () => { if (++n === 2) throw failure('folder_missing'); return { queued: true }; } } });
  await h.ctl.handle('meeting-make-all', control({}));
  assert.deepEqual(successes(h.calls), []);
  assert.match(h.calls.toasts.at(-1).message, /^Making notes for 2 of 3 meetings · 1 needs you/);
});

test('a Microsoft sign-in leads to Microsoft and a Claude one to Settings › AI', async () => {
  // needs_login from a meeting operation is the Microsoft account (target()/active_workspace).
  const signedOut = failure('needs_login', 'Connect Microsoft.');
  const connected = [];
  const ms = harnessWithConnect(connected, { meeting_download: signedOut });
  await ms.ctl.handle('meeting-download', control({ id: 'mtg-vendor' }));
  const toast = ms.calls.toasts.at(-1);
  assert.equal(toast.tone, 'error');
  assert.equal(toast.action.label, 'Sign in to Microsoft');
  await toast.action.run();
  assert.deepEqual(connected, [[]], 'Microsoft sign-in, no extra access');
  assert.ok(!ms.calls.routes.some(([, tab]) => tab === 'ai'), 'not Settings › AI');
  // A Claude sign-in (its class says so) is Settings › AI.
  const claude = Object.assign(failure('needs_login', 'Claude is not signed in.'), { class: 'needs_login' });
  const c = harnessWithConnect([], { meeting_notes: claude });
  await c.ctl.handle('meeting-retry', control({ id: 'mtg-critique' }));
  assert.equal(c.calls.toasts.at(-1).action.label, 'Open Settings › AI');
});

test('Cancel on a save says Connect won’t try again by itself; on notes, that nothing changed', async () => {
  const { ctl, calls, s } = harness();
  s.jobs.push({ id: 'job-save', kind: 'transcript_download', state: 'running', payload: { meetingId: 'mtg-release', auto: true } });
  s.jobs.push({ id: 'job-notes', kind: 'meeting_notes', state: 'running', payload: { meetingId: 'mtg-roadmap' } });
  await ctl.handle('meeting-cancel', control({ id: 'job-save' }));
  assert.deepEqual(calls.mutate.at(-1), ['job_cancel', { id: 'job-save' }]);
  assert.match(calls.toasts.at(-1).message, /Stopped saving the transcript\. Connect won’t try again by itself: use Try again when you want it\./);
  await ctl.handle('meeting-cancel', control({ id: 'job-notes' }));
  assert.match(calls.toasts.at(-1).message, /^Stopped\. Nothing in the folder changed\.$/);
});

/** [harness] with a Microsoft sign-in that records what it was asked for. */
function harnessWithConnect(connected, answers) {
  const calls = { mutate: [], toasts: [], routes: [] };
  const state = { route: 'meetings', meetings: { ...newMeetingsView() }, tasks: newTasksView() };
  const s = snapshot();
  const ctl = createMeetingsController({
    state, snap: () => s, store: { query: async () => ({}) },
    mutate: async (op, data) => { calls.mutate.push([op, data]); const a = answers[op]; if (a instanceof Error) throw a; return a ?? { queued: true }; },
    render: async () => {}, route: async (name, tab) => { calls.routes.push([name, tab]); },
    toast: (message, tone, action) => calls.toasts.push({ message, tone, action }),
    connect: async capabilities => { connected.push(capabilities); },
    now: () => NOW,
  });
  return { ctl, calls };
}

test('the Notes tab’s Make notes form keeps what was chosen and typed in the view state until it is sent or the meeting is left', async () => {
  const { ctl, state, calls } = harness({ view: { selected: 'mtg-roadmap', pane: 'notes' } });
  const field = (name, extra) => ({ dataset: { make: 'mtg-roadmap' }, name, closest: () => null, ...extra });
  assert.equal(ctl.input(field('template', { type: 'radio', checked: true, value: 'short-summary' })), true);
  ctl.input(field('wishes', { type: 'textarea', value: 'Only the decisions' }));
  ctl.input(field('findTasks', { type: 'checkbox', checked: false }));
  ctl.input(field('remember', { type: 'checkbox', checked: true }));
  assert.deepEqual(state.meetings.makeForm['mtg-roadmap'], { templateId: 'short-summary', wishes: 'Only the decisions', findTasks: false, remember: true });
  // An unchecked radio (the one left) changes nothing.
  ctl.input(field('template', { type: 'radio', checked: false, value: 'meeting-notes' }));
  assert.equal(state.meetings.makeForm['mtg-roadmap'].templateId, 'short-summary');
  // Sent: queued with those choices, and the form starts afresh next time.
  const f = form({ template: 'short-summary', wishes: 'Only the decisions', remember: 'on' });
  await ctl.submit({ dataset: { form: 'meeting-notes', id: 'mtg-roadmap' } }, f);
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', { meetingId: 'mtg-roadmap', templateId: 'short-summary', wishes: 'Only the decisions', findTasks: false, remember: true }]);
  assert.equal(state.meetings.makeForm['mtg-roadmap'], undefined);
  // Left for another meeting: forgotten.
  ctl.input(field('wishes', { type: 'textarea', value: 'Draft' }));
  await ctl.handle('meeting-select', control({ id: 'mtg-release' }));
  assert.equal(state.meetings.makeForm['mtg-roadmap'], undefined);
  // A refused send keeps them to try again.
  const refused = harness({ view: { selected: 'mtg-roadmap', pane: 'notes' }, answers: { meeting_notes: failure('folder_missing') } });
  refused.ctl.input({ dataset: { make: 'mtg-roadmap' }, name: 'wishes', type: 'textarea', value: 'Keep me', closest: () => null });
  await refused.ctl.submit({ dataset: { form: 'meeting-notes', id: 'mtg-roadmap' } }, form({ template: 'meeting-notes', wishes: 'Keep me', findTasks: 'on' }));
  assert.equal(refused.state.meetings.makeForm['mtg-roadmap'].wishes, 'Keep me');
});

test('Make notes for all and Check all go on past one meeting’s problem and stop at one that would repeat', async () => {
  const tried = (calls, op) => calls.mutate.filter(([o]) => o === op).map(([, d]) => d.meetingId);
  // A missing folder: the others are still queued, and the summary says which one needs you.
  let h = harness({ answers: { meeting_notes: d => { if (d.meetingId === 'mtg-roadmap') throw failure('folder_missing', 'The meeting folder was moved or deleted.'); return { queued: true }; } } });
  await h.ctl.handle('meeting-make-all', control({}));
  assert.equal(tried(h.calls, 'meeting_notes').length, 3, 'every meeting was tried');
  let summary = h.calls.toasts.at(-1);
  assert.equal(summary.message, 'Making notes for 2 of 3 meetings · 1 needs you: “Roadmap review” (its folder is gone).');
  assert.equal(summary.tone, 'info');
  assert.equal(summary.action.label, 'Open it');
  await summary.action.run();
  assert.equal(h.state.meetings.selected, 'mtg-roadmap');
  // None could be queued: an error, still naming them, the first one opens.
  h = harness({ answers: { meeting_notes: failure('transcript_missing', 'Teams no longer has this transcript.') } });
  await h.ctl.handle('meeting-make-all', control({}));
  assert.equal(tried(h.calls, 'meeting_notes').length, 3);
  summary = h.calls.toasts.at(-1);
  assert.match(summary.message, /^No notes were started · 3 meetings need you: “[^”]+”, “[^”]+”, “[^”]+” \(Teams no longer has the transcript\)\.$/);
  assert.equal(summary.tone, 'error');
  assert.equal(summary.action.label, 'Open the first');
  // Signed out would repeat for every meeting: one try and its fix, with what was queued before.
  let n = 0;
  h = harness({ answers: { meeting_notes: () => { if (++n === 2) throw failure('needs_login', 'Connect Microsoft.'); return { queued: true }; } } });
  await h.ctl.handle('meeting-make-all', control({}));
  assert.equal(tried(h.calls, 'meeting_notes').length, 2);
  assert.ok(h.calls.toasts.some(t => t.action?.label === 'Sign in to Microsoft'), 'its fix');
  assert.equal(h.calls.toasts.at(-1).message, 'Making notes for 1 of 3 meetings. The others wait until that’s fixed.');
  // Check all: the same rules.
  const s = snapshot();
  s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-release').data.state = 'pending';
  h = harness({ s, answers: { meeting_check: d => { if (d.meetingId === 'mtg-release') throw failure('transcript_blocked', 'Teams didn’t return this meeting.'); return { queued: true }; } } });
  await h.ctl.handle('meeting-check-all', control({}));
  const checked = tried(h.calls, 'meeting_check');
  const waiting = meetingItems(s, NOW).filter(m => m.state === 'pending' && !m.run).map(m => m.id);
  assert.deepEqual(checked, waiting, 'every waiting meeting was checked');
  assert.ok(checked.indexOf('mtg-release') < checked.length - 1, `it went on past the blocked one: ${checked.join()}`);
  assert.equal(h.calls.toasts.at(-1).message, `Checking Teams for ${checked.length - 1} of ${checked.length} transcripts · 1 needs you: “Release 2.4 go/no-go” (its organizer’s Teams doesn’t share it).`);
  h = harness({ s, answers: { meeting_check: failure('offline', 'Microsoft can’t be reached.') } });
  await h.ctl.handle('meeting-check-all', control({}));
  assert.equal(tried(h.calls, 'meeting_check').length, 1, 'offline would repeat');
});

test('naming a speaker says who the voice was, by the name the transcript shows', async () => {
  const { ctl, calls } = harness();
  await ctl.handle('meeting-speaker', control({ id: 'mtg-philips', voice: '@1', name: 'Speaker 1' }, { value: 'jordan.lee@example.test', selectedOptions: [{ textContent: 'Jordan Lee' }] }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_speakers', { meetingId: 'mtg-philips', voice: '@1', address: 'jordan.lee@example.test' }]);
  assert.equal(calls.toasts.at(-1).message, 'Speaker 1 is Jordan Lee');
  // Without the shown name, a Teams voice id still reads as a speaker.
  await ctl.handle('meeting-speaker', control({ id: 'mtg-philips', voice: '@2' }, { value: 'sam@example.test', selectedOptions: [{ textContent: 'Sam Okafor' }] }));
  assert.equal(calls.toasts.at(-1).message, 'Speaker 2 is Sam Okafor');
});

test('Delete and Use this version say which version was shown, so a newer one is never lost', async () => {
  const { ctl, calls, record } = harness();
  const shown = id => record('mtg-philips').data.docs.find(d => d.id === id);
  const summary = { ...shown('short-summary') };
  await ctl.handle('doc-delete', control({ id: 'mtg-philips', doc: 'short-summary' }));
  // A run made a new version while the dialog was open: the delete still names the one shown.
  shown('short-summary').version += 1;
  shown('short-summary').rev += 1;
  await calls.modals.at(-1).onConfirm();
  assert.deepEqual(calls.mutate.at(-1), ['meeting_doc', { meetingId: 'mtg-philips', docId: 'short-summary', action: 'delete', baseVersion: summary.version, baseRev: summary.rev }]);
  const notes = shown('meeting-notes');
  await ctl.handle('doc-use-version', control({ id: 'mtg-philips', doc: 'meeting-notes', version: '1' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_doc', { meetingId: 'mtg-philips', docId: 'meeting-notes', action: 'version', version: 1, baseVersion: notes.version, baseRev: notes.rev }]);
});

// ---------------------------------------------------------------- the calmer list: hiding and folding

const HIDDEN_KEY = 'codemie.meetings.hidden';
const lastPref = calls => JSON.parse(calls.prefs.filter(([k]) => k === HIDDEN_KEY).at(-1)?.[1] || 'null');
const withSeries = (s, ids, series = 'series-review') => {
  for (const id of ids) s.records.find(r => r.kind === 'event' && r.id === id).data.seriesId = series;
  return s;
};

test('hide saves the preference and Undo brings it back', async () => {
  const { ctl, state, calls } = harness({ view: { selected: 'mtg-philips' } });
  await ctl.handle('meeting-hide', control({ id: 'mtg-roadmap' }));
  assert.deepEqual(lastPref(calls), { ids: ['mtg-roadmap'], series: [] });
  assert.deepEqual(state.meetings.hidden.ids, ['mtg-roadmap']);
  const t = calls.toasts.at(-1);
  assert.match(t.message, /Roadmap review/);
  assert.equal(t.action?.label, 'Undo');
  await t.action.run();
  assert.deepEqual(lastPref(calls), { ids: [], series: [] });
  assert.deepEqual(state.meetings.hidden.ids, []);
});

test('hide every in a series, and show again takes the id and its series', async () => {
  const s = withSeries(snapshot(), ['mtg-roadmap', 'mtg-critique']);
  const { ctl, state, calls } = harness({ s, view: { selected: 'mtg-philips' } });
  await ctl.handle('meeting-hide-series', control({ id: 'mtg-roadmap' }));
  assert.deepEqual(lastPref(calls), { ids: [], series: ['series-review'] });
  assert.match(calls.toasts.at(-1).message, /Every “Roadmap review” is hidden/);
  await ctl.handle('meeting-hide', control({ id: 'mtg-critique' }));
  await ctl.handle('meeting-unhide', control({ id: 'mtg-critique' }));
  assert.deepEqual(state.meetings.hidden, { ids: [], series: [] }, 'both the id and its series');
  assert.deepEqual(lastPref(calls), { ids: [], series: [] });
});

test('hiding the selected meeting opens the next visible one', async () => {
  const { ctl, state, s } = harness({ view: { selected: 'mtg-release' } });
  const order = listOrder(listModel(s, state.meetings, { now: NOW, zone: 'UTC' }), state.meetings);
  const at = order.indexOf('mtg-release');
  await ctl.handle('meeting-hide', control({ id: 'mtg-release' }));
  assert.equal(state.meetings.selected, order[at + 1]);
  // The last one: the one before it.
  const last = listOrder(listModel(s, state.meetings, { now: NOW, zone: 'UTC' }), state.meetings);
  state.meetings.selected = last.at(-1);
  await ctl.handle('meeting-hide', control({ id: last.at(-1) }));
  assert.equal(state.meetings.selected, last.at(-2));
  // Shown greyed: the selection stays.
  state.meetings.showHidden = true;
  const keep = state.meetings.selected;
  await ctl.handle('meeting-hide', control({ id: keep }));
  assert.equal(state.meetings.selected, keep);
});

test('a day folds; alt keeps only that day open; fold all and unfold all', async () => {
  const { ctl, state, s } = harness({ view: { selected: 'mtg-philips' } });
  const keys = listModel(s, state.meetings, { now: NOW, zone: 'UTC' }).days.map(d => d.key);
  assert.ok(keys.length >= 2, keys.join());
  await ctl.handle('meeting-day-fold', control({ day: keys[0] }));
  assert.deepEqual(state.meetings.folded, { [keys[0]]: true });
  await ctl.handle('meeting-day-fold', control({ day: keys[0] }));
  assert.deepEqual(state.meetings.folded, {});
  await ctl.handle('meeting-day-fold', control({ day: keys[1] }), { alt: true });
  assert.deepEqual(Object.keys(state.meetings.folded).sort(), keys.filter(k => k !== keys[1]).sort());
  await ctl.handle('meeting-unfold-all', control());
  assert.deepEqual(state.meetings.folded, {});
  await ctl.handle('meeting-fold-all', control());
  assert.deepEqual(Object.keys(state.meetings.folded).sort(), [...keys].sort());
  await ctl.handle('meeting-needs-fold', control());
  assert.equal(state.meetings.needsFolded, true);
});

test('the filter menu keeps the selection visible; the switches toggle', async () => {
  const { ctl, state } = harness({ view: { selected: 'mtg-roadmap' } });
  await ctl.handle('meeting-filter', control({ filter: 'ready' }));
  assert.equal(state.meetings.filter, 'ready');
  assert.equal(state.meetings.selected, 'mtg-philips');
  await ctl.handle('meeting-filter', control({ filter: 'needs' }));
  assert.ok(['mtg-release', 'mtg-vendor', 'mtg-northwind', 'mtg-roadmap', 'mtg-critique'].includes(state.meetings.selected));
  await ctl.handle('meeting-show-none', control());
  assert.equal(state.meetings.showNone, true);
  await ctl.handle('meeting-show-none', control());
  assert.equal(state.meetings.showNone, false);
  await ctl.handle('meeting-show-hidden', control());
  assert.equal(state.meetings.showHidden, true);
  await ctl.handle('meeting-search-open', control());
  assert.equal(state.meetings.searchOpen, true);
});

test('contextMenu opens the row menu and Escape closes it', async () => {
  const { ctl, state, calls } = harness({ view: { selected: 'mtg-philips' } });
  await ctl.contextMenu('mtg-roadmap', 40, 120);
  assert.deepEqual(state.meetings.rowMenu, { id: 'mtg-roadmap', x: 40, y: 120 });
  assert.ok(calls.render > 0);
  assert.equal(await ctl.key({ key: 'Escape', target: { closest: () => null } }), true);
  assert.equal(state.meetings.rowMenu, null);
  await ctl.contextMenu('mtg-roadmap', 40, 120);
  await ctl.handle('meeting-hide', control({ id: 'mtg-roadmap' }));
  assert.equal(state.meetings.rowMenu, null, 'any menu action closes it');
});

test('↑/↓ skips folded days and hidden meetings', async () => {
  const { ctl, state, s } = harness({ view: { selected: null } });
  const model = listModel(s, state.meetings, { now: NOW, zone: 'UTC' });
  const lastNeed = model.needs.at(-1).id;
  state.meetings.selected = lastNeed;
  state.meetings.folded = { [model.days[0].key]: true };
  await ctl.key({ key: 'ArrowDown', target: { closest: () => null } });
  assert.equal(state.meetings.selected, model.days[1].items[0].id, 'past the folded day');
  state.meetings.hidden = { ids: [model.days[1].items[0].id], series: [] };
  state.meetings.selected = lastNeed;
  await ctl.key({ key: 'ArrowDown', target: { closest: () => null } });
  assert.notEqual(state.meetings.selected, model.days[1].items[0].id, 'past the hidden one');
});

test('Make notes for all leaves hidden meetings alone', async () => {
  const { ctl, calls } = harness({ view: { selected: 'mtg-philips', hidden: { ids: ['mtg-roadmap'], series: [] } } });
  await ctl.handle('meeting-make-all', control());
  const made = calls.mutate.filter(([op]) => op === 'meeting_notes').map(([, d]) => d.meetingId).sort();
  assert.deepEqual(made, ['mtg-release', 'mtg-vendor']);
});

test('/ opens the search field, not while typing', async () => {
  const { ctl, state, calls } = harness({ view: { selected: 'mtg-philips' } });
  assert.equal(await ctl.key({ key: '/', target: { closest: sel => (sel.includes('input') ? { tagName: 'INPUT' } : null) } }), false);
  assert.equal(state.meetings.searchOpen, false);
  assert.equal(await ctl.key({ key: '/', target: { closest: () => null } }), true);
  assert.equal(state.meetings.searchOpen, true);
  assert.deepEqual(calls.focus.at(-1), '#meetings-search');
});

test('"Who is this?" on an unnamed line goes to that voice in the transcript\'s speaker list', async () => {
  const { ctl, calls } = harness({ view: { selected: 'mtg-philips', pane: 'transcript' } });
  await ctl.handle('meeting-name-speaker', control({ voice: '@1' }));
  assert.equal(calls.focus.at(-1), 'select[data-action="meeting-speaker"][data-voice="@1"]');
});

test('Make notes for all takes the card’s meetings: a search narrows both the label and the run', async () => {
  const { ctl, calls } = harness({ view: { selected: 'mtg-philips', q: 're' } });
  await ctl.handle('meeting-make-all', control());
  const made = calls.mutate.filter(([op]) => op === 'meeting_notes').map(([, d]) => d.meetingId).sort();
  assert.deepEqual(made, ['mtg-release', 'mtg-roadmap'], 'Vendor onboarding is not on screen');
});

test('"Who is this?" scrolls the speaker list into view', async () => {
  const { ctl, calls } = harness({ view: { selected: 'mtg-philips', pane: 'transcript' } });
  await ctl.handle('meeting-name-speaker', control({ voice: '@1' }));
  assert.deepEqual(calls.focusOpts, { scroll: true });
});

// ---------------------------------------------------------------- polish after the review

test('hiding the open meeting clears its transcript filters for the next one, and Undo too', async () => {
  const filters = { tq: 'pilot', speaker: 'sam@example.test', focusLine: 3, peopleAll: 'mtg-release' };
  const { ctl, state, calls } = harness({ view: { selected: 'mtg-release', ...filters } });
  await ctl.handle('meeting-hide', control({ id: 'mtg-release' }));
  assert.notEqual(state.meetings.selected, 'mtg-release');
  assert.deepEqual([state.meetings.tq, state.meetings.speaker, state.meetings.focusLine, state.meetings.peopleAll], ['', '', null, null]);
  Object.assign(state.meetings, filters);
  await calls.toasts.at(-1).action.run();
  assert.equal(state.meetings.selected, 'mtg-release');
  assert.deepEqual([state.meetings.tq, state.meetings.speaker, state.meetings.focusLine, state.meetings.peopleAll], ['', '', null, null]);
});

test('Undo on an earlier hide keeps the later ones', async () => {
  const s = withSeries(snapshot(), ['mtg-roadmap', 'mtg-critique']);
  const { ctl, state, calls } = harness({ s, view: { selected: 'mtg-philips' } });
  await ctl.handle('meeting-hide', control({ id: 'mtg-vendor' }));
  const undoVendor = calls.toasts.at(-1).action;
  await ctl.handle('meeting-hide-series', control({ id: 'mtg-roadmap' }));
  const undoSeries = calls.toasts.at(-1).action;
  await ctl.handle('meeting-hide', control({ id: 'mtg-northwind' }));
  await undoVendor.run();
  assert.deepEqual(state.meetings.hidden, { ids: ['mtg-northwind'], series: ['series-review'] });
  await undoSeries.run();
  assert.deepEqual(state.meetings.hidden, { ids: ['mtg-northwind'], series: [] });
  assert.deepEqual(lastPref(calls), { ids: ['mtg-northwind'], series: [] });
});

test('↑/↓ from a meeting inside a folded day goes on from where it sits', async () => {
  const { ctl, state, s } = harness({ view: { selected: null } });
  const model = listModel(s, state.meetings, { now: NOW, zone: 'UTC' });
  const [first, second] = model.days;
  state.meetings.selected = first.items[0].id;
  state.meetings.folded = { [first.key]: true };
  await ctl.key({ key: 'ArrowDown', target: { closest: () => null } });
  assert.equal(state.meetings.selected, second.items[0].id, 'the next row after the folded day');
  state.meetings.selected = first.items[0].id;
  await ctl.key({ key: 'ArrowUp', target: { closest: () => null } });
  assert.equal(state.meetings.selected, model.needs.at(-1).id, 'the row above the folded day');
});

test('opening a meeting unfolds the day or the card that holds it', async () => {
  const { ctl, state, s } = harness({ view: { selected: 'mtg-roadmap' } });
  const day = listModel(s, state.meetings, { now: NOW, zone: 'UTC' }).days.find(d => d.items.some(m => m.id === 'mtg-philips')).key;
  state.meetings.folded = { [day]: true, other: true };
  await ctl.open('mtg-philips');
  assert.deepEqual(state.meetings.folded, { other: true });
  state.meetings.needsFolded = true;
  await ctl.open('mtg-critique');
  assert.equal(state.meetings.needsFolded, false);
});

test('"+n more" keeps the people list open', async () => {
  const { ctl, state } = harness({ view: { selected: 'mtg-philips' } });
  let closed = false;
  await ctl.handle('meeting-people-all', control({ id: 'mtg-philips' }, { closest: () => ({ removeAttribute: () => { closed = true; } }) }));
  assert.equal(state.meetings.peopleAll, 'mtg-philips');
  assert.equal(closed, false);
});

// ---------------------------------------------------------------- the action items column

test('Add moves the ticked tasks once, even on a double click; Undo moves only those back', async () => {
  const calls = [];
  const taskTarget = {
    label: 'Tasks',
    add: async ids => { calls.push(['add', ids]); return { done: [...ids], failed: [] }; },
    undo: async ids => { calls.push(['undo', ids]); return { done: [...ids], failed: [] }; },
  };
  const { ctl, state, s } = harness({ taskTarget });
  // mtg-philips: task-endpoint (mine, sure) ticks itself; task-pilot-list (Sam's) doesn't.
  const [p1, p2] = [ctl.handle('meeting-items-add', control({ id: 'mtg-philips' })), ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }))];
  await Promise.all([p1, p2]);
  assert.deepEqual(calls.filter(c => c[0] === 'add'), [['add', ['task-endpoint']]], 'one add, even from a double click');
  assert.deepEqual(state.meetings.added, { meetingId: 'mtg-philips', ids: ['task-endpoint'] });
  taskRecord(s, 'task-endpoint').data.status = 'todo'; // where the add put it
  await ctl.handle('meeting-items-undo', control({ id: 'mtg-philips' }));
  assert.deepEqual(calls.filter(c => c[0] === 'undo'), [['undo', ['task-endpoint']]]);
  assert.equal(state.meetings.added, null);
  assert.deepEqual(state.meetings.ticked['mtg-philips'], ['task-endpoint'], 'the tick comes back');
});

test('a re-render keeps ticks; a task that left review leaves the ticks', async () => {
  const s = snapshot();
  // A third review task ("Review Focus 3"), Sam's: it starts unticked, like task-pilot-list.
  s.records.push({
    id: 'task-focus-3', kind: 'commitment', source: 'claude',
    data: { text: 'Review Focus 3', owner: 'sam.okafor@example.test', ownerName: 'Sam Okafor', status: 'review', meetingId: 'mtg-philips', line: 10 },
    connectionId: 'fixture-account', workspaceId: null, revision: 'r-task-focus-3', updatedAt: NOW - 100,
  });
  const { ctl, state } = harness({ s });
  await ctl.handle('meeting-item-tick', control({ id: 'mtg-philips', task: 'task-focus-3' }, { checked: true }));
  assert.deepEqual(state.meetings.ticked['mtg-philips'].sort(), ['task-endpoint', 'task-focus-3']);
  // A re-render (another action touching the column) keeps both ticks.
  await ctl.handle('meeting-item-open', control({ id: 'mtg-philips', task: 'task-endpoint' }));
  assert.deepEqual(state.meetings.ticked['mtg-philips'].sort(), ['task-endpoint', 'task-focus-3']);
  // task-focus-3 leaves To review: the next time the column's ticks are read, it drops out.
  s.records.find(r => r.id === 'task-focus-3').data.status = 'todo';
  await ctl.handle('meeting-item-tick', control({ id: 'mtg-philips', task: 'task-pilot-list' }, { checked: true }));
  assert.deepEqual(state.meetings.ticked['mtg-philips'].sort(), ['task-endpoint', 'task-pilot-list']);
});

test('a failed add keeps the row ticked and shows why', async () => {
  const taskTarget = {
    label: 'Tasks',
    add: async ids => ({ done: [], failed: ids.map(id => ({ id, message: 'Todoist is unreachable.' })) }),
    undo: async () => ({ done: [], failed: [] }),
  };
  const { ctl, state } = harness({ taskTarget });
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  assert.deepEqual(state.meetings.ticked['mtg-philips'], ['task-endpoint']);
  assert.deepEqual(state.meetings.addError, { meetingId: 'mtg-philips', message: 'Todoist is unreachable.' });
  assert.deepEqual(state.meetings.added, { meetingId: 'mtg-philips', ids: [] });
});

test('a tick made on another task while Add is in flight survives the merge (fix round 1, Review Focus 3)', async () => {
  let resolveAdd;
  const taskTarget = {
    label: 'Tasks',
    add: async ids => new Promise(resolve => { resolveAdd = () => resolve({ done: [...ids], failed: [] }); }),
    undo: async () => ({ done: [], failed: [] }),
  };
  const { ctl, state } = harness({ taskTarget });
  const adding = ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  // While task-endpoint's add is in flight, Sam's row is ticked too.
  await ctl.handle('meeting-item-tick', control({ id: 'mtg-philips', task: 'task-pilot-list' }, { checked: true }));
  assert.deepEqual(state.meetings.ticked['mtg-philips'].sort(), ['task-endpoint', 'task-pilot-list']);
  resolveAdd();
  await adding;
  // task-endpoint is gone (this add moved it); the interleaved tick on task-pilot-list survives.
  assert.deepEqual(state.meetings.ticked['mtg-philips'], ['task-pilot-list']);
  assert.deepEqual(state.meetings.added, { meetingId: 'mtg-philips', ids: ['task-endpoint'] });
});

test('a rejecting task target keeps the ticks, shows the error, and never throws unhandled', async () => {
  const taskTarget = {
    label: 'Tasks',
    add: async () => { throw new Error('Todoist timed out.'); },
    undo: async () => ({ done: [], failed: [] }),
  };
  const { ctl, state } = harness({ taskTarget });
  await assert.doesNotReject(ctl.handle('meeting-items-add', control({ id: 'mtg-philips' })));
  assert.deepEqual(state.meetings.ticked['mtg-philips'], ['task-endpoint']);
  assert.deepEqual(state.meetings.addError, { meetingId: 'mtg-philips', message: 'Todoist timed out.' });
  assert.deepEqual(state.meetings.added, { meetingId: 'mtg-philips', ids: [] });
  // The in-flight guard was released: a retry can run.
  const calls = [];
  taskTarget.add = async ids => { calls.push(ids); return { done: ids, failed: [] }; };
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  assert.deepEqual(calls, [['task-endpoint']]);
});

test('a rejecting Undo keeps "Added · Undo" so it can be tried again, and toasts rather than throwing', async () => {
  const taskTarget = { label: 'Tasks', add: async ids => ({ done: ids, failed: [] }), undo: async () => { throw new Error('Todoist timed out.'); } };
  const { ctl, state, calls, s } = harness({ taskTarget });
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  taskRecord(s, 'task-endpoint').data.status = 'todo';
  const added = state.meetings.added;
  await assert.doesNotReject(ctl.handle('meeting-items-undo', control({ id: 'mtg-philips' })));
  assert.deepEqual(state.meetings.added, added, 'kept, so Undo is still there to retry');
  assert.match(calls.toasts.at(-1).message, /Todoist timed out\./);
});

test('"+ Add" and an open row close when the person leaves the meeting (fix round 1)', async () => {
  const { ctl, state } = harness();
  await ctl.handle('meeting-item-add-open', control({ id: 'mtg-philips' }));
  await ctl.handle('meeting-item-open', control({ id: 'mtg-philips', task: 'task-endpoint' }));
  assert.equal(state.meetings.addOpen, true);
  assert.equal(state.meetings.itemOpen, 'task-endpoint');
  await ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
  assert.equal(state.meetings.addOpen, false, 'the next meeting does not inherit the open form');
  assert.equal(state.meetings.itemOpen, null);
  // Opening a meeting from elsewhere (not just the list's selection) resets them too.
  await ctl.handle('meeting-item-add-open', control({ id: 'mtg-roadmap' }));
  assert.equal(state.meetings.addOpen, true);
  await ctl.open('mtg-philips');
  assert.equal(state.meetings.addOpen, false);
});

test('the add error and "Added · Undo" belong to their meeting: leaving it clears them', async () => {
  const taskTarget = {
    label: 'Tasks',
    add: async ids => ({ done: [], failed: ids.map(id => ({ id, message: 'Todoist is unreachable.' })) }),
    undo: async () => ({ done: [], failed: [] }),
  };
  const { ctl, state } = harness({ taskTarget, view: { selected: 'mtg-philips' } });
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  assert.equal(state.meetings.addError?.meetingId, 'mtg-philips');
  await ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
  assert.equal(state.meetings.addError, null, 'the next meeting does not show it');
  assert.equal(state.meetings.added, null);
  // A successful add, then leaving: no Undo waits on the way back.
  taskTarget.add = async ids => ({ done: ids, failed: [] });
  await ctl.open('mtg-philips');
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  assert.equal(state.meetings.added?.meetingId, 'mtg-philips');
  await ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
  assert.equal(state.meetings.added, null);
});

test('Undo never moves back a task changed since the add (finished on the Tasks page): only those still in To do', async () => {
  const calls = [];
  const taskTarget = {
    label: 'Tasks',
    add: async ids => ({ done: ids, failed: [] }),
    undo: async ids => { calls.push(ids); return { done: ids, failed: [] }; },
  };
  const { ctl, state, s } = harness({ taskTarget });
  await ctl.handle('meeting-item-tick', control({ id: 'mtg-philips', task: 'task-pilot-list' }, { checked: true }));
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  assert.deepEqual([...state.meetings.added.ids].sort(), ['task-endpoint', 'task-pilot-list']);
  taskRecord(s, 'task-endpoint').data.status = 'todo';
  taskRecord(s, 'task-pilot-list').data.status = 'done'; // finished since
  await ctl.handle('meeting-items-undo', control({ id: 'mtg-philips' }));
  assert.deepEqual(calls, [['task-endpoint']], 'the finished task stays done');
  // Nothing left to undo: no undo call at all.
  calls.length = 0;
  state.meetings.added = { meetingId: 'mtg-philips', ids: ['task-pilot-list'] };
  await ctl.handle('meeting-items-undo', control({ id: 'mtg-philips' }));
  assert.deepEqual(calls, []);
  assert.equal(state.meetings.added, null);
});

test('Undo reads the target’s failures: says why, keeps Undo for those, re-ticks only the ones moved back', async () => {
  const taskTarget = {
    label: 'Tasks',
    add: async ids => ({ done: ids, failed: [] }),
    undo: async ids => ({ done: ids.filter(id => id !== 'task-pilot-list'), failed: [{ id: 'task-pilot-list', message: 'This task is no longer there.' }] }),
  };
  const { ctl, state, s } = harness({ taskTarget });
  await ctl.handle('meeting-item-tick', control({ id: 'mtg-philips', task: 'task-pilot-list' }, { checked: true }));
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  taskRecord(s, 'task-endpoint').data.status = 'todo';
  taskRecord(s, 'task-pilot-list').data.status = 'todo';
  state.meetings.ticked['mtg-philips'] = [];
  await ctl.handle('meeting-items-undo', control({ id: 'mtg-philips' }));
  assert.deepEqual(state.meetings.ticked['mtg-philips'], ['task-endpoint'], 'only the moved-back one is ticked again');
  assert.deepEqual(state.meetings.added, { meetingId: 'mtg-philips', ids: ['task-pilot-list'] }, 'Undo stays for the one that failed');
  assert.deepEqual(state.meetings.addError, { meetingId: 'mtg-philips', message: 'This task is no longer there.' });
});

test('the task target’s label is the one the page draws', () => {
  const { ctl } = harness({ taskTarget: { label: 'Todoist', add: async () => ({ done: [], failed: [] }), undo: async () => ({ done: [], failed: [] }) } });
  assert.equal(ctl.taskLabel(), 'Todoist');
  assert.equal(harness().ctl.taskLabel(), 'Tasks');
});

test('a double click on "Add 2 to Todoist" saves each task once; Undo is one task_withdraw', async () => {
  const saves = [];
  const withdrawn = [];
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const taskTarget = providerTaskTarget({
    label: 'Todoist',
    moveTask: async (id, status, opts) => { await gate; saves.push([id, status, opts]); },
    withdraw: async ids => { withdrawn.push(ids); return { done: ids.length, failed: 0 }; },
  });
  const { ctl, state, s } = harness({ taskTarget });
  await ctl.handle('meeting-item-tick', control({ id: 'mtg-philips', task: 'task-pilot-list' }, { checked: true }));
  assert.equal(ctl.taskLabel(), 'Todoist');
  const first = ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  const second = ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  release();
  await Promise.all([first, second]);
  assert.deepEqual(saves.map(([id]) => id).sort(), ['task-endpoint', 'task-pilot-list'], 'each saved once');
  assert.ok(saves.every(([, status, opts]) => status === 'todo' && opts.log === 'Accepted from review'));
  for (const id of ['task-endpoint', 'task-pilot-list']) taskRecord(s, id).data.status = 'todo';
  await ctl.handle('meeting-items-undo', control({ id: 'mtg-philips' }));
  assert.equal(withdrawn.length, 1, 'one task_withdraw');
  assert.deepEqual(withdrawn[0].sort(), ['task-endpoint', 'task-pilot-list']);
  assert.equal(state.meetings.added, null);
});

test('a partial task_withdraw re-ticks exactly the tasks that went back; the one still sent keeps Undo', async () => {
  const s = snapshot();
  s.taskProvider = { active: 'plugin:todoist', name: 'Todoist' };
  for (const r of s.records.filter(x => x.kind === 'commitment')) r.data.provider = 'plugin:todoist';
  const taskTarget = activeTaskTarget({
    snap: () => s,
    moveTask: async id => { taskRecord(s, id).data.status = 'todo'; },
    // Native moved task-endpoint back; task-pilot-list failed and is still in Todoist.
    withdraw: async () => { taskRecord(s, 'task-endpoint').data.status = 'review'; return { done: 1, failed: 1 }; },
  });
  const { ctl, state } = harness({ s, taskTarget });
  await ctl.handle('meeting-item-tick', control({ id: 'mtg-philips', task: 'task-pilot-list' }, { checked: true }));
  await ctl.handle('meeting-items-add', control({ id: 'mtg-philips' }));
  state.meetings.ticked['mtg-philips'] = [];
  await ctl.handle('meeting-items-undo', control({ id: 'mtg-philips' }));
  assert.deepEqual(state.meetings.ticked['mtg-philips'], ['task-endpoint'], 'the one that went back is ticked again');
  assert.deepEqual(state.meetings.added, { meetingId: 'mtg-philips', ids: ['task-pilot-list'] }, 'Undo stays for the one still sent');
  assert.match(state.meetings.addError.message, /1 of 2 couldn’t go back to review/);
});

/** mtg-philips with three more documents: five tabs, the fifth (doc:extra-3) under More ▾. */
function fiveTabs(s) {
  const meeting = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  const extra = [1, 2, 3].map(n => ({
    id: `extra-${n}`, name: `Extra ${n}`, template: `extra-${n}`, file: `notes.extra-${n}.md`,
    auto: false, createdAt: 0, updatedAt: 0, rev: 1, version: 1, versions: [], wishes: null,
  }));
  meeting.data = { ...meeting.data, docs: [...meeting.data.docs, ...extra] };
  return s;
}

test('a summary tab chosen focuses its tab, or More ▾ when it sits under it, also from a narrow panel tab (ruling 18)', async () => {
  const { ctl, state, calls } = harness({ s: fiveTabs(snapshot()), view: { selected: 'mtg-philips' } });
  ctl.ensureSelection();
  ctl.resized(700);
  await ctl.handle('meeting-narrow-tab', control({ tab: 'files' }));
  await ctl.handle('meeting-summary-tab', control({ id: 'mtg-philips', key: 'doc:extra-1' }));
  assert.deepEqual([state.meetings.narrow.tab, calls.focus.at(-1)], ['summary', '.ws-mtg-tabs [aria-selected="true"]']);
  await ctl.handle('meeting-narrow-tab', control({ tab: 'files' }));
  await ctl.handle('meeting-summary-tab', control({ id: 'mtg-philips', key: 'doc:extra-3' }));
  assert.deepEqual([state.meetings.narrow.tab, calls.focus.at(-1)], ['summary', '.ws-mtg-tabs .ws-mtg-more']);
});

test('←/→ onto a More tab focuses More ▾ (visible), and ←/→ from More ▾ goes on', async () => {
  const { ctl, state, calls } = harness({ s: fiveTabs(snapshot()), view: { selected: 'mtg-philips', pane: 'summary', summaryTab: { 'mtg-philips': 'doc:extra-2' } } });
  const tab = { closest: sel => (sel.includes('ws-mtg-tabs') && !sel.includes('details') ? {} : null) };
  assert.equal(await ctl.key({ key: 'ArrowRight', target: tab }), true);
  assert.equal(state.meetings.summaryTab['mtg-philips'], 'doc:extra-3');
  assert.equal(calls.focus.at(-1), '.ws-mtg-tabs .ws-mtg-more', 'never the hidden menu item');
  // From More ▾ itself (not a role=tab), the arrows still move.
  const more = { closest: sel => (sel.includes('ws-mtg-more') ? {} : null) };
  assert.equal(await ctl.key({ key: 'ArrowLeft', target: more }), true);
  assert.equal(state.meetings.summaryTab['mtg-philips'], 'doc:extra-2');
  assert.equal(calls.focus.at(-1), '.ws-mtg-tabs [aria-selected="true"]');
  // With the More menu open, the arrows are the menu's.
  const open = { closest: sel => (sel.includes('ws-mtg-more') || sel.includes('details[open]') ? {} : null) };
  assert.equal(await ctl.key({ key: 'ArrowLeft', target: open }), false);
});

test('while a More tab is shown, the first visible tab stays the tablist’s Tab stop', () => {
  const s = fiveTabs(snapshot());
  const html = page(s, { selected: 'mtg-philips', pane: 'summary', summaryTab: { 'mtg-philips': 'doc:extra-3' } }, normalizeDock(MEETINGS_DOCK, null));
  const tabs = [...html.matchAll(/<button type="button" class="ws-mtg-tab" role="tab" data-action="meeting-summary-tab"[^>]*>/g)].map(m => m[0]);
  assert.equal(tabs.length, 4);
  assert.match(tabs[0], /tabindex="0"/, 'reachable with Tab');
  for (const t of tabs.slice(1)) assert.match(t, /tabindex="-1"/);
  assert.match(html, /<summary class="ws-mtg-tab ws-mtg-more ws-mtg-more-on"/);
  // With a visible tab shown, that tab is the stop, as before.
  const plain = page(s, { selected: 'mtg-philips', pane: 'summary', summaryTab: { 'mtg-philips': 'doc:extra-1' } }, normalizeDock(MEETINGS_DOCK, null));
  const stops = [...plain.matchAll(/<button type="button" class="ws-mtg-tab" role="tab" data-action="meeting-summary-tab"[^>]*tabindex="0"[^>]*>/g)].map(m => m[0]);
  assert.equal(stops.length, 1);
  assert.match(stops[0], /data-key="doc:extra-1"/);
});

// ---------------------------------------------------------------- Default: the original sections

/** Todoist (a fake) as the active task provider, with the fixture's tasks in it. */
function withProvider(s) {
  s.taskProvider = { active: 'plugin:todoist', name: 'Todoist' };
  for (const r of s.records) if (r.kind === 'commitment') r.data.provider = 'plugin:todoist';
  return s;
}
/** Section `tab` chosen in the dock, as the section controller tells the page (`follow`). */
function choose(d, ctl, tab) {
  const was = visibleTabs(d.layout);
  d.layout = setCollapsed(activateTab(d.layout, `mtg-${tab}`), MEETING_SECTIONS_DOCK, `mtg-${tab}`, false).layout;
  ctl.follow(visibleTabs(d.layout).filter(t => !was.includes(t)));
}

test('Default: another meeting chosen in the list keeps the section, and brings nothing into view', async () => {
  const d = sectionsDock();
  const { ctl, state, s } = harness({ mode: 'default', dock: d.dock, view: { selected: 'mtg-philips' } });
  s.settings.meetings = { ...s.settings.meetings, openOn: 'files' };
  ctl.ensureSelection();
  choose(d, ctl, 'transcript');
  assert.equal(state.meetings.pane, 'transcript');
  const before = JSON.stringify(d.layout);
  await ctl.handle('meeting-select', control({ id: 'mtg-sprint' }));
  ctl.ensureSelection();
  assert.deepEqual([state.meetings.selected, state.meetings.pane], ['mtg-sprint', 'transcript']);
  assert.deepEqual(d.shows, []);
  assert.equal(JSON.stringify(d.layout), before);
  // ↓ in the list is the same choice.
  await ctl.key({ key: 'ArrowDown', target: null, preventDefault() {} });
  ctl.ensureSelection();
  assert.notEqual(state.meetings.selected, 'mtg-sprint');
  assert.equal(state.meetings.pane, 'transcript');
  assert.deepEqual(d.shows, []);
});

test('Default: with no section in the link the saved layout decides, whatever Open a meeting on says', () => {
  const d = sectionsDock(activateTab(normalizeDock(MEETING_SECTIONS_DOCK, null), 'mtg-files'));
  const { ctl, state, s } = harness({ mode: 'default', dock: d.dock });
  s.settings.meetings = { ...s.settings.meetings, openOn: 'transcript' };
  const before = JSON.stringify(d.layout);
  ctl.arrive();
  ctl.ensureSelection();
  assert.equal(state.meetings.pane, 'files');
  assert.ok(state.meetings.selected, 'the first meeting of the list');
  assert.deepEqual(d.shows, []);
  assert.equal(JSON.stringify(d.layout), before);
  // Two sections in view: the first one, until one is chosen.
  const two = sectionsDock(moveTab(normalizeDock(MEETING_SECTIONS_DOCK, null), MEETING_SECTIONS_DOCK, 'mtg-tasks', { type: 'split', pane: 'p2', side: 'right' }).layout);
  const h = harness({ mode: 'default', dock: two.dock });
  h.ctl.ensureSelection();
  assert.equal(h.state.meetings.pane, 'notes');
  h.ctl.follow(['mtg-tasks']);
  assert.equal(h.state.meetings.pane, 'tasks');
  h.ctl.ensureSelection();
  assert.equal(h.state.meetings.pane, 'tasks', 'a section in view stays the one the hash names');
  assert.deepEqual(two.shows, []);
});

test('Default: open() goes to Notes for another meeting, keeps the same meeting’s section, and shows a section it is given', async () => {
  const d = sectionsDock();
  const { ctl, state, s } = harness({ mode: 'default', dock: d.dock, view: { selected: 'mtg-philips' } });
  s.settings.meetings = { ...s.settings.meetings, openOn: 'files' };
  ctl.ensureSelection();
  choose(d, ctl, 'transcript');
  await ctl.open('mtg-sprint');
  assert.deepEqual([state.meetings.selected, state.meetings.pane], ['mtg-sprint', 'notes']);
  assert.deepEqual(d.shows, ['mtg-notes']);
  assert.equal(paneOf(d.layout, 'mtg-notes').active, 'mtg-notes');
  // The same meeting keeps the section it shows: shown again, which changes nothing in view.
  choose(d, ctl, 'transcript');
  const inView = JSON.stringify(d.layout);
  await ctl.open('mtg-sprint');
  assert.equal(state.meetings.pane, 'transcript');
  assert.deepEqual(d.shows, ['mtg-notes', 'mtg-transcript']);
  assert.equal(JSON.stringify(d.layout), inView);
  // A section in the link is brought into view; an unknown one counts as none; Summary is Notes.
  await ctl.open('mtg-philips', 'files');
  assert.deepEqual([state.meetings.pane, d.shows.at(-1), paneOf(d.layout, 'mtg-files').active], ['files', 'mtg-files', 'mtg-files']);
  await ctl.open('mtg-sprint', 'nope');
  assert.deepEqual([state.meetings.pane, d.shows.at(-1)], ['notes', 'mtg-notes']);
  choose(d, ctl, 'files');
  await ctl.open('mtg-sprint', 'summary');
  assert.deepEqual([state.meetings.pane, d.shows.at(-1)], ['notes', 'mtg-notes']);
  // A transcript line keeps its target.
  await ctl.open('mtg-philips', 'transcript', 3);
  assert.deepEqual([state.meetings.pane, state.meetings.focusLine, d.shows.at(-1)], ['transcript', 3, 'mtg-transcript']);
  assert.equal(state.meetings.tasksLink, false);
});

test('Default: a /tasks link stays on Tasks with the action items column on, and /summary opens Notes', async () => {
  const d = sectionsDock();
  const { ctl, state, s } = harness({ mode: 'default', dock: d.dock, view: { selected: 'mtg-philips', pane: 'tasks', tasksLink: true } });
  assert.notEqual(s.settings?.meetings?.actionItems, false);
  // The window starts on the link: its section is brought into view once.
  ctl.arrive();
  ctl.ensureSelection();
  assert.deepEqual([state.meetings.pane, state.meetings.focusColumn, state.meetings.tasksLink], ['tasks', false, false]);
  assert.deepEqual(d.shows, ['mtg-tasks']);
  ctl.ensureSelection();
  assert.equal(state.meetings.pane, 'tasks');
  // From elsewhere in Connect.
  await ctl.open('mtg-sprint', 'tasks');
  ctl.ensureSelection();
  assert.deepEqual([state.meetings.pane, state.meetings.focusColumn], ['tasks', false]);
  const sum = sectionsDock(activateTab(normalizeDock(MEETING_SECTIONS_DOCK, null), 'mtg-files'));
  const h = harness({ mode: 'default', dock: sum.dock, view: { selected: 'mtg-philips', pane: 'summary' } });
  h.ctl.arrive();
  h.ctl.ensureSelection();
  assert.equal(h.state.meetings.pane, 'notes');
  assert.deepEqual(sum.shows, ['mtg-notes']);
  // Compact's start is untouched by `arrive`.
  const c = harness({ view: { selected: 'mtg-philips', pane: 'tasks', tasksLink: true } });
  c.ctl.arrive();
  assert.deepEqual([c.state.meetings.pane, c.state.meetings.tasksLink], ['tasks', true]);
});

test('Default: Review and the people popover show the Tasks section; a transcript line shows Transcript', async () => {
  const d = sectionsDock();
  const answers = { meeting_read: { segments: FOLDERS['mtg-philips'].segments } };
  const { ctl, state, calls } = harness({ mode: 'default', dock: d.dock, answers, view: { selected: 'mtg-philips', pane: 'notes' } });
  await ctl.handle('meeting-tab', control({ tab: 'tasks' }));
  assert.deepEqual([state.meetings.selected, state.meetings.pane], ['mtg-philips', 'tasks']);
  assert.deepEqual(d.shows, ['mtg-tasks']);
  assert.equal(calls.focus.at(-1), '[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-tasks"]');
  await ctl.handle('meeting-tab', control({ tab: 'nope', id: 'mtg-sprint' }));
  assert.deepEqual([state.meetings.selected, state.meetings.pane, d.shows.at(-1)], ['mtg-sprint', 'notes', 'mtg-notes']);
  await ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', line: '2' }));
  assert.deepEqual([state.meetings.selected, state.meetings.pane, state.meetings.focusLine, d.shows.at(-1)], ['mtg-philips', 'transcript', 2, 'mtg-transcript']);
  // In Compact they, and a transcript line, open the panel's tab and bring no section into view.
  const c = fakeDock();
  const shows = [];
  const h = harness({ dock: { ...c.dock, visible: () => ['mtg-list', 'mtg-meeting'], show: id => shows.push(id) }, view: { selected: 'mtg-philips', pane: 'summary' } });
  await h.ctl.handle('meeting-tab', control({ tab: 'tasks' }));
  assert.deepEqual([h.state.meetings.pane, opened(h)], ['summary', 'items']);
  await h.ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', line: '2' }));
  assert.deepEqual([h.state.meetings.pane, opened(h)], ['summary', 'transcript']);
  assert.deepEqual(shows, []);
});

test('a transcript line found after the view changed moves nobody to another section or meeting', async () => {
  for (const [from, to] of [['default', 'compact'], ['compact', 'default']]) {
    const d = sectionsDock();
    let answer;
    const answers = { meeting_read: () => new Promise(resolve => { answer = resolve; }) };
    const { ctl, state, calls, setMode } = harness({ mode: from, dock: d.dock, answers, view: { selected: 'mtg-roadmap', pane: 'notes' } });
    const late = ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', t: '00:00:05' }));
    setMode(to);
    ctl.changeView(to);
    const shows = d.shows.length;
    answer({ segments: FOLDERS['mtg-philips'].segments });
    await late;
    assert.deepEqual([state.meetings.selected, state.meetings.pane, opened({ state, mode: () => to }), state.meetings.focusLine], ['mtg-roadmap', to === 'default' ? 'notes' : 'summary', to === 'default' ? 'notes' : null, null], `${from} → ${to}`);
    assert.equal(d.shows.length, shows, 'nothing more is brought into view');
    assert.equal(calls.render, 0);
  }
});

test('Default: load reads every section in view; Esc and ←/→ are not Compact’s', async () => {
  const answers = { meeting_read: data => (data.part === 'transcript' ? { segments: [] } : data.part === 'files' ? { files: [] } : { text: '# Notes' }), meeting_text: { text: '' } };
  let layout = normalizeDock(MEETING_SECTIONS_DOCK, null);
  for (const tab of ['mtg-transcript', 'mtg-files']) layout = moveTab(layout, MEETING_SECTIONS_DOCK, tab, { type: 'split', pane: paneOf(layout, 'mtg-notes').id, side: 'right' }).layout;
  const d = sectionsDock(layout);
  const { ctl, calls, state } = harness({ mode: 'default', dock: d.dock, answers, view: { selected: 'mtg-philips' } });
  ctl.ensureSelection();
  assert.deepEqual(visibleTabs(d.layout).sort(), ['mtg-files', 'mtg-list', 'mtg-notes', 'mtg-transcript']);
  await ctl.load();
  const reads = calls.query.filter(([op]) => op === 'meeting_read').map(([, x]) => (x.docId ? `${x.part}:${x.docId}` : x.part));
  assert.deepEqual(reads.sort(), ['doc:meeting-notes', 'files', 'transcript']);
  assert.ok(calls.query.some(([op]) => op === 'meeting_text'), 'the glossary, for the transcript in view');
  // Only Notes in view: neither the files nor the glossary.
  const one = sectionsDock();
  const h = harness({ mode: 'default', dock: one.dock, answers, view: { selected: 'mtg-philips' } });
  h.ctl.ensureSelection();
  await h.ctl.load();
  assert.deepEqual(h.calls.query.map(([op, x]) => (op === 'meeting_read' ? (x.docId ? `${x.part}:${x.docId}` : x.part) : op)).sort(), ['doc:meeting-notes', 'transcript']);
  // Esc leaves the section alone, and the arrows have no summary tabs to move between.
  choose(d, ctl, 'tasks');
  const pane = state.meetings.pane;
  const renders = calls.render;
  assert.equal(await ctl.key({ key: 'Escape', target: { closest: () => null }, preventDefault() { throw new Error('Esc is not handled'); } }), false);
  assert.equal(await ctl.key({ key: 'ArrowRight', target: { closest: sel => (sel.includes('.ws-mtg-tabs') ? { dataset: {} } : null) }, preventDefault() { throw new Error('→ is not handled'); } }), false);
  assert.deepEqual([state.meetings.pane, calls.render], [pane, renders]);
});

test('changing view keeps the meeting, its filters and the document shown, whatever the panel shows', async () => {
  const d = sectionsDock(activateTab(normalizeDock(MEETING_SECTIONS_DOCK, null), 'mtg-files'));
  const kept = { selected: 'mtg-philips', filter: 'ready', q: 'phil', showNone: true, docView: { 'mtg-philips': 'short-summary' }, compareWith: { 'mtg-philips': 'meeting-notes' }, tq: 'pricing', speaker: 'sam', folded: { '2026-11-17': true } };
  const h = harness({ dock: d.dock, view: { ...kept, pane: 'summary', summaryTab: { 'mtg-philips': 'doc:short-summary' } } });
  const { ctl, state, setMode, calls } = h;
  const stays = () => assert.deepEqual(Object.fromEntries(Object.keys(kept).map(k => [k, state.meetings[k]])), kept);
  // Compact → Default: Summary is Notes, brought into view.
  setMode('default');
  ctl.changeView('default');
  assert.equal(state.meetings.pane, 'notes');
  assert.deepEqual(d.shows, ['mtg-notes']);
  stays();
  ctl.ensureSelection();
  assert.equal(state.meetings.pane, 'notes');
  // Default → Compact: the panel tab of the section, beside the same document.
  for (const [section, tab] of [['transcript', 'transcript'], ['files', 'files'], ['tasks', 'items'], ['notes', null]]) {
    state.meetings.panel = null;
    if (state.meetings.pane !== section) choose(d, ctl, section);
    assert.equal(state.meetings.pane, section);
    setMode('compact');
    ctl.changeView('compact');
    ctl.ensureSelection();
    assert.deepEqual([state.meetings.pane, opened(h), state.meetings.focusColumn, state.meetings.tasksLink, docShown(h)], ['summary', tab, false, false, 'short-summary'], section);
    stays();
    // And back: the panel beside the summary doesn't count.
    setMode('default');
    ctl.changeView('default');
    ctl.ensureSelection();
    assert.deepEqual([state.meetings.pane, d.shows.at(-1), visibleTabs(d.layout).includes('mtg-notes')], ['notes', 'mtg-notes', true], section);
    stays();
  }
  assert.deepEqual([calls.render, calls.focus], [0, []], 'the caller draws, and no focus moves');
  assert.deepEqual(calls.mutate, []);
  // A pane not chosen yet (Meetings never opened) stays unchosen: each view picks its own.
  const fresh = sectionsDock(activateTab(normalizeDock(MEETING_SECTIONS_DOCK, null), 'mtg-files'));
  const f = harness({ dock: fresh.dock });
  f.setMode('default');
  f.ctl.changeView('default');
  assert.equal(f.state.meetings.pane, null);
  assert.deepEqual(fresh.shows, []);
  f.ctl.ensureSelection();
  assert.equal(f.state.meetings.pane, 'files');
});

test('changing view from Default’s Tasks opens Action items for this meeting and moves no focus', () => {
  const d = sectionsDock();
  const h = harness({ mode: 'default', dock: d.dock, view: { selected: 'mtg-philips' } });
  h.ctl.ensureSelection();
  choose(d, h.ctl, 'tasks');
  assert.equal(h.state.meetings.pane, 'tasks');
  h.setMode('compact');
  h.ctl.changeView('compact');
  h.ctl.ensureSelection();
  h.ctl.drawn('mtg-philips');
  assert.deepEqual([h.state.meetings.pane, opened(h), h.state.meetings.focusColumn, h.calls.focus], ['summary', 'items', false, []]);
});

test('changing view with an unsaved document edit open shows it: in Default’s Notes, and in Compact’s summary', async () => {
  const answers = { meeting_read: { text: '# Notes\n\nOld' } };
  const d = sectionsDock(activateTab(normalizeDock(MEETING_SECTIONS_DOCK, null), 'mtg-transcript'));
  const h = harness({ answers, dock: d.dock, view: { selected: 'mtg-philips' } });
  const { ctl, state, setMode, calls } = h;
  ctl.ensureSelection();
  await ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.equal(ctl.input({ id: 'meeting-doc-editor', value: '# Notes\n\nMine' }), true);
  const editing = JSON.stringify(state.meetings.editing);
  // A narrow tab and Default's document moved on under the edit: Notes opens with it all the same.
  ctl.resized(700);
  await ctl.handle('meeting-narrow-tab', control({ tab: 'transcript' }));
  state.meetings.docView = { 'mtg-philips': 'short-summary' };
  setMode('default');
  ctl.changeView('default');
  ctl.ensureSelection();
  assert.deepEqual([state.meetings.pane, d.shows.at(-1), state.meetings.selected, state.meetings.docView['mtg-philips']], ['notes', 'mtg-notes', 'mtg-philips', 'meeting-notes']);
  assert.equal(JSON.stringify(state.meetings.editing), editing);
  // Default → Compact, from a section that isn't Notes: on its document, and narrow on Summary.
  calls.focus.length = 0;
  for (const [section, tab] of [['transcript', 'transcript'], ['tasks', 'items']]) {
    choose(d, ctl, section);
    assert.equal(state.meetings.pane, section);
    setMode('compact');
    ctl.changeView('compact');
    ctl.ensureSelection();
    ctl.drawn('mtg-philips');
    assert.deepEqual([state.meetings.pane, state.meetings.narrow, opened(h), docShown(h)], ['summary', { on: true, tab: 'summary', now: null }, tab, 'meeting-notes'], section);
    assert.deepEqual([state.meetings.focusColumn, calls.focus], [false, []], section);
    assert.equal(JSON.stringify(state.meetings.editing), editing);
    setMode('default');
    ctl.changeView('default');
  }
  assert.equal(state.meetings.editing.draft, '# Notes\n\nMine');
  // An edit of another meeting than the one shown is not open: the narrow tab's section opens, and
  // the edited meeting keeps the document it shows.
  setMode('compact');
  ctl.changeView('compact');
  await ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
  await ctl.handle('meeting-narrow-tab', control({ tab: 'transcript' }));
  state.meetings.docView = { 'mtg-philips': 'short-summary' };
  setMode('default');
  ctl.changeView('default');
  assert.deepEqual([state.meetings.pane, state.meetings.docView], ['transcript', { 'mtg-philips': 'short-summary' }]);
  assert.equal(JSON.stringify(state.meetings.editing), editing);
});

for (const provider of ['Local', 'Todoist']) {
  const setup = () => (provider === 'Local' ? snapshot() : withProvider(snapshot()));
  const label = provider === 'Local' ? 'Tasks' : 'Todoist';

  test(`Default with ${provider}: Accept sends one task to the task target; a failure keeps it in To review and says why`, async () => {
    const added = [];
    const taskTarget = { label, add: async ids => { added.push(ids); return { done: ids, failed: [] }; }, undo: async () => ({ done: [], failed: [] }) };
    const { ctl, calls } = harness({ mode: 'default', dock: sectionsDock().dock, s: setup(), taskTarget, view: { selected: 'mtg-philips', pane: 'tasks' } });
    await ctl.acceptTask('task-endpoint');
    assert.deepEqual(added, [['task-endpoint']]);
    assert.deepEqual(calls.toasts, [], 'no toast for one task, as in the original');
    assert.deepEqual(calls.mutate, [], 'only through the target');
    taskTarget.add = async ids => { added.push(ids); return { done: [], failed: ids.map(id => ({ id, message: 'Todoist is offline.' })) }; };
    await ctl.acceptTask('task-pilot-list');
    assert.deepEqual(added.at(-1), ['task-pilot-list']);
    assert.deepEqual(calls.toasts, [{ message: 'Todoist is offline.', tone: 'error', action: undefined }]);
    // A target that rejects is every task failed, never an unhandled rejection.
    taskTarget.add = async () => { throw new Error('No connection.'); };
    await ctl.acceptTask('task-pilot-list');
    assert.deepEqual(calls.toasts.at(-1), { message: 'No connection.', tone: 'error', action: undefined });
  });

  test(`Default with ${provider}: Accept all sends the shown tasks to review once, and counts only the ones added`, async () => {
    const s = setup();
    // The other provider's tasks of this meeting are not on the page, so they are not sent.
    const other = provider === 'Local' ? 'plugin:todoist' : undefined;
    const shown = taskRecord(s, 'task-endpoint');
    s.records.push({ ...shown, id: 'task-elsewhere', data: { ...shown.data, ...(other ? { provider: other } : { provider: undefined }), status: 'review' } });
    const added = [];
    const taskTarget = { label, add: async ids => { added.push(ids); return { done: ids, failed: [] }; }, undo: async () => ({ done: [], failed: [] }) };
    const { ctl, calls } = harness({ mode: 'default', dock: sectionsDock().dock, s, taskTarget, view: { selected: 'mtg-sprint', pane: 'tasks' } });
    await ctl.handle('meeting-tasks-accept', control({ id: 'mtg-philips' }));
    assert.deepEqual(added, [['task-endpoint', 'task-pilot-list']], 'one call, with every task to review of the active provider');
    assert.deepEqual(calls.toasts, [{ message: provider === 'Local' ? '2 tasks accepted. They’re on your board.' : 'Added to Todoist', tone: 'success', action: undefined }]);
    assert.deepEqual(calls.mutate, []);
    // One of two fails: it is not counted, and its message shows.
    taskTarget.add = async ids => { added.push(ids); return { done: [ids[0]], failed: [{ id: ids[1], message: 'This task was changed elsewhere.' }] }; };
    calls.toasts.length = 0;
    await ctl.handle('meeting-tasks-accept', control({ id: 'mtg-philips' }));
    assert.deepEqual(calls.toasts, [
      { message: 'This task was changed elsewhere.', tone: 'error', action: undefined },
      { message: provider === 'Local' ? '1 task accepted. They’re on your board.' : 'Added to Todoist', tone: 'success', action: undefined },
    ]);
    // All fail, two with the same message: said once, and nothing is called added.
    taskTarget.add = async ids => ({ done: [], failed: ids.map(id => ({ id, message: 'Todoist is offline.' })) });
    calls.toasts.length = 0;
    await ctl.handle('meeting-tasks-accept', control({ id: 'mtg-philips' }));
    assert.deepEqual(calls.toasts, [{ message: 'Todoist is offline.', tone: 'error', action: undefined }]);
    // Nothing to review: nothing is sent.
    added.length = 0;
    await ctl.handle('meeting-tasks-accept', control({ id: 'mtg-sprint' }));
    assert.deepEqual(added, []);
  });

  test(`Default with ${provider}: a second click while tasks are being accepted sends none of them again`, async () => {
    const added = [];
    const waiting = [];
    const finish = () => waiting.splice(0).forEach(done => done());
    const taskTarget = { label, add: ids => { added.push(ids); return new Promise(resolve => { waiting.push(() => resolve({ done: ids, failed: [] })); }); }, undo: async () => ({ done: [], failed: [] }) };
    const { ctl } = harness({ mode: 'default', dock: sectionsDock().dock, s: setup(), taskTarget, view: { selected: 'mtg-philips', pane: 'tasks' } });
    const first = ctl.handle('meeting-tasks-accept', control({ id: 'mtg-philips' }));
    await ctl.handle('meeting-tasks-accept', control({ id: 'mtg-philips' }));
    await ctl.acceptTask('task-endpoint');
    assert.deepEqual(added, [['task-endpoint', 'task-pilot-list']]);
    finish();
    await first;
    // Once it has answered, a task can be sent again (one that failed, say).
    const again = ctl.acceptTask('task-endpoint');
    assert.deepEqual(added.at(-1), ['task-endpoint']);
    const one = ctl.handle('meeting-tasks-accept', control({ id: 'mtg-philips' }));
    assert.deepEqual(added.at(-1), ['task-pilot-list'], 'only the task not on its way');
    finish();
    await Promise.all([again, one]);
  });
}

test('Default: Accept all with the real task target moves each shown task once, and keeps a failed one in To review', async () => {
  const s = snapshot();
  const moved = [];
  const taskTarget = activeTaskTarget({
    snap: () => s,
    moveTask: async (id, status, o) => {
      moved.push([id, status, o]);
      if (id === 'task-pilot-list') throw new Error('Couldn’t save this task.');
      taskRecord(s, id).data.status = status;
    },
    withdraw: async () => ({}),
  });
  const { ctl, calls } = harness({ mode: 'default', dock: sectionsDock().dock, s, taskTarget, view: { selected: 'mtg-philips', pane: 'tasks' } });
  await ctl.handle('meeting-tasks-accept', control({ id: 'mtg-philips' }));
  assert.deepEqual(moved, [['task-endpoint', 'todo', { log: 'Accepted from review' }], ['task-pilot-list', 'todo', { log: 'Accepted from review' }]]);
  assert.deepEqual([taskRecord(s, 'task-endpoint').data.status, taskRecord(s, 'task-pilot-list').data.status], ['todo', 'review']);
  assert.deepEqual(calls.toasts.map(t => [t.message, t.tone]), [['Couldn’t save this task.', 'error'], ['1 task accepted. They’re on your board.', 'success']]);
});

test('Side by side collapses the list in both views’ sections, unless the list shares its section with the notes', async () => {
  // Default: the list beside Notes collapses and comes back.
  const d = sectionsDock();
  const { ctl, state } = harness({ mode: 'default', dock: d.dock, view: { selected: 'mtg-philips', pane: 'notes' } });
  await ctl.handle('meeting-compare', control({ v: '1' }));
  assert.deepEqual([state.meetings.compare, paneOf(d.layout, 'mtg-list').collapsed, d.calls], [true, true, [['mtg-list', true]]]);
  await ctl.handle('meeting-compare', control({ v: '0' }));
  assert.deepEqual([state.meetings.compare, paneOf(d.layout, 'mtg-list').collapsed], [false, false]);
  // Default: the list in the Notes section stays open.
  const shared = sectionsDock(moveTab(normalizeDock(MEETING_SECTIONS_DOCK, null), MEETING_SECTIONS_DOCK, 'mtg-list', { type: 'merge', pane: 'p2' }).layout);
  const h = harness({ mode: 'default', dock: shared.dock, view: { selected: 'mtg-philips', pane: 'notes' } });
  await h.ctl.handle('meeting-compare', control({ v: '1' }));
  await h.ctl.handle('meeting-compare', control({ v: '0' }));
  assert.deepEqual(shared.calls, []);
  // Compact: the same two cases over its own sections.
  const c = fakeDock();
  const hc = harness({ dock: c.dock, view: { selected: 'mtg-philips', pane: 'notes' } });
  await hc.ctl.handle('meeting-compare', control({ v: '1' }));
  assert.deepEqual(c.calls, [['mtg-list', true]]);
  const cs = fakeDock(moveTab(normalizeDock(MEETINGS_DOCK, null), MEETINGS_DOCK, 'mtg-list', { type: 'merge', pane: 'p2' }).layout);
  const hs = harness({ dock: cs.dock, view: { selected: 'mtg-philips', pane: 'notes' } });
  await hs.ctl.handle('meeting-compare', control({ v: '1' }));
  assert.deepEqual(cs.calls, []);
});

// ---------------------------------------------------------------- fix round 1

const V1 = 'codemie.layout.meetings.v1';
const V2 = 'codemie.layout.meetings.v2';
/** A controller over the real layout store with both views' sections, wired as app.js wires it:
 *  `dock.collapse` tells the page what came into view (`follow`), `dock.show` only stores.
 *  `stored()` is the two saved strings; `list()` the current view's list section. */
function twoViews({ mode = 'default', items = {}, view = {}, ...rest } = {}) {
  const storage = { items: { ...items }, getItem: k => (k in storage.items ? storage.items[k] : null), setItem: (k, val) => { storage.items[k] = String(val); } };
  let h;
  const now = () => h.mode();
  const def = () => meetingsDockOf(now());
  const docks = dockStore(storage, { get meetings() { return def(); } }, { meetings: () => meetingsLegacyOf(now(), (k, fallback) => storage.getItem(k) ?? fallback) });
  const put = next => {
    const cur = docks.get('meetings');
    if (next === cur) return;
    const was = visibleTabs(cur);
    docks.set('meetings', next);
    h.ctl.follow(visibleTabs(next).filter(t => !was.includes(t)));
  };
  const dock = {
    layout: () => docks.get('meetings'),
    // As the section controller: stored, then drawn. `h.duringDraw` is run once by that draw
    // (a view change that was waiting for it, say).
    collapse: async (id, on) => {
      put(setCollapsed(docks.get('meetings'), def(), id, on).layout);
      h.calls.render++;
      const run = h.duringDraw;
      h.duringDraw = null;
      await run?.();
      return true;
    },
    fold: (id, on) => {
      const cur = docks.get('meetings');
      const made = setCollapsed(cur, def(), id, on);
      if (!made.refused && made.layout !== cur) docks.set('meetings', made.layout);
    },
    visible: () => visibleTabs(docks.get('meetings')),
    show: id => {
      const cur = docks.get('meetings');
      const shown = setCollapsed(activateTab(cur, id), def(), id, false).layout;
      if (shown !== cur) docks.set('meetings', shown);
    },
  };
  let current = mode;
  h = harness({ mode, dock, view, ...rest });
  h.mode = () => current;
  /** The view changes, as app.js does it before it draws. */
  h.toView = next => { h.ctl.leaveView(); current = next; h.setMode(next); h.ctl.changeView(next); h.ctl.ensureSelection(); };
  h.stored = () => [storage.items[V1], storage.items[V2]];
  h.list = () => paneOf(docks.get('meetings'), 'mtg-list');
  /** The person changes the sections themselves (a rail, a divider, a menu). */
  h.byHand = change => put(change(docks.get('meetings'), def()));
  h.docks = docks;
  return h;
}
const layoutOf = (def, change = l => l) => JSON.stringify(change(normalizeDock(def, null)));
const folded = def => layoutOf(def, l => setCollapsed(l, def, 'mtg-list', true).layout);
const isFolded = text => JSON.parse(text).panes.find(x => x.tabs.includes('mtg-list')).collapsed;
/** A promise the test settles by hand. */
function later() {
  let done;
  let fail;
  const promise = new Promise((resolve, reject) => { done = resolve; fail = reject; });
  return { promise, done, fail };
}
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

// ---- I1: Side by side and the two layouts

/** What the person can have done to the sections before or while Side by side is on. `before`
 *  runs first, `during` once it is on; `only` names the view a case exists in. */
const SIDE_CASES = {
  plain: {},
  'the list folded before': { before: h => h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', true).layout) },
  'the list in a section with Transcript, Transcript chosen': {
    only: 'default',
    before: h => h.byHand((l, def) => activateTab(moveTab(moveTab(l, def, 'mtg-transcript', { type: 'split', pane: 'p2', side: 'right' }).layout, def, 'mtg-list', { type: 'merge', pane: paneOf(moveTab(l, def, 'mtg-transcript', { type: 'split', pane: 'p2', side: 'right' }).layout, 'mtg-transcript').id }).layout, 'mtg-transcript')),
  },
  'the notes maximized meanwhile': { during: h => h.byHand(l => toggleMax(l, h.mode() === 'default' ? 'mtg-notes' : 'mtg-meeting')) },
  'the list opened from its rail meanwhile': { during: h => h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', false).layout) },
  'the list opened and folded again from its rail meanwhile': {
    during: h => { h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', false).layout); h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', true).layout); },
  },
};
/** Side by side on, in `from`, over both views' stored layouts, after `kind`'s changes. */
async function sideBySide(from, kind) {
  const h = twoViews({ mode: from, items: { [V1]: layoutOf(MEETING_SECTIONS_DOCK), [V2]: layoutOf(MEETINGS_DOCK) }, view: { selected: 'mtg-philips', pane: 'notes' } });
  h.ctl.ensureSelection();
  await SIDE_CASES[kind].before?.(h);
  h.ctl.ensureSelection();
  await h.ctl.handle('meeting-compare', control({ v: '1' }));
  await SIDE_CASES[kind].during?.(h);
  return h;
}

test('I1 (R38): a view change ends Side by side in the view it leaves, with the layout the person ending it there would leave, and never writes the other view’s', async () => {
  for (const [from, to] of [['default', 'compact'], ['compact', 'default']]) {
    const [key, other] = from === 'default' ? [0, 1] : [1, 0];
    for (const [kind, c] of Object.entries(SIDE_CASES)) {
      if (c.only && c.only !== from) continue;
      const what = `${from} → ${to}, ${kind}`;
      // The person ends it themselves, with no view change.
      const ended = await sideBySide(from, kind);
      await ended.ctl.handle('meeting-compare', control({ v: '0' }));
      const expected = ended.stored();
      // The view changes while it is on.
      const h = await sideBySide(from, kind);
      const untouched = h.stored()[other];
      const renders = h.calls.render;
      h.toView(to);
      assert.equal(h.state.meetings.compare, false, `${what}: Side by side has ended`);
      assert.equal(h.stored()[key], expected[key], `${what}: ${from}’s layout is what ending it there leaves, tabs and max included`);
      assert.equal(h.stored()[other], untouched, `${what}: ${to}’s layout is not written`);
      assert.equal(h.calls.render, renders, `${what}: the view change draws nothing itself`);
      assert.deepEqual([h.state.meetings.selected, h.state.meetings.pane], ['mtg-philips', to === 'default' ? 'notes' : 'summary'], what);
      // In the view entered, each way of ending Side by side finds it ended and writes nothing.
      await h.ctl.handle('meeting-compare', control({ v: '0' }));
      await h.ctl.handle('doc-view', control({ id: 'mtg-philips', doc: 'short-summary' }));
      const rec = h.record('mtg-philips');
      await h.ctl.handle('doc-delete', control({ id: 'mtg-philips', doc: 'short-summary' }));
      rec.data.docs = rec.data.docs.filter(d => d.id !== 'short-summary');
      await h.calls.modals.at(-1).onConfirm();
      assert.deepEqual(h.stored(), [key ? untouched : expected[0], key ? expected[1] : untouched], `${what}: ending it again in ${to} writes neither`);
      // There and back: nothing more changes, and it stays off.
      h.toView(from);
      h.toView(to);
      h.toView(from);
      assert.deepEqual(h.stored(), [key ? untouched : expected[0], key ? expected[1] : untouched], `${what}: there and back`);
      assert.equal(h.state.meetings.compare, false);
      // Started again in the view it came back to: folds and gives back that view's list only.
      if (kind === 'plain') {
        await h.ctl.handle('meeting-compare', control({ v: '1' }));
        assert.equal(h.list().collapsed, true, what);
        await h.ctl.handle('meeting-compare', control({ v: '0' }));
        assert.equal(h.list().collapsed, false, what);
        assert.equal(h.stored()[other], untouched, what);
      }
    }
  }
});

test('I1 (R38): the reviewer’s cases: a list the person folded in the other view stays folded and its layout unwritten, whichever view Side by side started in', async () => {
  // Compact → Default, Default's list folded by the person.
  const [one, two] = [folded(MEETING_SECTIONS_DOCK), layoutOf(MEETINGS_DOCK)];
  const a = twoViews({ mode: 'compact', items: { [V1]: one, [V2]: two }, view: { selected: 'mtg-philips', pane: 'notes' } });
  await a.ctl.handle('meeting-compare', control({ v: '1' }));
  assert.equal(isFolded(a.stored()[1]), true);
  a.toView('default');
  assert.equal(a.stored()[0], one, 'v1 unchanged');
  assert.equal(isFolded(a.stored()[1]), false, 'Compact’s list is open again in v2, not left folded');
  await a.ctl.handle('meeting-compare', control({ v: '0' }));
  assert.equal(a.stored()[0], one);
  // Default → Compact, Compact's list folded by the person; then a document chosen there.
  const [d1, d2] = [layoutOf(MEETING_SECTIONS_DOCK), folded(MEETINGS_DOCK)];
  const b = twoViews({ mode: 'default', items: { [V1]: d1, [V2]: d2 }, view: { selected: 'mtg-philips', pane: 'notes' } });
  b.ctl.ensureSelection();
  await b.ctl.handle('meeting-compare', control({ v: '1' }));
  b.toView('compact');
  await b.ctl.handle('doc-view', control({ id: 'mtg-philips', doc: 'short-summary' }));
  assert.equal(b.stored()[1], d2, 'v2 unchanged');
  assert.equal(isFolded(b.stored()[0]), false, 'Default’s list is open again in v1');
});

test('I1 (R38): a view change during the draw that starts or ends Side by side leaves each layout as ending it in the old view would', async () => {
  for (const [from, to] of [['default', 'compact'], ['compact', 'default']]) {
    const [key, other] = from === 'default' ? [0, 1] : [1, 0];
    const items = () => ({ [V1]: from === 'default' ? layoutOf(MEETING_SECTIONS_DOCK) : folded(MEETING_SECTIONS_DOCK), [V2]: from === 'default' ? folded(MEETINGS_DOCK) : layoutOf(MEETINGS_DOCK) });
    // The other view's list is folded by the person; ours is open.
    const plain = twoViews({ mode: from, items: items(), view: { selected: 'mtg-philips', pane: 'notes' } });
    plain.ctl.ensureSelection();
    await plain.ctl.handle('meeting-compare', control({ v: '1' }));
    await plain.ctl.handle('meeting-compare', control({ v: '0' }));
    const expected = plain.stored();
    // While it starts: the fold's own draw is the one that changes the view.
    const starting = twoViews({ mode: from, items: items(), view: { selected: 'mtg-philips', pane: 'notes' } });
    starting.ctl.ensureSelection();
    starting.duringDraw = () => starting.toView(to);
    await starting.ctl.handle('meeting-compare', control({ v: '1' }));
    assert.equal(starting.mode(), to);
    assert.equal(starting.state.meetings.compare, false, `${from}: it ended with the view change`);
    assert.deepEqual(starting.stored(), expected, `${from}, starting: both layouts as if it had been ended in ${from}`);
    // Every way to end it in the view entered: the person's folded list there stays folded.
    await starting.ctl.handle('meeting-compare', control({ v: '0' }));
    await starting.ctl.handle('doc-view', control({ id: 'mtg-philips', doc: 'short-summary' }));
    await starting.ctl.handle('meeting-compare', control({ v: '1' }));
    await starting.ctl.handle('meeting-compare', control({ v: '0' }));
    assert.equal(starting.stored()[other], expected[other], `${from}, starting: ${to}’s folded list and layout stay`);
    starting.toView(from);
    assert.equal(starting.stored()[key], expected[key], `${from}, starting: ${from}’s list is not left folded`);
    // While it ends.
    const ending = twoViews({ mode: from, items: items(), view: { selected: 'mtg-philips', pane: 'notes' } });
    ending.ctl.ensureSelection();
    await ending.ctl.handle('meeting-compare', control({ v: '1' }));
    ending.duringDraw = () => ending.toView(to);
    await ending.ctl.handle('meeting-compare', control({ v: '0' }));
    assert.deepEqual([ending.mode(), ending.state.meetings.compare], [to, false]);
    assert.deepEqual(ending.stored(), expected, `${from}, ending: both layouts as if no view had changed`);
    // And by choosing a document, whose draw changes the view.
    const choosing = twoViews({ mode: from, items: items(), view: { selected: 'mtg-philips', pane: 'notes' } });
    choosing.ctl.ensureSelection();
    await choosing.ctl.handle('meeting-compare', control({ v: '1' }));
    choosing.duringDraw = () => choosing.toView(to);
    await choosing.ctl.handle('doc-view', control({ id: 'mtg-philips', doc: 'short-summary' }));
    assert.deepEqual(choosing.stored(), expected, `${from}, choosing a document`);
  }
});

test('I1: without a view change Side by side folds and gives back the list as before, in both views', async () => {
  for (const mode of ['default', 'compact']) {
    const h = twoViews({ mode, view: { selected: 'mtg-philips', pane: 'notes' } });
    h.ctl.ensureSelection();
    await h.ctl.handle('meeting-compare', control({ v: '1' }));
    assert.equal(h.list().collapsed, true);
    // Opened and folded again by hand while it is on: as before, ending it opens the list.
    h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', false).layout);
    h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', true).layout);
    await h.ctl.handle('meeting-compare', control({ v: '0' }));
    assert.equal(h.list().collapsed, false, mode);
    await h.ctl.handle('meeting-compare', control({ v: '1' }));
    await h.ctl.handle('doc-view', control({ id: 'mtg-philips', doc: 'short-summary' }));
    assert.deepEqual([h.state.meetings.compare, h.list().collapsed], [false, false], mode);
    // N5: opened from its rail, hidden with the list toggle, then Side by side ends: the list opens.
    const n = twoViews({ mode, view: { selected: 'mtg-philips', pane: 'notes' } });
    n.ctl.ensureSelection();
    await n.ctl.handle('meeting-compare', control({ v: '1' }));
    n.byHand((l, def) => setCollapsed(l, def, 'mtg-list', false).layout);
    await n.ctl.handle('meeting-list-toggle', control());
    assert.deepEqual([n.state.meetings.compare, n.list().collapsed], [true, true], `${mode}: hidden with the toggle, Side by side still on`);
    await n.ctl.handle('meeting-compare', control({ v: '0' }));
    assert.equal(n.list().collapsed, false, `${mode}: the list opens when Side by side ends`);
    // Shown with the toggle: Side by side ends and the list stays open.
    await n.ctl.handle('meeting-compare', control({ v: '1' }));
    await n.ctl.handle('meeting-list-toggle', control());
    assert.deepEqual([n.state.meetings.compare, n.list().collapsed], [false, false], mode);
  }
});

// ---- I2: a transcript line found late

/** A Default or Compact page on `mtg-roadmap`, with a time link clicked whose transcript read is
 *  still running; `finish()` answers it and waits for the click to end. */
async function lateLine(mode, link = { id: 'mtg-philips', t: '00:00:05' }) {
  const reads = [];
  const answers = { meeting_read: () => { const r = later(); reads.push(r); return r.promise; } };
  const h = twoViews({ mode, answers, view: { selected: 'mtg-roadmap', pane: 'notes' } });
  h.ctl.ensureSelection();
  const clicked = h.ctl.handle('meeting-goto-line', control(link));
  await tick();
  h.finish = async (i = 0) => { reads[i].done({ segments: FOLDERS['mtg-philips'].segments }); await (i ? h.second : clicked); await tick(); };
  h.reads = reads;
  h.where = () => [h.state.route, h.state.meetings.selected, opened(h), h.state.meetings.focusLine, h.state.meetings.tq, h.state.meetings.speaker];
  return h;
}

test('I2: a late transcript line still opens when the person hasn’t moved, also for another meeting’s link', async () => {
  for (const mode of ['default', 'compact']) {
    const h = await lateLine(mode);
    await h.finish();
    assert.deepEqual(h.where().slice(0, 3), ['meetings', 'mtg-philips', 'transcript'], mode);
    assert.ok(Number.isInteger(h.state.meetings.focusLine), mode);
    assert.equal(visibleTabs(h.docks.get('meetings')).includes(mode === 'default' ? 'mtg-transcript' : 'mtg-meeting'), true);
  }
});

test('I2: a late transcript line moves nobody who chose another meeting, section, page or view since, went away and back, or clicked a newer line', async () => {
  const moves = {
    'another meeting': async h => { await h.ctl.handle('meeting-select', control({ id: 'mtg-sprint' })); },
    'another meeting, from elsewhere': async h => { await h.ctl.open('mtg-critique'); },
    'another section or panel tab': async h => {
      if (h.mode() === 'default') h.byHand(l => activateTab(l, 'mtg-files'));
      else await h.ctl.handle('meeting-panel-tab', control({ tab: 'files' }));
    },
    'another page': async h => { h.state.route = 'today'; h.ctl.moved(); },
    'another page and back': async h => { h.state.route = 'today'; h.ctl.moved(); h.state.route = 'meetings'; h.ctl.moved(); h.ctl.ensureSelection(); },
    'another meeting and back': async h => { await h.ctl.handle('meeting-select', control({ id: 'mtg-sprint' })); await h.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' })); },
    'another view': async h => { h.toView(h.mode() === 'default' ? 'compact' : 'default'); },
    'another view and back': async h => { const was = h.mode(); h.toView(was === 'default' ? 'compact' : 'default'); h.toView(was); },
  };
  for (const mode of ['default', 'compact']) {
    for (const [name, move] of Object.entries(moves)) {
      const h = await lateLine(mode);
      Object.assign(h.state.meetings, { tq: 'pilot', speaker: 'sam' });
      await move(h);
      h.ctl.ensureSelection();
      const [where, stored, renders] = [h.where(), h.stored(), h.calls.render];
      await h.finish();
      assert.deepEqual(h.where(), where, `${mode}, ${name}: the person stays where they went`);
      assert.deepEqual(h.stored(), stored, `${mode}, ${name}: neither layout is written`);
      assert.equal(h.calls.render, renders, `${mode}, ${name}: nothing is drawn`);
      // The read itself is kept: the transcript is there for the next draw.
      assert.equal(h.ctl.data('mtg-philips').transcript?.segments.length, FOLDERS['mtg-philips'].segments.length, `${mode}, ${name}`);
    }
    // Two clicks on lines of meetings not read yet: only the newest may finish.
    const h = await lateLine(mode, { id: 'mtg-philips', t: '00:00:05' });
    h.record('mtg-critique').data.folder = h.record('mtg-critique').data.folder || '/m/critique';
    h.second = h.ctl.handle('meeting-goto-line', control({ id: 'mtg-critique', t: '00:00:01' }));
    await tick();
    await h.finish(0);
    assert.deepEqual(h.where().slice(1, 3), ['mtg-roadmap', mode === 'default' ? 'notes' : null], `${mode}: the older click does nothing`);
    await h.finish(1);
    assert.deepEqual(h.where().slice(1, 3), ['mtg-critique', 'transcript'], `${mode}: the newest click opens its line`);
  }
});

// ---- I3: document edits and late answers

/** A page on the Philips sync's Notes with document reads and saves the test settles by hand.
 *  Roadmap review gets the same two documents, for edits in two meetings. */
function editing(mode = 'default', rest = {}) {
  const [reads, saves] = [[], []];
  const s = snapshot();
  s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-roadmap').data.docs = JSON.parse(JSON.stringify(s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips').data.docs));
  const answers = {
    meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; },
    meeting_doc: data => { const r = later(); saves.push({ ...r, data }); return r.promise; },
  };
  const h = twoViews({ mode, answers, s, view: { selected: 'mtg-philips', pane: 'notes' }, ...rest });
  h.ctl.ensureSelection();
  /** Clicks Edit; with `text`, also answers the read and waits for the editor. */
  h.edit = async (id, doc, text) => {
    const from = reads.length;
    const opening = h.ctl.handle('doc-edit', control({ id, doc }));
    await tick();
    if (text === undefined) return opening;
    for (const r of reads.slice(from)) r.done({ text });
    await opening;
    return opening;
  };
  h.type = text => h.ctl.input({ id: 'meeting-doc-editor', value: text });
  h.save = () => { const ed = h.state.meetings.editing; return h.ctl.handle('doc-edit-save', control({ id: ed.meetingId, doc: ed.docId })); };
  /** Native stores save `i`, as it does: the document's rev goes up by one. */
  h.stored1 = i => { const d = saves[i].data; h.record(d.meetingId).data.docs.find(x => x.id === d.docId).rev = d.baseRev + 1; saves[i].done({ saved: true }); };
  return Object.assign(h, { reads, saves });
}
/** Compact's Edit over unsaved text: `click` asks, the person discards, and the document's read is
 *  answered with `text`. */
async function discarding(h, click, text) {
  const asked = h.calls.modals.length;
  await Promise.race([click(), tick()]);
  assert.equal(h.calls.modals.length, asked + 1, 'asks first');
  const opening = h.calls.modals.at(-1).onConfirm();
  await tick();
  h.reads.at(-1).done({ text });
  await opening;
}
const draftOf = h => h.state.meetings.editing && [h.state.meetings.editing.meetingId, h.state.meetings.editing.docId, h.state.meetings.editing.draft];

test('I3: a late save closes only its own edit, unchanged since Save: another document’s or meeting’s edit, and text typed after Save, stay', async () => {
  for (const mode of ['default', 'compact']) {
    // One document, nothing typed since: closed, as before.
    const one = editing(mode);
    await one.edit('mtg-philips', 'meeting-notes', '# A');
    one.type('# A, mine');
    const saving = one.save();
    one.stored1(0);
    await saving;
    assert.equal(one.state.meetings.editing, null, mode);
    assert.deepEqual(one.calls.toasts.map(t => t.message), ['Saved to notes.md']);
    // Two documents of one meeting, and two meetings.
    for (const [id, doc] of [['mtg-philips', 'short-summary'], ['mtg-roadmap', 'meeting-notes']]) {
      const h = editing(mode);
      await h.edit('mtg-philips', 'meeting-notes', '# A');
      h.type('# A, mine');
      h.save();
      await tick();
      // In Default the next Edit replaces the edit; Compact asks first.
      if (id !== 'mtg-philips') await h.ctl.handle('meeting-select', control({ id }));
      if (mode === 'compact') await discarding(h, () => h.edit(id, doc), '# B');
      else await h.edit(id, doc, '# B');
      h.type('# B, not saved');
      const other = h.state.meetings.editing;
      h.stored1(0);
      await tick();
      assert.equal(h.state.meetings.editing, other, `${mode}, ${id}/${doc}: the newer edit is the same object`);
      assert.deepEqual(draftOf(h), [id, doc, '# B, not saved'], `${mode}: the newer edit keeps its text`);
      assert.deepEqual(h.calls.toasts.map(t => t.message), ['Saved to notes.md'], 'the save still says so');
    }
  }
});

test('I3: text typed after Save stays in the open edit, and its next Save is on what the first one stored, with no conflict', async () => {
  for (const mode of ['default', 'compact']) {
    const h = editing(mode);
    await h.edit('mtg-philips', 'meeting-notes', '# A');
    const ed = h.state.meetings.editing;
    h.type('# A, first');
    const first = h.save();
    await tick();
    h.type('# A, first, and more');
    // A second Save while the first is on its way sends nothing: its base would be the old one.
    await h.ctl.handle('doc-edit-save', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.equal(h.saves.length, 1, `${mode}: one save on its way`);
    h.stored1(0);
    await first;
    assert.equal(h.state.meetings.editing, ed, `${mode}: still open`);
    assert.deepEqual([ed.draft, ed.version, ed.rev, ed.conflict], ['# A, first, and more', 1, 2, null], `${mode}: on the saved text’s version and rev`);
    assert.deepEqual(h.saves[0].data, { meetingId: 'mtg-philips', docId: 'meeting-notes', action: 'edit', text: '# A, first', baseVersion: 1, baseRev: 1, baseCreatedAt: ed.created });
    const second = h.save();
    await tick();
    assert.deepEqual(h.saves[1].data, { meetingId: 'mtg-philips', docId: 'meeting-notes', action: 'edit', text: '# A, first, and more', baseVersion: 1, baseRev: 2, baseCreatedAt: ed.created });
    h.stored1(1);
    await second;
    assert.equal(h.state.meetings.editing, null, mode);
    // Someone else's newer version is not taken: the base is what this save stored, whatever the record says by then.
    const o = editing(mode);
    await o.edit('mtg-philips', 'meeting-notes', '# A');
    const mine = o.state.meetings.editing;
    o.type('# A, first');
    const saving = o.save();
    await tick();
    o.type('# A, first, and more');
    o.saves[0].done({ saved: true });
    Object.assign(o.record('mtg-philips').data.docs.find(d => d.id === 'meeting-notes'), { version: 2, rev: 7 });
    await saving;
    assert.deepEqual([mine.version, mine.rev], [1, 2], `${mode}: not the version a run made meanwhile`);
  }
});

test('I3: a save that answers after Cancel, after Cancel and Edit again, or after a view change touches no other edit', async () => {
  for (const mode of ['default', 'compact']) {
    // Cancelled (the draft was unchanged since it opened, so no question) while the save runs.
    const c = editing(mode);
    await c.edit('mtg-philips', 'meeting-notes', '# A');
    const saving = c.save();
    await tick();
    await c.ctl.handle('doc-edit-cancel', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.equal(c.state.meetings.editing, null);
    // Opened again and typed in: the late answer must not close the new edit.
    await c.edit('mtg-philips', 'meeting-notes', '# A');
    c.type('# A, again');
    const again = c.state.meetings.editing;
    c.stored1(0);
    await saving;
    assert.equal(c.state.meetings.editing, again, `${mode}: the reopened edit stays`);
    assert.deepEqual([again.draft, again.rev], ['# A, again', 1], `${mode}: and is not given the other save’s base`);
    // A view change while the save runs: the edit typed in since stays, and shows in the new view.
    const h = editing(mode);
    await h.edit('mtg-philips', 'meeting-notes', '# A');
    h.type('# A, first');
    const first = h.save();
    await tick();
    h.type('# A, first, and more');
    h.toView(mode === 'default' ? 'compact' : 'default');
    h.stored1(0);
    await first;
    assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A, first, and more'], mode);
    assert.equal(h.state.meetings.pane, mode === 'default' ? 'summary' : 'notes');
  }
});

test('I3: a late conflict changes its own edit while it is open, and no other', async () => {
  const conflict = () => failure('conflict', 'This document changed while you were editing it.');
  // Still open: the newer text shows beside the person's, as before.
  const h = editing();
  await h.edit('mtg-philips', 'meeting-notes', '# A');
  h.type('# A, mine');
  const ed = h.state.meetings.editing;
  const saving = h.save();
  await tick();
  h.type('# A, mine, and more');
  h.saves[0].fail(conflict());
  await tick();
  h.reads.at(-1).done({ text: '# A, theirs' });
  await saving;
  assert.equal(h.state.meetings.editing, ed);
  assert.deepEqual([ed.draft, ed.conflict?.text], ['# A, mine, and more', '# A, theirs']);
  // A second Save is possible again after the conflict.
  h.ctl.handle('doc-edit-save', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  await tick();
  assert.equal(h.saves.length, 2);
  // Replaced by another document's edit meanwhile: that edit gets no conflict and keeps its text.
  const o = editing();
  await o.edit('mtg-philips', 'meeting-notes', '# A');
  o.type('# A, mine');
  const first = o.save();
  await tick();
  await o.edit('mtg-philips', 'short-summary', '# B');
  assert.deepEqual([draftOf(o), o.calls.modals], [['mtg-philips', 'short-summary', '# B'], []], 'Default replaces the edit without asking');
  o.type('# B, not saved');
  const other = o.state.meetings.editing;
  const reads = o.reads.length;
  o.saves[0].fail(conflict());
  await first;
  await tick();
  assert.equal(o.state.meetings.editing, other);
  assert.deepEqual([other.draft, other.conflict], ['# B, not saved', null]);
  assert.equal(o.reads.length, reads, 'no read for an edit that is gone');
  // Another error still reaches the person, and the edit can be saved again.
  const e = editing();
  await e.edit('mtg-philips', 'meeting-notes', '# A');
  const failing = e.save();
  await tick();
  e.saves[0].fail(failure('too_large', 'Notes can be at most 300 KB.'));
  await assert.rejects(failing, /300 KB/);
  e.ctl.handle('doc-edit-save', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  await tick();
  assert.equal(e.saves.length, 2);
});

test('I3: a document that loads late opens no edit over another one, after a move, or when a newer Edit was clicked', async () => {
  for (const mode of ['default', 'compact']) {
    // Two late opens: only the newest click opens, whichever read answers first.
    for (const order of [[0, 1], [1, 0]]) {
      const h = editing(mode);
      const a = h.edit('mtg-philips', 'meeting-notes');
      await tick();
      const b = h.edit('mtg-philips', 'short-summary');
      await tick();
      for (const i of order) { h.reads[i].done({ text: i ? '# B' : '# A' }); await tick(); }
      await Promise.all([a, b]);
      assert.deepEqual(draftOf(h), ['mtg-philips', 'short-summary', '# B'], `${mode}, answers ${order}`);
    }
    // Another edit started since, and typed in.
    const h = editing(mode);
    const slow = h.edit('mtg-philips', 'meeting-notes');
    await tick();
    const fast = h.ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'short-summary' }));
    await tick();
    h.reads[1].done({ text: '# B' });
    await fast;
    h.type('# B, not saved');
    h.reads[0].done({ text: '# A' });
    await slow;
    assert.deepEqual(draftOf(h), ['mtg-philips', 'short-summary', '# B, not saved'], `${mode}: the unsaved edit stays`);
    // Another edit started and closed since: still no late edit.
    const closed = editing(mode);
    const late = closed.edit('mtg-philips', 'meeting-notes');
    await tick();
    closed.state.meetings.docView['mtg-philips'] = 'short-summary';
    const other = closed.ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'short-summary' }));
    await tick();
    closed.reads[1].done({ text: '# B' });
    await other;
    await closed.ctl.handle('doc-edit-cancel', control({ id: 'mtg-philips', doc: 'short-summary' }));
    closed.reads[0].done({ text: '# A' });
    await late;
    assert.equal(closed.state.meetings.editing, null, `${mode}: nothing opens after another edit closed`);
    // The person moved on: another meeting, another section, another view.
    const moves = {
      meeting: async x => { await x.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' })); },
      'section or summary tab': async x => { if (mode === 'default') x.byHand(l => activateTab(l, 'mtg-files')); else await x.ctl.handle('meeting-summary-tab', control({ id: 'mtg-philips', key: 'doc:short-summary' })); },
      view: async x => { x.toView(mode === 'default' ? 'compact' : 'default'); },
      page: async x => { x.state.route = 'today'; x.ctl.moved(); },
    };
    for (const [name, move] of Object.entries(moves)) {
      const x = editing(mode);
      const opening = x.edit('mtg-philips', 'meeting-notes');
      await tick();
      await move(x);
      const renders = x.calls.render;
      x.reads[0].done({ text: '# A' });
      await opening;
      assert.equal(x.state.meetings.editing, null, `${mode}: no edit opens after another ${name}`);
      assert.equal(x.calls.render, renders, `${mode}, ${name}: nothing is drawn`);
      assert.deepEqual(x.calls.focus.filter(f => f === '#meeting-doc-editor'), [], `${mode}, ${name}: no focus taken`);
    }
    // An ordinary late open still works.
    const ok = editing(mode);
    await ok.edit('mtg-philips', 'meeting-notes', '# A');
    assert.deepEqual(draftOf(ok), ['mtg-philips', 'meeting-notes', '# A'], mode);
    assert.equal(ok.calls.focus.at(-1), '#meeting-doc-editor');
  }
});

test('I3: with Transcript the section in Default, an Edit that loads after the view changed opens nothing behind Compact’s Transcript', async () => {
  const h = editing('default');
  h.byHand((l, def) => moveTab(l, def, 'mtg-transcript', { type: 'split', pane: paneOf(l, 'mtg-notes').id, side: 'right' }).layout);
  h.ctl.follow(['mtg-transcript']);
  assert.equal(h.state.meetings.pane, 'transcript');
  const opening = h.edit('mtg-philips', 'meeting-notes');
  await tick();
  h.toView('compact');
  h.reads.find(r => r.data.part === 'doc').done({ text: '# A' });
  await opening;
  assert.deepEqual([h.state.meetings.pane, opened(h), h.state.meetings.editing], ['summary', 'transcript', null]);
});

// ---- I4: open() always shows the section it settles on, in Default

test('I4: opening the selected meeting from elsewhere brings its section back from behind a maximized list or a collapsed section; one already in view writes nothing', async () => {
  // The list maximized.
  const max = twoViews({ mode: 'default', view: { selected: 'mtg-philips' } });
  max.ctl.ensureSelection();
  max.byHand(l => activateTab(l, 'mtg-transcript'));
  max.byHand(l => toggleMax(l, 'mtg-list'));
  max.ctl.ensureSelection();
  assert.deepEqual(visibleTabs(max.docks.get('meetings')), ['mtg-list']);
  assert.equal(max.state.meetings.pane, 'transcript', 'the section it keeps');
  max.state.route = 'today';
  await max.ctl.open('mtg-philips');
  assert.deepEqual(visibleTabs(max.docks.get('meetings')), ['mtg-list', 'mtg-transcript'], 'the section is in view again');
  assert.equal(max.state.meetings.pane, 'transcript');
  // The section holding all four collapsed; and no section chosen yet: Notes.
  for (const pane of ['files', null]) {
    const h = twoViews({ mode: 'default', view: { selected: 'mtg-philips' } });
    h.ctl.ensureSelection();
    if (pane) h.byHand(l => activateTab(l, `mtg-${pane}`));
    h.byHand((l, def) => setCollapsed(l, def, 'mtg-notes', true).layout);
    if (!pane) h.state.meetings.pane = null;
    h.state.route = 'today';
    await h.ctl.handle('meeting-open', control({ id: 'mtg-philips' }));
    assert.deepEqual(visibleTabs(h.docks.get('meetings')), ['mtg-list', `mtg-${pane || 'notes'}`], String(pane));
    assert.equal(h.state.meetings.pane, pane || 'notes');
  }
  // Already in view: the same meeting again writes nothing.
  const seen = twoViews({ mode: 'default', items: { [V1]: layoutOf(MEETING_SECTIONS_DOCK, l => activateTab(l, 'mtg-files')) }, view: { selected: 'mtg-philips' } });
  seen.ctl.ensureSelection();
  const before = seen.stored();
  await seen.ctl.open('mtg-philips');
  assert.deepEqual([seen.state.meetings.pane, seen.stored()], ['files', before]);
  // The list and the start of the window still bring nothing into view.
  const list = twoViews({ mode: 'default', items: { [V1]: layoutOf(MEETING_SECTIONS_DOCK, l => toggleMax(activateTab(l, 'mtg-files'), 'mtg-list')) }, view: {} });
  list.ctl.arrive();
  list.ctl.ensureSelection();
  await list.ctl.handle('meeting-select', control({ id: 'mtg-sprint' }));
  await list.ctl.key({ key: 'ArrowDown', target: null, preventDefault() {} });
  assert.deepEqual(visibleTabs(list.docks.get('meetings')), ['mtg-list']);
  assert.equal(list.stored()[0], layoutOf(MEETING_SECTIONS_DOCK, l => toggleMax(activateTab(l, 'mtg-files'), 'mtg-list')));
  // Compact: open() brings no page section into view, also for a panel tab.
  const c = twoViews({ mode: 'compact', items: { [V2]: folded(MEETINGS_DOCK) }, view: { selected: 'mtg-philips' } });
  for (const [part, tab] of [['files', 'files'], [null, 'files']]) {
    await c.ctl.open('mtg-philips', part);
    assert.deepEqual([opened(c), c.stored()[1]], [tab, folded(MEETINGS_DOCK)]);
  }
});

// ---- M3: openMeeting() without a section

test('M3: openMeeting() without a section asks for Notes in Default, also for the meeting already open; an explicit null keeps open()’s rules; Compact has only those', async () => {
  for (const id of ['mtg-philips', 'mtg-sprint']) {
    const h = twoViews({ mode: 'default', view: { selected: 'mtg-philips' } });
    h.ctl.ensureSelection();
    h.byHand(l => activateTab(l, 'mtg-transcript'));
    assert.equal(h.state.meetings.pane, 'transcript');
    await h.ctl.openMeeting(id);
    assert.deepEqual([h.state.meetings.selected, h.state.meetings.pane, paneOf(h.docks.get('meetings'), 'mtg-notes').active], [id, 'notes', 'mtg-notes'], id);
    // A section named, a line, and an explicit null.
    h.byHand(l => activateTab(l, 'mtg-files'));
    await h.ctl.openMeeting(id, null);
    assert.equal(h.state.meetings.pane, 'files', `${id}: null keeps the same meeting’s section`);
    await h.ctl.openMeeting(id, 'transcript', 3);
    assert.deepEqual([h.state.meetings.pane, h.state.meetings.focusLine], ['transcript', 3]);
    await h.ctl.openMeeting(id === 'mtg-philips' ? 'mtg-sprint' : 'mtg-philips', null);
    assert.equal(h.state.meetings.pane, 'notes', 'null for another meeting is Notes, as open() has it');
    // Compact: with no part, or /notes, the same meeting keeps its panel and another has its own.
    for (const part of [undefined, null, 'notes']) {
      const c = twoViews({ mode: 'compact', view: { selected: 'mtg-philips' } });
      await c.ctl.openMeeting('mtg-philips', 'files');
      assert.equal(opened(c), 'files');
      await c.ctl.openMeeting(id, part);
      assert.deepEqual([c.state.meetings.selected, opened(c), c.state.meetings.pane], [id, id === 'mtg-philips' ? 'files' : null, 'summary'], `Compact ${id}, ${part}`);
    }
  }
});

// ---------------------------------------------------------------- fix round 2

/** A page on the Philips sync, Notes and Transcript side by side in Default, with every
 *  `meeting_read` held until the test answers it (`reads[i].done(...)`). */
function slowReads(mode = 'default', view = {}, more = {}) {
  const reads = [];
  const answers = { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; }, meeting_text: { text: '' }, ...more };
  const h = twoViews({ mode, answers, view: { selected: 'mtg-philips', pane: mode === 'default' ? 'transcript' : 'notes', ...view } });
  if (mode === 'default') h.byHand((l, def) => moveTab(l, def, 'mtg-transcript', { type: 'split', pane: paneOf(l, 'mtg-notes').id, side: 'right' }).layout);
  h.ctl.ensureSelection();
  h.reads = reads;
  h.of = part => reads.filter(r => r.data.part === part);
  h.line = (ref, extra = {}) => h.ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', ...(typeof ref === 'number' ? { line: String(ref) } : { t: ref }), ...extra }));
  return h;
}
const SEGMENTS = FOLDERS['mtg-philips'].segments;

test('I2: a numbered line clicked while a time link’s transcript is read wins, in the same meeting and section', async () => {
  for (const mode of ['default', 'compact']) {
    const h = slowReads(mode, { pane: 'transcript' });
    h.ctl.ensureSelection();
    const older = h.line('00:00:05');
    await tick();
    await h.line(7);
    assert.deepEqual([opened(h), h.state.meetings.focusLine], ['transcript', 7], mode);
    h.of('transcript')[0].done({ segments: SEGMENTS });
    await older;
    assert.equal(h.state.meetings.focusLine, 7, `${mode}: the older time link doesn’t take the line back`);
  }
});

test('N2 (R39): two clicks on a time link, or on two links of one meeting, share one read and the newest opens its line; a click during the page’s own read waits for it', async () => {
  for (const mode of ['default', 'compact']) {
    // The same link twice.
    const same = slowReads(mode);
    const [a, b] = [same.line('00:01'), same.line('00:01')];
    await tick();
    assert.equal(same.of('transcript').length, 1, `${mode}: one read`);
    const draws = same.calls.render;
    same.of('transcript')[0].done({ segments: SEGMENTS });
    await Promise.all([a, b]);
    assert.deepEqual([opened(same), same.state.meetings.focusLine], ['transcript', 3], `${mode}: the line of 00:01`);
    assert.equal(same.calls.render - draws, 1, `${mode}: drawn once`);
    // Two different links: the newer one's line.
    const two = slowReads(mode);
    const [c, d] = [two.line('00:01'), two.line('00:02')];
    await tick();
    two.of('transcript')[0].done({ segments: SEGMENTS });
    await Promise.all([c, d]);
    assert.deepEqual([two.of('transcript').length, two.state.meetings.focusLine], [1, 5], mode);
    // One click while load() is reading the same transcript.
    const loading = slowReads(mode);
    const load = loading.ctl.load();
    await tick();
    assert.equal(loading.of('transcript').length, 1);
    const click = loading.line('00:02');
    await tick();
    assert.equal(loading.of('transcript').length, 1, `${mode}: the click waits for the page’s read`);
    const before = loading.calls.render;
    for (const r of loading.reads) r.done(r.data.part === 'transcript' ? { segments: SEGMENTS } : r.data.part === 'files' ? { files: [] } : { text: '# Notes' });
    await Promise.all([load, click]);
    assert.equal(loading.state.meetings.focusLine, 5, `${mode}: its line opens`);
    assert.equal(loading.calls.render - before, 2, `${mode}: one draw for what load() read, one for the click`);
  }
});

test('N3 (R39): two clicks on Edit for one document share its read and open one editor, with no error; a click during the page’s own read does too', async () => {
  for (const mode of ['default', 'compact']) {
    const h = slowReads(mode, { pane: 'notes' });
    const edit = () => h.ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    const [a, b] = [edit(), edit()];
    await tick();
    assert.equal(h.of('doc').length, 1, `${mode}: one read`);
    h.of('doc')[0].done({ text: '# A' });
    await Promise.all([a, b]);
    assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A'], mode);
    assert.deepEqual(h.calls.toasts, [], `${mode}: no error`);
    assert.equal(h.calls.focus.filter(f => f === '#meeting-doc-editor').length, 1, `${mode}: opened once`);
    // While load() reads the document.
    const l = slowReads(mode, { pane: 'notes' });
    const load = l.ctl.load();
    await tick();
    const docs = l.of('doc').length;
    assert.ok(docs >= 1);
    const opening = l.ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    await tick();
    assert.equal(l.of('doc').length, docs, `${mode}: no second read`);
    for (const r of l.reads) r.done(r.data.part === 'transcript' ? { segments: SEGMENTS } : { text: '# A' });
    await Promise.all([load, opening]);
    assert.deepEqual(draftOf(l), ['mtg-philips', 'meeting-notes', '# A'], mode);
  }
});

test('R39: a shared read that fails can be tried again, and one overtaken by a new revision is read again for who still waits', async () => {
  // A failed document read: both clicks see it, the next click reads again.
  const h = slowReads('default', { pane: 'notes' });
  const edit = () => h.ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  const [a, b] = [edit(), edit()];
  await tick();
  h.of('doc')[0].fail(failure('folder_missing', 'The meeting folder is gone.'));
  await assert.rejects(a, /folder is gone/);
  await assert.rejects(b, /folder is gone/);
  assert.equal(h.state.meetings.editing, null);
  const again = edit();
  await tick();
  assert.equal(h.of('doc').length, 2, 'a new read');
  h.of('doc')[1].done({ text: '# A' });
  await again;
  assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A']);
  // The record changes while two clicks wait for one transcript read.
  const r = slowReads('default');
  const [c, d] = [r.line('00:01'), r.line('00:02')];
  await tick();
  r.record('mtg-philips').revision = 'r-newer';
  r.of('transcript')[0].done({ segments: SEGMENTS.slice(0, 2) });
  await tick();
  assert.equal(r.of('transcript').length, 2, 'read again for the new revision');
  assert.equal(r.ctl.data('mtg-philips').transcript, undefined, 'the old revision’s answer is not kept');
  r.of('transcript')[1].done({ segments: SEGMENTS });
  await Promise.all([c, d]);
  assert.equal(r.state.meetings.focusLine, 5, 'the newest click gets the new revision’s line');
  assert.equal(r.ctl.data('mtg-philips').transcript.segments.length, SEGMENTS.length);
  // load() draws once for a read, however many share it.
  const l = slowReads('compact', { pane: 'transcript' });
  const [first, second] = [l.ctl.load(), l.ctl.load()];
  await tick();
  assert.equal(l.of('transcript').length, 1);
  const before = l.calls.render;
  for (const x of l.reads) x.done({ segments: SEGMENTS });
  await Promise.all([first, second]);
  assert.equal(l.calls.render - before, 1, 'one draw');
});

/** An edit of the Philips notes whose Save native has refused, with the read of the newer text
 *  still running: `conflictRead` answers it. */
async function refused(mode = 'default') {
  const h = editing(mode);
  await h.edit('mtg-philips', 'meeting-notes', '# A');
  h.type('MY WORK');
  h.saving = h.save();
  await tick();
  h.saves[0].fail(failure('conflict', 'This document changed while you were editing it.'));
  await tick();
  const doc = h.record('mtg-philips').data.docs.find(d => d.id === 'meeting-notes');
  doc.rev = 2;
  h.conflictRead = () => h.reads.at(-1);
  h.ed = h.state.meetings.editing;
  return h;
}
/** Save works again: one more request, on the edit's base, with its text. It closes the edit,
 *  but one with "Your earlier edit" stays open until the person discards it. */
async function savesAgain(h, text) {
  const n = h.saves.length;
  const ed = h.state.meetings.editing;
  const p = h.save();
  await tick();
  assert.equal(h.saves.length, n + 1, 'Save sends again');
  assert.deepEqual([h.saves[n].data.text, h.saves[n].data.baseVersion, h.saves[n].data.baseRev], [text, ed.version, ed.rev]);
  h.saves[n].done({ saved: true });
  await p;
  assert.equal(h.state.meetings.editing, ed.mine ? ed : null);
}

test('I3 (R40): a second Save while the newer text is read sends nothing, and the person’s text is never replaced by a repeated refusal', async () => {
  for (const mode of ['default', 'compact']) {
    const h = await refused(mode);
    // During the conflict read: Save sends nothing, and there is no conflict to start from yet.
    await h.ctl.handle('doc-edit-save', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.equal(h.saves.length, 1, `${mode}: the refused base is not sent again`);
    assert.deepEqual([h.ed.draft, h.ed.mine, h.ed.conflict], ['MY WORK', null, null]);
    h.conflictRead().done({ text: 'THEIRS' });
    await h.saving;
    assert.deepEqual([h.ed.conflict?.text, h.ed.conflict?.rev, h.ed.saving], ['THEIRS', 2, false], mode);
    // The full steps that lost the text: Start from the newer text, then again.
    await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.deepEqual([h.ed.draft, h.ed.mine, h.ed.rev, h.ed.conflict], ['THEIRS', 'MY WORK', 2, null], mode);
    await tick();
    assert.equal(h.ed.conflict, null, `${mode}: no second, false conflict`);
    await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.equal(h.ed.mine, 'MY WORK', `${mode}: the person’s text is still there`);
    h.type('THEIRS, with MY WORK');
    await savesAgain(h, 'THEIRS, with MY WORK');
  }
});

test('I3 (R40): a refusal for a base the edit has since left changes nothing: not the edit, its conflict or the person’s kept text', async () => {
  // An earlier conflict is showing; Save again (refused again, slowly), then Start from the newer text.
  const h = await refused();
  h.conflictRead().done({ text: 'THEIRS' });
  await h.saving;
  const second = h.save();
  await tick();
  assert.equal(h.saves.length, 2);
  await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.deepEqual([h.ed.draft, h.ed.mine, h.ed.rev], ['THEIRS', 'MY WORK', 2]);
  const reads = h.reads.length;
  h.saves[1].fail(failure('conflict', 'This document changed while you were editing it.'));
  await second;
  assert.equal(h.reads.length, reads, 'no read of the newer text for a base already left');
  assert.deepEqual([h.ed.draft, h.ed.mine, h.ed.rev, h.ed.conflict, h.ed.saving], ['THEIRS', 'MY WORK', 2, null, false]);
  await savesAgain(h, 'THEIRS');
  // The base changes during the conflict read itself (only another answer can do that): the same.
  const r = await refused();
  Object.assign(r.ed, { version: 1, rev: 2 });
  r.conflictRead().done({ text: 'THEIRS' });
  await r.saving;
  assert.deepEqual([r.ed.conflict, r.ed.draft, r.ed.saving], [null, 'MY WORK', false]);
  // A save that succeeds for a base the edit has left neither closes it nor moves its base.
  const s = editing();
  await s.edit('mtg-philips', 'meeting-notes', '# A');
  s.type('MY WORK');
  const saving = s.save();
  await tick();
  Object.assign(s.state.meetings.editing, { version: 3, rev: 9 });
  const ed = s.state.meetings.editing;
  s.saves[0].done({ saved: true });
  await saving;
  assert.equal(s.state.meetings.editing, ed);
  assert.deepEqual([ed.version, ed.rev, ed.draft], [3, 9, 'MY WORK']);
});

test('A: a second conflict keeps the first "Your earlier edit" too, and a Save keeps them all until the person discards them', async () => {
  /** Every "Your earlier edit" the edit keeps, newest first. */
  const earlier = ed => [ed.mine, ...(ed.earlier || [])].filter(x => x != null);
  for (const mode of ['default', 'compact']) {
    const h = await refused(mode);
    h.conflictRead().done({ text: 'THEIRS' });
    await h.saving;
    await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.deepEqual(earlier(h.ed), ['MY WORK'], mode);
    // A second edit, refused again.
    h.type('SECOND WORK');
    const second = h.save();
    await tick();
    h.saves[1].fail(failure('conflict', 'This document changed while you were editing it.'));
    await tick();
    h.record('mtg-philips').data.docs.find(d => d.id === 'meeting-notes').rev = 3;
    h.reads.at(-1).done({ text: 'THEIRS 2' });
    await second;
    assert.equal(h.ed.conflict?.text, 'THEIRS 2', mode);
    assert.deepEqual(earlier(h.ed), ['MY WORK'], `${mode}: kept beside the second conflict`);
    await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.deepEqual([h.ed.draft, h.ed.rev, earlier(h.ed)], ['THEIRS 2', 3, ['SECOND WORK', 'MY WORK']], `${mode}: neither earlier edit is gone`);
    // A successful Save keeps the edit open with both, on what it stored.
    h.type('THEIRS 2, merged');
    const saving = h.save();
    await tick();
    h.stored1(2);
    await saving;
    assert.equal(h.state.meetings.editing, h.ed, `${mode}: still open after Save`);
    assert.deepEqual([h.ed.draft, h.ed.original, h.ed.rev, h.ed.conflict, earlier(h.ed)], ['THEIRS 2, merged', 'THEIRS 2, merged', 4, null, ['SECOND WORK', 'MY WORK']], mode);
    assert.match(h.calls.toasts.at(-1).message, /Saved to notes\.md/, mode);
    // Only Cancel (in Compact after its question) discards them.
    await h.ctl.handle('doc-edit-cancel', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    if (h.state.meetings.editing) await h.calls.modals.at(-1).onConfirm();
    assert.equal(h.state.meetings.editing, null, mode);
  }
});

test('B: Save says when the edited document was made, so notes deleted and made again are a conflict, and starting from them saves', async () => {
  for (const mode of ['default', 'compact']) {
    const h = editing(mode);
    const doc = () => h.record('mtg-philips').data.docs.find(d => d.id === 'meeting-notes');
    const made = doc().createdAt;
    assert.equal(typeof made, 'number');
    await h.edit('mtg-philips', 'meeting-notes', '# A');
    h.type('MY WORK');
    const first = h.save();
    await tick();
    assert.deepEqual(h.saves[0].data, { meetingId: 'mtg-philips', docId: 'meeting-notes', action: 'edit', text: 'MY WORK', baseVersion: 1, baseRev: 1, baseCreatedAt: made }, mode);
    // Deleted and made again meanwhile: version 1, rev 1 again, made later. Native refuses.
    Object.assign(doc(), { version: 1, rev: 1, createdAt: made + 600 });
    h.saves[0].fail(failure('conflict', 'This document changed while you were editing it.'));
    await tick();
    h.reads.at(-1).done({ text: 'MADE AGAIN' });
    await first;
    await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.deepEqual([h.state.meetings.editing.draft, h.state.meetings.editing.mine], ['MADE AGAIN', 'MY WORK'], mode);
    // The next Save is on the notes made again.
    const second = h.save();
    await tick();
    assert.deepEqual([h.saves[1].data.baseVersion, h.saves[1].data.baseRev, h.saves[1].data.baseCreatedAt], [1, 1, made + 600], mode);
    h.stored1(1);
    await second;
  }
});

test('I3 (R40): an edit cancelled or replaced while the newer text is read gets no conflict, and a failed read of it still lets the person save', async () => {
  for (const mode of ['default', 'compact']) {
    // Cancelled during the read (the question about discarding is confirmed).
    const c = await refused(mode);
    await c.ctl.handle('doc-edit-cancel', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    if (c.state.meetings.editing) await c.calls.modals.at(-1).onConfirm();
    assert.equal(c.state.meetings.editing, null);
    const draws = c.calls.render;
    c.conflictRead().done({ text: 'THEIRS' });
    await c.saving;
    assert.deepEqual([c.state.meetings.editing, c.ed.conflict, c.ed.saving], [null, null, false], mode);
    assert.equal(c.calls.render, draws, `${mode}: nothing drawn for an edit that is gone`);
    // Replaced by another document's edit during the read.
    const r = await refused(mode);
    const replace = () => r.ctl.handle('doc-edit', control({ id: 'mtg-philips', doc: 'short-summary' }));
    if (mode === 'compact') await discarding(r, replace, '# B');
    else {
      const opening = replace();
      await tick();
      r.reads.at(-1).done({ text: '# B' });
      await opening;
    }
    r.type('# B, not saved');
    const other = r.state.meetings.editing;
    assert.notEqual(other, r.ed);
    for (const x of r.reads) x.done({ text: 'THEIRS' });
    await r.saving;
    assert.equal(r.state.meetings.editing, other);
    assert.deepEqual([other.draft, other.conflict, r.ed.conflict], ['# B, not saved', null, null], mode);
    await savesAgain(r, '# B, not saved');
    // The read of the newer text fails: the conflict still shows, the text stays, Save works.
    const f = await refused(mode);
    f.conflictRead().fail(failure('folder_missing', 'The meeting folder is gone.'));
    await f.saving;
    assert.deepEqual([f.ed.draft, f.ed.conflict?.text, f.ed.saving], ['MY WORK', '', false], mode);
    const n = f.saves.length;
    f.save();
    await tick();
    assert.equal(f.saves.length, n + 1, `${mode}: Save works again`);
    assert.equal(f.saves[n].data.text, 'MY WORK');
  }
});

// ---------------------------------------------------------------- fix round 3 (B1)

/** A Compact page on the Philips sync with the document (`notes`), or with its panel on
 *  `transcript` or `files`, every `meeting_read` held. `load()` reads that part; `bump()` changes
 *  the record's revision, `reload()` is the Reload action. In Default, its Notes. */
function reading(pane, mode = 'compact') {
  // The glossary can't be read here, so a draw is only ever for the part itself.
  const h = slowReads(mode, { pane: 'notes', ...(pane === 'notes' ? {} : { panel: { id: 'mtg-philips', tab: pane, show: true } }) }, { meeting_text: new Error('no glossary') });
  let n = 0;
  h.bump = () => { h.record('mtg-philips').revision = `r-newer-${++n}`; };
  h.reload = () => h.ctl.handle('meeting-reload', control({ id: 'mtg-philips' }));
  h.part = pane === 'transcript' ? 'transcript' : pane === 'files' ? 'files' : 'doc';
  /** The reads of that part, oldest first (the transcript and the document are always read). */
  h.own = () => h.of(h.part).filter(r => !r.data.version);
  h.answer = (r, text) => r.done(r.data.part === 'transcript' ? { segments: SEGMENTS.slice(0, text) } : r.data.part === 'files' ? { files: Array.from({ length: text }, (_, i) => ({ name: `f${i}` })) } : { text: `# ${text}` });
  h.refuse = r => r.fail(failure('folder_missing', 'The meeting folder is gone.'));
  h.others = () => { for (const r of h.reads) if (!h.own().includes(r)) h.answer(r, 1); };
  /** What the page has for the part now: a size or text, or its error's code. */
  h.has = () => {
    const d = h.ctl.data('mtg-philips');
    const got = h.part === 'transcript' ? d.transcript : h.part === 'files' ? d.files : d.docs?.['meeting-notes'];
    return got?.error ? got.error.code : got?.segments?.length ?? got?.files?.length ?? got?.text ?? null;
  };
  return h;
}
const sized = (pane, n) => (pane === 'notes' ? `# ${n}` : n);

test('B1: an old read that ends after a newer one sends no third request and never replaces the newer answer, an error included', async () => {
  for (const pane of ['transcript', 'notes', 'files']) {
    for (const change of ['revision', 'reload']) {
      for (const newer of ['succeeds', 'fails']) {
        for (const waiting of [false, true]) {
          const what = `${pane}, ${change}, the newer read ${newer}${waiting ? ', a second caller waiting for the old one' : ''}`;
          const h = reading(pane);
          const old = [h.ctl.load()];
          await tick();
          if (waiting) old.push(h.ctl.load());
          await tick();
          assert.equal(h.own().length, 1, what);
          let next;
          if (change === 'revision') { h.bump(); next = h.ctl.load(); } else next = h.reload();
          await tick();
          assert.equal(h.own().length, 2, `${what}: the newer read`);
          h.others();
          await tick();
          const before = h.calls.render;
          if (newer === 'succeeds') h.answer(h.own()[1], 3); else h.refuse(h.own()[1]);
          await next;
          const kept = newer === 'succeeds' ? sized(pane, 3) : 'folder_missing';
          assert.equal(h.has(), kept, `${what}: the newer answer shows`);
          const draws = h.calls.render;
          assert.ok(draws - before <= 1, what);
          h.answer(h.own()[0], 9);
          await Promise.all(old);
          await tick();
          assert.equal(h.own().length, 2, `${what}: exactly two requests`);
          assert.equal(h.has(), kept, `${what}: the newer answer is kept`);
          assert.equal(h.calls.render, draws, `${what}: no draw for the old answer`);
        }
      }
    }
  }
});

test('B1: a document’s cached error is still read again when asked for directly, and an earlier version’s read is not taken for the current text', async () => {
  // A failed newer read, then Copy asks for the document itself: read again.
  const h = reading('notes');
  const old = h.ctl.load();
  await tick();
  h.bump();
  const next = h.ctl.load();
  await tick();
  h.others();
  h.refuse(h.own()[1]);
  await next;
  h.answer(h.own()[0], 9);
  await old;
  assert.deepEqual([h.own().length, h.has()], [2, 'folder_missing']);
  const copy = h.ctl.handle('doc-copy', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  await tick();
  assert.equal(h.own().length, 3, 'a direct ask reads the failed document again');
  h.answer(h.own()[2], 4);
  await copy;
  assert.deepEqual([h.calls.copied.at(-1), h.has()], ['# 4', '# 4']);
  // A failed transcript is not read again by a draw: only Reload does that.
  const t = reading('transcript');
  const first = t.ctl.load();
  await tick();
  t.refuse(t.own()[0]);
  t.others();
  await first;
  await t.ctl.load();
  assert.equal(t.own().length, 1);
  const again = t.reload();
  await tick();
  assert.equal(t.own().length, 2);
  t.answer(t.own()[1], 2);
  t.others();
  await again;
  assert.equal(t.has(), 2);
  // The current entry has the earlier version's text only: the old read still needs the current one.
  // (Default's Notes reads both.)
  const v = reading('notes', 'default');
  const stale = v.ctl.load();
  await tick();
  v.bump();
  v.state.meetings.version = { 'mtg-philips:meeting-notes': 1 };
  const fresh = v.ctl.load();
  await tick();
  const versions = () => v.reads.filter(r => r.data.part === 'doc' && r.data.version === 1);
  assert.deepEqual([v.own().length, versions().length], [2, 1]);
  versions()[0].done({ text: '# v1' });
  v.others();
  await tick();
  v.answer(v.own()[0], 9);
  await tick();
  assert.equal(v.own().length, 2, 'it waits for the current text’s own read, and asks for nothing');
  assert.equal(v.has(), null, 'the earlier version is not shown as the current text');
  v.answer(v.own()[1], 5);
  await Promise.all([stale, fresh]);
  assert.deepEqual([v.own().length, v.has(), v.ctl.data('mtg-philips').docs['meeting-notes@1'].text], [2, '# 5', '# v1']);
});

test('B1: three reads after two changes keep the newest answer whichever older one ends last', async () => {
  for (const pane of ['transcript', 'notes', 'files']) {
    for (const order of [[2, 1, 0], [2, 0, 1], [1, 2, 0], [1, 0, 2], [0, 2, 1]]) {
      const what = `${pane}, ending in the order ${order}`;
      const h = reading(pane);
      const loads = [h.ctl.load()];
      await tick();
      for (let i = 0; i < 2; i++) { h.bump(); loads.push(h.ctl.load()); await tick(); }
      assert.equal(h.own().length, 3, what);
      h.others();
      const before = h.calls.render;
      for (const i of order) { h.answer(h.own()[i], i + 1); await tick(); await tick(); }
      await Promise.all(loads);
      assert.equal(h.own().length, 3, `${what}: three requests, no more`);
      assert.equal(h.has(), sized(pane, 3), `${what}: the newest answer`);
      assert.equal(h.calls.render - before, 1, `${what}: drawn once, for the newest`);
    }
  }
});

test('B1: an old read that ends first waits for the newer one, or starts it when nobody has asked yet', async () => {
  for (const pane of ['transcript', 'notes', 'files']) {
    // The newer read is running.
    const h = reading(pane);
    const old = h.ctl.load();
    await tick();
    h.bump();
    const next = h.ctl.load();
    await tick();
    h.others();
    h.answer(h.own()[0], 9);
    await tick();
    assert.deepEqual([h.own().length, h.has()], [2, null], `${pane}: nothing shown yet, nothing more asked`);
    h.answer(h.own()[1], 3);
    await Promise.all([old, next]);
    assert.deepEqual([h.own().length, h.has()], [2, sized(pane, 3)], pane);
    // Nobody has asked since the change: the old read's caller reads again, once.
    const n = reading(pane);
    const only = n.ctl.load();
    await tick();
    n.others();
    await tick();
    n.bump();
    const before = n.calls.render;
    n.answer(n.own()[0], 9);
    await tick();
    assert.equal(n.own().length, 2, `${pane}: read again for the new revision`);
    n.answer(n.own()[1], 3);
    await only;
    assert.deepEqual([n.own().length, n.has(), n.calls.render - before], [2, sized(pane, 3), 1], pane);
  }
});

test('an opened fold stays open for that document', async () => {
  const { ctl, state, calls } = harness({ view: { selected: 'mtg-philips', pane: 'summary' } });
  const fold = n => ctl.handle('meeting-fold-items', control({ id: 'mtg-philips', doc: 'meeting-notes', fold: String(n) }));
  const draws = () => calls.render;
  const before = draws();
  await fold(0);
  assert.deepEqual(state.meetings.foldOpen, { 'mtg-philips:meeting-notes': [0] });
  assert.equal(draws(), before + 1, 'draws once');
  await fold(1);
  assert.deepEqual(state.meetings.foldOpen['mtg-philips:meeting-notes'], [0, 1]);
  await fold(0);
  assert.deepEqual(state.meetings.foldOpen['mtg-philips:meeting-notes'], [1]);
  await ctl.handle('meeting-fold-items', control({ id: 'mtg-philips', doc: 'short-summary', fold: '0' }));
  assert.deepEqual(state.meetings.foldOpen, { 'mtg-philips:meeting-notes': [1], 'mtg-philips:short-summary': [0] });
  assert.deepEqual(calls.mutate, [], 'view state only');
});

// ---------------------------------------------------------------- Compact: editing in place

/** `editing()` in Compact's summary (Default: Notes), with that view's own Edit: `click` presses
 *  it, `start` also answers its read. `docs` are more documents of the Philips sync. */
function inPlace(mode = 'compact', { docs = [], ...rest } = {}) {
  const h = editing(mode, rest);
  h.record('mtg-philips').data.docs.push(...docs.map(id => ({ ...h.record('mtg-philips').data.docs[0], id, name: id, template: id, file: `${id}.md` })));
  if (mode === 'compact') h.state.meetings.pane = 'summary';
  h.ctl.ensureSelection();
  h.click = (id, doc) => h.ctl.handle(mode === 'compact' ? 'meeting-edit-tab' : 'doc-edit', control({ id, doc }));
  h.start = async (id, doc, text) => {
    const from = h.reads.length;
    const opening = h.click(id, doc);
    await tick();
    for (const r of h.reads.slice(from)) r.done({ text });
    await opening;
  };
  /** Presses Edit where it should ask: it neither reads nor waits for anything. */
  h.ask = (id, doc) => { const asked = h.click(id, doc); return Promise.race([asked, tick()]); };
  h.cancel = () => { const ed = h.state.meetings.editing; return h.ctl.handle('doc-edit-cancel', { dataset: { id: ed.meetingId, doc: ed.docId } }); };
  /** What the meeting shows: its pane, its document and its summary tab. */
  h.shows = (id = 'mtg-philips') => [h.state.meetings.pane, h.state.meetings.docView[id], h.state.meetings.summaryTab[id]];
  return h;
}
/** The person answers the last dialog: its step, then it closes, as ui.js does. */
async function discard(h) {
  const dialog = h.calls.modals.at(-1);
  await dialog.onConfirm();
  dialog.onClose?.();
}
const EDIT = '.ws-mtg-strip [data-action="meeting-edit-tab"]';
const EDITOR = '#meeting-doc-editor';
/** Whether the open edit has unsaved text. */
const dirty = h => editDirty(h.state.meetings.editing);

test('Edit in Compact stays in the summary', async () => {
  const h = inPlace('compact', { docs: ['extra-1', 'extra-2', 'extra-3'] });
  await h.start('mtg-philips', 'short-summary', '# B');
  assert.deepEqual(h.shows(), ['summary', 'short-summary', 'doc:short-summary']);
  const ed = h.state.meetings.editing;
  assert.deepEqual([ed.meetingId, ed.docId, ed.name, ed.draft, ed.original], ['mtg-philips', 'short-summary', 'Short summary', '# B', '# B']);
  assert.equal(h.calls.focus.at(-1), EDITOR);
  await h.cancel();
  // A document under More ▾.
  await h.start('mtg-philips', 'extra-3', '# E');
  assert.deepEqual(h.shows(), ['summary', 'extra-3', 'doc:extra-3']);
  assert.equal(h.state.meetings.editing.original, '# E');
  assert.equal(h.calls.focus.at(-1), EDITOR);
  await h.cancel();
  // A pinned template's tab holds its document.
  h.s.settings.meetings = { ...h.s.settings.meetings, summaryTabs: ['short-summary'] };
  await h.start('mtg-philips', 'short-summary', '# B');
  assert.deepEqual(h.shows(), ['summary', 'short-summary', 'tpl:short-summary']);
  await h.cancel();
  // The Notes pane's own Edit, with Side by side left on: the edit is in the summary all the same.
  Object.assign(h.state.meetings, { pane: 'notes', compare: true });
  await h.edit('mtg-philips', 'meeting-notes', '# A');
  assert.deepEqual([h.shows(), h.state.meetings.compare], [['summary', 'meeting-notes', 'doc:meeting-notes'], false]);
});

test('another Edit asks before it replaces unsaved text, in Compact only', async () => {
  for (const [id, doc] of [['mtg-philips', 'short-summary'], ['mtg-roadmap', 'meeting-notes']]) {
    const h = inPlace();
    await h.start('mtg-philips', 'meeting-notes', '# A');
    h.type('# A, mine');
    const ed = h.state.meetings.editing;
    if (id !== 'mtg-philips') await h.ctl.handle('meeting-select', control({ id }));
    const [shown, reads] = [JSON.stringify([h.shows(), h.shows(id)]), h.reads.length];
    await h.ask(id, doc);
    const dialog = h.calls.modals.at(-1);
    assert.deepEqual([dialog?.title, dialog?.confirm, dialog?.variant, dialog?.initialFocus], ['Discard your changes?', 'Discard', 'danger', 'cancel'], id);
    // Cancelled: the edit, its text and what is shown are as they were; nothing was read.
    dialog.onClose?.();
    assert.equal(h.state.meetings.editing, ed);
    assert.deepEqual([ed.draft, h.reads.length, JSON.stringify([h.shows(), h.shows(id)])], ['# A, mine', reads, shown]);
    // Asked again, and discarded: the new edit starts, and the editor has focus once the dialog is gone.
    await h.ask(id, doc);
    assert.equal(h.calls.modals.length, 2);
    const closing = discard(h);
    await tick();
    assert.equal(h.state.meetings.editing, ed, 'kept until the new text is there');
    h.calls.focus.length = 0;
    h.reads.at(-1).done({ text: '# B' });
    await closing;
    assert.deepEqual(draftOf(h), [id, doc, '# B']);
    assert.deepEqual(h.shows(id), ['summary', doc, `doc:${doc}`]);
    assert.deepEqual(h.calls.focus, [EDITOR, EDITOR], 'once drawn, and again once the dialog has closed');
    assert.equal(h.calls.modals.length, 2, 'asked once');
    // An unchanged edit is replaced at once.
    if (id !== 'mtg-philips') await h.ctl.handle('meeting-select', control({ id: 'mtg-philips' }));
    await h.start('mtg-philips', 'meeting-notes', '# A');
    assert.deepEqual([draftOf(h), h.calls.modals.length], [['mtg-philips', 'meeting-notes', '# A'], 2]);
  }
  // The same document's Edit again: its editor, with its text.
  const same = inPlace();
  await same.start('mtg-philips', 'meeting-notes', '# A');
  same.type('# A, mine');
  const ed = same.state.meetings.editing;
  const reads = same.reads.length;
  same.state.meetings.pane = 'files';
  same.calls.focus.length = 0;
  await same.click('mtg-philips', 'meeting-notes');
  assert.equal(same.state.meetings.editing, ed);
  assert.deepEqual([ed.draft, same.state.meetings.pane, same.calls.focus, same.calls.modals, same.reads.length], ['# A, mine', 'summary', [EDITOR], [], reads]);
  // Default replaces the edit without asking.
  const d = inPlace('default');
  await d.start('mtg-philips', 'meeting-notes', '# A');
  d.type('# A, mine');
  await d.start('mtg-philips', 'short-summary', '# B');
  assert.deepEqual([draftOf(d), d.calls.modals], [['mtg-philips', 'short-summary', '# B'], []]);
  d.type('# B, mine');
  await d.start('mtg-philips', 'short-summary', '# B');
  assert.deepEqual([draftOf(d), d.calls.modals], [['mtg-philips', 'short-summary', '# B'], []], 'also the same document’s');
});

test('text typed while another document is read is asked about too, before it is replaced', async () => {
  // Unchanged at the click, typed in before the answer.
  const h = inPlace();
  await h.start('mtg-philips', 'meeting-notes', '# A');
  const ed = h.state.meetings.editing;
  const opening = h.click('mtg-philips', 'short-summary');
  await tick();
  h.type('# A, mine');
  h.reads.at(-1).done({ text: '# B' });
  await opening;
  assert.equal(h.state.meetings.editing, ed);
  assert.deepEqual([ed.draft, h.calls.modals.map(m => m.title)], ['# A, mine', ['Discard your changes?']]);
  await discard(h);
  assert.deepEqual(draftOf(h), ['mtg-philips', 'short-summary', '# B']);
  // Discarded, then typed in before the answer: that text is asked about again.
  const t = inPlace();
  await t.start('mtg-philips', 'meeting-notes', '# A');
  t.type('# A, mine');
  await t.ask('mtg-philips', 'short-summary');
  const closing = t.calls.modals[0].onConfirm();
  await tick();
  t.type('# A, mine, and more');
  t.reads.at(-1).done({ text: '# B' });
  await closing;
  assert.deepEqual([draftOf(t), t.calls.modals.length], [['mtg-philips', 'meeting-notes', '# A, mine, and more'], 2]);
});

test('a discard that can’t go on keeps the text: the read fails, the dialog closes first, or the person moved on', async () => {
  const asked = async () => {
    const h = inPlace();
    await h.start('mtg-philips', 'meeting-notes', '# A');
    h.type('# A, mine');
    await h.ask('mtg-philips', 'short-summary');
    h.dialog = h.calls.modals.at(-1);
    h.n = h.reads.length;
    return h;
  };
  const kept = (h, why) => assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A, mine'], why);
  const failed = await asked();
  const going = failed.dialog.onConfirm();
  await tick();
  failed.reads.at(-1).fail(failure('folder_missing', 'The meeting folder is gone.'));
  await assert.rejects(going, /folder is gone/, 'the dialog shows why');
  kept(failed, 'the read failed');
  const closed = await asked();
  const late = closed.dialog.onConfirm();
  await tick();
  closed.dialog.onClose?.();
  closed.reads.at(-1).done({ text: '# B' });
  await late;
  kept(closed, 'the dialog closed before the answer');
  const moves = {
    meeting: h => h.ctl.open('mtg-roadmap'),
    page: async h => { h.state.route = 'today'; h.ctl.moved(); },
    view: async h => h.toView('default'),
  };
  for (const [name, move] of Object.entries(moves)) {
    const h = await asked();
    await move(h);
    // Never waits for a read: one that starts anyway fails the check below, not the clock.
    await Promise.race([discard(h), tick()]);
    kept(h, `another ${name}`);
    assert.equal(h.reads.length, h.n, `another ${name}: nothing is read`);
  }
  // The edit the dialog asked about was saved meanwhile, and another one is open: that one stays.
  const c = inPlace();
  await c.start('mtg-philips', 'meeting-notes', '# A');
  c.type('# A, mine');
  const saving = c.save();
  await tick();
  await c.cancel();
  const dialog = c.calls.modals.at(-1);
  c.stored1(0);
  await saving;
  await c.start('mtg-philips', 'short-summary', '# B');
  c.type('# B, mine');
  await dialog.onConfirm();
  assert.deepEqual(draftOf(c), ['mtg-philips', 'short-summary', '# B, mine']);
});

test('a save moves what counts as unsaved', async () => {
  const h = inPlace();
  await h.start('mtg-philips', 'meeting-notes', '# A');
  assert.equal(dirty(h), false);
  h.type('# A, first');
  assert.equal(dirty(h), true);
  const first = h.save();
  await tick();
  h.type('# A, first, and more');
  h.stored1(0);
  await first;
  const ed = h.state.meetings.editing;
  assert.deepEqual([ed.original, ed.draft, dirty(h)], ['# A, first', '# A, first, and more', true]);
  h.type('# A, first');
  assert.equal(dirty(h), false, 'what was stored is saved');
  // Typed back to the text it was opened with: that isn’t what is stored any more.
  h.type('# A');
  assert.equal(dirty(h), true);
  // A conflict, then starting again from the newer text, with "Your earlier edit" kept.
  const second = h.save();
  await tick();
  h.saves[1].fail(failure('conflict'));
  await tick();
  h.record('mtg-philips').data.docs[0].rev = 9;
  h.reads.at(-1).done({ text: '# Newer' });
  await second;
  h.type('# A, first');
  assert.equal(ed.conflict?.text, '# Newer');
  assert.equal(dirty(h), true, 'a conflict counts, whatever the text');
  await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.deepEqual([ed.draft, ed.original, ed.mine], ['# Newer', '# Newer', '# A, first']);
  assert.equal(dirty(h), true, '"Your earlier edit" counts');
  // So Cancel asks about it.
  await h.cancel();
  assert.deepEqual([h.calls.modals.map(m => m.title), h.state.meetings.editing], [['Discard your changes?'], ed]);
  assert.equal(editDirty(null), false);
});

test('Save and Cancel go back to the same document and focus Edit', async () => {
  // Cancel with nothing to lose, and with changes discarded; `cancel` is also what Escape in the
  // editor sends, with no control.
  for (const changed of [false, true]) {
    const h = inPlace('compact', { docs: ['extra-1', 'extra-2', 'extra-3'] });
    await h.start('mtg-philips', 'extra-3', '# E');
    // Something else (a link, say) chose another tab meanwhile.
    h.state.meetings.summaryTab = { 'mtg-philips': 'doc:meeting-notes' };
    h.state.meetings.docView['mtg-philips'] = 'meeting-notes';
    if (changed) h.type('# E, mine');
    h.calls.focus.length = 0;
    await h.cancel();
    assert.equal(h.calls.modals.length, changed ? 1 : 0);
    if (changed) await discard(h);
    assert.equal(h.state.meetings.editing, null);
    assert.deepEqual(h.shows(), ['summary', 'extra-3', 'doc:extra-3']);
    assert.deepEqual(h.calls.focus, changed ? [EDIT, EDIT] : [EDIT], 'again once the dialog has closed');
  }
  // A notification opened another meeting behind the dialog: it stays where it opened.
  const away = inPlace();
  await away.start('mtg-philips', 'meeting-notes', '# A');
  away.type('# A, mine');
  await away.cancel();
  await away.ctl.open('mtg-roadmap', 'transcript');
  away.calls.focus.length = 0;
  await discard(away);
  assert.deepEqual([away.state.meetings.editing, away.state.meetings.selected, opened(away), away.calls.focus], [null, 'mtg-roadmap', 'transcript', []]);
  // Nothing open any more (Escape twice, say): nothing to close.
  const none = inPlace();
  await none.ctl.handle('doc-edit-cancel', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
  assert.deepEqual([none.state.meetings.editing, none.calls.modals, none.calls.focus], [null, [], []]);
  // Cancel answered with Cancel: nothing changes.
  const stay = inPlace();
  await stay.start('mtg-philips', 'meeting-notes', '# A');
  stay.type('# A, mine');
  stay.calls.focus.length = 0;
  await stay.cancel();
  stay.calls.modals[0].onClose?.();
  assert.deepEqual([draftOf(stay), stay.calls.focus], [['mtg-philips', 'meeting-notes', '# A, mine'], []]);
  // Save.
  const s = inPlace();
  await s.start('mtg-philips', 'short-summary', '# B');
  s.state.meetings.summaryTab = {};
  s.type('# B, mine');
  s.calls.focus.length = 0;
  const saving = s.save();
  await tick();
  assert.deepEqual(s.calls.focus, [], 'not before it is saved');
  s.stored1(0);
  await saving;
  assert.deepEqual([s.state.meetings.editing, s.shows(), s.calls.focus], [null, ['summary', 'short-summary', 'doc:short-summary'], [EDIT]]);
  // A conflict, or a save that failed, keeps the editor, its text and the focus.
  for (const code of ['conflict', 'folder_unwritable']) {
    const k = inPlace();
    await k.start('mtg-philips', 'short-summary', '# B');
    k.type('# B, mine');
    k.calls.focus.length = 0;
    const trying = k.save();
    await tick();
    k.saves[0].fail(failure(code));
    if (code === 'conflict') {
      await tick();
      k.reads.at(-1).done({ text: '# Newer' });
      await trying;
    } else await assert.rejects(trying, /folder_unwritable/);
    assert.deepEqual([draftOf(k), k.calls.focus, k.calls.toasts], [['mtg-philips', 'short-summary', '# B, mine'], [], []], code);
    assert.deepEqual([k.shows(), dirty(k)], [['summary', 'short-summary', 'doc:short-summary'], true], code);
  }
  // Default keeps its section, its document and the focus.
  for (const end of ['save', 'cancel']) {
    const d = inPlace('default');
    await d.start('mtg-philips', 'meeting-notes', '# A');
    d.state.meetings.docView['mtg-philips'] = 'short-summary';
    d.calls.focus.length = 0;
    const ending = d[end]();
    await tick();
    if (end === 'save') d.stored1(0);
    await ending;
    assert.deepEqual([d.state.meetings.editing, d.shows(), d.calls.focus], [null, ['notes', 'short-summary', undefined], []], end);
  }
});

test('a late save takes nobody back and takes no focus from a field', async () => {
  const saving = async options => {
    const h = inPlace('compact', options);
    await h.start('mtg-philips', 'short-summary', '# B');
    h.type('# B, mine');
    h.late = h.save();
    await tick();
    return h;
  };
  const moves = {
    meeting: h => h.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' })),
    time: h => h.ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', line: '3' })),
    'panel tab': h => h.ctl.handle('meeting-panel-tab', control({ tab: 'files' })),
    'panel closed': h => h.ctl.handle('meeting-panel-close', control()),
    page: async h => { h.state.route = 'today'; h.ctl.moved(); },
  };
  for (const [name, move] of Object.entries(moves)) {
    const h = await saving();
    await move(h);
    const panel = JSON.stringify([h.state.meetings.panel, h.state.meetings.selected]);
    h.calls.focus.length = 0;
    h.stored1(0);
    await h.late;
    assert.deepEqual([h.state.meetings.editing, JSON.stringify([h.state.meetings.panel, h.state.meetings.selected]), h.calls.focus], [null, panel, []], name);
    assert.equal(h.state.meetings.summaryTab['mtg-philips'], 'doc:short-summary', `${name}: its document is there to come back to`);
  }
  // In the same place, typing in another field (or with a dialog open).
  const typing = await saving({ canRender: () => false });
  typing.calls.focus.length = 0;
  typing.stored1(0);
  await typing.late;
  assert.deepEqual([typing.state.meetings.editing, typing.calls.focus], [null, []]);
});

test('the edit survives its document being deleted', async () => {
  const h = inPlace();
  await h.start('mtg-philips', 'short-summary', '# B');
  h.type('# B, mine');
  const { data } = h.record('mtg-philips');
  data.docs = data.docs.filter(d => d.id !== 'short-summary');
  h.record('mtg-philips').revision = 'r-newer';
  h.ctl.ensureSelection();
  const ed = h.state.meetings.editing;
  assert.deepEqual(draftOf(h), ['mtg-philips', 'short-summary', '# B, mine']);
  await h.ctl.handle('doc-edit-copy', control());
  assert.deepEqual(h.calls.copied, ['# B, mine']);
  // With "Your earlier edit" (which shows too), it is the text in the editor that is copied.
  ed.mine = '# Earlier';
  await h.ctl.handle('doc-edit-copy', control());
  assert.equal(h.calls.copied.at(-1), '# B, mine');
  ed.mine = null;
  // Save says why, as before, and keeps the edit, however often it is tried.
  for (const n of [0, 1]) {
    const saving = h.save();
    await tick();
    h.saves[n].fail(failure('not_found', 'This document is no longer there.'));
    await assert.rejects(saving, /This document is no longer there\./);
    assert.equal(h.state.meetings.editing, ed);
    assert.deepEqual([ed.draft, ed.conflict, ed.saving], ['# B, mine', null, false]);
  }
  // Cancel and another Edit still ask, though its text can't be read any more.
  await h.cancel();
  await h.ask('mtg-philips', 'meeting-notes');
  assert.deepEqual([h.calls.modals.map(m => m.title), h.state.meetings.editing], [['Discard your changes?', 'Discard your changes?'], ed]);
  // Its meeting record goes too: the edit stays, also when the meeting leaves the list and is back.
  const events = h.s.records;
  h.s.records = events.filter(r => r.id !== 'mtg-philips');
  h.ctl.ensureSelection();
  assert.notEqual(h.state.meetings.selected, 'mtg-philips');
  assert.equal(h.state.meetings.editing, ed);
  h.s.records = events.filter(r => r.kind !== 'meeting' || r.id !== 'mtg-philips');
  await h.ctl.open('mtg-philips');
  assert.deepEqual([h.state.meetings.selected, draftOf(h)], ['mtg-philips', ['mtg-philips', 'short-summary', '# B, mine']]);
  // Discarded: with no document to go back to, the summary tab shown has focus, not Edit.
  h.calls.focus.length = 0;
  await h.cancel();
  await discard(h);
  assert.deepEqual([h.state.meetings.editing, [...new Set(h.calls.focus)]], [null, ['.ws-mtg-tabs [aria-selected="true"]']]);
});

test('a late document answer starts no edit after the person moved on', async () => {
  const moves = {
    meeting: h => h.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' })),
    'narrow tab': h => { h.ctl.resized(700); return h.ctl.handle('meeting-narrow-tab', control({ tab: 'files' })); },
    'time, narrow': h => { h.ctl.resized(700); return h.ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', line: '3' })); },
    page: async h => { h.state.route = 'today'; h.ctl.moved(); },
    'page and back': async h => { h.state.route = 'today'; h.ctl.moved(); h.state.route = 'meetings'; h.ctl.moved(); },
    view: async h => h.toView('default'),
  };
  for (const [name, move] of Object.entries(moves)) {
    for (const open of [false, true]) {
      const h = inPlace();
      // Also with another edit open, unchanged at the click and typed in since: it stays, unasked.
      if (open) await h.start('mtg-philips', 'meeting-notes', '# A');
      const opening = h.click('mtg-philips', 'short-summary');
      await tick();
      // Its own: a numbered line reads the transcript too.
      const read = h.reads.at(-1);
      if (open) h.type('# A, mine');
      await move(h);
      const [shown, renders] = [JSON.stringify(h.shows()), h.calls.render];
      h.calls.focus.length = 0;
      read.done({ text: '# B' });
      await opening;
      assert.deepEqual(draftOf(h), open ? ['mtg-philips', 'meeting-notes', '# A, mine'] : null, name);
      assert.deepEqual([JSON.stringify(h.shows()), h.calls.render, h.calls.focus, h.calls.modals], [shown, renders, [], []], name);
      assert.notEqual(h.state.meetings.summaryTab['mtg-philips'], 'doc:short-summary', `${name}: its tab isn’t chosen`);
    }
  }
});

test('an edit in place stays through a newer snapshot, another meeting and back, and focuses when the summary comes back', async () => {
  const h = inPlace();
  await h.start('mtg-philips', 'short-summary', '# B');
  h.type('# B, mine');
  const ed = h.state.meetings.editing;
  const before = JSON.stringify(ed);
  // Another window's change: the page reads the newer text beside the edit, never into it.
  Object.assign(h.record('mtg-philips').data.docs.find(d => d.id === 'short-summary'), { version: 2, rev: 5 });
  h.record('mtg-philips').revision = 'r-newer';
  h.ctl.ensureSelection();
  const from = h.reads.length;
  const loading = h.ctl.load();
  await tick();
  for (const r of h.reads.slice(from)) r.done(r.data.part === 'transcript' ? { segments: [] } : { text: '# B, theirs' });
  await loading;
  assert.deepEqual([h.state.meetings.editing === ed, JSON.stringify(ed)], [true, before]);
  // Another meeting (with its own filters and tabs) and another page, then back.
  await h.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
  await h.ctl.handle('meeting-summary-tab', control({ id: 'mtg-roadmap', key: 'doc:short-summary' }));
  h.state.route = 'today';
  h.ctl.moved();
  await h.ctl.open('mtg-philips');
  assert.deepEqual([h.state.meetings.editing === ed, JSON.stringify(ed), h.state.meetings.pane], [true, before, 'summary']);
  // A time opens the transcript beside it; in a narrow section Summary, or Esc, shows it again.
  await h.ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', line: '3' }));
  assert.deepEqual([opened(h), JSON.stringify(ed)], ['transcript', before]);
  h.ctl.resized(700);
  for (const back of [() => h.ctl.handle('meeting-narrow-tab', control({ tab: 'summary' })), () => h.ctl.key({ key: 'Escape', target: { closest: () => null } })]) {
    await h.ctl.handle('meeting-goto-line', control({ id: 'mtg-philips', line: '3' }));
    assert.equal(h.state.meetings.narrow.now, 'transcript');
    await back();
    assert.deepEqual([h.state.meetings.narrow, h.state.meetings.editing === ed, JSON.stringify(ed)], [{ on: true, tab: 'summary', now: null }, true, before]);
  }
  h.ctl.resized(900);
  // Save is still on what the person opened, so native refuses rather than lose the newer text.
  h.save();
  await tick();
  assert.deepEqual([h.saves[0].data.text, h.saves[0].data.baseVersion, h.saves[0].data.baseRev], ['# B, mine', 1, 1]);
});

const CHOOSE_TAB = {
  click: h => h.ctl.handle('meeting-summary-tab', control({ id: 'mtg-philips', key: 'doc:short-summary' })),
  arrow: h => h.ctl.key({ key: 'ArrowRight', target: { closest: sel => (sel.includes('ws-mtg-tabs') ? {} : null) } }),
};
for (const [name, tab] of Object.entries(CHOOSE_TAB)) {
  test(`choosing another summary tab (${name}) drops a late Edit answer`, async () => {
    const h = inPlace();
    const opening = h.click('mtg-philips', 'meeting-notes');
    await tick();
    await tab(h);
    const renders = h.calls.render;
    h.calls.focus.length = 0;
    h.reads[0].done({ text: '# A' });
    await opening;
    assert.deepEqual([h.state.meetings.editing, h.state.meetings.pane, h.state.meetings.summaryTab['mtg-philips']], [null, 'summary', 'doc:short-summary'], name);
    assert.deepEqual([h.calls.render, h.calls.focus], [renders, []], `${name}: nothing is drawn and no focus is taken`);
    // Edit on the tab chosen works as usual.
    await h.start('mtg-philips', 'short-summary', '# B');
    assert.deepEqual(draftOf(h), ['mtg-philips', 'short-summary', '# B'], name);
  });
}

/** Compact, with "# A, mine" unsaved: Edit on the Short summary has asked (`dialog`); `attempt()`
 *  presses Discard, up to its read, and `fails()` lets that read fail. */
async function askedToDiscard() {
  const h = inPlace();
  await h.start('mtg-philips', 'meeting-notes', '# A');
  h.type('# A, mine');
  await h.ask('mtg-philips', 'short-summary');
  h.dialog = h.calls.modals.at(-1);
  h.attempt = async () => { h.going = h.dialog.onConfirm(); await tick(); };
  h.fails = async () => {
    h.reads.at(-1).fail(failure('unreadable', 'It couldn’t be read.'));
    await assert.rejects(h.going, /couldn’t be read/, 'the dialog shows why');
  };
  return h;
}

test('after a failed read, Discard can be pressed again in the same dialog', async () => {
  const h = await askedToDiscard();
  for (const failures of [1, 2]) {
    const from = h.reads.length;
    await h.attempt();
    assert.equal(h.reads.length, from + 1, `attempt ${failures} reads the document`);
    await h.fails();
    assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A, mine']);
  }
  const from = h.reads.length;
  await h.attempt();
  assert.equal(h.reads.length, from + 1, 'and so does the next');
  h.calls.focus.length = 0;
  h.reads.at(-1).done({ text: '# B' });
  await h.going;
  h.dialog.onClose();
  assert.deepEqual([draftOf(h), h.calls.focus, h.calls.modals.length], [['mtg-philips', 'short-summary', '# B'], [EDITOR, EDITOR], 1]);
});

test('after a failed read, Discard does nothing once the person moved or the dialog closed', async () => {
  const moves = {
    meeting: h => h.ctl.open('mtg-roadmap'),
    'meeting and back': async h => { await h.ctl.open('mtg-roadmap'); await h.ctl.open('mtg-philips'); },
    page: async h => { h.state.route = 'today'; h.ctl.moved(); },
    view: async h => h.toView('default'),
    closed: async h => h.dialog.onClose(),
  };
  for (const [name, move] of Object.entries(moves)) {
    for (const during of [true, false]) {
      const h = await askedToDiscard();
      await h.attempt();
      if (during) await move(h);
      await h.fails();
      if (!during) await move(h);
      const from = h.reads.length;
      await Promise.race([h.dialog.onConfirm(), tick()]);
      const why = `${name}, ${during ? 'during' : 'after'} the read`;
      assert.equal(h.reads.length, from, `${why}: nothing is read`);
      assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A, mine'], why);
    }
  }
});

/** A Compact or Default edit opened on "# A", with a save of "# saved" still running (`saving`). */
async function savingEdit(mode = 'compact') {
  const h = inPlace(mode);
  await h.start('mtg-philips', 'meeting-notes', '# A');
  h.type('# saved');
  h.saving = h.save();
  await tick();
  h.ed = h.state.meetings.editing;
  return h;
}
/** The two ways to close an edit: Cancel, and Edit on another document. */
const CLOSERS = { Cancel: h => Promise.race([h.cancel(), tick()]), 'Another document’s Edit': h => h.ask('mtg-philips', 'short-summary') };

for (const [name, close] of Object.entries(CLOSERS)) {
  test(`${name} asks about text typed back to the opening text while other text is being saved`, async () => {
    const h = await savingEdit();
    h.type('# A');
    const reads = h.reads.length;
    await close(h);
    assert.deepEqual([h.calls.modals.map(m => m.title), h.reads.length], [['Discard your changes?'], reads], name);
    // Kept: the save stores "# saved", and "# A" is the newer, unsaved text.
    h.calls.modals[0].onClose();
    h.stored1(0);
    await h.saving;
    assert.equal(h.state.meetings.editing, h.ed, name);
    assert.deepEqual([h.ed.draft, h.ed.original, editDirty(h.ed), h.ed.sent ?? null], ['# A', '# saved', true, null], name);
    await close(h);
    assert.equal(h.calls.modals.length, 2, `${name}: still asks`);
  });
}

for (const [name, close] of Object.entries(CLOSERS)) {
  test(`${name} right after Save asks, and the text survives a failed save`, async () => {
    const h = await savingEdit();
    await close(h);
    assert.deepEqual([h.calls.modals.map(m => m.title), h.state.meetings.editing], [['Discard your changes?'], h.ed], name);
    h.calls.modals[0].onClose();
    h.saves[0].fail(failure('folder_unwritable'));
    await assert.rejects(h.saving, /folder_unwritable/);
    assert.deepEqual([draftOf(h), editDirty(h.ed)], [['mtg-philips', 'meeting-notes', '# saved'], true], name);
  });
}

test('the text a save sent counts only while it runs, whether it works, conflicts or fails', async () => {
  // Failed: back at its opening text, the edit closes, or is replaced, without asking.
  for (const name of Object.keys(CLOSERS)) {
    const h = await savingEdit();
    assert.equal(h.ed.sent, '# saved');
    h.type('# A');
    h.saves[0].fail(failure('folder_unwritable'));
    await assert.rejects(h.saving, /folder_unwritable/);
    assert.deepEqual([h.ed.sent, editDirty(h.ed)], [null, false], name);
    if (name === 'Cancel') await h.cancel();
    else {
      await h.ask('mtg-philips', 'short-summary');
      assert.equal(h.reads.length, 2, 'reads the other document at once');
      h.reads[1].done({ text: '# B' });
      await tick();
    }
    assert.deepEqual([draftOf(h), h.calls.modals], [name === 'Cancel' ? null : ['mtg-philips', 'short-summary', '# B'], []], name);
  }
  // A conflict, then a save that worked while more was typed.
  const c = await savingEdit();
  c.saves[0].fail(failure('conflict'));
  await tick();
  c.reads.at(-1).done({ text: '# Newer' });
  await c.saving;
  assert.deepEqual([c.ed.conflict?.text, c.ed.sent], ['# Newer', null]);
  const s = await savingEdit();
  s.type('# saved, and more');
  s.stored1(0);
  await s.saving;
  assert.deepEqual([s.ed.original, s.ed.sent], ['# saved', null]);
});

test('Default: Cancel doesn’t ask about text typed back to the opening text during a save', async () => {
  const h = await savingEdit('default');
  h.type('# A');
  await Promise.race([h.cancel(), tick()]);
  assert.deepEqual([h.state.meetings.editing, h.calls.modals], [null, []]);
});

// ---------------------------------------------------------------- Default: edits as they were

/** A Default edit of the Philips notes, opened on "# A". */
async function defaultEdit() {
  const h = inPlace('default');
  await h.start('mtg-philips', 'meeting-notes', '# A');
  h.calls.focus.length = 0;
  h.draws = h.calls.render;
  return h;
}
/** Closed with one draw, without a question or a focus move. */
const closedQuietly = h => assert.deepEqual([h.state.meetings.editing, h.calls.modals, h.calls.render - h.draws, h.calls.focus], [null, [], 1, []]);

test('Default: Cancel closes without asking when the document’s text isn’t cached', async () => {
  const h = await defaultEdit();
  h.type('# A, mine');
  h.record('mtg-philips').revision = 'r-newer';
  assert.equal(h.ctl.data('mtg-philips').docs?.['meeting-notes'], undefined);
  await h.cancel();
  closedQuietly(h);
});

test('Fix 1, item 1: Default’s Cancel asks before "Your earlier edit" goes, also after a Save that worked; Discard closes', async () => {
  for (const after of ['the conflict', 'a Save that worked']) {
    const h = await defaultEdit();
    h.type('# A, mine');
    const saving = h.save();
    await tick();
    h.saves[0].fail(failure('conflict'));
    await tick();
    h.reads.at(-1).done({ text: '# Newer' });
    await saving;
    await h.ctl.handle('doc-edit-rebase', control({ id: 'mtg-philips', doc: 'meeting-notes' }));
    assert.deepEqual([h.state.meetings.editing.draft, h.state.meetings.editing.mine], ['# Newer', '# A, mine']);
    if (after === 'a Save that worked') {
      h.type('# Newer, with mine');
      const again = h.save();
      await tick();
      h.saves[1].done({ saved: true });
      await again;
    }
    const ed = h.state.meetings.editing;
    assert.equal(ed?.mine, '# A, mine', after);
    await h.cancel();
    // The existing question, as for unsaved text: nothing goes until Discard.
    assert.equal(h.state.meetings.editing, ed, `${after}: still open`);
    assert.deepEqual([h.calls.modals.length, h.calls.modals.at(-1)?.title, h.calls.modals.at(-1)?.confirm], [1, 'Discard your changes?', 'Discard'], after);
    await h.calls.modals.at(-1).onConfirm();
    assert.equal(h.state.meetings.editing, null, `${after}: Discard closes`);
  }
});

test('Default: Cancel asks about an unchanged draft when the cached text differs from it', async () => {
  const h = await defaultEdit();
  h.record('mtg-philips').revision = 'r-newer';
  const from = h.reads.length;
  const loading = h.ctl.load();
  await tick();
  for (const r of h.reads.slice(from)) r.done(r.data.part === 'transcript' ? { segments: [] } : { text: '# A, theirs' });
  await loading;
  const ed = h.state.meetings.editing;
  assert.deepEqual([ed.draft, ed.original, h.ctl.data('mtg-philips').docs['meeting-notes'].text], ['# A', '# A', '# A, theirs']);
  await h.cancel();
  assert.deepEqual([h.calls.modals.map(m => m.title), h.state.meetings.editing], [['Discard your changes?'], ed]);
});

test('Compact: Cancel closes an unchanged draft without asking, and asks about a changed one, whatever text is cached', async () => {
  for (const cached of ['# A, theirs', undefined]) {
    for (const changed of [false, true]) {
      const h = inPlace();
      await h.start('mtg-philips', 'meeting-notes', '# A');
      h.record('mtg-philips').revision = 'r-newer';
      if (cached) {
        const from = h.reads.length;
        const loading = h.ctl.load();
        await tick();
        for (const r of h.reads.slice(from)) r.done(r.data.part === 'transcript' ? { segments: [] } : { text: cached });
        await loading;
      }
      assert.equal(h.ctl.data('mtg-philips').docs?.['meeting-notes']?.text, cached);
      if (changed) h.type('# A, mine');
      await h.cancel();
      assert.deepEqual([h.calls.modals.length, !!h.state.meetings.editing], changed ? [1, true] : [0, false], `${cached} ${changed}`);
    }
  }
});

test('Default: Cancel’s question is the same dialog, and Discard closes whatever edit is open and moves no focus', async () => {
  const h = await defaultEdit();
  // Edit on another document, then Cancel with changes; its editor opens behind the dialog.
  const opening = h.click('mtg-philips', 'short-summary');
  await tick();
  h.type('# A, mine');
  await h.cancel();
  const { onConfirm, ...dialog } = h.calls.modals[0];
  assert.deepEqual(dialog, { title: 'Discard your changes?', text: 'Your edit to these notes isn’t saved.', confirm: 'Discard', variant: 'danger', initialFocus: 'cancel' });
  h.reads.at(-1).done({ text: '# B' });
  await opening;
  assert.deepEqual(draftOf(h), ['mtg-philips', 'short-summary', '# B']);
  h.calls.focus.length = 0;
  h.draws = h.calls.render;
  assert.equal(await onConfirm(), undefined);
  assert.deepEqual([h.state.meetings.editing, h.calls.render - h.draws, h.calls.focus], [null, 1, []]);
});

test('Default: Copy my edit copies "Your earlier edit" when there is one; Compact copies the editor’s text', async () => {
  for (const [mode, text] of [['default', '# Earlier'], ['compact', '# A, mine']]) {
    const h = inPlace(mode);
    await h.start('mtg-philips', 'meeting-notes', '# A');
    h.type('# A, mine');
    h.state.meetings.editing.mine = '# Earlier';
    await h.ctl.handle('doc-edit-copy', control());
    assert.deepEqual(h.calls.copied, [text], mode);
  }
});

test('changing to Default while a deleted document is edited keeps the document Notes shows', async () => {
  const h = inPlace('default');
  await h.start('mtg-philips', 'meeting-notes', '# A');
  h.type('# A, mine');
  const { data } = h.record('mtg-philips');
  data.docs = [...data.docs.filter(d => d.id !== 'meeting-notes'), { ...data.docs[0], id: 'extra', name: 'Extra', file: 'extra.md' }];
  h.state.meetings.docView['mtg-philips'] = 'extra';
  h.toView('compact');
  assert.equal(h.state.meetings.pane, 'summary');
  h.toView('default');
  assert.deepEqual([h.state.meetings.pane, h.state.meetings.docView['mtg-philips'], draftOf(h)], ['notes', 'extra', ['mtg-philips', 'meeting-notes', '# A, mine']]);
});

// ---------------------------------------------------------------- Compact: Versions, Side by side and the other document tools

const MENU = '.ws-mtg-strip > .ws-menu > summary';
const DONE = '.ws-mtg-strip [data-action="meeting-compare"]';
const SHORT_KEY = 'mtg-philips:short-summary';
/** Compact's summary of the Philips sync on its Short summary, which has versions 1, 2 and 3 (3 the
 *  current one); reads are answered at once, each with its own name (`at(doc, version)`). */
function toolbox({ mode = 'compact', view = {}, answers = {}, ...rest } = {}) {
  const s = snapshot();
  for (const id of ['mtg-philips', 'mtg-roadmap']) {
    const { data } = s.records.find(r => r.kind === 'meeting' && r.id === id);
    data.docs = structuredClone(s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips').data.docs).slice(0, 2)
      .map(d => (d.id === 'short-summary' ? { ...d, version: 3, rev: 5, versions: [{ version: 1, at: 1 }, { version: 2, at: 2 }] } : d));
    data.docs.push({ ...data.docs[0], id: 'extra', name: 'Extra', template: 'extra-tpl', file: 'notes.extra.md' });
    data.main = 'meeting-notes';
  }
  const h = twoViews({
    mode, s,
    answers: { meeting_read: d => (d.part === 'doc' ? { text: `${d.docId}@${d.version || 'now'}` } : d.part === 'files' ? { files: [] } : { segments: FOLDERS['mtg-philips'].segments }), meeting_text: { text: '' }, ...answers },
    view: { selected: 'mtg-philips', pane: mode === 'compact' ? 'summary' : 'notes', summaryTab: { 'mtg-philips': 'doc:short-summary' }, ...view }, ...rest,
  });
  h.ctl.ensureSelection();
  h.act = (action, dataset = {}, extra = {}) => h.ctl.handle(action, control({ id: 'mtg-philips', ...dataset }, extra));
  h.versions = (doc = 'short-summary') => h.act('meeting-versions', { doc });
  h.version = (n, doc = 'short-summary') => h.act('doc-version', { doc }, { value: String(n) });
  h.side = (doc = 'short-summary') => h.act('meeting-compare', { doc, v: '1' });
  h.pick = (side, value) => h.act('doc-compare-pick', { side }, { value });
  h.esc = (hit = null) => h.ctl.key({ key: 'Escape', preventDefault: () => {}, target: { closest: sel => (hit && sel.split(', ').includes(hit) ? {} : null) } });
  /** The documents read so far, then none. */
  h.read = () => h.calls.query.splice(0).filter(([op, d]) => op === 'meeting_read' && d.part === 'doc').map(([, d]) => `${d.meetingId}:${d.docId}@${d.version || 'now'}`).sort();
  return h;
}

test('Copy and Save a copy use the version shown', async () => {
  const h = toolbox();
  const took = async () => {
    Object.assign(h.calls, { copied: [], saved: [] });
    await h.act('meeting-copy-tab', { key: 'doc:short-summary' });
    await h.act('doc-save', { doc: 'short-summary' });
    return [...h.calls.copied, ...h.calls.saved.flat()];
  };
  const folder = h.record('mtg-philips').data.folder.split('/').pop();
  const { file } = h.record('mtg-philips').data.docs.find(d => d.id === 'short-summary');
  const current = ['short-summary@now', `${folder}-${file}`, 'short-summary@now'];
  const at = n => [`short-summary@${n}`, `${folder}-v${n}-${file}`, `short-summary@${n}`];
  assert.deepEqual(await took(), current);
  await h.versions();
  assert.equal(h.state.meetings.versionsFor, SHORT_KEY);
  assert.equal(h.calls.focus.at(-1), MENU, 'not the select, which would hold back redraws while it has focus');
  assert.deepEqual(await took(), current, 'Versions open on the current one');
  await h.version(1);
  assert.deepEqual(await took(), at(1));
  await h.version(2);
  assert.deepEqual(await took(), at(2));
  // Another document's Copy and Save a copy aren't about this version, nor is another version its.
  await h.act('doc-copy', { doc: 'meeting-notes' });
  assert.equal(h.calls.copied.at(-1), 'meeting-notes@now');
  // "Back to the current one" leaves the row open; Close closes it, on the current one.
  await h.act('doc-version-current', { doc: 'short-summary' });
  assert.deepEqual([h.state.meetings.versionsFor, await took()], [SHORT_KEY, current]);
  await h.version(1);
  h.calls.focus.length = 0;
  const draws = h.calls.render;
  await h.act('meeting-versions-close');
  assert.deepEqual([h.state.meetings.versionsFor, h.state.meetings.version, h.calls.focus, h.calls.render], [null, {}, [MENU], draws + 1]);
  assert.deepEqual(await took(), current);
  // A version that wasn't kept isn't shown, so it isn't taken either.
  h.state.meetings.version = { [SHORT_KEY]: 7 };
  assert.deepEqual(await took(), current);
  assert.deepEqual(h.calls.mutate, [], 'view state only');
});

test('a late Copy or Save a copy takes the version that was shown at the click', async () => {
  const reads = [];
  const h = toolbox({ answers: { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; } } });
  h.state.meetings.version = { [SHORT_KEY]: 1 };
  const taken = [h.act('meeting-copy-tab', { key: 'doc:short-summary' }), h.act('doc-save', { doc: 'short-summary' })];
  await tick();
  await Promise.race([h.version(2), tick()]);
  for (const r of reads) r.done({ text: `${r.data.docId}@${r.data.version || 'now'}` });
  await Promise.all(taken);
  assert.deepEqual([h.calls.copied, h.calls.saved.map(x => x[1])], [['short-summary@1'], ['short-summary@1']]);
  assert.match(h.calls.saved[0][0], /-v1-/);
});

test('in Side by side each column’s Copy and Save a copy take the current version it shows, in Compact', async () => {
  for (const mode of ['compact', 'default']) {
    const h = toolbox({ mode, view: { docView: { 'mtg-philips': 'short-summary' }, version: { [SHORT_KEY]: 1 } } });
    await h.act('meeting-compare', { doc: 'short-summary', v: '1' });
    const version = mode === 'compact' ? 'now' : '1';
    await h.act('doc-copy', { doc: 'short-summary' });
    await h.act('doc-save', { doc: 'short-summary' });
    await h.act('doc-copy', { doc: 'extra' });
    assert.deepEqual([h.calls.copied, h.calls.saved[0][1]], [[`short-summary@${version}`, 'extra@now'], `short-summary@${version}`], `${mode} (Default takes the version chosen, as it always did)`);
    assert.equal(/-v1-/.test(h.calls.saved[0][0]), mode === 'default');
  }
});

test('the other tools act on the document they are shown for, also under More ▾', async () => {
  const h = toolbox({ view: { summaryTab: { 'mtg-philips': 'doc:extra' }, docView: { 'mtg-philips': 'meeting-notes' } } });
  const last = () => h.calls.mutate.at(-1);
  await h.act('doc-main', { doc: 'extra' });
  assert.deepEqual(last(), ['meeting_doc', { meetingId: 'mtg-philips', docId: 'extra', action: 'main' }]);
  await h.act('meeting-make-tab', { template: 'extra-tpl' });
  assert.deepEqual([last()[0], last()[1].templateId], ['meeting_notes', 'extra-tpl']);
  await h.version(1);
  await h.act('doc-use-version', { doc: 'short-summary', version: '1' });
  assert.deepEqual(last(), ['meeting_doc', { meetingId: 'mtg-philips', docId: 'short-summary', action: 'version', version: 1, baseVersion: 3, baseRev: 5 }]);
  assert.deepEqual(h.state.meetings.version, {}, 'then it is the current one');
  // Deleting the document whose Versions are open closes them.
  await h.act('meeting-versions', { doc: 'short-summary' });
  await h.version(2);
  await h.act('doc-delete', { doc: 'extra' });
  await h.calls.modals.at(-1).onConfirm();
  assert.deepEqual([last()[1].docId, h.state.meetings.versionsFor], ['extra', SHORT_KEY], 'another document’s Versions stay');
  await h.act('doc-delete', { doc: 'short-summary' });
  await h.calls.modals.at(-1).onConfirm();
  assert.deepEqual([last()[1].docId, h.state.meetings.versionsFor, h.state.meetings.version], ['short-summary', null, {}]);
});

test('a late "Use this version" doesn’t take the person back from another version, in Compact', async () => {
  for (const mode of ['compact', 'default']) {
    const saved = later();
    const h = toolbox({ mode, answers: { meeting_doc: () => saved.promise } });
    await h.version(1);
    const using = h.act('doc-use-version', { doc: 'short-summary', version: '1' });
    await tick();
    await h.version(2);
    saved.done({ saved: true });
    await using;
    assert.deepEqual(h.state.meetings.version, mode === 'compact' ? { [SHORT_KEY]: 2 } : {}, `${mode} (Default goes to the current one, as it always did)`);
  }
});

test('opening another meeting or document, or starting an edit, closes Versions', async () => {
  const ways = {
    'another meeting in the list': h => h.act('meeting-select', { id: 'mtg-roadmap' }),
    'another meeting from elsewhere': h => h.ctl.open('mtg-roadmap'),
    'a time in another meeting': h => h.act('meeting-goto-line', { id: 'mtg-roadmap', line: '1' }),
    'the meeting hidden': h => h.act('meeting-hide'),
    'a filter without the meeting': h => h.act('meeting-filter', { filter: 'upcoming' }),
    'the meeting gone': h => { h.s.records = h.s.records.filter(r => r.id !== 'mtg-philips'); h.ctl.ensureSelection(); },
    'another document': h => h.act('meeting-summary-tab', { key: 'doc:extra' }),
    'another document, with the keys': h => h.ctl.key({ key: 'ArrowRight', target: { closest: sel => (sel.includes('ws-mtg-tabs') ? {} : null) } }),
    'another document’s Versions': async h => { await h.versions('meeting-notes'); assert.equal(h.state.meetings.versionsFor, 'mtg-philips:meeting-notes'); h.state.meetings.versionsFor = null; },
    'an edit': h => h.act('meeting-edit-tab', { doc: 'short-summary' }),
  };
  for (const [name, way] of Object.entries(ways)) {
    const h = toolbox();
    await h.versions();
    await h.version(1);
    assert.deepEqual([h.state.meetings.versionsFor, h.state.meetings.version], [SHORT_KEY, { [SHORT_KEY]: 1 }], name);
    await way(h);
    assert.deepEqual([h.state.meetings.versionsFor, h.state.meetings.version], [null, {}], name);
  }
  // Not what stays on the document: its own tab, its transcript, the panel, Side by side.
  const stays = {
    'its own tab': h => h.act('meeting-summary-tab', { key: 'doc:short-summary' }),
    'a time': h => h.act('meeting-goto-line', { line: '1' }),
    'the same meeting': async h => { await h.act('meeting-select'); await h.ctl.open('mtg-philips'); },
    'the panel and the narrow tabs': async h => { await h.act('meeting-panel-tab', { tab: 'files' }); await h.act('meeting-panel-close'); h.ctl.resized(700); await h.act('meeting-narrow-tab', { tab: 'items' }); },
    'Side by side': async h => { await h.side(); await h.pick('left', 'extra'); await h.act('meeting-compare', { v: '0' }); },
    'another page': async h => { h.state.route = 'today'; h.ctl.moved(); h.state.route = 'meetings'; h.ctl.ensureSelection(); },
  };
  for (const [name, way] of Object.entries(stays)) {
    const h = toolbox();
    await h.versions();
    await h.version(1);
    await way(h);
    assert.deepEqual([h.state.meetings.versionsFor, h.state.meetings.version, h.state.meetings.summaryTab['mtg-philips']], [SHORT_KEY, { [SHORT_KEY]: 1 }, 'doc:short-summary'], name);
  }
});

test('changing view keeps the version read, closes Versions’ row, and keeps Default’s own choices', async () => {
  const h = toolbox({ view: { docView: { 'mtg-philips': 'short-summary' } } });
  await h.versions();
  await h.version(1);
  h.toView('default');
  assert.deepEqual([h.state.meetings.versionsFor, h.state.meetings.version], [null, { [SHORT_KEY]: 1 }]);
  // In Default a version stays chosen through another document and meeting.
  await h.act('doc-view', { doc: 'extra' });
  await h.act('meeting-select', { id: 'mtg-roadmap' });
  await h.act('meeting-select');
  assert.deepEqual(h.state.meetings.version, { [SHORT_KEY]: 1 });
  h.toView('compact');
  assert.deepEqual(h.state.meetings.version, { [SHORT_KEY]: 1 });
});

test('after an edit ends its document shows the current version, the one that was edited', async () => {
  for (const end of ['cancel', 'save']) {
    // An edit from Default whose document's earlier version was chosen while its text was read.
    const h = inPlace('default');
    Object.assign(h.record('mtg-philips').data.docs[0], { version: 2, versions: [{ version: 1, at: 1 }] });
    const opening = h.click('mtg-philips', 'meeting-notes');
    await tick();
    await h.ctl.handle('doc-version', control({ id: 'mtg-philips', doc: 'meeting-notes' }, { value: '1' }));
    h.reads.at(-1).done({ text: '# A' });
    await opening;
    h.toView('compact');
    assert.deepEqual([draftOf(h), h.state.meetings.version], [['mtg-philips', 'meeting-notes', '# A'], { 'mtg-philips:meeting-notes': 1 }]);
    const ending = h[end]();
    await tick();
    if (end === 'save') h.stored1(0);
    await ending;
    assert.deepEqual([h.state.meetings.editing, h.state.meetings.version], [null, {}], end);
  }
  // An edit that ends late leaves the Versions open in another meeting as they are.
  const h = inPlace();
  for (const id of ['mtg-philips', 'mtg-roadmap']) Object.assign(h.record(id).data.docs[1], { version: 2, versions: [{ version: 1, at: 1 }] });
  await h.start('mtg-philips', 'short-summary', '# B');
  const saving = h.save();
  await tick();
  await h.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
  await h.ctl.handle('meeting-versions', control({ id: 'mtg-roadmap', doc: 'short-summary' }));
  await Promise.race([h.ctl.handle('doc-version', control({ id: 'mtg-roadmap', doc: 'short-summary' }, { value: '1' })), tick()]);
  h.stored1(0);
  await saving;
  assert.deepEqual([h.state.meetings.versionsFor, h.state.meetings.version], ['mtg-roadmap:short-summary', { 'mtg-roadmap:short-summary': 1 }]);
});

test('Side by side starts with the document shown, in the summary, and goes back to it', async () => {
  const h = toolbox({ view: { docView: { 'mtg-philips': 'meeting-notes' } } });
  const tab = () => h.state.meetings.summaryTab['mtg-philips'];
  await h.side();
  assert.deepEqual([h.state.meetings.compare, h.state.meetings.pane, h.state.meetings.docView['mtg-philips'], h.list().collapsed, h.calls.focus.at(-1)], [true, 'summary', 'short-summary', true, DONE]);
  await h.pick('left', 'extra');
  await h.pick('right', 'meeting-notes');
  assert.deepEqual([h.state.meetings.docView['mtg-philips'], h.state.meetings.compareWith['mtg-philips']], ['extra', 'meeting-notes']);
  await h.act('meeting-compare', { v: '0' });
  assert.deepEqual([h.state.meetings.compare, h.state.meetings.pane, tab(), h.list().collapsed], [false, 'summary', 'doc:short-summary', false]);
  assert.deepEqual(h.calls.mutate, [], 'view state only');
  // Default keeps the document and the focus.
  const d = toolbox({ mode: 'default', view: { docView: { 'mtg-philips': 'meeting-notes' } } });
  await d.act('meeting-compare', { doc: 'short-summary', v: '1' });
  await d.act('meeting-compare', { v: '0' });
  assert.deepEqual([d.state.meetings.docView['mtg-philips'], d.calls.focus], ['meeting-notes', []]);
  // A view change during a draw that starts or ends it moves no focus.
  for (const on of ['1', '0']) {
    const c = toolbox();
    if (on === '0') await c.side();
    c.calls.focus.length = 0;
    c.duringDraw = () => c.toView('default');
    await c.act('meeting-compare', { doc: 'short-summary', v: on });
    assert.deepEqual([c.mode(), c.state.meetings.compare, c.calls.focus], ['default', false, []]);
  }
});

/** Every way Compact's Side by side ends: the panel tab it opens for the meeting alone, the
 *  document then shown (by default the one from before it), and what has focus. */
const ENDS = {
  Done: { run: h => h.act('meeting-compare', { v: '0' }), focus: MENU },
  Esc: { run: async h => assert.equal(await h.esc(), true), focus: MENU },
  'a time': { run: h => h.ctl.handle('meeting-goto-line', control({ t: '00:00:05' })), tab: 'transcript' },
  'a task quote': { run: h => h.act('meeting-goto-line', { line: '3' }), tab: 'transcript', focus: '#meeting-line-3' },
  'a time in another meeting': { run: h => h.act('meeting-goto-line', { id: 'mtg-roadmap', line: '3' }), tab: 'transcript', meeting: 'mtg-roadmap' },
  'a link to Transcript': { run: h => h.ctl.open('mtg-philips', 'transcript'), tab: 'transcript' },
  'a link to Files': { run: h => h.ctl.open('mtg-philips', 'files'), tab: 'files' },
  'a link to Action items': { run: h => h.ctl.open('mtg-philips', 'tasks'), tab: 'items', focus: FIRST_ROW },
  'the people popover’s task link': { run: h => h.ctl.handle('meeting-tab', control({ tab: 'tasks' })), tab: 'items' },
  'a link to a document': { run: h => h.ctl.open('mtg-philips', 'notes', null, { docId: 'extra' }), doc: 'extra' },
  'a /notes link': { run: h => h.ctl.open('mtg-philips', 'notes') },
  'a summary tab': { run: h => h.act('meeting-summary-tab', { key: 'doc:extra' }), doc: 'extra' },
  'a link without a part': { run: h => h.ctl.open('mtg-philips') },
  'another meeting': { run: h => h.act('meeting-select', { id: 'mtg-roadmap' }), meeting: 'mtg-roadmap' },
};

test('Side by side ends with Done, Esc, a time or a link to a panel tab or document', async () => {
  for (const [name, { run, tab = null, focus, meeting = 'mtg-philips', doc = meeting === 'mtg-philips' ? 'short-summary' : 'meeting-notes' }] of Object.entries(ENDS)) {
    for (const was of [false, true]) {
      const h = toolbox();
      if (was) h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', true).layout);
      // The transcript is there for a line.
      await h.ctl.load();
      const before = h.docks.get('meetings');
      await h.side();
      assert.deepEqual([h.state.meetings.compare, h.list().collapsed], [true, true], name);
      h.calls.focus.length = 0;
      const steps = h.calls.render + h.calls.routes.length;
      await run(h);
      assert.ok(h.calls.render + h.calls.routes.length > steps, `${name}: the page is drawn`);
      h.ctl.ensureSelection();
      assert.deepEqual([h.state.meetings.compare, h.state.meetings.pane, opened(h), h.state.meetings.selected, docShown(h)], [false, 'summary', tab, meeting, doc], `${name}, list ${was ? 'folded' : 'open'}`);
      assert.deepEqual(h.docks.get('meetings'), before, `${name}: the list ${was ? 'stays folded' : 'is open again'}`);
      if (focus) assert.deepEqual(h.calls.focus, [focus], name);
    }
  }
  // Its document gone, or the meeting: the list is back too.
  for (const gone of [h => { h.record('mtg-philips').data.docs.length = 1; }, h => { h.s.records = h.s.records.filter(r => r.id !== 'mtg-philips'); }]) {
    const h = toolbox();
    await h.side();
    gone(h);
    h.ctl.ensureSelection();
    assert.deepEqual([h.state.meetings.compare, h.list().collapsed], [false, false]);
  }
});

test('Esc in a field, menu or dialog doesn’t end Side by side, nor does a key held with it', async () => {
  const h = toolbox();
  await h.side();
  h.calls.focus.length = 0;
  for (const hit of ['input', 'textarea', 'select', 'dialog', 'details[open]', '[contenteditable]']) assert.equal(await h.esc(hit), false, hit);
  assert.equal(await h.ctl.key({ key: 'Escape', shiftKey: true, target: { closest: () => null } }), false);
  // The row's own menu closes first.
  await h.ctl.contextMenu('mtg-philips', 1, 1);
  assert.equal(await h.esc(), true);
  assert.deepEqual([h.state.meetings.rowMenu, h.state.meetings.compare, h.list().collapsed, h.calls.focus], [null, true, true, []]);
  // Esc isn't Compact's in Default.
  const d = toolbox({ mode: 'default' });
  await d.side();
  assert.deepEqual([await d.esc(), d.state.meetings.compare], [false, true]);
});

test('Default keeps Side by side through times, links and other meetings, as it always did', async () => {
  for (const name of ['a time', 'a task quote', 'a link to Transcript', 'a /notes link', 'a link to a document', 'the people popover’s task link', 'another meeting', 'a link without a part']) {
    const h = toolbox({ mode: 'default' });
    await h.act('meeting-compare', { v: '1' });
    await ENDS[name].run(h);
    h.ctl.ensureSelection();
    assert.deepEqual([h.state.meetings.compare, h.list().collapsed], [true, true], name);
  }
  const one = toolbox({ mode: 'default' });
  await one.act('meeting-compare', { v: '1' });
  one.record('mtg-philips').data.docs.length = 1;
  one.ctl.ensureSelection();
  assert.equal(one.state.meetings.compare, true);
});

test('load reads what is shown', async () => {
  const h = toolbox({ view: { docView: { 'mtg-philips': 'meeting-notes' }, compareWith: { 'mtg-philips': 'extra' } } });
  await h.ctl.load();
  assert.deepEqual(h.read(), ['mtg-philips:short-summary@now'], 'the document shown');
  // Versions open: nothing more until one is chosen.
  await h.versions();
  await h.ctl.load();
  assert.deepEqual(h.read(), []);
  const fresh = () => { h.record('mtg-philips').revision = `r-${Math.random()}`; };
  fresh();
  await h.version(1);
  await h.ctl.load();
  assert.deepEqual(h.read(), ['mtg-philips:short-summary@1'], 'the earlier version, not the current one');
  fresh();
  h.state.meetings.version = { [SHORT_KEY]: 7 };
  await h.ctl.load();
  assert.deepEqual(h.read(), ['mtg-philips:short-summary@now'], 'one that wasn’t kept is the current one');
  // Side by side: its two documents, the current versions.
  await h.version(1);
  fresh();
  h.read();
  await h.side();
  await h.ctl.load();
  assert.deepEqual(h.read(), ['mtg-philips:extra@now', 'mtg-philips:short-summary@now']);
  fresh();
  await h.pick('left', 'meeting-notes');
  await h.ctl.load();
  assert.deepEqual(h.read(), ['mtg-philips:extra@now', 'mtg-philips:meeting-notes@now']);
  // Done: what shows then.
  fresh();
  await h.act('meeting-compare', { v: '0' });
  await h.ctl.load();
  assert.deepEqual(h.read(), ['mtg-philips:short-summary@1']);
  // One document only: that one.
  fresh();
  h.record('mtg-philips').data.docs = h.record('mtg-philips').data.docs.filter(d => d.id === 'short-summary');
  Object.assign(h.state.meetings, { compare: true, version: {} });
  await h.ctl.load();
  assert.deepEqual(h.read(), ['mtg-philips:short-summary@now']);
  // A narrow section's panel tab on screen: no document at all, whatever was chosen.
  const t = toolbox({ view: { version: { [SHORT_KEY]: 1 } } });
  t.ctl.resized(700);
  await t.act('meeting-narrow-tab', { tab: 'transcript' });
  await t.ctl.load();
  assert.deepEqual(t.read(), []);
});

/** Compact's document selects, as app.js finds the one that made a choice. */
const VERSION_SELECT = 'select[data-action="doc-version"][data-id="mtg-philips"][data-doc="short-summary"]';
const PICKER = side => `select[data-action="doc-compare-pick"][data-id="mtg-philips"][data-side="${side}"]`;
/** What a select chooses: what is set up first, the choice, its select, and what it reads. */
const CHOSEN = {
  version: [null, h => h.version(1), VERSION_SELECT, 'short-summary@1'],
  left: [h => h.side(), h => h.pick('left', 'extra'), PICKER('left'), 'extra'],
  right: [h => h.side(), h => h.pick('right', 'extra'), PICKER('right'), 'extra'],
};
/** `toolbox()` with choice `name` made in its select, which has the focus (`on.field`), and its
 *  read held: `readEnds()` answers it. `on` is what app.js would tell `canRender` and
 *  `choiceFree`: the field with focus, an open dialog, a task typed in "+ Add". */
async function choosing(name, { mode = 'compact', ...rest } = {}) {
  const [before, choose, select, key] = CHOSEN[name];
  const on = { field: select, dialog: false, typed: false };
  const reads = [];
  const asked = [];
  const h = toolbox({
    mode, answers: { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; } },
    canRender: () => !on.field && !on.dialog,
    choiceFree: sel => { asked.push(sel); return !on.dialog && !on.typed && (!on.field || on.field === sel); },
    ...rest,
  });
  await before?.(h);
  const draws = h.calls.render;
  const chosen = choose(h);
  await tick();
  assert.equal(h.calls.render, draws + 1, 'the choice shows at once');
  h.readEnds = async () => {
    for (const r of reads.splice(0)) r.done(r.data.part === 'doc' ? { text: '# Read' } : { segments: [] });
    await Promise.race([chosen, tick()]);
    await tick();
    if (mode === 'compact') assert.equal(h.ctl.data('mtg-philips').docs?.[key]?.text, '# Read', 'it is read');
  };
  /** A field, dialog or press just ended: app.js asks for the draw it held back. */
  h.ended = async () => { await h.ctl.drawHeld?.(); await h.ctl.drawHeld?.(); };
  h.drawn = () => h.calls.render - draws - 1;
  return Object.assign(h, { on, reads, asked, select });
}

for (const name of Object.keys(CHOSEN)) {
  test(`what a select chose (${name}) is drawn once it is read while that select has the focus, and no other`, async () => {
    const h = await choosing(name);
    await h.readEnds();
    assert.deepEqual([h.drawn(), h.asked], [1, [h.select]]);
    await h.ended();
    assert.equal(h.drawn(), 1, 'nothing was held');
    // Another document's version select, or the picker of the other side.
    const other = await choosing(name);
    other.on.field = name === 'version' ? VERSION_SELECT.replace('short-summary', 'extra') : PICKER(name === 'left' ? 'right' : 'left');
    await other.readEnds();
    assert.equal(other.drawn(), 0);
  });
}

test('what a select chose waits while another field has the focus or a task is typed in "+ Add", then is drawn once', async () => {
  const h = await choosing('version');
  h.on.field = 'text';
  h.on.typed = true;
  await h.readEnds();
  assert.equal(h.drawn(), 0, 'in the field');
  // Focus left it with the text still there, also to the select that chose.
  for (const field of [null, h.select]) {
    h.on.field = field;
    await h.ended();
    assert.equal(h.drawn(), 0, 'its text is there');
  }
  h.on.typed = false;
  await h.ended();
  assert.equal(h.drawn(), 1, 'done: once');
});

test('what a select chose waits while a dialog is open, then is drawn once', async () => {
  const h = await choosing('version');
  h.on.dialog = true;
  await h.readEnds();
  await h.ended();
  assert.equal(h.drawn(), 0, 'under the dialog');
  // The dialog gives the focus back to the select, which holds back the page's own draw.
  h.on.dialog = false;
  await h.ended();
  assert.equal(h.drawn(), 1);
});

test('a held draw doesn’t happen once the person moved on, nor after another draw showed it', async () => {
  for (const when of ['before the read ends', 'while it is held']) {
    const h = await choosing('version');
    h.on.field = 'text';
    if (when === 'while it is held') await h.readEnds();
    await h.act('meeting-summary-tab', { key: 'doc:extra' });
    const draws = h.drawn();
    h.on.field = null;
    if (when !== 'while it is held') await h.readEnds();
    h.on.field = null;
    const after = h.drawn();
    await h.ended();
    assert.equal(h.drawn(), after, when);
    if (when === 'while it is held') assert.equal(after, draws);
  }
  const back = await choosing('version');
  back.on.field = 'text';
  await back.readEnds();
  for (const route of ['today', 'meetings']) { back.state.route = route; back.ctl.moved(); }
  back.on.field = null;
  await back.ended();
  assert.equal(back.drawn(), 0, 'away and back');
  const shown = await choosing('version');
  shown.on.field = 'text';
  await shown.readEnds();
  shown.ctl.drawn?.();
  shown.on.field = null;
  await shown.ended();
  assert.equal(shown.drawn(), 0, 'another draw showed it');
  // The same one still shows when nothing of that happened.
  const kept = await choosing('version');
  kept.on.field = 'text';
  await kept.readEnds();
  kept.on.field = null;
  await kept.ended();
  assert.equal(kept.drawn(), 1);
});

test('a version chosen again while its first read runs is drawn too, and a free page draws a choice itself', async () => {
  const h = await choosing('version');
  const again = [h.version(2), h.version(1)];
  await tick();
  const draws = h.calls.render;
  await h.readEnds();
  await Promise.race([Promise.all(again), tick()]);
  assert.equal(h.calls.render, draws + 1);
  const free = await choosing('version');
  free.on.field = null;
  await free.readEnds();
  assert.deepEqual([free.drawn(), free.asked], [1, []], 'the page’s own draw');
  const read = toolbox({ canRender: () => false, choiceFree: () => true });
  await read.version(1);
  await read.version('');
  const before = read.calls.render;
  await read.version(1);
  assert.equal(read.calls.render, before + 1, 'read already: drawn once');
});

test('without app.js’s answer (choiceFree) a held choice is never drawn, and Default never asks', async () => {
  const h = toolbox({ canRender: () => false });
  const draws = h.calls.render;
  await h.version(1);
  await h.ctl.drawHeld?.();
  assert.equal(h.calls.render, draws + 1);
  for (const name of Object.keys(CHOSEN)) {
    const d = await choosing(name, { mode: 'default' });
    assert.deepEqual(d.reads, [], `${name}: Default leaves the read to the page, as it always did`);
    await d.readEnds();
    d.on.field = null;
    await d.ended();
    assert.deepEqual([d.drawn(), d.asked], [0, []], name);
  }
});

test('the page is drawn with the layout and the panel ensureSelection leaves, in app.js’s order', async () => {
  // app.js's own lines: its context takes the layouts first, then this part of `render` runs.
  const app = readFileSync(new URL('../workspace/app.js', import.meta.url), 'utf8');
  const from = app.indexOf('  // The hash names the meeting shown, also when the list picked it');
  const to = app.indexOf("  if (state.route === 'automations') automationsUi.follow();", from);
  const taken = app.indexOf('dock: { layouts: Object.fromEntries(Object.keys(DOCKS).map(page => [page, docks.get(page)])), locked },');
  assert.ok(taken > 0 && taken < from && from < to && app.indexOf('meetingSections : meetings)(s, { ...ctx,') > to, 'the order in render()');
  const step = new Function('state', 'meetingsUi', 'docks', 'ctx', 'meetingPanel', app.slice(from, to));
  const gone = {
    'the meeting': h => { h.s.records = h.s.records.filter(r => r.id !== 'mtg-philips'); },
    'all documents but one': h => { h.record('mtg-philips').data.docs.length = 1; },
  };
  for (const [name, change] of Object.entries(gone)) {
    for (const was of [false, true]) {
      const h = toolbox();
      if (was) h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', true).layout);
      await h.side();
      change(h);
      const ctx = { dock: { layouts: { meetings: h.docks.get('meetings'), inbox: 'inbox' }, locked: false } };
      step(h.state, h.ctl, h.docks, ctx, { get: () => ({}) });
      assert.equal(h.state.meetings.compare, false, name);
      assert.equal(paneOf(ctx.dock.layouts.meetings, 'mtg-list').collapsed, was, `${name}: the list is drawn ${was ? 'folded' : 'open'}`);
      assert.deepEqual([ctx.dock.layouts.meetings === h.docks.get('meetings'), ctx.dock.layouts.inbox], [true, 'inbox'], name);
    }
  }
  // Default's layout is the same object before and after, and another page's isn't read.
  const d = toolbox({ mode: 'default' });
  await d.act('meeting-compare', { v: '1' });
  d.s.records = d.s.records.filter(r => r.id !== 'mtg-philips');
  const layout = d.docks.get('meetings');
  const ctx = { dock: { layouts: { meetings: layout } } };
  step(d.state, d.ctl, d.docks, ctx, { get: () => ({}) });
  assert.equal(ctx.dock.layouts.meetings, layout);
  step({ ...d.state, route: 'today' }, null, null, ctx);
  // The panel's saved state is taken after it, never from before, and the meeting it picked has
  // its own panel in this same draw.
  const h = panelled({ saved: { tab: 'files' } });
  await h.time();
  h.s.records = h.s.records.filter(r => r.id !== 'mtg-philips');
  const saved = { w: 300 };
  const drawn = { dock: { layouts: {} }, panelSaved: 'before' };
  const ensureSelection = () => { saved.w = 444; return h.ctl.ensureSelection(); };
  step(h.state, { ensureSelection }, h.docks, drawn, { get: () => ({ ...saved }) });
  assert.deepEqual(drawn.panelSaved, { w: 444 });
  assert.deepEqual([h.state.meetings.panel?.id, h.state.meetings.panel?.show], [h.state.meetings.selected, false]);
});

test('Default: a version, Side by side or its documents aren’t moves, as before: a late Edit still opens', async () => {
  const choices = {
    'choosing a version': h => h.version(1),
    'starting Side by side': h => h.side(),
    'a document on the left': h => h.pick('left', 'extra'),
    'Back to the current one': h => h.act('doc-version-current', { doc: 'short-summary' }),
    'a document chosen': h => h.act('doc-view', { doc: 'extra' }),
    'showing the list in Side by side': async h => { await h.side(); await h.act('meeting-list-toggle'); },
    'Use this version': h => h.act('doc-use-version', { doc: 'short-summary', version: '1' }),
  };
  for (const [name, choose] of Object.entries(choices)) {
    const reads = [];
    const h = toolbox({ mode: 'default', answers: { meeting_read: () => { const r = later(); reads.push(r); return r.promise; } } });
    const opening = h.act('doc-edit', { doc: 'meeting-notes' });
    await tick();
    await choose(h);
    reads[0].done({ text: '# A' });
    await opening;
    assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A'], name);
  }
});

test('an unsaved edit survives every document tool, in its own meeting and in another', async () => {
  for (const id of ['mtg-philips', 'mtg-roadmap']) {
    const h = toolbox();
    await h.act('meeting-edit-tab', { doc: 'meeting-notes' });
    h.ctl.input({ id: 'meeting-doc-editor', value: '# Mine' });
    const ed = h.state.meetings.editing;
    const before = JSON.stringify(ed);
    const act = (action, dataset, extra) => h.ctl.handle(action, control({ id, ...dataset }, extra));
    if (id !== 'mtg-philips') await act('meeting-select', {});
    const doc = 'short-summary';
    for (const [action, dataset, extra] of [
      ['meeting-summary-tab', { key: `doc:${doc}` }],
      ['meeting-versions', { doc }], ['doc-version', { doc }, { value: '1' }], ['doc-copy', { doc }], ['doc-save', { doc }], ['meeting-copy-tab', { key: `doc:${doc}` }],
      ['doc-version-current', { doc }], ['doc-version', { doc }, { value: '1' }], ['doc-use-version', { doc, version: '1' }], ['meeting-versions-close', {}],
      ['meeting-compare', { doc, v: '1' }], ['doc-compare-pick', { side: 'left' }, { value: 'extra' }], ['doc-compare-pick', { side: 'right' }, { value: 'meeting-notes' }], ['meeting-compare', { v: '0' }],
      ['meeting-compare', { doc, v: '1' }], ['meeting-list-toggle', {}],
      ['doc-main', { doc }], ['doc-again', { template: doc }], ['meeting-make-tab', { template: doc }], ['doc-view', { doc }],
    ]) {
      await act(action, dataset, extra);
      assert.equal(h.state.meetings.editing, ed, `${id}, ${action}`);
      assert.equal(JSON.stringify(ed), before, `${id}, ${action}`);
    }
    await act('meeting-compare', { doc, v: '1' });
    await h.esc();
    for (const gone of [doc, 'meeting-notes']) {
      await act('doc-delete', { doc: gone });
      await h.calls.modals.at(-1).onConfirm();
      h.record(id).data.docs = h.record(id).data.docs.filter(d => d.id !== gone);
      h.ctl.ensureSelection();
      assert.deepEqual([h.state.meetings.editing === ed, JSON.stringify(ed)], [true, before], `${id}: ${gone} deleted`);
    }
  }
});

// ---------------------------------------------------------------- the side panel

const SIDE_TAB = '.ws-mtg-side-tabs [role="tab"][aria-selected="true"]';
const NARROW_TAB = '.ws-mtg-narrow-tabs [role="tab"][aria-selected="true"]';
const PANEL_OPEN = '.ws-mtg-panel-open';
/** Compact's Philips sync (with documents) over a panel store that starts with `saved`, and the
 *  Side panel setting `sidePanel`. The Design critique has a transcript but no notes, and the
 *  Sprint review no transcript yet. `saves` are the patches saved since. */
function panelled({ saved = {}, sidePanel, slots = [], plugins = [], ...rest } = {}) {
  const panel = panelStore({ getItem: () => JSON.stringify(saved), setItem: () => {}, removeItem: () => {} });
  const saves = [];
  const { set: panelSet } = panel;
  panel.set = patch => { saves.push(patch); panelSet(patch); };
  const h = toolbox({ panel, summaryInputs: () => ({ slots, plugins }), ...rest });
  if (sidePanel) {
    h.s.settings.meetings.sidePanel = sidePanel;
    h.state.meetings.panel = null;
    h.ctl.ensureSelection();
  }
  /** What the page shows, as the view draws it: the panel (`'closed'`, or its tab), then the
   *  narrow tab. */
  const view = () => {
    const m = meetingItems(h.s, NOW).find(x => x.id === h.state.meetings.selected);
    const p = { s: h.s, v: h.state.meetings, panelSaved: panel.get(), callSlots: slots, plugins };
    return panelView(p, meetingContext({ ...p, reads: () => ({}) }, m));
  };
  h.shows = () => [view().open ? view().tab : 'closed', view().narrowTab];
  h.tabs = () => view().tabs;
  h.go = async id => { await h.act('meeting-select', { id }); h.ctl.ensureSelection(); };
  h.tab = tab => h.ctl.handle('meeting-panel-tab', control({ tab }));
  h.narrowTab = tab => h.ctl.handle('meeting-narrow-tab', control({ tab }));
  h.close = () => h.ctl.handle('meeting-panel-close', control());
  h.reopen = () => h.ctl.handle('meeting-panel-open', control());
  h.time = (dataset = { line: '3' }) => h.act('meeting-goto-line', dataset);
  h.narrow = () => h.ctl.resized(700);
  /** As app.js's `panelFresh`, once another choice of the setting is saved. */
  h.fresh = () => { panel.fresh(); h.state.meetings.panel = null; };
  h.saves = saves;
  h.saved = () => panel.get();
  /** The tab this device has saved, as if picked earlier. */
  h.resave = tab => panelSet({ tab });
  return h;
}

test('a picked tab carries to the next meeting, and one picked before notes doesn’t', async () => {
  const h = panelled();
  assert.deepEqual([h.shows()[0], h.saved()], ['items', {}]);
  await h.tab('files');
  assert.deepEqual([h.shows()[0], h.saves], ['files', [{ tab: 'files' }]]);
  await h.go('mtg-roadmap');
  assert.equal(h.shows()[0], 'files', 'the next meeting with notes');
  // A transcript, no notes: Transcript. What is picked there is for this meeting only.
  await h.go('mtg-critique');
  assert.deepEqual([h.shows()[0], h.saves.length], ['transcript', 1]);
  await h.tab('items');
  assert.deepEqual([h.shows()[0], h.saves.length], ['items', 1]);
  // Nor is it there after another meeting.
  await h.go('mtg-roadmap');
  assert.equal(h.shows()[0], 'files');
  await h.go('mtg-critique');
  assert.equal(h.shows()[0], 'transcript');
  // Before a transcript: Action items, the only one, whatever is saved; picking it saves nothing.
  await h.go('mtg-sprint');
  assert.deepEqual([h.shows()[0], h.tabs()], ['items', ['items']]);
  await h.tab('items');
  await h.tab('files');
  assert.deepEqual([h.shows()[0], h.saves.length], ['items', 1]);
  // A tab picked again by hand is saved again; one that doesn't exist is nothing.
  await h.go('mtg-philips');
  await h.tab('files');
  await h.tab('nope');
  assert.deepEqual([h.shows()[0], h.saves], ['files', [{ tab: 'files' }, { tab: 'files' }]]);
});

test('another meeting has its own panel at once, before the page is drawn', async () => {
  const ways = { 'the list': h => h.act('meeting-select', { id: 'mtg-critique' }), 'a link': h => h.ctl.open('mtg-critique') };
  for (const [name, way] of Object.entries(ways)) {
    const h = panelled({ saved: { tab: 'files' } });
    await h.time();
    await way(h);
    assert.deepEqual(h.state.meetings.panel, { id: 'mtg-critique', tab: 'transcript', show: false }, name);
  }
});

test('Default: a time clicked after Edit drops its answer, and Edit clicked after a time drops that', async () => {
  for (const first of ['edit', 'time']) {
    const reads = [];
    const h = toolbox({ mode: 'default', answers: { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; } } });
    const edit = () => h.act('doc-edit', { doc: 'meeting-notes' });
    const time = () => h.act('meeting-goto-line', { t: '00:00:05' });
    const older = (first === 'edit' ? edit : time)();
    await tick();
    const newer = (first === 'edit' ? time : edit)();
    await tick();
    // The older answer comes first: only the newer click may do anything.
    reads[0].done(first === 'edit' ? { text: '# A' } : { segments: FOLDERS['mtg-philips'].segments });
    await older;
    assert.deepEqual([h.state.meetings.editing, h.state.meetings.focusLine], [null, null], first);
    reads[1].done(first === 'edit' ? { segments: FOLDERS['mtg-philips'].segments } : { text: '# A' });
    await newer;
    assert.ok(first === 'edit' ? Number.isInteger(h.state.meetings.focusLine) : h.state.meetings.editing, first);
  }
});

test('with nothing saved the setting picks the tab and whether the panel is open; a closed panel stays closed in every meeting', async () => {
  for (const [sidePanel, notes, critique, sprint] of [['items', 'items', 'transcript', 'items'], ['transcript', 'transcript', 'transcript', 'items'], ['closed', 'closed', 'closed', 'closed']]) {
    const h = panelled({ sidePanel });
    for (const [id, tab] of [['mtg-philips', notes], ['mtg-critique', critique], ['mtg-sprint', sprint]]) {
      await h.go(id);
      assert.equal(h.shows()[0], tab, `${sidePanel}, ${id}`);
    }
    assert.deepEqual(h.saves, [], 'opening a meeting saves nothing');
  }
  // Closed is Action items once it is opened. What is saved wins over the setting, by field.
  const closed = panelled({ sidePanel: 'closed' });
  await closed.reopen();
  assert.equal(closed.shows()[0], 'items');
  assert.equal(panelled({ sidePanel: 'closed', saved: { tab: 'files' } }).shows()[0], 'closed');
  assert.equal(panelled({ sidePanel: 'closed', saved: { open: true } }).shows()[0], 'items');
  assert.equal(panelled({ sidePanel: 'transcript', saved: { open: true, tab: 'files' } }).shows()[0], 'files');
});

test('plugin minutes count as notes, but only this meeting’s and only in a tab that shows', async () => {
  const { name: call } = callOfMeeting(meetingItems(snapshot(), NOW).find(m => m.id === 'mtg-critique'));
  const slot = { plugin: 'pod', pluginName: 'Pod', call, header: [], menu: [], minutes: ['Said'], lines: ['Said'] };
  const at = async (slots, pinned = true) => {
    const h = panelled({ slots, plugins: [{ id: 'pod', name: 'Pod' }], saved: { tab: 'files' } });
    if (pinned) h.s.settings.meetings.summaryTabs = ['plugin:pod'];
    await h.go('mtg-critique');
    const first = h.shows()[0];
    await h.tab('items');
    return [first, h.saves];
  };
  assert.deepEqual(await at([slot]), ['files', [{ tab: 'items' }]]);
  assert.deepEqual(await at([{ ...slot, call: 'another' }]), ['transcript', []], 'another meeting’s');
  assert.deepEqual(await at([{ ...slot, minutes: [] }]), ['transcript', []], 'no minutes');
  assert.deepEqual(await at([slot], false), ['transcript', []], 'not a tab');
});

test('what arrives while the meeting is open doesn’t change the tab', async () => {
  // Notes.
  const h = panelled({ saved: { tab: 'files' } });
  await h.go('mtg-critique');
  h.record('mtg-critique').data.docs = structuredClone(h.record('mtg-philips').data.docs);
  h.ctl.ensureSelection();
  assert.equal(h.shows()[0], 'transcript');
  await h.tab('items');
  assert.deepEqual(h.saves, [{ tab: 'items' }], 'picked after the notes came');
  // The first transcript, with its notes or not, wide and narrow.
  for (const docs of [false, true]) {
    for (const narrow of [false, true]) {
      const t = panelled({ saved: { tab: 'files' } });
      if (narrow) {
        t.narrow();
        await t.narrowTab('files');
      }
      await t.go('mtg-sprint');
      assert.deepEqual([t.shows(), t.tabs()], [['items', 'summary'], ['items']]);
      const { data } = t.record('mtg-sprint');
      Object.assign(data, { state: docs ? 'ready' : 'downloaded', docs: docs ? structuredClone(t.record('mtg-philips').data.docs) : [] });
      t.ctl.ensureSelection();
      assert.deepEqual([t.shows(), t.tabs()], [['items', 'summary'], ['items', 'transcript', 'files']], `${docs}, ${narrow}`);
    }
  }
});

test('showPanel opens for this meeting only', async () => {
  const h = panelled({ saved: { open: false } });
  h.ctl.showPanel('mtg-philips', 'transcript');
  h.ctl.ensureSelection();
  assert.deepEqual([h.shows()[0], h.saves], ['transcript', []]);
  await h.go('mtg-roadmap');
  assert.equal(h.shows()[0], 'closed');
  await h.go('mtg-philips');
  assert.equal(h.shows()[0], 'closed', 'also back in that meeting');
  // Picking a tab saves the tab alone, × that it is closed, Side panel that it is open.
  h.ctl.showPanel('mtg-philips', 'transcript');
  await h.tab('files');
  assert.deepEqual([h.shows()[0], h.saves], ['files', [{ tab: 'files' }]]);
  await h.close();
  assert.deepEqual([h.shows()[0], h.saves.at(-1)], ['closed', { open: false }]);
  await h.reopen();
  assert.deepEqual([h.shows()[0], h.saves.at(-1), h.saves.length], ['files', { open: true }, 3]);
  await h.go('mtg-roadmap');
  assert.equal(h.shows()[0], 'files');
  // Over an open panel, × still closes it for good, and the tab shown is back in the next meeting.
  h.ctl.showPanel('mtg-roadmap', 'transcript');
  assert.equal(h.shows()[0], 'transcript');
  await h.close();
  assert.equal(h.shows()[0], 'closed');
  await h.reopen();
  await h.go('mtg-philips');
  assert.equal(h.shows()[0], 'files');
  // A tab the meeting doesn't have opens nothing, now or once the transcript comes.
  const t = panelled({ saved: { open: false } });
  await t.go('mtg-sprint');
  t.ctl.showPanel('mtg-sprint', 'transcript');
  assert.equal(t.shows()[0], 'closed');
  t.record('mtg-sprint').data.state = 'downloaded';
  t.ctl.ensureSelection();
  assert.equal(t.shows()[0], 'closed');
  t.ctl.showPanel('mtg-sprint', 'items');
  assert.equal(t.shows()[0], 'items');
  // Before a transcript a narrow section's one column stays on Summary when the transcript comes.
  const n = panelled();
  n.narrow();
  await n.go('mtg-sprint');
  n.ctl.showPanel('mtg-sprint', 'items');
  n.record('mtg-sprint').data.state = 'downloaded';
  n.ctl.ensureSelection();
  assert.equal(n.shows()[1], 'summary');
});

test('a time or a task quote shows Transcript for its meeting only, with its line and focus on it', async () => {
  const h = panelled({ saved: { open: false, tab: 'files' } });
  // Its transcript is read already.
  await h.ctl.load();
  await h.time();
  assert.deepEqual([h.shows()[0], h.state.meetings.focusLine, h.state.meetings.pane, h.saves, h.calls.focus.at(-1)], ['transcript', 3, 'summary', [], '#meeting-line-3']);
  h.ctl.ensureSelection();
  assert.equal(h.shows()[0], 'transcript', 'a redraw keeps it');
  // One in another meeting, then back.
  await h.time({ id: 'mtg-roadmap', line: '1' });
  h.ctl.ensureSelection();
  assert.deepEqual([h.state.meetings.selected, h.shows()[0]], ['mtg-roadmap', 'transcript']);
  await h.go('mtg-philips');
  assert.deepEqual([h.shows()[0], h.saves], ['closed', []]);
  // With nothing found, the transcript alone, and no focus.
  h.calls.focus.length = 0;
  await h.time({ t: 'nope' });
  assert.deepEqual([h.shows()[0], h.state.meetings.focusLine, h.calls.focus], ['transcript', null, []]);
  // An edit stays open beside it.
  await h.act('meeting-edit-tab', { doc: 'short-summary' });
  h.ctl.input({ id: 'meeting-doc-editor', value: '# Mine' });
  await h.close();
  await h.time();
  assert.deepEqual([draftOf(h), h.shows()[0]], [['mtg-philips', 'short-summary', '# Mine'], 'transcript']);
});

test('starting the side panel fresh takes the setting at once, also over a tab opened for one meeting', async () => {
  const h = panelled({ saved: { open: false, tab: 'files', w: 500 } });
  await h.time();
  h.s.settings.meetings.sidePanel = 'items';
  h.fresh();
  h.ctl.ensureSelection();
  assert.deepEqual([h.shows(), h.saved()], [['items', 'summary'], { w: 500 }]);
  h.narrow();
  await h.time();
  assert.deepEqual(h.shows(), ['transcript', 'transcript']);
  h.fresh();
  h.ctl.ensureSelection();
  assert.deepEqual(h.shows(), ['items', 'summary']);
});

test('narrow tabs', async () => {
  const h = panelled({ saved: { open: false } });
  assert.equal(h.ctl.resized(760), false, '760 px is wide');
  assert.deepEqual([h.narrow(), h.shows()], [true, ['closed', 'summary']]);
  assert.equal(h.ctl.resized(650), false);
  const draws = h.calls.render;
  // A tab picked stays for the next meeting; a panel tab is saved by the same rules, Summary never.
  await h.narrowTab('files');
  assert.deepEqual([h.shows()[1], h.saves, h.calls.render - draws, h.calls.focus.at(-1)], ['files', [{ tab: 'files' }], 1, NARROW_TAB]);
  assert.equal(h.ctl.resized(640), false, 'still narrow: the tab stays');
  assert.equal(h.shows()[1], 'files');
  await h.go('mtg-roadmap');
  assert.deepEqual([h.shows()[1], h.state.meetings.panel?.tab], ['files', 'files']);
  await h.narrowTab('summary');
  assert.deepEqual([h.shows()[1], h.saves.length], ['summary', 1]);
  await h.go('mtg-philips');
  assert.equal(h.shows()[1], 'summary');
  await h.narrowTab('transcript');
  assert.deepEqual(h.saves, [{ tab: 'files' }, { tab: 'transcript' }]);
  await h.narrowTab('nope');
  assert.deepEqual([h.shows()[1], h.saves.length], ['transcript', 2]);
  // Before notes it is kept for this session, not saved. Without a transcript, Summary shows.
  await h.go('mtg-critique');
  await h.narrowTab('items');
  assert.deepEqual([h.shows()[1], h.saves.length], ['items', 2]);
  await h.go('mtg-sprint');
  assert.equal(h.shows()[1], 'summary');
  await h.narrowTab('items');
  assert.deepEqual([h.shows()[1], h.saves.length], ['summary', 2]);
  await h.go('mtg-roadmap');
  assert.deepEqual([h.shows()[1], h.state.meetings.panel?.tab], ['items', 'items'], 'it stays');
  // A redraw changes nothing.
  h.ctl.ensureSelection();
  assert.equal(h.shows()[1], 'items');
  // Wide: the saved state, closed. Narrow again: Summary. Neither draws.
  const drawn = h.calls.render;
  assert.deepEqual([h.ctl.resized(900), h.shows()], [true, ['closed', 'summary']]);
  assert.equal(h.ctl.resized(901), false);
  assert.deepEqual([h.narrow(), h.shows()[1], h.calls.render], [true, 'summary', drawn]);
});

test('in a narrow section a time is for its meeting only, and a summary tab, Edit and Esc show Summary', async () => {
  const h = panelled({ saved: { open: false, tab: 'files' } });
  h.narrow();
  for (const before of ['items', 'summary']) {
    await h.narrowTab(before);
    h.saves.length = 0;
    await h.time();
    assert.deepEqual([h.shows()[1], h.saves], ['transcript', []], before);
    await h.go('mtg-roadmap');
    assert.equal(h.shows()[1], before, 'the tab from before the time');
    await h.go('mtg-philips');
    assert.equal(h.shows()[1], before);
  }
  // A time in another meeting: the same.
  await h.narrowTab('items');
  await h.time({ id: 'mtg-roadmap', line: '1' });
  assert.deepEqual([h.state.meetings.selected, h.shows()[1]], ['mtg-roadmap', 'transcript']);
  await h.go('mtg-philips');
  assert.equal(h.shows()[1], 'items');
  // A tab picked after a time takes its place.
  await h.time();
  await h.narrowTab('files');
  assert.equal(h.shows()[1], 'files');
  // Back to Summary, also after a time: what is in the main area now is what was asked for.
  const ways = {
    'a summary tab': x => x.act('meeting-summary-tab', { key: 'doc:extra' }),
    Edit: x => x.act('meeting-edit-tab', { doc: 'extra' }),
    Versions: x => x.versions(),
    Esc: async x => assert.equal(await x.esc(), true),
    Summary: x => x.narrowTab('summary'),
  };
  for (const [name, way] of Object.entries(ways)) {
    for (const from of [x => x.narrowTab('files'), x => x.time()]) {
      const x = panelled();
      x.narrow();
      await from(x);
      x.saves.length = 0;
      await way(x);
      assert.deepEqual([x.shows()[1], x.saves], ['summary', []], name);
      await x.go('mtg-roadmap');
      assert.equal(x.shows()[1], 'summary', `${name}, the next meeting`);
    }
  }
  // Save and Cancel, from any tab.
  for (const end of ['doc-edit-save', 'doc-edit-cancel']) {
    const x = panelled();
    x.narrow();
    await x.act('meeting-edit-tab', { doc: 'extra' });
    await x.narrowTab('transcript');
    assert.equal(x.shows()[1], 'transcript');
    await x.act(end, { doc: 'extra' });
    assert.deepEqual([x.state.meetings.editing, x.shows()[1], x.calls.focus.at(-1)], [null, 'summary', EDIT], end);
  }
});

test('Esc shows Summary in a narrow section only, and not from a field, menu or dialog', async () => {
  const h = panelled();
  h.narrow();
  await h.narrowTab('files');
  h.calls.focus.length = 0;
  for (const hit of ['input', 'textarea', 'select', 'dialog', 'details[open]', '[contenteditable]']) assert.equal(await h.esc(hit), false, hit);
  assert.equal(await h.ctl.key({ key: 'Escape', shiftKey: true, target: { closest: () => null } }), false);
  await h.ctl.contextMenu('mtg-philips', 1, 1);
  assert.equal(await h.esc(), true, 'the row’s menu closes first');
  assert.deepEqual([h.shows()[1], h.calls.focus], ['files', []]);
  assert.equal(await h.esc(), true);
  assert.deepEqual([h.shows()[1], h.calls.focus], ['summary', [NARROW_TAB]]);
  assert.equal(await h.esc(), false, 'nothing to go back from');
  // Wide, the panel stays.
  const w = panelled();
  await w.tab('files');
  const draws = w.calls.render;
  assert.deepEqual([await w.esc(), w.shows()[0], w.calls.render], [false, 'files', draws]);
  // Before a transcript there is nothing to go back from, whatever tab was picked before.
  const t = panelled();
  t.narrow();
  await t.narrowTab('files');
  await t.go('mtg-sprint');
  assert.equal(await t.esc(), false);
});

test('load reads the panel only when it shows', async () => {
  /** The parts read for the meeting shown, afresh. */
  const parts = async (h, id = h.state.meetings.selected) => {
    h.record(id).revision = `r-${Math.random()}`;
    h.ctl.forgetGlossary();
    h.calls.query.length = 0;
    await h.ctl.load();
    return h.calls.query.map(([op, d]) => (op === 'meeting_text' ? 'glossary' : d.part === 'doc' ? d.docId : d.part)).sort().join();
  };
  const wide = panelled({ saved: { open: false, tab: 'files' } });
  assert.equal(await parts(wide), 'short-summary,transcript', 'closed: the document, and the transcript the summary uses');
  await wide.reopen();
  assert.equal(await parts(wide), 'files,short-summary,transcript');
  await wide.tab('items');
  assert.equal(await parts(wide), 'short-summary,transcript');
  await wide.tab('transcript');
  assert.equal(await parts(wide), 'glossary,short-summary,transcript');
  await wide.close();
  assert.equal(await parts(wide), 'short-summary,transcript');
  await wide.time();
  assert.equal(await parts(wide), 'glossary,short-summary,transcript', 'opened for this meeting');
  // Side by side hides it.
  await wide.tab('files');
  await wide.side();
  assert.equal(await parts(wide), 'meeting-notes,short-summary,transcript');
  await wide.act('meeting-compare', { v: '0' });
  assert.equal(await parts(wide), 'files,short-summary,transcript');
  // Narrow: what its one tab shows, with the saved panel open or closed.
  for (const open of [true, false]) {
    const h = panelled({ saved: { open, tab: 'files' } });
    h.narrow();
    assert.equal(await parts(h), 'short-summary,transcript', 'Summary');
    for (const [tab, read] of [['items', 'transcript'], ['transcript', 'glossary,transcript'], ['files', 'files,transcript']]) {
      await h.narrowTab(tab);
      assert.equal(await parts(h), read, `${tab}, ${open}`);
    }
    await h.side();
    assert.equal(await parts(h), 'meeting-notes,short-summary,transcript', 'Side by side from Files');
  }
  // Before a transcript: nothing, whatever was picked.
  const t = panelled({ saved: { tab: 'files' } });
  t.record('mtg-sprint').data.folder = '/m/sprint';
  await t.go('mtg-sprint');
  assert.equal(await parts(t, 'mtg-sprint'), '');
});

test('focus', async () => {
  const h = panelled();
  const focused = () => h.calls.focus.splice(0);
  focused();
  await h.close();
  assert.deepEqual(focused(), [PANEL_OPEN]);
  await h.reopen();
  assert.deepEqual(focused(), [SIDE_TAB]);
  await h.tab('files');
  assert.deepEqual(focused(), [SIDE_TAB]);
  // A person's tasks in the people popover: Action items, for this meeting only.
  const people = () => h.ctl.handle('meeting-tab', control({ tab: 'tasks' }));
  await h.close();
  h.saves.length = 0;
  focused();
  await people();
  assert.deepEqual([h.shows()[0], h.saves, focused(), h.calls.focusOpts], ['items', [], [FIRST_ROW], { scroll: true }]);
  await h.go('mtg-roadmap');
  assert.deepEqual([h.shows()[0], focused()], ['closed', []], 'a meeting opening moves no focus');
  h.narrow();
  await h.go('mtg-philips');
  await people();
  assert.deepEqual(h.shows(), ['items', 'items']);
  await h.go('mtg-roadmap');
  assert.equal(h.shows()[1], 'summary');
  assert.equal(h.state.meetings.pane, 'summary');
});

test('←/→ move along the panel’s tabs and the narrow ones, as a pick does', async () => {
  const on = (list, tab) => ({ closest: sel => (sel.includes(list) ? { dataset: { tab } } : null) });
  const h = panelled();
  const side = (key, tab, more = {}) => h.ctl.key({ key, target: on('ws-mtg-side-tabs', tab), ...more });
  assert.equal(await side('ArrowRight', 'items'), true);
  assert.deepEqual([h.shows()[0], h.saves, h.calls.focus.at(-1)], ['transcript', [{ tab: 'transcript' }], SIDE_TAB]);
  assert.equal(await side('ArrowLeft', 'items'), true);
  assert.equal(h.shows()[0], 'files', 'around the end');
  assert.equal(await side('ArrowRight', 'files', { metaKey: true }), false);
  assert.equal(h.state.meetings.summaryTab['mtg-philips'], 'doc:short-summary', 'the summary tabs stay');
  h.narrow();
  const narrow = (key, tab) => h.ctl.key({ key, target: on('ws-mtg-narrow-tabs', tab) });
  assert.equal(await narrow('ArrowRight', 'summary'), true);
  assert.deepEqual([h.shows()[1], h.calls.focus.at(-1)], ['items', NARROW_TAB]);
  await narrow('ArrowLeft', 'items');
  await narrow('ArrowLeft', 'summary');
  assert.equal(h.shows()[1], 'files');
  // One tab only: nothing to move to.
  await h.go('mtg-sprint');
  assert.equal(await side('ArrowRight', 'items'), false);
});

test('Side by side hides the panel without changing it, and Done brings it back as it was', async () => {
  const states = {
    'open on a saved tab': [{ open: true, tab: 'files' }, null],
    closed: [{ open: false }, null],
    'opened by a time': [{ open: false, tab: 'files' }, h => h.time()],
    'a narrow tab': [{}, async h => { h.narrow(); await h.narrowTab('files'); }],
  };
  for (const [name, [saved, before]] of Object.entries(states)) {
    for (const was of [false, true]) {
      const h = panelled({ saved });
      if (was) h.byHand((l, def) => setCollapsed(l, def, 'mtg-list', true).layout);
      await before?.(h);
      h.saves.length = 0;
      const held = () => JSON.stringify([h.state.meetings.panel, h.state.meetings.narrow, h.saved(), h.shows(), h.list().collapsed]);
      const was0 = held();
      await h.side();
      h.ctl.ensureSelection();
      await h.act('meeting-compare', { v: '0' });
      h.ctl.ensureSelection();
      assert.equal(held(), was0, `${name}, list ${was ? 'folded' : 'open'}`);
      assert.deepEqual(h.saves, [], name);
    }
  }
});

/** A field of the side panel, as an `input` event brings it. */
const inPanel = (field = {}) => ({ dataset: {}, ...field, closest: sel => (sel === '.ws-mtg-side' ? {} : null) });
/** "+ Add" of meeting `id` as the page has it, with what is typed in it. */
const addForm = (text = 'Call Sam', owner = '', id = 'mtg-philips') => ({
  dataset: { form: 'meeting-task', id }, attrs: {}, setAttribute(name, value) { this.attrs[name] = value; },
  elements: { text: { value: text, readOnly: false }, owner: { value: owner } },
});
/** The page's one field in use, as app.js sees it: `put(sel, where, shown)` is the person going to
 *  the field `sel` of the `panel` or the `main` area, and a draw that no longer shows it (`shown`)
 *  takes it away, so nothing is in use after that draw. `use` is what `panelled` takes. */
function pageFocus() {
  const on = { field: null };
  return {
    put: (sel, where, shown = () => true) => { on.field = { sel, where, shown }; },
    get field() { return on.field?.sel ?? null; },
    use: {
      canRender: besides => !on.field || on.field.sel === besides,
      panelInUse: () => on.field?.where === 'panel',
      onRender: () => { if (on.field && !on.field.shown()) on.field = null; },
    },
  };
}

/** Whether a late Edit answer (its document read) and a late time (its transcript read) still do
 *  what was asked after `choose`, in a wide section and in a narrow one: the moves each choice is.
 *  Both areas share one column when narrow, so every choice there is a move of both. */
const MOVES = {
  // Wide: the panel's own choices aren't the main area's, and the reverse.
  'a panel tab': { wide: { edit: true, time: false }, choose: h => h.tab('files') },
  'closing the panel': { wide: { edit: true, time: false }, choose: h => h.close() },
  'reopening the panel': { wide: { edit: true, time: false }, before: h => h.close(), choose: h => h.reopen() },
  'a panel tab with the keys': { wide: { edit: true, time: false }, choose: h => h.ctl.key({ key: 'ArrowRight', target: { closest: sel => (sel.includes('ws-mtg-side-tabs') ? { dataset: { tab: 'items' } } : null) } }) },
  'a person’s tasks': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: h => h.ctl.handle('meeting-tab', control({ tab: 'tasks' })) },
  'a numbered line': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: h => h.time({ line: '3' }) },
  'a summary tab': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, choose: h => h.act('meeting-summary-tab', { key: 'doc:extra' }) },
  'opening Versions': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, choose: h => h.versions() },
  'closing Versions': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, before: h => h.versions(), choose: h => h.act('meeting-versions-close') },
  'choosing a version': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, before: h => h.versions(), choose: h => h.version(1) },
  'the current version in the select': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, before: h => h.versions(), choose: h => h.version('') },
  'Back to the current one': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, before: h => h.version(1), choose: h => h.act('doc-version-current', { doc: 'short-summary' }) },
  'Use this version': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, before: h => h.version(1), choose: h => h.act('doc-use-version', { doc: 'short-summary', version: '1' }) },
  'another Edit': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, choose: h => h.act('meeting-edit-tab', { doc: 'extra' }) },
  // Side by side takes both areas' place, and its end brings both back.
  'starting Side by side': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, choose: h => h.side() },
  Done: { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.act('meeting-compare', { v: '0' }) },
  'Esc in Side by side': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.esc() },
  'showing the list in Side by side': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.act('meeting-list-toggle') },
  'a document on the left': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.pick('left', 'extra') },
  'a document on the right': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.pick('right', 'extra') },
  'a summary tab in Side by side': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.act('meeting-summary-tab', { key: 'doc:extra' }) },
  'a person’s tasks in Side by side': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.ctl.handle('meeting-tab', control({ tab: 'tasks' })) },
  'a link to the summary in Side by side': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.ctl.open('mtg-philips', 'summary') },
  'another meeting': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, choose: h => h.go('mtg-roadmap') },
  'another meeting and back': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, choose: async h => { await h.go('mtg-roadmap'); await h.go('mtg-philips'); } },
  'another page and back': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.state.route = 'today'; h.ctl.moved(); h.state.route = 'meetings'; h.ctl.moved(); } },
  // A link in the meeting shown is a move of the part it changes; another meeting's is one of both.
  'a link to Files': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: h => h.ctl.open('mtg-philips', 'files') },
  'a link to Transcript': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: h => h.ctl.open('mtg-philips', 'transcript') },
  'a /tasks link': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: h => h.ctl.open('mtg-philips', 'tasks') },
  'a task quote': { wide: { edit: true }, narrow: { edit: false }, choose: h => h.ctl.openMeeting('mtg-philips', 'transcript', 3) },
  'a link to the summary': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, choose: h => h.ctl.open('mtg-philips', 'summary') },
  'a link without a part': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, choose: h => h.act('meeting-open') },
  'a document link': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, choose: h => h.ctl.open('mtg-philips', 'notes', null, { docId: 'extra' }) },
  'a /notes link': { wide: { edit: false, time: true }, narrow: { edit: false, time: false }, choose: h => h.ctl.open('mtg-philips', 'notes') },
  'a document link an open edit stops': {
    wide: { edit: false, time: true }, narrow: { edit: false, time: false },
    before: async h => { h.state.meetings.editing = { meetingId: 'mtg-philips', docId: 'short-summary', name: 'Short summary', version: 3, rev: 5, draft: '# B', original: '# B', conflict: null, mine: null }; },
    choose: async h => {
      await h.ctl.open('mtg-philips', 'notes', null, { docId: 'extra' });
      assert.equal(h.calls.toasts.at(-1)?.message, 'Save or cancel your edit first.');
    },
  },
  'a link to Files in Side by side': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, before: h => h.side(), choose: h => h.ctl.open('mtg-philips', 'files') },
  'a link to another meeting’s Files': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, choose: h => h.ctl.open('mtg-roadmap', 'files') },
  'a link from another page': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.state.route = 'today'; h.ctl.moved(); await h.ctl.open('mtg-philips', 'files'); } },
  'another view and back': { wide: { edit: false, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.toView('default'); h.toView('compact'); } },
  Reset: { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.ctl.panelLayout?.().reset(); h.ctl.ensureSelection(); } },
  'the Undo of a Reset': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.ctl.panelLayout?.().restore({ tab: 'files' }); h.ctl.ensureSelection(); } },
  // Narrow only.
  'a narrow tab': { narrow: { edit: false, time: false }, choose: h => h.narrowTab('files') },
  'the narrow Summary tab': { narrow: { edit: false, time: false }, choose: h => h.narrowTab('summary') },
  'Esc to Summary': { narrow: { edit: false, time: false }, before: h => h.narrowTab('files'), choose: h => h.esc() },
  // Not a choice of what shows: both answers are still wanted.
  'nothing chosen': { wide: { edit: true, time: true }, narrow: { edit: true, time: true }, choose: async () => {} },
  'another width': { wide: { edit: true, time: true }, narrow: { edit: true, time: true }, choose: async h => { h.ctl.resized(900); h.ctl.resized(700); h.ctl.resized(900); } },
  'resizing the panel': { wide: { edit: true, time: true }, narrow: { edit: true, time: true }, choose: async h => { h.ctl.dividerUsed?.(); } },
  'a redraw': { wide: { edit: true, time: true }, narrow: { edit: true, time: true }, choose: async h => { h.ctl.ensureSelection(); } },
  // Using the panel's "+ Add" and its fields is a move of the panel; a tick isn't.
  'opening "+ Add"': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: h => h.act('meeting-item-add-open') },
  'closing "+ Add"': { wide: { edit: true, time: true }, narrow: { edit: true, time: true }, before: h => h.act('meeting-item-add-open'), choose: h => h.act('meeting-item-add-open') },
  'typing in "+ Add"': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.ctl.input(inPanel({ name: 'text', form: addForm() })); } },
  'another owner in "+ Add"': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.ctl.input(inPanel({ name: 'owner', type: 'select-one', form: addForm() })); } },
  'typing in the transcript search': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.ctl.input(inPanel({ id: 'meeting-transcript-search' })); } },
  'another owner in an open row': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.ctl.input(inPanel({ type: 'select-one', dataset: { action: 'task-owner' } })); } },
  'a date in an open row': { wide: { edit: true, time: false }, narrow: { edit: false, time: false }, choose: async h => { h.ctl.input(inPanel({ type: 'date', dataset: { commit: 'task-due' } })); } },
  'a tick in the panel': { wide: { edit: true, time: true }, narrow: { edit: true, time: true }, choose: async h => { const el = inPanel({ type: 'checkbox' }); h.ctl.panelUsed(el); h.ctl.input(el); } },
  'typing in the list’s search': { wide: { edit: true, time: true }, narrow: { edit: true, time: true }, choose: async h => { h.ctl.input({ id: 'meetings-search', closest: () => null }); } },
};
for (const [name, { before, choose, ...sizes }] of Object.entries(MOVES)) {
  for (const [size, kept] of Object.entries(sizes)) {
    for (const [late, lands] of Object.entries(kept)) {
      test(`${name}, ${size}: a late ${late === 'edit' ? 'Edit answer' : 'time'} ${lands ? 'still lands' : 'is dropped'}`, async () => {
        const reads = [];
        const h = panelled({ answers: { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; } } });
        if (size === 'narrow') h.narrow();
        // Not waited for further: what a choice reads is never answered here.
        await Promise.race([before?.(h), tick()]);
        const from = reads.length;
        const asked = late === 'edit' ? h.act('meeting-edit-tab', { doc: 'meeting-notes' }) : h.time({ t: '00:00:05' });
        await tick();
        const mine = r => (late === 'edit' ? r.data.docId === 'meeting-notes' && !r.data.version : r.data.part === 'transcript');
        const read = reads.slice(from).find(mine) || reads.find(mine);
        assert.ok(read, 'its read is under way');
        await Promise.race([choose(h), tick()]);
        const held = () => JSON.stringify([h.state.meetings, h.shows(), h.saved()]);
        const [was, saves, draws] = [held(), h.saves.length, h.calls.render];
        h.calls.focus.length = 0;
        read.done(late === 'edit' ? { text: '# A' } : { segments: FOLDERS['mtg-philips'].segments });
        await Promise.race([asked, tick().then(tick)]);
        if (!lands) {
          assert.equal(held(), was, 'nothing changes');
          // But a numbered line chosen meanwhile waits for the same transcript: it is drawn, with the focus.
          const own = late === 'time' && name === 'a numbered line' ? [1, ['#meeting-line-3']] : [0, []];
          assert.deepEqual([h.calls.render - draws, h.calls.focus], own, 'nothing else is drawn and takes the focus');
        } else if (late === 'edit') {
          assert.deepEqual([draftOf(h), h.shows()[1], h.calls.focus], [['mtg-philips', 'meeting-notes', '# A'], 'summary', [EDITOR]]);
        } else {
          assert.deepEqual([h.shows(), Number.isInteger(h.state.meetings.focusLine)], [['transcript', size === 'narrow' && name !== 'another width' ? 'transcript' : 'summary'], true]);
        }
        assert.equal(h.saves.length, saves, 'a late answer saves nothing');
      });
    }
  }
}

test('a late time for another meeting is dropped by any choice, as it would take the person away from both areas', async () => {
  for (const [name, choose] of Object.entries({ 'a panel tab': h => h.tab('files'), 'a summary tab': h => h.act('meeting-summary-tab', { key: 'doc:extra' }), nothing: async () => {} })) {
    const reads = [];
    const h = panelled({ answers: { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; } } });
    const asked = h.time({ id: 'mtg-roadmap', t: '00:00:05' });
    await tick();
    await choose(h);
    reads.find(r => r.data.part === 'transcript' && r.data.meetingId === 'mtg-roadmap').done({ segments: FOLDERS['mtg-philips'].segments });
    await asked;
    assert.equal(h.state.meetings.selected, name === 'nothing' ? 'mtg-roadmap' : 'mtg-philips', name);
  }
});

/** Compact with the reads and saves of its meeting held: `ask(late)` clicks Edit, a time or Save
 *  (of an edit opened before), and `land()` answers everything asked since. */
async function lateAnswers(late, options = {}) {
  const pending = [];
  const wait = data => { const r = later(); pending.push({ ...r, data }); return r.promise; };
  const focused = pageFocus();
  const h = panelled({ answers: { meeting_read: wait, meeting_doc: wait }, ...focused.use, ...options });
  const answer = () => pending.splice(0).forEach(r => r.done(r.data.part === 'transcript' ? { segments: FOLDERS['mtg-philips'].segments } : { text: '# A' }));
  if (late === 'save') {
    const opening = h.act('meeting-edit-tab', { doc: 'extra' });
    await tick();
    answer();
    await opening;
  }
  let asked;
  h.ask = async (dataset = {}) => {
    asked = late === 'edit' ? h.act('meeting-edit-tab', { doc: 'meeting-notes', ...dataset }) : late === 'time' ? h.time({ t: '00:00:05', ...dataset }) : h.act('doc-edit-save', { doc: 'extra' });
    await tick();
    h.calls.focus.length = 0;
  };
  h.land = async () => { answer(); await asked; };
  h.answerAll = async () => { answer(); await tick(); };
  h.focused = focused;
  return h;
}

test('a late Edit, time or save takes no focus from a field in use, also one its own draw takes away', async () => {
  for (const late of ['edit', 'time', 'save']) {
    for (const narrow of [false, true]) {
      for (const field of [null, 'kept', 'taken away']) {
        const name = `${late}, ${narrow ? 'narrow' : 'wide'}, ${field}`;
        const h = await lateAnswers(late);
        if (narrow) h.narrow();
        await h.ask();
        // Of the main area (Versions' select, say), and only focused: nothing was chosen.
        if (field) h.focused.put('select', 'main', () => field === 'kept');
        await h.land();
        assert.equal(h.calls.focus.length, field ? 0 : 1, name);
        if (late === 'edit') assert.deepEqual(draftOf(h), ['mtg-philips', 'meeting-notes', '# A'], `${name}: it opens all the same`);
        if (late === 'time') assert.equal(h.shows()[narrow ? 1 : 0], 'transcript', `${name}: it shows all the same`);
        if (late === 'save') assert.equal(h.state.meetings.editing, null, `${name}: it closes all the same`);
      }
    }
  }
  // A save that closes the editor still in use: the focus goes on to Edit, as without a field.
  const ed = await lateAnswers('save');
  await ed.ask();
  ed.focused.put(EDITOR, 'main', () => !!ed.state.meetings.editing);
  await ed.land();
  assert.deepEqual(ed.calls.focus, ['.ws-mtg-strip [data-action="meeting-edit-tab"]']);
  // After a save, a panel tab picked meanwhile keeps the focus.
  const saves = [];
  const h = panelled({ answers: { meeting_doc: () => { const r = later(); saves.push(r); return r.promise; } } });
  await h.act('meeting-edit-tab', { doc: 'extra' });
  const saving = h.act('doc-edit-save', { doc: 'extra' });
  await tick();
  await h.tab('files');
  h.calls.focus.length = 0;
  saves[0].done({});
  await saving;
  assert.deepEqual([h.state.meetings.editing, h.calls.focus, h.shows()[0]], [null, [], 'files']);
});

test('a late time leaves a panel field in use alone, and nothing is drawn: "+ Add" open already, a row’s date, the search', async () => {
  for (const [name, tab] of Object.entries({ '"+ Add" text, open before the time': 'items', 'a date not committed yet': 'items', 'the transcript search': 'transcript' })) {
    for (const narrow of [false, true]) {
      for (const id of ['mtg-philips', 'mtg-roadmap']) {
        const what = `${name}, ${narrow ? 'narrow' : 'wide'}, ${id}`;
        const h = await lateAnswers('time');
        if (tab === 'items') await h.act('meeting-item-add-open');
        if (narrow) {
          h.narrow();
          await h.narrowTab(tab);
        } else await h.tab(tab);
        await h.ask({ id });
        // Focused only: nothing typed yet, so it isn't a move.
        h.focused.put('field', 'panel', () => h.state.meetings.selected === 'mtg-philips' && h.shows()[narrow ? 1 : 0] === tab && !Number.isInteger(h.state.meetings.focusLine));
        const held = () => JSON.stringify([h.state.meetings, h.shows(), h.saves]);
        const [was, draws] = [held(), h.calls.render];
        await h.land();
        assert.equal(held(), was, `${what}: nothing changes`);
        assert.deepEqual([h.calls.render, h.calls.focus, h.focused.field], [draws, [], 'field'], `${what}: nothing is drawn, and the field stays in use`);
      }
    }
  }
});

test('a time whose transcript is read already happens at once, also from a panel field', async () => {
  for (const dataset of [{ line: '3' }, { t: '00:00:05' }]) {
    for (const narrow of [false, true]) {
      const focused = pageFocus();
      const h = panelled(focused.use);
      await h.ctl.load();
      if (narrow) {
        h.narrow();
        await h.narrowTab('items');
      }
      await h.act('meeting-item-add-open');
      h.ctl.input(inPanel({ name: 'text', form: addForm() }));
      focused.put('text', 'panel', () => h.shows()[narrow ? 1 : 0] === 'items');
      h.calls.focus.length = 0;
      await h.time(dataset);
      const line = h.state.meetings.focusLine;
      assert.deepEqual([h.shows()[narrow ? 1 : 0], Number.isInteger(line), h.calls.focus], ['transcript', true, [`#meeting-line-${line}`]], JSON.stringify([dataset, narrow]));
      assert.equal(h.state.meetings.addDraft.text, 'Call Sam', 'what was typed is kept');
    }
  }
});

test('Default: opening "+ Add", typing and a field in use are no moves, as before: a late Edit and a late time land', async () => {
  const ways = {
    'opening "+ Add"': h => h.act('meeting-item-add-open'),
    'typing a task': async h => { h.ctl.input(inPanel({ name: 'text', form: addForm() })); },
    'typing in the transcript search': async h => { h.ctl.input(inPanel({ id: 'meeting-transcript-search' })); },
    'a field in use': async h => { h.used = true; },
  };
  for (const [name, way] of Object.entries(ways)) {
    for (const late of ['edit', 'time']) {
      const reads = [];
      const h = toolbox({ mode: 'default', canRender: () => !h.used, panelInUse: () => !!h.used, answers: { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; } } });
      const asked = late === 'edit' ? h.act('doc-edit', { doc: 'meeting-notes' }) : h.act('meeting-goto-line', { t: '00:00:05' });
      await tick();
      await way(h);
      h.calls.focus.length = 0;
      reads.forEach(r => r.done(r.data.part === 'transcript' ? { segments: FOLDERS['mtg-philips'].segments } : { text: '# A' }));
      await asked;
      assert.ok(late === 'edit' ? draftOf(h) : Number.isInteger(h.state.meetings.focusLine), `${name}, ${late}`);
      assert.deepEqual(h.calls.focus, late === 'edit' ? [EDITOR] : [], `${name}, ${late}`);
    }
  }
});

test('a version still being read is drawn after a panel tab is picked', async () => {
  const on = { field: VERSION_SELECT };
  const reads = [];
  const h = panelled({
    answers: { meeting_read: data => { const r = later(); reads.push({ ...r, data }); return r.promise; } },
    canRender: () => !on.field, choiceFree: sel => !on.field || on.field === sel,
  });
  const chosen = h.version(1);
  await tick();
  await h.tab('transcript');
  on.field = '#meeting-transcript-search';
  const draws = h.calls.render;
  reads.splice(0).forEach(r => r.done(r.data.part === 'doc' ? { text: '# Read' } : { segments: [] }));
  await Promise.race([chosen, tick().then(tick)]);
  assert.equal(h.calls.render, draws, 'not over the search');
  on.field = null;
  await h.ctl.drawHeld();
  assert.equal(h.calls.render, draws + 1, 'once it is left');
});

test('an unsaved "+ Add" task survives the panel’s tabs, ×, Side panel, the narrow tabs, Side by side and a failed save', async () => {
  const draft = (h, text = 'Call Sam', owner = 'sam@invented.example') => {
    const fields = { form: { dataset: { form: 'meeting-task', id: h.state.meetings.selected }, elements: { text: { value: text }, owner: { value: owner } } } };
    return h.ctl.input({ name: 'text', ...fields });
  };
  const DRAFT = { id: 'mtg-philips', text: 'Call Sam', owner: 'sam@invented.example' };
  const h = panelled();
  await h.act('meeting-item-add-open');
  assert.equal(draft(h), true);
  const ways = {
    'a tab and back': async () => { await h.tab('transcript'); await h.tab('items'); },
    '× and Side panel': async () => { await h.close(); await h.reopen(); },
    'a time': async () => { await h.time(); await h.tab('items'); },
    'Side by side': async () => { await h.side(); await h.act('meeting-compare', { v: '0' }); },
    'narrow and its tabs': async () => { h.narrow(); await h.narrowTab('items'); await h.narrowTab('summary'); await h.esc(); h.ctl.resized(900); },
    'an edit': async () => { await h.act('meeting-edit-tab', { doc: 'extra' }); await h.act('doc-edit-cancel', { doc: 'extra' }); },
    'a redraw': async () => { h.ctl.ensureSelection(); await h.ctl.load(); },
    '"+ Add" closed and opened': async () => { await h.act('meeting-item-add-open'); await h.act('meeting-item-add-open'); },
    Default: async () => { h.toView('default'); h.toView('compact'); },
  };
  for (const [name, way] of Object.entries(ways)) {
    await way();
    assert.deepEqual([h.state.meetings.addDraft, h.state.meetings.addOpen], [DRAFT, true], name);
  }
  // It belongs to its meeting: leaving drops it, as it always did. Default keeps its own apart.
  await h.go('mtg-roadmap');
  assert.equal(h.state.meetings.addDraft, null);
  const d = toolbox({ mode: 'default' });
  assert.deepEqual([draft(d), d.state.meetings.addDraft, d.state.meetings.defaultAdd], [true, null, { ...DRAFT, id: d.state.meetings.selected }]);
});

const SAM = 'jeroen.devries@philips.test';
const ME = 'taylor.morgan@example.test';
/** "+ Add" in the order the real page has it, open, beside the summary. `add()` submits it: the
 *  preview draws the page while native takes its time, and `answers(i, err)` is native's answer to
 *  save `i`, after which app.js's `mutate` draws again before the controller hears of it. A draw is
 *  app.js's: `ensureSelection`, the page (`meetings`, whose form it then is; null while it isn't
 *  drawn or its narrow section shows something else), then `drawn` with the meeting whose form is
 *  on screen. The preview's draw waits while the form has the focus (`inField`). In Default the
 *  form is always there and keeps nothing. `type` and `pickOwner` are the person's keys and
 *  choice, and `openAdd` opens the form where it is closed. */
function adding(options = {}) {
  const saves = [];
  const h = panelled({ ...options, onRender: () => h?.draw?.(), answers: { task_save: async data => {
    if (!h.inField) h.draw();
    const r = later();
    saves.push({ ...r, data });
    try { return await r.promise; } finally { h.draw(); }
  } } });
  h.inField = false;
  h.draw = () => {
    const v = h.state.meetings;
    h.form = null;
    if (h.state.route !== 'meetings') return;
    h.ctl.ensureSelection();
    if (h.mode() === 'default') {
      h.form = addForm('', ME, v.selected);
      h.ctl.drawn(v.selected);
      return;
    }
    const html = meetings(h.s, { state: h.state, now: NOW, banners: '', reads, panelSaved: h.saved() });
    const [drawn] = html.match(/<form class="ws-mtg-add-task"[^]*?<\/form>/) || [];
    const hidden = v.narrow.on && /data-narrow="summary"/.test(html);
    if (drawn && !hidden) {
      const [, id] = drawn.match(/data-id="([^"]*)"/);
      h.form = addForm(drawn.match(/name="text"[^>]* value="([^"]*)"/)?.[1] || '', drawn.match(/<option value="([^"]*)" selected>/)?.[1], id);
      if (/^<form [^>]*aria-busy="true"/.test(drawn)) h.form.setAttribute('aria-busy', 'true');
      h.form.elements.text.readOnly = /name="text"[^>]* readonly/.test(drawn);
    }
    h.ctl.drawn(h.form?.dataset.id ?? null);
  };
  h.type = text => {
    if (h.form.elements.text.readOnly) return;
    h.form.elements.text.value = text;
    h.ctl.input(inPanel({ name: 'text', form: h.form }));
  };
  h.pickOwner = owner => {
    h.form.elements.owner.value = owner;
    h.ctl.input(inPanel({ name: 'owner', type: 'select-one', form: h.form }));
  };
  h.add = () => {
    const { text, owner } = h.form.elements;
    return h.ctl.submit(h.form, form({ text: text.value, owner: owner.value })).then(() => 'added', err => err.message);
  };
  h.openAdd = async () => {
    if (!h.state.meetings.addOpen) await h.act('meeting-item-add-open');
    h.draw();
  };
  h.answers = (i, err) => (err ? saves[i].fail(err) : saves[i].done({ id: 'task-new' }));
  /** What the person sees: the form's text, owner and whether it is locked; null without it. */
  h.sees = () => {
    if (!h.form) return null;
    const { text, owner } = h.form.elements;
    return [text.value, owner.value, text.readOnly && h.form.attrs['aria-busy'] === 'true'];
  };
  h.saves = saves;
  h.state.meetings.addOpen = true;
  h.draw();
  return h;
}
const EMPTY = ['', ME, false];

test('C1: a task added in Default, or in another meeting, leaves Compact’s unsaved "+ Add" task as it is, added or refused', async () => {
  for (const refused of [false, true]) {
    for (const id of ['mtg-philips', 'mtg-roadmap']) {
      for (const back of ['after', 'during']) {
        const what = JSON.stringify({ refused, id, back });
        const h = adding();
        h.type('Compact’s own');
        h.pickOwner(SAM);
        const kept = h.state.meetings.addDraft;
        h.toView('default');
        h.draw();
        h.form = addForm('Default’s', '', id);
        const done = h.add();
        await tick();
        assert.equal(h.state.meetings.addDraft, kept, `${what}: while it is saved`);
        if (back === 'during') h.toView('compact');
        h.answers(0, refused && failure('offline'));
        assert.equal(await done, refused ? 'offline' : 'added', what);
        assert.equal(h.state.meetings.addDraft, kept, `${what}: after it`);
        if (back === 'after') h.toView('compact');
        h.draw();
        assert.deepEqual([h.sees(), h.state.meetings.addOpen], [['Compact’s own', SAM, false], true], what);
        assert.deepEqual(h.saves.map(x => x.data.text), ['Default’s'], what);
      }
    }
    // The same in Compact: a form of another meeting than the one the task is kept for.
    const h = adding();
    h.type('Philips’s own');
    const kept = h.state.meetings.addDraft;
    h.form = addForm('Another meeting’s', '', 'mtg-roadmap');
    const done = h.add();
    await tick();
    assert.equal(h.state.meetings.addDraft, kept, 'while the other is saved');
    h.answers(0, refused && failure('offline'));
    await done;
    assert.equal(h.state.meetings.addDraft, kept, 'after it');
  }
});

test('C: Default’s "+ Add" keeps a typed task through background draws until it is added, cleared by the person, or its meeting is left', async () => {
  /** Default's Tasks section as drawn now, in view: the "+ Add" form's text and owner. */
  const drawn = h => {
    const html = meetingSections(h.s, { state: { ...h.state, meetings: { ...h.state.meetings, pane: 'tasks' } }, now: NOW, banners: '', reads: () => ({}) });
    const [f] = html.match(/<form class="ws-mtg-add-task" data-form="meeting-task" data-id="mtg-philips"[^]*?<\/form>/) || [];
    return f ? [f.match(/name="text"[^>]* value="([^"]*)"/)?.[1] ?? '', f.match(/<option value="([^"]*)" selected>/)?.[1]] : null;
  };
  /** What the person does in the form, as the page's input events. */
  const field = (h, name, value) => { h.form.elements[name].value = value; return h.ctl.input({ name, type: name === 'owner' ? 'select-one' : 'text', form: h.form, dataset: {}, closest: () => null }); };
  for (const refused of [false, true]) {
    const h = adding({ mode: 'default' });
    assert.deepEqual(drawn(h), ['', ME]);
    h.form = addForm('', ME, 'mtg-philips');
    field(h, 'text', 'Call Sam');
    field(h, 'owner', SAM);
    // Focus has left the field; a background update draws the page again.
    assert.deepEqual(drawn(h), ['Call Sam', SAM], 'kept through a draw');
    const done = h.add();
    await tick();
    assert.deepEqual([h.saves.length, h.form.attrs, h.form.elements.text.readOnly], [1, {}, false], 'Default locks nothing');
    assert.deepEqual(drawn(h), ['Call Sam', SAM], 'kept while it is saved');
    h.answers(0, refused && failure('offline'));
    assert.equal(await done, refused ? 'offline' : 'added');
    assert.deepEqual(drawn(h), refused ? ['Call Sam', SAM] : ['', ME], refused ? 'refused: kept' : 'added: empty');
  }
  // Text typed while the save runs stays after it is added.
  const t = adding({ mode: 'default' });
  t.form = addForm('', ME, 'mtg-philips');
  field(t, 'text', 'Call Sam');
  const done = t.add();
  await tick();
  field(t, 'text', 'Call Sam, then Jo');
  t.answers(0);
  await done;
  assert.deepEqual(drawn(t), ['Call Sam, then Jo', ME]);
  // Cleared by the person: empty. Another meeting: its draft goes, as in Compact.
  field(t, 'text', '');
  assert.deepEqual(drawn(t), ['', ME]);
  field(t, 'text', 'Ask Jo');
  await t.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
  await t.ctl.handle('meeting-select', control({ id: 'mtg-philips' }));
  assert.deepEqual([drawn(t), t.state.meetings.defaultAdd], [['', ME], null]);
  // Compact's sent tasks are never drawn in Default's form.
  t.state.meetings.addSent = { 'mtg-philips': { text: 'Sent in Compact', owner: '', saving: true } };
  assert.deepEqual(drawn(t), ['', ME]);
});

test('C: Default’s "+ Add" has its own typed task: typing there leaves Compact’s as it is, and each view draws its own', async () => {
  const h = adding();
  h.type('Compact’s own');
  h.pickOwner(SAM);
  const kept = h.state.meetings.addDraft;
  h.toView('default');
  const drawn = () => meetingSections(h.s, { state: { ...h.state, meetings: { ...h.state.meetings, pane: 'tasks' } }, now: NOW, banners: '', reads: () => ({}) }).match(/<form class="ws-mtg-add-task"[^]*?<\/form>/)[0].match(/name="text"[^>]* value="([^"]*)"/)?.[1] ?? '';
  assert.equal(drawn(), '', 'Default’s own form');
  const f = addForm('', ME, 'mtg-philips');
  f.elements.text.value = 'Default’s own';
  h.ctl.input({ name: 'text', type: 'text', form: f, dataset: {}, closest: () => null });
  assert.equal(drawn(), 'Default’s own');
  assert.equal(h.state.meetings.addDraft, kept, 'Compact’s is as it was');
  h.toView('compact');
  h.draw();
  assert.deepEqual(h.sees(), ['Compact’s own', SAM, false]);
  h.toView('default');
  assert.equal(drawn(), 'Default’s own', 'and Default’s too');
});

/** Default's Tasks section for meeting `id` as drawn now, in view: its "+ Add" text and owner. */
const defaultAddOf = (h, id) => {
  const html = meetingSections(h.s, { state: { ...h.state, meetings: { ...h.state.meetings, pane: 'tasks' } }, now: NOW, banners: '', reads: () => ({}) });
  const [f] = html.match(new RegExp(`<form class="ws-mtg-add-task" data-form="meeting-task" data-id="${id}"[^]*?</form>`)) || [];
  return f ? [f.match(/name="text"[^>]* value="([^"]*)"/)?.[1] ?? '', f.match(/<option value="([^"]*)" selected>/)?.[1]] : null;
};
/** Typing in Default's "+ Add" of meeting `id`, as the page's input events. */
const defaultType = (h, id, text, owner) => {
  h.form = addForm(text, owner, id);
  for (const name of ['text', 'owner']) h.ctl.input({ name, type: name === 'owner' ? 'select-one' : 'text', form: h.form, dataset: {}, closest: () => null });
};

test('Fix 1, item 2: a task sent from Default’s "+ Add" is kept with its meeting while the person is away: refused, it is there on return; added, nothing is', async () => {
  for (const refused of [true, false]) {
    const h = adding({ mode: 'default' });
    defaultType(h, 'mtg-philips', 'Call Sam', SAM);
    const done = h.add();
    await tick();
    await h.ctl.handle('meeting-select', control({ id: 'mtg-roadmap' }));
    assert.deepEqual(defaultAddOf(h, 'mtg-roadmap'), ['', ME], `${refused}: the other meeting’s own form`);
    h.answers(0, refused && failure('offline'));
    assert.equal(await done, refused ? 'offline' : 'added');
    await h.ctl.handle('meeting-select', control({ id: 'mtg-philips' }));
    assert.deepEqual(defaultAddOf(h, 'mtg-philips'), refused ? ['Call Sam', SAM] : ['', ME], `refused ${refused}: on return`);
    assert.equal(h.state.meetings.addDraft, null, 'Compact’s is never used');
    if (!refused) continue;
    // Typed in, it is the meeting's draft as any other; added, it is gone.
    defaultType(h, 'mtg-philips', 'Call Sam today', SAM);
    const again = h.add();
    await tick();
    h.answers(1);
    await again;
    assert.deepEqual(defaultAddOf(h, 'mtg-philips'), ['', ME]);
  }
});

test('Fix 1, item 3: a Default add that ends while Compact is shown leaves nothing to add again in Default', async () => {
  const h = adding({ mode: 'default' });
  defaultType(h, 'mtg-philips', 'Call Sam', SAM);
  const done = h.add();
  await tick();
  h.toView('compact');
  h.answers(0);
  assert.equal(await done, 'added');
  h.toView('default');
  assert.deepEqual(defaultAddOf(h, 'mtg-philips'), ['', ME]);
});

test('Default: an add is as before: two can run at once, the form is never locked and nothing is kept or drawn for it', async () => {
  for (const refused of [false, true]) {
    const h = adding({ mode: 'default' });
    const draws = h.calls.render;
    const forms = ['First', 'Second'].map(text => addForm(text));
    const done = forms.map(f => { h.form = f; return h.add(); });
    await tick();
    assert.deepEqual([h.saves.map(x => x.data.text), forms.map(f => [f.attrs, f.elements.text.readOnly])], [['First', 'Second'], [[{}, false], [{}, false]]]);
    h.answers(0, refused && failure('offline'));
    h.answers(1, refused && failure('offline'));
    assert.deepEqual(await Promise.all(done), refused ? ['offline', 'offline'] : ['added', 'added']);
    assert.deepEqual([h.state.meetings.addDraft, h.calls.render - draws, h.calls.focus.length], [null, 0, refused ? 0 : 2]);
  }
});

test('C2 and M1: "+ Add" keeps what was submitted and is locked until its save ends: added, it is empty; refused, as it was', async () => {
  for (const inField of [true, false]) {
    for (const refused of [false, true]) {
      const what = `${inField ? 'after Enter' : 'after a click on Add'}, ${refused ? 'refused' : 'added'}`;
      const h = adding();
      h.inField = inField;
      h.type('  Call Sam ');
      h.pickOwner(SAM);
      const submitted = ['  Call Sam ', SAM];
      const field = h.form;
      const done = h.add();
      // At once, before anything is drawn (in the field nothing is), and after the preview's draw.
      if (inField) assert.equal(h.form, field, what);
      const locked = async when => {
        assert.deepEqual(h.sees(), [...submitted, true], `${what}, ${when}`);
        h.type('Call Sam and');
        h.form.elements.text.value = 'Put there all the same';
        h.ctl.input(inPanel({ name: 'text', form: h.form }));
        assert.deepEqual(h.sees(), [...submitted, true], `${what}, ${when}: typing`);
        h.pickOwner('');
        assert.deepEqual(h.sees(), [...submitted, true], `${what}, ${when}: another owner`);
        h.calls.focus.length = 0;
        assert.equal(await Promise.race([h.add(), tick().then(() => 'sent')]), 'added', `${what}, ${when}: a second submit sends nothing and says nothing`);
        assert.deepEqual([h.saves.length, h.calls.focus], [1, []], `${what}, ${when}: a second submit`);
        assert.deepEqual(h.sees(), [...submitted, true], `${what}, ${when}: after it`);
      };
      await locked('at once');
      await tick();
      await locked('while it is saved');
      h.draw();
      await locked('drawn again');
      assert.deepEqual([h.saves[0].data.text, h.saves[0].data.owner], ['Call Sam', SAM], 'what is sent is as before');
      h.answers(0, refused && failure('offline'));
      assert.equal(await done, refused ? 'offline' : 'added', what);
      assert.deepEqual(h.sees(), refused ? [...submitted, false] : EMPTY, `${what}: on the page, without another draw`);
      // It works again.
      h.type('Call Anouk');
      assert.equal(h.sees()[0], 'Call Anouk', what);
      const next = h.add();
      await tick();
      assert.deepEqual(h.saves.map(x => x.data.text), ['Call Sam', 'Call Anouk'], what);
      h.answers(1);
      await next;
      assert.deepEqual(h.sees(), EMPTY, what);
    }
  }
  // An empty one asks for words, and locks nothing.
  const h = adding();
  h.form = addForm('   ');
  assert.equal(await h.add(), 'added');
  assert.deepEqual([h.saves.length, h.form.attrs, h.state.meetings.addDraft, h.calls.focus], [0, {}, null, ['[data-form="meeting-task"][data-id="mtg-philips"] [name=text]']]);
});

test('C2: the locked "+ Add", or what came of it, is there after closing it or the panel, another tab, page or view', async () => {
  const ways = {
    '"+ Add" closed': [h => h.act('meeting-item-add-open'), h => h.act('meeting-item-add-open')],
    'the panel closed': [h => h.close(), h => h.reopen()],
    'another tab': [h => h.tab('files'), h => h.tab('items')],
    'a narrow tab': [h => { h.narrow(); return h.narrowTab('summary'); }, h => h.narrowTab('items')],
    'Side by side': [h => h.side(), h => h.act('meeting-compare', { v: '0' })],
    'another page': [async h => { h.state.route = 'today'; h.ctl.moved(); }, async h => { h.state.route = 'meetings'; h.ctl.moved(); h.ctl.ensureSelection(); }],
    'another view': [async h => h.toView('default'), async h => h.toView('compact')],
  };
  for (const [name, [away, back]] of Object.entries(ways)) {
    for (const end of ['still saved', 'added', 'refused', 'refused after coming back']) {
      const what = `${name}, ${end}`;
      const h = adding();
      h.type('Call Sam');
      h.pickOwner(SAM);
      const done = h.add();
      await tick();
      await away(h);
      h.draw();
      const draws = h.calls.render;
      if (end === 'added' || end === 'refused') {
        h.answers(0, end === 'refused' && failure('offline'));
        await done;
      }
      if (name === 'another view' || name === 'another page') assert.equal(h.calls.render, draws, `${what}: it isn’t drawn for it there`);
      await back(h);
      h.draw();
      assert.equal(h.state.meetings.addOpen, true, what);
      if (end.endsWith('back')) {
        assert.deepEqual(h.sees(), ['Call Sam', SAM, true], `${what}: locked meanwhile`);
        h.answers(0, failure('offline'));
        await done;
      }
      assert.deepEqual(h.sees(), end === 'added' ? EMPTY : ['Call Sam', SAM, end === 'still saved'], what);
    }
  }
});

/** Philips's "Call Sam" for Jeroen, submitted and not answered yet (save 0). */
async function submitted(options) {
  const h = adding(options);
  h.type('Call Sam');
  h.pickOwner(SAM);
  h.first = h.add();
  await tick();
  return h;
}
const SENT = ['Call Sam', SAM, true];
const REFUSED = ['Call Sam', SAM, false];
/** Ways to another meeting and back; the list's are the only ones here that drop typed text. */
const ELSEWHERE = {
  'the list': [h => h.go('mtg-roadmap'), h => h.go('mtg-philips')],
  'a link': [h => h.ctl.open('mtg-roadmap'), h => h.ctl.open('mtg-philips')],
};

test('N2: a submitted task stays with its meeting: locked on the way back, then as native answers', async () => {
  for (const [way, [away, back]] of Object.entries(ELSEWHERE)) {
    for (const refused of [false, true]) {
      for (const answered of ['after coming back', 'while away', 'while away, then another page']) {
        const what = JSON.stringify({ way, refused, answered });
        const h = await submitted();
        await away(h);
        h.draw();
        assert.equal(h.sees(), null, `${what}: the next meeting’s form isn’t opened for it`);
        await h.openAdd();
        assert.deepEqual(h.sees(), EMPTY, `${what}: and has nothing of it`);
        if (answered !== 'after coming back') {
          if (answered.endsWith('page')) {
            h.state.route = 'today';
            h.ctl.moved();
          }
          const draws = h.calls.render;
          h.answers(0, refused && failure('offline'));
          assert.equal(await h.first, refused ? 'offline' : 'added', what);
          assert.equal(h.calls.render, draws, `${what}: nothing is drawn for it here`);
          if (answered.endsWith('page')) {
            h.state.route = 'meetings';
            h.ctl.moved();
          }
          h.draw();
          assert.deepEqual(h.sees(), EMPTY, `${what}: this meeting’s form stays as it was`);
        }
        await back(h);
        const opened = h.state.meetings.addOpen;
        await h.openAdd();
        if (answered === 'after coming back') {
          assert.deepEqual(h.sees(), SENT, `${what}: the same locked form`);
          h.type('More');
          h.form.elements.text.value = 'Put there all the same';
          h.pickOwner('');
          assert.deepEqual(h.sees(), SENT, `${what}: nothing changes it`);
          assert.equal(await Promise.race([h.add(), tick().then(() => 'sent')]), 'added', what);
          assert.equal(h.saves.length, 1, `${what}: nor is it sent again`);
          h.answers(0, refused && failure('offline'));
          await h.first;
        }
        assert.deepEqual(h.sees(), refused ? REFUSED : EMPTY, what);
        assert.equal(opened, refused || answered === 'after coming back', `${what}: the form was open for it`);
        // From now on it is as any draft: it can be changed and sent, and leaving drops it.
        h.type('Call Anouk');
        assert.equal(h.sees()[0], 'Call Anouk', what);
        const next = h.add();
        await tick();
        assert.deepEqual(h.saves.map(x => x.data.text), ['Call Sam', 'Call Anouk'], what);
        assert.equal(h.saves[1].data.owner, refused ? SAM : ME, `${what}: for its owner`);
        h.answers(1);
        await next;
        assert.deepEqual(h.sees(), EMPTY, what);
      }
    }
  }
});

test('N2: a refused task waits until its form is shown, then leaving its meeting drops it as any draft', async () => {
  // Refused in front of the person, or first shown after coming back: shown, so a draft.
  for (const where of ['here', 'away']) {
    const h = await submitted();
    if (where === 'away') await h.go('mtg-roadmap');
    h.answers(0, failure('offline'));
    await h.first;
    if (where === 'away') await h.go('mtg-philips');
    await h.openAdd();
    assert.deepEqual(h.sees(), REFUSED, where);
    await h.go('mtg-roadmap');
    h.draw();
    await h.go('mtg-philips');
    await h.openAdd();
    assert.deepEqual(h.sees(), EMPTY, `${where}: left after it was shown`);
  }
  // Not shown yet: it isn't dropped, however often its meeting is left.
  const unseen = {
    'the panel closed': [h => h.close(), h => h.reopen()],
    'another tab': [h => h.tab('transcript'), h => h.tab('items')],
    'a narrow Summary': [async h => { h.narrow(); await h.narrowTab('summary'); }, h => h.narrowTab('items')],
  };
  for (const [name, [hide, show]] of Object.entries(unseen)) {
    const h = await submitted();
    await hide(h);
    h.answers(0, failure('offline'));
    await h.first;
    h.draw();
    assert.equal(h.sees(), null, name);
    for (let i = 0; i < 2; i++) {
      await h.go('mtg-roadmap');
      h.draw();
      await h.go('mtg-philips');
      h.draw();
      assert.equal(h.sees(), null, `${name}, time ${i}`);
    }
    await show(h);
    h.draw();
    assert.deepEqual(h.sees(), REFUSED, name);
  }
  // "+ Add" closed when it was refused: coming back opens it.
  const closed = await submitted();
  await closed.act('meeting-item-add-open');
  closed.answers(0, failure('offline'));
  await closed.first;
  assert.equal(closed.sees(), null);
  await closed.go('mtg-roadmap');
  closed.draw();
  assert.equal(closed.sees(), null);
  await closed.go('mtg-philips');
  closed.draw();
  assert.deepEqual(closed.sees(), REFUSED);
  // Refused while Default shows: Default's form has nothing of it, also after its own add there.
  for (const own of [false, true]) {
    const h = await submitted();
    h.toView('default');
    h.draw();
    const draws = h.calls.render;
    if (own) {
      h.form = addForm('Default’s', '');
      const done = h.add();
      await tick();
      h.answers(1, failure('io'));
      assert.equal(await done, 'io');
    }
    h.answers(0, failure('offline'));
    assert.equal(await h.first, 'offline');
    h.draw();
    assert.deepEqual([h.sees(), h.calls.render], [EMPTY, draws], 'Default isn’t drawn for it');
    // Default's form isn't the one it waits for, also when its meeting is left there.
    await h.go('mtg-roadmap');
    await h.go('mtg-philips');
    h.toView('compact');
    await h.openAdd();
    assert.deepEqual(h.sees(), REFUSED);
    assert.deepEqual(h.saves.map(x => x.data.text), own ? ['Call Sam', 'Default’s'] : ['Call Sam']);
  }
});

test('N2: saves running in two meetings each keep their own text and answer, in either order', async () => {
  const LEE = 'jordan.lee@example.test';
  for (const order of [[0, 1], [1, 0]]) {
    for (const refused of [0, 1]) {
      const what = JSON.stringify({ order, refused });
      const h = await submitted();
      await h.go('mtg-roadmap');
      await h.openAdd();
      h.type('Ask Jordan');
      h.pickOwner(LEE);
      const second = h.add();
      await tick();
      assert.deepEqual(h.sees(), ['Ask Jordan', LEE, true], what);
      await h.go('mtg-philips');
      await h.openAdd();
      assert.deepEqual(h.sees(), SENT, `${what}: both are locked`);
      for (const i of order) {
        h.answers(i, i === refused && failure('offline'));
        await [h.first, second][i];
        h.draw();
        if (i === order[0]) assert.deepEqual(h.sees(), i === 0 ? (refused === 0 ? REFUSED : EMPTY) : SENT, `${what}: only its own form follows an answer`);
      }
      assert.deepEqual(h.saves.map(x => [x.data.meetingId, x.data.text]), [['mtg-philips', 'Call Sam'], ['mtg-roadmap', 'Ask Jordan']], what);
      await h.openAdd();
      assert.deepEqual(h.sees(), refused === 0 ? REFUSED : EMPTY, what);
      await h.go('mtg-roadmap');
      await h.openAdd();
      assert.deepEqual(h.sees(), refused === 1 ? ['Ask Jordan', LEE, false] : EMPTY, what);
    }
  }
});

test('N2: a newer draft stays as it is, and typing in the meeting a time opened can’t remove a submitted task', async () => {
  for (const refused of [false, true]) {
    for (const answered of ['before typing', 'after typing', 'after coming back']) {
      const what = JSON.stringify({ refused, answered });
      const h = await submitted();
      const answer = async () => { h.answers(0, refused && failure('offline')); await h.first; h.draw(); };
      // A time keeps "+ Add" open in the meeting it opens, and drops no draft.
      await h.time({ id: 'mtg-roadmap', line: '1' });
      await h.tab('items');
      assert.deepEqual([h.state.meetings.selected, h.sees()], ['mtg-roadmap', EMPTY], what);
      if (answered === 'before typing') await answer();
      h.type('Roadmap’s');
      const draft = h.state.meetings.addDraft;
      const own = ['Roadmap’s', ME, false];
      assert.deepEqual(h.sees(), own, what);
      if (answered === 'after typing') await answer();
      assert.deepEqual([h.state.meetings.addDraft, h.sees()], [draft, own], `${what}: the newer draft`);
      // Back by a time too: each meeting still has its own.
      await h.time({ id: 'mtg-philips', line: '1' });
      await h.tab('items');
      if (answered === 'after coming back') {
        assert.deepEqual(h.sees(), SENT, what);
        await answer();
      }
      assert.deepEqual([h.sees(), h.state.meetings.addDraft], [refused ? REFUSED : EMPTY, draft], what);
      await h.time({ id: 'mtg-roadmap', line: '1' });
      await h.tab('items');
      assert.deepEqual(h.sees(), own, `${what}: the newer draft again`);
      await h.time({ id: 'mtg-philips', line: '1' });
      await h.tab('items');
      assert.deepEqual(h.sees(), refused ? REFUSED : EMPTY, `${what}: and the submitted one`);
      // Typed in, it is the one draft, as before: the other meeting's goes.
      h.type('Philips’s');
      assert.deepEqual(h.state.meetings.addDraft, { id: 'mtg-philips', text: 'Philips’s', owner: refused ? SAM : ME }, what);
      await h.go('mtg-roadmap');
      await h.go('mtg-philips');
      await h.openAdd();
      assert.deepEqual(h.sees(), EMPTY, `${what}: and leaving drops it`);
    }
  }
  // Text that was only typed is as before: a time keeps it, until something is typed where it went;
  // the list drops it.
  const h = adding();
  h.type('Only typed');
  await h.time({ id: 'mtg-roadmap', line: '1' });
  assert.equal(h.state.meetings.addDraft.text, 'Only typed');
  await h.tab('items');
  h.type('Roadmap’s');
  assert.deepEqual(h.state.meetings.addDraft, { id: 'mtg-roadmap', text: 'Roadmap’s', owner: ME });
  await h.go('mtg-philips');
  await h.openAdd();
  assert.deepEqual([h.sees(), h.state.meetings.addDraft], [EMPTY, null]);
  // Submitted again as it came back, with nothing typed.
  const again = await submitted();
  await again.go('mtg-roadmap');
  again.answers(0, failure('offline'));
  await again.first;
  again.state.meetings.addDraft = { id: 'mtg-roadmap', text: 'Newer', owner: ME };
  await again.time({ id: 'mtg-philips', line: '1' });
  await again.tab('items');
  const second = again.add();
  await tick();
  assert.deepEqual([again.sees(), again.saves[1].data.text, again.saves[1].data.owner, again.state.meetings.addDraft.text], [SENT, 'Call Sam', SAM, 'Newer']);
  again.answers(1);
  await second;
  assert.deepEqual(again.sees(), EMPTY);
});

// ---------------------------------------------------------------- plugin minutes that come late

/** Plugins over the real host's order (ui/plugins/host.js): `draw()` is app.js's `render`, which
 *  chooses the panel (`ensureSelection`) before the page is drawn, then tells the host which
 *  meeting shows: another one clears every plugin's slots. `says(plugin, minutes)` is a frame's
 *  answer for that meeting: the host takes it, says it is that frame's first one for the meeting,
 *  and, when its text changed, `drawLater` draws the page in a while. `drawn` lists the tab each
 *  draw shows. */
function withPlugins({ plugins = ['pod'], pins = plugins, ...options } = {}) {
  const list = plugins.map(id => ({ id, name: id }));
  const slots = [];
  const focused = pageFocus();
  const h = panelled({ saved: { tab: 'files' }, slots, plugins: list, ...focused.use, ...options });
  h.s.settings.meetings.summaryTabs = pins.map(id => `plugin:${id}`);
  let call = null;
  let answered = new Set();
  h.drawn = [];
  h.draw = () => {
    if (h.state.route === 'meetings') {
      h.ctl.ensureSelection();
      if (h.mode() === 'compact') h.drawn.push(h.shows()[0]);
    }
    const m = h.state.route === 'meetings' && meetingItems(h.s, NOW).find(x => x.id === h.state.meetings.selected);
    const next = (m && callOfMeeting(m)?.name) || null;
    if (next !== call) {
      call = next;
      slots.length = 0;
      answered = new Set();
    }
  };
  h.says = (plugin, minutes, from = call) => {
    if (!call || from !== call) return false;
    const at = slots.findIndex(x => x.plugin === plugin);
    const had = at < 0 ? null : slots.splice(at, 1)[0];
    if (minutes) slots.push({ plugin, pluginName: plugin, call, header: [], menu: [], minutes: [minutes], lines: [minutes] });
    if (!answered.has(plugin)) {
      answered.add(plugin);
      h.ctl.slotsAnswered(plugin, call);
    }
    return (had?.minutes[0] || null) !== (minutes || null);
  };
  h.asksAgain = () => { slots.length = 0; answered = new Set(); };
  h.focused = focused;
  h.show = async id => { await h.act('meeting-select', { id }); h.draw(); };
  h.draw();
  return h;
}

test('I1: a meeting with only plugin minutes shows the saved tab once their first answer comes, each time it opens', async () => {
  const h = withPlugins();
  for (let visit = 1; visit <= 2; visit++) {
    await h.show('mtg-critique');
    assert.equal(h.shows()[0], 'transcript', `visit ${visit}: not answered yet`);
    h.draw();
    assert.equal(h.shows()[0], 'transcript', `visit ${visit}: a draw meanwhile`);
    assert.equal(h.says('pod', 'Said'), true);
    assert.equal(h.shows()[0], 'transcript', `visit ${visit}: what is drawn and what is kept agree until the next draw`);
    h.drawn.length = 0;
    h.draw();
    assert.deepEqual([h.drawn, h.saves], [['files'], []], `visit ${visit}: in the draw that shows them, and nothing is saved`);
    h.calls.query.length = 0;
    await h.ctl.load();
    assert.ok(h.calls.query.some(([, d]) => d.part === 'files') || visit === 2, 'what it shows is read');
    // Once only: not after another answer, or more minutes.
    await h.tab('items');
    h.says('pod', 'Said more');
    h.draw();
    assert.deepEqual([h.shows()[0], h.saves], ['items', [{ tab: 'items' }]]);
    await h.tab('files');
    h.saves.length = 0;
    await h.show('mtg-philips');
  }
});

test('I1: an answer without minutes settles the tab: what that plugin says later doesn’t change it', async () => {
  for (const drawn of [false, true]) {
    const h = withPlugins();
    await h.show('mtg-critique');
    assert.equal(h.says('pod', null), false, 'nothing changed, so the host asks for no draw');
    if (drawn) h.draw();
    h.says('pod', 'Written since');
    h.draw();
    assert.equal(h.shows()[0], 'transcript', `drawn between: ${drawn}`);
    // Nor once the page is left and shown again, when the host asks the plugin again.
    h.state.route = 'today';
    h.ctl.moved();
    h.draw();
    h.state.route = 'meetings';
    h.ctl.moved();
    h.draw();
    h.says('pod', 'Written since');
    h.draw();
    assert.equal(h.shows()[0], 'transcript');
  }
  // The meeting's details changed: the host clears the slots, and the plugin answers again.
  const again = withPlugins();
  await again.show('mtg-critique');
  again.says('pod', null);
  again.asksAgain();
  again.says('pod', 'Written since');
  again.draw();
  assert.equal(again.shows()[0], 'transcript', 'not its first answer for this visit');
  // It had answered in Default, before Compact chose a tab.
  const d = withPlugins({ mode: 'default' });
  await d.show('mtg-critique');
  d.says('pod', null);
  d.toView('compact');
  d.draw();
  d.says('pod', 'Written since');
  d.draw();
  assert.equal(d.shows()[0], 'transcript');
});

test('I1: with several plugins each one’s first answer counts, until one brings minutes that have a tab', async () => {
  const orders = {
    'one without minutes first': [['work', null], ['pod', 'Said']],
    'one whose minutes have no tab first': [['loose', 'Kept'], ['pod', 'Said']],
  };
  for (const [name, says] of Object.entries(orders)) {
    const h = withPlugins({ plugins: ['work', 'pod', 'loose'], pins: ['work', 'pod'] });
    await h.show('mtg-critique');
    h.says(...says[0]);
    h.draw();
    assert.equal(h.shows()[0], 'transcript', name);
    h.says(...says[1]);
    h.draw();
    assert.equal(h.shows()[0], 'files', name);
  }
  // Minutes one plugin wrote since its first answer aren't another's first answer.
  const since = withPlugins({ plugins: ['work', 'pod'] });
  await since.show('mtg-critique');
  since.says('work', null);
  since.says('work', 'Written since');
  since.says('pod', null);
  since.draw();
  assert.equal(since.shows()[0], 'transcript');
  const h = withPlugins({ plugins: ['work', 'pod'] });
  await h.show('mtg-critique');
  h.says('pod', 'Said');
  h.draw();
  await h.show('mtg-philips');
  // An answer for a meeting that is no longer the one shown changes nothing.
  await h.act('meeting-select', { id: 'mtg-critique' });
  h.ctl.slotsAnswered('pod', 'another-call');
  h.draw();
  h.says('work', null);
  h.draw();
  assert.equal(h.shows()[0], 'transcript');
  h.says('pod', 'Said');
  h.draw();
  assert.equal(h.shows()[0], 'files', 'nor does it count as its first for this one');
});

test('I1: the tab stays when the person chose, showPanel ran, a document or the first transcript came, or a panel field is in use', async () => {
  const notes = h => { h.record('mtg-critique').data.docs = structuredClone(h.record('mtg-philips').data.docs); };
  const stays = {
    'a tab picked': ['items', h => h.tab('items')],
    'the same tab picked': ['transcript', h => h.tab('transcript')],
    'the panel closed and opened': ['transcript', async h => { await h.close(); await h.reopen(); }],
    'showPanel': ['transcript', async h => { h.ctl.showPanel('mtg-critique', 'transcript'); }],
    'a time': ['transcript', h => h.act('meeting-goto-line', { id: 'mtg-critique', line: '1' })],
    'a document came': ['transcript', async h => { notes(h); }],
    'a document came and went': ['transcript', async h => { notes(h); h.draw(); h.record('mtg-critique').data.docs = []; }],
    'a panel field in use': ['transcript', async h => { h.focused.put('search', 'panel'); }],
  };
  for (const [name, [tab, way]] of Object.entries(stays)) {
    // Before the first answer, and between it and the draw.
    for (const when of ['before the answer', 'before its draw']) {
      const h = withPlugins();
      await h.show('mtg-critique');
      if (when === 'before its draw') h.says('pod', 'Said');
      await way(h);
      if (when === 'before the answer') h.says('pod', 'Said');
      h.saves.length = 0;
      h.draw();
      assert.equal(h.shows()[0], tab, `${name}, ${when}`);
      // It is settled: not at a later draw either.
      h.focused.put('list', 'main');
      h.draw();
      assert.deepEqual([h.shows()[0], h.saves], [tab, []], `${name}, ${when}: later`);
    }
  }
  // A panel field in use when the answer came, and left before the draw.
  const left = withPlugins();
  await left.show('mtg-critique');
  left.focused.put('search', 'panel');
  left.says('pod', 'Said');
  left.focused.put('list', 'main');
  left.draw();
  assert.equal(left.shows()[0], 'transcript');
  // A field elsewhere, a summary tab or another width isn't any of these.
  const others = {
    'a field in the list': async h => { h.focused.put('list', 'main'); },
    'a summary tab': h => h.act('meeting-summary-tab', { id: 'mtg-critique', key: 'plugin:pod' }),
    'another width': async h => { h.ctl.resized(700); h.ctl.resized(900); },
  };
  for (const [name, way] of Object.entries(others)) {
    const h = withPlugins();
    await h.show('mtg-critique');
    await way(h);
    h.says('pod', 'Said');
    h.draw();
    assert.equal(h.shows()[0], 'files', name);
  }
  // Narrow: a tab used there. Summary shows throughout, and the panel's tab follows only if unused.
  for (const way of ['nothing', 'Summary', 'Esc']) {
    const h = withPlugins();
    h.narrow();
    await h.show('mtg-critique');
    if (way === 'Summary') await h.narrowTab('summary');
    if (way === 'Esc') {
      h.state.meetings.narrow = { ...h.state.meetings.narrow, now: 'transcript' };
      await h.esc();
    }
    h.says('pod', 'Said');
    h.draw();
    assert.deepEqual(h.shows(), [way === 'nothing' ? 'files' : 'transcript', 'summary'], way);
  }
  // The first transcript came while the meeting was open, then the minutes: the tab stays.
  const t = withPlugins();
  t.record('mtg-sprint').data.folder = '/m/2026-11-18_090000-sprint';
  await t.show('mtg-sprint');
  assert.equal(t.shows()[0], 'items');
  t.record('mtg-sprint').data.state = 'downloaded';
  t.draw();
  t.says('pod', 'Said');
  t.draw();
  assert.deepEqual([t.shows()[0], t.tabs()], ['items', ['items', 'transcript', 'files']]);
  // A closed panel stays closed, on the tab it opens on.
  const c = withPlugins({ saved: { open: false, tab: 'files' } });
  await c.show('mtg-critique');
  c.says('pod', 'Said');
  c.draw();
  assert.equal(c.shows()[0], 'closed');
  await c.reopen();
  assert.equal(c.shows()[0], 'files');
});

/** A control of the panel, as an event on it in the page brings it. */
const ofPanel = (dataset = {}, extra = {}) => ({ dataset, ...extra, closest: sel => (sel === '.ws-mtg-side' ? {} : null) });
/** Every kind of use of the panel, in app.js's order: its event (`panelUsed`), then what it does.
 *  `tab` is the panel's tab it is on; a narrow tab that stayed starts the panel on one that isn't
 *  Transcript, and going wide leaves it there. */
const USES = {
  'the search typed in, then left': ['transcript', h => { h.state.meetings.tq = 'pilot'; h.ctl.input(h.used({}, { id: 'meeting-transcript-search', type: 'search' })); }],
  'the search focused by a click, then left': ['transcript', h => { h.used({}, { id: 'meeting-transcript-search' }); }],
  'a speaker filter': ['transcript', h => h.ctl.handle('meeting-speaker-filter', h.used({ action: 'meeting-speaker-filter', key: 'x' }))],
  'a speaker named': ['transcript', h => { const el = h.used({ action: 'meeting-speaker', voice: '@1', name: 'Speaker 1' }, { type: 'select-one', value: 'elena.varga@example.test' }); h.ctl.input(el); return h.ctl.handle('meeting-speaker', el); }],
  'Who is this?': ['transcript', h => h.ctl.handle('meeting-name-speaker', h.used({ action: 'meeting-name-speaker', voice: '@1' }))],
  'a task on a line (not this controller’s)': ['transcript', h => { h.used({ action: 'task-open-today' }); }],
  'opening "+ Add"': ['items', h => h.ctl.handle('meeting-item-add-open', h.used({ action: 'meeting-item-add-open' }))],
  'closing "+ Add"': ['items', h => { h.state.meetings.addOpen = true; return h.ctl.handle('meeting-item-add-open', h.used({ action: 'meeting-item-add-open' })); }],
  'opening a row': ['items', h => h.ctl.handle('meeting-item-open', h.used({ action: 'meeting-item-open', task: 't1' }))],
  'a tick': ['items', h => { const el = h.used({ action: 'meeting-item-tick', task: 't1' }, { type: 'checkbox', checked: true }); h.ctl.input(el); return h.ctl.handle('meeting-item-tick', el); }],
  'a row’s date, partly typed (a key only)': ['items', h => { h.used({ commit: 'task-due' }, { type: 'date' }); }],
  'a file’s Copy path': ['files', h => h.ctl.handle('meeting-copy-folder', h.used({ action: 'meeting-copy-folder' }))],
  // A time is outside the panel (in the summary): also one still waiting for its transcript.
  'a time, with its line': ['transcript', h => h.time({ id: 'mtg-critique', line: '1' })],
  'a time that waits': ['transcript', h => { h.waiting = h.time({ id: 'mtg-critique', t: '00:00:05' }); }],
};
/** The Design critique, with plugin minutes still to come, its panel started on `tab` and Action
 *  items or Files saved, so choosing again would move it. */
async function startedOn(tab, options = {}) {
  const h = withPlugins({ saved: { tab: tab === 'files' ? 'items' : 'files' }, ...options });
  if (tab !== 'transcript') {
    h.narrow();
    await h.narrowTab(tab);
  }
  await h.show('mtg-critique');
  if (tab !== 'transcript') h.ctl.resized(900);
  h.used = (dataset, extra) => { const el = ofPanel(dataset, extra); h.ctl.panelUsed(el); return el; };
  return h;
}

for (const [name, [tab, way]] of Object.entries(USES)) {
  for (const when of ['before the answer', 'before its draw']) {
    test(`N1: ${name} ${when} settles the panel’s tab`, async () => {
      const saved = tab === 'files' ? 'items' : 'files';
      for (const used of [false, true]) {
        const h = await startedOn(tab, name === 'a time that waits' ? { answers: { meeting_read: () => new Promise(() => {}) } } : {});
        h.resave(saved);
        assert.equal(h.shows()[0], tab);
        if (when === 'before its draw') h.says('pod', 'Said');
        if (used) await Promise.race([way(h), tick()]);
        // Drawn in between, as a use that changes something is.
        if (when === 'before the answer') {
          h.draw();
          h.says('pod', 'Said');
        }
        for (const draw of ['its draw', 'later']) {
          h.draw();
          assert.equal(h.shows()[0], used ? tab : saved, `${used ? 'used' : 'not used, so chosen again'}, ${draw}`);
        }
      }
    });
  }
}

test('N1: what isn’t a use of the panel leaves the tab to be chosen: draws, loads, snapshots, and controls outside it', async () => {
  const others = {
    'a draw': async h => { h.draw(); h.draw(); },
    'a load': h => h.ctl.load(),
    'a new snapshot': async h => { h.record('mtg-critique').revision = 'newer'; h.draw(); await h.ctl.load(); },
    'a press in the summary': async h => { h.ctl.panelUsed({ closest: () => null }); },
    'a press on the page itself': async h => { h.ctl.panelUsed({}); },
    'a summary tab': h => h.act('meeting-summary-tab', { id: 'mtg-critique', key: 'plugin:pod' }),
    'the list’s search': async h => { h.ctl.input({ id: 'meetings-search', closest: () => null }); },
    'a filter of the list': h => h.act('meeting-filter', { id: undefined, filter: 'all' }),
    'another width': async h => { h.ctl.resized(700); h.ctl.resized(900); },
  };
  for (const [name, way] of Object.entries(others)) {
    for (const when of ['before the answer', 'before its draw']) {
      const h = await startedOn('transcript');
      if (when === 'before its draw') h.says('pod', 'Said');
      // A draw after the answer is the one that chooses.
      await way(h);
      if (when === 'before the answer') h.says('pod', 'Said');
      h.draw();
      assert.equal(h.shows()[0], 'files', `${name}, ${when}`);
    }
  }
});

test('AC: leaving the page settles the tab, so a plugin turned on meanwhile can’t change it; a first visit, a link and the app’s start still choose again', async () => {
  const leave = (h, to) => { h.state.route = to; h.ctl.moved(); h.draw(); };
  const back = h => { h.state.route = 'meetings'; h.ctl.moved(); h.draw(); };
  for (const mode of ['compact', 'default on the way']) {
    const h = withPlugins({ plugins: ['work', 'pod'] });
    await h.show('mtg-critique');
    h.says('work', null);
    h.draw();
    if (mode !== 'compact') h.toView('default');
    leave(h, 'settings');
    back(h);
    if (mode !== 'compact') h.toView('compact');
    h.draw();
    h.says('work', null);
    h.says('pod', 'Said');
    h.draw();
    assert.equal(h.shows()[0], 'transcript', mode);
  }
  // Its minutes came, and the page was left before they were drawn.
  const due = withPlugins();
  await due.show('mtg-critique');
  due.says('pod', 'Said');
  leave(due, 'today');
  back(due);
  due.says('pod', 'Said');
  due.draw();
  assert.equal(due.shows()[0], 'transcript');
  // Nothing was drawn while it was left either (a section was being dragged, say).
  const held = withPlugins();
  await held.show('mtg-critique');
  held.says('pod', 'Said');
  held.state.route = 'today';
  held.ctl.moved();
  back(held);
  assert.equal(held.shows()[0], 'transcript');
  // Another meeting afterwards starts afresh.
  await due.show('mtg-philips');
  await due.show('mtg-critique');
  due.says('pod', 'Said');
  due.draw();
  assert.equal(due.shows()[0], 'files');
  // The first visit to the page, and a link from another page to a meeting.
  const first = withPlugins({ view: { selected: 'mtg-critique', panel: null }, route: 'today' });
  back(first);
  first.says('pod', 'Said');
  first.draw();
  assert.equal(first.shows()[0], 'files', 'the first visit');
  for (const pane of [undefined, 'summary']) {
    const link = withPlugins();
    leave(link, 'today');
    await link.ctl.open('mtg-critique', pane);
    // As app.js's `route` does once the page is set.
    link.ctl.moved();
    link.draw();
    link.says('pod', 'Said');
    link.draw();
    assert.equal(link.shows()[0], 'files', 'a link');
  }
  // The app starts on the meeting; its frames start after the first draw, one by one.
  const start = withPlugins({ plugins: ['work', 'pod'], view: { selected: 'mtg-critique' } });
  start.draw();
  start.says('work', null);
  start.draw();
  start.says('pod', 'Said');
  start.draw();
  assert.equal(start.shows()[0], 'files', 'the app’s start');
});

// ---------------------------------------------------------------- links, document links, changing view and Reset

const ROW = id => [`[data-action="meeting-select"][data-id="${id}"]`];
/** The document whose summary tab the meeting shown is on, as the page picks it, or null. */
const docShown = h => {
  const { selected: id, summaryTab } = h.state.meetings;
  const m = meetingItems(h.s, NOW).find(x => x.id === id);
  const { tabs, more } = summaryTabs(h.s, meetingContext({ s: h.s, reads: () => ({}) }, m));
  return shownTab(tabs, more, summaryTab[id])?.doc?.id ?? null;
};
/** What every link leaves: the meeting, its document, the panel and the narrow tab, the part used. */
const after = h => [h.state.meetings.selected, docShown(h), ...h.shows(), h.state.meetings.pane];
/** A draw, as app.js does one around the page. */
const redraw = h => { h.ctl.ensureSelection(); h.ctl.drawn(); };
/** A link's part: the panel tab it opens, or null. `undefined` is a link without one. */
const LINKS = { summary: null, notes: null, people: null, undefined: null, transcript: 'transcript', files: 'files', tasks: 'items' };
/** The ways a link reaches the Philips sync: what is there first, and the focus it ends with. */
const ARRIVALS = {
  'the window’s start': null,
  'from another page': h => { h.state.route = 'today'; h.ctl.moved(); },
  'with it open': () => {},
  'from another meeting': h => h.go('mtg-roadmap'),
};

for (const [part, tab] of Object.entries(LINKS)) {
  for (const narrow of [false, true]) {
    test(`a /${part === 'undefined' ? '' : part} link, ${narrow ? 'narrow' : 'wide'}: ${tab ? `${tab} for this meeting` : 'the summary'}, from anywhere, with nothing saved`, async () => {
      for (const [way, before] of Object.entries(ARRIVALS)) {
        for (const saved of [{ open: false, tab: 'files' }, { open: true, tab: tab === 'files' ? 'items' : 'files' }]) {
          const what = `${way}, ${JSON.stringify(saved)}`;
          // A narrow tab picked before is the one that stays for the next meeting.
          const stays = before && narrow ? 'transcript' : 'summary';
          const size = { on: narrow, tab: stays, now: null };
          const pane = ['undefined', 'people'].includes(part) ? null : part;
          const h = panelled({ saved, view: { narrow: size, ...(before ? {} : { selected: 'mtg-philips', pane, tasksLink: pane === 'tasks' }) } });
          if (before) {
            await before(h);
            redraw(h);
            h.calls.focus.length = 0;
            await h.ctl.open('mtg-philips', part === 'undefined' ? undefined : part);
          }
          redraw(h);
          const usual = saved.open ? saved.tab : 'closed';
          const shown = () => [h.state.meetings.selected, docShown(h), h.shows()[narrow ? 1 : 0], h.state.meetings.pane];
          const want = ['mtg-philips', 'short-summary', tab ?? (narrow ? 'summary' : usual), 'summary'];
          assert.deepEqual(shown(), want, what);
          assert.equal(h.state.meetings.panel.show, !!tab, what);
          const focus = part === 'tasks' ? FIRST_ROW : before ? ROW('mtg-philips') : null;
          assert.deepEqual(h.calls.focus, focus ? [focus] : [], `${what}: the focus`);
          if (part === 'tasks') assert.deepEqual(h.calls.focusOpts, { scroll: true });
          assert.deepEqual([h.saves, h.saved(), h.calls.mutate], [[], saved, []], `${what}: nothing is saved`);
          h.calls.focus.length = 0;
          redraw(h);
          assert.deepEqual([shown(), h.calls.focus], [want, []], `${what}: a redraw`);
          // For this meeting only: the next one has its own panel, and the narrow tab from before.
          await h.go('mtg-roadmap');
          redraw(h);
          assert.deepEqual([h.shows()[narrow ? 1 : 0], h.state.meetings.panel.show], [narrow ? (tab ? stays : 'summary') : usual, false], `${what}: the next meeting`);
        }
      }
    });
  }
}

test('a link is used once: after × and redraws the panel stays closed, and the focus doesn’t move again', async () => {
  for (const [part, tab] of Object.entries(LINKS).filter(x => x[1])) {
    for (const start of [true, false]) {
      const h = panelled({ saved: { open: false }, ...(start ? { view: { selected: 'mtg-philips', pane: part, tasksLink: part === 'tasks' } } : {}) });
      if (!start) await h.ctl.open('mtg-philips', part);
      redraw(h);
      assert.equal(h.shows()[0], tab, part);
      await h.close();
      h.calls.focus.length = 0;
      for (let i = 0; i < 2; i++) {
        redraw(h);
        assert.deepEqual([h.shows()[0], h.state.meetings.pane, h.state.meetings.focusColumn, h.calls.focus], ['closed', 'summary', false, []], part);
      }
    }
    // Narrow: Summary, picked since, stays.
    const n = panelled({ view: { selected: 'mtg-philips', pane: part, tasksLink: part === 'tasks', narrow: { on: true, tab: 'summary', now: null } } });
    redraw(n);
    assert.equal(n.shows()[1], tab, part);
    await n.narrowTab('summary');
    n.calls.focus.length = 0;
    redraw(n);
    assert.deepEqual([n.shows()[1], n.calls.focus], ['summary', []], part);
  }
});

test('a link to a meeting that’s gone changes no panel', async () => {
  for (const part of ['transcript', 'files', 'tasks', 'summary']) {
    for (const narrow of [false, true]) {
      for (const selected of ['gone', null]) {
        const h = panelled({ saved: { open: false, tab: 'files' }, view: { selected, pane: part, tasksLink: part === 'tasks', narrow: { on: narrow, tab: 'summary', now: null } } });
        redraw(h);
        const first = listOrder(listModel(h.s, h.state.meetings, { now: NOW, zone: 'UTC' }), h.state.meetings)[0];
        assert.deepEqual([h.state.meetings.selected, ...h.shows(), h.state.meetings.pane], [first, 'closed', 'summary', 'summary'], `${part}, ${selected}`);
        assert.deepEqual([h.state.meetings.panel?.show, h.state.meetings.focusColumn, h.calls.focus, h.saves], [false, false, [], []], `${part}, ${selected}`);
        // Nor once another meeting shows, or the meeting is there after all.
        await h.go('mtg-philips');
        redraw(h);
        assert.deepEqual(after(h), ['mtg-philips', 'short-summary', 'closed', 'summary', 'summary'], part);
      }
    }
    // From inside Connect: it says so, and the page stays as it was.
    const h = panelled({ saved: { open: false } });
    const was = JSON.stringify([h.state, after(h)]);
    await h.ctl.open('gone', part);
    assert.deepEqual([JSON.stringify([h.state, after(h)]), h.calls.toasts.length, h.calls.routes, h.calls.focus], [was, 1, [], []], part);
  }
});

test('before a transcript a link to Transcript or Files shows the explainer, and /tasks Action items', async () => {
  for (const narrow of [false, true]) {
    for (const [part, opens] of [['transcript', 'closed'], ['files', 'closed'], ['tasks', 'items']]) {
      for (const start of [true, false]) {
        const what = JSON.stringify({ narrow, part, start });
        const h = panelled({ saved: { open: false, tab: 'files' }, view: { narrow: { on: narrow, tab: 'summary', now: null }, ...(start ? { selected: 'mtg-sprint', pane: part, tasksLink: part === 'tasks' } : {}) } });
        if (!start) await h.ctl.open('mtg-sprint', part);
        redraw(h);
        const now = () => [h.state.meetings.selected, ...h.shows(), h.state.meetings.pane];
        assert.deepEqual(now(), ['mtg-sprint', opens, 'summary', 'summary'], what);
        const html = meetings(h.s, { state: h.state, now: NOW, banners: '', reads, panelSaved: h.saved() });
        assert.match(html, /<div class="ws-mtg-main[^>]*>[^]*?ws-mtg-explain/, what);
        assert.deepEqual(h.calls.focus, part === 'tasks' ? [FIRST_ROW] : start ? [] : [ROW('mtg-sprint')], what);
        // Nor is it opened once the transcript comes.
        h.record('mtg-sprint').data.state = 'downloaded';
        redraw(h);
        assert.deepEqual(now(), ['mtg-sprint', opens, 'summary', 'summary'], `${what}: the transcript came`);
      }
    }
  }
});

test('a notification, Today’s card and the calendar show Summary in a narrow section; the list keeps the narrow tab', async () => {
  // Only `open` without a part: app.js's notification, and the action of both cards.
  const ways = { 'a notification': (h, id) => h.ctl.open(id, null), 'Today’s card and the calendar': (h, id) => h.act('meeting-open', { id }) };
  for (const [name, way] of Object.entries(ways)) {
    for (const id of ['mtg-philips', 'mtg-roadmap']) {
      for (const from of [h => h.narrowTab('files'), h => h.time()]) {
        const h = panelled({ saved: { open: false, tab: 'items' } });
        h.narrow();
        await from(h);
        h.resave('items');
        h.saves.length = 0;
        h.state.route = 'today';
        h.ctl.moved();
        await way(h, id);
        redraw(h);
        assert.deepEqual([h.state.meetings.selected, h.shows()[1], h.saves], [id, 'summary', []], `${name}, ${id}`);
        // Wide again, another meeting is as saved.
        if (id === 'mtg-roadmap') assert.equal(h.state.meetings.panel.tab, 'items', name);
      }
    }
  }
  const h = panelled();
  h.narrow();
  await h.narrowTab('files');
  await h.go('mtg-roadmap');
  assert.equal(h.shows()[1], 'files');
  // Wide, they leave the panel as it is in the same meeting, also one opened for it alone.
  for (const way of Object.values(ways)) {
    const w = panelled({ saved: { open: false, tab: 'items' } });
    await w.time();
    await way(w, 'mtg-philips');
    redraw(w);
    assert.equal(w.shows()[0], 'transcript');
  }
});

test('a task quote and a finished import show Transcript, a quote with its line and the focus on it, also once it is read', async () => {
  const LINE = '#meeting-line-3';
  for (const narrow of [false, true]) {
    // Read already: at once.
    const h = panelled({ saved: { open: false, tab: 'files' } });
    if (narrow) h.narrow();
    await h.ctl.load();
    h.state.route = 'tasks';
    h.ctl.moved();
    h.calls.focus.length = 0;
    const draws = h.calls.render;
    await h.ctl.openMeeting('mtg-philips', 'transcript', 3);
    redraw(h);
    assert.deepEqual([after(h), h.state.meetings.focusLine, h.calls.focus, h.saves], [['mtg-philips', 'short-summary', 'transcript', narrow ? 'transcript' : 'summary', 'summary'], 3, [[LINE, ...ROW('mtg-philips')]], []]);
    assert.equal(h.calls.render, draws, 'route drew it');
    // Not read yet: the page shows meanwhile, then the line has the focus, in a draw of its own.
    const moves = {
      'not moved': [true, async () => {}],
      'another panel tab': [false, x => (narrow ? x.narrowTab('files') : x.tab('files'))],
      'another tab and back': [false, async x => { for (const t of ['files', 'transcript']) await (narrow ? x.narrowTab(t) : x.tab(t)); }],
      'the search typed in': [false, async x => { x.ctl.input(inPanel({ id: 'meeting-transcript-search' })); }],
      'another meeting': [false, x => x.act('meeting-select', { id: 'mtg-roadmap' })],
      'another page': [false, async x => { x.state.route = 'today'; x.ctl.moved(); }],
      'a newer quote': [false, async x => { x.newer = x.ctl.open('mtg-philips', 'transcript', 6); await tick(); }],
      'a newer time': [false, x => x.time({ line: '6' })],
      'a field elsewhere in use': [null, async x => { x.focused.put('search', 'main'); }],
    };
    for (const [name, [lands, move]] of Object.entries(moves)) {
      const x = await lateAnswers('time', { saved: { open: false, tab: 'files' } });
      if (narrow) x.narrow();
      x.state.route = 'tasks';
      x.ctl.moved();
      const opening = x.ctl.openMeeting('mtg-philips', 'transcript', 3);
      await tick();
      assert.deepEqual([x.shows()[narrow ? 1 : 0], x.calls.focus], ['transcript', [ROW('mtg-philips')]], `${name}: the page shows meanwhile`);
      await move(x);
      if (x.state.route === 'meetings') redraw(x);
      const was = JSON.stringify([x.shows(), x.state.meetings.selected, x.state.route]);
      const [focus, drawn] = [x.calls.focus.length, x.calls.render];
      await x.answerAll();
      await opening;
      assert.equal(JSON.stringify([x.shows(), x.state.meetings.selected, x.state.route]), was, `${name}: nobody is taken back`);
      const now = x.calls.focus.slice(focus);
      if (name === 'a newer quote') await x.newer;
      if (name === 'another page') {
        x.state.route = 'meetings';
        x.ctl.moved();
        x.ctl.ensureSelection();
      }
      if (lands) assert.deepEqual([now, x.calls.render > drawn, x.state.meetings.focusLine], [[LINE], true, 3], name);
      else assert.deepEqual([now.includes(LINE), x.state.meetings.focusLine], [false, name.startsWith('a newer') ? 6 : lands === null ? 3 : null], `${name}: no focus, and the line is dropped when the person moved on`);
      if (name === 'a newer quote') assert.equal(x.calls.focus.at(-1), '#meeting-line-6');
    }
  }
  // The view changed in the draw of a link: nothing more is drawn or focused for its line.
  const c = await lateAnswers('time');
  c.state.route = 'tasks';
  c.ctl.moved();
  const opening = c.ctl.openMeeting('mtg-philips', 'transcript', 3);
  c.toView('default');
  await tick();
  const [draws, focused] = [c.calls.render, c.calls.focus.length];
  await c.answerAll();
  await opening;
  assert.deepEqual([c.calls.render, c.calls.focus.length], [draws, focused]);
  // A newer quote in a meeting that is read already keeps its line, whatever the older one's move drops.
  const held = later();
  const n = panelled({ answers: { meeting_read: d => (d.meetingId === 'mtg-roadmap' ? { segments: FOLDERS['mtg-philips'].segments } : held.promise) } });
  await n.time({ id: 'mtg-roadmap', t: '00:00:05' });
  await n.go('mtg-philips');
  const older = n.ctl.openMeeting('mtg-philips', 'transcript', 3);
  await tick();
  await n.ctl.openMeeting('mtg-roadmap', 'transcript', 6);
  redraw(n);
  held.done({ segments: FOLDERS['mtg-philips'].segments });
  await older;
  redraw(n);
  assert.deepEqual([n.state.meetings.selected, n.state.meetings.focusLine], ['mtg-roadmap', 6]);
  // Before a transcript is saved there is none to read, which would be kept as an error.
  const a = panelled();
  assert.equal(a.record('mtg-release').data.state, 'available');
  a.calls.query.length = 0;
  await a.ctl.openMeeting('mtg-release', 'transcript', 3);
  assert.deepEqual([a.shows()[0], a.calls.query, a.ctl.data('mtg-release').transcript], ['transcript', [], undefined]);
  // An import that has finished.
  for (const id of ['mtg-philips', 'mtg-roadmap']) {
    const h = panelled({ saved: { open: false, tab: 'files' } });
    h.ctl.importDialog(id);
    await h.calls.modals.at(-1).onSubmit(form({ meetingId: id, file: new File(['WEBVTT'], 'call.vtt') }));
    redraw(h);
    assert.deepEqual([h.state.meetings.selected, h.shows()[0], h.saves, h.calls.focus.at(-1)], [id, 'transcript', [], ROW(id)]);
  }
});

/** Compact with unsaved text in the Short summary of the Philips sync. */
async function unsaved(options = {}) {
  const h = panelled({ saved: { open: false, tab: 'files' }, ...options });
  await h.act('meeting-edit-tab', { doc: 'short-summary' });
  h.ctl.input({ id: 'meeting-doc-editor', value: '# Mine' });
  const ed = h.state.meetings.editing;
  const was = JSON.stringify(ed);
  h.kept = what => {
    assert.ok(h.state.meetings.editing === ed, `${what}: the same edit`);
    assert.equal(JSON.stringify(ed), was, `${what}: as it was`);
    assert.deepEqual(h.calls.modals, [], `${what}: nothing is asked`);
  };
  return h;
}
const SAVE_FIRST = 'Save or cancel your edit first.';

test('no link closes or replaces an edit, and only a document link to its meeting says so', async () => {
  for (const narrow of [false, true]) {
    for (const page of ['meetings', 'today']) {
      for (const [part, tab] of Object.entries(LINKS)) {
        for (const id of ['mtg-philips', 'mtg-roadmap']) {
          const what = JSON.stringify({ narrow, page, part, id });
          const h = await unsaved();
          if (narrow) h.narrow();
          h.state.route = page;
          h.ctl.moved();
          await h.ctl.open(id, part === 'undefined' ? undefined : part);
          redraw(h);
          h.kept(what);
          assert.deepEqual([h.state.meetings.selected, h.shows()[narrow ? 1 : 0], h.calls.toasts], [id, tab ?? (narrow ? 'summary' : 'closed'), []], what);
          if (id === 'mtg-roadmap') {
            await h.ctl.open('mtg-philips', 'files');
            redraw(h);
            h.kept(`${what}, then back`);
          }
          assert.match(meetings(h.s, { state: h.state, now: NOW, banners: '', reads, panelSaved: h.saved() }), /<textarea[^>]*id="meeting-doc-editor"[^>]*># Mine</, `${what}: it is on screen`);
        }
      }
      // A time, and a task quote.
      const t = await unsaved();
      if (narrow) t.narrow();
      t.state.route = page;
      t.ctl.moved();
      await t.ctl.open('mtg-philips', 'transcript', 3);
      redraw(t);
      t.kept('a task quote');
      assert.equal(t.shows()[narrow ? 1 : 0], 'transcript');
      // A document link, to another document and to the one edited, also when nothing is typed.
      for (const docId of ['extra', 'short-summary']) {
        for (const typed of [true, false]) {
          const what = JSON.stringify({ narrow, page, docId, typed });
          const h = typed ? await unsaved() : panelled({ saved: { open: false, tab: 'files' } });
          if (!typed) await h.act('meeting-edit-tab', { doc: 'short-summary' });
          const ed = h.state.meetings.editing;
          if (narrow) {
            h.narrow();
            await h.narrowTab('transcript');
          }
          const [tabs, docs] = [{ ...h.state.meetings.summaryTab }, { ...h.state.meetings.docView }];
          h.saves.length = 0;
          h.state.route = page;
          h.ctl.moved();
          await h.ctl.open('mtg-philips', 'notes', null, { docId });
          redraw(h);
          if (typed) h.kept(what);
          assert.ok(h.state.meetings.editing === ed, what);
          assert.deepEqual([h.state.meetings.summaryTab, h.state.meetings.docView, h.calls.toasts.map(x => x.message), h.shows()[1], h.saves], [tabs, docs, [SAVE_FIRST], 'summary', []], what);
        }
      }
      // To another meeting it opens there, and the edit waits in its own.
      const h = await unsaved();
      if (narrow) h.narrow();
      h.state.route = page;
      h.ctl.moved();
      await h.ctl.open('mtg-roadmap', 'notes', null, { docId: 'extra' });
      redraw(h);
      h.kept('a document of another meeting');
      assert.deepEqual([h.state.meetings.selected, docShown(h), h.calls.toasts], ['mtg-roadmap', 'extra', []]);
      await h.ctl.open('mtg-philips', 'notes', null, { docId: 'extra' });
      redraw(h);
      h.kept('a document link back');
      assert.deepEqual([h.calls.toasts.map(x => x.message), h.state.meetings.summaryTab['mtg-philips']], [[SAVE_FIRST], 'doc:short-summary']);
    }
  }
});

test('a link keeps what is typed in "+ Add" in its meeting, and a submitted task stays with its own', async () => {
  const parts = { ...LINKS, document: null };
  const follow = (h, id, part) => (part === 'document' ? h.ctl.open(id, 'notes', null, { docId: 'extra' }) : h.ctl.open(id, part === 'undefined' ? undefined : part));
  const shown = async h => { if (h.shows()[0] !== 'items') await h.tab('items'); h.draw(); return h.sees(); };
  for (const part of Object.keys(parts)) {
    for (const page of ['meetings', 'today']) {
      const what = `${part}, from ${page}`;
      const go = h => { h.state.route = page; h.ctl.moved(); };
      // Typed, and the same meeting: it stays.
      const h = adding();
      h.type('Call Sam');
      h.pickOwner(SAM);
      go(h);
      await follow(h, 'mtg-philips', part);
      h.draw();
      assert.deepEqual([h.state.meetings.addOpen, await shown(h)], [true, REFUSED], `${what}: typed`);
      // Another meeting drops it, as before, and shows nothing of it.
      await follow(h, 'mtg-roadmap', part);
      assert.deepEqual([h.state.meetings.addOpen, h.state.meetings.addDraft, await shown(h)], [false, null, null], `${what}: another meeting`);
      // Submitted: with its own meeting, opened again on the way back, without a tab or focus of its own.
      for (const refused of [false, true]) {
        const s = await submitted();
        go(s);
        await follow(s, 'mtg-roadmap', part);
        s.draw();
        assert.equal(await shown(s), null, `${what}: not in the other meeting`);
        s.resave('transcript');
        if (refused) {
          s.answers(0, failure('offline'));
          await s.first;
        }
        go(s);
        s.calls.focus.length = 0;
        await follow(s, 'mtg-philips', part);
        s.draw();
        assert.deepEqual([s.state.meetings.addOpen, s.shows()[0]], [true, parts[part] ?? 'transcript'], `${what}: its meeting again`);
        assert.deepEqual(s.calls.focus, [part === 'tasks' ? FIRST_ROW : ROW('mtg-philips')], `${what}: the focus is the link’s`);
        assert.deepEqual(await shown(s), refused ? REFUSED : SENT, what);
        if (!refused) {
          s.answers(0);
          await s.first;
          assert.deepEqual(s.sees(), EMPTY, what);
        }
      }
    }
  }
});

test('/tasks focuses the first row, or the "+ Add" button without rows, also with its form open on a submitted task', async () => {
  for (const rows of [true, false]) {
    const h = await submitted();
    if (!rows) h.s.records = h.s.records.filter(r => r.kind !== 'commitment');
    await h.ctl.open('mtg-philips', 'tasks');
    h.draw();
    assert.deepEqual([h.calls.focus.at(-1), h.sees()], [FIRST_ROW, SENT]);
    const html = meetings(h.s, { state: h.state, now: NOW, banners: '', reads, panelSaved: h.saved() });
    const items = html.slice(html.indexOf('<div class="ws-mtg-items">'));
    assert.equal(/class="[^"]*ws-mtg-item-(open|title)\b/.test(items), rows, 'what the first selector finds');
    assert.match(items, /<button[^>]*data-action="meeting-item-add-open"/, 'what the second one finds, beside the open form');
  }
});

test('a link to a panel tab settles it before or after a plugin answers; any other link lets the meeting choose', async () => {
  for (const narrow of [false, true]) {
    for (const [part, tab] of Object.entries({ ...LINKS, 'a quote': 'transcript', document: null })) {
      for (const when of ['before the answer', 'before its draw', 'the window’s start']) {
        for (const here of when === 'the window’s start' ? [true] : [true, false]) {
          const what = JSON.stringify({ narrow, part, when, here });
          const [pane, line, more] = part === 'a quote' ? ['transcript', 1] : part === 'document' ? ['notes', null, { docId: 'gone' }] : [part === 'undefined' ? null : part];
          const size = { on: narrow, tab: 'summary', now: null };
          // The saved tab is another than the link's.
          const saved = { tab: tab === 'files' ? 'items' : 'files' };
          const h = withPlugins({ saved, view: when === 'the window’s start' ? { selected: 'mtg-critique', pane, tasksLink: pane === 'tasks', narrow: size, focusLine: line ?? null } : { narrow: size } });
          if (when === 'the window’s start') h.draw();
          else {
            // Already on the meeting, or from another one.
            if (here) await h.show('mtg-critique');
            if (here && when === 'before its draw') h.says('pod', 'Said');
            await h.ctl.open('mtg-critique', pane, line, more);
            if (!here) h.draw();
          }
          if (!(here && when === 'before its draw')) h.says('pod', 'Said');
          const want = tab ?? saved.tab;
          for (const draw of ['its draw', 'later']) {
            h.draw();
            assert.deepEqual([h.shows(), h.saves], [[want, narrow && tab ? tab : 'summary'], []], `${what}, ${draw}`);
          }
        }
      }
    }
  }
});

test('Settings’ document link opens that document’s summary tab, under More ▾ too, and in Default Notes on it', async () => {
  for (const way of ['open', 'openMeeting']) {
    for (const docId of ['short-summary', 'extra', 'extra-2']) {
      for (const narrow of [false, true]) {
        for (const id of ['mtg-philips', 'mtg-roadmap']) {
          const what = JSON.stringify({ way, docId, narrow, id });
          const h = panelled({ saved: { open: false, tab: 'files' }, view: { summaryTab: { 'mtg-philips': 'doc:meeting-notes', 'mtg-roadmap': 'doc:meeting-notes' } } });
          const { data } = h.record(id);
          data.docs.push(...['extra-1', 'extra-2'].map(x => ({ ...data.docs[0], id: x, name: x, template: x, file: `${x}.md` })));
          if (narrow) {
            h.narrow();
            await h.narrowTab('files');
            h.saves.length = 0;
          }
          h.state.route = 'settings';
          h.ctl.moved();
          await h.ctl[way](id, 'notes', null, { docId });
          redraw(h);
          assert.deepEqual([after(h), h.state.meetings.docView[id]], [[id, docId, narrow ? h.shows()[0] : 'closed', 'summary', 'summary'], docId], what);
          assert.deepEqual([h.saves, h.calls.toasts, h.calls.focus.at(-1)], [[], [], ROW(id)], what);
          if (docId === 'extra-2') assert.match(meetings(h.s, { state: h.state, now: NOW, banners: '', reads, panelSaved: h.saved() }), /class="ws-mtg-tab ws-mtg-more ws-mtg-more-on"/, what);
        }
      }
    }
  }
  // It is the current version, as Settings shows it: Versions closes.
  for (const doc of ['short-summary', 'extra']) {
    const h = panelled();
    await h.versions();
    await h.version(1);
    await h.ctl.open('mtg-philips', 'notes', null, { docId: doc });
    assert.deepEqual([docShown(h), h.state.meetings.versionsFor, h.state.meetings.version], [doc, null, {}], doc);
  }
  // Also a version chosen in Default, which has no row; another document's stays.
  const v = panelled({ view: { version: { [SHORT_KEY]: 1, 'mtg-roadmap:short-summary': 1 } } });
  await v.ctl.open('mtg-philips', 'notes', null, { docId: 'short-summary' });
  assert.deepEqual(v.state.meetings.version, { 'mtg-roadmap:short-summary': 1 });
  // A document that is gone, or none: the summary as it was.
  for (const docId of ['gone', null, undefined]) {
    const h = panelled();
    await h.versions();
    await h.ctl.open('mtg-philips', 'notes', null, { docId });
    assert.deepEqual([docShown(h), h.state.meetings.versionsFor, h.calls.toasts], ['short-summary', SHORT_KEY, []]);
  }
  // Side by side ends first.
  const c = panelled();
  await c.side();
  await c.ctl.open('mtg-philips', 'notes', null, { docId: 'extra' });
  assert.deepEqual([c.state.meetings.compare, c.list().collapsed, docShown(c)], [false, false, 'extra']);
  // Default: Notes on it, with an unsaved edit kept and nothing said.
  for (const way of ['open', 'openMeeting']) {
    const d = toolbox({ mode: 'default', view: { docView: { 'mtg-philips': 'meeting-notes' } } });
    await d.act('doc-edit', { doc: 'meeting-notes' });
    d.ctl.input({ id: 'meeting-doc-editor', value: '# Mine' });
    d.byHand(l => activateTab(l, 'mtg-files'));
    const was = JSON.stringify(d.state.meetings.narrow);
    await d.ctl[way]('mtg-philips', 'notes', null, { docId: 'extra' });
    d.ctl.ensureSelection();
    assert.deepEqual([d.state.meetings.pane, d.state.meetings.docView['mtg-philips'], visibleTabs(d.docks.get('meetings')).includes('mtg-notes')], ['notes', 'extra', true]);
    assert.deepEqual([draftOf(d), d.calls.toasts, JSON.stringify(d.state.meetings.narrow), d.state.meetings.panel], [['mtg-philips', 'meeting-notes', '# Mine'], [], was, null]);
  }
});

test('Compact → Default from Settings keeps Default’s document when the page showed minutes nobody chose, which are gone once it is left', async () => {
  const { name: call } = callOfMeeting(meetingItems(snapshot(), NOW).find(m => m.id === 'mtg-philips'));
  for (const chosen of [false, true]) {
    for (const docView of [{}, { 'mtg-philips': 'extra' }]) {
      const slots = [{ plugin: 'pod', pluginName: 'Pod', call, header: [], menu: [], minutes: ['Said'], lines: ['Said'] }];
      const h = panelled({ slots, plugins: [{ id: 'pod', name: 'Pod' }], view: { docView, summaryTab: chosen ? { 'mtg-philips': 'doc:short-summary' } : {} } });
      h.s.settings.meetings.summaryTabs = ['plugin:pod'];
      redraw(h);
      h.state.route = 'settings';
      h.ctl.moved();
      slots.length = 0;
      h.toView('default');
      assert.deepEqual([h.state.meetings.pane, h.state.meetings.docView], ['notes', chosen ? { 'mtg-philips': 'short-summary' } : docView]);
      // Another meeting than the one drawn: its own tab, as it would be drawn.
      const said = [{ plugin: 'pod', pluginName: 'Pod', call, header: [], menu: [], minutes: ['Said'], lines: ['Said'] }];
      const o = panelled({ slots: said, plugins: [{ id: 'pod', name: 'Pod' }], view: { summaryTab: {} } });
      o.s.settings.meetings.summaryTabs = ['plugin:pod'];
      redraw(o);
      said.length = 0;
      o.state.meetings.selected = 'mtg-roadmap';
      o.toView('default');
      assert.deepEqual(o.state.meetings.docView, { 'mtg-roadmap': 'meeting-notes' });
      // A tab chosen since, whose draw is the one that changes the view.
      const c = panelled({ view: { docView } });
      redraw(c);
      await c.act('meeting-summary-tab', { key: 'doc:extra' });
      c.toView('default');
      assert.deepEqual(c.state.meetings.docView, { 'mtg-philips': 'extra' });
    }
  }
});

/** In Default on section `tab`, then Compact, as app.js does it. */
const fromDefault = (h, tab) => {
  h.byHand(l => activateTab(l, `mtg-${tab}`));
  assert.equal(h.state.meetings.pane, tab);
  h.toView('compact');
  h.ctl.drawn();
};

test('Compact → Default: wide always opens Notes; a narrow section’s tab opens the section of that name; the document shown is kept', async () => {
  const wide = { items: h => h.tab('items'), transcript: h => h.tab('transcript'), files: h => h.tab('files'), 'a time': h => h.time(), closed: h => h.close(), 'a link': h => h.ctl.open('mtg-philips', 'files'), 'a tab from narrow': async h => { h.narrow(); await h.narrowTab('files'); h.ctl.resized(900); } };
  for (const [name, way] of Object.entries(wide)) {
    const h = panelled({ view: { docView: { 'mtg-philips': 'meeting-notes' } } });
    await way(h);
    const saved = JSON.stringify(h.saved());
    h.byHand(l => l);
    h.toView('default');
    assert.deepEqual([h.state.meetings.pane, paneOf(h.docks.get('meetings'), 'mtg-notes').active, h.state.meetings.docView['mtg-philips']], ['notes', 'mtg-notes', 'short-summary'], name);
    assert.equal(JSON.stringify(h.saved()), saved, `${name}: the panel’s saved state stays`);
  }
  const narrow = {
    summary: ['notes', h => h.narrowTab('summary')],
    items: ['tasks', h => h.narrowTab('items')],
    transcript: ['transcript', h => h.narrowTab('transcript')],
    files: ['files', h => h.narrowTab('files')],
    'a time over Files': ['transcript', async h => { await h.narrowTab('files'); await h.time(); }],
    'a link to Files over Action items': ['files', async h => { await h.narrowTab('items'); await h.ctl.open('mtg-philips', 'files'); }],
    'a link without a part over Files': ['notes', async h => { await h.narrowTab('files'); await h.ctl.open('mtg-philips'); }],
    'Side by side over Files': ['files', async h => { await h.narrowTab('files'); await h.side(); }],
    'no transcript, after Files': ['notes', async h => { await h.narrowTab('files'); await h.go('mtg-sprint'); }],
  };
  for (const [name, [section, way]] of Object.entries(narrow)) {
    const h = panelled({ view: { docView: { 'mtg-philips': 'meeting-notes' } } });
    h.narrow();
    await way(h);
    h.ctl.ensureSelection();
    h.calls.focus.length = 0;
    h.saves.length = 0;
    const renders = h.calls.render;
    h.toView('default');
    h.ctl.ensureSelection();
    assert.deepEqual([h.state.meetings.pane, paneOf(h.docks.get('meetings'), 'mtg-notes').active], [section, `mtg-${section}`], name);
    if (h.state.meetings.selected === 'mtg-philips') assert.equal(h.state.meetings.docView['mtg-philips'], 'short-summary', name);
    assert.deepEqual([h.calls.focus, h.saves, h.calls.render], [[], [], renders], name);
  }
  // Meetings not opened yet: Default's own layout decides, and isn't written.
  const fresh = twoViews({ mode: 'compact', items: { [V1]: layoutOf(MEETING_SECTIONS_DOCK, l => activateTab(l, 'mtg-files')) } });
  const stored = fresh.stored()[0];
  fresh.ctl.leaveView();
  fresh.setMode('default');
  fresh.ctl.changeView('default');
  assert.equal(fresh.state.meetings.pane, null);
  fresh.ctl.leaveView();
  fresh.setMode('compact');
  fresh.ctl.changeView('compact');
  assert.equal(fresh.state.meetings.pane, null);
  assert.equal(fresh.stored()[0], stored);
});

test('Compact → Default opens the document the summary shows, also after Done (Ruling N); minutes and one not made keep Default’s', async () => {
  // The left picker changed the document, then Done went back to the summary tab before it.
  for (const [left, narrow] of [['extra', false], ['extra', true], ['meeting-notes', false]]) {
    const h = panelled();
    if (narrow) h.narrow();
    await h.side('short-summary');
    await h.pick('left', left);
    await h.act('meeting-compare', { v: '0' });
    assert.deepEqual([h.state.meetings.docView['mtg-philips'], docShown(h)], [left, 'short-summary']);
    h.toView('default');
    assert.deepEqual([h.state.meetings.pane, h.state.meetings.docView['mtg-philips']], ['notes', 'short-summary']);
    // And when the view change ends it.
    const e = panelled();
    await e.side('short-summary');
    await e.pick('left', left);
    e.toView('default');
    assert.deepEqual([e.state.meetings.compare, e.state.meetings.docView['mtg-philips']], [false, 'short-summary']);
  }
  // The first tab, with none chosen: the page shows it, so it is the one.
  const pinned = panelled({ view: { summaryTab: {} } });
  pinned.s.settings.meetings.summaryTabs = ['short-summary'];
  assert.equal(docShown(pinned), 'short-summary');
  pinned.toView('default');
  assert.equal(pinned.state.meetings.docView['mtg-philips'], 'short-summary');
  // Plugin minutes, and a document not made yet.
  const { name: call } = callOfMeeting(meetingItems(snapshot(), NOW).find(m => m.id === 'mtg-philips'));
  const slot = { plugin: 'pod', pluginName: 'Pod', call, header: [], menu: [], minutes: ['Said'], lines: ['Said'] };
  for (const key of ['plugin:pod', 'tpl:one-on-one']) {
    for (const docView of [{}, { 'mtg-philips': 'extra' }]) {
      const h = panelled({ slots: [slot], plugins: [{ id: 'pod', name: 'Pod' }], view: { docView } });
      h.s.noteTemplates.push({ ...h.s.noteTemplates[0], id: 'one-on-one', name: 'One on one' });
      h.s.settings.meetings.summaryTabs = ['plugin:pod', 'one-on-one'];
      await h.act('meeting-summary-tab', { key });
      h.toView('default');
      assert.deepEqual([h.state.meetings.pane, h.state.meetings.docView], ['notes', docView], key);
    }
  }
});

test('Default → Compact: Notes opens the summary on its document, and each other section that panel tab, with no focus and nothing saved', async () => {
  for (const [section, tab] of Object.entries({ notes: null, transcript: 'transcript', tasks: 'items', files: 'files' })) {
    for (const narrow of [false, true]) {
      for (const [docView, doc] of [[{}, 'meeting-notes'], [{ 'mtg-philips': 'extra' }, 'extra'], [{ 'mtg-philips': 'gone' }, 'meeting-notes']]) {
        const what = JSON.stringify({ section, narrow, docView });
        // Compact was on another tab, narrow tab and document.
        const h = panelled({ mode: 'default', saved: { open: false, tab: tab === 'files' ? 'items' : 'files' }, view: { docView, narrow: { on: narrow, tab: narrow ? 'transcript' : 'summary', now: null }, panel: { id: 'mtg-roadmap', tab: 'items', show: true } } });
        const saved = JSON.stringify(h.saved());
        fromDefault(h, section);
        assert.deepEqual([h.state.meetings.selected, docShown(h), h.shows()[1], h.state.meetings.pane], ['mtg-philips', doc, narrow && tab ? tab : 'summary', 'summary'], what);
        assert.equal(h.shows()[0], tab ?? 'closed', what);
        assert.deepEqual([h.state.meetings.focusColumn, h.calls.focus, h.saves, JSON.stringify(h.saved()), h.calls.render, h.calls.mutate], [false, [], [], saved, 0, []], what);
        assert.deepEqual(h.state.meetings.docView, docView, `${what}: Default’s choice stays`);
        // For this meeting only, and once.
        redraw(h);
        assert.deepEqual([h.shows()[0], h.calls.focus], [tab ?? 'closed', []], what);
        await h.go('mtg-roadmap');
        assert.equal(h.shows()[0], 'closed', what);
      }
    }
  }
  // Before a transcript: Action items only, and the explainer; no documents keep Compact's tab.
  for (const [section, opens] of [['transcript', 'closed'], ['files', 'closed'], ['tasks', 'items'], ['notes', 'closed']]) {
    const h = panelled({ mode: 'default', saved: { open: false }, view: { selected: 'mtg-sprint', summaryTab: { 'mtg-sprint': 'tpl:x' } } });
    fromDefault(h, section);
    assert.deepEqual([h.shows(), h.state.meetings.summaryTab['mtg-sprint']], [[opens, 'summary'], 'tpl:x'], section);
  }
  // A page that opened in Default on /tasks and is first drawn in Compact: it isn't a link's arrival.
  const first = panelled({ mode: 'default', saved: { open: false }, view: { pane: 'tasks', tasksLink: true } });
  first.state.meetings.pane = 'tasks';
  first.state.meetings.tasksLink = true;
  first.ctl.arrive();
  first.setMode('compact');
  redraw(first);
  assert.deepEqual([first.shows()[0], first.state.meetings.focusColumn, first.calls.focus], ['items', false, []]);
});

test('an edit goes through a view change: Notes on its document, or in place with the panel’s tab beside it and a narrow Summary', async () => {
  for (const narrow of [false, true]) {
    for (const from of ['summary', 'items', 'transcript', 'files']) {
      const h = await unsaved();
      if (narrow) {
        h.narrow();
        await h.narrowTab(from);
      } else if (from !== 'summary') await h.tab(from);
      // Its document isn't the one Default had chosen.
      h.state.meetings.docView = { 'mtg-philips': 'extra' };
      h.toView('default');
      h.kept(`${from}, to Default`);
      assert.deepEqual([h.state.meetings.pane, h.state.meetings.docView['mtg-philips'], paneOf(h.docks.get('meetings'), 'mtg-notes').active], ['notes', 'short-summary', 'mtg-notes'], from);
    }
    for (const [section, tab] of Object.entries({ notes: null, transcript: 'transcript', tasks: 'items', files: 'files' })) {
      const h = await unsaved();
      if (narrow) h.narrow();
      h.toView('default');
      await h.act('doc-view', { doc: 'extra' });
      h.calls.focus.length = 0;
      h.saves.length = 0;
      fromDefault(h, section);
      h.kept(`${section}, to Compact`);
      assert.deepEqual([docShown(h), h.shows()[1], h.state.meetings.pane, h.state.meetings.focusColumn, h.calls.focus, h.saves], ['short-summary', 'summary', 'summary', false, [], []], section);
      if (!narrow) assert.equal(h.shows()[0], tab ?? 'closed', section);
    }
    // Another meeting's edit waits there: nothing of it changes this one.
    const other = await unsaved();
    if (narrow) other.narrow();
    await other.go('mtg-roadmap');
    await other.act('meeting-summary-tab', { id: 'mtg-roadmap', key: 'doc:extra' });
    if (narrow) await other.narrowTab('files');
    other.toView('default');
    other.kept('another meeting’s');
    assert.deepEqual([other.state.meetings.pane, other.state.meetings.docView['mtg-roadmap']], [narrow ? 'files' : 'notes', 'extra']);
    fromDefault(other, 'files');
    other.kept('another meeting’s, back');
    assert.deepEqual([docShown(other), other.shows()[narrow ? 1 : 0]], ['extra', 'files']);
  }
});

test('"+ Add" goes through a view change and a Reset as it was, typed or submitted', async () => {
  for (const sent of [false, true]) {
    const h = sent ? await submitted() : adding();
    if (!sent) {
      h.type('Call Sam');
      h.pickOwner(SAM);
    }
    const want = sent ? SENT : REFUSED;
    for (const section of ['notes', 'tasks', 'files']) {
      h.toView('default');
      h.draw();
      assert.deepEqual(h.sees(), EMPTY, 'Default’s form has nothing of it');
      h.byHand(l => activateTab(l, `mtg-${section}`));
      h.toView('compact');
      h.draw();
      if (h.shows()[0] !== 'items') {
        await h.tab('items');
        h.draw();
      }
      assert.deepEqual([h.state.meetings.addOpen, h.sees()], [true, want], section);
    }
    assert.equal(typeof h.ctl.panelLayout, 'function');
    const more = h.ctl.panelLayout();
    const saved = more.get();
    for (const step of [() => more.reset(), () => more.restore(saved)]) {
      await step();
      h.draw();
      assert.deepEqual([h.state.meetings.addOpen, h.sees()], [true, want]);
    }
  }
});

test('Reset clears all that is saved of the panel and what it shows, and its Undo brings back what was saved; Default has neither', async () => {
  for (const narrow of [false, true]) {
    const saved = { w: 500, open: false, tab: 'files' };
    const h = panelled({ saved });
    assert.equal(typeof h.ctl.panelLayout, 'function');
    if (narrow) h.narrow();
    await h.time();
    assert.deepEqual(h.shows(), ['transcript', narrow ? 'transcript' : 'summary']);
    const more = h.ctl.panelLayout();
    assert.deepEqual(more.get(), saved);
    const [renders, focus] = [h.calls.render, h.calls.focus.length];
    more.reset();
    h.ctl.ensureSelection();
    assert.deepEqual([more.get(), h.saved(), h.shows(), h.state.meetings.panel], [{}, {}, ['items', 'summary'], { id: 'mtg-philips', tab: 'items', show: false }]);
    // A change since, then Undo: what was saved before the Reset, and nothing of the change.
    await h.ctl.handle('meeting-panel-tab', control({ tab: 'transcript' }));
    h.ctl.showPanel('mtg-philips', 'items');
    more.restore({ w: 500, tab: 'files' });
    h.ctl.ensureSelection();
    assert.deepEqual([more.get(), h.shows(), h.state.meetings.panel.show], [{ w: 500, tab: 'files' }, ['files', 'summary'], false]);
    more.restore(saved);
    h.ctl.ensureSelection();
    assert.deepEqual([h.saved(), h.shows()], [saved, ['closed', 'summary']]);
    more.restore({});
    assert.deepEqual(h.saved(), {});
    assert.deepEqual([h.calls.render - renders, h.calls.focus.length - focus], [1, 1], 'only the tab picked drew and moved the focus');
    // From Settings › Layout: the page has it when it opens again.
    more.restore(saved);
    h.ctl.ensureSelection();
    h.state.route = 'settings';
    h.ctl.moved();
    h.ctl.panelLayout().reset();
    h.state.route = 'meetings';
    h.ctl.moved();
    h.ctl.ensureSelection();
    assert.deepEqual([h.saved(), h.shows()[0]], [{}, 'items']);
    // Default.
    h.toView('default');
    assert.equal(h.ctl.panelLayout(), null);
  }
  // An edit stays open through both.
  const ed = await unsaved();
  const more = ed.ctl.panelLayout();
  const was = more.get();
  more.reset();
  more.restore(was);
  ed.ctl.ensureSelection();
  ed.kept('Reset and Undo');
});

test('on the page Reset and its Undo settle the panel’s tab; from Settings the page chooses it again when it opens', async () => {
  for (const step of ['reset', 'undo']) {
    for (const when of ['before the answer', 'before its draw', 'settled by a use']) {
      for (const narrow of [false, true]) {
        const what = `${step}, ${when}, narrow ${narrow}`;
        const h = withPlugins();
        if (narrow) h.narrow();
        await h.show('mtg-critique');
        assert.equal(typeof h.ctl.panelLayout, 'function');
        if (when === 'settled by a use') h.ctl.panelUsed(ofPanel());
        if (when === 'before its draw') h.says('pod', 'Said');
        const more = h.ctl.panelLayout();
        if (step === 'reset') more.reset();
        else more.restore({ tab: 'items' });
        // Minutes that have come are the meeting's, so it shows what is saved, or by default.
        const want = when === 'before its draw' ? 'items' : 'transcript';
        if (when !== 'before its draw') h.says('pod', 'Said');
        for (const draw of ['its draw', 'later']) {
          h.draw();
          assert.equal(h.shows()[0], want, `${what}, ${draw}`);
        }
        // Asked again, it changes nothing either.
        h.asksAgain();
        h.says('pod', 'Said');
        h.draw();
        assert.deepEqual([h.shows()[0], h.state.meetings.panel.show], [want, false], what);
        // The next meeting, and the next visit, choose as usual.
        await h.show('mtg-philips');
        await h.show('mtg-critique');
        h.says('pod', 'Said');
        h.draw();
        assert.equal(h.shows()[0], 'items', what);
      }
    }
    const s = withPlugins();
    await s.show('mtg-critique');
    s.state.route = 'settings';
    s.ctl.moved();
    s.draw();
    const more = s.ctl.panelLayout();
    if (step === 'reset') more.reset();
    else more.restore({ tab: 'items' });
    s.state.route = 'meetings';
    s.ctl.moved();
    s.draw();
    assert.equal(s.shows()[0], 'transcript');
    s.says('pod', 'Said');
    s.draw();
    assert.equal(s.shows()[0], 'items', step);
  }
});

test('the transcript’s highlighted line is looked for where the transcript shows: its panel tab in Compact, its section in Default', async () => {
  const h = panelled({ saved: { open: false, tab: 'items' } });
  assert.equal(typeof h.ctl.transcriptShown, 'function');
  const is = (want, what) => assert.equal(h.ctl.transcriptShown(), want, what);
  is(false, 'closed');
  await h.time();
  is(true, 'a time');
  await h.side();
  is(false, 'Side by side');
  await h.act('meeting-compare', { v: '0' });
  is(true, 'Done');
  await h.tab('files');
  is(false, 'Files');
  h.narrow();
  is(false, 'a narrow Summary');
  await h.narrowTab('transcript');
  is(true, 'the narrow tab');
  h.state.meetings.selected = null;
  is(false, 'no meeting');
  // Default: the section the hash names, as before, whatever else is in view or Compact has open.
  const d = panelled({ mode: 'default', saved: { open: true, tab: 'transcript' } });
  d.byHand((l, def) => moveTab(l, def, 'mtg-transcript', { type: 'split', pane: paneOf(l, 'mtg-notes').id, side: 'right' }).layout);
  d.ctl.follow(['mtg-notes']);
  assert.deepEqual([d.state.meetings.pane, d.ctl.transcriptShown()], ['notes', false]);
  d.ctl.follow(['mtg-transcript']);
  assert.equal(d.ctl.transcriptShown(), true);
});

// ---- Ruling AG: a task quote's late line belongs to that link alone

const QUOTE = '#meeting-line-3';
/** A task quote (line 3 of the Philips sync) whose transcript native holds. Each draw is app.js's:
 *  `ensureSelection`, then `drawn`. `phase` is how far it has come: its `route` held `before` or
 *  `after` the page changes, `loading` its transcript, or `field`, once that came while a field of
 *  the main area was in use, since left. `start(way)` begins what comes next, `finish()` lets go of
 *  all that is held and waits for the quote, and `field(on)` is a field of the main area in use.
 *  With `read` its transcript has come before the link; `layout` changes the page's sections then. */
async function quoting(phase, { narrow = false, from = 'meetings', edit = false, fail = null, read = false, layout = null } = {}) {
  const transcript = later();
  const opened = later();
  let holds = null;
  let used = false;
  const h = panelled({
    saved: { open: false, tab: 'items' },
    canRender: () => !used,
    answers: {
      meeting_read: d => (d.part !== 'transcript' ? { text: '# A' } : d.meetingId === 'mtg-philips' ? transcript.promise : { segments: SEGMENTS }),
    },
    routing: async when => {
      if (when !== holds) return;
      holds = null;
      await opened.promise;
    },
    onRender: () => {
      const run = h.inDraw;
      h.inDraw = null;
      run?.();
      h.draw();
    },
  });
  h.draw = () => {
    if (h.state.route !== 'meetings') return;
    h.ctl.ensureSelection();
    h.ctl.drawn();
  };
  if (edit) await h.act('meeting-edit-tab', { doc: 'short-summary' });
  if (narrow) h.narrow();
  if (read) {
    transcript.done({ segments: SEGMENTS });
    await h.ctl.load();
  }
  if (layout) h.byHand(layout);
  h.state.route = from;
  h.ctl.moved();
  h.calls.focus.length = 0;
  holds = phase;
  h.quote = h.ctl.openMeeting('mtg-philips', 'transcript', 3);
  await tick();
  h.answer = () => (fail ? transcript.fail(fail) : transcript.done({ segments: SEGMENTS }));
  h.field = on => { used = on; };
  if (phase === 'field') {
    h.field(true);
    h.answer();
    await h.quote;
    h.field(false);
  }
  h.start = async way => { await Promise.race([way(h), tick().then(tick)]); };
  h.finish = async () => {
    opened.done();
    await tick();
    h.answer();
    await h.quote;
    await tick();
    await tick();
  };
  h.page = async to => { h.state.route = to; h.ctl.moved(); h.draw(); };
  h.reset = async step => { step(h.ctl.panelLayout()); h.draw(); };
  return h;
}

/** What replaces the quote. `line` is the highlighted line it has itself (none by default), and
 *  `focus` the one it focuses when its own transcript comes (`late`: only while that loads). */
const REPLACED = {
  'a link without a part': { way: h => h.act('meeting-open') },
  'a /summary link': { way: h => h.ctl.open('mtg-philips', 'summary') },
  'a /notes link': { way: h => h.ctl.openMeeting('mtg-philips', 'notes') },
  'a document link': { way: h => h.ctl.open('mtg-philips', 'notes', null, { docId: 'extra' }) },
  'a document link an open edit stops': {
    edit: true,
    way: async h => {
      await h.ctl.open('mtg-philips', 'notes', null, { docId: 'extra' });
      assert.equal(h.calls.toasts.at(-1)?.message, 'Save or cancel your edit first.');
    },
  },
  'a /files link': { way: h => h.ctl.open('mtg-philips', 'files') },
  'a /transcript link': { way: h => h.ctl.open('mtg-philips', 'transcript') },
  'a /tasks link': { way: h => h.ctl.open('mtg-philips', 'tasks') },
  'another quote of the same line': { way: h => h.ctl.openMeeting('mtg-philips', 'transcript', 3), line: 3, late: QUOTE },
  'another quote': { way: h => h.ctl.openMeeting('mtg-philips', 'transcript', 6), line: 6, late: '#meeting-line-6' },
  'a quote, then a link without a part': { way: async h => { const other = h.ctl.openMeeting('mtg-philips', 'transcript', 3); await tick(); await h.act('meeting-open'); return other; } },
  'a link to another meeting': { way: h => h.ctl.open('mtg-roadmap') },
  'a link to another meeting and one back': { way: async h => { await h.ctl.open('mtg-roadmap'); await h.ctl.open('mtg-philips'); } },
  'a numbered time': { way: h => h.time({ line: '6' }), line: 6, late: '#meeting-line-6' },
  'a time still waiting': { way: h => h.time({ t: '00:00:05' }), line: 0, late: '#meeting-line-0' },
  'a time in another meeting': { way: h => h.time({ id: 'mtg-roadmap', line: '6' }), line: 6 },
  'another meeting': { way: h => h.act('meeting-select', { id: 'mtg-roadmap' }) },
  'another meeting and back': { way: async h => { await h.act('meeting-select', { id: 'mtg-roadmap' }); await h.act('meeting-select'); } },
  'a filter without the meeting': { way: h => h.act('meeting-filter', { filter: 'upcoming' }) },
  'another page': { way: h => h.page('today') },
  'another page and back': { way: async h => { await h.page('today'); await h.page('meetings'); } },
  'another view': { way: async h => { h.toView('default'); h.draw(); } },
  'another view and back': { way: async h => { h.toView('default'); h.toView('compact'); h.draw(); } },
  'another panel tab': { way: h => (h.state.meetings.narrow.on ? h.narrowTab('files') : h.tab('files')) },
  'another tab and back': { way: async h => { for (const t of ['files', 'transcript']) await (h.state.meetings.narrow.on ? h.narrowTab(t) : h.tab(t)); } },
  'the panel closed and opened': { way: async h => { await h.close(); await h.reopen(); } },
  'a panel field typed in': { way: async h => { h.ctl.input(inPanel({ id: 'meeting-transcript-search' })); } },
  'opening "+ Add"': { way: h => h.act('meeting-item-add-open') },
  'a person’s tasks': { way: h => h.ctl.handle('meeting-tab', control({ tab: 'tasks' })) },
  'Side by side and Done': { way: async h => { await h.side(); await h.act('meeting-compare', { v: '0' }); } },
  Reset: { way: h => h.reset(x => x.reset()) },
  'the Undo of a Reset': { way: h => h.reset(x => x.restore({ tab: 'files' })) },
};
for (const [name, { way, edit = false, line = null, late = null }] of Object.entries(REPLACED)) {
  for (const phase of ['before', 'after', 'loading', 'field']) {
    test(`AG: ${name} replaces a quote (${phase})`, async () => {
      for (const narrow of [false, true]) {
        const what = narrow ? 'narrow' : 'wide';
        const h = await quoting(phase, { narrow, edit });
        await h.start(way);
        const [focused, drawn, where] = [h.calls.focus.length, h.calls.render, JSON.stringify([h.state.route, h.state.meetings.selected, h.mode()])];
        await h.finish();
        const lands = late && phase !== 'field' ? [late] : [];
        assert.deepEqual(h.calls.focus.slice(focused), lands, `${what}: only what replaced it has the focus`);
        assert.equal(h.calls.render - drawn, lands.length, `${what}: the quote draws nothing`);
        // Navigation already under way still ends on its own page, though.
        if (name !== 'another page' || phase !== 'before') assert.equal(JSON.stringify([h.state.route, h.state.meetings.selected, h.mode()]), where, `${what}: nobody is taken back`);
        // Shown again later, the line it names is only the newer one's.
        if (h.state.route !== 'meetings') await h.page('meetings');
        h.draw();
        assert.equal(h.state.meetings.focusLine, line, `${what}: the line`);
        if (h.mode() === 'default') h.toView('compact');
        if (line === null) {
          await (narrow ? h.narrowTab('transcript') : h.tab('transcript'));
          assert.equal(h.state.meetings.focusLine, null, `${what}: once Transcript shows`);
        }
      }
    });
  }
}

test('AG: a main-area choice in the same wide meeting lets a quote land, once; a narrow one replaces it', async () => {
  const choices = {
    'a summary tab': h => h.act('meeting-summary-tab', { key: 'doc:extra' }),
    Versions: h => h.versions(),
    nothing: async () => {},
  };
  for (const [name, way] of Object.entries(choices)) {
    for (const phase of ['before', 'after', 'loading', 'field']) {
      for (const from of phase === 'before' ? ['meetings', 'tasks'] : ['meetings']) {
        for (const narrow of [false, true]) {
          const what = JSON.stringify({ name, phase, from, narrow });
          const h = await quoting(phase, { narrow, from });
          await h.start(way);
          const [focused, drawn] = [h.calls.focus.length, h.calls.render];
          await h.finish();
          const kept = !narrow || name === 'nothing';
          const now = h.calls.focus.slice(focused);
          assert.equal(now.filter(x => x === QUOTE).length, kept && phase !== 'field' ? 1 : 0, `${what}: its focus, not after a field was in use`);
          assert.equal(h.calls.render - drawn, kept && phase !== 'field' ? 1 : 0, `${what}: its draw`);
          if (phase === 'field') h.draw();
          assert.equal(h.state.meetings.focusLine, kept ? 3 : null, `${what}: its line`);
          if (!kept) continue;
          // Shown: nothing of it is left to drop the line, to draw or to focus.
          const [after, draws] = [h.calls.focus.length, h.calls.render];
          h.ctl.moved('side');
          h.draw();
          h.draw();
          assert.deepEqual([h.state.meetings.focusLine, h.calls.focus.length, h.calls.render], [3, after, draws], `${what}: later`);
        }
      }
    }
  }
});

test('AG: a quote on its way from another page is replaced by what comes before the page opens', async () => {
  const ways = {
    'another page': h => h.page('today'),
    'its own page, opened by hand': h => h.page('meetings'),
    'another meeting': h => h.act('meeting-select', { id: 'mtg-roadmap' }),
    'another meeting and back': async h => { await h.act('meeting-select', { id: 'mtg-roadmap' }); await h.act('meeting-select'); },
    'a view change and back': async h => { h.toView('default'); h.toView('compact'); },
  };
  for (const [name, way] of Object.entries(ways)) {
    for (const narrow of [false, true]) {
      const h = await quoting('before', { narrow, from: 'tasks' });
      await h.start(way);
      const [focused, drawn] = [h.calls.focus.length, h.calls.render];
      await h.finish();
      h.draw();
      assert.deepEqual([h.calls.focus.slice(focused), h.calls.render - drawn, h.state.meetings.focusLine], [[], 0, null], `${name}, narrow ${narrow}`);
    }
  }
});

test('AG: an older link that ends its route late takes no focus from a newer quote, read already or not', async () => {
  for (const part of [undefined, 'files', 'transcript', 'tasks']) {
    for (const read of [false, true]) {
      const transcript = later();
      const opened = later();
      let holds = false;
      const h = panelled({
        answers: { meeting_read: d => (d.part !== 'transcript' ? { text: '' } : read ? { segments: SEGMENTS } : transcript.promise) },
        routing: async when => {
          if (when === 'before' && holds) { holds = false; await opened.promise; }
        },
        onRender: () => redraw(h),
      });
      if (read) await h.ctl.load();
      holds = true;
      const older = h.ctl.open('mtg-philips', part);
      await tick();
      const newer = h.ctl.openMeeting('mtg-philips', 'transcript', 3);
      await tick();
      const focused = h.calls.focus.length;
      opened.done();
      await older;
      assert.deepEqual([h.calls.focus.length, h.state.meetings.focusLine], [focused, 3], `${part}, read ${read}: the older one ends`);
      transcript.done({ segments: SEGMENTS });
      await newer;
      assert.deepEqual([h.calls.focus.at(-1), h.state.meetings.focusLine], [read ? [QUOTE, ...ROW('mtg-philips')] : QUOTE, 3], `${part}, read ${read}`);
    }
  }
});

test('AG: a quote read already, once replaced while its route runs, focuses nothing in what replaced it', async () => {
  for (const way of [h => h.act('meeting-select', { id: 'mtg-roadmap' }), h => h.ctl.open('mtg-philips'), h => h.tab('files')]) {
    for (const when of ['before', 'after']) {
      const opened = later();
      let holds = null;
      const h = panelled({
        answers: { meeting_read: () => ({ segments: SEGMENTS }) },
        routing: async now => {
          if (now === holds) { holds = null; await opened.promise; }
        },
      });
      await h.ctl.load();
      holds = when;
      const older = h.ctl.openMeeting('mtg-philips', 'transcript', 3);
      await tick();
      await way(h);
      const focused = h.calls.focus.length;
      opened.done();
      await older;
      redraw(h);
      assert.equal(h.calls.focus.length, focused, when);
      // In the page's own draw it had been shown, so a panel tab leaves it.
      if (when === 'before') assert.equal(h.state.meetings.focusLine, null);
    }
  }
});

test('AG: the draw that replaces a meeting that’s gone doesn’t show the quote’s line in the next one', async () => {
  for (const phase of ['before', 'after', 'loading', 'field']) {
    for (const narrow of [false, true]) {
      const h = await quoting(phase, { narrow });
      const [focused, drawn] = [h.calls.focus.length, h.calls.render];
      h.s.records = h.s.records.filter(r => r.id !== 'mtg-philips');
      h.ctl.ensureSelection();
      assert.notEqual(h.state.meetings.selected, 'mtg-philips');
      assert.equal(h.state.meetings.focusLine, null, `${phase}, narrow ${narrow}: in that draw`);
      h.ctl.drawn();
      await h.finish();
      assert.deepEqual([h.calls.focus.length, h.calls.render, h.state.meetings.focusLine], [focused, drawn, null], phase);
    }
  }
});

test('AG: what replaces a quote in the draw of its own answer keeps the focus', async () => {
  const changes = {
    'another view': h => h.toView('default'),
    'the meeting gone': h => { h.s.records = h.s.records.filter(r => r.id !== 'mtg-philips'); },
    'a link': h => { h.ctl.open('mtg-philips'); },
  };
  for (const [name, change] of Object.entries(changes)) {
    const h = await quoting('loading');
    const focused = h.calls.focus.length;
    h.inDraw = () => change(h);
    await h.finish();
    h.draw();
    assert.equal(h.inDraw, null, `${name}: in its draw`);
    assert.deepEqual([h.calls.focus.slice(focused).includes(QUOTE), h.state.meetings.focusLine], [false, null], name);
  }
});

test('AG: a line counts as shown only where Transcript is on screen and has it', async () => {
  // Wide to narrow while it loads: Summary shows, so the line still waits, and a narrow tab drops it.
  const n = await quoting('loading');
  n.ctl.resized(900);
  n.narrow();
  await n.finish();
  n.draw();
  assert.equal(n.shows()[1], 'summary');
  await n.narrowTab('transcript');
  assert.equal(n.state.meetings.focusLine, null);
  // A line the transcript doesn't have is never shown: it isn't read again, and a move drops it.
  for (const [part, line] of [['transcript', 999], ['files', 3]]) {
    const h = panelled();
    await h.ctl.load();
    if (part === 'files') h.record('mtg-philips').revision = 'r-newer';
    h.calls.query.length = 0;
    await h.ctl.open('mtg-philips', part, line);
    redraw(h);
    assert.deepEqual([h.calls.query, h.calls.focus.flat().includes(`#meeting-line-${line}`) && part === 'files'], [[], false], part);
    await h.tab('items');
    redraw(h);
    assert.equal(h.state.meetings.focusLine, null, part);
  }
});

test('AG: a quote whose transcript couldn’t be read before focuses its row, and waits for nothing', async () => {
  const h = await quoting('loading', { fail: failure('io') });
  await h.finish();
  h.calls.focus.length = 0;
  const [drawn, read] = [h.calls.render, h.calls.query.length];
  await h.ctl.openMeeting('mtg-philips', 'transcript', 3);
  h.draw();
  assert.deepEqual([h.calls.focus.length, [h.calls.focus[0]].flat().at(-1)], [1, ROW('mtg-philips')[0]]);
  assert.deepEqual([h.calls.render, h.calls.query.length, h.state.meetings.focusLine], [drawn, read, null]);
});

test('AG: the end of an older highlight of the same line doesn’t take a quote’s line', async () => {
  const h = await quoting('loading');
  const focused = h.calls.focus.length;
  // app.js's timer, from that line shown a moment before.
  h.state.meetings.focusLine = null;
  await h.finish();
  assert.deepEqual([h.calls.focus.slice(focused), h.state.meetings.focusLine], [[QUOTE], 3]);
  // Shown, its own highlight ends as usual.
  h.state.meetings.focusLine = null;
  h.draw();
  assert.equal(h.state.meetings.focusLine, null);
});

test('AG: a draw that shows the line before the quote hears of it leaves one focus and nothing pending', async () => {
  const h = await quoting('loading');
  const [focused, drawn] = [h.calls.focus.length, h.calls.render];
  h.answer();
  for (let i = 0; i < 50 && !h.ctl.data('mtg-philips').transcript; i++) await Promise.resolve();
  assert.ok(h.ctl.data('mtg-philips').transcript, 'read');
  h.draw();
  await h.quote;
  assert.deepEqual([h.calls.focus.slice(focused), h.calls.render - drawn], [[QUOTE], 0], 'not drawn again');
  h.ctl.moved('side');
  h.draw();
  assert.equal(h.state.meetings.focusLine, 3, 'it has been shown');
});

test('AG: a transcript that can’t be read leaves no line pending, with a field in use or not, and the page shows why', async () => {
  for (const phase of ['loading', 'field']) {
    for (const narrow of [false, true]) {
      const h = await quoting(phase, { narrow, fail: failure('io') });
      const [focused, drawn] = [h.calls.focus.length, h.calls.render];
      await h.finish();
      assert.ok(h.ctl.data('mtg-philips').transcript.error);
      assert.deepEqual([h.calls.focus.length, h.calls.render - drawn], [focused, phase === 'field' ? 0 : 1], phase);
      assert.equal(h.state.meetings.focusLine, null, `${phase}: at once`);
      // Read again later, it isn't highlighted.
      h.record('mtg-philips').revision = 'r-newer';
      h.draw();
      assert.equal(h.state.meetings.focusLine, null, phase);
    }
  }
});

test('AG: an older quote’s line leaves with Compact, and never clears a line Default opens', async () => {
  for (const phase of ['loading', 'field']) {
    for (const narrow of [false, true]) {
      // Narrow, Compact's Transcript is Default's, which would show the line.
      const h = await quoting(phase, { narrow });
      h.toView('default');
      h.draw();
      assert.deepEqual([h.state.meetings.pane, h.state.meetings.focusLine], [narrow ? 'transcript' : 'notes', null], phase);
      for (const way of [x => x.ctl.open('mtg-philips', 'transcript', 6), x => x.time({ line: '6' })]) {
        const d = await quoting(phase, { narrow });
        d.setMode('default');
        d.ctl.changeView('default');
        await way(d);
        await d.finish();
        d.draw();
        assert.equal(d.state.meetings.focusLine, 6, `${phase}: Default’s own`);
        d.toView('compact');
        d.draw();
        assert.equal(d.state.meetings.focusLine, 6, `${phase}: and back`);
      }
    }
  }
});

// ---- Ruling AG: a line isn't shown while the page doesn't draw its Meeting section

/** Ways the page leaves out the Meeting section, and the way each brings it back. */
const HIDDEN = {
  collapsed: [(l, def) => setCollapsed(l, def, 'mtg-meeting', true).layout, (l, def) => setCollapsed(l, def, 'mtg-meeting', false).layout],
  'behind another tab': [
    (l, def) => activateTab(moveTab(l, def, 'mtg-list', { type: 'merge', pane: paneOf(l, 'mtg-meeting').id }).layout, 'mtg-list'),
    l => activateTab(l, 'mtg-meeting'),
  ],
  'beside a maximized section': [l => toggleMax(l, 'mtg-list'), l => toggleMax(l, 'mtg-list')],
};
/** A task quote whose transcript has come while the Meeting section is `hidden`, since `when`:
 *  before the link (its transcript read already, or not), or while it loads. */
async function hiddenQuote(hidden, when, narrow) {
  const [hide, show] = HIDDEN[hidden];
  const h = await quoting('loading', { narrow, from: 'tasks', read: when === 'read already', layout: when === 'while it loads' ? null : hide });
  if (when === 'while it loads') {
    h.byHand(hide);
    h.draw();
  }
  await h.finish();
  /** What the real page draws in its layout: whether the line is there, and highlighted. */
  h.line = () => {
    const html = meetings(h.s, { state: h.state, now: NOW, banners: '', reads: h.ctl.data, panelSaved: h.saved(), dock: { layouts: { meetings: h.docks.get('meetings') }, locked: false } });
    const [tag] = html.match(/<div class="[^"]*" id="meeting-line-3"[^>]*>/) || [];
    return tag ? (/ws-mtg-focus/.test(tag) ? 'highlighted' : 'drawn') : 'not drawn';
  };
  h.open = () => {
    if (!visibleTabs(h.docks.get('meetings')).includes('mtg-meeting')) h.byHand(show);
    h.draw();
  };
  h.hide = hide;
  h.draw();
  assert.ok(h.ctl.data('mtg-philips').transcript?.segments, 'its transcript has come');
  assert.deepEqual([visibleTabs(h.docks.get('meetings')), h.line()], [['mtg-list'], 'not drawn']);
  return h;
}
/** What replaces the quote while its section is hidden. Reset opens the section too. */
const WHILE_HIDDEN = {
  'another page and back': async h => { await h.page('today'); await h.page('meetings'); },
  'another view and back': async h => {
    h.toView('default');
    h.draw();
    assert.equal(h.state.meetings.focusLine, null, 'in Default');
    h.toView('compact');
  },
  Reset: async h => {
    h.byHand(() => normalizeDock(MEETINGS_DOCK, null));
    await h.reset(x => x.reset());
  },
  'the Undo of a Reset': h => h.reset(x => x.restore({ tab: 'transcript' })),
  'another meeting and back': async h => { for (const id of ['mtg-roadmap', 'mtg-philips']) await h.act('meeting-select', { id }); },
};
const SINCE = ['before the link', 'read already', 'while it loads'];

for (const hidden of Object.keys(HIDDEN)) {
  for (const [name, replace] of Object.entries(WHILE_HIDDEN)) {
    test(`AG: with the Meeting section ${hidden}, ${name} drops the quote’s line`, async () => {
      for (const when of SINCE) {
        for (const narrow of [false, true]) {
          const what = `${when}, narrow ${narrow}`;
          const h = await hiddenQuote(hidden, when, narrow);
          await replace(h);
          const focused = h.calls.focus.length;
          h.open();
          assert.equal(h.state.meetings.focusLine, null, `${what}: once it opens`);
          if (narrow) await h.narrowTab('transcript');
          else {
            if (h.shows()[0] === 'closed') await h.reopen();
            await h.tab('transcript');
          }
          assert.deepEqual([h.line(), h.state.meetings.focusLine], ['drawn', null], `${what}: in Transcript`);
          assert.equal(h.calls.focus.slice(focused).flat().includes(QUOTE), false, `${what}: no focus`);
        }
      }
    });
  }

  test(`AG: with the Meeting section ${hidden}, opening it without leaving shows the quote’s line, once and without the focus`, async () => {
    for (const when of SINCE) {
      for (const narrow of [false, true]) {
        const what = `${when}, narrow ${narrow}`;
        const h = await hiddenQuote(hidden, when, narrow);
        // However often the page is drawn meanwhile.
        h.draw();
        h.draw();
        const [focused, drawn] = [h.calls.focus.length, h.calls.render];
        h.open();
        assert.deepEqual([h.state.meetings.focusLine, h.line()], [3, 'highlighted'], what);
        assert.deepEqual([h.calls.focus.length, h.calls.render], [focused, drawn], `${what}: nothing else`);
        // Shown: what comes now doesn't drop it, and once its highlight ends it doesn't come back.
        h.ctl.moved('side');
        h.draw();
        assert.equal(h.state.meetings.focusLine, 3, `${what}: shown`);
        h.state.meetings.focusLine = null;
        h.byHand(h.hide);
        h.draw();
        h.open();
        assert.deepEqual([h.state.meetings.focusLine, h.line()], [null, 'drawn'], `${what}: later`);
      }
    }
  });
}

test('AG: hidden again after its line was shown, the section still counts it as shown', async () => {
  for (const [hide, show] of Object.values(HIDDEN)) {
    const h = await quoting('loading');
    await h.finish();
    assert.equal(h.state.meetings.focusLine, 3);
    h.byHand(hide);
    h.draw();
    h.ctl.moved('side');
    h.draw();
    h.byHand(show);
    h.draw();
    assert.equal(h.state.meetings.focusLine, 3);
  }
});

// ---------------------------------------------------------------- Task 7: resizing, lines shown once, and focus

const narrowTo = (tab, now = null) => ({ on: true, tab, now });
test('the first measurement keeps the panel tab a link opened; later, going narrow shows Summary', async () => {
  for (const [part, tab] of [['transcript', 'transcript'], ['files', 'files'], ['tasks', 'items']]) {
    for (const saved of [{}, { open: false, tab: 'files' }]) {
      // The window starts on the link, before its section was ever measured.
      const h = panelled({ saved, view: { pane: part, panel: null } });
      assert.equal(h.ctl.resized(700), true, part);
      assert.deepEqual([h.state.meetings.narrow, h.shows()[1], h.ctl.narrowTab?.()], [narrowTo('summary', tab), tab, tab], `${part}: at the start`);
      // It stays, narrower and drawn again; it is for this meeting only.
      assert.equal(h.ctl.resized(650), false);
      h.ctl.ensureSelection();
      assert.equal(h.ctl.narrowTab?.(), tab);
      assert.deepEqual(h.saves, []);
      await h.go('mtg-roadmap');
      assert.equal(h.ctl.narrowTab?.(), 'summary', 'another meeting');
      // Wide and narrow again: Summary, as always.
      await h.ctl.open('mtg-philips', part);
      assert.equal(h.ctl.narrowTab?.(), tab, 'a later link, in a section known to be narrow');
      h.ctl.resized(900);
      assert.deepEqual([h.shows()[0], h.ctl.narrowTab?.()], [tab, 'summary']);
      h.ctl.resized(700);
      assert.deepEqual([h.state.meetings.narrow, h.ctl.narrowTab?.()], [narrowTo('summary'), 'summary']);
      // Wide, then a link from another page, where the window went narrow meanwhile.
      h.ctl.resized(900);
      h.state.route = 'today';
      h.ctl.moved();
      await h.ctl.open('mtg-philips', part);
      h.ctl.resized(700);
      assert.equal(h.ctl.narrowTab?.(), tab, 'a later link, before the section is measured');
    }
  }
});

test('only what opened a tab since the last measurement is kept by the next', async () => {
  const cases = {
    'a link measured wide since': [h => h.ctl.resized(901), 'summary'],
    'a link without a part after it': [h => h.ctl.open('mtg-philips'), 'summary'],
    'a summary tab after it': [h => h.act('meeting-summary-tab', { key: 'doc:extra' }), 'summary'],
    'another meeting after it': [h => h.go('mtg-roadmap'), 'summary'],
    'a time after it': [h => h.time(), 'transcript'],
    'its meeting without a transcript': [h => h.ctl.open('mtg-sprint', 'tasks'), 'summary'],
    nothing: [() => {}, 'files'],
  };
  for (const [name, [then, want]] of Object.entries(cases)) {
    const h = panelled({ saved: { open: false } });
    h.ctl.resized(900);
    await h.ctl.open('mtg-philips', 'files');
    await then(h);
    h.ctl.resized(700);
    assert.equal(h.shows()[1], want, name);
    h.ctl.resized(900);
    h.ctl.resized(700);
    assert.equal(h.shows()[1], 'summary', `${name}: next time`);
  }
  assert.equal(panelled({ mode: 'default' }).ctl.narrowTab?.(), 'summary');
});

test('Side by side keeps the narrow tab while its folded list makes the section wide', async () => {
  const h = panelled();
  h.narrow();
  await h.narrowTab('files');
  await h.side();
  assert.equal(h.ctl.resized(900), false, 'nothing narrow shows');
  await h.act('meeting-compare', { v: '0' });
  assert.equal(h.ctl.resized(700), false);
  assert.deepEqual([h.shows()[1], h.state.meetings.narrow], ['files', narrowTo('files')]);
  // Wide once it has ended: as any change.
  await h.side();
  h.ctl.resized(900);
  await h.act('meeting-compare', { v: '0' });
  assert.deepEqual([h.ctl.resized(900), h.shows()[1]], [true, 'summary']);
});

test('using the divider keeps the tab the meeting started on, and isn’t a move', async () => {
  const h = withPlugins();
  await h.show('mtg-critique');
  assert.equal(h.shows()[0], 'transcript');
  h.ctl.dividerUsed?.();
  h.says('pod', 'Said');
  h.draw();
  assert.equal(h.shows()[0], 'transcript');
  // The next visit chooses as usual.
  await h.show('mtg-philips');
  await h.show('mtg-critique');
  h.says('pod', 'Said');
  h.draw();
  assert.equal(h.shows()[0], 'files');
});

test('once the section crosses 760 px, what shows now is read, and drawn when no field is in use', async () => {
  for (const [from, to] of [['files', 'summary'], ['summary', 'summary']]) {
    for (const used of [false, true]) {
      const focused = pageFocus();
      let field = used;
      const h = panelled({ saved: { open: true, tab: 'transcript' }, ...focused.use, canRender: () => !field, choiceFree: () => !field });
      h.narrow();
      if (from !== 'summary') await h.narrowTab(from);
      h.record('mtg-philips').revision = 'r-again';
      await h.ctl.load();
      const was = h.read();
      h.calls.render = 0;
      h.ctl.resized(900);
      await h.ctl.crossed?.();
      const what = `${from} to ${to}, a field in use: ${used}`;
      assert.deepEqual([was, h.ctl.data('mtg-philips').docs?.['short-summary']?.text], [from === 'files' ? [] : was, 'short-summary@now'], what);
      if (from !== 'files') continue;
      assert.equal(h.calls.render, used ? 0 : 1, `${what}: drawn`);
      field = false;
      await h.ctl.drawHeld();
      assert.equal(h.calls.render, 1, `${what}: drawn once`);
    }
  }
  // Nothing new to read: nothing drawn. Dropped once the person moved on.
  const h = panelled();
  await h.ctl.load();
  h.calls.render = 0;
  h.narrow();
  await h.ctl.crossed?.();
  assert.equal(h.calls.render, 0);
  let field = true;
  const gone = panelled({ canRender: () => !field, choiceFree: () => !field });
  gone.narrow();
  await gone.narrowTab('files');
  gone.ctl.resized(900);
  await gone.ctl.crossed?.();
  await gone.act('meeting-summary-tab', { key: 'doc:extra' });
  field = false;
  const draws = gone.calls.render;
  await gone.ctl.drawHeld();
  assert.equal(gone.calls.render, draws);
});

test('while a field of the panel is in use, a transcript being read again shows as it was', async () => {
  let used = false;
  const reads = [];
  const h = panelled({ saved: { tab: 'transcript' }, panelInUse: () => used, answers: { meeting_read: d => (d.part === 'transcript' ? new Promise(done => { reads.push(done); }) : { text: '# A' }) } });
  const lines = id => h.ctl.reads?.(id)?.transcript?.segments?.length;
  const n = SEGMENTS.length;
  let loading = h.ctl.load();
  await tick();
  assert.equal(lines('mtg-philips'), undefined, 'not read yet');
  reads.shift()({ segments: SEGMENTS });
  await loading;
  assert.equal(lines('mtg-philips'), n);
  h.record('mtg-philips').revision = 'r-again';
  assert.equal(lines('mtg-philips'), undefined, 'no field in use: the placeholder, as before');
  used = true;
  assert.equal(lines('mtg-philips'), n);
  assert.equal(h.ctl.data('mtg-philips').transcript, undefined, 'what has been read is as before');
  // Only that meeting's, and only while it has one to read.
  await h.go('mtg-roadmap');
  assert.equal(lines('mtg-roadmap'), undefined);
  await h.go('mtg-philips');
  const { folder } = h.record('mtg-philips').data;
  delete h.record('mtg-philips').data.folder;
  assert.equal(lines('mtg-philips'), undefined, 'its folder is gone');
  h.record('mtg-philips').data.folder = folder;
  // The new one, or why it couldn't be read, replaces it.
  loading = h.ctl.load();
  await tick();
  reads.shift()({ segments: SEGMENTS.slice(0, 2) });
  await loading;
  assert.equal(lines('mtg-philips'), 2);
  h.record('mtg-philips').revision = 'r-failed';
  loading = h.ctl.load();
  await tick();
  reads.pop()(Promise.reject(Object.assign(new Error('Gone.'), { code: 'folder_missing' })));
  await loading;
  assert.equal(h.ctl.reads?.('mtg-philips')?.transcript?.error?.code, 'folder_missing');
  // Default shows what has been read, and no more.
  const d = panelled({ mode: 'default', panelInUse: () => true });
  await d.ctl.load();
  assert.equal(d.ctl.reads?.('mtg-philips')?.transcript?.segments?.length, n);
  d.record('mtg-philips').revision = 'r-again';
  assert.equal(d.ctl.reads?.('mtg-philips')?.transcript, undefined);
});

test('what was read is drawn while the transcript search is in use in Compact, not in Default', async () => {
  for (const mode of ['compact', 'default']) {
    for (const field of ['#meeting-transcript-search', '#meetings-search', null]) {
      const h = panelled({ mode, canRender: besides => !field || field === besides });
      h.record('mtg-philips').revision = 'r-again';
      h.calls.render = 0;
      await h.ctl.load();
      assert.equal(h.calls.render, !field || (mode === 'compact' && field !== '#meetings-search') ? 1 : 0, `${mode}, ${field}`);
    }
  }
});

/** "+ Add" of the Philips sync sent with its save held: `end(refused)` lets it go. `at` says what
 *  the person does meanwhile; `free` whether nothing but the form has the focus then. */
async function addingTask({ mode = 'compact', free = true, then = async () => {} } = {}) {
  const save = later();
  const asked = [];
  const h = panelled({
    mode, answers: { task_save: () => save.promise },
    focusFree: sel => { asked.push(sel); return free; },
    renderFree: async () => { h.freed++; },
  });
  h.freed = 0;
  h.asked = asked;
  const sent = h.ctl.submit(addForm(), form({ text: 'Call Sam', owner: '' }));
  await tick();
  await then(h);
  h.calls.focus.length = 0;
  h.calls.render = 0;
  h.end = async refused => {
    if (refused) save.fail(Object.assign(new Error('no'), { code: 'io' }));
    else save.done({});
    await sent.catch(() => {});
  };
  return h;
}
const ADD_TEXT = '[data-form="meeting-task"][data-id="mtg-philips"] [name=text]';

test('the draw that ends "+ Add"’s lock waits for a press or a dialog', async () => {
  for (const refused of [false, true]) {
    const h = await addingTask();
    await h.end(refused);
    assert.deepEqual([h.freed, h.calls.render], [1, 0], `refused: ${refused}`);
  }
  // Not where its form doesn't show.
  const away = await addingTask({ then: h => h.go('mtg-roadmap') });
  await away.end(false);
  assert.deepEqual([away.freed, away.calls.render], [0, 0]);
  const d = await addingTask({ mode: 'default' });
  await d.end(false);
  assert.deepEqual([d.freed, d.calls.render], [0, 0], 'Default draws nothing more');
});

test('a finished "+ Add" takes the focus only where nothing else has it and the person hasn’t moved', async () => {
  const cases = {
    nothing: [{}, [ADD_TEXT]],
    'the focus elsewhere': [{ free: false }, []],
    'another meeting': [{ then: h => h.go('mtg-roadmap') }, []],
    'another meeting and back': [{ then: async h => { await h.go('mtg-roadmap'); await h.go('mtg-philips'); } }, []],
    'another page and back': [{ then: async h => { for (const route of ['today', 'meetings']) { h.state.route = route; h.ctl.moved(); } } }, []],
    'a panel tab': [{ then: h => h.tab('files') }, []],
    'a summary tab': [{ then: h => h.act('meeting-summary-tab', { key: 'doc:extra' }) }, []],
    'the search typed in': [{ then: async h => { h.ctl.input(inPanel({ id: 'meeting-transcript-search' })); } }, []],
    'only a tick': [{ then: async h => { h.ctl.input(inPanel({ type: 'checkbox' })); } }, [ADD_TEXT]],
    'in Default, the focus elsewhere': [{ mode: 'default', free: false }, [ADD_TEXT]],
    'in Default, another meeting': [{ mode: 'default', then: h => h.act('meeting-select', { id: 'mtg-roadmap' }) }, [ADD_TEXT]],
  };
  for (const [name, [options, want]] of Object.entries(cases)) {
    const h = await addingTask(options);
    await h.end(false);
    assert.deepEqual(h.calls.focus, want, name);
    if (name === 'nothing') assert.deepEqual(h.asked, ['[data-form="meeting-task"][data-id="mtg-philips"]'], 'the form itself counts as free');
    const no = await addingTask(options);
    await no.end(true);
    assert.deepEqual(no.calls.focus, [], `${name}, refused`);
  }
});

test('Back to the current one and Use this version move the focus to ⋯, unless the person has moved on', async () => {
  for (const action of ['doc-version-current', 'doc-use-version']) {
    const h = toolbox({ focusFree: () => true });
    await h.versions();
    await h.version(1);
    h.calls.focus.length = 0;
    await h.act(action, { doc: 'short-summary', version: '1' });
    assert.deepEqual(h.calls.focus, [MENU], action);
    const d = toolbox({ mode: 'default', focusFree: () => true });
    await d.version(1);
    await d.act(action, { doc: 'short-summary', version: '1' });
    assert.deepEqual(d.calls.focus, [], `${action}, Default`);
  }
  for (const [name, options, then] of [
    ['another version', { focusFree: () => true }, h => h.version(2)],
    ['a summary tab', { focusFree: () => true }, h => h.act('meeting-summary-tab', { key: 'doc:extra' })],
    ['another page', { focusFree: () => true }, async h => { h.state.route = 'today'; h.ctl.moved(); }],
    ['the focus elsewhere', { focusFree: () => false }, async () => {}],
  ]) {
    const save = later();
    const h = toolbox({ answers: { meeting_doc: () => save.promise }, ...options });
    await h.versions();
    await h.version(1);
    const using = h.act('doc-use-version', { doc: 'short-summary', version: '1' });
    await tick();
    await then(h);
    h.calls.focus.length = 0;
    save.done({});
    await using;
    assert.deepEqual(h.calls.focus, [], name);
  }
});

/** A numbered quote (line 3) clicked in the Philips sync's action items while its transcript is
 *  still being read. Each draw is app.js's. `fresh` are the lines draws said are shown for the
 *  first time, `finish()` lets the transcript come (or `fail`) and everything settle. */
async function numbered({ narrow = false, fail = null } = {}) {
  const transcript = later();
  let used = false;
  const h = panelled({
    saved: { tab: 'items' },
    canRender: () => !used,
    answers: { meeting_read: d => (d.part !== 'transcript' ? { text: '# A' } : d.meetingId === 'mtg-philips' ? transcript.promise : { segments: SEGMENTS }) },
    onRender: () => h.draw(),
  });
  h.fresh = [];
  h.draw = () => {
    if (h.state.route !== 'meetings') return;
    h.ctl.ensureSelection();
    const line = h.ctl.drawn();
    if (line !== null && line !== undefined) h.fresh.push(line);
  };
  h.field = value => { used = value; };
  if (narrow) {
    h.narrow();
    await h.narrowTab('items');
  }
  const asked = h.time({ line: '3' });
  await tick();
  h.calls.focus.length = 0;
  h.start = way => Promise.race([way(h), tick().then(tick)]);
  h.finish = async () => {
    if (fail) transcript.fail(fail);
    else transcript.done({ segments: SEGMENTS });
    await asked;
    await h.ctl.load();
    await tick();
  };
  h.page = async to => { h.state.route = to; h.ctl.moved(); h.draw(); };
  h.reset = async step => { step(h.ctl.panelLayout()); h.draw(); };
  h.toTranscript = async () => {
    if (h.state.meetings.selected !== 'mtg-philips') await h.go('mtg-philips');
    if (narrow) return h.narrowTab('transcript');
    if (h.shows()[0] === 'closed') await h.reopen();
    return h.tab('transcript');
  };
  return h;
}

const DROPS = [
  'a /files link', 'a link without a part', 'another meeting', 'another meeting and back', 'another page', 'another page and back', 'another view and back',
  'another panel tab', 'another tab and back', 'the panel closed and opened', 'a panel field typed in', 'opening "+ Add"', 'a person’s tasks', 'Side by side and Done', 'Reset', 'the Undo of a Reset',
];
for (const name of DROPS) {
  test(`a numbered quote still loading is dropped by ${name}, and isn’t shown later`, async () => {
    for (const narrow of [false, true]) {
      const what = narrow ? 'narrow' : 'wide';
      const h = await numbered({ narrow });
      await h.start(REPLACED[name].way);
      h.draw();
      if (h.state.route === 'meetings') assert.equal(h.state.meetings.focusLine, null, `${what}: the next draw drops it`);
      await h.finish();
      if (h.state.route !== 'meetings') await h.page('meetings');
      await h.toTranscript();
      h.draw();
      assert.deepEqual([h.state.meetings.focusLine, h.fresh, h.calls.focus.flat().includes(QUOTE)], [null, [], false], what);
    }
  });
}

test('a numbered quote still loading shows its line once it has come, once, with the focus', async () => {
  for (const narrow of [false, true]) {
    const h = await numbered({ narrow });
    h.draw();
    assert.deepEqual([h.state.meetings.focusLine, h.fresh], [3, []], 'it waits');
    if (!narrow) await h.act('meeting-summary-tab', { key: 'doc:extra' });
    h.calls.focus.length = 0;
    await h.finish();
    assert.deepEqual([h.state.meetings.focusLine, h.fresh, h.calls.focus], [3, [3], [QUOTE]], `narrow: ${narrow}`);
    h.draw();
    h.draw();
    assert.deepEqual([h.fresh, h.calls.focus], [[3], [QUOTE]], 'only once');
    // Shown: a panel tab doesn't take its highlight away, nor show it as new again.
    await (narrow ? h.narrowTab('files') : h.tab('files'));
    await h.toTranscript();
    assert.deepEqual([h.state.meetings.focusLine, h.fresh], [3, [3]]);
    // Clicked again, it is new again, and one read already is at once.
    h.calls.focus.length = 0;
    await h.time({ line: '3' });
    await h.time({ line: '5' });
    assert.deepEqual([h.fresh, h.calls.focus], [[3, 3, 5], [QUOTE, '#meeting-line-5']]);
  }
});

test('a numbered quote whose transcript comes while a field is in use waits for the next draw and takes no focus; one that can’t be read is dropped', async () => {
  for (const then of ['nothing', 'a panel tab and back']) {
    const h = await numbered();
    h.field(true);
    await h.finish();
    assert.deepEqual([h.state.meetings.focusLine, h.fresh, h.calls.focus], [3, [], []], 'nothing is drawn over the field');
    h.field(false);
    if (then !== 'nothing') for (const tab of ['files', 'transcript']) await h.tab(tab);
    h.draw();
    assert.deepEqual([h.state.meetings.focusLine, h.fresh, h.calls.focus.includes(QUOTE)], [then === 'nothing' ? 3 : null, then === 'nothing' ? [3] : [], false], then);
  }
  const h = await numbered({ fail: Object.assign(new Error('Gone.'), { code: 'folder_missing' }) });
  await h.finish();
  h.draw();
  assert.deepEqual([h.state.meetings.focusLine, h.fresh, h.calls.focus], [null, [], []]);
});

test('a task quote’s line is new on the draw that shows it alone, and Default says no line is new', async () => {
  const h = await quoting('loading');
  const fresh = [];
  h.draw = () => { h.ctl.ensureSelection(); fresh.push(h.ctl.drawn()); };
  h.draw();
  assert.deepEqual(fresh, [null]);
  await h.finish();
  h.draw();
  assert.deepEqual(fresh.filter(x => x !== null), [3]);
  const d = panelled({ mode: 'default', view: { pane: 'notes' } });
  await d.ctl.load();
  await d.time();
  d.ctl.ensureSelection();
  assert.deepEqual([d.state.meetings.focusLine, d.ctl.drawn()], [3, null]);
  // It stays there through choices, as it always did.
  await d.act('meeting-select', { id: 'mtg-philips' });
  d.ctl.moved();
  d.ctl.ensureSelection();
  assert.equal(d.state.meetings.focusLine, 3);
});

test('Make notes with a plugin template shows From <plugin> and sends its full id', async () => {
  const s = snapshot();
  s.noteTemplates = [...s.noteTemplates, ...JSON.parse(readFileSync(new URL('./fixtures/contract/plugin-templates.json', import.meta.url), 'utf8')).noteTemplates];
  const { ctl, calls } = harness({ s });
  await ctl.handle('meeting-make-notes', control({ id: 'mtg-roadmap' }));
  const dialog = calls.modals.at(-1);
  assert.match(dialog.body, /value="plugin\.people\.feedback"[^]*?From People templates/);
  await dialog.onSubmit(form({ template: 'plugin.people.feedback' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', { meetingId: 'mtg-roadmap', templateId: 'plugin.people.feedback', wishes: '', findTasks: false, remember: false }]);
});
