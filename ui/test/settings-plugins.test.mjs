// Settings → Plugins, the sidebar's Plugins group and plugins on Today (DESIGN 7.1–7.3), from the
// real `plugins_request` answers (ui/test/fixtures/contract/plugins-*.json, written by Rust).
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  sheetList, orderSheet, agreement, consentBody, pluginsPanel, offerDetail, installedDetail, pluginsPage,
  createPluginsController, templatesSection, UNVERIFIED, KNOWLEDGE_LATER, PROXY_NOTE, NO_CODE,
} from '../workspace/settings-plugins.js';
import { readsSentence } from '../workspace/view-automations.js';
import { pluginNav, renderShell } from '../workspace/shell.js';
import { tileDefs, today } from '../workspace/view-today.js';
import { gallery } from '../workspace/today-edit-view.js';
import { pluginWidgetCatalog, pluginWidgetCard, pluginsCard, showPluginsCard, heldText, parseLayoutId } from '../workspace/today-plugins.js';
import { settings } from '../workspace/view-settings.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';

const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const HOSTILE = '<img src=x onerror="alert(1)">';
const escaped = html => !html.includes('<img src=x') && !html.includes('onerror="alert');

const readyUi = (extra = {}) => ({
  status: 'ready', error: '', unreadable: null, reset: null,
  installed: contract('plugins-installed'), markets: contract('plugins-markets'),
  catalogs: { acme: contract('plugins-catalog') }, offer: null, inspect: {}, busy: {}, ...extra,
});

test('detail_shows_sheet_markers_and_unverified_notice', () => {
  const inspect = contract('plugins-inspect');
  const lines = [
    ...inspect.sheet,
    { key: 'knowledge', text: 'Read and change your notes', support: { status: 'blocking', limit: "Needs Connect's Knowledge engine (coming later)" } },
    { key: 'sessions', text: 'Help Claude in your sessions', support: { status: 'unsupported' } },
  ];
  assert.deepEqual(orderSheet(lines).map(l => l.support.status), ['blocking', 'unsupported', 'partial', 'partial', 'supported', 'supported']);
  const ui = readyUi({ offer: { market: 'acme', id: 'standup' }, inspect: { 'acme/standup': inspect } });
  const html = offerDetail(ui);
  assert.match(html, /id="plugin-sheet"/);
  assert.ok(html.includes(UNVERIFIED.replace('·', '·')), 'the unverified notice');
  for (const marker of ['Partial', 'Supported']) assert.match(html, new RegExp(`>${marker}<`));
  assert.match(html, /In a folder you gave it, Claude works as in Echo; anywhere else it only answers, with no tools/, 'a partial line says its limit');
  assert.match(html, /data-action="plugin-install" data-plugin-id="standup" data-market="acme"/);
  assert.match(html, /9f3c2a1/, 'the commit it would install from');
  const all = sheetList(lines);
  for (const marker of ['Blocking', 'Unsupported', 'Partial', 'Supported']) assert.match(all, new RegExp(`>${marker}<`));
  assert.ok(all.indexOf('Blocking') < all.indexOf('Unsupported') && all.indexOf('Unsupported') < all.indexOf('Partial'));

  // Hostile words from a manifest or a marketplace stay text.
  const hostile = { ...inspect, name: HOSTILE, summary: HOSTILE, source: HOSTILE, sheet: [{ key: 'x"><b', text: HOSTILE, support: { status: 'partial', limit: HOSTILE } }] };
  const bad = offerDetail({ ...ui, inspect: { 'acme/standup': hostile } });
  assert.ok(escaped(bad), bad);
  assert.ok(bad.includes('&lt;img src=x onerror=&quot;alert(1)&quot;&gt;'));
});

test('knowledge_shows_coming_later_and_no_install', () => {
  const ui = readyUi();
  const list = pluginsPanel(ui);
  const card = list.slice(list.indexOf('data-plugin-id="vault-notes"'));
  assert.ok(card.includes(KNOWLEDGE_LATER), 'Knowledge says it comes later');
  assert.match(card.slice(0, 1200), /Coming later/);
  assert.match(list, /It needs plugin engine &gt;=1\.1\.0, and Connect provides engine 1\.0\./, 'a newer engine says why');
  const vault = contract('plugins-catalog').plugins.find(p => p.id === 'vault-notes');
  const detail = offerDetail({ ...ui, offer: { market: 'acme', id: 'vault-notes' }, inspect: { 'acme/vault-notes': { ...vault, market: 'acme', sheet: [], sheetHash: 'h' } } });
  assert.ok(detail.includes(KNOWLEDGE_LATER));
  assert.doesNotMatch(detail, /data-action="plugin-install"/, 'no Install for Knowledge');
});

test('install_dialog_requires_ticking_every_line', async () => {
  const inspect = contract('plugins-inspect');
  const keys = inspect.sheet.map(l => l.key);
  assert.equal(agreement(inspect.sheet, keys.slice(1)), null);
  assert.equal(agreement(inspect.sheet, [...keys.slice(1), 'other']), null);
  assert.deepEqual(agreement(inspect.sheet, [...keys].reverse()), keys);
  const body = consentBody(inspect.sheet);
  assert.equal((body.match(/name="agree"/g) || []).length, inspect.sheet.length, 'a box per line');
  assert.match(body, /id="plugin-consent"/);

  // Through the controller: Install opens the dialog, a partial agreement is refused, and the
  // whole agreement goes out with the sheet's hash.
  const sent = [];
  let modal;
  const answers = {
    installed: () => contract('plugins-installed'), markets: () => contract('plugins-markets'),
    catalog: () => contract('plugins-catalog'), inspect: () => inspect,
    install: d => { sent.push(d); return { status: 'installed', plugin: contract('plugins-installed')[0] }; },
  };
  const c = createPluginsController({
    request: async (op, data) => answers[op](data),
    render: () => {}, toast: () => {},
    openModal: opts => {
      modal = opts;
      return { querySelector: () => ({ disabled: false }), querySelectorAll: () => [], addEventListener() {} };
    },
  });
  await c.load();
  const el = { dataset: { pluginId: 'standup', market: 'acme' } };
  await c.handle('plugin-offer', el);
  await c.handle('plugin-install', el);
  assert.equal(modal.submit, 'Install');
  const form = ticked => ({ getAll: () => ticked });
  await assert.rejects(modal.onSubmit(form(keys.slice(0, 2))), /Tick every line/);
  assert.equal(sent.length, 0);
  await modal.onSubmit(form(keys));
  assert.deepEqual(sent, [{ market: 'acme', id: 'standup', agreed: keys, sheetHash: inspect.sheetHash }]);
});

