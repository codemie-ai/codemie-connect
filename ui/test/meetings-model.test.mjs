// The Meetings page's pure model: states without a record, the lanes, the hash, and the JS
// mirrors of native's template choice and glossary reading (checked against native's answers).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  meetingState, meetingRows, meetingCounts, parseHash, meetingHash, resolveTemplate, parseGlossary, parseTags, runOf, legendOf, lineAt, quoteLine, viewLines, FILTERS,
  readHidden, isHidden, seriesOf, listModel, listOrder, firstPick, newMeetingsView, meetingItems, tabsOf, TABS, previewMeetingSet, previewMeetingDoc, previewRun, previewJobCancel,
  catchUpLine, pickerGroups, inLane, meetingTasks, tasksByMeeting,
} from '../workspace/meetings-model.js';
import { dayKey } from '../workspace/format.js';
import { buildSnapshot, withMeetings, meetingContract } from './fixtures/workspace-fixture.mjs';

const NOW = Date.UTC(2026, 10, 18, 15, 20);
const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const iso = ms => new Date(ms).toISOString();
const HOUR = 3_600_000;
const event = (data = {}) => ({ id: 'e', kind: 'event', data: { title: 'Sync', start: iso(NOW - 2 * HOUR), end: iso(NOW - HOUR), joinUrl: 'https://teams.microsoft.com/l/x', isOnlineMeeting: true, allDay: false, cancelled: false, response: 'accepted', ...data } });
const snapshot = () => withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);

test('meetingState derives upcoming, offline, pending and none without a record, and none for meetings the round never checks', () => {
  // Not over yet (in progress too): upcoming, online or not.
  assert.equal(meetingState(event({ start: iso(NOW + HOUR), end: iso(NOW + 2 * HOUR) }), null, NOW, true), 'upcoming');
  assert.equal(meetingState(event({ start: iso(NOW - 10 * 60_000), end: iso(NOW + 20 * 60_000), joinUrl: null, isOnlineMeeting: false }), null, NOW, true), 'upcoming');
  // Over: in person is offline; a Teams meeting less than a day ago waits for Teams; older, none.
  assert.equal(meetingState(event({ joinUrl: null, isOnlineMeeting: false }), null, NOW, true), 'offline');
  assert.equal(meetingState(event(), null, NOW, true), 'pending');
  assert.equal(meetingState(event({ start: iso(NOW - 26 * HOUR), end: iso(NOW - 25 * HOUR) }), null, NOW, true), 'none');
  // Meetings the round never checks: none at once.
  assert.equal(meetingState(event(), null, NOW, false), 'none', 'transcripts are off');
  assert.equal(meetingState(event({ response: 'declined' }), null, NOW, true), 'none', 'declined');
  assert.equal(meetingState(event({ cancelled: true }), null, NOW, true), 'none', 'cancelled');
  assert.equal(meetingState(event({ allDay: true }), null, NOW, true), 'none', 'all day');
  assert.equal(meetingState(event({ joinUrl: '  ', isOnlineMeeting: true }), null, NOW, true), 'none', 'online without a Teams link');
  // A record says where it stands; one still marked upcoming after the meeting ended is derived.
  for (const r of contract('meeting-records')) assert.equal(meetingState(event(), r, NOW, true), r.data.state);
  assert.equal(meetingState(event(), { data: { state: 'upcoming' } }, NOW, true), 'pending');
  // Records' bodies or plain data both work.
  assert.equal(meetingState(event().data, { state: 'ready' }, NOW, true), 'ready');
});

test('boot opens #/meetings/<encoded id>/transcript', () => {
  for (const id of ['AAMkADk0/Zj+Rk==', 'an id with spaces', '100% done', 'ev-standup']) {
    const hash = meetingHash(id, 'transcript');
    assert.equal(hash, `#/meetings/${encodeURIComponent(id)}/transcript`);
    assert.deepEqual(parseHash(hash), { route: 'meetings', meetingId: id, tab: 'transcript' });
  }
  assert.equal(meetingHash(null, 'notes'), '#/meetings');
  assert.equal(meetingHash('a/b', 'notes'), '#/meetings/a%2Fb/notes');
  assert.deepEqual(parseHash('#/meetings'), { route: 'meetings', meetingId: null, tab: null });
  assert.deepEqual(parseHash('#/meetings/x/bogus'), { route: 'meetings', meetingId: 'x', tab: null }, 'an unknown tab');
  assert.deepEqual(parseHash('#/meetings/%E0%A4%A/notes'), { route: 'meetings', meetingId: null, tab: 'notes' }, 'a broken id');
  assert.deepEqual(parseHash('#/settings/ai'), { route: 'settings', meetingId: null, tab: 'ai' });
  assert.deepEqual(parseHash('#/tasks'), { route: 'tasks', meetingId: null, tab: null });
  assert.deepEqual(parseHash('#/nowhere/x'), { route: 'today', meetingId: null, tab: 'x' });
  assert.deepEqual(parseHash(''), { route: null, meetingId: null, tab: null });
});

