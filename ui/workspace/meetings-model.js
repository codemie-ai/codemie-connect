// The Meetings page's pure model (spec "Meetings page", "Transcript states"): which calendar
// events are meetings, where each one's transcript stands (`meetingState`), the list's lanes and
// counts, the job running for a meeting (`runOf`), the badges' legend, and the JS mirrors of
// native's template choice (`resolveTemplate`, src-tauri/src/workspace/meetings/templates.rs) and
// glossary reading (`parseGlossary`, `parseTags`, meetings/glossary.rs), which must give the same
// answers as the contract fixtures native writes. Also the page's hash, `#/meetings/<id>/<tab>`.
import { can } from './selectors.js';
import { isLeave } from './calendar-model.js';
import { dayKey, lastFolder } from './format.js';
import { tasksOf } from './tasks-model.js';

export const TABS = ['notes', 'transcript', 'tasks', 'files'];

/** A meeting's tabs: all four once it has a transcript (saved, being saved, found in Teams, or
 *  recorded on this computer while recording is on) or, while recording is on, a recording part
 *  in any state (`recWait`: its live lines, progress or failure show in them); none before (its
 *  explainer card says why and what to do). Who was there is the header's popover. */
export function tabsOf(m) {
  if (!m) return [];
  const saving = m.run?.kind === 'transcript_download' || m.run?.kind === 'meeting_notes';
  return saving || m.recorded || m.recWait || ['available', 'downloaded', 'ready', 'failed'].includes(m.state) ? TABS : [];
}

/** While recording is on, a meeting's parts with none transcribed yet: `recording` while one
 *  records, else `transcribing` while one waits for or runs its final pass, else `failed`; null
 *  with no parts or a part ready. */
export function recWaitOf(parts) {
  if (!parts.length || parts.some(x => x.state === 'ready')) return null;
  if (parts.some(x => x.state === 'recording')) return 'recording';
  return parts.some(x => x.state === 'transcribing') ? 'transcribing' : 'failed';
}

/** Every state a meeting shows, with the label and tone of its status text. `downloading` and
 *  `processing` are never stored: they are a meeting whose save or notes job is running. */
export const STATES = {
  upcoming: { label: 'Upcoming', tone: 'muted' },
  pending: { label: 'Waiting for Teams', tone: 'info' },
  available: { label: 'Saving the transcript', tone: 'info' },
  downloading: { label: 'Saving the transcript…', tone: 'info' },
  downloaded: { label: 'No notes yet', tone: 'purple' },
  processing: { label: 'Making notes…', tone: 'purple' },
  ready: { label: 'Notes ready', tone: 'success' },
  failed: { label: 'Notes failed', tone: 'error' },
  blocked: { label: 'Teams blocked access', tone: 'warning' },
  none: { label: 'No transcript', tone: 'muted' },
  offline: { label: 'Not a Teams meeting', tone: 'muted' },
};

/** The list's filter menu: [id, label]. */
export const FILTERS = [['all', 'All meetings'], ['needs', 'Needs you'], ['ready', 'With notes'], ['upcoming', 'Coming up']];

/** The transcript badge the calendar and Today show: [id, label, icon]. */
export const LEGEND = [
  ['ready', 'Notes ready', 'sparkles'],
  ['process', 'Transcript to process', 'transcript'],
  ['busy', 'Working on it', 'refresh'],
  ['attention', 'Needs you', 'alert'],
  ['auto', 'Notes after the meeting', 'automations'],
];

/** Which legend group a state belongs to: a running job is always "Working on it"; a meeting
 *  waiting while transcripts are off (`paused`) needs the person. */
export function legendOf(state, { busy = false, auto = false, paused = false } = {}) {
  if (busy) return 'busy';
  if (paused) return 'attention';
  if (state === 'pending') return 'busy';
  if (state === 'ready') return 'ready';
  if (state === 'available' || state === 'downloaded') return 'process';
  if (state === 'failed' || state === 'blocked') return 'attention';
  if (state === 'upcoming' && auto) return 'auto';
  return null;
}

/** The meetings hidden from the list (`codemie.meetings.hidden`, a window preference): ids and
 *  the series of recurring meetings (the event's `seriesId`). Anything else reads as none. */
export function readHidden(value) {
  const list = x => (Array.isArray(x) ? [...new Set(x.filter(v => typeof v === 'string' && v))] : []);
  const v = value && typeof value === 'object' && !Array.isArray(value) ? value : {};
  return { ids: list(v.ids), series: list(v.series) };
}

/** The series of a recurring meeting (Graph's `seriesMasterId`), or null. */
export const seriesOf = m => m?.ev?.data?.seriesId || m?.rec?.data?.seriesId || null;

/** Whether a meeting is hidden from the list, by its id or its series. */
export function isHidden(m, hidden) {
  if (!m || !hidden) return false;
  const series = seriesOf(m);
  return (hidden.ids || []).includes(m.id) || (!!series && (hidden.series || []).includes(series));
}

/** The Meetings page's view state (only view state lives in the window: meetings are native's). */
export const newMeetingsView = ({ hidden = null, gapSeen = 0, batchVault = '', recNotesClosed = [] } = {}) => ({
  filter: 'all', q: '', selected: null, tab: 'notes', showNone: false, compare: false, focusLine: null,
  // Hidden meetings (a preference) and whether they show greyed; the search field; folded days
  // (day key → true) and the folded Needs you card, for the session; the row's right-click menu.
  hidden: readHidden(hidden), showHidden: false, searchOpen: false, folded: {}, needsFolded: false, rowMenu: null,
  // The newest caught-up gap the person closed the catch-up line for (`codemie.meetings.gapSeen`,
  // a preference, unix seconds).
  gapSeen: Number(gapSeen) || 0,
  // The vault the "Make notes for…" picker last sent notes to (`codemie.meetings.batchVault`, a
  // preference): '' each meeting's own, a vault id, or 'off'.
  batchVault: typeof batchVault === 'string' ? batchVault : '',
  // The recording problem notes the person closed, as `stamp:track` keys
  // (`codemie.meetings.recNotesClosed`, a preference; the newest 200).
  recNotesClosed: Array.isArray(recNotesClosed) ? recNotesClosed.filter(k => typeof k === 'string').slice(-200) : [],
  // The document editor ({meetingId, docId, version, rev, draft, conflict, mine}), the document
  // shown per meeting, the second one in Side by side, an earlier version being read, the
  // transcript's search and speaker filter, and the meeting whose whole guest list is shown.
  editing: null, docView: {}, compareWith: {}, version: {}, tq: '', speaker: '', peopleAll: null,
  // A recorded meeting's transcript source: 'best' (Best of both), 'teams' or 'recording'.
  trSource: '',
  // The meeting whose long transcript is drawn whole ("Show every line"), else ''.
  trWhole: '',
  // The Notes tab's Make notes form by meeting id ({templateId, wishes, findTasks, remember}, each
  // only once changed), so a background render shows what was chosen and typed.
  makeForm: {},
});

