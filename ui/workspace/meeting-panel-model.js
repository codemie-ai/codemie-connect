// Compact's Meetings side panel: its saved state, the setting's defaults, the tab a meeting
// starts on and the width that is drawn. Pure; the window draws it.

export const PANEL_KEY = 'codemie.meetings.panel.v1';
export const PANEL = { w: 360, min: 300, max: 600, main: 420, step: 20, grip: 7, narrow: 760 };
const TABS = ['items', 'transcript', 'files'];

/** The saved `{w, open, tab}`; a field that doesn't check out counts as not saved. */
export function readPanel(text) {
  let v;
  try { v = JSON.parse(text); } catch { return {}; }
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {};
  const out = {};
  if (Number.isFinite(v.w) && v.w >= PANEL.min && v.w <= PANEL.max) out.w = v.w;
  if (typeof v.open === 'boolean') out.open = v.open;
  if (TABS.includes(v.tab)) out.tab = v.tab;
  return out;
}

/** The saved state, kept in memory and written to `storage` (whose errors are ignored). */
export function panelStore(storage) {
  let state = {};
  try { state = readPanel(storage.getItem(PANEL_KEY)); } catch { /* none saved */ }
  const save = () => {
    try {
      if (Object.keys(state).length) storage.setItem(PANEL_KEY, JSON.stringify(state));
      else storage.removeItem(PANEL_KEY);
    } catch { /* kept in memory */ }
  };
  return {
    get: () => ({ ...state }),
    set(patch) { state = { ...state, ...patch }; save(); },
    /** Drops `open` and `tab`; the width stays. */
    fresh() { const { w } = state; state = w === undefined ? {} : { w }; save(); },
    reset() { state = {}; save(); },
    changed: () => Object.keys(state).length > 0,
  };
}

/** What is saved, with the Side panel setting (`items`, `transcript`, `closed`) filling in the rest. */
export function panelDefaults(saved, setting) {
  return {
    open: saved.open ?? setting !== 'closed',
    tab: saved.tab ?? (setting === 'transcript' ? 'transcript' : 'items'),
    w: saved.w ?? PANEL.w,
  };
}

export const panelTabs = hasTranscript => (hasTranscript ? [...TABS] : ['items']);

/** `has`: there is a transcript; `made`: there is a document or plugin minutes. */
export function startTab(saved, setting, { has, made }) {
  if (!has) return 'items';
  if (!made) return 'transcript';
  return panelDefaults(saved, setting).tab;
}

/** Whether a tab picked here is saved: only when the saved tab is what the meeting shows. */
export const savesPick = ({ has, made }) => has && made;

export const maxPanel = sectionWidth => sectionWidth - PANEL.main - PANEL.grip;
export const fitPanel = (w, sectionWidth) => Math.max(PANEL.min, Math.min(w, maxPanel(sectionWidth)));
