import test from 'node:test';
import assert from 'node:assert/strict';
import { renderShell } from '../workspace/shell.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';
import {
  boardUsesOwnThreadProfile,
  pluginBoards,
  resolveBoardItems,
  renderPluginBoard,
} from '../workspace/view-plugin-board.js';
import { createPluginBoardController } from '../workspace/plugin-board-controller.js';

const INSTALLED = [
  {
    id: 'alpha-staffing',
    namespace: 'alpha',
    name: 'Alpha Staffing',
    enabled: true,
    problem: null,
    loadError: null,
    widgets: [
      {
        id: 'stages',
        label: 'Positions by stage',
        kind: 'chart',
        sizes: ['M', 'L'],
        heights: [1],
        params: [
          { key: 'thread', label: 'Project', type: 'thread' },
          { key: 'by', label: 'Group by', type: 'choice', options: ['stage', 'status'], default: 'stage' },
        ],
      },
      {
        id: 'attention',
        label: 'Needs attention',
        kind: 'table',
        sizes: ['M', 'L'],
        heights: [1, 2],
        params: [
          { key: 'thread', label: 'Project', type: 'thread' },
          { key: 'urgency', label: 'Urgency', type: 'choice', options: ['all', 'critical'], default: 'all' },
        ],
      },
    ],
    dashboards: [
      {
        id: 'staffing-client',
        kind: 'client',
        name: 'Staffing',
        about: 'Client staffing overview',
        items: [
          { widget: 'stages', size: 'M' },
          { widget: 'plugin:alpha-time:timeoff', size: 'M' },
          { widget: 'attention', size: 'L', height: 2, row: true },
        ],
      },
      {
        id: 'staffing-thread',
        kind: 'thread',
        name: 'Staffing',
        about: 'Per-project staffing',
        items: [{ widget: 'attention', size: 'L' }],
      },
    ],
  },
  {
    id: 'disabled-board',
    name: 'Disabled Board',
    enabled: false,
    problem: null,
    widgets: [{ id: 'x', label: 'X', kind: 'card' }],
    dashboards: [{ id: 'd1', kind: 'client', name: 'Off', items: [{ widget: 'x' }] }],
  },
];

test('sidebar_lists_plugin_dashboards_alongside_activities', () => {
  const boards = pluginBoards(INSTALLED);
  assert.equal(boards.length, 2);
  assert.equal(boards[0].plugin, 'alpha-staffing');
  assert.equal(boards[0].label, 'Staffing (Overview)');
  assert.equal(boards[1].label, 'Staffing (Project)');

  const s = buildSnapshot(Date.now(), { zone: 'Europe/Kyiv' });
  const html = renderShell({
    snapshot: s,
    route: 'boards',
    resolvedDark: true,
    plugins: {
      activities: [{ plugin: 'obsidian', pluginName: 'Knowledge', id: 'knowledge', label: 'Knowledge', badge: '' }],
      boards,
      current: { plugin: 'alpha-staffing', id: 'staffing-client' },
    },
  });
  assert.match(html, /data-action="plugin-page" data-plugin-id="obsidian"/);
  assert.match(html, /data-action="plugin-board" data-plugin-id="alpha-staffing" data-dashboard="staffing-client"/);
  assert.match(html, /Staffing \(Overview\)/);
  assert.doesNotMatch(html, /disabled-board/);
});

