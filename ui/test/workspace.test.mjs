import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createStore, escapeHtml, REBASE_SAFE, refreshDelay } from '../workspace/store.js';
import { runReadOnlyProbe } from '../workspace/safe-probe.js';
import { markDone } from '../workspace/inbox-done.js';
import {
  calendarDays, calendarWindow, calendarCoverage, calendarIds, calendarColor, eventSpan, eventsOnDay,
  layoutColumns, freeSlots, groupCalendarEvents,
} from '../workspace/calendar-model.js';
import {
  dayKey, addDaysToKey, minutesOfDay, initials, firstName, relativeAge, agoLabel, countdownLabel, durationLabel, greeting, colorFor, formatTime, formatDate, formatDateTime,
} from '../workspace/format.js';
import { attentionMessages, attentionSplit, messageTitle, messageText, connectionState, decisions, sourceCounts, conversation, collapseChats, retryable, visibleMessages, trackedDeadline } from '../workspace/selectors.js';
const visibleMessagesOf = s => visibleMessages(s).map(m => m.id);
import { trackedMove, snoozeUntil, filteredMessages, inbox, inboxSections, INBOX_DOCK, markAllIds, MARK_ALL_LANES, BULK_ACTIONS, laneLayout, effectiveLane, lanesDialogBody, lanesFromForm, recipientLine, visibleLanes } from '../workspace/view-inbox.js';
import { today, todayModel, WIDGETS } from '../workspace/view-today.js';
import { PRESETS } from '../workspace/today-grid.js';
import { calendar, periodTitle, eventDetails, eventActions, CALENDAR_DOCK } from '../workspace/view-calendar.js';
import { normalizeDock, resizePair, swapPanes } from '../workspace/dock-model.js';
import { attachDock } from '../workspace/dock-controller.js';
import { settings, jobLabel, workingHoursFromForm } from '../workspace/view-settings.js';
import { renderShell, NAV } from '../workspace/shell.js';
import { applyOpenTarget, bootWorkspace, notificationWorkspaceToSelect } from '../workspace/boot.js';
import { controlSelector, soleMatch } from '../workspace/ui.js';
import { tasksPage } from '../workspace/view-tasks.js';
import { saveTask, providerUndo } from '../workspace/tasks-controller.js';
import { dueInfo, newTasksView, quickDates, tasksOf } from '../workspace/tasks-model.js';
import { tasksTab as meetingTasksTab } from '../workspace/view-meeting-tabs.js';
import { meetings, makeNotesBody, shownCall } from '../workspace/view-meetings.js';
import { createMeetingsController } from '../workspace/meetings-controller.js';
import { callOfMeeting, meetingItems, newMeetingsView } from '../workspace/meetings-model.js';
import { active } from '../workspace/selectors.js';
import { MENU_BAR } from '../workspace/platform.js';
import { buildSnapshot, withTasks, withMeetings, meetingFolders, meetingContract } from './fixtures/workspace-fixture.mjs';
import { emptyCodemie } from '../workspace/codemie/model.js';
import { readFileSync } from 'node:fs';

// ---------------------------------------------------------------- store

test('the fixture snapshot carries the note templates native sends', () => {
  const native = JSON.parse(readFileSync(new URL('./fixtures/contract/note-templates.json', import.meta.url), 'utf8'));
  for (const connected of [true, false]) {
    const { noteTemplates } = buildSnapshot(Date.now(), { connected });
    assert.deepEqual(noteTemplates, native);
  }
  assert.deepEqual(native.map(t => [t.id, t.kind, t.edited]), [['meeting-notes', 'builtin', false], ['short-summary', 'builtin', false]]);
  assert.match(native[0].prompt, /^You turn one meeting transcript into meeting notes for \{\{me\}\}\./);
});

test('the probe only invokes explicit read-only inspectors', async () => {
  const calls = [];
  const inspectors = new Proxy(Object.fromEntries(['checkGit', 'checkNode', 'checkNpm', 'checkCodemie'].map(k => [k, async () => { calls.push(k); return { ok: true }; }])), {
    get(target, key) { if (!(key in target)) throw Error(`Mutation or unsupported probe: ${key}`); return target[key]; },
  });
  assert.equal(Object.keys(await runReadOnlyProbe(inspectors)).length, 4);
  assert.deepEqual(calls, ['checkGit', 'checkNode', 'checkNpm', 'checkCodemie']);
});

test('workspace mutations serialize against refreshed native revisions', async () => {
  let revision = 0;
  const mutations = [];
  const store = createStore(async (_, { request: r }) => {
    if (r.op === 'snapshot') return { snapshot: { revision, settings: { activeWorkspace: 'personal' } } };
    assert.equal(r.expectedRevision, revision);
    assert.ok(r.operationId);
    mutations.push(r.op);
    await new Promise(resolve => setTimeout(resolve, 5));
    revision++;
    return { saved: true };
  });
  await store.refresh();
  await Promise.all([store.mutate('workspace_create', { name: 'A' }), store.mutate('settings_update', { theme: 'dark' })]);
  assert.deepEqual(mutations, ['workspace_create', 'settings_update']);
  assert.equal(store.get().snapshot.revision, 2);
});

/** A native stand-in whose snapshot reads wait until the test lets them go (`reads[i].go()`); a
 *  read sees `value` as it was when the read was asked, as native does. */
function slowReads() {
  const bridge = { value: 0, reads: [], writes: [] };
  bridge.invoke = (_, { request: r }) => {
    if (r.op === 'snapshot') {
      const seen = bridge.value;
      return new Promise(resolve => bridge.reads.push({ seen, go: () => resolve({ snapshot: { revision: seen, value: seen, settings: { activeWorkspace: 'personal' } } }) }));
    }
    return new Promise(resolve => bridge.writes.push({ go: () => { bridge.value = r.data.value; resolve({ saved: true }); } }));
  };
  return bridge;
}
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

test('a write settles on its own read, not on a background read asked after it', async () => {
  const bridge = slowReads();
  const store = createStore(bridge.invoke);
  const loaded = store.refresh();
  bridge.reads[0].go();
  await loaded;
  const shown = [];
  store.subscribe(r => shown.push(r.snapshot.value));
  let settled = false;
  const write = store.mutate('layout_save', { value: 1 }).then(() => { settled = true; });
  await tick();
  bridge.writes[0].go();
  await tick();
  // The write's own read is on its way when a workspace:changed starts another one.
  assert.equal(bridge.reads.length, 2);
  const background = store.refresh();
  bridge.reads[1].go();
  await tick();
  await tick();
  // Its own read has the write: shown and settled without waiting for the later read (a full
  // snapshot of a real workspace takes about a second).
  assert.equal(settled, true);
  assert.equal(store.get().snapshot.value, 1);
  assert.deepEqual(shown, [1]);
  bridge.reads[2].go();
  await write;
  await background;
  assert.equal(store.get().snapshot.value, 1);
  assert.deepEqual(shown, [1, 1]);
});

test('changes heard while a read is on its way ask one more read after it, not one each', async () => {
  let clock = 0;
  const bridge = slowReads();
  const store = createStore(bridge.invoke, { now: () => clock });
  const loaded = store.refresh();
  bridge.reads[0].go();
  await loaded;
  clock = 10;
  const first = store.refreshAfter(10);
  assert.equal(bridge.reads.length, 2);
  // A sync round announces each Graph request: three more while that read is on its way.
  const later = [20, 30, 40].map(at => { clock = at; return store.refreshAfter(at); });
  assert.equal(bridge.reads.length, 2, 'one read on its way; the rest wait for it');
  bridge.value = 7;
  bridge.reads[1].go();
  await first;
  await tick();
  assert.equal(bridge.reads.length, 3, 'one more, for everything heard meanwhile');
  bridge.reads[2].go();
  const answers = await Promise.all(later);
  assert.ok(answers.every(a => a.snapshot.value === 7));
  assert.equal(bridge.reads.length, 3);
});

test('a read that lands after a newer one is dropped: the view never goes back', async () => {
  const bridge = slowReads();
  const store = createStore(bridge.invoke);
  const shown = [];
  store.subscribe(r => shown.push(r.snapshot.value));
  const older = store.refresh();
  bridge.value = 1;
  const newer = store.refresh();
  bridge.reads[1].go();
  await newer;
  bridge.reads[0].go();
  // The overtaken read settles with the newer state.
  assert.equal((await older).snapshot.value, 1);
  assert.equal(store.get().snapshot.value, 1);
  assert.deepEqual(shown, [1]);
});

test('a read asked while a write is sent, landing before the write’s own read, is not shown', async () => {
  const bridge = slowReads();
  const store = createStore(bridge.invoke);
  const loaded = store.refresh();
  bridge.reads[0].go();
  await loaded;
  const shown = [];
  store.subscribe(r => shown.push(r.snapshot.value));
  const write = store.mutate('meeting_set', { value: 1 });
  await tick();
  // Native may answer this read before it applies the write.
  const background = store.refresh();
  bridge.writes[0].go();
  await tick();
  assert.equal(bridge.reads.length, 3);
  bridge.reads[1].go();
  await background;
  // Drawn, it would put back the switch the person just turned on.
  assert.deepEqual(shown, []);
  bridge.reads[2].go();
  await write;
  assert.deepEqual(shown, [1]);
  assert.equal(store.get().snapshot.value, 1);
});

test('a workspace:changed heard before a read was asked needs no read of its own', async () => {
  let clock = 0;
  const bridge = slowReads();
  const store = createStore(bridge.invoke, { now: () => clock });
  const loaded = store.refresh();
  bridge.reads[0].go();
  await loaded;
  // A write: native announces its change before it answers, then the write reads.
  const write = store.mutate('task_save', { value: 1 });
  await tick();
  clock = 10;
  const heard = clock;
  bridge.writes[0].go();
  clock = 20;
  await tick();
  assert.equal(bridge.reads.length, 2);
  // The echo of the write's own change: its own read, asked after it, already brings it.
  const echo = store.refreshAfter(heard);
  assert.equal(bridge.reads.length, 2);
  bridge.reads[1].go();
  await write;
  assert.equal((await echo).snapshot.value, 1);
  // A change heard after the last read was asked is read.
  clock = 30;
  const later = store.refreshAfter(clock);
  assert.equal(bridge.reads.length, 3);
  bridge.reads[2].go();
  await later;
});

test('a background read that lands while a write is being sent is not shown; the write’s own read is', async () => {
  const bridge = slowReads();
  const store = createStore(bridge.invoke);
  const loaded = store.refresh();
  bridge.reads[0].go();
  await loaded;
  const shown = [];
  store.subscribe(r => shown.push(r.snapshot.value));
  // A workspace:changed read asked before the write lands while the write is on its way: drawn,
  // it would put back the switch the person just turned on.
  const background = store.refresh();
  const write = store.mutate('meeting_set', { value: 1 });
  await tick();
  bridge.reads[1].go();
  await background;
  assert.deepEqual(shown, []);
  bridge.writes[0].go();
  await tick();
  bridge.reads[2].go();
  await write;
  assert.deepEqual(shown, [1]);
  assert.equal(store.get().snapshot.value, 1);
});

test('a rejected mutation refreshes canonical state before the next write', async () => {
  let revision = 0;
  const store = createStore(async (_, { request: r }) => {
    if (r.op === 'snapshot') return { snapshot: { revision, settings: { activeWorkspace: 'personal' } } };
    if (r.op === 'first') { revision = 3; throw { code: 'conflict' }; }
    assert.equal(r.expectedRevision, 3);
    return {};
  });
  await store.refresh();
  await assert.rejects(store.mutate('first'));
  await store.mutate('second');
});

test('mutate retries once after stale_view for rebase-safe ops', async () => {
  let revision = 0;
  const calls = [];
  const store = createStore(async (_, { request: r }) => {
    if (r.op === 'snapshot') return { snapshot: { revision, settings: { activeWorkspace: 'personal' } } };
    calls.push(r);
    if (calls.length === 1) { revision = 5; throw { code: 'stale_view' }; }
    return { saved: true };
  });
  await store.refresh();
  assert.deepEqual(await store.mutate('settings_update', { theme: 'dark' }, 'ws-2'), { saved: true });
  assert.equal(calls.length, 2);
  assert.equal(calls[0].expectedRevision, 0);
  assert.equal(calls[1].expectedRevision, 5);
  assert.equal(calls[1].operationId, calls[0].operationId);
  assert.equal(calls[1].workspaceId, 'ws-2');
});

test('mutate rebases through a sync that keeps moving the revision, then gives up', async () => {
  let revision = 0;
  let writes = 0;
  let acceptAt = 4;
  const store = createStore(async (_, { request: r }) => {
    if (r.op === 'snapshot') return { snapshot: { revision, settings: { activeWorkspace: 'personal' } } };
    writes++;
    if (writes === acceptAt) return { ok: true, expectedRevision: r.expectedRevision };
    revision++;
    throw { code: 'stale_view' };
  });
  await store.refresh();
  // A mail sync writes record after record: the fourth try lands, on the revision it read last.
  assert.deepEqual(await store.mutate('meeting_check', {}), { ok: true, expectedRevision: 3 });
  writes = 0;
  acceptAt = Infinity;
  await assert.rejects(store.mutate('local_save', {}), { code: 'stale_view' });
  assert.equal(writes, 5, 'five tries, then the stale view is reported');
});

/** A native stand-in that counts what it is asked: reads, cheap revision reads and writes. Each
 *  write moves the revision by two (native reserves one and stores one). */
function countingNative({ refuse = () => null } = {}) {
  const bridge = { revision: 0, value: 0, ops: [] };
  bridge.invoke = async (_, { request: r }) => {
    bridge.ops.push(r.op);
    if (r.op === 'snapshot') return { snapshot: { revision: bridge.revision, value: bridge.value, settings: { activeWorkspace: 'personal' } } };
    if (r.op === 'revision') return { revision: bridge.revision };
    if (r.expectedRevision !== bridge.revision) throw { code: 'stale_view' };
    await tick();
    const refused = refuse(r);
    if (refused) throw refused;
    bridge.revision += 2;
    bridge.value = r.data.value;
    return { saved: true };
  };
  return bridge;
}
const preview = { task_save: (s, d) => ({ ...s, value: d.value }) };

test('a change with a preview shows the moment it is asked, before native answers', async () => {
  const bridge = slowReads();
  const store = createStore(bridge.invoke, { optimistic: preview });
  const loaded = store.refresh();
  bridge.reads[0].go();
  await loaded;
  const shown = [];
  store.subscribe(r => shown.push(r.snapshot.value));
  const write = store.mutate('task_save', { value: 1 });
  assert.equal(store.get().snapshot.value, 1, 'shown at once');
  assert.deepEqual(shown, [1]);
  await tick();
  bridge.writes[0].go();
  await tick();
  bridge.reads[1].go();
  await write;
  assert.equal(store.get().snapshot.value, 1, 'kept by the read that has it');
});

test('a refused change is taken back at once and its error still reaches the caller', async () => {
  const bridge = countingNative({ refuse: r => (r.data.value === 2 ? { code: 'validation', message: 'No.' } : null) });
  const store = createStore(bridge.invoke, { optimistic: preview });
  await store.refresh();
  const shown = [];
  store.subscribe(r => shown.push(r.snapshot.value));
  const write = store.mutate('task_save', { value: 2 });
  assert.equal(store.get().snapshot.value, 2);
  await assert.rejects(write, { code: 'validation' });
  assert.equal(store.get().snapshot.value, 0);
  assert.equal(shown.at(-1), 0, 'drawn back');
});

test('queued rebase-safe writes share one snapshot read; between them native is asked only its revision', async () => {
  const bridge = countingNative();
  const store = createStore(bridge.invoke, { optimistic: preview });
  await store.refresh();
  bridge.ops.length = 0;
  const writes = [1, 2, 3].map(value => store.mutate('task_save', { value }));
  assert.equal(store.get().snapshot.value, 3, 'every change shown at once');
  await Promise.all(writes);
  // Each settled when native answered it; the shared read follows.
  await store.refreshAfter(Infinity);
  assert.deepEqual(bridge.ops, ['task_save', 'revision', 'task_save', 'revision', 'task_save', 'snapshot']);
  assert.equal(store.get().snapshot.value, 3);
  assert.equal(store.get().snapshot.revision, 6);
});

test('a preview names a new record by the operation id the write is sent with', async () => {
  const sent = [];
  const seen = [];
  const store = createStore(async (_, { request: r }) => {
    if (r.op === 'snapshot') return { snapshot: { revision: sent.length, settings: { activeWorkspace: 'personal' } } };
    sent.push(r.operationId);
    return { id: r.operationId };
  }, { optimistic: { task_save: (s, d, { operationId }) => { seen.push(operationId); return { ...s, added: operationId }; } } });
  await store.refresh();
  const write = store.mutate('task_save', { text: 'New' });
  assert.ok(store.get().snapshot.added, 'shown at once');
  await write;
  assert.equal(new Set(seen).size, 1);
  assert.deepEqual(sent, [seen[0]]);
});

test('idle settles once the queue’s read has landed, after a previewed write already has', async () => {
  const bridge = slowReads();
  const store = createStore(bridge.invoke, { optimistic: preview });
  const loaded = store.refresh();
  bridge.reads[0].go();
  await loaded;
  const write = store.mutate('task_save', { value: 1 });
  let idle = false;
  const waiting = store.idle().then(() => { idle = true; });
  await tick();
  bridge.writes[0].go();
  await write;
  await tick();
  assert.equal(idle, false, 'the write settled; its read is still on its way');
  bridge.reads[1].go();
  await waiting;
  assert.equal(store.get().snapshot.value, 1);
  assert.equal((await store.idle()).snapshot.value, 1, 'nothing queued: at once');
});

test('a write that is not rebase-safe waits for a full read before it is sent', async () => {
  const bridge = countingNative();
  const store = createStore(bridge.invoke, { optimistic: preview });
  await store.refresh();
  bridge.ops.length = 0;
  await Promise.all([store.mutate('task_save', { value: 1 }), store.mutate('graph_disconnect', { value: 2 })]);
  assert.deepEqual(bridge.ops, ['task_save', 'snapshot', 'graph_disconnect', 'snapshot']);
});

test('without a revision read native answers, queued writes read the whole snapshot as before', async () => {
  const bridge = countingNative();
  const invoke = (cmd, args) => (args.request.op === 'revision' ? Promise.reject({ code: 'validation' }) : bridge.invoke(cmd, args));
  const store = createStore(invoke, { optimistic: preview });
  await store.refresh();
  bridge.ops.length = 0;
  await Promise.all([store.mutate('task_save', { value: 1 }), store.mutate('task_save', { value: 2 })]);
  assert.deepEqual(bridge.ops, ['task_save', 'snapshot', 'task_save', 'snapshot']);
  assert.equal(store.get().snapshot.value, 2);
});

test('a workspace:changed heard while writes are queued reads nothing: the queue’s last read brings it', async () => {
  const bridge = countingNative();
  const store = createStore(bridge.invoke, { optimistic: preview });
  await store.refresh();
  bridge.ops.length = 0;
  const writes = [1, 2].map(value => store.mutate('task_save', { value }));
  await store.refreshAfter(Infinity);
  await Promise.all(writes);
  assert.equal(bridge.ops.filter(op => op === 'snapshot').length, 1);
});

/** A native stand-in that answers `changes_since` with a delta of what `value` became (or a
 *  reset when told to), and counts its requests. */
function deltaNative() {
  const bridge = { revision: 1, value: 0, scope: 's1', ops: [], reset: false, fail: false };
  const answer = () => ({ snapshot: { revision: bridge.revision, records: [{ kind: 'v', id: 'v', connectionId: null, workspaceId: 'personal', data: { value: bridge.value } }], jobs: [], settings: { activeWorkspace: 'personal' } }, scope: bridge.scope, authPending: false, authError: null });
  bridge.invoke = async (_, { request: r }) => {
    bridge.ops.push(r.op);
    if (r.op === 'snapshot') return answer();
    if (r.op === 'revision') return { revision: bridge.revision };
    if (r.op === 'changes_since') {
      if (bridge.fail) throw { code: 'storage', message: 'boom' };
      if (bridge.reset || r.data.scope !== bridge.scope) return { reset: true };
      const a = answer();
      return { reset: false, revision: bridge.revision, scope: bridge.scope, records: a.snapshot.records, removed: [], replace: [], jobs: [], removedJobs: [], jobsAll: false, settings: a.snapshot.settings, workspaces: [], connection: null, available: true, meetingsRoot: null, noteTemplates: [], authPending: false, authError: null };
    }
    if (r.expectedRevision !== bridge.revision) throw { code: 'stale_view' };
    bridge.revision += 2;
    bridge.value = r.data.value;
    return { saved: true };
  };
  return bridge;
}
const valueOf = store => store.get().snapshot.records.find(r => r.kind === 'v').data.value;

test('with a snapshot in hand a read asks changes_since and applies it; a reset or an error reads the snapshot', async () => {
  const bridge = deltaNative();
  const store = createStore(bridge.invoke, { deltas: true });
  await store.refresh();
  bridge.value = 3;
  bridge.revision = 4;
  await store.refresh();
  assert.deepEqual(bridge.ops, ['snapshot', 'changes_since']);
  assert.equal(valueOf(store), 3);
  assert.equal(store.get().snapshot.revision, 4);
  bridge.reset = true;
  await store.refresh();
  assert.deepEqual(bridge.ops.slice(2), ['changes_since', 'snapshot']);
  bridge.reset = false;
  bridge.fail = true;
  await store.refresh();
  assert.deepEqual(bridge.ops.slice(4), ['changes_since', 'snapshot']);
});

test('a write with a preview settles on a delta, the preview laid over it until then', async () => {
  const bridge = deltaNative();
  const store = createStore(bridge.invoke, { deltas: true, optimistic: { task_save: (s, d) => ({ ...s, records: s.records.map(r => (r.kind === 'v' ? { ...r, data: { value: d.value } } : r)) }) } });
  await store.refresh();
  bridge.ops.length = 0;
  const writes = [5, 6].map(value => store.mutate('task_save', { value }));
  assert.equal(valueOf(store), 6, 'shown at once');
  await Promise.all(writes);
  await store.idle();
  assert.deepEqual(bridge.ops, ['task_save', 'revision', 'task_save', 'changes_since']);
  assert.equal(valueOf(store), 6);
});

test('a change is read again 300 ms after the last read at most, and never sooner than 150 ms', () => {
  assert.equal(refreshDelay(0), 300);
  assert.equal(refreshDelay(100), 200);
  assert.equal(refreshDelay(250), 150);
  assert.equal(refreshDelay(60_000), 150);
});

test('sending rebases; native guards the review itself', async () => {
  // action_confirm refuses a used, expired or changed-source review (actions.rs), so a sync
  // that moved the revision while the review was open must not block Send.
  for (const op of ['action_prepare', 'action_confirm', 'sync_request', 'job_retry', 'calendar_window']) assert.ok(REBASE_SAFE.has(op), op);
  let writes = 0;
  const store = createStore(async (_, { request: r }) => {
    if (r.op === 'snapshot') return { snapshot: { revision: 1, settings: { activeWorkspace: 'personal' } } };
    writes++;
    throw { code: 'stale_view' };
  });
  await store.refresh();
  // Operations outside the set still report a stale view at once.
  assert.ok(!REBASE_SAFE.has('graph_disconnect'));
  await assert.rejects(store.mutate('graph_disconnect', {}), { code: 'stale_view' });
  assert.equal(writes, 1);
});

test('untrusted source text is escaped before HTML rendering', () => {
  assert.equal(escapeHtml('<img onerror="run()">&\''), '&lt;img onerror=&quot;run()&quot;&gt;&amp;&#39;');
});

// ---------------------------------------------------------------- calendar geometry

test('calendar grid crosses month/year boundaries without missing days', () => {
  const days = calendarDays(new Date(2026, 11, 31, 12), 'month');
  assert.equal(days.length, 42);
  assert.equal(days[0].getDay(), 1);
  for (let i = 1; i < days.length; i++) {
    const prev = new Date(days[i - 1]);
    prev.setDate(prev.getDate() + 1);
    assert.equal(days[i].getDate(), prev.getDate());
  }
  assert.equal(calendarDays(new Date(2026, 10, 18, 12), 'week')[0].getDate(), 16, 'weeks start on Monday');
  assert.equal(calendarDays(new Date(2026, 10, 18, 12), 'day').length, 1);
});

test('calendar coverage uses every catalog calendar when sources are automatic', () => {
  const window = calendarWindow(new Date(2026, 10, 16, 12), 'week');
  assert.ok(window.end - window.start >= 7 * 86400);
  const s = {
    settings: { activeWorkspace: 'p' },
    workspaces: [{ id: 'p', sources: { all: true } }],
    records: [
      { kind: 'catalog', id: 'calendars', data: { values: [{ id: 'a' }, { id: 'b' }] } },
      { kind: 'calendar_window', source: 'calendar:a', data: window },
    ],
  };
  assert.deepEqual(calendarIds(s), ['a', 'b']);
  assert.equal(calendarCoverage(s, window), true, 'a calendar that never completed any window (e.g. 403) does not block');
  s.records.push({ kind: 'calendar_window', source: 'calendar:b', data: { start: window.start + 1, end: window.end } });
  assert.equal(calendarCoverage(s, window), false, 'a window that starts late is not complete');
  s.records[2].data.start = window.start;
  assert.equal(calendarCoverage(s, window), true);
  assert.equal(calendarCoverage({ ...s, records: s.records.filter(r => r.kind !== 'calendar_window') }, window), false, 'nothing synced yet is not covered');
  s.workspaces[0].sources = { calendars: ['a'], chats: [], mail: true };
  assert.deepEqual(calendarIds(s), ['a'], 'legacy explicit selections still work');
});

test('overnight timed events and all-day exclusive ends occupy exactly their covered dates', () => {
  const days = [16, 17, 18].map(day => new Date(2026, 10, day, 12));
  const timed = { id: 'overnight', data: { start: '2026-11-16T23:00:00Z', end: '2026-11-18T00:00:00Z', allDay: false } };
  const allDay = { id: 'all-day', data: { start: '2026-11-16T00:00:00Z', end: '2026-11-18T00:00:00Z', startDate: '2026-11-16', endDate: '2026-11-18', allDay: true } };
  const groups = groupCalendarEvents([timed, allDay], days, 'UTC');
  assert.deepEqual(groups.map(g => g.events.length), [2, 2, 0]);
  const first = eventsOnDay([timed], '2026-11-16', 'UTC').timed[0];
  assert.deepEqual([first.startMin, first.endMin], [23 * 60, 1440]);
  const second = eventsOnDay([timed], '2026-11-17', 'UTC').timed[0];
  assert.deepEqual([second.startMin, second.endMin], [0, 1440], 'the middle day is fully covered');
  assert.equal(eventSpan(allDay, 'UTC').endKey, '2026-11-17');
});

test('zero-length events stay a point in time; DST days step by calendar day', () => {
  const point = { data: { start: '2026-11-16T00:00:00Z', end: '2026-11-16T00:00:00Z', allDay: false } };
  const [p] = eventsOnDay([point], '2026-11-16', 'UTC').timed;
  assert.deepEqual([p.startMin, p.endMin], [0, 0]);
  assert.equal(addDaysToKey('2027-03-27', 1), '2027-03-28');
  assert.equal(addDaysToKey('2026-10-25', 1), '2026-10-26');
  assert.equal(addDaysToKey('2026-03-01', -1), '2026-02-28');
  // 2026-10-25 23:30 in Kyiv (the 25-hour DST day): 24 h earlier is still the 25th, but yesterday is the 24th.
  assert.equal(relativeAge(Date.parse('2026-10-24T20:00:00Z'), 'Europe/Kyiv', Date.parse('2026-10-25T21:30:00Z')), 'Yesterday', 'yesterday across the autumn DST change');
});

test('event days and minutes follow the workspace time zone, not the machine zone', () => {
  const ev = { data: { start: '2026-11-16T22:30:00Z', end: '2026-11-16T23:00:00Z', allDay: false } };
  assert.equal(eventSpan(ev, 'UTC').startKey, '2026-11-16');
  assert.equal(eventSpan(ev, 'Europe/Kyiv').startKey, '2026-11-17');
  assert.equal(minutesOfDay('2026-11-16T22:30:00Z', 'Europe/Kyiv'), 30);
  assert.equal(dayKey('2026-03-29T01:30:00Z', 'Europe/Kyiv'), '2026-03-29', 'DST change day keeps its date');
});

test('overlapping events share columns and separate clusters reset', () => {
  const item = (id, s, e) => ({ record: { id }, startMin: s, endMin: e });
  const laid = layoutColumns([item('a', 540, 600), item('b', 570, 630), item('c', 585, 600), item('d', 660, 720)]);
  const by = Object.fromEntries(laid.map(x => [x.record.id, x]));
  assert.equal(by.a.cols, 3);
  assert.deepEqual([by.a.col, by.b.col, by.c.col], [0, 1, 2]);
  assert.equal(by.d.cols, 1, 'a later, non-overlapping event uses the full width');
  const short = layoutColumns([item('x', 600, 605), item('y', 610, 640)], 20);
  assert.equal(short[0].cols, 2, 'very short events reserve label room');
});

