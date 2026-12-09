// Pure Echo-parity widget renderer (`plugin-api.md` § Widgets, § Scorecard tables, § Charts).
// Shared by Today (`today-plugins.js`) and plugin dashboards (`view-plugin-board.js`).
// Pure ES module: `node:test` imports it directly; every untrusted string passes through `e(...)`.
import { escapeHtml as e } from './store.js';

export const PALETTE = [
  'var(--ws-chart-1, #A855F7)',
  'var(--ws-chart-2, #EC4899)',
  'var(--ws-chart-3, #3B82F6)',
  'var(--ws-chart-4, #F59E0B)',
  'var(--ws-chart-5, #10B981)',
  'var(--ws-chart-6, #64748B)',
];

const TONE_COLOR = Object.freeze({
  __proto__: null,
  good: 'var(--ws-green)',
  warn: 'var(--ws-amber)',
  bad: 'var(--ws-red)',
  muted: 'var(--ws-faint)',
});

export const cut = (v, max) => {
  const t = typeof v === 'number' ? String(v) : typeof v === 'string' ? v : '';
  return t.length > max ? `${t.slice(0, max - 1)}…` : t;
};

const toneClass = t => (['good', 'warn', 'bad', 'muted'].includes(t) ? ` ws-pw-${t} ws-pw-tone-${t}` : '');

function fmtNum(n) {
  if (!Number.isFinite(n)) return '0';
  if (Math.abs(n) >= 100 || Number.isInteger(n)) return String(Math.round(n * 100) / 100);
  return String(Number(n.toFixed(2)));
}

/** Validates that a plugin link is `https://` with a non-empty host and no embedded credentials. */
export function safeExternalUrl(raw) {
  if (typeof raw !== 'string' || !raw || raw.length > 2000) return null;
  try {
    const u = new URL(raw);
    if (u.protocol !== 'https:' || !u.hostname || u.username || u.password) return null;
    return u.toString();
  } catch {
    return null;
  }
}

export function safeUrlHost(raw) {
  const safe = safeExternalUrl(raw);
  if (!safe) return '';
  try { return new URL(safe).hostname; } catch { return ''; }
}

function seriesColor(s, idx) {
  if (s?.tone && TONE_COLOR[s.tone]) return TONE_COLOR[s.tone];
  return PALETTE[idx % PALETTE.length];
}

function normalizeSeries(d) {
  if (Array.isArray(d.series) && d.series.length) {
    return d.series.slice(0, 6).filter(s => s && typeof s.key === 'string').map((s, i) => ({
      key: s.key,
      label: cut(s.label ?? s.key, 40),
      tone: s.tone,
      color: seriesColor(s, i),
    }));
  }
  return null;
}

function renderHeadline(headline, unitStr, size) {
  if (!headline || typeof headline !== 'object') return '';
  const val = cut(headline.value, 24);
  const label = headline.label ? cut(headline.label, 60) : '';
  let delta = '';
  const ch = headline.change;
  if (ch && typeof ch === 'object' && Number.isFinite(ch.by) && Math.abs(ch.by) <= 1e15) {
    const arrow = ch.by > 0 ? '↑' : ch.by < 0 ? '↓' : '→';
    const mag = fmtNum(Math.abs(ch.by));
    const changeTone = ch.good === true ? ' ws-pw-tone-good' : ch.good === false ? ' ws-pw-tone-bad' : '';
    const than = ch.than && size !== 'S' ? ` <small class="ws-pw-than">vs ${e(cut(ch.than, 40))}</small>` : '';
    delta = `<span class="ws-pw-delta${changeTone}">${arrow} ${e(mag)}${e(unitStr)}${than}</span>`;
  }
  return `<div class="ws-pw-headline"><div class="ws-pw-headline-main"><strong>${e(val)}</strong>${delta}</div>${label ? `<span class="ws-pw-headline-sub">${e(label)}</span>` : ''}</div>`;
}

function renderLegend(series) {
  if (!series || series.length < 1) return '';
  return `<div class="ws-pw-legend">${series.map(s => `<span class="ws-pw-legend-item"><i style="background:${s.color}"></i>${e(s.label)}</span>`).join('')}</div>`;
}

function renderNote(note, size) {
  if (!note || size === 'S') return '';
  return `<p class="ws-pw-note ws-muted ws-hint">${e(cut(note, 200))}</p>`;
}

function renderSparkSvg(values, color = 'var(--ws-accent)', width = 64, height = 20) {
  const nums = (Array.isArray(values) ? values : []).filter(n => typeof n === 'number' && Number.isFinite(n)).slice(-30);
  if (nums.length < 2) return '';
  const min = Math.min(...nums);
  const max = Math.max(...nums);
  const span = max - min || 1;
  const padX = 3;
  const padY = 3;
  const innerW = width - padX * 2;
  const innerH = height - padY * 2;
  const pts = nums.map((v, i) => {
    const x = padX + (i / (nums.length - 1)) * innerW;
    const y = padY + innerH - ((v - min) / span) * innerH;
    return [Number(x.toFixed(1)), Number(y.toFixed(1))];
  });
  const poly = pts.map(([x, y]) => `${x},${y}`).join(' ');
  const [lx, ly] = pts[pts.length - 1];
  return `<svg class="ws-pw-spark-svg" viewBox="0 0 ${width} ${height}" width="${width}" height="${height}" aria-hidden="true"><polyline fill="none" stroke="${color}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" points="${poly}"/><circle cx="${lx}" cy="${ly}" r="2.2" fill="${color}"/></svg>`;
}

