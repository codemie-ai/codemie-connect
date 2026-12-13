// The recorder in the top bar (spec §10): the pure model and its markup.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { recorderView } from '../workspace/recorder-model.js';
import { recorderControl, micMenu } from '../workspace/view-recorder.js';

const NOW = Date.parse('2026-12-11T09:40:00Z');
const MIN = 60_000;
const iso = ms => new Date(ms).toISOString();

function event(id, title, startMs, { teams = true } = {}) {
  return {
    id, kind: 'event', source: 'calendar:cal-main',
    data: { title, start: iso(startMs), end: iso(startMs + 30 * MIN), cancelled: false, joinUrl: teams ? `https://teams.microsoft.com/l/meetup-join/${id}` : null, isOnlineMeeting: teams },
  };
}

function state({ features = ['recording'], recorder = { state: 'idle' }, records = [], recording = {}, liveCapable } = {}) {
  return {
    snapshot: {
      features, recorder, records,
      settings: { timeZone: 'UTC', meetings: { recording: { liveCapable: liveCapable ?? true, followMute: true, readNames: true } } },
    },
    recording,
  };
}

const recording = (extra = {}) => ({ state: 'recording', stamp: '2026-12-11_100000', meetingId: 'sync', since: (NOW - 754_000) / 1000, live: { mode: 'live' }, ...extra });

test('hidden when the feature is off', () => {
  for (const recorder of [{ state: 'idle' }, { state: 'armed', at: NOW / 1000 }, { state: 'transcribing', stamp: 's', meetingId: 'sync', progress: 0.4 }]) {
    const v = recorderView(state({ features: [], recorder }), NOW);
    assert.equal(v.kind, 'hidden', recorder.state);
    assert.equal(recorderControl(v), '');
    assert.equal(micMenu(v), '');
  }
});

test('a part still recording as the feature turns off keeps its pill and Stop', () => {
  const records = [event('sync', 'Weekly sync', NOW + 20 * MIN)];
  const v = recorderView(state({ features: [], recorder: recording(), records }), NOW);
  assert.equal(v.kind, 'recording');
  assert.deepEqual(v.actions, ['stop']);
  assert.deepEqual(v.upcoming, [], 'no Join & record while off');
  assert.match(recorderControl(v), /data-action="rec-stop"/);
  assert.match(micMenu(v), /data-action="rec-stop"/);
  assert.doesNotMatch(micMenu(v), /rec-join/);
});

test('idle shows the mic menu with Join & record for upcoming Teams meetings', () => {
  const records = [event('sync', 'Weekly sync', NOW + 20 * MIN), event('lunch', 'Lunch', NOW + 60 * MIN, { teams: false }), event('past', 'Standup', NOW - 30 * MIN)];
  const v = recorderView(state({ records }), NOW);
  assert.equal(v.kind, 'idle');
  assert.equal(recorderControl(v), '', 'nothing in the centre');
  const menu = micMenu(v);
  assert.match(menu, /data-action="rec-record"[^>]*>.*Record next call/s);
  assert.match(menu, /Weekly sync/);
  assert.match(menu, /data-action="rec-join"[^>]*data-id="sync"/);
  assert.doesNotMatch(menu, /Lunch|Standup/, 'only Teams meetings still to come');
  assert.match(menu, /data-action="settings-tab"[^>]*data-tab="meetings-recording"/);
});

test('soon shows 3 min before to 4 min after', () => {
  const at = start => recorderView(state({ records: [event('sync', 'Weekly sync', start)] }), NOW);
  assert.equal(at(NOW + 3 * MIN).kind, 'soon');
  assert.equal(at(NOW - 4 * MIN).kind, 'soon');
  assert.equal(at(NOW + 3 * MIN + 1000).kind, 'idle');
  assert.equal(at(NOW - 4 * MIN - 1000).kind, 'idle');
  const v = at(NOW + 2 * MIN);
  assert.deepEqual(v.actions, ['join_record']);
  const html = recorderControl(v);
  assert.match(html, /<b>09:42<\/b> Weekly sync/);
  assert.match(html, /data-action="rec-join"[^>]*data-id="sync"/);
  assert.match(html, /Join &amp; record/);
});

test('call shows Record', () => {
  const v = recorderView(state({ recorder: { state: 'idle', call: { stamp: 's', started: NOW / 1000, title: null, people: [] } } }), NOW);
  assert.equal(v.kind, 'call');
  assert.deepEqual(v.actions, ['record']);
  const html = recorderControl(v);
  assert.match(html, /Teams call/);
  assert.match(html, /data-action="rec-record"/);
});

test('armed shows Cancel', () => {
  const v = recorderView(state({ recorder: { state: 'armed', meetingId: null, at: NOW / 1000, by: 'record' } }), NOW);
  assert.equal(v.kind, 'armed');
  assert.equal(v.label, 'Records when the call starts');
  assert.deepEqual(v.actions, ['cancel']);
  assert.match(recorderControl(v), /data-action="rec-cancel"/);
  assert.match(micMenu(v), /rec-mic-dot-green/);
  assert.match(micMenu(v), /Cancel “Record next call”/);
});

