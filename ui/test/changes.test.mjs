// Reads by revision: a delta from native's `changes_since` applied to the snapshot the window
// holds (ui/workspace/changes.js), against the contract fixture written by changes.rs.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { applyChanges, recordKey } from '../workspace/changes.js';

const fixture = JSON.parse(readFileSync(new URL('./fixtures/contract/changes-since.json', import.meta.url)));
/** Records and jobs in key order: two answers compare whatever order they came in. */
const sorted = answer => ({
  ...answer,
  snapshot: {
    ...answer.snapshot,
    records: [...answer.snapshot.records].sort((a, b) => recordKey(a).localeCompare(recordKey(b))),
    jobs: [...answer.snapshot.jobs].sort((a, b) => String(a.id).localeCompare(String(b.id))),
  },
});

test('applyChanges brings the fixture’s before to its after', () => {
  const next = applyChanges(fixture.before, fixture.delta);
  assert.deepEqual(sorted(next), sorted(fixture.after));
  // The snapshot it came from stays as it was.
  assert.ok(fixture.before.snapshot.records.some(r => r.id === 'task-gone'));
});

test('a reset delta gives null', () => {
  assert.equal(applyChanges(fixture.before, { reset: true }), null);
  assert.equal(applyChanges(null, fixture.delta), null);
});

test('jobs stay newest first and at most 300; a whole list replaces them', () => {
  const job = (id, dueAt) => ({ id, dueAt, kind: 'sync', state: 'queued' });
  const before = { ...fixture.before, snapshot: { ...fixture.before.snapshot, jobs: Array.from({ length: 300 }, (_, i) => job(`j${i}`, i)) } };
  const delta = { ...fixture.delta, jobs: [job('new', 1000)], removedJobs: [], jobsAll: false };
  const jobs = applyChanges(before, delta).snapshot.jobs;
  assert.equal(jobs.length, 300);
  assert.equal(jobs[0].id, 'new');
  assert.ok(!jobs.some(j => j.id === 'j0'), 'the oldest drops out');
  const all = applyChanges(before, { ...delta, jobs: [job('only', 5)], jobsAll: true }).snapshot.jobs;
  assert.deepEqual(all.map(j => j.id), ['only']);
});

test('automation runs come whole when a delta replaces their kind', () => {
  const run = (id, at) => ({ id, kind: 'automation_run', connectionId: null, workspaceId: 'personal', updatedAt: at, data: {} });
  const before = { ...fixture.before, snapshot: { ...fixture.before.snapshot, records: [...fixture.before.snapshot.records, run('old', 1)] } };
  const next = applyChanges(before, { ...fixture.delta, records: [run('newer', 2)], removed: [], replace: ['automation_run'] });
  assert.deepEqual(next.snapshot.records.filter(r => r.kind === 'automation_run').map(r => r.id), ['newer']);
});

test('a job written in the same second as older ones comes before them, as the newest', () => {
  const job = (id, state) => ({ id, dueAt: 1795000000, kind: 'ai_summarize', state, payload: { conversationKey: 'k' } });
  const before = { ...fixture.before, snapshot: { ...fixture.before.snapshot, jobs: [job('older', 'succeeded'), job('oldest', 'succeeded')] } };
  const next = applyChanges(before, { ...fixture.delta, jobs: [job('new', 'blocked')], removedJobs: [], jobsAll: false });
  assert.deepEqual(next.snapshot.jobs.map(j => j.id), ['new', 'older', 'oldest']);
});

test('the task provider, the menu bar, the reply voice and Ask come whole with every delta', () => {
  const parts = { taskProvider: { active: 'plugin:todoist', state: 'syncing' }, menuBar: { count: 3 }, replyVoice: { state: 'ready' }, ask: { threads: [{ id: 'ask-1' }], running: null, inMenu: true } };
  const next = applyChanges(fixture.before, { ...fixture.delta, ...parts });
  for (const [part, value] of Object.entries(parts)) assert.deepEqual(next.snapshot[part], value, part);
  // A delta without one keeps what the snapshot had.
  const { ask: _ask, ...withoutAsk } = fixture.delta;
  const kept = applyChanges({ ...fixture.before, snapshot: { ...fixture.before.snapshot, ask: parts.ask } }, withoutAsk);
  assert.deepEqual(kept.snapshot.ask, parts.ask);
});

test('a delta replaces the automation templates whole', () => {
  const template = (id, name) => ({ id, pluginId: 'people', pluginName: 'People templates', name, description: '', automation: { name } });
  const before = { ...fixture.before, snapshot: { ...fixture.before.snapshot, automationTemplates: [template('plugin.people.a', 'A'), template('plugin.people.b', 'B')] } };
  const next = applyChanges(before, { ...fixture.delta, automationTemplates: [template('plugin.people.c', 'C')] });
  assert.deepEqual(next.snapshot.automationTemplates.map(t => t.id), ['plugin.people.c']);
  // A plugin turned off: the delta's empty list empties it.
  assert.deepEqual(applyChanges(before, { ...fixture.delta, automationTemplates: [] }).snapshot.automationTemplates, []);
});