test('update and turning on ask again when the sheet changed', async () => {
  const needs = contract('plugins-update-needs-consent');
  const enable = contract('plugins-enable-needs-consent');
  const calls = [];
  let modal;
  const c = createPluginsController({
    request: async (op, data) => {
      calls.push([op, data]);
      if (op === 'update') return data.agreed ? { status: 'installed', plugin: { version: '1.1.0' } } : needs;
      if (op === 'set_enabled') return data.agreed ? { id: data.id, enabled: true } : enable;
      if (op === 'installed') return contract('plugins-installed');
      if (op === 'catalog') return contract('plugins-catalog');
      return [];
    },
    render: () => {}, toast: () => {},
    openModal: opts => { modal = opts; return { querySelector: () => ({}), querySelectorAll: () => [], addEventListener() {} }; },
  });
  await c.handle('plugin-update', { dataset: { pluginId: 'standup' } });
  assert.match(modal.body, /New/, 'the new line is marked');
  await modal.onSubmit({ getAll: () => needs.sheet.map(l => l.key) });
  assert.deepEqual(calls.find(([op, d]) => op === 'update' && d.agreed)[1], { id: 'standup', agreed: needs.sheet.map(l => l.key), sheetHash: needs.sheetHash });

  await c.handle('plugin-enable', { dataset: { pluginId: 'standup' }, checked: true });
  assert.equal(modal.submit, 'Turn on');
  await modal.onSubmit({ getAll: () => enable.sheet.map(l => l.key) });
  assert.deepEqual(calls.find(([op, d]) => op === 'set_enabled' && d.agreed)[1], { id: 'standup', enabled: true, agreed: enable.sheet.map(l => l.key), sheetHash: enable.sheetHash });
});

test('an unreadable list offers Reset, explains it, and lists what was taken back and left', async () => {
  const unreadable = contract('plugins-registry-unreadable');
  let broken = true;
  const c = createPluginsController({
    request: async op => {
      if (broken && op !== 'registry_reset') throw unreadable;
      if (op === 'registry_reset') { broken = false; return { ...contract('plugins-registry-reset'), leftovers: ['installed/standup/0.9.0'] }; }
      if (op === 'installed') return contract('plugins-installed-adopted');
      if (op === 'markets') return contract('plugins-markets').slice(0, 1);
      return { plugins: [] };
    },
    render: () => {}, toast: () => {}, openModal: () => ({}),
  });
  await c.load();
  const before = pluginsPanel(c.ui);
  assert.match(before, /Your list of plugins can’t be read/);
  assert.ok(before.includes('Connect couldn’t read its list of plugins'));
  assert.match(before, /data-action="plugins-reset"/);
  assert.match(before, /taken back turned off/);
  await c.handle('plugins-reset', { dataset: {} });
  const after = pluginsPanel(c.ui);
  assert.match(after, /registry\.json\.bad-20261117T093000\.000Z/);
  assert.match(after, /<code>standup<\/code>/);
  assert.match(after, /installed\/standup\/0\.9\.0/);
  assert.match(after, /Taken back/, 'the adopted plugin is marked');
});

test('a plugin’s page has Sign in, its addresses, its card slot and Remove with its data', () => {
  const p = {
    ...contract('plugins-installed')[0], id: 'hello', name: `Hello ${HOSTILE}`, enabled: true,
    signin: [{ host: 'github.com', signedIn: false, from: null }, { host: 'gitlab.com', signedIn: false, from: null }],
    addresses: [{ key: 'servers', label: `Servers ${HOSTILE}`, help: null, value: '10.0.0.5' }],
  };
  const ui = readyUi({ installed: [p] });
  const html = installedDetail(ui, 'hello', { card: true, sections: [{ id: 'main', label: 'Hello' }], palette: [{ label: 'Hello: open', keywords: '' }], error: '' });
  assert.ok(escaped(html), html);
  assert.match(html, /data-action="plugin-signin" data-plugin-id="hello" data-host="github.com"/);
  assert.match(html, /Connect signs in to GitHub only/);
  assert.match(html, /data-form="plugin-addresses" data-plugin-id="hello" data-key="servers"/);
  assert.match(html, /value="10\.0\.0\.5"/);
  assert.match(html, /data-plugin-slot="hello"/, 'its own card is drawn in its frame over this slot');
  assert.match(html, /data-action="plugin-section" data-plugin-id="hello" data-section="main"/);
  assert.match(html, /data-action="plugin-palette"/);
  assert.match(html, /data-action="plugin-remove"/);
  assert.ok(html.includes(UNVERIFIED));
  const signedIn = installedDetail(readyUi({ installed: [{ ...p, signin: [{ host: 'github.com', signedIn: true, from: 'gh' }] }] }), 'hello', null);
  assert.match(signedIn, /data-action="plugin-signout"/);
  assert.doesNotMatch(signedIn, /data-plugin-slot/, 'no card slot until its frame has a card');

  const list = pluginsPanel(readyUi());
  assert.ok(list.includes(PROXY_NOTE.replace(/’/g, '’')), 'the proxy note for git marketplaces');
  assert.match(list, /data-action="market-add"/);
  assert.match(list, /data-action="market-remove" .*data-market="acme"/);
  assert.doesNotMatch(list, /data-action="market-remove"[^>]*data-market="onetest"/, 'the built-in marketplace stays');
  assert.match(list, /<strong>codemie <span[^>]*>Built-in/, 'the CodeMie marketplace is built in');
  assert.doesNotMatch(list, /data-action="market-remove"[^>]*data-market="codemie"/, 'the CodeMie marketplace stays');
  assert.ok(list.indexOf('data-market="codemie"') < list.indexOf('data-market="onetest"'), 'the CodeMie marketplace is listed first');
  assert.match(list, /Update 1\.1\.0/);
  const hostile = pluginsPanel(readyUi({ installed: [{ ...p, summary: HOSTILE }], markets: [{ ...contract('plugins-markets').find(m => m.name === 'acme'), name: HOSTILE, source: HOSTILE }], catalogs: {} }));
  assert.ok(escaped(hostile), hostile);
});

