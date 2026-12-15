import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { voicePanel, voiceBanner, createVoiceController, newVoiceState, reorderLayers } from '../workspace/settings-voice.js';

const fixture = () => JSON.parse(readFileSync(new URL('./fixtures/contract/voice-layers.json', import.meta.url), 'utf8'));
const count = (html, re) => (html.match(new RegExp(re, 'g')) || []).length;
const names = html => [...html.matchAll(/data-layer-name="([^"]*)"/g)].map(m => m[1]);

function harness(layers = fixture().layers) {
  const calls = { mutate: [], query: [], render: 0 };
  const state = newVoiceState();
  const ctl = createVoiceController({
    state,
    query: async (op, data) => { calls.query.push([op, data]); return { layers: structuredClone(layers) }; },
    mutate: async (op, data) => { calls.mutate.push([op, data]); return { layers: structuredClone(layers) }; },
    render: async () => { calls.render++; },
  });
  return { calls, state, ctl };
}

test('renders_layers_in_order_with_fixed_bottom_rows', () => {
  const html = voicePanel({ layers: fixture().layers });
  assert.deepEqual(names(html), ['Team tone', 'Reply skill (folder)', 'Portfolio notes', 'Glossary', 'Your messages', 'Connect defaults']);
  assert.equal(count(html, 'draggable="true"'), 4);
  for (const key of ['examples', 'defaults']) {
    const row = new RegExp(`<[^>]*data-layer-key="${key}"[^>]*>`).exec(html)[0];
    assert.doesNotMatch(row, /draggable/);
  }
});

test('reorder_sends_mutate_with_new_order', async () => {
  const { ctl, calls, state } = harness();
  await ctl.load();
  await ctl.move(0, 2);
  assert.equal(calls.mutate.length, 1);
  const [op, data] = calls.mutate.at(-1);
  assert.equal(op, 'voice_layers_set');
  assert.deepEqual(data.layers.map(l => l.source || l.key), ['builtin', 'portfolio', 'tone', 'glossary', 'examples', 'defaults']);
  assert.equal(data.layers[2].plugin, 'styler');
  assert.equal(data.layers[2].on, true);
  assert.equal(data.layers[2].useFor, 'organisation');
  assert.ok(state.layers);
  // Fixed rows never move and nothing moves into or past them.
  assert.deepEqual(reorderLayers(fixture().layers, 0, 5).map(l => l.key), ['builtin', 'source', 'source', 'source', 'examples', 'defaults']);
  assert.equal(reorderLayers(fixture().layers, 4, 0), null);
  assert.equal(reorderLayers(fixture().layers, 0, 0), null);
});

test('defaults_toggle_disabled', () => {
  const html = voicePanel({ layers: fixture().layers });
  const row = /<[^>]*data-layer-key="defaults"[\s\S]*?<\/li>/.exec(html)[0];
  assert.match(row, /<input[^>]*role="switch"[^>]*disabled/);
  const ex = /<[^>]*data-layer-key="examples"[\s\S]*?<\/li>/.exec(html)[0];
  assert.doesNotMatch(/<input[^>]*>/.exec(ex)[0], /disabled/);
});

test('private_row_shows_use_for_and_note', () => {
  const html = voicePanel({ layers: fixture().layers });
  const priv = /<li[^>]*data-layer-name="Portfolio notes"[\s\S]*?<\/li>/.exec(html)[0];
  assert.match(priv, /Use for/);
  assert.match(priv, /<option value="organisation" selected>/);
  assert.match(priv, /<option value="everyone"/);
  assert.match(priv, /Not used in drafts yet: private sources wait for a recipient check/);
  const open = /<li[^>]*data-layer-name="Team tone"[\s\S]*?<\/li>/.exec(html)[0];
  assert.doesNotMatch(open, /Use for|Not used in drafts yet/);
});

test('banner_clears_on_open', async () => {
  const { ctl, calls, state } = harness();
  await ctl.load();
  assert.match(voiceBanner(state), /new voice source/i);
  await ctl.open();
  const [op, data] = calls.mutate.at(-1);
  assert.equal(op, 'voice_layers_set');
  assert.equal(data.seen, true);
  // Once seen, native answers without banners; the banner is gone.
  state.layers = state.layers.map(l => ({ ...l, banner: false }));
  assert.equal(voiceBanner(state), '');
  assert.equal(voiceBanner(newVoiceState()), '');
});

test('plugin_names_render_as_text', () => {
  const layers = fixture().layers;
  layers[0].name = '<img src=x onerror=alert(1)>"&';
  const html = voicePanel({ layers });
  assert.doesNotMatch(html, /<img/);
  assert.match(html, /&lt;img src=x onerror=alert\(1\)&gt;&quot;&amp;/);
});

test('layer_list_is_read_again_after_a_workspace_switch_or_plugin_reload', async () => {
  const { ctl, calls, state } = harness();
  assert.equal(ctl.follow('personal'), false, 'the first workspace seen');
  await ctl.load();
  assert.ok(state.layers);
  assert.equal(ctl.follow('personal'), false, 'same workspace: the list stays');
  assert.ok(state.layers);
  assert.equal(ctl.follow('team'), true);
  assert.equal(state.layers, null, 'the other workspace\'s list is dropped');
  const reads = calls.query.length;
  await ctl.open();
  assert.equal(calls.query.length, reads + 1, 'open reads the new workspace\'s list');
  ctl.forget();
  assert.equal(state.layers, null, 'a plugin reload drops the list too');
});
