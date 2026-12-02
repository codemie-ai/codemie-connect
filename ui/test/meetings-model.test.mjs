// The Meetings page's pure model: states without a record, the lanes, the hash, and the JS
// mirrors of native's template choice and glossary reading (checked against native's answers).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  editDirty, linkPanel, tabPart, meetingState, meetingRows, meetingCounts, parseHash, meetingHash, paneForView, resolveTemplate, parseGlossary, parseTags, runOf, legendOf, lineAt, FILTERS,
  readHidden, isHidden, seriesOf, listModel, listOrder, newMeetingsView, meetingItems, hasTranscript, previewMeetingSet, previewMeetingDoc, previewRun, previewJobCancel,
  docTemplateKind, templateLinkLabel, rulesOf, tasksByMeeting,
} from '../workspace/meetings-model.js';
import { makeNotesForm, meetingContext, summaryPane, tplChip } from '../workspace/view-meeting-tabs.js';
import { summaryTabs } from '../workspace/meeting-view-model.js';
import { meetings } from '../workspace/view-meetings.js';
import { meetingSections } from '../workspace/view-meeting-sections.js';
import { newTasksView } from '../workspace/tasks-model.js';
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

test('old meeting links open the same content; a link with no pane, or an unknown one, leaves it to the setting', () => {
  // /notes, /transcript, /files and /tasks open the pane of the same name; /people (gone) and a
  // bare meeting link leave the pane null, for "Open a meeting on" to decide.
  for (const pane of ['notes', 'transcript', 'files', 'tasks']) {
    assert.deepEqual(parseHash(`#/meetings/mtg-x/${pane}`), { route: 'meetings', meetingId: 'mtg-x', pane });
  }
  assert.deepEqual(parseHash('#/meetings/mtg-x/people'), { route: 'meetings', meetingId: 'mtg-x', pane: null });
  assert.deepEqual(parseHash('#/meetings/mtg-x'), { route: 'meetings', meetingId: 'mtg-x', pane: null });
  assert.equal(meetingHash('a b', 'summary'), '#/meetings/a%20b/summary');
  for (const id of ['AAMkADk0/Zj+Rk==', 'an id with spaces', '100% done', 'ev-standup']) {
    const hash = meetingHash(id, 'transcript', 'default');
    assert.equal(hash, `#/meetings/${encodeURIComponent(id)}/transcript`);
    assert.deepEqual(parseHash(hash), { route: 'meetings', meetingId: id, pane: 'transcript' });
  }
  assert.equal(meetingHash(null, 'notes'), '#/meetings');
  assert.equal(meetingHash('a/b', 'notes', 'default'), '#/meetings/a%2Fb/notes');
  assert.equal(meetingHash('a/b', 'notes'), '#/meetings/a%2Fb/summary');
  assert.deepEqual(parseHash('#/meetings'), { route: 'meetings', meetingId: null, pane: null });
  assert.deepEqual(parseHash('#/meetings/x/bogus'), { route: 'meetings', meetingId: 'x', pane: null }, 'an unknown pane');
  assert.deepEqual(parseHash('#/meetings/%E0%A4%A/notes'), { route: 'meetings', meetingId: null, pane: 'notes' }, 'a broken id');
  assert.deepEqual(parseHash('#/settings/ai'), { route: 'settings', meetingId: null, pane: 'ai' });
  assert.deepEqual(parseHash('#/tasks'), { route: 'tasks', meetingId: null, pane: null });
  assert.deepEqual(parseHash('#/nowhere/x'), { route: 'today', meetingId: null, pane: 'x' });
  assert.deepEqual(parseHash(''), { route: null, meetingId: null, pane: null });
});

