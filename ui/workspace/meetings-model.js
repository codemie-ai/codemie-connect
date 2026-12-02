// The Meetings page's pure model (spec "Meetings page", "Transcript states"): which calendar
// events are meetings, where each one's transcript stands (`meetingState`), the list's lanes and
// counts, the job running for a meeting (`runOf`), the badges' legend, and the JS mirrors of
// native's template choice (`resolveTemplate`, src-tauri/src/workspace/meetings/templates.rs) and
// glossary reading (`parseGlossary`, `parseTags`, meetings/glossary.rs), which must give the same
// answers as the contract fixtures native writes. Also the page's hash, `#/meetings/<id>/<pane>`.
import { can } from './selectors.js';
import { dayKey } from './format.js';
import { isPluginTemplate } from './plugin-templates-model.js';

/** What a link can name of a meeting (spec "Deep links and opening"): in Default a section, in
 *  Compact a tab of the side panel (`linkPanel`) or the summary. */
export const PANES = ['summary', 'transcript', 'notes', 'files', 'tasks'];

/** Default's meeting sections, each its own page section (`mtg-notes` …). */
export const MEETING_SECTIONS = ['notes', 'transcript', 'tasks', 'files'];

/** What `pane` (of a link, or what the other view showed) is in `view`: in Default the section of
 *  that name, Notes for Compact's summary, and null for anything else; in Compact always the
 *  summary, as its side panel isn't part of the link. */
export function paneForView(pane, view) {
  if (view === 'compact') return 'summary';
  return pane === 'summary' ? 'notes' : MEETING_SECTIONS.includes(pane) ? pane : null;
}

/** The tab of Compact's side panel that a link's part opens, or null: only the summary. */
export function linkPanel(part) {
  if (part === 'tasks') return 'items';
  return part === 'transcript' || part === 'files' ? part : null;
}

/** The link's part that opens `tab`, what Compact's narrow section shows (`summary` or a tab of the
 *  panel). */
export const tabPart = tab => (tab === 'items' ? 'tasks' : tab);

/** Whether a meeting has a transcript yet (saved, being saved, or found in Teams): only then
 *  Compact shows the summary tabs and the panel's Transcript and Files, and Default its sections;
 *  before it, the explainer card says why and what to do. Who was there is the header's popover. */
