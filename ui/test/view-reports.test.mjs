import test from 'node:test';
import assert from 'node:assert/strict';
import { renderThreadInspector, renderReportsTab } from '../workspace/view-reports.js';

test('Thread Inspector renders full context, trigger, Twin burst lines, KB excerpts and follow-up box', () => {
  const html = renderThreadInspector({
    target: 'Samir Patel',
    subtitle: '1:1 DM · Teams',
    outcomeBadge: ['Auto-sent (Burst ×2)', 'success'],
    at: '09:42',
    playbook: 'peer-short',
    confidence: '95%',
    why: 'Verified in release note.',
    kbExcerpts: [{ path: 'notes/release.md', excerpt: 'v2.2.0 shipped proxy flag.' }],
    thread: [
      { who: 'Samir Patel', at: '09:40', role: 'context', text: 'Checking Sequoia logs' },
      { who: 'Samir Patel', at: '09:41', role: 'trigger', text: 'Did v2.2.0 keep the proxy flag?' },
      { who: 'You (Twin)', at: '09:42', role: 'twin', text: 'yes, kept in PR #92' },
    ],
  });
  assert.match(html, /Triggered Rule/);
  assert.match(html, /Sent by Your Twin/);
  assert.match(html, /notes\/release\.md/);
  assert.match(html, /data-action="send-inspector-followup"/);
});

// ---------------------------------------------------------------- beyond the brief's first check
// The Reports & Briefings reader and the Thread Inspector over the Rust contract fixtures
// (automation-report-runs.json, twin-inspect.json). Every person and address is invented.
import { readFileSync } from 'node:fs';
import { coverageLabel, inspectorView } from '../workspace/twin-model.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';

const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const clone = value => JSON.parse(JSON.stringify(value));
const NOW = Date.now();
const count = (html, pattern) => (html.match(pattern) || []).length;
/** The first control tag whose attributes match `attrs` (a regex source). */
const tagWith = (html, attrs) => html.match(new RegExp(`<(?:button|textarea|input|a)\\b[^>]*${attrs}[^>]*>`))?.[0] || '';
const XSS = '<script>alert(1)</script>';
const NO_ADDRESS = /<a[\s>]|href=/;

/** The two report workflows the contract runs belong to, saved as automations. */
function automationsFor(runs) {
  const { schedule } = contract('automation');
  return runs.map(run => ({ ...clone(schedule), id: run.data.automationId, data: { ...clone(schedule.data), id: run.data.automationId, name: run.data.automationName } }));
}
/** The fixture snapshot with the contract report runs, their workflows and (optionally) more records. */
function snapshot({ runs = contract('automation-report-runs'), automations = true, extra = [] } = {}) {
  const s = buildSnapshot(NOW, { photo: false, zone: 'UTC' });
  s.records.push(...runs, ...(automations ? automationsFor(runs) : []), ...extra);
  return s;
}
/** The part of the reader after the report list. */
const reader = html => html.slice(html.indexOf('class="ws-reports-doc"'));

// ---------------------------------------------------------------- Thread Inspector

