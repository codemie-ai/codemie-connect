// Settings → CodeMie foundation: a typed CodeMie address, the CLI command vocabulary with its
// shell-safety check, the "What CodeMie ran" log and the static catalog.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeCodemieUrl, DEFAULT_CODEMIE_URL, isEpamUrl } from '../workspace/codemie/url.js';
import { assertSafe, cliCommands, SAFE } from '../workspace/codemie/cli.js';
import { parseProxyClients, failureMessage } from '../workspace/codemie/parse.js';
import { createRunLog, redact } from '../workspace/codemie/run-log.js';
import { AGENT_INFO, APPS, PROVIDERS, BUILTIN_AGENT, SUBSCRIPTION_MODELS } from '../workspace/codemie/catalog.js';

test('normalize_accepts_pasted_forms', () => {
  for (const s of ['codemie.acme.com', ' https://CodeMie.Acme.com/ ', 'https://codemie.acme.com/#/assistants'])
    assert.deepEqual(normalizeCodemieUrl(s), { ok: true, url: 'https://codemie.acme.com' });
  assert.deepEqual(normalizeCodemieUrl('http://localhost:8080'), { ok: true, url: 'http://localhost:8080' });
  assert.equal(normalizeCodemieUrl('http://codemie.acme.com').reason, 'insecure');
  assert.equal(normalizeCodemieUrl('').reason, 'empty');
  assert.equal(normalizeCodemieUrl('not a url').reason, 'invalid');
});

test('epam_default_is_recognised', () => {
  assert.equal(DEFAULT_CODEMIE_URL, 'https://codemie.lab.epam.com');
  assert.equal(isEpamUrl(DEFAULT_CODEMIE_URL), true);
  assert.equal(isEpamUrl('https://codemie.acme-bank.com'), false);
  assert.equal(isEpamUrl('https://epam.com.evil.io'), false);
});

test('assert_safe_refuses_shell_text', () => {
  assert.throws(() => assertSafe('name', 'prod;rm -rf ~'));
  assert.throws(() => assertSafe('name', "a'b"));
  assert.throws(() => assertSafe('url', 'https://x.com/$(id)'));
  assert.equal(assertSafe('agent', 'claude-acp'), 'claude-acp');
  assert.equal(assertSafe('url', 'https://codemie.acme.com'), 'https://codemie.acme.com');
  assert.ok(SAFE.flag.test('--codex-desktop'));
});

test('commands_close_stdin_per_platform', () => {
  assert.equal(cliCommands('macos').switchProfile('prod'), 'codemie profile switch prod < /dev/null');
  assert.equal(cliCommands('windows').proxyStatus, 'codemie proxy status --json < NUL');
  assert.equal(cliCommands('macos').proxyConnect(['--claude-desktop', '--vscode'], 'prod'), 'codemie proxy connect --claude-desktop --vscode --profile prod --yes < /dev/null');
  assert.doesNotMatch(cliCommands('macos').proxyConnect(['--vscode'], 'prod'), /--silent/);
  assert.equal(cliCommands('macos').proxyClients, 'codemie proxy clients --json < /dev/null');
  assert.equal(cliCommands('windows').proxyClients, 'codemie proxy clients --json < NUL');
  assert.equal(cliCommands('macos').install('claude'), 'codemie install claude');
  assert.equal(cliCommands('macos').login('https://codemie.acme.com'), 'codemie profile login --url https://codemie.acme.com');
  assert.equal(cliCommands('macos').deleteProfile('old'), 'codemie profile delete old -y < /dev/null');
  assert.equal(cliCommands('windows').commandPath('claude'), 'where claude < NUL');
  assert.throws(() => cliCommands('macos').renameProfile('prod', 'a b'));
});

test('run_log_redacts_and_caps', () => {
  const log = createRunLog({ limit: 2 });
  const r = log.start('codemie proxy status --json');
  r.append('{"status":"healthy","apiKey":"gk-123","port":4001}'); r.finish(0);
  assert.doesNotMatch(log.text(), /gk-123/);
  log.start('a').finish(0); log.start('b').finish(1);
  assert.equal(log.list().length, 2);
  assert.match(log.text(), /FAILED {2}\$ b/);
});

test('run_log_shows_commands_without_stdin_plumbing', () => {
  const log = createRunLog();
  log.start('codemie list < /dev/null').finish(0);
  log.start('codemie proxy status --json < NUL').finish(0);
  assert.deepEqual(log.list().map((e) => e.cmd), ['codemie list', 'codemie proxy status --json']);
});

