// Meeting recording's actions (`rec-*`): the top bar and its popover, Settings › Recording and the
// Set up recording sheet. Workspace changes go through `mutate` (operation id and revision); the
// setup status is read with `query`. Nothing here records by itself: Record, Join & record and
// the setup's test run only on a click.
import { featureOn } from './selectors.js';

const SETUP_SHOWN = 'codemie.recording.setup';
const STEPS = ['perms', 'model', 'test', 'keep', 'done'];

export const newRecordingView = () => ({
  // The setup status native read last (`recording_setup_status`).
  status: null,
  muted: false,
  lines: [],
  setup: { open: false, step: 0, test: { state: 'idle' }, keep: { background: true, launchAtLogin: true } },
});

const NUMBERS = new Set(['waitTeamsMin']);

/** The value a `rec-set` control holds, as the setting stores it. */
function valueOf(key, el) {
  if (el.type === 'checkbox') return !!el.checked;
  if (NUMBERS.has(key)) return Number(el.value);
  if (key === 'languages') return el.value ? [el.value] : [];
  return el.value;
}

export function createRecordingController({ state, snap, mutate, query, render, toast, route, openSettings = () => route('settings', 'meetings-recording'), openMeeting = id => route('meetings', id) }) {
  if (!state.recording) state.recording = newRecordingView();
  const v = () => state.recording;
  let polling = null;

  /** Reads the setup status, and again each second while a model downloads. */
  async function load() {
    v().status = await query('recording_setup_status', {});
    const running = (v().status?.models || []).some(m => m.download?.running);
    if (running && !polling) {
      polling = setTimeout(async () => {
        polling = null;
        try { await load(); await render(); } catch { /* the next open reads it again */ }
      }, 1000);
    }
    return v().status;
  }

  async function act(action, data = {}) {
    await mutate('recording_act', { action, ...data });
  }

  /** Opens Set up recording at its first step. */
  async function setUp() {
    const s = snap();
    v().setup = { ...newRecordingView().setup, open: true, keep: { background: true, launchAtLogin: true } };
    // Both ticked (decision 12), whatever General says now.
    if (s?.settings) v().setup.keep = { background: true, launchAtLogin: true };
    await load().catch(() => null);
    await render();
  }

  /** The sheet opens once, when `features` first contains `recording`. */
  function maybeSetUp(s, prefs) {
    if (!s?.features?.includes('recording') || prefs.get(SETUP_SHOWN)) return false;
    prefs.set(SETUP_SHOWN, '1');
    v().setup = { ...newRecordingView().setup, open: true };
    load().then(render).catch(() => {});
    return true;
  }

  /** The plugin went: the next install opens the sheet again. */
  function forgetSetUp(prefs) {
    prefs.set(SETUP_SHOWN, '');
  }

  async function runTest() {
    const t = v().setup.test;
    Object.assign(t, { state: 'work', error: null });
    await render();
    try {
      const out = await mutate('recording_test', {});
      Object.assign(t, { state: 'done', rtf: out.rtf, liveCapable: !!out.liveCapable, text: out.text || '' });
    } catch (err) {
      Object.assign(t, { state: 'idle', error: err?.message || String(err) });
    }
    await render();
  }

  async function next() {
    const sh = v().setup;
    if (STEPS[sh.step] === 'keep') {
      await mutate('settings_update', { background: !!sh.keep.background, launchAtLogin: !!sh.keep.launchAtLogin });
    }
    sh.step = Math.min(STEPS.length - 1, sh.step + 1);
    await render();
  }

  async function handle(action, el = {}) {
    const d = el.dataset || {};
    switch (action) {
      case 'rec-record': return act('record');
      case 'rec-join': return act('join_record', { meetingId: d.id });
      case 'rec-stop': return act('stop');
      case 'rec-cancel': return act('cancel');
      case 'rec-mute': {
        const on = !!el.checked;
        v().muted = on;
        return act('mute', { on });
      }
      case 'rec-open-meeting': return openMeeting(d.id);
      case 'rec-problem-open': return openSettings();
      case 'rec-set': {
        await mutate('recording_settings_save', { [d.key]: valueOf(d.key, el) });
        return undefined;
      }
      case 'rec-keep-running': return mutate('settings_update', { background: true });
      case 'rec-perm': {
        const out = await query('recording_permission_request', { id: d.perm });
        if (v().status && out?.permissions) v().status.permissions = out.permissions;
        return render();
      }
      case 'rec-perm-check': await load(); return render();
      case 'rec-model-download':
        await mutate('recording_model_download', { id: d.id });
        await load();
        return render();
      case 'rec-model-remove':
        await mutate('recording_model_remove', { id: d.id });
        toast('The speech model is removed.', 'success');
        await load();
        return render();
      case 'rec-setup-open': return setUp();
      case 'rec-setup-close': v().setup.open = false; return render();
      case 'rec-setup-next': return next();
      case 'rec-setup-go': v().setup.step = Math.max(0, Math.min(STEPS.length - 1, Number(d.step) || 0)); return render();
      case 'rec-setup-test': return runTest();
      case 'rec-setup-keep': v().setup.keep[d.key] = !!el.checked; return render();
      case 'rec-setup-done': v().setup.open = false; toast('Meeting recording is ready.', 'success'); return render();
      case 'rec-setup-change': v().setup.open = false; return openSettings();
      default: return undefined;
    }
  }

  return { handle, load, setUp, maybeSetUp, forgetSetUp, on: () => featureOn({ snapshot: snap() }, 'recording') };
}
