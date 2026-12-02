// Compact's Meetings side panel, wired to the page (meeting-panel-dom.js), over a small fake page:
// the divider (drag, keys, double-click, locked), the section's width (an observer, the width the
// divider says, narrow and wide without a draw) and where each part is scrolled to.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { attachMeetingPanel, attachMeetingScroll, centreIn, gripKey } from '../workspace/meeting-panel-dom.js';

test('the divider’s keys move it 20 px within its limits', () => {
  assert.equal(gripKey('ArrowLeft', 360, 1200), 380);
  assert.equal(gripKey('ArrowRight', 310, 1200), 300);
  assert.equal(gripKey('ArrowLeft', 470, 900), 473);
  assert.equal(gripKey('Enter', 360, 1200), null);
});

test('the divider’s keys stop at 600 px, and stay whole in a section that isn’t', () => {
  assert.equal(gripKey('ArrowLeft', 590, 1600), 600);
  assert.equal(gripKey('ArrowRight', 600, 1600), 580);
  assert.equal(gripKey('ArrowLeft', 470, 900.9), 473);
  assert.equal(gripKey('ArrowUp', 360, 1200), null);
});

/** An element as far as this code looks at one. `find` maps a selector to what it finds. */
function element({ data = {}, classes = [], width = 100, find = {}, up = [] } = {}) {
  const attrs = {};
  const vars = {};
  const el = {
    dataset: data, width, shown: true, isConnected: true, focused: 0, tabIndex: 0, id: '', clientHeight: 100, scrollTop: 0,
    style: { getPropertyValue: name => vars[name] || '', setProperty: (name, value) => { vars[name] = value; } },
    getAttribute: name => attrs[name] ?? null,
    setAttribute: (name, value) => { attrs[name] = String(value); },
    getBoundingClientRect: () => ({ width: el.width, height: 20, top: el.top || 0 }),
    getClientRects: () => (el.shown ? [{}] : []),
    matches: sel => classes.includes(sel),
    closest: sel => (classes.includes(sel) ? el : el.inside?.matches(sel) ? el.inside : up.find(x => x.matches(sel)) || null),
    contains: x => !!x && (x === el || x.inside === el),
    querySelector: sel => [].concat(find[sel] || [])[0] || null,
    querySelectorAll: sel => [].concat(find[sel] || []),
  };
  return el;
}

const SECTION = '.ws-mtg-meeting-section';
const GRIP = '.ws-mtg-grip';
const BODY = '.ws-mtg-body';
const NARROW = '.ws-mtg-narrow-tabs [role="tab"]';
const ON = '[aria-selected="true"]';