test('free slots skip busy time and ignore events shown as free', () => {
  const slot = (s, e, showAs = 'busy') => ({ startMin: s, endMin: e, record: { data: { showAs } } });
  assert.deepEqual(freeSlots([slot(600, 660), slot(720, 780), slot(800, 900, 'free')], 540, 1080, 30), [[540, 600], [660, 720], [780, 1080]]);
  assert.deepEqual(freeSlots([slot(500, 1100)], 540, 1080), []);
});

test('free slots match the draft rule: declined meetings are free, an all-day absence takes the day', () => {
  const slot = (s, e, data = {}) => ({ startMin: s, endMin: e, record: { data: { showAs: 'busy', ...data } } });
  assert.deepEqual(freeSlots([slot(600, 660, { response: 'declined' })], 540, 1080, 30), [[540, 1080]]);
  const allDay = (showAs, data = {}) => ({ data: { allDay: true, showAs, response: 'accepted', ...data } });
  assert.deepEqual(freeSlots([], 540, 1080, 30, [allDay('oof')]), [], 'out of office');
  assert.deepEqual(freeSlots([], 540, 1080, 30, [allDay('busy')]), [], 'busy all day');
  assert.deepEqual(freeSlots([], 540, 1080, 30, [allDay('free'), allDay('tentative')]), [[540, 1080]], 'free and tentative all-day items do not block');
  assert.deepEqual(freeSlots([], 540, 1080, 30, [allDay('oof', { response: 'declined' }), allDay('busy', { cancelled: true })]), [[540, 1080]]);
  const s = buildSnapshot(Date.parse('2026-11-16T07:00:00Z'), { photo: false });
  s.records.find(r => r.id === 'ev-allday').data.showAs = 'oof';
  assert.equal(todayModel(s, new Set(), Date.parse('2026-11-16T07:00:00Z')).freeMinutes, 0, 'Today agrees with the drafts');
});

test('calendar colours use hex, then Outlook names, then a stable palette', () => {
  assert.equal(calendarColor({ hexColor: '#123456' }), '#123456');
  assert.equal(calendarColor({ color: 'lightGreen', hexColor: '' }), '#3FB27F');
  assert.match(calendarColor({ color: 'auto' }, 2), /^#[0-9A-F]{6}$/i);
});

test('period titles describe the visible range', () => {
  assert.match(periodTitle(new Date(2026, 10, 18, 12), 'week'), /16.*22.*2026/);
  assert.match(periodTitle(new Date(2026, 10, 18, 12), 'month'), /2026/);
});

// ---------------------------------------------------------------- formatting

test('names, initials and colours are stable', () => {
  assert.equal(initials('Taylor Morgan'), 'TM');
  assert.equal(initials('Morgan, Taylor'), 'TM');
  assert.equal(initials('Prince'), 'PR');
  assert.equal(initials(''), '?');
  assert.equal(firstName({ givenName: 'Taylor', displayName: 'X Y' }), 'Taylor');
  assert.equal(firstName({ displayName: 'Morgan, Taylor' }), 'Taylor');
  assert.equal(firstName({ displayName: 'Taylor Morgan' }), 'Taylor');
  assert.equal(colorFor('a@b'), colorFor('a@b'));
});

test('relative and countdown labels read naturally', () => {
  const now = Date.parse('2026-11-16T12:00:00Z');
  assert.equal(relativeAge(now - 30_000, 'UTC', now), 'now');
  assert.equal(relativeAge(now - 5 * 60_000, 'UTC', now), '5m');
  assert.equal(relativeAge(now - 3 * 3_600_000, 'UTC', now), '3h');
  assert.equal(relativeAge(now - 20 * 3_600_000, 'UTC', now), 'Yesterday');
  assert.equal(agoLabel(now - 20_000, 'UTC', now), 'just now');
  assert.equal(agoLabel(now - 7 * 60_000, 'UTC', now), '7 min ago');
  assert.equal(countdownLabel(now + 25 * 60_000, now), 'in 25 min');
  assert.equal(countdownLabel(now + 90 * 60_000, now), 'in 1 h 30 min');
  assert.equal(countdownLabel(now - 1, now), 'now');
  assert.equal(durationLabel(120), '2 h');
  assert.equal(greeting(9), 'Good morning');
  assert.equal(greeting(14), 'Good afternoon');
  assert.equal(greeting(21), 'Good evening');
});

test('snooze presets land on sensible local times', () => {
  const now = new Date(2026, 10, 18, 15, 10).getTime(); // Wednesday
  assert.equal(snoozeUntil('3h', now), Math.floor(now / 1000) + 3 * 3600);
  const tomorrow = new Date(snoozeUntil('tomorrow', now) * 1000);
  assert.deepEqual([tomorrow.getDate(), tomorrow.getHours()], [19, 9]);
  const monday = new Date(snoozeUntil('monday', now) * 1000);
  assert.deepEqual([monday.getDay(), monday.getDate(), monday.getHours()], [1, 23, 9]);
  const fromMonday = new Date(snoozeUntil('monday', new Date(2026, 10, 23, 8).getTime()) * 1000);
  assert.equal(fromMonday.getDate(), 30, 'on a Monday, next Monday is a week later');
});

// ---------------------------------------------------------------- selectors

test('attention lists critical first, then replies, newest first', () => {
  const s = buildSnapshot(Date.parse('2026-11-16T12:00:00Z'), { photo: false });
  const ids = attentionMessages(s).map(m => m.id);
  assert.equal(ids[0], 'm-critical');
  assert.deepEqual(ids.slice(1), ['c-reply-1', 'm-reply-1', 'm-reply-2', 'c-reply-2']);
  assert.equal(sourceCounts(s).events, 12);
  assert.equal(conversation(s, s.records.find(r => r.id === 'm-reply-1')).length, 2, 'own reply joins the thread');
});

test('Teams chats collapse to their newest message with a count; mail stays per message', () => {
  const msg = (id, channel, conversationId, at) => ({ id, source: channel === 'chat' ? `chat:${conversationId}` : 'mail:inbox', data: { channel, conversationId, at } });
  const list = [msg('c3', 'chat', 'g', 30), msg('m2', 'mail', 'x', 25), msg('c2', 'chat', 'g', 20), msg('d1', 'chat', 'h', 15), msg('m1', 'mail', 'x', 10), msg('c1', 'chat', 'g', 5)];
  const { items, counts } = collapseChats(list);
  assert.deepEqual(items.map(m => m.id), ['c3', 'm2', 'd1', 'm1']);
  assert.equal(counts.get('c3'), 3);
  assert.equal(counts.get('d1'), undefined);
});

test('a chat with a critical message is shown by that message, not a newer reply', () => {
  const s = buildSnapshot(Date.parse('2026-11-16T12:00:00Z'), { photo: false });
  const chat = (id, lane, at) => ({ id, kind: 'message', source: 'chat:chat-group', connectionId: 'x', data: { channel: 'chat', conversationId: 'chat:chat-group', lane, at, lifecycle: 'open', from: 'Priya' } });
  s.records = s.records.filter(r => r.kind !== 'message').concat([chat('new-reply', 'reply', 2000), chat('old-critical', 'critical', 1000)]);
  assert.deepEqual(attentionMessages(s).map(m => m.id), ['old-critical']);
});

test('Teams titles fall back to chat topic, then other members', () => {
  const s = buildSnapshot(Date.parse('2026-11-16T12:00:00Z'), { photo: false });
  const generic = { source: 'chat:chat-jordan', data: { channel: 'chat', title: 'Teams conversation' } };
  assert.equal(messageTitle(generic, s), 'Jordan Lee');
  assert.equal(messageTitle({ ...generic, data: { ...generic.data, title: 'Teams chat' } }, s), 'Jordan Lee', 'new backend placeholder too');
  assert.equal(messageTitle({ source: 'chat:chat-group', data: { channel: 'chat' } }, s), 'Release crew');
  assert.equal(messageTitle({ source: 'mail:inbox', data: { channel: 'mail', title: '' } }, s), '(No subject)');
});

test('connection state distinguishes sign-in, re-auth and other accounts', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  assert.equal(connectionState(s), 'connected');
  assert.equal(connectionState(s, { authPending: true }), 'authorizing');
  s.connection.status = 'needs_login';
  assert.equal(connectionState(s), 'needs_login');
  s.connection.status = 'connected';
  s.workspaces[0].connectionId = 'other';
  assert.equal(connectionState(s), 'other_account');
  assert.equal(connectionState(buildSnapshot(Date.now(), { connected: false })), 'none');
  assert.equal(decisions(s).length, 0, 'succeeded sync jobs are not decisions');
});

test('a review that expired is no longer a decision', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const now = Math.floor(Date.now() / 1000);
  const action = (id, data) => ({ id, kind: 'action', source: 'action', connectionId: null, workspaceId: 'personal', revision: id, updatedAt: 1, data });
  s.records.push(
    action('fresh', { state: 'prepared', expiresAt: now + 200 }),
    action('expired', { state: 'prepared', expiresAt: now - 1 }),
    action('refused', { state: 'rejected', expiresAt: now - 1 }),
  );
  assert.deepEqual(decisions(s).map(r => r.id), ['fresh', 'refused']);
});

test('only recent failed work is a decision', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const now = Math.floor(Date.now() / 1000);
  const job = (id, dueAt) => ({ id, kind: 'meeting_notes', state: 'failed', dueAt, workspaceId: 'personal', connectionId: null, result: 'Failed.' });
  s.jobs = [job('today', now - 3600), job('last-week', now - 6 * 86400)];
  assert.deepEqual(decisions(s).filter(d => d.kind === 'meeting_notes').map(j => j.id), ['today']);
});

test('inbox filters by channel and search without changing lanes', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const base = { showArchived: false, showSnoozed: false, search: '', channel: 'all' };
  assert.equal(filteredMessages(s, { ...base, channel: 'chat' }).every(m => m.data.channel === 'chat'), true);
  assert.deepEqual(filteredMessages(s, { ...base, search: 'roadmap' }).map(m => m.id), ['m-reply-1'], 'your own message is no row');
});

/** A snapshot whose messages are `list` (`[id, data]`), projected as native sends them. */
function threadSnapshot(list) {
  const s = buildSnapshot(Date.parse('2026-11-16T12:00:00Z'), { photo: false });
  const chat = id => String(id).startsWith('c');
  s.records = s.records.filter(r => r.kind !== 'message').concat(list.map(([id, data]) => ({
    id, kind: 'message', source: chat(id) ? 'chat:chat-g' : 'mail:inbox', connectionId: 'x', workspaceId: null, revision: id,
    data: { channel: chat(id) ? 'chat' : 'mail', conversationId: chat(id) ? 'chat:chat-g' : 'conv-1', title: 'Q3 budget', text: 'Hello', from: 'Ann Lee', lifecycle: 'open', isMine: false, threadAnswered: false, ...data },
  })));
  return s;
}

test('your own messages are never Inbox rows, in any lane or tab, but stay in the conversation', () => {
  const s = threadSnapshot([
    ['m1', { lane: 'reply', at: 100 }],
    ['m2', { lane: 'fyi', at: 200, isMine: true }],
    ['m3', { lane: 'reply', at: 50, isMine: true, lifecycle: 'archived' }],
    ['c1', { lane: 'reply', at: 90 }],
    ['c2', { lane: 'reply', at: 300, isMine: true }],
  ]);
  const base = { showArchived: false, showSnoozed: false, search: '', channel: 'all' };
  assert.deepEqual(filteredMessages(s, base).map(m => m.id), ['m1', 'c1']);
  assert.deepEqual(filteredMessages(s, { ...base, showArchived: true }).map(m => m.id), [], 'nor in Done');
  assert.deepEqual(collapseChats(filteredMessages(s, base)).items.map(m => m.id), ['m1', 'c1'], 'the chat row is its newest message from someone else');
  assert.deepEqual(conversation(s, s.records.find(r => r.id === 'm1')).map(m => m.id), ['m3', 'm1', 'm2']);
});

test('a thread you answered last leaves every lane, the counts and Today until someone writes again', () => {
  const answered = threadSnapshot([
    ['m1', { lane: 'reply', at: 100, threadAnswered: true }],
    ['m2', { lane: 'fyi', at: 200, isMine: true, threadAnswered: true }],
    ['c1', { lane: 'critical', at: 90, threadAnswered: true }],
    ['c2', { lane: 'reply', at: 95, threadAnswered: true }],
    ['c3', { lane: 'reply', at: 96, isMine: true, threadAnswered: true }],
  ]);
  const base = { showArchived: false, showSnoozed: false, search: '', channel: 'all' };
  assert.deepEqual(filteredMessages(answered, base), []);
  assert.deepEqual(attentionMessages(answered), []);
  assert.equal(todayModel(answered, new Set()).attention.length, 0);
  const html = inboxSections(answered, ctx({ lane: 'reply', selectedMessage: null }))['inbox-list'];
  assert.doesNotMatch(html, /class="ws-count"/, 'no lane counts');
  // Ann wrote again: native projects the thread as not answered, and it comes back.
  const back = threadSnapshot([
    ['m1', { lane: 'reply', at: 100 }],
    ['m2', { lane: 'fyi', at: 200, isMine: true }],
    ['m4', { lane: 'reply', at: 300 }],
  ]);
  assert.deepEqual(filteredMessages(back, base).map(m => m.id), ['m4', 'm1']);
  assert.deepEqual(attentionMessages(back).map(m => m.id), ['m4', 'm1']);
});

test('a thread you track as Waiting stays in the Waiting tab after your reply, and only there', () => {
  const s = threadSnapshot([
    ['m1', { lane: 'waiting', at: 100, threadAnswered: true }],
    ['m2', { lane: 'fyi', at: 200, isMine: true, threadAnswered: true }],
    ['c1', { lane: 'reply', at: 90, threadAnswered: true }],
  ]);
  const base = { showArchived: false, showSnoozed: false, search: '', channel: 'all' };
  assert.deepEqual(filteredMessages(s, base).map(m => m.id), ['m1'], 'your reply is what Waiting waits on');
  const html = inboxSections(s, ctx({ lane: 'waiting', selectedMessage: 'm1' }));
  assert.match(html['inbox-list'], /data-lane="waiting"[^>]*>Waiting<span class="ws-count">1<\/span>/);
  assert.match(html['inbox-reader'], /data-message-id="m1"/);
  // Nowhere else: no attention, Today or other lane.
  assert.deepEqual(attentionMessages(s), []);
  assert.equal(todayModel(s, new Set()).attention.length, 0);
  assert.deepEqual(visibleMessagesOf(s), [], 'the shared list (Today, menu bar) still hides it');
});

// ---------------------------------------------------------------- views

const ctx = (state = {}) => ({
  state: { calendarMode: 'week', calendarDate: new Date(), lane: 'fyi', channel: 'all', search: '', showArchived: false, showSnoozed: false, inboxLimit: 200, selectedMessage: 'm-xss', settingsTab: 'microsoft', ...state },
  auth: {}, hidden: new Set(), banners: '',
});

test('Today shows the live meeting, a join action, attention and commitments', () => {
  const now = Date.now();
  const s = buildSnapshot(now, { photo: false });
  const html = today(s, ctx());
  assert.match(html, /Good (morning|afternoon|evening), Taylor/);
  assert.match(html, /Happening now/);
  assert.match(html, /Architecture review: Connect sync/);
  assert.match(html, /Join Teams meeting/);
  assert.match(html, /Production alert/);
  assert.match(html, /Send the roadmap comments to Priya/);
  assert.match(html, /<h2 class="ws-card-title"><span class="ws-card-icon">[^]*?<\/span>Tasks<\/h2>/, 'the commitments card is Tasks');
  assert.match(html, /placeholder="Add a task…/);
  assert.match(html, /data-now-line/);
  const m = todayModel(s, new Set(), now);
  assert.equal(m.current[0].record.id, 'ev-current');
  assert.ok(!m.timed.some(t => t.record.id === 'ev-cancelled'), 'cancelled events are hidden');
});

test('Today stays calm: the meeting on now is marked, the pill turns amber only near its end, Next is one line', () => {
  const now = Date.now();
  const s = buildSnapshot(now, { photo: false });
  const at = ms => ({ ...ctx(), now: ms });
  const html = today(s, at(now));
  const schedule = tileOf(html, 'calendar');
  assert.match(schedule, /class="ws-tl-event ws-current[^"]*"[^>]*data-id="ev-current"/, 'the event on now is marked');
  assert.doesNotMatch(schedule, /ws-current"[^>]*data-id="ev-next"/);
  const brief = tileOf(html, 'brief');
  assert.match(brief, /class="ws-live-chip"/, '25 minutes left: the accent pill');
  assert.match(brief, /<strong><span class="ws-upnext-dot" style="--event-color:[^"]+" aria-hidden="true"><\/span>/, 'the calendar colour is a dot before the time');
  assert.match(brief, /class="ws-next" data-action="event" data-id="ev-next"[^>]*>[^]*?<span class="ws-next-label">Next<\/span>[^]*?<strong>1:1 with Jordan<\/strong>[^]*?<span class="ws-next-in">· in /);
  assert.doesNotMatch(brief, /ws-later/, 'no Later today chips');
  assert.match(brief, /data-action="source"[^>]*class="ws-btn ws-btn-ghost|class="ws-btn ws-btn-ghost[^"]*"[^>]*data-action="source"/, 'Open in Outlook is a quiet button');
  // Four minutes before the end, the pill says so in amber.
  assert.match(tileOf(today(s, at(now + 21 * 60_000)), 'brief'), /class="ws-live-chip ws-ending"/);
});

test('Today’s header is Customize and a ⋯; Tasks has one review line and an add row; replies keep the name and conversation on one line', () => {
  const now = Date.now();
  const s = withTasks(buildSnapshot(now, { photo: false }), now);
  const html = today(s, { ...ctx(), now });
  const actions = html.match(/<div class="ws-actions ws-today-actions">[^]*?<\/details><\/div>/)?.[0] || '';
  assert.match(actions, /class="ws-btn ws-btn-secondary" data-action="today-customize"><svg[^]*?<span>Customize<\/span>/, 'Customize, not the primary button');
  assert.match(actions, /<summary class="ws-btn ws-btn-secondary ws-btn-icon ws-today-more"[^>]*aria-label="Layouts and more"/);
  assert.match(actions, /role="menuitemcheckbox" aria-checked="false" aria-pressed="false" data-action="today-lock">[^]*?Lock layout/);
  assert.doesNotMatch(actions, /ws-today-layout-pill|<button[^>]*ws-btn[^>]*data-action="today-lock"/, 'no layout pill, no lock button while unlocked');
  const locked = today(s, { ...ctx(), now, today: { locked: true } });
  assert.match(locked, /<div class="ws-actions ws-today-actions"><button[^>]*data-action="today-lock"[^>]*aria-pressed="true"/, 'locked: a lock to undo it, first');
  const tasks = tileOf(html, 'commitments');
  assert.match(tasks, /class="ws-today-review" data-action="route" data-route="tasks"><svg[^]*?<span><strong>\d+<\/strong> tasks? from meeting notes to review<\/span>/);
  assert.doesNotMatch(tasks, /Check owners and dates/);
  assert.match(tasks, /<details class="ws-menu ws-task-add" data-menu="today-task-add"><summary class="ws-task-add-row">[^]*?Add task<\/span><\/summary><form class="ws-quick-add" data-form="commitment-add">/);
  assert.match(tileOf(html, 'inbox'), /<span class="ws-msg-top"><strong>[^<]+<\/strong><span class="ws-msg-title">[^]*?<\/span><\/span><time>/, 'name, conversation, time on one line');
});

test('Day at a glance says when free time ends on the same clock as the header', t => {
  // 09:00 in Kyiv: the workday ends at 18:00 there.
  const now = Date.parse('2026-11-18T07:00:00Z');
  t.mock.timers.enable({ apis: ['Date'], now });
  const s = buildSnapshot(now, { photo: false, zone: 'Europe/Kyiv' });
  const html = today(s, ctx());
  const until = formatTime(Date.parse('2026-11-18T16:00:00Z'), 'Europe/Kyiv');
  assert.match(html, new RegExp(`free until ${until}`), 'the header names the end of the workday');
  // "Until" keeps the label inside the tile at 1440 px with a 12-hour clock (the browser E2E measures it).
  assert.match(html, new RegExp(`<span>Until ${until}</span>`), 'the tile uses the same clock');
  assert.doesNotMatch(html, /Free to 18:00/);
});

test('Today without Microsoft invites one sign-in and keeps local work', () => {
  const s = buildSnapshot(Date.now(), { connected: false });
  const html = today(s, ctx());
  assert.match(html, /Sign in with Microsoft/);
  assert.match(html, /Book the workshop room/);
  assert.doesNotMatch(html, /Happening now/);
});

const tileOf = (html, id) => html.match(new RegExp(`<section class="ws-card ws-tile[^"]*"[^>]*? data-tile="${id}"[^]*?</section>`))?.[0] || '';

test('Today’s Decisions number counts an update that asks for something, as the bell does, and not a quiet one', () => {
  const s = buildSnapshot(Date.now(), { connected: false });
  const decided = n => new RegExp(`<strong>${n}</strong><span>Decisions</span>`);
  const pending = decisions(s).length;
  assert.match(tileOf(today(s, ctx()), 'focus'), decided(pending));
  const offer = { key: 'update:app', title: 'CodeMie Connect 3.1.0 is available', text: '', version: '3.1.0', actions: ['install', 'later', 'skip'] };
  const done = { key: 'update:cli-done', title: 'CodeMie CLI updated to 0.17.6', text: '', version: '0.17.6', actions: [], quiet: true };
  assert.match(tileOf(today(s, { ...ctx(), updates: { items: [offer, done] } }), 'focus'), decided(pending + 1));
  assert.match(tileOf(today(s, { ...ctx(), updates: { items: [done] } }), 'focus'), decided(pending));
});

test('Today draws tiles from the grid with their positions', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const html = today(s, ctx());
  assert.match(html, /<div class="ws-today ws-today-page">/);
  assert.match(html, /<div class="ws-tiles" data-today-grid style="--rows:22">/, 'Default ends at row 22');
  assert.doesNotMatch(html, /ws-span-|class="ws-grid"/);
  const focus = html.match(/<section class="ws-card ws-tile[^"]*" data-tile="focus" style="([^"]*)"/);
  assert.ok(focus, 'Day at a glance is a tile');
  assert.match(focus[1], /^--x:8;--y:0;--w:4;--h:4;--order:1$/);
  // The stacked layout reads them by row, then column.
  assert.deepEqual([...html.matchAll(/data-tile="([^"]+)" style="[^"]*--order:(\d+)"/g)].map(m => [m[1], Number(m[2])]),
    [['brief', 0], ['focus', 1], ['calendar', 2], ['inbox', 3], ['commitments', 4], ['notes', 5], ['meetings', 6], ['automations', 7]]);
  // A tile: the grip, its title, the widget buttons, a body and three resize handles.
  const tile = tileOf(html, 'focus');
  assert.match(tile, /<header class="ws-card-header ws-tile-head"><button type="button" class="ws-tile-grip" data-grip="focus" aria-label="Move Day at a glance\. Arrow keys move it, Shift and arrow keys resize it\."/);
  assert.match(tile, /<h2 class="ws-card-title"><span class="ws-card-icon">[^]*?<\/span>Day at a glance<\/h2>/);
  assert.match(tile, /data-action="today-options" data-id="focus"[^>]*aria-label="Customize Day at a glance"/);
  assert.match(tile, /<details class="ws-menu ws-menu-right ws-tile-menu" data-menu="today-w-focus">\s*<summary[^>]*aria-label="More for Day at a glance"/);
  assert.match(tile, /<div class="ws-card-body ws-tile-body">/);
  assert.deepEqual([...tile.matchAll(/class="ws-rz" data-edge="([a-z])"/g)].map(m => m[1]), ['r', 'b', 'c']);
  assert.match(tileOf(html, 'calendar'), /<div class="ws-card-actions ws-tile-extra">[^]*?data-route="calendar"/, 'header extras are marked');

  // A saved grid: its positions, the user's titles (escaped) and a collapsed widget.
  const w = active(s);
  w.layout = ['calendar', 'brief'];
  w.today = { active: 'Mine', items: [{ id: 'calendar', x: 0, y: 0, w: 4, h: 1, collapsed: true, prevH: 7 }, { id: 'brief', x: 4, y: 0, w: 8, h: 4 }], titles: { brief: 'Next <b>up</b>' } };
  const saved = today(s, ctx());
  assert.match(saved, /data-today-grid style="--rows:4"/);
  assert.deepEqual([...saved.matchAll(/data-tile="([^"]+)"/g)].map(m => m[1]), ['calendar', 'brief']);
  assert.match(saved, /class="ws-card ws-tile ws-tile-collapsed ws-schedule-card" data-tile="calendar" style="--x:0;--y:0;--w:4;--h:1;--order:0"/);
  const brief = tileOf(saved, 'brief');
  assert.match(brief, /<\/span>Next &lt;b&gt;up&lt;\/b&gt;<\/h2>/);
  assert.match(brief, /aria-label="Move Next &lt;b&gt;up&lt;\/b&gt;\./);
  assert.doesNotMatch(saved, /<b>up<\/b>/);
  // Nothing on the grid: the empty state starts Customize.
  w.layout = [];
  w.today = { active: 'Mine', items: [] };
  assert.match(today(s, ctx()), /Make Today your own[^]*?data-action="today-customize"/);
});

test('Schedule draws an agenda list for narrow sizes', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const tile = tileOf(today(s, ctx()), 'calendar');
  const agenda = tile.slice(tile.indexOf('<div class="ws-tl-agenda">'));
  assert.ok(tile.includes('<div class="ws-tl-agenda">'), tile);
  assert.match(agenda, /<button type="button" class="ws-tl-agenda-item" data-action="event" data-id="ev-current"[^>]*><b>[^<]+<\/b><span>Architecture review: Connect sync<\/span><\/button>/);
  assert.match(tile, /class="ws-timeline"/, 'the timeline is still there for wider sizes');
});

test('Needs your reply shows the number of messages its options ask for', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const ids = html => [...tileOf(html, 'inbox').matchAll(/class="ws-msg-row" data-action="open-message" data-id="([^"]+)"/g)].map(m => m[1]);
  const waiting = attentionMessages(s);
  assert.ok(waiting.length > 3, 'the fixture has more than 3 to show');
  assert.equal(ids(today(s, ctx())).length, Math.min(6, waiting.length), '6 by default');
  active(s).today = { active: 'Default', items: PRESETS.Default, options: { inbox: { max: '3' } } };
  assert.equal(ids(today(s, ctx())).length, 3);
  active(s).today.options.inbox = { sources: ['chat'] };
  const chats = ids(today(s, ctx()));
  assert.ok(chats.length > 0);
  assert.ok(chats.every(id => s.records.find(r => r.id === id).data.channel === 'chat'), 'Teams only');
});

test('Today titles the attention card and stat "Needs you", shows the total and opens Critical first', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const split = attentionSplit(s);
  assert.ok(split.critical > 0 && split.reply > 0, 'the fixture has both');
  const html = today(s, ctx());
  const card = tileOf(html, 'inbox');
  assert.match(card, /<\/span>Needs you<\/h2>/);
  assert.match(card, /Critical and needs reply/);
  assert.match(card, new RegExp(`data-action="route"[^>]*data-route="inbox" data-lane="critical"[^>]*>[^]*?Inbox · ${split.total}`));
  assert.match(tileOf(html, 'focus'), new RegExp(`data-route="inbox" data-lane="critical"><span class="ws-stat-icon">[^]*?<strong>${split.total}</strong><span>Needs you</span>`));
  assert.match(tileOf(html, 'focus'), /class="ws-stat" title="Critical and needs reply" data-route="inbox"/, 'the stat says what it counts');
  // Nothing critical left: both lead to Needs reply.
  for (const r of s.records) if (r.kind === 'message' && r.data.lane === 'critical') r.data.acknowledgedAt = 1;
  const calm = today(s, ctx());
  assert.match(tileOf(calm, 'inbox'), /data-route="inbox" data-lane="reply"/);
  assert.match(tileOf(calm, 'focus'), /data-route="inbox" data-lane="reply"><span class="ws-stat-icon">[^]*?<span>Needs you<\/span>/);
  // The widget picker, the stat option and the Inbox pin use the same label.
  assert.equal(WIDGETS.inbox.title, 'Needs you');
  assert.equal(WIDGETS.inbox.description, 'Critical and needs reply');
  assert.ok(WIDGETS.focus.options.find(o => o.key === 'stats').choices.some(([k, label]) => k === 'reply' && label === 'Needs you'));
  assert.equal(INBOX_DOCK.tabs['inbox-list'].pinTitle, 'Needs you');
});

test('Tasks no longer draws Notes; Notes keeps the textarea id today-note', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const html = today(s, ctx());
  assert.doesNotMatch(tileOf(html, 'commitments'), /today-note|ws-notes/);
  const notes = tileOf(html, 'notes');
  assert.match(notes, /<\/span>Notes<\/h2>/);
  assert.match(notes, /id="note-state"/);
  assert.match(notes, /<textarea id="today-note" class="ws-textarea ws-notes ws-notes-small" data-workspace-id="personal"/);
  active(s).today = { active: 'Default', items: PRESETS.Default, options: { notes: { size: 'large' } } };
  assert.match(tileOf(today(s, ctx()), 'notes'), /class="ws-textarea ws-notes ws-notes-large"/);
});

