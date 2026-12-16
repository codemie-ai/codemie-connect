// Reply drafts with Claude (DESIGN 6.4): the Inbox composer, the Today "Draft reply" action and
// the pure decisions behind them. Draft records and AI jobs come from the Rust contract fixtures.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  applyDraftResult, restoreText, claudeCheck, replyBox, runningLabel, anyVoiceLayerOn, provenanceLabel, modelLabel, providerLabel, reconcile, answer,
  draftError, choicesIn, gapsIn, chooseOption, unfinishedParts, draftChoices, readOptions, pickOption, draftRequest, defaultOptions,
  replySkillReady, withSkillOption, optionsSummary, wordDiff, QUICK_REVISIONS, claudeText,
} from '../workspace/draft-state.js';
import { draftJob, latestDraft, draftKeyOf, decisions, conversation } from '../workspace/selectors.js';
import { REBASE_SAFE } from '../workspace/store.js';
import { inbox } from '../workspace/view-inbox.js';
import { today } from '../workspace/view-today.js';
import { buildSnapshot, aiStatus, withTwin } from './fixtures/workspace-fixture.mjs';
import { THIS_COMPUTER } from '../workspace/platform.js';

const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const NOW = Date.now();
const nowSec = Math.floor(NOW / 1000);

function snapshot() {
  return buildSnapshot(NOW, { photo: false });
}
const message = (s, id) => s.records.find(r => r.kind === 'message' && r.id === id);

/** The contract draft record (a Teams draft for chats, an Outlook one for mail), rebound to a message of the snapshot. */
function aiDraftFor(s, id, data = {}, extra = {}) {
  const tpl = contract(message(s, id).data.channel === 'chat' ? 'draft-ai-chat' : 'draft-ai');
  const m = message(s, id);
  const key = draftKeyOf(m);
  const ids = conversation(s, m).map(x => x.id);
  return {
    ...tpl, id: `ai:${key}`, connectionId: s.connection.id, source: m.source, updatedAt: nowSec - 30, ...extra,
    data: { ...tpl.data, channel: m.data.channel, draftKey: key, conversationKey: key, sourceId: m.id, provenance: { ...tpl.data.provenance, messageIds: ids }, ...data },
  };
}

/** A contract `ai_draft` job (failed on sign-in by default), rebound to a message of the snapshot. */
function jobFor(s, id, fields = {}, payload = {}, name = 'job-ai-draft-failed') {
  const tpl = contract(name);
  const m = message(s, id);
  const key = draftKeyOf(m);
  return {
    ...tpl, connectionId: s.connection.id, dueAt: nowSec - 10, ...fields,
    payload: { ...tpl.payload, channel: m.data.channel, draftKey: key, conversationKey: key, request: { ...tpl.payload.request, sourceId: m.id }, ...payload },
  };
}

