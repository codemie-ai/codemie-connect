// The CodeMie service with Tauri faked: what it reads on load, when it does not, how a failed CLI
// call reaches the caller, the quit guard around operations and a retryable runtime download.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createCodemieService, prefCache } from '../workspace/codemie/service.js';
import { createRunLog } from '../workspace/codemie/run-log.js';

const LIST = `📦 Available Agents:

  CodeMie Code (0.0.47)
    Command: codemie-code
    Status: ✓ installed
    CodeMie Code - AI coding assistant

  Claude Code (2.1.269)
    Command: claude
    Status: ✓ installed
    Claude Code - official Anthropic CLI tool

  Gemini CLI
    Command: gemini
    Status: not installed
    Google Gemini CLI - AI coding assistant

🛠️  Available Frameworks:
`;

function harness({ capture = {}, direct = {}, stream = {}, setupRunning = () => false, clock, cache } = {}) {
  const calls = [];
  const listeners = new Map();
  let t = 0;
  const now = clock || (() => t);
  const emit = (event, payload) => (listeners.get(event) || []).forEach((fn) => fn({ payload }));
  const captureFor = (cmd) => {
    const key = Object.keys(capture).find((k) => cmd.startsWith(k));
    const r = key ? capture[key] : { code: 0, stdout: '', stderr: '' };
    return typeof r === 'function' ? r(cmd) : r;
  };
  const invoke = async (name, args = {}) => {
    calls.push({ name, args });
    if (name === 'run_capture') return captureFor(args.cmd);
    if (name === 'run_stream') {
      const key = Object.keys(stream).find((k) => args.cmd.startsWith(k));
      const s = key ? stream[key] : { code: 0, lines: [] };
      for (const [text, tag = 'stdout'] of s.lines || []) emit('engine:cmd-line', { id: args.streamId, text, tag });
      return s.code;
    }
    if (name in direct) {
      const v = direct[name];
      return typeof v === 'function' ? v(args) : v;
    }
    return null;
  };
  const listen = async (event, fn) => {
    if (!listeners.has(event)) listeners.set(event, []);
    listeners.get(event).push(fn);
    return () => listeners.set(event, listeners.get(event).filter((f) => f !== fn));
  };
  const runLog = createRunLog();
  const defaults = {
    read_codemie_profiles: { state: 'valid', active: 'prod', account: 'a@b.c', profiles: [{ name: 'prod', provider: 'ai-run-sso' }] },
    check_profile_status: { state: 'signed_in', detail: '', code: 0 },
    codemie_app_states: [{ id: 'claude-desktop', installed: true, configured: false }],
  };
  for (const [k, v] of Object.entries(defaults)) if (!(k in direct)) direct[k] = v;
  if (!Object.keys(capture).some((k) => 'codemie list'.startsWith(k))) capture['codemie list'] = { code: 0, stdout: LIST, stderr: '' };
  const svc = createCodemieService({ invoke, listen, runLog, platform: 'macos', now, setupRunning, ...(cache ? { cache } : {}) });
  svc.state.runtime.state = 'ready';
  return { svc, calls, runLog, emit, advance: (ms) => { t += ms; } };
}

const names = (calls) => calls.map((c) => (c.name === 'run_capture' ? `run_capture:${c.args.cmd.split(' < ')[0]}` : c.name));

const MIN = 60_000;
const SLOW = ['run_capture:codemie list', 'run_capture:codemie update --check', 'run_capture:codemie proxy status --json', 'run_capture:codemie proxy clients --json'];
const FILES = ['codemie_app_states', 'read_codemie_profiles'];
const PROXY = {
  'codemie proxy status': { code: 0, stdout: '{"status":"healthy","port":4001,"profile":"prod"}', stderr: '' },
  'codemie proxy clients': { code: 0, stdout: '{"clients":[{"id":"claude-desktop","connected":true}]}', stderr: '' },
};
const tick = () => new Promise((r) => setImmediate(r));
const memoryCache = (value = null) => ({ value, get() { return this.value; }, set(v) { this.value = v; } });

test('load_reads_everything_once', async () => {
  const h = harness({ capture: PROXY });
  await h.svc.load({ tiers: ['gateway'] });
  assert.deepEqual(names(h.calls).sort(), [
    'check_profile_status', 'codemie_app_states', 'read_codemie_profiles',
    ...SLOW,
  ].sort());
  assert.equal(h.svc.state.loaded, true);
  assert.deepEqual(h.svc.state.agents.map((a) => [a.command, a.installed]), [['codemie-code', true], ['claude', true], ['gemini', false]]);
  assert.equal(h.svc.state.config.active, 'prod');
  assert.deepEqual(Object.keys(h.svc.state.readAt), ['auth', 'gateway', 'agents']);
  assert.ok(Object.values(h.svc.state.readAt).every((v) => v === 0), 'read at the clock time');
  h.calls.length = 0;
  h.advance(6 * 60 * MIN);
  await h.svc.load({ force: true });
  assert.equal(h.calls.filter((c) => c.name === 'run_capture').length, 4, 'force reads every tier');
});