test('redact_masks_tokens_in_every_form', () => {
  const out = redact('Authorization: Bearer abc.def\nTOKEN=xyz\n"gatewayKey": "k1"\npassword: hunter2');
  for (const secret of ['abc.def', 'xyz', 'k1', 'hunter2']) assert.doesNotMatch(out, new RegExp(secret));
  assert.match(out, /Bearer \*\*\*/);
});

test('run_log_notifies_subscribers', () => {
  const log = createRunLog();
  let calls = 0;
  const off = log.subscribe(() => { calls++; });
  const r = log.start('codemie list');
  r.append('x');
  r.finish(0);
  off();
  log.start('codemie doctor');
  assert.equal(calls, 3);
});

test('catalog_matches_cli_vocabulary', () => {
  assert.equal(BUILTIN_AGENT, 'codemie-code');
  assert.ok(APPS.every(a => a.disconnectFlag), 'CLI 0.17 can undo every app');
  assert.deepEqual(APPS.map(a => a.disconnectFlag), ['--claude-desktop', '--vscode', '--vscode-claude-code', '--codex-desktop']);
  assert.deepEqual(PROVIDERS.map(p => p[0]), ['ai-run-sso', 'litellm', 'bedrock', 'ollama', 'anthropic-subscription', 'moonshot-subscription']);
  assert.ok(AGENT_INFO.claude.recommended && AGENT_INFO.claude.featured);
  assert.ok(AGENT_INFO['kimi-acp'].editor);
  assert.ok(!AGENT_INFO.gemini.providers.includes('bedrock'));
  assert.deepEqual(SUBSCRIPTION_MODELS['moonshot-subscription'], ['kimi-k2']);
});

// Synthetic output shaped like `codemie proxy clients --json` (CLI 0.17).
const CLIENTS = JSON.stringify({ clients: [
  { id: 'claude-desktop', kind: 'app', label: 'Claude Desktop', flag: '--claude-desktop', connected: true, configLocation: '/path/a', analytics: false, found: true },
  { id: 'vscode-claude-code', kind: 'app', label: 'VS Code Claude Code', flag: '--vscode-claude-code', connected: false, configLocation: '/path/b', analytics: false, found: true },
  { id: 'vscode-claude-code-insiders', kind: 'app', label: 'Insiders Claude Code', flag: '--vscode-claude-code-insiders', connected: true, configLocation: '/path/c', analytics: false },
  { id: 'codex-desktop', kind: 'app', label: 'Codex', flag: '--codex-desktop', connected: true, configLocation: '/path/d', analytics: false, found: true },
  { id: 'vscode', kind: 'app', label: 'VS Code', flag: '--vscode', connected: false, configLocation: '/path/e', analytics: false, note: 'not set' },
  { id: 'vscode-insiders', kind: 'app', label: 'VS Code Insiders', flag: '--vscode-insiders', connected: true, configLocation: '/path/f', analytics: false },
  { id: 'omp', kind: 'app', label: 'OMP', flag: '--omp', connected: true, configLocation: '/path/g', analytics: false },
  { id: 'analytics-x', kind: 'analytics', label: 'Analytics', flag: '--x', connected: true, configLocation: '/path/h', analytics: true },
] });

test('parse_proxy_clients_maps_the_four_apps', () => {
  assert.deepEqual(parseProxyClients(`some banner\n${CLIENTS}\n`), {
    'claude-desktop': true, 'vscode-copilot': false, 'vscode-claude': false, 'codex-desktop': true,
  });
});

test('parse_proxy_clients_skips_an_entry_that_says_neither_connected_nor_not', () => {
  // A client the CLI couldn't read carries `error` and no boolean `connected`: the file check
  // answers for it (`isConfigured`), so it is left out rather than called disconnected.
  const clients = JSON.stringify({ clients: [
    { id: 'claude-desktop', connected: true },
    { id: 'vscode', error: 'EACCES: permission denied' },
    { id: 'vscode-claude-code', connected: 'yes' },
    { id: 'codex-desktop', connected: null, error: 'unreadable' },
  ] });
  assert.deepEqual(parseProxyClients(clients), { 'claude-desktop': true });
});

test('parse_proxy_clients_returns_null_without_a_clients_list', () => {
  assert.equal(parseProxyClients("error: unknown command 'clients'"), null);
  assert.equal(parseProxyClients('{"status":"healthy"}'), null);
  assert.equal(parseProxyClients(''), null);
});

test('a_timed_out_cli_call_names_its_minutes', () => {
  assert.equal(failureMessage(['✗ Failed to update CodeMie CLI', 'Error: Command timed out after 60000ms']), 'Took longer than 1 minute. Check your connection and try again.');
  assert.equal(failureMessage(['Error: Command timed out after 300000 ms']), 'Took longer than 5 minutes. Check your connection and try again.');
});