test('board_renders_rows_sizes_and_scope_pills_and_omits_missing_cross_plugin_widgets', () => {
  const answers = new Map([
    ['0', {
      key: '0',
      plugin: 'alpha-staffing',
      pluginName: 'Alpha Staffing',
      widget: 'stages',
      kind: 'chart',
      label: 'Positions by stage',
      size: 'M',
      height: 1,
      data: { type: 'donut', center: { value: 5, label: 'to staff' }, points: [{ label: 'Open', value: 5 }] },
    }],
    // Notice key '1' (`plugin:alpha-time:timeoff`) is omitted because alpha-time is not installed!
    ['2', {
      key: '2',
      plugin: 'alpha-staffing',
      pluginName: 'Alpha Staffing',
      widget: 'attention',
      kind: 'table',
      label: 'Needs attention',
      size: 'L',
      height: 2,
      data: {
        columns: [{ key: 'pos', label: 'Position' }],
        rows: [{ id: 'r1', cells: { pos: 'Senior Engineer' } }],
      },
    }],
  ]);

  const html = renderPluginBoard({
    installed: INSTALLED,
    pluginId: 'alpha-staffing',
    dashboardId: 'staffing-client',
    scopes: {
      auto: [{ id: 'watch-alpha-prj-one', code: 'PRJ-ONE', namespace: 'alpha' }],
      custom: [{ id: 'scope-unit-a1b2c3', name: 'Core Unit' }],
    },
    activeScope: 'watch-alpha-prj-one',
    answers,
    loading: false,
    refreshing: false,
    paramOverrides: {},
    widgetUi: {},
    scopePanelOpen: false,
    threadProfiles: [],
  });

  // Scope pills render All + auto project pill + custom scope pill.
  assert.match(html, /data-action="board-scope-pick" data-scope=""/);
  assert.match(html, /data-action="board-scope-pick" data-scope="watch-alpha-prj-one"[^>]*aria-pressed="true"[^>]*>PRJ-ONE</);
  assert.match(html, /data-action="board-scope-pick" data-scope="scope-unit-a1b2c3"[^>]*>Core Unit</);
  // Tile 0 is size M (w=6), Tile 2 starts a new row and is size L (w=12, height 2); missing cross-plugin tile 1 is omitted cleanly!
  assert.match(html, /ws-board-tile-m/);
  assert.match(html, /ws-board-tile-l/);
  assert.match(html, /ws-board-row-break/);
  assert.doesNotMatch(html, /alpha-time/);
  assert.match(html, /Senior Engineer/);
});

test('board_controller_passes_selected_scope_and_param_overrides_to_ask_widgets', async () => {
  const askedBatches = [];
  const customScopes = [];
  let openedModal = null;
  let renderCount = 0;
  const ctrl = createPluginBoardController({
    getInstalled: () => INSTALLED,
    request: async (op, data) => {
      if (op === 'scopes_list') {
        return {
          auto: [{ id: 'watch-alpha-prj-one', code: 'PRJ-ONE', namespace: 'alpha' }],
          custom: [...customScopes],
        };
      }
      if (op === 'scope_save') {
        const created = { id: 'scope-my-pursuit-123456', name: data.name, createdAt: '2026-12-08T10:00:00Z' };
        customScopes.push(created);
        return created;
      }
      if (op === 'ask_widgets') {
        askedBatches.push(data.items);
        return data.items.map(it => ({
          key: it.key,
          plugin: it.plugin,
          pluginName: 'Alpha Staffing',
          widget: it.widget,
          kind: 'card',
          label: it.widget,
          size: it.size || 'M',
          height: it.height || 1,
          data: { title: `ok:${it.params?.thread || 'ALL'}:${it.params?.by || it.params?.urgency || ''}` },
        }));
      }
      return null;
    },
    callPlugin: async () => ({}),
    render: async () => { renderCount += 1; },
    openModal: m => { openedModal = m; },
    toast: () => {},
  });

  await ctrl.open('alpha-staffing', 'staffing-client');
  assert.equal(askedBatches.length, 1);
  // Initially All scope: no `thread` param sent.
  assert.equal(askedBatches[0][0].params.thread, undefined);

  // Pick auto project scope -> re-asks with thread = 'watch-alpha-prj-one'.
  await ctrl.handle('board-scope-pick', { dataset: { scope: 'watch-alpha-prj-one' } });
  assert.equal(askedBatches.length, 2);
  assert.equal(askedBatches[1].length, 2);
  assert.equal(askedBatches[1].find(x => x.key === '0').params.thread, 'watch-alpha-prj-one');
  assert.equal(askedBatches[1].find(x => x.key === '2').params.thread, 'watch-alpha-prj-one');

  // Override choice param `by` via pill button (`board-param-pick`) -> re-asks with `by: 'status'`.
  await ctrl.handle('board-param-pick', { dataset: { widgetKey: 'board:alpha-staffing:staffing-client:0', paramKey: 'by', paramValue: 'status' } });
  assert.equal(askedBatches.length, 3);
  const stagesItem = askedBatches[2].find(x => x.key === '0');
  assert.equal(stagesItem.params.by, 'status');
  assert.equal(stagesItem.params.thread, 'watch-alpha-prj-one');

  // Create custom scope via `board-scope-new`: input carries `name="name"`, submit activates scope & opens configuration panel!
  await ctrl.handle('board-scope-new', { dataset: {} });
  assert.match(openedModal.body, /name="name"/);
  await openedModal.onSubmit(new Map([['name', 'My Pursuit']]));
  assert.equal(ctrl.state.activeScope, 'scope-my-pursuit-123456');
  assert.equal(ctrl.state.scopePanelOpen, true);
  assert.ok(renderCount >= 4);

  // Rename custom scope via `board-scope-rename`: input carries `name="name"` and current value.
  await ctrl.handle('board-scope-rename', { dataset: { scopeId: 'scope-my-pursuit-123456', scopeName: 'My Pursuit' } });
  assert.match(openedModal.body, /name="name"/);
  assert.match(openedModal.body, /value="My Pursuit"/);
  await openedModal.onSubmit(new Map([['name', 'Q4 Pursuits']]));
});

