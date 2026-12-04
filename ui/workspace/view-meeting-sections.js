// The Meetings page's meeting, in both views (spec 2026-12-03 § 1): its header (the title once,
// when and the people as faces, Review and ⋯, a slim progress line during a run) and its Notes,
// Transcript, Tasks and Files; before there is a transcript the section shown holds the explainer
// alone. Default draws the original page sections (`meetingSections`): the list and the four
// meeting sections, which can sit side by side, with the header once, above the first section
// holding a meeting section. Compact (`meetings`) keeps its own two sections, the list and the
// meeting, and draws the same header and the same four as tabs inside the meeting's section, with
// smaller text (workspace.css). The list, page context and header pieces come from
// view-meetings.js. Pure: `ctx` as view-meetings.js describes it, with `ctx.taskTarget.label` for
// the active task provider's name.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { avatar, button } from './ui.js';
import { activateTab, normalizeDock, paneOf, visibleTabs } from './dock-model.js';
import { renderDock } from './dock-view.js';
import { MEETING_SECTIONS, hasTranscript, tasksByMeeting } from './meetings-model.js';
import { tasksOf } from './tasks-model.js';
import { dotsSummary, explainer, filesTab, meetingContext, menu, minutesAlone, minutesLinks, notesTab, peopleList, plural, transcriptTab } from './view-meeting-tabs.js';
import { sectionTasks } from './view-meeting-tasks.js';
import { MEETINGS_DOCK, emptyDetail, headTitle, hideMenuItems, knHeaderPill, legacyMeetingsLayout, list, pageOf, pluginChips, pluginLine, runLine, selectedOf, slotsOf } from './view-meetings.js';
import { FILE_MANAGER } from './platform.js';

/** The original sections, under the original layout key (version 1, so no `version`): the list,
 *  pinned to Today as "From your meetings" (the `meetings` widget), and the meeting's four
 *  sections, `mtg-<section>` for each of `MEETING_SECTIONS`. */
export const MEETING_SECTIONS_DOCK = {
  title: 'Meetings',
  tabs: {
    'mtg-list': { title: 'Meetings', icon: 'meetings', min: 260, w: 340, pin: 'meetings', pinTitle: 'From your meetings' },
    'mtg-notes': { title: 'Notes', icon: 'note', min: 340, w: 760 },
    'mtg-transcript': { title: 'Transcript', icon: 'transcript', min: 320, w: 520 },
    'mtg-tasks': { title: 'Tasks', icon: 'tasks', min: 300, w: 420 },
    'mtg-files': { title: 'Files', icon: 'folder', min: 300, w: 420 },
  },
  initial: [['mtg-list'], ['mtg-notes', 'mtg-transcript', 'mtg-tasks', 'mtg-files']],
};

const LINE_MAX = 300;

/** A plugin's text as one line of up to 300 characters. */
export function minutesLine(text) {
  const line = String(text ?? '').replace(/\s+/g, ' ').trim();
  return line.length > LINE_MAX ? `${line.slice(0, LINE_MAX - 1)}…` : line;
}

/** Each line plugins give (`call.minutes`) while the meeting's notes are being made, as the
 *  original drew it: `lines`, never Compact's `minutes`, which are read from the HTML differently. */
function minutesLines(slots, m) {
  if (m.run?.kind !== 'meeting_notes') return '';
  return slots.flatMap(x => (x.lines || []).map(t => pluginLine(x, minutesLine(t)))).join('');
}

/** The people in the header: up to four faces and "N people"; the popover lists who they are. */
function peopleStack(p, mc) {
  if (!mc.people.length) return '';
  const faces = mc.people.slice(0, 4).map(x => avatar({ name: x.name, size: 22, seed: String(x.address || x.name).toLowerCase() })).join('');
  const label = plural(mc.people.length, 'person', 'people');
  return `<details class="ws-menu ws-mtg-stack" data-menu="people-${e(mc.m.id)}"><summary class="ws-mtg-stack-sum" aria-label="${e(label)}" title="Who was invited"><span class="ws-mtg-faces">${faces}</span><span>${e(label)}</span></summary><div class="ws-menu-panel ws-mtg-people-pop">${peopleList(p, mc, 'data-action="meeting-tab" data-tab="tasks"')}</div></details>`;
}

