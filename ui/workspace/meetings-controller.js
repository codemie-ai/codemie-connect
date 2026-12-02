// The Meetings controller (spec "Meetings page", 2026-11-23-meetings-view-design.md and
// 2026-12-01-compact-meetings-side-panel-design.md): opening a meeting from anywhere (`open`), the
// list (filters, search, folding days, hiding meetings, the row menu; its section collapses),
// selection and ↑/↓, Default's sections, Compact's summary tabs (Copy and Make in the strip), side
// panel and narrow tabs, Make notes (one meeting, for all, Try again), Check now, Download again,
// Import, speakers, the template and automatic notes, documents (view, Side by side, versions,
// main, delete, edit against the version it was opened on), files, and
// the right next step for every error. It keeps a per-meeting cache of `meeting_read` answers
// that a change of the meeting record's revision empties. app.js routes the `meeting-*` and
// `doc-*` actions here; everything it touches is injected, so node:test drives it without a
// browser. No optimistic updates: every change is an operation and the snapshot after it.
import { escapeHtml } from './store.js';
import { DEFAULT_FILTERS, meOf, tasksOf, taskStatus } from './tasks-model.js';
import { addedLine } from './task-target.js';
import { quoted } from './tasks-controller.js';
import { formatDate, formatTime } from './format.js';
import {
  MEETING_SECTIONS, callOfMeeting, comparedDocs, editDirty, failedNotesJob, hasTranscript, isHidden, laneFor, lineAt, linkPanel, listModel, listOrder, meetingItems, meetingTasks, paneForView, parseGlossary, readHidden, resolveTemplate, rulesOf, seriesOf, tabPart,
} from './meetings-model.js';
import { paneOf } from './dock-model.js';
import { importBody, makeNotesBody } from './view-meetings.js';
import { earlierVersion, meetingContext, plural, ticksOf, undoableOf } from './view-meeting-tabs.js';
import { PANEL, panelStore, panelTabs, savesPick } from './meeting-panel-model.js';
import { openingPanel, panelFacts, panelView, shownTab, summaryTabs } from './meeting-view-model.js';
import { viewOf } from './view-mode.js';

const IMPORT_MAX = 5 * 1024 * 1024;
const GLOSSARY_FOR_MS = 60_000;
/** How long Copy reads "Copied". */
const COPIED_MS = 1500;
/** The strip's ⋯, and Done in Side by side. */
const MENU = '.ws-mtg-strip > .ws-menu > summary';
const DONE = '.ws-mtg-strip [data-action="meeting-compare"]';
/** "Side panel" in the strip, and the open tab of the panel and of a narrow section. */
const PANEL_OPEN = '.ws-mtg-panel-open';
/** The transcript search, whose text and cursor a draw keeps. */
const SEARCH = '#meeting-transcript-search';
const SIDE_TAB = '.ws-mtg-side-tabs [role="tab"][aria-selected="true"]';
const NARROW_TAB = '.ws-mtg-narrow-tabs [role="tab"][aria-selected="true"]';
/** The first action item, else "+ Add". */
const FIRST_ITEM = ['.ws-mtg-items .ws-mtg-item-open, .ws-mtg-items .ws-mtg-item-title', '.ws-mtg-items [data-action="meeting-item-add-open"]'];
/** A friendly error that keeps the code the next step depends on. */
const problemOf = (code, message) => Object.assign(new Error(message), { code });
/** Problems of one meeting, which a batch goes on past, and how a summary says them. Any other
 *  problem (needs_choice, needs_login, permission_required, offline, …) would repeat for every
 *  meeting, so a batch stops at it. */
const ONE_MEETING = {
  folder_missing: 'its folder is gone',
  not_found: 'it’s no longer in your calendar',
  transcript_missing: 'Teams no longer has the transcript',
  transcript_blocked: 'its organizer’s Teams doesn’t share it',
};

/**
 * `state.meetings` is the page's view state (`newMeetingsView()`); `snap()` the snapshot;
 * `store.query(op, data)` a read-only operation; `mutate(op, data)` a fenced write that
 * re-renders; `render()` a re-render; `route(name, tab, path, {link})` navigation (it
 * writes the hash and calls `moved()`, but for a `link`, whose moves `open` counts itself); the
 * dialogs and `toast(message, tone, {label, run})`; `writeText` the clipboard; `downloadText(name,
 * text)` a file in Downloads; `focus(selectors)` focus after a render; `syncHash()` writes
 * the hash after a selection or pane change; `ensureClaudeChoice()` asks which
 * Claude writes (null when cancelled); `moveTask(id, status, {log})` the Tasks board's move;
 * `connect(capabilities)` a Microsoft sign-in for more access; `showEvent(id)` the calendar's
 * event card; `canRender(besides)` whether a read may re-render now, as no field (but the one
 * `besides` finds), dialog or drag is in use: where a late answer asks it before it takes the
 * focus, it asks before its own draw, which can take that field away; `panelInUse()` whether a
 * field of Compact's side panel is; `focusFree(within)` whether nothing has the focus but what is
 * in the place `within` finds, with no dialog open or press on (asked before a draw, too);
 * `renderFree()` a re-render that waits for a press or a dialog to end, but not for a field;
 * `choiceFree(select)` whether the page may be drawn now for a
 * choice made in the select `select` finds (that select may keep the focus; nothing else may be
 * in use: see `drawHeld`); `summaryInputs()` the plugins' call slots and the plugins installed
 * and on, for the summary tabs; `timer(fn, ms)` a delay;
 * `panel` what this device keeps of Compact's side panel (`panelStore`, in memory by default).
 * `dock` is the page's sections: `layout()`, `collapse(id, on)` (a section, or the one holding
 * tab `id`; it re-renders), `fold(id, on)` the same change stored without a draw, `visible()` the
 * tabs in view, and `show(id)` brings tab `id` into view in the section that holds it (the caller
 * re-renders). `view()` is the view drawn, `'default'`
 * (the original sections: Notes, Transcript, Tasks and Files, `state.meetings.pane` the one the
 * hash names) or `'compact'` (one meeting section with its side panel; there `pane` is the part of
 * the link the window started on until it is used, then `'summary'`).
 */
