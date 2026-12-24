// The Automations controller (DESIGN 6.6) with its store, dialogs and navigation faked: Run log
// paging and reloads, Run now, duplicate, delete, save error routing and notification clicks.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createAutomationsController, notificationTarget, runSignature, RUNS_PAGE, HUB_ACTIONS, newAutomationsState } from '../workspace/automations-controller.js';
import { newAutomationDraft, draftFromAutomation, editorDraft, namedChats, toAutomation, WORKFLOW_TEMPLATES } from '../workspace/view-automations.js';
import { buildSnapshot, aiStatus, withAutomations, automationContract, withTwin, twinContract } from './fixtures/workspace-fixture.mjs';
import { REBASE_SAFE } from '../workspace/store.js';

const NOW = Date.now();
const snapshotOf = () => withAutomations(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
const { runsPage } = automationContract();
const [run3, run2] = runsPage.first.runs;
const [run1] = runsPage.next.runs;

/** A controller over fakes. `pages` answer `store.query` in order (an Error is thrown).
 *  `shown.tabs` are the page's section tabs in view (the Run log at first). */
function harness({ snapshot = snapshotOf(), ai = { status: 'ready', ...aiStatus('both') }, pages = [], ensure = async () => 'claude', onMutate } = {}) {
  const calls = { mutate: [], query: [], render: 0, route: [], toasts: [], confirms: [], copied: [], later: [] };
  const shown = { tabs: ['auto-runs'] };
  const state = { route: 'automations', ai, automations: { tab: 'runs', highlight: null, runs: { items: null, next: null, error: '', filter: '', expanded: [], loadingMore: false } } };
  const store = {
    query: async (op, data) => {
      calls.query.push([op, data]);
      const next = pages.shift();
      if (next instanceof Error) throw next;
      return typeof next === 'function' ? next(data) : next;
    },
  };
  const ctl = createAutomationsController({
    state, store, snap: () => snapshot,
    mutate: async (op, data) => {
      calls.mutate.push([op, data]);
      return onMutate ? onMutate(op, data) : { record: { id: data.id || 'auto-new' }, todayCard: false };
    },
    route: async (name, tab) => {
      calls.route.push([name, tab]);
      state.route = name;
      if (tab) state.automations.tab = tab;
    },
    render: async () => { calls.render++; },
    openModal: () => { throw new Error('no dialogs here'); },
    confirmModal: options => { calls.confirms.push(options); },
    toast: (message, tone) => calls.toasts.push([message, tone]),
    ensureClaudeChoice: ensure,
    writeText: async text => { calls.copied.push(text); },
    later: (fn, ms) => calls.later.push([fn, ms]),
    dock: { visible: () => shown.tabs },
  });
  return { ctl, state, calls, snapshot, shown };
}
const control = (dataset = {}, extra = {}) => ({ dataset, closest: () => null, ...extra });

test('the Run log reads pages, the next page, a filter and says when it cannot', async () => {
  const { ctl, state, calls } = harness({ pages: [
    { runs: [run3, run2], next: '1795000400:run-2' },
    { runs: [run1], next: null },
    { runs: [run2, run1], next: null },
    new Error('Workspace storage could not complete the operation.'),
  ] });
  await ctl.loadRuns();
  assert.deepEqual(calls.query[0], ['automation_runs', { automationId: null, limit: RUNS_PAGE }]);
  assert.deepEqual(state.automations.runs.items.map(r => r.id), ['run-3', 'run-2']);
  assert.equal(state.automations.runs.next, '1795000400:run-2');
  // Load older runs: the page after the last one shown, appended.
  await ctl.handle('automation-runs-more', control());
  assert.deepEqual(calls.query[1], ['automation_runs', { automationId: null, limit: RUNS_PAGE, before: '1795000400:run-2' }]);
  assert.deepEqual(state.automations.runs.items.map(r => r.id), ['run-3', 'run-2', 'run-1']);
  assert.equal(state.automations.runs.next, null);
  await ctl.handle('automation-runs-more', control());
  assert.equal(calls.query.length, 2, 'no older page to read');
  // A filter starts again with that automation's runs.
  await ctl.handle('automation-runs-filter', control({}, { value: 'auto-brief' }));
  assert.deepEqual(calls.query[2], ['automation_runs', { automationId: 'auto-brief', limit: RUNS_PAGE }]);
  assert.deepEqual(state.automations.runs.items.map(r => r.id), ['run-2', 'run-1']);
  // A failure is a sentence in the tab, not a thrown error.
  await ctl.handle('automation-runs-refresh', control());
  assert.equal(state.automations.runs.error, 'Workspace storage could not complete the operation.');
  assert.ok(calls.render > 0);
});

test('a later Run log load wins over an earlier one still on its way', async () => {
  const answers = [];
  const { ctl, state } = harness({ pages: [() => new Promise(resolve => answers.push(resolve)), () => new Promise(resolve => answers.push(resolve))] });
  const first = ctl.loadRuns();
  const second = ctl.loadRuns();
  await new Promise(resolve => setTimeout(resolve, 0));
  answers[1]({ runs: [run1], next: null });
  answers[0]({ runs: [run3, run2], next: 'x' });
  await Promise.all([first, second]);
  assert.deepEqual(state.automations.runs.items.map(r => r.id), ['run-1']);
});

test('a new snapshot reloads the Run log only when its runs changed', async () => {
  const { ctl, calls, snapshot, shown } = harness({ pages: [{ runs: [run3], next: null }, { runs: [run3, run2], next: null }] });
  await ctl.loadRuns();
  assert.equal(ctl.snapshotChanged(snapshot), undefined, 'same runs, no reload');
  const changed = { ...snapshot, jobs: [...snapshot.jobs, { id: 'job-1', kind: 'automation_run', state: 'running', payload: { automationId: 'auto-brief' } }] };
  assert.notEqual(runSignature(changed), runSignature(snapshot));
  await ctl.snapshotChanged(changed);
  assert.equal(calls.query.length, 2);
  assert.equal(ctl.snapshotChanged(changed), undefined, 'the reload took the new signature');
  shown.tabs = ['auto-list'];
  assert.equal(ctl.snapshotChanged({ ...changed, jobs: [] }), undefined, 'the Run log is out of view');
});

test('Run now asks which Claude first when nothing would choose one', async () => {
  const unchosen = { status: 'ready', ...aiStatus('both', { defaultProfile: null }) };
  unchosen.settings.routes = {};
  // Ann's automation has no profile of its own.
  const cancelled = harness({ ai: unchosen, ensure: async () => null });
  assert.equal(await cancelled.ctl.handle('automation-run', control({ id: 'auto-reply' })), false);
  assert.equal(cancelled.calls.mutate.length, 0, 'closing the chooser runs nothing');
  const chosen = harness({ ai: unchosen, ensure: async () => 'claude' });
  await chosen.ctl.handle('automation-run', control({ id: 'auto-reply' }));
  assert.deepEqual(chosen.calls.mutate, [['automation_run_now', { id: 'auto-reply' }]]);
  assert.match(chosen.calls.toasts[0][0], /“Draft replies to Ann” is running\. Its result appears in the Audit Log and on Today\./);
  // With a default Claude nothing is asked.
  let asked = false;
  const ready = harness({ ensure: async () => { asked = true; return null; } });
  await ready.ctl.handle('automation-run', control({ id: 'auto-reply' }));
  assert.equal(asked, false);
  assert.equal(ready.calls.mutate.length, 1);
  // A briefing asks only when it will call Claude: a Group chats section while signed in.
  const briefing = (sections, connected) => {
    const snapshot = snapshotOf();
    snapshot.records.push({ id: 'auto-brief-m', kind: 'automation', data: { id: 'auto-brief-m', name: 'Morning briefing', enabled: true, prompt: 'Summarize the chats.', deliver: { report: true }, briefing: { sections } } });
    if (!connected) snapshot.connection = null;
    return snapshot;
  };
  const due = [{ id: 'due', title: 'Tasks due', source: { read: 'tasksDue' } }];
  const chats = [...due, { id: 'chats', title: 'Group chats', source: { read: 'chats' } }];
  for (const [sections, connected, asks] of [[chats, false, false], [due, true, false], [chats, true, true]]) {
    let briefAsked = false;
    const h = harness({ snapshot: briefing(sections, connected), ai: unchosen, ensure: async () => { briefAsked = true; return 'claude'; } });
    await h.ctl.handle('automation-run', control({ id: 'auto-brief-m' }));
    assert.equal(briefAsked, asks, `chats ${sections.length > 1}, signed in ${connected}`);
    assert.deepEqual(h.calls.mutate, [['automation_run_now', { id: 'auto-brief-m' }]]);
  }
  // A failed run's "Choose Claude" asks, then runs again.
  const choose = harness({ ai: unchosen, ensure: async () => 'claude' });
  await choose.ctl.handle('automation-choose', control({ id: 'auto-reply' }));
  assert.deepEqual(choose.calls.mutate, [['automation_run_now', { id: 'auto-reply' }]]);
});

test('Duplicate saves a copy that stays off', async () => {
  const { ctl, calls } = harness();
  await ctl.handle('automation-duplicate', control({ id: 'auto-brief' }));
  const [[op, copy]] = calls.mutate;
  assert.equal(op, 'automation_save');
  assert.equal(copy.id, '');
  assert.equal(copy.name, 'Copy of Morning brief');
  assert.equal(copy.enabled, false);
  assert.deepEqual(copy.trigger, { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '08:45' });
  assert.match(calls.toasts[0][0], /stays off until you turn it on/);
});

test('Delete asks first, then deletes the automation and its runs from the log', async () => {
  const { ctl, state, calls } = harness();
  state.automations.runs.items = [run3, run2, run1];
  await ctl.handle('automation-delete', control({ id: 'auto-brief' }));
  assert.equal(calls.mutate.length, 0, 'nothing is deleted before the answer');
  const [ask] = calls.confirms;
  assert.equal(ask.title, 'Delete “Morning brief”?');
  assert.equal(ask.variant, 'danger');
  assert.equal(ask.initialFocus, 'cancel');
  assert.equal(ask.guard, true);
  await ask.onConfirm();
  assert.deepEqual(calls.mutate, [['automation_delete', { id: 'auto-brief' }]]);
  assert.deepEqual(state.automations.runs.items.map(r => r.id), ['run-3']);
});

test('saving routes a sentence to the field it is about, when that field is shown', async () => {
  const sentence = { code: 'validation', field: 'senders', message: 'Add at least one sender or domain for this trigger.' };
  const fails = err => harness({ onMutate: () => { throw err; } });
  const event = draftFromAutomation(automationContract().automation.event.data);
  // The pre-check finds it first: nothing is sent.
  const checked = fails(sentence);
  assert.deepEqual((await checked.ctl.save({ ...event, senders: '' })).problems, [{ field: 'senders', message: sentence.message, source: 'editor' }]);
  assert.equal(checked.calls.mutate.length, 0);
  // The core's refusal, as sent, at the field that shows it.
  assert.deepEqual(await fails(sentence).ctl.save(event), { error: { field: 'senders', target: 'auto-senders', message: sentence.message, source: 'core' } });
  // The same sentence about a field the schedule doesn't show has no field: the footer lists it.
  const schedule = { ...newAutomationDraft(), name: 'Daily', prompt: 'Summarize.' };
  assert.deepEqual(await fails(sentence).ctl.save(schedule), { error: { field: 'senders', message: sentence.message, source: 'core' } });
  const stale = { code: 'stale_view', message: 'Your inbox or calendar updated while this was open.' };
  await assert.rejects(fails(stale).ctl.save(event), err => err === stale);
  // A cap that isn't a number never reaches native.
  const capped = harness();
  assert.deepEqual((await capped.ctl.save({ ...event, profile: 'codemie:prod', cap: 'a lot' })).problems.map(p => p.message), ['Enter the cost cap in US dollars, for example 0.50.']);
  assert.equal(capped.calls.mutate.length, 0);
  // Saved: the record and whether native put the card on Today.
  const saved = harness({ onMutate: (_op, data) => ({ record: { id: 'auto-7', data }, todayCard: true }) });
  const result = await saved.ctl.save(schedule);
  assert.equal(result.record.id, 'auto-7');
  assert.equal(result.todayCard, true);
});

test('a notification about a run opens that run in the Run log', async () => {
  assert.deepEqual(notificationTarget({ runId: 'run-2', automationId: 'auto-brief', workspaceId: 'personal' }), { tab: 'runs', filter: 'auto-brief', expanded: ['run-2'] });
  assert.equal(notificationTarget({ itemId: 'm-1' }), null);
  assert.equal(notificationTarget(null), null);
  const { ctl, state, calls } = harness();
  state.route = 'today';
  await ctl.openRun('run-2', 'auto-brief');
  assert.deepEqual(calls.route, [['automations', 'runs']]);
  assert.equal(state.automations.runs.filter, 'auto-brief');
  assert.deepEqual(state.automations.runs.expanded, ['run-2']);
  assert.equal(state.automations.runs.items, null, 'read again for that automation');
});

test('a notification about a held reply opens that approval in Approvals & Catch-up', async () => {
  assert.deepEqual(notificationTarget({ approvalId: 'ap-1', workspaceId: 'personal', runId: null }), { tab: 'catchup', approvalId: 'ap-1' });
  const { ctl, state, calls } = hubHarness();
  state.route = 'today';
  await ctl.openApproval('ap-1');
  assert.deepEqual(calls.route, [['automations', 'catchup']]);
  assert.deepEqual(calls.focus.at(-1), ['[data-keep="approval:ap-1:0"]', '[data-approval="ap-1"] [data-action="approve-send"]']);
});

test('run links open through native by index, and Copy takes the output as text', async () => {
  const { ctl, state, calls } = harness({ pages: [{ opened: true }] });
  state.automations.runs.items = [run1];
  await ctl.handle('run-link', control({ id: 'run-1', link: '0' }));
  assert.deepEqual(calls.query, [['open_source', { kind: 'automation_run', id: 'run-1', link: 0 }]]);
  await ctl.handle('run-copy', control({ id: 'run-1' }));
  assert.match(calls.copied[0], /^2 replies owed\n\n### Replies/);
  await ctl.handle('run-toggle', control({ id: 'run-1' }));
  assert.deepEqual(state.automations.runs.expanded, ['run-1']);
  await ctl.handle('run-toggle', control({ id: 'run-1' }));
  assert.deepEqual(state.automations.runs.expanded, []);
});

// ---------------------------------------------------------------- the hub (spec 5.6)

const twinSnap = () => withTwin(snapshotOf(), NOW);
const STALE = 'New messages arrived in this conversation since the draft was held. Inspect the thread before sending.';
const failure = (code, message, field) => Object.assign(new Error(message), { code, ...(field ? { field } : {}) });

/** A controller over fakes for the hub: `answers[op]` answers `store.query` (a function gets the
 *  data; an Error is thrown) and `onMutate(op, data)` answers writes. */
function hubHarness({ snapshot = twinSnap(), answers = {}, onMutate, onRender, visible = ['auto-catchup'], modal = null, request = async () => ({ checks: [] }), ai = { status: 'ready', ...aiStatus('both') }, ensure = async () => 'claude' } = {}) {
  const calls = { mutate: [], query: [], render: 0, route: [], toasts: [], confirms: [], modals: [], focus: [], connect: [], picked: 0, later: [] };
  const state = { route: 'automations', ai, automations: newAutomationsState({ tab: 'catchup' }) };
  const answer = (op, data) => {
    const a = answers[op];
    if (a instanceof Error) throw a;
    return typeof a === 'function' ? a(data) : a;
  };
  const ctl = createAutomationsController({
    state, snap: () => snapshot,
    store: { query: async (op, data) => { calls.query.push([op, data]); return answer(op, data); } },
    mutate: async (op, data) => { calls.mutate.push([op, data]); return onMutate ? onMutate(op, data) : {}; },
    route: async (name, tab) => { calls.route.push([name, tab]); state.route = name; if (tab) state.automations.tab = tab; },
    render: async () => { calls.render++; return onRender?.(); },
    openModal: options => { calls.modals.push(options); return modal || { close: () => {}, querySelector: () => null, classList: { add: () => {} } }; },
    openPanel: options => { calls.modals.push(options); return modal || { close: () => {}, querySelector: () => null, classList: { add: () => {} } }; },
    confirmModal: options => { calls.confirms.push(options); },
    toast: (message, tone) => calls.toasts.push([message, tone]),
    ensureClaudeChoice: ensure, writeText: async () => {},
    later: (fn, ms) => calls.later.push([fn, ms]), dock: { visible: () => visible },
    focus: selectors => calls.focus.push(selectors),
    connect: async caps => { calls.connect.push(caps); },
    pickFolder: async () => { calls.picked++; return '/work/reference'; },
    request,
  });
  return { ctl, state, calls, snapshot };
}

// AC1: every workflow opens on its first step, also a template whose trigger still needs its
// senders (the SLA and draft-reply templates): Match is not selected and From gets no cursor.
test('AC1: an editor whose trigger needs senders still opens on its first step', async () => {
  const focused = [];
  const field = { focus: options => focused.push(options) };
  const modal = { close: () => {}, classList: { add: () => {} }, querySelector: selector => (selector === '#auto-senders' ? field : null) };
  const { ctl, calls } = hubHarness({ modal });
  for (const id of ['draft-replies', 'daily-9am']) {
    await ctl.handle('automation-template', control({ id }));
    assert.equal(ctl.editor().selected, 'when', id);
  }
  assert.equal(calls.modals.length, 2);
  assert.match(calls.modals[0].body, /id="auto-senders"/);
  assert.equal(focused.length, 0, 'From, in a step not shown, gets no cursor');
});

test('opening the editor reads `list_checks` through the injected `request` (not a direct invoke) and offers them to the Checks section', async () => {
  // The native answer as the Rust contract fixture keeps it, `{checks: [...]}` wrapper and all.
  const listed = JSON.parse(readFileSync(new URL('./fixtures/contract/plugins-list-checks.json', import.meta.url), 'utf8'));
  const seen = [];
  const request = async (op, data) => { seen.push([op, data]); return listed; };
  const { ctl, calls, snapshot } = hubHarness({ request });
  const rec = snapshot.records.find(r => r.kind === 'automation' && r.id === 'auto-brief');
  // One check chosen, so the Check step is in use and lists every offered check.
  Object.assign(rec.data, { outcomes: [{ id: 'approve', name: 'Approve', when: 'x', replyInstruction: 'y', sendMode: 'ask_approval' }], checks: [{ plugin: listed.checks[0].plugin, id: listed.checks[0].id }] });
  await ctl.handle('automation-edit', control({ id: 'auto-brief' }));
  assert.deepEqual(seen, [['list_checks', undefined]]);
  assert.ok(listed.checks.length > 0);
  for (const c of listed.checks) {
    assert.match(calls.modals[0].body, new RegExp(c.label));
    assert.match(calls.modals[0].body, new RegExp(c.input.description));
  }
  assert.doesNotMatch(calls.modals[0].body, /No approved plugin offers a check yet\./);
  // Nothing about this read-only lookup goes through `mutate` (the store's fenced write).
  assert.deepEqual(calls.mutate, []);
});

test('the hub’s actions all route to this controller', () => {
  for (const action of ['inspect-event', 'close-inspector', 'send-inspector-followup', 'approve-send', 'dismiss-approval', 'downgrade-rule', 'select-report', 'open-report', 'promote-report-tasks', 'rule-field', 'open-new-rule', 'open-learn-style', 'save-playbook', 'save-standalone']) {
    assert.ok(HUB_ACTIONS.has(action), action);
  }
  // Old hash names: the list and the templates are Workflows now.
  assert.equal(newAutomationsState().tab, 'catchup');
});

test('Approve & send sends the edited lines; a stale thread opens the inspector and Send anyway forces it', async () => {
  const { inspect } = twinContract();
  let refuse = true;
  const { ctl, state, calls } = hubHarness({
    answers: { twin_event_inspect: inspect },
    onMutate: (op, data) => {
      if (op === 'twin_approval_resolve' && !data.forceAfterReview && refuse) throw failure('conflict', STALE);
      return { resolved: true, outcome: 'approved_sent', approvalId: data.approvalId, sentLines: 1 };
    },
  });
  const ui = state.automations;
  // Claude's bracketed choice still in the line: nothing is sent.
  await ctl.handle('approve-send', control({ id: 'ap-release-chan' }));
  assert.equal(calls.mutate.length, 0);
  assert.match(ui.errors['approval:ap-release-chan'].message, /\[Thursday 18:00 UTC \/ Friday 09:00 UTC\]/);
  // Typed over: sent as edited. The channel reply has no Reply all.
  ctl.input({ dataset: { keep: 'approval:ap-release-chan:0' }, value: 'We can lock Thursday 18:00 UTC once SRE confirms.' });
  await ctl.handle('approve-send', control({ id: 'ap-release-chan' }));
  assert.deepEqual(calls.mutate.at(-1), ['twin_approval_resolve', { approvalId: 'ap-release-chan', action: 'approve_send', editedMessages: ['We can lock Thursday 18:00 UTC once SRE confirms.'] }]);
  // Refused because the thread moved: the card says so and the inspector shows the thread.
  assert.equal(ui.errors['approval:ap-release-chan'].force, true);
  assert.deepEqual(calls.query.at(-1), ['twin_event_inspect', { eventId: 'ap-release-chan' }]);
  assert.equal(ui.inspector.answer, inspect);
  assert.deepEqual(ui.inspector.notice.force, { action: 'approve-send', id: 'ap-release-chan' });
  // Send anyway: the same lines, forced after review; the drawer closes.
  await ctl.handle('approve-send', control({ id: 'ap-release-chan', force: 'true' }));
  assert.deepEqual(calls.mutate.at(-1), ['twin_approval_resolve', { approvalId: 'ap-release-chan', action: 'approve_send', editedMessages: ['We can lock Thursday 18:00 UTC once SRE confirms.'], forceAfterReview: true }]);
  assert.equal(ui.inspector, null);
  assert.equal(ui.errors['approval:ap-release-chan'], undefined);
  assert.equal(ui.text['approval:ap-release-chan:0'], undefined, 'the edit is done with');
  assert.match(calls.toasts.at(-1)[0], /Sent to Engineering · Release/);
  // Mail: the reply-all choice goes with it.
  refuse = false;
  ctl.input({ dataset: { keep: 'approval:ap-roadmap-budget:0' }, value: 'Hi Priya,\n\nLet’s review the Q4 cap first.\n\nBest,\nTaylor' });
  await ctl.handle('automation-reply-all', control({ id: 'ap-roadmap-budget' }, { value: 'all' }));
  await ctl.handle('approve-send', control({ id: 'ap-roadmap-budget' }));
  assert.deepEqual(calls.mutate.at(-1), ['twin_approval_resolve', { approvalId: 'ap-roadmap-budget', action: 'approve_send', editedMessages: ['Hi Priya,\n\nLet’s review the Q4 cap first.\n\nBest,\nTaylor'], replyAll: true }]);
});

test('Approve & send claimed as dispatching returns at once and settles when snapshotChanged lands', async () => {
  const { inspect, digest } = twinContract();
  const { ctl, state, calls, snapshot } = hubHarness({
    answers: { twin_event_inspect: inspect, twin_digest: digest },
    onMutate: (_op, data) => ({ resolved: false, state: 'dispatching', status: 'dispatching', approvalId: data.approvalId }),
  });
  const ui = state.automations;
  ctl.input({ dataset: { keep: 'approval:ap-release-chan:0' }, value: 'We can lock Thursday 18:00 UTC once SRE confirms.' });
  await ctl.handle('approve-send', control({ id: 'ap-release-chan' }));
  assert.match(calls.toasts.at(-1)[0], /^Sending to Engineering · Release/);
  assert.equal(ui.text['approval:ap-release-chan:0'], 'We can lock Thursday 18:00 UTC once SRE confirms.', 'edit stays until background send finishes');

  // While still `dispatching` in the snapshot, nothing settles yet.
  const dispatchingSnap = {
    ...snapshot,
    records: snapshot.records.map(r => (r.id === 'ap-release-chan' ? { ...r, updatedAt: r.updatedAt + 1, data: { ...r.data, status: 'dispatching', dispatchedAt: Math.floor(Date.now() / 1000) } } : r)),
  };
  ctl.snapshotChanged(dispatchingSnap);
  assert.equal(calls.toasts.filter(([, tone]) => tone === 'success').length, 0);

  // Background live check catches a newer message and restores `pending` with `lastError`: opens the inspector with Send anyway.
  const movedSnap = {
    ...snapshot,
    records: snapshot.records.map(r => (r.id === 'ap-release-chan' ? { ...r, updatedAt: r.updatedAt + 2, data: { ...r.data, status: 'pending', lastError: { code: 'conflict', message: STALE } } } : r)),
  };
  ctl.snapshotChanged(movedSnap);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(ui.errors['approval:ap-release-chan']?.force, true);
  assert.equal(ui.inspector?.answer, inspect);

  // Send anyway claims `dispatching` again, then settles as `sent` -> toast + edit cleared.
  await ctl.handle('approve-send', control({ id: 'ap-release-chan', force: 'true' }));
  const sentSnap = {
    ...snapshot,
    records: [
      ...snapshot.records.map(r => (r.id === 'ap-release-chan' ? { ...r, updatedAt: r.updatedAt + 3, data: { ...r.data, status: 'sent' } } : r)),
      { id: 'act-sent-1', kind: 'twin_activity', updatedAt: Math.floor(Date.now() / 1000), data: { approvalId: 'ap-release-chan', outcome: 'approved_sent' } },
    ],
  };
  ctl.snapshotChanged(sentSnap);
  await new Promise(resolve => setImmediate(resolve));
  assert.match(calls.toasts.at(-1)[0], /^Sent to Engineering · Release\./);
  assert.equal(ui.text['approval:ap-release-chan:0'], undefined);
});

test('an approval Microsoft won’t send yet asks for consent; dismiss and draft-only resolve it', async () => {
  const { ctl, state, calls } = hubHarness({
    onMutate: (op, data) => {
      if (data.action === 'approve_send') throw failure('permission_required', 'Authorize Mail.Send in Microsoft settings before sending.');
      return { resolved: true, outcome: data.action === 'dismiss' ? 'dismissed' : 'downgraded_to_draft', downgradedRuleId: 'rule-mail-stakeholders' };
    },
  });
  ctl.input({ dataset: { keep: 'approval:ap-roadmap-budget:0' }, value: 'Hi Priya, let’s review the cap first.' });
  await ctl.handle('approve-send', control({ id: 'ap-roadmap-budget' }));
  assert.deepEqual(state.automations.errors['approval:ap-roadmap-budget'], { message: 'Authorize Mail.Send in Microsoft settings before sending.', consent: 'mail_send' });
  await ctl.handle('automation-consent', control({ cap: 'mail_send' }));
  assert.deepEqual(calls.connect, [['mail_send']]);
  await ctl.handle('dismiss-approval', control({ id: 'ap-release-chan' }));
  assert.deepEqual(calls.mutate.at(-1), ['twin_approval_resolve', { approvalId: 'ap-release-chan', action: 'dismiss' }]);
  await ctl.handle('downgrade-rule', control({ id: 'ap-roadmap-budget' }));
  assert.deepEqual(calls.mutate.at(-1), ['twin_approval_resolve', { approvalId: 'ap-roadmap-budget', action: 'draft_only' }]);
  assert.match(calls.toasts.at(-1)[0], /draft/i);
});

test('an outcome reply Microsoft won’t send yet asks for the mail permission', async () => {
  const snapshot = twinSnap();
  const rec = JSON.parse(readFileSync(new URL('./fixtures/contract/twin-approval-outcome.json', import.meta.url), 'utf8'));
  snapshot.records.push(rec);
  const { ctl, state } = hubHarness({ snapshot, onMutate: () => { throw failure('permission_required', 'Authorize Mail.Send first.'); } });
  assert.equal(rec.data.dispatchTarget.kind, 'mail_outcome');
  await ctl.handle('approve-send', control({ id: rec.id }));
  assert.equal(state.automations.errors[`approval:${rec.id}`].consent, 'mail_send');
});

test('the inspector reads the event, takes focus, closes on Escape and gives focus back', async () => {
  const { inspect } = twinContract();
  const { ctl, state, calls } = hubHarness({ answers: { twin_event_inspect: data => (data.eventId === 'gone' ? Promise.reject(failure('not_found', 'This event is no longer available.')) : inspect) } });
  const ui = state.automations;
  await ctl.handle('inspect-event', control({ id: 'act-jordan-1' }));
  assert.deepEqual(calls.query, [['twin_event_inspect', { eventId: 'act-jordan-1' }]]);
  assert.equal(ui.inspector.answer, inspect);
  assert.equal(ui.inspector.loading, false);
  assert.deepEqual(calls.focus.at(-1), ['.ws-drawer [data-action="close-inspector"]']);
  // Keys other than Escape, and Escape while composing, do nothing.
  assert.equal(await ctl.key({ key: 'Enter', preventDefault() {} }), false);
  assert.equal(await ctl.key({ key: 'Escape', isComposing: true, preventDefault() {} }), false);
  let prevented = false;
  assert.equal(await ctl.key({ key: 'Escape', preventDefault() { prevented = true; } }), true);
  assert.ok(prevented);
  assert.equal(ui.inspector, null);
  assert.deepEqual(calls.focus.at(-1), ['[data-action="inspect-event"][data-id="act-jordan-1"]']);
  assert.equal(await ctl.key({ key: 'Escape', preventDefault() {} }), false, 'nothing open');
  // A failure is a sentence in the drawer.
  await ctl.handle('inspect-event', control({ id: 'gone' }));
  assert.equal(ui.inspector.error, 'This event is no longer available.');
  await ctl.handle('close-inspector', control());
  assert.equal(ui.inspector, null);
});

test('a follow-up goes into the thread checked against what was read; a newer message stops it', async () => {
  const { inspect } = twinContract();
  let stale = true;
  const { ctl, state, calls } = hubHarness({
    answers: { twin_event_inspect: inspect },
    onMutate: (op, data) => {
      if (stale && !data.forceAfterReview) throw failure('conflict', 'New messages arrived in this conversation. Inspect the thread before sending.');
      return { sent: true };
    },
  });
  const ui = state.automations;
  await ctl.handle('inspect-event', control({ id: 'act-jordan-1' }));
  // Nothing typed: nothing sent.
  await ctl.handle('send-inspector-followup', control({ id: 'act-jordan-1', inspectedAt: '1794998300' }));
  assert.equal(calls.mutate.length, 0);
  assert.match(ui.inspector.notice.message, /Write the follow-up first/);
  ctl.input({ id: 'inspector-followup', dataset: {}, value: 'Checklist is in the channel now.' });
  await ctl.handle('send-inspector-followup', control({ id: 'act-jordan-1', inspectedAt: '1794998300' }));
  assert.deepEqual(calls.mutate.at(-1), ['twin_followup_send', { eventId: 'act-jordan-1', body: 'Checklist is in the channel now.', inspectedAt: 1794998300 }]);
  assert.deepEqual(ui.inspector.notice.force, { action: 'send-inspector-followup', id: 'act-jordan-1' });
  assert.equal(calls.query.filter(([op]) => op === 'twin_event_inspect').length, 2, 'the thread is read again');
  await ctl.handle('send-inspector-followup', control({ id: 'act-jordan-1', force: 'true', inspectedAt: '1794998300' }));
  assert.deepEqual(calls.mutate.at(-1), ['twin_followup_send', { eventId: 'act-jordan-1', body: 'Checklist is in the channel now.', inspectedAt: 1794998300, forceAfterReview: true }]);
  assert.equal(ui.text.followup, undefined);
  assert.equal(ui.inspector.notice, null);
  stale = false;
});

test('a follow-up belongs to its thread: another event’s drawer opens empty and sends nothing', async () => {
  const { inspect } = twinContract();
  const { ctl, state, calls } = hubHarness({ answers: { twin_event_inspect: inspect }, onMutate: () => ({ sent: true }) });
  const ui = state.automations;
  await ctl.handle('inspect-event', control({ id: 'act-jordan-1' }));
  ctl.input({ id: 'inspector-followup', dataset: {}, value: 'For Jordan only.' });
  assert.deepEqual(ui.text.followup, { eventId: 'act-jordan-1', text: 'For Jordan only.' });
  // Closed and opened again on the same thread: still there.
  await ctl.key({ key: 'Escape', preventDefault() {} });
  await ctl.handle('inspect-event', control({ id: 'act-jordan-1' }));
  assert.deepEqual(ui.text.followup, { eventId: 'act-jordan-1', text: 'For Jordan only.' });
  // Another thread: the text is gone, and Send there posts nothing.
  await ctl.handle('inspect-event', control({ id: 'act-other' }));
  assert.equal(ui.text.followup, undefined);
  await ctl.handle('send-inspector-followup', control({ id: 'act-other' }));
  assert.equal(calls.mutate.length, 0);
  assert.match(ui.inspector.notice.message, /Write the follow-up first/);
});

test('a send on its way can’t go twice: a second click sends nothing until it is done', async () => {
  const { inspect } = twinContract();
  const pending = [];
  const settle = () => new Promise(resolve => setImmediate(resolve));
  const { ctl, state, calls } = hubHarness({
    answers: { twin_event_inspect: inspect },
    onMutate: () => new Promise(resolve => pending.push(resolve)),
  });
  const ui = state.automations;
  // A forced follow-up (no native claim guards it): the second click is a no-op while the first is out.
  await ctl.handle('inspect-event', control({ id: 'act-jordan-1' }));
  ctl.input({ id: 'inspector-followup', dataset: {}, value: 'Checklist is in the channel now.' });
  const first = ctl.handle('send-inspector-followup', control({ id: 'act-jordan-1', force: 'true' }));
  await settle();
  assert.equal(ui.sending['followup:act-jordan-1'], true);
  assert.equal(pending.length, 1, 'the first send is out');
  const rendersBefore = calls.render;
  await ctl.handle('send-inspector-followup', control({ id: 'act-jordan-1', force: 'true' }));
  assert.equal(calls.mutate.filter(([op]) => op === 'twin_followup_send').length, 1);
  assert.equal(calls.render, rendersBefore, 'the second click does nothing at all');
  pending.shift()({ sent: true });
  await first;
  assert.equal(ui.sending['followup:act-jordan-1'], undefined);
  // Approvals too, keyed by the approval: Approve & send, Send anyway or Dismiss while one is out.
  ctl.input({ dataset: { keep: 'approval:ap-release-chan:0' }, value: 'We can lock Thursday 18:00 UTC once SRE confirms.' });
  const approving = ctl.handle('approve-send', control({ id: 'ap-release-chan' }));
  await settle();
  assert.equal(ui.sending['approval:ap-release-chan'], true);
  assert.equal(pending.length, 1, 'the approval is out');
  await ctl.handle('approve-send', control({ id: 'ap-release-chan', force: 'true' }));
  await ctl.handle('dismiss-approval', control({ id: 'ap-release-chan' }));
  assert.equal(calls.mutate.filter(([op]) => op === 'twin_approval_resolve').length, 1);
  pending.shift()({ resolved: true, outcome: 'approved_sent' });
  await approving;
  assert.equal(ui.sending['approval:ap-release-chan'], undefined);
  // A report's tasks: a second Add to Tasks while they are on their way adds none.
  const adding = ctl.handle('promote-report-tasks', control({ id: 'run-report-daily' }));
  await settle();
  assert.equal(ui.sending['report-tasks:run-report-daily'], true);
  await ctl.handle('promote-report-tasks', control({ id: 'run-report-daily' }));
  assert.equal(calls.mutate.filter(([op]) => op === 'task_save').length, 1, 'only the first task of the first click is out');
  while (pending.length) {
    pending.shift()({ id: 'task-1' });
    await settle();
  }
  await adding;
  assert.equal(calls.mutate.filter(([op]) => op === 'task_save').length, 2);
  assert.equal(ui.sending['report-tasks:run-report-daily'], undefined);
});

test('a redraw that fails as a send starts never leaves the send stuck on its way', async () => {
  let failNext = true;
  const { ctl, state, calls } = hubHarness({ onRender: () => { if (failNext) { failNext = false; throw new Error('draw failed'); } } });
  await assert.rejects(ctl.handle('promote-report-tasks', control({ id: 'run-report-daily' })), /draw failed/);
  assert.equal(state.automations.sending['report-tasks:run-report-daily'], undefined, 'the key is cleared');
  // So the next click goes out.
  await ctl.handle('promote-report-tasks', control({ id: 'run-report-daily' }));
  assert.equal(calls.mutate.filter(([op]) => op === 'task_save').length, 2);
});

test('Tune rule closes the drawer and opens the rule in Communication Rules', async () => {
  const { inspect } = twinContract();
  const { ctl, state, calls } = hubHarness({ answers: { twin_event_inspect: inspect } });
  await ctl.handle('inspect-event', control({ id: 'act-jordan-1' }));
  await ctl.handle('automations-tab', control({ tab: 'rules', rule: 'rule-dm-jordan' }));
  assert.deepEqual(calls.route.at(-1), ['automations', 'rules']);
  assert.equal(state.automations.inspector, null);
  assert.equal(state.automations.rule, 'rule-dm-jordan');
  assert.deepEqual(calls.focus.at(-1), ['[data-action="automation-rule-toggle"][data-id="rule-dm-jordan"]']);
  // Old hash names open Workflows.
  await ctl.handle('automations-tab', control({ tab: 'templates' }));
  assert.deepEqual(calls.route.at(-1), ['automations', 'workflows']);
});

test('a rule field saves the whole rule with that one change', async () => {
  const { ctl, state, calls, snapshot } = hubHarness({ onMutate: (op, data) => {
    if (data.playbook === 'Bad Slug') throw failure('validation', 'Choose "auto" or a valid playbook slug.', 'playbook');
    return { id: data.id };
  } });
  const base = { id: 'rule-dm-jordan', enabled: true, targetKind: 'dm', targetRef: 'chat:chat-jordan', label: 'Jordan Lee', relevance: 'direct', topics: [], playbook: 'close-teammates', mode: 'auto', settleSecs: 45, deliveryShape: 'burst', confidenceThreshold: 0.85 };
  await ctl.handle('rule-field', control({ id: 'rule-dm-jordan', field: 'mode' }, { value: 'draft' }));
  assert.deepEqual(calls.mutate.at(-1), ['comm_rule_save', { ...base, mode: 'draft' }]);
  await ctl.handle('rule-field', control({ id: 'rule-dm-jordan', field: 'settleSecs' }, { value: '90' }));
  assert.deepEqual(calls.mutate.at(-1)[1].settleSecs, 90);
  await ctl.handle('rule-field', control({ id: 'rule-dm-jordan', field: 'confidenceThreshold' }, { value: '0.9' }));
  assert.equal(calls.mutate.at(-1)[1].confidenceThreshold, 0.9);
  await ctl.handle('rule-field', control({ id: 'rule-dm-jordan', field: 'topics' }, { value: 'release, rollout ,' }));
  assert.deepEqual(calls.mutate.at(-1)[1].topics, ['release', 'rollout']);
  await ctl.handle('automation-rule-toggle', control({ id: 'rule-dm-jordan' }, { checked: false }));
  assert.deepEqual(calls.mutate.at(-1), ['comm_rule_save', { ...base, enabled: false }]);
  // Back to Auto-reply asks first; the select shows the old mode until the answer.
  const saves = calls.mutate.length;
  const select = control({ id: 'rule-dm-jordan', field: 'mode' }, { value: 'auto' });
  snapshot.records.find(r => r.kind === 'comm_rule' && r.id === 'rule-dm-jordan').data.mode = 'draft';
  await ctl.handle('rule-field', select);
  assert.equal(calls.mutate.length, saves, 'nothing saved before the answer');
  assert.equal(select.value, 'draft');
  const sure = calls.confirms.at(-1);
  assert.equal(sure.title, 'Let your Twin reply on its own in “Jordan Lee”?');
  assert.equal(sure.confirm, 'Turn on auto-reply');
  await sure.onConfirm();
  assert.deepEqual(calls.mutate.at(-1), ['comm_rule_save', { ...base, mode: 'auto' }]);
  // The backend's sentence stays at the rule.
  await ctl.handle('rule-field', control({ id: 'rule-dm-jordan', field: 'playbook' }, { value: 'Bad Slug' }));
  assert.equal(state.automations.errors['rule:rule-dm-jordan'].message, 'Choose "auto" or a valid playbook slug.');
  // Delete asks first.
  await ctl.handle('automation-rule-delete', control({ id: 'rule-dm-jordan' }));
  const ask = calls.confirms.at(-1);
  assert.match(ask.title, /Jordan Lee/);
  await ask.onConfirm();
  assert.deepEqual(calls.mutate.at(-1), ['comm_rule_delete', { id: 'rule-dm-jordan' }]);
});

test('the Inbox pill sets a conversation’s mode through comm_rule_save and says what happens next', async () => {
  assert.ok(HUB_ACTIONS.has('twin-rule-mode'), 'app.js routes the pill’s menu here');
  const { ctl, calls, snapshot } = hubHarness({ onMutate: (op, data) => ({ id: data.id || 'rule-new' }) });
  const pick = (id, mode) => ctl.handle('twin-rule-mode', control({ id, mode }));
  // Jordan's chat: its own rule, whole, in draft mode.
  await pick('c-reply-1', 'draft');
  const [op, saved] = calls.mutate.at(-1);
  assert.equal(op, 'comm_rule_save');
  assert.deepEqual({ id: saved.id, mode: saved.mode, enabled: saved.enabled, playbook: saved.playbook }, { id: 'rule-dm-jordan', mode: 'draft', enabled: true, playbook: 'close-teammates' });
  assert.match(calls.toasts.at(-1)[0], /^Auto-draft on for “Jordan Lee”/);
  // Priya's mail: Auto-reply sends as the person, so it asks first and writes nothing before.
  let writes = calls.mutate.length;
  await pick('m-reply-1', 'auto');
  assert.equal(calls.mutate.length, writes, 'nothing saved before the answer');
  const ask = calls.confirms.at(-1);
  assert.equal(ask.title, 'Let your Twin reply on its own in “mail from Priya Natarajan”?');
  assert.match(ask.text, /at least 92% sure/, "the threshold of the rule it is made like");
  assert.doesNotMatch(ask.text, /paused/, 'auto-replies are on: nothing else changes');
  await ask.onConfirm();
  assert.deepEqual(calls.mutate.at(-1)[1].targetRef, 'priya.n@example.test');
  assert.equal(calls.mutate.at(-1)[1].mode, 'auto');
  assert.equal(calls.mutate.at(-1)[1].id, undefined, 'a new rule gets its id from native');
  assert.equal(calls.mutate.filter(([op]) => op === 'autopilot_set').length, 0);
  assert.match(calls.toasts.at(-1)[0], /^Auto-reply on for “mail from Priya Natarajan”/);
  // Auto-replies paused: the question says this turns them on, naming the other Auto-reply rules.
  snapshot.records.find(r => r.kind === 'twin_settings').data.armed = false;
  await pick('c-reply-2', 'auto');
  const paused = calls.confirms.at(-1);
  assert.match(paused.text, /Auto-replies are paused for every rule now, so this turns them on: 2 other rules set to Auto-reply will start sending too\./);
  await paused.onConfirm();
  assert.deepEqual(calls.mutate.at(-1), ['autopilot_set', { armed: true }]);
  assert.equal(calls.mutate.at(-2)[1].mode, 'auto');
  // Off.
  await pick('c-reply-1', 'off');
  assert.equal(calls.mutate.at(-1)[1].mode, 'off');
  assert.match(calls.toasts.at(-1)[0], /^Reply Twin off for “Jordan Lee”/);
  // The mode it already has, a message that is gone or your own mail: nothing is written.
  writes = calls.mutate.length;
  await pick('c-reply-1', 'auto');
  await assert.rejects(pick('no-such-message', 'auto'), /no longer in Connect/);
  await assert.rejects(pick('m-thread-mine', 'auto'), /cannot answer/);
  assert.equal(calls.mutate.length, writes);
  // A refusal reaches app.js, which shows it.
  const refusing = hubHarness({ onMutate: () => { throw failure('validation', 'You can keep up to 200 communication rules. Delete one first.'); } });
  await assert.rejects(refusing.ctl.handle('twin-rule-mode', control({ id: 'c-reply-2', mode: 'draft' })), /up to 200/);
});

test('Autopilot asks before it arms, and pauses at once', async () => {
  const { ctl, calls } = hubHarness();
  const box = control({}, { checked: true });
  await ctl.handle('automation-autopilot', box);
  assert.equal(calls.mutate.length, 0, 'nothing armed before the answer');
  assert.equal(box.checked, false, 'the switch waits for the answer');
  // Only the rules set to Auto-reply send: the question names them.
  assert.equal(calls.confirms[0].title, 'Turn auto-replies on?');
  assert.match(calls.confirms[0].text, /Only rules whose Mode is Auto-reply send on their own: “Engineering · Release”, “Jordan Lee”\./);
  await calls.confirms[0].onConfirm();
  assert.deepEqual(calls.mutate.at(-1), ['autopilot_set', { armed: true }]);
  await ctl.handle('automation-autopilot', control({}, { checked: false }));
  assert.deepEqual(calls.mutate.at(-1), ['autopilot_set', { armed: false }]);
});

test('reports: pick one, open one from Workflows, and turn its suggested tasks into tasks', async () => {
  const { ctl, state, calls } = hubHarness();
  await ctl.handle('select-report', control({ id: 'run-report-weekly' }));
  assert.equal(state.automations.report, 'run-report-weekly');
  await ctl.handle('open-report', control({ id: 'run-report-daily' }));
  assert.equal(state.automations.report, 'run-report-daily');
  assert.deepEqual(calls.route.at(-1), ['automations', 'reports']);
  await ctl.handle('promote-report-tasks', control({ id: 'run-report-daily' }));
  assert.deepEqual(calls.mutate.filter(([op]) => op === 'task_save'), [
    ['task_save', { text: 'Send Q4 roadmap section 3 comments to Priya', status: 'todo', owner: 'You', log: 'Created by workflow "09:00 Daily plan & prep"', due: '2026-11-20' }],
    ['task_save', { text: 'Verify EU tenant rollout checklist', status: 'todo', owner: 'You', log: 'Created by workflow "09:00 Daily plan & prep"', due: '2026-11-19' }],
  ]);
  assert.match(calls.toasts.at(-1)[0], /2 tasks added/);
});

test('a plugin playbook pick saves as <plugin>:<slug> through comm_rule_save', async () => {
  const { ctl, calls } = hubHarness({ onMutate: (op, data) => ({ id: data.id }) });
  await ctl.handle('rule-field', control({ id: 'rule-dm-jordan', field: 'playbook' }, { value: 'styler:styler-1' }));
  assert.deepEqual(calls.mutate.at(-1)[0], 'comm_rule_save');
  assert.equal(calls.mutate.at(-1)[1].playbook, 'styler:styler-1');
  assert.equal(calls.mutate.at(-1)[1].id, 'rule-dm-jordan');
});

test('the rules tab and the new rule dialog read the plugin playbooks with opened: true', async () => {
  const groups = JSON.parse(readFileSync(new URL('./fixtures/contract/plugin-playbooks.json', import.meta.url), 'utf8'));
  const { ctl, state, calls } = hubHarness({ answers: { playbooks: groups, skill_pack_status: twinContract().pack }, visible: ['auto-rules'] });
  await ctl.follow();
  assert.deepEqual(calls.query.filter(([op]) => op === 'playbooks'), [['playbooks', { opened: true }]]);
  assert.equal(state.automations.playbooks.data, groups);
  await ctl.follow();
  assert.equal(calls.query.filter(([op]) => op === 'playbooks').length, 1, 'read once while the tab stays');
  await ctl.handle('open-new-rule', control());
  assert.equal(calls.query.filter(([op]) => op === 'playbooks').length, 2, 'opening the dialog asks again; the backend refreshes only when stale');
  assert.deepEqual(calls.query.filter(([op]) => op === 'playbooks').at(-1), ['playbooks', { opened: true }]);
});

test('the new rule dialog saves each kind; the channel list loads and asks for access when refused', async () => {
  let refused = true;
  const { ctl, calls, snapshot } = hubHarness({ onMutate: (op, data) => {
    if (op === 'sources_more' && refused) throw failure('permission_required', 'Enable Teams channel read access first.');
    // Like native: the saved rule, with its id and defaults.
    return { id: data.id || 'rule-new', rule: { settleSecs: 60, deliveryShape: 'playbook_default', confidenceThreshold: 0.85, ...data, id: data.id || 'rule-new' } };
  } });
  await ctl.handle('open-new-rule', control());
  const [modal] = calls.modals;
  assert.match(modal.title, /communication rule/i);
  const f = fields => { const d = new FormData(); for (const [k, v] of Object.entries(fields)) d.append(k, v); return d; };
  const jordan = { 'rule-kind': 'dm', 'rule-target-chat': 'chat:chat-jordan', 'rule-mode': 'draft', 'rule-relevance': 'direct', 'rule-playbook': 'auto', 'rule-label': '' };
  // Jordan's chat has a rule already: a second one would only compete with it, so nothing is saved.
  const saves = calls.mutate.length;
  await assert.rejects(modal.onSubmit(f(jordan)), /has a rule already\. Change it in the rules list\./);
  assert.equal(calls.mutate.length, saves);
  snapshot.records = snapshot.records.filter(r => !(r.kind === 'comm_rule' && r.id === 'rule-dm-jordan'));
  await modal.onSubmit(f(jordan));
  assert.deepEqual(calls.mutate.at(-1), ['comm_rule_save', { targetKind: 'dm', targetRef: 'chat:chat-jordan', label: 'Jordan Lee', mode: 'draft', relevance: 'direct', playbook: 'auto', topics: [], enabled: true }]);
  assert.match(calls.toasts.at(-1)[0], /Rule added/);
  // Auto-reply in the dialog: the rule is saved drafting, then asks before it sends.
  snapshot.records = snapshot.records.filter(r => !(r.kind === 'comm_rule' && r.id === 'rule-dm-jordan'));
  const autoJordan = { ...jordan, 'rule-mode': 'auto' };
  await modal.onSubmit(f(autoJordan));
  assert.equal(calls.mutate.at(-1)[1].mode, 'draft', 'saved as Auto-draft first');
  assert.equal(calls.confirms.length, 0, 'asks only after the dialog is closed');
  await calls.later.at(-1)[0]();
  const askAuto = calls.confirms.at(-1);
  assert.equal(askAuto.title, 'Let your Twin reply on its own in “Jordan Lee”?');
  await askAuto.onConfirm();
  assert.deepEqual(calls.mutate.at(-1), ['comm_rule_save', { id: 'rule-new', enabled: true, targetKind: 'dm', targetRef: 'chat:chat-jordan', label: 'Jordan Lee', relevance: 'direct', topics: [], playbook: 'auto', mode: 'auto', settleSecs: 60, deliveryShape: 'playbook_default', confidenceThreshold: 0.85 }]);
  // Channels: loaded with sources_more; a refusal offers access.
  snapshot.records = snapshot.records.filter(r => r.id !== 'channels');
  const form = { querySelector: () => null };
  await ctl.handle('automation-load-channels', control({}, { closest: () => form }));
  assert.deepEqual(calls.mutate.at(-1), ['sources_more', { kind: 'channels' }]);
  assert.deepEqual(ctl.ruleFormState().channelError, { message: 'Enable Teams channel read access first.', consent: 'channels' });
  await ctl.handle('automation-consent', control({ cap: 'channels' }));
  assert.deepEqual(calls.connect.at(-1), ['channels']);
  refused = false;
});

test('Learn my voice reads sent messages, then the draft playbook is reviewed and saved', async () => {
  const { pack } = twinContract();
  const { ctl, state, calls } = hubHarness({
    answers: { skill_learn_voice: { slug: 'close-teammates', draftMarkdown: '---\nname: Close Teammates\n---\nShort and direct.', sampleCount: 14 }, skill_pack_status: pack },
    onMutate: () => ({ saved: true, pack }),
  });
  await ctl.handle('open-learn-style', control());
  const [learn] = calls.modals;
  const f = fields => { const d = new FormData(); for (const [k, v] of Object.entries(fields)) d.append(k, v); return d; };
  await learn.onSubmit(f({ 'learn-slug': 'close-teammates', 'learn-scope': 'dm', 'learn-target': '' }));
  assert.deepEqual(calls.query.at(-1), ['skill_learn_voice', { slug: 'close-teammates', scopeKind: 'dm', targetRef: '*' }]);
  const review = calls.modals[1];
  assert.match(review.body, /Short and direct\./);
  assert.match(review.body, /14 sent messages/);
  await review.onSubmit(f({ 'learn-markdown': '---\nname: Close Teammates\n---\nShort, direct, friendly.' }));
  assert.deepEqual(calls.mutate.at(-1), ['skill_playbook_save', { slug: 'close-teammates', markdown: '---\nname: Close Teammates\n---\nShort, direct, friendly.' }]);
  assert.equal(state.automations.pack.data, pack);
  assert.equal(state.automations.playbook, 'close-teammates');
  // A slug that isn't one stays in the dialog.
  await assert.rejects(learn.onSubmit(f({ 'learn-slug': 'Close Teammates!', 'learn-scope': 'auto', 'learn-target': '' })), /lowercase letters, digits, or hyphens/);
});

test('playbooks and context cards save their edited Markdown; folders and sync change the pack', async () => {
  const { pack } = twinContract();
  const { ctl, state, calls } = hubHarness({ answers: { skill_pack_status: pack }, onMutate: (op, data) => {
    if (op === 'skill_playbook_save' && !data.markdown.trim()) throw failure('validation', 'Playbook Markdown cannot be empty.', 'markdown');
    return { saved: true, pack };
  } });
  ctl.input({ dataset: { keep: 'playbook:project-channels' }, value: '# Project channels\nKeep it short.' });
  await ctl.handle('save-playbook', control({ slug: 'project-channels' }));
  assert.deepEqual(calls.mutate.at(-1), ['skill_playbook_save', { slug: 'project-channels', markdown: '# Project channels\nKeep it short.' }]);
  assert.equal(state.automations.text['playbook:project-channels'], undefined);
  ctl.input({ dataset: { keep: 'playbook:project-channels' }, value: '   ' });
  await ctl.handle('save-playbook', control({ slug: 'project-channels' }));
  assert.equal(state.automations.errors['playbook:project-channels'].message, 'Playbook Markdown cannot be empty.');
  ctl.input({ dataset: { keep: 'context:about-me' }, value: '# About me\nI lead the platform team.' });
  await ctl.handle('save-standalone', control({ key: 'about-me' }));
  assert.deepEqual(calls.mutate.at(-1), ['skill_context_save', { key: 'about-me', markdown: '# About me\nI lead the platform team.' }]);
  // Reference folders, the sync to Claude's skills, a new pack and a vault.
  await ctl.handle('automation-ref-add', control());
  assert.deepEqual(calls.mutate.at(-1), ['skill_ref_folder_add', { path: '/work/reference' }]);
  await ctl.handle('automation-ref-remove', control({ path: '/work/reference' }));
  assert.deepEqual(calls.mutate.at(-1), ['skill_ref_folder_add', { path: '/work/reference', remove: true }]);
  await ctl.handle('automation-pack-sync', control({}, { checked: true }));
  assert.deepEqual(calls.mutate.at(-1), ['skill_ref_folder_add', { syncClaudeHome: true }]);
  await ctl.handle('automation-pack-create', control());
  assert.deepEqual(calls.mutate.at(-1), ['skill_ref_folder_add', { mode: 'standalone', scaffoldStandalone: true }]);
  await ctl.handle('automation-pack-vault', control({ path: '/vaults/second-brain' }));
  assert.deepEqual(calls.mutate.at(-1), ['skill_ref_folder_add', { mode: 'knowledge_vault', vaultRoot: '/vaults/second-brain' }]);
  assert.ok(calls.query.filter(([op]) => op === 'skill_pack_status').length >= 4, 'the pack is read again after each change');
});

test('the catch-up and the skill pack load when their tabs come into view', async () => {
  const { digest, pack } = twinContract();
  const { ctl, state, calls } = hubHarness({
    answers: { twin_digest: digest, skill_pack_status: pack },
    onMutate: (op, data) => ({ ...digest, period: data.period, summary: 'Fresh summary.' }),
    visible: ['auto-catchup', 'auto-studio'],
  });
  await ctl.follow();
  assert.deepEqual(calls.query.map(([op, data]) => [op, data]).sort(), [['skill_pack_status', {}], ['twin_digest', { period: '24h' }]]);
  assert.equal(state.automations.digest.data, digest);
  assert.equal(state.automations.pack.data, pack);
  await ctl.follow();
  assert.equal(calls.query.length, 2, 'read once');
  await ctl.handle('automation-digest-period', control({}, { value: '7d' }));
  assert.deepEqual(calls.query.at(-1), ['twin_digest', { period: '7d' }]);
  // Refresh asks Claude to summarize again: a write.
  await ctl.handle('automation-digest-refresh', control());
  assert.deepEqual(calls.mutate.at(-1), ['twin_digest', { period: '7d', refresh: true }]);
  assert.equal(state.automations.digest.data.summary, 'Fresh summary.');
});

test('the hub’s writes go through over a background sync (rebase-safe)', () => {
  // Each changes only what the person picked, or checks the thread itself before it sends.
  for (const op of ['comm_rule_save', 'comm_rule_delete', 'autopilot_set', 'twin_approval_resolve', 'twin_followup_send', 'twin_digest', 'skill_playbook_save', 'skill_context_save', 'skill_ref_folder_add', 'sources_more']) {
    assert.ok(REBASE_SAFE.has(op), op);
  }
});

// ---------------------------------------------------------------- "✦ Build steps" (workflow-editor-ai task 7)

const describeFixture = () => JSON.parse(readFileSync(new URL('./fixtures/contract/automation-describe.json', import.meta.url), 'utf8'));
const listChecksFixture = () => JSON.parse(readFileSync(new URL('./fixtures/contract/plugins-list-checks.json', import.meta.url), 'utf8'));
const settle = () => new Promise(resolve => setImmediate(resolve));

/**
 * A fake `<form>` for the editor dialog's own re-renders: a FormData of its current fields (Node's
 * own `FormData` cannot be built from a real DOM form — the controller accepts a FormData
 * directly instead, see `formDataOf`), with `querySelector('#automation-editor')` answering the
 * body the controller redraws into, just as the real editor's body does.
 */
function editorForm(fields = {}) {
  const fd = new FormData();
  for (const [k, v] of Object.entries(fields)) for (const x of [].concat(v)) fd.append(k, String(x));
  const body = { innerHTML: '', closest: () => null };
  // The panel's header holds the name field; the controller redraws it with the steps.
  const head = { innerHTML: '' };
  fd.querySelector = sel => (sel === '#automation-editor' ? body : sel === '#automation-editor-name' ? head : null);
  fd.ownerDocument = { activeElement: null };
  fd.body = body;
  fd.head = head;
  return fd;
}

/** Opens the editor on a blank workflow; `list_checks` answers the fixture's one check. */
/** A blank workflow in the step editor; `blank` leaves it on its description, as it opens. */
async function openedEditor({ answers = {}, ai, ensure, onMutate, blank = false } = {}) {
  const h = hubHarness({ answers, request: async () => listChecksFixture(), ai, ensure, onMutate });
  await h.ctl.handle('automation-new', control());
  if (!blank) Object.assign(h.ctl.editor(), { view: 'steps', blank: false });
  return h;
}

test('build_fills_the_form_unsaved_and_marks_unresolved', async () => {
  const h = await openedEditor({ answers: { automation_describe: describeFixture() } });
  const { ctl, calls } = h;
  const description = 'Budget requests sent to me: check the project, then approve and mention Maria.';
  const form = editorForm({ 'auto-describe': description });
  await ctl.handle('automation-build', control({}, { closest: () => form }));
  const [, payload] = calls.query.find(([op]) => op === 'automation_describe');
  assert.equal(payload.description, description);
  assert.deepEqual(payload.checks, listChecksFixture().checks.map(c => ({ plugin: c.plugin, id: c.id, label: c.label })));
  assert.deepEqual(payload.chats, namedChats(h.snapshot).map(c => c.id), "the editor's own chat ids, from `namedChats`");
  assert.equal(payload.current.name, '', 'the blank draft, sent as `current` (PR-001)');
  assert.equal(payload.current.trigger.kind, 'schedule');
  assert.equal(calls.mutate.length, 0, 'nothing is saved');
  const html = form.body.innerHTML;
  assert.match(form.head.innerHTML, /id="auto-name"[^>]*value="Budget requests"/, 'the built name fills the form, in the header');
  assert.match(html, new RegExp(description.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')), 'the typed description is kept');
  assert.match(html, /id="auto-outcome-1-mention"[^>]*data-unresolved="true"/, "the fixture's unresolved mention is highlighted");
  assert.doesNotMatch(html, /Couldn't build the steps/);
});

test('build_failure_keeps_form_and_says_couldnt_build_the_steps', async () => {
  const reason = 'Claude returned an answer that could not be used. Choose at least one day to run on.';
  const { ctl } = await openedEditor({ answers: { automation_describe: failure('invalid_output', reason) } });
  const form = editorForm({ 'auto-describe': 'x' });
  await ctl.handle('automation-build', control({}, { closest: () => form }));
  const html = form.body.innerHTML;
  assert.match(html, new RegExp(`Couldn't build the steps: ${reason.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`));
  // The form is untouched: the description typed is still there, nothing else changed.
  assert.match(html, /<textarea[^>]*id="auto-describe"[^>]*>x<\/textarea>/);
  assert.doesNotMatch(html, /aria-busy="true"/, 'no longer running');
});

test('one_build_at_a_time_and_a_stale_result_is_dropped_after_close', async () => {
  // A second Build while the first runs does nothing: one run, whose answer lands.
  let resolveFirst;
  const h = await openedEditor({ answers: { automation_describe: () => new Promise(resolve => { resolveFirst = resolve; }) } });
  const form = editorForm({ 'auto-describe': 'first' });
  const first = h.ctl.handle('automation-build', control({}, { closest: () => form }));
  await settle();
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  assert.equal(h.calls.query.filter(([op]) => op === 'automation_describe').length, 1);
  assert.match(form.body.innerHTML, /aria-busy="true"/, 'still running');
  resolveFirst(describeFixture());
  await first;
  assert.match(form.head.innerHTML, /value="Budget requests"/);

  // The dialog closes and reopens (a fresh editor state) before a pending Build resolves.
  let resolvePending;
  const h2 = await openedEditor({ answers: { automation_describe: () => new Promise(resolve => { resolvePending = resolve; }) } });
  const form2 = editorForm({ 'auto-describe': 'first' });
  const pending = h2.ctl.handle('automation-build', control({}, { closest: () => form2 }));
  await settle();
  const busyHtml = form2.body.innerHTML;
  assert.match(busyHtml, /aria-busy="true"/);
  await h2.ctl.handle('automation-new', control());
  resolvePending(describeFixture());
  await pending;
  assert.equal(form2.body.innerHTML, busyHtml, 'the stale result never reaches the closed dialog’s form');
});

test('build_disables_button_and_pipeline_while_running', async () => {
  let resolveBuild;
  const { ctl } = await openedEditor({ answers: { automation_describe: () => new Promise(resolve => { resolveBuild = resolve; }) } });
  const form = editorForm({ 'auto-describe': 'Budget requests' });
  const pending = ctl.handle('automation-build', control({}, { closest: () => form }));
  await settle();
  const html = form.body.innerHTML;
  assert.match(html, /data-action="automation-build"[^>]*disabled/);
  assert.match(html, /aria-busy="true"/);
  assert.match(html, /<fieldset[^>]*id="auto-pipeline"[^>]*disabled/);
  resolveBuild(describeFixture());
  await pending;
  assert.doesNotMatch(form.body.innerHTML, /data-action="automation-build"[^>]*disabled/, 'idle again once it finishes');
});

test('Build steps with no description says so before asking which Claude', async () => {
  const unchosen = { status: 'ready', ...aiStatus('both', { defaultProfile: null }) };
  unchosen.settings.routes = {};
  let asked = false;
  const { ctl, calls } = await openedEditor({ ai: unchosen, ensure: async () => { asked = true; return 'claude'; }, answers: { automation_describe: failure('validation', 'Describe the workflow first.') } });
  const form = editorForm({ 'auto-describe': '  ' });
  await ctl.handle('automation-build', control({}, { closest: () => form }));
  assert.equal(asked, false);
  assert.equal(calls.query.filter(([op]) => op === 'automation_describe').length, 1);
  assert.match(form.body.innerHTML, /Describe the workflow first\./);
});

test('build_handles_needs_choice_with_ensureClaudeChoice', async () => {
  const unchosen = { status: 'ready', ...aiStatus('both', { defaultProfile: null }) };
  unchosen.settings.routes = {};
  // Cancelled: native is never asked, and the pipeline never goes busy.
  const cancelled = await openedEditor({ ai: unchosen, ensure: async () => null });
  const form1 = editorForm({ 'auto-describe': 'Budget requests' });
  await cancelled.ctl.handle('automation-build', control({}, { closest: () => form1 }));
  assert.equal(cancelled.calls.query.filter(([op]) => op === 'automation_describe').length, 0);
  assert.equal(form1.body.innerHTML, '', 'the dialog is left exactly as it was');
  // Chosen: Build runs as normal once a Claude is picked.
  const chosen = await openedEditor({ ai: unchosen, ensure: async () => 'claude', answers: { automation_describe: describeFixture() } });
  const form2 = editorForm({ 'auto-describe': 'Budget requests' });
  await chosen.ctl.handle('automation-build', control({}, { closest: () => form2 }));
  assert.equal(chosen.calls.query.filter(([op]) => op === 'automation_describe').length, 1);
  assert.match(form2.head.innerHTML, /value="Budget requests"/);
});

test('save_clears_editor_state', async () => {
  const reason = 'Claude returned an answer that could not be used. Bad output.';
  const { ctl, calls } = hubHarness({
    answers: { automation_describe: failure('invalid_output', reason) },
    onMutate: (op, data) => ({ record: { id: data.id || 'auto-brief', data }, todayCard: false }),
  });
  await ctl.handle('automation-edit', control({ id: 'auto-brief' }));
  const [modal] = calls.modals;
  const form = editorForm({ 'auto-describe': 'x' });
  await ctl.handle('automation-build', control({}, { closest: () => form }));
  assert.match(form.body.innerHTML, /Couldn't fill in the settings/, 'a Build error is recorded before saving');
  const f = fields => { const d = new FormData(); for (const [k, v] of Object.entries(fields)) d.append(k, v); return d; };
  const result = await modal.onSubmit(f({ 'auto-name': 'Morning brief', 'auto-prompt': 'Summarize overnight.', 'auto-day': '1', 'auto-time': '08:00' }));
  assert.notEqual(result, false, 'saved without a field error');
  // Re-rendering the same form no longer shows the Build error: the editor state was cleared.
  await ctl.handle('automation-form', control({}, { closest: () => form }));
  assert.doesNotMatch(form.body.innerHTML, /Couldn't (build the steps|fill in the settings)/);
});

// ---------------------------------------------------------------- "✦ Help me write" (workflow-editor-ai task 8)

test('help_shows_suggestion_beside_text_and_changes_only_on_accept', async () => {
  const suggestion = 'Approve when the project exists and the amount is reasonable.';
  const h = await openedEditor({ answers: { automation_help_write: { text: suggestion } } });
  const form = editorForm({ 'auto-name': 'Budget requests', 'auto-prompt': 'approve budget requests' });
  await h.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form }));
  const [, payload] = h.calls.query.find(([op]) => op === 'automation_help_write');
  assert.equal(payload.kind, 'prompt');
  assert.equal(payload.text, 'approve budget requests');
  assert.equal(payload.context.name, 'Budget requests');
  assert.equal(payload.context.outcomeName, undefined, 'the Decide prompt has no outcome');
  let html = form.body.innerHTML;
  assert.match(html, new RegExp(suggestion.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')), 'the suggestion shows beside the text');
  assert.match(html, /<textarea[^>]*id="auto-prompt"[^>]*>approve budget requests<\/textarea>/, "the user's text is unchanged until Accept");
  assert.match(html, /data-action="automation-help-accept"/);
  assert.match(html, /data-action="automation-help-keep"/);
  await h.ctl.handle('automation-help-accept', control({ kind: 'prompt' }, { closest: () => form }));
  html = form.body.innerHTML;
  assert.match(html, new RegExp(`<textarea[^>]*id="auto-prompt"[^>]*>${suggestion.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}</textarea>`), 'Accept puts the suggestion into the field');
  assert.doesNotMatch(html, /data-action="automation-help-accept"/, 'the suggestion is gone once accepted');
});

test('help me write on an outcome card: "when it applies" and the reply instruction each ask with that outcome\'s id and name', async () => {
  const h = await openedEditor({ answers: { automation_help_write: { text: 'Approve when the project exists.' } } });
  const form = editorForm({
    'auto-outcome-0-id': 'outcome-1', 'auto-outcome-0-name': 'Approve', 'auto-outcome-0-when': 'looks fine', 'auto-outcome-0-reply': 'Say approved.',
  });
  await h.ctl.handle('automation-help', control({ kind: 'outcomeWhen', outcome: 'outcome-1' }, { closest: () => form }));
  const [, payload] = h.calls.query.find(([op]) => op === 'automation_help_write');
  assert.equal(payload.kind, 'outcomeWhen');
  assert.equal(payload.text, 'looks fine');
  assert.equal(payload.context.outcomeName, 'Approve');
  assert.match(form.body.innerHTML, /Approve when the project exists\./, 'the suggestion shows on the outcome card');
  await h.ctl.handle('automation-help-accept', control({ kind: 'outcomeWhen', outcome: 'outcome-1' }, { closest: () => form }));
  assert.match(form.body.innerHTML, /<textarea[^>]*id="auto-outcome-0-when"[^>]*>Approve when the project exists\.<\/textarea>/);
  // The reply instruction is a separate suggestion, keyed by its own kind.
  assert.match(form.body.innerHTML, /<textarea[^>]*id="auto-outcome-0-reply"[^>]*>Say approved\.<\/textarea>/, 'the reply instruction is untouched');
});

test('keep_mine_dismisses', async () => {
  const h = await openedEditor({ answers: { automation_help_write: { text: 'Suggested rewrite.' } } });
  const form = editorForm({ 'auto-prompt': 'my own words' });
  await h.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form }));
  assert.match(form.body.innerHTML, /Suggested rewrite\./);
  await h.ctl.handle('automation-help-keep', control({ kind: 'prompt' }, { closest: () => form }));
  const html = form.body.innerHTML;
  assert.doesNotMatch(html, /Suggested rewrite\./, 'Keep mine dismisses the suggestion');
  assert.match(html, /<textarea[^>]*id="auto-prompt"[^>]*>my own words<\/textarea>/, 'the text is unchanged');
});

test('only_one_help_run_per_editor', async () => {
  let resolveFirst;
  const h = await openedEditor({ answers: { automation_help_write: () => new Promise(resolve => { resolveFirst = resolve; }) } });
  const form = editorForm({ 'auto-prompt': 'draft text' });
  const first = h.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form }));
  await settle();
  // A second Help call (even on a different field) while one is in flight does nothing.
  await h.ctl.handle('automation-help', control({ kind: 'outcomeWhen', outcome: 'outcome-1' }, { closest: () => form }));
  assert.equal(h.calls.query.filter(([op]) => op === 'automation_help_write').length, 1, 'no second run started');
  resolveFirst({ text: 'Suggested text.' });
  await first;
  assert.match(form.body.innerHTML, /Suggested text\./, "the first run's own result still lands");
});

