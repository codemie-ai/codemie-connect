// Templates from plugins (docs/superpowers/specs/2026-12-01-plugin-templates-design.md § 5): the
// window's pure helpers over the snapshot's `automationTemplates`, and the promise that what a
// plugin template shows is what the editor saves. The templates come from the Rust contract
// fixture (`plugin-templates.json`, an invented `people` plugin).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { automationTemplatesOf, isPluginTemplate, fromPlugin, usesOf, lostUses, usesText } from '../workspace/plugin-templates-model.js';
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

// ---------------------------------------------------------------- when a template is missing

const RETRO = 'plugin.crew.retro';
const PLAN = 'plugin.crew.plan';
const note = (id, kind = 'plugin') => ({ id, name: id, kind });
const ruleRec = (id, template) => ({ id, kind: 'meeting_rule', data: { field: 'title', value: 'retro', template, autoNotes: false, on: true, order: 0 } });
const autoRec = (id, name, meetingSummary) => ({ id, kind: 'automation', data: { name, deliver: { today: false, notify: false, draftReply: false, createTasks: false, meetingSummary } } });
const meetingRec = template => ({ id: 'mtg-1', kind: 'meeting', data: { template, docs: [{ id: 'notes', template }] } });
/** A snapshot whose default, two rules, a pin and two summary automations use the crew plugin's
 *  templates; a third rule, a pin and an automation use built-in ones. */
function used({ templates = [note('meeting-notes', 'builtin'), note(RETRO), note(PLAN)] } = {}) {
  return {
    noteTemplates: templates,
    settings: { meetings: { defaultTemplate: RETRO, summaryTabs: [RETRO, 'short-summary', 'plugin:crew', PLAN] } },
    records: [
      ruleRec('r1', RETRO), ruleRec('r2', PLAN), ruleRec('r3', 'short-summary'),
      autoRec('a1', 'Weekly summary', RETRO), autoRec('a2', 'Client summary', PLAN), autoRec('a3', 'Formal', 'formal-summary'),
      { id: 'a4', kind: 'automation', data: { name: 'Morning brief', deliver: { today: true, meetingSummary: null } } },
      meetingRec(RETRO),
    ],
  };
}

test('usesOf counts the default, rules, pins and summary automations that use those ids, and never a meeting’s own choice', () => {
  const s = used();
  assert.deepEqual(usesOf(s, [RETRO]), { default: true, rules: 1, pins: 1, automations: ['Weekly summary'] });
  assert.deepEqual(usesOf(s, [RETRO, PLAN]), { default: true, rules: 2, pins: 2, automations: ['Weekly summary', 'Client summary'] });
  assert.deepEqual(usesOf(s, [PLAN]), { default: false, rules: 1, pins: 1, automations: ['Client summary'] });
  // Nothing uses it: only a meeting chose it.
  const meetingOnly = { ...s, settings: { meetings: {} }, records: [meetingRec('plugin.crew.only')] };
  assert.deepEqual(usesOf(meetingOnly, ['plugin.crew.only']), { default: false, rules: 0, pins: 0, automations: [] });
  assert.deepEqual(usesOf(s, []), { default: false, rules: 0, pins: 0, automations: [] });
  assert.deepEqual(usesOf(null, [RETRO]), { default: false, rules: 0, pins: 0, automations: [] });
});

test('lostUses counts only the plugin note templates the new snapshot lost', () => {
  const before = used();
  const off = { ...before, noteTemplates: before.noteTemplates.filter(t => t.id !== RETRO) };
  assert.deepEqual(lostUses(before, off), { default: true, rules: 1, pins: 1, automations: ['Weekly summary'] });
  // Still there: nothing lost.
  assert.deepEqual(lostUses(before, before), { default: false, rules: 0, pins: 0, automations: [] });
  // A built-in or a user template going is not a plugin change.
  const custom = used({ templates: [note('meeting-notes', 'builtin'), note('tpl-mine', 'custom'), note(RETRO)] });
  custom.settings.meetings.defaultTemplate = 'tpl-mine';
  assert.deepEqual(lostUses(custom, { ...custom, noteTemplates: custom.noteTemplates.filter(t => t.id !== 'tpl-mine') }), { default: false, rules: 0, pins: 0, automations: [] });
  assert.deepEqual(lostUses(null, null), { default: false, rules: 0, pins: 0, automations: [] });
});

test('missing and back: the choices are the same objects and all use the template again', () => {
  const before = used();
  const off = { ...before, noteTemplates: before.noteTemplates.filter(t => t.id !== RETRO && t.id !== PLAN) };
  const lost = lostUses(before, off);
  assert.deepEqual(lost, usesOf(before, [RETRO, PLAN]));
  assert.equal(off.settings, before.settings);
  assert.equal(off.records, before.records);
  const on = { ...off, noteTemplates: before.noteTemplates };
  assert.deepEqual(lostUses(off, on), { default: false, rules: 0, pins: 0, automations: [] });
  assert.deepEqual(usesOf(on, [RETRO, PLAN]), { default: true, rules: 2, pins: 2, automations: ['Weekly summary', 'Client summary'] });
  assert.equal(on.settings, before.settings);
  assert.equal(on.records, before.records);
});

test('usesText says each affected choice and what happens now; nothing when nothing is affected', () => {
  const none = { default: false, rules: 0, pins: 0, automations: [] };
  assert.equal(usesText(none), '');
  assert.equal(usesText({ ...none, default: true }), 'Your default template isn’t available, so Connect uses Meeting notes.');
  assert.equal(usesText({ ...none, rules: 1 }), '1 rule uses your default template.');
  assert.equal(usesText({ ...none, rules: 2 }), '2 rules use your default template.');
  assert.equal(usesText({ ...none, pins: 1 }), '1 pinned tab is hidden.');
  assert.equal(usesText({ ...none, pins: 2 }), '2 pinned tabs are hidden.');
  assert.equal(usesText({ ...none, automations: ['Weekly summary'] }), '“Weekly summary” will skip its runs.');
  assert.equal(usesText({ ...none, automations: ['Weekly summary', 'Client summary'] }), '“Weekly summary” and “Client summary” will skip their runs.');
  assert.equal(usesText({ ...none, automations: ['A', 'B', 'C'] }), '“A”, “B” and “C” will skip their runs.');
  assert.equal(usesText({ default: true, rules: 2, pins: 1, automations: ['Weekly summary'] }),
    'Your default template isn’t available, so Connect uses Meeting notes. 2 rules use your default template. 1 pinned tab is hidden. “Weekly summary” will skip its runs.');
});
