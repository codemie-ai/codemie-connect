// Automations (spec 5.6, DESIGN 6.6): the hub of six tabs — Approvals & Catch-up, Reports &
// Briefings, Communication Rules, Workflows (the list, the starter templates and the trigger
// builder), Voice & Knowledge and the Audit Log, with the Thread Inspector over them — and Today's
// Automation results card. Pure HTML renderers and form logic, so node:test can import them.
//
// Run output is rendered only from `output.summaryBlocks` (ruling R26): every text is escaped,
// a link gets an address only from a block's `href` and opens through native by its index;
// `summaryMarkdown` is never parsed here (only copied).
import { escapeHtml as e } from './store.js';
import flowTemplates from './flow-templates.js';
import { icon } from './icons.js';
import { attrsOf, badge, button, card, checkbox, emptyState, field, segmented, select, spinner, textArea, textInput, toggle } from './ui.js';
import { records, workflowsOn } from './selectors.js';
import { agoLabel, dateFromKey, dayKey, formatDateTime, zonedParts } from './format.js';
import { draftError, modelLabel, profileName, providerLabel } from './draft-state.js';
import { activateTab, normalizeDock } from './dock-model.js';
import { renderDock } from './dock-view.js';
import {
  PILL_MODES, triggerWords, autopilotArmed, catchupCounts, catchupSince, commRules, conversationTarget, inspectorView, latestPinnedReports, mailRecipientCount,
  matchRule, myNames, pendingApprovals, pendingApprovalsCount, pendingTwinDrafts, reportRuns, sameTarget, twinInUse,
  interruptedApprovals, interruptedNote, coverageLabel, approvalOutcome, needsMail, NEEDS_MAIL,
} from './twin-model.js';
import { isChannelTracking, matchesNoChannel, setupView, claudeWords, sayHtml } from './workflow-sentence.js';
import { newTestState, testView } from './workflow-test.js';
import { readCutsBlock, renderReportsTab, renderThreadInspector } from './view-reports.js';
import {
  PATTERN_MATCHES, RULE_CHANNELS_MAX, channelCatalog, channelChoices, channelEntryText, channelTeams, channelsRefused, exactPicks, isTeamEntry, overCapChannels, patternMatches, plainNameChannel, titledChannels,
} from './channel-picker.js';

/** The page's tabs as the hash names them (`#/automations/<tab>`), with their section tab. */
export const AUTOMATION_TABS = [['catchup', 'auto-catchup'], ['reports', 'auto-reports'], ['rules', 'auto-rules'], ['workflows', 'auto-list'], ['studio', 'auto-studio'], ['runs', 'auto-runs']];
/** v1's hash names: the list and its templates are Workflows now. */
const OLD_TABS = { automations: 'workflows', templates: 'workflows' };
/** The hub's tab for a hash name: an old one opens Workflows, an unknown one the first tab. */
export function hubTab(name) {
  const tab = OLD_TABS[name] || name;
  return AUTOMATION_TABS.some(([id]) => id === tab) ? tab : AUTOMATION_TABS[0][0];
}
/** The hub's sections (spec 5.6), in one section at first. Workflows keeps v1's pin to Today
 *  ("Automation results", the `automations` widget) and v1's `auto-list` id, the Audit Log v1's
 *  `auto-runs`, so a saved layout keeps them; the new tabs join its last section. */
export const AUTOMATIONS_DOCK = {
  title: 'Automations',
  tabs: {
    'auto-catchup': { title: 'Approvals & Catch-up', icon: 'inbox', min: 400, w: 900 },
    'auto-reports': { title: 'Reports & Briefings', icon: 'book', min: 420, w: 900 },
    'auto-rules': { title: 'Communication Rules', icon: 'sliders', min: 400, w: 900 },
    'auto-list': { title: 'Workflows', icon: 'automations', min: 400, w: 900, pin: 'automations', pinTitle: 'Automation results' },
    'auto-studio': { title: 'Voice & Knowledge', icon: 'skill', min: 400, w: 900 },
    'auto-runs': { title: 'Audit Log', icon: 'history', min: 380, w: 700 },
  },
  initial: [['auto-catchup', 'auto-reports', 'auto-rules', 'auto-list', 'auto-studio', 'auto-runs']],
};
/** The sections only workflows use, gone while Workflows are off. */
const WORKFLOW_SECTIONS = ['auto-reports', 'auto-list'];
const DOCK_WITHOUT_WORKFLOWS = {
  ...AUTOMATIONS_DOCK,
  tabs: Object.fromEntries(Object.entries(AUTOMATIONS_DOCK.tabs).filter(([id]) => !WORKFLOW_SECTIONS.includes(id))),
  initial: AUTOMATIONS_DOCK.initial.map(tabs => tabs.filter(id => !WORKFLOW_SECTIONS.includes(id))),
};
/** The hub's sections as snapshot `s` has Workflows switched; all of them until the first snapshot is read, so a link to one is kept. */
export const automationsDock = s => (!s || workflowsOn(s) ? AUTOMATIONS_DOCK : DOCK_WITHOUT_WORKFLOWS);
export const NAME_MAX = 80;
export const PROMPT_MAX = 4000;
export const DAYS = [[1, 'Mon'], [2, 'Tue'], [3, 'Wed'], [4, 'Thu'], [5, 'Fri'], [6, 'Sat'], [7, 'Sun']];
const PLURAL_DAYS = { 1: 'Mondays', 2: 'Tuesdays', 3: 'Wednesdays', 4: 'Thursdays', 5: 'Fridays', 6: 'Saturdays', 7: 'Sundays' };

/** The trigger builder's five families (spec 5.4.1): `[id, label, icon]`. */
export const FAMILIES = [
  ['schedule', 'Schedule', 'clock'],
  ['message', 'Message', 'chat'],
  ['meeting', 'Calendar & meetings', 'calendar-clock'],
  ['flag', 'Tasks & flags', 'flag'],
  ['manual', 'On demand', 'play'],
];
/** Native's events (`EventKind`): `[event, label, family]`. */
export const EVENTS = [
  ['mail_from', 'Outlook mail from…', 'message'],
  ['chat_from', 'A Teams chat message from…', 'message'],
  ['channel_message', 'A message in a team channel', 'message'],
  ['critical', 'A critical item', 'message'],
  ['meeting_soon', 'Before a meeting starts', 'meeting'],
  ['meeting_ended', 'A meeting ends', 'meeting'],
  ['meeting_transcript_ready', 'A meeting’s transcript is ready', 'meeting'],
  ['message_flagged', 'A message is flagged', 'flag'],
  ['task_overdue', 'A task becomes overdue', 'flag'],
];
const FAMILY_OF = Object.fromEntries(EVENTS.map(([event, , family]) => [event, family]));
const FIRST_EVENT = { message: 'mail_from', meeting: 'meeting_soon', flag: 'message_flagged' };
const eventsOf = family => EVENTS.filter(([, , f]) => f === family).map(([v, label]) => [v, label]);
/** Events a message starts (native `is_message_event`): senders, @mentions, waits and replies. */
const MESSAGE_EVENTS = new Set(['mail_from', 'chat_from', 'channel_message', 'critical', 'message_flagged']);
/** Events whose senders native requires. */
const FROM_PEOPLE = new Set(['mail_from', 'chat_from']);
/** Where an event's message arrives, or whose task it is (native `scopes_for`); '' is any. */
const ANYWHERE = [['', 'Anywhere'], ['dm', '1:1 chats'], ['group', 'Group chats'], ['channel', 'Team channels'], ['mail', 'Outlook mail']];
export const SCOPES = {
  chat_from: [['', 'Any chat'], ['dm', '1:1 chats'], ['group', 'Group chats']],
  critical: ANYWHERE,
  message_flagged: ANYWHERE,
  task_overdue: [['', 'Any task'], ['mine', 'Mine'], ['theirs', 'Someone else’s'], ['delegated', 'Delegated by me']],
};
const EVERY = [15, 30, 60, 120, 240, 480];
const BEFORE = [5, 10, 15, 30, 60, 120];
// One thing a workflow does with what Claude wrote, as native runs it: a post to a chat or channel
// takes the place of a reply in the thread, and one mode says whether it waits for approval.
const REPLY_ACTIONS = [['off', 'Don’t reply or post'], ['draft', 'Prepare a reply draft for me'], ['reply', 'Reply in the thread'], ['post', 'Post the result to a chat or channel']];
const POST_ACTIONS = [['off', 'Don’t post'], ['post', 'Post the result to a chat or channel']];
const SEND_MODES = [['ask_approval', 'Hold for my approval'], ['auto_confident', 'Send when confident, hold the rest']];
const CATEGORIES = [['', 'Not set'], ['daily', 'Daily plan'], ['weekly', 'Weekly wins'], ['meeting', 'Meeting'], ['custom', 'Custom']];
// A mail trigger's recipient filter and keyword scope (spec "Record shape", "Behaviour 1–2");
// valid only on `mail_from`, and omitted from the saved trigger at their defaults.
/** Triggers that take pattern filters, and the parts of a message a filter reads. */
const PATTERN_EVENTS = new Set(['mail_from', 'chat_from', 'channel_message']);
/** Example rows of the "Match by meaning" switch (native keeps at most 5). */
const MEANING_EXAMPLES = 5;
const PATTERN_FIELDS = [['subject', 'Subject'], ['body', 'Body'], ['sender', 'Sender']];
const MAX_PATTERNS = 10;
const RECIPIENT_FILTERS = [['anywhere', 'Anywhere'], ['to', 'To'], ['to_or_cc', 'To or Cc']];

// ---------------------------------------------------------------- templates

/** The four flow templates (Budget requests, Client support, Relevant-only, Morning briefing), from the one JSON file. */
const FLOW_TEMPLATES = Object.entries(flowTemplates).map(([id, t]) => ({ id, ...t, automation: { ...t.automation, templateId: id } }));

/** The starter workflows (spec 5.4.3), as `automation_save` takes them. */
export const WORKFLOW_TEMPLATES = [
  {
    id: 'daily-9am', name: '09:00 Daily plan & prep', iconName: 'coffee',
    description: 'Each weekday at 09:00: what came in overnight, what your Twin handled, the meetings to prepare for and the tasks due today.',
    automation: {
      name: '09:00 Daily plan & prep', templateId: 'daily-9am', category: 'daily',
      trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '09:00' },
      read: { calendarToday: true, calendarPrep: true, needsReply: true, overnightMessages: true, tasksDue: true, twinActivity: true },
      prompt: 'Write my daily plan. Start with what arrived overnight that needs me, and what my Twin answered or held. Then list today’s meetings that need preparation and why. End with the tasks due today and the three things to do first. Suggest tasks for anything I should not forget.',
      deliver: { report: true, today: true, notify: true }, catchUp: true,
    },
  },
  {
    id: 'friday-wins', name: 'Friday weekly wins', iconName: 'activity',
    description: 'On Friday afternoon: what you finished and its impact, what your Twin handled, what is still open and what to carry into next week.',
    automation: {
      name: 'Friday weekly wins', templateId: 'friday-wins', category: 'weekly',
      trigger: { kind: 'schedule', days: [5], time: '16:00' },
      read: { calendarWeek: true, waiting: true, commitmentsNotes: true, tasksCompletedDays: 7, twinActivity: true },
      prompt: 'Write my weekly wins. Group what I completed this week into achievements with their impact. Then name what is still open or waiting on others. End with up to three priorities for next week, as suggested tasks.',
      deliver: { report: true, today: true }, catchUp: true,
    },
  },
  {
    id: 'pre-meeting-dossier', name: 'Pre-meeting dossier', iconName: 'users',
    description: '15 minutes before a meeting: who is coming, your recent threads with them, open items and what to ask.',
    automation: {
      name: 'Pre-meeting dossier', templateId: 'pre-meeting-dossier', category: 'meeting',
      trigger: { kind: 'event', event: 'meeting_soon', senders: [], keywords: [], beforeMins: 15 },
      read: { triggerConversation: true, calendarPrep: true, commitmentsNotes: true },
      prompt: 'Prepare me for the meeting that starts soon. Say who is attending and what each of them last discussed with me. List open items and promises that involve them, and suggest two or three questions to ask. Keep it to one screen.',
      deliver: { report: true, notify: true }, catchUp: false,
    },
  },
  {
    id: 'post-meeting-tasks', name: 'After the meeting: tasks', iconName: 'tasks',
    description: 'When a meeting’s transcript is ready: the decisions made and the action items, turned into tasks.',
    automation: {
      name: 'After the meeting: tasks', templateId: 'post-meeting-tasks', category: 'meeting',
      trigger: { kind: 'event', event: 'meeting_transcript_ready', senders: [], keywords: [] },
      read: { triggerConversation: true, commitmentsNotes: true },
      prompt: 'Read the meeting that just ended. List the decisions made and the action items with their owners and due dates. Suggest a task for each action item that is mine.',
      deliver: { report: true, today: true, createTasks: true }, catchUp: false,
    },
  },
  {
    id: 'chats-digest', name: 'Daily chats digest', iconName: 'chat',
    description: 'Once a day: a summary of the Teams chats you choose, read in full, with decisions, questions to you and links worth opening.',
    automation: {
      name: 'Daily chats digest', templateId: 'chats-digest', category: 'daily',
      trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '18:00' },
      read: {},
      prompt: 'Summarize each chosen chat for the period. For every chat give: the main topics in two or three bullets, decisions made, questions or requests addressed to me, and links or files worth opening (with their address). Skip small talk. Then list what needs my answer, most urgent first, as suggested tasks. Write in the language most of the chat uses.',
      deliver: { report: true, today: true }, catchUp: true,
    },
  },
  ...FLOW_TEMPLATES,
  {
    id: 'custom', name: 'Custom workflow', iconName: 'sliders',
    description: 'A blank workflow: choose what starts it, what Claude reads and what it does with the result.',
    automation: { name: '', trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '09:00' }, prompt: '', deliver: { today: true } },
  },
];

/** v1's templates (DESIGN 6.6). Kept for the status smoke and old links; Workflows shows the six above. */
export const TEMPLATES = [
  {
    id: 'morning-brief', name: 'Morning brief', iconName: 'coffee',
    description: 'Before your day starts: what can’t wait, the meetings to prepare for and your promises due today.',
    automation: {
      name: 'Morning brief', trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '08:45' },
      read: { calendarToday: true, needsReply: true, commitmentsNotes: true },
      prompt: 'Write my morning brief. Start with what can’t wait: critical items and replies that are overdue. Then name the meetings today that need preparation and why. End with the commitments due today or overdue. Keep it short and skip anything that needs no action from me.',
      deliver: { today: true, notify: true }, catchUp: true,
    },
  },
  {
    id: 'draft-replies', name: 'Draft replies to someone', iconName: 'reply',
    description: 'When mail arrives from the people you name, Claude prepares a reply on that conversation. You review and send it yourself.',
    automation: {
      name: 'Draft replies', trigger: { kind: 'event', event: 'mail_from', senders: [], keywords: [] },
      read: { triggerConversation: true, mailFromSenderDays: 7 },
      prompt: 'Draft a reply to the message that started this run. Answer each question it asks. Where you need a fact you don’t have, leave a gap in square brackets instead of guessing. Match the tone of the conversation.',
      deliver: { today: true, draftReply: true }, catchUp: false,
    },
  },
  {
    id: 'end-of-day', name: 'End-of-day wrap-up', iconName: 'check-circle',
    description: 'At the end of the workday: what is still waiting for you, what you promised and what to pick up first tomorrow.',
    automation: {
      name: 'End-of-day wrap-up', trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '17:30' },
      read: { calendarToday: true, needsReply: true, commitmentsNotes: true },
      prompt: 'Wrap up my day. List the replies still waiting for me and the commitments that are due or overdue. Then suggest the three things to pick up first tomorrow morning.',
      deliver: { today: true }, catchUp: false,
    },
  },
  {
    id: 'weekly-reflection', name: 'Weekly reflection', iconName: 'activity',
    description: 'On Friday afternoon: what moved this week, what is still open and what to carry into next week.',
    automation: {
      name: 'Weekly reflection', trigger: { kind: 'schedule', days: [5], time: '16:00' },
      read: { needsReply: true, commitmentsNotes: true },
      prompt: 'Help me close the week. From my commitments and notes, say what got done and what is still open. Name the replies I still owe. End with up to three priorities for next week.',
      deliver: { today: true }, catchUp: true,
    },
  },
];

// ---------------------------------------------------------------- words

const listOf = (values, joiner = 'or') => {
  if (values.length <= 2) return values.join(` ${joiner} `);
  return `${values.slice(0, 2).join(', ')} ${joiner} ${values.length - 2} more`;
};
const quoted = values => values.map(v => `“${v}”`).join(' or ');
/** "30 min", "2 h". */
const minutes = m => (m % 60 === 0 ? `${m / 60} h` : `${m} min`);

/** "Weekdays", "Fridays", "Every day", "Mon, Wed and Fri". */
export function daysLabel(days = []) {
  const set = [...new Set(days.map(Number))].filter(d => d >= 1 && d <= 7).sort((a, b) => a - b);
  const key = set.join(',');
  if (key === '1,2,3,4,5') return 'Weekdays';
  if (key === '1,2,3,4,5,6,7') return 'Every day';
  if (key === '6,7') return 'Weekends';
  if (set.length === 1) return PLURAL_DAYS[set[0]];
  const short = set.map(d => DAYS[d - 1][1]);
  return short.length > 1 ? `${short.slice(0, -1).join(', ')} and ${short.at(-1)}` : 'No days';
}

const SCOPE_WORDS = { dm: '1:1 ', group: 'group ' };
const TASK_WORDS = { mine: 'one of your tasks', theirs: 'someone else’s task', delegated: 'a task you delegated' };

/** The trigger as a sentence: "Weekdays at 08:45", "When mail arrives from @epam.com". */
export function triggerSummary(a) {
  const t = a?.trigger || {};
  if (t.kind === 'manual') return 'When you run it';
  if (t.kind !== 'event') {
    if (t.everyMins) return `${daysLabel(t.days)}, every ${minutes(Number(t.everyMins))} from ${t.time || '--:--'}${t.windowEnd ? ` to ${t.windowEnd}` : ''}`;
    return `${daysLabel(t.days)} at ${t.time || '--:--'}`;
  }
  const senders = listOf(t.senders || []);
  const about = (t.keywords || []).length ? ` about ${quoted(t.keywords)}` : '';
  const named = t.mentionOrName ? ' that names you' : '';
  const waits = t.unansweredMins ? `, unanswered for ${minutes(Number(t.unansweredMins))}` : '';
  switch (t.event) {
    case 'chat_from': return `When a ${SCOPE_WORDS[t.scope] || ''}Teams message${named} arrives from ${senders || 'the people you name'}${about}${waits}`;
    case 'channel_message': return `When a message${named} arrives in ${listOf(t.channels || []) || 'a team channel'}${senders ? ` from ${senders}` : ''}${about}${waits}`;
    case 'critical': return `When a critical item arrives${senders ? ` from ${senders}` : ''}${about}${waits}`;
    case 'meeting_ended': return `When a meeting${about} ends`;
    case 'meeting_soon': return `${minutes(Number(t.beforeMins) || 15)} before a meeting${about} starts`;
    case 'meeting_transcript_ready': return `When the transcript of a meeting${about} is ready`;
    case 'message_flagged': return `When you flag a message${senders ? ` from ${senders}` : ''}${about}${waits}`;
    case 'task_overdue': return `When ${TASK_WORDS[t.scope] || 'a task'}${about} becomes overdue`;
    default: return `When mail${named} arrives from ${senders || 'the people you name'}${about}${waits}`;
  }
}

/** The trigger's icon: its family's. */
const triggerIcon = a => {
  const t = a?.trigger || {};
  if (t.kind === 'manual') return 'play';
  if (t.kind !== 'event') return 'clock';
  return FAMILY_OF[t.event] === 'meeting' ? 'calendar-clock' : FAMILY_OF[t.event] === 'flag' ? 'flag' : 'bell';
};

const DELIVER_LABELS = [['report', 'Report'], ['today', 'Today'], ['notify', 'Notification'], ['draftReply', 'Reply draft']];
const DELIVER_WORDS = { report: 'a report', today: 'Today', notify: 'a notification', draftReply: 'a reply draft' };

/** "Delivers to Today and a notification." */
export function deliveriesSentence(deliver = {}) {
  const words = Object.keys(DELIVER_WORDS).filter(key => deliver[key]).map(key => DELIVER_WORDS[key]);
  if (!words.length) return 'Kept in the Audit Log only.';
  return `Delivers to ${words.length > 1 ? `${words.slice(0, -1).join(', ')} and ${words.at(-1)}` : words[0]}.`;
}

/** When a schedule runs next, in the workspace zone: "Today 17:30", "Tomorrow 08:45", "Fri 16:00". */
export function nextRunLabel(a, zone, nowMs = Date.now()) {
  const t = a?.trigger || {};
  if (t.kind !== 'schedule' || !/^\d{2}:\d{2}$/.test(t.time || '') || !(t.days || []).length) return '';
  const [hh, mm] = t.time.split(':').map(Number);
  const p = zonedParts(nowMs, zone);
  const today = dateFromKey(dayKey(nowMs, zone));
  for (let i = 0; i < 8; i++) {
    const d = new Date(today);
    d.setDate(today.getDate() + i);
    const weekday = ((d.getDay() + 6) % 7) + 1;
    if (!t.days.map(Number).includes(weekday) || (i === 0 && hh * 60 + mm <= p.hour * 60 + p.minute)) continue;
    return `${i === 0 ? 'Today' : i === 1 ? 'Tomorrow' : DAYS[weekday - 1][1]} ${t.time}`;
  }
  return '';
}

/** "$0.02" for CodeMie; "≈ $0.02" for a subscription, whose figure is Claude Code's estimate. */
export function costLabel(cost, profile) {
  if (cost == null || !Number.isFinite(Number(cost))) return '';
  const n = Number(cost);
  const text = `$${n > 0 && n < 0.01 ? n.toFixed(3) : n.toFixed(2)}`;
  return String(profile || '').startsWith('codemie:') ? text : `≈ ${text}`;
}
const costTitle = profile => (String(profile || '').startsWith('codemie:') ? 'Cost reported by CodeMie' : 'Claude Code’s estimate. Your subscription covers it.');

/** "900 ms", "3.1 s", "1 min 5 s". */
export function durationText(ms) {
  if (ms == null) return '';
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1).replace(/\.0$/, '')} s`;
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)} min${s % 60 ? ` ${s % 60} s` : ''}`;
}

// ---------------------------------------------------------------- snapshot projections

/** The saved automations, by name. */
export const automationList = s => records(s, 'automation').slice().sort((a, b) => String(a.data.name).localeCompare(String(b.data.name)));
const started = run => Number(run?.data?.startedAt) || 0;
const newest = runs => runs.sort((a, b) => started(b) - started(a) || (b.updatedAt || 0) - (a.updatedAt || 0))[0] || null;
/** The latest run of an automation the snapshot carries (any status). */
export const latestRun = (s, id) => newest(records(s, 'automation_run').filter(r => r.data.automationId === id));
/** The latest run of an automation that went to Today. */
export const latestTodayRun = (s, id) => newest(records(s, 'automation_run').filter(r => r.data.automationId === id && (r.data.delivered || []).includes('today')));
/** The queued or running run of an automation. */
export const activeRun = (s, id) => s.jobs.find(j => j.kind === 'automation_run' && j.payload?.automationId === id && ['queued', 'running'].includes(j.state)) || null;

const STATUS = { ok: ['Done', 'success'], failed: ['Failed', 'error'], skipped: ['Skipped', 'neutral'], cancelled: ['Stopped', 'neutral'] };
const statusBadge = run => badge(...(STATUS[run.data.status] || [run.data.status || 'Unknown', 'neutral']));

/** What started a run: "Run now", "Schedule · 08:45", "Mail from Ann Lee", "Meeting ended · Planning". */
export function runTrigger(run, s) {
  const t = run.data.trigger || {};
  const zone = s?.settings?.timeZone;
  const label = triggerWords(t, run.data.startedAt, zone);
  if (['manual', 'schedule', 'catch_up'].includes(t.kind)) return label;
  const source = t.sourceId && s?.records.find(r => r.id === t.sourceId && (r.kind === 'message' || r.kind === 'event'));
  if (source?.kind === 'message' && source.data.from) return `${label} from ${source.data.from}`;
  const title = source?.data.title || (run.data.sources || []).find(x => x.id === t.sourceId)?.title;
  return title ? `${label} · ${title}` : label;
}

// ---------------------------------------------------------------- output (summary blocks, items, sources)

const WEB = /^https?:\/\//i;

function inlinesHtml(inlines, runId, nextLink) {
  return (inlines || []).map(inline => {
    let html = e(inline.text).replace(/\n/g, '<br>');
    if (inline.italic) html = `<em>${html}</em>`;
    if (inline.bold) html = `<strong>${html}</strong>`;
    // A briefing's task with no conversation opens the task (never an address, not a counted link).
    if (inline.href == null && inline.taskId != null) return `<button type="button" class="ws-run-link" data-action="task-open-today" data-id="${e(inline.taskId)}">${html}</button>`;
    if (inline.href == null) return html;
    // Native counts every link in the same order, so the index always names this one. A button,
    // never an <a href>: nothing can navigate the app window to an address Claude wrote.
    const n = nextLink();
    if (!WEB.test(String(inline.href))) return html;
    return `<button type="button" class="ws-run-link" data-action="run-link" data-id="${e(runId)}" data-link="${n}" title="${e(inline.href)}">${html}</button>`;
  }).join('');
}

/** The run's summary from its blocks: headings, paragraphs and bullet lists. `limit` blocks at most. */
export function summaryHtml(run, limit = Infinity) {
  const blocks = run.data.output?.summaryBlocks || [];
  let links = 0;
  const nextLink = () => links++;
  const out = [];
  let list = [];
  const flush = () => { if (list.length) out.push(`<ul class="ws-run-bullets">${list.join('')}</ul>`); list = []; };
  blocks.forEach((b, i) => {
    const html = inlinesHtml(b.inlines, run.id, nextLink);
    if (i >= limit) return;
    if (b.type === 'item') return list.push(`<li>${html}</li>`);
    flush();
    out.push(b.type === 'heading' ? `<h4 class="ws-run-heading">${html}</h4>` : `<p>${html}</p>`);
  });
  flush();
  return out.length ? `<div class="ws-run-summary-text">${out.join('')}</div>` : '';
}

const SOURCE_ICON = { message: 'mail', event: 'calendar', commitment: 'check-circle', note: 'note' };
const SOURCE_KIND = { message: 'Message', event: 'Meeting', commitment: 'Commitment', note: 'Note' };

/** A source as a chip: a message or meeting still in Connect opens there; others are plain. */
export function sourceChip(source, s) {
  const kind = source.kind || 'message';
  const iconName = kind === 'message' && source.channel === 'chat' ? 'chat' : SOURCE_ICON[kind] || 'info';
  const title = source.title || SOURCE_KIND[kind] || 'Source';
  const label = `${icon(iconName)}<span>${e(title)}</span>`;
  const present = s?.records.some(r => r.id === source.id && r.kind === kind);
  if (present && kind === 'message') return `<button type="button" class="ws-source-chip" data-action="open-message" data-id="${e(source.id)}" title="Open in the Inbox">${label}</button>`;
  if (present && kind === 'event') return `<button type="button" class="ws-source-chip" data-action="event" data-id="${e(source.id)}" title="Open the meeting">${label}</button>`;
  if (present) return `<span class="ws-source-chip ws-source-local" title="${e(SOURCE_KIND[kind] || 'Source')} on Today">${label}</span>`;
  return `<span class="ws-source-chip ws-source-gone" title="No longer in Connect">${label}</span>`;
}

/** The run's items, each with the source Claude cited (when it is one Connect gave it). */
export function itemsHtml(run, s, limit = Infinity) {
  const sources = run.data.sources || [];
  const items = (run.data.output?.items || []).slice(0, limit);
  if (!items.length) return '';
  return `<ul class="ws-run-items">${items.map(item => {
    const source = item.sourceId && sources.find(x => x.id === item.sourceId);
    return `<li><span class="ws-run-item-text">${e(item.text).replace(/\n/g, '<br>')}</span>${source ? sourceChip(source, s) : ''}</li>`;
  }).join('')}</ul>`;
}

/** Title, summary Markdown and items as plain text, for Copy. */
export function outputText(run) {
  const o = run?.data?.output;
  if (!o) return '';
  const items = (o.items || []).map(i => `- ${i.text}`).join('\n');
  return [o.title, o.summaryMarkdown, items].filter(Boolean).join('\n\n');
}

/** One sentence and one action for a run that failed (DESIGN 6.2, shared with drafts). */
export function runError(run, ai = {}) {
  const err = run.data.error;
  if (!err) return null;
  if (err.class) {
    const job = { id: run.id, state: 'failed', errorClass: err.class, errorCode: err.code, payload: { profile: run.data.profile, purpose: 'automation', automationId: run.data.automationId } };
    return draftError(job, { profiles: ai.profiles, settings: ai.settings, kind: 'automation' });
  }
  // Not Claude: the run could not read Microsoft 365, or storage failed. The stored sentence says what.
  if (err.code === 'needs_login') return { tone: 'warning', sentence: err.message, action: { label: 'Open Microsoft 365 settings', action: 'settings-tab', iconName: 'settings', attrs: { 'data-tab': 'microsoft' } } };
  return { tone: 'error', sentence: err.message || 'The automation could not run.', action: { label: 'Run again', action: 'automation-run', iconName: 'refresh', attrs: { 'data-id': run.data.automationId } } };
}

function errorBox(failure) {
  const { tone, sentence, action } = failure;
  return `<div class="ws-run-error ws-draft-error ws-draft-tone-${tone}" role="status">
      ${icon(tone === 'error' ? 'alert' : tone === 'info' ? 'spark' : 'info')}
      <p><strong>${e(sentence)}</strong></p>
      ${action ? `<div class="ws-draft-error-actions">${button(action.label, { action: action.action, iconName: action.iconName, size: 'sm', attrs: action.attrs })}</div>` : ''}
    </div>`;
}

const DELIVERED = { today: 'Today', notification_queued: 'Notification', draft: 'Reply draft', report: 'Reports & Briefings', tasks_created: 'Tasks' };

/** A check's `result`, as a word and the badge tone for it (DESIGN item 8). */
const CHECK_RESULT = { yes: ['Yes', 'success'], no: ['No', 'neutral'], error: ['Could not verify', 'warning'] };
/** One fact check: its label, the badge for its result, the value it found (if any) and the
 *  plugin's note. */
function checkRow(c) {
  const [word, tone] = CHECK_RESULT[c?.result] || CHECK_RESULT.error;
  return `<li class="ws-run-check-item">
    <span class="ws-run-check-head"><strong>${e(c?.label || c?.id || 'Check')}</strong>${badge(word, tone)}</span>
    ${c?.value ? `<p class="ws-muted ws-hint">${e(c.value)}</p>` : ''}
    ${c?.note ? `<p class="ws-muted ws-hint">${e(c.note)}</p>` : ''}
  </li>`;
}
/** The run record's or held approval's `checks[]` (DESIGN item 8), or '' when there are none. */
function checksBlock(checks) {
  const list = Array.isArray(checks) ? checks : [];
  if (!list.length) return '';
  return `<div class="ws-run-checks"><span class="ws-field-label">Checks</span>
    <ul class="ws-run-check-list">${list.map(checkRow).join('')}</ul>
  </div>`;
}

function runDetail(run, s, ai) {
  const d = run.data;
  const parts = [];
  const failure = d.status === 'failed' ? runError(run, ai) : null;
  if (failure) parts.push(errorBox(failure));
  if (d.status === 'skipped') parts.push(`<p class="ws-inline-note">${icon('info')}<span>${e(d.reason || 'This run was skipped.')}</span></p>`);
  // A step after a post went out that did not happen (the note, tasks or notification).
  if (d.warning) parts.push(`<p class="ws-inline-note">${icon('alert')}<span>${e(d.warning)}</span></p>`);
  if (d.output) {
    parts.push(`<div class="ws-run-output">
      <h3 class="ws-run-title">${e(d.output.title || 'Result')}</h3>
      ${summaryHtml(run)}
      ${itemsHtml(run, s)}
    </div>`);
  }
  // A workflow outcome's prepared reply (AC5): the text held for approval, escaped.
  if (d.outcomeId && typeof d.reply === 'string' && d.reply.trim()) {
    parts.push(`<div class="ws-run-reply"><span class="ws-field-label">Prepared reply</span><p>${e(d.reply).replace(/\n/g, '<br>')}</p></div>`);
  }
  // The workflow's fact checks, if it ran any (DESIGN item 8).
  if ((d.checks || []).length) parts.push(checksBlock(d.checks));
  // The chosen conversations read only in part, as the run recorded them (spec AC6).
  const cuts = readCutsBlock(run, s?.settings?.timeZone);
  if (cuts) parts.push(cuts);
  const sources = d.sources || [];
  if (sources.length) parts.push(`<div class="ws-run-sources"><span class="ws-field-label">Read · ${sources.length} source${sources.length === 1 ? '' : 's'}</span><div class="ws-chips">${sources.map(x => sourceChip(x, s)).join('')}</div></div>`);
  const delivered = (d.delivered || []).map(x => DELIVERED[x] || x);
  const meta = [
    coverageLabel(run, s?.settings?.timeZone),
    d.nothingNew ? 'Claude was not asked: nothing new' : '',
    d.profile ? `${profileName(d.profile)}${d.model ? ` · ${modelLabel(d.model)}` : ''}` : '',
    delivered.length ? `Delivered to ${delivered.join(', ')}` : d.status === 'ok' ? 'Kept in the Audit Log only' : '',
  ].filter(Boolean);
  const draftSource = d.draftId && d.trigger?.sourceId && s?.records.some(r => r.kind === 'message' && r.id === d.trigger.sourceId);
  const exists = s?.records.some(r => r.kind === 'automation' && r.id === d.automationId);
  parts.push(`<footer class="ws-run-foot">
      <span class="ws-muted ws-hint">${meta.map(e).join(' · ')}</span>
      <span class="ws-actions">
        ${draftSource ? button('Open reply draft', { action: 'open-message', size: 'sm', iconName: 'reply', attrs: { 'data-id': d.trigger.sourceId } }) : ''}
        ${d.output ? button('Copy output', { action: 'run-copy', size: 'sm', iconName: 'copy', attrs: { 'data-id': run.id } }) : ''}
        ${button('Inspect', { action: 'inspect-event', size: 'sm', variant: 'ghost', iconName: 'eye', title: 'What it read, why and what it produced', attrs: { 'data-id': run.id } })}
        ${exists ? button('Edit workflow', { action: 'automation-edit', size: 'sm', variant: 'ghost', iconName: 'edit', attrs: { 'data-id': d.automationId } }) : ''}
      </span>
    </footer>`);
  return parts.join('');
}

