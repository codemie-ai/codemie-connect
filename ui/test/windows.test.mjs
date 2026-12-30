// What differs on Windows and can be checked anywhere: its window, its paths, its browser keys.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { lastFolder } from '../workspace/format.js';
import { projectName } from '../workspace/analytics-model.js';
import { callOfMeeting } from '../workspace/meetings-model.js';
import * as platform from '../workspace/platform.js';
import { quietBrowser } from '../plugins/frame/browser.js';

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
    assert.equal(platform.isBrowserKey(k), true, JSON.stringify(k));
  }
  for (const k of [key('r'), key('Enter', { ctrlKey: true }), key('c', { ctrlKey: true }), key('v', { ctrlKey: true }), key('f', { ctrlKey: true }), key('z', { ctrlKey: true }), key('@', { ctrlKey: true, altKey: true })]) {
    assert.equal(platform.isBrowserKey(k), false, JSON.stringify(k));
  }
});

test('Connect’s window and a plugin’s frame keep the browser’s keys, menu and drops quiet', () => {
  const page = options => {
    const heard = [];
    const on = where => ({ addEventListener: (name, fn, first) => heard.push({ where, name, fn, first: !!first }) });
    const selection = { isCollapsed: true };
    const win = { ...on('window'), document: on('document'), getSelection: () => selection };
    quietBrowser(win, options);
    const fire = (name, ev) => {
      const event = { stopped: false, preventDefault() { this.stopped = true; }, ...ev };
      for (const h of heard.filter(h => h.name === name)) h.fn(event);
      return event;
    };
    return { heard, fire, selection };
  };
  const { fire, heard, selection } = page();
  assert.equal(fire('keydown', { key: 'F5' }).stopped, true);
  assert.equal(fire('keydown', { key: 'f', ctrlKey: true }).stopped, false);
  assert.equal(heard.find(h => h.name === 'keydown').first, false);
  // A plugin's own listener could end the event before it comes to the document.
  assert.equal(page({ first: true }).heard.find(h => h.name === 'keydown').first, true);
  const at = field => ({ target: { closest: () => field } });
  assert.equal(fire('contextmenu', at(null)).stopped, true);
  assert.equal(fire('contextmenu', at({})).stopped, false, 'a field keeps cut, copy and paste');
  Object.assign(selection, { isCollapsed: false, containsNode: () => true });
  assert.equal(fire('contextmenu', at(null)).stopped, false, 'selected text can be copied');
  const files = { dataTransfer: { types: ['Files'], dropEffect: 'copy' } };
  assert.equal(fire('drop', files).stopped, true);
  assert.equal(files.dataTransfer.dropEffect, 'none');
  assert.equal(fire('drop', { defaultPrevented: true, ...files }).stopped, false, 'the page took it');
  assert.equal(fire('drop', { dataTransfer: { types: ['text/plain'] } }).stopped, false);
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

test('only on Windows do a plugin’s pages get scroll bars of Connect’s own', () => {
  const css = readFileSync(new URL('../plugins/frame/echo-compat.css', import.meta.url), 'utf8');
  const selectors = css.replace(/\/\*[\s\S]*?\*\//g, '').match(/[^{}]*::-webkit-scrollbar[^{}]*(?=\{)/g).flatMap(s => s.split(','));
  assert.equal(selectors.length, 6);
  // On macOS a style of its own would take the floating ones away.
  for (const selector of selectors) assert.match(selector.trim(), /^html\.windows(::| ::)-webkit-scrollbar/);
});
