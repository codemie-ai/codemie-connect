// Stateful controller for plugin dashboards (`#/boards/<plugin>/<dashboard>`).
// Separated from pure `view-plugin-board.js` so `node:test` can test both view and controller over fakes.
import { escapeHtml as e } from './store.js';
import { field, textInput } from './ui.js';
import { cut } from './plugin-widgets.js';
import {
  eligibleAutoScopes,
  isEnabledPlugin,
  resolveBoardItems,
} from './view-plugin-board.js';

export function createPluginBoardController({
  getInstalled,
  getThreadProfiles = () => [],
  request,
  callPlugin,
  drawWidget = null,
  canDrawWidget = () => true,
  render,
  openModal,
  toast,
}) {
  const state = {
    pluginId: '',
    dashboardId: '',
    scopes: { auto: [], custom: [] },
    activeScope: '',
    answersScope: '',
    answers: new Map(),
    drawn: {},
    loading: false,
    refreshing: false,
    error: '',
    paramOverrides: {},
    widgetUi: {},
    scopePanelOpen: false,
    profilePluginId: '',
  };

  let requestSeq = 0;
  let answerGen = 0;
  const drawnMeta = new Map();

  function clearAnswers() {
    state.answers = new Map();
    state.drawn = {};
    drawnMeta.clear();
  }

  function activeOwnerAndBoard() {
    const installed = getInstalled() || [];
    const owner = installed.find(p => p.id === state.pluginId && isEnabledPlugin(p));
    if (!owner || !Array.isArray(owner.dashboards) || !owner.dashboards.length) {
      return { installed, owner: null, dashboard: null };
    }
    const dashboard = owner.dashboards.find(d => d.id === state.dashboardId) || owner.dashboards[0];
    return { installed, owner, dashboard };
  }

  function normalizeActiveScope(installed, owner, dashboard) {
    if (!state.activeScope || !owner || !dashboard) return;
    if (state.scopes.custom.some(s => s.id === state.activeScope)) return;
    const auto = eligibleAutoScopes(installed, owner, dashboard, state.scopes.auto, getThreadProfiles());
    if (!auto.some(s => s.id === state.activeScope)) {
      state.activeScope = '';
      state.scopePanelOpen = false;
      clearAnswers();
    }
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
        const { installed, owner, dashboard } = activeOwnerAndBoard();
        if (owner && dashboard) {
          normalizeActiveScope(installed, owner, dashboard);
        } else if (state.activeScope) {
          const stillExists = state.scopes.auto.some(s => s.id === state.activeScope)
            || state.scopes.custom.some(s => s.id === state.activeScope);
          if (!stillExists) {
            state.activeScope = '';
            state.scopePanelOpen = false;
            clearAnswers();
          }
        }
      }
    } catch {
      // Keep previous scopes if transient failure.
    }
  }

  function drawPageWidgets() {
    if (typeof drawWidget !== 'function') return;
    const { installed, owner, dashboard } = activeOwnerAndBoard();
    if (!owner || !dashboard) return;
    const items = resolveBoardItems(installed, owner, dashboard, {
      activeScope: state.activeScope,
      paramOverrides: state.paramOverrides,
    });
    const genAtStart = answerGen;
    const seqAtStart = requestSeq;
    for (const it of items) {
      if (it.def.kind !== 'page') continue;
      const ans = state.answers.get(it.key);
      if (!ans || ans.error || !ans.data) continue;
      const able = !!canDrawWidget(it.pluginId, it.widgetId);
      const stamp = `${genAtStart}:${able}`;
      if (drawnMeta.get(it.widgetKey) === stamp) continue;
      drawnMeta.set(it.widgetKey, stamp);
      const before = state.drawn[it.widgetKey];
      Promise.resolve(drawWidget(it.pluginId, it.widgetId, ans.data, it.size))
        .then(
          text => {
            if (seqAtStart !== requestSeq || genAtStart !== answerGen) return;
            if (text !== undefined) state.drawn[it.widgetKey] = String(text);
          },
          err => {
            if (seqAtStart !== requestSeq || genAtStart !== answerGen) return;
            state.drawn[it.widgetKey] = err?.message || String(err);
          },
        )
        .then(() => {
          if (seqAtStart === requestSeq && genAtStart === answerGen && state.drawn[it.widgetKey] !== before) {
            render();
          }
        });
    }
  }

  async function loadWidgets({ invalidate = false } = {}) {
    const seq = ++requestSeq;
    const { installed, owner, dashboard } = activeOwnerAndBoard();
    if (!owner || !dashboard) {
      state.loading = false;
      return;
    }
    const targetScope = state.activeScope;
    const items = resolveBoardItems(installed, owner, dashboard, {
      activeScope: targetScope,
      paramOverrides: state.paramOverrides,
    });
    if (!items.length) {
      clearAnswers();
      state.answersScope = targetScope;
      state.loading = false;
      await render();
      return;
    }
    if (invalidate || state.answersScope !== targetScope) {
      clearAnswers();
    }
    state.loading = true;
    state.error = '';
    if (invalidate) {
      await render();
      if (seq !== requestSeq) return;
    }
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
      state.answersScope = targetScope;
      state.drawn = {};
      drawnMeta.clear();
      answerGen += 1;
      state.loading = false;
      await render();
      drawPageWidgets();
    } catch (err) {
      if (seq !== requestSeq) return;
      clearAnswers();
      state.answersScope = targetScope;
      state.loading = false;
      state.error = err?.message || String(err);
      await render();
    }
  }

  async function open(pluginId, dashboardId, scopeOverride) {
    const openSeq = ++requestSeq;
    const changedPlugin = state.pluginId !== pluginId;
    const changedBoard = changedPlugin || state.dashboardId !== dashboardId;
    const prevScope = state.activeScope;
    state.pluginId = pluginId;
    state.dashboardId = dashboardId;
    if (scopeOverride !== undefined) state.activeScope = scopeOverride;
    if (changedBoard || state.activeScope !== prevScope) {
      clearAnswers();
      state.refreshing = false;
    }
    state.loading = true;
    state.error = '';
    await loadScopes(openSeq);
    if (openSeq !== requestSeq) return;
    const { installed, owner, dashboard } = activeOwnerAndBoard();
    if (owner && dashboard) {
      normalizeActiveScope(installed, owner, dashboard);
    }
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
          // Ignore plugins that declare no optional `refresh` command (`not_found`: `no command “refresh”`).
          const missingCmd = err?.code === 'not_found'
            || /no command|unknown command|has no command|isn't on/i.test(msg);
          if (!missingCmd) errors.push(`${pid}: ${msg}`);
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
        if (next === state.activeScope && !state.error) return undefined;
        state.activeScope = next;
        if (!state.scopes.custom.some(s => s.id === next)) state.scopePanelOpen = false;
        clearAnswers();
        state.loading = true;
        state.error = '';
        await render();
        return loadWidgets();
      }
      case 'board-param-select': {
        const wk = el.dataset.widgetKey;
        const pk = el.dataset.paramKey;
        if (!wk || !pk) return undefined;
        state.paramOverrides[wk] = { ...(state.paramOverrides[wk] || {}), [pk]: el.value };
        return loadWidgets({ invalidate: true });
      }
      case 'board-param-pick': {
        const wk = el.dataset.widgetKey;
        const pk = el.dataset.paramKey;
        if (!wk || !pk || el.dataset.paramValue === undefined) return undefined;
        state.paramOverrides[wk] = { ...(state.paramOverrides[wk] || {}), [pk]: el.dataset.paramValue };
        return loadWidgets({ invalidate: true });
      }
      case 'board-param-toggle': {
        const wk = el.dataset.widgetKey;
        const pk = el.dataset.paramKey;
        if (!wk || !pk) return undefined;
        const cur = state.paramOverrides[wk]?.[pk];
        const pressed = el.getAttribute?.('aria-pressed') === 'true';
        const nextVal = typeof cur === 'boolean' ? !cur : !pressed;
        state.paramOverrides[wk] = { ...(state.paramOverrides[wk] || {}), [pk]: nextVal };
        return loadWidgets({ invalidate: true });
      }
      case 'board-refresh':
        return refreshData();
      case 'board-scope-config': {
        state.scopePanelOpen = !state.scopePanelOpen;
        await render();
        if (!state.scopePanelOpen) {
          await loadScopes();
          await loadWidgets({ invalidate: true });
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
          body: field('Scope name', textInput({ name: 'name', placeholder: 'e.g. Platform Unit or Q4 Pursuits', required: true, maxlength: 60 })),
          onSubmit: async form => {
            const name = String(form.get('name') || '').trim();
            if (!name) return;
            const created = await request('scope_save', { name });
            await loadScopes();
            if (created?.id) {
              state.activeScope = created.id;
              state.scopePanelOpen = true;
              clearAnswers();
              state.loading = true;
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
        const scopeName = el.dataset.scopeName
          || state.scopes.custom.find(s => s.id === id)?.name
          || id;
        openModal({
          title: `Delete “${cut(scopeName, 60)}”?`,
          size: 'sm',
          submit: 'Delete scope',
          variant: 'danger',
          guard: true,
          initialFocus: 'cancel',
          body: `<p class="ws-modal-text">The scope “${e(cut(scopeName, 60))}” and its saved project links and plugin filters will be permanently deleted.</p>`,
          onSubmit: async () => {
            await request('scope_delete', { id });
            if (state.activeScope === id) {
              state.activeScope = '';
              state.scopePanelOpen = false;
              clearAnswers();
              state.loading = true;
            }
            await loadScopes();
            await render();
            await loadWidgets();
            toast('Scope removed.', 'success');
          },
        });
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
    drawPageWidgets,
    handle,
    toggleWidgetDetail,
    toggleWidgetMore,
    activeThreadProfileTarget,
  };
}
