// Catching up on meetings Connect missed (docs/superpowers/specs/2026-12-09-missed-meetings-catch-up-design.md):
// Check now for meetings Connect never checked, the Meetings page's catch-up line, and the
// "Make notes for…" picker — views and the controller over fakes.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { meetingItems, newMeetingsView } from '../workspace/meetings-model.js';
import { meetingCard, meetings, primaryAction } from '../workspace/view-meetings.js';
import { pickerBody } from '../workspace/view-meeting-picker.js';
import { newTasksView } from '../workspace/tasks-model.js';
import { buildSnapshot, withMeetings } from './fixtures/workspace-fixture.mjs';
import { formatTime } from '../workspace/format.js';

const NOW = Date.UTC(2026, 11, 9, 9, 0);
const HOUR = 3_600_000;
const SEC = ms => Math.floor(ms / 1000);
const iso = ms => new Date(ms).toISOString();
const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const ev = (id, endMs, data = {}) => ({
  id, kind: 'event', connectionId: 'c', source: 'calendar:cal-1',
  data: { title: id, start: iso(endMs - HOUR / 2), end: iso(endMs), joinUrl: `https://teams.microsoft.com/l/${id}`, isOnlineMeeting: true, allDay: false, cancelled: false, response: 'accepted', ...data },
});
const rec = (id, data) => ({ id, kind: 'meeting', connectionId: 'c', source: 'calendar:cal-1', data: { eventId: id, title: id, docs: [], ...data } });

/** Yesterday Connect was off: G caught up three meetings, two with transcripts. */
const G = SEC(NOW) - 600;
const MISSED = { from: G - 20 * 3600, to: G, at: G };
function caughtUp({ waiting = null } = {}) {
  const s = withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  s.records = [
    ...s.records,
    ev('slow-horses', NOW - 23 * HOUR, { title: 'Slow horses sync' }), rec('slow-horses', { title: 'Slow horses sync', state: 'downloaded', missed: MISSED }),
    ev('daily', NOW - 22 * HOUR, { title: 'CodeMie: Daily sync' }), rec('daily', { title: 'CodeMie: Daily sync', state: 'downloaded', missed: MISSED }),
    ev('quiet', NOW - 21 * HOUR, { title: 'Working hours' }), rec('quiet', { title: 'Working hours', state: 'none', checkedAt: G + 60, missed: MISSED }),
  ];
  s.meetingsWatch = { watchedAt: SEC(NOW), waiting, gaps: [{ from: MISSED.from, to: G, at: G, count: 3 }] };
  return s;
}
const page = (s, view = {}) => meetings(s, { state: { meetings: { ...newMeetingsView(), ...view }, tasks: newTasksView() }, now: NOW, banners: '', reads: () => ({}), dock: { layouts: {}, locked: false } });
/** The span the line shows for a gap under a day, in this machine's clock format. */
const SPAN = () => `Dec 8, ${formatTime((G - 20 * 3600) * 1000, 'UTC')} – Dec 9, ${formatTime(G * 1000, 'UTC')}`;
const lineOf = html => html.match(/<section class="ws-mtg-catchup"[^]*?<\/section>/)?.[0] || '';

test('the catch-up line says what Connect caught up', () => {
  const done = lineOf(page(caughtUp()));
  assert.ok(done.includes(`Connect was off ${SPAN()} · found transcripts for 2 of 3 meetings`), done);
  assert.match(done, /data-action="meeting-choose-notes"/);
  assert.match(done, /data-action="meeting-gap-close"/);
  const busy = lineOf(page(caughtUp({ waiting: { from: SEC(NOW) - 900, to: SEC(NOW) } })));
  assert.ok(busy.includes(`Catching up on 3 meetings from while Connect was off (${SPAN()})…`), busy);
  assert.doesNotMatch(busy, /meeting-choose-notes/);
  // Closed: no line.
  assert.equal(lineOf(page(caughtUp(), { gapSeen: G })), '');
  // None found: after a day or longer it says so, with nothing to choose; a shorter gap
  // (a night) that found nothing shows no line.
  const s = caughtUp();
  for (const r of s.records) if (r.data?.missed) r.data.state = 'none';
  assert.equal(lineOf(page(s)), '');
  s.meetingsWatch.gaps[0].from = G - 26 * 3600;
  const none = lineOf(page(s));
  assert.match(none, /found no transcripts in 3 meetings/);
  assert.doesNotMatch(none, /meeting-choose-notes/);
});