/** The panel wired to a fake page whose section is `width` px, with `w` drawn from what is saved. */
function page({ width = 1200, w = 360, locked = false } = {}) {
  const win = Object.assign(new EventTarget(), { navigator: {}, observers: [] });
  win.ResizeObserver = class {
    constructor(run) { this.run = run; this.seen = []; win.observers.push(this); }
    observe(el) { this.seen.push(el); }
    disconnect() { this.seen = []; }
  };
  const doc = Object.assign(new EventTarget(), { defaultView: win, body: { classList: { add() {}, remove() {} } }, activeElement: null });
  const t = { doc, win, locked, saved: [], log: [], on: width < 760, tab: 'summary' };
  /** What is drawn now; `draw()` makes it all anew, as a draw does. */
  t.draw = () => {
    const grip = element({ classes: [GRIP] });
    const tabs = ['summary', 'items', 'transcript', 'files'].map(tab => element({ data: { tab } }));
    const body = element({ data: { narrow: 'summary' } });
    body.style.setProperty('--ws-mtg-panel-w', `${t.w}px`);
    const places = Object.fromEntries(['summary', 'more', 'side', 'open', 'menu'].map(k => [k, element()]));
    const section = element({
      classes: [SECTION], width: t.section?.width ?? width,
      find: {
        [BODY]: body, [GRIP]: grip, [NARROW]: tabs, '.ws-mtg-tabs [aria-selected="true"]': places.summary,
        '.ws-mtg-tabs .ws-mtg-more': places.more, '.ws-mtg-side-tabs [role="tab"][aria-selected="true"]': places.side,
        '.ws-mtg-panel-open': places.open, '.ws-mtg-strip > .ws-menu > summary': places.menu,
      },
    });
    const { querySelector } = section;
    section.querySelector = sel => (sel === `${NARROW}${ON}` ? tabs.find(x => x.getAttribute('aria-selected') === 'true') || null : querySelector(sel));
    for (const el of [grip, body, ...tabs, ...Object.values(places)]) {
      el.inside = section;
      el.ownerDocument = doc;
      el.focus = () => { if (el.shown) doc.activeElement = el; };
    }
    Object.assign(t, { grip, tabs, body, places, section });
  };
  t.w = w;
  t.draw();
  doc.querySelector = sel => (!t.section ? null : sel === SECTION ? t.section : sel === GRIP || sel === `${SECTION} ${GRIP}` ? t.grip : null);
  const panel = { get: () => ({}), set: patch => { t.saved.push(patch); t.log.push('saved'); } };
  t.ui = attachMeetingPanel(doc, {
    panel, locked: () => t.locked, nudge: () => { t.log.push('nudge'); }, dragging: on => { t.log.push(on ? 'hold' : 'let go'); },
    used: () => { t.log.push('used'); }, narrowTab: () => t.tab, crossed: () => { t.log.push('crossed'); },
    resized: to => {
      t.measured = to;
      const on = to < 760;
      if (on === t.on) return false;
      t.on = on;
      return true;
    },
  });
  t.drawn = () => t.ui.drawn();
  t.drawn();
  const send = (type, target, more) => {
    const ev = Object.assign(new Event(type, { cancelable: true }), more);
    Object.defineProperty(ev, 'target', { value: target });
    doc.dispatchEvent(ev);
    return ev;
  };
  t.send = send;
  t.press = () => send('pointerdown', t.grip, { pointerType: 'mouse', button: 0, clientX: 500, clientY: 10 });
  t.move = clientX => { win.dispatchEvent(Object.assign(new Event('pointermove', { cancelable: true }), { clientX, clientY: 10 })); };
  t.up = clientX => { win.dispatchEvent(Object.assign(new Event('pointerup'), { clientX, clientY: 10 })); };
  t.escape = () => { win.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { key: 'Escape' })); };
  t.key = (key, more = {}) => send('keydown', t.grip, { key, ...more });
  t.double = () => send('dblclick', t.grip);
  t.resize = to => { t.section.width = to; win.observers.forEach(o => { if (o.seen.length) o.run(); }); };
  t.shows = () => [t.body.style.getPropertyValue('--ws-mtg-panel-w'), t.grip.getAttribute('aria-valuenow'), t.grip.getAttribute('aria-valuemax')];
  t.narrow = () => [t.body.dataset.narrow, ...t.tabs.filter(x => x.getAttribute('aria-selected') === 'true' && x.tabIndex === 0).map(x => x.dataset.tab), t.tabs.filter(x => x.getAttribute('aria-selected') === 'true' || x.tabIndex === 0).length];
  t.log.length = 0;
  return t;
}

test('a drag changes only the drawn width and what the divider says, and saves it once at its end', () => {
  const t = page();
  t.press();
  t.move(499);
  assert.deepEqual([t.log, t.shows()], [[], ['360px', '360', '600']], 'a pixel isn’t a drag');
  t.move(440);
  assert.deepEqual([t.log, t.saved, t.shows()], [['used', 'hold'], [], ['420px', '420', '600']]);
  t.move(100);
  assert.deepEqual(t.shows(), ['600px', '600', '600']);
  t.move(900);
  assert.deepEqual([t.shows(), t.saved], [['300px', '300', '600'], []]);
  t.up(460);
  assert.deepEqual([t.shows(), t.saved, t.log], [['400px', '400', '600'], [{ w: 400 }], ['used', 'hold', 'saved', 'let go']], 'saved before draws are let go');
  t.move(300);
  assert.deepEqual(t.shows(), ['400px', '400', '600'], 'it has ended');
});

