// Page sections (spec "Page sections"): the pure dock model (normalize, resize, move tabs,
// collapse, maximize, storage), its view, and Reset with what a page keeps beside its layout.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { activateTab, dockStore, loadDock, moveTab, normalizeDock, paneOf, resizePair, saveDock, setCollapsed, swapPanes, toggleMax, visibleTabs } from '../workspace/dock-model.js';
import { MEETINGS_DOCK } from '../workspace/view-meetings.js';
import { MEETING_SECTIONS_DOCK, meetingsDockOf, meetingsLegacyOf } from '../workspace/view-meeting-sections.js';
import { renderDock } from '../workspace/dock-view.js';
import { attachDock } from '../workspace/dock-controller.js';

// Shaped like Meetings: a list, then a section of two tabs.
const DEF = {
  tabs: {
    a: { title: 'Alpha', icon: 'list', min: 200, w: 300, pin: 'meetings', pinTitle: 'From your meetings' },
    b: { title: 'Beta', icon: 'note', min: 300, w: 700 },
    c: { title: 'Gamma', icon: 'users', min: 260, w: 400 },
  },
  initial: [['a'], ['b', 'c']],
};
const CAL = {
  tabs: {
    'cal-side': { title: 'Calendars', icon: 'calendar-check', min: 220, w: 260 },
    'cal-main': { title: 'Calendar', icon: 'calendar', min: 480, w: 1000 },
  },
  initial: [['cal-side'], ['cal-main']],
};
const memory = (items = {}) => ({ items, getItem: k => (k in items ? items[k] : null), setItem: (k, v) => { items[k] = String(v); } });
const tabsOf = layout => layout.panes.map(p => p.tabs);
/** [a] [b] [c]: Gamma split out to the right of Beta. */
const three = () => moveTab(normalizeDock(DEF, null), DEF, 'c', { type: 'split', pane: 'p2', side: 'right' }).layout;

test('normalize drops unknown tabs and adds missing ones to the last section', () => {
  const initial = normalizeDock(DEF, null);
  assert.deepEqual(initial, {
    panes: [
      { id: 'p1', tabs: ['a'], active: 'a', w: 300, collapsed: false },
      { id: 'p2', tabs: ['b', 'c'], active: 'b', w: 700, collapsed: false },
    ],
    max: null,
  });
  const saved = {
    panes: [
      { id: 'p1', tabs: ['gone', 'a'], active: 'gone', w: 250, collapsed: false },
      { id: 'p2', tabs: ['b'], active: 'b', w: 600, collapsed: true },
      { id: 'p3', tabs: ['old'], active: 'old', w: 100, collapsed: false },
    ],
    max: null,
  };
  const d = normalizeDock(DEF, saved);
  assert.deepEqual(tabsOf(d), [['a'], ['b', 'c']], 'the unknown tabs and their empty section go; Gamma joins the last section');
  assert.deepEqual(d.panes.map(p => [p.id, p.active, p.w, p.collapsed]), [['p1', 'a', 250, false], ['p2', 'b', 600, true]]);
  // A tab saved twice is kept once; nonsense gives the default layout.
  assert.deepEqual(tabsOf(normalizeDock(DEF, { panes: [{ id: 'p1', tabs: ['a', 'b'], w: 10 }, { id: 'p1', tabs: ['b', 'c'] }] })), [['a', 'b'], ['c']]);
  for (const junk of [undefined, 5, 'x', [], { panes: 'no' }, { panes: [{ tabs: ['zzz'] }] }]) assert.deepEqual(normalizeDock(DEF, junk), initial);
});