test('the catch-up line tells meetings it could not read from meetings without a transcript', () => {
  const s = caughtUp();
  const quiet = s.records.find(r => r.kind === 'meeting' && r.id === 'quiet');
  quiet.data.state = 'blocked';
  quiet.data.error = { code: 'transcript_blocked', message: 'Guests can’t read this meeting’s transcript.' };
  assert.ok(lineOf(page(s)).includes(`found transcripts for 2 of 3 meetings · 1 couldn’t be read`), lineOf(page(s)));
  // Nothing found, one unread: it doesn't say the meetings had no transcript, even after a night.
  for (const r of s.records) if (r.data?.missed && r.id !== 'quiet') r.data.state = 'none';
  assert.match(lineOf(page(s)), /found no transcripts in 3 meetings · 1 couldn’t be read/);
});

test('Choose notes leaves the catch-up line when its meetings are hidden', () => {
  const line = lineOf(page(caughtUp(), { hidden: { ids: ['slow-horses', 'daily'], series: [] } }));
  assert.match(line, /found transcripts for 2 of 3 meetings/);
  assert.doesNotMatch(line, /meeting-choose-notes/);
  assert.match(lineOf(page(caughtUp(), { hidden: { ids: ['daily'], series: [] } })), /meeting-choose-notes/);
});

test('a long gap shows dates only', () => {
  const s = caughtUp();
  s.meetingsWatch.gaps[0].from = G - 14 * 24 * 3600;
  assert.match(lineOf(page(s)), /Connect was off Nov 25 – Dec 9 ·/);
});

test('primaryAction offers Check now for a meeting Connect never checked', () => {
  const s = withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  s.records = [...s.records, ev('never', NOW - 23 * HOUR), ev('nobody', NOW - 23 * HOUR), rec('nobody', { state: 'none', checkedAt: SEC(NOW - 22 * HOUR) })];
  const items = meetingItems(s, NOW);
  const never = items.find(m => m.id === 'never');
  const nobody = items.find(m => m.id === 'nobody');
  assert.match(primaryAction(never, null), /data-action="meeting-check"[^>]*>[^]*Check now/);
  assert.match(primaryAction(nobody, null), /Import file/);
  const tab = page(s, { selected: 'never', showNone: true });
  assert.match(tab, /Connect wasn’t watching when this meeting ended/);
  assert.doesNotMatch(page(s, { selected: 'nobody', showNone: true }), /Connect wasn’t watching/);
});

test('the picker’s vault choice is Connect’s own select, below the list that scrolls', () => {
  const s = caughtUp();
  const items = meetingItems(s, NOW);
  const html = pickerBody(s, { missed: items.filter(m => m.id === 'daily'), earlier: [] }, { ticked: new Set(), vaults: [{ id: 'v1', name: 'Work' }], vault: 'v1', zone: 'UTC' });
  // Drawn like every select in Connect (the theme's field and caret), not the system's light one.
  assert.match(html, /<label class="ws-field ws-mtg-pick-vault"><span class="ws-field-label">Knowledge vault<\/span><span class="ws-select-wrap"><select class="ws-select" name="vault">/);
  assert.match(html, /<option value="v1" selected>Work<\/option>/);
  assert.match(html, /<small class="ws-field-hint" data-vault-hint><\/small><\/label>/);
  // Only the meetings scroll; the vault stays in view under them.
  assert.match(html, /<div class="ws-mtg-pick-list">[^]*?<\/fieldset><\/div><label class="ws-field ws-mtg-pick-vault">/);
});

