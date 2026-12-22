// The "Make notes for…" picker's body (spec docs/superpowers/specs/2026-12-09-missed-meetings-catch-up-design.md § 7):
// the transcripts without notes in two groups — the meetings Connect caught up after it wasn't
// watching, then the rest — each a checkbox with its date and the template its notes will use,
// and where the notes go in Knowledge. Pure: the controller opens it and reads the form.
import { escapeHtml as e } from './store.js';
import { button, select } from './ui.js';
import { formatDate, formatTime } from './format.js';
import { resolveTemplate, rulesOf } from './meetings-model.js';

const GROUPS = [['missed', 'Missed while Connect was off'], ['earlier', 'Earlier without notes']];

function row(s, m, rules, ticked, zone) {
  const when = `${formatDate(m.start, zone, { weekday: 'short', month: 'short', day: 'numeric' })}, ${formatTime(m.start, zone)}`;
  const template = resolveTemplate(m.ev, m.rec, s, rules).template?.name || 'Meeting notes';
  return `<label class="ws-mtg-pick-row"><input type="checkbox" name="pick" value="${e(m.id)}"${ticked.has(m.id) ? ' checked' : ''}><span class="ws-mtg-pick-title">${e(m.title)}</span><span class="ws-mtg-pick-meta">${e(when)} · ${e(template)}</span></label>`;
}

/**
 * `groups` ({missed, earlier}: meeting items, newest first), `ticked` (a Set of ids), `vaults`
 * ([{id, name}] from the Knowledge plugin; none: no vault choice), `vault` (the choice shown:
 * '' each meeting's own, a vault id, or 'off').
 */
export function pickerBody(s, groups, { ticked = new Set(), vaults = [], vault = '', zone = 'UTC' } = {}) {
  const rules = rulesOf(s);
  const sets = GROUPS.filter(([key]) => groups[key]?.length).map(([key, label]) => `<fieldset class="ws-mtg-pick-group" data-group="${key}">
      <legend><span>${e(label)}</span><span class="ws-spacer"></span>${button('All', { action: 'meeting-picker-all', variant: 'ghost', size: 'sm', attrs: { 'data-group': key } })}${button('None', { action: 'meeting-picker-none', variant: 'ghost', size: 'sm', attrs: { 'data-group': key } })}</legend>
      ${groups[key].map(m => row(s, m, rules, ticked, zone)).join('')}
    </fieldset>`).join('');
  const options = [['', 'Each meeting’s own vault'], ...vaults.map(v => [v.id, v.name || v.id]), ['off', 'Don’t send to Knowledge']];
  const choice = vaults.length ? `<label class="ws-field ws-mtg-pick-vault"><span class="ws-field-label">Knowledge vault</span>${select(options, vault || '', { name: 'vault' })}<small class="ws-field-hint" data-vault-hint></small></label>` : '';
  // Only the meetings scroll; the vault stays in view under them.
  return `<div class="ws-mtg-picker"><div class="ws-mtg-pick-list">${sets}</div>${choice}</div>`;
}
