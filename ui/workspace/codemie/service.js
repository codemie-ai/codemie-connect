// The CodeMie state behind Settings → CodeMie and every native or CLI call that changes it.
// Views never call Tauri: they render `state` and the controller calls these methods.
//
// Every CLI call goes through run(): it is logged ("What CodeMie ran"), runs through run_capture
// or run_stream, and a non-zero exit becomes an Error carrying a plain sentence, the command and
// its output. While anything that changes the machine runs, Rust is told
// (workspace_installer_busy) so quitting asks first.
import { parseAgentList } from '../../agents-parse.js';
import { parseUpdateStatus } from '../../agents-update-parse.js';
import { joinUpdateStatus } from '../../agents-join.js';
import { parseDoctorOutput } from '../../doctor-parse.js';
import { groupDoctorResults } from '../../doctor-groups.js';
import { findLoginError } from '../../signin-parse.js';
import { cliCommands, assertSafe } from './cli.js';
import { APPS, agentDisplay } from './catalog.js';
import { emptyCodemie } from './model.js';
import { parseProxyStatus, parseProxyClients, failureMessage } from './parse.js';

// How long each slow tier stays fresh. A focus reads only what is older; config (profiles, apps)
// is native and read every time.
const TTL = { auth: 10 * 60_000, gateway: 2 * 60_000, agents: 6 * 60 * 60_000 };
const TIERS = ['config', 'auth', 'gateway', 'agents'];
// A failed slow read is tried again on the next load after this long, not after the full TTL.
const RETRY_MS = 2 * 60_000;
/** Agent fields that come from Health or a removal, not from the list: never cached. */
const withoutDerived = ({ belowMinimum, note, ...agent }) => agent;
const VERSION = /(\d+\.\d+\.\d+(?:-[\w.]+)?)/;
/** The versions a CodeMie command printed. A CLI that can't start prints Node's crash, which ends
 *  with "Node.js v24.13.0": that line names Node, never CodeMie. */
const versionsIn = (output) => output
  .split('\n')
  .filter((l) => !/^\s*Node\.js v\d/.test(l))
  .join('\n')
  .match(new RegExp(VERSION.source, 'g')) || [];
/** The first non-empty line a command printed, when it succeeded. */
const firstLine = (r) => (r.code === 0 ? r.output.split('\n').map((l) => l.trim()).find(Boolean) || null : null);

const isObject = (v) => !!v && typeof v === 'object' && !Array.isArray(v);

/** An in-memory last-known cache; the default when the caller passes none. */
export function memoryCache() {
  let value = null;
  return { get: () => value, set: (v) => { value = v; } };
}

/** A last-known cache kept as JSON under one preference key. A value that does not parse is no cache. */
export function prefCache(key, localPref, setLocalPref) {
  return {
    get() {
      try { return JSON.parse(localPref(key, 'null')); } catch { return null; }
    },
    set(value) { setLocalPref(key, JSON.stringify(value)); },
  };
}

