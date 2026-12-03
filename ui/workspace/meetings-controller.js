// The Meetings controller (spec "Meetings page", 2026-11-23-meetings-view-design.md): opening a
// meeting from anywhere (`open`), the list (filters, search, folding days, hiding meetings, the row
// menu), selection and ↑/↓, the meeting's panes (the summary and its tabs, Copy and Make in the
// strip; Transcript, Notes, Files and Action items behind ⋯; Back and Esc; the list's section
// collapses), Make notes (one meeting, for all, Try again),
// Check now, Download again, Import, speakers, the template and automatic notes, documents (view,
// Side by side, versions, main, delete, edit against the version it was opened on), files, and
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
  MEETING_SECTIONS, PANES, callOfMeeting, failedNotesJob, isHidden, laneFor, lineAt, listModel, listOrder, meetingItems, meetingTasks, paneForView, parseGlossary, readHidden, resolveKnowledgeTarget, resolveTemplate, rulesOf, seriesOf,
} from './meetings-model.js';
import { paneOf } from './dock-model.js';
import { importBody, makeNotesBody } from './view-meetings.js';
import { meetingContext, plural, ticksOf, undoableOf } from './view-meeting-tabs.js';
import { shownTab, summaryTabs } from './meeting-view-model.js';
import { viewOf } from './view-mode.js';

const IMPORT_MAX = 5 * 1024 * 1024;
/** The "Run with" control of the Make notes dialog (the Notes pane's is `notes-run`). */
const DIALOG_RUN = 'notes-run-dialog';
const GLOSSARY_FOR_MS = 60_000;
/** How long Copy reads "Copied". */
const COPIED_MS = 1500;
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
 * re-renders; `render()` a re-render; `route(name, tab)` navigation (it writes the hash); the
 * dialogs and `toast(message, tone, {label, run})`; `writeText` the clipboard; `downloadText(name,
 * text)` a file in Downloads; `focus(selectors)` focus after a render; `syncHash()` writes
 * `#/meetings/<id>/<pane>` after a selection or pane change; `ensureClaudeChoice()` asks which
 * Claude writes (null when cancelled); `moveTask(id, status, {log})` the Tasks board's move;
 * `connect(capabilities)` a Microsoft sign-in for more access; `showEvent(id)` the calendar's
 * event card; `canRender()` whether a read may re-render now; `summaryInputs()` the plugins'
 * call slots and the plugins installed and on, for the summary tabs; `timer(fn, ms)` a delay.
 * `dock` is the page's sections: `layout()`, `collapse(id, on)` (a section, or the one holding
 * tab `id`; it re-renders), `fold(id, on)` the same change stored without a draw, `visible()` the
 * tabs in view, and `show(id)` brings tab `id` into view in the section that holds it (the caller
 * re-renders). `view()` is the view drawn, `'default'`
 * (the original sections: Notes, Transcript, Tasks and Files, `state.meetings.pane` the one the
 * hash names) or `'compact'` (one meeting section and its panes).
 */