test('lanes: All hides no-transcript meetings unless showNone; To do counts available+downloaded', () => {
  const s = snapshot();
  const ids = (filter, q = '', showNone = false) => meetingRows(s, filter, q, showNone, NOW).map(m => m.id);
  assert.deepEqual(FILTERS, [['all', 'All meetings'], ['needs', 'Needs you'], ['ready', 'With notes'], ['upcoming', 'Coming up']]);
  const all = ids('all');
  for (const id of ['mtg-parnell', 'mtg-roadmap', 'mtg-release', 'mtg-vendor', 'mtg-northwind', 'mtg-critique']) assert.ok(all.includes(id), `All shows ${id}`);
  // Still waiting for Teams (mtg-sprint) or done waiting (ev-standup, ended over two hours ago): no transcript.
  for (const id of ['mtg-planning', 'mtg-lunch', 'mtg-sprint', 'ev-standup', 'ev-next', 'ev-current']) assert.ok(!all.includes(id), `All hides ${id}`);
  // Newest first.
  const starts = meetingRows(s, 'all', '', false, NOW).map(m => m.start);
  assert.deepEqual(starts, [...starts].sort((a, b) => b - a));
  const withNone = ids('all', '', true);
  for (const id of ['mtg-planning', 'mtg-lunch', 'mtg-sprint', 'ev-standup']) assert.ok(withNone.includes(id), `showNone lists ${id}`);
  assert.ok(!withNone.includes('ev-next'), 'upcoming ones stay in Upcoming');
  assert.deepEqual(ids('process').sort(), ['mtg-release', 'mtg-roadmap', 'mtg-vendor']);
  assert.deepEqual(ids('ready'), ['mtg-parnell']);
  assert.deepEqual(ids('attention').sort(), ['mtg-critique', 'mtg-northwind']);
  const upcoming = ids('upcoming');
  assert.ok(upcoming.includes('ev-next') && upcoming.includes('ev-current') && upcoming.includes('ev-week-1'), upcoming.join());
  assert.ok(upcoming.indexOf('ev-current') < upcoming.indexOf('ev-next'), 'upcoming soonest first');
  // Counts for the filters: To do and Needs you; none for the switch.
  assert.deepEqual(meetingCounts(s, NOW), { process: 3, attention: 2, none: 4, hidden: 0 });
  // Search: titles and people.
  assert.deepEqual(ids('all', 'PARNELL'), ['mtg-parnell']);
  assert.deepEqual(ids('all', 'hannah'), ['mtg-northwind']);
  // A meeting whose notes are being made stays in To do and shows its run.
  s.jobs.push({ ...meetingContract().job, payload: { ...meetingContract().job.payload, meetingId: 'mtg-roadmap' } });
  const row = meetingRows(s, 'process', '', false, NOW).find(m => m.id === 'mtg-roadmap');
  assert.equal(row.run.kind, 'meeting_notes');
  assert.deepEqual([row.run.index, row.run.total, row.run.step], [0, 3, 'Writing notes with Meeting notes']);
});

// ---------------------------------------------------------------- the calmer list: hiding and days

const NO_HIDDEN = { ids: [], series: [] };
/** The fixture with the Roadmap review and the Design critique as two occurrences of one series. */
const seriesSnapshot = () => {
  const s = snapshot();
  for (const id of ['mtg-roadmap', 'mtg-critique']) s.records.find(r => r.kind === 'event' && r.id === id).data.seriesId = 'series-review';
  return s;
};
const view = (extra = {}) => ({ ...newMeetingsView(), ...extra });
const modelOf = (s, extra = {}) => listModel(s, view(extra), { now: NOW, zone: 'UTC' });
const idsOf = model => ({ needs: model.needs.map(m => m.id), days: model.days.flatMap(d => d.items.map(m => m.id)) });

test('readHidden survives bad values', () => {
  assert.deepEqual(readHidden(null), NO_HIDDEN);
  assert.deepEqual(readHidden('x'), NO_HIDDEN);
  assert.deepEqual(readHidden([1, 2]), NO_HIDDEN);
  assert.deepEqual(readHidden({ ids: [1, 'a', 'a', '', null], series: 'series-x' }), { ids: ['a'], series: [] });
  assert.deepEqual(readHidden({ ids: ['a'], series: ['s', 's', 7] }), { ids: ['a'], series: ['s'] });
  assert.deepEqual(newMeetingsView({ hidden: 'broken' }).hidden, NO_HIDDEN, 'the view state starts empty on a broken value');
});

test('isHidden by id and by series', () => {
  const items = meetingItems(seriesSnapshot(), NOW);
  const byId = id => items.find(m => m.id === id);
  assert.equal(seriesOf(byId('mtg-roadmap')), 'series-review');
  assert.equal(seriesOf(byId('mtg-parnell')), null);
  assert.equal(isHidden(byId('mtg-parnell'), { ids: ['mtg-parnell'], series: [] }), true);
  assert.equal(isHidden(byId('mtg-roadmap'), { ids: ['mtg-parnell'], series: [] }), false);
  const series = { ids: [], series: ['series-review'] };
  assert.equal(isHidden(byId('mtg-roadmap'), series), true);
  assert.equal(isHidden(byId('mtg-critique'), series), true, 'every occurrence of the series');
  assert.equal(isHidden(byId('mtg-parnell'), series), false);
  assert.equal(isHidden(byId('mtg-parnell'), undefined), false);
});

test('meetingCounts leaves hidden meetings out', () => {
  const s = snapshot();
  const counts = meetingCounts(s, NOW, undefined, { ids: ['mtg-critique'], series: [] });
  assert.deepEqual(counts, { process: 3, attention: 1, none: 4, hidden: 1 });
});

test('listModel puts the needs lane in a card and the rest in days', () => {
  const s = snapshot();
  const model = modelOf(s);
  const { needs, days } = idsOf(model);
  assert.deepEqual([...needs].sort(), ['mtg-critique', 'mtg-northwind', 'mtg-release', 'mtg-roadmap', 'mtg-vendor']);
  const starts = model.needs.map(m => m.start);
  assert.deepEqual(starts, [...starts].sort((a, b) => b - a), 'newest first');
  for (const id of needs) assert.ok(!days.includes(id), `${id} is only in the card`);
  assert.ok(days.includes('mtg-parnell'));
  // The meeting going on (ev-current) has its own group on top; today's still to come (ev-next
  // later) come next, in their own group, soonest first.
  assert.deepEqual(model.now.map(m => m.id), ['ev-current']);
  const [coming, ...past] = model.days;
  assert.equal(coming.key, 'coming');
  assert.equal(coming.label, 'Coming up');
  const ids = coming.items.map(m => m.id);
  assert.ok(!ids.includes('ev-current') && ids.includes('ev-next'), ids.join());
  const soon = coming.items.map(m => m.start);
  assert.deepEqual(soon, [...soon].sort((a, b) => a - b), 'soonest first');
  for (const m of coming.items) assert.ok(m.state === 'upcoming' && dayKey(m.start, 'UTC') === dayKey(NOW, 'UTC'), m.id);
  assert.ok(!past.some(d => d.items.some(m => m.state === 'upcoming')), 'the days below hold past meetings only');
  assert.ok(!modelOf(s, { filter: 'ready' }).days.some(d => d.key === 'coming' || d.items.some(m => m.state === 'upcoming')), 'only All adds them');
  assert.ok(!days.includes('ev-week-1') || ids.includes('ev-week-1'), 'upcoming meetings of later days stay in Coming up');
  // Days newest first; every item sits under its own day.
  const keys = past.map(d => d.key);
  assert.deepEqual(keys, [...keys].sort().reverse());
  for (const d of past) for (const m of d.items) assert.equal(dayKey(m.start, 'UTC'), d.key);
  assert.equal(model.hiddenCount, 0);
});