/** The meeting's ⋯, in the header. */
function sectionsMenu(p, mc, slots) {
  const { m } = mc;
  const id = { 'data-id': m.id };
  // The document Notes shows (none while it shows a plugin's minutes, which can't be deleted).
  const view = mc.minutes.some(x => x.id === p.v.docView?.[m.id]) ? null : mc.docs.find(x => x.id === p.v.docView?.[m.id]) || mc.main;
  // A plugin's ⋯ items for this meeting (`call.menu`), each run in its own page.
  const fromPlugins = slots.flatMap(x => x.menu.map((label, i) => [label, 'plugin-call-menu', { 'data-plugin-id': x.plugin, 'data-index': String(i) }, 'puzzle']));
  return menu(`meeting-${m.id}`, dotsSummary('More for this meeting'), [
    ...hideMenuItems(m, p.v.hidden),
    '-',
    mc.r.folder ? [`Show folder in ${FILE_MANAGER}`, 'meeting-reveal', id, 'folder-open'] : null,
    mc.r.folder ? ['Copy folder path', 'meeting-copy-folder', id, 'copy'] : null,
    mc.saved && mc.fromTeams && !mc.imported ? ['Download again from Teams', 'meeting-download', id, 'refresh'] : null,
    ['available', 'downloaded', 'ready', 'failed'].includes(m.state) ? ['Make notes with…', 'meeting-make-notes', id, 'sparkles'] : null,
    m.ended && ['blocked', 'none', 'offline', 'available', 'downloaded'].includes(m.state) ? ['Import a transcript file…', 'meeting-import', id, 'upload'] : null,
    m.ev ? ['Show in calendar', 'meeting-calendar', id, 'calendar'] : null,
    fromPlugins.length ? '-' : null,
    ...fromPlugins,
    view ? '-' : null,
    view ? [`Delete “${view.name}”…`, 'doc-delete', { ...id, 'data-doc': view.id }, 'trash', true] : null,
  ]);
}

/** The meeting's header: its title part with the people as faces, Review while no open section
 *  shows Tasks (`p.tasksShown`), in Compact (`knowledge`) the Knowledge pill in place of the
 *  Knowledge plugin's chips, plugins' chips and ⋯, then a slim progress line during a run and
 *  plugins' lines. */
function sectionsHeader(p, mc, { knowledge = false } = {}) {
  const { m } = mc;
  const slots = slotsOf(p, m);
  const review = mc.review.length && !p.tasksShown && hasTranscript(m) ? button(`Review ${plural(mc.review.length, 'task')}`, { action: 'meeting-tab', size: 'sm', attrs: { 'data-tab': 'tasks' } }) : '';
  const kn = knowledge ? knHeaderPill(p, mc) : '';
  const chips = kn ? slots.filter(x => x.plugin !== 'obsidian') : slots;
  return `<div class="ws-mtg-meeting" data-meeting="${e(m.id)}">
    <header class="ws-mtg-head">
      <div class="ws-mtg-head-title">${headTitle(p, mc, peopleStack(p, mc))}<div class="ws-actions">${review}${kn}${pluginChips(chips)}${sectionsMenu(p, mc, slots)}</div></div>
    </header>
    ${runLine(p, mc)}${minutesLines(slots, m)}
  </div>`;
}

const SECTION_BODIES = { notes: notesTab, transcript: transcriptTab, tasks: sectionTasks, files: filesTab };
/** A meeting section of the page (`mtg-notes` …), not the list. */
const meetingTab = id => id !== 'mtg-list' && Object.hasOwn(MEETING_SECTIONS_DOCK.tabs, id);

/** The body of meeting section `section` (`notes` …): meeting `mc`'s, or, with none, what to do.
 *  Before a transcript the meeting has no sections to show: the `first` one open says why, with
 *  the meeting's tasks and Add a task, and any other says it waits for the transcript. */
