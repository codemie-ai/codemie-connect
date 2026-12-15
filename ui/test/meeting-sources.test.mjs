// A meeting's sources (docs/superpowers/specs/2026-12-11-meeting-recording-design.md §8–§10):
// the transcript source switch, the speakers bar and "Who's this?", the notes source chip and
// Remake from, the late Teams banner, task source chips and evidence, recording parts in Files,
// and the list's source marks, live row and header chip. Views and the controller over fakes.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createMeetingsController } from '../workspace/meetings-controller.js';
import { newMeetingsView } from '../workspace/meetings-model.js';
import { meetings } from '../workspace/view-meetings.js';
import { deletableParts, deleteCopy } from '../workspace/view-meeting-sources.js';
import { newTasksView } from '../workspace/tasks-model.js';
import { buildSnapshot, withMeetings } from './fixtures/workspace-fixture.mjs';
import { readFileSync } from 'node:fs';
import { formatTime } from '../workspace/format.js';

// A recorded meeting as native writes it (meeting_tests: contract_fixtures_match_a_recorded_meeting).
const RECORDED = JSON.parse(readFileSync(new URL('./fixtures/contract/meeting-recorded.json', import.meta.url), 'utf8'));

const NOW = Date.UTC(2026, 11, 9, 12, 0);
const HOUR = 3_600_000;
const START = NOW - 2 * HOUR;
const STAMP = '2026-12-09_100000';
const iso = ms => new Date(ms).toISOString();
const ev = (id, data = {}) => ({
  id, kind: 'event', connectionId: 'c', source: 'calendar:cal-1',
  data: { title: 'Weekly sync', start: iso(START), end: iso(START + HOUR / 2), joinUrl: `https://teams.microsoft.com/l/${id}`, isOnlineMeeting: true, attendees: [{ name: 'Anna Koval', address: 'anna@example.test' }, { name: 'Marek Novak', address: 'marek@example.test' }], allDay: false, cancelled: false, response: 'accepted', ...data },
});
const part = (extra = {}) => ({ stamp: STAMP, start: Math.floor(START / 1000), end: Math.floor(START / 1000) + 1800, state: 'ready', ...extra });
const doc = (source = 'recording') => ({ id: 'meeting-notes', template: 'meeting-notes', name: 'Meeting notes', file: 'notes.md', version: 1, rev: 1, versions: [], createdAt: Math.floor(NOW / 1000), updatedAt: Math.floor(NOW / 1000), auto: true, edited: false, ...(source ? { source } : {}) });
const meetingRec = (data = {}) => ({
  id: 'sync', kind: 'meeting', connectionId: 'c', source: 'calendar:cal-1', revision: 'r1',
  data: { eventId: 'sync', title: 'Weekly sync', start: iso(START), end: iso(START + HOUR / 2), state: 'ready', transcriptIds: ['t1'], external: 'x', transcriptStart: iso(START + 6 * 60_000), folder: '/m/2026-12-09_100000-weekly-sync', docs: [doc()], main: 'meeting-notes', recordings: [part()], ...data },
});
const task = (id, data = {}) => ({ id, kind: 'commitment', workspaceId: 'personal', source: 'local', data: { text: 'Send the deck to Anna', status: 'todo', meetingId: 'sync', line: 0, quote: 'I will send the deck.', quoteAt: 10, speaker: 'Anna Koval', ...data } });

function snapshot({ feature = true, records = [], recorder = null } = {}) {
  const s = withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  s.records = [...s.records, ev('sync'), ...records];
  s.features = feature ? ['recording'] : [];
  if (recorder) s.recorder = recorder;
  return s;
}

const recSeg = (at, voice, name, text, nameFrom = 'unknown') => ({ start: START + at * 1000, end: START + at * 1000 + 4000, track: voice ? 'remote' : 'me', voice, name, nameFrom, text, lang: 'en' });
const TRANSCRIPT = {
  segments: [{ voice: 'Anna Koval', speaker: 'remote', name: 'Anna Koval', address: 'anna@example.test', start: 2, end: 6, text: 'Welcome back.' }],
  recording: [{
    stamp: STAMP,
    segments: [recSeg(30, null, 'Taylor Morgan', 'Shall we start?', 'me'), recSeg(40, 2, 'Speaker 2', 'Before Teams started.'), recSeg(370, 1, 'Anna Koval', 'Welcome back.', 'teamsTranscript')],
    speakers: { me: 'Taylor Morgan', voices: [{ voice: 1, name: 'Anna Koval', nameFrom: 'teamsTranscript' }, { voice: 2, name: 'Speaker 2', nameFrom: 'unknown' }] },
  }],
  combined: [
    { at: START + 30_000, end: START + 34_000, name: 'Taylor Morgan', text: 'Shall we start?', from: 'recording' },
    { at: START + 40_000, end: START + 44_000, name: 'Speaker 2', text: 'Before Teams started.', from: 'recording' },
    { at: START + 362_000, end: START + 366_000, name: 'Anna Koval', text: 'Welcome back.', from: 'teams' },
  ],
  teamsStart: START + 6 * 60_000,
};
const reads = transcript => () => ({ transcript, files: { files: [] }, docs: { 'meeting-notes': { text: '# Notes' } } });
const page = (s, view = {}, transcript = TRANSCRIPT) => meetings(s, { state: { meetings: { ...newMeetingsView(), selected: 'sync', ...view }, tasks: newTasksView() }, now: NOW, banners: '', reads: reads(transcript), dock: { layouts: {}, locked: false } });

function harness(s, { answers = {}, dialog = null, transcript = null } = {}) {
  const calls = { mutate: [], modals: [], toasts: [] };
  const prefs = [];
  const state = { route: 'meetings', meetings: { ...newMeetingsView(), selected: 'sync' }, tasks: newTasksView() };
  const ctl = createMeetingsController({
    state, snap: () => s,
    store: { query: async (op, data) => (data?.part === 'transcript' ? transcript : null) },
    mutate: async (op, data) => {
      calls.mutate.push([op, data]);
      if (answers[op] instanceof Error) throw answers[op];
      return answers[op] ?? { saved: true };
    },
    render: async () => {}, now: () => NOW,
    setPref: (key, value) => prefs.push([key, value]),
    openModal: options => { calls.modals.push(options); return dialog; },
    toast: (message, tone) => calls.toasts.push({ message, tone }),
  });
  return { ctl, calls, state, prefs };
}
const control = (dataset = {}) => ({ dataset, closest: () => null });

test('source switch shows only with both sources', () => {
  const both = page(snapshot({ records: [meetingRec()] }), { tab: 'transcript' });
  assert.match(both, /data-action="meeting-tr-source"/);
  for (const label of ['Best of both', 'Teams', 'Recording']) assert.ok(both.includes(`>${label}<`), label);
  // Teams alone: no switch.
  const teams = page(snapshot({ records: [meetingRec({ recordings: [] })] }), { tab: 'transcript' }, { segments: TRANSCRIPT.segments });
  assert.doesNotMatch(teams, /meeting-tr-source/);
  // The recording alone: its chip, no switch.
  const alone = page(snapshot({ records: [meetingRec({ transcriptIds: [], external: null })] }), { tab: 'transcript' }, { segments: [], recording: TRANSCRIPT.recording });
  assert.doesNotMatch(alone, /meeting-tr-source/);
  assert.match(alone, /rec-src-only/);
  assert.ok(alone.includes('Before Teams started.'));
});

