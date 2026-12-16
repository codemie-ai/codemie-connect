// The recorder in the top bar (spec §10, prototype states 3–10 and 13): the centre control (Join &
// record, Record, Cancel, the red pill with its popover, Transcribing…, the amber problem) and the
// Record button with its menu in the right group. Pure: a `recorderView` in, HTML out.
import { escapeHtml as e } from './store.js';
import { icon, teamsGlyph } from './icons.js';
import { button, toggle } from './ui.js';
import { THIS_COMPUTER } from './platform.js';
import { canRecordNow, hm } from './recorder-model.js';

const recDot = (cls = '') => `<span class="rec-dot${cls ? ` ${cls}` : ''}" aria-hidden="true"></span>`;
const menuItem = (label, action, iconName, attrs = '') => `<button type="button" role="menuitem" class="ws-menu-item" data-action="${action}"${attrs}>${icon(iconName)}<span>${e(label)}</span></button>`;

/** Whose audio besides the mic is recorded: the call's for Record now's part, else Teams'. */
const theirAudio = v => (v.by === 'any' ? 'the call’s audio' : 'Teams’ audio');

/** The popover's last lines: who said what (nothing while the transcript comes after the call). */
export const popLines = v => (v.kind !== 'problem' && v.live === 'after'
  ? `<p class="rec-pop-note">Your mic and ${theirAudio(v)} are being recorded; the text comes a few minutes after the call ends.</p>`
  : (v.lines || []).map(l => `<div class="rec-pop-line"><span class="rec-pop-who">${e(l.who || '')}</span><p>${e(l.text || '')}</p></div>`).join('') || '<p class="rec-pop-note">Listening…</p>');

/** The popover under the red pill: what it hears, mute, Open meeting, Stop. */
function popover(v) {
  const mode = v.kind === 'problem' ? 'problem' : v.live;
  const status = {
    live: `${recDot('rec-dot-green')}<span><strong>Live</strong> · on ${e(THIS_COMPUTER)}</span>`,
    paused: `${icon('pause')}<span><strong>${v.pausedWhy === 'busy' ? `Paused while ${e(THIS_COMPUTER)} is busy` : 'Paused while you share your screen'}</strong> · catches up after</span>`,
    after: `${icon('wave')}<span><strong>Transcript after the call</strong> · ${e(THIS_COMPUTER)} transcribes when it ends</span>`,
    problem: `${icon('alert', 'rec-amber')}<span><strong>Only your mic is recorded</strong> · ${v.by === 'any' ? 'the call’s audio' : 'Teams audio'} isn’t captured</span>`,
  }[mode];
  const fix = v.why ? `<p class="rec-pop-note">${e(v.why)}. ${button('Fix in Settings', { action: 'rec-problem-open', variant: 'ghost', size: 'sm' })}</p>` : '';
  return `<div class="rec-pop-head"><strong>${e(v.label)}</strong><small>since ${e(v.since)}</small></div>
    <div class="rec-pop-status rec-pop-${mode}">${status}</div>
    <div class="rec-pop-lines" aria-live="polite">${popLines(v)}</div>${fix}
    <hr>
    <div class="rec-pop-mute">${icon(v.muted ? 'mic-off' : 'mic')}<span>Mute recording of my mic</span>${toggle({ action: 'rec-mute', checked: v.muted, attrs: { 'aria-label': 'Mute recording of my mic' } })}</div>
    ${v.by === 'any' ? '<p class="rec-pop-hint">Muting in the call app isn’t followed: use Mute recording of my mic.</p>' : v.followMute && v.readNames ? '' : '<p class="rec-pop-hint">Teams’ mute isn’t followed while the window reader is off.</p>'}
    <div class="rec-pop-actions">${button('Open meeting', { action: 'rec-open-meeting', iconName: 'meetings', size: 'sm', attrs: { 'data-id': v.meetingId } })}<span class="ws-spacer"></span>${button('Stop', { action: 'rec-stop', size: 'sm', iconName: 'stop' })}</div>`;
}