const dataOf = x => (x && typeof x === 'object' && 'data' in x ? x.data : x) || null;
const timeOf = v => {
  const t = Date.parse(v);
  return Number.isFinite(t) ? t : NaN;
};
const lower = v => (typeof v === 'string' ? v : '').trim().toLowerCase();
const hasLink = d => typeof d?.joinUrl === 'string' && d.joinUrl.trim() !== '';

/** A meeting as plugins' call slots get it (Echo's call): `{name, stamp, title, started_at, notes,
 *  profile, memo, threads, client}`, named by its saved folder (`name`, its folder's own name;
 *  `stamp`, the folder's `YYYY-MM-DD_HHMMSS` start as Connect names folders), or null before the
 *  meeting has a folder. `notes`: it has notes to read. */
export function callOfMeeting(m) {
  const folder = typeof m?.rec?.data?.folder === 'string' ? m.rec.data.folder : '';
  const name = lastFolder(folder);
  if (!name || name.length > 600) return null;
  const stamp = /^\d{4}-\d{2}-\d{2}_\d{6}/.exec(name)?.[0] || name;
  const docs = Array.isArray(m.rec.data.docs) ? m.rec.data.docs : [];
  return {
    name, stamp, title: String(m.title || '').slice(0, 2000),
    started_at: Number.isFinite(m.start) ? new Date(m.start).toISOString().replace(/\.\d{3}Z$/, 'Z') : null,
    notes: docs.length > 0, profile: null, memo: false, threads: [], client: null,
  };
}

/** A Teams (online) meeting: Graph says so, or it has a join link. */
export const isOnline = d => hasLink(d) || d?.isOnlineMeeting === true;

/** Native stops waiting for a transcript two hours after the meeting ended (transcripts.rs `STOP_AFTER`). */
export const STOP_AFTER_MS = 2 * 3_600_000;
/** Errors that pass by themselves: native's round asks Teams again (round.rs `RETRYABLE`). */
export const RETRYABLE = ['throttled', 'offline', 'provider', 'needs_login'];
/** How long native retries a caught-up check that didn't get through (round.rs `RETRY_FOR`). */
const RETRY_FOR_MS = 24 * 3_600_000;

/** A caught-up check that didn't get through and that native still asks Teams again about. */
const missedRetrying = (r, now) => !!r?.missed && r.state === 'none' && RETRYABLE.includes(r.error?.code)
  && now - Number(r.missed.at) * 1000 < RETRY_FOR_MS;

/**
 * Where a meeting's transcript stands. A record says (`event`, `record`: records or their data);
 * a record still marked upcoming after the meeting ended, or none at all, is derived: `upcoming`
 * until it ends, `offline` without a Teams meeting, `none` for meetings the background round never
 * checks (declined, cancelled, all-day, no Teams link, transcripts off), `pending` until a day
 * after the end, then `none`.
 */
export function meetingState(event, record, now = Date.now(), transcriptsOn = true) {
  const r = dataOf(record);
  const d = dataOf(event) || r || {};
  const end = timeOf(d.end ?? r?.end);
  const ended = Number.isFinite(end) && end <= now;
  // Leave is never asked about in Teams (watch.rs `teams_meeting`).
  const leave = isLeave(d);
  // A caught-up check that didn't get through is still being asked about, for a day.
  if (!leave && missedRetrying(r, now)) return 'pending';
  // A stored `pending` past the day of waiting is `none`, as the round makes it when it runs.
  if (r?.state === 'pending' && ended && (leave || now - end >= STOP_AFTER_MS)) return 'none';
  // Native stores an in-person meeting as `offline` from its record's start (recording it makes
  // one): until its end it is upcoming, as one without a record is.
  const early = r?.state === 'offline' && !ended;
  if (r?.state && STATES[r.state] && !(r.state === 'upcoming' && ended) && !early) return r.state;
  if (!ended) return 'upcoming';
  if (!isOnline(d)) return 'offline';
  if (lower(d.response) === 'declined' || d.cancelled === true || d.allDay === true || leave || !hasLink(d) || !transcriptsOn) return 'none';
  return now - end < STOP_AFTER_MS ? 'pending' : 'none';
}

/** Transcripts are read when the account allows both Graph scopes (graph.rs `transcripts_permitted`). */
export const transcriptsAllowed = s => can(s, 'meetings') && can(s, 'transcripts');

/**
 * A meeting record's two errors: `save` (why the last save from Teams failed, `cancelled` when
 * the person stopped it) and `notes` (why the last notes run failed). An older record has one
 * `lastError`, read as native's `split_legacy_error` reads it: a `ready` or `failed` meeting's
 * as the notes run's, any other as the save's.
 */
export function meetingErrors(record) {
  const r = dataOf(record) || {};
  if ('saveError' in r || 'notesError' in r) return { save: r.saveError || null, notes: r.notesError || null };
  const old = r.lastError || null;
  return ['ready', 'failed'].includes(r.state) ? { save: null, notes: old } : { save: old, notes: null };
}