test('best of both marks recording stretches', () => {
  const html = page(snapshot({ records: [meetingRec()] }), { tab: 'transcript', trSource: 'best' });
  assert.match(html, /class="rec-divider"/);
  assert.ok(html.includes('From your recording'), html.match(/rec-divider[^]*?<\/div>/)?.[0]);
  assert.match(html, /rec-line-rec/);
  // The Teams view is as Teams wrote it.
  const teams = page(snapshot({ records: [meetingRec()] }), { tab: 'transcript', trSource: 'teams' });
  assert.doesNotMatch(teams, /rec-divider/);
  assert.ok(teams.includes('Welcome back.'));
});

test('who\'s this renames every line of the voice via mutate', async () => {
  const html = page(snapshot({ records: [meetingRec()] }), { tab: 'transcript', trSource: 'recording' });
  assert.ok(html.includes('Who’s this?'));
  assert.match(html, /data-action="meeting-voice-name" data-id="sync" data-stamp="2026-12-09_100000" data-voice="2"/);
  // Names found and how.
  assert.ok(html.includes('from Teams transcript'));
  const h = harness(snapshot({ records: [meetingRec()] }));
  await h.ctl.handle('meeting-voice-name', control({ id: 'sync', stamp: STAMP, voice: '2', name: 'Marek Novak' }));
  assert.deepEqual(h.calls.mutate, [['meeting_voice_name', { meetingId: 'sync', stamp: STAMP, voice: 2, name: 'Marek Novak' }]]);
});

test('notes chip names the source', () => {
  const rec = page(snapshot({ records: [meetingRec()] }), { tab: 'notes' });
  assert.ok(rec.includes('Made from: <strong>Your recording</strong>'), rec.match(/rec-madefrom[^]*?<\/span>/)?.[0]);
  const both = page(snapshot({ records: [meetingRec({ docs: [{ ...doc('combined'), sourceNote: 'Teams + 6 min of your recording' }] })] }), { tab: 'notes' });
  assert.ok(both.includes('Made from: <strong>Best of both</strong> · Teams + 6 min of your recording'));
});

test('remake menu lists available sources', () => {
  const both = page(snapshot({ records: [meetingRec()] }), { tab: 'notes' });
  assert.ok(both.includes('Remake from'));
  for (const from of ['combined', 'teams', 'recording']) assert.match(both, new RegExp(`data-action="meeting-remake" data-id="sync" data-from="${from}"(?! disabled)`));
  const alone = page(snapshot({ records: [meetingRec({ transcriptIds: [], external: null })] }), { tab: 'notes' }, { segments: [], recording: TRANSCRIPT.recording });
  assert.match(alone, /data-from="teams" disabled/);
  assert.match(alone, /data-from="combined" disabled/);
});

test('banner offers remake with both', async () => {
  const html = page(snapshot({ records: [meetingRec({ teamsAfterNotes: true })] }), { tab: 'notes' });
  assert.ok(html.includes('The Teams transcript is here'));
  assert.match(html, /data-action="meeting-remake" data-id="sync" data-from="combined"[^>]*>[^]*?Remake notes with both/);
  assert.match(html, /data-action="meeting-teams-later"/);
  assert.doesNotMatch(page(snapshot({ records: [meetingRec()] }), { tab: 'notes' }), /The Teams transcript is here/);
  const h = harness(snapshot({ records: [meetingRec({ teamsAfterNotes: true })] }));
  await h.ctl.handle('meeting-teams-later', control({ id: 'sync' }));
  assert.deepEqual(h.calls.mutate, [['meeting_set', { meetingId: 'sync', teamsAfterNotes: false }]]);
  await h.ctl.handle('meeting-remake', control({ id: 'sync', from: 'combined' }));
  assert.equal(h.calls.mutate[1][0], 'meeting_notes');
  assert.equal(h.calls.mutate[1][1].source, 'combined');
});

test('task shows source chip and evidence', () => {
  const records = [meetingRec(), task('t1', { source: 'recording', evidence: [{ source: 'teams', at: 372, quote: 'Send Anna the deck.' }] })];
  const html = page(snapshot({ records }), { tab: 'tasks' });
  assert.match(html, /rec-src-chip rec-src-recording/);
  assert.ok(html.includes('Also heard in the Teams transcript at'));
  assert.ok(html.includes('1 matched task already on your board — not added again.'));
  // A task from before recordings is a Teams task.
  const old = page(snapshot({ records: [meetingRec(), task('t2')] }), { tab: 'tasks' });
  assert.match(old, /rec-src-chip rec-src-teams/);
  assert.doesNotMatch(old, /matched task/);
});

test('list row shows source icons and Ad-hoc tag', () => {
  const adhoc = { id: 'call:2026-12-09_110000', kind: 'meeting', connectionId: null, workspaceId: 'personal', source: 'local', revision: 'r', data: { eventId: 'call:2026-12-09_110000', title: 'Call with Anna Koval', start: iso(NOW - HOUR), end: iso(NOW - HOUR / 2), state: 'pending', adhoc: { people: ['Anna Koval'] }, recordings: [part({ stamp: '2026-12-09_110000' })] } };
  const html = page(snapshot({ records: [meetingRec(), adhoc] }));
  assert.match(html, /class="rec-src-marks" title="Teams transcript and your recording"/);
  assert.ok(html.includes('Ad-hoc call'));
});

test('live row and header chip while recording', () => {
  const recorder = { state: 'recording', stamp: STAMP, meetingId: 'sync', since: Math.floor((NOW - 754_000) / 1000), live: { mode: 'live' } };
  const html = page(snapshot({ records: [meetingRec({ recordings: [part({ state: 'recording', end: null })] })], recorder }));
  assert.ok(html.includes('Recording now'));
  assert.match(html, /class="rec-head-chip"/);
  assert.ok(html.includes('Recording <time data-rec-clock>12:34</time>'));
});

test('files tab lists recording parts and whether audio was kept', () => {
  const html = page(snapshot({ records: [meetingRec()] }), { tab: 'files' });
  assert.ok(html.includes('Recording · part 1'));
  assert.ok(html.includes(`recording/${STAMP}/`));
  // What became of a part's audio is the part's own, never Keep audio files as it is now.
  const said = audio => ({ ...TRANSCRIPT, recording: TRANSCRIPT.recording.map(x => ({ ...x, audio })) });
  for (const keepAudio of [false, true]) {
    const s = snapshot({ records: [meetingRec()] });
    s.settings.meetings.recording = { ...(s.settings.meetings.recording || {}), keepAudio };
    const kept = page(s, { tab: 'files' }, said('kept'));
    assert.ok(kept.includes('mic.wav · remote.wav') && kept.includes('kept (Keep audio files was on)'), `kept, the setting ${keepAudio}`);
    const deleted = page(s, { tab: 'files' }, said('deleted'));
    assert.ok(deleted.includes('Audio deleted after transcription') && !deleted.includes('mic.wav'), `deleted, the setting ${keepAudio}`);
    // Not said (a read without it): neither kept nor deleted is claimed.
    const unknown = page(s, { tab: 'files' });
    assert.ok(unknown.includes('Audio kept or deleted when transcribed'), `unknown, the setting ${keepAudio}`);
    assert.doesNotMatch(unknown, /mic\.wav · remote\.wav|Audio deleted after transcription/);
  }
  // A failed part keeps its audio for Retry.
  const failed = page(snapshot({ records: [meetingRec({ recordings: [part({ state: 'failed', error: { code: 'speech_failed', message: 'x' } })] })] }), { tab: 'files' });
  assert.ok(failed.includes('Kept for Retry'));
  assert.doesNotMatch(failed, /Audio deleted after transcription/);
  // A part whose devices captured nothing has no audio to keep.
  const lost = page(snapshot({ records: [meetingRec({ recordings: [part({ state: 'failed', error: { code: 'recording_failed', message: 'x' } })] })] }), { tab: 'files' });
  assert.ok(lost.includes('No audio captured'));
  assert.doesNotMatch(lost, /Kept for Retry|Audio · 2 tracks/);
  // A part being transcribed shows how far it is.
  const busy = snapshot({ records: [meetingRec({ recordings: [part({ state: 'transcribing' })] })], recorder: { state: 'transcribing', stamp: STAMP, meetingId: 'sync', progress: 0.62 } });
  assert.ok(page(busy, { tab: 'files' }).includes('Transcribing your recording · 62%'));
});

