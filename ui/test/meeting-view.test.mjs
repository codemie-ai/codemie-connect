// The meeting section's pure rules (spec "The strip", "Summary tabs", "The action items column"):
// which summary tabs a meeting shows (its pins, else its own documents, with the fallbacks for a
// deleted template, an off plugin or no document at all), the shown tab, the strip's one primary
// action, an action item's owner line and default ticks, the To review / In Tasks split, and the
// local task target; and Compact's meeting section as drawn: editing in place, the document tools
// and the side panel. Checked against the fixture meetings
// (`withMeetings`) through `meetingContext`, as the real page builds it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { buildSnapshot, meetingFolders, withMeetings } from './fixtures/workspace-fixture.mjs';
import { callOfMeeting, comparedDocs, meetingItems, newMeetingsView, rulesOf, tasksByMeeting } from '../workspace/meetings-model.js';
import { editorPane, meetingContext, notesTab, summaryPane } from '../workspace/view-meeting-tabs.js';
import { meetings, MEETINGS_DOCK } from '../workspace/view-meetings.js';
import { MEETING_SECTIONS_DOCK, meetingSections } from '../workspace/view-meeting-sections.js';
import { activateTab, normalizeDock, setCollapsed } from '../workspace/dock-model.js';
import { meOf, newTasksView } from '../workspace/tasks-model.js';
import {
  defaultTicks, foldsItems, itemsOf, ownerLine, pinsOf, shortName, shownTab, stripPrimary, summaryTabs,
} from '../workspace/meeting-view-model.js';
import { activeTaskTarget, addedLine, localTaskTarget, providerTaskTarget } from '../workspace/task-target.js';

const NOW = Date.UTC(2026, 10, 18, 15, 20);
const snapshot = () => withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);

/** One meeting's context, the way the page builds it (`view-meetings.js`'s `pageOf`), without a
 *  DOM: `reads` answers nothing (no transcript read), tasks and rules from the snapshot. */
function mcOf(s, id) {
  const m = meetingItems(s, NOW).find(x => x.id === id);
  return meetingContext({ s, reads: () => ({}), tasksBy: tasksByMeeting(s), rules: rulesOf(s) }, m);
}
const keys = tabs => tabs.map(t => t.key);

test('with nothing pinned the tabs are the documents, main first', () => {
  const s = snapshot();
  const mc = mcOf(s, 'mtg-philips');
  const { tabs, more } = summaryTabs(s, mc);
  assert.deepEqual(keys(tabs), ['doc:meeting-notes', 'doc:short-summary']);
  assert.deepEqual(more, []);
  assert.equal(tabs[0].doc?.id, 'meeting-notes');
  assert.equal(tabs[0].kind, 'doc');
});

test('a meeting without documents gets one tab for the template it would use', () => {
  const s = snapshot();
  const mc = mcOf(s, 'mtg-roadmap');
  const { tabs, more } = summaryTabs(s, mc);
  assert.deepEqual(tabs, [{ key: 'tpl:meeting-notes', label: 'Meeting notes', kind: 'template', templateId: 'meeting-notes', doc: null, pluginId: null, text: null }]);
  assert.deepEqual(more, []);
});

test('pins come first in order, unpinned documents follow, past four under More', () => {
  const s = snapshot();
  s.settings.meetings.summaryTabs = ['short-summary', 'plugin:pod', 'meeting-notes'];
  const meeting = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  const extra = [1, 2, 3, 4, 5].map(n => ({
    id: `extra-${n}`, name: `Extra ${n}`, template: `extra-${n}`, file: `notes.extra-${n}.md`,
    auto: false, createdAt: 0, updatedAt: 0, rev: 1, version: 1, versions: [], wishes: null,
  }));
  meeting.data = { ...meeting.data, docs: [...meeting.data.docs, ...extra] };
  const mc = mcOf(s, 'mtg-philips');
  const plugins = [{ id: 'pod', name: 'Podervianskyi' }];
  const { tabs, more } = summaryTabs(s, mc, { plugins });
  assert.deepEqual(keys(tabs), ['tpl:short-summary', 'plugin:pod', 'tpl:meeting-notes', 'doc:extra-1']);
  assert.ok(more.length > 0, 'the rest sit under More');
  assert.deepEqual(keys(more), ['doc:extra-2', 'doc:extra-3', 'doc:extra-4', 'doc:extra-5']);
});

test('a deleted template or an off plugin is not a tab', () => {
  const s = snapshot();
  s.settings.meetings.summaryTabs = ['deleted-template', 'plugin:off', 'short-summary'];
  const plugins = [{ id: 'on-plugin', name: 'On' }];
  assert.deepEqual(pinsOf(s, plugins), ['short-summary']);
  const mc = mcOf(s, 'mtg-philips');
  const { tabs } = summaryTabs(s, mc, { plugins });
  assert.deepEqual(keys(tabs), ['tpl:short-summary', 'doc:meeting-notes']);
});

test('the shown tab is the chosen one, else the first with a summary', () => {
  const s = snapshot();
  const mc = mcOf(s, 'mtg-philips');
  const { tabs, more } = summaryTabs(s, mc);
  assert.equal(shownTab(tabs, more, 'doc:short-summary').key, 'doc:short-summary');
  assert.equal(shownTab(tabs, more, 'unknown-key').key, 'doc:meeting-notes');
  assert.equal(shownTab(tabs, more, null).key, 'doc:meeting-notes');
});

test('the primary follows the tab', () => {
  const s = snapshot();
  const philips = mcOf(s, 'mtg-philips');
  const docTab = summaryTabs(s, philips).tabs[0];
  assert.deepEqual(stripPrimary(philips, docTab), { kind: 'copy', label: 'Copy' });

  const roadmap = mcOf(s, 'mtg-roadmap');
  const tplTab = summaryTabs(s, roadmap).tabs[0];
  assert.deepEqual(stripPrimary(roadmap, tplTab), { kind: 'make', label: 'Make Meeting notes' });
  assert.deepEqual(stripPrimary(roadmap, tplTab, { runningTemplateId: 'meeting-notes' }), { kind: 'writing', label: 'Writing Meeting notes…' });
  assert.deepEqual(stripPrimary(roadmap, tplTab, { failedTemplateId: 'meeting-notes' }), { kind: 'retry', label: 'Try again' });

  // mtg-sprint is still waiting for Teams: no transcript yet, so no "Make" either.
  const sprint = mcOf(s, 'mtg-sprint');
  const sprintTab = summaryTabs(s, sprint).tabs[0];
  assert.deepEqual(stripPrimary(sprint, sprintTab), { kind: 'none', label: '' });

  const pluginTab = { key: 'plugin:pod', label: 'Podervianskyi', kind: 'plugin', templateId: null, doc: null, pluginId: 'pod', text: 'Informal summary' };
  assert.deepEqual(stripPrimary(philips, pluginTab), { kind: 'copy', label: 'Copy' });
  assert.deepEqual(stripPrimary(philips, { ...pluginTab, text: null }), { kind: 'none', label: '' });
});

test('a pinned plugin with minutes is a tab with its text and Copy; without minutes it says so', () => {
  const s = snapshot();
  s.settings.meetings.summaryTabs = ['plugin:pod'];
  const mc = mcOf(s, 'mtg-philips');
  const plugins = [{ id: 'pod', name: 'Podervianskyi' }];
  const call = callOfMeeting(mc.m);
  const withMinutes = [{ plugin: 'pod', pluginName: 'Podervianskyi', call: call.name, header: [], menu: [], minutes: ['Informal summary', 'More'], lines: ['Informal summary', 'More'] }];
  const tab = summaryTabs(s, mc, { plugins, slots: withMinutes }).tabs[0];
  assert.equal(tab.key, 'plugin:pod');
  assert.equal(tab.text, 'Informal summary\n\nMore');
  assert.deepEqual(stripPrimary(mc, tab), { kind: 'copy', label: 'Copy' });

  const withoutMinutes = [{ ...withMinutes[0], minutes: [], lines: [] }];
  const empty = summaryTabs(s, mc, { plugins, slots: withoutMinutes }).tabs[0];
  assert.equal(empty.text, null, 'no minutes: nothing to show or copy');
  assert.deepEqual(stripPrimary(mc, empty), { kind: 'none', label: '' });
});

test('a short name is the first name and the last initial', () => {
  assert.equal(shortName('Vermeer, Jeroen'), 'Jeroen V.');
  assert.equal(shortName('Anouk de Vries'), 'Anouk V.');
});

test('owner lines and default ticks', () => {
  const s = snapshot();
  const mc = mcOf(s, 'mtg-philips');
  const me = meOf(s);
  const endpoint = mc.tasks.find(t => t.id === 'task-endpoint');
  const pilotList = mc.tasks.find(t => t.id === 'task-pilot-list');
  assert.deepEqual(defaultTicks(mc.review, me), ['task-endpoint']);
  assert.equal(ownerLine(endpoint, me, 'UTC'), 'you · no date');
  assert.equal(ownerLine(pilotList, me, 'UTC'), 'Sam O. · not sure of the owner');
});

