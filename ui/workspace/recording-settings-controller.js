// Meeting recording's actions (`rec-*`): the top bar and its popover, Settings › Recording and the
// Set up recording sheet. Workspace changes go through `mutate` (operation id and revision); the
// setup status is read with `query`. Nothing here records by itself: Record, Join & record and
// the setup's test run only on a click.
import { featureOn } from './selectors.js';
import { sizeOf } from './view-recording-setup.js';

const SETUP_SHOWN = 'codemie.recording.setup';
// Set once the Record button's hint is dismissed or its menu has opened.
const HINT_SEEN = 'codemie.recording.hint';
const STEPS = ['perms', 'model', 'test', 'keep', 'done'];

export const newRecordingView = () => ({
  // The setup status native read last (`recording_setup_status`), and why the last read failed.
  status: null,
  error: null,
  muted: false,
  // The last live lines of the part being recorded (`liveStamp`), and the newest one's number.
  lines: [],
  liveStamp: null,
  liveLast: -1,
  setup: { open: false, step: 0, test: { state: 'idle' }, keep: { background: true, launchAtLogin: true } },
});

/** The status is read again when Health or Settings › Recording shows, or the window comes back,
 *  at most this often. */
const FRESH_MS = 5000;

const NUMBERS = new Set(['waitTeamsMin']);

/** The value a `rec-set` control holds, as the setting stores it. */
function valueOf(key, el) {
  if (el.type === 'checkbox') return !!el.checked;
  if (NUMBERS.has(key)) return Number(el.value);
  return el.value;
}

/** What a download's row shows besides its bytes: a change here redraws, bytes alone patch. */
const downloadShape = status => JSON.stringify((status?.models || []).map(m => [m.id, m.state?.state, !!m.download?.running, m.download?.error || null]));

/**
 * `prefs`: `{get, set}` for the once-only setup and hint flags. `patch(models)`: updates the download
 * progress shown in place, true when that covered it (else the page redraws). `now`: ms.
 * `ask(choose)`: shows Record's chooser (`chooseBody`), whose buttons are `rec-choose`.
 */
