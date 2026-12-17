// Reply Twin view-models (twin-model.js): held approvals, the Communication Rule an Inbox thread
// falls under (as native `twin::rules::match_rule` picks it), the structured reports workflows
// publish and the Thread Inspector's view of a `twin_event_inspect` answer. Records come from the
// Rust contract fixtures; every person and address is invented.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  pendingApprovals, pendingApprovalsCount, interruptedApprovals, interruptedNote, commRules, matchRule, ruleForConversation,
  isReportRun, reportRuns, selectedReport, latestPinnedReports, reportCategory, reportTasks, reportLinkedEvents,
  myNames, inspectorView, autopilotArmed, conversationTarget, sameTarget, mailRecipientCount, replyAllDefault,
  catchupSince, catchupCounts, twinInUse, approvalOutcome, isChannelPost,
} from '../workspace/twin-model.js';
import { renderThreadInspector } from '../workspace/view-reports.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';

const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const NOW = Date.now();
const clone = value => JSON.parse(JSON.stringify(value));
/** The fixture snapshot with these contract records added (local records of the workspace). */
function snapshot(...names) {
  const s = buildSnapshot(NOW, { photo: false, zone: 'UTC' });
  for (const name of names) s.records.push(...contract(name));
  return s;
}
const message = (s, id) => s.records.find(r => r.kind === 'message' && r.id === id);
/** A comm_rule record as native stores it. */
const rule = (id, targetKind, targetRef, extra = {}, updatedAt = 1795000000) => ({
  id, kind: 'comm_rule', source: 'local', connectionId: null, workspaceId: 'personal', revision: `r-${id}`, updatedAt,
  data: { id, enabled: true, targetKind, targetRef, label: id, mode: 'auto', playbook: 'default', relevance: 'direct', settleSecs: 45, deliveryShape: 'single', confidenceThreshold: 0.85, topics: [], ...extra },
});
const msg = (id, source, data) => ({ id, kind: 'message', source, connectionId: 'acct', workspaceId: null, revision: 'r', updatedAt: 1, data: { text: 'Ping', at: 1, ...data } });
const ids = rules => rules.map(r => r.id);

// ---------------------------------------------------------------- approvals

test('pending approvals are the twin_approval records still waiting, newest first', () => {
  const s = snapshot('twin-approvals');
  assert.deepEqual(pendingApprovals(s).map(r => r.id), ['ap-release-chan', 'ap-roadmap-budget']);
  assert.equal(pendingApprovalsCount(s), 2);
  // A resolved one no longer counts; one without a status is still waiting.
  s.records.find(r => r.id === 'ap-release-chan').data.status = 'sent';
  delete s.records.find(r => r.id === 'ap-roadmap-budget').data.status;
  assert.equal(pendingApprovalsCount(s), 1);
  assert.equal(pendingApprovalsCount(buildSnapshot(NOW, { photo: false })), 0);
});

test('an approved reply whose sending stopped waits with a note and still counts, but cannot be sent again', () => {
  const s = snapshot('twin-approvals');
  const ap = s.records.find(r => r.id === 'ap-release-chan');
  Object.assign(ap.data, { status: 'unknown_outcome', sentMessages: ['First line went out'] });
  assert.deepEqual(pendingApprovals(s).map(r => r.id), ['ap-roadmap-budget'], 'no Approve & send for it');
  assert.deepEqual(interruptedApprovals(s).map(r => r.id), ['ap-release-chan']);
  assert.equal(pendingApprovalsCount(s), 2, 'it still reaches the person');
  assert.match(interruptedNote(ap.data), /Check the thread before sending again/);
  ap.data.outcomeNote = '1 of 2 message(s) went out before sending stopped. Check the thread before sending again.';
  assert.equal(interruptedNote(ap.data), ap.data.outcomeNote);
});

test('approvalOutcome reads a workflow Decide outcome off a mail_outcome approval (AC9), null for anything else', () => {
  const outcome = contract('twin-approval-outcome');
  assert.deepEqual(approvalOutcome(outcome.data), {
    id: 'approve', name: 'Approve', reason: 'Ann asks for 500, under the limit.',
    recipients: ['ann@example.test', 'bob@example.test', 'dana@example.test'],
    replyHtml: '<p>Hi Ann,</p><p><a href="mailto:dana@example.test" id="OWAAM0123456789ABCDEF0123456789ABCDEF">@Dana Fox</a> will book it.</p><p>Taylor</p>',
  });
  // A held reply without a workflow outcome, and anything not an approval at all, answer null.
  const [plain] = contract('twin-approvals');
  assert.equal(approvalOutcome(plain.data), null);
  assert.equal(approvalOutcome({ dispatchTarget: { kind: 'mail' } }), null);
  assert.equal(approvalOutcome(null), null);
  assert.equal(approvalOutcome({}), null);
  // pendingApprovals reads a mail_outcome approval like any other held reply.
  const s = snapshot();
  s.records.push(outcome);
  assert.deepEqual(pendingApprovals(s).map(r => r.id), ['approval-1']);
});

// ---------------------------------------------------------------- Communication Rules