/** The organizer and everyone invited (not rooms), each once, as `{name, address}`. */
export function attendeesOf(d) {
  const seen = new Set();
  const out = [];
  for (const p of [d?.organizer, ...(Array.isArray(d?.attendees) ? d.attendees : [])]) {
    if (!p || typeof p !== 'object' || p.type === 'resource') continue;
    const address = String(p.address || '').trim();
    const name = String(p.name || '').trim();
    const key = (address || name).toLowerCase();
    if (!key || seen.has(key)) continue;
    seen.add(key);
    out.push({ name: name || address, address });
  }
  return out;
}

/** "Parnell" for jeroen@parnell.com: a guest's company, from the part of the domain before its
 *  ending; nothing for people at `myDomain`. */
export function companyOf(address, myDomain = '') {
  const domain = lower(String(address || '').split('@')[1]);
  if (!domain || domain === lower(myDomain)) return '';
  const labels = domain.split('.').filter(Boolean);
  const name = labels.length > 1 ? labels[labels.length - 2] : labels[0];
  return name ? name.charAt(0).toUpperCase() + name.slice(1) : '';
}

/** Who was invited, by name: `{name, address, organizer, me, company}`, the organizer first. */
export function peopleOf(s, d) {
  const myAddress = lower(s?.connection?.email);
  const myName = lower(s?.connection?.displayName);
  const myDomain = myAddress.split('@')[1] || '';
  const organizer = lower(d?.organizer?.address) || lower(d?.organizer?.name);
  return attendeesOf(d).map(p => {
    const me = (!!myAddress && lower(p.address) === myAddress) || (!p.address && !!myName && lower(p.name) === myName);
    return { ...p, organizer: (lower(p.address) || lower(p.name)) === organizer, me, company: me ? '' : companyOf(p.address, myDomain) };
  });
}

/** A calendar event that is a meeting: a Teams meeting, or one with other people in it. */
const meetingLike = d => !d.cancelled && !d.allDay && !isLeave(d) && (isOnline(d) || (Array.isArray(d.attendees) && d.attendees.some(a => a && a.type !== 'resource')));

/** A meeting record with something to keep reachable, not only settings. */
const hasContent = d => ['docs', 'recordings', 'transcriptIds'].some(k => d?.[k]?.length) || !!d?.imported || !!d?.folder;

/** Whether an event is on the Meetings page: one with a record or meeting-like; leave only while
 *  its record has content. */
export const isListed = (data, rec) => (isLeave(data) ? hasContent(rec?.data) : !!rec || meetingLike(data));

// ---------------------------------------------------------------- runs

const RUN_KINDS = ['meeting_notes', 'transcript_download', 'transcript_check'];

function runInfo(job) {
  const p = job.payload || {};
  const steps = Array.isArray(p.steps) ? p.steps.map(String) : [];
  const step = typeof p.step === 'string' && p.step ? p.step : null;
  return {
    id: job.id, kind: job.kind, state: job.state, step, steps, index: Math.max(0, steps.indexOf(step)), total: steps.length,
    templateId: p.templateId || null, auto: p.auto === true,
  };
}

/** Each meeting's queued or running job (notes first, then a save, then a check). */
export function runsOf(s) {
  const out = new Map();
  for (const j of s.jobs || []) {
    if (!RUN_KINDS.includes(j.kind) || !['queued', 'running'].includes(j.state)) continue;
    const id = j.payload?.meetingId;
    if (!id) continue;
    const prev = out.get(id);
    if (prev && RUN_KINDS.indexOf(prev.kind) <= RUN_KINDS.indexOf(j.kind)) continue;
    out.set(id, runInfo(j));
  }
  return out;
}

/** The job running (or waiting to run) for a meeting with its `step` among `steps`; null when
 *  nothing runs. */
export const runOf = (s, meetingId) => runsOf(s).get(meetingId) || null;

// ---------------------------------------------------------------- previews
// What a Meetings write does, shown before native has it: the store lays it over the snapshot
// until the snapshot after the write lands (store.js `optimistic`). Each mirrors native: null
// when there is nothing to show.

/** `snapshot` with the meeting record `id` replaced by `next(data)`; a meeting without one gets
 *  one made from its event, as native's `current` makes it. Null when neither is there. */
function withMeeting(snapshot, id, next) {
  const records = snapshot.records.slice();
  const i = records.findIndex(r => r.kind === 'meeting' && r.id === id);
  if (i >= 0) {
    records[i] = { ...records[i], data: next({ ...records[i].data }) };
    return { ...snapshot, records };
  }
  const ev = id ? records.find(r => r.kind === 'event' && r.id === id) : null;
  if (!ev) return null;
  records.push({ id, kind: 'meeting', connectionId: ev.connectionId, workspaceId: ev.workspaceId, source: ev.source, revision: 'preview', updatedAt: ev.updatedAt, data: next({}) });
  return { ...snapshot, records };
}

/** notes_ops.rs `meeting_set`: the meeting's template and its automatic-notes switch; null goes
 *  back to the rule or setting. */
export const previewMeetingSet = (snapshot, data) => withMeeting(snapshot, data?.meetingId, d => {
  for (const key of ['template', 'auto', 'knowledgeVault']) {
    if (!Object.hasOwn(data, key)) continue;
    if (data[key] === null || data[key] === '') delete d[key];
    else d[key] = data[key];
  }
  // "Not now" on the late Teams transcript's banner (a recorded meeting).
  if (data.teamsAfterNotes === false) delete d.teamsAfterNotes;
  return d;
});

/** docs.rs Make main and delete: the main document, and the next one becoming main when it goes
 *  (none left: the meeting has no notes yet). Editing and versions read the files: no preview. */
export function previewMeetingDoc(snapshot, data) {
  if (!['main', 'delete'].includes(data?.action)) return null;
  const rec = snapshot.records.find(r => r.kind === 'meeting' && r.id === data.meetingId);
  if (!(rec?.data?.docs || []).some(d => d.id === data.docId)) return null;
  return withMeeting(snapshot, data.meetingId, d => {
    if (data.action === 'main') return { ...d, main: data.docId };
    const docs = d.docs.filter(x => x.id !== data.docId);
    const main = docs.some(x => x.id === d.main) ? d.main : docs[0]?.id ?? null;
    return { ...d, docs, main, state: !docs.length && d.state === 'ready' ? 'downloaded' : d.state };
  });
}

