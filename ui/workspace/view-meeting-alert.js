// The meeting popup (ui/meeting-alert.html): pure renderers over what `meeting_alert_state`
// answers (src-tauri/src/workspace/meeting_alert.rs). One card per Teams meeting, soonest first,
// each with the first people's faces, Close and Join. Every string from the calendar is escaped.
import { escapeHtml as e } from './store.js';
import { icon, teamsGlyph } from './icons.js';
import { avatar, badge, button } from './ui.js';
import { formatTime } from './format.js';

const MINUTE = 60_000;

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
function faces(people = [], attendees = 0, partial = false) {
  if (!people.length) return '';
  const more = Math.max(0, attendees - people.length);
  const names = people.map(p => p.name).join(', ') + (more ? ` and ${more}${partial ? ' or' : ''} more` : '');
  return `<span class="ma-people" role="img" aria-label="${e(`Invited: ${names}`)}" title="${e(names)}">
    <span class="ws-face-stack">${people.map(p => avatar({ name: p.name, size: 24, seed: p.address || p.name })).join('')}</span>
    ${more ? `<span class="ma-more">${partial ? `${more}+ more` : `+${more}`}</span>` : ''}
  </span>`;
}

function card(a, zone, nowMs, error) {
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

/** The whole popup. `errors`: a sentence by meeting key, from a Join that failed. */
export function renderMeetingAlerts({ alerts = [], timeZone = 'UTC' } = {}, nowMs = Date.now(), errors = {}) {
  const count = alerts.length > 1 ? `<span class="ma-count">${alerts.length} meetings</span>` : '';
  return `<main class="ma" aria-label="Meeting reminder">
    <header class="ma-head"><img class="ma-logo" src="codemie-logo.svg" alt=""><span>CodeMie Connect</span>${count}</header>
    ${alerts.map(a => card(a, timeZone, nowMs, errors[a.key])).join('')}
  </main>`;
}
