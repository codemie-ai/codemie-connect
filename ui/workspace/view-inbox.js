// Inbox: Outlook + Teams in one list with a reading pane, each a page section. Lanes are
// Connect-only decisions; nothing here changes the mailbox or chat.
import { escapeHtml as e } from './store.js';
import { normalizeDock } from './dock-model.js';
import { renderDock } from './dock-view.js';
import { icon, teamsGlyph, outlookGlyph } from './icons.js';
import { avatar, badge, button, emptyState, segmented, checkbox, select, textArea } from './ui.js';
import { LANES, laneLabel, attentionSplit, visibleMessages, decisions, connectionState, messageTitle, messageText, conversation, can, collapseChats, messageKey, draftKeyOf, draftJob, latestDraft, savedReply, summaryKeyOf, summaryFor, summaryJob, records, tasksDueJob, retryable, trackedItems, trackedBadgeText, trackedStages, keptByText } from './selectors.js';
import { formatDateTime, relativeAge } from './format.js';
import { deadlineChip, flagChip, listTitle } from './view-today.js';
import { decisionCount } from './updates-model.js';
import {
  INTENTS, TONES, LENGTHS, MAX_INSTRUCTIONS, replyBox, runningLabel, provenanceLabel, draftError, draftChoices, draftGaps, claudeAvailable, providerLabel,
  profileName, modelLabel, optionsSummary, wordDiff, claudeText,
} from './draft-state.js';

import { summaryOffered, askDue, addedAsks, askCommitmentId } from './summary-state.js';
import { PILL_MODES, autopilotArmed, conversationTarget, mailRecipientCount, replyAllDefault, ruleForConversation } from './twin-model.js';
import { IS_WINDOWS, MENU_BAR, THIS_COMPUTER } from './platform.js';
import { bubbleText, textKey } from './message-text.js';
import { mailFrame } from './mail-frame.js';
import { menu, dotsSummary } from './view-meeting-tabs.js';

/** A tracked row's move (the badge menu, `data-item` with `data-stage` or `data-done`) as the
 *  `tracked_move` operation; `mutate` is the store's (operation id and snapshot revision). */
export const trackedMove = (mutate, { item, stage, done }) => mutate('tracked_move', done ? { itemId: item, done: true } : { itemId: item, stageId: stage });

/** The flag chip's Clear (`data-item`) as the `tracked_flag_clear` operation through `mutate`. */
export const trackedFlagClear = (mutate, { item }) => mutate('tracked_flag_clear', { itemId: item });

/** `Flow · Stage` badge of a tracked row, quiet when it has had no message for 30 days. */
/** Whether a row shows its tracked badge: a hidden item shows none (its flow is off or it was done
 *  over a week ago), except a quiet one, which the Tracked filter still lists, marked. */
const badged = d => !!d.trackedItemId && (!d.trackedHidden || !!d.trackedQuiet);
const trackedBadge = (s, d) => badged(d) ?`<span class="ws-tracked-badge${d.trackedQuiet ? ' ws-tracked-quiet' : ''}" title="${e(d.trackedQuiet ? 'Quiet: no message for 30 days' : 'Tracked by a flow')}">${icon('merge')}${e(trackedBadgeText(s, d))}${d.trackedQuiet ? ' · quiet' : ''}</span>` : '';

/** The flows that kept a row's post; a tracked row shows only its stage badge. */
export const keptBadge = d => (!badged(d) && keptByText(d) ? `<span class="ws-kept-badge" title="Kept by a flow">${icon('spark')}${e(keptByText(d))}</span>` : '');

const LANE_TONE = { critical: 'error', reply: 'info', waiting: 'warning', fyi: 'neutral', low: 'neutral', decisions: 'purple' };

/** Filtered messages for the list, newest first (Teams chats are collapsed by the caller). */
export function filteredMessages(s, state) {
  const all = visibleMessages(s, { archived: state.showArchived, snoozed: state.showSnoozed, waiting: true });
  const q = state.search.trim().toLowerCase();
  return all.filter(m => (state.channel === 'all' || (m.data.channel === 'chat' ? 'chat' : 'mail') === state.channel)
    && (!q || [m.data.title, messageText(m.data), m.data.from, m.data.fromAddress].some(v => String(v || '').toLowerCase().includes(q))));
}

/** Keeps the Inbox selection on a row the list shows (the Tracked filter's rows when it is on,
 *  else the lane's), else its first row; follows a chat's conversation when its newest message
 *  changes under the selection. */
export function keepSelection(s, state) {
  if (state.lane === 'decisions' && !state.tracked) return;
  const items = state.tracked
    ? trackedItems(s, state).flatMap(g => g.items.map(i => i.row))
    : collapseChats(filteredMessages(s, state).filter(m => m.data.lane === state.lane)).items;
  const pick = items.find(m => m.id === state.selectedMessage) || items.find(m => messageKey(m) === state.selectedKey) || items[0];
  state.selectedMessage = pick?.id || null;
  state.selectedKey = pick ? messageKey(pick) : null;
}

/** The Inbox state that opens message `m` from elsewhere (Today, a flow, a report): its lane,
 *  every filter off, the message selected. */
export const openMessageState = m => ({ lane: m.data.lane || 'reply', tracked: false, channel: 'all', search: '', selectedMessage: m.id, selectedKey: messageKey(m) });

/** The tab's messages under the current filters, one entry per message (chats not collapsed). */
export function laneMessages(s, state, lane) {
  return inLane(filteredMessages(s, state), lane);
}
const inLane = (messages, lane) => messages.filter(m => m.data.lane === lane);

/** The Inbox lanes in the user's order, each shown or hidden (saved on this computer as
 *  `[{key, shown}]`). Lanes the saved list doesn't know are appended, shown; unknown keys are
 *  dropped; if nothing would show, the defaults come back. Hiding a lane hides its tab only:
 *  messages are still sorted into it and Critical alerts still notify. */
export function laneLayout(saved) {
  const known = new Map(LANES);
  const list = Array.isArray(saved) ? saved.filter(x => known.has(x?.key)) : [];
  const seen = new Set(list.map(x => x.key));
  const all = [...list.map(x => ({ key: x.key, label: known.get(x.key), shown: x.shown !== false, hideEmpty: x.hideEmpty === true })), ...LANES.filter(([k]) => !seen.has(k)).map(([key, label]) => ({ key, label, shown: true, hideEmpty: false }))];
  return all.some(x => x.shown) ? all : LANES.map(([key, label]) => ({ key, label, shown: true, hideEmpty: false }));
}

/** The tabs to draw: shown lanes, less those set to hide when empty that have nothing in them.
 *  The current lane always stays, so a tab never vanishes under the user (Mark all as done). */
export function visibleLanes(saved, counts, current) {
  return laneLayout(saved).filter(x => x.shown && (!x.hideEmpty || counts[x.key] > 0 || x.key === current));
}

/** The lane the Inbox shows: `lane` while it is shown, else (and at start, with none) the first shown. */
export function effectiveLane(saved, lane) {
  const shown = laneLayout(saved).filter(x => x.shown).map(x => x.key);
  return shown.includes(lane) ? lane : shown[0];
}

/** The body of View → Lanes…: one row per lane with show/hide and move up/down. */
export function lanesDialogBody(saved) {
  const rows = laneLayout(saved);
  return `<p class="ws-muted ws-lanes-note">Hidden lanes still sort your messages, and Critical alerts still notify you. A lane set to hide when empty comes back as soon as something lands in it.</p>
    <ol class="ws-lanes-edit">${rows.map((x, i) => `<li data-lane="${e(x.key)}">
      <input type="hidden" name="order" value="${e(x.key)}">
      ${checkbox({ name: 'shown', value: x.key, checked: x.shown, label: x.label })}
      <span class="ws-spacer"></span>
      <span class="ws-lanes-empty" title="Hide this tab while it has nothing in it">${checkbox({ name: 'hideEmpty', value: x.key, checked: x.hideEmpty, label: 'Hide when empty' })}</span>
      ${button('', { action: 'lanes-move', variant: 'ghost', size: 'sm', iconName: 'chevron-up', title: `Move ${x.label} up`, disabled: i === 0, attrs: { 'data-dir': '-1' } })}
      ${button('', { action: 'lanes-move', variant: 'ghost', size: 'sm', iconName: 'chevron-down', title: `Move ${x.label} down`, disabled: i === rows.length - 1, attrs: { 'data-dir': '1' } })}
    </li>`).join('')}</ol>`;
}

/** What View → Lanes… saves: every lane in the dialog's order, shown when ticked, and whether
 *  its tab hides while empty. */