test('comm rules are read as native normalises them, newest first, settings and unknown kinds left out', () => {
  const s = snapshot('twin-comm-rules');
  assert.deepEqual(ids(commRules(s)), ['rule-chan-release', 'rule-dm-jordan', 'rule-mail-stakeholders'], 'twin_settings is not a rule');
  s.records.push(
    rule('chan-prefixed', 'channel', '  channel:team-ops:chan-incidents ', {}, 1),
    rule('chan-ids', 'channel', '', { teamId: 'team-qa', channelId: 'chan-bugs' }, 2),
    rule('fallback', 'fallback_dm', '', { id: '' }, 3),
    rule('bogus', 'everyone', '*', {}, 4),
  );
  const all = commRules(s);
  const by = id => all.find(r => r.id === id);
  assert.equal(by('chan-prefixed').targetRef, 'team-ops:chan-incidents');
  assert.equal(by('chan-ids').targetRef, 'team-qa:chan-bugs');
  assert.equal(by('fallback').targetRef, '*', 'an empty fallback is "*", and the record id stands in for a missing one');
  assert.equal(by('bogus'), undefined);
  assert.equal(by('rule-dm-jordan').mode, 'auto');
  assert.equal(by('rule-dm-jordan').playbook, 'close-teammates');
  // When each rule last changed: its record's time, which orders them.
  assert.equal(by('chan-prefixed').updatedAt, 1);
  assert.equal(by('chan-ids').updatedAt, 2);
  assert.equal(by('rule-chan-release').updatedAt, s.records.find(r => r.id === 'rule-chan-release').updatedAt);
  assert.ok(Number.isFinite(by('rule-chan-release').updatedAt));
});

test('an Inbox thread gets the rule native would apply to it', () => {
  const s = snapshot('twin-comm-rules');
  // A 1:1 chat by its chat id, mail by its sender's domain; a group chat no rule names has none.
  assert.equal(ruleForConversation(s, message(s, 'c-reply-1'))?.id, 'rule-dm-jordan');
  assert.equal(ruleForConversation(s, message(s, 'm-reply-1'))?.id, 'rule-mail-stakeholders');
  assert.equal(ruleForConversation(s, message(s, 'c-reply-2')), null);
  // A channel post by its team and channel; a sibling channel is not the rule's.
  const post = msg('ch-1', 'channel:team-eng:chan-release', { channel: 'chat', chatKind: 'team_channel', chatType: 'channel', teamId: 'team-eng', channelId: 'chan-release', conversationId: 'channel:team-eng:chan-release:root-rel-1', from: 'Sam Okafor' });
  assert.equal(ruleForConversation(s, post)?.id, 'rule-chan-release');
  const sibling = msg('ch-2', 'channel:team-eng:chan-random', { channel: 'chat', chatKind: 'team_channel', teamId: 'team-eng', channelId: 'chan-random', from: 'Sam Okafor' });
  assert.equal(ruleForConversation(s, sibling), null);
  // A disabled rule is skipped.
  s.records.find(r => r.id === 'rule-dm-jordan').data.enabled = false;
  assert.equal(ruleForConversation(s, message(s, 'c-reply-1')), null);
  assert.equal(ruleForConversation(s, null), null);
});

test('the target a rule for one conversation names: the chat, the channel or the mail sender', () => {
  const s = snapshot();
  assert.deepEqual(conversationTarget(message(s, 'c-reply-1')), { targetKind: 'dm', targetRef: 'chat:chat-jordan' });
  assert.deepEqual(conversationTarget(message(s, 'c-reply-2')), { targetKind: 'group', targetRef: 'chat:chat-group' });
  assert.deepEqual(conversationTarget(message(s, 'm-reply-1')), { targetKind: 'mail', targetRef: 'priya.n@example.test' });
  assert.equal(conversationTarget(message(s, 'm-thread-mine')), null, 'your own Outlook mail is not answered');
  // A channel post by its team and channel as Teams spells them; a channel id may hold ':'.
  const post = msg('ch-1', 'channel:Team-Eng:19:ops@thread.tacv2', { channel: 'chat', chatKind: 'team_channel', conversationId: 'channel:Team-Eng:19:ops@thread.tacv2:root-1', from: 'Sam Okafor' });
  assert.deepEqual(conversationTarget(post), { targetKind: 'channel', targetRef: 'Team-Eng:19:ops@thread.tacv2' });
  const byIds = msg('ch-2', 'channel:team-eng:chan-release', { channel: 'chat', chatKind: 'team_channel', teamId: 'team-eng', channelId: 'chan-release', from: 'Sam Okafor' });
  assert.deepEqual(conversationTarget(byIds), { targetKind: 'channel', targetRef: 'team-eng:chan-release' });
  // A chat id keeps its case; a chat of an explicit unknown type gets none, as native fails closed.
  const vip = msg('d', 'chat:19:VIP-thread', { channel: 'chat', chatType: 'oneOnOne', chatId: '19:VIP-thread', from: 'Robin Hale' });
  assert.deepEqual(conversationTarget(vip), { targetKind: 'dm', targetRef: 'chat:19:VIP-thread' });
  assert.equal(conversationTarget(msg('u', 'chat:19:x', { channel: 'chat', chatType: 'unknownFutureValue', from: 'Robin Hale' })), null);
  assert.equal(conversationTarget(null), null);
  // A rule for that target is the one native picks for the message, ahead of every other tier.
  for (const m of [message(s, 'c-reply-1'), message(s, 'c-reply-2'), message(s, 'm-reply-1'), post, byIds, vip]) {
    const t = conversationTarget(m);
    const rules = commRules({ records: [rule('own', t.targetKind, t.targetRef, {}, 1), rule('fallback', 'fallback_dm', '*', {}, 2), rule('domain', 'mail', '@example.test', {}, 3)] });
    assert.equal(matchRule(rules, m)?.id, 'own', m.id);
    assert.ok(sameTarget(rules.find(r => r.id === 'own'), t), m.id);
  }
});

