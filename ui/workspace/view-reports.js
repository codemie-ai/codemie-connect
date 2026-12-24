// Reports & Briefings (spec 5.4.3) and the Thread & Reply Inspector (spec 5.5): pure HTML
// renderers, so node:test can import them. The view-models come from twin-model.js.
//
// A report is rendered from its stored blocks only (ruling R26): every text is escaped; a link is
// a button that names its index among the links of `output.summaryBlocks`, which native opens
// (`run-link`); a link that is not there is plain text. `summaryMarkdown` is never parsed here.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { avatar, badge, button, emptyState } from './ui.js';
import { records } from './selectors.js';
import { formatDate, formatDateTime } from './format.js';
import { renderMarkdown } from './markdown.js';
import { coverageLabel, needsMail, NEEDS_MAIL, reportCategory, reportLinkedEvents, reportRuns, reportTasks, selectedReport, sourceTarget } from './twin-model.js';

/** Why a run read a chosen conversation only in part (`automation_run.readCuts[].reason`). */
const CUT_REASONS = { cap: 'message limit reached', calls: 'call limit reached', deadline: 'time limit reached', budget: 'too long to show in full' };

/** The run record's cut lines, written by Connect and never by Claude (spec AC6):
 *  "<label>: read back to <local time> only — <reason>", one per conversation; [] when none. */
export function readCutLines(run, zone) {
  const cuts = Array.isArray(run?.data?.readCuts) ? run.data.readCuts : [];
  return cuts.map(c => `${c?.label || c?.conversation || 'Conversation'}: read back to ${formatDateTime(c?.readBackTo, zone)} only — ${CUT_REASONS[c?.reason] || 'not read in full'}`);
}

/** The cut lines as a note, or '' when the run read every conversation in full. */
export function readCutsBlock(run, zone) {
  const lines = readCutLines(run, zone);
  if (!lines.length) return '';
  return `<div class="ws-inline-note ws-run-cuts">${icon('info')}<ul>${lines.map(l => `<li>${e(l)}</li>`).join('')}</ul></div>`;
}

const TONES = new Set(['neutral', 'success', 'error', 'warning', 'info', 'purple']);
const tag = ([label, tone] = [], iconName) => badge(label, TONES.has(tone) ? tone : 'neutral', iconName);

// ---------------------------------------------------------------- Reports & Briefings

/**
 * The Reports & Briefings tab: the report history and the report being read. `uiState.selected`
 * is the run to read (else the newest); `uiState.runs` adds runs from loaded Run log pages;
 * `uiState.sending` the sends on their way (`report-tasks:<run>` keeps Add to Tasks off).
 */
export function renderReportsTab(s, uiState = {}) {
  const runs = reportRuns(s, uiState.runs);
  const run = selectedReport(runs, uiState.selected);
  if (!run) {
    return `<div class="ws-card ws-reports ws-reports-empty">${emptyState({
      iconName: 'book', title: 'No reports yet',
      text: 'Report workflows such as the 09:00 daily plan or the Friday weekly wins publish here, with their figures, sections and the threads they cite.',
      actions: button('Browse workflow templates', { action: 'automations-tab', variant: 'primary', iconName: 'spark', attrs: { 'data-tab': 'workflows' } }),
    })}</div>`;
  }
  const zone = s.settings?.timeZone;
  const adding = !!uiState.sending?.[`report-tasks:${run.id}`];
  return `<div class="ws-reports"><div class="ws-reports-shell">${historyList(s, runs, run, zone)}${reportDoc(s, run, zone, adding)}</div></div>`;
}

function historyList(s, runs, current, zone) {
  return `<nav class="ws-reports-nav" aria-label="Report history">
    <header class="ws-reports-nav-head"><h2>Reports &amp; briefings</h2>${button('New report', { action: 'automations-tab', variant: 'ghost', size: 'sm', iconName: 'plus', attrs: { 'data-tab': 'workflows' } })}</header>
    <div class="ws-reports-list">${runs.map(run => {
      const o = run.data.output;
      return `<button type="button" class="ws-reports-entry" data-action="select-report" data-id="${e(run.id)}" aria-current="${run.id === current.id}">
        <span class="ws-reports-entry-top">${tag(reportCategory(run, s))}<time>${e(formatDateTime(run.data.startedAt, zone))}</time></span>
        <strong class="ws-reports-entry-title">${e(o.title || run.data.automationName || 'Report')}</strong>
        ${o.subtitle ? `<span class="ws-reports-entry-sub">${e(o.subtitle)}</span>` : ''}
      </button>`;
    }).join('')}</div>
  </nav>`;
}