function sectionBody(p, mc, section, first) {
  const body = !mc ? `<div class="ws-mtg-detail-empty">${emptyDetail(p.s)}</div>`
    : hasTranscript(mc.m) ? SECTION_BODIES[section](p, mc)
      : first ? minutesAlone(p, mc) || `<div class="ws-mtg-panel-alone">${minutesLinks(p, mc)}${explainer(p, mc)}${sectionTasks(p, mc, { alone: true })}</div>`
        : `<p class="ws-hint ws-muted ws-mtg-wait">Nothing here until the meeting has a transcript.</p>`;
  return `<div class="ws-mtg-detail"${mc ? ` data-meeting="${e(mc.m.id)}"` : ''} data-panel="${section}">${body}</div>`;
}

/** Default's Meetings page in its sections as `ctx.dock` (`{layouts, locked}`) has them; without a
 *  stored layout, the designed one showing the section chosen last (`state.meetings.pane`). */
export function meetingSections(s, ctx = {}) {
  const p = pageOf(s, { ...ctx, taskLabel: ctx.taskTarget?.label });
  // Only the active provider's tasks, wherever the page shows or counts them.
  p.tasksBy = tasksByMeeting({ records: tasksOf(s) });
  const selected = selectedOf(p);
  p.selectedId = selected?.id || null;
  const layout = ctx.dock?.layouts?.meetings || activateTab(normalizeDock(MEETING_SECTIONS_DOCK, null), `mtg-${MEETING_SECTIONS.includes(p.v.pane) ? p.v.pane : 'notes'}`);
  p.listHidden = !!paneOf(layout, 'mtg-list')?.collapsed;
  p.tasksShown = visibleTabs(layout).includes('mtg-tasks');
  const mc = selected ? meetingContext(p, selected) : null;
  // The header shows once, above the first open section holding a meeting section; the banners go
  // there too, or above the first open section when no meeting section is open.
  const head = layout.panes.find(x => !x.collapsed && x.tabs.some(meetingTab));
  const top = head || layout.panes.find(x => !x.collapsed);
  const header = `${ctx.banners || ''}${head && mc ? sectionsHeader(p, mc) : ''}`;
  // Only Tasks counts: the tasks to review.
  const counts = mc && hasTranscript(mc.m) ? { 'mtg-tasks': mc.review.length } : {};
  return renderDock('meetings', MEETING_SECTIONS_DOCK, layout, id => (id === 'mtg-list' ? list(p) : sectionBody(p, mc, id.slice(4), id === head?.active)), {
    locked: !!ctx.dock?.locked,
    before: pane => (pane.id === top?.id && header ? `<div class="ws-mtg-top">${header}</div>` : ''),
    count: id => counts[id],
  });
}

/** Compact's tabs for the meeting's four sections, as Default's section tabs name them, with the
 *  tasks to review counted on Tasks: drawn in the meeting section's own strip, in place of its
 *  one section tab ("Meeting"), so the strip keeps its ‹ › and ⋯ and there is one row of tabs.
 *  `body` is the id of the section's body, which the tab shown labels. */
function sectionTabs(mc, pane, body) {
  const n = hasTranscript(mc.m) ? mc.review.length : 0;
  const html = MEETING_SECTIONS.map(section => {
    const t = MEETING_SECTIONS_DOCK.tabs[`mtg-${section}`];
    const on = section === pane;
    const count = section === 'tasks' && n ? `<span class="ws-tab-count">${e(n)}</span>` : '';
    return `<button type="button" class="ws-mtg-sec-tab" role="tab" id="mtg-sec-tab-${section}" data-action="meeting-tab" data-tab="${section}" aria-selected="${on}" tabindex="${on ? 0 : -1}"${on ? ` aria-controls="${e(body)}"` : ''}>${icon(t.icon)}<span>${e(t.title)}</span>${count}</button>`;
  }).join('');
  return { html, label: 'Meeting sections', labelledby: `mtg-sec-tab-${pane}` };
}