test('help_failure_leaves_text_with_inline_message', async () => {
  const reason = 'Claude returned an answer that could not be used.';
  const h = await openedEditor({ answers: { automation_help_write: failure('invalid_output', reason) } });
  const form = editorForm({ 'auto-prompt': 'my own words' });
  await h.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form }));
  const html = form.body.innerHTML;
  assert.match(html, new RegExp(reason.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')), 'the failure reason shows inline');
  assert.match(html, /<textarea[^>]*id="auto-prompt"[^>]*>my own words<\/textarea>/, 'the text is left alone');
  assert.doesNotMatch(html, /data-action="automation-help-accept"/, 'nothing to accept');
});

test('accepted_prompt_is_trimmed_to_4000', async () => {
  const longText = 'x'.repeat(4010);
  const h = await openedEditor({ answers: { automation_help_write: { text: longText } } });
  const form = editorForm({ 'auto-prompt': 'short' });
  await h.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form }));
  await h.ctl.handle('automation-help-accept', control({ kind: 'prompt' }, { closest: () => form }));
  const match = /<textarea[^>]*id="auto-prompt"[^>]*>([\s\S]*?)<\/textarea>/.exec(form.body.innerHTML);
  assert.equal(match[1].length, 4000, 'never over the 4,000-character cap Save enforces');
});