const activeRun = (s, id) => (s.jobs || []).find(j => j.kind === 'automation_run' && j.payload?.automationId === id && ['queued', 'running'].includes(j.state));

function reportDoc(s, run, zone, adding = false) {
  const d = run.data;
  const o = d.output;
  const title = o.title || d.automationName || 'Report';
  const job = activeRun(s, d.automationId);
  const workflow = records(s, 'automation').find(a => a.id === d.automationId);
  const meta = [
    tag(reportCategory(run, s), 'sparkles'),
    `<time>${e(formatDateTime(d.startedAt, zone))}</time>`,
    d.automationName ? `<span>${e(d.automationName)}</span>` : '',
    coverageLabel(run, zone) ? `<span class="ws-muted" title="A run reads only what happened since the workflow last ran">${e(coverageLabel(run, zone))}</span>` : '',
    (d.delivered || []).includes('today') ? badge('On Today', 'neutral', 'pin') : '',
    keptLabel(d) ? badge(keptLabel(d), 'info', 'sliders') : '',
  ].join('');
  const fresh = workflow
    ? button(job ? 'Running…' : 'Run Fresh Now', { action: 'automation-run', variant: 'primary', size: 'sm', iconName: 'refresh', disabled: !!job || needsMail(workflow.data), title: job ? 'This workflow is running' : needsMail(workflow.data) ? NEEDS_MAIL : 'Run this workflow again now', attrs: { 'data-id': d.automationId } })
    : '';
  return `<article class="ws-reports-doc" aria-label="${e(title)}">
    <header class="ws-reports-head">
      <div class="ws-reports-head-main">
        <div class="ws-reports-meta">${meta}</div>
        <h2 class="ws-reports-title">${e(title)}</h2>
        ${o.subtitle ? `<p class="ws-reports-subtitle">${e(o.subtitle)}</p>` : ''}
      </div>
      <div class="ws-actions">${button('Copy Markdown', { action: 'run-copy', size: 'sm', iconName: 'copy', attrs: { 'data-id': run.id } })}${fresh}</div>
    </header>
    <div class="ws-reports-body">${readCutsBlock(run, zone)}${kpisHtml(o)}${sectionsHtml(s, run)}${eventsHtml(s, run)}${tasksHtml(s, run, adding)}</div>
  </article>`;
}

/** "Kept 3 posts" on a relevance run (`automation_run.kept`, written by Connect), with
 *  "· not every post fits" when the caps cut the list (`keptCut`); '' on any other run. */
function keptLabel(d) {
  if (!Array.isArray(d.kept) && !d.keptCut) return '';
  const n = Array.isArray(d.kept) ? d.kept.length : 0;
  return `Kept ${n} post${n === 1 ? '' : 's'}${d.keptCut ? ' · not every post fits' : ''}`;
}

function kpisHtml(o) {
  const kpis = (o.kpis || []).filter(k => k && (k.label || k.value));
  if (!kpis.length) return '';
  return `<div class="ws-reports-kpis">${kpis.map(k => `<div class="ws-reports-kpi"><span class="ws-reports-kpi-label">${e(k.label)}</span><strong class="ws-reports-kpi-value">${e(k.value)}</strong>${k.sub ? `<span class="ws-reports-kpi-sub">${e(k.sub)}</span>` : ''}</div>`).join('')}</div>`;
}

const WEB = /^https?:\/\//i;
/**
 * Gives each link of the run's sections its index among the links of `output.summaryBlocks`
 * (native's `automation_run_link` counts those), in reading order; -1 when the summary lacks it
 * (a heading's own link comes first there; the combined summary may be cut short).
 */
function linkIndexer(run) {
  const links = (run.data.output.summaryBlocks || []).flatMap(b => (b?.inlines || []).filter(i => i?.href != null).map(i => String(i.href)));
  let from = 0;
  return href => {
    const n = links.indexOf(href, from);
    if (n >= 0) from = n + 1;
    return n;
  };
}

function inlinesHtml(inlines, runId, linkIndex) {
  return (inlines || []).map(inline => {
    let html = e(inline?.text).replace(/\n/g, '<br>');
    if (inline?.italic) html = `<em>${html}</em>`;
    if (inline?.bold) html = `<strong>${html}</strong>`;
    // A briefing's task with no conversation opens the task (never an address, not a counted link).
    if (inline?.href == null && inline?.taskId != null) return `<button type="button" class="ws-run-link" data-action="task-open-today" data-id="${e(inline.taskId)}">${html}</button>`;
    if (inline?.href == null || !WEB.test(String(inline.href))) return html;
    const n = linkIndex(String(inline.href));
    // A button, never an <a href>: nothing can navigate the app window to an address Claude wrote.
    return n < 0 ? html : `<button type="button" class="ws-run-link" data-action="run-link" data-id="${e(runId)}" data-link="${n}" title="${e(inline.href)}">${html}</button>`;
  }).join('');
}

