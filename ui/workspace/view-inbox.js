// Inbox: Outlook + Teams in one list with a reading pane, each a page section. Lanes are
// Connect-only decisions; nothing here changes the mailbox or chat.
import { escapeHtml as e } from './store.js';
import { normalizeDock } from './dock-model.js';
import { renderDock } from './dock-view.js';
import { icon, teamsGlyph, outlookGlyph } from './icons.js';
import { avatar, badge, button, emptyState, segmented, checkbox, select } from './ui.js';
import { LANES, laneLabel, visibleMessages, decisions, connectionState, messageTitle, conversation, can, collapseChats, draftKeyOf, records, tasksDueJob } from './selectors.js';
import { formatDateTime, relativeAge } from './format.js';
import { primaryAction } from './reply-model.js';
import { listTitle } from './view-today.js';
import { defaultReadActions, defaultReplyForm } from './view-reply-default.js';
import { SNOOZE, canAnswer, confirmRow, draftPopover, errorRow, provenanceRow, replyParts, runningRow, summaryOffer, summaryParts, todoPanel } from './view-reply-parts.js';
import { provenanceLabel, claudeAvailable } from './draft-state.js';
import { askDue, addedAsks, askCommitmentId } from './summary-state.js';

const LANE_TONE = { critical: 'error', reply: 'info', waiting: 'warning', fyi: 'neutral', low: 'neutral', decisions: 'purple' };

/** Filtered messages for the list, newest first (Teams chats are collapsed by the caller). */
export function filteredMessages(s, state) {
  const all = visibleMessages(s, { archived: state.showArchived, snoozed: state.showSnoozed });
  const q = state.search.trim().toLowerCase();
  return all.filter(m => (state.channel === 'all' || (m.data.channel === 'chat' ? 'chat' : 'mail') === state.channel)
    && (!q || [m.data.title, m.data.text, m.data.from, m.data.fromAddress].some(v => String(v || '').toLowerCase().includes(q))));
}

/** Inbox's sections (spec "Page sections"): the messages, pinned to Today as "Needs your reply"
 *  (the `inbox` widget), and the message being read. */
export const INBOX_DOCK = {
  title: 'Inbox',
  tabs: {
    'inbox-list': { title: 'Messages', icon: 'mail', min: 320, w: 420, pin: 'inbox', pinTitle: 'Needs your reply' },
    'inbox-reader': { title: 'Message', icon: 'reply', min: 380, w: 720 },
  },
  initial: [['inbox-list'], ['inbox-reader']],
};

/** Inbox drawn in its sections as `ctx.dock` (`{layouts, locked}`) has them. */
export function inbox(s, ctx) {
  const sections = inboxSections(s, ctx);
  // Compact: the list alone, its rows open in place; no dock frame, so the Default layout stays.
  if (ctx.view === 'compact') return `<div class="ws-inbox-compact">${sections['inbox-list']}</div>`;
  const layout = ctx.dock?.layouts?.inbox || normalizeDock(INBOX_DOCK, null);
  return renderDock('inbox', INBOX_DOCK, layout, id => sections[id], { locked: !!ctx.dock?.locked });
}