test('a task provider’s summary gains "Provides tasks · Settings › Tasks", a real link on its own page', () => {
  const p = { ...contract('plugins-installed')[0], id: 'hello', name: 'Hello', enabled: true };
  const ui = readyUi({ installed: [p] });
  const providesTasks = id => id === 'hello';
  const list = pluginsPanel(ui, { providesTasks });
  assert.match(list, /Provides tasks · Settings › Tasks/);
  const without = pluginsPanel(ui, { providesTasks: () => false });
  assert.doesNotMatch(without, /Provides tasks/);

  const detail = installedDetail(ui, 'hello', null, true);
  assert.match(detail, /Provides tasks · <button[^>]*data-action="settings-tab"[^>]*data-tab="meetings-tasks"[^>]*>(?:(?!<\/button>).)*Settings › Tasks/s);
  assert.doesNotMatch(installedDetail(ui, 'hello', null, false), /Provides tasks/);

  const page = pluginsPage(ui, { id: 'hello' }, { providesTasks });
  assert.match(page.content, /Provides tasks/);
});

/** Knowledge 1.2.1 as Connect lists it: its sites (an address list), where its twin skill goes
 *  (text), and an on/off setting of the test's own. */
const knowledge = (extra = {}) => ({
  ...contract('plugins-installed')[0], id: 'obsidian', name: 'Knowledge', enabled: true, signin: [],
  addresses: [{ key: 'web_sites', label: 'Sites Knowledge reads pages from', help: 'Any other page, Echo asks you for its address in its own box', value: 'https://wiki.example' }],
  settings: [
    { key: 'skills', label: `Where the twin preset puts its twin skill ${HOSTILE}`, type: 'string', help: 'vault or global', value: 'vault' },
    { key: 'loud', label: 'Loud', type: 'bool', help: null, value: true },
    { key: 'token', label: 'Secret token', type: 'secret', help: null, set: true },
  ],
  ...extra,
});
const claiming = (settings, at = 'bottom') => [{ plugin: 'obsidian', pluginName: 'Knowledge', id: 'main', label: 'Knowledge', badge: '', settings, at }];
const both = [{ key: 'skills', draw: true }, { key: 'web_sites', draw: true }];

test('a section that shows its settings has Connect’s fields below or above its frame', () => {
  const ui = readyUi({ installed: [knowledge()] });
  const path = { id: 'obsidian', section: 'main' };
  const below = pluginsPage(ui, path, { sections: claiming([...both, { key: 'loud', draw: true }, { key: 'token', draw: true }]) });
  assert.equal(below.fill, undefined, 'the frame takes its own height, the fields follow it');
  const html = below.content;
  assert.ok(escaped(html), html);
  assert.match(html, /data-form="plugin-setting" data-plugin-id="obsidian" data-key="skills"/);
  assert.match(html, /name="value" value="vault"/);
  assert.match(html, /data-form="plugin-addresses" data-plugin-id="obsidian" data-key="web_sites"/);
  assert.match(html, /Connect asks you for its address/, 'its words say Connect');
  assert.match(html, /role="switch" checked data-action="plugin-setting-toggle" data-plugin-id="obsidian" data-key="loud"/);
  assert.match(html, /“token” isn’t one of its settings Connect shows/);
  assert.ok(html.indexOf('data-plugin-slot="obsidian"') < html.indexOf('data-key="skills"'), 'below what it draws');
  const above = pluginsPage(ui, path, { sections: claiming(both, 'top') }).content;
  assert.ok(above.indexOf('data-plugin-slot="obsidian"') > above.indexOf('data-key="skills"'), 'above what it draws');

  // One it takes in its own flow has no field, but an address list is Connect's to take.
  const own = pluginsPage(ui, path, { sections: claiming([{ key: 'skills', draw: false }, { key: 'web_sites', draw: false }]) }).content;
  assert.doesNotMatch(own, /data-key="skills"/);
  assert.match(own, /data-key="web_sites"/);
  assert.match(own, /“web_sites” is an address: only Connect takes it, so its field is drawn here/);

  // A section that names none fills the panel, as before.
  const plain = pluginsPage(ui, path, { sections: [{ plugin: 'obsidian', pluginName: 'Knowledge', id: 'main', label: 'Knowledge', badge: '' }] });
  assert.equal(plain.fill, true);
  assert.doesNotMatch(plain.content, /data-form/);
});

test('its page in Settings → Plugins says which section sets a setting, and draws the rest', () => {
  const ui = readyUi({ installed: [knowledge()] });
  const html = installedDetail(ui, 'obsidian', { card: false, sections: claiming(both), palette: [], error: '' });
  assert.ok(escaped(html), html);
  assert.doesNotMatch(html, /data-key="skills"/);
  assert.doesNotMatch(html, /data-form="plugin-addresses"/);
  assert.match(html, /Set in Knowledge/);
  assert.match(html, /Sites Knowledge reads pages from/);
  assert.match(html, /data-action="plugin-section" data-plugin-id="obsidian" data-section="main"/);
  assert.match(html, /data-key="loud"/, 'a setting no section shows is drawn here');
  assert.doesNotMatch(html, /data-key="token"|Secret token/, 'a secret is never a plain field');
  // Off, or before its page has loaded, every setting is drawn here.
  for (const [p, status] of [[knowledge({ enabled: false }), { sections: claiming(both) }], [knowledge(), null]]) {
    const all = installedDetail(readyUi({ installed: [p] }), 'obsidian', status);
    assert.match(all, /data-form="plugin-setting" data-plugin-id="obsidian" data-key="skills"/);
    assert.match(all, /data-form="plugin-addresses" data-plugin-id="obsidian" data-key="web_sites"/);
    assert.doesNotMatch(all, /Set in Knowledge/);
  }
});

test('Connect’s fields save a setting and tell its frame which one', async () => {
  const sent = [];
  const told = [];
  const toasts = [];
  const c = createPluginsController({
    request: async (op, data) => { sent.push([op, data]); return op === 'installed' ? [knowledge()] : knowledge(); },
    render: () => {}, toast: m => toasts.push(m), openModal: () => ({}),
    settingSaved: (id, key) => told.push([id, key]),
  });
  const form = (name, key) => ({ dataset: { form: name, pluginId: 'obsidian', key } });
  const typed = value => ({ get: () => value });
  await c.submit(form('plugin-setting', 'skills'), typed('global'));
  await c.submit(form('plugin-addresses', 'web_sites'), typed(' https://wiki.example '));
  await c.handle('plugin-setting-toggle', { dataset: { pluginId: 'obsidian', key: 'loud' }, checked: false });
  assert.deepEqual(sent.filter(([op]) => op !== 'installed'), [
    ['set_setting', { id: 'obsidian', key: 'skills', value: 'global' }],
    ['set_addresses', { id: 'obsidian', key: 'web_sites', value: ' https://wiki.example ' }],
    ['set_setting', { id: 'obsidian', key: 'loud', value: false }],
  ]);
  assert.deepEqual(told, [['obsidian', 'skills'], ['obsidian', 'web_sites'], ['obsidian', 'loud']]);
  assert.deepEqual(toasts, ['Setting saved.', 'Addresses saved.', 'Setting saved.']);

  // A refused switch goes back.
  const refusing = createPluginsController({
    request: async op => { if (op === 'set_setting') throw new Error('“Loud” is on or off.'); return []; },
    render: () => {}, toast: () => {}, openModal: () => ({}),
  });
  const el = { dataset: { pluginId: 'obsidian', key: 'loud' }, checked: false };
  await assert.rejects(refusing.handle('plugin-setting-toggle', el), /on or off/);
  assert.equal(el.checked, true);
});