test('itemsOf splits To review (by transcript line) from the board', () => {
  const s = snapshot();
  const mc = mcOf(s, 'mtg-philips');
  const { toAdd, inTasks } = itemsOf(mc);
  assert.deepEqual(toAdd.map(t => t.id), ['task-endpoint', 'task-pilot-list']);
  assert.deepEqual(inTasks.map(t => t.id), ['task-legal-req']);
});

test('the local task target moves to todo, undoes through one task_withdraw, and reports a failure per task', async () => {
  const calls = [];
  const withdrawn = [];
  const target = localTaskTarget({
    moveTask: async (id, status, opts) => {
      calls.push([id, status, opts]);
      if (id === 'bad') throw new Error('nope');
    },
    withdraw: async ids => { withdrawn.push(ids); return { done: ids.length, failed: 0 }; },
  });
  assert.equal(target.label, 'Tasks');
  const added = await target.add(['task-endpoint', 'bad']);
  assert.deepEqual(added, { done: ['task-endpoint'], failed: [{ id: 'bad', message: 'nope' }] });
  assert.deepEqual(calls[0], ['task-endpoint', 'todo', { log: 'Accepted from review' }]);
  const undone = await target.undo(['task-endpoint']);
  assert.deepEqual(undone, { done: ['task-endpoint'], failed: [] });
  assert.deepEqual(withdrawn, [['task-endpoint']]);
  assert.equal(calls.length, 2, 'Undo moves nothing itself');
});

test('providerTaskTarget labels the column with the provider and undoes with one task_withdraw', async () => {
  const moved = [];
  const withdrawn = [];
  let answer = ids => ({ done: ids.length, failed: 0 });
  const target = providerTaskTarget({
    label: 'Todoist',
    moveTask: async (id, status, opts) => { moved.push([id, status, opts]); },
    withdraw: async ids => { withdrawn.push(ids); return answer(ids); },
  });
  assert.equal(target.label, 'Todoist');
  assert.deepEqual(await target.add(['a', 'b']), { done: ['a', 'b'], failed: [] });
  assert.deepEqual(moved, [['a', 'todo', { log: 'Accepted from review' }], ['b', 'todo', { log: 'Accepted from review' }]]);
  assert.deepEqual(await target.undo(['a', 'b']), { done: ['a', 'b'], failed: [] });
  assert.deepEqual(withdrawn, [['a', 'b']], 'one task_withdraw for the whole add');
  // Native answers counts: with a failure, the snapshot after the call says which went back
  // (in review) and which stayed sent, so exactly those keep Undo.
  answer = () => ({ done: 1, failed: 1 });
  const statuses = { a: 'review', b: 'todo' };
  const sorted = providerTaskTarget({ label: 'Todoist', moveTask: async () => {}, withdraw: async ids => answer(ids), statusOf: id => statuses[id] ?? null });
  const partial = await sorted.undo(['a', 'b']);
  assert.deepEqual(partial.done, ['a']);
  assert.deepEqual(partial.failed, [{ id: 'b', message: '1 of 2 couldn’t go back to review. Try again.' }]);
  // Nothing to undo calls nothing.
  assert.deepEqual(await target.undo([]), { done: [], failed: [] });
  assert.equal(withdrawn.length, 1);
});

test('the active task target follows taskProvider.active, and the add toasts name it', async () => {
  const s = { taskProvider: { active: 'local', name: 'Connect' }, records: [] };
  const withdrawn = [];
  const target = activeTaskTarget({ snap: () => s, moveTask: async () => {}, withdraw: async ids => { withdrawn.push(ids); return { done: ids.length, failed: 0 }; } });
  assert.equal(target.label, 'Tasks');
  assert.equal(addedLine(s, 'Task added to To do.'), 'Task added to To do.');
  s.taskProvider = { active: 'plugin:todoist', name: 'Todoist' };
  assert.equal(target.label, 'Todoist');
  assert.equal(addedLine(s, 'Task added to To do.'), 'Added to Todoist');
  await target.undo(['x']);
  assert.deepEqual(withdrawn, [['x']]);
  s.taskProvider = { active: 'local', name: 'Connect' };
  assert.equal(target.label, 'Tasks', 'back to Local');
});

test('the summary folds only with a task found in the notes', () => {
  const s = snapshot();
  const withTasks = tasks => ({ ...mcOf(s, 'mtg-philips'), tasks: tasks.map(data => ({ id: 't', kind: 'commitment', data })) });
  assert.equal(foldsItems({ ...mcOf(s, 'mtg-philips'), tasks: [] }), false, 'no tasks');
  assert.equal(foldsItems(withTasks([{ text: 'By hand', status: 'todo' }])), false, 'a hand-added task has neither line nor quote');
  assert.equal(foldsItems(withTasks([{ text: 'x', status: 'dismissed', line: 3, quote: 'Say it' }])), false, 'a dismissed task');
  assert.equal(foldsItems(withTasks([{ text: 'x', status: 'todo', line: 3, quote: 'Say it', provider: 'plugin:todoist' }])), false, 'another provider');
  assert.equal(foldsItems(withTasks([{ text: 'x', status: 'todo', line: 0 }])), true, 'line 0 counts');
  assert.equal(foldsItems(withTasks([{ text: 'x', status: 'review', quote: 'Say it' }])), true, 'a quote counts');
  assert.equal(foldsItems(withTasks([{ text: 'x', status: 'todo', quote: '  ' }])), false, 'a blank quote does not');
  // The active provider decides which tasks count.
  const plugin = structuredClone(s);
  plugin.taskProvider = { active: 'plugin:todoist' };
  const mc = { ...mcOf(plugin, 'mtg-philips'), tasks: [{ id: 't', kind: 'commitment', data: { text: 'x', status: 'todo', line: 1, provider: 'plugin:todoist' } }] };
  assert.equal(foldsItems(mc), true, 'a task of the active plugin provider');
});

test('the summary pane folds the current version only, and only with such a task', () => {
  const s = snapshot();
  const notes = '## Action items\n- Send the deck\n## Decisions\n- Go';
  const pane = (tasks, foldOpen = {}) => {
    const base = mcOf(s, 'mtg-philips');
    const mc = { ...base, tasks, data: { ...base.data, docs: { 'meeting-notes': { text: notes } } } };
    const tab = summaryTabs(s, mc).tabs[0];
    return summaryPane({ s, v: { ...newMeetingsView(), foldOpen }, now: NOW, zone: 'UTC' }, mc, tab);
  };
  const found = [{ id: 't', kind: 'commitment', data: { text: 'x', status: 'todo', line: 2 } }];
  const html = pane(found);
  assert.match(html, /<button[^>]*aria-expanded="false"[^>]*data-action="meeting-fold-items"[^>]*data-id="mtg-philips"[^>]*data-doc="meeting-notes"[^>]*data-fold="0"[^>]*>Action items in these notes · 1</);
  assert.match(pane(found, { 'mtg-philips:meeting-notes': [0] }), /aria-expanded="true"/);
  assert.doesNotMatch(pane([]), /aria-expanded|ws-md-fold/);
  assert.match(pane([]), /<h3>Action items<\/h3>/);
});

test('only the summary’s current version folds: not an earlier version, Side by side, Default’s Notes or plugin minutes', () => {
  const s = snapshot();
  const notes = '## Action items\n- Send the deck\n## Decisions\n- Go';
  const found = [{ id: 't', kind: 'commitment', data: { text: 'x', status: 'todo', line: 2 } }];
  const base = mcOf(s, 'mtg-philips');
  const docs = base.docs.map(d => (d.id === 'meeting-notes' ? { ...d, versions: [{ version: 1, at: 1 }] } : d));
  const reads = { 'meeting-notes': { text: notes }, 'meeting-notes@1': { text: notes }, 'short-summary': { text: notes } };
  const mc = { ...base, docs, main: docs.find(d => d.id === base.main.id), tasks: found, data: { ...base.data, docs: reads } };
  const page = v => ({ s, v: { ...newMeetingsView(), ...v }, now: NOW, zone: 'UTC' });
  const FOLDED = /ws-md-fold|aria-expanded/;
  const tab = summaryTabs(s, mc).tabs[0];
  assert.match(summaryPane(page({}), mc, tab), FOLDED, 'the summary folds');
  assert.doesNotMatch(notesTab(page({ version: { 'mtg-philips:meeting-notes': 1 } }), mc), FOLDED, 'an earlier version');
  assert.match(notesTab(page({ version: { 'mtg-philips:meeting-notes': 1 } }), mc), /version 1/, 'the earlier version is the one shown');
  assert.doesNotMatch(notesTab(page({ compare: true }), mc), FOLDED, 'Side by side');
  assert.match(notesTab(page({ compare: true }), mc), /ws-mtg-doc-compare/, 'Side by side is what is shown');
  assert.doesNotMatch(notesTab(page({}), mc), FOLDED, 'Default’s Notes pane');
  const plugin = { key: 'plugin:pod', label: 'Pod', kind: 'plugin', templateId: null, doc: null, pluginId: 'pod', text: notes };
  const minutes = summaryPane(page({}), mc, plugin);
  assert.doesNotMatch(minutes, FOLDED, 'plugin minutes');
  assert.match(minutes, /<h3>Action items<\/h3>/);
});

// ---------------------------------------------------------------- editing in place

