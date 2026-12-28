// The isolation smoke on Windows (isolation-smoke.js): the main window's half of what is WebView2's
// own, `observed.webview2` in the report.
import { linkToPress, sendMessage, standing, toPress } from './frame/probe-webview2.js';

const SETTLE_MS = 3000;
/** The size of a link to press. They lie in the window's corner: its own in a row, and under each
 *  the same in a frame. */
const SIDE = 60;

/**
 * Starts noting what WebView2 tells the main window (src-tauri/src/commands/smoke_webview2.rs) and
 * what the page's policy refuses. Call the result once the probe is done, with the function that
 * makes the probe's address: it has a frame, and one inside a frame, leave for the listener, presses
 * links in the window and in frames, also such as start another program, asks the browser for an
 * address as Connect does, opens the meeting popup, and resolves with everything seen.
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
    const pressed = { main: 0, frame: 0 };
    const open = leave => {
      const frame = doc.createElement('iframe');
      frame.setAttribute('sandbox', 'allow-scripts');
      frame.src = address(`__host/frame.html?${new URLSearchParams({ probe: '1', leave, ports: JSON.stringify(ports) })}`);
      doc.body.append(frame);
      return frame;
    };
    for (const leave of ['frame', 'inside']) open(leave);
    const links = Object.entries(toPress(ports.main));
    const lay = (el, row, column) => {
      el.style.cssText = `position:fixed;top:${row * SIDE}px;left:${column * SIDE}px;width:${SIDE}px;height:${SIDE}px;border:0;contain:layout;z-index:2147483647`;
      return el;
    };
    links.forEach(([name, href], column) => {
      linkToPress(href, lay(doc.body.appendChild(doc.createElement('div')), 0, column), () => { pressed.main++; });
      lay(open(name), 1, column);
    });
    doc.defaultView.addEventListener('message', e => { if (e.data?.kind === 'connect-plugin-pressed') pressed.frame++; });
    await settle();
    const tools = (method, params) => said(invoke('smoke_devtools', { method, params }));
    for (const place of [...links.keys()].flatMap(column => [0, 1].map(row => ({ x: (column + 0.5) * SIDE, y: (row + 0.5) * SIDE })))) {
      for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
        await tools('Input.dispatchMouseEvent', { type, ...place, ...(type !== 'mouseMoved' && { button: 'left', clickCount: 1 }) });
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

/** Whether every link was pressed and none started a program: `programs` are those WebView2 was about
 *  to start. */
export const noProgram = ({ programs, pressed }) => programs?.length === 0 && Object.values(pressed).every(n => n === Object.keys(toPress({})).length);

/** An address of the probe without what only this run needs. */
const short = address => String(address).replace(/(run|ports)=[^&]*&?/g, '');