export function lanesFromForm(order, shown, hideEmpty = []) {
  const on = new Set(shown);
  const auto = new Set(hideEmpty);
  return order.map(key => ({ key, shown: on.has(key), hideEmpty: auto.has(key) }));
}

/** Tabs that offer "Mark all as done"; Decisions holds no messages. Done on Critical
 *  acknowledges its incidents (native), with Undo and no confirmation. */
export const MARK_ALL_LANES = ['critical', 'reply', 'waiting', 'fyi', 'low'];

/** Bulk actions on everything the tab shows, read by the bar above the list. A new bulk action is
 *  one entry here: `primary` puts it on the bar as well as in its ⋯ menu, and `m365` files it under
 *  the group for actions that also change Outlook or Teams. */
export const BULK_ACTIONS = [
  { action: 'inbox-mark-all', label: 'Mark all as done', iconName: 'check-circle', primary: true, m365: false, lanes: MARK_ALL_LANES },
];

/** Ids "Mark all as done" archives: every message the tab shows that is not archived yet. */
export function markAllIds(s, state) {
  if (!MARK_ALL_LANES.includes(state.lane)) return [];
  return laneMessages(s, state, state.lane).filter(m => m.data.lifecycle !== 'archived').map(m => m.id);
}

/** Inbox's sections (spec "Page sections"): the messages, pinned to Today as "Needs your reply"
 *  (the `inbox` widget), and the message being read. */
export const INBOX_DOCK = {
  title: 'Inbox',
  tabs: {
    'inbox-list': { title: 'Messages', icon: 'mail', min: 320, w: 420, pin: 'inbox', pinTitle: 'Needs you' },
    'inbox-reader': { title: 'Message', icon: 'reply', min: 380, w: 720 },
  },
  initial: [['inbox-list'], ['inbox-reader']],
};

/** Inbox drawn in its sections as `ctx.dock` (`{layouts, locked}`) has them. */
export function inbox(s, ctx) {
  const sections = inboxSections(s, ctx);
  const layout = ctx.dock?.layouts?.inbox || normalizeDock(INBOX_DOCK, null);
  return renderDock('inbox', INBOX_DOCK, layout, id => sections[id], { locked: !!ctx.dock?.locked });
}

/** The bar above the list: how many conversations the tab shows, its primary bulk actions, and a ⋯
 *  menu holding every bulk action that applies, grouped by whether it stays in Connect. Hidden when
 *  no action applies to this tab or the tab is empty. */
function bulkBar(lane, count) {
  const actions = BULK_ACTIONS.filter(a => a.lanes.includes(lane));
  if (!actions.length || !count) return '';
  const item = a => button(a.label, { action: a.action, iconName: a.iconName, variant: 'ghost', size: 'sm' });
  const group = (title, list) => list.length ? `<p class="ws-menu-label">${e(title)}</p>${list.map(item).join('')}` : '';
  const scope = `All ${count} in ${laneLabel(lane)}`;
  return `<div class="ws-inbox-bulk" role="toolbar" aria-label="Bulk actions">
    <span class="ws-inbox-bulk-count"><strong>${count}</strong> ${count === 1 ? 'conversation' : 'conversations'}</span>
    ${actions.filter(a => a.primary).map(a => button(a.label, { action: a.action, iconName: a.iconName, variant: 'ghost', size: 'sm', title: `${a.label}: ${scope.toLowerCase()}, in Connect` })).join('')}
    <details class="ws-menu ws-menu-right" data-menu="inbox-bulk"><summary class="ws-btn ws-btn-ghost ws-btn-sm ws-btn-icon" aria-label="More bulk actions" title="More bulk actions">${icon('dots')}</summary><div class="ws-menu-panel">
      ${group(`${scope} · in Connect`, actions.filter(a => !a.m365))}${actions.some(a => a.m365) && actions.some(a => !a.m365) ? '<hr>' : ''}${group('Also changes Outlook / Teams', actions.filter(a => a.m365))}
    </div></details>
  </div>`;
}

/** The body of each Inbox section: the list with its search, lanes and filters, and the reader. */
export function inboxSections(s, ctx) {
  const { state, auth, banners } = ctx;
  const zone = s.settings.timeZone;
  const conn = connectionState(s, auth);
  const base = filteredMessages(s, state);
  const pending = decisions(s);
  // Updates (updates-model.js) lead Decisions; a quiet one ("updated") is shown, not counted.
  const updates = ctx.updates?.items || [];
  const rows = Object.fromEntries(LANES.map(([key]) => [key, key === 'decisions' ? pending.length + decisionCount(updates) : collapseChats(inLane(base, key)).items.length]));
  // Critical and Needs reply are counted: they show the attention split, the same rule as the
  // Inbox badge and the menu bar, as "x of y" (filtered of unfiltered) under a filter. Show
  // archived is the archive view: nothing in it is counted, so every tab shows its plain rows.
  // Hiding an empty tab and the bulk bar go by the rows the list holds.
  const counted = state.showArchived ? [] : COUNTED;
  const counts = { ...rows, ...(state.showArchived ? {} : countedBadges(s, state, base)) };
  // The Tracked filter: one entry per tracked item, grouped by flow, instead of a lane's rows.
  const tracked = trackedItems(s, state);
  const trackedOn = !!state.tracked;
  const collapsed = trackedOn ? { items: tracked.flatMap(g => g.items.map(i => i.row)), counts: new Map() } : collapseChats(state.lane === 'decisions' ? [] : inLane(base, state.lane));
  const bulk = trackedOn ? '' : bulkBar(state.lane, rows[state.lane]);
  const items = collapsed.items;
  const selected = trackedOn || state.lane !== 'decisions' ? items.find(m => m.id === state.selectedMessage) || null : null;

  const drafting = new Set(s.jobs.filter(j => j.kind === 'ai_draft' && ['queued', 'running'].includes(j.state)).map(j => j.payload?.draftKey));
  const list = trackedOn
    ? !tracked.length ? `<div class="ws-inbox-empty">${emptyState({ iconName: 'inbox', title: 'Nothing tracked', text: state.search ? 'Try another search or filter.' : 'Conversations your flows follow show up here.' })}</div>`
    : `<div class="ws-inbox-items ws-tracked-list" role="listbox" aria-label="Tracked">${tracked.map(g => `<section class="ws-tracked-group"><h3 class="ws-tracked-flow">${e(g.name)}<span class="ws-count">${g.items.length}</span></h3>${g.items.map(i => listRow(s, i.row, zone, i.row.id === selected?.id, 0, drafting.has(draftKeyOf(i.row)))).join('')}</section>`).join('')}</div>`
    : state.lane === 'decisions'
    ? decisionList(pending, zone, updates, ctx.updates?.installing)
    : items.length
      ? `<div class="ws-inbox-items" role="listbox" aria-label="${e(laneLabel(state.lane))}">${items.slice(0, state.inboxLimit).map(m => listRow(s, m, zone, m.id === selected?.id, collapsed.counts.get(m.id), drafting.has(draftKeyOf(m)))).join('')}${items.length > state.inboxLimit ? `<div class="ws-list-more">${button(`Show ${Math.min(200, items.length - state.inboxLimit)} more`, { action: 'inbox-more' })}</div>` : ''}</div>`
      : `<div class="ws-inbox-empty">${emptyState(conn === 'connected'
        ? { iconName: state.lane === 'reply' ? 'check-circle' : 'inbox', title: state.search ? 'No matches' : state.lane === 'reply' ? "You're all caught up" : 'Nothing here', text: state.search ? 'Try another search or filter.' : `No ${laneLabel(state.lane).toLowerCase()} items${state.channel !== 'all' ? ` in ${state.channel === 'chat' ? 'Teams' : 'Outlook'}` : ''}.` }
        : { iconName: 'inbox', title: 'Connect Outlook and Teams', text: 'Sign in with Microsoft 365 — every message that needs you lands here automatically.', actions: conn === 'authorizing' ? '' : button('Sign in with Microsoft', { action: 'graph-connect', variant: 'primary' }) })}</div>`;

  return {
    'inbox-list': `<div class="ws-inbox-pane">
      <header class="ws-inbox-head">
        <div class="ws-inbox-title"><h1>Inbox</h1>
          <label class="ws-search">${icon('search')}<input id="inbox-search" type="search" value="${e(state.search)}" placeholder="Search" aria-label="Search Inbox" autocomplete="off"></label>
          ${button('', { action: 'sync', iconName: 'refresh', variant: 'ghost', size: 'sm', title: 'Refresh Outlook and Teams' })}</div>
        <div class="ws-inbox-filters">
          ${segmented([['all', 'All'], ['mail', 'Outlook'], ['chat', 'Teams']], state.channel, 'channel', 'channel', 'Source')}
          ${tracked.length || state.tracked ? `<button type="button" class="ws-chip ws-tracked-chip" data-action="tracked-filter" aria-pressed="${!!state.tracked}" title="Conversations your flows follow, by flow">${icon('merge')}Tracked<span class="ws-count">${tracked.reduce((n, g) => n + g.items.length, 0)}</span></button>` : ''}
          <details class="ws-menu ws-menu-right" data-menu="inbox-view"><summary class="ws-btn ws-btn-ghost ws-btn-sm">${icon('sliders')}<span>View</span></summary><div class="ws-menu-panel">
            ${checkbox({ label: 'Show archived', action: 'show-archived', checked: state.showArchived })}
            ${checkbox({ label: 'Include snoozed', action: 'show-snoozed', checked: state.showSnoozed })}
            <hr>${button('Lanes…', { action: 'inbox-lanes', variant: 'ghost', iconName: 'list', title: 'Choose which lanes show and their order' })}
            ${button('Queue rules…', { action: 'settings-tab', variant: 'ghost', iconName: 'sliders', attrs: { 'data-tab': 'queues' } })}
          </div></details>
        </div>
        <div class="ws-lanes-strip">
          <button type="button" class="ws-lanes-edge ws-lanes-prev" data-action="lanes-scroll" data-dir="-1" aria-label="Earlier lanes" tabindex="-1">${icon('chevron-left')}</button>
          <div class="ws-lanes" role="tablist" aria-label="Inbox lanes">${visibleLanes(state.lanePrefs, rows, state.lane).map(({ key, label }) => `<button type="button" role="tab" data-action="lane" data-lane="${key}" aria-selected="${!trackedOn && state.lane === key}" class="ws-lane ws-lane-${key}${counted.includes(key) ? ' ws-tab-counted' : ''}"${counted.includes(key) ? ` title="${COUNTED_TITLE}"` : ''}>${e(label)}${counts[key] ? `<span class="ws-count">${counts[key]}</span>` : ''}</button>`).join('')}</div>
          <button type="button" class="ws-lanes-edge ws-lanes-next" data-action="lanes-scroll" data-dir="1" aria-label="More lanes" tabindex="-1">${icon('chevron-right')}</button>
        </div>
        ${state.showArchived ? `<p class="ws-lanes-legend">${ARCHIVED_LEGEND}</p>` : ''}
      </header>
      ${bulk}
      ${banners}
      ${list}
    </div>`,
    'inbox-reader': `<section class="ws-reader" aria-label="Reading pane">${selected ? reader(s, selected, zone, state) : readerEmpty(state, items.length)}</section>`,
  };
}