/** Compact's meeting section for the Philips sync, with `view` and whatever `ctx` adds. */
function sectionOf(s, view = {}, ctx = {}) {
  const html = meetings(s, {
    state: { meetings: { ...newMeetingsView(), selected: 'mtg-philips', ...view }, tasks: newTasksView() }, now: NOW, banners: '',
    reads: () => ({ docs: { 'meeting-notes': { text: '## The notes' }, 'short-summary': { text: '## The summary' } } }), ...ctx,
  });
  return html.match(/<section class="ws-mtg-meeting-section"[^]*$/)?.[0] || '';
}
const stripOf = html => html.match(/<div class="ws-mtg-strip"[^]*?(?=<div class="ws-mtg-body")/)?.[0] || '';
/** The button of `action` as drawn ('' when there is none). */
const buttonOf = (html, action) => html.match(new RegExp(`<button [^>]*data-action="${action}"[^]*?</button>`))?.[0] || '';
const editOf = (more = {}) => ({ meetingId: 'mtg-philips', docId: 'short-summary', name: 'Short <summary>', version: 1, rev: 1, draft: '# Mine <b>&', original: '# Old', conflict: null, mine: null, ...more });
const EDITOR = /<textarea id="meeting-doc-editor"[^>]*aria-label="Edit Short &lt;summary&gt; \(Markdown\)"[^>]*># Mine &lt;b&gt;&amp;<\/textarea>/;
const GONE = /This document is no longer there\./;
/** Without the Short summary (`docs`), or with nothing left of the meeting but its event (`record`). */
function withoutDoc(what) {
  const s = snapshot();
  const rec = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  if (what === 'record') s.records = s.records.filter(r => r !== rec);
  else rec.data.docs = what === 'all docs' ? [] : rec.data.docs.filter(d => d.id !== 'short-summary');
  return s;
}