test('help_and_accept_in_a_step_and_a_menu_item_folds_its_menu', async () => {
  // Steps are sections now, not <details>: a control in one has no fold to close.
  const h = await openedEditor({ answers: { automation_help_write: { text: 'Suggested rewrite.' } } });
  const form = editorForm({ 'auto-prompt': 'my own words' });
  const inStep = dataset => control(dataset, { closest: sel => (sel === 'form' ? form : null) });
  await h.ctl.handle('automation-help', inStep({ kind: 'prompt' }));
  await h.ctl.handle('automation-help-accept', inStep({ kind: 'prompt' }));
  assert.match(form.body.innerHTML, /<textarea[^>]*id="auto-prompt"[^>]*>Suggested rewrite\.<\/textarea>/);
  // A ⋯ menu still closes when one of its items is chosen.
  const menu = { open: true, classList: { contains: () => false }, removeAttribute(name) { if (name === 'open') this.open = false; } };
  await h.ctl.handle('automation-help-keep', control({ kind: 'prompt' }, { closest: sel => (sel === 'form' ? form : sel.startsWith('details') ? menu : null) }));
  assert.equal(menu.open, false);
  // A step fold is not spared; only More options (`.ws-auto-more`) is.
  const fold = { open: true, classList: { contains: c => c === 'ws-auto-step' }, removeAttribute(name) { if (name === 'open') this.open = false; } };
  await h.ctl.handle('automation-form', control({}, { closest: sel => (sel === 'form' ? form : sel.startsWith('details') ? fold : null) }));
  assert.equal(fold.open, false);
});

