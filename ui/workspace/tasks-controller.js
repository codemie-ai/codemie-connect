// The Tasks controller (spec "Tasks page"): moves (drag and drop, the Move to menu, Accept,
// done), the drawer's fields, quick add, the New task dialog, delete and Dismiss with Undo, the
// Archive (archive, Archive all, restore, delete everything) and Escape. app.js routes the
// `task-*` and `tasks-*` actions here, the drawer's fields on `change`, quick add on submit and
// the board's pointer drags. Everything it touches is injected, so node:test drives it without a
// browser; only `attachBoardDrag` and the dialog's form are DOM.
// Every change is a `task_save` / `task_delete`. The store shows it at once (tasks-model.js
// `previewTaskSave`, `previewTaskDelete`) and the snapshot after it confirms it, so focus follows
// the click; a toast follows native's answer (a step that failed never shows a success), and a
// refused change comes back with its error.
import {
  COLUMNS, DEFAULT_FILTERS, archivedTasks, columnName, dueInfo, filterTasks, meOf, meetingOf, orderBetween, peopleFor, personName, sortTasks, splitDone, taskOrder, taskStatus, tasksOf,
} from './tasks-model.js';
import { isListed } from './meetings-model.js';
import { field, select, textArea, textInput } from './ui.js';
import { formatDate } from './format.js';
import { trackPress } from './press.js';

const plural = (n, one) => `${n} ${n === 1 ? one : `${one}s`}`;
const short = text => (String(text).length > 40 ? `${String(text).slice(0, 40)}…` : String(text));

/**
 * Saves a change to a task through the one door that knows where it lives. A provider task goes to
 * `provider_task` (`remove` for a delete, `withdraw` for an Undo); any other task to `task_save`,
 * or `task_delete` for `remove`. `store` is `{ mutate }`; `task` may be null for a new task.
 */
export function saveTask(store, task, change = {}) {
  const id = task?.id ?? change.id;
  if (task?.provider) return store.mutate('provider_task', { id, ...change });
  if (change.remove) return store.mutate('task_delete', { id });
  return store.mutate('task_save', task?.id && change.id === undefined ? { id, ...change } : change);
}

/** The toast action that takes a provider change back, only while its queued entry is still
 *  waiting to be sent (`taskProvider.pendingIds`), checked again when it is clicked: a change
 *  sent meanwhile is left alone. `store` is `{ mutate, snap }`. */
export function providerUndo(store, task, answer) {
  const entryId = answer?.entryId;
  const waiting = () => (store.snap()?.taskProvider?.pendingIds || []).includes(entryId);
  if (!task?.provider || !entryId || !waiting()) return null;
  return { label: 'Undo', run: () => (waiting() ? saveTask(store, task, { withdraw: entryId }) : null) };
}

/** Actions a provider task doesn't have: its owner, notes and the Archive stay with Connect's own tasks. */
const PROVIDER_FREE = new Set(['task-owner', 'task-notes', 'task-archive', 'task-unarchive']);

