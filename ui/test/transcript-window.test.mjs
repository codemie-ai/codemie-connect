// Long transcripts drawn a window at a time (transcript-window.js): a transcript of more than
// CHUNK rows comes as chunks whose rows wait in a template, a short one as before, and the live
// box shows the newest lines only.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { CHUNK, linesBox, rowEstimate } from '../workspace/transcript-window.js';
import { LIVE_SHOWN, liveRows } from '../workspace/view-meeting-sources.js';
import { meetings } from '../workspace/view-meetings.js';
import { newMeetingsView } from '../workspace/meetings-model.js';
import { newTasksView } from '../workspace/tasks-model.js';
import { buildSnapshot, withMeetings } from './fixtures/workspace-fixture.mjs';

const row = (i, est = 40) => ({ html: `<div class="ws-mtg-line" id="meeting-line-${i}">line ${i}</div>`, est });
const rows = n => Array.from({ length: n }, (_, i) => row(i));
const chunks = html => [...html.matchAll(/<div class="ws-mtg-chunk" data-chunk="(\d+)" data-est="(\d+)" style="height:(\d+)px"><template>([^]*?)<\/template><\/div>/g)];

test('a short transcript is drawn whole, as before', () => {
  const html = linesBox(rows(CHUNK), 'm|teams||');
  assert.equal(html, `<div class="ws-card ws-mtg-lines">${rows(CHUNK).map(r => r.html).join('')}</div>`);
  assert.doesNotMatch(html, /template|ws-mtg-lines-win/);
});

test('no rows show the empty state', () => {
  assert.equal(linesBox([], 'k', '<p>No lines match</p>'), '<div class="ws-card ws-mtg-lines"><p>No lines match</p></div>');
});

test('a long transcript comes as chunks of rows waiting in templates, sized by their guess', () => {
  const many = rows(CHUNK * 2 + 5).map((r, i) => ({ ...r, est: 30 + (i % 3) }));
  const html = linesBox(many, 'mtg-1|best|me:Taylor|deck & plan');
  assert.match(html, /<div class="ws-card ws-mtg-lines ws-mtg-lines-win" data-tr-key="mtg-1\|best\|me:Taylor\|deck &amp; plan">/);
  const found = chunks(html);
  assert.deepEqual(found.map(c => Number(c[1])), [0, 1, 2]);
  // Every row once, in order, each in the chunk of its number.
  found.forEach(([, k, est, height, inner]) => {
    const part = many.slice(Number(k) * CHUNK, (Number(k) + 1) * CHUNK);
    assert.equal(inner, part.map(r => r.html).join(''));
    assert.equal(Number(est), part.reduce((n, r) => n + r.est, 0));
    assert.equal(height, est);
  });
  // Nothing drawn outside the templates: the page lays out a few dozen boxes, not the rows.
  assert.equal(html.replace(/<template>[^]*?<\/template>/g, '').includes('ws-mtg-line"'), false);
});

test('a row\'s height guess: a continued line is shorter, longer text and tasks are taller', () => {
  assert.ok(rowEstimate('Hello', true) < rowEstimate('Hello', false));
  assert.ok(rowEstimate('x'.repeat(200)) > rowEstimate('x'.repeat(20)));
  assert.equal(rowEstimate('Hello', false, 2) - rowEstimate('Hello', false), 56);
  assert.ok(rowEstimate('') > 0 && rowEstimate(undefined) > 0);
});

// ---------------------------------------------------------------- the meeting's Transcript tab

const NOW = Date.UTC(2026, 11, 16, 16, 0);
const START = NOW - 4 * 3_600_000;
const STAMP = '2026-12-16_122222';
const iso = ms => new Date(ms).toISOString();

function page({ teams = 0, recorded = 0, view = {} } = {}) {
  const s = withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  const ev = { id: 'long', kind: 'event', connectionId: 'c', source: 'calendar:cal-1', data: { title: 'Joint planning', start: iso(START), end: iso(NOW), joinUrl: 'https://teams.microsoft.com/l/long', isOnlineMeeting: true, attendees: [], allDay: false, cancelled: false, response: 'accepted' } };
  const rec = { id: 'long', kind: 'meeting', connectionId: 'c', source: 'calendar:cal-1', revision: 'r1', data: { eventId: 'long', title: 'Joint planning', start: iso(START), end: iso(NOW), state: 'downloaded', transcriptIds: teams ? ['t1'] : [], external: teams ? 'x' : null, folder: '/m/long', docs: [], recordings: recorded ? [{ stamp: STAMP, start: Math.floor(START / 1000), end: Math.floor(NOW / 1000), state: 'ready' }] : [] } };
  s.records = [...s.records, ev, rec];
  s.features = ['recording'];
  const transcript = {
    segments: Array.from({ length: teams }, (_, i) => ({ voice: 'Anna Koval', name: 'Anna Koval', address: 'anna@example.test', start: i * 3, end: i * 3 + 2, text: `Teams line ${i}` })),
    recording: recorded ? [{ stamp: STAMP, segments: Array.from({ length: recorded }, (_, i) => ({ start: START + i * 3000, end: START + i * 3000 + 2500, track: 'me', voice: null, name: 'Taylor Morgan', nameFrom: 'me', text: `Recorded line ${i}`, lang: null })), speakers: { me: 'Taylor Morgan', voices: [] } }] : [],
  };
  return meetings(s, { state: { meetings: { ...newMeetingsView(), selected: 'long', tab: 'transcript', ...view }, tasks: newTasksView() }, now: NOW, banners: '', reads: () => ({ transcript, files: { files: [] }, docs: {} }), dock: { layouts: {}, locked: false } });
}