test('hidden meetings leave the card and the days unless shown', () => {
  const s = snapshot();
  const hidden = { ids: ['mtg-critique', 'mtg-parnell'], series: [] };
  const model = modelOf(s, { hidden });
  const { needs, days } = idsOf(model);
  assert.ok(!needs.includes('mtg-critique') && !days.includes('mtg-critique') && !days.includes('mtg-parnell'));
  assert.equal(model.hiddenCount, 2);
  const shown = idsOf(modelOf(s, { hidden, showHidden: true }));
  assert.ok(!shown.needs.includes('mtg-critique'), 'a hidden meeting never goes back into Needs you');
  assert.ok(shown.days.includes('mtg-critique') && shown.days.includes('mtg-parnell'), 'shown greyed in their days');
});

test('listModel keeps the selected hidden meeting', () => {
  const s = snapshot();
  const model = modelOf(s, { hidden: { ids: ['mtg-parnell'], series: [] }, selected: 'mtg-parnell' });
  assert.ok(idsOf(model).days.includes('mtg-parnell'));
  assert.equal(model.hiddenCount, 1);
});

test('search finds hidden meetings', () => {
  const s = snapshot();
  const model = modelOf(s, { hidden: { ids: ['mtg-parnell'], series: [] }, q: 'parnell' });
  assert.deepEqual(idsOf(model).days, ['mtg-parnell']);
});

test('with filter needs, there is no card', () => {
  const s = snapshot();
  const model = modelOf(s, { filter: 'needs' });
  assert.deepEqual(model.needs, []);
  assert.deepEqual(idsOf(model).days.sort(), ['mtg-critique', 'mtg-northwind', 'mtg-release', 'mtg-roadmap', 'mtg-vendor']);
  assert.deepEqual(idsOf(modelOf(s, { filter: 'ready' })).days, ['mtg-parnell']);
});

test('listOrder follows the screen', () => {
  const s = snapshot();
  const model = modelOf(s);
  const order = listOrder(model, view());
  assert.deepEqual(order, [...model.now.map(m => m.id), ...model.needs.map(m => m.id), ...model.days.flatMap(d => d.items.map(m => m.id))]);
  // Opened with nothing picked: the card's first, as before the Now group; the meeting on now
  // when the card is folded.
  assert.equal(firstPick(model, view()), model.needs[0].id);
  assert.equal(firstPick(model, view({ needsFolded: true })), 'ev-current');
  const first = model.days[0];
  const folded = listOrder(model, view({ folded: { [first.key]: true } }));
  for (const m of first.items) assert.ok(!folded.includes(m.id), `${m.id} is folded away`);
  const noCard = listOrder(model, view({ needsFolded: true }));
  for (const m of model.needs) assert.ok(!noCard.includes(m.id), `${m.id} is in the folded card`);
  const hiddenModel = modelOf(s, { hidden: { ids: ['mtg-parnell'], series: [] } });
  assert.ok(!listOrder(hiddenModel, view()).includes('mtg-parnell'));
});

test('runOf gives the running job and its step; legendOf groups states for the badges', () => {
  const s = snapshot();
  assert.equal(runOf(s, 'mtg-roadmap'), null);
  const job = meetingContract().job;
  s.jobs.push({ ...job, payload: { ...job.payload, meetingId: 'mtg-roadmap', step: 'Finding tasks' } });
  s.jobs.push({ ...job, id: 'old', state: 'succeeded', payload: { ...job.payload, meetingId: 'mtg-release' } });
  s.jobs.push({ id: 'dl', kind: 'transcript_download', state: 'queued', payload: { meetingId: 'mtg-vendor' } });
  const run = runOf(s, 'mtg-roadmap');
  assert.deepEqual({ kind: run.kind, index: run.index, total: run.total, template: run.templateId }, { kind: 'meeting_notes', index: 1, total: 3, template: 'meeting-notes' });
  assert.equal(runOf(s, 'mtg-release'), null, 'a finished job is not a run');
  assert.equal(runOf(s, 'mtg-vendor').kind, 'transcript_download');
  assert.equal(legendOf('ready'), 'ready');
  assert.equal(legendOf('downloaded'), 'process');
  assert.equal(legendOf('available'), 'process');
  assert.equal(legendOf('pending'), 'busy');
  assert.equal(legendOf('downloaded', { busy: true }), 'busy');
  assert.equal(legendOf('failed'), 'attention');
  assert.equal(legendOf('blocked'), 'attention');
  assert.equal(legendOf('upcoming', { auto: true }), 'auto');
  assert.equal(legendOf('upcoming'), null);
  assert.equal(legendOf('none'), null);
  assert.equal(legendOf('offline'), null);
});

test('lineAt finds the transcript line a [hh:mm] or [hh:mm:ss] reference points at', () => {
  const segments = [{ start: 0 }, { start: 14 }, { start: 60 }, { start: 130 }, { start: 3725 }];
  // [hh:mm] as the notes input numbers the transcript: the first line said in that minute.
  assert.equal(lineAt(segments, '00:00'), 0);
  assert.equal(lineAt(segments, '00:01'), 2, 'one minute in');
  assert.equal(lineAt(segments, '00:02'), 3);
  assert.equal(lineAt(segments, '01:02'), 4);
  assert.equal(lineAt(segments, '00:05'), 3, 'nothing said that minute: the line before');
  // [hh:mm:ss]: the line being said then.
  assert.equal(lineAt(segments, '01:02:05'), 4);
  assert.equal(lineAt(segments, '00:00:20'), 1);
  assert.equal(lineAt([], '00:01'), -1);
  assert.equal(lineAt(segments, 'nonsense'), -1);
});

