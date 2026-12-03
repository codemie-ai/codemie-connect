// The Ask page as a pure view (ask-capture design § 5, § 7, Copy "Page", "History", "Turn",
// "States", "Privacy line", Accessibility): the turns and their states, the meta line, the
// history and its groups, the empty page, Back, the follow-up box, the privacy line.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { askPage, turnBlock, metaLine, historyList, historyGroups, emptyPage, answeringLine, nextAskStatus } from '../workspace/view-ask.js';
import { askThread, buildSnapshot, withAsk, withVoice } from './fixtures/workspace-fixture.mjs';

// The fixtures' own clock: ask-states.json's newest thread was updated at 1795000400.
const NOW = 1795000410 * 1000;
const PROFILES = [{ id: 'claude', label: 'Claude Code' }, { id: 'codemie:prod', label: 'CodeMie · prod' }];

/** A snapshot holding the records ask-thread.json's cites point at (all but `drop`). */
function snapshot(askState = 'idle', { drop = [] } = {}) {
  const s = withAsk(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), askState);
  const rec = (id, kind, data = {}) => ({ id, kind, source: 'local', connectionId: null, workspaceId: null, revision: `r-${id}`, updatedAt: 1795000000, data });
  for (const [id, kind] of [['msg-17', 'message'], ['task-3', 'commitment'], ['ev-9', 'event'], ['msg-21', 'message'], ['ev-4', 'event']]) {
    if (!drop.includes(id)) s.records.push(rec(id, kind));
  }
  return s;
}
const thread = () => askThread();
const state = (over = {}) => ({ route: 'ask', ask: { from: '#/inbox', focusBack: null, threadId: 'ask-7f2c', pageText: '', pageError: '', ...over } });
const turnOf = (t, id) => t.turns.find(x => x.id === id);
const opts = (s, over = {}) => ({ snap: s, now: NOW, profiles: PROFILES, ...over });

test('a done turn: the question with its About chip, the answer through renderMarkdown, cite marks as superscript links named by the label, the meta line', () => {
  const s = snapshot();
  const t = thread();
  const html = turnBlock(turnOf(t, 'turn-1'), opts(s));
  assert.match(html, /<article class="ws-ask-turn[^"]*" data-ask-turn="turn-1" aria-labelledby="ask-q-turn-1">/);
  assert.match(html, /<h2 class="ws-ask-q" id="ask-q-turn-1" tabindex="-1">What did I promise Priya this week\?<\/h2>/);
  assert.match(html, /About: Priya N\. · mail · Tue 24 Nov/);
  // Markdown: bold and bullets; the marks are links named by the chip's label.
  assert.match(html, /<strong>Atlas budget<\/strong>/);
  assert.match(html, /<ul><li>The QBR/);
  // M1: a mark is a button (Enter and Space work), named by the chip's label.
  assert.match(html, /<sup><button type="button" class="ws-ask-mark" data-action="ask-mark" data-ask-mark="ask-cite-turn-1-a1" aria-label="Priya N\. · mail · Tue 24 Nov">1<\/button><\/sup>/);
  assert.doesNotMatch(html, /role="link"/);
  assert.doesNotMatch(html, /\[a1\]|\[t2\]/);
  // The chips, in cite order; a fact and a person are not links.
  assert.match(html, /id="ask-cite-turn-1-a1"[^>]*>Priya N\. · mail · Tue 24 Nov</);
  assert.match(html, /id="ask-cite-turn-1-f7"[^>]*>From Knowledge: Atlas rollout</);
  assert.match(html, /id="ask-cite-turn-1-p6"[^>]*>From Knowledge: Marek Novak</);
  // The meta line: profile, seconds, the counts searched with ▾, and the cut.
  assert.match(html, /class="ws-ask-meta"/);
  assert.match(html, /Claude Code · 14 s · from 12 tasks, 7 events, 9 messages, 2 meetings, 1 person, 1 fact · Shortened to fit\./);
  assert.match(html, /tasks 12 \(Todoist\) · events 7, Thu 19 Nov – Thu 3 Dec · messages 9/);
  assert.equal(metaLine({ ...turnOf(t, 'turn-1'), searched: 'tasks 12 (Todoist) · messages 9 · meetings 2', cut: false }, { profiles: PROFILES }), 'Claude Code · 14 s · from 12 tasks, 9 messages, 2 meetings');
  assert.match(metaLine({ ...turnOf(t, 'turn-1'), cut: true }), /Shortened to fit\.$/);
  // A fallback says which profile ran and why.
  // M4: the reason is the turn's stored class, never the profile's live state or message.
  const live = [{ ...PROFILES[0], state: 'not_installed', message: 'Something <b>live</b>.' }, PROFILES[1]];
  const fell = turnBlock({ ...turnOf(t, 'turn-1'), profile: 'codemie:prod', fellBackFrom: 'claude', fallbackReason: 'needs_login' }, opts(s, { profiles: live }));
  assert.match(fell, /Ran on CodeMie · prod because Claude Code wasn’t signed in\./);
  const unknown = turnBlock({ ...turnOf(t, 'turn-1'), profile: 'codemie:prod', fellBackFrom: 'claude', fallbackReason: null }, opts(s, { profiles: live }));
  assert.match(unknown, /Ran on CodeMie · prod because Claude Code couldn’t run\./);
  assert.doesNotMatch(unknown, /live|wasn’t installed/);
  // Nothing in the answer is a time button or a link anywhere.
  assert.doesNotMatch(html, /ws-md-ts|<a [^>]*href/);
});

