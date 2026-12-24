// Read-only projections of the native snapshot shared by every view.
import { activeWorkspace } from './calendar-model.js';
import { dayKey, durationLabel, formatDateTime, formatTime } from './format.js';

export { activeWorkspace as active };

export const records = (s, kind) => s.records.filter(r => r.kind === kind);

/** Whether a plugin turned Connect feature `id` on (native `Core::feature_active`): the window
 *  asks the snapshot's `features`, never the installed plugins. */
export const featureOn = (state, id) => !!state?.snapshot?.features?.includes(id);

export const LANES = [
  ['reply', 'Needs reply'],
  ['critical', 'Critical'],
  ['waiting', 'Waiting'],
  ['fyi', 'FYI'],
  ['low', 'Low priority'],
  ['decisions', 'Decisions'],
];
export const laneLabel = lane => LANES.find(([key]) => key === lane)?.[1] || 'Inbox';

/**
 * The messages Inbox lists, newest first. A conversation is the unit: your own messages are never
 * rows (the conversation view still shows them), and a thread whose newest message is yours
 * (`threadAnswered`, set by native's projection) leaves the open lanes until someone writes again.
 * With `waiting`, a thread you track as Waiting stays: your reply is what it waits on (the Inbox
 * page's Waiting tab passes it; Today, the counts and the menu bar don't). A `trackedHidden` row
 * (its flow switched off, done over a week, or quiet) hides only the tracking: it is listed as an
 * untracked row, in today's lane.
 */
export function visibleMessages(s, { archived = false, snoozed = false, waiting = false } = {}) {
  const now = Date.now() / 1000;
  const lastRows = trackedLastRows(s);
  return records(s, 'message')
    .filter(r => {
      const d = r.data;
      // The last row of a tracked item stays whoever wrote it: its stage, not who spoke last, decides the lane.
      const last = !!d.trackedItemId && !d.trackedHidden && lastRows.get(d.trackedItemId) === r;
      // A done item's last row leaves the lanes (Done, when archived, still lists it), unless it is
      // flagged "Set without your approval": that stays, so its reader's Clear can be reached.
      if (last && d.trackedKind === 'done' && d.trackedFlag !== 'unapproved' && !archived) return false;
      return !d.deleted
        && (last || !d.isMine)
        && (archived ? d.lifecycle === 'archived' : d.lifecycle !== 'archived' && (!d.threadAnswered || last || (waiting && d.lane === 'waiting')))
        && (snoozed || !(d.snoozedUntil > now));
    })
    .sort((a, b) => (b.data.at || 0) - (a.data.at || 0));
}

/** The newest message row of each tracked item (`trackedItemId`), by item. Row fields only. */
function trackedLastRows(s) {
  const last = new Map();
  for (const r of records(s, 'message')) {
    const id = r.data.trackedItemId;
    if (!id || r.data.deleted) continue;
    const cur = last.get(id);
    if (!cur || (r.data.at || 0) > (cur.data.at || 0)) last.set(id, r);
  }
  return last;
}

/** Whether Workflows are switched on (Settings › General); off until the user turns them on. */
export const workflowsOn = s => s?.settings?.workflows === true;

const flowOf = (s, id) => records(s, 'automation').find(r => r.id === id);
/** A tracking flow's name for display (its id when the record is gone). */
export const trackedFlowName = (s, id) => flowOf(s, id)?.data.name || id;

/**
 * Tracked items for the Tracked filter, one entry per item (its newest row), grouped by flow:
 * `[{ flow, name, items: [{ id, row, quiet }] }]`. An item hidden because its flow is off or it
 * was done for over a week is left out; a quiet one (no message for 30 days) stays, marked.
 * Flow names come from the automation records; the rest reads row fields only.
 */