function runRow(run, { s, open, ai }) {
  const d = run.data;
  const zone = s?.settings?.timeZone;
  const name = s?.records.find(r => r.kind === 'automation' && r.id === d.automationId)?.data.name || d.automationName || 'Workflow';
  const cost = costLabel(d.costUsd, d.profile);
  return `<article class="ws-run${open ? ' ws-open' : ''}">
    <button type="button" class="ws-run-row" data-action="run-toggle" data-id="${e(run.id)}" aria-expanded="${open}"${open ? ` aria-controls="run-${e(run.id)}"` : ''}>
      <time class="ws-run-time" title="${e(formatDateTime(d.startedAt, zone))}">${e(formatDateTime(d.startedAt, zone))}</time>
      <span class="ws-run-what"><strong>${e(name)}</strong><span>${e(runTrigger(run, s))}</span></span>
      <span class="ws-run-status">${statusBadge(run)}</span>
      <span class="ws-run-num">${e(durationText(d.durationMs))}</span>
      <span class="ws-run-num"${cost ? ` title="${e(costTitle(d.profile))}"` : ''}>${e(cost || '—')}</span>
      ${icon('chevron-down', 'ws-run-caret')}
    </button>
    ${open ? `<div class="ws-run-detail" id="run-${e(run.id)}">${runDetail(run, s, ai)}</div>` : ''}
  </article>`;
}

/** Runs as rows; the ids in `expanded` show their output, sources and error. */
export function runLog(runs, { s, expanded = [], ai = {}, next = null, loading = false } = {}) {
  return `<div class="ws-card ws-run-log">
    <div class="ws-run-head" aria-hidden="true"><span>When</span><span>Workflow · trigger</span><span>Status</span><span>Duration</span><span>Cost</span><span></span></div>
    ${runs.map(run => runRow(run, { s, open: expanded.includes(run.id), ai })).join('')}
    ${next ? `<div class="ws-run-more">${button(loading ? 'Loading…' : 'Load older runs', { action: 'automation-runs-more', disabled: loading })}</div>` : ''}
  </div>`;
}

// ---------------------------------------------------------------- shared pieces of the hub

const loadingBox = text => `<div class="ws-auto-loading"><span class="ws-spinner" role="status" aria-label="${e(text)}"></span>${e(text)}</div>`;
const sectionHead = (title, actions = '', level = 2) => `<header class="ws-auto2-section-head"><h${level}>${e(title)}</h${level}>${actions ? `<div class="ws-actions">${actions}</div>` : ''}</header>`;
const consentButton = cap => button('Allow in Microsoft 365', { action: 'automation-consent', size: 'sm', iconName: 'shield', attrs: { 'data-cap': cap } });

/**
 * A sentence from native at the place it is about (`role="alert"`). `err.force` offers Send
 * anyway (`force`: `[action, id, extraAttrs]`) and Inspect thread (`inspect`: an event id);
 * `err.consent` the Microsoft permission it needs.
 */
function errorNote(err, { force = null, inspect = null } = {}) {
  if (!err?.message) return '';
  const warn = err.force || err.consent;
  const actions = [
    err.force && force ? button('Send anyway', { action: force[0], variant: 'primary', size: 'sm', iconName: 'reply', attrs: { 'data-id': force[1], 'data-force': 'true', ...(force[2] || {}) } }) : '',
    err.force && inspect ? button('Inspect thread', { action: 'inspect-event', size: 'sm', variant: 'ghost', iconName: 'eye', attrs: { 'data-id': inspect } }) : '',
    err.consent ? consentButton(err.consent) : '',
  ].join('');
  return `<div class="ws-auto2-error ws-draft-error ws-draft-tone-${warn ? 'warning' : 'error'}" role="alert">${icon('alert')}<p>${e(err.message)}</p>${actions ? `<div class="ws-draft-error-actions">${actions}</div>` : ''}</div>`;
}

/** What a Twin event did, as a badge: `[label, tone]`. */
const OUTCOMES = {
  auto_sent: ['Auto-replied', 'success'], approved_sent: ['Sent after approval', 'success'], manual_followup: ['Follow-up sent', 'success'],
  held_for_approval: ['Held for you', 'warning'], auto_sent_halted: ['Stopped mid-burst', 'warning'], dispatch_failed: ['Send failed', 'error'],
  draft_saved: ['Draft prepared', 'info'], downgraded_to_draft: ['Switched to draft', 'info'],
  aborted_user_replied: ['Collision prevented', 'info'], requeued_new_context: ['Re-read the thread', 'info'], dismissed: ['Dismissed', 'neutral'],
  skipped: ['No reply needed', 'neutral'],
};
const outcomeOf = (outcome, fallback) => OUTCOMES[outcome] || [fallback || 'Activity', 'neutral'];
const CHANNEL_ICON = { mail: 'mail', channel: 'users', chat: 'chat' };
const eventAt = r => Number(r?.data?.createdAt) || Number(r?.data?.at) || Number(r?.updatedAt) || 0;

// ---------------------------------------------------------------- the page

/** The Automations hub: its heading (Autopilot, a rule, a workflow), then its sections as
 *  `ctx.dock` (`{layouts, locked}`) has them, and the Thread Inspector when one is open. */
export function automations(s, ctx = {}) {
  const ui = ctx.state?.automations || {};
  const on = workflowsOn(s);
  const def = automationsDock(s);
  const wanted = AUTOMATION_TABS.find(([id]) => id === hubTab(ui.tab))[1];
  const tab = def.tabs[wanted] ? wanted : 'auto-catchup';
  const layout = ctx.dock?.layouts?.automations || activateTab(normalizeDock(def, null), tab);
  const list = automationList(s);
  const held = pendingApprovalsCount(s) + pendingTwinDrafts(s).length;
  const panels = {
    'auto-catchup': () => catchupPanel(s, ui),
    'auto-reports': () => renderReportsTab(s, { selected: ui.report, runs: ui.runs?.items || [], sending: ui.sending }),
    'auto-rules': () => rulesPanel(s, ui),
    'auto-list': () => workflowsPanel(s, list, ui.highlight),
    'auto-studio': () => studioPanel(ui),
    'auto-runs': () => auditPanel(s, list, ui, ctx.state?.ai),
  };
  const armed = autopilotArmed(s);
  const autoRules = commRules(s).filter(r => r.enabled && r.mode === 'auto').length;
  const switchLabel = armed ? `Auto-replies on · ${autoRules === 1 ? '1 rule' : autoRules ? `${autoRules} rules` : 'no rule set to Auto-reply'}` : 'Auto-replies paused';
  const switchTitle = armed
    ? (autoRules ? 'Only rules whose Mode is Auto-reply send on their own. Turn this off to pause them all: every reply then waits as a draft.'
      : 'Nothing sends on its own yet: set a rule’s Mode to Auto-reply in Communication Rules. Until then every reply waits as a draft.')
    : 'Paused for every rule: replies wait as drafts. A rule sends on its own only when its Mode is Auto-reply and this is on.';
  return `<div class="ws-automations">
    <header class="ws-page-heading">
      <div>
        <h1>Automations</h1>
        <p class="ws-description">Your Twin answers routine messages and holds the rest for you.${on ? ' Workflows read only what you tick, report and act on a schedule or when something arrives.' : ''}</p>
      </div>
      <div class="ws-actions ws-auto2-head-actions">
        <span class="ws-auto2-autopilot${armed ? ' ws-auto2-armed' : ''}" title="${e(switchTitle)}">${toggle({ name: 'autopilot', id: 'auto-autopilot', checked: armed, action: 'automation-autopilot', label: switchLabel })}</span>
        ${button('Add chat / channel rule', { action: 'open-new-rule', iconName: 'plus' })}
        ${on ? button('New workflow / report', { action: 'automation-new', variant: 'primary', iconName: 'plus' }) : ''}
      </div>
    </header>
    ${ctx.banners || ''}
    ${renderDock('automations', def, layout, id => `<div class="ws-auto-panel">${panels[id]()}</div>`, { locked: !!ctx.dock?.locked, count: id => (id === 'auto-list' ? list.length : id === 'auto-catchup' ? held : null) })}
    ${inspectorHtml(s, ui)}
  </div>`;
}

// ---------------------------------------------------------------- Approvals & Catch-up

const PERIODS = [['since_last_seen', 'Since you last looked'], ['today', 'Today'], ['24h', 'Last 24 hours'], ['7d', 'Last 7 days']];

function catchupPanel(s, ui) {
  const digest = ui.digest || {};
  const data = digest.data;
  const held = pendingApprovals(s);
  const interrupted = interruptedApprovals(s);
  const drafts = pendingTwinDrafts(s);
  const zone = s.settings?.timeZone;
  const stats = data?.stats || {};
  const waiting = held.length + interrupted.length + drafts.length;
  const kpi = (n, label) => `<div class="ws-auto2-kpi"><strong>${e(n ?? '—')}</strong><span>${e(label)}</span></div>`;
  const kpis = `<div class="ws-auto2-kpis" role="group" aria-label="This period">${kpi(waiting, 'Needs you')}${kpi(stats.autoSent, 'Auto-replied')}${kpi(stats.draftsPrepared, 'Drafts prepared')}${kpi(stats.collisionsPrevented, 'Collisions prevented')}</div>`;
  const draftList = drafts.length
    ? `<div class="ws-auto2-subhead"><span class="ws-field-label">Drafts in your Inbox · not sent</span><span class="ws-muted ws-hint">Your Twin wrote them; you send or change them in the conversation.</span></div>
      <div class="ws-auto2-pending-list">${drafts.map(x => pendingDraftRow(x, zone)).join('')}</div>`
    : '';
  const needs = waiting
    ? `${held.length || interrupted.length ? `<div class="ws-auto2-approvals">${interrupted.map(r => interruptedCard(s, r, ui)).join('')}${held.map(r => approvalCard(s, r, ui)).join('')}</div>` : ''}${draftList}`
    : commRules(s).length
      ? `<div class="ws-card ws-auto2-quiet">${emptyState({ iconName: 'check-circle', title: 'Nothing needs you', text: 'Replies your Twin holds for your approval and drafts it leaves in your Inbox wait here until you send or dismiss them.' })}</div>`
      // With no rule the Twin answers nothing, so "nothing needs you" would never change.
      : `<div class="ws-card ws-auto2-quiet">${emptyState({
        iconName: 'sliders', title: 'Your Twin has no rules yet',
        text: 'It answers nothing until a rule names a chat, a channel or a sender. Set one from the Twin pill on a conversation in the Inbox, or add one here.',
        actions: button('Add chat / channel rule', { action: 'open-new-rule', variant: 'primary', iconName: 'plus' }),
      })}</div>`;
  const tools = `${select(PERIODS, digest.period || '24h', { name: 'auto-digest-period', 'data-action': 'automation-digest-period', 'aria-label': 'Period' })}${button('Refresh', { action: 'automation-digest-refresh', variant: 'ghost', iconName: 'refresh', title: 'Read the period again and summarize it with Claude', disabled: !!digest.refreshing })}`;
  let handled;
  if (digest.error) handled = `<div class="ws-card ws-auto2-quiet"><p class="ws-inline-note ws-error">${icon('alert')}<span>${e(digest.error)}</span></p>${button('Try again', { action: 'automation-digest-refresh', iconName: 'refresh', size: 'sm' })}</div>`;
  else if (!data) handled = `<div class="ws-card ws-auto2-quiet">${loadingBox('Reading what your Twin handled…')}</div>`;
  else {
    const events = data.handledEvents || [];
    // The summary of an empty period only repeats the empty state under it.
    handled = `${data.summary && events.length ? `<p class="ws-auto2-summary">${icon('sparkles')}<span>${e(data.summary)}</span></p>` : ''}
      ${events.length ? `<div class="ws-auto2-history">${historyGroups(s, events).map(g => historyGroup(s, g, zone)).join('')}</div>` : `<div class="ws-card ws-auto2-quiet">${emptyState({ iconName: 'history', title: 'Your Twin handled nothing in this period', text: 'Replies it sends, drafts it prepares and collisions it prevents show here, one line per conversation.' })}</div>`}`;
  }
  return `${kpis}
    <section class="ws-auto2-section">${sectionHead(waiting ? `Needs you (${waiting})` : 'Needs you')}${needs}</section>
    <section class="ws-auto2-section">${sectionHead('History', tools)}${handled}</section>`;
}

/** A Twin draft still waiting in the Inbox: who wrote what, the draft, and the way to it. */
function pendingDraftRow({ draft, source }, zone) {
  const d = source.data || {};
  const where = String(d.title || '').trim() || String(d.from || '').trim() || 'Conversation';
  return `<article class="ws-auto2-pending" data-twin-draft="${e(draft.id)}">
    <span class="ws-auto2-where">${icon(CHANNEL_ICON[d.channel] || 'chat')}<strong>${e(where)}</strong></span>
    <p class="ws-auto2-clamp"><span class="ws-muted">${e(String(d.from || 'They').trim())}:</span> ${e(oneLine(d.text))}</p>
    <p class="ws-auto2-clamp ws-auto2-draft-line"><span class="ws-muted">Draft:</span> ${e(oneLine(draft.data?.text))}</p>
    <time class="ws-muted ws-hint">${e(agoLabel(draft.updatedAt, zone))}</time>
    ${button('Open draft', { action: 'open-message', variant: 'ghost', size: 'sm', iconName: 'reply', title: 'Open the conversation in the Inbox with the draft in its reply box', attrs: { 'data-id': source.id } })}
  </article>`;
}

const oneLine = text => String(text || '').replace(/\s+/g, ' ').trim();

/** Unique To and Cc addresses of the mail an approval answers, yours included. */
function mailRecipients(s, d) {
  const ids = [d.dispatchTarget?.providerId, d.sourceId, d.triggerMessageId].filter(Boolean);
  const source = s.records.find(r => r.kind === 'message' && (ids.includes(r.id) || ids.includes(r.data?.providerId)));
  return source ? mailRecipientCount(source.data) : 0;
}

/** The lines a held approval would send (`messages`, else the draft). */
export const approvalLines = d => ((d?.messages?.length ? d.messages : d?.draftMessages) || []).map(String);
/** Whether an approval answers Outlook mail. */
export const approvalIsMail = d => d?.dispatchTarget?.kind === 'mail' || d?.dispatchTarget?.kind === 'mail_outcome' || d?.channel === 'mail' || d?.targetKind === 'mail';

/** The tags native writes in a reply's HTML (`mention::reply_html`): paragraphs, line breaks and the mention's mailto link. */
const REPLY_TAG = /(<\/?p>|<br>|<\/a>|<a href="mailto:[^"<>]*" id="[A-Za-z0-9]*">)/;
/** A held reply's HTML for its preview: those tags as they are, any other markup shown as text. */
export const replyPreview = html => String(html ?? '').split(REPLY_TAG)
  .map((part, i) => (i % 2 ? part : part.replace(/</g, '&lt;').replace(/>/g, '&gt;'))).join('');

const APPROVAL_SEND_CAP = { mail: 'mail_send', mail_outcome: 'mail_send', channel: 'channel_send', chat: 'chat_send', dm: 'chat_send', group: 'chat_send' };

function approvalCard(s, rec, ui) {
  const d = rec.data || {};
  const id = rec.id;
  const zone = s.settings?.timeZone;
  const lines = approvalLines(d);
  const mail = approvalIsMail(d);
  const outcome = approvalOutcome(d);
  // A workflow outcome is always reply-all, with no "draft instead" escape hatch (spec AC9).
  const several = mail && !outcome && mailRecipients(s, d) >= 2;
  const replyAll = ui.replyAll?.[id] ?? (d.dispatchTarget?.replyAll ?? d.replyAll) === true;
  const flags = (d.riskFlags || []).map(f => badge(String(f).replace(/_/g, ' '), 'warning', 'alert')).join('');
  const confidence = Number.isFinite(d.confidence) ? badge(`Confidence ${Math.round(d.confidence * 100)}%`, 'info') : '';
  const storedErr = d.lastError?.message ? {
    message: d.lastError.message,
    ...(d.lastError.force ? { force: true } : {}),
    ...(d.lastError.code === 'permission_required' ? { consent: APPROVAL_SEND_CAP[d.dispatchTarget?.kind || d.targetKind || d.channel] || 'chat_send' } : {}),
  } : null;
  const cardErr = ui.errors?.[`approval:${id}`] || storedErr;
  const outcomeBlock = outcome ? `
    <div class="ws-auto2-outcome"><span class="ws-field-label">Outcome</span>
      <p><strong>${e(outcome.name || outcome.id || 'Outcome')}</strong></p>
      ${outcome.reason ? `<p class="ws-muted">${e(outcome.reason)}</p>` : ''}
    </div>
    <div class="ws-auto2-recipients"><span class="ws-field-label">To</span><p>${e(outcome.recipients.join(', '))}</p></div>` : '';
  const previewBlock = outcome && outcome.replyHtml
    ? `<div class="ws-auto2-preview"><span class="ws-field-label">Preview</span><div class="ws-auto2-preview-body">${replyPreview(outcome.replyHtml)}</div></div>` : '';
  const html = `<article class="ws-card ws-auto2-approval" data-approval="${e(id)}">
    <header class="ws-auto2-approval-head">
      <span class="ws-auto2-where">${icon(CHANNEL_ICON[d.channel] || 'chat')}<strong>${e(d.targetLabel || d.triggerSender || 'Conversation')}</strong></span>
      ${d.status === 'dispatching' ? badge('Sending…', 'info') : badge('Held for you', 'warning', 'clock')}
      <time class="ws-muted ws-hint">${e(agoLabel(d.createdAt || rec.updatedAt, zone))}</time>
    </header>
    ${outcomeBlock}
    ${(d.checks || []).length ? checksBlock(d.checks) : ''}
    <div class="ws-auto2-asked"><span class="ws-field-label">They wrote</span><p>${d.triggerSender ? `<strong>${e(d.triggerSender)}:</strong> ` : ''}${e(d.triggerText || '')}</p></div>
    <p class="ws-auto2-why">${icon('info')}<span>${e(d.holdReason || d.why || 'Held for your review.')}</span></p>
    ${flags || confidence ? `<div class="ws-auto2-chips">${flags}${confidence}${d.playbookUsed ? badge(d.playbookUsed, 'neutral', 'skill') : ''}</div>` : ''}
    <div class="ws-auto2-draft"><span class="ws-field-label">Your Twin’s draft${lines.length > 1 ? ` · ${lines.length} messages` : ''}</span>
      ${lines.map((line, i) => textArea(ui.text?.[`approval:${id}:${i}`] ?? line, { name: 'approval-line', 'data-keep': `approval:${id}:${i}`, rows: mail ? 6 : 2, 'aria-label': lines.length > 1 ? `Reply message ${i + 1}` : 'Reply' })).join('')}
    </div>
    ${previewBlock}
    ${several ? `<div class="ws-auto2-send-to">${field('Send to', select([['sender', 'Reply to sender'], ['all', 'Reply all']], replyAll ? 'all' : 'sender', { name: `approval-reply-all-${id}`, 'data-action': 'automation-reply-all', 'data-id': id }))}</div>` : ''}
    ${errorNote(cardErr, { force: ['approve-send', id], inspect: id })}
    <footer class="ws-auto2-approval-foot">
      ${button('Approve & send', { action: 'approve-send', variant: 'primary', iconName: 'check', attrs: { 'data-id': id } })}
      ${outcome || !d.ruleId ? '' : String(d.ruleId).startsWith('workflow:')
    ? button('Stop auto-sending', { action: 'downgrade-rule', variant: 'ghost', iconName: 'edit', title: 'Keep this reply as a draft in your Inbox; the automation then holds its posts for your approval and drafts its replies', attrs: { 'data-id': id } })
    : button('Switch rule to draft-only', { action: 'downgrade-rule', variant: 'ghost', iconName: 'edit', title: 'Keep this reply as a draft in your Inbox, and make its rule draft instead of send', attrs: { 'data-id': id } })}
      ${button('Dismiss', { action: 'dismiss-approval', variant: 'ghost', attrs: { 'data-id': id } })}
      <span class="ws-spacer"></span>
      ${button('Inspect thread', { action: 'inspect-event', variant: 'ghost', iconName: 'eye', attrs: { 'data-id': id } })}
    </footer>
  </article>`;
  return (d.status === 'dispatching' || ui.sending?.[`approval:${id}`]) ? sendingOff(html, ['approve-send', 'downgrade-rule', 'dismiss-approval']) : html;
}

/** An approved reply whose sending stopped part-way: what went out and a note to check the
 *  thread; Dismiss and Inspect only (no resend). */
function interruptedCard(s, rec, ui) {
  const d = rec.data || {};
  const id = rec.id;
  const zone = s.settings?.timeZone;
  const sent = (d.sentMessages || []).map(String).filter(Boolean);
  const html = `<article class="ws-card ws-auto2-approval" data-approval="${e(id)}" data-interrupted="true">
    <header class="ws-auto2-approval-head">
      <span class="ws-auto2-where">${icon(CHANNEL_ICON[d.channel] || 'chat')}<strong>${e(d.targetLabel || d.triggerSender || 'Conversation')}</strong></span>
      ${badge('Sending stopped', 'error', 'alert')}
      <time class="ws-muted ws-hint">${e(agoLabel(d.dispatchedAt || d.createdAt || rec.updatedAt, zone))}</time>
    </header>
    <div class="ws-auto2-asked"><span class="ws-field-label">They wrote</span><p>${d.triggerSender ? `<strong>${e(d.triggerSender)}:</strong> ` : ''}${e(d.triggerText || '')}</p></div>
    <p class="ws-auto2-why">${icon('alert')}<span>${e(interruptedNote(d))}</span></p>
    ${sent.length ? `<div class="ws-auto2-replied"><span class="ws-field-label">Went out</span>${sent.map(l => `<p class="ws-auto2-line">${e(l)}</p>`).join('')}</div>` : ''}
    ${errorNote(ui.errors?.[`approval:${id}`], { inspect: id })}
    <footer class="ws-auto2-approval-foot">
      ${button('Dismiss', { action: 'dismiss-approval', variant: 'ghost', attrs: { 'data-id': id } })}
      <span class="ws-spacer"></span>
      ${button('Inspect thread', { action: 'inspect-event', variant: 'ghost', iconName: 'eye', attrs: { 'data-id': id } })}
    </footer>
  </article>`;
  return ui.sending?.[`approval:${id}`] ? sendingOff(html, ['dismiss-approval']) : html;
}

const DRAFTED = new Set(['draft_saved', 'downgraded_to_draft']);
const SENT = new Set(['auto_sent', 'auto_sent_halted', 'approved_sent', 'manual_followup']);
const PREVENTED = new Set(['aborted_user_replied', 'requeued_new_context']);
/** The Twin read it and found nothing to answer (thanks, an FYI, a report). */
const QUIET = new Set(['skipped']);

/** The period's handled events by conversation (its `twin_activity` `conversationId`, else its
 *  name), the newest conversation first, each with its events newest first. */
export function historyGroups(s, events) {
  const acts = new Map(records(s, 'twin_activity').map(r => [r.id, r.data || {}]));
  const groups = new Map();
  for (const ev of events) {
    const act = acts.get(ev.id) || {};
    const key = act.conversationId || `${ev.channel}:${ev.target}`;
    if (!groups.has(key)) groups.set(key, { key, target: ev.target, channel: ev.channel, events: [] });
    groups.get(key).events.push({ ...ev, act });
  }
  for (const g of groups.values()) g.events.sort((a, b) => (b.at || 0) - (a.at || 0));
  return [...groups.values()].sort((a, b) => (b.events[0].at || 0) - (a.events[0].at || 0));
}

const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** "3 drafts · 1 sent · 1 collision prevented". */
function groupCounts(events) {
  const count = set => events.filter(ev => set.has(ev.outcome)).length;
  const parts = [[count(SENT), 'sent', 'sent'], [count(DRAFTED), 'draft'], [count(PREVENTED), 'collision prevented', 'collisions prevented'], [count(QUIET), 'no reply needed', 'no reply needed']]
    .filter(([n]) => n > 0).map(([n, one, many]) => plural(n, one, many));
  const rest = events.length - count(SENT) - count(DRAFTED) - count(PREVENTED) - count(QUIET);
  if (rest > 0) parts.push(plural(rest, 'other event'));
  return parts.join(' · ');
}

/** One conversation of the history: a line that folds open to its events. */
function historyGroup(s, g, zone) {
  const latest = g.events[0];
  const [label, tone] = outcomeOf(latest.outcome, latest.outcomeBadge);
  return `<details class="ws-auto2-group" data-menu="twin-history:${e(g.key)}">
    <summary>
      ${icon(CHANNEL_ICON[g.channel] || 'chat')}<strong>${e(g.target || 'Conversation')}</strong>
      <span class="ws-muted ws-hint">${e(groupCounts(g.events))}</span>
      <span class="ws-spacer"></span>${badge(latest.outcomeBadge || label, tone)}<time class="ws-muted ws-hint">${e(agoLabel(latest.at, zone))}</time>${icon('chevron-down')}
    </summary>
    <ol class="ws-auto2-events">${g.events.map((ev, i) => catchupRow(ev, zone, s, i === 0)).join('')}</ol>
  </details>`;
}

/** One handled event, on two short lines: what they wrote, then what went out, the draft the Twin
 *  left in your Inbox (the digest's `draftMessages`, else its `twin_activity` record), or why it
 *  did nothing. A conversation keeps one draft, so only its newest event opens it. */
function catchupRow(ev, zone, s, newest = true) {
  const [label, tone] = outcomeOf(ev.outcome, ev.outcomeBadge);
  const sent = SENT.has(ev.outcome) ? (ev.messages || []).map(String).filter(Boolean) : [];
  const act = ev.act || records(s, 'twin_activity').find(r => r.id === ev.id)?.data || {};
  const draftLines = (ev.draftMessages?.length ? ev.draftMessages : act.draftMessages) || [];
  const drafted = !sent.length && DRAFTED.has(ev.outcome) ? draftLines.map(String).filter(x => x.trim()) : [];
  const source = act.triggerMessageId || act.sourceId;
  const openable = newest && drafted.length && source && s?.records.some(r => r.kind === 'message' && r.id === source);
  const [lead, text] = sent.length ? ['Replied', sent.join(' / ')] : drafted.length ? ['Draft, not sent', drafted.join(' / ')]
    : QUIET.has(ev.outcome) ? ['No reply needed', ev.why || 'Nothing in it asks you anything.'] : ['Did nothing', ev.why || label];
  return `<li class="ws-auto2-event">
    <time class="ws-muted ws-hint">${e(formatDateTime(ev.at, zone))}</time>
    <div class="ws-auto2-event-text">
      <p class="ws-auto2-clamp"><span class="ws-muted">${e(ev.triggerSender || 'They')}:</span> ${e(oneLine(ev.triggerText))}</p>
      <p class="ws-auto2-clamp"><span class="ws-muted">${e(lead)}:</span> ${e(oneLine(text))}</p>
    </div>
    <span class="ws-auto2-event-actions">${badge(ev.outcomeBadge || label, tone)}${openable ? button('Open draft', { action: 'open-message', variant: 'ghost', size: 'sm', iconName: 'reply', title: 'Open the conversation in the Inbox with the draft in its reply box', attrs: { 'data-id': source } }) : ''}${button('Inspect', { action: 'inspect-event', variant: 'ghost', size: 'sm', iconName: 'eye', title: 'The thread, why and the exact reply', attrs: { 'data-id': ev.id } })}</span>
  </li>`;
}

// ---------------------------------------------------------------- Communication Rules

const KIND_LABEL = { dm: '1:1 chat', group: 'Group chat', channel: 'Team channel', mail: 'Outlook mail', fallback_dm: 'Every other 1:1 chat' };
const RULE_FILTERS = [['all', 'All'], ['dm', 'DMs'], ['group', 'Groups'], ['channel', 'Channels'], ['mail', 'Outlook']];
const RULE_MODES = [['auto', 'Auto-reply'], ['draft', 'Auto-draft'], ['digest', 'Digest only'], ['off', 'Off']];
const RELEVANCE = [['direct', 'Every message'], ['mention_only', 'When @mentioned'], ['mention_or_name', '@mention or my name'], ['smart_topic', 'My topics']];
const SHAPES = [['playbook_default', 'Playbook default'], ['single', 'One message'], ['burst', 'Short burst']];
const TARGET_KINDS = ['dm', 'group', 'channel', 'mail', 'fallback_dm'];
const RULE_KEYS = ['id', 'enabled', 'targetKind', 'targetRef', 'label', 'relevance', 'topics', 'playbook', 'mode', 'settleSecs', 'deliveryShape', 'confidenceThreshold'];

/** What `comm_rule_save` gets for a rule (a `commRules` entry): its own fields, nothing the
 *  window added; the confidence without its float noise. */
export function ruleToSave(rule) {
  const out = {};
  for (const key of RULE_KEYS) if (rule?.[key] !== undefined) out[key] = rule[key];
  if (Number.isFinite(out.confidenceThreshold)) out.confidenceThreshold = Math.round(out.confidenceThreshold * 100) / 100;
  return out;
}

/** The newest Twin event a rule produced. */
const latestActivity = (s, ruleId) => records(s, 'twin_activity').filter(r => r.data?.ruleId === ruleId).sort((a, b) => eventAt(b) - eventAt(a))[0] || null;
/**
 * The playbook picker: `auto`, the pack playbooks, then one group per plugin (its picks stored as
 * `<plugin>:<slug>`). A stored pick the listing no longer holds stays, selected and labelled unavailable.
 */
const playbookSelect = (pack, groups, current, attrs = {}) => {
  const value = current || 'auto';
  const own = pack?.playbooks || [];
  const known = new Set(['auto', ...own.map(p => p.slug), ...(groups || []).flatMap(g => (g.entries || []).map(x => `${g.plugin}:${x.slug}`))]);
  const opt = (v, label) => `<option value="${e(v)}" ${v === value ? 'selected' : ''}>${e(label)}</option>`;
  // Only a loaded listing can say a pick is gone.
  const loaded = value.includes(':') ? !!groups : !!pack;
  const missing = !known.has(value) ? opt(value, loaded ? `${value} (unavailable)` : value) : '';
  const plugins = (groups || []).filter(g => g.entries?.length).map(g => `<optgroup label="${e(g.plugin)}">${g.entries.map(x => opt(`${g.plugin}:${x.slug}`, x.name || x.slug)).join('')}</optgroup>`).join('');
  return `<span class="ws-select-wrap"><select ${attrsOf({ class: 'ws-select', ...attrs })}>${opt('auto', 'Auto (best match)')}${own.map(p => opt(p.slug, p.name || p.slug)).join('')}${plugins}${missing}</select>${icon('chevron-down', 'ws-select-caret')}</span>`;
};

function rulesPanel(s, ui) {
  const all = commRules(s);
  const filter = ui.ruleFilter || 'all';
  const shown = all.filter(r => filter === 'all' || r.targetKind === filter || (filter === 'dm' && r.targetKind === 'fallback_dm'));
  const armed = autopilotArmed(s);
  if (!all.length) {
    return card({ className: 'ws-auto2-quiet', body: emptyState({
      iconName: 'sliders', title: 'No communication rules yet',
      text: 'A rule tells your Twin how to treat a chat, a channel or a sender: reply on its own, prepare drafts or stay out.',
      actions: button('Add chat / channel rule', { action: 'open-new-rule', variant: 'primary', iconName: 'plus' }),
    }) });
  }
  const zone = s.settings?.timeZone;
  const pack = ui.pack?.data;
  const groups = ui.playbooks?.data;
  return `<div class="ws-auto-toolbar">${segmented(RULE_FILTERS.map(([v, label]) => [v, label]), filter, 'automation-rule-filter', 'value', 'Show rules for')}<span class="ws-spacer"></span>${armed ? '' : `<span class="ws-muted ws-hint">${icon('info')} Auto-replies are paused: every rule drafts.</span>`}</div>
    ${shown.length ? `<div class="ws-auto2-rules">${shown.map(r => ruleRow(s, r, { ui, zone, pack, groups, armed })).join('')}</div>` : `<div class="ws-card ws-auto2-quiet">${emptyState({ iconName: 'sliders', title: 'No rules of this kind', text: 'Add one with Add chat / channel rule.' })}</div>`}`;
}

function ruleRow(s, r, { ui, zone, pack, groups, armed }) {
  const act = latestActivity(s, r.id);
  const name = r.label || r.targetRef || KIND_LABEL[r.targetKind];
  const attrs = (field, label) => ({ 'data-id': r.id, 'data-field': field, 'aria-label': `${name}: ${label}` });
  const change = (fieldName, label) => ({ 'data-change': 'rule-field', ...attrs(fieldName, label) });
  const latest = act
    ? button(`${outcomeOf(act.data?.outcome)[0]} · ${agoLabel(eventAt(act), zone)}`, { action: 'inspect-event', variant: 'ghost', size: 'sm', iconName: 'eye', title: 'The latest thread and the exact reply', attrs: { 'data-id': act.id } })
    : '<span class="ws-muted ws-hint">No activity yet</span>';
  const classes = ['ws-auto2-rule', r.id === ui.rule ? 'ws-auto2-highlight' : '', r.enabled ? '' : 'ws-off'].filter(Boolean).join(' ');
  return `<article class="${classes}" data-rule-row="${e(r.id)}">
    <header class="ws-auto2-rule-head">
      ${toggle({ action: 'automation-rule-toggle', checked: r.enabled, attrs: { 'data-id': r.id, 'aria-label': `${name}: ${r.enabled ? 'on' : 'off'}` } })}
      <div class="ws-auto2-rule-name"><strong>${e(name)}</strong>${r.enabled && r.mode === 'auto' ? badge(armed ? 'Sends on its own' : 'Auto-reply paused', armed ? 'success' : 'warning', armed ? 'reply' : 'clock') : ''}<span class="ws-muted ws-hint">${icon(r.targetKind === 'mail' ? 'mail' : r.targetKind === 'channel' ? 'users' : 'chat')}${e(KIND_LABEL[r.targetKind] || r.targetKind)}${r.targetKind === 'mail' && r.targetRef !== name ? ` · ${e(r.targetRef)}` : ''}</span></div>
      <div class="ws-auto2-rule-latest">${latest}</div>
      <details class="ws-menu ws-menu-right" data-menu="rule-${e(r.id)}"><summary class="ws-btn ws-btn-ghost ws-btn-icon" aria-label="More for ${e(name)}" title="More">${icon('dots')}</summary><div class="ws-menu-panel">
        <button type="button" class="ws-menu-item ws-menu-danger" data-action="automation-rule-delete" data-id="${e(r.id)}">${icon('trash')}<span>Delete rule</span></button>
      </div></details>
    </header>
    <div class="ws-auto2-rule-fields">
      ${field('Mode', select(RULE_MODES, r.mode, { 'data-action': 'rule-field', ...attrs('mode', 'mode') }))}
      ${field('Reply when', select(RELEVANCE, r.relevance || 'direct', { 'data-action': 'rule-field', ...attrs('relevance', 'reply when') }))}
      ${field('Playbook', playbookSelect(pack, groups, r.playbook, { 'data-action': 'rule-field', ...attrs('playbook', 'playbook') }))}
      ${field('Delivery', select(SHAPES, r.deliveryShape || 'playbook_default', { 'data-action': 'rule-field', ...attrs('deliveryShape', 'delivery') }))}
      ${field('Settle (s)', textInput({ type: 'number', min: 15, max: 300, step: 5, value: r.settleSecs ?? 60, ...change('settleSecs', 'settle seconds') }))}
      ${field('Confidence', textInput({ type: 'number', min: 0.5, max: 1, step: 0.01, value: Number.isFinite(r.confidenceThreshold) ? (Math.round(r.confidenceThreshold * 100) / 100).toFixed(2) : '0.85', ...change('confidenceThreshold', 'confidence threshold') }))}
      ${r.relevance === 'smart_topic' ? field('Topics', textInput({ value: (r.topics || []).join(', '), placeholder: 'release, cutover', autocomplete: 'off', ...change('topics', 'topics') })) : ''}
    </div>
    ${errorNote(ui.errors?.[`rule:${r.id}`])}
  </article>`;
}

