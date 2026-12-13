// Set up recording (spec §10, prototype state 3): the sheet that opens once when Meeting Recorder
// turns recording on — permissions, the speech model, a short test, keep Connect running, and a
// summary. Pure: the sheet's view, the setup status and the snapshot in, HTML out. Drawn in the
// CodeMie setup sheet's frame (`cm-sheet`).
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { badge, button, spinner } from './ui.js';

export const STEPS = [
  ['perms', 'Permissions', 'Microphone and call audio'],
  ['model', 'Speech model', 'Parakeet v3'],
  ['test', 'Try it', 'A short speed test'],
  ['keep', 'Keep Connect running', 'So it catches calls'],
  ['done', 'Summary', 'Your defaults'],
];

const words = platform => (platform === 'windows'
  ? { computer: 'this PC', system: 'Windows', menuBar: 'system tray' }
  : { computer: 'this Mac', system: 'macOS', menuBar: 'menu bar' });

const MIB = 1024 ** 2;
const MB = n => Math.round(Number(n || 0) / MIB);
/** A download's size as the prototype writes it: "0.7 GB", "140 MB". */
export const sizeOf = bytes => (bytes >= 512 * MIB ? `${(bytes / 1024 ** 3).toFixed(1)} GB` : `${MB(bytes)} MB`);
/** All the speech models together, from the status ("0.8 GB"), or '' before it is read. */
const totalOf = status => {
  const models = status?.models || [];
  return models.length ? sizeOf(models.reduce((n, m) => n + Number(m.bytes || 0), 0)) : '';
};
const pctOf = (done, total) => (total ? Math.min(100, Math.floor((done / total) * 100)) : 0);

/** What a model shows: its bytes so far, whether it downloads, is done or stopped. */
export function modelProgress(m) {
  const d = m.download;
  const done = d?.running ? d.done : Math.max(Number(m.have || 0), Number(d?.done || 0));
  const ready = m.state?.state === 'ready';
  return { ready, running: !!d?.running, done: ready ? m.bytes : done, total: m.bytes, pct: ready ? 100 : pctOf(done, m.bytes), error: d?.error || null };
}

/** "357 of 681 MB" while a model downloads. */
export const progressText = m => {
  const p = modelProgress(m);
  return `${MB(p.done)} of ${MB(p.total)} MB`;
};

/** A permission's row: allowed, not confirmed (call audio on a Mac until sound is heard) or a
 *  button that asks. */
function permRow(p, title, text, iconName, { optional = false, platform } = {}) {
  const state = p?.state || 'not_asked';
  const right = state === 'granted' ? badge('Allowed', 'success', 'check')
    : state === 'unsupported' ? badge('Not on this system', 'warning', 'alert')
      : button(platform === 'windows' ? 'Open Windows settings' : state === 'unknown' ? 'Check' : 'Allow', { action: 'rec-perm', size: 'sm', variant: optional ? 'secondary' : 'primary', attrs: { 'data-perm': p?.id } });
  const note = state === 'unknown' ? `<small class="rec-perm-note">${badge('Not confirmed', 'neutral')} ${e(p?.fix || '')}</small>` : state === 'denied' && p?.fix ? `<small class="rec-perm-note">${e(p.fix)}</small>` : '';
  return `<div class="cm-benefit rec-sheet-perm" data-state="${e(state)}"><span class="cm-benefit-icon">${icon(iconName)}</span><div><strong>${e(title)}${optional ? ` ${badge('Optional', 'neutral')}` : ''}</strong><span>${text}</span>${note}</div><div class="rec-sheet-perm-act">${right}</div></div>`;
}

const byId = (status, id) => (status?.permissions || []).find(p => p.id === id);