/** Make notes (`meeting_notes`) or Try again / Download again (`transcript_download`): the
 *  meeting's run, queued, so its progress line shows at once. */
export const previewRun = kind => (snapshot, data, { operationId = 'run' } = {}) => {
  if (!data?.meetingId) return null;
  const job = {
    id: `preview:${operationId}`, kind, key: `${kind}:${operationId}`, state: 'queued', attempts: 0, dueAt: Math.floor(Date.now() / 1000),
    workspaceId: snapshot.settings?.activeWorkspace ?? null, connectionId: snapshot.connection?.id ?? null, result: null,
    payload: { meetingId: data.meetingId, ...(data.templateId ? { templateId: data.templateId } : {}) },
  };
  return { ...snapshot, jobs: [job, ...(snapshot.jobs || [])] };
};

/** Stop (`job_cancel`): the job ends at once, so its progress line goes. */
export function previewJobCancel(snapshot, data) {
  const jobs = snapshot.jobs || [];
  const i = jobs.findIndex(j => j.id === data?.id && ['queued', 'running'].includes(j.state));
  if (i < 0) return null;
  const next = jobs.slice();
  next[i] = { ...jobs[i], state: 'cancelled' };
  return { ...snapshot, jobs: next };
}

/** The newest failed notes job of a meeting (its template is what Try again runs again). */
export function failedNotesJob(s, meetingId) {
  return (s.jobs || []).filter(j => j.kind === 'meeting_notes' && j.payload?.meetingId === meetingId && ['failed', 'blocked'].includes(j.state))
    .sort((a, b) => (b.dueAt || 0) - (a.dueAt || 0))[0] || null;
}

// ---------------------------------------------------------------- the list

/** Every meeting the snapshot knows: the calendar's meetings and the meeting records (one whose
 *  event left the calendar too), each `{id, ev, rec, title, start, end, ended, online, state, run}`. */
export function meetingItems(s, now = Date.now()) {
  const on = transcriptsAllowed(s);
  const recOn = !!s.features?.includes('recording');
  const waiting = s.connection && s.connection.status !== 'connected' ? 'signin' : 'off';
  const runs = runsOf(s);
  const records = new Map();
  const events = new Map();
  for (const r of s.records || []) {
    if (r.kind === 'meeting') records.set(r.id, r);
    else if (r.kind === 'event') events.set(r.id, r);
  }
  const item = (ev, rec) => {
    const d = ev?.data || {};
    const r = rec?.data || {};
    const start = timeOf(d.start ?? r.start);
    const end = timeOf(d.end ?? r.end);
    const id = ev?.id || rec.id;
    // Transcribed from a recording on this computer (only while the recording feature is on): it
    // has a transcript, so without notes it waits for them as a saved one does.
    const parts = recOn && Array.isArray(r.recordings) ? r.recordings.filter(Boolean) : [];
    const recorded = parts.some(x => x.state === 'ready');
    const recWait = recWaitOf(parts);
    // An ad-hoc call never waits for Teams, which keeps no transcript of it.
    const stored = recOn && r.adhoc && meetingState(ev, rec, now, on) === 'pending' ? 'none' : meetingState(ev, rec, now, on);
    // An in-person meeting recorded in the room too (`offline`: no Teams transcript to wait for).
    const state = recorded && ['pending', 'none', 'offline'].includes(stored) && !(Array.isArray(r.docs) && r.docs.length) ? 'downloaded' : stored;
    const run = runs.get(id) || null;
    const recording = recOn && s.recorder?.state === 'recording' && s.recorder.meetingId === id;
    return {
      id, ev, rec, title: d.title || r.title || 'Untitled meeting', start, end, ended: Number.isFinite(end) && end <= now,
      // A Teams meeting on now by its calendar times: Check now may find it ended early.
      live: start <= now && !(end <= now) && hasLink(d),
      // On now: by its calendar times while it is still upcoming (not once its transcript is found,
      // a call that ended early; an all-day, cancelled or declined one isn't), or being recorded
      // on this computer, a call past its end included. The list shows these first.
      onNow: recording || (state === 'upcoming' && start <= now && now < end && d.allDay !== true && d.cancelled !== true && lower(d.response) !== 'declined'),
      ...(recording ? { recording: true } : {}),
      online: ev ? isOnline(d) : r.state !== 'offline', state, run,
      // Found or waiting for Teams, but nothing can get it now: why (`signin` while Microsoft
      // needs the person to sign in again, `off` while reading transcripts is off), else null.
      paused: !on && !run && (state === 'available' || state === 'pending') ? waiting : null,
      // Ended without a transcript because Connect never asked Teams: Check now may find one.
      unchecked: on && neverChecked(d, rec ? r : null, state, end, now),
      // The gap it was caught up from (`{from, to, at}`, unix seconds), or null.
      missed: r.missed || null,
      ...(recorded ? { recorded: true } : {}),
      ...(recWait ? { recWait } : {}),
      // Record now's call in any app (native `Adhoc.any_call`): no Teams meeting, so nothing
      // names Teams for it.
      ...(!ev && r.adhoc?.anyCall === true ? { call: true } : {}),
    };
  };
  const out = [];
  for (const ev of events.values()) {
    const rec = records.get(ev.id) || null;
    if (!isListed(ev.data || {}, rec)) continue;
    out.push(item(ev, rec));
  }
  for (const rec of records.values()) if (!events.has(rec.id)) out.push(item(null, rec));
  return out.filter(m => Number.isFinite(m.start));
}

/** A Teams meeting that ended as `none` with no check that settled it: no record, a last check
 *  before its end, or a last check that never got Teams' answer (offline, throttled). */
