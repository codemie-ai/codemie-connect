// The parts of a conversation's reader that Default (view-reply-default.js) and Compact
// (view-inbox.js) share: what a reply form shows, Claude's draft states and options, and the
// summary offer.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { avatar, button, checkbox, textArea } from './ui.js';
import { draftKeyOf, draftJob, latestDraft, savedReply, summaryKeyOf, summaryFor, summaryJob } from './selectors.js';
import { formatDateTime } from './format.js';
import {
  INTENTS, TONES, LENGTHS, MAX_INSTRUCTIONS, replyBox, runningLabel, provenanceLabel, voiceContextLines, draftError, draftChoices, draftGaps, claudeAvailable, providerLabel, draftPurpose,
} from './draft-state.js';
import { runWithField } from './run-with.js';
import { summaryOffered } from './summary-state.js';

export const SNOOZE = [['3h', 'Later today'], ['tomorrow', 'Tomorrow, 09:00'], ['monday', 'Next Monday, 09:00'], ['week', 'In a week']];

/** Whether the message can be answered: native always refuses a reply to your own Outlook message. */
export const canAnswer = m => m.data.channel === 'chat' || !m.data.isMine;

/** What the reply form of `m` shows: its text, Claude's draft and the draft job's state. */
export function replyParts(s, m, state) {
  const unavailable = m.data.unavailable || m.data.deleted;
  const key = draftKeyOf(m);
  const ui = state.drafts?.[key] || {};
  const ai = latestDraft(s, key);
  const job = draftJob(s, key);
  const box = replyBox({ manual: savedReply(s, m), ai, ui });
  const running = !!job && ['queued', 'running'].includes(job.state);
  // A failure older than the draft that followed it is history; a dismissed one stays dismissed.
  const failure = !running && job && !(state.draftDismissed || []).includes(job.id) && !(ai && (ai.updatedAt || 0) > (job.dueAt || 0)) ? draftError(job, state.ai) : null;
  const showAi = !!ai && !box.confirm && (box.fromAi || ui.seen === ai.revision);
  return { unavailable, key, ui, ai, job, box, running, failure, showAi };
}

// ---------------------------------------------------------------- thread summary (DESIGN 6.5)

/** What the summary area of a conversation shows: its record, running job and failure. */
export function summaryParts(s, m, state) {
  const key = summaryKeyOf(m);
  const summary = summaryFor(s, m);
  const job = summaryJob(s, key);
  const running = !!job && ['queued', 'running'].includes(job.state);
  // A failure older than the summary that followed it is history; a dismissed one stays dismissed.
  const failure = !running && job && !(state.draftDismissed || []).includes(job.id) && !(summary && (summary.updatedAt || 0) > (job.dueAt || 0))
    ? draftError(job, { ...(state.ai || {}), kind: 'summary' }) : null;
  return { key, summary, job, running, failure };
}

/** Summarize: only on a long conversation with no summary yet (a summary shows its card instead). */
export function summaryOffer(s, m, state, { thread, unavailable }) {
  if (unavailable || !claudeAvailable(state.ai) || !summaryOffered(thread)) return false;
  const { summary, running, failure } = summaryParts(s, m, state);
  return !(summary || running || failure);
}

// ---------------------------------------------------------------- drafts (DESIGN 6.4)

const chips = (field, choices, current) => `<div class="ws-draft-chips" role="group" aria-labelledby="draft-${field}-label">${choices.map(([value, label]) => `<button type="button" class="ws-draft-chip" data-action="ai-draft-pick" data-draft-${field}="${value}" aria-pressed="${value === current}">${e(label)}</button>`).join('')}</div>`;

/** The options popover, anchored to Draft with AI or Compact's ⋯ (placed by the controller).
 *  Its "Run with" control is drawn from the pick `state.draftPopover.runWith`. */
