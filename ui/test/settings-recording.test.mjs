// Settings › Meetings › Recording (spec §10): every section and its defaults, saving through
// mutate, the names reader's cost and the models' credit.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { recordingPanel } from '../workspace/view-settings-meetings.js';
import { settings } from '../workspace/view-settings.js';
import { createRecordingController, newRecordingView } from '../workspace/recording-settings-controller.js';

const STATUS = JSON.parse(readFileSync(new URL('./fixtures/contract/recording-setup-status.json', import.meta.url)));
const DEFAULTS = { calendar: 'ask', otherCalls: 'ask', remindTell: true, followMute: true, readNames: true, live: 'adaptive', aec: true, both: 'combined', waitTeamsMin: 15, keepAudio: false, liveCapable: null };

function snapshot(features = ['recording'], recording = DEFAULTS) {
  return {
    features, recorder: { state: 'idle' }, records: [], jobs: [], workspaces: [{ id: 'personal', name: 'Personal' }],
    installedPlugins: [],
    settings: { activeWorkspace: 'personal', timeZone: 'UTC', background: true, launchAtLogin: true, meetings: { recording } },
  };
}

const selected = (html, label) => new RegExp(`aria-label="${label}"[^>]*>[\\s\\S]*?<option value="([^"]*)" selected`).exec(html)?.[1];

test('every section and default of spec §10', () => {
  const html = recordingPanel(snapshot(), { status: STATUS, plugin: { name: 'Meeting Recorder', version: '1.0.0' } });
  for (const section of ['Status', 'When to record', 'During a call', 'Transcription', 'Teams transcript and recording', 'Storage']) {
    assert.match(html, new RegExp(`class="ws-card-title">[\\s\\S]{0,600}?</span>${section}</h2>`), section);
  }
  assert.match(html, /On · from Meeting Recorder 1\.0\.0/);
  assert.match(html, /Permissions/);
  assert.match(html, /Microphone/);
  assert.match(html, /Call audio/);
  assert.match(html, /What others say in your calls\. macOS calls it System Audio Recording\./);
  assert.doesNotMatch(html, /Teams audio|What others say in Teams/);
  assert.match(html, /couldn’t confirm|Not confirmed/, 'System Audio Recording isn’t shown as allowed');
  assert.equal(selected(html, 'Calendar Teams meetings'), 'ask');
  assert.equal(selected(html, 'Other Teams calls'), 'ask');
  assert.doesNotMatch(html.slice(html.indexOf('aria-label="Other Teams calls"'), html.indexOf('</select>', html.indexOf('aria-label="Other Teams calls"'))), /always/, 'other calls are never always');
  assert.match(html, /data-key="remindTell"[^>]*checked|checked[^>]*data-key="remindTell"/);
  assert.match(html, /data-key="followMute"[^>]*checked|checked[^>]*data-key="followMute"/);
  assert.match(html, /data-key="readNames"[^>]*checked|checked[^>]*data-key="readNames"/);
  assert.equal(selected(html, 'Live transcript'), 'adaptive');
  assert.match(html, /Speech models/);
  assert.match(html, /Download · 0\.7 GB/);
  assert.match(html, /data-key="aec"[^>]*checked|checked[^>]*data-key="aec"/);
  assert.equal(selected(html, 'When both exist'), 'combined');
  assert.equal(selected(html, 'Wait for a Teams transcript'), '15');
  assert.doesNotMatch(html, /data-key="keepAudio"[^>]*checked|checked[^>]*data-key="keepAudio"/, 'Keep audio files is off');
  assert.match(html, /Where recordings live/);
  assert.doesNotMatch(html, /Echo\b(?! cancellation)/, 'says CodeMie Connect, never Echo');
});

test('the page is in the Meetings group only while the feature is on', () => {
  const ctx = { state: { settingsTab: 'meetings-recording', recording: newRecordingView() }, auth: {}, now: 0 };
  const on = settings(snapshot(), ctx);
  assert.match(on, /data-tab="meetings-transcripts"[\s\S]*data-tab="meetings-recording"[\s\S]*data-tab="meetings-templates"/);
  assert.match(on, /<h1[^>]*>Recording<\/h1>|>Recording<\/h[12]>/);
  const off = settings(snapshot([]), { ...ctx, state: { ...ctx.state, settingsTab: 'general' } });
  assert.doesNotMatch(off, /meetings-recording/);
  // The plugin went while the page was open: Transcripts & folders shows instead.
  const gone = settings(snapshot([]), ctx);
  assert.doesNotMatch(gone, /meetings-recording|Name speakers from the Teams window/);
});

test('changes save through mutate', async () => {
  const calls = [];
  const s = snapshot();
  const ctl = createRecordingController({
    state: { recording: newRecordingView() }, snap: () => s,
    mutate: async (op, data) => { calls.push([op, data]); return { saved: true }; },
    query: async () => STATUS, render: async () => {}, toast: () => {}, route: async () => {},
  });
  await ctl.handle('rec-set', { dataset: { key: 'calendar' }, value: 'always' });
  await ctl.handle('rec-set', { dataset: { key: 'waitTeamsMin' }, value: '30' });
  await ctl.handle('rec-set', { dataset: { key: 'keepAudio' }, checked: true, type: 'checkbox' });
  assert.deepEqual(calls, [
    ['recording_settings_save', { calendar: 'always' }],
    ['recording_settings_save', { waitTeamsMin: 30 }],
    ['recording_settings_save', { keepAudio: true }],
  ]);
});

test('no Language control: the speech model detects the language itself', () => {
  const html = recordingPanel(snapshot(), { status: STATUS });
  assert.doesNotMatch(html, /data-key="languages"|Detect automatically/);
});

test('the names reader shows its cost note', () => {
  const html = recordingPanel(snapshot(), { status: STATUS });
  assert.match(html, /Name speakers from the Teams window/);
  assert.match(html, /about 2% of one core/);
});

test('a Parakeet attribution line', () => {
  const html = recordingPanel(snapshot(), { status: STATUS });
  assert.match(html, /class="rec-attrib">Parakeet TDT 0\.6B v3 by NVIDIA, CC-BY-4\.0/);
});