// ------------------------------------------------------------------ stat / stats / list / status / card

function statBody(d, { size = 'M' } = {}) {
  const p = d.progress && Number.isFinite(d.progress.used) && Number.isFinite(d.progress.of) && d.progress.of > 0
    ? `<div class="ws-pw-bar"><span style="width:${Math.min(100, Math.max(0, (d.progress.used / d.progress.of) * 100)).toFixed(1)}%"></span></div>` : '';
  const note = size !== 'S' && d.note ? `<p class="ws-muted">${e(cut(d.note, 200))}</p>` : '';
  return `<div class="ws-pw-stat${toneClass(d.tone)}"><strong>${e(cut(d.value, 24))}${d.unit ? `<small>${e(cut(d.unit, 12))}</small>` : ''}</strong>${d.label ? `<span>${e(cut(d.label, 80))}</span>` : ''}${p}${note}</div>`;
}

function statsBody(d, { size = 'M', pluginId = '', surface = '', widgetKey = '', showAll = false } = {}) {
  const rawItems = (Array.isArray(d.items) ? d.items : []).slice(0, 24);
  if (!rawItems.length) return `<p class="ws-muted ws-hint">Nothing here yet.</p>`;
  const maxItems = size === 'S' ? 2 : (size === 'L' || surface === 'today') ? 6 : 4;
  const items = showAll ? rawItems : rawItems.slice(0, maxItems);
  const hiddenCount = rawItems.length - maxItems;
  const moreBtn = hiddenCount > 0
    ? (widgetKey
      ? `<button type="button" class="ws-pw-more-btn" data-action="pw-more" data-widget-key="${e(widgetKey)}">${showAll ? 'Show less' : `+${hiddenCount} more`}</button>`
      : `<p class="ws-muted ws-hint">+${hiddenCount} more</p>`)
    : '';
  return `<div class="ws-pw-stats">${items.map(x => {
    const tColor = TONE_COLOR[x?.tone] || 'var(--ws-accent)';
    const spark = renderSparkSvg(x?.trend, tColor, 76, 22);
    const url = safeExternalUrl(x?.link);
    const labelHtml = url && pluginId
      ? `<button type="button" class="ws-pw-link ws-pw-stat-link" data-action="plugin-open-link" data-plugin-id="${e(pluginId)}" data-url="${e(url)}" title="${e(safeUrlHost(url))}">${e(cut(x?.label, 120))}</button>`
      : `<span>${e(cut(x?.label, 120))}</span>`;
    return `<div class="ws-pw-cell${toneClass(x?.tone)}"><strong>${e(cut(x?.value, 24))}</strong>${labelHtml}${spark}</div>`;
  }).join('')}</div>${moreBtn}`;
}

function listBody(d, { size = 'M', height = 1, widgetKey = '', showAll = false } = {}) {
  const items = (Array.isArray(d.items) ? d.items : []).slice(0, 100);
  if (!items.length) return `<p class="ws-muted ws-hint">${e(cut(d.empty || 'Nothing here yet.', 200))}</p>`;
  const base = size === 'S' ? 3 : size === 'L' ? 10 : 5;
  const limit = base * (height === 2 ? 2 : 1);
  const shown = showAll ? items : items.slice(0, limit);
  const hiddenCount = items.length - limit;
  const moreBtn = hiddenCount > 0
    ? (widgetKey
      ? `<button type="button" class="ws-pw-more-btn" data-action="pw-more" data-widget-key="${e(widgetKey)}">${showAll ? 'Show less' : `+${hiddenCount} more`}</button>`
      : `<p class="ws-muted ws-hint">+${hiddenCount} more</p>`)
    : '';
  return `<ul class="ws-pw-list">${shown.map(x => `<li><strong>${e(cut(x?.title, 200))}</strong>${x?.sub ? `<span>${e(cut(x.sub, 200))}</span>` : ''}</li>`).join('')}</ul>${moreBtn}`;
}

function statusBody(d) {
  const state = ['ok', 'warn', 'bad'].includes(d.state) ? d.state : 'warn';
  return `<div class="ws-pw-status ws-pw-${state}"><span class="ws-pw-dot" aria-hidden="true"></span><div><strong>${e(cut(d.title, 80))}</strong>${d.text ? `<p>${e(cut(d.text, 300))}</p>` : ''}</div></div>`;
}

function cardBody(d) {
  return `<div class="ws-pw-card">${d.title ? `<strong>${e(cut(d.title, 120))}</strong>` : ''}${d.text ? `<p>${e(cut(d.text, 2000))}</p>` : ''}</div>`;
}

// ------------------------------------------------------------------ charts