/** When a new rule replies unless told otherwise: in groups and channels only when you are named. */
const defaultRelevance = kind => (kind === 'group' || kind === 'channel' ? 'mention_or_name' : 'direct');

/**
 * Teams chats Connect knows (the `chats` catalog), newest activity first: `{id, label, type}`. A
 * chat is named by its topic, else the other members, else whoever wrote in it; one nobody can
 * name (a person who left, a chat with only you) is left out rather than shown as its raw id.
 */
export function namedChats(s) {
  const c = s?.connection || {};
  const chats = records(s, 'catalog').find(r => r.id === 'chats')?.data?.values || [];
  const writers = new Map();
  for (const m of records(s, 'message')) {
    const d = m.data || {};
    const from = String(d.from || '').trim();
    if (d.channel === 'chat' && d.chatId && from && !d.isMine && from !== c.displayName && !writers.has(d.chatId)) writers.set(d.chatId, from);
  }
  return chats.map(x => {
    const others = (x.members || []).filter(m => m.userId !== c.userId && m.displayName !== c.displayName).map(m => m.displayName).filter(Boolean);
    const label = String(x.topic || '').trim() || others.join(', ') || writers.get(x.id) || '';
    return label && x.id ? { id: String(x.id), label, type: x.chatType } : null;
  }).filter(Boolean);
}

/** The rule dialog's chats of a rule kind: `[chat:<id>, label]`. */
function chatChoices(s, kind) {
  const types = kind === 'dm' ? ['oneOnOne'] : ['group', 'meeting'];
  return namedChats(s).filter(x => types.includes(x.type)).map(x => [`chat:${x.id}`, x.label]);
}

/** A playbook's `delivery` in words: "One message", "Short burst"; an unknown value as it is. */
const deliveryName = value => ({ single: 'One message', burst: 'Short burst' })[value] || String(value || '').trim();
/** A playbook's `language` in words: the sender's language, else the language a code names ("ru" → "Russian"). */
function languageName(value) {
  const code = String(value || '').trim();
  if (!code || code === 'match_sender') return code ? 'Replies in the sender’s language' : '';
  try {
    return new Intl.DisplayNames(['en'], { type: 'language' }).of(code) || code;
  } catch {
    return code;
  }
}

/** The rule that already names this target, if any (the same kind and the same chat, channel or sender). */
export function ruleForTarget(s, targetKind, targetRef) {
  const ref = String(targetRef || '').trim().toLowerCase();
  return commRules(s).find(r => r.targetKind === targetKind && String(r.targetRef || '').trim().toLowerCase() === ref) || null;
}

/**
 * The new rule dialog's body for `draft` (`targetKind`, `targetRef`, `label`, `mode`, `relevance`,
 * `playbook`, `topics`; `channelError` and `channelsLoading` while the channel list loads).
 * `ctx.s` is the snapshot (chats and channels), `ctx.pack` the skill pack (playbooks), `ctx.playbooks` the plugin playbook groups.
 */
export function ruleForm(draft = {}, { s, pack, playbooks } = {}) {
  const kind = TARGET_KINDS.includes(draft.targetKind) ? draft.targetKind : 'dm';
  const kinds = [['dm', '1:1 chat'], ['group', 'Group chat'], ['channel', 'Team channel'], ['mail', 'Outlook sender or domain'], ['fallback_dm', 'Every other 1:1 chat']];
  let target;
  if (kind === 'dm' || kind === 'group') {
    // A chat that already has a rule is changed in the rules list, not given a second rule.
    const all = chatChoices(s, kind);
    const chats = all.filter(([v]) => !ruleForTarget(s, kind, v));
    const ruled = all.length - chats.length;
    const hint = ruled ? `${ruled} chat${ruled === 1 ? ' has' : 's have'} a rule already: change ${ruled === 1 ? 'it' : 'them'} in the rules list.` : '';
    target = chats.length
      ? field('Chat', select([['', 'Choose a chat…'], ...chats], draft.targetRef || '', { name: 'rule-target-chat', id: 'rule-target' }), hint)
      : `<p class="ws-inline-note">${icon('info')}<span>${all.length ? `Every ${kind === 'dm' ? '1:1' : 'group'} chat Connect knows has a rule already. Change one in the rules list.` : `No ${kind === 'dm' ? '1:1' : 'group'} chats yet. They appear once Teams has synced.`}</span></p>`;
  } else if (kind === 'channel') {
    const listed = channelChoices(s);
    const channels = listed.filter(([v]) => !ruleForTarget(s, 'channel', v));
    target = channels.length
      ? field('Channel', select([['', 'Choose a channel…'], ...channels], draft.targetRef || '', { name: 'rule-target-channel', id: 'rule-target' }))
      : listed.length ? `<p class="ws-inline-note">${icon('info')}<span>Every channel Connect listed has a rule already. Change one in the rules list.</span></p>`
      : `<div class="ws-auto2-channel-load"><p class="ws-muted ws-hint">Connect needs your list of Teams channels first.</p>${button(draft.channelsLoading ? 'Loading channels…' : 'Load my channels', { action: 'automation-load-channels', iconName: 'refresh', size: 'sm', disabled: !!draft.channelsLoading })}</div>`;
    target = refusedNotice(channelsRefused(s)) + target + errorNote(draft.channelError);
  } else if (kind === 'mail') {
    target = field('Sender or domain', textInput({ name: 'rule-target-mail', id: 'rule-target', value: draft.targetRef || '', placeholder: 'name@example.com or @example.com', autocomplete: 'off' }), 'An address, or a domain such as @example.com for everyone there.');
  } else target = '<p class="ws-muted ws-hint">Applies to every 1:1 chat that no other rule names.</p>';
  const relevance = draft.relevance || defaultRelevance(kind);
  return `<div class="ws-auto2-rule-form">
    ${field('Applies to', select(kinds, kind, { name: 'rule-kind', id: 'rule-kind', 'data-action': 'automation-rule-form' }))}
    <div class="ws-auto2-rule-target">${target}</div>
    ${field('Name (optional)', textInput({ name: 'rule-label', value: draft.label || '', maxlength: 200, placeholder: 'Shown in the rules list', autocomplete: 'off' }))}
    <div class="ws-form-row">
      ${field('Mode', select(RULE_MODES, draft.mode || 'draft', { name: 'rule-mode' }), 'Auto-reply sends confident answers as you, on its own (you confirm first); Auto-draft only prepares drafts; the rest waits for you.')}
      ${field('Reply when', select(RELEVANCE, relevance, { name: 'rule-relevance', 'data-action': 'automation-rule-form' }))}
    </div>
    ${relevance === 'smart_topic' ? field('My topics', textInput({ name: 'rule-topics', value: (draft.topics || []).join(', '), placeholder: 'release, cutover, budget', autocomplete: 'off' }), 'Separated by commas. Claude checks a question against them before it answers.') : ''}
    ${field('Playbook', playbookSelect(pack, playbooks, draft.playbook, { name: 'rule-playbook' }))}
  </div>`;
}

/** The new rule dialog's form (a FormData) as `comm_rule_save` takes it. */
export function ruleDraft(form, { s } = {}) {
  const str = name => String(form.get(name) ?? '').trim();
  const targetKind = TARGET_KINDS.includes(str('rule-kind')) ? str('rule-kind') : 'dm';
  let targetRef = '*';
  let named = KIND_LABEL.fallback_dm;
  if (targetKind === 'dm' || targetKind === 'group') {
    targetRef = str('rule-target-chat');
    named = chatChoices(s, targetKind).find(([v]) => v === targetRef)?.[1];
  } else if (targetKind === 'channel') {
    targetRef = str('rule-target-channel');
    named = channelChoices(s).find(([v]) => v === targetRef)?.[1];
  } else if (targetKind === 'mail') {
    targetRef = str('rule-target-mail');
    named = targetRef;
  }
  const relevance = RELEVANCE.some(([v]) => v === str('rule-relevance')) ? str('rule-relevance') : 'direct';
  return {
    targetKind, targetRef, label: str('rule-label') || named || '',
    mode: RULE_MODES.some(([v]) => v === str('rule-mode')) ? str('rule-mode') : 'draft',
    relevance, playbook: str('rule-playbook') || 'auto',
    topics: relevance === 'smart_topic' ? splitList(form.get('rule-topics')) : [], enabled: true,
  };
}

/** A conversation's name for a new rule: as the chats or channels catalog has it, else the message's. */
function conversationLabel(s, message, target) {
  const d = message.data || {};
  const ref = target.targetRef.toLowerCase();
  const listed = target.targetKind === 'channel' ? channelChoices(s) : target.targetKind === 'mail' ? [] : chatChoices(s, target.targetKind);
  const named = listed.find(([v]) => String(v).toLowerCase() === ref)?.[1];
  const own = target.targetKind === 'mail' ? d.from : (d.title && d.title !== 'Teams chat' ? d.title : d.from);
  return String(named || own || target.targetRef).trim().slice(0, 200);
}

/**
 * What `comm_rule_save` gets when the Inbox pill sets `mode` (`PILL_MODES`) for the conversation of
 * `message`: the rule that names exactly this chat, channel or sender, whole, with that mode and on;
 * else a new rule for just this conversation, its playbook, confidence and "Reply when" taken from
 * the rule that applies now, else the Rules tab's defaults. Null when no rule can name it.
 */
export function conversationRuleSave(s, message, mode) {
  const target = conversationTarget(message);
  if (!target || !PILL_MODES.some(([v]) => v === mode)) return null;
  const rules = commRules(s);
  const like = matchRule(rules, message);
  const own = like && sameTarget(like, target) ? like : rules.find(r => sameTarget(r, target));
  if (own) return { ...ruleToSave(own), mode, enabled: true };
  const relevance = like?.relevance || defaultRelevance(target.targetKind);
  return {
    ...target, label: conversationLabel(s, message, target), mode, enabled: true, relevance,
    topics: relevance === 'smart_topic' ? like?.topics || [] : [], playbook: like?.playbook || 'auto',
    ...(Number.isFinite(like?.confidenceThreshold) ? { confidenceThreshold: ruleToSave(like).confidenceThreshold } : {}),
  };
}

// ---------------------------------------------------------------- Workflows

function workflowsPanel(s, list, highlight) {
  const body = list.length
    ? `<div class="ws-card ws-auto-list" role="list">${list.map(a => automationRow(s, a, a.id === highlight)).join('')}</div>`
    : card({ className: 'ws-auto-empty', body: emptyState({ iconName: 'automations', title: 'No workflows yet', text: 'Start from a template below, or build your own with New workflow / report. Each run reads only what you tick.' }) });
  return `<section class="ws-auto2-section">${sectionHead('Your workflows')}${body}</section>
    <section class="ws-auto2-section">${sectionHead('Start from a template')}<div class="ws-auto2-template-grid">${WORKFLOW_TEMPLATES.map(templateCard).join('')}</div></section>`;
}

function templateCard(t) {
  const a = t.automation;
  return `<article class="ws-card ws-auto2-template">
    <header class="ws-auto2-template-head"><span class="ws-card-icon">${icon(t.iconName)}</span><h3>${e(t.name)}</h3></header>
    <p class="ws-auto-trigger">${icon(triggerIcon(a))}<span>${e(t.id === 'custom' ? 'Any trigger you choose' : triggerSummary(a))}</span></p>
    <p class="ws-muted ws-hint">${e(t.description)}</p>
    <div class="ws-actions">${button('Use template', { action: 'automation-template', size: 'sm', attrs: { 'data-id': t.id } })}</div>
  </article>`;
}

function automationRow(s, rec, highlight = false) {
  const a = { ...rec.data, id: rec.id };
  const zone = s.settings.timeZone;
  const job = activeRun(s, a.id);
  const run = latestRun(s, a.id);
  const report = reportRuns(s).find(r => r.data.automationId === a.id);
  const delivers = DELIVER_LABELS.filter(([key]) => a.deliver?.[key] && (key !== 'draftReply' || MESSAGE_EVENTS.has(a.trigger?.event)));
  let last = '<span class="ws-muted">Not run yet</span>';
  if (job) {
    last = `${badge(job.state === 'running' ? 'Running' : 'Queued', 'info')}<span class="ws-muted">${job.state === 'running' ? 'Claude is working…' : 'Starts shortly'}</span>`;
  } else if (run) {
    const cost = costLabel(run.data.costUsd, run.data.profile);
    const why = run.data.error?.message || run.data.reason || '';
    last = `<button type="button" class="ws-auto-last-run" data-action="automation-runs-of" data-id="${e(a.id)}" title="${e(why || 'Open in the Audit Log')}">${statusBadge(run)}<span>${e(agoLabel(run.data.startedAt, zone))}</span>${cost ? `<span class="ws-muted" title="${e(costTitle(run.data.profile))}">${e(cost)}</span>` : ''}</button>`;
  }
  const links = report || run ? `<span class="ws-auto2-row-links">${report ? button('Read report', { action: 'open-report', variant: 'ghost', size: 'sm', iconName: 'book', attrs: { 'data-id': report.id } }) : ''}${run ? button('Inspect output', { action: 'inspect-event', variant: 'ghost', size: 'sm', iconName: 'eye', attrs: { 'data-id': run.id } }) : ''}</span>` : '';
  const menuItem = (action, iconName, label, extra = '') => `<button type="button" class="ws-menu-item${extra}" data-action="${action}" data-id="${e(a.id)}">${icon(iconName)}<span>${label}</span></button>`;
  const next = a.enabled ? nextRunLabel(a, zone) : '';
  return `<div class="ws-auto-row${a.enabled ? '' : ' ws-off'}${highlight ? ' ws-auto-highlight' : ''}" role="listitem" data-automation="${e(a.id)}">
    ${toggle({ action: 'automation-toggle', checked: !!a.enabled, attrs: { 'data-id': a.id, 'aria-label': `${a.name}: ${a.enabled ? 'on' : 'off'}` } })}
    <div class="ws-auto-main">
      <button type="button" class="ws-link-title ws-auto-name" data-action="automation-edit" data-id="${e(a.id)}">${e(a.name || 'Untitled workflow')}</button>
      <span class="ws-auto-meta"><span class="ws-auto-trigger">${icon(triggerIcon(a))}<span>${e(triggerSummary(a))}</span></span>${delivers.length ? `<span class="ws-auto-deliver">${icon('arrow')}<span>${e(delivers.map(([, label]) => label).join(' · '))}</span></span>` : ''}${next ? `<span class="ws-auto-next">Next: ${e(next)}</span>` : ''}${matchesNoChannel(a, channelCatalog(s)) ? `<span class="ws-auto-nomatch">${icon('alert')}<span>Matches no channel</span></span>` : ''}</span>
      ${links}
    </div>
    <div class="ws-auto-last" aria-label="Last run">${last}</div>
    <div class="ws-auto-actions">
      ${tracksOnly(a) ? '' : button('Run now', { action: 'automation-run', iconName: 'play', disabled: !!job || needsMail(a), title: job ? 'This workflow is running' : needsMail(a) ? NEEDS_MAIL : 'Run it once now', attrs: { 'data-id': a.id } })}
      <details class="ws-menu ws-menu-right" data-menu="automation-${e(a.id)}"><summary class="ws-btn ws-btn-ghost ws-btn-icon" aria-label="More for ${e(a.name)}" title="More">${icon('dots')}</summary><div class="ws-menu-panel">
        ${menuItem('automation-edit', 'edit', 'Edit')}
        ${menuItem('automation-duplicate', 'copy', 'Duplicate')}
        ${menuItem('automation-runs-of', 'list', 'Audit Log')}
        <hr>
        ${menuItem('automation-delete', 'trash', 'Delete', ' ws-menu-danger')}
      </div></details>
    </div>
  </div>`;
}

// ---------------------------------------------------------------- Voice & Knowledge

const DEFAULT_CONTEXT = [{ key: 'about-me', title: 'About me & red lines', markdown: '' }, { key: 'projects-and-faqs', title: 'Projects & FAQs', markdown: '' }];

