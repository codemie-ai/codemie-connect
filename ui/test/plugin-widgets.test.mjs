import test from 'node:test';
import assert from 'node:assert/strict';
import {
  renderWidgetBody,
  renderParamControls,
  safeExternalUrl,
} from '../workspace/plugin-widgets.js';

const HOSTILE = '<img src=x onerror="alert(1)">';

function escaped(html) {
  return !html.includes('<img') && !html.includes('onerror="alert');
}

test('donut_chart_renders_svg_ring_center_label_and_folds_small_slices_into_other', () => {
  const html = renderWidgetBody('chart', {
    type: 'donut',
    center: { value: 8, label: 'to staff' },
    points: [
      { label: 'No candidate', value: 40 },
      { label: 'Candidate proposed', value: 30 },
      { label: 'Covered, pending', value: 15 },
      { label: 'On hold', value: 10 },
      { label: 'Tiny A', value: 2 },
      { label: 'Tiny B', value: 2 },
      { label: 'Past sixth', value: 1 },
    ],
  }, { size: 'M', height: 1 });

  assert.match(html, /class="ws-pw-donut-wrap"/);
  assert.match(html, /<svg[^>]*class="ws-pw-donut-svg"/);
  assert.match(html, />8</);
  assert.match(html, />to staff</);
  assert.match(html, /No candidate/);
  assert.match(html, /Candidate proposed/);
  // Slices < 3% (2/100 = 2%, 1/100 = 1%) and > 6th are folded into Other (5 total).
  assert.doesNotMatch(html, /Tiny A/);
  assert.doesNotMatch(html, /Past sixth/);
  assert.match(html, /Other/);

  // All zero -> "Nothing to show yet."
  const empty = renderWidgetBody('chart', {
    type: 'donut',
    points: [{ label: 'Zero', value: 0 }],
  });
  assert.match(empty, /Nothing to show yet/);
});

test('stacked_bars_and_upright_bars_render_series_tones_percent_and_headline_delta', () => {
  const stacked = renderWidgetBody('chart', {
    type: 'stacked-bars',
    percent: true,
    unit: '%',
    headline: {
      value: '8 positions',
      label: 'across 4 projects',
      change: { by: -2, than: 'last week', good: true },
    },
    series: [
      { key: 'crit', label: 'Critical', tone: 'bad' },
      { key: 'high', label: 'High', tone: 'warn' },
      { key: 'norm', label: 'Normal', tone: 'muted' },
    ],
    points: [
      { label: 'PRJ-ALPHA', values: { crit: 3, high: 0, norm: 0 } },
      { label: 'PRJ-BETA', values: { crit: 1, high: 1, norm: 2 } },
    ],
    note: 'Updated hourly',
  }, { size: 'M', height: 1 });

  assert.match(stacked, /8 positions/);
  assert.match(stacked, /↓\s*2%/);
  assert.match(stacked, /vs last week/);
  assert.match(stacked, /ws-pw-tone-good/);
  assert.match(stacked, /PRJ-ALPHA/);
  assert.match(stacked, /PRJ-BETA/);
  assert.match(stacked, /ws-pw-seg/);
  assert.match(stacked, /Critical/);
  assert.match(stacked, /Updated hourly/);

  const upright = renderWidgetBody('chart', {
    type: 'bar',
    unit: 'h',
    points: [
      { label: 'Mon', value: 8 },
      { label: 'Tue', value: -2 },
      { label: 'Wed', value: 6 },
    ],
  }, { size: 'M', height: 1 });
  assert.match(upright, /ws-pw-vbars/);
  assert.match(upright, /Mon/);
  assert.match(upright, /Tue/);
});

test('line_area_and_funnel_charts_render_svg_and_stages', () => {
  const area = renderWidgetBody('chart', {
    type: 'area',
    unit: 'M',
    series: [
      { key: 'open', label: 'Open', tone: 'good' },
      { key: 'won', label: 'Won' },
    ],
    points: [
      { label: 'W1', values: { open: 10, won: 2 } },
      { label: 'W2', values: { open: 14, won: 5 } },
      { label: 'W3', values: { open: 12, won: 7 } },
    ],
  }, { size: 'L', height: 1 });
  assert.match(area, /<svg[^>]*class="ws-pw-line-svg"/);
  assert.match(area, /<path/);
  assert.match(area, /Open/);
  assert.match(area, /Won/);

  const funnel = renderWidgetBody('chart', {
    type: 'funnel',
    points: [
      { label: 'Lead', value: 100 },
      { label: 'Qualified', value: 60 },
      { label: 'Proposal', value: 30 },
    ],
  }, { size: 'M', height: 1 });
  assert.match(funnel, /ws-pw-funnel/);
  assert.match(funnel, /Lead/);
  assert.match(funnel, /60%/);
  assert.match(funnel, /50%/);

  const stats = renderWidgetBody('stats', {
    items: [
      { label: 'Velocity', value: '42', tone: 'good', trend: [30, 35, 38, 42], link: 'https://example.com/metrics' },
    ],
  }, { size: 'M', pluginId: 'demo' });
  assert.match(stats, /ws-pw-spark-svg/);
  assert.match(stats, /data-action="plugin-open-link"/);
  assert.match(stats, /https:\/\/example\.com\/metrics/);
});

