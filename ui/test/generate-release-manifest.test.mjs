import { test } from 'node:test';
import assert from 'node:assert/strict';
import { chmodSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { buildManifest } from '../../scripts/generate-release-manifest.mjs';

const BASE = 'https://github.com/codemie-ai/codemie-connect/releases/download/v2.1.1';
const MAC = 'CodeMie-Connect-2.1.1-aarch64.dmg';
const SETUP = 'CodeMie-Connect-2.1.1-x64-setup.exe';
const AMD64 = 'CodeMie-Connect-2.1.1-windows-amd64.exe';
// The CLI tests stand a `#!/bin/sh` script in for `gh`. The script itself runs only in the release
// workflow (ubuntu-latest); on Windows, Node's execFile finds `gh.exe`, never a script.
const POSIX_GH = process.platform === 'win32' && 'fakes gh with a POSIX script';

test('mac-only release lists only darwin-aarch64, with the bare version', () => {
  const m = buildManifest({ tag: 'v2.1.1', assetNames: [MAC] });
  assert.deepEqual(m, { version: '2.1.1', platforms: { 'darwin-aarch64': { url: `${BASE}/${MAC}` } } });
});

test('mac plus setup.exe lists both platforms', () => {
  const m = buildManifest({ tag: 'v2.1.1', assetNames: [MAC, SETUP] });
  assert.equal(m.platforms['windows-x86_64'].url, `${BASE}/${SETUP}`);
  assert.equal(m.platforms['darwin-aarch64'].url, `${BASE}/${MAC}`);
});

test('windows-amd64.exe alone is enough for windows-x86_64', () => {
  const m = buildManifest({ tag: 'v2.1.1', assetNames: [AMD64] });
  assert.deepEqual(Object.keys(m.platforms), ['windows-x86_64']);
  assert.equal(m.platforms['windows-x86_64'].url, `${BASE}/${AMD64}`);
});

test('when both windows installers exist the setup.exe wins', () => {
  const m = buildManifest({ tag: 'v2.1.1', assetNames: [AMD64, SETUP] });
  assert.equal(m.platforms['windows-x86_64'].url, `${BASE}/${SETUP}`);
});

test('checksums and unrelated assets are ignored', () => {
  const m = buildManifest({ tag: 'v2.1.1', assetNames: [`${MAC}.sha256`, 'notes.txt', 'manifest.json'] });
  assert.deepEqual(m.platforms, {});
});

test('buildManifest adds notes only when the body has text', () => {
  const notes = buildManifest({ tag: 'v2.1.1', assetNames: [MAC], body: '\n## Faster settings\n- Check now always checks.\n\n' }).notes;
  assert.equal(notes, '## Faster settings\n- Check now always checks.');
  for (const body of [undefined, null, '', '  \n\t\n']) {
    assert.equal('notes' in buildManifest({ tag: 'v2.1.1', assetNames: [MAC], body }), false, JSON.stringify(body));
  }
  // At most 8 000 characters, cut between characters (an emoji is two UTF-16 units).
  const long = buildManifest({ tag: 'v2.1.1', assetNames: [MAC], body: '🚀'.repeat(9000) }).notes;
  assert.equal([...long].length, 8000);
  assert.equal(long, '🚀'.repeat(8000));
});

test('CLI reads assets and the release notes through gh and writes the manifest file', { skip: POSIX_GH }, () => {
  const dir = mkdtempSync(join(tmpdir(), 'manifest-'));
  const gh = join(dir, 'gh');
  const args = join(dir, 'args');
  writeFileSync(gh, `#!/bin/sh\necho "$@" > '${args}'\nprintf '%s\\n' '{"assets":[{"name":"${MAC}"},{"name":"${MAC}.sha256"}],"body":"## What changed\\n- Faster settings.\\n"}'\n`);
  chmodSync(gh, 0o755);
  const out = join(dir, 'out.json');
  const r = spawnSync('node', ['scripts/generate-release-manifest.mjs', 'v2.1.1', out], {
    env: { ...process.env, PATH: `${dir}:${process.env.PATH}` },
    encoding: 'utf8',
  });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(readFileSync(args, 'utf8').trim(), 'release view v2.1.1 --json assets,body');
  assert.deepEqual(JSON.parse(readFileSync(out, 'utf8')), {
    version: '2.1.1',
    platforms: { 'darwin-aarch64': { url: `${BASE}/${MAC}` } },
    notes: '## What changed\n- Faster settings.',
  });
});

test('CLI fails and writes no manifest when no asset matches any platform', { skip: POSIX_GH }, () => {
  const dir = mkdtempSync(join(tmpdir(), 'manifest-'));
  const gh = join(dir, 'gh');
  writeFileSync(gh, `#!/bin/sh\necho '{"assets":[{"name":"notes.txt"},{"name":"${MAC}.sha256"}]}'\n`);
  chmodSync(gh, 0o755);
  const out = join(dir, 'out.json');
  const r = spawnSync('node', ['scripts/generate-release-manifest.mjs', 'v2.1.1', out], {
    env: { ...process.env, PATH: `${dir}:${process.env.PATH}` },
    encoding: 'utf8',
  });
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /no installer assets/i);
  assert.equal(existsSync(out), false);
});
