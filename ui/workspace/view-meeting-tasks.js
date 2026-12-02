// The Tasks section of a meeting in Default: the meeting's tasks in the original rows, over
// Connect's own board or a task provider. Pure, like the parts in view-meeting-tabs.js that it
// shares its quote, owner options and add form with.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { avatar, button, emptyState } from './ui.js';
import { activeProvider, columnName, dueInfo, meOf, ownerOf, quickDates, taskStatus } from './tasks-model.js';
import { addTaskForm, itemQuote, option, ownerOptions, plural } from './view-meeting-tabs.js';

/** A quiet chip that is a native select underneath: the select covers the chip, transparent, so
 *  a click opens the system list and the keyboard works as on any select. */
const selectChip = ({ cls, title }, inner, attrs, options) => `<span class="ws-mtg-chip ${cls}" title="${e(title)}">${inner}${icon('chevron-down', 'ws-mtg-chip-caret')}<select class="ws-select" ${attrs}>${options}</select></span>`;

/** The owner chip: the face and name, or "Check owner" in amber while Connect isn't sure of a task
 *  to review (its face still shows whom it guessed). */
function ownerChip(p, t) {
  const owner = ownerOf(t, meOf(p.s));
  const unsure = taskStatus(t) === 'review' && t.data.confidence === 'low';
  const face = owner.key ? avatar({ name: owner.name, size: 18, seed: owner.seed }) : `<span class="ws-task-nobody" style="--size:18px" aria-hidden="true">${icon('user')}</span>`;
  const text = unsure ? `${icon('alert')}<span>Check owner</span>` : `<span>${e(owner.name)}</span>`;
  const title = unsure ? `Connect isn’t sure ${owner.name} takes this: check the owner` : `Owner: ${owner.name}`;
  return selectChip({ cls: `ws-mtg-chip-owner${unsure ? ' ws-mtg-chip-warn' : ''}`, title }, `${face}${text}`, `data-action="task-owner" data-id="${e(t.id)}" aria-label="Owner of ${e(t.data.text)}"`, ownerOptions(p, t));
}

/** The due date chip ("Add date", or the board's due text and tone) and its menu: the quick picks,
 *  a date field, and No date when there is one. The row shows no date field of its own: WebKit
 *  fills an empty one with today's date. */
function dueMenu(p, t) {
  const due = t.data.due || '';
  const done = taskStatus(t) === 'done';
  const info = dueInfo(due, p.now, p.zone);
  const tone = info && !done ? ` ws-due-${info.tone}` : '';
  const picks = [...quickDates(p.now, p.zone), ...(due ? [['No date', '']] : [])]
    .map(([label, day]) => `<button type="button" class="ws-menu-item" data-action="task-due-pick" data-id="${e(t.id)}" data-value="${day}">${icon(day ? 'calendar' : 'close')}<span>${label}</span></button>`).join('');
  return `<details class="ws-menu ws-mtg-due" data-menu="due-${e(t.id)}">
    <summary class="ws-mtg-chip ws-mtg-chip-due${tone}${info ? '' : ' ws-mtg-chip-empty'}" title="${e(info ? info.title : 'Add a due date')}" aria-label="Due date of ${e(t.data.text)}: ${e(info ? info.text : 'none')}">${icon('calendar')}<span>${e(info ? info.text : 'Add date')}</span></summary>
    <div class="ws-menu-panel"><div class="ws-menu-label">Due</div>${picks}<hr>
      <label class="ws-mtg-due-field"><span>Pick a date</span><input type="date" class="ws-input" value="${e(due)}" data-commit="task-due" data-id="${e(t.id)}" aria-label="Due date of ${e(t.data.text)}"></label>
    </div></details>`;
}

/** The status choice among Local's columns. */
function statusChip(p, t) {
  const status = taskStatus(t);
  return selectChip({ cls: 'ws-mtg-chip-status', title: 'Status' }, `<span>${e(columnName(status, p.s.settings))}</span>`, `data-action="task-status" data-id="${e(t.id)}" aria-label="Status of ${e(t.data.text)}"`, ['todo', 'doing', 'waiting', 'done'].map(c => option(c, columnName(c, p.s.settings), status === c)).join(''));
}

/** A task in two lines: the check, the title and what to do; then owner, due date and where it
 *  was said. A provider (`local` false) has no columns to choose from, so the check is an accepted
 *  task's done box; a task to review isn't in the provider yet and has none (each part has its
 *  own grid area, so the rest stays in line). */