test('Thread Inspector over the contract answer: header, why, excerpts, thread in order and its actions', () => {
  const html = renderThreadInspector(inspectorView(contract('twin-inspect'), { eventId: 'act-jordan-1', zone: 'UTC' }));
  assert.match(html, /class="ws-drawer-scrim" data-action="close-inspector"/);
  assert.match(html, /<aside class="ws-drawer" role="dialog"[^>]*aria-label="Thread and reply context"/);
  assert.match(html, /<h2[^>]*>Jordan Lee<\/h2>/);
  assert.match(html, /Teams chat · close-teammates/);
  assert.match(html, /ws-badge-success[^>]*>Auto-replied/);
  assert.match(html, /Why Twin acted this way/);
  assert.match(html, />close-teammates</);
  assert.match(html, /Confidence 94% · needs 88%/);
  assert.match(html, /Verified 24h soak status from local project FAQs\./);
  // Excerpts verbatim, with their paths.
  assert.match(html, /<code>playbooks\/close-teammates\.md<\/code>/);
  assert.match(html, /Put the direct answer or link in the first line without corporate filler\./);
  // The thread: context, your line, the trigger once, two Twin lines, then the reply after.
  const order = [...html.matchAll(/class="ws-tl-msg ws-tl-([a-z]+)"/g)].map(m => m[1]);
  assert.deepEqual(order, ['context', 'mine', 'trigger', 'twin', 'twin', 'after']);
  assert.equal(count(html, /Triggered Rule/g), 1);
  assert.equal(count(html, /Sent by Your Twin/g), 2);
  assert.equal(count(html, /Sent by You</g), 1);
  assert.match(html, /6 messages/);
  // Follow-up into this thread, Open in Inbox, Tune rule / playbook, Close.
  assert.match(tagWith(html, 'data-action="send-inspector-followup"'), /data-id="act-jordan-1"[^>]*data-inspected-at="1794998500"/);
  assert.doesNotMatch(tagWith(html, 'data-action="send-inspector-followup"'), /disabled/);
  assert.match(html, /<textarea[^>]*id="inspector-followup"/);
  assert.match(tagWith(html, 'data-action="open-message"'), /data-id="msg-trig-1"/);
  assert.match(html, /Open in Inbox/);
  assert.match(tagWith(html, 'data-action="automations-tab"'), /data-tab="rules"[^>]*data-rule="rule-dm-jordan"/);
  assert.match(html, /Tune rule \/ playbook/);
  assert.ok(tagWith(html, 'data-action="close-inspector"[^>]*aria-label="Close"'));
  assert.doesNotMatch(html, NO_ADDRESS);
});

test('Thread Inspector labels each outcome: collision, held draft, dismissed, risk flags', () => {
  const base = contract('twin-inspect');
  const vm = (outcome, extra = {}, opts = {}) => inspectorView({ ...clone(base), ...extra, event: { ...clone(base.event), outcome } }, { zone: 'UTC', ...opts });
  // A prevented collision, in native's order (cancelled lines before later messages): Sent by You
  // (your earlier reply) above the cancelled Twin line; nothing sent by the Twin.
  const collision = renderThreadInspector(vm('aborted_user_replied', {
    outcomeBadge: 'Collision prevented',
    thread: [
      { at: 1794998200, id: 't', role: 'trigger', text: 'Is the room booked?', who: 'Jordan Lee' },
      { at: 1794998250, id: 'a', role: 'aborted', text: 'on it', who: 'Reply Twin (Cancelled)' },
      { at: 1794998230, id: 'y', role: 'after', text: 'Booked it already', who: 'Taylor Morgan' },
    ],
  }, { me: ['Taylor Morgan'] }));
  assert.match(collision, /ws-badge-info[^>]*>Collision prevented/);
  assert.match(collision, /Sent by You/);
  assert.match(collision, /Cancelled pre-send/);
  assert.ok(collision.indexOf('Sent by You') < collision.indexOf('Cancelled pre-send'), 'the thread reads in time order');
  assert.doesNotMatch(collision, /Sent by Your Twin/);
  // Held for approval: the draft is held for you, with its risk flags.
  const held = renderThreadInspector(inspectorView({ ...clone(base), kind: 'twin_approval', outcomeBadge: 'Held for approval', riskFlags: ['budget_or_spend'], thread: [{ at: 1, id: 'h', role: 'held', text: 'Draft reply', who: 'Reply Twin (Held)' }] }, { zone: 'UTC' }));
  assert.match(held, /ws-badge-warning[^>]*>Held for approval/);
  assert.match(held, /Draft held for you/);
  assert.match(held, /Budget or spend/);
  assert.match(held, /class="ws-tl-msg ws-tl-held"/);
  // Dismissed: the cancelled lines say it was dismissed.
  const dismissed = renderThreadInspector(vm('dismissed', { outcomeBadge: 'Dismissed', thread: [{ at: 1, id: 'd', role: 'aborted', text: 'Draft', who: 'Reply Twin (Cancelled)' }] }));
  assert.match(dismissed, /Dismissed draft/);
  assert.doesNotMatch(dismissed, /Cancelled pre-send/);
});

