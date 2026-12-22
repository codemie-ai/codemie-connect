// The meeting popup's page (ui/meeting-alert.html), in its own small window over other apps.
// Rust opens it when a calendar meeting is due (src-tauri/src/workspace/meeting_alert.rs) and
// says `meeting-alert:changed` until the page has drawn what it lists now; the page reads the list,
// draws it in Connect's theme, says which list it drew and its height (the window then shows) and
// answers Join or Close, and the recording cards' buttons while recording is on.
import { withAppOrigin } from './app-invoke.js';
import { renderMeetingAlerts, alertAction, hidesAt, clock } from './view-meeting-alert.js';

const tauri = window.__TAURI__;
const invoke = withAppOrigin(tauri.core.invoke, location.origin);
const root = document.getElementById('meeting-alert');

let view = { alerts: [], revision: 0, timeZone: 'UTC', theme: 'system' };
let errors = {};
let theme = '';
let fitted = { height: 0, revision: -1 };
let acting = false;
let hideTimer = 0;

function draw() {
  if (view.theme !== theme) {
    theme = view.theme;
    window.__cmTheme?.set(theme);
  }
  root.innerHTML = renderMeetingAlerts(view, Date.now(), errors);
  const height = Math.ceil(root.getBoundingClientRect().height);
  const { revision } = view;
  if (height !== fitted.height || revision !== fitted.revision) {
    invoke('meeting_alert_fit', { height, revision })
      .then(() => { fitted = { height, revision }; })
      .catch(() => {});
  }
  // A Recording card or a call's card hides by itself: read the list again then.
  clearTimeout(hideTimer);
  const hides = hidesAt(view);
  if (hides !== null) hideTimer = setTimeout(() => load().catch(() => {}), Math.max(0, hides - Date.now()) + 300);
}

async function load() {
  view = await invoke('meeting_alert_state');
  const open = new Set(view.alerts.map(a => a.key));
  errors = Object.fromEntries(Object.entries(errors).filter(([key]) => open.has(key)));
  draw();
}

root.addEventListener('click', async event => {
  const el = event.target.closest('[data-action][data-key]');
  if (!el || acting) return;
  const key = el.dataset.key;
  acting = true;
  el.disabled = true;
  try {
    view = await invoke('meeting_alert_act', { key, action: alertAction(el.dataset.action) });
    delete errors[key];
  } catch (err) {
    errors[key] = err?.message || 'Connect couldn’t open the meeting.';
  } finally {
    acting = false;
    draw();
  }
});

// The countdown ("Starts in 2 min"), the recording's clock and a system theme that changes.
setInterval(draw, 15_000);
setInterval(() => {
  for (const tick of root.querySelectorAll('.ma-tick[data-since]')) tick.textContent = clock(Date.now() / 1000 - Number(tick.dataset.since));
}, 1_000);
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
  if (theme === 'system') window.__cmTheme?.set('system');
});
tauri.event.listen('meeting-alert:changed', () => load().catch(() => {}));
load().catch(() => {});