test('Remove asks first and sends whether to delete its data', async () => {
  const sent = [];
  let modal;
  const c = createPluginsController({
    request: async (op, data) => { if (op === 'remove') sent.push(data); return op === 'installed' ? [] : { plugins: [] }; },
    render: () => {}, toast: () => {},
    openModal: opts => { modal = opts; return {}; },
  });
  c.ui.installed = contract('plugins-installed');
  await c.handle('plugin-remove', { dataset: { pluginId: 'standup' } });
  assert.match(modal.body, /Also delete its data/);
  await modal.onSubmit({ has: k => k === 'deleteData' });
  assert.deepEqual(sent, [{ id: 'standup', deleteData: true }]);
});

test('disabled_plugin_activity_leaves_sidebar_and_frame_unloads', () => {
  const s = buildSnapshot(Date.now(), { zone: 'Europe/Kyiv' });
  const on = renderShell({ snapshot: s, route: 'plugin', resolvedDark: true, plugins: { activities: [{ plugin: 'hello', id: 'home', label: `Hello ${HOSTILE}` }], current: { plugin: 'hello', id: 'home' } } });
  assert.match(on, /data-group="plugins"[^>]*>[^]*?<span class="ws-nav-head-label">Plugins<\/span>/);
  assert.match(on, /data-action="plugin-page" data-plugin-id="hello" data-activity="home"[^>]*aria-current="page"/);
  assert.ok(escaped(on));
  const off = renderShell({ snapshot: s, route: 'today', resolvedDark: true, plugins: { activities: [] } });
  assert.doesNotMatch(off, /data-action="plugin-page"/);
  assert.doesNotMatch(off, /ws-plugin-nav/);
  assert.equal(pluginNav([]), '');
  // (The frame's unload on disable is covered in plugin-bridge.test.mjs.)
});

test('Settings lists Plugins with each plugin’s sections, and a section fills the panel', () => {
  const s = buildSnapshot(Date.now(), { zone: 'Europe/Kyiv' });
  const ctx = path => ({
    state: { settingsTab: 'plugins', storage: {}, ai: { status: 'idle', profiles: [], settings: {} } }, auth: {},
    plugins: { ui: readyUi(), path, status: () => null, sections: [{ plugin: 'hello', pluginName: 'Hello', id: 'main', label: 'Hello', badge: '!' }] },
  });
  const list = settings(s, ctx(null));
  assert.match(list, /data-action="settings-tab" data-tab="plugins" aria-current="page"/);
  assert.match(list, /data-action="plugin-section" data-plugin-id="hello" data-section="main"/);
  assert.match(list, /<small class="ws-count">!<\/small>/);
  const section = settings(s, ctx({ id: 'hello', section: 'main' }));
  assert.match(section, /class="ws-settings-panels ws-settings-panels-fill" data-plugin-clip><div class="ws-plugin-slot-fill" data-plugin-slot="hello">/);
  assert.match(section, /From Hello, drawn by the plugin/);
  assert.equal(pluginsPage(readyUi(), { id: 'hello', section: 'gone' }, { sections: [] }).content.includes('isn’t available'), true);
});

test('today_customize_lists_plugin_widgets', () => {
  const installed = [
    { id: 'github', name: 'GitHub', enabled: true, problem: null, widgets: [{ id: 'ci', label: 'GitHub CI', about: '', kind: 'status', sizes: ['S', 'M'] }, { id: 'repos', label: `Repos ${HOSTILE}`, about: 'Your repos', kind: 'list', sizes: ['L'] }] },
    { id: 'offline', name: 'Off', enabled: false, problem: null, widgets: [{ id: 'x', label: 'X', kind: 'stat', sizes: [] }] },
  ];
  const catalog = pluginWidgetCatalog(installed);
  assert.deepEqual(catalog.map(w => [w.id, w.width]), [['plugin:github:ci', 4], ['plugin:github:repos', 12]]);
  // The gallery offers what isn't on Today, plugin widgets marked, and lists what is.
  const html = gallery(tileDefs(catalog), new Set(['brief', 'plugin:github:repos']));
  const offered = html.slice(html.indexOf('Add to Today'), html.indexOf('On Today'));
  assert.match(offered, /data-gid="plugin:github:ci" data-w="4" data-h="4"[^]*?GitHub CI <span class="ws-badge ws-badge-purple">Plugin<\/span>/);
  assert.match(offered, /data-gid="plugins"/, 'the From plugins card is offered');
  assert.doesNotMatch(offered, /data-gid="brief"/);
  assert.match(html, /On Today · 2<\/div>[^]*?data-gid="brief"[^]*?data-gid="plugin:github:repos"/);
  assert.ok(escaped(html), 'a plugin widget title is text');
  assert.deepEqual(parseLayoutId('plugin:github:ci'), { plugin: 'github', widget: 'ci' });
  assert.equal(parseLayoutId('plugin:../x:y'), null);
});