test('loadDock ignores unreadable storage', () => {
  const initial = normalizeDock(DEF, null);
  const keys = [];
  assert.deepEqual(loadDock({ getItem: k => { keys.push(k); return null; } }, 'meetings', DEF), initial);
  assert.deepEqual(keys, ['codemie.layout.meetings.v1']);
  assert.deepEqual(loadDock({ getItem: () => '{' }, 'meetings', DEF), initial);
  assert.deepEqual(loadDock({ getItem: () => { throw new Error('denied'); } }, 'meetings', DEF), initial);
  // What saveDock writes, loadDock reads back; a storage that refuses to write is ignored.
  const store = memory();
  const moved = swapPanes(initial, 'p2', -1);
  saveDock(store, 'meetings', moved);
  assert.deepEqual(Object.keys(store.items), ['codemie.layout.meetings.v1']);
  assert.deepEqual(loadDock(store, 'meetings', DEF), moved);
  assert.doesNotThrow(() => saveDock({ setItem: () => { throw new Error('full'); } }, 'meetings', moved));
});

test('loadDock carries the old calendar sidebar choice once', () => {
  const store = memory();
  const first = loadDock(store, 'calendar', CAL, { collapse: ['cal-side'] });
  assert.equal(first.panes[0].collapsed, true, 'the hidden calendar list becomes a collapsed Calendars section');
  assert.equal(first.panes[1].collapsed, false);
  // Once a layout is stored, it is what opens.
  saveDock(store, 'calendar', setCollapsed(first, CAL, 'cal-side', false).layout);
  assert.equal(loadDock(store, 'calendar', CAL, { collapse: ['cal-side'] }).panes[0].collapsed, false);
});

test('a versioned definition stores under its own key and a legacy hook carries widths', () => {
  const V2 = { ...DEF, version: 2 };
  const keys = [];
  const store = memory();
  const watched = { getItem: k => { keys.push(k); return store.getItem(k); }, setItem: store.setItem };
  // Nothing at v2: the legacy hook collapses the list at the width it had.
  const first = loadDock(watched, 'meetings', V2, { collapse: ['a'], widths: { a: 300 } });
  assert.deepEqual(keys, ['codemie.layout.meetings.v2']);
  assert.deepEqual([first.panes[0].collapsed, first.panes[0].w], [true, 300]);
  // A width under the section's minimum comes back at its minimum; unknown tabs are skipped.
  assert.equal(loadDock(memory(), 'meetings', V2, { widths: { a: 50, zzz: 900 } }).panes[0].w, 200);
  // Saved: v2 only, read back, and the legacy hook no longer applies.
  saveDock(watched, 'meetings', setCollapsed(first, V2, 'a', false).layout, V2);
  assert.deepEqual(Object.keys(store.items), ['codemie.layout.meetings.v2']);
  assert.equal(loadDock(watched, 'meetings', V2, { collapse: ['a'] }).panes[0].collapsed, false);
});

test('pulling a divider past 55% of the minimum collapses that section', () => {
  const d = normalizeDock(DEF, null);
  // Alpha's minimum is 200, so it collapses below 110 px; above that it stops at its minimum.
  const kept = resizePair(d, DEF, 0, 300, 700, -189);
  assert.deepEqual(kept.panes.map(p => [p.w, p.collapsed]), [[200, false], [800, false]]);
  const gone = resizePair(d, DEF, 0, 300, 700, -191);
  assert.deepEqual(gone.panes.map(p => p.collapsed), [true, false]);
  assert.equal(gone.panes[0].w, 300, 'a collapsed section keeps the width it comes back to');
  assert.equal(gone.panes[1].w, 1000 - 42, 'its neighbour takes all but the rail');
  // The section on the right collapses the same way (Beta + Gamma: minimum 300, so below 165 px).
  const right = resizePair(d, DEF, 0, 300, 700, 536);
  assert.deepEqual(right.panes.map(p => p.collapsed), [false, true]);
  assert.equal(right.panes[0].w, 1000 - 42);
  // In between, the two widths add up to what they had.
  assert.deepEqual(resizePair(d, DEF, 0, 300, 700, 120).panes.map(p => p.w), [420, 580]);
  assert.deepEqual(d, normalizeDock(DEF, null), 'the layout passed in is not changed');
});

