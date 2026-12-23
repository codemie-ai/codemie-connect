// A small document for tests of dialogs: enough of the DOM for `openModal` and for scripts that
// draw with `innerHTML` and listen for clicks, so a test can press what a person presses and read
// what they read. It parses the markup, so text that was escaped stays text and text that wasn't
// becomes an element a test can find; markup it can't read is an error, never text. No styles, and
// no layout and no pointer but what a test sets (`offsetHeight`, `hover`); `node:test` has no DOM of its own.

import assert from 'node:assert/strict';

const VOID = new Set(['input', 'br', 'img', 'hr', 'path', 'rect', 'circle', 'line', 'meta', 'link']);
const ENTITIES = { '&amp;': '&', '&lt;': '<', '&gt;': '>', '&quot;': '"', '&#39;': "'" };
const decode = text => text.replace(/&(?:amp|lt|gt|quot|#39);/g, c => ENTITIES[c]);
const kebab = name => name.replace(/[A-Z]/g, c => `-${c.toLowerCase()}`);

/** Links of a node that nothing prints: all of the document hangs on each, and Node compares what a
 *  failed test prints line by line, which took more memory than a computer has. */
const unseen = (node, links) => { for (const [key, value] of Object.entries(links)) Object.defineProperty(node, key, { value, writable: true, enumerable: false }); };

class Text {
  constructor(value) { this.value = value; unseen(this, { parentNode: null }); }
  get textContent() { return this.value; }
}

/** `input[type=text]:not(:disabled)`: one part of a selector, as a check of an element. */
function compound(selector) {
  const checks = [];
  let rest = selector;
  while (rest) {
    let m;
    if ((m = /^:not\(((?:[^()])*)\)/.exec(rest))) { const inner = compound(m[1]); checks.push(el => !inner(el)); }
    else if ((m = /^\[([\w-]+)(?:=(?:"([^"]*)"|([^\]"]*)))?\]/.exec(rest))) { const [, name, quoted, bare] = m; const value = quoted ?? bare; checks.push(el => (value === undefined ? el.hasAttribute(name) : el.getAttribute(name) === value)); }
    else if ((m = /^\.([\w-]+)/.exec(rest))) { const [, name] = m; checks.push(el => el.className.split(/\s+/).includes(name)); }
    else if ((m = /^#([\w-]+)/.exec(rest))) { const [, id] = m; checks.push(el => el.getAttribute('id') === id); }
    else if ((m = /^:(checked|disabled|hover)/.exec(rest))) { const [, state] = m; checks.push(el => el[state] === true); }
    else if ((m = /^[\w-]+/.exec(rest))) { const [name] = m; checks.push(el => el.localName === name); }
    else throw new Error(`mini-dom can't read the selector ${selector}`);
    rest = rest.slice(m[0].length);
  }
  return el => checks.every(check => check(el));
}
function selects(el, selector) {
  return selector.split(',').some(one => {
    const parts = one.trim().split(/\s+/).map(compound);
    if (!parts.pop()(el)) return false;
    let at = el.parentNode;
    while (parts.length && at) { if (at instanceof Element && parts.at(-1)(at)) parts.pop(); at = at.parentNode; }
    return !parts.length;
  });
}

export class Element {
  constructor(name, document) {
    Object.assign(this, { localName: name, tagName: name.toUpperCase(), attrs: new Map(), style: {}, offsetHeight: 0, scrollTop: 0 });
    const dataset = new Proxy(this, {
      get: (el, key) => el.getAttribute(`data-${kebab(String(key))}`) ?? undefined,
      set: (el, key, value) => { el.setAttribute(`data-${kebab(key)}`, value); return true; },
      has: (el, key) => el.hasAttribute(`data-${kebab(String(key))}`),
      deleteProperty: (el, key) => { el.removeAttribute(`data-${kebab(key)}`); return true; },
    });
    unseen(this, { document, parentNode: null, childNodes: [], heard: [], dataset });
  }