function neverChecked(d, r, state, end, now) {
  if (state !== 'none' || !(end <= now) || !hasLink(d)) return false;
  if (lower(d.response) === 'declined' || d.cancelled === true || d.allDay === true) return false;
  if (!r) return true;
  if (RETRYABLE.includes(r.error?.code)) return true;
  return !Number.isFinite(r.checkedAt) || r.checkedAt * 1000 < end;
}

const IN_LANE = {
  // By state, not by `online`: an in-person meeting whose transcript was imported has one too.
  // A meeting still waiting for Teams has no transcript yet: it shows with the switch, as `none`.
  // One with a recording part shows: its transcript is being made, or failed.
  all: (m, showNone) => m.ended && (showNone || !!m.recWait || !['none', 'offline', 'upcoming', 'pending'].includes(m.state)),
  process: m => (m.state === 'available' || m.state === 'downloaded') && !m.paused,
  ready: m => m.state === 'ready',
  attention: m => m.state === 'failed' || m.state === 'blocked' || !!m.paused || m.recWait === 'failed',
  upcoming: m => m.state === 'upcoming',
};
// Needs you: a transcript without notes, or something only the person can sort out.
IN_LANE.needs = m => IN_LANE.process(m) || IN_LANE.attention(m);

/** Whether a meeting shows in a lane. */
export const inLane = (m, filter, showNone = false) => (IN_LANE[filter] || IN_LANE.all)(m, showNone);

/** Whether a meeting matches the search: its title or anyone invited (name or address). */
export function matches(m, q) {
  const needle = lower(q);
  if (!needle) return true;
  const d = m.ev?.data || m.rec?.data || {};
  return lower(m.title).includes(needle) || attendeesOf(d).some(p => lower(p.name).includes(needle) || lower(p.address).includes(needle));
}

/** The list for a lane and a search: upcoming soonest first, the rest newest first. `items` may
 *  be given when they were computed already. */
export function meetingRows(s, filter = 'all', q = '', showNone = false, now = Date.now(), items = meetingItems(s, now)) {
  const lane = IN_LANE[filter] ? filter : 'all';
  return items.filter(m => inLane(m, lane, showNone) && matches(m, q))
    .sort((a, b) => (lane === 'upcoming' ? a.start - b.start : b.start - a.start) || String(a.id).localeCompare(String(b.id)));
}

/** What the menus, the sidebar and Today count: to do, needs you, and past meetings without a
 *  transcript, hidden meetings left out; and how many are hidden. */
export function meetingCounts(s, now = Date.now(), items = meetingItems(s, now), hidden = null) {
  const shown = items.filter(m => !isHidden(m, hidden));
  return {
    process: shown.filter(m => IN_LANE.process(m)).length,
    attention: shown.filter(m => IN_LANE.attention(m)).length,
    none: shown.filter(m => m.ended && !IN_LANE.all(m, false)).length,
    hidden: items.length - shown.length,
  };
}

/**
 * The list as it shows: in All, the meetings on now (`now`: by the calendar or being recorded,
 * soonest first; not those in the card), the Needs you card (hidden meetings left out, newest first),
 * then today's meetings still to come in their own group (key `coming`), soonest first, then the
 * rest of the lane by day (`dayKey` in `zone`), newest first; Coming up runs soonest first. Hidden meetings show only
 * when `v.showHidden`, a search or the selection asks for them. `hiddenCount` counts the hidden
 * meetings of this lane and search, the ones "Show" brings back.
 */
export function listModel(s, v, { now = Date.now(), zone = s.settings?.timeZone || 'UTC', items = meetingItems(s, now) } = {}) {
  const hidden = v.hidden || null;
  const q = v.q || '';
  // The old To do and Needs you filters are both Needs you now.
  const lane = { process: 'needs', attention: 'needs' }[v.filter] || (IN_LANE[v.filter] ? v.filter : 'all');
  const newest = (a, b) => b.start - a.start || String(a.id).localeCompare(String(b.id));
  const soonest = (a, b) => a.start - b.start || String(a.id).localeCompare(String(b.id));
  const visible = m => matches(m, q) && (!isHidden(m, hidden) || v.showHidden || !!q.trim() || m.id === v.selected);
  const needs = lane === 'all' ? items.filter(m => IN_LANE.needs(m) && !isHidden(m, hidden) && matches(m, q)).sort(newest) : [];
  const inCard = new Set(needs.map(m => m.id));
  const today = dayKey(now, zone);
  // In this lane: its meetings, and in All the meetings on now and today's still to come.
  const onNow = m => lane === 'all' && m.onNow;
  const coming = m => lane === 'all' && m.state === 'upcoming' && dayKey(m.start, zone) === today;
  const inView = m => inLane(m, lane, v.showNone) || onNow(m) || coming(m);
  const live = items.filter(m => !inCard.has(m.id) && visible(m) && onNow(m)).sort(soonest);
  const inNow = new Set(live.map(m => m.id));
  const shown = items.filter(m => !inCard.has(m.id) && !inNow.has(m.id) && visible(m) && inView(m));
  const next = shown.filter(coming).sort(soonest);
  const rest = shown.filter(m => !coming(m)).sort(lane === 'upcoming' ? soonest : newest);
  const days = next.length ? [{ key: 'coming', label: 'Coming up', start: next[0].start, items: next }] : [];
  for (const m of rest) {
    const key = dayKey(m.start, zone);
    let d = days.at(-1);
    if (!d || d.key !== key) days.push(d = { key, start: m.start, items: [] });
    d.items.push(m);
  }
  // Hidden meetings this lane (and the search) would show: what "Show" brings back.
  return { now: live, needs, days, hiddenCount: items.filter(m => isHidden(m, hidden) && matches(m, q) && inView(m)).length };
}

/** The meetings' ids in the order the list shows them: those on now, the card unless folded, then
 *  each day that isn't folded. ↑/↓ and hiding the open meeting go by it. */
export const listOrder = (model, v) => [
  ...(model.now || []),
  ...(v.needsFolded ? [] : model.needs),
  ...model.days.filter(d => !v.folded?.[d.key]).flatMap(d => d.items),
].map(m => m.id);