test('problem_part_shows_its_reason', () => {
  const problem = part({ problems: [{ track: 'remote', reason: 'Connect has no permission to record system audio.' }] });
  const html = page(snapshot({ records: [meetingRec({ recordings: [problem] })] }), { tab: 'files' });
  assert.ok(html.includes('Call audio wasn’t captured'));
  assert.ok(html.includes('Connect has no permission to record system audio.'));
  const mic = page(snapshot({ records: [meetingRec({ recordings: [part({ problems: [{ track: 'mic', reason: 'The microphone is off.' }] })] })] }), { tab: 'transcript' });
  assert.ok(mic.includes('Your microphone wasn’t captured'));
  const failed = part({ state: 'failed', error: { code: 'speech_failed', message: 'The speech engine stopped.' } });
  const f = page(snapshot({ records: [meetingRec({ recordings: [failed] })] }), { tab: 'files' });
  assert.ok(f.includes('The speech engine stopped.'));
  assert.match(f, /data-action="meeting-rec-retry" data-id="sync" data-stamp="2026-12-09_100000"/);
});

test('the same problem in several parts is one note that can be closed', () => {
  const nothing = { track: 'remote', reason: 'nothing was captured' };
  const parts = ['2026-12-09_100000', '2026-12-09_101200', '2026-12-09_101300'].map((stamp, i) => part({ stamp, problems: i ? [nothing] : [] }));
  const s = snapshot({ records: [meetingRec({ recordings: parts })] });
  const html = page(s, { tab: 'transcript' });
  assert.equal(html.split('Call audio wasn’t captured').length - 1, 1, 'one note, not one per part');
  assert.ok(html.includes('Call audio wasn’t captured (parts 2 and 3)'));
  assert.match(html, /data-action="meeting-rec-note-close" data-keys="2026-12-09_101200:remote 2026-12-09_101300:remote"/);
  // Closed, it stays closed on every tab; a new part with the problem shows it again.
  const closed = { recNotesClosed: ['2026-12-09_101200:remote', '2026-12-09_101300:remote'] };
  assert.ok(!page(s, { tab: 'transcript', ...closed }).includes('wasn’t captured'));
  assert.ok(!page(s, { tab: 'files', ...closed }).includes('wasn’t captured'));
  const more = snapshot({ records: [meetingRec({ recordings: [...parts, part({ stamp: '2026-12-09_102000', problems: [nothing] })] })] });
  assert.ok(page(more, { tab: 'transcript', ...closed }).includes('Call audio wasn’t captured (part 4)'));
});

test('closing a part note remembers it', async () => {
  const h = harness(snapshot({ records: [meetingRec({ recordings: [part({ problems: [{ track: 'mic', reason: 'x' }] })] })] }));
  await h.ctl.handle('meeting-rec-note-close', control({ keys: `${STAMP}:mic` }));
  assert.deepEqual(h.state.meetings.recNotesClosed, [`${STAMP}:mic`]);
  assert.deepEqual(h.prefs.at(-1), ['codemie.meetings.recNotesClosed', JSON.stringify([`${STAMP}:mic`])]);
});

test('retry_clears_the_error_and_transcribes_again', async () => {
  const h = harness(snapshot({ records: [meetingRec({ recordings: [part({ state: 'failed', error: { code: 'speech_failed', message: 'x' } })] })] }));
  await h.ctl.handle('meeting-rec-retry', control({ id: 'sync', stamp: STAMP }));
  assert.deepEqual(h.calls.mutate, [['meeting_recording_retry', { meetingId: 'sync', stamp: STAMP }]]);
});

test('feature_off_meeting_view_unchanged', () => {
  const plain = meetingRec({ recordings: undefined, docs: [doc(null)] });
  delete plain.data.recordings;
  // A part not ready has no saved transcript to keep: with the feature off it shows nothing.
  const recorded = meetingRec({ teamsAfterNotes: true, recordings: [part({ state: 'failed', problems: [{ track: 'remote', reason: 'x' }] })] });
  const records = extra => [extra, task('t1', { source: 'recording', evidence: [{ source: 'teams', at: 3, quote: 'q' }] })];
  const plainTask = task('t1');
  // A task found in a recording quotes its own words, not Teams' line of the same number.
  const quoteOf = html => html.match(/<button type="button" class="ws-mtg-quote"[^]*?<\/button>/)?.[0] || '';
  for (const tab of ['notes', 'transcript', 'tasks', 'files']) {
    const off = page(snapshot({ feature: false, records: records(recorded) }), { tab }, { segments: TRANSCRIPT.segments, recording: TRANSCRIPT.recording, combined: TRANSCRIPT.combined });
    // A recording task's line isn't Teams' line: it sits under none of them.
    const today = page(snapshot({ feature: false, records: [plain, tab === 'transcript' ? task('t1', { line: null }) : plainTask] }), { tab }, { segments: TRANSCRIPT.segments });
    assert.equal(off.replace(quoteOf(off), ''), today.replace(quoteOf(today), ''), tab);
    if (tab === 'tasks') {
      assert.ok(quoteOf(off).includes('I will send the deck.'), quoteOf(off));
      assert.doesNotMatch(quoteOf(off), /data-src|<em>/);
      assert.ok(quoteOf(today).includes('Welcome back.'));
      assert.doesNotMatch(quoteOf(today), /data-src/);
    }
  }
});

test('feature off keeps a ready recorded transcript readable, without its controls', () => {
  const only = meetingRec({ transcriptIds: [], external: null, recordings: [part({ problems: [{ track: 'remote', reason: 'x' }] })] });
  const html = page(snapshot({ feature: false, records: [only] }), { tab: 'transcript' });
  assert.match(html, /Shall we start\?/, 'the saved lines');
  assert.doesNotMatch(html, /rec-part-note|meeting-voice-name|Who’s this\?/, 'no notes or naming');
  // No remake from a recording the recorder can't read: no Remake from, no late-Teams banner.
  const late = meetingRec({ teamsAfterNotes: true, recordings: [part()] });
  const notes = page(snapshot({ feature: false, records: [late] }), { tab: 'notes' });
  assert.doesNotMatch(notes, /meeting-remake|Remake from|The Teams transcript is here|rec-madefrom/, 'no remake while off');
  assert.match(page(snapshot({ records: [late] }), { tab: 'notes' }), /Remake from[^]*The Teams transcript is here|The Teams transcript is here[^]*Remake from/, 'both while on');
  // Nothing ready: nothing, as before.
  const none = meetingRec({ transcriptIds: [], external: null, recordings: [part({ state: 'failed' })] });
  assert.doesNotMatch(page(snapshot({ feature: false, records: [none] }), { tab: 'transcript' }), /Shall we start\?/);
});

test('on the Teams transcript only Teams-sourced tasks sit under its lines', () => {
  const html = page(snapshot({ records: [meetingRec({ recordings: undefined }), task('t1', { text: 'Teams task', line: 0 }), task('t2', { text: 'Recording task', line: 0, source: 'recording' }), task('t3', { text: 'Both task', line: 0, source: 'combined' })] }), { tab: 'transcript' }, { segments: TRANSCRIPT.segments });
  const line = html.match(/id="meeting-line-0"[^]*?(?=id="meeting-line-1"|$)/)[0];
  assert.match(line, /Teams task/);
  assert.doesNotMatch(line, /Recording task|Both task/);
});