test('same target: a rule names exactly this chat, channel or sender, in any case', () => {
  const rules = commRules({ records: [
    rule('dm', 'dm', 'chat:19:Peer'), rule('group', 'group', 'chat:19:peer'), rule('chan', 'channel', 'channel:Team-1:Chan-1'),
    rule('mail', 'mail', 'Ann@Example.org'), rule('domain', 'mail', '@example.org'), rule('fallback', 'fallback_dm', '*'),
  ] });
  const ids = target => rules.filter(r => sameTarget(r, target)).map(r => r.id);
  assert.deepEqual(ids({ targetKind: 'dm', targetRef: 'chat:19:peer' }), ['dm']);
  assert.deepEqual(ids({ targetKind: 'group', targetRef: 'chat:19:PEER' }), ['group']);
  assert.deepEqual(ids({ targetKind: 'channel', targetRef: 'team-1:chan-1' }), ['chan']);
  assert.deepEqual(ids({ targetKind: 'mail', targetRef: 'ann@example.org' }), ['mail'], 'a domain rule is not this sender’s own');
  assert.deepEqual(ids(null), []);
});

test('mail recipients with you, counted as native counts them for Reply all', () => {
  const data = {
    to: [{ emailAddress: { name: 'Taylor Morgan', address: 'taylor.morgan@example.test' } }, { emailAddress: { name: 'Ann Lee', address: 'Ann@example.org' } }],
    cc: [{ address: 'ann@example.org' }, ' lee@example.org ', { emailAddress: { name: 'No address' } }, null],
    toRecipients: [{ emailAddress: { address: 'kim@example.org' } }],
    ccRecipients: 'not a list',
  };
  assert.equal(mailRecipientCount(data), 4, 'you, Ann once, Lee and Kim; entries with no address are left out');
  assert.equal(mailRecipientCount({}), 0);
  assert.equal(mailRecipientCount(null), 0);
  // To: you, Cc: one other is two: Reply all keeps the Cc. To: you alone is one: the sender.
  const toMe = { to: [{ emailAddress: { address: 'taylor.morgan@example.test' } }] };
  assert.equal(replyAllDefault(mailRecipientCount(toMe)), false);
  assert.equal(replyAllDefault(mailRecipientCount({ ...toMe, cc: [{ emailAddress: { address: 'sam@example.org' } }] })), true);
  // 2 to 8 addresses: Reply all; one, or more than 8: the sender alone.
  assert.deepEqual([0, 1, 2, 8, 9].map(replyAllDefault), [false, false, true, true, false]);
});

test('Autopilot is armed only when its settings say so', () => {
  const s = snapshot('twin-comm-rules');
  assert.equal(autopilotArmed(s), true);
  s.records.find(r => r.kind === 'twin_settings').data.armed = false;
  assert.equal(autopilotArmed(s), false);
  assert.equal(autopilotArmed(snapshot()), false, 'never set: paused');
});