function permsView(sh, status, w, s, error) {
  if (!status) {
    const body = error
      ? `<div class="cm-problem cm-problem-warn"><strong>${icon('alert')}${e(error)}</strong><p>${button('Check again', { action: 'rec-perm-check', iconName: 'refresh' })}</p></div>`
      : `<div class="cm-benefits"><div class="cm-benefit rec-sheet-reading"><span class="cm-status">${spinner('Reading')}<span>Reading the permissions…</span></span></div></div>`;
    return {
      title: 'Let Connect hear your calls',
      text: `Connect records only the calls you choose. ${w.system} asks once for each permission.`,
      body,
      left: button('Not now', { action: 'rec-setup-close', variant: 'ghost' }),
      right: button('Continue', { action: 'rec-setup-next', variant: 'primary', iconRight: 'arrow', disabled: true }),
    };
  }
  const win = status?.platform === 'windows';
  const mic = byId(status, 'microphone');
  const body = win
    ? `<div class="cm-benefits">${permRow(mic, 'Microphone', 'Windows asks once: <em>Let desktop apps access your microphone</em>.', 'mic', { platform: 'windows' })}
        <div class="cm-benefit"><span class="cm-benefit-icon">${icon('speaker')}</span><div><strong>Call audio</strong><span>Needs no permission. Connect records what this PC plays, so other sounds on it are recorded too. A headset keeps them out.</span></div></div></div>`
    : `<div class="cm-benefits">${permRow(mic, 'Microphone', 'Your voice.', 'mic')}
        ${permRow(byId(status, 'system_audio'), 'Call audio', 'What others say in your calls. macOS calls it System Audio Recording.', 'speaker')}
        ${permRow(byId(status, 'accessibility'), 'Accessibility', 'Follows Teams’ mute and names speakers from the Teams window.', 'hand', { optional: true })}</div>`;
  const ready = mic?.state === 'granted';
  return {
    title: 'Let Connect hear your calls',
    text: `Connect records only the calls you choose. ${w.system} asks once for each permission.`,
    body: `${body}<p class="cm-time-note rec-sheet-note">${icon('shield')}<span>Audio and transcription stay on ${w.computer}. Only text is saved with the meeting.</span></p>`,
    left: button('Not now', { action: 'rec-setup-close', variant: 'ghost' }),
    note: ready ? '' : 'Allow the microphone to go on',
    right: button('Continue', { action: 'rec-setup-next', variant: 'primary', iconRight: 'arrow', disabled: !ready }),
  };
}

function modelView(sh, status, w) {
  const models = status?.models || [];
  const row = (m, iconName, name, what) => {
    const p = modelProgress(m);
    const side = p.ready ? `${icon('check-circle')}${sizeOf(m.bytes)}`
      : p.running ? `<span data-model-bytes="${e(m.id)}">${progressText(m)}</span>`
        : button(p.done > 0 ? 'Resume' : `Download · ${sizeOf(m.bytes)}`, { action: 'rec-model-download', size: 'sm', iconName: 'download', attrs: { 'data-id': m.id } });
    return `<div class="rec-dl-row"><span class="rec-dl-icon">${icon(iconName)}</span><div class="rec-dl-copy"><strong>${e(name)}</strong><span>${e(what)}</span><div class="cm-progress"><span data-model-bar="${e(m.id)}" style="width:${p.pct}%"></span></div>${p.error ? `<small class="ws-error-text">${e(p.error)}</small>` : ''}</div><span class="rec-dl-size">${side}</span></div>`;
  };
  const [speech, speakers] = [models.find(m => m.id.startsWith('parakeet')), models.find(m => m.id.startsWith('sortformer'))];
  const done = models.length > 0 && models.every(m => m.state?.state === 'ready');
  return {
    title: 'Download the speech model',
    text: `Transcription runs on ${w.computer}. The models download once${totalOf(status) ? `, about ${totalOf(status)}` : ''}.`,
    body: `<div class="rec-dl">${speech ? row(speech, 'wave', 'Parakeet TDT 0.6B v3', 'Speech to text · 25 languages') : ''}${speakers ? row(speakers, 'users', 'Speaker separation', 'Tells the voices apart') : ''}</div>
      <p class="rec-attrib">Parakeet TDT 0.6B v3 and Streaming Sortformer by NVIDIA, CC-BY-4.0. Stored in Connect’s data folder; remove them any time in Settings › Recording.</p>`,
    left: button('Back', { action: 'rec-setup-go', variant: 'ghost', attrs: { 'data-step': '0' } }),
    note: done ? '' : 'Keeps downloading if you close this',
    right: button('Continue', { action: 'rec-setup-next', variant: 'primary', iconRight: 'arrow', disabled: !done }),
  };
}