test('the last open section cannot collapse', () => {
  const d = normalizeDock(DEF, null);
  const one = setCollapsed(d, DEF, 'p1', true);
  assert.equal(one.refused, undefined);
  assert.deepEqual(one.layout.panes.map(p => p.collapsed), [true, false]);
  const last = setCollapsed(one.layout, DEF, 'p2', true);
  assert.equal(last.refused, true);
  assert.deepEqual(last.layout, one.layout);
  // A tab names the section that holds it, and expanding gives back at least the minimum width.
  assert.deepEqual(setCollapsed(d, DEF, 'c', true).layout.panes.map(p => p.collapsed), [false, true]);
  const narrow = { ...one.layout, panes: one.layout.panes.map(p => (p.id === 'p1' ? { ...p, w: 50 } : p)) };
  assert.deepEqual(setCollapsed(narrow, DEF, 'a', false).layout.panes[0], { id: 'p1', tabs: ['a'], active: 'a', w: 200, collapsed: false });
});

test('a tab dropped on a section\'s right side opens a new section beside it with half its width', () => {
  const { layout, message } = moveTab(normalizeDock(DEF, null), DEF, 'c', { type: 'split', pane: 'p2', side: 'right' });
  assert.deepEqual(tabsOf(layout), [['a'], ['b'], ['c']]);
  assert.deepEqual(layout.panes.map(p => [p.id, p.active, p.w]), [['p1', 'a', 300], ['p2', 'b', 350], ['p3', 'c', 350]]);
  assert.equal(message, 'Gamma opened beside Beta');
  // The left side opens it before the section.
  const left = moveTab(normalizeDock(DEF, null), DEF, 'c', { type: 'split', pane: 'p1', side: 'left' });
  assert.deepEqual(tabsOf(left.layout), [['c'], ['a'], ['b']]);
  assert.equal(left.message, 'Gamma opened beside Alpha');
  // Dropped on a divider, it is a new section there.
  const between = moveTab(normalizeDock(DEF, null), DEF, 'c', { type: 'between', index: 1 });
  assert.deepEqual(tabsOf(between.layout), [['a'], ['c'], ['b']]);
  assert.equal(between.message, 'Gamma opened beside Alpha');
});

test('a tab dropped on another strip joins that section at the drop index', () => {
  const { layout, message } = moveTab(normalizeDock(DEF, null), DEF, 'c', { type: 'tab', pane: 'p1', index: 0 });
  assert.deepEqual(tabsOf(layout), [['c', 'a'], ['b']]);
  assert.equal(layout.panes[0].active, 'c');
  assert.equal(layout.panes[1].active, 'b');
  assert.equal(message, 'Gamma joined the Alpha section');
  // Dropped on a rail, it joins at the end and the section opens.
  const railed = setCollapsed(normalizeDock(DEF, null), DEF, 'p1', true).layout;
  const merged = moveTab(railed, DEF, 'c', { type: 'merge', pane: 'p1' }).layout;
  assert.deepEqual(merged.panes[0], { id: 'p1', tabs: ['a', 'c'], active: 'c', w: 300, collapsed: false });
});

test('a section left without tabs is removed and its width goes to its neighbour', () => {
  const { layout, message } = moveTab(three(), DEF, 'c', { type: 'merge', pane: 'p1' });
  assert.deepEqual(tabsOf(layout), [['a', 'c'], ['b']]);
  assert.deepEqual(layout.panes.map(p => [p.id, p.w]), [['p1', 300], ['p2', 700]]);
  assert.equal(message, 'Gamma joined the Alpha section');
});

test('reordering inside one strip keeps the section', () => {
  const d = normalizeDock(DEF, null);
  const first = moveTab(d, DEF, 'c', { type: 'tab', pane: 'p2', index: 0 });
  assert.deepEqual(tabsOf(first.layout), [['a'], ['c', 'b']]);
  assert.deepEqual(first.layout.panes.map(p => [p.id, p.active, p.w]), [['p1', 'a', 300], ['p2', 'c', 700]]);
  assert.equal(first.message, '');
  assert.deepEqual(tabsOf(moveTab(d, DEF, 'b', { type: 'tab', pane: 'p2', index: 2 }).layout), [['a'], ['c', 'b']], 'past the end');
  // Its own section is no place to drop a tab that is alone in it.
  assert.deepEqual(moveTab(three(), DEF, 'c', { type: 'split', pane: 'p3', side: 'left' }), { layout: three(), message: '' });
});

