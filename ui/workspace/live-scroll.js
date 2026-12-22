// The live lines box of a recording meeting's Transcript tab scrolls on its own and is drawn
// again with the page and with each new line: it stays at its newest line unless the person
// scrolled up. Then their place is kept by line, not by pixels: the box goes on drawing from the
// first line it drew (`from`, so lines don't leave the top while they read), and the line at the
// top of the view is held where it was. Kept by meeting. A render that draws the box short (its
// lines are read again) says nothing about where it was, so the last place seen with lines to
// scroll is kept.
const NEAR_END = 40;

/** Where box `el` is: `'end'` at its newest line, else `{top, from, n, offset}`: its scrollTop,
 *  the first line drawn, and the line at the top of the view and how far below the top it is. */
export function placeOf(el) {
  if (el.scrollHeight - el.scrollTop - el.clientHeight < NEAR_END) return 'end';
  const rows = [...el.querySelectorAll('[data-live-n]')];
  const top = el.getBoundingClientRect().top;
  const at = rows.find(r => r.getBoundingClientRect().bottom > top);
  const n = r => Number(r?.dataset.liveN);
  return { top: el.scrollTop, from: rows.length ? n(rows[0]) : null, n: at ? n(at) : null, offset: at ? at.getBoundingClientRect().top - top : 0 };
}

/** Puts box `el` back at `at` (from `placeOf`): its newest line, or the same line as far below
 *  the top as it was (the old scrollTop when that line is no longer drawn). */
export function holdAt(el, at) {
  if (!at || at === 'end') {
    el.scrollTop = el.scrollHeight;
    return;
  }
  const row = Number.isFinite(at.n) ? el.querySelector(`[data-live-n="${at.n}"]`) : null;
  if (!row) {
    el.scrollTop = at.top;
    return;
  }
  const delta = row.getBoundingClientRect().top - el.getBoundingClientRect().top - at.offset;
  if (Math.abs(delta) >= 1) el.scrollTop += delta;
}

/** Each live box's place, by meeting. */
export function liveScroll() {
  const seen = {};
  return {
    capture(root) {
      for (const el of root.querySelectorAll('[data-live-lines]')) {
        if (el.scrollHeight <= el.clientHeight) continue;
        seen[el.dataset.liveLines] = placeOf(el);
      }
    },
    restore(root) {
      for (const el of root.querySelectorAll('[data-live-lines]')) holdAt(el, seen[el.dataset.liveLines]);
    },
    /** The first line meeting `id`'s box goes on drawing from while the person reads up, or null. */
    fromOf(id) {
      const at = seen[id];
      return at && at !== 'end' && Number.isFinite(at.from) ? at.from : null;
    },
    /** A box drawn again in place (a new line): its place now, kept for the next render. */
    note(el) {
      if (el.scrollHeight > el.clientHeight) seen[el.dataset.liveLines] = placeOf(el);
      return seen[el.dataset.liveLines] || 'end';
    },
  };
}