test('Escape in a drag goes back to the starting width, and saves nothing', () => {
  for (const end of ['Escape', 'where it began']) {
    const t = page({ width: 900, w: 600 });
    assert.deepEqual(t.shows(), ['600px', '473', '473'], 'drawn narrower than saved');
    t.press();
    t.move(540);
    assert.deepEqual(t.shows(), ['433px', '433', '473']);
    if (end === 'Escape') t.escape();
    else t.up(500);
    assert.deepEqual([t.shows(), t.saved, t.log], [['600px', '473', '473'], [], ['used', 'hold', 'let go']], end);
  }
});

test('a drag follows the section’s width and what a draw put in place before it started; a second press starts none', () => {
  const t = page();
  t.press();
  t.draw();
  t.drawn();
  t.move(450);
  assert.equal(t.shows()[0], '410px', 'the divider drawn now');
  t.press();
  t.section.width = 800;
  t.move(300);
  assert.deepEqual(t.shows(), ['373px', '373', '373']);
  t.up(300);
  assert.deepEqual([t.saved, t.log.filter(x => x === 'hold').length, t.log.filter(x => x === 'let go').length], [[{ w: 373 }], 1, 1]);
  // Gone by the time it would start.
  const gone = page();
  gone.press();
  gone.section = null;
  gone.move(400);
  gone.up(400);
  assert.deepEqual([gone.log, gone.saved], [[], []]);
});

test('the keys and a double-click save at once; what changes nothing saves nothing', () => {
  const t = page();
  assert.equal(t.key('ArrowLeft').defaultPrevented, true);
  assert.deepEqual([t.saved, t.shows(), t.log], [[{ w: 380 }], ['380px', '380', '600'], ['used', 'saved']]);
  t.key('ArrowRight');
  t.key('ArrowRight', { shiftKey: true });
  assert.deepEqual(t.saved.map(x => x.w), [380, 360, 340]);
  for (const more of [{ metaKey: true }, { ctrlKey: true }, { altKey: true }]) t.key('ArrowLeft', more);
  for (const key of ['Enter', 'ArrowUp', 'Home', ' ']) assert.equal(t.key(key).defaultPrevented, false, key);
  assert.deepEqual([t.saved.length, t.log.length], [3, 6], 'other keys do nothing');
  t.double();
  t.double();
  assert.deepEqual([t.saved.slice(3), t.shows()[0], t.log.slice(6)], [[{ w: 360 }], '360px', ['used', 'saved', 'used']]);
  // Drawn narrower than saved: ← can't make it wider, → starts from the width drawn.
  const small = page({ width: 900, w: 600 });
  small.key('ArrowLeft');
  assert.deepEqual([small.saved, small.shows(), small.log], [[], ['600px', '473', '473'], ['used']], 'used, without a change');
  small.key('ArrowRight');
  assert.deepEqual(small.saved, [{ w: 453 }]);
});

test('locked, a drag, the keys and a double-click say so and change nothing', () => {
  const t = page({ locked: true });
  t.press();
  t.up(500);
  assert.deepEqual(t.log, [], 'a click says nothing');
  t.press();
  t.move(400);
  t.move(300);
  t.up(300);
  assert.deepEqual(t.log, ['nudge']);
  t.key('ArrowLeft');
  t.key('ArrowRight');
  t.key('Enter');
  t.double();
  assert.deepEqual([t.log, t.saved, t.shows()], [['nudge', 'nudge', 'nudge', 'nudge'], [], ['360px', '360', '600']]);
});

test('presses, keys and double-clicks elsewhere do nothing', () => {
  const t = page();
  const { grip } = t;
  t.grip = t.places.summary;
  t.press();
  t.move(300);
  t.up(300);
  t.key('ArrowLeft');
  t.double();
  t.grip = grip;
  assert.deepEqual([t.log, t.saved, t.shows()[0]], [[], [], '360px']);
});