test('viewLines gives a transcript view’s lines in seconds from its first, as the notes job counted', () => {
  const T0 = 1_800_000_000_000;
  const t = {
    segments: [{ start: 2, text: 'Teams' }],
    recording: [{ stamp: 'a', segments: [{ start: T0, text: 'r0' }] }, { stamp: 'b', segments: [{ start: T0 + 90_000, text: 'r1' }] }],
    combined: [{ at: T0 - 5000, text: 'c0' }, { at: T0 + 60_000, text: 'c1' }],
  };
  assert.deepEqual(viewLines(t, 'recording').map(x => [x.text, x.start]), [['r0', 0], ['r1', 90]], 'the parts in order');
  assert.deepEqual(viewLines(t, 'best').map(x => [x.text, x.start]), [['c0', 0], ['c1', 65]]);
  assert.deepEqual(viewLines(t, 'teams'), t.segments, 'Teams’ seconds as they are');
  assert.deepEqual(viewLines(t, null), t.segments);
  // One source: that one, whatever is asked.
  assert.deepEqual(viewLines({ segments: [], recording: t.recording }, 'teams').map(x => x.text), ['r0', 'r1']);
  assert.deepEqual(viewLines({ segments: t.segments }, 'best'), t.segments);
  assert.deepEqual(viewLines({ error: { code: 'io' } }, 'recording'), []);
});

test('quoteLine finds the line a task quotes when the lines were numbered again', () => {
  const lines = [['Anna', 'Hello.'], ['Marek', 'Yes.'], ['Anna', 'I will book the room.'], ['Anna', 'Yes.'], ['Marek', 'Bye.']].map(([name, text]) => ({ name, text }));
  assert.equal(quoteLine(lines, 2, 'I will book the room.'), 2, 'still there');
  assert.equal(quoteLine(lines, 5, 'I will book the room.'), 2, 'moved');
  assert.equal(quoteLine(lines, 4, ' I will book the room. ', 'Anna'), 2, 'as saved, trimmed');
  // Said twice: the speaker's first, then the nearest to where it was.
  assert.equal(quoteLine(lines, 4, 'Yes.', 'Marek'), 1);
  assert.equal(quoteLine(lines, 4, 'Yes.', 'Speaker 2'), 3);
  assert.equal(quoteLine(lines, 0, 'Yes.', 'Speaker 2'), 1);
  assert.equal(quoteLine(lines, 2, 'Shall we start?'), -1, 'gone');
});

test('resolveTemplate matches meeting-rules-cases.json', () => {
  const fixture = contract('meeting-rules-cases');
  const s = { settings: fixture.settings, records: fixture.records, noteTemplates: fixture.noteTemplates };
  for (const c of fixture.cases) {
    const got = resolveTemplate({ data: c.event }, c.meeting ? { data: c.meeting } : null, s);
    assert.deepEqual({ template: got.template.id, why: got.why, rule: got.rule, auto: got.auto }, c.expected, c.name);
  }
  // Every reason reads as a sentence where the template is shown.
  const rule = resolveTemplate({ data: fixture.cases[1].event }, null, s);
  assert.equal(rule.reason, 'Rule: title contains “stand-up”');
  assert.equal(resolveTemplate({ data: fixture.cases[0].event }, { data: fixture.cases[0].meeting }, s).reason, 'Chosen for this meeting');
  assert.equal(resolveTemplate({ data: fixture.cases[6].event }, null, s).reason, 'Your default template');
});

test('parseGlossary and parseTags match glossary-parse.json', () => {
  const fixture = contract('glossary-parse');
  assert.deepEqual(parseGlossary(fixture.glossary), fixture.expected.glossary);
  assert.deepEqual(parseTags(fixture.tags), fixture.expected.tags);
  // Blanks that differ between Rust and JavaScript (a byte order mark, a next line, a no-break space).
  assert.deepEqual(parseTags(fixture.tagEdges), fixture.expected.tagEdges);
  assert.deepEqual(parseGlossary(''), { me: null, pairs: [], terms: [], people: [] });
  assert.deepEqual(parseTags('- not a tag\n* `ok`\n-`no space`'), ['ok']);
  // Unclosed bold reads nothing; a quoted "we will…" is not an alias.
  assert.deepEqual(parseGlossary('## Me\n**Ann** — “Annie”, “we will do it”\n## Terms\n- **Open bold'), { me: { name: 'Ann', aliases: ['Annie'], address: null }, pairs: [], terms: [], people: [] });
});

test('an in-person meeting with an imported transcript is in All and To do, not counted as without one', () => {
  const s = snapshot();
  const roadmap = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-roadmap');
  s.records.push({ ...roadmap, id: 'mtg-lunch', data: { ...roadmap.data, title: 'Team lunch', imported: true, transcriptIds: [] } });
  const ids = (filter, showNone = false) => meetingRows(s, filter, '', showNone, NOW).map(m => m.id);
  assert.ok(ids('all').includes('mtg-lunch'), 'All shows the imported in-person meeting');
  assert.ok(ids('process').includes('mtg-lunch'), 'To do shows it');
  assert.deepEqual(meetingCounts(s, NOW), { process: 4, attention: 2, none: 3, hidden: 0 });
  // A meeting nobody transcribed stays out of All, behind the switch.
  assert.ok(!ids('all').includes('mtg-planning') && ids('all', true).includes('mtg-planning'));
});