/** Compact's meeting section: the tab shown (`state.meetings.pane`, Notes when none is chosen),
 *  as Default draws it in its section. `body` is the id of the section body when the meeting
 *  shares its page section, where the strip holds the dock tabs: the four tabs then sit in a row
 *  at the top of the meeting, under them. */
function meetingSection(p, mc, pane, body = null) {
  if (!mc) return `<section class="ws-mtg-meeting-section">${sectionBody(p, null, 'notes', true)}</section>`;
  const row = body ? (t => `<div class="ws-mtg-sec-row" role="tablist" aria-label="${e(t.label)}">${t.html}</div>`)(sectionTabs(mc, pane, body)) : '';
  return `<section class="ws-mtg-meeting-section" data-meeting="${e(mc.m.id)}" data-pane="${pane}">${row}${sectionBody(p, mc, pane, true)}</section>`;
}

/** Compact's Meetings page in its two sections (the list and the meeting) as `ctx.dock`
 *  (`{layouts, locked}`) has them, or as designed. As in Default, the banners and the header sit
 *  above the meeting section's strip, which holds the four tabs while the meeting is alone in it
 *  (in a row at the top of the meeting when the list shares its section). */
export function meetings(s, ctx = {}) {
  const p = pageOf(s, { ...ctx, taskLabel: ctx.taskTarget?.label || ctx.taskLabel });
  // Only the active provider's tasks, as in Default.
  p.tasksBy = tasksByMeeting({ records: tasksOf(s) });
  const selected = selectedOf(p);
  p.selectedId = selected?.id || null;
  const layout = ctx.dock?.layouts?.meetings || normalizeDock(MEETINGS_DOCK, null);
  p.listHidden = !!paneOf(layout, 'mtg-list')?.collapsed;
  const mc = selected ? meetingContext(p, selected) : null;
  const pane = MEETING_SECTIONS.includes(p.v.pane) ? p.v.pane : 'notes';
  p.tasksShown = pane === 'tasks';
  // The meeting's own section, alone in its page section: there the four tabs replace its tab.
  const alone = x => !x.collapsed && x.tabs.length === 1 && x.tabs[0] === 'mtg-meeting';
  const banners = ctx.banners || '';
  const top = layout.panes.find(alone) || layout.panes.find(x => !x.collapsed && x.tabs.includes('mtg-meeting')) || layout.panes.find(x => !x.collapsed);
  const header = `${banners}${mc && top?.tabs.includes('mtg-meeting') ? sectionsHeader(p, mc, { knowledge: true }) : ''}`;
  // The meeting sharing its page section (the list merged into it): its tabs go in a row.
  const shared = layout.panes.find(x => !x.collapsed && x.tabs.includes('mtg-meeting') && !alone(x));
  const body = shared ? `dock-meetings-${shared.id}-body` : null;
  return renderDock('meetings', MEETINGS_DOCK, layout, id => (id === 'mtg-list' ? list(p) : meetingSection(p, mc, pane, body)), {
    locked: !!ctx.dock?.locked,
    before: x => (x.id === top?.id && header ? `<div class="ws-mtg-top">${header}</div>` : ''),
    tabs: (x, body) => (mc && alone(x) ? sectionTabs(mc, pane, body) : null),
  });
}

/** The Meetings sections `view` draws: Compact's, or the original ones. */
export const meetingsDockOf = view => (view === 'compact' ? MEETINGS_DOCK : MEETING_SECTIONS_DOCK);

/** What an older build left for `view`'s sections, when they have no layout of their own (see
 *  dock-model.js `loadDock`): for the original ones the old hidden list (`codemie.meetings.wide`),
 *  as the original read it; for Compact's the list's width and fold of the version 1 layout too.
 *  `pref(key, fallback)` reads a preference of this Mac. */
export function meetingsLegacyOf(view, pref) {
  const wide = pref('codemie.meetings.wide', 'false') === 'true';
  if (view === 'compact') return legacyMeetingsLayout(pref('codemie.layout.meetings.v1', null), wide);
  return wide ? { collapse: ['mtg-list'] } : null;
}
