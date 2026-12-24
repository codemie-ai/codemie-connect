// Reply Twin view-models (spec 5.4–5.6): the held approvals, the Communication Rule an Inbox
// thread falls under, the structured reports workflows publish (Reports & Briefings) and the
// Thread Inspector's view of a `twin_event_inspect` answer. Pure: a snapshot or a native answer in,
// values out, so node:test can import it.
import { records } from './selectors.js';
import { tasksOf } from './tasks-model.js';
import { dayKey, formatDateTime, formatTime, isValidDate } from './format.js';

const str = value => (typeof value === 'string' ? value : '');
const lower = value => str(value).trim().toLowerCase();
const num = value => (typeof value === 'number' && Number.isFinite(value) ? value : null);

// ---------------------------------------------------------------- approvals

const createdAt = r => Number(r?.data?.createdAt) || Number(r?.updatedAt) || 0;

/** Twin replies held for a decision (`twin_approval` pending or actively dispatching), newest first. */
export const pendingApprovals = s => records(s, 'twin_approval')
  .filter(r => ['pending', 'dispatching'].includes(r.data?.status ?? 'pending'))
  .sort((a, b) => createdAt(b) - createdAt(a));

/** Approved replies whose sending stopped part-way (`unknown_outcome`: Connect quit or a write
 *  failed after lines went out), newest first. They wait for the person, with no resend. */
export const interruptedApprovals = s => records(s, 'twin_approval')
  .filter(r => r.data?.status === 'unknown_outcome')
  .sort((a, b) => createdAt(b) - createdAt(a));

/** What an interrupted approval tells the person. */
export const interruptedNote = d => str(d?.outcomeNote) || 'Sending stopped part-way, so some of this reply may already be out. Check the thread before sending again.';

/** Held replies and interrupted sends: everything in Approvals that waits for the person. */
export const pendingApprovalsCount = s => pendingApprovals(s).length + interruptedApprovals(s).length;

/**
 * A workflow's Decide outcome on a held approval (its `dispatchTarget.kind` is `mail_outcome`,
 * spec AC9): the outcome chosen, why, the exact recipients it goes to (the computed reply-all set
 * plus the outcome's person) and the sanitized HTML it will send. Null for any other approval.
 */
export function approvalOutcome(d) {
  if (d?.dispatchTarget?.kind !== 'mail_outcome') return null;
  return {
    id: str(d.outcomeId), name: str(d.outcomeName), reason: str(d.outcomeReason),
    recipients: Array.isArray(d.recipients) ? d.recipients.map(String) : [],
    replyHtml: str(d.replyHtml),
  };
}

/**
 * Drafts the Twin left in the Inbox and nobody sent yet, newest first: `{draft, source}`, the AI
 * draft (`options.twin`) and the message it answers. One whose message is gone, or that you
 * answered after it (in Teams or here), no longer waits.
 */
export function pendingTwinDrafts(s) {
  const twin = records(s, 'draft').filter(r => r.data?.aiSuggested && r.data?.options?.twin === true && str(r.data?.text).trim());
  if (!twin.length) return [];
  const messages = records(s, 'message');
  const byId = new Map(messages.map(m => [m.id, m]));
  const at = m => Number(m?.data?.at) || 0;
  return twin
    .map(draft => ({ draft, source: byId.get(draft.data.sourceId) }))
    .filter(({ source }) => source && !messages.some(m => m.data?.isMine && m.data?.conversationId === source.data?.conversationId && at(m) > at(source)))
    .sort((a, b) => (Number(b.draft.updatedAt) || 0) - (Number(a.draft.updatedAt) || 0));
}

// ---------------------------------------------------------------- catch-up on Today
// What the Twin did on its own, from the snapshot's records (no `twin_digest` read on Today).

/** Where Today's catch-up starts: the newest Catch-up refresh (native marks the catch-up seen
 *  then, and its `twin_digest` record keeps `generatedAt`), else 24 hours before `nowSec`. */