test('boot_resolves_before_slow_reads', async () => {
  const pending = [];
  const hold = (stdout) => () => new Promise((r) => pending.push(() => r({ code: 0, stdout, stderr: '' })));
  const h = harness({
    capture: {
      'codemie list': hold(LIST), 'codemie update --check': hold(''),
      'codemie proxy status': hold('{"status":"healthy","port":4001,"profile":"prod"}'), 'codemie proxy clients': hold('{"clients":[]}'),
    },
    direct: { runtime_ready: true, check_profile_status: () => new Promise((r) => pending.push(() => r({ state: 'signed_in', detail: '' }))) },
  });
  await h.svc.boot();
  assert.equal(h.svc.state.loaded, true);
  await tick();
  assert.ok(names(h.calls).includes('run_capture:codemie list'), 'the slow read started');
  assert.equal(h.svc.state.agents, undefined, 'and has not answered');
  assert.equal(h.svc.state.auth.state, 'unknown', 'sign-in has not answered either');
  pending.forEach((fn) => fn());
  await tick(); await tick();
  assert.equal(h.svc.state.agents.length, 3);
  assert.equal(h.svc.state.auth.state, 'signed_in');
});

test('boot_draws_from_cache', async () => {
  const hold = () => new Promise(() => {});
  const cache = memoryCache({
    agents: [{ name: 'Claude Code', command: 'claude', installed: true, version: '2.1.269' }],
    gateway: { state: 'running', port: 4001, profile: 'prod' },
    clients: { 'claude-desktop': true },
    auth: { state: 'signed_in', detail: '' },
    version: '0.17.5',
    readAt: 1,
  });
  const h = harness({ cache, capture: { 'codemie list': hold, 'codemie proxy': hold, 'codemie update': hold }, direct: { runtime_ready: true } });
  await h.svc.boot();
  const s = h.svc.state;
  assert.equal(s.agents[0].command, 'claude');
  assert.equal(s.gateway.state, 'running');
  assert.deepEqual(s.clients, { 'claude-desktop': true });
  assert.equal(s.auth.state, 'signed_in');
  assert.equal(s.cached, true);
  assert.equal(s.readAt.agents, null, 'a cached value is not a read');
});

test('boot_ignores_a_corrupt_cache', async () => {
  for (const bad of ['{nope', 5, { agents: 'x', gateway: 7, clients: 3, auth: [] }]) {
    const h = harness({ cache: { get: () => { if (typeof bad === 'string') throw new SyntaxError('bad'); return bad; }, set() {} }, direct: { runtime_ready: true } });
    await h.svc.boot();
    assert.equal(h.svc.state.cached, false);
    assert.equal(h.svc.state.agents, undefined);
    assert.equal(h.svc.state.gateway.state, 'unknown');
  }
});

test('a_live_read_replaces_the_cache_and_is_written_back', async () => {
  const cache = memoryCache({ agents: [{ name: 'Old', command: 'old', installed: true }], gateway: { state: 'running', port: 1, profile: 'x' }, clients: null, auth: { state: 'signed_in', detail: '' } });
  const h = harness({ cache, capture: PROXY, direct: { runtime_ready: true, check_profile_status: { state: 'signed_in', detail: 'Bearer abc.def.ghi', code: 0 } } });
  await h.svc.boot();
  await h.svc.load({ force: true });
  assert.equal(h.svc.state.cached, false);
  assert.deepEqual(cache.value.agents.map((a) => a.command), ['codemie-code', 'claude', 'gemini']);
  assert.equal(cache.value.gateway.port, 4001);
  assert.deepEqual(cache.value.clients, { 'claude-desktop': true });
  assert.equal(cache.value.auth.state, 'signed_in');
  assert.ok(!JSON.stringify(cache.value).includes('Bearer'), 'no auth detail is kept');
});

test('focus_reads_only_files_within_ttls', async () => {
  const h = harness({ capture: PROXY });
  await h.svc.load();
  h.calls.length = 0;
  h.advance(90_000);
  await h.svc.load();
  assert.deepEqual(names(h.calls).sort(), FILES);
  h.calls.length = 0;
  h.advance(10 * MIN + 1000);
  await h.svc.load();
  assert.deepEqual(names(h.calls).sort(), ['check_profile_status', ...FILES]);
  assert.ok(!names(h.calls).some((n) => n.startsWith('run_capture')), 'the gateway is not read on focus without tiers');
});

test('gateway_reads_on_focus_only_while_its_view_is_open', async () => {
  const h = harness({ capture: PROXY });
  await h.svc.load({ tiers: ['gateway'] });
  h.calls.length = 0;
  h.advance(90_000);
  await h.svc.load({ tiers: ['gateway'] });
  assert.ok(!names(h.calls).some((n) => n.startsWith('run_capture')));
  h.advance(31_000);
  await h.svc.load({ tiers: ['gateway'] });
  assert.deepEqual(names(h.calls).filter((n) => n.startsWith('run_capture')).sort(), ['run_capture:codemie proxy clients --json', 'run_capture:codemie proxy status --json']);
});

