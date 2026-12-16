// The live lines box of a recording meeting's Transcript tab scrolls on its own and is drawn
// again with the page: it stays at its newest line across a render unless the person scrolled up
// (then its place stays), kept by meeting. A render that draws the box short (its lines are read
// again) says nothing about where it was, so the last place seen with lines to scroll is kept.
const NEAR_END = 40;

/** Where each live box is, by meeting: `'end'` at its newest line, else its scrollTop. */
export function liveScroll() {
  const seen = {};
  return {
    capture(root) {
      for (const el of root.querySelectorAll('[data-live-lines]')) {
        if (el.scrollHeight <= el.clientHeight) continue;
        seen[el.dataset.liveLines] = el.scrollHeight - el.scrollTop - el.clientHeight < NEAR_END ? 'end' : el.scrollTop;
      }
    },
    restore(root) {
      for (const el of root.querySelectorAll('[data-live-lines]')) {
        const at = seen[el.dataset.liveLines];
        el.scrollTop = typeof at === 'number' ? at : el.scrollHeight;
      }
    },
  };
}