test('recording shows red clock and Stop and opens the popover', () => {
  const records = [{ id: 'sync', kind: 'meeting', data: { title: 'Weekly sync', eventId: 'sync' } }];
  const v = recorderView(state({ recorder: recording(), records, recording: { lines: [{ who: 'Anna', text: 'Morning all' }] } }), NOW);
  assert.equal(v.kind, 'recording');
  assert.equal(v.clock, '12:34');
  assert.equal(v.label, 'Weekly sync');
  assert.deepEqual(v.actions, ['stop']);
  const html = recorderControl(v);
  assert.match(html, /class="rec-pill"/);
  assert.match(html, /rec-dot-live/);
  assert.match(html, /<time[^>]*>12:34<\/time>/);
  assert.match(html, /data-action="rec-stop"/);
  assert.match(html, /<details class="ws-menu rec-pop" data-menu="rec-pop">/);
  assert.match(html, /Live<\/strong>/);
  assert.match(html, /Morning all/);
  assert.match(html, /Mute recording of my mic/);
  assert.match(html, /data-action="rec-open-meeting"[^>]*data-id="sync"/);
  assert.match(micMenu(v), /rec-mic-dot-red/);
});

test('not live-capable popover says transcript after the call', () => {
  const v = recorderView(state({ recorder: recording({ live: { mode: 'after' } }) }), NOW);
  assert.equal(v.live, 'after');
  assert.match(recorderControl(v), /Transcript after the call/);
  // Adaptive on a computer the test found too slow says the same.
  const slow = recorderView(state({ recorder: recording(), liveCapable: false }), NOW);
  assert.match(recorderControl(slow), /Transcript after the call/);
});

test('paused while sharing', () => {
  const v = recorderView(state({ recorder: recording({ live: { mode: 'paused', why: 'sharing' } }) }), NOW);
  assert.equal(v.live, 'paused');
  assert.match(recorderControl(v), /Paused while you share your screen/);
});

test('transcribing shows percent', () => {
  const records = [{ id: 'sync', kind: 'meeting', data: { title: 'Weekly sync' } }];
  const v = recorderView(state({ recorder: { state: 'transcribing', stamp: 's', meetingId: 'sync', progress: 0.62 }, records }), NOW);
  assert.equal(v.kind, 'transcribing');
  assert.equal(v.label, 'Transcribing… 62%');
  const html = recorderControl(v);
  assert.match(html, /Transcribing… <b>62%<\/b>/);
  assert.match(html, /data-action="rec-open-meeting"[^>]*data-id="sync"/);
});

test('problem opens Settings › Recording', () => {
  const recordingState = { permissions: [{ id: 'microphone', state: 'granted' }, { id: 'system_audio', state: 'denied', fix: 'Turn it on.' }], platform: 'macos' };
  const v = recorderView(state({ recorder: recording(), recording: { status: recordingState } }), NOW);
  assert.equal(v.kind, 'problem');
  const html = recorderControl(v);
  assert.match(html, /Teams audio not captured/);
  assert.match(html, /data-action="rec-problem-open"/);
  assert.match(html, /rec-pill-compact/);
  assert.match(html, /data-action="rec-stop"/, 'it still records the mic, and Stop stays');
});

// ---------------------------------------------------------------- live lines in the popover

import { createRecordingController, newRecordingView } from '../workspace/recording-settings-controller.js';

test('the popover shows the last three live lines as they come, a new part starts again', () => {
  const st = { recording: newRecordingView() };
  const ctl = createRecordingController({ state: st, snap: () => ({ features: ['recording'] }), mutate: async () => ({}), query: async () => ({}), render: async () => {}, toast: () => {}, route: () => {} });
  const say = (n, who, text) => ({ n, who, text, at: n });
  ctl.live({ meetingId: 'sync', stamp: 'a', lines: [say(0, 'You', 'one'), say(1, 'Anna', 'two')] });
  ctl.live({ meetingId: 'sync', stamp: 'a', lines: [say(2, 'You', 'three'), say(3, 'Them', 'four')] });
  assert.deepEqual(st.recording.lines.map(l => l.text), ['two', 'three', 'four']);
  // The same lines again change nothing.
  ctl.live({ meetingId: 'sync', stamp: 'a', lines: [say(3, 'Them', 'four')] });
  assert.deepEqual(st.recording.lines.map(l => l.text), ['two', 'three', 'four']);
  ctl.live({ meetingId: 'sync', stamp: 'b', lines: [say(0, 'You', 'again')] });
  assert.deepEqual(st.recording.lines.map(l => l.text), ['again']);
  const v = recorderView({ snapshot: { features: ['recording'], recorder: recording({ stamp: 'b' }), records: [], settings: {} }, recording: st.recording }, NOW);
  assert.deepEqual(v.lines.map(l => l.who), ['You']);
  assert.match(recorderControl(v), /again/);
});

test('with no live lines the popover listens, and says so when the transcript comes after', () => {
  const listening = recorderView(state({ recorder: recording() }), NOW);
  assert.match(recorderControl(listening), /Listening…/);
  assert.doesNotMatch(recorderControl(recorderView(state({ recorder: recording({ live: { mode: 'after' } }), recording: { lines: [{ who: 'You', text: 'stale' }] } }), NOW)), /stale|Listening/);
});

test('the popover’s lines draw for any view, even one that isn’t recording yet', async () => {
  const { popLines } = await import('../workspace/view-recorder.js');
  assert.doesNotThrow(() => popLines({ kind: 'idle' }));
  assert.match(popLines({ kind: 'idle' }), /Listening…/);
});