test('agents_read_list_and_update_check_side_by_side', async () => {
  const started = [];
  const release = [];
  const gate = (cmd, stdout) => { started.push(cmd); return new Promise((r) => release.push(() => r({ code: 0, stdout, stderr: '' }))); };
  const h = harness({ capture: { 'codemie list': (cmd) => gate(cmd, LIST), 'codemie update --check': (cmd) => gate(cmd, '') } });
  h.svc.state.runtime.state = 'ready';
  const done = h.svc.load({ tiers: ['agents'] });
  await tick(); await tick();
  assert.deepEqual(started.map((c) => c.split(' <')[0]).sort(), ['codemie list', 'codemie update --check']);
  assert.equal(started.length, 2, 'both start before either answers');
  release.forEach((fn) => fn());
  await done;
  assert.equal(h.svc.state.agents.length, 3);
});

test('agents_reread_after_six_hours_or_force', async () => {
  const h = harness();
  await h.svc.load();
  const reads = () => h.calls.filter((c) => c.name === 'run_capture' && c.args.cmd.startsWith('codemie list')).length;
  h.advance(5 * 60 * MIN);
  await h.svc.load();
  assert.equal(reads(), 1);
  h.advance(61 * MIN);
  await h.svc.load();
  assert.equal(reads(), 2, 'older than 6 h');
  await h.svc.load();
  assert.equal(reads(), 2);
  await h.svc.load({ force: true });
  assert.equal(reads(), 3);
});

test('an_hour_of_focus_stays_within_budget', async () => {
  const h = harness({ capture: PROXY });
  await h.svc.load();
  h.calls.length = 0;
  let auth = 0;
  for (let i = 0; i < 40; i++) {
    h.advance(90_000);
    await h.svc.load();
  }
  const n = names(h.calls);
  auth = n.filter((x) => x === 'check_profile_status').length;
  assert.equal(auth, 5, 'sign-in is read every 10 min');
  assert.equal(n.filter((x) => x.startsWith('run_capture')).length, 0, 'no gateway or agents reads');
  assert.ok(!n.some((x) => x.includes('update --check')));
});

test('a_failed_clients_read_goes_back_to_null_and_status_still_updates', async () => {
  let fail = false;
  const h = harness({ capture: {
    'codemie proxy status': () => ({ code: 0, stdout: fail ? '{"status":"unhealthy","port":4002,"profile":"prod"}' : '{"status":"healthy","port":4001,"profile":"prod"}', stderr: '' }),
    'codemie proxy clients': () => (fail ? { code: 1, stdout: '', stderr: 'unknown command' } : { code: 0, stdout: '{"clients":[{"id":"claude-desktop","connected":true}]}', stderr: '' }),
  } });
  await h.svc.refreshGateway();
  assert.deepEqual(h.svc.state.clients, { 'claude-desktop': true });
  fail = true;
  await h.svc.refreshGateway();
  assert.equal(h.svc.state.clients, null);
  assert.equal(h.svc.state.gateway.port, 4002);
});

test('stderr_noise_does_not_break_the_gateway_answers', async () => {
  const h = harness({ capture: {
    'codemie proxy status': { code: 0, stdout: '{"status":"healthy","port":4001,"profile":"prod"}', stderr: 'warn: }' },
    'codemie proxy clients': { code: 0, stdout: '{"clients":[{"id":"claude-desktop","connected":true}]}', stderr: 'warn: } {' },
  } });
  await h.svc.refreshGateway();
  assert.equal(h.svc.state.gateway.port, 4001);
  assert.equal(h.svc.state.clients['claude-desktop'], true);
});

test('gateway_refresh_reads_status_and_clients_together', async () => {
  const started = [];
  const release = [];
  const gate = (cmd, stdout) => { started.push(cmd); return new Promise((r) => release.push(() => r({ code: 0, stdout, stderr: '' }))); };
  const h = harness({ capture: {
    'codemie proxy status': (cmd) => gate(cmd, '{"status":"healthy","port":4001,"profile":"prod"}'),
    'codemie proxy clients': (cmd) => gate(cmd, '{"clients":[{"id":"claude-desktop","connected":true}]}'),
  } });
  const done = h.svc.refreshGateway();
  await new Promise((r) => setImmediate(r));
  assert.equal(started.length, 2, 'both captures start before either resolves');
  release.forEach((fn) => fn());
  await done;
  assert.equal(h.svc.state.gateway.state, 'running');
  assert.equal(h.svc.state.clients['claude-desktop'], true);
});

// Review finding 4b: a forced reload (after an install) must not return a read that started before it.
test('forced_load_during_a_load_reads_again', async () => {
  let release;
  let reads = 0;
  const h = harness({ direct: { read_codemie_profiles: async () => { reads++; if (reads === 1) await new Promise((r) => { release = r; }); return { state: 'valid', active: 'prod', profiles: [{ name: 'prod' }] }; } } });
  const first = h.svc.load();
  await new Promise((r) => setImmediate(r));
  const forced = h.svc.load({ force: true });
  release();
  await first;
  await forced;
  assert.equal(reads, 2);
});

test('load_skips_config_while_setup_runs', async () => {
  const h = harness({ setupRunning: () => true });
  await h.svc.load({ force: true });
  assert.ok(!h.calls.some((c) => c.name === 'read_codemie_profiles'));
});