test('tabsOf gives four tabs with a transcript and none without', () => {
  const s = snapshot();
  const items = meetingItems(s, NOW);
  const byId = id => items.find(m => m.id === id);
  const FOUR = ['notes', 'transcript', 'tasks', 'files'];
  assert.deepEqual(TABS, FOUR);
  for (const id of ['mtg-parnell', 'mtg-roadmap', 'mtg-release', 'mtg-vendor', 'mtg-critique']) assert.deepEqual(tabsOf(byId(id)), FOUR, id);
  for (const id of ['mtg-sprint', 'mtg-northwind', 'mtg-planning', 'mtg-lunch', 'ev-next']) assert.deepEqual(tabsOf(byId(id)), [], id);
  // A save running for a waiting meeting: its tabs show what comes in.
  assert.deepEqual(tabsOf({ ...byId('mtg-sprint'), run: { kind: 'transcript_download' } }), FOUR);
  assert.deepEqual(tabsOf({ ...byId('mtg-sprint'), run: { kind: 'transcript_check' } }), []);
});

test('a #/meetings/<id>/people hash opens notes', () => {
  assert.deepEqual(parseHash('#/meetings/x/people'), { route: 'meetings', meetingId: 'x', tab: null });
});

test('hiddenCount counts what Show would bring back', () => {
  const s = snapshot();
  for (const id of ['mtg-parnell', 'mtg-planning', 'ev-week-1']) s.records.find(r => r.kind === 'event' && r.id === id).data.seriesId = 'series-sync';
  const hidden = { ids: [], series: ['series-sync'] };
  // Parnell is in All; Quarterly planning has no transcript (behind its own switch); the
  // upcoming one is later this week (in Coming up).
  assert.equal(modelOf(s, { hidden }).hiddenCount, 1);
  assert.equal(modelOf(s, { hidden, showNone: true }).hiddenCount, 2);
  assert.equal(modelOf(s, { hidden, filter: 'upcoming' }).hiddenCount, 1, 'Coming up counts its own');
  assert.equal(modelOf(s, { hidden, q: 'zzz' }).hiddenCount, 0, 'a search counts what matches');
});

test('meeting writes show before native has them: the switch, the template, the main document, a run, a stop', () => {
  const s = snapshot();
  const item = (snap, id) => meetingItems(snap, NOW).find(m => m.id === id);
  const tpl = (snap, id) => { const m = item(snap, id); return resolveTemplate(m.ev, m.rec, snap); };
  // The switch and the template, on a meeting with a record and on one without (only its event).
  assert.equal(tpl(previewMeetingSet(s, { meetingId: 'mtg-sprint', auto: true }), 'mtg-sprint').auto, true);
  const chosen = previewMeetingSet(s, { meetingId: 'mtg-sprint', template: 'short-summary' });
  assert.deepEqual([tpl(chosen, 'mtg-sprint').id, tpl(chosen, 'mtg-sprint').why], ['short-summary', 'meeting']);
  assert.notEqual(tpl(previewMeetingSet(chosen, { meetingId: 'mtg-sprint', template: null }), 'mtg-sprint').why, 'meeting');
  assert.equal(tpl(previewMeetingSet(chosen, { meetingId: 'mtg-sprint', auto: null }), 'mtg-sprint').asked, false, 'auto: null goes back to the rule or setting');
  const upcoming = previewMeetingSet(s, { meetingId: 'ev-next', auto: true });
  assert.equal(tpl(upcoming, 'ev-next').auto, true);
  assert.equal(item(upcoming, 'ev-next').state, 'upcoming');
  assert.equal(previewMeetingSet(s, { meetingId: 'nowhere', auto: true }), null);
  // Make main and delete: the picker follows; the last document gone means no notes yet.
  const docs = item(s, 'mtg-parnell').rec.data.docs;
  assert.equal(docs.length, 2);
  const main = previewMeetingDoc(s, { meetingId: 'mtg-parnell', docId: docs[1].id, action: 'main' });
  assert.equal(item(main, 'mtg-parnell').rec.data.main, docs[1].id);
  const one = previewMeetingDoc(main, { meetingId: 'mtg-parnell', docId: docs[1].id, action: 'delete' });
  assert.deepEqual([item(one, 'mtg-parnell').rec.data.docs.map(d => d.id), item(one, 'mtg-parnell').rec.data.main], [[docs[0].id], docs[0].id]);
  const none = previewMeetingDoc(one, { meetingId: 'mtg-parnell', docId: docs[0].id, action: 'delete' });
  assert.equal(item(none, 'mtg-parnell').state, 'downloaded');
  assert.equal(previewMeetingDoc(s, { meetingId: 'mtg-parnell', docId: docs[0].id, action: 'edit', text: 'x' }), null);
  // Make notes and Try again: the meeting's run shows at once; Stop ends it at once.
  const run = previewRun('meeting_notes')(s, { meetingId: 'mtg-vendor', templateId: 'short-summary' }, { operationId: 'op-1' });
  assert.deepEqual([runOf(run, 'mtg-vendor').kind, runOf(run, 'mtg-vendor').templateId], ['meeting_notes', 'short-summary']);
  assert.equal(runOf(previewRun('transcript_download')(s, { meetingId: 'mtg-vendor' }, { operationId: 'op-2' }), 'mtg-vendor').kind, 'transcript_download');
  const stopped = previewJobCancel(run, { id: runOf(run, 'mtg-vendor').id });
  assert.equal(runOf(stopped, 'mtg-vendor'), null);
  assert.equal(previewJobCancel(s, { id: 'no-such-job' }), null);
  // The snapshot it came from stays as it was.
  assert.equal(runOf(s, 'mtg-vendor'), null);
  assert.equal(item(s, 'mtg-parnell').rec.data.docs.length, 2);
});

// ---------------------------------------------------------------- catching up missed meetings

const SEC = ms => Math.floor(ms / 1000);
const ev = (id, endMs, data = {}) => ({ id, kind: 'event', data: { ...event(data).data, title: id, start: iso(endMs - HOUR / 2), end: iso(endMs) } });
const rec = (id, data) => ({ id, kind: 'meeting', data: { eventId: id, title: id, ...data } });
const withRecords = records => { const s = snapshot(); s.records = records; s.jobs = []; return s; };
const itemOf = (s, id) => meetingItems(s, NOW).find(m => m.id === id);

