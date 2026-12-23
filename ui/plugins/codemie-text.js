// What somebody else wrote, as Connect's CodeMie dialogs draw it: names, paths, and the text of
// files and arguments. Its author may want it to look like Connect's own words, to hide a part of
// it, or to push that part or a button out of sight. So it is never HTML, characters nobody sees
// are shown, blanks are counted instead of drawn, and all of it stands in a look of its own that
// Connect's words don't have. A long text is drawn a part at a time. No DOM access at import.
import { icon } from '../workspace/icons.js';
import { escapeHtml } from '../workspace/store.js';
import { button } from '../workspace/ui.js';

/** How much of a text is drawn at once, in characters. */
export const PART = 32_000;
/** The most pairs of lines that are compared one by one. */
const PAIRS = 4_000_000;

/** Characters nobody sees, or that turn the text around: control, format (zero-width, direction,
 *  tags), separators, lone surrogates, fillers and variation selectors. */
const UNSEEN = '\\p{Cc}\\p{Cf}\\p{Cs}\\p{Zl}\\p{Zp}\\p{Default_Ignorable_Code_Point}\\u2800';
/** In a name a picture keeps its variation selector. */
const IN_NAME = new RegExp(`(\\p{Extended_Pictographic}[\\ufe0e\\ufe0f])|[${UNSEEN}]+`, 'gu');
/** In a text tabs stay; its lines are taken apart before. */
const IN_TEXT = new RegExp(`(?:(?!\\t)[${UNSEEN}])+`, 'gu');
/** Blanks and tabs, and nothing that could be a message to a program or an agent. */
const EMPTY = /^[\p{Zs}\t]*$/u;
const GAP = /([\p{Zs}\t]{100,})/u;

/** Characters as codes; the same one many times is counted. */
function codes(run) {
  const chars = [...run];
  let out = '';
  for (let i = 0, n; i < chars.length; i += n) {
    n = 1;
    while (chars[i + n] === chars[i]) n++;
    const code = `\\u{${chars[i].codePointAt(0).toString(16)}}`;
    out += n > 4 ? `${code}×${n}` : code.repeat(n);
  }
  return out;
}

/** Marks pile up on a letter, over the lines around it: four are enough for any script. */
const unpiled = text => text.replace(/\p{M}{5,}/gu, run => { const marks = [...run]; return marks.slice(0, 4).join('') + codes(marks.slice(4)); });

/** A name as text of a dialog: nothing of it is HTML, hidden, or a gap that parts it in two. */
export const shown = fact => escapeHtml(unpiled(String(fact ?? '')
  .replace(IN_NAME, (run, picture) => picture ?? codes(run))
  .replace(/\s{5,}/gu, codes)));

/** Connect's own words in these dialogs. */
export const line = html => `<p class="ws-modal-text">${html}</p>`;
export const warning = html => `<p class="ws-inline-note ws-warning">${icon('alert')}<span>${html}</span></p>`;
export const head = words => `<h3 class="ws-cm-head">${words}</h3>`;

/** Names and paths by others stand in this, everywhere and nothing else does. An isolate, so
 *  letters written from right to left turn none of Connect's words around. */
const said = html => `<bdi class="ws-cm-said" dir="ltr">${html}</bdi>`;
const NAMELESS = '<i class="ws-cm-note">no name</i>';
export const unreadable = () => new Error('Connect can’t read what came. Try again');
/** What went wrong, in Connect's words; a name from the disk or the server may be in them. */
export const failure = e => shown(e?.message || e);

export const named = fact => (String(fact ?? '').trim() ? said(shown(fact)) : NAMELESS);

/** A path: each part an isolate too, or two folders could change places. */
export const pathed = path => (String(path ?? '').trim()
  ? said(String(path).split(/([/\\])/).map((part, i) => (i % 2 ? shown(part) : `<bdi dir="ltr">${shown(part)}</bdi>`)).join('')) : NAMELESS);