function blocksHtml(blocks, runId, linkIndex) {
  const out = [];
  let list = [];
  const flush = () => {
    if (list.length) out.push(`<ul class="ws-reports-bullets">${list.join('')}</ul>`);
    list = [];
  };
  for (const b of blocks || []) {
    const html = inlinesHtml(b?.inlines, runId, linkIndex);
    if (b?.type === 'item') {
      list.push(`<li>${html}</li>`);
      continue;
    }
    flush();
    out.push(b?.type === 'heading' ? `<h4 class="ws-reports-subhead">${html}</h4>` : `<p>${html}</p>`);
  }
  flush();
  return out.join('');
}

const CHIP_ICON = { message: 'mail', event: 'calendar', meeting: 'meetings', commitment: 'check-circle', note: 'note', twin_activity: 'spark', twin_approval: 'shield', automation_run: 'automations' };
const OPEN_LABEL = { 'inspect-event': 'Inspect thread', 'open-message': 'Open in Inbox', event: 'Open the meeting', 'meeting-open': 'Open the meeting' };

/** A cited source as a chip: Twin activity opens the inspector, what is still in Connect opens there. */
function sourceChip(s, run, id) {
  const cited = (run.data.sources || []).find(x => x.id === id);
  const { kind, action } = sourceTarget(s, run, id);
  if (!cited && !kind) return '';
  const iconName = kind === 'message' && cited?.channel === 'chat' ? 'chat' : CHIP_ICON[kind] || 'info';
  const label = `${icon(iconName)}<span>${e(cited?.title || 'Source')}</span>`;
  return action
    ? `<button type="button" class="ws-source-chip" data-action="${action}" data-id="${e(id)}" title="${OPEN_LABEL[action]}">${label}</button>`
    : `<span class="ws-source-chip">${label}</span>`;
}

function sectionsHtml(s, run) {
  const linkIndex = linkIndexer(run);
  return run.data.output.sections.map(sec => {
    const items = (sec?.items || []).filter(item => item?.text);
    return `<section class="ws-reports-sec">
      <h3 class="ws-reports-sec-title">${e(sec?.heading)}</h3>
      <div class="ws-reports-text">${blocksHtml(sec?.bodyBlocks, run.id, linkIndex)}</div>
      ${items.length ? `<ul class="ws-reports-points">${items.map(item => `<li class="ws-reports-point"><span class="ws-reports-point-text">${e(item.text)}</span>${item.sourceId ? sourceChip(s, run, item.sourceId) : ''}</li>`).join('')}</ul>` : ''}
    </section>`;
  }).join('');
}

const EVENT_ICON = { twin_activity: 'spark', twin_approval: 'shield', automation_run: 'automations', message: 'mail', event: 'calendar', meeting: 'meetings' };

function eventsHtml(s, run) {
  const events = reportLinkedEvents(s, run);
  if (!events.length) return '';
  return `<section class="ws-reports-sec">
    <h3 class="ws-reports-sec-title">Threads &amp; events</h3>
    <ul class="ws-reports-events">${events.map(ev => {
      const body = `${icon(EVENT_ICON[ev.kind] || 'info')}<span class="ws-reports-event-label">${e(ev.label)}</span>`;
      if (!ev.action) return `<li><span class="ws-reports-event ws-reports-event-gone" title="No longer in Connect">${body}</span></li>`;
      return `<li><button type="button" class="ws-reports-event" data-action="${ev.action}" data-id="${e(ev.eventId)}">${body}<span class="ws-reports-event-go">${OPEN_LABEL[ev.action]}${icon('arrow')}</span></button></li>`;
    }).join('')}</ul>
  </section>`;
}

/** "Due Nov 20" for a `YYYY-MM-DD` date. */
const dueLabel = due => (/^\d{4}-\d{2}-\d{2}$/.test(due || '') ? `<span class="ws-reports-task-due">Due ${e(formatDate(`${due}T00:00:00Z`, 'UTC'))}</span>` : '');

