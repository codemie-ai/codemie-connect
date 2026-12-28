import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createGraphs } from '../plugins/frame/graph.js';

test('a graph kept while its page is off the screen does not fail the page at a resize', () => {
  // Sigma's own rule: a box without a width throws, unless it was told to put up with one.
  class Sigma {
    constructor(graph, box, { settings }) { Object.assign(this, { box, settings }); this.resize(); }
    on() {}
    kill() {}
    resize() { if (!this.box.offsetWidth && !this.settings.allowInvalidContainer) throw new Error('Container has no width'); }
  }
  const win = { Sigma, graphology: {}, getComputedStyle: () => ({ getPropertyValue: () => '', fontFamily: 'mono' }) };
  const doc = { documentElement: { classList: { contains: () => false } }, body: {} };
  const { api } = createGraphs(win, doc);
  const box = { id: 'map', offsetWidth: 600, setAttribute() {}, querySelector: () => null };
  const view = api.draw(box, 'k', () => ({ order: 1, size: 0 }));
  box.offsetWidth = 0;
  assert.doesNotThrow(() => view.sigma.resize());
});