export function catchupSince(s, nowSec) {
  const seen = Math.max(0, ...records(s, 'twin_digest').map(r => num(r.data?.generatedAt) || 0).filter(t => t <= nowSec));
  return seen > 0 ? { since: seen, seen: true } : { since: nowSec - 86_400, seen: false };
}

const countOf = (acts, outcomes) => acts.filter(r => outcomes.includes(r.data?.outcome)).length;

/** What the Twin did from `since` on, counted as native's digest counts it (`twin_digest` stats):
 *  replies sent (a halted burst too), drafts prepared, replies still held, collisions prevented. */
export function catchupCounts(s, since) {
  const acts = records(s, 'twin_activity')
    .filter(r => createdAt(r) >= since && !(r.data?.outcome === 'held_for_approval' && r.data?.resolved === true));
  return {
    sent: countOf(acts, ['auto_sent', 'auto_sent_halted']),
    drafted: countOf(acts, ['draft_saved', 'downgraded_to_draft']),
    held: pendingApprovals(s).filter(r => createdAt(r) >= since).length,
    prevented: countOf(acts, ['aborted_user_replied', 'requeued_new_context', 'auto_sent_halted']),
  };
}

/** Whether the Twin is set up or has acted: a Communication Rule, an approval or an activity. */
export const twinInUse = s => ['comm_rule', 'twin_approval', 'twin_activity'].some(kind => records(s, kind).length > 0);

// ---------------------------------------------------------------- Communication Rules
// A port of native `twin::rules` (`CommRule::from_record`, `match_rule`): the rule the window
// names for a thread is the one the Autopilot applies to it.

const TARGET_KINDS = new Set(['dm', 'group', 'channel', 'mail', 'fallback_dm']);
const MODES = new Set(['auto', 'draft', 'digest', 'off']);
const RELEVANCE = new Set(['direct', 'mention_only', 'mention_or_name', 'smart_topic']);
const SHAPES = new Set(['playbook_default', 'single', 'burst']);

/**
 * Whether native reads `d` as a rule (`CommRule::from_record`): a known target kind, and each
 * field that is there of its type (null only where native takes it: `settleSecs`,
 * `confidenceThreshold`). Native skips a rule it can't read; so does the Inbox.
 */
function readableRule(d) {
  const has = key => Object.prototype.hasOwnProperty.call(d, key);
  const isStr = v => typeof v === 'string';
  const fields = {
    mode: v => MODES.has(v),
    enabled: v => typeof v === 'boolean',
    relevance: v => RELEVANCE.has(v),
    deliveryShape: v => SHAPES.has(v),
    id: isStr, targetRef: isStr, label: isStr, playbook: isStr,
    topics: v => Array.isArray(v) && v.every(isStr),
    settleSecs: v => v === null || Number.isInteger(v),
    confidenceThreshold: v => v === null || (typeof v === 'number' && Number.isFinite(v)),
  };
  return TARGET_KINDS.has(d.targetKind) && Object.entries(fields).every(([key, ok]) => !has(key) || ok(d[key]));
}
const DM_TYPES = new Set(['oneOnOne', 'dm', 'direct']);
const GROUP_TYPES = new Set(['group', 'meeting']);
const has = (o, key) => Object.prototype.hasOwnProperty.call(o, key);

/** `channel:` off the front, in any case (`strip_channel_prefix`). */
const stripChannel = raw => {
  const t = str(raw).trim();
  return /^channel:/i.test(t) ? t.slice(8).trim() : t;
};

/** The workspace's rules as native reads them: newest first, normalised; malformed ones left out. */
export function commRules(s) {
  return records(s, 'comm_rule')
    .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0))
    .map(r => {
      const d = r.data || {};
      if (!readableRule(d)) return null;
      const mode = d.mode ?? 'draft';
      let targetRef = str(d.targetRef).trim();
      if (d.targetKind === 'channel') {
        const team = str(d.teamId).trim();
        const channel = str(d.channelId).trim();
        if (!targetRef && team && channel) targetRef = `${team}:${channel}`;
        targetRef = stripChannel(targetRef);
      } else if (d.targetKind === 'fallback_dm' && !targetRef) targetRef = '*';
      return { ...d, id: str(d.id).trim() || r.id, enabled: d.enabled !== false, targetRef, label: str(d.label).trim(), mode, playbook: str(d.playbook).trim() || 'auto', updatedAt: num(r.updatedAt) };
    })
    .filter(Boolean);
}