function tasksHtml(s, run, adding = false) {
  const { tasks, pending, created } = reportTasks(s, run);
  if (!tasks.length) return '';
  const note = text => `<p class="ws-reports-note">${icon('check-circle')}<span>${text}</span></p>`;
  const foot = created ? note('Added to Tasks when the report ran.')
    : pending ? button(`Add ${pending} to Tasks`, { action: 'promote-report-tasks', variant: 'primary', size: 'sm', iconName: 'plus', disabled: adding, attrs: { 'data-id': run.id, ...(adding ? { 'aria-busy': 'true' } : {}) } })
      : note('All of them are in Tasks.');
  return `<section class="ws-reports-sec">
    <h3 class="ws-reports-sec-title">Suggested tasks</h3>
    <ul class="ws-reports-tasks">${tasks.map(t => `<li class="ws-reports-task">${icon('tasks')}<span class="ws-reports-task-title">${e(t.title)}</span>${dueLabel(t.due)}${t.inTasks ? badge('In Tasks', 'success', 'check') : ''}</li>`).join('')}</ul>
    <footer class="ws-reports-foot">${foot}</footer>
  </section>`;
}

// ---------------------------------------------------------------- Thread & Reply Inspector

const ROLE_TAG = {
  trigger: ['Triggered Rule', 'warning', 'automations'],
  twin: ['Sent by Your Twin', 'success', 'spark'],
  mine: ['Sent by You', 'info', 'check'],
  held: ['Draft held for you', 'warning', 'clock'],
  aborted: ['Cancelled pre-send', 'neutral', 'shield'],
  after: ['Later in thread', 'neutral'],
};
const CHANNEL_ICON = { mail: 'mail', channel: 'users' };
const SOURCE_ICON = { event: 'calendar', commitment: 'check-circle', note: 'note' };

/** A run's points to act on, each with the title of the source it cites. */
function outputItems(items) {
  if (!items.length) return '';
  const chip = src => `<span class="ws-source-chip" title="The source Claude cited">${icon(src.kind === 'message' ? (src.channel === 'chat' ? 'chat' : 'mail') : SOURCE_ICON[src.kind] || 'info')}<span>${e(src.title)}</span></span>`;
  return `<div class="ws-tl-items"><span class="ws-field-label">To act on (${items.length})</span>
      <ul class="ws-run-items">${items.map(i => `<li><span class="ws-run-item-text">${e(i.text)}</span>${i.source ? chip(i.source) : ''}</li>`).join('')}</ul>
    </div>`;
}

// A citation names its source and title (`{source, title}`) or, in older records, a file path.
const kbLabel = k => (k.source ? `${k.source}${k.title ? ` — ${k.title}` : ''}` : k.path);

/**
 * The slide-over Thread & Reply Inspector for `inspectorView`'s view-model: why the Twin acted
 * (playbook, confidence, reasoning, risk flags, the excerpts it read), the conversation in order
 * with the trigger and the Twin's lines marked, a follow-up into the thread, Open in Inbox and
 * Tune rule / playbook (Edit workflow for a run).
 */
