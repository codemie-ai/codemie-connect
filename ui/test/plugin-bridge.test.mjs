// The plugin frame's shim and the main window's bridge (DESIGN 7.3), wired together over a real
// MessageChannel with stand-ins for the two windows and the synthetic `hello` plugin
// (ui/test/fixtures/plugins/hello/). DOM drawing itself is covered by the browser E2E.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createShim, startFrame, createStorage, textOf, hostWords, renameTable, renameHost } from '../plugins/frame/shim.js';
import { checkFromFrame, checkFromWindow, V } from '../plugins/frame/messages.js';
import { esc, setRow, setCard, sw, relDay, ago } from '../plugins/frame/kit.js';
import { createPluginHost, internalRoute, openableUrl, callLink } from '../plugins/host.js';

const HELLO = new URL('./fixtures/plugins/hello/', import.meta.url);
const settle = (ms = 20) => new Promise(resolve => setTimeout(resolve, ms));

// Every channel a test opens is closed after it, so the open ports don't keep node running.
const opened = [];
const RealChannel = globalThis.MessageChannel;
globalThis.MessageChannel = class extends RealChannel {
  constructor() {
    super();
    opened.push(this.port1, this.port2);
  }
};
test.afterEach(() => {
  for (const port of opened.splice(0)) port.close();
});

function element(tag = 'div') {
  const attrs = {};
  return {
    tag, innerHTML: '', hidden: false, style: {}, removed: false, attrs, children: [], listeners: {},
    setAttribute(k, v) { attrs[k] = String(v); },
    getAttribute(k) { return attrs[k] ?? null; },
    remove() { this.removed = true; },
    appendChild(child) { this.children.push(child); },
    addEventListener(type, fn) { this.listeners[type] = fn; },
    querySelector: () => null,
    querySelectorAll: () => [],
    contains: () => false,
    focus() {},
    getBoundingClientRect: () => ({ left: 0, top: 0, right: 600, bottom: 120, width: 600, height: 120 }),
  };
}

/** A plugin frame's window and document, enough for the shim. */
function frameWindow() {
  const parent = { name: 'connect-window' };
  const win = new EventTarget();
  win.parent = parent;
  win.navigator = { userActivation: { isActive: true } };
  const els = { 'cx-main': element('main'), 'cx-panel': element('aside'), 'cx-root': element() };
  const head = [];
  const doc = new EventTarget();
  const classes = new Set();
  const htmlAttrs = {};
  doc.documentElement = { classList: { add: c => classes.add(c), remove: (...c) => c.forEach(x => classes.delete(x)), contains: c => classes.has(c) }, style: {}, attrs: htmlAttrs, setAttribute(k, v) { htmlAttrs[k] = String(v); } };
  doc.body = element('body');
  // The frame's own address: a new hash is a `hashchange`, as in a browser; `replaceState`
  // changes it quietly. A fragment navigation (`replace`) would make WebKit tell the window the
  // frame loaded again, so the shim never uses one.
  const replaced = [];
  const moveTo = hash => {
    if (location.hash === hash) return;
    location.hash = hash;
    setTimeout(() => win.dispatchEvent(new Event('hashchange')), 0);
  };
  const location = { hash: '', replace() { throw new Error('a navigation'); } };
  win.location = location;
  win.history = { replaceState(state, title, url) { replaced.push(url); location.hash = url; } };
  win.moveTo = moveTo;
  doc.head = { appendChild: el => head.push(el) };
  doc.getElementById = id => els[id] || null;
  doc.createElement = tag => element(tag);
  doc.execCommand = () => false;
  return { win, doc, parent, els, head, classes, replaced };
}

/** A shim connected straight to a test port, its client half `apply`; `got` is what it posts. */
async function connected(apply, { theme = 'light', id = 'obsidian' } = {}) {
  const fw = frameWindow();
  const shim = shimOf(fw, { importClient: async () => ({ apply }) });
  const { port1, port2 } = new MessageChannel();
  const got = [];
  port1.onmessage = event => got.push(event.data);
  shim.onWindowMessage({
    source: fw.parent, ports: [port2],
    data: { v: V, id: 0, kind: 'event', type: 'connect', plugin: { id, name: 'Knowledge', version: '1.0.1', client: 'client.js' }, host: { name: 'CodeMie Connect' }, theme, where: { view: '', section: '', route: '' }, storage: {} },
  });
  await settle(30);
  const send = m => port1.postMessage({ v: V, id: 0, ...m });
  const where = { view: `${id}:knowledge`, section: '', route: '' };
  const show = route => send({ kind: 'event', type: 'show', target: { view: 'activity', activity: 'knowledge', route }, where: { ...where, route } });
  return { fw, shim, got, send, show, ctx: shim.ctx, events: () => got.filter(m => m.kind === 'event').map(({ v, id: _, kind, ...rest }) => rest) };
}

function shimOf(fw, extra = {}) {
  return createShim({
    win: fw.win, doc: fw.doc,
    importClient: path => import(new URL(path, HELLO).href),
    patch: (el, html) => { el.innerHTML = html; },
    timers: { set: (fn, ms) => setTimeout(fn, Math.min(ms, 5)), clear: clearTimeout },
    ...extra,
  });
}

/** Where the window draws what a plugin shows: 600 × 120, with the area that scrolls it, 600 × 400.
 *  `at` moves it in there, as a scroll does, and `size` changes it. */
function slotInView() {
  const rect = (left, top, width, height) => ({ left, top, right: left + width, bottom: top + height, width, height });
  const spot = { at: [0, 0], size: [600, 120], style: {} };
  const clip = { getBoundingClientRect: () => rect(0, 0, 600, 400) };
  return Object.assign(spot, { closest: () => clip, getBoundingClientRect: () => rect(...spot.at, ...spot.size) });
}

/** The window's bridge over a stand-in document whose iframes hand their messages to a shim. */
function wired({ invoke, confirmSkill, codemieDialogs } = {}) {
  const calls = [];
  const fw = frameWindow();
  let shim = null;
  const frames = [];
  // Who has the keyboard in the window: `focused` hears each change.
  const focused = [];
  const doc = Object.assign(new EventTarget(), {
    activeElement: null,
    hasFocus: () => true,
    createElement(tag) {
      if (tag !== 'iframe') return { ...element(tag), appendChild() {} };
      const el = element('iframe');
      const listeners = {};
      el.addEventListener = (type, fn) => { listeners[type] = fn; };
      el.load = () => {
        shim = shimOf(fw);
        el.shim = shim;
        listeners.load?.();
      };
      el.contentWindow = {
        postMessage: (data, origin, ports) => {
          assert.equal(origin, '*', 'an opaque frame is reached with "*" and its own port');
          shim.onWindowMessage({ source: fw.parent, data, ports });
        },
      };
      frames.push(el);
      return el;
    },
    slot: slotInView(),
    querySelector: () => doc.slot,
  });
  const win = Object.assign(new EventTarget(), {
    setTimeout, clearTimeout, clearInterval, requestAnimationFrame: fn => setTimeout(fn, 0),
    // A test that fails under an open dialog leaves this running: node ends all the same.
    setInterval: (fn, ms) => setInterval(fn, ms).unref(),
    focus() { doc.activeElement = null; focused.push('window'); },
  });
  // Told by the test, so three seconds pass at once.
  const clock = { now: 1_000_000 };
  const events = { go: [], goOpts: [], notices: [], copies: [], opens: [], changes: 0, slots: 0, calls: [] };
  const host = createPluginHost({
    invoke: invoke || (async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'plugin_call') return { text: `Hello, ${args.args?.name || 'you'}` };
      if (cmd === 'plugins_request' && args.data.items) return { items: args.data.items };
      if (cmd === 'plugins_request') return { items: { remembered: 'yes' } };
      throw new Error(`unexpected ${cmd}`);
    }),
    frameUrl: (id, path) => `connect-plugin://${id}/${path}`,
    doc, win,
    about: () => ({ name: 'CodeMie Connect', version: '2.2.0', engine: '1.0' }),
    theme: () => 'dark',
    onChange: () => { events.changes++; },
    onGo: (hash, id, opts) => { events.go.push(hash); events.goOpts.push(opts); },
    onNotice: text => events.notices.push(text),
    onCopy: text => events.copies.push(text),
    onOpen: (url, name, id) => events.opens.push([url, name, id]),
    onSlots: () => { events.slots++; },
    onCall: (folder, id) => events.calls.push([folder, id]),
    whereNow: () => ({ view: 'calls', section: '', route: '' }),
    ...(confirmSkill ? { confirmSkill } : {}),
    ...(codemieDialogs ? { codemieDialogs } : {}),
    now: () => clock.now,
  });
  host.mount({ appendChild() {} });
  return { host, calls, fw, frames, events, clock, doc, win, focused, get shim() { return shim; } };
}

test('a page opened from its plugin’s card has its own height, not the card’s', async () => {
  const w = await helloLoaded();
  // The window draws the page's slot while the card is still what is shown (app.js, `render`).
  const slot = { style: {}, closest: () => null, getBoundingClientRect: () => ({ left: 0, top: 0, right: 800, bottom: 600, width: 800, height: parseInt(slot.style.height, 10) || 600 }) };
  w.doc.querySelector = () => slot;
  w.host.show({ id: 'hello', view: 'card' });
  await settle(30);
  assert.match(slot.style.height, /^\d+px$/);
  slot.style.height = '';
  w.host.place();
  assert.match(slot.style.height, /^\d+px$/, 'the card’s');
  w.host.show({ id: 'hello', view: 'activity', activity: 'main', route: '' });
  assert.equal(slot.style.height, '');
  assert.equal(w.frames[0].style.height, '600px');
});

/** A dialog of Connect's over `w`'s window with two fields; the first has the keyboard. `redraw`
 *  puts others in their place; one that is gone, or `off`, can't have the keyboard. */
function dialogOver(w) {
  const fields = [];
  const field = name => ({
    off: false,
    focus() {
      if (this.off || !fields.includes(this)) return;
      w.doc.activeElement = this;
      w.focused.push(name);
      w.doc.dispatchEvent(Object.defineProperty(new Event('focusin'), 'target', { value: this }));
    },
  });
  const redraw = (...names) => { fields.splice(0, fields.length, ...names.map(field)); };
  redraw('first', 'second');
  fields[0].focus();
  w.focused.length = 0;
  return { fields, redraw, contains: el => fields.includes(el), querySelectorAll: () => [...fields] };
}

/** Frame `el` takes the keyboard, as a browser tells the window. */
function grab(w, el) {
  w.doc.activeElement = el;
  w.win.dispatchEvent(new Event('blur'));
}

const HELLO_INSTALLED = { id: 'hello', name: 'Hello', version: '1.0.0', hash: 'abc', enabled: true, client: 'client.js', problem: null };

async function helloLoaded() {
  const w = wired();
  w.host.sync([HELLO_INSTALLED, { ...HELLO_INSTALLED, id: 'no-client', client: null }, { ...HELLO_INSTALLED, id: 'off', enabled: false }]);
  assert.equal(w.frames.length, 1, 'one frame, for the enabled plugin with a client half');
  const el = w.frames[0];
  assert.equal(el.attrs.sandbox, 'allow-scripts');
  assert.match(el.src, /^connect-plugin:\/\/hello\/__host\/frame\.html\?v=/);
  el.load();
  await settle(60);
  return Object.assign(w, { el });
}

test('frame_ctx_call_round_trips_and_rejects_unknown_source', async () => {
  // A connect from anything but Connect's window is ignored; so is one without a port.
  const fw = frameWindow();
  const shim = shimOf(fw);
  const { port1, port2 } = new MessageChannel();
  const connect = { v: V, id: 0, kind: 'event', type: 'connect', plugin: { id: 'hello', client: 'client.js' }, host: { name: 'X' }, theme: 'light', where: { view: '', section: '', route: '' }, storage: {} };
  shim.onWindowMessage({ source: { name: 'another frame' }, data: connect, ports: [port2] });
  shim.onWindowMessage({ source: fw.parent, data: connect, ports: [] });
  shim.onWindowMessage({ source: fw.parent, data: { ...connect, extra: 1 }, ports: [port2] });
  assert.equal(shim.ctx, null, 'no ctx: the client half never ran');
  port1.close();

  // Through the bridge: ctx.call reaches plugin_call with the frame's own id, and answers.
  const w = await helloLoaded();
  const ctx = w.shim.ctx;
  assert.equal(ctx.id, 'hello');
  assert.deepEqual(ctx.host, { name: 'CodeMie Connect', version: '2.2.0', engine: '1.0' });
  assert.equal(ctx.openEchoPanel, undefined, 'members Connect lacks are left out');
  const answer = await ctx.call('greet', { name: 'Ana' });
  assert.deepEqual(answer, { text: 'Hello, Ana' });
  const sent = w.calls.find(([cmd]) => cmd === 'plugin_call');
  assert.deepEqual(sent[1], { id: 'hello', command: 'greet', args: { name: 'Ana' } });

  // A message naming another plugin, or out of schema, is dropped; nothing more reaches native.
  const before = w.calls.length;
  const port = w.shim.state.port;
  port.postMessage({ v: V, id: 77, kind: 'call', method: 'command', command: 'greet', args: {}, plugin: 'other' });
  port.postMessage({ v: 2, id: 78, kind: 'call', method: 'command', command: 'greet', args: {} });
  port.postMessage({ v: V, id: 79, kind: 'call', method: 'invoke', command: 'storage_status', args: {} });
  port.postMessage({ v: V, id: 80, kind: 'event', type: 'go', hash: 'https://example.com' });
  await settle(30);
  assert.equal(w.calls.length, before, 'no native call for a dropped message');
  assert.deepEqual(w.events.go, []);

  // The connect message carried only the plugin's own facts, the theme and where the window is.
  assert.equal(w.fw.classes.has('dark'), true);
  const failing = wired({ invoke: async () => { throw Object.assign(new Error('“hello” isn’t on in Connect'), { code: 'not_found', secret: 'x' }); } });
  failing.host.sync([HELLO_INSTALLED]);
  failing.frames[0].load();
  await settle(60);
  await assert.rejects(failing.shim.ctx.call('greet'), e => e.code === 'not_found' && e.message === '“hello” isn’t on in Connect' && !('secret' in e));
});