/** The body of each Inbox section: the list with its search, lanes and filters, and the reader. */
export function inboxSections(s, ctx) {
  const { state, auth, banners } = ctx;
  const compact = ctx.view === 'compact';
  const zone = s.settings.timeZone;
  const conn = connectionState(s, auth);
  const base = filteredMessages(s, state);
  const pending = decisions(s);
  const counts = Object.fromEntries(LANES.map(([key]) => [key, key === 'decisions' ? pending.length : collapseChats(base.filter(m => m.data.lane === key)).items.length]));
  const collapsed = collapseChats(state.lane === 'decisions' ? [] : base.filter(m => m.data.lane === state.lane));
  const items = collapsed.items;
  const selected = state.lane !== 'decisions' ? items.find(m => m.id === state.selectedMessage) || null : null;

  const drafting = new Set(s.jobs.filter(j => j.kind === 'ai_draft' && ['queued', 'running'].includes(j.state)).map(j => j.payload?.draftKey));
  const more = items.length > state.inboxLimit ? button(`Show ${Math.min(200, items.length - state.inboxLimit)} more`, { action: 'inbox-more' }) : '';
  const list = state.lane === 'decisions'
    ? decisionList(pending, zone)
    : items.length && compact
      ? `<div class="ws-inbox-items" role="list" aria-label="${e(laneLabel(state.lane))}">${items.slice(0, state.inboxLimit).map(m => compactRow(s, m, zone, state, { isSelected: m.id === selected?.id, isOpen: m.id === state.openMessage, count: collapsed.counts.get(m.id), drafting: drafting.has(draftKeyOf(m)) })).join('')}${more ? `<div class="ws-list-more" role="listitem">${more}</div>` : ''}</div>`
    : items.length
      ? `<div class="ws-inbox-items" role="listbox" aria-label="${e(laneLabel(state.lane))}">${items.slice(0, state.inboxLimit).map(m => listRow(s, m, zone, m.id === selected?.id, collapsed.counts.get(m.id), drafting.has(draftKeyOf(m)))).join('')}${more ? `<div class="ws-list-more">${more}</div>` : ''}</div>`
      : `<div class="ws-inbox-empty">${emptyState(conn === 'connected'
        ? { iconName: state.lane === 'reply' ? 'check-circle' : 'inbox', title: state.search ? 'No matches' : state.lane === 'reply' ? "You're all caught up" : 'Nothing here', text: state.search ? 'Try another search or filter.' : `No ${laneLabel(state.lane).toLowerCase()} items${state.channel !== 'all' ? ` in ${state.channel === 'chat' ? 'Teams' : 'Outlook'}` : ''}.` }
        : { iconName: 'inbox', title: 'Connect Outlook and Teams', text: 'Sign in with Microsoft 365 — every message that needs you lands here automatically.', actions: conn === 'authorizing' ? '' : button('Sign in with Microsoft', { action: 'graph-connect', variant: 'primary' }) })}</div>`;

  return {
    'inbox-list': `<div class="ws-inbox-pane">
      <header class="ws-inbox-head">
        <div class="ws-inbox-title"><h1>Inbox</h1>${button('', { action: 'sync', iconName: 'refresh', variant: 'ghost', title: 'Refresh Outlook and Teams' })}</div>
        <label class="ws-search">${icon('search')}<input id="inbox-search" type="search" value="${e(state.search)}" placeholder="Search people, subjects, text" aria-label="Search Inbox" autocomplete="off"></label>
        <div class="ws-lanes" role="tablist" aria-label="Inbox lanes">${LANES.map(([key, label]) => `<button type="button" role="tab" data-action="lane" data-lane="${key}" aria-selected="${state.lane === key}" class="ws-lane ws-lane-${key}">${e(label)}${counts[key] ? `<span class="ws-count">${counts[key]}</span>` : ''}</button>`).join('')}</div>
        <div class="ws-inbox-filters">
          ${segmented([['all', 'All'], ['mail', 'Outlook'], ['chat', 'Teams']], state.channel, 'channel', 'channel', 'Source')}
          <details class="ws-menu ws-menu-right"><summary class="ws-btn ws-btn-ghost ws-btn-sm">${icon('sliders')}<span>View</span></summary><div class="ws-menu-panel">
            ${checkbox({ label: 'Show archived', action: 'show-archived', checked: state.showArchived })}
            ${checkbox({ label: 'Include snoozed', action: 'show-snoozed', checked: state.showSnoozed })}
            <hr>${button('Queue rules…', { action: 'settings-tab', variant: 'ghost', iconName: 'sliders', attrs: { 'data-tab': 'queues' } })}
          </div></details>
        </div>
      </header>
      ${banners}
      ${list}
    </div>`,
    // Compact never draws the reading pane.
    ...(compact ? {} : { 'inbox-reader': `<section class="ws-reader" aria-label="Reading pane">${selected ? reader(s, selected, zone, state) : readerEmpty(state, items.length)}</section>` }),
  };
}

