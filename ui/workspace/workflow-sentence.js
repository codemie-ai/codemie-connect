// The setup screen of a workflow (story 2026-12-23-workflow-clarity): what it should do in the
// user's own words, its settings beside it, a preview under it and one plain sentence in the
// footer. A kind of workflow (`KINDS`) names the settings it shows; each (`SECTIONS`) says when it
// applies and draws itself. Every setting edits the same `auto-*` inputs the step editor holds,
// which stay in the form, hidden. Pure: no DOM, no store.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { avatar, button, spinner, textArea, textInput, toggle } from './ui.js';
import { RULE_CHANNELS_MAX, overCapChannels, resolveChannels } from './channel-picker.js';
import { zonedParts } from './format.js';

export const DESCRIPTION_MAX = 4000;
const DEFAULT_HOURS = { days: [1, 2, 3, 4, 5], start: '09:00', end: '18:00' };
const DAY_NAMES = { 1: 'Mon', 2: 'Tue', 3: 'Wed', 4: 'Thu', 5: 'Fri', 6: 'Sat', 7: 'Sun' };

const count = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;
/** "a, b and c" (or with `or`). */
const listed = (items, last = 'and') => (items.length > 1 ? `${items.slice(0, -1).join(', ')} ${last} ${items.at(-1)}` : items[0] || '');

/** A saved workflow that follows Teams channels: a channel message trigger with a Track block. */
export const isChannelTracking = a => a?.trigger?.kind === 'event' && a.trigger.event === 'channel_message' && !!a.track;

/** The kinds of workflow that open on the setup screen, with the settings each shows, in order, and its preview. */
const KINDS = [{ is: isChannelTracking, sections: ['channels', 'team', 'time', 'alerts'], preview: (...args) => previewView(...args) }];
const kindOf = record => KINDS.find(k => k.is(record)) || null;

// ---------------------------------------------------------------- the sentence

const RULE_WORDS = { starts_with: t => `starting with “${t}”`, ends_with: t => `ending with “${t}”`, contains: t => `with “${t}” in the name`, is: t => `named “${t}”` };

/** Whether the trigger names any channel at all; one that names none watches nothing here. */
const namesChannels = t => (t?.channels || []).length > 0 || (t?.channelPatterns || []).length > 0;

/** The trigger's channels in words, and whether there are none (`bad`). */
export function channelsText(record, { catalog = [] } = {}) {
  const t = record.trigger;
  if (!namesChannels(t)) return { text: 'No channel chosen', bad: true };
  const n = resolveChannels(t, catalog).length;
  if (!n) return catalog.length ? { text: 'No channel matches', bad: true } : { text: 'Your channels are not listed yet', bad: true };
  const [rule, ...more] = t.channelPatterns || [];
  const words = rule && !more.length && !(t.channels || []).length ? ` ${RULE_WORDS[rule.match]?.(rule.text) || ''}` : '';
  return { text: `${count(n, 'channel')}${words}`, bad: false };
}

/** Minutes of working time in words: "4 working hours", "3 h 30 min of working time". */
function workingTime(mins) {
  if (mins < 60) return `${mins} working minutes`;
  return mins % 60 ? `${duration(mins)} of working time` : count(mins / 60, 'working hour');
}
/** "3 h 30 min", "45 min". */
export function duration(mins) {
  const [h, m] = [Math.floor(mins / 60), mins % 60];
  return [h ? `${h} h` : '', m || !h ? `${m} min` : ''].filter(Boolean).join(' ');
}

function filterWords(record) {
  const t = record.trigger;
  const out = [];
  if (t.senders?.length) out.push(`only from ${listed(t.senders, 'or')}`);
  if (t.keywords?.length) out.push(`only when it mentions ${listed(t.keywords, 'or')}`);
  if (t.patterns?.length) out.push(`only when ${count(t.patterns.length, 'pattern filter')} ${t.patterns.length === 1 ? 'passes' : 'pass'}`);
  if (record.meaning) out.push(`only when it is about “${record.meaning.description}”`);
  if (t.mentionOrName) out.push('only when it mentions you');
  if (t.unansweredMins != null) out.push(`only after ${count(t.unansweredMins, 'minute')} without your answer`);
  return out;
}

