// What differs on Windows and can be checked anywhere: its window, its paths, its browser keys.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { lastFolder } from '../workspace/format.js';
import { projectName } from '../workspace/analytics-model.js';
import { callOfMeeting } from '../workspace/meetings-model.js';
import { isBrowserKey } from '../workspace/platform.js';

const config = name => JSON.parse(readFileSync(new URL(`../../src-tauri/${name}`, import.meta.url), 'utf8'));

test('the Windows window is the usual one, with drags and drops left to the page', () => {
  // A platform config replaces the whole list of windows, so each change is made in both files.
  const [main, ...rest] = config('tauri.windows.conf.json').app.windows;
  assert.deepEqual(rest, []);
  assert.deepEqual(main, { ...config('tauri.conf.json').app.windows[0], dragDropEnabled: false });
});

test('the last folder of a path, as this computer writes it', () => {
  assert.equal(lastFolder('/Users/taylor/Meetings/2026-12-22_1000'), '2026-12-22_1000');
  assert.equal(lastFolder('C:\\Users\\Taylor Reed\\Meetings\\2026-12-22_1000'), '2026-12-22_1000');
  assert.equal(lastFolder('C:/work/connect/'), 'connect');
  assert.equal(lastFolder('\\\\server\\share\\notes'), 'notes');
  // On macOS a backslash is part of the name.
  assert.equal(lastFolder('/work/a\\b'), 'a\\b');
  assert.equal(lastFolder(''), '');
  assert.equal(lastFolder(null), '');
  assert.equal(projectName('C:\\work\\connect'), 'connect');
  const call = callOfMeeting({ title: 'Sync', rec: { data: { folder: 'C:\\Users\\t\\Meetings\\2026-12-22_100000 Sync' } } });
  assert.equal(call.name, '2026-12-22_100000 Sync');
  assert.equal(call.stamp, '2026-12-22_100000');
});

test('the browser keys are the ones Connect has no use for', () => {
  const key = (key, mods = {}) => ({ key, ctrlKey: false, altKey: false, ...mods });
  for (const k of [key('F5'), key('F5', { ctrlKey: true }), key('r', { ctrlKey: true }), key('R', { ctrlKey: true, shiftKey: true }), key('p', { ctrlKey: true })]) {
    assert.equal(isBrowserKey(k), true, JSON.stringify(k));
  }
  for (const k of [key('r'), key('Enter', { ctrlKey: true }), key('c', { ctrlKey: true }), key('v', { ctrlKey: true }), key('f', { ctrlKey: true }), key('z', { ctrlKey: true }), key('@', { ctrlKey: true, altKey: true })]) {
    assert.equal(isBrowserKey(k), false, JSON.stringify(k));
  }
});
