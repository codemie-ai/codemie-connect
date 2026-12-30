// The recorder in the top bar (spec §10): the pure model and its markup.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { recorderView } from '../workspace/recorder-model.js';
import { recorderControl, micMenu, chooseBody, CHOOSE_TITLE } from '../workspace/view-recorder.js';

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

/** The button's summary, and its menu's panel. */
const summaryOf = html => html.match(/<summary[^]*?<\/summary>/)?.[0] || '';
const panelOf = html => html.match(/<div class="ws-menu-panel rec-mic-panel"[^]*$/)?.[0] || '';

test('idle shows a labelled Record button: Record now, Record next Teams call, the Teams meetings, settings', () => {
  const records = [event('sync', 'Weekly sync', NOW + 20 * MIN), event('lunch', 'Lunch', NOW + 60 * MIN, { teams: false }), event('past', 'Standup', NOW - 30 * MIN)];
  const v = recorderView(state({ records }), NOW);
  assert.equal(v.kind, 'idle');
  assert.equal(recorderControl(v), '', 'nothing in the centre');
  const menu = micMenu(v);
  const summary = summaryOf(menu);
  assert.match(summary, /rec-mic-label/);
  assert.match(summary, /rec-dot-red/, 'a red dot');
  assert.match(summary, /<span>Record<\/span>/, 'the word Record shows');
  const panel = panelOf(menu);
  assert.match(panel, /data-action="rec-record-any"[^>]*>[^]*Record now[^]*Any call, or a meeting in the room/);
  assert.match(panel, /data-action="rec-record"[^>]*>[^]*Record next Teams call/);
  assert.match(panel, /Weekly sync/);
  assert.match(panel, /data-action="rec-join"[^>]*data-id="sync"/);
  assert.doesNotMatch(panel, /Lunch|Standup/, 'only Teams meetings still to come');
  assert.match(panel, /data-action="settings-tab"[^>]*data-tab="meetings-recording"/);
  const at = [panel.indexOf('rec-record-any'), panel.indexOf('"rec-record"'), panel.indexOf('Weekly sync'), panel.indexOf('Recording settings')];
  assert.ok(at.every(i => i > 0) && at[0] < at[1] && at[1] < at[2] && at[2] < at[3], `in order: ${at}`);
  assert.doesNotMatch(menu, /Record next call</, 'the old wording is gone');
});

test('leave with a Teams link is no meeting to record: nothing soon, nothing upcoming', () => {
  const leave = event('leave', 'Vacation', NOW + 2 * MIN);
  leave.data.showAs = 'oof';
  const v = recorderView(state({ records: [leave] }), NOW);
  assert.equal(v.kind, 'idle');
  assert.deepEqual(v.upcoming, []);
});

test('the labelled Record button shows whenever nothing records or waits: soon, a Teams call, transcribing', () => {
  const soon = recorderView(state({ records: [event('sync', 'Weekly sync', NOW + 2 * MIN)] }), NOW);
  const call = recorderView(state({ recorder: { state: 'idle', call: { stamp: 's', started: NOW / 1000, title: null, people: [] } } }), NOW);
  const busy = recorderView(state({ recorder: { state: 'transcribing', stamp: 's', meetingId: 'sync', progress: 0.4 } }), NOW);
  for (const v of [soon, call, busy]) {
    const menu = micMenu(v);
    assert.match(summaryOf(menu), /<span>Record<\/span>/, v.kind);
    assert.match(panelOf(menu), /data-action="rec-record-any"/, v.kind);
  }
});

/** The recorder's states as native writes them (`recording::tests::contract_fixture_recorder_states`). */
const NATIVE = JSON.parse(readFileSync(new URL('./fixtures/contract/recorder-states.json', import.meta.url), 'utf8'));