/** What it does with Claude beside tracking, and whether any of it may reach a client. */
export function claudeWords(record) {
  const d = record.deliver || {};
  const out = [];
  let sends = false;
  const outcomes = (record.outcomes || []).length;
  if (outcomes) {
    out.push(`picks one of ${count(outcomes, 'outcome')} and prepares its reply`);
    sends = true;
  }
  if (d.report) out.push('publishes a report');
  if (d.createTasks) out.push('adds tasks');
  if (d.today) out.push('puts a card on Today');
  if (d.notify) out.push('sends you a notification');
  if (d.stageVaultNote) out.push('puts a note in the Knowledge vault');
  const mode = d.writeReplyMode;
  if (d.postTarget || mode === 'ask_approval' || mode === 'auto_confident') {
    const what = d.postTarget ? 'post' : 'reply';
    out.push(mode === 'auto_confident' ? `sends a ${what} on its own when it is sure` : `prepares a ${what} that is sent once you approve it`);
    sends = true;
  } else if (d.draftReply || mode === 'draft_only') out.push('drafts a reply for you');
  const runs = out.length > 0 || !!String(record.prompt || '').trim();
  return { runs, out, sends };
}

/**
 * What the workflow will do, as plain sentences: `[{text, bad?}]`. Everything it would do beside
 * tracking is named, asked for or not, and what is missing is `bad`. `marks` are the words that
 * open a setting: `[[part, words]]`. `ctx.catalog` holds the
 * Teams channels Connect has listed.
 */
export function sentenceParts(record, ctx = {}) {
  const track = record.track || {};
  const channels = channelsText(record, ctx);
  const team = (track.ourSide || []).length;
  const who = team ? `that neither you nor your team of ${team} has answered` : 'that you haven’t answered';
  const parts = [channels.bad
    ? { text: `Watches no channel yet: ${channels.text[0].toLowerCase()}${channels.text.slice(1)}.`, bad: true, marks: [['channels', 'no channel']] }
    : { text: `Watches ${channels.text} and shows you conversations ${who}${filterWords(record).map(w => `, ${w}`).join('')}.`, marks: [['channels', channels.text], ['team', team ? `your team of ${team}` : 'you']] }];
  const limit = track.limitMins;
  parts.push(limit ? { text: `One is late after ${workingTime(limit)}.`, marks: [['time', workingTime(limit)]] } : { text: 'Nothing counts as late.', marks: [['time', 'late']] });
  if (limit) {
    // Native sends "30 min left" only when the limit is longer than that.
    parts.push({ text: track.alertsOff ? 'You get no notifications.' : limit > 30 ? 'You get “30 min left” and “Overdue” notifications.' : 'You get an “Overdue” notification.', marks: [['alerts', track.alertsOff ? 'no notifications' : limit > 30 ? '“30 min left” and “Overdue” notifications' : '“Overdue” notification']] });
  }
  if (track.critical) parts.push({ text: 'Its conversations are marked critical in the Inbox.' });
  const claude = claudeWords(record);
  if (claude.runs) parts.push({ text: `Claude also runs for each new question${claude.out.length ? ` and ${listed(claude.out)}` : ''}.`, marks: [['steps', 'Claude also runs']] });
  if (!claude.sends) parts.push({ text: 'Nothing is sent to clients.' });
  return parts;
}

// ---------------------------------------------------------------- Turn on

/**
 * Why a workflow that follows channels cannot be turned on: it would show nothing. One sentence,
 * '' when it can be, or when it is another kind. `ctx` is the channel context (`channelContext`).
 */
export function turnOnBlock(record, ctx) {
  if (!isChannelTracking(record)) return '';
  if (ctx.refused) return 'Microsoft refused access to Teams channels for this account.';
  if (ctx.off) return 'Teams channels aren’t turned on for this account.';
  if (!namesChannels(record.trigger)) return 'Choose the channels to watch.';
  const matches = resolveChannels(record.trigger, ctx.catalog);
  if (!matches.length) return ctx.catalog.length ? 'No channel matches.' : 'Your Teams channels are not listed yet. Load them under Channels.';
  // Native adds the workflow saved last first.
  const others = (ctx.automations || []).filter(a => a.id !== record.id);
  const over = new Set(overCapChannels([{ ...record, enabled: true }, ...others], ctx.catalog, { pinned: ctx.pinned || [] }));
  if (matches.every(id => over.has(id))) return `Its channels are all over the ${RULE_CHANNELS_MAX}-channel limit.`;
  if (!(record.track.ourSide || []).some(p => p.userId)) return 'Add someone from your team.';
  return '';
}

