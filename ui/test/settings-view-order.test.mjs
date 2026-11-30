// The Settings menu, its page descriptions and the Layout lock hint follow the View: Default has
// the original's order (Tasks last in Meetings), Compact keeps this branch's (Tasks in Workspace).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { settings, settingsGroups, settingsTabs, settingsTabFor, LEGACY_TAB_REDIRECTS } from '../workspace/view-settings.js';
import { layoutPanel } from '../workspace/settings-layout.js';
import { PRESETS } from '../workspace/today-grid.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';

const NOW = Date.UTC(2026, 10, 19, 9);
const base = buildSnapshot(NOW, { photo: false, zone: 'UTC' });
const inView = view => ({ ...base, settings: { ...base.settings, view } });
const menu = (patch = {}) => ({ folded: [], collapsed: false, width: 272, query: '', ...patch });
const page = (view, tab, m = {}, extra = {}) => settings(inView(view), { state: { settingsTab: tab }, auth: {}, now: NOW, menu: menu(m), ...extra });
const nav = html => html.match(/<nav class="ws-settings-nav"[^]*?<\/nav>/)[0];
const drawnIds = html => [...nav(html).matchAll(/data-action="settings-tab" data-tab="([\w-]+)"/g)].map(m => m[1]);
const section = (html, name) => nav(html).match(new RegExp(`<div class="ws-nav-section[^"]*"><button[^>]*data-group="${name}"[^]*?</div></div>`))?.[0] || '';
const idsIn = html => [...html.matchAll(/data-tab="([\w-]+)"/g)].map(m => m[1]);
const header = html => html.match(/<header class="ws-settings-header[^"]*"><div>[^]*?<\/header>/)[0].replace(/<[^>]+>/g, '|').replace(/\|+/g, '|');

const grid = { active: 'Default', items: PRESETS.Default.map(i => ({ ...i })), layouts: {}, titles: {}, options: {}, hidden: [] };
const LAYOUT = { prefs: { locked: false, handles: 'hover', sidebarCollapsed: false, menuCollapsed: false }, docks: { defs: {}, layouts: {} }, today: grid };

const WORKSPACE_DEFAULT = ['general', 'ai', 'microsoft', 'appearance', 'layout', 'notifications', 'voice', 'queues', 'privacy', 'plugins'];
const MEETINGS_DEFAULT = ['meetings-transcripts', 'meetings-templates', 'meetings-rules', 'meetings-glossary', 'meetings-tasks'];
const WORKSPACE_COMPACT = ['general', 'ai', 'microsoft', 'appearance', 'layout', 'notifications', 'meetings-tasks', 'voice', 'queues', 'privacy', 'plugins'];
const MEETINGS_COMPACT = ['meetings-transcripts', 'meetings-templates', 'meetings-rules', 'meetings-glossary'];
const REST = ['cm-overview', 'cm-profiles', 'cm-agents', 'cm-apps', 'cm-health', 'activity', 'updates'];

test('Default: Tasks is the last item of Meetings; Compact keeps it in Workspace; the ids and groups are the same', () => {
  const groups = view => Object.fromEntries(settingsGroups(view).map(g => [g.name, g.items.map(([id]) => id)]));
  assert.deepEqual(groups('default'), { Workspace: WORKSPACE_DEFAULT, Meetings: MEETINGS_DEFAULT, CodeMie: REST.slice(0, 5), Application: REST.slice(5) });
  assert.deepEqual(groups('compact'), { Workspace: WORKSPACE_COMPACT, Meetings: MEETINGS_COMPACT, CodeMie: REST.slice(0, 5), Application: REST.slice(5) });
  assert.deepEqual(settingsGroups('default').map(g => g.name), settingsGroups('compact').map(g => g.name), 'the same group names, so saved folds keep working');
  assert.deepEqual([...settingsTabs('default')].map(t => t[1]).sort(), [...settingsTabs('compact')].map(t => t[1]).sort());
  // Same text and icons for an id in both views; "Your voice" and "AI" keep their names and places.
  const byId = view => Object.fromEntries(settingsTabs(view).map(([, id, text, ico]) => [id, [text, ico]]));
  assert.deepEqual(byId('default'), byId('compact'));
  assert.deepEqual(byId('default').voice, ['Your voice', 'reply']);
  assert.equal(byId('default').ai[0], 'AI');
  // Anything that isn't Compact is Default, as viewOf says.
  assert.equal(settingsTabs(undefined), settingsTabs('default'));
  assert.equal(settingsTabs('wide'), settingsTabs('default'));
});