/** A value inside a CSS attribute selector's quotes. */
export const quoted = value => String(value).replace(/["\\]/g, '\\$&');
/** Below this gap between two neighbours a dropped card gets no order of its own (orders near
 *  1.8e9 have about 2^-21 of room), so the column is renumbered first. */
const MIN_GAP = 1e-3;

/**
 * `state.tasks` is the page's view state (`newTasksView()`); `snap()` the current snapshot;
 * `mutate(op, data)` a fenced write that re-renders; `render()` a re-render; `openModal`,
 * `confirmModal` and `toast` (`toast(message, tone, {label, run})`) the dialogs;
 * `openMeeting(id, tab, line)` and `openMessage(id)` navigation; `focus(selectors)` moves focus
 * after a render to the first of the selectors (a string or a list) that finds a control;
 * `setPref` remembers the board/list choice.
 */
export function createTasksController({
  state, snap, mutate, render, openModal = () => null, confirmModal = () => null, toast = () => {}, openMeeting = () => {}, openMessage = () => {},
  focus = () => {}, setPref = () => {}, now = () => Date.now(),
}) {
  const ui = () => state.tasks;
  /** A task by its id; a Connect task the provider has taken over is found by its record's key. */
  const find = id => {
    const list = tasksOf(snap());
    return list.find(r => r.id === id) || list.find(r => r.provider && r.data?.key === id);
  };
  const store = { mutate, snap };
  const save = (task, change) => saveTask(store, task, change);
  const me = () => meOf(snap());
  const zone = () => snap().settings.timeZone;
  const sec = () => Math.floor(now() / 1000);
  const missing = () => new Error('This task is no longer there. Refresh and try again.');
  const nameOf = key => (key ? personName(snap(), key, me()) : null);
  /** Overdue cards show first in a column whatever their order (not in Done). */
  const late = (r, status) => status !== 'done' && dueInfo(r.data.due, now(), zone())?.tone === 'overdue';
  const titleOf = id => `[data-task="${quoted(id)}"] .ws-task-title`;
  /** A task's archive times as they are now, for Undo. */
  const archiveTimes = t => ({ archivedAt: t.data.archivedAt ?? null, restoredAt: t.data.restoredAt ?? null });

  /** The Archive's rows as the page shows them (its search and person filter apply). */
  function archiveRows() {
    const s = snap();
    const filters = { ...DEFAULT_FILTERS, q: ui().archiveQ, person: ui().archivePerson };
    return filterTasks(archivedTasks(s, now()), filters, me(), now(), { zone: zone(), meetingTitle: id => meetingOf(s, id)?.title || '' });
  }

  /** Where keyboard focus goes when a card leaves its column (deleted, dismissed, archived): the
   *  next card, else the one above, else the column's Add a task, else New task. On the Archive:
   *  the next row, else the one above, else the search box. */
  function landingAfter(id) {
    if (ui().archive) {
      const rows = archiveRows();
      const i = rows.findIndex(r => r.id === id);
      const near = i < 0 ? [] : [rows[i + 1], rows[i - 1]].filter(Boolean);
      return [...near.map(r => `[data-archived="${quoted(r.id)}"] [data-action="task-open"]`), '#tasks-archive-search'];
    }
    const t = find(id);
    if (!t) return ['[data-action="task-new"]'];
    const status = taskStatus(t);
    const list = shown(status);
    const i = list.findIndex(r => r.id === id);
    const near = i < 0 ? [] : [list[i + 1], list[i - 1]].filter(Boolean);
    return [...near.map(r => titleOf(r.id)), `.ws-task-col[data-col="${status}"] .ws-task-col-add`, '[data-action="task-new"]'];
  }

  /** The cards a column shows now, in board order (the filters apply; archived ones aren't there). */
  function shown(status) {
    const s = snap();
    const list = filterTasks(tasksOf(s), ui().filters, me(), now(), { zone: zone(), meetingTitle: id => meetingOf(s, id)?.title || '' })
      .filter(r => taskStatus(r) === status)
      .sort((a, b) => sortTasks(a, b, now(), zone()));
    if (status !== 'done') return list;
    return splitDone(list, s.settings.meetings?.doneDays ?? 14, now()).shown;
  }

  /** The order that puts a card after every other task of `status`. */
  function endOf(status, except) {
    const orders = tasksOf(snap()).filter(r => r.id !== except && taskStatus(r) === status).map(taskOrder);
    return orderBetween(orders.length ? Math.max(...orders) : null, null);
  }

  const acceptance = (from, to) => (from === 'review' && to !== 'review' ? 'Accepted from review' : null);

  /** Moves a task to the end of `status` (the Move to menu, Accept, the drawer, the list). */
  /** A provider's done task is reopened in the provider, never moved out of Done here. */
  function doneInProvider(t, to) {
    if (!t.provider || taskStatus(t) !== 'done' || to === 'done') return false;
    toast(`“${short(t.data.text)}” is done in ${snap()?.taskProvider?.name || 'your task provider'}. Reopen it there to move it.`, 'info');
    return true;
  }

  async function move(id, status, { log } = {}) {
    const t = find(id);
    if (!t) throw missing();
    const from = taskStatus(t);
    if (from === status || !COLUMNS.includes(status)) return null;
    if (doneInProvider(t, status)) return null;
    if (t.provider) return providerSave(t, { status }, from);
    const data = { id, status, order: endOf(status, id) };
    const why = log || acceptance(from, status);
    if (why) data.log = why;
    return save(t, data);
  }

  /** A provider task's change; a column move or a completion can be taken back while it waits. */
  async function providerSave(t, change, from) {
    const answer = await save(t, change);
    const undo = from !== undefined && !change.remove ? providerUndo(store, t, answer) : null;
    if (undo) toast(`${change.status === 'done' ? 'Done' : 'Moved'}: “${short(t.data.text)}”`, 'info', undo);
    return answer;
  }

  /**
   * A card dropped on `column` before the card `beforeId` (null: at the end). Overdue cards show
   * first whatever their order, so the card is placed among the cards of its own kind (overdue or
   * not) as the column shows them: dropped above the overdue ones it goes to the top of the rest,
   * an overdue card dropped below them to their end. Its order goes between those neighbours; when
   * they leave no room, that run of cards is renumbered first. From To review it is an acceptance.
   * A card dropped where it already is, on To review or gone saves nothing.
   */
  async function onDrop(taskId, column, beforeId = null) {
    const t = find(taskId);
    if (!t || !COLUMNS.includes(column) || column === 'review') return null;
    const from = taskStatus(t);
    if (doneInProvider(t, column)) return null;
    if (t.provider) return from === column ? null : providerSave(t, { status: column }, from);
    const overdue = late(t, column);
    const cards = shown(column);
    const rest = cards.filter(r => r.id !== taskId);
    let at = beforeId ? rest.findIndex(r => r.id === beforeId) : rest.length;
    if (at < 0) at = rest.length;
    const kin = r => late(r, column) === overdue;
    const group = rest.filter(kin);
    const index = rest.slice(0, at).filter(kin).length;
    const prev = group[index - 1] || null;
    const next = group[index] || null;
    if (from === column) {
      const own = cards.filter(kin);
      const i = own.findIndex(r => r.id === taskId);
      if (i >= 0 && (own[i - 1]?.id ?? null) === (prev?.id ?? null) && (own[i + 1]?.id ?? null) === (next?.id ?? null)) return null;
    }
    let order = orderBetween(prev && taskOrder(prev), next && taskOrder(next));
    if (prev && next && !(taskOrder(next) - taskOrder(prev) >= MIN_GAP)) order = await renumber(group, index);
    const data = { id: taskId, order };
    if (from !== column) {
      data.status = column;
      const log = acceptance(from, column);
      if (log) data.log = log;
    }
    return save(t, data);
  }

  /** Gives `group` (one column's cards of one kind, as shown) orders one apart, leaving room at
   *  `index` for the card being dropped, and returns that card's order. Only orders change. */
  async function renumber(group, index) {
    const base = Math.floor(taskOrder(group[0]));
    const place = k => base + (k < index ? k : k + 1);
    for (const [k, r] of group.entries()) {
      if (!r.provider && taskOrder(r) !== place(k)) await save(r, { id: r.id, order: place(k) });
    }
    return base + index;
  }

  async function openDrawer(id) {
    const t = find(id);
    if (!t) throw missing();
    Object.assign(ui(), { drawer: t.id, quickAdd: null });
    await render();
    focus('.ws-task-drawer-title');
  }

  async function closeDrawer() {
    const id = ui().drawer;
    ui().drawer = null;
    await render();
    if (id) focus(`[data-action="task-open"][data-id="${quoted(id)}"]`);
  }

  /** Puts a done task in the Archive; Undo gives back the times it had. */
  async function archive(id) {
    const t = find(id);
    if (!t) throw missing();
    const was = archiveTimes(t);
    const landing = landingAfter(id);
    const saving = save(t, { id, archivedAt: sec(), log: 'Archived' });
    focus(landing);
    await saving;
    toast(`Archived “${short(t.data.text)}”`, 'info', { label: 'Undo', run: () => save(t, { id, ...was, log: 'Back from the archive' }) });
  }

  /** Every card the Done column shows (its filters apply) into the Archive, queued together. */
  async function archiveAll() {
    const list = shown('done').filter(t => !t.provider);
    if (!list.length) return;
    const was = list.map(t => ({ id: t.id, ...archiveTimes(t) }));
    const at = sec();
    const saving = Promise.all(list.map(t => save(t, { id: t.id, archivedAt: at, log: 'Archived' })));
    focus('[data-action="tasks-archive"]');
    await saving;
    toast(`Archived ${plural(list.length, 'done task')}`, 'info', { label: 'Undo', run: () => Promise.all(was.map(w => save(null, { ...w, log: 'Back from the archive' }))) });
  }

  /** Back from the Archive to Done; its days towards the Archive start again. */
  async function unarchive(id) {
    const t = find(id);
    if (!t) throw missing();
    const was = archiveTimes(t);
    const landing = landingAfter(id);
    const saving = save(t, { id, archivedAt: null, restoredAt: sec(), log: 'Back from the archive' });
    focus(landing);
    await saving;
    toast(`Back in Done: “${short(t.data.text)}”`, 'success', { label: 'Undo', run: () => save(t, { id, ...was, log: 'Archived' }) });
  }

  /** Deletes every task in the Archive (whatever its search shows), once the person says so. */
  function emptyArchive() {
    const list = archivedTasks(snap(), now()).filter(t => !t.provider);
    if (!list.length) return null;
    const n = list.length;
    return confirmModal({
      title: `Delete ${plural(n, 'archived task')}?`,
      text: 'They’re deleted for good and can’t be restored. Tasks on the board aren’t touched.',
      confirm: `Delete ${plural(n, 'task')}`,
      variant: 'danger',
      onConfirm: async () => {
        await Promise.all(list.map(t => save(t, { remove: true })));
        toast(`Deleted ${plural(n, 'archived task')}.`, 'info');
        focus('#tasks-archive-search');
      },
    });
  }

  /** Every card of To review to To do: queued together, each shown at once at the end of To do. */
  async function acceptAll() {
    const list = shown('review');
    await Promise.all(list.map(t => move(t.id, 'todo', { log: 'Accepted from review' })));
    if (list.length) toast(`${plural(list.length, 'task')} accepted. They’re on your board.`, 'success');
  }

  /** The quick check on a card (with Undo) or the list's checkbox. */
  async function done(id, el) {
    const t = find(id);
    if (!t) throw missing();
    const from = taskStatus(t);
    if (el.type === 'checkbox') return move(id, el.checked ? 'done' : from === 'done' ? 'todo' : from);
    if (t.provider) return providerSave(t, { status: 'done' }, from);
    await move(id, 'done');
    toast(`Done: “${short(t.data.text)}”`, 'success', { label: 'Undo', run: () => move(id, from) });
    return undefined;
  }

  /** Delete, and Dismiss of a suggestion (a deleted meeting task's line is remembered natively, so
   *  notes made again don't suggest it again) or of a provider task (`change`: completed there). */
  async function remove(id, done = 'Deleted', change = { remove: true }) {
    const t = find(id);
    if (!t) throw missing();
    const landing = landingAfter(id);
    if (ui().drawer === id) ui().drawer = null;
    const deleting = save(t, change);
    focus(landing);
    // Undo needs the body native kept, so this toast waits for its answer.
    const result = await deleting;
    const undo = t.provider ? providerUndo(store, t, result) : result?.body ? { label: 'Undo', run: () => save(null, { ...result.body, id }) } : null;
    toast(`${done} “${short(t.data.text)}”`, 'info', undo);
  }

  async function rename(id, value) {
    const t = find(id);
    if (!t) throw missing();
    const text = String(value ?? '').trim();
    // A blank title is not saved: the next render shows the old one again.
    if (!text) return render();
    if (text === t.data.text) return null;
    return save(t, { id, text });
  }

  async function notes(id, value) {
    const t = find(id);
    if (!t) throw missing();
    if (String(value ?? '') === String(t.data.notes ?? '')) return null;
    return save(t, { id, notes: value });
  }

  /** Quick add at the foot of a column: stays open for the next task. */
  async function quickAdd(col, { text, owner, due } = {}) {
    // With the provider's list in use too: saved as Connect's task, then created there.
    const value = String(text ?? '').trim();
    if (!value || !COLUMNS.includes(col) || col === 'review') return null;
    const key = String(owner ?? '').trim();
    const result = await save(null, { text: value, owner: key || null, ownerName: nameOf(key), due: due || null, status: col });
    focus('[data-form="task-quick"] textarea');
    return result;
  }

  function newTask() {
    const s = snap();
    const m = me();
    const mine = m.address || 'You';
    const others = peopleFor(s, null, m).others.filter(p => !p.me);
    const events = new Map(s.records.filter(r => r.kind === 'event').map(r => [r.id, r]));
    const meetings = s.records.filter(r => r.kind === 'meeting' && (!events.has(r.id) || isListed(events.get(r.id).data, r))).sort((a, b) => String(b.data.start).localeCompare(String(a.data.start))).slice(0, 30);
    const body = `<div class="ws-task-form">
      ${field('Task', textArea('', { name: 'text', rows: 2, required: true, maxlength: 2000, placeholder: 'What needs doing?' }))}
      <div class="ws-form-row">
        ${field('Owner', select([[mine, 'Me'], ...others.map(p => [p.key, p.name]), ['', 'Nobody yet']], mine, { name: 'owner' }))}
        ${field('Due date', textInput({ name: 'due', type: 'date' }), 'Optional')}
      </div>
      <div class="ws-form-row">
        ${field('Column', select(['todo', 'doing', 'waiting'].map(c => [c, columnName(c, s.settings)]), 'todo', { name: 'status' }))}
        ${meetings.length ? field('From a meeting', select([['', 'None'], ...meetings.map(r => [r.id, `${r.data.title} · ${formatDate(r.data.start, s.settings.timeZone)}`])], '', { name: 'meetingId' }), 'Optional') : ''}
      </div>
    </div>`;
    return openModal({
      title: 'New task', size: 'md', submit: 'Add task', body,
      onSubmit: async f => {
        const text = String(f.get('text') || '').trim();
        if (!text) throw new Error('Write what needs doing.');
        const owner = String(f.get('owner') || '').trim();
        const result = await save(null, {
          text, owner: owner || null, ownerName: nameOf(owner), due: f.get('due') || null, status: f.get('status') || 'todo', meetingId: f.get('meetingId') || null,
        });
        toast('Task added.', 'success', result?.id ? { label: 'Open', run: () => openDrawer(result.id) } : null);
      },
    });
  }

  /** The `task-*` and `tasks-*` actions; `el` is the control (its dataset, value, checked). */
  async function handle(action, el) {
    const id = el.dataset?.id;
    el.closest?.('details')?.removeAttribute('open');
    const v = ui();
    // A provider task has no owner, notes or archive here.
    if (PROVIDER_FREE.has(action) && find(id)?.provider) return undefined;
    switch (action) {
      case 'tasks-view':
        v.view = el.dataset.view === 'list' ? 'list' : 'board';
        setPref('codemie.tasks.view', v.view);
        return render();
      case 'tasks-who': v.filters.who = el.dataset.who || 'all'; return render();
      case 'tasks-filter': v.filters[el.dataset.filter] = el.value; return render();
      case 'tasks-clear': v.filters = { ...DEFAULT_FILTERS }; return render();
      case 'tasks-archive':
        Object.assign(v, { archive: true, archiveQ: '', archivePerson: '', drawer: null, quickAdd: null });
        await render();
        focus('[data-action="tasks-archive-close"]');
        return undefined;
      case 'tasks-archive-close':
        v.archive = false;
        await render();
        focus('[data-action="tasks-archive"]');
        return undefined;
      case 'tasks-archive-person': v.archivePerson = el.value || ''; return render();
      case 'tasks-archive-empty': return emptyArchive();
      case 'task-archive': return archive(id);
      case 'task-archive-all': return archiveAll();
      case 'task-unarchive': return unarchive(id);
      case 'task-new': return newTask();
      // The card's title, or Edit… in its menu.
      case 'task-open': case 'task-edit': return openDrawer(id);
      case 'task-close': return closeDrawer();
      case 'task-accept': {
        const saving = move(id, 'todo', { log: 'Accepted from review' });
        // Unless it was accepted in the drawer, focus goes to the card in its new column.
        if (!el.closest?.('.ws-task-drawer')) focus([titleOf(id)]);
        await saving;
        return undefined;
      }
      case 'task-accept-all': return acceptAll();
      // A provider task's Dismiss completes it at the provider (spec B10), never removes it.
      case 'task-dismiss': return remove(id, 'Dismissed', find(id)?.provider ? { status: 'dismissed' } : { remove: true });
      case 'task-move': {
        const saving = move(id, el.dataset.col);
        // From a card's menu, focus follows the card to its new column (the drawer keeps its own).
        if (!el.closest?.('.ws-task-drawer')) focus([`[data-menu-trigger="${quoted(id)}"]`, titleOf(id)]);
        await saving;
        return undefined;
      }
      case 'task-status': return move(id, el.value);
      case 'task-done': return done(id, el);
      case 'task-owner': return save(find(id), { id, owner: el.value || null, ownerName: nameOf(el.value) });
      case 'task-due-pick': return save(find(id), { id, due: el.dataset.value || null });
      case 'task-due': {
        // A typed date is saved when it is left (blur or Enter), once, and only when it changed.
        const t = find(id);
        if (!t) throw missing();
        // A date typed only in part reads "" (`validity.badInput`): the due date stays.
        if (el.validity?.badInput) return null;
        if ((el.value || null) === (t.data.due || null)) return null;
        return save(t, { id, due: el.value || null });
      }
      case 'task-title': return rename(id, el.value);
      case 'task-notes': return notes(id, el.value);
      case 'task-delete': return remove(id);
      case 'task-quote': {
        const t = find(id);
        if (!t) throw missing();
        // The line is in the transcript the task was found in.
        const src = { recording: 'recording', combined: 'best' }[t.data.source] || 'teams';
        return openMeeting(t.data.meetingId, 'transcript', t.data.line ?? null, src);
      }
      case 'task-open-meeting': return openMeeting(id, 'notes', null);
      case 'task-open-message': return openMessage(id);
      case 'task-quick':
        v.quickAdd = el.dataset.col;
        await render();
        focus('[data-form="task-quick"] textarea');
        return undefined;
      case 'task-quick-cancel': v.quickAdd = null; return render();
      default: return undefined;
    }
  }

  /** Keys on the Tasks page: Escape closes quick add, then the drawer; Enter adds a quick task
   *  and leaves the drawer's title (Shift+Enter is a new line). True when it took the key. */
  async function key(ev) {
    const target = ev.target;
    // Enter or Escape that an input method (Chinese, Japanese, …) is still composing is its own.
    if (ev.isComposing || ev.keyCode === 229) return false;
    if (ev.key === 'Enter' && !ev.shiftKey && target?.matches?.('[data-form="task-quick"] textarea, .ws-task-drawer-title')) {
      ev.preventDefault();
      if (target.form) target.form.requestSubmit();
      else target.blur();
      return true;
    }
    if (ev.key !== 'Escape') return false;
    if (ui().quickAdd) {
      ev.preventDefault();
      ui().quickAdd = null;
      await render();
      return true;
    }
    if (ui().drawer) {
      ev.preventDefault();
      await closeDrawer();
      return true;
    }
    return false;
  }

  return { handle, onDrop, quickAdd, key, move, openDrawer, closeDrawer, newTask };
}

/**
 * Drag and drop on the board, over pointer events on `doc` (`trackPress`): the column a card is
 * over lights up and a line shows where it would land; a release saves through `ctl.onDrop`.
 * Not HTML5 drag events: on macOS the window's file-drop handler takes every drag before the
 * page sees it, so a dragged card never got its drop. `dragging(on)` says when a drag starts and
 * ends (app.js holds re-renders meanwhile); `fail` shows a failed save.
 */
export function attachBoardDrag(doc, ctl, { dragging = () => {}, fail = () => {} } = {}) {
  let dragId = null;
  let dragged = null;
  let marker = null;
  const zoneOf = target => target?.closest?.('.ws-task-board [data-drop]') || null;
  const zoneAt = (x, y) => zoneOf(doc.elementFromPoint?.(x, y));
  const before = (zone, y) => [...zone.querySelectorAll('[data-task]:not(.ws-dragging)')]
    .find(card => { const r = card.getBoundingClientRect(); return y < r.top + r.height / 2; }) || null;
  const clear = () => {
    doc.querySelectorAll('.ws-task-col.ws-drop-on').forEach(col => col.classList.remove('ws-drop-on'));
    marker?.remove();
  };
  const end = () => {
    dragged?.classList.remove('ws-dragging');
    dragged = null;
    clear();
    if (dragId) {
      dragId = null;
      dragging(false);
    }
  };
  const over = (x, y) => {
    const zone = zoneAt(x, y);
    if (!zone) return clear();
    const col = zone.closest('.ws-task-col');
    doc.querySelectorAll('.ws-task-col.ws-drop-on').forEach(c => { if (c !== col) c.classList.remove('ws-drop-on'); });
    col?.classList.add('ws-drop-on');
    // A provider's card changes column only: no line where it would land.
    if (dragged?.hasAttribute?.('data-provider')) return marker?.remove();
    if (!marker) {
      marker = doc.createElement('div');
      marker.className = 'ws-task-insert';
      marker.setAttribute('aria-hidden', 'true');
    }
    const anchor = before(zone, y) || zone.querySelector(':scope > .ws-task-col-empty, :scope > .ws-task-quick');
    if (marker.parentNode !== zone || marker.nextSibling !== anchor) zone.insertBefore(marker, anchor);
  };
  doc.addEventListener('pointerdown', ev => {
    const card = ev.target?.closest?.('.ws-task-board [data-task]');
    // The card's own controls (its menu, the tick, the quick buttons) keep their clicks.
    if (!card || ev.target.closest('.ws-task-tools, .ws-task-actions, input, textarea, select, details')) return;
    trackPress(ev, {
      cursor: 'move',
      onStart: () => {
        if (!card.isConnected) return false;
        dragId = card.dataset.task;
        dragged = card;
        dragging(true);
        card.classList.add('ws-dragging');
        return true;
      },
      onMove: at => over(at.clientX, at.clientY),
      onEnd: at => {
        const id = dragId;
        const zone = zoneAt(at.clientX, at.clientY);
        const target = zone && before(zone, at.clientY);
        end();
        if (id && zone) ctl.onDrop(id, zone.dataset.drop, target?.dataset.task || null).catch(fail);
      },
      onCancel: end,
    });
  });
}