function studioPanel(ui) {
  const st = ui.pack || {};
  const pack = st.data;
  if (!pack) {
    const body = st.error
      ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(st.error)}</span></p>${button('Try again', { action: 'automation-pack-reload', iconName: 'refresh', size: 'sm' })}`
      : loadingBox('Reading your reply skill…');
    return `<div class="ws-card ws-auto2-quiet">${body}</div>`;
  }
  const vault = pack.mode === 'knowledge_vault';
  const ready = pack.primaryAvailable !== false;
  const head = `<header class="ws-auto2-studio-head">
      <div><h2>${vault ? 'Knowledge vault playbooks' : 'Reply Skill Studio'}</h2><p class="ws-muted ws-hint">${vault ? 'Your Twin takes its voice and facts from your Knowledge vault.' : 'Your Twin’s voice and facts live in a reply skill Connect keeps for you.'}</p></div>
      ${ready ? `<div class="ws-actions">${button('Learn my voice from sent messages', { action: 'open-learn-style', variant: 'magic', iconName: 'sparkles' })}</div>` : ''}
    </header>`;
  const warnings = (pack.warnings || []).map(w => `<p class="ws-inline-note">${icon('alert')}<span>${e(typeof w === 'string' ? w : w?.message || '')}</span></p>`).join('');
  const vaultItems = paths => paths.map(p => `<li><code>${e(p)}</code>${button('Use this vault', { action: 'automation-pack-vault', size: 'sm', attrs: { 'data-path': p } })}</li>`).join('');
  if (!ready) {
    const vaults = vaultItems(pack.discoveredVaults || []);
    return `<div class="ws-auto2-studio">${head}${warnings}
      <div class="ws-card ws-auto2-quiet">${emptyState({
        iconName: 'skill', title: vault ? 'Your Knowledge vault isn’t available' : 'No reply skill yet',
        text: 'Create a reply skill with your voice, your projects and your red lines. Your Twin reads it before every reply.',
        actions: button('Create my reply skill', { action: 'automation-pack-create', variant: 'primary', iconName: 'plus' }),
      })}</div>
      ${vaults ? `<section class="ws-auto2-section">${sectionHead('Knowledge vaults Connect found', '', 3)}<ul class="ws-auto2-paths">${vaults}</ul></section>` : ''}
    </div>`;
  }
  const contexts = vault ? '' : (pack.contextFiles?.length ? pack.contextFiles : DEFAULT_CONTEXT).map(c => `<section class="ws-card ws-auto2-context">
      <header class="ws-auto2-context-head"><h3>${e(c.title || c.key)}</h3>${button('Save', { action: 'save-standalone', size: 'sm', attrs: { 'data-key': c.key } })}</header>
      ${textArea(ui.text?.[`context:${c.key}`] ?? c.markdown ?? '', { name: `context-${c.key}`, 'data-keep': `context:${c.key}`, rows: 8, spellcheck: 'false', 'aria-label': `${c.title || c.key} (Markdown)` })}
      ${errorNote(ui.errors?.[`context:${c.key}`])}
    </section>`).join('');
  const playbooks = pack.playbooks || [];
  const current = playbooks.find(p => p.slug === ui.playbook) || playbooks[0];
  const nav = playbooks.map(p => `<button type="button" class="ws-auto2-pb" data-action="automation-pick-playbook" data-slug="${e(p.slug)}" aria-current="${p.slug === current?.slug}"><strong>${e(p.name || p.slug)}</strong>${p.audience ? `<span>${e(p.audience)}</span>` : ''}</button>`).join('');
  const editor = current
    ? `<div class="ws-auto2-pb-editor">
        <header class="ws-auto2-context-head"><h3>${e(current.name || current.slug)}</h3><span class="ws-muted ws-hint">${e([deliveryName(current.delivery), languageName(current.language)].filter(Boolean).join(' · '))}</span></header>
        ${textArea(ui.text?.[`playbook:${current.slug}`] ?? current.markdown ?? '', { name: 'playbook-markdown', 'data-keep': `playbook:${current.slug}`, rows: 14, spellcheck: 'false', 'aria-label': `${current.name || current.slug} playbook (Markdown)` })}
        ${errorNote(ui.errors?.[`playbook:${current.slug}`])}
        <div class="ws-actions">${button('Save playbook', { action: 'save-playbook', variant: 'primary', attrs: { 'data-slug': current.slug } })}</div>
      </div>`
    : emptyState({ iconName: 'skill', title: 'No playbooks yet', text: 'Learn your voice from sent messages to write the first one.' });
  const dirs = pack.extraDirs || [];
  const folders = `<section class="ws-auto2-section">${sectionHead('Reference folders', button('Add folder', { action: 'automation-ref-add', size: 'sm', iconName: 'folder-open' }), 3)}
      <p class="ws-muted ws-hint">Claude may read these folders, never write to them, when it answers.</p>
      ${dirs.length ? `<ul class="ws-auto2-paths">${dirs.map(p => `<li><code>${e(p)}</code>${button('Remove', { action: 'automation-ref-remove', variant: 'ghost', size: 'sm', attrs: { 'data-path': p } })}</li>`).join('')}</ul>` : '<p class="ws-muted ws-hint">No reference folders.</p>'}
      <div class="ws-auto-switch">${toggle({ name: 'pack-sync', checked: !!pack.syncClaudeHome, action: 'automation-pack-sync', label: 'Also keep a copy in Claude’s skills folder' })}<small>So Claude Code finds the reply skill outside Connect too.</small></div>
    </section>`;
  // Where the voice lives, and the way to the other source: native `skill_ref_folder_add` with
  // mode standalone (its files are written only where missing) or with a vault Connect found.
  const others = vaultItems((pack.discoveredVaults || []).filter(p => !vault || p !== pack.root));
  const source = vault || others
    ? `<section class="ws-auto2-section ws-auto2-source">${sectionHead('Where your voice lives', '', 3)}
      <p class="ws-muted ws-hint">${vault
        ? `In your Knowledge vault${pack.root ? ` at <code>${e(pack.root)}</code>` : ''}. The standalone reply skill keeps its own files in Connect; switching keeps the files of both.`
        : 'In the standalone reply skill Connect keeps. A Knowledge vault can hold your playbooks instead; switching keeps the files of both.'}</p>
      ${vault ? `<div class="ws-actions">${button('Use the standalone reply skill', { action: 'automation-pack-create', size: 'sm', iconName: 'skill' })}</div>` : ''}
      ${others ? `<ul class="ws-auto2-paths">${others}</ul>` : ''}
    </section>`
    : '';
  return `<div class="ws-auto2-studio">${head}${warnings}
    ${contexts ? `<div class="ws-auto2-contexts">${contexts}</div>` : ''}
    <section class="ws-auto2-section">${sectionHead('Playbooks', '', 3)}<div class="ws-card ws-auto2-playbooks"><nav class="ws-auto2-pb-nav" aria-label="Playbooks">${nav}</nav>${editor}</div></section>
    ${folders}
    ${source}
  </div>`;
}

const LEARN_SCOPES = [['auto', 'Wherever I write'], ['mail', 'Outlook mail'], ['dm', '1:1 chats'], ['group', 'Group chats'], ['channel', 'Team channels'], ['domain', 'Mail to a domain'], ['all', 'Everything I sent']];

/** Learn my voice, step 1: which playbook and which sent messages. */
export function learnForm(pack) {
  const playbooks = (pack?.playbooks || []).map(p => [p.slug, p.name || p.slug]);
  return `<div class="ws-auto2-learn">
    ${field('Playbook', textInput({ name: 'learn-slug', id: 'learn-slug', value: playbooks[0]?.[0] || '', list: 'learn-playbooks', placeholder: 'close-teammates', autocomplete: 'off', required: true }), 'An existing playbook, or a new name in lowercase letters, digits and hyphens.')}
    <datalist id="learn-playbooks">${playbooks.map(([slug, name]) => `<option value="${e(slug)}">${e(name)}</option>`).join('')}</datalist>
    <div class="ws-form-row">
      ${field('Learn from', select(LEARN_SCOPES, 'auto', { name: 'learn-scope' }))}
      ${field('Only with (optional)', textInput({ name: 'learn-target', placeholder: 'chat:… or @example.com', autocomplete: 'off' }), 'Leave empty for everyone.')}
    </div>
    <p class="ws-muted ws-hint">${icon('lock')}<span>Claude reads your own sent messages only, to describe how you write. Nothing is sent.</span></p>
  </div>`;
}

/** Learn my voice, step 2: the playbook Claude wrote, to edit before it is saved. */
export function learnReview({ slug, draftMarkdown, sampleCount }) {
  return `<div class="ws-auto2-learn">
    <p class="ws-muted ws-hint">${icon('sparkles')}<span>Learned from ${e(sampleCount)} sent message${sampleCount === 1 ? '' : 's'}. Edit it before you save it as “${e(slug)}”.</span></p>
    ${textArea(draftMarkdown || '', { name: 'learn-markdown', id: 'learn-markdown', rows: 16, spellcheck: 'false', 'aria-label': 'Playbook (Markdown)' })}
  </div>`;
}

// ---------------------------------------------------------------- Audit Log

const LOG_FILTERS = [['all', 'All events'], ['sent', 'Sent'], ['held', 'Held or failed'], ['drafts', 'Drafts'], ['prevented', 'Collisions prevented']];
const LOG_GROUP = {
  auto_sent: 'sent', approved_sent: 'sent', manual_followup: 'sent', held_for_approval: 'held', auto_sent_halted: 'held', dispatch_failed: 'held',
  draft_saved: 'drafts', downgraded_to_draft: 'drafts', aborted_user_replied: 'prevented', requeued_new_context: 'prevented',
};

function auditPanel(s, list, ui, ai) {
  const filter = ui.logFilter || 'all';
  const zone = s.settings?.timeZone;
  const events = records(s, 'twin_activity').filter(r => filter === 'all' || LOG_GROUP[r.data?.outcome] === filter).sort((a, b) => eventAt(b) - eventAt(a));
  const rows = events.map(r => {
    const d = r.data || {};
    const [label, tone] = outcomeOf(d.outcome, d.outcomeBadge);
    return `<li><button type="button" class="ws-auto2-log-row" data-action="inspect-event" data-id="${e(r.id)}" title="The thread, why and the exact reply">
      <time>${e(formatDateTime(eventAt(r), zone))}</time>
      <span class="ws-auto2-log-what">${icon(CHANNEL_ICON[d.channel] || 'chat')}<strong>${e(d.targetLabel || d.triggerSender || 'Conversation')}</strong><span>${e([d.triggerSender, d.triggerText].filter(Boolean).join(': '))}</span></span>
      ${badge(label, tone)}
    </button></li>`;
  }).join('');
  const tools = select(LOG_FILTERS, filter, { name: 'auto-log-filter', 'data-action': 'automation-log-filter', 'aria-label': 'Show' });
  const log = rows
    ? `<ul class="ws-card ws-auto2-log">${rows}</ul>`
    : `<div class="ws-card ws-auto2-quiet">${emptyState({ iconName: 'history', title: filter === 'all' ? 'No Twin activity yet' : 'Nothing of this kind', text: 'Every reply your Twin sends, holds or stops shows here, each with its thread.' })}</div>`;
  return `<section class="ws-auto2-section">${sectionHead('Twin activity', tools)}${log}</section>
    ${workflowsOn(s) ? `<section class="ws-auto2-section">${sectionHead('Workflow runs')}${runsPanel(s, list, ui.runs || {}, ai)}</section>` : ''}`;
}

function runsPanel(s, list, ui, ai) {
  const filter = select([['', 'All workflows'], ...list.map(r => [r.id, r.data.name])], ui.filter || '', { name: 'auto-runs-filter', 'data-action': 'automation-runs-filter', 'aria-label': 'Show the runs of' });
  const toolbar = `<div class="ws-auto-toolbar">${filter}<span class="ws-muted ws-hint">Runs are kept for 90 days, up to 200 per workflow.</span><span class="ws-spacer"></span>${button('Refresh', { action: 'automation-runs-refresh', variant: 'ghost', iconName: 'refresh' })}</div>`;
  let body;
  if (ui.error) body = card({ body: `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(ui.error)}</span></p>${button('Try again', { action: 'automation-runs-refresh', iconName: 'refresh' })}` });
  else if (!ui.items) body = card({ body: loadingBox('Loading runs…') });
  else if (!ui.items.length) {
    body = card({ body: emptyState({ iconName: 'list', title: 'No runs yet', text: ui.filter ? 'This workflow hasn’t run yet. Use Run now to try it.' : 'Every run appears here with what it read, what it produced and what it cost.' }) });
  } else body = runLog(ui.items, { s, expanded: ui.expanded || [], ai, next: ui.next, loading: !!ui.loadingMore });
  return `${toolbar}${body}`;
}

// ---------------------------------------------------------------- the Thread Inspector

/** A sentence over the inspector's thread, with Send anyway when the thread moved. */
/** `html` with its `actions` buttons off while their request is on its way, so a redraw can't turn them back on. */
const sendingOff = (html, actions) => html.replace(/<button\b[^>]*>/g, tag => {
  const action = tag.match(/\sdata-action="([^"]*)"/)?.[1];
  return actions.includes(action) && !/\sdisabled\b/.test(tag) ? tag.replace('<button', '<button disabled aria-busy="true"') : tag;
});

function noticeHtml(n, seenAt) {
  if (!n?.message) return '';
  const extra = n.force?.action === 'send-inspector-followup' && seenAt != null ? { 'data-inspected-at': seenAt } : {};
  return errorNote({ message: n.message, force: !!n.force, consent: n.consent }, { force: n.force ? [n.force.action, n.force.id, extra] : null });
}

function inspectorHtml(s, ui) {
  const st = ui.inspector;
  if (!st) return '';
  // Every render redraws the page: once the drawer is on screen it stays put instead of sliding in.
  const still = html => st.shown ? html.replace('<aside class="ws-drawer"', '<aside class="ws-drawer ws-auto2-drawer-still"') : html;
  const shell = (title, body, busy = false) => `<div class="ws-drawer-scrim" data-action="close-inspector" aria-hidden="true"></div><aside class="ws-drawer" role="dialog" aria-modal="false" aria-label="Thread and reply context"${busy ? ' aria-busy="true"' : ''}>
      <header class="ws-drawer-head"><div class="ws-drawer-heading"><div class="ws-drawer-title"><h2>${e(title)}</h2></div></div>${button('', { action: 'close-inspector', variant: 'ghost', iconName: 'close', title: 'Close' })}</header>
      <div class="ws-drawer-body"><section class="ws-drawer-sec">${body}</section></div>
      <footer class="ws-drawer-foot"><span></span>${button('Done', { action: 'close-inspector', size: 'sm' })}</footer>
    </aside>`;
  if (st.error) return still(shell('Thread unavailable', `<p class="ws-inline-note ws-error" role="alert">${icon('alert')}<span>${e(st.error)}</span></p>${button('Try again', { action: 'inspect-event', size: 'sm', iconName: 'refresh', attrs: { 'data-id': st.eventId } })}`));
  if (!st.answer) return still(shell('Reading the thread…', loadingBox('Reading the conversation…'), true));
  const vm = inspectorView(st.answer, { eventId: st.eventId, zone: s.settings?.timeZone, me: myNames(s) });
  let html = renderThreadInspector(vm);
  // view-reports draws the drawer; what this page adds goes into it: the follow-up typed before
  // a redraw, and a sentence from the last send.
  const typed = ui.text?.followup?.eventId === st.eventId ? ui.text.followup.text : '';
  if (typed) html = html.replace(/(<textarea[^>]*id="inspector-followup"[^>]*>)(<\/textarea>)/, (_, open, end) => `${open}${e(typed)}${end}`);
  const notice = noticeHtml(st.notice, vm.seenAt);
  if (notice) html = html.replace('<div class="ws-drawer-body">', () => `<div class="ws-drawer-body">${notice}`);
  if (ui.sending?.[`followup:${st.eventId}`]) html = sendingOff(html, ['send-inspector-followup']);
  const dispatchingApproval = records(s, 'twin_approval').some(r => r.id === st.eventId && r.data?.status === 'dispatching');
  if (dispatchingApproval || ui.sending?.[`approval:${st.eventId}`]) html = sendingOff(html, ['approve-send']);
  return still(html);
}

// ---------------------------------------------------------------- Today: Automation results

/**
 * Today's card: the replies your Twin holds for you, one line on what it did on its own since you
 * last caught up and the newest reports sent to Today (spec 5.3), then the latest result on Today
 * of each other automation, newest first. When a newer run failed or was skipped, a line above the
 * result says so; an automation whose only runs failed shows that line alone. "Only failures"
 * leaves the catch-up and the reports out, not what waits for you. `ai` is the `ai_status` answer,
 * for the failure's action.
 */
export function automationResultsCard(s, ai = {}, { failuresOnly = false, nowMs = Date.now() } = {}) {
  const zone = s.settings.timeZone;
  const held = pendingApprovalsCount(s);
  const catchup = failuresOnly ? '' : catchupLine(s, Math.floor(nowMs / 1000));
  // What workflows left goes with them while they are off; the Twin's own lines stay.
  const on = workflowsOn(s);
  const pinned = failuresOnly || !on ? [] : latestPinnedReports(s, 2);
  // A report on its own line is not shown again as a result; a newer failure of it still is.
  const lined = new Set(pinned.map(r => r.id));
  const results = (on ? automationList(s) : [])
    .map(a => {
      const run = latestTodayRun(s, a.id);
      const latest = latestRun(s, a.id);
      const problem = latest && latest.id !== run?.id && ['failed', 'skipped'].includes(latest.data.status) && started(latest) >= started(run) ? latest : null;
      return { a, run: lined.has(run?.id) ? null : run, problem };
    })
    .filter(x => (x.run || x.problem) && (!failuresOnly || [x.run, x.problem].some(r => r?.data.status === 'failed')))
    .sort((x, y) => started(y.problem || y.run) - started(x.problem || x.run))
    .slice(0, 4);
  const twin = held || catchup || pinned.length ? `<div class="ws-auto-twin">
      ${held ? `<div class="ws-auto-held" role="status">${icon('clock')}<span>${held} ${held === 1 ? 'reply' : 'replies'} held for your approval</span>${button('Open approvals', { action: 'automations-tab', variant: 'secondary', size: 'sm', iconRight: 'arrow', title: 'Open approvals in Automations', attrs: { 'data-tab': 'catchup' } })}</div>` : ''}
      ${catchup}
      ${pinned.length ? `<ul class="ws-auto-pinned" aria-label="Reports on Today">${pinned.map(pinnedLine).join('')}</ul>` : ''}
    </div>` : '';
  const body = results.length || twin
    ? `${twin}${results.length ? `<div class="ws-auto-results">${results.map(x => resultItem(x, s, zone, ai)).join('')}</div>` : ''}`
    : emptyState({ iconName: 'automations', title: 'Automation results land here', text: on ? 'Morning brief and your other automations leave their latest result on Today.' : 'Replies your Twin holds for you show on Today.', actions: button('Open Automations', { action: 'route', variant: 'primary', attrs: { 'data-route': 'automations' } }) });
  return card({
    title: 'Automation results', iconName: 'automations', className: 'ws-auto-card',
    actions: results.length || twin ? button('Automations', { action: 'route', variant: 'ghost', iconRight: 'arrow', attrs: { 'data-route': 'automations' } }) : '',
    body,
  });
}

/**
 * "In the last 24 h: 1 sent · 1 drafted · 2 held · 1 collision prevented", or since the newest
 * Catch-up refresh, with Catch up (→ Approvals & Catch-up). "Nothing new…" when the Twin did
 * nothing then; no line when it is not set up and never acted.
 */
function catchupLine(s, nowSec) {
  if (!twinInUse(s)) return '';
  const { since, seen } = catchupSince(s, nowSec);
  const c = catchupCounts(s, since);
  const parts = [
    c.sent && `${c.sent} sent`, c.drafted && `${c.drafted} drafted`, c.held && `${c.held} held`,
    c.prevented && `${c.prevented} ${c.prevented === 1 ? 'collision' : 'collisions'} prevented`,
  ].filter(Boolean);
  const text = parts.length
    ? `<strong>${seen ? 'Since you last caught up' : 'In the last 24 h'}:</strong> ${e(parts.join(' · '))}`
    : e(`Nothing new from your Twin ${seen ? 'since you last caught up' : 'in the last 24 h'}.`);
  return `<div class="ws-auto-catchup-line" role="status">${icon('sparkles')}<span>${text}</span>${button('Catch up', { action: 'automations-tab', variant: 'ghost', size: 'sm', iconRight: 'arrow', title: 'Open Approvals & Catch-up in Automations', attrs: { 'data-tab': 'catchup' } })}</div>`;
}

/** A report on Today in one line: its title and subtitle, and Read full report (→ Reports). */
function pinnedLine(run) {
  const o = run.data.output || {};
  return `<li class="ws-auto-pinned-row">${icon('book')}<span class="ws-auto-pinned-text"><strong>${e(o.title || run.data.automationName || 'Report')}</strong>${o.subtitle ? `<span class="ws-muted">${e(o.subtitle)}</span>` : ''}</span>${button('Read full report', { action: 'open-report', variant: 'ghost', size: 'sm', iconRight: 'arrow', attrs: { 'data-id': run.id } })}</li>`;
}

/** "Latest run failed 5 min ago: Claude Code isn't signed in." with its action and its own Open run. */
function problemLine(a, problem, zone, ai) {
  const when = agoLabel(problem.data.startedAt, zone);
  const failed = problem.data.status === 'failed';
  const failure = failed ? runError(problem, ai) : null;
  const sentence = failed ? failure?.sentence || 'The automation could not run.' : problem.data.reason || 'Nothing needed this run.';
  const tone = failed ? failure?.tone || 'error' : 'info';
  const action = failure?.action;
  return `<div class="ws-auto-problem ws-draft-error ws-draft-tone-${tone}" role="status">
      ${icon(failed ? 'alert' : 'info')}
      <p><strong>Latest run ${failed ? 'failed' : 'was skipped'} ${e(when)}:</strong> ${e(sentence)}</p>
      <div class="ws-draft-error-actions">${action ? button(action.label, { action: action.action, iconName: action.iconName, size: 'sm', attrs: action.attrs }) : ''}${button('Open run', { action: 'automation-open-run', variant: 'ghost', size: 'sm', iconRight: 'arrow', title: 'Open this run in the Audit Log', attrs: { 'data-id': problem.id, 'data-automation': a.id } })}</div>
    </div>`;
}

function resultItem({ a, run, problem }, s, zone, ai) {
  const out = run?.data.output || {};
  const items = out.items || [];
  const shown = !run ? '' : items.length ? itemsHtml(run, s, 3) : summaryHtml(run, 3);
  const more = items.length > 3 ? `<span class="ws-muted ws-hint">${items.length - 3} more in the run</span>` : '';
  return `<article class="ws-auto-result">
    <header class="ws-auto-result-head"><span class="ws-auto-result-name">${e(a.data.name)}</span>${run ? `<time title="${e(formatDateTime(run.data.startedAt, zone))}">${e(agoLabel(run.data.startedAt, zone))}</time>` : ''}</header>
    ${problem ? problemLine(a, problem, zone, ai) : ''}
    ${run ? `<h3>${e(out.title || 'Result')}</h3>${shown}
    <footer class="ws-auto-result-foot">${more}<span class="ws-spacer"></span>${button('Open run', { action: 'automation-open-run', variant: 'ghost', size: 'sm', iconRight: 'arrow', attrs: { 'data-id': run.id, 'data-automation': a.id } })}</footer>` : ''}
  </article>`;
}

// ---------------------------------------------------------------- the editor (the trigger builder)

const eventOf = draft => (['message', 'meeting', 'flag'].includes(draft.family) ? draft.events?.[draft.family] || FIRST_EVENT[draft.family] : null);
/** The draft's one write action for its trigger: a reply draft or a reply only answers a message. */
const writeAction = (d, message) => (d.reply === 'post' || (message && (d.reply === 'draft' || d.reply === 'reply')) ? d.reply : 'off');
const positive = n => (Number.isFinite(Number(n)) && Number(n) > 0 ? Number(n) : 0);

/**
 * The editor's state: every field of the form, including those of the families not shown, so
 * switching back and forth keeps what was typed. `toAutomation` makes the saved shape.
 */
export function draftFromAutomation(a = {}) {
  const t = a.trigger || {};
  const r = a.read || {};
  const d = a.deliver || {};
  const event = t.kind === 'event' && FAMILY_OF[t.event] ? t.event : null;
  const family = t.kind === 'manual' ? 'manual' : event ? FAMILY_OF[event] : 'schedule';
  const schedule = family === 'schedule';
  const message = !!event && MESSAGE_EVENTS.has(event);
  const mode = d.writeReplyMode || '';
  const postTarget = String(d.postTarget || '').trim();
  // With a target native posts there and never replies in the thread; its one mode is the post's.
  let reply = 'off';
  if (postTarget) reply = 'post';
  else if (message && (d.draftReply || mode === 'draft_only')) reply = 'draft';
  else if (message && mode) reply = 'reply';
  return {
    id: a.id || '', enabled: a.enabled !== false, name: a.name || '', family,
    cadence: schedule && t.everyMins ? 'interval' : 'time',
    days: schedule && Array.isArray(t.days) ? t.days.map(Number) : [1, 2, 3, 4, 5],
    time: schedule && t.time ? t.time : '09:00',
    everyMins: schedule && t.everyMins ? String(t.everyMins) : '60',
    windowEnd: schedule && t.windowEnd ? t.windowEnd : '',
    catchUp: !!a.catchUp,
    events: { ...FIRST_EVENT, ...(event ? { [family]: event } : {}) },
    scope: event && t.scope ? t.scope : '',
    senders: (t.senders || []).filter(Boolean).join(', '), keywords: (t.keywords || []).join(', '),
    // Picks (`team:channel`, a team-only `team`, a saved plain name) and name rules, as saved.
    channels: (t.channels || []).map(channelEntryText).filter(Boolean),
    channelPatterns: (t.channelPatterns || []).map(p => ({ teams: (p.teams || []).map(String), match: p.match, text: String(p.text || '') })),
    mentionOrName: !!t.mentionOrName,
    unanswered: t.unansweredMins != null, unansweredMins: t.unansweredMins != null ? String(t.unansweredMins) : '60',
    beforeMins: t.beforeMins != null ? String(t.beforeMins) : '15',
    recipientFilter: t.recipientFilter === 'to' || t.recipientFilter === 'to_or_cc' ? t.recipientFilter : 'anywhere',
    keywordScope: t.keywordScope === 'subject' ? 'subject' : 'subject_and_body',
    patterns: (t.patterns || []).map(p => ({ field: String(p.field), pattern: String(p.pattern || ''), negate: !!p.negate })),
    meaningOn: !!a.meaning, meaningDescription: String(a.meaning?.description || ''),
    meaningExamples: (a.meaning?.examples || []).map(String),
    relevanceOn: !!a.relevance, relevanceDescription: String(a.relevance?.description || ''),
    relevanceInboxFyi: !!a.relevance?.inboxFyi, relevanceTrack: !!a.relevance?.trackNeedsAnswer,
    read: {
      calendarToday: !!r.calendarToday, calendarWeek: !!r.calendarWeek, calendarPrep: !!r.calendarPrep,
      needsReply: !!r.needsReply, waiting: !!r.waiting, overnightMessages: !!r.overnightMessages,
      triggerConversation: !!r.triggerConversation, senderMail: positive(r.mailFromSenderDays) > 0, commitmentsNotes: !!r.commitmentsNotes,
      tasksDue: !!r.tasksDue, tasksCompleted: positive(r.tasksCompletedDays) > 0, twinActivity: !!r.twinActivity, knowledgeVault: !!r.knowledgeVault,
    },
    senderDays: positive(r.mailFromSenderDays) || 7, completedDays: positive(r.tasksCompletedDays) || 7,
    extraRefDirs: (r.extraRefDirs || []).map(String),
    knowledgeFolders: (r.knowledgeFolders || []).map(String),
    chats: (r.chats || []).map(String), readChannels: (r.channels || []).map(String), chatsDays: String(positive(r.chatsDays) || 1),
    prompt: a.prompt || '', profile: a.ai?.profile || '', model: a.ai?.model || '', cap: a.capUsd != null ? String(a.capUsd) : '',
    deliver: { report: !!d.report, today: !!d.today, notify: !!d.notify, createTasks: !!d.createTasks, stageVaultNote: !!d.stageVaultNote },
    reply, replyMode: mode === 'auto_confident' ? 'auto_confident' : 'ask_approval', postTarget,
    // Saved with a reply draft as well as a post: it opens as the post, and the editor says so.
    both: !!postTarget && message && (!!d.draftReply || mode === 'draft_only'),
    category: a.category || '', templateId: a.templateId || '',
    // Each `{id, name, when, replyInstruction, sendMode, approvesRequest?, addTask?, mention?, moveTo?}`, edited on the Outcomes step's cards.
    outcomes: Array.isArray(a.outcomes) ? a.outcomes : [],
    // Each {plugin, id}; the Check step toggles these on a workflow with outcomes (DESIGN item 9).
    checks: Array.isArray(a.checks) ? a.checks : [],
    // Library checks as saved: `{set}` or `{id, name, kind, ...}`, edited in the Check step.
    libraryChecks: Array.isArray(a.libraryChecks) ? a.libraryChecks : [],
    // The Track step (mail, chat and channel triggers): null when the flow does not track.
    track: a.track ? trackDraft(a.track) : null,
    // The Briefing step's sections, `{id, title, source: 'flow:<id>' | 'read:<name>'}`; null without one.
    briefing: Array.isArray(a.briefing?.sections) ? a.briefing.sections.map(sectionDraft) : null,
    // "Describe the flow", the text Build steps sends; saved on a workflow with the setup screen.
    describe: a.description || '',
  };
}

/** A blank workflow: weekdays at 09:00, delivered to Today; off until it is turned on. */
export const newAutomationDraft = () => draftFromAutomation({ enabled: false, trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '09:00' }, deliver: { today: true } });

/** A template opened in the editor: a new workflow, so it stays off until it is turned on. */
export const templateDraft = template => ({ ...draftFromAutomation(template.automation), enabled: false });

/**
 * The editor's own state beside the form, held by the controller for one open dialog: steps added
 * but still empty (`added`), Build's `unresolved` list and `people`, an open Help `suggestion`,
 * the run in flight (`busy`, non-null while one runs), the Build `generation` and a failed
 * Build's reason (`buildError`). The panel's own: the `selected` step ('describe' or a step key,
 * null for the first shown), the More options sections open (`openMore`), the problem visited
 * last (`lastProblem`), whether a Save was tried (`saveAttempted`), the rail and form-pane scroll
 * (`railTop`, `paneTop`), the pre-check's and the core's problems (`problems`, `core`), a save in
 * flight (`saving`) and the draft as first drawn (`snapshot`). `view` is the step editor or the
 * setup screen (`sentence`, what every workflow opens on; `blank` while a new workflow is only a description), whose `open` setting shows its editor; `find` is the name typed over
 * the team's cards and `teamError` why a person was not added. `turn` is what Turn on or Turn off asks of
 * the save under way, `blockedAtOpen` whether a workflow already on showed nothing. `preview` is what native last
 * answered, the read in flight (`load`) and the draft it was asked for (`asked`). `refreshEditor` keeps them across
 * a redraw.
 */
export const newEditorState = () => ({
  added: new Set(), unresolved: [], suggestion: null, busy: null, generation: 0, people: [], teamsPeople: [], buildError: '', editingSet: null,
  selected: null, openMore: new Set(), lastProblem: null, saveAttempted: false, railTop: 0, paneTop: 0, problems: [], core: [], saving: false, snapshot: null,
  test: newTestState(), view: 'steps', only: 'result', blank: false, open: '', find: '', teamError: '',
  turn: null, blockedAtOpen: false,
  preview: { data: null, loading: false, error: null, load: 0, asked: '' },
});

/** An outcome id the workflow doesn't use yet, as native mints them (`outcome-1..n`). */
function mintOutcomeId(outcomes) {
  const used = new Set(outcomes.map(o => o?.id));
  let n = Math.max(0, ...outcomes.map(o => Number(/^outcome-(\d+)$/.exec(o?.id || '')?.[1]) || 0)) + 1;
  while (used.has(`outcome-${n}`)) n++;
  return `outcome-${n}`;
}

/**
 * The draft with one more, empty outcome. Outcomes take the place of the report and of a reply or
 * post (native rejects them together), so those are cleared here rather than hidden. The new one
 * sends as "When sending replies" says (`sendingSetting`), Ask me first when that reads Mixed.
 */
export function withOutcomeAdded(draft) {
  const outcomes = Array.isArray(draft.outcomes) ? draft.outcomes : [];
  const { value, autoBlocked } = sendingSetting(draft);
  const sendMode = value === 'auto_confident' && !autoBlocked ? 'auto_confident' : 'ask_approval';
  return {
    ...draft,
    outcomes: [...outcomes, { id: mintOutcomeId(outcomes), name: '', when: '', replyInstruction: '', sendMode }],
    deliver: { ...draft.deliver, report: false, createTasks: false },
    reply: 'off', postTarget: '', both: false,
  };
}

// ---------------------------------------------------------------- the Briefing step's draft

/** The built-in reads a briefing section may take, as native's `BriefRead` names them. */
const BRIEF_READS = [['needsReply', 'Needs reply'], ['tasksDue', 'Tasks due'], ['fyi', 'FYI'], ['chats', 'Group chats']];
export const BRIEFING_SECTIONS_MAX = 10;
const sectionDraft = x => ({ id: String(x?.id || ''), title: String(x?.title || ''), source: x?.source?.flow != null ? `flow:${x.source.flow}` : `read:${x?.source?.read || 'needsReply'}` });
const sectionOut = x => ({ id: x.id, title: String(x.title || '').trim(), source: String(x.source).startsWith('flow:') ? { flow: String(x.source).slice(5) } : { read: String(x.source).slice(5) } });
/** Whether the briefing has a Group chats section, the only part Claude writes (native's `briefing_needs_claude`). */
const briefingChats = d => Array.isArray(d.briefing) && d.briefing.some(x => x.source === 'read:chats');

/** The draft with one more section, reading Needs reply until the source is chosen; its id is minted once here. */
export function withSectionAdded(draft) {
  const sections = Array.isArray(draft.briefing) ? draft.briefing : [];
  const used = new Set(sections.map(x => x.id));
  let n = Math.max(0, ...sections.map(x => Number(/^s(\d+)$/.exec(x.id)?.[1]) || 0)) + 1;
  while (used.has(`s${n}`)) n++;
  return { ...draft, briefing: [...sections, { id: `s${n}`, title: '', source: 'read:needsReply' }] };
}
/** The draft with section `index` moved by `by` places (-1 up, 1 down); out of range changes nothing. */
export function withSectionMoved(draft, index, by) {
  const sections = [...(draft.briefing || [])];
  const to = index + by;
  if (index < 0 || index >= sections.length || to < 0 || to >= sections.length) return draft;
  [sections[index], sections[to]] = [sections[to], sections[index]];
  return { ...draft, briefing: sections };
}
/** The sections from the form (`auto-brief-<i>-*`), in order; null when the step is off. */
function briefingFromForm(form) {
  if (!form.has('auto-brief-on')) return null;
  const str = name => String(form.get(name) ?? '');
  const out = [];
  for (let i = 0; form.has(`auto-brief-${i}-id`); i++) out.push({ id: str(`auto-brief-${i}-id`), title: str(`auto-brief-${i}-title`), source: str(`auto-brief-${i}-source`) });
  return out;
}

// ---------------------------------------------------------------- the Track step's draft

/** The triggers that may carry a Track block, as native's `trackable` has them. */
const TRACK_EVENTS = new Set(['mail_from', 'chat_from', 'channel_message']);
/** Whether the draft has the relevance step: a scheduled flow with it switched on. */
const relevanceOf = d => d.family === 'schedule' && !!d.relevanceOn;
/** Native's `trackable`: a mail, chat or channel trigger, or a scheduled flow with the relevance step. */
const canTrack = d => TRACK_EVENTS.has(eventOf(d)) || relevanceOf(d);
const STAGE_KINDS = [['needs_us', 'Needs us'], ['waiting', 'Waiting'], ['done', 'Done']];
const TRACK_MOVES = [
  ['onMyReply', 'When I reply', 'auto-track-on-my'],
  ['onTheirReply', 'When they reply', 'auto-track-on-their'],
  ['onOurSideReply', 'When someone on our side replies', 'auto-track-on-our'],
  ['onClosingPhrase', 'When a closing phrase is said', 'auto-track-on-closing'],
];
const TRACK_STAGES_MAX = 8;

/** A new Track block: Needs us, Waiting and Done, every move left on its default. */
const defaultTrack = () => trackDraft({
  stages: [{ id: 'stage-1', label: 'Needs us', kind: 'needs_us' }, { id: 'stage-2', label: 'Waiting', kind: 'waiting' }, { id: 'stage-3', label: 'Done', kind: 'done' }],
});

/** The editor's copy of a saved `track`: every field present, a move left on its default is ''. */
function trackDraft(t) {
  return {
    stages: (t.stages || []).map(s => ({ id: String(s.id ?? ''), label: String(s.label ?? ''), kind: String(s.kind ?? 'waiting') })),
    onMyReply: t.onMyReply || '', onTheirReply: t.onTheirReply || '', onOurSideReply: t.onOurSideReply || '', onClosingPhrase: t.onClosingPhrase || '',
    ourSide: (t.ourSide || []).map(p => ({ name: String(p.name ?? ''), ...(p.address ? { address: p.address } : {}), ...(p.userId ? { userId: p.userId } : {}) })),
    closingPhrases: (t.closingPhrases || []).map(String), anyoneMayClose: !!t.anyoneMayClose, critical: !!t.critical,
    // The response limit in working minutes ('' = none), the flow's own working hours (null = the workspace's) and the mention switch.
    limitMins: t.limitMins == null ? '' : String(t.limitMins),
    workingHours: t.workingHours ? { days: (t.workingHours.days || []).map(Number), start: String(t.workingHours.start ?? ''), end: String(t.workingHours.end ?? '') } : null,
    mentionsAtOnce: !!t.mentionsAtOnce,
    alertsOff: !!t.alertsOff,
    // Conversations marked "Not a client question", each until its next message.
    setAside: (t.setAside || []).map(x => ({ conversation: String(x.conversation ?? ''), at: Number(x.at) || 0 })),
  };
}

/** The saved `track`: a move naming a stage that is gone, an empty list and a false switch are left out. */
function trackOut(t) {
  const stages = (t.stages || []).map(s => ({ id: String(s.id).trim(), label: String(s.label).trim(), kind: s.kind }));
  const ids = new Set(stages.map(s => s.id));
  const out = { stages };
  for (const [key] of TRACK_MOVES) if (t[key] && ids.has(t[key])) out[key] = t[key];
  const ourSide = (t.ourSide || []).map(p => ({ name: p.name, ...(p.address ? { address: p.address } : {}), ...(p.userId ? { userId: p.userId } : {}) }));
  if (ourSide.length) out.ourSide = ourSide;
  const phrases = (t.closingPhrases || []).map(x => String(x).trim()).filter(Boolean);
  if (phrases.length) out.closingPhrases = phrases;
  if (t.anyoneMayClose) out.anyoneMayClose = true;
  if (t.critical) out.critical = true;
  // Left out when unset, so a flow saved before these fields saves the same bytes; a bad value goes to native, which names the field.
  const limit = String(t.limitMins ?? '').trim();
  if (limit && Number.isFinite(Number(limit))) out.limitMins = Math.round(Number(limit));
  if (t.workingHours) out.workingHours = { days: t.workingHours.days, start: t.workingHours.start, end: t.workingHours.end };
  if (t.mentionsAtOnce) out.mentionsAtOnce = true;
  if (t.alertsOff) out.alertsOff = true;
  if (t.setAside?.length) out.setAside = t.setAside;
  return out;
}

/** The draft with one more, empty stage (a Waiting stage; its id is one the block doesn't use). */
export function withStageAdded(draft) {
  const track = draft.track || defaultTrack();
  if (track.stages.length >= TRACK_STAGES_MAX) return draft;
  const used = new Set(track.stages.map(s => s.id));
  let n = track.stages.length + 1;
  while (used.has(`stage-${n}`)) n++;
  return { ...draft, track: { ...track, stages: [...track.stages, { id: `stage-${n}`, label: '', kind: 'waiting' }] } };
}

/** The draft with Track stage `index` swapped with the one `by` (-1 up, 1 down) away; unchanged at an end. */
export function withStageMoved(draft, index, by) {
  const stages = [...(draft.track?.stages || [])];
  const to = index + by;
  if (index < 0 || index >= stages.length || to < 0 || to >= stages.length) return draft;
  [stages[index], stages[to]] = [stages[to], stages[index]];
  return { ...draft, track: { ...draft.track, stages } };
}

/** The Track block's stages from the form (`auto-track-stage-<i>-*`), in order. */
function trackFromForm(form) {
  const str = name => String(form.get(name) ?? '');
  const stages = [];
  for (let i = 0; form.has(`auto-track-stage-${i}-id`); i++) stages.push({ id: str(`auto-track-stage-${i}-id`), label: str(`auto-track-stage-${i}-label`), kind: str(`auto-track-stage-${i}-kind`) });
  const picked = form.getAll('auto-track-our').map(v => {
    try {
      const p = JSON.parse(v);
      return p && typeof p.name === 'string' ? p : null;
    } catch {
      return null;
    }
  }).filter(Boolean);
  // Addresses typed in the box beside the list: an address is its own name.
  const typed = splitList(str('auto-track-our-extra')).map(x => x.toLowerCase()).filter(x => /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(x)).map(address => ({ name: address, address }));
  return trackDraft({
    stages,
    onMyReply: str('auto-track-on-my'), onTheirReply: str('auto-track-on-their'), onOurSideReply: str('auto-track-on-our'), onClosingPhrase: str('auto-track-on-closing'),
    ourSide: [...picked, ...typed],
    closingPhrases: str('auto-track-phrases').split(/\n+/),
    anyoneMayClose: form.has('auto-track-anyone'), critical: form.has('auto-track-critical'),
    limitMins: str('auto-track-limit'),
    workingHours: form.has('auto-track-hours-own') ? { days: form.getAll('auto-track-hours-day').map(Number), start: str('auto-track-hours-start'), end: str('auto-track-hours-end') } : null,
    mentionsAtOnce: form.has('auto-track-mentions'),
    alertsOff: form.has('auto-track-alerts-off') || (form.has('auto-track-alerts-shown') && !form.has('auto-track-alerts')),
    setAside: form.getAll('auto-track-aside').map(v => { try { return JSON.parse(v); } catch { return null; } }).filter(x => x?.conversation),
  });
}

/**
 * Whether a draft runs Claude, as native's `runs_claude` has it: instructions, outcomes or any
 * delivery (a reply, a post, a report, a card, a notification, tasks, a vault note). A tracking
 * flow that runs no Claude needs no instructions.
 */
export const runsClaude = d => !!String(d.prompt || '').trim() || (Array.isArray(d.outcomes) && d.outcomes.length > 0)
  || !!(d.deliver?.report || d.deliver?.today || d.deliver?.notify || d.deliver?.createTasks || d.deliver?.stageVaultNote)
  || (d.reply && d.reply !== 'off');

/** A saved workflow that only tracks and marks: nothing to run, so no Run now (native refuses it). */
export const tracksOnly = a => !!a.track && !runsClaude(a) && !a.deliver?.draftReply && !a.deliver?.writeReplyMode && !a.deliver?.postTarget;
/** Whether a person can start one run of `a`: there is something to run, and it needs no email. */
export const runsByHand = a => !tracksOnly(a) && !needsMail(a);

/** A copy of a saved automation that stays off until it is turned on. */
export function duplicateDraft(rec) {
  const draft = draftFromAutomation({ ...rec.data, id: '' });
  return { ...draft, id: '', enabled: false, name: `Copy of ${draft.name}`.slice(0, NAME_MAX) };
}

/** An `auto-outcome-<i>-mention` value: `{name, email}` as JSON, so neither needs a delimiter. */
const encodeMention = m => (m?.email ? JSON.stringify({ name: m.name || '', email: m.email }) : '');
/** The mention back from a submitted value; empty or unreadable is no mention. */
function decodeMention(value) {
  if (!value) return null;
  try {
    const parsed = JSON.parse(value);
    return parsed && typeof parsed.email === 'string' && parsed.email ? { name: String(parsed.name || ''), email: parsed.email } : null;
  } catch {
    return null;
  }
}

/** The Outcomes step's cards back from the form, in order (`auto-outcome-<i>-*`). */
function outcomesFromForm(form) {
  const outcomes = [];
  for (let i = 0; form.has(`auto-outcome-${i}-id`); i++) {
    const str = part => String(form.get(`auto-outcome-${i}-${part}`) ?? '');
    const mention = decodeMention(str('mention'));
    const approves = form.has(`auto-outcome-${i}-approves`);
    // "Send automatically" never goes with the tick (native refuses the pair); the new fields are written only when on.
    const sendMode = str('send') === 'auto_confident' && !approves ? 'auto_confident' : 'ask_approval';
    outcomes.push({
      id: str('id'), name: str('name'), when: str('when'), replyInstruction: str('reply'), sendMode,
      ...(approves ? { approvesRequest: true } : {}), ...(form.has(`auto-outcome-${i}-task`) ? { addTask: true } : {}),
      ...(mention ? { mention } : {}), ...(str('move') ? { moveTo: str('move') } : {}),
    });
  }
  return outcomes;
}

/** An `auto-check` toggle's value: `{plugin, id}` as JSON, so the pair travels through the form
 *  without assuming either is safe as a delimiter (DESIGN item 9). */
const encodeCheckKey = c => JSON.stringify({ plugin: c.plugin, id: c.id });
/** The pair back from a submitted `auto-check` value; anything unreadable is dropped. */
function decodeCheckKey(value) {
  try {
    const parsed = JSON.parse(value);
    return parsed && typeof parsed.plugin === 'string' && typeof parsed.id === 'string' ? { plugin: parsed.plugin, id: parsed.id } : null;
  } catch {
    return null;
  }
}

/** The editor's state from its form (a FormData). */
export function editorDraft(form) {
  const str = name => String(form.get(name) ?? '');
  const read = new Set(form.getAll('auto-read').map(String));
  const deliver = new Set(form.getAll('auto-deliver').map(String));
  const family = FAMILIES.some(([f]) => f === str('auto-family')) ? str('auto-family') : 'schedule';
  const ev = fam => (FAMILY_OF[str(`auto-event-${fam}`)] === fam ? str(`auto-event-${fam}`) : FIRST_EVENT[fam]);
  return {
    id: str('auto-id'), enabled: str('auto-enabled') !== 'false', name: str('auto-name'), family,
    cadence: str('auto-cadence') === 'interval' ? 'interval' : 'time',
    days: form.getAll('auto-day').map(Number).filter(d => d >= 1 && d <= 7),
    time: str('auto-time'), everyMins: str('auto-every'), windowEnd: str('auto-window-end'), catchUp: form.has('auto-catchup'),
    events: { message: ev('message'), meeting: ev('meeting'), flag: ev('flag') },
    scope: str('auto-scope'), senders: str('auto-senders'), keywords: str('auto-keywords'),
    channels: form.getAll('auto-channel').map(String).filter(Boolean), channelPatterns: channelRulesFromForm(form),
    mentionOrName: form.has('auto-mention'), unanswered: form.has('auto-unanswered-on'), unansweredMins: str('auto-unanswered'), beforeMins: str('auto-before'),
    recipientFilter: RECIPIENT_FILTERS.some(([v]) => v === str('auto-recipient-filter')) ? str('auto-recipient-filter') : 'anywhere',
    keywordScope: form.has('auto-keyword-scope') ? 'subject' : 'subject_and_body',
    patterns: patternsFromForm(form),
    meaningOn: form.has('auto-meaning-on'), meaningDescription: str('auto-meaning-description'),
    meaningExamples: Array.from({ length: MEANING_EXAMPLES }, (_, i) => str(`auto-meaning-example-${i}`)),
    relevanceOn: form.has('auto-relevance-on'), relevanceDescription: str('auto-relevance-description'),
    relevanceInboxFyi: form.has('auto-relevance-inbox'), relevanceTrack: form.has('auto-relevance-track'),
    read: Object.fromEntries(READ_KEYS.map(key => [key, read.has(key)])),
    senderDays: positive(str('auto-sender-days')) || 7, completedDays: positive(str('auto-completed-days')) || 7,
    extraRefDirs: form.getAll('auto-ref-dir').map(String).filter(Boolean),
    knowledgeFolders: form.getAll('auto-knowledge-folder').map(String).filter(Boolean),
    chats: form.getAll('auto-chat').map(String).filter(Boolean), readChannels: form.getAll('auto-read-channel').map(String).filter(Boolean),
    chatsDays: str('auto-chats-days') || '1',
    prompt: str('auto-prompt'), profile: str('auto-profile'), model: str('auto-model'), cap: str('auto-cap').trim(),
    deliver: { report: deliver.has('report'), today: deliver.has('today'), notify: deliver.has('notify'), createTasks: deliver.has('createTasks'), stageVaultNote: deliver.has('stageVaultNote') },
    reply: REPLY_ACTIONS.some(([v]) => v === str('auto-reply')) ? str('auto-reply') : 'off',
    replyMode: str('auto-reply-mode') === 'auto_confident' ? 'auto_confident' : 'ask_approval',
    postTarget: str('auto-post-target'), both: form.has('auto-both'),
    category: str('auto-category'), templateId: str('auto-template'),
    outcomes: outcomesFromForm(form),
    checks: form.getAll('auto-check').map(decodeCheckKey).filter(Boolean),
    libraryChecks: libraryFromForm(form),
    track: form.has('auto-track-on') ? trackFromForm(form) : null,
    briefing: briefingFromForm(form),
    describe: str('auto-describe'),
  };
}

const splitList = text => String(text || '').split(/[,;\n]+/).map(x => x.trim()).filter(Boolean);
/** A list field that is an array in a draft, or (from older callers) text separated by commas. */
const listOfDraft = value => (Array.isArray(value) ? value.map(x => String(x).trim()).filter(Boolean) : splitList(value));

/** The editor's library check rows (`auto-lib-<i>-*`); a row with no kind is blank or removed. */
function libraryFromForm(form) {
  const out = [];
  for (let i = 0; form.has(`auto-lib-${i}-kind`); i++) {
    const get = key => String(form.get(`auto-lib-${i}-${key}`) ?? '');
    const kind = get('kind');
    if (kind === 'set') out.push({ set: get('set') });
    else if (LIBRARY_KINDS.some(([v]) => v && v === kind)) {
      out.push({
        id: get('id'), name: get('name'), kind, field: get('field'), pattern: get('pattern'), absent: form.has(`auto-lib-${i}-absent`),
        label: get('label'), pii: form.getAll(`auto-lib-${i}-pii`).map(String), instruction: get('instruction'),
      });
    }
  }
  return out;
}

/** A check's id from its name: lower-case words joined by `-`, never one already `taken`. */
function libraryId(name, taken) {
  const base = String(name || '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 60) || 'check';
  let id = base;
  for (let n = 2; taken.has(id); n++) id = `${base}-${n}`;
  return id;
}

/** The saved `libraryChecks`: each row with only its kind's fields; a new row's id comes from its name. */
function libraryOut(list) {
  const rows = Array.isArray(list) ? list : [];
  const taken = new Set(rows.map(c => String(c?.id || '').trim()).filter(Boolean));
  return rows.map(c => {
    if (c && 'set' in c) return { set: String(c.set || '').trim() };
    const id = String(c.id || '').trim() || libraryId(c.name, taken);
    taken.add(id);
    const base = { id, name: String(c.name || '').trim(), kind: c.kind };
    switch (c.kind) {
      case 'pattern': return { ...base, field: c.field === 'body' ? 'body' : 'subject', pattern: String(c.pattern || ''), ...(c.absent ? { absent: true } : {}) };
      case 'field': return { ...base, label: String(c.label || '').trim() };
      case 'pii': return { ...base, pii: PII_KINDS.map(([v]) => v).filter(v => (c.pii || []).includes(v)) };
      default: return { ...base, instruction: String(c.instruction || '').trim() };
    }
  });
}

/** The editor's pattern filters (`auto-pattern-<i>-*`); a row with no pattern text is blank. */
function patternsFromForm(form) {
  const out = [];
  for (let i = 0; form.has(`auto-pattern-${i}-field`); i++) {
    const field = String(form.get(`auto-pattern-${i}-field`));
    const row = {
      field: PATTERN_FIELDS.some(([v]) => v === field) ? field : 'subject',
      pattern: String(form.get(`auto-pattern-${i}-text`) ?? ''), negate: form.has(`auto-pattern-${i}-negate`),
    };
    // The blank row the form offers for the next filter is no filter: kept, every redraw would add
    // one more and an untouched draft would read as changed.
    if (row.pattern || row.negate || row.field !== 'subject') out.push(row);
  }
  return out;
}

/** The editor's name rules (`auto-rule-<i>-*`), each `{teams, match, text}` and, for a saved plain
 *  name shown as a rule, `legacy` (that name). */
function channelRulesFromForm(form) {
  const rules = [];
  for (let i = 0; form.has(`auto-rule-${i}-match`); i++) {
    const legacy = String(form.get(`auto-rule-${i}-legacy`) ?? '').trim();
    rules.push({
      teams: form.getAll(`auto-rule-${i}-team`).map(String).filter(Boolean),
      match: String(form.get(`auto-rule-${i}-match`)), text: String(form.get(`auto-rule-${i}-text`) ?? ''),
      ...(legacy ? { legacy } : {}),
    });
  }
  return rules;
}

/**
 * A trigger's `channels` and `channelPatterns` from the draft: a saved plain name shown as a rule
 * stays a plain name until teams are chosen for it; a rule left blank is dropped.
 */
function channelSelection(d) {
  const channels = [...new Set(listOfDraft(d.channels))];
  const patterns = [];
  for (const p of d.channelPatterns || []) {
    const teams = [...new Set((p.teams || []).map(t => String(t).trim()).filter(Boolean))];
    const text = String(p.text || '').trim();
    if (!teams.length && p.legacy) {
      if (!channels.includes(p.legacy)) channels.push(p.legacy);
    } else if (teams.length || text) patterns.push({ teams, match: p.match, text });
  }
  return { channels, patterns };
}
const invalidAt = (field, message) => Object.assign(new Error(message), { code: 'validation', field });
/** A whole number from a field, or the backend's own sentence for that field. */
function whole(value, field, message) {
  const text = String(value ?? '').trim();
  const n = Number(text);
  if (!text || !Number.isInteger(n)) throw invalidAt(field, message);
  return n;
}

function scheduleTrigger(d) {
  const days = [...new Set(d.days.map(Number))].sort((a, b) => a - b);
  if (d.cadence !== 'interval') return { kind: 'schedule', days, time: d.time };
  const everyMins = whole(d.everyMins, 'everyMins', 'Choose an interval between 15 and 720 minutes.');
  const windowEnd = String(d.windowEnd || '').trim();
  return { kind: 'schedule', days, time: d.time, everyMins, ...(windowEnd ? { windowEnd } : {}) };
}

function eventTrigger(d, event) {
  const people = MESSAGE_EVENTS.has(event);
  const t = { kind: 'event', event, senders: people ? splitList(d.senders) : [] };
  if (event === 'channel_message') {
    const { channels, patterns } = channelSelection(d);
    if (channels.length) t.channels = channels;
    if (patterns.length) t.channelPatterns = patterns;
  }
  t.keywords = splitList(d.keywords);
  const patterns = PATTERN_EVENTS.has(event) ? (d.patterns || []).filter(p => String(p.pattern || '').trim()) : [];
  if (patterns.length) t.patterns = patterns.map(p => ({ field: p.field, pattern: String(p.pattern).trim(), ...(p.negate ? { negate: true } : {}) }));
  if (people && d.unanswered) t.unansweredMins = whole(d.unansweredMins, 'unansweredMins', 'Choose an unanswered wait time between 5 and 720 minutes (12 hours).');
  if (event === 'meeting_soon') t.beforeMins = whole(d.beforeMins, 'beforeMins', 'Choose a meeting lead time between 1 and 240 minutes.');
  if ((SCOPES[event] || []).some(([v]) => v && v === d.scope)) t.scope = d.scope;
  if (people && d.mentionOrName) t.mentionOrName = true;
  // Valid only on mail triggers (spec "Record shape"); omitted at the default.
  if (event === 'mail_from') {
    if (d.recipientFilter === 'to' || d.recipientFilter === 'to_or_cc') t.recipientFilter = d.recipientFilter;
    if (d.keywordScope === 'subject') t.keywordScope = d.keywordScope;
  }
  return t;
}

/** The draft's trigger family and event (null for a schedule or manual flow). */
function familyOf(d) {
  const family = FAMILIES.some(([f]) => f === d.family) ? d.family : 'schedule';
  return { family, event: eventOf({ ...d, family }) };
}

/**
 * The draft's write action and the post target it saves. Throws at `postTarget` when a thread
 * reply and a post are both set, or a post names no target.
 */
export function writeOf(d) {
  const { event } = familyOf(d);
  // One write action and one mode, as native has them: a post takes the place of a thread reply.
  const action = writeAction(d, !!event && MESSAGE_EVENTS.has(event));
  const thread = action === 'draft' || action === 'reply';
  const target = String(d.postTarget || '').trim();
  if (thread && target) throw invalidAt('postTarget', 'Reply in the thread or post to a chat or channel, not both.');
  if (action === 'post' && !target) throw invalidAt('postTarget', 'Name the chat or channel to post the result to.');
  return { action, thread, postTarget: action === 'post' ? target : '' };
}

/** The cost cap the editor's text names, or null; throws at `capUsd` for one that is not a number. */
export function capOf(d) {
  if (!d.cap) return null;
  const capUsd = Number(String(d.cap).replace(/^\$\s*/, '').replace(',', '.'));
  if (!Number.isFinite(capUsd)) throw invalidAt('capUsd', 'Enter the cost cap in US dollars, for example 0.50.');
  return capUsd;
}

/** The saved trigger; throws at its field for a number that is not one. */
export function triggerOf(d) {
  const { family, event } = familyOf(d);
  return family === 'manual' ? { kind: 'manual' } : family === 'schedule' ? scheduleTrigger(d) : eventTrigger(d, event);
}

/** The Read item's chats and channels, each once; throws at `read` past `CHATS_MAX` together. */
export function readChatsOf(d) {
  const chats = [...new Set((d.chats || []).map(String).filter(Boolean))];
  const channels = [...new Set((d.readChannels || []).map(String).filter(Boolean))];
  if (chats.length + channels.length > CHATS_MAX) throw invalidAt('read', `Choose at most ${CHATS_MAX} Teams chats and channels to read.`);
  return { chats, channels };
}

/**
 * What `automation_save` gets, exactly as native's `Automation` serialises it: only what the
 * trigger uses. A reply only for a message trigger, and then the triggering conversation is
 * always read (the reply answers it). Throws a sentence at its field for a number that is not
 * one; everything else the backend checks.
 */
export function toAutomation(d) {
  const description = String(d.describe || '').trim();
  const { family, event } = familyOf(d);
  const message = !!event && MESSAGE_EVENTS.has(event);
  const { action, thread, postTarget } = writeOf(d);
  const writeReplyMode = action === 'reply' || action === 'post' ? (d.replyMode === 'auto_confident' ? 'auto_confident' : 'ask_approval') : null;
  const capUsd = capOf(d);
  const trigger = triggerOf(d);
  const r = d.read || {};
  const extraRefDirs = (d.extraRefDirs || []).filter(Boolean);
  const knowledgeFolders = [...new Set((d.knowledgeFolders || []).map(String).filter(Boolean))];
  const { chats, channels: readChannels } = readChatsOf(d);
  const read = {
    calendarToday: !!r.calendarToday, calendarWeek: !!r.calendarWeek, calendarPrep: !!r.calendarPrep,
    needsReply: !!r.needsReply, waiting: !!r.waiting, overnightMessages: !!r.overnightMessages,
    triggerConversation: !!event && (!!r.triggerConversation || thread),
    mailFromSenderDays: message && r.senderMail ? positive(d.senderDays) || 7 : 0,
    commitmentsNotes: !!r.commitmentsNotes, tasksDue: !!r.tasksDue,
    tasksCompletedDays: r.tasksCompleted ? positive(d.completedDays) || 7 : 0,
    twinActivity: !!r.twinActivity, knowledgeVault: !!r.knowledgeVault,
    ...(extraRefDirs.length ? { extraRefDirs } : {}),
    ...(knowledgeFolders.length ? { knowledgeFolders } : {}),
    ...(chats.length ? { chats } : {}), ...(readChannels.length ? { channels: readChannels } : {}),
    ...(chats.length || readChannels.length ? { chatsDays: Math.min(7, positive(d.chatsDays) || 1) } : {}),
  };
  const dv = d.deliver || {};
  const deliver = {
    report: !!dv.report, today: !!dv.today, notify: !!dv.notify, draftReply: action === 'draft',
    ...(writeReplyMode ? { writeReplyMode } : {}), ...(postTarget ? { postTarget } : {}),
    createTasks: !!dv.report && !!dv.createTasks, stageVaultNote: !!dv.stageVaultNote,
  };
  const track = canTrack(d) && d.track ? trackOut(d.track) : null;
  // The relevance step, on a scheduled flow only; native checks it reads chats or channels.
  const relevance = relevanceOf(d)
    ? { description: String(d.relevanceDescription || '').trim(), ...(d.relevanceInboxFyi ? { inboxFyi: true } : {}), ...(d.relevanceTrack ? { trackNeedsAnswer: true } : {}) }
    : null;
  // Match by meaning, on a mail, chat or channel trigger only; native checks the lengths.
  const meaning = PATTERN_EVENTS.has(event) && d.meaningOn
    ? { description: String(d.meaningDescription || '').trim(), examples: (d.meaningExamples || []).map(x => String(x).trim()).filter(Boolean) }
    : null;
  // Native refuses the mention switch on a mail trigger.
  if (track && event === 'mail_from') delete track.mentionsAtOnce;
  return {
    id: d.id, name: d.name, enabled: d.enabled, ...(description ? { description } : {}), trigger, read,
    prompt: d.prompt, ai: { profile: d.profile || null, model: d.profile && d.model ? d.model : null }, capUsd,
    deliver, catchUp: family === 'schedule' && !!d.catchUp,
    ...(d.templateId ? { templateId: d.templateId } : {}), ...(d.category ? { category: d.category } : {}),
    // The Outcomes step's cards; adding one clears the report and reply fields (`withOutcomeAdded`).
    ...(Array.isArray(d.outcomes) && d.outcomes.length ? { outcomes: d.outcomes } : {}),
    // The Checks section's toggles (DESIGN item 9); native enforces at most 3, unique and only on an outcome workflow.
    ...(Array.isArray(d.checks) && d.checks.length ? { checks: d.checks.map(c => ({ plugin: c.plugin, id: c.id })) } : {}),
    // The library checks and saved sets; native allows them only on an outcome workflow.
    ...(Array.isArray(d.libraryChecks) && d.libraryChecks.length ? { libraryChecks: libraryOut(d.libraryChecks) } : {}),
    // The Track step, on a mail, chat or channel trigger only.
    ...(track ? { track } : {}),
    ...(meaning ? { meaning } : {}),
    ...(relevance ? { relevance } : {}),
    ...(family === 'schedule' && Array.isArray(d.briefing) ? { briefing: { sections: d.briefing.map(sectionOut) } } : {}),
  };
}

/** What `toAutomation` makes or, while a field cannot be converted, the parts the setup screen shows. */
export function setupRecord(d) {
  try {
    return toAutomation(d);
  } catch {
    const { event } = familyOf(d);
    return { id: d.id, name: d.name, enabled: d.enabled, trigger: event ? eventTrigger({ ...d, unanswered: false }, event) : {}, deliver: {}, ...(d.track ? { track: trackOut(d.track) } : {}) };
  }
}

// Sentences of `automation_save` validation, by the field they are about. The backend names the
// field (`err.field`); these anchored patterns are for an answer without one.
const ERROR_FIELDS = [
  [/^Add at least one sender|^".*" is not an email address|^".*" is longer than a name|^Teams messages carry names|^Use up to 50 senders/, 'auto-senders'],
  [/^Give the automation a name/, 'auto-name'],
  [/^Write the instructions|^Instructions can be up to/, 'auto-prompt'],
  [/^Choose at least one day|^Days run from/, 'auto-days'],
  [/^Enter the time as/, 'auto-time'],
  [/^Choose an interval between/, 'auto-every'],
  [/^Enter the end time as|^End time must be/, 'auto-window-end'],
  [/^Use up to 50 channels|^Choose at least one team for the channel name rule|^Enter the channel name text/, 'auto-channels'],
  [/^Use up to 20 keywords/, 'auto-keywords'],
  [/^Choose an unanswered wait time/, 'auto-unanswered'],
  [/^Choose a meeting lead time/, 'auto-before'],
  [/^Choose the trigger.s scope|^This trigger has no scope/, 'auto-scope'],
  [/^Only a message trigger can wait/, 'auto-mention'],
  [/^Choose daily, weekly, meeting, or custom/, 'auto-category'],
  [/^Reply drafts are only available|^Reply actions are only available|^Choose auto_confident|^Tasks are made from a report|^Choose a valid chat or channel target/, 'auto-deliver'],
  [/^Read the sender|^Read completed tasks|^Attach at most 20 (?:Knowledge and )?reference folders|^Choose at most 20 Teams chats|^Choose the Teams chats|^Read the chosen chats|^Choose at least one Teams chat|^Choose the Teams channels from the list/, 'auto-read'],
  [/^The cost cap|^Enter the cost cap/, 'auto-cap'],
];
/** The editor field a validation sentence is about, or null for the form as a whole. */
export function fieldForError(message) {
  const text = String(message || '');
  return ERROR_FIELDS.find(([pattern]) => pattern.test(text))?.[1] || null;
}

/** Field names native puts on validation errors, as editor ids. */
const FIELD_IDS = {
  name: 'auto-name', prompt: 'auto-prompt', days: 'auto-days', time: 'auto-time', everyMins: 'auto-every', windowEnd: 'auto-window-end',
  senders: 'auto-senders', channels: 'auto-channels', keywords: 'auto-keywords', unansweredMins: 'auto-unanswered', beforeMins: 'auto-before',
  scope: 'auto-scope', mentionOrName: 'auto-mention', category: 'auto-category', deliver: 'auto-deliver', read: 'auto-read', capUsd: 'auto-cap',
  postTarget: 'auto-post-target', checks: 'auto-step-check', outcomes: 'auto-step-outcomes', track: 'auto-step-track',
};
const TRACK_FIELD_IDS = {
  'track.limitMins': 'auto-track-limit', 'track.workingHours.days': 'auto-track-hours-days', 'track.workingHours.start': 'auto-track-hours-start',
  'track.workingHours.end': 'auto-track-hours-end', 'track.mentionsAtOnce': 'auto-track-mentions',
};
/** The editor id for a native field name; `outcomes.<i>` is that outcome's card. */
function fieldId(name) {
  const text = String(name || '');
  const outcome = /^outcomes\.(\d+)$/.exec(text);
  if (outcome) return `auto-outcome-${outcome[1]}`;
  const outcomeText = /^outcomes\[(\d+)\]\.(name|when|reply)$/.exec(text);
  if (outcomeText) return `auto-outcome-${outcomeText[1]}-${outcomeText[2]}`;
  // `trigger.channelPatterns[i].teams|text` is that name rule's card; `read.channels[i]` the Read item.
  const rule = /^trigger\.channelPatterns\[(\d+)\]/.exec(text);
  if (rule) return `auto-channel-rule-${rule[1]}`;
  const lib = /^libraryChecks\[(\d+)\]\.(\w+)$/.exec(text);
  if (lib) return `auto-lib-${lib[1]}-${lib[2] === 'id' ? 'name' : lib[2]}`;
  if (text === 'libraryChecks') return 'auto-step-check';
  const filter = /^trigger\.patterns\[(\d+)\]/.exec(text);
  if (filter) return `auto-pattern-${filter[1]}-text`;
  if (text === 'trigger.patterns') return 'auto-pattern-0-text';
  if (text === 'meaning') return 'auto-meaning-on';
  if (text === 'meaning.description') return 'auto-meaning-description';
  if (text === 'meaning.examples') return 'auto-meaning-example-0';
  const section = /^briefing\.sections\[(\d+)\]\.(id|title|source)$/.exec(text);
  if (section) return `auto-brief-${section[1]}-${section[2] === 'title' ? 'title' : 'source'}`;
  if (text === 'briefing' || text === 'briefing.sections') return 'auto-step-briefing';
  if (/^read\.\w+$/.test(text)) return 'auto-read';
  if (text === 'relevance') return 'auto-relevance-on';
  if (text === 'relevance.description') return 'auto-relevance-description';
  if (text === 'relevance.trackNeedsAnswer' || text === 'relevance.inboxFyi') return text === 'relevance.inboxFyi' ? 'auto-relevance-inbox' : 'auto-relevance-track';
  if (/^read\.channels/.test(text)) return 'auto-read';
  if (/^track(\.|$)/.test(text)) return TRACK_FIELD_IDS[text] || 'auto-step-track';
  return FIELD_IDS[name] || null;
}

/**
 * The editor's steps in order, When → Match → Read → Check → Decide → Outcomes → Briefing → Track
 * → Do, as `[{key, shown, fields, more}]`: only the steps the form holds, whether each shows, and
 * the editor ids of the fields it shows (`more`: those under More options). `ctx.ai` is the
 * `ai_status` answer, `ctx.editor` the editor state, `ctx.error` the fields problems are at (`marksOf`).
 */
export function editorLayout(draft, { ai = {}, editor = null, error = null } = {}) {
  const errorAt = marksOf(error).map(m => m.at);
  const family = FAMILIES.some(([f]) => f === draft.family) ? draft.family : 'schedule';
  const event = eventOf({ ...draft, family });
  const message = !!event && MESSAGE_EVENTS.has(event);
  const action = writeAction(draft, message);
  const outcomes = Array.isArray(draft.outcomes) ? draft.outcomes : [];
  const outcomesMode = outcomes.length > 0;
  const added = editor?.added instanceof Set ? editor.added : new Set();
  const flagged = id => unresolvedAt(editor, id).length > 0;
  const indexed = (list, id) => (list || []).map((_, i) => id(i));
  const when = [
    ...(family === 'schedule' ? ['auto-days', 'auto-time'] : []), ...(family === 'schedule' && draft.cadence === 'interval' ? ['auto-every', 'auto-window-end'] : []),
    ...(event === 'meeting_soon' ? ['auto-before'] : []), ...(SCOPES[event] ? ['auto-scope'] : []),
  ];
  const match = [
    ...(message ? ['auto-senders', 'auto-mention'] : []), ...(message && draft.unanswered ? ['auto-unanswered'] : []),
    ...(event === 'channel_message' ? ['auto-channels', ...indexed(draft.channelPatterns, i => `auto-channel-rule-${i}`)] : []), 'auto-keywords',
  ];
  const patternRowCount = (draft.patterns || []).length + ((draft.patterns || []).length < MAX_PATTERNS ? 1 : 0);
  const matchMore = PATTERN_EVENTS.has(event) ? [
    ...Array.from({ length: patternRowCount }, (_, i) => `auto-pattern-${i}-text`), 'auto-meaning-on',
    ...(draft.meaningOn ? ['auto-meaning-description', ...Array.from({ length: MEANING_EXAMPLES }, (_, i) => `auto-meaning-example-${i}`)] : []),
  ] : [];
  const readMore = family === 'schedule' ? ['auto-relevance-on', ...(relevanceOf(draft) ? ['auto-relevance-description', 'auto-relevance-inbox', 'auto-relevance-track'] : [])] : [];
  const readFields = ['auto-read'];
  const replying = action === 'draft' || action === 'reply';
  const readInUse = READ_KEYS.some(key => draft.read?.[key]) || (draft.chats || []).length > 0 || (draft.readChannels || []).length > 0 || (draft.extraRefDirs || []).length > 0
    || (draft.knowledgeFolders || []).length > 0 || replying || draft.templateId === 'chats-digest' || added.has('read')
    || [...readFields, ...readMore].some(id => errorAt.includes(id)) || flagged('auto-step-read');
  const checked = (draft.checks || []).length > 0 || (draft.libraryChecks || []).length > 0;
  const checkInUse = checked || added.has('check') || errorAt.includes('auto-step-check') || flagged('auto-step-check');
  const outcomesShown = outcomesMode || added.has('outcomes') || flagged('auto-step-outcomes');
  const trackable = canTrack(draft);
  const track = draft.track || (trackable && added.has('track') ? defaultTrack() : null);
  const briefing = Array.isArray(draft.briefing) ? draft.briefing : null;
  const instructions = ['auto-prompt', ...(capOff(draft, ai) ? [] : ['auto-cap'])];
  const claudeMore = ['auto-profile', 'auto-model'];
  return [
    { key: 'when', shown: true, fields: when, more: family === 'schedule' ? ['auto-catchup'] : [] },
    { key: 'match', shown: !!event, fields: match, more: matchMore },
    { key: 'read', shown: readInUse, fields: readFields, more: readMore },
    checkInUse && { key: 'check', shown: true, fields: [...(checked ? ['auto-step-check'] : []), ...(outcomesMode ? (draft.libraryChecks || []).flatMap((_, i) => ['name', 'pattern', 'set'].map(part => `auto-lib-${i}-${part}`)) : [])], more: [] },
    outcomesMode && { key: 'decide', shown: true, fields: instructions, more: claudeMore },
    outcomesShown && { key: 'outcomes', shown: true, fields: ['auto-step-outcomes', ...outcomes.flatMap((_, i) => [`auto-outcome-${i}`, ...['name', 'when', 'reply', 'task'].map(part => `auto-outcome-${i}-${part}`)])], more: indexed(outcomes, i => `auto-outcome-${i}-send`) },
    briefing && { key: 'briefing', shown: family === 'schedule', fields: ['auto-step-briefing', ...briefing.flatMap((_, i) => [`auto-brief-${i}-title`, `auto-brief-${i}-source`])], more: [] },
    track && {
      key: 'track', shown: trackable,
      fields: ['auto-step-track', 'auto-track-limit', ...indexed(track.stages, i => `auto-track-stage-${i}-label`), ...(TRACK_EVENTS.has(event) && event !== 'mail_from' ? ['auto-track-mentions'] : [])],
      more: ['auto-track-hours-own', ...(track.workingHours ? ['auto-track-hours-days', 'auto-track-hours-start', 'auto-track-hours-end'] : [])],
    },
    {
      key: 'do', shown: true,
      fields: [...(outcomesMode ? [] : instructions), 'auto-deliver', ...(draft.deliver?.report ? ['auto-category'] : []), ...(action === 'post' ? ['auto-post-target'] : [])],
      more: outcomesMode ? [] : claudeMore,
    },
  ].filter(Boolean);
}

/** The step a problem (`{field, target?}`) sits in, 'name' for the name, or null for the form as a whole. */
export function problemStep(problem, layout) {
  for (const id of [problem?.target, fieldId(problem?.field)].filter(Boolean)) {
    const step = layout.find(s => s.fields.includes(id) || s.more.includes(id));
    if (step) return step.key;
  }
  const root = String(problem?.field || '').split(/[.[]/)[0];
  return { name: 'name', track: 'track', outcomes: 'outcomes', briefing: 'briefing', libraryChecks: 'check', checks: 'check', read: 'read' }[root] || null;
}

/** The steps in the order the editor lays them out (`editorLayout`), for the nearest-step fallback. */
const STEP_KEYS = ['when', 'match', 'read', 'check', 'decide', 'outcomes', 'briefing', 'track', 'do'];

// The More options fields that count as "set" (AC4); the ones a switch reveals don't count again.
const MORE_SET = {
  'auto-catchup': d => !!d.catchUp,
  'auto-profile': d => !!d.profile,
  'auto-model': d => !!d.profile && !!d.model,
  'auto-meaning-on': d => !!d.meaningOn,
  'auto-relevance-on': d => !!d.relevanceOn,
  'auto-track-hours-own': d => !!d.track?.workingHours,
};
function moreSet(draft, id) {
  const pattern = /^auto-pattern-(\d+)-text$/.exec(id);
  if (pattern) return !!String(draft.patterns?.[Number(pattern[1])]?.pattern || '').trim();
  return !!MORE_SET[id]?.(draft);
}

/**
 * A step's More options (AC4): a `<details>` closed unless `editor.openMore` holds `key`, its
 * summary "More options · <n> set", counting the step's `more` fields (`editorLayout`) that are
 * set, or `summary` in its place.
 */
function moreSection(key, inner, { draft, layout = [], editor, summary = null }) {
  const n = (layout.find(s => s.key === key)?.more || []).filter(id => moreSet(draft, id)).length;
  const open = editor?.openMore instanceof Set && editor.openMore.has(key);
  return `<details class="ws-auto-more" data-more="${e(key)}"${open ? ' open' : ''}>
      <summary class="ws-auto-more-summary">${icon('chevron-right')}<span>More options · ${e(summary ?? (n ? `${n} set` : 'none set'))}</span></summary>
      <div class="ws-auto-more-body">${inner}</div>
    </details>`;
}

/** Why "Send automatically" is refused for the whole workflow (native's validate), '' when it is not. */
function autoBlockOf(draft, mail) {
  if (!mail) return 'outcome replies are mail only';
  if ((draft.readChannels || []).length || (draft.channelPatterns || []).length) return 'this workflow involves Teams channels';
  if (draft.read?.knowledgeVault || (draft.extraRefDirs || []).some(Boolean) || (draft.knowledgeFolders || []).some(Boolean)) return 'this workflow reads your knowledge vault, Knowledge folders or extra folders';
  return '';
}

/**
 * "When sending replies" (AC6), derived from the outcomes' own `sendMode` (nothing is stored for
 * the workflow): `ask_approval` or `auto_confident` when every outcome that sends agrees, `mixed`
 * when they differ. An outcome that approves a request always waits and is left out.
 * `autoBlocked` is the reason the workflow rules out sending automatically, when it does.
 */
export function sendingSetting(draft) {
  const family = FAMILIES.some(([f]) => f === draft.family) ? draft.family : 'schedule';
  const autoBlocked = autoBlockOf(draft, eventOf({ ...draft, family }) === 'mail_from');
  const modes = new Set((Array.isArray(draft.outcomes) ? draft.outcomes : []).filter(o => !o?.approvesRequest).map(o => (o?.sendMode === 'auto_confident' ? 'auto_confident' : 'ask_approval')));
  const value = modes.size > 1 ? 'mixed' : modes.has('auto_confident') ? 'auto_confident' : 'ask_approval';
  return autoBlocked ? { value, autoBlocked } : { value };
}

/** The setting under the outcomes: Ask me first / Send automatically, and Mixed (never pickable) when they differ. */
function sendingField(draft) {
  const { value, autoBlocked } = sendingSetting(draft);
  const approving = (draft.outcomes || []).filter(o => o?.approvesRequest).map(o => `“${o.name || 'New outcome'}”`);
  const approvals = !approving.length ? ''
    : approving.length === 1 ? ` ${approving[0]} approves a request, so it always waits for you and doesn’t count here.`
    : ` ${approving.join(', ')} approve requests, so they always wait for you and don’t count here.`;
  const option = (v, label, disabled = false) => `<option value="${v}"${v === value ? ' selected' : ''}${disabled ? ' disabled' : ''}>${e(label)}</option>`;
  const control = `<span class="ws-select-wrap"><select class="ws-select" id="auto-sending" data-action="automation-sending">${option('ask_approval', 'Ask me first')}${option('auto_confident', autoBlocked ? `Send automatically: off, ${autoBlocked}` : 'Send automatically', !!autoBlocked)}${value === 'mixed' ? option('mixed', 'Mixed: set per outcome', true) : ''}</select>${icon('chevron-down', 'ws-select-caret')}</span>`;
  const hint = autoBlocked ? `Send automatically is off: ${autoBlocked}, so replies always wait for you.`
    : value === 'mixed' ? 'Your outcomes are set differently. Each one’s choice is under its More options; picking one here sets them all.'
    : value === 'auto_confident' ? 'Replies go out on their own when Claude is sure.'
    : 'Every reply waits in Replies until you approve it.';
  return `<div class="ws-auto-sending">${field('When sending replies', control, hint + approvals)}</div>`;
}

/**
 * The step the panel shows: `editor.selected` while it is 'describe' or a shown step, the first
 * shown step when nothing is chosen, and else (a kind change, a step taken away or a Build hid
 * it) the nearest shown step in layout order, the earlier one on a tie.
 */
export function selectedStep(editor, layout) {
  const shown = layout.filter(s => s.shown).map(s => s.key);
  const want = editor?.selected;
  if (want === 'describe' || shown.includes(want)) return want;
  const at = STEP_KEYS.indexOf(want);
  if (at < 0) return shown[0];
  const distance = key => Math.abs(STEP_KEYS.indexOf(key) - at);
  return shown.reduce((best, key) => (distance(key) < distance(best) ? key : best), shown[0]);
}

/** Whether the editor shows the field `id` for this draft (a hidden or disabled one can't hold an error). */
export function fieldShown(draft, id, ai = {}) {
  return id === 'auto-name' || editorLayout(draft, { ai, error: { field: id } }).some(s => s.shown && (s.fields.includes(id) || s.more.includes(id)));
}

/** Where to show a save error: `{field, message}` at a visible field, or null for the dialog's own error line. */
export function errorTarget(err, draft, ai = {}) {
  if (err?.code && err.code !== 'validation') return null;
  const field = fieldId(err?.field) || fieldForError(err?.message);
  return field && fieldShown(draft, field, ai) ? { field, message: err.message } : null;
}

/**
 * A save the core refused, as a problem of the workflow: its text as sent, `target` the shown
 * field it is at (none: the footer lists it). Null when it is not a refusal of the workflow.
 */
export function coreProblem(err, draft, ai = {}) {
  if (err?.code !== 'validation') return null;
  const target = errorTarget(err, draft, ai)?.field;
  return { field: err.field ?? null, ...(target ? { target } : {}), message: err.message, source: 'core' };
}

/**
 * Where each problem shows, in the order Go to next problem visits them: `at` the shown field
 * (null: none, the footer lists it) and `step` the step it is in ('name' for the header's name).
 * The name comes first, then the steps in layout order, then the problems with no field.
 */
export function placeProblems(problems, draft, { ai = {}, editor = null } = {}) {
  const ids = p => [p.target, fieldId(p.field)].filter(Boolean);
  const layout = editorLayout(draft, { ai, editor, error: problems.flatMap(p => ids(p).map(at => ({ at }))) });
  const stepOf = id => layout.find(s => s.shown && (s.fields.includes(id) || s.more.includes(id)));
  const placed = problems.map(p => {
    const at = ids(p).find(id => id === 'auto-name' || stepOf(id)) || null;
    return { ...p, at, step: at === 'auto-name' ? 'name' : at ? stepOf(at).key : null };
  });
  const rank = p => (p.step === 'name' ? -1 : p.step ? layout.findIndex(s => s.key === p.step) : layout.length);
  return placed.map((p, i) => [p, i]).sort(([a, i], [b, j]) => rank(a) - rank(b) || i - j).map(([p]) => p);
}

/** Problems' marks as `{at, step, message, source}`: placed problems, or one `{field, message}` at an editor id. */
function marksOf(error) {
  return [error].flat().filter(Boolean).map(m => ('at' in m ? m : { ...m, at: m.field })).filter(m => m.at);
}

const problemCount = n => `${n} problem${n === 1 ? '' : 's'}`;

/**
 * The footer's problem parts: `status` ("<n> problems to fix", Go to next problem and a line for
 * each problem no field holds; else "Nothing is saved until you save.") and `note` ("Fix <n>
 * problems to save", once a Save was `attempted`).
 */
export function editorFooterStatus(problems, { attempted = false } = {}) {
  const n = problems.length;
  if (!n) return { status: '<span class="ws-muted ws-hint">Nothing is saved until you save.</span>', note: '' };
  const lines = problems.filter(p => !p.at).map(p => `<p class="ws-auto-foot-line">${e(p.message)}</p>`).join('');
  return {
    status: `<span class="ws-auto-foot-count" role="status">${icon('alert')}<span>${problemCount(n)} to fix</span></span>${button('Go to next problem', { action: 'automation-next-problem', iconName: 'chevron-down', size: 'sm' })}${lines}`,
    note: attempted ? `<span class="ws-auto-save-note">${icon('alert')}<span>Fix ${problemCount(n)} to save</span></span>` : '',
  };
}

/** The inside of a rail option: its number, its title and, with problems, the first one and their count. */
function railInner(num, title, marks = []) {
  const n = marks.length;
  return `<span class="ws-auto-rail-num">${num}</span><span class="ws-auto-rail-title">${title}${n ? `<small class="ws-auto-rail-problem">${e(marks[0].rail ?? marks[0].message)}</small>` : ''}</span>${n ? `<span class="ws-auto-rail-count" aria-hidden="true">${n}</span><span class="ws-sr">, ${problemCount(n)} to fix</span>` : ''}`;
}

/** A mail or Teams trigger still without senders (the SLA and draft-reply templates start so). */
export const needsSenders = draft => FROM_PEOPLE.has(eventOf(draft)) && !String(draft.senders || '').trim();

const PROFILE_STATE = { not_installed: 'not installed', too_old: 'update needed', needs_login: 'sign in needed', not_configured: 'not set up', error: 'unavailable', checking: 'checking' };

/** The profile a run would use: the automation's own, else the Automations route, else the default. */
function effectiveProfile(draft, ai) {
  return draft.profile || ai?.settings?.routes?.automation?.profile || ai?.settings?.defaultProfile || '';
}
/** The cost cap only applies to CodeMie: off when the run is known to use Claude Code. */
function capOff(draft, ai) {
  const profile = effectiveProfile(draft, ai);
  return !!profile && !profile.startsWith('codemie:');
}

/**
 * The Claude a step runs on: the cost cap, then the profile and model under More options (`more`,
 * the step's `moreSection`). A model left on the default reads "Same as default (<model>)", or the
 * profile's name when its model is not known (AC5).
 */
function aiSection(draft, ai, errorAt, more = inner => inner) {
  const profiles = ai?.profiles || [];
  const route = ai?.settings?.routes?.automation || {};
  const routeProfile = route.profile || ai?.settings?.defaultProfile || '';
  // Short enough for the half-width select: "Claude Code" or the CodeMie profile, "CodeMie · prod".
  const shortName = id => (!id ? 'chosen on first use' : id.startsWith('codemie:') ? providerLabel(id, profiles) : profileName(id));
  const sameAs = (id, model) => `Same as default (${model || profiles.find(p => p.id === id)?.defaultModel || shortName(id)})`;
  const options = [['', `Default · ${shortName(routeProfile)}`], ...profiles.map(p => [p.id, p.state === 'ready' || !PROFILE_STATE[p.state] ? p.label : `${p.label} (${PROFILE_STATE[p.state]})`])];
  if (draft.profile && !profiles.some(p => p.id === draft.profile)) options.push([draft.profile, `${draft.profile} (not found)`]);
  const chosen = profiles.find(p => p.id === draft.profile);
  let models = [['', sameAs(routeProfile, route.model)]];
  if (draft.profile) {
    models = [['', sameAs(draft.profile)], ...(chosen?.models || []).filter(m => m.id).map(m => [m.id, m.label])];
    if (draft.model && !models.some(([id]) => id === draft.model)) models.push([draft.model, draft.model]);
  }
  const effective = effectiveProfile(draft, ai);
  const off = capOff(draft, ai);
  const capHint = effective.startsWith('codemie:')
    ? 'Stops a run that would cost more, in US dollars. CodeMie passes it to Claude as --max-budget-usd.'
    : off ? 'Applies to CodeMie profiles only; Claude Code ignores it, so it is off. A cap you set is kept.' : 'Applies to CodeMie profiles only.';
  return `<fieldset class="ws-auto-section"><legend>Claude</legend>
    ${off ? `<input type="hidden" name="auto-cap" value="${e(draft.cap)}">` : ''}
    ${errorField('Cost cap per run (optional)', textInput({ id: 'auto-cap', name: off ? undefined : 'auto-cap', value: draft.cap, inputmode: 'decimal', placeholder: off ? 'Not used' : 'No cap', autocomplete: 'off', disabled: off, ...invalid('auto-cap', errorAt) }), capHint, 'auto-cap', errorAt)}
    ${more(`<div class="ws-form-row">
      ${field('Profile', select(options, draft.profile, { id: 'auto-profile', name: 'auto-profile', 'data-action': 'automation-form' }))}
      ${field('Model', select(models, draft.profile ? draft.model : '', { id: 'auto-model', name: 'auto-model', disabled: !draft.profile }))}
    </div>`)}
  </fieldset>`;
}

const marksAt = (id, errorAt) => marksOf(errorAt).filter(m => m.at === id);
const invalid = (id, errorAt) => (marksAt(id, errorAt).length ? { 'aria-invalid': 'true', 'aria-describedby': `${id}-error` } : {});
/** The sentences of the problems at `id` under its field; the editor's own are marked Required. */
export function fieldErrorHtml(id, marks) {
  if (!marks.length) return '';
  const required = marks.some(m => m.source !== 'core') ? ' <span class="ws-field-required">Required</span>' : '';
  // No alert of its own: the field names it (aria-describedby), and the footer's count is the live region.
  return `<p class="ws-field-error" id="${id}-error" data-error-for="${id}">${marks.map(m => e(m.message)).join(' ')}${required}</p>`;
}
const errorText = (id, errorAt) => fieldErrorHtml(id, marksAt(id, errorAt));
function errorField(label, control, hint, id, errorAt) {
  return `<div class="ws-field-wrap">${field(label, control, hint)}${errorText(id, errorAt)}</div>`;
}
/** A block of the form kept (hidden) when it doesn't apply, so switching back keeps its values. */
const shownIf = (on, html, className = '') => `<div${className ? ` class="${className}"` : ''}${on ? '' : ' hidden'}>${html}</div>`;
/** Minutes as options, with the current value when it is not one of them. */
const minuteOptions = (values, current) => {
  const list = values.map(m => [String(m), minutes(m)]);
  if (current && !list.some(([v]) => v === String(current))) list.push([String(current), Number.isFinite(Number(current)) ? minutes(Number(current)) : String(current)]);
  return list;
};

/** A switch with a one-line explanation under it. */
function switchRow({ name, value, data, checked, label, hint, action, id }) {
  const attrs = { value };
  if (data) attrs[data[0]] = data[1];
  return `<div class="ws-auto-switch">${toggle({ name, id, checked, action, label, attrs })}${hint ? `<small>${e(hint)}</small>` : ''}</div>`;
}

const READ_KEYS = ['calendarToday', 'calendarWeek', 'calendarPrep', 'needsReply', 'waiting', 'overnightMessages', 'triggerConversation', 'senderMail', 'commitmentsNotes', 'tasksDue', 'tasksCompleted', 'twinActivity', 'knowledgeVault'];
const READS = {
  triggerConversation: ['The message that started it', 'And the conversation it belongs to, up to the newest 12 messages.'],
  meeting: ['The meeting', 'Its title, time, place and attendees.'],
  task: ['The overdue task', 'Its text, owner and due date.'],
  senderMail: ['The sender’s mail from the last 7 days', 'Other Outlook messages from the same person.'],
  calendarToday: ['Today’s calendar', 'Your meetings today with times and places. Private events show only as busy.'],
  calendarWeek: ['This week’s calendar', 'Your meetings for the rest of the week.'],
  calendarPrep: ['Meeting prep', 'Who attends your next meetings and your recent threads with them.'],
  needsReply: ['Needs your reply', 'Outlook and Teams messages waiting for your answer.'],
  waiting: ['Waiting on others', 'Threads where you wait for someone’s answer.'],
  overnightMessages: ['Missed and overnight messages', 'Chats, channels and mail that arrived while you were away.'],
  commitmentsNotes: ['My commitments and notes', 'Open commitments and your notes from Today.'],
  tasksDue: ['Tasks due', 'Open tasks that are due or overdue.'],
  tasksCompleted: ['Tasks completed this week', 'What you finished in the last 7 days, for wins and retros.'],
  twinActivity: ['What your Twin did', 'Replies it sent, held and prevented in the period.'],
  knowledgeVault: ['Knowledge vault or reply skill', 'Your vault’s index and notes, or the reply skill’s context cards.'],
};

const CHAT_TYPE = { oneOnOne: '1:1', group: 'Group', meeting: 'Meeting chat' };
export const CHATS_MAX = 20;
const CHAT_DAYS = [['1', 'Last 24 hours'], ['2', 'Last 2 days'], ['3', 'Last 3 days'], ['7', 'Last 7 days']];

/**
 * "Teams chats I choose": the chats to read in full for a period, ticked in a list of the chats
 * Connect knows (`chats`, from `namedChats`), chosen ones first, with a box to find one. A chosen
 * chat no longer listed stays, named as such, so it can be unticked. Without a list (not signed
 * in) it says how to get one.
 */
const chatPickerShown = (draft, chats) => (Array.isArray(chats) && chats.length > 0) || (draft.chats || []).length > 0;
// ---------------------------------------------------------------- Knowledge folders

/**
 * The Knowledge folder picks (`read.knowledgeFolders`) from the folders enabled Knowledge plugins
 * grant (`knowledge.folders`, canonical, from `skill_pack_status.discoveredVaults`). A saved vault
 * read (`knowledgeVault`) whose Twin vault (`knowledge.vault`, canonical) is one of them shows as
 * that pick; otherwise it is the old vault, still read, and never offered again.
 */
function knowledgePicks(draft, knowledge) {
  const picks = [...new Set((draft.knowledgeFolders || []).map(String).filter(Boolean))];
  const folders = (knowledge?.folders || []).map(String).filter(Boolean);
  const vault = String(knowledge?.vault || '');
  const matched = !!draft.read?.knowledgeVault && !!vault && folders.includes(vault);
  if (matched && !picks.includes(vault)) picks.push(vault);
  return { picks, folders, oldVault: !!draft.read?.knowledgeVault && !matched };
}

function knowledgeRead(draft, knowledge, shown) {
  const { picks, folders, oldVault } = knowledgePicks(draft, knowledge);
  const rows = [...folders, ...picks.filter(p => !folders.includes(p))];
  const box = p => checkbox({ name: 'auto-knowledge-folder', value: p, label: p, checked: picks.includes(p),
    hint: folders.includes(p) || !knowledge ? '' : 'This folder is no longer granted: runs skip it.', attrs: { 'data-knowledge-folder': p } });
  const vaultBox = oldVault ? checkbox({ name: 'auto-read', value: 'knowledgeVault', label: 'Old Knowledge vault or reply skill (still in use)', checked: true,
    hint: 'This flow still reads the vault it was saved with, which no Knowledge folder matches. Untick it to stop; it can’t be chosen again.', attrs: { 'data-read': 'knowledgeVault' } }) : '';
  // Hidden, the boxes stay in the form, so switching back keeps what was saved.
  if (!shown) return [...rows.filter(p => picks.includes(p)).map(box), vaultBox].filter(Boolean).map(b => `<div hidden>${b}</div>`).join('');
  const none = knowledge && !rows.length ? `<p class="ws-muted ws-hint">${icon('info')}<span>No Knowledge plugin grants a folder yet.</span></p>` : '';
  if (!rows.length && !vaultBox && !none) return '';
  return `<div class="ws-auto-knowledge" id="auto-knowledge">
      <span class="ws-field-label" id="auto-knowledge-label">Knowledge</span>
      <p class="ws-muted ws-hint">Folders your Knowledge plugins grant, read only. The first one you pick is the run’s folder.</p>
      <div class="ws-auto-reads" role="group" aria-labelledby="auto-knowledge-label">${rows.map(box).join('')}${vaultBox}</div>
      ${none}
    </div>`;
}

function chatPicker(draft, chats) {
  const chosen = draft.chats || [];
  const known = Array.isArray(chats) ? chats : [];
  if (!chatPickerShown(draft, chats)) {
    return `<div class="ws-auto-chats" id="auto-chats"><span class="ws-field-label">Teams chats I choose</span><p class="ws-muted ws-hint">${icon('info')}<span>Sign in to Microsoft 365 with Teams chats on to choose chats to read in full.</span></p></div>`;
  }
  const byId = new Map(known.map(x => [x.id, x]));
  const rows = [...chosen.map(id => byId.get(id) || { id, label: 'A chat no longer in your list', type: '' }), ...known.filter(x => !chosen.includes(x.id))];
  const row = x => {
    const on = chosen.includes(x.id);
    return `<label class="ws-auto-chat" data-filter-text="${e(x.label.toLowerCase())}"><input type="checkbox" name="auto-chat" value="${e(x.id)}"${on ? ' checked' : ''}><span>${e(x.label)}</span>${x.type ? `<small class="ws-muted">${e(CHAT_TYPE[x.type] || '')}</small>` : ''}</label>`;
  };
  const days = CHAT_DAYS.some(([v]) => v === String(draft.chatsDays)) ? String(draft.chatsDays) : '1';
  return `<div class="ws-auto-chats" id="auto-chats">
    <div class="ws-auto-label-row"><span class="ws-field-label" id="auto-chats-label">Teams chats I choose</span><span class="ws-muted ws-hint" data-chats-count>${chosen.length ? `${chosen.length} chosen` : 'None chosen'}</span></div>
    <p class="ws-muted ws-hint">Every message of the period, read from Microsoft when it runs, with links, pictures and file names marked. Up to ${CHATS_MAX} chats.</p>
    <div class="ws-form-row">
      ${field('Find a chat', textInput({ type: 'search', id: 'auto-chats-find', 'data-filter-list': 'auto-chats', placeholder: 'Name or topic', autocomplete: 'off', 'aria-controls': 'auto-chats-list' }))}
      ${field('Period', select(CHAT_DAYS, days, { id: 'auto-chats-days', name: 'auto-chats-days' }))}
    </div>
    <div class="ws-auto-chat-list" id="auto-chats-list" role="group" aria-labelledby="auto-chats-label">${rows.map(row).join('')}</div>
  </div>`;
}

// ---------------------------------------------------------------- Teams channels

/** The refresh (or first load) of the channel list, and a failed one's sentence with its access button. */
function channelRefresh(ctx) {
  const label = ctx.loading ? 'Loading channels…' : ctx.catalog.length ? 'Refresh list' : 'Load my channels';
  // Channels never turned on: offer access, as the rule dialog does when its list is refused.
  const offer = ctx.off && !ctx.error ? errorNote({ message: 'Teams channels aren\'t turned on yet. Allow channel access, then load your channels.', consent: 'channels' }) : '';
  return `<div class="ws-auto-label-row">${button(label, { action: 'automation-channels-refresh', iconName: 'refresh', size: 'sm', variant: 'ghost', disabled: !!ctx.loading })}</div>${errorNote(ctx.error)}${offer}`;
}

/**
 * Said when Microsoft refused channel access: channel flows can't run, and saving removes what is
 * named in `names` (picks and rules). Without `names` (the rule dialog) it only says so.
 */
function refusedNotice(refused, names = []) {
  if (!refused) return '';
  const list = names.length ? `<p>Saving removes:</p><ul>${names.map(n => `<li>${e(n)}</li>`).join('')}</ul>` : '';
  return `<div class="ws-auto2-error ws-draft-error ws-draft-tone-warning" role="alert" data-refused-notice>${icon('alert')}<div><p><strong>Channel flows can't run here</strong></p><p>Microsoft refused access to Teams channels for this account.</p>${list}</div></div>`;
}