/** A chat id as Teams spells it: `chat:` / `group:` off; null for what is not a chat. */
function rawChatId(raw) {
  const t = str(raw).trim();
  if (!t || t === '*' || /^(local|mail)$/i.test(t) || t.startsWith('mail:') || t.startsWith('channel:')) return null;
  const id = (t.startsWith('chat:') ? t.slice(5) : t.startsWith('group:') ? t.slice(6) : t).trim();
  return id || null;
}
/** A chat id as a rule names it (`normalize_chat_id`): `chat:` / `group:` off, lower case. */
const chatId = raw => rawChatId(raw)?.toLowerCase() || null;

const pairOf = (team, channel) => (team && channel ? `${team.toLowerCase()}\n${channel.toLowerCase()}` : null);
/** `<team>:<channel>` after an optional `channel:` (`parse_channel_pair`). */
function channelPair(raw) {
  const rest = stripChannel(raw);
  const i = rest.indexOf(':');
  return i < 0 ? null : pairOf(rest.slice(0, i).trim(), rest.slice(i + 1).trim());
}
/** The team and channel of `channel:<team>:<channel>:<root>` (`parse_channel_conversation_pair`). */
function conversationPair(raw) {
  const t = str(raw).trim();
  if (!/^channel:/i.test(t)) return null;
  const rest = t.slice(8).trim();
  const i = rest.indexOf(':');
  const after = i < 0 ? '' : rest.slice(i + 1);
  const j = after.lastIndexOf(':');
  if (i < 0 || j < 0 || !after.slice(j + 1).trim()) return null;
  return pairOf(rest.slice(0, i).trim(), after.slice(0, j).trim());
}

/** The sender's addresses and Microsoft user ids, lower case (`extract_sender_emails_and_names` + `extract_sender_ids`). */
function senders(d) {
  const emails = [];
  const ids = [];
  const email = value => {
    const v = str(value).trim().replace(/^[<>]+|[<>]+$/g, '').trim().toLowerCase();
    if (v.includes('@') && !v.startsWith('@') && !emails.includes(v)) emails.push(v);
  };
  const userId = value => {
    const raw = str(value).trim();
    const v = (/^user:/i.test(raw) ? raw.slice(5).trim() : raw).toLowerCase();
    if (v && !ids.includes(v)) ids.push(v);
  };
  email(d.fromAddress);
  email(d.senderEmail);
  email(d.from?.emailAddress?.address);
  email(d.from?.user?.email);
  if (typeof d.from === 'string') {
    const t = d.from.trim();
    const lt = t.indexOf('<');
    const gt = t.lastIndexOf('>');
    if (lt >= 0 && lt < gt) {
      email(t.slice(lt + 1, gt));
    } else if (t.includes('@') && !t.includes(' ')) email(t);
  }
  userId(d.fromId);
  userId(d.senderId);
  userId(d.from?.user?.id);
  return { emails, ids };
}