test('widgets honour their options', t => {
  const now = Date.parse('2026-11-18T09:30:00Z');
  t.mock.timers.enable({ apis: ['Date'], now });
  const s = buildSnapshot(now, { photo: false });
  const w = active(s);
  const items = [...PRESETS.Default, { id: 'timer', x: 0, y: 22, w: 4, h: 3 }];
  const before = today(s, ctx());
  assert.match(tileOf(before, 'brief'), /class="ws-next"[^]*?class="ws-people"|class="ws-people"[^]*?class="ws-next"/);
  // Up next counts everyone invited but rooms, past the 50 attendees the calendar keeps.
  const crowd = structuredClone(s);
  for (const r of crowd.records) if (r.kind === 'event') r.data.peopleCount = 117;
  assert.match(tileOf(today(crowd, ctx()), 'brief'), /class="ws-people"[^]*?117 attendees/);
  assert.match(tileOf(before, 'calendar'), /ws-tl-free/);
  assert.match(tileOf(before, 'commitments'), /data-form="commitment-add"/);
  assert.match(tileOf(before, 'focus'), /class="ws-focus"/);
  w.today = {
    active: 'Default', items,
    options: {
      brief: { later: false, people: false },
      focus: { stats: ['tasks', 'left'], focus: false },
      calendar: { free: false },
      commitments: { add: false, done: false },
      timer: { minutes: '50' },
    },
  };
  const html = today(s, ctx());
  assert.doesNotMatch(tileOf(html, 'brief'), /class="ws-next"|class="ws-people"/);
  const glance = tileOf(html, 'focus');
  assert.deepEqual([...glance.matchAll(/<strong>[^<]*<\/strong><span>([^<]+)<\/span>/g)].map(m => m[1]), ['Meetings left', 'Open tasks'], 'in their usual order');
  assert.doesNotMatch(glance, /class="ws-focus/);
  assert.doesNotMatch(tileOf(html, 'calendar'), /ws-tl-free/);
  assert.doesNotMatch(tileOf(html, 'commitments'), /data-form="commitment-add"|ws-done-list/);
  // Focus timer starts the length it is set to, through the same focus action as Day at a glance.
  assert.match(tileOf(html, 'timer'), /<strong>50:00<\/strong>[^]*?data-action="focus" data-minutes="50"/);
  s.settings.focusUntil = Math.floor(now / 1000) + 600;
  assert.match(tileOf(today(s, ctx()), 'timer'), /data-countdown-end="[0-9]+"[^]*?data-action="focus" data-minutes="0"/);
});

test('before plugins load a plugin widget still draws', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const w = active(s);
  w.layout = ['brief', 'plugin:github:ci'];
  w.today = { active: 'Mine', items: [{ id: 'brief', x: 0, y: 0, w: 8, h: 4 }, { id: 'plugin:github:ci', x: 8, y: 0, w: 4, h: 4 }] };
  const draw = (pluginsKnown, catalog = []) => today(s, { ...ctx(), pluginsKnown, plugins: { catalog, drawn: {} } });
  const loading = tileOf(draw(false), 'plugin:github:ci');
  assert.match(loading, /data-widget="plugin:github:ci" data-tile="plugin:github:ci" style="--x:8;--y:0;--w:4;--h:4;--order:1"/);
  assert.match(loading, /Its plugin is off/);
  // Once the catalog is known, a widget whose plugin is off isn't drawn; the others stay put.
  const off = draw(true);
  assert.doesNotMatch(off, /data-tile="plugin:github:ci"/);
  assert.match(off, /data-tile="brief" style="--x:0;--y:0;--w:8;--h:4;--order:0"/);
  assert.match(draw(true, [{ id: 'plugin:github:ci', title: 'GitHub CI', description: '', width: 4, plugin: 'github' }]), /data-tile="plugin:github:ci"[^]*?Waiting for its first data/);
});

test('Calendar renders a time grid with hours, overlap columns and escaped titles', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  for (const mode of ['day', 'week', 'month', 'agenda']) {
    const html = calendar(s, ctx({ calendarMode: mode }));
    assert.doesNotMatch(html, /<b>prep<\/b>/, `${mode} escapes provider titles`);
  }
  const week = calendar(s, ctx({ calendarMode: 'week' }));
  assert.match(week, /class="ws-tg"/);
  assert.match(week, /ws-tg-hour/);
  assert.match(week, /Release week/);
  assert.match(week, /Team events/);
  const hidden = calendar(s, { ...ctx({ calendarMode: 'week' }), hidden: new Set(['cal-team']) });
  assert.doesNotMatch(hidden, /Hiring sync/, 'hidden calendars are filtered');
  const detail = eventDetails(s, s.records.find(r => r.id === 'ev-current'));
  assert.match(detail, /Microsoft Teams meeting/);
  assert.match(detail, /4 attendees/);
});

test('Inbox reader escapes untrusted mail and offers provider actions', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const html = inbox(s, ctx());
  assert.doesNotMatch(html, /<img src=x/);
  assert.doesNotMatch(html, /<script>window/);
  assert.match(html, /&lt;img src=x onerror=alert\(1\)&gt;/);
  assert.match(html, /Open in Outlook/);
  assert.match(html, /Snooze/);
});

test('The reader has one action row in a fixed order, with Move to and ••• and no Acknowledge', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const m = s.records.find(r => r.kind === 'message' && r.data.lane === 'critical' && r.data.channel === 'mail' && r.data.url);
  assert.ok(m, 'fixture has a critical Outlook message with a link');
  const html = inboxSections(s, { state: { lane: 'critical', channel: 'all', search: '', inboxLimit: 200, selectedMessage: m.id, ai: {} }, auth: {}, banners: '' })['inbox-reader'];
  const row = html.slice(html.indexOf('class="ws-read-actions"'), html.indexOf('</details>\n  </div>', html.indexOf('class="ws-read-actions"')));
  const order = [...row.matchAll(/<(?:button|summary)[^>]*?(?:data-action="([^"]+)"|title="([^"]+)")/g)].map(x => x[1] || x[2]).filter(a => !/^(message-snooze|message-lane|commitment-menu)$/.test(a));
  const first = a => order.indexOf(a);
  assert.ok(first('message-archive') === 0, `Done leads: ${order}`);
  assert.ok(first('Snooze') > 0 && first('Move to another lane') > first('Snooze'), `Snooze then Move to: ${order}`);
  assert.ok(first('source') > first('Move to another lane'), 'Open in Outlook comes after the triage actions');
  assert.match(row, /data-action="message-archive"[^>]*>|class="ws-btn ws-btn-primary"[^>]*data-action="message-archive"/, 'Done is the primary');
  assert.match(row, /class="ws-btn ws-btn-ghost"[^>]*data-action="source"/, 'Open in Outlook is quiet');
  assert.doesNotMatch(html, /data-action="message-ack"|Acknowledge/, 'no Acknowledge button');
  // Opening a message is what acknowledges it now, so the list doesn't repeat it on every row.
  const seen = structuredClone(s);
  seen.records.find(r => r.id === m.id).data.acknowledgedAt = 1;
  const listHtml = inboxSections(seen, { state: { lane: 'critical', channel: 'all', search: '', inboxLimit: 200, ai: {} }, auth: {}, banners: '' })['inbox-list'];
  assert.doesNotMatch(listHtml, /Acknowledged/, 'no Acknowledged label on list rows');
  assert.doesNotMatch(row, /<select/, 'the lane is a Move to menu, not a select');
  assert.match(row, /data-action="message-lane"[^>]*data-lane="critical"[^>]*aria-checked="true"/, 'the current lane is checked');
  for (const extra of ['commitment', 'message-copy-link']) {
    assert.equal((row.match(new RegExp(`data-action="${extra}"`, 'g')) || []).length, 2, `${extra} is in the row and in •••, one shown at a time`);
  }
  assert.match(html, /class="ws-badge ws-badge-error"[^]*?<\/span><(?:span|button type="button") class="ws-read-reason[^"]*"[^>]*title="Why it's here: [^"]+/, "the reason sits beside the lane badge, not on a red line");
  // A rule's match is a link to the rules; any other reason is plain text.
  const ruled = structuredClone(s);
  const rm = ruled.records.find(r => r.id === m.id);
  rm.data.criticalRule = 'rule-1';
  rm.data.reason = 'Critical rule: \u201cbudget\u201d in the subject or text';
  const ruledHtml = inboxSections(ruled, { state: { lane: 'critical', channel: 'all', search: '', inboxLimit: 200, selectedMessage: m.id, ai: {} }, auth: {}, banners: '' })['inbox-reader'];
  assert.match(ruledHtml, /<button type="button" class="ws-read-reason ws-read-reason-link" data-action="settings-tab" data-tab="queues"[^>]*>Critical rule: “budget” in the subject or text<\/button>/);
  assert.doesNotMatch(ruledHtml, / · seen/, 'no vague "seen" marker');
  assert.doesNotMatch(html, /ws-read-why/, "no separate reason row");
  assert.match(html, /class="ws-msg-glyph"/, 'the channel is the avatar glyph');
  assert.doesNotMatch(html.slice(0, html.indexOf('<h2>')), />Outlook</, 'no Outlook badge');
});

test('Inbox lanes follow the saved order and hide hidden ones; the dialog saves both', () => {
  // Defaults: every lane, in the built-in order.
  assert.deepEqual(laneLayout(null).map(x => [x.key, x.shown]), [['reply', true], ['critical', true], ['waiting', true], ['fyi', true], ['low', true], ['decisions', true]]);
  // Saved order wins; unknown keys drop; lanes the save doesn't know are appended, shown.
  const saved = [{ key: 'critical', shown: true }, { key: 'reply', shown: true }, { key: 'low', shown: false }, { key: 'gone', shown: true }];
  assert.deepEqual(laneLayout(saved).map(x => [x.key, x.shown]), [['critical', true], ['reply', true], ['low', false], ['waiting', true], ['fyi', true], ['decisions', true]]);
  // Nothing shown is not allowed: the defaults come back.
  assert.ok(laneLayout(laneLayout(null).map(x => ({ key: x.key, shown: false }))).every(x => x.shown));
  // A hidden current lane falls back to the first shown one.
  assert.equal(effectiveLane(saved, 'low'), 'critical');
  assert.equal(effectiveLane(saved, 'fyi'), 'fyi');
  // The Inbox opens on the first tab in the user's order.
  assert.equal(effectiveLane(saved), 'critical');
  assert.equal(effectiveLane(null), 'reply');
  // The tab strip draws only shown lanes, in order.
  const s = buildSnapshot(Date.now(), { photo: false });
  const list = inboxSections(s, { state: { lane: 'critical', channel: 'all', search: '', inboxLimit: 200, lanePrefs: saved, ai: {} }, auth: {}, banners: '' })['inbox-list'];
  const tabs = [...list.matchAll(/data-action="lane" data-lane="([a-z]+)"/g)].map(m => m[1]);
  assert.deepEqual(tabs, ['critical', 'reply', 'waiting', 'fyi', 'decisions']);
  assert.match(list, /data-action="inbox-lanes"/, 'View offers Lanes…');
  // A menu stays open through the render every click triggers only when it has an id.
  assert.doesNotMatch(list, /<details class="ws-menu(?![^>]*data-menu=)/, 'every Inbox menu has a data-menu id');
  // The dialog lists every lane with its tick, and saving keeps the DOM order.
  const body = lanesDialogBody(saved);
  assert.deepEqual([...body.matchAll(/name="order" value="([a-z]+)"/g)].map(m => m[1]), ['critical', 'reply', 'low', 'waiting', 'fyi', 'decisions']);
  assert.match(body, /name="shown" value="low">/, 'a hidden lane is unticked');
  assert.match(body, /data-action="lanes-move"[^>]*title="Move Critical up"[^>]*disabled/, 'the first row cannot move up');
  assert.deepEqual(lanesFromForm(['fyi', 'reply'], ['reply'], ['fyi']), [{ key: 'fyi', shown: false, hideEmpty: true }, { key: 'reply', shown: true, hideEmpty: false }]);
  // Hide when empty: an empty lane set so has no tab, unless it is the one open.
  const auto = [{ key: 'reply', shown: true, hideEmpty: true }, { key: 'waiting', shown: true, hideEmpty: true }];
  const keys = (counts, current) => visibleLanes(auto, counts, current).map(x => x.key);
  assert.deepEqual(keys({ reply: 3, waiting: 0 }, 'critical'), ['reply', 'critical', 'fyi', 'low', 'decisions']);
  assert.deepEqual(keys({ reply: 0, waiting: 2 }, 'reply'), ['reply', 'waiting', 'critical', 'fyi', 'low', 'decisions'], 'the open lane stays when it empties');
  assert.match(lanesDialogBody(auto), /name="hideEmpty" value="reply" checked/);
});

test('The reader names recipients compactly: you first, three names and +N, everyone on hover', () => {
  const r = (name, address) => ({ emailAddress: { name, address } });
  assert.equal(recipientLine([], 'me@x.test'), null);
  assert.deepEqual(recipientLine([r('Ann', 'ann@x.test'), r('Me', 'ME@x.test')], 'me@x.test'), { text: 'you, Ann', all: 'you, Ann' });
  assert.deepEqual(recipientLine([r('A', 'a@x'), r('B', 'b@x'), r('C', 'c@x'), r('D', 'd@x')], ''), { text: 'A, B, C, D', all: 'A, B, C, D' });
  assert.deepEqual(recipientLine([r('A', 'a@x'), r('B', 'b@x'), r('C', 'c@x'), r('D', 'd@x'), r('E', 'e@x')], ''), { text: 'A, B, C +2', all: 'A, B, C, D, E' });
  assert.equal(recipientLine([r('', 'only@x')], '').text, 'only@x', 'an address stands in for a missing name');
});

test('Inbox draws its two sections in the saved order', () => {
  // The spec's ids, minimum and default widths, and the pin to Today.
  assert.deepEqual(INBOX_DOCK.initial, [['inbox-list'], ['inbox-reader']]);
  assert.deepEqual(Object.entries(INBOX_DOCK.tabs).map(([id, t]) => [id, t.title, t.min, t.w, t.pin]), [['inbox-list', 'Messages', 320, 420, 'inbox'], ['inbox-reader', 'Message', 380, 720, undefined]]);
  assert.equal(INBOX_DOCK.tabs['inbox-list'].pinTitle, WIDGETS.inbox.title);
  const s = buildSnapshot(Date.now(), { photo: false });
  const sections = inboxSections(s, ctx());
  assert.deepEqual(Object.keys(sections), ['inbox-list', 'inbox-reader']);
  assert.match(sections['inbox-list'], /id="inbox-search"[^]*class="ws-inbox-items"/);
  assert.match(sections['inbox-reader'], /^<section class="ws-reader"/);
  const at = (html, id) => html.indexOf(`data-tab="${id}"`);
  // Without a stored layout: Messages, then Message.
  const plain = inbox(s, ctx());
  assert.match(plain, /^<div class="ws-dock" data-page="inbox">/);
  assert.ok(at(plain, 'inbox-list') > 0 && at(plain, 'inbox-list') < at(plain, 'inbox-reader'));
  // Message moved left: it is drawn first, with both bodies.
  const swapped = swapPanes(normalizeDock(INBOX_DOCK, null), 'p2', -1);
  const html = inbox(s, { ...ctx(), dock: { layouts: { inbox: swapped }, locked: false } });
  assert.ok(at(html, 'inbox-reader') > 0 && at(html, 'inbox-reader') < at(html, 'inbox-list'));
  assert.ok(html.indexOf('class="ws-reader"') < html.indexOf('class="ws-inbox-items"'));
  assert.match(html, /ws-dock-grip/);
  assert.doesNotMatch(inbox(s, { ...ctx(), dock: { layouts: { inbox: swapped }, locked: true } }), /ws-dock-grip/, 'locked: no grips');
});

// ---------------------------------------------------------------- Inbox › Mark all as done

/** A snapshot whose messages are only these: three mail rows and a three-message chat in Needs
 *  reply, one snoozed and one archived reply, and one message in each other lane. */
function markAllSnapshot() {
  const now = Date.now() / 1000;
  const s = buildSnapshot(Date.now(), { photo: false });
  const msg = (id, lane, at, extra = {}) => ({
    id, kind: 'message', source: extra.channel === 'chat' ? `chat:${extra.conversationId}` : 'mail:inbox', connectionId: 'x', workspaceId: null,
    data: { channel: 'mail', title: `Subject ${id}`, text: 'Hello', from: 'Ann Lee', at: now - 1000 + at, lane, lifecycle: 'open', conversationId: `conv-${id}`, ...extra },
  });
  const chat = { channel: 'chat', conversationId: 'chat:g' };
  s.records = s.records.filter(r => r.kind !== 'message').concat([
    msg('r1', 'reply', 100), msg('r2', 'reply', 90, { title: 'Budget review' }), msg('r3', 'reply', 85),
    msg('c1', 'reply', 80, chat), msg('c2', 'reply', 70, chat), msg('c3', 'reply', 60, chat),
    msg('r-snoozed', 'reply', 50, { snoozedUntil: now + 3600 }), msg('r-archived', 'reply', 40, { lifecycle: 'archived' }),
    msg('w1', 'waiting', 30), msg('f1', 'fyi', 20), msg('l1', 'low', 10), msg('k1', 'critical', 5),
  ]);
  return s;
}
const listOf = (s, state) => inboxSections(s, ctx(state))['inbox-list'];
const badgeOf = (html, lane) => Number(html.match(new RegExp(`data-lane="${lane}"[^>]*>[^<]*<span class="ws-count">(\\d+)<`))?.[1] || 0);

test('Mark all as done shows the tab badge count on Needs reply, Waiting, FYI and Low', () => {
  const s = markAllSnapshot();
  for (const [lane, n] of [['reply', 4], ['waiting', 1], ['fyi', 1], ['low', 1]]) {
    const html = listOf(s, { lane });
    assert.equal(badgeOf(html, lane), n, `${lane} badge`);
    assert.match(html, new RegExp(`class="ws-inbox-bulk"[^]*?<strong>${n}</strong> conversations?<`), `${lane} bar count`);
    assert.match(html, /class="ws-inbox-bulk"[^]*?data-action="inbox-mark-all"[^>]*>[^]*?Mark all as done</, lane);
  }
  // "Show archived" is the archive view: N follows the archived rows, and the tab shows their
  // plain count.
  const archived = listOf(s, { lane: 'reply', showArchived: true });
  assert.match(archived, /data-lane="reply"[^>]*>Needs reply<span class="ws-count">1<\/span>/);
  assert.match(archived, /<strong>1<\/strong> conversation</);
});

/** A tab's label and count as drawn: `[class, text]`. */
const tabOf = (html, lane) => {
  const m = html.match(new RegExp(`<button type="button" role="tab" data-action="lane" data-lane="${lane}"[^>]*class="([^"]*)"[^>]*>[^<]*(?:<span class="ws-count">([^<]*)</span>)?</button>`));
  return m ? [m[1], m[2] || ''] : null;
};

test('Critical and Needs reply tabs show the attention split, carry a counted mark and a legend', () => {
  const s = markAllSnapshot();
  const html = listOf(s, { lane: 'reply' });
  const split = attentionSplit(s);
  assert.deepEqual([split.critical, split.reply], [1, 4]);
  assert.deepEqual(tabOf(html, 'critical'), ['ws-lane ws-lane-critical ws-tab-counted', '1']);
  assert.deepEqual(tabOf(html, 'reply'), ['ws-lane ws-lane-reply ws-tab-counted', '4']);
  for (const lane of ['waiting', 'fyi', 'low']) assert.doesNotMatch(tabOf(html, lane)[0], /ws-tab-counted/, lane);
  assert.doesNotMatch(html, /data-lane="decisions"[^>]*ws-tab-counted/);
  // No explanatory paragraph under the tabs; the counted tabs explain themselves on hover.
  assert.doesNotMatch(html, /ws-lanes-legend|ws-counted-mark|Marked tabs/);
  assert.match(html, new RegExp(`data-lane="critical"[^>]*title="Counted in the Inbox badge and the ${MENU_BAR}"`));
});

test('Show archived is the archive view: plain archived counts, no counted marks, an "not counted" legend', () => {
  const s = markAllSnapshot();
  for (const extra of [{}, { channel: 'mail' }, { showSnoozed: true }]) {
    const html = listOf(s, { lane: 'fyi', showArchived: true, ...extra });
    const label = JSON.stringify(extra);
    assert.deepEqual(tabOf(html, 'reply'), ['ws-lane ws-lane-reply', '1'], label);
    assert.deepEqual(tabOf(html, 'critical'), ['ws-lane ws-lane-critical', ''], label);
    assert.doesNotMatch(html, /ws-tab-counted|ws-counted-mark| of \d/, label);
    assert.match(html, /<p class="ws-lanes-legend">Archived — not counted<\/p>/, label);
  }
  // Off again: the counted tabs come back, with no legend paragraph.
  const live = listOf(s, { lane: 'fyi', channel: 'mail' });
  assert.deepEqual(tabOf(live, 'reply'), ['ws-lane ws-lane-reply ws-tab-counted', '3 of 4']);
  assert.doesNotMatch(live, /ws-lanes-legend/);
});

test('under a filter the counted tabs read "x of y", filtered of unfiltered', () => {
  const s = markAllSnapshot();
  const tabs = state => ['critical', 'reply'].map(lane => tabOf(listOf(s, { lane: 'fyi', ...state }), lane)[1]);
  assert.deepEqual(tabs({ channel: 'mail' }), ['1 of 1', '3 of 4'], 'Outlook');
  assert.deepEqual(tabs({ channel: 'chat' }), ['0 of 1', '1 of 4'], 'Teams');
  assert.deepEqual(tabs({ search: 'budget' }), ['0 of 1', '1 of 4'], 'search');
  // Include snoozed counts on both sides (y follows the same visibility as x), so
  // only the source filter and search narrow x: x is never above y.
  assert.deepEqual(tabs({ showSnoozed: true }), ['1 of 1', '5 of 5'], 'Include snoozed');
  assert.deepEqual(tabs({ showSnoozed: true, channel: 'chat' }), ['0 of 1', '1 of 5'], 'Include snoozed, Teams');
  for (const state of [{ channel: 'mail' }, { channel: 'chat' }, { search: 'budget' }, { showSnoozed: true }, { showArchived: true }, { showSnoozed: true, channel: 'chat' }]) {
    for (const t of tabs(state)) {
      const [x, y] = String(t).split(' of ').map(Number);
      assert.ok(y === undefined || Number.isNaN(y) || x <= y, `${JSON.stringify(state)}: ${t}`);
    }
  }
  assert.deepEqual(tabs({}), ['1', '4'], 'no filter: one number');
  // The uncounted tabs keep their row counts.
  assert.equal(tabOf(listOf(s, { lane: 'fyi', channel: 'mail' }), 'fyi')[1], '1');
});

test('The bulk bar puts primary actions on the bar and every action in its ⋯ menu, by group', () => {
  const s = markAllSnapshot();
  const bar = html => html.slice(html.indexOf('class="ws-inbox-bulk"'), html.indexOf('</details>', html.indexOf('class="ws-inbox-bulk"')));
  const menu = html => bar(html).slice(bar(html).indexOf('ws-menu-panel'));
  let html = listOf(s, { lane: 'reply' });
  assert.equal((bar(html).match(/data-action="inbox-mark-all"/g) || []).length, 2, 'on the bar and in the menu');
  assert.match(menu(html), /All 4 in Needs reply · in Connect/);
  assert.doesNotMatch(menu(html), /Also changes Outlook/, 'no Microsoft 365 group without such an action');
  BULK_ACTIONS.push({ action: 'inbox-test-read', label: 'Mark all as read', iconName: 'mail', primary: false, m365: true, lanes: ['reply'] });
  try {
    html = listOf(s, { lane: 'reply' });
    assert.match(menu(html), /Also changes Outlook \/ Teams<\/p>[^]*?data-action="inbox-test-read"/, 'a new entry lands in its group');
    assert.doesNotMatch(bar(html).slice(0, bar(html).indexOf('<details')), /inbox-test-read/, 'not primary, so not on the bar');
    assert.doesNotMatch(listOf(s, { lane: 'waiting' }), /inbox-test-read/, 'an action shows only on the lanes it lists');
  } finally { BULK_ACTIONS.pop(); }
});

test('Mark all as done shows on Critical and is absent on Decisions and an empty tab', () => {
  const s = markAllSnapshot();
  assert.ok(MARK_ALL_LANES.includes('critical'));
  assert.match(listOf(s, { lane: 'critical' }), /class="ws-inbox-bulk"[^]*?data-action="inbox-mark-all"/, 'critical');
  assert.doesNotMatch(listOf(s, { lane: 'decisions' }), /inbox-mark-all|Mark all as done/, 'decisions');
  s.records = s.records.filter(r => r.id !== 'k1');
  assert.doesNotMatch(listOf(s, { lane: 'critical' }), /inbox-mark-all/, 'an empty Critical has no control');
  s.records = s.records.filter(r => r.id !== 'l1');
  assert.doesNotMatch(listOf(s, { lane: 'low' }), /inbox-mark-all|Mark all as done/, 'no rows, no control');
  assert.doesNotMatch(listOf(s, { lane: 'reply', search: 'nothing matches this' }), /inbox-mark-all/, 'search leaves nothing');
});

test('markAllIds covers every shown message of the tab, not just the drawn rows', () => {
  const s = markAllSnapshot();
  const ids = state => markAllIds(s, ctx(state).state).sort();
  assert.deepEqual(ids({ lane: 'reply' }), ['c1', 'c2', 'c3', 'r1', 'r2', 'r3'], 'every message behind the collapsed chat row');
  assert.deepEqual(ids({ lane: 'reply', inboxLimit: 1 }), ['c1', 'c2', 'c3', 'r1', 'r2', 'r3'], 'beyond Show more');
  assert.deepEqual(ids({ lane: 'reply', search: 'budget' }), ['r2'], 'search filter');
  assert.deepEqual(ids({ lane: 'reply', channel: 'chat' }), ['c1', 'c2', 'c3'], 'channel filter');
  assert.deepEqual(ids({ lane: 'reply', channel: 'mail' }), ['r1', 'r2', 'r3']);
  assert.deepEqual(ids({ lane: 'reply', showSnoozed: true }), ['c1', 'c2', 'c3', 'r-snoozed', 'r1', 'r2', 'r3'], 'snoozed only when shown');
  assert.deepEqual(ids({ lane: 'reply', showArchived: true }), [], 'archived rows are left alone');
  assert.deepEqual(ids({ lane: 'waiting' }), ['w1']);
  assert.deepEqual(ids({ lane: 'critical' }), ['k1']);
  assert.deepEqual(ids({ lane: 'decisions' }), []);
});

test('Mark all as done on Critical under the Outlook filter leaves Teams Critical alone', () => {
  const s = markAllSnapshot();
  const k1 = s.records.find(r => r.id === 'k1');
  s.records.push({ ...k1, id: 'k-teams', source: 'chat:chat:k', data: { ...k1.data, channel: 'chat', conversationId: 'chat:k' } });
  assert.deepEqual(markAllIds(s, ctx({ lane: 'critical', channel: 'mail' }).state), ['k1']);
  assert.deepEqual(markAllIds(s, ctx({ lane: 'critical' }).state).sort(), ['k-teams', 'k1']);
});

test('every message row has a Done button beside its row, Decisions cards none', () => {
  const s = markAllSnapshot();
  for (const [lane, id] of [['critical', 'k1'], ['reply', 'r1'], ['waiting', 'w1'], ['fyi', 'f1'], ['low', 'l1']]) {
    const html = listOf(s, { lane });
    const row = html.match(new RegExp(`<div class="ws-inbox-row-wrap" role="presentation"><button type="button" role="option"[^>]*data-action="select-message" data-id="${id}">[^]*?</button><button type="button" class="ws-btn[^"]*ws-inbox-done"[^>]*data-action="message-done" data-id="${id}"`));
    assert.ok(row, `${lane}: Done is the row's sibling`);
    assert.doesNotMatch(row[0].slice(0, row[0].lastIndexOf('<button')), /message-done/, `${lane}: not inside the row`);
  }
  assert.doesNotMatch(listOf(s, { lane: 'decisions' }), /message-done/);
  // An archived row (Show archived) keeps Restore in the reader, and has no Done of its own.
  const archived = listOf(s, { lane: 'reply', showArchived: true });
  assert.match(archived, /data-action="select-message" data-id="r-archived"/);
  assert.doesNotMatch(archived, /data-action="message-done" data-id="r-archived"/);
});

test('a seen Critical row stays listed with a Seen mark and is not counted', () => {
  const s = markAllSnapshot();
  const k2 = s.records.find(r => r.id === 'k1');
  s.records.push({ ...k2, id: 'k2', data: { ...k2.data, conversationId: 'conv-k2', acknowledgedAt: 1 } });
  const html = listOf(s, { lane: 'critical' });
  const row = id => html.match(new RegExp(`<button type="button" role="option"[^>]*data-id="${id}">[^]*?</button>`))?.[0] || '';
  assert.match(row('k2'), /class="ws-inbox-row[^"]*ws-seen/);
  assert.match(row('k2'), /<span class="ws-flag-seen"[^>]*>[^]*?Seen<\/span>/);
  assert.doesNotMatch(row('k1'), /ws-seen|Seen</, 'unseen Critical has no mark');
  assert.equal(badgeOf(html, 'critical'), 1, 'the seen one is not counted');
  assert.doesNotMatch(listOf(s, { lane: 'reply' }), /ws-flag-seen/, 'only Critical rows are marked');
});