/** The centre of the top bar; empty while idle or with the feature off. */
export function recorderControl(v) {
  switch (v?.kind) {
    case 'soon':
      return `<div class="rec-ctl" role="group" aria-label="Recording">${teamsGlyph}<span class="rec-ctl-text"><b>${e(v.at)}</b> ${e(v.label)}</span>${button('Join & record', { action: 'rec-join', variant: 'primary', size: 'sm', attrs: { 'data-id': v.meetingId } })}</div>`;
    case 'call':
      return `<div class="rec-ctl" role="group" aria-label="Recording">${teamsGlyph}<span class="rec-ctl-text">${e(v.label)}</span>${button('Record', { action: 'rec-record', size: 'sm', iconName: 'record-ring', className: 'rec-record-btn' })}</div>`;
    case 'armed':
      return `<div class="rec-ctl rec-ctl-armed" role="group" aria-label="Recording">${recDot('rec-dot-armed')}<span class="rec-ctl-text">${e(v.label)}</span>${button('Cancel', { action: 'rec-cancel', variant: 'ghost', size: 'sm' })}</div>`;
    case 'recording':
    case 'problem': {
      const problem = v.kind === 'problem';
      const title = problem ? '' : `<span class="rec-pill-title">${e(v.label)}</span>`;
      const pill = `<div class="rec-pill${problem ? ' rec-pill-compact' : ''}" role="group" aria-label="Recording ${e(v.label)}">
      <details class="ws-menu rec-pop" data-menu="rec-pop"><summary class="rec-pill-main" title="Recording · ${e(v.label)} · show what it hears">${recDot('rec-dot-live')}<time data-rec-clock>${e(v.clock)}</time>${title}${icon('chevron-down', 'rec-pill-caret')}</summary><div class="ws-menu-panel rec-pop-panel">${popover(v)}</div></details>
      <button type="button" class="rec-pill-stop" data-action="rec-stop" title="Stop recording">${icon('stop')}<span>Stop</span></button>
    </div>`;
      const why = problem ? `<button type="button" class="rec-problem" data-action="rec-problem-open" title="Open Settings › Recording">${icon('alert')}<span><strong>${v.by === 'any' ? 'Call audio' : 'Teams audio'} not captured</strong><span class="rec-problem-why"> · ${e(v.why)}</span></span></button>` : '';
      return `<div class="rec-ctl-wrap">${pill}${why}</div>`;
    }
    case 'transcribing':
      return `<button type="button" class="rec-ctl rec-ctl-busy" data-action="rec-open-meeting" data-id="${e(v.meetingId)}" title="Transcribing ${e(v.title)} on ${e(THIS_COMPUTER)} · open the meeting">${icon('wave', 'rec-wave')}<span class="rec-ctl-text">Transcribing… <b>${v.pct}%</b></span><span class="ws-runbar rec-ctl-bar"><span style="width:${v.pct}%"></span></span></button>`;
    default:
      return '';
  }
}

export const CHOOSE_TITLE = 'What are you recording?';

/** Record's chooser, for when Connect can't tell which call this is (`choose` from
 *  `recording_act`: the calendar meetings on now and the new call's name). One button each:
 *  the meetings, then a new call. Pure. */
export function chooseBody(choose = {}, zone) {
  const option = (attrs, iconName, title, sub) => `<button type="button" class="ws-ai-choice rec-choice" data-action="rec-choose"${attrs}>${icon(iconName)}<span class="ws-ai-choice-copy"><strong>${e(title)}</strong><span>${e(sub)}</span></span></button>`;
  const meetings = (choose.meetings || []).map(m => option(` data-id="${e(m.id)}"`, 'meetings', m.title || 'Untitled meeting', `${hm(m.start * 1000, zone)}–${hm(m.end * 1000, zone)} · on your calendar`));
  const fresh = option(' data-new="1"', 'record-ring', 'A new call', `Saved as “${choose.call || 'Call'}”, a meeting of its own`);
  return `<p class="ws-modal-text">Connect can’t tell whether this call is the meeting on your calendar. Pick one and recording starts.</p>
    <div class="ws-ai-choices rec-choices" role="group" aria-label="${e(CHOOSE_TITLE)}">${[...meetings, fresh].join('')}</div>`;
}