test('during a Teams call the menu offers Record this call, not Record next Teams call, as the tray does', () => {
  const inCall = NATIVE.filter(r => r.call);
  assert.deepEqual(inCall.map(r => r.state), ['idle', 'transcribing'], 'native: idle in a call, and a part transcribing in one');
  const [call, busy] = inCall.map(recorder => recorderView(state({ recorder }), NOW));
  assert.deepEqual([call.kind, busy.kind], ['call', 'transcribing']);
  for (const v of [call, busy]) {
    const menu = micMenu(v);
    const panel = panelOf(menu);
    assert.match(panel, /data-action="rec-record"[^>]*>[^]*Record this call/, v.kind);
    assert.doesNotMatch(menu, /Record next Teams call/, v.kind);
    assert.match(panel, /data-action="rec-record-any"[^>]*>[^]*Record now/, `${v.kind}: Record now records that call`);
    assert.doesNotMatch(summaryOf(menu), /next Teams call/, v.kind);
  }
  // With no call on, transcribing keeps Record next Teams call.
  const free = micMenu(recorderView(state({ recorder: NATIVE.find(r => r.state === 'transcribing' && !r.call) }), NOW));
  assert.match(panelOf(free), /data-action="rec-record"[^>]*>[^]*Record next Teams call/);
  assert.doesNotMatch(free, /Record this call/);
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
  const menu = micMenu(v);
  assert.match(menu, /rec-mic-dot-green/);
  assert.doesNotMatch(summaryOf(menu), /<span>Record<\/span>/, 'the icon, not the label');
  assert.match(menu, /data-action="rec-cancel"[^>]*>[^]*Cancel “Record next Teams call”/);
  assert.doesNotMatch(menu, /rec-record-any/);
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
  const menu = micMenu(v);
  assert.match(menu, /rec-mic-dot-red/);
  assert.doesNotMatch(summaryOf(menu), /<span>Record<\/span>/, 'the icon with its red dot, not the label');
  assert.match(menu, /data-action="rec-stop"[^>]*>[^]*Stop recording/);
  assert.doesNotMatch(menu, /rec-record-any/);
});

// ---------------------------------------------------------------- the one-time hint

const HINT = 'New: record any call from here: Zoom, Google Meet, Teams.';

test('the hint shows under the labelled Record button while it is wanted, with Got it', () => {
  const idle = recorderView(state(), NOW);
  const html = micMenu({ ...idle, hint: true });
  assert.ok(html.includes(HINT));
  assert.match(html, /<div class="rec-hint" role="note">[^]*data-action="rec-hint-dismiss"[^>]*>[^]*Got it/);
  assert.ok(html.indexOf('</details>') < html.indexOf(HINT), 'under the button, outside its menu');
  assert.ok(!micMenu({ ...idle, hint: false }).includes(HINT), 'not once the flag is set');
  assert.ok(!micMenu(idle).includes(HINT));
  // Not while the button is the icon: armed or recording.
  for (const recorder of [{ state: 'armed', meetingId: null, at: NOW / 1000, by: 'record' }, recording()]) {
    assert.ok(!micMenu({ ...recorderView(state({ recorder }), NOW), hint: true }).includes(HINT), recorder.state);
  }
  // Nothing at all with the feature off.
  assert.equal(micMenu({ ...recorderView(state({ features: [] }), NOW), hint: true }), '');
});

