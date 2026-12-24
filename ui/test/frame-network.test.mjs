// What Connect puts into plugin frames so that they have no network of their own
// (src-tauri/src/frame_network.rs): the script every frame starts with, and the page a frame gets
// instead of its own while the network can't be closed to it.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import { V, checkFromFrame } from '../plugins/frame/messages.js';

const read = name => fs.readFileSync(new URL(`../../src-tauri/src/${name}`, import.meta.url), 'utf8');
const PEERS = ['RTCPeerConnection', 'webkitRTCPeerConnection'];

/** Runs the script in a window with both constructors, on top or in a frame. */
function windowAfter({ top }) {
  const window = vm.createContext({});
  vm.runInContext('var window = globalThis; class Peer {}', window);
  window.top = top ? vm.runInContext('globalThis', window) : {};
  for (const name of PEERS) vm.runInContext(`Object.defineProperty(window, '${name}', { value: Peer, writable: true, configurable: true })`, window);
  vm.runInContext(read('frame_network.js'), window);
  return code => vm.runInContext(code, window);
}

test('a frame has no peer connections, and its scripts can’t put them back', () => {
  const run = windowAfter({ top: false });
  for (const name of PEERS) {
    assert.equal(run(`typeof ${name}`), 'undefined', name);
    run(`window.${name} = Peer`);
    assert.equal(run(`delete window.${name}`), false, name);
    assert.throws(() => run(`Object.defineProperty(window, '${name}', { value: Peer })`), /Cannot redefine/, name);
    assert.equal(run(`typeof window.${name}`), 'undefined', name);
  }
});

test('Connect’s own page keeps what it has', () => {
  const run = windowAfter({ top: true });
  for (const name of PEERS) assert.equal(run(`typeof ${name}`), 'function', name);
});

test('the page of a frame that stays shut tells the window why, and only the window', () => {
  const html = read('frame_shut.html').replace('{why}', 'Plugin pages need a newer macOS.');
  const scripts = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)];
  assert.equal(scripts.length, 1);
  let listen;
  const parent = {};
  vm.runInNewContext(scripts[0][1], { parent, addEventListener: (type, fn) => { assert.equal(type, 'message'); listen = fn; } });
  const hear = event => {
    const sent = [];
    listen({ source: parent, data: { v: V, id: 0, kind: 'event', type: 'connect' }, ports: [{ postMessage: m => sent.push(JSON.parse(JSON.stringify(m))) }], ...event });
    return sent;
  };
  const [answer, ...more] = hear({});
  assert.deepEqual(more, []);
  // The window takes it as a page's own error, so it says that this page isn't available and why.
  assert.ok(checkFromFrame(answer));
  assert.equal(answer.type, 'error');
  assert.equal(answer.message, 'Plugin pages need a newer macOS.');
  assert.deepEqual(hear({ source: {} }), []);
  assert.deepEqual(hear({ data: { type: 'show' } }), []);
  assert.deepEqual(hear({ ports: [] }), []);
});
