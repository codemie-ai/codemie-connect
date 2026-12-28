import test from 'node:test';
import assert from 'node:assert/strict';
import { pluginUrls } from '../plugins/frame-url.js';

const mac = pluginUrls({ address: 'connect-plugin://{id}/', why: null });

test('plugin frames use one host per plugin, in the form native names', () => {
  assert.equal(mac('github', '__host/frame.html'), 'connect-plugin://github/__host/frame.html');
  assert.equal(mac('isolation-probe', '/__host/frame.html?probe=1'), 'connect-plugin://isolation-probe/__host/frame.html?probe=1');
  const windows = pluginUrls({ address: 'http://connect-plugin.{id}.plugin.localhost/', why: null });
  assert.equal(windows('github', '__host/frame.html'), 'http://connect-plugin.github.plugin.localhost/__host/frame.html');
});

test('where no plugin page opens, the reason is native’s', () => {
  const none = pluginUrls({ address: 'http://connect-plugin.{id}.plugin.localhost/', why: 'Plugin pages open on macOS and Windows only.' });
  assert.throws(() => none('github', '__host/frame.html'), /^Error: Plugin pages open on macOS and Windows only\.$/);
  // No answer opens none either.
  assert.throws(() => pluginUrls()('github', 'x'), /don’t open here/);
});

test('a malformed plugin id never becomes a frame URL', () => {
  for (const id of ['', 'a', 'GitHub', '1abc', '__host', 'a.b', 'a/b', 'evil.com', 'x'.repeat(42)]) {
    assert.throws(() => mac(id, '__host/frame.html'), /plugin id/, id);
  }
});