/** A name rule as the refusal notice names it. */
const ruleName = p => `${(PATTERN_MATCHES.find(([v]) => v === p.match) || [])[1] || 'Name matches'} “${p.text}”`;

/** One ticked-or-not channel row of a pick list (`name`), with `label` and an optional note. */
function channelRow(name, id, label, on, note = '') {
  return `<label class="ws-auto-chat" data-filter-text="${e(label.toLowerCase())}"><input type="checkbox" name="${name}" value="${e(id)}"${on ? ' checked' : ''}><span>${e(label)}</span>${note ? `<small class="ws-muted">${e(note)}</small>` : ''}</label>`;
}

/**
 * A trigger's saved plain names that the catalog doesn't resolve (several teams have the name, or
 * none): the editor shows each as an "is" rule that asks for teams.
 */
function unresolvedNames(draft, catalog) {
  const entries = listOfDraft(draft.channels).map(x => x.replace(/^channel:/, '').trim());
  const picks = exactPicks(entries);
  return entries.filter(x => x && !x.includes(':') && !isTeamEntry(x, catalog) && !titledChannels(x, catalog).length && !plainNameChannel(x, catalog, picks));
}

/** The draft's name rules as the editor shows them: its own, then its unresolved saved names. */
function shownRules(draft, catalog) {
  return [...(draft.channelPatterns || []), ...unresolvedNames(draft, catalog).map(name => ({ teams: [], match: 'is', text: name, legacy: name }))];
}