test('Thread Inspector for an automation run: its output, then its sources folded, Edit workflow, no follow-up', () => {
  const run = contract('automation-report-runs')[0];
  const html = renderThreadInspector(inspectorView({
    event: run.data, kind: 'automation_run', target: run.data.automationName, subtitle: 'Automation · manual', outcomeBadge: 'ok',
    at: run.data.startedAt, playbook: null, confidence: null, why: run.data.output.title, riskFlags: [],
    thread: [{ at: run.data.startedAt, id: 's', role: 'twin', text: run.data.output.summaryMarkdown, who: run.data.automationName }],
    kbExcerpts: [{ path: 'Q3 budget', excerpt: 'message' }], rule: null, inboxMessageId: null,
  }, { eventId: 'run-report-daily', zone: 'UTC' }));
  assert.match(html, /About this run/);
  // The trigger in words, not its code; the output under its own heading, before the sources it read.
  assert.match(html, /Workflow · Run now/);
  assert.doesNotMatch(html, /Automation · manual/);
  assert.match(html, /<span>Output<\/span>/);
  assert.match(html, /Workflow output/);
  assert.match(html, /<details class="ws-drawer-kb ws-drawer-sources"><summary[^>]*>[^]*Sources read \(1\)/);
  assert.ok(html.indexOf('Workflow output') < html.indexOf('Sources read'), 'output first');
  assert.match(html, /data-event="run-report-daily"/);
  assert.doesNotMatch(html, /Sent by Your Twin|Confidence/);
  assert.match(tagWith(html, 'data-action="automation-edit"'), /data-id="auto-daily-plan"/);
  assert.doesNotMatch(html, /data-action="open-message"/);
  // Nothing to reply in, so no reply box at all.
  assert.doesNotMatch(html, /send-inspector-followup|inspector-followup/);
  // summaryMarkdown is drawn as Markdown: headings, bold, no `###` or `\-` left showing.
  assert.match(html, /class="ws-tl-text ws-md ws-tl-md"><h4>Meeting Prep<\/h4>/);
  assert.match(html, /<strong>Architecture review: Connect sync<\/strong>/);
  assert.match(html, /Priority Replies &amp; Twin Catch-up/);
  assert.doesNotMatch(html, /###|\\-|\\&amp;/);
  // Then its points to act on, each with the source it cites.
  assert.match(html, /To act on \(2\)/);
  assert.match(html, /<span class="ws-run-item-text">Confirm EU rollout checklist before Architecture review<\/span><span class="ws-source-chip"[^>]*>[^]*?<span>Q3 budget<\/span>/);
  assert.ok(html.indexOf('To act on') < html.indexOf('Sources read'), 'items before the sources');
});

test('Thread Inspector draws a run output from escaped text: no HTML, links or transcript buttons', () => {
  const html = renderThreadInspector(inspectorView({
    event: { status: 'ok', automationName: 'Brief', trigger: { kind: 'manual' }, output: { items: [{ text: '<b>x</b>', sourceId: 'gone' }, { text: '  ' }] } },
    kind: 'automation_run', target: 'Brief',
    thread: [{ at: 1, id: 's', role: 'twin', who: 'Brief', text: '## <img src=x onerror=alert(1)>\n\n- [link](https://example.test) at [09:30]' }],
  }, { eventId: 'run-x', zone: 'UTC' }));
  assert.match(html, /<h3>&lt;img src=x onerror=alert\(1\)&gt;<\/h3>/);
  assert.doesNotMatch(html, /<img|<a |href=|ws-md-ts|meeting-goto-line/);
  assert.match(html, /at \[09:30\]/);
  assert.match(html, /To act on \(1\)[^]*&lt;b&gt;x&lt;\/b&gt;<\/span><\/li>/, 'an item whose source is gone has no chip; a blank one is left out');
});

test('Thread Inspector escapes every text and has no address to follow', () => {
  const html = renderThreadInspector({
    eventId: `"><img src=x>`, target: XSS, subtitle: XSS, outcomeBadge: [XSS, 'error'], at: XSS, playbook: XSS, confidence: XSS, why: XSS,
    riskFlags: [XSS], kbExcerpts: [{ path: XSS, excerpt: XSS }], inboxMessageId: XSS, ruleId: XSS, seenAt: XSS,
    thread: [{ who: XSS, at: XSS, role: 'trigger', text: XSS }, { who: XSS, at: XSS, role: 'context', text: 'a\nb', tag: [XSS, 'info'] }],
  });
  assert.doesNotMatch(html, /<script|<img/);
  assert.ok(count(html, /&lt;script&gt;/g) >= 12);
  assert.doesNotMatch(html, NO_ADDRESS);
});

// ---------------------------------------------------------------- Reports & Briefings

test('Reports reader: the history list, newest first, and the newest report open', () => {
  const s = snapshot();
  const html = renderReportsTab(s, {});
  // Two reports in the list, the weekly one (newer) selected.
  assert.equal(count(html, /data-action="select-report"/g), 2);
  assert.match(tagWith(html, 'data-action="select-report"[^>]*data-id="run-report-weekly"'), /aria-current="true"/);
  assert.match(tagWith(html, 'data-action="select-report"[^>]*data-id="run-report-daily"'), /aria-current="false"/);
  assert.ok(html.indexOf('data-id="run-report-weekly"') < html.indexOf('data-id="run-report-daily"'));
  assert.match(html, /ws-badge-success[^>]*>Weekly wins/);
  assert.match(html, /ws-badge-info[^>]*>Daily plan/);
  const doc = reader(html);
  assert.match(doc, /<h2[^>]*>Friday Weekly Output &amp; Wins<\/h2>/);
  assert.match(doc, /Week 47 · 2 milestones completed, 1 thread handled/);
  assert.match(doc, /On Today/);
  // KPI cards.
  assert.equal(count(doc, /class="ws-reports-kpi"/g), 3);
  assert.match(doc, /Completed tasks<\/span><strong class="ws-reports-kpi-value">2<\/strong><span class="ws-reports-kpi-sub">Last 7 days/);
  // Sections from their blocks, bold kept, escaped.
  assert.match(doc, /<h3 class="ws-reports-sec-title">Key Achievements<\/h3>/);
  assert.match(doc, /<h3 class="ws-reports-sec-title">Carry Into Next Week<\/h3>/);
  assert.match(doc, /Shipped <strong>Stage 6 live Graph collision lock<\/strong>/);
  // A section item with its source: Twin activity opens the inspector.
  assert.match(doc, /Post Friday engineering release recap[\s\S]*?<button[^>]*data-action="inspect-event" data-id="act-jordan-1"/);
  // Copy Markdown and Run Fresh Now.
  assert.match(tagWith(doc, 'data-action="run-copy"'), /data-id="run-report-weekly"/);
  assert.match(doc, /Copy Markdown/);
  assert.match(tagWith(doc, 'data-action="automation-run"'), /data-id="auto-weekly-wins"/);
  assert.match(doc, /Run Fresh Now/);
  assert.doesNotMatch(html, NO_ADDRESS);
});

test('Reports reader: the selected report with its linked events and suggested tasks', () => {
  const s = snapshot();
  const html = renderReportsTab(s, { selected: 'run-report-daily' });
  assert.match(tagWith(html, 'data-action="select-report"[^>]*data-id="run-report-daily"'), /aria-current="true"/);
  const doc = reader(html);
  assert.match(doc, /<h2[^>]*>09:00 Daily Plan &amp; Prep<\/h2>/);
  assert.equal(count(doc, /class="ws-reports-kpi"/g), 4);
  // Linked events: the Twin's reply opens the inspector, the mail opens in the Inbox.
  assert.match(tagWith(doc, 'data-action="inspect-event"[^>]*data-id="act-jordan-1"'), /class="ws-reports-event"/);
  assert.match(doc, /Jordan Lee · Reply Twin auto-replied/);
  assert.match(tagWith(doc, 'class="ws-reports-event"[^>]*data-action="open-message"'), /data-id="m-reply-1"/);
  // Suggested tasks, with their due dates, and one button to add them.
  assert.match(doc, /Send Q4 roadmap section 3 comments to Priya/);
  assert.match(doc, /Verify EU tenant rollout checklist/);
  assert.match(doc, /Nov 20/);
  assert.match(tagWith(doc, 'data-action="promote-report-tasks"'), /data-id="run-report-daily"/);
  assert.match(doc, /Add 2 to Tasks/);
  // While they are on their way to Tasks the button stays off, through every redraw.
  const adding = reader(renderReportsTab(snapshot(), { selected: 'run-report-daily', sending: { 'report-tasks:run-report-daily': true } }));
  assert.match(tagWith(adding, 'data-action="promote-report-tasks"'), /disabled/);
  assert.match(tagWith(adding, 'data-action="promote-report-tasks"'), /aria-busy="true"/);
  assert.doesNotMatch(tagWith(doc, 'data-action="promote-report-tasks"'), /disabled/);
});

test('Reports reader: tasks already in Tasks are marked; a run that created them has no button', () => {
  const runs = contract('automation-report-runs');
  const task = { id: 'task-x', kind: 'commitment', source: 'local', connectionId: null, workspaceId: 'personal', revision: 'r', updatedAt: 1, data: { text: 'Verify EU tenant rollout checklist', done: false } };
  let doc = reader(renderReportsTab(snapshot({ extra: [task] }), { selected: 'run-report-daily' }));
  assert.match(doc, /Add 1 to Tasks/);
  assert.match(doc, /In Tasks/);
  runs[0].data.delivered.push('tasks_created');
  runs[0].data.createdTaskIds = ['t1', 't2'];
  doc = reader(renderReportsTab(snapshot({ runs }), { selected: 'run-report-daily' }));
  assert.doesNotMatch(doc, /data-action="promote-report-tasks"/);
  assert.match(doc, /Added to Tasks when the report ran/);
});

test('Reports reader: Run Fresh Now is off while it runs and gone with its workflow; loaded pages join the list', () => {
  const s = snapshot();
  s.jobs.push({ id: 'job-r', kind: 'automation_run', state: 'running', payload: { automationId: 'auto-weekly-wins' } });
  const running = tagWith(reader(renderReportsTab(s, {})), 'data-action="automation-run"');
  assert.match(running, /disabled/);
  assert.match(reader(renderReportsTab(s, {})), /Running…/);
  assert.doesNotMatch(reader(renderReportsTab(snapshot({ automations: false }), {})), /data-action="automation-run"/);
  // An older report from a Run log page.
  const [daily] = contract('automation-report-runs');
  const older = { ...clone(daily), id: 'run-old', data: { ...clone(daily.data), startedAt: daily.data.startedAt - 86400 } };
  const html = renderReportsTab(snapshot(), { runs: [older] });
  assert.equal(count(html, /data-action="select-report"/g), 3);
});

test('Reports reader: links open through native by their index in the stored summary, only web links', () => {
  const [daily] = contract('automation-report-runs');
  const link = (text, href) => ({ text, href });
  const run = clone(daily);
  run.data.output.summaryBlocks = [
    { type: 'heading', inlines: [link('In the heading', 'https://example.test/heading')] },
    { type: 'item', inlines: [link('A', 'https://example.test/a')] },
    { type: 'item', inlines: [link('B', 'https://example.test/b'), { text: ' and ' }, link('B again', 'https://example.test/b')] },
  ];
  run.data.output.sections = [{
    heading: 'Links', bodyMarkdown: '-', items: [],
    bodyBlocks: [
      { type: 'item', inlines: [link('A', 'https://example.test/a')] },
      { type: 'item', inlines: [link('B', 'https://example.test/b'), { text: ' and ' }, link('B again', 'https://example.test/b')] },
      { type: 'paragraph', inlines: [link('Cut from the summary', 'https://example.test/missing'), link('Script', 'javascript:alert(1)')] },
    ],
  }];
  const doc = reader(renderReportsTab(snapshot({ runs: [run] }), {}));
  assert.match(tagWith(doc, 'title="https://example\\.test/a"'), /data-action="run-link" data-id="run-report-daily" data-link="1"/);
  const b = [...doc.matchAll(/data-action="run-link" data-id="run-report-daily" data-link="(\d)" title="https:\/\/example\.test\/b"/g)].map(m => m[1]);
  assert.deepEqual(b, ['2', '3']);
  assert.match(doc, /Cut from the summary/);
  assert.doesNotMatch(doc, /example\.test\/missing|javascript:/);
  assert.equal(count(doc, /data-action="run-link"/g), 3);
  assert.doesNotMatch(doc, NO_ADDRESS);
});

test('Reports reader escapes every text', () => {
  const [daily] = contract('automation-report-runs');
  const run = clone(daily);
  const o = run.data.output;
  run.data.automationName = XSS;
  Object.assign(o, { title: XSS, subtitle: XSS, kpis: [{ label: XSS, value: XSS, sub: XSS }], linkedEvents: [{ eventId: XSS, label: XSS }], suggestedTasks: [{ title: XSS, due: XSS }] });
  o.sections = [{ heading: XSS, bodyMarkdown: XSS, bodyBlocks: [{ type: 'item', inlines: [{ text: XSS, bold: true }] }], items: [{ text: XSS, sourceId: 'm-reply-1' }] }];
  run.data.sources = [{ id: 'm-reply-1', kind: 'message', title: XSS }];
  const html = renderReportsTab(snapshot({ runs: [run] }), {});
  assert.doesNotMatch(html, /<script/);
  assert.ok(count(html, /&lt;script&gt;/g) >= 11);
  assert.doesNotMatch(html, NO_ADDRESS);
});

test('Reports reader: an empty state until a workflow publishes a report', () => {
  const empty = renderReportsTab(buildSnapshot(NOW, { photo: false }), {});
  assert.match(empty, /No reports yet/);
  assert.match(tagWith(empty, 'data-action="automations-tab"'), /data-tab="workflows"/);
  assert.doesNotMatch(empty, /ws-reports-doc|select-report/);
  // A summary run (no sections) is not a report.
  assert.match(renderReportsTab(snapshot({ runs: [contract('automation-snapshot-runs')[0]], automations: false }), {}), /No reports yet/);
});

// ---------------------------------------------------------------- styles

test('every reader and inspector class has a rule in workspace.css, coloured by --ws-* tokens only', () => {
  const css = readFileSync(new URL('../workspace/workspace.css', import.meta.url), 'utf8');
  const html = renderReportsTab(snapshot(), { selected: 'run-report-daily' })
    + renderReportsTab(buildSnapshot(NOW, { photo: false }), {})
    + renderThreadInspector(inspectorView(contract('twin-inspect'), { zone: 'UTC' }))
    + renderThreadInspector({ thread: [{ role: 'held' }, { role: 'aborted' }] });
  const classes = new Set([...html.matchAll(/class="([^"]+)"/g)].flatMap(m => m[1].split(/\s+/)).filter(c => /^ws-(reports|drawer|tl-)/.test(c)));
  assert.ok(classes.size > 20);
  for (const c of classes) assert.match(css, new RegExp(`\\.${c}(?![\\w-])`), `.${c} is styled`);
  // The block these renderers own: no fixed colours, so both themes work.
  const start = css.indexOf('/* Reports & Briefings reader');
  const end = css.indexOf('/* end Reports & Briefings, Thread Inspector */');
  assert.ok(start > 0 && end > start, 'the block is marked');
  const block = css.slice(start, end);
  assert.doesNotMatch(block, /#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(/i);
  // One column under 980px, and in a narrow section.
  assert.match(block, /@media \(max-width:980px\)\{[^}]*\.ws-reports-shell\{grid-template-columns:minmax\(0,1fr\)/);
  assert.match(block, /@container \(max-width:[0-9]+px\)\{[^}]*\.ws-reports-shell\{grid-template-columns:minmax\(0,1fr\)/);
});

test('a report says what it covered: its whole period on the first run, then only what is new', () => {
  const [run] = contract('automation-report-runs');
  assert.equal(coverageLabel(run, 'UTC'), 'First run: read its whole period');
  const later = clone(run);
  later.data.coverage.from = 1795000595 - 86_400;
  assert.match(coverageLabel(later, 'UTC'), /^New since \w/);
  assert.equal(coverageLabel({ data: {} }, 'UTC'), '');
  const html = renderReportsTab(snapshot({ runs: [later] }), { selected: later.id });
  assert.match(html, /class="ws-reports-meta"[\s\S]*?New since/);
});

test('a report names each conversation read only in part, from the run record and not from Claude', () => {
  const [run] = contract('automation-report-runs');
  const cut = clone(run);
  const { readCuts } = contract('automation-run-read-cuts').data;
  cut.data.readCuts = [
    ...readCuts,
    { conversation: 'channel:T:C', label: 'Platform · #general', readBackTo: 1795035640, reason: 'budget' },
    { conversation: 'channel:T:D', label: '<b>ops</b>', readBackTo: 1795035640, reason: 'calls' },
    { conversation: '19:late@thread.v2', label: 'Late chat', readBackTo: 1795035640, reason: 'deadline' },
  ];
  const html = reader(renderReportsTab(snapshot({ runs: [cut] }), { selected: cut.id }));
  assert.match(html, /Teams chat: read back to Nov 18, (21:00|09:00 PM) only — message limit reached/);
  assert.match(html, /Platform · #general: read back to Nov 18, (21:00|09:00 PM) only — too long to show in full/);
  assert.match(html, /&lt;b&gt;ops&lt;\/b&gt;: read back to Nov 18, (21:00|09:00 PM) only — call limit reached/);
  assert.match(html, /Late chat: read back to Nov 18, (21:00|09:00 PM) only — time limit reached/);
  // No cuts: nothing said.
  assert.doesNotMatch(reader(renderReportsTab(snapshot({ runs: [run] }), { selected: run.id })), /read back to/);
});

// ---------------------------------------------------------------- the relevance digest

test('A relevance run reads in Reports as Connect\'s digest: links first, then the kept posts, with how many were kept', () => {
  const run = contract('automation-run-kept');
  const html = reader(renderReportsTab(snapshot({ runs: [run] }), { selected: run.id }));
  // The links come first, each title a button naming its index among the summary's links.
  assert.ok(html.indexOf('>Links<') < html.indexOf('>LLM chat<'));
  assert.match(tagWith(html, 'data-link="0"'), /title="https:\/\/example\.test\/release"/);
  assert.match(tagWith(html, 'data-link="1"'), /title="https:\/\/news\.example\/gpt"/);
  // Teams' card title and text, and the address under them.
  assert.match(html, /GPT-9 is out<\/strong><\/button> — The release, in short<br>https:\/\/news\.example\/gpt/);
  assert.match(html, /Asks which model to use · needs an answer/);
  assert.match(html, /Kept 2 posts</);
  assert.doesNotMatch(html, /not every post fits/);
  assert.doesNotMatch(html, NO_ADDRESS);
  // A cut list says so beside the count.
  const cut = clone(run);
  cut.data.keptCut = true;
  assert.match(reader(renderReportsTab(snapshot({ runs: [cut] }), { selected: cut.id })), /Kept 2 posts · not every post fits/);
});

test('Reports: a briefing\'s report is badged Briefing, whatever its category; other reports keep theirs', () => {
  const run = contract('automation-run-briefing');
  const daily = { ...clone(run), data: { ...clone(run.data), category: 'daily' } };
  const s = snapshot({ runs: [daily], automations: false, extra: [{ id: 'auto-briefing', kind: 'automation', data: { id: 'auto-briefing', name: 'Morning briefing', category: 'daily', briefing: { sections: [{ id: 'due', title: 'Tasks due', source: { read: 'tasksDue' } }] } } }] });
  const html = renderReportsTab(s, { selected: run.id });
  assert.match(html, /ws-reports-entry-top">[^]*?ws-badge-info[^>]*>Briefing</);
  assert.match(reader(html), /ws-badge-info[^>]*>(?:<[^>]+>)*Briefing/);
  assert.doesNotMatch(html, /Daily plan/);
});

test('Reports reader: a briefing task line with no conversation opens the task in the app', () => {
  const run = contract('automation-run-briefing');
  const doc = reader(renderReportsTab(snapshot({ runs: [run] }), { selected: run.id }));
  assert.match(doc, /<button type="button"[^>]*data-action="task-open-today" data-id="t1"[^>]*>Send the roadmap<\/button>/);
  assert.doesNotMatch(doc, NO_ADDRESS);
});
