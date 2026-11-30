// Settings › Notifications' "Menu bar" card (menu-bar-count design `docs/superpowers/specs/
// 2026-11-24-menu-bar-count-design.md` §6, § Copy): the four switches, the status line, and the
// fixes list. `menuBarCard`/`statusLine`/`ROWS` are pure; `app.js`'s `menu-bar-toggle` and
// `menu-bar-fix` actions are exercised by the browser checks (the `menu-bar` set).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { menuBarCard, statusLine, ROWS, seenToSend, openTarget, sendSeen } from '../workspace/menu-bar.js';
import { buildSnapshot, withMenuBar } from './fixtures/workspace-fixture.mjs';
import { attentionMessages } from '../workspace/selectors.js';

const NOW = Date.UTC(2026, 10, 24, 9);
const STATES = JSON.parse(readFileSync(new URL('./fixtures/contract/task-provider-states.json', import.meta.url), 'utf8'));
const STATES_MB = JSON.parse(readFileSync(new URL('./fixtures/contract/menu-bar-states.json', import.meta.url), 'utf8'));
const REPLY_CASES = JSON.parse(readFileSync(new URL('./fixtures/contract/menu-bar-reply-cases.json', import.meta.url), 'utf8'));

test('the card offers four switches, all off by default', () => {
  const s = buildSnapshot(NOW, { zone: 'UTC', photo: false });
  const html = menuBarCard(s);
  assert.match(html, /<h2 class="ws-card-title">[^]*?Menu bar<\/h2>/);
  assert.match(html, /The number beside CodeMie Connect in the menu bar\. Choose what it counts\./);

  // The four titles, verbatim (spec § Copy).
  for (const [, title] of ROWS) assert.match(html, new RegExp(`<strong>${title.replace(/\./g, '\\.')}</strong>`));
  assert.match(html, /id="ws-mb-hint-replies">Needs reply and unacknowledged critical messages, as Inbox counts them\.<\/p>/);
  assert.match(html, /id="ws-mb-hint-meetings">Notes made since you last opened the meeting\.<\/p>/);
  assert.match(html, /id="ws-mb-hint-automations">Results since you last looked at Today or Automations\.<\/p>/);
  // Tasks names the active provider, "Connect" with none.
  assert.match(html, /id="ws-mb-hint-tasks">Your open tasks in Connect\.<\/p>/);
  const withProvider = menuBarCard({ ...s, taskProvider: STATES.ready });
  assert.match(withProvider, /id="ws-mb-hint-tasks">Your open tasks in Todoist\.<\/p>/);

  // No checked toggle: nothing is counted until the user chooses.
  const checked = html.match(/<input [^>]*role="switch"[^>]*\schecked\b[^>]*>/g) || [];
  assert.equal(checked.length, 0);
  assert.equal((html.match(/<input [^>]*role="switch"/g) || []).length, 4);

  // Replies chosen: that one switch is on.
  const withReplies = menuBarCard({ ...s, settings: { ...s.settings, menuBar: { ...s.settings.menuBar, replies: true } } });
  const on = withReplies.match(/<input [^>]*role="switch"[^>]*\schecked\b[^>]*>/g) || [];
  assert.equal(on.length, 1);
  assert.match(on[0], /data-source="replies"/);

  // Each toggle: aria-label its title, aria-describedby its own hint paragraph.
  for (const [key, title] of ROWS) {
    const [tag] = html.match(new RegExp(`<input [^>]*data-source="${key}"[^>]*>`));
    assert.match(tag, new RegExp(`aria-label="${title}"`));
    assert.match(tag, new RegExp(`aria-describedby="ws-mb-hint-${key}"`));
  }
});

test('the status line says what the number is made of', () => {
  const several = { count: 3, counted: ['replies', 'tasks'], sources: { replies: 2, tasks: 1, meetings: 0, automations: 0 } };
  const chosen = { replies: true, tasks: true, meetings: false, automations: false };
  assert.equal(statusLine(several, chosen), 'Now: 3 — 2 messages need a reply, 1 task due or late');

  const zero = { count: 0, counted: ['replies'], sources: { replies: 0, tasks: 0, meetings: 0, automations: 0 } };
  assert.equal(statusLine(zero, { replies: true, tasks: false, meetings: false, automations: false }), 'Now: nothing to count.');

  // Nothing chosen wins even when a source still carries a count.
  const nothingChosen = { count: 0, counted: [], sources: { replies: 2, tasks: 1, meetings: 1, automations: 2 } };
  assert.equal(
    statusLine(nothingChosen, { replies: false, tasks: false, meetings: false, automations: false }),
    'Nothing is counted. The icon stays plain.',
  );

  // The card draws it with role="status": nothing chosen by default, the "Now:" line once replies is.
  const base = buildSnapshot(NOW, { zone: 'UTC' });
  assert.match(menuBarCard(base), /<p class="ws-muted ws-hint" role="status">Nothing is counted\. The icon stays plain\.<\/p>/);
  const withReplies = { ...base, settings: { ...base.settings, menuBar: { ...base.settings.menuBar, replies: true } }, menuBar: STATES_MB.replies };
  assert.match(menuBarCard(withReplies), /<p class="ws-muted ws-hint" role="status">Now: 2 — 2 messages need a reply<\/p>/);
});