/** Whether a workflow that is on matches none of the listed channels; not said before the list is read. */
export const matchesNoChannel = (a, catalog) => a.enabled && isChannelTracking(a) && catalog.length > 0 && namesChannels(a.trigger) && !resolveChannels(a.trigger, catalog).length;

/** One highlighted part of the draft: a button that opens what it says. `attrs` name what. */
const sayButton = (text, { key, attrs, open, bad }) => `<button type="button" class="ws-auto-say-part" id="auto-say-${key}" ${attrs} aria-expanded="${!!open}"${bad ? ' data-bad="true"' : ''}>${e(text)}</button>`;

/** A part and the stop or comma after it stay on one line, also when the part itself wraps. */
const keepStops = html => html.replace(/(<button\b[^>]*>[^<]*<\/button>)([.,:])/g, '<span class="ws-auto-say-keep">$1$2</span>');

/** The draft of a channel workflow: its sentences with each setting's words highlighted. */
function channelSay(record, ctx) {
  const open = ctx.editor?.open;
  return sentenceParts(record, ctx).map(({ text, bad, marks = [] }) => {
    let html = '';
    let rest = text;
    for (const [part, words] of marks) {
      const at = rest.indexOf(words);
      if (at < 0) continue;
      const attrs = part === 'steps' ? 'data-action="automation-view" data-view="steps"' : `data-action="automation-setup-open" data-part="${part}"`;
      html += e(rest.slice(0, at)) + sayButton(words, { key: part, attrs, open: open === part, bad: bad || (part === 'team' && !(record.track.ourSide || []).length) });
      rest = rest.slice(at + words.length);
    }
    return html + e(rest);
  }).join(' ');
}

/**
 * The workflow written out as a draft, its main steps highlighted (`#auto-say`). `pieces` are
 * another kind's `[{text, step?, only?, bad?}]`, each step opening its form (or the `only` half of it) beside the draft; a channel
 * workflow writes its own from its settings.
 */
export function sayHtml(record, ctx, pieces = []) {
  if (kindOf(record)) return keepStops(channelSay(record, ctx));
  return keepStops(pieces.map(p => (p.step ? sayButton(p.text, { key: p.key || p.step, attrs: `data-action="automation-select-step" data-step="${p.step}"${p.only ? ` data-only="${p.only}"` : ''}`, open: ctx.selected === p.step && (!p.only || p.only === ctx.only), bad: p.bad }) : e(p.text))).join(''));
}

// ---------------------------------------------------------------- the team

const TEAM_MAX = 20;
/** Cards of people who don't reply in these channels, at most, until a name is typed. */
const OTHERS_SHOWN = 40;
const lower = v => String(v ?? '').trim().toLowerCase();

/**
 * The people cards: `people` as the preview answers them, those who reply in the channels
 * (`replying`) apart from the rest (`others`, `more` of them not shown), then saved people it does
 * not name. Each has `on` and a `note` that tells two people of one name apart. `byMail`: saved
 * people with an address alone, which no Teams post matches.
 */