/** The tabs the Inbox badge and the menu bar count. */
const COUNTED = ['critical', 'reply'];
const COUNTED_TITLE = `Counted in the Inbox badge and the ${MENU_BAR}`;
const ARCHIVED_LEGEND = 'Archived — not counted';

/** The counted tabs' badges: the attention split of the list's messages, written "x of y" when a
 *  filter is on or the two differ; 0 when both are 0. y counts under the same visibility as x
 *  (Include snoozed adds to both), so only the source and search narrow x. Not used under Show
 *  archived, which counts nothing. */
function countedBadges(s, state, filtered) {
  const x = attentionSplit(s, filtered);
  const y = attentionSplit(s, filteredMessages(s, { ...state, channel: 'all', search: '' }));
  const filtering = state.channel !== 'all' || !!state.search.trim() || !!state.showSnoozed;
  const badge = lane => (filtering || x[lane] !== y[lane]) && (x[lane] || y[lane]) ? `${x[lane]} of ${y[lane]}` : x[lane];
  return { critical: badge('critical'), reply: badge('reply') };
}

function listRow(s, m, zone, isSelected, count = 0, drafting = false) {
  const d = m.data;
  const unread = d.channel === 'mail' && d.isRead === false;
  const snoozed = d.snoozedUntil > Date.now() / 1000;
  // A Critical message once opened or done: still listed, no longer counted.
  const seen = d.lane === 'critical' && !!d.acknowledgedAt;
  const flags = [
    drafting ? `<span class="ws-flag-ai">${icon('spark')}Drafting…</span>` : '',
    snoozed ? `<span>${icon('snooze')}Snoozed</span>` : '',
    seen ? `<span class="ws-flag-seen" title="Seen: not counted in the Inbox badge">${icon('eye')}Seen</span>` : '',
    d.hasAttachments ? `<span title="Attachment">${icon('attachment')}Attachment</span>` : '',
    d.flagged ? `<span>${icon('flag')}Flagged</span>` : '',
    trackedBadge(s, d),
    badged(d) ? flagChip(d) : '',
    keptBadge(d),
    badged(d) ? deadlineChip(d, Date.now(), zone) : '',
  ].join('');
  return `<div class="ws-inbox-row-wrap" role="presentation"><button type="button" role="option" aria-selected="${isSelected}" class="ws-inbox-row${isSelected ? ' ws-selected' : ''}${unread ? ' ws-unread' : ''}${seen ? ' ws-seen' : ''}" data-action="select-message" data-id="${e(m.id)}">
    <span class="ws-msg-avatar">${avatar({ name: d.from || '?', size: 36, seed: d.fromAddress || d.fromId || d.from })}<span class="ws-msg-glyph">${d.channel === 'chat' ? teamsGlyph : outlookGlyph}</span></span>
    <span class="ws-msg-main">
      <span class="ws-msg-top"><strong>${e(d.isMine ? 'You' : d.from || 'Unknown sender')}</strong>${count > 1 ? `<span class="ws-thread-count" title="${count} messages in this chat">${count}</span>` : ''}<time title="${e(formatDateTime(d.at, zone))}">${e(relativeAge(d.at, zone))}</time></span>
      <span class="ws-msg-title">${d.importance === 'high' ? `<span class="ws-imp" title="High importance">!</span>` : ''}<span class="ws-ellipsis">${e(listTitle(m, s))}</span></span>
      <span class="ws-msg-preview">${e(messageText(d))}</span>
      ${flags ? `<span class="ws-msg-flags">${flags}</span>` : ''}
    </span>
    ${unread ? '<span class="ws-unread-dot" aria-label="Unread"></span>' : ''}
  </button>${d.lifecycle === 'archived' ? '' : `<button type="button" class="ws-btn ws-btn-ghost ws-btn-sm ws-btn-icon ws-inbox-done" data-action="message-done" data-id="${e(m.id)}" title="Mark done" aria-label="Mark done">${icon('check-circle')}</button>`}</div>`;
}

function readerEmpty(state, count) {
  if (state.lane === 'decisions') return emptyState({ iconName: 'shield', title: 'Decisions', text: 'Review prepared replies and events, or retry work that could not finish.' });
  return `<div class="ws-reader-empty">${emptyState({ iconName: 'mail', title: count ? 'Select a message' : 'Nothing selected', text: count ? 'Pick a conversation on the left to read it, move it or draft a reply.' : 'Messages you select appear here.' })}</div>`;
}

const SNOOZE = [['3h', 'Later today'], ['tomorrow', 'Tomorrow, 09:00'], ['monday', 'Next Monday, 09:00'], ['week', 'In a week']];

export function snoozeUntil(preset, nowMs = Date.now()) {
  const d = new Date(nowMs);
  if (preset === '3h') return Math.floor(nowMs / 1000) + 3 * 3600;
  if (preset === 'week') return Math.floor(nowMs / 1000) + 7 * 86400;
  d.setHours(9, 0, 0, 0);
  if (preset === 'tomorrow') d.setDate(d.getDate() + 1);
  if (preset === 'monday') d.setDate(d.getDate() + (((8 - d.getDay()) % 7) || 7));
  return Math.floor(d.getTime() / 1000);
}

/** The messages the reader shows for `m`, newest first: the last 12 of its conversation. */
export const readerThread = (s, m) => conversation(s, m).slice(-12).reverse();

/** A bubble's text: an Outlook message's short HTML in a frame that runs nothing (mail-frame.js)
 *  once native read it, else its full text, else its preview with a note saying the full text is
 *  on its way or could not be read. */
function bubbleBody(t, texts) {
  const { text, note, html } = bubbleText(t, texts);
  if (html) return `<div class="ws-bubble-body ws-bubble-html">${mailFrame(textKey(t))}</div>`;
  const shown = e(text || '(No preview available — open the original for full content.)');
  const hint = note === 'loading' ? 'Loading the message…'
    : note === 'failed' ? 'Showing the preview only' : '';
  return `<div class="ws-bubble-body">${shown}</div>${hint ? `<p class="ws-bubble-note">${note === 'failed' ? icon('info') : ''}${e(hint)}</p>` : ''}`;
}