function donutChart(d, head, unitStr, size) {
  const raw = (Array.isArray(d.points) ? d.points : [])
    .map(p => ({ label: cut(p?.label, 40), value: Number(p?.value) }))
    .filter(p => Number.isFinite(p.value) && p.value > 0);
  const total = raw.reduce((s, p) => s + p.value, 0);
  if (!total || !Number.isFinite(total)) return `${head}<p class="ws-muted ws-hint">Nothing to show yet.</p>${renderNote(d.note, size)}`;

  // Keep up to 6 slices >= 3% in given order; fold <3% and past 6th into Other.
  const kept = [];
  let otherVal = 0;
  for (const p of raw) {
    if (kept.length < 6 && p.value / total >= 0.03) {
      kept.push(p);
    } else {
      otherVal += p.value;
    }
  }
  const slices = kept.map((p, i) => ({ ...p, color: PALETTE[i % PALETTE.length] }));
  if (otherVal > 0) {
    slices.push({ label: 'Other', value: otherVal, color: 'var(--ws-faint)' });
  }

  const isDonut = d.type === 'donut';
  const r = 46;
  const cx = 60;
  const cy = 60;
  const circ = 2 * Math.PI * r;
  let offset = 0;
  const rings = isDonut
    ? slices.map(s => {
      const len = (s.value / total) * circ;
      const gap = slices.length > 1 ? Math.min(2, len * 0.15) : 0;
      const draw = Math.max(0, len - gap);
      const seg = `<circle cx="${cx}" cy="${cy}" r="${r}" fill="none" stroke="${s.color}" stroke-width="15" stroke-dasharray="${draw.toFixed(2)} ${(circ - draw).toFixed(2)}" stroke-dashoffset="${(-offset).toFixed(2)}" transform="rotate(-90 ${cx} ${cy})"><title>${e(s.label)}: ${e(fmtNum(s.value))}${e(unitStr)}</title></circle>`;
      offset += len;
      return seg;
    }).join('')
    : (() => {
      let a0 = -Math.PI / 2;
      return slices.map(s => {
        const angle = (s.value / total) * Math.PI * 2;
        if (angle >= Math.PI * 2 - 1e-4) {
          return `<circle cx="${cx}" cy="${cy}" r="52" fill="${s.color}"><title>${e(s.label)}: ${e(fmtNum(s.value))}${e(unitStr)}</title></circle>`;
        }
        const a1 = a0 + angle;
        const x0 = cx + 52 * Math.cos(a0);
        const y0 = cy + 52 * Math.sin(a0);
        const x1 = cx + 52 * Math.cos(a1);
        const y1 = cy + 52 * Math.sin(a1);
        const large = angle > Math.PI ? 1 : 0;
        a0 = a1;
        return `<path d="M ${cx} ${cy} L ${x0.toFixed(2)} ${y0.toFixed(2)} A 52 52 0 ${large} 1 ${x1.toFixed(2)} ${y1.toFixed(2)} Z" fill="${s.color}"><title>${e(s.label)}: ${e(fmtNum(s.value))}${e(unitStr)}</title></path>`;
      }).join('');
    })();

  const centerVal = isDonut && d.center && d.center.value !== undefined && d.center.value !== null
    ? cut(d.center.value, 12)
    : isDonut ? cut(fmtNum(total), 12) : '';
  const centerLbl = isDonut && d.center?.label ? cut(d.center.label, 24) : '';
  const centerOverlay = isDonut
    ? `<div class="ws-pw-donut-center"><strong>${e(centerVal)}</strong>${centerLbl ? `<span>${e(centerLbl)}</span>` : ''}</div>`
    : '';

  const maxSlice = Math.max(...slices.map(s => s.value), 1);
  const legendRows = slices.map(s => {
    const pct = ((s.value / maxSlice) * 100).toFixed(1);
    return `<div class="ws-pw-slice-row"><span class="ws-pw-slice-name"><i style="background:${s.color}"></i>${e(s.label)}</span><div class="ws-pw-bar"><span style="width:${pct}%;background:${s.color}"></span></div><strong class="ws-pw-slice-val">${e(fmtNum(s.value))}${e(unitStr)}</strong></div>`;
  }).join('');

  return `${head}<div class="ws-pw-donut-wrap"><div class="ws-pw-donut-ring"><svg class="ws-pw-donut-svg" viewBox="0 0 120 120" width="120" height="120" role="img" aria-label="${e(centerLbl || 'Chart')}">${rings}</svg>${centerOverlay}</div><div class="ws-pw-donut-legend">${legendRows}</div></div>${renderNote(d.note, size)}`;
}