export function teamCards(people, ourSide, find = '') {
  const onTeam = new Set((ourSide || []).map(p => p.userId).filter(Boolean));
  const seen = new Set((people || []).map(p => p.userId));
  const saved = (ourSide || []).filter(p => p.userId && !seen.has(p.userId)).map(p => ({ userId: p.userId, name: p.name || p.userId, address: '', channels: 0 }));
  const all = [...(people || []), ...saved];
  const named = new Map();
  for (const p of all) named.set(lower(p.name), [...(named.get(lower(p.name)) || []), p]);
  const note = p => {
    const base = p.channels ? `Replies in ${count(p.channels, 'channel')}` : p.address || 'No replies here lately';
    const twins = named.get(lower(p.name));
    if (twins.length < 2) return base;
    const same = twins.some(x => x !== p && x.channels === p.channels && x.address === p.address);
    return [base, p.channels ? p.address : '', same ? `Teams id …${p.userId.slice(-4)}` : ''].filter(Boolean).join(' · ');
  };
  const q = lower(find);
  const cards = all.filter(p => !q || lower(p.name).includes(q) || lower(p.address).includes(q)).map(p => ({ ...p, on: onTeam.has(p.userId), note: note(p) }));
  const others = cards.filter(p => !p.channels);
  const shown = q ? others : others.filter((p, i) => i < OTHERS_SHOWN || p.on);
  return { replying: cards.filter(p => p.channels), others: shown, more: others.length - shown.length, byMail: (ourSide || []).filter(p => !p.userId) };
}

const samePerson = (a, b) => (b.userId ? a.userId === b.userId : !a.userId && lower(a.address) === lower(b.address));

/** `track` with `person` added to our side, or taken off it; `{refused}` for one too many. */
export function withTeamToggled(track, person) {
  const team = track.ourSide || [];
  const rest = team.filter(p => !samePerson(p, person));
  if (rest.length < team.length) return { track: { ...track, ourSide: rest } };
  if (team.length >= TEAM_MAX) return { refused: `Use up to ${TEAM_MAX} people for our side.` };
  return { track: { ...track, ourSide: [...team, { name: person.name || person.userId, userId: person.userId }] } };
}

/** The cards themselves, redrawn alone while a name is typed. */
export function teamListHtml(record, editor) {
  const { data, loading } = editor?.preview || {};
  const { replying, others, more, byMail } = teamCards(data?.people, record.track.ourSide, editor?.find);
  const cardHtml = p => `<button type="button" class="ws-auto-setup-person" data-action="automation-setup-person" data-card="1" data-id="${e(p.userId)}" data-name="${e(p.name)}" aria-pressed="${p.on}">${avatar({ name: p.name, size: 32, seed: p.userId })}<span><b>${e(p.name)}</b><small>${e(p.note)}</small></span>${icon('check')}</button>`;
  const group = (title, cards) => (cards.length ? `<h4>${title}</h4>${cards.map(cardHtml).join('')}` : '');
  const empty = editor?.find ? 'Nobody by that name.' : 'Nobody to show yet. People appear once Connect has read these channels.';
  return `${loading && !data ? `<p class="ws-muted ws-hint">${spinner('Reading the channels')} Reading who answers here…</p>` : ''}
    ${group('Replies in these channels', replying)}${group('Other people you know', others)}
    ${more ? `<p class="ws-muted ws-hint">${count(more, 'more person').replace('persons', 'people')}. Type a name to find them.</p>` : ''}
    ${!replying.length && !others.length && !(loading && !data) ? `<p class="ws-muted ws-hint">${empty}</p>` : ''}
    ${byMail.length ? `<h4>Added by email; can’t be matched in Teams channels</h4>${byMail.map(p => `<div class="ws-auto-setup-person">${avatar({ name: p.name, size: 32 })}<span><b>${e(p.name)}</b><small>${e(p.address)}</small></span>${button('Remove', { action: 'automation-setup-person', size: 'sm', variant: 'ghost', attrs: { 'data-address': p.address } })}</div>`).join('')}` : ''}`;
}

// ---------------------------------------------------------------- the settings

const LIMITS = [60, 120, 240, 480, 960];

/** "Mon to Fri, 09:00 to 18:00"; days that don't follow each other are listed. */
function hoursText(h) {
  const days = [...h.days].sort((a, b) => a - b);
  const run = days.length > 2 && days.at(-1) - days[0] === days.length - 1;
  return `${run ? `${DAY_NAMES[days[0]]} to ${DAY_NAMES[days.at(-1)]}` : listed(days.map(d => DAY_NAMES[d]))}, ${h.start} to ${h.end}`;
}

/** The button that opens a setting's own editor under it, or closes it. */
function opener(key, { text, bad, open }) {
  return `<button type="button" class="ws-auto-setup-pick" id="auto-setup-${key}-open" data-action="automation-setup-open" data-part="${key}" aria-expanded="${open}"${bad ? ' data-bad="true"' : ''}><span data-setup-text="${key}">${e(text)}</span>${icon(open ? 'chevron-up' : 'chevron-down')}</button>`;
}

