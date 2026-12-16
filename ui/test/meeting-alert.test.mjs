import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { renderMeetingAlerts, startsLabel, alertAction, hidesAt } from '../workspace/view-meeting-alert.js';
import { settings, MEETING_POPUP_LEAD } from '../workspace/view-settings.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';
import { formatTime } from '../workspace/format.js';

// What `meeting_alert_state` answers, written by the Rust test
// `the_round_reads_the_active_accounts_calendar_and_follows_the_setting`.
const state = () => JSON.parse(readFileSync(new URL('./fixtures/contract/meeting-alert-state.json', import.meta.url), 'utf8'));
// With recording on, written by `contract_fixture_meeting_alert_recording_state`: a meeting
// offering Join & record, one waiting for its call, one you're in, and a Teams call on no calendar.
const recordingState = () => JSON.parse(readFileSync(new URL('./fixtures/contract/meeting-alert-recording-state.json', import.meta.url), 'utf8'));
const START = Date.parse('2026-12-10T10:00:00Z');
const MIN = 60_000;

test('the popup says when the meeting starts, from a minute away to minutes late', () => {
  assert.deepEqual(startsLabel('2026-12-10T10:00:00Z', START - 10 * MIN), ['Starts in 10 min', 'info']);
  assert.deepEqual(startsLabel('2026-12-10T10:00:00Z', START - 61_000), ['Starts in 2 min', 'info']);
  assert.deepEqual(startsLabel('2026-12-10T10:00:00Z', START - MIN), ['Starts in 1 min', 'info']);
  assert.deepEqual(startsLabel('2026-12-10T10:00:00Z', START - 30_000), ['Starting now', 'now']);
  assert.deepEqual(startsLabel('2026-12-10T10:00:00.0000000Z', START + 59_000), ['Starting now', 'now']);
  assert.deepEqual(startsLabel('2026-12-10T10:00:00Z', START + MIN), ['Started 1 min ago', 'late']);
  assert.deepEqual(startsLabel('2026-12-10T10:00:00Z', START + 4.5 * MIN), ['Started 4 min ago', 'late']);
  assert.deepEqual(startsLabel('soon', START), ['Starting soon', 'info']);
});

