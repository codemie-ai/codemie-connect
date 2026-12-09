// Plugin dashboards (`#/boards/<plugin>/<dashboard>`, `plugin-api.md` § Dashboards):
// multi-widget boards with one-click project scopes (`All`, auto-discovered watched project pills,
// and custom named scopes configured through each plugin's sandboxed `thread.profile` slot).
// Pure view exports (`pluginBoards`, `renderPluginBoard`) are side-effect-free for `node:test`.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { badge, button, card, emptyState } from './ui.js';
import { relativeAge } from './format.js';
import { cut, renderParamControls, renderWidgetBody } from './plugin-widgets.js';
import { widgetTime } from './today-plugins.js';

const CROSS_PLUGIN_RE = /^plugin:([a-z][a-z0-9-]{1,40}):([a-z0-9][a-z0-9_.-]{0,63})$/;

export function isEnabledPlugin(p) {
  return !!(p && p.enabled && !p.problem && !p.loadError);
}

/** Disambiguates preset tab/nav labels when a plugin declares both `client` and `thread` presets
 *  under the same `name` (e.g. "Staffing" -> "Staffing (Overview)" / "Staffing (Project)"). */
export function dashboardLabel(plugin, d) {
  const list = Array.isArray(plugin?.dashboards) ? plugin.dashboards : [];
  const base = cut(d?.name || d?.id || 'Board', 40);
  const sameCount = list.filter(x => String(x?.name || '').toLowerCase() === String(d?.name || '').toLowerCase()).length;
  if (sameCount > 1) {
    const suffix = d.kind === 'client' ? 'Overview' : 'Project';
    return cut(`${base} (${suffix})`, 48);
  }
  return base;
}

/** Sidebar entries for all enabled plugins' dashboards (`[{kind: 'board', plugin, pluginName, id, label, badge}]`). */
export function pluginBoards(installed = []) {
  const out = [];
  for (const p of installed || []) {
    if (!isEnabledPlugin(p) || !Array.isArray(p.dashboards) || !p.dashboards.length) continue;
    for (const d of p.dashboards) {
      if (!d || typeof d.id !== 'string') continue;
      out.push({
        kind: 'board',
        plugin: p.id,
        pluginName: p.name || p.id,
        id: d.id,
        label: dashboardLabel(p, d),
        badge: '',
      });
    }
  }
  return out;
}

/** Resolves each item in `dashboard.items` against `installed` plugins; omits items whose target
 *  plugin is off or missing. */
export function resolveBoardItems(installed, ownerPlugin, dashboard, { activeScope = '', paramOverrides = {} } = {}) {
  if (!ownerPlugin || !dashboard || !Array.isArray(dashboard.items)) return [];
  const byId = new Map((installed || []).filter(isEnabledPlugin).map(p => [p.id, p]));
  const out = [];

  dashboard.items.forEach((item, index) => {
    if (!item || typeof item.widget !== 'string') return;
    let targetPluginId = ownerPlugin.id;
    let targetWidgetId = item.widget;
    const cross = CROSS_PLUGIN_RE.exec(item.widget);
    if (cross) {
      targetPluginId = cross[1];
      targetWidgetId = cross[2];
    }
    const targetPlugin = byId.get(targetPluginId);
    if (!targetPlugin) return;
    const def = (targetPlugin.widgets || []).find(w => w.id === targetWidgetId);
    if (!def) return;

    const allowedSizes = Array.isArray(def.sizes) && def.sizes.length
      ? def.sizes
      : (def.kind === 'table' ? ['M', 'L'] : ['S', 'M', 'L']);
    const validItemSize = ['S', 'M', 'L'].includes(item.size)
      && !(def.kind === 'table' && item.size === 'S')
      && allowedSizes.includes(item.size);
    const size = validItemSize ? item.size : (allowedSizes[0] || (def.kind === 'table' ? 'L' : 'M'));
    const height = item.height === 2 && (def.heights || []).includes(2) ? 2 : 1;
    const widgetKey = `board:${ownerPlugin.id}:${dashboard.id}:${index}`;
    const paramDefs = Array.isArray(def.params) ? def.params : [];

    // Start from preset item params, overlay user UI overrides, and inject `thread` when scoped.
    const effectiveParams = {};
    const applyValidatedParams = src => {
      if (!src || typeof src !== 'object') return;
      for (const [k, v] of Object.entries(src)) {
        const pd = paramDefs.find(p => p.key === k);
        if (!pd || pd.type === 'thread' || pd.type === 'client') continue;
        if (pd.type === 'choice' && Array.isArray(pd.options) && pd.options.includes(v)) effectiveParams[k] = v;
        else if (pd.type === 'bool' && typeof v === 'boolean') effectiveParams[k] = v;
      }
    };
    for (const pd of paramDefs) {
      if (pd.type === 'thread' || pd.type === 'client') continue;
      if (pd.default !== undefined && pd.default !== null) effectiveParams[pd.key] = pd.default;
    }
    applyValidatedParams(item.params);
    applyValidatedParams(paramOverrides[widgetKey]);
    const askParams = { ...effectiveParams };
    const threadParam = paramDefs.find(p => p.type === 'thread');
    if (activeScope && threadParam) {
      askParams[threadParam.key] = activeScope;
    }

    out.push({
      key: String(index),
      widgetKey,
      pluginId: targetPlugin.id,
      pluginName: targetPlugin.name || targetPlugin.id,
      widgetId: def.id,
      def,
      size,
      height,
      rowBreak: item.row === true,
      acceptsScope: !!threadParam,
      effectiveParams,
      askParams,
    });
  });

  return out;
}