export function createRecordingController({ state, snap, mutate, query, render, toast, route, openSettings = () => route('settings', 'meetings-recording'), openMeeting = id => route('meetings', id), prefs = null, patch = () => false, now = Date.now, ask = () => {} }) {
  if (!state.recording) state.recording = newRecordingView();
  const v = () => state.recording;
  let polling = null;
  let lastRead = 0;
  let failedAt = 0;
  let reading = null;

  /** Reads the setup status; while a model downloads, again each second (also after a failed
   *  read). */
  async function load() {
    try {
      const next = await query('recording_setup_status', {});
      Object.assign(v(), { status: next, error: null });
      lastRead = now();
      failedAt = 0;
      return next;
    } catch (err) {
      v().error = err?.message || String(err);
      lastRead = 0;
      failedAt = now();
      throw err;
    } finally {
      poll();
    }
  }

  function poll() {
    if (polling || !(v().status?.models || []).some(m => m.download?.running)) return;
    polling = setTimeout(async () => {
      polling = null;
      const before = downloadShape(v().status);
      try {
        await load();
      } catch {
        return;
      }
      if (downloadShape(v().status) === before && patch(v().status.models)) return;
      await render();
    }, 1000);
  }

  /** Reads the status again unless it was read in the last 5 s; after a failed read, again a
   *  second later. True when it read it. */
  function refresh() {
    if (reading) return reading.then(() => false);
    if ((lastRead && now() - lastRead < FRESH_MS) || (failedAt && now() - failedAt < 1000)) return Promise.resolve(false);
    const shown = v().error;
    reading = load().then(() => true, async () => {
      if (v().error !== shown) await render();
      return false;
    }).finally(() => { reading = null; });
    return reading;
  }

  /** New live lines (`recording:live`) for the popover: its last three. True when any were new. */
  function live({ stamp, lines } = {}) {
    if (!stamp || !Array.isArray(lines)) return false;
    if (v().liveStamp !== stamp) Object.assign(v(), { lines: [], liveStamp: stamp, liveLast: -1 });
    const fresh = lines.filter(l => Number.isInteger(l?.n) && l.n > v().liveLast);
    if (!fresh.length) return false;
    v().liveLast = fresh[fresh.length - 1].n;
    v().lines = [...v().lines, ...fresh.map(({ who, text, at }) => ({ who, text, at }))].slice(-3);
    return true;
  }

  async function act(action, data = {}) {
    await mutate('recording_act', { action, ...data });
  }

  /** Record (`record_any`: Record now). When Connect can't tell which call this is, nothing
   *  starts and native answers `choose`: the chooser asks, and the pick records
   *  (`rec-choose`). */
  async function record(action, data = {}) {
    const out = await mutate('recording_act', { action, ...data });
    if (out?.choose) ask(out.choose);
    return out;
  }

  /** The tray's Record couldn't tell (`recording:choose`): the window asks. */
  function choose(payload) {
    if (payload && Array.isArray(payload.meetings)) ask(payload);
  }

  /** Whether the Record button's one-time hint is still to be seen. */
  const unseen = () => !!prefs && !prefs.get(HINT_SEEN);
  /** Whether the hint shows now: still unseen, and not under the Set up recording sheet. */
  const hint = () => unseen() && !v().setup?.open;

  /** The Record menu opened: the hint has done its job. True when this opening set the flag. */
  function menuOpened() {
    if (!unseen()) return false;
    prefs.set(HINT_SEEN, '1');
    return true;
  }

  /** Opens Set up recording at its first step (Plugins' Set up, Settings' Set up again). It
   *  counts as the once: the first-time opening doesn't start it over. */
  async function setUp() {
    prefs?.set(SETUP_SHOWN, '1');
    // Both ticked (decision 12), whatever General says now.
    v().setup = { ...newRecordingView().setup, open: true, keep: { background: true, launchAtLogin: true } };
    await load().catch(() => null);
    await render();
  }

  /** The sheet opens once, when `features` first contains `recording`. */
  function maybeSetUp(s, p = prefs) {
    if (!p || !s?.features?.includes('recording') || p.get(SETUP_SHOWN)) return false;
    p.set(SETUP_SHOWN, '1');
    v().setup = { ...newRecordingView().setup, open: true };
    load().catch(() => null).then(render);
    return true;
  }

  /** The plugin went: the next install opens the sheet again. */
  function forgetSetUp(p = prefs) {
    p?.set(SETUP_SHOWN, '');
  }

  /** Meeting Recorder was removed: setup opens again next time, and the speech models go when
   *  the person ticked it, each that the status lists, through `mutate` as Remove does. */
  async function featureRemoved({ removeModels = false } = {}, p = prefs) {
    forgetSetUp(p);
    if (!removeModels) return;
    const status = v().status || await load().catch(() => null);
    const ids = (status?.models || []).map(m => m.id);
    const failed = [];
    for (const id of ids) {
      try {
        await mutate('recording_model_remove', { id });
      } catch (err) {
        failed.push(err?.message || String(err));
      }
    }
    if (!ids.length) toast(`Connect couldn’t remove the speech models: ${v().error || 'it couldn’t read which are there.'}`, 'error');
    else if (failed.length) toast(`Connect couldn’t remove the speech models: ${failed[0]}`, 'error');
    else toast('The speech models are removed.', 'success');
  }

  /** The speech models' download size together ("0.8 GB"), or '' before the status is read. */
  function modelsSize() {
    const models = v().status?.models || [];
    return models.length ? sizeOf(models.reduce((n, m) => n + Number(m.bytes || 0), 0)) : '';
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
      case 'rec-record': return record('record');
      case 'rec-record-any': return record('record_any');
      // A pick in the chooser. With a Teams call on Record and Record now are the same, and with
      // none only Record now asks: Record now records the pick either way.
      case 'rec-choose': {
        el.closest?.('dialog')?.close();
        return record('record_any', d.new ? { asNew: true } : { meetingId: d.id });
      }
      case 'rec-hint-dismiss': prefs?.set(HINT_SEEN, '1'); return render();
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
        if (!d.perm) return undefined;
        const out = await query('recording_permission_request', { id: d.perm });
        if (v().status && out?.permissions) v().status.permissions = out.permissions;
        return render();
      }
      case 'rec-perm-check': await load().catch(() => null); return render();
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

  return { handle, choose, live, load, refresh, setUp, maybeSetUp, forgetSetUp, featureRemoved, modelsSize, hint, menuOpened, on: () => featureOn({ snapshot: snap() }, 'recording') };
}