test('Today draws plugin widgets from their data, escaped, and the From plugins card with held messages', () => {
  const now = Date.now();
  const s = buildSnapshot(now, { zone: 'Europe/Kyiv' });
  const at = Math.floor(now / 1000) - 120;
  s.records.push(
    { id: 'github:ci', kind: 'plugin_widget', revision: 'r1', updatedAt: at, data: { type: 'widget', plugin: 'github', pluginName: 'GitHub', widget: 'ci', kind: 'status', label: 'GitHub CI', at, data: { state: 'bad', title: HOSTILE, text: 'main is red', actions: [{ label: 'Re-run', command: 'rerun', args: { repo: 'a/b' } }] } } },
    { id: 'github:repos', kind: 'plugin_widget', revision: 'r2', updatedAt: at, data: { type: 'widget', plugin: 'github', pluginName: 'GitHub', widget: 'repos', kind: 'table', label: 'Repos', at, stale: true, error: 'it didn’t answer within 5 s', data: { columns: [{ key: 'name', label: 'Repo' }, { key: 'prs', label: 'PRs', kind: 'number' }], rows: [{ id: '1', cells: { name: HOSTILE, prs: 3 } }] } } },
    { id: 'scheduler:held:1', kind: 'plugin_item', revision: 'r3', updatedAt: at, data: { type: 'held_message', plugin: 'scheduler', pluginName: 'Scheduler', at, channel: 'mail', to: { self: true, address: 'taylor@example.com' }, subject: 'Monday plan', markdown: `Plan ${HOSTILE}`, state: 'held', sent: false } },
    { id: 'scheduler:card:aa', kind: 'plugin_item', revision: 'r4', updatedAt: at, data: { type: 'delivery', plugin: 'scheduler', pluginName: 'Scheduler', at, to: 'mail', title: 'Monday plan', markdown: 'Plan', held: 'scheduler:held:1' } },
    { id: 'github:inbox:review:1', kind: 'plugin_item', revision: 'r5', updatedAt: at, data: { type: 'inbox', plugin: 'github', pluginName: 'GitHub', at, key: 'review:1', title: `Review ${HOSTILE}`, why: 'You were asked', urgent: true, go: 'github:repos', actions: [{ label: 'Approve', command: 'approve', args: { pr: 1 }, primary: true }] } },
  );
  const ci = pluginWidgetCard(s, 'plugin:github:ci', {});
  assert.ok(escaped(ci), ci);
  assert.match(ci, /ws-pw-bad/);
  assert.match(ci, /data-action="plugin-command" data-plugin-id="github" data-command="rerun"/);
  const repos = pluginWidgetCard(s, 'plugin:github:repos', {});
  assert.ok(escaped(repos));
  assert.match(repos, /Not updated/);
  assert.match(repos, /didn’t answer within 5 s/);
  assert.match(pluginWidgetCard(s, 'plugin:github:missing', { catalog: [] }), /Its plugin is off/);
  // Every kind draws its text escaped.
  const kinds = {
    stat: { value: HOSTILE, unit: HOSTILE, label: HOSTILE, note: HOSTILE },
    stats: { items: [{ label: HOSTILE, value: HOSTILE }] },
    list: { items: [{ title: HOSTILE, sub: HOSTILE }] },
    card: { title: HOSTILE, text: HOSTILE },
    chart: { type: 'bar', points: [{ label: HOSTILE, value: 2 }], note: HOSTILE },
  };
  for (const [kind, data] of Object.entries(kinds)) {
    s.records.push({ id: `github:${kind}`, kind: 'plugin_widget', revision: kind, updatedAt: at, data: { type: 'widget', plugin: 'github', pluginName: HOSTILE, widget: kind, kind, label: HOSTILE, at, data } });
    const html = pluginWidgetCard(s, `plugin:github:${kind}`, {});
    assert.ok(escaped(html), `${kind}: ${html}`);
    assert.ok(html.includes('&lt;img'), kind);
  }
  s.records.push({ id: 'hello:board', kind: 'plugin_widget', revision: 'b', updatedAt: at, data: { type: 'widget', plugin: 'hello', pluginName: 'Hello', widget: 'board', kind: 'page', label: 'Board', at, data: {} } });
  assert.ok(escaped(pluginWidgetCard(s, 'plugin:hello:board', { drawn: { 'plugin:hello:board': HOSTILE } })), 'a page widget’s drawn text stays text');

  const card = pluginsCard(s, { routeOf: (plugin, go) => (go === 'github:repos' ? '#/p/github/repos' : null) });
  assert.ok(escaped(card), card);
  assert.match(card, /Not sent — Connect never sends for plugins/);
  assert.match(card, /data-action="plugin-copy"[^>]*data-id="scheduler:held:1"/);
  assert.match(card, /data-action="plugin-command" data-plugin-id="github" data-command="approve"/);
  assert.match(card, /data-go="#\/p\/github\/repos"/);
  assert.equal(heldText(s, 'scheduler:held:1'), `Monday plan\n\nPlan ${HOSTILE}`);
  const w = s.workspaces.find(x => x.id === s.settings.activeWorkspace);
  assert.equal(showPluginsCard({ ...w, layout: [], widgetWidths: {}, today: {} }, s), true, 'shown until a saved layout says otherwise');
  assert.equal(showPluginsCard({ ...w, layout: [], widgetWidths: { plugins: 12 }, today: {} }, s), false);
  // With a saved grid: shown unless the grid places it (it is drawn there) or it was removed.
  const grid = items => ({ active: 'Mine', items, layouts: {}, titles: {}, options: {}, hidden: [] });
  assert.equal(showPluginsCard({ ...w, layout: [], widgetWidths: { plugins: 12 }, today: grid([]) }, s), true, 'the old widths no longer count');
  assert.equal(showPluginsCard({ ...w, layout: ['plugins'], today: grid([{ id: 'plugins', x: 0, y: 0, w: 12, h: 3 }]) }, s), false);
  assert.equal(showPluginsCard({ ...w, layout: [], today: { ...grid([]), hidden: ['plugins'] } }, s), false);

  // On Today: a plugin widget on the grid, and the From plugins card on its own at the bottom.
  w.layout = ['brief', 'plugin:github:ci'];
  w.widgetWidths = {};
  w.today = grid([{ id: 'brief', x: 0, y: 0, w: 8, h: 4 }, { id: 'plugin:github:ci', x: 8, y: 0, w: 4, h: 4 }]);
  const page = today(s, { auth: {}, hidden: new Set(), banners: '', state: {}, plugins: { catalog: [], drawn: {}, routeOf: () => null } });
  assert.match(page, /data-widget="plugin:github:ci" data-tile="plugin:github:ci"/);
  assert.match(page, /class="ws-card ws-tile ws-plugins-card" data-tile="plugins" style="--x:0;--y:4;--w:12;--h:3;--order:2"/);
  assert.ok(escaped(page));
});