test('while editing, the strip says so with Cancel and Save, and the editor replaces the summary', () => {
  const s = snapshot();
  // Whatever tab, version or Side by side the view state still names.
  for (const view of [{}, { summaryTab: { 'mtg-philips': 'doc:meeting-notes' } }, { summaryTab: { 'mtg-philips': 'doc:short-summary' }, compare: true, version: { 'mtg-philips:short-summary': 1 } }]) {
    const html = sectionOf(s, { ...view, editing: editOf() });
    const strip = stripOf(html);
    assert.match(strip, /<span class="ws-mtg-editing"[^>]*>Editing Short &lt;summary&gt;<\/span>/);
    assert.match(buttonOf(strip, 'doc-edit-cancel'), /data-id="mtg-philips" data-doc="short-summary"[^]*<span>Cancel<\/span>/);
    assert.match(buttonOf(strip, 'doc-edit-save'), /ws-btn-primary[^]*data-id="mtg-philips" data-doc="short-summary"[^]*<span>Save<\/span>/);
    assert.doesNotMatch(strip, /role="tab|<details|meeting-copy-tab|meeting-edit-tab|More for this meeting/);
    assert.match(html, EDITOR);
    assert.equal(html.match(/<textarea/g).length, 1);
    assert.doesNotMatch(html, /<article|The notes|The summary|ws-mtg-docfoot|Short <summary>|# Mine <b>/);
    assert.doesNotMatch(html, GONE);
    assert.match(html, /<aside class="ws-mtg-side"[^]*class="ws-mtg-items"/, 'the action items stay beside it');
  }
  // Another meeting’s edit changes nothing here.
  const other = sectionOf(s, { editing: editOf({ meetingId: 'mtg-roadmap' }) });
  assert.match(stripOf(other), /role="tablist"/);
  assert.match(other, /The notes/);
  assert.doesNotMatch(other, /ws-mtg-editing|<textarea id="meeting-doc-editor"/);
});

test('A: every "Your earlier edit" shows above the editor, newest first, also beside a conflict', () => {
  const two = { mine: '# Second <i>', earlier: ['# First <i>'] };
  for (const more of [{}, { conflict: { text: '# Theirs', version: 3, rev: 3 } }]) {
    const html = sectionOf(snapshot(), { editing: editOf({ ...two, ...more }) });
    assert.equal(html.match(/<summary>Your earlier edit<\/summary>/g)?.length, 2, JSON.stringify(more));
    assert.match(html, /<pre class="ws-mtg-pre"># Second &lt;i&gt;<\/pre>[^]*<pre class="ws-mtg-pre"># First &lt;i&gt;<\/pre><\/details><textarea id="meeting-doc-editor"/, JSON.stringify(more));
  }
});

test('a failed notes run still says so above the editor, with its way on', () => {
  const s = snapshot();
  s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips').data.notesError = { code: 'timeout', message: 'Claude took too long.' };
  const html = sectionOf(s, { editing: editOf() });
  assert.match(html, /Claude took too long\.[^]*data-action="meeting-retry"[^]*<textarea id="meeting-doc-editor"/);
});

test('a conflict, "Your earlier edit" and a deleted document each still draw the editor', () => {
  const conflict = sectionOf(snapshot(), { editing: editOf({ conflict: { text: '# Theirs <i>', version: 2, rev: 2 } }) });
  assert.match(conflict, EDITOR);
  assert.match(conflict, /These notes changed while you were editing[^]*# Theirs &lt;i&gt;/);
  assert.match(buttonOf(conflict, 'doc-edit-rebase'), /data-id="mtg-philips" data-doc="short-summary"/);
  assert.match(buttonOf(conflict, 'doc-edit-copy'), /Copy my edit/);
  const mine = sectionOf(snapshot(), { editing: editOf({ mine: '# Earlier <i>' }) });
  assert.match(mine, EDITOR);
  assert.match(mine, /Your earlier edit[^]*# Earlier &lt;i&gt;/);
  // Deleted by something else: also the last one, and with the whole meeting record.
  for (const what of ['docs', 'all docs', 'record']) {
    for (const pane of what === 'record' ? ['summary', 'transcript', 'notes'] : ['summary']) {
      // Still on the tab it was on, though there are no notes left.
      const html = sectionOf(withoutDoc(what), { pane, editing: editOf(), ...onPanel('items') });
      assert.match(html, EDITOR, `${what}, ${pane}`);
      assert.match(html, GONE, what);
      assert.match(buttonOf(html, 'doc-edit-copy'), /Copy my edit/, what);
      assert.match(stripOf(html), /Editing Short &lt;summary&gt;/, what);
      assert.ok(buttonOf(stripOf(html), 'doc-edit-save') && buttonOf(stripOf(html), 'doc-edit-cancel'), what);
      assert.match(html, /class="ws-mtg-items/, `${what}: the action items stay beside it`);
    }
    // Its own pane too, with the newer text of a conflict, or "Your earlier edit", still there.
    const s = withoutDoc(what);
    const both = sectionOf(s, { editing: editOf({ conflict: { text: '# Theirs', version: 2, rev: 2 } }) });
    for (const part of [EDITOR, GONE, /# Theirs/]) assert.match(both, part, what);
    assert.equal(both.match(/data-action="doc-edit-copy"/g).length, 1, 'one Copy my edit');
    const earlier = sectionOf(s, { editing: editOf({ mine: '# Earlier' }) });
    for (const part of [EDITOR, GONE, /Your earlier edit[^]*# Earlier/]) assert.match(earlier, part, what);
  }
  // `editorPane` needs nothing of the record.
  const m = meetingItems(withoutDoc('record'), NOW).find(x => x.id === 'mtg-philips');
  const p = { s: withoutDoc('record'), v: { ...newMeetingsView(), editing: editOf() }, now: NOW, zone: 'UTC' };
  assert.match(editorPane(p, meetingContext(p, m)), EDITOR);
});

test('Edit shows for a document’s current version, and Edit and Copy name the document', () => {
  const s = snapshot();
  const tab = (key, view = {}, ctx = {}) => sectionOf(s, { summaryTab: { 'mtg-philips': key }, ...view }, ctx);
  for (const [key, id, name] of [['doc:meeting-notes', 'meeting-notes', 'Meeting notes'], ['doc:short-summary', 'short-summary', 'Short summary']]) {
    const html = tab(key);
    assert.match(buttonOf(stripOf(html), 'meeting-edit-tab'), new RegExp(`title="Edit “${name}”" data-id="mtg-philips" data-doc="${id}"[^]*<span>Edit</span>`));
    assert.match(buttonOf(stripOf(html), 'meeting-copy-tab'), new RegExp(`title="Copy “${name}”"`));
    // Beside Copy, not in ⋯.
    assert.equal(html.match(/data-action="meeting-edit-tab"/g).length, 1);
    const menu = html.match(/<details class="ws-menu[^"]*" data-menu="meeting-mtg-philips"[^]*?<\/details>/)?.[0] || '';
    assert.match(menu, new RegExp(`data-action="doc-save" data-id="mtg-philips" data-doc="${id}"`), 'its ⋯');
    assert.doesNotMatch(menu, /Edit “|meeting-edit-tab|"doc-edit"/);
  }
  // Whichever panel or narrow tab shows, they are for the summary's document.
  for (const view of [onPanel('files'), { ...onPanel('transcript'), ...narrowOn('transcript') }]) assert.match(buttonOf(stripOf(tab('doc:short-summary', view)), 'meeting-edit-tab'), /title="Edit “Short summary”"/);
  // Not for an earlier version; one that wasn't kept is the current one.
  const rec = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  rec.data.docs = rec.data.docs.map(d => (d.id === 'meeting-notes' ? { ...d, version: 2, versions: [{ version: 1, at: 1 }] } : d));
  const version = n => ({ version: { 'mtg-philips:meeting-notes': n } });
  assert.doesNotMatch(tab('doc:meeting-notes', version(1)), /data-action="(meeting-edit-tab|doc-edit)"/);
  assert.ok(buttonOf(tab('doc:meeting-notes', version(7)), 'meeting-edit-tab'));
  assert.ok(buttonOf(tab('doc:short-summary', version(1)), 'meeting-edit-tab'), 'another document’s version');
  // Not for a plugin's minutes, whose Copy names the tab, nor for a document not made yet.
  s.settings.meetings = { ...s.settings.meetings, summaryTabs: ['plugin:pod'] };
  const m = meetingItems(s, NOW).find(x => x.id === 'mtg-philips');
  const slot = { plugin: 'pod', pluginName: 'Pod', call: callOfMeeting(m).name, header: [], menu: [], minutes: ['## Said'], lines: ['Said'] };
  const minutes = tab('plugin:pod', {}, { callSlots: [slot], minutesPlugins: [{ id: 'pod', name: 'Pod <1>' }] });
  assert.match(buttonOf(stripOf(minutes), 'meeting-copy-tab'), /title="Copy “Pod &lt;1&gt;”"/);
  assert.doesNotMatch(minutes, /meeting-edit-tab|"doc-edit"/);
  s.settings.meetings = { ...s.settings.meetings, summaryTabs: ['short-summary'] };
  const unmade = sectionOf(s, { selected: 'mtg-roadmap' });
  assert.match(unmade, /No Short summary yet\./);
  assert.doesNotMatch(unmade, /meeting-edit-tab|"doc-edit"/);
});

// ---------------------------------------------------------------- the document tools

const onTab = key => ({ summaryTab: { 'mtg-philips': key } });
/** The meeting's ⋯ as drawn ('' when there is none), and the item of `action` in it. */
const menuOf = (html, id = 'mtg-philips') => html.match(new RegExp(`<details class="ws-menu[^"]*" data-menu="meeting-${id}"[^]*?</details>`))?.[0] || '';
const itemOf = (html, action) => buttonOf(menuOf(html), action);
/** The snapshot with `n` more documents, and two versions of the Short summary. */
function withDocs(n = 0) {
  const s = snapshot();
  const { data } = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  const extra = Array.from({ length: n }, (_, i) => ({ ...data.docs[0], id: `doc-${i}`, name: `Extra <${i}>`, template: `tpl-${i}`, file: `notes.doc-${i}.md`, versions: [] }));
  data.docs = [...data.docs.map(d => (d.id === 'short-summary' ? { ...d, version: 2, versions: [{ version: 1, at: 1, edited: true }] } : d)), ...extra];
  return s;
}
const SHORT = onTab('doc:short-summary');
const EARLIER = { version: { 'mtg-philips:short-summary': 1 } };
/** What is read, with `notes` as every document's and version's text. */
const READS = notes => ({ reads: () => ({ docs: Object.fromEntries(['meeting-notes', 'meeting-notes@1', 'short-summary', 'short-summary@1'].map(k => [k, { text: `## Text of ${k}\n\n${notes}` }])) }) });

test('§ 5 document picker: the summary tabs and More ▾ list every document', () => {
  const strip = stripOf(sectionOf(withDocs(4)));
  const listed = [...strip.matchAll(/data-action="meeting-summary-tab"[^>]*data-key="([^"]*)"/g)].map(x => x[1]);
  assert.deepEqual(listed, ['meeting-notes', 'short-summary', 'doc-0', 'doc-1', 'doc-2', 'doc-3'].map(id => `doc:${id}`));
  assert.match(strip, /More ▾[^]*Extra &lt;2&gt;[^]*Extra &lt;3&gt;/);
});

test('§ 5 New summary and the Make notes form: "Make notes with…" in ⋯, "More options…" without a document', () => {
  for (const key of ['doc:meeting-notes', 'doc:short-summary']) assert.match(itemOf(sectionOf(snapshot(), onTab(key)), 'meeting-make-notes'), /data-id="mtg-philips"[^]*<span>Make notes with…/);
  const none = sectionOf(snapshot(), { selected: 'mtg-roadmap' });
  assert.match(buttonOf(menuOf(none, 'mtg-roadmap'), 'meeting-make-notes'), /data-id="mtg-roadmap"[^]*Make notes with…/);
  assert.match(none, /No Meeting notes yet\.[^]*data-action="meeting-make-notes" data-id="mtg-roadmap">More options…/);
});

test('§ 5 Copy and Edit: in the strip, for the document shown', () => {
  for (const [key, id] of [['doc:short-summary', 'short-summary'], ['doc:doc-3', 'doc-3']]) {
    const html = sectionOf(withDocs(4), onTab(key));
    assert.match(buttonOf(stripOf(html), 'meeting-copy-tab'), new RegExp(`data-id="mtg-philips" data-key="${key}"`));
    assert.match(buttonOf(stripOf(html), 'meeting-edit-tab'), new RegExp(`data-id="mtg-philips" data-doc="${id}"`));
    assert.equal(itemOf(html, 'meeting-edit-tab') + itemOf(html, 'doc-edit'), '', 'not in ⋯');
  }
});

test('§ 5 Save a copy, Make again and Delete: in ⋯, for the document shown', () => {
  const html = sectionOf(withDocs(4), SHORT);
  assert.match(itemOf(html, 'doc-save'), /data-id="mtg-philips" data-doc="short-summary"[^]*Save a copy \(\.md\)/);
  assert.match(itemOf(html, 'meeting-make-tab'), /data-id="mtg-philips" data-template="short-summary"[^]*Make “Short summary” again \(new version\)/);
  assert.match(itemOf(html, 'doc-delete'), /data-id="mtg-philips" data-doc="short-summary"[^]*Delete “Short summary”…/);
  // Under More ▾; its template is gone, so there is nothing to make it again with.
  const more = sectionOf(withDocs(4), onTab('doc:doc-3'));
  assert.match(itemOf(more, 'doc-save'), /data-doc="doc-3"/);
  assert.match(itemOf(more, 'doc-delete'), /data-doc="doc-3"[^]*Delete “Extra &lt;3&gt;”…/);
  assert.equal(itemOf(more, 'meeting-make-tab'), '');
  // Whatever Default's Notes, a link's old pane or the panel shows: the summary's document.
  for (const view of [{ pane: 'notes' }, { pane: 'transcript', ...onPanel('files') }, { ...onPanel('items'), ...narrowOn('items') }]) {
    const other = sectionOf(withDocs(4), { ...SHORT, docView: { 'mtg-philips': 'doc-0' }, ...view });
    for (const action of ['doc-save', 'doc-delete', 'meeting-compare', 'meeting-versions']) assert.match(itemOf(other, action), /data-doc="short-summary"/, action);
    assert.match(itemOf(other, 'meeting-make-tab'), /data-template="short-summary"/);
  }
});

test('§ 5 Make it the main notes and Edit the template: in ⋯, for the document shown', () => {
  const html = sectionOf(withDocs(4), SHORT);
  assert.match(itemOf(html, 'doc-main'), /data-id="mtg-philips" data-doc="short-summary"[^]*<span>Make it the main notes<\/span>/);
  assert.match(itemOf(html, 'settings-tab'), /data-tab="meetings-templates" data-template="short-summary"[^]*<span>Edit the template<\/span>/);
  const more = sectionOf(withDocs(4), onTab('doc:doc-3'));
  assert.match(itemOf(more, 'doc-main'), /data-doc="doc-3"/);
  assert.match(itemOf(more, 'settings-tab'), /data-template="tpl-3"/);
  // Not "Make it the main notes" for the one that is, whatever Notes has chosen.
  for (const view of [onTab('doc:meeting-notes'), { ...onTab('doc:meeting-notes'), docView: { 'mtg-philips': 'short-summary' } }]) {
    const main = sectionOf(withDocs(), view);
    assert.equal(itemOf(main, 'doc-main'), '');
    assert.match(itemOf(main, 'settings-tab'), /data-template="meeting-notes"/);
  }
  // A document made without a template is named by its own id, as in Notes.
  const s = withDocs();
  delete s.records.find(r => r.id === 'mtg-philips' && r.kind === 'meeting').data.docs[1].template;
  assert.match(itemOf(sectionOf(s, SHORT), 'settings-tab'), /data-template="short-summary"/);
});

test('§ 5 Versions: in ⋯ with more than one; a row with the select and Close, and an earlier version keeps its bar', () => {
  const s = withDocs();
  assert.match(itemOf(sectionOf(s, SHORT), 'meeting-versions'), /data-id="mtg-philips" data-doc="short-summary"[^]*<span>Versions…<\/span>/);
  assert.equal(itemOf(sectionOf(s, onTab('doc:meeting-notes')), 'meeting-versions'), '', 'one version');
  const draw = (view = {}) => sectionOf(s, { ...SHORT, ...view }, READS('## Action items\n- Send the deck'));
  const row = html => html.match(/<div class="ws-mtg-versions">[^]*?<\/div>/)?.[0] || '';
  const open = { versionsFor: 'mtg-philips:short-summary' };
  assert.equal(row(draw()), '', 'only once it is opened');
  assert.equal(row(draw({ versionsFor: 'mtg-philips:meeting-notes' })), '', 'another document’s');
  const current = draw(open);
  assert.match(current, /<select[^>]*data-action="doc-version" data-id="mtg-philips" data-doc="short-summary" aria-label="Version of Short summary"[^]*<option value="" selected>Version 2 \(current\)[^]*<option value="1">Version 1 [^]*<\/select>/);
  assert.match(buttonOf(row(current), 'meeting-versions-close'), /data-id="mtg-philips"[^]*<span>Close<\/span>/);
  assert.ok(current.indexOf('ws-mtg-versions') < current.indexOf('<article'), 'above the document');
  assert.match(current, /Text of short-summary</);
  assert.ok(buttonOf(stripOf(current), 'meeting-edit-tab'), 'Edit, for the current version');
  assert.doesNotMatch(current, /ws-mtg-version-bar/);
  // An earlier version, also one chosen in Notes with the row closed.
  for (const view of [{ ...open, ...EARLIER }, EARLIER]) {
    const html = draw(view);
    assert.match(html, /Text of short-summary@1</);
    assert.doesNotMatch(html, /Text of short-summary</);
    assert.match(html, /<div class="ws-mtg-version-bar">[^]*You’re reading version 1[^]*The current one is version 2\.[^]*<article/);
    assert.match(buttonOf(html, 'doc-version-current'), /data-id="mtg-philips" data-doc="short-summary"[^]*Back to the current one/);
    assert.match(buttonOf(html, 'doc-use-version'), /data-doc="short-summary" data-version="1"[^]*Use this version/);
    assert.equal(/<option value="1" selected>/.test(html), !!view.versionsFor);
    assert.equal(buttonOf(html, 'meeting-edit-tab') + buttonOf(html, 'doc-edit'), '', 'no Edit');
    assert.ok(buttonOf(stripOf(html), 'meeting-copy-tab') && itemOf(html, 'doc-save'), 'Copy and Save a copy stay');
    assert.match(html, /ws-mtg-docfoot">[^]*version 1 of 2/, 'the line under it is that version’s');
  }
  // Another document's version, or one that wasn't kept, is the current one.
  for (const version of [{ 'mtg-philips:meeting-notes': 1 }, { 'mtg-philips:short-summary': 7 }]) assert.match(draw({ version }), /Text of short-summary</);
});

test('the summary never folds an earlier version or Side by side', () => {
  const s = withDocs();
  const draw = view => sectionOf(s, { ...SHORT, ...view }, READS('## Action items\n- Send the deck'));
  assert.match(draw({}), /data-action="meeting-fold-items"[^>]*data-doc="short-summary"/, 'the current version folds');
  assert.match(draw({ versionsFor: 'mtg-philips:short-summary' }), /meeting-fold-items/, 'also with Versions open');
  const earlier = draw(EARLIER);
  assert.match(earlier, /Text of short-summary@1[^]*<h3>Action items<\/h3>/);
  assert.doesNotMatch(earlier, /meeting-fold-items|ws-md-fold/);
  const compared = draw({ compare: true });
  assert.match(compared, /ws-mtg-doc-compare[^]*<h3>Action items<\/h3>[^]*<h3>Action items<\/h3>/);
  assert.doesNotMatch(compared, /meeting-fold-items|ws-md-fold/);
});

test('Side by side shows the document chosen, else the main one, and always another beside it', () => {
  const docs = ['a', 'b', 'c'].map(id => ({ id }));
  const ids = (view, of = docs, main = 'b') => comparedDocs(of, main, view, 'm').map(d => d.id);
  assert.deepEqual(ids({}), ['b', 'a']);
  assert.deepEqual(ids({}, docs, 'gone'), ['a', 'b']);
  assert.deepEqual(ids({ docView: { m: 'c' }, compareWith: { m: 'b' } }), ['c', 'b']);
  assert.deepEqual(ids({ docView: { m: 'c' }, compareWith: { m: 'c' } }), ['c', 'a'], 'never the same one twice');
  assert.deepEqual(ids({ docView: { m: 'gone' }, compareWith: { m: 'gone' } }), ['b', 'a']);
  assert.deepEqual(ids({ docView: { other: 'c' }, compareWith: { other: 'c' } }), ['b', 'a'], 'another meeting’s');
  assert.deepEqual([ids({}, docs.slice(0, 1)), ids({}, [])], [[], []]);
});

test('§ 5 Side by side: in ⋯ with two documents or more; its own strip and two documents, in the full width', () => {
  const s = withDocs(1);
  for (const key of ['doc:meeting-notes', 'doc:short-summary']) {
    assert.match(itemOf(sectionOf(s, onTab(key)), 'meeting-compare'), new RegExp(`data-id="mtg-philips" data-doc="${key.slice(4)}" data-v="1"[^]*<span>Side by side</span>`));
  }
  const one = withoutDoc('docs');
  assert.ok(menuOf(sectionOf(one)));
  assert.equal(itemOf(sectionOf(one), 'meeting-compare'), '', 'one document');
  assert.doesNotMatch(sectionOf(one, { compare: true }), /ws-mtg-compare|>Side by side</);
  // An earlier version left chosen doesn't show in it, nor Versions.
  const view = { ...SHORT, compare: true, docView: { 'mtg-philips': 'short-summary' }, compareWith: { 'mtg-philips': 'doc-0' }, versionsFor: 'mtg-philips:short-summary', ...EARLIER };
  const html = sectionOf(s, view, READS(''));
  const strip = stripOf(html);
  assert.match(strip, /<span class="ws-mtg-comparing">Side by side<\/span>/);
  assert.match(buttonOf(strip, 'meeting-compare'), /data-id="mtg-philips" data-v="0"[^]*<span>Done<\/span>/);
  assert.equal(strip.match(/<button/g).length, 1, 'Done alone');
  assert.doesNotMatch(strip, /role="tab|<details|meeting-copy-tab|meeting-edit-tab/);
  assert.deepEqual([...html.matchAll(/<section class="ws-mtg-doc ws-mtg-doc-compare" data-doc="([^"]*)"/g)].map(x => x[1]), ['short-summary', 'doc-0']);
  for (const action of ['doc-copy', 'doc-save']) {
    assert.deepEqual([...html.matchAll(new RegExp(`data-action="${action}"[^>]*data-doc="([^"]*)"`, 'g'))].map(x => x[1]), ['short-summary', 'doc-0'], action);
  }
  // Each column's picker, for its own side; Default's Notes draws the same two columns.
  const pickers = [...html.matchAll(/<select[^>]*data-action="doc-compare-pick" data-id="mtg-philips" data-side="([a-z]+)"[^]*?<option value="([^"]*)" selected>/g)];
  assert.deepEqual(pickers.map(x => [x[1], x[2]]), [['left', 'short-summary'], ['right', 'doc-0']]);
  const columns = html.match(/<div class="ws-mtg-compare"><section class="ws-mtg-doc [^]*<\/section><section class="ws-mtg-doc [^]*?<\/section><\/div>/)?.[0];
  assert.ok(columns, 'nothing but the two columns');
  const p = { s, v: { ...newMeetingsView(), ...view }, now: NOW, zone: 'UTC', reads: READS('').reads };
  assert.ok(notesTab(p, meetingContext(p, meetingItems(s, NOW).find(x => x.id === 'mtg-philips'))).endsWith(columns));
  assert.match(html, /Text of short-summary</);
  assert.doesNotMatch(html, /short-summary@1|ws-mtg-version|class="ws-mtg-items/, 'current versions, and no action items beside them');
  assert.match(html, /role="tabpanel"[^>]* aria-label="Side by side"/);
  // A failed run still says so; an edit has the place instead.
  s.records.find(r => r.id === 'mtg-philips' && r.kind === 'meeting').data.notesError = { code: 'timeout', message: 'Claude took too long.' };
  assert.match(sectionOf(s, view), /Claude took too long\.[^]*ws-mtg-compare"/);
  const edited = sectionOf(s, { ...view, editing: editOf() });
  assert.match(edited, EDITOR);
  assert.doesNotMatch(edited, /ws-mtg-compare|ws-mtg-comparing/);
});

test('a plugin’s minutes and a document not made yet have no document tools', () => {
  const TOOLS = /"(doc-[a-z-]+|meeting-edit-tab|meeting-make-tab|meeting-versions|meeting-compare)"|data-tab="meetings-templates"/;
  const s = withDocs();
  assert.match(menuOf(sectionOf(s, SHORT)), TOOLS);
  s.settings.meetings = { ...s.settings.meetings, summaryTabs: ['plugin:pod', 'decisions'] };
  const m = meetingItems(s, NOW).find(x => x.id === 'mtg-philips');
  const slot = { plugin: 'pod', pluginName: 'Pod', call: callOfMeeting(m).name, header: [], menu: [], minutes: ['## Said'], lines: ['Said'] };
  const state = { ...onTab('plugin:pod'), docView: { 'mtg-philips': 'short-summary' }, versionsFor: 'mtg-philips:short-summary', ...EARLIER };
  const minutes = sectionOf(s, state, { callSlots: [slot], minutesPlugins: [{ id: 'pod', name: 'Pod' }] });
  assert.match(minutes, /Said/);
  assert.match(menuOf(minutes), /Make notes with…/);
  assert.doesNotMatch(minutes, TOOLS);
  assert.doesNotMatch(minutes, /ws-mtg-version/);
  const tpl = s.noteTemplates.find(t => t.id === 'decisions') || s.noteTemplates.find(t => !['meeting-notes', 'short-summary'].includes(t.id));
  s.settings.meetings.summaryTabs = [tpl.id];
  const unmade = sectionOf(s, { ...state, ...onTab(`tpl:${tpl.id}`) });
  assert.match(unmade, /No [^<]* yet\./);
  assert.match(menuOf(unmade), /Make notes with…/);
  assert.doesNotMatch(menuOf(unmade), TOOLS);
  assert.doesNotMatch(unmade, /meeting-edit-tab|ws-mtg-version/);
});

// ---------------------------------------------------------------- the side panel

/** Compact's section for `selected`; `panelSaved` is what the panel has saved. */
const withPanel = (view = {}, { s = snapshot(), panelSaved = {}, ...ctx } = {}) => sectionOf(s, view, { panelSaved, ...ctx });
const bodyOf = html => html.match(/<div class="ws-mtg-body[^>]*>/)?.[0] || '';
const sideOf = html => html.match(/<aside class="ws-mtg-side"[^]*?<\/aside>/)?.[0] || '';
/** A tablist, by its label, with the role=tab buttons in it. */
const tablist = (html, label) => html.match(new RegExp(`<div [^>]*role="tablist" aria-label="${label}"[^>]*>[^]*?</div>`))?.[0] || '';
const tabsIn = list => [...list.matchAll(/<button [^>]*role="tab"[^>]*>[^]*?<\/button>/g)].map(x => x[0]);
const attrOf = (tag, name) => tag.match(new RegExp(` ${name}="([^"]*)"`))?.[1];
const narrowOn = (tab = 'summary', now = null) => ({ narrow: { on: true, tab, now } });
const onPanel = (tab, show = false, id = 'mtg-philips') => ({ panel: { id, tab, show } });
/** The Philips sync with `n` of its tasks to review. */
function toReview(n) {
  const s = snapshot();
  const tasks = s.records.filter(r => r.kind === 'commitment' && r.data.meetingId === 'mtg-philips');
  tasks.forEach((t, i) => { t.data.status = i < n ? 'review' : 'todo'; });
  return s;
}

test('§ 1 the header has Default’s faces and people popover, not "with …" or Review', () => {
  const head = withPanel().match(/<header class="ws-mtg-head"[^]*?<\/header>/)?.[0] || '';
  assert.match(head, /<summary class="ws-mtg-stack-sum" aria-label="6 people" title="Who was invited"><span class="ws-mtg-faces">[^]*?<\/span><span>6 people<\/span><\/summary>/);
  assert.match(head, /class="ws-menu-panel ws-mtg-people-pop">[^]*Jeroen de Vries/);
  const before = JSON.parse(readFileSync(new URL('./fixtures/default-meeting-header.json', import.meta.url), 'utf8'));
  const stack = html => html.match(/<details class="ws-menu ws-mtg-stack"[^]*?<\/details>/)?.[0] || '';
  assert.ok(stack(head));
  // Default's own drawing of the popover, with the transcript read: the same one here.
  const FOLDERS = meetingFolders(NOW);
  const same = withPanel({}, { reads: id => ({ transcript: { segments: FOLDERS[id].segments }, docs: {} }) });
  assert.equal(stack(same), stack(before['mtg-philips']));
  for (const panelSaved of [{}, { open: false }]) {
    for (const view of [{}, { pane: 'tasks' }]) assert.doesNotMatch(withPanel(view, { panelSaved }), /ws-mtg-with|>with |Review \d+ task|Back to summary|"meeting-pane"|meeting-back|ws-mtg-pane-name/);
  }
});

test('§ 1 ⋯ has none of the four panes, and the other items stay', () => {
  for (const [selected, panelSaved] of [['mtg-philips', {}], ['mtg-philips', { open: false }], ['mtg-critique', {}]]) {
    const menu = menuOf(withPanel({ selected }, { panelSaved }), selected);
    assert.ok(menu);
    for (const name of ['Transcript', 'Notes', 'Action items', 'Files']) assert.doesNotMatch(menu, new RegExp(`<span>${name}</span>`), name);
    assert.match(menu, /Advanced[^]*Show folder in|Advanced[^]*Copy folder path/);
  }
});

test('§ 10 the panel’s tabs and the narrow ones: two tablists, one Tab stop each, linked to what they show', () => {
  const names = { items: 'Action items', transcript: 'Transcript', files: 'Files' };
  for (const tab of Object.keys(names)) {
    for (const narrow of ['summary', tab]) {
      const html = withPanel({ ...onPanel(tab), ...narrowOn(narrow) });
      const wide = tabsIn(tablist(html, 'Side panel'));
      const one = tabsIn(tablist(html, 'Meeting'));
      assert.deepEqual(wide.map(t => [attrOf(t, 'data-action'), attrOf(t, 'data-tab')]), Object.keys(names).map(k => ['meeting-panel-tab', k]));
      assert.deepEqual(one.map(t => [attrOf(t, 'data-action'), attrOf(t, 'data-tab')]), ['summary', ...Object.keys(names)].map(k => ['meeting-narrow-tab', k]));
      for (const [list, shown] of [[wide, tab], [one, narrow]]) {
        assert.deepEqual(list.filter(t => attrOf(t, 'aria-selected') === 'true').map(t => attrOf(t, 'data-tab')), [shown]);
        assert.deepEqual(list.filter(t => attrOf(t, 'tabindex') === '0').map(t => attrOf(t, 'data-tab')), [shown], 'one Tab stop');
        assert.ok(list.every(t => ['0', '-1'].includes(attrOf(t, 'tabindex'))));
      }
      // Each controls the tab panel it shows, named by its own label for both tablists.
      const panels = [...html.matchAll(/<(?:div|section) [^>]*role="tabpanel"[^>]*>/g)].map(x => x[0]);
      assert.equal(panels.length, 2);
      const [main, side] = panels.map(x => attrOf(x, 'id'));
      assert.ok(main && side && main !== side);
      for (const id of [main, side]) assert.equal(html.split(`id="${id}"`).length, 2, 'one element has it');
      assert.ok([...wide, ...one.slice(1)].every(t => attrOf(t, 'aria-controls') === side));
      assert.ok([one[0], ...tabsIn(tablist(html, 'Summaries'))].every(t => attrOf(t, 'aria-controls') === main));
      assert.deepEqual(panels.map(x => attrOf(x, 'aria-label')), ['Meeting notes', names[tab]]);
      assert.ok(panels.every(x => !x.includes('aria-labelledby')));
      assert.match(sideOf(html), /^<aside class="ws-mtg-side" aria-label="Side panel" data-scroll="[^"]+">/);
      assert.equal(attrOf(bodyOf(html), 'data-narrow'), narrow === 'summary' ? 'summary' : 'side');
    }
  }
  // Closed, narrow Summary: no panel is drawn, and no tab says it controls one.
  const closed = withPanel(narrowOn(), { panelSaved: { open: false } });
  const ids = [...closed.matchAll(/ id="([^"]*)"/g)].map(x => x[1]);
  for (const [, id] of closed.matchAll(/aria-controls="([^"]*)"/g)) assert.ok(ids.includes(id), id);
  assert.equal(tabsIn(tablist(closed, 'Meeting')).length, 4);
  assert.equal(sideOf(closed) + tablist(closed, 'Side panel'), '');
  // Closed, but narrow shows a panel tab: drawn, and the narrow tabs control it.
  const narrow = withPanel({ ...onPanel('files'), ...narrowOn('files') }, { panelSaved: { open: false } });
  assert.deepEqual([attrOf(bodyOf(narrow), 'data-panel'), attrOf(bodyOf(narrow), 'data-narrow')], ['closed', 'side']);
  assert.match(sideOf(narrow), /role="tabpanel"[^>]*aria-label="Files"/);
  assert.ok(tabsIn(tablist(narrow, 'Meeting')).every(t => attrOf(t, 'aria-controls')));
  // A time's own tab (`now`) wins over the one picked.
  assert.equal(attrOf(tabsIn(tablist(withPanel({ ...onPanel('transcript', true), ...narrowOn('files', 'transcript') }), 'Meeting')).find(t => attrOf(t, 'aria-selected') === 'true') || '', 'data-tab'), 'transcript');
});

test('§ 10 the number to review is in the Action items tab and "Side panel", whichever tab is open, and 0 isn’t', () => {
  for (const tab of ['items', 'transcript', 'files']) {
    const html = withPanel(onPanel(tab), { s: toReview(2) });
    const item = list => tabsIn(tablist(html, list)).find(t => attrOf(t, 'data-tab') === 'items') || '';
    for (const list of ['Side panel', 'Meeting']) {
      assert.equal(attrOf(item(list), 'aria-label'), 'Action items, 2 to review', `${tab}, ${list}`);
      assert.match(item(list), /Action items<span [^>]*>2<\/span><\/button>$/);
      for (const other of tabsIn(tablist(html, list)).filter(t => attrOf(t, 'data-tab') !== 'items')) assert.doesNotMatch(other, /review|<span/, 'the other tabs have none');
    }
  }
  const open = s => buttonOf(stripOf(withPanel({}, { s, panelSaved: { open: false } })), 'meeting-panel-open');
  assert.equal(attrOf(open(toReview(2)), 'aria-label'), 'Show the side panel, 2 to review');
  assert.match(open(toReview(2)), /<span>Side panel<\/span><span [^>]*>2<\/span><\/button>$/);
  assert.match(open(toReview(2)), /class="[^"]*\bws-mtg-panel-open\b/);
  const none = withPanel({}, { s: toReview(0) });
  for (const list of ['Side panel', 'Meeting']) {
    const item = tabsIn(tablist(none, list)).find(t => attrOf(t, 'data-tab') === 'items') || '';
    assert.equal(attrOf(item, 'aria-label') ?? 'Action items', 'Action items');
    assert.match(item, />Action items<\/button>$/);
  }
  assert.equal(attrOf(open(toReview(0)), 'aria-label'), 'Show the side panel');
  assert.match(open(toReview(0)), /<span>Side panel<\/span><\/button>$/);
  // Open, the strip has no "Side panel" and the panel has ×.
  assert.equal(buttonOf(stripOf(none), 'meeting-panel-open'), '');
  assert.equal(attrOf(buttonOf(sideOf(none), 'meeting-panel-close'), 'aria-label'), 'Close the side panel');
});

test('§ 10 the divider is a focusable separator, and the panel’s width is always a checked number', () => {
  const grip = html => html.match(/<div class="ws-mtg-grip"[^>]*>/)?.[0] || '';
  for (const [w, shown] of [[undefined, 360], [300, 300], [600, 600], [444.5, 444.5], [299, 360], [601, 360], [NaN, 360], [Infinity, 360], ['500', 360], ['1px;position:fixed', 360], [null, 360]]) {
    const html = withPanel({}, { panelSaved: w === undefined ? {} : { w } });
    assert.equal(attrOf(bodyOf(html), 'style'), `--ws-mtg-panel-w:${shown}px`, String(w));
    assert.equal(attrOf(grip(html), 'aria-valuenow'), String(Math.round(shown)));
  }
  const tag = grip(withPanel());
  for (const [k, v] of Object.entries({ role: 'separator', tabindex: '0', 'aria-orientation': 'vertical', 'aria-label': 'Resize the side panel', 'aria-valuemin': '300', 'aria-valuemax': '600' })) assert.equal(attrOf(tag, k), v, k);
  assert.equal(grip(withPanel({}, { panelSaved: { open: false } })), '', 'none while closed');
});

test('§ 1 the panel has one "Action items" label, with "+ Add" at its top, and shows today’s list, transcript and files', () => {
  const s = toReview(2);
  const items = sideOf(withPanel(onPanel('items'), { s }));
  assert.equal((items.match(/aria-label="Action items"/g) || []).length, 1);
  assert.doesNotMatch(items, /<h\d[^>]*>Action items<|<aside[^]*<aside/, 'no second heading');
  assert.match(items, /role="tabpanel"[^>]*><div class="ws-mtg-items">\s*<header class="ws-mtg-items-head"><button [^>]*data-action="meeting-item-add-open"/);
  assert.equal((items.match(/class="ws-mtg-item" data-task=/g) || []).length, 2, 'the tasks that let the notes’ own section fold');
  assert.match(items, /In Tasks[^]*ws-mtg-item-board/);
  const FOLDERS = meetingFolders(NOW);
  const reads = id => ({ transcript: { segments: FOLDERS[id].segments }, files: { files: FOLDERS[id].files }, docs: {} });
  const transcript = sideOf(withPanel(onPanel('transcript'), { reads }));
  for (const part of [/id="meeting-transcript-search"/, /data-action="meeting-speaker-filter"/, /Who is this\?/, /data-action="meeting-speaker"/, /<div class="ws-mtg-line[^>]* id="meeting-line-3"[^>]* tabindex="-1"/]) assert.match(transcript, part);
  assert.doesNotMatch(transcript, /class="ws-mtg-items/);
  const files = sideOf(withPanel(onPanel('files'), { reads }));
  assert.match(files, /transcript\.vtt[^]*data-action="meeting-file-preview"/);
  // The main area stays the summary, whatever an old pane says.
  for (const pane of ['transcript', 'notes', 'files', 'tasks']) {
    const html = withPanel({ pane }, {});
    assert.match(html, /<div class="ws-mtg-main[^>]* aria-label="Meeting notes"[^>]*>[^]*The notes/, pane);
    assert.match(sideOf(html), /aria-label="Action items"/, pane);
  }
});

test('§ 1 there is no panel without a meeting or in Side by side; while editing it stays, and so does "Side panel"', () => {
  const PANEL = /ws-mtg-side|ws-mtg-grip|ws-mtg-narrow-tabs|meeting-panel-|meeting-narrow-tab/;
  const s = snapshot();
  s.records = s.records.filter(r => !['meeting', 'event'].includes(r.kind));
  assert.doesNotMatch(withPanel({ selected: null }, { s }), PANEL);
  for (const panelSaved of [{}, { open: false }]) {
    for (const view of [{}, { ...onPanel('files'), ...narrowOn('files') }]) {
      const compared = withPanel({ compare: true, ...view }, { panelSaved });
      assert.match(compared, /ws-mtg-compare"/);
      assert.doesNotMatch(compared, PANEL);
      assert.equal(attrOf(bodyOf(compared), 'data-panel'), 'closed');
    }
  }
  for (const tab of ['items', 'transcript', 'files']) {
    const html = withPanel({ editing: editOf(), ...onPanel(tab) });
    assert.match(html, EDITOR);
    assert.equal(tabsIn(tablist(html, 'Side panel')).find(t => attrOf(t, 'aria-selected') === 'true')?.match(/data-tab="(\w+)"/)[1], tab);
    assert.match(html, /ws-mtg-grip/);
    assert.equal(buttonOf(stripOf(html), 'meeting-panel-open'), '');
  }
  const closed = withPanel({ editing: editOf() }, { panelSaved: { open: false } });
  assert.match(closed, EDITOR);
  assert.equal(sideOf(closed), '', 'starting an edit doesn’t open it');
  assert.match(stripOf(closed), /ws-mtg-editing[^]*doc-edit-cancel[^]*doc-edit-save[^]*meeting-panel-open/);
  // Opened for this meeting only: open here, closed in another.
  assert.equal(attrOf(bodyOf(withPanel(onPanel('transcript', true), { panelSaved: { open: false } })), 'data-panel'), 'open');
  assert.equal(attrOf(bodyOf(withPanel(onPanel('transcript', true, 'mtg-roadmap'), { panelSaved: { open: false } })), 'data-panel'), 'closed');
});

test('§ 1 and § 3 before a transcript: the explainer, only Action items, no narrow tabs, and both in one column when narrow', () => {
  for (const id of ['mtg-northwind', 'ev-next', 'mtg-sprint']) {
    for (const [view, panelSaved] of [[{}, {}], [{}, { open: false }], [{ ...onPanel('files', false, id), ...narrowOn('files') }, { tab: 'files' }]]) {
      const html = withPanel({ selected: id, ...view }, { panelSaved });
      assert.match(html, /<div class="ws-mtg-main[^>]*>[^]*ws-mtg-explain[^]*<aside class="ws-mtg-side"/, id);
      // Drawn also when closed, for the narrow column; the styles hide it when wide.
      assert.match(sideOf(html), /<div class="ws-mtg-items">/, id);
      assert.equal(attrOf(bodyOf(html), 'data-panel'), panelSaved.open === false ? 'closed' : 'open');
      assert.equal(attrOf(bodyOf(html), 'data-narrow'), 'summary');
      assert.match(bodyOf(html), / data-alone /);
      assert.deepEqual(tabsIn(tablist(html, 'Side panel')).map(t => attrOf(t, 'data-tab')), ['items']);
      assert.equal(tablist(html, 'Meeting') + tablist(html, 'Summaries'), '', id);
      assert.equal(!!buttonOf(stripOf(html), 'meeting-panel-open'), panelSaved.open === false);
      // The one column has no tabs, so it keeps its own heading (hidden when wide).
      assert.match(sideOf(html), /<\/div><h3 class="ws-mtg-side-title">Action items<\/h3><div [^>]*role="tabpanel"/);
    }
  }
  assert.doesNotMatch(bodyOf(withPanel()), /alone/);
});

test('while the transcript is being saved, or couldn’t be, its tab says so as today, and the summary stays', () => {
  const s = snapshot();
  const draw = () => withPanel({ selected: 'mtg-release', ...onPanel('transcript', false, 'mtg-release') }, { s });
  const { data } = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-release');
  delete data.saveError;
  assert.match(sideOf(draw()), /Saving the transcript from Teams[^]*It shows here in a moment/);
  data.saveError = { code: 'offline', message: 'No connection.' };
  assert.match(sideOf(draw()), /Couldn’t get the transcript from Teams[^]*No connection\.[^]*data-action="meeting-download"/);
  assert.match(draw(), /<div class="ws-mtg-main[^]*No Meeting notes yet\.[^]*<aside/);
  data.saveError = { code: 'cancelled' };
  assert.match(sideOf(draw()), /Saving the transcript stopped/);
  // A transcript that can't be read leaves the summary as it is.
  const gone = withPanel(onPanel('transcript'), { reads: () => ({ transcript: { error: { code: 'folder_missing' } }, docs: { 'meeting-notes': { text: '## The notes' } } }) });
  assert.match(sideOf(gone), /This meeting’s folder is gone/);
  assert.match(gone, /The notes<\/h[^]*<aside/);
});

test('an unsaved "+ Add" task is drawn as typed, in its meeting only and escaped', () => {
  const draft = { id: 'mtg-philips', text: 'Call "Sam" <b>', owner: 'anouk.bakker@philips.example' };
  const s = snapshot();
  const people = mcOf(s, 'mtg-philips').people;
  const other = people.find(p => p.address && !p.me);
  const form = html => html.match(/<form class="ws-mtg-add-task"[^]*?<\/form>/)?.[0] || '';
  const html = form(withPanel({ addOpen: true, addDraft: { ...draft, owner: other.address } }));
  assert.match(html, /name="text"[^>]* value="Call &quot;Sam&quot; &lt;b&gt;"/);
  assert.match(html, new RegExp(`<option value="${other.address}" selected>`));
  assert.equal(html.match(/ selected>/g).length, 1);
  assert.match(form(withPanel({ addOpen: true, addDraft: { ...draft, owner: '' } })), /<option value="" selected>Nobody yet/);
  const empty = form(withPanel({ addOpen: true }));
  assert.ok(empty);
  assert.equal(form(withPanel({ addOpen: true, addDraft: { ...draft, id: 'mtg-roadmap' } })), empty, 'another meeting’s');
  assert.doesNotMatch(empty, /value="Call/);
  assert.equal(form(withPanel({ addDraft: draft })), '', 'closed');
  assert.doesNotMatch(html, /aria-busy|readonly/);
});

test('"+ Add" is drawn locked, with the same text and nothing new to read, while its task is saved, in its meeting only', () => {
  const draft = { id: 'mtg-philips', text: 'Call Sam', owner: '' };
  const form = html => html.match(/<form class="ws-mtg-add-task"[^]*?<\/form>/)?.[0] || '';
  const open = form(withPanel({ addOpen: true, addDraft: draft }));
  const sent = { 'mtg-philips': { text: draft.text, owner: draft.owner, saving: true } };
  const locked = form(withPanel({ addOpen: true, addSent: sent, addDraft: { ...draft, id: 'mtg-roadmap', text: 'Another meeting’s' } }));
  assert.match(locked, /^<form [^>]* aria-busy="true"/);
  assert.match(locked, /<input [^>]*name="text"[^>]* readonly/);
  assert.equal(locked.replace(' aria-busy="true"', '').replace(' readonly', ''), open, 'not disabled, so what has the focus keeps it');
  assert.doesNotMatch(form(withPanel({ addOpen: true, addSent: { 'mtg-roadmap': sent['mtg-philips'] } })), /aria-busy|readonly|Call Sam/);
  // Refused, it is there unlocked.
  assert.equal(form(withPanel({ addOpen: true, addSent: { 'mtg-philips': { ...sent['mtg-philips'], saving: false } } })), open);
});

test('the page’s Reset is offered when its layout or the saved panel differs from its default (the setting’s); in Default only for its layout', () => {
  const views = [[meetings, MEETINGS_DOCK], [meetingSections, MEETING_SECTIONS_DOCK]];
  // By the Side panel setting: what is saved that looks as the default does, and what differs.
  const cases = {
    unset: [[{ open: true }, { tab: 'items' }, { w: 360 }, { w: 360, open: true, tab: 'items' }], [{ w: 400 }, { open: false }, { tab: 'transcript' }, { tab: 'files' }]],
    items: [[{ open: true }, { tab: 'items' }, { w: 360 }], [{ w: 400 }, { open: false }, { tab: 'transcript' }]],
    transcript: [[{ open: true }, { tab: 'transcript' }], [{ tab: 'items' }, { open: false }, { w: 300 }]],
    closed: [[{ open: false }, { tab: 'items' }], [{ open: true }, { tab: 'transcript' }, { w: 600 }]],
  };
  for (const [setting, [same, differs]] of Object.entries(cases)) {
    const s = snapshot();
    if (setting !== 'unset') s.settings.meetings = { ...s.settings.meetings, sidePanel: setting };
    for (const [draw, def] of views) {
      const layout = normalizeDock(def, null);
      const offered = (panelSaved, at = layout, view = {}) => {
        const html = draw(s, { state: { meetings: { ...newMeetingsView(), selected: 'mtg-philips', ...view }, tasks: newTasksView() }, now: NOW, banners: '', panelSaved, dock: { layouts: { meetings: at }, locked: false } });
        const items = [...html.matchAll(/<button[^>]*data-action="dock-reset"[^>]*>/g)].map(m => !/ disabled/.test(m[0]));
        assert.ok(items.length && items.every(x => x === items[0]));
        return items[0];
      };
      const compact = draw === meetings;
      const what = saved => `${setting} ${compact ? 'Compact' : 'Default'} ${JSON.stringify(saved)}`;
      assert.deepEqual([{}, undefined].map(x => offered(x)), [false, false]);
      for (const saved of same) assert.equal(offered(saved), false, what(saved));
      for (const saved of differs) assert.equal(offered(saved), compact, what(saved));
      assert.equal(offered({}, layout, { panel: { id: 'mtg-philips', tab: 'files', show: true } }), false, 'a tab opened for one meeting isn’t saved');
      for (const saved of [{}, { w: 400 }, same[0]]) assert.equal(offered(saved, setCollapsed(layout, def, 'mtg-list', true).layout), true);
    }
  }
});

// ---------------------------------------------------------------- Task 7: what a draw keeps its place and focus by

test('§ 9 the main area and the panel say what their scroll position is kept for: meeting and document, tab and meeting', () => {
  const at = (view = {}, ctx = {}) => [...withPanel(view, ctx).matchAll(/<(?:div|aside|section) class="([^" ]*)[^>]* data-scroll="([^"]*)"/g)].map(x => [x[1], x[2]]);
  const main = key => ['ws-mtg-main', `main|mtg-philips|${key}`];
  const side = tab => ['ws-mtg-side', `${tab}|mtg-philips`];
  for (const tab of ['items', 'transcript', 'files']) {
    for (const narrow of [{}, narrowOn(tab)]) assert.deepEqual(at({ ...onPanel(tab), ...narrow }), [main('meeting-notes'), side(tab)], 'narrow and wide share them');
  }
  const chosen = { summaryTab: { 'mtg-philips': 'doc:short-summary' } };
  assert.deepEqual(at(chosen, { panelSaved: { open: false } }), [main('short-summary')]);
  const s = snapshot();
  const ed = { editing: { meetingId: 'mtg-philips', docId: 'short-summary', name: 'Short summary', version: 1, rev: 1, draft: 'x', original: 'x', conflict: null, mine: null } };
  assert.deepEqual(at({ ...chosen, ...ed }), [main('short-summary|edit'), side('items')], 'the editor has its own');
  assert.deepEqual(at({ compare: true }), [main('compare')], 'and so has Side by side');
  // A document not made yet, and, without a transcript, the one narrow column too.
  assert.match(at({ selected: 'mtg-roadmap' }, { s })[0][1], /^main\|mtg-roadmap\|tpl:/);
  assert.deepEqual(at({ selected: 'mtg-northwind' }).map(x => x[0]), ['ws-mtg-body', 'ws-mtg-main', 'ws-mtg-side']);
  assert.equal(at({ selected: 'mtg-northwind' })[0][1], at({ selected: 'mtg-northwind' })[1][1]);
  // An id is a provider's value.
  for (const x of s.records) if (x.id === 'mtg-philips') x.id = 'a"<b>';
  const html = withPanel({ selected: 'a"<b>' }, { s });
  assert.ok(html.includes('data-scroll="main|a&quot;&lt;b&gt;|') && html.includes('data-scroll="items|a&quot;&lt;b&gt;"') && !html.includes('data-scroll="main|a"'));
});

test('§ 9 the divider and "+ Add"’s button can be told apart, so a draw keeps the focus on them; Default’s button is as it was', () => {
  const [divider] = withPanel().match(/<div class="ws-mtg-grip"[^>]*>/) || [];
  assert.match(divider, / data-divider="meeting-panel"/);
  const submit = html => html.match(/<form class="ws-mtg-add-task"[^]*?<\/form>/)?.[0].match(/<button [^>]*>/)?.[0];
  assert.match(submit(withPanel({ addOpen: true })), /type="submit"[^>]* data-add="mtg-philips"/);
  const html = meetingSections(snapshot(), { state: { meetings: { ...newMeetingsView(), selected: 'mtg-philips', pane: 'tasks' } }, now: NOW, banners: '', dock: { layouts: { meetings: activateTab(normalizeDock(MEETING_SECTIONS_DOCK, null), 'mtg-tasks') }, locked: false } });
  assert.equal(submit(html), '<button type="submit" class="ws-btn ws-btn-secondary">');
  assert.doesNotMatch(html, /data-scroll=|data-divider=|data-add=/);
});