const view = (s, state = {}) => inbox(s, {
  state: {
    lane: 'reply', channel: 'all', search: '', showArchived: false, showSnoozed: false, inboxLimit: 200, selectedMessage: 'c-reply-1',
    ai: { status: 'ready', ...aiStatus('both') }, drafts: {}, draftPopover: null, draftDismissed: [], ...state,
  },
  auth: {}, hidden: new Set(), banners: '',
});
const textarea = html => html.match(/<textarea id="reply-body"[^>]*>([\s\S]*?)<\/textarea>/)?.[1];
const unescape = text => text.replace(/&#39;/g, "'").replace(/&quot;/g, '"').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');

// ---------------------------------------------------------------- composer

test('reply_box_offers_draft_with_ai_or_set_up_claude', () => {
  const s = snapshot();
  const ready = view(s);
  assert.match(ready, /data-action="ai-draft-options"[^>]*aria-haspopup="dialog"/);
  assert.match(ready, />Draft with AI</);
  // One click drafts with the remembered options; its tooltip names them.
  assert.match(ready, /data-action="ai-draft-now"(?=[^>]*title="Draft a reply now \(Reply · Neutral · Short\)")/);
  assert.doesNotMatch(ready, /id="draft-options"/, 'the popover is closed until asked for');

  const none = view(s, { ai: { status: 'ready', ...aiStatus('none') } });
  assert.doesNotMatch(none, /data-action="ai-draft-options"/);
  assert.match(none, /data-action="ai-open-settings"[^>]*>(?:(?!<\/button>).)*Set up Claude/);

  const unknown = view(s, { ai: { status: 'idle', profiles: [], settings: {} } });
  assert.match(unknown, /data-action="ai-draft-options"/, 'offered until detection says nothing is ready');

  const own = view(s, { lane: 'fyi', selectedMessage: 'm-thread-mine' });
  assert.match(own, /data-message-id="m-thread-mine"/);
  assert.match(own, /data-action="ai-draft-options"/, 'your own mail is followed up');

  const opts = { ...defaultOptions('chat'), intent: 'propose_times', tone: 'friendly', includeFreeTimes: true };
  // The panel opens on one box; the options wait behind More options, summed up in a line.
  const brief = view(s, { draftPopover: { key: 'chat:chat:chat-jordan', id: 'c-reply-1', options: opts, instructions: '' } });
  assert.match(brief, /id="draft-options"[^>]*role="dialog"/);
  assert.doesNotMatch(brief, /data-draft-intent=/, 'options hidden until asked for');
  assert.match(brief, /data-action="ai-draft-more"[^>]*aria-expanded="false"/);
  assert.match(brief, /class="ws-draft-summary">Propose times · Friendly · Short</);
  const open = view(s, { draftPopover: { key: 'chat:chat:chat-jordan', id: 'c-reply-1', options: opts, instructions: 'Keep it short', more: true } });
  assert.match(open, /id="draft-options"[^>]*role="dialog"/);
  assert.match(open, /data-action="ai-draft-more"[^>]*aria-expanded="true"/);
  assert.match(open, /data-action="ai-draft-options"[^>]*aria-expanded="true"/);
  for (const v of ['reply', 'acknowledge', 'decline', 'ask', 'propose_times']) assert.match(open, new RegExp(`data-draft-intent="${v}"`));
  for (const v of ['neutral', 'friendly', 'formal']) assert.match(open, new RegExp(`data-draft-tone="${v}"`));
  for (const v of ['short', 'medium', 'detailed']) assert.match(open, new RegExp(`data-draft-length="${v}"`));
  assert.match(open, /data-draft-intent="propose_times"[^>]*aria-pressed="true"/);
  assert.match(open, /data-draft-tone="friendly"[^>]*aria-pressed="true"/);
  assert.match(open, /<input(?=[^>]*id="draft-free-times")(?=[^>]*\bchecked\b)[^>]*>/);
  assert.match(open, /<textarea[^>]*id="draft-instructions"[^>]*maxlength="1000"[^>]*>Keep it short<\/textarea>/);
  assert.match(open, /data-action="ai-draft"/);
  assert.match(open, /Sent only to Claude Code \(Anthropic\) to write this draft\./);
  const codemie = view(s, { draftPopover: { key: 'chat:chat:chat-jordan', id: 'c-reply-1', options: opts, instructions: '' }, ai: { status: 'ready', ...aiStatus('both', { defaultProfile: 'codemie:prod' }) } });
  assert.match(codemie, /Sent only to CodeMie · prod to write this draft\./);
  assert.equal(providerLabel('codemie:other', []), 'CodeMie · other');
});

test('remembered_options_are_validated_per_channel', () => {
  assert.deepEqual(readOptions(null, 'mail'), defaultOptions('mail'));
  assert.deepEqual(readOptions('not json', 'chat'), defaultOptions('chat'));
  assert.deepEqual(readOptions('{"intent":"propose_times","tone":"friendly","length":"short","includeFreeTimes":true}', 'chat'),
    { intent: 'propose_times', tone: 'friendly', length: 'short', includeFreeTimes: true });
  assert.deepEqual(readOptions('{"intent":"rewrite","tone":"rude","length":"short"}', 'mail'), { ...defaultOptions('mail'), length: 'short' }, 'unknown choices fall back');
  const times = pickOption(defaultOptions('mail'), 'intent', 'propose_times');
  assert.equal(times.includeFreeTimes, true, 'Propose times suggests free times by default');
  assert.equal(pickOption(times, 'intent', 'reply').includeFreeTimes, false);
  assert.equal(pickOption(times, 'tone', 'formal').includeFreeTimes, true, 'other choices keep the calendar choice');
});

test('running_draft_shows_profile_model_and_stop', () => {
  const s = snapshot();
  // The contract job while Claude runs: the route left the model to the profile, and Claude
  // reported it at start (`runModel`).
  const job = jobFor(s, 'c-reply-1', { leaseUntil: null }, { startedAt: nowSec - 6 }, 'job-ai-draft-running');
  assert.equal(job.state, 'running');
  assert.equal(job.payload.model, null);
  s.jobs.unshift(job);
  assert.equal(draftJob(s, 'chat:chat:chat-jordan').id, job.id);
  const html = view(s);
  const row = html.match(/<div class="ws-draft-running"[\s\S]*?<\/button>\s*<\/div>/)?.[0] || '';
  assert.match(row, /Drafting with Claude Code · Sonnet 4\.5…/);
  assert.match(row, /data-started="\d+"/);
  assert.match(row, /data-model="claude-sonnet-4-5"/);
  assert.match(row, new RegExp(`data-action="ai-draft-stop"[^>]*data-id="${job.id}"`));
  assert.match(html, /<textarea id="reply-body"(?![^>]*disabled)/, 'the reply stays editable');
  assert.match(html, /data-action="ai-draft-options"[^>]*disabled/, 'one draft per conversation at a time');

  const unknown = { ...job, payload: { ...job.payload, runModel: undefined } };
  assert.equal(runningLabel(unknown, { nowMs: NOW }).text, 'Drafting with Claude Code… 6 s', 'no model until Claude names it');
  assert.equal(runningLabel({ ...unknown, payload: { ...unknown.payload, model: 'sonnet' } }, { nowMs: NOW }).text, 'Drafting with Claude Code · Sonnet… 6 s', 'the model the route asked for');
  const codemie = { ...job, payload: { ...job.payload, profile: 'codemie:prod', runModel: undefined, startedAt: nowSec - 3 } };
  assert.equal(runningLabel(codemie, { nowMs: NOW }).text, 'Starting CodeMie… 3 s');
  const later = { ...codemie, payload: { ...codemie.payload, startedAt: nowSec - 20 } };
  assert.equal(runningLabel(later, { nowMs: NOW }).text, 'Drafting with CodeMie… 20 s');
  assert.equal(runningLabel({ ...later, payload: { ...later.payload, runModel: 'claude-sonnet-4-5' } }, { nowMs: NOW }).text, 'Drafting with CodeMie · Sonnet 4.5… 20 s');
  assert.equal(runningLabel({ ...job, state: 'queued', payload: { ...job.payload, startedAt: undefined } }, { nowMs: NOW }).text, 'Waiting to start…');
  assert.equal(modelLabel('claude-haiku-4-5-20251001'), 'Haiku 4.5');
  assert.equal(modelLabel('opus'), 'Opus');
  assert.equal(modelLabel(''), '');
});

test('draft_result_fills_empty_box_and_shows_provenance', () => {
  assert.deepEqual(applyDraftResult({ current: '', dirty: false, result: { text: 'Hi' } }), { action: 'fill', text: 'Hi' });
  assert.deepEqual(applyDraftResult({ current: 'Old draft', dirty: false, result: { text: 'New' } }), { action: 'fill', text: 'New' }, 'an untouched draft is replaced without asking');

  const s = snapshot();
  const draft = aiDraftFor(s, 'c-reply-1');
  s.records.push(draft);
  assert.equal(latestDraft(s, 'chat:chat:chat-jordan').id, draft.id);
  const html = view(s);
  assert.equal(unescape(textarea(html)), draft.data.text);
  assert.doesNotMatch(draft.data.text, /^Hi |Best regards/, 'a Teams draft has no greeting or sign-off');
  const provenance = html.match(/<div class="ws-draft-provenance"[\s\S]*?<\/ul>/)?.[0] || '';
  assert.match(provenance, /Drafted with Claude Code · Sonnet 4\.5 · 3 s · from 2 messages/);
  assert.match(provenance, /data-action="ai-draft-context"[^>]*aria-expanded="false"[^>]*aria-controls="draft-context"/);
  assert.match(provenance, /<ul id="draft-context"[^>]*hidden/, 'Context is closed until asked for');
  assert.match(provenance, /Jordan Lee/, 'Context lists the sender of each message used');
  assert.match(view(s, { drafts: { 'chat:chat:chat-jordan': { contextOpen: true } } }), /<ul id="draft-context"(?![^>]*hidden)/);
  assert.match(html, /data-action="ai-draft-regenerate"/);
  assert.match(html, /Can you join the call at 11:00\?/, 'questions are shown under the box');
  assert.match(html, /Choose an option in brackets before sending/);
  assert.match(html, /data-action="ai-draft-choice"[^>]*data-option="Yes, 11:00 works for me"/);
  assert.equal(provenanceLabel({ profile: 'codemie:prod', model: 'claude-haiku-4-5', durationMs: 900, messageIds: ['a'] }), 'Drafted with CodeMie · Haiku 4.5 · 1 s · from 1 message');

  const partial = snapshot();
  partial.records.push(aiDraftFor(partial, 'c-reply-1', { provenance: { ...draft.data.provenance, partialText: true } }));
  assert.match(view(partial), /Preview text only/);
});

test('draft_result_asks_before_replacing_typed_text', () => {
  const result = { text: 'Hi Jordan, the notes are attached.' };
  const decision = applyDraftResult({ current: 'My own words', dirty: true, result });
  assert.deepEqual(decision, { action: 'confirm', text: result.text });
  const ai = { revision: 'r2', data: result };
  const kept = answer({ confirm: 'r2' }, ai, 'keep', 'My own words');
  assert.equal(kept.text, 'My own words', 'Keep mine leaves the text unchanged');
  assert.equal(kept.save, 'My own words');
  assert.equal(kept.ui.kept, 'r2');
  assert.equal(kept.ui.restore, null);
  const replaced = answer({ confirm: 'r2' }, ai, 'replace', 'My own words');
  assert.equal(replaced.text, result.text, 'Replace swaps it');
  assert.equal(replaced.save, result.text);
  assert.equal(restoreText(replaced.ui.restore), 'My own words');
  const restored = answer(replaced.ui, ai, 'restore', `${result.text} Edited after replacing.`);
  assert.equal(restored.text, 'My own words', 'Restore brings it back, also after the draft was edited');
  assert.equal(restored.save, 'My own words');
  assert.equal(restored.ui.restore, null);
  assert.equal(answer(replaced.ui, ai, 'forget', 'x').ui.restore, null, 'Restore can be dismissed');
  const stale = answer({ seen: 'r2' }, ai, 'restore', 'Words in the box');
  assert.deepEqual([stale.text, stale.save, stale.ui], ['Words in the box', null, { seen: 'r2' }], 'no offer, no change and nothing saved (the saved reply stays)');
  // The offer lasts until the next draft arrives.
  const next = reconcile({ ui: replaced.ui, ai: { revision: 'r3', data: { text: 'Newer draft' } }, manual: null, live: result.text });
  assert.equal(next.action, 'fill');
  assert.equal(next.ui.restore, null);

  // A newer draft over the saved words of the user waits for a decision, also after a reload.
  const s = snapshot();
  const draft = aiDraftFor(s, 'c-reply-1');
  const manual = { id: 'manual', kind: 'draft', source: 'local', connectionId: null, workspaceId: 'personal', revision: 'm1', updatedAt: nowSec - 120, data: { text: 'My own words', sourceId: 'c-reply-1' } };
  s.records.push(draft, manual);
  assert.deepEqual(replyBox({ manual, ai: draft }), { text: 'My own words', fromAi: false, confirm: draft.data.text });
  assert.deepEqual(replyBox({ manual: { ...manual, updatedAt: nowSec }, ai: draft }), { text: 'My own words', fromAi: false }, 'a newer saved reply wins');
  assert.deepEqual(replyBox({ manual: { ...manual, updatedAt: draft.updatedAt }, ai: draft }), { text: 'My own words', fromAi: false }, 'a reply saved in the same second as the draft wins');
  assert.deepEqual(replyBox({ manual, ai: draft, ui: { kept: draft.revision } }), { text: 'My own words', fromAi: false }, 'Keep mine and Restore answer the question');
  assert.deepEqual(replyBox({ manual: { ...manual, data: { ...manual.data, text: draft.data.text } }, ai: draft }), { text: draft.data.text, fromAi: true });
  const html = view(s);
  assert.equal(unescape(textarea(html)), 'My own words');
  assert.match(html, /Replace your text with the draft\?/);
  assert.match(html, /data-action="ai-draft-keep"[^>]*>(?:(?!<\/button>).)*Keep mine/);
  assert.match(html, /data-action="ai-draft-replace"[^>]*>(?:(?!<\/button>).)*Replace/);

  const after = snapshot();
  after.records.push(draft);
  const restorable = view(after, { drafts: { 'chat:chat:chat-jordan': { restore: { previous: 'My own words' }, baseline: draft.data.text, seen: draft.revision } } });
  assert.match(restorable, /data-action="ai-draft-restore"[^>]*title="[^"]*changes you made to the draft are discarded[^"]*"[^>]*>(?:(?!<\/button>).)*Restore my text/i);
  assert.match(restorable, /data-action="ai-draft-forget"/);
});

test('a draft is revised in place: the request carries the box text and the change, Undo brings the earlier text back', () => {
  const s = snapshot();
  const m = s.records.find(r => r.id === 'c-reply-1');
  // The request: the box's text and what should change, both required.
  assert.deepEqual(draftRequest(m, defaultOptions('chat'), '', { text: '  Hi Jordan  ', change: ' shorter ' }).revise, { text: 'Hi Jordan', change: 'shorter' });
  assert.equal('revise' in draftRequest(m, defaultOptions('chat'), '', { text: 'Hi', change: '  ' }), false, 'no change, no revision');
  assert.equal('revise' in draftRequest(m, defaultOptions('chat')), false);
  assert.equal(optionsSummary({ intent: 'decline', tone: 'formal', length: 'detailed' }, 'mail'), 'Decline politely · Formal · Detailed');
  assert.ok(QUICK_REVISIONS.every(([label, change]) => label && change.endsWith('.')));

  // The result of a revision fills the box and offers Undo revision with the text it started from.
  const ai = { revision: 'r9', data: { text: 'Hi Jordan, Thursday works.' } };
  const filled = reconcile({ ui: { revising: 'Hi Jordan, I can do it this week.', baseline: 'Hi Jordan, I can do it this week.' }, ai, manual: null, live: 'Hi Jordan, I can do it this week.' });
  assert.equal(filled.action, 'fill');
  assert.equal(filled.text, 'Hi Jordan, Thursday works.');
  assert.deepEqual(filled.ui.restore, { previous: 'Hi Jordan, I can do it this week.', revision: true });
  assert.equal(filled.ui.revising, null);
  // Claude's [choices] in the text a revision started from still count after Undo revision.
  assert.equal(filled.ui.revisedFrom, 'Hi Jordan, I can do it this week.');
  assert.equal(claudeText(ai, filled.ui), 'Hi Jordan, Thursday works.\nHi Jordan, I can do it this week.');
  assert.deepEqual(draftChoices('[Yes / No] then', claudeText({ data: { text: 'Fine.' } }, { revisedFrom: '[Yes / No] then' })).map(c => c.raw), ['[Yes / No]']);
  // Typed over while Claude revised: the user is asked, as for any draft.
  assert.equal(reconcile({ ui: { revising: 'A', baseline: 'A' }, ai, manual: null, live: 'A and more' }).action, 'confirm');
  // A fresh draft offers no Undo revision.
  assert.equal(reconcile({ ui: { baseline: '' }, ai, manual: null, live: '' }).ui.restore, null);

  // What changed, word by word.
  assert.deepEqual(wordDiff('Hi Jordan, I can do it this week.', 'Hi Jordan, Thursday works.'), [
    { op: 'same', text: 'Hi Jordan, ' }, { op: 'del', text: 'I can do it this week.' }, { op: 'ins', text: 'Thursday works.' },
  ]);
  assert.deepEqual(wordDiff('same text', 'same text'), [{ op: 'same', text: 'same text' }]);

  // The reader: Revise under the draft, Undo revision and what changed after one.
  const draft = aiDraftFor(s, 'c-reply-1', { text: 'Hi Jordan, Thursday works.' }, { revision: 'r9' });
  s.records.push(draft);
  const html = view(s, { drafts: { 'chat:chat:chat-jordan': { seen: 'r9', baseline: draft.data.text, restore: { previous: 'Hi Jordan, I can do it this week.', revision: true }, reviseText: 'mention the room' } } });
  assert.match(html, /<input id="draft-revise"[^>]*value="mention the room"/);
  assert.match(html, /class="ws-draft-revise-row"[^]*?data-action="ai-draft-revise"/);
  assert.equal((html.match(/data-action="ai-draft-revise" data-id="c-reply-1" data-change="/g) || []).length, QUICK_REVISIONS.length);
  assert.match(html, /data-action="ai-draft-restore"[^>]*>(?:(?!<\/button>).)*Undo revision/);
  assert.match(html, /<del>I can do it this week\.<\/del><ins>Thursday works\.<\/ins>/);
  assert.match(html, /data-action="ai-draft-regenerate"[^>]*>(?:(?!<\/button>).)*Start over/);
});

test('each_error_class_shows_its_sentence_and_action', () => {
  const cases = [
    [{ errorClass: 'needs_login', errorCode: 'needs_login', state: 'blocked' }, 'claude', "Claude Code isn't signed in.", 'ai-copy-login', 'Copy sign-in steps'],
    [{ errorClass: 'needs_login', errorCode: 'needs_login', state: 'blocked' }, 'codemie:staging', "CodeMie · staging isn't signed in.", 'cm-profile-login', 'Sign in'],
    [{ errorClass: 'not_installed', errorCode: 'not_installed', state: 'failed' }, 'claude', `Claude Code isn't installed on ${THIS_COMPUTER}.`, 'ai-open-settings', 'Open Claude settings'],
    [{ errorClass: 'too_old', errorCode: 'too_old', state: 'failed' }, 'claude', 'This Claude Code is too old to draft replies.', 'ai-open-settings', 'Open Claude settings'],
    [{ errorClass: 'not_configured', errorCode: 'not_configured', state: 'failed' }, 'codemie:prod', "This CodeMie profile isn't fully set up.", 'cm-setup-open', 'Set up CodeMie'],
    [{ errorClass: 'codemie_outdated', errorCode: 'codemie_outdated', state: 'failed' }, 'codemie:prod', 'This CodeMie CLI is too old to draft replies.', 'setup-tools', 'Update CodeMie'],
    [{ errorClass: 'rate_limited', errorCode: 'rate_limited', state: 'failed' }, 'claude', "Claude's usage limit was reached. Try again later.", null, null],
    [{ errorClass: 'timeout', errorCode: 'timeout', state: 'failed' }, 'claude', 'Claude took too long to answer.', 'ai-draft-retry', 'Try again'],
    [{ errorClass: 'invalid_output', errorCode: 'invalid_output', state: 'failed' }, 'claude', "Claude's answer couldn't be used.", 'ai-draft-retry', 'Try again'],
    [{ errorClass: 'failed', errorCode: 'failed', state: 'failed' }, 'claude', "Claude couldn't write this draft.", 'ai-draft-retry', 'Try again'],
    [{ errorClass: 'needs_choice', errorCode: 'needs_choice', state: 'failed' }, null, 'Choose which Claude writes for you.', 'ai-draft-choose', 'Choose Claude'],
  ];
  for (const [fields, profile, sentence, action, label] of cases) {
    const s = snapshot();
    const job = jobFor(s, 'c-reply-1', fields, { profile });
    s.jobs.unshift(job);
    const html = view(s);
    const row = html.match(/<div class="ws-draft-error[\s\S]*?<\/div>\s*<\/div>/)?.[0] || '';
    assert.match(unescape(row), new RegExp(sentence.replace(/[.?]/g, '\\$&')), `${fields.errorClass} ${profile}`);
    if (action) assert.match(row, new RegExp(`data-action="${action}"[^>]*>(?:(?!</button>).)*${label}`), `${fields.errorClass} action`);
    else assert.equal((row.match(/data-action="/g) || []).length, 1, 'only Dismiss when there is nothing to do now');
    assert.match(row, new RegExp(`data-action="ai-draft-dismiss"[^>]*data-id="${job.id}"`));
    assert.match(row, /^<div class="ws-draft-error[^"]*" role="status"/, 'announced politely; it re-renders');
    assert.equal(unescape(row.match(/<p>([\s\S]*?)<\/p>/)[1].replace(/<[^>]+>/g, '')).trim(), sentence, 'one sentence, no extra steps');
  }

  // The conversation changed while drafting (errorCode, no class) is answered by drafting again.
  const s = snapshot();
  const conflict = contract('job-ai-draft-conflict');
  s.jobs.unshift({ ...jobFor(s, 'c-reply-1'), errorClass: undefined, errorCode: conflict.errorCode, state: conflict.state, result: conflict.result });
  const html = view(s);
  assert.match(html, /The conversation changed while drafting\./);
  assert.match(html, /data-action="ai-draft-retry"[^>]*>(?:(?!<\/button>).)*Draft again/);

  // A stopped draft says nothing; a dismissed error stays dismissed; an older failure under a newer draft is history.
  const stopped = snapshot();
  stopped.jobs.unshift(jobFor(stopped, 'c-reply-1', { state: 'cancelled', errorClass: undefined, errorCode: 'cancelled' }));
  assert.doesNotMatch(view(stopped), /ws-draft-error/);
  const dismissed = snapshot();
  const failed = jobFor(dismissed, 'c-reply-1');
  dismissed.jobs.unshift(failed);
  assert.doesNotMatch(view(dismissed, { draftDismissed: [failed.id] }), /ws-draft-error/);
  assert.equal(draftError({ ...failed, state: 'succeeded', errorClass: undefined, errorCode: undefined }, {}), null);
});

test('claude_detection_runs_at_most_every_15_s', () => {
  const at = 1_000_000;
  const base = { status: 'ready', noneReady: true, nowMs: at, readAt: at - 20_000, detectAt: at - 20_000 };
  assert.deepEqual(claudeCheck({ ...base }), { read: true, detect: true }, 'nothing ready: read and detect again');
  assert.deepEqual(claudeCheck({ ...base, readAt: at - 5_000 }), { read: false, detect: false }, 'not on every render');
  assert.deepEqual(claudeCheck({ ...base, now: true, detectAt: at - 5_000 }), { read: true, detect: false }, 'window focus reads, but detection keeps its 15 s pace');
  assert.deepEqual(claudeCheck({ ...base, now: true, detect: true, detectAt: at - 5_000 }), { read: true, detect: false }, 'also after Copy sign-in steps');
  assert.deepEqual(claudeCheck({ ...base, now: true, detect: true }), { read: true, detect: true });
  assert.deepEqual(claudeCheck({ ...base, status: 'idle', noneReady: false, readAt: 0, detectAt: 0 }), { read: true, detect: false }, 'first use reads the cached status');
  assert.deepEqual(claudeCheck({ ...base, noneReady: false }), { read: false, detect: false }, 'a ready Claude is not re-read on render');
  assert.deepEqual(claudeCheck({ ...base, noneReady: false, now: true }), { read: true, detect: false });
});

test('drafting_and_stop_survive_a_background_sync', () => {
  // ai_draft reads the conversation when it runs and job_cancel stops whatever runs, so a sync
  // that moved the revision must not turn either into "your inbox updated" errors.
  assert.ok(REBASE_SAFE.has('ai_draft'));
  assert.ok(REBASE_SAFE.has('job_cancel'));
  // Preparing a reply reads the message as it is too; Send is guarded by the review (actions.rs).
  assert.ok(REBASE_SAFE.has('action_prepare'));
});

test('failed_ai_jobs_stay_out_of_decisions', () => {
  const s = snapshot();
  s.jobs.unshift(jobFor(s, 'c-reply-1'), { ...jobFor(s, 'm-reply-1', { errorClass: 'timeout', errorCode: 'timeout', state: 'failed' }), kind: 'ai_summarize' });
  s.jobs.unshift({ id: 'window-1', workspaceId: 'personal', connectionId: s.connection.id, kind: 'calendar_window', state: 'failed', dueAt: nowSec, attempts: 1, policy: null, payload: {}, result: 'Calendar unavailable' });
  assert.deepEqual(decisions(s).map(j => j.id), ['window-1'], 'AI failures show inline in the reply box instead');
});

// ---------------------------------------------------------------- bracketed choices

test('bracketed_choices_are_listed_resolved_and_block_a_silent_send', () => {
  const text = "Hi Ann,\n\n[Yes, I can / Unfortunately, I can't] send you the Monday version by [date].\nSee [the notes](https://example.test/a/b) and [https://example.test/x/y].";
  const choices = choicesIn(text);
  assert.equal(choices.length, 1);
  assert.deepEqual(choices[0].options, ['Yes, I can', "Unfortunately, I can't"]);
  assert.deepEqual(gapsIn(text).map(g => g.raw), ['[date]']);
  // Claude's draft is the reference: only what it left in brackets counts.
  assert.equal(chooseOption(text, 0, 'Yes, I can', text).split('\n')[2], 'Yes, I can send you the Monday version by [date].');
  assert.deepEqual(unfinishedParts(text, text), ["[Yes, I can / Unfortunately, I can't]", '[date]']);
  assert.deepEqual(unfinishedParts('All done. [1]', 'All done. [1]'), [], 'numbers in brackets are not gaps');
});

test('only_claudes_brackets_are_flagged_never_the_users_own', () => {
  const own = 'Fixed in [EPMCDME-1234], still [WIP] / [Draft]. [Yes / No]?';
  assert.deepEqual(unfinishedParts(own, undefined), [], 'no draft, nothing to finish');
  assert.deepEqual(unfinishedParts(own, ''), []);
  const ai = contract('draft-ai-chat').data.text;
  assert.deepEqual(unfinishedParts(own, ai), [], "the user's brackets are not Claude's");
  const mixed = `${ai} See [EPMCDME-1234].`;
  assert.deepEqual(unfinishedParts(mixed, ai), ["[Yes, 11:00 works for me / Sorry, I can't make 11:00]"]);
  assert.equal(draftChoices(mixed, ai).length, 1);

  // A hand-written reply with Jira keys: no panel; an AI draft with an open choice: the panel.
  const s = snapshot();
  s.records.push({ id: 'manual', kind: 'draft', source: 'local', connectionId: null, workspaceId: 'personal', revision: 'm1', updatedAt: nowSec, data: { text: own, sourceId: 'c-reply-1' } });
  const html = view(s);
  assert.match(html, /<section class="ws-draft-todo"[^>]*hidden/);
  assert.doesNotMatch(html, /Choose an option in brackets/);
  const drafted = snapshot();
  drafted.records.push(aiDraftFor(drafted, 'c-reply-1'));
  assert.match(view(drafted), /Choose an option in brackets before sending/);
});

test('a_draft_that_arrives_while_the_user_types_asks_instead_of_replacing', () => {
  const s = snapshot();
  const ai = aiDraftFor(s, 'c-reply-1');
  // Focus and typed (unsaved) text in #reply-body; no saved reply yet.
  const typed = reconcile({ ui: {}, ai, manual: null, live: 'Sure, give me a minute' });
  assert.deepEqual([typed.action, typed.text, typed.save, typed.ui.confirm], ['confirm', 'Sure, give me a minute', null, ai.revision]);
  assert.equal(reconcile({ ui: typed.ui, ai, manual: null, live: 'Sure, give me a minute' }), null, 'asked once');
  // An empty box is filled; nothing to save when there is no saved reply.
  const empty = reconcile({ ui: {}, ai, manual: null, live: '' });
  assert.deepEqual([empty.action, empty.text, empty.save], ['fill', ai.data.text, null]);
  // An untouched earlier draft is replaced, and the saved reply follows it.
  const manual = { kind: 'draft', updatedAt: nowSec - 60, data: { text: 'Earlier draft' } };
  const again = reconcile({ ui: { baseline: 'Earlier draft', seen: 'old' }, ai, manual, live: 'Earlier draft' });
  assert.deepEqual([again.action, again.save, again.ui.seen], ['fill', ai.data.text, ai.revision]);
  assert.equal(reconcile({ ui: {}, ai: null, manual, live: 'x' }), null);
  assert.equal(reconcile({ ui: {}, ai, manual, live: null }), null, 'nothing to do without an open reply box');
});

test('without_send_permission_the_reply_can_be_copied', () => {
  const s = snapshot();
  const html = view(s);
  assert.match(html, /data-action="reply-copy"[^>]*>(?:(?!<\/button>).)*Copy reply/);
  assert.match(html, /<button[^>]*type="button"[^>]*disabled[^>]*>(?:(?!<\/button>).)*Review &amp; send/, 'Review & send is shown greyed out');
  assert.match(html, /data-action="send-enable" data-cap="chat_send">Turn on sending</, 'one click turns sending on');
  s.connection.enabled.push('chat_send');
  const allowed = view(s);
  assert.doesNotMatch(allowed, /data-action="reply-copy"/);
  assert.match(allowed, /Review &amp; send/);
});

// ---------------------------------------------------------------- Reply Twin in the reading pane

const pillOf = html => html.match(/<details class="ws-menu ws-twin-menu"[^]*?<\/details>/)?.[0] || '';
const pillText = html => pillOf(html).match(/<summary[^>]*>[^]*?<span>([^<]*)<\/span>/)?.[1] || '';
const ruleRecord = (s, id) => s.records.find(r => r.kind === 'comm_rule' && r.id === id);

test('the reading pane shows the Reply Twin rule of the conversation as a pill with a small menu', () => {
  const s = withTwin(snapshot(), NOW);
  // Jordan's chat has its own rule: Auto-reply with the close-teammates playbook.
  const jordan = pillOf(view(s));
  assert.match(view(s), /<div class="ws-read-badges">[^]*?<details class="ws-menu ws-twin-menu" data-menu="twin-c-reply-1">/, 'in the header, beside the badges');
  assert.equal(pillText(jordan), 'Auto-reply · close-teammates');
  assert.match(jordan, /<summary class="ws-twin-pill ws-twin-auto"[^>]*aria-label="Reply Twin: Auto-reply · close-teammates"/);
  // One click never arms anything: the pill only opens the menu.
  assert.doesNotMatch(jordan.match(/<summary[^]*?<\/summary>/)[0], /data-action/);
  // The menu: Auto-reply (current), Auto-draft, Off, then the rule in Automations.
  assert.deepEqual([...jordan.matchAll(/data-action="twin-rule-mode" data-id="c-reply-1" data-mode="([a-z]+)"/g)].map(m => m[1]), ['auto', 'draft', 'off']);
  assert.match(jordan, /role="menuitemradio" aria-checked="true" data-action="twin-rule-mode" data-id="c-reply-1" data-mode="auto"/);
  assert.equal((jordan.match(/aria-checked="true"/g) || []).length, 1);
  assert.match(jordan, /data-action="automations-tab" data-tab="rules" data-rule="rule-dm-jordan"[^>]*>[^]*?<span>Open rule in Automations<\/span>/);
  // One menu for assistive tech: named by the panel, every control a menu item, a separator.
  assert.match(jordan, /<div class="ws-menu-panel" role="menu" aria-label="Reply Twin for this conversation">/);
  assert.match(jordan, /<div class="ws-menu-label" aria-hidden="true">Reply Twin for this conversation<\/div>/);
  assert.match(jordan, /<hr role="separator">/);
  assert.match(jordan, /<button type="button" class="ws-menu-item" role="menuitem" data-action="automations-tab" data-tab="rules"/);
  assert.equal((jordan.match(/<button /g) || []).length, (jordan.match(/role="menuitem(?:radio)?"/g) || []).length, 'no button outside the menu roles');
  // Autopilot paused: the pill says so, as the rule then only drafts.
  s.records.find(r => r.kind === 'twin_settings').data.armed = false;
  assert.equal(pillText(view(s)), 'Auto-reply (paused) · close-teammates');
  assert.match(pillOf(view(s)), /title="[^"]*auto-replies are paused in Automations[^"]*"/);
  // Priya's mail falls under the stakeholders' domain rule, which drafts.
  const mail = pillOf(view(s, { selectedMessage: 'm-reply-1' }));
  assert.equal(pillText(mail), 'Auto-draft · formal-stakeholders');
  assert.match(mail, /aria-checked="true" data-action="twin-rule-mode" data-id="m-reply-1" data-mode="draft"/);
  assert.match(mail, /data-action="automations-tab" data-tab="rules" data-rule="rule-mail-stakeholders"/);
  // A mail rule answers the sender's mail, not this thread alone: the menu says whose.
  assert.match(mail, /<div class="ws-menu-panel" role="menu" aria-label="Reply Twin for mail from Priya Natarajan">/);
  assert.match(mail, /<div class="ws-menu-label" aria-hidden="true">Reply Twin for mail from Priya Natarajan<\/div>/);
  // The group chat no rule names: Off, and Open rule goes to the Rules tab.
  const group = pillOf(view(s, { selectedMessage: 'c-reply-2' }));
  assert.equal(pillText(group), 'Twin off');
  assert.match(group, /<summary class="ws-twin-pill ws-twin-off"/);
  assert.match(group, /aria-checked="true" data-action="twin-rule-mode" data-id="c-reply-2" data-mode="off"/);
  assert.match(group, /data-action="automations-tab" data-tab="rules"(?! data-rule)/);
  // Digest, a rule set Off, the best-match playbook.
  ruleRecord(s, 'rule-dm-jordan').data.mode = 'digest';
  assert.equal(pillText(view(s)), 'Twin digest');
  assert.doesNotMatch(pillOf(view(s)), /aria-checked="true"/, 'Digest is not one of the menu’s modes');
  ruleRecord(s, 'rule-dm-jordan').data.mode = 'off';
  assert.equal(pillText(view(s)), 'Twin off');
  Object.assign(ruleRecord(s, 'rule-dm-jordan').data, { mode: 'draft', playbook: 'auto' });
  assert.equal(pillText(view(s)), 'Auto-draft');
  // Escaped like everything else.
  ruleRecord(s, 'rule-dm-jordan').data.playbook = '<img src=x onerror=alert(1)>';
  assert.doesNotMatch(pillOf(view(s)), /<img/);
  assert.match(pillOf(view(s)), /&lt;img src=x/);
  // Your own Outlook mail is not answered: no pill.
  assert.equal(pillOf(view(s, { lane: 'fyi', selectedMessage: 'm-thread-mine' })), '');
  assert.match(view(s, { lane: 'fyi', selectedMessage: 'm-thread-mine' }), /data-message-id="m-thread-mine"/);
});

test('Outlook mail to several people offers Reply all in the composer, as native would choose it', () => {
  const s = snapshot();
  const m = message(s, 'm-reply-1');
  const choice = html => html.match(/<select[^>]*data-action="inbox-reply-all"[^>]*>[^]*?<\/select>/)?.[0] || '';
  const mail = (state = {}) => view(s, { selectedMessage: 'm-reply-1', ...state });
  s.connection.enabled.push('mail_send', 'chat_send');
  // Only to you: nothing to choose.
  assert.equal(choice(mail()), '');
  // You and one other on Cc: Reply all, so the Cc is not dropped.
  m.data.cc = [{ emailAddress: { name: 'Kim Park', address: 'kim@example.org' } }];
  assert.match(choice(mail()), /<option value="all" selected>Reply all<\/option>/);
  assert.match(choice(mail()), /title="2 people are on To and Cc"/);
  // You and two others: Reply all, as native picks it for 2 to 8 people.
  m.data.to = [...m.data.to, { emailAddress: { name: 'Ann Lee', address: 'ann@example.org' } }];
  m.data.cc = [{ emailAddress: { name: 'Kim Park', address: 'kim@example.org' } }];
  const two = choice(mail());
  assert.match(two, /name="reply-all"[^>]*data-id="m-reply-1"|data-id="m-reply-1"[^>]*name="reply-all"/);
  assert.match(two, /<option value="all" selected>Reply all<\/option>/);
  assert.match(mail(), /<div class="ws-reply-head">[^]*?data-action="inbox-reply-all"/, 'in the composer’s head');
  // The choice made for this message is kept across redraws; one made for another is not.
  assert.match(choice(mail({ replyAllChoice: { id: 'm-reply-1', all: false } })), /<option value="sender" selected>Reply to sender<\/option>/);
  assert.match(choice(mail({ replyAllChoice: { id: 'm-reply-2', all: false } })), /<option value="all" selected>/);
  // Nine people: native answers the sender unless asked.
  m.data.cc = Array.from({ length: 8 }, (_, i) => ({ emailAddress: { address: `person${i}@example.org` } }));
  assert.match(choice(mail()), /<option value="sender" selected>/);
  assert.match(choice(mail({ replyAllChoice: { id: 'm-reply-1', all: true } })), /<option value="all" selected>/);
  // Teams chats have no such choice, nor does mail Connect may not send (the reply is copied).
  assert.equal(choice(view(s)), '');
  s.connection.enabled = s.connection.enabled.filter(c => c !== 'mail_send');
  assert.equal(choice(mail()), '');
});

test('your own Outlook mail is followed up: Draft with AI, no Reply all choice, sent to its To and Cc without you', () => {
  const s = snapshot();
  s.connection.enabled.push('mail_send');
  const m = message(s, 'm-thread-mine');
  m.data.to = [{ emailAddress: { name: 'Priya Natarajan', address: 'priya.n@example.test' } }];
  m.data.cc = [{ emailAddress: { name: 'Sam <Okafor>', address: 'sam.okafor@example.test' } }, { emailAddress: { name: 'Taylor Morgan', address: s.connection.email.toUpperCase() } }];
  const html = view(s, { lane: 'fyi', selectedMessage: 'm-thread-mine' });
  const head = html.match(/<div class="ws-reply-head">[^]*?<\/div>/)?.[0] || '';
  assert.match(head, />Your follow-up</);
  assert.match(head, /data-action="ai-draft-options"/);
  assert.doesNotMatch(html, /data-action="inbox-reply-all"/, 'who it goes to is fixed');
  assert.match(html, /placeholder="Write a follow-up…"/);
  assert.match(html, /<p class="ws-muted ws-hint">Goes to Priya Natarajan, Sam &lt;Okafor&gt;<\/p>/, 'escaped, never to you');
  // Without Send allowed there is nobody it goes to from here: no line.
  s.connection.enabled = s.connection.enabled.filter(c => c !== 'mail_send');
  assert.doesNotMatch(view(s, { lane: 'fyi', selectedMessage: 'm-thread-mine' }), />Goes to /);
  // A message someone sent you stays a reply.
  s.connection.enabled.push('mail_send');
  const inbound = view(s, { selectedMessage: 'm-reply-1' });
  assert.match(inbound, />Your reply</);
  assert.match(inbound, /placeholder="Write a reply…"/);
  assert.doesNotMatch(inbound, />Goes to /);
});

test('a draft your Reply Twin made says so, with its playbook and confidence', () => {
  const s = withTwin(snapshot(), NOW);
  s.records.push(aiDraftFor(s, 'c-reply-1', { options: { twin: true, ruleId: 'rule-dm-jordan', playbookUsed: 'close-teammates', confidence: 0.914 } }));
  const provenance = view(s).match(/<div class="ws-draft-provenance"[\s\S]*?<\/ul>/)?.[0] || '';
  assert.match(provenance, /<span>Drafted by your Reply Twin · close-teammates · 91%<\/span>/);
  assert.match(provenance, /data-action="ai-draft-context"/, 'the messages it read are listed as for any draft');
  // A draft kept from a held approval names no messages: no Context toggle.
  const held = withTwin(snapshot(), NOW);
  held.records.push(aiDraftFor(held, 'c-reply-1', { options: { twin: true, approvalId: 'ap-1', playbookUsed: '<b>x</b>', confidence: null }, provenance: { at: nowSec - 30 } }));
  const kept = view(held).match(/<div class="ws-draft-provenance"[\s\S]*?<div class="ws-reply-actions">/)?.[0] || '';
  assert.match(kept, /<span>Drafted by your Reply Twin · &lt;b&gt;x&lt;\/b&gt;<\/span>/, 'no confidence when there is none; every value escaped');
  assert.doesNotMatch(kept, /data-action="ai-draft-context"/);
  // A Draft with AI draft keeps its own line.
  const manual = snapshot();
  manual.records.push(aiDraftFor(manual, 'c-reply-1'));
  assert.match(view(manual), /Drafted with Claude Code · Sonnet 4\.5 · 3 s · from 2 messages/);
  assert.doesNotMatch(view(manual).match(/<div class="ws-draft-provenance"[\s\S]*?<\/ul>/)[0], /Reply Twin/);
});

test('the Draft with AI popover offers your voice only when a voice layer is on', () => {
  // Native says whether a draft would use the pack (`draftSkillReady`): a granted vault without
  // a Reply skill is `primaryAvailable` but not ready.
  assert.equal(contract('twin-skill-pack').draftSkillReady, true);
  assert.equal(replySkillReady(contract('twin-skill-pack')), true);
  for (const pack of [{ primaryAvailable: true, draftSkillReady: false }, { primaryAvailable: true }, {}, null, undefined]) assert.equal(replySkillReady(pack), false);
  // Shown: on by default, or as the user left it last time.
  assert.deepEqual(withSkillOption(defaultOptions('mail'), true), { ...defaultOptions('mail'), useVoice: true });
  assert.equal(withSkillOption({ ...defaultOptions('mail'), useVoice: false }, true).useVoice, false);
  // Not shown: the choice stays out of the popover and of the request.
  assert.deepEqual(withSkillOption({ ...defaultOptions('mail'), useVoice: false }, false), defaultOptions('mail'));
  // Status unread (`null`): a remembered "off" is still sent, so a failed read never turns the skill on.
  assert.deepEqual(withSkillOption({ ...defaultOptions('mail'), useVoice: false }, null), { ...defaultOptions('mail'), useVoice: false });
  for (const remembered of [true, undefined]) assert.deepEqual(withSkillOption({ ...defaultOptions('mail'), useVoice: remembered }, null), defaultOptions('mail'));
  assert.equal(readOptions('{"useVoice":false}', 'mail').useVoice, false, 'remembered with the other options');
  assert.equal('useVoice' in readOptions('{"useVoice":"yes"}', 'mail'), false);

  const s = snapshot();
  const pop = (options, skillShown) => view(s, { draftPopover: { key: 'chat:chat:chat-jordan', id: 'c-reply-1', options, skillShown, instructions: '', more: true } });
  const box = /<input(?=[^>]*id="draft-use-voice")[^>]*>/;
  const on = pop(withSkillOption(defaultOptions('chat'), true), true);
  assert.match(on, /<input(?=[^>]*id="draft-use-voice")(?=[^>]*name="useVoice")(?=[^>]*data-action="ai-draft-voice")(?=[^>]*\bchecked\b)[^>]*>/);
  assert.match(on, /Use my voice/);
  assert.doesNotMatch(pop({ ...defaultOptions('chat'), useVoice: false }, true).match(box)[0], /\bchecked\b/);
  assert.doesNotMatch(pop(defaultOptions('chat'), false), box, 'no skill pack, no box');
  assert.doesNotMatch(pop({ ...defaultOptions('chat'), useVoice: false }, false), box, 'a remembered "off" sent after a failed read shows no box');

  // The request carries the box only when it was shown.
  const m = message(s, 'c-reply-1');
  assert.equal(draftRequest(m, withSkillOption(defaultOptions('chat'), true)).useVoice, true);
  assert.equal(draftRequest(m, { ...defaultOptions('chat'), useVoice: false }).useVoice, false);
  assert.equal('useVoice' in draftRequest(m, defaultOptions('chat')), false);
  assert.equal('useVoice' in draftRequest(m, { ...defaultOptions('chat'), useVoice: 'yes' }), false);
});

test('a draft written with your Reply skill says so and lists the files it drew on as plain text', () => {
  const provenanceOf = options => {
    const s = snapshot();
    s.records.push(aiDraftFor(s, 'c-reply-1', { options }));
    return view(s).match(/<div class="ws-draft-provenance"[\s\S]*?<ul id="draft-context"/)?.[0] || '';
  };
  const made = provenanceOf(contract('draft-ai-skill').data.options);
  // The playbook, then which Claude wrote it, as on any draft.
  assert.match(made, /<span>Drafted with your Reply skill · formal-stakeholders · Claude Code · Sonnet 4\.5<\/span>/);
  assert.equal((made.match(/class="ws-draft-source"/g) || []).length, 1, 'one provenance line');
  const chips = [...made.matchAll(/<li class="ws-chip">([^<]*)<\/li>/g)].map(x => x[1]);
  assert.deepEqual(chips, ['Reply skill (folder) · formal-stakeholders', 'Reply skill (folder) · close-teammates']);
  assert.match(made, /<ul class="ws-chips ws-draft-cites" aria-label="Files your Reply skill drew on">/);
  assert.doesNotMatch(made, /<a\b/, 'a citation is never a link');

  const hostile = provenanceOf({ skill: true, playbookUsed: '<b>x</b>', citations: ['<img src=x onerror=alert(1)>.md', 7, 'SKILL.md'] });
  assert.match(hostile, /<span>Drafted with your Reply skill · &lt;b&gt;x&lt;\/b&gt; · Claude Code · Sonnet 4\.5<\/span>/);
  assert.match(hostile, /<li class="ws-chip">&lt;img src=x onerror=alert\(1\)&gt;\.md<\/li><li class="ws-chip">SKILL\.md<\/li><\/ul>/);
  assert.doesNotMatch(hostile, /<img|<b>/);

  const bare = provenanceOf({ skill: true });
  assert.match(bare, /<span>Drafted with your Reply skill · Claude Code · Sonnet 4\.5<\/span>/);
  assert.doesNotMatch(bare, /ws-draft-cites/, 'no files, no list');
  // Without the skill the line reads as before.
  const plain = provenanceOf(contract('draft-ai-chat').data.options);
  assert.match(plain, /Drafted with Claude Code · Sonnet 4\.5/);
  assert.doesNotMatch(plain, /Reply skill|ws-draft-cites/);
});


// ---------------------------------------------------------------- voice layers (slice 2a)

const voiceDraft = (data = {}) => {
  const v = contract('draft-ai-voice').data;
  const s = snapshot();
  s.records.push(aiDraftFor(s, 'c-reply-1', { options: v.options, riskFlags: v.riskFlags, provenance: { ...v.provenance }, ...data }));
  return s;
};
const provenanceHtml = (s, state = {}) => view(s, state).match(/<div class="ws-draft-provenance"[\s\S]*?<div class="ws-reply-actions">/)?.[0] || view(s, state);

test('use_voice_label_and_alias', () => {
  const s = snapshot();
  const m = message(s, 'c-reply-1');
  const pop = options => view(s, { draftPopover: { key: 'chat:chat:chat-jordan', id: 'c-reply-1', options, skillShown: true, instructions: '', more: true } });
  const html = pop({ ...defaultOptions('chat'), useVoice: true });
  assert.match(html, /<input(?=[^>]*name="useVoice")(?=[^>]*id="draft-use-voice")[^>]*>/);
  assert.match(html, /Use my voice/);
  assert.doesNotMatch(html, /Reply skill &amp; voice/);
  // The request names the field useVoice; a remembered useSkill is read as its alias.
  assert.equal(draftRequest(m, { ...defaultOptions('chat'), useVoice: false }).useVoice, false);
  assert.equal('useSkill' in draftRequest(m, { ...defaultOptions('chat'), useVoice: true }), false);
  assert.equal(readOptions('{"useSkill":false}', 'chat').useVoice, false);
  assert.equal(draftRequest(m, readOptions('{"useSkill":false}', 'chat')).useVoice, false);
  assert.equal(readOptions('{"useVoice":true,"useSkill":false}', 'chat').useVoice, true, 'the new name wins');
});

test('checkbox_hidden_when_no_layer_on', () => {
  const layer = on => ({ key: 'source', name: 'L', on });
  assert.equal(anyVoiceLayerOn([layer(false), layer(true)]), true);
  assert.equal(anyVoiceLayerOn([layer(false)]), false);
  assert.equal(anyVoiceLayerOn([]), false);
  assert.equal(anyVoiceLayerOn(null), null, 'not read yet');
  // Connect defaults is always on and gives no voice: it never counts.
  const real = JSON.parse(readFileSync(new URL('./fixtures/contract/voice-layers.json', import.meta.url), 'utf8')).layers;
  assert.equal(anyVoiceLayerOn(real), true);
  assert.equal(anyVoiceLayerOn(real.map(l => (l.key === 'defaults' ? l : { ...l, on: false }))), false);
  const s = snapshot();
  const pop = shown => view(s, { draftPopover: { key: 'chat:chat:chat-jordan', id: 'c-reply-1', options: defaultOptions('chat'), skillShown: shown, instructions: '', more: true } });
  assert.doesNotMatch(pop(false), /id="draft-use-voice"/);
  assert.match(pop(true), /id="draft-use-voice"/);
});

test('voice_line_and_context_list', () => {
  const html = provenanceHtml(voiceDraft(), { drafts: { 'chat:chat:chat-jordan': { contextOpen: true } } });
  assert.match(html, /<span class="ws-draft-voice-line">Voice: Knowledge · Reply skill \(folder\) · Your messages<\/span>/);
  const list = (html.match(/<ul id="draft-voice-context"[\s\S]*?<\/ul>/)?.[0] || '').replace(/<\/?(strong|li)>/g, ' ');
  assert.match(list, /1\. Knowledge[^<]*style, rules:1, facts:1, never:2[^<]*12 ms/);
  assert.match(list, /3\. Projects[^<]*skipped: error/);
  assert.match(list, /Playbook[^<]*formal-stakeholders/);
  assert.match(list, /Examples[^<]*1/);
  assert.match(list, /Facts[^<]*Q3 limits/);
  assert.match(list, /Cleaned[^<]*em-dash/);
  assert.match(list, /Flagged[^<]*Kindly/);
  assert.doesNotMatch(list, /Cut:/, 'nothing cut, no line');
  const cut = voiceDraft({ provenance: { ...contract('draft-ai-voice').data.provenance, voice: { ...contract('draft-ai-voice').data.provenance.voice, cut: [{ layer: 'Knowledge', parts: ['facts'] }] } } });
  assert.match(provenanceHtml(cut).replace(/<\/?strong>/g, ' '), /Cut[^<]*Knowledge \(facts\)/);
  // No voice record, no voice line.
  assert.doesNotMatch(provenanceHtml((() => { const s = snapshot(); s.records.push(aiDraftFor(s, 'c-reply-1')); return s; })()), /Voice:|draft-voice-context/);
  // Names are text, never markup.
  const hostile = contract('draft-ai-voice').data.provenance;
  const bad = voiceDraft({ provenance: { ...hostile, voice: { ...hostile.voice, layers: [{ name: '<img src=x>', plugin: null, rank: 1, parts: ['style'], ms: 1 }], facts: [{ title: '<b>t</b>', plugin: 'k' }] } } });
  assert.doesNotMatch(provenanceHtml(bad), /<img|<b>/);
});

test('show_original_toggles_text', () => {
  const s = voiceDraft();
  const closed = provenanceHtml(s);
  assert.match(closed, /data-action="ai-draft-original"[^>]*aria-expanded="false"[^>]*aria-controls="draft-original"/);
  assert.match(closed, /<[a-z]+ id="draft-original"[^>]*hidden/);
  const open = provenanceHtml(s, { drafts: { 'chat:chat:chat-jordan': { showOriginal: true } } });
  assert.match(open, /data-action="ai-draft-original"[^>]*aria-expanded="true"/);
  assert.doesNotMatch(open, /<[a-z]+ id="draft-original"[^>]*hidden/);
  assert.match(open, /Kindly note the Q3 limit — 500 rpm\./);
  // Only a draft that kept an original offers it.
  const none = voiceDraft({ options: { ...contract('draft-ai-voice').data.options, original: undefined } });
  assert.doesNotMatch(provenanceHtml(none), /ai-draft-original/);
});

test('phrase_flag_line', () => {
  assert.match(provenanceHtml(voiceDraft()), /Contains a phrase you never use: Kindly/);
  assert.match(provenanceHtml(voiceDraft({ riskFlags: ['never_phrase:<b>x</b>'] })), /never use: &lt;b&gt;x&lt;\/b&gt;/);
  assert.doesNotMatch(provenanceHtml(voiceDraft({ riskFlags: [] })), /never use/);
});

test('chips_render_both_citation_shapes', () => {
  const chipsOf = citations => {
    const s = snapshot();
    s.records.push(aiDraftFor(s, 'c-reply-1', { options: { skill: true, citations } }));
    return [...(view(s).match(/<div class="ws-draft-provenance"[\s\S]*?<\/ul>/)?.[0] || '').matchAll(/<li class="ws-chip">([^<]*)<\/li>/g)].map(x => x[1]);
  };
  assert.deepEqual(chipsOf(['playbooks/a.md', 'SKILL.md']), ['playbooks/a.md', 'SKILL.md']);
  assert.deepEqual(chipsOf(contract('draft-ai-voice').data.options.citations), ['Knowledge · Q3 limits', 'Reply skill (folder) · formal-stakeholders']);
  assert.deepEqual(chipsOf(['old.md', { source: 'Knowledge', title: '<i>x</i>' }, { title: 'only title' }, { source: 'S' }, 7]), ['old.md', 'Knowledge · &lt;i&gt;x&lt;/i&gt;', 'only title', 'S']);
});

// ---------------------------------------------------------------- Today

test('today_draft_reply_opens_inbox_and_starts_draft', () => {
  const s = snapshot();
  const ctx = ai => ({ state: { ai }, auth: {}, hidden: new Set(), banners: '' });
  const html = today(s, ctx({ status: 'ready', ...aiStatus('both') }));
  const actions = [...html.matchAll(/data-action="draft-reply"[^>]*>/g)].map(m => m[0]);
  assert.equal(actions.length, 5, 'one Draft reply per attention row');
  assert.ok(actions.some(a => /data-id="c-reply-1"/.test(a) && /data-key="chat:chat:chat-jordan"/.test(a)), actions.join('\n'));
  assert.ok(actions.some(a => /data-id="m-reply-1"/.test(a) && /data-key="m-reply-1"/.test(a)));
  assert.match(html, /data-action="draft-reply"[^>]*aria-label="Draft reply to Jordan Lee"/, 'the accessible name contains the visible label');
  assert.equal((today(s, ctx({ status: 'ready', ...aiStatus('none') })).match(/data-action="draft-reply"/g) || []).length, 0, 'not offered when no Claude is ready');
  // Your own Outlook message is offered a follow-up, named as one.
  message(s, 'm-reply-1').data.isMine = true;
  assert.match(today(s, ctx({ status: 'ready', ...aiStatus('both') })), /data-action="draft-reply" data-id="m-reply-1"[^>]*aria-label="Draft a follow-up"/);
  message(s, 'm-reply-1').data.isMine = false;

  const remembered = readOptions('{"intent":"propose_times","tone":"friendly","length":"short","includeFreeTimes":true}', 'chat');
  assert.deepEqual(draftRequest(message(s, 'c-reply-1'), remembered), { sourceId: 'c-reply-1', intent: 'propose_times', tone: 'friendly', length: 'short', includeFreeTimes: true });
  assert.deepEqual(draftRequest(message(s, 'm-reply-1'), defaultOptions('mail'), '  Mention Friday '), { sourceId: 'm-reply-1', intent: 'reply', tone: 'neutral', length: 'medium', includeFreeTimes: false, instructions: 'Mention Friday' });
});
