// Compact's Meetings side panel: the saved state, the setting's defaults, the starting tab
// and the drawn width, with no browser.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readPanel, panelStore, panelDefaults, panelTabs, startTab, savesPick, maxPanel, fitPanel } from '../workspace/meeting-panel-model.js';

test('each saved field is checked by itself', () => {
  assert.deepEqual(readPanel('{"w":420,"open":false,"tab":"files"}'), { w: 420, open: false, tab: 'files' });
  assert.deepEqual(readPanel('{"w":9000,"open":"no","tab":"files"}'), { tab: 'files' });
  for (const bad of [null, '', '[]', 'null', '{']) assert.deepEqual(readPanel(bad), {});
});
test('the setting fills in only what is missing', () => {
  assert.deepEqual(panelDefaults({}, 'closed'), { open: false, tab: 'items', w: 360 });
  assert.deepEqual(panelDefaults({}, 'transcript'), { open: true, tab: 'transcript', w: 360 });
  assert.deepEqual(panelDefaults({}, 'unknown'), { open: true, tab: 'items', w: 360 });
  assert.deepEqual(panelDefaults({ open: true, w: 500 }, 'closed'), { open: true, tab: 'items', w: 500 });
});
test('the starting tab follows the meeting; no transcript wins over plugin minutes', () => {
  const saved = { tab: 'files' };
  assert.equal(startTab(saved, 'items', { has: true, made: true }), 'files');
  assert.equal(startTab(saved, 'items', { has: true, made: false }), 'transcript');
  assert.equal(startTab(saved, 'transcript', { has: false, made: true }), 'items');
  assert.deepEqual(panelTabs(false), ['items']);
  assert.deepEqual([[true, true], [true, false], [false, true]].map(([has, made]) => savesPick({ has, made })), [true, false, false]);
});
test('the drawn width leaves 420 px for the main area', () => {
  assert.equal(fitPanel(600, 1200), 600);
  assert.equal(fitPanel(600, 900), 473);
  assert.equal(fitPanel(100, 900), 300);
  assert.equal(maxPanel(760), 333);
});
test('storage that fails still leaves a working panel', () => {
  const store = panelStore({ getItem() { throw new Error('x'); }, setItem() { throw new Error('x'); }, removeItem() { throw new Error('x'); } });
  store.set({ w: 500, open: false, tab: 'files' });
  assert.deepEqual(store.get(), { w: 500, open: false, tab: 'files' });
  store.fresh();
  assert.deepEqual([store.get(), store.changed()], [{ w: 500 }, true]);
  store.reset();
  assert.deepEqual([store.get(), store.changed()], [{}, false]);
});
test('the store reads and writes the saved key', () => {
  const kept = new Map([['codemie.meetings.panel.v1', '{"w":400,"tab":"files"}']]);
  const store = panelStore({ getItem: k => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, v), removeItem: k => kept.delete(k) });
  assert.deepEqual(store.get(), { w: 400, tab: 'files' });
  store.set({ open: false });
  assert.deepEqual(JSON.parse(kept.get('codemie.meetings.panel.v1')), { w: 400, tab: 'files', open: false });
  store.reset();
  assert.equal(kept.has('codemie.meetings.panel.v1'), false);
});