export function hasTranscript(m) {
  if (!m) return false;
  const saving = m.run?.kind === 'transcript_download' || m.run?.kind === 'meeting_notes';
  return saving || ['available', 'downloaded', 'ready', 'failed'].includes(m.state);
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
export const newMeetingsView = ({ hidden = null } = {}) => ({
  filter: 'all', q: '', selected: null, pane: null, showNone: false, compare: false, focusLine: null, focusColumn: false, tasksLink: false,
  // Hidden meetings (a preference) and whether they show greyed; the search field; folded days
  // (day key → true) and the folded Needs you card, for the session; the row's right-click menu.
  hidden: readHidden(hidden), showHidden: false, searchOpen: false, folded: {}, needsFolded: false, rowMenu: null,
  // The document editor ({meetingId, docId, name, version, rev, created, draft, original, conflict,
  // mine}; `created` is when the document was made (`createdAt`), so notes made again differ;
  // `original` is the text it was opened with or last saved, `sent` the text of its save while
  // that runs, and `earlier` the earlier edits before `mine`, newest first), the document shown
  // per meeting, the second one in Side by side, an earlier version being read, the document
  // whose Versions row is open in Compact ("<meeting id>:<document id>"), the transcript's search
  // and speaker filter, and the meeting whose whole guest list is shown.
  editing: null, docView: {}, compareWith: {}, version: {}, versionsFor: null, tq: '', speaker: '', peopleAll: null,
  // The Notes tab's Make notes form by meeting id ({templateId, wishes, findTasks, remember}, each
  // only once changed), so a background render shows what was chosen and typed.
  makeForm: {},
  // The summary tab chosen per meeting this session (meeting id → tab key), the action items
  // ticked per meeting (meeting id → task ids) and which row is open, and the last "Add N to
  // Tasks" ({meetingId, ids}), its error and whether the add-a-task form is open; the summary tab
  // whose Copy reads "Copied" for a moment ("<meeting id>:<tab key>"); the notes' folded action
  // items sections that are open ("<meeting id>:<document id>" → section numbers).
  summaryTab: {}, foldOpen: {}, ticked: {}, itemOpen: null, added: null, addError: null, addOpen: false, copied: null,
  // Compact: the task typed in that form and not sent yet ({id: meeting id, text, owner}); the
  // tasks sent (meeting id → {text, owner, saving}), each until it is added (`saving`), or refused
  // and then shown in its meeting's form; the side panel of the meeting shown ({id, tab, show}:
  // `show` opens it for this meeting only); and the section's narrow tab, `summary` or a panel
  // tab, while it is narrow (`on`): `now`, for this meeting only, else `tab`, which stays for the
  // next one.
  addDraft: null, addSent: {}, panel: null, narrow: { on: false, tab: 'summary', now: null },
  // Default: the task typed in its Tasks section's "+ Add" ({id: meeting id, text, owner}), apart
  // from Compact's, so typing in one view never replaces what was typed in the other; and tasks
  // sent from it and refused after the person left their meeting (meeting id → {text, owner}),
  // drawn in that meeting's form until typed over or added.
  defaultAdd: null, defaultSent: {},
});

/** Whether closing document edit `ed` (`editing` above) would lose text: what was typed isn't
 *  saved, or was refused (`conflict`), or "Your earlier edit" (`mine`) is kept only there. While
 *  a save runs it may store `sent` or fail, so only a draft equal to both texts is safe. */
export const editDirty = ed => !!ed && (!!ed.conflict || !!ed.mine || ed.draft !== ed.original
  || (typeof ed.sent === 'string' && ed.draft !== ed.sent));

/** The two documents of `docs` that Side by side shows for meeting `id` (`main` its main one): the
 *  one chosen (`docView`), else the main one, and beside it the second one (`compareWith`), else
 *  the first other one. Empty with fewer than two documents. */
export function comparedDocs(docs, main, view, id) {
  const left = docs.find(d => d.id === view.docView?.[id]) || docs.find(d => d.id === main) || docs[0];
  const right = docs.find(d => d.id === view.compareWith?.[id] && d.id !== left.id) || docs.find(d => d.id !== left.id);
  return right ? [left, right] : [];
}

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
  const name = folder.split('/').filter(Boolean).pop() || '';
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
  // A stored `pending` past the day of waiting is `none`, as the round makes it when it runs.
  if (r?.state === 'pending' && ended && now - end >= STOP_AFTER_MS) return 'none';
  if (r?.state && STATES[r.state] && !(r.state === 'upcoming' && ended)) return r.state;
  if (!ended) return 'upcoming';
  if (!isOnline(d)) return 'offline';
  if (lower(d.response) === 'declined' || d.cancelled === true || d.allDay === true || !hasLink(d) || !transcriptsOn) return 'none';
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

/** "Philips" for jeroen@philips.com: a guest's company, from the part of the domain before its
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
const meetingLike = d => !d.cancelled && !d.allDay && (isOnline(d) || (Array.isArray(d.attendees) && d.attendees.some(a => a && a.type !== 'resource')));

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
  for (const key of ['template', 'auto']) {
    if (!Object.hasOwn(data, key)) continue;
    if (data[key] === null) delete d[key];
    else d[key] = data[key];
  }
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
    const state = meetingState(ev, rec, now, on);
    const run = runs.get(id) || null;
    return {
      id, ev, rec, title: d.title || r.title || 'Untitled meeting', start, end, ended: Number.isFinite(end) && end <= now,
      // A Teams meeting on now by its calendar times: Check now may find it ended early.
      live: start <= now && !(end <= now) && hasLink(d),
      online: ev ? isOnline(d) : r.state !== 'offline', state, run,
      // Found or waiting for Teams, but nothing can get it now: why (`signin` while Microsoft
      // needs the person to sign in again, `off` while reading transcripts is off), else null.
      paused: !on && !run && (state === 'available' || state === 'pending') ? waiting : null,
    };
  };
  const out = [];
  for (const ev of events.values()) {
    const rec = records.get(ev.id) || null;
    if (!rec && !meetingLike(ev.data || {})) continue;
    out.push(item(ev, rec));
  }
  for (const rec of records.values()) if (!events.has(rec.id)) out.push(item(null, rec));
  return out.filter(m => Number.isFinite(m.start));
}

const IN_LANE = {
  // By state, not by `online`: an in-person meeting whose transcript was imported has one too.
  // A meeting still waiting for Teams has no transcript yet: it shows with the switch, as `none`.
  all: (m, showNone) => m.ended && (showNone || !['none', 'offline', 'upcoming', 'pending'].includes(m.state)),
  process: m => (m.state === 'available' || m.state === 'downloaded') && !m.paused,
  ready: m => m.state === 'ready',
  attention: m => m.state === 'failed' || m.state === 'blocked' || !!m.paused,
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
 * The list as it shows: in All, the Needs you card (hidden meetings left out, newest first),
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
  // In this lane: its meetings, and in All today's meetings still to come.
  const coming = m => lane === 'all' && m.state === 'upcoming' && dayKey(m.start, zone) === today;
  const inView = m => inLane(m, lane, v.showNone) || coming(m);
  const shown = items.filter(m => !inCard.has(m.id) && visible(m) && inView(m));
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
  return { needs, days, hiddenCount: items.filter(m => isHidden(m, hidden) && matches(m, q) && inView(m)).length };
}

/** The meetings' ids in the order the list shows them: the card unless folded, then each day
 *  that isn't folded. ↑/↓, the first selection and hiding the open meeting go by it. */
export const listOrder = (model, v) => [
  ...(v.needsFolded ? [] : model.needs),
  ...model.days.filter(d => !v.folded?.[d.key]).flatMap(d => d.items),
].map(m => m.id);

/** The lane that shows a meeting, keeping `current` when it already does. */
export function laneFor(m, current = 'all', showNone = false) {
  if (inLane(m, current, showNone)) return { filter: current, showNone };
  if (m.state === 'upcoming') return { filter: 'upcoming', showNone };
  return { filter: 'all', showNone: showNone || !IN_LANE.all(m, false) };
}

/** A meeting's tasks (not the dismissed ones). */
export const meetingTasks = (s, id) => (s.records || []).filter(r => r.kind === 'commitment' && r.data?.meetingId === id && r.data?.status !== 'dismissed');

/** Every meeting's tasks (not the dismissed ones), by meeting id. */
export function tasksByMeeting(s) {
  const out = new Map();
  for (const r of s.records || []) {
    const id = r.kind === 'commitment' && r.data?.status !== 'dismissed' ? r.data?.meetingId : null;
    if (id) out.set(id, [...(out.get(id) || []), r]);
  }
  return out;
}

// ---------------------------------------------------------------- templates and rules

const RULE_DEFAULTS = { field: 'title', value: '', template: '', autoNotes: false, on: true, order: 0 };
export const RULE_FIELDS = { title: 'title contains', organizer: 'organizer is', org: 'an attendee works at', people: 'number of people is' };

export const templatesOf = s => (Array.isArray(s?.noteTemplates) ? s.noteTemplates : []);

/** What a document says about the template it was made with (plugin templates spec § 5): its
 *  kind, "Plugin template" for a plugin's (also when the plugin is off or gone, by its full id),
 *  and never "Built-in template" for a template that is no longer there. */
export function docTemplateKind(s, id) {
  const t = templatesOf(s).find(x => x.id === id);
  if (!t) return isPluginTemplate(id) ? 'Plugin template' : 'Template no longer available';
  return t.kind === 'plugin' ? 'Plugin template' : t.kind === 'skill' ? 'Skill' : t.kind === 'custom' ? 'Your template' : 'Built-in template';
}

/** A document's link to its template: a plugin template is only read (its View). */
export const templateLinkLabel = id => (isPluginTemplate(id) ? 'View the template' : 'Edit the template');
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

// ---------------------------------------------------------------- hash (R6)

/** The app's routes, as hashes name them. `ask` (`#/ask`, `#/ask/<thread>`) is a route like
 *  `settings`, not a menu page: hiding pages never hides it. */
export const HASH_ROUTES = ['today', 'calendar', 'meetings', 'tasks', 'inbox', 'automations', 'analytics', 'settings', 'ask'];

/** `#/route/tab`, and `#/meetings/<encoded id>/<pane>` for a meeting: `{route, meetingId, pane}`;
 *  an unknown route is Today, an empty hash `route: null`. `pane` is null when the hash has none,
 *  or one unknown to `PANES` (an old `/people` link included): each view opens its own way
 *  then. */
export function parseHash(hash) {
  const raw = String(hash ?? '').replace(/^#\/?/, '');
  if (!raw) return { route: null, meetingId: null, pane: null };
  const [head, a, b] = raw.split('/');
  const route = HASH_ROUTES.includes(head) ? head : 'today';
  if (route !== 'meetings') return { route, meetingId: null, pane: a || null };
  let meetingId = null;
  try {
    meetingId = a ? decodeURIComponent(a) : null;
  } catch {
    meetingId = null;
  }
  return { route, meetingId, pane: PANES.includes(b) ? b : null };
}

/** The hash for a meeting: in Compact always its summary, in Default on `pane` (Notes by default,
 *  or for an unknown one). */
export function meetingHash(id, pane, view = 'compact') {
  if (!id) return '#/meetings';
  return `#/meetings/${encodeURIComponent(id)}/${paneForView(pane, view) || 'notes'}`;
}
