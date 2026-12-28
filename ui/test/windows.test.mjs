// What differs on Windows and can be checked anywhere: its window, its paths, its browser keys.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { lastFolder } from '../workspace/format.js';
import { projectName } from '../workspace/analytics-model.js';
import { callOfMeeting } from '../workspace/meetings-model.js';
import * as platform from '../workspace/platform.js';
import { isBrowserKey, isFindKey, quietBrowser } from '../plugins/frame/browser.js';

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

test('the browser’s keys, menu and drops do nothing by themselves, and the page still hears of each', () => {
  const heard = [];
  const selection = { isCollapsed: true, containsNode: () => false };
  quietBrowser({ getSelection: () => selection, addEventListener: (type, fn, first) => heard.push([type, fn, !!first]) });
  // The keys before any listener of the page's.
  assert.deepEqual(heard.map(([type, , first]) => [type, first]), [['keydown', true], ['contextmenu', false], ['dragover', false], ['drop', false]]);
  const fire = (type, ev) => {
    let stopped = !!ev.defaultPrevented;
    heard.find(([t]) => t === type)[1]({ ...ev, preventDefault: () => { stopped = true; } });
    return stopped;
  };
  assert.equal(fire('keydown', { key: 'F5' }), true);
  assert.equal(fire('keydown', { key: 'a' }), false);
  const find = { key: 'f', ctrlKey: true };
  assert.equal(fire('keydown', find), true);
  quietBrowser({ getSelection: () => selection, addEventListener: (type, fn) => heard.unshift([type, fn]) }, { find: true });
  assert.equal(fire('keydown', find), false, 'Connect’s own window keeps find in page');
  assert.equal(fire('keydown', { key: 'F5' }), true);
  assert.equal(isFindKey({ key: 'F3' }), true);
  assert.equal(isFindKey({ key: 'f' }), false, 'typing');
  const on = selector => ({ closest: wanted => (selector && wanted.split(',').includes(selector) ? {} : null) });
  assert.equal(fire('contextmenu', { target: on(null) }), true);
  for (const kept of ['input', 'textarea', 'a[href]', '[contenteditable]']) assert.equal(fire('contextmenu', { target: on(kept) }), false, kept);
  Object.assign(selection, { isCollapsed: false, containsNode: () => true });
  assert.equal(fire('contextmenu', { target: on(null) }), false, 'on selected text');
  const dropped = { types: ['Files'], dropEffect: 'copy' };
  assert.equal(fire('drop', { dataTransfer: dropped }), true);
  assert.equal(dropped.dropEffect, 'none');
  assert.equal(fire('dragover', { dataTransfer: { types: ['text/plain'] } }), false, 'a task card');
  const taken = { types: ['Files'], dropEffect: 'copy' };
  fire('drop', { defaultPrevented: true, dataTransfer: taken });
  assert.equal(taken.dropEffect, 'copy', 'the page took it');
});

test('on Windows a shortcut is told by its key code, whatever letter the layout has there', () => {
  // Ctrl+R with a Ukrainian layout, Ctrl+Z with a Greek one.
  assert.equal(platform.keyLetter({ key: 'к', keyCode: 82 }, true), 'r');
  assert.equal(platform.keyLetter({ key: 'ζ', keyCode: 90 }, true), 'z');
  assert.equal(platform.keyLetter({ key: 'Enter', keyCode: 13 }, true), 'enter');
  // macOS goes by the letter, as before.
  assert.equal(platform.keyLetter({ key: 'Z', keyCode: 89 }, false), 'z');
});

test('the words and keys of each platform', () => {
  const { FILE_MANAGER, THIS_COMPUTER, MENU_BAR, OS_NAME, MOD, MOD_THEN_SHIFT, MOD_SHIFT, ALT_CLICK, TERMINAL_KEY, homePath } = platform;
  assert.deepEqual(
    [FILE_MANAGER, THIS_COMPUTER, MENU_BAR, OS_NAME, MOD, MOD_THEN_SHIFT, MOD_SHIFT, ALT_CLICK, TERMINAL_KEY, homePath('.codemie/agents')],
    platform.IS_WINDOWS
      ? ['File Explorer', 'this PC', 'system tray', 'Windows', 'Ctrl+', 'Ctrl+Shift+', 'Ctrl+Shift+', 'Alt+click', 'Ctrl+`', '%USERPROFILE%\\.codemie\\agents']
      : ['Finder', 'this Mac', 'menu bar', 'macOS', '⌘', '⌘⇧', '⇧⌘', '⌥-click', '⌃`', '~/.codemie/agents'],
  );
});
