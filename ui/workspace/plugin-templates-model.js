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
