// The isolation smoke on Windows (isolation-smoke.js): the main window's half of the facts about
// WebView2, `observed.webview2` in the report. They are what opening plugin pages on Windows has to
// build on; none of them is a gate yet.
import { sendMessage, standing } from './frame/probe-webview2.js';

const SETTLE_MS = 3000;

/**
 * Starts noting what WebView2 tells the main window (src-tauri/src/commands/smoke_webview2.rs) and
 * what the page's policy refuses. Call the result once the probe is done, with the function that
 * makes the probe's address: it has a frame, and one inside a frame, leave for the listener, and
 * resolves with everything seen.
 */
export async function watchWebView2(invoke, { doc = document, settleMs = SETTLE_MS } = {}) {
  const refused = [];
  doc.addEventListener('securitypolicyviolation', e => refused.push(`${e.effectiveDirective} ${short(e.blockedURI)}`));
  await invoke('smoke_webview2');
  return async address => {
    const { ports } = await invoke('smoke_network', { control: false });
    const message = sendMessage('main', doc.defaultView);
    for (const leave of ['frame', 'inside']) {
      const frame = doc.createElement('iframe');
      frame.setAttribute('sandbox', 'allow-scripts');
      frame.src = address(`__host/frame.html?${new URLSearchParams({ probe: '1', leave, ports: JSON.stringify(ports) })}`);
      doc.body.append(frame);
    }
    await new Promise(resolve => setTimeout(resolve, settleMs));
    const { heard } = await invoke('smoke_network', { control: false });
    const seen = await invoke('smoke_webview2');
    return { ...seen, frames: seen.frames.map(short), refused, heard, main: { has: standing(doc.defaultView), message } };
  };
}

/** An address of the probe without what only this run needs. */
const short = address => String(address).replace(/(run|ports)=[^&]*&?/g, '');