/** Each setting: its label, the records it applies to, and its body for `(record, ctx)`. */
const SECTIONS = {
  channels: {
    label: 'Channels',
    body(record, { editor, channelsHtml, ...ctx }) {
      const open = editor?.open === 'channels';
      return `${opener('channels', { ...channelsText(record, ctx), open })}
        ${open ? `<div class="ws-auto-setup-editor">${channelsHtml}</div>` : '<small class="ws-field-hint">New channels that match a name rule join by themselves.</small>'}`;
    },
  },
  team: {
    label: 'My team',
    body(record, { editor }) {
      const team = record.track.ourSide || [];
      const open = editor?.open === 'team';
      const chip = p => `<button type="button" class="ws-auto-setup-chip" data-action="automation-setup-person" ${p.userId ? `data-id="${e(p.userId)}"` : `data-address="${e(p.address)}"`} aria-label="Remove ${e(p.name)}" title="Remove ${e(p.name)}">${avatar({ name: p.name, size: 20, seed: p.userId })}<span>${e(p.name)}</span>${icon('close')}</button>`;
      return `<div class="ws-auto-setup-chips">${team.map(chip).join('')}${button(open ? 'Done' : 'Add people', { action: 'automation-setup-open', iconName: open ? 'check' : 'plus', size: 'sm', attrs: { id: 'auto-setup-team-open', 'data-part': 'team', 'aria-expanded': String(open) } })}</div>
        ${team.length ? '' : '<p class="ws-auto-setup-bad">Nobody yet. Choose who answers clients besides you.</p>'}
        ${editor?.teamError ? `<p class="ws-field-error" role="alert">${e(editor.teamError)}</p>` : ''}
        ${open ? `<div class="ws-auto-setup-editor">
          ${textInput({ type: 'search', id: 'auto-setup-find', value: editor.find, placeholder: 'Find a person by name or email', 'aria-label': 'Find a person', autocomplete: 'off', 'aria-controls': 'auto-setup-people' })}
          <div class="ws-auto-setup-people" id="auto-setup-people" data-keep-scroll role="group" aria-label="People">${teamListHtml(record, editor)}</div>
        </div>` : ''}
        <small class="ws-field-hint">A reply from anyone here counts as an answer. You always count. This list belongs to this workflow only.</small>`;
    },
  },
  time: {
    label: 'Late after',
    body(record, { hours }) {
      const { limitMins: limit, workingHours } = record.track;
      const option = (mins, text) => `<button type="button" id="auto-setup-limit-${mins || 'none'}" data-action="automation-setup-limit" data-mins="${mins}" aria-pressed="${String(limit ?? '') === String(mins)}">${text}</button>`;
      const other = limit && !LIMITS.includes(limit) ? `${duration(limit)}, set in Advanced. ` : '';
      return `<div class="ws-segmented ws-auto-kind" role="group" aria-label="Late after">${LIMITS.map(m => option(m, duration(m))).join('')}${option('', 'Never')}</div>
        <small class="ws-field-hint">${e(other)}Working hours only: ${e(hoursText(workingHours || hours || DEFAULT_HOURS))}.</small>`;
    },
  },
  alerts: {
    label: 'Notifications',
    applies: record => !!record.track.limitMins,
    body: record => `<div class="ws-auto-switch">${toggle({ id: 'auto-setup-alerts-on', checked: !record.track.alertsOff, action: 'automation-setup-alerts', label: 'Tell me before one is late' })}
        <small>A desktop notification 30 minutes before the limit and when it is overdue. Only for you.</small></div>`,
  },
};

function sectionHtml(key, record, ctx) {
  const s = SECTIONS[key];
  if (s.applies && !s.applies(record)) return '';
  return `<section class="ws-auto-setup-section" id="auto-setup-${key}"${ctx.editor?.open === key ? ' data-open="true"' : ''} aria-labelledby="auto-setup-${key}-label"><h3 class="ws-field-label" id="auto-setup-${key}-label">${s.label}</h3>${s.body(record, ctx)}</section>`;
}

// ---------------------------------------------------------------- the preview