function testView(sh, status, w) {
  const t = sh.test || { state: 'idle' };
  let body;
  if (t.state === 'work') {
    body = `<div class="rec-test"><div class="rec-test-go"><span class="cm-status">${spinner('Testing')}<span>Transcribing test audio on ${w.computer}…</span></span></div></div>`;
  } else if (t.state === 'done') {
    const rtf = Number(t.rtf || 0).toFixed(2).replace(/0$/, '');
    body = `<div class="rec-test">${t.text ? `<div class="rec-test-text"><div class="rec-test-line"><span class="rec-test-who">Heard</span><p>${e(t.text)}</p></div></div>` : ''}
      <div class="rec-test-result">${icon(t.liveCapable ? 'check-circle' : 'info')}<div><strong>${t.liveCapable ? 'Fast enough for live transcription' : 'Transcript after the call'}</strong><span>10 seconds of sound took ${(Number(t.rtf || 0) * 10).toFixed(1)} seconds (${rtf}× real time).${t.liveCapable ? '' : ` ${w.computer} records during the call and transcribes when it ends.`}</span></div></div>
      <div>${button('Try again', { action: 'rec-setup-test', variant: 'ghost', size: 'sm', iconName: 'refresh' })}</div></div>`;
  } else {
    body = `<div class="rec-test"><div class="rec-test-go">${button('Start the test', { action: 'rec-setup-test', variant: 'primary', iconName: 'record-ring' })}<span class="ws-muted ws-hint">Connect transcribes 10 seconds of test audio and measures how fast.</span></div>${t.error ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(t.error)}</span></p>` : ''}</div>`;
  }
  return {
    title: 'Try it: 10 seconds',
    text: `Connect transcribes a short clip on ${w.computer} and measures how fast, to choose between a live transcript and one after the call.`,
    body,
    left: button('Back', { action: 'rec-setup-go', variant: 'ghost', attrs: { 'data-step': '1' } }),
    right: t.state === 'done' ? button('Continue', { action: 'rec-setup-next', variant: 'primary', iconRight: 'arrow' }) : button('Skip', { action: 'rec-setup-next', variant: 'secondary', iconRight: 'arrow', disabled: t.state === 'work' }),
  };
}

function keepView(sh, status, w) {
  const k = sh.keep;
  const choice = (key, title, text) => `<label class="cm-choice"><input type="checkbox" data-action="rec-setup-keep" data-key="${key}"${k[key] ? ' checked' : ''}><span class="cm-choice-mark cm-choice-check">${icon('check')}</span><span class="cm-choice-copy"><strong>${e(title)}</strong><span>${e(text)}</span></span></label>`;
  return {
    title: 'Keep Connect running',
    text: 'Connect has to be running to catch calls.',
    body: `<div class="cm-choices">${choice('background', 'Run in the background', `Closing the window keeps Connect in the ${w.menuBar}.`)}${choice('launchAtLogin', 'Open at login', `Starts Connect when you sign in to ${w.computer}.`)}</div>
      ${!k.background ? `<p class="ws-inline-note ws-warning rec-keep-note">${icon('info')}<span>Calls are caught only while the Connect window is open.</span></p>` : ''}
      <p class="cm-time-note rec-sheet-note">${icon('settings')}<span>Both live in Settings › General too.</span></p>`,
    left: button('Back', { action: 'rec-setup-go', variant: 'ghost', attrs: { 'data-step': '2' } }),
    right: button('Continue', { action: 'rec-setup-next', variant: 'primary', iconRight: 'arrow' }),
  };
}

function doneView(sh, status, w, s) {
  const r = s?.settings?.meetings?.recording || {};
  const k = sh.keep;
  const row = (iconName, label, value) => `<div class="cm-summary-row">${icon(iconName)}<span>${e(label)}</span><strong>${e(value)}</strong><button type="button" class="cm-link" data-action="rec-setup-change">Change</button></div>`;
  const live = sh.test?.state === 'done' ? (sh.test.liveCapable ? `Adaptive · live on ${w.computer}` : 'Adaptive · after the call') : 'Adaptive';
  return {
    title: 'Recording is ready',
    text: 'Your defaults. Change any of them now or later in Settings › Recording.',
    body: `<div class="cm-done"><span class="cm-done-mark">${icon('check')}</span><div class="cm-summary">
      ${row('calendar', 'Calendar meetings', { ask: 'Ask at the start', always: 'Always', manual: 'Manual' }[r.calendar || 'ask'])}
      ${row('chat', 'Other Teams calls', { ask: 'Ask', manual: 'Manual' }[r.otherCalls || 'ask'] || 'Ask')}
      ${row('transcript', 'Live transcript', live)}
      ${row('users', 'Speaker names', r.readNames === false ? 'After the call' : 'From the Teams window')}
      ${row('merge', 'When both exist', { combined: 'Best of both', teamsFirst: 'Teams first', ask: 'Ask me' }[r.both || 'combined'])}
      ${row('drive', 'Audio', r.keepAudio ? 'Kept in Connect’s data folder' : 'Deleted after transcription')}
      ${row('monitor', 'Keep running', k.background ? `In the background${k.launchAtLogin ? ' · opens at login' : ''}` : `Only while the window is open${k.launchAtLogin ? ' · opens at login' : ''}`)}
    </div><p class="cm-time-note">${icon('mic')}<span>Record any call from the Record button at the top right, or Join &amp; record when a Teams meeting starts.</span></p></div>`,
    left: button('Open Recording settings', { action: 'rec-setup-change', variant: 'ghost', iconName: 'settings' }),
    right: button('Done', { action: 'rec-setup-done', variant: 'primary' }),
  };
}

const VIEWS = { perms: permsView, model: modelView, test: testView, keep: keepView, done: doneView };

/** The rail's answer for a finished step. */
function railAnswer(id, sh, status) {
  return {
    perms: status?.platform === 'windows' ? 'Microphone allowed' : byId(status, 'accessibility')?.state === 'granted' ? 'All three allowed' : 'Microphone allowed',
    model: `Downloaded · ${totalOf(status)}`,
    test: sh.test?.state === 'done' ? `${sh.test.liveCapable ? 'Live' : 'After the call'} · ${Number(sh.test.rtf || 0).toFixed(2)}× real time` : 'Skipped',
    keep: sh.keep.background ? (sh.keep.launchAtLogin ? 'Background · at login' : 'In the background') : 'Only while open',
  }[id];
}

/** The sheet, or '' while it is closed. */
export function setupSheet(sh, status, s, error = null) {
  if (!sh?.open) return '';
  const w = words(status?.platform);
  const old = status && status.supported === false;
  const step = Math.max(0, Math.min(STEPS.length - 1, sh.step || 0));
  const current = STEPS[step][0];
  const rail = STEPS.map(([id, title, sub], i) => {
    const st = old ? (i === 0 ? 'current' : 'todo') : i === step ? 'current' : i < step ? 'done' : 'todo';
    const jump = st === 'done' && current !== 'done';
    const hint = id === 'model' && totalOf(status) ? `${sub} · about ${totalOf(status)}` : sub;
    return `<button type="button" class="cm-rail-step" data-state="${st}" ${jump ? `data-action="rec-setup-go" data-step="${i}"` : 'tabindex="-1"'}><span class="cm-rail-num">${st === 'done' ? icon('check') : i + 1}</span><span class="cm-rail-copy"><strong>${e(title)}</strong><span>${e(st === 'done' ? railAnswer(id, sh, status) || hint : hint)}</span></span></button>`;
  }).join('');
  const view = old ? {
    title: `Recording needs a newer ${w.system}`,
    body: `<div class="cm-problem cm-problem-warn"><strong>${icon('alert')}${e(status.note || 'Recording needs macOS 14.2 or later.')}</strong><p>Call audio can be recorded only on newer systems, so recording stays off. Everything else in Connect works as before.</p></div>`,
    right: button('Close', { action: 'rec-setup-close', variant: 'primary' }),
  } : VIEWS[current](sh, status, w, s, error);
  const eyebrow = `Step ${old ? 1 : step + 1} of ${STEPS.length}`;
  return `<div class="cm-sheet-panel" role="dialog" aria-modal="true" aria-label="Set up recording" tabindex="-1" data-step-key="rec:${current}">
    <aside class="cm-rail">
      <div class="cm-rail-brand"><img class="ws-logo-dark" src="workspace/assets/logo-full-dark.svg" alt="EPAM AI/Run CodeMie"><img class="ws-logo-light" src="workspace/assets/logo-full-light.svg" alt="EPAM AI/Run CodeMie"></div>
      <div class="cm-rail-title">Set up recording</div>
      <div class="cm-rail-steps">${rail}</div>
      <div class="cm-rail-foot"><div class="cm-rail-runtime">${icon('shield')}<span>Audio and transcription stay on ${w.computer}.</span></div><span>From Meeting Recorder.</span></div>
    </aside>
    <section class="cm-stage">
      <header class="cm-stage-head"><div><p class="ws-eyebrow">${e(eyebrow)}</p><h2>${e(view.title)}</h2>${view.text ? `<p>${view.text}</p>` : ''}</div>${button('', { action: 'rec-setup-close', iconName: 'close', variant: 'ghost', title: current === 'done' ? 'Close' : 'Close — progress is kept' })}</header>
      <div class="cm-stage-body">${view.body}</div>
      <footer class="cm-stage-foot">${view.left || ''}<span class="ws-spacer"></span>${view.note ? `<span class="cm-foot-note">${e(view.note)}</span>` : ''}${view.right || ''}</footer>
    </section>
  </div>`;
}