function taskRow(p, mc, t, local) {
  const status = taskStatus(t);
  const isReview = status === 'review';
  const done = status === 'done';
  const id = { 'data-id': t.id };
  const act = isReview
    ? `${button('', { action: 'task-dismiss', iconName: 'close', variant: 'ghost', size: 'sm', title: 'Dismiss — not a task', attrs: id })}${button('Accept', { action: 'task-accept', variant: 'primary', size: 'sm', iconName: 'check', attrs: id })}`
    : local ? statusChip(p, t) : '';
  const box = isReview && !local ? '' : `<label class="ws-check" title="${done ? 'Mark as not done' : 'Mark as done'}"><input type="checkbox" data-action="task-done" data-id="${e(t.id)}"${done ? ' checked' : ''} aria-label="${done ? 'Reopen' : 'Mark as done'}: ${e(t.data.text)}"><span class="ws-check-box" aria-hidden="true">${icon('check')}</span></label>`;
  return `<div class="ws-mtg-trow${isReview ? ' ws-mtg-trow-review' : ''}${done ? ' ws-mtg-trow-done' : ''}">
      ${box}
      <button type="button" class="ws-mtg-trow-title" data-action="task-open-today" data-id="${e(t.id)}">${e(t.data.text)}</button>
      <span class="ws-mtg-trow-act">${act}</span>
      <div class="ws-mtg-trow-meta">${ownerChip(p, t)}${dueMenu(p, t)}${itemQuote(p, mc, t)}</div>
    </div>`;
}

/** The Tasks section; `alone` under the explainer of a meeting without a transcript: its tasks and
 *  Add a task, with the task typed in it (`defaultAdd`) or one refused while away (`defaultSent`),
 *  no empty state. With a provider, accepting all reads "Add N to <`p.taskLabel`>". */
export function sectionTasks(p, mc, { alone = false } = {}) {
  const { m } = mc;
  const local = activeProvider(p.s) === 'local';
  const order = t => (taskStatus(t) === 'review' ? 0 : taskStatus(t) === 'done' ? 2 : 1);
  const tasks = [...mc.tasks].sort((a, b) => order(a) - order(b) || (Number(a.data.line) || 0) - (Number(b.data.line) || 0));
  const review = mc.review.length;
  const board = mc.tasks.length - review;
  const empty = alone ? '' : m.state === 'ready'
    ? emptyState({ iconName: 'tasks', title: 'No tasks in this meeting', text: 'The notes didn’t name any concrete next steps. Add one yourself if something was agreed.' })
    : emptyState({ iconName: 'tasks', title: 'Tasks come from the notes', text: 'Make notes first: Connect finds the tasks and matches each owner to someone in the meeting.', actions: ['available', 'downloaded', 'failed'].includes(m.state) ? button('Make notes', { action: 'meeting-make-notes', variant: 'primary', iconName: 'sparkles', attrs: { 'data-id': m.id } }) : '' });
  const heading = review ? `<h3>${review} to review</h3>${board ? `<small>· ${board} on the board</small>` : ''}` : `<h3>${mc.tasks.length ? plural(mc.tasks.length, 'task') : 'Tasks'}</h3>`;
  const acceptAll = review > 1 ? button(local ? `Accept all ${review}` : `Add ${review} to ${p.taskLabel}`, { action: 'meeting-tasks-accept', iconName: 'check', size: 'sm', attrs: { 'data-id': m.id } }) : '';
  return `<section class="ws-mtg-tasks${alone ? ' ws-mtg-tasks-alone' : ''}">
    <header class="ws-mtg-tasks-head">${heading}<span class="ws-spacer"></span>${acceptAll}${button('Open board', { action: 'meeting-board', variant: 'ghost', size: 'sm', iconRight: 'arrow', attrs: { 'data-id': m.id } })}</header>
    ${review ? '<p class="ws-mtg-tasks-hint">Found in the notes. Check the owner and the date, then accept.</p>' : ''}
    <div class="ws-mtg-tasks-body">${tasks.length ? `<div class="ws-mtg-trows">${tasks.map(t => taskRow(p, mc, t, local)).join('')}</div>` : empty}
      ${addTaskForm(p, mc, p.v.defaultAdd?.id === m.id ? p.v.defaultAdd : p.v.defaultSent?.[m.id] ?? null)}
    </div>
  </section>`;
}
