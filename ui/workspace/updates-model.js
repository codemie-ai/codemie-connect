// Update items for Inbox → Decisions, the bell and the Settings dot (spec §6.3), derived from the
// update state Rust keeps (`UpdatesView`, times in seconds) and the CodeMie state, never stored.
// Rust only keeps what "Later" and "Skip this version" were sent; what they hide is decided here.
import { agentOldNotice, agentStatus, cliBelowMinimum, cliOldNotice } from './codemie/model.js';
import { BUILTIN_AGENT, agentDisplay } from './codemie/catalog.js';

const DAY = 24 * 60 * 60;

/** "Later": the `until` (seconds) that puts an item off for 24 h from `nowMs`. */
export const laterUntil = (nowMs = Date.now()) => Math.floor(nowMs / 1000) + DAY;

const parse = v => /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+.*)?$/.exec(String(v ?? ''));

/** `latest` is a newer version than `current` in semver order, where a prerelease comes before its
 *  release (`0.18.0-beta.1` < `0.18.0`). Anything that isn't a version is never newer. */
export function isNewer(current, latest) {
  const a = parse(current);
  const b = parse(latest);
  if (!a || !b) return false;
  for (let i = 1; i <= 3; i++) if (Number(a[i]) !== Number(b[i])) return Number(b[i]) > Number(a[i]);
  if (!a[4] || !b[4]) return !!a[4] && !b[4];
  return b[4].localeCompare(a[4], undefined, { numeric: true }) > 0;
}

/** The newer Connect the last check found, or null. */
export function newerApp(updates) {
  const app = updates?.app;
  return app && isNewer(app.current, app.latest) ? app.latest : null;
}

/**
 * The CodeMie CLI as Inbox → Decisions and Settings → Updates both read it: the version that runs
 * (the last check's when none was read), npm's latest, whether it is the person's own npm copy and
 * newer there, below the server's minimum, or `shadowed` (an update went in, yet an older copy
 * still runs first).
 */
export function cliFacts(updates, cm) {
  const cli = updates?.cli || {};
  const version = cm?.runtime?.version || cli.current || null;
  return {
    version,
    latest: cli.latest || null,
    own: !!cli.own,
    newer: !!cli.own && isNewer(version, cli.latest),
    below: cliBelowMinimum({ runtime: { version } }),
    shadowed: cm?.runtime?.shadowed || null,
    checkedAt: Number.isFinite(cli.checkedAt) ? cli.checkedAt : null,
  };
}

/** What the bell and the Decisions lane count: the items that ask for something. */
export const decisionCount = items => items.filter(i => !i.quiet).length;

/** What a page drew of the update items (keys, versions, quiet, an update that runs): a CodeMie
 *  change that moves it redraws the bell, Decisions and the Settings dot on any page. */
export const updatesSignature = items => JSON.stringify(items.map(i => [i.key, i.version ?? null, !!i.quiet, i.busy ?? null]));

/** What the CodeMie CLI's running job is (`busy.cli`), as its Decisions row and Settings → Updates
 *  say it: the newer version going in (the person's copy updating, or Connect's own, which any check
 *  round moves on), else a check. '' while nothing runs. `f`: `cliFacts`. */
export function cliBusyText(cm, f) {
  const busy = cm?.busy?.cli;
  if (!busy) return '';
  return f.latest && isNewer(f.version, f.latest) && (busy === 'install' || !f.own) ? `Installing ${f.latest}…` : 'Checking…';
}

/**
 * The update items, the ones a version below a minimum makes urgent first (they ignore "Later" and
 * cannot be skipped), the quiet "updated" note last:
 * `{ key, title, text, version?, actions, quiet?, busy? }`, `busy` saying how the CLI's or an
 * agent's update goes while it runs, `actions` from 'install', 'update-cli',
 * 'check-cli' (an update went in, yet an older copy still runs first), 'update-agent',
 * 'review-agents', 'later' and 'skip'.
 */
