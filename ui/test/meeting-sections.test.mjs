// Default's Meetings page: the original sections (list, Notes, Transcript, Tasks, Files), drawn by
// view-meeting-sections.js and view-meeting-tasks.js over the fixture meetings (`withMeetings`).
// Choosing the page for a view, navigation and clicks are the controller's.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { buildSnapshot, meetingContract, meetingFolders, withMeetings } from './fixtures/workspace-fixture.mjs';
import { MEETING_SECTIONS, callOfMeeting, meetingItems, newMeetingsView } from '../workspace/meetings-model.js';
import { activateTab, normalizeDock, setCollapsed } from '../workspace/dock-model.js';
import { MEETING_SECTIONS_DOCK, meetingSections, minutesLine } from '../workspace/view-meeting-sections.js';

const NOW = Date.UTC(2026, 10, 18, 15, 20);
const FOLDERS = meetingFolders(NOW);
const snapshot = () => withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
const reads = id => ({
  transcript: FOLDERS[id] ? { segments: FOLDERS[id].segments } : undefined,
  files: FOLDERS[id] ? { files: FOLDERS[id].files } : undefined,
  docs: Object.fromEntries(Object.entries(FOLDERS[id]?.docs || {}).map(([doc, text]) => [doc, { text }])),
});
/** The page showing meeting `selected`; `view` is the rest of the page's state, `extra` of the context. */
const draw = (s, selected, view = {}, extra = {}) => meetingSections(s, { state: { meetings: { ...newMeetingsView(), selected, ...view } }, now: NOW, banners: '', reads, ...extra });
/** The same meetings, with Todoist (a fake) as the active task provider. */
function withProvider(s) {
  s.taskProvider = { active: 'plugin:todoist', name: 'Todoist' };
  for (const r of s.records) if (r.kind === 'commitment') r.data.provider = 'plugin:todoist';
  return s;
}
const TODOIST = { taskTarget: { label: 'Todoist' } };
const task = (s, id) => s.records.find(r => r.kind === 'commitment' && r.id === id);
const count = (html, re) => (html.match(re) || []).length;
const headOf = html => html.match(/<header class="ws-mtg-head"[^]*?<\/header>/)?.[0] || '';
const menuOf = (html, id) => html.match(new RegExp(`<details class="ws-menu[^"]*" data-menu="${id}"[^]*?</details>`))?.[0] || '';
const rowFor = (html, id) => html.split(/<div class="ws-mtg-trow(?=[" ])/).slice(1).find(x => x.includes(`data-id="${id}"`)) || '';

test('the dock is the original one: the list and four meeting sections, under version 1', () => {
  assert.deepEqual(MEETING_SECTIONS, ['notes', 'transcript', 'tasks', 'files']);
  assert.deepEqual(MEETING_SECTIONS_DOCK, {
    title: 'Meetings',
    tabs: {
      'mtg-list': { title: 'Meetings', icon: 'meetings', min: 260, w: 340, pin: 'meetings', pinTitle: 'From your meetings' },
      'mtg-notes': { title: 'Notes', icon: 'note', min: 340, w: 760 },
      'mtg-transcript': { title: 'Transcript', icon: 'transcript', min: 320, w: 520 },
      'mtg-tasks': { title: 'Tasks', icon: 'tasks', min: 300, w: 420 },
      'mtg-files': { title: 'Files', icon: 'folder', min: 300, w: 420 },
    },
    initial: [['mtg-list'], ['mtg-notes', 'mtg-transcript', 'mtg-tasks', 'mtg-files']],
  });
  assert.deepEqual(Object.keys(MEETING_SECTIONS_DOCK.tabs), ['mtg-list', 'mtg-notes', 'mtg-transcript', 'mtg-tasks', 'mtg-files']);
  assert.equal('version' in MEETING_SECTIONS_DOCK, false);
});

