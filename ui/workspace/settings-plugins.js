// Settings → Plugins (DESIGN 7.1, 7.3): installed plugins, marketplaces and their catalogs, a
// plugin's permission sheet, and the dialogs that install, update, turn on and remove plugins.
// Renderers are pure (node:test imports them); `createPluginsController` holds the tab's state
// and runs its actions through `plugins_request`.
//
// Everything a manifest, a marketplace or a sheet says is untrusted text: it is escaped here and
// never inserted as HTML. A plugin's own Settings card and sections are drawn by the plugin, in
// its sandboxed frame, over a slot this page leaves for it (`data-plugin-slot`).
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { badge, button, card, emptyState, settingRow, toggle, spinner } from './ui.js';
import { agoLabel } from './format.js';
import { hostWords } from '../plugins/frame/host-words.js';
import { THIS_COMPUTER, OS_NAME } from './platform.js';
import { NO_PAGES } from '../plugins/frame-url.js';

export const UNVERIFIED = 'Unverified package · installs run with the access you approve';
const OWN = 'From CodeMie’s own marketplace · it gets the access you approve';
export const KNOWLEDGE_LATER = 'Coming later — needs Connect’s Knowledge engine';
export const PROXY_NOTE = `Git marketplaces are cloned over HTTPS with the proxy set in Connect’s environment (HTTPS_PROXY, HTTP_PROXY, ALL_PROXY, NO_PROXY). The ${OS_NAME} system proxy settings aren’t used.`;

/** How far Connect supports a sheet line: its marker's words, tone and icon, in sheet order. */
export const SUPPORT = {
  blocking: ['Blocking', 'error', 'alert'],
  unsupported: ['Unsupported', 'neutral', 'close'],
  partial: ['Partial', 'warning', 'info'],
  supported: ['Supported', 'success', 'check'],
};
const RANK = { blocking: 0, unsupported: 1, partial: 2, supported: 3 };
const statusOf = line => (SUPPORT[line?.support?.status] ? line.support.status : 'unsupported');

/** Sheet lines in the order they matter: what blocks, what won't work, what is limited, what works. */
export function orderSheet(lines = []) {
  return [...lines].sort((a, b) => RANK[statusOf(a)] - RANK[statusOf(b)] || String(a.key).localeCompare(String(b.key)));
}

const isKnowledgeLater = o => /Knowledge engine/i.test(String(o?.reason || ''));
const shortCommit = c => (typeof c === 'string' ? c.slice(0, 7) : '');

/** A sheet line for a Connect feature the plugin turns on (native `plugins::features`), not a
 *  `uses` key. */
const isFeature = l => String(l?.key ?? '').startsWith('feature:');

/** A permission sheet, every line with its support marker: first the "Turns on" block (the
 *  Connect features it turns on), then what it asks for. With `consent`, each line has a box to
 *  tick; `fresh` names the lines that are new since the user last agreed. A line of several parts
 *  (`codemie`) has each on its own. */
export function sheetList(lines, { consent = false, fresh = [], id = 'plugin-sheet' } = {}) {
  if (!lines?.length) return `<p class="ws-muted ws-hint" id="${e(id)}">It asks for no permissions.</p>`;
  const line = (l, kicker = '') => {
    const status = statusOf(l);
    const [label, tone, ico] = SUPPORT[status];
    const limit = typeof l.support?.limit === 'string' ? l.support.limit : '';
    const box = consent
      ? `<label class="ws-check ws-sheet-tick"><input type="checkbox" name="agree" value="${e(l.key)}" aria-label="Agree: ${e(l.text)}"><span class="ws-check-box" aria-hidden="true">${icon('check')}</span></label>`
      : '';
    return `<li class="ws-sheet-line ws-sheet-${status}${kicker ? ' ws-sheet-turns-on' : ''}" data-key="${e(l.key)}">${box}<div class="ws-sheet-copy">${kicker ? `<small class="ws-sheet-kicker">${e(kicker)}</small>` : ''}${String(l.text ?? '').split('\n').map(part => `<span>${e(part)}</span>`).join('')}${limit ? `<small>${e(limit)}</small>` : ''}</div><span class="ws-sheet-marks">${fresh.includes(l.key) ? badge('New', 'info') : ''}${badge(label, tone, ico)}</span></li>`;
  };
  const turnsOn = lines.filter(isFeature).map((l, i) => line(l, i ? '' : 'Turns on'));
  return `<ol class="ws-sheet" id="${e(id)}">${turnsOn.join('')}${orderSheet(lines.filter(l => !isFeature(l))).map(l => line(l)).join('')}</ol>`;
}

/** The keys to send when every line of `lines` is ticked; null while one isn't. */
export function agreement(lines, ticked) {
  const keys = (lines || []).map(l => l.key);
  const got = new Set(ticked || []);
  return keys.length === got.size && keys.every(k => got.has(k)) ? keys : null;
}

/** Where a package comes from. On a page it stands above all that the plugin says or draws itself,
 *  which could copy it. `own`: Rust says it is from CodeMie's marketplace that Connect brings
 *  with it. A plugin's id, name and marketplace's name say nothing: anybody can choose those. */
const origin = own => (own === true ? `<p class="ws-inline-note ws-origin">${icon('shield')}<span>${e(OWN)}</span></p>`
  : `<p class="ws-inline-note ws-warning ws-origin">${icon('shield')}<span>${e(UNVERIFIED)}</span></p>`);

/** The consent dialog's body: what agreeing means, and every line with a box to tick. */
export function consentBody(lines, { fresh = [], intro, own } = {}) {
  return `<p class="ws-modal-text">${e(intro || 'Tick each line to agree to it. Connect checks every call the plugin makes against what you agree to here.')}</p>
    ${origin(own)}
    ${sheetList(lines, { consent: true, fresh, id: 'plugin-consent' })}`;
}