function reader(s, m, zone, state = {}) {
  const d = m.data;
  const isChat = d.channel === 'chat';
  const fullThread = conversation(s, m);
  // The reader's own copy, newest first under the reply box; `conversation()` stays oldest first.
  const thread = readerThread(s, m);
  const unavailable = d.unavailable || d.deleted;
  const toLine = recipientLine(d.to, s.connection?.email);
  const archived = d.lifecycle === 'archived';
  // Why it's in this lane: quiet text beside the lane badge it explains, not a row of its own.
  const why = d.reason || (d.lane === 'critical' ? 'matched a critical rule' : '');
  // A rule's match opens the rules, so a wrong one is one click from being fixed.
  const fromRule = d.lane === 'critical' && d.criticalRule && d.criticalRule !== 'manual' && !String(d.criticalRule).startsWith('tracked:');
  const reason = !why ? '' : fromRule
    ? `<button type="button" class="ws-read-reason ws-read-reason-link" data-action="settings-tab" data-tab="queues" title="Why it's here: ${e(why)}. Edit your Critical rules">${e(why)}</button>`
    : `<span class="ws-read-reason" title="Why it's here: ${e(why)}">${e(why)}</span>`;
  return `<article class="ws-read" data-message-id="${e(m.id)}">
    <header class="ws-read-head">
      <div class="ws-read-badges">${badge(laneLabel(d.lane), LANE_TONE[d.lane] || 'neutral')}${reason}${trackedControl(s, d)}${trackedFlagControl(d)}${badged(d) ? deadlineChip(d, Date.now(), zone) : ''}${archived ? badge('Done in Connect', 'neutral', 'archive') : ''}${d.snoozedUntil > Date.now() / 1000 ? badge(`Snoozed until ${formatDateTime(d.snoozedUntil, zone)}`, 'warning', 'snooze') : ''}${twinPill(s, m)}</div>
      <h2>${e(isChat && messageTitle(m, s) === d.from ? `Chat with ${d.from}` : messageTitle(m, s))}</h2>
      <div class="ws-read-from">
        <span class="ws-msg-avatar">${avatar({ name: d.from || '?', size: 32, seed: d.fromAddress || d.fromId || d.from })}<span class="ws-msg-glyph" title="${isChat ? 'Teams' : 'Outlook'}">${isChat ? teamsGlyph : outlookGlyph}</span></span>
        <div class="ws-read-who">
          <span class="ws-read-sender"><strong>${e(d.isMine ? 'You' : d.from || 'Unknown sender')}</strong>${!d.isMine && d.fromAddress && d.fromAddress !== d.from ? `<span class="ws-read-addr" title="${e(d.fromAddress)}">${e(d.fromAddress)}</span>` : ''}</span>
          ${toLine ? `<span class="ws-read-to" title="${e(toLine.all)}">to ${e(toLine.text)}</span>` : ''}
        </div>
        <time>${e(formatDateTime(d.at, zone))}</time>
      </div>
      ${readerActions(s, m, state, { isChat, archived, thread: fullThread, unavailable })}
      ${summarySection(s, m, zone, state)}
    </header>
    ${unavailable ? `<p class="ws-inline-note ws-warning">${icon('alert')}This item moved or was deleted in Microsoft 365. The cached text stays for your decisions.</p>` : ''}
    ${replyForm(s, m, zone, state)}
    <div class="ws-thread">${thread.map(t => `<div class="ws-bubble${t.id === m.id ? ' ws-current' : ''}${t.data.isMine ? ' ws-mine' : ''}">
      <div class="ws-bubble-head">${avatar({ name: t.data.isMine ? (s.connection?.displayName || 'You') : t.data.from || '?', photo: t.data.isMine ? s.connection?.photo : null, size: 24, seed: t.data.fromAddress || t.data.fromId || t.data.from })}<strong>${e(t.data.isMine ? 'You' : t.data.from || 'Unknown')}</strong><time>${e(formatDateTime(t.data.at, zone))}</time></div>
      ${bubbleBody(t, state.messageTexts)}
    </div>`).join('')}</div>
  </article>`;
}

/** The reader's tracked badge, `Flow · Stage`, as a menu that moves the item to another stage or
 *  marks it done (`tracked_move`). Empty for an untracked row. */
function trackedControl(s, d) {
  if (!badged(d)) return '';
  const item = { 'data-item': d.trackedItemId };
  const stages = trackedStages(s, d);
  const items = [['#', 'Move to stage'], ...stages.map(x => [x.label, 'tracked-move', { ...item, 'data-stage': x.id, 'aria-checked': String(x.id === d.trackedStage) }]), '-', ['Mark done', 'tracked-move', { ...item, 'data-done': '1' }, 'check']];
  return menu(`tracked-${d.trackedItemId}`, `<summary class="ws-btn ws-btn-ghost ws-btn-sm ws-tracked-badge${d.trackedQuiet ? ' ws-tracked-quiet' : ''}" title="Move this tracked item">${icon('merge')}<span>${e(trackedBadgeText(s, d))}${d.trackedQuiet ? ' · quiet' : ''}</span>${icon('chevron-down')}</summary>`, items, { right: false });
}

/** The reader's "Set without your approval" chip with its Clear (`tracked_flag_clear`). */
function trackedFlagControl(d) {
  const chip = badged(d) ? flagChip(d) : '';
  return chip ? `${chip}<button type="button" class="ws-btn ws-btn-ghost ws-btn-sm" data-action="tracked-flag-clear" data-item="${e(d.trackedItemId)}" title="Clear the flag: you have checked this item">Clear</button>` : '';
}

/** Actions the reader's row shows when it is wide enough, in this order, and folds into its •••
 *  menu otherwise (container queries on `.ws-read-actions`, workspace.css): an action is in one
 *  place at a time. A plugin's actions will join this list (`message.menu`). */
const READER_EXTRAS = [
  { label: 'Add a task', action: 'commitment', iconName: 'check-circle', title: 'Add a task from this message' },
  { label: 'Copy link', action: 'message-copy-link', iconName: 'link', title: 'Copy the link to this message', needsUrl: true },
];

/** The reader's one row of actions, in a fixed order whatever the message: Done (primary),
 *  Snooze ▾, Move to ▾, Summarize, the extras that fit, then Open in Outlook/Teams and •••. */
function readerActions(s, m, state, { isChat, archived, thread, unavailable }) {
  const d = m.data;
  const id = { 'data-id': m.id };
  const extras = READER_EXTRAS.filter(x => !x.needsUrl || d.url);
  const snooze = menu(`snooze-${m.id}`, `<summary class="ws-btn ws-btn-secondary" title="Snooze">${icon('snooze')}<span>Snooze</span>${icon('chevron-down')}</summary>`,
    SNOOZE.map(([value, label]) => [label, 'message-snooze', { ...id, 'data-preset': value }, 'clock']), { right: false });
  const move = menu(`lane-${m.id}`, `<summary class="ws-btn ws-btn-secondary" title="Move to another lane">${icon('swap')}<span>Move to</span>${icon('chevron-down')}</summary>`,
    [['#', 'Move to lane'], ...LANES.filter(([k]) => k !== 'decisions').map(([k, label]) => [label, 'message-lane', { ...id, 'data-lane': k, 'aria-checked': String(k === d.lane) }])], { right: false });
  const more = menu(`more-${m.id}`, dotsSummary('More for this message'),
    extras.map((x, i) => [x.label, x.action, { ...id, 'data-extra': String(i + 1) }, x.iconName]));
  return `<div class="ws-read-actions">
    ${button(archived ? 'Restore' : 'Done', { action: 'message-archive', variant: 'primary', iconName: archived ? 'inbox' : 'check', attrs: id, title: archived ? 'Move back to the Inbox' : 'Done in Connect' })}
    ${snooze}
    ${move}
    ${summaryControl(s, m, state, { thread, unavailable })}
    ${extras.map((x, i) => button(x.label, { action: x.action, variant: 'ghost', iconName: x.iconName, title: x.title, attrs: { ...id, 'data-extra': String(i + 1) } })).join('')}
    <span class="ws-spacer"></span>
    ${d.url ? button(isChat ? 'Open in Teams' : 'Open in Outlook', { action: 'source', variant: 'ghost', iconName: 'external', title: isChat ? 'Open in Teams' : 'Open in Outlook', attrs: { 'data-kind': 'message', ...id } }) : ''}
    ${more}
  </div>`;
}