export function updateItems(updates, cm, nowMs = Date.now()) {
  const u = updates || {};
  const deferred = u.deferred || {};
  const hidden = (key, version) => {
    const d = deferred[key];
    return !!d && ((Number(d.until) || 0) * 1000 > nowMs || (version != null && d.skip === version));
  };
  const urgent = [];
  const offers = [];
  const quiet = [];

  const appLatest = newerApp(u);
  if (appLatest && !hidden('update:app', appLatest)) {
    const installable = u.installable !== false;
    offers.push({
      key: 'update:app',
      title: `CodeMie Connect ${appLatest} is available`,
      text: installable ? 'Your workspace and tool configuration are kept.' : unsignedText(appLatest),
      version: appLatest,
      actions: installable ? ['install', 'later', 'skip'] : ['later', 'skip'],
    });
  }

  const cli = u.cli || {};
  const f = cliFacts(u, cm);
  const cliBusy = cliBusyText(cm, f);
  const cliRuns = cliBusy ? { busy: cliBusy } : {};
  if (f.below) {
    // The Today banner's words and button.
    const old = cliOldNotice(f.version, f.shadowed);
    urgent.push({ key: 'update:cli', title: old.title, text: old.text, version: f.latest || f.version, actions: [old.canUpdate ? 'update-cli' : 'check-cli'], ...cliRuns });
  } else if (f.newer && !hidden('update:cli', f.latest)) {
    offers.push({
      key: 'update:cli',
      title: `CodeMie CLI ${f.latest} is available`,
      text: f.shadowed?.message || `You have ${f.version}, your npm copy. Profiles and agents are kept.`,
      version: f.latest,
      actions: [f.shadowed ? 'check-cli' : 'update-cli', 'later', 'skip'],
      ...cliRuns,
    });
  }
  if (!cli.own && cli.current && Number.isFinite(cli.updatedAt) && nowMs < (cli.updatedAt + DAY) * 1000) {
    quiet.push({
      key: 'update:cli-done',
      title: `CodeMie CLI updated to ${cli.current}`,
      text: `Connect updated its own copy${cli.updatedFrom ? ` from ${cli.updatedFrom}` : ''}. Profiles and agents are kept.`,
      version: cli.current,
      actions: [],
      quiet: true,
    });
  }

  const agents = (cm?.agents || []).filter(a => a.installed);
  for (const a of agents.filter(x => x.belowMinimum)) {
    const updating = cm.busy?.[`agent:${a.command}`] === 'update' ? { busy: `Updating ${agentDisplay(a).name}…` } : {};
    urgent.push({ key: `agent-old:${a.command}`, ...agentOldNotice(a), version: a.version || undefined, actions: ['update-agent'], ...updating });
  }
  const updatable = agentsManaged(cm) ? agents.filter(a => a.command !== BUILTIN_AGENT && agentStatus(a) === 'update') : [];
  if (updatable.length && !hidden('update:agents')) {
    const n = updatable.length;
    const names = updatable.map(a => agentDisplay(a).name);
    offers.push({
      key: 'update:agents',
      title: `${n} coding agent update${n === 1 ? '' : 's'}`,
      text: `${names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names.at(-1)}` : names[0]} ${n === 1 ? 'has a newer version' : 'have newer versions'}.`,
      actions: ['review-agents', 'later'],
    });
  }
  return [...urgent, ...offers, ...quiet];
}

/** Whether Settings → Coding agents can change an agent: it asks for a sign-in (a CodeMie profile)
 *  first, so agent updates are offered only after one. A too-old agent's own Update works before. */
export const agentsManaged = cm => !!cm?.profiles?.length;

/** Installed coding agents with a newer version, too old ones included, as Settings → Coding
 *  agents counts them; none before a CodeMie profile exists. */
export const agentUpdates = cm => (agentsManaged(cm) ? cm.agents || [] : []).filter(a => a.installed && a.command !== BUILTIN_AGENT && ['update', 'too_old'].includes(agentStatus(a)));

/** A copy no team signed (a dev build) can't update itself. */
export const unsignedText = version => `This copy of Connect isn't signed, so it can't update itself. Download ${version} from the releases page.`;

/**
 * After a failed check: why, a sentence per source that failed, and when Connect tries again
 * (`nextCheckAt`, a minute at least). '' while the last check went through.
 */
export function failureText(updates, nowMs = Date.now()) {
  if (!updates?.failures) return '';
  const sentence = t => (/[.!?]$/.test(t) ? t : `${t}.`);
  const sources = [updates.app?.error, updates.cli?.error].filter(Boolean).map(t => sentence(String(t).trim()));
  const why = [...new Set(sources)].join(' ') || (updates.lastError ? sentence(`Couldn't check: ${updates.lastError}`) : "Couldn't check.");
  const n = Math.max(1, Math.ceil(((Number(updates.nextCheckAt) || 0) * 1000 - nowMs) / 60_000));
  return `${why} Connect tries again in ${n} minute${n === 1 ? '' : 's'}.`;
}