export function renderThreadInspector(vm = {}) {
  const run = vm.kind === 'automation_run';
  const thread = vm.thread || [];
  const kb = vm.kbExcerpts || [];
  const flags = vm.riskFlags || [];
  const can = vm.canFollowUp !== false;
  const target = vm.target || 'Conversation';
  const who = run
    ? `<span class="ws-drawer-icon">${icon('automations')}</span>`
    : avatar({ name: target, size: 36, className: 'ws-drawer-avatar' });
  const head = `<header class="ws-drawer-head">
      ${who}
      <div class="ws-drawer-heading">
        <div class="ws-drawer-title"><h2>${e(target)}</h2>${tag(vm.outcomeBadge || ['Activity', 'neutral'])}</div>
        <p class="ws-drawer-sub">${icon(run ? 'automations' : CHANNEL_ICON[vm.channel] || 'chat')}<span>${e([vm.subtitle, vm.at].filter(Boolean).join(' · '))}</span></p>
      </div>
      ${button('', { action: 'close-inspector', variant: 'ghost', iconName: 'close', title: 'Close' })}
    </header>`;
  const why = `<section class="ws-drawer-sec ws-drawer-why">
      <header class="ws-drawer-sec-head"><h3>${icon(run ? 'info' : 'sparkles')}<span>${run ? 'About this run' : 'Why Twin acted this way'}</span></h3>
        <span class="ws-drawer-chips">${vm.playbook ? badge(vm.playbook, 'neutral', 'skill') : ''}${vm.confidence ? badge(`Confidence ${vm.confidence}${vm.threshold ? ` · needs ${vm.threshold}` : ''}`, 'info') : ''}</span>
      </header>
      ${vm.why ? `<p class="ws-drawer-why-text">${e(vm.why)}</p>` : ''}
      ${flags.length ? `<div class="ws-drawer-flags">${flags.map(f => badge(f, 'warning', 'alert')).join('')}</div>` : ''}
      ${kb.length && !run ? `<div class="ws-drawer-kb"><span class="ws-field-label">Knowledge &amp; style excerpts</span>${kb.map(k => `<blockquote class="ws-drawer-kb-item"><code>${e(kbLabel(k))}</code>${k.excerpt ? `<p>“${e(k.excerpt)}”</p>` : ''}</blockquote>`).join('')}</div>` : ''}
    </section>`;
  // A run's output comes before what it read: a brief reads dozens of sources, folded here.
  const onlyOutput = run && thread.every(m => m.tag?.[0] === 'Workflow output');
  const heading = !run ? 'Conversation and exact reply' : onlyOutput ? 'Output' : 'Conversation and output';
  const sources = run && kb.length ? `<section class="ws-drawer-sec"><details class="ws-drawer-kb ws-drawer-sources"><summary class="ws-field-label">${icon('chevron-down')}<span>Sources read (${kb.length})</span></summary>${kb.map(k => `<blockquote class="ws-drawer-kb-item"><code>${e(kbLabel(k))}</code></blockquote>`).join('')}</details></section>` : '';
  const timeline = `<section class="ws-drawer-sec">
      <header class="ws-drawer-sec-head"><h3>${icon(run ? 'automations' : 'chat')}<span>${heading}</span></h3><span class="ws-muted ws-hint">${thread.length} message${thread.length === 1 ? '' : 's'}</span></header>
      <ol class="ws-tl-list">${thread.map(m => {
        const role = (ROLE_TAG[m.role] || m.role === 'context') ? m.role : 'context';
        const label = m.tag || ROLE_TAG[role];
        // A run's output is Markdown: escaped first, then a fixed set of tags (no links, no HTML).
        const text = m.tag?.[0] === 'Workflow output'
          ? `<div class="ws-tl-text ws-md ws-tl-md">${renderMarkdown(m.text, { times: false })}</div>`
          : `<p class="ws-tl-text">${e(m.text)}</p>`;
        return `<li class="ws-tl-msg ws-tl-${role}">
          <div class="ws-tl-head"><strong class="ws-tl-who">${e(m.who)}</strong>${label ? tag(label, m.tag ? undefined : label[2]) : ''}<time class="ws-tl-at">${e(m.at)}</time></div>
          ${text}
        </li>`;
      }).join('')}</ol>
      ${run ? outputItems(vm.outputItems || []) : ''}
    </section>`;
  const followup = `<section class="ws-drawer-sec ws-drawer-followup">
      <label class="ws-field-label" for="inspector-followup">${icon('reply')}<span>Send a follow-up into this thread</span></label>
      <div class="ws-drawer-followup-row">
        <textarea class="ws-textarea" id="inspector-followup" name="inspector-followup" rows="2" placeholder="A follow-up or a correction, sent as you"${can ? '' : ' disabled'}></textarea>
        ${button('Send', { action: 'send-inspector-followup', variant: 'primary', size: 'sm', iconName: 'reply', disabled: !can, attrs: { 'data-id': vm.eventId || '', 'data-inspected-at': vm.seenAt ?? undefined } })}
      </div>
      <small class="ws-field-hint">${can ? 'Connect checks the thread for newer replies before it sends.' : 'This event has no conversation to reply in.'}</small>
    </section>`;
  const tune = run
    ? (vm.automationId ? button('Edit workflow', { action: 'automation-edit', variant: 'ghost', size: 'sm', iconName: 'edit', attrs: { 'data-id': vm.automationId } }) : '')
    : button('Tune rule / playbook', { action: 'automations-tab', variant: 'ghost', size: 'sm', iconName: 'sliders', attrs: { 'data-tab': 'rules', 'data-rule': vm.ruleId || undefined } });
  const foot = `<footer class="ws-drawer-foot">
      <div class="ws-actions">${vm.inboxMessageId ? button('Open in Inbox', { action: 'open-message', size: 'sm', iconName: 'inbox', attrs: { 'data-id': vm.inboxMessageId } }) : ''}${tune}</div>
      ${button('Done', { action: 'close-inspector', size: 'sm' })}
    </footer>`;
  // A run with no conversation has nothing to reply in, so it shows no reply box.
  return `<div class="ws-drawer-scrim" data-action="close-inspector" aria-hidden="true"></div><aside class="ws-drawer" role="dialog" aria-modal="false" aria-label="Thread and reply context" data-event="${e(vm.eventId || '')}">${head}<div class="ws-drawer-body">${why}${timeline}${sources}${run && !can ? '' : followup}</div>${foot}</aside>`;
}