/** The channels the cap leaves out with this draft's trigger in place of its saved one (as if on). */
function draftOverCap(draft, ctx) {
  const patterns = (draft.channelPatterns || []).filter(p => (p.teams || []).length && String(p.text || '').trim());
  const mine = { id: draft.id, enabled: true, trigger: { kind: 'event', channels: listOfDraft(draft.channels), channelPatterns: patterns } };
  const saved = ctx.automations || [];
  const all = draft.id && saved.some(a => a.id === draft.id) ? saved.map(a => (a.id === draft.id ? mine : a)) : [...saved, mine];
  return new Set(overCapChannels(all, ctx.catalog, { pinned: ctx.pinned || [] }));
}

/** What name rule `rule` matches in the catalog, under it: the channels, those the cap leaves out marked. */
export function channelRulePreview(rule, ctx, overCap = new Set()) {
  if (!(rule.teams || []).length) {
    return rule.legacy
      ? `<p class="ws-muted ws-hint">${icon('info')}<span>“${e(rule.legacy)}” was saved as a channel name that ${ctx.catalog.length ? 'several teams have, or none' : 'Connect can’t find yet'}. Choose the teams to look in.</span></p>`
      : `<p class="ws-muted ws-hint">Choose the teams to look in.</p>`;
  }
  if (!String(rule.text || '').trim()) return '<p class="ws-muted ws-hint">Type the text to match.</p>';
  const matches = patternMatches(rule, ctx.catalog);
  if (!matches.length) return '<p class="ws-muted ws-hint">No channel matches yet</p>';
  const item = c => {
    const out = overCap.has(`${c.teamId}:${c.channelId}`);
    return `<li${out ? ' data-over-cap' : ''}>${e(c.label)}${out ? `<small class="ws-muted"> left out: over the ${RULE_CHANNELS_MAX}-channel limit</small>` : ''}</li>`;
  };
  return `<ul class="ws-auto-rule-matches">${matches.map(item).join('')}</ul>`;
}

/** The preview of the `index`th name rule of `draft`, for the controller to redraw while its text is typed. */
export function channelRulePreviewAt(draft, index, channels) {
  const ctx = { catalog: [], automations: [], pinned: [], ...(channels || {}) };
  const rule = shownRules(draft, ctx.catalog)[index];
  return rule ? channelRulePreview(rule, ctx, draftOverCap(draft, ctx)) : '';
}

/** One name rule's card: the teams to look in, how the name matches, its text and what it matches now. */
/** Pattern filter rows: each saved filter, then one blank row for the next (up to the cap). */
function patternRows(draft, error) {
  const rows = [...(draft.patterns || [])];
  if (rows.length < MAX_PATTERNS) rows.push({ field: 'subject', pattern: '', negate: false });
  const row = (p, i) => `<div class="ws-form-row ws-auto-pattern">
      ${select(PATTERN_FIELDS, p.field, { id: `auto-pattern-${i}-field`, name: `auto-pattern-${i}-field`, 'aria-label': 'Filter part' })}
      ${errorField('Pattern (regular expression)', textInput({ id: `auto-pattern-${i}-text`, name: `auto-pattern-${i}-text`, value: p.pattern, placeholder: 'invoice \\d+', autocomplete: 'off', ...invalid(`auto-pattern-${i}-text`, error) }), '', `auto-pattern-${i}-text`, error)}
      ${switchRow({ name: `auto-pattern-${i}-negate`, id: `auto-pattern-${i}-negate`, checked: !!p.negate, label: 'Does not match', hint: 'Passes only when the pattern is absent.' })}
    </div>`;
  return `<div class="ws-field-wrap"><span class="ws-field-label">Pattern filters (optional)</span>
    <p class="ws-muted ws-hint">Every filter and the words above must hold. Case is ignored; no AI cost.</p>
    ${rows.map(row).join('')}</div>`;
}

/** The relevance step's switch (scheduled flows, off by default): what matters, the Inbox mark and tracking. */
function relevanceRows(draft, error) {
  const on = !!draft.relevanceOn;
  return `<div class="ws-field-wrap ws-auto-relevance">
    ${switchRow({ name: 'auto-relevance-on', id: 'auto-relevance-on', checked: on, action: 'automation-form', label: 'Keep only what matters', hint: 'Claude keeps the posts of the chosen chats and channels that match what you describe, and Connect lists their links first. No link is opened.' })}${errorText('auto-relevance-on', error)}
    ${shownIf(on, `${errorField('What matters', textArea(draft.relevanceDescription || '', { id: 'auto-relevance-description', name: 'auto-relevance-description', rows: 3, maxlength: 1000, placeholder: 'New model releases, benchmarks and questions about our evaluation', ...invalid('auto-relevance-description', error) }), 'Up to 1,000 characters.', 'auto-relevance-description', error)}
      ${switchRow({ name: 'auto-relevance-inbox', id: 'auto-relevance-inbox', checked: !!draft.relevanceInboxFyi, label: 'Also show in the Inbox', hint: 'Kept posts that synced show as FYI, tagged with this flow.' })}
      ${switchRow({ name: 'auto-relevance-track', id: 'auto-relevance-track', checked: !!draft.relevanceTrack, label: 'Track posts that need an answer', hint: 'Each kept post that asks you something opens a tracked item. Add the Track step for its stages.' })}${errorText('auto-relevance-track', error)}`)}
  </div>`;
}

/** The "Match by meaning" switch (off by default) with its description and up to 5 examples. */
function meaningRows(draft, error) {
  const examples = Array.from({ length: MEANING_EXAMPLES }, (_, i) => draft.meaningExamples?.[i] || '');
  return `<div class="ws-field-wrap ws-auto-meaning">
    ${switchRow({ name: 'auto-meaning-on', id: 'auto-meaning-on', checked: !!draft.meaningOn, action: 'automation-form', label: 'Match by meaning', hint: 'After the filters above, the cheapest Claude model checks each message against what you describe. Up to 100 checks an hour.' })}${errorText('auto-meaning-on', error)}
    ${shownIf(!!draft.meaningOn, `${errorField('What the message is about', textInput({ id: 'auto-meaning-description', name: 'auto-meaning-description', value: draft.meaningDescription || '', placeholder: 'Someone asks me to approve a budget', maxlength: 500, autocomplete: 'off', ...invalid('auto-meaning-description', error) }), 'Up to 500 characters.', 'auto-meaning-description', error)}
      <span class="ws-field-label">Examples (optional, up to ${MEANING_EXAMPLES})</span>
      ${examples.map((x, i) => (i === 0
        ? errorField('', textInput({ id: `auto-meaning-example-${i}`, name: `auto-meaning-example-${i}`, value: x, placeholder: 'Please approve the Q3 budget', maxlength: 500, autocomplete: 'off', 'aria-label': `Example ${i + 1}`, ...invalid(`auto-meaning-example-${i}`, error) }), '', `auto-meaning-example-${i}`, error)
        : textInput({ id: `auto-meaning-example-${i}`, name: `auto-meaning-example-${i}`, value: x, maxlength: 500, autocomplete: 'off', 'aria-label': `Example ${i + 1}` }))).join('')}`)}
  </div>`;
}

function channelRuleCard(rule, i, ctx, overCap, error) {
  const part = name => `auto-rule-${i}-${name}`;
  const known = channelTeams(ctx.catalog);
  const teams = [...known, ...(rule.teams || []).filter(t => !known.some(k => k.id === t)).map(id => ({ id, name: id }))];
  const teamBoxes = teams.length
    ? teams.map(t => checkbox({ name: part('team'), value: t.id, label: t.name, checked: (rule.teams || []).includes(t.id), action: 'automation-form' })).join('')
    : '<p class="ws-muted ws-hint">Load your channels to choose teams.</p>';
  return `<div class="ws-auto-channel-rule" id="auto-channel-rule-${i}">
    <div class="ws-form-row">
      ${field('Match', select(PATTERN_MATCHES, rule.match || 'contains', { name: part('match'), id: part('match'), 'data-action': 'automation-form' }))}
      ${field('Text', textInput({ name: part('text'), id: part('text'), value: rule.text || '', maxlength: 100, autocomplete: 'off', placeholder: 'support', 'data-channel-rule': String(i) }))}
    </div>
    ${rule.legacy ? `<input type="hidden" name="${part('legacy')}" value="${e(rule.legacy)}">` : ''}
    <div class="ws-field-wrap"><span class="ws-field-label">In teams</span><div class="ws-auto-rule-teams" role="group">${teamBoxes}</div></div>
    <div class="ws-auto-rule-preview" data-rule-preview="${i}" aria-live="polite">${channelRulePreview(rule, ctx, overCap)}</div>
    ${errorText(`auto-channel-rule-${i}`, error)}
    ${button('Remove rule', { action: 'automation-channel-rule-remove', iconName: 'trash', size: 'sm', variant: 'ghost', attrs: { 'data-index': String(i) } })}
  </div>`;
}

/**
 * The Match step's channels: picks ticked in the catalog list (a saved team-only entry or plain
 * name stays, named), the name rules with their live matches, and the refresh. Leaving both empty
 * watches every channel Connect watches. `setup`: on the setup screen, where a workflow names its
 * channels, so its rules come first and nothing says they may stay empty.
 */
function triggerChannels(draft, ctx, { editor, error, setup = false }) {
  const catalog = ctx.catalog;
  const rules = shownRules(draft, catalog);
  const legacy = new Set(rules.filter(r => r.legacy).map(r => r.legacy));
  const chosen = listOfDraft(draft.channels).filter(x => !legacy.has(x));
  const picks = exactPicks(chosen);
  const byId = new Map(catalog.map(c => [c.id, c]));
  const chosenRow = entry => {
    const id = entry.replace(/^channel:/, '').trim();
    if (byId.has(id)) return channelRow('auto-channel', entry, byId.get(id).label, true);
    if (id.includes(':')) return channelRow('auto-channel', entry, 'A channel no longer in your list', true, id);
    const team = catalog.find(c => c.teamId.toLowerCase() === id.toLowerCase());
    if (team) return channelRow('auto-channel', entry, `Every channel in ${team.teamName}`, true);
    const titled = titledChannels(id, catalog)[0];
    if (titled) return channelRow('auto-channel', entry, titled.label, true);
    const one = plainNameChannel(id, catalog, picks);
    return channelRow('auto-channel', entry, one ? one.label : `#${id}`, true, 'saved by name');
  };
  const rows = [...chosen.map(chosenRow), ...catalog.filter(c => !chosen.includes(c.id)).map(c => channelRow('auto-channel', c.id, c.label, false))];
  const overCap = rules.length ? draftOverCap(draft, ctx) : new Set();
  const byName = `<div class="ws-auto-channel-rules" id="auto-channel-rules">
      <span class="ws-field-label">Channels by name</span>
      ${rules.map((rule, i) => channelRuleCard(rule, i, ctx, overCap, error)).join('')}
      ${button('Add a name rule', { action: 'automation-channel-rule-add', iconName: 'plus', size: 'sm', variant: 'ghost' })}
      <p class="ws-muted ws-hint">Rules and saved names add at most ${RULE_CHANNELS_MAX} channels across your flows.</p>
    </div>`;
  const rulesFirst = setup && rules.length > 0;
  return `<div class="ws-auto-chats ws-auto-channels" id="auto-channels-box">
    ${rulesFirst ? byName : ''}
    <div class="ws-auto-label-row"><span class="ws-field-label" id="auto-channels-label">${setup ? 'Single channels' : 'Channels (optional)'}</span><span class="ws-muted ws-hint">${chosen.length ? `${chosen.length} chosen` : 'None chosen'}</span></div>
    <p class="ws-muted ws-hint">${setup ? 'Tick channels, or add a rule that finds them by name.' : 'Tick channels, add a name rule, or leave both empty for every channel Connect watches.'}</p>
    ${refusedNotice(ctx.refused && (chosen.length || rules.length) ? true : false, [...chosen.map(x => byId.get(x.replace(/^channel:/, '').trim())?.label || x), ...rules.map(ruleName)])}
    ${channelRefresh(ctx)}
    ${field('Find a channel', textInput({ type: 'search', id: 'auto-channels', 'data-filter-list': 'auto-channels-list', placeholder: 'Team or channel', autocomplete: 'off', 'aria-controls': 'auto-channels-list', ...unresolvedAttrs(editor, 'auto-channels'), ...invalid('auto-channels', error) }))}
    ${errorText('auto-channels', error)}${unresolvedText(editor, 'auto-channels')}
    ${rows.length ? `<div class="ws-auto-chat-list" id="auto-channels-list" role="group" aria-labelledby="auto-channels-label">${rows.join('')}</div>` : '<p class="ws-muted ws-hint" id="auto-channels-list">Connect needs your list of Teams channels first.</p>'}
    ${rulesFirst ? '' : byName}
  </div>`;
}

/**
 * "Teams channels I choose" in the Read item: exact picks from the catalog (no name rules), read
 * in full for the chats' period and counted with the chats. `withPeriod` shows the period here
 * when the chats list doesn't.
 */
function readChannelPicker(draft, ctx, withPeriod) {
  const chosen = draft.readChannels || [];
  const days = CHAT_DAYS.some(([v]) => v === String(draft.chatsDays)) ? String(draft.chatsDays) : '1';
  const period = withPeriod
    ? (chosen.length || ctx.catalog.length ? field('Period', select(CHAT_DAYS, days, { id: 'auto-chats-days', name: 'auto-chats-days' })) : `<input type="hidden" name="auto-chats-days" value="${e(days)}">`)
    : '';
  const byId = new Map(ctx.catalog.map(c => [c.id, c]));
  const rows = [
    ...chosen.map(id => channelRow('auto-read-channel', id, byId.get(id)?.label || 'A channel no longer in your list', true, byId.has(id) ? '' : id)),
    ...ctx.catalog.filter(c => !chosen.includes(c.id)).map(c => channelRow('auto-read-channel', c.id, c.label, false)),
  ];
  return `<div class="ws-auto-chats" id="auto-read-channels">
    <div class="ws-auto-label-row"><span class="ws-field-label" id="auto-read-channels-label">Teams channels I choose</span><span class="ws-muted ws-hint">${chosen.length ? `${chosen.length} chosen` : 'None chosen'}</span></div>
    <p class="ws-muted ws-hint">Every post and reply of the period. Up to ${CHATS_MAX} chats and channels together.</p>
    ${refusedNotice(ctx.refused && chosen.length, chosen.map(id => byId.get(id)?.label || id))}
    ${channelRefresh(ctx)}
    ${period}
    ${rows.length ? `${field('Find a channel', textInput({ type: 'search', id: 'auto-read-channels-find', 'data-filter-list': 'auto-read-channels-list', placeholder: 'Team or channel', autocomplete: 'off', 'aria-controls': 'auto-read-channels-list' }))}
    <div class="ws-auto-chat-list" id="auto-read-channels-list" role="group" aria-labelledby="auto-read-channels-label">${rows.join('')}</div>` : ''}
  </div>`;
}

/** At most this many checks on one workflow (DESIGN item 9, native `validate()`). */
export const CHECKS_MAX = 3;

/** One check's toggle: on when it's among `selected`, off and disabled once `CHECKS_MAX` are
 *  already on (unless it's the one being shown, so it can still be turned off). A check no longer
 *  in `offered` (its plugin is gone, off or unapproved) shows its id, named "unavailable". */
function checkToggleRow(c, on, atLimit) {
  const label = c.unavailable ? `${c.id} (unavailable)` : c.label;
  return `<div class="ws-auto-check">
    ${toggle({ name: 'auto-check', checked: on, label, action: 'automation-form', attrs: { value: encodeCheckKey(c), disabled: !on && atLimit } })}
    ${!c.unavailable && c.input?.description ? `<p class="ws-muted ws-hint">${e(c.input.description)}</p>` : ''}
  </div>`;
}

/** The chosen checks first (a saved one no longer offered named "unavailable"), then the rest offered. `offered` is null when the plugins could not be asked: a saved check then shows its id alone. */
function checkRows(selected, offered) {
  const chosen = (Array.isArray(selected) ? selected : []).filter(c => c?.plugin && c?.id);
  const known = Array.isArray(offered) ? offered : [];
  const key = c => `${c.plugin}\u0000${c.id}`;
  const byKey = new Map(known.map(c => [key(c), c]));
  const chosenKeys = new Set(chosen.map(key));
  return {
    chosen: chosen.map(c => byKey.get(key(c)) || (offered === null ? { ...c, label: c.id } : { ...c, unavailable: true })),
    rest: known.filter(c => !chosenKeys.has(key(c))),
  };
}

/**
 * The Check step's body: a toggle per fact a granted plugin can check before Decide answers
 * (`list_checks`), at most `CHECKS_MAX` on. A saved `{plugin, id}` no longer offered stays, named
 * "unavailable" (same idiom as `chatPicker`'s "no longer in your list"), so it can be turned off.
 */
function checksBody(selected, offered) {
  const { chosen, rest } = checkRows(selected, offered);
  const atLimit = chosen.length >= CHECKS_MAX;
  const rows = [...chosen.map(c => checkToggleRow(c, true, atLimit)), ...rest.map(c => checkToggleRow(c, false, atLimit))];
  return `<div class="ws-auto-checks" id="auto-checks-section">
    <p class="ws-muted ws-hint">${icon('info')}<span>Up to ${CHECKS_MAX} facts this workflow checks before it decides. The plugin answers; Claude never runs anything.</span></p>
    ${rows.join('')}
    ${offered === null ? '<p class="ws-field-error" role="note">The plugins’ checks could not be loaded. Close this workflow and open it again to try once more.</p>' : rows.length ? '' : '<p class="ws-muted ws-hint">No approved plugin offers a check yet.</p>'}
  </div>`;
}

/** The library kinds a row may take; a row with none is the blank one, or one being removed. */
const LIBRARY_KINDS = [['', 'Add a check…'], ['pattern', 'Pattern present or absent'], ['field', 'Required field'], ['pii', 'No personal data'], ['custom', 'Custom check (plain words)'], ['set', 'Saved check set']];
const PII_KINDS = [['email', 'Email address'], ['phone', 'Phone number'], ['card', 'Card number'], ['iban', 'IBAN']];
const LIBRARY_FIELDS = [['subject', 'Subject'], ['body', 'Body']];

/** The workflows (`{id, name}`) whose library checks reference the saved set `setId`. */
export function setUsers(records, setId) {
  return (records || [])
    .filter(r => r.kind === 'automation' && (r.data?.libraryChecks || []).some(c => c && c.set === setId))
    .map(r => ({ id: r.id, name: r.data?.name || r.id }));
}

/** The inline checks of `list` (no set references) as a saved set holds them. */
export function librarySetChecks(list) {
  return libraryOut((list || []).filter(c => c && !('set' in c)));
}

/** "Copy and change": the set at `index` of `list` replaced by its checks, inline and detached
 *  from the set. A check whose id another entry already uses gets a new one. */
export function detachSet(list, index, sets) {
  const entry = list[index];
  const saved = entry && 'set' in entry ? (sets || []).find(x => x.id === entry.set) : null;
  if (!saved) return list;
  const taken = new Set(list.filter((_, i) => i !== index).map(c => c?.id).filter(Boolean));
  const inline = (saved.checks || []).map(c => {
    const id = libraryId(c.id, taken);
    taken.add(id);
    return { ...c, id };
  });
  return [...list.slice(0, index), ...inline, ...list.slice(index + 1)];
}

/** One library row: its kind, then that kind's fields. A set is picked from `sets` when the list
 *  is known, else typed by id. */