test('a 4,414-line recording comes in 45 chunks, none of its rows drawn until scrolled to', () => {
  const html = page({ recorded: 4414 });
  assert.match(html, /4414 lines/);
  assert.match(html, /data-tr-key="long\|recording\|\|"/);
  const found = chunks(html);
  assert.equal(found.length, 45);
  assert.match(found[0][4], /^<div class="ws-mtg-line" id="meeting-line-0"/);
  assert.match(found[44][4], /id="meeting-line-4413"[^]*Recorded line 4413/);
});

test('a long Teams transcript too; a search that leaves few lines draws them whole', () => {
  const all = page({ teams: 900 });
  assert.equal(chunks(all).length, 9);
  assert.match(all, /data-tr-key="long\|teams\|\|"/);
  const found = page({ teams: 900, view: { tq: 'line 12' } });
  // "line 12", "line 120".."line 129": 11 lines, drawn as before.
  assert.match(found, /11 matches/);
  assert.equal(chunks(found).length, 0);
  assert.match(found, /<div class="ws-card ws-mtg-lines"><div class="ws-mtg-line[^"]*" id="meeting-line-12"/);
});

test('the line a task opens keeps its mark inside its chunk', () => {
  const html = page({ recorded: 600, view: { focusLine: 321 } });
  const holder = chunks(html).find(c => c[4].includes('id="meeting-line-321"'));
  assert.equal(holder[1], '3');
  assert.match(holder[4], /class="ws-mtg-line[^"]*ws-mtg-focus" id="meeting-line-321"/);
});

// ---------------------------------------------------------------- live, while recording

test('the live box shows the newest lines and says how many came before', () => {
  const lines = Array.from({ length: LIVE_SHOWN + 37 }, (_, n) => ({ n, at: n * 3, who: 'Taylor Morgan', text: `live ${n}` }));
  const html = liveRows(lines, Math.floor(START / 1000), 'UTC');
  assert.match(html, /^<p class="[^"]*rec-live-earlier">37 earlier lines · /);
  assert.equal((html.match(/data-live-n=/g) || []).length, LIVE_SHOWN);
  assert.doesNotMatch(html, /data-live-n="36"/);
  assert.match(html, /data-live-n="37"[^]*<strong>Taylor Morgan<\/strong>/, 'the first shown line names its speaker');
  assert.doesNotMatch(liveRows(lines.slice(0, 5), 0, 'UTC'), /earlier/);
});

test('a long transcript offers "Show every line" first, which draws every row with its buttons', () => {
  const many = rows(CHUNK + 1);
  const windowed = linesBox(many, 'k', '', { id: 'mtg-1' });
  const toggle = /<p class="ws-mtg-tr-win ws-muted">([^<]*) <button type="button" class="ws-link" data-action="meeting-transcript-whole" data-id="mtg-1" aria-pressed="(true|false)"[^>]*>Show every line<\/button><\/p>/;
  assert.ok(windowed.indexOf('ws-mtg-tr-win') < windowed.indexOf('ws-mtg-lines-win'), 'before the lines, so a screen reader and Tab reach it first');
  assert.equal(toggle.exec(windowed)?.[2], 'false');
  assert.match(toggle.exec(windowed)?.[1] || '', /drawn as you scroll/);
  const whole = linesBox(many, 'k', '', { id: 'mtg-1', whole: true });
  assert.equal(toggle.exec(whole)?.[2], 'true');
  assert.match(toggle.exec(whole)?.[1] || '', /Every line is drawn/);
  assert.ok(whole.endsWith(`<div class="ws-card ws-mtg-lines">${many.map(r => r.html).join('')}</div>`), 'every row drawn, none in a template');
  assert.doesNotMatch(whole, /template|ws-mtg-lines-win/);
  // A short transcript is drawn whole anyway: no button.
  assert.doesNotMatch(linesBox(rows(CHUNK), 'k', '', { id: 'mtg-1' }), /meeting-transcript-whole/);
});