// ---------------------------------------------------------------- the native shapes (fixture)

/** The fixture's meeting as the `sync` meeting of these tests, with its tasks. */
function recorded(extra = {}) {
  const r = RECORDED.record;
  const rec = meetingRec({ ...r.data, eventId: 'sync', start: iso(START), end: iso(START + HOUR / 2), ...extra });
  const tasks = RECORDED.tasks.map(t => ({ ...t, data: { ...t.data, meetingId: 'sync' } }));
  return [rec, ...tasks];
}

test('fixture: a recording task quotes the recording, not the Teams line of the same number', () => {
  const html = page(snapshot({ records: recorded() }), { tab: 'tasks' }, RECORDED.transcript);
  const quote = html.match(/<button type="button" class="ws-mtg-quote"[^]*?<\/button>/)?.[0] || '';
  const t = RECORDED.tasks[0].data;
  assert.equal(t.source, 'recording');
  assert.ok(quote.includes(t.quote), quote);
  assert.ok(!quote.includes(RECORDED.transcript.segments[t.line].text), quote);
  assert.match(quote, /data-src="recording"/);
  // Its time is on the recording's clock: the recording's first line plus quoteAt.
  const first = RECORDED.transcript.recording[0].segments[0].start;
  assert.ok(quote.includes(`<em>${formatTime(first + t.quoteAt * 1000, 'UTC')}</em>`), quote);
  // A Teams task keeps Teams' line.
  const teams = page(snapshot({ records: recorded().map(x => (x.kind === 'meeting' ? x : { ...x, data: { ...x.data, source: undefined } })) }), { tab: 'tasks' }, RECORDED.transcript);
  const tq = teams.match(/<button type="button" class="ws-mtg-quote"[^]*?<\/button>/)?.[0] || '';
  assert.ok(tq.includes(RECORDED.transcript.segments[0].text), tq);
  assert.match(tq, /data-src="teams"/);
});

test('fixture: show in the transcript switches to the task\'s source and marks its line', async () => {
  const h = harness(snapshot({ records: recorded() }), { transcript: RECORDED.transcript });
  h.state.meetings.trSource = 'teams';
  await h.ctl.handle('meeting-goto-line', control({ id: 'sync', line: '0', src: 'recording' }));
  assert.equal(h.state.meetings.trSource, 'recording');
  assert.equal(h.state.meetings.focusLine, 0);
  const html = page(snapshot({ records: recorded() }), { tab: 'transcript', trSource: 'recording', focusLine: 0 }, RECORDED.transcript);
  assert.match(html, /class="ws-mtg-line[^"]*ws-mtg-focus" id="meeting-line-0"/);
  await h.ctl.handle('meeting-goto-line', control({ id: 'sync', line: '2', src: 'best' }));
  assert.equal(h.state.meetings.trSource, 'best');
});

test('a note’s time opens its moment in the transcript the notes were made from', async () => {
  const notesOf = (d, text, view = {}) => meetings(snapshot({ records: [meetingRec({ docs: [d] })] }), { state: { meetings: { ...newMeetingsView(), selected: 'sync', tab: 'notes', ...view }, tasks: newTasksView() }, now: NOW, banners: '', reads: () => ({ transcript: TRANSCRIPT, files: { files: [] }, docs: { 'meeting-notes': { text }, 'meeting-notes@1': { text } } }), dock: { layouts: {}, locked: false } });
  const time = html => html.match(/<button type="button" class="ws-md-ts"[^>]*>/)?.[0] || '';
  assert.match(time(notesOf(doc('recording'), 'Decided [00:05].')), /data-action="meeting-goto-line" data-t="00:05" data-src="recording"/);
  assert.match(time(notesOf(doc('combined'), 'Decided [00:05].')), /data-src="best"/);
  assert.match(time(notesOf(doc('teams'), 'Decided [00:05].')), /data-src="teams"/);
  assert.match(time(notesOf(doc(null), 'Decided [00:05].')), /data-src="teams"/, 'notes from before recordings: Teams');
  // An earlier version says its own source.
  const older = { ...doc('combined'), version: 2, versions: [{ version: 1, at: Math.floor(NOW / 1000), source: 'recording' }] };
  assert.match(time(notesOf(older, 'Decided [00:05].', { version: { 'sync:meeting-notes': 1 } })), /data-src="recording"/);
  // The time counts from that transcript's first line: 5 min into the recording is its third
  // line (0:00, 0:10, 5:40 from the first), not Teams' line of that number.
  const jump = async (src, transcript = TRANSCRIPT) => {
    const h = harness(snapshot({ records: [meetingRec()] }), { transcript });
    await h.ctl.handle('meeting-goto-line', control({ id: 'sync', t: '00:05', ...(src ? { src } : {}) }));
    return [h.state.meetings.trSource, h.state.meetings.focusLine];
  };
  assert.deepEqual(await jump('recording'), ['recording', 2]);
  assert.deepEqual(await jump('best'), ['best', 2]);
  assert.deepEqual(await jump('teams'), ['teams', 0]);
  // No source (Settings' latest notes): Teams' lines, and the Teams view shows them; a call with
  // only its recording counts in the recording.
  assert.deepEqual(await jump(null), ['teams', 0]);
  assert.deepEqual(await jump(null, { segments: [], recording: TRANSCRIPT.recording }), ['teams', 2]);
});

test('a recording task’s quote finds its line after an earlier part is deleted', async () => {
  const STAMP2 = '2026-12-09_103000';
  const said = ['Part two begins.', 'Let us review the budget.', 'I will book the room.', 'Anything else?', 'No, thanks.'];
  // Part 1 (three lines) is deleted: part 2's lines are numbered from 0 again.
  const left = { segments: [], recording: [{ stamp: STAMP2, segments: said.map((text, i) => recSeg(1900 + i * 10, 1, 'Anna Koval', text, 'teamsTranscript')) }] };
  const rec = meetingRec({ transcriptIds: [], external: null, recordings: [part({ stamp: STAMP2 })] });
  // Found as line 4 (3 + 1) when both parts were there; line 4 now says "No, thanks."
  const moved = task('t1', { source: 'recording', line: 4, quote: 'Let us review the budget.', speaker: 'Speaker 1' });
  const gone = task('t2', { source: 'recording', line: 0, quote: 'Shall we start?', speaker: 'Taylor Morgan' });
  const h = harness(snapshot({ records: [rec, moved, gone] }), { transcript: left });
  await h.ctl.handle('meeting-goto-line', control({ id: 'sync', line: '4', src: 'recording' }));
  assert.equal(h.state.meetings.focusLine, 1, 'the line that says the quote');
  // From the Tasks page too.
  h.state.meetings.focusLine = null;
  await h.ctl.open('sync', 'transcript', 4, 'recording');
  assert.equal(h.state.meetings.focusLine, 1);
  // The quoted part is gone: no line is marked, and the person is told.
  await h.ctl.handle('meeting-goto-line', control({ id: 'sync', line: '0', src: 'recording' }));
  assert.equal(h.state.meetings.focusLine, null);
  assert.deepEqual(h.calls.toasts.at(-1), { message: 'The quoted words aren’t in the transcript any more.', tone: 'info' });
});

