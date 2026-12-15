// Settings → Replies → Your voice: the layers a manual draft is written from, top to bottom.
// The built-in reply layer and each plugin source can be dragged; "Your messages" and Connect
// defaults stay at the bottom. Pure view (state in, HTML out) plus a small controller over
// `voice_layers` (read) and `voice_layers_set` (written through the store's `mutate`).
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { badge, card, select, toggle } from './ui.js';

const FIXED = new Set(['examples', 'defaults']);
const USE_FOR = [['organisation', 'Organisation default'], ['everyone', 'Everyone']];
const PRIVATE_NOTE = 'Not used in drafts yet: private sources wait for a recipient check';

export const newVoiceState = () => ({ layers: null, error: '' });

/** The payload row native reads back: identity, on/off and Use for (the name is native's). */
const payloadRow = l => ({
  key: l.key,
  ...(l.plugin ? { plugin: l.plugin } : {}),
  ...(l.source ? { source: l.source } : {}),
  on: !!l.on,
  useFor: l.useFor || 'organisation',
});

/** The list with the movable row at `from` placed at `to` (both among the movable rows, in the
 *  list's own indexes; `to` is clamped above the fixed rows). Null when nothing changes. */
export function reorderLayers(layers, from, to) {
  const movable = layers.filter(l => !FIXED.has(l.key));
  const fixed = layers.filter(l => FIXED.has(l.key));
  if (!Number.isInteger(from) || from < 0 || from >= movable.length || !movable[from] || FIXED.has(layers[from]?.key)) return null;
  const target = Math.min(Math.max(0, to), movable.length - 1);
  if (target === from) return null;
  const next = [...movable];
  const [row] = next.splice(from, 1);
  next.splice(target, 0, row);
  return [...next, ...fixed];
}

function layerRow(l, index) {
  const fixed = FIXED.has(l.key);
  const attrs = `data-layer-key="${e(l.key)}" data-layer-name="${e(l.name)}" data-index="${index}"${fixed ? '' : ' draggable="true"'}`;
  const grip = fixed ? '' : `<span class="ws-voice-grip" aria-hidden="true">${icon('grip')}</span>`;
  const sw = toggle({
    action: 'voice-toggle', checked: l.on, attrs: { 'data-index': index, 'aria-label': `Use ${l.name}`, ...(l.key === 'defaults' ? { disabled: true } : {}) },
  });
  const useFor = l.private
    ? `<div class="ws-voice-private"><label class="ws-field"><span class="ws-field-label">Use for</span>${select(USE_FOR, l.useFor || 'organisation', { 'data-action': 'voice-use-for', 'data-index': index, 'aria-label': `Use ${l.name} for` })}</label><small class="ws-field-hint">${e(PRIVATE_NOTE)}</small></div>`
    : '';
  const fixedNote = l.key === 'defaults' ? '<small class="ws-field-hint">Always on</small>' : '';
  return `<li class="ws-voice-row" ${attrs}>${grip}<span class="ws-voice-rank">${e(l.rank ?? index + 1)}</span><div class="ws-voice-copy"><strong>${e(l.name)}</strong>${l.plugin ? `<small>${e(l.plugin)}</small>` : ''}${l.private ? badge('Private', 'warning') : ''}${l.banner ? badge('New', 'info') : ''}${fixedNote}</div>${useFor}<div class="ws-voice-control">${sw}</div></li>`;
}

/** The tab's body. `v` is `{layers, error}`; layers are native's, in order. */
export function voicePanel(v = {}) {
  const layers = v.layers;
  const err = v.error ? `<div class="ws-banner ws-banner-warning">${icon('alert')}<div><p>${e(v.error)}</p></div></div>` : '';
  if (!layers) return `${err}${card({ title: 'Your voice', iconName: 'user', body: '<p class="ws-muted">Loading…</p>' })}`;
  const body = `<p class="ws-muted">Drafts are written from these layers, top to bottom: higher rows win. Drag a row to reorder it.</p><ol class="ws-voice-list" data-voice-list>${layers.map(layerRow).join('')}</ol>`;
  return `${err}${card({ title: 'Your voice', iconName: 'user', body })}`;
}

/** The banner shown until Replies is opened: a source or Your messages is waiting to be turned on. */
export function voiceBanner(v) {
  if (!v?.layers?.some(l => l.banner)) return '';
  return `<div class="ws-banner">${icon('info')}<div><strong>A new voice source is available</strong><p>Choose which sources shape your replies in Settings → Replies.</p></div><div class="ws-actions"><button type="button" class="ws-btn ws-btn-primary" data-action="settings-tab" data-tab="replies">Open Replies</button></div></div>`;
}

/** Reads and writes the list. `query(op, data)` reads, `mutate(op, data)` writes; `render` redraws. */
export function createVoiceController({ state, query, mutate, render }) {
  const take = answer => { if (Array.isArray(answer?.layers)) state.layers = answer.layers; };
  async function load() {
    try {
      take(await query('voice_layers', {}));
      state.error = '';
    } catch (err) {
      state.error = err?.message || String(err);
    }
    await render();
  }
  async function save(layers, extra = {}) {
    try {
      take(await mutate('voice_layers_set', { layers: layers.map(payloadRow), ...extra }));
      state.error = '';
    } catch (err) {
      state.error = err?.message || String(err);
      await load();
      return;
    }
    await render();
  }
  let scope;
  return {
    load,
    /** Plugins reloaded: the list is read again before anything saves it. */
    forget() { state.layers = null; },
    /** The active workspace is `workspace`: a list read for another one is dropped (true then),
     *  so no toggle saves it into this one. */
    follow(workspace) {
      const changed = scope !== undefined && workspace !== scope;
      scope = workspace;
      if (changed) state.layers = null;
      return changed;
    },
    /** The tab was opened: read the list and mark it seen so the banners clear. */
    async open() {
      if (!state.layers) await load();
      if (state.layers?.some(l => l.banner)) await save(state.layers, { seen: true });
    },
    async move(from, to) {
      const next = state.layers && reorderLayers(state.layers, from, to);
      if (next) await save(next);
    },
    async toggle(index, on) {
      const l = state.layers?.[index];
      if (!l || l.key === 'defaults') return;
      await save(state.layers.map((x, i) => (i === index ? { ...x, on: !!on } : x)));
    },
    async useFor(index, value) {
      const l = state.layers?.[index];
      if (!l || !l.private || !USE_FOR.some(([v]) => v === value)) return;
      await save(state.layers.map((x, i) => (i === index ? { ...x, useFor: value } : x)));
    },
  };
}