/** Where a message was said (`inspect_message`): a channel, mail, a group chat or a DM. */
function surface(message) {
  const d = message.data || {};
  const source = str(message.source).trim();
  const field = str(d.channel).trim();
  const kind = str(d.chatKind).trim();
  const type = str(d.chatType).trim();
  const team = str(d.teamId).trim();
  const channel = str(d.channelId).trim();
  const isChannel = source.startsWith('channel:') || kind === 'team_channel' || kind === 'channel' || type === 'channel' || (!!team && !!channel);
  const isMail = !isChannel && (field === 'mail' || source === 'mail' || source.startsWith('mail:')
    || (field !== 'chat' && !source.startsWith('chat:') && !source.startsWith('group:') && (has(d, 'fromAddress') || has(d, 'to') || has(d, 'cc'))));
  const chat = !isChannel && !isMail;
  const group = chat && (GROUP_TYPES.has(type) || GROUP_TYPES.has(kind) || source.startsWith('group:'));
  const dm = chat && !group && (DM_TYPES.has(type) || DM_TYPES.has(kind));
  const generic = chat && !group && !dm && !type && !kind
    && (field === 'chat' || source.startsWith('chat:') || !!str(d.chatId).trim() || str(d.conversationId).trim().startsWith('chat:'));
  return {
    isChannel, isMail, group, dmLike: dm || generic, generic,
    pair: pairOf(team, channel) || channelPair(source) || conversationPair(d.conversationId),
    sourceLower: source.toLowerCase(),
    chatIds: chat ? [...new Set([chatId(d.chatId), chatId(source), chatId(d.conversationId)].filter(Boolean))] : [],
    ...senders(d),
  };
}

/** True for a message said in a Teams channel (the reply goes out as `channel_reply`). */
export const isChannelPost = message => surface(message).isChannel;

/** `@domain` or `*@domain` as the domain (`parse_domain_pattern`). */
function domainOf(ref) {
  let t = lower(ref);
  if (t.startsWith('*')) t = t.slice(1);
  if (!t.startsWith('@')) return null;
  const domain = t.slice(1).trim();
  return domain && !domain.includes('@') && !domain.includes(' ') ? domain : null;
}

/**
 * The enabled rule native applies to `message`, from `rules` as `commRules` gives them; null for
 * none. In order: the channel, the chat id, the sender's address (or Microsoft user id for DMs;
 * display names never match), the mail domain, then the fallback for any other 1:1 chat. A channel
 * post never falls back. An enabled rule in `off` mode still wins its tier.
 */
export function matchRule(rules, message) {
  if (!message) return null;
  const m = surface(message);
  const on = (rules || []).filter(r => r.enabled);
  if (m.isChannel) {
    return on.find(r => {
      const ref = r.targetKind === 'channel' ? r.targetRef.trim() : '';
      return !!ref && (ref.toLowerCase() === m.sourceLower || (!!m.pair && channelPair(ref) === m.pair));
    }) || null;
  }
  const byChat = !m.isMail && m.chatIds.length
    && on.find(r => ((r.targetKind === 'group' && (m.group || m.generic)) || (r.targetKind === 'dm' && m.dmLike)) && m.chatIds.includes(chatId(r.targetRef)));
  if (byChat) return byChat;
  const bySender = on.find(r => {
    if (!((r.targetKind === 'mail' && m.isMail) || (r.targetKind === 'dm' && m.dmLike))) return false;
    const target = lower(r.targetRef);
    if (!target || target === '*' || target.startsWith('@') || target.startsWith('*@')
      || target.startsWith('chat:') || target.startsWith('group:') || target.startsWith('channel:')) return false;
    const uid = target.startsWith('user:') ? target.slice(5).trim() : target;
    return m.emails.includes(target) || (r.targetKind === 'dm' && !!uid && m.ids.includes(uid));
  });
  if (bySender) return bySender;
  const byDomain = m.isMail && on.find(r => {
    const domain = r.targetKind === 'mail' && domainOf(r.targetRef);
    return !!domain && m.emails.some(address => address.slice(address.lastIndexOf('@') + 1) === domain);
  });
  if (byDomain) return byDomain;
  return (m.dmLike && on.find(r => r.targetKind === 'fallback_dm')) || null;
}

/** The rule native applies to an Inbox thread, given the message the Inbox shows for it; null for none. */
export const ruleForConversation = (s, conversation) => matchRule(commRules(s), conversation);

/** The modes the Inbox pill sets for one conversation (Digest stays a Rules tab choice). */
export const PILL_MODES = [['auto', 'Auto-reply'], ['draft', 'Auto-draft'], ['off', 'Off']];

