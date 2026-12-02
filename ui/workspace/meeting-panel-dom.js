// Compact's Meetings side panel, wired to the page (spec
// 2026-12-01-compact-meetings-side-panel-design.md §§ 2, 3, 9 and 10): the divider's drag, keys and
// double-click, the section's width (what the divider says, and narrow or wide, both without a
// draw), and where each part of a meeting is scrolled to. The rules are in meeting-panel-model.js.
import { PANEL, fitPanel } from './meeting-panel-model.js';
import { trackPress } from './press.js';

const SECTION = '.ws-mtg-meeting-section';
const GRIP = '.ws-mtg-grip';
const BODY = '.ws-mtg-body';
const WIDTH = '--ws-mtg-panel-w';
const EDITOR = 'meeting-doc-editor';
const NARROW_TABS = '.ws-mtg-narrow-tabs [role="tab"]';
const SIDE_TAB = '.ws-mtg-side-tabs [role="tab"][aria-selected="true"]';
/** The summary's tab, or More ▾ when it is under that. */
const SUMMARY_TAB = ['.ws-mtg-tabs [aria-selected="true"]', '.ws-mtg-tabs .ws-mtg-more'];
/** "Side panel" and ⋯, where there is no tab. */
const NO_TAB = ['.ws-mtg-panel-open', '.ws-mtg-strip > .ws-menu > summary'];

/** The panel's width, in whole pixels, when it is asked to be `w` in a section `section` wide. */
const fit = (w, section) => Math.floor(fitPanel(Math.min(Math.round(w), PANEL.max), section));

/** The width the key `key` on the divider gives a panel drawn `shown` wide: ← is wider and →
 *  narrower. Null for other keys. */
export function gripKey(key, shown, sectionWidth) {
  const step = { ArrowLeft: PANEL.step, ArrowRight: -PANEL.step }[key];
  return step ? fit(shown + step, sectionWidth) : null;
}

/**
 * Wires the side panel on `doc`. `panel` is its store: `set({w})` saves a width, and what it saves
 * is drawn. `resized(width)` takes the section's width and answers whether it just became narrow
 * or wide; `narrowTab()` is what a narrow section shows then, and `crossed()` is told once the
 * page shows it, except in a draw (`drawn`). `dragging(on)` holds draws during a drag. With
 * `locked()` the divider does nothing but `nudge()`; otherwise `used()` is told of each use.
 * Call `drawn()` after each draw, before anything in it is focused or scrolled.
 */
