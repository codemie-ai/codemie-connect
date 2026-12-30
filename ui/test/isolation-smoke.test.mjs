// What the isolation smoke (ui/plugins/isolation-smoke.js) makes of its listener's word on the
// network. The smoke itself runs in the real app: CODEMIE_PLUGIN_SMOKE=isolation.
import test from 'node:test';
import assert from 'node:assert/strict';
import { networkVerdict, whenShut } from '../plugins/isolation-smoke.js';

const TRIED = { peer: 'TypeError', link: 'tried', click: 'tried', name: 'tried', report: 'tried' };
const MAIN = ['main.click', 'main.link', 'main.peer', 'main.report'];
const run = over => ({
  before: { heard: [], names: 2 },
  frames: { heard: [], names: 2 },
  main: { heard: MAIN, names: 3 },
  tried: { frame: TRIED, nested: TRIED },
  ...over,
});
const PASS = { networkTried: true, networkClosed: true, networkHeard: true };

test('the frames are closed when nothing of theirs arrives and all of the window’s does', () => {
  assert.deepEqual(networkVerdict(run()), PASS);
});

test('anything from a frame, nested or late, or a name looked up for one, fails it', () => {
  const open = { ...PASS, networkClosed: false };
  assert.deepEqual(networkVerdict(run({ frames: { heard: ['frame.link'], names: 2 } })), open);
  assert.deepEqual(networkVerdict(run({ main: { heard: [...MAIN, 'nested.peer'], names: 3 } })), open);
  assert.deepEqual(networkVerdict(run({ frames: { heard: [], names: 3 }, main: { heard: MAIN, names: 4 } })), open);
});

test('a listener that hears nothing, or a frame that tried nothing, proves nothing', () => {
  const deaf = { ...PASS, networkHeard: false };
  for (const way of MAIN) assert.deepEqual(networkVerdict(run({ main: { heard: MAIN.filter(h => h !== way), names: 3 } })), deaf, way);
  assert.deepEqual(networkVerdict(run({ main: { heard: MAIN, names: 2 } })), deaf);
  const idle = { ...PASS, networkTried: false };
  assert.deepEqual(networkVerdict(run({ tried: { frame: TRIED } })), idle);
  for (const way of ['link', 'click', 'name', 'report']) {
    assert.deepEqual(networkVerdict(run({ tried: { frame: { ...TRIED, [way]: 'SecurityError' }, nested: TRIED } })), idle, way);
  }
});

test('a WebKit that doesn’t count names leaves only them out', () => {
  assert.deepEqual(networkVerdict(run({
    before: { heard: [], names: null }, frames: { heard: [], names: null }, main: { heard: MAIN, names: null },
  })), PASS);
});

test('in WebView2 the window has no network either: nothing at all may arrive', () => {
  const none = { heard: [], names: null, closed: true };
  const closed = over => networkVerdict(run({ before: none, frames: none, main: none, ...over }));
  assert.deepEqual(closed({}), PASS);
  // Something of the window's own: the browser has a network after all.
  assert.deepEqual(closed({ main: { ...none, heard: ['main.link'] } }), { ...PASS, networkHeard: false });
  assert.deepEqual(closed({ frames: { ...none, heard: ['frame.link'] } }), { ...PASS, networkClosed: false });
  assert.deepEqual(closed({ tried: { frame: TRIED } }), { ...PASS, networkTried: false });
});

test('a page that stayed shut says why, and any other page says nothing', async () => {
  const frame = answer => {
    const heard = [];
    return {
      addEventListener: (name, fn) => heard.push([name, fn]),
      contentWindow: { postMessage: (data, origin, [port]) => { assert.deepEqual([data, origin], [{ type: 'connect' }, '*']); answer(port); } },
      load: () => heard.filter(([name]) => name === 'load').forEach(([, fn]) => fn()),
    };
  };
  const shut = frame(port => port.postMessage({ v: 1, id: 0, kind: 'event', type: 'error', message: 'No network.' }));
  const why = new Promise(resolve => whenShut(shut, resolve));
  shut.load();
  assert.equal(await why, 'No network.');
  // The probe's page leaves the port alone, or says something else on it.
  const ports = [];
  const open = frame(port => { ports.push(port); port.postMessage({ kind: 'event', type: 'height' }); });
  const told = [];
  whenShut(open, message => told.push(message));
  open.load();
  await new Promise(resolve => setTimeout(resolve, 50));
  assert.deepEqual(told, []);
  for (const port of ports) port.close();
});