export function removeBody(name, { speechModels = false } = {}) {
  return `<p class="ws-modal-text">${e(name)} and its files are removed from Connect. Its settings, sign-ins and stored data stay, so installing it again picks up where it was.</p>${speechModels ? `
    <p class="ws-modal-text">A call being recorded stops. Its transcript is made when meeting recording is on again.</p>` : ''}
    <label class="ws-check"><input type="checkbox" name="deleteData" data-plugin-delete-data><span class="ws-check-box" aria-hidden="true">${icon('check')}</span><span class="ws-check-text"><span>Also delete its data</span><small>Its store, settings, sign-ins and secrets on ${THIS_COMPUTER}.</small></span></label>${speechModels ? `
    <label class="ws-check"><input type="checkbox" name="removeModels"><span class="ws-check-box" aria-hidden="true">${icon('check')}</span><span class="ws-check-text"><span>Also remove the speech models${typeof speechModels === 'string' ? ` (${e(speechModels)})` : ''}</span><small>Meeting recording downloaded them into Connect’s data folder.</small></span></label>` : ''}`;
}

export function marketBody() {
  return `<label class="ws-field"><span class="ws-field-label">Marketplace</span>
      <span class="ws-market-source"><input class="ws-input" name="source" id="market-source" required autocomplete="off" spellcheck="false" placeholder="owner/repo, https://… or a folder" aria-label="Marketplace address or folder">${button('Choose folder…', { action: 'market-pick', iconName: 'folder' })}</span>
      <small class="ws-field-hint">A GitHub repository as owner/repo (optionally @branch or tag), an https:// git address, or a folder on ${THIS_COMPUTER} with a marketplace.json.</small></label>
    <p class="ws-muted ws-hint">${e(PROXY_NOTE)}</p>`;
}

// ---------------------------------------------------------------- the list

function marketRows(markets, busy) {
  return markets.map(m => {
    const kind = m.kind === 'local' ? 'Folder' : 'Git';
    const ref = m.ref ? ` @${m.ref}` : '';
    const fetched = m.kind === 'local' ? 'Read from the folder' : m.fetchedAt ? `Fetched ${agoLabel(m.fetchedAt)}${m.commit ? ` · ${shortCommit(m.commit)}` : ''}` : 'Not fetched yet';
    const working = busy[`market:${m.name}`];
    return `<div class="ws-row ws-market-row" data-market="${e(m.name)}">
      <span class="ws-row-icon">${icon(m.kind === 'local' ? 'folder' : 'link')}</span>
      <div class="ws-row-main"><strong>${e(m.name)} ${m.builtIn ? badge('Built-in', 'info') : ''}${badge(kind, 'neutral')}</strong><span class="ws-ellipsis" title="${e(m.source + ref)}">${e(m.source + ref)}</span><span class="ws-muted">${e(fetched)}</span></div>
      <div class="ws-actions">${button(working ? 'Fetching…' : m.ready ? 'Refresh' : 'Fetch', { action: 'market-refresh', iconName: 'refresh', variant: m.ready ? 'secondary' : 'primary', disabled: !!working, attrs: { 'data-market': m.name } })}${m.builtIn ? '' : button('', { action: 'market-remove', iconName: 'trash', variant: 'ghost', title: `Remove ${m.name}`, attrs: { 'data-market': m.name } })}</div>
    </div>`;
  }).join('');
}

function stateBadges(p, status) {
  const out = [];
  if (p.problem) out.push(badge('Problem', 'error', 'alert'));
  else if (!p.enabled) out.push(badge('Off', 'neutral'));
  if (p.enabled && p.loadError) out.push(badge('Didn’t load', 'error', 'alert'));
  if (p.update) out.push(badge(`Update ${p.update}`, 'info', 'update'));
  if (!p.market) out.push(badge('Taken back', 'warning'));
  if (p.enabled && status?.error) out.push(status.error === NO_PAGES ? badge(`No page on ${OS_NAME}`, 'neutral') : badge('Page failed', 'warning', 'alert'));
  return out.join('');
}

/** "Turns on: Meeting recording · Set up": the Connect features it turns on, each with Set up
 *  while it is on. */
function turnsOnLine(p) {
  if (!p.turnsOn?.length) return '';
  const features = p.turnsOn.map(f => `${e(f.label)}${p.enabled ? ` · <button type="button" class="ws-link" data-action="plugin-feature-setup" data-feature="${e(f.id)}">Set up</button>` : ''}`);
  return `<p class="ws-plugin-turns-on">Turns on: ${features.join(', ')}</p>`;
}

function installedRow(p, status, busy) {
  return `<div class="ws-row ws-plugin-row" data-plugin-id="${e(p.id)}">
    <span class="ws-plugin-icon" aria-hidden="true">${icon('puzzle')}</span>
    <button type="button" class="ws-row-main ws-plugin-open" data-action="plugin-open" data-plugin-id="${e(p.id)}"><strong>${e(p.name)} <span class="ws-muted">${e(p.version)}</span> ${stateBadges(p, status)}</strong><span class="ws-ellipsis">${e(p.problem || (p.enabled && p.loadError) || hostWords(p.summary || ''))}</span></button>
    <div class="ws-actions">
      ${p.update ? button(busy[`update:${p.id}`] ? 'Updating…' : 'Update', { action: 'plugin-update', iconName: 'update', disabled: !!busy[`update:${p.id}`], attrs: { 'data-plugin-id': p.id } }) : ''}
      ${toggle({ action: 'plugin-enable', checked: p.enabled, attrs: { 'data-plugin-id': p.id, 'aria-label': `${p.name} on`, disabled: !!p.problem || !!busy[`enable:${p.id}`] } })}
      ${button('', { action: 'plugin-open', iconName: 'chevron-right', variant: 'ghost', title: `${p.name}: details`, attrs: { 'data-plugin-id': p.id } })}
    </div>
    ${turnsOnLine(p)}
  </div>`;
}

/** The installed plugin with an offer's id, when it isn't from this marketplace: the same name and the
 *  same source, as Rust has it for updates (`from_market`). An offer's own `installed` is a version
 *  from whichever marketplace. */