function listRow(s, m, zone, isSelected, count = 0, drafting = false) {
  const d = m.data;
  const unread = d.channel === 'mail' && d.isRead === false;
  const snoozed = d.snoozedUntil > Date.now() / 1000;
  const flags = [
    drafting ? `<span class="ws-flag-ai">${icon('spark')}Drafting…</span>` : '',
    snoozed ? `<span>${icon('snooze')}Snoozed</span>` : '',
    d.acknowledgedAt ? `<span>${icon('check')}Acknowledged</span>` : '',
    d.hasAttachments ? `<span title="Attachment">${icon('attachment')}Attachment</span>` : '',
    d.flagged ? `<span>${icon('flag')}Flagged</span>` : '',
  ].join('');
  return `<button type="button" role="option" aria-selected="${isSelected}" class="ws-inbox-row${isSelected ? ' ws-selected' : ''}${unread ? ' ws-unread' : ''}" data-action="select-message" data-id="${e(m.id)}">
    <span class="ws-msg-avatar">${avatar({ name: d.from || '?', size: 36, seed: d.fromAddress || d.fromId || d.from })}<span class="ws-msg-glyph">${d.channel === 'chat' ? teamsGlyph : outlookGlyph}</span></span>
    <span class="ws-msg-main">
      <span class="ws-msg-top"><strong>${e(d.isMine ? 'You' : d.from || 'Unknown sender')}</strong>${count > 1 ? `<span class="ws-thread-count" title="${count} messages in this chat">${count}</span>` : ''}<time title="${e(formatDateTime(d.at, zone))}">${e(relativeAge(d.at, zone))}</time></span>
      <span class="ws-msg-title">${d.importance === 'high' ? `<span class="ws-imp" title="High importance">!</span>` : ''}<span class="ws-ellipsis">${e(listTitle(m, s))}</span></span>
      <span class="ws-msg-preview">${e(d.text || '')}</span>
      ${flags ? `<span class="ws-msg-flags">${flags}</span>` : ''}
    </span>
    ${unread ? '<span class="ws-unread-dot" aria-label="Unread"></span>' : ''}
  </button>`;
}

/** A Compact row: one line (unread dot, sender, title with marks, thread count, time), and under
 *  it, while it is the open one, the message's actions, summary, thread and reply. */
function compactRow(s, m, zone, state, { isSelected, isOpen, count = 0, drafting = false }) {
  const d = m.data;
  const unread = d.channel === 'mail' && d.isRead === false;
  const snoozed = d.snoozedUntil > Date.now() / 1000;
  const mark = (name, label) => `<span class="ws-crow-mark" role="img" title="${label}" aria-label="${label}">${icon(name)}</span>`;
  const marks = [
    drafting ? mark('spark', 'Drafting…') : '',
    snoozed ? mark('snooze', 'Snoozed') : '',
    d.acknowledgedAt ? mark('check', 'Acknowledged') : '',
    d.hasAttachments ? mark('attachment', 'Attachment') : '',
    d.flagged ? mark('flag', 'Flagged') : '',
  ].join('');
  const body = `crow-${m.id}`;
  // Line 1 names the chat (or the mail's sender); line 2 is "<Sender>: <last text>", the sender left
  // out when it is the header name.
  const chat = d.channel === 'chat';
  const sender = d.isMine ? 'You' : d.from || 'Unknown sender';
  const header = chat ? messageTitle(m, s) : sender;
  const text = String(d.text || '').replace(/\s+/g, ' ').trim();
  const last = text ? (sender === header ? text : `${sender}: ${text}`) : '';
  return `<div class="ws-crow${isOpen ? ' ws-crow-open' : ''}" role="listitem"><button type="button" class="ws-inbox-row ws-inbox-row-compact${isSelected ? ' ws-selected' : ''}${unread ? ' ws-unread' : ''}" data-action="select-message" data-id="${e(m.id)}" aria-expanded="${isOpen}" aria-controls="${e(body)}"${isSelected ? ' aria-current="true"' : ''}>
    ${unread ? '<span class="ws-unread-dot" aria-label="Unread"></span>' : ''}
    <span class="ws-crow-line">
    <strong class="ws-crow-from">${e(header)}</strong>
    <span class="ws-crow-sep" aria-hidden="true">·</span>
    <span class="ws-crow-title">${chat ? '<span class="ws-ellipsis">Teams chat</span>' : `${d.importance === 'high' ? `<span class="ws-imp" title="High importance">!</span>` : ''}<span class="ws-ellipsis">${e(listTitle(m, s))}</span>`}${d.lane === 'critical' ? badge('Critical', 'error') : ''}${marks}</span>
    ${count > 1 ? `<span class="ws-thread-count" title="${count} messages in this chat">${count}</span>` : ''}
    <time title="${e(formatDateTime(d.at, zone))}">${e(relativeAge(d.at, zone))}</time>
    </span>
    ${last ? `<span class="ws-crow-last">${e(last)}</span>` : ''}
  </button>${isOpen ? '' : `<details class="ws-menu ws-menu-right ws-crow-more" data-menu="row-more-${e(m.id)}"><summary class="ws-btn ws-btn-ghost ws-btn-icon" aria-label="More actions for ${e(header)}" aria-haspopup="menu">${icon('dots')}</summary><div class="ws-menu-panel" role="menu">${moreItems(s, m, state, { rowMenu: true })}</div></details>`}${isOpen ? openRow(s, m, zone, state, body) : ''}</div>`;
}