/** The meeting shown when none is picked, as before the Now group: the card's first, then the
 *  meeting on now, then the days' first; null when the list is empty. */
export const firstPick = (model, v) => [
  ...(v.needsFolded ? [] : model.needs),
  ...(model.now || []),
  ...model.days.filter(d => !v.folded?.[d.key]).flatMap(d => d.items),
][0]?.id ?? null;

/** The lane that shows a meeting, keeping `current` when it already does. */
export function laneFor(m, current = 'all', showNone = false) {
  if (inLane(m, current, showNone)) return { filter: current, showNone };
  if (m.state === 'upcoming') return { filter: 'upcoming', showNone };
  return { filter: 'all', showNone: showNone || !IN_LANE.all(m, false) };
}

/** A meeting's tasks (not the dismissed ones). */
export const meetingTasks = (s, id) => tasksOf(s).filter(r => r.data?.meetingId === id && r.data?.status !== 'dismissed');

/** Every meeting's tasks (not the dismissed ones), by meeting id. */
export function tasksByMeeting(s) {
  const out = new Map();
  for (const r of tasksOf(s)) {
    const id = r.data?.status !== 'dismissed' ? r.data?.meetingId : null;
    if (id) out.set(id, [...(out.get(id) || []), r]);
  }
  return out;
}

// ---------------------------------------------------------------- templates and rules

const RULE_DEFAULTS = { field: 'title', value: '', template: '', autoNotes: false, on: true, order: 0 };
export const RULE_FIELDS = { title: 'title contains', organizer: 'organizer is', org: 'an attendee works at', people: 'number of people is' };

export const templatesOf = s => (Array.isArray(s?.noteTemplates) ? s.noteTemplates : []);
export const rulesOf = s => (s?.records || []).filter(r => r.kind === 'meeting_rule').map(r => ({ ...RULE_DEFAULTS, ...r.data, id: r.id }));

/** rules.rs `people`: the organizer and everyone invited (not rooms), each once by address (else
 *  by name), lower case. */
function rulePeople(d) {
  const seen = new Set();
  const out = [];
  for (const p of [d?.organizer, ...(Array.isArray(d?.attendees) ? d.attendees : [])]) {
    if (!p || typeof p !== 'object' || Array.isArray(p) || p.type === 'resource') continue;
    const address = lower(p.address);
    const name = lower(p.name);
    const key = address || name;
    if (!key || seen.has(key)) continue;
    seen.add(key);
    out.push([address, name]);
  }
  return out;
}

/** rules.rs `matches`: whether an event (its data) is what a rule looks for. */
export function ruleMatches(rule, d) {
  const value = lower(String(rule?.value ?? ''));
  if (!value) return false;
  switch (rule.field) {
    case 'title': return lower(d?.title).includes(value);
    case 'organizer': return lower(d?.organizer?.name).includes(value) || lower(d?.organizer?.address).includes(value);
    case 'org': return rulePeople(d).some(([address]) => address.includes('@') && address.slice(address.indexOf('@') + 1).includes(value));
    case 'people': return /^\+?\d+$/.test(value) && Number(value) === rulePeople(d).length;
    default: return false;
  }
}

/** rules.rs `first`: the first rule that is on and matches, by order then id. */
export function firstRule(rules, d) {
  return rules.filter(r => r.on !== false && ruleMatches(r, d))
    .sort((a, b) => (Number(a.order) || 0) - (Number(b.order) || 0) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))[0] || null;
}

export const ruleText = r => `${RULE_FIELDS[r.field] || RULE_FIELDS.title} “${r.value}”`;

const FALLBACK = { id: 'meeting-notes', name: 'Meeting notes', kind: 'builtin', blurb: '', color: '#5677C8', icon: 'note', extractTasks: true, sections: [] };

/**
 * templates.rs `resolve` and rules.rs `auto_notes`: the template a meeting's notes use and why
 * (`meeting`: chosen for it; `rule`: the first matching rule, `rule` its id; `default`), and
 * whether they are made by themselves (`auto`; `asked`: the meeting's own switch decided).
 * `event` and `record` are records or their data; `s` the snapshot (`rules`, when its rules were
 * read already).
 */
export function resolveTemplate(event, record, s, rules = rulesOf(s)) {
  const d = dataOf(event) || dataOf(record) || {};
  const r = dataOf(record) || {};
  const all = templatesOf(s);
  const find = id => (id ? all.find(t => t.id === id) : null);
  const settings = s?.settings?.meetings || {};
  const rule = firstRule(rules, d);
  let template;
  let why;
  if (find(r.template)) {
    template = find(r.template);
    why = 'meeting';
  } else if (rule && find(rule.template)) {
    template = find(rule.template);
    why = 'rule';
  } else {
    template = find(settings.defaultTemplate) || find('meeting-notes') || FALLBACK;
    why = 'default';
  }
  const mode = settings.autoNotes ?? 'rules';
  const asked = typeof r.auto === 'boolean';
  const auto = asked ? r.auto : mode === 'all' || (mode === 'rules' && !!rule?.autoNotes);
  const reason = why === 'meeting' ? 'Chosen for this meeting' : why === 'rule' ? `Rule: ${ruleText(rule)}` : 'Your default template';
  return { template, id: template.id, why, rule: why === 'rule' ? rule.id : null, ruleRecord: why === 'rule' ? rule : null, auto, asked, reason };
}

/**
 * Resolves where a meeting's notes will sync in Knowledge (`obsidian`), following native
 * precedence: queued plugin override > per-meeting `knowledgeVault` > first matching rule's
 * `knowledgeVault` > `settings.meetings.defaultKnowledgeVault` > plugin `auto` vault.
 */
