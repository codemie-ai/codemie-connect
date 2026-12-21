// The Meetings controller (spec "Meetings page"): opening a meeting from anywhere (`open`), the
// list (filters, search, folding days, hiding meetings, the row menu), selection and ↑/↓, the four tabs (page sections,
// which can sit side by side; the list's section collapses), Make notes (one meeting, for all, Try again),
// Check now, Download again, Import, speakers, the template and automatic notes, documents (view,
// Side by side, versions, main, delete, edit against the version it was opened on), files, and
// the right next step for every error. It keeps a per-meeting cache of `meeting_read` answers
// that a change of the meeting record's revision empties. app.js routes the `meeting-*` and
// `doc-*` actions here; everything it touches is injected, so node:test drives it without a
// browser. No optimistic updates: every change is an operation and the snapshot after it.
import { escapeHtml } from './store.js';
import { DEFAULT_FILTERS } from './tasks-model.js';
import { quoted, saveTask } from './tasks-controller.js';
import { formatDate, formatTime } from './format.js';
import {
  TABS, callOfMeeting, catchUpLine, failedNotesJob, isHidden, laneFor, pickerGroups, lineAt, listModel, listOrder, firstPick, meetingItems, meetingTasks, parseGlossary, quoteLine, readHidden, resolveKnowledgeTarget, resolveTemplate, rulesOf, seriesOf, viewLines,
} from './meetings-model.js';
import { paneOf } from './dock-model.js';
import { importBody, makeNotesBody } from './view-meetings.js';
import { plural } from './view-meeting-tabs.js';
import { pickerBody } from './view-meeting-picker.js';
import { deletableParts, deleteBody, deleteCopy } from './view-meeting-sources.js';

const IMPORT_MAX = 5 * 1024 * 1024;
const GLOSSARY_FOR_MS = 60_000;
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
 * `#/meetings/<id>/<tab>` after a selection or tab change; `ensureClaudeChoice()` asks which
 * Claude writes (null when cancelled); `moveTask(id, status, {log})` the Tasks board's move;
 * `connect(capabilities)` a Microsoft sign-in for more access; `showEvent(id)` the calendar's
 * event card; `canRender()` whether a read may re-render now. `dock` is the page's sections:
 * `layout()`, `collapse(id, on)` (a section, or the one holding tab `id`; it re-renders),
 * `visible()` the tabs in view, and `show(id)` brings tab `id` into view in the section that
 * holds it (the caller re-renders).
 */
