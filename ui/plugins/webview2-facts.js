// The isolation smoke on Windows (isolation-smoke.js): the main window's half of what is WebView2's
// own, `observed.webview2` in the report.
import { linkToPress, sendMessage, standing } from './frame/probe-webview2.js';

const SETTLE_MS = 3000;
/** Where the links to press lie in the window: its own, and below it a frame's. */
const SIDE = 60;

/**
 * Starts noting what WebView2 tells the main window (src-tauri/src/commands/smoke_webview2.rs) and
 * what the page's policy refuses. Call the result once the probe is done, with the function that
 * makes the probe's address: it has a frame, and one inside a frame, leave for the listener, presses
 * a link in the window and in a frame, asks the browser for an address as Connect does, opens the
 * meeting popup, and resolves with everything seen.
 */
export async function watchWebView2(invoke, { doc = document, settleMs = SETTLE_MS } = {}) {
  const refused = [];
  doc.addEventListener('securitypolicyviolation', e => refused.push(`${e.effectiveDirective} ${short(e.blockedURI)}`));
  await invoke('smoke_webview2');
  const settle = () => new Promise(resolve => setTimeout(resolve, settleMs));
  const said = asked => asked.catch(e => String(e?.message || e));
  return async address => {
    const { ports } = await invoke('smoke_network', { control: false });
    const message = sendMessage('main', doc.defaultView);
    const pressed = { main: false, frame: false };
    const open = leave => {
      const frame = doc.createElement('iframe');
      frame.setAttribute('sandbox', 'allow-scripts');
      frame.src = address(`__host/frame.html?${new URLSearchParams({ probe: '1', leave, ports: JSON.stringify(ports) })}`);
      doc.body.append(frame);
      return frame;
    };
    for (const leave of ['frame', 'inside']) open(leave);
    const pressable = open('press');
    pressable.style.cssText = `position:fixed;top:${SIDE}px;left:0;width:${SIDE}px;height:${SIDE}px;border:0;z-index:2147483647`;
    const own = doc.body.appendChild(doc.createElement('div'));
    own.style.cssText = `position:fixed;top:0;left:0;width:${SIDE}px;height:${SIDE}px;contain:layout;z-index:2147483647`;
    linkToPress(ports.main.click, own, () => { pressed.main = true; });
    doc.defaultView.addEventListener('message', e => { if (e.data?.kind === 'connect-plugin-pressed') pressed.frame = true; });
    await settle();
    const tools = (method, params) => said(invoke('smoke_devtools', { method, params }));
    for (const y of [SIDE / 2, SIDE * 1.5]) {
      for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
        await tools('Input.dispatchMouseEvent', { type, x: SIDE / 2, y, ...(type !== 'mouseMoved' && { button: 'left', clickCount: 1 }) });
      }
    }
    // As Connect asks at the start whether the browser has a network (src-tauri/src/frame_webview2.rs).
    const tree = await tools('Page.getFrameTree', {});
    const load = await tools('Network.loadNetworkResource', {
      frameId: tree.frameTree?.frame.id, url: (await invoke('smoke_webview2')).address, options: { disableCache: true, includeCredentials: false },
    });
    const popup = await said(invoke('smoke_popup').then(() => 'opened'));
    await settle();
    const { heard } = await invoke('smoke_network', { control: false });
    const seen = await invoke('smoke_webview2');
    return {
      ...seen, frames: seen.frames.map(short), refused, heard, pressed, popup, load: load.resource ?? load,
      main: { has: standing(doc.defaultView), message },
    };
  };
}

/** An address of the probe without what only this run needs. */
const short = address => String(address).replace(/(run|ports)=[^&]*&?/g, '');