test('resolve_board_items_falls_back_cleanly_on_invalid_cross_plugin_size_or_params', () => {
  const mismatched = [
    {
      id: 'board-owner',
      name: 'Owner',
      enabled: true,
      widgets: [],
      dashboards: [{
        id: 'd1',
        name: 'Board',
        kind: 'client',
        items: [{
          widget: 'plugin:target:tbl',
          size: 'S', // invalid for table & disallowed by target sizes ['L']
          params: { mode: 'obsolete-option', flag: 'not-a-bool', thread: 'spoofed' },
        }],
      }],
    },
    {
      id: 'target',
      name: 'Target',
      enabled: true,
      widgets: [{
        id: 'tbl',
        kind: 'table',
        label: 'Table',
        sizes: ['L'],
        heights: [1],
        params: [
          { key: 'mode', type: 'choice', options: ['open', 'closed'], default: 'open' },
          { key: 'flag', type: 'bool', default: false },
          { key: 'thread', type: 'thread' },
        ],
      }],
      dashboards: [],
    },
  ];
  const resolved = resolveBoardItems(mismatched, mismatched[0], mismatched[0].dashboards[0], { activeScope: 'watch-x-p1' });
  assert.equal(resolved.length, 1);
  assert.equal(resolved[0].size, 'L');
  assert.deepEqual(resolved[0].effectiveParams, { mode: 'open', flag: false });
  assert.deepEqual(resolved[0].askParams, { mode: 'open', flag: false, thread: 'watch-x-p1' });
});

test('board_with_own_thread_profile_hides_unrelated_watch_pills_and_resets_watch_scope_on_open', async () => {
  const crmPlugins = [
    {
      id: 'alpha-crm',
      name: 'Alpha CRM',
      enabled: true,
      widgets: [{ id: 'pipeline', kind: 'card', label: 'Pipeline', sizes: ['L'], params: [{ key: 'thread', type: 'thread' }] }],
      dashboards: [{ id: 'crm-main', name: 'Pipeline', kind: 'client', items: [{ widget: 'pipeline', size: 'L' }] }],
    },
  ];
  const emptyHtml = renderPluginBoard({
    installed: crmPlugins,
    pluginId: 'alpha-crm',
    dashboardId: 'crm-main',
    scopes: { auto: [{ id: 'watch-alpha-prj-one', code: 'PRJ-ONE', namespace: 'alpha' }], custom: [] },
    activeScope: 'watch-alpha-prj-one',
    threadProfiles: [{ plugin: 'alpha-crm', pluginName: 'Alpha CRM', id: 'crm', label: 'Alpha CRM' }],
  });
  // Unrelated watch-* project pill is hidden, and setup banner guides the user to Create scope.
  assert.doesNotMatch(emptyHtml, /PRJ-ONE/);
  assert.match(emptyHtml, /Set up a scope to load data/);

  const asked = [];
  const ctrl = createPluginBoardController({
    getInstalled: () => crmPlugins,
    getThreadProfiles: () => [{ plugin: 'alpha-crm', pluginName: 'Alpha CRM', id: 'crm', label: 'Alpha CRM' }],
    request: async (op, data) => {
      if (op === 'scopes_list') {
        return {
          auto: [{ id: 'watch-alpha-prj-one', code: 'PRJ-ONE', namespace: 'alpha' }],
          custom: [{ id: 'scope-mine-123456', name: 'My Pursuits' }],
        };
      }
      if (op === 'ask_widgets') {
        asked.push(data.items);
        return [];
      }
      return null;
    },
    callPlugin: async () => ({}),
    render: async () => {},
    openModal: () => {},
    toast: () => {},
  });
  ctrl.state.activeScope = 'watch-alpha-prj-one';
  await ctrl.open('alpha-crm', 'crm-main');
  assert.equal(ctrl.state.activeScope, '');
  assert.equal(asked[0][0].params.thread, undefined);
});

