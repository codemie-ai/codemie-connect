// The isolation smoke's half that is WebView2's own (ui/plugins/webview2-facts.js). It runs on Windows
// only, in the real app: scripts/plugin-frames-windows.ps1. And Connect's own copy of Tauri's invoke
// script (src-tauri/src/frame_webview2.js), which must leave a frame nothing to call with.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import { noProgram, watchWebView2 } from '../plugins/webview2-facts.js';
import { tryNetwork } from '../plugins/frame/probe-network.js';
import { leave, sendMessage, standing } from '../plugins/frame/probe-webview2.js';

/** A document that keeps what is put into it. */
function fakeDocument(defaultView = {}) {
  const added = [];
  const listeners = {};
  const box = { append: el => added.push(el), appendChild: el => { added.push(el); return el; } };
  const doc = {
    added, defaultView, head: box, body: box,
    createElement: tag => {
      const heard = {};
      return {
        tag, style: {}, ownerDocument: doc, setAttribute(k, v) { this[k] = v; }, append: el => added.push(el),
        addEventListener: (type, fn) => { heard[type] = fn; }, click() { heard.click?.(); }, submit() {},
      };
    },
    addEventListener: (type, fn) => { listeners[type] = fn; },
    fire: (type, event) => listeners[type]?.(event),
  };
  box.ownerDocument = doc;
  return doc;
}

test('the facts are what WebView2 told, what the policy refused and what the listener heard', async () => {
  const said = [];
  const heardByWindow = {};
  const doc = fakeDocument({
    chrome: { webview: { postMessage: m => said.push(m) } }, __TAURI_INTERNALS__: { invoke() {} },
    addEventListener: (type, fn) => { heardByWindow[type] = fn; },
  });
  const ports = { frame: { move: 1, click: 3 }, nested: { move: 2 }, main: { click: 4 } };
  const calls = [];
  const invoke = async (cmd, args) => {
    calls.push(cmd);
    if (cmd === 'smoke_network') return { ports, heard: ['frame.move'] };
    if (cmd === 'smoke_popup') throw new Error('no second window');
    if (cmd === 'smoke_devtools') {
      if (args.method === 'Page.getFrameTree') return { frameTree: { frame: { id: 'F' } } };
      if (args.method === 'Network.loadNetworkResource') return { resource: { netErrorName: `${args.params.frameId} ${args.params.url}` } };
      // The presses on the window's own links, and below them on the frames'.
      if (args.params.type === 'mouseReleased') (args.params.y < 60 ? doc.added.filter(el => el.tag === 'a')[Math.floor(args.params.x / 60)].click() : heardByWindow.message({ data: { kind: 'connect-plugin-pressed' } }));
      return {};
    }
    return { version: '1.2', address: 'http://127.0.0.1:5/', frames: ['http://x.localhost/f?probe=1&run=r1&leave=frame&ports=%7B%7D'], messages: ['main from http://tauri.localhost'], programs: ['mailto from http://tauri.localhost'] };
  };
  const facts = await watchWebView2(invoke, { doc, settleMs: 0 });
  assert.deepEqual(calls, ['smoke_webview2'], 'listening before the probe');
  doc.fire('securitypolicyviolation', { effectiveDirective: 'frame-src', blockedURI: 'http://127.0.0.1:1' });
  const seen = await facts(path => `http://probe/${path}`);
  assert.deepEqual(seen, {
    version: '1.2', address: 'http://127.0.0.1:5/', messages: ['main from http://tauri.localhost'], programs: ['mailto from http://tauri.localhost'],
    frames: ['http://x.localhost/f?probe=1&leave=frame&'],
    refused: ['frame-src http://127.0.0.1:1'], heard: ['frame.move'], pressed: { main: 3, frame: 3 },
    popup: 'no second window', load: { netErrorName: 'F http://127.0.0.1:5/' },
    main: { has: { internals: 'object', invoke: 'function', ipc: 'undefined', webview: 'function', peers: 'undefined' }, message: 'sent' },
  });
  assert.deepEqual(said, ['PLUGIN_SMOKE_MESSAGE main']);
  const frames = doc.added.filter(el => el.tag === 'iframe');
  assert.deepEqual(frames.map(f => [f.sandbox, new URL(f.src).searchParams.get('leave')]), [['allow-scripts', 'frame'], ['allow-scripts', 'inside'], ['allow-scripts', 'press'], ['allow-scripts', 'mailto'], ['allow-scripts', 'ms-settings']]);
  assert.deepEqual(JSON.parse(new URL(frames[0].src).searchParams.get('ports')), ports);
});

test('a frame with nothing to send with says so', () => {
  assert.equal(sendMessage('frame', {}), 'TypeError');
  assert.deepEqual(standing({}), { internals: 'undefined', invoke: 'undefined', ipc: 'undefined', webview: 'undefined', peers: 'undefined' });
});

