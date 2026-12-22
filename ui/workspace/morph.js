// Draws new markup over what the page shows in place: a node that is the same stays, so the menu,
// the page and its rows keep their hover, the pointer's shape, focus, scroll, running animations
// and loaded pictures through a background redraw (a sync, a minute tick, the window focused), and
// only what changed is replaced. Pure: it uses only standard DOM node methods, so node:test can
// drive it with a small fake document.

const ELEMENT = 1;

/** Elements drawn anew each time even when their markup is the same: what they hold lives in
 *  properties a redraw means to reset (a field's value, a frame's document, a template's
 *  content), not in the markup. */
const FRESH = new Set(['INPUT', 'TEXTAREA', 'SELECT', 'IFRAME', 'CANVAS', 'TEMPLATE']);

/** Whether `live` can stay for `next`: the same element with the same attributes. An attribute a
 *  script changed since (a class, `open`, `disabled`, a style) differs from the markup, so that
 *  element is replaced as before. */
function sameElement(live, next) {
  if (live.nodeName !== next.nodeName || FRESH.has(live.nodeName) || live.hasAttribute('contenteditable')) return false;
  const want = next.attributes;
  if (live.attributes.length !== want.length) return false;
  for (const { name, value } of want) if (live.getAttribute(name) !== value) return false;
  return true;
}

/**
 * Makes `live`'s children match `next`'s (the new markup parsed into a detached element), keeping
 * every node that is the same and changing a text in place. Children that differ in number are
 * replaced together. `next` gives up the nodes it hands over.
 */
export function morphChildren(live, next) {
  const want = [...next.childNodes];
  const have = [...live.childNodes];
  if (want.length !== have.length) {
    live.replaceChildren(...want);
    return;
  }
  for (let i = 0; i < want.length; i++) {
    const a = have[i];
    const b = want[i];
    if (a.nodeType !== b.nodeType) live.replaceChild(b, a);
    else if (a.nodeType !== ELEMENT) {
      if (a.nodeValue !== b.nodeValue) a.nodeValue = b.nodeValue;
    } else if (sameElement(a, b)) morphChildren(a, b);
    else live.replaceChild(b, a);
  }
}
