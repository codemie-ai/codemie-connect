// Templates from plugins (docs/superpowers/specs/2026-12-01-plugin-templates-design.md § 5): the
// window's pure helpers over the snapshot's `automationTemplates`, and the promise that what a
// plugin template shows is what the editor saves. The templates come from the Rust contract
// fixture (`plugin-templates.json`, an invented `people` plugin).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { automationTemplatesOf, isPluginTemplate, fromPlugin } from '../workspace/plugin-templates-model.js';
import { draftFromAutomation, toAutomation } from '../workspace/view-automations.js';

const fixture = JSON.parse(readFileSync(new URL('./fixtures/contract/plugin-templates.json', import.meta.url), 'utf8'));

test('what a plugin template shows is what the editor saves', () => {
  assert.ok(fixture.automationTemplates.length >= 5);
  for (const t of fixture.automationTemplates) {
    const saved = toAutomation(draftFromAutomation(t.automation));
    for (const key of ['name', 'trigger', 'read', 'prompt', 'deliver', 'catchUp']) {
      assert.deepEqual(saved[key], t.automation[key], `${t.id}: ${key}`);
    }
  }
});

test('the automation templates of a snapshot, none when the field is missing', () => {
  assert.deepEqual(automationTemplatesOf({ automationTemplates: fixture.automationTemplates }), fixture.automationTemplates);
  assert.deepEqual(automationTemplatesOf({}), []);
  assert.deepEqual(automationTemplatesOf(null), []);
  assert.deepEqual(automationTemplatesOf(undefined), []);
});

test('a plugin template id starts with "plugin."; a tab drawn by plugin code does not', () => {
  for (const t of fixture.automationTemplates) assert.equal(isPluginTemplate(t.id), true, t.id);
  assert.equal(isPluginTemplate('plugin.people.feedback'), true);
  for (const id of ['morning-brief', 'formal-summary', 'plugin:people', 'plugins.x.y', '', null, undefined]) assert.equal(isPluginTemplate(id), false, String(id));
});

test('"From <plugin>" names the plugin, unescaped (the view escapes it)', () => {
  assert.equal(fromPlugin(fixture.automationTemplates[0]), 'From People templates');
  assert.equal(fromPlugin({ pluginName: '<img src=x onerror=alert(1)>' }), 'From <img src=x onerror=alert(1)>');
});