/**
 * The open Compact row's body, and Today's open "Needs your reply" row: the unavailable note, the
 * summary, the last messages, then the composer and its action line. `today` (reply design ruling 20) is Today only: its thread caps lower than Compact's
 * (CSS) and, past 1 message, always offers Earlier — hidden until app.js finds the widget too
 * short for the header, the thread and the composer together (`.ws-msg-tight`), when it is shown
 * in place of the rest of the thread. Compact keeps Earlier only past the 12-message cap.
 * `defaultForm` (Today's "Reply inline" in Default) draws Default's own reply form, Save draft and
 * Review & send, in place of Compact's composer.
 */
export function openRow(s, m, zone, state, bodyId, { today = false, defaultForm = false } = {}) {
  const d = m.data;
  const fullThread = conversation(s, m);
  const all = state.threadAll?.has(m.id);
  const thread = all ? fullThread : fullThread.slice(-12);
  const unavailable = d.unavailable || d.deleted;
  const pastCap = fullThread.length > 12;
  const earlier = !all && (pastCap || (today && thread.length > 1))
    ? `<button type="button" class="ws-thread-earlier${pastCap ? '' : ' ws-thread-earlier-auto'}" data-action="inbox-earlier" data-id="${e(m.id)}">Earlier</button>`
    : '';
  return `<div class="ws-crow-body" id="${e(bodyId)}" data-message-id="${e(m.id)}">
    ${unavailable ? `<p class="ws-inline-note ws-warning">${icon('alert')}This item moved or was deleted in Microsoft 365. The cached text stays for your decisions.</p>` : ''}
    ${summarySection(s, m, zone, state)}
    <div class="ws-thread ws-thread-compact" data-id="${e(m.id)}">${earlier}${bubbles(s, m, thread, zone)}</div>
    ${defaultForm ? defaultReplyForm(s, m, zone, state) : composer(s, m, zone, state)}
  </div>`;
}

function readerEmpty(state, count) {
  if (state.lane === 'decisions') return emptyState({ iconName: 'shield', title: 'Decisions', text: 'Review prepared replies and events, or retry work that could not finish.' });
  return `<div class="ws-reader-empty">${emptyState({ iconName: 'mail', title: count ? 'Select a message' : 'Nothing selected', text: count ? 'Pick a conversation on the left to read it, move it or draft a reply.' : 'Messages you select appear here.' })}</div>`;
}

export function snoozeUntil(preset, nowMs = Date.now()) {
  const d = new Date(nowMs);
  if (preset === '3h') return Math.floor(nowMs / 1000) + 3 * 3600;
  if (preset === 'week') return Math.floor(nowMs / 1000) + 7 * 86400;
  d.setHours(9, 0, 0, 0);
  if (preset === 'tomorrow') d.setDate(d.getDate() + 1);
  if (preset === 'monday') d.setDate(d.getDate() + (((8 - d.getDay()) % 7) || 7));
  return Math.floor(d.getTime() / 1000);
}