export function resolveKnowledgeTarget(m, s, rules = rulesOf(s), callKn = null) {
  const d = dataOf(m?.ev) || dataOf(m?.rec) || {};
  const r = dataOf(m?.rec) || {};
  const settings = s?.settings?.meetings || {};
  const rule = firstRule(rules, d);
  const q = callKn?.queued;
  if (q?.mode === 'skip') return { mode: 'skip', vaultId: null, source: 'queued', rule: null };
  if ((q?.mode === 'arm' || (!q?.mode && q?.vaultId)) && q.vaultId) {
    return { mode: 'sync', vaultId: String(q.vaultId), source: 'queued', rule: null };
  }
  if (typeof r.knowledgeVault === 'string' && r.knowledgeVault) {
    return r.knowledgeVault === 'off'
      ? { mode: 'skip', vaultId: null, source: 'meeting', rule: null }
      : { mode: 'sync', vaultId: r.knowledgeVault, source: 'meeting', rule: null };
  }
  if (typeof rule?.knowledgeVault === 'string' && rule.knowledgeVault) {
    return rule.knowledgeVault === 'off'
      ? { mode: 'skip', vaultId: null, source: 'rule', rule }
      : { mode: 'sync', vaultId: rule.knowledgeVault, source: 'rule', rule };
  }
  if (typeof settings.defaultKnowledgeVault === 'string' && settings.defaultKnowledgeVault) {
    return settings.defaultKnowledgeVault === 'off'
      ? { mode: 'skip', vaultId: null, source: 'default', rule: null }
      : { mode: 'sync', vaultId: settings.defaultKnowledgeVault, source: 'default', rule: null };
  }
  const vaults = Array.isArray(callKn?.vaults) ? callKn.vaults : [];
  const defId = callKn?.defaultVaultId;
  const autoVault = vaults.find(v => v.id === defId && (v.minutesMode === 'auto' || v.mode === 'auto'));
  if (autoVault) return { mode: 'sync', vaultId: autoVault.id, source: 'plugin', rule: null };
  return { mode: 'none', vaultId: null, source: 'none', rule: null };
}

// ---------------------------------------------------------------- glossary and tags (glossary.rs)

/** The text between each opener and the next closer on a line (at least one character), left
 *  to right; `**` closes with two stars. As glossary.rs `delimited`. */
function delimited(line, open, close) {
  const found = [];
  let at = 0;
  while (at < line.length) {
    const rest = line.slice(at);
    const opener = open.find(o => rest.startsWith(o));
    if (!opener) { at += 1; continue; }
    const inside = rest.slice(opener.length);
    let end = inside.length;
    for (let i = 0; i < inside.length; i++) if (close.includes(inside[i])) { end = i; break; }
    const closed = end < inside.length && end > 0;
    const tail = inside.slice(end);
    if (closed && (opener !== '**' || tail.startsWith('**'))) {
      found.push(inside.slice(0, end));
      at += opener.length + end + (opener === '**' ? 2 : 1);
    } else {
      at += 1;
    }
  }
  return found;
}

const bold = line => delimited(line, ['**'], ['*']).map(b => b.trim());
const quoted = line => delimited(line, ['“', '"'], ['”', '"']);
function heardAs(line) {
  const at = line.search(/heard as/i);
  if (at < 0) return null;
  const after = line.slice(at + 'heard as'.length);
  const again = after.search(/heard as/i);
  return again < 0 ? after : after.slice(0, again);
}

/** glossary.rs `parse_glossary`: `{me: {name, aliases, address: null} | null, pairs: [[heard,
 *  written]], terms, people}`. */
export function parseGlossary(md = '') {
  const g = { me: null, pairs: [], terms: [], people: [] };
  let section = '';
  for (const line of String(md ?? '').split(/\r?\n/)) {
    if (/^##\s/.test(line)) {
      section = line.slice(2).trim().toLowerCase();
      continue;
    }
    const b = bold(line);
    if (!b.length || !section) continue;
    if (section === 'me' && !g.me) {
      g.me = { name: b[0], aliases: quoted(line).filter(q => !/we will/i.test(q)), address: null };
      continue;
    }
    if (section.includes('people')) g.people.push(...b);
    else g.terms.push(b[0]);
    const heard = heardAs(line);
    if (heard !== null) for (const h of quoted(heard)) g.pairs.push([h, b[0]]);
  }
  return g;
}

/** glossary.rs `parse_tags`: every `` `tag` `` that starts a list item. */
/** glossary.rs `blank`: Unicode white space and a byte order mark. `\s` has the mark but not
 *  U+0085 (next line), which Rust's `is_whitespace` has: both read the same set. */
const trimBlank = s => s.replace(/^[\s\u0085]+/, '');

export function parseTags(md = '') {
  const out = [];
  for (const line of String(md ?? '').split(/\r?\n/)) {
    const start = trimBlank(line);
    if (!['-', '*'].includes(start[0])) continue;
    const item = start.slice(1);
    const rest = trimBlank(item);
    if (rest.length === item.length || rest[0] !== '`') continue;
    const end = rest.indexOf('`', 1);
    if (end > 1) out.push(rest.slice(1, end));
  }
  return out;
}

// ---------------------------------------------------------------- transcript references

const lastAtOrBefore = (segments, t) => {
  let found = 0;
  segments.forEach((seg, i) => { if (Number(seg.start) <= t) found = i; });
  return found;
};

/** The transcript line a note's `[hh:mm]` (as the notes input numbers the transcript: the first
 *  line said in that minute) or `[hh:mm:ss]` reference points at; -1 when there is none. */
export function lineAt(segments, ref) {
  const parts = String(ref ?? '').split(':').map(Number);
  if (!segments?.length || parts.length < 2 || parts.length > 3 || parts.some(n => !Number.isInteger(n) || n < 0)) return -1;
  if (parts.length === 2) {
    const from = parts[0] * 3600 + parts[1] * 60;
    const i = segments.findIndex(seg => Number(seg.start) >= from && Number(seg.start) < from + 60);
    return i >= 0 ? i : lastAtOrBefore(segments, from);
  }
  return lastAtOrBefore(segments, parts[0] * 3600 + parts[1] * 60 + parts[2]);
}

