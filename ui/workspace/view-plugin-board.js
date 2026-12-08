// Plugin dashboards (`#/boards/<plugin>/<dashboard>`, `plugin-api.md` § Dashboards):
// multi-widget boards with one-click project scopes (`All`, auto-discovered watched project pills,
// and custom named scopes configured through each plugin's sandboxed `thread.profile` slot).
// Pure view exports (`pluginBoards`, `renderPluginBoard`) are side-effect-free for `node:test`.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { badge, button, card, emptyState, field, textInput } from './ui.js';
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
    if (activeScope) {
      const threadParam = paramDefs.find(p => p.type === 'thread');
      if (threadParam) askParams[threadParam.key] = activeScope;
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

/** True when `pluginId` registers its own `thread.profile` slot outside any `<ns>.watch` auto-scope
 *  root, meaning read-only `watch-*` project pills cannot hold its filters and should stay hidden. */
export function boardUsesOwnThreadProfile(pluginId, autoScopes = [], threadProfiles = []) {
  if (!pluginId) return false;
  const ownsProfile = (threadProfiles || []).some(tp => tp && tp.plugin === pluginId);
  if (!ownsProfile) return false;
  return !(autoScopes || []).some(s => s && s.namespace === pluginId);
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

  // Scope filter bar: All + auto watched project pills (when applicable) + custom scopes + "+ Scope".
  const allAutoScopes = Array.isArray(scopes?.auto) ? scopes.auto : [];
  const customScopes = Array.isArray(scopes?.custom) ? scopes.custom : [];
  const usesOwnProfile = boardUsesOwnThreadProfile(owner.id, allAutoScopes, uniqueProfiles);
  const autoScopes = usesOwnProfile ? [] : allAutoScopes;
  const effectiveScope = usesOwnProfile && String(activeScope || '').startsWith('watch-') ? '' : activeScope;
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
    const shownAt = d ? widgetTime(d, null, now) : null;
    const timeBadge = shownAt ? `<span class="ws-board-asof">${icon('refresh')}<span>${e(relativeAge(shownAt, zone, now))}</span></span>` : '';
    const headerRight = `${paramBar}${timeBadge}`;

    let body = '';
    if (ans?.error) {
      body = `<p class="ws-inline-note ws-warning">${icon('alert')}<span>${e(cut(ans.error, 300))}</span></p>`;
    } else if (!ans && loading) {
      body = '<div class="ws-board-skeleton" role="status"><span class="ws-spinner"></span><span>Loading…</span></div>';
    } else if (!d) {
      body = `<div class="ws-board-empty-tile"><p class="ws-muted ws-hint">No data yet — sign in to ${e(cut(it.pluginName, 40))} in Settings or press Refresh above.</p></div>`;
    } else if (it.def.kind === 'page') {
      const pageKey = `plugin:${it.pluginId}:${it.widgetId}`;
      body = drawn[pageKey] !== undefined
        ? `<p class="ws-pw-page">${e(cut(drawn[pageKey], 2000))}</p>`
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

/** Stateful controller for `#/boards/<plugin>/<dashboard>`, with monotonic `requestSeq` guard so
 *  rapid scope/tab switches never overwrite newer data with stale replies. */
export function createPluginBoardController({
  getInstalled,
  getThreadProfiles = () => [],
  request,
  callPlugin,
  render,
  openModal,
  toast,
}) {
  const state = {
    pluginId: '',
    dashboardId: '',
    scopes: { auto: [], custom: [] },
    activeScope: '',
    answers: new Map(),
    loading: false,
    refreshing: false,
    error: '',
    paramOverrides: {},
    widgetUi: {},
    scopePanelOpen: false,
    profilePluginId: '',
  };

  let requestSeq = 0;

  function activeOwnerAndBoard() {
    const installed = getInstalled() || [];
    const owner = installed.find(p => p.id === state.pluginId && isEnabledPlugin(p));
    if (!owner || !Array.isArray(owner.dashboards) || !owner.dashboards.length) return { installed, owner: null, dashboard: null };
    const dashboard = owner.dashboards.find(d => d.id === state.dashboardId) || owner.dashboards[0];
    return { installed, owner, dashboard };
  }

  async function loadScopes(seq = requestSeq) {
    try {
      const res = await request('scopes_list');
      if (seq !== requestSeq) return;
      if (res && typeof res === 'object') {
        state.scopes = {
          auto: Array.isArray(res.auto) ? res.auto : [],
          custom: Array.isArray(res.custom) ? res.custom : [],
        };
        if (state.activeScope) {
          const stillExists = state.scopes.auto.some(s => s.id === state.activeScope)
            || state.scopes.custom.some(s => s.id === state.activeScope);
          if (!stillExists) {
            state.activeScope = '';
            state.scopePanelOpen = false;
          }
        }
      }
    } catch {
      // Keep previous scopes if transient failure.
    }
  }

  async function loadWidgets() {
    const seq = ++requestSeq;
    const { installed, owner, dashboard } = activeOwnerAndBoard();
    if (!owner || !dashboard) {
      state.loading = false;
      return;
    }
    const items = resolveBoardItems(installed, owner, dashboard, {
      activeScope: state.activeScope,
      paramOverrides: state.paramOverrides,
    });
    if (!items.length) {
      state.answers = new Map();
      state.loading = false;
      await render();
      return;
    }
    state.loading = true;
    state.error = '';
    try {
      const askPayload = items.map(it => ({
        key: it.key,
        plugin: it.pluginId,
        widget: it.widgetId,
        size: it.size,
        height: it.height,
        params: it.askParams,
      }));
      const list = await request('ask_widgets', { items: askPayload });
      if (seq !== requestSeq) return;
      const next = new Map();
      for (const ans of Array.isArray(list) ? list : []) {
        if (ans && typeof ans.key === 'string') next.set(ans.key, ans);
      }
      state.answers = next;
      state.loading = false;
      await render();
    } catch (err) {
      if (seq !== requestSeq) return;
      state.loading = false;
      state.error = err?.message || String(err);
      await render();
    }
  }

  async function open(pluginId, dashboardId, scopeOverride) {
    const openSeq = ++requestSeq;
    const changedPlugin = state.pluginId !== pluginId;
    const changedBoard = changedPlugin || state.dashboardId !== dashboardId;
    state.pluginId = pluginId;
    state.dashboardId = dashboardId;
    if (scopeOverride !== undefined) state.activeScope = scopeOverride;
    if (changedBoard) {
      state.answers = new Map();
      state.refreshing = false;
    }
    await loadScopes(openSeq);
    if (openSeq !== requestSeq) return;
    if (
      String(state.activeScope || '').startsWith('watch-')
      && boardUsesOwnThreadProfile(pluginId, state.scopes.auto, getThreadProfiles())
    ) {
      state.activeScope = '';
      state.scopePanelOpen = false;
    }
    const { owner, dashboard } = activeOwnerAndBoard();
    if (owner && dashboard && state.dashboardId !== dashboard.id) {
      state.dashboardId = dashboard.id;
    }
    await render();
    await loadWidgets();
  }

  async function refreshData() {
    const { installed, owner, dashboard } = activeOwnerAndBoard();
    if (!owner || !dashboard || state.refreshing) return;
    const startOwner = owner.id;
    const startBoard = dashboard.id;
    state.refreshing = true;
    await render();
    const errors = [];
    try {
      const items = resolveBoardItems(installed, owner, dashboard, {
        activeScope: state.activeScope,
        paramOverrides: state.paramOverrides,
      });
      const pluginIds = [...new Set([owner.id, ...items.map(i => i.pluginId)])];
      await Promise.all(pluginIds.map(async pid => {
        try {
          await callPlugin(pid, 'refresh', null);
        } catch (err) {
          const msg = err?.message || String(err);
          // Ignore plugins that declare no `refresh` command.
          if (!/unknown command|has no command|not_found/i.test(msg)) errors.push(`${pid}: ${msg}`);
        }
      }));
    } finally {
      if (state.pluginId === startOwner && state.dashboardId === startBoard) {
        state.refreshing = false;
      }
    }
    if (state.pluginId !== startOwner || state.dashboardId !== startBoard) return;
    await loadScopes();
    await loadWidgets();
    await render();
    if (errors.length) toast(errors[0], 'warning');
    else toast('Dashboard refreshed.', 'success');
  }

  function ensureWidgetUi(widgetKey) {
    if (!state.widgetUi[widgetKey]) {
      state.widgetUi[widgetKey] = { expandedRows: new Set(), showAll: false };
    }
    return state.widgetUi[widgetKey];
  }

  function toggleWidgetDetail(widgetKey, rowId) {
    if (!widgetKey || !rowId) return;
    const ui = ensureWidgetUi(widgetKey);
    if (ui.expandedRows.has(rowId)) ui.expandedRows.delete(rowId);
    else ui.expandedRows.add(rowId);
  }

  function toggleWidgetMore(widgetKey) {
    if (!widgetKey) return;
    const ui = ensureWidgetUi(widgetKey);
    ui.showAll = !ui.showAll;
  }

  function activeThreadProfileTarget(threadProfiles = []) {
    if (!state.scopePanelOpen || !state.activeScope) return null;
    const custom = (state.scopes.custom || []).find(s => s.id === state.activeScope);
    if (!custom) return null;
    const unique = [];
    for (const tp of threadProfiles) {
      if (tp?.plugin && !unique.some(x => x.plugin === tp.plugin)) unique.push(tp);
    }
    const chosen = unique.find(x => x.plugin === state.profilePluginId)
      || unique.find(x => x.plugin === state.pluginId)
      || unique[0];
    if (!chosen) return null;
    return { id: chosen.plugin, view: 'thread-profile', thread: { id: custom.id, name: custom.name } };
  }

  async function handle(action, el) {
    switch (action) {
      case 'board-scope-pick': {
        const next = String(el.dataset.scope || '');
        state.activeScope = next;
        if (!state.scopes.custom.some(s => s.id === next)) state.scopePanelOpen = false;
        await render();
        return loadWidgets();
      }
      case 'board-param-select': {
        const wk = el.dataset.widgetKey;
        const pk = el.dataset.paramKey;
        if (!wk || !pk) return undefined;
        state.paramOverrides[wk] = { ...(state.paramOverrides[wk] || {}), [pk]: el.value };
        return loadWidgets();
      }
      case 'board-param-pick': {
        const wk = el.dataset.widgetKey;
        const pk = el.dataset.paramKey;
        if (!wk || !pk || el.dataset.paramValue === undefined) return undefined;
        state.paramOverrides[wk] = { ...(state.paramOverrides[wk] || {}), [pk]: el.dataset.paramValue };
        return loadWidgets();
      }
      case 'board-param-toggle': {
        const wk = el.dataset.widgetKey;
        const pk = el.dataset.paramKey;
        if (!wk || !pk) return undefined;
        const cur = state.paramOverrides[wk]?.[pk];
        const pressed = el.getAttribute?.('aria-pressed') === 'true';
        const nextVal = typeof cur === 'boolean' ? !cur : !pressed;
        state.paramOverrides[wk] = { ...(state.paramOverrides[wk] || {}), [pk]: nextVal };
        return loadWidgets();
      }
      case 'board-refresh':
        return refreshData();
      case 'board-scope-config': {
        state.scopePanelOpen = !state.scopePanelOpen;
        await render();
        if (!state.scopePanelOpen) {
          await loadScopes();
          await loadWidgets();
        }
        return undefined;
      }
      case 'board-profile-tab': {
        state.profilePluginId = String(el.dataset.pluginId || '');
        return render();
      }
      case 'board-scope-new': {
        openModal({
          title: 'New scope',
          size: 'sm',
          submit: 'Create scope',
          body: field('Scope name', textInput({ name: 'name', placeholder: 'e.g. AI Engineering Unit or Q4 Pursuits', required: true, maxlength: 60 })),
          onSubmit: async form => {
            const name = String(form.get('name') || '').trim();
            if (!name) return;
            const created = await request('scope_save', { name });
            await loadScopes();
            if (created?.id) {
              state.activeScope = created.id;
              state.scopePanelOpen = true;
            }
            await render();
            await loadWidgets();
          },
        });
        return undefined;
      }
      case 'board-scope-rename': {
        const id = el.dataset.scopeId;
        const currentName = el.dataset.scopeName || '';
        if (!id) return undefined;
        openModal({
          title: 'Rename scope',
          size: 'sm',
          submit: 'Save',
          body: field('Scope name', textInput({ name: 'name', value: currentName, required: true, maxlength: 60 })),
          onSubmit: async form => {
            const name = String(form.get('name') || '').trim();
            if (!name) return;
            await request('scope_save', { id, name });
            await loadScopes();
            await render();
          },
        });
        return undefined;
      }
      case 'board-scope-delete': {
        const id = el.dataset.scopeId;
        if (!id) return undefined;
        await request('scope_delete', { id });
        if (state.activeScope === id) {
          state.activeScope = '';
          state.scopePanelOpen = false;
        }
        await loadScopes();
        await render();
        await loadWidgets();
        toast('Scope removed.', 'success');
        return undefined;
      }
      case 'pw-row-toggle': {
        toggleWidgetDetail(el.dataset.widgetKey, el.dataset.rowId);
        return render();
      }
      case 'pw-more': {
        toggleWidgetMore(el.dataset.widgetKey);
        return render();
      }
      default:
        return undefined;
    }
  }

  return {
    state,
    open,
    reload: async () => { await loadScopes(); await loadWidgets(); },
    handle,
    toggleWidgetDetail,
    toggleWidgetMore,
    activeThreadProfileTarget,
  };
}
