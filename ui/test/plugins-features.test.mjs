// Connect features a plugin turns on (plugins::features): the snapshot's `features`, the plugin
// row's "Turns on" line and the sheet's "Turns on" block, from the real answers Rust wrote
// (ui/test/fixtures/contract/plugins-feature.json, changes-since.json).
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { featureOn } from '../workspace/selectors.js';
import { consentBody, pluginsPanel, sheetList } from '../workspace/settings-plugins.js';
import { applyChanges } from '../workspace/changes.js';

const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const ENTITIES = { '&amp;': '&', '&lt;': '<', '&gt;': '>', '&quot;': '"', '&#39;': "'" };
/** What the page reads: tags gone, entities back to their characters. */
const text = html => html.replace(/<[^>]+>/g, '').replace(/&(amp|lt|gt|quot|#39);/g, m => ENTITIES[m]).replace(/\s+/g, ' ');
const feature = contract('plugins-feature');
const changes = contract('changes-since');

test('featureOn is false without the plugin', () => {
  const snapshot = changes.after.snapshot;
  assert.deepEqual(snapshot.features, [], 'native sends the list, empty with no plugin');
  assert.equal(featureOn({ snapshot }, 'recording'), false);
  assert.equal(featureOn({ snapshot: { ...snapshot, features: ['recording'] } }, 'recording'), true);
  assert.equal(featureOn({ snapshot: { ...snapshot, features: undefined } }, 'recording'), false);
  assert.equal(featureOn({}, 'recording'), false);
  // A read by revision brings the list whole, so turning the plugin on or off reaches the window.
  const next = applyChanges(changes.before, { ...changes.delta, features: ['recording'] });
  assert.equal(featureOn(next, 'recording'), true);
});

test('plugin row says Turns on: Meeting recording · Set up', () => {
  const [recorder] = feature.installed;
  const ui = { status: 'ready', error: '', unreadable: null, reset: null, installed: [recorder], markets: [], catalogs: {}, offer: null, inspect: {}, busy: {} };
  const row = pluginsPanel(ui);
  assert.match(text(row), /Turns on: Meeting recording · Set up/);
  assert.match(row, /data-action="plugin-feature-setup" data-feature="recording"/);
  // Off, it still says what it turns on, with nothing to set up.
  const off = text(pluginsPanel({ ...ui, installed: [{ ...recorder, enabled: false }] }));
  assert.match(off, /Turns on: Meeting recording/);
  assert.doesNotMatch(off, /Set up/);
  // A plugin that turns nothing on says nothing about it.
  assert.doesNotMatch(pluginsPanel({ ...ui, installed: [{ ...recorder, turnsOn: [] }] }), /Turns on/);
});

test('install sheet lists Turns on before the uses lines', () => {
  const uses = [
    { key: 'network', text: 'Connect to api.example.com', support: { status: 'supported' } },
    { key: 'events', text: 'Hear when a call’s transcript is ready', support: { status: 'partial', limit: 'Connect doesn’t send call_ended' } },
  ];
  const lines = [...uses, ...feature.inspect.sheet];
  for (const html of [sheetList(lines), consentBody(lines)]) {
    const words = text(html);
    const turnsOn = words.indexOf('Turns on');
    assert.ok(turnsOn >= 0, 'a Turns on block');
    assert.ok(words.indexOf(feature.inspect.sheet[0].text) > turnsOn, 'the feature’s line in it');
    for (const l of uses) assert.ok(words.indexOf(l.text) > words.indexOf(feature.inspect.sheet[0].text), `${l.key} after it`);
  }
  // Each line, the feature's too, is a line to agree to.
  assert.equal((consentBody(lines).match(/name="agree"/g) || []).length, lines.length);
  assert.match(sheetList(lines), /id="plugin-sheet"/);
  // Its line alone (Meeting Recorder asks for nothing else).
  const only = text(sheetList(feature.inspect.sheet));
  assert.match(only, /Turns on/);
  assert.doesNotMatch(only, /asks for no permissions/);
});
