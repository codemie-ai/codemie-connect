// The live lines box keeps its newest line in view across a render, and the person's line when
// they scrolled up.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { liveScroll, placeOf, holdAt } from '../workspace/live-scroll.js';
import { LIVE_KEEP, LIVE_SHOWN, liveRows } from '../workspace/view-meeting-sources.js';

/** A box of rows `ns` (each ROW px tall, the box at the top of the window) scrolled to `top`. */
const ROW = 50;
const VIEW = 300;
function box(id, ns, top = 0) {
  const el = {
    dataset: { liveLines: id }, scrollTop: top, clientHeight: VIEW, ns,
    get scrollHeight() { return el.ns.length * ROW; },
    getBoundingClientRect: () => ({ top: 0, bottom: VIEW }),
    querySelectorAll: () => el.ns.map(rowOf),
    querySelector: sel => { const n = Number(/data-live-n="(\d+)"/.exec(sel)?.[1]); return el.ns.includes(n) ? rowOf(n) : null; },
  };
  const rowOf = n => {
    const y = el.ns.indexOf(n) * ROW - el.scrollTop;
    return { dataset: { liveN: String(n) }, getBoundingClientRect: () => ({ top: y, bottom: y + ROW }) };
  };
  return el;
}
const root = (...boxes) => ({ querySelectorAll: () => boxes });
const range = (a, b) => Array.from({ length: b - a }, (_, i) => a + i);

test('a box at its newest line goes back there after a render, more lines or not', () => {
  const live = liveScroll();
  live.capture(root(box('m1', range(0, 20), 20 * ROW - VIEW)));
  const after = box('m1', range(0, 28));
  live.restore(root(after));
  assert.equal(after.scrollTop, after.scrollHeight);
  assert.equal(live.fromOf('m1'), null, 'at the end the box shows the newest lines');
});

test('a box the person scrolled up keeps their line, though lines left its top', () => {
  const live = liveScroll();
  // Reading line 8, 20 px above the view's top; the box drew lines 0–39.
  const before = box('m1', range(0, 40), 8 * ROW + 20);
  live.capture(root(before));
  assert.equal(live.fromOf('m1'), 0, 'it goes on drawing from its first line');
  // Drawn again from line 3 (say a cap moved it): line 8 is now the sixth row.
  const after = box('m1', range(3, 60));
  live.restore(root(after));
  assert.equal(after.scrollTop, 5 * ROW + 20);
});

test('a render that draws the box short does not forget the place', () => {
  const live = liveScroll();
  live.capture(root(box('m1', range(0, 40), 120)));
  const short = box('m1', range(0, 2));
  live.capture(root(short));
  live.restore(root(short));
  const full = box('m1', range(0, 40));
  live.capture(root(short));
  live.restore(root(full));
  assert.equal(full.scrollTop, 120);
});

test('a box seen the first time starts at its newest line', () => {
  const fresh = box('m2', range(0, 18));
  liveScroll().restore(root(fresh));
  assert.equal(fresh.scrollTop, 18 * ROW);
});

test('the place is the line at the top of the view; without it the old scrollTop', () => {
  const el = box('m1', range(10, 50), 3 * ROW + 5);
  assert.deepEqual(placeOf(el), { top: 3 * ROW + 5, from: 10, n: 13, offset: -5 });
  const gone = box('m1', range(30, 50));
  holdAt(gone, { top: 155, from: 10, n: 13, offset: -5 });
  assert.equal(gone.scrollTop, 155);
});

test('read up, the live rows go on from the reader\'s first line, the newest LIVE_KEEP at most', () => {
  const lines = n => Array.from({ length: n }, (_, i) => ({ n: i, at: i, who: 'Taylor Morgan', text: `live ${i}` }));
  const first = html => Number(/data-live-n="(\d+)"/.exec(html)[1]);
  // At the end: the newest LIVE_SHOWN.
  assert.equal(first(liveRows(lines(450), 0, 'UTC')), 450 - LIVE_SHOWN);
  // Read up from line 250: new lines come below, none leave the top.
  assert.equal(first(liveRows(lines(450), 0, 'UTC', 250)), 250);
  assert.equal(first(liveRows(lines(520), 0, 'UTC', 250)), 250);
  assert.match(liveRows(lines(520), 0, 'UTC', 250), /250 earlier lines/);
  // Far back: the newest LIVE_KEEP.
  assert.equal(first(liveRows(lines(1000), 0, 'UTC', 250)), 1000 - LIVE_KEEP);
  // A pin later than the newest LIVE_SHOWN never shows fewer.
  assert.equal(first(liveRows(lines(450), 0, 'UTC', 440)), 450 - LIVE_SHOWN);
});
