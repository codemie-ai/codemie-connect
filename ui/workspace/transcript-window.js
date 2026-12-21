// Long transcripts drawn a window at a time. A call of a few hours is thousands of lines: drawn
// whole, every page render parsed, styled and laid out some 22,000 elements and the window froze
// (4,414 lines: ~200 ms a render in Chromium, more in WebKit, several renders a click). A
// transcript of more than CHUNK rows is drawn as chunks of CHUNK rows; a chunk's rows wait in a
// <template> (parsed, never styled or laid out) inside a box of their height, and only the chunks
// near the scrolled view are filled in.
//
// `linesBox` and `rowEstimate` are pure (the views call them). `transcriptWindows` is app.js's
// side: it fills and empties chunks as the person scrolls, remembers each chunk's measured
// height, and keeps the line at the top of the view in place through a page render.
import { escapeHtml as e } from './store.js';

/** Rows in a chunk; a transcript of this many rows or fewer is drawn whole, as before. */
export const CHUNK = 100;

/**
 * A row's height in px, guessed before it is drawn: the speaker's name unless the row continues
 * the last one, about 60 characters a line of 21 px, and a 28 px button per task. A guess only
 * sizes the chunks not drawn yet; a drawn chunk's measured height replaces it.
 */
export function rowEstimate(text, same = false, tasks = 0) {
  return (same ? 12 : 40) + Math.max(1, Math.ceil(String(text ?? '').length / 60)) * 21 + tasks * 28;
}

/**
 * The transcript's lines box. `rows` are `{html, est}` in order; `key` names what is drawn (the
 * meeting, the source, the speaker and the search), so heights measured for one view are not
 * used for another; `empty` shows when there are no rows.
 *
 * A long one has "Show every line" before it (`id`: the meeting): a screen reader, the keyboard
 * and select-all reach only what is drawn, so `whole` draws every row with its buttons, slower.
 */
export function linesBox(rows, key, empty = '', { id = '', whole = false } = {}) {
  if (!rows.length) return `<div class="ws-card ws-mtg-lines">${empty}</div>`;
  if (rows.length <= CHUNK) return `<div class="ws-card ws-mtg-lines">${rows.map(r => r.html).join('')}</div>`;
  // The label stays and `aria-pressed` says the state, so focus stays on the button through the render.
  const all = `<p class="ws-mtg-tr-win ws-muted">${whole ? 'Every line is drawn, so the page is slower.' : 'A long transcript: its lines are drawn as you scroll.'} <button type="button" class="ws-link" data-action="meeting-transcript-whole" data-id="${e(id)}" aria-pressed="${whole}" title="Draws every line with its buttons, for a screen reader, moving with the keyboard or copying it all">Show every line</button></p>`;
  if (whole) return `${all}<div class="ws-card ws-mtg-lines">${rows.map(r => r.html).join('')}</div>`;
  let chunks = '';
  for (let k = 0; k * CHUNK < rows.length; k++) {
    const part = rows.slice(k * CHUNK, (k + 1) * CHUNK);
    const est = Math.round(part.reduce((n, r) => n + (Number(r.est) || 0), 0));
    chunks += `<div class="ws-mtg-chunk" data-chunk="${k}" data-est="${est}" style="height:${est}px"><template>${part.map(r => r.html).join('')}</template></div>`;
  }
  return `${all}<div class="ws-card ws-mtg-lines ws-mtg-lines-win" data-tr-key="${e(key)}">${chunks}</div>`;
}

const BOX = '.ws-mtg-lines-win';

/**
 * The window's side. `margin`: how many view heights above and below the view are kept drawn;
 * chunks further than `keep` view heights away are emptied again, so a transcript scrolled end
 * to end never holds more than a few chunks.
 */