test('fixture: the transcript reads recording, combined and teamsStart', () => {
  const t = RECORDED.transcript;
  assert.ok(Array.isArray(t.recording) && Array.isArray(t.combined) && Number.isInteger(t.teamsStart));
  const html = page(snapshot({ records: recorded() }), { tab: 'transcript', trSource: 'best' }, t);
  assert.ok(html.includes('From your recording'));
  for (const line of t.combined) assert.ok(html.includes(line.text.replace(/'/g, '&#39;')), line.text);
  const notes = page(snapshot({ records: recorded() }), { tab: 'notes' }, t);
  assert.ok(notes.includes(`Made from: <strong>Best of both</strong> · ${RECORDED.record.data.docs[0].sourceNote}`), notes.match(/rec-madefrom[^]*?<\/span>/)?.[0]);
});

test('best of both: a voice chip finds its recording lines', () => {
  const html = page(snapshot({ records: [meetingRec()] }), { tab: 'transcript', trSource: 'best', speaker: `${STAMP}:2` });
  assert.ok(html.includes('Before Teams started.'), 'voice 2 is shown');
  assert.ok(!html.includes('Shall we start?'), 'other speakers are not');
});

test('remake from uses the template of the document on screen', async () => {
  const docs = [doc('teams'), { ...doc('teams'), id: 'summary', template: 'short-summary', name: 'Short summary', file: 'summary.md' }];
  const h = harness(snapshot({ records: [meetingRec({ docs, main: 'meeting-notes' })] }));
  h.state.meetings.docView = { sync: 'summary' };
  await h.ctl.handle('meeting-remake', control({ id: 'sync', from: 'recording' }));
  const made = h.calls.mutate.find(([op]) => op === 'meeting_notes');
  assert.equal(made[1].templateId, 'short-summary');
  assert.equal(made[1].source, 'recording');
});

// ---------------------------------------------------------------- Task 8+9: live lines, Stop, clock

const SINCE = Math.floor(START / 1000);
const live = (extra = {}) => ({ state: 'recording', stamp: '2026-12-09_120000', meetingId: 'sync', since: SINCE, live: { mode: 'live' }, ...extra });
const liveRead = (lines, stamp = '2026-12-09_120000') => ({ segments: [], live: { stamp, lines } });
const sayings = [
  { n: 0, who: 'Anna Koval', text: 'Let us start with the rollout.', at: 12 },
  { n: 1, who: 'You', text: 'Sounds good, I have the plan.', at: 20 },
];
const recording = (extra = {}) => meetingRec({ recordings: [part({ stamp: '2026-12-09_120000', state: 'recording', end: null })], transcriptIds: [], external: null, ...extra });
const liveTab = (recorder, transcript, opts = {}) => page(snapshot({ records: [opts.record || recording()], recorder, feature: opts.feature }), { tab: 'transcript' }, transcript);

test('the header chip counts hours and leaves Stop to the top bar', () => {
  const html = page(snapshot({ records: [recording()], recorder: live({ since: Math.floor((NOW - 3_725_000) / 1000) }) }));
  assert.ok(html.includes('Recording <time data-rec-clock>1:02:05</time>'), 'as the top bar’s clock');
  assert.match(html, /<span class="rec-head-chip" role="status">/);
  assert.doesNotMatch(html.match(/<span class="rec-head-chip"[^]*?<\/time><\/span><\/span>/)[0], /rec-stop|<button/, 'no second Stop');
  // Only the meeting being recorded shows it.
  const other = page(snapshot({ records: [recording()], recorder: live({ meetingId: 'elsewhere' }) }));
  assert.doesNotMatch(other, /rec-head-chip/);
  // The feature off: nothing of it.
  assert.doesNotMatch(page(snapshot({ feature: false, records: [recording()], recorder: live() })), /rec-head-chip|rec-live/);
});

test('the Meetings list header offers Record a call while nothing records or waits, with or without a meeting open', () => {
  const listHead = html => html.match(/<header class="ws-mtg-list-head">[^]*?<\/header>/)?.[0] || '';
  const meetingHead = html => html.match(/<header class="ws-mtg-head">[^]*?<\/header>/)?.[0] || '';
  const recordCall = /<button [^>]*data-action="rec-record-any"[^>]*title="Record a call"[^>]*>[^]*?rec-dot-red[^]*?<span class="rec-call-label">Record a call<\/span><\/button>/;
  const soon = ev('soon', { title: 'Design review', start: iso(NOW + 2 * 60_000), end: iso(NOW + 32 * 60_000) });
  for (const [what, recorder, records] of [
    ['idle', null, []],
    ['soon', null, [soon]],
    ['transcribing', { state: 'transcribing', stamp: STAMP, meetingId: 'sync', progress: 0.4 }, []],
  ]) {
    const html = page(snapshot({ records: [meetingRec(), ...records], recorder }));
    assert.match(listHead(html), recordCall, what);
    assert.ok(meetingHead(html), `${what}: a meeting is open`);
    assert.doesNotMatch(meetingHead(html), /rec-record-any/, `${what}: never on the meeting’s own header`);
  }
  // No meeting to open: the list's header still has it.
  const bare = buildSnapshot(NOW, { photo: false, zone: 'UTC' });
  bare.features = ['recording'];
  bare.records = bare.records.filter(r => r.kind !== 'event' && r.kind !== 'meeting');
  const empty = meetings(bare, { state: { meetings: newMeetingsView(), tasks: newTasksView() }, now: NOW, banners: '', reads: reads(TRANSCRIPT), dock: { layouts: {}, locked: false } });
  assert.doesNotMatch(empty, /<header class="ws-mtg-head">/, 'no meeting open');
  assert.match(listHead(empty), recordCall, 'no meeting open');
  for (const [what, s] of [
    ['recording', snapshot({ records: [recording()], recorder: live() })],
    ['recording elsewhere', snapshot({ records: [meetingRec()], recorder: live({ meetingId: 'elsewhere' }) })],
    ['armed', snapshot({ records: [meetingRec()], recorder: { state: 'armed', meetingId: null, at: SINCE, by: 'record' } })],
    ['the feature off', snapshot({ feature: false, records: [meetingRec()] })],
  ]) {
    assert.match(listHead(page(s)), /<h1>Meetings<\/h1>/, `${what}: the header is there`);
    assert.doesNotMatch(page(s), /rec-record-any/, what);
  }
});

test('the Transcript tab shows the live lines under the status line, newest at the bottom', () => {
  const html = liveTab(live(), liveRead(sayings));
  const at = [html.indexOf('Live</strong> · on'), html.indexOf('Let us start'), html.indexOf('I have the plan')];
  assert.ok(at.every(i => i > 0) && at[0] < at[1] && at[1] < at[2], `status, then the lines in order: ${at}`);
  assert.match(html, /data-live-lines="sync"/);
  assert.ok(html.includes('Anna Koval') && html.includes('>You<'));
  assert.doesNotMatch(html, /\.wav/);
  // Nothing said yet.
  assert.ok(liveTab(live(), liveRead([])).includes('Listening'));
  // Before the read answers, the status is there and the page doesn't say there is no transcript.
  const early = liveTab(live(), undefined);
  assert.ok(early.includes('Live</strong> · on'));
});

test('the live status follows the recorder: paused while sharing or busy, and after the call', () => {
  const sharing = liveTab(live({ live: { mode: 'paused', why: 'sharing' } }), liveRead(sayings));
  assert.ok(sharing.includes('Paused while you share'));
  assert.ok(sharing.includes('Let us start'), 'what was said stays');
  assert.ok(liveTab(live({ live: { mode: 'paused', why: 'busy' } }), liveRead(sayings)).includes('is busy'));
  const after = liveTab(live({ live: { mode: 'after' } }), liveRead([]));
  assert.ok(after.includes('Transcript after the call'));
  assert.doesNotMatch(after, /Listening/);
  // A computer the setup test found too slow says it too.
  const s = snapshot({ records: [recording()], recorder: live() });
  s.settings.meetings.recording = { liveCapable: false };
  assert.ok(page(s, { tab: 'transcript' }, liveRead([])).includes('Transcript after the call'));
});

test('earlier parts that are transcribed render as before, with the live lines on top', () => {
  const rec = recording({ recordings: [part({ stamp: STAMP }), part({ stamp: '2026-12-09_120000', state: 'recording', end: null })], transcriptIds: ['t1'], external: 'x' });
  const html = liveTab(live(), { ...TRANSCRIPT, live: sayings.length ? { stamp: '2026-12-09_120000', lines: sayings } : null }, { record: rec });
  assert.ok(html.includes('Let us start with the rollout.'));
  assert.ok(html.includes('Before Teams started.'), 'the earlier part’s lines');
  assert.match(html, /data-action="meeting-tr-source"/);
  // Lines of another part (a stale read) aren’t shown.
  const stale = liveTab(live(), liveRead(sayings, '2026-12-09_090000'));
  assert.doesNotMatch(stale, /Let us start/);
});

test('with no recording here the tab has no live panel', () => {
  const html = page(snapshot({ records: [meetingRec()] }), { tab: 'transcript' }, { ...TRANSCRIPT, live: { stamp: STAMP, lines: sayings } });
  assert.doesNotMatch(html, /rec-live|Let us start/);
});

test('reading a recording meeting’s transcript keeps its live lines and its recorded parts', async () => {
  const s = snapshot({ records: [recording()], recorder: live() });
  const asked = [];
  const state = { route: 'meetings', meetings: { ...newMeetingsView(), selected: 'sync' }, tasks: newTasksView() };
  const ctl = createMeetingsController({
    state, snap: () => s,
    store: { query: async (op, data) => { asked.push([op, data]); return data.part === 'transcript' ? { ...TRANSCRIPT, live: { stamp: '2026-12-09_120000', lines: [sayings[0]] } } : { files: [] }; } },
    mutate: async () => ({}), render: async () => {}, now: () => NOW,
  });
  await ctl.load();
  const t = ctl.data('sync').transcript;
  assert.equal(t.live.lines.length, 1);
  assert.ok(t.recording && t.combined, 'the sources arrive too');
  assert.equal(asked.filter(a => a[1].part === 'transcript').length, 1);
  await ctl.load();
  assert.equal(asked.filter(a => a[1].part === 'transcript').length, 1, 'not read again');
  // New lines are added once, whatever order they come in.
  assert.deepEqual(ctl.liveHeard({ meetingId: 'sync', stamp: '2026-12-09_120000', lines: [sayings[0], sayings[1]] }).map(l => l.n), [0, 1]);
  assert.deepEqual(ctl.liveHeard({ meetingId: 'sync', stamp: '2026-12-09_120000', lines: [sayings[1]] }).map(l => l.n), [0, 1]);
  // A line of another meeting, or one not read yet, is dropped.
  assert.equal(ctl.liveHeard({ meetingId: 'other', stamp: 'x', lines: sayings }), null);
  // A line past a gap reads again.
  ctl.liveHeard({ meetingId: 'sync', stamp: '2026-12-09_120000', lines: [{ n: 5, who: 'Them', text: 'Later.', at: 99 }] });
  await ctl.load();
  assert.equal(asked.filter(a => a[1].part === 'transcript').length, 2, 'a gap is read again');
});

test('the live read native answers draws as the Transcript tab’s live lines', () => {
  const read = JSON.parse(readFileSync(new URL('./fixtures/contract/meeting-live-read.json', import.meta.url), 'utf8'));
  const html = liveTab(live({ stamp: read.live.stamp }), read);
  assert.ok(html.includes('Hey.') && html.includes('>Them<'), html);
});

test('a gap in the live lines reads the transcript again at once, with no render to wait for', async () => {
  const s = snapshot({ records: [recording()], recorder: live() });
  let reads = 0;
  const state = { route: 'meetings', meetings: { ...newMeetingsView(), selected: 'sync' }, tasks: newTasksView() };
  const ctl = createMeetingsController({
    state, snap: () => s,
    store: { query: async (op, data) => { if (data.part === 'transcript') { reads++; return { segments: [], live: { stamp: '2026-12-09_120000', lines: sayings } }; } return { files: [] }; } },
    mutate: async () => ({}), render: async () => {}, now: () => NOW,
  });
  await ctl.load();
  assert.equal(reads, 1);
  assert.equal(ctl.liveHeard({ meetingId: 'sync', stamp: '2026-12-09_120000', lines: [{ n: 7, who: 'Them', text: 'Later.', at: 99 }] }), null);
  await new Promise(resolve => setTimeout(resolve, 20));
  assert.equal(reads, 2, 'read again by itself');
});

test('the lines read for the meeting being recorded start the popover', async () => {
  const s = snapshot({ records: [recording()], recorder: live() });
  const heard = [];
  const state = { route: 'meetings', meetings: { ...newMeetingsView(), selected: 'sync' }, tasks: newTasksView() };
  const ctl = createMeetingsController({
    state, snap: () => s,
    store: { query: async data => ({ segments: [], live: { stamp: '2026-12-09_120000', lines: sayings } }) },
    mutate: async () => ({}), render: async () => {}, now: () => NOW,
    onLive: payload => heard.push(payload),
  });
  await ctl.load();
  assert.equal(heard.length, 1);
  assert.deepEqual([heard[0].meetingId, heard[0].stamp, heard[0].lines.length], ['sync', '2026-12-09_120000', 2]);
});

// C-I1: a meeting whose only transcript is its recording, before a part is ready.
test('a calendar meeting recorded now with no Teams transcript shows its tabs and live lines', () => {
  const since = Math.floor(NOW / 1000) - 300;
  const rec = meetingRec({ state: 'upcoming', end: iso(NOW + HOUR), transcriptIds: [], external: null, docs: [], main: null, folder: null, recordings: [part({ state: 'recording', start: since, end: undefined })] });
  const s = snapshot({ records: [rec], recorder: { state: 'recording', stamp: STAMP, meetingId: 'sync', since, live: { mode: 'live' } } });
  s.records = s.records.map(r => (r.kind === 'event' && r.id === 'sync' ? ev('sync', { end: iso(NOW + HOUR) }) : r));
  const live = { segments: null, live: { stamp: STAMP, lines: [{ n: 0, who: 'Anna Koval', text: 'Let us begin.', at: 4 }] } };
  const html = page(s, { tab: 'transcript' }, live);
  assert.match(html, /data-tab="mtg-notes"/, 'the meeting tabs show');
  assert.match(html, /data-live-lines="sync"/);
  assert.match(html, /Let us begin\./);
  assert.doesNotMatch(html, /Teams is still preparing|This meeting is still going/);
  assert.match(page(s, { tab: 'notes' }, live), /Recording now/);
});

test('a part being transcribed shows its progress, and a failed one Retry, never Waiting for Teams', () => {
  const pending = (state, extra = {}) => meetingRec({ state: 'pending', transcriptIds: [], external: null, docs: [], main: null, recordings: [part({ state, ...extra })] });
  const transcribing = snapshot({ records: [pending('transcribing')], recorder: { state: 'transcribing', stamp: STAMP, meetingId: 'sync', progress: 0.42 } });
  for (const tab of ['notes', 'transcript']) {
    const html = page(transcribing, { tab }, { segments: null });
    assert.match(html, /Transcribing your recording · 42%/, tab);
    assert.doesNotMatch(html, /Teams is still preparing/, tab);
  }
  assert.match(page(transcribing), /Transcribing 42%/, 'the row says how far');
  const failed = snapshot({ records: [pending('failed', { error: { code: 'speech_failed', message: 'The speech library stopped.' } })] });
  for (const tab of ['notes', 'transcript']) {
    const html = page(failed, { tab }, { segments: null });
    assert.match(html, /The recording wasn’t transcribed/, tab);
    assert.match(html, /data-action="meeting-rec-retry"[^>]*data-stamp="2026-12-09_100000"/, tab);
  }
  assert.match(page(failed), /Transcription failed/);
});

test('an ad-hoc call being transcribed never waits for Teams', () => {
  const call = {
    id: 'call:2026-12-09_100000', kind: 'meeting', connectionId: null, workspaceId: 'personal', source: 'local', revision: 'r',
    data: { eventId: 'call:2026-12-09_100000', title: 'Call with Anna Koval', start: iso(START), end: iso(START + HOUR / 2), state: 'pending', adhoc: { people: ['Anna Koval'] }, docs: [], recordings: [part({ state: 'transcribing' })] },
  };
  const s = snapshot({ records: [call] });
  const html = meetings(s, { state: { meetings: { ...newMeetingsView(), selected: call.id, tab: 'notes' }, tasks: newTasksView() }, now: NOW, banners: '', reads: reads({ segments: null }), dock: { layouts: {}, locked: false } });
  assert.match(html, /Transcribing your recording/);
  assert.match(html, /data-id="call:2026-12-09_100000"/, 'listed');
  assert.doesNotMatch(html, /Waiting for Teams|Teams is still preparing/);
});

// Record now's call in any app (native: adhoc.rs contract_fixture_meeting_recordings) is no
// Teams meeting: its header and its "after" card name no Teams. A Teams call's ad-hoc meeting
// keeps its Teams label.
const RECORDINGS = JSON.parse(readFileSync(new URL('./fixtures/contract/meeting-recordings.json', import.meta.url), 'utf8'));

test('a Record now call names no Teams in its header or its card; a Teams call still does', () => {
  const native = RECORDINGS.find(r => r.data.adhoc?.anyCall);
  assert.ok(native, 'the fixture has a Record now call');
  const since = Math.floor(NOW / 1000) - 300;
  const call = { ...native, data: { ...native.data, start: iso(since * 1000), recordings: [{ ...native.data.recordings[0], start: since }] } };
  const recorder = { state: 'recording', stamp: native.data.recordings[0].stamp, meetingId: call.id, since, live: { mode: 'live' }, by: 'any' };
  const view = rec => meetings(snapshot({ records: [rec], recorder: { ...recorder, meetingId: rec.id } }), { state: { meetings: { ...newMeetingsView(), selected: rec.id, tab: 'files' }, tasks: newTasksView() }, now: NOW, banners: '', reads: reads({ segments: null }), dock: { layouts: {}, locked: false } });
  const html = view(call);
  const when = `${formatTime(since * 1000, 'UTC')}–`;
  assert.ok(html.includes(when), 'the header shows');
  assert.doesNotMatch(html, /· Teams</, 'no Teams in the header');
  assert.doesNotMatch(html, /transcript from Teams/);
  assert.match(html, /· Call</);
  assert.match(html, /transcribes your recording on this computer/);
  // A Teams call with no calendar meeting: as before.
  const teams = { ...call, data: { ...call.data, adhoc: { people: [] } } };
  const t = view(teams);
  assert.match(t, /· Teams</);
  assert.match(t, /transcript from Teams/);
});

test('a Record now call’s transcript tab, notes and live line name no Teams', () => {
  const native = RECORDINGS.find(r => r.data.adhoc?.anyCall);
  const withPart = (x, data = {}) => ({ ...native, data: { ...native.data, start: iso(START), end: iso(START + HOUR / 2), state: 'pending', docs: [doc()], main: 'meeting-notes', folder: '/m/call', recordings: [part(x)], ...data } });
  const at = (rec, tab, recorder = null) => meetings(snapshot({ records: [rec], recorder }), { state: { meetings: { ...newMeetingsView(), selected: rec.id, tab }, tasks: newTasksView() }, now: NOW, banners: '', reads: reads({ ...TRANSCRIPT, segments: null }), dock: { layouts: {}, locked: false } });
  const call = withPart({ problems: [{ track: 'remote', reason: 'Connect has no permission to record system audio.' }] });
  const tr = at(call, 'transcript');
  assert.match(tr, /Recorded on this computer: this call’s only transcript/);
  assert.match(tr, /Call audio wasn’t captured/);
  const notes = at(call, 'notes');
  assert.match(notes, /Made from: <strong>Your recording<\/strong> · Ad-hoc call<\/span>/);
  for (const html of [tr, notes]) assert.doesNotMatch(html, /no Teams transcript|Teams keeps no transcript|Teams audio/);
  // While it records with the transcript after the call: the call's audio.
  const since = Math.floor(NOW / 1000) - 300;
  const live = withPart({ state: 'recording', start: since, end: undefined }, { state: 'upcoming', end: undefined, docs: [], main: null });
  const recorder = { state: 'recording', stamp: STAMP, meetingId: live.id, since, live: { mode: 'after' }, by: 'any' };
  assert.match(at(live, 'transcript', recorder), /recording your mic and the call’s audio/);
  // A Teams call's ad-hoc meeting keeps its words.
  const teams = { ...call, data: { ...call.data, adhoc: { people: [] } } };
  assert.match(at(teams, 'transcript'), /An ad-hoc call: Teams keeps no transcript of these/);
  assert.match(at(teams, 'notes'), /Ad-hoc call · no Teams transcript/);
  assert.match(at({ ...live, data: { ...live.data, adhoc: { people: [] } } }, 'transcript', { ...recorder, by: 'record' }), /recording your mic and Teams’ audio/);
});

// ---------------------------------------------------------------- Delete recordings…

// Native's answers (notes_tests: contract_fixtures_match_the_recording_delete).
const DELETED = JSON.parse(readFileSync(new URL('./fixtures/contract/meeting-recording-delete.json', import.meta.url), 'utf8'));
const sec = (h, min, s = 0) => Math.floor(Date.UTC(2026, 11, 9, h, min, s) / 1000);
const PARTS = [
  part({ stamp: '2026-12-09_104500', start: sec(10, 45), end: sec(11, 5) }),
  part({ stamp: '2026-12-09_110800', start: sec(11, 8), end: sec(11, 8, 3) }),
  part({ stamp: '2026-12-09_111000', start: sec(11, 10), end: sec(11, 12), state: 'failed', error: { code: 'speech_failed', message: 'x' } }),
  part({ stamp: '2026-12-09_111500', start: sec(11, 15), end: sec(11, 20), state: 'transcribing' }),
  part({ stamp: '2026-12-09_112500', start: sec(11, 25), end: null, state: 'recording' }),
];
const STAMPS = PARTS.map(x => x.stamp);
/** The dialog's boxes: [stamp, disabled]. */
const boxes = body => [...body.matchAll(/<input type="checkbox" name="stamp" value="([^"]+)"( disabled)?/g)].map(x => [x[1], !!x[2]]);
const formOf = stamps => {
  const f = new FormData();
  for (const x of stamps) f.append('stamp', x);
  return f;
};
const DROP_PARTS = 'The audio and transcript of the chosen parts are deleted from this computer. Notes already made stay. This can’t be undone.';
const DROP_CALL = 'The whole call is deleted: its folder, transcript and notes. This can’t be undone.';

test('Delete recordings… is in the meeting menu only with parts and the feature on', () => {
  const html = page(snapshot({ records: [meetingRec()] }));
  assert.match(html, /class="ws-menu-item ws-menu-danger" data-action="meeting-rec-delete" data-id="sync">[^]*?<span>Delete recordings…<\/span>/);
  assert.doesNotMatch(page(snapshot({ feature: false, records: [meetingRec()] })), /meeting-rec-delete/);
  assert.doesNotMatch(page(snapshot({ records: [meetingRec({ recordings: [] })] })), /meeting-rec-delete/);
});

test('each part to delete says when, how long and where it stands, in the workspace zone', () => {
  const t = (at, zone = 'UTC') => formatTime(at * 1000, zone);
  const heard = { recording: [{ stamp: STAMPS[0], segments: [{ text: 'Hello.' }] }, { stamp: STAMPS[1], segments: [] }] };
  const list = deletableParts(PARTS, 'UTC', heard);
  assert.deepEqual(list.map(x => `${x.label} · ${x.hint}`), [
    `Part 1 · ${t(sec(10, 45))}–${t(sec(11, 5))} · 20 min · transcribed`,
    `Part 2 · ${t(sec(11, 8))}–${t(sec(11, 8, 3))} · 3 s · nothing was said`,
    `Part 3 · ${t(sec(11, 10))}–${t(sec(11, 12))} · 2 min · failed`,
    `Part 4 · ${t(sec(11, 15))}–${t(sec(11, 20))} · 5 min · being transcribed`,
    `Part 5 · ${t(sec(11, 25))} · recording now`,
  ]);
  assert.deepEqual(list.map(x => x.busy), [false, false, false, true, true]);
  // Not read yet: a ready part is transcribed.
  assert.match(((x) => `${x.label} · ${x.hint}`)(deletableParts(PARTS, 'Europe/Kyiv')[1]), new RegExp(`^Part 2 · ${t(sec(11, 8), 'Europe/Kyiv')}–.* · transcribed$`));
});

test('the delete dialog lists the parts, keeps the busy ones, counts the button and sends the stamps', async () => {
  const submit = { textContent: '', disabled: false };
  const text = { textContent: '' };
  let ticked = [];
  const on = {};
  const form = { querySelectorAll: () => ticked.map(value => ({ value })), querySelector: q => (q === '[type=submit]' ? submit : q === '[data-rec-delete-text]' ? text : null) };
  const dialog = { querySelector: q => (q === 'form' ? form : null), addEventListener: (ev, fn) => { on[ev] = fn; }, classList: { add() {} } };
  const h = harness(snapshot({ records: [meetingRec({ recordings: PARTS })] }), { answers: { meeting_recording_delete: { ...DELETED.parts, count: 2 } }, dialog });
  await h.ctl.handle('meeting-rec-delete', control({ id: 'sync' }));
  const modal = h.calls.modals.at(-1);
  assert.equal(modal.variant, 'danger');
  assert.equal(modal.initialFocus, 'cancel');
  assert.deepEqual(boxes(modal.body), STAMPS.map((x, i) => [x, i > 2]));
  assert.ok(modal.body.includes(DROP_PARTS), modal.body);
  // Nothing chosen yet: the button can't be pressed.
  assert.equal(submit.disabled, true);
  ticked = [STAMPS[1], STAMPS[2]];
  on.change();
  assert.deepEqual([submit.textContent, submit.disabled, text.textContent], ['Delete 2 parts', false, DROP_PARTS]);
  ticked = [STAMPS[1]];
  on.change();
  assert.equal(submit.textContent, 'Delete 1 part');
  await assert.rejects(async () => modal.onSubmit(formOf([])), /Choose the parts to delete/);
  await modal.onSubmit(formOf([STAMPS[1], STAMPS[2]]));
  assert.deepEqual(h.calls.mutate, [['meeting_recording_delete', { meetingId: 'sync', stamps: [STAMPS[1], STAMPS[2]] }]]);
  assert.deepEqual(h.calls.toasts.at(-1), { message: 'Deleted 2 parts', tone: 'success' });
  assert.equal(h.state.meetings.selected, 'sync', 'the meeting stays open');
});

test('a refused delete says why in the dialog', async () => {
  const refusal = Object.assign(new Error('Stop the recording first.'), { code: 'validation' });
  const h = harness(snapshot({ records: [meetingRec({ recordings: PARTS })] }), { answers: { meeting_recording_delete: refusal } });
  await h.ctl.handle('meeting-rec-delete', control({ id: 'sync' }));
  await assert.rejects(async () => h.calls.modals.at(-1).onSubmit(formOf([STAMPS[0]])), /Stop the recording first\./);
  assert.deepEqual(h.calls.toasts, []);
});

test('a delete that failed half-way closes the dialog and says why', async () => {
  for (const [err, message] of [
    [Object.assign(new Error('Permission denied'), { code: 'io' }), 'Permission denied'],
    [Object.assign(new Error('The meeting folder was moved or deleted, so these parts can’t be deleted from it.'), { code: 'folder_missing' }), 'The meeting folder was moved or deleted, so these parts can’t be deleted from it.'],
  ]) {
    const h = harness(snapshot({ records: [meetingRec({ recordings: PARTS })] }), { answers: { meeting_recording_delete: err } });
    await h.ctl.handle('meeting-rec-delete', control({ id: 'sync' }));
    assert.equal(await h.calls.modals.at(-1).onSubmit(formOf([STAMPS[0]])), undefined, 'the dialog closes');
    assert.deepEqual(h.calls.toasts.at(-1), { message, tone: 'error' });
  }
});

test('an ad-hoc call with every part chosen is deleted whole and the next meeting opens', async () => {
  const id = 'call:2026-12-09_100000';
  const call = {
    id, kind: 'meeting', connectionId: null, workspaceId: 'personal', source: 'local', revision: 'r',
    data: { eventId: id, title: 'Call · 10:00', start: iso(START), end: iso(START + HOUR / 2), state: 'pending', adhoc: { people: [], anyCall: true }, docs: [], folder: '/m/call', recordings: [part()] },
  };
  const h = harness(snapshot({ records: [meetingRec(), call] }), { answers: { meeting_recording_delete: DELETED.call } });
  h.state.meetings.selected = id;
  await h.ctl.handle('meeting-rec-delete', control({ id }));
  const modal = h.calls.modals.at(-1);
  assert.deepEqual(boxes(modal.body), [], 'one part: no list');
  assert.ok(modal.body.includes(DROP_CALL), modal.body);
  assert.equal(modal.submit, 'Delete the call');
  await modal.onSubmit(formOf([STAMP]));
  assert.deepEqual(h.calls.mutate, [['meeting_recording_delete', { meetingId: id, stamps: [STAMP] }]]);
  assert.deepEqual(h.calls.toasts.at(-1), { message: 'Call deleted', tone: 'success' });
  assert.ok(h.state.meetings.selected && h.state.meetings.selected !== id, h.state.meetings.selected);
  // A folder outside the meetings folder stays, and the toast says where.
  const kept = harness(snapshot({ records: [meetingRec(), call] }), { answers: { meeting_recording_delete: { deleted: 'meeting', folderKept: '/old/call' } } });
  kept.state.meetings.selected = id;
  await kept.ctl.handle('meeting-rec-delete', control({ id }));
  await kept.calls.modals.at(-1).onSubmit(formOf([STAMP]));
  assert.deepEqual(kept.calls.toasts.at(-1), { message: 'Call deleted. Its folder isn’t in your meetings folder, so it was kept: /old/call', tone: 'success' });
  // Several parts: the whole call only when every part is chosen.
  const two = [part(), part({ stamp: '2026-12-09_101500' })];
  assert.deepEqual(deleteCopy(two, [STAMP, '2026-12-09_101500'], true), { text: DROP_CALL, submit: 'Delete the call', disabled: false });
  assert.deepEqual(deleteCopy(two, [STAMP], true), { text: DROP_PARTS, submit: 'Delete 1 part', disabled: false });
  assert.deepEqual(deleteCopy(two, [STAMP, '2026-12-09_101500'], false), { text: DROP_PARTS, submit: 'Delete 2 parts', disabled: false });
});
