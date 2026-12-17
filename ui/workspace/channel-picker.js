// Teams channels Connect has listed (the `channels` catalog that `sources_more` fills), shared by
// the flow editor (trigger picks, name rules, the Read item's picks) and the Communication Rules
// dialog. The match preview mirrors native's `ChannelSelector` (automations/rules.rs) and the cap
// mirrors `watched_channels_for_connection` (graph.rs); both are display only.
import { records } from './selectors.js';

/** Channels added by name rules, plain names and team-only entries, at most, per account. */
export const RULE_CHANNELS_MAX = 20;

/** A name rule's kinds, as `trigger.channelPatterns[].match` spells them. */
export const PATTERN_MATCHES = [['starts_with', 'Name starts with'], ['ends_with', 'Name ends with'], ['contains', 'Name contains'], ['is', 'Name is']];

const str = v => String(v ?? '').trim();
const lower = v => str(v).toLowerCase();
/** A `channels` entry without its optional `channel:` prefix. */
const entryOf = v => str(v).replace(/^channel:/, '').trim();
/** `team:channel` as native's `parse_channel_ref` reads it, or null. */
function channelRef(value) {
  const at = value.indexOf(':');
  if (at < 0) return null;
  const team = value.slice(0, at).trim();
  const channel = value.slice(at + 1).trim();
  if (!team || !channel || /\/|\.\./.test(team) || /\/|\.\./.test(channel)) return null;
  return `${team}:${channel}`;
}

/** The catalog's channels in order: `{id: 'team:channel', teamId, channelId, teamName, name, label}`. */
export function channelCatalog(s) {
  const values = records(s, 'catalog').find(r => r.id === 'channels')?.data?.values || [];
  return values.map(v => {
    const id = str(v.id) || (v.teamId && v.channelId ? `${v.teamId}:${v.channelId}` : '');
    if (!id.includes(':')) return null;
    const teamId = str(v.teamId) || id.slice(0, id.indexOf(':'));
    const channelId = str(v.channelId) || id.slice(id.indexOf(':') + 1);
    const name = str(v.channelName || v.displayName);
    const teamName = str(v.teamName) || teamId;
    return { id, teamId, channelId, teamName, name, label: str(v.label) || `${teamName} · #${name || channelId}` };
  }).filter(Boolean);
}

/** Team channels Connect has listed, as `[team:channel, label]` for a select. */
export const channelChoices = s => channelCatalog(s).map(c => [c.id, c.label]);

/** The catalog's teams in order, once each: `{id, name}`. */
export function channelTeams(catalog) {
  const seen = new Map();
  for (const c of catalog) if (!seen.has(c.teamId)) seen.set(c.teamId, { id: c.teamId, name: c.teamName });
  return [...seen.values()];
}

/** Whether name rule `p` names a channel called `name` (case ignored). */
function patternNames(p, name) {
  const n = lower(name);
  const text = lower(p.text);
  if (!text) return false;
  switch (p.match) {
    case 'starts_with': return n.startsWith(text);
    case 'ends_with': return n.endsWith(text);
    case 'contains': return n.includes(text);
    case 'is': return n === text;
    default: return false;
  }
}
const inTeams = (p, team) => (p.teams || []).some(t => lower(t) === lower(team));

/** The catalogued channels name rule `p` matches, in catalog order. */
export const patternMatches = (p, catalog) => catalog.filter(c => inTeams(p, c.teamId) && patternNames(p, c.name));

/**
 * What a plain-name `entry` of `channels` resolves to in `catalog`: the one channel with that name,
 * else the one within the teams of the exact `picks`; null when none or several (native watches
 * nothing for it then).
 */
export function plainNameChannel(entry, catalog, picks = []) {
  const named = catalog.filter(c => lower(c.name) === lower(entry));
  if (named.length === 1) return named[0];
  const picked = named.filter(c => picks.some(p => lower(p.slice(0, p.indexOf(':'))) === lower(c.teamId)));
  return picked.length === 1 ? picked[0] : null;
}

/**
 * A stored `trigger.channels` entry as text: a `{teamId, channelId}` object saved by older versions
 * reads as the `team:channel` pick it names, as native's `RawChannelEntry` does.
 */
export function channelEntryText(v) {
  if (v && typeof v === 'object') return v.teamId && v.channelId ? `${str(v.teamId)}:${str(v.channelId)}` : '';
  return String(v ?? '');
}

/** The catalogued channels a saved `Team · #Channel` title names (team and channel name, case ignored). */
export function titledChannels(entry, catalog) {
  const at = entry.indexOf(' · #');
  if (at < 0) return [];
  const team = lower(entry.slice(0, at));
  const name = lower(entry.slice(at + 4));
  return catalog.filter(c => lower(c.teamName) === team && lower(c.name) === name);
}

