// Default's reader, reply form, Today and permission text as the original app draws them
// (docs/superpowers/specs/2026-11-30-default-view-parity-design.md § 6 and § 7), beside Compact's.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { inbox } from '../workspace/view-inbox.js';
import { defaultReadActions, defaultReplyForm } from '../workspace/view-reply-default.js';
import { todayHeaderMenu } from '../workspace/today-edit-view.js';
import { today } from '../workspace/view-today.js';
import { todayOf } from '../workspace/today-grid.js';
import { settings } from '../workspace/view-settings.js';
import { active, attentionMessages, draftKeyOf, conversation } from '../workspace/selectors.js';
import { buildSnapshot, aiStatus, contractFixtures } from './fixtures/workspace-fixture.mjs';

const AI = { status: 'ready', ...aiStatus('both') };
const NO_AI = { status: 'ready', ...aiStatus('none') };
const snapshot = () => buildSnapshot(Date.now(), { photo: false });
const message = (s, id) => s.records.find(r => r.kind === 'message' && r.id === id);
const viewState = (state = {}) => ({
  lane: 'reply', channel: 'all', search: '', showArchived: false, showSnoozed: false, inboxLimit: 200, selectedMessage: 'c-reply-1', openMessage: null,
  threadAll: new Set(), ai: AI, drafts: {}, summaryUi: {}, draftPopover: null, draftDismissed: [], ...state,
});
const page = (s, state, view = 'default') => inbox(s, { state: viewState(state), auth: {}, hidden: new Set(), banners: '', view });
const todayPage = (s, { view = 'default', state = {}, locked = false } = {}) => today(s, { state: viewState(state), auth: {}, hidden: new Set(), banners: '', view, today: { locked } });
const settingsPage = (s, settingsTab) => settings(s, { state: { settingsTab, ai: AI, storage: {} }, auth: {}, hidden: new Set(), banners: '' });
const text = html => html.replace(/<svg[^]*?<\/svg>/g, '').replace(/<[^>]+>/g, ' ').replace(/&amp;/g, '&').replace(/\s+/g, ' ').trim();
const inOrder = (html, ...parts) => {
  let at = -1;
  for (const part of parts) {
    const next = html.indexOf(part, at + 1);
    assert.ok(next > at, `${part} is missing or out of order`);
    at = next;
  }
};
const actionsOf = html => html.match(/<div class="ws-read-actions">[^]*?<\/header>/)?.[0] || '';
const formOf = html => html.match(/<form class="ws-reply[^]*?<\/form>/)?.[0] || '';
const tile = html => html.slice(html.indexOf('data-tile="inbox"'), html.indexOf('data-tile=', html.indexOf('data-tile="inbox"') + 1));

/** The contract's drafts, bound to a message of the snapshot. */
function aiDraft(s, id, name = 'draft') {
  const m = message(s, id);
  const tpl = contractFixtures()[name];
  const ids = conversation(s, m).map(x => x.id);
  return {
    ...tpl, id: `ai:${draftKeyOf(m)}`, connectionId: s.connection.id, updatedAt: Math.floor(Date.now() / 1000),
    data: { ...tpl.data, sourceId: m.id, draftKey: draftKeyOf(m), provenance: { ...tpl.data.provenance, messageIds: ids } },
  };
}

// ---------------------------------------------------------------- the reader

test('Default: the reader has the original actions, in their order', () => {
  const s = snapshot();
  const mail = actionsOf(page(s, { selectedMessage: 'm-reply-1' }));
  inOrder(mail, 'Open in Outlook', '>Done<', '>Snooze<', 'Later today', 'Tomorrow, 09:00', 'Next Monday, 09:00', 'In a week', 'data-action="message-lane"', 'data-action="commitment"');
  assert.match(mail, /<button type="button" class="ws-btn ws-btn-primary" data-action="source"[^>]*data-kind="message" data-id="m-reply-1">/);
  assert.match(mail, /title="Add a task from this message"/);
  assert.doesNotMatch(mail, /message-ack|ai-summarize|ws-reply-bar|reply-more/);
  const chat = actionsOf(page(s));
  assert.match(chat, /Open in Teams/);
  // The same words and actions as the function the view uses.
  assert.ok(page(s).includes(defaultReadActions(s, message(s, 'c-reply-1'), viewState())));
});

test('Default: Restore, Summarize and Acknowledge show only when they apply', () => {
  const s = snapshot();
  const draw = id => defaultReadActions(s, message(s, id), viewState());
  assert.match(draw('m-critical'), /data-action="message-ack"[^>]*>[^]*?Acknowledge/);
  message(s, 'm-critical').data.acknowledgedAt = 1;
  assert.doesNotMatch(draw('m-critical'), /message-ack/);
  message(s, 'm-reply-1').data.lifecycle = 'archived';
  assert.match(draw('m-reply-1'), /title="Move back to the Inbox"[^>]*>[^]*?Restore/);
  assert.doesNotMatch(draw('c-reply-1'), /ai-summarize/, 'a short conversation');
  message(s, 'c-reply-1').data.text = 'long '.repeat(500);
  assert.match(draw('c-reply-1'), /class="ws-btn ws-btn-magic" data-action="ai-summarize" title="Summarize this conversation with Claude"/);
  assert.doesNotMatch(defaultReadActions(s, message(s, 'c-reply-1'), viewState({ ai: NO_AI })), /ai-summarize/);
  delete message(s, 'c-reply-1').data.url;
  assert.doesNotMatch(draw('c-reply-1'), /data-action="source"/);
});

// ---------------------------------------------------------------- the form

test('Default: the form has Draft with AI, Save draft and a submit Review & send', () => {
  const s = snapshot();
  s.connection.enabled.push('chat_send', 'mail_send');
  for (const [id, placeholder] of [['c-reply-1', 'Write a Teams reply…'], ['m-reply-1', 'Write a reply…']]) {
    const form = formOf(page(s, { selectedMessage: id }));
    inOrder(form, 'Your reply', 'Draft with AI', '<textarea id="reply-body"', 'You review every reply before it is sent.', 'Save draft', 'Review &amp; send');
    assert.match(form, /data-action="ai-draft-options"[^>]*title="Draft a reply with Claude"[^>]*aria-haspopup="dialog" aria-expanded="false" aria-controls="draft-options"/);
    assert.match(form, new RegExp(`data-action="draft-save" data-id="${id}"`));
    // Named, so a redraw keeps keyboard focus on it.
    assert.match(form, /<button type="submit" class="ws-btn ws-btn-primary" data-review-send="">[^]*?Review &amp; send/);
    assert.match(form, new RegExp(`placeholder="${placeholder}"`));
    assert.match(form, /^<form[^>]* data-review[ >]/, 'marked: every send from this form is reviewed');
    assert.doesNotMatch(form, /reply-send|ai-draft-quick|ai-draft-change|ws-reply-status|ws-reply-bar|ws-reply-hint|reply-copy|data-needs-text/);
    assert.ok(page(s, { selectedMessage: id }).includes(defaultReplyForm(s, message(s, id), s.settings.timeZone, viewState({ selectedMessage: id }))));
  }
});

test('Default: without permission to send, the form copies or opens the original', () => {
  const s = snapshot();
  for (const [id, where] of [['c-reply-1', 'Teams'], ['m-reply-1', 'Outlook']]) {
    const form = formOf(page(s, { selectedMessage: id }));
    inOrder(form, 'Save draft', 'Copy reply', `Reply in ${where}`);
    assert.ok(text(form).includes(`Drafts stay on this device. Send from ${where}, or allow replies in Settings → Microsoft 365.`), text(form));
    assert.doesNotMatch(form, /type="submit"|Review &amp; send|reply-send/);
  }
});

test('Default: with no AI ready the form offers Set up Claude', () => {
  const s = snapshot();
  const form = formOf(page(s, { ai: NO_AI }));
  assert.match(form, /data-action="ai-open-settings" title="No Claude is ready to draft on this Mac yet">[^]*?Set up Claude/);
  assert.doesNotMatch(form, /Draft with AI/);
});

test('Default: a running draft, a failed one, a question and the options use the shared parts', () => {
  const s = snapshot();
  s.connection.enabled.push('chat_send');
  const key = draftKeyOf(message(s, 'c-reply-1'));
  const job = { id: 'job-1', kind: 'ai_draft', state: 'running', dueAt: 1, payload: { draftKey: key, profile: 'claude', startedAt: 1 } };
  s.jobs.unshift(job);
  const running = formOf(page(s));
  inOrder(running, 'ws-draft-running', '<textarea id="reply-body"');
  assert.match(running, /class="ws-reply ws-reply-ai"/);
  assert.match(running, /data-action="ai-draft-options"[^>]*title="Claude is already drafting this reply"[^>]* disabled/);
  assert.doesNotMatch(running, /<textarea id="reply-body"[^>]*disabled/);
  Object.assign(job, { state: 'failed', errorClass: 'timeout' });
  assert.match(formOf(page(s)), /ws-draft-error[^]*?Claude took too long to answer\.[^]*?data-action="ai-draft-retry"/);
  assert.doesNotMatch(formOf(page(s, { draftDismissed: ['job-1'] })), /ws-draft-error/);
  s.jobs = [];
  const ai = aiDraft(s, 'c-reply-1');
  s.records.push(ai);
  const asked = formOf(page(s, { drafts: { [key]: { confirm: ai.revision } } }));
  inOrder(asked, 'data-action="ai-draft-keep"', 'data-action="ai-draft-replace"', '<textarea id="reply-body"');
  const open = formOf(page(s, { draftPopover: { key, id: 'c-reply-1', options: { intent: 'reply', tone: 'neutral', length: 'short' }, instructions: '' } }));
  assert.match(open, /aria-expanded="true" aria-controls="draft-options"/);
  assert.match(open, /id="draft-options"/);
});

test('Both views: an automation\'s draft shows, and its Context says whose voice shaped it', () => {
  const s = snapshot();
  const draft = aiDraft(s, 'm-reply-1', 'draftVoice');
  s.records.push(draft, { id: 'auto-x', kind: 'automation', data: { name: 'Draft replies to Ann' } });
  draft.data.provenance.automationId = 'auto-x';
  for (const view of ['default', 'compact']) {
    const form = formOf(page(s, { selectedMessage: 'm-reply-1', openMessage: 'm-reply-1' }, view));
    assert.match(form, /Drafted by “Draft replies to Ann”[^<]* · in your voice/, view);
    assert.match(form, /<li class="ws-draft-voice">Your voice \(/, view);
  }
});

test('Default: your own Outlook message has no form, as in Compact; your own chat message has one', () => {
  const s = snapshot();
  const own = message(s, 'm-thread-mine');
  // A reply saved before: it isn't shown, and nothing offers to draft, save or send.
  s.records.push({ id: 'manual:m-thread-mine', kind: 'draft', source: 'local', revision: 'r1', updatedAt: 1, workspaceId: 'personal', data: { text: 'An old reply', sourceId: own.id } });
  for (const view of ['default', 'compact']) {
    const html = page(s, { lane: 'fyi', selectedMessage: own.id, openMessage: own.id }, view);
    assert.doesNotMatch(html, /data-form="reply"|id="reply-body"|An old reply|draft-save|ai-draft-options|Review &amp; send/, view);
    assert.match(html, /data-action="message-archive"[^>]*data-id="m-thread-mine"/, `${view}: Done`);
  }
  assert.match(actionsOf(page(s, { lane: 'fyi', selectedMessage: own.id })), />Done</);
  message(s, 'c-reply-1').data.isMine = true;
  for (const view of ['default', 'compact']) assert.match(page(s, { openMessage: 'c-reply-1' }, view), /data-form="reply"/, view);
});

test('Default: text from Microsoft is escaped in the actions and the form', () => {
  const s = snapshot();
  const m = message(s, 'c-reply-1');
  s.records.push({ id: 'manual:c-reply-1', kind: 'draft', source: 'local', revision: 'r1', updatedAt: 1, workspaceId: 'personal', data: { text: '</textarea><img src=x>', sourceId: m.id } });
  assert.doesNotMatch(formOf(page(s)), /<img src=x>/);
  assert.match(formOf(page(s)), /&lt;\/textarea&gt;&lt;img src=x&gt;/);
});

test('Compact: the form is unchanged, and nothing of Default\'s shows there', () => {
  const s = snapshot();
  s.connection.enabled.push('chat_send');
  const html = page(s, { openMessage: 'c-reply-1' }, 'compact');
  assert.match(html, /ws-reply-bar[^]*?data-action="reply-send"[^]*?ws-reply-status/);
  assert.match(html, /data-action="ai-draft-quick"/);
  assert.doesNotMatch(html, /type="submit"|data-review|draft-save|Draft with AI|ws-read-actions|ws-reply-head|ws-reply-actions/);
});

test('view-reply-default.js does not import view-inbox.js', async () => {
  for (const file of ['view-reply-default.js', 'view-reply-parts.js']) {
    assert.doesNotMatch(await readFile(new URL(`../workspace/${file}`, import.meta.url), 'utf8'), /from '\.\/view-(inbox|today)\.js'/, file);
  }
});

// ---------------------------------------------------------------- Today

test('Default: Today has Customize and the original ⋯, with Unlock beside them while locked', () => {
  const s = snapshot();
  const head = html => html.match(/<div class="ws-actions ws-today-actions">[^]*?<\/details><\/div>/)?.[0] || '';
  const open = head(todayPage(s));
  assert.match(open, /^<div class="ws-actions ws-today-actions"><button type="button" class="ws-btn ws-btn-secondary" data-action="today-customize">[^]*?<span>Customize<\/span><\/button><details class="ws-menu ws-menu-right ws-today-layouts" data-menu="today-layouts">/);
  assert.match(open, /<summary class="ws-btn ws-btn-secondary ws-btn-icon ws-today-more" title="Layouts, Add widget, Lock" aria-label="Layouts and more" aria-haspopup="menu">/);
  inOrder(open, 'Layouts</div>', 'today-layout-use', 'data-form="today-layout-save"', 'data-focus="gallery"', 'Add widget', 'role="menuitemcheckbox" aria-checked="false" aria-pressed="false" data-action="today-lock"', 'Lock layout<');
  assert.equal((open.match(/data-action="today-customize"/g) || []).length, 2, 'Customize, and Add widget in the ⋯');
  const locked = head(todayPage(s, { locked: true }));
  inOrder(locked, 'title="Unlock layouts"', '>Customize<', 'aria-label="Layouts and more"', 'aria-checked="true"', 'Unlock layout<');
  assert.ok(todayPage(s).includes(todayHeaderMenu(todayOf(active(s)), { locked: false })));
  assert.ok(todayPage(s, { locked: true }).includes(todayHeaderMenu(todayOf(active(s)), { locked: true })));
  // Compact keeps its one ⋯, with Customize in it.
  const compact = head(todayPage(s, { view: 'compact' }));
  assert.match(compact, /^<div class="ws-actions ws-today-actions"><details class="ws-menu ws-menu-right ws-today-more" data-menu="today-more">/);
  assert.match(compact, /role="menuitem" data-action="today-customize">[^]*?<span>Customize<\/span>/);
});

// Compact-meetings-inbox-today design § 3: each row has "Reply inline" and "Reply" beside "Draft
// reply", in both views, as siblings of the row's button (never inside it). A row's click keeps its
// flow: Default goes to Inbox, Compact opens in place. "Reply inline" opens the row in place in
// both views, with Default's own reply form in Default.
test('Default: a Needs your reply row opens in Inbox, and only "Reply inline" opens it in place', () => {
  const s = snapshot();
  s.connection.enabled.push('chat_send', 'mail_send');
  const ids = attentionMessages(s).map(m => m.id);
  const shown = Math.min(6, ids.length);
  const closed = tile(todayPage(s));
  assert.equal((closed.match(/class="ws-msg-row" data-action="open-message" data-id="/g) || []).length, shown);
  assert.doesNotMatch(closed, /attention-open|aria-expanded="true"|ws-crow-body|ws-msg-open|data-form="reply"|id="reply-body"/);
  assert.match(closed, new RegExp(`data-action="draft-reply" data-id="${ids[0]}"`));
  for (const id of ids.slice(0, shown)) {
    // The row's button ends before its actions: they are its siblings, in Tab order Reply inline, Reply, Draft reply.
    const item = closed.slice(closed.indexOf(`class="ws-msg-row" data-action="open-message" data-id="${id}"`));
    const actions = item.slice(item.indexOf('</button>'), item.indexOf('</div></div>'));
    assert.match(actions, new RegExp(`^</button><span class="ws-row-actions"><button type="button" class="ws-row-btn" data-action="attention-reply-inline" data-id="${id}" aria-expanded="false" aria-controls="today-reply-${id}"[^>]*><svg[^]*?</svg><span>Reply inline</span></button><button type="button" class="ws-row-btn" data-action="attention-reply" data-id="${id}"[^>]*><svg[^]*?</svg><span>Reply</span></button>`));
  }
  const open = tile(todayPage(s, { state: { todayOpen: ids[0] } }));
  assert.equal((open.match(/class="ws-msg-item[^"]*ws-msg-open/g) || []).length, 1, 'one row open');
  assert.match(open, new RegExp(`data-action="attention-reply-inline" data-id="${ids[0]}" aria-expanded="true"`));
  // The open row's line closes it; the other rows still go to Inbox.
  assert.match(open, new RegExp(`class="ws-msg-row" data-action="attention-open" data-id="${ids[0]}" aria-expanded="true" aria-controls="today-reply-${ids[0]}"`));
  assert.equal((open.match(/class="ws-msg-row" data-action="open-message"/g) || []).length, shown - 1);
  assert.match(open, new RegExp(`<div class="ws-crow-body" id="today-reply-${ids[0]}" data-message-id="${ids[0]}">`));
  assert.match(open, /ws-thread-compact[^]*?ws-bubble/);
  // Default's own form: Save draft and Review & send, marked for review; not Compact's composer.
  const form = open.slice(open.indexOf('<form class="ws-reply'), open.indexOf('</form>'));
  assert.match(form, /data-form="reply" data-review data-id="/);
  assert.match(form, />Save draft</);
  assert.match(form, /data-review-send/);
  assert.doesNotMatch(open, /ws-reply-bar|data-action="reply-send"|ai-draft-quick/);
  // The open row's ✦ is the form's own: no pill on it.
  assert.doesNotMatch(open, new RegExp(`data-action="draft-reply" data-id="${ids[0]}"`));
  const compact = tile(todayPage(s, { view: 'compact', state: { todayOpen: ids[0] } }));
  assert.match(compact, new RegExp(`data-action="attention-open" data-id="${ids[0]}" aria-expanded="true"`));
  assert.match(compact, /ws-crow-body[^]*?data-form="reply"/);
  assert.doesNotMatch(compact, /data-review|class="ws-msg-row" data-action="open-message"/);
  assert.match(compact, new RegExp(`data-action="attention-reply-inline" data-id="${ids[0]}" aria-expanded="true"`));
  assert.equal((compact.match(/data-action="attention-reply" /g) || []).length, shown);
  assert.equal((compact.match(/data-action="attention-reply-inline" /g) || []).length, shown);
});

// ---------------------------------------------------------------- permission text

test('Settings says how replies are sent in each view', () => {
  const s = snapshot();
  const ORIGINAL = ['Send Outlook replies you wrote and reviewed in Connect.', 'Reply in existing Teams chats after review.', 'Every action is shown for review before anything is sent.'];
  const COMPACT = ['Send Outlook replies from Connect. You see To, Cc and the subject before each one goes.', 'Send Teams replies from Connect when you click Send. They go at once.', 'Nothing is sent without your click.'];
  const general = line => `Choose Claude Code or a CodeMie profile for drafts and summaries. ${line}`;
  for (const [view, lines, others, last] of [[undefined, ORIGINAL, COMPACT, 'Connect never sends without your review.'], ['default', ORIGINAL, COMPACT, 'Connect never sends without your review.'], ['compact', COMPACT, ORIGINAL, 'Nothing is sent without your click.']]) {
    if (view) s.settings.view = view;
    else delete s.settings.view;
    const microsoft = text(settingsPage(s, 'microsoft'));
    for (const line of lines) assert.ok(microsoft.includes(line), `${view}: ${line}`);
    for (const line of others) assert.ok(!microsoft.includes(line), `${view}: no “${line}”`);
    const own = text(settingsPage(s, 'general'));
    assert.ok(own.includes(general(last)), `${view}: ${last}`);
    assert.ok(own.includes('AI settings'), 'the button keeps its name');
  }
});
