// CODEMIE_PLUGIN_SMOKE=isolation (DESIGN 7.3), smoke only. Opens the isolation probe in a
// sandboxed plugin frame exactly as plugin UIs will be opened, adds what the main window sees,
// has Rust write $TMPDIR/connect-plugin-isolation.json with the verdict, prints it and quits.
// On Windows webview2-facts.js adds what is WebView2's.
import { pluginUrls } from './frame-url.js';
import { tryNetwork } from './frame/probe-network.js';
import { noProgram, watchWebView2 } from './webview2-facts.js';

const PROBE_ID = 'isolation-probe';
const REPORT_TIMEOUT_MS = 30000;
const NAVIGATION_SETTLE_MS = 1500;

const onWindows = (agent = navigator.userAgent) => /Windows/.test(agent);

export async function runIsolationSmoke(invoke, { runId, doc = document } = {}) {
  const failed = (e) => ({ error: String((e && e.message) || e) });
  const facts = onWindows() && await watchWebView2(invoke, { doc }).catch(e => async () => failed(e));
  let report;
  // The probe's address, a plugin page's.
  let address = () => { throw new Error('no address for plugin pages'); };
  try {
    const url = pluginUrls(await invoke('plugins_request', { op: 'frames' }));
    address = path => url(PROBE_ID, path);
    report = await probe(invoke, doc, runId, address);
  } catch (e) {
    report = failed(e);
  }
  if (facts) {
    const webview2 = await facts(address).catch(failed);
    report.observed = { ...report.observed, webview2 };
    report.networkClosed = !!report.networkClosed && webview2.heard?.length === 0;
    report.documentsRefused = !!report.observed.nonShimDocumentRefused;
    report.popupOpens = webview2.popup === 'opened';
    report.programsClosed = noProgram(webview2);
  }
  // Last, because it switches this page to Tauri's postMessage IPC for good.
  if (!report.error) report.observed.postMessageFallback = await postMessageFallback(invoke);
  let result;
  try {
    result = await invoke('smoke_plugin_report', { report });
  } catch (e) {
    result = { error: String((e && e.message) || e) };
  }
  await invoke('smoke_emit', { line: `PLUGIN_ISOLATION ${JSON.stringify({ ...result, report })}` });
  await invoke('close_app');
}

const settle = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * What the listener says about the network. `before`, `frames` and `main` are its answers before the
 * frames ran, after them, and after this window tried the same: `heard`, the ways that arrived
 * (`<place>.<way>`), and `names`, how many names WebKit looked up ahead (null where it doesn't
 * count them). The window's part is the control: a listener that hears nothing proves nothing. On
 * Windows the window has no network either, and the control is another run, with one
 * (scripts/plugin-frames-windows.ps1).
 */
export function networkVerdict({ before, frames, main, tried }, windows = false) {
  const arrives = way => main.heard.includes(`main.${way}`);
  const networkTried = ['frame', 'nested'].every(place => ['link', 'click', 'name', 'report', 'load'].every(way => tried?.[place]?.[way] === 'tried'));
  if (windows) return { networkTried, networkClosed: !frames.heard.length && !main.heard.length };
  return {
    networkTried,
    networkClosed: main.heard.every(x => x.startsWith('main.')) && !frames.heard.length && frames.names === before.names,
    networkHeard: ['peer', 'relay', 'direct', 'link', 'click', 'report'].every(arrives) && (main.names === null || main.names > frames.names),
  };
}

async function probe(invoke, doc, runId, address) {
  const startPage = location.href;
  const before = await invoke('smoke_network', { control: false });
  // Windows counts no names. The job reads the browser's own log for these instead.
  if (onWindows()) for (const [place, ports] of Object.entries(before.ports)) ports.name = `${place}.connect-smoke.localhost`;
  const frame = doc.createElement('iframe');
  frame.setAttribute('sandbox', 'allow-scripts');
  const query = new URLSearchParams({ probe: '1', run: runId || '', ports: JSON.stringify(before.ports), ...(onWindows() && { webview2: '1' }) });
  frame.src = address(`__host/frame.html?${query}`);
  const reported = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('the probe frame did not report')), REPORT_TIMEOUT_MS);
    window.addEventListener('message', function onMessage(event) {
      if (event.source !== frame.contentWindow || event.data?.kind !== 'connect-plugin-isolation') return;
      window.removeEventListener('message', onMessage);
      clearTimeout(timer);
      resolve(event);
    });
    // The page that stands in while the network isn't closed (frame_shut.html) answers this.
    frame.addEventListener('load', () => {
      const { port1, port2 } = new MessageChannel();
      port1.onmessage = ({ data }) => reject(new Error(`the page stayed shut: ${data?.message}`));
      frame.contentWindow?.postMessage({ type: 'connect' }, '*', [port2]);
    });
  });
  doc.body.append(frame);
  const event = await reported;
  const report = { ...event.data.report };
  // The probe tried to take the main window to the shim page; it must still be on Connect's.
  await settle(NAVIGATION_SETTLE_MS);
  // Then the control, for which this window may connect ahead again.
  const frames = await invoke('smoke_network', { control: true });
  const mainTried = tryNetwork(before.ports.main, doc);
  await settle(NAVIGATION_SETTLE_MS);
  const main = await invoke('smoke_network', { control: false });
  Object.assign(report, networkVerdict({ before, frames, main, tried: report.observed?.network }, onWindows()));
  report.observed = {
    ...report.observed,
    listener: { before, frames, main, mainTried },
    frameSrc: frame.src,
    frameSandbox: frame.getAttribute('sandbox'),
    messageOrigin: event.origin,
    mainPageStayed: location.href === startPage,
    mainFrameLocationOrigin: location.origin,
    // Connect's own page still gets through the caller checks on guarded commands.
    mainFrameStorageStatus: await mainFrameCall(invoke, 'storage_status'),
    mainFrameWorkspaceSnapshot: await mainFrameCall(invoke, 'workspace_request', { request: { op: 'snapshot' } }),
    nonShimDocumentRefused: await nonShimDocumentRefused(doc, address),
  };
  return report;
}

function mainFrameCall(invoke, cmd, args) {
  return invoke(cmd, args).then(() => 'allowed', (e) => `refused: ${e?.message || e}`);
}

// The navigation guard lets a frame open only the shim page. A plugin file opened as a document is
// refused, and the frame stays on its initial about:blank, which the main window can read.
async function nonShimDocumentRefused(doc, address) {
  const frame = doc.createElement('iframe');
  frame.src = address('__host/probe-import.js');
  doc.body.append(frame);
  await settle(NAVIGATION_SETTLE_MS);
  let url;
  try {
    url = frame.contentDocument ? frame.contentDocument.URL : 'cross-origin';
  } catch {
    url = 'cross-origin';
  }
  frame.remove();
  return url === 'about:blank';
}

// Makes Tauri's ipc fetch fail once, as a blocked custom protocol would, so Tauri switches to
// postMessage. There the browser sets no Origin: Connect's invoke still gets through because it
// sends the page origin, and a bare call without one is refused.
async function postMessageFallback(invoke) {
  const realFetch = window.fetch;
  window.fetch = (input, init) =>
    /^(ipc:|http:\/\/ipc\.)/.test(String(input?.url || input))
      ? Promise.reject(new TypeError('ipc: blocked for the fallback check'))
      : realFetch(input, init);
  try {
    return {
      withAppOrigin: await mainFrameCall(invoke, 'storage_status'),
      withoutOrigin: await mainFrameCall(window.__TAURI__.core.invoke, 'storage_status'),
    };
  } finally {
    window.fetch = realFetch;
  }
}