test('a ready meeting shows the faces, its ⋯ and Review while Tasks is out of view; no strip, no column', () => {
  const s = snapshot();
  const html = draw(s, 'mtg-philips');
  const head = headOf(html);
  assert.match(head, /<summary class="ws-mtg-stack-sum" aria-label="\d+ people" title="Who was invited"><span class="ws-mtg-faces">/);
  assert.match(menuOf(html, 'people-mtg-philips'), /data-action="meeting-tab" data-tab="tasks">\d+ tasks?</, 'a person’s tasks open the Tasks section');
  assert.match(head, /data-action="meeting-tab"[^>]*data-tab="tasks"[^>]*>[^]*?Review 2 tasks/);
  assert.match(head, /data-menu="meeting-mtg-philips"/, '⋯ is in the header');
  assert.match(html, /data-action="dock-tab"[^>]*data-tab="mtg-tasks"[^>]*>[^]*?<span class="ws-tab-count">2<\/span>/);
  assert.equal(count(html, /class="ws-mtg-top"/g), 1, 'the header shows once');
  for (const pane of [null, ...MEETING_SECTIONS]) assert.doesNotMatch(draw(s, 'mtg-philips', { pane }), /ws-mtg-strip|ws-mtg-items|meeting-pane/, String(pane));
  assert.doesNotMatch(draw(s, 'mtg-philips', { pane: 'tasks' }), /Review 2 tasks/, 'Tasks is in view');
});

test('the designed layout shows the section chosen; a stored one decides for itself, also side by side', () => {
  const s = snapshot();
  const shown = (pane, extra) => [...draw(s, 'mtg-philips', { pane }, extra).matchAll(/data-panel="(\w+)"/g)].map(m => m[1]);
  for (const pane of MEETING_SECTIONS) assert.deepEqual(shown(pane), [pane]);
  for (const pane of [null, 'summary', 'nope']) assert.deepEqual(shown(pane), ['notes'], String(pane));
  const designed = normalizeDock(MEETING_SECTIONS_DOCK, null);
  assert.deepEqual(shown('notes', { dock: { layouts: { meetings: activateTab(designed, 'mtg-files') } } }), ['files']);
  const beside = normalizeDock(MEETING_SECTIONS_DOCK, { panes: [{ id: 'p1', tabs: ['mtg-list'] }, { id: 'p2', tabs: ['mtg-notes', 'mtg-files'] }, { id: 'p3', tabs: ['mtg-transcript', 'mtg-tasks'], active: 'mtg-tasks' }] });
  const html = draw(s, 'mtg-philips', {}, { banners: '<div class="ws-banner">Offline</div>', dock: { layouts: { meetings: beside } } });
  assert.deepEqual([...html.matchAll(/data-panel="(\w+)"/g)].map(m => m[1]), ['notes', 'tasks']);
  assert.equal(count(html, /<div class="ws-mtg-top"><div class="ws-banner">Offline<\/div><div class="ws-mtg-meeting"/g), 1, 'once, over the first');
  assert.doesNotMatch(headOf(html), /Review 2 tasks/, 'Tasks is in view');
  // Every meeting section collapsed: the banners go over the list, without the meeting's header.
  const folded = setCollapsed(designed, MEETING_SECTIONS_DOCK, 'mtg-notes', true).layout;
  const listOnly = draw(s, 'mtg-philips', {}, { banners: '<div class="ws-banner">Offline</div>', dock: { layouts: { meetings: folded } } });
  assert.match(listOnly, /<div class="ws-mtg-top"><div class="ws-banner">Offline<\/div><\/div>/);
});

test('Compact’s Meetings settings change nothing', () => {
  for (const id of ['mtg-philips', 'mtg-roadmap', 'mtg-sprint']) {
    for (const pane of [null, ...MEETING_SECTIONS]) {
      const plain = draw(snapshot(), id, { pane });
      for (const settings of [
        ...['summary', 'transcript', 'notes', 'files', 'tasks'].map(openOn => ({ openOn })),
        { actionItems: true }, { actionItems: false }, { summaryTabs: [] }, { summaryTabs: ['short-summary', 'plugin:pod'] },
      ]) {
        const s = snapshot();
        Object.assign(s.settings.meetings, settings);
        assert.equal(draw(s, id, { pane }), plain, `${id} ${pane} ${JSON.stringify(settings)}`);
      }
    }
  }
});