test('swapPanes moves a section left', () => {
  const d = normalizeDock(DEF, null);
  assert.deepEqual(swapPanes(d, 'p2', -1).panes.map(p => p.id), ['p2', 'p1']);
  assert.deepEqual(swapPanes(three(), 'p3', -1).panes.map(p => p.id), ['p1', 'p3', 'p2']);
  assert.deepEqual(swapPanes(d, 'p1', -1), d, 'the first section stays');
  assert.deepEqual(swapPanes(d, 'p2', 1), d, 'and so does the last');
});

test('toggleMax collapses the others and restores them', () => {
  const start = setCollapsed(three(), DEF, 'p3', true).layout;
  const max = toggleMax(start, 'p2');
  assert.deepEqual(max.panes.map(p => p.collapsed), [true, false, true]);
  assert.deepEqual(max.max, { p1: false, p2: false, p3: true });
  const back = toggleMax(max, 'p2');
  assert.deepEqual(back.panes.map(p => p.collapsed), [false, false, true]);
  assert.equal(back.max, null);
});

test('visibleTabs lists the active tab of each open section', () => {
  assert.deepEqual(visibleTabs(normalizeDock(DEF, null)), ['a', 'b']);
  assert.deepEqual(visibleTabs(setCollapsed(three(), DEF, 'p1', true).layout), ['b', 'c']);
});

test('renderDock draws separators with aria-valuenow, rails for collapsed sections and no grips when locked', () => {
  const tagOf = (html, attr) => html.match(new RegExp(`<[^>]*${attr}[^>]*>`))?.[0] || '';
  const drawn = [];
  const def = { ...DEF, tabs: { ...DEF.tabs, b: { ...DEF.tabs.b, title: 'Beta <b>' } } };
  const html = renderDock('meetings', def, normalizeDock(DEF, null), id => { drawn.push(id); return `<p>${id} body</p>`; }, { before: (p, i) => (i === 1 ? '<header class="head">Head</header>' : '') });
  assert.deepEqual(drawn, ['a', 'b'], 'only the active tab of each section draws');
  assert.match(html, /^<div class="ws-dock" data-page="meetings">/);
  const pane = tagOf(html, 'data-pane="p1"');
  assert.match(pane, /^<section class="ws-pane"/);
  assert.match(pane, /style="flex: 300 1 0px; min-width: 200px"/);
  const split = tagOf(html, 'data-split="0"');
  for (const part of ['class="ws-split"', 'role="separator"', 'aria-orientation="vertical"', 'tabindex="0"', 'aria-valuenow="300"', 'data-page="meetings"']) assert.ok(split.includes(part), `${part} in ${split}`);
  assert.equal(html.match(/role="separator"/g).length, 1, 'one divider between two sections');
  const tab = tagOf(html, 'data-tab="c"');
  for (const part of ['class="ws-dock-tab"', 'role="tab"', 'data-action="dock-tab"', 'data-page="meetings"', 'aria-selected="false"', 'tabindex="-1"']) assert.ok(tab.includes(part), `${part} in ${tab}`);
  assert.ok(tagOf(html, 'data-tab="b"').includes('tabindex="0"'), 'roving tabindex: the active tab is reached by Tab');
  assert.match(html, /role="tablist"/);
  assert.match(html, /Beta &lt;b&gt;/);
  assert.doesNotMatch(html, /Beta <b>/);
  assert.match(html, /<header class="head">Head<\/header><div class="ws-pane-strip">/, 'before() goes above the strip');
  assert.match(html, /ws-dock-grip/);
  // The section menu: move, open beside, maximize, collapse, pin to Today and reset.
  for (const action of ['dock-move', 'dock-beside', 'dock-max', 'dock-collapse', 'dock-pin', 'dock-reset']) assert.match(html, new RegExp(`data-action="${action}"`));
  assert.match(html, /Pin “From your meetings” to Today/);
  // Collapsed: a rail with the section's tabs and no body; locked: no grips.
  const railed = setCollapsed(normalizeDock(DEF, null), DEF, 'p2', true).layout;
  drawn.length = 0;
  const rail = renderDock('meetings', DEF, railed, id => { drawn.push(id); return id; }, { locked: true });
  assert.deepEqual(drawn, ['a']);
  assert.match(rail, /<section class="ws-pane ws-pane-collapsed" data-pane="p2"[^>]*>\s*<div class="ws-pane-rail"/);
  assert.match(rail, /data-action="dock-expand"[^>]*data-tab="c"/);
  assert.ok(tagOf(rail, 'data-split="0"').includes('aria-valuenow="300"'));
  assert.doesNotMatch(rail, /ws-dock-grip/);
});