function libraryRow(c, i, sets, error) {
  const p = key => `auto-lib-${i}-${key}`;
  const kind = c ? ('set' in c ? 'set' : c.kind) : '';
  const kinds = c ? [['', 'Remove this check'], ...LIBRARY_KINDS.slice(1)] : LIBRARY_KINDS;
  const head = select(kinds, kind, { id: p('kind'), name: p('kind'), 'data-action': 'automation-form', 'aria-label': 'Kind of check' });
  if (!c) return `<div class="ws-form-row ws-auto-library-row">${head}</div>`;
  const input = (key, label, value, extra = {}) => errorField(label, textInput({ id: p(key), name: p(key), value: value ?? '', autocomplete: 'off', ...extra, ...invalid(p(key), error) }), '', p(key), error);
  if (kind === 'set') {
    const id = String(c.set || '');
    const known = Array.isArray(sets) ? sets : null;
    const options = known && [['', 'Choose a set'], ...(id && !known.some(s => s.id === id) ? [[id, `${id} (not found)`]] : []), ...known.map(s => [s.id, s.name || s.id])];
    const picker = options
      ? errorField('Check set', select(options, id, { id: p('set'), name: p('set'), ...invalid(p('set'), error) }), '', p('set'), error)
      : input('set', 'Check set id', id, { placeholder: 'set id' });
    const saved = known?.find(x => x.id === id);
    const users = saved?.users?.length ? `<p class="ws-muted ws-hint">Used by ${saved.users.map(u => e(u.name)).join(', ')}.</p>` : '';
    const actions = saved
      ? `<div class="ws-auto-library-actions">${button('Edit set', { action: 'automation-edit-set', size: 'sm', attrs: { 'data-index': i, type: 'button' } })}${button('Copy and change', { action: 'automation-copy-set', size: 'sm', attrs: { 'data-index': i, type: 'button' } })}${button('Delete set', { action: 'automation-delete-set', iconName: 'trash', size: 'sm', attrs: { 'data-id': id, type: 'button' } })}</div>`
      : '';
    return `<div class="ws-form-row ws-auto-library-row">${head}${picker}${users}${actions}</div>`;
  }
  const rows = [`<input type="hidden" name="${p('id')}" value="${e(c.id || '')}">`, input('name', 'Name', c.name, { maxlength: 80 })];
  if (kind === 'pattern') {
    rows.push(field('Look in', select(LIBRARY_FIELDS, c.field === 'body' ? 'body' : 'subject', { id: p('field'), name: p('field') })), errorText(p('field'), error),
      input('pattern', 'Pattern (regular expression)', c.pattern, { placeholder: 'INV-\\d+' }),
      switchRow({ name: p('absent'), id: p('absent'), checked: !!c.absent, label: 'Must be absent', hint: 'Passes only when the pattern is not found.' }));
  } else if (kind === 'field') {
    rows.push(input('label', 'Label the line starts with', c.label, { placeholder: 'Cost center' }));
  } else if (kind === 'pii') {
    rows.push(`<div class="ws-field-wrap" id="${p('pii')}" role="group" aria-label="Personal data to look for">${PII_KINDS.map(([v, label]) => checkbox({ name: p('pii'), value: v, label, checked: (c.pii || []).includes(v) })).join('')}${errorText(p('pii'), error)}</div>`);
  } else {
    rows.push(errorField('The check, in plain words', textArea(c.instruction || '', { id: p('instruction'), name: p('instruction'), rows: 2, maxlength: 500, ...invalid(p('instruction'), error) }), '', p('instruction'), error));
  }
  return `<div class="ws-form-row ws-auto-library-row">${head}${rows.join('')}</div>`;
}

/** Saves the inline checks as a named set, or, while a saved set is being changed (`editing`),
 *  as that set again, naming the workflows that use it. */
function librarySetSave(list, sets, editing) {
  if (!editing && !list.some(c => c && !('set' in c))) return '';
  const users = editing ? ((sets || []).find(x => x.id === editing.id)?.users || []) : [];
  const hint = editing
    ? `<p class="ws-muted ws-hint">${users.length ? `Used by ${users.map(u => e(u.name)).join(', ')}. ` : ''}Saving changes the set for every workflow that uses it.</p>`
    : '<p class="ws-muted ws-hint">Saves the checks above that are not in a set, so other workflows can pick them.</p>';
  return `<div class="ws-form-row ws-auto-library-set-save">
    ${field(editing ? 'Set name' : 'Save these checks as a set', textInput({ id: 'auto-lib-set-name', name: 'auto-lib-set-name', value: editing?.name || '', maxlength: 80, autocomplete: 'off', placeholder: 'Finance basics' }))}
    ${hint}
    ${button(editing ? 'Save changes to the set' : 'Save as a set', { action: 'automation-save-set', size: 'sm', attrs: { type: 'button' } })}
  </div>`;
}

/** A set in the Check step's header: by its name, as the picker shows it, never by its id. */
function setSummary(id, sets) {
  if (!Array.isArray(sets)) return 'Saved check set';
  const saved = sets.find(x => x.id === id);
  return saved ? `Set ${saved.name || 'without a name'}` : 'Check set not found';
}

/** The Check step's library: each configured check or set, then one blank row for the next. */
function libraryBody(draft, sets, error, editor) {
  const list = Array.isArray(draft.libraryChecks) ? draft.libraryChecks : [];
  return `<div class="ws-auto-checks" id="auto-library-section">
    <span class="ws-field-label">Library checks</span>
    <p class="ws-muted ws-hint">${icon('info')}<span>Patterns, required fields and personal data are checked by Connect at no AI cost; custom checks are judged together by the cheapest Claude model. A failed check holds an automatic send.</span></p>
    ${[...list.map((c, i) => libraryRow(c, i, sets, error)), libraryRow(null, list.length, sets, error)].join('')}
    ${librarySetSave(list, sets, editor?.editingSet)}
  </div>`;
}

// ---------------------------------------------------------------- the step pipeline

const STEP_LABELS = { when: 'When', match: 'Match', read: 'Read', check: 'Check', decide: 'Decide', outcomes: 'Outcomes', track: 'Track', briefing: 'Briefing', do: 'Do' };
/** What "+ Add step" offers, in order; Check and Outcomes only on a mail trigger. */
const ADDABLE_STEPS = [
  ['read', 'Read', 'What Claude reads: calendar, mail, chats, tasks or notes.'],
  ['check', 'Check', 'A fact a plugin checks before Claude decides.'],
  ['outcomes', 'Outcomes', 'Claude picks one and prepares its reply for you to approve.'],
  ['track', 'Track', 'Keeps one item per conversation and moves it through stages as people reply.'],
  ['briefing', 'Briefing', 'Sections of other flows’ items and your Needs reply, Tasks due, FYI and Group chats.'],
];

/** The editor id an `unresolved` item from Build points at: a field, an outcome's part or a step card. */
export function unresolvedId(u) {
  if (u?.field === 'outcomes') return u.index == null ? 'auto-step-outcomes' : `auto-outcome-${u.index}${u.part ? `-${u.part}` : ''}`;
  if (u?.field === 'read') return 'auto-step-read';
  return FIELD_IDS[u?.field] || `auto-${u?.field}`;
}
/** Senders Build filled with a known person's address, shown as "Name <address>" beside the field. */
function senderNames(draft, editor) {
  const people = editor?.people || [];
  const named = splitList(draft.senders)
    .map(s => people.find(p => p.address === s.toLowerCase()))
    .filter(Boolean)
    .map(p => `${p.name} <${p.address}>`);
  return named.length ? `<p class="ws-muted ws-hint" id="auto-senders-people">${icon('people')}<span>${e(named.join(', '))}</span></p>` : '';
}
const unresolvedAt = (editor, id) => (editor?.unresolved || []).filter(u => unresolvedId(u) === id);
/** A field Build left empty: highlighted, and described by its hint. */
const unresolvedAttrs = (editor, id) => (unresolvedAt(editor, id).length ? { 'data-unresolved': 'true', 'aria-describedby': `${id}-unresolved` } : {});
function unresolvedText(editor, id) {
  const hints = unresolvedAt(editor, id);
  if (!hints.length) return '';
  return `<p class="ws-auto-unresolved" id="${id}-unresolved">${icon('info')}<span>${hints.map(u => e(u.hint || 'Build steps couldn’t fill this in. Choose it yourself.')).join(' ')}</span></p>`;
}

/** The our-side picker's rows: the saved people, then mail people (`editor.people`), then Teams senders (`editor.teamsPeople`), each once. */
function ourSideOptions(t, editor) {
  const rows = [];
  const seen = new Set();
  const add = (person, checked, label) => {
    const keys = [person.address && `a:${person.address.toLowerCase()}`, person.userId && `u:${person.userId}`].filter(Boolean);
    if (!keys.length || keys.some(k => seen.has(k))) return;
    keys.forEach(k => seen.add(k));
    rows.push({ person, checked, label });
  };
  for (const p of t.ourSide || []) add(p, true, `${p.name}${p.address ? ` <${p.address}>` : ' (Teams)'}`);
  for (const p of editor?.people || []) if (p?.address) add({ name: p.name || p.address, address: String(p.address).toLowerCase() }, false, `${p.name || p.address} <${p.address}>`);
  for (const p of editor?.teamsPeople || []) if (p?.userId) add({ name: p.name || p.userId, userId: p.userId }, false, `${p.name || p.userId} (Teams)`);
  return rows;
}

/** The flow's own working days, start and end (the Settings form's fields). */
function trackHoursFields(h, error) {
  return `<div class="ws-field-wrap"><span class="ws-field-label">Working days</span>
      <div class="ws-auto-days" role="group" id="auto-track-hours-days"${invalid('auto-track-hours-days', error)['aria-invalid'] ? ' aria-invalid="true" aria-describedby="auto-track-hours-days-error"' : ''}>${DAYS.map(([n, label]) => `<label class="ws-day"><input type="checkbox" name="auto-track-hours-day" value="${n}"${h.days.includes(n) ? ' checked' : ''}><span>${label}</span></label>`).join('')}</div>${errorText('auto-track-hours-days', error)}</div>
    <div class="ws-form-row">
      ${errorField('Working hours from', textInput({ type: 'time', id: 'auto-track-hours-start', name: 'auto-track-hours-start', value: h.start, ...invalid('auto-track-hours-start', error) }), '', 'auto-track-hours-start', error)}
      ${errorField('until', textInput({ type: 'time', id: 'auto-track-hours-end', name: 'auto-track-hours-end', value: h.end, ...invalid('auto-track-hours-end', error) }), '', 'auto-track-hours-end', error)}
    </div>`;
}

/** The Track step's body: stages (with move and remove), the stage each event moves an item to, and who is on our side. */
function trackStepBody(t, editor, error, event, more = (key, inner) => inner) {
  const [mail, channel] = [event === 'mail_from', event === 'channel_message'];
  const stageOptions = [['', 'First matching stage'], ...t.stages.map(s => [s.id, s.label.trim() || s.id])];
  const people = ourSideOptions(t, editor);
  return `<input type="hidden" name="auto-track-on" value="1">
    <p class="ws-muted ws-hint">${icon('info')}<span>Keeps one item per conversation, moved through these stages as messages arrive. It needs at least one Needs us stage and one Done stage. With no instructions and nothing delivered below, it runs no Claude.</span></p>
    <div class="ws-field-wrap"><span class="ws-field-label">Stages</span>
      <div class="ws-auto-stages">${t.stages.map((s, i) => `<div class="ws-form-row ws-auto-stage">
        <input type="hidden" name="auto-track-stage-${i}-id" value="${e(s.id)}">
        ${textInput({ id: `auto-track-stage-${i}-label`, name: `auto-track-stage-${i}-label`, value: s.label, maxlength: 40, placeholder: 'Stage name', autocomplete: 'off', 'aria-label': `Stage ${i + 1} name`, ...invalid(`auto-track-stage-${i}-label`, error) })}
        ${select(STAGE_KINDS, s.kind, { name: `auto-track-stage-${i}-kind`, 'aria-label': `Stage ${i + 1} kind` })}
        ${button('', { action: 'automation-stage-up', iconName: 'chevron-up', title: 'Move up', size: 'sm', disabled: i === 0, attrs: { 'data-index': i } })}
        ${button('', { action: 'automation-stage-down', iconName: 'chevron-down', title: 'Move down', size: 'sm', disabled: i === t.stages.length - 1, attrs: { 'data-index': i } })}
        ${button('', { action: 'automation-remove-stage', iconName: 'trash', title: `Remove ${s.label.trim() ? `“${s.label.trim()}”` : 'this stage'}`, size: 'sm', attrs: { 'data-index': i } })}
      </div>${errorText(`auto-track-stage-${i}-label`, error)}`).join('')}</div>
      ${t.stages.length < TRACK_STAGES_MAX ? button('Add stage', { action: 'automation-add-stage', iconName: 'plus', size: 'sm' }) : ''}
    </div>
    <div class="ws-form-row">
      ${TRACK_MOVES.map(([key, label, name]) => field(label, select(stageOptions, t[key] || '', { id: name, name }))).join('')}
    </div>
    <div class="ws-field-wrap"><span class="ws-field-label">Our side</span>
      <p class="ws-muted ws-hint">People whose replies count as ours: mail by address, Teams by id. Build steps adds the people it has seen; type an address below to add one.</p>
      <div class="ws-auto-reads">${people.map(({ person, checked, label }) => checkbox({ name: 'auto-track-our', value: JSON.stringify(person), label, checked })).join('') || '<p class="ws-muted ws-hint">No one yet.</p>'}</div>
      ${field('Add by email', textInput({ id: 'auto-track-our-extra', name: 'auto-track-our-extra', placeholder: 'name@example.com, other@example.com', autocomplete: 'off' }))}
    </div>
    ${field('Closing phrases', textArea(t.closingPhrases.join('\n'), { id: 'auto-track-phrases', name: 'auto-track-phrases', rows: 3, placeholder: 'budget set' }), 'One per line, up to 10. A message from you or our side with one of these, and no question, moves the item to the closing stage.')}
    ${switchRow({ name: 'auto-track-anyone', id: 'auto-track-anyone', checked: t.anyoneMayClose, label: 'Anyone may close it', hint: 'Also count a closing phrase from the other side.' })}
    ${switchRow({ name: 'auto-track-critical', id: 'auto-track-critical', checked: t.critical, label: 'Show it as critical', hint: 'Marks its rows in the Inbox. It sends no alert and starts no run.' })}
    ${errorField('Response limit (working minutes)', textInput({ id: 'auto-track-limit', name: 'auto-track-limit', type: 'number', min: 15, max: 2400, step: 1, value: t.limitMins, placeholder: 'No limit', autocomplete: 'off', ...invalid('auto-track-limit', error) }), 'From 15 to 2400. Counts working time only, from the message that made the item need us.', 'auto-track-limit', error)}
    ${channel
    ? `<input type="hidden" name="auto-track-alerts-shown" value="1">${switchRow({ name: 'auto-track-alerts', id: 'auto-track-alerts', checked: !t.alertsOff, label: 'Tell me before one is late', hint: 'A desktop notification 30 minutes before the limit and when it is overdue.' })}`
    : t.alertsOff ? '<input type="hidden" name="auto-track-alerts-off" value="1">' : ''}
    ${(t.setAside || []).map(x => `<input type="hidden" name="auto-track-aside" value="${e(JSON.stringify(x))}">`).join('')}
    ${shownIf(!mail, switchRow({ name: 'auto-track-mentions', id: 'auto-track-mentions', checked: t.mentionsAtOnce, label: 'Mentions of me count at once', hint: 'A message that mentions you puts the item in Needs us, whatever the filters say.' }) + errorText('auto-track-mentions', error))}
    ${more('track', `${switchRow({ name: 'auto-track-hours-own', id: 'auto-track-hours-own', checked: !!t.workingHours, action: 'automation-form', label: 'Use its own working hours', hint: t.workingHours ? '' : 'Off: the workspace hours from Settings apply.' })}
    ${shownIf(!!t.workingHours, trackHoursFields(t.workingHours || { days: [1, 2, 3, 4, 5], start: '09:00', end: '18:00' }, error))}`)}
    <p>${button('Stop tracking', { action: 'automation-remove-track', iconName: 'trash', size: 'sm' })}</p>`;
}

/** The Briefing step: each section's title and source, with move and remove, and "Add section". */
function briefingBody(sections, flows, selfId, error) {
  const sourceOptions = current => {
    const known = flows.filter(f => f.id !== selfId);
    const extra = current === 'flow:' ? [[current, 'Choose a flow']] : current.startsWith('flow:') && !known.some(f => `flow:${f.id}` === current) ? [[current, current.slice(5)]] : [];
    return [...BRIEF_READS.map(([key, label]) => [`read:${key}`, label]), ...known.map(f => [`flow:${f.id}`, f.name || f.id]), ...extra];
  };
  // A section whose flow is gone or switched off runs as one line ("... is off"); the editor says so.
  const offMark = x => {
    if (!x.source.startsWith('flow:') || x.source === 'flow:') return '';
    const flow = flows.find(f => `flow:${f.id}` === x.source);
    return flow && flow.enabled !== false ? '' : `<span class="ws-muted ws-hint ws-auto-flow-off">${e(flow?.name || x.title.trim() || 'This flow')} is off</span>`;
  };
  return `<input type="hidden" name="auto-brief-on" value="1">
    <div class="ws-auto-stages">${sections.map((x, i) => `<div class="ws-form-row ws-auto-stage">
        <input type="hidden" name="auto-brief-${i}-id" value="${e(x.id)}">
        ${errorField('', textInput({ id: `auto-brief-${i}-title`, name: `auto-brief-${i}-title`, value: x.title, maxlength: 60, placeholder: 'Section title', autocomplete: 'off', 'aria-label': `Section ${i + 1} title`, ...invalid(`auto-brief-${i}-title`, error) }), '', `auto-brief-${i}-title`, error)}
        ${errorField('', select(sourceOptions(x.source), x.source, { id: `auto-brief-${i}-source`, name: `auto-brief-${i}-source`, 'aria-label': `Section ${i + 1} source`, ...invalid(`auto-brief-${i}-source`, error) }), '', `auto-brief-${i}-source`, error)}
        ${offMark(x)}
        ${button('', { action: 'automation-brief-up', iconName: 'chevron-up', title: 'Move up', size: 'sm', disabled: i === 0, attrs: { 'data-index': i } })}
        ${button('', { action: 'automation-brief-down', iconName: 'chevron-down', title: 'Move down', size: 'sm', disabled: i === sections.length - 1, attrs: { 'data-index': i } })}
        ${button('', { action: 'automation-brief-remove', iconName: 'trash', title: `Remove ${x.title.trim() ? `“${x.title.trim()}”` : 'this section'}`, size: 'sm', attrs: { 'data-index': i } })}
      </div>`).join('')}</div>
    ${sections.length < BRIEFING_SECTIONS_MAX ? button('Add section', { action: 'automation-brief-add', iconName: 'plus', size: 'sm' }) : ''}
    <p>${button('Stop briefing', { action: 'automation-remove-briefing', iconName: 'trash', size: 'sm' })}</p>`;
}

/**
 * One step of the panel: its "Step n of m" and sentence title over its form. Only the selected
 * step shows; the others, and the steps not in use (`shown` false), stay in the form `hidden`, so
 * FormData keeps their values.
 */
function stepCard(key, { title, body, shown = true, selected = false, number = 0, total = 0, editor, error }) {
  const id = `auto-step-${key}`;
  const flagged = unresolvedAt(editor, id).length > 0;
  return `<section class="ws-auto-step" id="${id}" data-step="${key}" aria-labelledby="${id}-title"${flagged ? ' data-unresolved="true"' : ''}${shown && selected ? '' : ' hidden'}>
    <header class="ws-auto-step-head">${number ? `<span class="ws-auto-step-tag">Step ${number} of ${total}</span>` : ''}<h3 class="ws-auto-step-title" id="${id}-title">${title}</h3></header>
    <div class="ws-auto-step-body">${unresolvedText(editor, id)}${body}${errorText(id, error)}</div>
  </section>`;
}

function whenSummary(draft, family, event) {
  if (family === 'manual') return 'When you run it';
  if (family === 'schedule') {
    const interval = draft.cadence === 'interval';
    return triggerSummary({ trigger: { kind: 'schedule', days: draft.days, time: draft.time, everyMins: interval ? draft.everyMins : 0, windowEnd: interval ? draft.windowEnd : '' } });
  }
  const label = EVENTS.find(([v]) => v === event)?.[1] || 'An event';
  const scope = (SCOPES[event] || []).find(([v]) => v && v === draft.scope)?.[1];
  return scope ? `${label} · ${scope}` : label;
}

function matchSummary(draft, event) {
  const message = MESSAGE_EVENTS.has(event);
  const parts = [];
  const senders = splitList(draft.senders);
  const channels = listOfDraft(draft.channels);
  const rules = (draft.channelPatterns || []).filter(p => String(p.text || '').trim());
  const keywords = splitList(draft.keywords);
  if (message && senders.length) parts.push(`From ${senders.join(', ')}`);
  if (event === 'channel_message' && channels.length) parts.push(`In ${channels.join(', ')}`);
  if (event === 'channel_message' && rules.length) parts.push(rules.map(p => `${(PATTERN_MATCHES.find(([v]) => v === p.match)?.[1] || 'Name').toLowerCase().replace(/^name/, 'Channel name')} “${String(p.text).trim()}”`).join(', '));
  if (event === 'mail_from' && draft.recipientFilter !== 'anywhere') parts.push(draft.recipientFilter === 'to' ? 'I’m in To' : 'I’m in To or Cc');
  if (keywords.length) parts.push(`${event === 'mail_from' && draft.keywordScope === 'subject' ? 'Subject mentions' : 'Mentions'} ${quoted(keywords)}`);
  if (message && draft.mentionOrName) parts.push('Names me');
  if (message && draft.unanswered) parts.push(`Unanswered for ${minutes(Number(draft.unansweredMins) || 0)}`);
  return parts.join(' · ') || 'Everything it sees';
}

/** A short trigger description for `automation_help_write`'s context (spec "Help me write"):
 *  When's summary, and Match's when it narrows anything. */
export function triggerContext(draft) {
  const family = FAMILIES.some(([f]) => f === draft.family) ? draft.family : 'schedule';
  const event = eventOf({ ...draft, family });
  const when = whenSummary(draft, family, event);
  const match = matchSummary(draft, event);
  return match === 'Everything it sees' ? when : `${when} · ${match}`;
}

/** A read box's label and hint, with the draft's own day counts where the box has one. */
function readLabel(draft, key) {
  if (key === 'senderMail') return [`The sender’s mail from the last ${draft.senderDays || 7} days`, READS.senderMail[1]];
  if (key === 'tasksCompleted') return [draft.completedDays && draft.completedDays !== 7 ? `Tasks completed in the last ${draft.completedDays} days` : READS.tasksCompleted[0], READS.tasksCompleted[1]];
  return READS[key];
}

function readSummary(draft, event) {
  const applies = key => (key !== 'triggerConversation' || !!event) && (key !== 'senderMail' || MESSAGE_EVENTS.has(event));
  const parts = READ_KEYS.filter(key => draft.read?.[key] && applies(key)).map(key => readLabel(draft, key)[0]);
  const chats = (draft.chats || []).length;
  const channels = (draft.readChannels || []).length;
  const folders = (draft.extraRefDirs || []).length;
  const picks = (draft.knowledgeFolders || []).length;
  if (picks) parts.push(plural(picks, 'Knowledge folder'));
  if (chats) parts.push(plural(chats, 'Teams chat'));
  if (channels) parts.push(plural(channels, 'Teams channel'));
  if (folders) parts.push(plural(folders, 'reference folder'));
  return parts.join(' · ') || 'Nothing chosen yet';
}

const WRITE_WORDS = { draft: 'A reply draft', reply: 'A reply in the thread', post: 'A post to a chat or channel' };
function doSummary(draft, action, outcomesMode) {
  const dv = draft.deliver || {};
  const parts = [];
  if (!outcomesMode && dv.report) parts.push('A report');
  if (dv.today) parts.push('A card on Today');
  if (dv.notify) parts.push('A notification');
  if (dv.stageVaultNote) parts.push('A note in the Knowledge vault');
  if (!outcomesMode && WRITE_WORDS[action]) parts.push(WRITE_WORDS[action]);
  return parts.join(' · ') || 'Kept in the Audit Log only';
}

/** What starts a flow on an event, as the second half of "When: …". */
const WHEN_TITLES = {
  mail_from: 'an Outlook mail arrives from a sender', chat_from: 'a Teams chat message arrives from a person', channel_message: 'a message arrives in a team channel',
  critical: 'a critical item arrives', meeting_soon: 'a meeting is about to start', meeting_ended: 'a meeting ends',
  meeting_transcript_ready: 'a meeting’s transcript is ready', message_flagged: 'a message is flagged', task_overdue: 'a task becomes overdue',
};
/** A summary as the middle of a sentence: "Weekdays at 09:00" → "weekdays at 09:00" (not "Outlook", "IBAN", a weekday or a name). */
const midWord = text => (/^[A-Z][a-z ]/.test(text) && !/^(Outlook|Teams|Claude|Knowledge)\b|^(Mon|Tue|Wed|Thu|Fri|Sat|Sun)/.test(text) ? text[0].toLowerCase() + text.slice(1) : text);
/** A " · " summary as the middle of a sentence, each part lower-cased the same way. */
const midSentence = text => text.split(' · ').map(midWord).join(' · ');
/** A list with its unnamed items as a trailing placeholder: `{text, placeholder}`. */
function namedList(names, joiner, placeholder) {
  const named = names.map(n => String(n || '').trim()).filter(Boolean);
  if (named.length === names.length) return { text: named.join(joiner) };
  return { text: named.length ? `${named.join(joiner)}${joiner.trimEnd()}` : '', placeholder };
}

/**
 * A step's title after "<Step>: ", as a sentence: `{text}`, with `placeholder` for the value still
 * missing ("no sender yet", "unnamed stage"), which the view shows faint. `ctx.checks` and
 * `ctx.checkSets` name the Check step's checks; `ctx.track` is the Track the form shows (a step
 * just added has the default one before the draft does).
 */
export function stepTitle(key, draft, { checks = null, checkSets = null, track = draft.track } = {}) {
  const family = FAMILIES.some(([f]) => f === draft.family) ? draft.family : 'schedule';
  const event = eventOf({ ...draft, family });
  const outcomes = Array.isArray(draft.outcomes) ? draft.outcomes : [];
  switch (key) {
    case 'when': {
      if (family === 'manual') return { text: 'you run it' };
      if (family === 'schedule') return { text: midSentence(whenSummary(draft, family, event)) };
      const scope = (SCOPES[event] || []).find(([v]) => v && v === draft.scope)?.[1];
      return { text: `${WHEN_TITLES[event] || 'an event happens'}${scope ? ` · ${midWord(scope)}` : ''}` };
    }
    case 'match': {
      const summary = matchSummary(draft, event);
      if (!FROM_PEOPLE.has(event) || splitList(draft.senders).length) return { text: midSentence(summary) };
      return { text: summary === 'Everything it sees' ? 'from' : `${midSentence(summary)} · from`, placeholder: 'no sender yet' };
    }
    case 'read': {
      const summary = readSummary(draft, event);
      return summary === 'Nothing chosen yet' ? { text: '', placeholder: 'nothing chosen yet' } : { text: midSentence(summary) };
    }
    case 'check': {
      const { chosen } = checkRows(draft.checks, checks);
      const names = [...chosen.map(c => (c.unavailable ? `${c.id} (unavailable)` : c.label)),
        ...(draft.libraryChecks || []).map(c => (c && 'set' in c ? setSummary(c.set, checkSets) : c?.name || 'New check'))];
      return names.length ? { text: names.join(' · ') } : { text: '', placeholder: 'no check chosen yet' };
    }
    case 'decide': return { text: `Claude picks one of ${plural(outcomes.length, 'outcome')}` };
    case 'outcomes': {
      if (!outcomes.length) return { text: '', placeholder: 'no outcome yet' };
      return { text: outcomes.map(o => o?.name || 'New outcome').join(' · ') };
    }
    case 'briefing': {
      const sections = Array.isArray(draft.briefing) ? draft.briefing : [];
      return sections.length ? namedList(sections.map(x => x.title), ' · ', 'unnamed section') : { text: '', placeholder: 'add a section' };
    }
    case 'track': {
      const stages = track?.stages || [];
      const list = namedList(stages.map(x => x.label), ' → ', 'unnamed stage');
      return list.placeholder ? list : { text: `${list.text}${track?.critical ? ' · Critical' : ''}` };
    }
    case 'do': {
      const message = !!event && MESSAGE_EVENTS.has(event);
      return { text: midSentence(doSummary(draft, writeAction(draft, message), outcomes.length > 0)) };
    }
    default: return { text: '' };
  }
}
/** `stepTitle` as markup: "<b>When:</b> weekdays at 09:00", a placeholder faint. */
function stepTitleHtml(key, draft, ctx) {
  const { text, placeholder } = stepTitle(key, draft, ctx);
  return `<b>${e(STEP_LABELS[key])}:</b> ${e(text)}${placeholder ? `${text ? ' ' : ''}<span class="ws-auto-ph">${e(placeholder)}</span>` : ''}`;
}

/** "No one", the outcome's own mention, then the people Build returned (`editor.people`), each with its address. */
function mentionOptions(mention, people) {
  const list = [['', 'No one']];
  const seen = new Set();
  const add = (name, email) => {
    const address = String(email || '').trim();
    if (!address || seen.has(address.toLowerCase())) return;
    seen.add(address.toLowerCase());
    list.push([encodeMention({ name, email: address }), `${name || address} (${address})`]);
  };
  if (mention?.email) add(mention.name, mention.email);
  for (const p of Array.isArray(people) ? people : []) add(p?.name, p?.address);
  return list;
}

/** A field on an outcome card, with its problem under it, else Build's hint when it left the field empty. */
const outcomeField = (label, control, id, editor, error, hint = '') => `<div class="ws-field-wrap">${field(label, control, hint)}${errorText(id, error) || unresolvedText(editor, id)}</div>`;

/**
 * "✦ Help me write" beside Decide instructions, an outcome's "When it applies" and its reply
 * instruction (spec "Help me write"): the button, and, once a Help run lands, the suggestion
 * beside the text with Accept / Keep mine, or an inline failure message. Nothing is replaced
 * without Accept. `kind` is `automation_help_write`'s field kind; `outcomeId` ties an outcome
 * field's suggestion and busy state to that outcome, not its position, so it survives reordering
 * (and is discarded once its outcome is gone, since nothing then matches it). Copy is fixed by
 * the spec, verbatim.
 */
function helpState(kind, outcomeId, editor) {
  const matches = slot => !!slot && slot.fieldId === kind && (slot.outcomeId || '') === (outcomeId || '');
  const s = editor?.suggestion;
  return { busyThis: editor?.busy?.kind === 'help' && matches(editor.busy), s, mine: matches(s), attrs: { 'data-kind': kind, ...(outcomeId ? { 'data-outcome': outcomeId } : {}) } };
}
/** The "✦ Help me write" button, with its spinner while a Help run is busy. */
function helpButton(kind, outcomeId, editor) {
  const { busyThis, attrs } = helpState(kind, outcomeId, editor);
  return `<span class="ws-auto-help">
      ${button('✦ Help me write', { action: 'automation-help', variant: 'magic', size: 'sm', attrs: { ...attrs, 'aria-busy': busyThis ? 'true' : undefined } })}
      ${busyThis ? spinner('Writing a suggestion') : ''}
    </span>`;
}
/** The suggestion beside the text with Accept / Keep mine, or the inline failure. */
function helpSuggestion(kind, outcomeId, editor) {
  const { s, mine, attrs } = helpState(kind, outcomeId, editor);
  return `${mine && s.text != null ? `<div class="ws-auto-suggestion">
      <p>${e(s.text)}</p>
      <div class="ws-auto-suggestion-actions">
        ${button('Accept', { action: 'automation-help-accept', variant: 'primary', size: 'sm', attrs })}
        ${button('Keep mine', { action: 'automation-help-keep', variant: 'ghost', size: 'sm', attrs })}
      </div>
    </div>` : ''}
    ${mine && s.error ? `<p class="ws-field-error" role="alert">Couldn't write a suggestion: ${e(s.error)}</p>` : ''}`;
}
const helpBlock = (kind, outcomeId, editor) => `<div class="ws-auto-help-block">${helpButton(kind, outcomeId, editor)}</div>${helpSuggestion(kind, outcomeId, editor)}`;

/** One outcome's card: name, "When it applies", reply instruction and the person it @mentions. */
function outcomeCard(o, i, { editor, error, autoBlock = '', trackOn = false, stages = [], more = (key, inner) => inner }) {
  const id = `auto-outcome-${i}`;
  const part = p => `${id}-${p}`;
  const flagged = unresolvedAt(editor, id).length > 0;
  const name = o?.name || '';
  return `<article class="ws-auto-outcome" id="${id}" data-outcome="${e(o?.id || '')}"${flagged ? ' data-unresolved="true"' : ''}>
    <input type="hidden" name="${part('id')}" value="${e(o?.id || '')}">
    <header class="ws-auto-outcome-head"><strong>${e(name || 'New outcome')}</strong>${button('', { action: 'automation-remove-outcome', iconName: 'trash', title: `Remove ${name ? `“${name}”` : 'this outcome'}`, size: 'sm', attrs: { 'data-index': i } })}</header>
    ${unresolvedText(editor, id)}
    ${outcomeField('Name', textInput({ id: part('name'), name: part('name'), value: name, placeholder: 'e.g. All good', autocomplete: 'off', ...unresolvedAttrs(editor, part('name')), ...invalid(part('name'), error) }), part('name'), editor, error)}
    ${outcomeField('When it applies', textArea(o?.when || '', { id: part('when'), name: part('when'), rows: 2, placeholder: 'What Claude looks for to pick this outcome', ...unresolvedAttrs(editor, part('when')), ...invalid(part('when'), error) }), part('when'), editor, error)}
    ${helpBlock('outcomeWhen', o?.id || '', editor)}
    ${outcomeField('Reply instruction', textArea(o?.replyInstruction || '', { id: part('reply'), name: part('reply'), rows: 2, placeholder: 'What the reply says', ...unresolvedAttrs(editor, part('reply')), ...invalid(part('reply'), error) }), part('reply'), editor, error)}
    ${helpBlock('replyInstruction', o?.id || '', editor)}
    ${outcomeField('Mention (optional)', select(mentionOptions(o?.mention, editor?.people), encodeMention(o?.mention), { id: part('mention'), name: part('mention'), ...unresolvedAttrs(editor, part('mention')) }), part('mention'), editor, error, 'The person the reply @mentions.')}
    ${outcomeActions(o, part, { autoBlock, trackOn, stages, error, more })}
    ${errorText(id, error)}
  </article>`;
}

/**
 * An outcome's approval tick, task switch and, under its own More options (`outcome-<id>`), its
 * send mode. "Send automatically" is offered unless the tick is on or `autoBlock` (the workflow's
 * reason, '' when none) rules it out; the one already chosen stays selectable so a refused save can
 * say why. The task switch and "After this reply, move to" (a stage of the Track step, `moveTo`)
 * show only on a workflow that tracks.
 */
