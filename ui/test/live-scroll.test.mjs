// The live lines box keeps its newest line in view across a render, and its place when the
// person scrolled up.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { liveScroll } from '../workspace/live-scroll.js';

const box = (id, { top, height = 1000, view = 300 }) => ({ dataset: { liveLines: id }, scrollTop: top, scrollHeight: height, clientHeight: view });
const root = (...boxes) => ({ querySelectorAll: () => boxes });

test('a box at its newest line goes back there after a render, more lines or not', () => {
  const live = liveScroll();
  live.capture(root(box('m1', { top: 700 })));
  const after = box('m1', { top: 0, height: 1400 });
  live.restore(root(after));
  assert.equal(after.scrollTop, 1400);
});

test('a box the person scrolled up keeps its place', () => {
  const live = liveScroll();
  live.capture(root(box('m1', { top: 120 })));
  const after = box('m1', { top: 0, height: 1400 });
  live.restore(root(after));
  assert.equal(after.scrollTop, 120);
});

test('a render that draws the box short does not forget the place', () => {
  const live = liveScroll();
  live.capture(root(box('m1', { top: 120 })));
  const short = box('m1', { top: 0, height: 200 });
  live.capture(root(short));
  live.restore(root(short));
  const full = box('m1', { top: 0, height: 1400 });
  live.capture(root(short));
  live.restore(root(full));
  assert.equal(full.scrollTop, 120);
});

test('a box seen the first time starts at its newest line', () => {
  const fresh = box('m2', { top: 0, height: 900 });
  liveScroll().restore(root(fresh));
  assert.equal(fresh.scrollTop, 900);
});