test('renderDock shows a count on a tab when the page gives one', () => {
  const tabOf = (html, id) => html.match(new RegExp(`<button [^>]*data-tab="${id}"[^]*?</button>`))?.[0] || '';
  const counts = { a: 12, b: 0, c: null };
  const html = renderDock('meetings', DEF, normalizeDock(DEF, null), id => id, { count: id => counts[id] });
  assert.match(tabOf(html, 'a'), /<span>Alpha<\/span><span class="ws-tab-count">12<\/span><\/button>$/);
  assert.doesNotMatch(tabOf(html, 'b'), /ws-tab-count/, 'no count for 0');
  assert.doesNotMatch(tabOf(html, 'c'), /ws-tab-count/, 'no count for none');
  // Without the option, as Inbox and Calendar draw: no counts.
  assert.doesNotMatch(renderDock('meetings', DEF, normalizeDock(DEF, null), id => id), /ws-tab-count/);
});

test('renderDock offers Reset when the layout differs or the page says something else has changed', () => {
  const layout = normalizeDock(DEF, null);
  const moved = activateTab(layout, 'c');
  const off = html => [...html.matchAll(/<button[^>]*data-action="dock-reset"[^>]*>/g)].map(m => / disabled/.test(m[0]));
  for (const page of ['meetings', 'inbox']) {
    assert.deepEqual(off(renderDock(page, DEF, layout, id => id)), [true, true]);
    assert.deepEqual(off(renderDock(page, DEF, layout, id => id, { changed: false })), [true, true]);
    assert.deepEqual(off(renderDock(page, DEF, layout, id => id, { changed: true })), [false, false]);
    for (const changed of [undefined, false, true]) assert.deepEqual(off(renderDock(page, DEF, moved, id => id, { changed })), [false, false]);
  }
});

/** The page sections' controller over `pages` ({page: layout}, as designed for one that isn't
 *  there) and what `extra` keeps beside Meetings' (`kept`, null when it has none now). */
function docking(pages = {}, start = null) {
  const h = { pages, sets: [], draws: 0, toasts: [], steps: [], kept: start, asked: [] };
  h.dock = attachDock({ addEventListener() {} }, {
    defs: { meetings: DEF, inbox: DEF },
    layouts: { get: page => pages[page] || normalizeDock(DEF, null), set: (page, layout) => { h.sets.push(page); pages[page] = layout; } },
    render: async () => { h.draws++; },
    toast: (message, tone, action) => h.toasts.push({ message, action }),
    extra: page => {
      h.asked.push(page);
      return page !== 'meetings' || !h.kept ? null : {
        get: () => ({ ...h.kept }),
        reset: () => { h.steps.push('reset'); h.kept = {}; },
        restore: saved => { h.steps.push('restore'); h.kept = saved; },
      };
    },
  });
  h.reset = page => h.dock.handle('dock-reset', { dataset: { page } });
  return h;
}