test('not live-capable popover says transcript after the call', () => {
  const v = recorderView(state({ recorder: recording({ live: { mode: 'after' } }) }), NOW);
  assert.equal(v.live, 'after');
  assert.match(recorderControl(v), /Transcript after the call/);
  // Adaptive on a computer the test found too slow says the same.
  const slow = recorderView(state({ recorder: recording(), liveCapable: false }), NOW);
  assert.match(recorderControl(slow), /Transcript after the call/);
  // "During the call" is live whatever the speed test found.
  const during = state({ recorder: recording(), liveCapable: false });
  during.snapshot.settings.meetings.recording.live = 'during';
  assert.equal(recorderView(during, NOW).live, 'live');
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

/** A recording controller over fakes: `calls` records its writes, renders and choosers asked,
 *  `saved` its prefs; `answers` are native's answers to the writes, in turn (else `{}`). */
function recHarness(saved = {}, answers = []) {
  const calls = { mutate: [], render: 0, asked: [] };
  const prefs = { get: key => saved[key] || '', set: (key, value) => { saved[key] = value; } };
  const ctl = createRecordingController({
    state: { recording: newRecordingView() }, snap: () => ({ features: ['recording'] }),
    mutate: async (op, data) => { calls.mutate.push([op, data]); return answers.shift() || {}; }, query: async () => ({}),
    render: async () => { calls.render++; }, toast: () => {}, route: () => {}, prefs,
    ask: choose => calls.asked.push(choose),
  });
  return { ctl, calls, saved };
}

const choose = { call: 'Zoom call', meetings: [{ id: 'sync', title: 'Weekly <sync>', start: Date.parse('2026-12-11T10:00:00Z') / 1000, end: Date.parse('2026-12-11T10:30:00Z') / 1000 }] };

test('Record that can’t tell which call this is asks, and the pick records', async () => {
  const { ctl, calls } = recHarness({}, [{ recorder: { state: 'idle' }, choose }]);
  await ctl.handle('rec-record-any', { dataset: {} });
  assert.deepEqual(calls.asked, [choose], 'the chooser opens with native’s choice');
  let closed = 0;
  const inDialog = dataset => ({ dataset, closest: sel => (sel === 'dialog' ? { close: () => { closed++; } } : null) });
  await ctl.handle('rec-choose', inDialog({ id: 'sync' }));
  await ctl.handle('rec-choose', inDialog({ new: '1' }));
  assert.equal(closed, 2, 'each pick closes the chooser');
  assert.deepEqual(calls.mutate, [
    ['recording_act', { action: 'record_any' }],
    ['recording_act', { action: 'record_any', meetingId: 'sync' }],
    ['recording_act', { action: 'record_any', asNew: true }],
  ]);
  assert.equal(calls.asked.length, 1, 'a pick that records asks nothing more');
});

test('the tray’s Record that can’t tell opens the chooser in the window', () => {
  const { ctl, calls } = recHarness();
  ctl.choose(choose);
  ctl.choose(null);
  ctl.choose({ call: 'Call' });
  assert.deepEqual(calls.asked, [choose], 'only a choice with its meetings');
});

test('the chooser offers the meetings on now, then a new call named as it will be saved', () => {
  const html = chooseBody(choose, 'UTC');
  const options = [...html.matchAll(/<button[^>]*data-action="rec-choose"[^>]*>[^]*?<\/button>/g)].map(m => m[0]);
  assert.equal(options.length, 2);
  assert.match(options[0], /data-id="sync"/);
  assert.match(options[0], /Weekly &lt;sync&gt;/, 'the title is escaped');
  assert.match(options[0], /10:00–10:30 · on your calendar/);
  assert.match(options[1], /data-new="1"/);
  assert.match(options[1], /A new call[^]*Saved as “Zoom call”, a meeting of its own/);
  assert.ok(html.includes(`aria-label="${CHOOSE_TITLE}"`), html);
  assert.match(chooseBody({ meetings: [] }), /Saved as “Call”/, 'a new call is always offered');
  // Native's own answer (written by the recorder's Rust test).
  const native = JSON.parse(readFileSync(new URL('./fixtures/contract/recording-choose.json', import.meta.url), 'utf8'));
  assert.equal(native.recorder.state, 'idle', 'nothing started');
  const real = chooseBody(native.choose, 'UTC');
  assert.match(real, /data-id="sync"[^]*Weekly sync[^]*10:00–10:30 · on your calendar/);
  assert.match(real, /Saved as “Zoom call”/);
});

test('Record now asks native to record any call, as Record asks for the next Teams call', async () => {
  const { ctl, calls } = recHarness();
  await ctl.handle('rec-record-any', { dataset: {} });
  await ctl.handle('rec-record', { dataset: {} });
  assert.deepEqual(calls.mutate, [['recording_act', { action: 'record_any' }], ['recording_act', { action: 'record' }]]);
});

test('the hint is wanted until Got it, then never again', async () => {
  const { ctl, calls, saved } = recHarness();
  assert.equal(ctl.hint(), true);
  await ctl.handle('rec-hint-dismiss', { dataset: {} });
  assert.equal(saved['codemie.recording.hint'], '1');
  assert.equal(ctl.hint(), false);
  assert.equal(calls.render, 1, 'the top bar draws without it');
  assert.deepEqual(calls.mutate, [], 'a preference only');
  assert.equal(recHarness({ 'codemie.recording.hint': '1' }).ctl.hint(), false, 'a later start keeps it gone');
});

test('the hint waits while the Set up recording sheet is open, without counting as seen', async () => {
  const { ctl, saved } = recHarness();
  await ctl.setUp();
  assert.equal(ctl.hint(), false, 'not over the sheet');
  await ctl.handle('rec-setup-close', { dataset: {} });
  assert.equal(ctl.hint(), true, 'back once the sheet closes');
  assert.equal(saved['codemie.recording.hint'], undefined, 'still to be seen');
});

test('opening the Record menu counts as seeing the hint', () => {
  const { ctl, saved } = recHarness();
  assert.equal(ctl.menuOpened(), true, 'the first opening sets the flag');
  assert.equal(saved['codemie.recording.hint'], '1');
  assert.equal(ctl.hint(), false);
  assert.equal(ctl.menuOpened(), false, 'later openings change nothing');
});

test('the popover’s lines draw for any view, even one that isn’t recording yet', async () => {
  const { popLines } = await import('../workspace/view-recorder.js');
  assert.doesNotThrow(() => popLines({ kind: 'idle' }));
  assert.match(popLines({ kind: 'idle' }), /Listening…/);
});

// ---------------------------------------------------------------- Record now's any call

test('a Record now part speaks of the call, not of Teams; a Teams part as before', () => {
  const any = NATIVE.find(r => r.state === 'recording' && r.by === 'any');
  const teams = NATIVE.find(r => r.state === 'recording' && r.by !== 'any');
  assert.ok(any && teams, 'native gives both kinds');
  const denied = { permissions: [{ id: 'microphone', state: 'granted' }, { id: 'system_audio', state: 'denied' }], platform: 'macos' };
  const view = (recorder, extra = {}) => recorderView(state({ recorder: { ...recorder, live: { mode: 'after' } }, ...extra }), NOW);
  // Transcript after the call, the problem chip and its popover line, the mute hint.
  const after = recorderControl(view(any));
  assert.match(after, /Your mic and the call’s audio are being recorded/);
  assert.match(after, /Muting in the call app isn’t followed: use Mute recording of my mic\./);
  const problem = recorderControl(view(any, { recording: { status: denied } }));
  assert.match(problem, /Call audio not captured/);
  assert.match(problem, /Only your mic is recorded<\/strong> · the call’s audio isn’t captured/);
  for (const html of [after, problem]) assert.doesNotMatch(html, /Teams/, 'no Teams for an any call');
  // An ad-hoc meeting not in the snapshot yet is a "Call".
  assert.equal(recorderView(state({ recorder: { ...any, meetingId: 'call:2027-01-15_100000' } }), NOW).label, 'Call');
  // A Teams part keeps its words.
  assert.match(recorderControl(view(teams)), /Your mic and Teams’ audio are being recorded/);
  assert.doesNotMatch(recorderControl(view(teams)), /Muting in the call app/);
  assert.match(recorderControl(view(teams, { recording: { status: denied } })), /Teams audio not captured/);
  assert.equal(recorderView(state({ recorder: { ...teams, meetingId: 'call:2027-01-15_100000' } }), NOW).label, 'Teams call');
});