  getAttribute(name) { return this.attrs.get(name) ?? null; }
  hasAttribute(name) { return this.attrs.has(name); }
  setAttribute(name, value) { this.attrs.set(name, String(value)); }
  removeAttribute(name) { this.attrs.delete(name); }
  toggleAttribute(name, on = !this.hasAttribute(name)) { if (on) this.setAttribute(name, ''); else this.removeAttribute(name); }
  get className() { return this.getAttribute('class') || ''; }
  set className(value) { this.setAttribute('class', value); }
  get type() { return this.getAttribute('type') || ''; }
  get name() { return this.getAttribute('name') || ''; }
  get value() { return this.typed ?? this.getAttribute('value') ?? (this.type === 'checkbox' ? 'on' : ''); }
  set value(text) { this.typed = String(text); }
  get checked() { return this.ticked ?? this.hasAttribute('checked'); }
  set checked(on) { this.ticked = !!on; }
  get disabled() { return this.hasAttribute('disabled'); }
  /** What is off can't keep the focus. */
  set disabled(on) { this.toggleAttribute('disabled', !!on); if (on) this.blurs(); }
  get hidden() { return this.hasAttribute('hidden'); }
  set hidden(on) { this.toggleAttribute('hidden', !!on); }

  get children() { return this.childNodes.filter(c => c instanceof Element); }
  get textContent() { return this.childNodes.map(c => c.textContent).join(''); }
  set textContent(value) { this.replace([new Text(String(value))]); }
  set innerHTML(html) { this.replace(parse(html, this.document)); }
  insertAdjacentHTML(where, html) {
    if (where !== 'beforeend') throw new Error(`mini-dom can't insert ${where}`);
    this.append(...parse(html, this.document));
  }
  replace(nodes) {
    for (const c of [...this.childNodes]) this.drop(c);
    this.append(...nodes);
  }
  append(...nodes) { for (const n of nodes) { n.parentNode?.drop(n); n.parentNode = this; this.childNodes.push(n); } }
  drop(node) { if (node instanceof Element) node.blurs(); this.childNodes = this.childNodes.filter(c => c !== node); node.parentNode = null; }
  /** The focus is nowhere when what has it goes. */
  blurs() { if (this.contains(this.document.activeElement)) this.document.activeElement = this.document.body; }
  remove() { this.parentNode?.drop(this); }
  get all() { return this.children.flatMap(c => [c, ...c.all]); }
  querySelectorAll(selector) { return this.all.filter(el => selects(el, selector)); }
  querySelector(selector) { return this.querySelectorAll(selector)[0] ?? null; }
  matches(selector) { return selects(this, selector); }
  closest(selector) { return selects(this, selector) ? this : this.parentNode instanceof Element ? this.parentNode.closest(selector) : null; }
  contains(el) { return el === this || this.all.includes(el); }
  scrollIntoView() {}
  getBoundingClientRect() { return { top: 0, bottom: 1 }; }
  focus() { if (!this.disabled) this.document.activeElement = this; }

  addEventListener(type, run, options) { this.heard.push({ type, run, once: options?.once }); }
  removeEventListener(type, run) { this.heard = this.heard.filter(h => h.type !== type || h.run !== run); }
  /** Runs what listens for `type` here and, as events bubble, in what this is in. */
  fire(type, more = {}) {
    const event = { type, target: this, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, stopPropagation() {}, ...more };
    for (let el = this; el instanceof Element; el = el.parentNode) {
      el[`on${type}`]?.(event);
      for (const h of [...el.heard]) if (h.type === type) { if (h.once) el.removeEventListener(type, h.run); h.run(event); }
    }
    return event;
  }
  /** A press: nothing on what is off. `detail` is how many clicks of the pointer it ends, 0 for the
   *  keyboard. A click that is prevented changes no box. */
  click(detail = 1) {
    if (this.disabled) return;
    this.focus();
    const group = this.type === 'radio' ? this.closest('form').querySelectorAll(`input[name="${this.name}"]`) : [this];
    const were = group.map(el => el.checked);
    if (this.type === 'checkbox') this.checked = !this.checked;
    if (this.type === 'radio') { for (const other of group) other.checked = false; this.checked = true; }
    if (this.fire('click', { detail }).defaultPrevented) { if (this.localName === 'input') group.forEach((el, i) => { el.checked = were[i]; }); return; }
    if (this.localName === 'input') { this.fire('input'); this.fire('change'); }
    if (this.type === 'submit') this.closest('form').onsubmit({ submitter: this, preventDefault() {} });
  }
  /** Types into a field, as one change. */
  type_(text) { this.value = text; this.fire('input'); }