test('lanes: All hides no-transcript meetings unless showNone; To do counts available+downloaded', () => {
  const s = snapshot();
  const ids = (filter, q = '', showNone = false) => meetingRows(s, filter, q, showNone, NOW).map(m => m.id);
  assert.deepEqual(FILTERS, [['all', 'All meetings'], ['needs', 'Needs you'], ['ready', 'With notes'], ['upcoming', 'Coming up']]);
  const all = ids('all');
  for (const id of ['mtg-philips', 'mtg-roadmap', 'mtg-release', 'mtg-vendor', 'mtg-northwind', 'mtg-critique']) assert.ok(all.includes(id), `All shows ${id}`);
  // Still waiting for Teams (mtg-sprint) or done waiting (ev-standup, ended over two hours ago): no transcript.
  for (const id of ['mtg-planning', 'mtg-lunch', 'mtg-sprint', 'ev-standup', 'ev-next', 'ev-current']) assert.ok(!all.includes(id), `All hides ${id}`);
  // Newest first.
  const starts = meetingRows(s, 'all', '', false, NOW).map(m => m.start);
  assert.deepEqual(starts, [...starts].sort((a, b) => b - a));
  const withNone = ids('all', '', true);
  for (const id of ['mtg-planning', 'mtg-lunch', 'mtg-sprint', 'ev-standup']) assert.ok(withNone.includes(id), `showNone lists ${id}`);
  assert.ok(!withNone.includes('ev-next'), 'upcoming ones stay in Upcoming');
  assert.deepEqual(ids('process').sort(), ['mtg-release', 'mtg-roadmap', 'mtg-vendor']);
  assert.deepEqual(ids('ready'), ['mtg-philips']);
  assert.deepEqual(ids('attention').sort(), ['mtg-critique', 'mtg-northwind']);
  const upcoming = ids('upcoming');
  assert.ok(upcoming.includes('ev-next') && upcoming.includes('ev-current') && upcoming.includes('ev-week-1'), upcoming.join());
  assert.ok(upcoming.indexOf('ev-current') < upcoming.indexOf('ev-next'), 'upcoming soonest first');
  // Counts for the filters: To do and Needs you; none for the switch.
  assert.deepEqual(meetingCounts(s, NOW), { process: 3, attention: 2, none: 4, hidden: 0 });
  // Search: titles and people.
  assert.deepEqual(ids('all', 'PHILIPS'), ['mtg-philips']);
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
  assert.equal(seriesOf(byId('mtg-philips')), null);
  assert.equal(isHidden(byId('mtg-philips'), { ids: ['mtg-philips'], series: [] }), true);
  assert.equal(isHidden(byId('mtg-roadmap'), { ids: ['mtg-philips'], series: [] }), false);
  const series = { ids: [], series: ['series-review'] };
  assert.equal(isHidden(byId('mtg-roadmap'), series), true);
  assert.equal(isHidden(byId('mtg-critique'), series), true, 'every occurrence of the series');
  assert.equal(isHidden(byId('mtg-philips'), series), false);
  assert.equal(isHidden(byId('mtg-philips'), undefined), false);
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
  assert.ok(days.includes('mtg-philips'));
  // Today's meetings still to come (ev-current is going on, ev-next later) come first, in their own group, soonest first.
  const [coming, ...past] = model.days;
  assert.equal(coming.key, 'coming');
  assert.equal(coming.label, 'Coming up');
  const ids = coming.items.map(m => m.id);
  assert.ok(ids.includes('ev-current') && ids.includes('ev-next') && ids.indexOf('ev-current') < ids.indexOf('ev-next'), ids.join());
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
  const hidden = { ids: ['mtg-critique', 'mtg-philips'], series: [] };
  const model = modelOf(s, { hidden });
  const { needs, days } = idsOf(model);
  assert.ok(!needs.includes('mtg-critique') && !days.includes('mtg-critique') && !days.includes('mtg-philips'));
  assert.equal(model.hiddenCount, 2);
  const shown = idsOf(modelOf(s, { hidden, showHidden: true }));
  assert.ok(!shown.needs.includes('mtg-critique'), 'a hidden meeting never goes back into Needs you');
  assert.ok(shown.days.includes('mtg-critique') && shown.days.includes('mtg-philips'), 'shown greyed in their days');
});

test('listModel keeps the selected hidden meeting', () => {
  const s = snapshot();
  const model = modelOf(s, { hidden: { ids: ['mtg-philips'], series: [] }, selected: 'mtg-philips' });
  assert.ok(idsOf(model).days.includes('mtg-philips'));
  assert.equal(model.hiddenCount, 1);
});

test('search finds hidden meetings', () => {
  const s = snapshot();
  const model = modelOf(s, { hidden: { ids: ['mtg-philips'], series: [] }, q: 'philips' });
  assert.deepEqual(idsOf(model).days, ['mtg-philips']);
});