export function attachMeetingPanel(doc, { panel, resized, dragging, locked, nudge, narrowTab = () => 'summary', used = () => {}, crossed = () => {} }) {
  const widthOf = el => el.getBoundingClientRect().width;
  const seen = el => el.getClientRects().length > 0;
  /** The divider drawn now, with its section and body, or null. */
  const parts = () => {
    const section = doc.querySelector(SECTION);
    const grip = section?.querySelector(GRIP);
    const body = section?.querySelector(BODY);
    return grip && body ? { section, grip, body } : null;
  };
  /** The width asked for, as drawn: it can be more than fits. */
  const asked = ({ body }) => Number.parseFloat(body.style.getPropertyValue(WIDTH)) || PANEL.w;
  const shown = at => fit(asked(at), widthOf(at.section));
  /** The divider says the width drawn and the largest that fits. */
  function say(at) {
    at.grip.setAttribute('aria-valuemax', fit(PANEL.max, widthOf(at.section)));
    at.grip.setAttribute('aria-valuenow', shown(at));
  }
  function put(at, w) {
    at.body.style.setProperty(WIDTH, `${w}px`);
    say(at);
  }
  function save(at, w) {
    put(at, w);
    panel.set({ w });
  }

  // ---------------------------------------------------------------- the divider

  let held = false;
  const onGrip = ev => !!ev.target.closest?.(GRIP);

  doc.addEventListener('pointerdown', ev => {
    if (held || !onGrip(ev)) return;
    let at;
    let before;
    let start;
    let w;
    const end = () => {
      held = false;
      dragging(false);
    };
    trackPress(ev, {
      threshold: 2,
      cursor: 'ew',
      onStart: () => {
        if (locked()) {
          nudge();
          return false;
        }
        // A draw may have replaced the divider that was pressed.
        at = parts();
        if (!at) return false;
        held = true;
        used();
        dragging(true);
        before = asked(at);
        start = shown(at);
        w = start;
        return true;
      },
      onMove: (to, { dx }) => {
        w = fit(start - dx, widthOf(at.section));
        put(at, w);
      },
      onEnd: () => {
        // Dropped where it began, the saved width stays, which can be more than fits here.
        if (w === start) put(at, before);
        else save(at, w);
        end();
      },
      onCancel: () => {
        put(at, before);
        end();
      },
    });
  });

  doc.addEventListener('keydown', ev => {
    if (held || !onGrip(ev) || ev.metaKey || ev.ctrlKey || ev.altKey) return;
    const at = parts();
    const now = at && shown(at);
    const w = at && gripKey(ev.key, now, widthOf(at.section));
    if (w === null) return;
    ev.preventDefault();
    if (locked()) {
      nudge();
      return;
    }
    used();
    if (w !== now) save(at, w);
  });

  doc.addEventListener('dblclick', ev => {
    const at = !held && onGrip(ev) ? parts() : null;
    if (!at) return;
    if (locked()) {
      nudge();
      return;
    }
    used();
    if (asked(at) !== PANEL.w) save(at, PANEL.w);
  });

  // ---------------------------------------------------------------- the section's width

  // What lost the focus as it was hidden, since the last focus, press or key: the browser can take
  // the focus away before the section's width is known here, and a draw then (one a field that is
  // left lets go of) can replace it.
  let lost = null;
  doc.addEventListener('focusout', ev => { lost = !ev.relatedTarget && ev.target.closest?.(SECTION) && !seen(ev.target) ? ev.target : null; });
  for (const type of ['focusin', 'pointerdown', 'keydown']) doc.addEventListener(type, () => { lost = null; }, true);

  /** Shows what a section that just became narrow or wide shows, on the page as it is drawn. Focus
   *  on something hidden by that goes to the tab shown, but never from the editor. */
  function cross(section) {
    const tab = narrowTab();
    const body = section.querySelector(BODY);
    const was = body?.dataset.narrow;
    if (body) body.dataset.narrow = tab === 'summary' ? 'summary' : 'side';
    for (const x of section.querySelectorAll(NARROW_TABS)) {
      const on = x.dataset.tab === tab;
      x.setAttribute('aria-selected', on);
      x.tabIndex = on ? 0 : -1;
    }
    const from = doc.activeElement === doc.body ? lost : doc.activeElement;
    lost = null;
    if (!from || from.id === EDITOR || (from.isConnected && (!section.contains(from) || seen(from)))) return;
    const wide = was === 'side' ? [SIDE_TAB, ...SUMMARY_TAB] : [...SUMMARY_TAB, SIDE_TAB];
    for (const sel of [`${NARROW_TABS}[aria-selected="true"]`, ...wide, ...NO_TAB]) {
      const to = section.querySelector(sel);
      if (to && seen(to)) {
        to.focus({ preventScroll: true });
        return;
      }
    }
  }

  /** Takes the section's width. Answers whether it crossed. One that isn't laid out has none. */
  function measure(section) {
    const width = widthOf(section);
    if (!width) return false;
    const over = resized(width);
    if (over) cross(section);
    const at = parts();
    if (at) say(at);
    return over;
  }

  let seenSection = null;
  const observer = new doc.defaultView.ResizeObserver(() => {
    if (seenSection && measure(seenSection)) crossed();
  });

  return {
    drawn() {
      const section = doc.querySelector(SECTION);
      if (section !== seenSection) {
        observer.disconnect();
        seenSection = section;
        if (section) observer.observe(section);
      }
      if (section) measure(section);
    },
  };
}

// ---------------------------------------------------------------- scrolling

/**
 * Keeps where each part of a meeting in Compact is scrolled to, until the app closes: each
 * `data-scroll` by that key, and the editor by `editorKey()`, the open edit's (null without one),
 * until that edit ends. Places are kept as they are scrolled, and on `save()`, called before each
 * draw; `restore()` puts them back, after a draw and whenever something hidden shows again.
 */
export function attachMeetingScroll(doc, { editorKey }) {
  const kept = new Map();
  // Where `restore` left each box. Until the box is scrolled from there its place stays as kept:
  // a placeholder can be too short for it.
  const left = new WeakMap();
  // The editor on the page and the edit it was drawn for, as `restore` found them: by the next
  // draw, another edit can be open in its place.
  let editor = null;

  /** What scrolls now, with the key its place is kept by. */
  function boxes() {
    const out = [...doc.querySelectorAll(`${SECTION} [data-scroll]`)]
      .map(el => [el.dataset.scroll, el.matches('.ws-mtg-side') ? el.querySelector('.ws-mtg-detail') : el]);
    if (editor) out.push(editor);
    // Something hidden has no height, and always says it is at 0.
    return out.filter(([, box]) => box?.clientHeight);
  }
  function keep([key, box]) {
    if (left.get(box) === box.scrollTop) return;
    left.delete(box);
    kept.set(key, box.scrollTop);
  }

  doc.addEventListener('scroll', ev => {
    const at = boxes().find(([, box]) => box === ev.target);
    if (at) keep(at);
  }, true);

  return {
    save: () => boxes().forEach(keep),
    restore() {
      const open = editorKey();
      for (const key of kept.keys()) if (key.startsWith('editor|') && key !== open) kept.delete(key);
      const box = open && doc.querySelector(`${SECTION} #${EDITOR}`);
      editor = box ? [open, box] : null;
      for (const [key, box] of boxes()) {
        if (kept.has(key)) box.scrollTop = kept.get(key);
        left.set(box, box.scrollTop);
      }
    },
  };
}

/** Scrolls `line` to the middle of the panel it is in, and nothing around that. */
export function centreIn(line) {
  const box = line.closest('.ws-mtg-detail');
  const [a, b] = [line, box].map(el => el.getBoundingClientRect());
  box.scrollTop += a.top - b.top - (box.clientHeight - a.height) / 2;
}