/** Whether Autopilot is armed (`twin_settings` `autopilot`); paused until it was ever set. */
export const autopilotArmed = s => (records(s, 'twin_settings').find(r => r.id === 'autopilot') || records(s, 'twin_settings')[0])?.data?.armed === true;

/** `<team>:<channel>` of a channel post as Teams spells them (a channel id may hold ':'). */
function channelRef(message) {
  const d = message.data || {};
  const team = str(d.teamId).trim();
  const channel = str(d.channelId).trim();
  if (team && channel) return `${team}:${channel}`;
  const source = str(message.source).trim();
  if (/^channel:/i.test(source) && stripChannel(source).includes(':')) return stripChannel(source);
  const conv = str(d.conversationId).trim();
  if (!/^channel:/i.test(conv)) return null;
  const rest = conv.slice(8).trim();
  const end = rest.lastIndexOf(':');
  return end > rest.indexOf(':') ? rest.slice(0, end) : null;
}

/**
 * What a rule for this one conversation names (`{targetKind, targetRef}`): the channel
 * (`<team>:<channel>`), the chat (`chat:<id>`, a 1:1 or a group) or the mail's sender. Null for your
 * own mail, which is not answered, and for a message no rule can name (native fails closed on it).
 */
export function conversationTarget(message) {
  if (!message) return null;
  const d = message.data || {};
  const m = surface(message);
  if (m.isChannel) {
    const ref = channelRef(message);
    return ref ? { targetKind: 'channel', targetRef: ref } : null;
  }
  if (m.isMail) return d.isMine !== true && m.emails[0] ? { targetKind: 'mail', targetRef: m.emails[0] } : null;
  const id = [d.chatId, message.source, d.conversationId].map(rawChatId).find(Boolean);
  if (!id || !(m.group || m.dmLike)) return null;
  return { targetKind: m.group ? 'group' : 'dm', targetRef: `chat:${id}` };
}

/** Whether `rule` names exactly `target` (a `conversationTarget`): the same channel, chat or address. */
export function sameTarget(rule, target) {
  if (!rule || !target || rule.targetKind !== target.targetKind) return false;
  if (target.targetKind === 'channel') {
    const pair = channelPair(rule.targetRef);
    return !!pair && pair === channelPair(target.targetRef);
  }
  if (target.targetKind === 'mail') return !!lower(rule.targetRef) && lower(rule.targetRef) === lower(target.targetRef);
  const id = chatId(rule.targetRef);
  return !!id && id === chatId(target.targetRef);
}

/** Unique To and Cc addresses of a mail message, yours included (`unique_mail_recipients`). */
export function mailRecipientCount(data) {
  const seen = new Set();
  for (const key of ['to', 'cc', 'toRecipients', 'ccRecipients']) {
    const list = data?.[key];
    if (!Array.isArray(list)) continue;
    for (const entry of list) {
      const address = lower([entry?.emailAddress?.address, entry?.address, entry].find(v => typeof v === 'string'));
      if (address) seen.add(address);
    }
  }
  return seen.size;
}

/** Native's choice when none is made (`resolve_mail_reply_all`): Reply all for 2 to 8 addresses, yours included. */
export const replyAllDefault = count => count >= 2 && count <= 8;

// ---------------------------------------------------------------- Reports & Briefings

const startedAt = run => Number(run?.data?.startedAt) || 0;
const newestFirst = (a, b) => startedAt(b) - startedAt(a) || (b.updatedAt || 0) - (a.updatedAt || 0);

/**
 * What a run read of what happens (chats, messages, replies owed, Twin activity, done tasks):
 * "New since <the last run>", or "First run: …" for one with no earlier run; '' for a run about
 * one message, meeting or task, or one from before Connect kept this.
 */
export function coverageLabel(run, zone) {
  const c = run?.data?.coverage;
  if (!c || typeof c !== 'object') return '';
  if (Number(c.from) > 0) return `New since ${formatDateTime(Number(c.from), zone)}`;
  return 'First run: read its whole period';
}