function widgetActions(plugin, list) {
  return (Array.isArray(list) ? list : [])
    .slice(0, 3)
    .filter(a => a && typeof a.command === 'string' && a.command)
    .map((a, i) => button(cut(a.label || a.command, 40), {
      action: 'plugin-command',
      variant: i === 0 ? 'secondary' : 'ghost',
      size: 'sm',
      attrs: { 'data-plugin-id': plugin, 'data-command': a.command, 'data-args': JSON.stringify(a.args ?? null) },
    }))
    .join('');
}

/** True when `ownerOrId` registers its own `thread.profile` slot outside `<ns>.watch` auto-scopes,
 *  meaning read-only `watch-*` project pills cannot hold its filters and should stay hidden. */
export function boardUsesOwnThreadProfile(ownerOrId, autoScopes = [], threadProfiles = [], installed = []) {
  const pluginId = typeof ownerOrId === 'object' && ownerOrId ? ownerOrId.id : ownerOrId;
  const namespace = typeof ownerOrId === 'object' && ownerOrId
    ? (ownerOrId.namespace || ownerOrId.id)
    : ownerOrId;
  if (!pluginId) return false;
  const ownsProfile = (threadProfiles || []).some(tp => tp && tp.plugin === pluginId);
  if (!ownsProfile) return false;
  const hasNsWatch = (autoScopes || []).some(s => s && (s.namespace === namespace || s.namespace === pluginId));
  if (!hasNsWatch) return true;
  if (pluginId === namespace) return false;
  return (installed || []).some(p =>
    isEnabledPlugin(p)
    && p.id !== pluginId
    && (p.namespace || p.id) === namespace
    && (p.id === namespace || (threadProfiles || []).some(tp => tp && tp.plugin === p.id)),
  );
}

/** Filters `allAutoScopes` down to watched projects whose marketplace namespace is resolvable by
 *  `owner` or a scope-aware widget on `dashboard` (and empty when `owner` uses its own private
 *  `thread.profile` slot). */
export function eligibleAutoScopes(installed, owner, dashboard, allAutoScopes = [], threadProfiles = []) {
  if (!owner || !dashboard) return [];
  if (boardUsesOwnThreadProfile(owner, allAutoScopes, threadProfiles, installed)) return [];
  const byId = new Map((installed || []).filter(isEnabledPlugin).map(p => [p.id, p]));
  const allowedNs = new Set([owner.namespace || owner.id]);
  for (const item of Array.isArray(dashboard.items) ? dashboard.items : []) {
    if (!item || typeof item.widget !== 'string') continue;
    const cross = CROSS_PLUGIN_RE.exec(item.widget);
    const targetPlugin = byId.get(cross ? cross[1] : owner.id);
    if (!targetPlugin) continue;
    const targetWidgetId = cross ? cross[2] : item.widget;
    const def = (targetPlugin.widgets || []).find(w => w.id === targetWidgetId);
    if (def && (def.params || []).some(p => p.type === 'thread')) {
      allowedNs.add(targetPlugin.namespace || targetPlugin.id);
    }
  }
  return (Array.isArray(allAutoScopes) ? allAutoScopes : [])
    .filter(s => s && allowedNs.has(s.namespace));
}