test('settings_section_and_palette_contributions_reach_main', async () => {
  const w = await helloLoaded();
  assert.deepEqual(w.host.activities(), [{ id: 'home', label: 'Hello', badge: '', plugin: 'hello', pluginName: 'Hello' }]);
  assert.deepEqual(w.host.sections(), [{ id: 'main', label: 'Hello', badge: '', plugin: 'hello', pluginName: 'Hello' }]);
  const status = w.host.status('hello');
  assert.equal(status.ready, true);
  assert.equal(status.card, true);
  assert.deepEqual(status.palette, [{ label: 'Hello: open', keywords: 'hello greet' }]);
  assert.deepEqual(status.widgets, ['board']);

  // Shown as a Settings section: the frame draws it and says where it is.
  w.host.show({ id: 'hello', view: 'section', section: 'main' });
  await settle(30);
  assert.match(w.fw.els['cx-main'].innerHTML, /Hello settings/);
  assert.deepEqual(w.shim.ctx.where(), { view: 'settings', section: 'hello:main', route: '' });

  // A frame not on screen can't lead the window.
  w.host.show(null);
  w.shim.ctx.go('today');
  await settle(30);
  assert.deepEqual(w.events.go, []);

  // A palette entry runs in the frame; its go reaches the window as an internal route.
  w.host.runPalette('hello', 0);
  await settle(30);
  assert.deepEqual(w.events.go, ['#/p/hello/home']);

  // A page widget is drawn in the frame; the window gets its HTML to show as text.
  const html = await w.host.draw('hello', 'board', { text: '<img src=x onerror=alert(1)>' });
  assert.equal(html, '<p>&lt;img src=x onerror=alert(1)&gt;</p>');
});

test('a_settings_section_names_the_settings_it_shows_and_hears_when_one_is_saved', async () => {
  const heard = [];
  const t = await connected(ctx => {
    ctx.settings.section({
      id: 'main', label: 'Knowledge', render: () => '<p>Your vaults</p>',
      // Each key once, in its order; a key that can't be a setting is left out.
      settings: ['skills', { key: 'web_sites', draw: false }, 'skills', 'Bad key!'], settingsAt: 'bottom',
      changed: key => heard.push(key),
    });
    ctx.settings.section({ id: 'more', label: 'More', render: () => '' });
  });
  const last = t.got.filter(m => m.kind === 'contribution').at(-1);
  assert.deepEqual(last.sections, [
    { id: 'main', label: 'Knowledge', badge: '', settings: [{ key: 'skills', draw: true }, { key: 'web_sites', draw: false }], at: 'bottom' },
    { id: 'more', label: 'More', badge: '' },
  ]);
  assert.ok(checkFromFrame(last), 'the window takes it');

  // The window saved one of them from its fields: the section showing it hears it.
  t.send({ kind: 'event', type: 'setting', key: 'web_sites' });
  t.send({ kind: 'event', type: 'setting', key: 'nobody-shows-it' });
  await settle(30);
  assert.deepEqual(heard, ['web_sites']);
});

test('a_settings_card_names_the_settings_that_stand_on_its_page_and_hears_when_one_is_saved', async () => {
  const heard = [];
  const card = extra => ({ render: () => '<p>Your account</p>', ...extra });
  const t = await connected(ctx => ctx.settings.add(card({
    settings: [{ key: 'assistant', draw: false }, 'notify', 'notify', 'Bad key!'], changed: key => heard.push(key),
  })));
  const last = t.got.filter(m => m.kind === 'contribution').at(-1);
  assert.equal(last.card, true);
  assert.deepEqual(last.cardSettings, [{ key: 'assistant', draw: false }, { key: 'notify', draw: true }]);
  assert.ok(checkFromFrame(last), 'the window takes it');
  for (const bad of [[{ key: 'notify' }], [{ key: 'No!', draw: true }], 'notify', [{ key: 'notify', draw: true, label: 'x' }]]) {
    assert.equal(checkFromFrame({ ...last, cardSettings: bad }), null, JSON.stringify(bad));
  }
  t.send({ kind: 'event', type: 'setting', key: 'notify' });
  t.send({ kind: 'event', type: 'setting', key: 'nobody-shows-it' });
  await settle(30);
  assert.deepEqual(heard, ['notify']);

  // The window has them with what else the frame gives; a card that names none says nothing of settings.
  const w = await helloLoaded();
  assert.deepEqual(w.host.status('hello').cardSettings, []);
  w.shim.ctx.settings.add(card({ settings: ['mode'] }));
  await settle(30);
  assert.deepEqual(w.host.status('hello').cardSettings, [{ key: 'mode', draw: true }]);
  const plain = await connected(ctx => ctx.settings.add(card()));
  assert.equal('cardSettings' in plain.got.filter(m => m.kind === 'contribution').at(-1), false);
});

test('the_window_tells_a_frame_which_of_its_settings_it_saved', async () => {
  const w = await helloLoaded();
  const heard = [];
  w.shim.ctx.settings.section({ id: 'more', label: 'More', render: () => '', settings: ['mode'], changed: k => heard.push(k) });
  await settle(30);
  assert.deepEqual(w.host.sections().find(s => s.id === 'more'), {
    id: 'more', label: 'More', badge: '', settings: [{ key: 'mode', draw: true }], at: 'top', plugin: 'hello', pluginName: 'Hello',
  });
  w.host.settingSaved('hello', 'mode');
  w.host.settingSaved('ghost', 'mode');
  await settle(30);
  assert.deepEqual(heard, ['mode']);
});

test('local_storage_shim_persists_through_plugin_store', async () => {
  const w = await helloLoaded();
  const storage = w.fw.win.localStorage;
  assert.equal(storage.getItem('remembered'), 'yes', 'preloaded from the plugin store');
  storage.setItem('tab', 3);
  storage.setItem('view', 'graph');
  storage.removeItem('remembered');
  assert.equal(storage.length, 2);
  assert.equal(storage.getItem('tab'), '3');
  await settle(60);
  const writes = w.calls.filter(([cmd, a]) => cmd === 'plugins_request' && a.data.items);
  assert.equal(writes.length, 1, 'writes are saved together');
  assert.deepEqual(writes[0][1], { op: 'client_storage', data: { id: 'hello', items: { tab: '3', view: 'graph' } } });
  assert.equal(w.fw.win.sessionStorage.getItem('x'), null, 'sessionStorage works too, in memory');

  const changes = [];
  const small = createStorage({ a: '1', n: 2 }, all => changes.push(all), 40);
  assert.equal(small.getItem('n'), null, 'only text is kept');
  assert.throws(() => small.setItem('big', 'x'.repeat(50)), e => e.name === 'QuotaExceededError');
  assert.equal(small.getItem('big'), null);
  small.setItem('a', '1');
  assert.deepEqual(changes, [], 'an unchanged value saves nothing');
  small.clear();
  assert.deepEqual(changes, [{}]);
});

test('listenWindow_and_onUnload_cleanup_on_disable', async () => {
  const w = await helloLoaded();
  const ctx = w.shim.ctx;
  let clicks = 0;
  let resizes = 0;
  let cleaned = 0;
  ctx.listen('ping', () => { clicks++; });
  ctx.listenWindow('resize', () => { resizes++; });
  ctx.onUnload(() => { cleaned++; });
  const style = w.fw.head.find(el => el.tag === 'style');
  assert.ok(style, 'ctx.ui.style added a <style>');
  w.fw.doc.dispatchEvent(new Event('ping'));
  w.fw.win.dispatchEvent(new Event('resize'));
  assert.deepEqual([clicks, resizes], [1, 1]);

  w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: 'x' });
  await settle(30);
  assert.match(w.fw.els['cx-main'].innerHTML, /Hello page/);

  // Turned off: the frame is told to unload, then taken away; its page leaves the sidebar.
  w.host.sync([{ ...HELLO_INSTALLED, enabled: false }]);
  await settle(80);
  assert.equal(cleaned, 1, 'onUnload ran');
  w.fw.doc.dispatchEvent(new Event('ping'));
  w.fw.win.dispatchEvent(new Event('resize'));
  assert.deepEqual([clicks, resizes], [1, 1], 'its listeners are gone');
  assert.equal(style.removed, true, 'its styles are gone');
  assert.equal(w.el.removed, true, 'its frame is gone');
  assert.deepEqual(w.host.activities(), []);
  assert.equal(w.host.status('hello'), null);
  assert.equal(w.host.shown(), null);
  await assert.rejects(ctx.call('greet'), /off/);
});

test('ui_helpers_escape_text', () => {
  const hostile = '<img src=x onerror="alert(1)">&\'';
  assert.equal(esc(hostile), '&lt;img src=x onerror=&quot;alert(1)&quot;&gt;&amp;&#39;');
  assert.equal(esc(null), '');
  assert.equal(setCard(hostile, ['<div>row</div>']), '<section class="set-sec"><h3>&lt;img src=x onerror=&quot;alert(1)&quot;&gt;&amp;&#39;</h3><div class="set-card"><div>row</div></div></section>');
  assert.match(setRow('<b>Title</b>', 'Sub', '<button>x</button>', 'id"x', 'Na"me'), /id="set-id&quot;x" role="group" aria-label="Na&quot;me"/);
  assert.equal(sw('k"x', true, 'L<b>'), '<button type="button" class="sw on" role="switch" aria-checked="true" aria-label="L&lt;b&gt;" data-set="k&quot;x" data-val="false"></button>');
  const now = new Date('2026-11-17T12:00:00');
  assert.equal(relDay('2026-11-17', now), 'today');
  assert.equal(relDay('2026-11-16', now), 'yesterday');
  assert.equal(relDay('2026-11-03', now), '3 Nov');
  assert.equal(relDay('2025-11-03', now), '3 Nov 2025');
  assert.equal(ago(new Date(now.getTime() - 30_000).toISOString(), now.getTime()), '30 s ago');
  assert.equal(ago(new Date(now.getTime() - 5 * 60_000).toISOString(), now.getTime()), '5 min ago');
  assert.equal(ago(new Date(now.getTime() - 3 * 3600_000).toISOString(), now.getTime()), '3 h ago');
});

test('the shim refuses to run plugin code outside a frame', () => {
  const fw = frameWindow();
  fw.win.parent = fw.win;
  assert.equal(startFrame({ win: fw.win, doc: fw.doc, importClient: () => { throw new Error('never'); } }), null);
  const framed = frameWindow();
  assert.ok(startFrame({ win: framed.win, doc: framed.doc, importClient: () => ({}) }));
});

test('a frame that loads again gets a new channel, and the old one goes deaf', async () => {
  const w = await helloLoaded();
  const oldPort = w.shim.state.port;
  w.el.load();
  await settle(60);
  const before = w.calls.length;
  oldPort.postMessage({ v: V, id: 9, kind: 'call', method: 'command', command: 'greet', args: {} });
  await settle(30);
  assert.equal(w.calls.length, before, 'the previous load’s port is closed');
  assert.deepEqual(await w.shim.ctx.call('greet', {}), { text: 'Hello, you' });
});

test('go leads only to internal routes', () => {
  assert.equal(internalRoute('hello', 'hello:home'), '#/p/hello/home');
  assert.equal(internalRoute('hello', 'obsidian:vaults/v1/a%2Fb.md'), '#/p/obsidian/vaults/v1/a%2Fb.md');
  assert.equal(internalRoute('hello', 'home/sub'), '#/p/hello/home/sub');
  assert.equal(internalRoute('hello', 'settings/telegram:main'), '#/settings/plugins/telegram/main');
  assert.equal(internalRoute('hello', '#settings/plugins'), '#/settings/plugins');
  assert.equal(internalRoute('hello', 'today'), '#/today');
  for (const bad of ['https://evil.example', 'javascript:alert(1)', 'settings/../x', 'settings/Evil:main', '', 'a\nb', 'x'.repeat(700), 'file:///etc/passwd']) {
    assert.equal(internalRoute('hello', bad), null, bad);
  }
});