test('one observer follows the section drawn now; each draw and resize updates what the divider says', () => {
  const t = page();
  assert.deepEqual([t.win.observers.length, t.measured], [1, 1200]);
  const first = t.section;
  t.draw();
  t.drawn();
  assert.deepEqual([t.win.observers.length, t.win.observers[0].seen.length, t.win.observers[0].seen[0] === t.section, t.section === first], [1, 1, true, false]);
  t.drawn();
  assert.equal(t.win.observers[0].seen.length, 1, 'observed once');
  t.resize(800.5);
  assert.deepEqual([t.measured, t.shows(), t.log], [800.5, ['360px', '360', '373'], []], 'the saved width stays');
  t.resize(780);
  assert.deepEqual(t.shows(), ['360px', '353', '353']);
  // Not laid out: not narrow.
  t.resize(0);
  assert.equal(t.measured, 780);
  t.section = null;
  t.drawn();
  assert.equal(t.win.observers[0].seen.length, 0, 'no section, nothing observed');
});

test('crossing 760 px sets what narrow shows without a draw, on the draw itself too', () => {
  const t = page();
  t.resize(759);
  assert.deepEqual([t.narrow(), t.log], [['summary', 'summary', 1], ['crossed']]);
  t.resize(700);
  assert.deepEqual(t.log, ['crossed'], 'only as it crosses');
  t.resize(760);
  assert.deepEqual([t.narrow(), t.log.length], [['summary', 'summary', 1], 2]);
  // The tab a link opened before the section was first known to be narrow.
  t.tab = 'transcript';
  t.section.width = 700;
  t.draw();
  t.drawn();
  assert.deepEqual([t.narrow(), t.log.length], [['side', 'transcript', 1], 2], 'the draw restores and reads by itself');
});

test('focus on something hidden by the crossing goes to the tab shown; other focus, and the editor’s, stays', () => {
  const t = page();
  const hide = (...els) => [t.tabs, t.places.side, t.grip, t.places.open].flat().forEach(x => { x.shown = !els.includes(x); });
  /** Crosses to `width` with `el` focused and `hidden` hidden; `was` is what narrow showed. */
  const cross = (width, el, hidden, was = 'summary') => {
    t.resize(width === 700 ? 900 : 700);
    t.body.dataset.narrow = was;
    t.doc.activeElement = el;
    hide(...hidden);
    t.resize(width);
    return t.doc.activeElement;
  };
  const wideOnly = [t.grip, t.places.side, t.places.open];
  assert.equal(cross(700, t.grip, wideOnly), t.tabs[0]);
  assert.equal(cross(700, t.places.side, wideOnly), t.tabs[0]);
  assert.equal(cross(700, t.places.summary, wideOnly), t.places.summary, 'still there');
  assert.equal(cross(900, t.tabs[0], [...t.tabs, t.places.open]), t.places.summary, 'from Summary: the summary tab');
  assert.equal(cross(900, t.tabs[2], [...t.tabs, t.places.open], 'side'), t.places.side, 'from a panel tab: the panel’s');
  assert.equal(cross(900, t.tabs[2], [...t.tabs, t.places.side], 'side'), t.places.summary, 'closed: the summary tab');
  t.places.summary.shown = false;
  assert.equal(cross(900, t.tabs[0], [...t.tabs]), t.places.more, 'under More');
  t.places.more.shown = false;
  assert.equal(cross(900, t.tabs[0], [...t.tabs, t.places.open]), t.places.side, 'while editing: the panel’s');
  assert.equal(cross(900, t.tabs[0], [...t.tabs, t.places.side]), t.places.open, 'or "Side panel"');
  assert.equal(cross(900, t.tabs[0], [...t.tabs, t.places.side, t.places.open]), t.places.menu, 'or ⋯');
  const editor = Object.assign(element(), { id: 'meeting-doc-editor', inside: t.section, shown: false });
  assert.equal(cross(700, editor, wideOnly), editor);
  const outside = Object.assign(element(), { shown: false });
  assert.equal(cross(700, outside, wideOnly), outside, 'not in the section');
});