test('a plugin whose host half did not load says why, and can still be turned off', () => {
  const why = `CodeMie Connect doesn't have ctx.sessions (only Echo has it), so this plugin needs a change to run here: ${HOSTILE}`;
  const p = { ...contract('plugins-installed')[0], id: 'telegram', name: 'Telegram', update: null, loadError: why };
  const ui = readyUi({ installed: [p] });
  const list = pluginsPanel(ui);
  assert.ok(escaped(list), list);
  assert.match(list, /Didn’t load/);
  assert.ok(list.includes('doesn&#39;t have ctx.sessions') || list.includes("doesn't have ctx.sessions"), list);
  assert.doesNotMatch(list, /data-action="plugin-enable"[^>]*disabled/, 'it can still be turned off');
  const detail = installedDetail(ui, 'telegram', null);
  assert.ok(escaped(detail), detail);
  assert.match(detail, /Its host half didn’t load/);
  assert.match(detail, /needs a change to run here/);
  // Turned off, it isn't a problem any more.
  const off = pluginsPanel(readyUi({ installed: [{ ...p, enabled: false }] }));
  assert.doesNotMatch(off, /Didn’t load/);
  // A page that failed after it started says so in those words.
  const failed = installedDetail(readyUi({ installed: [{ ...p, loadError: null }] }), 'telegram', { error: 'Page “main”: boom', errors: ['Page “main”: boom'] });
  assert.match(failed, /Its page failed: Page “main”: boom/);
});

// ---------------------------------------------------------------- templates (plugin-templates § 4)

const NO_TEMPLATES = { automations: [], notes: [], problems: [] };
/** The `<details>` of the template row named `name`. */
const rowOf = (html, name) => {
  const at = html.indexOf(`<strong>${name}</strong>`);
  assert.ok(at >= 0, `row ${name}`);
  return html.slice(at, html.indexOf('</li>', html.indexOf('</details>', at)));
};

test('readsSentence says what an automation reads in the editor’s words', () => {
  assert.equal(readsSentence({ needsReply: true, commitmentsNotes: true }), 'Reads: Needs your reply, My commitments and notes.');
  assert.equal(readsSentence({ triggerConversation: true, mailFromSenderDays: 7, calendarToday: true }, { kind: 'event', event: 'mail_from' }),
    'Reads: The message that started it, The sender’s mail from the last 7 days, Today’s calendar.');
  assert.equal(readsSentence({ triggerConversation: true, recentMessages: true }, { kind: 'event', event: 'meeting_ended' }), 'Reads: The meeting that ended, Messages since the last run.');
  assert.equal(readsSentence({}, { kind: 'event', event: 'meeting_ready' }), 'Reads the meeting transcript.');
  assert.equal(readsSentence({ calendarToday: false }), 'Reads nothing.');
});

test('a marketplace page lists its templates above What it asks for, each with Read as text', () => {
  const inspect = contract('plugins-inspect');
  const html = offerDetail(readyUi({ offer: { market: 'acme', id: 'standup' }, inspect: { 'acme/standup': inspect } }));
  assert.ok(escaped(html), html);
  const at = html.indexOf('>Templates</h4>');
  assert.ok(at > 0 && at < html.indexOf('What it asks for'), 'Templates comes first');
  const prep = rowOf(html, 'Stand-up prep');
  for (const want of ['>Automation<', 'What to say at the stand-up, before it starts', 'Weekdays at 09:15', 'Reads: Needs your reply, My commitments and notes.', 'Delivers to Today.']) {
    assert.ok(prep.includes(want), `${want} in ${prep}`);
  }
  assert.match(prep, /<details class="ws-plugin-tpl-read"><summary>Read<\/summary>/);
  assert.ok(prep.includes('<pre class="ws-plugin-tpl-prompt">List what I finished yesterday, what I do today and what blocks me.</pre>'), prep);
  assert.match(prep, /Catch up on a missed run/);
  const notes = rowOf(html, 'Stand-up notes');
  for (const want of ['>Note template<', 'Who said what, and what blocks them', 'Reads the meeting transcript and makes a document.', '<summary>Read</summary>', 'From {{transcript}}, write each person&#39;s update and their blockers.', 'Updates', 'Blockers', 'Finds tasks.']) {
    assert.ok(notes.includes(want), `${want} in ${notes}`);
  }
  // The file it can't use, with why; installing still works.
  assert.match(html, /<code>templates\/retro\.json<\/code>/);
  assert.ok(html.includes('Its type isn&#39;t one Connect knows (automation or note).'), html);
  assert.match(html, /data-action="plugin-install" data-plugin-id="standup"/);
  // No links before it is installed.
  assert.doesNotMatch(html, /data-action="automations-tab"|data-tab="meetings-templates"/);
});

test('a plugin with no code and nothing to ask for says so, in place of the empty sheet', () => {
  const inspect = contract('plugins-inspect');
  const page = d => offerDetail(readyUi({ offer: { market: 'acme', id: 'standup' }, inspect: { 'acme/standup': { ...inspect, ...d } } }));
  const plain = page({ hasCode: false, sheet: [] });
  assert.ok(plain.includes(NO_CODE) && NO_CODE === 'This plugin has no code and asks for no permissions.');
  assert.doesNotMatch(plain, /It asks for no permissions/);
  assert.match(page({ hasCode: true, sheet: [] }), /It asks for no permissions\./);
  assert.ok(!page({ hasCode: false }).includes(NO_CODE), 'a sheet with lines is shown');
  assert.ok(!page({ hasCode: undefined, sheet: [] }).includes(NO_CODE), 'an older answer is never said to have no code');
  // On its installed page, in place of "no permissions agreed yet".
  const p = { ...contract('plugins-installed')[0], hasCode: false, agreed: [], templates: NO_TEMPLATES };
  const detail = installedDetail(readyUi({ installed: [p] }), 'standup', null);
  assert.ok(detail.includes(NO_CODE));
  assert.doesNotMatch(detail, /It has no permissions agreed yet/);
});

test('the install window says how many templates it adds, apart from the sheet', async () => {
  const inspect = contract('plugins-inspect');
  const two = consentBody(inspect.sheet, { templates: 2 });
  assert.match(two, /<\/ol><p class="ws-modal-text ws-consent-templates">Adds 2 templates\.<\/p>/);
  assert.match(consentBody([], { templates: 1 }), /Adds 1 template\./);
  assert.doesNotMatch(consentBody(inspect.sheet), /Adds/);
  assert.ok(consentBody([], { templates: 1, noCode: true }).includes(NO_CODE));

  // A plugin with templates and no permissions: the empty sheet can be agreed to as it is.
  const plain = { ...inspect, id: 'kit', name: 'Kit', hasCode: false, sheet: [], sheetHash: 'e0', templates: { ...inspect.templates, problems: [] } };
  const sent = [];
  let modal;
  const answers = {
    installed: () => [], markets: () => contract('plugins-markets'), catalog: () => contract('plugins-catalog'), inspect: () => plain,
    install: d => { sent.push(d); return { status: 'installed', plugin: {} }; },
  };
  const c = createPluginsController({
    request: async (op, data) => answers[op](data), render: () => {}, toast: () => {},
    openModal: opts => { modal = opts; return { querySelector: () => ({ disabled: false }), querySelectorAll: () => [], addEventListener() {} }; },
  });
  await c.load();
  const el = { dataset: { pluginId: 'kit', market: 'acme' } };
  await c.handle('plugin-offer', el);
  await c.handle('plugin-install', el);
  assert.match(modal.body, /Adds 2 templates\./);
  assert.ok(modal.body.includes(NO_CODE));
  await modal.onSubmit({ getAll: () => [] });
  assert.deepEqual(sent, [{ market: 'acme', id: 'kit', agreed: [], sheetHash: 'e0' }]);
});