/** The exact `team:channel` picks among `channels`. */
export const exactPicks = channels => (channels || []).map(entryOf).map(channelRef).filter(Boolean);
/** Whether `entry` names a team of `catalog` (a team-only entry). */
export const isTeamEntry = (entry, catalog) => !entry.includes(':') && catalog.some(c => lower(c.teamId) === lower(entry));

/**
 * The `team:channel` ids a trigger (`{channels, channelPatterns}`) watches in `catalog`, as native's
 * `ChannelSelector::resolve`: exact picks, then team-only entries and plain names, then name rules;
 * each in catalog order, without duplicates.
 */
export function resolveChannels(trigger, catalog) {
  const out = [];
  const push = id => { if (!out.includes(id)) out.push(id); };
  const picks = exactPicks(trigger?.channels);
  picks.forEach(push);
  for (const entry of (trigger?.channels || []).map(entryOf)) {
    if (!entry || entry.includes(':')) continue;
    if (entry.includes(' · #')) {
      titledChannels(entry, catalog).forEach(c => push(`${c.teamId}:${c.channelId}`));
      continue;
    }
    const team = catalog.filter(c => lower(c.teamId) === lower(entry));
    if (team.length) {
      team.forEach(c => push(`${c.teamId}:${c.channelId}`));
      continue;
    }
    const one = plainNameChannel(entry, catalog, picks);
    if (one) push(`${one.teamId}:${one.channelId}`);
  }
  for (const p of trigger?.channelPatterns || []) patternMatches(p, catalog).forEach(c => push(`${c.teamId}:${c.channelId}`));
  return out;
}

const eventTrigger = a => (a?.trigger?.kind === 'event' ? a.trigger : null);

/**
 * The channels left out by the per-account cap, as `watched_channels_for_connection` decides:
 * `pinned` (enabled Communication Rules channel targets) and every enabled automation's exact
 * picks are watched and never counted; then each enabled automation in record order adds its
 * resolved channels, the first `RULE_CHANNELS_MAX` new ones watched, the rest over the cap.
 */
export function overCapChannels(automations, catalog, { pinned = [] } = {}) {
  const enabled = (automations || []).filter(a => a?.enabled !== false && eventTrigger(a));
  const watched = new Set(pinned.map(entryOf).map(channelRef).filter(Boolean));
  for (const a of enabled) exactPicks(eventTrigger(a).channels).forEach(id => watched.add(id));
  const over = [];
  let added = 0;
  for (const id of enabled.flatMap(a => resolveChannels(eventTrigger(a), catalog))) {
    if (watched.has(id) || over.includes(id)) continue;
    if (added < RULE_CHANNELS_MAX) {
      watched.add(id);
      added++;
    } else over.push(id);
  }
  return over;
}

/** Enabled Communication Rules' channel targets (`team:channel`), as the watched set pins them. */
export function pinnedChannels(s) {
  return records(s, 'comm_rule').map(r => r.data || {})
    .filter(d => d.enabled !== false && d.mode !== 'off' && d.targetKind === 'channel')
    .map(d => channelRef(entryOf(d.targetRef)) || (d.teamId && d.channelId ? `${str(d.teamId)}:${str(d.channelId)}` : null))
    .filter(Boolean);
}

/** Whether Microsoft refused channel access for the connection (`connection.refused`). */
export const channelsRefused = s => !!s?.connection?.refused?.includes('channels');

/** Whether the connection exists, never turned channels on and was not refused them either. */
const channelsOff = s => !!s?.connection && !channelsRefused(s) && !s.connection.enabled?.includes('channels');

/** What the flow editor needs for its channel picks, rules and preview, from snapshot `s`. */
export function channelContext(s, extra = {}) {
  return {
    refused: channelsRefused(s),
    off: channelsOff(s),
    catalog: channelCatalog(s),
    automations: records(s, 'automation').map(r => ({ ...r.data, id: r.id })),
    pinned: pinnedChannels(s),
    ...extra,
  };
}

/**
 * Lists the Teams channels again (`sources_more`): `null` when done, else the error to show,
 * with `consent: 'channels'` when Microsoft wants the channel permission first.
 */
export async function refreshChannels(mutate) {
  try {
    await mutate('sources_more', { kind: 'channels' });
    return null;
  } catch (err) {
    return { message: err?.message || String(err), ...(err?.code === 'permission_required' ? { consent: 'channels' } : {}) };
  }
}