test('what the browser took the focus from as it was hidden counts, until something else is used', () => {
  const cases = {
    nothing: [() => {}, true], 'a focus since': [t => t.send('focusin', t.places.summary), false], 'a press since': [t => t.send('pointerdown', t.places.summary), false],
    'a key since': [t => t.send('keydown', t.body, { key: 'a' }), false], 'still shown': [() => {}, false], 'gone to something': [() => {}, false],
    'a draw since, in this one': [t => { t.grip.isConnected = false; t.draw(); t.drawn(); }, true],
  };
  for (const [name, [then, moves]] of Object.entries(cases)) {
    const t = page();
    t.doc.activeElement = t.doc.body;
    t.grip.shown = name === 'still shown';
    t.send('focusout', t.grip, { relatedTarget: name === 'gone to something' ? t.places.summary : null });
    t.grip.shown = false;
    then(t);
    t.resize(700);
    assert.equal(t.doc.activeElement, moves ? t.tabs[0] : t.doc.body, name);
    t.doc.activeElement = t.doc.body;
    t.resize(900);
    assert.equal(t.doc.activeElement, t.doc.body, `${name}: once`);
    // Somewhere else, the editor: it stays.
    for (const [where, el] of [['another section', Object.assign(element(), { shown: false })], ['the editor', Object.assign(element(), { id: 'meeting-doc-editor', inside: t.section, shown: false })]]) {
      t.send('focusout', el, { relatedTarget: null });
      t.doc.activeElement = t.doc.body;
      t.resize(700);
      assert.equal(t.doc.activeElement, t.doc.body, `${name}: ${where}`);
      t.resize(900);
    }
  }
});

// ---------------------------------------------------------------- scrolling

/** The scroll positions over a fake page. */
function scrolling() {
  const doc = new EventTarget();
  const t = { key: null, boxes: [], editor: null };
  doc.querySelectorAll = () => t.boxes;
  doc.querySelector = () => t.editor;
  /** A box that scrolls `limit` px, while it is laid out. */
  t.scroller = (limit = 1000, data = {}) => {
    let top = 0;
    const el = element({ data });
    return Object.defineProperty(el, 'scrollTop', {
      get: () => (el.clientHeight ? top : 0),
      set: y => { if (el.clientHeight) top = Math.max(0, Math.min(y, limit)); },
    });
  };
  /** New boxes, by their keys and how far they scroll. */
  t.show = list => { t.boxes = Object.entries(list).map(([key, limit]) => t.scroller(limit, { scroll: key })); };
  t.ui = attachMeetingScroll(doc, { editorKey: () => t.key });
  /** A draw of `list`, as app.js makes one. */
  t.draw = list => { t.ui.save(); t.show(list); t.ui.restore(); };
  t.tops = () => t.boxes.map(x => x.scrollTop);
  t.scrolled = el => { const ev = new Event('scroll'); Object.defineProperty(ev, 'target', { value: el }); doc.dispatchEvent(ev); };
  return t;
}

test('each key keeps its own place through draws, whatever was drawn between', () => {
  const t = scrolling();
  t.draw({ 'main|a|x': 1000, 'items|a': 1000 });
  [t.boxes[0].scrollTop, t.boxes[1].scrollTop] = [300, 40];
  t.draw({ 'main|a|x': 1000, 'files|a': 1000 });
  assert.deepEqual(t.tops(), [300, 0]);
  t.boxes[1].scrollTop = 90;
  t.draw({ 'main|a|y': 1000, 'items|a': 1000 });
  assert.deepEqual(t.tops(), [0, 40]);
  t.draw({ 'main|b|x': 1000, 'items|b': 1000 });
  assert.deepEqual(t.tops(), [0, 0]);
  t.draw({});
  t.draw({ 'main|a|x': 1000, 'files|a': 1000 });
  assert.deepEqual(t.tops(), [300, 90]);
  t.boxes[0].scrollTop = 0;
  t.draw({ 'main|a|x': 1000 });
  assert.deepEqual(t.tops(), [0], 'the top is a place too');
});