/** The hint under the labelled Record button, until Got it or the menu's first opening. */
const HINT = 'New: record any call from here: Zoom, Google Meet, Teams.';

/** The Record button in the right group and its menu, in the same place while the feature is
 *  on (spec addendum 2026-12-13). While nothing records or waits it is a labelled "● Record"
 *  with Record now first, and `v.hint` adds the one-time hint under it; armed or recording it is
 *  the mic icon with its dot. */
export function micMenu(v) {
  if (!v || v.kind === 'hidden') return '';
  const live = v.kind === 'recording' || v.kind === 'problem';
  const armed = v.kind === 'armed';
  const labelled = canRecordNow(v);
  let summary;
  if (labelled) {
    summary = `<summary class="ws-btn rec-mic rec-mic-label" title="${v.inCall ? 'Record this call' : 'Record now or the next Teams call'}">${recDot('rec-dot-red')}<span>Record</span>${icon('chevron-down', 'rec-mic-caret')}</summary>`;
  } else {
    const dot = live ? '<span class="rec-mic-dot rec-mic-dot-red" aria-hidden="true"></span>' : '<span class="rec-mic-dot rec-mic-dot-green" aria-hidden="true"></span>';
    const label = live ? 'Recording now' : 'Records the next Teams call';
    summary = `<summary class="ws-btn ws-btn-ghost ws-btn-icon rec-mic" aria-label="${label}" title="${label}">${icon('mic')}${dot}</summary>`;
  }
  const settings = menuItem('Recording settings', 'settings-tab', 'settings', ' data-tab="meetings-recording"');
  let body;
  if (live) {
    body = `<div class="ws-menu-label">Recording · ${e(v.label)}</div>${menuItem('Stop recording', 'rec-stop', 'stop')}${menuItem('Open meeting', 'rec-open-meeting', 'meetings', ` data-id="${e(v.meetingId)}"`)}<hr>${settings}`;
  } else {
    const row = m => {
      const sub = `${m.at}–${m.until}${m.mins > 0 && m.mins < 60 ? ` · in ${m.mins} min` : m.mins <= 0 ? ' · now' : ''}`;
      return `<div class="rec-menu-meeting">${teamsGlyph}<span class="rec-menu-copy"><strong>${e(m.title)}</strong><small>${e(sub)}</small></span>${button('Join & record', { action: 'rec-join', size: 'sm', attrs: { 'data-id': m.id } })}</div>`;
    };
    const recordNow = `<button type="button" role="menuitem" class="ws-menu-item rec-menu-now" data-action="rec-record-any">${recDot('rec-dot-red')}<span class="rec-menu-copy"><strong>Record now</strong><small>Any call, or a meeting in the room</small></span></button>`;
    // During a Teams call Record records it at once, as the tray's Record this call does.
    const record = v.inCall ? menuItem('Record this call', 'rec-record', 'record-ring') : menuItem('Record next Teams call', 'rec-record', 'record-ring');
    const first = armed ? menuItem('Cancel “Record next Teams call”', 'rec-cancel', 'close') : `${recordNow}${record}`;
    body = `${first}${v.upcoming.length ? `<hr><div class="ws-menu-label">Teams meetings today</div>${v.upcoming.slice(0, 4).map(row).join('')}` : ''}<hr>${settings}`;
  }
  const menu = `<details class="ws-menu ws-menu-right rec-mic-menu" data-menu="rec-mic">${summary}<div class="ws-menu-panel rec-mic-panel" role="menu">${body}</div></details>`;
  if (!labelled || !v.hint) return menu;
  return `<div class="rec-mic-wrap">${menu}<div class="rec-hint" role="note"><p>${e(HINT)}</p>${button('Got it', { action: 'rec-hint-dismiss', size: 'sm' })}</div></div>`;
}
