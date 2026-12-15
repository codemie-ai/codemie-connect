// The meeting popup (ui/meeting-alert.html): pure renderers over what `meeting_alert_state`
// answers (src-tauri/src/workspace/meeting_alert.rs). One card per Teams meeting, soonest first,
// each with the first people's faces, Close and Join. While a plugin turns recording on, cards
// also offer recording (spec §4): Join & record, Record in a call, a card for a Teams call that is
// no meeting, and Waiting and Recording cards. Every string from the calendar is escaped.
import { escapeHtml as e } from './store.js';
import { icon, teamsGlyph } from './icons.js';
import { avatar, badge, button } from './ui.js';
import { formatTime } from './format.js';

const MINUTE = 60_000;
/** meeting_alert.rs: RECORDING_CARD_S and CALL_OFFER_S. */
const RECORDING_CARD_S = 5;
const CALL_OFFER_S = 120;

const recIcon = '<svg class="ws-icon ma-rec-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><circle cx="12" cy="12" r="8.2"/><circle cx="12" cy="12" r="3.6" fill="currentColor" stroke="none"/></svg>';
const stopIcon = '<svg class="ws-icon" viewBox="0 0 24 24" aria-hidden="true"><rect x="6.5" y="6.5" width="11" height="11" rx="2" fill="currentColor"/></svg>';

/** When a meeting starts, said from `nowMs`: [text, tone]. "Starting now" from half a minute
 *  before to a minute after the start. */
export function startsLabel(start, nowMs) {
  const diff = Date.parse(start) - nowMs;
  if (!Number.isFinite(diff)) return ['Starting soon', 'info'];
  if (diff > MINUTE / 2) return [`Starts in ${Math.ceil(diff / MINUTE)} min`, 'info'];
  if (diff > -MINUTE) return ['Starting now', 'now'];
  return [`Started ${Math.floor(-diff / MINUTE)} min ago`, 'late'];
}

/** Up to four faces (initials), as Today's Up next shows them, and how many more are invited;
 *  the names show on hover. `partial`: a meeting synced before Connect counted everyone, so
 *  there may be more than `attendees`. */
function faces(people = [], attendees = 0, partial = false, label = 'Invited') {
  if (!people.length) return '';
  const more = Math.max(0, attendees - people.length);
  const names = people.map(p => p.name).join(', ') + (more ? ` and ${more}${partial ? ' or' : ''} more` : '');
  return `<span class="ma-people" role="img" aria-label="${e(`${label}: ${names}`)}" title="${e(names)}">
    <span class="ws-face-stack">${people.map(p => avatar({ name: p.name, size: 24, seed: p.address || p.name })).join('')}</span>
    ${more ? `<span class="ma-more">${partial ? `${more}+ more` : `+${more}`}</span>` : ''}
  </span>`;
}

/** A button's `data-action` as `meeting_alert_act` names it: alert-join-record → join_record. */
export const alertAction = action => action.replace(/^alert-/, '').replace(/-/g, '_');

/** When the first card that hides by itself does (ms), for the window to read its list again
 *  then: a Recording card RECORDING_CARD_S after it started, a call's card CALL_OFFER_S after the
 *  call did. `null` when none. */
export function hidesAt({ alerts = [] } = {}) {
  const times = alerts.map(a => a.phase?.state === 'recording' ? (a.phase.since + RECORDING_CARD_S) * 1000
    : a.kind === 'call' ? Date.parse(a.start) + CALL_OFFER_S * 1000 : null).filter(Number.isFinite);
  return times.length ? Math.min(...times) : null;
}

/** mm:ss, or h:mm:ss past an hour, of `seconds`. */
export function clock(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  const pad = n => String(n).padStart(2, '0');
  return s >= 3600 ? `${Math.floor(s / 3600)}:${pad(Math.floor(s / 60) % 60)}:${pad(s % 60)}` : `${pad(Math.floor(s / 60))}:${pad(s % 60)}`;
}

/** A recording card's button: `quiet` (Close as text, beside a main button), secondary or magic. */
function btn(label, action, variant, key, iconHtml = '') {
  const cls = variant === 'quiet' ? 'ws-btn ma-quiet' : `ws-btn ws-btn-${variant}`;
  return `<button type="button" class="${cls}" data-action="${action}" data-key="${e(key)}">${iconHtml}<span>${e(label)}</span></button>`;
}

/** The status line of a recording card: [html, tone]. */
function status(a, nowMs) {
  if (a.phase?.state === 'recording') {
    const since = Number(a.phase.since);
    return [`Recording <span class="ma-tick" data-since="${since}">${clock(nowMs / 1000 - since)}</span>`, 'rec'];
  }
  if (a.kind === 'call') return ['Call started', 'call'];
  if (a.inCall) return ['You’re in this call', 'call'];
  const [when, tone] = startsLabel(a.start, nowMs);
  return [e(when), tone];
}

/** The buttons of a recording card, with a note at their left while waiting or recording. */
function recordingActions(a, remindTell) {
  const k = a.key;
  const phase = a.phase?.state;
  if (phase === 'recording') {
    const note = remindTell ? '<span class="ma-note"><span>Let people know you’re recording</span></span>' : '';
    return note + btn('Stop', 'alert-stop', 'secondary', k, stopIcon);
  }
  if (phase === 'waiting') {
    return `<span class="ma-note"><span class="ma-armed" aria-hidden="true"></span><span>Recording starts when you join</span></span>${btn('Cancel', 'alert-cancel', 'secondary', k)}`;
  }
  if (a.kind === 'call') return btn('Not now', 'alert-not-now', 'secondary', k) + btn('Record', 'alert-record', 'magic', k, recIcon);
  if (a.inCall) return btn('Close', 'alert-close', 'quiet', k) + btn('Record', 'alert-record', 'magic', k, recIcon);
  if (a.record === 'always') return btn('Close', 'alert-close', 'quiet', k) + btn('Join', 'alert-join', 'magic', k, icon('video'));
  if (a.record === 'ask') {
    return btn('Close', 'alert-close', 'quiet', k) + btn('Join', 'alert-join', 'secondary', k, icon('video'))
      + btn('Join & record', 'alert-join-record', 'magic', k, recIcon);
  }
  return btn('Close', 'alert-close', 'secondary', k) + btn('Join', 'alert-join', 'magic', k, icon('video'));
}

