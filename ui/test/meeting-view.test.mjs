// The task targets a meeting's Tasks section accepts its tasks to review into: the local board,
// a provider, and the active one.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { activeTaskTarget, addedLine, localTaskTarget, providerTaskTarget } from '../workspace/task-target.js';

test('the local task target moves to todo and reports a failure per task', async () => {
  const calls = [];
  const target = localTaskTarget({
    moveTask: async (id, status, opts) => {
      calls.push([id, status, opts]);
      if (id === 'bad') throw new Error('nope');
    },
  });
  assert.equal(target.label, 'Tasks');
  const added = await target.add(['task-endpoint', 'bad']);
  assert.deepEqual(added, { done: ['task-endpoint'], failed: [{ id: 'bad', message: 'nope' }] });
  assert.deepEqual(calls[0], ['task-endpoint', 'todo', { log: 'Accepted from review' }]);
  assert.equal('undo' in target, false, 'no Undo: nothing in the window takes an add back');
});

test('providerTaskTarget is labelled with the provider and moves each task once', async () => {
  const moved = [];
  const target = providerTaskTarget({ label: 'Todoist', moveTask: async (id, status, opts) => { moved.push([id, status, opts]); } });
  assert.equal(target.label, 'Todoist');
  assert.deepEqual(await target.add(['a', 'b']), { done: ['a', 'b'], failed: [] });
  assert.deepEqual(moved, [['a', 'todo', { log: 'Accepted from review' }], ['b', 'todo', { log: 'Accepted from review' }]]);
});

test('the active task target follows taskProvider.active, and the add toasts name it', async () => {
  const s = { taskProvider: { active: 'local', name: 'Connect' }, records: [] };
  const moved = [];
  const target = activeTaskTarget({ snap: () => s, moveTask: async id => { moved.push(id); } });
  assert.equal(target.label, 'Tasks');
  assert.equal(addedLine(s, 'Task added to To do.'), 'Task added to To do.');
  s.taskProvider = { active: 'plugin:todoist', name: 'Todoist' };
  assert.equal(target.label, 'Todoist');
  assert.equal(addedLine(s, 'Task added to To do.'), 'Added to Todoist');
  await target.add(['x']);
  assert.deepEqual(moved, ['x']);
  s.taskProvider = { active: 'local', name: 'Connect' };
  assert.equal(target.label, 'Tasks', 'back to Local');
});