test('markDone: each Done has its own Undo that restores only what it changed', async () => {
  const calls = [];
  const toasts = [];
  const mutate = async (op, data) => {
    calls.push([op, data]);
    return op === 'inbox_bulk_decision' ? { changed: data.action === 'archive' ? data.ids.filter(i => !i.startsWith('gone')) : data.ids, skipped: [] } : { saved: true };
  };
  const toast = (message, tone, action) => toasts.push({ message, tone, action });
  await markDone({ mutate, toast }, ['a']);
  await markDone({ mutate, toast }, ['b']);
  assert.deepEqual(calls, [['inbox_decision', { id: 'a', action: 'archive' }], ['inbox_decision', { id: 'b', action: 'archive' }]]);
  assert.equal(toasts.length, 2, 'the toasts stack');
  assert.ok(toasts.every(t => t.action?.label === 'Undo'));
  await toasts[0].action.run();
  assert.deepEqual(calls.at(-1), ['inbox_decision', { id: 'a', action: 'restore' }], 'the first Undo restores the first thread only');
  assert.equal(calls.length, 3);
  // Many: one bulk write, and Undo restores exactly what changed.
  await markDone({ mutate, toast }, ['c', 'gone', 'd']);
  assert.deepEqual(calls.at(-1), ['inbox_bulk_decision', { ids: ['c', 'gone', 'd'], action: 'archive' }]);
  assert.equal(toasts.at(-1).message, 'Marked 2 done.');
  await toasts.at(-1).action.run();
  assert.deepEqual(calls.at(-1), ['inbox_bulk_decision', { ids: ['c', 'd'], action: 'restore' }]);
  // Nothing changed: no Undo.
  await markDone({ mutate, toast }, ['gone', 'gone-too']);
  assert.equal(toasts.at(-1).message, 'Nothing to mark done.');
  assert.equal(toasts.at(-1).action, undefined);
});

test('the reader shows the newest twelve messages newest first, under the reply box', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const now = Date.now() / 1000;
  const n = i => String(i).padStart(2, '0');
  const thread = Array.from({ length: 14 }, (_, k) => ({
    id: `t${n(k + 1)}`, kind: 'message', source: 'mail:inbox', connectionId: 'x', workspaceId: null,
    data: { channel: 'mail', title: 'Long thread', text: `body-${n(k + 1)}`, from: 'Ann Lee', at: now - 1000 + k, lane: 'reply', lifecycle: 'open', conversationId: 'conv-long' },
  }));
  s.records = s.records.filter(r => r.kind !== 'message').concat(thread);
  const html = inboxSections(s, ctx({ lane: 'reply', selectedMessage: 't14' }))['inbox-reader'];
  const bodies = [...html.matchAll(/class="ws-bubble-body">body-(\d+)</g)].map(m => m[1]);
  assert.equal(bodies.length, 12);
  assert.equal(bodies[0], '14', 'newest first');
  assert.equal(bodies[11], '03', 'the 12th is the third oldest');
  assert.ok(!bodies.includes('01') && !bodies.includes('02'), 'the oldest two stay out');
  assert.ok(html.indexOf('data-form="reply"') > 0 && html.indexOf('data-form="reply"') < html.indexOf('class="ws-thread"'), 'reply box above the thread');
  // The conversation itself keeps its oldest-first order.
  assert.deepEqual(conversation(s, thread[13]).map(m => m.id).slice(0, 2), ['t01', 't02']);
});

test("Calendar's sidebar toggle collapses the Calendars section", async () => {
  assert.deepEqual(CALENDAR_DOCK.initial, [['cal-side'], ['cal-main']]);
  assert.deepEqual(Object.entries(CALENDAR_DOCK.tabs).map(([id, t]) => [id, t.title, t.min, t.w, t.pin]), [['cal-side', 'Calendars', 220, 260, undefined], ['cal-main', 'Calendar', 480, 1000, 'calendar']]);
  assert.equal(CALENDAR_DOCK.tabs['cal-main'].pinTitle, WIDGETS.calendar.title);
  const s = buildSnapshot(Date.now(), { photo: false });
  const open = calendar(s, ctx());
  assert.match(open, /class="ws-mini"/);
  assert.match(open, /data-action="calendar-sidebar"/);
  assert.doesNotMatch(open, /ws-cal-collapsed/);
  // The toolbar's toggle collapses the Calendars section through the page's sections.
  const saved = {};
  let renders = 0;
  const dock = attachDock({ addEventListener() {} }, {
    defs: { calendar: CALENDAR_DOCK },
    layouts: { get: page => saved[page] || normalizeDock(CALENDAR_DOCK, null), set: (page, layout) => { saved[page] = layout; } },
    render: async () => { renders++; },
  });
  await dock.setCollapsed('calendar', 'cal-side', true);
  assert.equal(renders, 1);
  const html = calendar(s, { ...ctx(), dock: { layouts: saved, locked: false } });
  assert.match(html, /<section class="ws-pane ws-pane-collapsed" data-pane="p1"[^>]*>\s*<div class="ws-pane-rail"[^]*?Calendars/);
  assert.doesNotMatch(html, /class="ws-mini"/, 'the collapsed section draws no mini month');
  assert.match(html, /data-action="calendar-sidebar"/);
  await dock.setCollapsed('calendar', 'cal-side', false);
  assert.match(calendar(s, { ...ctx(), dock: { layouts: saved, locked: false } }), /class="ws-mini"/);
});

test('the section menu moves a section, resets the page with Undo and keeps one section open', async () => {
  const saved = {};
  const toasts = [];
  const said = [];
  const dock = attachDock({ addEventListener() {} }, {
    defs: { inbox: INBOX_DOCK },
    layouts: { get: page => saved[page] || normalizeDock(INBOX_DOCK, null), set: (page, layout) => { saved[page] = layout; } },
    render: async () => {},
    toast: (message, tone, action) => toasts.push({ message, action }),
    announce: text => said.push(text),
  });
  const el = dataset => ({ dataset: { page: 'inbox', ...dataset } });
  await dock.handle('dock-move', el({ pane: 'p2', dir: '-1' }));
  assert.deepEqual(saved.inbox.panes.map(p => p.tabs[0]), ['inbox-reader', 'inbox-list']);
  await dock.handle('dock-collapse', el({ pane: 'p2' }));
  assert.equal(said.at(-1), 'Message collapsed to a rail');
  await dock.handle('dock-collapse', el({ pane: 'p1' }));
  assert.equal(toasts.at(-1).message, 'Keep at least one section open');
  assert.deepEqual(saved.inbox.panes.map(p => p.collapsed), [true, false]);
  await dock.handle('dock-reset', el({}));
  assert.deepEqual(saved.inbox, normalizeDock(INBOX_DOCK, null));
  assert.equal(toasts.at(-1).message, 'Inbox is back to its original layout');
  await toasts.at(-1).action.run();
  assert.deepEqual(saved.inbox.panes.map(p => [p.tabs[0], p.collapsed]), [['inbox-reader', true], ['inbox-list', false]], 'Undo brings the layout back');
});

test('locked: a double-click on a divider keeps the widths and says the layouts are locked', async () => {
  const saved = {};
  const on = {};
  const nudged = [];
  let locked = true;
  attachDock({ addEventListener: (type, fn) => { on[type] = fn; } }, {
    defs: { inbox: INBOX_DOCK },
    layouts: { get: page => saved[page] || normalizeDock(INBOX_DOCK, null), set: (page, layout) => { saved[page] = layout; } },
    render: async () => {},
    locked: () => locked,
    nudge: () => { nudged.push('Layouts are locked'); },
  });
  // Messages pulled 200 px wider than its default.
  saved.inbox = resizePair(normalizeDock(INBOX_DOCK, null), INBOX_DOCK, 0, 420, 720, 200);
  const split = { dataset: { page: 'inbox', split: '0' } };
  const dblclick = async () => {
    on.dblclick({ target: { closest: sel => (sel === '.ws-dock > .ws-split' ? split : null) } });
    await new Promise(resolve => setImmediate(resolve));
  };
  await dblclick();
  assert.deepEqual(saved.inbox.panes.map(p => p.w), [620, 520], 'the widths are kept');
  assert.equal(nudged.length, 1, 'the lock says so, with Unlock');
  // Unlocked, the same double-click gives both sections their default widths.
  locked = false;
  await dblclick();
  assert.deepEqual(saved.inbox.panes.map(p => p.w), [420, 720]);
  assert.equal(nudged.length, 1);
});

test('old_ai_pin_controls_are_gone', async () => {
  const { readFile } = await import('node:fs/promises');
  const general = settings(buildSnapshot(Date.now()), ctx({ settingsTab: 'general' }));
  assert.doesNotMatch(general, /ai-probe|ai-pin|Pin profile|Re-pin/);
  assert.match(general, /data-action="settings-tab"[^>]*data-tab="ai"[^>]*>(?:(?!<\/button>).)*Claude settings/);
  assert.match(general, /Choose Claude Code or a CodeMie profile/);
  for (const file of ['app.js', 'view-inbox.js', 'view-settings.js']) {
    const source = await readFile(new URL(`../workspace/${file}`, import.meta.url), 'utf8');
    // `ai-draft` is the Milestone 2 composer (Task 8); the Milestone 1 pin and probe stay gone.
    assert.doesNotMatch(source, /ai-probe|ai-pin|ai-load|ai_probe|aiProfile|claude-api/, file);
  }
  assert.ok(REBASE_SAFE.has('ai_settings_save'));
  assert.ok(!REBASE_SAFE.has('ai_test'));
});

test('background syncs stay quiet; a sync you start shows; the interval is a setting, every minute by default', () => {
  const s = buildSnapshot(Date.now());
  s.connection.lastSync = Math.floor(Date.now() / 1000) - 30;
  const sync = (force, state = 'running') => ({ id: `sync-${force}`, kind: 'sync', state, dueAt: 0, payload: { force } });
  const shell = () => renderShell({ snapshot: s, route: 'today', resolvedDark: false });
  const microsoft = () => settings(s, ctx({ settingsTab: 'microsoft' }));
  s.jobs = [sync(false)];
  assert.doesNotMatch(shell(), /Syncing…/, 'a background round is quiet');
  assert.match(microsoft(), /data-action="sync"[^>]*>[^]*?Sync now/, 'Sync now stays available');
  s.jobs = [sync(true, 'queued')];
  assert.match(shell(), /Syncing…/, 'Sync now shows');
  assert.match(microsoft(), /Syncing…/);
  s.connection.lastSync = null;
  s.jobs = [sync(false)];
  assert.match(shell(), /Syncing…/, 'the very first sync shows');
  s.jobs = [];
  delete s.settings.syncEveryMin;
  const html = microsoft();
  assert.match(html, /Check for new mail and chats/);
  assert.match(html, /<option value="1" selected>Every minute \(default\)<\/option>/);
  s.settings.syncEveryMin = 15;
  assert.match(microsoft(), /<option value="15" selected>Every 15 minutes<\/option>/);
});

test('Settings shows this hour’s meaning judgments, read-only, from the snapshot', () => {
  const { snapshot } = JSON.parse(readFileSync(new URL('./fixtures/contract/settings-meaning-use.json', import.meta.url), 'utf8'));
  const s = { ...buildSnapshot(Date.now()), meaningUse: snapshot.meaningUse };
  const html = settings(s, ctx({ settingsTab: 'queues' }));
  assert.match(html, /Match by meaning/);
  assert.match(html, /2 of 100 meaning checks used this hour/);
  assert.doesNotMatch(html, /name="[^"]*meaning[^"]*"/, 'the cap is not editable');
  // None this hour: the snapshot leaves the key out.
  assert.match(settings(buildSnapshot(Date.now()), ctx({ settingsTab: 'queues' })), /0 of 100 meaning checks used this hour/);
  assert.equal(jobLabel({ kind: 'meaning_judge' }), 'Meaning check');
});

test('Settings shows the account profile and automatic sources, no source picker', () => {
  const s = buildSnapshot(Date.now());
  const html = settings(s, ctx({ settingsTab: 'microsoft' }));
  assert.match(html, /Taylor Morgan/);
  assert.match(html, /Lead Software Engineer/);
  assert.match(html, /data:image\/png;base64,/);
  assert.match(html, /Synced automatically/);
  assert.match(html, /3 calendars/);
  assert.doesNotMatch(html, /name="chat"/, 'no Teams chat checkboxes');
  const signedOut = settings(buildSnapshot(Date.now(), { connected: false }), ctx({ settingsTab: 'microsoft' }));
  assert.match(signedOut, /Sign in with Microsoft/);
  for (const tab of ['general', 'appearance', 'notifications', 'queues', 'privacy', 'activity', 'updates']) {
    assert.ok(settings(s, ctx({ settingsTab: tab })).length > 200, tab);
  }
  // The CodeMie tabs render what the CodeMie controller gives them, never the embedded installer.
  const codemie = { panel: (tab) => `<p data-panel="${tab}">panel</p>`, headerActions: () => '<button data-action="cm-x">Act</button>', tabDots: new Set(['cm-agents']) };
  const overview = settings(s, { ...ctx({ settingsTab: 'cm-overview' }), codemie });
  assert.match(overview, /data-panel="cm-overview"/);
  assert.match(overview, /data-action="cm-x"/);
  assert.match(overview, /data-tab="cm-agents"[^>]*>.*?ws-dot-alert/s);
  assert.doesNotMatch(overview, /legacy-host|CLI usage analytics/);
});

// ---------------------------------------------------------------- hidden workspaces

test('shell_has_no_workspaces_entry_or_switcher', () => {
  const html = renderShell({ snapshot: buildSnapshot(Date.now()), route: 'today', resolvedDark: false });
  assert.deepEqual(NAV.map(([id]) => id), ['today', 'inbox', 'calendar', 'meetings', 'tasks', 'automations', 'analytics']);
  assert.match(html, /data-route="automations"/);
  assert.doesNotMatch(html, /data-route="workspaces"/);
  assert.doesNotMatch(html, /workspace-select|ws-workspace-switch|ws-ws-dot|Active workspace/);
  assert.match(html, /data-route="settings"/);
  assert.match(html, /data-action="theme-toggle"/);
  assert.match(html, /ws-bell/);
  assert.match(html, /ws-sync-pill/);
});

test('NAV lists Today, then Work (Inbox, Calendar, Meetings, Tasks) and AI (Automations, Analytics)', () => {
  assert.deepEqual(NAV, [['today', 'Today'], ['inbox', 'Inbox'], ['calendar', 'Calendar'], ['meetings', 'Meetings'], ['tasks', 'Tasks'], ['automations', 'Automations'], ['analytics', 'Analytics']]);
  const now = Date.UTC(2026, 10, 18, 12);
  const html = renderShell({ snapshot: withTasks(buildSnapshot(now, { photo: false }), now), route: 'tasks', resolvedDark: true });
  assert.match(html, /data-route="tasks" aria-current="page"><svg[^]*?<span>Tasks<\/span><small class="ws-count" title="Tasks to review">2<\/small>/, 'Tasks is current and counts the tasks to review');
  assert.doesNotMatch(renderShell({ snapshot: buildSnapshot(now, { photo: false }), route: 'today', resolvedDark: true }), /Tasks to review/);
  // Meetings has its own icon and counts what waits for the person: to do and needs you.
  const meetingsHtml = renderShell({ snapshot: withMeetings(buildSnapshot(now, { photo: false }), now), route: 'meetings', resolvedDark: true, now });
  assert.match(meetingsHtml, /data-route="meetings" aria-current="page"><svg[^>]*>(?!<circle cx="5")[^]*?<span>Meetings<\/span><small class="ws-count" title="Transcripts waiting for you">5<\/small>/);
});

test('boot_selects_personal_when_another_workspace_is_active', async () => {
  const calls = [];
  const store = { mutate: async (...args) => { calls.push(args); } };
  await bootWorkspace(store, { settings: { activeWorkspace: 'atlas' } });
  assert.deepEqual(calls, [['workspace_select', { id: 'personal' }]]);
});

test('boot_does_nothing_when_personal_is_active', async () => {
  const calls = [];
  const store = { mutate: async (...args) => { calls.push(args); } };
  await bootWorkspace(store, { settings: { activeWorkspace: 'personal' } });
  assert.deepEqual(calls, []);
});

test('a tray row opens its Inbox lane or the Tasks Due filter', () => {
  const st = () => ({ lane: 'fyi', selectedMessage: 'm-1', tasks: newTasksView() });
  let state = st();
  assert.equal(applyOpenTarget(state, { route: 'inbox', lane: 'reply' }), 'inbox');
  assert.equal(state.lane, 'reply');
  state = st();
  assert.equal(applyOpenTarget(state, { route: 'inbox', lane: 'critical' }), 'inbox');
  assert.equal(state.lane, 'critical');
  // Without a lane (the count is Unknown) or with one it doesn't know: the Inbox as it was.
  for (const payload of [{ route: 'inbox' }, { route: 'inbox', lane: 'fyi' }]) {
    state = st();
    assert.equal(applyOpenTarget(state, payload), 'inbox');
    assert.equal(state.lane, 'fyi', JSON.stringify(payload));
  }
  state = st();
  assert.equal(applyOpenTarget(state, { route: 'tasks', due: 'today' }), 'tasks');
  assert.equal(state.tasks.filters.due, 'today');
  state = st();
  assert.equal(applyOpenTarget(state, { route: 'tasks' }), 'tasks', "the daily reminder's tasks");
  assert.equal(state.tasks.filters.due, 'any');
  assert.equal(applyOpenTarget(st(), { itemId: 'm-1' }), null);
  // A count row opens the set it counted: no Inbox filter, no Tasks filter but Due, no Archive.
  const filtered = () => ({ ...st(), channel: 'mail', search: 'budget', showArchived: true, showSnoozed: true, tasks: { ...newTasksView(), archive: true, filters: { who: 'others', person: 'p', meeting: 'm', due: 'week', q: 'x' } } });
  state = filtered();
  applyOpenTarget(state, { route: 'inbox', lane: 'critical' });
  assert.deepEqual([state.lane, state.channel, state.search, state.showArchived, state.showSnoozed], ['critical', 'all', '', false, false]);
  state = filtered();
  applyOpenTarget(state, { route: 'tasks', due: 'today' });
  assert.deepEqual(state.tasks.filters, { who: 'all', person: '', meeting: '', due: 'today', q: '' });
  assert.equal(state.tasks.archive, false);
});

test('notifications never navigate into a hidden workspace', () => {
  assert.equal(notificationWorkspaceToSelect({ workspaceId: 'atlas' }, 'personal'), null);
  assert.equal(notificationWorkspaceToSelect({ workspaceId: 'atlas' }, 'atlas'), null);
  assert.equal(notificationWorkspaceToSelect({ workspaceId: 'personal' }, 'personal'), null);
  assert.equal(notificationWorkspaceToSelect({}, 'personal'), null);
  assert.equal(notificationWorkspaceToSelect({ workspaceId: 'personal' }, 'atlas'), 'personal');
});

// ---------------------------------------------------------------- focus after a re-render

/** A stand-in for a DOM element: a tag and its attributes, in source order. */
const control = (tag, attrs) => ({ tagName: tag.toUpperCase(), attributes: Object.entries(attrs).map(([name, value]) => ({ name, value })) });

test('focus_returns_only_to_the_exact_control', () => {
  // Siblings that differ only by one data-* attribute must get different selectors.
  const pairs = [
    [{ 'data-action': 'ai-draft-choice', 'data-index': '0', 'data-option': 'Yes, 11:00 works for me' }, { 'data-action': 'ai-draft-choice', 'data-index': '0', 'data-option': "Sorry, I can't make 11:00" }],
    [{ role: 'tab', 'data-action': 'channel', 'data-channel': 'mail', 'aria-selected': 'true' }, { role: 'tab', 'data-action': 'channel', 'data-channel': 'chat', 'aria-selected': 'false' }],
    [{ type: 'checkbox', 'data-action': 'graph-permission', 'data-cap': 'mail_send' }, { type: 'checkbox', 'data-action': 'graph-permission', 'data-cap': 'chat_send' }],
  ];
  for (const [a, b] of pairs) {
    const sa = controlSelector(control('button', a));
    const sb = controlSelector(control('button', b));
    assert.ok(sa && sb && sa !== sb, `${sa} vs ${sb}`);
    assert.doesNotMatch(sa, /aria-|role=/, 'state that changes on render is not part of the identity');
  }
  assert.equal(controlSelector(control('button', { 'data-action': 'ai-draft-choice', 'data-option': 'Say "yes" \\ no' })),
    'button[data-action="ai-draft-choice"][data-option="Say \\"yes\\" \\\\ no"]', 'quotes and backslashes are escaped');
  assert.equal(controlSelector(control('textarea', { id: 'reply-body', name: 'body', class: 'ws-textarea' })), 'textarea[id="reply-body"][name="body"]');
  assert.equal(controlSelector(control('button', { class: 'ws-btn', type: 'button' })), null, 'nothing that tells it apart');
  // A tooltip's text changes with the control's state (Fold AI, then AI: Automations, Analytics).
  assert.equal(controlSelector(control('button', { 'data-action': 'sidebar-fold', 'data-group': 'ai', 'data-tip': 'Fold AI' })), 'button[data-action="sidebar-fold"][data-group="ai"]', 'data-tip is not part of the identity');
  assert.equal(controlSelector(null), null);

  // Focus goes back only when exactly one control matches.
  const root = n => ({ querySelectorAll: () => Array.from({ length: n }, (_, i) => ({ i })) });
  assert.deepEqual(soleMatch(root(1), 'button'), { i: 0 });
  assert.equal(soleMatch(root(2), 'button'), null, 'two candidates: leave focus alone');
  assert.equal(soleMatch(root(0), 'button'), null);
  assert.equal(soleMatch(root(1), null), null);
});

// ---------------------------------------------------------------- tasks

const TASKS_NOW = Date.UTC(2026, 10, 18, 12);
const tasksSnapshot = () => withTasks(buildSnapshot(TASKS_NOW, { photo: false, zone: 'UTC' }), TASKS_NOW);
const tasksCtx = (view = {}) => ({ state: { tasks: { ...newTasksView(), ...view } }, now: TASKS_NOW, banners: '' });
/** The markup of one card, from its article to the next one. */
const cardOf = (html, id) => html.match(new RegExp(`<article[^>]*data-task="${id}"[^]*?</article>`))?.[0] || '';

test('the Tasks Due filter offers "Due today or overdue"', () => {
  const s = withTasks(buildSnapshot(Date.now(), { photo: false }));
  const html = tasksPage(s, tasksCtx());
  assert.match(html, /data-filter="due"[^]*?<option value="today"[^>]*>Due today or overdue<\/option>/);
  assert.match(tasksPage(s, tasksCtx({ filters: { who: 'all', person: '', meeting: '', due: 'today', q: '' } })), /<option value="today" selected>Due today or overdue<\/option>/);
});