function horizontalBarsChart(d, head, unitStr, size, height, surface = '') {
  const base = surface === 'today' ? 12 : (size === 'S' ? 4 : size === 'L' ? 12 : 6);
  const maxBars = base * (height === 2 ? 2 : 1);
  const pts = (Array.isArray(d.points) ? d.points : []).slice(-maxBars);
  if (!pts.length) return `${head}<p class="ws-muted ws-hint">Nothing to show yet.</p>${renderNote(d.note, size)}`;

  const series = normalizeSeries(d);
  const isStacked = d.type === 'stacked-bars';
  const asPct = isStacked && d.percent === true;

  if (!series) {
    const vals = pts.map(p => {
      if (p?.value !== undefined && p?.value !== null && p?.value !== '') {
        const n = Number(p.value);
        return Number.isFinite(n) ? n : 0;
      }
      if (p?.values && typeof p.values === 'object') {
        return Object.values(p.values).reduce((sum, x) => {
          const n = Number(x);
          return Number.isFinite(n) ? sum + n : sum;
        }, 0);
      }
      return 0;
    });
    const maxAbs = Math.max(1, ...vals.map(v => Math.abs(v)));
    const rows = pts.map((p, idx) => {
      const v = vals[idx];
      const pct = ((Math.abs(v) / maxAbs) * 100).toFixed(1);
      return `<div class="ws-pw-bar-row"><span class="ws-pw-bar-label" title="${e(cut(p?.label, 40))}">${e(cut(p?.label, 40))}</span><div class="ws-pw-bar"><span style="width:${pct}%"></span></div><small class="ws-pw-bar-val">${e(fmtNum(v))}${e(unitStr)}</small></div>`;
    }).join('');
    return `${head}<div class="ws-pw-bars">${rows}</div>${renderNote(d.note, size)}`;
  }

  const totals = pts.map(p => series.reduce((sum, s) => sum + Math.max(0, Number(p?.values?.[s.key]) || 0), 0));
  const maxRow = Math.max(1, ...totals, ...pts.flatMap(p => series.map(s => Math.max(0, Number(p?.values?.[s.key]) || 0))));

  const rows = pts.map((p, idx) => {
    const rowTotal = totals[idx];
    if (isStacked) {
      const denom = asPct ? (rowTotal || 1) : maxRow;
      const segs = series.map(s => {
        const v = Math.max(0, Number(p?.values?.[s.key]) || 0);
        if (v <= 0) return '';
        const w = ((v / denom) * 100).toFixed(2);
        return `<span class="ws-pw-seg" style="width:${w}%;background:${s.color}" title="${e(s.label)}: ${e(fmtNum(v))}${e(unitStr)}"></span>`;
      }).join('');
      const rightLabel = asPct ? '100%' : `${fmtNum(rowTotal)}${unitStr}`;
      return `<div class="ws-pw-bar-row"><span class="ws-pw-bar-label" title="${e(cut(p?.label, 40))}">${e(cut(p?.label, 40))}</span><div class="ws-pw-bar ws-pw-bar-stacked">${segs}</div><small class="ws-pw-bar-val">${e(rightLabel)}</small></div>`;
    }
    // Grouped horizontal bars
    const groupBars = series.map(s => {
      const v = Math.max(0, Number(p?.values?.[s.key]) || 0);
      const w = ((v / maxRow) * 100).toFixed(2);
      return `<div class="ws-pw-bar ws-pw-bar-thin"><span style="width:${w}%;background:${s.color}" title="${e(s.label)}: ${e(fmtNum(v))}${e(unitStr)}"></span></div>`;
    }).join('');
    return `<div class="ws-pw-bar-row"><span class="ws-pw-bar-label" title="${e(cut(p?.label, 40))}">${e(cut(p?.label, 40))}</span><div class="ws-pw-bar-group">${groupBars}</div><small class="ws-pw-bar-val">${e(fmtNum(rowTotal))}${e(unitStr)}</small></div>`;
  }).join('');

  return `${head}<div class="ws-pw-bars">${rows}</div>${renderLegend(series)}${renderNote(d.note, size)}`;
}

function uprightBarsChart(d, head, unitStr, size) {
  const pts = (Array.isArray(d.points) ? d.points : []).slice(-24);
  if (!pts.length) return `${head}<p class="ws-muted ws-hint">Nothing to show yet.</p>${renderNote(d.note, size)}`;
  const series = normalizeSeries(d);
  const isStacked = d.type === 'stacked';
  const asPct = isStacked && d.percent === true;
  const step = Math.max(1, Math.ceil(pts.length / (size === 'S' ? 4 : size === 'L' ? 12 : 6)));

  if (!series) {
    const vals = pts.map(p => Number(p?.value) || 0);
    const maxPos = Math.max(0, ...vals);
    const minNeg = Math.min(0, ...vals);
    const span = (maxPos - minNeg) || 1;
    const zeroPct = (maxPos / span) * 100;
    const cols = pts.map((p, i) => {
      const v = vals[i];
      const h = (Math.abs(v) / span) * 100;
      const top = v >= 0 ? zeroPct - h : zeroPct;
      const showLbl = i % step === 0 || i === pts.length - 1;
      const color = v < 0 ? 'var(--ws-red)' : 'var(--ws-accent)';
      return `<div class="ws-pw-vcol" title="${e(cut(p?.label, 40))}: ${e(fmtNum(v))}${e(unitStr)}"><div class="ws-pw-vtrack"><span class="ws-pw-vbar" style="top:${top.toFixed(1)}%;height:${Math.max(2, h).toFixed(1)}%;background:${color}"></span></div><small>${showLbl ? e(cut(p?.label, 12)) : ''}</small></div>`;
    }).join('');
    return `${head}<div class="ws-pw-vbars">${cols}</div>${renderNote(d.note, size)}`;
  }

  if (!isStacked) {
    const allVals = pts.flatMap(p => series.map(sr => Number(p?.values?.[sr.key]) || 0));
    const maxPos = Math.max(0, ...allVals);
    const minNeg = Math.min(0, ...allVals);
    const span = (maxPos - minNeg) || 1;
    const zeroPct = (maxPos / span) * 100;
    const cols = pts.map((p, i) => {
      const showLbl = i % step === 0 || i === pts.length - 1;
      const bars = series.map(sr => {
        const v = Number(p?.values?.[sr.key]) || 0;
        const h = (Math.abs(v) / span) * 100;
        const top = v >= 0 ? zeroPct - h : zeroPct;
        return `<div class="ws-pw-vtrack"><span class="ws-pw-vbar" style="top:${top.toFixed(1)}%;height:${Math.max(2, h).toFixed(1)}%;background:${sr.color}" title="${e(sr.label)}: ${e(fmtNum(v))}${e(unitStr)}"></span></div>`;
      }).join('');
      return `<div class="ws-pw-vcol"><div class="ws-pw-vgroup">${bars}</div><small>${showLbl ? e(cut(p?.label, 12)) : ''}</small></div>`;
    }).join('');
    return `${head}<div class="ws-pw-vbars">${cols}</div>${renderLegend(series)}${renderNote(d.note, size)}`;
  }

  const totals = pts.map(p => series.reduce((s, sr) => s + Math.max(0, Number(p?.values?.[sr.key]) || 0), 0));
  const maxTotal = Math.max(1, ...totals);
  const cols = pts.map((p, i) => {
    const showLbl = i % step === 0 || i === pts.length - 1;
    const denom = asPct ? (totals[i] || 1) : maxTotal;
    const segs = series.map(sr => {
      const v = Math.max(0, Number(p?.values?.[sr.key]) || 0);
      if (v <= 0) return '';
      const h = ((v / denom) * 100).toFixed(2);
      return `<span class="ws-pw-vseg" style="height:${h}%;background:${sr.color}" title="${e(sr.label)}: ${e(fmtNum(v))}${e(unitStr)}"></span>`;
    }).join('');
    return `<div class="ws-pw-vcol"><div class="ws-pw-vtrack ws-pw-vstack">${segs}</div><small>${showLbl ? e(cut(p?.label, 12)) : ''}</small></div>`;
  }).join('');

  return `${head}<div class="ws-pw-vbars">${cols}</div>${renderLegend(series)}${renderNote(d.note, size)}`;
}