test('an About marked gone shows "The item you asked about is no longer in Connect."', () => {
  const t = thread();
  const turn = { ...turnOf(t, 'turn-1'), about: { ...turnOf(t, 'turn-1').about, gone: true } };
  assert.match(turnBlock(turn, opts(snapshot())), /The item you asked about is no longer in Connect\./);
  assert.doesNotMatch(turnBlock(turnOf(t, 'turn-1'), opts(snapshot())), /no longer in Connect\./);
});

test('a cite whose record is gone is greyed "No longer in Connect", not a link; a fact chip says "From Knowledge: <title>"', () => {
  const html = turnBlock(turnOf(thread(), 'turn-1'), opts(snapshot('idle', { drop: ['task-3'] })));
  assert.match(html, /class="ws-ask-cite ws-ask-cite-gone"[^>]*id="ask-cite-turn-1-t2"[^>]*>Task · Send the Atlas budget · No longer in Connect</);
  // Its mark is plain text, not a link.
  assert.match(html, /<sup class="ws-ask-mark">2<\/sup>/);
  assert.doesNotMatch(html, /data-ask-mark="ask-cite-turn-1-t2"/);
  assert.match(html, />From Knowledge: Atlas rollout</);
});

test('answering: role="status" "Answering with Claude Code · 9 s" from the job\'s startedAt and Stop with aria-keyshortcuts "Meta+Period"', () => {
  const s = snapshot('running');
  s.jobs = [{ id: 'job-9', kind: 'ask', state: 'running', payload: { threadId: 'ask-7f2c', turnId: 'turn-2', profile: 'claude', startedAt: 1795000401 } }];
  const turn = { id: 'turn-2', at: 1795000390, question: 'When is the QBR?', about: null, state: 'running', answer: null, cites: [], actions: [], searched: null, cut: false, took: null, profile: null, model: null, fellBackFrom: null, error: null, jobId: 'job-9' };
  const html = turnBlock(turn, opts(s, { running: true }));
  // M3: the turn draws the visible line; the one live status node lives outside the page.
  assert.match(html, /<p class="ws-ask-status" data-ask-run="turn-2" data-ask-since="1795000401" data-ask-profile="Claude Code">/);
  assert.match(html, /<span data-ask-tick aria-hidden="true">Answering with Claude Code · 9 s<\/span>/);
  assert.doesNotMatch(html, /role="status"/);
  // Stop lives in the box (see the box test), not in the turn.
  assert.doesNotMatch(html, /ask-stop/);
  assert.equal(answeringLine('Claude Code', 9), 'Answering with Claude Code · 9 s');
  // A queued turn shows the same, from its own time when no job is known.
  const queued = turnBlock({ ...turn, state: 'queued', jobId: 'job-x' }, opts(snapshot('idle')));
  assert.match(queued, /Answering · 20 s/);
});

test('stopped: "Stopped." and Ask again', () => {
  const html = turnBlock(turnOf(thread(), 'turn-3'), opts(snapshot()));
  assert.match(html, /<p class="ws-ask-stopped">Stopped\.<\/p>/);
  assert.match(html, /data-action="ask-again" data-ask-turn="turn-3">Ask again</);
});

test('failed: "Couldn\'t answer: <sentence>" and Try again; profile problems add "Check Settings › AI"; timeout does not', () => {
  const failed = turnOf(thread(), 'turn-2');
  const html = turnBlock(failed, opts(snapshot()));
  assert.match(html, /Couldn’t answer: CodeMie is not signed in\./);
  assert.match(html, /data-action="ask-retry" data-ask-turn="turn-2">Try again</);
  assert.match(html, /data-action="ask-settings"[^>]*>Check Settings › AI</);
  for (const code of ['needs_login', 'not_installed', 'too_old', 'not_configured', 'rate_limited']) {
    assert.match(turnBlock({ ...failed, error: { code, message: 'x.' } }, opts(snapshot())), /Check Settings › AI/, code);
  }
  for (const code of ['timeout', 'invalid_output', 'failed', 'cancelled']) {
    assert.doesNotMatch(turnBlock({ ...failed, error: { code, message: 'x.' } }, opts(snapshot())), /Check Settings › AI/, code);
  }
});