test('with filter needs, there is no card', () => {
  const s = snapshot();
  const model = modelOf(s, { filter: 'needs' });
  assert.deepEqual(model.needs, []);
  assert.deepEqual(idsOf(model).days.sort(), ['mtg-critique', 'mtg-northwind', 'mtg-release', 'mtg-roadmap', 'mtg-vendor']);
  assert.deepEqual(idsOf(modelOf(s, { filter: 'ready' })).days, ['mtg-philips']);
});

test('listOrder follows the screen', () => {
  const s = snapshot();
  const model = modelOf(s);
  const order = listOrder(model, view());
  assert.deepEqual(order, [...model.needs.map(m => m.id), ...model.days.flatMap(d => d.items.map(m => m.id))]);
  const first = model.days[0];
  const folded = listOrder(model, view({ folded: { [first.key]: true } }));
  for (const m of first.items) assert.ok(!folded.includes(m.id), `${m.id} is folded away`);
  const noCard = listOrder(model, view({ needsFolded: true }));
  for (const m of model.needs) assert.ok(!noCard.includes(m.id), `${m.id} is in the folded card`);
  const hiddenModel = modelOf(s, { hidden: { ids: ['mtg-philips'], series: [] } });
  assert.ok(!listOrder(hiddenModel, view()).includes('mtg-philips'));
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

test('the meeting view settings fixture: defaults, a dedupe and a delete unpin', () => {
  const fixture = contract('meeting-view-settings');
  assert.deepEqual(fixture.default, { sidePanel: 'items', summaryTabs: [] });
  assert.deepEqual(fixture.updated.summaryTabs, ['short-summary', 'custom-formal', 'plugin:podervianskyi']);
  assert.ok(!fixture.afterTemplateDelete.summaryTabs.includes('custom-formal'));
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

test('hasTranscript is true with a transcript (saved, saving or found), false before', () => {
  const s = snapshot();
  const items = meetingItems(s, NOW);
  const byId = id => items.find(m => m.id === id);
  for (const id of ['mtg-philips', 'mtg-roadmap', 'mtg-release', 'mtg-vendor', 'mtg-critique']) assert.equal(hasTranscript(byId(id)), true, id);
  for (const id of ['mtg-sprint', 'mtg-northwind', 'mtg-planning', 'mtg-lunch', 'ev-next']) assert.equal(hasTranscript(byId(id)), false, id);
  // A save running for a waiting meeting: it has one as soon as it's running; a different job, not yet.
  assert.equal(hasTranscript({ ...byId('mtg-sprint'), run: { kind: 'transcript_download' } }), true);
  assert.equal(hasTranscript({ ...byId('mtg-sprint'), run: { kind: 'transcript_check' } }), false);
});

test('hiddenCount counts what Show would bring back', () => {
  const s = snapshot();
  for (const id of ['mtg-philips', 'mtg-planning', 'ev-week-1']) s.records.find(r => r.kind === 'event' && r.id === id).data.seriesId = 'series-sync';
  const hidden = { ids: [], series: ['series-sync'] };
  // Philips is in All; Quarterly planning has no transcript (behind its own switch); the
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
  const docs = item(s, 'mtg-philips').rec.data.docs;
  assert.equal(docs.length, 2);
  const main = previewMeetingDoc(s, { meetingId: 'mtg-philips', docId: docs[1].id, action: 'main' });
  assert.equal(item(main, 'mtg-philips').rec.data.main, docs[1].id);
  const one = previewMeetingDoc(main, { meetingId: 'mtg-philips', docId: docs[1].id, action: 'delete' });
  assert.deepEqual([item(one, 'mtg-philips').rec.data.docs.map(d => d.id), item(one, 'mtg-philips').rec.data.main], [[docs[0].id], docs[0].id]);
  const none = previewMeetingDoc(one, { meetingId: 'mtg-philips', docId: docs[0].id, action: 'delete' });
  assert.equal(item(none, 'mtg-philips').state, 'downloaded');
  assert.equal(previewMeetingDoc(s, { meetingId: 'mtg-philips', docId: docs[0].id, action: 'edit', text: 'x' }), null);
  // Make notes and Try again: the meeting's run shows at once; Stop ends it at once.
  const run = previewRun('meeting_notes')(s, { meetingId: 'mtg-vendor', templateId: 'short-summary' }, { operationId: 'op-1' });
  assert.deepEqual([runOf(run, 'mtg-vendor').kind, runOf(run, 'mtg-vendor').templateId], ['meeting_notes', 'short-summary']);
  assert.equal(runOf(previewRun('transcript_download')(s, { meetingId: 'mtg-vendor' }, { operationId: 'op-2' }), 'mtg-vendor').kind, 'transcript_download');
  const stopped = previewJobCancel(run, { id: runOf(run, 'mtg-vendor').id });
  assert.equal(runOf(stopped, 'mtg-vendor'), null);
  assert.equal(previewJobCancel(s, { id: 'no-such-job' }), null);
  // The snapshot it came from stays as it was.
  assert.equal(runOf(s, 'mtg-vendor'), null);
  assert.equal(item(s, 'mtg-philips').rec.data.docs.length, 2);
});

test('each view maps the pane it is given', () => {
  assert.deepEqual(['summary', 'notes', 'transcript', 'tasks', 'files', 'nope', null].map(p => paneForView(p, 'default')),
    ['notes', 'notes', 'transcript', 'tasks', 'files', null, null]);
  for (const p of ['summary', 'notes', 'transcript', 'tasks', 'files', 'nope', null, undefined]) assert.equal(paneForView(p, 'compact'), 'summary', String(p));
});

test('Compact reads every part and writes only the summary', () => {
  assert.deepEqual(['summary', 'notes', 'transcript', 'files', 'tasks', 'people'].map(linkPanel), [null, null, 'transcript', 'files', 'items', null]);
  for (const part of ['items', 'toString', '', null, undefined]) assert.equal(linkPanel(part), null, String(part));
  for (const pane of ['transcript', 'files', null]) assert.equal(meetingHash('m 1', pane, 'compact'), '#/meetings/m%201/summary');
});

test('the part of a link to what a narrow section shows opens it, in Compact and in Default', () => {
  assert.deepEqual(['summary', 'items', 'transcript', 'files'].map(tabPart), ['summary', 'tasks', 'transcript', 'files']);
  for (const tab of ['items', 'transcript', 'files']) assert.equal(linkPanel(tabPart(tab)), tab);
  assert.deepEqual(['summary', 'items', 'transcript', 'files'].map(tab => paneForView(tabPart(tab), 'default')), ['notes', 'tasks', 'transcript', 'files']);
});

test('the hash names a section in Default (Notes when none), and the summary in Compact', () => {
  assert.equal(meetingHash('m', 'transcript', 'default'), '#/meetings/m/transcript');
  assert.equal(meetingHash('m', 'summary', 'default'), '#/meetings/m/notes');
  assert.equal(meetingHash('m', null, 'default'), '#/meetings/m/notes');
  assert.equal(meetingHash('m', 'nope', 'default'), '#/meetings/m/notes');
  assert.equal(meetingHash(null, 'tasks', 'default'), '#/meetings');
  // Compact, and a call that names no view.
  assert.equal(meetingHash('m', null, 'compact'), '#/meetings/m/summary');
  assert.equal(meetingHash('m', 'tasks', 'compact'), '#/meetings/m/summary');
  assert.equal(meetingHash(null, 'tasks', 'compact'), '#/meetings');
  assert.equal(meetingHash('m', null), '#/meetings/m/summary');
});

test('editDirty: typed and not saved, a conflict, "Your earlier edit", or text other than what a running save sent', () => {
  const ed = (more = {}) => ({ draft: '# A', original: '# A', conflict: null, mine: null, ...more });
  for (const [why, edit, dirty] of [
    ['none open', null, false],
    ['unchanged', ed(), false],
    ['typed', ed({ draft: '# B' }), true],
    ['a conflict', ed({ conflict: { text: '' } }), true],
    ['"Your earlier edit"', ed({ mine: '# B' }), true],
    ['a save of it running', ed({ draft: '# B', sent: '# B' }), true],
    ['a save of other text running', ed({ sent: '# B' }), true],
    ['a save of no text running', ed({ sent: '' }), true],
    ['an unchanged edit being saved', ed({ sent: '# A' }), false],
    ['no save running any more', ed({ sent: null }), false],
  ]) assert.equal(editDirty(edit), dirty, why);
});

// ---------------------------------------------------------------- note templates from plugins

const PLUGIN_NOTES = contract('plugin-templates').noteTemplates;
const EVIL = '<img src=x onerror=alert(1)>';
const SKILL = { id: 'skill-standup', name: 'Stand-up skill', kind: 'skill', blurb: '', prompt: '', sections: [], extractTasks: true, color: '#7B3FBF', icon: 'note', skillPath: '/s/SKILL.md', edited: false };
/** The fixture with a skill, the People templates plugin's Feedback and (`evil`) a plugin template
 *  whose every text is HTML; the Philips sync gets documents made with Feedback, with a plugin
 *  template that is gone and with a template of the person's that is gone. */
function pluginSnapshot({ evil = false } = {}) {
  const s = snapshot();
  s.noteTemplates = [...s.noteTemplates, SKILL, ...structuredClone(PLUGIN_NOTES),
    ...(evil ? [{ ...PLUGIN_NOTES[0], id: 'plugin.evil.notes', name: `Notes ${EVIL}`, blurb: `Blurb ${EVIL}`, prompt: `Prompt ${EVIL}`, pluginId: 'evil', pluginName: `Plugin ${EVIL}` }] : [])];
  const { data } = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  const doc = (template, name) => ({ ...data.docs[0], id: template, template, name, file: `notes.${template}.md`, versions: [] });
  data.docs = [...data.docs, doc('plugin.people.feedback', 'Feedback'), doc('plugin.people.gone', 'Old feedback'), doc('mine-gone', 'My recap')];
  return s;
}
const mcOf = (s, id) => meetingContext({ s, reads: () => ({}), tasksBy: tasksByMeeting(s), rules: rulesOf(s) }, meetingItems(s, NOW).find(x => x.id === id));
const page = s => ({ s, v: newMeetingsView(), now: NOW, zone: 'UTC' });
const footOf = html => html.match(/<p class="ws-mtg-docfoot">[^]*?<\/p>/)?.[0] || '';
/** The document's own ⋯ (Default's Notes), and Compact's meeting ⋯. */
const docMenuOf = (html, doc) => html.match(new RegExp(`<details class="ws-menu[^"]*" data-menu="doc-mtg-philips-${doc.replace(/\./g, '\\.')}-left"[^]*?</details>`))?.[0] || '';
const meetingMenuOf = html => html.match(/<details class="ws-menu[^"]*" data-menu="meeting-mtg-philips"[^]*?<\/details>/)?.[0] || '';
const linkOf = menu => menu.match(/<button [^>]*data-action="settings-tab"[^]*?<\/button>/)?.[0] || '';

test('a document names its template’s kind: Plugin template for a plugin’s (there or not), Template no longer available for another missing one', () => {
  const s = pluginSnapshot();
  assert.equal(docTemplateKind(s, 'meeting-notes'), 'Built-in template');
  assert.equal(docTemplateKind(s, 'skill-standup'), 'Skill');
  assert.equal(docTemplateKind({ noteTemplates: [{ id: 'x', kind: 'custom' }] }, 'x'), 'Your template');
  assert.equal(docTemplateKind(s, 'plugin.people.feedback'), 'Plugin template');
  assert.equal(docTemplateKind(s, 'plugin.people.gone'), 'Plugin template');
  assert.equal(docTemplateKind(s, 'mine-gone'), 'Template no longer available');
  assert.equal(docTemplateKind(s, 'plugin:pod'), 'Template no longer available', 'a plugin’s tab is not a template id');
  // As drawn under each document (Compact's summary; Default's Notes uses the same parts).
  const mc = mcOf(s, 'mtg-philips');
  const foot = id => footOf(summaryPane(page(s), mc, summaryTabs(s, mc).tabs.concat(summaryTabs(s, mc).more).find(t => t.doc?.id === id)));
  assert.match(foot('meeting-notes'), /^<p class="ws-mtg-docfoot">Built-in template · /);
  assert.match(foot('plugin.people.feedback'), /^<p class="ws-mtg-docfoot">Plugin template · /);
  assert.match(foot('plugin.people.gone'), /^<p class="ws-mtg-docfoot">Plugin template · /);
  assert.match(foot('mine-gone'), /^<p class="ws-mtg-docfoot">Template no longer available · /);
  for (const id of ['plugin.people.gone', 'mine-gone']) assert.doesNotMatch(foot(id), /Built-in template/);
});

test('a document’s link says View the template for a plugin template, and Edit the template otherwise, in both views', () => {
  assert.equal(templateLinkLabel('plugin.people.feedback'), 'View the template');
  assert.equal(templateLinkLabel('plugin.people.gone'), 'View the template');
  assert.equal(templateLinkLabel('meeting-notes'), 'Edit the template');
  assert.equal(templateLinkLabel('mine-gone'), 'Edit the template');
  const s = pluginSnapshot();
  const mc = mcOf(s, 'mtg-philips');
  const tabOf = id => summaryTabs(s, mc).tabs.concat(summaryTabs(s, mc).more).find(t => t.doc?.id === id);
  for (const [id, label] of [['plugin.people.feedback', 'View the template'], ['plugin.people.gone', 'View the template'], ['short-summary', 'Edit the template'], ['mine-gone', 'Edit the template']]) {
    const compact = meetings(s, { state: { meetings: { ...newMeetingsView(), selected: 'mtg-philips', summaryTab: { 'mtg-philips': tabOf(id).key } }, tasks: newTasksView() }, now: NOW, banners: '', reads: () => ({}) });
    assert.match(linkOf(meetingMenuOf(compact)), new RegExp(`data-template="${id.replace(/\./g, '\\.')}"[^]*<span>${label}</span>`), `${id} (Compact’s ⋯)`);
    const def = meetingSections(s, { state: { meetings: { ...newMeetingsView(), selected: 'mtg-philips', docView: { 'mtg-philips': id } }, tasks: newTasksView() }, now: NOW, banners: '', reads: () => ({}) });
    assert.match(linkOf(docMenuOf(def, id)), new RegExp(`data-tab="meetings-templates" data-template="${id.replace(/\./g, '\\.')}"[^]*<span>${label}</span>`), `${id} (Default’s Notes)`);
  }
});

test('the template menu lists plugin templates under From plugins, after Skills, each with its plugin', () => {
  const s = pluginSnapshot();
  const html = tplChip(page(s), mcOf(s, 'mtg-roadmap'));
  const labels = [...html.matchAll(/<div class="ws-menu-label">([^<]*)<\/div>/g)].map(m => m[1]);
  assert.deepEqual(labels.slice(1), ['Skills', 'From plugins']);
  assert.match(html, /<div class="ws-menu-label">From plugins<\/div><button [^>]*data-action="meeting-template"[^>]*data-template="plugin\.people\.feedback"[^>]*>[^]*?<span>Feedback<small class="ws-menu-hint">From People templates<\/small><\/span>/);
  const plain = snapshot();
  assert.doesNotMatch(tplChip(page(plain), mcOf(plain, 'mtg-roadmap')), /From plugins/);
});

test('Make notes shows From <plugin> on each plugin template and offers its full id', () => {
  const s = pluginSnapshot();
  const html = makeNotesForm(page(s), mcOf(s, 'mtg-roadmap'));
  const option = html.match(/<label class="ws-tpl-option"[^>]*><input type="radio" name="template" value="plugin\.people\.feedback"[^]*?<\/label>/)?.[0] || '';
  assert.match(option, /From People templates/);
  assert.doesNotMatch(html.replace(option, ''), /From People templates/);
});

test('a plugin template’s HTML appears as text in the template menu, Make notes and documents', () => {
  const s = pluginSnapshot({ evil: true });
  const { data } = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-philips');
  data.docs.push({ ...data.docs[0], id: 'plugin.evil.notes', template: 'plugin.evil.notes', name: `Notes ${EVIL}`, file: 'notes.evil.md', versions: [] });
  const mc = mcOf(s, 'mtg-philips');
  const tab = summaryTabs(s, mc).tabs.concat(summaryTabs(s, mc).more).find(t => t.doc?.id === 'plugin.evil.notes');
  const all = [tplChip(page(s), mcOf(s, 'mtg-roadmap')), makeNotesForm(page(s), mcOf(s, 'mtg-roadmap')), summaryPane(page(s), mc, tab)];
  for (const html of all) assert.doesNotMatch(html, /<img src=x/);
  assert.match(all[0], /Notes &lt;img src=x onerror=alert\(1\)&gt;<small class="ws-menu-hint">From Plugin &lt;img src=x onerror=alert\(1\)&gt;<\/small>/);
  assert.match(all[1], /Blurb &lt;img src=x onerror=alert\(1\)&gt;/);
  assert.match(all[1], /From Plugin &lt;img src=x onerror=alert\(1\)&gt;/);
});