test('Tasks with Local: Accept, Accept all and the status choice, in the original rows', () => {
  const html = draw(snapshot(), 'mtg-philips', { pane: 'tasks' }, { taskTarget: { label: 'Tasks' } });
  assert.match(html, /<h3>2 to review<\/h3><small>· 1 on the board<\/small>/);
  assert.match(html, /data-action="meeting-tasks-accept"[^>]*data-id="mtg-philips"[^>]*>[^]*?<span>Accept all 2<\/span>/);
  assert.deepEqual([...html.matchAll(/data-action="task-accept"[^>]*data-id="([\w-]+)"/g)].map(m => m[1]), ['task-endpoint', 'task-pilot-list']);
  assert.match(rowFor(html, 'task-legal-req'), /data-action="task-status" data-id="task-legal-req"/);
  assert.equal(count(html, /data-action="task-status"/g), 1, 'the accepted task only');
  assert.match(rowFor(html, 'task-pilot-list'), /ws-mtg-chip-warn[^]*?Check owner/);
  assert.match(rowFor(html, 'task-endpoint'), /data-action="task-due-pick"[^]*data-action="meeting-goto-line"/);
  assert.match(html, /data-form="meeting-task" data-id="mtg-philips"/);
});

test('Tasks with a provider: Add N to its name and a done box on each accepted task, no status choice', () => {
  const s = withProvider(snapshot());
  const html = draw(s, 'mtg-philips', { pane: 'tasks' }, TODOIST);
  assert.match(html, /data-action="meeting-tasks-accept"[^>]*data-id="mtg-philips"[^>]*>[^]*?<span>Add 2 to Todoist<\/span>/);
  assert.doesNotMatch(html, /Accept all/);
  assert.equal(count(html, /data-action="task-accept"/g), 2);
  assert.doesNotMatch(html, /data-action="task-status"/);
  task(s, 'task-endpoint').data.status = 'doing';
  Object.assign(task(s, 'task-pilot-list').data, { status: 'done', done: true });
  const accepted = draw(s, 'mtg-philips', { pane: 'tasks' }, TODOIST);
  for (const id of ['task-endpoint', 'task-legal-req']) assert.match(rowFor(accepted, id), new RegExp(`data-action="task-done" data-id="${id}" aria-label="Mark as done`), id);
  assert.match(rowFor(accepted, 'task-pilot-list'), /data-action="task-done" data-id="task-pilot-list" checked aria-label="Reopen/);
  assert.doesNotMatch(accepted, /data-action="task-status"|data-action="meeting-tasks-accept"/);
  // A provider that happens to be called Tasks is still a provider.
  const named = draw(withProvider(snapshot()), 'mtg-philips', { pane: 'tasks' }, { taskTarget: { label: 'Tasks' } });
  assert.match(named, /Add 2 to Tasks/);
  assert.doesNotMatch(named, /data-action="task-status"/);
});

test('a provider’s rows to review have no done box and accepted rows have one; Local’s rows all have one', () => {
  const rows = ['task-endpoint', 'task-legal-req', 'task-pilot-list'];
  const boxes = (s, id, extra) => {
    const row = rowFor(draw(s, 'mtg-philips', { pane: 'tasks' }, extra), id);
    assert.ok(row, id);
    return { actions: count(row, /data-action="task-done"/g), checkboxes: count(row, /type="checkbox"/g), ticked: count(row, /type="checkbox"[^>]* checked/g) };
  };
  const none = { actions: 0, checkboxes: 0, ticked: 0 };
  const open = { actions: 1, checkboxes: 1, ticked: 0 };
  const ticked = { ...open, ticked: 1 };
  for (const [extra, make, review] of [[TODOIST, () => withProvider(snapshot()), none], [{ taskTarget: { label: 'Tasks' } }, snapshot, open]]) {
    for (const id of rows) {
      for (const [status, want] of [['review', review], ['todo', open], ['doing', open], ['waiting', open], ['done', ticked]]) {
        const s = make();
        Object.assign(task(s, id).data, { status, done: status === 'done' });
        assert.deepEqual(boxes(s, id, extra), want, `${extra.taskTarget.label} ${id} ${status}`);
      }
    }
  }
});

test('only the active provider’s tasks show or count, with Todoist and with Local', () => {
  const TODO = 'plugin:todoist';
  const LOCAL = { taskTarget: { label: 'Tasks' } };
  // Each provider has its own tasks for the meeting; `other` adds the inactive one's: one accepted,
  // one to review, one done, and a copy of an active task with the same words, line and owner.
  const make = (active, other) => {
    const s = snapshot();
    if (active !== 'local') withProvider(s);
    if (!other) return s;
    const inactive = active === 'local' ? TODO : 'local';
    const add = (id, from, extra) => {
      const src = task(s, from);
      const data = { ...src.data, ...extra };
      if (inactive === 'local') delete data.provider; else data.provider = inactive;
      s.records.push({ ...src, id, data });
    };
    add('other-accepted', 'task-legal-req', { text: 'Only the other provider has this' });
    add('other-review', 'task-endpoint', { text: 'Other to review' });
    add('other-done', 'task-legal-req', { text: 'Other done', status: 'done', done: true });
    add('other-copy', 'task-legal-req', {});
    // Also for a meeting without a transcript, and one whose only task to review is the other's.
    add('other-alone', 'task-legal-req', { text: 'Other alone', meetingId: 'mtg-northwind' });
    add('other-roadmap', 'task-endpoint', { text: 'Other roadmap', meetingId: 'mtg-roadmap' });
    return s;
  };
  for (const [active, extra] of [[TODO, TODOIST], ['local', LOCAL]]) {
    for (const id of ['mtg-philips', 'mtg-northwind', 'mtg-roadmap']) {
      // Every section, and the list with its days folded (their dot counts tasks to review).
      const folded = Object.fromEntries([-2, -1, 0, 1].map(d => [new Date(NOW + d * 86_400_000).toISOString().slice(0, 10), true]));
      for (const view of [...MEETING_SECTIONS.map(pane => ({ pane })), { folded }]) {
        assert.equal(draw(make(active, true), id, view, extra), draw(make(active, false), id, view, extra), `${active} ${id} ${JSON.stringify(view)}`);
      }
    }
    const s = make(active, true);
    const tasks = draw(s, 'mtg-philips', { pane: 'tasks' }, extra);
    assert.deepEqual([...tasks.matchAll(/ws-mtg-trow-title" data-action="task-open-today" data-id="([\w-]+)"/g)].map(m => m[1]), ['task-endpoint', 'task-pilot-list', 'task-legal-req'], active);
    assert.match(tasks, /<h3>2 to review<\/h3><small>· 1 on the board<\/small>/);
    assert.equal(count(tasks, /data-action="task-status"/g), active === 'local' ? 1 : 0);
    assert.match(tasks, active === 'local' ? /Accept all 2</ : /Add 2 to Todoist</);
    const notes = draw(s, 'mtg-philips', {}, extra);
    assert.match(headOf(notes), /Review 2 tasks/);
    assert.match(notes, /data-tab="mtg-tasks"[^>]*>[^]*?<span class="ws-tab-count">2<\/span>/);
    assert.match(notes, /2 to review<\/span>/, 'its row in the list');
    // Priya owns one task; the copies would make it three.
    assert.match(menuOf(notes, 'people-mtg-philips'), /Priya Natarajan<\/strong>[^]*?data-tab="tasks">1 task</);
    assert.equal(count(draw(s, 'mtg-philips', { pane: 'transcript' }, extra), /class="ws-mtg-line-task"/g), 3, 'one per task on its line');
    const roadmap = draw(s, 'mtg-roadmap', {}, extra);
    assert.doesNotMatch(headOf(roadmap), /Review/);
    assert.doesNotMatch(roadmap, /ws-tab-count/);
  }
});

test('before a transcript: the explainer with the meeting’s tasks, and other open sections wait', () => {
  const s = snapshot();
  const designed = draw(s, 'mtg-sprint');
  assert.match(designed, /<div class="ws-mtg-panel-alone">[^]*Teams is still preparing the transcript[^]*<section class="ws-mtg-tasks ws-mtg-tasks-alone">/);
  assert.doesNotMatch(designed, /Tasks come from the notes|ws-tab-count/);
  const beside = normalizeDock(MEETING_SECTIONS_DOCK, { panes: [{ id: 'p1', tabs: ['mtg-list'] }, { id: 'p2', tabs: ['mtg-notes', 'mtg-files'] }, { id: 'p3', tabs: ['mtg-transcript', 'mtg-tasks'] }] });
  const html = draw(s, 'mtg-sprint', {}, { dock: { layouts: { meetings: beside } } });
  assert.equal(count(html, /class="ws-mtg-panel-alone"/g), 1);
  assert.equal(count(html, /ws-mtg-wait">Nothing here until the meeting has a transcript\.</g), 1);
});

test('a plugin’s minutes are folded into one line of at most 300 characters', () => {
  assert.equal(minutesLine('a\n\n  b'), 'a b');
  assert.equal(minutesLine('  a\t b \n'), 'a b');
  assert.equal(minutesLine('x'.repeat(300)), 'x'.repeat(300));
  const cut = minutesLine('x'.repeat(301));
  assert.equal(cut.length, 300);
  assert.equal(cut, `${'x'.repeat(299)}…`);
});

test('during a notes run every item a plugin gives has its own line, escaped', () => {
  const s = snapshot();
  const call = callOfMeeting(meetingItems(s, NOW).find(m => m.id === 'mtg-philips')).name;
  const evil = '<img onerror=x>';
  const callSlots = [
    { plugin: 'pod', pluginName: evil, call, header: ['Chip'], menu: ['Save…'], minutes: ['# Not drawn', 'Nor drawn'], lines: ['First\n\n  item', `Second ${evil}`] },
    { plugin: 'other', pluginName: 'Other', call: 'another-folder', header: ['Not this one'], menu: ['Nope'], minutes: ['Nor this'], lines: ['Nor this'] },
  ];
  assert.doesNotMatch(draw(s, 'mtg-philips', {}, { callSlots }), /ws-mtg-plugin-line/, 'only while notes are made');
  const job = meetingContract().job;
  s.jobs.push({ ...job, id: 'job-philips', payload: { ...job.payload, meetingId: 'mtg-philips' } });
  const html = draw(s, 'mtg-philips', {}, { callSlots });
  assert.deepEqual([...html.matchAll(/<p class="ws-mtg-plugin-line" title="([^"]*)">[^]*?<span>([^<]*)<\/span><\/p>/g)].map(m => [m[1], m[2]]), [
    ['&lt;img onerror=x&gt;', 'First item'], ['&lt;img onerror=x&gt;', 'Second &lt;img onerror=x&gt;'],
  ]);
  assert.match(html, /ws-mtg-plugin-chip" title="&lt;img onerror=x&gt;: Chip"/);
  assert.match(html, /data-action="plugin-call-menu" data-plugin-id="pod" data-index="0"/);
  assert.doesNotMatch(html, /<img onerror|Not this one|Nope|Nor this|Not drawn|Nor drawn/);
  // Without lines there is nothing to draw: minutes never stand in for them.
  for (const lines of [[], undefined]) assert.doesNotMatch(draw(s, 'mtg-philips', {}, { callSlots: [{ ...callSlots[0], lines }] }), /ws-mtg-plugin-line|drawn/);
});

test('a failed meeting has exactly one Try again, and the original Make notes card', () => {
  const s = snapshot();
  const job = meetingContract().job;
  s.jobs.push({ ...job, id: 'job-critique', state: 'failed', payload: { ...job.payload, meetingId: 'mtg-critique', templateId: 'meeting-notes', wishes: 'Only the decisions', findTasks: false } });
  const html = draw(s, 'mtg-critique');
  assert.equal(count(html, /<span>Try again<\/span>/g), 1);
  assert.match(html, /ws-mtg-run-failed[^]*?data-action="meeting-retry"[^>]*data-id="mtg-critique"/);
  for (const page of [html, draw(s, 'mtg-roadmap')]) {
    assert.match(page, /<form class="ws-card ws-mtg-make" data-form="meeting-notes"[^]*?Make notes from this transcript[^]*?<fieldset class="ws-tpl-options">[^]*?<footer class="ws-card-footer ws-mtg-make-foot">[^]*?Settings › AI<\/button>[^]*?ws-btn-magic[^]*?<span>Make notes<\/span>/);
    assert.doesNotMatch(page, /ws-mtg-nosummary|More options…|Settings › Claude/);
  }
});

test('text from outside is escaped: a task, its owner and the provider’s name', () => {
  const evil = '<img onerror=x>';
  const s = withProvider(snapshot());
  Object.assign(task(s, 'task-endpoint').data, { text: evil, quote: evil, line: null });
  Object.assign(task(s, 'task-legal-req').data, { text: evil, owner: 'x@example.test', ownerName: evil });
  const html = draw(s, 'mtg-philips', { pane: 'tasks' }, { taskTarget: { label: evil } });
  assert.doesNotMatch(html, /<img onerror/);
  assert.match(html, /ws-mtg-trow-title"[^>]*>&lt;img onerror=x&gt;</);
  assert.match(html, /Add 2 to &lt;img onerror=x&gt;/);
  const none = draw(s, 'mtg-philips');
  assert.doesNotMatch(none, /<img onerror/);
});

/** Notes while a document is edited, and what sits around it: a name → what the state holds (the
 *  edit's fields, the meeting record's, a running job's kind, the view's). */
const EDIT_STATES = {
  editing: { edit: {} },
  conflict: { edit: { conflict: { text: '# Theirs <i>', version: 2, rev: 2 } } },
  'your earlier edit': { edit: { mine: '# Earlier <i>' } },
  'editing, with the last save and notes run failed': { edit: {}, record: { saveError: { code: 'offline', message: 'You’re offline.' }, notesError: { code: 'timeout', message: 'Claude took too long.' } } },
  'the last save and notes run failed': { record: { saveError: { code: 'offline', message: 'You’re offline.' }, notesError: { code: 'timeout', message: 'Claude took too long.' } } },
  'a notes run hides both failures': { job: 'meeting_notes', record: { saveError: { code: 'offline', message: 'You’re offline.' }, notesError: { code: 'timeout', message: 'Claude took too long.' } } },
  'the edited document is gone': { edit: { docId: 'gone' } },
  'an earlier version': { view: { version: { 'mtg-philips:meeting-notes': 1 } } },
};
/** Default's Notes in state `name`, from its panel on. */
function notesIn(name) {
  const { edit, record = {}, job, view = {} } = EDIT_STATES[name];
  const s = snapshot();
  const rec = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  Object.assign(rec.data, record, { docs: rec.data.docs.map(d => (d.id === 'meeting-notes' ? { ...d, version: 2, versions: [{ version: 1, at: 1 }] } : d)) });
  if (job) s.jobs.push({ ...meetingContract().job, kind: job, payload: { ...meetingContract().job.payload, meetingId: 'mtg-philips' } });
  const editing = edit ? { meetingId: 'mtg-philips', docId: 'meeting-notes', name: 'Not shown in Default', version: 1, rev: 1, draft: '# Mine <b>&', original: '# Old', conflict: null, mine: null, ...edit } : null;
  const docs = { 'meeting-notes': { text: '## Notes' }, 'meeting-notes@1': { text: '## Earlier notes' } };
  return draw(s, 'mtg-philips', { pane: 'notes', editing, ...view }, { reads: () => ({ docs }) }).match(/<div class="ws-mtg-detail"[^]*$/)[0];
}

test('Notes is drawn exactly as before Compact edited in place: editing, its conflict and earlier edit, the failures and an earlier version', () => {
  // What the code at c16c294, before that change, draws for these states.
  const before = JSON.parse(readFileSync(new URL('./fixtures/default-notes-editing.json', import.meta.url), 'utf8'));
  assert.deepEqual(Object.keys(before), Object.keys(EDIT_STATES));
  for (const name of Object.keys(EDIT_STATES)) assert.equal(notesIn(name), before[name], name);
});

test('a transcript line takes no focus of its own, as before Compact’s do', () => {
  const html = draw(snapshot(), 'mtg-philips', { pane: 'transcript' });
  assert.match(html, /id="meeting-line-3" data-line="3">/);
});

test('the header is drawn exactly as before Compact shared its faces and people popover', () => {
  // What the code at 798c67d draws, with a person's tasks link and without a transcript.
  const before = JSON.parse(readFileSync(new URL('./fixtures/default-meeting-header.json', import.meta.url), 'utf8'));
  assert.deepEqual(Object.keys(before), ['mtg-philips', 'mtg-northwind']);
  for (const id of Object.keys(before)) assert.equal(headOf(draw(snapshot(), id)), before[id], id);
});
