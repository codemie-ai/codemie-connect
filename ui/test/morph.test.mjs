import { test } from 'node:test';
import assert from 'node:assert/strict';
import { morphChildren } from '../workspace/morph.js';

// A small document: elements with attributes and children, and text nodes; just the node methods
// morph.js uses.
class Node {
  constructor(nodeType, nodeName) {
    this.nodeType = nodeType;
    this.nodeName = nodeName;
    this.parentNode = null;
  }
}
class Text extends Node {
  constructor(value) {
    super(3, '#text');
    this.nodeValue = value;
  }
}
class Element extends Node {
  constructor(name, attrs = {}, children = []) {
    super(1, name.toUpperCase());
    this.attrs = new Map(Object.entries(attrs));
    this.childNodes = [];
    for (const c of children) this.appendChild(c);
  }
  get attributes() { return [...this.attrs].map(([name, value]) => ({ name, value })); }
  getAttribute(name) { return this.attrs.has(name) ? this.attrs.get(name) : null; }
  hasAttribute(name) { return this.attrs.has(name); }
  appendChild(c) {
    c.parentNode?.removeChild(c);
    c.parentNode = this;
    this.childNodes.push(c);
    return c;
  }
  removeChild(c) {
    this.childNodes.splice(this.childNodes.indexOf(c), 1);
    c.parentNode = null;
    return c;
  }
  replaceChild(fresh, old) {
    fresh.parentNode?.removeChild(fresh);
    this.childNodes[this.childNodes.indexOf(old)] = fresh;
    fresh.parentNode = this;
    old.parentNode = null;
    return old;
  }
  replaceChildren(...nodes) {
    for (const c of this.childNodes) c.parentNode = null;
    this.childNodes = [];
    for (const n of nodes) this.appendChild(n);
  }
}

const el = (name, attrs, ...children) => new Element(name, attrs, children.map(c => (typeof c === 'string' ? new Text(c) : c)));
const html = n => (n.nodeType === 3 ? n.nodeValue
  : `<${n.nodeName.toLowerCase()}${n.attributes.map(a => ` ${a.name}="${a.value}"`).join('')}>${n.childNodes.map(html).join('')}</${n.nodeName.toLowerCase()}>`);

// The shell as render() draws it: the menu, the top bar and the page.
const shell = ({ synced = '2 min ago', count = '3', page = 'Today' } = {}) => [
  el('aside', { class: 'ws-sidebar' },
    el('img', { class: 'ws-logo', src: 'logo.svg' }),
    el('nav', {}, el('button', { 'data-route': 'inbox' }, el('span', {}, 'Inbox'), el('small', { class: 'ws-count' }, count)))),
  el('header', { class: 'ws-topbar' }, el('span', { class: 'ws-sync-pill' }, `Synced ${synced}`)),
  el('main', { id: 'workspace-main' }, el('div', { class: `ws-page ws-page-${page.toLowerCase()}`, id: 'workspace-page' }, el('h1', {}, page))),
];
const draw = (live, parts) => morphChildren(live, el('div', {}, ...parts));

test('a redraw with the same markup keeps every node, so nothing blinks', () => {
  const root = el('div', { id: 'workspace-app' }, ...shell());
  const [aside, header, main] = root.childNodes;
  const logo = aside.childNodes[0];
  draw(root, shell());
  assert.deepEqual(root.childNodes, [aside, header, main]);
  assert.equal(aside.childNodes[0], logo, 'the logo picture is not loaded again');
});

test('a changed text changes in place; the menu around it stays', () => {
  const root = el('div', {}, ...shell());
  const [aside, header] = root.childNodes;
  const pill = header.childNodes[0];
  const text = pill.childNodes[0];
  draw(root, shell({ synced: '3 min ago', count: '4' }));
  assert.equal(root.childNodes[0], aside);
  assert.equal(header.childNodes[0], pill);
  assert.equal(pill.childNodes[0], text);
  assert.equal(text.nodeValue, 'Synced 3 min ago');
  assert.equal(aside.childNodes[1].childNodes[0].childNodes[1].childNodes[0].nodeValue, '4');
});

test('an element whose attributes changed is replaced; its parent stays', () => {
  const root = el('div', {}, ...shell({ page: 'Today' }));
  const main = root.childNodes[2];
  const page = main.childNodes[0];
  draw(root, shell({ page: 'Inbox' }));
  assert.equal(root.childNodes[2], main);
  assert.notEqual(main.childNodes[0], page, 'another page is drawn anew');
  assert.equal(main.childNodes[0].getAttribute('class'), 'ws-page ws-page-inbox');
});

test('an attribute a script changed since the last draw is put back by replacing the element', () => {
  // The click handler disables a button; a menu opened by hand carries `open`.
  const root = el('div', {}, el('button', { 'data-action': 'sync', disabled: '' }, 'Sync'), el('details', { open: '' }, 'More'));
  const [button, details] = root.childNodes;
  draw(root, [el('button', { 'data-action': 'sync' }, 'Sync'), el('details', {}, 'More')]);
  assert.notEqual(root.childNodes[0], button);
  assert.equal(root.childNodes[0].hasAttribute('disabled'), false);
  assert.notEqual(root.childNodes[1], details);
});

test('fields, frames and editable text are always drawn anew', () => {
  const parts = () => [el('input', { id: 'q', value: '' }), el('textarea', {}, ''), el('select', {}, el('option', {}, 'a')), el('iframe', { 'data-mail-frame': 'm1' }), el('div', { contenteditable: 'true' }, 'x'), el('template', {}, '')];
  const root = el('div', {}, ...parts());
  const before = [...root.childNodes];
  draw(root, parts());
  root.childNodes.forEach((n, i) => assert.notEqual(n, before[i], `${n.nodeName} is new`));
});

test('a different number of children is drawn anew together; a node kind that changed is replaced', () => {
  const root = el('ul', {}, el('li', {}, 'a'), el('li', {}, 'b'));
  const first = root.childNodes[0];
  morphChildren(root, el('ul', {}, el('li', {}, 'a'), el('li', {}, 'b'), el('li', {}, 'c')));
  assert.equal(root.childNodes.length, 3);
  assert.notEqual(root.childNodes[0], first);
  const box = el('p', {}, 'text');
  morphChildren(box, el('p', {}, el('b', {}, 'text')));
  assert.equal(box.childNodes[0].nodeName, 'B');
});

test('after a draw the page reads exactly as the new markup', () => {
  const root = el('div', {}, ...shell({ synced: 'now', count: '1', page: 'Today' }));
  const want = el('div', {}, ...shell({ synced: '5 min ago', count: '12', page: 'Meetings' }));
  const expected = want.childNodes.map(html).join('');
  morphChildren(root, want);
  assert.equal(root.childNodes.map(html).join(''), expected);
});