  // A <form>'s and a <dialog>'s own.
  get elements() { return this.querySelectorAll('input, button, textarea, select'); }
  get willValidate() { return this.localName === 'input' && !this.disabled; }
  checkValidity() { return !(this.hasAttribute('required') && !this.value); }
  get open() { return this.hasAttribute('open'); }
  showModal() { this.setAttribute('open', ''); }
  close() { if (this.open) { this.removeAttribute('open'); this.fire('close'); } }
}

function parse(html, document) {
  const root = new Element('template', document);
  let at = root;
  for (const { 1: comment, 2: end, 3: name, 4: attrs, 5: text, 6: odd, index } of html.matchAll(/(<!--.*?-->)|<\/([\w-]+)\s*>|<([a-z][\w-]*)((?:[\s/]+[^\s"'<>/=]+(?:="[^"]*"|='[^']*'|=[^\s"'>]+)?)*)[\s/]*>|([^<]+|<(?![a-z/!?]))|(<)/gis)) {
    if (comment) continue;
    if (odd) throw new Error(`mini-dom can't read ${html.slice(index, index + 80)}`);
    if (text !== undefined) { at.append(new Text(decode(text))); continue; }
    if (end) {
      if (at.localName !== end.toLowerCase()) throw new Error(`mini-dom: </${end}> closes <${at.localName}> in ${html.slice(0, 200)}`);
      at = at.parentNode;
      continue;
    }
    const el = new Element(name.toLowerCase(), document);
    for (const [, key, double, single, bare] of attrs.matchAll(/([^\s"'<>/=]+)(?:="([^"]*)"|='([^']*)'|=([^\s"'>]+))?/g)) el.setAttribute(key.toLowerCase(), decode(double ?? single ?? bare ?? ''));
    at.append(el);
    if (!VOID.has(el.localName)) at = el;
  }
  if (at !== root) throw new Error(`mini-dom: <${at.localName}> isn't closed`);
  return [...root.childNodes];
}

const brief = el => (el instanceof Element
  ? `<${[el.localName, ...[...el.attrs].filter(([key]) => /^(id|name|data-.*)$/.test(key)).map(([key, value]) => `${key}="${value.slice(0, 40)}"`)].join(' ')}>` : String(el));
/** Whether this is that very element, or both are `null`. Never `assert.equal` two elements: see `unseen`. */
export function sameElement(actual, expected, why = 'another element') {
  if (actual !== expected) assert.fail(`${why}: ${brief(actual)}, not ${brief(expected)}`);
}

/** Puts a document where scripts look for one; `openModal` works after it. It draws only when a test
 *  says so (`document.draw()`), as a window nobody sees draws nothing. */
export function installDocument() {
  const document = { createElement: name => new Element(name, document) };
  document.body = document.createElement('body');
  document.activeElement = document.body;
  document.querySelector = selector => document.body.querySelector(selector);
  document.querySelectorAll = selector => document.body.querySelectorAll(selector);
  globalThis.document = document;
  let frames = new Map();
  let nth = 0;
  globalThis.requestAnimationFrame = run => { frames.set(++nth, run); return nth; };
  globalThis.cancelAnimationFrame = id => { frames.delete(id); };
  document.draw = (times = 2) => {
    for (let i = 0; i < times; i++) { const now = [...frames.values()]; frames = new Map(); for (const run of now) run(performance.now()); }
  };
  // Node's own takes no form.
  globalThis.FormData = class {
    constructor(form) { this.form = form; }
    get(name) {
      const field = this.form.elements.find(el => el.name === name && (!['checkbox', 'radio'].includes(el.type) || el.checked));
      return field ? field.value : null;
    }
  };
  return document;
}