function outcomeActions(o, part, { autoBlock, trackOn, stages = [], error = null, more = (key, inner) => inner }) {
  const auto = o?.sendMode === 'auto_confident';
  const why = o?.approvesRequest ? 'It is ticked “approves a request”, which always waits for you.' : autoBlock ? `${autoBlock}.` : '';
  const refused = !!why;
  const sendId = part('send');
  const control = `<span class="ws-select-wrap"><select class="ws-select" id="${sendId}" name="${sendId}" data-action="automation-form"><option value="ask_approval"${auto ? '' : ' selected'}>Ask me first</option><option value="auto_confident"${auto ? ' selected' : ''}${refused && !auto ? ' disabled' : ''}>Send automatically</option></select>${icon('chevron-down', 'ws-select-caret')}</span>`;
  const sending = o?.approvesRequest ? 'always waits' : auto ? 'sends automatically' : 'asks you first';
  const own = `${o?.approvesRequest ? '<p class="ws-muted ws-hint">This outcome approves a request, so its replies always wait for you. It doesn’t count towards “When sending replies”.</p>' : ''}
      ${field('This outcome’s replies', control, refused ? `Send automatically is off here: ${why}` : 'Changing it here can make “When sending replies” read Mixed.')}
      ${auto ? '<p class="ws-field-hint ws-auto-warning" role="note">This reply goes out without asking you, once the usual send checks pass.</p>' : ''}`;
  return `${switchRow({ name: part('approves'), id: part('approves'), checked: !!o?.approvesRequest, action: 'automation-form', label: 'Approves a request', hint: 'The reply approves what was asked, so it always waits for you.' })}
    ${trackOn ? switchRow({ name: part('task'), id: part('task'), checked: !!o?.addTask, label: 'Add a task', hint: 'One task follows the conversation until it is done.' }) : ''}${errorText(part('task'), error)}
    ${trackOn ? field('After this reply, move to', select([['', 'Use the Track step’s rule'], ...stages.map(s => [s.id, s.label || s.id])], o?.moveTo || '', { id: part('move'), name: part('move') }), 'Once you approve and send this reply, the tracked item moves to this stage.') : ''}
    ${more(`outcome-${o?.id || ''}`, own, `sending: ${sending}`)}`;
}

/**
 * "Describe the flow" with "✦ Build steps" (`automation-build`). While a run is in flight
 * (`editor.busy`), the button is `disabled` and `aria-busy="true"` with a spinner, and the box is
 * read-only; a failed Build's reason (`editor.buildError`) shows under it.
 */
function describeBox(draft, editor, selected = false) {
  const busy = !!editor?.busy;
  return `<section class="ws-auto-step" id="auto-step-describe" data-step="describe" aria-labelledby="auto-step-describe-title"${selected ? '' : ' hidden'}>
    <header class="ws-auto-step-head"><span class="ws-auto-step-tag">Optional</span><h3 class="ws-auto-step-title" id="auto-step-describe-title"><b>Describe the flow</b></h3></header>
    <div class="ws-auto-describe">
    <label class="ws-field-label" for="auto-describe">Describe the flow</label>
    ${textArea(draft.describe || '', { id: 'auto-describe', name: 'auto-describe', rows: 3, readonly: busy, placeholder: 'e.g. When mail with “budget” in the subject arrives and I’m in To, check the project exists, then approve it or ask the owner.' })}
    <div class="ws-auto-describe-foot">
      ${button('✦ Build steps', { action: 'automation-build', variant: 'magic', size: 'sm', disabled: busy, attrs: { 'aria-busy': busy ? 'true' : undefined } })}
      ${busy ? spinner('Building the steps') : ''}
      <span class="ws-muted ws-hint">Fills the steps. Nothing is saved until you save.</span>
    </div>
    ${editor?.buildError ? `<p class="ws-field-error" role="alert">Couldn't build the steps: ${e(editor.buildError)}</p>` : ''}
    </div>
  </section>`;
}

/**
 * The editor form for the panel, in two parts: `name`, the workflow's name field for the
 * panel's header, and `body`, the step rail ("Describe the flow", one option per step in use,
 * "+ Add step") beside the form pane (the selected step, then Previous / Next). `ctx.zone` is the
 * workspace time zone, `ctx.ai` the `ai_status` answer, `ctx.error` `{field, message}` a sentence
 * from the backend to show at its field, `ctx.chats` the chats to pick from, `ctx.checks` the
 * plugins_request `list_checks` answer and `ctx.editor` the controller's `newEditorState()` for
 * this dialog (its `selected` step; `selectedStep` decides when it is not shown). Every record
 * field keeps its `auto-*` input, so `editorDraft` reads the same FormData; a step not selected,
 * a family or a step not in use stays in the form, hidden, so switching back keeps what was typed.
 */
export function automationEditorParts(draft, { zone = 'UTC', ai = {}, error = null, flows = [], chats = null, checks = null, checkSets = null, editor = null, channels = null, knowledge = null, hours = null } = {}) {
  const channelCtx = { catalog: [], automations: [], pinned: [], ...(channels || {}) };
  const family = FAMILIES.some(([f]) => f === draft.family) ? draft.family : 'schedule';
  const event = eventOf({ ...draft, family });
  const message = !!event && MESSAGE_EVENTS.has(event);
  const mail = event === 'mail_from';
  const interval = draft.cadence === 'interval';
  const action = writeAction(draft, message);
  const replying = action === 'draft' || action === 'reply';
  const outcomes = Array.isArray(draft.outcomes) ? draft.outcomes : [];
  // Outcomes take the place of the report and a reply or post; Decide then holds the instructions.
  const outcomesMode = outcomes.length > 0;
  const added = editor?.added instanceof Set ? editor.added : new Set();
  const layout = editorLayout(draft, { ai, editor, error });
  const more = (key, inner, summary) => moreSection(key, inner, { draft, layout, editor, summary });
  const inLayout = key => layout.some(s => s.key === key);
  const readInUse = layout.find(s => s.key === 'read').shown;
  const checkInUse = inLayout('check');
  const outcomesShown = inLayout('outcomes');
  const trackable = canTrack(draft);
  // A track kept on a trigger that cannot track stays in the form, hidden, so moving back keeps it.
  const track = draft.track || (trackable && added.has('track') ? defaultTrack() : null);
  const briefing = Array.isArray(draft.briefing) ? draft.briefing : null;
  const addable = ADDABLE_STEPS.filter(([key]) => (key === 'briefing' ? family === 'schedule' && !briefing : key === 'read' ? !readInUse : key === 'track' ? trackable && !track : mail && (key === 'check' ? !checkInUse : !outcomesShown)));
  // A reply or post (not a report) is written in your voice from the reply layers and reads no
  // folders, so the vault and the extra reference folders show only where they are read: as
  // native's writes_reply_or_post decides, a post counts only with a target.
  const posts = action === 'post' && !!String(draft.postTarget || '').trim();
  const readsFolders = !!draft.deliver?.report || !(posts || replying);
  const provider = providerLabel(effectiveProfile(draft, ai), ai?.profiles || []);
  const readBox = (key, shown = true, label = READS[key]) => {
    const [text, hint] = label;
    // Boxes that don't apply to this trigger stay in the form, hidden, so switching back keeps them.
    if (!shown) return `<div hidden>${checkbox({ name: 'auto-read', value: key, label: text, checked: !!draft.read?.[key], attrs: { 'data-read': key } })}</div>`;
    // A reply answers the triggering message, so that box is ticked and locked.
    if (key === 'triggerConversation' && replying) {
      return `${checkbox({ name: 'auto-read', value: key, label: text, hint: 'A reply needs the message it answers, so it is always read.', checked: true, attrs: { 'data-read': key, disabled: true } })}<input type="hidden" name="auto-read" value="triggerConversation">`;
    }
    return checkbox({ name: 'auto-read', value: key, label: text, hint, checked: !!draft.read?.[key], attrs: { 'data-read': key } });
  };
  const senderHint = {
    mail_from: ['From', 'Addresses or domains, separated by commas. For example ann@example.com, @example.com', 'name@example.com, @example.com'],
    chat_from: ['From', 'Names as Teams shows them, separated by commas. For example Ann Lee, Bob Stone', 'Ann Lee'],
    channel_message: ['Only from (optional)', 'Names as Teams shows them. Leave it empty for everyone in the channel.', 'Ann Lee'],
    critical: ['Only from (optional)', 'Addresses, domains or Teams names. Leave it empty for every critical item.', 'name@example.com, Ann Lee'],
    message_flagged: ['Only from (optional)', 'Addresses, domains or Teams names. Leave it empty for every flagged message.', 'name@example.com, Ann Lee'],
  }[event] || ['From', '', ''];
  const triggerLabel = FAMILY_OF[event] === 'meeting' ? READS.meeting : event === 'task_overdue' ? READS.task : READS.triggerConversation;
  const scopes = SCOPES[event];
  const count = draft.prompt.length;

  const whenBody = `
      <div class="ws-segmented ws-auto-kind ws-auto2-families" role="group" aria-label="What starts it">
        ${FAMILIES.map(([f, label, iconName]) => `<button type="button" data-action="automation-kind" data-kind="${f}" aria-pressed="${f === family}">${icon(iconName)}${e(label)}</button>`).join('')}
      </div>
      ${shownIf(family === 'schedule', `
        <div class="ws-field-wrap"><span class="ws-field-label" id="auto-days-label">Days</span>
          <div class="ws-auto-days" role="group" aria-labelledby="auto-days-label" id="auto-days"${invalid('auto-days', error)['aria-invalid'] ? ' aria-invalid="true" aria-describedby="auto-days-error"' : ''}>${DAYS.map(([n, label]) => `<label class="ws-day"><input type="checkbox" name="auto-day" value="${n}" data-day="${n}"${draft.days.includes(n) ? ' checked' : ''}><span>${label}</span></label>`).join('')}</div>
          ${errorText('auto-days', error)}
        </div>
        <div class="ws-form-row">
          ${field('Runs', select([['time', 'At a set time'], ['interval', 'Again and again']], interval ? 'interval' : 'time', { id: 'auto-cadence', name: 'auto-cadence', 'data-action': 'automation-form' }))}
          ${errorField(interval ? 'From' : 'Time', textInput({ id: 'auto-time', name: 'auto-time', type: 'time', value: draft.time, ...invalid('auto-time', error) }), '', 'auto-time', error)}
        </div>
        ${shownIf(interval, `<div class="ws-form-row">
          ${errorField('Every', select(minuteOptions(EVERY, draft.everyMins), draft.everyMins, { id: 'auto-every', name: 'auto-every', ...invalid('auto-every', error) }), '', 'auto-every', error)}
          ${errorField('Until (optional)', textInput({ id: 'auto-window-end', name: 'auto-window-end', type: 'time', value: draft.windowEnd, ...invalid('auto-window-end', error) }), 'Leave empty to run until midnight.', 'auto-window-end', error)}
        </div>`)}
        <p class="ws-muted ws-hint ws-auto-zone">${icon('clock')}<span>In ${e(zone)}, your workspace time zone (Settings → General).</span></p>
        ${more('when', switchRow({ name: 'auto-catchup', id: 'auto-catchup', checked: draft.catchUp, label: 'Catch up on a missed run', hint: 'If Connect was closed or asleep at that time, it runs once when Connect is back, within 12 hours.' }))}
      `, 'ws-auto-when')}
      ${shownIf(family === 'message', field('Message', select(eventsOf('message'), draft.events?.message, { id: 'auto-event-message', name: 'auto-event-message', 'data-action': 'automation-form' })), 'ws-auto-when')}
      ${shownIf(family === 'meeting', `${field('Meeting', select(eventsOf('meeting'), draft.events?.meeting, { id: 'auto-event-meeting', name: 'auto-event-meeting', 'data-action': 'automation-form' }))}
        ${shownIf(event === 'meeting_soon', errorField('How long before', select(minuteOptions(BEFORE, draft.beforeMins), draft.beforeMins, { id: 'auto-before', name: 'auto-before', ...invalid('auto-before', error) }), '', 'auto-before', error))}`, 'ws-auto-when')}
      ${shownIf(family === 'flag', field('Event', select(eventsOf('flag'), draft.events?.flag, { id: 'auto-event-flag', name: 'auto-event-flag', 'data-action': 'automation-form' })), 'ws-auto-when')}
      ${shownIf(family === 'manual', `<p class="ws-muted ws-hint">${icon('play')}<span>Runs only when you choose Run now, here or in Reports &amp; Briefings.</span></p>`, 'ws-auto-when')}
      ${scopes ? shownIf(!!event, errorField(event === 'task_overdue' ? 'Whose task' : 'Where', select(scopes, draft.scope || '', { id: 'auto-scope', name: 'auto-scope', ...invalid('auto-scope', error) }), '', 'auto-scope', error)) : `<input type="hidden" name="auto-scope" value="${e(draft.scope || '')}">`}`;

  // The channel picker is drawn once: in the setup screen's open Channels setting, else in Match.
  const record = editor?.view === 'sentence' ? setupRecord(draft) : null;
  const setup = !!record;
  const generic = setup && !editor.blank && !isChannelTracking(record);
  const pickerInSetup = setup && editor.open === 'channels';
  const picker = triggerChannels(draft, channelCtx, { editor, error, setup: pickerInSetup });

  const matchBody = `
        ${shownIf(message, `${errorField(senderHint[0], textInput({ id: 'auto-senders', name: 'auto-senders', value: draft.senders, placeholder: senderHint[2], autocomplete: 'off', ...unresolvedAttrs(editor, 'auto-senders'), ...invalid('auto-senders', error) }), senderHint[1], 'auto-senders', error)}${senderNames(draft, editor)}${unresolvedText(editor, 'auto-senders')}`)}
        ${pickerInSetup ? '' : shownIf(event === 'channel_message', picker)}
        ${errorField(FAMILY_OF[event] === 'meeting' ? 'Only meetings whose title mentions (optional)' : event === 'task_overdue' ? 'Only tasks that mention (optional)' : 'Only when it mentions (optional)', textInput({ id: 'auto-keywords', name: 'auto-keywords', value: draft.keywords, placeholder: 'budget, Q3', autocomplete: 'off', ...invalid('auto-keywords', error) }), 'Words or phrases, separated by commas. Leave it empty to match everything.', 'auto-keywords', error)}
        ${shownIf(mail, `<div class="ws-form-row">
            ${field('Only when I’m in', select(RECIPIENT_FILTERS, draft.recipientFilter || 'anywhere', { id: 'auto-recipient-filter', name: 'auto-recipient-filter' }), 'Group or distribution-list membership doesn’t count.')}
          </div>
          ${switchRow({ name: 'auto-keyword-scope', id: 'auto-keyword-scope', checked: draft.keywordScope === 'subject', label: 'Subject only', hint: 'Matches the words above against the subject only, not the body.' })}`)}
        ${shownIf(message, `${switchRow({ name: 'auto-mention', id: 'auto-mention', checked: draft.mentionOrName, label: 'Only when it @mentions me or uses my name', hint: 'Your names come from Autopilot’s settings and your account.' })}${errorText('auto-mention', error)}
          <div class="ws-auto2-wait">${switchRow({ name: 'auto-unanswered-on', id: 'auto-unanswered-on', checked: draft.unanswered, action: 'automation-form', label: 'Only when I haven’t answered', hint: 'Waits this long after it arrives, then runs if you haven’t replied.' })}
            ${shownIf(draft.unanswered, errorField('Wait', textInput({ id: 'auto-unanswered', name: 'auto-unanswered', type: 'number', min: 5, max: 720, step: 5, value: draft.unansweredMins, inputmode: 'numeric', ...invalid('auto-unanswered', error) }), 'Minutes, from 5 to 720.', 'auto-unanswered', error))}</div>`)}
        ${shownIf(PATTERN_EVENTS.has(event), more('match', patternRows(draft, error) + meaningRows(draft, error)))}`;

  const readBody = `<div class="ws-auto-step-section" id="auto-read">
      <p class="ws-muted ws-hint ws-auto-privacy">${icon('lock')}<span>Claude reads only what you tick. Each run sends it to ${e(provider)}.</span></p>
      <div class="ws-auto-reads">
        ${readBox('triggerConversation', !!event, triggerLabel)}
        ${readBox('senderMail', message, readLabel(draft, 'senderMail'))}
        ${readBox('calendarToday')}
        ${readBox('calendarWeek')}
        ${readBox('calendarPrep')}
        ${readBox('needsReply')}
        ${readBox('waiting')}
        ${readBox('overnightMessages')}
        ${readBox('commitmentsNotes')}
        ${readBox('tasksDue')}
        ${readBox('tasksCompleted', true, readLabel(draft, 'tasksCompleted'))}
        ${readBox('twinActivity')}
      </div>
      ${knowledgeRead(draft, knowledge, readsFolders)}
      ${readsFolders && (draft.extraRefDirs || []).length ? `<p class="ws-muted ws-hint">${icon('folder')}<span>Also reads ${draft.extraRefDirs.length} reference folder${draft.extraRefDirs.length === 1 ? '' : 's'}.</span></p>` : ''}
      ${chatPicker(draft, chats)}
      ${readChannelPicker(draft, channelCtx, !chatPickerShown(draft, chats))}
      ${shownIf(family === 'schedule', more('read', relevanceRows(draft, error)))}
      ${errorText('auto-read', error)}
    </div>`;


  // A tracking flow that runs no Claude needs no instructions (native's `runs_claude`).
  const promptOptional = (!!track && !runsClaude(draft)) || (!!briefing && !briefingChats(draft));
  const instructions = `<div class="ws-field-wrap">
      <span class="ws-auto-label-row"><label class="ws-field-label" for="auto-prompt">${outcomesMode ? 'Instructions for deciding' : promptOptional ? 'Instructions (optional)' : 'Instructions'}</label><span class="ws-auto-label-tools">${helpButton('prompt', '', editor)}<span class="ws-draft-count" data-auto-count>${count.toLocaleString('en-US')} / 4,000</span></span></span>
      ${textArea(draft.prompt, { id: 'auto-prompt', name: 'auto-prompt', rows: 5, maxlength: PROMPT_MAX, placeholder: outcomesMode ? 'What Claude looks for before it picks an outcome.' : 'What should Claude do with what it reads? e.g. List what needs my attention today, most urgent first.', ...invalid('auto-prompt', error) })}
      ${errorText('auto-prompt', error)}
      ${helpSuggestion('prompt', '', editor)}
    </div>
    ${aiSection(draft, ai, error, inner => more(outcomesMode ? 'decide' : 'do', inner))}`;

  const autoBlock = autoBlockOf(draft, mail);
  const outcomesBody = `<div class="ws-auto-outcomes">${outcomes.map((o, i) => outcomeCard(o, i, { editor, error, autoBlock, trackOn: !!track, stages: track?.stages || [], more })).join('')}</div>
    ${outcomes.length ? sendingField(draft) : ''}
    <div class="ws-auto-outcomes-foot">
      ${button('Add outcome', { action: 'automation-add-outcome', iconName: 'plus', size: 'sm' })}
    </div>`;

  const deliverSwitch = (key, label, hint, extra = {}) => switchRow({ name: 'auto-deliver', value: key, data: ['data-deliver', key], checked: !!draft.deliver[key], label, hint, ...extra });
  const deliveries = outcomesMode
    // Native delivers these alongside outcomes; the report and a reply or post leave (`withOutcomeAdded`).
    ? `<input type="hidden" name="auto-category" value="${e(draft.category || '')}">
      ${deliverSwitch('today', 'A card on Today', 'The latest result shows in Automation results on Today.')}
      ${deliverSwitch('notify', 'A notification', 'Quiet hours and focus sessions hold it back.')}
      ${deliverSwitch('stageVaultNote', 'Stage a note in the Knowledge vault', 'A new file in its raw_inbox folder; nothing there is overwritten.')}`
    : `${deliverSwitch('report', 'Publish a report', 'In Reports & Briefings, with figures, sections and suggested tasks.', { action: 'automation-form' })}
      ${shownIf(draft.deliver.report, `<div class="ws-form-row">${errorField('Report kind', select(CATEGORIES, draft.category || '', { id: 'auto-category', name: 'auto-category', ...invalid('auto-category', error) }), '', 'auto-category', error)}</div>
        ${deliverSwitch('createTasks', 'Create tasks from its suggested tasks', 'Added to Tasks as yours; a task you already have is not added twice.')}`)}
      ${deliverSwitch('today', 'A card on Today', 'The latest result shows in Automation results on Today.')}
      ${deliverSwitch('notify', 'A notification', 'Quiet hours and focus sessions hold it back.')}
      ${deliverSwitch('stageVaultNote', 'Stage a note in the Knowledge vault', 'A new file in its raw_inbox folder; nothing there is overwritten.')}
      ${field('Reply or post', select(message ? REPLY_ACTIONS : POST_ACTIONS, action, { id: 'auto-reply', name: 'auto-reply', 'data-action': 'automation-form' }), message ? 'One at a time. Replies and posts go through the Twin’s checks: confidence, risk flags and a live look for your own answer first.' : 'Only a message trigger has a thread to reply in. Posts go through the Twin’s checks first.')}
      ${action === 'reply' || action === 'post' ? `<div class="ws-form-row">
        ${action === 'post' ? errorField('Post to', textInput({ id: 'auto-post-target', name: 'auto-post-target', value: draft.postTarget, placeholder: 'chat:… or channel:team:channel:message', autocomplete: 'off', ...invalid('auto-post-target', error) }), `A chat or a channel thread you name${message ? ', instead of replying in the thread' : ''}. A workflow replies in a channel thread; it can’t start a new channel post.`, 'auto-post-target', error) : ''}
        ${field('Sending', select(SEND_MODES, draft.replyMode || 'ask_approval', { id: 'auto-reply-mode', name: 'auto-reply-mode' }))}
      </div>` : ''}
      ${draft.both ? `<input type="hidden" name="auto-both" value="1">${action === 'post' ? `<p class="ws-inline-note">${icon('info')}<span>Saved with a reply draft as well as a post. It only ever posted, so it opens as the post; saving keeps the post alone.</span></p>` : ''}` : ''}`;
  const doBody = `${outcomesMode ? '' : instructions}
    <div class="ws-auto-step-section" id="auto-deliver">
      ${deliveries}
      ${errorText('auto-deliver', error)}
    </div>`;

  const addStep = addable.length ? `<details class="ws-menu ws-auto-add-step">
      <summary class="ws-btn ws-btn-ghost ws-btn-sm">${icon('plus')}<span>Add step</span></summary>
      <div class="ws-menu-panel" role="menu">${addable.map(([key, label, hint]) => `<button type="button" class="ws-menu-item ws-auto-add-item" role="menuitem" data-action="automation-add-step" data-step="${key}"><strong>${e(label)}</strong><small>${e(hint)}</small></button>`).join('')}</div>
    </details>` : '';
  // A workflow with the setup screen goes back to it from its steps.
  const toSetup = event === 'channel_message' && track ? button('Back to setup', { action: 'automation-view', iconName: 'chevron-left', size: 'sm', variant: 'ghost', attrs: { 'data-view': 'sentence' } }) : '';

  const trackBody = track ? trackStepBody(track, editor, error, event, more) : '';

  const bodies = {
    when: () => whenBody,
    match: () => matchBody,
    read: () => readBody,
    check: () => checksBody(draft.checks, checks) + libraryBody(draft, checkSets, error, editor),
    decide: () => instructions,
    outcomes: () => outcomesBody,
    briefing: () => briefingBody(briefing, flows, draft.id, error),
    track: () => trackBody,
    do: () => doBody,
  };
  const busy = !!editor?.busy;
  const shown = layout.filter(s => s.shown).map(s => s.key);
  const selected = selectedStep(editor, layout);
  const titleCtx = { checks, checkSets, track };
  const titles = Object.fromEntries(layout.map(({ key }) => [key, stepTitleHtml(key, draft, titleCtx)]));
  const unresolvedSteps = unresolvedStepsOf(editor, layout);
  const marks = marksOf(error);
  // One Tab stop (the selected option); Up and Down move between the rest.
  const option = (key, num, title) => `<button ${attrsOf({
    type: 'button', class: 'ws-auto-rail-item', role: 'option', id: `auto-rail-${key}`, 'aria-selected': String(key === selected),
    'data-action': 'automation-select-step', 'data-step': key, 'data-unresolved': unresolvedSteps.has(key) ? 'true' : undefined, tabindex: key === selected ? '0' : '-1',
  })}>${railInner(num, title, marks.filter(m => m.step === key))}</button>`;
  // Only options sit in the listbox: the Steps label names their group, Add step follows the list.
  const rail = `<div class="ws-auto-rail">
      ${toSetup}
      <div class="ws-auto-rail-list" role="listbox" aria-label="Steps">
        ${option('describe', icon('spark'), '<b>Describe the flow</b><small>Optional · Build steps fills the steps</small>')}
        <div class="ws-auto-rail-list" role="group" aria-labelledby="auto-rail-sec"><span class="ws-auto-rail-sec" id="auto-rail-sec" role="presentation">Steps</span>
        ${shown.map((key, i) => option(key, i + 1, titles[key])).join('\n        ')}
        </div>
      </div>
      ${generic ? '' : addStep}
    </div>`;
  const at = shown.indexOf(selected);
  const [prev, next] = at < 0 ? [] : [shown[at - 1], shown[at + 1]];
  const pager = at < 0 ? '' : `<div class="ws-auto-pager">
        ${prev ? button(`Previous: ${STEP_LABELS[prev]}`, { action: 'automation-step-prev', iconName: 'chevron-left', variant: 'ghost' }) : '<span></span>'}
        ${next ? button(`Next: ${STEP_LABELS[next]}`, { action: 'automation-step-next', iconRight: 'chevron-right' }) : ''}
      </div>`;
  const name = errorField('Workflow name', textInput({ id: 'auto-name', name: 'auto-name', value: draft.name, maxlength: NAME_MAX, placeholder: 'Name this workflow', autocomplete: 'off', readonly: busy, ...invalid('auto-name', error) }), '', 'auto-name', error);
  // The draft names what Claude is told and what comes out apart, so the Do form shows one at a time.
  const only = generic && !outcomesMode && !briefing ? editor.only || 'result' : '';
  const onlyTitle = { prompt: 'Instructions', result: 'Result' }[only];
  const pipeline = `<fieldset class="ws-auto-pipeline" id="auto-pipeline"${only ? ` data-only="${only}"` : ''} aria-label="Steps"${busy ? ' disabled aria-busy="true"' : ''}>
        ${layout.map(({ key, shown: inUse }) => stepCard(key, { editor, error, title: generic ? `<b>${e((key === 'do' && onlyTitle) || STEP_LABELS[key])}</b>` : titles[key], body: bodies[key](), shown: inUse, selected: key === selected, number: shown.indexOf(key) + 1, total: shown.length })).join('\n        ')}
      </fieldset>`;
  const body = `<input type="hidden" name="auto-id" value="${e(draft.id)}">
    <input type="hidden" name="auto-enabled" value="${draft.enabled ? 'true' : 'false'}">
    <input type="hidden" name="auto-family" value="${family}">
    <input type="hidden" name="auto-template" value="${e(draft.templateId || '')}">
    <input type="hidden" name="auto-sender-days" value="${e(draft.senderDays || 7)}">
    <input type="hidden" name="auto-completed-days" value="${e(draft.completedDays || 7)}">
    ${(draft.extraRefDirs || []).map(p => `<input type="hidden" name="auto-ref-dir" value="${e(p)}">`).join('')}
    ${setup ? setupView(draft, record, {
    ...channelCtx, zone, hours, editor, error, channelsHtml: pickerInSetup ? picker : '', stepHtml: generic ? `${pipeline}${addStep}` : '',
    sayHtml: editor.blank ? '' : draftSay(draft, { ai, editor, error, checks, checkSets, channels: channelCtx, hours }), testHtml: editor.blank ? '' : testPane(draft, editor, zone),
  }) : ''}
    ${setup ? '<div hidden>' : ''}${rail}
    ${generic ? '' : `<div class="ws-auto-pane">
      ${setup ? '' : describeBox(draft, editor, selected === 'describe')}
      ${pipeline}
      ${pager}
    </div>`}${setup ? '</div>' : ''}`;
  return { name, body };
}

/** How the common "leave replies out" subject pattern is written. */
const REPLY_PATTERN = /^\^(\\s\*)?(\((\?:)?)?re\b/i;
/** A pattern filter in words. */
const patternWords = p => (p.negate && p.field === 'subject' && REPLY_PATTERN.test(p.pattern) ? 'not a reply'
  : `${p.field} ${p.negate ? 'without' : 'with'} the pattern “${p.pattern}”`);
/** " · " lists read as a sentence. */
const inWords = text => text.replaceAll(' · ', ', ');

/**
 * A workflow of any kind but channel tracking as a draft in plain words (`sayHtml`'s pieces): each
 * step in use is one highlighted part that opens its form, `bad` while a value is missing or Build
 * could not work it out.
 */
export function draftPieces(draft, ctx = {}) {
  const { ai, editor = null, error = null } = ctx;
  const layout = editorLayout(draft, { ai, editor, error });
  const shown = new Set(layout.filter(s => s.shown).map(s => s.key));
  const flagged = new Set([...unresolvedStepsOf(editor, layout), ...marksOf(error).map(m => m.step)]);
  const record = setupRecord(draft);
  const { runs, out, sends } = claudeWords(record);
  // A reply always reads the message it answers, whether or not its box is ticked (`toAutomation`).
  const reads = { ...draft, read: { ...draft.read, triggerConversation: !!(record.read || draft.read)?.triggerConversation } };
  const title = key => stepTitle(key, key === 'read' ? reads : draft, ctx);
  const part = (key, text = null, bad = false) => {
    const t = title(key);
    return { step: key, text: text ?? inWords([t.text, t.placeholder].filter(Boolean).join(' ')), bad: bad || flagged.has(key) || (text === null && !!t.placeholder) };
  };
  const family = FAMILIES.some(([f]) => f === draft.family) ? draft.family : 'schedule';
  const event = eventOf({ ...draft, family });
  const pieces = family === 'schedule' ? [part('when', inWords(whenSummary(draft, family, event)))]
    : [{ text: 'When ' }, part('when', inWords(title('when').text).replace(/ from a (sender|person)$/, ''))];
  if (shown.has('match')) {
    const t = title('match');
    const free = t.text === 'everything it sees';
    const { patterns = [] } = record.trigger || {};
    const more = [...patterns.map(patternWords), ...(record.meaning ? [`about “${record.meaning.description}”`] : [])];
    const text = [...(free && more.length ? [] : [free ? 'no filter' : inWords([t.text, t.placeholder].filter(Boolean).join(' '))]), ...more].join(', ');
    pieces.push({ text: free ? ', with ' : ' ' }, part('match', text, !!t.placeholder));
  }
  const claude = runs && !record.briefing;
  if (shown.has('read') && (claude || title('read').text)) pieces.push({ text: ', Claude reads ' }, part('read'));
  if (shown.has('check')) pieces.push({ text: ', checks ' }, part('check', inWords([title('check').text, title('check').placeholder].filter(Boolean).join(' ')).replace(/^Set /, ''), !!title('check').placeholder));
  pieces.push({ text: '.' });
  if (shown.has('briefing')) pieces.push({ text: ' It writes ' }, part('briefing'), { text: '.' });
  if (shown.has('decide')) pieces.push({ text: ' Claude ' }, part('decide', `picks one of ${plural((draft.outcomes || []).length, 'outcome')}`));
  if (shown.has('outcomes')) pieces.push({ text: shown.has('decide') ? ': ' : ' Outcomes: ' }, part('outcomes'), { text: '.' });
  if (claude && !shown.has('decide')) {
    const told = !!String(draft.prompt || '').trim();
    pieces.push({ text: ' Claude follows ' }, { ...part('do', told ? 'your instructions' : 'no instructions yet', !told), bad: !told, key: 'prompt', only: 'prompt' }, { text: '.' });
  }
  if (shown.has('track')) pieces.push({ text: ' It follows each conversation through ' }, part('track', plural((draft.track?.stages || []).length, 'stage')), { text: '.' });
  const gives = out.filter(w => !w.startsWith('picks one of'));
  if (gives.length || !shown.has('decide')) pieces.push({ text: ' It ' }, { ...part('do', gives.length ? listWords(gives) : 'keeps the result in the Audit Log only'), only: 'result', bad: false }, { text: '.' });
  const alone = record.deliver?.writeReplyMode === 'auto_confident' || (record.outcomes || []).some(o => o.sendMode === 'auto_confident');
  pieces.push({ text: !sends ? ' Nothing is sent to anyone else.' : alone ? '' : ' Nothing goes out without your approval.' });
  return pieces;
}
const listWords = items => (items.length > 1 ? `${items.slice(0, -1).join(', ')} and ${items.at(-1)}` : items[0]);

/** The draft in words with its parts highlighted, as the setup screen shows it. */
export function draftSay(draft, ctx) {
  const record = setupRecord(draft);
  const layout = editorLayout(draft, ctx);
  return sayHtml(record, { ...ctx.channels, hours: ctx.hours, editor: ctx.editor, selected: selectedStep(ctx.editor, layout), only: ctx.editor?.only || 'result' }, isChannelTracking(record) ? [] : draftPieces(draft, ctx));
}

/** What a test depends on: the record without its name, words and switch. '' while it cannot be made. */
export function testedOf(draft) {
  try {
    const { name: _n, description: _d, enabled: _e, ...rest } = toAutomation(draft);
    return JSON.stringify(rest);
  } catch { return ''; }
}
/** The test under the draft; a channel workflow without Claude has its live list instead. */
export function testPane(draft, editor, zone) {
  const record = setupRecord(draft);
  if (isChannelTracking(record) && !claudeWords(record).runs) return '';
  return testView(editor.test, { record, summaryHtml, zone, stale: !!editor.test.result && editor.test.ranFor !== testedOf(draft) });
}

/** The steps holding a field Build couldn't fill: they carry the amber mark in the rail (AC19). */
function unresolvedStepsOf(editor, layout) {
  return new Set((editor?.unresolved || []).map(u => {
    const id = unresolvedId(u);
    return id.startsWith('auto-step-') ? id.slice(10) : problemStep({ target: id, field: u?.field }, layout);
  }));
}

/** The shown rail options' insides and amber marks (`[{key, inner, unresolved}]`), as the redraw draws them: what typing patches. */
export function railParts(draft, { ai = {}, editor = null, error = null, checks = null, checkSets = null } = {}) {
  const layout = editorLayout(draft, { ai, editor, error });
  const added = editor?.added instanceof Set ? editor.added : new Set();
  const track = draft.track || (canTrack(draft) && added.has('track') ? defaultTrack() : null);
  const marks = marksOf(error);
  const unresolved = unresolvedStepsOf(editor, layout);
  return layout.filter(s => s.shown).map((s, i) => ({
    key: s.key, inner: railInner(i + 1, stepTitleHtml(s.key, draft, { checks, checkSets, track }), marks.filter(m => m.step === s.key)), unresolved: unresolved.has(s.key),
  }));
}

/** The whole editor form as one string (the name, then the rail and the pane): what a browser would send back. */
export const automationEditor = (draft, ctx = {}) => {
  const { name, body } = automationEditorParts(draft, ctx);
  return name + body;
};