export function createCodemieService({ invoke, listen, runLog, platform, now = Date.now, setupRunning = () => false, cache = memoryCache() }) {
  const cm = emptyCodemie();
  const cmd = cliCommands(platform);
  const listeners = new Set();
  const retry = {}; // tier -> when its last read failed
  const notes = new Map(); // agent command -> note kept across reloads
  let loading = null;
  let ensuring = null;
  let guarded = 0;
  let streamSeq = 0;

  const notify = () => { for (const fn of [...listeners]) fn(); };

  /** Run one CLI command. `check: false` returns a failed run instead of throwing. */
  async function run(command, { stream = false, verb, check = true } = {}) {
    const entry = runLog.start(command);
    const lines = [];
    let code = 1;
    try {
      if (stream) {
        const streamId = `codemie-${++streamSeq}`;
        const un = await listen('engine:cmd-line', (e) => {
          const p = e?.payload;
          if (!p || p.id !== streamId) return;
          lines.push({ text: String(p.text ?? ''), tag: p.tag || 'stdout' });
          entry.append(`${p.text}\n`);
        });
        try {
          code = await invoke('run_stream', { cmd: command, streamId });
        } finally {
          un();
        }
      } else {
        const r = (await invoke('run_capture', { cmd: command })) || {};
        code = r.code ?? 1;
        for (const [text, tag] of [[r.stdout, 'stdout'], [r.stderr, 'stderr']]) {
          for (const line of String(text || '').split(/\r?\n/)) if (line) lines.push({ text: line, tag });
        }
        entry.append(lines.map((l) => l.text).join('\n'));
      }
    } catch (e) {
      const text = String(e?.message ?? e);
      lines.push({ text, tag: 'stderr' });
      entry.append(text);
      code = 1;
    }
    entry.finish(code);
    const output = lines.map((l) => l.text).join('\n');
    const result = { code, lines, output, stdout: lines.filter((l) => l.tag === 'stdout').map((l) => l.text).join('\n') };
    if (code !== 0 && check) {
      throw Object.assign(new Error(failureMessage(lines.map((l) => l.text), verb)), { cmd: command, output, code });
    }
    return result;
  }

  async function guard(on) {
    if (on ? guarded++ === 0 : --guarded === 0) {
      await invoke('workspace_installer_busy', { busy: on }).catch(() => {});
    }
  }

  /**
   * One operation under `key`: marks it busy, clears and records its error, and holds the quit
   * guard. `busy[key]` is set before the first await, so a second call sees it at once.
   */
  async function operation(key, fn, { blocksQuit = true, busy = true } = {}) {
    cm.busy[key] = busy;
    delete cm.errors[key];
    notify();
    if (blocksQuit) await guard(true);
    try {
      return await fn();
    } catch (e) {
      cm.errors[key] = { message: e?.message || String(e), output: e?.output ?? '' };
      throw e;
    } finally {
      delete cm.busy[key];
      if (blocksQuit) await guard(false);
      notify();
    }
  }

  const agentBusy = () => (cm.agents || []).some((a) => cm.busy[a.command]) || Object.keys(cm.busy).some((k) => k.startsWith('agent:'));

  /** `kind` ('install', 'update' or 'remove') stays in `busy['agent:<name>']` while it runs: an
   *  update shows on the agent's row in Inbox → Decisions. */
  function agentOperation(name, kind, fn) {
    assertSafe('agent', name);
    if (agentBusy()) return Promise.reject(new Error('Another coding agent is still being worked on. Try again when it finishes.'));
    cm.busy[`agent:${name}`] = kind;
    return operation(name, fn).finally(() => { delete cm.busy[`agent:${name}`]; });
  }

  /** `codemie list` and `update --check` side by side; a failed list leaves the agents unreadable. */
  async function readAgents() {
    const [list, check] = await Promise.all([run(cmd.list, { check: false }), run(cmd.updateCheck, { check: false })]);
    if (list.code !== 0) {
      // Keep the last-known list; with none, the page says the agents could not be listed.
      if (!Array.isArray(cm.agents)) cm.agents = null;
      retry.agents = now();
      return;
    } else {
      const updates = check.code === 0 ? parseUpdateStatus(check.output) : [];
      const below = new Set((cm.agents || []).filter((a) => a.belowMinimum).map((a) => a.command));
      cm.agents = joinUpdateStatus(parseAgentList(list.stdout || list.output), updates).map((a) => ({
        ...a,
        ...(below.has(a.command) && a.installed ? { belowMinimum: true } : {}),
        ...(notes.has(a.command) ? { note: notes.get(a.command) } : {}),
      }));
    }
    tierRead('agents');
  }

  /** Last-known values for the next launch: what is already in the page state, never a token. */
  function writeCache() {
    try {
      cache.set({
        agents: Array.isArray(cm.agents) ? cm.agents.map(withoutDerived) : null,
        gateway: cm.gateway,
        clients: cm.clients,
        auth: { state: cm.auth.state, detail: '' },
        version: cm.runtime.version,
        readAt: cm.readAt,
      });
    } catch { /* a cache that cannot be written is no cache */ }
  }

  /** A live read of a slow tier landed: stamp it, drop the "cached" mark and remember it. */
  function tierRead(tier) {
    delete retry[tier];
    cm.readAt[tier] = now();
    cm.cached = false;
    writeCache();
  }

  /** Draw the last-known values at launch; anything unusable in the cache is skipped. */
  function applyCache() {
    let c = null;
    try { c = cache.get(); } catch { return; }
    if (!isObject(c)) return;
    let used = false;
    if (Array.isArray(c.agents) && c.agents.every(isObject)) { cm.agents = c.agents.map(withoutDerived); used = true; }
    if (isObject(c.gateway) && typeof c.gateway.state === 'string') {
      cm.gateway = { state: c.gateway.state, port: Number.isInteger(c.gateway.port) ? c.gateway.port : null, profile: typeof c.gateway.profile === 'string' ? c.gateway.profile : null };
      used = true;
    }
    if (isObject(c.clients) && Object.values(c.clients).every((v) => typeof v === 'boolean')) { cm.clients = { ...c.clients }; used = true; }
    if (isObject(c.auth) && typeof c.auth.state === 'string') { cm.auth = { state: c.auth.state, detail: '' }; used = true; }
    if (typeof c.version === 'string' && VERSION.test(c.version)) cm.runtime.version = c.version;
    if (used) cm.cached = true;
  }

  async function refreshGateway() {
    const [r, c] = await Promise.all([
      run(cmd.proxyStatus, { check: false }),
      run(cmd.proxyClients, { check: false }),
    ]);
    // A status call that failed without an answer says nothing about the gateway: keep what was known.
    const unanswered = r.code !== 0 && !r.stdout.trim() && cm.gateway.state !== 'unknown';
    if (!unanswered) cm.gateway = r.code === 0 ? parseProxyStatus(r.stdout) : { state: 'stopped', port: null, profile: null };
    cm.clients = c.code === 0 ? parseProxyClients(c.stdout) : null;
    if (unanswered) retry.gateway = now();
    else tierRead('gateway');
    notify();
    return cm.gateway;
  }

  async function refreshApps() {
    const apps = await invoke('codemie_app_states').catch(() => null);
    if (Array.isArray(apps)) cm.apps = apps;
    notify();
    return cm.apps;
  }

  async function readConfig() {
    const p = (await invoke('read_codemie_profiles').catch(() => null)) || { state: 'no-configuration', active: null, account: null, profiles: [] };
    cm.config = { state: p.state, active: p.active ?? null, account: p.account ?? null };
    cm.profiles = Array.isArray(p.profiles) ? p.profiles : [];
  }

  async function readAuth() {
    if (cm.runtime.state !== 'ready' || !cm.profiles.length) {
      cm.auth = { state: cm.profiles.length ? 'unknown' : 'no_profile', detail: '' };
      return;
    }
    const s = await invoke('check_profile_status').catch(() => null);
    if (!s?.state) {
      // The check did not answer: keep a known sign-in state rather than erase it.
      if (['unknown', 'no_profile'].includes(cm.auth.state)) cm.auth = { state: 'unknown', detail: '' };
      retry.auth = now();
      return;
    }
    cm.auth = { state: s.state, detail: s.detail || '' };
    tierRead('auth');
  }

  /**
   * Read what is due. `config` (profiles, apps) is native and always read. The slow tiers, which
   * start CLI processes, are read when `force`d, named in `tiers`, or older than their TTL: sign-in
   * 10 min, agents 6 h. The gateway is read only when forced or named (its view is on screen) and
   * older than 2 min. Skipped while setup writes the config.
   * `begin` returns { fast, all }: `fast` ends once config is read, `all` once every tier is.
   */
  let queued = null;
  function begin({ force = false, tiers = [] } = {}) {
    if (setupRunning()) return { fast: Promise.resolve(), all: Promise.resolve() };
    // A forced reload asked for during a read (after an install, say) reads again once that
    // read ends: the one in flight started before the change.
    if (loading) {
      if (!force) return loading;
      queued ||= loading.all.then(() => { queued = null; return begin({ force: true }).all; });
      return { fast: queued, all: queued };
    }
    const wants = new Set(force ? TIERS : tiers);
    const stale = (tier) => (cm.readAt[tier] === null || now() - cm.readAt[tier] >= TTL[tier]) && !(now() - (retry[tier] ?? -Infinity) < RETRY_MS);
    const due = (tier) => force || (tier === 'gateway' ? wants.has(tier) && stale(tier) : wants.has(tier) || stale(tier));
    let reachFast;
    const fast = new Promise((resolve) => { reachFast = resolve; });
    const all = (async () => {
      await Promise.all([readConfig(), refreshApps()]);
      if (cm.runtime.state !== 'ready' || !cm.profiles.length) await readAuth();
      cm.loaded = true;
      notify();
      reachFast();
      const reads = [];
      if (due('auth')) reads.push(readAuth());
      if (cm.runtime.state === 'ready') {
        if (due('agents')) reads.push(readAgents());
        if (due('gateway')) reads.push(refreshGateway());
      }
      await Promise.all(reads);
      notify();
    })().finally(() => { reachFast(); loading = null; });
    loading = { fast, all };
    return loading;
  }

  const load = (opts) => begin(opts).all;

  async function readVersion() {
    const r = await run(cmd.version, { check: false });
    const v = r.code === 0 ? versionsIn(r.output)[0] : null;
    if (v) { cm.runtime.version = v; writeCache(); notify(); }
    return v || null;
  }

  /**
   * What Connect's update schedule last found: the CLI that runs, npm's latest and when npm last
   * answered. The start of a round (`checking`) only repeats what is known, so it is skipped: it
   * could undo a version this page read itself since. A new CLI reads the agents again.
   */
  function applyUpdates(view, { reload = true } = {}) {
    const cli = view?.cli;
    if (!isObject(cli) || view.checking) return;
    const before = cm.runtime.version;
    if (typeof cli.current === 'string' && VERSION.test(cli.current)) cm.runtime.version = cli.current;
    cm.runtime.latest = typeof cli.latest === 'string' && VERSION.test(cli.latest) ? cli.latest : null;
    if (Number.isFinite(cli.checkedAt)) cm.runtime.checkedAt = cli.checkedAt * 1000;
    const changed = !!before && cm.runtime.version !== before;
    if (cm.runtime.shadowed && cm.runtime.version !== cm.runtime.shadowed.version) cm.runtime.shadowed = null;
    writeCache();
    notify();
    if (reload && changed && cm.runtime.state === 'ready') load({ force: true }).catch(() => {});
  }

  function ensureRuntime() {
    if (ensuring) return ensuring;
    ensuring = (async () => {
      Object.assign(cm.runtime, { state: 'downloading', fraction: 0, error: '', network: false, phase: null });
      notify();
      const un = await listen('runtime:progress', (e) => {
        const p = e?.payload || {};
        if (typeof p.fraction === 'number') cm.runtime.fraction = p.fraction;
        cm.runtime.phase = p.phase || cm.runtime.phase;
        notify();
      });
      try {
        await operation('runtime', () => invoke('ensure_runtime'));
        Object.assign(cm.runtime, { state: 'ready', fraction: 1 });
        notify();
      } catch (e) {
        const error = String(e?.message ?? e);
        Object.assign(cm.runtime, { state: 'failed', error, network: /^download failed:/.test(error) });
        notify();
        throw e;
      } finally {
        un();
        ensuring = null;
      }
      // The download told the schedule which CLI it installed (`updates:changed`); the schedule
      // moves it to a newer one in its own time, not on top of setup.
      await load({ force: true });
    })();
    return ensuring;
  }

  async function boot() {
    applyCache();
    const ready = await invoke('runtime_ready').catch(() => false);
    const hs = await invoke('check_handshake_state').catch(() => null);
    if (hs?.global_found) cm.runtime.ownCli = { version: hs.global_version || null, bundledFirst: !!hs.bundled_takes_precedence };
    cm.org = (await invoke('codemie_org_defaults').catch(() => null)) || null;
    // The CLI's version comes from Connect's update schedule, never a CLI run at launch. Heard
    // first: every change after that is sent, so a change heard before the status answer is newer.
    let heard = false;
    await listen('updates:changed', (e) => { heard = true; applyUpdates(e?.payload); });
    const status = await invoke('updates_status').catch(() => null);
    if (!heard) applyUpdates(status, { reload: false });
    if (!ready) ensureRuntime().catch(() => {});
    else cm.runtime.state = 'ready';
    // Boot resumes once config is read; the CLI reads carry on behind it.
    await begin({ force: true }).fast;
  }

  async function checkUrl(url) {
    const entry = runLog.start(`Check ${url} answers as CodeMie`);
    const r = (await invoke('codemie_url_check', { url }).catch((e) => ({ verdict: 'unreachable', status: null, detail: String(e?.message ?? e) }))) || {};
    entry.append(r.detail || '');
    entry.finish(r.verdict === 'codemie' ? 0 : 1);
    return { verdict: r.verdict || 'unreachable', status: r.status ?? null, detail: r.detail || '' };
  }

  const profileOp = (command, verb) => operation('profile', async () => {
    await run(command, { verb });
    await load({ force: true });
  });

  function switchProfile(name) {
    return profileOp(cmd.switchProfile(name), 'Switching profiles');
  }

  function renameProfile(from, to) {
    let command;
    try { command = cmd.renameProfile(from, to); } catch (e) { return Promise.reject(e); }
    return profileOp(command, 'Renaming the profile');
  }

  function deleteProfile(name) {
    let command;
    try { command = cmd.deleteProfile(name); } catch (e) { return Promise.reject(e); }
    return profileOp(command, 'Deleting the profile');
  }

  function signIn(url) {
    let command;
    try { command = cmd.login(url); } catch (e) { return Promise.reject(e); }
    return operation('signin', async () => {
      const r = await run(command, { stream: true, verb: 'Signing in' });
      // `profile login` exits 0 when it refuses; its ❌ / ✗ line is the only signal.
      const error = findLoginError(r.lines.map((l) => l.text));
      if (error) throw Object.assign(new Error(error.replace(/^\s*(✗|❌)\s*/, '')), { cmd: command, output: r.output, code: r.code });
      await readAuth();
      notify();
    });
  }

  function installAgent(name) {
    return agentOperation(name, 'install', async () => {
      notes.delete(name);
      try {
        await run(cmd.install(name), { stream: true, verb: 'Installing' });
      } finally {
        await load({ force: true });
      }
    });
  }

  function updateAgent(name) {
    return agentOperation(name, 'update', async () => {
      notes.delete(name);
      const row = () => (cm.agents || []).find((a) => a.command === name);
      const was = { version: row()?.version, latest: row()?.latest, old: !!row()?.belowMinimum };
      let r;
      try {
        r = await run(cmd.update(name), { stream: true, verb: 'Updating' });
      } finally {
        await load({ force: true });
      }
      // The new version went to ~/.codemie/agents, yet the one that runs is still old: another copy
      // (Homebrew, npm) comes first on PATH. Say where, as for the CLI; the agent stays too old.
      const agent = row();
      const stale = !!agent?.installed && !!agent.version
        && (was.latest ? agent.version.localeCompare(was.latest, undefined, { numeric: true }) < 0 : was.old && agent.version === was.version);
      if (stale) {
        const where = firstLine(await run(cmd.commandPath(name), { check: false }));
        if (where && !/[\\/]\.codemie[\\/]agents[\\/]/.test(where)) {
          const message = `${agentDisplay(agent).name}${was.latest ? ` ${was.latest}` : ''} was installed, but Connect and Terminal still run ${agent.version} from ${where}, which comes first on your PATH. Update or remove that copy, then check again.`;
          throw Object.assign(new Error(message), { cmd: cmd.update(name), output: r.output, shadowed: true });
        }
      }
      if (agent) delete agent.belowMinimum;
    });
  }

  function removeAgent(name) {
    return agentOperation(name, 'remove', async () => {
      notes.delete(name);
      try {
        await run(cmd.uninstall(name), { stream: true, verb: 'Removing' });
      } finally {
        await load({ force: true });
      }
      // Removed, yet still listed: another copy lives outside CodeMie. Say where.
      const agent = (cm.agents || []).find((a) => a.command === name);
      if (agent?.installed) {
        const where = await run(cmd.commandPath(name), { check: false });
        const path = where.code === 0 ? where.output.split('\n').map((l) => l.trim()).find(Boolean) : null;
        const note = `Removed CodeMie’s copy. ${agent.name} is still installed ${path ? `at ${path}` : 'elsewhere'}, outside CodeMie.`;
        notes.set(name, note);
        agent.note = note;
        notify();
      }
    });
  }

  function connectApps(ids, profile) {
    const flags = ids.map((id) => APPS.find((a) => a.id === id)?.connectFlag).filter(Boolean);
    if (!flags.length) return Promise.reject(new Error('Nothing to connect.'));
    let command;
    try { command = cmd.proxyConnect(flags, profile); } catch (e) { return Promise.reject(e); }
    return operation('apps', async () => {
      try {
        await run(command, { verb: 'Connecting' });
      } finally {
        await Promise.all([refreshGateway(), refreshApps()]);
      }
    });
  }

  function disconnectApp(id) {
    const flag = APPS.find((a) => a.id === id)?.disconnectFlag;
    return operation(`app:${id}`, async () => {
      try {
        await run(cmd.proxyDisconnect(flag), { verb: 'Disconnecting' });
      } finally {
        await Promise.all([refreshGateway(), refreshApps()]);
      }
    });
  }

  const gatewayOp = (build, profile, verb) => {
    let command;
    try { command = build(profile); } catch (e) { return Promise.reject(e); }
    return operation('gateway', async () => {
      try {
        await run(command, { verb });
      } finally {
        await refreshGateway();
      }
    });
  };

  async function runDoctor() {
    return operation('doctor', async () => {
      const r = await run(cmd.doctor, { stream: true, check: false });
      const records = parseDoctorOutput(r.stdout);
      const { rows, summary } = groupDoctorResults(records);
      cm.health = { rows, summary, checkedAt: now(), code: r.code };
      const failing = rows.filter((row) => row.group === 'tools' && row.status === 'fail').map((row) => row.label);
      for (const a of cm.agents || []) {
        if (a.installed && failing.some((label) => label === a.name || label.startsWith(`${a.name} `))) a.belowMinimum = true;
      }
      notify();
      return cm.health;
    }, { blocksQuit: false });
  }

  function updateCli() {
    const own = !!cm.runtime.ownCli;
    return operation('cli', async () => {
      if (!own) {
        const v = await invoke('update_cli');
        if (v) cm.runtime.version = v;
        cm.runtime.checkedAt = now();
      } else {
        const target = cm.runtime.latest;
        const r = await run(cmd.selfUpdate, { stream: true, verb: 'Updating CodeMie' });
        // A copy the CLI can't update in place (an `npm link`) gets the new version in
        // ~/.codemie/agents, behind the old one on PATH: installed, yet not what runs.
        const v = await readVersion();
        if (target && v && v.localeCompare(target, undefined, { numeric: true }) < 0) {
          const path = firstLine(await run(cmd.commandPath('codemie'), { check: false }));
          const real = cmd.activePackageDir ? firstLine(await run(cmd.activePackageDir, { check: false })) : null;
          const link = real && !/[\\/]node_modules[\\/]@codemieai[\\/]code$/.test(real) ? real : null;
          const message = link
            ? `CodeMie ${target} was installed, but Connect and Terminal still run ${v} from your npm link to ${link}. Update that checkout (git pull, then npm run build) or run npm unlink -g @codemieai/code, then check again.`
            : `CodeMie ${target} was installed, but Connect and Terminal still run ${v}${path ? ` from ${path}` : ''}, which comes first on your PATH. Update or remove that copy, then check again.`;
          cm.runtime.shadowed = { version: v, message, output: r.output };
          throw Object.assign(new Error(message), { output: r.output });
        }
        cm.runtime.shadowed = null;
        // The schedule never installs over the person's CLI, so this is a plain check: it learns
        // the version that runs now, which the next launch draws.
        invoke('updates_check', { force: true }).then((view) => applyUpdates(view)).catch(() => {});
      }
      await load({ force: true });
    }, { busy: own ? 'install' : true });
  }

  /**
   * A round of Connect's update schedule, now: npm's latest and the version that runs (the copy may
   * have changed since: a checkout rebuilt, a link removed). Connect's own copy moves to a newer
   * CLI in the same round. No quit guard: it would mark the installer busy and hold that install.
   */
  function checkCli() {
    return operation('cli', async () => {
      const view = await invoke('updates_check', { force: true });
      applyUpdates(view);
      // Only npm failing fails this check; GitHub (Connect's own release) is not the CLI's.
      if (view?.cli?.error) throw new Error(view.cli.error);
    }, { blocksQuit: false });
  }

  return {
    state: cm,
    subscribe(fn) { listeners.add(fn); return () => listeners.delete(fn); },
    busy: () => guarded > 0 || Object.keys(cm.busy).length > 0,
    /** Run `fn` (a guided setup) under the quit guard, however many operations it nests. */
    async hold(fn) {
      await guard(true);
      try {
        return await fn();
      } finally {
        await guard(false);
      }
    },
    boot,
    load,
    ensureRuntime,
    checkUrl,
    switchProfile,
    renameProfile,
    deleteProfile,
    signIn,
    installAgent,
    updateAgent,
    removeAgent,
    refreshGateway,
    refreshApps,
    connectApps,
    disconnectApp,
    startGateway: (profile) => gatewayOp(cmd.proxyStart, profile, 'Starting the gateway'),
    restartGateway: (profile) => gatewayOp(cmd.proxyRestart, profile, 'Restarting the gateway'),
    openDownload: (id) => invoke('open_app_download', { appId: id }),
    runDoctor,
    updateCli,
    checkCli,
    openInTerminal: ({ folder, launcher, profile }) => invoke('open_agent_in_terminal', { folder, launcher, profile }),
    /** A coding agent in a tab of Connect's own terminal (the dock opens on it). */
    openInConnect: ({ folder, launcher, profile, agent }) => invoke('terminal_open_agent', { start: { folder, launcher, profile, agent } }),
    pickFolder: () => invoke('pick_project_folder'),
    clearError(key) { delete cm.errors[key]; notify(); },
  };
}