test('the_schema_takes_a_sections_settings_and_a_saved_setting_only_as_named', () => {
  const contribution = sections => ({ v: V, id: 1, kind: 'contribution', activities: [], sections, card: false, panels: [], palette: [], widgets: [] });
  const main = { id: 'main', label: 'Knowledge', badge: '' };
  assert.ok(checkFromFrame(contribution([main])));
  assert.ok(checkFromFrame(contribution([{ ...main, settings: [{ key: 'web_sites', draw: false }], at: 'bottom' }])));
  for (const bad of [
    { ...main, settings: [{ key: 'Web Sites', draw: true }], at: 'top' },
    { ...main, settings: [{ key: 'x', draw: 'yes' }], at: 'top' },
    { ...main, settings: [{ key: 'x', draw: true, label: 'x' }], at: 'top' },
    { ...main, settings: [{ key: 'x', draw: true }], at: 'middle' },
    { ...main, settings: 'x', at: 'top' },
  ]) {
    assert.equal(checkFromFrame(contribution([bad])), null, JSON.stringify(bad));
  }
  assert.ok(checkFromWindow({ v: V, id: 0, kind: 'event', type: 'setting', key: 'web_sites' }));
  assert.equal(checkFromWindow({ v: V, id: 0, kind: 'event', type: 'setting', key: '../x' }), null);
  assert.equal(checkFromWindow({ v: V, id: 0, kind: 'event', type: 'setting', key: 'x', value: 1 }), null);
});

test('a_frame_told_of_a_dialog_takes_no_keyboard_until_it_closes', async () => {
  const cover = on => ({ v: V, id: 0, kind: 'event', type: 'cover', on });
  assert.ok(checkFromWindow(cover(true)));
  assert.equal(checkFromWindow(cover('yes')), null);
  assert.equal(checkFromWindow({ ...cover(true), dialog: 'Read a web page' }), null, 'a frame isn’t told which dialog');

  const taken = [];
  const w = wired();
  class HTMLElement { focus(options) { taken.push([this.name, options]); } }
  class HTMLInputElement extends HTMLElement { select() { taken.push([this.name, 'select']); } }
  Object.assign(w.fw.win, { HTMLElement, HTMLInputElement, focus: () => taken.push(['window']) });
  w.host.sync([HELLO_INSTALLED]);
  w.frames[0].load();
  await settle(60);
  const input = Object.assign(new HTMLInputElement(), { name: 'search' });
  const all = () => {
    taken.length = 0;
    w.fw.win.focus();
    input.focus({ preventScroll: true });
    input.select();
    return taken;
  };
  const every = [['window'], ['search', { preventScroll: true }], ['search', 'select']];
  assert.deepEqual(all(), every, 'no dialog: as the browser has it');
  w.host.cover(dialogOver(w));
  await settle();
  assert.deepEqual(all(), [], 'a dialog is open');
  w.host.cover(null);
  await settle();
  assert.deepEqual(all(), every, 'it closed');

  // A page that loads while a dialog is open hears it, and one that gets a new channel without
  // loading again (WebKit) never stays deaf to its own focus().
  w.host.cover(dialogOver(w));
  await settle();
  const shim = w.shim;
  w.fw.win.focus = () => taken.push(['window']);
  w.frames[0].load();
  await settle(60);
  assert.ok(w.shim !== shim && w.shim.state.covered, 'the page that loaded was not told');
  w.host.cover(null);
  const { port1, port2 } = new MessageChannel();
  w.shim.state.covered = true;
  w.shim.onWindowMessage({
    source: w.fw.parent, ports: [port2],
    data: { v: V, id: 0, kind: 'event', type: 'connect', plugin: { id: 'hello', name: 'Hello', version: '1.0.0', client: 'client.js' }, host: { name: 'CodeMie Connect' }, theme: 'light', where: { view: '', section: '', route: '' }, storage: {} },
  });
  assert.equal(w.shim.state.covered, false);
  port1.close();
});

test('a_frame_that_takes_the_keyboard_from_a_dialog_gives_it_back_and_is_stopped_when_it_goes_on', async () => {
  const w = await helloLoaded();
  // No dialog: the frame keeps it.
  grab(w, w.el);
  await settle();
  assert.deepEqual(w.focused, []);

  const dialog = dialogOver(w);
  w.host.cover(dialog);
  dialog.fields[1].focus();
  w.focused.length = 0;
  grab(w, w.el);
  // Not in the event itself: a browser goes on with the frame after it.
  assert.deepEqual(w.focused, []);
  await settle();
  assert.deepEqual(w.focused, ['window', 'second'], 'back to the field it was in');
  // Something else of the window's, or the window left for another app: nothing to take back.
  w.focused.length = 0;
  grab(w, dialog.fields[0]);
  await settle();
  assert.deepEqual(w.focused, []);
  // Another app is in front: no blur tells of it, and the window doesn't come to the front for it.
  w.doc.hasFocus = () => false;
  w.doc.activeElement = w.el;
  await settle(300);
  assert.deepEqual(w.focused, ['second']);
  w.doc.hasFocus = () => true;

  // The next dialog begins anew.
  w.host.cover(null);
  grab(w, w.el);
  await settle();
  assert.ok(w.doc.activeElement === w.el, 'no dialog, and it was taken back');
  w.host.cover(dialogOver(w));
  for (let i = 0; i < 5; i++) {
    grab(w, w.el);
    await settle(5);
  }
  assert.equal(w.el.removed, false, 'five times are taken back');
  assert.equal(w.host.status('hello').error, '');
  grab(w, w.el);
  await settle(5);
  assert.equal(w.el.removed, true, 'then it is stopped');
  const status = w.host.status('hello');
  assert.match(status.error, /taking the keyboard/);
  assert.deepEqual([status.loaded, status.ready, status.stopped, status.activities], [false, false, true, []]);
  assert.ok(w.doc.activeElement !== w.el);
  // It stays stopped while it is the same plugin, and starts when it is turned off and on.
  w.host.sync([HELLO_INSTALLED]);
  assert.equal(w.frames.length, 1);
  w.host.sync([]);
  w.host.sync([HELLO_INSTALLED]);
  assert.equal(w.frames.length, 2);
  assert.equal(w.host.status('hello').stopped, false);
  w.host.cover(null);
});

test('once_connect_cant_hold_its_frames_every_open_page_goes_and_its_channel_with_it', async () => {
  const w = await helloLoaded();
  // A second one, whose page is still on its way.
  w.host.sync([HELLO_INSTALLED, { ...HELLO_INSTALLED, id: 'other', name: 'Other' }]);
  const [hello, other] = w.frames;
  const port = w.shim.state.port;
  const before = w.calls.length;
  w.host.shut('Connect closed them all.');
  assert.deepEqual([hello.removed, other.removed], [true, true]);
  for (const id of ['hello', 'other']) {
    const { loaded, ready, stopped, error } = w.host.status(id);
    assert.deepEqual([loaded, ready, stopped, error], [false, false, true, 'Connect closed them all.']);
  }
  assert.deepEqual(w.host.activities(), []);
  // What a page still says goes nowhere, and one that loads after all gets no channel.
  port.postMessage({ v: V, id: 91, kind: 'call', method: 'command', command: 'greet', args: {} });
  const connected = w.shim;
  other.load();
  await settle(60);
  assert.equal(w.calls.length, before, 'no native call');
  assert.notEqual(w.shim, connected);
  assert.equal(w.shim.ctx, null, 'the late page was told nothing');
  // They stay away while they are the same plugins, also when it is said again.
  w.host.shut('Again.');
  w.host.sync([HELLO_INSTALLED]);
  assert.equal(w.frames.length, 2);
  assert.equal(w.host.status('hello').error, 'Connect closed them all.');
});

test('the_window_hears_that_pages_are_shut_before_it_can_have_one', () => {
  const app = readFileSync(new URL('../workspace/app.js', import.meta.url), 'utf8');
  const heard = app.indexOf("await window.__TAURI__.event.listen('plugins:shut'");
  const made = [...app.matchAll(/\bpluginHost = (?!null)/g)].map(m => m.index);
  assert.equal(made.length, 1, 'there is one host');
  assert.ok(heard > 0 && heard < made[0], 'and nothing makes a frame without it');
});

test('a_dialog_whose_field_was_redrawn_gets_the_keyboard_back_all_the_same', async () => {
  const w = await helloLoaded();
  const dialog = dialogOver(w);
  w.host.cover(dialog);
  dialog.redraw('panel', 'other');
  dialog.fields[0].off = true;
  grab(w, w.el);
  await settle();
  assert.deepEqual(w.focused, ['window', 'other'], 'the first that can have it');
  // It opened while a frame had the keyboard, and never had it itself.
  w.host.cover(null);
  const next = dialogOver(w);
  w.doc.activeElement = w.el;
  w.host.cover(next);
  w.focused.length = 0;
  grab(w, w.el);
  await settle();
  assert.deepEqual(w.focused, ['window', 'first']);
  w.host.cover(null);
});

test('a_frame_is_stopped_for_what_it_takes_not_for_how_long_it_cannot_be_given_back', async () => {
  const w = await helloLoaded();
  // The window looks often here, so a second and a half pass at once.
  w.win.setInterval = fn => setInterval(fn, 5).unref();
  w.win.focus = () => {};
  const dialog = dialogOver(w);
  w.host.cover(dialog);
  dialog.fields.forEach(f => { f.off = true; });
  grab(w, w.el);
  await settle(100);
  assert.ok(w.doc.activeElement === w.el, 'nothing in the dialog could have it');
  assert.equal(w.host.status('hello').stopped, false, 'it took the keyboard once');
  // As soon as the dialog can have it, it has it; from then on each time counts again.
  dialog.fields[1].off = false;
  await settle(30);
  assert.ok(w.doc.activeElement === dialog.fields[1]);
  for (let i = 0; i < 4; i++) {
    grab(w, w.el);
    await settle(10);
  }
  assert.equal(w.host.status('hello').stopped, false, 'five times');
  grab(w, w.el);
  await settle(10);
  assert.equal(w.host.status('hello').stopped, true);
  w.host.cover(null);
});

test('a_sheet_that_opens_under_a_dialog_does_not_get_the_keyboard', async () => {
  const w = await helloLoaded();
  let got = 0;
  w.el.focus = () => { got++; };
  const sheet = open => w.shim.state.port.postMessage({ v: V, id: 0, kind: 'event', type: 'sheet', open });
  w.host.cover(dialogOver(w));
  sheet(true);
  await settle();
  assert.equal(got, 0);
  w.host.cover(null);
  sheet(false);
  sheet(true);
  await settle();
  assert.equal(got, 1, 'Esc closes it there');
});

test('the schema takes only the messages it names', () => {
  const ok = { v: V, id: 1, kind: 'call', method: 'command', command: 'greet', args: { a: 1 } };
  assert.ok(checkFromFrame(ok));
  for (const bad of [
    null, 'x', [], { ...ok, v: 0 }, { ...ok, id: -1 }, { ...ok, id: 1.5 }, { ...ok, kind: 'invoke' }, { ...ok, command: '' },
    { ...ok, extra: true }, { ...ok, method: 'eval' }, { v: V, id: 1, kind: 'event', type: 'go', hash: 1 },
    { v: V, id: 1, kind: 'event', type: 'height', px: -4 },
    { v: V, id: 1, kind: 'contribution', activities: [{ id: '../x', label: 'x' }], sections: [], card: false, panels: [], palette: [], widgets: [] },
    { v: V, id: 1, kind: 'contribution', activities: [{ id: 'x', label: '' }], sections: [], card: false, panels: [], palette: [], widgets: [] },
    { v: V, id: 1, kind: 'call', method: 'storage', items: { a: 1 } },
  ]) assert.equal(checkFromFrame(bad), null, JSON.stringify(bad));
  assert.equal(checkFromWindow({ v: V, id: 0, kind: 'event', type: 'theme', theme: 'neon' }), null);
  assert.ok(checkFromWindow({ v: V, id: 0, kind: 'event', type: 'theme', theme: 'dark' }));
});

test('page errors reach the window through the bridge, once each', async () => {
  const w = await helloLoaded();
  const win = w.fw.win;
  // An uncaught error and an unhandled rejection in the frame, and a CSP refusal.
  win.dispatchEvent(Object.assign(new Event('error'), {
    message: 'TypeError: undefined is not an object', filename: 'connect-plugin://hello/client.js?v=1.0.0', lineno: 12,
  }));
  win.dispatchEvent(Object.assign(new Event('unhandledrejection'), { reason: new Error('boom') }));
  win.dispatchEvent(Object.assign(new Event('unhandledrejection'), { reason: new Error('boom') }));
  w.fw.doc.dispatchEvent(Object.assign(new Event('securitypolicyviolation'), {
    blockedURI: 'https://evil.example.com/x.css', violatedDirective: 'style-src',
  }));
  // A page whose render throws, drawn twice.
  w.shim.ctx.activities.add({ id: 'broken', label: 'Broken', render: () => { throw new Error('no data yet'); } });
  w.host.show({ id: 'hello', view: 'activity', activity: 'broken', route: '' });
  await settle(30);
  w.shim.ctx.render();
  await settle(30);
  assert.match(w.fw.els['cx-main'].innerHTML, /class="error">no data yet/);
  const status = w.host.status('hello');
  assert.deepEqual(status.errors, [
    'TypeError: undefined is not an object (client.js:12)',
    'Unhandled rejection: boom',
    'CSP blocked https://evil.example.com/x.css (style-src)',
    'Page “broken”: no data yet',
  ]);
  assert.equal(status.error, 'Page “broken”: no data yet');
  // A frame that keeps failing reports 20 at most.
  for (let i = 0; i < 40; i++) win.dispatchEvent(Object.assign(new Event('error'), { message: `error ${i}` }));
  await settle(30);
  assert.equal(w.host.status('hello').errors.length, 20);
});