test('fixes are listed with a Fix button each', () => {
  const s = withMenuBar(buildSnapshot(NOW, { zone: 'UTC' }), 'amberWithCount');
  const html = menuBarCard(s);
  assert.match(html, /<strong>Needs fixing<\/strong>/);
  assert.match(html, /<ul><li class="ws-mb-fix">/);
  assert.match(html, /<li class="ws-mb-fix"><span>Todoist needs your API token\.<\/span>/);
  assert.match(html, /data-action="menu-bar-fix" aria-label="Fix: Todoist needs your API token\." data-fix="tasks-token"/);
  assert.match(html, /Amber means something needs fixing, such as a sign-in or a plugin token\. It shows only while at least one of these is on\./);
  assert.doesNotMatch(html, /can't be turned off/);

  // Nothing chosen (the default): the fix is still listed, so it can be fixed.
  const plain = withMenuBar(buildSnapshot(NOW, { zone: 'UTC' }), 'nothingChosen');
  plain.menuBar = { ...plain.menuBar, amber: false, fixes: s.menuBar.fixes };
  const plainHtml = menuBarCard(plain);
  assert.match(plainHtml, /<li class="ws-mb-fix"><span>Todoist needs your API token\.<\/span>/);
  assert.match(plainHtml, /role="status">Nothing is counted\. The icon stays plain\.<\/p>/);

  // Every fix text is escaped (an automation named '<b>x</b>').
  const xss = withMenuBar(buildSnapshot(NOW, { zone: 'UTC' }), 'amberWithCount');
  xss.menuBar = { ...xss.menuBar, fixes: [{ id: 'automation:a1', text: 'Automation <b>x</b> failed: boom', open: { route: 'automations' } }] };
  const xssHtml = menuBarCard(xss);
  assert.match(xssHtml, /<span>Automation &lt;b&gt;x&lt;\/b&gt; failed: boom<\/span>/);
  assert.doesNotMatch(xssHtml, /<b>x<\/b>/);
  assert.match(xssHtml, /aria-label="Fix: Automation &lt;b&gt;x&lt;\/b&gt; failed: boom"/);

  // No fixes: no "Needs fixing" section at all.
  const clean = menuBarCard(buildSnapshot(NOW, { zone: 'UTC' }));
  assert.doesNotMatch(clean, /Needs fixing/);
});

test('the reply count matches Inbox', () => {
  const base = buildSnapshot(NOW, { zone: 'UTC' });
  const { records, replies } = REPLY_CASES;
  assert.equal(attentionMessages({ ...base, records }).length, replies);
});

test('Default and Compact draw the same card', () => {
  const compact = buildSnapshot(NOW, { zone: 'UTC' });
  compact.settings.view = 'compact';
  const defaultView = buildSnapshot(NOW, { zone: 'UTC' });
  defaultView.settings.view = 'default';
  assert.equal(menuBarCard(compact), menuBarCard(defaultView));
});

// ---------------------------------------------------------------- seen marks and opening (Task 6)

const HIDDEN_NONE = { ids: [], series: [] };

test('an open meeting with new notes is marked seen once', () => {
  const snapshot = { revision: 7, records: [], menuBar: { newMeetings: ['m-ready'], sources: { automations: 0 } } };
  const args = { snapshot, route: 'meetings', openMeeting: 'm-ready', hidden: HIDDEN_NONE, focused: true, editing: false, modal: false, sent: new Set() };
  assert.deepEqual(seenToSend(args), [{ meetingId: 'm-ready' }]);
  // The same revision, already sent: nothing more to send.
  assert.deepEqual(seenToSend({ ...args, sent: new Set(['7|meeting:m-ready']) }), []);
});

test('hidden meetings with new notes are marked seen on any page', () => {
  const snapshot = { revision: 7, records: [], menuBar: { newMeetings: ['m-x'], sources: { automations: 0 } } };
  const out = seenToSend({ snapshot, route: 'inbox', openMeeting: null, hidden: { ids: ['m-x'], series: [] }, focused: true, editing: false, modal: false, sent: new Set() });
  assert.deepEqual(out, [{ meetingId: 'm-x' }]);
});

test('automation results are seen on Automations, or on Today with its card', () => {
  const some = { revision: 7, records: [], menuBar: { newMeetings: [], sources: { automations: 2 } } };
  const base = { openMeeting: null, hidden: HIDDEN_NONE, focused: true, editing: false, modal: false, sent: new Set() };
  assert.deepEqual(seenToSend({ ...base, snapshot: some, route: 'automations' }), [{ automations: true }]);
  assert.deepEqual(seenToSend({ ...base, snapshot: some, route: 'today', todayCards: ['automations'] }), [{ automations: true }]);
  assert.deepEqual(seenToSend({ ...base, snapshot: some, route: 'today', todayCards: [] }), []);
  const none = { ...some, menuBar: { newMeetings: [], sources: { automations: 0 } } };
  assert.deepEqual(seenToSend({ ...base, snapshot: none, route: 'automations' }), []);
});

test('seen waits for focus and no typing', () => {
  const snapshot = { revision: 7, records: [], menuBar: { newMeetings: ['m-ready'], sources: { automations: 2 } } };
  const hidden = { ids: ['m-ready'], series: [] };
  const situations = [
    { route: 'meetings', openMeeting: 'm-ready' },
    { route: 'inbox', openMeeting: null },
    { route: 'automations', openMeeting: null },
    { route: 'today', todayCards: ['automations'], openMeeting: null },
  ];
  const blocked = [{ focused: false, editing: false, modal: false }, { focused: true, editing: true, modal: false }, { focused: true, editing: false, modal: true }];
  for (const situation of situations) {
    for (const block of blocked) assert.deepEqual(seenToSend({ snapshot, hidden, sent: new Set(), ...situation, ...block }), []);
  }
});

test('seen marks are sent with nothing chosen too, so a later choice never counts what was seen', () => {
  const menuBar = { counted: [], count: 0, newMeetings: ['m-ready'], sources: { replies: 0, tasks: 0, meetings: 1, automations: 2 } };
  const base = { snapshot: { revision: 7, records: [], menuBar }, hidden: HIDDEN_NONE, focused: true, editing: false, modal: false, sent: new Set() };
  assert.deepEqual(seenToSend({ ...base, route: 'meetings', openMeeting: 'm-ready' }), [{ meetingId: 'm-ready' }]);
  assert.deepEqual(seenToSend({ ...base, route: 'automations', openMeeting: null }), [{ automations: true }]);
});

test('menu rows open their place', () => {
  assert.deepEqual(openTarget({ route: 'inbox', lane: 'reply' }), { route: 'inbox', lane: 'reply' });
  assert.deepEqual(openTarget({ route: 'settings', tab: 'meetings-tasks' }), { route: 'settings', tab: 'meetings-tasks' });
  assert.deepEqual(openTarget({ route: 'automations', runId: 'r1', automationId: 'a1' }), { route: 'automations', runId: 'r1', automationId: 'a1' });
  assert.equal(openTarget({ route: 'nope' }), null);
});

test('a hidden recurring series marks its new meeting seen too', () => {
  // A real record this time (review M2): the event carries the series id `isHidden` reads.
  const snapshot = {
    revision: 7,
    records: [{ id: 'm-series', kind: 'event', data: { seriesId: 'series-x' } }],
    menuBar: { newMeetings: ['m-series'], sources: { automations: 0 } },
  };
  const out = seenToSend({ snapshot, route: 'inbox', openMeeting: null, hidden: { ids: [], series: ['series-x'] }, focused: true, editing: false, modal: false, sent: new Set() });
  assert.deepEqual(out, [{ meetingId: 'm-series' }]);
});

test('a refused send keeps its mark for the revision; a new revision retries once (review I1)', async () => {
  const snapshot = { revision: 7, records: [], menuBar: { newMeetings: ['m-1'], sources: { automations: 0 } } };
  const args = { snapshot, route: 'meetings', openMeeting: 'm-1', hidden: HIDDEN_NONE, focused: true, editing: false, modal: false };
  const sent = new Set();
  let attempts = 0;
  const send = () => { attempts++; return Promise.reject(new Error('storage')); };

  const first = seenToSend({ ...args, sent });
  assert.deepEqual(first, [{ meetingId: 'm-1' }]);
  sendSeen(first, snapshot.revision, sent, send);
  await Promise.resolve().then(() => {});

  // A re-render at the same revision: the refused mark's key survived, so nothing is due again —
  // unlike deleting the key on failure, which would resend it forever against another mark due
  // the same render (review I1: 429 sends/s measured that way).
  assert.deepEqual(seenToSend({ ...args, sent }), []);
  assert.equal(attempts, 1);

  // A new revision: the key no longer matches, so the mark is due once more.
  const laterSnapshot = { ...snapshot, revision: 8 };
  const second = seenToSend({ ...args, snapshot: laterSnapshot, sent });
  assert.deepEqual(second, [{ meetingId: 'm-1' }]);
  sendSeen(second, laterSnapshot.revision, sent, send);
  await Promise.resolve().then(() => {});
  assert.equal(attempts, 2);
});