test('unchecked marks ended Teams meetings Connect never checked', () => {
  const end = NOW - 25 * HOUR;
  const s = withRecords([
    ev('never', end),
    ev('before-end', end), rec('before-end', { state: 'none', checkedAt: SEC(end) - 600 }),
    ev('really-none', end), rec('really-none', { state: 'none', checkedAt: SEC(end) + 600 }),
    ev('in-person', end, { joinUrl: null, isOnlineMeeting: false, attendees: [{ name: 'Ana', address: 'ana@example.test', type: 'required' }] }),
    ev('declined', end, { response: 'declined' }),
    ev('waiting', NOW - HOUR),
  ]);
  assert.equal(itemOf(s, 'never').unchecked, true);
  assert.equal(itemOf(s, 'before-end').unchecked, true);
  assert.equal(itemOf(s, 'really-none').unchecked, false);
  assert.equal(itemOf(s, 'in-person').unchecked, false);
  assert.equal(itemOf(s, 'declined').unchecked, false);
  assert.equal(itemOf(s, 'waiting').unchecked, false);
  // Transcripts off: Check now couldn't run, so nothing offers it.
  s.connection = { ...s.connection, enabled: (s.connection.enabled || []).filter(x => x !== 'transcripts') };
  assert.equal(itemOf(s, 'never').unchecked, false);
});

test('a missed check that did not get through reads pending for a day, then unchecked', () => {
  const end = NOW - 3 * 24 * HOUR;
  const missed = at => rec('m', { state: 'none', checkedAt: SEC(NOW) - 60, error: { code: 'throttled', message: 'Busy' }, missed: { from: SEC(end) - 3600, to: SEC(NOW) - 7200, at } });
  let s = withRecords([ev('m', end), missed(SEC(NOW) - 3600)]);
  assert.equal(itemOf(s, 'm').state, 'pending');
  assert.equal(itemOf(s, 'm').missed.at, SEC(NOW) - 3600);
  s = withRecords([ev('m', end), missed(SEC(NOW) - 25 * 3600)]);
  assert.equal(itemOf(s, 'm').state, 'none');
  assert.equal(itemOf(s, 'm').unchecked, true);
});

/** Two caught-up gaps: G1 (two meetings, one with a transcript), G2 (one meeting, saved). */
function caughtUp() {
  const G1 = SEC(NOW) - 5 * 24 * 3600, G2 = SEC(NOW) - 3600;
  const s = withRecords([
    ev('a', NOW - 6 * 24 * HOUR), rec('a', { state: 'downloaded', missed: { from: G1 - 9000, to: G1, at: G1 } }),
    ev('b', NOW - 6 * 24 * HOUR - HOUR), rec('b', { state: 'none', checkedAt: G1 + 60, missed: { from: G1 - 9000, to: G1, at: G1 } }),
    ev('c', NOW - 30 * HOUR), rec('c', { state: 'downloaded', missed: { from: G2 - 90000, to: G2, at: G2 } }),
    ev('d', NOW - 40 * HOUR), rec('d', { state: 'downloaded' }),
  ]);
  s.meetingsWatch = { watchedAt: SEC(NOW), waiting: null, gaps: [{ from: G1 - 9000, to: G1, at: G1, count: 2 }, { from: G2 - 90000, to: G2, at: G2, count: 1 }] };
  return { s, G1, G2 };
}

test('catchUpLine joins unclosed gaps', () => {
  const { s, G1, G2 } = caughtUp();
  const items = meetingItems(s, NOW);
  const all = catchUpLine(s, 0, items, NOW);
  assert.deepEqual(
    { from: all.from, to: all.to, at: all.at, total: all.total, found: all.found, toDo: all.toDo, busy: all.busy },
    { from: (G1 - 9000) * 1000, to: G2 * 1000, at: G2, total: 3, found: 2, toDo: ['c', 'a'], busy: false },
  );
  const newer = catchUpLine(s, G1, items, NOW);
  assert.deepEqual([newer.from, newer.to, newer.total, newer.toDo], [(G2 - 90000) * 1000, G2 * 1000, 1, ['c']]);
  assert.equal(catchUpLine(s, G2, items, NOW), null);
  assert.equal(catchUpLine({ ...s, meetingsWatch: null }, 0, items, NOW), null);
});

test('catchUpLine is busy while missed checks run or a gap waits', () => {
  const { s, G2 } = caughtUp();
  s.jobs = [{ id: 'j', kind: 'transcript_check', state: 'queued', key: 'transcript_check:missed:e9:1', payload: { meetingId: 'e9', missed: { from: 1, to: G2, at: G2 } } }];
  assert.equal(catchUpLine(s, 0, meetingItems(s, NOW), NOW).busy, true);
  s.jobs = [];
  s.meetingsWatch = { ...s.meetingsWatch, waiting: { from: SEC(NOW) - 900, to: SEC(NOW) } };
  assert.equal(catchUpLine(s, 0, meetingItems(s, NOW), NOW).busy, true);
});

test('catchUpLine waits quietly for a gap while reading transcripts is off', () => {
  const { s } = caughtUp();
  s.meetingsWatch = { ...s.meetingsWatch, waiting: { from: SEC(NOW) - 900, to: SEC(NOW) } };
  s.connection = { ...s.connection, enabled: (s.connection.enabled || []).filter(x => x !== 'transcripts') };
  // Native doesn't catch up while reading is off: the line keeps what it found, with Choose notes.
  const line = catchUpLine(s, 0, meetingItems(s, NOW), NOW);
  assert.equal(line.busy, false);
  assert.deepEqual(line.toDo, ['c', 'a']);
});

test('catchUpLine leaves hidden meetings out of Choose notes but still counts them', () => {
  const { s } = caughtUp();
  const line = catchUpLine(s, 0, meetingItems(s, NOW), NOW, { ids: ['c'], series: [] });
  assert.deepEqual([line.found, line.toDo], [2, ['a']]);
  assert.deepEqual(catchUpLine(s, 0, meetingItems(s, NOW), NOW, { ids: ['a', 'c'], series: [] }).toDo, []);
});