test('errors before the channel opens are reported once it does', async () => {
  const fw = frameWindow();
  const shim = shimOf(fw);
  fw.win.dispatchEvent(Object.assign(new Event('error'), { message: 'SyntaxError: early' }));
  const { port1, port2 } = new MessageChannel();
  const got = [];
  port1.onmessage = event => got.push(event.data);
  const connect = { v: V, id: 0, kind: 'event', type: 'connect', plugin: { id: 'hello', client: 'client.js' }, host: { name: 'X' }, theme: 'light', where: { view: '', section: '', route: '' }, storage: {} };
  shim.onWindowMessage({ source: fw.parent, data: connect, ports: [port2] });
  await settle(60);
  assert.ok(got.some(m => m.kind === 'event' && m.type === 'error' && m.message === 'SyntaxError: early'), JSON.stringify(got));
  port1.close();
});

test('a plugin whose host half did not load gets no frame', () => {
  const w = wired();
  w.host.sync([{ ...HELLO_INSTALLED, loadError: 'CodeMie Connect doesn’t have ctx.sessions (only Echo has it)' }]);
  assert.equal(w.frames.length, 0);
  assert.equal(w.host.status('hello'), null);
});

// ---------------------------------------------------------------- links (ruling R41)

/** A click on `el` in the frame, as the browser dispatches it (bubbling up to the window). */
function clickIn(fw, el) {
  const event = new Event('click', { cancelable: true });
  Object.defineProperty(event, 'target', { value: el });
  fw.win.dispatchEvent(event);
  return event;
}
const anchor = (href, resolved = href) => ({ href: resolved, getAttribute: k => (k === 'href' ? href : null), closest: sel => (sel === 'a[href]' ? anchor(href, resolved) : null) });

test('a link clicked in a plugin frame, or window.open, asks the window to open it', async () => {
  const w = await helloLoaded();
  w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: '' });
  await settle(30);
  // The frame can't navigate or open windows: the click is kept from navigating it, and the
  // window hears the address.
  const click = clickIn(w.fw, anchor('https://github.com/login/device'));
  assert.equal(click.defaultPrevented, true);
  // A link inside a button-like span: the anchor around the target counts.
  clickIn(w.fw, { closest: sel => (sel === 'a[href]' ? anchor('obsidian://open?path=%2FVault%2Fa.md') : null) });
  assert.equal(w.fw.win.open('https://example.com/x'), null, 'window.open opens nothing in the frame');
  await settle(30);
  assert.deepEqual(w.events.opens, [
    ['https://github.com/login/device', 'Hello', 'hello'],
    ['obsidian://open?path=%2FVault%2Fa.md', 'Hello', 'hello'],
    ['https://example.com/x', 'Hello', 'hello'],
  ]);
  // A place on the plugin's own page is followed in the frame without a navigation (WebKit would
  // tell the window the frame loaded again); a link the plugin handled itself and a javascript:
  // "button" are left alone; nothing reaches the window.
  const local = clickIn(w.fw, anchor('#top', 'connect-plugin://hello/__host/frame.html#top'));
  assert.equal(local.defaultPrevented, true);
  assert.equal(w.fw.win.location.hash, '#top');
  const handled = new Event('click', { cancelable: true });
  Object.defineProperty(handled, 'target', { value: anchor('https://example.com/y') });
  handled.preventDefault();
  w.fw.win.dispatchEvent(handled);
  const script = clickIn(w.fw, anchor('javascript:void 0'));
  assert.equal(script.defaultPrevented, true, 'never run as navigation');
  await settle(30);
  assert.equal(w.events.opens.length, 3);
});

test('the window opens plugin links only from the frame on screen, and only https and obsidian', async () => {
  const w = await helloLoaded();
  const port = w.shim.state.port;
  const open = url => port.postMessage({ v: V, id: 0, kind: 'event', type: 'open', url });
  // Not on screen: a frame can't ask (it could forge the click), so nothing happens at all.
  open('https://github.com/login/device');
  await settle(30);
  assert.deepEqual(w.events.opens, []);
  assert.deepEqual(w.events.notices, []);
  // On screen: an allowed address is passed on for the user to confirm; anything else is refused
  // with a notice, and never passed on.
  w.host.show({ id: 'hello', view: 'section', section: 'main' });
  await settle(30);
  for (const bad of ['javascript:alert(1)', 'file:///etc/passwd', 'data:text/html,<script>alert(1)</script>', 'http://github.com/login/device', 'https://user:pw@github.com/', 'connect-plugin://hello/x', 'tauri://localhost/']) open(bad);
  open('https://github.com/login/device');
  await settle(30);
  assert.deepEqual(w.events.opens, [['https://github.com/login/device', 'Hello', 'hello']]);
  assert.equal(w.events.notices.length, 7);
  assert.ok(w.events.notices.every(n => n === 'Connect opens only https:// and obsidian:// links.'), w.events.notices.join(' | '));
});

test('only https and obsidian addresses are openable', () => {
  assert.equal(openableUrl('https://github.com/login/device'), 'https://github.com/login/device');
  assert.equal(openableUrl('HTTPS://GitHub.com/a b'), 'https://github.com/a%20b');
  assert.equal(openableUrl('obsidian://open?path=%2FUsers%2Fme%2FVault%2Fa.md'), 'obsidian://open?path=%2FUsers%2Fme%2FVault%2Fa.md');
  for (const bad of [
    'javascript:alert(1)', ' javascript:alert(1)', 'JaVaScRiPt:alert(1)', 'file:///etc/passwd', 'data:text/html,x', 'http://github.com/',
    'https://user:pw@github.com/', 'https://user@github.com/', 'blob:https://github.com/x', 'vbscript:x', 'tauri://localhost/', 'connect-plugin://hello/x',
    'github.com/login', '/relative', '', null, undefined, 42, `https://github.com/${'x'.repeat(2000)}`, 'https://github.com/\u0000x',
  ]) assert.equal(openableUrl(bad), null, String(bad));
});

test('an open message carries one address of at most 2000 characters', () => {
  const ok = { v: V, id: 0, kind: 'event', type: 'open', url: 'https://github.com/login/device' };
  assert.ok(checkFromFrame(ok));
  for (const bad of [{ ...ok, url: '' }, { ...ok, url: 42 }, { ...ok, url: 'x'.repeat(2001) }, { ...ok, plugin: 'other' }, { ...ok, target: '_blank' }]) {
    assert.equal(checkFromFrame(bad), null, JSON.stringify(bad).slice(0, 80));
  }
});

// ---------------------------------------------------------------- Echo 0.10's client members (Knowledge)

test('slots_take_echos_names_and_file_drops_register', async () => {
  const { ctx, shim } = await connected(() => {});
  ctx.slots.add('call.header', { id: 'chip', render: () => 'x' });
  for (const name of ['call.menu', 'call.minutes', 'thread.profile', 'client.profile']) ctx.slots.add(name, { id: 'a', render: () => '' });
  assert.throws(() => ctx.slots.add('nope', {}), /CodeMie Connect has no slot “nope”/);
  assert.deepEqual(ctx.slots.list(), ['call.header', 'call.menu', 'call.minutes'], 'the slots a meeting\'s page draws');
  const dropped = () => {};
  ctx.onFileDrop(dropped);
  assert.deepEqual(shim.state.drops, [dropped]);
  assert.throws(() => ctx.onFileDrop('x'), /needs a function/);
});

test('a_sheet_is_one_modal_whose_close_is_told_once', async () => {
  const { ctx, fw, shim } = await connected(() => {});
  let closed = 0;
  const box = ctx.ui.sheet('<p>Save the minutes</p>', { label: 'Save', onClose: () => { closed++; } });
  assert.equal(box.innerHTML, '<p>Save the minutes</p>');
  assert.equal(box.attrs.role, 'dialog');
  assert.equal(box.attrs['aria-modal'], 'true');
  assert.equal(box.attrs['aria-label'], 'Save');
  const scrim = fw.doc.body.children.at(-1);
  assert.equal(scrim.className, 'td-modal plug-scrim');
  assert.equal(scrim.children[0], box);
  // Opened again while open: the same box, drawn anew.
  assert.equal(ctx.ui.sheet('<p>Step 2</p>', { label: 'Save', onClose: () => { closed++; } }), box);
  assert.equal(box.innerHTML, '<p>Step 2</p>');
  // Esc closes it and tells onClose, once.
  fw.doc.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { key: 'Escape' }));
  fw.doc.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { key: 'Escape' }));
  assert.equal(closed, 1);
  assert.equal(scrim.removed, true);
  assert.equal(shim.state.sheet, null);
  // A click on the scrim closes it; one inside it doesn't.
  const again = ctx.ui.sheet('<p>x</p>', { onClose: () => { closed++; } });
  const scrim2 = fw.doc.body.children.at(-1);
  scrim2.listeners.click({ target: again });
  assert.equal(closed, 1);
  scrim2.listeners.click({ target: scrim2 });
  assert.equal(closed, 2);
  // closeSheet(), the plugin's own close, tells nobody.
  ctx.ui.sheet('<p>y</p>', { onClose: () => { closed++; } });
  ctx.ui.closeSheet();
  assert.equal(closed, 2);
  assert.equal(shim.state.sheet, null);
});

test('show_mirrors_the_route_into_the_frames_hash_before_drawing', async () => {
  const seen = [];
  const t = await connected(ctx => {
    ctx.activities.add({ id: 'knowledge', label: 'Knowledge', render: () => { seen.push(globalThis.__frameHash()); return `<b>${globalThis.__frameHash()}</b>`; } });
  });
  globalThis.__frameHash = () => t.fw.win.location.hash;
  t.show('v/pages/People%2FAnn.md');
  await settle(30);
  assert.equal(seen.at(-1), '#obsidian:knowledge/v/pages/People%2FAnn.md');
  assert.deepEqual(t.fw.replaced, ['#obsidian:knowledge/v/pages/People%2FAnn.md'], 'replaced: no history entry');
  assert.equal(t.fw.els['cx-main'].innerHTML, '<b>#obsidian:knowledge/v/pages/People%2FAnn.md</b>');
  // Its own mirroring isn't sent back as `go`.
  assert.deepEqual(t.events().filter(e => e.type === 'go'), []);
  // A page's hash the plugin moves the frame to itself goes to the window, and is drawn.
  t.fw.win.moveTo('#obsidian:knowledge/v/graph');
  await settle(30);
  assert.deepEqual(t.events().filter(e => e.type === 'go'), [{ type: 'go', hash: '#obsidian:knowledge/v/graph', replace: true }]);
  assert.equal(seen.at(-1), '#obsidian:knowledge/v/graph');
  // The same route shown again changes nothing.
  t.show('v/graph');
  await settle(30);
  assert.equal(t.fw.replaced.length, 1);
  // A `#<plugin>:…` link clicked in the page is followed without a navigation.
  const link = { getAttribute: () => '#obsidian:knowledge/v/pages/Atlas.md', href: 'x', closest: () => link };
  const click = Object.assign(new Event('click', { cancelable: true }), {});
  Object.defineProperty(click, 'target', { value: link });
  t.fw.win.dispatchEvent(click);
  await settle(30);
  assert.equal(click.defaultPrevented, true);
  assert.equal(t.fw.replaced.at(-1), '#obsidian:knowledge/v/pages/Atlas.md');
  assert.deepEqual(t.events().filter(e => e.type === 'go').at(-1), { type: 'go', hash: '#obsidian:knowledge/v/pages/Atlas.md', replace: true });
  assert.equal(seen.at(-1), '#obsidian:knowledge/v/pages/Atlas.md');
  // A place on the page isn't a route: nothing goes to the window.
  const before = t.events().filter(e => e.type === 'go').length;
  t.fw.win.moveTo('#notes');
  await settle(30);
  assert.equal(t.events().filter(e => e.type === 'go').length, before);
  delete globalThis.__frameHash;
});

test('a_new_channel_from_the_window_takes_over_without_a_reload', async () => {
  const t = await connected(ctx => { ctx.activities.add({ id: 'knowledge', label: 'K', render: () => '<p>k</p>' }); });
  const pending = t.ctx.call('kn', {});
  const { port1, port2 } = new MessageChannel();
  const got = [];
  port1.onmessage = event => got.push(event.data);
  // Only Connect's window may hand it one.
  const data = { v: V, id: 0, kind: 'event', type: 'connect', plugin: { id: 'obsidian', client: 'client.js' }, host: { name: 'CodeMie Connect' }, theme: 'dark', where: { view: '', section: '', route: '' }, storage: {} };
  t.shim.onWindowMessage({ source: { name: 'another frame' }, data, ports: [port2] });
  await settle(20);
  assert.deepEqual(got, []);
  t.shim.onWindowMessage({ source: t.fw.parent, data, ports: [port2] });
  await assert.rejects(pending, /try again/);
  await settle(30);
  assert.ok(got.some(m => m.kind === 'event' && m.type === 'ready'), 'told the window it is ready');
  assert.ok(got.some(m => m.kind === 'contribution' && m.activities[0].id === 'knowledge'), 'and what it adds');
  assert.equal(t.fw.doc.documentElement.attrs['data-theme'], 'dark');
  port1.close();
});