test('rule precedence: channel > chat id > sender > mail domain > fallback DM', () => {
  const rules = commRules({ records: [
    rule('fallback-dm', 'fallback_dm', '*', { mode: 'draft' }),
    rule('mail-domain', 'mail', '*@partner.example', { mode: 'digest' }),
    rule('mail-sender', 'mail', 'cto@partner.example'),
    rule('dm-sender-name-ignored', 'dm', 'Robin Hale', { mode: 'auto' }),
    rule('dm-sender-id', 'dm', 'aad-robin-1', { mode: 'draft' }),
    rule('dm-thread', 'dm', '19:vip-thread'),
    rule('group-thread', 'group', 'chat:19:squad-group'),
    rule('chan-eng', 'channel', 'team-core:chan-arch'),
  ] });
  const pick = m => matchRule(rules, m)?.id ?? null;
  // 1. A channel post matches its channel rule, never a DM sender or the fallback.
  assert.equal(pick(msg('c', 'channel:team-core:chan-arch', { channel: 'chat', chatKind: 'team_channel', teamId: 'team-core', channelId: 'chan-arch', from: 'Robin Hale', fromId: 'aad-robin-1' })), 'chan-eng');
  assert.equal(pick(msg('c2', 'channel:team-core:chan-other', { channel: 'chat', chatKind: 'team_channel', from: 'Robin Hale', fromId: 'aad-robin-1' })), null);
  // 2. The chat id beats the sender's Microsoft user id and the fallback.
  assert.equal(pick(msg('d', 'chat:19:vip-thread', { channel: 'chat', chatType: 'oneOnOne', chatId: '19:vip-thread', conversationId: 'chat:19:vip-thread', from: 'Robin Hale', fromId: 'aad-robin-1' })), 'dm-thread');
  assert.equal(pick(msg('g', 'chat:19:squad-group', { channel: 'chat', chatType: 'group', chatId: '19:squad-group', from: 'Robin Hale', fromId: 'aad-robin-1' })), 'group-thread');
  // 3. The sender's Microsoft user id (any case) beats the fallback; display name alone never matches; in a group it does not apply.
  assert.equal(pick(msg('n', 'chat:19:other', { channel: 'chat', chatType: 'oneOnOne', from: 'Robin (Renamed)', fromId: 'AAD-ROBIN-1' })), 'dm-sender-id');
  assert.equal(pick(msg('n-same-name', 'chat:19:stranger', { channel: 'chat', chatType: 'oneOnOne', from: 'robin HALE', fromId: 'aad-someone-else' })), 'fallback-dm');
  assert.equal(pick(msg('ng', 'chat:19:crowd', { channel: 'chat', chatType: 'group', from: 'Robin Hale', fromId: 'aad-robin-1' })), null);
  // 3–4. The sender's address beats the domain; "Name <address>" is read.
  assert.equal(pick(msg('m1', 'mail:inbox', { channel: 'mail', from: 'Chief', fromAddress: 'CTO@partner.example' })), 'mail-sender');
  assert.equal(pick(msg('m2', 'mail:inbox', { channel: 'mail', from: '"Dana Sterling" <dana@partner.example>' })), 'mail-domain');
  assert.equal(pick(msg('m3', 'mail:inbox', { channel: 'mail', from: 'Ann', fromAddress: 'ann@elsewhere.example' })), null);
  // 5. Any other 1:1 chat falls back.
  assert.equal(pick(msg('f', 'chat:19:someone', { channel: 'chat', chatType: 'oneOnOne', from: 'Quinn Ashby' })), 'fallback-dm');
  assert.equal(pick(msg('f2', 'chat:19:someone', { channel: 'chat', from: 'Quinn Ashby' })), 'fallback-dm', 'a chat of unknown type counts as a DM');
  assert.equal(pick(msg('u', 'chat:19:someone', { channel: 'chat', chatType: 'unknownFutureValue', from: 'Quinn Ashby' })), null, 'an explicit unknown chat type fails closed');
});

test('a mail rule matches the address, never a display name anyone can type', () => {
  const rules = commRules({ records: [
    rule('by-address', 'mail', 'priya.shah@example.test'),
    rule('by-name', 'mail', 'Priya Shah'),
  ] });
  const mail = (from, fromAddress) => msg('m', 'mail:inbox', { channel: 'mail', from, fromAddress });
  assert.equal(matchRule(rules, mail('Priya Shah', 'priya@outsider.example')), null, 'an outsider using her name');
  assert.equal(matchRule(rules, mail('Priya Shah', 'Priya.Shah@example.test'))?.id, 'by-address');
});

test('commRules reads and matchRule picks as native does (twin-rule-cases.json)', () => {
  const { rules, messages, records } = contract('twin-rule-cases');
  const parsed = commRules({ records: rules });
  assert.ok(!ids(parsed).includes('unreadable-mode'), 'a rule native skips is skipped');
  for (const c of messages) assert.equal(matchRule(parsed, c.message)?.id ?? null, c.expected, c.message.id);
  for (const c of records) assert.equal(commRules({ records: [c.record] }).length, c.readable ? 1 : 0, c.record.id);
});

test('rule precedence: an enabled Off rule wins its tier, disabled rules are skipped, the newest rule of a tier wins', () => {
  const rules = commRules({ records: [
    rule('fallback-dm', 'fallback_dm', '*', { mode: 'draft' }, 10),
    rule('disabled-vip', 'dm', 'vip@acme.example', { enabled: false }, 20),
    rule('muted-peer', 'dm', 'muted@acme.example', { mode: 'off' }, 30),
    rule('older-domain', 'mail', '@acme.example', {}, 40),
    rule('newer-domain', 'mail', '@ACME.example', { mode: 'draft' }, 50),
  ] });
  const dm = from => msg('x', 'chat:19:x', { channel: 'chat', chatKind: 'oneOnOne', senderEmail: from, from: 'Peer' });
  assert.equal(matchRule(rules, dm('vip@acme.example'))?.id, 'fallback-dm');
  const muted = matchRule(rules, dm('muted@acme.example'));
  assert.equal(muted?.id, 'muted-peer');
  assert.equal(muted.mode, 'off');
  assert.equal(matchRule(rules, msg('m', 'mail:inbox', { channel: 'mail', fromAddress: 'ops@acme.example' }))?.id, 'newer-domain');
});

// ---------------------------------------------------------------- reports