// The controls of Compact's action line, and the thread both views draw.
const doneButton = (m, variant = 'secondary') => button(m.data.lifecycle === 'archived' ? 'Restore' : 'Done', { action: 'message-archive', variant, iconName: m.data.lifecycle === 'archived' ? 'inbox' : 'check', attrs: { 'data-id': m.id }, title: m.data.lifecycle === 'archived' ? 'Move back to the Inbox' : 'Archive in Connect' });
const snoozeMenu = m => `<details class="ws-menu" data-menu="reply-snooze"><summary class="ws-btn ws-btn-secondary">${icon('snooze')}<span>Snooze</span>${icon('chevron-down')}</summary><div class="ws-menu-panel" role="menu">${SNOOZE.map(([value, label]) => `<button type="button" class="ws-menu-item" role="menuitem" data-action="message-snooze" data-id="${e(m.id)}" data-preset="${value}">${e(label)}</button>`).join('')}</div></details>`;
const ackButton = m => (m.data.lane === 'critical' && !m.data.acknowledgedAt ? button('Acknowledge', { action: 'message-ack', variant: 'danger', iconName: 'bell', attrs: { 'data-id': m.id } }) : '');
const laneSelect = m => select(LANES.filter(([k]) => k !== 'decisions'), m.data.lane, { 'data-action': 'message-lane', 'data-id': m.id, 'aria-label': 'Move to lane' });
const bubbles = (s, m, thread, zone) => thread.map(t => `<div class="ws-bubble${t.id === m.id ? ' ws-current' : ''}${t.data.isMine ? ' ws-mine' : ''}">
      <div class="ws-bubble-head">${avatar({ name: t.data.isMine ? (s.connection?.displayName || 'You') : t.data.from || '?', photo: t.data.isMine ? s.connection?.photo : null, size: 24, seed: t.data.fromAddress || t.data.fromId || t.data.from })}<strong>${e(t.data.isMine ? 'You' : t.data.from || 'Unknown')}</strong><time>${e(formatDateTime(t.data.at, zone))}</time></div>
      <div class="ws-bubble-body">${e(t.data.text || '(No preview available — open the original for full content.)')}</div>
    </div>`).join('');