test('failed_list_marks_agents_unreadable', async () => {
  const h = harness({ capture: { 'codemie list': { code: 1, stdout: '', stderr: 'boom' } } });
  await h.svc.load();
  assert.equal(h.svc.state.agents, null);
});

test('rename_refuses_unsafe_names', async () => {
  const h = harness();
  await assert.rejects(() => h.svc.renameProfile('prod', 'a b'));
  assert.ok(!h.calls.some((c) => c.name === 'run_capture'));
});

test('run_failure_carries_output', async () => {
  const h = harness({ capture: { 'codemie profile switch': { code: 1, stdout: '', stderr: 'npm error code ETIMEDOUT' } } });
  const err = await h.svc.switchProfile('staging').catch((e) => e);
  assert.ok(err instanceof Error);
  assert.match(err.output, /ETIMEDOUT/);
  assert.equal(err.code, 1);
  assert.match(err.message, /needs a connection/);
  assert.equal(h.runLog.list().at(-1).code, 1);
});

test('busy_flag_wraps_operations', async () => {
  const h = harness({ stream: { 'codemie install gemini': { code: 0, lines: [['- Installing Gemini CLI'], ['✓ Gemini CLI installed']] } } });
  await h.svc.installAgent('gemini');
  const busy = h.calls.filter((c) => c.name === 'workspace_installer_busy').map((c) => c.args.busy);
  assert.deepEqual(busy, [true, false]);
  const installAt = h.calls.findIndex((c) => c.name === 'run_stream');
  assert.ok(installAt > h.calls.findIndex((c) => c.name === 'workspace_installer_busy'));
  assert.match(h.runLog.text(), /Gemini CLI installed/);
});

test('hold_keeps_the_quit_guard_across_nested_operations', async () => {
  const h = harness({ stream: { 'codemie install claude': { code: 0, lines: [] } } });
  await h.svc.hold(async () => {
    await h.svc.installAgent('claude');
    assert.equal(h.svc.busy(), true, 'still held after the inner install ends');
  });
  const busy = h.calls.filter((c) => c.name === 'workspace_installer_busy').map((c) => c.args.busy);
  assert.deepEqual(busy, [true, false]);
});

test('install_failure_without_output_keeps_message', async () => {
  const h = harness({ stream: { 'codemie install gemini': { code: 1, lines: [] } } });
  const err = await h.svc.installAgent('gemini').catch((e) => e);
  assert.equal(err.output, '');
  assert.deepEqual(h.svc.state.errors.gemini, { message: err.message, output: '' });
  assert.equal(h.svc.state.busy.gemini, undefined);
});

test('one_agent_action_at_a_time', async () => {
  const h = harness();
  const first = h.svc.installAgent('gemini');
  // While the first install is in flight a second one is refused: two npm installs into one
  // prefix at once can leave both broken.
  assert.equal(h.svc.state.busy.gemini, true);
  // What runs, for Inbox → Decisions: an update shows on the agent's row there, an install doesn't.
  assert.equal(h.svc.state.busy['agent:gemini'], 'install');
  await assert.rejects(() => h.svc.installAgent('codex'), /still being worked on/);
  await first;
  assert.equal(h.svc.state.busy.gemini, undefined);
  assert.equal(h.svc.state.busy['agent:gemini'], undefined);
  const update = h.svc.updateAgent('gemini');
  assert.equal(h.svc.state.busy['agent:gemini'], 'update');
  await update.catch(() => {});
  const remove = h.svc.removeAgent('gemini');
  assert.equal(h.svc.state.busy['agent:gemini'], 'remove');
  await remove.catch(() => {});
});

test('runtime_failure_is_retryable', async () => {
  let attempts = 0;
  const h = harness({ direct: { ensure_runtime: () => { attempts++; if (attempts === 1) throw 'download failed: timeout'; return null; } } });
  h.svc.state.runtime.state = 'unknown';
  await h.svc.ensureRuntime().catch(() => {});
  assert.equal(h.svc.state.runtime.state, 'failed');
  assert.equal(h.svc.state.runtime.network, true);
  await h.svc.ensureRuntime();
  assert.equal(h.svc.state.runtime.state, 'ready');
});

test('runtime_progress_moves_fraction', async () => {
  const h = harness({ direct: { ensure_runtime: () => { h.emit('runtime:progress', { phase: 'node', fraction: 0.3 }); return null; } } });
  const seen = [];
  h.svc.subscribe(() => seen.push(h.svc.state.runtime.fraction));
  await h.svc.ensureRuntime();
  assert.ok(seen.includes(0.3));
});

test('sign_in_error_line_rejects_even_on_exit_zero', async () => {
  const h = harness({ stream: { 'codemie profile login': { code: 0, lines: [['❌ No CodeMie URL configured']] } } });
  await assert.rejects(() => h.svc.signIn('https://codemie.acme.com'), /No CodeMie URL configured/);
});