test('the drawn menu follows the view: wide, shrunk to icons and with a folded group', () => {
  for (const [view, workspace, meetings] of [['default', WORKSPACE_DEFAULT, MEETINGS_DEFAULT], ['compact', WORKSPACE_COMPACT, MEETINGS_COMPACT]]) {
    const wide = page(view, 'general');
    assert.deepEqual(drawnIds(wide), [...workspace, ...meetings, ...REST], `${view}: wide order`);
    assert.deepEqual(idsIn(section(wide, 'Workspace')), workspace, `${view}: Workspace`);
    assert.deepEqual(idsIn(section(wide, 'Meetings')), meetings, `${view}: Meetings`);
    const rail = page(view, 'general', { collapsed: true });
    assert.deepEqual(drawnIds(rail), [...workspace, ...meetings, ...REST], `${view}: shrunk order`);
    assert.doesNotMatch(nav(rail), /ws-nav-group/);
    // A folded group keeps the page you are on and counts what it hides.
    const folded = page(view, 'meetings-tasks', { folded: ['Meetings', 'Workspace'] });
    assert.ok(drawnIds(folded).includes('meetings-tasks'), `${view}: the current page stays`);
    assert.match(section(folded, view === 'default' ? 'Meetings' : 'Workspace'), new RegExp(`<small class="ws-count">${(view === 'default' ? meetings : workspace).length}</small>`));
    assert.match(section(folded, view === 'default' ? 'Workspace' : 'Meetings'), new RegExp(`<small class="ws-count">${(view === 'default' ? workspace : meetings).length}</small>`));
    // Find a setting finds Tasks in its own group.
    const found = page(view, 'general', { query: 'tasks' });
    assert.deepEqual(drawnIds(found), ['meetings-tasks']);
  }
});

test('the status dot sits on the group that holds the tab in each view', () => {
  const codemie = { tabDots: new Set(['meetings-tasks']), panel: () => '', headerActions: () => '' };
  for (const [view, holder, other] of [['default', 'Meetings', 'Workspace'], ['compact', 'Workspace', 'Meetings']]) {
    const html = page(view, 'general', { folded: [holder, other] }, { codemie });
    assert.match(section(html, holder), /ws-dot-alert/, `${view}: ${holder} shows it`);
    assert.doesNotMatch(section(html, other), /ws-dot-alert/, `${view}: ${other} doesn't`);
    assert.match(nav(page(view, 'general', {}, { codemie })), /data-tab="meetings-tasks"[^>]*>[^]*?ws-dot-alert/);
  }
});

test('every tab id opens its page in both views, links and old ids included', () => {
  for (const view of ['default', 'compact']) {
    for (const [, id, text] of settingsTabs(view)) {
      assert.equal(settingsTabFor(id), id, `${view}: ${id} resolves`);
      const html = page(view, settingsTabFor(id), {}, { codemie: { tabDots: new Set(), panel: () => '<p>cm</p>', headerActions: () => '' }, layout: LAYOUT });
      assert.match(html, new RegExp(`data-tab="${id}" aria-current="page"`), `${view}: ${id} is current`);
      if (id !== 'plugins') assert.match(html, new RegExp(`<h2[^>]*>${text.replace(/&/g, '&amp;')}</h2>`), `${view}: ${id} title`);
    }
    for (const [old, id] of Object.entries(LEGACY_TAB_REDIRECTS)) assert.equal(settingsTabFor(old), id);
  }
  assert.equal(settingsTabFor('nope'), 'general');
});

test('Notifications and Tasks go back to the original descriptions in Default; Compact keeps its own', () => {
  assert.match(header(page('default', 'notifications')), /\|Desktop reminders, critical alerts and quiet hours\.\|$/);
  assert.match(header(page('compact', 'notifications')), /\|Desktop reminders, critical alerts, quiet hours and the menu-bar count\.\|$/);
  assert.match(header(page('default', 'meetings-tasks')), /\|Tasks\|How tasks found in notes reach your board\.\|$/);
  assert.match(header(page('compact', 'meetings-tasks')), /\|Tasks\|Where your tasks live, and how tasks found in notes reach your board\.\|$/);
  // The other Meetings pages and the rest don't change with the view.
  for (const tab of ['meetings-transcripts', 'meetings-templates', 'meetings-rules', 'meetings-glossary', 'general', 'ai', 'voice', 'queues']) {
    assert.equal(header(page('default', tab)), header(page('compact', tab)), tab);
  }
});

test('the Layout lock hint is the original in Default and this branch’s in Compact', () => {
  const ctx = LAYOUT;
  const def = layoutPanel(inView('default'), ctx);
  const compact = layoutPanel(inView('compact'), ctx);
  assert.match(def, /Nothing on Today or on a page moves or resizes until you unlock\. The lock button on Today does the same\./);
  assert.doesNotMatch(def, /Lock layouts in Today’s ⋯ menu/);
  assert.match(compact, /Nothing on Today or on a page moves or resizes until you unlock\. Lock layouts in Today’s ⋯ menu does the same\./);
  // Through the whole page too, so Layout really draws.
  assert.match(page('default', 'layout', {}, { layout: ctx }), /The lock button on Today does the same\./);
  assert.match(page('compact', 'layout', {}, { layout: ctx }), /Lock layouts in Today’s ⋯ menu does the same\./);
});