function fromElsewhere(ui, market, id) {
  const p = ui.installed.find(x => x.id === id);
  const m = ui.markets.find(x => x.name === market);
  return p && !(m && p.market === m.name && p.source === `${m.source}${m.ref ? `#${m.ref}` : ''}`) ? p : null;
}
const elsewhereBadge = (p, market) => badge(p.market && p.market !== market ? `Installed from ${p.market}` : 'Already installed', 'neutral');

function offerCard(o, market, other) {
  const later = !o.installable && isKnowledgeLater(o);
  const state = other ? elsewhereBadge(other, market) : o.installed ? badge(o.update ? `Update ${o.version}` : `Installed ${o.installed}`, o.update ? 'info' : 'success', o.update ? 'update' : 'check')
    : later ? badge('Coming later', 'neutral', 'clock')
      : !o.installable ? badge('Not available', 'warning', 'alert') : '';
  return `<article class="ws-offer${o.installable ? '' : ' ws-offer-off'}" data-plugin-id="${e(o.id)}" data-market="${e(market)}">
    <button type="button" class="ws-offer-open" data-action="plugin-offer" data-plugin-id="${e(o.id)}" data-market="${e(market)}" aria-label="${e(`${o.name || o.id}: details`)}"></button>
    <header><span class="ws-plugin-icon" aria-hidden="true">${icon('puzzle')}</span><div class="ws-offer-name"><strong>${e(o.name || o.id)}</strong><span class="ws-muted">${e(o.version || '')}</span></div>${o.featured ? badge('Featured', 'info', 'spark') : ''}</header>
    <p class="ws-offer-summary">${e(hostWords(o.summary || ''))}</p>
    ${!o.installable ? `<p class="ws-offer-reason">${e(later ? KNOWLEDGE_LATER : o.reason || 'Connect can’t install it.')}</p>` : ''}
    <footer>${state}${(o.categories || []).slice(0, 3).map(c => `<span class="ws-chip">${e(c)}</span>`).join('')}</footer>
  </article>`;
}

function catalogSection(m, ui) {
  const { busy } = ui;
  const cat = ui.catalogs[m.name];
  if (!m.ready) {
    return `<div class="ws-catalog ws-catalog-unfetched" data-market="${e(m.name)}"><span class="ws-row-icon">${icon('download')}</span><div class="ws-row-main"><strong>${e(m.name)}</strong><span>Not fetched yet. Fetch it to see the plugins it offers.</span></div>${button(busy[`market:${m.name}`] ? 'Fetching…' : 'Fetch', { action: 'market-refresh', variant: 'primary', iconName: 'refresh', disabled: !!busy[`market:${m.name}`], attrs: { 'data-market': m.name } })}</div>`;
  }
  const plugins = cat?.plugins || [];
  const body = cat?.error ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(cat.error)}</span></p>`
    : !cat ? `<div class="ws-catalog-loading">${spinner('Reading the catalog')}<span class="ws-muted">Reading the catalog…</span></div>`
      : plugins.length ? `<div class="ws-offer-grid">${plugins.map(o => offerCard(o, m.name, fromElsewhere(ui, m.name, o.id))).join('')}</div>`
        : `<p class="ws-muted ws-hint">This marketplace offers no plugins.</p>`;
  return `<div class="ws-catalog" data-market="${e(m.name)}"><div class="ws-catalog-head"><strong>${e(m.name)}</strong><span class="ws-muted">${e(plugins.length ? `${plugins.length} plugin${plugins.length === 1 ? '' : 's'}` : '')}</span></div>${body}</div>`;
}

function unreadableCard(ui) {
  return card({
    title: 'Your list of plugins can’t be read', iconName: 'alert', className: 'ws-registry-card',
    body: `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(ui.unreadable.message)}</span></p>
      <p class="ws-modal-text">Reset starts a new list. The file that can’t be read is kept next to it, the plugins installed on ${THIS_COMPUTER} are taken back turned off, and each asks you to agree to its permissions again when you turn it on. Marketplaces you added need adding again.</p>
      <div class="ws-actions">${button(ui.busy.reset ? 'Resetting…' : 'Reset the list', { action: 'plugins-reset', variant: 'danger', iconName: 'refresh', disabled: !!ui.busy.reset })}</div>`,
  });
}

function resetCard(reset) {
  const list = (items, empty) => (items.length ? `<ul class="ws-reset-list">${items.map(x => `<li><code>${e(x)}</code></li>`).join('')}</ul>` : `<p class="ws-muted ws-hint">${e(empty)}</p>`);
  return card({
    title: 'The list of plugins was reset', iconName: 'check-circle', className: 'ws-registry-card',
    actions: button('', { action: 'plugins-reset-done', iconName: 'close', variant: 'ghost', title: 'Dismiss' }),
    body: `<p class="ws-modal-text">The old list is kept as <code>${e(reset.saved)}</code> in the plugins folder.</p>
      <span class="ws-field-label">Taken back, turned off</span>${list(reset.adopted, 'No installed plugin could be taken back.')}
      <span class="ws-field-label">Left as they were</span>${list(reset.leftovers, 'Nothing else was in the plugins folder.')}
      ${reset.leftovers.length ? '<p class="ws-muted ws-hint">Older versions or copies that no longer pass Connect’s checks. Connect leaves them alone; delete them yourself if you don’t need them.</p>' : ''}`,
  });
}

/** Settings → Plugins: what is installed, what the marketplaces offer, and the marketplaces. */
export function pluginsPanel(ui, { status = () => null } = {}) {
  if (ui.unreadable) return unreadableCard(ui);
  if (ui.offer) return offerDetail(ui);
  const loading = ui.status !== 'ready';
  const error = ui.error ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(ui.error)}</span></p>` : '';
  const installed = card({
    title: 'Installed', iconName: 'puzzle',
    body: loading ? `<div class="ws-catalog-loading">${spinner('Loading plugins')}<span class="ws-muted">Loading plugins…</span></div>`
      : ui.installed.length ? `<div class="ws-rows">${ui.installed.map(p => installedRow(p, status(p.id), ui.busy)).join('')}</div>`
        : emptyState({ iconName: 'puzzle', title: 'No plugins yet', text: 'Plugins add pages, Today widgets and routines. Install one from a marketplace below.' }),
  });
  const available = ui.markets.length ? card({
    title: 'Available', iconName: 'download',
    body: ui.markets.map(m => catalogSection(m, ui)).join(''),
  }) : '';
  const markets = card({
    title: 'Marketplaces', iconName: 'link',
    actions: button('Add marketplace', { action: 'market-add', iconName: 'plus' }),
    body: `${ui.markets.length ? `<div class="ws-rows">${marketRows(ui.markets, ui.busy)}</div>` : ''}<p class="ws-muted ws-hint ws-proxy-note">${icon('info')} ${e(PROXY_NOTE)}</p>`,
  });
  return `${ui.reset ? resetCard(ui.reset) : ''}${error}${installed}${available}${markets}`;
}

