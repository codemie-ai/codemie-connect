// Default's reader actions and reply form, as the original app draws them (default view parity
// design § 7). Compact's composer is in view-inbox.js; what both show is in view-reply-parts.js.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { button, select } from './ui.js';
import { LANES, can, conversation } from './selectors.js';
import { claudeAvailable } from './draft-state.js';
import { SNOOZE, canAnswer, confirmRow, draftPopover, errorRow, provenanceRow, replyParts, runningRow, summaryOffer, todoPanel } from './view-reply-parts.js';

/** The action row under the reader's header. */
export function defaultReadActions(s, m, state) {
  const d = m.data;
  const isChat = d.channel === 'chat';
  const summarize = summaryOffer(s, m, state, { thread: conversation(s, m), unavailable: d.unavailable || d.deleted });
  return `<div class="ws-read-actions">
        ${d.url ? button(isChat ? 'Open in Teams' : 'Open in Outlook', { action: 'source', iconName: 'external', variant: 'primary', attrs: { 'data-kind': 'message', 'data-id': m.id } }) : ''}
        ${button(d.lifecycle === 'archived' ? 'Restore' : 'Done', { action: 'message-archive', iconName: d.lifecycle === 'archived' ? 'inbox' : 'check', attrs: { 'data-id': m.id }, title: d.lifecycle === 'archived' ? 'Move back to the Inbox' : 'Archive in Connect' })}
        <details class="ws-menu"><summary class="ws-btn ws-btn-secondary">${icon('snooze')}<span>Snooze</span></summary><div class="ws-menu-panel">${SNOOZE.map(([value, label]) => `<button type="button" class="ws-menu-item" data-action="message-snooze" data-id="${e(m.id)}" data-preset="${value}">${e(label)}</button>`).join('')}</div></details>
        ${summarize ? button('Summarize', { action: 'ai-summarize', variant: 'magic', iconName: 'spark', title: 'Summarize this conversation with Claude', attrs: { 'data-id': m.id } }) : ''}
        <span class="ws-read-lane">${select(LANES.filter(([k]) => k !== 'decisions'), d.lane, { 'data-action': 'message-lane', 'data-id': m.id, 'aria-label': 'Move to lane' })}${button('', { action: 'commitment', iconName: 'check-circle', variant: 'ghost', title: 'Add a task from this message', attrs: { 'data-id': m.id } })}</span>
        ${d.lane === 'critical' && !d.acknowledgedAt ? button('Acknowledge', { action: 'message-ack', variant: 'danger', iconName: 'bell', attrs: { 'data-id': m.id } }) : ''}
      </div>`;
}

/**
 * The reply form: its Review & send submits it (app.js), and nothing saves but Save draft, Review
 * & send and the answers about Claude's draft. `data-review` marks it as Default's own, so every
 * send from it goes through Review & send whatever the view is by then. `data-review-send` names
 * that button, so a redraw keeps keyboard focus on it (render's refocus). Your own Outlook message
 * cannot be answered: no form, as in Compact.
 */
export function defaultReplyForm(s, m, zone, state) {
  if (!canAnswer(m)) return '';
  const d = m.data;
  const isChat = d.channel === 'chat';
  const canSend = can(s, isChat ? 'chat_send' : 'mail_send');
  const { unavailable, key, ui, ai, job, box, running, failure, showAi } = replyParts(s, m, state);
  const popover = state.draftPopover?.key === key ? draftPopover(m, state) : '';
  return `<form class="ws-reply${showAi || running ? ' ws-reply-ai' : ''}" data-form="reply" data-review data-id="${e(m.id)}" data-key="${e(key)}">
      <div class="ws-reply-head">
        <label class="ws-field-label" for="reply-body">${icon('reply')}Your reply</label>
        ${draftTrigger(m, state, { running, unavailable, open: !!popover })}
      </div>
      ${running ? runningRow(job) : ''}
      ${failure ? errorRow(job, failure) : ''}
      ${box.confirm ? confirmRow(m, box.confirm) : ''}
      <textarea id="reply-body" class="ws-textarea" name="body" maxlength="20000" placeholder="${isChat ? 'Write a Teams reply…' : 'Write a reply…'}" ${unavailable ? 'disabled' : ''}>${e(box.text)}</textarea>
      ${showAi ? provenanceRow(s, m, ai, ui, zone, running) : ''}
      ${todoPanel(box.text, ai?.data.text, showAi ? ai.data.questions : [])}
      <div class="ws-reply-actions">
        <span class="ws-muted ws-hint">${canSend ? 'You review every reply before it is sent.' : `Drafts stay on this device. Send from ${isChat ? 'Teams' : 'Outlook'}, or allow replies in Settings → Microsoft 365.`}</span>
        <span class="ws-actions">
          ${button('Save draft', { action: 'draft-save', attrs: { 'data-id': m.id } })}
          ${canSend ? '' : button('Copy reply', { action: 'reply-copy', iconName: 'copy', title: `Copy the reply to paste it in ${isChat ? 'Teams' : 'Outlook'}`, attrs: { 'data-id': m.id } })}
          ${canSend ? button('Review & send', { type: 'submit', variant: 'primary', iconName: 'reply', disabled: unavailable, attrs: { 'data-review-send': '' } }) : d.url ? button(isChat ? 'Reply in Teams' : 'Reply in Outlook', { action: 'source', iconName: 'external', attrs: { 'data-kind': 'message', 'data-id': m.id } }) : ''}
        </span>
      </div>
      ${popover}
    </form>`;
}

function draftTrigger(m, state, { running, unavailable, open }) {
  if (!claudeAvailable(state.ai)) {
    return button('Set up Claude', { action: 'ai-open-settings', variant: 'secondary', iconName: 'spark', title: 'No Claude is ready to draft on this Mac yet' });
  }
  return button('Draft with AI', {
    action: 'ai-draft-options', variant: 'magic', iconName: 'spark', iconRight: 'chevron-down', disabled: running || unavailable,
    title: running ? 'Claude is already drafting this reply' : 'Draft a reply with Claude',
    attrs: { 'aria-haspopup': 'dialog', 'aria-expanded': String(open), 'aria-controls': 'draft-options', 'data-id': m.id },
  });
}