test('a Teams meeting shows its time and organizer with Join and Close', () => {
  const s = state();
  const html = renderMeetingAlerts(s, START);
  assert.match(html, /<h1 class="ma-title" title="Meeting soon">Meeting soon<\/h1>/);
  assert.match(html, /ma-when-now[^>]*>.*Starting now/s);
  const span = zone => `${formatTime('2026-12-10T10:00:00Z', zone)} – ${formatTime('2026-12-10T10:30:00Z', zone)}`;
  assert.ok(html.includes(`<span class="ma-time">${span('UTC')}</span>`), html);
  assert.match(html, /Microsoft Teams/);
  assert.match(html, /Ann Lee/);
  // The people invited, as faces with their initials; two, so nothing more to count.
  assert.match(html, /<span class="ma-people" role="img" aria-label="Invited: Taylor Reed, Sam Ortiz"/);
  assert.equal(html.match(/class="ws-avatar /g)?.length, 2);
  assert.match(html, />TR<\/span>[^]*>SO<\/span>/);
  assert.doesNotMatch(html, /ma-more/);
  assert.match(html, /data-action="alert-join" data-key="soon@1796896800"/);
  assert.match(html, /data-action="alert-close" data-key="soon@1796896800"/);
  assert.doesNotMatch(html, /meetings<\/span>/, 'no count for one meeting');
  assert.doesNotMatch(html, /Preview/);
  // In the workspace's time zone.
  assert.ok(renderMeetingAlerts({ ...s, timeZone: 'Europe/Kyiv' }, START).includes(span('Europe/Kyiv')));
  assert.notEqual(span('Europe/Kyiv'), span('UTC'));
});

test('calendar text is escaped, several meetings are counted, a failed Join says why', () => {
  const [a] = state().alerts;
  const odd = { ...a, key: 'odd@1', title: '<img src=x onerror=alert(1)>', organizer: 'Ann <b>', people: [{ name: 'Eve "<x>"', address: '' }], attendees: 12 };
  const html = renderMeetingAlerts({ alerts: [a, odd], timeZone: 'UTC' }, START, { 'odd@1': 'This meeting has no Teams link now.' });
  assert.doesNotMatch(html, /<img src=x/);
  assert.match(html, /&lt;img src=x onerror=alert\(1\)&gt;/);
  assert.match(html, /Ann &lt;b&gt;/);
  assert.match(html, /title="Eve &quot;&lt;x&gt;&quot; and 11 more"/);
  assert.match(html, /<span class="ma-more">\+11<\/span>/);
  assert.match(html, /<span class="ma-count">2 meetings<\/span>/);
  // Synced before Connect counted everyone: there may be more.
  const partial = renderMeetingAlerts({ alerts: [{ ...odd, attendeesPartial: true }], timeZone: 'UTC' }, START);
  assert.match(partial, /title="Eve &quot;&lt;x&gt;&quot; and 11 or more"/);
  assert.match(partial, /<span class="ma-more">11\+ more<\/span>/);
  const oddCard = html.slice(html.indexOf('data-key="odd@1"'));
  assert.match(oddCard, /alert-join/);
  assert.match(oddCard, /alert-close/);
  assert.match(oddCard, /role="alert"[^]*This meeting has no Teams link now\./);
});

test('the sample from Settings is marked Preview; a meeting with nobody listed has no faces', () => {
  const [a] = state().alerts;
  assert.match(renderMeetingAlerts({ alerts: [{ ...a, preview: true }] }, START), /ws-badge-purple[^>]*>Preview/);
  assert.doesNotMatch(renderMeetingAlerts({ alerts: [{ ...a, people: [], attendees: 0 }] }, START), /ma-people/);
});

test('Settings › Notifications turns the meeting popup on (off by default) and off, picks when it shows and previews it', () => {
  const ctx = { state: { settingsTab: 'notifications' }, auth: {} };
  // Off until turned on: Teams shows its own reminder.
  const fresh = settings(buildSnapshot(Date.now()), ctx);
  assert.match(fresh, /<input(?![^>]*checked)[^>]*data-action="setting-toggle" data-key="meetingPopup"/);
  assert.match(fresh, /<select[^>]*data-action="meetings-settings-popup-lead"[^>]*disabled/);
  const s = buildSnapshot(Date.now());
  s.settings.meetingPopup = true;
  const html = settings(s, ctx);
  assert.match(html, /Meeting popup/);
  assert.match(html, /<input[^>]*checked[^>]*data-action="setting-toggle" data-key="meetingPopup"/);
  assert.match(html, /data-action="meetings-settings-popup-preview"/);
  const lead = html.slice(html.indexOf('data-action="meetings-settings-popup-lead"') - 200);
  assert.match(lead, /<option value="0" selected>When it starts \(default\)<\/option>/);
  assert.deepEqual(MEETING_POPUP_LEAD.map(([m]) => m), [0, 1, 2, 5, 10, 15]);
  assert.doesNotMatch(html, /Turn on Keep running/, 'background is on in the fixture');

  const off = structuredClone(s);
  Object.assign(off.settings, { meetingPopup: false, meetingPopupMin: 5, background: false });
  const offHtml = settings(off, ctx);
  assert.match(offHtml, /<select[^>]*data-action="meetings-settings-popup-lead"[^>]*disabled/);
  assert.match(offHtml, /<option value="5" selected>5 minutes before<\/option>/);
  assert.match(offHtml, /Turn on Keep running in the (menu bar|system tray) in General/);
});

// ---- Recording cards (spec §4), while a plugin turns the `recording` feature on.

/** The card of `key` in `html`, up to the next card. */
const cardOf = (html, key) => {
  const from = html.indexOf(`<article class="ma-card" data-key="${key}"`);
  assert.ok(from >= 0, `no card ${key}`);
  const next = html.indexOf('<article', from + 1);
  return html.slice(from, next < 0 ? undefined : next);
};
const buttons = card => [...card.matchAll(/<button [^>]*class="([^"]*)"[^>]*data-action="([^"]*)"[^>]*>(?:<svg[^]*?<\/svg>)?<span>([^<]*)<\/span>/g)]
  .map(([, cls, action, label]) => [label.replace(/&amp;/g, '&'), action, cls.split(' ').find(c => c === 'ma-quiet' || /^ws-btn-(secondary|magic)$/.test(c))]);
const actionsOf = card => card.slice(card.indexOf('class="ma-actions"'));

test('three buttons fit 372 px: the faces move beside the title, Close goes quiet', () => {
  const s = recordingState();
  const html = renderMeetingAlerts(s, START);
  const ask = cardOf(html, 'a@1796896800');
  assert.deepEqual(buttons(actionsOf(ask)), [
    ['Close', 'alert-close', 'ma-quiet'],
    ['Join', 'alert-join', 'ws-btn-secondary'],
    ['Join & record', 'alert-join-record', 'ws-btn-magic'],
  ]);
  assert.match(ask, /<div class="ma-title-row"><h1 class="ma-title"[^>]*>Weekly team sync<\/h1>\s*<span class="ma-people"/);
  assert.doesNotMatch(actionsOf(ask), /ma-people/, 'no faces beside the three buttons');
  // Set to Always: the line says so, and Join stays the main button.
  const always = cardOf(renderMeetingAlerts({ ...s, alerts: [{ ...s.alerts[0], record: 'always' }] }, START), 'a@1796896800');
  assert.match(always, /<p class="ma-line">.*<span>Recorded when you join<\/span>.*data-action="alert-dont-record" data-key="a@1796896800">Don’t record<\/button><\/p>/s);
  assert.deepEqual(buttons(actionsOf(always)), [['Close', 'alert-close', 'ma-quiet'], ['Join', 'alert-join', 'ws-btn-magic']]);
  // In its call: Record.
  const inCall = cardOf(html, 'c@1796896800');
  assert.match(inCall, /ma-when-call[^>]*>.*You’re in this call/s);
  assert.deepEqual(buttons(actionsOf(inCall)), [['Close', 'alert-close', 'ma-quiet'], ['Record', 'alert-record', 'ws-btn-magic']]);
  assert.match(html, /<span class="ma-count">3 meetings · 1 call<\/span>/);
});

test('waiting card shows Cancel', () => {
  const waiting = cardOf(renderMeetingAlerts(recordingState(), START), 'b@1796896800');
  assert.match(waiting, /<span class="ma-note"><span class="ma-armed" aria-hidden="true"><\/span><span>Recording starts when you join<\/span><\/span>/);
  assert.deepEqual(buttons(actionsOf(waiting)), [['Cancel', 'alert-cancel', 'ws-btn-secondary']]);
  assert.match(waiting, /ma-when-now[^>]*>.*Starting now/s, 'still says when it starts');
});

test('recording card shows the clock and Stop', () => {
  const s = recordingState();
  const since = START / 1000;
  const rec = { ...s.alerts[0], phase: { state: 'recording', since } };
  const html = cardOf(renderMeetingAlerts({ ...s, alerts: [rec] }, START + 3_000), rec.key);
  assert.match(html, new RegExp(`ma-when-rec[^>]*><span class="ma-dot" aria-hidden="true"></span>Recording <span class="ma-tick" data-since="${since}">00:03</span>`));
  assert.match(html, /<span class="ma-note"><span>Let people know you’re recording<\/span><\/span>/);
  assert.deepEqual(buttons(actionsOf(html)), [['Stop', 'alert-stop', 'ws-btn-secondary']]);
  // Without the reminder (Settings › Recording), the clock alone.
  const quiet = cardOf(renderMeetingAlerts({ ...s, remindTell: false, alerts: [rec] }, START + 65_000), rec.key);
  assert.match(quiet, /data-since="[0-9]+">01:05<\/span>/);
  assert.doesNotMatch(quiet, /Let people know/);
  assert.doesNotMatch(quiet, /ma-note/);
});

test("call card shows title and initials or 'Teams call · HH:MM'", () => {
  const s = recordingState();
  const call = s.alerts.find(a => a.kind === 'call');
  const html = cardOf(renderMeetingAlerts(s, START + 2_000), call.key);
  assert.match(html, /ma-when-call[^>]*>.*Call started/s);
  assert.match(html, /<h1 class="ma-title" title="Call with Anna Koval">Call with Anna Koval<\/h1>/);
  assert.match(html, /aria-label="In the call: Anna Koval"[^]*>AK<\/span>/);
  assert.match(html, /<span>Not on your calendar<\/span>/);
  assert.doesNotMatch(html, /Ann Lee/);
  assert.match(html, /<p class="ma-ask">Record and transcribe on this computer\?<\/p>/);
  assert.deepEqual(buttons(actionsOf(html)), [['Not now', 'alert-not-now', 'ws-btn-secondary'], ['Record', 'alert-record', 'ws-btn-magic']]);
  // The window reader didn't read it: Connect's title, no faces.
  const untitled = { ...call, title: 'Teams call · 10:00', people: [], attendees: 0 };
  const plain = cardOf(renderMeetingAlerts({ ...s, alerts: [untitled] }, START + 2_000), call.key);
  assert.match(plain, />Teams call · 10:00<\/h1>/);
  assert.doesNotMatch(plain, /ma-people/);
});

test('with recording off every card is today’s', () => {
  const html = renderMeetingAlerts(state(), START);
  for (const piece of ['ma-title-row', 'ma-quiet', 'alert-join-record', 'alert-record', 'ma-line', 'ma-note', 'ma-ask']) {
    assert.ok(!html.includes(piece), piece);
  }
  assert.deepEqual(buttons(actionsOf(html)), [['Close', 'alert-close', 'ws-btn-secondary'], ['Join', 'alert-join', 'ws-btn-magic']]);
});

test('a button says its action; cards that hide by themselves say when', () => {
  assert.deepEqual(
    ['alert-join', 'alert-close', 'alert-join-record', 'alert-record', 'alert-not-now', 'alert-cancel', 'alert-stop', 'alert-dont-record'].map(alertAction),
    ['join', 'close', 'join_record', 'record', 'not_now', 'cancel', 'stop', 'dont_record'],
  );
  const s = recordingState();
  // The call 120 s after it started; a recording 5 s after.
  assert.equal(hidesAt(s), Date.parse('2026-12-10T10:00:02Z') + 120_000);
  const rec = { ...s.alerts[0], phase: { state: 'recording', since: START / 1000 + 10 } };
  assert.equal(hidesAt({ ...s, alerts: [...s.alerts, rec] }), START + 15_000);
  assert.equal(hidesAt(state()), null, 'meeting cards wait for the calendar');
});