export function createMeetingsController({
  state, store, snap, mutate, render, route = async () => {}, openModal = () => null, confirmModal = () => {}, toast = () => {},
  writeText = async () => {}, downloadText = () => {}, focus = () => {}, setPref = () => {}, syncHash = () => {}, now = () => Date.now(),
  ensureClaudeChoice = async () => null, moveTask = null, connect = null, showEvent = null, canRender = () => true,
  summaryInputs = () => ({ slots: [], plugins: [] }), timer = (fn, ms) => setTimeout(fn, ms),
  // The Make notes form's "Run with" pick: `runFor(pick, purpose)` is the request's `run` (null
  // for none; "All meeting notes" saves the route first), `showRun(id)` draws the control `id`
  // again from its pick (the dialog's, which a render doesn't reach).
  runFor = async () => null, showRun = () => {}, readClaude = () => {},
  pluginCall = async () => null, openPlugin = async () => {},
  dock = { layout: () => null, collapse: async () => false, fold: () => {}, visible: () => [], show: () => {} },
  view = () => viewOf(snap().settings),
  // The action items column's "Add N to Tasks" and Undo, and Default's Accept and Accept all
  // (spec "The task target"): Connect's own board by default; app.js passes `activeTaskTarget`,
  // the active provider's.
  taskTarget = { label: 'Tasks', add: async () => ({ done: [], failed: [] }), undo: async () => ({ done: [], failed: [] }) },
}) {
  const v = () => state.meetings;
  /** Whether the page is Default's: the original sections. */
  const sections = () => view() === 'default';

  // ---------------------------------------------------------------- where the person is

  // A count of the person's moves: another page, view, meeting, or section or pane. An answer
  // that comes late (a transcript line, a document to edit) is dropped when the count has moved
  // since its click, so it never takes anyone back, also not after going away and coming back.
  // `note()` counts a change of where the person is; every way into this controller calls it
  // first and last, and app.js calls `moved()` when the page changes, so no move is missed
  // between two calls. `click()` is a move of its own: of two late answers only the newest counts.
  let moves = 0;
  let at = '';
  const place = () => `${state.route}|${view()}|${v().selected}|${v().pane}`;
  function note() {
    const now = place();
    if (now !== at) {
      at = now;
      moves++;
    }
    return moves;
  }
  const moved = () => { note(); return ++moves; };
  const click = moved;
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

  // ---------------------------------------------------------------- Knowledge (`obsidian`)

  const KN_SUMMARY_MS = 30_000;
  let kn = { at: 0, vaults: [], defaultVaultId: null, byMeeting: {}, byRev: {}, pendingSummary: null, pendingCalls: new Map() };
  const obsidianUnavailable = () => state.pluginsKnown === true && (!Array.isArray(state.installedPlugins) || !state.installedPlugins.some(p => p.id === 'obsidian' && p.enabled !== false && !p.loadError));
  const revKeyOf = m => `${revOf(m.id)}:${m.state}:${(m.rec?.data?.docs || []).length}:${m.run?.id || ''}:${m.run?.state || m.run?.status || ''}`;
  const knowledge = () => ({ vaults: kn.vaults, defaultVaultId: kn.defaultVaultId, byMeeting: kn.byMeeting });
  const forgetKnowledge = () => { kn = { at: 0, vaults: kn.vaults, defaultVaultId: kn.defaultVaultId, byMeeting: {}, byRev: {}, pendingSummary: null, pendingCalls: new Map() }; };
  const vaultNameOf = vid => kn.vaults.find(v => v.id === vid)?.name || vid || 'Knowledge';
  const callRefOf = m => callOfMeeting(m) || (m ? { id: `meeting:${m.id}`, name: `meeting:${m.id}`, title: String(m.title || ''), started_at: Number.isFinite(m.start) ? new Date(m.start).toISOString().replace(/\.\d{3}Z$/, 'Z') : null, notes: false } : null);
  const callIdOf = m => callOfMeeting(m)?.name || `meeting:${m?.id || ''}`;

  function pagePathOf(vaultId, notePath, meetingId = null) {
    const raw = String(notePath || '').replace(/^\/+/, '');
    if (!raw) return '';
    const candidates = [
      meetingId ? kn.byMeeting[meetingId]?.vaults?.find?.(x => x.id === vaultId) : null,
      kn.vaults.find(x => x.id === vaultId),
      ...Object.values(kn.byMeeting).map(entry => entry?.vaults?.find?.(x => x.id === vaultId)),
    ].filter(Boolean);
    const v = candidates.find(x => x.pagesDir !== undefined || x.paths?.pages !== undefined) || candidates[0] || null;
    const rawPagesDir = v?.pagesDir !== undefined ? v.pagesDir : v?.paths?.pages;
    if (rawPagesDir !== undefined && rawPagesDir !== null) {
      const cleanDir = String(rawPagesDir).replace(/^\/+|\/+$/g, '');
      if (!cleanDir || cleanDir === '.') return raw;
      const prefix = `${cleanDir}/`;
      return raw.startsWith(prefix) ? raw.slice(prefix.length) : raw;
    }
    if ((!v || v.schema === 'twin@2' || v.schema === 'twin@1') && raw.startsWith('knowledge/')) {
      return raw.slice('knowledge/'.length);
    }
    return raw;
  }

  async function loadKnowledge(m, { force = false } = {}) {
    if (obsidianUnavailable()) {
      const had = kn.vaults.length > 0;
      kn.vaults = [];
      kn.defaultVaultId = null;
      return had;
    }
    let changed = false;
    if (kn.pendingSummary) {
      if (await kn.pendingSummary) changed = true;
    }
    if (force || !kn.at || now() - kn.at >= KN_SUMMARY_MS) {
      const summaryTask = (async () => {
        let summaryChanged = false;
        try {
          const res = await pluginCall('vaults_summary', {});
          const nextVaults = Array.isArray(res?.vaults) ? res.vaults : [];
          const nextDef = res?.defaultVaultId || null;
          if (JSON.stringify([kn.vaults, kn.defaultVaultId]) !== JSON.stringify([nextVaults, nextDef])) summaryChanged = true;
          kn.vaults = nextVaults;
          kn.defaultVaultId = nextDef;
          kn.at = now();
        } catch {
          if (kn.vaults.length) summaryChanged = true;
          kn.vaults = [];
          kn.defaultVaultId = null;
          kn.at = now();
        }
        return summaryChanged;
      })();
      kn.pendingSummary = summaryTask;
      try {
        if (await summaryTask) changed = true;
      } finally {
        if (kn.pendingSummary === summaryTask) kn.pendingSummary = null;
      }
    }
    if (!m || !kn.vaults.length) return changed;
    if (kn.pendingCalls.has(m.id)) {
      if (await kn.pendingCalls.get(m.id)) changed = true;
      if (!force) return changed;
    }
    const revKey = revKeyOf(m);
    if (!force && kn.byMeeting[m.id] !== undefined && kn.byRev[m.id] === revKey) return changed;
    const callTask = (async () => {
      let callChanged = false;
      try {
        const ck = await pluginCall('call_knowledge', { call: callRefOf(m) });
        const normalized = ck && typeof ck === 'object' ? {
          vaults: Array.isArray(ck.vaults) ? ck.vaults : kn.vaults,
          defaultVaultId: ck.defaultVaultId ?? kn.defaultVaultId,
          saved: Array.isArray(ck.saved) ? ck.saved : Array.isArray(ck.record?.saved) ? ck.record.saved : [],
          queued: ck.queued || null,
        } : { vaults: kn.vaults, defaultVaultId: kn.defaultVaultId, saved: [], queued: null };
        if (JSON.stringify(kn.byMeeting[m.id] || null) !== JSON.stringify(normalized)) callChanged = true;
        kn.byMeeting[m.id] = normalized;
        kn.byRev[m.id] = revKey;
      } catch {
        kn.byRev[m.id] = revKey;
      }
      return callChanged;
    })();
    kn.pendingCalls.set(m.id, callTask);
    try {
      if (await callTask) changed = true;
    } finally {
      if (kn.pendingCalls.get(m.id) === callTask) kn.pendingCalls.delete(m.id);
    }
    return changed;
  }

  /** The pane a meeting opens on: the "Open a meeting on" setting (Summary by default). */
  const openOn = () => {
    const pane = snap().settings?.meetings?.openOn;
    return PANES.includes(pane) ? pane : 'summary';
  };

  /** The selected meeting, or the first in the list when there is none (or it is gone); a pane
   *  not chosen yet (a link without one) is the setting's. The Tasks tab is gone (spec ruling 9):
   *  with the column on, an old `/tasks` link means the summary, focused on the column, not the
   *  pane `tasks` used to mean. The redirect always fixes the pane (so nothing can land on the
   *  pane that no longer exists), but only raises `focusColumn` — which steals keyboard focus —
   *  when `tasksLink` says this `tasks` came from an arrival (the boot hash parse or `open()`'s
   *  own resolution), never from an in-page action re-rendering with `pane` left at `tasks`. */
  function ensureSelection() {
    note();
    const s = snap();
    const all = meetingItems(s, now());
    if (sections()) follow();
    else if (!PANES.includes(v().pane)) v().pane = openOn();
    else if (v().pane === 'tasks' && s.settings?.meetings?.actionItems !== false) {
      v().pane = 'summary';
      v().focusColumn = !!v().tasksLink;
    }
    v().tasksLink = false;
    if (!v().selected || !all.some(m => m.id === v().selected)) v().selected = order()[0] || null;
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
   * The view changed to `next` (app.js calls this once, before it draws the new view): the pane
   * shown becomes the other view's of the same name (Compact's summary is Notes in Default, which
   * is brought into view; Default's Tasks arrives in Compact as a `/tasks` link does), and an
   * unsaved document edit of the open meeting opens Notes with it. The selected meeting, its
   * filters, the document shown and the edit stay; nothing is saved or drawn here. Side by side
   * has ended by now (`leaveView`).
   */
  function changeView(next) {
    moved();
    const view = v();
    const editing = !!view.editing && view.editing.meetingId === view.selected;
    const pane = editing ? 'notes' : paneForView(view.pane, next);
    Object.assign(view, { pane, tasksLink: next === 'compact' && pane === 'tasks' });
    if (next === 'default' && pane) showTab(pane);
    note();
  }

  /**
   * The view is about to change (app.js calls this while the old view is still the one drawn,
   * before `changeView`): Side by side ends in the view being left, with what the person ending
   * it there would get, the list's section opened again when Side by side had folded it, but
   * stored without a draw. Each view has its own list, so nothing of it is carried over.
   */
  function leaveView() {
    const view = v();
    if (!view.compare) return;
    view.compare = false;
    if (view.listBefore === false && listSection()?.collapsed) dock.fold('mtg-list', false);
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

  /** Summary tab `key` shown for meeting `id`, in the summary. */
  async function showSummaryTab(id, key) {
    const view = v();
    view.summaryTab = { ...view.summaryTab, [id]: key };
    view.pane = 'summary';
    await rerender();
    focusShownTab(id);
  }

  /** Focus on the summary tab shown for `id`: its button, or More ▾ when it sits under that menu
   *  (its item is hidden in the closed menu, so focus would be lost). */
  function focusShownTab(id) {
    const { more, tab } = tabsFor(id);
    if (tab && more.some(t => t.key === tab.key)) return focus('.ws-mtg-tabs .ws-mtg-more');
    return focus('.ws-mtg-tabs [aria-selected="true"]');
  }

  /** Copies the shown tab's text (its document's Markdown, or a plugin's minutes), then the
   *  button reads "Copied" for a moment. */
  async function copyTab(id, key) {
    const { tabs, more } = tabsFor(id);
    const tab = [...tabs, ...more].find(t => t.key === key);
    if (!tab) return;
    const text = tab.doc ? await docText(id, tab.doc.id) : tab.text;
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

  /** Reads what the open meeting's pane (in Default, each section in view) shows that isn't read
   *  yet, then re-renders once: the transcript once saved, the glossary for the Transcript pane,
   *  the files for Files, the documents the Notes pane shows, and the summary tab's document. */
  async function load() {
    if (state.route !== 'meetings') return;
    const id = v().selected;
    const m = id && item(id);
    if (!m) return;
    const rec = m.rec?.data || {};
    const saved = ['downloaded', 'ready', 'failed'].includes(m.state) && !!rec.folder;
    const c = entry(id);
    // Default shows several sections at once; Compact one pane.
    const panes = sections() ? shownTabs() : [PANES.includes(v().pane) ? v().pane : openOn()];
    const needsKn = !obsidianUnavailable() && (
      !!kn.pendingSummary
      || kn.pendingCalls.has(m.id)
      || !kn.at
      || now() - kn.at >= KN_SUMMARY_MS
      || (kn.vaults.length > 0 && (kn.byMeeting[m.id] === undefined || kn.byRev[m.id] !== revKeyOf(m)))
    );
    const jobs = needsKn ? [loadKnowledge(m)] : [];
    if (saved && c.transcript === undefined) jobs.push(read(id, 'transcript', { part: 'transcript' }));
    if (panes.includes('transcript')) jobs.push(loadGlossary());
    if (panes.includes('files') && rec.folder && c.files === undefined) jobs.push(read(id, 'files', { part: 'files' }));
    if (panes.includes('summary') && saved) {
      const doc = tabsFor(id).tab?.doc;
      if (doc && c.docs[doc.id] === undefined) jobs.push(read(id, `doc:${doc.id}`, { part: 'doc', docId: doc.id }));
    }
    if (panes.includes('notes') && saved) {
      const docs = rec.docs || [];
      const view = docs.find(d => d.id === v().docView[id]) || docs.find(d => d.id === rec.main) || docs[0];
      const shown = view ? [view] : [];
      if (v().compare && docs.length > 1) shown.push(docs.find(d => d.id === v().compareWith[id] && d.id !== view.id) || docs.find(d => d.id !== view.id));
      for (const doc of shown) if (doc && c.docs[doc.id] === undefined) jobs.push(read(id, `doc:${doc.id}`, { part: 'doc', docId: doc.id }));
      const version = view && Number(v().version[`${id}:${view.id}`]);
      if (version && c.docs[docKey(view.id, version)] === undefined) jobs.push(read(id, `doc:${docKey(view.id, version)}`, { part: 'doc', docId: view.id, version }));
    }
    if (!jobs.length) return;
    const results = await Promise.all(jobs);
    if (results.some(Boolean) && state.route === 'meetings' && canRender()) await render();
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

  /** Opens a meeting on the Meetings page (Today, the calendar, a task, a notification): the
   *  filter switches when it doesn't show the meeting, `pane` opens (with none, the same meeting
   *  keeps its pane and another opens on the "Open a meeting on" setting), `line` highlights a
   *  transcript line. In Default, as in the original: the section it settles on is brought into
   *  view (one already there changes nothing), and with none another meeting opens on Notes. */
  async function open(id, pane = null, line = null) {
    const m = item(id);
    if (!m) {
      toast('This meeting is no longer in your calendar.', 'error');
      return;
    }
    const view = v();
    const same = view.selected === id;
    if (!same) leave(view.selected);
    const named = sections() ? paneForView(pane, 'default') : null;
    const resolvedPane = sections() ? named || (same && MEETING_SECTIONS.includes(view.pane) ? view.pane : 'notes')
      : PANES.includes(pane) ? pane : same && PANES.includes(view.pane) ? view.pane : openOn();
    Object.assign(view, laneFor(m, view.filter, view.showNone), {
      q: '', selected: id,
      pane: resolvedPane,
      // An arrival (this is the one function every "go to this meeting" route passes through):
      // `ensureSelection` reads this to tell a genuine old `/tasks` link from an in-page action
      // that happens to leave `pane` at `tasks`, so only the former moves focus to the column.
      tasksLink: !sections() && resolvedPane === 'tasks',
      focusLine: Number.isInteger(line) ? line : null,
    });
    if (!same || Number.isInteger(line)) Object.assign(view, { tq: '', speaker: '' });
    if (!same) view.peopleAll = null;
    // A meeting opened from elsewhere shows in the list: its day (or the card) unfolds.
    const shown = model();
    const day = shown.days.find(d => d.items.some(x => x.id === id));
    if (day && view.folded[day.key]) view.folded = Object.fromEntries(Object.entries(view.folded).filter(([k]) => k !== day.key));
    if (shown.needs.some(x => x.id === id)) view.needsFolded = false;
    if (sections()) showTab(resolvedPane);
    await route('meetings');
    focus([`[data-action="meeting-select"][data-id="${quoted(id)}"]`]);
  }

  /** A meeting opened by a link that may name no section (a task's "Open meeting", a plugin's
   *  folder link): with none, Default asks for Notes, as the original's `openMeeting` did; an
   *  explicit null, and Compact, are `open`'s own rules. */
  const openMeeting = (id, pane, line = null) => open(id, pane === undefined && sections() ? 'notes' : pane ?? null, line);

  /** Makes `id` the open meeting, on the "Open a meeting on" pane (in Default the section stays,
   *  so one can be read across meetings), without the last one's transcript search, speaker, line
   *  and guest list. */
  function pick(id) {
    const view = v();
    if (view.selected === id) return;
    leave(view.selected);
    Object.assign(view, { selected: id, tq: '', speaker: '', focusLine: null, peopleAll: null }, sections() ? {} : { pane: openOn() });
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

  /** ↑/↓ on the list moves the selection (not while typing, in a dialog or in the meeting); ←/→
   *  move between the summary tabs; Esc in a pane goes back to the summary. */
  async function key(ev) {
    if (ev.key === 'Escape' && v().rowMenu) {
      v().rowMenu = null;
      await render();
      return true;
    }
    // Default has no summary to go back to, and no summary tabs.
    if (!sections() && ev.key === 'Escape' && !ev.metaKey && !ev.ctrlKey && !ev.altKey && !ev.shiftKey) {
      // Not while typing, in a dialog or in an open menu (which Escape closes first).
      if (!PANES.includes(v().pane) || v().pane === 'summary' || ev.target?.closest?.('input, textarea, select, dialog, details[open], [contenteditable]')) return false;
      ev.preventDefault?.();
      v().pane = 'summary';
      await rerender();
      focusShownTab(v().selected);
      return true;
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
    // "/" focuses the search field (not while typing somewhere).
    if (ev.key === '/' && !ev.metaKey && !ev.ctrlKey && !ev.altKey) {
      if (ev.target?.closest?.('input, textarea, select, dialog, [contenteditable]')) return false;
      ev.preventDefault?.();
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
  async function makeNotes(id, { templateId, wishes = '', findTasks = true, remember = false, batch = false, run = null, knowledgeVault, knowledgeTranscriptMode, knowledgeCompileTopics }) {
    if (!templateId) throw new Error('Choose a note template.');
    const knExtra = {};
    if (knowledgeVault) knExtra.knowledgeVault = knowledgeVault;
    if (knowledgeTranscriptMode) knExtra.knowledgeTranscriptMode = knowledgeTranscriptMode;
    if (typeof knowledgeCompileTopics === 'boolean') knExtra.knowledgeCompileTopics = knowledgeCompileTopics;
    return withChoice(() => mutate('meeting_notes', { meetingId: id, templateId, wishes, findTasks, remember, ...(batch ? { batch: true } : {}), ...(run ? { run } : {}), ...knExtra }));
  }

  /** Make notes from a form whose "Run with" pick `holder.runWith` holds: "This time" sends it
   *  as `run`, "All meeting notes" saves the route first. A native refusal of the pick
   *  (`field: "run"`) shows under the control, which opens; any other shows its next step.
   *  True when queued. */
  async function makeWithRun(id, options, holder, runId) {
    if (holder?.runWith?.error) holder.runWith = { ...holder.runWith, error: '' };
    try {
      const run = holder?.runWith?.profile ? await runFor(holder.runWith, 'meeting') : null;
      await makeNotes(id, { ...options, run });
      return true;
    } catch (err) {
      if (err?.field !== 'run' || !holder) {
        problem(err, id);
        return false;
      }
      holder.runWith = { ...holder.runWith, open: true, error: err.message || String(err) };
      if (runId === DIALOG_RUN) showRun(runId);
      else await render();
      return false;
    }
  }

  function formOptions(f, id = null, kept = {}) {
    const out = {
      templateId: String(kept.templateId ?? f.get('template') ?? ''),
      wishes: String(kept.wishes ?? f.get('wishes') ?? '').trim(),
      findTasks: kept.findTasks !== undefined ? !!kept.findTasks : f.get('findTasks') === 'on',
      remember: kept.remember !== undefined ? !!kept.remember : f.get('remember') === 'on',
    };
    const hasKnControls = f.has('knowledgeVault') || f.has('knowledgeSync') || 'knowledgeSync' in kept || 'knowledgeVault' in kept;
    if (hasKnControls) {
      const syncOn = kept.knowledgeSync !== undefined ? !!kept.knowledgeSync : f.get('knowledgeSync') === 'on';
      const vaultId = String(kept.knowledgeVault ?? f.get('knowledgeVault') ?? '');
      const compileTopics = kept.knowledgeCompileTopics !== undefined ? !!kept.knowledgeCompileTopics : f.get('knowledgeCompileTopics') === 'on';
      if (syncOn && vaultId) {
        out.knowledgeVault = vaultId;
        out.knowledgeTranscriptMode = snap().settings?.meetings?.knowledgeTranscriptMode || 'raw_link';
        out.knowledgeCompileTopics = compileTopics;
      } else if (!syncOn && id) {
        const m = item(id);
        const target = m ? resolveKnowledgeTarget(m, snap(), undefined, kn.byMeeting[id]) : { mode: 'none' };
        if (target.mode === 'sync') out.knowledgeVault = 'off';
      }
    }
    return out;
  }

  async function makeNotesDialog(id) {
    let m = item(id);
    if (!m) throw missing();
    await loadKnowledge(m);
    m = item(id) || m;
    const s = snap();
    const zone = s.settings.timeZone;
    const docs = m.rec?.data?.docs || [];
    // The dialog's "Run with" pick, kept while it is open: a new dialog starts on the route.
    const holder = (v().makeDialog = { meetingId: id, runWith: {} });
    // A cold open (the Calendar card) hasn't read the profiles yet; the control redraws when they land.
    readClaude();
    const dialog = openModal({
      title: docs.length ? 'Another summary' : 'Make notes',
      subtitle: `${m.title} · ${formatDate(m.start, zone, { weekday: 'short', month: 'short', day: 'numeric' })}, ${formatTime(m.start, zone)}`,
      body: makeNotesBody(s, m, { now: now(), reads: data, ai: state.ai, runId: DIALOG_RUN, runPick: holder.runWith, knowledge: knowledge() }),
      submit: 'Make notes', variant: 'magic', size: 'lg',
      // The dialog closes with the click: the progress line shows at once (a preview). Native's
      // answer brings the toast, or the problem's toast with the way on. With a "Run with" pick
      // it waits for native: a refusal of the pick stays in the dialog, under the control.
      onSubmit: f => {
        const options = formOptions(f, id);
        if (!options.templateId) throw new Error('Choose a note template.');
        const name = (s.noteTemplates || []).find(t => t.id === options.templateId)?.name || 'notes';
        const done = queued => {
          if (queued) toast(docs.length ? `Making “${name}” next to your notes` : `Making ${name} for “${m.title}”`, 'success');
          return queued;
        };
        // Kept open (false) only for a refusal of the pick, shown under its control.
        if (holder.runWith?.profile) return makeWithRun(id, options, holder, DIALOG_RUN).then(queued => (done(queued) || !holder.runWith?.error ? undefined : false));
        guarded(id, () => makeNotes(id, options)).then(done);
        return undefined;
      },
      onClose: () => { if (v().makeDialog === holder) v().makeDialog = null; },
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

  /** Opens the editor on a document once its text is read. The answer is dropped when the person
   *  moved on meanwhile (as for a transcript line), clicked Edit again, or another edit started,
   *  even one closed since. An edit open at the click is replaced, as Edit always did. */
  function startEdit(id, docId) {
    const doc = docOf(id, docId);
    if (!doc) throw new Error('This document is no longer there.');
    const clicked = click();
    const started = edits;
    return docText(id, docId).then(text => {
      if (note() !== clicked || edits !== started) return undefined;
      edits++;
      v().editing = { meetingId: id, docId, version: doc.version, rev: doc.rev, draft: text, conflict: null, mine: null };
      return render().then(() => focus('#meeting-doc-editor'));
    });
  }

  /** Saves the open edit. Its answer changes that edit only, and only while it is still the open
   *  one on the base (version and rev) this Save sent: unchanged since Save it closes; typed in
   *  since, it stays open on what this save stored (native keeps the version and adds one to the
   *  rev it was sent), so the next Save follows the person's own. A refusal shows the newer text
   *  beside the person's. Until all of that is on the edit a Save sends nothing (`saving`): its
   *  base would be the old one. */
  async function saveEdit(id, docId) {
    const ed = v().editing;
    if (!ed || ed.meetingId !== id || ed.docId !== docId || ed.saving) return;
    const doc = docOf(id, docId);
    const sent = { text: ed.draft, version: ed.version, rev: ed.rev };
    /** Still the open edit, on the base this Save sent (not started from a newer text since). */
    const mine = () => v().editing === ed && ed.version === sent.version && ed.rev === sent.rev;
    let saved = false;
    let draw = false;
    ed.saving = true;
    try {
      try {
        await mutate('meeting_doc', { meetingId: id, docId, action: 'edit', text: sent.text, baseVersion: sent.version, baseRev: sent.rev });
        saved = true;
      } catch (err) {
        if (err?.code !== 'conflict') throw err;
      }
      if (saved) {
        if (mine()) {
          if (ed.draft === sent.text) v().editing = null;
          else Object.assign(ed, { version: sent.version, rev: sent.rev + 1 });
        }
      } else if (mine()) {
        // Changed meanwhile: show the newer text; the person's edit stays and nothing is overwritten.
        cache.delete(id);
        const text = await docText(id, docId).catch(() => '');
        if (mine()) {
          const latest = docOf(id, docId) || doc;
          ed.conflict = { text, version: latest?.version, rev: latest?.rev };
          draw = true;
        }
      }
    } finally {
      ed.saving = false;
    }
    if (saved || draw) await render();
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

  async function gotoLine(id, ref, line) {
    const view = v();
    // Every click on a line is a move of its own, so an older one's late answer never wins.
    const clicked = click();
    let index = Number.isInteger(line) ? line : null;
    if (index === null && ref) {
      if (entry(id).transcript === undefined) await read(id, 'transcript', { part: 'transcript' });
      // The person moved on while the transcript was read (another meeting, section, page or
      // view, or a newer click): they stay there. The transcript read is kept.
      if (note() !== clicked) return;
      const segments = entry(id).transcript?.segments || [];
      const at = lineAt(segments, ref);
      index = at >= 0 ? at : null;
    }
    Object.assign(view, { selected: id, pane: 'transcript', tq: '', speaker: '', focusLine: index });
    if (sections()) showTab('transcript');
    await rerender();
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

  // ---------------------------------------------------------------- the action items column

  /** Meetings with "Add N to Tasks" in flight: a second click while one runs is ignored. */
  const addingItems = new Set();

  /** The column's tasks and ticks for `id`, read fresh (the review's tasks change once an add
   *  succeeds, and a tick made while an add is in flight must count). */
  const itemsFor = id => ({ m: { id }, tasks: meetingTasks(snap(), id) });

  /** Calls the task target's `add` with the column's current ticks (`ticksOf`): moves the added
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
      // the column's ticks now, drop the ones this add just moved off To review (pruning may not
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

  async function addTask(id, f) {
    const text = String(f.get('text') || '').trim();
    if (!text) return focus(`[data-form="meeting-task"][data-id="${quoted(id)}"] [name=text]`);
    const owner = String(f.get('owner') || '').trim();
    const name = owner ? (item(id)?.ev?.data?.attendees || []).concat(item(id)?.ev?.data?.organizer || []).find(p => String(p?.address || '').toLowerCase() === owner.toLowerCase())?.name || null : null;
    await mutate('task_save', { text, owner: owner || null, ownerName: name || (owner === snap().connection?.email ? snap().connection?.displayName : null), status: 'todo', meetingId: id });
    focus(`[data-form="meeting-task"][data-id="${quoted(id)}"] [name=text]`);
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
      case 'meeting-day-fold': {
        const day = el.dataset.day;
        if (alt) view.folded = Object.fromEntries(model().days.map(d => d.key).filter(k => k !== day).map(k => [k, true]));
        else if (view.folded[day]) view.folded = Object.fromEntries(Object.entries(view.folded).filter(([k]) => k !== day));
        else view.folded = { ...view.folded, [day]: true };
        return render();
      }
      case 'meeting-fold-all': view.folded = Object.fromEntries(model().days.map(d => [d.key, true])); return render();
      case 'meeting-unfold-all': view.folded = {}; return render();
      case 'meeting-needs-fold': view.needsFolded = !view.needsFolded; return render();
      case 'meeting-hide': return hide(id);
      case 'meeting-hide-series': return hide(id, { series: true });
      case 'meeting-unhide': return unhide(id);
      // Default: a meeting section (`notes` …) is the page section tab `mtg-notes` …, wherever it sits.
      case 'meeting-tab': {
        if (!sections()) return undefined;
        if (el.dataset.id) view.selected = el.dataset.id;
        view.pane = MEETING_SECTIONS.includes(el.dataset.tab) ? el.dataset.tab : 'notes';
        showTab(view.pane);
        await rerender();
        return focus(`[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-${quoted(view.pane)}"]`);
      }
      case 'meeting-tasks-accept': return acceptAll(id);
      // A pane behind ⋯ (or Review, with the column off), and back to the summary.
      case 'meeting-pane':
        view.pane = PANES.includes(el.dataset.pane) ? el.dataset.pane : 'summary';
        await rerender();
        return focus('.ws-mtg-strip [data-action="meeting-back"]');
      // A person's tasks in the people popover, with the column on: it already shows beside
      // whatever pane is open (the popover itself just closed, the same way any step in a menu
      // does, above), so bring it into view rather than change the pane.
      case 'meeting-items-focus':
        return focus('.ws-mtg-items [data-action="meeting-item-add-open"]', { scroll: true });
      case 'meeting-back':
        view.pane = 'summary';
        await rerender();
        return focusShownTab(id);
      // The strip: a summary tab, its primary (Copy, Make <name>, Try again), and ⋯'s Make again and Edit.
      case 'meeting-summary-tab': return showSummaryTab(id, el.dataset.key);
      case 'meeting-copy-tab': return copyTab(id, el.dataset.key);
      case 'meeting-make-tab': return guarded(id, () => makeNotes(id, { templateId: el.dataset.template, findTasks: true }));
      case 'meeting-edit-tab':
        Object.assign(view, { pane: 'notes', docView: { ...view.docView, [id]: docId } });
        await setCompare(false);
        syncHash();
        return startEdit(id, docId);
      case 'meeting-list-toggle': {
        const hide = !listSection()?.collapsed;
        // Showing the list ends Side by side.
        if (!hide) view.compare = false;
        return collapseList(hide);
      }
      case 'meeting-people-all': view.peopleAll = id; return render();
      // "Who is this?" on a transcript line: that voice in the speaker list above the lines.
      case 'meeting-name-speaker': return focus(`select[data-action="meeting-speaker"][data-voice="${quoted(el.dataset.voice || '')}"]`, { scroll: true });
      case 'meeting-compare': await setCompare(el.dataset.v === '1'); return render();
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
      // The action items column: a checkbox, which row is open, "Add N to Tasks" and Undo, "+ Add".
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
      // Knowledge (`obsidian`)
      case 'meeting-kn-open': {
        const vaultId = el.dataset.vault || '';
        const pagePath = pagePathOf(vaultId, el.dataset.path || '', id);
        const rest = vaultId ? `${encodeURIComponent(vaultId)}/pages${pagePath ? `/${encodeURIComponent(pagePath)}` : ''}` : '';
        return openPlugin('knowledge', rest);
      }
      case 'meeting-kn-save': {
        const m = item(id);
        const vaultId = el.dataset.vault || kn.defaultVaultId || kn.vaults[0]?.id;
        if (!m || !vaultId) return undefined;
        const replace = el.dataset.replace === '1';
        const transcriptMode = snap().settings?.meetings?.knowledgeTranscriptMode || 'raw_link';
        const compileTopics = !!snap().settings?.meetings?.knowledgeCompileTopics;
        try {
          const res = await pluginCall('save_minutes', {
            call: callIdOf(m),
            vaults: [vaultId],
            replace,
            anyway: true,
            transcriptMode,
            compileTopics,
          });
          await loadKnowledge(m, { force: true });
          const notePath = res?.path || res?.saved?.[0]?.path || kn.byMeeting[id]?.saved?.at(-1)?.path || '';
          const pagePath = pagePathOf(vaultId, notePath, id);
          const vName = vaultNameOf(vaultId);
          const kept = res?.state === 'kept' || res?.saved?.[0]?.state === 'kept';
          await render();
          return toast(
            kept
              ? `Kept your edits in ${vName} — use Re-sync to replace`
              : (replace ? `Re-synced notes & transcript to ${vName}` : `Saved to ${vName}`),
            kept ? 'info' : 'success',
            {
              label: 'Open',
              run: () => openPlugin('knowledge', `${encodeURIComponent(vaultId)}/pages${pagePath ? `/${encodeURIComponent(pagePath)}` : ''}`),
            },
          );
        } catch (err) {
          return toast(err?.message || 'Couldn’t save to Knowledge.', 'error');
        }
      }
      case 'meeting-kn-queue': {
        const m = item(id);
        const vaultId = el.dataset.vault;
        if (!m || !vaultId) return undefined;
        await mutate('meeting_set', { meetingId: id, knowledgeVault: vaultId });
        await pluginCall('queue_call', {
          call: callRefOf(m),
          vaultId,
          vaults: [vaultId],
          transcriptMode: snap().settings?.meetings?.knowledgeTranscriptMode || 'raw_link',
        }).catch(() => null);
        await loadKnowledge(m, { force: true });
        await render();
        return toast(`Will sync “${titleOf(id)}” to ${vaultNameOf(vaultId)} when notes finish`, 'success');
      }
      case 'meeting-kn-skip': {
        const m = item(id);
        if (!m) return undefined;
        await mutate('meeting_set', { meetingId: id, knowledgeVault: 'off' });
        await pluginCall('queue_call', { call: callRefOf(m), mode: 'skip' }).catch(() => null);
        await loadKnowledge(m, { force: true });
        await render();
        return toast(`Won’t sync “${titleOf(id)}” to Knowledge`, 'info');
      }
      // Documents
      case 'doc-view':
        view.docView[id] = docId;
        await setCompare(false);
        return render();
      case 'doc-compare-pick':
        if (el.dataset.side === 'left') view.docView[id] = el.value; else view.compareWith[id] = el.value;
        if (view.docView[id] === view.compareWith[id]) view.compareWith[id] = (record(id)?.data?.docs || []).find(d => d.id !== view.docView[id])?.id;
        return render();
      case 'doc-version': {
        const key = `${id}:${docId}`;
        if (el.value) view.version[key] = Number(el.value); else delete view.version[key];
        return render();
      }
      case 'doc-version-current': delete view.version[`${id}:${docId}`]; return render();
      case 'doc-use-version': {
        const version = Number(el.dataset.version);
        const doc = docOf(id, docId);
        // Over the version shown now only: native refuses when the document changed since.
        await mutate('meeting_doc', { meetingId: id, docId, action: 'version', version, baseVersion: doc?.version, baseRev: doc?.rev });
        delete view.version[`${id}:${docId}`];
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
        await writeText(await docText(id, docId, Number(view.version[`${id}:${docId}`]) || null));
        return toast('Copied as Markdown', 'success');
      case 'doc-save': {
        const doc = docOf(id, docId);
        const version = Number(view.version[`${id}:${docId}`]) || null;
        const folder = String(record(id)?.data?.folder || '').split(/[\\/]/).filter(Boolean).pop() || 'meeting';
        downloadText(`${folder}-${version ? `v${version}-` : ''}${doc?.file || `${docId}.md`}`, await docText(id, docId, version));
        return toast('Saved a copy to your Downloads', 'success');
      }
      case 'doc-edit': return startEdit(id, docId);
      case 'doc-edit-cancel': {
        const ed = view.editing;
        const original = ed ? data(ed.meetingId).docs?.[ed.docId]?.text : null;
        if (ed && original !== undefined && original !== null && ed.draft !== original) {
          return confirmModal({ title: 'Discard your changes?', text: 'Your edit to these notes isn’t saved.', confirm: 'Discard', variant: 'danger', initialFocus: 'cancel', onConfirm: async () => { view.editing = null; await render(); } });
        }
        view.editing = null;
        return render();
      }
      case 'doc-edit-save': return saveEdit(id, docId);
      case 'doc-edit-rebase': {
        const ed = view.editing;
        if (!ed?.conflict) return undefined;
        Object.assign(ed, { mine: ed.draft, draft: ed.conflict.text, version: ed.conflict.version, rev: ed.conflict.rev, conflict: null });
        await render();
        return focus('#meeting-doc-editor');
      }
      case 'doc-edit-copy': {
        const ed = view.editing;
        await writeText(ed?.mine || ed?.draft || '');
        return toast('Your edit is copied', 'success');
      }
      default: return undefined;
    }
  }

  /** Fields typed into: the document editor keeps its draft in the view state, and the Notes
   *  pane's Make notes form (`data-make`) what was chosen and typed, so a render keeps them. */
  function input(el) {
    if (el?.id === 'meeting-doc-editor' && v().editing) {
      v().editing.draft = el.value;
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
    else if (el.name === 'findTasks' || el.name === 'remember' || el.name === 'knowledgeSync' || el.name === 'knowledgeCompileTopics') kept[el.name] = !!el.checked;
    else if (el.name === 'knowledgeVault') kept.knowledgeVault = String(el.value ?? '');
    return true;
  }

  /** The person left a meeting: its unsent Make notes form starts afresh next time, and the
   *  action items column's "+ Add", open row, last add (its Undo) and add error go — none is kept
   *  per meeting (`v.addOpen`, `v.itemOpen`, `v.added` and `v.addError` are single, page-wide
   *  values, not maps). `meeting: false` (notes just queued, still on the meeting) keeps the
   *  last add and its error. */
  function leave(id, { meeting = true } = {}) {
    if (id && v().makeForm) delete v().makeForm[id];
    Object.assign(v(), { addOpen: false, itemOpen: null }, meeting ? { added: null, addError: null } : {});
  }

  /** Forms: the Notes pane's Make notes and a task added from the Action items pane. */
  async function submit(form, f) {
    const id = form.dataset.id;
    if (form.dataset.form === 'meeting-notes') {
      // What the view state kept wins over the form's fields (a render may have rebuilt them).
      const kept = v().makeForm?.[id] || {};
      const { runWith, ...chosen } = kept;
      const options = formOptions(f, id, chosen);
      // The progress line shows with the click (a preview); native's answer brings the toast.
      const queued = await makeWithRun(id, options, v().makeForm?.[id] || null, 'notes-run');
      const name = (snap().noteTemplates || []).find(t => t.id === options.templateId)?.name || 'notes';
      if (queued) {
        // Still on this meeting: its last add keeps its Undo.
        leave(id, { meeting: false });
        toast(`Making ${name} for “${titleOf(id)}”`, 'success');
      }
      return undefined;
    }
    if (form.dataset.form === 'meeting-task') return addTask(id, f);
    return undefined;
  }

  /** The task target's own name, for "Add N to …" and the column's other strings. */
  const taskLabel = () => taskTarget.label || 'Tasks';

  return { open: way(open), openMeeting: way(openMeeting), handle: way(handle), input, submit: way(submit), key: way(key), load, follow, arrive, leaveView, changeView, moved, acceptTask, data, glossary, knowledge, forgetKnowledge, taskLabel, ensureSelection, makeNotesDialog, importDialog, problem, guarded, makeNotes, transcriptsOn, forgetGlossary, contextMenu };
}