test('go_keeps_replace_and_theme_sets_data_theme', async () => {
  const t = await connected(ctx => { ctx.activities.add({ id: 'knowledge', label: 'K', render: () => '' }); }, { theme: 'dark' });
  assert.equal(t.fw.doc.documentElement.attrs['data-theme'], 'dark');
  t.send({ kind: 'event', type: 'theme', theme: 'light' });
  await settle(20);
  assert.equal(t.fw.doc.documentElement.attrs['data-theme'], 'light');
  t.ctx.go('#obsidian:knowledge/v/health', { replace: true });
  t.ctx.go('#obsidian:knowledge/v/home');
  await settle(20);
  assert.deepEqual(t.events().filter(e => e.type === 'go'), [
    { type: 'go', hash: '#obsidian:knowledge/v/health', replace: true },
    { type: 'go', hash: '#obsidian:knowledge/v/home', replace: false },
  ]);
  // The window's side passes `replace` on, for the frame on screen.
  const w = await helloLoaded();
  w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: '' });
  await settle(20);
  w.shim.ctx.go('home/x', { replace: true });
  w.shim.ctx.go('home/y');
  await settle(30);
  assert.deepEqual(w.events.go, ['#/p/hello/home/x', '#/p/hello/home/y']);
  assert.deepEqual(w.events.goOpts, [{ replace: true }, { replace: false }]);
  assert.equal(checkFromFrame({ v: V, id: 0, kind: 'event', type: 'go', hash: 'x', replace: 'yes' }), null);
  assert.ok(checkFromFrame({ v: V, id: 0, kind: 'event', type: 'go', hash: 'x', replace: true }));
  assert.ok(checkFromFrame({ v: V, id: 0, kind: 'event', type: 'go', hash: 'x' }));
});

test('a_page_being_typed_in_is_left_alone_and_its_badge_reaches_the_window', async () => {
  let editing = true;
  let count = 3;
  const t = await connected(ctx => {
    ctx.activities.add({ id: 'knowledge', label: 'K', render: () => `<p>${count}</p>`, editing: () => editing, badge: () => count });
  });
  t.show('');
  await settle(30);
  assert.equal(t.fw.els['cx-main'].innerHTML, '', 'held while editing()');
  editing = false;
  t.ctx.render();
  await settle(30);
  assert.equal(t.fw.els['cx-main'].innerHTML, '<p>3</p>');
  const last = () => t.got.filter(m => m.kind === 'contribution').at(-1);
  assert.deepEqual(last().activities, [{ id: 'knowledge', label: 'K', badge: '3' }]);
  count = 150;
  t.ctx.render();
  await settle(30);
  assert.equal(last().activities[0].badge, '99+');
  assert.ok(checkFromFrame(last()), 'the window takes it');
});

test('reveal_and_dropped_files_reach_only_the_page_on_screen', async () => {
  const w = await helloLoaded();
  const dropped = [];
  w.shim.ctx.onFileDrop(files => dropped.push(files));
  // Not on screen: no reveal, no files.
  await assert.rejects(w.shim.ctx.system.reveal('/v', 'a.md'), /page on screen/);
  assert.equal(w.host.dropFiles('hello', [{ file: 'h1', name: 'a.pdf', size: 3 }]), false);
  w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: '' });
  await settle(20);
  const answer = await w.shim.ctx.system.reveal('/Users/taylor/Vault', 'notes/a.md');
  assert.ok(answer);
  const asked = w.calls.filter(([cmd, a]) => cmd === 'plugins_request' && a.op === 'frame_reveal');
  assert.deepEqual(asked.at(-1)[1].data, { id: 'hello', root: '/Users/taylor/Vault', path: 'notes/a.md' }, 'the id is the frame’s own');
  // Only on the user's click.
  w.fw.win.navigator.userActivation.isActive = false;
  await assert.rejects(w.shim.ctx.system.reveal('/v', ''), /your click/);
  w.fw.win.navigator.userActivation.isActive = true;
  // Dropped while its page shows: the handles, nothing else.
  assert.equal(w.host.dropFiles('hello', [{ file: 'h1', name: 'Brief.pdf', size: 12, path: '/Users/taylor/Brief.pdf' }]), true);
  await settle(20);
  assert.deepEqual(dropped, [[{ file: 'h1', name: 'Brief.pdf', size: 12 }]]);
  // The schema keeps the window from sending anything else.
  assert.equal(checkFromWindow({ v: V, id: 0, kind: 'event', type: 'files', files: [{ file: 'h', name: 'x', size: 1, path: '/x' }] }), null);
  assert.equal(checkFromFrame({ v: V, id: 3, kind: 'call', method: 'reveal', root: '', path: 'x' }), null);
  // A Settings section of the same plugin isn't a page files are dropped on.
  w.host.show({ id: 'hello', view: 'section', section: 'main' });
  await settle(20);
  assert.equal(w.host.dropFiles('hello', [{ file: 'h2', name: 'b', size: 1 }]), false);
});

test('what_a_frame_does_on_a_click_there_it_does_only_where_somebody_could_click', async () => {
  const w = await helloLoaded();
  const { ctx } = w.shim;
  const event = more => w.shim.state.port.postMessage({ v: V, id: 0, kind: 'event', ...more });
  /** What came of a try at each: a link, the clipboard, the Finder, a skill, a session, dropped files. */
  const tries = async () => {
    const [opens, copies, calls] = [w.events.opens.length, w.events.copies.length, w.calls.length];
    event({ type: 'open', url: 'https://example.com/' });
    event({ type: 'copy', text: 'x' });
    const refused = [];
    for (const ask of [() => ctx.system.reveal('/v', 'a.md'), () => ctx.claude.installSkill('twin-me', 'x')]) await ask().catch(e => refused.push(e.code));
    await ctx.claude.session({ folder: '/v' });
    await settle(30);
    return {
      links: w.events.opens.length - opens, copies: w.events.copies.length - copies, refused,
      asked: w.calls.slice(calls).map(([, a]) => a.op), files: w.host.dropFiles('hello', [{ file: 'h1', name: 'a.pdf', size: 3 }]),
    };
  };
  w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: '' });
  await settle(20);
  assert.deepEqual(await tries(), { links: 1, copies: 1, refused: ['cancelled'], asked: ['frame_reveal', 'frame_skill_check', 'frame_session'], files: true });
  w.doc.slot.at = [0, 400];
  w.host.place();
  w.events.notices.length = 0;
  assert.deepEqual(await tries(), { links: 0, copies: 0, refused: ['permission', 'permission'], asked: [], files: false });
  assert.deepEqual(w.events.notices, ['Only the page on screen can do that.']);
  // The user is on its page all the same: it says how something ended, and leads from one of its pages to another.
  const says = async words => {
    ctx.ui.notice(words);
    ctx.go('home', { replace: true });
    await settle(30);
    assert.equal(w.events.notices.at(-1), words);
    assert.equal(w.events.go.pop(), '#/p/hello/home');
  };
  await says('Signed out.');
  // Nor could anybody click there under a dialog of Connect's, or its setup sheet.
  w.doc.slot.at = [0, 0];
  w.host.place();
  w.host.cover(dialogOver(w));
  w.events.notices.length = 0;
  assert.deepEqual(await tries(), { links: 0, copies: 0, refused: ['busy', 'busy'], asked: [], files: false });
  assert.deepEqual(w.events.notices, ['Something of Connect’s is open over this page. Close it, then try again.']);
  await assert.rejects(ctx.claude.installSkill('twin-me', 'x'), /^Error: Connect couldn’t ask you about \/twin-me: another question is open\. Answer it, then try again\.$/);
  await says('Saved.');
  w.host.cover(null);
  assert.deepEqual(await tries(), { links: 1, copies: 1, refused: ['cancelled'], asked: ['frame_reveal', 'frame_skill_check', 'frame_session'], files: true });
});

test('files_handed_to_the_page_go_with_a_call_by_their_ids', async () => {
  const w = await helloLoaded();
  await w.shim.ctx.call('source_add', { kind: 'files' }, { files: [{ file: 'h1', name: 'a.pdf', size: 1 }, 'h2'] });
  await w.shim.ctx.call('greet', {});
  const sent = w.calls.filter(([cmd]) => cmd === 'plugin_call').map(([, a]) => a);
  assert.deepEqual(sent.at(-2), { id: 'hello', command: 'source_add', args: { kind: 'files' }, files: ['h1', 'h2'] });
  assert.deepEqual(sent.at(-1), { id: 'hello', command: 'greet', args: {} }, 'no files: none sent');
  assert.equal(checkFromFrame({ v: V, id: 9, kind: 'call', method: 'command', command: 'x', args: {}, files: [{ file: 'h1' }] }), null);
});

test('a_claude_code_session_is_asked_for_only_by_the_page_on_screen_on_a_click', async () => {
  const w = await helloLoaded();
  const sessions = () => w.calls.filter(([cmd, a]) => cmd === 'plugins_request' && a.op === 'frame_session').map(([, a]) => a.data);
  // Not on screen: told as a notice, nothing reaches native.
  assert.equal(await w.shim.ctx.claude.session({ folder: '/Users/taylor/Vault' }), null);
  assert.deepEqual(sessions(), []);
  w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: '' });
  await settle(20);
  await w.shim.ctx.claude.session({ folder: '/Users/taylor/Vault', profile: 'codemie:prod', mode: 'yolo' });
  assert.deepEqual(sessions(), [{ id: 'hello', folder: '/Users/taylor/Vault', path: '', mode: '', profile: 'codemie:prod' }]);
  w.fw.win.navigator.userActivation.isActive = false;
  assert.throws(() => w.shim.ctx.claude.session({ folder: '/v' }), /your click/);
  w.fw.win.navigator.userActivation.isActive = true;
  assert.equal(checkFromFrame({ v: V, id: 4, kind: 'call', method: 'session', folder: '/v', path: '', mode: 'admin', profile: '' }), null);
});

test('a_skill_is_added_only_after_connects_own_confirmation', async () => {
  const asked = [];
  let yes = true;
  const calls = [];
  const fw = frameWindow();
  // The wired window with a confirmation of its own.
  const w = wired({
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'plugins_request' && args.op === 'frame_skill_check') return { name: args.data.name, description: 'My twin', path: `~/.claude/skills/${args.data.name}/SKILL.md`, replaces: false };
      if (cmd === 'plugins_request' && args.op === 'frame_skill_install') return { installed: true };
      if (cmd === 'plugins_request' && args.op === 'frame_skill_remove') return { removed: true };
      if (cmd === 'plugins_request') return { items: {} };
      return null;
    },
    confirmSkill: async details => { asked.push(details); return yes; },
  });
  assert.ok(fw);
  w.host.sync([HELLO_INSTALLED]);
  w.frames[0].load();
  await settle(60);
  const ctx = w.shim.ctx;
  // Not on screen: refused before anything is checked.
  await assert.rejects(ctx.claude.installSkill('twin-me', '---\nname: twin-me\n---\n'), /page on screen/);
  w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: '' });
  await settle(20);
  assert.deepEqual(await ctx.claude.installSkill('twin-me', '---\nname: twin-me\n---\n'), { installed: true });
  assert.deepEqual(asked[0], { op: 'install', plugin: 'Hello', name: 'twin-me', description: 'My twin', path: '~/.claude/skills/twin-me/SKILL.md', replaces: false });
  const ops = () => calls.filter(([cmd]) => cmd === 'plugins_request').map(([, a]) => a.op).filter(op => op.startsWith('frame_skill'));
  assert.deepEqual(ops(), ['frame_skill_check', 'frame_skill_install']);
  // The user says no: nothing is written.
  yes = false;
  await assert.rejects(ctx.claude.installSkill('twin-me', 'x'), /You chose not to add \/twin-me/);
  await assert.rejects(ctx.claude.removeSkill('twin-me'), /You chose to keep/);
  assert.deepEqual(ops(), ['frame_skill_check', 'frame_skill_install', 'frame_skill_check']);
  // Nobody was asked, because another question is open: that is no answer of the user's.
  yes = null;
  for (const ask of [() => ctx.claude.installSkill('twin-me', 'x'), () => ctx.claude.removeSkill('twin-me')]) {
    await assert.rejects(ask(), e => e.code === 'busy' && e.message === 'Connect couldn’t ask you about /twin-me: another question is open. Answer it, then try again.');
  }
  assert.equal(ops().includes('frame_skill_remove'), false);
  yes = true;
  assert.deepEqual(await ctx.claude.removeSkill('twin-me'), { removed: true });
  // Only on the user's click, in Echo's words; never a name that isn't a skill's.
  w.fw.win.navigator.userActivation.isActive = false;
  await assert.rejects(ctx.claude.installSkill('twin-me', 'x'), /only on your click/);
  w.fw.win.navigator.userActivation.isActive = true;
  assert.equal(checkFromFrame({ v: V, id: 5, kind: 'call', method: 'skill', op: 'install', name: '../x', md: '' }), null);
});

const CALL = { name: '2026-11-04_160426-sync', stamp: '2026-11-04_160426', title: 'Sync', started_at: '2026-11-04T16:00:00Z', notes: true, profile: null, memo: false, threads: [], client: null };