export function draftPopover(m, state) {
  const pop = state.draftPopover;
  const o = pop.options;
  const count = (pop.instructions || '').length;
  return `<div class="ws-draft-pop" id="draft-options" role="dialog" aria-labelledby="draft-options-title" data-id="${e(m.id)}">
    <div class="ws-draft-pop-head"><strong id="draft-options-title">${icon('spark')}Draft with AI</strong><span>${m.data.channel === 'chat' ? 'Teams reply' : 'Outlook reply'}</span></div>
    <div class="ws-draft-grid">
      <span class="ws-field-label" id="draft-intent-label">Intent</span>${chips('intent', INTENTS, o.intent)}
      <span class="ws-field-label" id="draft-tone-label">Tone</span>${chips('tone', TONES, o.tone)}
      <span class="ws-field-label" id="draft-length-label">Length</span>${chips('length', LENGTHS, o.length)}
    </div>
    ${checkbox({ name: 'includeFreeTimes', label: 'Suggest times from my calendar', hint: 'Free slots of 30 min or more in your next 3 working days, 09:00–18:00.', action: 'ai-draft-free-times', checked: o.includeFreeTimes, attrs: { id: 'draft-free-times' } })}
    <div class="ws-draft-field">
      <span class="ws-draft-label-row"><label class="ws-field-label" for="draft-instructions">Instructions</label><span class="ws-draft-count" data-draft-count>${count ? `${count.toLocaleString('en-US')} / 1,000` : 'Optional'}</span></span>
      ${textArea(pop.instructions || '', { id: 'draft-instructions', maxlength: MAX_INSTRUCTIONS, rows: 2, placeholder: 'e.g. Say I can join on Thursday', 'aria-describedby': 'draft-privacy' })}
    </div>
    ${runWithField(state.ai, draftPurpose(m), pop.runWith, 'draft-run')}
    <div class="ws-draft-pop-foot">
      <span class="ws-draft-privacy" id="draft-privacy">${draftPrivacy(m, state)}</span>
      <span class="ws-actions">${button('Cancel', { action: 'ai-draft-cancel', variant: 'ghost' })}${button('Draft', { action: 'ai-draft', variant: 'magic', iconName: 'spark', title: 'Draft (⌘↵ or Ctrl+Enter)' })}</span>
    </div>
  </div>`;
}

/** Who the popover's draft goes to: the "Run with" pick's profile, else the route's. */
export function draftPrivacy(m, state) {
  const profile = state.draftPopover?.runWith?.profile || state.ai?.settings?.routes?.[draftPurpose(m)]?.profile || state.ai?.settings?.defaultProfile;
  return `${icon('lock')}Sent only to ${e(providerLabel(profile, state.ai?.profiles))} to write this draft.`;
}

export function runningRow(job, { verb = 'Drafting', hint = 'You can keep writing.' } = {}) {
  const p = job.payload || {};
  const { label, seconds } = runningLabel(job, { verb });
  return `<div class="ws-draft-running" data-verb="${e(verb)}" data-started="${e(p.startedAt || '')}" data-profile="${e(p.profile || '')}" data-model="${e(p.runModel || p.model || '')}"${p.run ? ' data-chosen' : ''} data-state="${e(job.state)}">
      <span class="ws-draft-pulse" aria-hidden="true">${icon('spark')}</span>
      <span class="ws-draft-running-label" role="status"><span data-draft-label>${e(label)}</span> <span class="ws-draft-seconds" data-draft-seconds aria-hidden="true">${seconds ? `${seconds} s` : ''}</span></span>
      ${hint ? `<span class="ws-draft-running-hint">${e(hint)}</span>` : ''}
      ${button('Stop', { action: 'ai-draft-stop', variant: 'ghost', size: 'sm', iconName: 'stop', attrs: { 'data-id': job.id } })}
    </div>`;
}

// Rows that re-render while the user types are polite status messages, not alerts.
export function errorRow(job, failure) {
  const { tone, sentence, action } = failure;
  return `<div class="ws-draft-error ws-draft-tone-${tone}" role="status">
      ${icon(tone === 'error' ? 'alert' : tone === 'info' ? 'spark' : 'info')}
      <p><strong>${e(sentence)}</strong></p>
      <div class="ws-draft-error-actions">${action ? button(action.label, { action: action.action, iconName: action.iconName, size: 'sm', attrs: action.attrs }) : ''}${button('', { action: 'ai-draft-dismiss', iconName: 'close', variant: 'ghost', size: 'sm', title: 'Dismiss', attrs: { 'data-id': job.id } })}</div>
    </div>`;
}

export function confirmRow(m, draft) {
  const preview = draft.length > 180 ? `${draft.slice(0, 180).trimEnd()}…` : draft;
  return `<div class="ws-draft-confirm" role="status">
      <span class="ws-draft-pulse" aria-hidden="true">${icon('spark')}</span>
      <div class="ws-draft-confirm-copy"><strong>Replace your text with the draft?</strong><p>${e(preview)}</p></div>
      <div class="ws-draft-confirm-actions">${button('Keep mine', { action: 'ai-draft-keep', size: 'sm', attrs: { 'data-id': m.id } })}${button('Replace', { action: 'ai-draft-replace', variant: 'primary', size: 'sm', attrs: { 'data-id': m.id } })}</div>
    </div>`;
}

