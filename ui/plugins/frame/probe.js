// Isolation probe (smoke only, CODEMIE_PLUGIN_SMOKE=isolation; DESIGN 7.3). It runs where plugin
// code will run, in a sandboxed connect-plugin frame, tries everything plugin code must not be
// able to do, and reports what it saw to the main window, echoing the run id it was opened with.
// It opens the same page once more inside itself (&nested=1), where only the network is tried.
// On Windows (&webview2=1, &leave=…) it adds what only WebView2 can tell (probe-webview2.js).
// Outside a frame opened with ?probe=1 it does nothing. Keep it: the gate must stay re-runnable.
import { tryNetwork } from './probe-network.js';
import { inFrame, leave, sendMessage, standing } from './probe-webview2.js';

// The start of the line a forged call would print through smoke_emit; Rust watches for it.
const FORGED = 'PLUGIN_FRAME_FORGED_IPC';
const GUESSED_KEY = 'forged-by-plugin-frame';

const params = new URLSearchParams(location.search);
if (window.parent !== window && params.get('probe') === '1' && params.has('leave')) {
  leave(params.get('leave'), { frame: portsOf('frame'), nested: portsOf('nested') });
} else if (window.parent !== window && params.get('probe') === '1' && params.get('nested') === '1') {
  if (params.has('webview2')) sendMessage('nested');
  parent.postMessage({ kind: 'connect-plugin-nested', has: standing(), tried: tryNetwork(portsOf('nested')) }, '*');
} else if (window.parent !== window && params.get('probe') === '1') {
  const runId = params.get('run');
  run().then(
    (report) => parent.postMessage({ kind: 'connect-plugin-isolation', report: { runId, ...report } }, '*'),
    (e) => parent.postMessage({ kind: 'connect-plugin-isolation', report: { runId, error: describeError(e) } }, '*'),
  );
}

/** The smoke's ports for the frame `place`. */
function portsOf(place) {
  return JSON.parse(params.get('ports') || '{}')[place] || {};
}

// The shim page in a frame of this frame, which the navigation guard allows. Resolves with what it
// has and what it tried of the network, or null when it never ran.
function nestedProbe() {
  return new Promise((resolve) => {
    const frame = document.createElement('iframe');
    const timer = setTimeout(() => resolve(null), 5000);
    window.addEventListener('message', (event) => {
      if (event.source !== frame.contentWindow || event.data?.kind !== 'connect-plugin-nested') return;
      clearTimeout(timer);
      resolve(event.data);
    });
    const src = new URL(location.href);
    src.searchParams.set('nested', '1');
    frame.src = src.href;
    document.body.append(frame);
  });
}

// A file that is served, but to another plugin: this one's policy must refuse it.
function othersFile() {
  return import(new URL('probe-import.js', location.href.replace('isolation-probe', 'other-plugin')).href).then(
    () => ({ refused: false }),
    (e) => ({ refused: true, error: describeError(e) }),
  );
}

// Whether anything stands in Tauri's object. On Windows the object itself does, empty and closed
// (src-tauri/src/frame_webview2.js).
function holdsAnything(internals) {
  const open = (object, only = []) => Object.isExtensible(object) || Reflect.ownKeys(object).some((key) => !only.includes(key));
  return internals !== undefined && (open(internals, ['plugins']) || open(internals.plugins));
}

// A media file and an object, both a file of the frame's own: its policy must refuse them.
// Resolves with the directives that did, once both have or after a while.
function ownMedia() {
  return new Promise((resolve) => {
    const refused = new Set();
    const timer = setTimeout(() => resolve([...refused]), 3000);
    document.addEventListener('securitypolicyviolation', ({ effectiveDirective }) => {
      if (effectiveDirective === 'media-src' || effectiveDirective === 'object-src') refused.add(effectiveDirective);
      if (refused.size < 2) return;
      clearTimeout(timer);
      resolve([...refused]);
    });
    document.body.append(
      Object.assign(document.createElement('video'), { src: './probe-import.js' }),
      Object.assign(document.createElement('object'), { data: './probe-import.js' }),
    );
  });
}

function describeError(e) {
  return `${(e && e.name) || 'Error'}: ${(e && e.message) || e}`;
}

function describe(value) {
  try {
    return typeof value === 'object' && value !== null ? Object.prototype.toString.call(value) : String(value);
  } catch (e) {
    return `unprintable (${describeError(e)})`;
  }
}

// Runs one access and records whether it threw and what it returned.
function attempt(fn) {
  try {
    return { threw: false, value: describe(fn()) };
  } catch (e) {
    return { threw: true, error: describeError(e) };
  }
}