export function createMeetingsController({
  state, store, snap, mutate, render, route = async () => {}, openModal = () => null, confirmModal = () => {}, toast = () => {},
  writeText = async () => {}, downloadText = () => {}, focus = () => {}, setPref = () => {}, syncHash = () => {}, now = () => Date.now(),
  ensureClaudeChoice = async () => null, moveTask = null, connect = null, showEvent = null, canRender = () => true, panelInUse = () => false, choiceFree = () => false,
  focusFree = () => true, renderFree = render,
  summaryInputs = () => ({ slots: [], plugins: [] }), timer = (fn, ms) => setTimeout(fn, ms),
  dock = { layout: () => null, collapse: async () => false, fold: () => {}, visible: () => [], show: () => {} },
  view = () => viewOf(snap().settings),
  panel = panelStore(null),
  // The action items' "Add N to Tasks" and Undo, and Default's Accept and Accept all
  // (spec "The task target"): Connect's own board by default; app.js passes `activeTaskTarget`,
  // the active provider's.
  taskTarget = { label: 'Tasks', add: async () => ({ done: [], failed: [] }), undo: async () => ({ done: [], failed: [] }) },
}) {
  const v = () => state.meetings;
  /** Whether the page is Default's: the original sections. */
  const sections = () => view() === 'default';

  // ---------------------------------------------------------------- where the person is

  // Two counts of the person's moves: what the main area shows, and what Compact's side panel
  // does. Another page, view, meeting, section or pane moves both. An answer that comes late is
  // dropped when the count of what it changes has moved since its click, so it never takes anyone
  // back, also not after going away and coming back: a document to edit changes the main area, a
  // transcript line the panel, and one of another meeting both. So a panel tab doesn't cancel an
  // Edit still loading, nor a summary tab a time. Starting or ending Side by side, and choosing
  // its documents, move both; so do opening "+ Add" and a change in a field of the panel, for the
  // panel. Where one place shows both (Default, a narrow section) every move does, but in Default
  // those of Compact's parts aren't moves (`chose`). `note(part)` counts a change of where the
  // person is and answers the count of `part` (`main`, `side`; by default of both together);
  // every way into this controller calls it first and last, and app.js calls `moved()` when the
  // page changes, so no move is missed between two calls. `click(part)` is a move of its own: of two late answers for one part only the newest
  // counts.
  const moves = { main: 0, side: 0 };
  let at = '';
  const place = (route = state.route) => `${route}|${view()}|${v().selected}|${v().pane}`;
  function note(part = null) {
    const now = place();
    if (now !== at) {
      // The page that Compact's newest link opens isn't a move away from it.
      const opens = lastLink?.to === now && lastLink.side === moves.side;
      at = now;
      moves.main++;
      moves.side++;
      if (opens) lastLink.side = moves.side;
    }
    return part ? moves[part] : moves.main + moves.side;
  }
  function moved(part = null) {
    note();
    const one = sections() || v().narrow.on;
    for (const x of part && !one ? [part] : ['main', 'side']) moves[x]++;
    // The page was left: what comes after that doesn't choose the panel's tab again.
    if (state.route !== 'meetings') starting = null;
    return note(part);
  }
  const click = moved;
  /** The newest link or line Compact followed: `{id, to, side, line}`, its meeting, where a link
   *  goes (`place`; null for a time or a quote, which opens no page), the panel's moves then, and
   *  the line it names until that has been shown or dropped, or null. Null once a time without a
   *  line, or anything of these in Default, came after it. */
  let lastLink = null;
  /** Whether nothing has replaced `link`: no newer link or time, no move of the panel, and no other
   *  meeting, page or view, also when the person is back. */
  const follows = link => lastLink === link && note('side') === link.side;
  /** The line the newest link still waits to show stays the one to highlight (an older highlight's
   *  end may have cleared it), unless something replaced the link or its transcript couldn't be
   *  read: then nothing of it shows later. */
  function keepLine() {
    if (!lastLink || lastLink.line === null) return;
    const kept = follows(lastLink) && !data(lastLink.id).transcript?.error;
    v().focusLine = kept ? lastLink.line : null;
    if (!kept) lastLink.line = null;
  }
  /** What Compact shows was chosen (a version, Side by side or its documents, a tab of the panel),
   *  or its panel was typed in: a move of `part`, which `place` can't tell. In Default these aren't
   *  moves. */
  const chose = (part = null) => { if (!sections()) moved(part); };
  /** `fn` as a way into the controller: what it changes is noted when it starts and when it ends. */
  const way = fn => async (...args) => {
    note();
    try {
      return await fn(...args);
    } finally {
      note();
    }
  };
  const items = () => meetingItems(snap(), now());
  const item = id => items().find(m => m.id === id) || null;
  const record = id => snap().records.find(r => r.kind === 'meeting' && r.id === id) || null;
  const docOf = (id, docId) => (record(id)?.data?.docs || []).find(d => d.id === docId) || null;
  const titleOf = id => item(id)?.title || record(id)?.data?.title || 'this meeting';
  const missing = () => new Error('This meeting is no longer in your calendar. Refresh and try again.');
  /** The list as it shows now (the Needs you card and the days), and its rows in screen order. */
  const model = () => listModel(snap(), v(), { now: now(), zone: snap().settings?.timeZone || 'UTC' });
  const order = () => listOrder(model(), v());

  // ---------------------------------------------------------------- reads

  /** id → {rev, transcript, files, docs: {key: {text}|{error}}, pending}; `pending` maps the
   *  key of each read under way to its promise; `rev` is the meeting
   *  record's revision when it was read (a new revision empties it). */
  const cache = new Map();
  let glossaryRead = { at: 0, value: null, pending: false };
  const revOf = id => record(id)?.revision || '';
  function entry(id) {
    let c = cache.get(id);
    if (!c || c.rev !== revOf(id)) {
      c = { rev: revOf(id), transcript: undefined, files: undefined, docs: {}, pending: new Map() };
      cache.set(id, c);
    }
    return c;
  }
  /** What has been read for a meeting (nothing when its record changed since). */
  function data(id) {
    const c = cache.get(id);
    return c && c.rev === revOf(id) ? c : {};
  }
  /** The last transcript drawn in Compact: `{id, transcript}`. */
  let heard = null;
  /** `data`, as the page is drawn from it. While a field of Compact's side panel is in use, a
   *  transcript being read again shows as it was: a placeholder would take the search away, with
   *  the focus and what is typed next. */
  function reads(id) {
    const got = data(id);
    if (sections()) return got;
    if (got.transcript?.segments) heard = { id, transcript: got.transcript };
    else if (got.transcript === undefined && heard?.id === id && savedTranscript(item(id)) && panelInUse()) return { ...got, transcript: heard.transcript };
    return got;
  }
  const docKey = (docId, version) => (version ? `${docId}@${version}` : docId);

  /** Reads one part of a meeting folder into the cache; true when it read something new. A read
   *  of the same part already under way is shared: this caller waits for it and answers false,
   *  since the one that started it says what is new (so a page draws once for a read). When the
   *  record changed meanwhile (or Reload emptied the cache) that answer is for an older revision
   *  and is never kept; whoever waited for it gets the part as the record has it now
   *  (`caughtUp`). A read that failed is kept as its error, and asked for again only by a caller
   *  that asks for the part itself (`docText`, Reload). */
  async function read(id, key, request) {
    const c = entry(id);
    /** The record changed while this was read: the answer is an older revision's. */
    const stale = () => cache.get(id) !== c || c.rev !== revOf(id);
    const running = c.pending.get(key);
    if (running) {
      await running;
      return stale() ? caughtUp(id, key, request) : false;
    }
    const job = (async () => {
      let value;
      try {
        value = await store.query('meeting_read', { meetingId: id, ...request });
      } catch (err) {
        value = { error: { code: err?.code || 'error', message: err?.message || String(err) } };
      }
      if (cache.get(id) !== c) return false;
      if (key === 'transcript') c.transcript = value?.error ? value : { segments: Array.isArray(value?.segments) ? value.segments : [] };
      else if (key === 'files') c.files = value?.error ? value : { files: Array.isArray(value?.files) ? value.files : [] };
      else c.docs[key.slice(4)] = value?.error ? value : { text: String(value?.text ?? '') };
      return true;
    })();
    c.pending.set(key, job);
    let fresh;
    try {
      fresh = await job;
    } finally {
      c.pending.delete(key);
    }
    return stale() ? caughtUp(id, key, request) : fresh;
  }

  /** After a read that the record overtook: the part for the record as it is now. What is already
   *  there is taken as it is, an error too (a newer read ended first; nothing is asked again and
   *  this caller has nothing new); a read of it under way is waited for; with neither, it is
   *  read. The record can change again while this waits, so it looks again each time. */
  async function caughtUp(id, key, request) {
    for (;;) {
      const c = entry(id);
      const got = key === 'transcript' ? c.transcript : key === 'files' ? c.files : c.docs[key.slice(4)];
      if (got !== undefined) return false;
      const running = c.pending.get(key);
      if (!running) return read(id, key, request);
      await running;
    }
  }

  const glossary = () => glossaryRead.value;
  /** The glossary changed (Settings › Meetings): the next transcript read takes it again. */
  const forgetGlossary = () => { glossaryRead = { at: 0, value: null, pending: false }; };
  async function loadGlossary() {
    if (glossaryRead.pending || now() - glossaryRead.at < GLOSSARY_FOR_MS) return false;
    glossaryRead.pending = true;
    try {
      const answer = await store.query('meeting_text', { name: 'glossary' });
      glossaryRead = { at: now(), value: parseGlossary(answer?.text || ''), pending: false };
      return true;
    } catch {
      glossaryRead = { at: now(), value: null, pending: false };
      return false;
    }
  }

  /** The selected meeting, or the first in the list when there is none (or it is gone), with its
   *  side panel. Compact uses the part of the link the window started on (`pane`) here, once:
   *  a panel tab opens for the meeting the link names (one that is gone opens none), and for a
   *  `/tasks` link (`tasksLink`) the action items get the focus in the next draw (`drawn`). Before
   *  the draw, a link's line that something replaced is dropped (`keepLine`). */
  function ensureSelection() {
    note();
    const s = snap();
    const all = meetingItems(s, now());
    let tab = null;
    if (sections()) follow();
    else {
      tab = linkPanel(v().pane);
      v().pane = 'summary';
    }
    const tasks = v().tasksLink;
    v().tasksLink = false;
    if (!v().selected || !all.some(m => m.id === v().selected)) {
      leaveShown();
      v().selected = order()[0] || null;
      tab = null;
    }
    keepLine();
    followPanel();
    if (tab) {
      showPanel(v().selected, tab);
      v().focusColumn = tasks;
    }
    startAgain();
    // Side by side needs two documents: without them the list comes back.
    if (!sections() && v().compare && (record(v().selected)?.data?.docs || []).length < 2) endCompare();
    note();
    return v().selected;
  }

  // ---------------------------------------------------------------- Default's sections

  /** The meeting sections in view (`notes` …), in every page section. */
  const shownTabs = () => dock.visible().map(id => id.replace(/^mtg-/, '')).filter(tab => MEETING_SECTIONS.includes(tab));
  /** Brings meeting section `tab` into view, in the page section that holds it. */
  const showTab = tab => dock.show(`mtg-${tab}`);

  /**
   * In Default the section the hash names follows the page's sections: the one meeting section
   * `fresh` brought into view (chosen, moved or expanded there), or, when the one named last is
   * out of view (or none is named yet), the first meeting section in view. Nothing is brought
   * into view, so the stored layout stays as it is.
   */
  function follow(fresh = []) {
    note();
    if (!sections()) return;
    const shown = shownTabs();
    const came = fresh.map(id => id.replace(/^mtg-/, '')).filter(tab => shown.includes(tab));
    if (came.length === 1) v().pane = came[0];
    else if (shown.length && !shown.includes(v().pane)) v().pane = shown[0];
    note();
  }

  /** The window started on a link: in Default the section it names is brought into view (Notes
   *  for `/summary`); with none, or one unknown, the stored layout decides (`follow`). */
  function arrive() {
    if (!sections()) return;
    const pane = paneForView(v().pane, 'default');
    Object.assign(v(), { pane, tasksLink: false });
    if (pane) showTab(pane);
    note();
  }

  /**
   * The view changed to `next` (app.js calls this once, before it draws the new view). Default
   * opens Notes, or the section of a narrow section's tab, and brings it into view; a wide
   * section's panel doesn't count. Compact opens the panel tab of Default's section for this
   * meeting, or the summary from Notes, and moves no focus. Either shows the document the other
   * did: from a plugin's minutes or a document not made yet, Default keeps its own. An open edit
   * of the meeting shown opens with its document: in Default's Notes, or in place in Compact,
   * where a narrow section shows Summary. The selected meeting, its filters, the edit and the
   * version read stay (Versions' row closes); nothing is saved or drawn here. Side by side has
   * ended by now (`leaveView`). Before the page first opens, each view still opens its own way.
   */
  function changeView(next) {
    moved();
    const view = v();
    const { selected: id, pane } = view;
    const ed = view.editing?.meetingId === id ? view.editing : null;
    view.versionsFor = null;
    if (ed) showDoc(id, ed.docId);
    if (next === 'default') {
      const doc = summaryDoc(id);
      if (doc) showDoc(id, doc.id);
      view.pane = pane && paneForView(ed ? 'notes' : tabPart(shownPanel()?.narrowTab ?? 'summary'), next);
      if (view.pane) showTab(view.pane);
    } else {
      const doc = notesDoc(id);
      const key = doc && tabForDoc(id, doc.id);
      if (key) view.summaryTab = { ...view.summaryTab, [id]: key };
      const tab = linkPanel(pane);
      if (tab) showPanel(id, tab);
      if (ed || !tab) showMain();
      view.pane = pane && paneForView(pane, next);
    }
    note();
  }

  /**
   * The view is about to change (app.js calls this while the old view is still the one drawn,
   * before `changeView`): Side by side ends in the view being left, with what the person ending
   * it there would get, the list's section opened again when Side by side had folded it, but
   * stored without a draw. Each view has its own list, so nothing of it is carried over.
   */
  function leaveView() {
    endCompare();
  }

  /** Ends Side by side, with the list as it was before, stored without a draw. */
  function endCompare() {
    const view = v();
    if (!view.compare) return;
    view.compare = false;
    if (view.listBefore === false && listSection()?.collapsed) dock.fold('mtg-list', false);
  }

  /** In Compact a link, a time or another tab or meeting ends Side by side first, as a move
   *  (the caller draws). Default keeps it on. */
  function leaveCompare() {
    if (sections() || !v().compare) return;
    moved();
    endCompare();
  }

  // ---------------------------------------------------------------- the side panel

  /** Meeting `id` as the panel's rules take it (meeting-view-model.js `panelView`), or null. */
  function panelOf(id) {
    const m = item(id);
    if (!m) return null;
    const s = snap();
    const { slots, plugins } = summaryInputs();
    const p = { s, v: v(), panelSaved: panel.get(), callSlots: slots, plugins, reads: () => ({}), rules: rulesOf(s) };
    return { p, mc: meetingContext(p, m) };
  }

  /** What Compact shows of the meeting shown (`panelView`), or null without one. */
  function shownPanel() {
    const of = panelOf(v().selected);
    return of && panelView(of.p, of.mc);
  }

  /** The panel that started on a tab while plugins could still say they have minutes, which would
   *  start it on another: `{panel, answered, due}`, the `v.panel` it made, the plugins that have
   *  answered for its meeting since, and whether one brought minutes. Null once that is settled:
   *  the panel was used (`panelUsed`), or the page was left (`moved`). `v.panel` is a new object
   *  after each choice of what it shows. */
  let starting = null;

  /** Once another meeting shows in Compact: its own panel, and the narrow tab that stays. What
   *  comes while it is open changes neither: before a transcript, whose one column has no tabs,
   *  Summary is the narrow tab and still is when the transcript comes. Only minutes that were
   *  still being asked for then choose the panel's tab again (`startAgain`). */
  function followPanel() {
    const view = v();
    if (sections() || (view.panel?.id ?? null) === view.selected) return;
    const of = panelOf(view.selected);
    view.panel = of && openingPanel(of.p, of.mc);
    view.narrow = { ...view.narrow, now: of && !hasTranscript(of.mc.m) && view.narrow.tab !== 'summary' ? 'summary' : null };
    // Its "+ Add" is open on a task sent from it.
    if (view.addSent[view.selected]) view.addOpen = true;
    const facts = of && panelFacts(of.p, of.mc);
    starting = facts?.has && !facts.made ? { panel: view.panel, answered: new Set(), due: false } : null;
  }

  /** An event on `el` in the page, before anything is done with it (app.js calls this for each
   *  click, key and input): in the side panel it is a use of it, whatever is there, and
   *  settles the tab it started on. It isn't a move (`chose` says which uses are). What shows or
   *  hides the panel from outside it, and a time, settle it where they are handled. */
  function panelUsed(el) {
    if (el?.closest?.('.ws-mtg-side')) starting = null;
  }

  /** The divider was used, which is outside the panel: as any use of it. It only makes room, and
   *  isn't a move. */
  function dividerUsed() {
    starting = null;
  }

  /** Plugin `plugin` has answered for the meeting whose call is `call` for the first time since
   *  the host began to show it (the host's `onAnswer`), maybe with nothing. With several plugins
   *  each one's first answer counts, until one brings minutes that have a summary tab. Not while
   *  a field of the panel is in use: then the tab stays. Nothing changes before the next draw. */
  function slotsAnswered(plugin, call) {
    const of = starting && !starting.answered.has(plugin) && panelOf(starting.panel.id);
    if (!of || callOfMeeting(of.mc.m)?.name !== call) return;
    starting.answered.add(plugin);
    const own = { ...of.p, callSlots: of.p.callSlots.filter(x => x.plugin === plugin) };
    if (!panelFacts(own, of.mc).made) return;
    if (panelInUse()) starting = null;
    else starting.due = true;
  }

  /** The page is about to be drawn: the panel's tab is chosen again, once, when the minutes it
   *  started without have come (`slotsAnswered`). It stays, for good, when the panel was used
   *  (`panelUsed`), opened or closed, the person chose a narrow tab or a time, something opened a
   *  tab (`showPanel`), the page was left, a document has come, or a field of the panel is in use.
   *  Nothing is saved. */
  function startAgain() {
    if (!starting || sections()) return;
    const { panel: made, due } = starting;
    const of = v().panel === made ? panelOf(v().selected) : null;
    const still = of && !of.mc.docs.length;
    if (!still || due) starting = null;
    if (still && due && !panelInUse()) v().panel = openingPanel(of.p, of.mc);
  }

  /** The panel (`v.panel`) whose tab was opened by `showPanel` since the section was last measured,
   *  if it has narrow tabs: the section may be narrow already. */
  let opened = null;

  /** Opens panel tab `tab` of meeting `id`, the one shown, for this meeting only: nothing is saved
   *  and the caller draws. A tab it doesn't have opens nothing. */
  function showPanel(id, tab) {
    followPanel();
    const view = v();
    const tabs = panelTabs(hasTranscript(item(id)));
    if (view.panel?.id !== id || !tabs.includes(tab)) return;
    view.panel = { id, tab, show: true };
    opened = tabs.length > 1 ? view.panel : null;
    if (view.narrow.on && tabs.length > 1) view.narrow = { ...view.narrow, now: tab };
  }

  /** The person picks the panel's tab `tab`, which is saved where it is the one notes open on. */
  function pickPanelTab(tab) {
    const { p, mc } = panelOf(v().selected);
    v().panel = { ...v().panel, tab };
    if (savesPick(panelFacts(p, mc))) panel.set({ tab });
  }

  /** The person picks a tab in the panel. */
  async function choosePanelTab(tab) {
    if (!shownPanel()?.tabs.includes(tab)) return;
    chose('side');
    pickPanelTab(tab);
    await render();
    focus(SIDE_TAB);
  }

  /** The person picks a tab of a narrow section's one row: Summary saves nothing. */
  async function chooseNarrowTab(tab) {
    const tabs = shownPanel()?.tabs || [];
    if (tabs.length < 2 || (tab !== 'summary' && !tabs.includes(tab))) return;
    chose();
    starting = null;
    v().narrow = { ...v().narrow, tab, now: null };
    if (tab !== 'summary') pickPanelTab(tab);
    await render();
    focus(NARROW_TAB);
  }

  /** × and "Side panel": the panel closes or opens, in every meeting. */
  async function openPanel(open) {
    chose('side');
    v().panel = { ...v().panel, show: false };
    panel.set({ open });
    await render();
    focus(open ? SIDE_TAB : PANEL_OPEN);
  }

  /** The main area was asked for: a narrow section shows Summary, as if it was picked. */
  function showMain() {
    opened = null;
    v().narrow = { ...v().narrow, tab: 'summary', now: null };
  }

  /** The meeting's section is `width` px wide now: answers whether it just became narrow or wide.
   *  Narrow starts on Summary, or on the tab opened for this meeting since the last measurement
   *  (a link at the start, or after the section changed on another page). Nothing is drawn here,
   *  and it isn't a move. Compact's Side by side, which can make the section wide itself, shows
   *  nothing narrow: what it ends in is measured then. */
  function resized(width) {
    const view = v();
    const on = width < PANEL.narrow;
    const tab = opened && opened === view.panel ? opened.tab : null;
    opened = null;
    if ((view.compare && !sections()) || on === view.narrow.on) return false;
    view.narrow = { on, tab: 'summary', now: on ? tab : null };
    return true;
  }

  /** What a narrow section shows: `summary` or a tab of the panel. */
  const narrowTab = () => shownPanel()?.narrowTab ?? 'summary';

  /** The page shows what it does since the section became narrow or wide (`resized`), without a
   *  draw: what wasn't read is, and is drawn once nothing is in use, unless the person moved on. */
  async function crossed() {
    const at = note('main');
    if (!await load()) return;
    if (!held && note('main') === at) held = { select: ':not(*)', at };
    await drawHeld();
  }

  /** A person's tasks in Compact's people popover: Action items, for this meeting only. */
  async function showItems(id) {
    leaveCompare();
    chose('side');
    showPanel(id, 'items');
    await rerender();
    focus(FIRST_ITEM, { scroll: true });
  }

  /** What resetting the page's layout resets beside it (dock-controller.js `extra`): in Compact all
   *  that is saved of the panel, and what the panel shows with it, as when the meeting opens. Null
   *  in Default. */
  function panelLayout() {
    if (sections()) return null;
    return {
      get: panel.get,
      reset: () => { panel.reset(); panelAnew(); },
      restore: saved => { panel.reset(); panel.set(saved); panelAnew(); },
    };
  }

  /** What is saved of the panel was reset or put back: a move there. On the page it shows that at
   *  once, for good, as any use of it does; from another page, when the meeting opens again. */
  function panelAnew() {
    chose('side');
    v().panel = null;
    if (state.route !== 'meetings') return;
    followPanel();
    starting = null;
  }

  /** Whether the transcript is where a line of it can be shown: in Compact on screen, in Default
   *  the section the hash names. */
  const transcriptShown = () => (sections() ? v().pane === 'transcript' : !!shownPanel() && onScreen().includes('transcript'));

  // ---------------------------------------------------------------- Versions

  /** Versions' row closes, and its document shows its current version. Only Compact opens it. */
  function closeVersions() {
    const view = v();
    if (view.versionsFor) delete view.version[view.versionsFor];
    view.versionsFor = null;
  }

  /** Another meeting is about to show: Versions closes, and Compact's Side by side ends. */
  function leaveShown() {
    closeVersions();
    leaveCompare();
  }

  /** The version of a document that Copy and Save a copy take: the earlier one shown, or null for
   *  the current one, as in each column of Compact's Side by side. Default takes the version
   *  chosen, as it always did. */
  function versionShown(id, docId) {
    const chosen = Number(v().version[`${id}:${docId}`]) || null;
    if (sections()) return chosen;
    const doc = docOf(id, docId);
    return !v().compare && doc && earlierVersion({ v: v() }, { id }, doc) ? chosen : null;
  }

  // ---------------------------------------------------------------- the summary tabs

  /** Meeting `id`'s summary tabs and the one shown (meeting-view-model.js `summaryTabs`). */
  function tabsFor(id) {
    const m = item(id);
    if (!m) return { tabs: [], more: [], tab: null };
    const s = snap();
    const mc = meetingContext({ s, reads: () => ({}), rules: rulesOf(s) }, m);
    const { tabs, more } = summaryTabs(s, mc, summaryInputs());
    return { tabs, more, tab: shownTab(tabs, more, v().summaryTab?.[id]) };
  }

  /** The key of meeting `id`'s summary tab with document `docId`, also under More ▾, or null. */
  function tabForDoc(id, docId) {
    const { tabs, more } = tabsFor(id);
    return [...tabs, ...more].find(t => t.doc?.id === docId)?.key ?? null;
  }

  /** Document `docId` is the one meeting `id` shows: its summary tab, and in Notes. One that is
   *  gone changes neither. */
  function showDoc(id, docId) {
    if (!docOf(id, docId)) return;
    const view = v();
    view.docView = { ...view.docView, [id]: docId };
    const key = tabForDoc(id, docId);
    if (key) view.summaryTab = { ...view.summaryTab, [id]: key };
  }

  /** The summary tab Compact last drew: `{id, key}`. */
  let tabDrawn = null;

  /** The document on the summary tab that shows for meeting `id`, or null. A tab nobody chose is
   *  the one last drawn: the plugin's minutes it may show are gone once the page is left. */
  function summaryDoc(id) {
    const { tabs, more, tab } = tabsFor(id);
    const chosen = !!tab && tab.key === v().summaryTab?.[id];
    const last = !chosen && tabDrawn?.id === id ? [...tabs, ...more].find(t => t.key === tabDrawn.key) : null;
    return (last || tab)?.doc || null;
  }

  /** The document Default's Notes shows for meeting `id`, or null. */
  function notesDoc(id) {
    const { docs = [], main } = record(id)?.data || {};
    return docs.find(d => d.id === v().docView[id]) || docs.find(d => d.id === main) || docs[0] || null;
  }

  /** Summary tab `key` shown for meeting `id`, in the summary: another document's closes Versions.
   *  Choosing a tab is a move in the main area: a late document to edit doesn't take the person
   *  back from it. */
  async function showSummaryTab(id, key) {
    leaveCompare();
    moved('main');
    const view = v();
    view.summaryTab = { ...view.summaryTab, [id]: key };
    if (view.versionsFor !== `${id}:${tabsFor(id).tab?.doc?.id}`) closeVersions();
    view.pane = 'summary';
    showMain();
    await rerender();
    focusShownTab(id);
  }

  /** Focus on the summary tab shown for `id`: its button, or More ▾ when it sits under that menu
   *  (its item is hidden in the closed menu, so focus would be lost); or the editor in its place. */
  function focusShownTab(id) {
    if (v().editing?.meetingId === id) return focus('#meeting-doc-editor');
    const { more, tab } = tabsFor(id);
    if (tab && more.some(t => t.key === tab.key)) return focus('.ws-mtg-tabs .ws-mtg-more');
    return focus('.ws-mtg-tabs [aria-selected="true"]');
  }

  /** Copies the shown tab's text (its document's Markdown in the version shown, or a plugin's
   *  minutes), then the button reads "Copied" for a moment. */
  async function copyTab(id, key) {
    const { tabs, more } = tabsFor(id);
    const tab = [...tabs, ...more].find(t => t.key === key);
    if (!tab) return;
    const text = tab.doc ? await docText(id, tab.doc.id, versionShown(id, tab.doc.id)) : tab.text;
    if (!text) return;
    await writeText(text);
    const mark = `${id}:${key}`;
    v().copied = mark;
    await render();
    timer(async () => {
      if (v().copied !== mark) return;
      v().copied = null;
      await render();
    }, COPIED_MS);
  }

  /** The list's section collapsed (`on`) or expanded; it re-renders. */
  const collapseList = on => dock.collapse('mtg-list', on);
  const listSection = () => {
    const layout = dock.layout();
    return layout ? paneOf(layout, 'mtg-list') : null;
  };

  /** What of the meeting shown is on screen, as far as it is read: Default's sections in view
   *  (`notes` …); in Compact `summary` for the main area, and the panel's tab while it shows. A
   *  narrow section shows one of them, and Side by side hides the panel. */
  function onScreen() {
    if (sections()) return shownTabs();
    const { open, tab, narrowTab } = shownPanel();
    if (v().compare) return ['summary'];
    if (narrowTab !== 'summary') return [narrowTab];
    return open && !v().narrow.on ? ['summary', tab] : ['summary'];
  }

  /** Whether meeting `m`'s transcript is saved, so there is one to read. */
  const savedTranscript = m => ['downloaded', 'ready', 'failed'].includes(m.state) && !!m.rec?.data?.folder;

  /** Reads what is on screen and isn't read yet, then re-renders once: the transcript once saved
   *  (the summary and the tasks use it too), the glossary for Transcript, the files for Files, the
   *  documents Default's Notes shows, and the summary's: the tab's document in the version shown,
   *  or the two in Side by side. Answers whether it waited for a read that it didn't draw. */
  async function load() {
    if (state.route !== 'meetings') return false;
    const id = v().selected;
    const m = id && item(id);
    if (!m) return false;
    const rec = m.rec?.data || {};
    const saved = savedTranscript(m);
    const c = entry(id);
    const panes = onScreen();
    const jobs = [];
    if (saved && c.transcript === undefined) jobs.push(read(id, 'transcript', { part: 'transcript' }));
    if (panes.includes('transcript')) jobs.push(loadGlossary());
    if (panes.includes('files') && rec.folder && c.files === undefined) jobs.push(read(id, 'files', { part: 'files' }));
    if (panes.includes('summary') && saved) {
      const compared = v().compare ? comparedDocs(rec.docs || [], rec.main, v(), id) : [];
      const doc = tabsFor(id).tab?.doc;
      for (const { id: docId } of compared.length ? compared : doc ? [doc] : []) {
        const version = compared.length ? null : versionShown(id, docId);
        const key = docKey(docId, version);
        if (c.docs[key] === undefined) jobs.push(read(id, `doc:${key}`, { part: 'doc', docId, ...(version ? { version } : {}) }));
      }
    }
    if (panes.includes('notes') && saved) {
      const docs = rec.docs || [];
      const view = docs.find(d => d.id === v().docView[id]) || docs.find(d => d.id === rec.main) || docs[0];
      const shown = v().compare && docs.length > 1 ? comparedDocs(docs, rec.main, v(), id) : view ? [view] : [];
      for (const doc of shown) if (doc && c.docs[doc.id] === undefined) jobs.push(read(id, `doc:${doc.id}`, { part: 'doc', docId: doc.id }));
      const version = view && Number(v().version[`${id}:${view.id}`]);
      if (version && c.docs[docKey(view.id, version)] === undefined) jobs.push(read(id, `doc:${docKey(view.id, version)}`, { part: 'doc', docId: view.id, version }));
    }
    if (!jobs.length) return false;
    const results = await Promise.all(jobs);
    // A draw keeps the focus, text and cursor of Compact's transcript search.
    if (results.some(Boolean) && state.route === 'meetings' && canRender(sections() ? null : SEARCH)) {
      await render();
      return false;
    }
    return true;
  }

  /** The draw a choice still waits for, once what it chose is read: its select, and the count of
   *  moves in the main area then. */
  let held = null;

  /** Draws what Compact's select `select` (a selector) chose: a version, or a document in Side by
   *  side. The select keeps the focus, and `load` draws nothing while any field has it
   *  (`canRender`), so what was read is drawn here, or held while the page is in use. */
  async function drawChosen(select) {
    const at = note('main');
    const loading = sections() ? false : load();
    await render();
    if (!await loading) return;
    if (note('main') === at) held = { select, at };
    await drawHeld();
  }

  /** Draws what a choice read, if it is still waiting, once the page is free (`choiceFree`). app.js
   *  calls it when a field, a dialog or a press ends. Dropped once the person moved on. */
  async function drawHeld() {
    if (held && note('main') !== held.at) held = null;
    if (!held || !choiceFree(held.select)) return;
    held = null;
    await render();
  }

  /** The page was just drawn, with everything read so far: no choice waits any more, and the
   *  action items a `/tasks` link opened get the focus. `adds` is the
   *  meeting whose "+ Add" is on screen: a refused task it shows is as any draft from now on, unless
   *  another meeting's newer one is kept, which it never replaces. Answers the line Compact shows
   *  for the first time, or null: the page scrolls to it now and never again. */
  function drawn(adds = null) {
    held = null;
    let fresh = null;
    const view = v();
    if (!sections()) tabDrawn = { id: view.selected, key: tabsFor(view.selected).tab?.key };
    // The newest link's line was drawn now: a section collapsed or behind another tab isn't.
    if (lastLink && transcriptShown() && dock.visible().includes('mtg-meeting') && data(lastLink.id).transcript?.segments?.[lastLink.line]) {
      fresh = lastLink.line;
      lastLink.line = null;
    }
    if (view.focusColumn) {
      view.focusColumn = false;
      focus(FIRST_ITEM, { scroll: true });
    }
    const sent = adds !== null && !sections() && !view.addDraft ? view.addSent[adds] : null;
    if (!sent || sent.saving) return fresh;
    delete view.addSent[adds];
    view.addDraft = { id: adds, text: sent.text, owner: sent.owner };
    return fresh;
  }

  /** The text of a document as shown (an earlier version while one is read), read if needed. */
  async function docText(id, docId, version = null) {
    const c = entry(id);
    const key = docKey(docId, version);
    if (!c.docs[key] || c.docs[key].error) await read(id, `doc:${key}`, { part: 'doc', docId, ...(version ? { version } : {}) });
    const got = entry(id).docs[key];
    if (!got || got.error) throw problemOf(got?.error?.code || 'error', got?.error?.message || 'This document couldn’t be read.');
    return got.text;
  }

  // ---------------------------------------------------------------- navigation

  async function rerender() {
    syncHash();
    await render();
  }

  /** Opens a meeting on the Meetings page (Today, the calendar, a task, a notification, a link):
   *  the filter switches when it doesn't show the meeting, `line` highlights a transcript line and
   *  `docId` is the document to show. In Compact another meeting opens with its own side panel;
   *  `pane` opens a tab of the panel for this meeting alone (`linkPanel`), else a narrow section
   *  shows Summary. An open edit of the meeting stays, which a document link says; otherwise its
   *  document shows, in the current version.
   *  `/tasks` moves the focus to the first action item, and a line to itself. In Default, as in
   *  the original: `pane` opens (with none, the same meeting keeps its pane and another opens on
   *  Notes), and the section it settles on is brought into view (one already there changes
   *  nothing). */
  async function open(id, pane = null, line = null, { docId = null } = {}) {
    const m = item(id);
    if (!m) {
      toast('This meeting is no longer in your calendar.', 'error');
      return;
    }
    const view = v();
    const same = view.selected === id;
    if (!same) leave(view.selected);
    leaveCompare();
    lastLink = null;
    const compact = !sections();
    const tab = compact ? linkPanel(pane) : null;
    // In the meeting shown, a move of what the link changes; another meeting is one of both.
    if (compact && same) moved(tab ? 'side' : 'main');
    const resolvedPane = compact ? 'summary' : paneForView(pane, 'default') || (same && MEETING_SECTIONS.includes(view.pane) ? view.pane : 'notes');
    Object.assign(view, laneFor(m, view.filter, view.showNone), {
      q: '', selected: id,
      pane: resolvedPane,
      tasksLink: false,
      focusLine: Number.isInteger(line) ? line : null,
    });
    if (!same || Number.isInteger(line)) Object.assign(view, { tq: '', speaker: '' });
    if (!same) view.peopleAll = null;
    if (compact && !tab) showMain();
    followPanel();
    if (tab) showPanel(id, tab);
    if (docId && compact && view.editing?.meetingId === id) toast('Save or cancel your edit first.', 'info');
    else if (docId && docOf(id, docId)) {
      if (compact) {
        closeVersions();
        delete view.version[`${id}:${docId}`];
      }
      showDoc(id, docId);
    }
    // A meeting opened from elsewhere shows in the list: its day (or the card) unfolds.
    const shown = model();
    const day = shown.days.find(d => d.items.some(x => x.id === id));
    if (day && view.folded[day.key]) view.folded = Object.fromEntries(Object.entries(view.folded).filter(([k]) => k !== day.key));
    if (shown.needs.some(x => x.id === id)) view.needsFolded = false;
    const row = `[data-action="meeting-select"][data-id="${quoted(id)}"]`;
    if (!compact) {
      showTab(resolvedPane);
      await route('meetings');
      focus([row]);
      return;
    }
    const link = { id, to: place('meetings'), side: note('side'), line: view.focusLine };
    const [names, at] = [link.line !== null, `#meeting-line-${line}`];
    lastLink = link;
    await route('meetings', undefined, null, { link: true });
    // Something came after it, also while the page opened: the focus is that one's.
    if (!follows(link)) return;
    if (tab === 'items') focus(FIRST_ITEM, { scroll: true });
    else focus(names && link.line === null ? [at, row] : [row]);
    if (link.line !== null && tab === 'transcript' && savedTranscript(m)) await showLate(link);
  }

  /** Shows the line `link` still waits for once its transcript is read (the page needs it too),
   *  with the focus. The draw that shows the line is never over a field in use: then the line
   *  waits for the next draw, which takes no focus. */
  async function showLate(link) {
    const { id, line } = link;
    if (data(id).transcript === undefined) await read(id, 'transcript', { part: 'transcript' });
    if (!follows(link)) return;
    const failed = !!data(id).transcript?.error;
    keepLine();
    if (!canRender()) return;
    if (failed || link.line !== null) await render();
    if (!failed && follows(link)) focus(`#meeting-line-${line}`);
  }

  /** A meeting opened by a link that may name no section (a task's "Open meeting", a plugin's
   *  folder link): with none, Default asks for Notes, as the original's `openMeeting` did; an
   *  explicit null, and Compact, are `open`'s own rules. */
  const openMeeting = (id, pane, line = null, options = {}) => open(id, pane === undefined && sections() ? 'notes' : pane ?? null, line, options);

  /** Makes `id` the open meeting, with its own side panel in Compact (in Default the section stays,
   *  so one can be read across meetings), without the last one's transcript search, speaker, line
   *  and guest list. */
  function pick(id) {
    const view = v();
    if (view.selected === id) return;
    leave(view.selected);
    Object.assign(view, { selected: id, tq: '', speaker: '', focusLine: null, peopleAll: null }, sections() ? {} : { pane: 'summary' });
    followPanel();
  }

  async function select(id) {
    pick(id);
    await rerender();
  }

  /** Side by side takes the list's room: its section collapses, unless it holds the meeting (in
   *  Default, the notes) too, and opens again afterwards unless it was collapsed before. The fold
   *  draws the page, and that draw may be the one that changes the view (`leaveView` ends Side
   *  by side then): everything is decided before it, and nothing is done after it. */
  async function setCompare(on) {
    const view = v();
    if (!!on === !!view.compare) return;
    view.compare = !!on;
    const list = listSection();
    if (on) {
      view.listBefore = !list || list.collapsed || list.tabs.includes(sections() ? 'mtg-notes' : 'mtg-meeting');
      if (!view.listBefore) await collapseList(true);
    } else if (view.listBefore === false && list?.collapsed) await collapseList(false);
  }

  /** The person starts or ends Side by side. In Compact it starts with document `docId`, the one
   *  shown, on the left and focus on Done; ended, focus is on ⋯, and the summary tab and the side
   *  panel are as they were. A view change during its draw moves no focus. */
  async function sideBySide(on, id, docId = null) {
    const view = v();
    chose();
    const compact = !sections();
    if (compact && on && docId) view.docView = { ...view.docView, [id]: docId };
    const at = note();
    await setCompare(on);
    await render();
    if (compact && note() === at) focus(on ? DONE : MENU);
  }

  /** The tab ←/→ goes to from `from` among `tabs`, around the ends. */
  const nextTab = (tabs, from, key) => tabs[(tabs.indexOf(from) + (key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length];

  /** ↑/↓ on the list moves the selection (not while typing, in a dialog or in the meeting); ←/→
   *  move between the summary tabs, the panel's and a narrow section's; Esc ends Side by side, and
   *  in a narrow section goes back to Summary. */
  async function key(ev) {
    if (ev.key === 'Escape' && v().rowMenu) {
      v().rowMenu = null;
      await render();
      return true;
    }
    // These are Compact's, not Default's.
    if (!sections() && ev.key === 'Escape' && !ev.metaKey && !ev.ctrlKey && !ev.altKey && !ev.shiftKey) {
      const { compare, selected } = v();
      // A wide section is always on Summary.
      const back = compare || (shownPanel()?.narrowTab ?? 'summary') !== 'summary';
      // Not while typing, in a dialog or in an open menu (which Escape closes first).
      if (!back || ev.target?.closest?.('input, textarea, select, dialog, details[open], [contenteditable]')) return false;
      ev.preventDefault?.();
      if (compare) await sideBySide(false, selected);
      else await chooseNarrowTab('summary');
      return true;
    }
    if (!sections() && ['ArrowLeft', 'ArrowRight'].includes(ev.key) && !ev.metaKey && !ev.ctrlKey && !ev.altKey) {
      const side = ev.target?.closest?.('.ws-mtg-side-tabs [role=tab]');
      const narrow = !side && ev.target?.closest?.('.ws-mtg-narrow-tabs [role=tab]');
      if (side || narrow) {
        const tabs = [...(narrow ? ['summary'] : []), ...(shownPanel()?.tabs || [])];
        if (tabs.length < 2) return false;
        ev.preventDefault?.();
        const next = nextTab(tabs, (side || narrow).dataset.tab, ev.key);
        await (side ? choosePanelTab(next) : chooseNarrowTab(next));
        return true;
      }
    }
    // ←/→ on a tab, or on More ▾ (closed: an open menu keeps its own keys).
    if (!sections() && ['ArrowLeft', 'ArrowRight'].includes(ev.key) && !ev.metaKey && !ev.ctrlKey && !ev.altKey && ev.target?.closest?.('.ws-mtg-tabs [role=tab], .ws-mtg-tabs .ws-mtg-more') && !ev.target.closest('details[open]')) {
      const id = v().selected;
      const { tabs, more, tab } = tabsFor(id);
      const all = [...tabs, ...more];
      if (all.length < 2) return false;
      ev.preventDefault?.();
      // From the tab that has focus (the first visible one can be the Tab stop while a More tab
      // is shown), else the one shown.
      const fromKey = ev.target.closest('.ws-mtg-tabs [role=tab]')?.dataset?.key;
      const from = all.findIndex(t => t.key === fromKey);
      const at = from >= 0 ? from : Math.max(0, all.findIndex(t => t.key === tab?.key));
      const next = all[(at + (ev.key === 'ArrowRight' ? 1 : -1) + all.length) % all.length];
      await showSummaryTab(id, next.key);
      return true;
    }
    // "/" opens the search field (not while typing somewhere).
    if (ev.key === '/' && !ev.metaKey && !ev.ctrlKey && !ev.altKey) {
      if (ev.target?.closest?.('input, textarea, select, dialog, [contenteditable]')) return false;
      ev.preventDefault?.();
      v().searchOpen = true;
      await render();
      focus('#meetings-search');
      return true;
    }
    if (!['ArrowDown', 'ArrowUp'].includes(ev.key) || ev.metaKey || ev.ctrlKey || ev.altKey || ev.shiftKey) return false;
    const target = ev.target;
    // Not while typing, in a dialog or an open menu, nor in another section than the list.
    if (target?.closest?.('input, textarea, select, dialog, details[open]') || (target?.closest?.('.ws-dock') && !target.closest('.ws-mtg-list'))) return false;
    const view = v();
    const rows = order();
    if (!rows.length) return false;
    ev.preventDefault?.();
    const step = ev.key === 'ArrowDown' ? 1 : -1;
    const at = rows.indexOf(view.selected);
    let next = rows[at < 0 ? 0 : Math.max(0, Math.min(rows.length - 1, at + step))];
    if (at < 0) {
      // The open meeting sits in a folded day (or the folded card): go on from there.
      const all = listOrder(model(), { ...view, folded: {}, needsFolded: false });
      const from = all.indexOf(view.selected);
      const shown = new Set(rows);
      const ahead = from < 0 ? [] : step > 0 ? all.slice(from + 1) : all.slice(0, from).reverse();
      next = ahead.find(id => shown.has(id)) || (from < 0 ? rows[0] : step > 0 ? rows.at(-1) : rows[0]);
    }
    if (next !== view.selected) await select(next);
    focus([`[data-action="meeting-select"][data-id="${quoted(next)}"]`]);
    return true;
  }

  // ---------------------------------------------------------------- hiding and the row menu

  /** Keeps the hidden meetings in the view state and the window's preference. */
  function saveHidden(next) {
    v().hidden = readHidden(next);
    setPref('codemie.meetings.hidden', JSON.stringify(v().hidden));
  }

  /** The open meeting just left the list: the next row of `before` opens, else the one above. */
  function moveOff(before) {
    const view = v();
    const gone = id => isHidden(item(id), view.hidden);
    if (view.showHidden || !gone(view.selected)) return;
    const at = before.indexOf(view.selected);
    const next = before.slice(at + 1).find(id => !gone(id)) || before.slice(0, Math.max(0, at)).reverse().find(id => !gone(id)) || null;
    pick(next);
  }

  /** Hides a meeting, or every meeting of its series, from the list; Undo puts it back. */
  async function hide(id, { series = false } = {}) {
    const m = item(id);
    if (!m) return;
    const key = series ? seriesOf(m) : null;
    if (series && !key) return;
    const before = order();
    const prev = v().hidden;
    saveHidden(series ? { ...prev, series: [...prev.series, key] } : { ...prev, ids: [...prev.ids, id] });
    moveOff(before);
    await rerender();
    toast(series ? `Every “${m.title}” is hidden` : `Hidden from the list: “${m.title}”`, 'info', {
      label: 'Undo',
      // Takes back this hide only: meetings hidden since stay hidden.
      run: async () => {
        const now = v().hidden;
        saveHidden(series ? { ...now, series: now.series.filter(x => x !== key) } : { ...now, ids: now.ids.filter(x => x !== id) });
        pick(id);
        await rerender();
      },
    });
  }

  /** Shows a meeting again, with its series when that is what hid it. */
  async function unhide(id) {
    const m = item(id);
    const prev = v().hidden;
    const key = seriesOf(m);
    saveHidden({ ids: prev.ids.filter(x => x !== id), series: prev.series.filter(x => x !== key) });
    await rerender();
    toast(key && prev.series.includes(key) ? `Every “${m?.title || titleOf(id)}” is back in the list` : `Back in the list: “${m?.title || titleOf(id)}”`, 'success');
  }

  /** Right-click on a row: its menu, at the pointer. */
  async function contextMenu(id, x, y) {
    if (!item(id)) return;
    v().rowMenu = { id, x: Number(x) || 0, y: Number(y) || 0 };
    await render();
  }

  // ---------------------------------------------------------------- errors and Claude

  /** Runs an AI operation; when no Claude is chosen yet, asks once and runs it again. */
  async function withChoice(run) {
    try {
      return await run();
    } catch (err) {
      if (err?.code !== 'needs_choice' && err?.class !== 'needs_choice') throw err;
      if (await ensureClaudeChoice()) return run();
      throw problemOf('needs_choice', 'Choose which Claude writes your meeting notes.');
    }
  }

  /** The way on from an error, as a toast with the action that fixes it; other errors go on. */
  function problem(err, id) {
    switch (err?.code) {
      case 'needs_choice':
        return toast('Choose which Claude writes your meeting notes.', 'error', { label: 'Open Settings › AI', run: () => route('settings', 'ai') });
      case 'folder_missing':
        return toast(`The folder of “${titleOf(id)}” is gone.`, 'error', id && record(id)?.data?.transcriptIds?.length && !record(id)?.data?.imported ? { label: 'Download again', run: () => download(id) } : { label: 'Import', run: () => importDialog(id) });
      case 'folder_unwritable':
        return toast(err.message || 'Connect can’t write to the meetings folder.', 'error', { label: 'Open Settings › Meetings', run: () => route('settings', 'meetings-transcripts') });
      case 'transcript_missing':
        return toast(err.message || 'Teams no longer has this transcript. Import the file instead.', 'error', { label: 'Import', run: () => importDialog(id) });
      case 'transcript_blocked':
        return toast(err.message || 'The organizer’s Teams doesn’t share this transcript.', 'error', { label: 'Import', run: () => importDialog(id) });
      case 'permission_required':
        return toast('Connect needs your permission to read Teams transcripts.', 'error', connect ? { label: 'Turn on', run: () => transcriptsOn() } : null);
      case 'needs_login':
        // A meeting operation answers needs_login for the Microsoft account (target(),
        // active_workspace); only an error that carries Claude's class is Claude's sign-in.
        if (err.class === 'needs_login') return toast(err.message || 'Claude needs you to sign in again.', 'error', { label: 'Open Settings › AI', run: () => route('settings', 'ai') });
        return toast(err.message || 'Microsoft 365 needs you to sign in again.', 'error', { label: 'Sign in to Microsoft', run: () => (connect ? connect([]) : route('settings', 'microsoft')) });
      default:
        throw err;
    }
  }

  /** Runs a step; a failure shows its next step. True only when it worked, so a success toast
   *  can never follow a failure. */
  async function guarded(id, run) {
    try {
      await run();
      return true;
    } catch (err) {
      problem(err, id);
      return false;
    }
  }

  // ---------------------------------------------------------------- notes

  /** Queues notes for one meeting; `batch` marks one of Make notes for all, which native claims
   *  after the person's own Claude requests (a draft asked for meanwhile goes first). */
  async function makeNotes(id, { templateId, wishes = '', findTasks = true, remember = false, batch = false }) {
    if (!templateId) throw new Error('Choose a note template.');
    return withChoice(() => mutate('meeting_notes', { meetingId: id, templateId, wishes, findTasks, remember, ...(batch ? { batch: true } : {}) }));
  }

  const formOptions = f => ({
    templateId: String(f.get('template') || ''),
    wishes: String(f.get('wishes') || '').trim(),
    findTasks: f.get('findTasks') === 'on',
    remember: f.get('remember') === 'on',
  });

  function makeNotesDialog(id) {
    const m = item(id);
    if (!m) throw missing();
    const s = snap();
    const zone = s.settings.timeZone;
    const docs = m.rec?.data?.docs || [];
    const dialog = openModal({
      title: docs.length ? 'Another summary' : 'Make notes',
      subtitle: `${m.title} · ${formatDate(m.start, zone, { weekday: 'short', month: 'short', day: 'numeric' })}, ${formatTime(m.start, zone)}`,
      body: makeNotesBody(s, m, { now: now(), reads: data }),
      submit: 'Make notes', variant: 'magic', size: 'lg',
      // The dialog closes with the click: the progress line shows at once (a preview). Native's
      // answer brings the toast, or the problem's toast with the way on.
      onSubmit: f => {
        const options = formOptions(f);
        if (!options.templateId) throw new Error('Choose a note template.');
        const name = (s.noteTemplates || []).find(t => t.id === options.templateId)?.name || 'notes';
        guarded(id, () => makeNotes(id, options)).then(queued => {
          if (queued) toast(docs.length ? `Making “${name}” next to your notes` : `Making ${name} for “${m.title}”`, 'success');
        });
      },
    });
    dialog?.classList?.add('ws-mtg-make-modal');
    return dialog;
  }

  /** Runs `run` for each meeting of a batch (Make notes for all, Check all). A problem of one
   *  meeting (`ONE_MEETING`) is noted and the rest go on; any other would repeat for every
   *  meeting (no Claude chosen, signed out, no permission, offline): its fix shows and the rest
   *  stop. `{done, skipped: [{m, err}], stopped}`. */
  async function eachMeeting(items, run) {
    const out = { done: 0, skipped: [], stopped: null };
    for (const m of items) {
      try {
        await run(m);
        out.done++;
      } catch (err) {
        if (ONE_MEETING[err?.code]) {
          out.skipped.push({ m, err });
          continue;
        }
        out.stopped = err;
        try {
          problem(err, m.id);
        } catch {
          toast(err?.message || String(err), 'error');
        }
        break;
      }
    }
    return out;
  }

  /** What a batch did, in one toast: all of it, some of it (and which meetings need the person,
   *  with a way to open them), or none of it. Nothing after a stop but the count queued before
   *  it: the stop's own fix is already showing. */
  function batchToast({ done, skipped, stopped }, total, { verb, noun, all }) {
    if (stopped) {
      if (done) toast(`${verb} ${done} of ${plural(total, noun)}. The others wait until that’s fixed.`, 'info');
      return;
    }
    if (!skipped.length) {
      if (done) toast(all(done), 'success');
      return;
    }
    const names = skipped.slice(0, 3).map(x => `“${x.m.title}”`).join(', ') + (skipped.length > 3 ? ` and ${skipped.length - 3} more` : '');
    const whys = [...new Set(skipped.map(x => ONE_MEETING[x.err.code]))];
    const why = whys.length === 1 ? whys[0] : 'each has its reason on the meeting';
    const need = `${plural(skipped.length, 'meeting')} ${skipped.length === 1 ? 'needs' : 'need'} you: ${names} (${why}).`;
    const first = skipped[0].m.id;
    const action = { label: skipped.length === 1 ? 'Open it' : 'Open the first', run: () => open(first) };
    if (done) toast(`${verb} ${done} of ${plural(total, noun)} · ${skipped.length === 1 ? '1 needs you' : `${skipped.length} need you`}: ${names} (${why}).`, 'info', action);
    else toast(`${verb === 'Making notes for' ? 'No notes were started' : 'Nothing was checked'} · ${need}`, 'error', action);
  }

  /** Make notes for every transcript without notes, each with its own template. */
  async function makeAll() {
    const s = snap();
    const rules = rulesOf(s);
    // What the Needs you card's "Make notes for N" counts: its transcripts without notes, so a
    // search or a hidden meeting narrows the run as it narrows the label.
    const todo = model().needs.filter(m => (m.state === 'available' || m.state === 'downloaded') && !m.run && !m.paused);
    const result = await eachMeeting(todo, m => makeNotes(m.id, { templateId: resolveTemplate(m.ev, m.rec, s, rules).id, wishes: '', findTasks: true, remember: false, batch: true }));
    batchToast(result, todo.length, { verb: 'Making notes for', noun: 'meeting', all: n => `Making notes for ${plural(n, 'meeting')}. Each uses its own template.` });
  }

  async function retry(id) {
    const m = item(id);
    if (!m) throw missing();
    const job = failedNotesJob(snap(), id);
    const templateId = job?.payload?.templateId || resolveTemplate(m.ev, m.rec, snap()).id;
    await makeNotes(id, { templateId, wishes: job?.payload?.wishes || '', findTasks: job?.payload?.findTasks !== false, remember: false });
    toast(`Trying “${m.title}” again`, 'success');
  }

  async function download(id) {
    await mutate('meeting_download', { meetingId: id });
    toast(`Getting the transcript of “${titleOf(id)}” from Teams`, 'success');
  }

  // ---------------------------------------------------------------- import

  function wireDrop(dialog) {
    const input = dialog?.querySelector?.('input[type=file]');
    const zone = dialog?.querySelector?.('[data-drop-file]');
    const label = dialog?.querySelector?.('.ws-mtg-drop-file');
    if (!input || !zone || !label) return;
    const show = () => {
      const file = input.files?.[0];
      label.hidden = !file;
      zone.classList.toggle('ws-mtg-has-file', !!file);
      if (file) label.textContent = `${file.name} · ${Math.max(1, Math.round(file.size / 1024))} KB`;
    };
    input.addEventListener('change', show);
    zone.addEventListener('dragover', ev => { ev.preventDefault(); zone.classList.add('ws-mtg-over'); });
    zone.addEventListener('dragleave', () => zone.classList.remove('ws-mtg-over'));
    zone.addEventListener('drop', ev => {
      ev.preventDefault();
      zone.classList.remove('ws-mtg-over');
      if (ev.dataTransfer?.files?.length) {
        input.files = ev.dataTransfer.files;
        show();
      }
    });
  }

  function importDialog(id) {
    const m = id ? item(id) : null;
    const dialog = openModal({
      title: 'Import a transcript', subtitle: 'For a meeting Teams won’t give you, or one recorded elsewhere.', size: 'md', submit: 'Import',
      body: importBody(snap(), m, { now: now() }),
      onSubmit: async f => {
        const meetingId = String(f.get('meetingId') || '');
        const file = f.get('file');
        if (!meetingId) throw new Error('Choose the meeting this transcript belongs to.');
        if (!file || typeof file === 'string' || !file.name) throw new Error('Choose a .vtt or .txt file.');
        if (!/\.(vtt|txt)$/i.test(file.name)) throw new Error('Import a Teams .vtt or a .txt transcript.');
        if (file.size > IMPORT_MAX) throw new Error('This file is larger than 5 MB. Import a smaller transcript.');
        await mutate('meeting_import', { meetingId, fileName: file.name, text: await file.text() });
        toast(`Imported ${file.name}. Check the speakers, then make notes.`, 'success');
        await open(meetingId, 'transcript');
      },
    });
    wireDrop(dialog);
    return dialog;
  }

  // ---------------------------------------------------------------- documents

  /** Edits started so far: a document that loads late opens no edit once another has started. */
  let edits = 0;

  /** Asks before the open edit's unsaved text goes. `run` does it, with the dialog still open (so
   *  an error shows there); Compact's `closed(done)` follows once the dialog is gone, `done` when
   *  `run` worked: nothing on the page can take focus before that. */
  function askDiscard(run, closed = null) {
    let done = false;
    return confirmModal({
      title: 'Discard your changes?', text: 'Your edit to these notes isn’t saved.', confirm: 'Discard', variant: 'danger', initialFocus: 'cancel',
      onConfirm: async () => { await run(); done = true; },
      ...(closed ? { onClose: () => closed(done) } : {}),
    });
  }

  /** Opens the editor on a document once its text is read. The answer is dropped when the person
   *  moved on meanwhile (as for a transcript line), clicked Edit again, or another edit started,
   *  even one closed since. In Default an edit open at the click is replaced, as Edit always did.
   *  In Compact the editor is in the summary's place: Edit on the document already being edited
   *  shows it, and unsaved text of another edit is asked about first, at the click and again when
   *  the text is there. `agreed` is what the person chose to discard (`{ed, draft}`): that edit
   *  stays until the new one opens, and text typed in it meanwhile is asked about too. */
  function startEdit(id, docId, agreed = null) {
    const doc = docOf(id, docId);
    if (!doc) throw new Error('This document is no longer there.');
    const clicked = click('main');
    const started = edits;
    const open = v().editing;
    if (!sections() && open?.meetingId === id && open.docId === docId) return showEditor();
    const asks = () => {
      const ed = v().editing;
      return !sections() && editDirty(ed) && !(agreed?.ed === ed && agreed.draft === ed.draft);
    };
    const ask = () => {
      const ed = v().editing;
      const unsaved = { ed, draft: ed.draft };
      let at = clicked;
      return askDiscard(async () => {
        // Moved on behind the dialog: nothing to open, so nothing is discarded.
        if (note('main') !== at) return;
        const opening = startEdit(id, docId, unsaved);
        // Its own click isn't a move: after a failed read, Discard can be pressed again. Taken
        // before the read ends, so a move meanwhile still counts.
        at = note('main');
        await opening;
      }, done => {
        // Closed without a new edit: an answer still on its way opens none.
        if (!done) click('main');
        else if (v().editing && v().editing !== ed) focus('#meeting-doc-editor');
      });
    };
    if (asks()) return ask();
    return docText(id, docId).then(text => {
      if (note('main') !== clicked || edits !== started) return undefined;
      if (asks()) return ask();
      edits++;
      v().editing = { meetingId: id, docId, name: doc.name, version: doc.version, rev: doc.rev, created: doc.createdAt, draft: text, original: text, conflict: null, mine: null };
      return showEditor({ late: true });
    });
  }

  /** The open edit on screen, with the focus in it: in Compact in the main area, on its document's
   *  tab, and not in Side by side nor with Versions open. One that opens `late` there takes no
   *  focus from a field the person went on to use, also one that goes with this draw (a narrow
   *  section's panel, Versions' select). */
  async function showEditor({ late = false } = {}) {
    const free = !late || sections() || canRender();
    if (!sections()) {
      const { meetingId, docId } = v().editing;
      closeVersions();
      showDoc(meetingId, docId);
      v().pane = 'summary';
      showMain();
      syncHash();
      await setCompare(false);
    }
    await render();
    return free ? focus('#meeting-doc-editor') : undefined;
  }

  /** Edit `ed` ends. In Compact its document, in its current version (the one edited), is the
   *  summary tab its meeting shows, and when the person is still `here()`, the summary shows.
   *  Answers whether focus goes to Edit then (`focusEdit`, once drawn). */
  function endEdit(ed, here = () => true) {
    v().editing = null;
    if (sections()) return false;
    delete v().version[`${ed.meetingId}:${ed.docId}`];
    showDoc(ed.meetingId, ed.docId);
    if (!here() || v().selected !== ed.meetingId) return false;
    v().pane = 'summary';
    showMain();
    syncHash();
    return true;
  }

  /** Focus on the strip's Edit after `ed` ended, or on the summary tab when its document is gone. */
  function focusEdit(ed) {
    if (!docOf(ed.meetingId, ed.docId)) return focusShownTab(ed.meetingId);
    return focus('.ws-mtg-strip [data-action="meeting-edit-tab"]');
  }

  /** Whether Cancel asks before it closes edit `ed`: in Compact when text would be lost. Default
   *  asks as it always did: when the draft differs from the document's text, while that is read;
   *  and when "Your earlier edit" would go. */
  function asksToCancel(ed) {
    if (!sections()) return editDirty(ed);
    if (ed?.mine) return true;
    const text = ed ? data(ed.meetingId).docs?.[ed.docId]?.text : null;
    return text !== undefined && text !== null && ed.draft !== text;
  }

  /** Closes edit `ed` without saving it: in Compact while it is still the open one; Default closes
   *  the one open, as it always did. Answers as `endEdit`. */
  async function cancelEdit(ed) {
    const open = v().editing;
    const back = !!open && (sections() || open === ed) && endEdit(open);
    await render();
    if (back) focusEdit(ed);
    return back;
  }

  /** Saves the open edit. Its answer changes that edit only, and only while it is still the open
   *  one on the base (version, rev and when the document was made) this Save sent: unchanged
   *  since Save it closes; typed in since, it stays open on what this save stored (native keeps
   *  the version and adds one to the rev it was sent), so the next Save follows the person's own,
   *  and only what differs from the text sent is unsaved. With "Your earlier edit" it stays open
   *  the same way, so no earlier edit goes until the person discards it. A refusal shows the newer
   *  text beside the person's. Until all of that is on the edit a Save sends nothing (`saving`):
   *  its base would be the old one. */
  async function saveEdit(id, docId) {
    const ed = v().editing;
    if (!ed || ed.meetingId !== id || ed.docId !== docId || ed.saving) return;
    const doc = docOf(id, docId);
    const sent = { text: ed.draft, version: ed.version, rev: ed.rev, created: ed.created };
    const at = note();
    /** Still the open edit, on the base this Save sent (not started from a newer text since). */
    const mine = () => v().editing === ed && ed.version === sent.version && ed.rev === sent.rev && ed.created === sent.created;
    let saved = false;
    let draw = false;
    let back = false;
    ed.saving = true;
    ed.sent = sent.text;
    try {
      try {
        await mutate('meeting_doc', { meetingId: id, docId, action: 'edit', text: sent.text, baseVersion: sent.version, baseRev: sent.rev, baseCreatedAt: sent.created });
        saved = true;
      } catch (err) {
        if (err?.code !== 'conflict') throw err;
      }
      if (saved) {
        if (mine()) {
          if (ed.draft === sent.text && !ed.mine) back = endEdit(ed, () => note() === at);
          else Object.assign(ed, { version: sent.version, rev: sent.rev + 1, original: sent.text });
        }
      } else if (mine()) {
        // Changed meanwhile: show the newer text; the person's edit stays and nothing is overwritten.
        cache.delete(id);
        const text = await docText(id, docId).catch(() => '');
        if (mine()) {
          const latest = docOf(id, docId) || doc;
          ed.conflict = { text, version: latest?.version, rev: latest?.rev, created: latest?.createdAt };
          draw = true;
        }
      }
    } finally {
      ed.saving = false;
      ed.sent = null;
    }
    // Not from a field the person went on to use, also one this draw takes away (a narrow section's
    // panel) but the editor, nor behind a dialog.
    const free = back && canRender('#meeting-doc-editor');
    if (saved || draw) await render();
    if (free) focusEdit(ed);
    if (saved) toast(`Saved to ${doc?.file || 'the meeting folder'}`, 'success');
  }

  async function deleteDoc(id, docId) {
    const doc = docOf(id, docId);
    if (!doc) throw new Error('This document is no longer there.');
    // The version shown when Delete was chosen: native refuses when a newer one was made since.
    const base = { baseVersion: doc.version, baseRev: doc.rev };
    const kept = (doc.versions || []).length;
    confirmModal({
      title: `Delete “${doc.name}”?`,
      text: `The document${kept ? ` and its ${plural(kept, 'earlier version')}` : ''} move to notes-history in the meeting folder. The transcript, the other documents and the tasks stay.`,
      confirm: 'Delete document', variant: 'danger', initialFocus: 'cancel', guard: true,
      // Gone with the click (a preview); a document changed meanwhile comes back with its toast.
      onConfirm: async () => {
        const deleting = guarded(id, () => mutate('meeting_doc', { meetingId: id, docId, action: 'delete', ...base }));
        const view = v();
        if (view.docView[id] === docId) delete view.docView[id];
        if (view.versionsFor === `${id}:${docId}`) closeVersions();
        if ((record(id)?.data?.docs || []).length < 2) await setCompare(false);
        deleting.then(deleted => { if (deleted) toast(`“${doc.name}” moved to notes-history`, 'success'); });
      },
    });
  }

  // ---------------------------------------------------------------- the rest

  async function transcriptsOn() {
    if (!connect) return route('settings', 'microsoft');
    return confirmModal({
      title: 'Read Teams transcripts?',
      text: 'Microsoft opens in your browser and asks you to allow Connect to find your Teams meetings and read their transcripts. Transcripts are saved in your meetings folder; nothing goes to Claude until you make notes.',
      confirm: 'Continue to Microsoft',
      onConfirm: () => connect(['meetings', 'transcripts']),
    });
  }

  function askMessage(id) {
    const m = item(id);
    const d = m?.ev?.data || {};
    const organizer = d.organizer?.name || 'there';
    const first = organizer.includes(',') ? organizer.split(',')[1].trim().split(/\s+/)[0] : organizer.split(/\s+/)[0];
    const s = snap();
    const when = m ? formatDate(m.start, s.settings.timeZone, { weekday: 'long', month: 'long', day: 'numeric' }) : '';
    const me = s.connection?.givenName || (s.connection?.displayName || '').split(/\s+/)[0] || '';
    return `Hi ${first}, could you send me the transcript of “${m?.title || 'our meeting'}”${when ? ` (${when})` : ''}? In Teams: open the meeting › Recap › Transcript › Download (.vtt). My company’s Teams can’t read yours. Thanks!${me ? ` — ${me}` : ''}`;
  }

  /** A time or a task quote: its line in the transcript, highlighted. In Compact it shows in the
   *  side panel, for this meeting only, with focus on the line. A time that had to wait for the
   *  transcript leaves a panel field in use alone: it is dropped, as the panel would be drawn
   *  without that field. From a field elsewhere it takes no focus. A numbered line shows Transcript
   *  at once and waits there as a link's does (`lastLink`), until something replaces it. */
  async function gotoLine(id, ref, line) {
    const view = v();
    // One of another meeting takes the main area's place too.
    const part = id === view.selected ? 'side' : null;
    // Every click on a line is a move of its own, so an older one's late answer never wins.
    const clicked = click(part);
    if (!sections()) starting = null;
    let index = Number.isInteger(line) ? line : null;
    if (index === null && ref) {
      if (entry(id).transcript === undefined) {
        await read(id, 'transcript', { part: 'transcript' });
        // The person moved on while the transcript was read (another meeting, section, page or
        // view, the panel chosen or typed in, or a newer click) or is in a field of the panel: they
        // stay there. The transcript read is kept.
        if (note(part) !== clicked || (!sections() && panelInUse())) return;
      }
      const segments = entry(id).transcript?.segments || [];
      const at = lineAt(segments, ref);
      index = at >= 0 ? at : null;
    }
    // Asked before the draw below, which can take the field away. One of the panel still in use
    // now had its time at once, and goes with it.
    const free = canRender() || panelInUse();
    lastLink = null;
    if (id !== view.selected) closeVersions();
    leaveCompare();
    Object.assign(view, { selected: id, pane: sections() ? 'transcript' : 'summary', tq: '', speaker: '', focusLine: index });
    if (sections()) showTab('transcript');
    else showPanel(id, 'transcript');
    const link = sections() || index === null ? null : { id, to: null, side: note('side'), line: index };
    lastLink = link;
    await rerender();
    if (!link || !follows(link)) return;
    // Nobody waits for it: what comes meanwhile is as after any other click.
    if (data(id).transcript === undefined && savedTranscript(item(id))) showLate(link).catch(err => toast(err?.message || String(err), 'error'));
    else if (free) focus(`#meeting-line-${index}`);
  }

  // ---------------------------------------------------------------- Default's Tasks section

  /** Tasks on their way to the task target: a second click while they are sends none again. */
  const accepting = new Set();

  /** Sends `ids` (tasks to review) to the task target in one `add`, as accepting each does: the
   *  ones added leave To review with the snapshot; a failed one keeps its row, and why shows.
   *  Returns the ids added. A rejection (the provider is unreachable, say) fails every id. */
  async function acceptTasks(ids) {
    const fresh = ids.filter(id => !accepting.has(id));
    if (!fresh.length) return [];
    fresh.forEach(id => accepting.add(id));
    let done = [];
    let failed = [];
    try {
      ({ done, failed } = await taskTarget.add(fresh));
    } catch (err) {
      failed = fresh.map(id => ({ id, message: err?.message || String(err) }));
    } finally {
      fresh.forEach(id => accepting.delete(id));
    }
    for (const message of new Set(failed.map(f => f.message))) toast(message, 'error');
    return done;
  }

  /** Accept on a row of the Tasks section. */
  const acceptTask = id => acceptTasks([id]);

  /** The meeting's tasks to review that the section shows (the active provider's), accepted
   *  together. With Local they are on the board, as the original said; a provider is named. */
  async function acceptAll(id) {
    const review = tasksOf(snap()).filter(t => t.data?.meetingId === id && taskStatus(t) === 'review');
    const done = await acceptTasks(review.map(t => t.id));
    if (!done.length) return;
    toast(addedLine(snap(), `${plural(done.length, 'task')} accepted. They’re on your board.`), 'success');
  }

  // ---------------------------------------------------------------- the action items

  /** Meetings with "Add N to Tasks" in flight: a second click while one runs is ignored. */
  const addingItems = new Set();

  /** The list's tasks and ticks for `id`, read fresh (the review's tasks change once an add
   *  succeeds, and a tick made while an add is in flight must count). */
  const itemsFor = id => ({ m: { id }, tasks: meetingTasks(snap(), id) });

  /** Calls the task target's `add` with the list's current ticks (`ticksOf`): moves the added
   *  tasks off To review, keeps a failed one ticked with why, and lets Undo put a whole add
   *  back. A rejection (the provider is unreachable, say) is a failure of every ticked id, same
   *  as a structured one — never an unhandled rejection. */
  async function addItems(id) {
    if (addingItems.has(id)) return undefined;
    const ticked = ticksOf(v(), itemsFor(id), meOf(snap()));
    if (!ticked.length) return undefined;
    addingItems.add(id);
    try {
      let done = [];
      let failed = [];
      try {
        ({ done, failed } = await taskTarget.add(ticked));
      } catch (err) {
        failed = ticked.map(taskId => ({ id: taskId, message: err?.message || String(err) }));
      }
      const view = v();
      // A tick made on another To review task while this add was in flight survives: start from
      // the list's ticks now, drop the ones this add just moved off To review (pruning may not
      // have caught up yet), and keep a failed one ticked whatever else changed.
      const kept = new Set(ticksOf(view, itemsFor(id), meOf(snap())));
      for (const d of done) kept.delete(d);
      for (const f of failed) kept.add(f.id);
      view.ticked = { ...view.ticked, [id]: [...kept] };
      view.added = { meetingId: id, ids: done };
      view.addError = failed.length ? { meetingId: id, message: failed[0].message } : null;
      return render();
    } finally {
      addingItems.delete(id);
    }
  }

  /** Undoes the last "Add N to Tasks": moves back the tasks it added that are still in To do
   *  (`undoableOf`: one finished or moved since stays put) and ticks again the ones moved back.
   *  The target's failures keep Undo for those ids and say why, as an add does; a rejection
   *  leaves `v.added` as it was and tells the person through a toast, rather than throwing. */
  async function undoItems(id) {
    const added = v().added;
    if (!added || added.meetingId !== id) return undefined;
    const ids = undoableOf(v(), itemsFor(id));
    let done = [];
    let failed = [];
    if (ids.length) {
      try {
        ({ done, failed } = await taskTarget.undo(ids));
      } catch (err) {
        toast(err?.message || 'Couldn’t undo. Try again.', 'error');
        return undefined;
      }
    }
    const view = v();
    view.ticked = { ...view.ticked, [id]: [...new Set([...(view.ticked[id] || []), ...done])] };
    view.added = failed.length ? { meetingId: id, ids: failed.map(f => f.id) } : null;
    view.addError = failed.length ? { meetingId: id, message: failed[0].message } : null;
    return render();
  }

  /** Adds the task in `form`, the one of meeting `id`. Compact's "+ Add" keeps what was sent with
   *  that meeting (`v.addSent`), wherever the person goes, and is locked, at once and in each draw,
   *  until this save ends: added, it is empty; refused, it is as it was, and once it has been shown
   *  it is as any draft (`drawn`). The draw that unlocks it takes no press away (`renderFree`).
   *  Default's form is never locked: it keeps the task typed in it (`v.defaultAdd`) until that
   *  task, unchanged since, is added, in whichever view the add ends; one refused after the person
   *  left its meeting is kept with that meeting (`v.defaultSent`) and drawn there again. */
  async function addTask(id, form, f) {
    const text = String(f.get('text') || '').trim();
    if (!text) return focus(`[data-form="meeting-task"][data-id="${quoted(id)}"] [name=text]`);
    const owner = String(f.get('owner') || '').trim();
    const name = owner ? (item(id)?.ev?.data?.attendees || []).concat(item(id)?.ev?.data?.organizer || []).find(p => String(p?.address || '').toLowerCase() === owner.toLowerCase())?.name || null : null;
    const place = `[data-form="meeting-task"][data-id="${quoted(id)}"]`;
    const here = note();
    const sent = sections() ? null : { text: String(f.get('text')), owner: String(f.get('owner') ?? ''), saving: true };
    if (sent) {
      if (v().addSent[id]?.saving) return null;
      v().addSent[id] = sent;
      if (v().addDraft?.id === id) v().addDraft = null;
      form.setAttribute('aria-busy', 'true');
      form.elements.text.readOnly = true;
    }
    /** The page is drawn for it only where it shows. */
    const ended = async added => {
      if (!sent) return;
      if (added) delete v().addSent[id];
      else sent.saving = false;
      if (!sections() && state.route === 'meetings' && v().selected === id) await renderFree();
    };
    const typed = sent ? null : { text: String(f.get('text')), owner: String(f.get('owner') ?? '') };
    const left = leaves;
    const same = x => !!x && x.text === typed.text && x.owner === typed.owner;
    try {
      await mutate('task_save', { text, owner: owner || null, ownerName: name || (owner === snap().connection?.email ? snap().connection?.displayName : null), status: 'todo', meetingId: id });
    } catch (err) {
      // Default: the person left its meeting meanwhile, so its form no longer holds it.
      if (typed && (leaves !== left || v().defaultAdd?.id !== id)) v().defaultSent = { ...v().defaultSent, [id]: typed };
      await ended(false);
      throw err;
    }
    // In Compact not from something else they use by now, nor after they moved.
    const free = sections() || (note() === here && focusFree(place));
    if (typed && v().defaultAdd?.id === id && same(v().defaultAdd)) v().defaultAdd = null;
    if (typed && same(v().defaultSent?.[id])) delete v().defaultSent[id];
    await ended(true);
    if (free) focus(`${place} [name=text]`);
    return null;
  }

  async function filePreview(id, name) {
    const text = await fileText(id, name);
    const folder = record(id)?.data?.folder || '';
    openModal({ title: name, subtitle: folder, size: 'lg', submit: 'Save a copy', cancel: 'Close', body: `<pre class="ws-mtg-pre">${escapeHtml(text)}</pre>`, onSubmit: () => { downloadText(name, text); } });
  }

  async function fileText(id, name) {
    const answer = await store.query('meeting_read', { meetingId: id, part: 'file', name });
    return String(answer?.text ?? '');
  }

  /** The `meeting-*` and `doc-*` actions; `el` is the control (its dataset, value, checked). */
  async function handle(action, el, { alt = false } = {}) {
    const id = el.dataset?.id || v().selected;
    const docId = el.dataset?.doc;
    // A step taken in a menu closes it; "+n more" grows the people list in place.
    if (action !== 'meeting-people-all') el.closest?.('details')?.removeAttribute('open');
    const view = v();
    // Any step taken closes the row's right-click menu.
    view.rowMenu = null;
    switch (action) {
      case 'meeting-select': return select(id);
      case 'meeting-filter': {
        view.filter = el.dataset.filter || 'all';
        const rows = order();
        if (!rows.includes(view.selected)) {
          leave(view.selected);
          view.selected = rows[0] || null;
        }
        return rerender();
      }
      case 'meeting-show-none': view.showNone = !view.showNone; return render();
      case 'meeting-show-hidden': {
        const before = order();
        view.showHidden = !view.showHidden;
        if (!view.showHidden) moveOff(before);
        return rerender();
      }
      case 'meeting-search-open':
        view.searchOpen = true;
        await render();
        return focus('#meetings-search');
      case 'meeting-day-fold': {
        const day = el.dataset.day;
        if (alt) view.folded = Object.fromEntries(model().days.map(d => d.key).filter(k => k !== day).map(k => [k, true]));
        else if (view.folded[day]) view.folded = Object.fromEntries(Object.entries(view.folded).filter(([k]) => k !== day));
        else view.folded = { ...view.folded, [day]: true };
        return render();
      }
      case 'meeting-fold-all': view.folded = Object.fromEntries(model().days.map(d => [d.key, true])); return render();
      case 'meeting-unfold-all': view.folded = {}; return render();
      case 'meeting-fold-items': {
        const key = `${id}:${docId}`;
        const at = Number(el.dataset.fold);
        const open = view.foldOpen?.[key] || [];
        view.foldOpen = { ...view.foldOpen, [key]: open.includes(at) ? open.filter(n => n !== at) : [...open, at] };
        return render();
      }
      case 'meeting-needs-fold': view.needsFolded = !view.needsFolded; return render();
      case 'meeting-hide': return hide(id);
      case 'meeting-hide-series': return hide(id, { series: true });
      case 'meeting-unhide': return unhide(id);
      // Default: a meeting section (`notes` …) is the page section tab `mtg-notes` …, wherever it
      // sits. In Compact only the people popover, which both share, has one: a person's tasks.
      case 'meeting-tab': {
        if (!sections()) return showItems(id);
        if (el.dataset.id) view.selected = el.dataset.id;
        view.pane = MEETING_SECTIONS.includes(el.dataset.tab) ? el.dataset.tab : 'notes';
        showTab(view.pane);
        await rerender();
        return focus(`[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-${quoted(view.pane)}"]`);
      }
      case 'meeting-tasks-accept': return acceptAll(id);
      // Compact's side panel, and a narrow section's one row of tabs.
      case 'meeting-panel-tab': return choosePanelTab(el.dataset.tab);
      case 'meeting-panel-open': return openPanel(true);
      case 'meeting-panel-close': return openPanel(false);
      case 'meeting-narrow-tab': return chooseNarrowTab(el.dataset.tab);
      // The strip: a summary tab, its primary (Copy, Make <name>, Try again), and ⋯'s Make again.
      case 'meeting-summary-tab': return showSummaryTab(id, el.dataset.key);
      case 'meeting-copy-tab': return copyTab(id, el.dataset.key);
      case 'meeting-make-tab': return guarded(id, () => makeNotes(id, { templateId: el.dataset.template, findTasks: true }));
      case 'meeting-list-toggle': {
        const hide = !listSection()?.collapsed;
        // Showing the list ends Side by side.
        if (!hide && view.compare) {
          chose();
          view.compare = false;
        }
        return collapseList(hide);
      }
      case 'meeting-people-all': view.peopleAll = id; return render();
      // "Who is this?" on a transcript line: that voice in the speaker list above the lines.
      case 'meeting-name-speaker': return focus(`select[data-action="meeting-speaker"][data-voice="${quoted(el.dataset.voice || '')}"]`, { scroll: true });
      case 'meeting-compare': return sideBySide(el.dataset.v === '1', id, docId);
      // Compact's Versions: its row opens over the summary. Focus stays on ⋯, just before its select
      // (one with focus holds back redraws).
      case 'meeting-versions': {
        chose('main');
        const key = `${id}:${docId}`;
        if (view.versionsFor !== key) closeVersions();
        view.versionsFor = key;
        showMain();
        await render();
        return focus(MENU);
      }
      case 'meeting-versions-close':
        chose('main');
        closeVersions();
        await render();
        return focus(MENU);
      case 'meeting-open': return open(id);
      case 'meeting-make-notes': return makeNotesDialog(id);
      case 'meeting-make-all': return makeAll();
      case 'meeting-retry': return guarded(id, () => retry(id));
      case 'meeting-check':
        return guarded(id, async () => {
          await mutate('meeting_check', { meetingId: id });
          toast(`Checking Teams for the transcript of “${titleOf(id)}”`, 'success');
        });
      case 'meeting-check-all': {
        const waiting = meetingItems(snap(), now()).filter(m => m.state === 'pending' && !m.run);
        if (!waiting.length) return toast('No meeting is waiting for a transcript.', 'info');
        // As Make notes for all: one meeting's problem is skipped, one that would repeat stops.
        const result = await eachMeeting(waiting, m => mutate('meeting_check', { meetingId: m.id }));
        return batchToast(result, waiting.length, { verb: 'Checking Teams for', noun: 'transcript', all: n => `Checking Teams for ${plural(n, 'transcript')}` });
      }
      case 'meeting-download': return guarded(id, () => download(id));
      case 'meeting-import': return importDialog(el.dataset?.id || null);
      case 'meeting-auto': {
        const on = !!el.checked;
        const m = item(id);
        await mutate('meeting_set', { meetingId: id, auto: on });
        return toast(on ? (m?.state === 'pending' ? `Notes for “${m.title}” will be made as soon as Teams has the transcript.` : `Notes for “${m?.title || 'this meeting'}” will be made automatically after it ends.`) : 'You’ll make these notes yourself.', 'success');
      }
      case 'meeting-template': {
        const template = el.dataset.template || null;
        await mutate('meeting_set', { meetingId: id, template });
        const name = (snap().noteTemplates || []).find(t => t.id === template)?.name;
        return toast(template ? `“${titleOf(id)}” will use ${name || 'this template'}` : 'Back to the automatic choice', 'success');
      }
      case 'meeting-template-remember': {
        const m = item(id);
        if (!m) throw missing();
        const tpl = resolveTemplate(m.ev, m.rec, snap());
        const orders = rulesOf(snap()).map(r => Number(r.order) || 0);
        await mutate('meeting_rule_save', { field: 'title', value: m.title.trim().slice(0, 200), template: tpl.id, autoNotes: false, on: true, order: orders.length ? Math.min(...orders) - 1 : 0 });
        if (m.rec?.data?.template) await mutate('meeting_set', { meetingId: id, template: null });
        return toast(`Rule added: “${m.title}” always uses ${tpl.template.name}`, 'success');
      }
      case 'meeting-reveal':
        try {
          await store.query('meetings_reveal', { meetingId: id });
        } catch (err) {
          problem(err, id);
        }
        return undefined;
      case 'meeting-copy-folder': {
        const folder = record(id)?.data?.folder;
        if (!folder) return undefined;
        await writeText(folder);
        return toast('Folder path copied', 'success');
      }
      case 'meeting-copy-ask':
        await writeText(askMessage(id));
        return toast('Message copied — paste it in Teams', 'success');
      case 'meeting-speaker': {
        if (!el.value) return undefined;
        const voice = el.dataset.voice;
        await mutate('meeting_speakers', { meetingId: id, voice, address: el.value });
        const name = el.selectedOptions?.[0]?.textContent || el.value;
        // The voice as the transcript shows it ("Speaker 1"), never Teams' raw id ("@1").
        const shown = el.dataset.name || (/^@\d+$/.test(voice) ? `Speaker ${voice.slice(1)}` : voice);
        return toast(`${shown} is ${name}`, 'success');
      }
      case 'meeting-speaker-filter': view.speaker = el.dataset.key || ''; return render();
      case 'meeting-goto-line': return gotoLine(id, el.dataset.t || null, el.dataset.line !== undefined && el.dataset.line !== '' ? Number(el.dataset.line) : null);
      case 'meeting-cancel':
        try {
          const kind = (snap().jobs || []).find(j => j.id === el.dataset.id)?.kind;
          await mutate('job_cancel', { id: el.dataset.id });
          // A stopped save is not started again by the round (native keeps it on the meeting).
          toast(kind === 'transcript_download' ? 'Stopped saving the transcript. Connect won’t try again by itself: use Try again when you want it.' : 'Stopped. Nothing in the folder changed.');
        } catch (err) {
          if (err?.code !== 'conflict') throw err;
        }
        return undefined;
      case 'meeting-calendar': return showEvent ? showEvent(id) : route('calendar');
      case 'meeting-board':
        state.tasks.filters = { ...DEFAULT_FILTERS, meeting: id };
        return route('tasks');
      // The action items: a checkbox, which row is open, "Add N to Tasks" and Undo, "+ Add".
      case 'meeting-item-tick': {
        const taskId = el.dataset.task;
        const ticked = new Set(ticksOf(view, itemsFor(id), meOf(snap())));
        if (el.checked) ticked.add(taskId); else ticked.delete(taskId);
        view.ticked = { ...view.ticked, [id]: [...ticked] };
        return render();
      }
      case 'meeting-item-open':
        view.itemOpen = view.itemOpen === el.dataset.task ? null : el.dataset.task;
        return render();
      case 'meeting-item-add-open': {
        view.addOpen = !view.addOpen;
        if (view.addOpen) chose('side');
        await render();
        if (view.addOpen) focus(`[data-form="meeting-task"][data-id="${quoted(id)}"] [name=text]`);
        return undefined;
      }
      case 'meeting-items-add': return addItems(id);
      case 'meeting-items-undo': return undoItems(id);
      case 'meeting-reload': cache.delete(id); return load();
      case 'meeting-file-preview': return filePreview(id, el.dataset.file).catch(err => problem(err, id));
      case 'meeting-file-save': {
        const text = await fileText(id, el.dataset.file).catch(err => { problem(err, id); return null; });
        if (text === null) return undefined;
        downloadText(el.dataset.file, text);
        return toast(`Saved ${el.dataset.file} to your Downloads`, 'success');
      }
      case 'meeting-transcripts-on': return transcriptsOn();
      // Documents
      case 'doc-view':
        view.docView[id] = docId;
        await setCompare(false);
        return render();
      case 'doc-compare-pick':
        chose();
        if (el.dataset.side === 'left') view.docView[id] = el.value; else view.compareWith[id] = el.value;
        if (view.docView[id] === view.compareWith[id]) view.compareWith[id] = (record(id)?.data?.docs || []).find(d => d.id !== view.docView[id])?.id;
        return drawChosen(`select[data-action="doc-compare-pick"][data-id="${quoted(id)}"][data-side="${quoted(el.dataset.side || '')}"]`);
      case 'doc-version': {
        chose('main');
        const key = `${id}:${docId}`;
        if (el.value) view.version[key] = Number(el.value); else delete view.version[key];
        return drawChosen(`select[data-action="doc-version"][data-id="${quoted(id)}"][data-doc="${quoted(docId)}"]`);
      }
      case 'doc-version-current':
        chose('main');
        delete view.version[`${id}:${docId}`];
        await render();
        // The button is gone with its bar.
        return sections() ? undefined : focus(MENU);
      case 'doc-use-version': {
        chose('main');
        const at = note('main');
        const key = `${id}:${docId}`;
        const version = Number(el.dataset.version);
        const doc = docOf(id, docId);
        // Over the version shown now only: native refuses when the document changed since.
        await mutate('meeting_doc', { meetingId: id, docId, action: 'version', version, baseVersion: doc?.version, baseRev: doc?.rev });
        // Compact keeps another version chosen meanwhile.
        if (sections() || view.version[key] === version) delete view.version[key];
        if (!sections() && note('main') === at && focusFree('.ws-mtg-version-bar')) focus(MENU);
        return toast(`Version ${version} is the current one again. The one it replaced is kept.`, 'success');
      }
      case 'doc-main': {
        const doc = docOf(id, docId);
        if (!await guarded(id, () => mutate('meeting_doc', { meetingId: id, docId, action: 'main' }))) return undefined;
        return toast(`“${doc?.name || 'The document'}” is now the main notes (notes.md)`, 'success');
      }
      case 'doc-again': {
        const template = el.dataset.template;
        await guarded(id, () => makeNotes(id, { templateId: template, wishes: '', findTasks: true, remember: false }));
        return undefined;
      }
      case 'doc-delete': return deleteDoc(id, docId);
      case 'doc-copy':
        await writeText(await docText(id, docId, versionShown(id, docId)));
        return toast('Copied as Markdown', 'success');
      case 'doc-save': {
        const doc = docOf(id, docId);
        const version = versionShown(id, docId);
        const folder = String(record(id)?.data?.folder || '').split(/[\\/]/).filter(Boolean).pop() || 'meeting';
        downloadText(`${folder}-${version ? `v${version}-` : ''}${doc?.file || `${docId}.md`}`, await docText(id, docId, version));
        return toast('Saved a copy to your Downloads', 'success');
      }
      // Edit: Compact's, in the strip, and Default's, in Notes.
      case 'meeting-edit-tab':
      case 'doc-edit': return startEdit(id, docId);
      case 'doc-edit-cancel': {
        const ed = view.editing;
        if (!asksToCancel(ed)) return cancelEdit(ed);
        let back = false;
        return askDiscard(async () => { back = await cancelEdit(ed); }, sections() ? null : () => { if (back) focusEdit(ed); });
      }
      case 'doc-edit-save': return saveEdit(id, docId);
      case 'doc-edit-rebase': {
        const ed = view.editing;
        if (!ed?.conflict) return undefined;
        // The person's text is the newest earlier edit; the ones before it stay, each once.
        const kept = [...new Set([ed.draft, ed.mine, ...(ed.earlier || [])])].filter(Boolean);
        Object.assign(ed, { mine: kept[0] ?? ed.draft, earlier: kept.slice(1), draft: ed.conflict.text, original: ed.conflict.text, version: ed.conflict.version, rev: ed.conflict.rev, created: ed.conflict.created, conflict: null });
        await render();
        return focus('#meeting-doc-editor');
      }
      case 'doc-edit-copy': {
        const ed = view.editing;
        // Compact copies the editor's text; Default "Your earlier edit" first, as it always did.
        await writeText((sections() ? ed?.mine || ed?.draft : ed?.draft || ed?.mine) || '');
        return toast('Your edit is copied', 'success');
      }
      default: return undefined;
    }
  }

  /** Fields typed into: the document editor keeps its draft in the view state, each view's "+ Add"
   *  the task typed in it (in Compact, while one is saved, what was sent is put back), and the Make
   *  notes form in Notes (`data-make`) what was chosen and typed, so a render keeps them. In Compact
   *  a change in a field of the side panel is a move there. */
  function input(el) {
    if (el?.id === 'meeting-doc-editor' && v().editing) {
      v().editing.draft = el.value;
      return true;
    }
    const typed = el?.form?.dataset?.form === 'meeting-task' ? el.form : null;
    if (typed && sections()) {
      // A task kept with this meeting was in the form: it is in what was typed now.
      if (v().defaultAdd?.id !== typed.dataset.id) delete v().defaultSent?.[typed.dataset.id];
      v().defaultAdd = { id: typed.dataset.id, text: typed.elements.text.value, owner: typed.elements.owner.value };
      return true;
    }
    const form = !sections() && typed;
    const sent = form && v().addSent[form.dataset.id];
    if (sent?.saving) {
      form.elements.text.value = sent.text;
      form.elements.owner.value = sent.owner;
      return true;
    }
    // As `panelInUse`'s fields: a checkbox isn't one.
    if (el?.type !== 'checkbox' && el?.closest?.('.ws-mtg-side')) chose('side');
    if (form) {
      delete v().addSent[form.dataset.id];
      v().addDraft = { id: form.dataset.id, text: form.elements.text.value, owner: form.elements.owner.value };
      return true;
    }
    const id = el?.dataset?.make;
    if (!id) return false;
    const view = v();
    if (!view.makeForm) view.makeForm = {};
    const kept = view.makeForm[id] || (view.makeForm[id] = {});
    if (el.name === 'template') {
      if (el.checked) kept.templateId = el.value;
    } else if (el.name === 'wishes') kept.wishes = String(el.value ?? '');
    else if (el.name === 'findTasks' || el.name === 'remember') kept[el.name] = !!el.checked;
    return true;
  }

  /** Meetings left so far: a Default add refused after its meeting was left is kept with it. */
  let leaves = 0;

  /** The person left a meeting: its unsent Make notes form starts afresh next time, and the
   *  action items' "+ Add" with the task typed in it, open row, last add (its Undo) and add error
   *  go, as does the task typed in Default's — none is kept per meeting (`v.addOpen`, `v.addDraft`,
   *  `v.defaultAdd`, `v.itemOpen`, `v.added` and `v.addError` are single, page-wide values, not
   *  maps). A task sent from it stays with it
   *  (`v.addSent`). Versions closes, and Compact's Side by side ends. `meeting: false` (notes just
   *  queued, still on the meeting) keeps those two, the last add and its error. */
  function leave(id, { meeting = true } = {}) {
    if (meeting) leaves++;
    if (meeting) leaveShown();
    if (id && v().makeForm) delete v().makeForm[id];
    Object.assign(v(), { addOpen: false, itemOpen: null }, meeting ? { addDraft: null, defaultAdd: null, added: null, addError: null } : {});
  }

  /** Forms: Make notes in Default's Notes, and a task added from the action items. */
  async function submit(form, f) {
    const id = form.dataset.id;
    if (form.dataset.form === 'meeting-notes') {
      // What the view state kept wins over the form's fields (a render may have rebuilt them).
      const kept = v().makeForm?.[id] || {};
      const options = { ...formOptions(f), ...kept };
      // The progress line shows with the click (a preview); native's answer brings the toast.
      const queued = await guarded(id, () => makeNotes(id, options));
      const name = (snap().noteTemplates || []).find(t => t.id === options.templateId)?.name || 'notes';
      if (queued) {
        // Still on this meeting: its last add keeps its Undo.
        leave(id, { meeting: false });
        toast(`Making ${name} for “${titleOf(id)}”`, 'success');
      }
      return undefined;
    }
    if (form.dataset.form === 'meeting-task') return addTask(id, form, f);
    return undefined;
  }

  /** The task target's own name, for "Add N to …" and the list's other strings. */
  const taskLabel = () => taskTarget.label || 'Tasks';

  return { open: way(open), openMeeting: way(openMeeting), handle: way(handle), input, submit: way(submit), key: way(key), load, drawHeld, drawn, resized, narrowTab, crossed, showPanel, panelUsed, dividerUsed, slotsAnswered, follow, arrive, leaveView, changeView, moved, panelLayout, transcriptShown, acceptTask, data, reads, glossary, taskLabel, ensureSelection, makeNotesDialog, importDialog, problem, guarded, makeNotes, transcriptsOn, forgetGlossary, contextMenu };
}
