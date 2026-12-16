// Set up recording (spec §10), the plugin's removal and the popover's mute.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { setupSheet } from '../workspace/view-recording-setup.js';
import { recordingPanel } from '../workspace/view-settings-meetings.js';
import { createRecordingController, newRecordingView } from '../workspace/recording-settings-controller.js';
import { removeBody } from '../workspace/settings-plugins.js';
import { createStore, REBASE_SAFE } from '../workspace/store.js';
import { healthPanel } from '../workspace/codemie/view-health.js';
import { createRunLog } from '../workspace/codemie/run-log.js';

const STATUS = JSON.parse(readFileSync(new URL('./fixtures/contract/recording-setup-status.json', import.meta.url)));
const clone = x => JSON.parse(JSON.stringify(x));

function snapshot({ background = true, launchAtLogin = false, features = ['recording'] } = {}) {
  return {
    features, recorder: { state: 'idle' }, records: [], jobs: [],
    settings: { timeZone: 'UTC', background, launchAtLogin, meetings: { recording: { calendar: 'ask', otherCalls: 'ask', live: 'adaptive', readNames: true, both: 'combined', keepAudio: false, liveCapable: null } } },
  };
}

function harness({ s = snapshot(), status = clone(STATUS), answers = {}, now = () => 0, prefs = memoryPrefs() } = {}) {
  const calls = { mutate: [], query: [], render: 0, toasts: [], routes: [], patched: [] };
  const state = { recording: newRecordingView() };
  const answer = (op, data) => (typeof answers[op] === 'function' ? answers[op](data) : answers[op] ?? {});
  const ctl = createRecordingController({
    state, snap: () => s, now, prefs,
    mutate: async (op, data) => { calls.mutate.push([op, data]); return answer(op, data); },
    query: async (op, data) => { calls.query.push([op, data]); return op === 'recording_setup_status' ? (typeof status === 'function' ? status() : status) : answer(op, data); },
    render: async () => { calls.render++; }, toast: (m, tone) => calls.toasts.push([m, tone]), route: async (...a) => { calls.routes.push(a); },
    patch: models => { calls.patched.push(models); return true; },
  });
  return { ctl, state, calls, s, status, prefs };
}

function memoryPrefs() {
  const store = new Map();
  return { get: k => store.get(k), set: (k, v) => store.set(k, v) };
}

const CM = { busy: {}, health: null, errors: {}, config: {} };

