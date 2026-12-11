import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { renderMeetingAlerts, startsLabel } from '../workspace/view-meeting-alert.js';
import { settings, MEETING_POPUP_LEAD } from '../workspace/view-settings.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';
import { formatTime } from '../workspace/format.js';

// What `meeting_alert_state` answers, written by the Rust test
// `the_round_reads_the_active_accounts_calendar_and_follows_the_setting`.
const state = () => JSON.parse(readFileSync(new URL('./fixtures/contract/meeting-alert-state.json', import.meta.url), 'utf8'));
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