test('an installed plugin’s page has its templates, with links while it is on', () => {
  const standup = contract('plugins-installed')[0];
  const page = p => installedDetail(readyUi({ installed: [{ ...standup, ...p }] }), 'standup', null);
  const on = page({});
  assert.ok(escaped(on), on);
  assert.ok(on.includes('>Templates</h4>') && on.includes('<strong>Stand-up prep</strong>') && on.includes('<strong>Stand-up notes</strong>'));
  assert.match(on, /<code>templates\/retro\.json<\/code>/);
  assert.match(on, /data-action="automations-tab"[^>]*data-tab="templates"/);
  assert.match(on, /data-action="settings-tab"[^>]*data-tab="meetings-templates"/);
  assert.doesNotMatch(on, /Turn the plugin on to use its templates/);
  assert.match(on, /data-action="plugin-enable"/, 'the switch is still there');
  // A link only for a kind it has.
  const autos = page({ templates: { ...standup.templates, notes: [] } });
  assert.match(autos, /data-action="automations-tab"/);
  assert.doesNotMatch(autos, /data-tab="meetings-templates"/);
  const notes = page({ templates: { ...standup.templates, automations: [] } });
  assert.doesNotMatch(notes, /data-action="automations-tab"/);
  assert.match(notes, /data-tab="meetings-templates"/);
  // Off: said, and no links.
  const off = page({ enabled: false });
  assert.match(off, /Turn the plugin on to use its templates\./);
  assert.doesNotMatch(off, /data-action="automations-tab"|data-tab="meetings-templates"/);
  assert.ok(off.includes('<strong>Stand-up prep</strong>'), 'still listed');
  // The marketplace page draws the same rows, with neither the note nor links.
  const offered = templatesSection(standup);
  assert.ok(offered.includes('<strong>Stand-up prep</strong>'));
  assert.doesNotMatch(offered, /Turn the plugin on|data-action="automations-tab"/);
});

test('a plugin with no templates and no problems looks as it did', () => {
  const standup = contract('plugins-installed')[0];
  const { templates: _t, hasCode: _c, ...before } = standup;
  const same = (a, b) => installedDetail(readyUi({ installed: [a] }), 'standup', null) === installedDetail(readyUi({ installed: [b] }), 'standup', null);
  assert.ok(same({ ...before, templates: NO_TEMPLATES, hasCode: true }, before));
  assert.equal(templatesSection({ templates: NO_TEMPLATES }), '');
  const inspect = contract('plugins-inspect');
  const { templates: _x, hasCode: _y, ...older } = inspect;
  const offer = d => offerDetail(readyUi({ offer: { market: 'acme', id: 'standup' }, inspect: { 'acme/standup': d } }));
  assert.equal(offer({ ...older, templates: NO_TEMPLATES, hasCode: true }), offer(older));
  // Problems alone still show the section.
  assert.match(templatesSection({ templates: { ...NO_TEMPLATES, problems: inspect.templates.problems } }), /templates\/retro\.json/);
});

test('template words, file names and reasons stay text', () => {
  const inspect = contract('plugins-inspect');
  const [a] = inspect.templates.automations;
  const [n] = inspect.templates.notes;
  const templates = {
    automations: [{ ...a, name: HOSTILE, description: HOSTILE, automation: { ...a.automation, prompt: HOSTILE, trigger: { kind: 'event', event: 'mail_from', senders: [HOSTILE], keywords: [HOSTILE] } } }],
    notes: [{ ...n, name: HOSTILE, blurb: HOSTILE, prompt: HOSTILE, sections: [HOSTILE] }],
    problems: [{ file: HOSTILE, reason: HOSTILE }],
  };
  for (const html of [
    offerDetail(readyUi({ offer: { market: 'acme', id: 'standup' }, inspect: { 'acme/standup': { ...inspect, templates } } })),
    installedDetail(readyUi({ installed: [{ ...contract('plugins-installed')[0], templates }] }), 'standup', null),
  ]) {
    assert.ok(escaped(html), html);
    assert.ok(html.includes('&lt;img src=x onerror=&quot;alert(1)&quot;&gt;'));
  }
});

// ---------------------------------------------------------------- when a template is missing

const RETRO = 'plugin.crew.retro';
const PLAN = 'plugin.crew.plan';
/** A snapshot whose default, a rule, a pin and a summary automation use Crew kit's Retro notes. */
function crewSnapshot(templates = ['meeting-notes', RETRO, PLAN]) {
  return {
    noteTemplates: templates.map(id => ({ id, name: id, kind: id.startsWith('plugin.') ? 'plugin' : 'builtin' })),
    settings: { meetings: { defaultTemplate: RETRO, summaryTabs: [RETRO] } },
    records: [
      { id: 'r1', kind: 'meeting_rule', data: { field: 'title', value: 'retro', template: RETRO, on: true, order: 0 } },
      { id: 'a1', kind: 'automation', data: { name: 'Weekly summary', deliver: { meetingSummary: RETRO } } },
      { id: 'a2', kind: 'automation', data: { name: 'Client summary', deliver: { meetingSummary: PLAN } } },
    ],
  };
}
const LOST_RETRO = 'Your default template isn’t available, so Connect uses Meeting notes. 1 rule uses your default template. 1 pinned tab is hidden. “Weekly summary” will skip its runs.';

/** The controller with Crew kit installed. `after` is the snapshot `refresh()` brings once a
 *  change is answered (null: it fails); `answers` overrides plugin requests. */
