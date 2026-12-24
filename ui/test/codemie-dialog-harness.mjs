// Opens one of Connect's CodeMie dialogs in the window's real `openModal` over a small document
// (mini-dom.mjs), so a test ticks, presses and reads what a person would. Rust is `peek`.
import { afterEach } from 'node:test';
import assert from 'node:assert/strict';
import { installDocument } from './mini-dom.mjs';
import { openModal } from '../workspace/ui.js';
import { createCodemieDialogs } from '../plugins/codemie-dialogs.js';

export const document = installDocument();
// A test that fails leaves no dialog for the next one.
afterEach(() => { for (const dialog of document.querySelectorAll('dialog')) dialog.close(); });
export const settle = () => new Promise(resolve => setImmediate(resolve));
export const failed = (code, message = code) => Object.assign(new Error(message), { code });

/** A clock of the test's own, and frames that are drawn as it goes: `pass(ms)`. */
export function clock(t) {
  let time = 5000;
  t.mock.timers.enable({ apis: ['setTimeout'] });
  t.mock.method(performance, 'now', () => time);
  return ms => {
    document.draw();
    for (let i = 0; i < ms; i += 10) { time += 10; t.mock.timers.tick(10); }
  };
}

const BLOCKS = new Set(['P', 'LI', 'DIV', 'BUTTON', 'H2', 'H3', 'LABEL', 'SMALL']);
/** The text a person sees, a line for each block; what is hidden is left out. */
export function read(el) {
  if (!el.childNodes) return el.textContent;
  if (el.hidden) return '';
  return el.childNodes.map(read).join('') + (BLOCKS.has(el.tagName) ? '\n' : '');
}

/** What a person reads before the first element of `selector`. */
export function above(dialog, selector) {
  const end = dialog.querySelector(selector);
  assert.ok(end, `no ${selector} in:\n${read(dialog)}`);
  let there = false;
  let text = '';
  (function go(el) {
    there ||= el === end;
    if (there || el.hidden) return;
    if (!el.childNodes) { text += el.textContent; return; }
    el.childNodes.forEach(go);
    if (!there && BLOCKS.has(el.tagName)) text += '\n';
  })(dialog);
  return text;
}
/** What somebody else decides the length of: the calls, and lists and texts of any kind. */
export const THEIRS = '.ws-cm-calls, .ws-cm-lines, .ws-cm-paths, .ws-cm-files, .ws-cm-text';

/** `peek(ask)` gives the value Rust would, or throws. Its questions are in `asked`. */
export function show(kind, facts, { peek = async ask => assert.fail(`asked ${JSON.stringify(ask)}`), early = false } = {}) {
  const asked = [];
  const page = new AbortController();
  const choice = createCodemieDialogs({ openModal }).open(kind, facts, {
    signal: page.signal,
    peek: async ask => { asked.push(ask); return { value: await peek(ask) }; },
  });
  choice.catch(() => {});
  const dialog = document.querySelectorAll('dialog').at(-1);
  // As if the moment had passed in which a dialog takes no yes.
  if (dialog && !early) dialog.armedAt = -Infinity;
  const all = selector => dialog.querySelectorAll(selector);
  const one = (selector, words) => {
    const found = all(selector).filter(el => read(el).includes(words));
    assert.equal(found.length, 1, `${found.length} of ${selector} “${words}” in:\n${read(dialog)}`);
    return found[0];
  };
  return {
    dialog, choice, asked, page, all,
    text: () => read(dialog).replace(/[ \n]*\n[ \n]*/g, '\n').replace(/ {2,}/g, ' '),
    button: words => one('button', words),
    box: words => one('label', words).querySelector('input'),
    get main() { return dialog.querySelector('[type=submit]'); },
    press: async words => { one('button', words).click(); await settle(); },
    // By hand, so after the moment in which a dialog takes no tick.
    tick: async words => { if (!early) dialog.armedAt = -Infinity; one('label', words).querySelector('input').click(); await settle(); },
    submit: async () => { if (!early) dialog.armedAt = -Infinity; dialog.querySelector('[type=submit]').click(); await settle(); },
    close: () => dialog.close(),
  };
}