test('report runs: structured reports only, from the snapshot and loaded pages, newest first', () => {
  const s = snapshot('automation-report-runs');
  const [daily, weekly] = contract('automation-report-runs');
  const summaryRun = contract('automation-snapshot-runs')[0];
  s.records.push(summaryRun);
  assert.equal(isReportRun(daily), true);
  assert.equal(isReportRun(summaryRun), false, 'a summary without sections is not a report');
  assert.equal(isReportRun({ kind: 'automation_run', data: { status: 'failed' } }), false);
  assert.deepEqual(reportRuns(s).map(r => r.id), ['run-report-weekly', 'run-report-daily']);
  // A page from the Run log adds older reports once each.
  const older = { ...clone(daily), id: 'run-report-old', data: { ...clone(daily.data), startedAt: daily.data.startedAt - 86400 } };
  assert.deepEqual(reportRuns(s, [older, clone(weekly)]).map(r => r.id), ['run-report-weekly', 'run-report-daily', 'run-report-old']);
  assert.deepEqual(reportRuns(buildSnapshot(NOW, { photo: false })), []);
  // The selected one, else the newest; none without reports.
  const runs = reportRuns(s);
  assert.equal(selectedReport(runs, 'run-report-daily').id, 'run-report-daily');
  assert.equal(selectedReport(runs, 'gone').id, 'run-report-weekly');
  assert.equal(selectedReport([], null), null);
  assert.deepEqual(reportCategory(daily), ['Daily plan', 'info']);
  assert.deepEqual(reportCategory(weekly), ['Weekly wins', 'success']);
  assert.deepEqual(reportCategory({ data: { category: 'meeting' } }), ['Pre-meeting', 'purple']);
  assert.deepEqual(reportCategory({ data: {} }), ['Report', 'neutral']);
});

test('latest pinned reports: the newest report of each workflow delivered to Today', () => {
  const s = snapshot('automation-report-runs');
  const [daily] = contract('automation-report-runs');
  // An older daily report on Today, and a newer one kept off Today.
  s.records.push({ ...clone(daily), id: 'run-daily-older', data: { ...clone(daily.data), startedAt: daily.data.startedAt - 86400 } });
  s.records.push({ ...clone(daily), id: 'run-daily-off', data: { ...clone(daily.data), startedAt: daily.data.startedAt + 60, delivered: ['report'] } });
  assert.deepEqual(latestPinnedReports(s, 5).map(r => r.id), ['run-report-weekly', 'run-report-daily']);
  assert.deepEqual(latestPinnedReports(s, 1).map(r => r.id), ['run-report-weekly']);
  assert.deepEqual(latestPinnedReports(buildSnapshot(NOW, { photo: false }), 2), []);
});

test('report tasks: suggested tasks, which are already in Tasks, and whether the run created them', () => {
  const s = snapshot('automation-report-runs');
  const daily = s.records.find(r => r.id === 'run-report-daily');
  let t = reportTasks(s, daily);
  assert.deepEqual(t.tasks.map(x => [x.title, x.due, x.inTasks]), [
    ['Send Q4 roadmap section 3 comments to Priya', '2026-11-20', false],
    ['Verify EU tenant rollout checklist', '2026-11-19', false],
  ]);
  assert.equal(t.pending, 2);
  assert.equal(t.created, false);
  // A task with the same words (any case) is in Tasks already.
  s.records.push({ id: 'task-x', kind: 'commitment', source: 'local', connectionId: null, workspaceId: 'personal', revision: 'r', updatedAt: 1, data: { text: '  verify EU tenant rollout CHECKLIST ', done: false } });
  t = reportTasks(s, daily);
  assert.deepEqual(t.tasks.map(x => x.inTasks), [false, true]);
  assert.equal(t.pending, 1);
  // A run that created its tasks says so.
  t = reportTasks(s, { ...daily, data: { ...daily.data, delivered: [...daily.data.delivered, 'tasks_created'], createdTaskIds: ['t1', 't2'] } });
  assert.equal(t.created, true);
  assert.deepEqual(reportTasks(s, { data: { output: {} } }), { tasks: [], pending: 0, created: false });
});

test('linked events: Twin activity opens the inspector, a message the Inbox, an unknown one nothing', () => {
  const s = snapshot('automation-report-runs');
  const daily = s.records.find(r => r.id === 'run-report-daily');
  assert.deepEqual(reportLinkedEvents(s, daily), [
    { eventId: 'm-reply-1', label: 'Priya Natarajan · Review: Q4 workspace roadmap', kind: 'message', action: 'open-message' },
    { eventId: 'act-jordan-1', label: 'Jordan Lee · Reply Twin auto-replied', kind: 'twin_activity', action: 'inspect-event' },
  ]);
  // The message is no longer in Connect: shown, not openable.
  s.records = s.records.filter(r => r.id !== 'm-reply-1');
  assert.equal(reportLinkedEvents(s, daily)[0].action, null);
  // An approval or a run named only by the snapshot still opens the inspector.
  s.records.push(...contract('twin-approvals'));
  const run = { ...daily, data: { ...daily.data, sources: [], output: { ...daily.data.output, linkedEvents: [{ eventId: 'ap-release-chan', label: 'Release' }, { eventId: 'nowhere', label: 'Gone' }] } } };
  assert.deepEqual(reportLinkedEvents(s, run).map(x => [x.kind, x.action]), [['twin_approval', 'inspect-event'], [null, null]]);
});

// ---------------------------------------------------------------- Thread Inspector