test('macOS lists three permissions, Windows one', () => {
  const view = { ...newRecordingView().setup, open: true, step: 0 };
  const mac = setupSheet(view, { ...STATUS, platform: 'macos' }, snapshot());
  assert.match(mac, /Microphone/);
  assert.match(mac, /Call audio/);
  assert.match(mac, /What others say in your calls\. macOS calls it System Audio Recording\./);
  assert.match(mac, /Microphone and call audio/, 'the rail');
  assert.doesNotMatch(mac, /Teams audio|Teams’ audio/);
  assert.match(mac, /Accessibility/);
  assert.equal((mac.match(/rec-sheet-perm"/g) || []).length, 3);
  const win = setupSheet(view, { ...STATUS, platform: 'windows', permissions: [STATUS.permissions[0]] }, snapshot());
  assert.equal((win.match(/rec-sheet-perm"/g) || []).length, 1);
  assert.match(win, /Let desktop apps access your microphone/);
  assert.match(win, /<strong>Call audio<\/strong><span>Needs no permission\. Connect records what this PC plays/);
  assert.doesNotMatch(win, /Accessibility/);
  // Call audio on a Mac: only sound confirms it, so it isn't shown as allowed.
  assert.match(mac, /data-perm="system_audio"[\s\S]*?Allow|Not confirmed/);
});

test('the summary says where to record any call, and an old Mac names no Teams', () => {
  const done = setupSheet({ ...newRecordingView().setup, open: true, step: 4 }, { ...STATUS, platform: 'macos' }, snapshot());
  assert.match(done, /Record any call from the Record button at the top right, or Join &amp; record when a Teams meeting starts\./);
  assert.doesNotMatch(done, /mic button/);
  const old = setupSheet({ ...newRecordingView().setup, open: true, step: 0 }, { ...STATUS, platform: 'macos', supported: false }, snapshot());
  assert.match(old, /Call audio can be recorded only on newer systems/);
  assert.doesNotMatch(old, /Teams/);
});

test('model download shows progress and resumes', async () => {
  const status = clone(STATUS);
  status.models[0].have = 357_000_000;
  status.models[0].state = { state: 'partial', bytes: 357_000_000 };
  status.models[0].download = { done: 357_000_000, total: status.models[0].bytes, running: true, error: null };
  const view = { ...newRecordingView().setup, open: true, step: 1 };
  const html = setupSheet(view, status, snapshot());
  assert.match(html, /style="width:50%"/);
  assert.match(html, /340 of 681 MB/);
  // Stopped part way: Download resumes it.
  status.models[0].download = { done: 357_000_000, total: status.models[0].bytes, running: false, error: 'The download stopped.' };
  const stopped = setupSheet(view, status, snapshot());
  assert.match(stopped, /Resume/);
  assert.match(stopped, /The download stopped\./);
  const h = harness({ status });
  await h.ctl.handle('rec-model-download', { dataset: { id: 'parakeet-tdt-0.6b-v3' } });
  assert.deepEqual(h.calls.mutate[0], ['recording_model_download', { id: 'parakeet-tdt-0.6b-v3' }]);
});

test('try it sets live-capable', async () => {
  const h = harness({ answers: { recording_test: { text: '', rtf: 0.08, liveCapable: true } } });
  h.state.recording.setup = { ...h.state.recording.setup, open: true, step: 2 };
  await h.ctl.handle('rec-setup-test', {});
  assert.deepEqual(h.calls.mutate[0], ['recording_test', {}]);
  assert.equal(h.state.recording.setup.test.state, 'done');
  const html = setupSheet(h.state.recording.setup, STATUS, h.s);
  assert.match(html, /Fast enough for live transcription/);
  assert.match(html, /0\.08× real time/);
  const slow = harness({ answers: { recording_test: { text: '', rtf: 0.4, liveCapable: false } } });
  await slow.ctl.handle('rec-setup-test', {});
  assert.match(setupSheet({ ...slow.state.recording.setup, open: true, step: 2 }, STATUS, slow.s), /Transcript after the call/);
});

test('old macOS says 14.2 or later', () => {
  const html = setupSheet({ ...newRecordingView().setup, open: true, step: 0 }, { ...STATUS, supported: false, note: 'Recording needs macOS 14.2 or later.' }, snapshot());
  assert.match(html, /Recording needs macOS 14\.2 or later/);
  assert.doesNotMatch(html, /data-action="rec-setup-next"/);
});

test('removing the plugin asks to remove the speech models', () => {
  const plain = removeBody('Knowledge');
  assert.doesNotMatch(plain, /speech models/);
  const html = removeBody('Meeting Recorder', { speechModels: '0.8 GB' });
  assert.match(html, /name="removeModels"/);
  assert.match(html, /Also remove the speech models \(0\.8 GB\)/);
  // A part recording as the feature turns off closes; its pass waits for the feature (B-I1).
  assert.match(html, /A call being recorded stops\. Its transcript is made when meeting recording is on again\./);
  assert.doesNotMatch(plain, /being recorded/);
});

test('keep running step ticks background and open at login, and saves them through mutate', async () => {
  const h = harness({ s: snapshot({ background: false, launchAtLogin: false }) });
  await h.ctl.setUp();
  assert.equal(h.state.recording.setup.open, true);
  h.state.recording.setup.step = 3;
  assert.deepEqual(h.state.recording.setup.keep, { background: true, launchAtLogin: true });
  const html = setupSheet(h.state.recording.setup, STATUS, h.s);
  assert.match(html, /data-action="rec-setup-keep" data-key="background" checked/);
  assert.match(html, /data-action="rec-setup-keep" data-key="launchAtLogin" checked/);
  await h.ctl.handle('rec-setup-next', {});
  assert.deepEqual(h.calls.mutate.at(-1), ['settings_update', { background: true, launchAtLogin: true }]);
  assert.equal(h.state.recording.setup.step, 4);
});

test('settings warn when background is off', () => {
  const html = recordingPanel(snapshot({ background: false }), { status: STATUS });
  assert.match(html, /Calls are caught only while the Connect window is open/);
  assert.match(html, /data-action="rec-keep-running"/);
  assert.doesNotMatch(recordingPanel(snapshot({ background: true }), { status: STATUS }), /Calls are caught only while/);
});

test('popover mute toggles manual mute', async () => {
  const h = harness();
  await h.ctl.handle('rec-mute', { checked: true });
  await h.ctl.handle('rec-mute', { checked: false });
  assert.deepEqual(h.calls.mutate, [['recording_act', { action: 'mute', on: true }], ['recording_act', { action: 'mute', on: false }]]);
  assert.equal(h.state.recording.muted, false);
});

test('the sheet opens once, when the feature first turns on', () => {
  const store = new Map();
  const h = harness();
  const prefs = { get: k => store.get(k), set: (k, v) => store.set(k, v) };
  assert.equal(h.ctl.maybeSetUp(snapshot({ features: [] }), prefs), false);
  assert.equal(h.ctl.maybeSetUp(snapshot(), prefs), true);
  assert.equal(h.state.recording.setup.open, true);
  h.state.recording.setup.open = false;
  assert.equal(h.ctl.maybeSetUp(snapshot(), prefs), false, 'not again');
});

// ---------------------------------------------------------------- fix round 1

test('a status change after focus shows in Health', async () => {
  let t = 100_000;
  const status = clone(STATUS);
  const h = harness({ status, now: () => t });
  assert.equal(await h.ctl.refresh(), true);
  assert.match(healthPanel(CM, createRunLog(), { recording: h.state.recording.status }), /Accessibility/);
  // Allowed in System Settings, then back to Connect: read again, at most once per 5 s.
  status.permissions = status.permissions.map(p => ({ ...p, state: 'granted' }));
  t += 2000;
  assert.equal(await h.ctl.refresh(), false, 'not again within 5 s');
  t += 4000;
  assert.equal(await h.ctl.refresh(), true);
  assert.doesNotMatch(healthPanel(CM, createRunLog(), { recording: h.state.recording.status }), /Meeting recording/);
});

test('a failed status read is tried again', async () => {
  let fail = true;
  const h = harness({ status: () => { if (fail) throw new Error('Connect couldn’t read the permissions.'); return clone(STATUS); } });
  assert.equal(await h.ctl.refresh(), false);
  assert.equal(h.state.recording.error, 'Connect couldn’t read the permissions.');
  fail = false;
  assert.equal(await h.ctl.refresh(), true, 'no 5 s wait after a failure');
  assert.equal(h.state.recording.error, null);
});

test('a sync during Try it still saves the result', async () => {
  assert.ok(REBASE_SAFE.has('recording_test'));
  let revision = 1;
  const sent = [];
  const store = createStore(async (_, { request: r }) => {
    if (r.op === 'snapshot') return { snapshot: { revision, settings: { activeWorkspace: 'personal' } } };
    if (r.op === 'revision') return { revision };
    sent.push(r);
    if (sent.length === 1) {
      revision = 2;
      throw { code: 'stale_view' };
    }
    return { text: '', rtf: 0.08, liveCapable: true };
  });
  await store.refresh();
  const out = await store.mutate('recording_test', {});
  assert.equal(out.liveCapable, true);
  assert.equal(sent.length, 2);
  assert.equal(sent[1].operationId, sent[0].operationId, 'the same write: native saves what it measured');
  assert.equal(sent[1].expectedRevision, 2);
});

test('setup waits for the status before it asks anything', async () => {
  const view = { ...newRecordingView().setup, open: true, step: 0 };
  const html = setupSheet(view, null, snapshot());
  assert.match(html, /Reading the permissions/);
  assert.doesNotMatch(html, /data-action="rec-perm"/);
  assert.match(html, /data-action="rec-setup-next"[^>]*disabled/);
  const failed = setupSheet(view, null, snapshot(), 'Connect couldn’t read the permissions.');
  assert.match(failed, /Connect couldn’t read the permissions\./);
  assert.match(failed, /data-action="rec-perm-check"/);
  const h = harness();
  await h.ctl.handle('rec-perm', { dataset: {} });
  assert.deepEqual(h.calls.query, [], 'no permission without its id');
});

test('Set up from Plugins counts as the once', async () => {
  const h = harness();
  await h.ctl.setUp();
  h.state.recording.setup.step = 2;
  assert.equal(h.ctl.maybeSetUp(snapshot()), false);
  assert.equal(h.state.recording.setup.step, 2, 'the step stays');
});

test('removing the speech models says when it failed', async () => {
  const h = harness({ answers: { recording_model_remove: data => { if (data.id === 'sortformer-4spk-v2') throw new Error('The file is in use.'); return { removed: true }; } } });
  await h.ctl.load();
  await h.ctl.featureRemoved({ removeModels: true });
  // Each through mutate, as Settings › Recording's Remove: a write, queued with the others.
  assert.deepEqual(h.calls.mutate.filter(([op]) => op === 'recording_model_remove').map(([, d]) => d.id), ['parakeet-tdt-0.6b-v3', 'sortformer-4spk-v2']);
  assert.deepEqual(h.calls.query.filter(([op]) => op === 'recording_model_remove'), [], 'never as a read');
  assert.deepEqual(h.calls.toasts.at(-1), ['Connect couldn’t remove the speech models: The file is in use.', 'error']);
  const ok = harness();
  await ok.ctl.featureRemoved({ removeModels: true });
  assert.deepEqual(ok.calls.toasts.at(-1), ['The speech models are removed.', 'success']);
});

test('a download’s progress updates in place, and a failed read keeps polling', async () => {
  const timers = [];
  const realTimeout = globalThis.setTimeout;
  globalThis.setTimeout = fn => { timers.push(fn); return timers.length; };
  try {
    const running = clone(STATUS);
    running.models[0].download = { done: 100, total: running.models[0].bytes, running: true, error: null };
    let reads = 0;
    const h = harness({ status: () => { reads++; if (reads === 2) throw new Error('offline'); return running; } });
    await h.ctl.load();
    await timers.shift()();
    assert.equal(timers.length, 1, 'a failed read polls again');
    running.models[0].download.done = 200;
    const renders = h.calls.render;
    await timers.shift()();
    assert.equal(h.calls.patched.length, 1, 'progress patched in place');
    assert.equal(h.calls.render, renders, 'no whole-page redraw for progress');
  } finally {
    globalThis.setTimeout = realTimeout;
  }
});

test('model sizes come from the status', () => {
  const status = clone(STATUS);
  status.models[0].bytes = 2_000_000_000;
  const html = setupSheet({ ...newRecordingView().setup, open: true, step: 1 }, status, snapshot());
  assert.match(html, /about 2\.0 GB/);
  assert.match(recordingPanel(snapshot(), { status }), /Download · 1\.9 GB/);
});