export function createMeetingsController({
  state, store, snap, mutate, render, route = async () => {}, openModal = () => null, confirmModal = () => {}, toast = () => {},
  writeText = async () => {}, downloadText = () => {}, focus = () => {}, setPref = () => {}, syncHash = () => {}, now = () => Date.now(),
  ensureClaudeChoice = async () => null, moveTask = null, connect = null, showEvent = null, canRender = () => true,
  pluginCall = async () => null, openPlugin = async () => {}, onLive = null,
  dock = { layout: () => null, collapse: async () => false, visible: () => [], show: () => {} },
}) {
  const v = () => state.meetings;
  const items = () => meetingItems(snap(), now());
  const item = id => items().find(m => m.id === id) || null;
  const record = id => snap().records.find(r => r.kind === 'meeting' && r.id === id) || null;
  const docOf = (id, docId) => (record(id)?.data?.docs || []).find(d => d.id === docId) || null;
  /** With Meeting Recorder off, notes read Teams' transcript only: a meeting whose only
   *  transcript is its recording has none to make notes from (native `feature_off`). */
  const RECORDER_OFF = 'Turn on Meeting Recorder to make notes from your recording.';
  const needsRecorder = id => {
    const d = record(id)?.data || {};
    const ready = (d.recordings || []).some(x => x.state === 'ready');
    const teams = (d.transcriptIds || []).length > 0 || !!d.imported;
    return ready && !teams && !snap()?.features?.includes('recording');
  };
  const titleOf = id => item(id)?.title || record(id)?.data?.title || 'this meeting';
  const missing = () => new Error('This meeting is no longer in your calendar. Refresh and try again.');
  /** The list as it shows now (the Needs you card and the days), and its rows in screen order. */
  const model = () => listModel(snap(), v(), { now: now(), zone: snap().settings?.timeZone || 'UTC' });
  const order = () => listOrder(model(), v());

  // ---------------------------------------------------------------- reads

  /** id → {rev, transcript, files, docs: {key: {text}|{error}}, pending}; `rev` is the meeting
   *  record's revision when it was read (a new revision empties it). */
  const cache = new Map();
  let glossaryRead = { at: 0, value: null, pending: false };
  const revOf = id => record(id)?.revision || '';
  function entry(id) {
    let c = cache.get(id);
    if (!c || c.rev !== revOf(id)) {
      c = { rev: revOf(id), transcript: undefined, files: undefined, docs: {}, pending: new Set() };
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

  /** Reads one part of a meeting folder into the cache; true when it read something new. */
  async function read(id, key, request) {
    const c = entry(id);
    if (c.pending.has(key)) return false;
    c.pending.add(key);
    let value;
    try {
      value = await store.query('meeting_read', { meetingId: id, ...request });
    } catch (err) {
      value = { error: { code: err?.code || 'error', message: err?.message || String(err) } };
    } finally {
      c.pending.delete(key);
    }
    if (cache.get(id) !== c) return false;
    // The popover starts from the lines read here (a reload mid-call).
    if (key === 'transcript' && value?.live && recordingHere(id)?.stamp === value.live.stamp) onLive?.({ meetingId: id, stamp: value.live.stamp, lines: value.live.lines });
    if (key === 'transcript') c.transcript = value?.error ? value : { ...value, segments: Array.isArray(value?.segments) ? value.segments : [] };
    else if (key === 'files') c.files = value?.error ? value : { files: Array.isArray(value?.files) ? value.files : [] };
    else c.docs[key.slice(4)] = value?.error ? value : { text: String(value?.text ?? '') };
    return true;
  }

  /** The recorder, while it records meeting `id` with the feature on. */
  const recordingHere = id => {
    const r = snap()?.recorder;
    return snap()?.features?.includes('recording') && r?.state === 'recording' && r.meetingId === id ? r : null;
  };

  /** New live lines (`recording:live`) join those read for the meeting. Answers all its live lines,
   *  or null when none were read for it (the read brings them). Past a gap, it reads again. */
  function liveHeard({ meetingId, stamp, lines } = {}) {
    const c = cache.get(meetingId);
    if (!c || c.rev !== revOf(meetingId) || !c.transcript || c.transcript.error || !Array.isArray(lines)) return null;
    if (c.transcript.live?.stamp !== stamp) c.transcript.live = { stamp, lines: [] };
    const have = c.transcript.live.lines;
    const last = have.length ? have[have.length - 1].n : -1;
    const fresh = lines.filter(l => Number.isInteger(l?.n) && l.n > last);
    if (fresh.length && fresh[0].n > last + 1) {
      // A line was missed (the read came before it): read again.
      c.liveStamp = undefined;
      c.transcript = undefined;
      load().catch(() => {});
      return null;
    }
    have.push(...fresh);
    return have;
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

  /** The selected meeting, or the first in the list when there is none (or it is gone). */
  function ensureSelection() {
    const s = snap();
    const all = meetingItems(s, now());
    if (v().selected && all.some(m => m.id === v().selected)) return v().selected;
    v().selected = firstPick(model(), v());
    return v().selected;
  }

  // ---------------------------------------------------------------- the sections

  /** The meeting tabs in view (`notes` …), in every section. */
  const shownTabs = () => dock.visible().map(id => id.replace(/^mtg-/, '')).filter(tab => TABS.includes(tab));
  /** Brings meeting tab `tab` into view, in the section that holds it. */
  const showTab = tab => dock.show(`mtg-${tab}`);

  /**
   * The tab the hash names follows the sections: the one meeting tab `fresh` brought into view
   * (a tab chosen, moved or expanded there), or, when the one chosen last is out of view, the
   * first meeting tab in view.
   */
  function follow(fresh = []) {
    const shown = shownTabs();
    const came = fresh.map(id => id.replace(/^mtg-/, '')).filter(tab => shown.includes(tab));
    if (came.length === 1) v().tab = came[0];
    else if (shown.length && !shown.includes(v().tab)) v().tab = shown[0];
  }

  /** The list's section collapsed (`on`) or expanded; it re-renders. */
  const collapseList = on => dock.collapse('mtg-list', on);
  const listSection = () => {
    const layout = dock.layout();
    return layout ? paneOf(layout, 'mtg-list') : null;
  };

  /** Reads what the open meeting's tabs in view show that isn't read yet, then re-renders once. */
  async function load() {
    if (state.route !== 'meetings') return;
    const id = v().selected;
    const m = id && item(id);
    if (!m) return;
    const rec = m.rec?.data || {};
    const saved = ['downloaded', 'ready', 'failed'].includes(m.state) && !!rec.folder;
    const c = entry(id);
    const shown = shownTabs();
    const needsKn = !obsidianUnavailable() && (
      !!kn.pendingSummary
      || kn.pendingCalls.has(m.id)
      || !kn.at
      || now() - kn.at >= KN_SUMMARY_MS
      || (kn.vaults.length > 0 && (kn.byMeeting[m.id] === undefined || kn.byRev[m.id] !== revKeyOf(m)))
    );
    const jobs = needsKn ? [loadKnowledge(m)] : [];
    // The part being recorded here: its live lines come with the transcript, once for the part.
    const here = recordingHere(id);
    if ((saved || here) && (c.transcript === undefined || (here && c.liveStamp !== here.stamp))) {
      if (here) c.liveStamp = here.stamp;
      jobs.push(read(id, 'transcript', { part: 'transcript' }));
    }
    if (shown.includes('transcript')) jobs.push(loadGlossary());
    if (shown.includes('files') && rec.folder && c.files === undefined) jobs.push(read(id, 'files', { part: 'files' }));
    if (shown.includes('notes') && saved) {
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
   *  filter switches when it doesn't show the meeting, `tab` opens (the same meeting keeps its
   *  tab), `line` highlights a transcript line. */
  async function open(id, tab = null, line = null, src = null) {
    const m = item(id);
    if (!m) {
      toast('This meeting is no longer in your calendar.', 'error');
      return;
    }
    // A task's quote (the Tasks page): the line it is on now.
    const focusLine = Number.isInteger(line) ? await taskLine(id, line, src) : null;
    const view = v();
    const same = view.selected === id;
    if (!same) leave(view.selected);
    Object.assign(view, laneFor(m, view.filter, view.showNone), {
      q: '', selected: id,
      tab: TABS.includes(tab) ? tab : same ? view.tab : 'notes',
      focusLine,
    });
    if (src) view.trSource = src;
    if (!same || Number.isInteger(line)) Object.assign(view, { tq: '', speaker: '' });
    if (!same) view.peopleAll = null;
    // A meeting opened from elsewhere shows in the list: its day (or the card) unfolds.
    const shown = model();
    const day = shown.days.find(d => d.items.some(x => x.id === id));
    if (day && view.folded[day.key]) view.folded = Object.fromEntries(Object.entries(view.folded).filter(([k]) => k !== day.key));
    if (shown.needs.some(x => x.id === id)) view.needsFolded = false;
    showTab(view.tab);
    await route('meetings');
    focus([`[data-action="meeting-select"][data-id="${quoted(id)}"]`]);
  }

  /** Makes `id` the open meeting, without the last one's transcript search, speaker, line and
   *  guest list. */
  function pick(id) {
    const view = v();
    if (view.selected === id) return;
    leave(view.selected);
    Object.assign(view, { selected: id, tq: '', speaker: '', focusLine: null, peopleAll: null });
  }

  async function select(id) {
    pick(id);
    await rerender();
  }

  /** Side by side takes the list's room: its section collapses, unless it holds the notes too,
   *  and opens again afterwards unless it was collapsed before. */
  async function setCompare(on) {
    const view = v();
    if (!!on === !!view.compare) return;
    view.compare = !!on;
    const list = listSection();
    if (on) {
      view.listBefore = !list || list.collapsed || list.tabs.includes('mtg-notes');
      if (!view.listBefore) await collapseList(true);
    } else if (view.listBefore === false && list?.collapsed) await collapseList(false);
  }

  /** ↑/↓ on the list moves the selection (not while typing, in a dialog or in the meeting). */
  async function key(ev) {
    if (ev.key === 'Escape' && v().rowMenu) {
      v().rowMenu = null;
      await render();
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

  /** The open meeting just left the list (`gone`: hidden, unless hidden ones show): the next row
   *  of `before` opens, else the one above. */
  function moveOff(before, gone = id => !v().showHidden && isHidden(item(id), v().hidden)) {
    const view = v();
    if (!gone(view.selected)) return;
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
        return toast('Choose which Claude writes your meeting notes.', 'error', { label: 'Open Settings › Claude', run: () => route('settings', 'ai') });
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
        if (err.class === 'needs_login') return toast(err.message || 'Claude needs you to sign in again.', 'error', { label: 'Open Settings › Claude', run: () => route('settings', 'ai') });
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
  async function makeNotes(id, { templateId, wishes = '', findTasks = true, remember = false, batch = false, knowledgeVault, knowledgeTranscriptMode, knowledgeCompileTopics, source }) {
    if (!templateId) throw new Error('Choose a note template.');
    if (needsRecorder(id)) throw new Error(RECORDER_OFF);
    const knExtra = {};
    if (knowledgeVault) knExtra.knowledgeVault = knowledgeVault;
    if (knowledgeTranscriptMode) knExtra.knowledgeTranscriptMode = knowledgeTranscriptMode;
    if (typeof knowledgeCompileTopics === 'boolean') knExtra.knowledgeCompileTopics = knowledgeCompileTopics;
    // Remake from: the transcript the notes are made from (a recorded meeting only).
    if (source) knExtra.source = source;
    return withChoice(() => mutate('meeting_notes', { meetingId: id, templateId, wishes, findTasks, remember, ...(batch ? { batch: true } : {}), ...knExtra }));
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
    if (needsRecorder(id)) return toast(RECORDER_OFF, 'info');
    await loadKnowledge(m);
    m = item(id) || m;
    const s = snap();
    const zone = s.settings.timeZone;
    const docs = m.rec?.data?.docs || [];
    const dialog = openModal({
      title: docs.length ? 'Another summary' : 'Make notes',
      subtitle: `${m.title} · ${formatDate(m.start, zone, { weekday: 'short', month: 'short', day: 'numeric' })}, ${formatTime(m.start, zone)}`,
      body: makeNotesBody(s, m, { now: now(), reads: data, knowledge: knowledge() }),
      submit: 'Make notes', variant: 'magic', size: 'lg',
      // The dialog closes with the click: the progress line shows at once (a preview). Native's
      // answer brings the toast, or the problem's toast with the way on.
      onSubmit: f => {
        const options = formOptions(f, id);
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

  /** Make notes for `picked`, each with its own template; `vault` (a vault id or `off`) goes
   *  with every one, '' leaves each meeting's own. */
  async function makeBatch(picked, vault) {
    const s = snap();
    const rules = rulesOf(s);
    const result = await eachMeeting(picked, m => makeNotes(m.id, { templateId: resolveTemplate(m.ev, m.rec, s, rules).id, wishes: '', findTasks: true, remember: false, batch: true, ...(vault ? { knowledgeVault: vault } : {}) }));
    batchToast(result, picked.length, { verb: 'Making notes for', noun: 'meeting', all: n => `Making notes for ${plural(n, 'meeting')}. Each uses its own template.` });
  }

  // ---------------------------------------------------------------- catching up (spec 2026-12-09)

  /** The catch-up line as the page shows it. */
  const catchUp = () => catchUpLine(snap(), v().gapSeen, items(), now(), v().hidden);
  const pickLabel = n => (n ? `Make notes for ${n}` : 'Make notes');
  /** The open picker: its dialog and the meetings it lists. */
  let picker = null;

  /** "Make notes for…": the transcripts without notes the Needs you card holds (a search or a
   *  hidden meeting narrows them), the catch-up line's first. From the line its meetings start
   *  ticked, from the card all of them. */
  async function pickNotes({ from }) {
    await loadKnowledge();
    const s = snap();
    // From every meeting, whatever the list shows: the line is there in every filter, and its
    // meetings are the picker's first group even while a search narrows the list.
    const every = listModel(s, { ...v(), filter: 'all', ...(from === 'line' ? { q: '' } : {}) }, { now: now(), zone: s.settings?.timeZone || 'UTC' });
    const groups = pickerGroups(every, catchUp());
    const all = [...groups.missed, ...groups.earlier];
    if (!all.length) {
      toast('Every transcript here already has notes.', 'info');
      return null;
    }
    const ticked = new Set((from === 'line' ? groups.missed : all).map(m => m.id));
    const vaults = kn.vaults;
    const kept = v().batchVault;
    const vault = kept === 'off' || vaults.some(x => x.id === kept) ? kept : '';
    const dialog = openModal({
      title: 'Make notes for…',
      body: pickerBody(s, groups, { ticked, vaults, vault, zone: s.settings.timeZone }),
      submit: pickLabel(ticked.size), variant: 'magic', size: 'lg',
      // The dialog closes with the click; the batch's toast follows, as Make notes does.
      onSubmit: (f, dlg) => {
        const ids = new Set(f.getAll('pick').map(String));
        const picked = all.filter(m => ids.has(m.id));
        if (!picked.length) throw new Error('Tick at least one meeting.');
        // Without the vault list (the lookup failed) a remembered "Don't send" still goes:
        // leaving it out would let native send the notes to the default vault.
        const chosen = vaults.length ? String(f.get('vault') ?? '') : vault === 'off' ? 'off' : '';
        if (vaults.length) {
          v().batchVault = chosen;
          setPref('codemie.meetings.batchVault', JSON.stringify(chosen));
        }
        dlg?.close?.();
        return makeBatch(picked, chosen);
      },
    });
    dialog?.classList?.add('ws-mtg-pick-modal');
    picker = { dialog, all };
    dialog?.addEventListener?.('change', refreshPicker);
    dialog?.addEventListener?.('close', () => { if (picker?.dialog === dialog) picker = null; });
    refreshPicker();
    return dialog;
  }

  /** The picker's button counts the ticked meetings; with each meeting's own vault, the hint says
   *  how many of them have none (their notes stay out of Knowledge). */
  function refreshPicker() {
    const form = picker?.dialog?.querySelector?.('form');
    if (!form) return;
    const ids = new Set([...form.querySelectorAll('input[name="pick"]:checked')].map(x => x.value));
    const submit = form.querySelector('[type=submit]');
    if (submit) {
      submit.textContent = pickLabel(ids.size);
      submit.disabled = !ids.size;
    }
    const hint = form.querySelector('[data-vault-hint]');
    if (!hint) return;
    const s = snap();
    const plugin = { vaults: kn.vaults, defaultVaultId: kn.defaultVaultId };
    const none = form.querySelector('select[name="vault"]')?.value ? 0
      : picker.all.filter(m => ids.has(m.id) && resolveKnowledgeTarget(m, s, undefined, plugin).mode === 'none').length;
    hint.textContent = none ? `${none} of these won’t go to Knowledge: no vault set` : '';
  }

  /** The picker group's All / None. */
  function pickerTick(el, on) {
    for (const box of el?.closest?.('fieldset')?.querySelectorAll?.('input[name="pick"]') || []) box.checked = on;
    refreshPicker();
  }

  /** Closing the catch-up line: the newest gap it showed is seen; a later gap brings it back. */
  async function closeGap() {
    const at = catchUp()?.at;
    if (at) {
      v().gapSeen = at;
      setPref('codemie.meetings.gapSeen', JSON.stringify(at));
    }
    await render();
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

  function startEdit(id, docId) {
    const doc = docOf(id, docId);
    if (!doc) throw new Error('This document is no longer there.');
    return docText(id, docId).then(text => {
      v().editing = { meetingId: id, docId, version: doc.version, rev: doc.rev, draft: text, conflict: null, mine: null };
      return render().then(() => focus('#meeting-doc-editor'));
    });
  }

  async function saveEdit(id, docId) {
    const ed = v().editing;
    if (!ed || ed.meetingId !== id || ed.docId !== docId) return;
    const doc = docOf(id, docId);
    try {
      await mutate('meeting_doc', { meetingId: id, docId, action: 'edit', text: ed.draft, baseVersion: ed.version, baseRev: ed.rev });
    } catch (err) {
      if (err?.code !== 'conflict') throw err;
      // Changed meanwhile: show the newer text; the person's edit stays and nothing is overwritten.
      cache.delete(id);
      const text = await docText(id, docId).catch(() => '');
      const latest = docOf(id, docId) || doc;
      ed.conflict = { text, version: latest?.version, rev: latest?.rev };
      await render();
      return;
    }
    v().editing = null;
    await render();
    toast(`Saved to ${doc?.file || 'the meeting folder'}`, 'success');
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

  // ---------------------------------------------------------------- Delete recordings…

  /** The open "Delete recordings…" dialog, its parts and whether its meeting is an ad-hoc call. */
  let deleting = null;

  /** "Delete recordings…": a box for each part (one part: no list), Cancel, and a danger button
   *  that counts the parts ticked. Native deletes them for good; a refusal shows in the dialog.
   *  An ad-hoc call left with no part goes whole, and the next meeting opens. */
  function deleteRecordingsDialog(id) {
    const r = record(id)?.data || {};
    const parts = Array.isArray(r.recordings) ? r.recordings : [];
    if (!parts.length) throw new Error('This meeting has no recording.');
    const list = deletableParts(parts, snap().settings?.timeZone || 'UTC', data(id).transcript);
    const chosen = list.length === 1 && !list[0].busy ? [list[0].stamp] : [];
    const copy = deleteCopy(parts, chosen, !!r.adhoc);
    const dialog = openModal({
      title: 'Delete recordings?', subtitle: titleOf(id),
      body: deleteBody(list, copy),
      submit: copy.submit, variant: 'danger', initialFocus: 'cancel', guard: true,
      onSubmit: async f => {
        const stamps = f.getAll('stamp').map(String);
        if (!stamps.length) throw new Error('Choose the parts to delete.');
        const before = order();
        let answer;
        try {
          answer = await mutate('meeting_recording_delete', { meetingId: id, stamps });
        } catch (err) {
          // A refusal (a part still busy) stays in the dialog. Any other failure closes it with
          // a toast, as some parts may be gone already and the list would be out of date.
          if (err?.code === 'validation') throw err;
          if (err?.code === 'folder_missing') toast(err.message, 'error');
          else {
            try { problem(err, id); } catch { toast(err?.message || 'The recordings couldn’t all be deleted.', 'error'); }
          }
          return undefined;
        }
        if (answer?.deleted === 'meeting') {
          moveOff(before, x => x === id || !item(x) || (!v().showHidden && isHidden(item(x), v().hidden)));
          await rerender();
          // A folder outside the meetings folder is never removed: say where it stays.
          toast(answer.folderKept ? `Call deleted. Its folder isn’t in your meetings folder, so it was kept: ${answer.folderKept}` : 'Call deleted', 'success');
          return undefined;
        }
        toast(`Deleted ${plural(Number(answer?.count) || stamps.length, 'part')}`, 'success');
        return undefined;
      },
    });
    deleting = { dialog, parts, adhoc: !!r.adhoc };
    dialog?.addEventListener?.('change', refreshDelete);
    dialog?.addEventListener?.('close', () => { if (deleting?.dialog === dialog) deleting = null; });
    refreshDelete();
    return dialog;
  }

  /** The dialog's words and button follow the parts ticked. */
  function refreshDelete() {
    const form = deleting?.dialog?.querySelector?.('form');
    if (!form) return;
    const chosen = [...form.querySelectorAll('input[name="stamp"]:checked, input[name="stamp"][type="hidden"]')].map(x => x.value);
    const copy = deleteCopy(deleting.parts, chosen, deleting.adhoc);
    const submit = form.querySelector('[type=submit]');
    if (submit) {
      submit.textContent = copy.submit;
      submit.disabled = copy.disabled;
    }
    const text = form.querySelector('[data-rec-delete-text]');
    if (text) text.textContent = copy.text;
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

  /** The line of transcript view `src` that the task found on `line` of it quotes now. A
   *  recording's and Best of both's lines are numbered again when a recorded part is deleted, so
   *  the task's quote finds its line; with the quote gone, none, and the person is told. Teams'
   *  lines, and a line the transcript can't be read for, stay as saved. */
  async function taskLine(id, line, src) {
    const source = { recording: 'recording', best: 'combined' }[src];
    const t = source && meetingTasks(snap(), id).find(x => x.data.source === source && x.data.line === line);
    if (!t?.data.quote) return line;
    if (entry(id).transcript === undefined) await read(id, 'transcript', { part: 'transcript' });
    const heard = entry(id).transcript;
    if (!heard || heard.error) return line;
    const at = quoteLine(viewLines(heard, src), line, t.data.quote, t.data.speaker);
    if (at < 0) toast('The quoted words aren’t in the transcript any more.', 'info');
    return at < 0 ? null : at;
  }

  async function gotoLine(id, ref, line, src = null) {
    const view = v();
    // A task found in the recording or Best of both, and notes made from one, show in that
    // transcript; a note's time with no source counts in Teams'.
    if (src || ref) view.trSource = src || 'teams';
    let index = Number.isInteger(line) ? await taskLine(id, line, src) : null;
    if (index === null && ref) {
      if (entry(id).transcript === undefined) await read(id, 'transcript', { part: 'transcript' });
      // A note's time counts from the start of the transcript its notes were made from.
      const at = lineAt(viewLines(entry(id).transcript, view.trSource), ref);
      index = at >= 0 ? at : null;
    }
    Object.assign(view, { selected: id, tab: 'transcript', tq: '', speaker: '', focusLine: index });
    showTab('transcript');
    await rerender();
  }

  /** The meeting's tasks to review, accepted together: queued at once and each shown at once. */
  async function acceptAll(id) {
    const review = meetingTasks(snap(), id).filter(t => t.data.status === 'review');
    await Promise.all(review.map(t => (moveTask
      ? moveTask(t.id, 'todo', { log: 'Accepted from review' })
      : saveTask({ mutate }, t, { id: t.id, status: 'todo', log: 'Accepted from review' }))));
    if (review.length) toast(`${plural(review.length, 'task')} accepted. They’re on your board.`, 'success');
  }

  async function addTask(id, f) {
    const text = String(f.get('text') || '').trim();
    if (!text) return focus(`[data-form="meeting-task"][data-id="${quoted(id)}"] [name=text]`);
    const owner = String(f.get('owner') || '').trim();
    const name = owner ? (item(id)?.ev?.data?.attendees || []).concat(item(id)?.ev?.data?.organizer || []).find(p => String(p?.address || '').toLowerCase() === owner.toLowerCase())?.name || null : null;
    await saveTask({ mutate }, null, { text, owner: owner || null, ownerName: name || (owner === snap().connection?.email ? snap().connection?.displayName : null), status: 'todo', meetingId: id });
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
      case 'meeting-needs-fold': view.needsFolded = !view.needsFolded; return render();
      case 'meeting-hide': return hide(id);
      case 'meeting-rec-note-close': {
        const keys = String(el.dataset.keys || '').split(' ').filter(Boolean);
        view.recNotesClosed = [...new Set([...(view.recNotesClosed || []), ...keys])].slice(-200);
        setPref('codemie.meetings.recNotesClosed', JSON.stringify(view.recNotesClosed));
        return render();
      }
      case 'meeting-hide-series': return hide(id, { series: true });
      case 'meeting-unhide': return unhide(id);
      case 'meeting-tab': {
        // A meeting tab (`notes` …) is the section tab `mtg-notes` …, wherever it sits.
        if (el.dataset.id) view.selected = el.dataset.id;
        view.tab = TABS.includes(el.dataset.tab) ? el.dataset.tab : 'notes';
        showTab(view.tab);
        await rerender();
        return focus(`[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-${quoted(view.tab)}"]`);
      }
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
      case 'meeting-make-all': return pickNotes({ from: 'card' });
      case 'meeting-choose-notes': return pickNotes({ from: 'line' });
      case 'meeting-picker-all': return pickerTick(el, true);
      case 'meeting-picker-none': return pickerTick(el, false);
      case 'meeting-gap-close': return closeGap();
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
      // A recorded meeting's sources (only drawn while the recording feature is on).
      case 'meeting-tr-source':
        view.trSource = el.dataset.src || 'best';
        view.speaker = '';
        return render();
      case 'meeting-voice-name':
        return guarded(id, () => mutate('meeting_voice_name', { meetingId: id, stamp: el.dataset.stamp, voice: Number(el.dataset.voice), name: el.dataset.name || '' }));
      case 'meeting-remake':
        return guarded(id, async () => {
          const m = item(id);
          if (!m) throw missing();
          const r = record(id)?.data || {};
          // The document on screen is the one made again.
          const templateId = (docOf(id, v().docView[id]) || docOf(id, r.main))?.template || resolveTemplate(m.ev, m.rec, snap()).id;
          await makeNotes(id, { templateId, source: el.dataset.from });
          toast(`Making the notes of “${m.title}” again`, 'success');
        });
      case 'meeting-teams-later': return guarded(id, () => mutate('meeting_set', { meetingId: id, teamsAfterNotes: false }));
      case 'meeting-rec-retry':
        return guarded(id, async () => {
          await mutate('meeting_recording_retry', { meetingId: id, stamp: el.dataset.stamp });
          toast('Transcribing your recording again', 'success');
        });
      case 'meeting-rec-delete': return deleteRecordingsDialog(id);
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
      case 'meeting-transcript-whole':
        // A long transcript drawn whole, or again as the person scrolls.
        view.trWhole = view.trWhole === id ? '' : id;
        return render();
      case 'meeting-speaker-filter':
        // A speaker picked from the "+N" list closes the list as they join the row.
        el.closest?.('details.ws-menu')?.removeAttribute('open');
        view.speaker = el.dataset.key || '';
        return render();
      case 'meeting-goto-line': return gotoLine(id, el.dataset.t || null, el.dataset.line !== undefined && el.dataset.line !== '' ? Number(el.dataset.line) : null, el.dataset.src || null);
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
      case 'meeting-tasks-accept': return acceptAll(id);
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
   *  tab's Make notes form (`data-make`) what was chosen and typed, so a render keeps them. */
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

  /** The person left a meeting: its unsent Make notes form starts afresh next time. */
  function leave(id) {
    if (id && v().makeForm) delete v().makeForm[id];
  }

  /** Forms: the Notes tab's Make notes and a task added from the Tasks tab. */
  async function submit(form, f) {
    const id = form.dataset.id;
    if (form.dataset.form === 'meeting-notes') {
      // What the view state kept wins over the form's fields (a render may have rebuilt them).
      const kept = v().makeForm?.[id] || {};
      const options = formOptions(f, id, kept);
      // The progress line shows with the click (a preview); native's answer brings the toast.
      const queued = await guarded(id, () => makeNotes(id, options));
      const name = (snap().noteTemplates || []).find(t => t.id === options.templateId)?.name || 'notes';
      if (queued) {
        leave(id);
        toast(`Making ${name} for “${titleOf(id)}”`, 'success');
      }
      return undefined;
    }
    if (form.dataset.form === 'meeting-task') return addTask(id, f);
    return undefined;
  }

  return { open, handle, input, submit, key, load, follow, data, liveHeard, glossary, knowledge, forgetKnowledge, ensureSelection, makeNotesDialog, importDialog, problem, guarded, makeNotes, transcriptsOn, forgetGlossary, contextMenu };
}