test('Microsoft not connected: the line above the answer', () => {
  const done = turnOf(thread(), 'turn-1');
  const line = 'Microsoft 365 isn’t connected, so this answer leaves out your mail, Teams and calendar.';
  const off = turnBlock({ ...done, searched: 'tasks 2 (Connect) · meetings 0 · Microsoft 365 isn\'t connected' }, opts(snapshot()));
  assert.ok(off.indexOf(line) > 0 && off.indexOf(line) < off.indexOf('ws-ask-answer'), 'the line sits above the answer');
  assert.doesNotMatch(turnBlock(done, opts(snapshot())), /isn’t connected/);
  assert.match(turnBlock(done, opts(snapshot(), { m365: false })), /Microsoft 365 isn’t connected/);
});

test('the follow-up box: "Ask a follow-up…"; disabled with its reason while a turn runs', () => {
  const idle = askPage(state(), snapshot(), thread(), { now: NOW, profiles: PROFILES });
  assert.match(idle, /<input id="ask-follow-up"[^>]*placeholder="Ask a follow-up…"/);
  assert.doesNotMatch(idle, /<input id="ask-follow-up"[^>]*disabled/);
  assert.match(idle, /<button type="button" class="[^"]*" data-action="ask-follow-up" aria-label="Ask"/);
  const busy = askPage(state(), snapshot('running'), thread(), { now: NOW, profiles: PROFILES });
  assert.match(busy, /<input id="ask-follow-up"[^>]*disabled[^>]*aria-describedby="ask-box-why"/);
  assert.match(busy, /<p class="ws-ask-why" id="ask-box-why">Connect is still answering\. Stop it or wait\.<\/p>/);
  // The words typed are kept in the box through a redraw.
  assert.match(askPage(state({ pageText: 'and <Jordan>?' }), snapshot(), thread(), { now: NOW }), /value="and &lt;Jordan&gt;\?"/);
});

test('history groups Today, Yesterday, This week, Earlier; the current is aria-current="page"; ⋯ says which thread it deletes', () => {
  const at = (d, h = 10) => Date.UTC(2026, 10, d, h) / 1000;
  const threads = [
    { id: 'a', title: 'Old one', updatedAt: at(2) },
    { id: 'b', title: 'Monday’s', updatedAt: at(23) },
    { id: 'c', title: 'Yesterday’s', updatedAt: at(25, 22) },
    { id: 'd', title: 'Earlier today', updatedAt: at(26, 1) },
    { id: 'e', title: 'Newest today', updatedAt: at(26, 8) },
  ];
  const groups = historyGroups(threads, Date.UTC(2026, 10, 26, 9), 'UTC');
  assert.deepEqual(groups.map(([g, list]) => [g, list.map(t => t.id)]), [['Today', ['e', 'd']], ['Yesterday', ['c']], ['This week', ['b']], ['Earlier', ['a']]]);
  const html = historyList(snapshot(), 'ask-7f2c', { now: NOW });
  assert.match(html, /<nav class="ws-ask-chats ws-pane" aria-label="Chats">/);
  assert.match(html, /<a class="ws-ask-hrow" href="#\/ask\/ask-7f2c" data-action="ask-history" data-ask-thread="ask-7f2c" aria-current="page"[^>]*>What did I promise Priya this week\?<\/a>/);
  assert.doesNotMatch(html, /data-ask-thread="ask-3a9e" aria-current/);
  assert.match(html, /<button type="button" class="ws-menu-item" data-action="ask-delete" data-ask-thread="ask-7f2c" aria-label="Delete “What did I promise Priya…”">/);
  assert.match(html, /data-action="ask-clear"[^>]*>Clear history</);
});

test('wide draws the Chats pane with "+" (aria-label "New chat", data-action "ask-new") in both views', () => {
  const s = snapshot();
  const compact = { ...s, settings: { ...s.settings, view: 'compact' } };
  for (const snap of [s, compact]) {
    const wide = askPage(state(), snap, thread(), { wide: true, now: NOW });
    assert.match(wide, /<nav class="ws-ask-chats ws-pane"/);
    assert.match(wide, /<div class="ws-ask-pane-head"><h2 class="ws-ask-pane-title">Chats<\/h2><button type="button"[^>]*data-action="ask-new" aria-label="New chat"/);
    assert.match(wide, /<div class="ws-ask-pane ws-pane">/);
    assert.doesNotMatch(wide, /ws-ask-hmenu/);
  }
});

