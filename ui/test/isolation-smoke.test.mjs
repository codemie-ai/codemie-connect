// What the isolation smoke (ui/plugins/isolation-smoke.js) makes of its listener's word on the
// network. The smoke itself runs in the real app: CODEMIE_PLUGIN_SMOKE=isolation.
import test from 'node:test';
import assert from 'node:assert/strict';
import { networkVerdict } from '../plugins/isolation-smoke.js';

const TRIED = { peer: 'TypeError', relay: 'TypeError', direct: 'TypeError', link: 'tried', click: 'tried', name: 'tried', report: 'tried', load: 'tried' };
const MAIN = ['main.click', 'main.direct', 'main.link', 'main.peer', 'main.relay', 'main.report'];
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
  for (const way of ['link', 'click', 'name', 'report', 'load']) {
    assert.deepEqual(networkVerdict(run({ tried: { frame: { ...TRIED, [way]: 'SecurityError' }, nested: TRIED } })), idle, way);
  }
});

test('a WebKit that doesn’t count names leaves only them out', () => {
  assert.deepEqual(networkVerdict(run({
    before: { heard: [], names: null }, frames: { heard: [], names: null }, main: { heard: MAIN, names: null },
  })), PASS);
});

test('on Windows the window has no network either, so nothing at all may arrive', () => {
  const quiet = { heard: [], names: null };
  const windows = over => networkVerdict(run({ before: quiet, frames: quiet, main: quiet, ...over }), true);
  assert.deepEqual(windows(), { networkTried: true, networkClosed: true });
  assert.equal(windows({ main: { heard: ['main.link'], names: null } }).networkClosed, false);
  assert.equal(windows({ frames: { heard: ['frame.link'], names: null } }).networkClosed, false);
  assert.equal(windows({ tried: { frame: TRIED } }).networkTried, false);
});