/** A card while recording is on: the faces beside the title so three buttons fit 372 px. */
function recordingCard(a, zone, nowMs, error, remindTell) {
  const call = a.kind === 'call';
  const offer = !a.phase || a.phase.state === 'offer';
  const [when, tone] = status(a, nowMs);
  const time = call ? formatTime(a.start, zone) : `${formatTime(a.start, zone)} – ${formatTime(a.end, zone)}`;
  const who = !call && a.organizer ? `<span class="ma-meta-item">${icon('user')}<span>${e(a.organizer)}</span></span>` : '';
  const where = call ? `<span class="ma-meta-item">${icon('calendar')}<span>Not on your calendar</span></span>` : '';
  let line = '';
  if (call && offer) line = '<p class="ma-ask">Record and transcribe on this computer?</p>';
  else if (!call && offer && !a.inCall && a.record === 'always') {
    line = `<p class="ma-line">${recIcon}<span>Recorded when you join</span><span class="ma-line-sep" aria-hidden="true">·</span><button type="button" class="ma-link" data-action="alert-dont-record" data-key="${e(a.key)}">Don’t record</button></p>`;
  }
  return `<article class="ma-card" data-key="${e(a.key)}">
    <div class="ma-top">
      <span class="ma-when ma-when-${tone}"><span class="ma-dot" aria-hidden="true"></span>${when}</span>
      ${a.preview ? badge('Preview', 'purple') : ''}
      <span class="ma-time">${e(time)}</span>
    </div>
    <div class="ma-title-row"><h1 class="ma-title" title="${e(a.title)}">${e(a.title)}</h1>${faces(a.people, a.attendees, a.attendeesPartial, call ? 'In the call' : 'Invited')}</div>
    <div class="ma-meta"><span class="ma-meta-item">${teamsGlyph}<span>Microsoft Teams</span></span>${who}${where}</div>
    ${line}
    ${error ? `<p class="ma-error" role="alert">${icon('alert')}<span>${e(error)}</span></p>` : ''}
    <div class="ma-actions">${recordingActions(a, remindTell)}</div>
  </article>`;
}

/** Whether a card has anything of recording: with the feature off (or Manual) none has. */
const recording = a => Boolean(a.record || a.inCall || a.kind === 'call' || a.phase);

function card(a, zone, nowMs, error, remindTell) {
  if (recording(a)) return recordingCard(a, zone, nowMs, error, remindTell);
  const [when, tone] = startsLabel(a.start, nowMs);
  const who = a.organizer ? `<span class="ma-meta-item">${icon('user')}<span>${e(a.organizer)}</span></span>` : '';
  const key = { 'data-key': a.key };
  return `<article class="ma-card" data-key="${e(a.key)}">
    <div class="ma-top">
      <span class="ma-when ma-when-${tone}"><span class="ma-dot" aria-hidden="true"></span>${e(when)}</span>
      ${a.preview ? badge('Preview', 'purple') : ''}
      <span class="ma-time">${e(formatTime(a.start, zone))} – ${e(formatTime(a.end, zone))}</span>
    </div>
    <h1 class="ma-title" title="${e(a.title)}">${e(a.title)}</h1>
    <div class="ma-meta"><span class="ma-meta-item">${teamsGlyph}<span>Microsoft Teams</span></span>${who}</div>
    ${error ? `<p class="ma-error" role="alert">${icon('alert')}<span>${e(error)}</span></p>` : ''}
    <div class="ma-actions">
      ${faces(a.people, a.attendees, a.attendeesPartial)}
      ${button('Close', { action: 'alert-close', variant: 'secondary', attrs: key })}
      ${button('Join', { action: 'alert-join', variant: 'magic', iconName: 'video', attrs: key })}
    </div>
  </article>`;
}

/** "2 meetings", "1 call" or "2 meetings · 1 call". */
function countLabel(alerts) {
  const calls = alerts.filter(a => a.kind === 'call').length;
  const meetings = alerts.length - calls;
  const plural = (n, word) => `${n} ${word}${n > 1 ? 's' : ''}`;
  if (!calls) return `${alerts.length} meetings`;
  return meetings ? `${plural(meetings, 'meeting')} · ${plural(calls, 'call')}` : plural(calls, 'call');
}

/** The whole popup. `errors`: a sentence by meeting key, from a Join that failed. `remindTell`:
 *  the Recording card reminds you to tell people (Settings › Recording). */
export function renderMeetingAlerts({ alerts = [], timeZone = 'UTC', remindTell = false } = {}, nowMs = Date.now(), errors = {}) {
  const count = alerts.length > 1 ? `<span class="ma-count">${countLabel(alerts)}</span>` : '';
  return `<main class="ma" aria-label="Meeting reminder">
    <header class="ma-head"><img class="ma-logo" src="codemie-logo.svg" alt=""><span>CodeMie Connect</span>${count}</header>
    ${alerts.map(a => card(a, timeZone, nowMs, errors[a.key], remindTell)).join('')}
  </main>`;
}
