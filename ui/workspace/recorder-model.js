// The recorder in the top bar (spec §10), pure: the snapshot's `recorder` (native
// `recording::RecorderState`) and the calendar in, what the centre control and the mic menu show
// out. Nothing here starts a recording: every action is the person's click.
import { featureOn } from './selectors.js';
import { isLeave } from './calendar-model.js';

const MIN = 60_000;
/** "Meeting soon": from 3 minutes before a Teams meeting starts to 4 minutes after. */
export const SOON_BEFORE_MS = 3 * MIN;
export const SOON_AFTER_MS = 4 * MIN;

const pad = n => String(n).padStart(2, '0');
/** "12:34", or "1:02:03" past an hour. */
export function clockOf(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h ? `${h}:${pad(m)}:${pad(s % 60)}` : `${pad(m)}:${pad(s % 60)}`;
}

/** "10:00" of `ms` in the workspace's time zone. */
export function hm(ms, zone) {
  try {
    return new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit', hour12: false, timeZone: zone || undefined }).format(ms);
  } catch {
    return new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit', hour12: false }).format(ms);
  }
}

const isTeams = d => (typeof d?.joinUrl === 'string' && /^https:\/\/teams\.(microsoft|live)\.com\//.test(d.joinUrl)) || d?.isOnlineMeeting === true;

/** Today's Teams meetings still to come (from 4 minutes after their start), soonest first. */
export function teamsMeetings(s, now) {
  const end = new Date(now);
  end.setHours(23, 59, 59, 999);
  return (s?.records || [])
    .filter(r => r.kind === 'event' && !r.data?.cancelled && !isLeave(r.data) && isTeams(r.data))
    .map(r => ({ id: r.id, title: String(r.data.title || 'Teams meeting'), start: Date.parse(r.data.start), end: Date.parse(r.data.end) }))
    .filter(m => Number.isFinite(m.start) && m.start >= now - SOON_AFTER_MS && m.start <= end.getTime())
    .sort((a, b) => a.start - b.start);
}

/** The title of meeting `id`: its meeting record's, else its calendar event's; an ad-hoc one
 *  not in the snapshot yet is a "Teams call", or a "Call" for Record now's (`by` `any`). */
function titleOf(s, id, by) {
  const recs = s?.records || [];
  const r = recs.find(x => x.kind === 'meeting' && x.id === id) || recs.find(x => x.kind === 'event' && x.id === id);
  return String(r?.data?.title || (id?.startsWith?.('call:') ? (by === 'any' ? 'Call' : 'Teams call') : 'Meeting'));
}

/** Why the recording is in trouble, from the permissions the setup status read: the call's audio or
 *  the microphone refused. */
export function problemOf(status) {
  const perms = Array.isArray(status?.permissions) ? status.permissions : [];
  const audio = perms.find(p => p.id === 'system_audio');
  if (audio?.state === 'denied') {
    return status?.platform === 'windows' ? 'Teams’ speaker changed to one Connect can’t hear' : 'System Audio Recording is off for CodeMie Connect';
  }
  if (perms.find(p => p.id === 'microphone')?.state === 'denied') return 'the microphone is off for CodeMie Connect';
  return null;
}

/** The live transcript's mode while recording: `live`, `paused` or `after` (the transcript comes
 *  when the call ends, as the recorder says or as this computer can't keep up). A computer the
 *  setup test found too slow only counts on Adaptive: "During the call" is live regardless. */
export const liveMode = (recorder, settings) => (recorder?.live?.mode === 'paused' ? 'paused' : recorder?.live?.mode === 'after' || (settings?.liveCapable === false && settings?.live !== 'during') ? 'after' : 'live');

/** Whether Record now can start (spec addendum 2026-12-13): the feature on and nothing recording
 *  or waiting for the next call. The top bar's labelled Record button, its hint and the Meetings
 *  header's Record a call show only then; a part being transcribed doesn't stop a new one. */
export const canRecordNow = v => ['idle', 'soon', 'call', 'transcribing'].includes(v?.kind);

/**
 * What the top bar shows. `state`: `{snapshot, recording: {status, lines, muted}}`; `now` in ms.
 * Returns `{kind, label, clock, actions, …}` where `kind` is hidden | idle | soon | call | armed |
 * recording | transcribing | problem.
 */
export function recorderView(state, now = Date.now()) {
  const s = state?.snapshot;
  const rec = s?.recorder || { state: 'idle' };
  // With the feature off, a part still recording keeps its pill and Stop until it closes.
  const on = featureOn(state, 'recording');
  if (!on && rec.state !== 'recording') return { kind: 'hidden', label: '', clock: '', actions: [] };
  const zone = s?.settings?.timeZone;
  const extra = state?.recording || {};
  const upcoming = !on ? [] : teamsMeetings(s, now).map(m => ({ ...m, at: hm(m.start, zone), until: hm(m.end, zone), mins: Math.round((m.start - now) / MIN) }));
  const settings = s?.settings?.meetings?.recording || {};
  const base = { upcoming, muted: !!extra.muted, readNames: settings.readNames !== false, followMute: settings.followMute !== false };
  if (rec.state === 'recording') {
    const why = problemOf(extra.status);
    const mode = liveMode(rec, settings);
    return {
      ...base,
      kind: why ? 'problem' : 'recording',
      label: titleOf(s, rec.meetingId, rec.by),
      clock: clockOf(now / 1000 - rec.since),
      // Which kind of part records: `any` (Record now) follows no Teams call.
      by: rec.by,
      since: hm(rec.since * 1000, zone),
      meetingId: rec.meetingId,
      live: mode,
      // Why the live transcript waits: "sharing" (a screen share) or "busy" (the computer).
      pausedWhy: mode === 'paused' ? rec.live?.why || 'sharing' : null,
      why,
      // The last lines said, of this part (an earlier part's are not shown).
      lines: Array.isArray(extra.lines) && (extra.liveStamp == null || extra.liveStamp === rec.stamp) ? extra.lines.slice(-3) : [],
      actions: ['stop'],
    };
  }
  if (rec.state === 'transcribing') {
    const pct = Math.max(0, Math.min(100, Math.floor(Number(rec.progress || 0) * 100)));
    // `inCall`: a Teams call is on meanwhile, so Record records it now.
    return { ...base, kind: 'transcribing', label: `Transcribing… ${pct}%`, pct, title: titleOf(s, rec.meetingId), meetingId: rec.meetingId, inCall: !!rec.call, clock: '', actions: ['open'] };
  }
  if (rec.state === 'armed') {
    return { ...base, kind: 'armed', label: 'Records when the call starts', clock: '', meetingId: rec.meetingId || null, actions: ['cancel'] };
  }
  if (rec.call) {
    const title = rec.call.title ? String(rec.call.title) : '';
    return { ...base, kind: 'call', label: title ? `Teams call · ${title}` : 'Teams call', inCall: true, clock: '', actions: ['record'] };
  }
  const soon = upcoming.find(m => m.start - now <= SOON_BEFORE_MS && now - m.start <= SOON_AFTER_MS);
  if (soon) return { ...base, kind: 'soon', label: soon.title, at: soon.at, meetingId: soon.id, clock: '', actions: ['join_record'] };
  return { ...base, kind: 'idle', label: '', clock: '', actions: [] };
}