/** The automation that prepared a draft, by name; one deleted since is "an automation". */
function automationName(s, p) {
  if (!p.automationId) return '';
  const name = s.records.find(r => r.kind === 'automation' && r.id === p.automationId)?.data.name;
  return name ? `“${name}”` : 'an automation';
}

export function provenanceRow(s, m, ai, ui, zone, running) {
  const p = ai.data.provenance || {};
  const voiceItems = voiceContextLines(p.voice, zone).map(line => `<li class="ws-draft-voice">${e(line)}</li>`).join('');
  const used = (p.messageIds || []).map(id => s.records.find(r => r.kind === 'message' && r.id === id));
  const items = used.map(r => (r
    ? `<li>${avatar({ name: r.data.isMine ? (s.connection?.displayName || 'You') : r.data.from || '?', size: 20, seed: r.data.fromAddress || r.data.fromId || r.data.from })}<strong>${e(r.data.isMine ? 'You' : r.data.from || 'Unknown sender')}</strong><time>${e(formatDateTime(r.data.at, zone))}</time></li>`
    : `<li class="ws-muted">${icon('info')}A message no longer in Connect</li>`)).join('');
  const open = !!ui.contextOpen;
  return `<div class="ws-draft-provenance">
      <div class="ws-draft-provenance-row">
        <span class="ws-draft-source">${icon('spark')}<span>${e(provenanceLabel(p, 'Drafted', automationName(s, p)))}</span>
          <button type="button" class="ws-draft-context-toggle" data-action="ai-draft-context" data-key="${e(draftKeyOf(m))}" aria-expanded="${open}" aria-controls="draft-context">Context${icon('chevron-down')}</button></span>
        ${p.partialText ? `<span class="ws-draft-partial" title="Connect could read only the preview of some Outlook messages, so the draft may miss details.">${icon('info')}Preview text only</span>` : ''}
        <span class="ws-draft-provenance-actions">
          ${ui.restore ? `<span class="ws-draft-restore">${button('Restore my text', { action: 'ai-draft-restore', variant: 'ghost', size: 'sm', iconName: 'reply', title: 'Put back the text you had before the draft. Changes you made to the draft are discarded.', attrs: { 'data-id': m.id } })}${button('', { action: 'ai-draft-forget', variant: 'ghost', size: 'sm', iconName: 'close', title: 'Keep the draft and stop offering to restore your text', attrs: { 'data-id': m.id } })}</span>` : ''}
          ${button('Regenerate', { action: 'ai-draft-regenerate', variant: 'ghost', size: 'sm', iconName: 'refresh', title: 'Draft again with the same options', disabled: running, attrs: { 'data-id': m.id } })}
        </span>
      </div>
      <ul id="draft-context" class="ws-draft-context" aria-label="Messages the draft was written from"${open ? '' : ' hidden'}>${voiceItems}${items}</ul>
    </div>`;
}

/**
 * The choices and gaps Claude left (`aiText` is its draft) that are still in the reply; the
 * controller refreshes this part as the user types. The user's own brackets never show here.
 */
export function draftChecks(text, aiText) {
  const choices = draftChoices(text, aiText);
  const gaps = draftGaps(text, aiText);
  if (!choices.length && !gaps.length) return '';
  return `${choices.length ? `<p class="ws-draft-todo-title">${icon('alert')}Choose an option in brackets before sending.</p>
    ${choices.map((c, i) => `<div class="ws-draft-choice" role="group" aria-label="Choice ${i + 1}">${c.options.map(option => button(option, { action: 'ai-draft-choice', size: 'sm', attrs: { 'data-index': i, 'data-option': option } })).join('<span class="ws-draft-or">or</span>')}</div>`).join('')}` : ''}
    ${gaps.length ? `<p class="ws-draft-gaps">${icon('edit')}<span>Fill in</span>${gaps.map((g, i) => `<button type="button" class="ws-draft-gap" data-action="ai-draft-gap" data-index="${i}" title="Select it in your reply">${e(g.raw)}</button>`).join('')}</p>` : ''}`;
}

export function todoPanel(text, aiText, questions = []) {
  const checks = draftChecks(text, aiText);
  const asks = (questions || []).filter(Boolean);
  return `<section class="ws-draft-todo" aria-label="Before you send"${checks || asks.length ? '' : ' hidden'}>
      <div data-draft-checks>${checks}</div>
      ${asks.length ? `<div class="ws-draft-questions"><span class="ws-field-label">Claude needs from you</span><ul>${asks.map(q => `<li>${e(q)}</li>`).join('')}</ul></div>` : ''}
    </section>`;
}