test('tasks board renders five columns, review cards with Accept/Dismiss, overdue in red', () => {
  const s = tasksSnapshot();
  s.records.push({ ...s.records.find(r => r.id === 'task-tenant'), id: 'task-xss', data: { ...s.records.find(r => r.id === 'task-tenant').data, text: '<img src=x onerror=alert(1)> escaped task', order: 20 } });
  const html = tasksPage(s, tasksCtx());
  assert.match(html, /<h1>Tasks<\/h1>/);
  const columns = [...html.matchAll(/<section class="ws-task-col[^"]*" data-col="([a-z]+)"/g)].map(m => m[1]);
  assert.deepEqual(columns, ['review', 'todo', 'doing', 'waiting', 'done']);
  for (const [col, name, count] of [['review', 'To review', 2], ['todo', 'To do', 6], ['doing', 'In progress', 1], ['waiting', 'Waiting', 1], ['done', 'Done', 2]]) {
    assert.match(html, new RegExp(`data-col="${col}"[^>]*>[^]*?<h2>${name}</h2><span class="ws-task-col-count"[^>]*>${count}</span>`), col);
  }
  // Review cards: the quote, Accept and Dismiss, no quick check.
  const review = cardOf(html, 'task-share');
  assert.match(review, /data-action="task-accept" data-id="task-share"/);
  assert.match(review, /data-action="task-dismiss" data-id="task-share"/);
  assert.match(review, /“I’ll share the Tasks board mockups tomorrow\.”/);
  assert.match(review, /Daily stand-up/);
  assert.doesNotMatch(review, /data-action="task-done"/);
  // Overdue: first in To do, red, with its chip.
  const todo = html.match(/<section class="ws-task-col" data-col="todo"[^]*?<\/section>/)[0];
  assert.ok(todo.indexOf('data-task="task-legal"') < todo.indexOf('data-task="task-names"'), 'overdue first');
  const legal = cardOf(html, 'task-legal');
  assert.match(legal, /class="ws-task ws-task-overdue"/);
  assert.match(legal, /ws-due ws-due-overdue/);
  assert.match(legal, /Sam/);
  // Owners by name with initials; mine says You; nobody's says Nobody.
  assert.match(cardOf(html, 'task-demo'), /<span class="ws-avatar[^"]*"[^>]*>TM<\/span><span>You<\/span>/);
  assert.match(cardOf(html, 'task-tenant'), /Nobody/);
  // Every card is dragged by pointer (board-drag.test.mjs), never as an HTML5 drag the macOS
  // window would swallow, and has a Move to menu for the keyboard.
  assert.doesNotMatch(legal, /draggable=/);
  assert.match(legal, /Move to[^]*?data-action="task-move" data-id="task-legal" data-col="doing"/);
  // Its title is the one task-open control on the card, so focus finds it again after a render.
  assert.equal([...legal.matchAll(/data-action="task-open"/g)].length, 1);
  assert.match(legal, /data-action="task-edit" data-id="task-legal"/);
  assert.doesNotMatch(legal, /data-action="task-move" data-id="task-legal" data-col="todo"/, 'not to where it is');
  assert.doesNotMatch(legal, /data-col="review"/, 'never back to review');
  // Add a task at the foot of every column but To review and Done (Done has its + above); drop
  // zones in all but To review.
  assert.deepEqual([...html.matchAll(/data-action="task-quick" data-col="([a-z]+)"/g)].map(m => m[1]).filter((c, i, a) => a.indexOf(c) === i), ['todo', 'doing', 'waiting']);
  assert.deepEqual([...html.matchAll(/data-drop="([a-z]+)"/g)].map(m => m[1]), ['todo', 'doing', 'waiting', 'done']);
  // Done a month ago is in the Archive, which the header opens; Done's foot archives the rest and
  // says when they go on their own; a done card archives from its tools and its menu.
  assert.doesNotMatch(html, /data-task="task-room"/);
  assert.match(html, /data-action="tasks-archive"[^>]*>[^]*?<span>Archive<\/span><span class="ws-count"[^>]*>1<\/span>/);
  const done = html.match(/<section class="ws-task-col" data-col="done"[^]*?<\/section>/)[0];
  assert.match(done, /data-action="task-archive-all">[^]*?<span>Archive all 2<\/span>/);
  assert.match(done, /Done tasks move to the Archive after <button[^>]*data-action="settings-tab" data-tab="meetings-tasks">14 days<\/button>/);
  assert.doesNotMatch(done, /<span>Add a task<\/span>/);
  assert.equal([...cardOf(html, 'task-pilot').matchAll(/data-action="task-archive" data-id="task-pilot"/g)].length, 2, 'its tools and its menu');
  assert.doesNotMatch(cardOf(html, 'task-legal'), /task-archive/, 'only done cards');
  // Older done tasks and dismissed ones have no links of their own any more.
  assert.doesNotMatch(html, /tasks-older|tasks-dismissed|Re-check the old dashboard/);
  // Provider and person text is escaped.
  assert.doesNotMatch(html, /<img src=x/);
  assert.match(html, /&lt;img src=x onerror=alert\(1\)&gt; escaped task/);
  // Filters: lanes with counts, person, meeting and due selects, search.
  assert.match(html, /data-action="tasks-who" data-who="others" aria-selected="false">Owed to me<span class="ws-count">5<\/span>/);
  assert.match(html, /data-filter="meeting"[^]*?<option value="ev-sync">Parnell CodeMie conversations syncup/);
  assert.match(html, /<option value="overdue">Overdue \(1\)<\/option>/);
  assert.match(html, /id="tasks-search"/);
  // Renamed columns come from Settings › Meetings.
  s.settings.meetings = { columns: { todo: 'Next up' } };
  assert.match(tasksPage(s, tasksCtx()), /<h2>Next up<\/h2>/);
  // A filter shows only what matches, with Clear filters.
  const owed = tasksPage(s, tasksCtx({ filters: { who: 'others', person: '', meeting: '', due: 'overdue', q: '' } }));
  assert.deepEqual([...owed.matchAll(/data-task="([^"]+)"/g)].map(m => m[1]), ['task-legal']);
  assert.match(owed, /data-action="tasks-clear"/);
  // Without the meetings in the snapshot (signed out) a card still says where it came from.
  const out = tasksSnapshot();
  out.records = out.records.filter(r => !['meeting', 'event'].includes(r.kind));
  const plain = tasksPage(out, tasksCtx());
  assert.match(cardOf(plain, 'task-legal'), /From a meeting/);
  assert.match(cardOf(plain, 'task-tenant'), /Added by you/);
});

test('low-confidence review cards show Check the owner', () => {
  const html = tasksPage(tasksSnapshot(), tasksCtx());
  assert.match(cardOf(html, 'task-bug'), /Check the owner/);
  assert.doesNotMatch(cardOf(html, 'task-share'), /Check the owner/);
  // The drawer says why.
  const drawer = tasksPage(tasksSnapshot(), tasksCtx({ drawer: 'task-bug' }));
  assert.match(drawer, /Found in the notes — owner unsure/);
});

test('task drawer shows the meeting quote with a link to the transcript line', () => {
  const s = tasksSnapshot();
  const html = tasksPage(s, tasksCtx({ drawer: 'task-legal' }));
  const drawer = html.match(/<aside class="ws-task-drawer"[^]*?<\/aside>/)?.[0] || '';
  assert.match(drawer, /role="dialog"/);
  assert.match(drawer, /<textarea class="ws-task-drawer-title"[^>]*data-change="task-title"[^>]*>Send Legal the written legal-hold requirement<\/textarea>/);
  assert.match(drawer, /Parnell CodeMie conversations syncup/);
  assert.match(drawer, /“I’ll send Legal the written requirement\.”/);
  assert.match(drawer, /Sam Okafor ·/);
  assert.match(drawer, /<a class="ws-link" href="#\/meetings\/ev-sync\/transcript" data-action="task-quote" data-id="task-legal">10:55 into the meeting — show in transcript<\/a>/);
  // Status, owner from the meeting's people first, due with quick picks, notes, history.
  assert.match(drawer, /data-action="task-move" data-id="task-legal" data-col="todo" aria-pressed="true"/);
  assert.match(drawer, /<optgroup label="In this meeting"><option value="jordan.lee@example.test">Jordan Lee<\/option>[^]*?<option value="sam.okafor@example.test" selected>Sam Okafor<\/option>[^]*?<option value="taylor.morgan@example.test">Taylor Morgan \(you\)<\/option><\/optgroup><optgroup label="Everyone else">/);
  // A typed date saves when the field is left (blur or Enter), not on every finished segment.
  assert.match(drawer, /data-commit="task-due"[^>]*value="2026-11-15"/);
  assert.doesNotMatch(drawer, /data-change="task-due"/);
  for (const [label, day] of [['Today', '2026-11-18'], ['Tomorrow', '2026-11-19'], ['Friday', '2026-11-20'], ['Next week', '2026-11-23'], ['No date', '']]) {
    assert.match(drawer, new RegExp(`data-action="task-due-pick" data-id="task-legal" data-value="${day}">${label}<`), label);
  }
  assert.match(drawer, /data-change="task-notes"/);
  assert.match(drawer, /Found in the notes \(Meeting notes\)/);
  assert.match(drawer, /update tasks\.json in the meeting folder/);
  // A task added by hand has no meeting section.
  const own = tasksPage(s, tasksCtx({ drawer: 'task-tenant' }));
  assert.doesNotMatch(own, /show in transcript|tasks\.json/);
  assert.match(own, /<option value="" selected>Nobody named<\/option>/);
});

test('list view groups I owe, Owed to me, Nobody named', () => {
  const html = tasksPage(tasksSnapshot(), tasksCtx({ view: 'list' }));
  const groups = [...html.matchAll(/<h2 class="ws-card-title">([^<]+)<span class="ws-tab-count">(\d+)<\/span><\/h2>/g)].map(m => [m[1], Number(m[2])]);
  assert.deepEqual(groups, [['I owe', 4], ['Owed to me', 6], ['Nobody named', 1]]);
  assert.doesNotMatch(html, /data-col="todo"/, 'no board');
  // Rows: done checkbox, title, owner, due, where it came from and a status select.
  assert.match(html, /<input type="checkbox" data-action="task-done" data-id="task-pilot" checked/);
  assert.match(html, /data-action="task-status" data-id="task-legal"/);
  assert.match(html, /To review<\/span>/);
  // Open tasks before done ones within a group.
  const owe = html.match(/I owe[^]*?<\/section>/)[0];
  assert.ok(owe.indexOf('task-demo') < owe.indexOf('commit-3'), 'open first');
  // Nothing matches: an empty state with Clear filters.
  const none = tasksPage(tasksSnapshot(), tasksCtx({ view: 'list', filters: { who: 'all', person: '', meeting: '', due: 'any', q: 'zzz' } }));
  assert.match(none, /No tasks match[^]*?data-action="tasks-clear"/);
});

test('the Archive page lists done tasks by month with Restore and Delete, searched and filtered', () => {
  const s = tasksSnapshot();
  s.records.find(r => r.id === 'task-pilot').data.archivedAt = TASKS_NOW / 1000;
  const html = tasksPage(s, tasksCtx({ archive: true }));
  assert.match(html, /class="ws-tasks ws-tasks-archive"/);
  assert.match(html, /<h1>Archive<\/h1>/);
  assert.match(html, /data-action="tasks-archive-close"/);
  assert.doesNotMatch(html, /data-col="todo"|data-action="tasks-archive"/, 'no board');
  // By the month each was done, the latest first: task-pilot 2 days ago, task-room 30 days ago.
  assert.deepEqual([...html.matchAll(/<section class="ws-card ws-task-archive-group" aria-label="([^"]+)"/g)].map(m => m[1]), ['November 2026', 'October 2026']);
  const row = html.match(/<div class="ws-task-arow" data-archived="task-room"[^]*?<\/div>/)?.[0] || '';
  assert.match(row, /data-action="task-open" data-id="task-room">Book a room for demo day</);
  assert.match(row, /data-action="task-unarchive"[^>]*data-id="task-room"/);
  assert.match(row, /data-action="task-delete"[^>]*data-id="task-room"/);
  assert.match(row, /Archived on its own, 14 days after it was done/);
  assert.match(html, /data-archived="task-pilot"[^]*?Archived by you on/);
  assert.match(html, /ws-tasks-archive-total">2 tasks</);
  assert.match(html, /data-action="tasks-archive-empty"/);
  // A task's drawer opens over it, says it is archived and offers Restore.
  const drawer = tasksPage(s, tasksCtx({ archive: true, drawer: 'task-room' })).match(/<aside class="ws-task-drawer"[^]*?<\/aside>/)?.[0] || '';
  assert.match(drawer, />Archived</);
  assert.match(drawer, /data-action="task-unarchive"[^>]*data-id="task-room"/);
  assert.doesNotMatch(tasksPage(s, tasksCtx({ drawer: 'task-legal' })), /data-action="task-unarchive"/, 'not for a task on the board');
  // Search and person, as on the board.
  const ids = page => [...page.matchAll(/data-archived="([^"]+)"/g)].map(m => m[1]);
  const found = tasksPage(s, tasksCtx({ archive: true, archiveQ: 'room' }));
  assert.deepEqual(ids(found), ['task-room']);
  assert.match(found, /ws-tasks-archive-total">1 of 2</);
  assert.deepEqual(ids(tasksPage(s, tasksCtx({ archive: true, archivePerson: 'priya.n@example.test' }))), ['task-pilot']);
  assert.match(tasksPage(s, tasksCtx({ archive: true, archiveQ: 'zzz' })), /Nothing in the archive matches/);
  // Archived and dismissed tasks are on neither the board nor the list.
  for (const view of ['board', 'list']) assert.doesNotMatch(tasksPage(s, tasksCtx({ view })), /"task-pilot"|"task-room"|task-dashboard/, view);
  // Nothing archived: an empty Archive without Delete everything.
  s.records = s.records.filter(r => !['task-pilot', 'task-room'].includes(r.id));
  const empty = tasksPage(s, tasksCtx({ archive: true }));
  assert.match(empty, /The archive is empty/);
  assert.doesNotMatch(empty, /tasks-archive-empty/);
});

test('Activity and the decisions call the due-today reminder by its name, not a critical alert', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const now = Math.floor(Date.now() / 1000);
  const job = (id, key, state, result) => ({ id, workspaceId: 'personal', connectionId: null, kind: 'notification', key, state, dueAt: now - 60, leaseUntil: null, attempts: 1, policy: null, payload: { title: '2 tasks due today', route: 'tasks' }, result });
  s.jobs.push(job('due-1', 'tasks_due:2026-11-18', 'succeeded', 'OS submission requested'), job('crit-1', 'critical:i1:e1:0', 'succeeded', 'Shown'));
  assert.equal(jobLabel(s.jobs.find(j => j.id === 'due-1')), 'Tasks due today');
  assert.equal(jobLabel(s.jobs.find(j => j.id === 'crit-1')), 'Critical alert');
  assert.equal(jobLabel({ kind: 'reminder', key: 'schedule-1:1795000000' }), 'Reminder');
  const activity = settings(s, ctx({ settingsTab: 'activity' }));
  assert.match(activity, /<strong>Tasks due today<\/strong><span>OS submission requested<\/span>/);
  assert.match(activity, /<strong>Critical alert<\/strong><span>Shown<\/span>/);
  s.jobs.push(job('due-2', 'tasks_due:2026-11-19', 'failed', 'OS notification submission failed.'));
  const decisions = inbox(s, ctx({ lane: 'decisions' }));
  assert.match(decisions, /<strong>Tasks due today<\/strong><p>OS notification submission failed\.<\/p>/);
});

test('Retry is offered only for work that cannot have reached anyone yet', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const now = Math.floor(Date.now() / 1000);
  const job = (id, kind, payload = {}) => ({ id, workspaceId: 'personal', connectionId: null, kind, key: id, state: 'failed', dueAt: now - 60, leaseUntil: null, attempts: 1, policy: null, payload, result: `${id} failed` });
  s.jobs.push(
    job('sync-1', 'sync'),
    job('twin-1', 'twin_reply'),
    job('run-held', 'automation_run'),
    job('run-posted', 'automation_run', { dispatchStartedAt: now - 30 }),
  );
  assert.equal(retryable(s.jobs.find(j => j.id === 'sync-1')), true);
  assert.equal(retryable(s.jobs.find(j => j.id === 'twin-1')), false);
  assert.equal(retryable(s.jobs.find(j => j.id === 'run-held')), true);
  assert.equal(retryable(s.jobs.find(j => j.id === 'run-posted')), false);
  const activity = settings(s, ctx({ settingsTab: 'activity' }));
  const row = id => activity.split('<div class="ws-row">').find(r => r.includes(`${id} failed`)) || '';
  assert.match(row('sync-1'), /data-action="job-retry"/);
  assert.match(row('run-held'), /data-action="job-retry"/);
  assert.doesNotMatch(row('twin-1'), /job-retry/);
  assert.doesNotMatch(row('run-posted'), /job-retry/);
  const decisions = inbox(s, ctx({ lane: 'decisions' }));
  const card = text => decisions.split('class="ws-decision"').find(d => d.includes(text)) || '';
  assert.match(card('twin-1 failed'), /data-tab="activity"/);
  assert.doesNotMatch(card('twin-1 failed'), /job-retry/);
  // A failed job reads in words, never as its code.
  assert.match(card('twin-1 failed'), /<strong>Twin reply<\/strong>/);
  s.jobs.push(job('check-1', 'transcript_check'));
  assert.match(inbox(s, ctx({ lane: 'decisions' })), /<strong>Meeting transcript check<\/strong><p>check-1 failed<\/p>/);
});

test('A reply on its way shows as sending, with nothing to review; a refused one says why', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const action = (id, data) => ({ id, kind: 'action', source: 'action', connectionId: null, workspaceId: 'personal', revision: id, updatedAt: 1, data });
  s.records.push(
    action('a-going', { state: 'dispatching', review: { title: 'Reply to Ann' } }),
    action('a-refused', { state: 'rejected', review: { title: 'Reply to Bob' }, message: 'The Teams participants changed. Review a new reply.' }),
  );
  const decisions = inbox(s, ctx({ lane: 'decisions' }));
  const card = text => decisions.split('class="ws-decision"').find(d => d.includes(text)) || '';
  assert.match(card('Reply to Ann'), /sending[\s\S]*On its way to Microsoft/);
  assert.doesNotMatch(card('Reply to Ann'), /action-detail|Review before it expires/);
  assert.match(card('Reply to Bob'), /The Teams participants changed\. Review a new reply\.[\s\S]*data-action="action-detail"/);
});

// ---------------------------------------------------------------- meetings

const MEET_NOW = Date.UTC(2026, 10, 18, 15, 20);
const meetingsSnapshot = () => withMeetings(buildSnapshot(MEET_NOW, { photo: false, zone: 'UTC' }), MEET_NOW);
const FOLDERS = meetingFolders(MEET_NOW);
/** What the controller has read for a meeting: its transcript and documents, as native answers. */
const reads = (overrides = {}) => id => ({
  transcript: FOLDERS[id] ? { segments: FOLDERS[id].segments } : undefined,
  files: FOLDERS[id] ? { files: FOLDERS[id].files } : undefined,
  docs: Object.fromEntries(Object.entries(FOLDERS[id]?.docs || {}).map(([doc, text]) => [doc, { text }])),
  ...(overrides[id] || {}),
});
const meetingsCtx = (view = {}, extra = {}) => ({ state: { meetings: { ...newMeetingsView(), ...view }, tasks: newTasksView() }, now: MEET_NOW, banners: '', reads: reads(), ...extra });
/** One list row, from its button to the next. */
const rowOf = (html, id) => html.match(new RegExp(`<button type="button" class="ws-mtg-row[^"]*"[^>]*data-id="${id}"[^]*?</button>`))?.[0] || '';
/** The meeting: its header above the meeting's section, its tabs and the tab shown. */
const detailOf = html => html.match(/<div class="ws-mtg-top">[^]*$/)?.[0] || '';
const headOf = html => html.match(/<header class="ws-mtg-head"[^]*?<\/header>/)?.[0] || '';
/** A part of the page without its menus (what is on screen before a menu opens). */
const outsideMenus = html => html.replace(/<details[^]*?<\/details>/g, '');
/** A meetings controller over fakes: `calls` records what it sent and showed. */
function meetingsHarness(s, view = {}, answers = {}) {
  const calls = { mutate: [], toasts: [], modals: [] };
  const state = { route: 'meetings', meetings: { ...newMeetingsView(), ...view }, tasks: newTasksView() };
  const ctl = createMeetingsController({
    state, snap: () => s, store: { query: async () => ({}) },
    mutate: async (op, data) => { calls.mutate.push([op, data]); return answers[op] ?? { queued: true, jobId: `job-${calls.mutate.length}` }; },
    render: async () => {}, route: async () => {}, openModal: o => { calls.modals.push(o); return { querySelector: () => null }; }, confirmModal: o => calls.modals.push(o),
    toast: (message, tone, action) => calls.toasts.push({ message, tone, action }), writeText: async () => {}, downloadText: () => {}, focus: () => {}, now: () => MEET_NOW,
  });
  return { ctl, state, calls };
}
const notesJob = (meetingId, extra = {}) => ({ ...meetingContract().job, id: `job-${meetingId}`, payload: { ...meetingContract().job.payload, meetingId, ...extra } });

test('meetings list: one header row with search, filter and more; no segmented filter, no bulk banner, no footer switch', () => {
  const s = meetingsSnapshot();
  const html = meetings(s, meetingsCtx({ selected: 'mtg-parnell' }));
  const head = html.match(/<header class="ws-mtg-list-head"[^]*?<\/header>/)?.[0] || '';
  assert.match(head, /<h1>Meetings<\/h1>/);
  assert.match(head, /data-action="meeting-search-open"/);
  const filter = head.match(/<details class="ws-menu[^"]*" data-menu="meetings-filter"[^]*?<\/details>/)?.[0] || '';
  for (const label of ['All meetings', 'Needs you', 'With notes', 'Coming up', 'Without a transcript (4)', 'Hidden meetings (0)']) assert.ok(filter.includes(label), label);
  assert.match(filter, /data-action="meeting-filter" data-filter="all"[^>]*aria-checked="true"/);
  assert.match(filter, /data-action="meeting-show-none"/);
  assert.match(filter, /data-action="meeting-show-hidden"/);
  const more = head.match(/<details class="ws-menu[^"]*" data-menu="meetings-more"[^]*?<\/details>/)?.[0] || '';
  for (const [label, action] of [['Fold all days', 'meeting-fold-all'], ['Unfold all days', 'meeting-unfold-all'], ['Import a transcript file…', 'meeting-import'], ['Check Teams for new transcripts', 'meeting-check-all'], ['Meetings settings', 'settings-tab']]) {
    assert.match(more, new RegExp(`data-action="${action}"[^]*?${label}`), label);
  }
  assert.doesNotMatch(html, /ws-mtg-filters|ws-mtg-bulk|ws-mtg-list-foot|ws-segmented-count/);
  assert.doesNotMatch(html, /id="meetings-search"/, 'the search field opens when asked');
  assert.match(meetings(s, meetingsCtx({ searchOpen: true })), /id="meetings-search"/);
  assert.match(meetings(s, meetingsCtx({ q: 'zzz' })), /id="meetings-search"[^>]*value="zzz"/, 'it stays while it has text');
  assert.match(meetings(s, meetingsCtx({ q: 'zzz' })), /Nothing matches “zzz”/);
});

test('meetings list: Needs you card with Make notes…, rows without buttons', () => {
  const s = meetingsSnapshot();
  s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-roadmap').data.title = 'Roadmap <b>review</b>';
  s.records.find(r => r.kind === 'event' && r.id === 'mtg-roadmap').data.title = 'Roadmap <b>review</b>';
  let html = meetings(s, meetingsCtx({ selected: 'mtg-parnell' }));
  const card = html.match(/<section class="ws-mtg-needs"[^]*?<\/section>/)?.[0] || '';
  assert.match(card, /Needs you/);
  const inCard = [...card.matchAll(/class="ws-mtg-row[^"]*"[^>]*data-id="([^"]+)"/g)].map(m => m[1]);
  assert.deepEqual([...inCard].sort(), ['mtg-critique', 'mtg-northwind', 'mtg-release', 'mtg-roadmap', 'mtg-vendor']);
  assert.match(card, /data-action="meeting-make-all"[^>]*>(<span>)?Make notes…/);
  assert.match(card, /data-action="meeting-needs-fold"/);
  // Each row is one button holding no other control.
  for (const id of ['mtg-parnell', ...inCard]) {
    const row = rowOf(html, id);
    assert.ok(row, id);
    assert.equal((row.match(/<button/g) || []).length, 1, `${id} holds no button`);
    assert.equal((row.match(/data-action=/g) || []).length, 1, `${id} holds no other control`);
  }
  // Colour only for what needs the person; a ready meeting says its documents in grey.
  const parnell = rowOf(html, 'mtg-parnell');
  assert.match(parnell, /class="ws-mtg-row ws-mtg-on" role="option" aria-selected="true"/);
  assert.ok(parnell.includes(formatTime(Date.UTC(2026, 10, 16, 13), 'UTC')), parnell);
  assert.match(parnell, /<strong>Parnell CodeMie conversations syncup<\/strong>/);
  assert.doesNotMatch(parnell, /ws-tone-|Notes ready/);
  assert.match(parnell, /2 documents<i>·<\/i><span class="ws-mtg-accent">2 to review<\/span>/);
  for (const [id, tone, label] of [
    ['mtg-roadmap', 'info', 'No notes yet'], ['mtg-vendor', 'error', 'Couldn’t get the transcript'],
    ['mtg-northwind', 'warning', 'Teams blocked access'], ['mtg-critique', 'error', 'Notes failed'],
  ]) assert.match(rowOf(html, id), new RegExp(`<em class="ws-tone-${tone}"><i class="ws-mtg-dot"></i>${label}</em>`), id);
  // In the card each row says its day.
  assert.match(rowOf(html, 'mtg-roadmap'), /Yesterday/);
  assert.match(rowOf(html, 'mtg-roadmap'), /<strong>Roadmap &lt;b&gt;review&lt;\/b&gt;<\/strong>/, 'titles are escaped');
  for (const id of ['mtg-parnell', 'mtg-roadmap', 'mtg-critique']) assert.doesNotMatch(rowOf(html, id), /<svg/, `${id} has no status icon`);
  assert.doesNotMatch(html, /ws-mtg-row-spin/, 'nothing runs: no spinner');
  // Waiting for Teams is no transcript yet: only with Meetings without a transcript.
  assert.equal(rowOf(html, 'mtg-sprint'), '', 'a meeting waiting for Teams stays out of All');
  const withNone = meetings(s, meetingsCtx({ selected: 'mtg-parnell', showNone: true }));
  assert.match(rowOf(withNone, 'mtg-sprint'), /Waiting for Teams/);
  // A run: the row shows its step in purple and the one spinner; Make notes… stays for the rest.
  s.jobs.push(notesJob('mtg-roadmap'));
  html = meetings(s, meetingsCtx({ selected: 'mtg-parnell' }));
  assert.match(rowOf(html, 'mtg-roadmap'), /<em class="ws-tone-purple">Writing notes with Meeting notes…<\/em>/);
  assert.match(rowOf(html, 'mtg-roadmap'), /<span class="ws-spinner ws-mtg-row-spin" role="status" aria-label="In progress"><\/span>/);
  assert.equal((html.match(/ws-mtg-row-spin/g) || []).length, 1);
  assert.match(html, /data-action="meeting-make-all"[^>]*>(<span>)?Make notes…/);
  // Today's meetings still to come: their own group on top of the days, greyed.
  assert.match(html, /aria-label="Coming up, [^"]*" data-day="coming"><div class="ws-mtg-day"><button type="button" class="ws-mtg-fold" data-action="meeting-day-fold" data-day="coming"[^>]*>[^]*?<strong>Coming up<\/strong><span>Today<\/span>/);
  assert.ok(html.indexOf('data-day="coming"') < html.indexOf('data-day="2026-'), 'Coming up comes before the days');
  assert.match(rowOf(html, 'ev-next'), /class="ws-mtg-row ws-mtg-future/);
});

test('meetings list: a folded day shows its count and a dot for what needs you', () => {
  const s = meetingsSnapshot();
  const html = meetings(s, meetingsCtx({ selected: 'mtg-roadmap', folded: { '2026-11-16': true } }));
  const day = html.match(/<div class="ws-mtg-group"[^>]*data-day="2026-11-16"[^]*?<\/div>\s*<\/div>/)?.[0] || '';
  assert.match(day, /data-action="meeting-day-fold" data-day="2026-11-16" aria-expanded="false"/);
  assert.equal(rowOf(html, 'mtg-parnell'), '', 'a folded day shows no rows');
  assert.match(day, /1 meeting/);
  assert.match(day, /class="ws-mtg-day-dot"[^>]*>● 1</, 'the Parnell sync has tasks to review');
  const open = meetings(s, meetingsCtx({ selected: 'mtg-roadmap' }));
  assert.match(open, /data-action="meeting-day-fold" data-day="2026-11-16" aria-expanded="true"/);
  assert.doesNotMatch(open, /ws-mtg-day-dot/);
  // The folded card keeps its header and count.
  const folded = meetings(s, meetingsCtx({ selected: 'mtg-parnell', needsFolded: true }));
  const card = folded.match(/<section class="ws-mtg-needs"[^]*?<\/section>/)?.[0] || '';
  assert.match(card, /aria-expanded="false"/);
  assert.equal(rowOf(card, 'mtg-roadmap'), '');
  assert.match(card, />5</);
});

test('meetings list: hidden meetings leave the list and come back greyed', () => {
  const s = meetingsSnapshot();
  s.records.find(r => r.kind === 'event' && r.id === 'mtg-parnell').data.seriesId = 'series-parnell';
  const hidden = { ids: ['mtg-critique'], series: ['series-parnell'] };
  let html = meetings(s, meetingsCtx({ selected: 'mtg-roadmap', hidden }));
  assert.equal(rowOf(html, 'mtg-critique'), '');
  assert.equal(rowOf(html, 'mtg-parnell'), '', 'hidden by its series');
  assert.match(html, /data-action="meeting-show-hidden"[^>]*>[^]*?2 hidden meetings · <u>Show<\/u>/);
  assert.match(html, /Hidden meetings \(2\)/);
  html = meetings(s, meetingsCtx({ selected: 'mtg-roadmap', hidden, showHidden: true }));
  assert.match(rowOf(html, 'mtg-critique'), /class="ws-mtg-row ws-mtg-hid/);
  assert.match(rowOf(html, 'mtg-critique'), /Hidden/);
  assert.match(html, /Showing 2 hidden meetings · <u>Hide them<\/u>/);
  assert.doesNotMatch(html.match(/<section class="ws-mtg-needs"[^]*?<\/section>/)?.[0] || '', /mtg-critique/, 'never back in Needs you');
  // The row's right-click menu.
  html = meetings(s, meetingsCtx({ selected: 'mtg-roadmap', rowMenu: { id: 'mtg-roadmap', x: 40, y: 120 } }));
  const menu = html.match(/<div class="ws-menu-panel ws-mtg-rowmenu"[^]*?<\/div>/)?.[0] || '';
  assert.match(menu, /style="left:40px;top:120px"/);
  assert.match(menu, /data-action="meeting-select" data-id="mtg-roadmap"[^]*?Open/);
  assert.match(menu, /data-action="meeting-hide" data-id="mtg-roadmap"[^]*?Hide from the list/);
  assert.doesNotMatch(menu, /meeting-hide-series/, 'not a recurring meeting');
  assert.match(menu, /data-action="meeting-calendar" data-id="mtg-roadmap"[^]*?Show in calendar/);
  s.records.find(r => r.kind === 'event' && r.id === 'mtg-roadmap').data.seriesId = 'series-roadmap';
  html = meetings(s, meetingsCtx({ selected: 'mtg-roadmap', rowMenu: { id: 'mtg-roadmap', x: 40, y: 120 } }));
  assert.match(html, /data-action="meeting-hide-series" data-id="mtg-roadmap"[^>]*>[^]*?Hide every “Roadmap review”/);
  html = meetings(s, meetingsCtx({ selected: 'mtg-roadmap', hidden, showHidden: true, rowMenu: { id: 'mtg-parnell', x: 0, y: 0 } }));
  assert.match(html, /data-action="meeting-unhide" data-id="mtg-parnell"[^>]*>[^]*?Show every “Parnell CodeMie conversations syncup” again/);
});

test('sidebar count and Today card leave hidden meetings out', () => {
  const s = meetingsSnapshot();
  const hidden = { ids: ['mtg-critique'], series: [] };
  const count = html => html.match(/title="Transcripts waiting for you">(\d+)</)?.[1];
  assert.equal(count(renderShell({ snapshot: s, route: 'meetings', resolvedDark: false, now: MEET_NOW })), '5');
  assert.equal(count(renderShell({ snapshot: s, route: 'meetings', resolvedDark: false, now: MEET_NOW, meetingsHidden: hidden })), '4');
  const ctx = { auth: {}, hidden: new Set(), banners: '', state: {}, now: MEET_NOW };
  assert.match(today(s, ctx), /data-action="meeting-open" data-id="mtg-critique"/);
  assert.doesNotMatch(today(s, { ...ctx, meetingsHidden: hidden }), /data-action="meeting-open" data-id="mtg-critique"/);
});

test('meeting detail: the title once, one meta line with faces, no strip, four tabs', () => {
  const s = meetingsSnapshot();
  const html = meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'notes' }));
  const detail = detailOf(html);
  const head = headOf(detail);
  assert.match(head, /<h2>Parnell CodeMie conversations syncup<\/h2>/);
  assert.equal((head.match(/Parnell CodeMie conversations syncup/g) || []).length, 1, 'the title once');
  const when = `${formatDate(Date.UTC(2026, 10, 16, 12), 'UTC', { weekday: 'short', month: 'short', day: 'numeric' })} · ${formatTime(Date.UTC(2026, 10, 16, 13), 'UTC')}–${formatTime(Date.UTC(2026, 10, 16, 14), 'UTC')} · Teams`;
  assert.ok(head.includes(when), `${when} in ${head}`);
  // People as faces: the stack says how many; its popover lists them with who they are.
  const stack = head.match(/<details class="ws-menu[^"]*ws-mtg-stack[^"]*"[^]*?<\/details>/)?.[0] || '';
  assert.match(stack, /<summary[^>]*>[^]*?6 people[^]*?<\/summary>/);
  assert.equal((stack.match(/<summary[^]*?<\/summary>/)[0].match(/class="ws-avatar/g) || []).length, 4, 'four faces');
  assert.match(stack, /<strong>Jeroen de Vries<\/strong><small>organizer · Parnell<\/small>/);
  assert.match(stack, /<strong>Taylor Morgan<\/strong><small>you<\/small>/);
  assert.match(stack, /<strong>Anouk Bakker<\/strong><small>Parnell<\/small>/);
  assert.match(stack, /class="ws-mtg-person ws-mtg-quiet"[^>]*>[^]*?Jordan Lee[^]*?didn’t speak/);
  assert.doesNotMatch(stack, /class="ws-mtg-person ws-mtg-quiet"[^>]*>[^]*?Priya Natarajan<\/strong>/);
  assert.match(stack, /% talking/);
  // No chip row, no strip, no People tab.
  assert.doesNotMatch(detail, /ws-mtg-pchip|ws-mtg-strip|data-tab="(mtg-)?people"/);
  // Four tabs in the meeting's section; a count only where tasks wait for review.
  const tabs = [...detail.matchAll(/data-action="dock-tab" data-page="meetings" data-tab="mtg-([a-z]+)" aria-selected="(true|false)"[^>]*>[^]*?<span>([A-Za-z]+)<\/span>(?:<span class="ws-tab-count">(\d+)<\/span>)?<\/button>/g)].map(m => [m[1], m[2], m[3], m[4] || '']);
  assert.deepEqual(tabs, [['notes', 'true', 'Notes', ''], ['transcript', 'false', 'Transcript', ''], ['tasks', 'false', 'Tasks', '2'], ['files', 'false', 'Files', '']]);
  // The header asks only for what waits: Review 2 tasks; no Another summary, no Make notes.
  const buttons = outsideMenus(head);
  assert.match(buttons, /data-action="meeting-tab"[^>]*data-tab="tasks"[^>]*>[^]*?Review 2 tasks/);
  assert.doesNotMatch(buttons, /Another summary|meeting-make-notes/);
  assert.match(detail, /<article class="ws-md">[^]*?<h3>TL;DR<\/h3>/);
  assert.match(detail, /data-action="meeting-goto-line" data-t="00:01"/);
  // Transcript: speaker filter, a line with its task, the unnamed guest to match, glossary underline.
  const transcript = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'transcript' }, { glossary: { pairs: [['code me', 'CodeMie']] } })));
  assert.match(transcript, /1 speaker without a name/);
  assert.match(transcript, /<select class="ws-select" data-action="meeting-speaker" data-id="mtg-parnell" data-voice="@1" data-name="Speaker 1"/);
  assert.match(transcript, /<mark class="ws-mtg-fix" title="Written as “CodeMie” in notes \(your glossary\)">Code me<\/mark>/);
  assert.match(transcript, /data-action="task-open-today" data-id="task-endpoint"[^>]*>[^]*?Task for You: Add the by-id endpoint/);
  assert.match(transcript, /id="meeting-line-3"/);
  // An old link to the People tab opens Notes.
  assert.match(detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'people' }))), /data-tab="mtg-notes" aria-selected="true"/);
});