const number = n => n.toLocaleString('en-US');
export const count = (n, one, many = `${one}s`) => `${number(n)} ${n === 1 ? one : many}`;
export const sizeOf = n => (!n ? 'empty' : n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`);

/** A line in Connect's words within somebody's text. */
const note = words => `<i class="ws-cm-note">${words}</i>`;

/** A text with its lines and tabs. More than three empty lines, and a long gap in a line, are
 *  counted: they would push what follows out of sight. */
export function written(text) {
  const rows = [];
  let empty = [];
  const flush = () => {
    if (empty.length > 3) rows.push(note(`${number(empty.length)} empty lines`));
    else rows.push(...empty);
    empty = [];
  };
  for (const line of text.replaceAll('\r\n', '\n').split('\n')) {
    if (EMPTY.test(line)) { empty.push(line); continue; }
    flush();
    rows.push(line.split(GAP).map((part, i) => (i % 2 ? note(`${number(part.length)} blanks`) : escapeHtml(unpiled(part.replace(IN_TEXT, codes))))).join(''));
  }
  flush();
  return rows.join('\n');
}

/** The next part of a text and what follows it. It ends with a line, else between two letters. */
function part(text) {
  if (text.length <= PART) return [text, ''];
  const line = text.lastIndexOf('\n', PART - 1) + 1;
  const end = line || PART - (/[\ud800-\udbff\r]/.test(text[PART - 1]) ? 1 : 0);
  return [text.slice(0, end), text.slice(end)];
}

/** Whether this is a page of a file from there on: `{text, from, next, size, odd, binary}`, places
 *  in bytes, `next` null at the end. */
export const isPage = (page, from) => typeof page?.text === 'string' && page.from === from && Number.isInteger(page.size)
  && (page.next === null || (Number.isInteger(page.next) && page.next > from)) && typeof page.odd === 'boolean' && typeof page.binary === 'boolean';

/**
 * Draws a text into `box`, a part at a time, with “Show more” until its end. `page` is `{text}`, or
 * the first page of a file with `load(from)` for the others. `end` is called once, when all of it
 * was drawn, and never when a part didn't come. `label` is Connect's word for it.
 */
export function showText(box, page, { label, load, end = () => {} }) {
  let { text: rest, next = null, size = 0 } = page;
  box.innerHTML = `<div class="ws-cm-text" role="region" tabindex="0" aria-label="${escapeHtml(label)}"></div>
    <p class="ws-cm-more"><span role="status"></span>${button('Show more', { size: 'sm', attrs: { 'data-more': true } })}</p>`;
  const [text, foot, says, more] = ['.ws-cm-text', '.ws-cm-more', '.ws-cm-more span', '[data-more]'].map(s => box.querySelector(s));
  const draw = () => {
    const [now, later] = part(rest);
    rest = later;
    text.insertAdjacentHTML('beforeend', `<div class="ws-cm-part">${written(now.replace(/\r?\n$/, ''))}</div>`);
    if (rest || next !== null) {
      says.textContent = `About ${sizeOf((next === null ? 0 : size - next) + new TextEncoder().encode(rest).length)} more`;
      return;
    }
    if (document.activeElement === more) text.focus();
    foot.remove();
    end();
  };
  more.onclick = async () => {
    if (rest) return draw();
    more.disabled = true;
    try {
      const page = await load(next);
      if (!isPage(page, next)) throw unreadable();
      ({ text: rest, next, size } = page);
      more.disabled = false;
      more.focus();
      draw();
    } catch (e) {
      says.innerHTML = failure(e);
      more.disabled = false;
    }
  };
  draw();
}

/** Two texts line by line: runs of `[sign, lines]`, with ' ' for lines in both, '-' for those only
 *  in `was` and '+' for those only in `now`. */
export function compare(was, now) {
  const a = was.split('\n');
  const b = now.split('\n');
  const most = Math.min(a.length, b.length);
  let first = 0;
  while (first < most && a[first] === b[first]) first++;
  let last = 0;
  while (last < most - first && a.at(-1 - last) === b.at(-1 - last)) last++;
  const x = a.slice(first, a.length - last);
  const y = b.slice(first, b.length - last);
  const runs = [];
  const add = (sign, line) => { if (runs.at(-1)?.[0] === sign) runs.at(-1)[1].push(line); else runs.push([sign, [line]]); };
  a.slice(0, first).forEach(line => add(' ', line));
  let i = 0;
  let j = 0;
  if (x.length * y.length <= PAIRS) {
    // The longest row of lines that both have, from each pair of places on.
    const wide = y.length + 1;
    const best = new Uint16Array((x.length + 1) * wide);
    for (let p = x.length - 1; p >= 0; p--) {
      for (let q = y.length - 1; q >= 0; q--) {
        best[p * wide + q] = x[p] === y[q] ? best[(p + 1) * wide + q + 1] + 1 : Math.max(best[(p + 1) * wide + q], best[p * wide + q + 1]);
      }
    }
    while (i < x.length && j < y.length) {
      if (x[i] === y[j]) { add(' ', x[i]); i++; j++; }
      else if (best[(i + 1) * wide + j] >= best[i * wide + j + 1]) add('-', x[i++]);
      else add('+', y[j++]);
    }
  }
  x.slice(i).forEach(line => add('-', line));
  y.slice(j).forEach(line => add('+', line));
  a.slice(a.length - last).forEach(line => add(' ', line));
  return runs;
}

/** What `compare` found, as HTML: lines that go and lines that come, each run under Connect's word
 *  for it, and long runs of the same lines counted. */
export function differences(was, now) {
  const run = (kind, word, lines) => `<div class="${kind}">${word ? `<b class="ws-cm-note">${word}: ${count(lines.length, 'line')}</b>` : ''}${written(lines.join('\n'))}</div>`;
  return compare(was, now).map(([sign, lines]) => {
    if (sign === '-') return run('ws-cm-removed', 'Removed', lines);
    if (sign === '+') return run('ws-cm-added', 'Added', lines);
    if (lines.length <= 8) return run('ws-cm-same', '', lines);
    return `<div class="ws-cm-same">${written(lines.slice(0, 3).join('\n'))}\n${note(`${number(lines.length - 6)} lines are the same`)}\n${written(lines.slice(-3).join('\n'))}</div>`;
  }).join('');
}