// ---------------------------------------------------------------- details

function backButton(label = 'All plugins') {
  return `<div class="ws-plugin-back">${button(label, { action: 'plugin-back', variant: 'ghost', iconName: 'chevron-left' })}</div>`;
}

/** A plugin a marketplace offers: its sheet, where it comes from, and Install when it can be. */
export function offerDetail(ui) {
  const { market, id } = ui.offer;
  const d = ui.inspect[`${market}/${id}`];
  const o = d && !d.error ? d : (ui.catalogs[market]?.plugins || []).find(x => x.id === id) || { id };
  const later = !o.installable && isKnowledgeLater(o);
  const busy = ui.busy[`install:${id}`];
  const other = fromElsewhere(ui, market, id);
  const action = other ? elsewhereBadge(other, market) : o.installed
    ? (o.update ? button('Update', { action: 'plugin-update', variant: 'primary', iconName: 'update', attrs: { 'data-plugin-id': id } }) : badge(`Installed ${o.installed}`, 'success', 'check'))
    : o.installable && d && !d.error ? button(busy ? 'Installing…' : 'Install', { action: 'plugin-install', variant: 'primary', iconName: 'download', disabled: !!busy, attrs: { 'data-plugin-id': id, 'data-market': market } }) : '';
  const sheet = !d ? `<div class="ws-catalog-loading">${spinner('Reading its permission sheet')}<span class="ws-muted">Reading its permission sheet…</span></div>`
    : d.error ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(d.error)}</span></p>`
      : sheetList(d.sheet);
  return `${backButton()}
    <section class="ws-card ws-plugin-detail" data-plugin-id="${e(id)}" data-market="${e(market)}">
      <header class="ws-plugin-head"><span class="ws-plugin-icon ws-plugin-icon-lg" aria-hidden="true">${icon('puzzle')}</span>
        <div class="ws-plugin-title"><h3>${e(o.name || id)} <span class="ws-muted">${e(o.version || '')}</span></h3><p class="ws-muted">From ${e(market)}${d?.source ? ` · ${e(d.source)}` : ''}${d?.commit ? ` · ${e(shortCommit(d.commit))}` : ''}</p></div>
        <div class="ws-actions">${action}</div></header>
      <div class="ws-card-body">
        ${origin(o.own)}
        ${o.summary ? `<p class="ws-plugin-summary">${e(hostWords(o.summary))}</p>` : ''}
        ${other && o.installable ? `<p class="ws-inline-note">${icon('info')}<span>A plugin with this id is installed, ${other.market ? `from ${e(other.market)} · ${e(other.source)}` : 'and Connect doesn’t know where it came from'}. Remove it first to install this one.</span></p>` : ''}
        ${!o.installable && o.reason !== undefined ? `<p class="ws-inline-note ${later ? 'ws-info-note' : 'ws-warning'}">${icon(later ? 'clock' : 'alert')}<span>${e(later ? KNOWLEDGE_LATER : o.reason || 'Connect can’t install it.')}</span></p>` : ''}
        <h4 class="ws-sheet-title">What it asks for</h4>
        ${sheet}
      </div>
    </section>`;
}

// ---------------------------------------------------------------- its settings

/** An address list only the user gives it (`uses.network.hosts_from`). */
function addressForm(p, a) {
  return `<form class="ws-inline-form ws-address-form" data-form="plugin-addresses" data-plugin-id="${e(p.id)}" data-key="${e(a.key)}">
      <label class="ws-field"><span class="ws-field-label">${e(hostWords(a.label))}</span><input class="ws-input" name="value" value="${e(a.value)}" autocomplete="off" spellcheck="false" placeholder="10.0.0.5, nas.local" aria-label="${e(a.label)}"><small class="ws-field-hint">${e(a.help ? hostWords(a.help) : 'Addresses on your own network it may reach, separated by commas. Only you set these.')}</small></label>
      ${button('Save', { type: 'submit' })}
    </form>`;
}

/** A text setting (one line) or an on/off one, as the plugin reads it. */
function settingField(p, s) {
  const attrs = { 'data-plugin-id': p.id, 'data-key': s.key };
  if (s.kind === 'bool') {
    const on = s.value === true;
    return settingRow({ title: hostWords(s.label), text: s.help ? hostWords(s.help) : '', control: toggle({ action: 'plugin-setting-toggle', checked: on, label: on ? 'On' : 'Off', attrs: { ...attrs, 'aria-label': s.label } }) });
  }
  return `<form class="ws-inline-form ws-address-form" data-form="plugin-setting" data-plugin-id="${e(p.id)}" data-key="${e(s.key)}">
      <label class="ws-field"><span class="ws-field-label">${e(hostWords(s.label))}</span><input class="ws-input" name="value" value="${e(s.value ?? '')}" autocomplete="off" spellcheck="false" aria-label="${e(s.label)}">${s.help ? `<small class="ws-field-hint">${e(hostWords(s.help))}</small>` : ''}</label>
      ${button('Save', { type: 'submit' })}
    </form>`;
}

/** The fields for the settings a section names (`[{key, draw}]`, Echo 0.10.7): an address list
 *  even when the plugin takes it in its own flow (only Connect takes addresses), a text or
 *  on/off setting unless it does; a key Connect can't show (a secret, a folder) says so. */
export function settingFields(p, claims) {
  return claims.map(({ key, draw }) => {
    const address = (p?.addresses || []).find(a => a.key === key);
    if (address) {
      return `${addressForm(p, address)}${draw ? '' : `<p class="ws-muted ws-hint">“${e(key)}” is an address: only Connect takes it, so its field is drawn here.</p>`}`;
    }
    if (!draw) return '';
    const setting = (p?.settings || []).find(s => s.key === key);
    return setting ? settingField(p, setting) : `<p class="ws-muted ws-hint">“${e(key)}” isn’t one of its settings Connect shows.</p>`;
  }).join('');
}

/** Its own card, which stands on this page, while the plugin is on and its page has loaded. */
const cardOf = (p, status) => (p.enabled && status?.card ? { settings: status.cardSettings || [] } : null);

/** What shows each setting, while it is on and its page has loaded: its card (null) or else the
 *  first of its sections that names it. */
function claimedBy(p, status) {
  const by = new Map((cardOf(p, status)?.settings || []).map(c => [c.key, null]));
  if (!p.enabled) return by;
  for (const s of status?.sections || []) {
    for (const c of s.settings || []) if (!by.has(c.key)) by.set(c.key, s);
  }
  return by;
}

/** Its text and on/off settings on its page in Settings → Plugins, those its card names first, and
 *  a row for each section that shows some of its settings instead: their labels, where they are
 *  set, and Open. While its page is starting nobody knows yet which ones its card takes, and a field
 *  somebody is in isn't drawn again: so there are none until then. */
function settingsCard(p, status) {
  const by = claimedBy(p, status);
  const rest = (p.settings || []).filter(s => !by.has(s.key)).map(s => ({ key: s.key, draw: true }));
  const starting = p.enabled && status?.loaded && !status.ready && !status.error;
  const fields = starting && rest.length ? '<p class="ws-muted ws-hint" role="status">Its page is starting…</p>'
    : settingFields(p, [...(cardOf(p, status)?.settings || []), ...rest]);
  const known = [...(p.addresses || []), ...(p.settings || [])];
  const rows = [...new Set(by.values())].filter(Boolean).map(section => {
    const labels = known.filter(x => by.get(x.key) === section).map(x => hostWords(x.label));
    return labels.length ? settingRow({
      iconName: 'settings', title: labels.join(' · '), text: `Set in ${section.label}`,
      control: button('Open', { action: 'plugin-section', iconName: 'chevron-right', attrs: { 'data-plugin-id': p.id, 'data-section': section.id } }),
    }) : '';
  }).join('');
  return fields || rows ? card({ title: 'Its settings', iconName: 'settings', body: `${fields}${rows}` }) : '';
}

const REPLY_TEXT_KEY = 'replyContext.text';

/** An installed plugin: turning it on or off, its update, sign-ins, the addresses only the user
 *  gives it, its other settings (or which of its sections sets them), its own Settings card
 *  (drawn in its frame), its sections and palette actions, and Remove. `status` is what its
 *  frame reported (`host.status`). */
export function installedDetail(ui, id, status) {
  const p = ui.installed.find(x => x.id === id);
  if (!p) {
    return `${backButton()}${emptyState({ iconName: 'puzzle', title: 'This plugin isn’t installed', text: 'It may have been removed. Find it again in a marketplace.' })}`;
  }
  const busy = ui.busy;
  const head = `<header class="ws-plugin-head"><span class="ws-plugin-icon ws-plugin-icon-lg" aria-hidden="true">${icon('puzzle')}</span>
      <div class="ws-plugin-title"><h3>${e(p.name)} <span class="ws-muted">${e(p.version)}</span> ${stateBadges(p, status)}</h3><p class="ws-muted">${p.market ? `From ${e(p.market)}` : 'Taken back after the list was reset'}${p.source ? ` · ${e(p.source)}` : ''}${p.commit ? ` · ${e(shortCommit(p.commit))}` : ''}</p></div>
      <div class="ws-actions">${p.update ? button(busy[`update:${p.id}`] ? 'Updating…' : `Update to ${p.update}`, { action: 'plugin-update', variant: 'primary', iconName: 'update', disabled: !!busy[`update:${p.id}`], attrs: { 'data-plugin-id': p.id } }) : ''}${toggle({ action: 'plugin-enable', checked: p.enabled, label: p.enabled ? 'On' : 'Off', attrs: { 'data-plugin-id': p.id, 'aria-label': `${p.name} on`, disabled: !!p.problem || !!busy[`enable:${p.id}`] } })}</div></header>`;
  const notes = [
    p.problem ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(p.problem)}</span></p>` : '',
    !p.market ? `<p class="ws-inline-note ws-warning">${icon('info')}<span>Taken back after its list was reset. Turning it on asks you to agree to its permissions again.</span></p>` : '',
    p.enabled && p.loadError ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>Its host half didn’t load, so it isn’t running: ${e(p.loadError)}</span></p>` : '',
    p.enabled && status?.error === NO_PAGES ? `<p class="ws-inline-note">${icon('info')}<span>${e(NO_PAGES)} What it does without one works here.</span></p>`
      : p.enabled && status?.error ? `<p class="ws-inline-note ws-warning">${icon('alert')}<span>Its page failed: ${e(status.error)}</span></p>` : '',
  ].join('');
  const signins = (p.signin || []).map(s => {
    const github = String(s.host).toLowerCase() === 'github.com';
    const control = !github ? '<span class="ws-muted ws-hint">Connect signs in to GitHub only</span>'
      : s.signedIn ? button('Sign out', { action: 'plugin-signout', iconName: 'logout', disabled: !!busy[`signin:${p.id}`], attrs: { 'data-plugin-id': p.id, 'data-host': s.host } })
        : button(busy[`signin:${p.id}`] ? 'Signing in…' : 'Sign in with GitHub', { action: 'plugin-signin', variant: 'primary', iconName: 'user', disabled: !!busy[`signin:${p.id}`] || !p.enabled, attrs: { 'data-plugin-id': p.id, 'data-host': s.host } });
    return settingRow({
      iconName: 'user', title: `Sign-in to ${s.host}`,
      text: s.signedIn ? (s.from === 'gh' ? `Signed in with the GitHub CLI’s sign-in on ${THIS_COMPUTER}.` : 'Signed in with a sign-in the plugin keeps.') : `Uses the GitHub CLI’s sign-in on ${THIS_COMPUTER} (gh auth login). ${p.name} can send it to the places it talks to.`,
      control,
    });
  }).join('');
  const by = claimedBy(p, status);
  const addresses = (p.addresses || []).filter(a => !by.has(a.key)).map(a => addressForm(p, a)).join('');
  const sections = (status?.sections || []).map(s => button(s.label, { action: 'plugin-section', iconName: 'settings', attrs: { 'data-plugin-id': p.id, 'data-section': s.id } })).join('');
  const actions = (status?.palette || []).map((a, i) => button(a.label, { action: 'plugin-palette', variant: 'ghost', iconName: 'play', attrs: { 'data-plugin-id': p.id, 'data-index': String(i) } })).join('');
  const own = cardOf(p, status) ? `<div class="ws-plugin-card-slot" data-plugin-slot="${e(p.id)}"></div>` : '';
  const replyText = (p.agreed || []).includes(REPLY_TEXT_KEY) ? settingRow({
    iconName: 'shield', title: 'Reads the message you’re replying to',
    text: 'Without it, drafts get who you’re replying to and the subject only.',
    control: toggle({ action: 'plugin-reply-text', checked: !(p.withdrawn || []).includes(REPLY_TEXT_KEY), attrs: { 'data-plugin-id': p.id, 'aria-label': `${p.name} reads the message you’re replying to`, disabled: !!busy[`grant:${p.id}`] } }),
  }) : '';
  const access = card({
    title: 'Access', iconName: 'shield',
    body: `${signins}${addresses}${replyText}${p.agreed?.length ? `<p class="ws-muted ws-hint">You agreed to: ${p.agreed.map(k => `<code>${e(k)}</code>`).join(' ')}</p>` : '<p class="ws-muted ws-hint">It has no permissions agreed yet.</p>'}`,
  });
  return `${backButton()}
    <section class="ws-card ws-plugin-detail" data-plugin-id="${e(p.id)}">${head}<div class="ws-card-body">
      ${origin(p.own)}
      ${p.summary ? `<p class="ws-plugin-summary">${e(hostWords(p.summary))}</p>` : ''}${notes}
      ${own}
      ${sections || actions ? `<div class="ws-plugin-links">${sections}${actions}</div>` : ''}
    </div></section>
    ${settingsCard(p, status)}
    ${access}
    <div class="ws-plugin-danger">${button('Remove…', { action: 'plugin-remove', variant: 'danger', iconName: 'trash', attrs: { 'data-plugin-id': p.id } })}</div>`;
}

/** A plugin's own Settings section: its frame fills the panel. */
export function sectionPage(id) {
  return `<div class="ws-plugin-slot-fill" data-plugin-slot="${e(id)}"></div>`;
}

/** The Settings page for a plugin path: {label, description, content}. */
export function pluginsPage(ui, path, { status = () => null, sections = [] } = {}) {
  if (path?.id && path.section) {
    const s = sections.find(x => x.plugin === path.id && x.id === path.section);
    const p = ui.installed.find(x => x.id === path.id);
    if (!s) {
      return { label: 'Plugins', description: '', content: `${backButton()}${emptyState({ iconName: 'puzzle', title: 'This section isn’t available', text: 'Its plugin is off, or still starting.' })}` };
    }
    const description = `From ${p?.name || s.pluginName}, drawn by the plugin`;
    if (!s.settings?.length) return { label: s.label, description, content: sectionPage(path.id), fill: true };
    // Settings it shows as Connect's fields: its frame takes the height it draws (`host.place`),
    // and the fields go below it or above.
    const fields = settingFields(p, s.settings);
    const own = fields ? card({ title: 'Its settings', iconName: 'settings', body: fields }) : '';
    const slot = `<div class="ws-plugin-card-slot" data-plugin-slot="${e(path.id)}"></div>`;
    return { label: s.label, description, content: s.at === 'bottom' ? `${slot}${own}` : `${own}${slot}` };
  }
  if (path?.id) return { label: 'Plugins', description: '', content: installedDetail(ui, path.id, status(path.id)) };
  return { label: 'Plugins', description: 'Echo-compatible plugins: pages, Today widgets and routines from marketplaces you add.', content: pluginsPanel(ui, { status }) };
}

// ---------------------------------------------------------------- controller

/**
 * The tab's state and actions. `request(op, data)` is `plugins_request`; `render()` draws again;
 * `openModal`/`confirmModal`/`toast` are the app's; `installedChanged(list)` tells the app (the
 * frames, the sidebar, Today); `navigate(path)` opens a plugin path (`{id, section}` or null);
 * `settingSaved(id, key)` tells the plugin's frame which setting the user saved.
 */
export function createPluginsController({ request, render, openModal, toast, installedChanged = () => {}, navigate = () => {}, settingSaved = () => {}, setUpFeature = () => {}, featureRemoved = () => {}, speechModelsSize = () => '' }) {
  const ui = {
    status: 'idle', error: '', unreadable: null, reset: null,
    installed: [], markets: [], catalogs: {}, offer: null, inspect: {}, busy: {},
  };

  const sentence = err => err?.message || String(err);
  function failed(err) {
    if (err?.code === 'registry_unreadable') {
      ui.unreadable = { message: sentence(err) };
      return true;
    }
    return false;
  }

  async function withBusy(key, run) {
    ui.busy[key] = true;
    render();
    try {
      return await run();
    } finally {
      delete ui.busy[key];
      render();
    }
  }

  async function loadInstalled() {
    ui.installed = await request('installed');
    installedChanged(ui.installed);
  }

  async function loadCatalog(name) {
    try {
      ui.catalogs[name] = await request('catalog', { market: name });
    } catch (err) {
      if (failed(err)) return;
      ui.catalogs[name] = { plugins: [], error: sentence(err) };
    }
  }

  /** Reads everything the tab shows. */
  async function load() {
    if (ui.status !== 'ready') ui.status = 'loading';
    ui.error = '';
    try {
      const [installed, markets] = await Promise.all([request('installed'), request('markets')]);
      ui.unreadable = null;
      ui.installed = installed;
      ui.markets = markets;
      installedChanged(installed);
      ui.status = 'ready';
      render();
      await Promise.all(markets.filter(m => m.ready).map(m => loadCatalog(m.name)));
    } catch (err) {
      if (!failed(err)) ui.error = sentence(err);
      ui.status = 'ready';
    }
    render();
  }

  async function inspect(market, id) {
    const key = `${market}/${id}`;
    delete ui.inspect[key];
    render();
    try {
      ui.inspect[key] = await request('inspect', { market, id });
    } catch (err) {
      if (!failed(err)) ui.inspect[key] = { error: sentence(err) };
    }
    render();
  }

  /** Asks for agreement to `lines` (all of them ticked) and runs `agree(keys)`. */
  function consent({ title, subtitle, lines, fresh = [], submit, intro, own, agree }) {
    const footerExtra = lines.length > 1
      ? `<label class="ws-check ws-consent-all"><input type="checkbox" data-consent-all aria-label="Agree to all ${lines.length} permissions"><span class="ws-check-box" aria-hidden="true">${icon('check')}</span><span class="ws-check-text"><span data-consent-count>Agree to all (0 of ${lines.length})</span></span></label>`
      : '';
    const dialog = openModal({
      title, subtitle, size: 'md', submit, guard: true, initialFocus: 'cancel', footerExtra,
      body: consentBody(lines, { fresh, intro, own }),
      onSubmit: async f => {
        const keys = agreement(lines, f.getAll('agree'));
        if (!keys) throw new Error('Tick every line to agree to it.');
        await agree(keys);
      },
    });
    const go = dialog.querySelector('.ws-modal-footer [type=submit]');
    const allBox = dialog.querySelector('[data-consent-all]');
    const countEl = dialog.querySelector('[data-consent-count]');
    const sync = ev => {
      const boxes = [...dialog.querySelectorAll('[name=agree]')];
      if (ev?.target === allBox && allBox) {
        for (const b of boxes) b.checked = !!allBox.checked;
      }
      const ticked = boxes.filter(b => b.checked).map(b => b.value);
      const ok = !!agreement(lines, ticked);
      if (go) go.disabled = !ok;
      if (allBox) {
        allBox.checked = ok;
        allBox.indeterminate = ticked.length > 0 && !ok;
      }
      if (countEl) {
        countEl.textContent = ok ? `All ${lines.length} agreed` : `Agree to all (${ticked.length} of ${lines.length})`;
      }
    };
    dialog.addEventListener('change', sync);
    sync();
    return dialog;
  }

  async function afterChange(message) {
    await loadInstalled();
    await Promise.all(ui.markets.filter(m => m.ready).map(m => loadCatalog(m.name)));
    if (ui.offer) await inspect(ui.offer.market, ui.offer.id);
    if (message) toast(message, 'success');
    render();
  }

  async function install(market, id) {
    const d = ui.inspect[`${market}/${id}`];
    if (!d || d.error) return;
    consent({
      title: `Install ${d.name || id}?`, subtitle: `${d.version || ''} from ${market}`, lines: d.sheet, submit: 'Install', own: d.own,
      agree: keys => withBusy(`install:${id}`, async () => {
        await request('install', { market, id, agreed: keys, sheetHash: d.sheetHash });
        await afterChange(`${d.name || id} is installed and on.`);
      }),
    });
  }

  /** `p`: the plugin as it is installed. What it is updated to comes from the same place. */
  function needsConsent(answer, retry, verb, p) {
    const fresh = (answer.lines || []).map(l => l.key);
    consent({
      title: `${verb} ${answer.name}?`, subtitle: `${answer.version} asks for something new`, lines: answer.sheet, fresh,
      submit: verb, own: p?.own, intro: 'Its permission sheet changed since you agreed to it. The new or changed lines are marked. Tick each line to agree to it.',
      agree: keys => retry(keys, answer.sheetHash),
    });
  }

  async function update(id) {
    const p = ui.installed.find(x => x.id === id);
    const name = p?.name || id;
    const run = (agreed, sheetHash) => withBusy(`update:${id}`, async () => {
      const answer = await request('update', agreed ? { id, agreed, sheetHash } : { id });
      if (answer?.status === 'needs_consent') return needsConsent(answer, run, 'Update', p);
      await afterChange(`${name} is updated to ${answer.plugin?.version || 'its new version'}.`);
    });
    return run();
  }

  async function setEnabled(id, enabled, el) {
    const p = ui.installed.find(x => x.id === id);
    const name = p?.name || id;
    const run = (agreed, sheetHash) => withBusy(`enable:${id}`, async () => {
      const answer = await request('set_enabled', agreed ? { id, enabled, agreed, sheetHash } : { id, enabled });
      if (answer?.status === 'needs_consent') return needsConsent(answer, run, 'Turn on', p);
      await afterChange(enabled ? `${name} is on.` : `${name} is off.`);
    });
    try {
      await run();
    } catch (err) {
      if (el) el.checked = !enabled;
      throw err;
    }
  }

  async function setReplyText(id, on, el) {
    const p = ui.installed.find(x => x.id === id);
    const name = p?.name || id;
    const run = (agreed, sheetHash) => withBusy(`grant:${id}`, async () => {
      const data = { id, key: REPLY_TEXT_KEY, on };
      const answer = await request('set_grant', agreed ? { ...data, agreed, sheetHash } : data);
      // Only the one withdrawn line is asked again, not the whole sheet; the sheet itself didn't change.
      if (answer?.status === 'needs_consent') {
        return consent({
          title: `Let ${answer.name} read the message you’re replying to?`, lines: answer.lines, fresh: [],
          submit: 'Turn on', own: p?.own, intro: 'You switched this off. Tick the line to let it read the message again.',
          agree: keys => run(keys, answer.sheetHash),
        });
      }
      await afterChange(on ? `${name} reads the message you’re replying to.` : `${name} no longer reads the message you’re replying to.`);
    });
    try {
      await run();
    } catch (err) {
      if (el) el.checked = !on;
      throw err;
    }
  }

  function remove(id) {
    const p = ui.installed.find(x => x.id === id);
    if (!p) return;
    const recording = (p.turnsOn || []).some(f => f.id === 'recording');
    openModal({
      title: `Remove ${p.name}?`, size: 'sm', submit: 'Remove', variant: 'danger', guard: true, initialFocus: 'cancel',
      body: removeBody(p.name, { speechModels: recording && (speechModelsSize() || true) }),
      onSubmit: async f => {
        const deleteData = f.has('deleteData');
        await request('remove', { id, deleteData });
        // It turned meeting recording on: the speech models go too when ticked.
        if (recording) await featureRemoved('recording', { removeModels: f.has('removeModels') });
        navigate(null);
        await afterChange(deleteData ? `${p.name} and its data are removed.` : `${p.name} is removed. Its data is kept.`);
      },
    });
  }

  async function finishAddMarket(source, useGitSignin = false) {
    const data = useGitSignin ? { source, useGitSignin: true } : { source };
    const market = await withBusy('market-add', () => request('market_add', data));
    ui.markets = await request('markets');
    await loadCatalog(market.name);
    toast(`${market.name} is added.`, 'success');
    render();
  }

  function addMarket() {
    openModal({
      title: 'Add a marketplace', size: 'md', submit: 'Add',
      body: marketBody(),
      onSubmit: async (f, dialog) => {
        const source = String(f.get('source') || '').trim();
        if (!source) throw new Error('Type an address or choose a folder.');
        try {
          await finishAddMarket(source, false);
        } catch (err) {
          if (err?.code !== 'signin_needed') throw err;
          dialog?.close?.();
          openModal({
            title: 'Use your git sign-in?', size: 'sm', submit: 'Use my git sign-in',
            guard: true, initialFocus: 'cancel',
            body: `<p class="ws-modal-text">${e(sentence(err))}</p>`,
            onSubmit: () => finishAddMarket(source, true),
          });
          return false;
        }
      },
    });
  }

  async function pickFolder(el) {
    const answer = await request('pick_folder');
    const input = el.closest('.ws-modal')?.querySelector('#market-source');
    if (answer?.path && input) {
      input.value = answer.path;
      input.focus();
    }
  }

  async function runRefreshMarket(name, useGitSignin = false) {
    const data = useGitSignin ? { market: name, useGitSignin: true } : { market: name };
    await withBusy(`market:${name}`, async () => {
      await request('market_refresh', data);
      ui.markets = await request('markets');
      await loadCatalog(name);
      await loadInstalled();
    });
  }

  async function refreshMarket(name) {
    try {
      await runRefreshMarket(name, false);
    } catch (err) {
      if (err?.code !== 'signin_needed') throw err;
      openModal({
        title: 'Use your git sign-in?', size: 'sm', submit: 'Use my git sign-in',
        guard: true, initialFocus: 'cancel',
        body: `<p class="ws-modal-text">${e(sentence(err))}</p>`,
        onSubmit: () => runRefreshMarket(name, true),
      });
    }
  }

  function removeMarket(name) {
    openModal({
      title: `Remove the ${name} marketplace?`, size: 'sm', submit: 'Remove', variant: 'danger', guard: true, initialFocus: 'cancel',
      body: `<p class="ws-modal-text">Its catalog goes from Connect. Plugins you installed from it stay installed, but can’t be updated until you add it again.</p>`,
      onSubmit: async () => {
        ui.markets = await request('market_remove', { market: name });
        delete ui.catalogs[name];
        render();
      },
    });
  }

  async function resetRegistry() {
    await withBusy('reset', async () => {
      const reset = await request('registry_reset');
      ui.unreadable = null;
      ui.reset = { saved: reset.saved, adopted: reset.adopted || [], leftovers: reset.leftovers || [] };
      await load();
    });
  }

  async function signIn(id, host, on) {
    await withBusy(`signin:${id}`, async () => {
      await request(on ? 'signin' : 'signout', { id, host });
      await loadInstalled();
      toast(on ? `Signed in to ${host}.` : `Signed out of ${host}.`, 'success');
    });
  }

  /** Runs one of the tab's actions; false when it isn't one. */
  async function handle(action, el) {
    const id = el.dataset.pluginId;
    try {
      switch (action) {
        case 'plugin-offer':
          ui.offer = { market: el.dataset.market, id };
          await inspect(el.dataset.market, id);
          return true;
        case 'plugin-back':
          ui.offer = null;
          navigate(null);
          render();
          return true;
        case 'plugin-open': ui.offer = null; navigate({ id }); return true;
        case 'plugin-section': navigate({ id, section: el.dataset.section }); return true;
        case 'plugin-install': await install(el.dataset.market, id); return true;
        case 'plugin-update': await update(id); return true;
        case 'plugin-enable': await setEnabled(id, el.checked, el); return true;
        case 'plugin-reply-text': await setReplyText(id, el.checked, el); return true;
        case 'plugin-remove': remove(id); return true;
        case 'plugin-signin': await signIn(id, el.dataset.host, true); return true;
        case 'plugin-signout': await signIn(id, el.dataset.host, false); return true;
        case 'plugin-feature-setup': setUpFeature(el.dataset.feature); return true;
        case 'plugin-setting-toggle':
          try {
            await saveSetting('set_setting', id, el.dataset.key, el.checked, 'Setting saved.');
          } catch (err) {
            el.checked = !el.checked;
            throw err;
          }
          return true;
        case 'market-add': addMarket(); return true;
        case 'market-pick': await pickFolder(el); return true;
        case 'market-refresh': await refreshMarket(el.dataset.market); return true;
        case 'market-remove': removeMarket(el.dataset.market); return true;
        case 'plugins-reset': await resetRegistry(); return true;
        case 'plugins-reset-done': ui.reset = null; render(); return true;
        default: return false;
      }
    } catch (err) {
      if (failed(err)) {
        render();
        return true;
      }
      throw err;
    }
  }

  /** Saves one of its settings, then tells its frame which (a section showing it hears it). */
  async function saveSetting(op, id, key, value, message) {
    await request(op, { id, key, value });
    await loadInstalled();
    settingSaved(id, key);
    toast(message, 'success');
    render();
  }

  /** A setting's form on a plugin's page or in its section: an address list, or a text. */
  async function submit(form, f = new FormData(form)) {
    const { pluginId: id, key } = form.dataset;
    const value = String(f.get('value') || '');
    if (form.dataset.form === 'plugin-setting') return saveSetting('set_setting', id, key, value, value.trim() ? 'Setting saved.' : 'Setting cleared.');
    return saveSetting('set_addresses', id, key, value, value.trim() ? 'Addresses saved.' : 'Addresses cleared.');
  }

  return { ui, load, loadInstalled, handle, submit };
}