test('suggestion_discarded_on_rebuild', async () => {
  // Build clears any open (landed) suggestion.
  const h = await openedEditor({ answers: { automation_help_write: { text: 'Suggested rewrite.' }, automation_describe: describeFixture() } });
  const form = editorForm({ 'auto-describe': 'Budget requests sent to me', 'auto-prompt': 'approve budget requests' });
  await h.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form }));
  assert.match(form.body.innerHTML, /Suggested rewrite\./);
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  assert.doesNotMatch(form.body.innerHTML, /Suggested rewrite\./, 'Build clears any open suggestion');

  // While Help runs, Build waits: it starts nothing.
  let resolveHelp;
  const h2 = await openedEditor({ answers: { automation_help_write: () => new Promise(resolve => { resolveHelp = resolve; }), automation_describe: describeFixture() } });
  const form2 = editorForm({ 'auto-describe': 'x', 'auto-prompt': 'approve' });
  const help = h2.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form2 }));
  await settle();
  await h2.ctl.handle('automation-build', control({}, { closest: () => form2 }));
  assert.ok(!h2.calls.query.some(([op]) => op === 'automation_describe'));
  resolveHelp({ text: 'In time.' });
  await help;
  assert.match(form2.body.innerHTML, /In time\./);
});

test('build and help ask which Claude to use when automations have none, whatever the draft names', async () => {
  const asked = [];
  const ai = { status: 'ready', ...aiStatus('both') };
  ai.settings = { ...ai.settings, defaultProfile: null, routes: {} };
  const h = await openedEditor({ ai, ensure: async () => { asked.push(1); return null; }, answers: { automation_describe: describeFixture(), automation_help_write: { text: 'x' } } });
  const form = editorForm({ 'auto-describe': 'x', 'auto-prompt': 'approve', 'auto-profile': ai.profiles[0].id });
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  await h.ctl.handle('automation-help', control({ kind: 'prompt' }, { closest: () => form }));
  assert.equal(asked.length, 2);
  assert.ok(!h.calls.query.some(([op]) => op.startsWith('automation_')), 'cancelled: nothing ran');
});