test('pickerBody ticks the given meetings and lists vaults', () => {
  const s = caughtUp();
  const items = meetingItems(s, NOW);
  const groups = { missed: items.filter(m => ['slow-horses', 'daily'].includes(m.id)), earlier: items.filter(m => m.id === 'mtg-philips') };
  const html = pickerBody(s, groups, { ticked: new Set(['daily']), vaults: [{ id: 'v1', name: 'Work' }], vault: '', zone: 'UTC' });
  assert.match(html, /Missed while Connect was off/);
  assert.match(html, /Earlier without notes/);
  const boxes = [...html.matchAll(/<input type="checkbox" name="pick" value="([^"]+)"( checked)?/g)].map(x => [x[1], !!x[2]]);
  assert.deepEqual(boxes, [['slow-horses', false], ['daily', true], ['mtg-philips', false]]);
  assert.match(html, /<select class="ws-select" name="vault"/);
  assert.match(html, /Each meeting’s own vault/);
  assert.match(html, /<option value="v1" >Work<\/option>/);
  assert.match(html, /<option value="off" >Don’t send to Knowledge<\/option>/);
  assert.doesNotMatch(pickerBody(s, groups, { ticked: new Set(), vaults: [], vault: '', zone: 'UTC' }), /name="vault"/);
  // A group without meetings isn't drawn.
  assert.doesNotMatch(pickerBody(s, { missed: [], earlier: groups.earlier }, { ticked: new Set(), vaults: [], zone: 'UTC' }), /Missed while Connect was off/);
});

test('the contract fixture of a catch-up reads as a line', () => {
  const fixture = contract('meetings-watch');
  const s = withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  s.records = [...s.records, ...fixture.records];
  s.meetingsWatch = fixture.meetingsWatch;
  assert.match(lineOf(page(s)), /found transcripts for 1 of 2 meetings/);
});

test('the Needs you card offers Make notes… from one transcript without notes', () => {
  const html = page(caughtUp());
  assert.match(html, /data-action="meeting-make-all"[^>]*><span>Make notes…<\/span>/);
});

test('a meeting whose check never reached Teams says so and offers Check now', () => {
  const s = withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  s.records = [...s.records, ev('partner', NOW - 30 * HOUR), rec('partner', { state: 'none', checkedAt: SEC(NOW) - 60, error: { code: 'offline', message: 'Microsoft sign-in service is unavailable.' } })];
  const tab = page(s, { selected: 'partner', showNone: true });
  assert.match(tab, /Connect couldn’t reach Teams about this meeting/);
  assert.match(tab, /Microsoft sign-in service is unavailable\./);
  assert.match(tab, /data-action="meeting-check"[^>]*>[^]*?Check now/);
  assert.doesNotMatch(tab, /Nobody transcribed this meeting|Connect wasn’t watching/);
});

test('the calendar card doesn’t say nobody transcribed a meeting Connect never asked Teams about', () => {
  const card = r => {
    const s = withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
    const event = ev('partner', NOW - 30 * HOUR);
    s.records = [...s.records, event, ...(r ? [rec('partner', r)] : [])];
    return meetingCard(s, event, { now: NOW });
  };
  assert.match(card(null), /Connect hasn’t asked Teams about it yet/);
  assert.match(card({ state: 'none', checkedAt: SEC(NOW) - 60, error: { code: 'offline', message: 'Microsoft sign-in service is unavailable.' } }), /Couldn’t reach Teams · Microsoft sign-in service is unavailable\./);
  for (const r of [null, { state: 'none', checkedAt: SEC(NOW) - 60, error: { code: 'offline', message: 'x' } }]) assert.doesNotMatch(card(r), /Nobody started transcription/);
  // Teams answered: nobody transcribed it.
  assert.match(card({ state: 'none', checkedAt: SEC(NOW) - 60 }), /Nobody started transcription/);
});