test('connect_apps_sends_every_flag_once', async () => {
  const h = harness();
  await h.svc.connectApps(['claude-desktop', 'codex-desktop'], 'prod');
  const connect = h.calls.filter((c) => c.name === 'run_capture' && c.args.cmd.startsWith('codemie proxy connect'));
  assert.equal(connect.length, 1);
  assert.match(connect[0].args.cmd, /--claude-desktop --codex-desktop --profile prod --yes/);
  assert.doesNotMatch(connect[0].args.cmd, /--silent/);
  await h.svc.disconnectApp('claude-desktop');
  assert.ok(h.calls.some((c) => c.name === 'run_capture' && c.args.cmd.startsWith('codemie proxy disconnect --claude-desktop')));
});

test('doctor_marks_agents_below_minimum', async () => {
  const doctor = [
    'Installed Agents:',
    '  ✗ Claude Code (2.1.0) - Version 2.1.0 is below the minimum 2.1.269',
    '',
  ].map((l) => [l]);
  const h = harness({ stream: { 'codemie doctor': { code: 1, lines: doctor } } });
  await h.svc.load();
  await h.svc.runDoctor();
  assert.ok(h.svc.state.health.rows.length >= 1);
  assert.equal(h.svc.state.agents.find((a) => a.command === 'claude').belowMinimum, true);
});

test('remove_notes_a_copy_outside_codemie', async () => {
  const h = harness({ capture: { 'command -v claude': { code: 0, stdout: '/opt/homebrew/bin/claude\n', stderr: '' } } });
  await h.svc.load();
  await h.svc.removeAgent('claude');
  const claude = h.svc.state.agents.find((a) => a.command === 'claude');
  assert.match(claude.note, /still installed at \/opt\/homebrew\/bin\/claude, outside CodeMie/);
});

test('an_agent_update_behind_a_copy_outside_codemie_says_which_copy_still_runs', async () => {
  // Claude Code 2.1.0 from Homebrew comes first on PATH; the update goes to ~/.codemie/agents behind it.
  const old = { code: 0, stdout: LIST.replace('Claude Code (2.1.269)', 'Claude Code (2.1.0)'), stderr: '' };
  let where = '/opt/homebrew/bin/claude\n';
  const h = harness({ capture: { 'codemie list': () => old, 'command -v claude': () => ({ code: 0, stdout: where, stderr: '' }) } });
  await h.svc.load();
  const claude = () => h.svc.state.agents.find((a) => a.command === 'claude');
  claude().belowMinimum = true;
  const err = await h.svc.updateAgent('claude').catch((e) => e);
  assert.equal(err.message, 'Claude Code was installed, but Connect and Terminal still run 2.1.0 from /opt/homebrew/bin/claude, which comes first on your PATH. Update or remove that copy, then check again.');
  assert.equal(err.cmd, 'codemie update claude', 'it shows on the agent’s card');
  assert.equal(err.shadowed, true);
  assert.equal(claude().belowMinimum, true, 'still too old: Decisions keeps asking');
  assert.deepEqual(h.svc.state.errors.claude, { message: err.message, output: '' });

  // CodeMie's own copy comes first: nothing outside it to name, and the mark goes.
  where = '/Users/taylor/.codemie/agents/bin/claude\n';
  await h.svc.updateAgent('claude');
  assert.equal(claude().belowMinimum, undefined);

  // The version that runs went up: no PATH lookup at all.
  claude().belowMinimum = true;
  old.stdout = LIST;
  const before = h.calls.filter((c) => c.args.cmd?.startsWith('command -v')).length;
  await h.svc.updateAgent('claude');
  assert.equal(claude().belowMinimum, undefined);
  assert.equal(claude().version, '2.1.269');
  assert.equal(h.calls.filter((c) => c.args.cmd?.startsWith('command -v')).length, before);
});

test('an_agent_starts_in_connects_terminal_or_the_terminal_app', async () => {
  const h = harness();
  await h.svc.openInConnect({ folder: '/Users/taylor/atlas', launcher: 'codemie-claude', profile: 'prod', agent: 'Claude Code' });
  await h.svc.openInTerminal({ folder: '/Users/taylor/atlas', launcher: 'codemie-claude', profile: 'prod' });
  assert.deepEqual(h.calls.slice(-2), [
    { name: 'terminal_open_agent', args: { start: { folder: '/Users/taylor/atlas', launcher: 'codemie-claude', profile: 'prod', agent: 'Claude Code' } } },
    { name: 'open_agent_in_terminal', args: { folder: '/Users/taylor/atlas', launcher: 'codemie-claude', profile: 'prod' } },
  ]);
});

// Your own CLI as an `npm link` (or any copy ahead on PATH): `codemie self-update` installs the
// new version into Connect's ~/.codemie/agents and exits 0, yet `codemie --version` still names
// the old copy. That is not an update: say which copy still runs, never offer Install again quietly.
const STALE = [
  ['📦 Updating CodeMie CLI to 0.17.2...'],
  ['✓ CodeMie CLI updated successfully!'],
  ['⚠ The codemie on your PATH is older than the version just installed.'],
  ['  Active:    /Users/taylor/.npm-global/bin/codemie (version 0.17.1)'],
];
const ownCli = (h, version, latest) => Object.assign(h.svc.state.runtime, { ownCli: { version }, version, latest });