test('A transcript with many speakers keeps one row: the four who talked most, the rest behind +N', () => {
  const s = meetingsSnapshot();
  // Nine people; person i says (i + 1) × 10 characters, so p8 talked most.
  const segments = Array.from({ length: 9 }, (_, i) => ({ address: `p${i}@example.test`, name: `Person${i} Test`, voice: `Person${i} Test`, speaker: 'remote', start: i * 10, end: i * 10 + 8, text: 'x'.repeat((i + 1) * 10) }));
  const view = (extra = {}) => detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'transcript', ...extra }, { reads: reads({ 'mtg-parnell': { transcript: { segments } } }) })));
  const speakers = html => html.match(/<div class="ws-mtg-speakers"[^]*?<\/details><\/div>/)?.[0] || '';
  const rowKeys = html => [...speakers(html).replace(/<details[^]*$/, '').matchAll(/data-action="meeting-speaker-filter" data-key="([^"]*)"/g)].map(m => m[1]);
  const listKeys = html => [...(speakers(html).match(/<div class="ws-menu-panel ws-mtg-spk-pop">[^]*$/)?.[0] || '').matchAll(/data-key="([^"]*)"/g)].map(m => m[1]);
  const key = i => `a:p${i}@example.test`;
  const all = view();
  assert.deepEqual(rowKeys(all), ['', key(8), key(7), key(6), key(5)]);
  // The other five sit behind one chip with their faces; its list goes biggest talker first, full names.
  assert.match(speakers(all), /<details class="ws-menu ws-mtg-spk-more" data-menu="speakers-mtg-parnell"><summary class="ws-mtg-spk" aria-label="5 more speakers" title="5 more speakers"><span class="ws-mtg-faces">(?:<span class="ws-avatar[^]*?){3}<\/span><span>\+5<\/span><\/summary>/);
  assert.deepEqual(listKeys(all), [key(4), key(3), key(2), key(1), key(0)]);
  assert.match(speakers(all), /data-key="a:p4@example.test"[^>]*>[^]*?<span>Person4 Test<\/span>[^]*?<small>11%<\/small>/);
  // A speaker picked from the list joins the row, marked; the list keeps the others.
  const picked = view({ speaker: key(1) });
  assert.deepEqual(rowKeys(picked), ['', key(8), key(7), key(6), key(5), key(1)]);
  assert.match(speakers(picked), /class="ws-mtg-spk ws-mtg-on" data-action="meeting-speaker-filter" data-key="a:p1@example.test"/);
  assert.deepEqual(listKeys(picked), [key(4), key(3), key(2), key(0)]);
  // Five speakers or fewer: all in the row, no +1 chip.
  const few = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'transcript' }, { reads: reads({ 'mtg-parnell': { transcript: { segments: segments.slice(4) } } }) })));
  assert.doesNotMatch(few, /ws-mtg-spk-more/);
  assert.equal((few.match(/data-action="meeting-speaker-filter"/g) || []).length, 6);
});

test('an upcoming, blocked, pending or untranscribed meeting shows its explainer instead of its tabs', () => {
  const s = meetingsSnapshot();
  for (const [id, text, action] of [
    ['mtg-sprint', 'Teams is still preparing the transcript', 'meeting-check'],
    ['mtg-northwind', 'doesn’t share this transcript with you', 'meeting-import'],
    ['mtg-planning', 'Nobody transcribed this meeting', 'meeting-import'],
    ['ev-next', 'After this meeting', null],
  ]) {
    const d = detailOf(meetings(s, meetingsCtx({ selected: id, showNone: true })));
    assert.match(d, /class="ws-mtg-panel-alone"/, id);
    assert.match(d, new RegExp(text), id);
    if (action) assert.match(d, new RegExp(`data-action="${action}"`), id);
  }
});

test('a Teams meeting on now by the calendar says so and offers Check now, as it may have ended early', () => {
  const s = meetingsSnapshot();
  const next = s.records.find(r => r.kind === 'event' && r.id === 'ev-next');
  next.data = { ...next.data, start: new Date(MEET_NOW - 10 * 60_000).toISOString(), end: new Date(MEET_NOW + 20 * 60_000).toISOString() };
  const m = meetingItems(s, MEET_NOW).find(x => x.id === 'ev-next');
  assert.equal(m.state, 'upcoming');
  assert.equal(m.live, true);
  const html = meetings(s, meetingsCtx({ selected: 'ev-next' }));
  // Its row is in the Now group on top of the list: "● Now · ends in 20 min · 15:10–15:40", not greyed.
  const row = rowOf(html, 'ev-next');
  assert.match(row, /class="ws-mtg-row ws-mtg-on ws-mtg-now"/);
  assert.match(row, /<span class="ws-mtg-now-tag"><span class="ws-mtg-now-dot" aria-hidden="true"><\/span>Now<\/span><i>·<\/i><span>ends in 20 min<\/span><i>·<\/i><span class="ws-mtg-row-time">03:10 PM–03:40 PM<\/span>/);
  assert.match(row, /<span class="ws-mtg-now-bar" aria-hidden="true"><span style="width:33%"><\/span><\/span>/, 'a third of it has gone');
  const group = html.match(/<section class="ws-mtg-now-group" role="group" aria-label="On now">[^]*?<\/section>/)?.[0] || '';
  assert.ok(group.includes('data-id="ev-next"') && group.includes('data-id="ev-current"'), 'both meetings on now');
  assert.ok(html.indexOf('ws-mtg-now-group') < html.indexOf('class="ws-mtg-needs"'), 'above Needs you');
  assert.doesNotMatch(html.match(/data-day="coming"[^]*?<\/div>\s*<\/div>/)?.[0] || '', /data-id="ev-(next|current)"/, 'not again in Coming up');
  const d = detailOf(html);
  assert.match(d, /This meeting is still going[^]*?looks every 5 minutes, so it finds one that ends early too/);
  assert.match(d, /data-action="meeting-check" data-id="ev-next"|data-id="ev-next"[^>]*data-action="meeting-check"/);
  // The header: Today's "Now · ends in 20 min" chip and Join.
  assert.match(d, /<span class="ws-live-chip" role="status"><svg[^]*?<\/svg><span>Now · ends in 20 min<\/span><\/span>/);
  assert.match(d, /data-action="join"[^>]*data-id="ev-next"|data-id="ev-next"[^>]*data-action="join"/);
  // Its last five minutes are amber, row and chip.
  const ending = meetings(s, meetingsCtx({ selected: 'ev-next' }, { now: MEET_NOW + 16 * 60_000 }));
  assert.match(rowOf(ending, 'ev-next'), /class="ws-mtg-row ws-mtg-on ws-mtg-now ws-ending"/);
  assert.match(detailOf(ending), /<span class="ws-live-chip ws-ending" role="status">/);
  // One still to come is neither.
  const later = meetingItems(meetingsSnapshot(), MEET_NOW).find(x => x.id === 'ev-next');
  assert.equal(later.live, false);
  const laterHtml = meetings(meetingsSnapshot(), meetingsCtx({ selected: 'ev-next' }));
  assert.doesNotMatch(detailOf(laterHtml), /meeting-check|On now|ws-live-chip|data-action="join"/);
  assert.match(rowOf(laterHtml, 'ev-next'), /class="ws-mtg-row ws-mtg-on ws-mtg-future"/, 'still greyed in Coming up');
});

test("the meeting's ⋯ menu offers Hide from the list, and a hidden meeting says so", () => {
  const s = meetingsSnapshot();
  let d = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell' })));
  assert.match(d, /data-action="meeting-hide" data-id="mtg-parnell"/);
  assert.doesNotMatch(d, /Hidden from the list/);
  d = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', hidden: { ids: ['mtg-parnell'], series: [] } })));
  assert.match(headOf(d), /Hidden from the list[^]*?data-action="meeting-unhide" data-id="mtg-parnell"[^>]*>Show again/);
});

test('make notes for all queues one meeting_notes per to-do meeting with its own template', async () => {
  const s = meetingsSnapshot();
  s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-release').data.template = 'short-summary';
  s.jobs.push(notesJob('mtg-vendor', { notesKey: 'mtg-vendor:meeting-notes' }));
  const { ctl, calls } = meetingsHarness(s);
  await ctl.handle('meeting-make-all', { dataset: {}, closest: () => null });
  // The picker opens with every transcript without notes ticked: Make notes as it shows.
  const picker = calls.modals.at(-1);
  const f = new FormData();
  for (const [, id] of picker.body.matchAll(/name="pick" value="([^"]+)" checked/g)) f.append('pick', id);
  await picker.onSubmit(f);
  const queued = calls.mutate.filter(([op]) => op === 'meeting_notes').map(([, d]) => [d.meetingId, d.templateId]).sort();
  assert.deepEqual(queued, [['mtg-release', 'short-summary'], ['mtg-roadmap', 'meeting-notes']], 'a running one is left alone');
  assert.ok(calls.mutate.every(([, d]) => d.findTasks === true && d.wishes === '' && d.batch === true), 'marked as a batch: a draft asked for meanwhile goes first');
  assert.match(calls.toasts.at(-1).message, /Making notes for 2 meetings/);
});

test('the meeting asks only where something waits: Review in the header, the rest in its tab or card', () => {
  const s = meetingsSnapshot();
  const detail = id => detailOf(meetings(s, meetingsCtx({ selected: id, showNone: true })));
  for (const id of ['mtg-parnell', 'mtg-roadmap', 'mtg-sprint', 'mtg-critique', 'mtg-northwind', 'mtg-vendor', 'mtg-release']) {
    assert.doesNotMatch(outsideMenus(headOf(detail(id))), /data-action="meeting-(make-notes|retry|import|check|download)"/, `${id}: no step in the header`);
  }
  assert.match(detail('mtg-roadmap'), /data-form="meeting-notes" data-id="mtg-roadmap"/, 'Make notes: the Notes tab form');
  assert.match(detail('mtg-sprint'), /data-action="meeting-check"/, 'Check now: the waiting card');
  assert.match(detail('mtg-critique'), /data-action="meeting-retry"/, 'Try again: the failed run banner');
  assert.match(detail('mtg-northwind'), /data-action="meeting-import"/, 'Import: the blocked card');
  assert.match(detail('mtg-vendor'), /ws-mtg-run-failed[^]*?data-action="meeting-download"/, 'Try again: the failed save banner');
  assert.doesNotMatch(outsideMenus(headOf(detail('mtg-roadmap'))), /Review/);
  // Every task reviewed: no Review button.
  for (const t of s.records.filter(r => r.kind === 'commitment' && r.data.meetingId === 'mtg-parnell')) t.data.status = 'todo';
  assert.doesNotMatch(headOf(detail('mtg-parnell')), /Review \d task/);
  // A run: one slim line under the header with its progress and Cancel.
  s.jobs.push(notesJob('mtg-roadmap', { step: 'Finding tasks' }));
  const run = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap' })));
  const line = run.match(/<div class="ws-mtg-runline"[^]*?<\/div>/)?.[0] || '';
  assert.match(line, /aria-live="polite"/);
  assert.match(line, /<strong>Making Meeting notes<\/strong><small>Finding tasks… · step 2 of 3<\/small>/);
  assert.match(line, /<span class="ws-runbar" role="progressbar"[^>]*aria-valuenow="50"/);
  assert.match(line, /data-action="meeting-cancel" data-id="job-mtg-roadmap"/);
  assert.equal((run.match(/role="progressbar"/g) || []).length, 1);
});

test('no Download button: available reads "Saving the transcript", a failed save shows Try again, Make notes works from available', async () => {
  const s = meetingsSnapshot();
  const release = meetings(s, meetingsCtx({ selected: 'mtg-release' }));
  assert.doesNotMatch(release, />Download</);
  assert.match(detailOf(release), /Connect gets the transcript from Teams first, then writes the notes\./);
  assert.match(detailOf(release), /data-action="meeting-make-notes" data-id="mtg-release"/);
  const vendor = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-vendor', tab: 'transcript' })));
  assert.match(vendor, /Couldn’t get the transcript from Teams[^]*?Teams didn’t answer in time\.[^]*?data-action="meeting-download"/);
  // Make notes from a transcript still in Teams: the dialog says it saves it first.
  const { ctl, calls } = meetingsHarness(s);
  await ctl.handle('meeting-make-notes', { dataset: { id: 'mtg-release' }, closest: () => null });
  assert.match(calls.modals.at(-1).body, /Connect gets the transcript from Teams first, then writes the notes\./);
  const f = new FormData();
  f.append('template', 'meeting-notes');
  f.append('findTasks', 'on');
  await calls.modals.at(-1).onSubmit(f);
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', { meetingId: 'mtg-release', templateId: 'meeting-notes', wishes: '', findTasks: true, remember: false }]);
  // Download again lives in the ⋯ menu of a saved transcript only.
  assert.match(detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap' }))), /data-action="meeting-download" data-id="mtg-roadmap"[^>]*>[^]*?<span>Download again from Teams<\/span>/);
});

const meetingData = (s, id) => s.records.find(r => r.kind === 'meeting' && r.id === id).data;

test('the Notes tab’s Make notes form renders what the view state keeps, so a refresh never resets it', () => {
  const s = meetingsSnapshot();
  const notes = view => detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap', tab: 'notes', ...view })));
  const radio = (html, id) => html.match(new RegExp(`<input type="radio" name="template" value="${id}"[^>]*>`))?.[0] || '';
  // Nothing chosen yet: the meeting's template, tasks on, nothing typed; fields say which meeting.
  let html = notes({});
  assert.match(radio(html, 'meeting-notes'), / checked/);
  assert.match(html, /<textarea[^>]*name="wishes"[^>]*data-make="mtg-roadmap"[^>]*><\/textarea>/);
  // Chosen and typed: rendered back as they were.
  html = notes({ makeForm: { 'mtg-roadmap': { templateId: 'short-summary', wishes: 'Only <the> decisions', findTasks: false, remember: true } } });
  assert.doesNotMatch(radio(html, 'meeting-notes'), / checked/);
  assert.match(radio(html, 'short-summary'), / checked/);
  assert.match(html, /name="wishes"[^>]*>Only &lt;the&gt; decisions<\/textarea>/);
  assert.match(html, /<input type="checkbox" name="findTasks"(?![^>]* checked)[^>]*>/);
  assert.match(html, /<input type="checkbox" name="remember"[^>]* checked/);
  // The dialog keeps its own fields (a dialog blocks renders).
  assert.doesNotMatch(makeNotesBody(s, meetingItems(s, MEET_NOW).find(m => m.id === 'mtg-roadmap'), { now: MEET_NOW }), /data-make=/);
});

test('save and notes errors show apart: a failed Download again on saved notes, the notes banner only for a notes run', () => {
  const s = meetingsSnapshot();
  // Ready, and Download again failed: a save banner whose Try again downloads; no notes banner.
  meetingData(s, 'mtg-parnell').saveError = { code: 'provider', message: 'Teams didn’t answer in time.' };
  const parnell = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell' })));
  assert.match(parnell, /Download again didn’t work[^]*?Teams didn’t answer in time\.[^]*?Your transcript and notes are as they were\.[^]*?data-action="meeting-download" data-id="mtg-parnell"/);
  assert.doesNotMatch(parnell, /notes run didn’t finish|notes weren’t written|data-action="meeting-retry"/);
  // Downloaded, the same: visible on the meeting.
  meetingData(s, 'mtg-roadmap').saveError = { code: 'provider', message: 'Teams didn’t answer in time.' };
  assert.match(detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap' }))), /Download again didn’t work[^]*?data-action="meeting-download" data-id="mtg-roadmap"/);
  // A failed notes run: the notes banner, whose Try again makes the notes again.
  const critique = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-critique' })));
  assert.match(critique, /The notes weren’t written[^]*?data-action="meeting-retry" data-id="mtg-critique"/);
  assert.doesNotMatch(critique, /data-action="setup-tools"/);
  // A CodeMie CLI the server no longer takes: its own words, and Update CodeMie beside Try again.
  meetingData(s, 'mtg-critique').notesError = { code: 'codemie_outdated', message: 'This CodeMie CLI is too old for CodeMie. Update CodeMie in Settings › CodeMie, then try again.' };
  const outdated = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-critique' })));
  assert.match(outdated, /The notes weren’t written[^]*?This CodeMie CLI is too old for CodeMie\.[^]*?data-action="setup-tools"[^>]*>[^]*?Update CodeMie[^]*?data-action="meeting-retry"/);
  assert.doesNotMatch(critique, /Download again didn’t work|Couldn’t get the transcript/);
  // An older record with one lastError reads as before: on a found transcript, the save's.
  const vendor = meetingData(s, 'mtg-vendor');
  delete vendor.saveError;
  delete vendor.notesError;
  vendor.lastError = { code: 'provider', message: 'An older failure.' };
  assert.match(detailOf(meetings(s, meetingsCtx({ selected: 'mtg-vendor' }))), /Couldn’t get the transcript from Teams[^]*?An older failure\./);
});

test('a save that needs a Microsoft sign-in offers Sign in again, then Try again once signed in; an unwritable folder leads to Settings', () => {
  const s = meetingsSnapshot();
  const vendor = meetingData(s, 'mtg-vendor');
  vendor.saveError = { code: 'needs_login', message: 'Microsoft authorization expired.' };
  s.connection.status = 'needs_login';
  let html = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-vendor' })));
  assert.match(html, /ws-mtg-paused[^]*?data-action="graph-connect"[^>]*>[^]*?Sign in again/, 'the waiting banner signs in again');
  // Signed in again: no Sign in again anywhere; Try again saves it, and the round will too.
  s.connection.status = 'connected';
  html = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-vendor' })));
  assert.doesNotMatch(html, /Sign in again|graph-connect/);
  assert.match(html, /ws-mtg-run-failed[^]*?data-action="meeting-download"[^>]*data-id="mtg-vendor"[^>]*>[^]*?Try again/);
  assert.match(html, /You’re signed in again: Connect tries again by itself in a few minutes\./);
  // A meetings folder Connect can't write to: the button goes where the text says.
  vendor.saveError = { code: 'folder_unwritable', message: 'Connect can’t write to /Volumes/Gone/Meetings. Choose the folder again in Settings › Meetings.' };
  html = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-vendor' })));
  assert.match(html, /ws-mtg-run-failed[^]*?data-action="settings-tab"[^>]*data-tab="meetings-transcripts"[^>]*>[^]*?Open Settings › Meetings/);
  assert.doesNotMatch(html, /data-action="meeting-download"/);
  // Stopped by the person: said so, and only they start it again.
  vendor.saveError = { code: 'cancelled', message: 'You stopped saving the transcript, so Connect won’t try again by itself.' };
  html = meetings(s, meetingsCtx({ selected: 'mtg-vendor' }));
  assert.match(rowOf(html, 'mtg-vendor'), /<small><span>Saving stopped<\/span><i>·<\/i><span class="ws-mtg-row-time">/, 'a save the person stopped is grey, first in the card');
  assert.match(detailOf(html), /Saving the transcript stopped[^]*?data-action="meeting-download"[^>]*>[^]*?Try again/);
});

test('notes asked for during a failed save are promised after the transcript; without a request nothing is promised', () => {
  const s = meetingsSnapshot();
  assert.doesNotMatch(detailOf(meetings(s, meetingsCtx({ selected: 'mtg-vendor' }))), /is made as soon as it’s saved/);
  meetingData(s, 'mtg-vendor').pendingNotes = { templateId: 'short-summary', wishes: 'Only decisions', findTasks: true, workspaceId: 'personal', jobId: 'job-1' };
  assert.match(detailOf(meetings(s, meetingsCtx({ selected: 'mtg-vendor' }))), /Short summary is made as soon as it’s saved\./);
});

test('stored available and pending meetings show as waiting, with why, while transcripts are off', () => {
  const s = meetingsSnapshot();
  s.connection.enabled = s.connection.enabled.filter(c => c !== 'transcripts');
  const html = meetings(s, meetingsCtx({ selected: 'mtg-release', showNone: true }));
  for (const id of ['mtg-release', 'mtg-sprint']) assert.match(rowOf(html, id), /<em class="ws-tone-warning"><i class="ws-mtg-dot"><\/i>Waiting: transcripts are off<\/em>/, id);
  const detail = detailOf(html);
  assert.doesNotMatch(detail, /ws-spin|ws-mtg-runline/);
  assert.match(detail, /Reading Teams transcripts is off[^]*?data-action="meeting-transcripts-on"/);
  // Make notes… stays for the saved transcript left; the waiting ones can't be saved now, so the
  // picker leaves them out (pickerGroups, tested in meetings-model.test.mjs).
  assert.match(html, /data-action="meeting-make-all"/);
});

test('a meeting waiting for Teams offers "Make notes as soon as it arrives", which sends meeting_set {auto:true}', async () => {
  const s = meetingsSnapshot();
  const html = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-sprint' })));
  assert.match(html, /Teams is still preparing the transcript/);
  assert.match(html, /<input type="checkbox" role="switch" data-action="meeting-auto" data-id="mtg-sprint"><span class="ws-switch-track"[^]*?Make notes as soon as it arrives/);
  const { ctl, calls } = meetingsHarness(s);
  await ctl.handle('meeting-auto', { dataset: { id: 'mtg-sprint' }, checked: true, closest: () => null });
  assert.deepEqual(calls.mutate.at(-1), ['meeting_set', { meetingId: 'mtg-sprint', auto: true }]);
  assert.match(calls.toasts.at(-1).message, /as soon as Teams has the transcript/);
  // Once on, the switch is on and the row says so.
  s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-sprint').data.auto = true;
  const after = meetings(s, meetingsCtx({ selected: 'mtg-sprint', showNone: true }));
  assert.match(after, /role="switch" checked data-action="meeting-auto" data-id="mtg-sprint"/);
  assert.match(rowOf(after, 'mtg-sprint'), /notes when it arrives/);
});

test('files tab offers download again when the folder is missing', () => {
  const s = meetingsSnapshot();
  const ok = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap', tab: 'files' })));
  assert.match(ok, /<strong>transcript\.md<\/strong>/);
  assert.match(ok, /data-action="meeting-file-preview" data-id="mtg-roadmap" data-file="segments\.json"/);
  assert.match(ok, /data-action="meeting-file-save"[^>]*data-id="mtg-roadmap" data-file="segments\.json"/);
  const missing = { files: { error: { code: 'folder_missing', message: 'The meeting folder is gone.' } } };
  const gone = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap', tab: 'files' }, { reads: reads({ 'mtg-roadmap': missing }) })));
  assert.match(gone, /The meeting folder is gone/);
  assert.match(gone, /data-action="meeting-download" data-id="mtg-roadmap"[^>]*>[^]*?<span>Download again<\/span>/);
  // An imported transcript can't come from Teams again: import it again instead.
  s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-roadmap').data.imported = 'roadmap.vtt';
  const imported = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap', tab: 'files' }, { reads: reads({ 'mtg-roadmap': missing }) })));
  assert.match(imported, /data-action="meeting-import" data-id="mtg-roadmap"/);
});

test('calendar badge appears on online meetings only and the event card offers Show in Meetings', () => {
  const s = meetingsSnapshot();
  const state = { calendarMode: 'week', calendarDate: new Date(MEET_NOW), meetings: newMeetingsView() };
  const html = calendar(s, { state, auth: {}, hidden: new Set(), banners: '', now: MEET_NOW });
  const block = id => html.match(new RegExp(`<button type="button" class="ws-ev[^"]*" data-action="event" data-id="${id}"[^]*?</button>`))?.[0] || '';
  assert.match(block('mtg-parnell'), /<span class="ws-tb ws-tb-ready" title="Notes ready · Meeting notes">/);
  assert.match(block('mtg-roadmap'), /ws-tb ws-tb-process/);
  assert.match(block('mtg-sprint'), /ws-tb ws-tb-busy/);
  assert.match(block('mtg-critique'), /ws-tb ws-tb-attention/);
  assert.match(block('ev-week-1'), /ws-tb ws-tb-auto/);
  assert.doesNotMatch(block('mtg-lunch'), /ws-tb/, 'in person: no badge');
  assert.doesNotMatch(block('ev-next'), /ws-tb/, 'upcoming without automatic notes: no badge');
  // The side panel: the switch and the legend with this view's counts.
  assert.match(html, /data-action="calendar-transcripts"[^>]*>[^]*?Only meetings with transcripts/);
  assert.match(html, /<span class="ws-tb ws-tb-attention">[^]*?<span>Needs you<\/span><small>2<\/small>/);
  // The event card: Transcript & notes with the next step; the footer opens the meeting.
  const roadmap = s.records.find(r => r.kind === 'event' && r.id === 'mtg-roadmap');
  const card = eventDetails(s, roadmap);
  assert.match(card, /<section class="ws-mtg-ev">[^]*?<strong>Transcript &amp; notes<\/strong>[^]*?No notes yet/);
  assert.match(card, /data-action="meeting-make-notes" data-id="mtg-roadmap"/);
  assert.match(eventActions(s, roadmap), /data-action="meeting-open" data-id="mtg-roadmap"[^>]*><span>Show in Meetings<\/span>/);
  const lunch = s.records.find(r => r.kind === 'event' && r.id === 'mtg-lunch');
  assert.match(eventDetails(s, lunch), /In-person meeting — Teams won’t have a transcript/);
  assert.doesNotMatch(eventActions(s, lunch), /Show in Meetings/);
  // Only meetings with transcripts: the others are dimmed in the week.
  const only = calendar(s, { state: { ...state, calendarTranscripts: true }, auth: {}, hidden: new Set(), banners: '' });
  assert.match(only, /class="ws-ev[^"]*ws-mtg-dim[^"]*" data-action="event" data-id="mtg-lunch"/);
  assert.doesNotMatch(only, /class="ws-ev[^"]*ws-mtg-dim[^"]*" data-action="event" data-id="mtg-parnell"/);
});

test('today meetings card lists needs-you before to-do and links to the meeting', () => {
  const s = meetingsSnapshot();
  const ctx = { auth: {}, hidden: new Set(), banners: '', state: {}, now: MEET_NOW };
  const w = active(s);
  // Not on the grid and never removed: it shows itself at the bottom, full width, while something waits.
  w.layout = ['brief'];
  w.today = { active: 'Mine', items: [{ id: 'brief', x: 0, y: 0, w: 8, h: 4 }], hidden: [] };
  let html = today(s, ctx);
  const card = html.match(/<section class="ws-card[^"]*ws-mtg-today[^"]*"[^]*?<\/section>/)?.[0] || '';
  assert.match(card, /data-tile="meetings" style="--x:0;--y:4;--w:12;--h:5;--order:1"/);
  assert.match(card, /From your meetings/);
  const rows = [...card.matchAll(/data-action="meeting-open" data-id="([^"]+)"/g)].map(m => m[1]);
  assert.deepEqual(rows.slice(0, 2).sort(), ['mtg-critique', 'mtg-northwind'], 'needs you first');
  assert.deepEqual(rows.slice(2).sort(), ['mtg-release', 'mtg-roadmap', 'mtg-vendor']);
  assert.match(card, /Teams blocked the transcript/);
  assert.match(card, /Notes failed — try again/);
  assert.match(card, /Transcript saved, no notes yet/);
  assert.match(card, /data-action="route" data-route="meetings"/);
  // "Only meetings that need me": the to-do ones go.
  w.today.options = { meetings: { needsMe: true } };
  const needsMe = today(s, ctx).match(/<section class="ws-card[^"]*ws-mtg-today[^"]*"[^]*?<\/section>/)?.[0] || '';
  assert.deepEqual([...needsMe.matchAll(/data-action="meeting-open" data-id="([^"]+)"/g)].map(m => m[1]).sort(), ['mtg-critique', 'mtg-northwind']);
  // Removed from Today: it stays away.
  w.today.hidden = ['meetings'];
  assert.doesNotMatch(today(s, ctx), /ws-mtg-today/);
  // No grid saved yet: the old Customize dialog's rule still hides it.
  w.today = {};
  w.widgetWidths = { brief: 8, meetings: 6 };
  assert.doesNotMatch(today(s, ctx), /ws-mtg-today/);
  // On the grid and nothing waiting: all caught up.
  w.today = { active: 'Mine', items: [{ id: 'meetings', x: 0, y: 0, w: 6, h: 5 }] };
  for (const r of s.records.filter(x => x.kind === 'meeting')) r.data.state = 'ready';
  html = today(s, ctx);
  assert.match(html, /ws-mtg-today[^]*?All caught up[^]*?Every transcript has notes\./);
  assert.ok(WIDGETS.meetings && WIDGETS.meetings.title === 'From your meetings');
});

test('Activity names transcript checks, transcript saves and meeting notes', () => {
  assert.equal(jobLabel({ kind: 'transcript_check', key: 'transcript_check:m:1' }), 'Transcript check');
  assert.equal(jobLabel({ kind: 'transcript_download', key: 'transcript_download:auto:m:1' }), 'Transcript save');
  assert.equal(jobLabel({ kind: 'meeting_notes', key: 'meeting_notes:op' }), 'Meeting notes');
});

test('transcript search and glossary marks never split escaped text', () => {
  const s = meetingsSnapshot();
  const segments = [{ address: 'jordan.lee@example.test', end: 9, name: 'Jordan Lee', speaker: 'remote', start: 0, text: 'R&D said <b>code me</b> & amp', voice: 'Jordan Lee' }];
  const read = reads({ 'mtg-roadmap': { transcript: { segments } } });
  const html = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-roadmap', tab: 'transcript', tq: 'amp' }, { reads: read, glossary: { pairs: [['code me', 'CodeMie']] } })));
  assert.match(html, /<p>R&amp;D said &lt;b&gt;<mark class="ws-mtg-fix" title="Written as “CodeMie” in notes \(your glossary\)">code me<\/mark>&lt;\/b&gt; &amp; <mark class="ws-mtg-hit">amp<\/mark><\/p>/);
  assert.match(html, /1 match/);
});

test('meeting operations survive a background sync: they rebase once on a stale view', async () => {
  // Their outcome never depends on the revision the person saw: notes and saves dedupe natively,
  // and a document edit is fenced by its own baseVersion/baseRev (conflict).
  for (const op of ['meeting_check', 'meeting_download', 'meeting_import', 'meeting_speakers', 'meeting_notes', 'meeting_set', 'meeting_doc', 'meeting_rule_save']) assert.ok(REBASE_SAFE.has(op), op);
  let revision = 7;
  const sent = [];
  const store = createStore(async (cmd, { request }) => {
    if (request.op === 'snapshot') return { snapshot: { revision, settings: { activeWorkspace: 'personal' } } };
    sent.push(request.expectedRevision);
    if (sent.length === 1) { revision = 8; throw { code: 'stale_view', message: 'This view changed.' }; }
    return { saved: true };
  });
  await store.refresh();
  assert.deepEqual(await store.mutate('meeting_doc', { action: 'edit' }), { saved: true });
  assert.deepEqual(sent, [7, 8]);
});

test('a meeting is Echo\'s call for plugins, and their call slots show as text on its page', () => {
  const s = meetingsSnapshot();
  const rec = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-parnell');
  const name = rec.data.folder.split('/').pop();
  const call = shownCall(s, meetingsCtx({ selected: 'mtg-parnell' }));
  assert.deepEqual(Object.keys(call), ['name', 'stamp', 'title', 'started_at', 'notes', 'profile', 'memo', 'threads', 'client']);
  assert.equal(call.name, name);
  assert.equal(call.title, 'Parnell CodeMie conversations syncup');
  assert.equal(call.notes, true, 'it has notes');
  assert.match(call.started_at, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/);
  assert.equal(callOfMeeting({ rec: { data: { folder: '/m/2026-11-04_160426-sync/' } }, title: 'Sync', start: NaN }).stamp, '2026-11-04_160426');
  assert.equal(callOfMeeting({ rec: { data: { folder: '/m/Atlas' } }, title: 'A', start: 0 }).stamp, 'Atlas');
  assert.equal(callOfMeeting({ rec: null, title: 'No folder' }), null);
  assert.equal(callOfMeeting(null), null);
  // What plugins' slots say, for this meeting only: a chip, ⋯ items, a line while notes run.
  const callSlots = [
    { plugin: 'obsidian', pluginName: 'Knowledge', call: name, header: ['Minutes → Work <b>'], menu: ['Save to Knowledge…', 'Open in Work'], minutes: ['Then saved to Work, with a row in the index.'] },
    { plugin: 'other', pluginName: 'Other', call: 'another-folder', header: ['Not this one'], menu: ['Nope'], minutes: [] },
  ];
  const html = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell' }, { callSlots })));
  assert.match(html, /<span class="ws-mtg-plugin-chip" title="Knowledge: Minutes → Work &lt;b&gt;">.*<span>Minutes → Work &lt;b&gt;<\/span><\/span>/, 'text, escaped');
  assert.match(html, /data-action="plugin-call-menu" data-plugin-id="obsidian" data-index="0"[^>]*>.*<span>Save to Knowledge…<\/span>/);
  assert.match(html, /data-action="plugin-call-menu" data-plugin-id="obsidian" data-index="1"[^>]*>.*<span>Open in Work<\/span>/);
  assert.doesNotMatch(html, /Not this one|Nope/, 'another meeting\'s slots');
  assert.doesNotMatch(html, /ws-mtg-plugin-line/, 'the line shows only while notes are made');
  s.jobs.push(notesJob('mtg-parnell', { step: 'Finding tasks' }));
  const running = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell' }, { callSlots })));
  assert.match(running, /<p class="ws-mtg-plugin-line" title="Knowledge">.*<span>Then saved to Work, with a row in the index\.<\/span><\/p>/);
  // No slots: the page as before.
  const plain = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell' })));
  assert.doesNotMatch(plain, /ws-mtg-plugin|plugin-call-menu/);
});

test('an unnamed speaker\'s line asks "Who is this?" without leaving the transcript', () => {
  const s = meetingsSnapshot();
  const transcript = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'transcript' })));
  assert.match(transcript, /data-action="meeting-name-speaker" data-voice="@1"[^>]*>Who is this\?/);
  assert.doesNotMatch(transcript, /data-tab="people"/);
});