test('a_slots_html_becomes_one_line_of_text', () => {
  assert.equal(textOf('<span class="kn-rel"><button title="a>b"><svg><path d="M1"/></svg> Minutes → Work &amp; co ▾</button></span>'), 'Minutes → Work & co ▾');
  assert.equal(textOf('<p class="kn-then"><svg></svg><span>Then saved to <b>Work</b>, with a row.</span></p>'), 'Then saved to Work, with a row.');
  assert.equal(textOf('<script>alert(1)</script><style>p{}</style>ok &#x2192; &#8599; &bogus;'), 'ok → ↗ &bogus;');
  assert.equal(textOf(null), '');
  assert.equal(textOf('x'.repeat(400)).length, 300);
});

test('call_slots_reach_the_window_as_text_and_a_chosen_item_runs_in_the_frame', async () => {
  const seen = { after: [], runs: [] };
  const t = await connected(ctx => {
    ctx.slots.add('call.header', { id: 'chip', render: c => `<button class="kn-chip">${ctx.ui.esc(c.title)} → <b>Work</b> ▾</button>`, after: (box, c) => seen.after.push([box.innerHTML, c.name]) });
    for (const id of ['open', 'save']) {
      ctx.slots.add('call.menu', { label: () => (id === 'open' ? 'Open in Work' : 'Save to Knowledge…'), when: tt => tt.kind === 'call' && (id === 'save' || tt.call.notes), run: tt => seen.runs.push([id, tt]) });
    }
    ctx.slots.add('call.menu', { label: 'Broken', when: () => { throw new Error('when broke'); }, run: () => {} });
    ctx.slots.add('call.minutes', { id: 'then', label: 'Knowledge', render: () => '<p>Then saved to <b>Work</b>.</p>' });
  });
  const slots = () => t.events().filter(m => m.type === 'slots');
  assert.equal(slots().length, 1, 'no meeting yet: empty slots, once');
  assert.deepEqual(slots()[0], { type: 'slots', call: '', header: [], menu: [], minutes: [] });
  t.send({ kind: 'event', type: 'call', call: CALL, where: { view: 'calls', section: '', route: '' } });
  await settle(20);
  assert.deepEqual(t.ctx.where(), { view: 'calls', section: '', route: '' });
  assert.deepEqual(slots().at(-1), { type: 'slots', call: CALL.name, header: ['Sync → Work'], menu: ['Open in Work', 'Save to Knowledge…'], minutes: ['Then saved to Work.'] });
  assert.deepEqual(seen.after.at(-1), ['<button class="kn-chip">Sync → <b>Work</b> ▾</button>', CALL.name], 'after() gets a box with its HTML');
  assert.ok(t.events().some(m => m.type === 'error' && /when broke/.test(m.message)), 'a broken item is told, the rest drawn');
  // Drawn again with nothing new: not sent again.
  const before = slots().length;
  t.ctx.render();
  await settle(20);
  assert.equal(slots().length, before);
  // The user chose the second ⋯ item the window listed: it runs here, with Echo's `t`.
  t.send({ kind: 'event', type: 'slot', slot: 'call.menu', index: 1 });
  await settle(20);
  assert.deepEqual(seen.runs, [['save', { kind: 'call', call: CALL }]]);
  // A meeting without notes: the item that needs them goes.
  t.send({ kind: 'event', type: 'call', call: { ...CALL, notes: false }, where: { view: 'calls', section: '', route: '' } });
  await settle(20);
  assert.deepEqual(slots().at(-1).menu, ['Save to Knowledge…']);
  t.send({ kind: 'event', type: 'slot', slot: 'call.menu', index: 0 });
  await settle(20);
  assert.equal(seen.runs.at(-1)[0], 'save', 'the index is of the items listed now');
  // No meeting: empty again; a stale index runs nothing.
  t.send({ kind: 'event', type: 'call', call: null, where: { view: 'meetings', section: '', route: '' } });
  await settle(20);
  assert.deepEqual(slots().at(-1), { type: 'slots', call: '', header: [], menu: [], minutes: [] });
  t.send({ kind: 'event', type: 'slot', slot: 'call.menu', index: 0 });
  await settle(20);
  assert.equal(seen.runs.length, 2);
  // A sheet tells the window it opened and closed.
  t.ctx.ui.sheet('<p>Save</p>', { label: 'Save the minutes to Knowledge' });
  t.ctx.ui.closeSheet();
  await settle(20);
  assert.deepEqual(t.events().filter(m => m.type === 'sheet'), [{ type: 'sheet', open: true }, { type: 'sheet', open: false }]);
});

test('the_window_tells_frames_the_meeting_shows_their_slots_and_lays_a_sheet_over_itself', async () => {
  const w = await helloLoaded();
  const runs = [];
  w.shim.ctx.slots.add('call.header', { id: 'chip', render: c => `<b>${c.title}</b> chip` });
  w.shim.ctx.slots.add('call.menu', { label: 'Save to Hello…', run: tt => runs.push(tt.call.name) });
  w.host.setCall(CALL);
  await settle(30);
  assert.deepEqual(w.shim.state.call, CALL);
  assert.deepEqual(w.shim.ctx.where(), { view: 'calls', section: '', route: '' }, 'a meeting\'s page is Echo\'s call page');
  assert.deepEqual(w.host.callSlots(), [{ plugin: 'hello', pluginName: 'Hello', call: CALL.name, header: ['Sync chip'], menu: ['Save to Hello…'], minutes: [] }]);
  assert.ok(w.events.slots >= 1);
  // The same meeting again tells nobody; the user's choice runs in the frame.
  const told = w.events.slots;
  w.host.setCall({ ...CALL });
  await settle(20);
  assert.equal(w.events.slots, told);
  w.host.runSlot('hello', 0);
  w.host.runSlot('hello', 5);
  w.host.runSlot('nobody', 0);
  await settle(20);
  assert.deepEqual(runs, [CALL.name]);
  // Its page isn't on screen: no reveal; once it shows a sheet, the frame covers the window and may.
  await assert.rejects(w.shim.ctx.system.reveal('/v', 'a.md'), /page on screen/);
  w.shim.ctx.ui.sheet('<p>Save the minutes</p>', { label: 'Save' });
  await settle(20);
  assert.equal(w.el.hidden, false);
  assert.equal(w.el.className, 'ws-plugin-frame ws-plugin-sheet');
  assert.deepEqual([w.el.style.left, w.el.style.top, w.el.style.width, w.el.style.height], ['0px', '0px', '100%', '100%']);
  assert.ok(await w.shim.ctx.system.reveal('/v', 'a.md'));
  // An Echo link to a call opens that meeting; any other link is asked about as before.
  w.shim.ctx.ui.sheet('<p>x</p>');
  w.fw.win.open('echo://call/2026-11-04_160426-sync');
  w.fw.win.open('echo://call/..%2F..%2Fetc');
  await settle(20);
  assert.deepEqual(w.events.calls, [['2026-11-04_160426-sync', 'hello']]);
  w.shim.ctx.ui.closeSheet();
  await settle(20);
  assert.equal(w.el.hidden, true);
  assert.equal(w.el.className, 'ws-plugin-frame');
  w.fw.win.open('echo://call/x');
  await settle(20);
  assert.equal(w.events.calls.length, 1, 'not from a page that isn\'t on screen');
  // Another meeting: the old slots go until the frame draws the new ones; none at all clears them.
  w.host.setCall(null);
  await settle(20);
  assert.deepEqual(w.host.callSlots(), []);
  assert.equal(w.shim.state.call, null);
});

test('the_schema_takes_a_call_its_slots_and_a_sheet_only_as_named', () => {
  const where = { view: 'calls', section: '', route: '' };
  const ok = m => checkFromWindow({ v: V, id: 0, kind: 'event', ...m });
  assert.ok(ok({ type: 'call', call: CALL, where }));
  assert.ok(ok({ type: 'call', call: null, where }));
  assert.equal(ok({ type: 'call', call: { ...CALL, name: '../x' }, where }), null, 'a folder\'s own name only');
  assert.equal(ok({ type: 'call', call: { ...CALL, extra: 1 }, where }), null);
  const { client: _, ...noClient } = CALL;
  assert.equal(ok({ type: 'call', call: noClient, where }), null);
  assert.equal(ok({ type: 'call', call: { ...CALL, notes: 'yes' }, where }), null);
  assert.ok(ok({ type: 'slot', slot: 'call.menu', index: 0 }));
  assert.equal(ok({ type: 'slot', slot: 'call.header', index: 0 }), null);
  assert.equal(ok({ type: 'slot', slot: 'call.menu', index: 99 }), null);
  const fromFrame = m => checkFromFrame({ v: V, id: 0, kind: 'event', ...m });
  assert.ok(fromFrame({ type: 'slots', call: 'x', header: ['a'], menu: [], minutes: [] }));
  assert.equal(fromFrame({ type: 'slots', call: 'x', header: Array(9).fill('a'), menu: [], minutes: [] }), null);
  assert.equal(fromFrame({ type: 'slots', call: 'x', header: ['<b>' + 'a'.repeat(300)], menu: [], minutes: [] }), null);
  assert.equal(fromFrame({ type: 'slots', call: 'x', header: [' '], menu: [], minutes: [] }), null);
  assert.ok(fromFrame({ type: 'sheet', open: true }));
  assert.equal(fromFrame({ type: 'sheet', open: 1 }), null);
  assert.equal(callLink('echo://call/2026-11-04_160426-sync'), '2026-11-04_160426-sync');
  for (const bad of ['echo://call/', 'echo://call/a/b', 'echo://call/a%2Fb', 'echo://call/..', 'https://call/x', 'echo://thread/x']) assert.equal(callLink(bad), null, bad);
});

test('the_frames_refusals_match_the_regexes_knowledge_reads_them_by', async () => {
  const { ctx, fw } = await connected(() => {});
  fw.win.navigator.userActivation.isActive = false;
  // Knowledge's KN_CLICK_GONE: the click was spent before Connect could ask.
  await assert.rejects(ctx.claude.installSkill('twin-vault', '---\nname: twin-vault\n---\n'), /only on your click/);
  await assert.rejects(ctx.claude.removeSkill('twin-vault'), /only on your click/);
  assert.throws(() => ctx.claude.session({ folder: '/v' }), /only on your click/);
  await assert.rejects(ctx.system.reveal('/v', 'a.md'), /only on your click/);
});

test('echo_in_a_plugins_own_words_reads_connect_and_a_users_notes_stay_as_written', () => {
  // The host's name in Echo's plugins: Connect; Claude Code opens in Connect's terminal, as in Echo's panel.
  assert.equal(hostWords("Claude Code opens in Echo's panel with this vault"), "Claude Code opens in Connect's terminal with this vault");
  assert.equal(hostWords('Run it in Echo’s terminal'), 'Run it in Connect’s terminal');
  assert.equal(hostWords('What Echo read; Echo’s index'), 'What Connect read; Connect’s index');
  assert.equal(hostWords('Echoes and echo stay'), 'Echoes and echo stay');
  const table = renameTable([
    'Each vault is a folder of Markdown you own; Echo changes nothing in it until you save something.',
    "Claude Code opens in Echo's panel with this vault as its project — its",
    'Edited in Echo',
    'New in Echo',
    'From Echo',
    "from Echo's people",
    'What Echo read',
    'Echo',
    'not about Echo at all, no phrase',
    42,
  ]);
  assert.equal(renameHost('Edited in Echo', table), 'Edited in Connect');
  assert.equal(renameHost('New in Echo', table), 'New in Connect');
  assert.equal(renameHost('From Echo', table), 'From Connect');
  assert.equal(renameHost("3 person pages from Echo's people", table), "3 person pages from Connect's people");
  // A phrase of the plugin's own, inside a longer text: changed there only.
  assert.equal(
    renameHost('Each vault is a folder of Markdown you own; Echo changes nothing in it until you save something.', table),
    'Each vault is a folder of Markdown you own; Connect changes nothing in it until you save something.',
  );
  assert.equal(renameHost("✦ Claude Code opens in Echo's panel with this vault as its project — its CLAUDE.md", table),
    "✦ Claude Code opens in Connect's terminal with this vault as its project — its CLAUDE.md");
  // White space as the page lays it out.
  assert.equal(renameHost('  What  Echo\n read ', table), ' What Connect read ');
  // A short phrase only as the whole text; Echo in a user's own words, never.
  assert.equal(renameHost('Echo', table), 'Connect');
  assert.equal(renameHost('  Echo ', table), '  Connect ');
  assert.equal(renameHost('Echo is our client app', table), 'Echo is our client app');
  assert.equal(renameHost('Notes on Echo and Atlas', table), 'Notes on Echo and Atlas');
  assert.equal(renameHost('no host here', table), 'no host here');
  assert.equal(renameHost('What Echo read', []), 'What Echo read', 'no phrases, no change');
  // The window hands the phrases over with the plugin; anything else is refused.
  const connect = phrases => ({ v: V, id: 0, kind: 'event', type: 'connect', plugin: { id: 'kn', phrases }, host: {}, theme: 'dark', where: { view: '', section: '', route: '' }, storage: {} });
  assert.ok(checkFromWindow(connect(['What Echo read'])));
  assert.ok(checkFromWindow(connect(undefined)));
  assert.equal(checkFromWindow(connect('What Echo read')), null);
  assert.equal(checkFromWindow(connect([7])), null);
  assert.equal(checkFromWindow(connect(['x'.repeat(401)])), null);
  // What Rust answers for a package (`host_phrases`, plugins-host-phrases.json) is what it renames by.
  const answer = JSON.parse(readFileSync(new URL('./fixtures/contract/plugins-host-phrases.json', import.meta.url), 'utf8'));
  assert.ok(checkFromWindow(connect(answer.phrases)));
  const fromRust = renameTable(answer.phrases);
  assert.equal(renameHost('Echo posts your standup when the meeting ends', fromRust), 'Connect posts your standup when the meeting ends');
  assert.equal(renameHost("Ask in Echo's panel", fromRust), "Ask in Connect's terminal");
});