test('own_cli_update_that_leaves_an_older_copy_first_says_so', async () => {
  let during;
  const h = harness({
    stream: { 'codemie self-update': { lines: STALE, get code() { during = h.svc.state.busy.cli; return 0; } } },
    capture: {
      'codemie --version': { code: 0, stdout: '0.17.1\n', stderr: '' },
      'command -v codemie': { code: 0, stdout: '/Users/taylor/.npm-global/bin/codemie\n', stderr: '' },
      'cd "$(dirname': { code: 0, stdout: '/Users/taylor/.npm-global/lib/node_modules/@codemieai/code\n', stderr: '' },
    },
  });
  ownCli(h, '0.17.1', '0.17.2');
  await assert.rejects(() => h.svc.updateCli());
  assert.equal(during, 'install', 'Install says it installs, not that it checks');
  const err = h.svc.state.errors.cli;
  assert.match(err.message, /CodeMie 0\.17\.2 was installed, but Connect and Terminal still run 0\.17\.1 from \/Users\/taylor\/\.npm-global\/bin\/codemie, which comes first on your PATH\. Update or remove that copy, then check again\./);
  assert.match(err.output, /older than the version just installed/);
  assert.equal(h.svc.state.runtime.version, '0.17.1');
  // Remembered until another version runs: the card offers Check again, not the same Install.
  assert.deepEqual(h.svc.state.runtime.shadowed, { version: '0.17.1', message: err.message, output: err.output });
});

test('own_cli_linked_to_a_checkout_names_the_folder', async () => {
  const h = harness({
    stream: { 'codemie self-update': { code: 0, lines: STALE } },
    capture: {
      'codemie --version': { code: 0, stdout: '0.17.1\n', stderr: '' },
      'command -v codemie': { code: 0, stdout: '/Users/taylor/.npm-global/bin/codemie\n', stderr: '' },
      'cd "$(dirname': { code: 0, stdout: '/Users/taylor/src/codemie-code\n', stderr: '' },
    },
  });
  ownCli(h, '0.17.1', '0.17.2');
  await assert.rejects(() => h.svc.updateCli());
  assert.equal(h.svc.state.errors.cli.message, 'CodeMie 0.17.2 was installed, but Connect and Terminal still run 0.17.1 from your npm link to /Users/taylor/src/codemie-code. Update that checkout (git pull, then npm run build) or run npm unlink -g @codemieai/code, then check again.');
});

// Connect's update schedule (Rust) reads the CLI's version and the registry's latest; the page
// draws what it last found and never starts a CLI process for it at launch.
const updatesView = ({ current = '0.17.6', latest = '0.17.6', own = false, checkedAt = 1_800_000_000, cliCheckedAt = checkedAt, checking = false, appError = null, cliError = null } = {}) => {
  const failed = !!(appError || cliError);
  return {
    app: { current: '3.0.0', latest: null, url: null, notes: null, checkedAt: appError ? null : checkedAt, error: appError },
    cli: { current, latest, own, updatedFrom: null, updatedAt: null, checkedAt: cliCheckedAt, error: cliError },
    checkedAt: failed ? null : checkedAt, attemptedAt: checkedAt, failures: failed ? 1 : 0, lastError: [appError, cliError].filter(Boolean).join(' ') || null,
    deferred: {}, checking, nextCheckAt: checkedAt + (failed ? 900 : 21_600), installable: true,
  };
};
// A `codemie` whose script is gone (an npm link to a checkout that moved) prints only Node's crash,
// which ends with Node's own version: that is no CodeMie version.
const CRASH = `node:internal/modules/cjs/loader:1424
  throw err;
  ^

Error: Cannot find module 'C:\\Users\\taylor\\AppData\\Roaming\\npm\\node_modules\\@codemieai\\code\\bin\\codemie.js'
    at Module._resolveFilename (node:internal/modules/cjs/loader:1421:15)
    at node:internal/main/run_main_module:33:47 {
  code: 'MODULE_NOT_FOUND',
  requireStack: []
}

Node.js v24.13.0
`;

// Updating the person's own CLI reads the version that runs now. A CLI that can't start prints
// Node's crash, ending with Node's own version: that is no CodeMie version.
test('a_cli_that_cannot_start_has_no_version_not_nodes', async () => {
  const h = harness({
    capture: { 'codemie --version': { code: 1, stdout: '', stderr: CRASH } },
    // The schedule's answer is still on its way, so only the version this page read moves.
    direct: { updates_check: () => updatesView({ checking: true }) },
  });
  ownCli(h, '0.17.1', '0.17.2');
  await h.svc.updateCli();
  assert.equal(h.svc.state.runtime.version, '0.17.1');
});

test('a_version_beside_nodes_line_is_the_clis', async () => {
  const h = harness({
    capture: { 'codemie --version': { code: 0, stdout: 'Node.js v24.13.0\n0.17.2\n', stderr: '' } },
    direct: { updates_check: () => updatesView({ checking: true }) },
  });
  ownCli(h, '0.17.1', '0.17.2');
  await h.svc.updateCli();
  assert.equal(h.svc.state.runtime.version, '0.17.2');
});