/** A run that published a structured report (KPI cards and sections), not a plain summary. */
export const isReportRun = run => run?.kind === 'automation_run' && Array.isArray(run.data?.output?.sections) && run.data.output.sections.length > 0;

/** The reports: those in the snapshot and in loaded Run log pages (`extra`), each once, newest first. */
export function reportRuns(s, extra = []) {
  const byId = new Map();
  for (const run of [...records(s, 'automation_run'), ...(extra || [])]) {
    if (isReportRun(run) && !byId.has(run.id)) byId.set(run.id, run);
  }
  return [...byId.values()].sort(newestFirst);
}

/** The report to read: the one with `id`, else the newest; null when there is none. */
export const selectedReport = (runs, id) => runs.find(r => r.id === id) || runs[0] || null;

/** The newest report of each workflow that went to Today, newest first, at most `n`. */
export function latestPinnedReports(s, n = 2) {
  const seen = new Set();
  const out = [];
  for (const run of reportRuns(s)) {
    if (!(run.data.delivered || []).includes('today') || seen.has(run.data.automationId)) continue;
    seen.add(run.data.automationId);
    out.push(run);
  }
  return out.slice(0, n);
}

const CATEGORY = { daily: ['Daily plan', 'info'], weekly: ['Weekly wins', 'success'], meeting: ['Pre-meeting', 'purple'] };
/** The report's kind as a badge: `[label, tone]`. A briefing's (its workflow in `s` has a
 *  Briefing step) is "Briefing", whatever its category. */
export function reportCategory(run, s) {
  if (s && records(s, 'automation').some(a => a.id === run?.data?.automationId && a.data?.briefing)) return ['Briefing', 'info'];
  return CATEGORY[run?.data?.category] || ['Report', 'neutral'];
}

const words = text => str(text).trim().replace(/\s+/g, ' ').toLowerCase();
/**
 * The report's suggested tasks, each with `inTasks` when a task with the same words exists;
 * `pending` counts the others; `created` when the run made them itself (`deliver.createTasks`).
 */
export function reportTasks(s, run) {
  const known = new Set(tasksOf(s).map(t => words(t.data?.text)).filter(Boolean));
  const tasks = (run?.data?.output?.suggestedTasks || [])
    .filter(t => str(t?.title).trim())
    .map(t => ({ title: t.title, due: str(t.due) || null, inTasks: known.has(words(t.title)) }));
  const created = (run?.data?.delivered || []).includes('tasks_created') || (run?.data?.createdTaskIds || []).length > 0;
  return { tasks, pending: tasks.filter(t => !t.inTasks).length, created };
}

const INSPECTABLE = new Set(['twin_activity', 'twin_approval', 'automation_run']);
const OPEN = { message: 'open-message', event: 'event', meeting: 'meeting-open' };
/**
 * What a record a report cites is and how it opens: `inspect-event` (the Thread Inspector) for
 * Twin activity, approvals and runs; the Inbox, the meeting or Meetings for one still in Connect;
 * `action: null` for anything else.
 */
export function sourceTarget(s, run, id) {
  const cited = (run?.data?.sources || []).find(x => x.id === id);
  const kind = cited?.kind || s.records.find(r => r.id === id && (INSPECTABLE.has(r.kind) || OPEN[r.kind]))?.kind || null;
  if (!kind) return { kind: null, action: null };
  if (INSPECTABLE.has(kind)) return { kind, action: 'inspect-event' };
  return { kind, action: OPEN[kind] && s.records.some(r => r.id === id && r.kind === kind) ? OPEN[kind] : null };
}

/** The threads and events a report links, with how each opens (`sourceTarget`). */
export function reportLinkedEvents(s, run) {
  return (run?.data?.output?.linkedEvents || [])
    .filter(ev => str(ev?.eventId))
    .map(ev => ({ eventId: ev.eventId, label: str(ev.label) || ev.eventId, ...sourceTarget(s, run, ev.eventId) }));
}