test('plugin_bridge_renders_thread_profile_slot_inside_sandboxed_frame', async () => {
  const afterSeen = [];
  let loadedVal = 'loading';
  const t = await connected(ctx => {
    ctx.slots.add('thread.profile', {
      id: 'projects',
      label: 'Old label',
      render: () => 'old',
    });
    // Duplicate id replaces earlier registration.
    ctx.slots.add('thread.profile', {
      id: 'projects',
      label: 'Project scope',
      render: thread => `<div class="picker">Scope ${thread.id} (${thread.name}) client=${String(thread.client)} state=${loadedVal}</div>`,
      after: (_box, thread) => {
        afterSeen.push({ id: thread.id, client: thread.client });
        loadedVal = 'ready';
        // Calling ctx.render() inside after() must re-render HTML WITHOUT re-invoking after() in a loop!
        ctx.render();
      },
    });
    ctx.slots.add('thread.profile', {
      id: 'broken',
      label: 'Broken slot',
      render: () => { throw new Error('boom-slot'); },
    });
  }, { id: 'scoped' });

  const contrib = t.got.filter(m => m.kind === 'contribution').at(-1);
  assert.ok(contrib, 'emits contribution with threadProfiles');
  assert.ok(checkFromFrame(contrib), 'window schema accepts threadProfiles contribution');
  assert.deepEqual(contrib.threadProfiles, [
    { id: 'projects', label: 'Project scope' },
    { id: 'broken', label: 'Broken slot' },
  ]);

  const showMsg = {
    v: V,
    id: 0,
    kind: 'event',
    type: 'show',
    target: { view: 'thread-profile', thread: { id: 'scope-alpha-123', name: 'Alpha' } },
    where: { view: 'boards', section: '', route: 'alpha' },
  };
  assert.ok(checkFromWindow(showMsg), 'frame schema accepts thread-profile show target');
  t.send(showMsg);
  await settle(40);

  assert.match(t.fw.els['cx-main'].innerHTML, /Scope scope-alpha-123 \(Alpha\) client=null state=ready/);
  assert.match(t.fw.els['cx-main'].innerHTML, /boom-slot/);
  assert.deepEqual(afterSeen, [{ id: 'scope-alpha-123', client: null }]);

  // Switching to a different scope id runs after() once for the new scope.
  t.send({
    ...showMsg,
    target: { view: 'thread-profile', thread: { id: 'scope-beta-456', name: 'Beta' } },
  });
  await settle(40);
  assert.equal(afterSeen.length, 2);
  assert.deepEqual(afterSeen[1], { id: 'scope-beta-456', client: null });
});

test('thread_profile_scope_switch_keys_slot_wrapper_by_scope_and_re_reports_same_height', async () => {
  const t = await connected(ctx => {
    ctx.slots.add('thread.profile', {
      id: 'projects',
      label: 'Project scope',
      render: () => '<button type="button" class="save-btn">Save</button>',
    });
  }, { id: 'scoped2' });

  t.fw.els['cx-root'].getBoundingClientRect = () => ({ height: 180 });
  const showFor = (id, name) => ({
    v: V,
    id: 0,
    kind: 'event',
    type: 'show',
    target: { view: 'thread-profile', thread: { id, name } },
    where: { view: 'boards', section: '', route: id },
  });

  t.send(showFor('scope-one-111', 'One'));
  await settle(40);
  assert.match(t.fw.els['cx-main'].innerHTML, /id="cx-thread-slot-projects-scope-one-111"/);
  const heightsAfterOne = t.got.filter(m => m.kind === 'event' && m.type === 'height').length;
  assert.ok(heightsAfterOne >= 1);

  // Switch directly to a second scope with the exact same natural height (180 px):
  // 1) T-21: height must be reported again because host.js resets rec.height = 0 on scope switch.
  // 2) T-14: slot wrapper carries the new scope id so domPatch replaces it instead of reusing old listeners.
  t.send(showFor('scope-two-222', 'Two'));
  await settle(40);
  assert.match(t.fw.els['cx-main'].innerHTML, /id="cx-thread-slot-projects-scope-two-222"/);
  const heightsAfterTwo = t.got.filter(m => m.kind === 'event' && m.type === 'height').length;
  assert.ok(heightsAfterTwo > heightsAfterOne, 'same height must be re-reported after scope switch');

  // R2-11: renaming the open scope (same id, new name) also re-reports its height.
  t.send(showFor('scope-two-222', 'Two Renamed'));
  await settle(40);
  const heightsAfterRename = t.got.filter(m => m.kind === 'event' && m.type === 'height').length;
  assert.ok(heightsAfterRename > heightsAfterTwo, 'same height must be re-reported after scope rename');
});

/** The `hello` frame over a Rust that answers `ctx.codemie` with `codemie(op, data)`. */
async function codemieLoaded({ codemie = async () => ({ value: 1 }), codemieDialogs } = {}) {
  const asked = [];
  const w = wired({
    codemieDialogs,
    invoke: async (cmd, { op, data }) => {
      if (!op?.startsWith('frame_codemie')) return { items: {} };
      if (op === 'frame_codemie_start') return null;
      asked.push([op, data]);
      return codemie(op, data);
    },
  });
  w.host.sync([HELLO_INSTALLED]);
  w.frames[0].load();
  await settle(60);
  return Object.assign(w, { asked });
}

test('a_codemie_call_goes_out_with_the_frames_id_and_whether_it_is_on_screen', async () => {
  const w = await codemieLoaded({ codemie: async (op, data) => ({ value: data.onScreen }) });
  assert.equal(await w.shim.ctx.codemie.call('account.get', { id: 'other' }), false);
  assert.deepEqual(w.asked, [['frame_codemie', { id: 'hello', op: 'account.get', args: { id: 'other' }, onScreen: false }]]);
  w.host.show({ id: 'hello', view: 'activity', activity: 'hello' });
  assert.equal(await w.shim.ctx.codemie.call('account.get'), true);
  assert.deepEqual(w.asked[1][1].args, {});
  w.host.show(null);
  assert.equal(await w.shim.ctx.codemie.call('account.get'), false);
});

test('a_frame_that_nobody_sees_is_not_on_screen_for_codemie', async () => {
  const w = await codemieLoaded({ codemie: async (op, data) => ({ value: data.onScreen }) });
  const { slot } = w.doc;
  const onScreen = () => w.shim.ctx.codemie.call('account.get');
  for (const what of [{ view: 'card' }, { view: 'section', section: 'main' }, { view: 'activity', activity: 'hello', route: '' }]) {
    w.host.show({ id: 'hello', ...what });
    assert.equal(await onScreen(), true, `${what.view}: at once`);
    // Scrolled by the user, the frame follows with the next picture.
    for (const [at, seen] of [[[0, -119], true], [[0, -120], false], [[0, 399], true], [[0, 400], false], [[-600, 0], false], [[600, 0], false], [[599, 0], true], [[0, 0], true]]) {
      slot.at = at;
      w.doc.dispatchEvent(new Event('scroll'));
      await settle(20);
      assert.equal(await onScreen(), seen, `${what.view}: at ${at}`);
    }
    // The window draws no place for it, and draws one again.
    w.doc.slot = null;
    w.host.place();
    assert.equal(await onScreen(), false, `${what.view}: no place`);
    w.doc.slot = slot;
    w.host.place();
    assert.equal(await onScreen(), true, `${what.view}: drawn again`);
  }
  // The terminal takes the whole page.
  slot.size = [600, 0];
  w.host.place();
  assert.equal(await onScreen(), false);
  slot.size = [600, 120];
  w.host.place();
  assert.equal(await onScreen(), true);
  // A sheet the user asked for lies over the window, wherever the plugin's card is.
  slot.at = [0, 400];
  w.host.show(null);
  w.host.runPalette('hello', 0);
  w.shim.ctx.ui.sheet('<p>x</p>', { label: 'X' });
  await settle(20);
  assert.equal(await onScreen(), true);
});

test('a_codemie_call_that_needs_the_page_waits_while_something_of_connects_lies_over_it', async () => {
  const w = await codemieLoaded({ codemie: async (op, data) => ({ value: data.onScreen }) });
  const { slot } = w.doc;
  const page = () => w.host.show({ id: 'hello', view: 'activity', activity: 'hello', route: '' });
  const sent = () => w.asked.splice(0).map(([, d]) => [d.op, d.onScreen]);
  /** Calls `op`; what came of it is in `it.value` or `it.code` by then. */
  const call = async op => {
    const it = {};
    w.shim.ctx.codemie.call(op).then(value => { it.value = value; }, e => { it.code = e.code; });
    await settle(20);
    return it;
  };
  page();
  w.host.cover(dialogOver(w));
  const first = await call('chat.send');
  const second = await call('chat.rename');
  assert.deepEqual([first, second, sent()], [{}, {}, []], 'nobody could have asked for them');
  // What only reads goes on, and an answer comes in under a dialog as well.
  assert.deepEqual([(await call('chat.next')).value, sent()], [false, [['chat.next', false]]]);
  // Another one on top, and one under it: still covered.
  w.host.cover(dialogOver(w));
  await settle(20);
  assert.deepEqual(sent(), []);
  // One goes and another comes in the same moment.
  w.host.cover(null);
  w.host.cover(dialogOver(w));
  await settle(20);
  assert.deepEqual(sent(), []);
  w.host.cover(null);
  await settle(20);
  assert.deepEqual([first.value, second.value, sent()], [true, true, [['chat.send', true], ['chat.rename', true]]], 'in their order');
  // The user left the page meanwhile: Rust refuses it, and the page says so and keeps the text.
  for (const leave of [() => w.host.show(null), () => { slot.at = [0, 400]; w.host.place(); }]) {
    w.host.cover(dialogOver(w));
    const left = await call('chat.send');
    leave();
    w.host.cover(null);
    await settle(20);
    assert.deepEqual([left.value, sent()], [false, [['chat.send', false]]]);
    slot.at = [0, 0];
    page();
  }
  // Nobody sees the page anyway: that is no reason to wait.
  w.host.show(null);
  w.host.cover(dialogOver(w));
  assert.deepEqual([(await call('chat.send')).value, sent()], [false, [['chat.send', false]]]);
  // A sheet the user asked for lies under Connect's dialogs too; by itself it covers nothing.
  w.host.cover(null);
  w.host.runPalette('hello', 0);
  w.shim.ctx.ui.sheet('<p>x</p>', { label: 'X' });
  await settle(20);
  assert.equal((await call('chat.send')).value, true);
  w.host.cover(dialogOver(w));
  const under = await call('chat.send');
  assert.deepEqual(under, {});
  w.host.cover(null);
  await settle(20);
  assert.equal(under.value, true);
  // The page that waits goes, or loads again: its call is never made.
  sent();
  w.host.cover(dialogOver(w));
  await call('chat.send');
  w.frames[0].load();
  await settle(60);
  w.host.cover(null);
  await settle(20);
  assert.deepEqual(sent(), []);
});

test('a_palette_entry_that_starts_something_in_the_plugins_page_does_so', async () => {
  const w = await codemieLoaded({ codemie: async (op, data) => ({ value: data.onScreen }) });
  const { ctx } = w.shim;
  const got = [];
  ctx.palette.add({ label: 'New folder', run: async () => { ctx.go('home'); await settle(30); got.push(await ctx.codemie.call('chat.newFolder')); } });
  await settle(30);
  for (const over of [null, dialogOver(w)]) {
    w.host.show(null);
    w.host.cover(over);
    // After hello's own entry.
    w.host.runPalette('hello', 1);
    await settle(10);
    assert.equal(w.events.go.pop(), '#/p/hello/home');
    w.host.show({ id: 'hello', view: 'activity', activity: 'home', route: '' });
    await settle(60);
    if (over) assert.deepEqual(got, [], 'after the dialog');
    w.host.cover(null);
    await settle(20);
    assert.deepEqual(got.splice(0), [true]);
  }
});

test('the_questions_of_a_codemie_call_cover_the_page_and_go_on_and_the_call_after_them_waits_for_their_end', async () => {
  const log = [];
  let top = null;
  const w = await codemieLoaded({
    codemie: async (op, { op: name, token, choice, onScreen }) => {
      log.push(name ? `${name} ${onScreen}` : `${token} ${choice}`);
      if (name === 'account.signIn') return { confirm: { token: 'first', kind: 'sign_in', facts: {} } };
      if (token === 'first') return { confirm: { token: 'next', kind: 'identity', facts: {} } };
      return { value: 'done' };
    },
    // Connect's window: a dialog that has given its answer is gone a moment later.
    codemieDialogs: {
      open: async kind => {
        log.push(`asks ${kind}`);
        const mine = top = dialogOver(w);
        w.host.cover(mine);
        setTimeout(() => { if (top === mine) { log.push('gone'); w.host.cover(null); } }, 30);
        return true;
      },
    },
  });
  w.host.show({ id: 'hello', view: 'card' });
  const { codemie } = w.shim.ctx;
  assert.equal(await codemie.call('account.signIn'), 'done');
  assert.equal(await codemie.call('assistants.icon'), 'done');
  assert.deepEqual(log.filter(x => x !== 'gone'), ['account.signIn true', 'asks sign_in', 'first true', 'asks identity', 'next true', 'assistants.icon true']);
  assert.equal(log.at(-2), 'gone');
});