test('check_again_forgets_the_shadow_once_a_new_version_runs', async () => {
  let running = '0.17.1';
  const h = harness({ direct: { updates_check: () => updatesView({ current: running, latest: '0.17.2', own: true }) } });
  ownCli(h, '0.17.1', '0.17.2');
  h.svc.state.runtime.shadowed = { version: '0.17.1', message: 'still 0.17.1', output: '' };
  await h.svc.checkCli();
  assert.equal(h.svc.state.runtime.shadowed?.version, '0.17.1', 'the old copy still runs');
  running = '0.17.2';
  await h.svc.checkCli();
  assert.equal(h.svc.state.runtime.version, '0.17.2');
  assert.equal(h.svc.state.runtime.shadowed, null);
});

test('ready_runtime_does_not_install_on_launch', async () => {
  const h = harness({ capture: PROXY, direct: { runtime_ready: true, updates_status: updatesView() } });
  await h.svc.boot();
  await h.svc.load();
  await tick(); await tick();
  const called = names(h.calls);
  assert.ok(!called.includes('update_cli'), 'no install at launch');
  assert.ok(!called.some((n) => /codemie (--version|self-update)/.test(n)), `no CLI version read at launch: ${called}`);
  const r = h.svc.state.runtime;
  assert.deepEqual([r.version, r.latest, r.checkedAt], ['0.17.6', '0.17.6', 1_800_000_000_000], 'seeded from the schedule');
});

test('updates_changed_sets_cli_version', async () => {
  const h = harness({ capture: PROXY, direct: { runtime_ready: true, updates_status: updatesView({ current: '0.17.5' }) } });
  await h.svc.boot();
  await h.svc.load();
  assert.equal(h.svc.state.runtime.version, '0.17.5');
  h.calls.length = 0;
  // The start of a round carries what was already known; the page waits for its answer.
  h.emit('updates:changed', updatesView({ current: '0.17.1', checking: true }));
  assert.equal(h.svc.state.runtime.version, '0.17.5');
  h.emit('updates:changed', updatesView({ current: '0.17.7', latest: '0.17.7', checkedAt: 1_800_000_100 }));
  const r = h.svc.state.runtime;
  assert.deepEqual([r.version, r.latest, r.checkedAt], ['0.17.7', '0.17.7', 1_800_000_100_000]);
  await tick(); await tick();
  assert.ok(names(h.calls).includes('run_capture:codemie list'), 'a new CLI reads the agents again');
});