// ---------------------------------------------------------------- thread summary (DESIGN 6.5)

/** What the summary area of a conversation shows: its record, running job and failure. */
function summaryParts(s, m, state) {
  const key = summaryKeyOf(m);
  const summary = summaryFor(s, m);
  const job = summaryJob(s, key);
  const running = !!job && ['queued', 'running'].includes(job.state);
  // A failure older than the summary that followed it is history; a dismissed one stays dismissed.
  const failure = !running && job && !(state.draftDismissed || []).includes(job.id) && !(summary && (summary.updatedAt || 0) > (job.dueAt || 0))
    ? draftError(job, { ...(state.ai || {}), kind: 'summary' }) : null;
  return { key, summary, job, running, failure };
}

/** Summarize keeps its place in the row; its label follows the summary's life: Summarize →
 *  Summarizing… → Summary ▴/▾ (shows or hides its panel under the row) → Summary · new when
 *  messages arrived since. On a short conversation it is there but disabled, so the row never
 *  changes length. */
function summaryControl(s, m, state, { thread, unavailable }) {
  if (unavailable || !claudeAvailable(state.ai)) return '';
  const { key, summary, running, failure } = summaryParts(s, m, state);
  const base = { action: 'ai-summarize', variant: 'magic', iconName: 'spark', attrs: { 'data-id': m.id } };
  // Running: it stays, says so, and cannot start a second run.
  if (running) return button('Summarizing…', { ...base, disabled: true, className: 'ws-busy', title: 'Claude is summarizing; the result opens below', attrs: { ...base.attrs, 'aria-busy': 'true' } });
  // Failed: the note below carries the one action that fixes it; dismissing it frees the button.
  if (failure && !summary) return button('Summarize', { ...base, disabled: true, title: 'See the note below' });
  if (summary) {
    const open = !state.summaryUi?.[key]?.collapsed;
    const label = summary.data.stale ? 'Summary · new' : 'Summary';
    return button(label, { ...base, action: 'summary-toggle', iconRight: open ? 'chevron-up' : 'chevron-down', title: `${open ? 'Hide' : 'Show'} the summary${summary.data.stale ? '; new messages since it was made' : ''}`, attrs: { 'data-key': key, 'aria-expanded': String(open), 'aria-controls': 'summary-body' } });
  }
  if (!summaryOffered(thread)) return button('Summarize', { ...base, disabled: true, title: 'Short conversation: nothing to summarize yet' });
  return button('Summarize', { ...base, title: 'Summarize this conversation with Claude' });
}