test('notes: one toolbar, no document chips, no One/Side by side switch', () => {
  const s = meetingsSnapshot();
  const detail = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'notes' })));
  const tools = detail.match(/<div class="ws-mtg-doctools">[^]*?<\/div>(?=\s*<div class="ws-mtg-docpage")/)?.[0] || '';
  assert.ok(tools, 'the toolbar');
  const picker = tools.match(/<details class="ws-menu[^"]*ws-mtg-doc-picker[^"]*"[^]*?<\/details>/)?.[0] || '';
  assert.match(picker, /<summary[^>]*>[^]*?Meeting notes[^]*?<small>1 of 2<\/small>/);
  assert.match(picker, /data-action="doc-view" data-id="mtg-parnell" data-doc="meeting-notes"[^>]*aria-checked="true"[^>]*>[^]*?Meeting notes \(main\)/);
  assert.match(picker, /data-action="doc-view" data-id="mtg-parnell" data-doc="short-summary"[^>]*aria-checked="false"/);
  assert.match(picker, /data-action="meeting-compare" data-v="1"[^>]*>[^]*?Compare side by side/);
  assert.match(tools, /data-action="meeting-make-notes"[^>]*data-id="mtg-parnell"[^>]*>[^]*?New summary/);
  assert.match(tools, /data-action="meeting-compare"[^>]*data-v="1"[^>]*aria-pressed="false"/, 'the side-by-side toggle');
  for (const action of ['doc-copy', 'doc-save', 'doc-edit']) assert.match(tools, new RegExp(`data-action="${action}"`), action);
  assert.match(tools, /data-action="doc-delete"/, 'the document’s ⋯ menu');
  assert.doesNotMatch(detail, /ws-mtg-doctab|aria-label="Documents"|aria-label="Layout"|Another summary/);
  // Side by side: two columns, each with its own document select.
  const compare = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'notes', compare: true })));
  assert.equal((compare.match(/data-action="doc-compare-pick"/g) || []).length, 2);
  assert.match(compare, /data-action="meeting-compare"[^>]*data-v="0"[^>]*aria-pressed="true"/);
  // A run making another document: said once, by the line under the header; the notes stay.
  s.jobs.push(notesJob('mtg-parnell', { templateId: 'short-summary' }));
  const busy = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'notes' })));
  assert.equal((busy.match(/Making Short summary/g) || []).length, 1);
  assert.match(busy, /class="ws-mtg-runline"[^]*?Making Short summary/);
  assert.match(busy, /<div class="ws-mtg-docpage"/);
});

test('notes: the document reads as a page', () => {
  const s = meetingsSnapshot();
  const detail = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'notes' })));
  const page = detail.match(/<div class="ws-mtg-docpage"[^]*$/)?.[0] || '';
  assert.ok(page, 'the page');
  assert.doesNotMatch(page, /ws-md-front|<dl/, 'no properties table');
  assert.match(page, /<p class="ws-md-tags"><span class="ws-md-tag">meeting<\/span><span class="ws-md-tag">parnell<\/span><span class="ws-md-tag">pilot<\/span><\/p>/);
  assert.doesNotMatch(page, /<h2>Parnell CodeMie conversations syncup<\/h2>/, 'the title isn’t repeated');
  assert.match(page, /<h3>TL;DR<\/h3>/);
  const foot = page.match(/<p class="ws-mtg-docfoot">[^]*?<\/p>/)?.[0] || '';
  assert.match(foot, /Built-in template · made [^·]+ automatically/);
  assert.match(foot, /You asked: “[^”]+”/);
  assert.match(foot, /\d+ words · notes\.md/);
  assert.doesNotMatch(detail, /ws-mtg-doc-meta|ws-mtg-wishes/, 'no provenance line or banner above the notes');
  // The other document: its own words, and a way to make it the main notes.
  const other = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'notes', docView: { 'mtg-parnell': 'short-summary' } })));
  assert.match(other.match(/<p class="ws-mtg-docfoot">[^]*?<\/p>/)?.[0] || '', /data-action="doc-main" data-id="mtg-parnell" data-doc="short-summary"[^>]*>make it the main notes/);
});

test('tasks: "2 to review · 1 on the board", Accept only on tasks to review', () => {
  const s = meetingsSnapshot();
  const tab = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'tasks' })));
  assert.match(tab, /<h3>2 to review<\/h3><small>· 1 on the board<\/small>/);
  assert.match(tab, /data-action="meeting-tasks-accept"[^>]*>[^]*?Accept all 2/);
  assert.match(tab, /data-action="meeting-board"[^>]*>[^]*?Open board/);
  assert.equal((tab.match(/data-action="task-accept"/g) || []).length, 2);
  assert.doesNotMatch(tab, /Tasks from this meeting/);
  // Nothing to review: just how many.
  for (const t of s.records.filter(r => r.kind === 'commitment' && r.data.meetingId === 'mtg-parnell')) t.data.status = 'todo';
  assert.match(detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'tasks' }))), /<h3>3 tasks<\/h3>/);
});

test('tasks: two lines — owner and date chips, a date menu, no bare date field', () => {
  const s = meetingsSnapshot();
  const tab = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-parnell', tab: 'tasks' })));
  const rows = tab.split(/<div class="ws-mtg-trow(?=[" ])/).slice(1);
  assert.equal(rows.length, 3);
  const rowFor = id => rows.find(r => r.includes(`data-id="${id}"`)) || '';
  for (const r of rows) {
    assert.equal((r.match(/class="ws-mtg-trow-meta"/g) || []).length, 1);
    // The only date field is inside the date menu: WebKit shows today's date in an empty one.
    assert.doesNotMatch(outsideMenus(r), /type="date"/);
    assert.match(r, /<select class="ws-select" data-action="task-owner" data-id="task-/);
  }
  // No date yet: "Add date"; the menu has the quick picks and a date field, and nothing to clear.
  const endpoint = rowFor('task-endpoint');
  const menu = endpoint.match(/<details class="ws-menu[^"]*ws-mtg-due"[^]*?<\/details>/)?.[0] || '';
  assert.match(menu, /data-menu="due-task-endpoint"/);
  assert.match(menu, /<summary[^>]*>[^]*?Add date/);
  for (const [label, day] of quickDates(MEET_NOW, 'UTC')) assert.match(menu, new RegExp(`data-action="task-due-pick" data-id="task-endpoint" data-value="${day}"[^>]*>[^]*?${label}<`), label);
  assert.match(menu, /type="date"[^>]*data-commit="task-due" data-id="task-endpoint"/);
  assert.doesNotMatch(menu, /No date/);
  assert.match(endpoint, /data-action="task-dismiss"[^>]*data-id="task-endpoint"/);
  assert.match(endpoint, /data-action="task-accept"[^>]*data-id="task-endpoint"/);
  // A due date: the board's text and tone, No date to clear it; on the board: the status pill.
  const legal = rowFor('task-legal-req');
  const due = dueInfo(s.records.find(r => r.id === 'task-legal-req').data.due, MEET_NOW, 'UTC');
  assert.match(legal, new RegExp(`<summary class="[^"]*ws-due-${due.tone}[^>]*>[^]*?${due.text}`));
  assert.match(legal, /data-action="task-due-pick" data-id="task-legal-req" data-value=""[^>]*>[^]*?No date</);
  assert.match(legal, /data-action="task-status" data-id="task-legal-req"/);
  assert.doesNotMatch(legal, /task-accept/);
  // An owner Connect isn't sure of: the chip says so (no separate warning line).
  assert.match(rowFor('task-pilot-list'), /ws-mtg-chip-warn[^]*?Check owner/);
  assert.doesNotMatch(tab, /Not sure about the owner — check it<\/span>/);
});

test('a meeting without a transcript keeps its tasks and the add form under its card', () => {
  const s = meetingsSnapshot();
  for (const id of ['mtg-northwind', 'ev-next']) {
    const d = detailOf(meetings(s, meetingsCtx({ selected: id })));
    assert.match(d, /class="ws-mtg-panel-alone"/, id);
    assert.match(d, /form class="ws-mtg-add-task" data-form="meeting-task" data-id="[^"]+"/, `${id}: Add a task`);
    assert.doesNotMatch(d, /Tasks come from the notes/, `${id}: no empty state under the card`);
  }
  // A task already linked to it shows there.
  const t = s.records.find(r => r.kind === 'commitment' && r.data.meetingId === 'mtg-parnell');
  t.data.meetingId = 'mtg-northwind';
  const d = detailOf(meetings(s, meetingsCtx({ selected: 'mtg-northwind' })));
  assert.match(d, new RegExp(`data-action="task-open-today" data-id="${t.id}"`));
  // The people popover names a person's tasks, without a link to a tab that isn't there.
  assert.doesNotMatch(d.match(/<details class="ws-menu[^"]*ws-mtg-stack[^"]*"[^]*?<\/details>/)?.[0] || '', /data-action="meeting-tab"/);
});

// ---------------------------------------------------------------- updates (Settings → Updates, Decisions)

const updatesAt = Math.floor(Date.now() / 1000);
const updatesView = (over = {}) => ({
  app: { current: '2.2.0', latest: '2.3.0', notes: 'A newer release.', checkedAt: updatesAt, error: null },
  cli: { current: '0.17.5', latest: '0.17.6', own: true, checkedAt: updatesAt, error: null },
  failures: 0, lastError: null, deferred: {}, checking: false, nextCheckAt: updatesAt + 21600, installable: true, ...over,
});
const cmAt = (version, over = {}) => Object.assign(emptyCodemie(), { loaded: true, agents: [], runtime: { ...emptyCodemie().runtime, state: 'ready', version, ...over } });

test('Settings → Updates offers What’s new beside Install with the offered version’s notes, and reads the CLI as Decisions does', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const page = (updates, cm) => settings(s, { ...ctx({ settingsTab: 'updates', updates, appVersion: '2.2.0' }), updates: { items: [], cm } });
  const html = page(updatesView(), cmAt('0.17.5'));
  assert.match(html, /data-action="update-install"[^>]*><span>Install 2\.3\.0<\/span>/);
  assert.match(html, /data-action="update-whats-new"/, 'no What’s new beside Install');
  assert.match(html, /0\.17\.5, your npm copy · 0\.17\.6 is available/);
  assert.match(html, /data-action="cm-cli-update"/);
  assert.doesNotMatch(page(updatesView({ app: { ...updatesView().app, notes: null } }), cmAt('0.17.5')), /update-whats-new/, 'What’s new without notes');
  // An older copy still runs first: Check again and why, as Decisions offers.
  const shadowed = page(updatesView(), cmAt('0.17.5', { shadowed: { version: '0.17.5', message: 'Still runs 0.17.5 from your npm link.' } }));
  assert.match(shadowed, /Still runs 0\.17\.5 from your npm link\./);
  assert.match(shadowed, /data-action="cm-cli-check"/);
  assert.doesNotMatch(shadowed, /data-action="cm-cli-update"/);
});

test('Settings → Updates counts coding agent updates once a CodeMie profile exists, as Coding agents does', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const page = cm => settings(s, { ...ctx({ settingsTab: 'updates', updates: updatesView(), appVersion: '2.2.0' }), updates: { items: [], cm } });
  const cm = cmAt('0.17.5');
  cm.agents = [{ name: 'Gemini CLI', command: 'codemie-gemini', installed: true, version: '0.1.0', updateAvailable: true }];
  const out = page(cm);
  assert.match(out, /Sign in to CodeMie to manage them/);
  assert.match(out, /data-action="cm-setup-open"/);
  assert.doesNotMatch(out, /1 update ·|<span>Review<\/span>/, 'no Review that leads to “Sign in first”');
  cm.profiles = [{ name: 'work', provider: 'ai-run-sso' }];
  const signedIn = page(cm);
  assert.match(signedIn, /1 update/);
  assert.match(signedIn, /data-tab="cm-agents"[^>]*><span>Review<\/span>/);
});

test('Decisions shows how Connect’s install goes instead of Update… while it runs', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const item = { key: 'update:app', title: 'CodeMie Connect 2.3.0 is available', text: 'Your workspace and tool configuration are kept.', version: '2.3.0', actions: ['install', 'later', 'skip'] };
  const list = installing => inboxSections(s, { ...ctx({ lane: 'decisions' }), updates: { items: [item], installing } })['inbox-list'];
  assert.match(list(''), /data-action="update-install"/);
  const busy = list('Downloading 2.3.0 · 42%');
  assert.match(busy, /data-update-key="update:app"[^]*?Downloading 2\.3\.0 · 42%/);
  assert.doesNotMatch(busy, /data-action="update-install"/, 'Update… while the install runs');
});

test('Decisions shows a coding agent or CLI update that runs instead of its Update button', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const agent = { key: 'agent-old:gemini', title: 'Gemini CLI needs an update', text: 'Gemini CLI 0.15.4 is older than CodeMie supports.', actions: ['update-agent'] };
  const list = items => inboxSections(s, { ...ctx({ lane: 'decisions' }), updates: { items } })['inbox-list'];
  assert.match(list([agent]), /data-action="cm-agent-update"/);
  const busy = list([{ ...agent, busy: 'Updating Gemini CLI…' }, { key: 'update:cli', title: 'CodeMie CLI 0.18.0 is available', text: 'x', version: '0.18.0', actions: ['update-cli', 'later', 'skip'], busy: 'Installing 0.18.0…' }]);
  assert.match(busy, /data-update-key="agent-old:gemini"[^]*?role="status"[^]*?Updating Gemini CLI…/);
  assert.match(busy, /data-update-key="update:cli"[^]*?role="status"[^]*?Installing 0\.18\.0…/);
  assert.doesNotMatch(busy, /data-action="cm-agent-update"|data-action="cm-cli-update"|data-action="update-later"/, 'no second start, no Later under it');
});

test('Settings → Updates says a CodeMie CLI that waits for its switch after the version, not as a failed check', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const waiting = 'CodeMie CLI 0.17.6 is ready, but the current one is in use. Connect switches to it when the CLI is free.';
  const updates = updatesView({ cli: { ...updatesView().cli, own: false, waiting } });
  const out = settings(s, { ...ctx({ settingsTab: 'updates', updates, appVersion: '2.2.0' }), updates: { items: [], cm: cmAt('0.17.5') } });
  assert.match(out, /<p>0\.17\.5, kept up to date by Connect · Checked [^<]*? · CodeMie CLI 0\.17\.6 is ready, but the current one is in use\. Connect switches to it when the CLI is free\.<\/p>/);
  assert.doesNotMatch(out, /Connect tries again in/, 'no failed check');
  // The person's own npm copy never waits for Connect's switch.
  const own = updatesView({ cli: { ...updatesView().cli, own: true, waiting } });
  const mine = settings(s, { ...ctx({ settingsTab: 'updates', updates: own, appVersion: '2.2.0' }), updates: { items: [], cm: cmAt('0.17.5') } });
  assert.doesNotMatch(mine, /is ready, but the current one is in use/);
});

test('Settings → Updates says how a CodeMie CLI update goes while it runs', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const cm = cmAt('0.17.5');
  cm.busy = { cli: true };
  const out = settings(s, { ...ctx({ settingsTab: 'updates', updates: updatesView(), appVersion: '2.2.0' }), updates: { items: [], cm } });
  assert.match(out, /CodeMie CLI[^]*?Checking…/);
});

test('Teams sticker, GIF and picture-only messages read [image] in Inbox list, reader and search', () => {
  assert.equal(messageText({ text: '[image]', pictures: [] }), '[image]');
  assert.equal(messageText({ text: '   ', pictures: ['https://graph.microsoft.com/v1.0/chats/19:a/messages/1/hostedContents/h/$value'] }), '[image]');
  assert.equal(messageText({ text: '', pictures: [] }), '');

  const s = buildSnapshot(Date.now(), { photo: false });
  const chatMsg = s.records.find(r => r.kind === 'message' && r.data.channel === 'chat' && r.data.lane === 'reply');
  chatMsg.data.text = '   ';
  chatMsg.data.pictures = ['https://graph.microsoft.com/v1.0/chats/19:a/messages/1/hostedContents/h/$value'];
  const state = { lane: 'reply', channel: 'chat', search: '', showArchived: false, showSnoozed: false, inboxLimit: 50, selectedMessage: chatMsg.id };
  const sections = inboxSections(s, { state, auth: { status: 'connected' }, banners: '' });
  assert.match(sections['inbox-list'], /<span class="ws-msg-preview">\[image\]<\/span>/);
  assert.match(sections['inbox-reader'], /<div class="ws-bubble-body">\[image\]<\/div>/);
  assert.ok(filteredMessages(s, { ...state, search: '[image]' }).some(m => m.id === chatMsg.id));
});

test('the Critical lane counts only unacknowledged alerts, like the Inbox badge and the menu bar', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const alert = s.records.find(r => r.kind === 'message' && r.data.lane === 'critical');
  const acknowledged = { ...alert, id: `${alert.id}-ack`, data: { ...alert.data, acknowledgedAt: Math.floor(Date.now() / 1000) } };
  s.records.push(acknowledged);
  const list = inboxSections(s, ctx({ lane: 'critical' }))['inbox-list'];
  const chip = list.match(/data-lane="critical"[^>]*>Critical(?:<span class="ws-count">(\d+)<\/span>)?/);
  assert.equal(Number(chip?.[1] || 0), attentionMessages(s).filter(m => m.data.lane === 'critical').length);
  assert.equal(Number(chip?.[1] || 0), 1, 'the acknowledged alert is not counted');
  assert.match(list, new RegExp(`data-id="${acknowledged.id}"`), 'it still shows in the list');
});

test('a Critical tab set to hide when empty stays while it lists acknowledged alerts', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const at = Math.floor(Date.now() / 1000);
  s.records = s.records.map(r => r.kind === 'message' && r.data.lane === 'critical' ? { ...r, data: { ...r.data, acknowledgedAt: at } } : r);
  const lanePrefs = [{ key: 'critical', shown: true, hideEmpty: true }, { key: 'reply', shown: true, hideEmpty: false }];
  const list = inboxSections(s, ctx({ lane: 'reply', lanePrefs }))['inbox-list'];
  assert.match(list, /data-lane="critical"[^>]*>Critical<\/button>/, 'the tab stays, with no count');
});

// ---------------------------------------------------------------- tracked items (Task 8)

const TRACK_STAGES = [{ id: 'needs', label: 'Needs us', kind: 'needs_us' }, { id: 'wait', label: 'Waiting on client', kind: 'waiting' }, { id: 'done', label: 'Done', kind: 'done' }];
function trackedSnapshot(rows, flows = ['flow-a', 'flow-b']) {
  const s = threadSnapshot(rows);
  flows.forEach((id, i) => s.records.push({ id, kind: 'automation', source: 'local', connectionId: null, workspaceId: null, revision: id, data: { name: i ? 'Client support' : 'Budget', enabled: true, track: { stages: TRACK_STAGES } } }));
  return s;
}
const T = (item, flow, stage, kind, extra = {}) => ({ trackedItemId: item, trackedFlow: flow, trackedStage: stage, trackedKind: kind, ...extra });
const BASE = { showArchived: false, showSnoozed: false, search: '', channel: 'all' };

test('tracked_filter_groups_by_flow: one entry per item, grouped under its flow name', () => {
  const s = trackedSnapshot([
    ['m1', { lane: 'reply', at: 100, ...T('mail:conv-1', 'flow-a', 'needs', 'needs_us') }],
    ['m2', { lane: 'low', at: 50, ...T('mail:conv-1', 'flow-a', 'needs', 'needs_us') }],
    ['c1', { lane: 'waiting', at: 90, isMine: true, ...T('chat:chat-g', 'flow-b', 'wait', 'waiting') }],
  ]);
  const html = inboxSections(s, ctx({ lane: 'reply', tracked: true, selectedMessage: null }))['inbox-list'];
  assert.match(html, /ws-tracked-flow[^>]*>[^<]*Budget/);
  assert.match(html, /ws-tracked-flow[^>]*>[^<]*Client support/);
  assert.equal((html.match(/data-action="select-message"/g) || []).length, 2, 'one entry per tracked item');
  assert.ok(html.indexOf('Budget') < html.indexOf('data-id="m1"'));
  assert.match(html, /aria-pressed="true"[^>]*data-action="tracked-filter"|data-action="tracked-filter"[^>]*aria-pressed="true"/);
});

test('tracked_filter_marks_quiet: a quiet item stays listed, marked quiet; a hidden one is not', () => {
  const s = trackedSnapshot([
    ['m1', { lane: 'reply', at: 100, ...T('mail:q', 'flow-a', 'needs', 'needs_us', { trackedHidden: true, trackedQuiet: true }) }],
    ['m2', { lane: 'reply', at: 90, ...T('mail:off', 'flow-a', 'needs', 'needs_us', { trackedHidden: true }) }],
  ]);
  const html = inboxSections(s, ctx({ lane: 'reply', tracked: true }))['inbox-list'];
  assert.match(html, /data-id="m1"/);
  assert.match(html, /ws-tracked-quiet/);
  assert.doesNotMatch(html, /data-id="m2"/);
  assert.deepEqual(filteredMessages(s, BASE).map(m => m.id), ['m1', 'm2'], 'hidden rows hide only their tracking: they keep today\'s lanes');
});

test('badge_move_sends_tracked_move_mutation: the badge menu lists the stages and Done; the move goes through mutate', async () => {
  const s = trackedSnapshot([['m1', { lane: 'reply', at: 100, ...T('mail:conv-1', 'flow-a', 'needs', 'needs_us') }]]);
  const html = inboxSections(s, ctx({ lane: 'reply', selectedMessage: 'm1' }));
  const reader = html['inbox-reader'];
  assert.match(reader, /Budget · Needs us/);
  assert.match(reader, /data-action="tracked-move"[^>]*data-item="mail:conv-1"[^>]*data-stage="wait"/);
  assert.match(reader, /data-action="tracked-move"[^>]*data-item="mail:conv-1"[^>]*data-done="1"/);
  assert.match(html['inbox-list'], /Budget · Needs us/, 'the row carries the badge too');
  const calls = [];
  await trackedMove((op, data) => calls.push([op, data]), { item: 'mail:conv-1', stage: 'wait' });
  await trackedMove((op, data) => calls.push([op, data]), { item: 'mail:conv-1', done: '1' });
  assert.deepEqual(calls, [['tracked_move', { itemId: 'mail:conv-1', stageId: 'wait' }], ['tracked_move', { itemId: 'mail:conv-1', done: true }]]);
  assert.ok(REBASE_SAFE.has('tracked_move'));
});