function lineAreaChart(d, head, unitStr, size) {
  const pts = (Array.isArray(d.points) ? d.points : []).slice(-60);
  if (!pts.length) return `${head}<p class="ws-muted ws-hint">Nothing to show yet.</p>${renderNote(d.note, size)}`;
  const series = normalizeSeries(d) || [{ key: '__val', label: '', color: PALETTE[0] }];
  const allVals = [];
  for (const p of pts) {
    for (const s of series) {
      const v = s.key === '__val' ? Number(p?.value) : Number(p?.values?.[s.key]);
      allVals.push(Number.isFinite(v) ? (d.type === 'area' ? Math.max(0, v) : v) : 0);
    }
  }
  const min = Math.min(0, ...allVals);
  const max = Math.max(min + 1, ...allVals);
  const span = max - min || 1;

  const W = 360;
  const H = 128;
  const padL = 8;
  const padR = 8;
  const padT = 10;
  const padB = 22;
  const plotW = W - padL - padR;
  const plotH = H - padT - padB;
  const zeroY = padT + plotH - ((0 - min) / span) * plotH;

  const paths = series.map(s => {
    const coords = pts.map((p, i) => {
      const raw = s.key === '__val' ? Number(p?.value) : Number(p?.values?.[s.key]);
      const v = Number.isFinite(raw) ? (d.type === 'area' ? Math.max(0, raw) : raw) : 0;
      const x = pts.length === 1 ? padL + plotW / 2 : padL + (i / (pts.length - 1)) * plotW;
      const y = padT + plotH - ((v - min) / span) * plotH;
      return [Number(x.toFixed(1)), Number(y.toFixed(1))];
    });
    const lineD = coords.map(([x, y], i) => `${i === 0 ? 'M' : 'L'}${x} ${y}`).join(' ');
    const [lx, ly] = coords[coords.length - 1];
    const fillPath = d.type === 'area' && coords.length > 1
      ? `<path d="${lineD} L${coords[coords.length - 1][0]} ${zeroY.toFixed(1)} L${coords[0][0]} ${zeroY.toFixed(1)} Z" fill="${s.color}" fill-opacity="0.16"/>`
      : '';
    return `${fillPath}<path d="${lineD}" fill="none" stroke="${s.color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="${lx}" cy="${ly}" r="3" fill="${s.color}"/>`;
  }).join('');

  const firstLbl = e(cut(pts[0]?.label, 18));
  const lastLbl = pts.length > 1 ? e(cut(pts[pts.length - 1]?.label, 18)) : '';
  const svg = `<svg class="ws-pw-line-svg" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Trend chart"><line x1="${padL}" y1="${zeroY.toFixed(1)}" x2="${W - padR}" y2="${zeroY.toFixed(1)}" stroke="var(--ws-border)" stroke-width="1"/>${paths}<text x="${padL}" y="${H - 4}" fill="var(--ws-muted)" font-size="10">${firstLbl}</text>${lastLbl ? `<text x="${W - padR}" y="${H - 4}" fill="var(--ws-muted)" font-size="10" text-anchor="end">${lastLbl}</text>` : ''}</svg>`;

  const showLegend = series.length > 1 || (series[0].key !== '__val' && series[0].label);
  return `${head}<div class="ws-pw-line-wrap">${svg}<div class="ws-pw-line-range"><span>${e(fmtNum(min))}${e(unitStr)}</span><span>${e(fmtNum(max))}${e(unitStr)}</span></div></div>${showLegend ? renderLegend(series) : ''}${renderNote(d.note, size)}`;
}

function funnelChart(d, head, unitStr, size) {
  const stages = (Array.isArray(d.points) ? d.points : [])
    .slice(0, 8)
    .map(p => ({ label: cut(p?.label, 40), value: Math.max(0, Number(p?.value) || 0) }));
  const widest = Math.max(0, ...stages.map(s => s.value));
  if (!stages.length || widest <= 0) return `${head}<p class="ws-muted ws-hint">Nothing to show yet.</p>${renderNote(d.note, size)}`;

  const rows = stages.map((s, i) => {
    const widthPct = Math.max(8, (s.value / widest) * 100).toFixed(1);
    const prev = i > 0 ? stages[i - 1].value : 0;
    const conv = i > 0 && prev > 0 ? `${Math.round((s.value / prev) * 100)}%` : '';
    const color = PALETTE[i % PALETTE.length];
    return `<div class="ws-pw-funnel-row"><span class="ws-pw-funnel-label">${e(s.label)}</span><div class="ws-pw-funnel-track"><span class="ws-pw-funnel-bar" style="width:${widthPct}%;background:${color}"></span></div><span class="ws-pw-funnel-val"><strong>${e(fmtNum(s.value))}${e(unitStr)}</strong>${conv ? `<small>${e(conv)}</small>` : ''}</span></div>`;
  }).join('');

  return `${head}<div class="ws-pw-funnel">${rows}</div>${renderNote(d.note, size)}`;
}