test('inspector view: new {source,title} citations and old {path,excerpt} ones both survive', () => {
  const ans = { ...contract('twin-inspect'), kbExcerpts: [{ source: 'Q3 budget', title: 'Budget thread' }, { path: 'a.md', excerpt: 'old passage' }, { title: 'no source' }, { path: '' }] };
  const vm = inspectorView(ans, { eventId: 'act-jordan-1', zone: 'UTC' });
  assert.deepEqual(vm.kbExcerpts, [{ source: 'Q3 budget', title: 'Budget thread' }, { path: 'a.md', excerpt: 'old passage' }]);
  const html = renderThreadInspector(vm);
  assert.match(html, /Q3 budget — Budget thread/);
  assert.match(html, /“old passage”/);
});

test('inspector view: the contract answer as the drawer shows it', () => {
  const vm = inspectorView(contract('twin-inspect'), { eventId: 'act-jordan-1', zone: 'UTC' });
  assert.equal(vm.eventId, 'act-jordan-1');
  assert.equal(vm.kind, 'twin_activity');
  assert.equal(vm.outcome, 'auto_sent');
  assert.equal(vm.target, 'Jordan Lee');
  assert.equal(vm.subtitle, 'Teams chat · close-teammates');
  assert.equal(vm.channel, 'chat');
  assert.deepEqual(vm.outcomeBadge, ['Auto-replied', 'success']);
  assert.match(vm.at, /\d{2}:\d{2}/);
  assert.equal(vm.playbook, 'close-teammates');
  assert.equal(vm.confidence, '94%');
  // The threshold the gate used (the rule's or its playbook's, whichever was higher).
  assert.equal(vm.threshold, '88%');
  assert.equal(vm.why, 'Verified 24h soak status from local project FAQs.');
  assert.deepEqual(vm.riskFlags, []);
  assert.deepEqual(vm.kbExcerpts, [
    { path: 'playbooks/close-teammates.md', excerpt: 'Put the direct answer or link in the first line without corporate filler.' },
    { path: 'context/projects-and-faqs.md', excerpt: 'EU sync rollout requires 24h staging soak with zero delta resets.' },
  ]);
  assert.deepEqual(vm.thread.map(m => m.role), ['context', 'mine', 'trigger', 'twin', 'twin', 'after']);
  assert.deepEqual(vm.thread.map(m => m.who), ['Jordan Lee', 'You', 'Jordan Lee', 'Reply Twin', 'Reply Twin', 'Jordan Lee']);
  assert.equal(vm.thread[2].text, 'Did the 24h staging soak pass with zero delta resets?');
  assert.ok(vm.thread.every(m => /\d{2}:\d{2}/.test(m.at)));
  assert.equal(vm.inboxMessageId, 'msg-trig-1');
  assert.equal(vm.ruleId, 'rule-dm-jordan');
  assert.equal(vm.canFollowUp, true);
  assert.equal(vm.seenAt, 1794998500, 'the newest message the person saw, for the pre-send check');
  // Without an id asked for, the event's own.
  assert.equal(inspectorView(contract('twin-inspect')).eventId, 'act-jordan-1');
});

test('inspector view: each outcome labels its lines', () => {
  const base = contract('twin-inspect');
  const answer = (outcome, extra = {}) => ({ ...clone(base), ...extra, event: { ...clone(base.event), outcome, ...(extra.event || {}) } });
  // A prevented collision, in native's order: the cancelled Twin lines (at their createdAt) come
  // before the later messages, though your reply that stopped the Twin was earlier. It reads in
  // time order: your reply (by your name), then the cancelled line.
  const collision = inspectorView(answer('aborted_user_replied', {
    outcomeBadge: 'Collision prevented',
    thread: [
      { at: 1794998200, id: 't', role: 'trigger', text: 'Ping?', who: 'Jordan Lee' },
      { at: 1794998250, id: 'a', role: 'aborted', text: 'on it', who: 'Reply Twin (Cancelled)' },
      { at: 1794998230, id: 'y', role: 'after', text: 'Done already', who: 'Taylor Morgan' },
    ],
  }), { zone: 'UTC', me: ['Taylor Morgan'] });
  assert.deepEqual(collision.outcomeBadge, ['Collision prevented', 'info']);
  assert.deepEqual(collision.thread.map(m => m.role), ['trigger', 'mine', 'aborted']);
  assert.deepEqual(collision.thread.map(m => m.text), ['Ping?', 'Done already', 'on it']);
  // Held for approval (an approval record): the draft is held for you.
  const held = inspectorView({ ...answer('held_for_approval', { outcomeBadge: 'Held for approval', riskFlags: ['budget_or_spend', 'missing_fact'] }), kind: 'twin_approval', thread: [{ at: 1, id: 'h', role: 'held', text: 'Draft', who: 'Reply Twin (Held)' }] }, { zone: 'UTC' });
  assert.deepEqual(held.outcomeBadge, ['Held for approval', 'warning']);
  assert.equal(held.outcome, 'held_for_approval');
  assert.deepEqual(held.riskFlags, ['Budget or spend', 'Missing fact']);
  assert.deepEqual(held.thread.map(m => m.role), ['held']);
  // Dismissed: the cancelled lines say so.
  const dismissed = inspectorView(answer('dismissed', { outcomeBadge: 'Dismissed', thread: [{ at: 1, id: 'd', role: 'aborted', text: 'Draft', who: 'Reply Twin (Cancelled)' }] }));
  assert.deepEqual(dismissed.outcomeBadge, ['Dismissed', 'neutral']);
  assert.deepEqual(dismissed.thread[0].tag, ['Dismissed draft', 'neutral']);
  // Your follow-up from the inspector is your line, not the Twin's.
  const followup = inspectorView(answer('manual_followup', { outcomeBadge: 'Follow-up sent', thread: [{ at: 1, id: 'f', role: 'twin', text: 'One more thing', who: 'You (Follow-up)' }] }));
  assert.deepEqual(followup.thread.map(m => m.role), ['mine']);
  assert.deepEqual(inspectorView(answer('dispatch_failed', { outcomeBadge: 'Dispatch failed' })).outcomeBadge, ['Dispatch failed', 'error']);
  // No confidence, no playbook: nothing to show.
  const bare = inspectorView({ ...answer('auto_sent'), confidence: null, confidenceThreshold: null, playbook: null });
  assert.equal(bare.confidence, '');
  assert.equal(bare.threshold, '');
  assert.equal(bare.playbook, '');
});