/** `track` with the conversation `key`, whose last message came at `at`, set aside until its next one, or (`undo`) taken back. */
export function withAside(track, { key, at }, undo = false) {
  const rest = (track.setAside || []).filter(x => x.conversation !== key);
  return { ...track, setAside: undo ? rest : [...rest, { conversation: key, at: Number(at) }] };
}

/** A conversation's state as the draft has it now: a mark just made or taken back shows before native answers. */
function stateNow(c, track) {
  const marked = (track.setAside || []).some(x => x.conversation === c.key && x.at >= c.at);
  if (marked && c.state === 'waiting') return 'set_aside';
  return !marked && c.state === 'set_aside' ? 'waiting' : c.state;
}

/** Why a channel is missing from the preview, by native's reason. */
const MISSING = {
  throttled: 'not read yet', offline: 'Connect is offline', permission_required: 'you have no access to it', not_found: 'it no longer exists',
  over_cap: `left out: over the ${RULE_CHANNELS_MAX}-channel limit`, not_selected: 'not among the sources this workspace shows',
};

function missingNote(data, zone) {
  const missing = data.channels.filter(c => c.state !== 'ok');
  if (!missing.length) return '';
  const paused = missing.some(c => c.reason === 'throttled');
  const { hour, minute } = data.retryAt ? zonedParts(data.retryAt * 1000, zone) : {};
  const at = data.retryAt ? ` Read again after ${String(hour).padStart(2, '0')}:${String(minute).padStart(2, '0')}.` : '';
  return `<div class="ws-auto-preview-missing" role="status">${icon('alert')}<div><p><strong>${missing.length === data.channels.length ? 'None of the channels could be read.' : `${count(missing.length, 'channel')} of ${data.channels.length} not shown here.`}</strong>${paused ? ` Microsoft asked Connect to slow down.${e(at)}` : ''}</p>
    <ul>${missing.map(c => `<li>${e(c.label)}<small> ${e(MISSING[c.reason] || 'it could not be read')}</small></li>`).join('')}</ul></div></div>`;
}

function previewRow(c, team) {
  const wait = c.waitedMins < 60 ? duration(c.waitedMins) : `${Math.floor(c.waitedMins / 60)} h`;
  const ask = c.ask && !team.has(c.ask.userId)
    ? `<span>${e(c.ask.name)} replied. On your team?</span>${button('Yes, add', { action: 'automation-setup-person', size: 'sm', attrs: { 'data-id': c.ask.userId, 'data-name': c.ask.name, 'data-ask': c.key } })}` : '';
  return `<li class="ws-auto-preview-row"${c.late ? ' data-late="true"' : ''}>
    <div class="ws-auto-preview-head"><strong>${e(c.channel)}</strong><span class="ws-auto-preview-wait">${c.late ? 'Late, waiting' : 'Waiting'} ${wait}</span></div>
    <p>${e(c.text || 'A message without text')}</p>
    <div class="ws-auto-preview-foot"><small>Asked by ${e(c.by)}</small>${ask}<span class="ws-spacer"></span>${button('Not a client question', { action: 'automation-setup-aside', size: 'sm', variant: 'ghost', title: 'Leave it out until someone writes in it again', attrs: { 'data-key': c.key, 'data-at': c.at } })}</div>
  </li>`;
}

/** Conversations that don't wait, in one line each under their count. */
function previewFold(key, title, rows, note, openMore) {
  if (!rows.length) return '';
  return `<details class="ws-auto-more" data-more="preview-${key}"${openMore?.has(`preview-${key}`) ? ' open' : ''}><summary class="ws-auto-more-summary">${icon('chevron-right')}<span>${title}</span></summary>
    <ul class="ws-auto-preview-list">${rows.map(c => `<li><strong>${e(c.channel)}</strong><span>${e(c.text)}</span><div>${note(c)}</div></li>`).join('')}</ul></details>`;
}

/**
 * The conversations the workflow would show now. `preview` is the editor's `{data, loading,
 * error}`, `data` native's `automation_preview` answer; `ctx.track` the draft's Track block, `zone`
 * the workspace's time zone, `openMore` the folds left open. While a new answer is on its way the last one stays, marked.
 */