// ---------------------------------------------------------------- Thread Inspector

/** The names your own lines carry: the account's name and address and the Twin's aliases. */
export function myNames(s) {
  const c = s?.connection;
  const aliases = records(s, 'twin_settings').flatMap(r => r.data?.nameAliases || []);
  return [...new Set([c?.displayName, c?.email, ...aliases].map(v => str(v).trim()).filter(Boolean))];
}

const OUTCOME_TONE = {
  auto_sent: 'success', approved_sent: 'success', manual_followup: 'success',
  auto_sent_halted: 'warning', held_for_approval: 'warning', pending: 'warning',
  draft_saved: 'info', downgraded_to_draft: 'info', requeued_new_context: 'info', aborted_user_replied: 'info',
  dispatch_failed: 'error',
};
/** The event names a workflow run starts on, in words. */
const EVENT_RUN = {
  mail_from: 'Mail', chat_from: 'Teams message', channel_message: 'Channel message', critical: 'Critical item', meeting_ended: 'Meeting ended',
  meeting_soon: 'Meeting soon', meeting_transcript_ready: 'Transcript ready', message_flagged: 'Flagged message', task_overdue: 'Overdue task',
};
/** Whether the automation `a` picks an outcome for the email that starts it: by hand it has none, so native refuses the run. */
export const needsMail = a => !!a?.outcomes?.length;
export const NEEDS_MAIL = 'It runs when an email arrives. To try it, open it and test it on a recent one.';

/** What started a run, without the record it names: "Run now", "Schedule · 09:00", "Catch-up for 09:00", "Teams message". */
export function triggerWords(trigger, startedAt, zone) {
  const t = trigger || {};
  const at = formatTime(t.scheduledAt || startedAt, zone);
  if (t.kind === 'manual') return 'Run now';
  if (t.kind === 'schedule') return `Schedule · ${at}`;
  if (t.kind === 'catch_up') return `Catch-up for ${at}`;
  return EVENT_RUN[t.event] || 'Event';
}
const RUN_STATUS = { ok: ['Done', 'success'], failed: ['Failed', 'error'], skipped: ['Skipped', 'neutral'], cancelled: ['Stopped', 'neutral'] };
const ROLES = new Set(['context', 'mine', 'trigger', 'twin', 'after', 'held', 'aborted']);
const flagLabel = flag => {
  const t = str(flag).replace(/_/g, ' ').trim();
  return t ? t[0].toUpperCase() + t.slice(1) : '';
};
/**
 * The lines in time order (a stable sort, so equal times keep native's order); a line with no time
 * keeps its place. Native lists a cancelled Twin line (at its createdAt) before the later
 * messages, though the reply that stopped it can be earlier.
 */
function chronological(lines) {
  const slots = lines.map((m, i) => (num(m.at) == null ? -1 : i)).filter(i => i >= 0);
  const timed = slots.map(i => lines[i]).sort((x, y) => x.at - y.at);
  const out = lines.slice();
  slots.forEach((i, k) => { out[i] = timed[k]; });
  return out;
}

/** A run's output items as `{ text, source }`, `source` the cited source's `{ title, kind, channel }`. */
function runItems(ev) {
  const sources = Array.isArray(ev.sources) ? ev.sources : [];
  return (Array.isArray(ev.output?.items) ? ev.output.items : [])
    .filter(i => str(i?.text).trim())
    .map(i => {
      const src = i.sourceId == null ? null : sources.find(x => x?.id === i.sourceId);
      return { text: str(i.text).trim(), source: str(src?.title).trim() ? { title: str(src.title).trim(), kind: str(src.kind) || 'message', channel: str(src.channel) } : null };
    });
}

/** The time on `day`, else the date and time; '' for none. */
const when = (sec, zone, day) => (num(sec) && isValidDate(sec) ? (dayKey(sec, zone) === day ? formatTime(sec, zone) : formatDateTime(sec, zone)) : '');

