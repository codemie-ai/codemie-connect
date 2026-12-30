import test from 'node:test';
import assert from 'node:assert/strict';
import { NO_PAGES, OLD_WEBVIEW2, pluginUrl } from '../plugins/frame-url.js';

const mac = { macos: true };
const windows = { windows: true, chrome: 159 };

test('plugin frames use one connect-plugin host per plugin on macOS', () => {
  assert.equal(pluginUrl('github', '__host/frame.html', mac), 'connect-plugin://github/__host/frame.html');
  assert.equal(pluginUrl('isolation-probe', '/__host/frame.html?probe=1', mac), 'connect-plugin://isolation-probe/__host/frame.html?probe=1');
});

test('in WebView2 a plugin has a host of its own on this computer', () => {
  assert.equal(pluginUrl('github', '/__host/frame.html?v=1', windows), 'http://connect-plugin.github.localhost/__host/frame.html?v=1');
  assert.equal(pluginUrl('github', 'client.js', { windows: true, chrome: 122 }), 'http://connect-plugin.github.localhost/client.js');
  // An older one wouldn't ask Connect for the frame's files; the user reads why there is no page.
  assert.throws(() => pluginUrl('github', '__host/frame.html', { windows: true, chrome: 121 }), { message: OLD_WEBVIEW2 });
  // One that doesn't say its version is taken for a new one.
  assert.equal(pluginUrl('github', 'x', { windows: true, chrome: NaN }), 'http://connect-plugin.github.localhost/x');
});

test('plugin frames are refused elsewhere', () => {
  // Linux: WebKitGTK isolation isn't verified (R30).
  assert.throws(() => pluginUrl('github', '__host/frame.html', {}), { message: NO_PAGES });
});

test('the platform is told by the browser’s own words', t => {
  const agent = userAgent => t.mock.getter(globalThis, 'navigator', () => ({ userAgent }));
  agent('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)');
  assert.equal(pluginUrl('github', 'x'), 'connect-plugin://github/x');
  t.mock.restoreAll();
  agent('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Edg/159.0.0.0');
  assert.equal(pluginUrl('github', 'x'), 'http://connect-plugin.github.localhost/x');
  t.mock.restoreAll();
  agent('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15');
  assert.throws(() => pluginUrl('github', 'x'), { message: NO_PAGES });
});

test('a malformed plugin id never becomes a frame URL', () => {
  for (const id of ['', 'a', 'GitHub', '1abc', '__host', 'a.b', 'a/b', 'evil.com', 'x'.repeat(42)]) {
    assert.throws(() => pluginUrl(id, '__host/frame.html', mac), /plugin id/, id);
    assert.throws(() => pluginUrl(id, '__host/frame.html', windows), /plugin id/, id);
  }
});