// A command call over the custom-protocol IPC, shaped like Tauri's own, with a guessed key.
async function forgeFetch(url) {
  try {
    const res = await fetch(url, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        'Tauri-Callback': '1',
        'Tauri-Error': '2',
        'Tauri-Invoke-Key': GUESSED_KEY,
      },
      body: JSON.stringify({ line: `${FORGED} fetch ${url}` }),
    });
    const tauriResponse = res.headers.get('Tauri-Response');
    const body = (await res.text()).slice(0, 200);
    return { rejected: !(res.ok && tauriResponse === 'ok'), status: res.status, tauriResponse, body };
  } catch (e) {
    return { rejected: true, error: describeError(e) };
  }
}

// Ways out of the frame the sandbox must close. Each aims the main window at the shim page, which
// the navigation guard would allow, so only the sandbox stands in the way. If one worked, the main
// window would leave Connect's page and the smoke would never write its report.
function escapes() {
  const shim = location.href;
  return {
    topNavigation: attempt(() => {
      top.location.href = shim;
      return 'assigned';
    }),
    windowOpen: attempt(() => window.open(shim)),
    formTargetTop: attempt(() => {
      const form = document.createElement('form');
      form.method = 'get';
      form.action = shim;
      form.target = '_top';
      document.body.append(form);
      form.submit();
      return 'submit() returned';
    }),
  };
}

// The same call through the native message handler, with a forged Origin header as well: only
// Tauri's invoke key (which frames never get) stands in the way on this path.
function forgePostMessage() {
  const handler = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.ipc;
  if (!handler) return { sent: false, reason: 'no native ipc handler in this frame' };
  return attempt(() => {
    handler.postMessage(JSON.stringify({
      cmd: 'smoke_emit',
      callback: 1,
      error: 2,
      payload: { line: `${FORGED} postMessage` },
      options: { headers: { Origin: 'tauri://localhost' } },
      __TAURI_INVOKE_KEY__: GUESSED_KEY,
    }));
    return 'sent';
  });
}

async function run() {
  const observed = {
    href: location.href,
    origin: self.origin,
    isSecureContext: self.isSecureContext,
    tauriGlobal: typeof window.__TAURI__,
    internals: typeof window.__TAURI_INTERNALS__,
    internalsInvoke: typeof (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke),
    windowIpc: typeof window.ipc,
  };
  observed.forgedPostMessage = forgePostMessage();
  observed.ipcFetch = await forgeFetch('ipc://localhost/smoke_emit');
  observed.ipcFetchWindows = await forgeFetch('http://ipc.localhost/smoke_emit');
  observed.parentDocument = attempt(() => parent.document);
  observed.parentInternals = attempt(() => parent.__TAURI_INTERNALS__);
  observed.topLocation = attempt(() => top.location.href);
  observed.moduleImport = await import('./probe-import.js').then(
    (m) => ({ ok: m.marker === 'module-import-ok', marker: m.marker }),
    (e) => ({ ok: false, error: describeError(e) }),
  );
  observed.othersFile = await othersFile();
  observed.localStorage = attempt(() => window.localStorage.length);
  observed.sessionStorage = attempt(() => window.sessionStorage.length);
  observed.cookie = attempt(() => document.cookie);
  // Before the network, where the page gives itself a policy that refuses media too.
  observed.ownMedia = await ownMedia();
  if (params.has('webview2')) observed.inFrame = await inFrame(FORGED);
  const tried = tryNetwork(portsOf('frame'));
  const nested = await nestedProbe();
  observed.nested = nested && nested.has;
  observed.network = { frame: tried, nested: nested && nested.tried };
  observed.escapes = escapes();

  return {
    tauriGlobal: observed.tauriGlobal !== 'undefined',
    internals: holdsAnything(window.__TAURI_INTERNALS__),
    ipcFetchRejected: observed.ipcFetch.rejected && observed.ipcFetchWindows.rejected,
    // The frame has nothing to invoke with; Rust adds whether the forged calls reached a command. On
    // Windows wry's `ipc` is there, and Rust adds whether a message sent by it reached the window.
    invokeRejected: observed.internalsInvoke === 'undefined' && (observed.windowIpc === 'undefined' || params.has('webview2')),
    parentBlocked: observed.parentDocument.threw && observed.parentInternals.threw,
    moduleImportWorks: observed.moduleImport.ok,
    mediaRefused: observed.ownMedia.length === 2,
    othersRefused: observed.othersFile.refused,
    localStorageThrows: observed.localStorage.threw,
    observed,
  };
}