test('inspector view: an automation run', () => {
  const run = contract('automation-report-runs')[0];
  const vm = inspectorView({
    event: run.data, kind: 'automation_run', target: run.data.automationName, subtitle: 'Automation · manual', outcomeBadge: 'ok',
    at: run.data.startedAt, playbook: null, confidence: null, why: run.data.output.title, riskFlags: [],
    thread: [{ at: run.data.startedAt, id: 'run-report-daily:summary:0', role: 'twin', text: run.data.output.summaryMarkdown, who: run.data.automationName }],
    kbExcerpts: [{ path: 'Q3 budget', excerpt: 'message' }, { path: 'Jordan Lee', excerpt: 'twin_activity' }], rule: null, inboxMessageId: null,
  }, { eventId: 'run-report-daily', zone: 'UTC' });
  assert.equal(vm.eventId, 'run-report-daily');
  assert.equal(vm.kind, 'automation_run');
  assert.equal(vm.automationId, 'auto-daily-plan');
  assert.deepEqual(vm.outcomeBadge, ['Done', 'success']);
  assert.deepEqual(vm.thread[0].tag, ['Workflow output', 'info']);
  assert.deepEqual(vm.kbExcerpts, [{ path: 'Q3 budget', excerpt: '' }, { path: 'Jordan Lee', excerpt: '' }], 'a source names what was read, not an excerpt');
  assert.equal(vm.canFollowUp, false, 'no thread to answer');
  assert.deepEqual(vm.outputItems[0], { text: 'Confirm EU rollout checklist before Architecture review', source: { title: 'Q3 budget', kind: 'message', channel: 'mail' } });
  assert.equal(vm.outputItems.length, 2);
  assert.equal(vm.subtitle, 'Workflow · Run now', 'the trigger in words, not native\'s code');
  const catchUp = inspectorView({ event: { ...run.data, trigger: { kind: 'catch_up', scheduledAt: Date.UTC(2026, 11, 4, 9) / 1000 } }, kind: 'automation_run', subtitle: 'Automation · catch_up' }, { zone: 'UTC' });
  assert.match(catchUp.subtitle, /^Workflow · Catch-up for 0?9:00/);
  const onMail = inspectorView({ event: { ...run.data, trigger: { kind: 'event', event: 'mail_from' } }, kind: 'automation_run' }, { zone: 'UTC' });
  assert.equal(onMail.subtitle, 'Workflow · Mail');
  assert.equal(vm.ruleId, null);
  // A run a message started names that message (native: the trigger's sourceId): you can follow up.
  const triggered = inspectorView({ event: run.data, kind: 'automation_run', inboxMessageId: 'msg-trig-1' }, { eventId: 'run-report-daily' });
  assert.equal(triggered.inboxMessageId, 'msg-trig-1');
  assert.equal(triggered.canFollowUp, true);
});

test('inspector view: the thread reads in time order; equal times keep their order, a line with no time its place', () => {
  const vm = inspectorView({ kind: 'twin_activity', event: { outcome: 'auto_sent' }, at: 1794998300, thread: [
    { at: 1794998300, id: 'b', role: 'twin', text: 'second', who: 'Reply Twin' },
    { id: 'x', role: 'context', text: 'undated', who: 'Jordan Lee' },
    { at: 1794998100, id: 'a', role: 'trigger', text: 'first', who: 'Jordan Lee' },
    { at: 1794998300, id: 'c', role: 'after', text: 'third', who: 'Jordan Lee' },
  ] }, { zone: 'UTC' });
  assert.deepEqual(vm.thread.map(m => m.text), ['first', 'undated', 'second', 'third']);
  assert.equal(vm.thread[1].at, '', 'no time shown for an undated line');
});

