// Templates from plugins (docs/superpowers/specs/2026-12-01-plugin-templates-design.md § 5): pure
// helpers over what native read from the installed plugins. A plugin template's full id is
// `plugin.<plugin id>.<template id>`; `plugin:<id>` stays a tab drawn by plugin code. Template
// text is untrusted: every view escapes what these return.

const PREFIX = 'plugin.';

/** The snapshot's automation templates from plugins (checked by native, sorted by plugin and
 *  template name); none from an older native without the field. */
export const automationTemplatesOf = s => (Array.isArray(s?.automationTemplates) ? s.automationTemplates : []);

/** Whether a template id is a plugin template's full id. */
export const isPluginTemplate = id => typeof id === 'string' && id.startsWith(PREFIX);

/** "From <plugin>", not escaped. */
export const fromPlugin = t => `From ${t.pluginName}`;

// ---------------------------------------------------------------- when a template is missing
// A plugin turned off, updated or removed can take a note template away. Nothing the user chose
// is rewritten: the default falls back to Meeting notes, a rule to the default, a pin is hidden
// and a summary automation skips its runs, until the template is back.

const NONE = () => ({ default: false, rules: 0, pins: 0, automations: [] });

/** The choices that use any of the note template `ids`: the default, the rules, the pins and the
 *  names of the summary automations. A meeting's own choice isn't counted. */
export function usesOf(s, ids) {
  const out = NONE();
  const set = new Set(ids || []);
  if (!s || !set.size) return out;
  const m = s.settings?.meetings || {};
  out.default = set.has(m.defaultTemplate);
  out.pins = (Array.isArray(m.summaryTabs) ? m.summaryTabs : []).filter(id => set.has(id)).length;
  for (const r of s.records || []) {
    if (r.kind === 'meeting_rule' && set.has(r.data?.template)) out.rules++;
    if (r.kind === 'automation' && set.has(r.data?.deliver?.meetingSummary)) out.automations.push(r.data.name || 'Untitled automation');
  }
  return out;
}

const noteIds = s => (Array.isArray(s?.noteTemplates) ? s.noteTemplates.map(t => t.id) : []);

/** What `after` lost: the uses, in `after`, of the plugin note templates `before` had and `after`
 *  hasn't. */
export function lostUses(before, after) {
  const still = new Set(noteIds(after));
  return usesOf(after, noteIds(before).filter(id => isPluginTemplate(id) && !still.has(id)));
}

const quote = name => `“${name}”`;
const names = list => (list.length > 1 ? `${list.slice(0, -1).map(quote).join(', ')} and ${quote(list.at(-1))}` : quote(list[0]));

/** Each affected choice and what happens now, in one sentence each; '' when nothing is affected.
 *  Not escaped. */
export function usesText(uses) {
  const u = { ...NONE(), ...uses };
  return [
    u.default ? 'Your default template isn’t available, so Connect uses Meeting notes.' : '',
    u.rules ? `${u.rules} ${u.rules === 1 ? 'rule uses' : 'rules use'} your default template.` : '',
    u.pins ? `${u.pins} ${u.pins === 1 ? 'pinned tab is' : 'pinned tabs are'} hidden.` : '',
    u.automations.length ? `${names(u.automations)} will skip ${u.automations.length === 1 ? 'its' : 'their'} runs.` : '',
  ].filter(Boolean).join(' ');
}