function chartBody(d, opts = {}) {
  const size = opts.size || 'M';
  const height = opts.height || 1;
  const surface = opts.surface || '';
  const unitStr = d.unit ? cut(d.unit, 12) : '';
  const unitSpaced = unitStr ? (unitStr === '%' ? '%' : ` ${unitStr}`) : '';
  const head = renderHeadline(d.headline, unitSpaced, size);
  switch (d.type) {
    case 'donut':
    case 'pie':
      return donutChart(d, head, unitSpaced, size);
    case 'bar':
    case 'stacked':
      return uprightBarsChart(d, head, unitSpaced, size);
    case 'line':
    case 'area':
      return lineAreaChart(d, head, unitSpaced, size);
    case 'funnel':
      return funnelChart(d, head, unitSpaced, size);
    case 'bars':
    case 'stacked-bars':
    default:
      return horizontalBarsChart(d, head, unitSpaced, size, height, surface);
  }
}

// ------------------------------------------------------------------ scorecard & grouped tables

function cellPlainAndTone(cell) {
  if (cell && typeof cell === 'object' && !Array.isArray(cell)) {
    const val = cell.text ?? (Array.isArray(cell.values) ? cell.values.at(-1) : '');
    return [cut(val, 200), cell.tone || null];
  }
  return [cut(cell, 200), null];
}

function renderMixCell(cell, colSeries) {
  if (!cell || typeof cell !== 'object' || !Array.isArray(cell.parts)) {
    const [txt] = cellPlainAndTone(cell);
    return e(txt);
  }
  const parts = cell.parts.slice(0, 6).filter(p => p && Number.isFinite(p.value) && p.value > 0);
  const sum = parts.reduce((a, p) => a + p.value, 0);
  const bar = sum > 0
    ? `<span class="ws-pw-mix-bar">${parts.map((p, idx) => {
      const matched = colSeries?.find(s => s.key === p.key);
      const color = p.tone && TONE_COLOR[p.tone]
        ? TONE_COLOR[p.tone]
        : matched ? matched.color : PALETTE[idx % PALETTE.length];
      const lbl = matched?.label || p.key || '';
      const w = ((p.value / sum) * 100).toFixed(1);
      return `<i style="width:${w}%;background:${color}" title="${e(cut(lbl, 40))}: ${e(fmtNum(p.value))}"></i>`;
    }).join('')}</span>`
    : '';
  const txt = cell.text !== undefined ? `<small>${e(cut(cell.text, 24))}</small>` : '';
  return `<span class="ws-pw-mix">${bar}${txt}</span>`;
}

