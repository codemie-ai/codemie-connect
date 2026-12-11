// Set up recording (spec §10), the plugin's removal and the popover's mute.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { setupSheet } from '../workspace/view-recording-setup.js';
import { recordingPanel } from '../workspace/view-settings-meetings.js';
import { createRecordingController, newRecordingView } from '../workspace/recording-settings-controller.js';
import { removeBody } from '../workspace/settings-plugins.js';

const STATUS = JSON.parse(readFileSync(new URL('./fixtures/contract/recording-setup-status.json', import.meta.url)));
const clone = x => JSON.parse(JSON.stringify(x));

function snapshot({ background = true, launchAtLogin = false, features = ['recording'] } = {}) {
  return {
    features, recorder: { state: 'idle' }, records: [], jobs: [],
    settings: { timeZone: 'UTC', background, launchAtLogin, meetings: { recording: { calendar: 'ask', otherCalls: 'ask', live: 'adaptive', readNames: true, both: 'combined', keepAudio: false, liveCapable: null } } },
  };
}

function harness({ s = snapshot(), status = clone(STATUS), answers = {} } = {}) {
  const calls = { mutate: [], query: [], render: 0, toasts: [], routes: [] };
  const state = { recording: newRecordingView() };
  const ctl = createRecordingController({
    state, snap: () => s,
    mutate: async (op, data) => { calls.mutate.push([op, data]); return typeof answers[op] === 'function' ? answers[op](data) : answers[op] ?? {}; },
    query: async (op, data) => { calls.query.push([op, data]); return op === 'recording_setup_status' ? status : answers[op] ?? {}; },
    render: async () => { calls.render++; }, toast: (m, tone) => calls.toasts.push([m, tone]), route: async (...a) => { calls.routes.push(a); },
  });
  return { ctl, state, calls, s, status };
}

test('macOS lists three permissions, Windows one', () => {
  const view = { ...newRecordingView().setup, open: true, step: 0 };
  const mac = setupSheet(view, { ...STATUS, platform: 'macos' }, snapshot());
  assert.match(mac, /Microphone/);
  assert.match(mac, /Teams audio/);
  assert.match(mac, /Accessibility/);
  assert.equal((mac.match(/rec-sheet-perm"/g) || []).length, 3);
  const win = setupSheet(view, { ...STATUS, platform: 'windows', permissions: [STATUS.permissions[0]] }, snapshot());
  assert.equal((win.match(/rec-sheet-perm"/g) || []).length, 1);
  assert.match(win, /Let desktop apps access your microphone/);
  assert.doesNotMatch(win, /Accessibility/);
  // Teams audio on a Mac: only sound confirms it, so it isn't shown as allowed.
  assert.match(mac, /data-perm="system_audio"[\s\S]*?Allow|Not confirmed/);
});

test('model download shows progress and resumes', async () => {
  const status = clone(STATUS);
  status.models[0].have = 357_000_000;
  status.models[0].state = { state: 'partial', bytes: 357_000_000 };
  status.models[0].download = { done: 357_000_000, total: status.models[0].bytes, running: true, error: null };
  const view = { ...newRecordingView().setup, open: true, step: 1 };
  const html = setupSheet(view, status, snapshot());
  assert.match(html, /style="width:50%"/);
  assert.match(html, /357 of 714 MB/);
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
  const html = removeBody('Meeting Recorder', { speechModels: true });
  assert.match(html, /name="removeModels"/);
  assert.match(html, /Also remove the speech models \(0\.8 GB\)/);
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