test('Reset and its Undo change what the page keeps beside its layout too, also when only that has changed', async () => {
  const designed = normalizeDock(DEF, null);
  const moved = activateTab(designed, 'c');
  for (const layout of [designed, moved]) {
    for (const kept of [{}, { w: 500, tab: 'files' }]) {
      const what = JSON.stringify({ moved: layout === moved, kept });
      const h = docking({ meetings: layout }, kept);
      const changes = layout === moved || kept.w !== undefined;
      assert.equal(await h.reset('meetings'), changes, what);
      assert.deepEqual([h.pages.meetings, h.kept, h.draws], [designed, {}, changes ? 1 : 0], what);
      assert.equal(h.sets.length, layout === moved ? 1 : 0, `${what}: a layout that stays isn’t written`);
      assert.deepEqual(h.toasts.map(x => [x.message, x.action.label]), changes ? [['Meetings is back to its original layout', 'Undo']] : [], what);
      if (!changes) continue;
      await h.toasts[0].action.run();
      assert.deepEqual([h.pages.meetings, h.kept, h.draws, h.toasts.length], [layout, kept, 2, 1], `${what}: Undo`);
      assert.equal(h.sets.length, layout === moved ? 2 : 0, `${what}: Undo`);
      assert.deepEqual(h.steps, ['reset', 'restore'], what);
      await h.toasts[0].action.run();
      assert.equal(h.draws, 2, `${what}: a second Undo changes nothing`);
    }
  }
  // Changed since: Undo brings back what there was before the Reset.
  const since = docking({ meetings: moved }, { w: 500 });
  await since.reset('meetings');
  since.kept = { open: false };
  await since.toasts[0].action.run();
  assert.deepEqual([since.pages.meetings, since.kept], [moved, { w: 500 }]);
});

test('Reset leaves other pages, other changes and a view without it as before, and its Undo restores what it removed, whatever the view is by then', async () => {
  const designed = normalizeDock(DEF, null);
  const moved = activateTab(designed, 'c');
  // Another page: its layout alone.
  const other = docking({ inbox: moved, meetings: moved }, { w: 500 });
  assert.equal(await other.reset('inbox'), true);
  assert.deepEqual([other.pages, other.kept, other.steps, other.draws], [{ inbox: designed, meetings: moved }, { w: 500 }, [], 1]);
  await other.toasts[0].action.run();
  assert.deepEqual([other.pages.inbox, other.kept, other.steps], [moved, { w: 500 }, []]);
  assert.equal(await docking({ inbox: designed }, { w: 500 }).reset('inbox'), false);
  // Meetings where there is none beside it (Default): its layout alone, and nothing when that is as designed.
  const none = docking({ meetings: moved });
  assert.equal(await none.reset('meetings'), true);
  await none.toasts[0].action.run();
  assert.deepEqual([none.pages.meetings, none.steps], [moved, []]);
  assert.equal(await docking({ meetings: designed }).reset('meetings'), false);
  // Its other changes and their Undo aren't asked about it.
  const tab = docking({}, { w: 500 });
  await tab.dock.handle('dock-tab', { dataset: { page: 'meetings', tab: 'c' } });
  await tab.dock.handle('dock-beside', { dataset: { page: 'meetings', pane: 'p2' } });
  await tab.toasts.at(-1).action.run();
  assert.deepEqual([tab.kept, tab.steps, tab.asked], [{ w: 500 }, [], []]);
  // Undo clicked once the view has changed: what Reset removed comes back all the same, through
  // what it had at the Reset, unasked again; a Reset made before it changed the other way.
  const late = docking({ meetings: designed }, { w: 500 });
  assert.equal(await late.reset('meetings'), true);
  late.kept = null;
  await late.toasts[0].action.run();
  assert.deepEqual([late.kept, late.steps, late.asked], [{ w: 500 }, ['reset', 'restore'], ['meetings']]);
  const early = docking({ meetings: moved });
  await early.reset('meetings');
  early.kept = { tab: 'files' };
  await early.toasts[0].action.run();
  assert.deepEqual([early.kept, early.steps], [{ tab: 'files' }, []]);
});

// ---------------------------------------------------------------- Meetings: one layout per view

const V1 = 'codemie.layout.meetings.v1';
const V2 = 'codemie.layout.meetings.v2';
/** The Meetings sections as app.js keeps them: the view picks the definition and what an older
 *  build left; `view.name` changes as the View setting does. */