test('grouped_table_hides_m_columns_renders_pills_spark_heat_mix_total_and_expands_details_and_more', () => {
  const tableData = {
    columns: [
      { key: 'urgency', label: 'Urgency', kind: 'pill' },
      { key: 'position', label: 'Position' },
      { key: 'trend', label: 'Trend', kind: 'spark' },
      { key: 'w1', label: 'W1', kind: 'heat', group: 'Weeks' },
      { key: 'w2', label: 'W2', kind: 'heat', group: 'Weeks' },
      { key: 'split', label: 'Mix', kind: 'mix', series: [{ key: 'a', label: 'Billable', tone: 'good' }, { key: 'b', label: 'Bench', tone: 'warn' }] },
      { key: 'extra', label: 'Why', hide: 'M' },
    ],
    groups: [
      { id: 'g1', label: 'GROUP-ONE' },
      { id: 'g2', label: 'GROUP-TWO' },
    ],
    rows: Array.from({ length: 10 }, (_, idx) => ({
      id: `r${idx + 1}`,
      group: idx < 6 ? 'g1' : 'g2',
      link: idx === 0 ? 'https://example.com/pos/1' : undefined,
      cells: {
        urgency: { text: 'Critical', tone: 'bad' },
        position: `Engineer ${idx + 1}`,
        trend: { values: [1, 3, 2, 5], text: '+4' },
        w1: idx === 0 ? 0 : 4,
        w2: 8,
        split: { parts: [{ key: 'a', value: 3 }, { key: 'b', value: 1 }], text: '75%' },
        extra: `Reason ${idx + 1}`,
      },
      detail: idx === 0 ? [{ text: 'Candidate Jane', sub: 'Proposed yesterday' }] : undefined,
    })),
    total: {
      label: 'Total',
      cells: { w1: 36, w2: 80 },
    },
    note: '9 open',
  };

  // At size M: `hide: 'M'` column ('Why') is hidden, and first 8 rows render with "+2 more".
  const atM = renderWidgetBody('table', tableData, {
    size: 'M',
    height: 1,
    pluginId: 'demo',
    widgetKey: 'w-table',
    expandedRows: new Set(),
    showAll: false,
  });
  assert.doesNotMatch(atM, /<th>Why<\/th>/);
  assert.match(atM, /GROUP-ONE/);
  assert.match(atM, /ws-pw-pill-bad[^>]*>Critical</);
  assert.match(atM, /data-action="plugin-open-link"[^>]*data-url="https:\/\/example\.com\/pos\/1"/);
  assert.match(atM, /ws-pw-spark-svg/);
  assert.match(atM, /ws-pw-heat/);
  assert.match(atM, /ws-pw-mix/);
  assert.match(atM, /Billable/);
  assert.match(atM, /data-action="pw-row-toggle"/);
  assert.doesNotMatch(atM, /Candidate Jane/);
  assert.match(atM, /data-action="pw-more"[^>]*>\+2 more</);
  // Total row is always rendered even when folded!
  assert.match(atM, /<tfoot[\s\S]*Total[\s\S]*80/);

  // At size L with r1 expanded and showAll: true: 'Why' column appears, detail row appears, and 'Show less' appears.
  const atL = renderWidgetBody('table', tableData, {
    size: 'L',
    height: 1,
    pluginId: 'demo',
    widgetKey: 'w-table',
    expandedRows: new Set(['r1']),
    showAll: true,
  });
  assert.match(atL, /<th[^>]*>Why<\/th>/);
  assert.match(atL, /Candidate Jane/);
  assert.match(atL, /Proposed yesterday/);
  assert.match(atL, /Engineer 10/);
  assert.match(atL, /Show less/);
});

test('widget_renderer_escapes_every_chart_and_table_surface_and_rejects_bad_links', () => {
  assert.equal(safeExternalUrl('https://example.com/ok?a=1'), 'https://example.com/ok?a=1');
  assert.equal(safeExternalUrl('javascript:alert(1)'), null);
  assert.equal(safeExternalUrl('http://example.com/plain'), null);
  assert.equal(safeExternalUrl('https://user:secret@example.com/'), null);

  const chart = renderWidgetBody('chart', {
    type: 'donut',
    center: { value: HOSTILE, label: HOSTILE },
    headline: { value: HOSTILE, label: HOSTILE, change: { by: 3, than: HOSTILE } },
    points: [{ label: HOSTILE, value: 10 }],
    note: HOSTILE,
  }, { size: 'L' });
  assert.ok(escaped(chart), chart);

  const table = renderWidgetBody('table', {
    columns: [{ key: 'c1', label: HOSTILE, group: HOSTILE }, { key: 'c2', label: HOSTILE, kind: 'pill' }],
    groups: [{ id: 'g', label: HOSTILE }],
    rows: [{
      id: HOSTILE,
      group: 'g',
      link: 'javascript:alert(1)',
      cells: { c1: HOSTILE, c2: { text: HOSTILE, tone: 'bad' } },
      detail: [{ text: HOSTILE, sub: HOSTILE }],
    }],
    total: { label: HOSTILE, cells: { c1: HOSTILE } },
    note: HOSTILE,
  }, { size: 'L', pluginId: 'demo', widgetKey: 'k', expandedRows: new Set([HOSTILE]) });
  assert.ok(escaped(table), table);
  assert.doesNotMatch(table, /javascript:/);
  assert.doesNotMatch(table, /data-action="plugin-open-link"/);

  const controls = renderParamControls([
    { key: 'urgency', label: HOSTILE, type: 'choice', options: ['all', HOSTILE], default: 'all' },
    { key: 'mine', label: HOSTILE, type: 'bool', default: false },
    { key: 'thread', label: 'Project', type: 'thread' },
  ], { urgency: 'all', mine: true }, 'tile-1');
  assert.ok(escaped(controls), controls);
  assert.match(controls, /data-param-key="urgency"/);
  assert.match(controls, /data-param-key="mine"/);
  assert.doesNotMatch(controls, /data-param-key="thread"/);
});