test('board_controller_ignores_stale_out_of_order_widget_answers', async () => {
  const resolvers = [];
  const ctrl = createPluginBoardController({
    getInstalled: () => INSTALLED,
    request: async (op, data) => {
      if (op === 'scopes_list') return { auto: [{ id: 'watch-alpha-p1', code: 'P1', namespace: 'alpha' }, { id: 'watch-alpha-p2', code: 'P2', namespace: 'alpha' }], custom: [] };
      if (op === 'ask_widgets') {
        return new Promise(resolve => {
          resolvers.push({ scope: data.items[0]?.params?.thread || 'ALL', items: data.items, resolve });
        });
      }
      return null;
    },
    callPlugin: async () => ({}),
    render: async () => {},
    openModal: () => {},
    toast: () => {},
  });

  const pOpen = ctrl.open('alpha-staffing', 'staffing-thread');
  // Wait a microtask for scopes_list to finish and first ask_widgets to start.
  await new Promise(r => setTimeout(r, 10));
  const pFirstScope = ctrl.handle('board-scope-pick', { dataset: { scope: 'watch-alpha-p1' } });
  const pSecondScope = ctrl.handle('board-scope-pick', { dataset: { scope: 'watch-alpha-p2' } });
  await new Promise(r => setTimeout(r, 10));
  assert.equal(resolvers.length, 3);

  // Resolve the LATEST request ('watch-alpha-p2') FIRST:
  resolvers[2].resolve([{
    key: '0', plugin: 'alpha-staffing', pluginName: 'Alpha', widget: 'attention', kind: 'card', label: 'Attention', size: 'L', height: 1,
    data: { title: 'FRESH-P2' },
  }]);
  await pSecondScope;
  assert.equal(ctrl.state.answers.get('0')?.data?.title, 'FRESH-P2');

  // Now resolve the STALE earlier requests ('watch-alpha-p1' and 'ALL') AFTER:
  resolvers[1].resolve([{
    key: '0', plugin: 'alpha-staffing', pluginName: 'Alpha', widget: 'attention', kind: 'card', label: 'Attention', size: 'L', height: 1,
    data: { title: 'STALE-P1' },
  }]);
  resolvers[0].resolve([{
    key: '0', plugin: 'alpha-staffing', pluginName: 'Alpha', widget: 'attention', kind: 'card', label: 'Attention', size: 'L', height: 1,
    data: { title: 'STALE-ALL' },
  }]);
  await Promise.all([pOpen, pFirstScope]);

  // Active state MUST still hold FRESH-P2, never overwritten by stale replies!
  assert.equal(ctrl.state.activeScope, 'watch-alpha-p2');
  assert.equal(ctrl.state.answers.get('0')?.data?.title, 'FRESH-P2');
});