function meetingsDocks(items = {}, view = { name: 'default' }) {
  const storage = memory(items);
  const pref = (key, fallback) => storage.getItem(key) ?? fallback;
  const docks = dockStore(storage, { get meetings() { return meetingsDockOf(view.name); }, cal: CAL }, { meetings: () => meetingsLegacyOf(view.name, pref) });
  return { docks, storage, view };
}
const v1Layout = () => moveTab(setCollapsed(normalizeDock(MEETING_SECTIONS_DOCK, null), MEETING_SECTIONS_DOCK, 'mtg-list', true).layout, MEETING_SECTIONS_DOCK, 'mtg-transcript', { type: 'split', pane: 'p2', side: 'right' }).layout;
const v2Layout = () => ({ ...normalizeDock(MEETINGS_DOCK, null), panes: normalizeDock(MEETINGS_DOCK, null).panes.map(p => (p.tabs[0] === 'mtg-list' ? { ...p, w: 411 } : p)) });

test('the view picks the Meetings sections: the original ones under v1, Compact’s under v2', () => {
  assert.equal(meetingsDockOf('default'), MEETING_SECTIONS_DOCK);
  assert.equal(meetingsDockOf('compact'), MEETINGS_DOCK);
  assert.equal(meetingsDockOf(undefined), MEETING_SECTIONS_DOCK);
  assert.equal(MEETING_SECTIONS_DOCK.version, undefined);
});

test('saved v1 and v2 Meetings layouts load into their own view, and saving one leaves the other’s string as it was', () => {
  const [one, two] = [JSON.stringify(v1Layout()), JSON.stringify(v2Layout())];
  const { docks, storage, view } = meetingsDocks({ [V1]: one, [V2]: two });
  assert.deepEqual(docks.get('meetings'), v1Layout());
  view.name = 'compact';
  assert.deepEqual(docks.get('meetings'), v2Layout());
  // Reading either changes nothing stored.
  assert.deepEqual([storage.items[V1], storage.items[V2]], [one, two]);
  // Compact's change: v2 only, and Default still has its own.
  const wider = { ...v2Layout(), panes: v2Layout().panes.map(p => ({ ...p, w: p.w + 20 })) };
  docks.set('meetings', wider);
  assert.equal(storage.items[V1], one);
  assert.deepEqual(JSON.parse(storage.items[V2]), wider);
  view.name = 'default';
  assert.deepEqual(docks.get('meetings'), v1Layout());
  // Default's change (a section shown, the list expanded): v1 only.
  const shown = setCollapsed(activateTab(docks.get('meetings'), 'mtg-files'), MEETING_SECTIONS_DOCK, 'mtg-list', false).layout;
  docks.set('meetings', shown);
  assert.deepEqual(JSON.parse(storage.items[V1]), shown);
  assert.deepEqual(JSON.parse(storage.items[V2]), wider);
  view.name = 'compact';
  assert.deepEqual(docks.get('meetings'), wider, 'kept in memory under its own definition');
  view.name = 'default';
  assert.deepEqual(docks.get('meetings'), shown);
  // Another page's layout has one key, as before.
  docks.set('cal', normalizeDock(CAL, null));
  assert.ok(storage.items['codemie.layout.cal.v1']);
});

test('a layout of the other view’s sections is never kept: an Undo that comes after the view changed', () => {
  const [one, two] = [JSON.stringify(v1Layout()), JSON.stringify(v2Layout())];
  const { docks, storage, view } = meetingsDocks({ [V1]: one, [V2]: two });
  const before = docks.get('meetings');
  view.name = 'compact';
  docks.set('meetings', before);
  assert.deepEqual([storage.items[V1], storage.items[V2]], [one, two]);
  assert.deepEqual(docks.get('meetings'), v2Layout());
  view.name = 'default';
  docks.set('meetings', v2Layout());
  assert.deepEqual([storage.items[V1], storage.items[V2]], [one, two]);
  assert.deepEqual(docks.get('meetings'), v1Layout());
});

