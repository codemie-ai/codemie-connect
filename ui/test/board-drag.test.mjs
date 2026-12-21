// The board's drag over pointer events (attachBoardDrag), on a fake document: a card pressed and
// moved onto another column is dropped there, a press on the card's controls never drags, and a
// press that stays put is a click. HTML5 drag events never reach the page on macOS (the window's
// file-drop handler takes them), so the board must not depend on them.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { attachBoardDrag } from '../workspace/tasks-controller.js';

function classes() {
  const set = new Set();
  return { add: c => set.add(c), remove: c => set.delete(c), contains: c => set.has(c) };
}

function board() {
  const win = Object.assign(new EventTarget(), { navigator: {} });
  const col = { classList: classes() };
  const zone = {
    dataset: { drop: 'doing' },
    closest: sel => (sel === '.ws-task-col' ? col : sel.includes('[data-drop]') ? zone : null),
    querySelectorAll: () => [],
    querySelector: () => null,
    insertBefore: m => { m.parentNode = zone; },
  };
  const card = {
    dataset: { task: 'p1' },
    isConnected: true,
    classList: classes(),
    closest: sel => (sel === '.ws-task-board [data-task]' ? card : null),
  };
  const tools = { closest: sel => (sel === '.ws-task-board [data-task]' ? card : sel.includes('.ws-task-tools') ? tools : null) };
  const listeners = {};
  const doc = {
    defaultView: win,
    body: { classList: classes() },
    addEventListener: (type, fn) => { listeners[type] = fn; },
    // Over the In progress column from x 300 on; the To do column (no drop zone here) before it.
    elementFromPoint: x => (x >= 300 ? zone : null),
    querySelectorAll: () => [],
    createElement: () => ({ setAttribute() {}, remove() { this.parentNode = null; } }),
  };
  card.ownerDocument = doc;
  tools.ownerDocument = doc;
  const fire = (type, clientX, clientY) => {
    const ev = Object.assign(new Event(type, { cancelable: true }), { clientX, clientY });
    win.dispatchEvent(ev);
    return ev;
  };
  const press = (target, clientX, clientY) =>
    listeners.pointerdown({ pointerType: 'mouse', button: 0, clientX, clientY, target });
  return { card, tools, col, fire, press };
}

test('a card dragged onto another column is dropped there, as a Todoist task too', async () => {
  const b = board();
  const drops = [];
  const states = [];
  attachBoardDrag(b.card.ownerDocument, { onDrop: async (...a) => { drops.push(a); } }, { dragging: on => states.push(on) });
  b.press(b.card, 100, 100);
  b.fire('pointermove', 200, 100);
  assert.equal(b.card.classList.contains('ws-dragging'), true, 'the card shows it is dragged');
  b.fire('pointermove', 320, 100);
  assert.equal(b.col.classList.contains('ws-drop-on'), true, 'the column under it lights up');
  b.fire('pointerup', 320, 100);
  assert.deepEqual(drops, [['p1', 'doing', null]]);
  assert.deepEqual(states, [true, false]);
  assert.equal(b.card.classList.contains('ws-dragging'), false);
});

test('a press on the card controls, or one that stays put, drops nothing', () => {
  const b = board();
  const drops = [];
  attachBoardDrag(b.card.ownerDocument, { onDrop: async (...a) => { drops.push(a); } });
  b.press(b.tools, 100, 100);
  b.fire('pointermove', 320, 100);
  b.fire('pointerup', 320, 100);
  b.press(b.card, 100, 100);
  b.fire('pointermove', 101, 100);
  b.fire('pointerup', 101, 100);
  assert.deepEqual(drops, []);
});

test('a card released outside every column is not dropped', () => {
  const b = board();
  const drops = [];
  attachBoardDrag(b.card.ownerDocument, { onDrop: async (...a) => { drops.push(a); } });
  b.press(b.card, 100, 100);
  b.fire('pointermove', 200, 100);
  b.fire('pointerup', 200, 100);
  assert.deepEqual(drops, []);
});