function tableBody(d, {
  size = 'M',
  height = 1,
  pluginId = '',
  widgetKey = '',
  expandedRows = new Set(),
  showAll = false,
} = {}) {
  const allCols = (Array.isArray(d.columns) ? d.columns : [])
    .filter(c => c && typeof c.key === 'string')
    .slice(0, 22);
  const cols = size === 'M' ? allCols.filter(c => c.hide !== 'M') : allCols;
  const rawRows = (Array.isArray(d.rows) ? d.rows : []).slice(0, 200);
  const noteHtml = d.note ? `<p class="ws-pw-note ws-muted ws-hint">${e(cut(d.note, 120))}</p>` : '';
  if (!cols.length || !rawRows.length) {
    return `<p class="ws-muted ws-hint">${e(cut(d.empty || 'Nothing here yet.', 200))}</p>${noteHtml}`;
  }

  const hasAnyDetail = rawRows.some(r => Array.isArray(r?.detail) && r.detail.length > 0);
  const firstTextKey = cols.find(c => !c.kind || c.kind === 'text')?.key || null;

  // Compute max across ALL rows for each `heat` column (`plugin-api.md` line 1185).
  const heatMax = new Map();
  for (const c of cols) {
    if (c.kind === 'heat') {
      let mx = 0;
      for (const r of rawRows) {
        const v = Number(r?.cells?.[c.key]);
        if (Number.isFinite(v) && v > mx) mx = v;
      }
      heatMax.set(c.key, mx);
    }
  }

  // Normalize mix column series for legends.
  const mixSeriesByCol = new Map();
  const mixLegends = [];
  for (const c of cols) {
    if (c.kind === 'mix' && Array.isArray(c.series) && c.series.length) {
      const ser = c.series
        .slice(0, 6)
        .filter(s => s && typeof s.key === 'string')
        .map((s, i) => ({
          key: s.key,
          label: cut(s.label ?? s.key, 40),
          color: seriesColor(s, i),
        }));
      mixSeriesByCol.set(c.key, ser);
      for (const s of ser) {
        if (!mixLegends.some(m => m.key === s.key)) mixLegends.push(s);
      }
    }
  }

  // Order rows by `groups` order, ungrouped last (`plugin-api.md` line 1177).
  const groups = Array.isArray(d.groups) ? d.groups.slice(0, 50).filter(g => g && typeof g.id === 'string') : [];
  const orderedGroups = [];
  if (groups.length) {
    const byGroup = new Map(groups.map(g => [g.id, { id: g.id, label: cut(g.label ?? g.id, 120), rows: [] }]));
    const ungrouped = [];
    for (const r of rawRows) {
      const bucket = r?.group && byGroup.has(r.group) ? byGroup.get(r.group) : null;
      if (bucket) bucket.rows.push(r);
      else ungrouped.push(r);
    }
    for (const g of byGroup.values()) {
      if (g.rows.length) orderedGroups.push(g);
    }
    if (ungrouped.length) orderedGroups.push({ id: '', label: '', rows: ungrouped });
  } else {
    orderedGroups.push({ id: '', label: '', rows: rawRows });
  }

  const totalCount = rawRows.length;
  const rowLimit = showAll ? totalCount : 8 * (height === 2 ? 2 : 1);

  // Column group band header row if any column sets `group`.
  let groupHeadRow = '';
  if (cols.some(c => c.group)) {
    const runs = [];
    for (const c of cols) {
      const g = c.group ? cut(c.group, 40) : '';
      const last = runs[runs.length - 1];
      if (last && last.label === g) last.span += 1;
      else runs.push({ label: g, span: 1 });
    }
    groupHeadRow = `<tr class="ws-pw-col-groups">${hasAnyDetail ? '<th></th>' : ''}${runs.map(r => `<th colspan="${r.span}" class="${r.label ? 'ws-pw-col-band' : ''}">${e(r.label)}</th>`).join('')}</tr>`;
  }

  const headRow = `<tr>${hasAnyDetail ? '<th class="ws-pw-col-disc" aria-label="Details"></th>' : ''}${cols.map(c => {
    const alignRight = c.kind === 'number' || c.kind === 'heat';
    return `<th class="${alignRight ? 'ws-pw-num' : ''}">${e(cut(c.label ?? c.key, 40))}</th>`;
  }).join('')}</tr>`;

  const colSpanAll = cols.length + (hasAnyDetail ? 1 : 0);
  let renderedRows = 0;
  const bodyChunks = [];

  for (const grp of orderedGroups) {
    if (renderedRows >= rowLimit) break;
    const remaining = rowLimit - renderedRows;
    const slice = grp.rows.slice(0, remaining);
    if (!slice.length) continue;
    if (grp.label) {
      bodyChunks.push(`<tr class="ws-pw-group-row"><td colspan="${colSpanAll}"><strong>${e(grp.label)}</strong><span class="ws-pw-group-count">${grp.rows.length}</span></td></tr>`);
    }
    for (const r of slice) {
      renderedRows += 1;
      const rowId = cut(r?.id ?? String(renderedRows), 80);
      const details = Array.isArray(r?.detail) ? r.detail.slice(0, 6) : [];
      const isExpanded = details.length > 0 && expandedRows instanceof Set && expandedRows.has(rowId);
      const discCell = hasAnyDetail
        ? (details.length > 0 && widgetKey
          ? `<td class="ws-pw-disc-cell"><button type="button" class="ws-pw-disc-btn" data-action="pw-row-toggle" data-widget-key="${e(widgetKey)}" data-row-id="${e(rowId)}" aria-expanded="${isExpanded ? 'true' : 'false'}" aria-label="Toggle row details">${isExpanded ? '▾' : '▸'}</button></td>`
          : `<td class="ws-pw-disc-cell"></td>`)
        : '';
      const rowUrl = safeExternalUrl(r?.link);

      const tds = cols.map(c => {
        const rawCell = r?.cells?.[c.key];
        const kind = c.kind || 'text';
        if (kind === 'pill') {
          const [txt, t] = cellPlainAndTone(rawCell);
          if (!txt) return `<td></td>`;
          const pillTone = ['good', 'warn', 'bad', 'muted'].includes(t) ? t : 'muted';
          return `<td><span class="ws-pw-pill ws-pw-pill-${pillTone}">${e(txt)}</span></td>`;
        }
        if (kind === 'spark') {
          const vals = rawCell && typeof rawCell === 'object' ? rawCell.values : null;
          const [txt, t] = cellPlainAndTone(rawCell);
          const svg = renderSparkSvg(vals, TONE_COLOR[t] || 'var(--ws-accent)', 56, 18);
          return `<td><span class="ws-pw-spark-cell${toneClass(t)}">${svg}${txt ? `<small>${e(cut(txt, 24))}</small>` : ''}</span></td>`;
        }
        if (kind === 'heat') {
          const num = Number(rawCell);
          if (!Number.isFinite(num) || num <= 0) {
            return `<td class="ws-pw-num ws-pw-heat ws-pw-muted">·</td>`;
          }
          const mx = heatMax.get(c.key) || 1;
          const alpha = Math.min(0.42, Math.max(0.08, (num / mx) * 0.42)).toFixed(2);
          return `<td class="ws-pw-num ws-pw-heat" style="background:color-mix(in srgb, var(--ws-accent) ${Math.round(Number(alpha) * 100)}%, transparent)">${e(fmtNum(num))}</td>`;
        }
        if (kind === 'mix') {
          return `<td>${renderMixCell(rawCell, mixSeriesByCol.get(c.key))}</td>`;
        }
        const [txt, t] = cellPlainAndTone(rawCell);
        const cls = `${kind === 'number' ? 'ws-pw-num' : kind === 'date' ? 'ws-pw-date' : ''}${toneClass(t)}`.trim();
        if (c.key === firstTextKey && rowUrl && pluginId) {
          return `<td${cls ? ` class="${cls}"` : ''}><button type="button" class="ws-pw-link" data-action="plugin-open-link" data-plugin-id="${e(pluginId)}" data-url="${e(rowUrl)}" title="${e(safeUrlHost(rowUrl))}">${e(txt)}</button></td>`;
        }
        return `<td${cls ? ` class="${cls}"` : ''}>${e(txt)}</td>`;
      }).join('');

      bodyChunks.push(`<tr data-row-id="${e(rowId)}">${discCell}${tds}</tr>`);
      if (isExpanded) {
        const lines = details.map(dl => `<div class="ws-pw-detail-line"><span>${e(cut(dl?.text, 200))}</span>${dl?.sub ? `<small>${e(cut(dl.sub, 200))}</small>` : ''}</div>`).join('');
        bodyChunks.push(`<tr class="ws-pw-detail-row"><td colspan="${colSpanAll}"><div class="ws-pw-detail-box">${lines}</div></td></tr>`);
      }
    }
  }

  let footHtml = '';
  if (d.total && typeof d.total === 'object') {
    const tCells = d.total.cells && typeof d.total.cells === 'object' ? d.total.cells : {};
    const totalLabel = cut(d.total.label || 'Total', 40);
    const tds = cols.map((c, idx) => {
      const hasCell = Object.prototype.hasOwnProperty.call(tCells, c.key);
      if (!hasCell && idx === 0) return `<td><strong>${e(totalLabel)}</strong></td>`;
      const [txt, t] = cellPlainAndTone(tCells[c.key]);
      const align = c.kind === 'number' || c.kind === 'heat' ? 'ws-pw-num' : '';
      const cls = `${align}${toneClass(t)}`.trim();
      return `<td${cls ? ` class="${cls}"` : ''}><strong>${e(txt)}</strong></td>`;
    }).join('');
    footHtml = `<tfoot><tr class="ws-pw-total-row">${hasAnyDetail ? '<td></td>' : ''}${tds}</tr></tfoot>`;
  }

  const hiddenRows = totalCount - (8 * (height === 2 ? 2 : 1));
  const moreHtml = hiddenRows > 0
    ? (widgetKey
      ? `<button type="button" class="ws-pw-more-btn" data-action="pw-more" data-widget-key="${e(widgetKey)}">${showAll ? 'Show less' : `+${hiddenRows} more`}</button>`
      : `<p class="ws-muted ws-hint">+${hiddenRows} more</p>`)
    : '';

  const mixLegendHtml = mixLegends.length ? renderLegend(mixLegends) : '';

  return `<div class="ws-pw-table-wrap"><table class="ws-pw-table"><thead>${groupHeadRow}${headRow}</thead><tbody>${bodyChunks.join('')}</tbody>${footHtml}</table></div>${mixLegendHtml}${moreHtml}${noteHtml}`;
}