function crewHarness({ after = crewSnapshot(['meeting-notes', PLAN]), answers = {} } = {}) {
  const calls = { requests: [], toasts: [], modals: [], refreshes: 0 };
  let current = crewSnapshot();
  let changed = false;
  const c = createPluginsController({
    request: async (op, data) => {
      calls.requests.push([op, data]);
      if (op === 'installed') return [{ id: 'crew', name: 'Crew kit', version: '1.0.0', enabled: true, templates: { automations: [], problems: [], notes: [{ id: RETRO, name: 'Retro notes' }, { id: PLAN, name: 'Plan' }] } }];
      if (op === 'markets') return [];
      const answer = op in answers ? answers[op](data) : { id: 'crew' };
      if (answer?.status !== 'needs_consent') changed = true;
      return answer;
    },
    render: () => {},
    toast: (message, tone) => calls.toasts.push({ message, tone }),
    openModal: opts => { calls.modals.push(opts); return { querySelector: () => ({}), querySelectorAll: () => [], addEventListener() {} }; },
    snapshot: () => current,
    refresh: async () => {
      calls.refreshes++;
      if (!changed) return;
      if (!after) throw new Error('The read failed');
      current = after;
    },
  });
  return { c, calls, now: () => current };
}

test('turning a plugin off says what its missing templates affect, after the read; nothing lost says what it says today', async () => {
  const h = crewHarness();
  await h.c.load();
  await h.c.handle('plugin-enable', { dataset: { pluginId: 'crew' }, checked: false });
  assert.deepEqual(h.calls.requests.find(([op]) => op === 'set_enabled')[1], { id: 'crew', enabled: false });
  assert.ok(h.calls.refreshes >= 1, 'the window read the change first');
  assert.deepEqual(h.calls.toasts.at(-1), { message: `Crew kit is off. ${LOST_RETRO}`, tone: 'success' });
  // Nothing written to the user's choices.
  assert.deepEqual(h.calls.requests.map(([op]) => op).filter(op => !['installed', 'markets'].includes(op)), ['set_enabled']);

  const on = crewHarness({ after: crewSnapshot() });
  await on.c.load();
  await on.c.handle('plugin-enable', { dataset: { pluginId: 'crew' }, checked: true });
  assert.deepEqual(on.calls.toasts.at(-1), { message: 'Crew kit is on.', tone: 'success' });
});

test('an update that loses a template says so; one that asks for agreement says it only once it is done', async () => {
  const plain = crewHarness();
  await plain.c.load();
  await plain.c.handle('plugin-update', { dataset: { pluginId: 'crew' } });
  assert.deepEqual(plain.calls.toasts.at(-1), { message: `Crew kit is updated to its new version. ${LOST_RETRO}`, tone: 'success' });

  const needs = { status: 'needs_consent', name: 'Crew kit', version: '2.0.0', sheet: [{ key: 'notify', text: 'Notify you', support: { status: 'supported' } }], lines: [{ key: 'notify' }], sheetHash: 'h2' };
  let asked = 0;
  const ask = crewHarness({
    answers: {
      update: d => {
        asked++;
        return d.agreed ? { status: 'installed', plugin: { version: '2.0.0' } } : needs;
      },
    },
  });
  await ask.c.load();
  await ask.c.handle('plugin-update', { dataset: { pluginId: 'crew' } });
  assert.equal(asked, 1);
  assert.equal(ask.calls.toasts.length, 0, 'nothing said before the update is done');
  await ask.calls.modals.at(-1).onSubmit({ getAll: () => ['notify'] });
  assert.equal(asked, 2);
  assert.deepEqual(ask.calls.toasts, [{ message: `Crew kit is updated to 2.0.0. ${LOST_RETRO}`, tone: 'success' }]);
});

test('a read that fails after a change that worked still shows the usual success', async () => {
  const h = crewHarness({ after: null });
  await h.c.load();
  await h.c.handle('plugin-enable', { dataset: { pluginId: 'crew' }, checked: false });
  assert.deepEqual(h.calls.toasts.at(-1), { message: 'Crew kit is off.', tone: 'success' });
});

test('Remove’s confirmation says what all of the plugin’s note templates affect; nothing is sent before Remove', async () => {
  const h = crewHarness();
  await h.c.load();
  await h.c.handle('plugin-remove', { dataset: { pluginId: 'crew' } });
  const modal = h.calls.modals.at(-1);
  assert.match(modal.body, /Your default template isn’t available, so Connect uses Meeting notes\. 1 rule uses your default template\. 1 pinned tab is hidden\. “Weekly summary” and “Client summary” will skip their runs\./);
  assert.ok(!h.calls.requests.some(([op]) => op === 'remove'), 'nothing sent yet');
  await modal.onSubmit({ has: () => false });
  assert.deepEqual(h.calls.requests.find(([op]) => op === 'remove')[1], { id: 'crew', deleteData: false });
  assert.deepEqual(h.calls.toasts.at(-1), { message: 'Crew kit is removed. Its data is kept.', tone: 'success' });
  // Plugin text in the confirmation is escaped.
  const evil = crewHarness();
  evil.now().records[1].data.name = '<img src=x onerror="alert(1)">';
  await evil.c.load();
  await evil.c.handle('plugin-remove', { dataset: { pluginId: 'crew' } });
  assert.ok(escaped(evil.calls.modals.at(-1).body));
});

test('Remove’s confirmation counts the templates of a plugin that is off, from its own page data', async () => {
  const h = crewHarness({ answers: {} });
  // Crew kit is off: its templates are not in the snapshot, only on its installed entry.
  h.now().noteTemplates = [{ id: 'meeting-notes', name: 'Meeting notes', kind: 'builtin' }];
  const c = createPluginsController({
    request: async (op, data) => {
      h.calls.requests.push([op, data]);
      if (op === 'installed') return [{ id: 'crew', name: 'Crew kit', version: '1.0.0', enabled: false, templates: { automations: [], problems: [], notes: [{ id: RETRO, name: 'Retro notes' }, { id: PLAN, name: 'Plan' }] } }];
      if (op === 'markets') return [];
      return { id: 'crew' };
    },
    render: () => {},
    toast: () => {},
    openModal: opts => { h.calls.modals.push(opts); return { querySelector: () => ({}), querySelectorAll: () => [], addEventListener() {} }; },
    snapshot: () => h.now(),
    refresh: async () => {},
  });
  await c.load();
  await c.handle('plugin-remove', { dataset: { pluginId: 'crew' } });
  assert.match(h.calls.modals.at(-1).body, /Your default template isn’t available, so Connect uses Meeting notes\. 1 rule uses your default template\. 1 pinned tab is hidden\. “Weekly summary” and “Client summary” will skip their runs\./);
  assert.ok(!h.calls.requests.some(([op]) => op === 'remove'), 'nothing sent before confirming');
});