export function trackedItems(s, { search = '', channel = 'all' } = {}) {
  const q = search.trim().toLowerCase();
  const groups = new Map();
  for (const row of [...trackedLastRows(s).values()].sort((a, b) => (b.data.at || 0) - (a.data.at || 0))) {
    const d = row.data;
    if (d.trackedHidden && !d.trackedQuiet) continue;
    if (channel !== 'all' && (d.channel === 'chat' ? 'chat' : 'mail') !== channel) continue;
    if (q && ![d.title, messageText(d), d.from, d.fromAddress].some(v => String(v || '').toLowerCase().includes(q))) continue;
    const g = groups.get(d.trackedFlow) || { flow: d.trackedFlow, name: trackedFlowName(s, d.trackedFlow), items: [] };
    g.items.push({ id: d.trackedItemId, row, quiet: !!d.trackedQuiet });
    groups.set(d.trackedFlow, g);
  }
  return [...groups.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/** A tracked row's badge words, "Flow · Stage" (the stage's label from its flow, else its id), then
 *  "Sent automatically" when native marked the row (`trackedAutoSent`: its latest run sent the reply). */
export function trackedBadgeText(s, d) {
  const flow = flowOf(s, d.trackedFlow);
  const stage = flow?.data.track?.stages?.find(x => x.id === d.trackedStage);
  return `${flow?.data.name || d.trackedFlow} · ${stage?.label || d.trackedStage}${d.trackedAutoSent ? ' · Sent automatically' : ''}`;
}

/** "Kept by <flow>, <flow>": the relevance flows that kept a row's post (`keptBy`, native
 *  `inbox::kept_by_reason` words it the same), or '' when none did. */
export function keptByText(d) {
  const names = (Array.isArray(d?.keptBy) ? d.keptBy : []).map(k => k?.name || k?.flowId).filter(Boolean);
  return names.length ? `Kept by ${names.join(', ')}` : '';
}

/** Seconds of the working spans (`[[start, end], ...]`, unix seconds) inside `[from, to]`. */
const workingSecs = (spans, from, to) => spans.reduce((sum, [a, b]) => sum + Math.max(0, Math.min(b, to) - Math.max(a, from)), 0);

/**
 * A tracked row's response-limit chip, or null when the row carries no projected deadline (no
 * limit, or a snapshot from before limits). Native projects the working spans in the flow's hours
 * and zone; this only sums how they overlap with now, so the window does no working-time math.
 * `{ leftMins, overdueMins, amber, label, title }`: amber under 30 minutes left, the title
 * "Due <time>: <limit> working hours from <time>" (a date is added when it is not today in `zone`).
 */
export function trackedDeadline(d, nowMs = Date.now(), zone) {
  const spans = d?.trackedSpans;
  const due = d?.trackedDueAt;
  const start = d?.trackedClockStart;
  if (!Array.isArray(spans) || typeof due !== 'number' || typeof start !== 'number') return null;
  const now = nowMs / 1000;
  const over = now >= due;
  const leftMins = over ? 0 : Math.ceil(workingSecs(spans, now, due) / 60);
  const overdueMins = over ? Math.floor(workingSecs(spans, due, now) / 60) : 0;
  const hours = Number((workingSecs(spans, start, due) / 3600).toFixed(2));
  const when = sec => (dayKey(sec * 1000, zone) === dayKey(nowMs, zone) ? formatTime(sec * 1000, zone) : formatDateTime(sec * 1000, zone));
  return {
    leftMins,
    overdueMins,
    amber: !over && leftMins < 30,
    label: over ? `Overdue ${durationLabel(overdueMins)}` : `${durationLabel(leftMins)} left`,
    title: `Due ${when(due)}: ${hours} working hour${hours === 1 ? '' : 's'} from ${when(start)}`,
  };
}

/** The stages a tracked row can be moved to (its flow's, in order); empty when the flow is gone. */
export const trackedStages = (s, d) => flowOf(s, d.trackedFlow)?.data.track?.stages || [];

/**
 * Teams chats arrive as many short messages; lists show one row per chat (its newest message in
 * the list) and the count of messages it stands for. Mail stays one row per message.
 * Input must be sorted newest first.
 */
/** Stable identity of a list row: a Teams chat is one row whatever its newest message is. */
export const messageKey = m => (m.data.channel === 'chat' ? `chat:${m.data.conversationId || m.source}` : m.id);

export function collapseChats(messages) {
  const counts = new Map();
  const leaders = new Map();
  const items = [];
  for (const m of messages) {
    if (m.data.channel !== 'chat') {
      items.push(m);
      continue;
    }
    const key = messageKey(m);
    const leader = leaders.get(key);
    if (leader) {
      counts.set(leader.id, (counts.get(leader.id) || 1) + 1);
      continue;
    }
    leaders.set(key, m);
    items.push(m);
  }
  return { items, counts };
}

/**
 * Messages that ask something of the user: unacknowledged critical first, then replies, one row
 * per Teams chat. A chat with a critical message is represented by that message, never hidden
 * behind a newer reply in the same chat. `messages` narrows them to a filtered list, tracked items
 * included; without it, every visible message.
 */
export function attentionMessages(s, messages) {
  const all = (messages || visibleMessages(s)).filter(m => !m.data.trackedItemId || m.data.trackedHidden);
  const critical = collapseChats(all.filter(m => m.data.lane === 'critical' && !m.data.acknowledgedAt)).items;
  const taken = new Set(critical.map(messageKey));
  const replies = collapseChats(all.filter(m => m.data.lane === 'reply' && !taken.has(messageKey(m)))).items;
  // A tracked item that needs us counts once, by its stage kind: whoever wrote last, an
  // acknowledgement or a thread you answered change nothing (native `attention_count`).
  const listed = messages && new Set(messages.map(m => m.data.trackedItemId));
  const tracked = trackedNeedsUs(s).filter(m => !listed || listed.has(m.data.trackedItemId));
  const byAge = (a, b) => (b.data.at || 0) - (a.data.at || 0);
  return [
    ...[...critical, ...tracked.filter(m => m.data.lane === 'critical')].sort(byAge),
    ...[...replies, ...tracked.filter(m => m.data.lane !== 'critical')].sort(byAge),
  ];
}

/** One row per tracked item whose stage needs us: its newest listed row (not deleted, archived,
 *  snoozed or `trackedHidden`). */
function trackedNeedsUs(s) {
  const now = Date.now() / 1000;
  const items = new Map();
  for (const r of records(s, 'message')) {
    const d = r.data;
    if (!d.trackedItemId || d.deleted || d.lifecycle === 'archived' || d.snoozedUntil > now || d.trackedHidden || d.trackedKind !== 'needs_us') continue;
    const cur = items.get(d.trackedItemId);
    if (!cur || (d.at || 0) > (cur.data.at || 0)) items.set(d.trackedItemId, r);
  }
  return [...items.values()];
}

/**
 * The Inbox "needs you" count, split by lane: the rows `attentionMessages` lists, counted as
 * critical (a conversation with an unacknowledged critical message) or needs reply. `messages`
 * defaults to the unfiltered visible messages; the Inbox tabs pass their filtered list.
 */
export function attentionSplit(s, messages) {
  const rows = attentionMessages(s, messages);
  const critical = rows.filter(m => m.data.lane === 'critical').length;
  return { critical, reply: rows.length - critical, total: rows.length };
}

/** A message's visible words in Inbox and Today; picture-only Teams messages (stickers, screenshots) read `[image]`. */
export const messageText = d => String(d?.text || '').trim() || (d?.pictures?.length ? '[image]' : '');

function currentJobPolicy(s, job) {
  if (!job.policy) return true;
  const w = s.workspaces.find(x => x.id === job.workspaceId);
  const c = s.connection;
  if (w && (w.archived || job.policy.workspaceRevision !== w.accessRevision)) return false;
  if (job.connectionId && (!c || job.connectionId !== c.id || job.policy.generation !== c.generation || job.policy.policyRevision !== c.policyRevision)) return false;
  if (!job.workspaceId && job.connectionId && job.policy.sourceRevision !== c?.sourceRevision) return false;
  return true;
}

/**
 * Claude work whose failures are shown where it was asked for (the reply box, the summary card,
 * the automation's Run log), not as decisions.
 */
export const INLINE_AI_JOBS = new Set(['ai_draft', 'ai_summarize', 'automation_run']);

/** The daily "tasks due today" reminder: a notification job, but no critical alert. */
export const tasksDueJob = job => job.kind === 'notification' && String(job.key || '').startsWith('tasks_due:');
/** Whether Retry may run `job` again: never a dispatch that may already be out (a send, a
 *  notification, a reminder, a Reply Twin reply, or a workflow run that began posting). */
export const retryable = job => !['notification', 'send', 'reminder', 'twin_reply'].includes(job.kind)
  && !(job.kind === 'automation_run' && Number.isFinite(job.payload?.dispatchStartedAt));

/** How long failed or blocked work stays a decision: older failures are history (Settings ›
 *  Activity, Meetings' own Retry), not something to decide now. */
export const DECISION_JOB_DAYS = 3;

/** Prepared actions and failed/blocked work that need a human decision. A review that expired
 *  (native refuses to send it) is not one: it would ask "Review before it expires" forever. */
export function decisions(s) {
  const now = Date.now() / 1000;
  const expired = r => r.data.state === 'prepared' && Number.isFinite(r.data.expiresAt) && r.data.expiresAt <= now;
  const recent = j => !Number.isFinite(j.dueAt) || j.dueAt >= now - DECISION_JOB_DAYS * 86400;
  return [
    ...records(s, 'action').filter(r => ['prepared', 'dispatching', 'unknown_outcome', 'rejected'].includes(r.data.state) && !expired(r)),
    ...s.jobs.filter(j => ['failed', 'blocked'].includes(j.state) && j.kind !== 'sync' && !INLINE_AI_JOBS.has(j.kind) && recent(j) && currentJobPolicy(s, j)),
  ];
}

// ---------------------------------------------------------------- reply drafts (DESIGN 6.4)

/**
 * What one AI draft answers: an Outlook message (its id, as Review & send does) or a whole
 * Teams chat (the row key). Matches `draft_key` in `ai_jobs.rs`.
 */
export const draftKeyOf = m => (m.data.channel === 'chat' ? messageKey(m) : m.id);

/** The newest `ai_draft` job for a draft key; the snapshot lists jobs newest first. */
export function draftJob(s, key) {
  const jobs = s.jobs.filter(j => j.kind === 'ai_draft' && j.payload?.draftKey === key);
  return jobs.find(j => ['queued', 'running'].includes(j.state)) || jobs.sort((a, b) => (b.dueAt || 0) - (a.dueAt || 0))[0] || null;
}

// ---------------------------------------------------------------- thread summaries (DESIGN 6.5)

/** What one summary covers; matches `conversation_key` in `prompts.rs`. */
export const summaryKeyOf = m => (m.data.channel === 'chat' ? messageKey(m) : m.data.conversationId ? `mail:${m.data.conversationId}` : m.id);

/** The summary record of a conversation (its `stale` flag is computed in the snapshot). */
export const summaryFor = (s, m) => {
  const key = summaryKeyOf(m);
  return s.records.find(r => r.kind === 'summary' && (r.id === key || r.data.conversationKey === key)) || null;
};

/** The newest `ai_summarize` job of a conversation; a queued or running one wins. */
export function summaryJob(s, key) {
  const jobs = s.jobs.filter(j => j.kind === 'ai_summarize' && j.payload?.conversationKey === key);
  return jobs.find(j => ['queued', 'running'].includes(j.state)) || jobs.sort((a, b) => (b.dueAt || 0) - (a.dueAt || 0))[0] || null;
}

/** Claude's draft record for a draft key (`ai:<key>`). */
export function latestDraft(s, key) {
  return s.records.find(r => r.kind === 'draft' && r.data.aiSuggested && (r.data.draftKey === key || r.id === `ai:${key}`)) || null;
}

/** The reply the user saved in Connect for a conversation (one per conversation). */
export function savedReply(s, m) {
  const threadIds = new Set(conversation(s, m).map(t => t.id));
  return records(s, 'draft').filter(r => threadIds.has(r.data.sourceId) && !r.data.aiSuggested).sort((a, b) => b.updatedAt - a.updatedAt)[0] || null;
}

export const syncRunning = s => s.jobs.some(j => j.kind === 'sync' && ['queued', 'running'].includes(j.state));
/** The sync the header and Settings show: one the person started (Sync now, sign-in, a sources
 *  change: `force`) or the very first. The background rounds every few minutes stay quiet. */
export const syncShown = s => s.jobs.some(j => j.kind === 'sync' && ['queued', 'running'].includes(j.state) && (j.payload?.force === true || !s.connection?.lastSync));
/** Settings › Microsoft 365 › Check for new mail and chats: [minutes, label] (mod.rs `SYNC_EVERY_MIN`). */
export const SYNC_EVERY = [[1, 'Every minute (default)'], [2, 'Every 2 minutes'], [5, 'Every 5 minutes'], [15, 'Every 15 minutes'], [30, 'Every 30 minutes']];

/**
 * Microsoft connection state for the active workspace:
 * none | authorizing | needs_login | other_account | syncing | connected
 */
export function connectionState(s, auth = {}) {
  const c = s.connection;
  const w = activeWorkspace(s);
  if (auth.authPending) return 'authorizing';
  if (!c || c.status === 'disconnected') return 'none';
  if (c.status !== 'connected') return 'needs_login';
  if (w.connectionId && w.connectionId !== c.id) return 'other_account';
  if (!s.available) return 'syncing';
  return 'connected';
}

export const can = (s, capability) => !!s.connection?.enabled?.includes(capability) && s.connection.status === 'connected';

export function chatCatalog(s) {
  return s.records.find(r => r.kind === 'catalog' && r.id === 'chats')?.data?.values || [];
}

/** Human title for a Teams message: provider chat title, else members, else a generic label. */
export function messageTitle(m, s) {
  const d = m.data;
  if (d.channel !== 'chat') return d.title || '(No subject)';
  if (d.title && !['Teams conversation', 'Teams chat'].includes(d.title)) return d.title;
  const chatId = d.chatId || m.source?.replace(/^chat:/, '');
  const chat = chatCatalog(s).find(c => c.id === chatId);
  if (chat?.topic) return chat.topic;
  const me = s.connection?.userId;
  const names = (chat?.members || []).filter(x => x.userId !== me && x.displayName).map(x => x.displayName);
  return names.join(', ') || 'Teams chat';
}

export function conversation(s, message) {
  const key = message.data.conversationId;
  if (!key) return [message];
  return records(s, 'message')
    .filter(m => m.data.conversationId === key && !m.data.deleted)
    .sort((a, b) => (a.data.at || 0) - (b.data.at || 0));
}

export function sourceCounts(s) {
  const counts = { events: 0, mail: 0, chat: 0 };
  for (const r of s.records) {
    if (r.kind === 'event') counts.events++;
    else if (r.kind === 'message') counts[r.data.channel === 'chat' ? 'chat' : 'mail']++;
  }
  return counts;
}