test('a tracked critical row does not link to the Critical rules', () => {
  const s = trackedSnapshot([['m1', { lane: 'critical', at: 100, reason: 'Budget flow', criticalRule: 'tracked:flow-a', ...T('mail:conv-1', 'flow-a', 'needs', 'needs_us') }]]);
  const reader = inboxSections(s, ctx({ lane: 'critical', selectedMessage: 'm1' }))['inbox-reader'];
  assert.doesNotMatch(reader, /ws-read-reason-link/);
});

test('today_tracked_lists_needs_us_only_from_row_fields', () => {
  const s = trackedSnapshot([
    ['m1', { lane: 'reply', at: 100, isMine: true, threadAnswered: true, ...T('mail:conv-1', 'flow-a', 'needs', 'needs_us') }],
    ['m2', { lane: 'waiting', at: 90, ...T('mail:conv-2', 'flow-a', 'wait', 'waiting') }],
    ['c1', { lane: 'critical', at: 80, acknowledgedAt: 5, ...T('chat:chat-g', 'flow-b', 'needs', 'needs_us') }],
  ]);
  const model = todayModel(s, new Set());
  assert.deepEqual(model.attention.map(m => m.id).sort(), ['c1', 'm1']);
  const html = today(s, ctx());
  assert.match(html, /ws-today-tracked/);
  assert.match(html, /Budget/);
  assert.match(html, /Client support/);
  assert.match(html, /data-action="open-message" data-id="m1"/);
  assert.doesNotMatch(html, /data-id="m2"/, 'a waiting item is not listed');
});

test('tracked_hidden_rows_count_as_untracked_and_leave_today_tracked', () => {
  const s = trackedSnapshot([
    ['m1', { lane: 'reply', at: 100, conversationId: 'conv-1', ...T('mail:conv-1', 'flow-a', 'wait', 'waiting', { trackedHidden: true }) }],
    ['m2', { lane: 'fyi', at: 90, conversationId: 'conv-2', ...T('mail:conv-2', 'flow-a', 'needs', 'needs_us', { trackedQuiet: true, trackedHidden: true }) }],
    ['m3', { lane: 'fyi', at: 95, isMine: true, threadAnswered: true, conversationId: 'conv-3', ...T('mail:conv-3', 'flow-a', 'wait', 'waiting', { trackedHidden: true }) }],
  ]);
  assert.deepEqual(attentionMessages(s).map(m => m.id), ['m1'], 'by its lane, as an untracked row');
  assert.deepEqual(filteredMessages(s, BASE).map(m => m.id), ['m1', 'm2'], 'rows stay in today\'s lanes; your own message is still no row');
  const html = today(s, ctx());
  assert.doesNotMatch(html, /ws-today-tracked/);
  assert.match(html, /data-action="open-message" data-id="m1"/, 'listed with the other replies');
  const list = inboxSections(s, ctx({ lane: 'reply', selectedMessage: 'm1' }));
  assert.doesNotMatch(Object.values(list).join(''), /ws-tracked-badge/, 'no badge or stage');
});

test('tracked_last_row_stays_in_its_lane_whoever_wrote_it', () => {
  const s = trackedSnapshot([
    ['m1', { lane: 'waiting', at: 100, isMine: true, threadAnswered: true, conversationId: 'conv-1', ...T('mail:conv-1', 'flow-a', 'wait', 'waiting') }],
    ['m2', { lane: 'waiting', at: 100, isMine: true, threadAnswered: true, conversationId: 'conv-2' }],
  ]);
  assert.deepEqual(filteredMessages(s, { ...BASE, lane: 'waiting' }).map(m => m.id), ['m1'], 'the tracked last row, not the untracked one');
});

test('tracked_done_last_row_leaves_the_lanes', () => {
  const s = trackedSnapshot([
    ['m1', { lane: 'low', at: 100, conversationId: 'conv-1', ...T('mail:conv-1', 'flow-a', 'done', 'done') }],
    ['m0', { lane: 'reply', at: 90, conversationId: 'conv-1', ...T('mail:conv-1', 'flow-a', 'done', 'done') }],
    ['m2', { lane: 'low', at: 80, conversationId: 'conv-2' }],
    ['m3', { lane: 'low', at: 70, lifecycle: 'archived', conversationId: 'conv-3', ...T('mail:conv-3', 'flow-a', 'done', 'done') }],
  ]);
  assert.deepEqual(filteredMessages(s, BASE).map(m => m.id), ['m0', 'm2'], 'an older row keeps its lane');
  assert.deepEqual(filteredMessages(s, { ...BASE, showArchived: true }).map(m => m.id), ['m3'], 'Done still lists it');
});

// ---------------------------------------------------------------- response limits (working hours, Task 8)

// Wed 18 Nov 2026 in UTC, hours 09:00–18:00. A 4 h limit from 15:00 runs 3 h today and 1 h on Thursday
// morning (09:00–10:00): the spans are the working windows native projected, nights left out.
const H = 3600;
const WED = Date.UTC(2026, 10, 18) / 1000;
const LIMIT_ROW = {
  trackedClockStart: WED + 15 * H,
  trackedDueAt: WED + 24 * H + 10 * H,
  trackedSpans: [[WED + 15 * H, WED + 18 * H], [WED + 24 * H + 9 * H, WED + 24 * H + 18 * H], [WED + 48 * H + 9 * H, WED + 48 * H + 18 * H]],
};

test('tracked_deadline_counts_working_time_left_from_the_spans', () => {
  const at = (sec) => sec * 1000;
  const d = trackedDeadline(LIMIT_ROW, at(WED + 16 * H), 'UTC');
  assert.equal(d.leftMins, 3 * 60, '2 h today and 1 h tomorrow; the night is not counted');
  assert.equal(d.overdueMins, 0);
  assert.equal(d.amber, false);
  assert.equal(d.label, `${durationLabel(180)} left`);
  const night = trackedDeadline(LIMIT_ROW, at(WED + 22 * H), 'UTC');
  assert.equal(night.leftMins, 60, 'at night only Thursday’s hour is left');
});

test('tracked_deadline_turns_amber_under_30_minutes', () => {
  const d = trackedDeadline(LIMIT_ROW, (WED + 24 * H + 9 * H + 35 * 60) * 1000, 'UTC');
  assert.equal(d.leftMins, 25);
  assert.equal(d.amber, true);
  assert.equal(d.label, `${durationLabel(25)} left`);
  assert.equal(trackedDeadline(LIMIT_ROW, (WED + 24 * H + 9 * H + 30 * 60) * 1000, 'UTC').amber, false, '30 minutes left is not under 30');
});

test('tracked_deadline_counts_overdue_in_working_time_across_a_projected_night', () => {
  // Due Thu 10:00; now Fri 10:00: 8 h on Thursday, 1 h on Friday, the night between not counted.
  const d = trackedDeadline(LIMIT_ROW, (WED + 48 * H + 10 * H) * 1000, 'UTC');
  assert.equal(d.overdueMins, 9 * 60);
  assert.equal(d.leftMins, 0);
  assert.equal(d.amber, false);
  assert.equal(d.label, `Overdue ${durationLabel(540)}`);
});

test('tracked_deadline_title_names_the_due_time_the_limit_and_the_clock_start', () => {
  const now = (WED + 24 * H + 9 * H) * 1000;
  const d = trackedDeadline(LIMIT_ROW, now, 'UTC');
  assert.equal(d.title, `Due ${formatTime((WED + 34 * H) * 1000, 'UTC')}: 4 working hours from ${formatDateTime((WED + 15 * H) * 1000, 'UTC')}`);
});

test('tracked_deadline_is_null_without_projected_spans', () => {
  assert.equal(trackedDeadline({ trackedItemId: 'mail:x' }, Date.now(), 'UTC'), null, 'old snapshots: no chip');
  assert.equal(trackedDeadline({ trackedDueAt: 5, trackedClockStart: 1 }, Date.now(), 'UTC'), null);
});

test('tracked_chip_shows_on_the_inbox_row_and_in_the_reader; rows without a limit have none', () => {
  const now = (WED + 16 * H) * 1000;
  const s = trackedSnapshot([
    ['m1', { lane: 'reply', at: WED + 15 * H, ...T('mail:conv-1', 'flow-a', 'needs', 'needs_us', LIMIT_ROW) }],
    ['m2', { lane: 'reply', at: WED + 14 * H, conversationId: 'conv-2', ...T('mail:conv-2', 'flow-a', 'needs', 'needs_us') }],
  ]);
  const realNow = Date.now;
  Date.now = () => now;
  try {
    const html = inboxSections(s, ctx({ lane: 'reply', selectedMessage: 'm1' }));
    const row = id => html['inbox-list'].match(new RegExp(`<button[^>]*data-id="${id}"[^]*?</button>`))?.[0] || '';
    assert.match(row('m1'), new RegExp(`class="ws-badge ws-badge-neutral ws-deadline" title="Due [^"]+">${durationLabel(180)} left<`));
    assert.doesNotMatch(row('m2'), /ws-deadline/);
    assert.match(html['inbox-reader'], /ws-deadline/);
    assert.equal(filteredMessages(s, BASE).find(m => m.id === 'm1').data.lane, 'reply', 'the lane is not changed');
  } finally {
    Date.now = realNow;
  }
});

test('today_tracked_lists_overdue_first_and_counts_need_us_and_overdue', () => {
  const now = (WED + 48 * H + 10 * H) * 1000;
  const fresh = { trackedClockStart: WED + 48 * H + 9 * H, trackedDueAt: WED + 48 * H + 13 * H, trackedSpans: [[WED + 48 * H + 9 * H, WED + 48 * H + 18 * H]] };
  const s = trackedSnapshot([
    ['m1', { lane: 'reply', at: WED + 48 * H + 9 * H, conversationId: 'conv-1', ...T('mail:conv-1', 'flow-a', 'needs', 'needs_us', fresh) }],
    ['m2', { lane: 'reply', at: WED + 15 * H, conversationId: 'conv-2', ...T('mail:conv-2', 'flow-a', 'needs', 'needs_us', LIMIT_ROW) }],
    ['m3', { lane: 'reply', at: WED + 48 * H + 8 * H, conversationId: 'conv-3', ...T('mail:conv-3', 'flow-a', 'needs', 'needs_us') }],
  ]);
  s.settings.timeZone = 'UTC';
  const html = today(s, { ...ctx(), now });
  const section = html.slice(html.indexOf('ws-today-tracked'));
  assert.match(section, /class="ws-today-tracked-h">[^]*?Tracked<span class="ws-count">3 need us · 1 overdue<\/span>/);
  assert.ok(section.indexOf('data-id="m2"') < section.indexOf('data-id="m1"'), 'overdue first');
  assert.match(section, new RegExp(`ws-badge-error ws-deadline[^>]*>Overdue ${durationLabel(540)}<`), 'with its red chip');
  assert.equal(todayModel(s, new Set(), now).attention.length, 3, 'counts are unchanged');
});

test('today_free_time_and_workday_over_follow_the_working_hours', () => {
  const at = (h, m = 0) => Date.UTC(2026, 10, 18, h, m);
  const snap = hours => {
    const s = buildSnapshot(at(12), { photo: false, zone: 'UTC' });
    s.records = s.records.filter(r => r.kind !== 'event');
    if (hours) s.settings.workingHours = hours;
    return s;
  };
  const late = { days: [1, 2, 3, 4, 5], start: '10:00', end: '19:00' };
  assert.equal(todayModel(snap(), new Set(), at(12)).freeMinutes, 6 * 60, 'default: until 18:00');
  assert.equal(todayModel(snap(late), new Set(), at(12)).freeMinutes, 7 * 60, '10:00–19:00: until 19:00');
  assert.equal(todayModel(snap(late), new Set(), at(9)).freeMinutes, 9 * 60, 'free time starts at 10:00');
  const glance = (s, now) => tileOf(today(s, { ...ctx(), now }), 'focus');
  assert.match(glance(snap(), at(18, 30)), /Workday over/, 'default: over at 18:30');
  assert.doesNotMatch(glance(snap(late), at(18, 30)), /Workday over/);
  assert.match(glance(snap(late), at(18, 30)), new RegExp(`<span>Until ${formatTime(at(19), 'UTC')}</span>`));
  assert.match(glance(snap(late), at(19, 5)), /Workday over/);
  // Wednesday is not a working day here: no free time, the workday is over.
  const off = snap({ days: [1, 2], start: '09:00', end: '18:00' });
  assert.equal(todayModel(off, new Set(), at(12)).freeMinutes, 0);
  assert.match(glance(off, at(12)), /Workday over/);
});

test('settings_working_hours_form_posts_workingHours', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  s.settings.workingHours = { days: [1, 2, 3, 4], start: '08:30', end: '17:00' };
  const html = settings(s, { ...ctx({ settingsTab: 'general' }), now: Date.now(), menu: { folded: [], collapsed: false, width: 272, query: '' } });
  const form = html.match(/<form[^>]*data-form="working-hours"[^]*?<\/form>/)?.[0] || '';
  assert.ok(form, 'the Working hours form is drawn');
  assert.match(form, /name="start"[^>]*value="08:30"|value="08:30"[^>]*name="start"/);
  assert.match(form, /name="end"[^>]*value="17:00"|value="17:00"[^>]*name="end"/);
  assert.equal((form.match(/name="days"/g) || []).length, 7, 'one box per day');
  assert.match(form, /name="days" value="4" checked/);
  assert.doesNotMatch(form, /name="days" value="5" checked/);
  const f = new FormData();
  ['1', '3', '5'].forEach(d => f.append('days', d));
  f.set('start', '10:00');
  f.set('end', '19:00');
  assert.deepEqual(workingHoursFromForm(f), { days: [1, 3, 5], start: '10:00', end: '19:00' });
  const app = readFileSync(new URL('../workspace/app.js', import.meta.url), 'utf8');
  assert.ok(/case 'working-hours': await mutate\('settings_update', \{ workingHours: workingHoursFromForm\(f\) \}\)/.test(app), 'submitForm saves it through mutate');
});

test('inbox_deadline_chip_refreshes_each_minute', () => {
  const app = readFileSync(new URL('../workspace/app.js', import.meta.url), 'utf8');
  const tick = app.match(/function scheduleMinuteRender\(\) \{[^]*?\n\}/)?.[0] || '';
  const routes = tick.match(/\[([^\]]*)\]\.includes\(state\.route\)/)?.[1] || '';
  assert.match(routes, /'inbox'/, 'the minute tick redraws the Inbox, so its deadline chips stay current');
});

test('a meeting on now that needs you keeps its status in the card; a cancelled one gets no Join', () => {
  const s = { ...meetingsSnapshot(), features: ['recording'] };
  const onNow = { start: new Date(MEET_NOW - 10 * 60_000).toISOString(), end: new Date(MEET_NOW + 20 * 60_000).toISOString() };
  // Still on, but the part recorded so far failed to transcribe: it needs the person.
  const next = s.records.find(r => r.kind === 'event' && r.id === 'ev-next');
  next.data = { ...next.data, ...onNow };
  s.records.push({ id: 'ev-next', kind: 'meeting', connectionId: next.connectionId, workspaceId: 'personal', source: 'graph', revision: 'r', data: { eventId: 'ev-next', title: next.data.title, ...onNow, state: 'upcoming', recordings: [{ stamp: '2026-11-18_151000', start: 1, end: 2, state: 'failed', error: { code: 'speech_failed', message: 'No.' } }] } });
  const item = meetingItems(s, MEET_NOW).find(m => m.id === 'ev-next');
  assert.deepEqual([item.state, item.recWait, item.onNow], ['upcoming', 'failed', true]);
  const html = meetings(s, meetingsCtx({ selected: 'mtg-parnell' }));
  const card = html.match(/<section class="ws-mtg-needs"[^]*?<\/section>/)?.[0] || '';
  const row = rowOf(card, 'ev-next');
  assert.ok(row, 'in Needs you');
  assert.doesNotMatch(row, /ws-mtg-now|ws-mtg-now-tag/, 'not drawn as a Now row there');
  assert.match(row, /failed/i, 'its reason stays');
  assert.doesNotMatch(html.match(/<section class="ws-mtg-now-group"[^]*?<\/section>/)?.[0] || '', /data-id="ev-next"/, 'and only there');
  s.records.pop();
  // A cancelled Teams meeting in its slot that has a record (so it is listed): not on now, no Join.
  next.data = { ...next.data, ...onNow, cancelled: true };
  s.records.push({ id: 'ev-next', kind: 'meeting', connectionId: next.connectionId, workspaceId: 'personal', source: 'graph', revision: 'r', data: { eventId: 'ev-next', title: next.data.title, ...onNow, state: 'upcoming' } });
  const cancelled = meetingItems(s, MEET_NOW).find(m => m.id === 'ev-next');
  assert.deepEqual([cancelled.live, cancelled.onNow], [true, false]);
  const d = detailOf(meetings(s, meetingsCtx({ selected: 'ev-next' })));
  assert.match(d, /data-meeting="ev-next"/);
  assert.doesNotMatch(d, /data-action="join"|ws-live-chip/);
});

// ---------------------------------------------------------------- task provider (read-only)

const PROV_NOW = Date.UTC(2026, 11, 17, 12);
const providerSnapshot = (connected = true) => {
  const s = buildSnapshot(PROV_NOW, { photo: false, zone: 'UTC', connected });
  const task = (id, text, due) => ({ id, text, due, owner: 'You', ownerName: 'You', status: 'todo', url: `https://todoist.test/${id}`, updatedAt: 5 });
  s.taskProvider = {
    plugin: 'todoist', name: 'Todoist', state: 'read', inUse: true,
    tasks: [task('p-today', 'Pay the invoice', '2026-12-17'), task('p-late', 'Renew the licence', '2026-12-16'), task('p-next', 'Plan the offsite', '2026-12-18'), task('p-none', 'Someday idea', null)],
  };
  return s;
};

test('today_provider_card_shows_due_today_and_overdue_only', () => {
  const html = today(providerSnapshot(false), { ...ctx(), now: PROV_NOW });
  assert.match(html, /Pay the invoice/);
  assert.match(html, /Renew the licence/);
  assert.doesNotMatch(html, /Plan the offsite/);
  assert.doesNotMatch(html, /Someday idea/);
  assert.match(html, /<strong>4<\/strong><span>Open tasks<\/span>/, 'Open tasks counts all four');
});

test('tasks_board_lists_every_provider_task_once_in_todo', () => {
  const html = tasksPage(providerSnapshot(), { state: { tasks: newTasksView() }, now: PROV_NOW, banners: '' });
  for (const id of ['p-today', 'p-late', 'p-next', 'p-none']) assert.equal(html.split(`data-task="${id}"`).length - 1, 1, id);
  assert.match(html, /data-col="todo"/);
});

test('a_done_provider_task_shows_in_done_without_moves', () => {
  const s = providerSnapshot();
  s.taskProvider.tasks.push({ id: 'p-paid', text: 'Paid the bill', due: '2026-12-10', owner: 'You', ownerName: 'You', status: 'done', doneAt: Math.floor(PROV_NOW / 1000) - 3600, url: 'https://todoist.test/p-paid', updatedAt: 6 });
  const html = tasksPage(s, { state: { tasks: newTasksView() }, now: PROV_NOW, banners: '' });
  const done = html.slice(html.indexOf('data-drop="done"'));
  assert.match(done, /data-task="p-paid"/, 'in the Done column');
  const card = html.slice(html.indexOf('data-task="p-paid"'), html.indexOf('</article>', html.indexOf('data-task="p-paid"')));
  assert.doesNotMatch(card, /data-action="task-move"/, 'no Move to: it is reopened in Todoist');
  assert.doesNotMatch(card, /data-action="task-edit"/);
  assert.doesNotMatch(card, /data-action="task-dismiss"/, 'already done: nothing to dismiss');
  // Today lists open tasks only.
  assert.doesNotMatch(today(s, { ...ctx(), now: PROV_NOW }), /Paid the bill/);
});

test('tasks_page_lists_the_contract_task_provider', () => {
  const s = buildSnapshot(PROV_NOW, { photo: false, zone: 'UTC', connected: true });
  s.taskProvider = JSON.parse(readFileSync(new URL('./fixtures/contract/task-provider.json', import.meta.url), 'utf8'));
  const html = tasksPage(s, { state: { tasks: newTasksView() }, now: PROV_NOW, banners: '' });
  assert.match(html, new RegExp(`Your open tasks from ${s.taskProvider.name}`));
  for (const id of ['p1', 'p2']) assert.equal(html.split(`data-task="${id}"`).length - 1, 1, id);
});

test('meeting_tasks_tab_shows_provider_tasks_read_only', () => {
  const s = providerSnapshot();
  const tasks = tasksOf(s).slice(0, 2);
  const html = meetingTasksTab({ s, now: PROV_NOW, zone: 'UTC' }, { m: { id: 'mt1', state: 'ready' }, tasks, review: [], people: [], rec: null, segments: null });
  assert.match(html, /Pay the invoice/);
  assert.match(html, /Renew the licence/);
  for (const a of ['task-done', 'task-status', 'task-owner', 'task-due-pick', 'task-dismiss', 'task-accept', 'meeting-tasks-accept']) assert.doesNotMatch(html, new RegExp(`data-action="${a}"`), a);
  assert.doesNotMatch(html, /data-commit="task-due"/);
  assert.doesNotMatch(html, /data-form="meeting-task"/);
  assert.match(html, /Changes to these tasks come with sync\./);
});

test('provider_mode_lets_today_tick_and_add_and_hides_connect_only_controls', () => {
  const s = providerSnapshot();
  const t = today(s, { ...ctx(), now: PROV_NOW });
  // Ticking a provider task and adding one go to the provider with the next sync.
  assert.match(t, /data-action="commitment-toggle" data-id="p-today"/);
  assert.match(t, /data-action="task-open-today" data-id="p-late"/);
  assert.match(t, /data-form="commitment-add"/);
  // A task added here is due today, so it stays on Today's due-today list.
  assert.match(t, /name="due" type="date" aria-label="Due date" value="2026-12-17"/);
  assert.doesNotMatch(t, /data-action="task-delete"/);
  assert.doesNotMatch(t, /Changes to these tasks come with sync\./);
  const b = tasksPage(s, { state: { tasks: { ...newTasksView(), drawer: 'p-today' } }, now: PROV_NOW, banners: '' });
  // Owner, notes and archive are Connect's own; status, due date, delete and new tasks go to the provider.
  for (const a of ['task-owner', 'task-notes', 'task-archive']) assert.doesNotMatch(b, new RegExp(`data-(action|change)="${a}"`), a);
  for (const a of ['task-done', 'task-move', 'task-delete', 'task-due-pick', 'task-dismiss', 'task-quick', 'task-new']) assert.match(b, new RegExp(`data-action="${a}"`), a);
});

test('saveTask routes provider tasks to provider_task', async () => {
  const calls = [];
  const snapshot = { taskProvider: { pendingIds: ['e1'] } };
  const store = { mutate: async (op, data) => { calls.push([op, data]); return { entryId: 'e1' }; }, snap: () => snapshot };
  const answer = await saveTask(store, { id: 'p1', provider: true }, { status: 'done' });
  await saveTask(store, { id: 'c1' }, { status: 'done' });
  await saveTask(store, { id: 'p1', provider: true }, { remove: true });
  await saveTask(store, { id: 'c1' }, { remove: true });
  assert.deepEqual(calls, [
    ['provider_task', { id: 'p1', status: 'done' }],
    ['task_save', { id: 'c1', status: 'done' }],
    ['provider_task', { id: 'p1', remove: true }],
    ['task_delete', { id: 'c1' }],
  ]);
  const undo = providerUndo(store, { id: 'p1', provider: true }, answer);
  assert.equal(undo.label, 'Undo');
  await undo.run();
  assert.deepEqual(calls.at(-1), ['provider_task', { id: 'p1', withdraw: 'e1' }]);
  // Offered while waiting, clicked after it was sent: nothing is asked, no error.
  const late = providerUndo(store, { id: 'p1', provider: true }, answer);
  snapshot.taskProvider.pendingIds = [];
  const before = calls.length;
  await late.run();
  assert.equal(calls.length, before, 'a sent change is not withdrawn');
  assert.equal(providerUndo(store, { id: 'p1', provider: true }, answer), null);
  assert.equal(providerUndo(store, { id: 'c1' }, answer), null);
});

test('a_done_provider_task_is_read_only_in_the_list_and_drawer_and_never_archived', () => {
  const s = providerSnapshot();
  const old = Math.floor(PROV_NOW / 1000) - 40 * 86_400;
  s.taskProvider.tasks.push({ id: 'p-paid', text: 'Paid the bill', due: '2026-12-10', status: 'done', doneAt: Math.floor(PROV_NOW / 1000) - 3600, updatedAt: 6 });
  // Done long ago: past the Done column's days, still the provider's, not Connect's Archive.
  s.taskProvider.tasks.push({ id: 'p-old', text: 'Filed taxes', status: 'done', doneAt: old, updatedAt: 7 });
  const list = tasksPage(s, { state: { tasks: newTasksView('list') }, now: PROV_NOW, banners: '' });
  const row = list.slice(list.indexOf('data-id="p-paid"') - 200, list.indexOf('</div>', list.indexOf('data-action="task-status" data-id="p-paid"')));
  assert.match(row, /data-action="task-done" data-id="p-paid" checked disabled/);
  assert.match(row, /data-action="task-status" data-id="p-paid" disabled/);
  assert.match(row, /Reopen it there/);
  const view = { ...newTasksView(), drawer: 'p-paid' };
  const drawer = tasksPage(s, { state: { tasks: view }, now: PROV_NOW, banners: '' });
  const aside = drawer.slice(drawer.indexOf('<aside class="ws-task-drawer"'));
  assert.match(aside, /aria-label="Task" readonly/);
  assert.match(aside, /data-commit="task-due"[^>]*disabled/);
  assert.doesNotMatch(aside, /data-action="task-due-pick"/);
  assert.match(aside, /Reopen it there to move or edit it/);
  assert.doesNotMatch(list, /Filed taxes/, 'not in the Archive Connect can empty');
});

test('done_foot_counts_connects_own_done_tasks_and_a_synced_task_opens_by_its_key', () => {
  const s = providerSnapshot();
  s.taskProvider.tasks.push({ id: 'p-paid', text: 'Paid the bill', status: 'done', doneAt: Math.floor(PROV_NOW / 1000) - 3600, updatedAt: 6 });
  const html = tasksPage(s, { state: { tasks: newTasksView() }, now: PROV_NOW, banners: '' });
  assert.doesNotMatch(html, /data-action="task-archive-all"/, 'only the provider’s done tasks: nothing Connect can archive');
  assert.match(html, /stay in /);
  assert.match(html, /data-task="p-paid" data-provider/);
  // A drawer opened on Connect's record finds the synced row by its key.
  s.taskProvider.tasks.push({ id: 'p-new', text: 'Synced', status: 'todo', key: 'rec-1', updatedAt: 7 });
  const drawer = tasksPage(s, { state: { tasks: { ...newTasksView(), drawer: 'rec-1' } }, now: PROV_NOW, banners: '' });
  assert.match(drawer, /<aside class="ws-task-drawer"[\s\S]*>Synced<\/textarea>/);
});

test('a Teams meeting whose transcript is saved before its calendar end is not on now: no Now row, chip or Join', () => {
  const s = meetingsSnapshot();
  const onNow = { start: new Date(MEET_NOW - 10 * 60_000).toISOString(), end: new Date(MEET_NOW + 20 * 60_000).toISOString() };
  const next = s.records.find(r => r.kind === 'event' && r.id === 'ev-next');
  next.data = { ...next.data, ...onNow };
  assert.equal(meetingItems(s, MEET_NOW).find(m => m.id === 'ev-next').onNow, true, 'on now while upcoming');
  // The call ended early and Connect saved its transcript.
  s.records.push({ id: 'ev-next', kind: 'meeting', connectionId: next.connectionId, workspaceId: 'personal', source: 'graph', revision: 'r', data: { eventId: 'ev-next', title: next.data.title, ...onNow, state: 'available' } });
  const m = meetingItems(s, MEET_NOW).find(x => x.id === 'ev-next');
  assert.deepEqual([m.state, m.onNow], ['available', false]);
  const html = meetings(s, meetingsCtx({ selected: 'ev-next' }));
  assert.doesNotMatch(html.match(/<section class="ws-mtg-now-group"[^]*?<\/section>/)?.[0] || '', /data-id="ev-next"/);
  assert.doesNotMatch(rowOf(html, 'ev-next'), /ws-mtg-now/);
  assert.doesNotMatch(detailOf(html), /data-action="join"|ws-live-chip/);
});