export function transcriptWindows({ margin = 1, keep = 3 } = {}) {
  /** `<key>|<width>` → chunk → measured px. A new width (a wider section) measures again. */
  const measured = new Map();
  /** `<key>` → the row at the top of the view and how far below the top it was, px; only what
   *  the last `capture` saw, so a transcript opened again later starts where its render puts it. */
  let anchors = new Map();
  const scrollers = new WeakMap();
  const sizesOf = box => {
    const id = `${box.dataset.trKey}|${Math.round(box.clientWidth)}`;
    if (!measured.has(id)) {
      // Each search typed is a view of its own: only the newest few are kept.
      if (measured.size >= 40) measured.delete(measured.keys().next().value);
      measured.set(id, new Map());
    }
    return measured.get(id);
  };
  const chunksOf = box => [...box.children].filter(c => c.classList.contains('ws-mtg-chunk'));
  const filled = chunk => chunk.dataset.filled === '1';
  const holds = (chunk, id) => !!chunk.querySelector(':scope > template')?.content.querySelector(`#${CSS.escape(id)}`);

  /** The element the box scrolls in: its nearest ancestor that scrolls up and down. */
  function scrollerOf(box) {
    if (scrollers.has(box)) return scrollers.get(box);
    let found = document.scrollingElement;
    for (let el = box.parentElement; el; el = el.parentElement) {
      const y = getComputedStyle(el).overflowY;
      if (y === 'auto' || y === 'scroll') { found = el; break; }
    }
    scrollers.set(box, found);
    return found;
  }

  /** Empties `out` (each keeps its height) and draws `into`, then measures what it drew: every
   *  read of a height before the writes, and one layout for the new rows. */
  function change(box, into, out = []) {
    const sizes = sizesOf(box);
    const heights = out.map(c => c.offsetHeight);
    out.forEach((chunk, i) => {
      for (const node of [...chunk.childNodes]) if (node.nodeName !== 'TEMPLATE') node.remove();
      delete chunk.dataset.filled;
      chunk.style.height = `${heights[i]}px`;
      sizes.set(chunk.dataset.chunk, heights[i]);
    });
    const drawn = into.filter(chunk => {
      const tpl = chunk.querySelector(':scope > template');
      if (!tpl || filled(chunk)) return false;
      chunk.append(tpl.content.cloneNode(true));
      chunk.dataset.filled = '1';
      chunk.style.height = '';
      return true;
    });
    for (const chunk of drawn) sizes.set(chunk.dataset.chunk, chunk.offsetHeight);
  }

  /** The first drawn row whose bottom is below the top of the view, and its offset from that top. */
  function anchorOf(box, scroller) {
    const top = scroller.getBoundingClientRect().top;
    for (const row of box.querySelectorAll('.ws-mtg-chunk[data-filled] > .ws-mtg-line[id]')) {
      const r = row.getBoundingClientRect();
      if (r.bottom > top) return { id: row.id, offset: r.top - top };
    }
    return null;
  }

  /** Scrolls so that the anchor row is as far below the top of the view as it was. */
  function hold(box, scroller, anchor) {
    if (!anchor) return;
    const row = box.querySelector(`#${CSS.escape(anchor.id)}`);
    if (!row) return;
    const delta = row.getBoundingClientRect().top - scroller.getBoundingClientRect().top - anchor.offset;
    if (Math.abs(delta) >= 1) scroller.scrollTop += delta;
  }

  /** Fills the chunks near the view and empties those far from it, the top row held in place. */
  function update(box) {
    const scroller = scrollerOf(box);
    if (!scroller || !box.isConnected || !scroller.clientHeight) return;
    // A fill changes the heights below it, which can bring the next chunk near: a few rounds.
    for (let round = 0; round < 4; round++) {
      const view = scroller.getBoundingClientRect();
      const near = view.height * margin;
      const far = view.height * keep;
      const into = [];
      const out = [];
      // A chunk holding keyboard focus or a selection stays drawn, so neither is lost.
      const sel = getSelection();
      const kept = [document.activeElement, ...(sel && !sel.isCollapsed ? [sel.anchorNode, sel.focusNode] : [])].filter(Boolean);
      for (const chunk of chunksOf(box)) {
        const r = chunk.getBoundingClientRect();
        if (r.bottom > view.top - near && r.top < view.bottom + near) {
          if (!filled(chunk)) into.push(chunk);
        } else if ((r.bottom < view.top - far || r.top > view.bottom + far) && filled(chunk) && !kept.some(n => chunk.contains(n))) {
          out.push(chunk);
        }
      }
      if (!into.length && !out.length) return;
      const anchor = anchorOf(box, scroller);
      change(box, into, out);
      hold(box, scroller, anchor);
    }
  }

  return {
    /** Before a page render: the row at the top of each transcript's view. */
    capture(root) {
      anchors = new Map();
      for (const box of root.querySelectorAll(BOX)) {
        const scroller = scrollerOf(box);
        const anchor = scroller && scroller.clientHeight ? anchorOf(box, scroller) : null;
        if (anchor) anchors.set(box.dataset.trKey, anchor);
      }
    },
    /** After a page render and its scroll restore: the chunks sized as measured, the ones near the
     *  view drawn, and the row that was at the top of the view back there. */
    settle(root) {
      for (const box of root.querySelectorAll(BOX)) {
        const sizes = sizesOf(box);
        for (const chunk of chunksOf(box)) {
          const px = sizes.get(chunk.dataset.chunk);
          if (px !== undefined && !filled(chunk)) chunk.style.height = `${px}px`;
        }
        const scroller = scrollerOf(box);
        const anchor = anchors.get(box.dataset.trKey);
        if (anchor && scroller) {
          change(box, chunksOf(box).filter(c => !filled(c) && holds(c, anchor.id)));
          hold(box, scroller, anchor);
        }
        update(box);
      }
    },
    /** Draws the chunk holding line `id` (an element id), so it can be scrolled to. */
    reveal(root, id) {
      for (const box of root.querySelectorAll(BOX)) change(box, chunksOf(box).filter(c => !filled(c) && holds(c, id)));
    },
    /** Focus moved to `target`: in a chunk, the chunks before and after it are drawn too, so Tab
     *  and Shift+Tab go on through the transcript, not past it (the top row held in place). */
    focused(target) {
      const chunk = target?.closest?.('.ws-mtg-chunk');
      const box = chunk?.parentElement;
      if (!box?.matches(BOX)) return;
      const into = [chunk.previousElementSibling, chunk.nextElementSibling].filter(c => c?.classList.contains('ws-mtg-chunk') && !filled(c));
      if (!into.length) return;
      const scroller = scrollerOf(box);
      const anchor = scroller ? anchorOf(box, scroller) : null;
      change(box, into);
      if (scroller) hold(box, scroller, anchor);
    },
    /** Takes class `cls` off line `id`, drawn or waiting in its template (a chunk drawn again
     *  would otherwise bring it back). */
    unmark(root, id, cls) {
      root.querySelector(`#${CSS.escape(id)}`)?.classList.remove(cls);
      for (const tpl of root.querySelectorAll(`${BOX} > .ws-mtg-chunk > template`)) tpl.content.querySelector(`#${CSS.escape(id)}`)?.classList.remove(cls);
    },
    /** Something scrolled (or the window resized): the transcripts in `root` follow. */
    scrolled(root) {
      for (const box of root.querySelectorAll(BOX)) update(box);
    },
  };
}