test('inspector view: a missing or partial answer does not throw', () => {
  for (const answer of [null, undefined, {}, { event: null, thread: null, kbExcerpts: [{ path: '' }, null], riskFlags: null }]) {
    const vm = inspectorView(answer);
    assert.equal(vm.target, 'Conversation');
    assert.deepEqual(vm.thread, []);
    assert.deepEqual(vm.kbExcerpts, []);
    assert.equal(vm.canFollowUp, false);
  }
  // An unknown role reads as context.
  assert.equal(inspectorView({ thread: [{ role: 'weird', who: 'X', text: 'y', at: 1 }] }).thread[0].role, 'context');
});

test('my names: the account and the Twin aliases, for lines you sent', () => {
  const s = snapshot('twin-comm-rules');
  assert.deepEqual(myNames(s), ['Taylor Morgan', 'taylor.morgan@example.test', 'Taylor', 'Taylor Reed']);
  assert.deepEqual(myNames({ records: [], connection: null }), []);
});

/** A `twin_activity` record `ago` seconds before `nowSec`, as native stores it. */
const act = (id, outcome, ago, nowSec, extra = {}) => ({
  id, kind: 'twin_activity', source: 'local', connectionId: null, workspaceId: 'personal', revision: `r-${id}`, updatedAt: nowSec - ago,
  data: { id, outcome, createdAt: nowSec - ago, ...extra },
});

test('catch-up on Today: since the last Catch-up refresh, else the last 24 h', () => {
  const nowSec = 1795000000;
  const s = snapshot();
  assert.deepEqual(catchupSince(s, nowSec), { since: nowSec - 86_400, seen: false });
  // A refreshed digest (native marks the catch-up seen then) keeps when it was made; the newest counts.
  const digest = (period, generatedAt) => ({ id: `digest:${period}`, kind: 'twin_digest', source: 'local', connectionId: null, workspaceId: 'personal', revision: `r-${period}`, updatedAt: generatedAt, data: { period, generatedAt, sinceAt: generatedAt - 86_400 } });
  s.records.push(digest('24h', nowSec - 7200), digest('7d', nowSec - 600));
  assert.deepEqual(catchupSince(s, nowSec), { since: nowSec - 600, seen: true });
  // A time ahead of now (a clock change) is not a refresh.
  s.records = s.records.filter(r => r.kind !== 'twin_digest').concat(digest('24h', nowSec + 60));
  assert.deepEqual(catchupSince(s, nowSec), { since: nowSec - 86_400, seen: false });
});

test('catch-up on Today counts what the Twin did as native’s digest does', () => {
  const nowSec = 1795000000;
  const s = snapshot('twin-approvals');
  for (const r of s.records.filter(r => r.kind === 'twin_approval')) r.data.createdAt = nowSec - 300;
  s.records.push(
    act('a1', 'auto_sent', 600, nowSec),
    act('a2', 'auto_sent_halted', 900, nowSec),
    act('a3', 'draft_saved', 1200, nowSec),
    act('a4', 'downgraded_to_draft', 1500, nowSec),
    act('a5', 'aborted_user_replied', 1800, nowSec),
    act('a6', 'requeued_new_context', 2100, nowSec),
    act('a7', 'held_for_approval', 2400, nowSec),
    act('a8', 'approved_sent', 2700, nowSec),
    act('old', 'auto_sent', 90_000, nowSec),
  );
  // Sent: auto_sent and the halted burst; prevented: collisions and the halted burst (native's
  // digest stats); held: the approvals still waiting that arrived in the window.
  assert.deepEqual(catchupCounts(s, nowSec - 86_400), { sent: 2, drafted: 2, held: 2, prevented: 3 });
  // Only what came after `since`; a resolved approval no longer counts.
  s.records.find(r => r.kind === 'twin_approval').data.status = 'sent';
  assert.deepEqual(catchupCounts(s, nowSec - 1000), { sent: 2, drafted: 0, held: 1, prevented: 1 });
  assert.deepEqual(catchupCounts(snapshot(), nowSec - 86_400), { sent: 0, drafted: 0, held: 0, prevented: 0 });
  // No createdAt: when the record was written.
  const bare = act('bare', 'auto_sent', 0, nowSec);
  delete bare.data.createdAt;
  bare.updatedAt = nowSec - 60;
  const t = snapshot();
  t.records.push(bare);
  assert.equal(catchupCounts(t, nowSec - 120).sent, 1);
  assert.equal(catchupCounts(t, nowSec - 30).sent, 0);
});

test('the Twin is in use once it has a rule, an approval or an activity', () => {
  assert.equal(twinInUse(snapshot()), false);
  assert.equal(twinInUse(snapshot('twin-comm-rules')), true);
  assert.equal(twinInUse(snapshot('twin-approvals')), true);
  const s = snapshot();
  s.records.push(act('a1', 'draft_saved', 60, 1795000000));
  assert.equal(twinInUse(s), true);
});

test('isChannelPost tells a Teams channel post from a group chat and from mail', () => {
  assert.equal(isChannelPost({ source: 'channel:t1:c1:r1', data: {} }), true);
  assert.equal(isChannelPost({ source: 'x', data: { chatKind: 'team_channel' } }), true);
  assert.equal(isChannelPost({ source: 'group:g1', data: { chatKind: 'group' } }), false);
  assert.equal(isChannelPost({ source: 'mail:m1', data: { channel: 'mail', fromAddress: 'a@example.com' } }), false);
});
