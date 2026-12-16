// An Outlook message's own HTML in the reading pane, drawn apart from the app. Native already
// reduced it to safe formatting and cut it short (src-tauri/src/workspace/message_html.rs: no
// script, handler, form, frame or picture; no signature or disclaimer); the frame is the second
// wall and the page's CSP the third.
//
// Isolation. The frame is `sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox"`
// with no `allow-scripts`: nothing in it ever runs (no script, handler or `javascript:` link), and
// a frame that runs nothing can't reach the app or Tauri's IPC, so sharing the app's origin is
// safe. That origin is what lets the window write the document and read its height: a frame
// can't size itself without script, and a cross-origin one can't be measured. Its document
// carries its own CSP as well (`default-src 'none'`: no loads at all but the app's own font).
// The frame has no `src` (`about:blank`, which the navigation guard allows) and no `srcdoc`
// (the guard refuses `about:srcdoc`): the window writes the document into it once it is in the
// page, synchronously, so its height is known before the page paints.
//
// Links. WebKit runs no listener of the window's in a frame that runs no script, so a click
// can't be caught here. Each link opens a new window instead (`target="_blank"`, which
// `allow-popups` permits) to a `connect-link:` address native made; the navigation guard
// (src-tauri/src/navigation.rs) opens the real address in the browser and refuses the window.
// The frame itself never navigates.
import { escapeHtml as e } from './store.js';

export const MAIL_FRAME_SANDBOX = 'allow-same-origin allow-popups allow-popups-to-escape-sandbox';
export const MAIL_FRAME_CSP = "default-src 'none'; style-src 'unsafe-inline'; font-src 'self'";

/** The height each message's document last had, so a redrawn frame keeps its size. */
const heights = new Map();

/** A frame for the message whose text key is `key`; {@link fillMailFrames} writes it. */
export function mailFrame(key) {
  const height = heights.get(key);
  return `<iframe class="ws-mail-frame" data-mail-frame="${e(key)}" sandbox="${MAIL_FRAME_SANDBOX}" aria-label="Message" referrerpolicy="no-referrer"${height ? ` style="height:${height}px"` : ''}></iframe>`;
}

/** A value for the frame's style sheet: nothing that could end a rule or the sheet. */
const css = value => String(value ?? '').replace(/[<>{};\\]/g, '');

/** The app's look the message takes: theme, the bubble's font and colours, the link colour. */
export function readLook(doc = document) {
  const root = doc.documentElement;
  const vars = getComputedStyle(root);
  const bubble = doc.querySelector('.ws-bubble-body');
  const text = bubble ? getComputedStyle(bubble) : null;
  return {
    dark: root.classList.contains('dark'),
    font: text?.fontFamily || vars.getPropertyValue('--font-sans'),
    color: text?.color || vars.getPropertyValue('--ws-text-2'),
    link: vars.getPropertyValue('--ws-link'),
    rule: vars.getPropertyValue('--ws-border'),
    fontUrl: new URL('./fonts/Geist.ttf', import.meta.url).href,
  };
}

/**
 * The whole document a frame shows for `html` (native's safe HTML): its CSP, the app's font,
 * size and colours (the sender's own sizes and fonts give way, as in the list's previews), Outlook's paragraph spacing, tables that scroll sideways. In the dark theme the
 * message's own colours give way to the app's, as Outlook's dark mode does.
 */
export function mailDocument(html, look = {}) {
  const dark = look.dark ? `
html.dark body *{color:inherit!important;background-color:transparent!important;border-color:${css(look.rule) || '#444'}!important}
html.dark a,html.dark a *{color:${css(look.link) || '#7FB6FF'}!important}` : '';
  return `<!doctype html><html class="${look.dark ? 'dark' : 'light'}"><head><meta charset="utf-8">`
    + `<meta http-equiv="Content-Security-Policy" content="${MAIL_FRAME_CSP}"><meta name="referrer" content="no-referrer">`
    + `<style>${look.fontUrl ? `@font-face{font-family:Geist;src:url("${css(look.fontUrl).replace(/"/g, '')}") format('truetype');font-weight:100 900}` : ''}
html{overflow-x:auto;overflow-y:hidden;color-scheme:${look.dark ? 'dark' : 'light'}}
html,body{margin:0;padding:0;background:transparent;-webkit-font-smoothing:antialiased}
body{display:flow-root}
body{font-family:${css(look.font) || 'Arial, Helvetica, sans-serif'};font-size:13px;line-height:20px;color:${css(look.color) || 'inherit'};overflow-wrap:anywhere}
p{margin:0}
body :not(h1,h2,h3,h4,h5,h6,pre,code,pre *){font-size:inherit!important;line-height:inherit!important;font-family:inherit!important}
a{color:${css(look.link) || '#007AFF'}}
ul,ol{margin:0;padding-left:1.6em}
blockquote{margin:4px 0;padding-left:10px;border-left:3px solid ${css(look.rule) || '#ccc'}}
pre{white-space:pre-wrap;margin:0}
table{border-collapse:collapse;max-width:none}
td,th{vertical-align:top}
h1,h2,h3,h4,h5,h6{margin:8px 0 4px;line-height:1.3}${dark}
</style></head><body>${html}</body></html>`;
}

/**
 * Sets `frame`'s height to its message's, and remembers it. The message's own box is measured
 * (the body, a flow root so its first and last margins count), never the document's scroll
 * height: that is at least the frame's, and WebKit resizes a frame's view only on the page's
 * next layout, so a short message in a frame still at its first height (150px) read as 150px.
 */
function fit(frame) {
  const body = frame.contentDocument?.body;
  if (!body) return;
  const height = Math.ceil(body.getBoundingClientRect().height || 0);
  if (!height) return;
  heights.set(frame.dataset.mailFrame, height);
  frame.style.height = `${height}px`;
}

/** Measures a frame again when its width changes (the pane resized, a panel opened beside it). */
const widthWatch = typeof ResizeObserver === 'function'
  ? new ResizeObserver(entries => {
    for (const entry of entries) {
      const width = Math.round(entry.contentRect.width);
      if (entry.target.dataset.mailWidth === String(width)) continue;
      entry.target.dataset.mailWidth = String(width);
      fit(entry.target);
    }
  })
  : null;

/**
 * Writes each message frame under `root` whose HTML `htmlOf(key)` gives, and sizes it to its
 * document; the app's font loading or the frame's load may change the height, so it is measured
 * again then. Returns the keys whose frame could not be written (the bubble then shows the text).
 */
export function fillMailFrames(root, htmlOf, look = readLook()) {
  const failed = [];
  for (const frame of root.querySelectorAll('iframe[data-mail-frame]')) {
    const key = frame.dataset.mailFrame;
    const html = htmlOf(key);
    if (!html) continue;
    try {
      const doc = frame.contentDocument;
      if (!doc) throw new Error('no frame document');
      doc.open();
      doc.write(mailDocument(html, look));
      doc.close();
      fit(frame);
      widthWatch?.observe(frame);
      frame.addEventListener('load', () => fit(frame), { once: true });
      doc.fonts?.ready?.then(() => fit(frame), () => {});
    } catch {
      failed.push(key);
    }
  }
  return failed;
}

/** Measures every message frame under `root` again (the reader's width changed). */
export function refitMailFrames(root) {
  for (const frame of root.querySelectorAll('iframe[data-mail-frame]')) fit(frame);
}
