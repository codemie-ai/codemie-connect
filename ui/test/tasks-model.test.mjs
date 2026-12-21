// Tasks board model: statuses of old and new commitments, whose task it is, filters, sorting,
// placing a dropped card, due chips and the done tasks behind Show older.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  taskStatus, isMine, meOf, filterTasks, isDueTodayOrOverdue, sortTasks, orderBetween, dueInfo, splitDone, COLUMNS, columnName, laneCounts, quoteTime, quickDates, DEFAULT_FILTERS, previewTaskSave, previewTaskDelete,
  isArchived, archivedTasks, archiveGroups, newTasksView, tasksOf, providerInUse,
} from '../workspace/tasks-model.js';
import { formatDate, dateFromKey } from '../workspace/format.js';
import { readFileSync } from 'node:fs';
import { buildSnapshot, withTasks } from './fixtures/workspace-fixture.mjs';

// Wed 18 Nov 2026, 12:00 UTC.
const NOW = Date.UTC(2026, 10, 18, 12);
const snapshot = () => withTasks(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
const tasks = s => s.records.filter(r => r.kind === 'commitment');
const ids = list => list.map(r => r.id).sort();
const ME = { name: 'Taylor Morgan', aliases: ['Tay'], address: 'taylor.morgan@example.test' };

test('legacy commitments read as todo or done', () => {
  assert.equal(taskStatus({ data: { text: 'Book the room', done: false } }), 'todo');
  assert.equal(taskStatus({ data: { text: 'Share notes', done: true } }), 'done');
  assert.equal(taskStatus({ data: { text: 'x', status: 'waiting', done: false } }), 'waiting');
  assert.equal(taskStatus({ data: { text: 'x', status: 'later', done: true } }), 'done');
  assert.equal(taskStatus({ data: {} }), 'todo');
  const s = snapshot();
  assert.equal(taskStatus(s.records.find(r => r.id === 'commit-1')), 'todo');
  assert.equal(taskStatus(s.records.find(r => r.id === 'commit-3')), 'done');
  assert.deepEqual(COLUMNS, ['review', 'todo', 'doing', 'waiting', 'done']);
  assert.deepEqual(COLUMNS.map(c => columnName(c, {})), ['To review', 'To do', 'In progress', 'Waiting', 'Done']);
  assert.equal(columnName('todo', { meetings: { columns: { todo: 'Next up' } } }), 'Next up');
  assert.equal(columnName('dismissed', { meetings: { columns: { dismissed: 'Gone' } } }), 'Dismissed');
});

test('isMine: "You", my address and my aliases are mine; another address is not', () => {
  for (const owner of ['You', 'you', 'TAYLOR.MORGAN@example.test', 'Taylor Morgan', ' tay ']) assert.ok(isMine({ data: { owner } }, ME), owner);
  for (const owner of ['jordan.lee@example.test', 'Jordan', '', null, undefined]) assert.ok(!isMine({ data: { owner } }, ME), String(owner));
  // A body works as well as a record; signed out, only "You" is mine.
  assert.ok(isMine({ owner: 'taylor.morgan@example.test' }, ME));
  assert.ok(isMine({ owner: 'You' }, { name: '', aliases: [], address: null }));
  assert.ok(!isMine({ owner: 'Taylor Morgan' }, { name: '', aliases: [], address: null }));
  assert.deepEqual(meOf(snapshot()), { name: 'Taylor Morgan', aliases: [], address: 'taylor.morgan@example.test' });
  assert.deepEqual(meOf(buildSnapshot(NOW, { connected: false })), { name: '', aliases: [], address: null });
});

test('filters: I owe, owed to me, nobody named, person, meeting, overdue, this week, no date, search', () => {
  const s = snapshot();
  const me = meOf(s);
  const all = tasks(s);
  const run = filters => ids(filterTasks(all, { ...DEFAULT_FILTERS, ...filters }, me, NOW, { zone: 'UTC', meetingTitle: id => s.records.find(r => r.kind === 'meeting' && r.id === id)?.data.title }));
  // Dismissed tasks are never on the board.
  assert.ok(!run({}).includes('task-dashboard'));
  assert.equal(run({}).length, all.length - 1);
  assert.deepEqual(run({ who: 'me' }), ['commit-1', 'commit-2', 'commit-3', 'task-demo', 'task-room']);
  assert.deepEqual(run({ who: 'others' }), ['task-bug', 'task-hr', 'task-legal', 'task-names', 'task-pilot', 'task-share']);
  assert.deepEqual(run({ who: 'nobody' }), ['task-tenant']);
  assert.deepEqual(run({ person: 'JORDAN.LEE@example.test' }), ['task-hr', 'task-share']);
  assert.deepEqual(run({ meeting: 'ev-sync' }), ['task-bug', 'task-legal', 'task-names']);
  assert.deepEqual(run({ due: 'overdue' }), ['task-legal']);
  // The rest of this week (Wed 18 Nov to Sun 22 Nov), overdue included.
  assert.deepEqual(run({ due: 'week' }), ['commit-1', 'task-demo', 'task-legal', 'task-share']);
  assert.deepEqual(run({ due: 'none' }), ['commit-2', 'commit-3', 'task-bug', 'task-hr', 'task-pilot', 'task-room', 'task-tenant']);
  // Search: the task, its owner's name and its meeting's title.
  assert.deepEqual(run({ q: 'legal' }), ['task-legal']);
  assert.deepEqual(run({ q: 'priya' }), ['commit-1', 'task-bug', 'task-pilot']);
  assert.deepEqual(run({ q: 'parnell' }), ['task-bug', 'task-demo', 'task-legal', 'task-names']);
  // Combined: others' overdue tasks.
  assert.deepEqual(run({ who: 'others', due: 'overdue' }), ['task-legal']);
  // Counts per lane are the open tasks (to review, to do, in progress, waiting).
  assert.deepEqual(laneCounts(all, me), { all: 9, me: 3, others: 5, nobody: 1 });
});

test('overdue cards sort first in every column except Done', () => {
  const card = (id, order, status, due) => ({ id, updatedAt: 0, data: { text: id, order, status, due } });
  const todo = [card('a', 1, 'todo', null), card('b', 2, 'todo', '2026-11-10'), card('c', 3, 'todo', '2026-11-30'), card('d', 0.5, 'todo', '2026-11-17')];
  assert.deepEqual(todo.sort((x, y) => sortTasks(x, y, NOW, 'UTC')).map(x => x.id), ['d', 'b', 'a', 'c']);
  const done = [card('a', 1, 'done', null), card('b', 2, 'done', '2026-11-10')];
  assert.deepEqual(done.sort((x, y) => sortTasks(x, y, NOW, 'UTC')).map(x => x.id), ['a', 'b']);
  // A commitment from before the board sorts by when it last changed.
  const legacy = [{ id: 'old', updatedAt: 1_795_000_100, data: { text: 'old' } }, { id: 'new', updatedAt: 0, data: { text: 'new', order: 1_795_000_050 } }];
  assert.deepEqual(legacy.sort((x, y) => sortTasks(x, y, NOW, 'UTC')).map(x => x.id), ['new', 'old']);
});

test('orderBetween puts a dropped card between its neighbours and at the ends', () => {
  assert.equal(orderBetween(1, 2), 1.5);
  assert.equal(orderBetween(5, null), 6);
  assert.equal(orderBetween(null, 5), 4);
  assert.equal(orderBetween(null, null), 0);
  assert.equal(orderBetween(1_795_000_000, 1_795_000_001), 1_795_000_000.5);
  // Repeated drops into the same gap keep landing strictly between.
  let low = 1;
  const high = 2;
  for (let i = 0; i < 30; i++) {
    const next = orderBetween(low, high);
    assert.ok(next > low && next < high, `${next}`);
    low = next;
  }
});

test('dueInfo labels yesterday, today, tomorrow, weekday and date with the right tone', () => {
  const at = key => dateFromKey(key);
  assert.deepEqual(dueInfo('2026-11-17', NOW, 'UTC'), { tone: 'overdue', text: 'Yesterday', title: 'Overdue by 1 day' });
  assert.deepEqual(dueInfo('2026-11-18', NOW, 'UTC'), { tone: 'today', text: 'Today', title: 'Due today' });
  assert.deepEqual(dueInfo('2026-11-19', NOW, 'UTC'), { tone: 'soon', text: 'Tomorrow', title: 'Due tomorrow' });
  const friday = dueInfo('2026-11-20', NOW, 'UTC');
  assert.equal(friday.tone, 'soon');
  assert.equal(friday.text, formatDate(at('2026-11-20'), undefined, { weekday: 'short' }));
  const later = dueInfo('2026-12-01', NOW, 'UTC');
  assert.equal(later.tone, 'later');
  assert.equal(later.text, formatDate(at('2026-12-01'), undefined, { month: 'short', day: 'numeric' }));
  const old = dueInfo('2026-11-10', NOW, 'UTC');
  assert.equal(old.tone, 'overdue');
  assert.equal(old.text, formatDate(at('2026-11-10'), undefined, { month: 'short', day: 'numeric' }));
  assert.equal(old.title, 'Overdue by 8 days');
  // Today is the workspace's today: 23:30 UTC is already the 19th in Kyiv.
  assert.equal(dueInfo('2026-11-19', Date.UTC(2026, 10, 18, 23, 30), 'Europe/Kyiv').tone, 'today');
  for (const none of [null, '', 'soon', '2026-13-01']) assert.equal(dueInfo(none, NOW, 'UTC'), null, String(none));
  assert.deepEqual(quickDates(NOW, 'UTC'), [['Today', '2026-11-18'], ['Tomorrow', '2026-11-19'], ['Friday', '2026-11-20'], ['Next week', '2026-11-23']]);
  // On a Friday, "Friday" is the next one.
  assert.deepEqual(quickDates(Date.UTC(2026, 10, 20, 9), 'UTC')[2], ['Friday', '2026-11-27']);
  assert.equal(quoteTime(173), '2:53');
  assert.equal(quoteTime(3725.4), '1:02:05');
  assert.equal(quoteTime(null), '');
});

test('done tasks older than doneDays are in the Archive', () => {
  const s = snapshot();
  const done = tasks(s).filter(r => taskStatus(r) === 'done');
  const { shown, archived } = splitDone(done, 14, NOW);
  // commit-3 has no doneAt: when it last changed counts.
  assert.deepEqual(ids(shown), ['commit-3', 'task-pilot']);
  assert.deepEqual(ids(archived), ['task-room']);
  assert.deepEqual(ids(splitDone(done, 60, NOW).archived), []);
  assert.deepEqual(ids(archivedTasks(s, NOW)), ['task-room']);
  s.settings.meetings = { doneDays: 60 };
  assert.deepEqual(archivedTasks(s, NOW), []);
});

test('isArchived: by hand, after doneDays, and restored tasks start their days again', () => {
  const sec = days => Math.floor((NOW - days * 86_400_000) / 1000);
  const task = (status, data = {}) => ({ id: 't', updatedAt: sec(100), data: { text: 't', status, done: status === 'done', ...data } });
  assert.ok(isArchived(task('done', { doneAt: sec(15) }), 14, NOW));
  assert.ok(!isArchived(task('done', { doneAt: sec(13) }), 14, NOW));
  assert.ok(isArchived(task('done', { doneAt: sec(2), archivedAt: sec(1) }), 14, NOW));
  // Restored a day ago, done a month ago: on the board for 13 more days.
  assert.ok(!isArchived(task('done', { doneAt: sec(30), restoredAt: sec(1) }), 14, NOW));
  assert.ok(isArchived(task('done', { doneAt: sec(30), restoredAt: sec(15) }), 14, NOW));
  // Only done tasks are ever archived; a dismissed one is shown nowhere.
  assert.ok(!isArchived(task('todo', { doneAt: sec(30), archivedAt: sec(20) }), 14, NOW));
  const s = snapshot();
  assert.equal(taskStatus(s.records.find(r => r.id === 'task-dashboard')), 'dismissed');
  assert.ok(!archivedTasks(s, NOW).some(r => r.id === 'task-dashboard'));
});

test('the Archive: grouped by the month a task was done, searched and filtered by person', () => {
  const day = (y, m, d) => Date.UTC(y, m, d, 12) / 1000;
  const task = (id, doneAt, data = {}) => ({ id, updatedAt: doneAt, data: { text: id, status: 'done', done: true, doneAt, ...data } });
  const list = [task('nov-2', day(2026, 10, 2)), task('oct-30', day(2026, 9, 30)), task('nov-14', day(2026, 10, 14))];
  const groups = archiveGroups(list, 'UTC');
  assert.deepEqual(groups.map(g => [g.key, g.label, g.items.map(r => r.id)]), [
    ['2026-11', 'November 2026', ['nov-14', 'nov-2']],
    ['2026-10', 'October 2026', ['oct-30']],
  ]);
  // Midnight on 1 Nov in Kyiv is still October in UTC.
  assert.equal(archiveGroups([task('edge', Date.UTC(2026, 9, 31, 23) / 1000)], 'Europe/Kyiv')[0].key, '2026-11');
  // Its search and person filter are the board's.
  const s = snapshot();
  const me = meOf(s);
  const all = tasks(s).filter(r => taskStatus(r) === 'done');
  const run = filters => ids(filterTasks(all, { ...DEFAULT_FILTERS, ...filters }, me, NOW, { zone: 'UTC' }));
  assert.deepEqual(run({ q: 'PILOT' }), ['task-pilot']);
  assert.deepEqual(run({ person: 'priya.n@example.test' }), ['task-pilot']);
  assert.deepEqual(run({ person: me.address }), ['commit-3', 'task-room']);
  assert.deepEqual(run({}), ids(all));
});

test('a task save or delete shows on the board before native has it, as native will store it', () => {
  const s = withTasks(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  const task = id => s.records.find(r => r.id === id);
  const shownTask = (snap, id) => snap.records.find(r => r.id === id);
  const review = s.records.find(r => r.kind === 'commitment' && taskStatus(r) === 'review');
  // Accept: its column and order; the snapshot it came from stays as it was.
  const accepted = previewTaskSave(s, { id: review.id, status: 'todo', order: 99, log: 'Accepted from review' }, { now: NOW });
  assert.equal(taskStatus(shownTask(accepted, review.id)), 'todo');
  assert.equal(shownTask(accepted, review.id).data.order, 99);
  assert.equal(shownTask(accepted, review.id).data.log, undefined, 'the log is history, not a field');
  assert.equal(taskStatus(task(review.id)), 'review');
  // Done and back: the done flag and when (seconds), as task_save sets them.
  const done = previewTaskSave(s, { id: review.id, status: 'done' }, { now: NOW });
  assert.deepEqual([shownTask(done, review.id).data.done, shownTask(done, review.id).data.doneAt], [true, NOW / 1000]);
  const back = previewTaskSave(done, { id: review.id, status: 'doing' }, { now: NOW });
  assert.deepEqual([shownTask(back, review.id).data.done, shownTask(back, review.id).data.doneAt], [false, null]);
  // A new owner without a name drops the old owner's name; a text is trimmed.
  const owned = previewTaskSave(s, { id: review.id, owner: 'someone@example.test', text: '  Ship it  ' }, { now: NOW });
  assert.equal(shownTask(owned, review.id).data.ownerName, null);
  assert.equal(shownTask(owned, review.id).data.text, 'Ship it');
  // A new task shows under the id native gives it (the write's operation id), at the end of its
  // column; a save of nothing to show (no text, no id) has no preview.
  const added = previewTaskSave(s, { text: ' Book the room ', owner: null, due: null, status: 'doing' }, { operationId: 'op-1', now: NOW });
  const fresh = shownTask(added, 'op-1');
  assert.deepEqual([fresh.kind, fresh.data.text, taskStatus(fresh), fresh.data.done], ['commitment', 'Book the room', 'doing', false]);
  assert.ok(fresh.data.order > Math.max(...s.records.filter(r => r.kind === 'commitment').map(r => Number(r.data.order) || 0)), 'at the end');
  assert.equal(previewTaskSave(s, { text: 'New' }, {}), null);
  assert.equal(previewTaskSave(s, { id: 'gone', status: 'todo' }, { now: NOW }), null);
  // Undo of a delete: the task comes back under its own id.
  assert.equal(shownTask(previewTaskSave(s, { id: 'back', text: 'Restored', status: 'todo' }, { now: NOW }), 'back').data.text, 'Restored');
  // Delete: gone at once.
  assert.equal(shownTask(previewTaskDelete(s, { id: review.id }), review.id), undefined);
  assert.equal(previewTaskDelete(s, { id: 'gone' }), null);
  // Archive and back, as task_save keeps them: only while done, and Done again starts afresh.
  const pair = (snap, id) => [shownTask(snap, id).data.archivedAt, shownTask(snap, id).data.restoredAt];
  const archived = previewTaskSave(s, { id: 'task-pilot', archivedAt: 1_795_000_000, log: 'Archived' }, { now: NOW });
  assert.deepEqual(pair(archived, 'task-pilot'), [1_795_000_000, undefined]);
  assert.ok(isArchived(shownTask(archived, 'task-pilot'), 14, NOW));
  const restored = previewTaskSave(archived, { id: 'task-pilot', archivedAt: null, restoredAt: 1_795_000_100 }, { now: NOW });
  assert.deepEqual(pair(restored, 'task-pilot'), [null, 1_795_000_100]);
  const reopened = previewTaskSave(archived, { id: 'task-pilot', status: 'todo' }, { now: NOW });
  assert.deepEqual(pair(reopened, 'task-pilot'), [null, null]);
  const redone = previewTaskSave(reopened, { id: 'task-pilot', status: 'done' }, { now: NOW });
  assert.deepEqual(pair(redone, 'task-pilot'), [null, null]);
  assert.deepEqual(pair(previewTaskSave(s, { id: review.id, archivedAt: 5 }, { now: NOW }), review.id), [null, null], 'not done: not archived');
});

test('the page opens on the board, not the Archive', () => {
  assert.deepEqual(newTasksView('list'), {
    view: 'list', filters: { ...DEFAULT_FILTERS }, drawer: null, quickAdd: null, archive: false, archiveQ: '', archivePerson: '',
  });
});

const provider = (over = {}) => ({ plugin: 'todoist', name: 'Todoist', state: 'read', inUse: true, tasks: [{ id: 'p1', text: 'Provider task', status: 'todo', owner: 'You', meetingId: null, due: null, updatedAt: 5 }], ...over });
const withProvider = over => ({ records: [{ id: 'c1', kind: 'commitment', data: { text: 'Local', status: 'todo' } }], taskProvider: provider(over) });

test('tasksOf_returns_provider_tasks_when_in_use', () => {
  const s = withProvider();
  const list = tasksOf(s);
  assert.equal(list.length, 1);
  assert.equal(list[0].id, 'p1');
  assert.equal(list[0].provider, true);
  assert.equal(list[0].kind, 'commitment');
  assert.equal(list[0].source, 'plugin:todoist');
  assert.equal(list[0].data.text, 'Provider task');
  assert.equal(providerInUse(s), true);
});

test('tasksOf_returns_commitments_when_not_in_use_or_unreadable', () => {
  for (const s of [withProvider({ inUse: false }), withProvider({ state: 'unreadable', inUse: false }), { ...withProvider(), taskProvider: null }]) {
    assert.deepEqual(tasksOf(s).map(r => r.id), ['c1']);
    assert.equal(providerInUse(s), false);
  }
});

test('tasksOf_reads_the_contract_task_provider', () => {
  const taskProvider = JSON.parse(readFileSync(new URL('./fixtures/contract/task-provider.json', import.meta.url), 'utf8'));
  const list = tasksOf({ records: [{ id: 'c1', kind: 'commitment', data: { text: 'Local' } }], taskProvider });
  assert.deepEqual(list.map(r => r.id), ['p1', 'p2']);
  assert.equal(list[0].source, `plugin:${taskProvider.plugin}`);
  assert.equal(list[0].data.ownerName, 'Ann Lee');
  assert.equal(list[0].data.due, '2027-01-15');
  assert.equal(list[0].data.meetingId, 'mt1');
  assert.equal(list[1].data.owner, 'You');
});

test('the_archive_holds_connects_own_tasks_only_never_the_providers', () => {
  const longAgo = Math.floor((NOW - 40 * 86_400_000) / 1000);
  const s = withProvider({
    tasks: [
      { id: 'p-old', text: 'Done there long ago', status: 'done', doneAt: longAgo, updatedAt: 5 },
      { id: 'c-old', provider: false, text: 'Connect task done long ago', status: 'done', doneAt: longAgo, updatedAt: 5 },
    ],
  });
  s.settings = { meetings: { doneDays: 14 } };
  assert.deepEqual(archivedTasks(s, NOW).map(r => r.id), ['c-old']);
});

test('Due "today" keeps open tasks due today or overdue, as the menu bar counts them', () => {
  const fixture = JSON.parse(readFileSync(new URL('./fixtures/tasks-due-today.json', import.meta.url)));
  const records = fixture.tasks.map(data => ({ id: data.id, kind: 'task', data }));
  assert.deepEqual(records.filter(r => isDueTodayOrOverdue(r, fixture.today)).map(r => r.id), fixture.expectedIds);
  const now = Date.parse(`${fixture.today}T12:00:00Z`);
  assert.deepEqual(filterTasks(records, { ...DEFAULT_FILTERS, due: 'today' }, {}, now, { zone: 'UTC' }).map(r => r.id), fixture.expectedIds);
});