test('a place is kept on its scroll event, without a draw; other scrolls aren’t', () => {
  const t = scrolling();
  t.draw({ 'main|a|x': 1000 });
  t.boxes[0].scrollTop = 300;
  t.scrolled(t.boxes[0]);
  // Gone before anything saves it.
  t.show({ 'main|a|x': 1000 });
  t.ui.restore();
  assert.deepEqual(t.tops(), [300]);
  t.boxes[0].scrollTop = 500;
  t.scrolled(element());
  t.show({ 'main|a|x': 1000 });
  t.ui.restore();
  assert.deepEqual(t.tops(), [300]);
});

test('a placeholder too short for the place, and a hidden part, don’t lose it', () => {
  const t = scrolling();
  t.draw({ 'main|a|x': 1000 });
  t.boxes[0].scrollTop = 300;
  t.draw({ 'main|a|x': 0 });
  t.scrolled(t.boxes[0]);
  t.draw({ 'main|a|x': 120 });
  assert.deepEqual(t.tops(), [120]);
  t.draw({ 'main|a|x': 1000 });
  assert.deepEqual(t.tops(), [300]);
  // Hidden (no height), also as the browser tells of a scroll to 0 and as it is drawn again.
  t.boxes[0].clientHeight = 0;
  t.scrolled(t.boxes[0]);
  t.ui.save();
  t.ui.restore();
  t.boxes[0].clientHeight = 200;
  t.boxes[0].scrollTop = 0;
  t.ui.restore();
  assert.deepEqual(t.tops(), [300], 'shown again without a draw');
});

test('the side panel’s place is its tab panel’s', () => {
  const t = scrolling();
  const draw = () => {
    t.ui.save();
    const box = t.scroller();
    t.boxes = [element({ data: { scroll: 'items|a' }, classes: ['.ws-mtg-side'], find: { '.ws-mtg-detail': box } })];
    t.ui.restore();
    return box;
  };
  const first = draw();
  first.scrollTop = 70;
  assert.equal(draw().scrollTop, 70);
});

test('the editor’s place is kept until its edit ends', () => {
  const t = scrolling();
  const draw = key => {
    t.ui.save();
    t.key = key;
    t.editor = key ? t.scroller() : null;
    t.ui.restore();
    return t.editor;
  };
  draw('editor|a|x').scrollTop = 260;
  assert.equal(draw('editor|a|x').scrollTop, 260);
  // Not on screen, its edit still open: another meeting, another page.
  t.ui.save();
  t.editor = null;
  t.ui.restore();
  assert.equal(draw('editor|a|x').scrollTop, 260);
  draw(null);
  assert.equal(draw('editor|a|x').scrollTop, 0, 'a new edit');
  t.editor.scrollTop = 50;
  draw('editor|a|y');
  assert.equal(draw('editor|a|x').scrollTop, 0, 'an edit of another document came between');
  // Another edit opened before the draw: its editor doesn't get the one drawn before.
  t.editor.scrollTop = 280;
  t.key = 'editor|a|y';
  assert.equal(draw('editor|a|y').scrollTop, 0);
});

test('a line is scrolled to the middle of its box, and nothing else is', () => {
  const box = Object.assign(element(), { clientHeight: 300, scrollTop: 100, top: 50 });
  const line = Object.assign(element(), { top: 600 });
  line.closest = sel => (sel === '.ws-mtg-detail' ? box : null);
  line.scrollIntoView = () => assert.fail('scrollIntoView scrolls what is around the box too');
  centreIn(line);
  assert.equal(box.scrollTop, 100 + (600 - 50) - (300 - 20) / 2);
});