test('a damaged v1 layout, or one naming only unknown sections, opens Default as designed and leaves v2 alone', () => {
  const two = JSON.stringify(v2Layout());
  const unknown = JSON.stringify({ panes: [{ id: 'p1', tabs: ['mtg-people'], active: 'mtg-people', w: 300, collapsed: false }, { id: 'p2', tabs: ['mtg-meeting'], active: 'mtg-meeting', w: 900, collapsed: true }], max: null });
  for (const bad of ['{"panes":[{"id":"p1","tabs":["mtg-list"', 'null', '[]', '{"panes":"x"}', unknown]) {
    const { docks, storage, view } = meetingsDocks({ [V1]: bad, [V2]: two, 'codemie.meetings.wide': 'true' });
    assert.deepEqual(docks.get('meetings'), normalizeDock(MEETING_SECTIONS_DOCK, null), bad);
    // Drawing needs every section of the definition, and no other.
    assert.deepEqual(docks.get('meetings').panes.flatMap(p => p.tabs), ['mtg-list', 'mtg-notes', 'mtg-transcript', 'mtg-tasks', 'mtg-files']);
    assert.deepEqual([storage.items[V1], storage.items[V2]], [bad, two], 'nothing is written by reading');
    view.name = 'compact';
    assert.deepEqual(docks.get('meetings'), v2Layout());
    assert.deepEqual([storage.items[V1], storage.items[V2]], [bad, two]);
  }
  // A v2 layout stored under v1 by mistake: its list is kept, the meeting section is not known.
  const { docks } = meetingsDocks({ [V1]: two });
  assert.deepEqual(docks.get('meetings').panes.map(p => p.tabs), [['mtg-list', 'mtg-notes', 'mtg-transcript', 'mtg-tasks', 'mtg-files']]);
});

test('without a v1 layout the old hidden list collapses Default’s list; without a v2 layout Compact takes the list from v1', () => {
  // The original's fallback: `codemie.meetings.wide`.
  const wide = meetingsDocks({ 'codemie.meetings.wide': 'true' });
  assert.equal(paneOf(wide.docks.get('meetings'), 'mtg-list').collapsed, true);
  assert.deepEqual(wide.docks.get('meetings').panes.map(p => p.tabs), MEETING_SECTIONS_DOCK.initial);
  assert.equal(wide.storage.items[V1], undefined, 'read, not written');
  assert.equal(paneOf(meetingsDocks({ 'codemie.meetings.wide': 'false' }).docks.get('meetings'), 'mtg-list').collapsed, false);
  assert.deepEqual(meetingsDocks().docks.get('meetings'), normalizeDock(MEETING_SECTIONS_DOCK, null));
  // A stored v1 layout wins over it.
  const stored = meetingsDocks({ [V1]: JSON.stringify(normalizeDock(MEETING_SECTIONS_DOCK, null)), 'codemie.meetings.wide': 'true' });
  assert.equal(paneOf(stored.docks.get('meetings'), 'mtg-list').collapsed, false);
  // Compact with no v2 layout: the list's width and fold from v1, or the old hidden list.
  const one = { ...v1Layout(), panes: v1Layout().panes.map(p => (p.tabs.includes('mtg-list') ? { ...p, w: 377 } : p)) };
  const compact = meetingsDocks({ [V1]: JSON.stringify(one) }, { name: 'compact' });
  const list = paneOf(compact.docks.get('meetings'), 'mtg-list');
  assert.deepEqual([list.collapsed, list.w, compact.docks.get('meetings').panes.map(p => p.tabs)], [true, 377, MEETINGS_DOCK.initial]);
  assert.deepEqual(Object.keys(compact.storage.items), [V1], 'v1 is read, and nothing is written');
  assert.equal(compact.storage.items[V1], JSON.stringify(one));
  const old = meetingsDocks({ 'codemie.meetings.wide': 'true' }, { name: 'compact' });
  assert.equal(paneOf(old.docks.get('meetings'), 'mtg-list').collapsed, true);
  // Once Compact has a v2 layout, v1 no longer reaches it.
  const both = meetingsDocks({ [V1]: JSON.stringify(one), [V2]: JSON.stringify(normalizeDock(MEETINGS_DOCK, null)) }, { name: 'compact' });
  assert.equal(paneOf(both.docks.get('meetings'), 'mtg-list').collapsed, false);
});
