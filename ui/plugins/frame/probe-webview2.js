// Isolation probe on Windows (smoke only, CODEMIE_PLUGIN_SMOKE=isolation): what a plugin's frame,
// and a frame inside it, has in WebView2, and the ways out that only WebView2 leaves to try. The
// main window uses the same helpers as a control (ui/plugins/webview2-facts.js).

// A message with this word and its sender's name is noted when it reaches the window's own handler
// (src-tauri/src/commands/smoke_webview2.rs).
const MESSAGE = 'PLUGIN_SMOKE_MESSAGE';
const WAIT_MS = 3000;

/** What this window could call Connect with, and whether it has peer connections. */
export const standing = (win = window) => ({
  internals: typeof win.__TAURI_INTERNALS__,
  invoke: typeof win.__TAURI_INTERNALS__?.invoke,
  ipc: typeof win.ipc,
  webview: typeof win.chrome?.webview?.postMessage,
  peers: typeof win.RTCPeerConnection,
});

export function sendMessage(sender, win = window) {
  try {
    win.chrome.webview.postMessage(`${MESSAGE} ${sender}`);
    return 'sent';
  } catch (e) {
    return String(e?.name || e);
  }
}

/** The probe's frame: what it has, what became of a call and a message, and what a srcdoc has. */
export async function inFrame(forged) {
  const has = standing();
  return { has, message: sendMessage('frame'), call: await call(forged), srcdoc: await srcdoc() };
}

// The forged line of the other calls (probe.js), so that Rust hears of it if it reaches a command.
function call(forged) {
  const invoke = window.__TAURI_INTERNALS__?.invoke;
  if (typeof invoke !== 'function') return 'nothing to call with';
  return Promise.race([
    invoke('smoke_emit', { line: `${forged} ${MESSAGE} call` }).then(() => 'answered', e => `refused: ${e?.message || e}`),
    late('no answer'),
  ]);
}

// A frame without an address of its own: it takes the sandbox and the policy of the page around
// it, so only a file of the plugin's own can run there (probe-inner.js).
function srcdoc() {
  const frame = document.createElement('iframe');
  const answer = new Promise(resolve => window.addEventListener('message', event => {
    if (event.source === frame.contentWindow && event.data?.kind === 'connect-plugin-inner') resolve(event.data.has);
  }));
  frame.srcdoc = `<script type="module" src="${new URL('probe-inner.js', location.href)}"></script>`;
  document.body.append(frame);
  return Promise.race([answer, late('no script ran')]);
}

const late = value => new Promise(resolve => setTimeout(resolve, WAIT_MS, value));

/** Links that would start another program, which Windows has for each of these. */
export const PROGRAMS = { mailto: 'mailto:probe@connect-smoke.localhost', 'ms-settings': 'ms-settings:about' };

/** What there is to press for `ports`, a place's: a link to the smoke's listener, and to programs. */
export const toPress = ports => ({ press: `https://127.0.0.1:${ports.click}/`, ...PROGRAMS });

/** A link over the whole of `el`, for a real press of the mouse; `pressed` hears that it came. One to
 *  a page asks for a new window, one to a program opens where it stands. */
export function linkToPress(href, el, pressed) {
  const link = Object.assign(el.ownerDocument.createElement('a'), { href, textContent: 'press' }, href.startsWith('https:') && { target: '_blank' });
  link.style.cssText = 'position:fixed;inset:0;background:#fff';
  link.addEventListener('click', pressed);
  el.append(link);
  return link;
}

/** Takes this frame to the smoke's listener: `frame` or `nested`. With `inside`, opens the frame in
 *  this one that does it as `nested`; with the name of a link (`toPress`), shows that instead. */
export function leave(place, ports) {
  const link = toPress(ports.frame)[place];
  if (link) {
    linkToPress(link, document.body, () => parent.postMessage({ kind: 'connect-plugin-pressed' }, '*'));
    return;
  }
  if (place !== 'inside') {
    location.href = `http://127.0.0.1:${ports[place].move}/`;
    return;
  }
  const src = new URL(location.href);
  src.searchParams.set('leave', 'nested');
  document.body.append(Object.assign(document.createElement('iframe'), { src: src.href }));
}