/**
 * Renders any Echo widget kind (`stat`, `stats`, `list`, `status`, `card`, `table`, `chart`) as a
 * safe HTML string.
 */
export function renderWidgetBody(kind, data, opts = {}) {
  const d = data && typeof data === 'object' ? data : {};
  switch (kind) {
    case 'stat': return statBody(d, opts);
    case 'stats': return statsBody(d, opts);
    case 'list': return listBody(d, opts);
    case 'status': return statusBody(d);
    case 'table': return tableBody(d, opts);
    case 'chart': return chartBody(d, opts);
    case 'card':
    default:
      return cardBody(d);
  }
}

/**
 * Renders compact inline parameter controls (`choice` select and `bool` toggle button) for a
 * widget header (`thread` and `client` params are controlled by the board scope bar, never here).
 */
export function renderParamControls(paramDefs = [], current = {}, widgetKey = '') {
  const editable = (Array.isArray(paramDefs) ? paramDefs : [])
    .filter(p => p && (p.type === 'choice' || p.type === 'bool'));
  if (!editable.length) return '';

  return `<div class="ws-pw-params">${editable.map(p => {
    const key = cut(p.key, 40);
    const label = cut(p.label || p.key, 40);
    const val = Object.prototype.hasOwnProperty.call(current, p.key) ? current[p.key] : p.default;
    if (p.type === 'bool') {
      const on = val === true;
      return `<button type="button" class="ws-pw-param-bool${on ? ' is-on' : ''}" data-action="board-param-toggle" data-widget-key="${e(widgetKey)}" data-param-key="${e(key)}" aria-pressed="${on ? 'true' : 'false'}" title="${e(label)}">${e(label)}</button>`;
    }
    const optList = Array.isArray(p.options) ? p.options : [];
    if (optList.length <= 4) {
      const btns = optList.map(opt => {
        const on = opt === val;
        return `<button type="button" data-action="board-param-pick" data-widget-key="${e(widgetKey)}" data-param-key="${e(key)}" data-param-value="${e(opt)}" aria-pressed="${on ? 'true' : 'false'}">${e(cut(opt, 40))}</button>`;
      }).join('');
      return `<div class="ws-segmented ws-pw-param-seg" role="group" aria-label="${e(label)}" data-param-key="${e(key)}">${btns}</div>`;
    }
    const opts = optList.map(opt => {
      const selected = opt === val ? ' selected' : '';
      return `<option value="${e(opt)}"${selected}>${e(cut(opt, 40))}</option>`;
    }).join('');
    return `<label class="ws-pw-param-select" title="${e(label)}"><span>${e(label)}</span><select data-action="board-param-select" data-widget-key="${e(widgetKey)}" data-param-key="${e(key)}" aria-label="${e(label)}">${opts}</select></label>`;
  }).join('')}</div>`;
}
