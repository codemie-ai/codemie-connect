// Where a plugin's frame files are served (DESIGN 7.3, src-tauri/src/plugins/protocol.rs), one host per
// plugin: connect-plugin://<id>/<path>, and in WebView2 http://connect-plugin.<id>.localhost/<path>.
// On macOS and Windows only (ruling R30): on Linux (WebKitGTK) isolation is not verified.
const PLUGIN_ID = /^[a-z][a-z0-9-]{1,40}$/;

/** Why a plugin has no page here; what it does without one still works. */
export const NO_PAGES = 'Plugin pages open only on macOS and Windows for now.';
/** An older WebView2 doesn't ask Connect for the files of a frame. */
const FIRST_WEBVIEW2 = 122;
export const OLD_WEBVIEW2 = `Plugin pages need Microsoft Edge WebView2 ${FIRST_WEBVIEW2} or newer.`;

function currentPlatform() {
  const agent = globalThis.navigator?.userAgent || '';
  return { macos: /Macintosh|Mac OS X/.test(agent), windows: /Windows NT/.test(agent), chrome: Number(/\bChrome\/(\d+)/.exec(agent)?.[1]) };
}

export function pluginUrl(id, path, { macos, windows, chrome } = currentPlatform()) {
  if (!macos && !windows) throw new Error(NO_PAGES);
  if (windows && chrome < FIRST_WEBVIEW2) throw new Error(OLD_WEBVIEW2);
  if (!PLUGIN_ID.test(id)) throw new Error(`Not a plugin id: ${id}`);
  const host = windows ? `http://connect-plugin.${id}.localhost` : `connect-plugin://${id}`;
  return `${host}/${String(path).replace(/^\/+/, '')}`;
}