/**
 * The Thread Inspector's view of a `twin_event_inspect` answer. `eventId` is the id asked for (an
 * automation run's answer does not carry it); `me` the names your own lines carry (`myNames`), so
 * your reply that stopped the Twin reads "Sent by You". Thread roles: context, mine, trigger,
 * twin, after, held (a draft held for you) and aborted (cancelled before sending); `tag` replaces
 * a line's usual label.
 */
export function inspectorView(answer, { eventId, zone, me = [], nowMs = Date.now() } = {}) {
  const a = answer || {};
  const ev = a.event || {};
  const kind = str(a.kind) || 'twin_activity';
  const run = kind === 'automation_run';
  const outcome = run ? str(ev.status) || 'ok' : kind === 'twin_approval' ? 'held_for_approval' : str(ev.outcome) || 'activity';
  const at = num(a.at);
  const day = at ? dayKey(at, zone) : null;
  const mine = new Set((me || []).map(lower).filter(Boolean));
  const raw = chronological((Array.isArray(a.thread) ? a.thread : []).filter(Boolean));
  const thread = raw.map(m => {
    let role = ROLES.has(m.role) ? m.role : 'context';
    let tag = null;
    if ((role === 'twin' && outcome === 'manual_followup') || (role === 'after' && mine.has(lower(m.who)))) role = 'mine';
    else if (role === 'twin' && run) tag = ['Workflow output', 'info'];
    else if (role === 'aborted' && outcome === 'dismissed') tag = ['Dismissed draft', 'neutral'];
    return { who: str(m.who), at: when(m.at, zone, day), role, text: str(m.text), ...(tag ? { tag } : {}) };
  });
  const times = [at, ...raw.map(m => num(m.at))].filter(Boolean);
  const inboxMessageId = str(a.inboxMessageId) || null;
  return {
    eventId: str(eventId) || str(ev.id) || null,
    kind,
    outcome,
    target: str(a.target) || 'Conversation',
    // A run's own subtitle names its trigger by its code ("Automation · catch_up").
    subtitle: run ? `Workflow · ${triggerWords(ev.trigger, ev.startedAt ?? at, zone)}` : str(a.subtitle),
    channel: str(ev.channel),
    outcomeBadge: run ? RUN_STATUS[outcome] || [outcome, 'neutral'] : [str(a.outcomeBadge) || 'Activity', OUTCOME_TONE[outcome] || 'neutral'],
    at: when(at, zone, dayKey(nowMs, zone)),
    playbook: str(a.playbook),
    confidence: num(a.confidence) == null ? '' : `${Math.round(a.confidence * 100)}%`,
    // The confidence the reply needed: the rule's or its playbook's, whichever was higher.
    threshold: num(a.confidenceThreshold) == null ? '' : `${Math.round(a.confidenceThreshold * 100)}%`,
    why: str(a.why),
    riskFlags: (Array.isArray(a.riskFlags) ? a.riskFlags : []).map(flagLabel).filter(Boolean),
    // A run's sources name what it read; their `excerpt` is only the source's kind.
    // A reply's citations are `{source, title}` (voice pipeline) or, in older records, `{path, excerpt}`.
    kbExcerpts: (Array.isArray(a.kbExcerpts) ? a.kbExcerpts : []).flatMap(k => {
      if (str(k?.path).trim()) return [{ path: str(k.path).trim(), excerpt: run ? '' : str(k.excerpt) }];
      if (str(k?.source).trim()) return [{ source: str(k.source).trim(), title: str(k.title).trim() }];
      return [];
    }),
    thread,
    // A run's points to act on, each with the source Claude cited (when Connect gave it that one).
    outputItems: run ? runItems(ev) : [],
    inboxMessageId,
    ruleId: run ? null : str(a.rule?.id) || str(ev.ruleId) || null,
    automationId: run ? str(ev.automationId) || null : null,
    canFollowUp: !!inboxMessageId,
    // The newest message shown: a follow-up's pre-send check stops on anything newer.
    seenAt: times.length ? Math.max(...times) : null,
  };
}
