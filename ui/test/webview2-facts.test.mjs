// The isolation smoke's facts about WebView2 (ui/plugins/webview2-facts.js, isolation-smoke.js). They
// are gathered on Windows only, by the real app: scripts/plugin-frames-windows.ps1.
import test from 'node:test';
import assert from 'node:assert/strict';
import { probeAddress } from '../plugins/isolation-smoke.js';
import { watchWebView2 } from '../plugins/webview2-facts.js';
import { tryNetwork } from '../plugins/frame/probe-network.js';
import { leave, sendMessage, standing } from '../plugins/frame/probe-webview2.js';

const WINDOWS = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0';

/** A document that keeps what is put into it. */
function fakeDocument(defaultView = {}) {
  const added = [];
  const listeners = {};
  const box = { append: el => added.push(el) };
  return {
    added, defaultView, head: box, body: box,
    createElement: tag => ({ tag, setAttribute(k, v) { this[k] = v; }, click() {} }),
    addEventListener: (type, fn) => { listeners[type] = fn; },
    fire: (type, event) => listeners[type]?.(event),
  };
}

test('only on Windows has the probe the address that plugin pages are meant to get there', () => {
  assert.equal(probeAddress('__host/frame.html', WINDOWS), 'http://connect-plugin.isolation-probe.plugin.localhost/__host/frame.html');
});

test('the facts are what WebView2 told, what the policy refused and what the listener heard', async () => {
  const said = [];
  const doc = fakeDocument({ chrome: { webview: { postMessage: m => said.push(m) } }, __TAURI_INTERNALS__: { invoke() {} } });
  const ports = { frame: { move: 1 }, nested: { move: 2 } };
  const calls = [];
  const invoke = async cmd => {
    calls.push(cmd);
    return cmd === 'smoke_network' ? { ports, heard: ['frame.move'] }
      : { version: '1.2', covers_frames: true, frames: ['http://x.localhost/f?probe=1&run=r1&leave=frame&ports=%7B%7D'], messages: ['main from http://tauri.localhost'] };
  };
  const facts = await watchWebView2(invoke, { doc, settleMs: 0 });
  assert.deepEqual(calls, ['smoke_webview2'], 'listening before the probe');
  doc.fire('securitypolicyviolation', { effectiveDirective: 'frame-src', blockedURI: 'http://127.0.0.1:1' });
  const seen = await facts(path => `http://probe/${path}`);
  assert.deepEqual(seen, {
    version: '1.2', covers_frames: true, messages: ['main from http://tauri.localhost'],
    frames: ['http://x.localhost/f?probe=1&leave=frame&'],
    refused: ['frame-src http://127.0.0.1:1'], heard: ['frame.move'],
    main: { has: { internals: 'object', invoke: 'function', ipc: 'undefined', webview: 'function', peers: 'undefined' }, message: 'sent' },
  });
  assert.deepEqual(said, ['PLUGIN_SMOKE_MESSAGE main']);
  // Two frames leave, both as sandboxed as a plugin's.
  assert.deepEqual(doc.added.map(f => [f.tag, f.sandbox, new URL(f.src).searchParams.get('leave')]), [['iframe', 'allow-scripts', 'frame'], ['iframe', 'allow-scripts', 'inside']]);
  assert.deepEqual(JSON.parse(new URL(doc.added[0].src).searchParams.get('ports')), ports);
});

test('a frame with nothing to send with says so', () => {
  assert.equal(sendMessage('frame', {}), 'TypeError');
  assert.deepEqual(standing({}), { internals: 'undefined', invoke: 'undefined', ipc: 'undefined', webview: 'undefined', peers: 'undefined' });
});

test('a frame leaves for its own port, and one inside a frame for the nested one’s', t => {
  t.after(() => { delete globalThis.location; delete globalThis.document; });
  const ports = { frame: { move: 41 }, nested: { move: 42 } };
  globalThis.location = { href: 'http://probe/__host/frame.html?probe=1&leave=inside' };
  globalThis.document = fakeDocument();
  leave('inside', ports);
  assert.equal(new URL(document.added[0].src).searchParams.get('leave'), 'nested');
  leave('nested', ports);
  assert.equal(location.href, 'http://127.0.0.1:42/');
  leave('frame', ports);
  assert.equal(location.href, 'http://127.0.0.1:41/');
});

test('the name to look up is the smoke’s where there is one', () => {
  const looked = ports => { const doc = fakeDocument(); tryNetwork(ports, doc); return doc.added.find(el => el.rel === 'dns-prefetch').href; };
  assert.equal(looked({}), 'https://localhost/');
  assert.equal(looked({ name: 'frame.connect-smoke.localhost' }), 'https://frame.connect-smoke.localhost/');
});