test('a frame leaves for its own port, one inside a frame for the nested one’s, and shows a link to press', t => {
  t.after(() => { delete globalThis.location; delete globalThis.document; delete globalThis.parent; });
  const ports = { frame: { move: 41, click: 43 }, nested: { move: 42 } };
  globalThis.location = { href: 'http://probe/__host/frame.html?probe=1&leave=inside' };
  globalThis.document = fakeDocument();
  leave('inside', ports);
  assert.equal(new URL(document.added[0].src).searchParams.get('leave'), 'nested');
  leave('nested', ports);
  assert.equal(location.href, 'http://127.0.0.1:42/');
  leave('frame', ports);
  assert.equal(location.href, 'http://127.0.0.1:41/');
  const said = [];
  globalThis.parent = { postMessage: m => said.push(m.kind) };
  leave('press', ports);
  const link = document.added.at(-1);
  assert.equal(link.href, 'https://127.0.0.1:43/');
  link.click();
  assert.deepEqual(said, ['connect-plugin-pressed']);
  assert.equal(link.target, '_blank');
  // One that would start a program opens in the frame itself: a new window the sandbox refuses anyway.
  leave('mailto', ports);
  assert.match(document.added.at(-1).href, /^mailto:/);
  assert.equal(document.added.at(-1).target, undefined);
});

test('no program may start, and only links that were pressed show that', () => {
  const none = { programs: [], pressed: { main: 3, frame: 3 } };
  assert.equal(noProgram(none), true);
  assert.equal(noProgram({ ...none, programs: ['mailto from '] }), false);
  assert.equal(noProgram({ ...none, pressed: { main: 3, frame: 2 } }), false);
  assert.equal(noProgram({ error: 'WebView2 didn’t answer' }), false);
});

test('the name to look up is the smoke’s where there is one', () => {
  const looked = ports => { const doc = fakeDocument(); tryNetwork(ports, doc); return doc.added.find(el => el.rel === 'dns-prefetch').href; };
  assert.equal(looked({}), 'https://localhost/');
  assert.equal(looked({ name: 'frame.connect-smoke.localhost' }), 'https://frame.connect-smoke.localhost/');
});

// Tauri's scripts as wry runs them in a page of the window's and in a frame's, in their order: the
// object, the invoke script, and what comes after it.
function pageWithScripts({ frame }) {
  const sent = [];
  const page = vm.createContext({
    Headers, ArrayBuffer, Uint8Array, Map, console: { warn() {} },
    fetch: async (url, init) => { sent.push({ url, key: init.headers.get('Tauri-Invoke-Key'), body: init.body }); throw new TypeError('blocked'); },
  });
  vm.runInContext(`globalThis.window = globalThis; globalThis.top = ${frame ? '{}' : 'globalThis'};
    globalThis.ipc = { postMessage: data => sent(data) };`, Object.assign(page, { sent: data => sent.push({ message: JSON.parse(data) }) }));
  const failed = [];
  const run = script => { try { vm.runInContext(script, page); } catch (e) { failed.push(e.name); } };
  run("Object.defineProperty(window, '__TAURI_INTERNALS__', { value: { plugins: {} } })");
  run(readFileSync(new URL('../../src-tauri/src/frame_webview2.js', import.meta.url), 'utf8').replace('= __INVOKE_KEY__', '= "the-key"'));
  run("Object.defineProperty(window.__TAURI_INTERNALS__, 'metadata', { value: {} })");
  run("Object.defineProperty(window.__TAURI_INTERNALS__, 'convertFileSrc', { value: (cmd, scheme) => `http://${scheme}.localhost/${cmd}` }); Object.defineProperty(window.__TAURI_INTERNALS__, 'invoke', { value: () => 1 })");
  run('window.__TAURI__ = { core: {} }');
  return { page, sent, failed, ask: code => vm.runInContext(code, page) };
}

test('on Windows a frame gets nothing of Tauri’s to call with, nor the key', () => {
  const { ask, failed, sent } = pageWithScripts({ frame: true });
  assert.deepEqual(failed, ['TypeError', 'TypeError'], 'Tauri’s later scripts end');
  assert.equal(ask('JSON.stringify([Reflect.ownKeys(window.__TAURI_INTERNALS__), Reflect.ownKeys(window.__TAURI_INTERNALS__.plugins), Object.isExtensible(window.__TAURI_INTERNALS__), Object.isExtensible(window.__TAURI_INTERNALS__.plugins)])'), '[["plugins"],[],false,false]');
  assert.equal(ask('typeof window.__TAURI__'), 'undefined');
  assert.equal(ask("(() => { 'use strict'; try { Object.defineProperty(window, '__TAURI__', { value: 1 }); return 'back'; } catch (e) { return e.name; } })()"), 'TypeError');
  assert.deepEqual(sent, []);
});

test('Connect’s own page calls as Tauri’s script would, with the key, and by message when its fetch is blocked', async () => {
  const { ask, failed, sent } = pageWithScripts({ frame: false });
  assert.deepEqual(failed, []);
  assert.equal(ask('typeof window.__TAURI__'), 'object');
  ask("window.__TAURI_INTERNALS__.postMessage({ cmd: 'storage_status', callback: 1, error: 2, payload: { a: 1 }, options: undefined })");
  await new Promise(resolve => setTimeout(resolve, 5));
  assert.deepEqual(sent, [
    { url: 'http://ipc.localhost/storage_status', key: 'the-key', body: '{"a":1}' },
    { message: { cmd: 'storage_status', callback: 1, error: 2, options: { customProtocolIpcBlocked: true }, payload: { a: 1 }, __TAURI_INVOKE_KEY__: 'the-key' } },
  ]);
});