export function previewView(preview, { track = {}, zone = 'UTC', openMore } = {}) {
  const { data, loading, error } = preview || {};
  const team = new Set((track.ourSide || []).map(p => p.userId).filter(Boolean));
  const all = data?.conversations || [];
  const of = state => all.filter(c => stateNow(c, track) === state);
  const waiting = of('waiting');
  const late = waiting.filter(c => c.late).length;
  const read = (data?.channels || []).filter(c => c.state === 'ok').length;
  // Nobody waiting is said only of channels that were read.
  const title = !data || (!waiting.length && read < data.channels.length) ? 'What you would see now' : `You would see ${count(waiting.length, 'conversation')} waiting`;
  let empty = '';
  if (data && !waiting.length) {
    if (!data.channels.length) empty = 'Nothing yet, because no channel matches.';
    else if (read && read === data.channels.length) empty = 'Every client has an answer.';
    else if (read) empty = `Nobody is waiting in the ${count(read, 'channel')} that could be read.`;
  }
  const undo = c => button('Undo', { action: 'automation-setup-aside', size: 'sm', variant: 'ghost', title: 'Show it as waiting again', attrs: { 'data-key': c.key, 'data-at': c.at, 'data-undo': '1' } });
  const answered = c => (c.answeredBy ? `answered by ${e(c.answeredBy === 'You' ? 'you' : c.answeredBy)}` : 'solved');
  return `<header class="ws-auto-preview-title"><h3 id="auto-preview-title" tabindex="-1" aria-live="polite">${title}</h3>
      ${late ? `<span class="ws-auto-preview-late">${late} late</span>` : ''}
      <span class="ws-spacer"></span>${loading && data ? `<span class="ws-muted ws-hint">${spinner('Updating')} Updating</span>` : ''}
      ${button('Read again', { action: 'automation-preview-refresh', iconName: 'refresh', size: 'sm', variant: 'ghost', disabled: !!loading, attrs: { id: 'auto-preview-refresh' } })}</header>
    ${data ? `<p class="ws-muted ws-hint">From the last ${data.days} days in ${count(read, 'channel')}.${data.notChecked.includes('meaning') ? ' Matching by meaning is not checked here, so fewer may show once it is on.' : ''}</p>` : ''}
    ${error ? `<p class="ws-field-error" role="alert">${e(error.message)}</p>` : ''}
    ${!data && loading ? `<p class="ws-muted ws-hint">${spinner('Reading the channels')} Reading the channels…</p>` : ''}
    ${data ? missingNote(data, zone) : ''}
    ${waiting.length ? `<ul class="ws-auto-preview-rows">${waiting.map(c => previewRow(c, team)).join('')}</ul>` : empty ? `<p class="ws-auto-preview-empty">${empty}</p>` : ''}
    ${previewFold('answered', `${of('answered').length} answered`, of('answered'), answered, openMore)}
    ${previewFold('aside', `${of('set_aside').length} not a client question`, of('set_aside'), undo, openMore)}
    ${previewFold('elsewhere', `${of('elsewhere').length} followed by another workflow`, of('elsewhere'), c => e(c.trackedBy || 'Another workflow'), openMore)}`;
}

// ---------------------------------------------------------------- the frame

/** What Build could not work out from the description, for the user to choose. */
function openQuestions(editor) {
  const hints = editor?.unresolved || [];
  if (!hints.length) return '';
  return `<ul class="ws-auto-setup-asks">${hints.map(u => `<li class="ws-auto-unresolved">${icon('info')}<span>${e(u.hint || 'One setting could not be worked out from your words. Choose it in Advanced.')}</span></li>`).join('')}</ul>`;
}

/**
 * The setup screen for `draft` (its description) and `record` (what it saves). `ctx`: the channel
 * context (`channelContext`), `hours` the workspace's working hours, `editor` the editor's state
 * and `channelsHtml` the channel picker, drawn here while its setting is open. A blank workflow has
 * no kind yet: its description, and no settings until they are filled in. Any other kind shows the
 * form of the step picked in its draft (`stepHtml`). `sayHtml` is the draft, `testHtml` its test.
 */