test('narrow folds the chats into a "Chats" menu in the Ask pane\'s head, with the same links and ⋯ deletes, and "+" beside it', () => {
  const narrow = askPage(state(), snapshot(), thread(), { wide: false, now: NOW });
  assert.doesNotMatch(narrow, /<nav class="ws-ask-chats/);
  const head = /<div class="ws-ask-pane-head">.*?<\/div><div class="ws-ask-scroll">/s.exec(narrow)?.[0] || '';
  assert.match(head, /<details class="ws-menu ws-menu-right ws-ask-hmenu" data-menu="ask-history"><summary class="ws-btn ws-btn-secondary" aria-label="Chats">Chats <span aria-hidden="true">▾<\/span>/);
  assert.match(head, /data-action="ask-history"/);
  assert.match(head, /data-action="ask-delete" data-ask-thread="ask-7f2c"/);
  assert.match(head, /data-action="ask-new"[^>]*aria-label="New chat"/);
  const wide = askPage(state(), snapshot(), thread(), { wide: true, now: NOW });
  const links = html => [...html.matchAll(/data-action="ask-history" data-ask-thread="([^"]+)"/g)].map(m => m[1]);
  assert.deepEqual(links(head), links(wide));
});

test('the question is a .ws-ask-q bubble and the answer sits in .ws-ask-a with a .ws-ask-avatar', () => {
  const html = turnBlock(turnOf(thread(), 'turn-1'), opts(snapshot()));
  assert.match(html, /<h2 class="ws-ask-q"/);
  assert.match(html, /<div class="ws-ask-a"><span class="ws-ask-avatar" aria-hidden="true">[^<]*<\/span><div class="ws-ask-a-body">/);
  assert.ok(html.indexOf('ws-ask-q') < html.indexOf('ws-ask-a"'));
  assert.ok(html.indexOf('ws-ask-a"') < html.indexOf('ws-ask-answer'));
});

test('the sources are chips in .ws-ask-sources, and the meta line sits in .ws-ask-acts as .ws-ask-meta', () => {
  const html = turnBlock(turnOf(thread(), 'turn-1'), opts(snapshot()));
  assert.match(html, /<ul class="ws-ask-cites ws-ask-sources"><li>/);
  const acts = /<div class="ws-ask-acts">.*<\/div><\/div><\/article>/s.exec(html)?.[0] || '';
  assert.match(acts, /<details class="ws-ask-meta">/);
  assert.match(acts, /ws-ask-actions/);
  assert.ok(html.indexOf('ws-ask-sources') < html.indexOf('ws-ask-acts'));
});

test('while answering, Stop is inside the box form, and the input is disabled with its reason', () => {
  const html = askPage(state(), snapshot('running'), thread(), { now: NOW, profiles: PROFILES });
  const form = /<form class="ws-ask-page-box".*?<\/form>/s.exec(html)?.[0] || '';
  assert.match(form, /data-action="ask-stop"[^>]*aria-keyshortcuts="Meta\+Period">Stop/);
  assert.match(form, /<input id="ask-follow-up"[^>]*disabled[^>]*aria-describedby="ask-box-why"/);
  assert.doesNotMatch(form, /data-action="ask-follow-up"/);
  assert.match(html, /<p class="ws-ask-why" id="ask-box-why">/);
  assert.equal([...html.matchAll(/data-action="ask-stop"/g)].length, 1);
});

test('running in another chat: the open chat\'s box is enabled with the send button and no Stop', () => {
  const s = snapshot('running');
  const html = askPage(state({ threadId: 'ask-3a9e' }), s, thread(), { now: NOW, profiles: PROFILES });
  assert.ok(s.ask.running.every(r => r.threadId !== 'ask-3a9e'));
  assert.doesNotMatch(html, /data-action="ask-stop"/);
  assert.doesNotMatch(html, /<input id="ask-follow-up"[^>]*disabled/);
  assert.doesNotMatch(html, /ask-box-why/);
  assert.match(html, /data-action="ask-follow-up" aria-label="Ask" title="Ask">/);
  const empty = askPage(state({ threadId: null }), s, null, { now: NOW });
  assert.doesNotMatch(empty, /data-action="ask-stop"/);
  assert.doesNotMatch(empty, /<input id="ask-follow-up"[^>]*disabled/);
});

test('two chats answering: each running row has the spinner "Answering"; the open one has Stop with its own job', () => {
  const s = snapshot('twoRunning');
  const row = (html, id) => new RegExp(`<a class="ws-ask-hrow" href="#/ask/${id}"[^>]*>.*?</a>`, 's').exec(html)?.[0] || '';
  for (const wide of [true, false]) {
    const html = askPage(state({ threadId: 'ask-3a9e' }), s, thread(), { wide, now: NOW });
    assert.match(row(html, 'ask-7f2c'), /<span class="ws-spinner ws-ask-hmark" aria-hidden="true"><\/span><span class="ws-sr">Answering<\/span>/);
    assert.match(row(html, 'ask-51bd'), /<span class="ws-sr">Answering<\/span>/);
    assert.doesNotMatch(row(html, 'ask-3a9e'), /Answering|ws-ask-hmark/);
    assert.doesNotMatch(html, /data-action="ask-stop"/);
  }
  const a = askPage(state({ threadId: 'ask-51bd' }), s, thread(), { now: NOW });
  assert.match(a, /data-action="ask-stop" data-job="job-10"/);
  const b = askPage(state({ threadId: 'ask-7f2c' }), s, thread(), { now: NOW });
  assert.match(b, /data-action="ask-stop" data-job="job-9"/);
});

test('a chat whose newest answer ended unseen shows the dot "New answer"; seen, or no storage, none', () => {
  const s = snapshot('twoRunning');
  const row = (html, id) => new RegExp(`<a class="ws-ask-hrow" href="#/ask/${id}"[^>]*>.*?</a>`, 's').exec(html)?.[0] || '';
  const dot = /<span class="ws-ask-hdot ws-ask-hmark" aria-hidden="true"><\/span><span class="ws-sr">New answer<\/span>/;
  assert.match(row(askPage(state({ threadId: null, seen: {} }), s, null, { wide: true, now: NOW }), 'ask-3a9e'), dot);
  assert.match(row(askPage(state({ threadId: null, seen: {} }), s, null, { wide: false, now: NOW }), 'ask-3a9e'), dot);
  assert.doesNotMatch(row(askPage(state({ threadId: null, seen: { 'ask-3a9e': 1 } }), s, null, { wide: true, now: NOW }), 'ask-3a9e'), /New answer/);
  assert.doesNotMatch(askPage(state({ threadId: null, seen: null }), s, null, { wide: true, now: NOW }), /New answer/);
  // A running chat shows the spinner, never the dot.
  assert.doesNotMatch(row(askPage(state({ threadId: null, seen: {} }), s, null, { wide: true, now: NOW }), 'ask-7f2c'), /New answer/);
});

test('at the limit the box shows "Connect is answering 2 questions. Wait for one to finish."', () => {
  const html = askPage(state({ pageError: 'Connect is answering 2 questions. Wait for one to finish.' }), snapshot('twoRunning'), thread(), { now: NOW });
  assert.match(html, /<p class="ws-ask-error" role="alert">Connect is answering 2 questions\. Wait for one to finish\.<\/p>/);
});

test('when idle the box shows the send button named "Ask" and no Stop', () => {
  const html = askPage(state(), snapshot(), thread(), { now: NOW, profiles: PROFILES });
  const form = /<form class="ws-ask-page-box".*?<\/form>/s.exec(html)?.[0] || '';
  assert.match(form, /data-action="ask-follow-up" aria-label="Ask"/);
  assert.doesNotMatch(html, /data-action="ask-stop"/);
});

test('the privacy line is p.ws-ask-fine after the box', () => {
  const html = askPage(state(), snapshot(), thread(), { now: NOW });
  assert.ok(html.indexOf('</form>') < html.indexOf('class="ws-ask-fine"'));
  assert.match(html, /<div class="ws-ask-dock"><form[\s\S]*<p class="ws-ask-fine">[\s\S]*<\/p><\/div>/);
});

test('Back is a button in the Ask pane\'s head, still named "Back to <page>"', () => {
  const html = askPage(state(), snapshot(), thread(), { wide: true, now: NOW });
  const head = /<div class="ws-ask-pane ws-pane"><div class="ws-ask-pane-head">.*?<\/div>/s.exec(html)?.[0] || '';
  assert.match(head, /<button type="button" class="ws-ask-back" data-action="ask-back">← Back to Inbox<\/button>/);
});

test('the empty page shows the line and three examples that fill the box', () => {
  const html = askPage(state({ threadId: null }), snapshot('empty'), null, { now: NOW });
  assert.match(html, /Ask about your mail, meetings, calendar and tasks\./);
  const examples = [...html.matchAll(/data-action="ask-example" data-text="([^"]+)"/g)].map(m => m[1]);
  assert.deepEqual(examples, ['What’s due this week?', 'What did I agree in my last meeting?', 'Who’s waiting on me?']);
  assert.equal(emptyPage().includes('Ask about your mail'), true);
  assert.match(html, /<input id="ask-follow-up"[^>]*aria-label="Ask Connect"/);
  assert.doesNotMatch(html, /ws-ask-chats/);
});

test('Back names the page Ask was opened from', () => {
  assert.match(askPage(state(), snapshot(), thread(), { now: NOW }), /<button type="button" class="ws-ask-back" data-action="ask-back">← Back to Inbox<\/button>/);
  assert.match(askPage(state({ from: '#/meetings/ev-4/summary' }), snapshot(), thread(), { now: NOW }), /← Back to Meetings/);
  assert.match(askPage(state({ from: '#/settings/ai' }), snapshot(), thread(), { now: NOW }), /← Back to Settings/);
  assert.match(askPage(state({ from: null }), snapshot(), thread(), { now: NOW }), /← Back to Today/);
});

test('each turn is an article labelled by its question; the page region is labelled "Ask"', () => {
  const html = askPage(state(), snapshot(), thread(), { now: NOW });
  assert.match(html, /<section class="ws-ask-page" aria-label="Ask">/);
  assert.equal([...html.matchAll(/<article class="ws-ask-turn/g)].length, 3);
  assert.match(html, /<h1 class="ws-sr">Ask<\/h1>/);
  // A thread that is gone says so.
  assert.match(askPage(state(), snapshot(), { missing: true }, { now: NOW }), /That conversation is gone\. Ask again\./);
});

test('the privacy line names the box’s "This time" pick', () => {
  const ai = { status: 'ready', profiles: PROFILES, settings: {}, chosen: {} };
  const html = askPage(state({ runWith: { profile: 'codemie:prod', use: 'once' } }), snapshot(), thread(), { now: NOW, profiles: PROFILES, ai });
  assert.match(html, /<p class="ws-ask-fine">[^<]*goes to <span data-run-dest="ask-run">CodeMie · prod, chosen under Run with<\/span>\. Ask never sends/);
  const route = askPage(state(), snapshot(), thread(), { now: NOW, profiles: PROFILES, ai });
  assert.match(route, /goes to <span data-run-dest="ask-run">the AI profile Ask uses \(Settings › AI\)<\/span>\./);
});

test('the privacy line is verbatim with the provider name, and without facts when the voice is off', () => {
  const on = withVoice(snapshot(), 'ready');
  assert.match(askPage(state(), on, thread(), { now: NOW }), /<p class="ws-ask-fine">Answers use what Connect has on this Mac: your tasks, calendar, mail and Teams previews, meeting notes, and facts from Knowledge when your voice is on\. Only what fits each question goes to <span data-run-dest="ask-run">the AI profile Ask uses \(Settings › AI\)<\/span>\. Ask never sends or changes anything; you choose each action\.<\/p>/);
  const off = askPage(state(), withVoice(snapshot(), 'off'), thread(), { now: NOW });
  assert.match(off, /<p class="ws-ask-fine">Answers use what Connect has on this Mac: your tasks, calendar, mail and Teams previews, and meeting notes\. Only what fits each question goes to <span data-run-dest="ask-run">the AI profile Ask uses \(Settings › AI\)<\/span>\. Ask never sends or changes anything; you choose each action\.<\/p>/);
});

test('answer, question, label and searched text are escaped; markdown links are not followed', () => {
  const evil = '<img src=x onerror=alert(1)>';
  const done = turnOf(thread(), 'turn-1');
  const turn = { ...done, question: `Q ${evil}`, answer: `A ${evil} [click](javascript:alert(1)) [a1]`, about: { kind: 'message', recordId: 'msg-17', label: `L ${evil}` }, searched: `tasks 1 (${evil})`, cites: [{ ...done.cites[0], label: `C ${evil}` }] };
  const html = turnBlock(turn, opts(snapshot()));
  assert.doesNotMatch(html, /<img/);
  assert.doesNotMatch(html, /href="javascript/);
  assert.match(html, /\[click\]\(javascript:alert\(1\)\)/);
  const page = historyList({ ...snapshot(), ask: { threads: [{ id: 'x', title: evil, updatedAt: 1795000000 }] } }, null, { now: NOW });
  assert.doesNotMatch(page, /<img/);
});

test('Default and Compact draw the same turn markup', () => {
  const t = thread();
  const s = snapshot();
  const compact = { ...s, settings: { ...s.settings, view: 'compact' } };
  for (const turn of t.turns) assert.equal(turnBlock(turn, opts(s)), turnBlock(turn, opts(compact)));
});

test('M3: the live status changes only when the answer\'s state changes, its seconds every 5 s at most', () => {
  const run = { turnId: 'turn-2', profile: 'Claude Code', since: 100 };
  const a = nextAskStatus(null, run, 109);
  assert.deepEqual(a, { turnId: 'turn-2', secs: 9, text: 'Answering with Claude Code · 9 s' });
  assert.equal(nextAskStatus(a, run, 110), a, 'a redraw a second later changes nothing');
  assert.equal(nextAskStatus(a, run, 113), a);
  assert.equal(nextAskStatus(a, run, 114).text, 'Answering with Claude Code · 14 s');
  const other = nextAskStatus(a, { ...run, turnId: 'turn-3' }, 110);
  assert.equal(other.turnId, 'turn-3');
  const idle = nextAskStatus(a, null, 120);
  assert.deepEqual(idle, { turnId: null, secs: 0, text: '' });
  assert.equal(nextAskStatus(idle, null, 130), idle);
  assert.equal(nextAskStatus(null, null, 130), null);
});

// ---------------------------------------------------------------- cites and actions (Task 11)

test('a cite chip whose record is in Connect is a button "ask-cite"; a person, a fact and a gone record are not', () => {
  const html = turnBlock(turnOf(thread(), 'turn-1'), opts(snapshot('idle', { drop: ['task-3'] })));
  assert.match(html, /<button type="button" class="ws-ask-cite" id="ask-cite-turn-1-a1" data-action="ask-cite" data-ask-turn="turn-1" data-ask-cite="a1">Priya N\. · mail · Tue 24 Nov<\/button>/);
  for (const id of ['e3', 'm4', 'n5']) assert.match(html, new RegExp(`data-action="ask-cite" data-ask-turn="turn-1" data-ask-cite="${id}"`));
  for (const id of ['t2', 'p6', 'f7']) assert.doesNotMatch(html, new RegExp(`data-ask-cite="${id}"`));
  // The mark still focuses its chip.
  assert.match(html, /data-ask-mark="ask-cite-turn-1-a1"/);
});

test('the actions: "+ Add as task", "Open <label>", "✦ Draft a reply to <name>" with their controls; an action whose ref is gone is not drawn', () => {
  const html = turnBlock(turnOf(thread(), 'turn-1'), opts(snapshot()));
  assert.match(html, /<div class="ws-ask-actions">/);
  assert.match(html, /<button type="button" class="ws-btn ws-btn-secondary ws-btn-sm" data-action="ask-task" data-ask-turn="turn-1" data-ask-index="0">\+ Add as task<\/button>/);
  assert.match(html, /data-action="ask-go" data-ask-turn="turn-1" data-ask-index="1">Open Event · Fri 27 Nov 10:00 · QBR<\/button>/);
  assert.match(html, /data-action="ask-reply" data-ask-turn="turn-1" data-ask-index="2"><span aria-hidden="true">✦<\/span> Draft a reply to Jordan Lee<\/button>/);
  // The actions sit after the chips and before the meta line.
  assert.ok(html.indexOf('ws-ask-cites') < html.indexOf('ws-ask-actions'));
  assert.ok(html.indexOf('ws-ask-actions') < html.indexOf('ws-ask-meta'));
  // The event and Jordan's message left: only Add as task stays, keeping its index.
  const gone = turnBlock(turnOf(thread(), 'turn-1'), opts(snapshot('idle', { drop: ['ev-9', 'msg-21'] })));
  assert.match(gone, /data-action="ask-task" data-ask-turn="turn-1" data-ask-index="0"/);
  assert.doesNotMatch(gone, /ask-go|ask-reply/);
  // No actions, no row.
  assert.doesNotMatch(turnBlock({ ...turnOf(thread(), 'turn-1'), actions: [] }, opts(snapshot())), /ws-ask-actions/);
  // No control name the tour's deny-list words would catch.
  for (const name of html.match(/data-action="[^"]+"/g)) assert.doesNotMatch(name, /send|confirm|prepare|open|draft|delete|link/);
});

test('action labels are escaped', () => {
  const evil = '<img src=x onerror=alert(1)>';
  const done = turnOf(thread(), 'turn-1');
  const turn = { ...done, actions: [{ ...done.actions[1], label: `Event ${evil}` }, { ...done.actions[2], label: `J ${evil} · Teams` }] };
  const html = turnBlock(turn, opts(snapshot()));
  assert.doesNotMatch(html, /<img/);
  assert.match(html, /Open Event &lt;img/);
});

test('the narrow Chats menu panel is a nav named "Chats"', () => {
  const narrow = askPage(state(), snapshot(), thread(), { wide: false, now: NOW });
  assert.match(narrow, /<div class="ws-menu-panel"><nav aria-label="Chats"><h3 class="ws-ask-hgroup">/);
});

test('the closed Chats summary draws one mark: the spinner for another chat answering, else the dot for an unseen answer, else none', () => {
  const summary = html => /<summary class="ws-btn ws-btn-secondary" aria-label="Chats">.*?<\/summary>/s.exec(html)?.[0] || '';
  const s = snapshot('twoRunning');
  const spin = summary(askPage(state({ threadId: 'ask-3a9e', seen: {} }), s, thread(), { wide: false, now: NOW }));
  assert.match(spin, /<span class="ws-spinner ws-ask-hmark" aria-hidden="true"><\/span><span class="ws-sr">Answering<\/span>/);
  assert.doesNotMatch(spin, /New answer/);
  const dot = summary(askPage(state({ threadId: null, seen: {} }), snapshot(), null, { wide: false, now: NOW }));
  assert.match(dot, /<span class="ws-ask-hdot ws-ask-hmark" aria-hidden="true"><\/span><span class="ws-sr">New answer<\/span>/);
  const none = summary(askPage(state({ threadId: null, seen: { 'ask-7f2c': 2, 'ask-3a9e': 1, 'ask-51bd': 1 } }), snapshot(), null, { wide: false, now: NOW }));
  assert.doesNotMatch(none, /ws-ask-hmark/);
});

// ---------------------------------------------------------------- Run with (2026-12-03-run-with-picker)

test('the Ask page box has "Run with" under it, from state.ask.runWith; opening it keeps the question', () => {
  const ai = { status: 'ready', profiles: [{ id: 'claude', label: 'Claude Code', state: 'ready', kind: { type: 'native' }, models: [{ id: 'opus', label: 'Opus' }] }], settings: { defaultProfile: 'claude', routes: {} }, chosen: { ask: { profile: 'claude', model: null, fallback: null } } };
  const closed = askPage(state({ threadId: null, pageText: 'When is the QBR?' }), snapshot(), null, { now: NOW, ai });
  assert.match(closed, /<form class="ws-ask-page-box"[^]*class="ws-btn ws-btn-primary ws-btn-icon ws-ask-send"[^]*data-run-with-field="ask-run"[^]*<\/form>/, 'inside the box, after Ask in the DOM so Tab reaches Ask first (the CSS puts it at the left)');
  assert.match(closed, /ws-run-with-choice">Claude Code<\/span>/);
  assert.doesNotMatch(closed, /Profile default/);
  assert.doesNotMatch(closed, /id="ask-run-panel"/);
  const open = askPage(state({ threadId: null, pageText: 'When is the QBR?', runWith: { open: true, profile: 'claude', model: 'opus' } }), snapshot(), null, { now: NOW, ai });
  assert.match(open, /id="ask-run-panel"/);
  assert.match(open, /ws-run-with-choice">Claude Code · Opus<\/span>/);
  assert.match(open, /All Ask answers/);
  assert.match(open, /value="When is the QBR\?"/);
  const refused = askPage(state({ threadId: null, runWith: { open: true, profile: 'claude', error: 'That model is not offered by this profile.' } }), snapshot(), null, { now: NOW, ai });
  assert.match(refused, /data-run-with-field="ask-run"[^]*role="alert">That model is not offered by this profile\./);
  // The follow-up box of a thread has it too.
  assert.match(askPage(state(), snapshot(), thread(), { now: NOW, ai }), /data-run-with-field="ask-run"/);
});

test('an answer started with a "Run with" pick (payload.run) says "chosen" on its answering line', () => {
  const s = snapshot('running');
  s.jobs = [{ id: 'job-9', kind: 'ask', state: 'running', payload: { threadId: 'ask-7f2c', turnId: 'turn-2', profile: 'claude', startedAt: 1795000401, run: { profile: 'claude' } } }];
  const turn = { id: 'turn-2', at: 1795000390, question: 'When is the QBR?', about: null, state: 'running', answer: null, cites: [], actions: [], searched: null, cut: false, took: null, profile: null, model: null, fellBackFrom: null, error: null, jobId: 'job-9' };
  const html = turnBlock(turn, opts(s, { running: true }));
  assert.match(html, /data-ask-profile="Claude Code" data-ask-chosen>/);
  assert.match(html, /<span data-ask-tick aria-hidden="true">Answering with Claude Code · chosen · 9 s<\/span>/);
  assert.equal(answeringLine('Claude Code', 9, true), 'Answering with Claude Code · chosen · 9 s');
  assert.equal(answeringLine('', 9, true), 'Answering · chosen · 9 s');
  s.jobs[0].payload.run = undefined;
  assert.doesNotMatch(turnBlock(turn, opts(s, { running: true })), /chosen/);
});