test('catchUpLine counts the meetings it could not read apart from those without a transcript', () => {
  const { s, G1, G2 } = caughtUp();
  const g1 = { from: G1 - 9000, to: G1, at: G1 };
  const g2 = { from: G2 - 90000, to: G2, at: G2 };
  // Teams refused one; another's check never got through and stopped retrying a day later.
  s.records.push(
    ev('guest', NOW - 31 * HOUR), rec('guest', { state: 'blocked', error: { code: 'transcript_blocked', message: 'Guests can’t read it' }, missed: g2 }),
    ev('offline', NOW - 6 * 24 * HOUR - 2 * HOUR), rec('offline', { state: 'none', checkedAt: G1 + 60, error: { code: 'offline', message: 'Offline' }, missed: g1 }),
  );
  let line = catchUpLine(s, 0, meetingItems(s, NOW), NOW);
  assert.deepEqual([line.found, line.unread, line.busy], [2, 2, false]);
  // Still retrying: the check is pending, not unread.
  s.records.find(r => r.id === 'offline' && r.kind === 'meeting').data.missed = g2;
  line = catchUpLine(s, 0, meetingItems(s, NOW), NOW);
  assert.deepEqual([line.unread, line.busy], [1, true]);
});

test("pickerGroups puts the line's meetings first", () => {
  const { s } = caughtUp();
  const items = meetingItems(s, NOW);
  const model = listModel(s, newMeetingsView(), { now: NOW, zone: 'UTC', items });
  const groups = pickerGroups(model, catchUpLine(s, 0, items, NOW));
  assert.deepEqual(groups.missed.map(m => m.id), ['c', 'a']);
  assert.deepEqual(groups.earlier.map(m => m.id), ['d']);
  assert.deepEqual(pickerGroups(model, null).missed, []);
});

test('a check that never reached Teams offers Check now again', () => {
  const end = NOW - 30 * HOUR;
  const checked = error => withRecords([ev('m', end), rec('m', { state: 'none', checkedAt: SEC(NOW) - 60, error })]);
  assert.equal(itemOf(checked({ code: 'offline', message: 'Microsoft sign-in service is unavailable.' }), 'm').unchecked, true);
  assert.equal(itemOf(checked({ code: 'throttled', message: 'Busy' }), 'm').unchecked, true);
  // Teams answered: nobody transcribed it, or its organizer's Teams doesn't share it.
  assert.equal(itemOf(checked(null), 'm').unchecked, false);
  assert.equal(itemOf(checked({ code: 'transcript_blocked', message: 'Blocked' }), 'm').unchecked, false);
});

test('catchUpLine stays quiet after a short gap that found nothing', () => {
  const G = SEC(NOW) - 600;
  const night = (hours, jobs = []) => {
    const missed = { from: G - hours * 3600, to: G, at: G };
    const s = withRecords([ev('n', NOW - 14 * HOUR), rec('n', { state: 'none', checkedAt: G + 30, missed })]);
    s.meetingsWatch = { watchedAt: SEC(NOW), waiting: null, gaps: [{ ...missed, count: 1 }] };
    s.jobs = jobs;
    return catchUpLine(s, 0, meetingItems(s, NOW), NOW);
  };
  assert.equal(night(15), null, 'a night with nothing found');
  // Still catching up, or a day or longer: the line shows, also with nothing found.
  assert.equal(night(15, [{ id: 'j', kind: 'transcript_check', state: 'queued', payload: { meetingId: 'n', missed: { at: G } } }]).busy, true);
  assert.deepEqual([night(30).found, night(30).total], [0, 1]);
});

test('catchUpLine counts only the meetings of the gaps it keeps', () => {
  const { s, G2 } = caughtUp();
  // G1 fell out of the ten kept gaps: its meetings no longer count.
  s.meetingsWatch.gaps = s.meetingsWatch.gaps.filter(g => g.at === G2);
  const line = catchUpLine(s, 0, meetingItems(s, NOW), NOW);
  assert.deepEqual([line.total, line.found, line.toDo], [1, 1, ['c']]);
});

test('a recorded meeting has tabs and waits for notes only while recording is on', () => {
  const at = new Date(NOW - 2 * 3_600_000).toISOString();
  const end = new Date(NOW - 3_600_000).toISOString();
  const call = (data = {}) => ({ id: 'call:2026-11-18_132000', kind: 'meeting', connectionId: null, workspaceId: 'personal', source: 'local', revision: 'r', data: { eventId: 'call:2026-11-18_132000', title: 'Call with Anna', start: at, end, state: 'pending', adhoc: { people: ['Anna'] }, recordings: [{ stamp: '2026-11-18_132000', start: 1, end: 2, state: 'ready' }], ...data } });
  const itemOf = (s, rec) => meetingItems({ ...s, records: [...s.records, rec] }, NOW).find(m => m.id === rec.id);
  const off = itemOf(snapshot(), call());
  assert.equal(off.state, 'pending', 'feature off: as today');
  assert.equal(off.recorded, undefined);
  assert.deepEqual(tabsOf(off), []);
  const on = itemOf({ ...snapshot(), features: ['recording'] }, call());
  assert.equal(on.state, 'downloaded', 'a transcript without notes');
  assert.equal(on.recorded, true);
  assert.deepEqual(tabsOf(on), TABS);
  // Still being transcribed, or failed (C-I1): its tabs show where the recording stands, and an
  // ad-hoc call never waits for Teams.
  const busy = itemOf({ ...snapshot(), features: ['recording'] }, call({ recordings: [{ stamp: 'x', start: 1, state: 'transcribing' }] }));
  assert.equal(busy.state, 'none', 'Teams keeps no transcript of an ad-hoc call');
  assert.equal(busy.recWait, 'transcribing');
  assert.deepEqual(tabsOf(busy), TABS);
  assert.ok(inLane(busy, 'all'), 'listed while it is transcribed');
  const failed = itemOf({ ...snapshot(), features: ['recording'] }, call({ recordings: [{ stamp: 'x', start: 1, state: 'failed', error: { code: 'speech_failed', message: 'No.' } }] }));
  assert.equal(failed.recWait, 'failed');
  assert.ok(inLane(failed, 'needs'), 'a failed transcription needs you');
  const live = itemOf({ ...snapshot(), features: ['recording'] }, call({ end: null, state: 'upcoming', recordings: [{ stamp: 'x', start: 1, state: 'recording' }] }));
  assert.equal(live.recWait, 'recording');
  assert.deepEqual(tabsOf(live), TABS);
  // Feature off: as today, parts and all.
  const offBusy = itemOf(snapshot(), call({ recordings: [{ stamp: 'x', start: 1, state: 'transcribing' }] }));
  assert.deepEqual([offBusy.state, offBusy.recWait, tabsOf(offBusy)], ['pending', undefined, []]);
  // With notes, its stored state stands.
  assert.equal(itemOf({ ...snapshot(), features: ['recording'] }, call({ state: 'ready', docs: [{ id: 'meeting-notes' }] })).state, 'ready');
});