export function setupView(draft, record, ctx) {
  const { editor } = ctx;
  const busy = !!editor?.busy;
  const kind = kindOf(record);
  const blank = !!editor?.blank;
  const settings = !blank && !kind ? ctx.stepHtml : kind ? kind.sections.map(key => sectionHtml(key, record, ctx)).join('')
    : '<section class="ws-auto-setup-section"><h3 class="ws-field-label">Settings</h3><small class="ws-field-hint">They appear here once they are filled in from your words, for you to check and change.</small></section>';
  const said = String(draft.describe || '').trim();
  const words = `<label class="ws-field-label" for="auto-describe">What should it do?</label>
      ${textArea(draft.describe || '', { id: 'auto-describe', name: 'auto-describe', rows: 5, maxlength: DESCRIPTION_MAX, readonly: busy, placeholder: `In your own words: ${kind && !blank ? 'which channels, who answers there, and when it is late' : 'what starts it, what it looks at and what you want back'}. For example: watch every channel that ends with “support” and show me clients nobody has answered for 4 hours. My team is Mira and Tom.` })}
      <div class="ws-auto-describe-foot">
        ${button('✦ Fill in the settings', { action: 'automation-build', variant: 'magic', size: 'sm', disabled: busy, attrs: { 'aria-busy': busy ? 'true' : undefined } })}
        ${busy ? spinner('Filling in the settings') : ''}
        <span class="ws-muted ws-hint">Sets them from your words for you to check.</span>
      </div>
      ${editor?.buildError ? `<p class="ws-field-error" role="alert">Couldn't fill in the settings: ${e(editor.buildError)}</p>` : ''}`;
  return `<div class="ws-auto-setup"${kind || blank ? '' : ' data-steps="true"'}><div class="ws-auto-setup-scroll" id="auto-setup-scroll" data-keep-scroll><div class="ws-auto-setup-grid">
    <section class="ws-auto-setup-main">
      ${blank ? words : `<details class="ws-auto-more ws-auto-words" data-more="describe"${editor?.openMore?.has('describe') || busy || editor?.buildError ? ' open' : ''}><summary class="ws-auto-more-summary">${icon('chevron-right')}<span>${said ? `Your words: “${e(said)}”` : 'Describe it in your own words'}</span></summary><div class="ws-auto-more-body">${words}</div></details>`}
      ${openQuestions(editor)}
      ${blank ? '' : `<div class="ws-auto-draft"><h3 class="ws-field-label" id="auto-say-label">What it will do</h3><p class="ws-auto-say" id="auto-say" aria-labelledby="auto-say-label">${ctx.sayHtml}</p><small class="ws-field-hint">Click a highlighted part to change it.</small></div>`}
    </section>
    <aside class="ws-auto-setup-side" id="auto-setup-side" data-keep-scroll aria-label="Settings"><fieldset class="ws-auto-setup-fields"${busy ? ' disabled' : ''}>
      ${settings}
      ${button(blank ? 'Set it up step by step' : 'Advanced', { action: 'automation-view', iconName: 'sliders', size: 'sm', variant: 'ghost', title: 'Every step and option of this workflow', attrs: { 'data-view': 'steps', id: 'auto-setup-advanced' } })}
    </fieldset></aside>
    ${kind?.preview ? `<section class="ws-auto-setup-preview" id="auto-preview" aria-labelledby="auto-preview-title">${kind.preview(editor?.preview, { track: record.track, zone: ctx.zone, openMore: editor?.openMore })}</section>` : ''}
    ${ctx.testHtml ? `<section class="ws-auto-setup-preview ws-auto-setup-test" id="auto-test" aria-labelledby="auto-test-title">${ctx.testHtml}</section>` : ''}
  </div></div></div>`;
}

/** The footer: why it cannot be turned on when it would show nothing (`#auto-turn-why`), and that nothing is saved yet. */
export function sentenceHtml(record, ctx) {
  const why = turnOnBlock(record, ctx);
  return `${why ? `<p class="ws-auto-turn-why" id="auto-turn-why">${icon('alert')}<span>${record.enabled ? 'It is on, but shows nothing.' : 'Can’t be turned on yet.'} ${e(why)}</span></p>` : ''}<p class="ws-auto-setup-sentence">Nothing is saved until you save.</p>`;
}