function reader(s, m, zone, state = {}) {
  const d = m.data;
  const isChat = d.channel === 'chat';
  const fullThread = conversation(s, m);
  const thread = fullThread.slice(-12);
  const unavailable = d.unavailable || d.deleted;
  const recipients = (d.to || []).map(r => r.emailAddress?.name || r.emailAddress?.address).filter(Boolean);
  return `<article class="ws-read" data-message-id="${e(m.id)}">
    <header class="ws-read-head">
      <div class="ws-read-badges">${badge(laneLabel(d.lane), LANE_TONE[d.lane] || 'neutral')}${badge(isChat ? 'Teams' : 'Outlook', 'neutral')}${d.lifecycle === 'archived' ? badge('Archived', 'neutral', 'archive') : ''}${d.snoozedUntil > Date.now() / 1000 ? badge(`Snoozed until ${formatDateTime(d.snoozedUntil, zone)}`, 'warning', 'snooze') : ''}</div>
      <h2>${e(isChat && messageTitle(m, s) === d.from ? `Chat with ${d.from}` : messageTitle(m, s))}</h2>
      <div class="ws-read-from">
        ${avatar({ name: d.from || '?', size: 40, seed: d.fromAddress || d.fromId || d.from })}
        <div><strong>${e(d.isMine ? 'You' : d.from || 'Unknown sender')}</strong>${d.fromAddress ? `<span>${e(d.fromAddress)}</span>` : ''}${recipients.length ? `<span class="ws-muted">To ${e(recipients.slice(0, 4).join(', '))}${recipients.length > 4 ? ` +${recipients.length - 4}` : ''}</span>` : ''}</div>
        <time>${e(formatDateTime(d.at, zone))}</time>
      </div>
      ${defaultReadActions(s, m, state)}
    </header>
    ${unavailable ? `<p class="ws-inline-note ws-warning">${icon('alert')}This item moved or was deleted in Microsoft 365. The cached text stays for your decisions.</p>` : ''}
    ${d.reason ? `<p class="ws-inline-note">${icon('info')}<span><strong>Why it's here:</strong> ${e(d.reason)}</span></p>` : ''}
    ${summarySection(s, m, zone, state)}
    <div class="ws-thread">${bubbles(s, m, thread, zone)}</div>
    ${defaultReplyForm(s, m, zone, state)}
  </article>`;
}

// ---------------------------------------------------------------- thread summary (DESIGN 6.5)

function summarySection(s, m, zone, state) {
  const { key, summary, job, running, failure } = summaryParts(s, m, state);
  if (!summary) {
    if (running) return `<section class="ws-summary ws-summary-pending" aria-label="Thread summary">${runningRow(job, { verb: 'Summarizing', hint: 'You can keep reading.' })}</section>`;
    return failure ? `<section class="ws-summary ws-summary-pending" aria-label="Thread summary">${errorRow(job, failure)}</section>` : '';
  }
  const d = summary.data;
  const open = !state.summaryUi?.[key]?.collapsed;
  const added = addedAsks(key, d.asks, records(s, 'commitment'));
  const asks = (d.asks || []).map((ask, i) => {
    const due = askDue(ask.due, zone);
    return `<li class="ws-summary-ask">
        <span class="ws-summary-ask-text">${e(ask.text)}${due ? `<span class="ws-summary-due">${icon('clock')}Due ${e(due)}</span>` : ''}</span>
        ${added[i]
    ? `<span class="ws-summary-added" role="status">${icon('check')}Added</span>`
    : button('Add to tasks', { action: 'summary-ask-commit', size: 'sm', iconName: 'check-circle', attrs: { 'data-index': i, 'data-key': key, 'data-ask': askCommitmentId(key, ask) } })}
      </li>`;
  }).join('');
  const p = d.provenance || {};
  const refresh = (variant) => button('Refresh', { action: 'ai-summarize', variant, size: 'sm', iconName: 'refresh', title: 'Summarize again with the newest messages', disabled: running, attrs: { 'data-id': m.id } });
  return `<section class="ws-summary${d.stale ? ' ws-summary-stale' : ''}" aria-label="Thread summary" data-key="${e(key)}">
    <header class="ws-summary-head">
      <h3>${icon('spark')}Summary</h3>
      <button type="button" class="ws-summary-toggle" data-action="summary-toggle" data-key="${e(key)}" aria-expanded="${open}" aria-controls="summary-body" aria-label="Summary" title="Collapse or expand the summary">${icon('chevron-down')}</button>
    </header>
    <div class="ws-summary-body" id="summary-body"${open ? '' : ' hidden'}>
      <p class="ws-summary-text">${e(d.text)}</p>
      ${d.asks?.length ? `<div class="ws-summary-asks"><span class="ws-field-label">Asked of you</span><ul>${asks}</ul></div>` : ''}
      ${running ? runningRow(job, { verb: 'Summarizing', hint: '' }) : ''}
      ${failure ? errorRow(job, failure) : ''}
      ${d.stale && !running && !failure ? `<p class="ws-summary-stale-note" role="status">${icon('info')}<span>New messages since this summary.</span>${refresh('secondary')}</p>` : ''}
      <div class="ws-draft-provenance-row ws-summary-foot">
        <span class="ws-draft-source">${icon('spark')}<span>${e(provenanceLabel(p, 'Summarized'))}</span></span>
        ${p.partialText ? `<span class="ws-draft-partial" title="Connect could read only the preview of some Outlook messages, so the summary may miss details.">${icon('info')}Preview text only</span>` : ''}
        ${(d.stale && !running) || failure ? '' : `<span class="ws-draft-provenance-actions">${refresh('ghost')}</span>`}
      </div>
    </div>
  </section>`;
}

// ---------------------------------------------------------------- reply box and drafts (DESIGN 6.4)

/** What ends an open row: the reply form, or for your own Outlook message the action line alone
 *  (Default's form is view-reply-default.js's). */
const composer = (s, m, zone, state) => replyForm(s, m, zone, state) || replyBar(s, m, state);

/**
 * Compact's composer (DESIGN 6.4), in its Inbox and in Today's open row: the running,
 * failure and "Replace your text?" rows, the box with its ✦ hint, provenance, "Before you send",
 * the change line and the action line. Your own Outlook message cannot be answered: no form (the
 * view draws the action line alone, with Done as its primary).
 */
function replyForm(s, m, zone, state) {
  if (!canAnswer(m)) return '';
  const { unavailable, key, ui, ai, job, box, running, failure, showAi } = replyParts(s, m, state);
  const hint = !box.text && !running && !unavailable;
  const popover = state.draftPopover?.key === key ? draftPopover(m, state) : '';
  return `<form class="ws-reply${showAi || running ? ' ws-reply-ai' : ''}" data-form="reply" data-id="${e(m.id)}" data-key="${e(key)}">
      ${running ? runningRow(job) : ''}
      ${failure ? errorRow(job, failure) : ''}
      ${box.confirm ? confirmRow(m, box.confirm) : ''}
      <div class="ws-reply-box">
        <textarea id="reply-body" class="ws-textarea" name="body" maxlength="20000" aria-label="Your reply"${hint ? ' aria-describedby="reply-hint"' : ''}${unavailable ? ' placeholder="This item moved or was deleted." disabled' : ''}>${e(box.text)}</textarea>
        ${replyHint(state, { running, unavailable, hidden: !hint })}
      </div>
      ${showAi ? provenanceRow(s, m, ai, ui, zone, running) : ''}
      ${todoPanel(box.text, ai?.data.text, showAi ? ai.data.questions : [])}
      ${box.text ? changeLine({ disabled: running || unavailable }) : ''}
      ${replyBar(s, m, state, { empty: !box.text.trim(), locked: running || !!unavailable })}
      ${popover}
    </form>`;
}

/**
 * "Write a reply, or ✦ draft with AI" over the empty box (✦ set up AI with no Claude ready). Only
 * the link takes clicks; the words let them through to the box. The controller toggles `hidden`
 * as the user types.
 */
export function replyHint(state, { running = false, unavailable = false, hidden = false } = {}) {
  const link = claudeAvailable(state.ai)
    ? '<button type="button" class="ws-reply-hint-link" data-action="ai-draft-quick" aria-label="Draft a reply with AI">✦ draft with AI</button>'
    : '<button type="button" class="ws-reply-hint-link" data-action="ai-open-settings" title="No Claude is ready to draft on this Mac yet">✦ set up AI</button>';
  return `<div class="ws-reply-hint" id="reply-hint"${hidden || running || unavailable ? ' hidden' : ''}><span>Write a reply, or </span>${link}</div>`;
}

/** The change line under a box with text: words for Claude, sent with the current text. */
export function changeLine({ disabled = false } = {}) {
  return `<div class="ws-reply-change">
        <input id="reply-change" class="ws-input" type="text" maxlength="1000" placeholder="✦ Tell AI what to change" aria-label="Tell AI what to change" autocomplete="off"${disabled ? ' disabled' : ''}>
        ${button('Change', { action: 'ai-draft-change', size: 'sm', disabled })}
      </div>`;
}

const menuItem = (action, iconName, label, attrs = {}) => `<button type="button" class="ws-menu-item" role="menuitem" data-action="${action}"${Object.entries(attrs).map(([k, v]) => (v === true ? ` ${k}` : v == null || v === false ? '' : ` ${k}="${e(v)}"`)).join('')}>${icon(iconName)}<span>${e(label)}</span></button>`;

/** The per-message actions of the ⋯ menus: the open row's reply bar and the Compact row's own. */
function moreItems(s, m, state, { locked = false, rowMenu = false } = {}) {
  const d = m.data;
  const isChat = d.channel === 'chat';
  const ack = ackButton(m);
  const p = primaryAction(s, m);
  const allowed = can(s, isChat ? 'chat_send' : 'mail_send');
  const draftable = isChat || !d.isMine;
  const unavailable = d.unavailable || d.deleted;
  const thread = conversation(s, m);
  return [
    p.kind === 'done' ? '' : menuItem('message-archive', d.lifecycle === 'archived' ? 'inbox' : 'check', d.lifecycle === 'archived' ? 'Restore' : 'Done', { 'data-id': m.id }),
    ack ? `<span class="ws-menu-label">Snooze</span>${SNOOZE.map(([value, label]) => menuItem('message-snooze', 'snooze', label, { 'data-id': m.id, 'data-preset': value })).join('')}` : '',
    // Draft options and Summarize work on the open row's form and summary, so a closed row's ⋯ leaves them out.
    !rowMenu && draftable && !unavailable && claudeAvailable(state.ai) ? menuItem('ai-draft-options', 'spark', 'Draft options…', { 'data-id': m.id, disabled: locked }) : '',
    !rowMenu && summaryOffer(s, m, state, { thread, unavailable }) ? menuItem('ai-summarize', 'spark', 'Summarize', { 'data-id': m.id }) : '',
    d.url ? menuItem('source', 'external', allowed ? (isChat ? 'Open in Teams' : 'Open in Outlook') : (isChat ? 'Reply in Teams ↗' : 'Reply in Outlook ↗'), { 'data-kind': 'message', 'data-id': m.id }) : '',
    `<label class="ws-menu-field"><span>Move to lane</span>${laneSelect(m)}</label>`,
    menuItem('commitment', 'check-circle', 'Add a task', { 'data-id': m.id }),
  ].join('');
}

/**
 * The action line (DESIGN 6.4): exactly three controls — the primary named action (Send to …,
 * Copy reply or Done), Snooze ▾ (Acknowledge on an unacknowledged critical message) and ⋯ — then
 * the status line. `empty`: the box has no text; `locked`: a draft runs or the item is gone.
 */
export function replyBar(s, m, state, { empty = true, locked = false } = {}) {
  const d = m.data;
  const isChat = d.channel === 'chat';
  const key = draftKeyOf(m);
  const p = primaryAction(s, m);
  const ack = ackButton(m);
  const allowed = can(s, isChat ? 'chat_send' : 'mail_send');
  // The send and copy buttons wait for text; the controller keeps `disabled` in step as the user
  // types, except while a send is `data-locked` (a draft runs, the item is gone).
  // Send is a plain button, never a submit: Enter on a field in the reply form (a checkbox, the
  // lane select) must not reach it through implicit submission. Only a click or armed ⌘↩ sends.
  const lockAttrs = { 'data-id': m.id, 'data-needs-text': '', ...(locked ? { 'data-locked': '' } : {}) };
  const primary = p.kind === 'send'
    ? button(p.label, { action: 'reply-send', variant: 'primary', iconName: 'reply', title: p.title, disabled: empty || locked, attrs: { 'aria-label': `${p.label}, ${isChat ? 'Teams' : 'Outlook'}`, ...lockAttrs } })
    : p.kind === 'copy'
      ? button(p.label, { action: 'reply-copy', variant: 'primary', iconName: 'copy', title: `Copy the reply to paste it in ${isChat ? 'Teams' : 'Outlook'}`, disabled: empty, attrs: { 'data-id': m.id, 'data-needs-text': '' } })
      : doneButton(m, 'primary');
  const items = moreItems(s, m, state, { locked });
  return `<div class="ws-reply-bar" role="group" aria-label="Reply actions">${primary}${ack || snoozeMenu(m)}<details class="ws-menu" data-menu="reply-more"><summary class="ws-btn ws-btn-ghost ws-btn-icon" aria-label="More actions" aria-haspopup="menu">${icon('dots')}</summary><div class="ws-menu-panel" role="menu">${items}</div></details>${replyStatusHtml(state.replyStatus?.[key], m)}</div>`;
}

/**
 * The action line's status: a plain line ("Saved on this device", "Sending…"), or `{ text, tone,
 * url }` — after a send, "Sent to …" with "Open in Teams ↗" / "Open in Outlook ↗"; a failure in
 * the error tone.
 */
export function replyStatusHtml(status, m) {
  const s = typeof status === 'string' ? { text: status } : status || { text: '' };
  const where = m.data.channel === 'chat' ? 'Teams' : 'Outlook';
  const link = s.url ? ` <button type="button" class="ws-link" data-action="source" data-kind="message" data-id="${e(m.id)}">Open in ${where} ↗</button>` : '';
  return `<span class="ws-reply-status${s.tone === 'error' ? ' ws-reply-status-error' : ''}" role="status">${e(s.text || '')}${link}</span>`;
}

function decisionList(pending, zone) {
  if (!pending.length) {
    return `<div class="ws-inbox-empty">${emptyState({ iconName: 'shield', title: 'No decisions waiting', text: 'Prepared replies, events and work that needs a retry show up here. Nothing is sent automatically.' })}</div>`;
  }
  const label = { sync: 'Refresh Microsoft sources', reminder: 'Reminder', notification: 'Critical alert', calendar_window: 'Calendar period' };
  return `<div class="ws-inbox-items">${pending.map(r => r.kind === 'action'
    ? `<div class="ws-decision">${badge(r.data.state.replace('_', ' '), r.data.state === 'prepared' ? 'info' : 'warning')}<div><strong>${e(r.data.review?.title || 'Prepared action')}</strong><p>${e(r.data.message || 'Review before it expires.')}</p></div>${button('Review', { action: 'action-detail', variant: 'primary', attrs: { 'data-id': r.id } })}</div>`
    : `<div class="ws-decision">${badge(r.state, r.state === 'failed' ? 'error' : 'warning')}<div><strong>${e(tasksDueJob(r) ? 'Tasks due today' : label[r.kind] || r.kind)}</strong><p>${e(r.result || '')}</p><small class="ws-muted">${e(formatDateTime(r.dueAt, zone))}</small></div>${['notification', 'send', 'reminder'].includes(r.kind) ? button('Activity', { action: 'settings-tab', attrs: { 'data-tab': 'activity' } }) : button('Retry', { action: 'job-retry', attrs: { 'data-id': r.id } })}</div>`).join('')}</div>`;
}