test('board_invalidates_previous_scope_answers_before_render_and_on_error_and_marks_unscoped_tiles', async () => {
  const renderedSnapshots = [];
  let failNext = false;
  const mixedPlugins = [
    {
      id: 'suite-board',
      namespace: 'acme',
      name: 'Suite Board',
      enabled: true,
      widgets: [
        {
          id: 'scoped-card',
          label: 'Scoped card',
          kind: 'card',
          sizes: ['M'],
          params: [{ key: 'thread', label: 'Project', type: 'thread' }],
        },
        {
          id: 'overall-card',
          label: 'Overall card',
          kind: 'card',
          sizes: ['M'],
          params: [],
        },
        {
          id: 'page-tile',
          label: 'Custom page',
          kind: 'page',
          sizes: ['L'],
          params: [{ key: 'thread', label: 'Project', type: 'thread' }],
        },
      ],
      dashboards: [{
        id: 'main',
        name: 'Overview',
        kind: 'client',
        items: [
          { widget: 'scoped-card', size: 'M' },
          { widget: 'overall-card', size: 'M' },
          { widget: 'page-tile', size: 'L', row: true },
        ],
      }],
    },
  ];

  // T-18: when package id ('suite-board') != marketplace namespace ('acme') and no separate hub
  // plugin owns <ns>.watch, watched projects in 'acme' remain selectable even if suite-board
  // registers its own thread.profile!
  assert.equal(
    boardUsesOwnThreadProfile(
      mixedPlugins[0],
      [{ id: 'watch-acme-prj-1', code: 'PRJ-1', namespace: 'acme' }],
      [{ plugin: 'suite-board', id: 'prof', label: 'Suite' }],
      mixedPlugins,
    ),
    false,
  );
  // Conversely, when a separate hub plugin ('acme') owns the marketplace namespace alongside a
  // secondary plugin ('acme-crm') with its own private thread.profile, watch-acme-* stays hidden!
  assert.equal(
    boardUsesOwnThreadProfile(
      { id: 'acme-crm', namespace: 'acme' },
      [{ id: 'watch-acme-prj-1', code: 'PRJ-1', namespace: 'acme' }],
      [{ plugin: 'acme', id: 'hub', label: 'Hub' }, { plugin: 'acme-crm', id: 'crm', label: 'CRM' }],
      [{ id: 'acme', namespace: 'acme', enabled: true }, { id: 'acme-crm', namespace: 'acme', enabled: true }],
    ),
    true,
  );

  const modals = [];
  const deleted = [];
  const ctrl = createPluginBoardController({
    getInstalled: () => mixedPlugins,
    getThreadProfiles: () => [{ plugin: 'suite-board', id: 'prof', label: 'Suite' }],
    request: async (op, data) => {
      if (op === 'scopes_list') {
        return {
          auto: [{ id: 'watch-acme-prj-1', code: 'PRJ-1', namespace: 'acme' }],
          custom: [{ id: 'scope-q4-111', name: 'Q4 Scope' }],
        };
      }
      if (op === 'scope_delete') {
        deleted.push(data.id);
        return { deleted: true };
      }
      if (op === 'ask_widgets') {
        if (failNext) throw new Error('network down');
        const scope = data.items[0]?.params?.thread || 'ALL';
        return [
          { key: '0', plugin: 'suite-board', pluginName: 'Suite', widget: 'scoped-card', kind: 'card', label: 'Scoped card', size: 'M', height: 1, data: { title: `DATA-${scope}` } },
          { key: '1', plugin: 'suite-board', pluginName: 'Suite', widget: 'overall-card', kind: 'card', label: 'Overall card', size: 'M', height: 1, data: { title: 'OVERALL' }, unscoped: true },
          { key: '2', plugin: 'suite-board', pluginName: 'Suite', widget: 'page-tile', kind: 'page', label: 'Custom page', size: 'L', height: 1, data: {} },
        ];
      }
      return null;
    },
    callPlugin: async () => ({}),
    drawWidget: async (_pid, _wid, _data, size) => `Drawn at ${size}`,
    canDrawWidget: () => true,
    render: async () => {
      renderedSnapshots.push(renderPluginBoard({
        installed: mixedPlugins,
        pluginId: ctrl.state.pluginId,
        dashboardId: ctrl.state.dashboardId,
        scopes: ctrl.state.scopes,
        activeScope: ctrl.state.activeScope,
        answers: ctrl.state.answers,
        loading: ctrl.state.loading,
        error: ctrl.state.error,
        drawn: ctrl.state.drawn,
        threadProfiles: [{ plugin: 'suite-board', id: 'prof', label: 'Suite' }],
      }));
    },
    openModal: m => modals.push(m),
    toast: () => {},
  });

  await ctrl.open('suite-board', 'main');
  await new Promise(r => setTimeout(r, 15));
  // T-13: page widget is drawn at its own tile size ('L') without Today ever having drawn it!
  assert.match(renderedSnapshots.at(-1), /Drawn at L/);
  // Under 'All', no 'All scopes' badge is shown.
  assert.doesNotMatch(renderedSnapshots.at(-1), /All scopes/);

  // Switch to PRJ-1: immediate pre-request render MUST NOT show DATA-ALL under PRJ-1!
  const beforeSwitchIdx = renderedSnapshots.length;
  await ctrl.handle('board-scope-pick', { dataset: { scope: 'watch-acme-prj-1' } });
  const loadingHtml = renderedSnapshots[beforeSwitchIdx];
  assert.doesNotMatch(loadingHtml, /DATA-ALL/, 'stale scope data must be cleared before rendering new scope');
  assert.match(loadingHtml, /Loading…/);
  const scopedHtml = renderedSnapshots.at(-1);
  assert.match(scopedHtml, /DATA-watch-acme-prj-1/);
  // IC-2: unscoped tile displays 'All scopes' badge when a scope filter is active.
  assert.match(scopedHtml, /All scopes/);

  // T-5 error path: if switching to Q4 Scope fails ask_widgets, PRJ-1 figures are NOT left on screen!
  failNext = true;
  await ctrl.handle('board-scope-pick', { dataset: { scope: 'scope-q4-111' } });
  const errHtml = renderedSnapshots.at(-1);
  assert.doesNotMatch(errHtml, /DATA-watch-acme-prj-1/, 'failed refresh must not keep previous scope figures');
  assert.match(errHtml, /network down/);

  // T-6: deleting a scope opens a guarded confirmation modal instead of deleting immediately!
  failNext = false;
  await ctrl.handle('board-scope-delete', { dataset: { scopeId: 'scope-q4-111', scopeName: 'Q4 Scope' } });
  assert.equal(deleted.length, 0, 'scope must not be deleted before modal confirmation');
  assert.equal(modals.length, 1);
  assert.equal(modals[0].guard, true);
  assert.equal(modals[0].variant, 'danger');
  assert.match(modals[0].title, /Q4 Scope/);
  await modals[0].onSubmit();
  assert.deepEqual(deleted, ['scope-q4-111']);

  // R2-6 & R2-7: watched projects from an unrelated marketplace ('other') are hidden, and
  // refreshing when a plugin lacks an optional `refresh` command (`code: 'not_found'`) succeeds
  // without warning!
  const toasts = [];
  const ctrl2 = createPluginBoardController({
    getInstalled: () => mixedPlugins,
    request: async op => {
      if (op === 'scopes_list') {
        return {
          auto: [
            { id: 'watch-acme-prj-1-aaa111', code: 'PRJ-1', namespace: 'acme' },
            { id: 'watch-other-ext-9-bbb222', code: 'EXT-9', namespace: 'other' },
          ],
          custom: [],
        };
      }
      if (op === 'ask_widgets') return [];
      return null;
    },
    callPlugin: async () => {
      throw Object.assign(new Error('no command “refresh”'), { code: 'not_found' });
    },
    render: async () => {},
    openModal: () => {},
    toast: (msg, tone) => toasts.push({ msg, tone }),
  });
  ctrl2.state.activeScope = 'watch-other-ext-9-bbb222';
  await ctrl2.open('suite-board', 'main');
  assert.equal(ctrl2.state.activeScope, '', 'unresolvable foreign watch scope resets to All');
  const filteredHtml = renderPluginBoard({
    installed: mixedPlugins,
    pluginId: 'suite-board',
    dashboardId: 'main',
    scopes: ctrl2.state.scopes,
    activeScope: '',
    answers: new Map(),
  });
  assert.match(filteredHtml, /PRJ-1/);
  assert.doesNotMatch(filteredHtml, /EXT-9/);

  await ctrl2.handle('board-refresh', { dataset: {} });
  assert.deepEqual(toasts, [{ msg: 'Dashboard refreshed.', tone: 'success' }]);
});