test('a_sheet_counts_for_codemie_only_when_the_user_asked_for_it', async () => {
  const w = await codemieLoaded({ codemie: async (op, data) => ({ value: data.onScreen }) });
  const onScreen = () => w.shim.ctx.codemie.call('account.get');
  const sheet = async () => { w.shim.ctx.ui.sheet('<p>x</p>', { label: 'X' }); await settle(20); };
  const close = async () => { w.shim.ctx.ui.closeSheet(); await settle(20); };
  // On its own: over the window, but not asked for.
  await sheet();
  assert.equal(w.frames[0].className, 'ws-plugin-frame ws-plugin-sheet');
  assert.equal(await onScreen(), false);
  await close();
  // From its ⌘K entry, and for as long as that sheet is open.
  w.host.runPalette('hello', 0);
  assert.equal(await onScreen(), false, 'the entry alone shows nothing');
  w.clock.now += 2900;
  await sheet();
  assert.equal(await onScreen(), true);
  w.clock.now += 60_000;
  assert.equal(await onScreen(), true);
  await sheet();
  assert.equal(await onScreen(), true, 'drawn again while open');
  await close();
  assert.equal(await onScreen(), false);
  await sheet();
  assert.equal(await onScreen(), false, 'another one, on its own');
  await close();
  // Too late after the entry.
  w.host.runPalette('hello', 0);
  w.clock.now += 3000;
  await sheet();
  assert.equal(await onScreen(), false);
  await close();
  // From a ⋯ item.
  w.shim.ctx.slots.add('call.menu', { label: 'Ask', run: () => {} });
  w.host.setCall(CALL);
  await settle(30);
  w.host.runSlot('hello', 0);
  await sheet();
  assert.equal(await onScreen(), true);
  // A page loaded afresh starts without it.
  w.frames[0].load();
  await settle(60);
  assert.equal(await onScreen(), false);
});

test('a_codemie_dialog_and_its_token_never_reach_the_frame', async () => {
  const opened = [];
  let choice = null;
  const w = await codemieLoaded({
    codemie: async (op, data) => {
      if (op === 'frame_codemie') return { confirm: { token: 'the-token', kind: 'sign_out', facts: { name: 'Mira Holt' } } };
      if (data.choice === null) throw { code: 'cancelled', message: 'Cancelled' };
      return { value: { state: 'out' } };
    },
    codemieDialogs: { open: async (kind, facts) => { opened.push([kind, facts]); return choice; } },
  });
  w.host.show({ id: 'hello', view: 'activity', activity: 'hello' });
  await settle(20);
  // Everything the window posts to this frame from now on.
  const heard = [];
  const port = w.shim.state.port;
  const listen = port.onmessage;
  port.onmessage = event => { heard.push(JSON.stringify(event.data)); listen(event); };
  await assert.rejects(w.shim.ctx.codemie.call('account.signOut'), { code: 'cancelled', message: 'Cancelled' });
  choice = true;
  w.clock.now += 2000;
  assert.deepEqual(await w.shim.ctx.codemie.call('account.signOut'), { state: 'out' });
  assert.deepEqual(opened, [['sign_out', { name: 'Mira Holt' }], ['sign_out', { name: 'Mira Holt' }]]);
  assert.equal(heard.length, 2);
  assert.ok(!heard.some(m => m.includes('the-token') || m.includes('Mira Holt')));
});

/** `codemieLoaded` with the page of `hello` on screen, and a Rust whose answer to each call comes only
 *  when `ask()`'s `answer()` is run, with the question `kind`; a no ends it. */
async function codemieAsking() {
  const late = [];
  const opened = [];
  const w = await codemieLoaded({
    codemie: async (op, data) => {
      if (op === 'frame_codemie') return new Promise(resolve => late.push(resolve));
      if (data.choice === null) throw { code: 'cancelled', message: 'Cancelled' };
      return { value: 'done' };
    },
    codemieDialogs: { open: async kind => { opened.push(kind); await w.answering?.(); return true; } },
  });
  const page = () => w.host.show({ id: 'hello', view: 'activity', activity: 'hello' });
  /** Runs `meanwhile` between the call and Rust's question, and gives what the frame heard. */
  const ask = async (kind, meanwhile = () => {}) => {
    const heard = w.shim.ctx.codemie.call('account.signOut').then(value => ({ value }), e => ({ code: e.code }));
    await settle(20);
    await meanwhile();
    late.shift()({ confirm: { token: `t-${kind}`, kind, facts: {} } });
    return heard;
  };
  page();
  return Object.assign(w, { opened, page, ask, answers: () => w.asked.filter(([op]) => op === 'frame_codemie_answer').map(([, d]) => [d.token, d.choice]) });
}

test('a_codemie_question_that_comes_after_its_page_was_left_is_a_no', async () => {
  const w = await codemieAsking();
  assert.deepEqual(await w.ask('stayed'), { value: 'done' });
  // To a page of Connect's, and to another plugin's.
  assert.deepEqual(await w.ask('left', () => w.host.show(null)), { code: 'cancelled' });
  w.host.sync([HELLO_INSTALLED, { ...HELLO_INSTALLED, id: 'other' }]);
  w.page();
  assert.deepEqual(await w.ask('other', () => w.host.show({ id: 'other', view: 'activity', activity: 'x' })), { code: 'cancelled' });
  assert.deepEqual(w.opened, ['stayed'], 'no dialog over another page');
  assert.deepEqual(w.answers(), [['t-stayed', true], ['t-left', null], ['t-other', null]], 'Rust has each token back');
  // Nobody said no, so the next question is asked at once; also after another page of its own, or a way back.
  w.page();
  assert.deepEqual(await w.ask('within', () => w.host.show({ id: 'hello', view: 'section', section: 'main' })), { value: 'done' });
  assert.deepEqual(await w.ask('back', () => { w.host.show(null); w.page(); }), { value: 'done' });
  assert.deepEqual(w.opened, ['stayed', 'within', 'back']);
});

test('a_codemie_question_from_a_card_that_was_scrolled_away_meanwhile_is_asked_and_answered', async () => {
  const w = await codemieAsking();
  w.host.show({ id: 'hello', view: 'card' });
  const scroll = y => async () => {
    w.doc.slot.at = [0, y];
    w.doc.dispatchEvent(new Event('scroll'));
    await settle(20);
    assert.equal(w.frames[0].hidden, y === 400);
  };
  // Sign out was pressed there: the user is still on that page, and waits for the question.
  assert.deepEqual(await w.ask('before', scroll(400)), { value: 'done' });
  await scroll(0)();
  // While Connect's dialog is open.
  w.answering = scroll(400);
  assert.deepEqual(await w.ask('while'), { value: 'done' });
  assert.deepEqual(w.answers(), [['t-before', true], ['t-while', true]]);
  // Scrolled away and then left.
  await scroll(0)();
  assert.deepEqual(await w.ask('left', async () => { await scroll(400)(); w.host.show(null); }), { code: 'cancelled' });
  assert.deepEqual(w.opened, ['before', 'while']);
});

test('a_codemie_question_of_a_sheet_the_user_asked_for_needs_that_sheet', async () => {
  const w = await codemieAsking();
  w.host.show(null);
  const sheet = async () => { w.host.runPalette('hello', 0); w.shim.ctx.ui.sheet('<p>x</p>', { label: 'X' }); await settle(20); };
  await sheet();
  assert.deepEqual(await w.ask('open'), { value: 'done' });
  assert.deepEqual(await w.ask('closed', async () => { w.shim.ctx.ui.closeSheet(); await settle(20); }), { code: 'cancelled' });
  assert.deepEqual(w.opened, ['open']);
});

test('a_codemie_question_for_a_page_that_loaded_again_is_a_no', async () => {
  const w = await codemieAsking();
  // The slot still shows the plugin, but it is another page now.
  w.ask('old', async () => { w.frames[0].load(); await settle(60); });
  await settle(120);
  assert.deepEqual([w.opened, w.answers()], [[], [['t-old', null]]]);
  assert.deepEqual(await w.ask('new'), { value: 'done' });
});

test('a_codemie_dialog_closes_when_its_frame_goes_or_loads_again', async () => {
  const signals = [];
  const w = await codemieLoaded({
    codemie: async (op, data) => {
      if (op === 'frame_codemie') return { confirm: { token: 't', kind: 'sign_out', facts: {} } };
      assert.equal(data.choice, null);
      throw { code: 'not_found', message: 'gone' };
    },
    codemieDialogs: {
      open: (kind, facts, { signal }) => new Promise(resolve => {
        signals.push(signal);
        signal.addEventListener('abort', () => resolve(null));
      }),
    },
  });
  w.host.show({ id: 'hello', view: 'activity', activity: 'hello' });
  const ask = async () => { w.shim.ctx.codemie.call('account.signOut').catch(() => {}); await settle(20); return signals.at(-1); };
  // Another plugin comes: nothing happens to this one's dialog.
  const first = await ask();
  w.host.sync([HELLO_INSTALLED, { ...HELLO_INSTALLED, id: 'other' }]);
  assert.equal(first.aborted, false);
  // Its page loads again.
  w.frames[0].load();
  assert.equal(first.aborted, true);
  await settle(60);
  const second = await ask();
  assert.notEqual(second, first);
  assert.equal(second.aborted, false);
  // Updated (or turned off, or removed).
  w.host.sync([{ ...HELLO_INSTALLED, version: '1.0.1' }]);
  assert.equal(second.aborted, true);
  await settle(20);
  assert.equal(w.asked.filter(([op]) => op === 'frame_codemie_answer').length, 2, 'both tokens went back');
});

test('without_dialogs_a_codemie_question_is_a_no', async () => {
  const w = await codemieLoaded({
    codemie: async (op, data) => {
      if (op === 'frame_codemie') return { confirm: { token: 't', kind: 'sign_in', facts: {} } };
      assert.equal(data.choice, null);
      throw { code: 'cancelled', message: 'Cancelled' };
    },
  });
  await assert.rejects(w.shim.ctx.codemie.call('account.signIn'), { code: 'cancelled' });
});

test('the_schema_takes_a_codemie_call_of_its_size_and_shape_only', async () => {
  const from = m => checkFromFrame({ v: V, id: 1, kind: 'call', method: 'codemie', ...m });
  const MB = 1024 * 1024;
  assert.ok(from({ op: 'account.get', args: {} }));
  assert.ok(from({ op: 'x'.repeat(40), args: {} }));
  assert.equal(from({ op: 'x'.repeat(41), args: {} }), null);
  assert.equal(from({ op: '', args: {} }), null);
  assert.equal(from({ op: 'account.get' }), null);
  for (const args of [null, 'x', [1], 5]) assert.equal(from({ op: 'account.get', args }), null);
  assert.equal(from({ op: 'account.get', args: {}, plugin: 'other' }), null, 'a frame names no plugin');
  assert.equal(from({ op: 'account.get', args: {}, onScreen: true }), null, 'nor says that it is on screen');
  assert.ok(from({ op: 'chat.send', args: { text: 'x'.repeat(MB - 100) } }));
  assert.equal(from({ op: 'chat.send', args: { text: 'x'.repeat(MB) } }), null);
  assert.ok(from({ op: 'files.paste', args: { data: 'x'.repeat(11 * MB) } }));
  assert.equal(from({ op: 'files.paste', args: { data: 'x'.repeat(12 * MB) } }), null);
  // Answers over 1 MB pass for the frame's own CodeMie calls only.
  const reply = (id, size) => ({ v: V, id, kind: 'reply', ok: true, value: 'x'.repeat(size) });
  const big = id => id === 7;
  assert.equal(checkFromWindow(reply(7, 2 * MB)), null);
  assert.ok(checkFromWindow(reply(7, 2 * MB), big));
  assert.ok(checkFromWindow(reply(7, 16 * MB - 2), big));
  assert.equal(checkFromWindow(reply(7, 16 * MB), big), null);
  assert.equal(checkFromWindow(reply(8, 2 * MB), big), null);
});

test('a_big_codemie_answer_arrives_and_a_call_too_big_fails_at_once', async () => {
  const w = await codemieLoaded({ codemie: async () => ({ value: 'x'.repeat(3 * 1024 * 1024) }) });
  assert.equal((await w.shim.ctx.codemie.call('chat.get', { chat: 'c' })).length, 3 * 1024 * 1024);
  // Too long for the frame: said, not dropped.
  const huge = await codemieLoaded({ codemie: async () => ({ value: 'x'.repeat(16 * 1024 * 1024) }) });
  await assert.rejects(huge.shim.ctx.codemie.call('chat.get', { chat: 'c' }), { code: 'limit' });
  const before = w.asked.length;
  await assert.rejects(w.shim.ctx.codemie.call('chat.send', { text: 'x'.repeat(1024 * 1024) }), { code: 'limit' });
  await assert.rejects(w.shim.ctx.codemie.call('x'.repeat(41)), { code: 'bad' });
  await assert.rejects(w.shim.ctx.codemie.call('chat.send', 'text'), { code: 'bad' });
  assert.equal(w.asked.length, before);
});