function summarySection(s, m, zone, state) {
  const { key, summary, job, running, failure } = summaryParts(s, m, state);
  if (!summary) {
    if (running) return `<section class="ws-summary ws-summary-pending" aria-label="Thread summary">${runningRow(job, { verb: 'Summarizing', hint: 'You can keep reading.' })}</section>`;
    return failure ? `<section class="ws-summary ws-summary-pending" aria-label="Thread summary">${errorRow(job, failure)}</section>` : '';
  }
  const d = summary.data;
  const open = !state.summaryUi?.[key]?.collapsed;
  // Connect's own records, as the click's guard checks: a synced ask stays Added.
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
  return `<section class="ws-summary${d.stale ? ' ws-summary-stale' : ''}" aria-label="Thread summary" data-key="${e(key)}" id="summary-body"${open ? '' : ' hidden'}>
    <header class="ws-summary-head">
      <h3>${icon('spark')}Summary</h3>
    </header>
    <div class="ws-summary-body">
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

/**
 * The Reply Twin's pill (spec 5.4): the rule native applies to this conversation, and a small menu
 * to set its mode for just this conversation or open the rule. A click only opens the menu, so
 * nothing starts sending by accident. None for a message no rule can name (your own mail).
 */
function twinPill(s, m) {
  const target = conversationTarget(m);
  if (!target) return '';
  // A mail rule names the sender, so it answers all their mail, not this thread alone.
  const scope = target.targetKind === 'mail' ? `Reply Twin for mail from ${String(m.data?.from || '').trim() || target.targetRef}` : 'Reply Twin for this conversation';
  const rule = ruleForConversation(s, m);
  const mode = rule?.mode || 'off';
  const paused = mode === 'auto' && !autopilotArmed(s);
  // A rule that picks its playbook itself names none here: "best match" said nothing.
  const playbook = rule?.playbook && rule.playbook !== 'auto' ? ` · ${rule.playbook}` : '';
  const text = mode === 'auto' ? `Auto-reply${paused ? ' (paused)' : ''}${playbook}` : mode === 'draft' ? `Auto-draft${playbook}` : mode === 'digest' ? 'Twin digest' : 'Twin off';
  const title = paused ? 'Reply Twin: auto-replies are paused in Automations, so your Twin prepares drafts instead of sending'
    : rule ? `Reply Twin: by the rule “${rule.label || rule.targetRef}”` : 'Reply Twin: no rule answers this conversation';
  const items = PILL_MODES.map(([value, label]) => `<button type="button" class="ws-menu-item" role="menuitemradio" aria-checked="${value === mode}" data-action="twin-rule-mode" data-id="${e(m.id)}" data-mode="${value}">${value === mode ? icon('check') : '<span class="ws-twin-menu-pad"></span>'}<span>${e(label)}</span></button>`).join('');
  return `<details class="ws-menu ws-twin-menu" data-menu="twin-${e(m.id)}"><summary class="ws-twin-pill ws-twin-${e(mode)}${paused ? ' ws-twin-paused' : ''}" title="${e(title)}" aria-label="${e(`Reply Twin: ${text}`)}">${icon('sparkles')}<span>${e(text)}</span>${icon('chevron-down')}</summary><div class="ws-menu-panel" role="menu" aria-label="${e(scope)}">
      <div class="ws-menu-label" aria-hidden="true">${e(scope)}</div>${items}<hr role="separator">
      <button type="button" class="ws-menu-item" role="menuitem" data-action="automations-tab" data-tab="rules"${rule ? ` data-rule="${e(rule.id)}"` : ''}>${icon('sliders')}<span>Open rule in Automations</span></button>
    </div></details>`;
}

// ---------------------------------------------------------------- reply box and drafts (DESIGN 6.4)

/** Why Review & send is greyed out, with the one click that turns sending on (Microsoft asks
 *  to approve it once). Signed out, the way back is to sign in again first. */
function sendOffHint(s, isChat) {
  const cap = isChat ? 'chat_send' : 'mail_send';
  const where = isChat ? 'Teams' : 'Outlook';
  const signedIn = s.connection?.status === 'connected';
  const turnOn = signedIn
    ? `<button type="button" class="ws-link" data-action="send-enable" data-cap="${cap}">Turn on sending</button>`
    : 'Sign in to Microsoft 365 again, then turn on sending';
  return `<span id="reply-send-off">Sending from Connect is off. ${turnOn} or reply in ${where}. Your draft stays on this device.</span>`;
}

function replyForm(s, m, zone, state) {
  const d = m.data;
  const isChat = d.channel === 'chat';
  const unavailable = d.unavailable || d.deleted;
  const canSend = can(s, isChat ? 'chat_send' : 'mail_send');
  const key = draftKeyOf(m);
  const ui = state.drafts?.[key] || {};
  const ai = latestDraft(s, key);
  const job = draftJob(s, key);
  const box = replyBox({ manual: savedReply(s, m), ai, ui });
  const running = !!job && ['queued', 'running'].includes(job.state);
  // A failure older than the draft that followed it is history; a dismissed one stays dismissed.
  const failure = !running && job && !(state.draftDismissed || []).includes(job.id) && !(ai && (ai.updatedAt || 0) > (job.dueAt || 0)) ? draftError(job, state.ai) : null;
  const showAi = !!ai && !box.confirm && (box.fromAi || ui.seen === ai.revision);
  // Your own Outlook message is followed up: Review & send addresses its To and Cc, without you.
  const followUp = !isChat && d.isMine === true;
  const popover = state.draftPopover?.key === key ? draftPopover(m, state) : '';
  // Outlook mail to several people: who the reply goes to, as native would choose unless changed.
  const people = !isChat && !followUp && canSend ? mailRecipientCount(d) : 0;
  const replyAll = people >= 2 ? (state.replyAllChoice?.id === m.id ? state.replyAllChoice.all === true : replyAllDefault(people)) : null;
  const goesTo = followUp && canSend ? followUpNames(d, s.connection?.email) : [];
  return `<form class="ws-reply${showAi || running ? ' ws-reply-ai' : ''}" data-form="reply" data-id="${e(m.id)}" data-key="${e(key)}">
      <div class="ws-reply-head">
        <label class="ws-field-label" for="reply-body">${icon('reply')}${followUp ? 'Your follow-up' : 'Your reply'}</label>
        ${replyAll === null ? '' : `<span class="ws-reply-to">${select([['sender', 'Reply to sender'], ['all', 'Reply all']], replyAll ? 'all' : 'sender', { name: 'reply-all', 'data-action': 'inbox-reply-all', 'data-id': m.id, 'aria-label': 'Send the reply to', title: `${people} people are on To and Cc` })}</span>`}
        ${draftTrigger(m, state, { running, unavailable, open: !!popover })}
      </div>
      ${goesTo.length ? `<p class="ws-muted ws-hint">Goes to ${e(goesTo.join(', '))}</p>` : ''}
      ${running ? runningRow(job) : ''}
      ${failure ? errorRow(job, failure) : ''}
      ${box.confirm ? confirmRow(m, box.confirm) : ''}
      <textarea id="reply-body" class="ws-textarea" name="body" maxlength="20000" placeholder="${isChat ? 'Write a Teams reply…' : followUp ? 'Write a follow-up…' : 'Write a reply…'}" ${unavailable ? 'disabled' : ''}>${e(box.text)}</textarea>
      ${showAi ? reviseBar(m, ai, ui, running, box.text) : ''}
      ${showAi ? provenanceRow(s, m, ai, ui, zone) : ''}
      ${todoPanel(box.text, claudeText(ai, ui), showAi ? ai.data.questions : [])}
      <div class="ws-reply-actions">
        <span class="ws-muted ws-hint">${canSend ? '' : sendOffHint(s, isChat)}</span>
        <span class="ws-actions">
          ${button('Save draft', { action: 'draft-save', attrs: { 'data-id': m.id } })}
          ${canSend ? '' : button('Copy reply', { action: 'reply-copy', iconName: 'copy', title: `Copy the reply to paste it in ${isChat ? 'Teams' : 'Outlook'}`, attrs: { 'data-id': m.id } })}
          ${!canSend && d.url ? button(isChat ? 'Reply in Teams' : 'Reply in Outlook', { action: 'source', iconName: 'external', attrs: { 'data-kind': 'message', 'data-id': m.id } }) : ''}
          ${canSend ? button('Review & send', { type: 'submit', variant: 'primary', iconName: 'reply', disabled: unavailable }) : button('Review & send', { variant: 'primary', iconName: 'reply', disabled: true, title: `Sending from Connect is off: turn on ${isChat ? 'Reply in Teams' : 'Reply in Outlook'} first`, attrs: { 'aria-describedby': 'reply-send-off' } })}
        </span>
      </div>
      ${popover}
    </form>`;
}

/** Who a follow-up to your own email goes to (native's `follow_up_recipients`): its To and Cc, each once, without you. */
/** Who a message went to, for the reader's "to" line: "you" for the user, first, then up to
 *  three names and "+N" for the rest; `all` lists everyone for the hover. Null with no recipients. */
export function recipientLine(to, me) {
  const mine = String(me || '').trim().toLowerCase();
  const people = (to || []).map(r => ({ name: r?.emailAddress?.name || r?.emailAddress?.address || '', you: !!mine && String(r?.emailAddress?.address || '').trim().toLowerCase() === mine })).filter(p => p.name);
  if (!people.length) return null;
  const names = [...people.filter(p => p.you).map(() => 'you'), ...people.filter(p => !p.you).map(p => p.name)];
  const shown = names.slice(0, names.length > 4 ? 3 : 4);
  return { text: `${shown.join(', ')}${names.length > shown.length ? ` +${names.length - shown.length}` : ''}`, all: names.join(', ') };
}

function followUpNames(d, me) {
  const seen = new Set([String(me || '').trim().toLowerCase()]);
  return [...(d.to || []), ...(d.cc || [])].flatMap(r => {
    const address = String(r?.emailAddress?.address || '').trim().toLowerCase();
    if (!address || seen.has(address)) return [];
    seen.add(address);
    return [r.emailAddress.name || r.emailAddress.address];
  });
}

function draftTrigger(m, state, { running, unavailable, open }) {
  if (!claudeAvailable(state.ai)) {
    return button('Set up Claude', { action: 'ai-open-settings', variant: 'secondary', iconName: 'spark', title: `No Claude is ready to draft on ${THIS_COMPUTER} yet` });
  }
  // One click drafts with the remembered options; ▾ opens the panel to say more.
  const busy = running || unavailable;
  const summary = optionsSummary(state.draftOptions?.[m.data.channel === 'chat' ? 'chat' : 'mail'], m.data.channel);
  return `<span class="ws-split">${button('Draft with AI', {
    action: 'ai-draft-now', variant: 'magic', iconName: 'spark', disabled: busy,
    title: running ? 'Claude is already drafting this reply' : `Draft a reply now (${summary})`, attrs: { 'data-id': m.id },
  })}${button('', {
    action: 'ai-draft-options', variant: 'magic', iconName: 'chevron-down', disabled: busy, title: 'Draft with options…',
    attrs: { 'aria-haspopup': 'dialog', 'aria-expanded': String(open), 'aria-controls': 'draft-options', 'data-id': m.id },
  })}</span>`;
}

const chips = (field, choices, current) => `<div class="ws-draft-chips" role="group" aria-labelledby="draft-${field}-label">${choices.map(([value, label]) => `<button type="button" class="ws-draft-chip" data-action="ai-draft-pick" data-draft-${field}="${value}" aria-pressed="${value === current}">${e(label)}</button>`).join('')}</div>`;

/** The options popover, anchored to Draft with AI (placed by the controller). */
function draftPopover(m, state) {
  const pop = state.draftPopover;
  const o = pop.options;
  const profile = state.ai?.settings?.routes?.[m.data.channel === 'chat' ? 'chat_draft' : 'mail_draft']?.profile || state.ai?.settings?.defaultProfile;
  const provider = providerLabel(profile, state.ai?.profiles);
  const count = (pop.instructions || '').length;
  return `<div class="ws-draft-pop" id="draft-options" role="dialog" aria-labelledby="draft-options-title" data-id="${e(m.id)}">
    <div class="ws-draft-pop-head"><strong id="draft-options-title">${icon('spark')}Draft with AI</strong><span>${m.data.channel === 'chat' ? 'Teams reply' : 'Outlook reply'}</span></div>
    <div class="ws-draft-field">
      <span class="ws-draft-label-row"><label class="ws-field-label" for="draft-instructions">What should it say?</label><span class="ws-draft-count" data-draft-count>${count ? `${count.toLocaleString('en-US')} / 1,000` : 'Optional'}</span></span>
      ${textArea(pop.instructions || '', { id: 'draft-instructions', maxlength: MAX_INSTRUCTIONS, rows: 3, placeholder: 'e.g. Say I can join on Thursday', 'aria-describedby': 'draft-privacy' })}
    </div>
    ${pop.more ? `<div class="ws-draft-more">
      <div class="ws-draft-grid">
        <span class="ws-field-label" id="draft-intent-label">Intent</span>${chips('intent', INTENTS, o.intent)}
        <span class="ws-field-label" id="draft-tone-label">Tone</span>${chips('tone', TONES, o.tone)}
        <span class="ws-field-label" id="draft-length-label">Length</span>${chips('length', LENGTHS, o.length)}
      </div>
      ${checkbox({ name: 'includeFreeTimes', label: 'Suggest times from my calendar', hint: 'Free slots of 30 min or more in your next 3 working days, 09:00–18:00.', action: 'ai-draft-free-times', checked: o.includeFreeTimes, attrs: { id: 'draft-free-times' } })}
      ${pop.skillShown === true ? checkbox({ name: 'useVoice', label: 'Use my voice', hint: 'Your voice layers, playbooks, notes and knowledge-base matches go with the conversation, so the draft sounds like you.', action: 'ai-draft-voice', checked: o.useVoice, attrs: { id: 'draft-use-voice' } }) : ''}
    </div>` : ''}
    <div class="ws-draft-pop-foot">
      <button type="button" class="ws-draft-more-toggle" data-action="ai-draft-more" aria-expanded="${!!pop.more}">${pop.more ? 'Fewer options' : 'More options'}${icon(pop.more ? 'chevron-up' : 'chevron-down')}</button>
      ${pop.more ? '' : `<span class="ws-draft-summary">${e(optionsSummary(o, m.data.channel))}</span>`}
      <span class="ws-actions">${button('Cancel', { action: 'ai-draft-cancel', variant: 'ghost' })}${button('Draft', { action: 'ai-draft', variant: 'magic', iconName: 'spark', title: IS_WINDOWS ? 'Draft (Ctrl+Enter)' : 'Draft (⌘↵ or Ctrl+Enter)' })}</span>
    </div>
    <span class="ws-draft-privacy" id="draft-privacy">${icon('lock')}Sent only to ${e(provider)} to write this draft.</span>
  </div>`;
}

function runningRow(job, { verb = 'Drafting', hint = 'You can keep writing.' } = {}) {
  const p = job.payload || {};
  const { label, seconds } = runningLabel(job, { verb });
  return `<div class="ws-draft-running" data-verb="${e(verb)}" data-started="${e(p.startedAt || '')}" data-profile="${e(p.profile || '')}" data-model="${e(p.runModel || p.model || '')}" data-state="${e(job.state)}">
      <span class="ws-draft-pulse" aria-hidden="true">${icon('spark')}</span>
      <span class="ws-draft-running-label" role="status"><span data-draft-label>${e(label)}</span> <span class="ws-draft-seconds" data-draft-seconds aria-hidden="true">${seconds ? `${seconds} s` : ''}</span></span>
      ${hint ? `<span class="ws-draft-running-hint">${e(hint)}</span>` : ''}
      ${button('Stop', { action: 'ai-draft-stop', variant: 'ghost', size: 'sm', iconName: 'stop', attrs: { 'data-id': job.id } })}
    </div>`;
}

// Rows that re-render while the user types are polite status messages, not alerts.
function errorRow(job, failure) {
  const { tone, sentence, action } = failure;
  return `<div class="ws-draft-error ws-draft-tone-${tone}" role="status">
      ${icon(tone === 'error' ? 'alert' : tone === 'info' ? 'spark' : 'info')}
      <p><strong>${e(sentence)}</strong></p>
      <div class="ws-draft-error-actions">${action ? button(action.label, { action: action.action, iconName: action.iconName, size: 'sm', attrs: action.attrs }) : ''}${button('', { action: 'ai-draft-dismiss', iconName: 'close', variant: 'ghost', size: 'sm', title: 'Dismiss', attrs: { 'data-id': job.id } })}</div>
    </div>`;
}

function confirmRow(m, draft) {
  const preview = draft.length > 180 ? `${draft.slice(0, 180).trimEnd()}…` : draft;
  return `<div class="ws-draft-confirm" role="status">
      <span class="ws-draft-pulse" aria-hidden="true">${icon('spark')}</span>
      <div class="ws-draft-confirm-copy"><strong>Replace your text with the draft?</strong><p>${e(preview)}</p></div>
      <div class="ws-draft-confirm-actions">${button('Keep mine', { action: 'ai-draft-keep', size: 'sm', attrs: { 'data-id': m.id } })}${button('Replace', { action: 'ai-draft-replace', variant: 'primary', size: 'sm', attrs: { 'data-id': m.id } })}</div>
    </div>`;
}

/** The automation that prepared a draft, by name; one deleted since is "an automation". */
function automationName(s, p) {
  if (!p.automationId) return '';
  const name = s.records.find(r => r.kind === 'automation' && r.id === p.automationId)?.data.name;
  return name ? `“${name}”` : 'an automation';
}

/** "Drafted by your Reply Twin · close-teammates · 91%" for a draft the Twin made (`options.twin`). */
function twinLabel(options) {
  const confidence = Number.isFinite(options.confidence) ? `${Math.round(options.confidence * 100)}%` : '';
  return ['Drafted by your Reply Twin', String(options.playbookUsed || '').trim(), confidence].filter(Boolean).join(' · ');
}

/**
 * "Drafted with your Reply skill · formal-stakeholders · Claude Code · Sonnet 4.5" for a Draft
 * with AI that used the skill (`options.skill`): its playbook, then which Claude wrote it.
 */
function skillLabel(options, p) {
  return ['Drafted with your Reply skill', String(options.playbookUsed || '').trim(), profileName(p.profile), modelLabel(p.model)].filter(Boolean).join(' · ');
}

/** One citation as chip text: a stored path string, or `{source, title}`. */
function citationText(c) {
  if (typeof c === 'string') return c.trim();
  if (c && typeof c === 'object') return [c.source, c.title].filter(x => typeof x === 'string' && x.trim()).join(' · ');
  return '';
}

/** The files and notes a draft drew on, as plain text: never links. */
function skillCitations(options) {
  const texts = (Array.isArray(options.citations) ? options.citations : []).map(citationText).filter(Boolean);
  return texts.length ? `<ul class="ws-chips ws-draft-cites" aria-label="Files your Reply skill drew on">${texts.map(c => `<li class="ws-chip">${e(c)}</li>`).join('')}</ul>` : '';
}

/** What each voice layer gave, and what was left out or changed (`provenance.voice`), as list rows. */
function voiceDetail(v, open) {
  const li = (head, text) => `<li><strong>${e(head)}</strong> ${e(text)}</li>`;
  const rows = (v.layers || []).map(l => li(`${l.rank}. ${l.name}`, l.skipped ? `skipped: ${l.skipped}` : [(l.parts || []).join(', '), Number.isFinite(l.ms) ? `${l.ms} ms` : ''].filter(Boolean).join(' · ')));
  if (v.playbook) rows.push(li('Playbook', v.playbook));
  if (v.examples) rows.push(li('Examples', String(v.examples)));
  if (v.facts?.length) rows.push(li('Facts', v.facts.map(f => f.title).join(', ')));
  if (v.cut?.length) rows.push(li('Cut', v.cut.map(c => `${c.layer} (${(c.parts || []).join(', ')})`).join(', ')));
  if (v.cleaned?.length) rows.push(li('Cleaned', v.cleaned.join(', ')));
  if (v.flagged?.length) rows.push(li('Flagged', v.flagged.join(', ')));
  return `<ul id="draft-voice-context" class="ws-draft-context" aria-label="What shaped the draft's voice"${open ? '' : ' hidden'}>${rows.join('')}</ul>`;
}

/** Under a draft: say what should change and Claude revises the box's current text (your
 *  edits included), or pick a quick change. After a revision, what changed is shown until the
 *  text is edited; Undo revision (in the row below) brings the earlier text back. */
function reviseBar(m, ai, ui, running, text) {
  const id = { 'data-id': m.id };
  const changed = ui.restore?.revision && text === ai.data.text ? wordDiff(ui.restore.previous, text) : null;
  return `<div class="ws-draft-revise">
      <div class="ws-draft-revise-row">
        <span class="ws-draft-revise-icon" aria-hidden="true">${icon('spark')}</span>
        <input id="draft-revise" class="ws-input" type="text" maxlength="${MAX_INSTRUCTIONS}" value="${e(ui.reviseText || '')}" placeholder="What should change? e.g. shorter, mention Thursday" aria-label="What should change in the draft" ${running ? 'disabled' : ''}>
        ${button(running ? 'Revising…' : 'Revise', { action: 'ai-draft-revise', variant: 'magic', iconName: running ? 'spark' : 'edit', disabled: running, className: running ? 'ws-busy' : '', title: IS_WINDOWS ? 'Revise the draft in the box (Ctrl+Enter)' : 'Revise the draft in the box (⌘↵ or Ctrl+Enter)', attrs: id })}
      </div>
      ${changed && changed.some(p => p.op !== 'same') ? `<details class="ws-draft-changes" open><summary>What changed</summary><p class="ws-draft-diff">${changed.map(p => (p.op === 'same' ? e(p.text) : `<${p.op}>${e(p.text)}</${p.op}>`)).join('')}</p></details>` : ''}
    </div>`;
}

function provenanceRow(s, m, ai, ui, zone) {
  const p = ai.data.provenance || {};
  const options = ai.data.options || {};
  const twin = options.twin === true;
  const skill = !twin && options.skill === true;
  const label = twin ? twinLabel(options) : skill ? skillLabel(options, p) : provenanceLabel(p, 'Drafted', automationName(s, p));
  const used = (p.messageIds || []).map(id => s.records.find(r => r.kind === 'message' && r.id === id));
  const items = used.map(r => (r
    ? `<li>${avatar({ name: r.data.isMine ? (s.connection?.displayName || 'You') : r.data.from || '?', size: 20, seed: r.data.fromAddress || r.data.fromId || r.data.from })}<strong>${e(r.data.isMine ? 'You' : r.data.from || 'Unknown sender')}</strong><time>${e(formatDateTime(r.data.at, zone))}</time></li>`
    : `<li class="ws-muted">${icon('info')}A message no longer in Connect</li>`)).join('');
  const open = !!ui.contextOpen;
  const voice = !twin && p.voice && typeof p.voice === 'object' ? p.voice : null;
  const original = typeof options.original === 'string' && options.original ? options.original : '';
  const phrases = (Array.isArray(ai.data.riskFlags) ? ai.data.riskFlags : []).filter(f => typeof f === 'string' && f.startsWith('never_phrase:')).map(f => f.slice('never_phrase:'.length));
  const showOriginal = !!ui.showOriginal;
  return `<div class="ws-draft-provenance">
      <div class="ws-draft-provenance-row">
        <span class="ws-draft-source">${icon('spark')}<span>${e(label)}</span>
          ${used.length || voice ? `<button type="button" class="ws-draft-context-toggle" data-action="ai-draft-context" data-key="${e(draftKeyOf(m))}" aria-expanded="${open}" aria-controls="draft-context">Context${icon('chevron-down')}</button>` : ''}</span>
        ${p.partialText ? `<span class="ws-draft-partial" title="Connect could read only the preview of some Outlook messages, so the draft may miss details.">${icon('info')}Preview text only</span>` : ''}
        <span class="ws-draft-provenance-actions">
          ${original ? button(showOriginal ? 'Hide original' : 'Show original', { action: 'ai-draft-original', variant: 'ghost', size: 'sm', iconName: 'eye', title: 'The draft as Claude wrote it, before cleanup', attrs: { 'data-key': draftKeyOf(m), 'aria-expanded': String(showOriginal), 'aria-controls': 'draft-original' } }) : ''}
          ${ui.restore ? `<span class="ws-draft-restore">${button(ui.restore.revision ? 'Undo revision' : 'Restore my text', { action: 'ai-draft-restore', variant: 'ghost', size: 'sm', iconName: 'reply', title: 'Put back the text you had before the draft. Changes you made to the draft are discarded.', attrs: { 'data-id': m.id } })}${button('', { action: 'ai-draft-forget', variant: 'ghost', size: 'sm', iconName: 'close', title: 'Keep the draft and stop offering to restore your text', attrs: { 'data-id': m.id } })}</span>` : ''}
        </span>
      </div>
      ${phrases.map(ph => `<p class="ws-draft-flag" role="status">${icon('alert')}Contains a phrase you never use: ${e(ph)}</p>`).join('')}
      ${skill || voice ? skillCitations(options) : ''}
      ${original ? `<pre id="draft-original" class="ws-draft-original"${showOriginal ? '' : ' hidden'}>${e(original)}</pre>` : ''}
      ${voice ? voiceDetail(voice, open) : ''}
      <ul id="draft-context" class="ws-draft-context" aria-label="Messages the draft was written from"${open ? '' : ' hidden'}>${items}</ul>
    </div>`;
}

/**
 * The choices and gaps Claude left (`aiText` is its draft) that are still in the reply; the
 * controller refreshes this part as the user types. The user's own brackets never show here.
 */
export function draftChecks(text, aiText) {
  const choices = draftChoices(text, aiText);
  const gaps = draftGaps(text, aiText);
  if (!choices.length && !gaps.length) return '';
  return `${choices.length ? `<p class="ws-draft-todo-title">${icon('alert')}Choose an option in brackets before sending.</p>
    ${choices.map((c, i) => `<div class="ws-draft-choice" role="group" aria-label="Choice ${i + 1}">${c.options.map(option => button(option, { action: 'ai-draft-choice', size: 'sm', attrs: { 'data-index': i, 'data-option': option } })).join('<span class="ws-draft-or">or</span>')}</div>`).join('')}` : ''}
    ${gaps.length ? `<p class="ws-draft-gaps">${icon('edit')}<span>Fill in</span>${gaps.map((g, i) => `<button type="button" class="ws-draft-gap" data-action="ai-draft-gap" data-index="${i}" title="Select it in your reply">${e(g.raw)}</button>`).join('')}</p>` : ''}`;
}

function todoPanel(text, aiText, questions = []) {
  const checks = draftChecks(text, aiText);
  const asks = (questions || []).filter(Boolean);
  return `<section class="ws-draft-todo" aria-label="Before you send"${checks || asks.length ? '' : ' hidden'}>
      <div data-draft-checks>${checks}</div>
      ${asks.length ? `<div class="ws-draft-questions"><span class="ws-field-label">Claude needs from you</span><ul>${asks.map(q => `<li>${e(q)}</li>`).join('')}</ul></div>` : ''}
    </section>`;
}

// An update item's buttons (`updates-model.js` actions); the first is the one it asks for.
const UPDATE_BUTTONS = {
  install: () => ['Update…', { action: 'update-install' }],
  'update-cli': () => ['Update', { action: 'cm-cli-update' }],
  'check-cli': () => ['Check again', { action: 'cm-cli-check' }],
  'update-agent': item => ['Update', { action: 'cm-agent-update', attrs: { 'data-id': item.key.slice('agent-old:'.length) } }],
  'review-agents': () => ['Review', { action: 'settings-tab', attrs: { 'data-tab': 'cm-agents' } }],
  later: item => ['Later', { action: 'update-later', variant: 'ghost', attrs: { 'data-key': item.key } }],
  skip: item => ['Skip this version', { action: 'update-skip', variant: 'ghost', attrs: { 'data-key': item.key, 'data-version': item.version } }],
};

// `installing`: how Connect's own install goes (`Downloading 2.3.0 · 42%`), shown in its row instead
// of the buttons while it runs.
function updateRow(item, installing = '') {
  // How Connect's install, the CLI's or an agent's update goes, instead of the buttons while it runs.
  const running = (item.key === 'update:app' && installing) || item.busy;
  const buttons = running
    ? `<span class="ws-muted" role="status">${e(running)}</span>`
    : item.actions.map((a, i) => {
      const [label, opts] = UPDATE_BUTTONS[a](item);
      return button(label, { variant: i === 0 ? 'primary' : 'secondary', size: 'sm', ...opts });
    }).join('');
  // One that can't be put off (a version below a minimum) stands out.
  const tag = item.quiet ? badge('Updated', 'neutral') : badge('Update', item.actions.includes('later') ? 'info' : 'warning');
  return `<div class="ws-decision ws-decision-update${item.quiet ? ' ws-decision-quiet' : ''}" data-update-key="${e(item.key)}">${tag}<div><strong>${e(item.title)}</strong><p>${e(item.text)}</p>${buttons ? `<div class="ws-actions">${buttons}</div>` : ''}</div></div>`;
}

function decisionList(pending, zone, updates = [], installing = '') {
  if (!pending.length && !updates.length) {
    return `<div class="ws-inbox-empty">${emptyState({ iconName: 'shield', title: 'No decisions waiting', text: 'Prepared replies, events and work that needs a retry show up here. Nothing is sent automatically.' })}</div>`;
  }
  const label = { sync: 'Refresh Microsoft sources', reminder: 'Reminder', notification: 'Critical alert', calendar_window: 'Calendar period', transcript_check: 'Meeting transcript check' };
  // A job kind no label names reads as words, never as its code ("twin_reply" → "Twin reply").
  const named = kind => label[kind] || String(kind || 'Work').replace(/_/g, ' ').replace(/^./, c => c.toUpperCase());
  // A reply on its way (sent from its review, finishing in the background) only says so.
  const action = r => (r.data.state === 'dispatching'
    ? `<div class="ws-decision">${badge('sending', 'info')}<div><strong>${e(r.data.review?.title || 'Reply')}</strong><p>On its way to Microsoft…</p></div></div>`
    : `<div class="ws-decision">${badge(r.data.state.replace('_', ' '), r.data.state === 'prepared' ? 'info' : 'warning')}<div><strong>${e(r.data.review?.title || 'Prepared action')}</strong><p>${e(r.data.message || 'Review before it expires.')}</p></div>${button('Review', { action: 'action-detail', variant: 'primary', attrs: { 'data-id': r.id } })}</div>`);
  return `<div class="ws-inbox-items">${updates.map(item => updateRow(item, installing)).join('')}${pending.map(r => r.kind === 'action'
    ? action(r)
    : `<div class="ws-decision">${badge(r.state, r.state === 'failed' ? 'error' : 'warning')}<div><strong>${e(tasksDueJob(r) ? 'Tasks due today' : named(r.kind))}</strong><p>${e(r.result || '')}</p><small class="ws-muted">${e(formatDateTime(r.dueAt, zone))}</small></div>${retryable(r) ? button('Retry', { action: 'job-retry', attrs: { 'data-id': r.id } }) : button('Activity', { action: 'settings-tab', attrs: { 'data-tab': 'activity' } })}</div>`).join('')}</div>`;
}