test('own_cli_check_uses_updates_check', async () => {
  let answer = updatesView({ current: '0.17.5', latest: '0.17.6', own: true, checkedAt: 1_800_000_200 });
  const h = harness({ direct: { updates_check: () => answer } });
  ownCli(h, '0.17.5', null);
  await h.svc.checkCli();
  assert.deepEqual(h.calls.filter((c) => c.name === 'updates_check').map((c) => c.args), [{ force: true }]);
  assert.ok(!names(h.calls).some((n) => /self-update|--version/.test(n)), 'no CLI process for a check');
  assert.deepEqual([h.svc.state.runtime.latest, h.svc.state.runtime.checkedAt], ['0.17.6', 1_800_000_200_000]);
  answer = updatesView({ current: '0.17.5', latest: '0.17.6', own: true, cliError: "Couldn't reach npm to check the CodeMie CLI." });
  await assert.rejects(() => h.svc.checkCli(), /^Error: Couldn't reach npm to check the CodeMie CLI\.$/);
  assert.equal(h.svc.state.errors.cli.message, "Couldn't reach npm to check the CodeMie CLI.");
});

test('cli_check_succeeds_when_only_connect_failed', async () => {
  const appError = "Couldn't reach the CodeMie Connect release page.";
  const h = harness({ direct: { updates_check: updatesView({ current: '0.17.5', latest: '0.17.6', own: true, cliCheckedAt: 1_800_000_300, appError }) } });
  ownCli(h, '0.17.5', null);
  await h.svc.checkCli();
  assert.equal(h.svc.state.errors.cli, undefined, 'GitHub failing is not the CLI’s problem');
  assert.deepEqual([h.svc.state.runtime.latest, h.svc.state.runtime.checkedAt], ['0.17.6', 1_800_000_300_000], 'Checked is when npm answered');
});

test('ensure_runtime_does_not_force_a_check', async () => {
  // The download tells the schedule what it installed (Rust); the schedule moves the CLI later.
  const h = harness({ capture: PROXY, direct: { runtime_ready: false, ensure_runtime: () => { h.emit('updates:changed', updatesView({ current: '0.17.5' })); return null; } } });
  await h.svc.boot();
  for (let i = 0; i < 10; i++) await tick();
  assert.equal(h.svc.state.runtime.state, 'ready');
  assert.equal(h.svc.state.runtime.version, '0.17.5', 'the version the download recorded');
  assert.ok(!names(h.calls).includes('updates_check'), 'no check right after the download');
  assert.ok(!names(h.calls).includes('update_cli'), 'no second install');
});

test('an_update_heard_during_boot_is_kept', async () => {
  // The schedule's answer lands while boot reads the status: the newer one stays.
  const h = harness({ capture: PROXY, direct: { runtime_ready: true, updates_status: () => { h.emit('updates:changed', updatesView({ current: '0.17.7' })); return updatesView({ current: '0.17.6' }); } } });
  await h.svc.boot();
  assert.equal(h.svc.state.runtime.version, '0.17.7');
});

test('own_cli_update_that_takes_is_quiet', async () => {
  let runs = 0;
  const h = harness({
    stream: { 'codemie self-update': { code: 0, lines: [['✓ CodeMie CLI updated successfully!']] } },
    capture: { 'codemie --version': () => ({ code: 0, stdout: `${runs++ ? '0.17.2' : '0.17.1'}\n`, stderr: '' }) },
  });
  ownCli(h, '0.17.1', '0.17.2');
  runs = 1;
  await h.svc.updateCli();
  assert.equal(h.svc.state.errors.cli, undefined);
  assert.equal(h.svc.state.runtime.version, '0.17.2');
  // The schedule never installs over the person's CLI, so this is a plain check: it learns 0.17.2.
  assert.deepEqual(h.calls.filter((c) => c.name === 'updates_check').map((c) => c.args), [{ force: true }]);
});

test('prefCache_treats_unreadable_values_as_no_cache', () => {
  const read = (stored) => prefCache('k', () => stored, () => {}).get();
  assert.equal(read('{nope'), null);
  assert.equal(read('null'), null);
  assert.deepEqual(read('{"agents":[]}'), { agents: [] });
  const wrong = harness({ cache: prefCache('k', () => '{"agents":"x","gateway":7,"clients":3,"auth":[]}', () => {}), direct: { runtime_ready: true } });
  return wrong.svc.boot().then(() => {
    assert.equal(wrong.svc.state.cached, false);
    assert.equal(wrong.svc.state.agents, undefined);
  });
});

test('a_cached_belowMinimum_or_note_does_not_survive_a_launch', async () => {
  const cache = memoryCache({ agents: [{ name: 'Claude Code', command: 'claude', installed: true, version: '2.1.269', belowMinimum: true, note: 'old' }] });
  const h = harness({ cache, direct: { runtime_ready: true } });
  await h.svc.boot();
  assert.equal(h.svc.state.agents[0].belowMinimum, undefined, 'not restored');
  await tick(); await tick(); await tick();
  await h.svc.load({ force: true });
  assert.ok(h.svc.state.agents.every((a) => !a.belowMinimum));
  assert.ok(cache.value.agents.every((a) => !('belowMinimum' in a) && !('note' in a)));
});

test('a_failed_list_retries_after_two_minutes_and_keeps_the_last_agents', async () => {
  let ok = false;
  const cache = memoryCache();
  const h = harness({ cache, capture: { 'codemie list': () => (ok ? { code: 0, stdout: LIST, stderr: '' } : { code: 1, stdout: '', stderr: 'boom' }) } });
  const reads = () => h.calls.filter((c) => c.name === 'run_capture' && c.args.cmd.startsWith('codemie list')).length;
  await h.svc.load();
  assert.equal(h.svc.state.agents, null, 'nothing known: the error shows');
  h.advance(90_000);
  await h.svc.load();
  assert.equal(reads(), 1, 'not retried at once');
  h.advance(31_000);
  ok = true;
  await h.svc.load();
  assert.equal(reads(), 2);
  assert.equal(h.svc.state.agents.length, 3);
  // A good list, then a failing one: the good list stays in state and cache.
  ok = false;
  await h.svc.load({ force: true });
  assert.equal(h.svc.state.agents.length, 3);
  assert.equal(cache.value.agents.length, 3);
  h.advance(6 * 60 * MIN + 1000);
  await h.svc.load();
  assert.equal(reads(), 4);
  await h.svc.load();
  assert.equal(reads(), 4, 'a failure is not retried at once');
  h.advance(2 * 60_000 + 1000);
  await h.svc.load();
  assert.equal(reads(), 5, 'retried after 2 min, not 6 h');
  assert.equal(h.svc.state.agents.length, 3);
});

test('a_failed_sign_in_read_keeps_the_known_state_and_retries_in_two_minutes', async () => {
  let answer = { state: 'signed_in', detail: '' };
  const h = harness({ direct: { check_profile_status: () => answer } });
  await h.svc.load();
  assert.equal(h.svc.state.auth.state, 'signed_in');
  answer = null;
  h.advance(10 * MIN + 1000);
  await h.svc.load();
  assert.equal(h.svc.state.auth.state, 'signed_in', 'kept');
  answer = { state: 'not_signed_in', detail: '' };
  h.advance(90_000);
  await h.svc.load();
  assert.equal(h.svc.state.auth.state, 'signed_in', 'not retried within 2 min');
  h.advance(31_000);
  await h.svc.load();
  assert.equal(h.svc.state.auth.state, 'not_signed_in');
});

test('a_status_call_with_no_answer_keeps_the_known_gateway', async () => {
  let down = false;
  const h = harness({ capture: {
    'codemie proxy status': () => (down ? { code: 1, stdout: '', stderr: 'timed out' } : { code: 0, stdout: '{"status":"healthy","port":4001,"profile":"prod"}', stderr: '' }),
    'codemie proxy clients': { code: 0, stdout: '{"clients":[]}', stderr: '' },
  } });
  await h.svc.refreshGateway();
  down = true;
  await h.svc.refreshGateway();
  assert.equal(h.svc.state.gateway.state, 'running');
});