test('an in-person meeting recorded in the room shows while it is on and waits for notes after', () => {
  const room = (end, parts) => {
    const at = { title: 'Planning day', start: iso(NOW - HOUR), end: iso(end) };
    return [
      { id: 'room', kind: 'event', data: { ...at, joinUrl: null, isOnlineMeeting: false, attendees: [{ name: 'Anna Koval', address: 'anna@example.test' }] } },
      // Native stores a meeting without a Teams link as `offline` from its record's start.
      { id: 'room', kind: 'meeting', connectionId: 'c', workspaceId: 'personal', source: 'graph', revision: 'r', data: { eventId: 'room', ...at, state: 'offline', recordings: parts } },
    ];
  };
  const withRoom = (end, parts) => {
    const s = { ...snapshot(), features: ['recording'] };
    return { ...s, records: [...s.records, ...room(end, parts)] };
  };
  // On now and being recorded: upcoming, in the Now group on top (its row says Recording now).
  const on = withRoom(NOW + HOUR, [{ stamp: 'a', start: 1, state: 'transcribing' }, { stamp: 'b', start: 2, state: 'recording' }]);
  assert.equal(meetingItems(on, NOW).find(m => m.id === 'room').state, 'upcoming');
  assert.ok(modelOf(on).now.some(m => m.id === 'room'), 'listed while it is on');
  // Over, with its transcript made on this computer: it waits for notes, as a saved transcript does.
  const over = meetingItems(withRoom(NOW - 60_000, [{ stamp: 'a', start: 1, state: 'ready' }]), NOW).find(m => m.id === 'room');
  assert.equal(over.state, 'downloaded');
  assert.ok(inLane(over, 'needs'));
  // Over and never recorded: not a Teams meeting, as before.
  assert.equal(meetingItems(withRoom(NOW - 60_000, []), NOW).find(m => m.id === 'room').state, 'offline');
});

test('on now: by the calendar times, not all-day, cancelled or declined; or being recorded, past its end too', () => {
  const s = { ...snapshot(), features: ['recording'] };
  const ev = (id, start, end, extra = {}) => ({ id, kind: 'event', data: { title: id, start: iso(start), end: iso(end), joinUrl: 'https://teams.microsoft.com/l/meetup-join/x', isOnlineMeeting: true, ...extra } });
  s.records.push(
    ev('on', NOW - 10 * 60_000, NOW + 20 * 60_000),
    ev('all-day', NOW - HOUR, NOW + 5 * HOUR, { allDay: true }),
    ev('cancelled', NOW - 10 * 60_000, NOW + 20 * 60_000, { cancelled: true }),
    ev('declined', NOW - 10 * 60_000, NOW + 20 * 60_000, { response: 'declined' }),
    ev('over', NOW - HOUR, NOW - 60_000),
    ev('recorded', NOW - HOUR, NOW - 5 * 60_000),
  );
  s.recorder = { state: 'recording', meetingId: 'recorded', stamp: 'x', since: (NOW - HOUR) / 1000 };
  const items = meetingItems(s, NOW);
  const onNow = id => items.find(m => m.id === id)?.onNow;
  assert.equal(onNow('on'), true);
  for (const id of ['all-day', 'cancelled', 'declined', 'over']) assert.notEqual(onNow(id), true, id);
  assert.equal(onNow('recorded'), true, 'a call still recorded after its end');
  assert.equal(items.find(m => m.id === 'recorded').recording, true);
  // The list: soonest first, only in All, and a hidden one only when hidden meetings show.
  const model = modelOf(s);
  assert.deepEqual(model.now.map(m => m.id), ['recorded', 'ev-current', 'on']);
  for (const m of model.now) assert.ok(!model.days.some(d => d.items.includes(m)) && !model.needs.includes(m), `${m.id} once`);
  assert.deepEqual(modelOf(s, { filter: 'upcoming' }).now, []);
  assert.ok(!modelOf(s, { hidden: { ids: ['on'], series: [] } }).now.some(m => m.id === 'on'));
  assert.ok(modelOf(s, { hidden: { ids: ['on'], series: [] }, showHidden: true }).now.some(m => m.id === 'on'));
  // Without the recording feature the recorder names nothing.
  assert.equal(meetingItems({ ...s, features: [] }, NOW).find(m => m.id === 'recorded').onNow, false);
});

test('meetingTasks_uses_provider_meetingId', () => {
  const s = {
    records: [{ id: 'c1', kind: 'commitment', data: { text: 'Local', status: 'todo', meetingId: 'mt1' } }],
    taskProvider: { plugin: 'todoist', name: 'Todoist', state: 'read', inUse: true, tasks: [{ id: 'p1', text: 'P', status: 'todo', meetingId: 'mt1' }, { id: 'p2', text: 'Q', status: 'todo', meetingId: null }] },
  };
  assert.deepEqual(meetingTasks(s, 'mt1').map(r => r.id), ['p1']);
  assert.deepEqual([...tasksByMeeting(s)].map(([k, v]) => [k, v.map(r => r.id)]), [['mt1', ['p1']]]);
});
