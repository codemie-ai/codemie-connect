import test from 'node:test';
import assert from 'node:assert/strict';
import { markTabOverflow } from '../workspace/dock-controller.js';

function strip({ scrollWidth, clientWidth, scrollLeft = 0, selected = null }) {
  const classes = new Set();
  const scrolled = [];
  return {
    scrollWidth, clientWidth, scrollLeft,
    classList: {
      toggle: (name, on) => (on ? classes.add(name) : classes.delete(name)),
      contains: name => classes.has(name),
    },
    querySelector: sel => (sel === '.ws-dock-tab[aria-selected=true]' && selected ? { scrollIntoView: opts => scrolled.push(opts) } : null),
    scrolled,
  };
}

test('a tab strip wider than its section is marked so its edge fades', () => {
  const over = strip({ scrollWidth: 900, clientWidth: 600 });
  const fits = strip({ scrollWidth: 500, clientWidth: 600 });
  markTabOverflow({ querySelectorAll: () => [over, fits] });
  assert.equal(over.classList.contains('ws-pane-tabs-more'), true);
  assert.equal(fits.classList.contains('ws-pane-tabs-more'), false);
});

test('a strip scrolled to its end no longer fades', () => {
  const end = strip({ scrollWidth: 900, clientWidth: 600, scrollLeft: 300 });
  markTabOverflow({ querySelectorAll: () => [end] });
  assert.equal(end.classList.contains('ws-pane-tabs-more'), false);
});

test('the selected tab of an overflowing strip is scrolled into view', () => {
  const over = strip({ scrollWidth: 900, clientWidth: 600, selected: true });
  markTabOverflow({ querySelectorAll: () => [over] });
  assert.deepEqual(over.scrolled, [{ block: 'nearest', inline: 'nearest' }]);
});