/** Pure HTML renderer for `#/boards/<plugin>/<dashboard>`. */
export function renderPluginBoard({
  installed = [],
  pluginsKnown = true,
  pluginId = '',
  dashboardId = '',
  scopes = { auto: [], custom: [] },
  activeScope = '',
  answers = new Map(),
  loading = false,
  refreshing = false,
  error = '',
  paramOverrides = {},
  widgetUi = {},
  scopePanelOpen = false,
  profilePluginId = '',
  threadProfiles = [],
  drawn = {},
  zone,
  now = Date.now(),
} = {}) {
  if (!pluginsKnown) {
    return '<div class="ws-loading" role="status"><span class="ws-spinner"></span>Opening dashboard…</div>';
  }
  const owner = (installed || []).find(p => p.id === pluginId && isEnabledPlugin(p));
  if (!owner || !Array.isArray(owner.dashboards) || !owner.dashboards.length) {
    return `<div class="ws-plugin-missing">${emptyState({
      iconName: 'puzzle',
      title: 'This dashboard isn’t available',
      text: 'Its plugin is turned off or doesn’t declare dashboards.',
      actions: button('Settings → Plugins', { action: 'settings-tab', variant: 'primary', attrs: { 'data-tab': 'plugins' } }),
    })}</div>`;
  }
  const dashboard = owner.dashboards.find(d => d.id === dashboardId) || owner.dashboards[0];

  // Deduplicate threadProfiles by plugin id, preferring the board's own plugin if it offers one.
  const uniqueProfiles = [];
  for (const tp of threadProfiles || []) {
    if (tp && tp.plugin && !uniqueProfiles.some(x => x.plugin === tp.plugin)) {
      uniqueProfiles.push(tp);
    }
  }
  const activeProfile = uniqueProfiles.find(x => x.plugin === profilePluginId)
    || uniqueProfiles.find(x => x.plugin === owner.id)
    || uniqueProfiles[0]
    || null;

  // Scope filter bar: All + resolvable watched project pills + custom scopes + "+ Scope".
  const allAutoScopes = Array.isArray(scopes?.auto) ? scopes.auto : [];
  const customScopes = Array.isArray(scopes?.custom) ? scopes.custom : [];
  const usesOwnProfile = boardUsesOwnThreadProfile(owner, allAutoScopes, uniqueProfiles, installed);
  const autoScopes = eligibleAutoScopes(installed, owner, dashboard, allAutoScopes, uniqueProfiles);
  const scopeAllowed = !activeScope
    || customScopes.some(s => s.id === activeScope)
    || autoScopes.some(s => s.id === activeScope);
  const effectiveScope = scopeAllowed ? activeScope : '';
  const selectedCustom = customScopes.find(s => s.id === effectiveScope) || null;
  const resolved = resolveBoardItems(installed, owner, dashboard, { activeScope: effectiveScope, paramOverrides });

  // Preset tabs when the plugin offers more than one dashboard.
  const presetTabs = owner.dashboards.length > 1
    ? `<div class="ws-segmented" role="tablist" aria-label="Dashboard views">${owner.dashboards.map(d => {
      const active = d.id === dashboard.id;
      const lbl = dashboardLabel(owner, d);
      return `<button type="button" role="tab" aria-selected="${active}" data-action="plugin-board" data-plugin-id="${e(owner.id)}" data-dashboard="${e(d.id)}">${e(lbl)}</button>`;
    }).join('')}</div>`
    : '';

  const refreshBtn = button(refreshing ? 'Refreshing…' : 'Refresh', {
    action: 'board-refresh',
    iconName: 'refresh',
    variant: 'secondary',
    disabled: refreshing,
    className: refreshing ? 'is-busy' : '',
  });
  const settingsBtn = button('Settings', {
    action: 'plugin-go',
    variant: 'ghost',
    iconName: 'settings',
    attrs: { 'data-plugin-id': owner.id, 'data-go': `#/settings/plugins/${encodeURIComponent(owner.id)}` },
  });

  const allPill = `<button type="button" class="ws-scope-pill${!effectiveScope ? ' is-active' : ''}" data-action="board-scope-pick" data-scope="" aria-pressed="${!effectiveScope}">All</button>`;
  const autoPills = autoScopes.map(s => {
    const on = effectiveScope === s.id;
    return `<button type="button" class="ws-scope-pill${on ? ' is-active' : ''}" data-action="board-scope-pick" data-scope="${e(s.id)}" aria-pressed="${on}" title="Watched project ${e(s.code)}">${e(cut(s.code, 40))}</button>`;
  }).join('');
  const customPills = customScopes.map(s => {
    const on = effectiveScope === s.id;
    return `<button type="button" class="ws-scope-pill ws-scope-pill-custom${on ? ' is-active' : ''}" data-action="board-scope-pick" data-scope="${e(s.id)}" aria-pressed="${on}">${e(cut(s.name, 40))}</button>`;
  }).join('');
  const newScopeBtn = `<button type="button" class="ws-scope-pill ws-scope-add" data-action="board-scope-new" title="Create a named scope">${icon('plus')}<span>Scope</span></button>`;

  const customActions = selectedCustom
    ? `<div class="ws-scope-actions">${button(scopePanelOpen ? 'Done' : 'Configure scope', {
      action: 'board-scope-config',
      variant: scopePanelOpen ? 'primary' : 'secondary',
      size: 'sm',
      iconName: scopePanelOpen ? 'check' : 'sliders',
      attrs: { 'aria-expanded': String(!!scopePanelOpen) },
    })}${button('Rename', {
      action: 'board-scope-rename',
      variant: 'ghost',
      size: 'sm',
      attrs: { 'data-scope-id': selectedCustom.id, 'data-scope-name': selectedCustom.name },
    })}${button('Delete', {
      action: 'board-scope-delete',
      variant: 'ghost',
      size: 'sm',
      attrs: { 'data-scope-id': selectedCustom.id, 'data-scope-name': selectedCustom.name },
    })}</div>`
    : '';

  const profilePanel = selectedCustom && scopePanelOpen
    ? `<section class="ws-card ws-board-profile-card" aria-label="Scope configuration">
        <div class="ws-board-profile-head">
          <div><strong>Configure “${e(cut(selectedCustom.name, 60))}”</strong><span class="ws-muted">Link project codes or CRM filters to this scope.</span></div>
          <div class="ws-board-profile-tabs">
            ${uniqueProfiles.length > 1 ? `<div class="ws-segmented" role="group" aria-label="Scope providers">${uniqueProfiles.map(tp => {
              const on = activeProfile?.plugin === tp.plugin;
              return `<button type="button" aria-pressed="${on}" data-action="board-profile-tab" data-plugin-id="${e(tp.plugin)}">${e(cut(tp.label || tp.pluginName, 40))}</button>`;
            }).join('')}</div>` : ''}
            ${button('Done', { action: 'board-scope-config', variant: 'primary', size: 'sm', iconName: 'check' })}
          </div>
        </div>
        ${activeProfile
          ? `<div class="ws-plugin-card-slot ws-board-profile-slot" data-plugin-slot="${e(activeProfile.plugin)}"></div>`
          : `<p class="ws-muted ws-hint">No enabled plugin registers scope settings yet.</p>`}
      </section>`
    : '';

  const scopeHint = !autoScopes.length && !customScopes.length
    ? `<span class="ws-scope-hint ws-muted">${usesOwnProfile ? 'Click + Scope to choose which items this dashboard reads.' : 'Add project codes in Settings or click + Scope to filter this board.'}</span>`
    : '';
  const setupBanner = usesOwnProfile && !customScopes.length
    ? `<div class="ws-banner ws-banner-info">${icon('sliders')}<div><strong>Set up a scope to load data</strong><p>This plugin reads items matching your scope filters (such as your own name, practice, unit, or accounts). Create a scope once and select <strong>All</strong> to view everything together.</p></div>${button('Create scope', { action: 'board-scope-new', variant: 'primary', size: 'sm', iconName: 'plus' })}</div>`
    : '';

  const tilesHtml = [];
  resolved.forEach((it, idx) => {
    if (it.rowBreak && idx > 0) {
      tilesHtml.push('<div class="ws-board-row-break" aria-hidden="true"></div>');
    }
    const ans = answers instanceof Map ? answers.get(it.key) : answers?.[it.key];
    const d = ans?.data && typeof ans.data === 'object' ? ans.data : null;
    const ui = widgetUi[it.widgetKey] || {};
    const paramBar = renderParamControls(it.def.params, it.effectiveParams, it.widgetKey);
    const isUnscopedTile = !!(effectiveScope && d && (ans?.unscoped || !it.acceptsScope));
    const unscopedBadge = isUnscopedTile ? badge('All scopes', 'neutral') : '';
    const shownAt = d ? widgetTime(d, null, now) : null;
    const timeBadge = shownAt ? `<span class="ws-board-asof">${icon('refresh')}<span>${e(relativeAge(shownAt, zone, now))}</span></span>` : '';
    const headerRight = `${unscopedBadge}${paramBar}${timeBadge}`;

    let body = '';
    if (ans?.error) {
      body = `<p class="ws-inline-note ws-warning">${icon('alert')}<span>${e(cut(ans.error, 300))}</span></p>`;
    } else if (!ans && loading) {
      body = '<div class="ws-board-skeleton" role="status"><span class="ws-spinner"></span><span>Loading…</span></div>';
    } else if (!d) {
      body = `<div class="ws-board-empty-tile"><p class="ws-muted ws-hint">No data yet — sign in to ${e(cut(it.pluginName, 40))} in Settings or press Refresh above.</p></div>`;
    } else if (it.def.kind === 'page') {
      const pageKey = `plugin:${it.pluginId}:${it.widgetId}`;
      const drawnText = drawn[it.widgetKey] !== undefined ? drawn[it.widgetKey] : drawn[pageKey];
      body = drawnText !== undefined
        ? `<p class="ws-pw-page">${e(cut(drawnText, 2000))}</p>`
        : `<p class="ws-muted ws-hint">${e(cut(it.pluginName, 40))} draws this widget.</p>`;
    } else {
      body = renderWidgetBody(it.def.kind, d, {
        size: it.size,
        height: it.height,
        pluginId: it.pluginId,
        widgetKey: it.widgetKey,
        expandedRows: ui.expandedRows || new Set(),
        showAll: !!ui.showAll,
      });
    }

    const actions = d && it.def.kind !== 'page' ? widgetActions(it.pluginId, d.actions) : '';
    const crossFrom = it.pluginId !== owner.id ? `<span class="ws-pw-from">${e(cut(it.pluginName, 60))}</span>` : '';
    const footer = actions || crossFrom ? `${crossFrom}${actions}` : '';
    const sizeCls = `ws-board-tile-${String(it.size || 'M').toLowerCase()}`;
    const heightCls = it.height === 2 ? ' ws-board-tile-h2' : '';

    tilesHtml.push(card({
      title: cut(ans?.label || it.def.label || it.widgetId, 60),
      className: `ws-plugin-widget ws-board-tile ${sizeCls}${heightCls}`,
      actions: headerRight,
      body,
      footer,
      attrs: {
        'data-board-tile': it.widgetKey,
        'data-plugin-id': it.pluginId,
        'data-widget-id': it.widgetId,
      },
    }));
  });

  const activeScopeLabel = !effectiveScope
    ? 'All'
    : selectedCustom
      ? selectedCustom.name
      : autoScopes.find(s => s.id === effectiveScope)?.code || effectiveScope;

  return `<div class="ws-board-page" data-plugin-id="${e(owner.id)}" data-dashboard-id="${e(dashboard.id)}">
    <div class="ws-page-heading ws-board-heading">
      <div class="ws-board-title-group">
        <h1>${e(cut(owner.name || dashboard.name, 60))}</h1>
        <p class="ws-subtitle">${e(cut(dashboard.about || owner.summary || '', 160))}${effectiveScope ? ` · Scope: ${e(cut(activeScopeLabel, 40))}` : ''}</p>
      </div>
      <div class="ws-board-toolbar">${presetTabs}${refreshBtn}${settingsBtn}</div>
    </div>
    <div class="ws-board-scopes" role="toolbar" aria-label="Project and scope filter">
      <div class="ws-scope-pills"><span class="ws-scope-label">Scope</span>${allPill}${autoPills}${customPills}${newScopeBtn}${scopeHint}</div>
      ${customActions}
    </div>
    ${error ? `<div class="ws-banner ws-banner-warning">${icon('alert')}<div><strong>Couldn’t load all widgets</strong><p>${e(cut(error, 240))}</p></div></div>` : ''}
    ${setupBanner}
    ${profilePanel}
    <div class="ws-board-grid">${tilesHtml.join('') || emptyState({ iconName: 'puzzle', title: 'No widgets available', text: 'Enable the required plugins in Settings → Plugins.' })}</div>
  </div>`;
}