test('empty_charts_preserve_note_and_upright_multi_series_bar_renders_side_by_side_groups', () => {
  for (const type of ['donut', 'bars', 'bar', 'line', 'funnel']) {
    const emptyHtml = renderWidgetBody('chart', {
      type,
      points: [],
      note: 'Link a project in Configure scope.',
    }, { size: 'M' });
    assert.match(emptyHtml, /Nothing to show yet\./);
    assert.match(emptyHtml, /Link a project in Configure scope\./, `missing note on empty ${type}`);
  }

  const groupedBar = renderWidgetBody('chart', {
    type: 'bar',
    series: [{ key: 'open', label: 'Open' }, { key: 'closed', label: 'Closed' }],
    points: [{ label: 'W1', values: { open: 4, closed: -2 } }],
  }, { size: 'M' });
  assert.match(groupedBar, /ws-pw-vgroup/);
  assert.doesNotMatch(groupedBar, /ws-pw-vstack/);

  // Duplicate mix series keys across columns are deduplicated in the table legend, and null series entries or Object.prototype tones never throw or leak native functions.
  const mixTable = renderWidgetBody('table', {
    columns: [
      { key: 'm1', label: 'Mix 1', kind: 'mix', series: [null, { key: 'a', label: 'Alpha', tone: 'constructor' }] },
      { key: 'm2', label: 'Mix 2', kind: 'mix', series: [{ key: 'a', label: 'Alpha' }] },
    ],
    rows: [{ id: 'r1', cells: { m1: { parts: [{ key: 'a', value: 2, tone: 'toString' }] }, m2: { parts: [{ key: 'a', value: 3 }] } } }],
  }, { size: 'L' });
  assert.equal((mixTable.match(/Alpha/g) || []).length, 3, '2 title attrs + 1 deduplicated legend item');
  assert.doesNotMatch(mixTable, /native code|function Object/);
});

test('horizontal_bars_keep_signed_values_and_values_map_totals_and_today_stats_keep_six_items', () => {
  // T-7: seriesless horizontal bars keep signed scalar values and sum values maps.
  const bars = renderWidgetBody('chart', {
    type: 'bars',
    unit: '%',
    points: [
      { label: 'Growth', value: 12 },
      { label: 'Decline', value: -6 },
      { label: 'MapSum', values: { a: 4, b: -9 } },
    ],
  }, { size: 'M', height: 1 });
  assert.match(bars, /12%/);
  assert.match(bars, /-6%/);
  assert.match(bars, /-5%/);
  assert.match(bars, /width:50\.0%/);

  // T-22: Today medium stats card still displays all 6 metrics, while dashboard M offers +N more.
  const sixStats = {
    items: Array.from({ length: 6 }, (_, i) => ({ label: `Metric ${i + 1}`, value: String(i + 1) })),
  };
  const todayStats = renderWidgetBody('stats', sixStats, { size: 'M', surface: 'today' });
  assert.match(todayStats, /Metric 5/);
  assert.match(todayStats, /Metric 6/);

  const boardStats = renderWidgetBody('stats', sixStats, { size: 'M', widgetKey: 'board:p:d:0' });
  assert.doesNotMatch(boardStats, /Metric 5/);
  assert.match(boardStats, /data-action="pw-more"[^>]*>\+2 more</);

  const expandedBoardStats = renderWidgetBody('stats', sixStats, { size: 'M', widgetKey: 'board:p:d:0', showAll: true });
  assert.match(expandedBoardStats, /Metric 6/);
  assert.match(expandedBoardStats, /Show less/);

  // R2-8: Today medium bar charts retain all 12 periods without resizing.
  const twelvePts = {
    type: 'bars',
    points: Array.from({ length: 12 }, (_, i) => ({ label: `M${i + 1}`, value: i + 1 })),
  };
  const todayBars12 = renderWidgetBody('chart', twelvePts, { size: 'M', surface: 'today' });
  assert.match(todayBars12, /M1</);
  assert.match(todayBars12, /M12</);
});