/** The lines transcript view `src` (`teams`, `recording` or `best`) shows of a transcript read
 *  (`meeting_read {part: transcript}`), in its order; with one source, that one's whatever `src`
 *  asks. A recording's and Best of both's `start` is in seconds from their first line, as the
 *  notes job numbered the transcript it was given (sources.rs `to_segments`); Teams' already is. */
export function viewLines(t, src) {
  const teams = Array.isArray(t?.segments) ? t.segments : [];
  const rec = (Array.isArray(t?.recording) ? t.recording : []).flatMap(x => x.segments || []);
  const view = !rec.length ? 'teams' : !teams.length ? 'recording' : src;
  if (view !== 'recording' && view !== 'best') return teams;
  const lines = view === 'best' && Array.isArray(t.combined) ? t.combined.map(x => ({ ...x, start: x.at })) : rec;
  const base = Number(lines[0]?.start) || 0;
  return lines.map(x => ({ ...x, start: (Number(x.start) - base) / 1000 }));
}

/** The line of `lines` a task's `quote` is on now: its saved `line` while that line still says
 *  it, else the line that does (the `speaker`'s first, then the nearest to `line`); -1 when none
 *  does. Deleting a recorded part numbers the lines after it again, so a saved line alone can
 *  point at another remark. */
export function quoteLine(lines, line, quote, speaker = '') {
  const q = String(quote ?? '').trim();
  const says = i => String(lines[i]?.text ?? '').trim() === q;
  if (says(line)) return line;
  let best = -1;
  let score = Infinity;
  lines.forEach((x, i) => {
    const s = (x.name === speaker ? 0 : lines.length) + Math.abs(i - line);
    if (says(i) && s < score) [best, score] = [i, s];
  });
  return best;
}

// ---------------------------------------------------------------- hash (R6)

/** The app's routes, as hashes name them. */
export const HASH_ROUTES = ['today', 'calendar', 'meetings', 'tasks', 'inbox', 'automations', 'analytics', 'settings'];

/** `#/route/tab`, and `#/meetings/<encoded id>/<tab>` for a meeting: `{route, meetingId, tab}`;
 *  an unknown route is Today, an empty hash `route: null`. */
export function parseHash(hash) {
  const raw = String(hash ?? '').replace(/^#\/?/, '');
  if (!raw) return { route: null, meetingId: null, tab: null };
  const [head, a, b] = raw.split('/');
  const route = HASH_ROUTES.includes(head) ? head : 'today';
  if (route !== 'meetings') return { route, meetingId: null, tab: a || null };
  let meetingId = null;
  try {
    meetingId = a ? decodeURIComponent(a) : null;
  } catch {
    meetingId = null;
  }
  return { route, meetingId, tab: TABS.includes(b) ? b : null };
}

export const meetingHash = (id, tab) => (id ? `#/meetings/${encodeURIComponent(id)}/${TABS.includes(tab) ? tab : 'notes'}` : '#/meetings');

/** Meetings with a transcript and no notes, newest first (what Make notes… can run). */
const withoutNotes = m => (m.state === 'available' || m.state === 'downloaded') && !m.run && !m.paused;

/**
 * The Meetings page's catch-up line: the gaps native caught up (`meetingsWatch.gaps`) that the
 * person hasn't closed (`at` after `gapSeen`), as one span (`from`, `to` in ms), the newest
 * gap's `at`, how many meetings they queued (`total`), how many Connect found a transcript for
 * (`found`) and how many it couldn't read (`unread`: Teams refused, or the check never got
 * through), the ids with a transcript and no notes, newest first, hidden ones left out as the
 * Needs you card leaves them (`toDo`), and whether checks or saves for them still run or a gap
 * waits (`busy`; never while reading transcripts is off, as native doesn't catch up then).
 * Null when every gap was closed.
 */
export function catchUpLine(s, gapSeen, items, now = Date.now(), hidden = null) {
  const w = s?.meetingsWatch;
  const seen = Number(gapSeen) || 0;
  const gaps = (w?.gaps || []).filter(g => Number(g.at) > seen);
  if (!gaps.length) return null;
  // Only the meetings of the gaps still kept: an older gap's would outnumber `total`.
  const kept = new Set(gaps.map(g => Number(g.at)));
  const mine = items.filter(m => m.missed && kept.has(Number(m.missed.at)));
  const ids = new Set(mine.map(m => m.id));
  const running = (s.jobs || []).some(j => ['transcript_check', 'transcript_download'].includes(j.kind)
    && ['queued', 'running'].includes(j.state)
    && (Number(j.payload?.missed?.at) > seen || ids.has(j.payload?.meetingId)));
  const line = {
    from: Math.min(...gaps.map(g => g.from)) * 1000,
    to: Math.max(...gaps.map(g => g.to)) * 1000,
    at: Math.max(...gaps.map(g => g.at)),
    total: gaps.reduce((n, g) => n + (Number(g.count) || 0), 0),
    found: mine.filter(m => ['available', 'downloaded', 'ready', 'failed'].includes(m.state)).length,
    unread: mine.filter(m => m.state === 'blocked' || (m.state === 'none' && !!m.rec?.data?.error)).length,
    toDo: mine.filter(m => withoutNotes(m) && !isHidden(m, hidden)).sort((a, b) => b.start - a.start || String(a.id).localeCompare(String(b.id))).map(m => m.id),
    busy: transcriptsAllowed(s) && (!!w.waiting || running || mine.some(m => m.state === 'pending')),
  };
  // A night or a lunch break that found and missed nothing isn't worth a line to close every morning.
  if (!line.busy && !line.found && !line.unread && line.to - line.from < 24 * 3_600_000) return null;
  return line;
}

/** The picker's two groups from the Needs you card: the catch-up line's meetings (`missed`),
 *  then every other transcript without notes (`earlier`), each newest first. */
export function pickerGroups(model, line) {
  const todo = (model?.needs || []).filter(withoutNotes);
  const ids = new Set(line?.toDo || []);
  return { missed: todo.filter(m => ids.has(m.id)), earlier: todo.filter(m => !ids.has(m.id)) };
}
