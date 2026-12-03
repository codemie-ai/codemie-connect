// The summary-tab pins Settings keeps (`pinsOf`: a deleted template or an off plugin is not a
// pin) and the task targets the Tasks section adds to (the local board, a provider, the active
// one). Checked against the fixture meetings (`withMeetings`).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { buildSnapshot, withMeetings } from './fixtures/workspace-fixture.mjs';
import { pinsOf } from '../workspace/meeting-view-model.js';
import { activeTaskTarget, addedLine, localTaskTarget, providerTaskTarget } from '../workspace/task-target.js';

const NOW = Date.UTC(2026, 10, 18, 15, 20);
const snapshot = () => withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);

test('a deleted template or an off plugin is not a pin', () => {
  const s = snapshot();
  s.settings.meetings.summaryTabs = ['deleted-template', 'plugin:off', 'short-summary', 'plugin:on-plugin'];
  assert.deepEqual(pinsOf(s, [{ id: 'on-plugin', name: 'On' }]), ['short-summary', 'plugin:on-plugin']);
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
