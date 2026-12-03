// The summary-tab pins Settings › Meetings › Note templates keeps (spec "Pins"): which of
// `settings.meetings.summaryTabs` still apply. Pure: takes the snapshot (`s`) and the plugins
// installed and on (`plugins`, `[{id, name}]`).
import { templatesOf } from './meetings-model.js';

/** The pins that still apply (spec "Pins"): `settings.meetings.summaryTabs`, in order, minus a
 *  deleted template's id or an off (or uninstalled) plugin's. */
export function pinsOf(s, plugins = []) {
  return storedPins(s).filter(pinShows(s, plugins));
}

/** `settings.meetings.summaryTabs` as stored, every entry kept (Settings edits build on this). */
export function storedPins(s) {
  return Array.isArray(s?.settings?.meetings?.summaryTabs) ? s.settings.meetings.summaryTabs : [];
}

/** Whether a pin applies now: its template is in this workspace, or its plugin is on. */
export function pinShows(s, plugins = []) {
  const templates = templatesOf(s);
  const on = new Set(plugins.map(p => p.id));
  return id => (id.startsWith('plugin:') ? on.has(id.slice('plugin:'.length)) : templates.some(t => t.id === id));
}