test('a redraw while a run is busy keeps the fields the disabled form does not hold', async () => {
  let resolveBuild;
  const h = await openedEditor({ answers: { automation_describe: () => new Promise(resolve => { resolveBuild = resolve; }) } });
  const form = editorForm({ 'auto-describe': 'x', 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': 'ann@example.test', 'auto-prompt': 'Keep me.' });
  const pending = h.ctl.handle('automation-build', control({}, { closest: () => form }));
  await settle();
  for (const key of [...form.keys()]) form.delete(key);
  await h.ctl.handle('automation-select-step', control({ step: 'match' }, { closest: () => form }));
  assert.match(form.body.innerHTML, /value="ann@example\.test"/);
  assert.match(form.body.innerHTML, /Keep me\./);
  resolveBuild(describeFixture());
  await pending;
});

test('checks that could not be loaded are said so, and a saved one is not called unavailable', async () => {
  const { ctl, calls, snapshot } = hubHarness({ request: async () => { throw failure('internal', 'not ready'); } });
  const rec = snapshot.records.find(r => r.kind === 'automation' && r.id === 'auto-brief');
  Object.assign(rec.data, { trigger: { kind: 'event', event: 'mail_from', senders: ['ann@example.test'] }, outcomes: [{ id: 'approve', name: 'Approve', when: 'x', replyInstruction: 'y', sendMode: 'ask_approval' }], checks: [{ plugin: 'projects', id: 'exists' }] });
  await ctl.handle('automation-edit', control({ id: 'auto-brief' }));
  Object.assign(ctl.editor(), { view: 'steps', blank: false });
  const { body } = calls.modals[0];
  assert.match(body, /checks could not be loaded/);
  assert.doesNotMatch(body, /\(unavailable\)|No approved plugin offers/);
});

test('removing an outcome moves Build’s hints with the outcomes that stay', async () => {
  const h = await openedEditor();
  const mark = (index, hint) => ({ field: 'outcomes', index, part: 'mention', hint });
  h.ctl.editor().unresolved = [mark(0, 'first'), mark(1, 'second'), mark(2, 'third'), { field: 'senders', index: 1, hint: 'sender' }];
  const form = editorForm({
    'auto-family': 'message', 'auto-event-message': 'mail_from',
    'auto-outcome-0-id': 'o1', 'auto-outcome-0-name': 'A', 'auto-outcome-1-id': 'o2', 'auto-outcome-1-name': 'B', 'auto-outcome-2-id': 'o3', 'auto-outcome-2-name': 'C',
  });
  await h.ctl.handle('automation-remove-outcome', control({ index: '1' }, { closest: () => form }));
  assert.deepEqual(h.ctl.editor().unresolved.map(u => [u.field, u.index, u.hint]), [['outcomes', 0, 'first'], ['outcomes', 1, 'third'], ['senders', 1, 'sender']]);
});

test('save_is_refused_while_a_run_is_busy', async () => {
  let resolveBuild;
  const { ctl, calls } = hubHarness({ answers: { automation_describe: () => new Promise(resolve => { resolveBuild = resolve; }) } });
  await ctl.handle('automation-new', control());
  const [modal] = calls.modals;
  const form = editorForm({ 'auto-describe': 'Budget requests' });
  const pending = ctl.handle('automation-build', control({}, { closest: () => form }));
  await settle();
  const f = fields => { const d = new FormData(); for (const [k, v] of Object.entries(fields)) d.append(k, v); return d; };
  const result = await modal.onSubmit(f({ 'auto-name': 'Morning brief', 'auto-prompt': 'Summarize overnight.' }));
  assert.equal(result, false, 'Save is refused while a Build (or Help) run is in flight');
  assert.equal(calls.mutate.length, 0, 'nothing saved');
  resolveBuild(describeFixture());
  await pending;
});

/** The steps the rail lists, Describe the flow left out. */
const railSteps = html => [...html.matchAll(/<button\b[^>]*\brole="option"[^>]*\bdata-step="([a-z]+)"/g)].map(m => m[1]).filter(k => k !== 'describe');
const inputTag = (html, name) => html.match(new RegExp(`<input\\b[^>]*name="${name}"[^>]*>`))?.[0] || '';

test('build_keeps_saved_workflow_fields_when_the_draft_does_not_convert', async () => {
  const h = await openedEditor({ answers: { automation_describe: describeFixture() } });
  const form = editorForm({
    'auto-id': 'auto-9', 'auto-enabled': 'true', 'auto-cap': 'abc', 'auto-template': 'budget',
    'auto-ref-dir': '/ref', 'auto-describe': 'Budget requests',
  });
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  const [, payload] = h.calls.query.find(([op]) => op === 'automation_describe');
  assert.equal(payload.current, undefined, 'an invalid cost cap does not convert');
  const html = form.body.innerHTML;
  assert.match(inputTag(html, 'auto-id'), /value="auto-9"/, 'the saved id survives, so Save does not duplicate');
  assert.match(inputTag(html, 'auto-enabled'), /value="true"/);
  assert.match(inputTag(html, 'auto-template'), /value="budget"/);
  assert.match(inputTag(html, 'auto-ref-dir'), /value="\/ref"/);
  assert.match(inputTag(html, 'auto-cap'), /value="abc"/, 'the cost cap as typed');
  assert.match(form.head.innerHTML, /value="Budget requests"/, 'the built subset still fills the form');
});

test('build_replaces_steps_added_but_unused', async () => {
  const built = describeFixture();
  built.automation.read = {};
  const h = await openedEditor({ answers: { automation_describe: built } });
  const form = editorForm({ 'auto-describe': 'Budget requests' });
  await h.ctl.handle('automation-add-step', control({ step: 'read' }, { closest: () => form }));
  assert.ok(railSteps(form.body.innerHTML).includes('read'), 'added: shown');
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  assert.ok(!railSteps(form.body.innerHTML).includes('read'), 'a Build that does not read hides Read again');
});

test('pipeline_actions_add_a_step_and_add_or_remove_an_outcome', async () => {
  const h = await openedEditor();
  const mail = { 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test' };
  const form = editorForm({ ...mail, 'auto-describe': '' });
  await h.ctl.handle('automation-add-step', control({ step: 'check' }, { closest: () => form }));
  assert.ok(railSteps(form.body.innerHTML).includes('check'), 'Check is shown');

  const two = editorForm({
    ...mail,
    'auto-outcome-0-id': 'outcome-1', 'auto-outcome-0-name': 'First',
    'auto-outcome-1-id': 'outcome-2', 'auto-outcome-1-name': 'Second',
  });
  await h.ctl.handle('automation-remove-outcome', control({ index: '0' }, { closest: () => two }));
  let html = two.body.innerHTML;
  assert.match(inputTag(html, 'auto-outcome-0-id'), /value="outcome-2"/, 'the second card remains, now first');
  assert.match(inputTag(html, 'auto-outcome-0-name'), /value="Second"/);
  assert.equal(inputTag(html, 'auto-outcome-1-id'), '', 'one card left');

  const one = editorForm({ ...mail, 'auto-outcome-0-id': 'outcome-1', 'auto-outcome-0-name': 'First' });
  await h.ctl.handle('automation-add-outcome', control({}, { closest: () => one }));
  html = one.body.innerHTML;
  assert.match(inputTag(html, 'auto-outcome-1-id'), /value="outcome-2"/, 'a new card with a fresh id');
});

test('the flow editor refresh reloads the channel list with sources_more and draws the new channels', async () => {
  let refused = false;
  const h = hubHarness({ request: async () => listChecksFixture(), onMutate: (op) => {
    if (op !== 'sources_more') return {};
    if (refused) throw failure('permission_required', 'Enable Teams channel read access first.');
    // Like native: the next snapshot carries the refreshed catalog.
    h.snapshot.records.find(r => r.kind === 'catalog' && r.id === 'channels').data.values.push({ id: 'team-new:chan-new', teamId: 'team-new', channelId: 'chan-new', teamName: 'Newcomers', channelName: 'Welcome' });
    return {};
  } });
  await h.ctl.handle('automation-new', control());
  const form = editorForm({ 'auto-family': 'message', 'auto-event-message': 'channel_message', 'auto-channel': 'team-eng:chan-release' });
  await h.ctl.handle('automation-channels-refresh', control({}, { closest: () => form }));
  assert.deepEqual(h.calls.mutate.at(-1), ['sources_more', { kind: 'channels' }]);
  assert.match(form.body.innerHTML, /name="auto-channel"[^>]*value="team-new:chan-new"/);
  assert.match(form.body.innerHTML, /name="auto-channel"[^>]*value="team-eng:chan-release"[^>]*checked/);
  // A refusal is shown in the editor with its access button, and the editor is drawn again.
  refused = true;
  await h.ctl.handle('automation-channels-refresh', control({}, { closest: () => form }));
  assert.match(form.body.innerHTML, /Enable Teams channel read access first\.[^]*data-cap="channels"/);
});

test('adding and removing a name rule redraws the editor, and typing updates its match preview', async () => {
  const h = await openedEditor();
  const base = { 'auto-family': 'message', 'auto-event-message': 'channel_message' };
  const form = editorForm(base);
  await h.ctl.handle('automation-channel-rule-add', control({}, { closest: () => form }));
  assert.match(form.body.innerHTML, /name="auto-rule-0-match"/);
  const two = editorForm({ ...base, 'auto-rule-0-match': 'contains', 'auto-rule-0-text': 'a', 'auto-rule-1-match': 'is', 'auto-rule-1-text': 'Design', 'auto-rule-1-team': 'team-eng' });
  await h.ctl.handle('automation-channel-rule-remove', control({ index: '0' }, { closest: () => two }));
  assert.match(two.body.innerHTML, /name="auto-rule-0-text"[^>]*value="Design"/);
  assert.doesNotMatch(two.body.innerHTML, /name="auto-rule-1-match"/);
  // Typing the rule's text redraws only its preview.
  const preview = { innerHTML: '' };
  const typed = editorForm({ ...base, 'auto-rule-0-match': 'starts_with', 'auto-rule-0-text': 'des', 'auto-rule-0-team': 'team-eng' });
  typed.querySelector = sel => (sel === '[data-rule-preview="0"]' ? preview : null);
  assert.equal(h.ctl.input({ dataset: { channelRule: '0' }, closest: () => typed }), true);
  assert.match(preview.innerHTML, /Engineering · #Design/);
  assert.doesNotMatch(preview.innerHTML, /Release/);
});

test('saving a flow re-reads the refusal: channel picks, name rules and read picks go, the rest stays; a cleared refusal removes nothing', async () => {
  const event = {
    ...draftFromAutomation(automationContract().automation.event.data),
    family: 'message', events: { message: 'channel_message' }, channels: ['team-eng:chan-release'], channelPatterns: [{ teams: ['team-eng'], match: 'contains', text: 'rel' }],
    readChannels: ['team-eng:chan-general'], chats: ['chat:chat-jordan'], keywords: 'urgent',
  };
  const h = hubHarness({ onMutate: (_op, data) => ({ record: { id: 'auto-7', data } }) });
  // The editor opened before the refusal: save reads the connection as it is now.
  h.snapshot.connection = { ...h.snapshot.connection, refused: ['channels'] };
  const kept = await h.ctl.save(event);
  const t = h.calls.mutate.at(-1)[1];
  assert.equal(t.trigger.event, 'channel_message');
  assert.equal('channels' in t.trigger, false);
  assert.equal('channelPatterns' in t.trigger, false);
  assert.equal('channels' in (t.read || {}), false);
  assert.deepEqual(t.trigger.keywords, ['urgent'], 'the rest of the flow stays');
  assert.deepEqual(t.read.chats, ['chat:chat-jordan']);
  // An emptied channel selector would cover every channel once access returns: the flow is saved off.
  assert.equal(t.enabled, false, 'a channel trigger whose channels all went is saved off');
  assert.ok(kept.record);
  // The refusal cleared: nothing is removed.
  h.snapshot.connection = { ...h.snapshot.connection, refused: [] };
  await h.ctl.save(event);
  const u = h.calls.mutate.at(-1)[1];
  assert.deepEqual(u.trigger.channels, ['team-eng:chan-release']);
  assert.equal(u.trigger.channelPatterns.length, 1);
  assert.deepEqual(u.read.channels, ['team-eng:chan-general']);
  assert.equal(u.enabled, event.enabled, 'a cleared refusal leaves the switch as it was');
  // A refusal that removes only the Read item's channels leaves a mail trigger as it was.
  h.snapshot.connection = { ...h.snapshot.connection, refused: ['channels'] };
  await h.ctl.save({ ...event, events: { message: 'mail_from' }, channels: [], channelPatterns: [], enabled: true });
  assert.equal(h.calls.mutate.at(-1)[1].enabled, true);
});

test('the contract records carry channel picks, name rules, read channels and the channel refusal', async () => {
  const { channelsRefused } = await import('../workspace/channel-picker.js');
  const channel = automationContract().automation.channel.data;
  const d = draftFromAutomation(channel);
  assert.deepEqual(d.channels, channel.trigger.channels);
  assert.equal(d.channelPatterns.length, channel.trigger.channelPatterns.length);
  assert.deepEqual(d.channelPatterns[0], channel.trigger.channelPatterns[0]);
  assert.deepEqual(d.readChannels, channel.read.channels);
  const changes = JSON.parse(readFileSync(new URL('./fixtures/contract/changes-since.json', import.meta.url), 'utf8'));
  assert.equal(channelsRefused(changes.after.snapshot), true, 'native sends connection.refused');
});

test('the flow editor draws the refusal notice from the connection', async () => {
  const h = hubHarness({ request: async () => listChecksFixture() });
  h.snapshot.connection = { ...h.snapshot.connection, refused: ['channels'] };
  await h.ctl.handle('automation-new', control());
  const form = editorForm({ 'auto-family': 'message', 'auto-event-message': 'channel_message', 'auto-channel': 'team-eng:chan-release' });
  await h.ctl.handle('automation-channels-refresh', control({}, { closest: () => form }));
  assert.match(form.body.innerHTML, /Channel flows can(&#39;|')t run here/);
  assert.match(form.body.innerHTML, /Engineering · #Release/);
});

test('track_step_actions_add_it_a_stage_and_take_it_away', async () => {
  const h = await openedEditor();
  const mail = { 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test' };
  const form = editorForm({ ...mail, 'auto-describe': '' });
  await h.ctl.handle('automation-add-step', control({ step: 'track' }, { closest: () => form }));
  assert.ok(railSteps(form.body.innerHTML).includes('track'), 'Track is shown');
  assert.match(inputTag(form.body.innerHTML, 'auto-track-on'), /value="1"/);
  // One more stage with a fresh id; one taken away; then the whole step.
  const three = editorForm({ ...mail, 'auto-track-on': '1',
    'auto-track-stage-0-id': 'a', 'auto-track-stage-0-label': 'A', 'auto-track-stage-0-kind': 'needs_us',
    'auto-track-stage-1-id': 'b', 'auto-track-stage-1-label': 'B', 'auto-track-stage-1-kind': 'done' });
  await h.ctl.handle('automation-add-stage', control({}, { closest: () => three }));
  assert.match(inputTag(three.body.innerHTML, 'auto-track-stage-2-id'), /value="stage-3"/);
  // A stage moved down, then up: the ids travel with their rows (the fake form keeps A, B).
  await h.ctl.handle('automation-stage-down', control({ index: '0' }, { closest: () => three }));
  assert.match(inputTag(three.body.innerHTML, 'auto-track-stage-0-id'), /value="b"/);
  assert.match(inputTag(three.body.innerHTML, 'auto-track-stage-1-id'), /value="a"/);
  await h.ctl.handle('automation-stage-up', control({ index: '1' }, { closest: () => three }));
  assert.match(inputTag(three.body.innerHTML, 'auto-track-stage-0-id'), /value="b"/);
  await h.ctl.handle('automation-stage-up', control({ index: '0' }, { closest: () => three }));
  assert.match(inputTag(three.body.innerHTML, 'auto-track-stage-0-id'), /value="a"/, 'the first stage stays first');
  await h.ctl.handle('automation-remove-stage', control({ index: '0' }, { closest: () => three }));
  assert.match(inputTag(three.body.innerHTML, 'auto-track-stage-0-id'), /value="b"/);
  assert.equal(inputTag(three.body.innerHTML, 'auto-track-stage-2-id'), '');
  await h.ctl.handle('automation-remove-track', control({}, { closest: () => three }));
  assert.equal(inputTag(three.body.innerHTML, 'auto-track-on'), '', 'the step is gone');
  assert.doesNotMatch(three.body.innerHTML, /id="auto-step-track"/);
});

test('build_keeps_the_track_and_offers_teams_people', async () => {
  const built = describeFixture();
  built.teamsPeople = [{ name: 'Ann Lee', userId: 'u-ann' }];
  built.automation = { ...built.automation, trigger: { kind: 'event', event: 'chat_from', senders: ['Ann Lee'], keywords: [], scope: 'dm' } };
  const h = await openedEditor({ answers: { automation_describe: built } });
  const mail = { 'auto-family': 'message', 'auto-event-message': 'chat_from', 'auto-senders': 'Ann Lee', 'auto-describe': 'Track Ann', 'auto-track-on': '1',
    'auto-track-stage-0-id': 'a', 'auto-track-stage-0-label': 'A', 'auto-track-stage-0-kind': 'needs_us',
    'auto-track-stage-1-id': 'b', 'auto-track-stage-1-label': 'B', 'auto-track-stage-1-kind': 'done' };
  const form = editorForm(mail);
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  const [, payload] = h.calls.query.find(([op]) => op === 'automation_describe');
  assert.equal(payload.current.track.stages.length, 2, 'the track goes to Build as it is');
  const html = form.body.innerHTML;
  assert.match(inputTag(html, 'auto-track-stage-1-id'), /value="b"/, 'Build never touches the track');
  assert.match(html, /name="auto-track-our"[^>]*value="[^"]*u-ann/, 'the Teams sender Build saw is offered');
});

const baseTemplateFixture = () => JSON.parse(readFileSync(new URL('./fixtures/contract/automation-describe-base-template.json', import.meta.url), 'utf8'));

const savedSet = () => ({ record: { id: 'set-budget' }, created: true });

test('build_over_a_base_template_takes_track_and_a_new_flows_template_from_the_result', async () => {
  const h = await openedEditor({ answers: { automation_describe: baseTemplateFixture() }, onMutate: savedSet });
  const form = editorForm({ 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test', 'auto-describe': 'Budget requests', 'auto-track-on': '1',
    'auto-track-stage-0-id': 'a', 'auto-track-stage-0-label': 'A', 'auto-track-stage-0-kind': 'needs_us',
    'auto-track-stage-1-id': 'b', 'auto-track-stage-1-label': 'B', 'auto-track-stage-1-kind': 'done' });
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  const html = form.body.innerHTML;
  assert.match(inputTag(html, 'auto-track-stage-1-id'), /value="waiting-operator"/, 'native laid the template’s Track under the answer');
  assert.equal(inputTag(html, 'auto-track-stage-4-id'), '');
  assert.match(inputTag(html, 'auto-template'), /value="budget-requests"/, 'a new flow takes the template');

  // Without baseTemplate, the form's own Track stays (the restore list).
  const plain = baseTemplateFixture();
  delete plain.baseTemplate;
  const h2 = await openedEditor({ answers: { automation_describe: plain } });
  const form2 = editorForm({ 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test', 'auto-describe': 'Budget requests', 'auto-track-on': '1',
    'auto-track-stage-0-id': 'a', 'auto-track-stage-0-label': 'A', 'auto-track-stage-0-kind': 'needs_us',
    'auto-track-stage-1-id': 'b', 'auto-track-stage-1-label': 'B', 'auto-track-stage-1-kind': 'done' });
  await h2.ctl.handle('automation-build', control({}, { closest: () => form2 }));
  assert.match(inputTag(form2.body.innerHTML, 'auto-track-stage-1-id'), /value="b"/);
});

test('build_over_budget_requests_saves_and_attaches_the_templates_check_set', async () => {
  const h = await openedEditor({ answers: { automation_describe: baseTemplateFixture() }, onMutate: savedSet });
  const form = editorForm({ 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test', 'auto-describe': 'Budget requests' });
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  const template = WORKFLOW_TEMPLATES.find(t => t.id === 'budget-requests');
  assert.deepEqual(h.calls.mutate, [['check_set_save', { ...template.checkSet, reuseByName: true }]], 'the named set, found by name as opening the template does');
  assert.match(form.body.innerHTML, /name="auto-lib-0-set"[\s\S]*value="set-budget"/, 'the built flow runs the set');

  // A form that already uses the set keeps one reference.
  const h2 = await openedEditor({ answers: { automation_describe: () => { const r = baseTemplateFixture(); r.automation.libraryChecks = [{ set: 'set-budget' }]; return r; } }, onMutate: savedSet });
  const form2 = editorForm({ 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test', 'auto-describe': 'Budget requests' });
  await h2.ctl.handle('automation-build', control({}, { closest: () => form2 }));
  assert.doesNotMatch(form2.body.innerHTML, /name="auto-lib-1-set"/);
});

test('build_over_morning_briefing_links_its_placeholder_flow_sections', async () => {
  const snapshot = snapshotOf();
  const rec = structuredClone(snapshot.records.find(r => r.kind === 'automation'));
  snapshot.records.push({ ...rec, id: 'f-budget', data: { ...rec.data, id: 'f-budget', templateId: 'budget-requests' } });
  const built = baseTemplateFixture();
  built.baseTemplate = 'morning-briefing';
  built.automation = { ...built.automation, trigger: { kind: 'schedule', days: [1], time: '08:00' }, outcomes: [], checks: [], track: undefined, templateId: 'morning-briefing',
    read: {}, briefing: { sections: [
      { id: 's1', title: 'Critical', source: { flow: 'budget-requests' } },
      { id: 's2', title: 'Clients', source: { flow: 'client-support' } },
      { id: 's3', title: 'Mine', source: { flow: 'auto-real' } },
    ] } };
  const h = hubHarness({ snapshot, answers: { automation_describe: built }, request: async () => listChecksFixture() });
  await h.ctl.handle('automation-new', control());
  const form = editorForm({ 'auto-describe': 'Morning briefing' });
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  const html = form.body.innerHTML;
  assert.match(html, /name="auto-brief-0-source"[\s\S]*?<option value="flow:f-budget" selected/, 'the one saved flow of that template');
  assert.match(html, /name="auto-brief-1-source"[\s\S]*?<option value="flow:" selected/, 'none saved: the editor asks');
  assert.doesNotMatch(html, /value="flow:budget-requests" selected/, 'a template id is never kept as a flow id');
});

// ---------------------------------------------------------------- saved check sets (flow-blocks-relevance task 10)

const FINANCE = { name: 'Finance', checks: [{ id: 'cc', name: 'Cost center', kind: 'field', label: 'Cost center' }] };
const setRecord = (id, data) => ({ id, kind: 'check_set', connectionId: null, workspaceId: 'personal', source: 'local', revision: 'v1', updatedAt: 1, data });

test('copy_and_change_detaches_inline', async () => {
  const snapshot = snapshotOf();
  snapshot.records.push(setRecord('set-1', FINANCE));
  const rec = snapshot.records.find(r => r.kind === 'automation' && r.id === 'auto-brief');
  rec.data.libraryChecks = [{ set: 'set-1' }];
  const { ctl, calls } = hubHarness({ snapshot });
  await ctl.handle('automation-edit', control({ id: 'auto-brief' }));
  assert.match(calls.modals[0].body, /name="auto-lib-0-set"/, 'the workflow references the set');
  assert.match(calls.modals[0].body, /Used by[^<]*Morning brief/i, 'the set lists the workflows that use it');
  const form = editorForm({ 'auto-name': 'Morning brief', 'auto-lib-0-kind': 'set', 'auto-lib-0-set': 'set-1' });
  await ctl.handle('automation-copy-set', control({ index: '0' }, { closest: () => form }));
  const html = form.body.innerHTML;
  assert.doesNotMatch(html, /name="auto-lib-0-set"/, 'no longer a reference');
  assert.match(html, /name="auto-lib-0-kind"[^>]*>[\s\S]*value="field" selected/, 'now an inline required-field check');
  assert.match(html, /name="auto-lib-0-label"[^>]*value="Cost center"/, 'with the set\'s settings');
  assert.deepEqual(calls.mutate, [], 'the set itself is untouched');
});

test('template_creates_named_set_on_first_use_or_reuses_existing', async () => {
  const template = { id: 'invoice-check', name: 'Invoice check', description: 'x', iconName: 'sliders', checkSet: FINANCE, automation: { name: 'Invoice check', trigger: { kind: 'schedule', days: [1], time: '09:00' }, prompt: '', deliver: { today: true } } };
  WORKFLOW_TEMPLATES.push(template);
  try {
    const { ctl, calls } = hubHarness({ onMutate: () => ({ record: { id: 'set-new' }, created: true }) });
    await ctl.handle('automation-template', control({ id: 'invoice-check' }));
    assert.deepEqual(calls.mutate, [['check_set_save', { ...FINANCE, reuseByName: true }]], 'the named set is asked for by name; native reuses one that exists');
    assert.match(calls.modals[0].body, /name="auto-lib-0-set"[\s\S]*value="set-new"/, 'the new workflow references the set');
    // A failed save opens no editor.
    const failing = hubHarness({ onMutate: () => { throw failure('validation', 'No.', 'name'); } });
    await assert.rejects(failing.ctl.handle('automation-template', control({ id: 'invoice-check' })));
    assert.equal(failing.calls.modals.length, 0);
  } finally {
    WORKFLOW_TEMPLATES.pop();
  }
});

test('deleting a set goes through check_set_delete, and an in-use refusal reaches the user', async () => {
  const snapshot = snapshotOf();
  snapshot.records.push(setRecord('set-1', FINANCE));
  const { ctl, calls } = hubHarness({ snapshot, onMutate: () => { throw failure('validation', 'This set is used by "Morning brief". Remove it there first.', 'id'); } });
  await ctl.handle('automation-delete-set', control({ id: 'set-1' }));
  await assert.rejects(calls.confirms[0].onConfirm(), /used by/);
  assert.deepEqual(calls.mutate, [['check_set_delete', { id: 'set-1' }]]);
  assert.ok(REBASE_SAFE.has('check_set_save') && REBASE_SAFE.has('check_set_delete'));
});

// ---------------------------------------------------------------- review fixes (flow-blocks-relevance)

const PACK = { discoveredVaults: ['/vaults/notes', '/vaults/team'], mode: 'knowledge_vault', primaryAvailable: true, root: '/vaults/team' };
const folderTag = (html, path) => (html.match(new RegExp(`<input[^>]*name="auto-knowledge-folder"[^>]*value="${path}"[^>]*>`)) || [])[0];

test('the editor reads the Knowledge folders from skill_pack_status, and a saved vault read shows as its pick', async () => {
  const snapshot = snapshotOf();
  const rec = snapshot.records.find(r => r.kind === 'automation' && r.id === 'auto-brief');
  rec.data.read = { ...rec.data.read, knowledgeVault: true };
  const { ctl, calls } = hubHarness({ snapshot, answers: { skill_pack_status: PACK } });
  await ctl.handle('automation-edit', control({ id: 'auto-brief' }));
  assert.ok(calls.query.some(([op]) => op === 'skill_pack_status'), 'the pack is read before the editor opens');
  const html = calls.modals[0].body;
  for (const path of PACK.discoveredVaults) assert.ok(folderTag(html, path), `${path} is offered`);
  assert.match(folderTag(html, '/vaults/team'), /\bchecked\b/, 'the Twin vault is the checked pick');
  assert.doesNotMatch(folderTag(html, '/vaults/notes'), /\bchecked\b/);
  assert.doesNotMatch(html, /still in use/, "the vault read is shown as its pick, not as the old read");
});

test('Build offers the granted Knowledge folders to automation_describe', async () => {
  const h = await openedEditor({ answers: { automation_describe: describeFixture(), skill_pack_status: PACK } });
  const form = editorForm({ 'auto-describe': 'Read my notes and plan the day.' });
  await h.ctl.handle('automation-build', control({}, { closest: () => form }));
  const [, payload] = h.calls.query.find(([op]) => op === 'automation_describe');
  assert.deepEqual(payload.knowledgeFolders, PACK.discoveredVaults);
});

test('save_set_from_the_editor_names_the_inline_checks_and_references_the_set', async () => {
  const { ctl, calls } = hubHarness({ onMutate: () => ({ record: { id: 'set-new' }, created: true }) });
  await ctl.handle('automation-new', control());
  const form = editorForm({
    'auto-name': 'Invoices', 'auto-lib-0-kind': 'field', 'auto-lib-0-id': 'cc', 'auto-lib-0-name': 'Cost center', 'auto-lib-0-label': 'Cost center',
    'auto-lib-set-name': 'Finance',
  });
  await ctl.handle('automation-save-set', control({}, { closest: () => form }));
  assert.deepEqual(calls.mutate, [['check_set_save', FINANCE]]);
  const html = form.body.innerHTML;
  assert.match(html, /name="auto-lib-0-set"[\s\S]*value="set-new"/, 'the workflow now references the set');
  assert.doesNotMatch(html, /name="auto-lib-0-label"/, 'the inline check moved into the set');
  assert.ok(calls.toasts.some(([, tone]) => tone === 'success'));
});

test('edit_set_shows_its_users_and_saves_the_change_under_the_same_id', async () => {
  const snapshot = snapshotOf();
  snapshot.records.push(setRecord('set-1', FINANCE));
  const rec = snapshot.records.find(r => r.kind === 'automation' && r.id === 'auto-brief');
  rec.data.libraryChecks = [{ set: 'set-1' }];
  const { ctl, calls } = hubHarness({ snapshot, onMutate: () => ({ record: { id: 'set-1' }, created: false }) });
  await ctl.handle('automation-edit', control({ id: 'auto-brief' }));
  assert.match(calls.modals[0].body, /data-action="automation-edit-set"/, 'a saved set can be edited');
  const form = editorForm({ 'auto-name': 'Morning brief', 'auto-lib-0-kind': 'set', 'auto-lib-0-set': 'set-1' });
  await ctl.handle('automation-edit-set', control({ index: '0' }, { closest: () => form }));
  let html = form.body.innerHTML;
  assert.match(html, /name="auto-lib-0-label"[^>]*value="Cost center"/, 'its checks are open to change');
  assert.match(html, /Save changes to the set/);
  assert.match(html, /Used by[^<]*Morning brief/i, 'changing the set shows who uses it');
  assert.match(html, /name="auto-lib-set-name"[^>]*value="Finance"/);
  const changed = editorForm({
    'auto-name': 'Morning brief', 'auto-lib-0-kind': 'field', 'auto-lib-0-id': 'cc', 'auto-lib-0-name': 'Cost centre', 'auto-lib-0-label': 'Cost center',
    'auto-lib-set-name': 'Finance',
  });
  await ctl.handle('automation-save-set', control({}, { closest: () => changed }));
  assert.deepEqual(calls.mutate, [['check_set_save', { id: 'set-1', name: 'Finance', checks: [{ ...FINANCE.checks[0], name: 'Cost centre' }] }]]);
  html = changed.body.innerHTML;
  assert.match(html, /name="auto-lib-0-set"[\s\S]*value="set-1"/);
  assert.doesNotMatch(html, /Save changes to the set/, 'the edit is done');
});

test('opening Morning briefing links each flow section to the one saved flow of its template', async () => {
  const saved = (id, templateId, enabled = true) => {
    const rec = structuredClone(snapshotOf().records.find(r => r.kind === 'automation'));
    return { ...rec, id, data: { ...rec.data, id, templateId, enabled } };
  };
  const open = async records => {
    const snapshot = snapshotOf();
    snapshot.records.push(...records);
    const { ctl, calls } = hubHarness({ snapshot });
    await ctl.handle('automation-template', control({ id: 'morning-briefing' }));
    return calls.modals[0].body;
  };
  const one = await open([saved('f-budget', 'budget-requests'), saved('f-client', 'client-support'), saved('f-rel', 'relevant-only')]);
  assert.match(one, /name="auto-brief-0-source"[\s\S]*?<option value="flow:f-budget" selected/);
  assert.match(one, /<option value="flow:f-client" selected/);
  assert.match(one, /<option value="flow:f-rel" selected/);
  assert.doesNotMatch(one, /value="flow:" selected/);
  // Two of one template and none of another: the editor asks, nothing is guessed.
  const asks = await open([saved('f-b1', 'budget-requests'), saved('f-b2', 'budget-requests')]);
  assert.match(asks, /value="flow:" selected/);
  assert.doesNotMatch(asks, /<option value="flow:f-b1" selected/);
  assert.equal((asks.match(/value="flow:" selected/g) || []).length, 3, 'all three ask');
});

// ---------------------------------------------------------------- the panel: selection through the redraw (workflow-editor-ux task 5)

/** The step sections a redraw left visible. */
const visibleSteps = html => [...html.matchAll(/<section\b[^>]*\bclass="ws-auto-step"[^>]*>/g)].filter(([tag]) => !/\shidden(\s|>)/.test(tag)).map(([tag]) => tag.match(/data-step="([a-z]+)"/)[1]);
const MAIL = { 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test', 'auto-describe': '' };
const at = (form, dataset = {}) => control(dataset, { closest: sel => (sel === 'form' ? form : null) });

/**
 * `editorForm` with the panel's rail and pane (their scroll is lost on every redraw, as a real
 * innerHTML swap loses it) and a focused Instructions box, whose redrawn twin records the focus
 * and caret it is given back.
 */
function panelForm(fields = {}) {
  const fd = editorForm(fields);
  const rail = { scrollTop: 0 };
  const pane = { scrollTop: 0 };
  const restored = { focus: [], caret: null };
  const focused = { tagName: 'TEXTAREA', attributes: [{ name: 'id', value: 'auto-prompt' }, { name: 'name', value: 'auto-prompt' }], selectionStart: 4, selectionEnd: 9, selectionDirection: 'forward' };
  const twin = { focus: o => restored.focus.push(o), setSelectionRange: (...caret) => { restored.caret = caret; } };
  let html = '';
  Object.defineProperty(fd.body, 'innerHTML', { get: () => html, set: v => { html = v; rail.scrollTop = 0; pane.scrollTop = 0; } });
  fd.body.querySelector = sel => (sel === '.ws-auto-rail' ? rail : sel === '.ws-auto-pane' ? pane : null);
  fd.body.querySelectorAll = sel => (sel === 'textarea[id="auto-prompt"][name="auto-prompt"]' && html.includes('id="auto-prompt"') ? [twin] : []);
  fd.body.contains = el => el === focused;
  Object.assign(fd, { rail, pane, restored, focused });
  return fd;
}

test('AC1: the editor opens as the panel, with the name in its header; a blank workflow starts with its description, a template on its first step', async () => {
  const h = await openedEditor({ blank: true });
  const [panel] = h.calls.modals;
  assert.match(panel.name, /id="automation-editor-name"[^]*id="auto-name"/, 'the name field in the header');
  assert.doesNotMatch(panel.body, /id="auto-name"/);
  assert.match(panel.body, /id="automation-editor"/);
  assert.match(panel.footer, /type="submit"[^>]*data-commit/);
  assert.deepEqual([h.ctl.editor().view, h.ctl.editor().blank], ['sentence', true]);
  assert.match(panel.body, /What should it do\?/);
  assert.match(panel.body, /Set it up step by step/);
  assert.doesNotMatch(panel.body, /id="auto-preview"/, 'nothing to preview yet');
  assert.ok(!('size' in panel), 'not the 720px dialog');
  await h.ctl.handle('automation-template', control({ id: 'custom' }));
  assert.equal(h.ctl.editor().blank, true, 'Custom workflow is a blank one too');
  await h.ctl.handle('automation-template', control({ id: 'daily-9am' }));
  assert.match(h.calls.modals.at(-1).body, /<div class="ws-auto-rail">\s*<div class="ws-auto-rail-list" role="listbox" aria-label="Steps">/);
  assert.equal(h.ctl.editor().selected, 'when', 'a template has its steps already');
});

test('S3: a redraw keeps the selected step, the rail and pane scroll, focus and the caret', async () => {
  const h = await openedEditor();
  const form = panelForm({ 'auto-prompt': 'Summarize overnight mail.' });
  await h.ctl.handle('automation-select-step', at(form, { step: 'do' }));
  assert.equal(h.ctl.editor().selected, 'do');
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['do']);
  assert.equal(form.pane.scrollTop, 0, 'a new step opens at its top');
  form.rail.scrollTop = 120;
  form.pane.scrollTop = 340;
  form.ownerDocument.activeElement = form.focused;
  await h.ctl.handle('automation-form', at(form));
  assert.equal(h.ctl.editor().selected, 'do');
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['do']);
  assert.deepEqual([form.rail.scrollTop, form.pane.scrollTop], [120, 340]);
  assert.deepEqual([h.ctl.editor().railTop, h.ctl.editor().paneTop], [120, 340]);
  assert.deepEqual(form.restored, { focus: [{ preventScroll: true }], caret: [4, 9, 'forward'] });
});

test('S3: Build and Help me write keep the selected step', async () => {
  const h = await openedEditor({ answers: { automation_describe: describeFixture(), automation_help_write: { text: 'Better words.' } } });
  const form = editorForm({ 'auto-describe': 'Budget requests sent to me', 'auto-prompt': 'approve budget requests' });
  await h.ctl.handle('automation-select-step', at(form, { step: 'describe' }));
  await h.ctl.handle('automation-build', at(form));
  assert.equal(h.ctl.editor().selected, 'describe');
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['describe']);
  await h.ctl.handle('automation-select-step', at(form, { step: 'do' }));
  await h.ctl.handle('automation-help', at(form, { kind: 'prompt' }));
  assert.equal(h.ctl.editor().selected, 'do');
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['do']);
});

test('S3: a kind change that hides the selected step selects the nearest shown step and forgets the last problem', async () => {
  const h = await openedEditor();
  const form = editorForm(MAIL);
  await h.ctl.handle('automation-select-step', at(form, { step: 'match' }));
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['match']);
  h.ctl.editor().lastProblem = 'auto-senders';
  await h.ctl.handle('automation-kind', control({ kind: 'schedule' }, { closest: () => form }));
  assert.equal(h.ctl.editor().selected, 'when', 'a schedule has no Match: When is the nearest');
  assert.equal(h.ctl.editor().lastProblem, null);
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['when']);
});

test('S3: taking away the selected step (Stop tracking) selects the nearest shown step', async () => {
  const h = await openedEditor();
  const form = editorForm({ ...MAIL, 'auto-track-on': '1',
    'auto-track-stage-0-id': 'a', 'auto-track-stage-0-label': 'A', 'auto-track-stage-0-kind': 'needs_us',
    'auto-track-stage-1-id': 'b', 'auto-track-stage-1-label': 'B', 'auto-track-stage-1-kind': 'done' });
  await h.ctl.handle('automation-select-step', at(form, { step: 'track' }));
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['track']);
  h.ctl.editor().lastProblem = 'auto-track-stage-0-label';
  await h.ctl.handle('automation-remove-track', at(form));
  assert.equal(h.ctl.editor().selected, 'do');
  assert.equal(h.ctl.editor().lastProblem, null);
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['do']);
  // An added step opens, ready to fill in.
  await h.ctl.handle('automation-add-step', at(form, { step: 'read' }));
  assert.equal(h.ctl.editor().selected, 'read');
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['read']);
});

test('Previous and Next walk the shown steps and stop at the ends', async () => {
  const h = await openedEditor();
  const form = editorForm(MAIL);
  await h.ctl.handle('automation-select-step', at(form, { step: 'when' }));
  await h.ctl.handle('automation-step-next', at(form));
  assert.equal(h.ctl.editor().selected, 'match');
  await h.ctl.handle('automation-step-next', at(form));
  assert.equal(h.ctl.editor().selected, 'do');
  await h.ctl.handle('automation-step-next', at(form));
  assert.equal(h.ctl.editor().selected, 'do', 'nothing after the last step');
  await h.ctl.handle('automation-step-prev', at(form));
  await h.ctl.handle('automation-step-prev', at(form));
  await h.ctl.handle('automation-step-prev', at(form));
  assert.equal(h.ctl.editor().selected, 'when', 'nothing before the first step');
  assert.deepEqual(visibleSteps(form.body.innerHTML), ['when']);
});

test('a refused save selects the step that holds the field', async () => {
  const h = await openedEditor({ onMutate: op => { if (op === 'automation_save') throw failure('validation', 'Add at least one sender or domain for this trigger.', 'trigger.senders'); return {}; } });
  const [panel] = h.calls.modals;
  const fd = new FormData();
  for (const [k, v] of Object.entries({ ...MAIL, 'auto-senders': '', 'auto-name': 'Mail', 'auto-prompt': 'Do it.', 'auto-deliver': 'today' })) fd.append(k, v);
  assert.equal(await panel.onSubmit(fd), false);
  assert.equal(h.ctl.editor().selected, 'match');
});

// ---------------------------------------------------------------- the editor's discard guard (workflow-editor-ux task 6)

/** Opens the editor over a panel whose form is `form`; returns the harness and the panel's options. */
async function guardedEditor(form) {
  const modal = { close: () => {}, querySelector: sel => (sel === 'form' ? form : null), classList: { add: () => {} } };
  const h = hubHarness({ modal, request: async () => listChecksFixture() });
  await h.ctl.handle('automation-new', control());
  return { ...h, panel: h.calls.modals[0] };
}

test('discard_guard_closes_an_unchanged_editor_without_asking', async () => {
  const form = editorForm({ 'auto-name': 'Budget requests' });
  const { panel, calls } = await guardedEditor(form);
  assert.equal(await panel.beforeClose(), true);
  assert.equal(calls.confirms.length, 0);
});

test('discard_guard_asks_when_the_draft_changed_and_declining_keeps_the_editor', async () => {
  const form = editorForm({ 'auto-name': 'Budget requests' });
  const { panel, calls } = await guardedEditor(form);
  form.set('auto-name', 'Budget requests, edited');
  const closing = panel.beforeClose();
  assert.equal(calls.confirms.length, 1, 'asks before closing');
  assert.match(calls.confirms[0].text, /workflow|Budget requests, edited/);
  calls.confirms[0].onClose();
  assert.equal(await closing, false, 'declining keeps the editor open');
  const again = panel.beforeClose();
  await calls.confirms[1].onConfirm();
  assert.equal(await again, true, 'confirming discards');
});

test('discard_guard_asks_while_build_or_help_is_running', async () => {
  const form = editorForm({ 'auto-name': 'Budget requests' });
  const { panel, calls, ctl } = await guardedEditor(form);
  ctl.editor().busy = { kind: 'build', generation: 1 };
  const closing = panel.beforeClose();
  assert.equal(calls.confirms.length, 1);
  calls.confirms[0].onClose();
  assert.equal(await closing, false);
});

// ---------------------------------------------------------------- the problems (workflow-editor-ux task 7)

/**
 * `editorForm` with the panel's footer slots, a rail option per step and a focusable twin of
 * each control (`#<id>`) that records the focus it gets; `bodyWrites` counts the redraws.
 */
function problemForm(fields = {}) {
  const fd = editorForm(fields);
  const footer = { innerHTML: '' };
  const note = { innerHTML: '' };
  const rail = {};
  const controls = {};
  let html = '';
  let bodyWrites = 0;
  Object.defineProperty(fd.body, 'innerHTML', { get: () => html, set: v => { html = v; bodyWrites++; } });
  const option = key => (rail[key] ||= { innerHTML: '', key, attrs: {}, setAttribute(n, v) { this.attrs[n] = String(v); }, removeAttribute(n) { delete this.attrs[n]; } });
  const control = id => (controls[id] ||= { id, focused: 0, focus() { this.focused++; }, matches: () => true, scrollIntoView: () => {}, closest: () => null });
  fd.querySelector = sel => {
    if (sel === '#automation-editor') return fd.body;
    if (sel === '#automation-editor-name') return fd.head;
    if (sel === '[data-footer-status]') return footer;
    if (sel === '[data-save-note]') return note;
    const r = /^#auto-rail-([a-z]+)$/.exec(sel);
    if (r) return html.includes(`id="auto-rail-${r[1]}"`) ? option(r[1]) : null;
    const c = /^#(auto-[\w-]+)$/.exec(sel);
    return c ? control(c[1]) : null;
  };
  fd.set = (k, v) => { fd.delete(k); fd.append(k, v); };
  Object.assign(fd, { footer, note, rail, controls, writes: () => bodyWrites });
  return fd;
}

/** Opens a new workflow's editor whose form is `form`; `onMutate` answers the save. */
async function problemEditor(form, onMutate) {
  const modal = { close: () => {}, querySelector: sel => (sel === 'form' ? form : null), classList: { add: () => {} } };
  const h = hubHarness({ modal, request: async () => listChecksFixture(), onMutate });
  await h.ctl.handle('automation-new', control());
  Object.assign(h.ctl.editor(), { view: 'steps', blank: false }); // these check the steps
  return { ...h, panel: h.calls.modals[0] };
}
const UNFINISHED = { ...MAIL, 'auto-senders': '', 'auto-name': '', 'auto-prompt': '', 'auto-deliver': 'today' };
const DONE_MAIL = { ...MAIL, 'auto-name': 'Mail', 'auto-prompt': 'Do it.', 'auto-deliver': 'today' };

test('AC7: a Save with problems saves nothing and shows them all: rail counts, the footer count and the note', async () => {
  const form = problemForm(UNFINISHED);
  const { panel, ctl, calls } = await problemEditor(form);
  assert.doesNotMatch(panel.body, /ws-field-error|ws-auto-rail-count/, 'nothing flagged while building');
  assert.match(panel.footer, /data-footer-status[^]*data-save-note/);
  assert.equal(await panel.onSubmit(form), false);
  assert.equal(calls.mutate.length, 0, 'the save does not go ahead');
  const html = form.body.innerHTML;
  assert.equal((html.match(/class="ws-field-error"/g) || []).length, 2, 'From and Instructions, each at its field');
  assert.match(form.head.innerHTML, /data-error-for="auto-name"[^>]*>Give the workflow a name\./, 'the name under its field in the header');
  assert.equal((html.match(/class="ws-auto-rail-count"/g) || []).length, 2, 'Match and Do; the name has no badge');
  assert.match(form.footer.innerHTML, /3 problems to fix/);
  assert.match(form.note.innerHTML, /Fix 3 problems to save/);
  // It jumps to the first problem: the name, in the header.
  assert.deepEqual([ctl.editor().lastProblem?.field, form.controls['auto-name']?.focused], ['name', 1]);
});

test('AC8: Go to next problem walks the problems in order from the last visited and wraps; a marked rail step opens on its first', async () => {
  const form = problemForm(UNFINISHED);
  const { panel, ctl } = await problemEditor(form);
  await panel.onSubmit(form);
  const visits = [];
  for (let i = 0; i < 4; i++) {
    await ctl.handle('automation-next-problem', at(form));
    visits.push([ctl.editor().lastProblem.field, ctl.editor().selected]);
  }
  assert.deepEqual(visits.map(([f]) => f), ['senders', 'prompt', 'name', 'senders']);
  assert.deepEqual(visits.slice(0, 2).map(([, s]) => s), ['match', 'do']);
  assert.equal(form.controls['auto-senders'].focused, 2);
  // Picking Do in the rail opens it with the cursor in its problem.
  await ctl.handle('automation-select-step', at(form, { step: 'do' }));
  assert.equal(ctl.editor().selected, 'do');
  assert.equal(ctl.editor().lastProblem.field, 'prompt');
  assert.equal(form.controls['auto-prompt'].focused, 2);
});

test('AC9: a core refusal after the pre-check passes shows as sent, counts, and does not block the next Save', async () => {
  const message = 'Use up to 50 senders for this automation.';
  let refuse = true;
  const form = problemForm(DONE_MAIL);
  const { panel, ctl, calls } = await problemEditor(form, op => {
    if (op === 'automation_save' && refuse) throw failure('validation', message, 'senders');
    return { record: { id: 'auto-new' } };
  });
  assert.equal(await panel.onSubmit(form), false);
  assert.deepEqual(ctl.editor().core, [{ field: 'senders', target: 'auto-senders', message, source: 'core' }]);
  assert.match(form.body.innerHTML, new RegExp(`data-error-for="auto-senders"[^>]*>${message.replace(/\./g, '\\.')}</p>`));
  assert.match(form.footer.innerHTML, /1 problem to fix/);
  assert.equal(ctl.editor().selected, 'match', 'the editor jumps to it');
  refuse = false;
  await panel.onSubmit(form);
  assert.equal(calls.mutate.filter(([op]) => op === 'automation_save').length, 2, 'the refusal does not block the next Save');
});

test('AC9: a core refusal no shown field holds gets a footer line and counts', async () => {
  const message = 'You can keep up to 50 automations. Delete one first.';
  const form = problemForm(DONE_MAIL);
  const { panel, calls } = await problemEditor(form, op => { if (op === 'automation_save') throw failure('validation', message); return {}; });
  assert.equal(await panel.onSubmit(form), false);
  assert.equal(calls.mutate.length, 1);
  assert.match(form.footer.innerHTML, /1 problem to fix/);
  assert.match(form.footer.innerHTML, new RegExp(`ws-auto-foot-line">${message.replace(/\./g, '\\.')}`));
});

test('AC10: typing a fix updates the counts and the rail at once, with no Save and no redraw', async () => {
  const form = problemForm(UNFINISHED);
  const { panel, ctl } = await problemEditor(form);
  // Typing before a Save flags nothing.
  form.set('auto-prompt', '');
  assert.equal(ctl.onEditorInput(form, { id: 'auto-prompt', name: 'auto-prompt' }), true);
  assert.match(form.footer.innerHTML, /Nothing is saved until you save\./);
  assert.equal(form.note.innerHTML, '');
  await panel.onSubmit(form);
  const writes = form.writes();
  form.set('auto-senders', '@example.test');
  ctl.onEditorInput(form, { id: 'auto-senders', name: 'auto-senders' });
  assert.equal(form.writes(), writes, 'the form is not redrawn');
  assert.match(form.footer.innerHTML, /2 problems to fix/);
  assert.match(form.note.innerHTML, /Fix 2 problems to save/);
  assert.doesNotMatch(form.rail.match.innerHTML, /ws-auto-rail-count/, 'Match has no problem left');
  assert.match(form.rail.match.innerHTML, /example\.test/, 'its title follows the typing');
  assert.match(form.rail.do.innerHTML, /ws-auto-rail-count" aria-hidden="true">1</);
});

test('AC9: a core refusal goes once its field is edited', async () => {
  const form = problemForm(DONE_MAIL);
  const { panel, ctl } = await problemEditor(form, op => { if (op === 'automation_save') throw failure('validation', 'Use up to 50 senders for this automation.', 'senders'); return {}; });
  await panel.onSubmit(form);
  ctl.onEditorInput(form, { id: 'auto-prompt', name: 'auto-prompt' });
  assert.equal(ctl.editor().core.length, 1, 'another field edited: it stays');
  ctl.onEditorInput(form, { id: 'auto-senders', name: 'auto-senders' });
  assert.deepEqual(ctl.editor().core, []);
  assert.match(form.footer.innerHTML, /Nothing is saved until you save\./);
});

test('the Chats digest with no chat does not save', async () => {
  const h = hubHarness({ request: async () => listChecksFixture() });
  const result = await h.ctl.save({ ...newAutomationDraft(), name: 'Chats digest', prompt: 'Summarize.', templateId: 'chats-digest', chats: [] });
  assert.deepEqual(result.problems?.map(p => p.message), ['Choose at least one Teams chat to summarize.']);
  assert.equal(h.calls.mutate.length, 0);
});

// ---- Task 8: More options stays open, and the sending setting writes every outcome that sends

test('AC4: a click inside More options, such as Match by meaning, leaves it open', async () => {
  const h = await openedEditor();
  const form = editorForm(MAIL);
  await h.ctl.handle('automation-select-step', at(form, { step: 'match' }));
  // The open section the browser has, and the switch inside it.
  const more = { open: true, dataset: { more: 'match' }, classList: { contains: c => c === 'ws-auto-more' }, removeAttribute(name) { if (name === 'open') this.open = false; } };
  form.body.querySelectorAll = sel => (sel === 'details[data-more]' ? [more] : []);
  form.append('auto-meaning-on', 'on');
  await h.ctl.handle('automation-form', control({}, { closest: sel => (sel === 'form' ? form : sel.startsWith('details') ? more : null) }));
  assert.equal(more.open, true, 'handle does not fold it');
  assert.ok(h.ctl.editor().openMore.has('match'));
  assert.match(form.body.innerHTML, /<details class="ws-auto-more" data-more="match" open>/, 'the redraw draws it open');
  assert.match(form.body.innerHTML, /id="auto-meaning-description"/, 'the switch did its work');
});

const OUTCOME_FORM = {
  ...MAIL, 'auto-reply': 'off',
  'auto-outcome-0-id': 'a', 'auto-outcome-0-name': 'Approve', 'auto-outcome-0-send': 'ask_approval',
  'auto-outcome-1-id': 'b', 'auto-outcome-1-name': 'Escalate', 'auto-outcome-1-send': 'auto_confident',
  'auto-outcome-2-id': 'c', 'auto-outcome-2-name': 'Grant', 'auto-outcome-2-send': 'ask_approval', 'auto-outcome-2-approves': 'on',
};
const sendSelected = (html, i) => html.match(new RegExp(`<select[^>]*name="auto-outcome-${i}-send"[^]*?<\\/select>`))?.[0].match(/<option value="([^"]*)" selected/)?.[1];

test('AC6: picking a sending option writes every outcome that sends; Mixed cannot be picked', async () => {
  const h = await openedEditor();
  const form = editorForm(OUTCOME_FORM);
  await h.ctl.handle('automation-sending', control({}, { value: 'auto_confident', closest: sel => (sel === 'form' ? form : null) }));
  assert.deepEqual([0, 1, 2].map(i => sendSelected(form.body.innerHTML, i)), ['auto_confident', 'auto_confident', 'ask_approval'], 'the approval still waits');
  assert.match(form.body.innerHTML, /<select[^>]*id="auto-sending"[^]*?<option value="auto_confident" selected>/);
  const again = editorForm(OUTCOME_FORM);
  await h.ctl.handle('automation-sending', control({}, { value: 'ask_approval', closest: sel => (sel === 'form' ? again : null) }));
  assert.deepEqual([0, 1, 2].map(i => sendSelected(again.body.innerHTML, i)), ['ask_approval', 'ask_approval', 'ask_approval']);
  const mixed = editorForm(OUTCOME_FORM);
  await h.ctl.handle('automation-sending', control({}, { value: 'mixed', closest: sel => (sel === 'form' ? mixed : null) }));
  assert.deepEqual([0, 1].map(i => sendSelected(mixed.body.innerHTML, i)), ['ask_approval', 'auto_confident'], 'Mixed changes nothing');
});

// ---------------------------------------------------------------- Save and run (workflow-editor-ux task 9)

const TRACK_ONLY = { ...MAIL, 'auto-name': 'Track Ann', 'auto-track-on': '1',
  'auto-track-stage-0-id': 'a', 'auto-track-stage-0-label': 'A', 'auto-track-stage-0-kind': 'needs_us',
  'auto-track-stage-1-id': 'b', 'auto-track-stage-1-label': 'B', 'auto-track-stage-1-kind': 'done' };

/** An editor on `fields` whose Save and run button, footer and `requestSubmit` are fakes; `log` lists the order of events. */
async function saveRunEditor(fields, { onMutate, unchosen = false, ensure } = {}) {
  const log = [];
  const form = problemForm(fields);
  const button = { hidden: false };
  const plain = form.querySelector;
  form.querySelector = sel => (sel === '[data-save-run]' ? button : plain(sel));
  const ai = unchosen ? { status: 'ready', ...aiStatus('both', { defaultProfile: null }) } : undefined;
  if (unchosen) ai.settings.routes = {};
  const modal = { close: () => {}, querySelector: sel => (sel === 'form' ? form : null), classList: { add: () => {} } };
  const h = hubHarness({
    modal, request: async () => listChecksFixture(), ai,
    ensure: async () => { log.push('choose'); return ensure ? ensure() : 'claude'; },
    onMutate: (op, data) => { log.push(op); return onMutate ? onMutate(op, data) : { record: { id: 'auto-new', data } }; },
  });
  await h.ctl.handle('automation-new', control());
  const panel = h.calls.modals[0];
  form.requestSubmit = () => panel.onSubmit(form);
  return { ...h, panel, form, button, log };
}

test('Save and run: problems are listed first, then the Claude gate, then save, then the run', async () => {
  const bad = await saveRunEditor(UNFINISHED, { unchosen: true });
  await bad.ctl.handle('automation-save-run', at(bad.form));
  assert.deepEqual(bad.log, [], 'with problems nothing is asked, saved or run');
  assert.match(bad.form.footer.innerHTML, /3 problems to fix/);
  const ok = await saveRunEditor(DONE_MAIL, { unchosen: true });
  await ok.ctl.handle('automation-save-run', at(ok.form));
  assert.deepEqual(ok.log, ['choose', 'automation_save', 'automation_run_now']);
  assert.deepEqual(ok.calls.mutate[1], ['automation_run_now', { id: 'auto-new' }]);
  assert.match(ok.calls.toasts.at(-1)[0], /is running\./);
});

test('Save and run: a plain Save does not run', async () => {
  const h = await saveRunEditor(DONE_MAIL);
  await h.panel.onSubmit(h.form);
  assert.deepEqual(h.log, ['automation_save']);
});

test('Save and run: a cancelled choice of Claude saves, runs nothing and says so', async () => {
  const h = await saveRunEditor(DONE_MAIL, { unchosen: true, ensure: () => null });
  await h.ctl.handle('automation-save-run', at(h.form));
  assert.deepEqual(h.log, ['choose', 'automation_save']);
  assert.deepEqual(h.calls.toasts.map(t => t[0]).filter(m => /Not run/.test(m)), ['Saved. Not run: you cancelled the choice of Claude.']);
});

test('Save and run: a new workflow not run still says where its results appear', async () => {
  const h = await saveRunEditor(DONE_MAIL, { unchosen: true, ensure: () => null, onMutate: (_op, data) => ({ record: { id: 'auto-new', data }, todayCard: true }) });
  await h.ctl.handle('automation-save-run', at(h.form));
  assert.deepEqual(h.calls.toasts.map(t => t[0]), ['Saved. Not run: you cancelled the choice of Claude. Its results appear in Automation results on Today.']);
});

test('Save and run: a refusal of the run says why and keeps the save', async () => {
  const h = await saveRunEditor(DONE_MAIL, { onMutate: (op, data) => { if (op === 'automation_run_now') throw failure('validation', 'Claude is not signed in.'); return { record: { id: 'auto-new', data } }; } });
  await h.ctl.handle('automation-save-run', at(h.form));
  assert.deepEqual(h.log, ['automation_save', 'automation_run_now']);
  assert.ok(h.calls.toasts.some(t => t[0] === 'Saved. Not run: Claude is not signed in.'));
});

test('Save and run: a failed save keeps the editor open and runs nothing', async () => {
  const h = await saveRunEditor(DONE_MAIL, { onMutate: () => { throw failure('validation', 'Use up to 50 senders for this automation.', 'senders'); } });
  assert.equal(await h.panel.onSubmit(h.form), false);
  await h.ctl.handle('automation-save-run', at(h.form));
  assert.deepEqual(h.log, ['automation_save', 'automation_save']);
  assert.equal(h.ctl.editor().core.length, 1);
});

test('Save and run: the flag of a click never leaks into the next plain Save', async () => {
  // Only the Save and run click is refused, so the plain Save after it gets as far as a run would.
  let refuse = true;
  const h = await saveRunEditor(DONE_MAIL, { onMutate: (op, data) => {
    if (op === 'automation_save' && refuse) { refuse = false; throw failure('validation', 'Use up to 50 senders for this automation.', 'senders'); }
    return { record: { id: 'auto-new', data } };
  } });
  await h.ctl.handle('automation-save-run', at(h.form));
  await h.panel.onSubmit(h.form);
  assert.deepEqual(h.log, ['automation_save', 'automation_save'], 'the plain Save saves and runs nothing');
});

test('Save and run: a workflow that only tracks has no button and is never run', async () => {
  const plain = await saveRunEditor(DONE_MAIL);
  assert.match(plain.panel.footer, /data-save-run[^>]*data-commit|data-commit[^>]*data-save-run/);
  assert.match(plain.panel.footer, /data-action="automation-save-run"/);
  assert.doesNotMatch(plain.panel.footer.match(/<button[^>]*data-save-run[^>]*>/)[0], /hidden/);
  const h = await saveRunEditor(TRACK_ONLY);
  await h.ctl.handle('automation-select-step', at(h.form, { step: 'when' }));
  assert.equal(h.button.hidden, true, 'a redraw hides it');
  await h.ctl.handle('automation-save-run', at(h.form));
  assert.deepEqual(h.log, ['automation_save'], 'saved, not run');
  // Turning the track off brings the button back.
  h.form.set('auto-prompt', 'Do it.');
  await h.ctl.handle('automation-form', at(h.form));
  assert.equal(h.button.hidden, false);
});

test('Save and run: a workflow that picks an outcome for an email has no button and is never run', async () => {
  const h = await saveRunEditor({ ...MAIL, 'auto-name': 'Budget', 'auto-prompt': 'Decide.', 'auto-reply': 'off',
    'auto-outcome-0-id': 'approve', 'auto-outcome-0-name': 'Approve', 'auto-outcome-0-when': 'It is fine.', 'auto-outcome-0-reply': 'Say yes.', 'auto-outcome-0-send': 'ask_approval' });
  await h.ctl.handle('automation-form', at(h.form));
  assert.equal(h.button.hidden, true);
  await h.ctl.handle('automation-save-run', at(h.form));
  assert.deepEqual(h.log, ['automation_save'], 'saved, not run');
});

// ---------------------------------------------------------------- review fixes (workflow-editor-ux code review)

const tick = () => new Promise(resolve => setTimeout(resolve, 0));

test('CR-006: while channels are refused, the pre-check reads the draft as it will be saved', async () => {
  const event = {
    ...draftFromAutomation(automationContract().automation.event.data),
    family: 'message', events: { message: 'channel_message' }, channels: [], channelPatterns: [{ teams: [], match: 'contains', text: 'rel' }], readChannels: [], chats: [],
  };
  const h = hubHarness({ onMutate: (_op, data) => ({ record: { id: 'auto-7', data } }) });
  h.snapshot.connection = { ...h.snapshot.connection, refused: ['channels'] };
  const result = await h.ctl.save(event);
  assert.equal(result.problems, undefined, 'the dropped name rule is no problem');
  assert.ok(result.record);
  assert.equal(h.calls.mutate.at(-1)[0], 'automation_save');
});

test('AC19: the unresolved mark leaves the rail once its field is filled', async () => {
  const form = problemForm({ ...DONE_MAIL, 'auto-senders': '' });
  const { ctl } = await problemEditor(form);
  ctl.editor().unresolved = [{ field: 'senders' }];
  await ctl.handle('automation-select-step', at(form, { step: 'match' }));
  assert.match(form.body.innerHTML, /id="auto-rail-match"[^>]*data-unresolved="true"/);
  ctl.onEditorInput(form, { id: 'auto-senders', name: 'auto-senders' });
  assert.equal(ctl.editor().unresolved.length, 1, 'still empty: the mark stays');
  assert.equal(form.rail.match.attrs['data-unresolved'], 'true');
  form.set('auto-senders', '@example.test');
  ctl.onEditorInput(form, { id: 'auto-senders', name: 'auto-senders' });
  assert.deepEqual(ctl.editor().unresolved, [], 'filled: Build’s mark goes');
  assert.equal('data-unresolved' in form.rail.match.attrs, false, 'and leaves the rail option');
});

test('typing that changes no problem leaves the footer slots as they are', async () => {
  const form = problemForm(UNFINISHED);
  const { panel, ctl } = await problemEditor(form);
  await panel.onSubmit(form);
  let writes = 0;
  for (const slot of [form.footer, form.note]) {
    let html = slot.innerHTML;
    Object.defineProperty(slot, 'innerHTML', { get: () => html, set: v => { html = v; writes++; } });
  }
  form.set('auto-describe', 'Something');
  ctl.onEditorInput(form, { id: 'auto-describe', name: 'auto-describe' });
  assert.equal(writes, 0, 'no live region rewritten');
});

test('a change that shows or hides a step redraws the rail rather than patching it', async () => {
  const form = problemForm({ ...DONE_MAIL, 'auto-read': 'needsReply' });
  const { ctl } = await problemEditor(form);
  form.querySelectorAll = sel => (sel === '.ws-auto-rail [role=option][data-step]'
    ? [...form.body.innerHTML.matchAll(/role="option" id="auto-rail-([a-z]+)"/g)].map(m => ({ dataset: { step: m[1] } }))
    : []);
  await ctl.handle('automation-select-step', at(form, { step: 'when' }));
  assert.match(form.body.innerHTML, /id="auto-rail-read"/);
  const writes = form.writes();
  form.delete('auto-read');
  ctl.onEditorInput(form, { name: 'auto-read' });
  assert.equal(form.writes(), writes + 1, 'redrawn once');
  assert.doesNotMatch(form.body.innerHTML, /id="auto-rail-read"/);
});

test('Previous and Next reach a step shown only by its problem', async () => {
  const form = problemForm(DONE_MAIL);
  const { ctl } = await problemEditor(form);
  ctl.editor().core = [{ field: 'read', message: "Read the sender's mail from the last 1 to 30 days.", source: 'core' }];
  await ctl.handle('automation-select-step', at(form, { step: 'match' }));
  assert.match(form.body.innerHTML, /id="auto-rail-read"/, 'its problem shows Read');
  await ctl.handle('automation-step-next', at(form));
  assert.equal(ctl.editor().selected, 'read');
});

test('the editor does not close while its save is on its way', async () => {
  let finish = null;
  const h = await saveRunEditor(DONE_MAIL, { onMutate: (op, data) => (op === 'automation_save' ? new Promise(resolve => { finish = () => resolve({ record: { id: 'auto-new', data } }); }) : { record: { id: 'auto-new', data } }) });
  const saving = h.panel.onSubmit(h.form);
  await tick();
  assert.ok(finish, 'the save is on its way');
  const closing = h.panel.beforeClose();
  assert.equal(h.calls.confirms.length, 0, 'nothing asked');
  assert.equal(await closing, false, 'closing waits for the save');
  finish();
  await saving;
});

test('closing while Save and run starts the run does not ask about the saved workflow', async () => {
  let start = null;
  const h = await saveRunEditor(DONE_MAIL, { onMutate: (op, data) => (op === 'automation_run_now' ? new Promise(resolve => { start = resolve; }) : { record: { id: 'auto-new', data } }) });
  h.form.set('auto-name', 'Mail, edited');
  const going = h.ctl.handle('automation-save-run', at(h.form));
  for (let i = 0; i < 20 && !start; i++) await tick();
  assert.ok(start, 'the run is starting');
  const closing = h.panel.beforeClose();
  assert.equal(h.calls.confirms.length, 0, 'the saved draft is no change to discard');
  assert.equal(await closing, true);
  start({});
  await going;
});

test('Save and run with no saved id runs nothing and says so', async () => {
  const h = await saveRunEditor(DONE_MAIL, { onMutate: () => ({}) });
  await h.ctl.handle('automation-save-run', at(h.form));
  assert.deepEqual(h.log, ['automation_save']);
  assert.ok(h.calls.toasts.some(([m]) => /^Saved\. Not run: /.test(m)), 'it says why');
});

// ---------------------------------------------------------------- the setup screen (2026-12-23-workflow-clarity)

/** A snapshot with a Teams channel list and the saved workflow `auto-clients` over it. */
function setupSnapshot(change = {}) {
  const snapshot = snapshotOf();
  const channels = ['Acme support', 'Birch support', 'Release notes'].map((channelName, i) => ({ teamId: 'T', teamName: 'Client Delivery', channelId: `c${i + 1}`, channelName }));
  snapshot.connection.enabled = [...new Set([...(snapshot.connection.enabled || []), 'channels'])];
  snapshot.records = snapshot.records.filter(r => !(r.kind === 'catalog' && r.id === 'channels'));
  snapshot.records.push({ id: 'channels', kind: 'catalog', source: 'catalog', connectionId: snapshot.connection.id, workspaceId: null, revision: 'r', updatedAt: 1, data: { values: channels } });
  const template = structuredClone(WORKFLOW_TEMPLATES.find(t => t.id === 'client-support').automation);
  template.trigger.channelPatterns[0].teams = ['T'];
  template.track.ourSide = [{ name: 'Tom Team', userId: 'u-tom' }];
  const data = { ...template, name: 'Client questions', enabled: false, ...change };
  snapshot.records.push({ id: 'auto-clients', kind: 'automation', source: 'local', connectionId: null, workspaceId: 'personal', revision: 'r', updatedAt: 1, data });
  return snapshot;
}
/** A form over the editor's own HTML: `submit(html)` reads it as a browser would, and each redraw replaces it. */
function liveForm(html) {
  let shown = html;
  const read = () => {
    const fd = new FormData();
    const un = s => s.replaceAll('&quot;', '"').replaceAll('&#39;', "'").replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&amp;', '&');
    const attr = (tag, name) => { const m = tag.match(new RegExp(`\\s${name}="([^"]*)"`)); return m ? un(m[1]) : null; };
    for (const [all, tag, inner] of shown.matchAll(/(<input\b[^>]*>)|<(?:select|textarea)\b[^>]*>([^]*?)<\/(?:select|textarea)>/g)) {
      const open = tag || all.slice(0, all.indexOf('>') + 1);
      const name = attr(open, 'name');
      if (!name || /\sdisabled(\s|>)/.test(open)) continue;
      if (tag) {
        const box = ['checkbox', 'radio'].includes(attr(open, 'type'));
        if (!box || /\schecked(\s|>)/.test(open)) fd.append(name, attr(open, 'value') ?? (box ? 'on' : ''));
      } else if (all.startsWith('<select')) {
        const options = [...inner.matchAll(/<option\b[^>]*>/g)].map(m => m[0]);
        fd.append(name, attr(options.find(o => /\sselected/.test(o)) || options[0], 'value'));
      } else fd.append(name, un(inner));
    }
    return fd;
  };
  // The controller takes a FormData for a form: every read goes to the HTML now shown.
  const nodes = {};
  const form = new FormData();
  for (const method of ['get', 'getAll', 'has', 'entries', 'forEach', Symbol.iterator]) form[method] = (...args) => read()[method](...args);
  const body = { get innerHTML() { return shown; }, set innerHTML(v) { shown = head.innerHTML + v; }, closest: () => null };
  const head = { innerHTML: '' };
  form.querySelector = sel => (sel === '#automation-editor' ? body : sel === '#automation-editor-name' ? { set innerHTML(v) { head.innerHTML = v; shown = v + shown.replace(/^[^]*?(?=<input type="hidden" name="auto-id")/, ''); } } : nodes[sel] || null);
  form.ownerDocument = { activeElement: null };
  form.nodes = nodes;
  form.body = body;
  return form;
}
/** The setup screen opened on the saved workflow (or on template `id`), with its live form. */
async function openedSetup({ answers = {}, change, template, onMutate, snapshot = setupSnapshot(change) } = {}) {
  let form;
  const nodes = new Map();
  const modal = { close: () => { modal.closed = true; }, classList: { add: () => {} }, querySelector: sel => (sel === 'form' ? form : null) };
  const h = hubHarness({ snapshot, answers, onMutate });
  const opened = [];
  const panel = options => { opened.push(options); form = liveForm(options.name + options.body); return modal; };
  const calls = h.calls;
  const ctl = createAutomationsController({
    state: h.state, snap: () => snapshot, openPanel: panel, openModal: panel, confirmModal: o => calls.confirms.push(o),
    store: { query: async (op, data) => { calls.query.push([op, structuredClone(data)]); const a = answers[op]; if (a instanceof Error) throw a; return typeof a === 'function' ? a(data) : a; } },
    mutate: async (op, data) => { calls.mutate.push([op, data]); return onMutate ? onMutate(op, data) : { record: { id: data.id || 'new', data } }; },
    route: async () => {}, render: async () => {}, toast: (m, tone) => calls.toasts.push([m, tone]), ensureClaudeChoice: async () => 'claude', writeText: async () => {},
    later: (fn, ms) => calls.later.push([fn, ms]),
  });
  await ctl.handle(template ? 'automation-template' : 'automation-edit', control({ id: template || 'auto-clients' }));
  await settle();
  return { ...h, ctl, calls, modal, nodes, get form() { return form; }, get panel() { return opened.at(-1); }, act: (action, dataset = {}, extra = {}) => ctl.handle(action, control(dataset, { closest: sel => (sel === 'form' ? form : null), ...extra })) };
}
const savedOf = h => h.calls.mutate.filter(([op]) => op === 'automation_save').at(-1)?.[1];

test('a workflow that tracks channels opens with its settings, any other with the step picked in its draft', async () => {
  const saved = await openedSetup();
  assert.equal(saved.ctl.editor().view, 'sentence');
  assert.match(saved.form.body.innerHTML, /ws-auto-setup-side/);
  assert.equal((await openedSetup({ template: 'client-support' })).ctl.editor().open, 'channels', 'its channels still need a team');
  const other = await openedSetup({ template: 'daily-9am' });
  assert.deepEqual([other.ctl.editor().view, other.ctl.editor().selected], ['sentence', 'when']);
  assert.match(other.form.body.innerHTML, /data-steps="true"[^]*id="auto-say"[^]*id="auto-step-when"/);
  assert.equal(other.form.body.innerHTML.split('id="auto-pipeline"').length, 2, 'the forms are drawn once');
});

test('saving an unchanged workflow from the setup screen stores the same record', async () => {
  const h = await openedSetup();
  await h.panel.onSubmit(h.form);
  const { id, ...record } = savedOf(h);
  const before = draftFromAutomation(h.snapshot.records.find(r => r.id === 'auto-clients').data);
  assert.equal(id, 'auto-clients');
  assert.deepEqual(record, (({ id: _, ...rest }) => rest)(toAutomation(before)));
});

test('Advanced and back keep every field of the draft', async () => {
  const h = await openedSetup();
  const before = editorDraft(h.form);
  await h.act('automation-view', { view: 'steps' });
  assert.equal(h.ctl.editor().view, 'steps');
  assert.deepEqual(editorDraft(h.form), before);
  await h.act('automation-view', { view: 'sentence' });
  assert.deepEqual(editorDraft(h.form), before);
  // The time limit and the alerts change the draft in place.
  await h.act('automation-setup-limit', { mins: '480' });
  await h.act('automation-setup-alerts', {}, { checked: false });
  assert.deepEqual([editorDraft(h.form).track.limitMins, editorDraft(h.form).track.alertsOff], ['480', true]);
  await h.act('automation-setup-limit', { mins: '' });
  assert.equal(toAutomation(editorDraft(h.form)).track.limitMins, undefined);
});

test('Fill in the settings moves a blank workflow to the screen its kind has', async () => {
  const { id: _, ...clients } = setupSnapshot().records.find(r => r.id === 'auto-clients').data;
  const h = await openedSetup({ template: 'custom', answers: { automation_describe: { automation: { id: '', ...clients }, baseTemplate: 'client-support', unresolved: [], people: [] } } });
  assert.deepEqual([h.ctl.editor().view, h.ctl.editor().blank], ['sentence', true], 'the description first');
  assert.equal(h.calls.query.filter(([op]) => op === 'automation_preview').length, 0, 'no channel is read yet');
  await h.act('automation-build');
  assert.deepEqual([h.ctl.editor().view, h.ctl.editor().blank], ['sentence', false]);
  assert.match(h.form.body.innerHTML, /id="auto-setup-team"/);
  const other = await openedSetup({ template: 'custom', answers: { automation_describe: describeFixture() } });
  await other.act('automation-build');
  assert.deepEqual([other.ctl.editor().view, other.ctl.editor().blank], ['sentence', false]);
  assert.match(other.form.body.innerHTML, /id="auto-say-outcomes"[^>]*data-bad="true"/, 'the outcome whose person was not found is marked');
});

test('a blank workflow keeps its words when Fill in the settings fails, and can be set up step by step', async () => {
  const h = await openedSetup({ template: 'custom', answers: { automation_describe: failure('invalid_output', 'Claude gave no answer.') } });
  await h.act('automation-build');
  assert.deepEqual([h.ctl.editor().view, h.ctl.editor().blank], ['sentence', true]);
  assert.match(h.form.body.innerHTML, /Claude gave no answer\./);
  await h.act('automation-view', { view: 'steps' });
  assert.deepEqual([h.ctl.editor().view, h.ctl.editor().blank, h.ctl.editor().selected], ['steps', false, 'when']);
});

test('AC3: the described team lands on a saved workflow, and a question about a name goes once that person is added', async () => {
  const saved = setupSnapshot().records.find(r => r.id === 'auto-clients').data;
  const ourSide = [...saved.track.ourSide, { name: 'Mira Stone', userId: 'u-mira' }];
  const asks = ['Ann', 'Zoe'].map(said => ({ field: 'track.ourSide', said, hint: `Which ${said}?` }));
  const h = await openedSetup({ answers: { automation_describe: { automation: { ...saved, track: { ...saved.track, ourSide, limitMins: 60 } }, unresolved: asks, people: [], teamsPeople: [] } } });
  await h.act('automation-build');
  assert.deepEqual(toAutomation(editorDraft(h.form)).track.ourSide, ourSide);
  assert.equal(toAutomation(editorDraft(h.form)).track.limitMins, 60);
  assert.match(h.form.body.innerHTML, /Which Ann\?[^]*Which Zoe\?/);
  await h.act('automation-setup-person', { id: 'u-ann', name: 'Ann Lee', card: '1' });
  assert.doesNotMatch(h.form.body.innerHTML, /Which Ann\?/);
  assert.match(h.form.body.innerHTML, /Which Zoe\?/);
});

test('a problem in a field the setup screen does not hold opens the steps', async () => {
  const h = await openedSetup({ onMutate: () => { throw failure('validation', 'Give each stage a name.', 'track.stages'); } });
  assert.equal(await h.panel.onSubmit(h.form), false);
  assert.deepEqual([h.ctl.editor().view, h.ctl.editor().selected], ['steps', 'track']);
  const channels = await openedSetup({ onMutate: () => { throw failure('validation', 'Choose at least one team for the channel name rule.', 'trigger.channelPatterns[0].teams'); } });
  assert.equal(await channels.panel.onSubmit(channels.form), false);
  assert.deepEqual([channels.ctl.editor().view, channels.ctl.editor().open], ['sentence', 'channels']);
});

test('a person card adds and removes them, a 21st is refused at the list, and the list belongs to this workflow', async () => {
  const h = await openedSetup();
  await h.act('automation-setup-open', { part: 'team' });
  await h.act('automation-setup-person', { id: 'u-ann', name: 'Ann Lee', card: '1' });
  assert.deepEqual(toAutomation(editorDraft(h.form)).track.ourSide, [{ name: 'Tom Team', userId: 'u-tom' }, { name: 'Ann Lee', userId: 'u-ann' }]);
  await h.act('automation-setup-person', { id: 'u-tom' });
  for (let i = 0; i < 19; i++) await h.act('automation-setup-person', { id: `u${i}`, name: `P${i}`, card: '1' });
  await h.act('automation-setup-person', { id: 'u-x', name: 'X', card: '1' });
  assert.equal(editorDraft(h.form).track.ourSide.length, 20);
  assert.match(h.form.body.innerHTML, /role="alert">Use up to 20 people for our side\./);
  await h.panel.onSubmit(h.form);
  assert.equal(savedOf(h).track.ourSide[0].userId, 'u-ann');
  assert.equal(h.calls.mutate.filter(([op]) => op === 'automation_save').length, 1, 'no other record changes');
});

const previewContract = () => JSON.parse(readFileSync(new URL('./fixtures/contract/automation-preview.json', import.meta.url), 'utf8'));
const previews = h => h.calls.query.filter(([op]) => op === 'automation_preview').map(([, data]) => data);
/** Runs what the controller put off (the edit's pause before it asks again). */
const pass = async h => { for (const [fn] of h.calls.later.splice(0)) fn(); await settle(); };

test('the channels are read each time the setup screen opens; an edit asks again without reading or saving', async () => {
  const h = await openedSetup({ answers: { automation_preview: previewContract() } });
  assert.deepEqual(previews(h).map(p => p.refresh), [true]);
  assert.equal(previews(h)[0].automation.id, 'auto-clients');
  await h.act('automation-setup-person', { id: 'u-lena', name: 'Lena Other' });
  await h.act('automation-setup-limit', { mins: '60' });
  assert.equal(previews(h).length, 1, 'not before the pause');
  assert.equal(h.calls.later.at(-1)[1], 300);
  await pass(h);
  assert.deepEqual(previews(h).map(p => p.refresh), [true, false], 'one ask for both edits');
  assert.deepEqual(previews(h)[1].automation.track.ourSide.map(p => p.userId), ['u-tom', 'u-lena']);
  assert.equal(previews(h)[1].automation.track.limitMins, 60);
  // What the preview does not depend on asks nothing.
  await h.act('automation-setup-open', { part: 'team' });
  await pass(h);
  assert.equal(previews(h).length, 2);
  await h.act('automation-preview-refresh');
  assert.equal(previews(h).at(-1).refresh, true);
  assert.equal(h.calls.mutate.length, 0);
});

test('an older preview answer never replaces a newer one; a draft that cannot be read keeps the last', async () => {
  const waits = [];
  const h = await openedSetup({ answers: { automation_preview: () => new Promise((resolve, reject) => waits.push({ resolve, reject })) } });
  await h.act('automation-setup-limit', { mins: '60' });
  await pass(h);
  assert.equal(waits.length, 2);
  const newer = { ...previewContract(), days: 7 };
  waits[1].resolve(newer);
  await settle();
  waits[0].resolve(previewContract());
  await settle();
  assert.equal(h.ctl.editor().preview.data.days, 7);
  assert.equal(h.ctl.editor().preview.loading, false);
  await h.act('automation-setup-limit', { mins: '120' });
  await pass(h);
  waits[2].reject(failure('validation', 'Enter the channel name text, 1 to 100 characters.'));
  await settle();
  assert.deepEqual([h.ctl.editor().preview.data.days, h.ctl.editor().preview.error, h.ctl.editor().preview.loading], [7, null, false]);
  const again = h.act('automation-preview-refresh');
  waits[3].reject(failure('needs_login', 'Sign in again.'));
  await again;
  assert.equal(h.ctl.editor().preview.error.message, 'Sign in again.');
});

test('a channel list Connect never read is read before the first preview', async () => {
  const snapshot = setupSnapshot();
  snapshot.records = snapshot.records.filter(r => r.kind !== 'catalog');
  const h = await openedSetup({ snapshot, answers: { automation_preview: previewContract() } });
  assert.deepEqual(h.calls.mutate, [['sources_more', { kind: 'channels' }]]);
  assert.equal(previews(h).length, 1);
});

test('the steps ask for no preview, and going back asks only when something changed', async () => {
  const h = await openedSetup({ answers: { automation_preview: previewContract() } });
  await h.act('automation-view', { view: 'steps' });
  await h.act('automation-view', { view: 'sentence' });
  await pass(h);
  assert.equal(previews(h).length, 1);
  const other = await openedSetup({ template: 'daily-9am', answers: { automation_preview: previewContract() } });
  assert.equal(previews(other).length, 0);
});

test('"Not a client question" is kept in the draft, asks the preview again and is saved, also before the first save', async () => {
  for (const template of [undefined, 'client-support']) {
    const h = await openedSetup({ template, answers: { automation_preview: previewContract() } });
    const [c, other] = previewContract().conversations;
    await h.act('automation-setup-aside', { key: c.key, at: String(c.at) });
    await h.act('automation-setup-aside', { key: other.key, at: String(other.at) });
    await h.act('automation-setup-aside', { key: other.key, at: String(other.at), undo: '1' });
    await pass(h);
    assert.deepEqual(previews(h).at(-1).automation.track.setAside, [{ conversation: c.key, at: c.at }]);
    assert.equal(previews(h).at(-1).refresh, false);
    if (template) continue;
    await h.panel.onSubmit(h.form);
    assert.deepEqual(savedOf(h).track.setAside, [{ conversation: c.key, at: c.at }]);
  }
});

/** The panel's Turn button and Save, as the footer's DOM holds them. */
function footerNodes(form) {
  const node = () => {
    const attrs = {};
    const classes = new Set();
    return { attrs, classes, hidden: false, disabled: false, textContent: '', setAttribute: (k, v) => { attrs[k] = v; }, removeAttribute: k => { delete attrs[k]; }, classList: { toggle: (c, on) => { classes[on ? 'add' : 'delete'](c); } } };
  };
  form.nodes['[data-turn]'] = node();
  form.nodes['.ws-auto-footer [type=submit]'] = node();
  form.nodes['[data-footer-status]'] = { innerHTML: '' };
  form.requestSubmit = () => { form.submitted = true; };
  return form.nodes;
}

test('Turn on saves switched on; while it would show nothing it is off with the reason', async () => {
  const h = await openedSetup();
  const nodes = footerNodes(h.form);
  await h.act('automation-setup-person', { id: 'u-tom' });
  const turn = nodes['[data-turn]'];
  assert.deepEqual([turn.hidden, turn.disabled, turn.textContent, turn.attrs['aria-describedby']], [false, true, 'Save and turn on', 'auto-turn-why']);
  assert.match(nodes['[data-footer-status]'].innerHTML, /id="auto-turn-why"[^]*Can’t be turned on yet\. Add someone from your team\./);
  await h.act('automation-setup-person', { id: 'u-ann', name: 'Ann Lee', card: '1' });
  assert.deepEqual([turn.disabled, turn.attrs['aria-describedby']], [false, undefined]);
  await h.act('automation-turn');
  assert.equal(h.form.submitted, true);
  await h.panel.onSubmit(h.form);
  assert.equal(savedOf(h).enabled, true);
  assert.match(h.calls.toasts.at(-1)[0], /is on\./);
  // The steps have no Turn button.
  const steps = await openedSetup();
  const other = footerNodes(steps.form);
  await steps.act('automation-view', { view: 'steps' });
  assert.equal(other['[data-turn]'].hidden, true);
});

test('a workflow that is on can always be turned off, and an edit that leaves it nothing to show saves it off', async () => {
  const off = await openedSetup({ change: { enabled: true } });
  footerNodes(off.form);
  await off.act('automation-setup-person', { id: 'u-tom' });
  assert.equal(off.form.nodes['[data-turn]'].textContent, 'Turn off');
  assert.equal(off.form.nodes['[data-turn]'].disabled, false);
  await off.panel.onSubmit(off.form);
  assert.equal(savedOf(off).enabled, false);
  assert.match(off.calls.toasts.at(-1)[0], /is saved, but off\. Add someone from your team\./);
  // One that was on without a team before this rule stays on when it is saved unchanged.
  const before = structuredClone(setupSnapshot().records.find(r => r.id === 'auto-clients').data.track);
  const kept = await openedSetup({ change: { enabled: true, track: { ...before, ourSide: [] } } });
  await kept.panel.onSubmit(kept.form);
  assert.equal(savedOf(kept).enabled, true);
});

test('the list switch refuses a workflow that would show nothing and springs back', async () => {
  const h = await openedSetup({ change: { trigger: { kind: 'event', event: 'channel_message', channelPatterns: [{ teams: ['T'], match: 'is', text: 'gone' }] } } });
  const on = { checked: true };
  await h.act('automation-toggle', { id: 'auto-clients' }, on);
  const el = control({ id: 'auto-clients' }, { checked: true });
  await h.ctl.handle('automation-toggle', el);
  assert.equal(el.checked, false);
  assert.equal(h.calls.mutate.length, 0);
  assert.match(h.calls.toasts.at(-1)[0], /stays off\. No channel matches\./);
  await h.ctl.handle('automation-toggle', control({ id: 'auto-clients' }, { checked: false }));
  assert.deepEqual(h.calls.mutate.at(-1), ['automation_toggle', { id: 'auto-clients', enabled: false }]);
  await h.ctl.handle('automation-toggle', control({ id: 'auto-brief' }, { checked: true }));
  assert.deepEqual(h.calls.mutate.at(-1), ['automation_toggle', { id: 'auto-brief', enabled: true }], 'other kinds are not checked');
});

// ---------------------------------------------------------------- testing a workflow before it is saved (AC24, AC25)

const tests = h => h.calls.query.filter(([op]) => op === 'automation_test').map(([, data]) => data);
const FOUND = { items: [{ id: 'm-2', title: 'Budget for March', from: 'Ann Lee', at: 1790000000, text: 'Hi' }, { id: 'm-1', title: 'Budget request', from: 'Ann Lee', at: 1780000000, text: 'Hi' }], total: 2, days: 30, notChecked: [] };
const RESULT = { output: { title: 'Codes differ', summaryBlocks: [{ type: 'paragraph', inlines: [{ text: 'ACME-1 is not the project code.' }] }], items: [] }, reply: 'Please use the project code.', sends: 'draft', durationMs: 4000, checks: [] };
const MAIL_FLOW = { name: 'Budget mail', enabled: false, trigger: { kind: 'event', event: 'mail_from', senders: ['@corp.test'], keywords: ['budget'] }, read: { triggerConversation: true }, prompt: 'Compare the codes.', deliver: { today: true, draftReply: true } };
/** The live form with the test pane as an element, so what is drawn in place is seen. */
async function openedTest(answer) {
  const snapshot = setupSnapshot();
  snapshot.records.find(r => r.id === 'auto-clients').data = MAIL_FLOW;
  const h = await openedSetup({ snapshot, answers: { automation_test: answer } });
  h.form.nodes['#auto-test'] = { innerHTML: '', contains: () => false };
  await h.act('automation-select-step', { step: 'match' });
  await settle();
  return h;
}
const pane = h => h.form.nodes['#auto-test'].innerHTML;

test('AC24: an unsaved mail workflow lists what would have started it, and one is run and shown without saving', async () => {
  let done;
  const h = await openedTest(data => (data.list ? FOUND : new Promise(resolve => { done = resolve; })));
  for (const [fn] of h.calls.later) fn();
  await settle();
  assert.equal(tests(h).at(-1).list, true);
  assert.match(pane(h), /2 messages would have started it[^]*Budget for March[^]*Budget request/);
  const run = h.act('automation-test-run', { id: 'm-1' });
  await settle();
  const sent = tests(h).at(-1);
  assert.deepEqual([sent.sourceId, sent.automation.prompt, typeof sent.testId], ['m-1', 'Compare the codes.', 'string']);
  assert.match(pane(h), /data-action="automation-test-stop"/);
  done(RESULT);
  await run;
  assert.match(pane(h), /Codes differ[^]*ACME-1 is not the project code\.[^]*Please use the project code\.[^]*nothing was sent or saved/);
  assert.equal(h.calls.mutate.length, 0, 'nothing is saved');
});

test('AC24: Stop ends the test and drops its answer; closing the editor stops it too', async () => {
  let done;
  const h = await openedTest(data => (data.list ? FOUND : data.stop ? {} : new Promise(resolve => { done = resolve; })));
  for (const [fn] of h.calls.later) fn();
  await settle();
  const run = h.act('automation-test-run', { id: 'm-1' });
  await settle();
  const { testId } = tests(h).at(-1);
  await h.act('automation-test-stop');
  assert.equal(tests(h).at(-1).stop, testId);
  done(RESULT);
  await run;
  assert.doesNotMatch(pane(h), /Codes differ/);
  const again = h.act('automation-test-run', { id: 'm-2' });
  await settle();
  const second = tests(h).at(-1).testId;
  h.panel.beforeClose();
  assert.equal(tests(h).at(-1).stop, second);
  done(RESULT);
  await again;
});

test('with Workflows off, opening or starting one says where to turn them on', async () => {
  const snapshot = setupSnapshot();
  snapshot.settings.workflows = false;
  const h = hubHarness({ snapshot });
  for (const [action, data] of [['automation-new', {}], ['automation-template', { id: 'daily-9am' }], ['automation-edit', { id: 'auto-clients' }], ['automation-run', { id: 'auto-clients' }], ['automations-tab', { tab: 'workflows' }]]) {
    await h.ctl.handle(action, control(data));
    assert.match(h.calls.toasts.at(-1)[0], /Turn them on in Settings › General/, action);
  }
  assert.equal(h.calls.modals.length + h.calls.mutate.length, 0);
});
