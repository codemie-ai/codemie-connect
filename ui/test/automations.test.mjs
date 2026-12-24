// Automations (DESIGN 6.6): the list, the editor, the templates, the Run log and Today's
// Automation results card. Automations and runs come from the Rust contract fixtures.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  automationResultsCard,
  automations, automationEditor, draftFromAutomation, editorDraft, toAutomation, fieldForError, runLog, outputText,
  triggerSummary, newAutomationDraft, duplicateDraft, nextRunLabel, deliveriesSentence, errorTarget, needsSenders, TEMPLATES, AUTOMATIONS_DOCK,
  AUTOMATION_TABS, WORKFLOW_TEMPLATES, hubTab, ruleToSave, ruleForm, ruleDraft, ruleForTarget, conversationRuleSave, namedChats, CHECKS_MAX,
  newEditorState, templateDraft, withOutcomeAdded, withSectionAdded, withSectionMoved, withStageMoved, runsClaude, summaryHtml, fieldShown, editorLayout, problemStep,
  stepTitle, selectedStep, automationEditorParts, placeProblems, coreProblem, editorFooterStatus, sendingSetting, fieldErrorHtml, replyPreview } from '../workspace/view-automations.js';
import { draftProblems } from '../workspace/automation-problems.js';
import { escapeHtml as e } from '../workspace/store.js';
import { channelCatalog, overCapChannels, resolveChannels } from '../workspace/channel-picker.js';
import { createAutomationsController } from '../workspace/automations-controller.js';
import { activateTab, moveTab, normalizeDock, visibleTabs } from '../workspace/dock-model.js';
import { draftError } from '../workspace/draft-state.js';
import { today, WIDGETS, WIDGET_IDS } from '../workspace/view-today.js';
import { inbox } from '../workspace/view-inbox.js';
import { decisions, INLINE_AI_JOBS } from '../workspace/selectors.js';
import { buildSnapshot, aiStatus, withAutomations, automationContract, withTwin, twinContract, withClientFlow } from './fixtures/workspace-fixture.mjs';

const NOW = Date.now();
const nowSec = Math.floor(NOW / 1000);
const AI = { status: 'ready', ...aiStatus('both') };
const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));
const snapshot = () => withAutomations(buildSnapshot(NOW, { photo: false, zone: 'Europe/Kyiv' }), NOW);
const page = (s, ui = {}) => automations(s, { state: { ai: AI, automations: { tab: 'automations', runs: {}, ...ui } }, banners: '' });
const record = (s, kind, id) => s.records.find(r => r.kind === kind && r.id === id);
const count = (html, pattern) => (html.match(pattern) || []).length;
/** The first control tag whose attributes match `attrs` (a regex source), in any attribute order around it. */
const tagWith = (html, attrs) => html.match(new RegExp(`<(?:input|select|button|textarea|a)\\b[^>]*${attrs}[^>]*>`))?.[0] || '';
const unescape = text => text.replace(/&#39;/g, "'").replace(/&quot;/g, '"').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
/** The Checks section's `<input>` toggle for `{plugin, id}` (`auto-check`'s JSON-encoded value). */
function checkToggle(html, plugin, id) {
  const value = e(JSON.stringify({ plugin, id }));
  const at = html.indexOf(`value="${value}"`);
  if (at < 0) return '';
  return html.slice(html.lastIndexOf('<input', at), html.indexOf('>', at) + 1);
}
/** The values the editor's one write action ("Reply or post") offers. */
function writeActions(html) {
  const body = html.match(/<select[^>]*name="auto-reply"[^>]*>([^]*?)<\/select>/)?.[1] || '';
  return [...body.matchAll(/<option value="([^"]*)"/g)].map(m => m[1]);
}
/** A FormData for the editor, as the browser builds it from the rendered form. */
function form(fields) {
  const f = new FormData();
  for (const [k, v] of Object.entries(fields)) for (const x of [].concat(v)) f.append(k, String(x));
  return f;
}

// ---------------------------------------------------------------- the list

test('automations_list_shows_trigger_summary_last_run_and_cost', () => {
  const s = snapshot();
  const html = page(s);
  // Both automations, each with its switch, a human trigger and the latest run.
  assert.match(tagWith(html, 'data-action="automation-toggle"[^>]*data-id="auto-brief"'), /\bchecked\b/);
  assert.match(html, /Weekdays at 08:45/);
  assert.match(unescape(html), /When mail arrives from @epam\.com or ann@example\.org about “budget”/);
  // Morning brief's latest run failed 5 minutes ago; Ann's drafted a reply with a cost estimate.
  // Rows are sorted by name: "Draft replies to Ann", then "Morning brief".
  const row = id => html.slice(html.indexOf(`data-automation="${id}"`)).split('role="listitem"')[0];
  const brief = row('auto-brief');
  assert.match(brief, /ws-badge-error[^>]*>Failed/);
  assert.match(brief, /5 min ago/);
  const reply = row('auto-reply');
  assert.match(reply, /ws-badge-success[^>]*>Done/);
  assert.match(reply, /20 min ago/);
  assert.match(reply, /≈ \$0\.01/, 'a subscription run shows Claude Code’s estimate');
  // Run now, and Edit, Duplicate and Delete in the ⋯ menu, for each automation.
  for (const action of ['automation-run', 'automation-edit', 'automation-duplicate', 'automation-delete']) {
    assert.ok(tagWith(html, `data-action="${action}"[^>]*data-id="auto-brief"`), action);
  }
  // One that picks an outcome for an email has nothing to decide on by hand: Run now is off and says so.
  const mail = JSON.parse(JSON.stringify(s));
  record(mail, 'automation', 'auto-reply').data.outcomes = [{ id: 'approve', name: 'Approve', when: 'x', replyInstruction: 'y', sendMode: 'ask_approval' }];
  const runMail = tagWith(page(mail), 'data-action="automation-run"[^>]*data-id="auto-reply"');
  assert.match(runMail, /\bdisabled\b/);
  assert.match(runMail, /title="It runs when an email arrives\. To try it, open it and test it on a recent one\."/);
  assert.doesNotMatch(tagWith(html, 'data-action="automation-run"[^>]*data-id="auto-reply"'), /\bdisabled\b/);
  // Workflows is one of the hub's six tabs, in one section (old `#/automations/automations` opens it).
  assert.match(html, /data-action="dock-tab" data-page="automations" data-tab="auto-list" aria-selected="true"[^>]*>[^]*?<span>Workflows<\/span><span class="ws-tab-count">2<\/span><\/button>/, 'with the number of workflows');
  assert.match(html, /data-tab="auto-runs" aria-selected="false"/);
  assert.match(html, /data-tab="auto-catchup" aria-selected="false"/);

  // A run in progress replaces the last run and Run now waits.
  s.jobs.push({ id: 'job-a', kind: 'automation_run', state: 'running', workspaceId: 'personal', connectionId: null, dueAt: nowSec, payload: { automationId: 'auto-brief', startedAt: nowSec - 4 }, policy: {} });
  const running = page(s);
  assert.match(running, /ws-badge-info[^>]*>Running/);
  assert.match(tagWith(running, 'data-action="automation-run"[^>]*data-id="auto-brief"'), /\bdisabled\b/);

  // Names and senders are the user's text: always escaped.
  record(s, 'automation', 'auto-reply').data.name = '<img src=x onerror=alert(1)>';
  assert.doesNotMatch(page(s), /<img src=x/);

  // Without workflows: an empty state above the seven starter templates.
  const empty = buildSnapshot(NOW, { photo: false });
  const none = page(empty);
  assert.match(none, /No workflows yet/);
  assert.doesNotMatch(none, /ws-tab-count/, 'no count without workflows or approvals');
  assert.match(none, /Start from a template/);
  assert.equal(count(none, /data-action="automation-template"/g), 10);
  // New workflow / report is the heading's one primary action.
  assert.equal(count(none, /data-action="automation-new"/g), 1);
  assert.match(tagWith(none, 'data-action="automation-new"'), /ws-btn-primary/);
});

test('schedule rows say when they run next, in the workspace zone', () => {
  // Tuesday 17 November 2026, 10:00 UTC.
  const now = Date.parse('2026-11-17T10:00:00Z');
  const at = (days, time) => nextRunLabel({ trigger: { kind: 'schedule', days, time } }, 'UTC', now);
  assert.equal(at([1, 2, 3, 4, 5], '08:45'), 'Tomorrow 08:45');
  assert.equal(at([1, 2, 3, 4, 5], '17:30'), 'Today 17:30');
  assert.equal(at([5], '16:00'), 'Fri 16:00');
  assert.equal(at([2], '09:00'), 'Tue 09:00');
  // 20:00 UTC on Tuesday is 05:00 on Wednesday in Tokyo.
  const late = Date.parse('2026-11-17T20:00:00Z');
  assert.equal(nextRunLabel({ trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '08:45' } }, 'UTC', late), 'Tomorrow 08:45');
  assert.equal(nextRunLabel({ trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '08:45' } }, 'Asia/Tokyo', late), 'Today 08:45');
  assert.equal(nextRunLabel({ trigger: { kind: 'event', event: 'critical' } }, 'UTC', now), '');
  const s = snapshot();
  assert.match(page(s), /Next: (Today|Tomorrow|Mon|Tue|Wed|Thu|Fri) 08:45/);
  record(s, 'automation', 'auto-brief').data.enabled = false;
  assert.doesNotMatch(page(s), /Next:/, 'an automation that is off never runs next');
});

test('trigger summaries read like sentences', () => {
  const at = (days, time = '08:45') => triggerSummary({ trigger: { kind: 'schedule', days, time } });
  assert.equal(at([1, 2, 3, 4, 5]), 'Weekdays at 08:45');
  assert.equal(at([5], '16:00'), 'Fridays at 16:00');
  assert.equal(at([6, 7]), 'Weekends at 08:45');
  assert.equal(at([7, 1, 2, 3, 4, 5, 6]), 'Every day at 08:45');
  assert.equal(at([1, 3, 5]), 'Mon, Wed and Fri at 08:45');
  const on = (event, senders = [], keywords = []) => triggerSummary({ trigger: { kind: 'event', event, senders, keywords } });
  assert.equal(on('mail_from', ['@epam.com']), 'When mail arrives from @epam.com');
  assert.equal(on('mail_from', ['a@x.org', 'b@x.org', 'c@x.org', 'd@x.org']), 'When mail arrives from a@x.org, b@x.org or 2 more');
  assert.equal(on('chat_from', ['Ann Lee']), 'When a Teams message arrives from Ann Lee');
  assert.equal(on('critical'), 'When a critical item arrives');
  assert.equal(on('meeting_ended', [], ['planning']), 'When a meeting about “planning” ends');
});

// ---------------------------------------------------------------- the editor

test('Teams sender fields ask for names, because Teams messages carry no address', () => {
  const ctx = { zone: 'Europe/Kyiv', ai: AI };
  const editor = ev => {
    const draft = draftFromAutomation({ ...TEMPLATES[0].automation, trigger: { kind: 'event', event: ev, senders: [], keywords: [] } });
    return unescape(automationEditor(draft, ctx));
  };
  const chat = editor('chat_from');
  assert.match(chat, /Names as Teams shows them/);
  assert.doesNotMatch(chat, /addresses/i);
  assert.doesNotMatch(chat, /ann@epam\.com/);
  const critical = editor('critical');
  assert.match(critical, /Addresses, domains or Teams names/);
  assert.match(critical, /Leave it empty for every critical item/);
  // The backend's sentence for an address in a Teams rule shows at the senders field.
  assert.equal(fieldForError('Teams messages carry names, not addresses. Enter the name as Teams shows it, for example Ann Lee.'), 'auto-senders');
  assert.equal(fieldForError('"x" is not an email address, a domain such as epam.com or a name as Teams shows it.'), 'auto-senders');
});

test('the vault and extra-folder settings show on every automation that neither replies nor posts', () => {
  const ctx = { zone: 'Europe/Kyiv', ai: AI };
  const base = draftFromAutomation({ ...TEMPLATES[0].automation, read: { ...TEMPLATES[0].automation.read, knowledgeVault: true, extraRefDirs: ['/work/notes'] } });
  const hiddenVault = /<div hidden>(?:(?!<\/div>)[^])*data-read="knowledgeVault"/;
  const vaultShown = html => !hiddenVault.test(html) && /data-read="knowledgeVault"/.test(html);
  const folderHint = /Also reads 1 reference folder/;
  // A report keeps its vault and its folders, even when it also posts.
  for (const reply of ['off', 'post']) {
    const report = unescape(automationEditor({ ...base, reply, postTarget: 'chat:19:team', deliver: { ...base.deliver, report: true } }, ctx));
    assert.ok(vaultShown(report), reply);
    assert.match(report, folderHint, reply);
  }
  // A post, or a reply to a message, reads the voice layers instead: both settings hide.
  const post = unescape(automationEditor({ ...base, reply: 'post', postTarget: 'chat:19:team', deliver: { ...base.deliver, report: false } }, ctx));
  assert.ok(!vaultShown(post));
  assert.doesNotMatch(post, folderHint);
  const event = draftFromAutomation(automationContract().automation.event.data);
  for (const reply of ['draft', 'reply']) {
    const html = unescape(automationEditor({ ...event, reply, read: { ...event.read, knowledgeVault: true }, extraRefDirs: ['/work/notes'], deliver: { ...event.deliver, report: false } }, ctx));
    assert.ok(!vaultShown(html), reply);
    assert.doesNotMatch(html, folderHint, reply);
    // Hidden, the boxes stay in the form, so what was saved is kept.
    assert.match(html, /<div hidden>(?:(?!<\/div>)[^])*value="knowledgeVault" checked data-read="knowledgeVault"/, reply);
    assert.match(html, /name="auto-ref-dir" value="\/work\/notes"/, reply);
  }
  // As native's writes_reply_or_post decides: an automation that neither replies nor posts reads
  // its folders, report or not. A post with no target posts nothing, and a reply or a reply draft
  // on a trigger that is not a message answers nothing.
  const plain = unescape(automationEditor({ ...base, reply: 'off', deliver: { ...base.deliver, report: false } }, ctx));
  assert.ok(vaultShown(plain), 'neither replies nor posts');
  assert.match(plain, folderHint);
  const untargeted = unescape(automationEditor({ ...base, reply: 'post', postTarget: '  ', deliver: { ...base.deliver, report: false } }, ctx));
  assert.ok(vaultShown(untargeted), 'a post with no target');
  for (const reply of ['draft', 'reply']) {
    const scheduled = unescape(automationEditor({ ...base, reply, deliver: { ...base.deliver, report: false } }, ctx));
    assert.ok(vaultShown(scheduled), `${reply} on a schedule`);
  }
});

test('editor_validates_and_hides_draft_reply_for_schedules', () => {
  const ctx = { zone: 'Europe/Kyiv', ai: AI };
  // A schedule: weekday chips, a time in the workspace zone, catch-up; no reply.
  const schedule = automationEditor(draftFromAutomation(TEMPLATES[0].automation), ctx);
  assert.equal(count(schedule, /data-day="\d"/g), 7);
  assert.equal(count(schedule, /data-day="\d"[^>]*checked/g), 5);
  assert.match(schedule, /id="auto-time"[^>]*value="08:45"/);
  assert.match(schedule, /Europe\/Kyiv/);
  assert.match(schedule, /id="auto-catchup"/);
  assert.deepEqual(writeActions(schedule), ['off', 'post'], 'no reply without a message; a post is still possible');
  assert.match(tagWith(schedule, 'data-deliver="today"'), /\bchecked\b/);
  // What it reads goes to the chosen provider, and each box says what it is.
  assert.match(tagWith(schedule, 'data-read="calendarToday"'), /\bchecked\b/);
  assert.match(schedule, /Claude Code \(Anthropic\)/);
  assert.match(schedule, /Your meetings today/);
  assert.match(schedule, /select[^>]*name="auto-profile"/);
  assert.match(schedule, /id="auto-cap"/);
  assert.match(schedule, /CodeMie/);
  assert.match(schedule, /data-auto-count[^>]*>\d+ \/ 4,000/);

  // Mail from someone with a reply draft: the triggering conversation is ticked and locked.
  const event = draftFromAutomation(automationContract().automation.event.data);
  const reply = automationEditor(event, ctx);
  assert.match(reply, /<select[^>]*name="auto-reply"[^>]*>[^]*?<option value="draft" selected>/);
  const locked = tagWith(reply, 'data-read="triggerConversation"');
  assert.match(locked, /\bchecked\b/);
  assert.match(locked, /\bdisabled\b/);
  assert.match(reply, /type="hidden" name="auto-read" value="triggerConversation"/);
  assert.match(reply, /A reply needs the message it answers/);
  assert.match(reply, /select[^>]*name="auto-event-message"/);
  assert.match(reply, /id="auto-senders"[^>]*value="@epam\.com, ann@example\.org"/);
  // An ended meeting has no reply: only a post is offered and nothing asks for a reply.
  const ended = { ...event, family: 'meeting', events: { ...event.events, meeting: 'meeting_ended' } };
  assert.deepEqual(writeActions(automationEditor(ended, ctx)), ['off', 'post']);
  assert.equal(toAutomation(ended).deliver.draftReply, false);

  // What is saved follows the trigger: a schedule never asks for a reply draft.
  const switched = editorDraft(form({
    'auto-id': 'auto-x', 'auto-enabled': 'true', 'auto-name': 'Wrap-up', 'auto-family': 'schedule', 'auto-day': [1, 5], 'auto-cadence': 'time', 'auto-time': '17:30',
    'auto-event-message': 'mail_from', 'auto-senders': 'ann@example.org', 'auto-read': ['triggerConversation', 'needsReply'],
    'auto-prompt': 'Wrap up.', 'auto-profile': '', 'auto-model': '', 'auto-cap': '', 'auto-deliver': ['today'], 'auto-reply': 'draft',
  }));
  assert.deepEqual(toAutomation(switched), {
    id: 'auto-x', name: 'Wrap-up', enabled: true,
    trigger: { kind: 'schedule', days: [1, 5], time: '17:30' },
    read: { ...READ_OFF, needsReply: true },
    prompt: 'Wrap up.', ai: { profile: null, model: null }, capUsd: null,
    deliver: DELIVER_TODAY, catchUp: false,
  });
  // A reply draft reads the triggering conversation even when its box was locked (not sent).
  const mail = toAutomation({ ...switched, family: 'message', read: { ...switched.read, triggerConversation: false }, cap: '0.5', profile: 'codemie:prod', model: 'claude-haiku-4-5' });
  assert.deepEqual(mail.trigger, { kind: 'event', event: 'mail_from', senders: ['ann@example.org'], keywords: [] });
  assert.equal(mail.read.triggerConversation, true);
  assert.equal(mail.deliver.draftReply, true);
  assert.equal(mail.capUsd, 0.5);
  assert.deepEqual(mail.ai, { profile: 'codemie:prod', model: 'claude-haiku-4-5' });
  assert.throws(() => toAutomation({ ...switched, cap: 'a lot' }), /Enter the cost cap in US dollars/);

  // The backend's sentence shows at the field it is about.
  assert.equal(fieldForError('Add at least one sender or domain for this trigger.'), 'auto-senders');
  assert.equal(fieldForError('"bob" is not an email address or a domain such as epam.com.'), 'auto-senders');
  assert.equal(fieldForError('Give the automation a name (up to 80 characters).'), 'auto-name');
  assert.equal(fieldForError('Write the instructions for the automation.'), 'auto-prompt');
  assert.equal(fieldForError('Choose at least one day for the schedule.'), 'auto-days');
  assert.equal(fieldForError('Enter the time as HH:MM, for example 08:45.'), 'auto-time');
  assert.equal(fieldForError('The cost cap must be between 0.01 and 100 US dollars.'), 'auto-cap');
  assert.equal(fieldForError('You can keep up to 50 automations. Delete one first.'), null);
  // Native names the field; a field the trigger doesn't show never holds an error.
  assert.deepEqual(errorTarget({ code: 'validation', field: 'senders', message: 'Use up to 50 senders.' }, event), { field: 'auto-senders', message: 'Use up to 50 senders.' });
  assert.equal(errorTarget({ code: 'validation', field: 'senders', message: 'Use up to 50 senders.' }, { ...event, family: 'schedule' }), null);
  assert.equal(errorTarget({ code: 'validation', field: 'time', message: 'Enter the time as HH:MM, for example 08:45.' }, event), null);
  assert.equal(errorTarget({ code: 'stale_view', message: 'Your inbox changed.' }, event), null);
  // The cap is off (and holds no error) when the run uses Claude Code.
  const nativeCap = { ...event, profile: 'claude', cap: '' };
  assert.equal(errorTarget({ code: 'validation', field: 'capUsd', message: 'The cost cap must be between 0.01 and 100 US dollars.' }, nativeCap, AI), null);
  assert.equal(errorTarget({ code: 'validation', field: 'capUsd', message: 'The cost cap must be between 0.01 and 100 US dollars.' }, { ...event, profile: 'codemie:prod' }, AI).field, 'auto-cap');
  assert.match(tagWith(automationEditor(nativeCap, ctx), 'id="auto-cap"'), /\bdisabled\b/);
  // A cap set earlier is kept while it is off: sent from a hidden field, shown greyed out.
  const keptCap = automationEditor({ ...nativeCap, cap: '0.5' }, ctx);
  assert.match(keptCap, /<input type="hidden" name="auto-cap" value="0\.5">/);
  assert.doesNotMatch(tagWith(keptCap, 'id="auto-cap"'), /name=/, 'the disabled input sends nothing itself');
  const kept = editorDraft(form({ 'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': 'a@b.co', 'auto-profile': 'claude', 'auto-cap': '0.5' }));
  assert.equal(kept.cap, '0.5');
  assert.equal(toAutomation(kept).capUsd, 0.5);
  // Switching to CodeMie in the editor shows the same cap, live again.
  assert.match(tagWith(automationEditor({ ...kept, profile: 'codemie:prod' }, ctx), 'id="auto-cap"'), /value="0\.5"/);
  assert.doesNotMatch(tagWith(automationEditor({ ...kept, profile: 'codemie:prod' }, ctx), 'id="auto-cap"'), /\bdisabled\b/);
  assert.doesNotMatch(tagWith(automationEditor({ ...event, profile: 'codemie:prod' }, ctx), 'id="auto-cap"'), /\bdisabled\b/);
  assert.ok(needsSenders(draftFromAutomation(TEMPLATES[1].automation)));
  assert.ok(!needsSenders(event));
  // An automation run never offers "Draft again".
  assert.notEqual(draftError({ id: 'r', state: 'failed', errorCode: 'conflict', payload: { automationId: 'a' } }, { kind: 'automation' }).action?.label, 'Draft again');
  const invalid = automationEditor({ ...event, senders: '' }, { ...ctx, error: { field: 'auto-senders', message: 'Add at least one sender or domain for this trigger.' } });
  assert.match(invalid, /id="auto-senders"[^>]*aria-invalid="true"/);
  assert.match(invalid, /class="ws-field-error"[^>]*>Add at least one sender or domain for this trigger\./);
});

test('profiles, models and the cap hint follow the chosen Claude', () => {
  const ctx = { zone: 'UTC', ai: AI };
  const base = newAutomationDraft();
  const html = automationEditor(base, ctx);
  assert.match(html, /<option value="" selected>Default · Claude Code<\/option>/);
  assert.match(html, /name="auto-model"[^>]*disabled/);
  assert.match(html, /<option value="" selected>Same as default \(Claude Code\)<\/option>/);
  const codemie = automationEditor({ ...base, profile: 'codemie:prod' }, ctx);
  assert.match(codemie, /<option value="claude-haiku-4-5"/);
  assert.match(codemie, /CodeMie · prod/);
  assert.match(codemie, /--max-budget-usd/);
  const native = automationEditor({ ...base, profile: 'claude' }, ctx);
  assert.match(native, /<option value="sonnet"/);
  assert.match(native, /ignores it/);
});

// ---------------------------------------------------------------- templates

test('template_prefills_editor', () => {
  // v1's templates stay (old links, the status smoke); the old Templates tab opens Workflows' six starters.
  assert.deepEqual(TEMPLATES.map(t => t.name), ['Morning brief', 'Draft replies to someone', 'End-of-day wrap-up', 'Weekly reflection']);
  assert.deepEqual(TEMPLATES.map(t => triggerSummary(t.automation)), ['Weekdays at 08:45', 'When mail arrives from the people you name', 'Weekdays at 17:30', 'Fridays at 16:00']);
  const cards = page(snapshot(), { tab: 'templates' });
  for (const t of WORKFLOW_TEMPLATES) assert.ok(tagWith(cards, `data-action="automation-template"[^>]*data-id="${t.id}"`), t.id);
  assert.match(cards, /Use template/);
  assert.equal(deliveriesSentence({ today: true, notify: true }), 'Delivers to Today and a notification.');
  assert.equal(deliveriesSentence({ report: true, today: true }), 'Delivers to a report and Today.');
  assert.equal(deliveriesSentence({ today: true, draftReply: true }), 'Delivers to Today and a reply draft.');
  assert.equal(deliveriesSentence({ today: true, notify: true, draftReply: true }), 'Delivers to Today, a notification and a reply draft.');

  const brief = draftFromAutomation(TEMPLATES[0].automation);
  const html = automationEditor(brief, { zone: 'UTC', ai: AI });
  assert.match(html, /id="auto-name"[^>]*value="Morning brief"/);
  assert.match(html, /name="auto-id" value=""/);
  assert.ok(brief.prompt.length > 40 && brief.prompt.length <= 4000);
  const saved = toAutomation(brief);
  assert.deepEqual(saved.trigger, { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '08:45' });
  assert.equal(saved.id, '');
  assert.equal(saved.deliver.today, true);
  assert.equal(saved.catchUp, true);

  // Draft replies to someone: mail from people you name, delivering a reply draft.
  const replies = automationEditor(draftFromAutomation(TEMPLATES[1].automation), { zone: 'UTC', ai: AI });
  assert.match(replies, /<select[^>]*name="auto-reply"[^>]*>[^]*?<option value="draft" selected>/);
  assert.match(replies, /id="auto-senders"[^>]*value=""/);
  assert.deepEqual(toAutomation(draftFromAutomation(TEMPLATES[3].automation)).trigger.days, [5]);

  // Duplicate: a copy that stays off until it is turned on.
  const copy = toAutomation(duplicateDraft(record(snapshot(), 'automation', 'auto-brief')));
  assert.equal(copy.id, '');
  assert.equal(copy.name, 'Copy of Morning brief');
  assert.equal(copy.enabled, false);
});

// ---------------------------------------------------------------- the Run log

test('run_log_expands_output_sources_and_error', () => {
  const s = snapshot();
  const { runsPage } = automationContract();
  const runs = [...runsPage.first.runs, ...runsPage.next.runs];
  const html = runLog(runs, { s, expanded: ['run-1', 'run-2'], ai: AI, next: runsPage.first.next });
  // Every run: when, which automation and trigger, status, duration and cost.
  assert.equal(count(html, /data-action="run-toggle"/g), 3);
  assert.match(html, /data-action="run-toggle" data-id="run-3" aria-expanded="false"/);
  assert.match(html, /data-action="run-toggle" data-id="run-1" aria-expanded="true"/);
  assert.match(html, /Draft replies to Ann/);
  assert.match(html, /Mail from Ann Lee/);
  assert.match(html, /3\.1 s/);
  assert.doesNotMatch(html, /Reply drafted for Ann/, 'a collapsed run hides its output');
  // The ok run: blocks (heading, bold, a web link by index), items with their sources.
  const ok = html.slice(html.indexOf('id="run-run-1"'));
  assert.match(ok, /2 replies owed/);
  assert.match(ok, /<h4[^>]*>Replies<\/h4>/);
  assert.match(ok, /<strong>Q3 budget<\/strong>/);
  assert.match(tagWith(ok, 'title="https://example\\.test/plan"'), /<button[^>]*data-action="run-link"[^>]*data-id="run-1"[^>]*data-link="0"/);
  // No address the app window could follow: a link is a button that opens through native.
  assert.doesNotMatch(html, /href=/);
  assert.match(ok, /Answer Ann about the Q3 budget[\s\S]*?data-action="open-message" data-id="m0"/);
  assert.match(ok, /Invented source/);
  assert.match(ok, /Send the roadmap/);
  assert.ok(tagWith(ok, 'data-action="run-copy"[^>]*data-id="run-1"'));
  // The failed run: Claude's sentence and its action, no output.
  const failed = html.slice(html.indexOf('id="run-run-2"'), html.indexOf('data-action="run-toggle" data-id="run-1"'));
  assert.match(failed, /Claude Code isn(’|'|&#39;)t signed in\./);
  assert.match(failed, /data-action="ai-copy-login"/);
  assert.doesNotMatch(failed, /data-action="run-copy"/);
  assert.match(html, /data-action="automation-runs-more"/);
  assert.doesNotMatch(runLog(runs, { s, ai: AI }), /automation-runs-more/);

  // A failure that is not Claude's says what the run needed.
  const signedOut = { ...runs[1], id: 'run-x', data: { ...runs[1].data, error: { class: null, code: 'needs_login', message: 'Sign in to Microsoft 365 in Settings. This automation reads your calendar or messages.' } } };
  const ms = runLog([signedOut], { s, expanded: ['run-x'], ai: AI });
  assert.match(ms, /Sign in to Microsoft 365 in Settings/);
  assert.match(ms, /data-tab="microsoft"/);

  // Rendered only from blocks: every text is escaped, only web links get an address, \n breaks.
  const hostile = { ...runs[2], id: 'run-h', data: { ...runs[2].data, output: { title: '<b>t</b>', summaryMarkdown: '<script>x</script>', items: [{ text: '<img src=x>' }], summaryBlocks: [
    { type: 'paragraph', inlines: [{ text: '<script>alert(1)</script>' }, { text: 'bad', href: 'javascript:alert(1)' }, { text: 'one\ntwo' }] },
  ] } } };
  const safe = runLog([hostile], { s, expanded: ['run-h'], ai: AI });
  assert.doesNotMatch(safe, /<script|<img src=x|<b>t|javascript:/);

  // A run whose post went out but a later step failed says what was not done.
  const posted = { ...runs[2], id: 'run-w', data: { ...runs[2].data, warning: 'The note was not staged in the knowledge vault: <denied>.' } };
  assert.match(runLog([posted], { s, expanded: ['run-w'], ai: AI }), /The note was not staged in the knowledge vault: &lt;denied&gt;\./);

  // What a run covered: its first run read the whole period; a later one only what is new, and
  // one with nothing new says Claude was not asked. A run about one message says neither.
  assert.match(ok, /First run: read its whole period/);
  const quiet = { ...runs[2], id: 'run-q', data: { ...runs[2].data, nothingNew: true, profile: null, model: null, costUsd: null,
    coverage: { from: 1795000480, to: 1795004080, sections: ['needsReply'], chats: [] },
    output: { title: 'Nothing new', summaryBlocks: [{ type: 'paragraph', inlines: [{ text: 'Nothing new since Wed 18 Nov 2026 11:28.' }] }], items: [] } } };
  const quietHtml = runLog([quiet], { s, expanded: ['run-q'], ai: AI });
  assert.match(quietHtml, /New since \w/);
  assert.match(quietHtml, /Claude was not asked: nothing new/);
  const aboutMail = runLog([runs[0]], { s, expanded: [runs[0].id], ai: AI });
  assert.doesNotMatch(aboutMail, /New since|First run/);
  assert.match(safe, /one<br>two/);
  assert.doesNotMatch(safe, /&lt;script&gt;x/, 'summaryMarkdown is never rendered');

  // Copy takes the Markdown and the items as text.
  assert.equal(outputText(runs.find(r => r.id === 'run-1')), '2 replies owed\n\n### Replies\n\n- Ann asked about the **Q3 budget** p\n- See [the plan](https://example.test/plan)\n\n- Answer Ann about the Q3 budget\n- Invented source');

  // The tab shows the filter and an empty state before the first run.
  const empty = page(buildSnapshot(NOW, { photo: false }), { tab: 'runs', runs: { items: [], next: null } });
  assert.match(empty, /No runs yet/);
  assert.match(page(s, { tab: 'runs', runs: { items: runs, next: null, filter: 'auto-brief' } }), /name="auto-runs-filter"[\s\S]*<option value="auto-brief" selected>/);
});

test('an outcome run shows its outcome, reason and the prepared reply in the Run log (AC5)', () => {
  const s = snapshot();
  const { runsPage } = automationContract();
  const base = runsPage.first.runs[0];
  const run = { ...base, id: 'run-o', data: { ...base.data, status: 'ok',
    outcomeId: 'approve', outcomeName: 'Approve', outcomeReason: 'Ann asks for 500, under the limit.',
    reply: 'Hi Ann,\n\nApproved <b>today</b> & booked.\n\nTaylor',
    output: { title: 'Approve', summaryBlocks: [{ type: 'paragraph', inlines: [{ text: 'Ann asks for 500, under the limit.' }] }], items: [] } } };
  const html = runLog([run], { s, expanded: ['run-o'], ai: AI });
  assert.match(html, /Approve/);
  assert.match(html, /Ann asks for 500, under the limit\./);
  assert.match(html, /Prepared reply/);
  assert.match(html, /Hi Ann,<br><br>Approved &lt;b&gt;today&lt;\/b&gt; &amp; booked\.<br><br>Taylor/);
  assert.doesNotMatch(html, /<b>today/);
  // No outcome chosen: no reply block.
  const none = { ...run, id: 'run-n', data: { ...run.data, outcomeId: null, outcomeName: null, reply: null } };
  assert.doesNotMatch(runLog([none], { s, expanded: ['run-n'], ai: AI }), /Prepared reply/);
});

test('a run with checks shows each check’s label, value, result and note in the Run log (DESIGN item 8)', () => {
  const s = snapshot();
  const run = contract('automation-run-outcome');
  const html = runLog([run], { s, expanded: [run.id], ai: AI });
  assert.match(html, /Checks<\/span>/);
  assert.match(html, /Check exists/);
  assert.match(html, /EPM-1 exists/);
  assert.match(html, />EPM-1</);
  assert.match(html, /Yes/);
  // A run with no checks: no Checks block.
  const none = { ...run, id: 'run-nc', data: { ...run.data, checks: [] } };
  assert.doesNotMatch(runLog([none], { s, expanded: ['run-nc'], ai: AI }), /Checks<\/span>/);
});

test('the Run log loads when it sits beside Automations', async () => {
  // The spec's ids, minimum and default widths, and the pin to Today (Workflows keeps v1's ids).
  assert.deepEqual(AUTOMATIONS_DOCK.initial, [['auto-catchup', 'auto-reports', 'auto-rules', 'auto-list', 'auto-studio', 'auto-runs']]);
  assert.deepEqual(Object.entries(AUTOMATIONS_DOCK.tabs).map(([id, t]) => [id, t.title, t.min, t.w, t.pin]), [
    ['auto-catchup', 'Approvals & Catch-up', 400, 900, undefined], ['auto-reports', 'Reports & Briefings', 420, 900, undefined],
    ['auto-rules', 'Communication Rules', 400, 900, undefined], ['auto-list', 'Workflows', 400, 900, 'automations'],
    ['auto-studio', 'Voice & Knowledge', 400, 900, undefined], ['auto-runs', 'Audit Log', 380, 700, undefined],
  ]);
  assert.equal(AUTOMATIONS_DOCK.tabs['auto-list'].pinTitle, WIDGETS.automations.title);
  // The Audit Log dragged to the right of Workflows: both are drawn, under the page's heading.
  const s = snapshot();
  const { runsPage } = automationContract();
  const beside = moveTab(activateTab(normalizeDock(AUTOMATIONS_DOCK, null), 'auto-list'), AUTOMATIONS_DOCK, 'auto-runs', { type: 'split', pane: 'p1', side: 'right' }).layout;
  assert.deepEqual(visibleTabs(beside), ['auto-list', 'auto-runs']);
  const ui = { tab: 'automations', runs: { items: runsPage.first.runs, next: null } };
  const html = automations(s, { state: { ai: AI, automations: ui }, banners: '', dock: { layouts: { automations: beside }, locked: false } });
  assert.match(html, /^<div class="ws-automations">\s*<header class="ws-page-heading">[^]*<h1>Automations<\/h1>[^]*<\/header>\s*<div class="ws-dock" data-page="automations">/);
  const [listAt, runsAt] = [html.indexOf('class="ws-card ws-auto-list"'), html.indexOf('name="auto-runs-filter"')];
  assert.ok(listAt > 0 && listAt < runsAt, 'the list, then the Run log');
  assert.match(html, /class="ws-dock-tab" role="tab" id="dock-automations-tab-auto-runs" data-action="dock-tab" data-page="automations" data-tab="auto-runs" aria-selected="true"/);
  // The controller reads the Run log because it is in view, though Automations was chosen last.
  let layout = normalizeDock(AUTOMATIONS_DOCK, null);
  const state = { route: 'automations', ai: AI, automations: { tab: 'automations', highlight: null, runs: { items: null, next: null, error: '', filter: '', expanded: [], loadingMore: false } } };
  const queries = [];
  const ctl = createAutomationsController({
    state, store: { query: async (op, data) => { queries.push([op, data]); return runsPage.first; } }, snap: () => s,
    mutate: async () => ({}), route: async () => {}, render: async () => {}, openModal: () => null, confirmModal: () => {}, toast: () => {},
    ensureClaudeChoice: async () => null, writeText: async () => {},
    dock: { visible: () => visibleTabs(layout) },
  });
  assert.equal(ctl.runLogOpen(), false, 'hidden behind the list');
  layout = beside;
  assert.equal(ctl.runLogOpen(), true);
  await ctl.follow(['auto-runs']);
  assert.deepEqual(queries.map(([op]) => op), ['automation_runs']);
  assert.deepEqual(state.automations.runs.items.map(r => r.id), runsPage.first.runs.map(r => r.id));
  assert.equal(state.automations.tab, 'runs', 'the hash names the tab brought into view');
  // Out of view again: the tab in view is the one the hash names.
  layout = normalizeDock(AUTOMATIONS_DOCK, null);
  await ctl.follow();
  assert.equal(state.automations.tab, 'catchup');
  assert.deepEqual(queries.map(([op]) => op), ['automation_runs', 'twin_digest'], 'the catch-up in view is read once');
});

// ---------------------------------------------------------------- Today

test('today_automation_card_shows_latest_results_with_sources', () => {
  assert.equal(WIDGETS.automations.title, 'Automation results');
  assert.equal(WIDGETS.automations.width, 6);
  assert.ok(WIDGET_IDS.includes('automations'));
  const s = snapshot();
  s.workspaces[0].layout = ['automations'];
  const html = today(s, { state: { ai: AI }, auth: {}, hidden: new Set(), banners: '' });
  const cardHtml = html.slice(html.indexOf('ws-auto-card'));
  assert.match(cardHtml, /Automation results/);
  // Morning brief's latest run failed, so its latest result on Today is the earlier one.
  assert.match(cardHtml, /2 replies owed/);
  assert.match(cardHtml, /Reply drafted for Ann/);
  // Newest first: Morning brief's failure 5 minutes ago, then Ann's reply 20 minutes ago.
  assert.ok(cardHtml.indexOf('2 replies owed') < cardHtml.indexOf('Reply drafted for Ann'), 'newest first');
  assert.match(cardHtml, /Answer Ann about the Q3 budget[\s\S]*?data-action="open-message" data-id="m0"/);
  assert.ok(tagWith(cardHtml, 'data-action="automation-open-run"[^>]*data-id="run-1"'));
  assert.ok(tagWith(cardHtml, 'data-action="automation-open-run"[^>]*data-id="run-3"'));
  // Its latest run failed after that result: one line says so, with what to do.
  const brief = cardHtml.slice(cardHtml.indexOf('Morning brief'), cardHtml.indexOf('Draft replies to Ann'));
  assert.match(brief, /Latest run failed 5 min ago:<\/strong> Claude Code isn(’|'|&#39;)t signed in\./);
  assert.ok(tagWith(brief, 'data-action="ai-copy-login"'));
  // Its own Open run opens the failed run; the result's opens the run that produced it.
  const line = brief.slice(brief.indexOf('ws-auto-problem'), brief.indexOf('2 replies owed'));
  assert.ok(tagWith(line, 'data-action="automation-open-run"[^>]*data-id="run-2"'), 'the failure has its own Open run');
  assert.ok(tagWith(brief.slice(brief.indexOf('2 replies owed')), 'data-action="automation-open-run"[^>]*data-id="run-1"'));
  assert.ok(brief.indexOf('Latest run failed') < brief.indexOf('2 replies owed'), 'the failure is above the older result');
  assert.doesNotMatch(cardHtml.slice(cardHtml.indexOf('Draft replies to Ann')), /Latest run/, 'Ann’s latest run is fine');
  // "Only failures": the automation whose latest run failed stays, Ann's goes.
  s.workspaces[0].today = { active: 'Mine', items: [{ id: 'automations', x: 0, y: 0, w: 6, h: 5 }], options: { automations: { failures: true } } };
  const failures = today(s, { state: { ai: AI }, auth: {}, hidden: new Set(), banners: '' });
  assert.match(failures, /Morning brief[\s\S]*Latest run failed 5 min ago/);
  assert.doesNotMatch(failures, /Draft replies to Ann/);
  s.workspaces[0].today = {};
  // With no result on Today yet, the failure alone keeps the automation on the card.
  const failedOnly = snapshot();
  failedOnly.workspaces[0].layout = ['automations'];
  failedOnly.records = failedOnly.records.filter(r => r.id !== 'run-1');
  const alone = today(failedOnly, { state: { ai: AI }, auth: {}, hidden: new Set(), banners: '' });
  assert.match(alone, /Morning brief[\s\S]*Latest run failed 5 min ago/);
  assert.ok(tagWith(alone, 'data-action="automation-open-run"[^>]*data-id="run-2"'));
  const aloneBrief = alone.slice(alone.indexOf('Morning brief'), alone.indexOf('Draft replies to Ann'));
  assert.equal(count(aloneBrief, /data-action="automation-open-run"/g), 1, 'one Open run for the failure alone');
  // A run whose automation is gone is not shown.
  s.records = s.records.filter(r => !(r.kind === 'automation' && r.id === 'auto-reply'));
  assert.doesNotMatch(today(s, { state: { ai: AI }, auth: {}, hidden: new Set(), banners: '' }), /Reply drafted for Ann/);
  // Nothing yet: the card says where results come from.
  const fresh = buildSnapshot(NOW, { photo: false });
  fresh.workspaces[0].layout = ['automations'];
  const empty = today(fresh, { state: { ai: AI }, auth: {}, hidden: new Set(), banners: '' });
  assert.ok(tagWith(empty, 'data-action="route"[^>]*data-route="automations"'));
});

test('Today’s Automation results card leads with the replies held for you and the reports sent to Today', () => {
  const view = s => today(s, { state: { ai: AI }, auth: {}, hidden: new Set(), banners: '' });
  const s = withTwin(snapshot(), NOW);
  s.workspaces[0].layout = ['automations'];
  const html = view(s);
  const cardHtml = html.slice(html.indexOf('ws-auto-card'));
  // The held replies, with the way to them: Approvals & Catch-up.
  const held = cardHtml.match(/<div class="ws-auto-held"[^]*?<\/div>/)?.[0] || '';
  assert.match(held, /2 replies held for your approval/);
  assert.ok(tagWith(held, 'data-action="automations-tab"[^>]*data-tab="catchup"'), 'Open approvals opens Approvals & Catch-up');
  assert.match(held, /<span>Open approvals<\/span>/);
  // The two reports on Today, one line each, newest first, each opening itself in Reports.
  const pinned = cardHtml.match(/<ul class="ws-auto-pinned"[^]*?<\/ul>/)?.[0] || '';
  const daily = pinned.indexOf('09:00 Daily Plan &amp; Prep');
  assert.ok(daily >= 0 && daily < pinned.indexOf('Friday Weekly Output &amp; Wins'), 'newest first');
  assert.match(pinned, /Thursday · 2 meetings, 1 priority reply, 1 Twin update/);
  assert.ok(tagWith(pinned, 'data-action="open-report"[^>]*data-id="run-report-daily"'));
  assert.ok(tagWith(pinned, 'data-action="open-report"[^>]*data-id="run-report-weekly"'));
  assert.equal(count(pinned, /<span>Read full report<\/span>/g), 2);
  // Above the latest results, which do not show the reports a second time.
  assert.ok(cardHtml.indexOf('ws-auto-held') < cardHtml.indexOf('ws-auto-pinned') && cardHtml.indexOf('ws-auto-pinned') < cardHtml.indexOf('ws-auto-results'));
  assert.equal(count(cardHtml, /data-action="automation-open-run"[^>]*data-id="run-report-/g), 0);
  assert.match(cardHtml, /Reply drafted for Ann/, 'the other results stay');
  // One held reply reads in the singular.
  record(s, 'twin_approval', 'ap-release-chan').data.status = 'approved';
  assert.match(view(s), /1 reply held for your approval/);
  // "Only failures": no reports; what waits for you stays.
  s.workspaces[0].today = { active: 'Mine', items: [{ id: 'automations', x: 0, y: 0, w: 6, h: 5 }], options: { automations: { failures: true } } };
  const failures = view(s);
  assert.match(failures, /1 reply held for your approval/);
  assert.doesNotMatch(failures, /ws-auto-pinned|Read full report/);
  // Held replies on a card with no result: no "results land here", and the way to Automations.
  const quiet = withTwin(buildSnapshot(NOW, { photo: false, zone: 'Europe/Kyiv' }), NOW);
  quiet.records = quiet.records.filter(r => r.kind !== 'automation_run');
  quiet.workspaces[0].layout = ['automations'];
  const alone = view(quiet);
  assert.match(alone, /2 replies held for your approval/);
  assert.doesNotMatch(alone, /Automation results land here|ws-auto-pinned/);
  assert.ok(tagWith(alone, 'data-action="route"[^>]*data-route="automations"'));
  // Nothing held and no report: the card as it was.
  const plain = snapshot();
  plain.workspaces[0].layout = ['automations'];
  assert.doesNotMatch(view(plain), /ws-auto-held|ws-auto-pinned/);
  // At the widget's smallest height the report lines go first; the held line stays.
  const css = readFileSync(new URL('../workspace/workspace.css', import.meta.url), 'utf8');
  assert.match(css, /@container ws-tile \(max-height:199px\)\{[^}]*\.ws-auto-pinned\{display:none\}/);
  assert.ok(WIDGETS.automations.minH <= 2 && WIDGETS.automations.minW <= 3, 'the smallest size the brief names is still allowed');
});

test('Today’s Automation results card says in one line what the Twin did on its own since you last caught up', () => {
  const view = s => today(s, { state: { ai: AI }, auth: {}, hidden: new Set(), banners: '' });
  const nowSec = Math.floor(NOW / 1000);
  const cardOf = html => html.slice(html.indexOf('ws-auto-card'));
  const lineOf = html => html.match(/<div class="ws-auto-catchup-line"[^]*?<\/div>/)?.[0] || '';
  const s = withTwin(snapshot(), NOW);
  s.workspaces[0].layout = ['automations'];
  const card = cardOf(view(s));
  const line = lineOf(card);
  // No Catch-up refresh yet: the last 24 h. Jordan's auto-reply, Sam's draft, Elena's prevented
  // collision and the two replies held — as native's digest counts them.
  assert.match(line, /<strong>In the last 24 h:<\/strong> 1 sent · 1 drafted · 2 held · 1 collision prevented/);
  assert.ok(tagWith(line, 'data-action="automations-tab"[^>]*data-tab="catchup"'), 'Catch up opens Approvals & Catch-up');
  assert.match(line, /<span>Catch up<\/span>/);
  // Second, between the held replies and the reports.
  assert.ok(card.indexOf('ws-auto-held') < card.indexOf('ws-auto-catchup-line') && card.indexOf('ws-auto-catchup-line') < card.indexOf('ws-auto-pinned'));
  // After a Catch-up refresh (native marks it seen), only what came since.
  const digest = generatedAt => ({ id: 'digest:24h', kind: 'twin_digest', source: 'local', connectionId: null, workspaceId: 'personal', revision: `r-${generatedAt}`, updatedAt: generatedAt, data: { period: '24h', generatedAt } });
  s.records.push(digest(nowSec - 1000));
  assert.match(lineOf(cardOf(view(s))), /<strong>Since you last caught up:<\/strong> 2 held/);
  s.records = s.records.filter(r => r.kind !== 'twin_digest').concat(digest(nowSec - 60));
  assert.match(lineOf(cardOf(view(s))), /Nothing new from your Twin since you last caught up\./);
  // "Only failures": no catch-up line, as no reports; what waits for you stays.
  s.workspaces[0].today = { active: 'Mine', items: [{ id: 'automations', x: 0, y: 0, w: 6, h: 5 }], options: { automations: { failures: true } } };
  const failures = view(s);
  assert.match(failures, /2 replies held for your approval/);
  assert.doesNotMatch(failures, /ws-auto-catchup-line/);
  // The Twin in use but nothing held and no result: the line alone, no "results land here".
  const quiet = withTwin(buildSnapshot(NOW, { photo: false, zone: 'Europe/Kyiv' }), NOW);
  quiet.records = quiet.records.filter(r => !['automation_run', 'twin_approval'].includes(r.kind));
  quiet.workspaces[0].layout = ['automations'];
  const alone = view(quiet);
  assert.match(lineOf(alone), /In the last 24 h:<\/strong> 1 sent · 1 drafted · 1 collision prevented/);
  assert.doesNotMatch(alone, /Automation results land here/);
  // No Twin set up: nothing to report, no line.
  const plain = snapshot();
  plain.workspaces[0].layout = ['automations'];
  assert.doesNotMatch(view(plain), /ws-auto-catchup-line/);
  // At the widget's smallest height the report lines go first; the catch-up line stays, after the held one.
  const css = readFileSync(new URL('../workspace/workspace.css', import.meta.url), 'utf8');
  const small = css.match(/@container ws-tile \(max-height:199px\)\{\n {2}\.ws-auto-pinned\{display:none\}[^]*?\n\}/)?.[0] || '';
  assert.match(small, /\.ws-auto-catchup-line/);
  assert.doesNotMatch(small, /\.ws-auto-catchup-line\{[^}]*display:none|\.ws-auto-twin\{[^}]*display:none/);
});

test('the Inbox pill saves the conversation’s own rule, or a new one like the rule that applies now', () => {
  const s = withTwin(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
  const msg = id => record(s, 'message', id);
  // Jordan's chat has its own rule: the whole rule, with the new mode.
  assert.deepEqual(conversationRuleSave(s, msg('c-reply-1'), 'draft'), {
    id: 'rule-dm-jordan', enabled: true, targetKind: 'dm', targetRef: 'chat:chat-jordan', label: 'Jordan Lee', relevance: 'direct', topics: [],
    playbook: 'close-teammates', mode: 'draft', settleSecs: 45, deliveryShape: 'burst', confidenceThreshold: 0.85,
  });
  // Priya's mail falls under the domain rule: a rule for her address alone, like that one.
  assert.deepEqual(conversationRuleSave(s, msg('m-reply-1'), 'auto'), {
    targetKind: 'mail', targetRef: 'priya.n@example.test', label: 'Priya Natarajan', mode: 'auto', enabled: true,
    relevance: 'direct', topics: [], playbook: 'formal-stakeholders', confidenceThreshold: 0.92,
  });
  // The group chat no rule names: the Rules tab's defaults, the chat named as Teams names it.
  assert.deepEqual(conversationRuleSave(s, msg('c-reply-2'), 'draft'), {
    targetKind: 'group', targetRef: 'chat:chat-group', label: 'Release crew', mode: 'draft', enabled: true, relevance: 'mention_or_name', topics: [], playbook: 'auto',
  });
  // A channel post: the channel's own rule.
  const base = msg('c-reply-2');
  const post = { ...base, id: 'ch-post', source: 'channel:team-eng:chan-release', data: { ...base.data, chatType: 'channel', chatKind: 'team_channel', teamId: 'team-eng', channelId: 'chan-release', chatId: undefined, conversationId: 'channel:team-eng:chan-release:root-1' } };
  const channel = conversationRuleSave(s, post, 'off');
  assert.equal(channel.id, 'rule-chan-release');
  assert.equal(channel.mode, 'off');
  assert.equal(channel.confidenceThreshold, 0.88);
  // A rule of its own that is switched off is switched back on, not doubled.
  record(s, 'comm_rule', 'rule-dm-jordan').data.enabled = false;
  const again = conversationRuleSave(s, msg('c-reply-1'), 'auto');
  assert.equal(again.id, 'rule-dm-jordan');
  assert.equal(again.enabled, true);
  assert.equal(again.mode, 'auto');
  // Your own mail, or a mode the pill does not offer: nothing to save.
  assert.equal(conversationRuleSave(s, msg('m-thread-mine'), 'auto'), null);
  assert.equal(conversationRuleSave(s, msg('c-reply-1'), 'sometimes'), null);
});

// ---------------------------------------------------------------- elsewhere

test('automation failures are shown in the Run log, not as decisions', () => {
  assert.ok(INLINE_AI_JOBS.has('automation_run'));
  const s = snapshot();
  s.jobs.push({ id: 'job-f', kind: 'automation_run', state: 'failed', workspaceId: 'personal', connectionId: null, dueAt: nowSec, payload: { automationId: 'auto-brief' }, policy: null, result: 'Claude Code is not signed in.' });
  assert.equal(decisions(s).some(d => d.id === 'job-f'), false);
});

test('a draft from a deleted automation says it came from an automation', () => {
  const s = snapshot();
  const { runDraft } = automationContract();
  const m = record(s, 'message', 'm1');
  m.data.lane = 'reply';
  const draft = { ...runDraft, id: 'ai:m1', connectionId: s.connection.id, updatedAt: nowSec - 30, data: { ...runDraft.data, provenance: { ...runDraft.data.provenance, messageIds: ['m0', 'm1'] } } };
  s.records.push(draft);
  const view = () => inbox(s, { state: { lane: 'reply', channel: 'all', search: '', showArchived: false, showSnoozed: false, inboxLimit: 200, selectedMessage: 'm1', ai: AI, drafts: {}, summaryUi: {}, draftPopover: null, draftDismissed: [] }, auth: {}, hidden: new Set(), banners: '' });
  // The contract draft names `auto-reply`, which the fixture keeps as "Draft replies to Ann".
  assert.match(unescape(view()), /Drafted by “Draft replies to Ann” with Claude Code/);
  s.records = s.records.filter(r => r.kind !== 'automation');
  assert.match(view(), /Drafted by an automation with Claude Code/);
});

// ---------------------------------------------------------------- the hub (spec 5.6)
// Six tabs over the Reply Twin's records (contract fixtures) and the workflows.

const twinSnapshot = () => withTwin(withAutomations(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW), NOW);
const hub = (s, ui = {}) => automations(s, { state: { ai: AI, automations: { tab: 'catchup', runs: {}, ...ui } }, banners: '' });
/** The page with tab `tab` chosen (its section shows that tab). */
const panel = (s, tab, ui = {}) => hub(s, { tab, ...ui });
/** The FormData a browser would build from the rendered editor `html` (inputs, selects, textareas). */
function formOf(html) {
  const f = new FormData();
  const attr = (tag, name) => unescape(tag.match(new RegExp(`\\s${name}="([^"]*)"`))?.[1] ?? '');
  const has = (tag, name) => new RegExp(`\\s${name}(\\s|>|=)`).test(tag);
  // Fields inside a hidden block are sent too (the editor keeps them so switching keeps them).
  for (const tag of html.match(/<input\b[^>]*>/g) || []) {
    const name = attr(tag, 'name');
    if (!name || has(tag, 'disabled')) continue;
    const type = attr(tag, 'type') || 'text';
    if ((type === 'checkbox' || type === 'radio') && !has(tag, 'checked')) continue;
    f.append(name, (type === 'checkbox' || type === 'radio') && !/\svalue=/.test(tag) ? 'on' : attr(tag, 'value'));
  }
  for (const [, open, body] of html.matchAll(/(<select\b[^>]*>)([^]*?)<\/select>/g)) {
    const name = attr(open, 'name');
    if (!name || has(open, 'disabled')) continue;
    const chosen = body.match(/<option value="([^"]*)" selected>/) || body.match(/<option value="([^"]*)"/);
    f.append(name, unescape(chosen?.[1] ?? ''));
  }
  for (const [, open, body] of html.matchAll(/(<textarea\b[^>]*>)([^]*?)<\/textarea>/g)) {
    const name = attr(open, 'name');
    if (name && !has(open, 'disabled')) f.append(name, unescape(body));
  }
  return f;
}

test('the hub has six tabs in the spec’s order, and old hashes open Workflows', () => {
  assert.deepEqual(AUTOMATION_TABS, [['catchup', 'auto-catchup'], ['reports', 'auto-reports'], ['rules', 'auto-rules'], ['workflows', 'auto-list'], ['studio', 'auto-studio'], ['runs', 'auto-runs']]);
  assert.deepEqual(AUTOMATIONS_DOCK.initial, [AUTOMATION_TABS.map(([, id]) => id)]);
  assert.deepEqual(Object.entries(AUTOMATIONS_DOCK.tabs).map(([id, t]) => [id, t.title]), [
    ['auto-catchup', 'Approvals & Catch-up'], ['auto-reports', 'Reports & Briefings'], ['auto-rules', 'Communication Rules'],
    ['auto-list', 'Workflows'], ['auto-studio', 'Voice & Knowledge'], ['auto-runs', 'Audit Log'],
  ]);
  // Workflows keeps the pin to Today; no section needs more than 420 px.
  assert.equal(AUTOMATIONS_DOCK.tabs['auto-list'].pin, 'automations');
  assert.equal(AUTOMATIONS_DOCK.tabs['auto-list'].pinTitle, WIDGETS.automations.title);
  assert.ok(Object.values(AUTOMATIONS_DOCK.tabs).every(t => t.min <= 420));
  for (const old of ['automations', 'templates']) assert.equal(hubTab(old), 'workflows', old);
  assert.equal(hubTab('runs'), 'runs');
  assert.equal(hubTab('nonsense'), 'catchup');
  assert.equal(hubTab(undefined), 'catchup');

  const s = twinSnapshot();
  const html = hub(s);
  // The header: the master switch for auto-replies (on in the fixture, with the rules that send),
  // a rule and a workflow.
  assert.match(tagWith(html, 'data-action="automation-autopilot"'), /\bchecked\b/);
  assert.match(html, /Auto-replies on · 2 rules/);
  assert.ok(tagWith(html, 'data-action="open-new-rule"'));
  assert.match(tagWith(html, 'data-action="automation-new"'), /ws-btn-primary/);
  // Approvals & Catch-up is chosen first and counts what is held.
  assert.match(html, /data-tab="auto-catchup" aria-selected="true"[^>]*>[^]*?<span>Approvals &amp; Catch-up<\/span><span class="ws-tab-count">2<\/span>/);
  for (const [, id] of AUTOMATION_TABS) assert.match(html, new RegExp(`data-tab="${id}"`), id);
  // Paused without settings.
  const paused = hub(withAutomations(buildSnapshot(NOW, { photo: false }), NOW));
  assert.doesNotMatch(tagWith(paused, 'data-action="automation-autopilot"'), /\bchecked\b/);
  assert.match(paused, /Auto-replies paused/);
  // On, but no rule set to Auto-reply: it says nothing sends on its own.
  const none = twinSnapshot();
  for (const r of none.records) if (r.kind === 'comm_rule') r.data.mode = 'draft';
  const noneHtml = hub(none);
  assert.match(noneHtml, /Auto-replies on · no rule set to Auto-reply/);
  assert.match(noneHtml, /title="Nothing sends on its own yet/);
});

test('an interrupted send shows what went out and a note to check the thread, with no resend', () => {
  const s = twinSnapshot();
  Object.assign(record(s, 'twin_approval', 'ap-release-chan').data, {
    status: 'unknown_outcome', sentMessages: ['We can lock the <EU> window.'],
    outcomeNote: '1 of 2 message(s) went out before sending stopped. Check the thread before sending again.',
  });
  const html = panel(s, 'catchup', { digest: { period: '24h', data: twinContract().digest } });
  const card = html.match(/<article class="ws-card ws-auto2-approval" data-approval="ap-release-chan"[^]*?<\/article>/)?.[0] || '';
  assert.match(card, /Sending stopped/);
  assert.match(card, /1 of 2 message\(s\) went out before sending stopped\. Check the thread before sending again\./);
  assert.match(card, /Went out<\/span><p class="ws-auto2-line">We can lock the &lt;EU&gt; window\.<\/p>/);
  assert.doesNotMatch(card, /data-action="approve-send"/);
  assert.doesNotMatch(card, /data-action="downgrade-rule"/);
  assert.ok(tagWith(card, 'data-action="dismiss-approval"[^>]*data-id="ap-release-chan"'));
  assert.ok(tagWith(card, 'data-action="inspect-event"[^>]*data-id="ap-release-chan"'));
  assert.ok(tagWith(html, 'data-action="approve-send"[^>]*data-id="ap-roadmap-budget"'), 'the other one is still held');
  assert.match(html, /<span>Approvals &amp; Catch-up<\/span><span class="ws-tab-count">2<\/span>/, 'both counted');
});

test('an outcome approval shows its outcome, exact recipients and the HTML preview, with no reply-all choice or draft-only button (AC9)', () => {
  const s = twinSnapshot();
  s.records.push(contract('twin-approval-outcome'));
  const html = panel(s, 'catchup', { digest: { period: '24h', data: twinContract().digest } });
  const card = html.match(/<article class="ws-card ws-auto2-approval" data-approval="approval-1"[^]*?<\/article>/)?.[0] || '';
  assert.ok(card, 'the outcome approval renders');
  // The outcome and why it was chosen.
  assert.match(card, /<span class="ws-field-label">Outcome<\/span>\s*<p><strong>Approve<\/strong><\/p>/);
  assert.match(card, /Ann asks for 500, under the limit\./);
  // The exact recipients it goes to (the reply-all set plus the outcome's person).
  assert.match(card, /<span class="ws-field-label">To<\/span><p>ann@example\.test, bob@example\.test, dana@example\.test<\/p>/);
  // The held approval's checks, under the outcome block (DESIGN item 8, AC7).
  const outcomeAt = card.indexOf('ws-auto2-outcome');
  const checksAt = card.indexOf('Check exists');
  assert.ok(outcomeAt >= 0 && checksAt > outcomeAt, 'checks render under the outcome block');
  assert.match(card, /Check exists/);
  assert.match(card, />EPM-1</);
  assert.match(card, /EPM-1 exists/);
  assert.match(card, /Yes/);
  // The HTML preview, rendered raw: the mention anchor is markup, not escaped text.
  assert.match(card, /<div class="ws-auto2-preview-body"><p>Hi Ann,<\/p><p><a href="mailto:dana@example\.test" id="OWAAM0123456789ABCDEF0123456789ABCDEF">@Dana Fox<\/a> will book it\.<\/p><p>Taylor<\/p><\/div>/);
  assert.doesNotMatch(card, /&lt;a href/, 'the preview is not HTML-escaped');
  // No reply-all choice and no "draft instead" escape hatch; Approve & send, Dismiss and Inspect stay.
  assert.doesNotMatch(card, /data-action="automation-reply-all"/);
  assert.doesNotMatch(card, /data-action="downgrade-rule"/);
  assert.ok(tagWith(card, 'data-action="approve-send"[^>]*data-id="approval-1"'));
  assert.ok(tagWith(card, 'data-action="dismiss-approval"[^>]*data-id="approval-1"'));
  assert.ok(tagWith(card, 'data-action="inspect-event"[^>]*data-id="approval-1"'));
  // The draft is still editable, same as any other held mail reply.
  assert.match(tagWith(card, 'data-keep="approval:approval-1:0"'), /<textarea/);
  // A plain approval (no workflow outcome) renders none of this.
  const plain = html.match(/<article class="ws-card ws-auto2-approval" data-approval="ap-release-chan"[^]*?<\/article>/)?.[0] || '';
  assert.doesNotMatch(plain, /ws-auto2-outcome|ws-auto2-preview|ws-run-checks/);
});

test('a held reply’s preview keeps only the tags a reply has, and offers the mail permission after a failed send', () => {
  assert.equal(replyPreview('<p>Hi &lt;b&gt;<br>x</p><img src=x onerror="y"><p><a href="mailto:a@b.c" id="OWAAM1">@A</a></p><a href="javascript:z" id="q">w</a>'),
    '<p>Hi &lt;b&gt;<br>x</p>&lt;img src=x onerror="y"&gt;<p><a href="mailto:a@b.c" id="OWAAM1">@A</a></p>&lt;a href="javascript:z" id="q"&gt;w</a>');
  const s = twinSnapshot();
  const rec = structuredClone(contract('twin-approval-outcome'));
  rec.data.lastError = { code: 'permission_required', message: 'Authorize Mail.Send first.' };
  s.records.push(rec);
  const html = panel(s, 'catchup', { digest: { period: '24h', data: twinContract().digest } });
  assert.match(html, /data-cap="mail_send"/);
});

test('an outcome approval refuses the reply-all override and shows a conflict inline, not as sent (AC9)', async () => {
  const s = buildSnapshot(NOW, { photo: false, zone: 'UTC' });
  s.records.push(contract('twin-approval-outcome'));
  const state = { route: 'automations', ai: AI, automations: { tab: 'catchup', runs: {}, replyAll: { 'approval-1': true } } };
  let sent = null;
  const toasts = [];
  const ctl = createAutomationsController({
    state, store: { query: async () => ({}) }, snap: () => s,
    mutate: async (op, data) => {
      if (op !== 'twin_approval_resolve') return {};
      sent = data;
      throw Object.assign(new Error('Your edited reply is shown as it will be sent. Check it and press Send again.'), { code: 'conflict' });
    },
    route: async () => {}, render: async () => {}, openModal: () => null, confirmModal: () => {},
    toast: (message, kind) => toasts.push([message, kind]), ensureClaudeChoice: async () => null, writeText: async () => {},
  });
  await ctl.handle('approve-send', { dataset: { id: 'approval-1' } });
  assert.equal(sent.replyAll, undefined, 'the reply-all override is refused for a workflow outcome');
  assert.equal(state.automations.errors['approval:approval-1'].message, 'Your edited reply is shown as it will be sent. Check it and press Send again.');
  assert.ok(!toasts.some(([, kind]) => kind === 'success'), 'not shown as sent');
});

test('the editor reads chosen Teams chats in full: a list to tick, chosen first, and the period', () => {
  const s = twinSnapshot();
  s.records.find(r => r.kind === 'catalog' && r.id === 'chats').data.values = [
    { id: '19:llm@thread.v2', chatType: 'group', topic: 'LLM <chat>' },
    { id: '19:ann@unq', chatType: 'oneOnOne', members: [{ userId: s.connection.userId, displayName: s.connection.displayName }, { userId: 'u-ann', displayName: 'Ann Lee' }] },
    { id: '19:nobody@unq', chatType: 'oneOnOne', members: [] },
  ];
  const chats = namedChats(s);
  assert.deepEqual(chats.map(x => [x.id, x.label, x.type]), [['19:llm@thread.v2', 'LLM <chat>', 'group'], ['19:ann@unq', 'Ann Lee', 'oneOnOne']], 'one nobody can name is left out');
  const saved = { name: 'Chats digest', trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '18:00' }, read: { chats: ['19:ann@unq', '19:gone@unq'], chatsDays: 3 }, prompt: 'Summarize.', deliver: { today: true } };
  const draft = draftFromAutomation(saved);
  assert.deepEqual([draft.chats, draft.chatsDays], [['19:ann@unq', '19:gone@unq'], '3']);
  const html = automationEditor(draft, { zone: 'UTC', ai: {}, chats });
  const box = html.match(/<div class="ws-auto-chats" id="auto-chats">[^]*?<\/div>\s*<\/div>\s*$/m)?.[0] || html.slice(html.indexOf('id="auto-chats"'));
  const ticks = [...box.matchAll(/<input type="checkbox" name="auto-chat" value="([^"]+)"( checked)?>/g)].map(m => [m[1], !!m[2]]);
  assert.deepEqual(ticks, [['19:ann@unq', true], ['19:gone@unq', true], ['19:llm@thread.v2', false]], 'chosen first, then the rest');
  assert.match(box, /A chat no longer in your list/);
  assert.match(box, /LLM &lt;chat&gt;/, 'escaped');
  assert.match(box, /data-chats-count>2 chosen</);
  assert.match(box, /<option value="3" selected>Last 3 days<\/option>/);
  assert.match(tagWith(box, 'data-filter-list="auto-chats"'), /aria-controls="auto-chats-list"/);
  // The form as the browser sends it, back to what native saves.
  const back = editorDraft(form({ 'auto-family': 'schedule', 'auto-name': 'Chats digest', 'auto-day': [1, 2, 3, 4, 5], 'auto-time': '18:00', 'auto-prompt': 'Summarize.', 'auto-deliver': 'today', 'auto-chat': ['19:ann@unq', '19:llm@thread.v2'], 'auto-chats-days': '7' }));
  assert.deepEqual(toAutomation(back).read.chats, ['19:ann@unq', '19:llm@thread.v2']);
  assert.equal(toAutomation(back).read.chatsDays, 7);
  // None chosen: nothing about chats is saved.
  const none = toAutomation(editorDraft(form({ 'auto-family': 'schedule', 'auto-name': 'x', 'auto-day': 1, 'auto-time': '09:00', 'auto-prompt': 'x' })));
  assert.equal(none.read.chats, undefined);
  assert.equal(none.read.chatsDays, undefined);
  assert.throws(() => toAutomation({ ...back, chats: Array.from({ length: 21 }, (_, i) => `19:c${i}`) }), /Choose at most 20 Teams chats/);
  // Signed out (no list): it says how to get one.
  assert.match(automationEditor(draftFromAutomation({}), { zone: 'UTC', ai: {}, chats: [] }), /Sign in to Microsoft 365 with Teams chats on/);
});

test('a rule set to Auto-reply says it sends on its own, or that auto-replies are paused', () => {
  const s = twinSnapshot();
  const rules = panel(s, 'rules');
  const jordan = rules.match(/<article class="ws-auto2-rule[^"]*" data-rule-row="rule-dm-jordan">[^]*?<\/header>/)[0];
  assert.match(jordan, /Sends on its own/);
  const drafting = rules.match(/<article class="ws-auto2-rule[^"]*" data-rule-row="rule-mail-stakeholders">[^]*?<\/header>/)[0];
  assert.doesNotMatch(drafting, /Sends on its own|Auto-reply paused/);
  s.records.find(r => r.kind === 'twin_settings').data.armed = false;
  assert.match(panel(s, 'rules').match(/data-rule-row="rule-dm-jordan">[^]*?<\/header>/)[0], /Auto-reply paused/);
});

test('History: a conversation keeps one draft, so only its newest event opens it', () => {
  const s = twinSnapshot();
  const digest = structuredClone(twinContract().digest);
  const newest = digest.handledEvents.find(ev => ev.id === 'act-sam-draft');
  digest.handledEvents.push({ ...newest, id: 'act-sam-older', at: newest.at - 600, draftMessages: ['An earlier draft.'] });
  const act = record(s, 'twin_activity', 'act-sam-draft');
  s.records.push({ ...act, id: 'act-sam-older', data: { ...act.data, at: newest.at - 600 } });
  const html = panel(s, 'catchup', { digest: { period: '24h', data: digest } });
  const at = html.indexOf('data-id="act-sam-older"');
  const sam = html.slice(html.lastIndexOf('<details class="ws-auto2-group"', at), html.indexOf('</details>', at));
  assert.match(sam, /<span class="ws-muted ws-hint">2 drafts<\/span>/);
  assert.equal(count(sam, /data-action="open-message"/g), 1);
  const rows = sam.split('<li class="ws-auto2-event">').slice(1);
  assert.match(rows[0], /data-action="open-message"/, 'the newest');
  assert.match(rows[1], /An earlier draft\./);
  assert.doesNotMatch(rows[1], /data-action="open-message"/);
});

test('Needs you lists the Twin’s drafts nobody sent yet, and drops one you answered since', () => {
  const s = twinSnapshot();
  const source = record(s, 'message', 'm-critical');
  const draft = { id: 'ai:m-critical', kind: 'draft', connectionId: source.connectionId, workspaceId: 'personal', source: source.source, revision: 'v1', updatedAt: source.data.at + 60,
    data: { text: 'Hi Sam,\n\nRolling <b>back</b> now.', sourceId: 'm-critical', aiSuggested: true, options: { twin: true }, channel: 'mail' } };
  s.records.push(draft, { ...draft, id: 'ai:other', data: { ...draft.data, sourceId: 'm-reply-1', options: {} } });
  const html = panel(s, 'catchup', { digest: { period: '24h', data: twinContract().digest } });
  assert.match(html, /class="ws-auto2-kpi"><strong>3<\/strong><span>Needs you<\/span>/);
  assert.match(html, /<span>Approvals &amp; Catch-up<\/span><span class="ws-tab-count">3<\/span>/);
  assert.match(html, /Drafts in your Inbox · not sent/);
  const rows = [...html.matchAll(/<article class="ws-auto2-pending" data-twin-draft="([^"]+)">/g)].map(m => m[1]);
  assert.deepEqual(rows, ['ai:m-critical'], 'only the Twin’s draft, not another AI draft');
  const row = html.match(/<article class="ws-auto2-pending" data-twin-draft="ai:m-critical">[^]*?<\/article>/)[0];
  assert.match(row, /<strong>Production alert: sync latency above threshold<\/strong>/);
  assert.match(row, /Sam Okafor:<\/span> Production sync latency is above 5s/);
  assert.match(row, /Draft:<\/span> Hi Sam, Rolling &lt;b&gt;back&lt;\/b&gt; now\./, 'one line, escaped');
  assert.match(tagWith(row, 'data-action="open-message"'), /data-id="m-critical"/);
  // You answered in the conversation after it: the draft no longer waits.
  s.records.push({ ...source, id: 'm-critical-mine', data: { ...source.data, isMine: true, at: source.data.at + 120 } });
  const answered = panel(s, 'catchup', { digest: { period: '24h', data: twinContract().digest } });
  assert.doesNotMatch(answered, /ws-auto2-pending/);
  assert.match(answered, /<strong>2<\/strong><span>Needs you<\/span>/);
});

test('a workflow\'s held reply offers to stop the automation sending, not to change a reply rule', () => {
  const s = twinSnapshot();
  record(s, 'twin_approval', 'ap-release-chan').data.ruleId = 'workflow:auto-digest';
  const html = panel(s, 'catchup', { digest: { period: '24h', data: twinContract().digest } });
  const card = html.match(/<article class="ws-card ws-auto2-approval" data-approval="ap-release-chan"[^]*?<\/article>/)?.[0] || '';
  assert.match(tagWith(card, 'data-action="downgrade-rule"'), /title="Keep this reply as a draft in your Inbox; the automation then holds/);
  assert.match(card, /Stop auto-sending/);
  assert.doesNotMatch(card, /Switch rule to draft-only/);
  const other = html.match(/<article class="ws-card ws-auto2-approval" data-approval="ap-roadmap-budget"[^]*?<\/article>/)?.[0] || '';
  assert.match(other, /Switch rule to draft-only/);
});

test('Approvals & Catch-up: held drafts to edit and send, and what the Twin handled', () => {
  const s = twinSnapshot();
  const { digest } = twinContract();
  const html = panel(s, 'catchup', { digest: { period: '24h', data: digest } });
  // Both held approvals, newest first, each with its own actions.
  const [release, budget] = [html.indexOf('data-approval="ap-release-chan"'), html.indexOf('data-approval="ap-roadmap-budget"')];
  assert.ok(release > 0 && release < budget, 'newest first');
  for (const action of ['approve-send', 'dismiss-approval', 'downgrade-rule', 'inspect-event']) {
    assert.ok(tagWith(html, `data-action="${action}"[^>]*data-id="ap-release-chan"`), action);
  }
  // What they asked, why it was held and the draft to edit, line by line.
  assert.match(unescape(html), /@Taylor can we lock the production cutover window for \[date\]\?/);
  assert.match(html, /Reply contains unresolved bracketed placeholder/);
  assert.match(tagWith(html, 'data-keep="approval:ap-release-chan:0"'), /<textarea/);
  assert.match(unescape(html), /We can lock the EU cutover window once \[Thursday 18:00 UTC \/ Friday 09:00 UTC\] is confirmed with SRE\.<\/textarea>/);
  // Text typed earlier is kept through a redraw.
  const kept = panel(s, 'catchup', { digest: { data: digest }, text: { 'approval:ap-roadmap-budget:0': 'Yes, <b>approved</b>.' } });
  assert.match(kept, /Yes, &lt;b&gt;approved&lt;\/b&gt;\.<\/textarea>/);
  // Mail to you alone has no Reply all choice; you and one other on Cc do.
  assert.doesNotMatch(html, /data-action="automation-reply-all"/);
  s.records.find(r => r.id === 'm-reply-1').data.cc = [{ emailAddress: { name: 'Sam Okafor', address: 'sam.okafor@example.test' } }];
  const several = panel(s, 'catchup', { digest: { data: digest } });
  assert.match(tagWith(several, 'data-action="automation-reply-all"'), /data-id="ap-roadmap-budget"/);
  assert.match(several, /<option value="sender" selected>Reply to sender<\/option>/, 'the choice native stored when it held the reply');
  // The KPI strip: what needs you now, and the period's figures.
  assert.match(html, /class="ws-auto2-kpi"><strong>2<\/strong><span>Needs you<\/span>/);
  assert.match(html, /<h2>Needs you \(2\)<\/h2>/);
  assert.match(html, /<strong>1<\/strong><span>Auto-replied<\/span>/);
  assert.match(html, /<strong>1<\/strong><span>Collisions prevented<\/span>/);
  // A held reply says what they wrote.
  assert.match(html, /They wrote/);
  assert.doesNotMatch(html, /They asked/);
  // History: one folding line per conversation, newest first, with its counts and latest outcome;
  // open, each event is two short lines and opens the inspector.
  assert.match(html, /<h2>History<\/h2>/);
  const groups = [...html.matchAll(/<details class="ws-auto2-group" data-menu="twin-history:/g)];
  assert.equal(groups.length, 3, 'three conversations');
  const group = id => {
    const at = html.indexOf(`data-id="${id}"`);
    return html.slice(html.lastIndexOf('<details class="ws-auto2-group"', at), html.indexOf('</details>', at));
  };
  const sam = group('act-sam-draft');
  assert.match(sam, /<strong>Sam Okafor · Q4 Infrastructure Plan<\/strong>\s*<span class="ws-muted ws-hint">1 draft<\/span>/);
  // A saved draft shows its text (the digest's), says it was not sent, and opens in the Inbox.
  assert.match(unescape(sam), /Draft, not sent:<\/span> Hi Sam, EU tenant sync p95 target remains under 2\.5s for Q4\. Best, Taylor<\/p>/);
  assert.match(tagWith(sam, 'data-action="open-message"'), /data-id="m-critical"/);
  const jordan = group('act-jordan-1');
  assert.match(jordan, /<span class="ws-muted ws-hint">1 sent<\/span>/);
  assert.match(unescape(jordan), /Jordan Lee:<\/span> Did the 24h staging soak pass with zero delta resets\?/);
  assert.match(unescape(jordan), /Replied:<\/span> Yes — 24h staging soak passed with 0 delta resets\. \/ Sharing the rollout checklist in #release-eng before standup\./);
  // A collision has nothing sent or drafted: it says why, with no Open draft.
  const collision = group('act-elena-collision');
  assert.match(collision, /1 collision prevented/);
  assert.match(collision, /Did nothing:<\/span> Aborted automatically when live pre-send check saw your reply\./);
  assert.doesNotMatch(collision, /data-action="open-message"/);
  // Newest conversation first.
  assert.ok(html.indexOf('data-id="act-sam-draft"') < html.indexOf('data-id="act-elena-collision"'));
  assert.ok(html.indexOf('data-id="act-elena-collision"') < html.indexOf('data-id="act-jordan-1"'));
  assert.ok(tagWith(html, 'data-action="inspect-event"[^>]*data-id="act-jordan-1"'));
  assert.ok(tagWith(html, 'data-action="inspect-event"[^>]*data-id="act-elena-collision"'));
  assert.match(html, /select[^>]*data-action="automation-digest-period"/);
  assert.match(html, /<option value="24h" selected>/);
  assert.ok(tagWith(html, 'data-action="automation-digest-refresh"'));
  // An error at a card says what to do; a stale thread offers Send anyway.
  const conflict = panel(s, 'catchup', { digest: { data: digest }, errors: { 'approval:ap-release-chan': { message: 'New messages arrived in this conversation since the draft was held. Inspect the thread before sending.', force: true } } });
  const card = conflict.slice(conflict.indexOf('data-approval="ap-release-chan"'), conflict.indexOf('data-approval="ap-roadmap-budget"'));
  assert.match(card, /role="alert"[^>]*>[^]*New messages arrived/);
  assert.match(tagWith(card, 'data-force="true"'), /data-action="approve-send"/);
  const consent = panel(s, 'catchup', { digest: { data: digest }, errors: { 'approval:ap-roadmap-budget': { message: 'Authorize Mail.Send in Microsoft settings before sending.', consent: 'mail_send' } } });
  assert.match(tagWith(consent, 'data-action="automation-consent"'), /data-cap="mail_send"/);
  // Loading, failing and empty.
  assert.match(panel(s, 'catchup', { digest: { loading: true } }), /Reading what your Twin handled/);
  assert.match(panel(s, 'catchup', { digest: { error: 'Workspace storage could not complete the operation.' } }), /Workspace storage could not complete the operation\.[^]*data-action="automation-digest-refresh"/);
  const emptyPeriod = { digest: { data: { ...digest, summary: 'No Reply Twin activity recorded in this period.', handledEvents: [], statedFacts: [], openFollowups: [], stats: { autoSent: 0, collisionsPrevented: 0, draftsPrepared: 0, heldPending: 0 } } } };
  // With no rule the Twin answers nothing: the empty state says how to give it one.
  const unset = panel(withAutomations(buildSnapshot(NOW, { photo: false }), NOW), 'catchup', emptyPeriod);
  assert.match(unset, /Your Twin has no rules yet/);
  assert.ok(tagWith(unset, 'data-action="open-new-rule"'));
  assert.doesNotMatch(unset, /Nothing needs you/);
  // With rules and nothing held, nothing is waiting; an empty period shows one empty state, not its summary too.
  const calm = twinSnapshot();
  calm.records = calm.records.filter(r => r.kind !== 'twin_approval');
  const quiet = panel(calm, 'catchup', emptyPeriod);
  assert.match(quiet, /Nothing needs you/);
  assert.match(quiet, /Your Twin handled nothing in this period/);
  assert.doesNotMatch(quiet, /ws-auto2-summary|No Reply Twin activity recorded/);
  // Hostile text stays text.
  s.records.find(r => r.id === 'ap-release-chan').data.triggerText = '<img src=x onerror=alert(1)>';
  assert.doesNotMatch(panel(s, 'catchup', { digest: { data: digest } }), /<img src=x/);
});

test('Reports & Briefings renders the reader, the report chosen and the newest by default', () => {
  const s = twinSnapshot();
  const html = panel(s, 'reports');
  assert.match(html, /class="ws-reports-shell"/);
  assert.match(tagWith(html, 'data-action="select-report"[^>]*data-id="run-report-daily"'), /aria-current="true"/);
  const weekly = panel(s, 'reports', { report: 'run-report-weekly' });
  assert.match(tagWith(weekly, 'data-action="select-report"[^>]*data-id="run-report-weekly"'), /aria-current="true"/);
});

const pluginPlaybooks = JSON.parse(readFileSync(new URL('./fixtures/contract/plugin-playbooks.json', import.meta.url), 'utf8'));

test('Communication Rules: the playbook picker lists auto, the pack playbooks, then one group per plugin', () => {
  const s = twinSnapshot();
  const { pack } = twinContract();
  const html = panel(s, 'rules', { pack: { data: pack }, playbooks: { data: pluginPlaybooks } });
  const row = html.slice(html.indexOf('data-rule-row="rule-dm-jordan"'));
  const picker = row.slice(row.indexOf('data-field="playbook"') - 200).match(/<select[^>]*data-field="playbook"[^>]*>[^]*?<\/select>/)[0];
  const values = [...picker.matchAll(/<option value="([^"]*)"/g)].map(m => m[1]);
  assert.deepEqual(values, ['auto', ...pack.playbooks.map(p => p.slug), 'styler:styler-0', 'styler:styler-1', 'notes:notes-0']);
  assert.deepEqual([...picker.matchAll(/<optgroup label="([^"]*)"/g)].map(m => m[1]), ['styler', 'notes']);
  assert.match(picker, /<optgroup label="styler">[^]*styler:styler-1[^]*<\/optgroup>\s*<optgroup label="notes">/);
  // The new rule dialog offers the same groups.
  const form = ruleForm({}, { s, pack, playbooks: pluginPlaybooks });
  assert.match(form, /<optgroup label="notes"><option value="notes:notes-0"/);
});

test('Communication Rules: a stored plugin pin is selected; a pin missing from the listing stays, labelled unavailable', () => {
  const s = twinSnapshot();
  const { pack } = twinContract();
  const withPin = pin => {
    const snap = structuredClone(s);
    snap.records.find(r => r.kind === 'comm_rule' && r.id === 'rule-dm-jordan').data.playbook = pin;
    return panel(snap, 'rules', { pack: { data: pack }, playbooks: { data: pluginPlaybooks } });
  };
  assert.match(withPin('styler:styler-1'), /<option value="styler:styler-1" selected>/);
  const gone = withPin('gone:old-one');
  assert.match(gone, /<option value="gone:old-one" selected>gone:old-one \(unavailable\)<\/option>/);
});

test('Communication Rules: the matrix by kind, inline fields and the latest activity', () => {
  const s = twinSnapshot();
  const { pack } = twinContract();
  const html = panel(s, 'rules', { pack: { data: pack } });
  for (const id of ['rule-chan-release', 'rule-dm-jordan', 'rule-mail-stakeholders']) assert.match(html, new RegExp(`data-rule-row="${id}"`), id);
  const rowOf = (page, id) => {
    const at = page.slice(page.indexOf(`data-rule-row="${id}"`));
    const end = at.indexOf('data-rule-row=', 30);
    return end > 0 ? at.slice(0, end) : at;
  };
  // Each field saves on its own.
  const row = rowOf(html, 'rule-dm-jordan');
  assert.match(tagWith(row, 'data-action="rule-field"[^>]*data-id="rule-dm-jordan"[^>]*data-field="mode"'), /<select/);
  assert.match(row, /<option value="auto" selected>/);
  assert.match(tagWith(row, 'data-change="rule-field"[^>]*data-id="rule-dm-jordan"[^>]*data-field="settleSecs"'), /value="45"/);
  assert.ok(tagWith(row, 'data-change="rule-field"[^>]*data-id="rule-dm-jordan"[^>]*data-field="confidenceThreshold"'));
  assert.match(tagWith(row, 'data-action="automation-rule-toggle"[^>]*data-id="rule-dm-jordan"'), /\bchecked\b/);
  assert.ok(tagWith(row, 'data-action="automation-rule-delete"[^>]*data-id="rule-dm-jordan"'));
  // The playbooks of the skill pack are the choices.
  assert.match(row, /<option value="close-teammates" selected>/);
  // Latest activity opens the inspector; a rule without any says so.
  assert.ok(tagWith(row, 'data-action="inspect-event"[^>]*data-id="act-jordan-1"'));
  assert.match(rowOf(html, 'rule-chan-release'), /No activity yet/);
  // The kind filter.
  assert.match(html, /data-action="automation-rule-filter"/);
  const channels = panel(s, 'rules', { ruleFilter: 'channel' });
  assert.match(channels, /data-rule-row="rule-chan-release"/);
  assert.doesNotMatch(channels, /data-rule-row="rule-dm-jordan"/);
  // A rule opened from the inspector stands out.
  assert.match(panel(s, 'rules', { rule: 'rule-dm-jordan' }), /class="[^"]*ws-auto2-highlight[^"]*" data-rule-row="rule-dm-jordan"/);
  assert.match(panel(s, 'rules', { errors: { 'rule:rule-dm-jordan': { message: 'Choose "auto" or a valid playbook slug.' } } }), /role="alert"[^>]*>[^]*Choose &quot;auto&quot; or a valid playbook slug\./);
  // Without rules: one way to add one.
  const none = panel(withAutomations(buildSnapshot(NOW, { photo: false }), NOW), 'rules');
  assert.match(none, /No communication rules yet/);
  // What a save sends: the rule's own fields, nothing the window added.
  assert.deepEqual(ruleToSave({ ...s.records.find(r => r.id === 'rule-dm-jordan').data, updatedAt: 5 }), {
    id: 'rule-dm-jordan', enabled: true, targetKind: 'dm', targetRef: 'chat:chat-jordan', label: 'Jordan Lee', relevance: 'direct', topics: [],
    playbook: 'close-teammates', mode: 'auto', settleSecs: 45, deliveryShape: 'burst', confidenceThreshold: 0.85,
  });
});

test('the new rule dialog picks a chat, a channel, a sender or the fallback', () => {
  const s = twinSnapshot();
  // No rules yet, so every chat and channel is on offer (a target with a rule is left out: below).
  s.records = s.records.filter(r => r.kind !== 'comm_rule');
  const { pack } = twinContract();
  const ctx = { s, pack };
  // A 1:1 chat from the chats Connect knows.
  const dm = ruleForm({ targetKind: 'dm' }, ctx);
  assert.match(dm, /select[^>]*name="rule-kind"[^>]*data-action="automation-rule-form"/);
  assert.match(dm, /<option value="chat:chat-jordan"[^>]*>Jordan Lee<\/option>/);
  assert.doesNotMatch(dm, /chat-group/);
  assert.match(ruleForm({ targetKind: 'group' }, ctx), /<option value="chat:chat-group"[^>]*>Release crew<\/option>/);
  // A channel from the cached list; without it, a button that loads it.
  const channel = ruleForm({ targetKind: 'channel' }, ctx);
  assert.match(channel, /<option value="team-eng:chan-release"[^>]*>Engineering · #Release<\/option>/);
  const bare = buildSnapshot(NOW, { photo: false });
  assert.ok(tagWith(ruleForm({ targetKind: 'channel' }, { s: bare }), 'data-action="automation-load-channels"'));
  assert.match(ruleForm({ targetKind: 'channel', channelError: { message: 'Enable Teams channel read access first.', consent: 'channels' } }, { s: bare }), /Enable Teams channel read access first\.[^]*data-action="automation-consent"[^>]*data-cap="channels"/);
  assert.match(ruleForm({ targetKind: 'mail' }, ctx), /name="rule-target-mail"/);
  assert.match(ruleForm({ targetKind: 'dm' }, ctx), /<option value="close-teammates"/);
  // The form as native takes it.
  const f = fields => form({ 'rule-kind': 'dm', 'rule-mode': 'draft', 'rule-relevance': 'direct', 'rule-playbook': 'auto', 'rule-label': '', ...fields });
  assert.deepEqual(ruleDraft(f({ 'rule-target-chat': 'chat:chat-jordan' }), ctx), { targetKind: 'dm', targetRef: 'chat:chat-jordan', label: 'Jordan Lee', mode: 'draft', relevance: 'direct', playbook: 'auto', topics: [], enabled: true });
  assert.deepEqual(ruleDraft(f({ 'rule-kind': 'channel', 'rule-target-channel': 'team-eng:chan-release', 'rule-relevance': 'smart_topic', 'rule-topics': 'release, cutover', 'rule-mode': 'auto' }), ctx), {
    targetKind: 'channel', targetRef: 'team-eng:chan-release', label: 'Engineering · #Release', mode: 'auto', relevance: 'smart_topic', playbook: 'auto', topics: ['release', 'cutover'], enabled: true,
  });
  const mail = ruleDraft(f({ 'rule-kind': 'mail', 'rule-target-mail': ' @example.test ', 'rule-label': 'Stakeholders' }), ctx);
  assert.deepEqual([mail.targetRef, mail.label], ['@example.test', 'Stakeholders']);
  assert.equal(ruleDraft(f({ 'rule-kind': 'fallback_dm' }), ctx).targetRef, '*');
});

test('the new rule dialog names every chat it offers, starts on none, and leaves out chats that have a rule', () => {
  const s = twinSnapshot();
  const catalog = s.records.find(r => r.kind === 'catalog' && r.id === 'chats');
  const me = { userId: s.connection.userId, displayName: s.connection.displayName };
  // A chat whose only member is you (the other person left), one with no members but a message
  // from someone, and one nobody can name.
  catalog.data.values.push(
    { id: 'chat-left', chatType: 'oneOnOne', members: [me] },
    { id: 'chat-quiet', chatType: 'oneOnOne', members: [] },
    { id: 'chat-nameless', chatType: 'oneOnOne' },
  );
  s.records.push({ kind: 'message', id: 'msg-quiet', data: { channel: 'chat', chatId: 'chat-quiet', from: 'Robin Fox', isMine: false, text: 'hi' } });
  const dm = ruleForm({ targetKind: 'dm' }, { s });
  assert.match(dm, /<option value="" selected>Choose a chat…<\/option>/, 'nothing chosen for you');
  assert.match(dm, /<option value="chat:chat-quiet"[^>]*>Robin Fox<\/option>/, 'named by who wrote in it');
  assert.doesNotMatch(dm, /chat-left|chat-nameless/, 'a chat nobody can name is left out, not shown as its id');
  // Jordan's chat has a rule in the fixture: the dialog says so instead of offering a second one.
  assert.ok(ruleForTarget(s, 'dm', 'chat:chat-jordan'));
  assert.doesNotMatch(dm, /value="chat:chat-jordan"/);
  assert.match(dm, /1 chat has a rule already: change it in the rules list\./);
  assert.equal(ruleForTarget(s, 'dm', 'CHAT:CHAT-JORDAN')?.id, ruleForTarget(s, 'dm', 'chat:chat-jordan').id, 'a target matches in any case');
  assert.equal(ruleForTarget(s, 'group', 'chat:chat-jordan'), null, 'only the same kind');
});

test('Workflows: ten starter templates, the list, Read report and Inspect output', () => {
  assert.deepEqual(WORKFLOW_TEMPLATES.map(t => t.id), ['daily-9am', 'friday-wins', 'pre-meeting-dossier', 'post-meeting-tasks', 'chats-digest', 'budget-requests', 'client-support', 'relevant-only', 'morning-briefing', 'custom']);
  const s = twinSnapshot();
  const html = panel(s, 'workflows');
  for (const t of WORKFLOW_TEMPLATES) assert.ok(tagWith(html, `data-action="automation-template"[^>]*data-id="${t.id}"`), t.id);
  assert.match(html, /data-tab="auto-list" aria-selected="true"[^>]*>[^]*?<span>Workflows<\/span><span class="ws-tab-count">4<\/span>/);
  // A workflow whose latest run is a report opens it; every latest run opens in the inspector.
  assert.ok(tagWith(html, 'data-action="open-report"[^>]*data-id="run-report-daily"'));
  assert.ok(tagWith(html, 'data-action="inspect-event"[^>]*data-id="run-report-daily"'));
  assert.ok(tagWith(html, 'data-action="inspect-event"[^>]*data-id="run-2"'), 'Morning brief’s latest run');
  assert.equal(tagWith(html, 'data-action="open-report"[^>]*data-id="run-2"'), '', 'no report to read');
  // Each template is a workflow native would save, ready to round-trip through the editor.
  // The chats digest asks for its chats first, in the pre-check (`editorProblems`), not here.
  const digest = WORKFLOW_TEMPLATES.find(t => t.id === 'chats-digest');
  assert.equal(toAutomation(draftFromAutomation(digest.automation)).read.chats, undefined);
  for (const t of WORKFLOW_TEMPLATES) {
    const picks = { 'chats-digest': { read: { chats: ['19:llm@thread.v2'], chatsDays: 1 } }, 'client-support': { trigger: { ...t.automation.trigger, channelPatterns: [{ teams: ['Acme'], match: 'ends_with', text: 'support' }] } }, 'relevant-only': { read: { channels: ['acme:general'] } }, 'morning-briefing': { briefing: { sections: (t.automation.briefing?.sections || []).map(x => (x.source.flow != null ? { ...x, source: { flow: 'flow-1' } } : x)) } } };
    const automation = { ...t.automation, ...(picks[t.id] || {}) };
    const saved = toAutomation(draftFromAutomation(automation));
    assert.equal(saved.templateId, t.id === 'custom' ? undefined : t.id, t.id);
    assert.ok(t.id === 'custom' || (saved.name && (t.id === 'client-support' || saved.prompt.length > 20)), t.id);
    assert.deepEqual(toAutomation(draftFromAutomation(saved)), saved, t.id);
  }
  // The empty list points at the templates above it.
  assert.match(panel(buildSnapshot(NOW, { photo: false }), 'workflows'), /No workflows yet/);
});

// Each family of the trigger builder, as native's `Trigger` serialises it.
const WORKFLOWS = {
  scheduleTime: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '09:00' },
  scheduleInterval: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '09:00', everyMins: 60, windowEnd: '19:00' },
  intervalAllDay: { kind: 'schedule', days: [6, 7], time: '10:00', everyMins: 240 },
  mail: { kind: 'event', event: 'mail_from', senders: ['@example.test'], keywords: ['budget'], unansweredMins: 30 },
  dm: { kind: 'event', event: 'chat_from', senders: ['Jordan Lee'], keywords: [], scope: 'dm', mentionOrName: true },
  group: { kind: 'event', event: 'chat_from', senders: ['Priya Natarajan'], keywords: [], scope: 'group' },
  channel: { kind: 'event', event: 'channel_message', senders: [], channels: ['team-eng:chan-release'], keywords: ['cutover'], mentionOrName: true },
  critical: { kind: 'event', event: 'critical', senders: [], keywords: [], scope: 'mail' },
  meetingSoon: { kind: 'event', event: 'meeting_soon', senders: [], keywords: ['review'], beforeMins: 30 },
  meetingEnded: { kind: 'event', event: 'meeting_ended', senders: [], keywords: [] },
  transcript: { kind: 'event', event: 'meeting_transcript_ready', senders: [], keywords: ['planning'] },
  flagged: { kind: 'event', event: 'message_flagged', senders: ['@example.test'], keywords: [], scope: 'mail', unansweredMins: 120 },
  overdue: { kind: 'event', event: 'task_overdue', senders: [], keywords: [], scope: 'mine' },
  manual: { kind: 'manual' },
};
const READ_OFF = { calendarToday: false, calendarWeek: false, calendarPrep: false, needsReply: false, waiting: false, overnightMessages: false, triggerConversation: false, mailFromSenderDays: 0, commitmentsNotes: false, tasksDue: false, tasksCompletedDays: 0, twinActivity: false, knowledgeVault: false };
const DELIVER_TODAY = { report: false, today: true, notify: false, draftReply: false, createTasks: false, stageVaultNote: false };
const v2 = (trigger, extra = {}) => ({
  id: 'auto-x', name: 'Workflow', enabled: true, trigger, read: READ_OFF,
  prompt: 'Do the thing.', ai: { profile: null, model: null }, capUsd: null, deliver: DELIVER_TODAY, catchUp: false, ...extra,
});

test('the trigger builder round-trips every family to native’s Trigger JSON and back', () => {
  for (const [name, trigger] of Object.entries(WORKFLOWS)) {
    const a = v2(trigger);
    assert.deepEqual(toAutomation(draftFromAutomation(a)), a, name);
  }
  // Reads, writes, the report's category and folders survive too.
  const rich = v2(WORKFLOWS.dm, {
    read: { ...READ_OFF, triggerConversation: true, mailFromSenderDays: 7, tasksCompletedDays: 7, twinActivity: true, knowledgeVault: true, calendarWeek: true, extraRefDirs: ['/work/notes'] },
    deliver: { report: true, today: true, notify: true, draftReply: false, writeReplyMode: 'ask_approval', createTasks: true, stageVaultNote: true },
    category: 'custom', templateId: 'sla-watchdog', capUsd: 0.5, ai: { profile: 'codemie:prod', model: 'claude-haiku-4-5' },
  });
  assert.deepEqual(toAutomation(draftFromAutomation(rich)), rich);
  const post = v2(WORKFLOWS.scheduleTime, { deliver: { ...DELIVER_TODAY, report: true, writeReplyMode: 'auto_confident', postTarget: 'chat:chat-group' }, catchUp: true });
  assert.deepEqual(toAutomation(draftFromAutomation(post)), post);
  // A saved v1 automation (no v2 fields) loads and saves with every v2 field off.
  const v1 = automationContract().automation.event.data;
  assert.deepEqual(toAutomation(draftFromAutomation(v1)).trigger, { kind: 'event', event: 'mail_from', senders: v1.trigger.senders, keywords: ['budget'] });
  assert.equal(v1.trigger.senders.length, 2);
  // The editor's form for each family gives the same workflow back.
  const ctx = { zone: 'UTC', ai: AI };
  for (const [name, trigger] of Object.entries(WORKFLOWS)) {
    const html = automationEditor(draftFromAutomation(v2(trigger)), ctx);
    assert.deepEqual(toAutomation(editorDraft(formOf(html))), v2(trigger), name);
  }
  const richHtml = automationEditor(draftFromAutomation(rich), ctx);
  assert.deepEqual(toAutomation(editorDraft(formOf(richHtml))), rich, 'reads and writes through the form');
  // The family switch, one button per family.
  const html = automationEditor(draftFromAutomation(v2(WORKFLOWS.flagged)), ctx);
  for (const family of ['schedule', 'message', 'meeting', 'flag', 'manual']) assert.ok(tagWith(html, `data-action="automation-kind"[^>]*data-kind="${family}"`), family);
  assert.match(tagWith(html, 'data-kind="flag"'), /aria-pressed="true"/);
  // Numbers that aren't numbers never reach native.
  assert.throws(() => toAutomation({ ...draftFromAutomation(v2(WORKFLOWS.scheduleInterval)), everyMins: 'often' }), err => err.field === 'everyMins' && /between 15 and 720 minutes/.test(err.message));
  assert.throws(() => toAutomation({ ...draftFromAutomation(v2(WORKFLOWS.meetingSoon)), beforeMins: '' }), err => err.field === 'beforeMins');
});

test('a mail trigger’s recipient filter and keyword scope: defaults omitted, chosen values saved and read back (AC1, AC2)', () => {
  const ctx = { zone: 'UTC', ai: AI };
  // Default (Anywhere, subject and body): round-trips with nothing added to the saved trigger.
  const base = v2(WORKFLOWS.mail);
  const draft = draftFromAutomation(base);
  assert.deepEqual([draft.recipientFilter, draft.keywordScope], ['anywhere', 'subject_and_body']);
  assert.deepEqual(toAutomation(draft), base);
  const baseHtml = automationEditor(draft, ctx);
  assert.match(baseHtml, /<option value="anywhere" selected>Anywhere<\/option>/);
  assert.doesNotMatch(tagWith(baseHtml, 'name="auto-keyword-scope"'), /\bchecked\b/);

  // A chosen filter and subject-only match: saved, shown and sent through `automation_save` (mutate).
  const filtered = v2({ ...WORKFLOWS.mail, recipientFilter: 'to_or_cc', keywordScope: 'subject' });
  const filteredDraft = draftFromAutomation(filtered);
  assert.deepEqual([filteredDraft.recipientFilter, filteredDraft.keywordScope], ['to_or_cc', 'subject']);
  assert.deepEqual(toAutomation(filteredDraft), filtered);
  const html = automationEditor(filteredDraft, ctx);
  assert.match(html, /Only when I’m in/);
  assert.match(html, /<option value="to_or_cc" selected>To or Cc<\/option>/);
  assert.match(tagWith(html, 'name="auto-keyword-scope"'), /\bchecked\b/);
  // The form a browser would send back gives the same automation.
  assert.deepEqual(toAutomation(editorDraft(formOf(html))), filtered, 'round-trips through the rendered form');

  // Valid only on mail triggers: a chat trigger never writes these fields, whatever the draft holds.
  const chatDraft = { ...draftFromAutomation(v2(WORKFLOWS.dm)), recipientFilter: 'to', keywordScope: 'subject' };
  const chatSaved = toAutomation(chatDraft);
  assert.equal(chatSaved.trigger.recipientFilter, undefined);
  assert.equal(chatSaved.trigger.keywordScope, undefined);
});

test('a message trigger’s pattern filters round-trip through the draft, the editor form and the saved record', () => {
  const ctx = { zone: 'UTC', ai: AI };
  const { automation } = contract('automation-patterns');
  assert.deepEqual(automation.data.trigger.patterns, [
    { field: 'subject', pattern: 'invoice \\d+' },
    { field: 'sender', pattern: 'no-?reply', negate: true },
  ]);
  const draft = draftFromAutomation(automation.data);
  assert.deepEqual(draft.patterns, [
    { field: 'subject', pattern: 'invoice \\d+', negate: false },
    { field: 'sender', pattern: 'no-?reply', negate: true },
  ]);
  assert.deepEqual(toAutomation(draft).trigger.patterns, automation.data.trigger.patterns);
  const html = automationEditor(draft, ctx);
  assert.match(tagWith(html, 'name="auto-pattern-0-text"'), /value="invoice \\d\+"/);
  assert.match(tagWith(html, 'name="auto-pattern-1-negate"'), /\bchecked\b/);
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).trigger.patterns, automation.data.trigger.patterns, 'round-trips through the rendered form');
  // A blank row is offered for the next filter and saves nothing.
  assert.match(html, /name="auto-pattern-2-text"/);
  // No filters: nothing added to the saved trigger.
  const plain = v2(WORKFLOWS.mail);
  assert.equal(toAutomation(draftFromAutomation(plain)).trigger.patterns, undefined);
  assert.deepEqual(toAutomation(draftFromAutomation(plain)), plain);
  // Valid only on a message trigger: a meeting trigger never writes them.
  const meeting = { ...draftFromAutomation(v2(WORKFLOWS.meetingSoon)), patterns: draft.patterns };
  assert.equal(toAutomation(meeting).trigger.patterns, undefined);
});

test('match by meaning is off by default and round-trips through the draft, the editor form and the saved record', () => {
  const ctx = { zone: 'UTC', ai: AI };
  const { automation } = contract('automation-meaning');
  assert.deepEqual(automation.data.meaning, { description: 'Someone asks me to approve a budget', examples: ['Please approve the Q3 budget'] });
  const draft = draftFromAutomation(automation.data);
  assert.equal(draft.meaningOn, true);
  assert.deepEqual(toAutomation(draft).meaning, automation.data.meaning);
  const html = automationEditor(draft, ctx);
  assert.match(tagWith(html, 'name="auto-meaning-on"'), /\bchecked\b/);
  assert.match(html, /Match by meaning/);
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).meaning, automation.data.meaning, 'round-trips through the rendered form');
  // Up to five example rows; blank ones save nothing.
  assert.match(html, /name="auto-meaning-example-4"/);
  assert.doesNotMatch(html, /name="auto-meaning-example-5"/);
  // Off by default: a flow without it saves no `meaning`, and the switch is off.
  const plain = v2(WORKFLOWS.mail);
  const off = draftFromAutomation(plain);
  assert.equal(off.meaningOn, false);
  assert.equal(toAutomation(off).meaning, undefined);
  assert.deepEqual(toAutomation(off), plain);
  assert.doesNotMatch(tagWith(automationEditor(off, ctx), 'name="auto-meaning-on"'), /\bchecked\b/);
  // Switched off, the description is kept in the draft but not saved.
  assert.equal(toAutomation({ ...draft, meaningOn: false }).meaning, undefined);
  // Mail, chat and channel triggers only: a meeting trigger never writes it.
  const meeting = { ...draftFromAutomation(v2(WORKFLOWS.meetingSoon)), meaningOn: true, meaningDescription: 'x', meaningExamples: [] };
  assert.equal(toAutomation(meeting).meaning, undefined);
});

test('the editor shows a workflow’s outcomes as editable cards, with “Ask me first” the only send setting (AC8)', () => {
  const ctx = { zone: 'UTC', ai: AI };
  const outcomes = [
    { id: 'approve', name: 'Approve', when: 'Ann asks for 500 or less.', replyInstruction: 'Confirm the amount and thank them.', sendMode: 'ask_approval' },
    {
      id: 'escalate', name: 'Escalate', when: 'Ann asks for more than 500.', replyInstruction: 'Say Taylor will follow up.',
      sendMode: 'ask_approval', mention: { name: 'Dana Fox', email: 'dana@example.test' },
    },
  ];
  const automation = { ...v2(WORKFLOWS.mail), outcomes };
  const draft = draftFromAutomation(automation);
  assert.deepEqual(draft.outcomes, outcomes);
  const html = automationEditor(draft, ctx);
  // No editable "Reply or post" / "Sending" controls for a workflow with outcomes.
  assert.doesNotMatch(html, /name="auto-reply"/);
  assert.doesNotMatch(html, /name="auto-reply-mode"/);
  assert.doesNotMatch(html, /name="auto-post-target"/);
  // Each outcome, editable.
  assert.match(tagWith(html, 'id="auto-outcome-0-name"'), /value="Approve"/);
  assert.match(html, /id="auto-outcome-1-when"[^>]*>Ann asks for more than 500\.<\/textarea>/);
  assert.match(html, /<option value="[^"]*" selected>Dana Fox \(dana@example\.test\)<\/option>/);
  // The send setting is per card: "Ask me first" is chosen, "Send automatically" is offered.
  assert.match(outcomeCard(html, 0), /<option value="ask_approval" selected>Ask me first<\/option>/);
  assert.match(outcomeCard(html, 0), /<option value="auto_confident">Send automatically<\/option>/);
  // Saving (an unrelated field, through this same form) keeps the outcomes and never writes the
  // old reply fields alongside them (the backend rejects both together).
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.deepEqual(saved, automation);
  assert.equal(saved.deliver.writeReplyMode, undefined);
  assert.equal(saved.deliver.postTarget, undefined);
  assert.equal(saved.deliver.draftReply, false);
  const renamed = toAutomation({ ...editorDraft(formOf(html)), name: 'Renamed' });
  assert.deepEqual(renamed.outcomes, outcomes);

  // An old workflow, with no outcomes, behaves exactly as before (AC10): no Outcomes step,
  // and the normal reply controls are there.
  const old = automationEditor(draftFromAutomation(v2(WORKFLOWS.mail)), ctx);
  assert.doesNotMatch(old, /auto-outcome-0-send/);
  assert.match(old, /name="auto-reply"/);
});

const CHECKS_OFFERED = [
  { plugin: 'approved', id: 'project_exists', label: 'Project exists', input: { name: 'code', description: 'The CodeMie project code' } },
  { plugin: 'approved', id: 'budget_ok', label: 'Budget under cap', input: { name: 'amount', description: 'The requested amount' } },
  { plugin: 'approved', id: 'owner_known', label: 'Owner known', input: { name: 'owner', description: 'Who owns the project' } },
];

test('the editor’s Checks section offers a toggle per check, keeps an unavailable saved one, and disables the next once 3 are on (DESIGN item 9)', () => {
  const outcomes = [{ id: 'approve', name: 'Approve', when: 'Ann asks for 500 or less.', replyInstruction: 'Confirm.', sendMode: 'ask_approval' }];
  const checks = [{ plugin: 'approved', id: 'project_exists' }, { plugin: 'gone', id: 'legacy_check' }];
  const automation = { ...v2(WORKFLOWS.mail), outcomes, checks };
  const draft = draftFromAutomation(automation);
  assert.deepEqual(draft.checks, checks);
  const ctx = { zone: 'UTC', ai: AI, checks: CHECKS_OFFERED };
  const html = automationEditor(draft, ctx);
  // Each offered check: its label and the plugin's input description.
  assert.match(html, /Project exists/);
  assert.match(html, /The CodeMie project code/);
  assert.match(html, /Budget under cap/);
  assert.match(html, /The requested amount/);
  assert.match(html, /Owner known/);
  // The saved check is on; the one offered but not chosen is off and not disabled yet (2 of 3 on).
  assert.match(checkToggle(html, 'approved', 'project_exists'), /\bchecked\b/);
  assert.doesNotMatch(checkToggle(html, 'approved', 'budget_ok'), /\bchecked\b/);
  assert.doesNotMatch(checkToggle(html, 'approved', 'budget_ok'), /\bdisabled\b/);
  // A saved check whose plugin is gone: shown as unavailable, on, and can still be turned off.
  assert.match(html, /legacy_check \(unavailable\)/);
  assert.match(checkToggle(html, 'gone', 'legacy_check'), /\bchecked\b/);
  assert.doesNotMatch(checkToggle(html, 'gone', 'legacy_check'), /\bdisabled\b/);
  // Saving round-trips both pairs.
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.deepEqual(new Set(saved.checks.map(c => `${c.plugin}:${c.id}`)), new Set(['approved:project_exists', 'gone:legacy_check']));

  // A third one turned on (CHECKS_MAX): the one still off is now disabled; the ones already on stay enabled.
  assert.equal(CHECKS_MAX, 3);
  const threeOn = { ...automation, checks: [...checks, { plugin: 'approved', id: 'budget_ok' }] };
  const html3 = automationEditor(draftFromAutomation(threeOn), ctx);
  assert.match(checkToggle(html3, 'approved', 'owner_known'), /\bdisabled\b/);
  assert.doesNotMatch(checkToggle(html3, 'approved', 'project_exists'), /\bdisabled\b/);
  assert.doesNotMatch(checkToggle(html3, 'approved', 'budget_ok'), /\bdisabled\b/);

  // No outcomes: no Checks section (checks only apply to workflows with outcomes).
  const noOutcomes = automationEditor(draftFromAutomation(v2(WORKFLOWS.mail)), ctx);
  assert.doesNotMatch(noOutcomes, /id="auto-checks-section"/);

  // No offered checks and none saved, the Check step just added: it appears, with a line saying so.
  const empty = automationEditor(draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes }), { zone: 'UTC', ai: AI, checks: [], editor: { ...newEditorState(), added: new Set(['check']) } });
  assert.match(empty, /id="auto-checks-section"/);
  assert.match(empty, /No approved plugin offers a check yet\./);
});

test('library checks of the four kinds and a saved set round-trip through the draft, the editor form and the saved record', () => {
  const outcomes = [{ id: 'approve', name: 'Approve', when: 'Ann asks for 500 or less.', replyInstruction: 'Confirm.', sendMode: 'ask_approval' }];
  const { checkSet, libraryChecks } = contract('check-set');
  const inline = checkSet.data.checks;
  const saved = [...libraryChecks, ...inline];
  const automation = { ...v2(WORKFLOWS.mail), outcomes, libraryChecks: saved };
  const draft = draftFromAutomation(automation);
  assert.deepEqual(draft.libraryChecks, saved);
  assert.deepEqual(toAutomation(draft).libraryChecks, saved);
  const ctx = { zone: 'UTC', ai: AI, checks: [], checkSets: [{ id: 'set-finance', name: 'Finance basics' }] };
  const html = automationEditor(draft, ctx);
  assert.match(html, /id="auto-library-section"/);
  // The set is picked by id from the existing sets; each kind shows its own fields.
  assert.match(tagWith(html, 'name="auto-lib-0-set"'), /<select/);
  assert.match(html, /<option value="set-finance" selected>Finance basics<\/option>/);
  assert.match(tagWith(html, 'name="auto-lib-2-pattern"'), /value="INV-\\d\+"/);
  assert.match(tagWith(html, 'name="auto-lib-3-absent"'), /\bchecked\b/);
  assert.match(tagWith(html, 'name="auto-lib-4-label"'), /value="Cost center"/);
  assert.match(html, /name="auto-lib-6-instruction"[^>]*>Is the request polite\?<\/textarea>/);
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).libraryChecks, saved, 'round-trips through the rendered form');
  // A blank row offers the next check and saves nothing; a new row's id comes from its name.
  assert.match(html, /name="auto-lib-7-kind"/);
  const fresh = draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes });
  const added = { ...fresh, libraryChecks: [{ kind: 'field', name: 'PO number', label: 'PO' }] };
  assert.deepEqual(toAutomation(editorDraft(formOf(automationEditor(added, ctx)))).libraryChecks,
    [{ id: 'po-number', name: 'PO number', kind: 'field', label: 'PO' }]);
  // The Check step's header names the set as the picker does, never by its id.
  const checkHead = h => railTitle(h, 'check').replace(/^Check: /, '');
  assert.match(checkHead(html), /^Set Finance basics · /);
  assert.match(checkHead(automationEditor(draft, { ...ctx, checkSets: [] })), /^Check set not found · /);
  // No set list yet: the set id is typed.
  assert.match(tagWith(automationEditor(draft, { ...ctx, checkSets: null }), 'name="auto-lib-0-set"'), /value="set-finance"/);
  assert.match(checkHead(automationEditor(draft, { ...ctx, checkSets: null })), /^Saved check set · /);
  // None configured: nothing saved, the plain record unchanged.
  assert.equal(toAutomation(fresh).libraryChecks, undefined);
  // Native names a library check's field: the error shows at that row.
  assert.deepEqual(errorTarget({ code: 'validation', field: 'libraryChecks[2].pattern', message: 'bad' }, draft), { field: 'auto-lib-2-pattern', message: 'bad' });
});

test('the Checks section reads the native `list_checks` answer (contract fixture): label, input description, and the toggle round-trips {plugin, id}', () => {
  const offered = contract('plugins-list-checks').checks;
  assert.ok(offered.length > 0);
  const outcomes = [{ id: 'approve', name: 'Approve', when: 'Ann asks for 500 or less.', replyInstruction: 'Confirm.', sendMode: 'ask_approval' }];
  const ctx = { zone: 'UTC', ai: AI, checks: offered };
  // None chosen yet: the Check step shows once added (+ Add step → Check).
  const off = automationEditor(draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes, checks: [] }), { ...ctx, editor: { ...newEditorState(), added: new Set(['check']) } });
  for (const c of offered) {
    assert.match(off, new RegExp(c.label));
    assert.match(off, new RegExp(c.input.description));
    assert.ok(checkToggle(off, c.plugin, c.id), `a toggle for ${c.plugin}:${c.id}`);
    assert.doesNotMatch(checkToggle(off, c.plugin, c.id), /\bchecked\b/);
  }
  assert.doesNotMatch(off, /\(unavailable\)/);
  assert.deepEqual(toAutomation(editorDraft(formOf(off))).checks ?? [], []);
  // Turned on: saving gives back exactly the offered {plugin, id}.
  const [first] = offered;
  const on = automationEditor(draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes, checks: [{ plugin: first.plugin, id: first.id }] }), ctx);
  assert.match(checkToggle(on, first.plugin, first.id), /\bchecked\b/);
  assert.doesNotMatch(on, /\(unavailable\)/);
  assert.deepEqual(toAutomation(editorDraft(formOf(on))).checks, [{ plugin: first.plugin, id: first.id }]);
});

// ---------------------------------------------------------------- the step pipeline (workflow-editor-ai)

/** The steps the rail lists (the steps in use), in order; Describe the flow is not one of them. */
const shownSteps = html => [...html.matchAll(/<button\b[^>]*\brole="option"[^>]*\bdata-step="([a-z]+)"/g)].map(m => m[1]).filter(k => k !== 'describe');
/** One step's markup, from its `<section>` to its closing `</section>`. */
function stepOf(html, key) {
  const at = html.indexOf(`id="auto-step-${key}"`);
  if (at < 0) return '';
  return html.slice(html.lastIndexOf('<section', at), html.indexOf('</section>', at));
}
/** A rail option's title as text (tags dropped), '' when the rail does not list the step. */
function railTitle(html, key) {
  const at = html.search(new RegExp(`<button\\b[^>]*role="option"[^>]*data-step="${key}"`));
  if (at < 0) return '';
  const option = html.slice(at, html.indexOf('</button>', at));
  const title = option.indexOf('class="ws-auto-rail-title"');
  return unescape(option.slice(option.indexOf('>', title) + 1).replace(/<[^>]+>/g, '')).trim();
}
/** One outcome card's markup (`auto-outcome-<i>`). */
function outcomeCard(html, i) {
  const at = html.indexOf(`id="auto-outcome-${i}"`);
  if (at < 0) return '';
  return html.slice(html.lastIndexOf('<', at), html.indexOf('</article>', at));
}
/** The steps "+ Add step" offers. */
const addable = html => [...html.matchAll(/data-action="automation-add-step"[^>]*data-step="([a-z]+)"/g)].map(m => m[1]);
const OUTCOMES = [
  { id: 'approve', name: 'Approve', when: 'Ann asks for 500 or less.', replyInstruction: 'Confirm the amount.', sendMode: 'ask_approval' },
  { id: 'escalate', name: 'Escalate', when: 'More than 500.', replyInstruction: 'Say Dana will follow up.', sendMode: 'ask_approval', mention: { name: 'Dana Fox', email: 'dana@example.test' } },
];

test('pipeline_shows_only_when_read_do_for_a_daily_today_workflow', () => {
  // AC5: Weekdays 09:00 → read chats → a card on Today.
  const daily = v2(WORKFLOWS.scheduleTime, { read: { ...READ_OFF, chats: ['19:ann@unq'], chatsDays: 1 } });
  const chats = [{ id: '19:ann@unq', label: 'Ann Lee', type: 'oneOnOne' }];
  const html = automationEditor(draftFromAutomation(daily), { zone: 'UTC', ai: AI, chats, editor: newEditorState() });
  assert.deepEqual(shownSteps(html), ['when', 'read', 'do']);
  // Describe the flow sits above the pipeline, with Build steps.
  assert.match(html, /Describe the flow/);
  assert.ok(html.indexOf('Describe the flow') < html.indexOf('data-step="when"'));
  assert.ok(tagWith(html, 'data-action="automation-build"'), 'a Build button');
  assert.match(html, /✦ Build steps/);
  // Each step has a sentence title, in the rail and over its form.
  assert.equal(railTitle(html, 'when'), 'When: weekdays at 09:00');
  assert.equal(railTitle(html, 'read'), 'Read: 1 Teams chat');
  assert.equal(railTitle(html, 'do'), 'Do: a card on Today');
  assert.match(stepOf(html, 'when'), /weekdays at 09:00/);
  // The instructions and Claude sit in Do when there is no Decide step.
  assert.match(stepOf(html, 'do'), /id="auto-prompt"/);
  // Saved exactly as today.
  assert.deepEqual(toAutomation(editorDraft(formOf(html))), daily);
  // Without an editor object (old callers) it renders the same pipeline.
  assert.deepEqual(shownSteps(automationEditor(draftFromAutomation(daily), { zone: 'UTC', ai: AI, chats })), ['when', 'read', 'do']);
});

test('build_filled_senders_show_the_name_beside_the_address_and_unknown_chats_flag_read', () => {
  const people = [{ name: 'Maria Finance', address: 'maria@example.test' }];
  const draft = draftFromAutomation({ ...v2(WORKFLOWS.mail), trigger: { ...v2(WORKFLOWS.mail).trigger, senders: ['MARIA@example.test', '@example.test'] } });
  const unresolved = [{ field: 'read', index: 1, hint: 'Description said a chat that isn’t in your list: chat-x' }];
  const html = unescape(automationEditor(draft, { zone: 'UTC', ai: AI, editor: { ...newEditorState(), people, unresolved } }));
  assert.match(stepOf(html, 'match'), /Maria Finance <maria@example\.test>/, 'the name beside the address');
  assert.doesNotMatch(stepOf(html, 'match'), /<@example\.test>/, 'a domain has no name');
  assert.ok(shownSteps(html).includes('read'), 'an unknown chat flags the Read step');
  assert.match(stepOf(html, 'read'), /chat-x/);
});

test('add_step_offers_check_and_outcomes_only_for_mail', () => {
  const ctx = { zone: 'UTC', ai: AI, editor: newEditorState() };
  const schedule = automationEditor(draftFromAutomation(v2(WORKFLOWS.scheduleTime)), ctx);
  assert.deepEqual(shownSteps(schedule), ['when', 'do']);
  assert.match(schedule, /<span>Add step<\/span>/);
  assert.doesNotMatch(schedule, /\+ Add step/);
  assert.deepEqual(addable(schedule), ['read', 'briefing']);
  assert.ok(!shownSteps(schedule).includes('track'), 'no Track step on a schedule');
  assert.deepEqual(addable(automationEditor(draftFromAutomation(v2(WORKFLOWS.dm)), ctx)), ['read', 'track']);
  // A mail trigger: Match shows, and Read, Check and Outcomes can be added.
  const mail = automationEditor(draftFromAutomation(v2(WORKFLOWS.mail)), ctx);
  assert.deepEqual(shownSteps(mail), ['when', 'match', 'do']);
  assert.deepEqual(addable(mail), ['read', 'check', 'outcomes', 'track']);
  // A step just added shows (empty) and is no longer offered.
  const added = automationEditor(draftFromAutomation(v2(WORKFLOWS.mail)), { ...ctx, checks: [], editor: { ...newEditorState(), added: new Set(['check', 'read']) } });
  assert.deepEqual(shownSteps(added), ['when', 'match', 'read', 'check', 'do']);
  assert.deepEqual(addable(added), ['outcomes', 'track']);
  // With outcomes: Decide and Outcomes show before Do.
  const withOutcomes = automationEditor(draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes: OUTCOMES }), ctx);
  assert.deepEqual(shownSteps(withOutcomes), ['when', 'match', 'decide', 'outcomes', 'do']);
  assert.match(withOutcomes, /data-action="automation-add-outcome"/);
  assert.equal(count(withOutcomes, /data-action="automation-remove-outcome"/g), 2);
});

test('outcome_cards_round_trip_through_formdata', () => {
  const automation = { ...v2(WORKFLOWS.mail), outcomes: OUTCOMES };
  const html = automationEditor(draftFromAutomation(automation), { zone: 'UTC', ai: AI, editor: newEditorState() });
  for (const part of ['name', 'when', 'reply', 'mention']) assert.match(html, new RegExp(`name="auto-outcome-1-${part}"`), part);
  assert.match(html, /<input type="hidden" name="auto-outcome-0-id" value="approve">/);
  assert.deepEqual(toAutomation(editorDraft(formOf(html))), automation);
  // Edited in the form: what the person typed is saved, ids kept, the mention cleared.
  const edited = editorDraft(form({
    'auto-family': 'message', 'auto-event-message': 'mail_from', 'auto-senders': '@example.test',
    'auto-outcome-0-id': 'approve', 'auto-outcome-0-name': 'All good', 'auto-outcome-0-when': 'Fine.', 'auto-outcome-0-reply': 'Approve it.', 'auto-outcome-0-mention': '',
    'auto-outcome-1-id': 'escalate', 'auto-outcome-1-name': 'Escalate', 'auto-outcome-1-when': 'Big.', 'auto-outcome-1-reply': 'Hand over.',
    'auto-outcome-1-mention': JSON.stringify({ name: 'Dana Fox', email: 'dana@example.test' }),
  }));
  assert.deepEqual(edited.outcomes, [
    { id: 'approve', name: 'All good', when: 'Fine.', replyInstruction: 'Approve it.', sendMode: 'ask_approval' },
    { id: 'escalate', name: 'Escalate', when: 'Big.', replyInstruction: 'Hand over.', sendMode: 'ask_approval', mention: { name: 'Dana Fox', email: 'dana@example.test' } },
  ]);
});

test('adding_outcomes_clears_report_reply_and_post_target', () => {
  const mail = v2(WORKFLOWS.mail, { deliver: { ...DELIVER_TODAY, report: true, createTasks: true, writeReplyMode: 'ask_approval', postTarget: 'chat:chat-group' }, category: 'custom' });
  const draft = draftFromAutomation(mail);
  assert.equal(draft.reply, 'post');
  const added = withOutcomeAdded(draft);
  assert.equal(added.outcomes.length, 1);
  assert.equal(added.outcomes[0].id, 'outcome-1');
  assert.equal(added.outcomes[0].sendMode, 'ask_approval');
  assert.deepEqual([added.deliver.report, added.deliver.createTasks, added.reply, added.postTarget, added.both], [false, false, 'off', '', false]);
  // Through the rendered form: no hidden report, reply or post reaches native.
  const html = automationEditor(added, { zone: 'UTC', ai: AI, editor: newEditorState() });
  assert.doesNotMatch(html, /data-deliver="report"/);
  assert.doesNotMatch(html, /data-deliver="createTasks"/);
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.equal(saved.deliver.report, false);
  assert.equal(saved.deliver.createTasks, false);
  assert.equal(saved.deliver.writeReplyMode, undefined);
  assert.equal(saved.deliver.postTarget, undefined);
  assert.equal(saved.outcomes.length, 1);
  // A minted id never collides with one the workflow has.
  assert.equal(withOutcomeAdded({ ...draft, outcomes: [{ ...OUTCOMES[0], id: 'outcome-2' }, OUTCOMES[1]] }).outcomes[2].id, 'outcome-3');
  assert.equal(withOutcomeAdded({ ...draft, outcomes: OUTCOMES }).outcomes[2].id, 'outcome-1');
});

test('do_step_with_outcomes_shows_only_today_notify_vault', () => {
  const ctx = { zone: 'UTC', ai: AI, editor: newEditorState() };
  const html = automationEditor(draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes: OUTCOMES }), ctx);
  const doStep = stepOf(html, 'do');
  for (const key of ['today', 'notify', 'stageVaultNote']) assert.match(doStep, new RegExp(`data-deliver="${key}"`), key);
  for (const key of ['report', 'createTasks']) assert.doesNotMatch(doStep, new RegExp(`data-deliver="${key}"`), key);
  assert.doesNotMatch(doStep, /name="auto-reply"|name="auto-reply-mode"|name="auto-post-target"/);
  // The instructions and Claude move to Decide.
  assert.match(stepOf(html, 'decide'), /id="auto-prompt"/);
  assert.match(stepOf(html, 'decide'), /name="auto-profile"/);
  assert.doesNotMatch(doStep, /id="auto-prompt"/);
  // Without outcomes Do holds every delivery as today.
  const plain = stepOf(automationEditor(draftFromAutomation(v2(WORKFLOWS.mail)), ctx), 'do');
  assert.match(plain, /data-deliver="report"/);
  assert.match(plain, /name="auto-reply"/);
});

test('send_mode_is_per_outcome_and_defaults_to_ask_me_first', () => {
  const html = automationEditor(draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes: OUTCOMES }), { zone: 'UTC', ai: AI, editor: newEditorState() });
  assert.doesNotMatch(html, /id="auto-outcomes-send"/, 'no single flow-wide setting');
  for (const i of [0, 1]) assert.match(outcomeCard(html, i), /<select[^>]*name="auto-outcome-\d-send"[^>]*>\s*<option value="ask_approval" selected>Ask me first<\/option>/);
  assert.ok(toAutomation(editorDraft(formOf(html))).outcomes.every(o => o.sendMode === 'ask_approval'));
});

test('error_outcomes_1_targets_second_outcome_card', () => {
  const draft = draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes: OUTCOMES });
  const message = 'Write when this outcome applies.';
  const target = errorTarget({ code: 'validation', field: 'outcomes.1', message }, draft);
  assert.deepEqual(target, { field: 'auto-outcome-1', message });
  assert.deepEqual(errorTarget({ code: 'validation', field: 'outcomes.0', message: 'x' }, draft), { field: 'auto-outcome-0', message: 'x' });
  // An outcome the form doesn't have can't hold it: the dialog's own error line.
  assert.equal(errorTarget({ code: 'validation', field: 'outcomes.5', message }, draft), null);
  const html = automationEditor(draft, { zone: 'UTC', ai: AI, editor: newEditorState(), error: target });
  assert.match(outcomeCard(html, 1), /id="auto-outcome-1-error"[^>]*>Write when this outcome applies\./);
  assert.doesNotMatch(outcomeCard(html, 0), /ws-field-error/);
});

test('checks_error_targets_check_card', () => {
  const draft = draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes: OUTCOMES, checks: [{ plugin: 'approved', id: 'project_exists' }] });
  const message = 'Use up to 3 checks.';
  const target = errorTarget({ code: 'validation', field: 'checks', message }, draft);
  assert.deepEqual(target, { field: 'auto-step-check', message });
  assert.equal(errorTarget({ code: 'validation', field: 'checks', message }, { ...draft, checks: [] }), null);
  const html = automationEditor(draft, { zone: 'UTC', ai: AI, checks: CHECKS_OFFERED, editor: newEditorState(), error: target });
  assert.match(stepOf(html, 'check'), /id="auto-step-check-error"[^>]*>Use up to 3 checks\./);
});

test('unresolved_field_is_highlighted_with_hint', () => {
  const draft = draftFromAutomation({ ...v2({ ...WORKFLOWS.mail, senders: [] }), outcomes: [OUTCOMES[0], { ...OUTCOMES[1], mention: undefined }] });
  delete draft.outcomes[1].mention;
  const editor = {
    ...newEditorState(),
    unresolved: [
      { field: 'senders', index: 0, hint: 'Description said: Olga from finance. Choose one of: Olga Ivanova <olga.i@example.test>, Olga Petrova <olga.p@example.test>' },
      { field: 'outcomes', index: 1, part: 'mention', hint: 'Description said: Dana.' },
      { field: 'checks', hint: 'Description said: the CodeMie check.' },
    ],
  };
  const html = unescape(automationEditor(draft, { zone: 'UTC', ai: AI, checks: [], editor }));
  assert.match(tagWith(html, 'id="auto-senders"'), /data-unresolved="true"/);
  assert.match(html, /Description said: Olga from finance\. Choose one of: Olga Ivanova <olga\.i@example\.test>/);
  assert.match(tagWith(html, 'id="auto-outcome-1-mention"'), /data-unresolved="true"/);
  assert.match(outcomeCard(html, 1), /Description said: Dana\./);
  assert.doesNotMatch(tagWith(html, 'id="auto-outcome-0-mention"'), /data-unresolved/);
  // A check that was dropped: the Check step shows, highlighted, with its hint.
  assert.ok(shownSteps(html).includes('check'));
  assert.match(stepOf(html, 'check'), /data-unresolved="true"/);
  assert.match(stepOf(html, 'check'), /Description said: the CodeMie check\./);
});

test('mention_shows_address_beside_name', () => {
  const draft = draftFromAutomation({ ...v2(WORKFLOWS.mail), outcomes: OUTCOMES });
  const options = (html, i) => [...(html.match(new RegExp(`<select[^>]*id="auto-outcome-${i}-mention"[^>]*>([^]*?)</select>`))?.[1] || '').matchAll(/<option[^>]*>([^<]*)</g)].map(m => unescape(m[1]));
  // No Build yet: the record's own mention, and no one.
  const html = automationEditor(draft, { zone: 'UTC', ai: AI, editor: newEditorState() });
  assert.deepEqual(options(html, 1), ['No one', 'Dana Fox (dana@example.test)']);
  assert.deepEqual(options(html, 0), ['No one']);
  // After a Build, the people it returned.
  const people = [{ name: 'Olga Ivanova', address: 'olga.i@example.test' }, { name: 'Dana Fox', address: 'dana@example.test' }];
  const built = automationEditor(draft, { zone: 'UTC', ai: AI, editor: { ...newEditorState(), people } });
  assert.deepEqual(options(built, 1), ['No one', 'Dana Fox (dana@example.test)', 'Olga Ivanova (olga.i@example.test)']);
  assert.deepEqual(options(built, 0), ['No one', 'Olga Ivanova (olga.i@example.test)', 'Dana Fox (dana@example.test)']);
});

test('new_draft_and_templates_start_off_and_saved_records_keep_state', () => {
  assert.equal(newAutomationDraft().enabled, false);
  assert.equal(toAutomation(newAutomationDraft()).enabled, false);
  assert.match(automationEditor(newAutomationDraft(), { zone: 'UTC', ai: AI }), /name="auto-enabled" value="false"/);
  for (const t of [...WORKFLOW_TEMPLATES, ...TEMPLATES]) assert.equal(templateDraft(t).enabled, false, t.id);
  assert.equal(templateDraft(WORKFLOW_TEMPLATES[0]).name, draftFromAutomation(WORKFLOW_TEMPLATES[0].automation).name);
  // A saved record keeps its state.
  assert.equal(draftFromAutomation(v2(WORKFLOWS.scheduleTime)).enabled, true);
  assert.equal(draftFromAutomation(v2(WORKFLOWS.scheduleTime, { enabled: false })).enabled, false);
});

test('a running Build makes the Build button and the pipeline read-only', () => {
  const draft = draftFromAutomation(v2(WORKFLOWS.mail));
  const idle = automationEditor(draft, { zone: 'UTC', ai: AI, editor: newEditorState() });
  assert.doesNotMatch(tagWith(idle, 'data-action="automation-build"'), /\bdisabled\b/);
  assert.doesNotMatch(idle, /id="auto-pipeline"[^>]*disabled/);
  const busy = automationEditor(draft, { zone: 'UTC', ai: AI, editor: { ...newEditorState(), busy: { kind: 'build', generation: 1 } } });
  assert.match(tagWith(busy, 'data-action="automation-build"'), /\bdisabled\b/);
  assert.match(tagWith(busy, 'data-action="automation-build"'), /aria-busy="true"/);
  assert.match(busy, /<fieldset[^>]*id="auto-pipeline"[^>]*>/);
  assert.match(busy.match(/<fieldset[^>]*id="auto-pipeline"[^>]*>/)[0], /\bdisabled\b/);
  assert.match(busy.match(/<fieldset[^>]*id="auto-pipeline"[^>]*>/)[0], /aria-busy="true"/);
  // A failed Build's reason shows under the box.
  const failed = automationEditor(draft, { zone: 'UTC', ai: AI, editor: { ...newEditorState(), buildError: 'The answer was not valid.' } });
  assert.match(unescape(failed), /Couldn't build the steps/);
  assert.match(failed, /The answer was not valid\./);
});

test('one write action at a time: a reply in the thread or a post, one mode, never both', () => {
  const ctx = { zone: 'UTC', ai: AI };
  const through = a => toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(a), ctx))));
  // A message trigger: nothing, a reply draft, a reply in the thread or a post. Anything else can only post.
  assert.deepEqual(writeActions(automationEditor(draftFromAutomation(v2(WORKFLOWS.dm)), ctx)), ['off', 'draft', 'reply', 'post']);
  assert.deepEqual(writeActions(automationEditor(draftFromAutomation(v2(WORKFLOWS.scheduleTime)), ctx)), ['off', 'post']);
  // Every choice through the form gives the same workflow back, as native's one mode and one destination.
  const replyRead = { ...READ_OFF, triggerConversation: true };
  const cases = {
    nothing: v2(WORKFLOWS.dm),
    'reply draft': v2(WORKFLOWS.dm, { read: replyRead, deliver: { ...DELIVER_TODAY, draftReply: true } }),
    'reply held': v2(WORKFLOWS.dm, { read: replyRead, deliver: { ...DELIVER_TODAY, writeReplyMode: 'ask_approval' } }),
    'reply sent when confident': v2(WORKFLOWS.dm, { read: replyRead, deliver: { ...DELIVER_TODAY, writeReplyMode: 'auto_confident' } }),
    'post held': v2(WORKFLOWS.dm, { deliver: { ...DELIVER_TODAY, writeReplyMode: 'ask_approval', postTarget: 'chat:chat-group' } }),
    'post sent when confident': v2(WORKFLOWS.dm, { deliver: { ...DELIVER_TODAY, writeReplyMode: 'auto_confident', postTarget: 'channel:team-1:chan-1:msg-1' } }),
    'schedule post held': v2(WORKFLOWS.scheduleTime, { deliver: { ...DELIVER_TODAY, writeReplyMode: 'ask_approval', postTarget: 'chat:chat-group' } }),
  };
  for (const [name, a] of Object.entries(cases)) assert.deepEqual(through(a), a, name);
  // Only a post names a target; a reply or a post has one sending mode; nothing and a draft have neither.
  const editorOf = extra => automationEditor({ ...draftFromAutomation(v2(WORKFLOWS.dm)), ...extra }, ctx);
  const post = editorOf({ reply: 'post', replyMode: 'auto_confident', postTarget: 'chat:chat-group' });
  assert.match(post, /id="auto-post-target"[^>]*value="chat:chat-group"/);
  assert.match(post, /<select[^>]*name="auto-reply-mode"[^>]*>[^]*?<option value="auto_confident" selected>/);
  assert.equal(count(post, /<select[^>]*name="auto-(?:reply-mode|post-mode)"/g), 1, 'one mode');
  assert.match(post, /instead of replying in the thread/, 'a post on a message trigger says it takes the reply’s place');
  const reply = editorOf({ reply: 'reply', postTarget: 'chat:chat-group' });
  assert.doesNotMatch(reply, /name="auto-post-target"/);
  assert.match(reply, /<select[^>]*name="auto-reply-mode"/);
  assert.deepEqual(toAutomation(editorDraft(formOf(reply))).deliver, { ...DELIVER_TODAY, writeReplyMode: 'ask_approval' }, 'a target typed before switching to a reply is not saved');
  for (const action of ['off', 'draft']) assert.doesNotMatch(editorOf({ reply: action }), /name="auto-post-target"|name="auto-reply-mode"/, action);
  // The review's case: a reply in the thread sent when confident plus a post target can't save as an automatic post.
  const mixed = { ...draftFromAutomation(v2(WORKFLOWS.dm)), reply: 'reply', replyMode: 'auto_confident', postTarget: 'chat:19:abc' };
  assert.throws(() => toAutomation(mixed), err => err.code === 'validation' && err.field === 'postTarget' && /not both/.test(err.message));
  assert.throws(() => toAutomation({ ...mixed, reply: 'draft' }), err => err.field === 'postTarget' && /not both/.test(err.message));
  assert.equal(errorTarget({ code: 'validation', field: 'postTarget', message: 'x' }, mixed), null, 'no target field while replying: the dialog says it');
  // A post needs its chat or channel, said at that field.
  const untargeted = { ...draftFromAutomation(v2(WORKFLOWS.dm)), reply: 'post', postTarget: ' ' };
  assert.throws(() => toAutomation(untargeted), err => err.field === 'postTarget' && /^Name the chat or channel/.test(err.message));
  assert.deepEqual(errorTarget({ code: 'validation', field: 'postTarget', message: 'Name the chat or channel to post the result to.' }, untargeted), { field: 'auto-post-target', message: 'Name the chat or channel to post the result to.' });
  // Saved with a reply draft and a post: native posts and never drafts, so it opens as the post and says so.
  const both = v2(WORKFLOWS.dm, { read: replyRead, deliver: { ...DELIVER_TODAY, draftReply: true, writeReplyMode: 'auto_confident', postTarget: 'chat:chat-group' } });
  const loaded = draftFromAutomation(both);
  assert.equal(loaded.reply, 'post');
  assert.equal(loaded.replyMode, 'auto_confident');
  const shown = automationEditor(loaded, ctx);
  assert.match(shown, /<select[^>]*name="auto-reply"[^>]*>[^]*?<option value="post" selected>/);
  assert.match(shown, /Saved with a reply draft as well as a post/);
  assert.match(automationEditor(editorDraft(formOf(shown)), ctx), /Saved with a reply draft as well as a post/, 'the note stays across a redraw');
  assert.deepEqual(through(both).deliver, { ...DELIVER_TODAY, writeReplyMode: 'auto_confident', postTarget: 'chat:chat-group' }, 'saving keeps only the post');
  // A stored mode with a target is the post's mode (native has one); without one on a message trigger it is the reply's.
  assert.equal(draftFromAutomation(cases['post held']).reply, 'post');
  assert.equal(draftFromAutomation(cases['reply sent when confident']).reply, 'reply');
});

test('validation sentences land at the trigger builder’s fields', () => {
  const pairs = [
    ['Choose an interval between 15 and 720 minutes.', 'auto-every'],
    ['Enter the end time as HH:MM, for example 19:00.', 'auto-window-end'],
    ['End time must be at or after the start time.', 'auto-window-end'],
    ['Use up to 50 channels of at most 200 characters.', 'auto-channels'],
    ['Choose an unanswered wait time between 5 and 720 minutes (12 hours).', 'auto-unanswered'],
    ['Choose a meeting lead time between 1 and 240 minutes.', 'auto-before'],
    ['Only a message trigger can wait for an @mention or your name.', 'auto-mention'],
    ['Tasks are made from a report\'s suggested tasks. Turn on the report to create tasks.', 'auto-deliver'],
    ['Choose daily, weekly, meeting, or custom for the category.', 'auto-category'],
  ];
  for (const [sentence, field] of pairs) assert.equal(fieldForError(sentence), field, sentence);
  const interval = draftFromAutomation(v2(WORKFLOWS.scheduleInterval));
  assert.deepEqual(errorTarget({ code: 'validation', field: 'everyMins', message: 'Choose an interval between 15 and 720 minutes.' }, interval), { field: 'auto-every', message: 'Choose an interval between 15 and 720 minutes.' });
  assert.equal(errorTarget({ code: 'validation', field: 'everyMins', message: 'x' }, draftFromAutomation(v2(WORKFLOWS.scheduleTime))), null, 'a fixed time has no interval field');
  const dm = draftFromAutomation(v2(WORKFLOWS.dm));
  assert.equal(errorTarget({ code: 'validation', field: 'scope', message: 'Choose the trigger’s scope: dm, group.' }, dm).field, 'auto-scope');
  assert.equal(errorTarget({ code: 'validation', field: 'beforeMins', message: 'x' }, dm), null);
  assert.equal(errorTarget({ code: 'validation', field: 'channels', message: 'x' }, draftFromAutomation(v2(WORKFLOWS.channel))).field, 'auto-channels');
  assert.equal(errorTarget({ code: 'validation', field: 'beforeMins', message: 'x' }, draftFromAutomation(v2(WORKFLOWS.meetingSoon))).field, 'auto-before');
  // The editor shows it at the field.
  const html = automationEditor(interval, { zone: 'UTC', ai: AI, error: { field: 'auto-every', message: 'Choose an interval between 15 and 720 minutes.' } });
  assert.match(html, /id="auto-every"[^>]*aria-invalid="true"/);
  assert.match(html, /class="ws-field-error"[^>]*>Choose an interval between 15 and 720 minutes\./);
});

test('Voice & Knowledge: the standalone Reply Skill Studio and a vault’s playbooks', () => {
  const s = twinSnapshot();
  const { pack } = twinContract();
  const html = panel(s, 'studio', { pack: { data: pack } });
  assert.match(html, /Reply Skill Studio/);
  // About me and Projects & FAQs, each saved on its own.
  for (const key of ['about-me', 'projects-and-faqs']) {
    assert.ok(tagWith(html, `data-action="save-standalone"[^>]*data-key="${key}"`), key);
    assert.match(html, new RegExp(`<textarea[^>]*data-keep="context:${key}"`), key);
  }
  // The playbooks: the first is open in the editor.
  for (const p of pack.playbooks) assert.ok(tagWith(html, `data-action="automation-pick-playbook"[^>]*data-slug="${p.slug}"`), p.slug);
  assert.ok(tagWith(html, 'data-action="save-playbook"[^>]*data-slug="close-teammates"'));
  assert.match(html, /<textarea[^>]*data-keep="playbook:close-teammates"/);
  assert.ok(tagWith(panel(s, 'studio', { pack: { data: pack }, playbook: 'project-channels' }), 'data-action="save-playbook"[^>]*data-slug="project-channels"'));
  // Learn my voice, reference folders and the sync to Claude's skills.
  assert.ok(tagWith(html, 'data-action="open-learn-style"'));
  assert.ok(html.includes(`data-action="automation-ref-remove" data-path="${pack.extraDirs[0]}"`), 'each reference folder can be removed');
  assert.ok(tagWith(html, 'data-action="automation-ref-add"'));
  assert.doesNotMatch(tagWith(html, 'data-action="automation-pack-sync"'), /\bchecked\b/);
  // A knowledge vault: its playbooks, no standalone context cards.
  const vault = panel(s, 'studio', { pack: { data: { ...pack, mode: 'knowledge_vault', contextFiles: [] } } });
  assert.match(vault, /Knowledge vault/);
  assert.doesNotMatch(vault, /data-action="save-standalone"/);
  // No pack yet: create one, or use a vault Connect found.
  const none = panel(s, 'studio', { pack: { data: { ...pack, primaryAvailable: false, playbooks: [], contextFiles: [], discoveredVaults: ['/vaults/second-brain'] } } });
  assert.ok(tagWith(none, 'data-action="automation-pack-create"'));
  assert.ok(tagWith(none, 'data-action="automation-pack-vault"[^>]*data-path="/vaults/second-brain"'));
  assert.match(panel(s, 'studio', { pack: { loading: true } }), /Reading your reply skill/);
  assert.match(panel(s, 'studio', { pack: { error: 'Skill pack root is unavailable.' } }), /Skill pack root is unavailable\./);
});

test('Voice & Knowledge switches both ways: from a vault to the standalone skill, and to any vault Connect found', () => {
  const s = twinSnapshot();
  const { pack } = twinContract();
  const sourceOf = html => html.match(/<section class="ws-auto2-section ws-auto2-source"[^]*?<\/section>/)?.[0] || '';
  // A vault in use: where the voice lives, and the way back to the standalone skill (native
  // `skill_ref_folder_add` mode standalone; its files are created only where missing).
  const vault = sourceOf(panel(s, 'studio', { pack: { data: { ...pack, mode: 'knowledge_vault', root: '/vaults/second-brain', contextFiles: [], discoveredVaults: ['/vaults/second-brain', '/vaults/team <notes>'] } } }));
  assert.match(vault, /<code>\/vaults\/second-brain<\/code>/);
  assert.ok(tagWith(vault, 'data-action="automation-pack-create"'), 'Use the standalone reply skill');
  assert.match(vault, /<span>Use the standalone reply skill<\/span>/);
  // Another vault Connect found can be used instead; the one in use is not offered again.
  assert.ok(tagWith(vault, 'data-action="automation-pack-vault"[^>]*data-path="/vaults/team &lt;notes&gt;"'));
  assert.doesNotMatch(vault, /data-path="\/vaults\/second-brain"/);
  // The standalone skill in use: each vault Connect found, to use instead.
  const standalone = sourceOf(panel(s, 'studio', { pack: { data: { ...pack, discoveredVaults: ['/vaults/second-brain'] } } }));
  assert.ok(tagWith(standalone, 'data-action="automation-pack-vault"[^>]*data-path="/vaults/second-brain"'));
  assert.doesNotMatch(standalone, /data-action="automation-pack-create"/);
  // No vault found: nothing to switch to, so no section.
  assert.equal(sourceOf(panel(s, 'studio', { pack: { data: pack } })), '');
});

test('Audit Log: every Twin event opens the inspector, and workflow runs stay below', () => {
  const s = twinSnapshot();
  const { runsPage } = automationContract();
  const html = panel(s, 'runs', { runs: { items: runsPage.first.runs, next: null, expanded: ['run-3'] } });
  for (const id of ['act-jordan-1', 'act-sam-draft', 'act-elena-collision']) {
    assert.match(tagWith(html, `data-action="inspect-event"[^>]*data-id="${id}"`), /class="ws-auto2-log-row"/, id);
  }
  assert.match(html, /Collision prevented/);
  assert.match(html, /select[^>]*data-action="automation-log-filter"/);
  const sent = panel(s, 'runs', { logFilter: 'sent', runs: { items: [], next: null } });
  assert.match(sent, /data-id="act-jordan-1"/);
  assert.doesNotMatch(sent, /data-id="act-elena-collision"/);
  // The v1 Run log, its runs expandable and now inspectable.
  assert.match(html, /name="auto-runs-filter"/);
  assert.ok(tagWith(html, 'data-action="inspect-event"[^>]*data-id="run-3"'));
});

test('the inspector slides over the page: loading, the thread, a stale send and errors', () => {
  const s = twinSnapshot();
  const { inspect } = twinContract();
  const open = panel(s, 'catchup', { inspector: { eventId: 'act-jordan-1', answer: inspect } });
  assert.match(open, /<aside class="ws-drawer" role="dialog"/);
  assert.match(open, /Why Twin acted this way/);
  assert.ok(tagWith(open, 'data-action="send-inspector-followup"[^>]*data-id="act-jordan-1"'));
  // A follow-up typed before a redraw stays.
  assert.match(panel(s, 'catchup', { inspector: { eventId: 'act-jordan-1', answer: inspect }, text: { followup: { eventId: 'act-jordan-1', text: 'One more <thing>' } } }), /id="inspector-followup"[^>]*>One more &lt;thing&gt;<\/textarea>/);
  // …only in its own thread: text typed for another event never fills this one.
  assert.match(panel(s, 'catchup', { inspector: { eventId: 'act-jordan-1', answer: inspect }, text: { followup: { eventId: 'act-other', text: 'Meant for elsewhere' } } }), /id="inspector-followup"[^>]*><\/textarea>/);
  // A follow-up on its way: Send stays off whatever redraws the drawer.
  const sending = panel(s, 'catchup', { inspector: { eventId: 'act-jordan-1', answer: inspect, notice: { message: 'New messages arrived in this conversation.', force: { action: 'send-inspector-followup', id: 'act-jordan-1' } } }, sending: { 'followup:act-jordan-1': true } });
  const sendTags = sending.match(/<button\b[^>]*data-action="send-inspector-followup"[^>]*>/g) || [];
  assert.equal(sendTags.length, 2, 'Send and Send anyway');
  for (const tag of sendTags) assert.match(tag, /\sdisabled\b/, tag);
  // An approval on its way: its card's Approve & send, Send anyway and Dismiss stay off; another card's don't.
  const busy = panel(s, 'catchup', { sending: { 'approval:ap-release-chan': true }, errors: { 'approval:ap-release-chan': { message: 'New messages arrived in this conversation.', force: true } } });
  const cardOf = id => busy.match(new RegExp(`<article class="ws-card ws-auto2-approval" data-approval="${id}">[^]*?</article>`))?.[0] || '';
  const cardTags = cardOf('ap-release-chan').match(/<button\b[^>]*data-action="(?:approve-send|downgrade-rule|dismiss-approval)"[^>]*>/g) || [];
  assert.ok(cardTags.length >= 3, 'Approve & send, Send anyway and Dismiss');
  for (const tag of cardTags) assert.match(tag, /\sdisabled\b/, tag);
  assert.doesNotMatch(tagWith(cardOf('ap-roadmap-budget'), 'data-action="approve-send"'), /\sdisabled\b/);
  // A send stopped by newer messages: the sentence and Send anyway.
  const stale = panel(s, 'catchup', { inspector: { eventId: 'ap-release-chan', answer: inspect, notice: { message: 'New messages arrived in this conversation since the draft was held. Inspect the thread before sending.', force: { action: 'approve-send', id: 'ap-release-chan' } } } });
  const drawer = stale.slice(stale.indexOf('<aside class="ws-drawer"'));
  assert.match(drawer, /New messages arrived in this conversation/);
  assert.match(tagWith(drawer, 'data-force="true"'), /data-action="approve-send"[^>]*data-id="ap-release-chan"/);
  assert.match(panel(s, 'catchup', { inspector: { eventId: 'x', loading: true } }), /class="ws-drawer"[^>]*aria-busy="true"/);
  const failed = panel(s, 'catchup', { inspector: { eventId: 'x', error: 'This event is no longer available.' } });
  assert.match(failed, /This event is no longer available\./);
  assert.ok(tagWith(failed.slice(failed.indexOf('<aside')), 'data-action="close-inspector"'));
  assert.doesNotMatch(panel(s, 'catchup'), /ws-drawer/);
  // Once on screen, a redraw keeps the drawer still (it slides in only when it opens).
  assert.match(panel(s, 'catchup', { inspector: { eventId: 'act-jordan-1', answer: inspect, shown: true } }), /<aside class="ws-drawer ws-auto2-drawer-still" role="dialog"/);
  assert.match(panel(s, 'catchup', { inspector: { eventId: 'x', loading: true, shown: true } }), /class="ws-drawer ws-auto2-drawer-still"[^>]*aria-busy="true"/);
});

test('no tab of the hub carries an address the window could follow', () => {
  const s = twinSnapshot();
  const { digest, pack, inspect } = twinContract();
  const ui = { digest: { data: digest }, pack: { data: pack }, inspector: { eventId: 'act-jordan-1', answer: inspect }, runs: { items: automationContract().runsPage.first.runs, next: null } };
  for (const [tab] of AUTOMATION_TABS) assert.doesNotMatch(panel(s, tab, ui), /<a\s[^>]*href=/i, tab);
});

test('unresolved_channels_are_highlighted_with_hint', () => {
  const draft = draftFromAutomation(v2({ ...WORKFLOWS.channel, channels: [] }));
  const editor = { ...newEditorState(), unresolved: [{ field: 'channels', hint: 'Description said: Client Support, Acme Delivery' }] };
  const html = unescape(automationEditor(draft, { zone: 'UTC', ai: AI, editor }));
  assert.match(tagWith(html, 'id="auto-channels"'), /data-unresolved="true"/);
  assert.match(stepOf(html, 'match'), /id="auto-channels-unresolved"[^>]*>.*Description said: Client Support, Acme Delivery/s);
});

test('read_summary_uses_the_records_day_counts', () => {
  const draft = draftFromAutomation(v2(WORKFLOWS.mail, { read: { ...READ_OFF, mailFromSenderDays: 30, tasksCompletedDays: 14 } }));
  const html = unescape(automationEditor(draft, { zone: 'UTC', ai: AI, editor: newEditorState() }));
  const summary = railTitle(html, 'read');
  assert.match(summary, /^Read: the sender’s mail from the last 30 days/);
  assert.doesNotMatch(summary, /last 7 days/);
  assert.match(summary, /tasks completed in the last 14 days/);
});

test('the run log names each conversation read only in part, from the run record', () => {
  const s = snapshot();
  const run = contract('automation-run-read-cuts');
  const html = runLog([run], { s, expanded: [run.id], ai: AI });
  assert.match(html, /Teams chat: read back to Nov 18, (23:00|11:00 PM) only — message limit reached/);
  const budget = structuredClone(run);
  budget.data.readCuts = [{ conversation: 'channel:T:C', label: '<i>Platform</i> · #general', readBackTo: 1795035640, reason: 'budget' }];
  const cut = runLog([budget], { s, expanded: [run.id], ai: AI });
  assert.match(cut, /&lt;i&gt;Platform&lt;\/i&gt; · #general: read back to Nov 18, (23:00|11:00 PM) only — too long to show in full/);
  assert.doesNotMatch(cut, /<i>Platform/);
  // No cuts: nothing said.
  delete budget.data.readCuts;
  assert.doesNotMatch(runLog([budget], { s, expanded: [run.id], ai: AI }), /read back to/);
});

// ---------------------------------------------------------------- channel picks and name rules

/** A snapshot-like object whose channel catalog holds `values`. */
const catalogOf = values => ({ records: [{ kind: 'catalog', id: 'channels', data: { values } }] });
/** Task 3's watched-set scenario: 55 channels named chNN-support in team T. */
const SUPPORT = Array.from({ length: 55 }, (_, i) => ({ teamId: 'T', channelId: `c${i + 1}`, channelName: `ch${String(i + 1).padStart(2, '0')}-support` }));
const ruleTrigger = { kind: 'event', event: 'channel_message', senders: [], channels: ['T:c1'], channelPatterns: [{ teams: ['T'], match: 'ends_with', text: 'support' }], keywords: [] };
const TEAMS = [
  { teamId: 'team-eng', channelId: 'chan-release', teamName: 'Engineering', channelName: 'Release' },
  { teamId: 'team-eng', channelId: 'chan-general', teamName: 'Engineering', channelName: 'General' },
  { teamId: 'team-ops', channelId: 'ops-general', teamName: 'Ops <crew>', channelName: 'General' },
  { teamId: 'team-ops', channelId: 'ops-release', teamName: 'Ops <crew>', channelName: 'Release-notes' },
];
const channelCtx = (values, automations = [], extra = {}) => ({ zone: 'UTC', ai: AI, channels: { catalog: channelCatalog(catalogOf(values)), automations, pinned: [], ...extra } });

test('overCapChannels copies the watched-set cap: exact picks first, then the first 50 additions', () => {
  const catalog = channelCatalog(catalogOf(SUPPORT));
  const automations = [{ id: 'auto-rule', enabled: true, trigger: ruleTrigger }];
  assert.deepEqual(overCapChannels(automations, catalog, { pinned: ['T2:ops'] }), ['T:c52', 'T:c53', 'T:c54', 'T:c55']);
  // A disabled flow adds nothing; exact picks never count toward the cap.
  assert.deepEqual(overCapChannels([{ ...automations[0], enabled: false }], catalog), []);
  const picks = { id: 'auto-picks', enabled: true, trigger: { kind: 'event', event: 'channel_message', channels: SUPPORT.slice(0, 52).map(c => `T:${c.channelId}`) } };
  assert.deepEqual(overCapChannels([picks, automations[0]], catalog), [], '52 exact picks are not counted; the rule adds the 3 left');
});

test('a name rule matches catalogued channels of its teams by kind, ignoring case', () => {
  const catalog = channelCatalog(catalogOf(TEAMS));
  const ids = (match, text, teams = ['team-eng', 'team-ops']) => resolveChannels({ channelPatterns: [{ teams, match, text }] }, catalog);
  assert.deepEqual(ids('starts_with', 'RELEASE'), ['team-eng:chan-release', 'team-ops:ops-release']);
  assert.deepEqual(ids('ends_with', 'notes'), ['team-ops:ops-release']);
  assert.deepEqual(ids('contains', 'enera'), ['team-eng:chan-general', 'team-ops:ops-general']);
  assert.deepEqual(ids('is', 'release'), ['team-eng:chan-release']);
  assert.deepEqual(ids('is', 'general', ['team-ops']), ['team-ops:ops-general'], 'only within the chosen teams');
  // Plain names resolve when unique, or unique within the picked teams; team-only entries take the team.
  assert.deepEqual(resolveChannels({ channels: ['release-notes'] }, catalog), ['team-ops:ops-release']);
  assert.deepEqual(resolveChannels({ channels: ['General'] }, catalog), []);
  assert.deepEqual(resolveChannels({ channels: ['team-eng:chan-release', 'General'] }, catalog), ['team-eng:chan-release', 'team-eng:chan-general']);
  assert.deepEqual(resolveChannels({ channels: ['team-ops'] }, catalog), ['team-ops:ops-general', 'team-ops:ops-release']);
});

test('trigger channels are picks from the catalog, not free text, and a refresh button reloads it', () => {
  const draft = draftFromAutomation(v2(WORKFLOWS.channel));
  const html = automationEditor(draft, channelCtx(TEAMS));
  const match = stepOf(html, 'match');
  assert.doesNotMatch(match, /name="auto-channels"/, 'no free-text channel field');
  assert.match(tagWith(match, 'name="auto-channel"[^>]*value="team-eng:chan-release"'), /\bchecked\b/);
  assert.ok(tagWith(match, 'name="auto-channel"[^>]*value="team-ops:ops-general"'));
  assert.match(match, /Ops &lt;crew&gt; · #General/);
  assert.doesNotMatch(match, /Ops <crew>/);
  assert.ok(tagWith(match, 'data-action="automation-channels-refresh"'));
  assert.ok(tagWith(match, 'data-action="automation-channel-rule-add"'));
  // Picked and unticked back through the form.
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).trigger.channels, ['team-eng:chan-release']);
  // While the list loads the button says so; a refusal is shown with its access button.
  const loading = automationEditor(draft, channelCtx(TEAMS, [], { loading: true, error: { message: 'Enable Teams channel read access first.', consent: 'channels' } }));
  assert.match(tagWith(loading, 'data-action="automation-channels-refresh"'), /disabled/);
  assert.match(loading, /Enable Teams channel read access first\.[^]*data-cap="channels"/);
});

test('a name rule round-trips as channelPatterns through the record and the form', () => {
  const a = v2({ ...WORKFLOWS.channel, channelPatterns: [{ teams: ['team-eng', 'team-ops'], match: 'starts_with', text: 'Release' }] });
  assert.deepEqual(toAutomation(draftFromAutomation(a)), a);
  const html = automationEditor(draftFromAutomation(a), channelCtx(TEAMS));
  assert.deepEqual(toAutomation(editorDraft(formOf(html))), a);
  // Without a catalog the rule and the pick are kept as saved.
  assert.deepEqual(toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(a), { zone: 'UTC', ai: AI })))), a);
  // No rules: the key is absent.
  assert.equal('channelPatterns' in toAutomation(draftFromAutomation(v2(WORKFLOWS.channel))).trigger, false);
  // A rule just added and left empty is not saved.
  assert.equal('channelPatterns' in toAutomation({ ...draftFromAutomation(v2(WORKFLOWS.channel)), channelPatterns: [{ teams: [], match: 'contains', text: '' }] }).trigger, false);
});

test('under each name rule the editor lists its matches, says when none, and marks those over the 50 cap', () => {
  const a = v2({ ...WORKFLOWS.channel, channelPatterns: [{ teams: ['team-eng', 'team-ops'], match: 'starts_with', text: 'release' }, { teams: ['team-eng'], match: 'is', text: 'Nope' }] });
  const html = unescape(automationEditor(draftFromAutomation(a), channelCtx(TEAMS)));
  const rule0 = html.match(/data-rule-preview="0"[^>]*>([^]*?)<\/div>/)?.[1] || '';
  assert.match(rule0, /Engineering · #Release/);
  assert.match(rule0, /Ops <crew> · #Release-notes/);
  assert.doesNotMatch(rule0, /General/);
  assert.match(html.match(/data-rule-preview="1"[^>]*>([^]*?)<\/div>/)?.[1] || '', /No channel matches yet/);
  // Task 3's scenario: the last four matches are left out by the cap.
  const capped = v2({ ...ruleTrigger });
  const preview = automationEditor(draftFromAutomation(capped), channelCtx(SUPPORT, [{ id: 'auto-x', ...capped }])).match(/data-rule-preview="0"[^>]*>([^]*?)<\/div>/)?.[1] || '';
  const over = [...preview.matchAll(/<li[^>]*data-over-cap[^>]*>([^<]*)/g)].map(m => m[1]);
  assert.deepEqual(over, ['T · #ch52-support', 'T · #ch53-support', 'T · #ch54-support', 'T · #ch55-support']);
  assert.match(preview, /left out: over the 50-channel limit/);
});

test('a saved ambiguous plain name shows as an “is” rule asking for teams', () => {
  const a = v2({ ...WORKFLOWS.channel, channels: ['General'] });
  const html = automationEditor(draftFromAutomation(a), channelCtx(TEAMS));
  const match = stepOf(html, 'match');
  assert.match(match, /<select[^>]*name="auto-rule-0-match"[^>]*>[^]*<option value="is" selected>/);
  assert.match(tagWith(match, 'name="auto-rule-0-text"'), /value="General"/);
  assert.match(unescape(match), /Choose the teams to look in/);
  assert.doesNotMatch(match, /name="auto-channel"[^>]*value="General"/);
  // Left without teams it is saved as it was; with a team it becomes a name rule.
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).trigger.channels, ['General']);
  const fields = formOf(html);
  fields.append('auto-rule-0-team', 'team-ops');
  const saved = toAutomation(editorDraft(fields)).trigger;
  assert.equal('channels' in saved, false);
  assert.deepEqual(saved.channelPatterns, [{ teams: ['team-ops'], match: 'is', text: 'General' }]);
  // A plain name that resolves stays a pick, named from the catalog.
  const unique = automationEditor(draftFromAutomation(v2({ ...WORKFLOWS.channel, channels: ['Release-notes'] })), channelCtx(TEAMS));
  assert.match(tagWith(unique, 'name="auto-channel"[^>]*value="Release-notes"'), /\bchecked\b/);
  assert.doesNotMatch(unique, /name="auto-rule-0-match"/);
});

test('a legacy {teamId, channelId} channel entry opens as its team:channel pick and saves as one', () => {
  const a = v2({ ...WORKFLOWS.channel, channels: [{ teamId: 'team-eng', channelId: 'chan-release' }] });
  assert.deepEqual(draftFromAutomation(a).channels, ['team-eng:chan-release']);
  // With the catalog it is the ticked catalog channel, named.
  const html = automationEditor(draftFromAutomation(a), channelCtx(TEAMS));
  assert.doesNotMatch(html, /object Object/);
  assert.match(tagWith(stepOf(html, 'match'), 'name="auto-channel"[^>]*value="team-eng:chan-release"'), /\bchecked\b/);
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).trigger.channels, ['team-eng:chan-release']);
  // Without one it stays ticked as its id.
  const bare = automationEditor(draftFromAutomation(a), { zone: 'UTC', ai: AI });
  assert.doesNotMatch(bare, /object Object/);
  assert.deepEqual(toAutomation(editorDraft(formOf(bare))).trigger.channels, ['team-eng:chan-release']);
});

test('a saved “Team · #Channel” title shows as the channel it names and is kept on save', () => {
  const catalog = channelCatalog(catalogOf(TEAMS));
  assert.deepEqual(resolveChannels({ channels: ['engineering · #release'] }, catalog), ['team-eng:chan-release']);
  const a = v2({ ...WORKFLOWS.channel, channels: ['Engineering · #Release'] });
  const html = automationEditor(draftFromAutomation(a), channelCtx(TEAMS));
  const match = stepOf(html, 'match');
  assert.doesNotMatch(match, /name="auto-rule-0-match"/, 'not shown as an unresolved name');
  const row = match.match(/<label[^>]*>(?:(?!<\/label>)[^])*value="Engineering · #Release"(?:(?!<\/label>)[^])*<\/label>/)?.[0] || '';
  assert.match(row, /\bchecked\b/);
  assert.doesNotMatch(row, /saved by name/);
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).trigger.channels, ['Engineering · #Release']);
});

test('the Read item offers channel picks into read.channels, sharing the 20 and the period', () => {
  const a = v2(WORKFLOWS.scheduleTime, { read: { ...READ_OFF, channels: ['team-ops:ops-general'], chatsDays: 3 } });
  assert.deepEqual(toAutomation(draftFromAutomation(a)), a);
  const html = automationEditor(draftFromAutomation(a), channelCtx(TEAMS));
  const read = stepOf(html, 'read');
  assert.match(tagWith(read, 'name="auto-read-channel"[^>]*value="team-ops:ops-general"'), /\bchecked\b/);
  assert.ok(tagWith(read, 'name="auto-read-channel"[^>]*value="team-eng:chan-release"'));
  assert.doesNotMatch(read, /auto-rule-/, 'no name rules in the Read item');
  assert.deepEqual(toAutomation(editorDraft(formOf(html))), a);
  const many = { ...draftFromAutomation(a), chats: Array.from({ length: 15 }, (_, i) => `c${i}`), readChannels: Array.from({ length: 6 }, (_, i) => `t:c${i}`) };
  assert.throws(() => toAutomation(many), err => err.field === 'read' && /at most 20 Teams chats and channels/.test(err.message));
});

test('with channels refused, the editor says channel flows cannot run here and names each pick and rule; never enabled offers to turn them on', () => {
  const a = v2({ ...WORKFLOWS.channel, channels: ['team-eng:chan-release'], channelPatterns: [{ teams: ['team-ops'], match: 'starts_with', text: 'Rel <x>' }] });
  const draft = { ...draftFromAutomation(a), readChannels: ['team-ops:ops-general'] };
  const html = unescape(automationEditor(draft, channelCtx(TEAMS, [], { refused: true })));
  assert.match(html, /Channel flows can't run here/);
  const notice = html.match(/data-refused-notice[^>]*>([^]*?)<\/ul>/g) || [];
  assert.equal(notice.length, 2, 'the Match step and the Read item each say it');
  assert.match(notice[0], /Engineering · #Release/);
  assert.match(notice[0], /Name starts with[^<]*Rel <x>/);
  assert.match(notice[1], /Ops <crew> · #General/);
  // Not refused: no notice. Never turned on (no refusal): the editor offers access.
  assert.doesNotMatch(automationEditor(draft, channelCtx(TEAMS)), /can&#39;t run here|can't run here/);
  const off = automationEditor(draft, channelCtx(TEAMS, [], { off: true }));
  assert.match(unescape(off), /Teams channels aren't turned on yet[^]*data-cap="channels"/);
  assert.doesNotMatch(off, /run here/);
});

test('the Communication Rules dialog shows the refusal notice for channel targets only', () => {
  const s = twinSnapshot();
  s.connection = { ...s.connection, refused: ['channels'] };
  assert.match(unescape(ruleForm({ targetKind: 'channel' }, { s })), /Channel flows can't run here/);
  assert.doesNotMatch(unescape(ruleForm({ targetKind: 'dm' }, { s })), /run here/);
  s.connection = { ...s.connection, refused: [] };
  assert.doesNotMatch(unescape(ruleForm({ targetKind: 'channel' }, { s })), /run here/);
});

// ---------------------------------------------------------------- the Track step

const TRACK = {
  stages: [
    { id: 'open', label: 'Needs us', kind: 'needs_us' },
    { id: 'waiting', label: 'Waiting on them', kind: 'waiting' },
    { id: 'done', label: 'Done', kind: 'done' },
  ],
  onMyReply: 'waiting', onTheirReply: 'open', onOurSideReply: 'done', onClosingPhrase: 'done',
  ourSide: [{ name: 'Maria Finance', address: 'maria@example.test' }, { name: 'Ann Lee', userId: 'u-ann' }],
  closingPhrases: ['budget set', 'all done'], anyoneMayClose: true, critical: true,
};
const NO_DELIVER = { report: false, today: false, notify: false, draftReply: false, createTasks: false, stageVaultNote: false };
const trackCtx = (extra = {}) => ({ zone: 'UTC', ai: AI, editor: { ...newEditorState(), ...extra } });

test('track_step_round_trips_draft', () => {
  const automation = v2(WORKFLOWS.mail, { track: TRACK });
  const html = automationEditor(draftFromAutomation(automation), trackCtx());
  assert.ok(shownSteps(html).includes('track'));
  assert.deepEqual(toAutomation(editorDraft(formOf(html))).track, TRACK, 'every field comes back through the rendered form');
  // Teams and channel triggers carry it too.
  for (const trigger of [WORKFLOWS.dm, WORKFLOWS.channel]) {
    const a = v2(trigger, { track: TRACK });
    assert.deepEqual(toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(a), trackCtx())))), a);
  }
  // An old flow has no track: nothing is added to it, and it saves as it was.
  const old = v2(WORKFLOWS.mail);
  const oldHtml = automationEditor(draftFromAutomation(old), trackCtx());
  assert.ok(!shownSteps(oldHtml).includes('track'));
  assert.deepEqual(toAutomation(editorDraft(formOf(oldHtml))), old);
  assert.equal('track' in toAutomation(draftFromAutomation(old)), false);
  // Transitions left on "default" and empty lists are not saved.
  const bare = { stages: TRACK.stages.slice(0, 2).concat(TRACK.stages[2]) };
  assert.deepEqual(toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(v2(WORKFLOWS.mail, { track: bare })), trackCtx())))).track, bare);
  // A stage taken away leaves no transition pointing at it.
  const dropped = { ...draftFromAutomation(automation), track: { ...draftFromAutomation(automation).track, stages: TRACK.stages.slice(0, 2).concat([{ id: 'x', label: 'X', kind: 'done' }]) } };
  assert.equal(toAutomation(dropped).track.onMyReply, 'waiting');
  assert.equal('onClosingPhrase' in toAutomation(dropped).track, false);
  // A track-only flow: no instructions and nothing delivered saves without a prompt, and says so.
  const only = v2(WORKFLOWS.mail, { track: TRACK, prompt: '', deliver: NO_DELIVER });
  const onlyHtml = automationEditor(draftFromAutomation(only), trackCtx());
  assert.match(onlyHtml, /Instructions \(optional\)/);
  assert.equal(toAutomation(editorDraft(formOf(onlyHtml))).prompt, '');
  assert.doesNotMatch(automationEditor(draftFromAutomation(v2(WORKFLOWS.mail, { track: TRACK })), trackCtx()), /Instructions \(optional\)/, 'a flow that runs Claude still needs them');
  // Adding the step starts from a sensible default.
  const added = automationEditor(draftFromAutomation(v2(WORKFLOWS.mail)), trackCtx({ added: new Set(['track']) }));
  const fresh = toAutomation(editorDraft(formOf(added))).track;
  assert.deepEqual(fresh.stages.map(s => s.kind), ['needs_us', 'waiting', 'done']);
  assert.deepEqual(addable(added), ['read', 'check', 'outcomes']);
});

test('track_hidden_for_schedule_trigger', () => {
  const schedule = automationEditor(draftFromAutomation(v2(WORKFLOWS.scheduleTime)), trackCtx({ added: new Set(['track']) }));
  assert.ok(!shownSteps(schedule).includes('track'));
  assert.ok(!addable(schedule).includes('track'));
  for (const name of ['critical', 'manual']) {
    const html = automationEditor(draftFromAutomation(v2(WORKFLOWS[name] || { kind: 'manual' })), trackCtx());
    assert.ok(!addable(html).includes('track'), name);
  }
  // A draft that carries a track and moves to a trigger that cannot track keeps it in the form,
  // hidden, so moving back keeps it, and saves without it.
  const moved = { ...draftFromAutomation(v2(WORKFLOWS.mail, { track: TRACK })), family: 'schedule' };
  const html = automationEditor(moved, trackCtx());
  assert.ok(!shownSteps(html).includes('track'));
  assert.match(html, /name="auto-track-on"/);
  assert.equal('track' in toAutomation(editorDraft(formOf(html))), false);
  assert.deepEqual(toAutomation({ ...moved, family: 'message' }).track, TRACK);
  // The backend's sentences about track fields reach the step.
  const err = errorTarget({ code: 'validation', field: 'track.stages', message: 'Add a stage.' }, draftFromAutomation(v2(WORKFLOWS.mail, { track: TRACK })));
  assert.equal(err.field, 'auto-step-track');
  assert.equal(errorTarget({ code: 'validation', field: 'track.stages', message: 'x' }, moved), null);
});

test('track_response_limit_fields_round_trip_and_stay_omitted', () => {
  const hours = { days: [1, 2, 4], start: '08:30', end: '17:00' };
  const full = { ...TRACK, limitMins: 480, workingHours: hours, mentionsAtOnce: true };
  for (const trigger of [WORKFLOWS.dm, WORKFLOWS.channel]) {
    const a = v2(trigger, { track: full });
    assert.deepEqual(toAutomation(draftFromAutomation(a)).track, full, 'draft round trip');
    assert.deepEqual(toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(a), trackCtx())))).track, full, 'form round trip');
  }
  // Fields never set are omitted, so an old flow saves the same bytes.
  for (const trigger of [WORKFLOWS.mail, WORKFLOWS.dm]) {
    const old = v2(trigger, { track: TRACK });
    const out = toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(old), trackCtx())))).track;
    assert.deepEqual(out, TRACK);
    for (const key of ['limitMins', 'workingHours', 'mentionsAtOnce']) assert.equal(key in out, false, key);
  }
  // The override is opt-in: off, the flow follows the workspace hours.
  const limited = v2(WORKFLOWS.dm, { track: { ...TRACK, limitMins: 60 } });
  const html = automationEditor(draftFromAutomation(limited), trackCtx());
  assert.equal('workingHours' in toAutomation(editorDraft(formOf(html))).track, false);
  // Mail trigger: the mention switch is hidden and never saved; on a chat trigger it is shown.
  const mailHtml = automationEditor(draftFromAutomation(v2(WORKFLOWS.mail, { track: TRACK })), trackCtx());
  assert.match(mailHtml, /<div hidden>[^]*name="auto-track-mentions"/);
  assert.doesNotMatch(automationEditor(draftFromAutomation(v2(WORKFLOWS.dm, { track: TRACK })), trackCtx()), /<div hidden>(?:(?!<\/div>)[^])*name="auto-track-mentions"/);
  const mailDraft = { ...draftFromAutomation(v2(WORKFLOWS.dm, { track: full })), family: 'message', events: { message: 'mail_from', meeting: 'meeting_soon', flag: 'critical' }, senders: 'a@example.test' };
  assert.equal('mentionsAtOnce' in toAutomation(mailDraft).track, false);
  // Tracking off (or a trigger that cannot track): no fields shown and none saved.
  const off = automationEditor(draftFromAutomation(v2(WORKFLOWS.dm)), trackCtx());
  assert.doesNotMatch(off, /auto-track-limit|auto-track-mentions|auto-track-hours/);
  const sched = { ...draftFromAutomation(v2(WORKFLOWS.dm, { track: full })), family: 'schedule' };
  assert.equal('track' in toAutomation(sched), false);
});

test('track_own_hours_switch_redraws_the_form_to_show_or_hide_the_hours', () => {
  const hoursShown = html => html.match(/<div( hidden)?><div class="ws-field-wrap"><span class="ws-field-label">Working days/)[1] === undefined;
  const off = automationEditor(draftFromAutomation(v2(WORKFLOWS.dm, { track: TRACK })), trackCtx());
  const toggle = off.match(/<input\b[^>]*name="auto-track-hours-own"[^>]*>/)[0];
  assert.match(toggle, /data-action="automation-form"/, 'turning the switch redraws the editor');
  assert.equal(hoursShown(off), false);
  // Switch turned on: the redraw shows the default days and times at once.
  const on = automationEditor(editorDraft(formOf(off.replace(toggle, toggle.replace('<input', '<input checked')))), trackCtx());
  assert.equal(hoursShown(on), true);
  assert.deepEqual(toAutomation(editorDraft(formOf(on))).track.workingHours, { days: [1, 2, 3, 4, 5], start: '09:00', end: '18:00' });
  // And turned off again: the hours hide and are not saved.
  const onToggle = on.match(/<input\b[^>]*name="auto-track-hours-own"[^>]*>/)[0];
  const back = automationEditor(editorDraft(formOf(on.replace(onToggle, onToggle.replace(/\schecked(?=[\s>])/, '')))), trackCtx());
  assert.equal(hoursShown(back), false);
  assert.equal('workingHours' in toAutomation(editorDraft(formOf(back))).track, false);
});

test('track_limit_errors_name_their_field', () => {
  const draft = draftFromAutomation(v2(WORKFLOWS.dm, { track: { ...TRACK, limitMins: 5, workingHours: { days: [], start: '18:00', end: '09:00' }, mentionsAtOnce: true } }));
  const at = (field, message, d = draft) => errorTarget({ code: 'validation', field, message }, d);
  assert.equal(at('track.limitMins', 'Use a limit of 15 to 2400 working minutes.').field, 'auto-track-limit');
  assert.equal(at('track.workingHours.days', 'Pick at least one working day.').field, 'auto-track-hours-days');
  assert.equal(at('track.workingHours.start', 'Working hours must start before they end.').field, 'auto-track-hours-start');
  assert.equal(at('track.workingHours.end', 'Use an end time like 18:00.').field, 'auto-track-hours-end');
  const mail = { ...draft, events: { ...draft.events, message: 'mail_from' } };
  assert.equal(at('track.mentionsAtOnce', 'Mentions apply to chat and channel messages, not email.', mail), null, 'hidden on mail');
  assert.equal(at('track.mentionsAtOnce', 'x').field, 'auto-track-mentions');
  // The message and the aria wiring show at the field.
  const html = automationEditor(draft, { ...trackCtx(), error: at('track.limitMins', 'Use a limit of 15 to 2400 working minutes.') });
  assert.match(html, /id="auto-track-limit-error"[^>]*>Use a limit of 15 to 2400 working minutes\./);
  assert.match(html, /name="auto-track-limit"[^>]*aria-invalid="true"|aria-invalid="true"[^>]*name="auto-track-limit"/);
});

test('our_side_picker_offers_mail_and_teams_people', () => {
  const people = [{ name: 'Maria Finance', address: 'maria@example.test' }, { name: 'Pavel Sidorov', address: 'pavel@example.test' }];
  const teamsPeople = [{ name: 'Ann Lee', userId: 'u-ann' }, { name: 'Bob Stone', userId: 'u-bob' }];
  const a = v2(WORKFLOWS.dm, { track: { ...TRACK, ourSide: [{ name: 'Ann Lee', userId: 'u-ann' }] } });
  const html = automationEditor(draftFromAutomation(a), trackCtx({ people, teamsPeople }));
  const body = stepOf(html, 'track');
  const offered = [...body.matchAll(/<input[^>]*name="auto-track-our"[^>]*>/g)].map(m => ({ tag: m[0], value: JSON.parse(unescape(m[0].match(/value="([^"]*)"/)[1])) }));
  assert.deepEqual(offered.map(o => o.value), [
    { name: 'Ann Lee', userId: 'u-ann' },
    { name: 'Maria Finance', address: 'maria@example.test' },
    { name: 'Pavel Sidorov', address: 'pavel@example.test' },
    { name: 'Bob Stone', userId: 'u-bob' },
  ], 'the saved person once, then mail people, then Teams senders');
  assert.deepEqual(offered.map(o => /\bchecked\b/.test(o.tag)), [true, false, false, false]);
  // Ticking a Teams sender and a mail person saves them; Teams matches by id, mail by address.
  const picked = editorDraft(form({
    'auto-family': 'message', 'auto-event-message': 'chat_from', 'auto-senders': 'Jordan Lee',
    'auto-track-on': '1', 'auto-track-stage-0-id': 'o', 'auto-track-stage-0-label': 'Open', 'auto-track-stage-0-kind': 'needs_us',
    'auto-track-stage-1-id': 'd', 'auto-track-stage-1-label': 'Done', 'auto-track-stage-1-kind': 'done',
    'auto-track-our': [JSON.stringify(teamsPeople[1]), JSON.stringify(people[0])], 'auto-track-our-extra': 'Dana@Example.test, nope',
  }));
  assert.deepEqual(picked.track.ourSide, [teamsPeople[1], people[0], { name: 'dana@example.test', address: 'dana@example.test' }]);
});

// ---- outcome actions: send mode, the approval tick and the task switch
const sendOf = (html, i) => outcomeCard(html, i).match(/<select[^>]*auto-outcome-\d+-send[^]*?<\/select>/)?.[0] || '';
const actionsCtx = { zone: 'UTC', ai: AI };
const withOutcome = (extra = {}, trigger = WORKFLOWS.mail, more = {}) =>
  v2(trigger, { outcomes: [{ ...OUTCOMES[0], ...extra }], ...more });

test('new outcome defaults to Ask me first', () => {
  const added = withOutcomeAdded(draftFromAutomation(v2(WORKFLOWS.mail)));
  assert.equal(added.outcomes[0].sendMode, 'ask_approval');
  const html = automationEditor(added, actionsCtx);
  assert.match(sendOf(html, 0), /<option value="ask_approval" selected>Ask me first<\/option>/);
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.equal(saved.outcomes[0].sendMode, 'ask_approval');
  assert.equal('approvesRequest' in saved.outcomes[0], false);
  assert.equal('addTask' in saved.outcomes[0], false);
});

test('outcomesFromForm keeps auto_confident, approvesRequest, addTask', () => {
  const a = withOutcome({ sendMode: 'auto_confident', addTask: true }, WORKFLOWS.mail, { track: TRACK });
  const saved = toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(a), actionsCtx))));
  assert.equal(saved.outcomes[0].sendMode, 'auto_confident');
  assert.equal(saved.outcomes[0].addTask, true);
  assert.equal('approvesRequest' in saved.outcomes[0], false);
  const b = withOutcome({ approvesRequest: true });
  const savedB = toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(b), actionsCtx))));
  assert.equal(savedB.outcomes[0].approvesRequest, true);
  assert.equal(savedB.outcomes[0].sendMode, 'ask_approval');
  assert.deepEqual(savedB, b);
});

test('Send automatically disabled when tick on / channel flow / knowledgeVault / extraRefDirs', () => {
  const offered = html => !/<option value="auto_confident"[^>]*disabled/.test(sendOf(html, 0));
  assert.ok(offered(automationEditor(draftFromAutomation(withOutcome()), actionsCtx)), 'offered on a plain mail flow');
  assert.ok(!offered(automationEditor(draftFromAutomation(withOutcome({ approvesRequest: true })), actionsCtx)), 'tick on');
  assert.ok(!offered(automationEditor(draftFromAutomation(withOutcome({}, WORKFLOWS.channel)), actionsCtx)), 'channel flow');
  assert.ok(!offered(automationEditor(draftFromAutomation(withOutcome({}, WORKFLOWS.dm)), actionsCtx)), 'chat flow');
  assert.ok(!offered(automationEditor(draftFromAutomation(withOutcome({}, WORKFLOWS.mail, { read: { ...READ_OFF, knowledgeVault: true } })), actionsCtx)), 'knowledgeVault');
  assert.ok(!offered(automationEditor(draftFromAutomation(withOutcome({}, WORKFLOWS.mail, { read: { ...READ_OFF, extraRefDirs: ['/tmp/x'] } })), actionsCtx)), 'extraRefDirs');
  assert.ok(!offered(automationEditor(draftFromAutomation(withOutcome({}, WORKFLOWS.mail, { read: { ...READ_OFF, channels: ['team-1:chan-1'], chatsDays: 1 } })), actionsCtx)), 'mail flow reading channels');
});

test('outcome actions fixture loads into the editor and saves back unchanged', () => {
  const { automation } = contract('automation-outcome-actions');
  const [approve, decline] = automation.data.outcomes;
  assert.equal(approve.sendMode, 'auto_confident');
  assert.equal(approve.addTask, true);
  assert.equal(decline.approvesRequest, true);
  const html = automationEditor(draftFromAutomation(automation.data), actionsCtx);
  assert.match(sendOf(html, 0), /<option value="auto_confident" selected>/);
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.equal(saved.outcomes[0].sendMode, 'auto_confident');
  assert.equal(saved.outcomes[0].addTask, true);
  assert.equal(saved.outcomes[1].approvesRequest, true);
  const built = contract('automation-describe-outcome-actions').automation;
  assert.equal(built.outcomes[0].approvesRequest, true);
  assert.equal(built.outcomes[1].addTask, true);
});

test('outcome move-to round-trips moveTo, and an empty choice drops it', () => {
  const { automation } = contract('automation-outcome-move');
  assert.equal(automation.data.outcomes[0].moveTo, 'waiting-operator');
  const html = automationEditor(draftFromAutomation(automation.data), actionsCtx);
  const move = outcomeCard(html, 0).match(/<select[^>]*auto-outcome-0-move[^]*?<\/select>/)?.[0] || '';
  assert.match(move, /<option value="waiting-operator" selected>Waiting for the operator<\/option>/);
  assert.match(move, /<option value="" >Use the Track step’s rule<\/option>/);
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.equal(saved.outcomes[0].moveTo, 'waiting-operator');
  const f = formOf(html);
  f.set('auto-outcome-0-move', '');
  assert.equal('moveTo' in toAutomation(editorDraft(f)).outcomes[0], false);
  // No Track step, no choice: the field is not offered and not written.
  const none = outcomeCard(automationEditor(draftFromAutomation(withOutcome()), actionsCtx), 0);
  assert.doesNotMatch(none, /auto-outcome-0-move/);
  assert.equal('moveTo' in toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(withOutcome()), actionsCtx)))).outcomes[0], false);
});

test('task switch hidden without track', () => {
  const none = outcomeCard(automationEditor(draftFromAutomation(withOutcome()), actionsCtx), 0);
  assert.doesNotMatch(none, /auto-outcome-0-task/);
  const tracked = outcomeCard(automationEditor(draftFromAutomation(withOutcome({}, WORKFLOWS.mail, { track: TRACK })), actionsCtx), 0);
  assert.match(tracked, /name="auto-outcome-0-task"/);
});

test('warning shown when Send automatically chosen', () => {
  const warn = /goes out without asking/;
  assert.doesNotMatch(outcomeCard(automationEditor(draftFromAutomation(withOutcome()), actionsCtx), 0), warn);
  assert.match(outcomeCard(automationEditor(draftFromAutomation(withOutcome({ sendMode: 'auto_confident' })), actionsCtx), 0), warn);
});

// --- Knowledge folders as a workflow read (flow-blocks-relevance, Task 6) ---

const KNOWLEDGE = { folders: ['/vaults/notes', '/vaults/team', '/vaults/other'], vault: '' };
const folderBox = (html, path) => tagWith(html, `name="auto-knowledge-folder" value="${path}"`);

test('Knowledge lists the granted folders, and the picks round-trip through the editor form', () => {
  const ctx = { zone: 'UTC', ai: AI, knowledge: KNOWLEDGE };
  const { automation } = contract('automation-knowledge-folders');
  assert.deepEqual(automation.data.read.knowledgeFolders, ['/vaults/notes', '/vaults/team']);
  const draft = draftFromAutomation(automation.data);
  assert.deepEqual(draft.knowledgeFolders, ['/vaults/notes', '/vaults/team']);
  const html = automationEditor(draft, ctx);
  assert.match(folderBox(html, '/vaults/notes'), /\bchecked\b/);
  assert.match(folderBox(html, '/vaults/team'), /\bchecked\b/);
  assert.ok(folderBox(html, '/vaults/other'), 'every granted folder is offered');
  assert.doesNotMatch(folderBox(html, '/vaults/other'), /\bchecked\b/);
  assert.doesNotMatch(html, /data-read="knowledgeVault"/, 'the old vault is not offered');
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.deepEqual(saved.read.knowledgeFolders, ['/vaults/notes', '/vaults/team']);
  assert.equal(saved.read.knowledgeVault, false);
  // No picks: the key is left out of the saved record.
  assert.equal('knowledgeFolders' in toAutomation(draftFromAutomation(TEMPLATES[0].automation)).read, false);
  // A pick whose grant is gone stays chosen and says so.
  const lost = automationEditor(draft, { ...ctx, knowledge: { folders: ['/vaults/notes'], vault: '' } });
  assert.match(folderBox(lost, '/vaults/team'), /\bchecked\b/);
  assert.match(lost, /no longer granted/);
});

test('a saved vault read shows as the matching Knowledge folder pick', () => {
  const ctx = { zone: 'UTC', ai: AI, knowledge: { ...KNOWLEDGE, vault: '/vaults/team' } };
  const draft = draftFromAutomation({ ...TEMPLATES[0].automation, read: { ...TEMPLATES[0].automation.read, knowledgeVault: true } });
  const html = automationEditor(draft, ctx);
  assert.match(folderBox(html, '/vaults/team'), /\bchecked\b/);
  assert.doesNotMatch(html, /data-read="knowledgeVault"/);
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.deepEqual(saved.read.knowledgeFolders, ['/vaults/team']);
  assert.equal(saved.read.knowledgeVault, false);
});

test('an unmatched saved vault keeps reading, is reported as still in use and is not offered as a new pick', () => {
  const ctx = { zone: 'UTC', ai: AI, knowledge: { ...KNOWLEDGE, vault: '/elsewhere/vault' } };
  const old = draftFromAutomation({ ...TEMPLATES[0].automation, read: { ...TEMPLATES[0].automation.read, knowledgeVault: true } });
  const html = unescape(automationEditor(old, ctx));
  assert.match(html, /still in use/i);
  assert.match(tagWith(html, 'data-read="knowledgeVault"'), /\bchecked\b/);
  assert.equal(folderBox(html, '/elsewhere/vault'), '', 'the old vault is no Knowledge folder pick');
  const saved = toAutomation(editorDraft(formOf(html)));
  assert.equal(saved.read.knowledgeVault, true);
  assert.equal('knowledgeFolders' in saved.read, false);
  // A flow that does not read it is never offered the old vault.
  const fresh = automationEditor(draftFromAutomation(TEMPLATES[0].automation), ctx);
  assert.doesNotMatch(fresh, /data-read="knowledgeVault"/);
  assert.doesNotMatch(fresh, /still in use/i);
});

test('Send automatically disabled when the flow reads Knowledge folders', () => {
  const offered = html => !/<option value="auto_confident"[^>]*disabled/.test(sendOf(html, 0));
  const picked = draftFromAutomation(withOutcome({}, WORKFLOWS.mail, { read: { ...READ_OFF, knowledgeFolders: ['/vaults/notes'] } }));
  assert.ok(!offered(automationEditor(picked, { ...actionsCtx, knowledge: KNOWLEDGE })), 'knowledgeFolders');
  assert.equal(fieldForError('Attach at most 20 Knowledge and reference folders.'), 'auto-read');
});

test('the relevance step round-trips on a scheduled chat flow, and lets it track posts that need an answer', () => {
  const ctx = { zone: 'UTC', ai: AI };
  const track = { stages: [{ id: 'n', label: 'Needs us', kind: 'needs_us' }, { id: 'd', label: 'Done', kind: 'done' }] };
  const relevance = { description: 'New model releases', inboxFyi: true, trackNeedsAnswer: true };
  const saved = {
    id: 'auto-llm', name: 'LLM digest', enabled: true, trigger: { kind: 'schedule', days: [1, 2, 3, 4, 5], time: '08:45' },
    read: { chats: ['19:llm@thread.v2'], chatsDays: 1 }, prompt: 'Keep what matters.', ai: {}, deliver: { today: true }, relevance, track,
  };
  const draft = draftFromAutomation(saved);
  assert.equal(draft.relevanceOn, true);
  const out = toAutomation(draft);
  assert.deepEqual(out.relevance, relevance);
  // A scheduled flow with the relevance step can track (native's `trackable`).
  assert.deepEqual(out.track.stages, track.stages);
  const html = automationEditor(draft, ctx);
  assert.match(tagWith(html, 'name="auto-relevance-on"'), /\bchecked\b/);
  assert.match(html, /Also show in the Inbox/);
  assert.match(html, /Track posts that need an answer/);
  const back = toAutomation(editorDraft(formOf(html)));
  assert.deepEqual(back.relevance, relevance, 'round-trips through the rendered form');
  assert.deepEqual(back.track.stages, track.stages);
  // The booleans are left out when off; switched off, nothing is saved, and the track goes too.
  assert.deepEqual(toAutomation({ ...draft, relevanceInboxFyi: false, relevanceTrack: false }).relevance, { description: 'New model releases' });
  const off = toAutomation({ ...draft, relevanceOn: false });
  assert.equal(off.relevance, undefined);
  assert.equal(off.track, undefined);
  // A message trigger never writes it.
  const mail = { ...draftFromAutomation(v2(WORKFLOWS.mail)), relevanceOn: true, relevanceDescription: 'x' };
  assert.equal(toAutomation(mail).relevance, undefined);
  // Native's field names land on the editor's fields.
  const at = field => errorTarget({ code: 'validation', field, message: 'x' }, draft)?.field;
  assert.equal(at('relevance'), 'auto-relevance-on');
  assert.equal(at('relevance.description'), 'auto-relevance-description');
  assert.equal(at('relevance.trackNeedsAnswer'), 'auto-relevance-track');
});

test('the briefing round-trips through the editor draft and the contract fixture', () => {
  const { automation } = contract('automation-briefing');
  const saved = automation.data;
  assert.equal(saved.briefing.sections.length, 4);
  const draft = draftFromAutomation(saved);
  assert.equal(draft.briefing.length, 4);
  assert.deepEqual(toAutomation(draft).briefing, saved.briefing);
  // A flow without sections saves without the key.
  assert.equal('briefing' in toAutomation(draftFromAutomation({ ...saved, briefing: undefined })), false);
  // Only a scheduled flow carries it.
  assert.equal('briefing' in toAutomation({ ...draft, family: 'manual' }), false);
});

test('the sections editor adds, moves and removes sections, and the prompt is optional without Group chats', () => {
  const ctx = { zone: 'UTC', ai: {}, flows: [{ id: 'auto-budget', name: 'Budget requests' }] };
  const html = d => unescape(automationEditor(d, ctx));
  const base = draftFromAutomation({ ...contract('automation-briefing').automation.data, prompt: '' });
  const shown = html(base);
  assert.match(shown, /auto-brief-3-title/);
  assert.match(shown, /Budget requests/);
  assert.match(shown, /Instructions \(optional\)/);
  // A Group chats section makes the instructions required again.
  const withChats = withSectionAdded(base);
  assert.equal(withChats.briefing.length, 5);
  assert.equal(new Set(withChats.briefing.map(x => x.id)).size, 5);
  const chats = { ...withChats, briefing: withChats.briefing.map((x, i) => (i === 4 ? { ...x, title: 'Chats', source: 'read:chats' } : x)) };
  assert.doesNotMatch(html(chats), /Instructions \(optional\)/);
  assert.deepEqual(toAutomation(chats).briefing.sections[4].source, { read: 'chats' });
  // Reorder.
  const moved = withSectionMoved(base, 0, 1);
  assert.deepEqual(moved.briefing.map(x => x.id), ['s1', 's0', 's3', 's4']);
  assert.deepEqual(withSectionMoved(base, 0, -1).briefing.map(x => x.id), ['s0', 's1', 's3', 's4']);
  // A native error lands on the section's field.
  assert.equal(errorTarget({ code: 'validation', field: 'briefing.sections[1].title', message: 'x' }, base)?.field, 'auto-brief-1-title');
});

test('withStageMoved swaps a Track stage with its neighbour, and the rows offer move up and move down', () => {
  const base = templateDraft([...WORKFLOW_TEMPLATES, ...TEMPLATES].find(t => t.id === 'budget-requests'));
  const ids = base.track.stages.map(s => s.id);
  assert.ok(ids.length >= 3);
  const down = withStageMoved(base, 0, 1);
  assert.deepEqual(down.track.stages.map(s => s.id), [ids[1], ids[0], ...ids.slice(2)]);
  assert.deepEqual(withStageMoved(down, 1, -1).track.stages.map(s => s.id), ids);
  // Out of range leaves the draft as it was.
  assert.equal(withStageMoved(base, 0, -1), base);
  assert.equal(withStageMoved(base, ids.length - 1, 1), base);
  assert.equal(withStageMoved({ ...base, track: null }, 0, 1).track, null);
  // The saved record changes only in stage order.
  const before = toAutomation(base).track, after = toAutomation(down).track;
  assert.deepEqual({ ...after, stages: null }, { ...before, stages: null });
  assert.deepEqual(after.stages, [before.stages[1], before.stages[0], ...before.stages.slice(2)]);
  // Each row: move up (off on the first), move down (off on the last), then delete.
  const html = automationEditor(base, { zone: 'UTC', ai: {} });
  const last = ids.length - 1;
  assert.match(html, /<button [^>]*data-action="automation-stage-up"[^>]*disabled[^>]*data-index="0"|<button [^>]*data-action="automation-stage-up"[^>]*data-index="0"[^>]*disabled/);
  assert.match(html, new RegExp(`<button [^>]*data-action="automation-stage-down"[^>]*data-index="${last}"[^>]*>`));
  assert.equal((html.match(/data-action="automation-stage-up"/g) || []).length, ids.length);
  assert.equal((html.match(/data-action="automation-stage-down"/g) || []).length, ids.length);
  const row = html.slice(html.indexOf('name="auto-track-stage-1-id"'), html.indexOf('name="auto-track-stage-2-id"'));
  assert.ok(row.indexOf('automation-stage-up') < row.indexOf('automation-stage-down') && row.indexOf('automation-stage-down') < row.indexOf('automation-remove-stage'), 'up, down, delete');
});

test('the four flow templates carry the spec blocks, from one JSON file', async () => {
  const { readFileSync } = await import('node:fs');
  const json = JSON.parse(readFileSync(new URL('../workspace/flow-templates.json', import.meta.url), 'utf8'));
  assert.deepEqual(Object.keys(json), ['budget-requests', 'client-support', 'relevant-only', 'morning-briefing']);
  const { default: loaded } = await import('../workspace/flow-templates.js');
  assert.deepEqual(loaded, json, 'flow-templates.js is the JSON, regenerated');
  const by = id => WORKFLOW_TEMPLATES.find(t => t.id === id);
  for (const id of Object.keys(json)) {
    const { name, iconName, description, automation } = json[id];
    assert.deepEqual(by(id), { id, ...json[id], automation: { ...automation, templateId: id } }, id);
    for (const o of automation.outcomes || []) assert.equal(o.sendMode, 'ask_approval', `${id} ${o.name}`);
  }
  const b = json['budget-requests'];
  assert.equal(b.automation.trigger.event, 'mail_from');
  assert.ok(b.automation.meaning.description);
  assert.equal(b.checkSet.name, 'Budget request fields');
  assert.ok(b.checkSet.checks.some(c => c.kind === 'pattern'));
  assert.deepEqual(b.checkSet.checks.filter(c => c.kind === 'field').map(c => c.label), ['Amount', 'Period', 'Owner']);
  assert.ok(b.checkSet.checks.some(c => c.kind === 'custom' && /approv/i.test(c.instruction)));
  const [approve, details, owner] = b.automation.outcomes;
  assert.equal(approve.approvesRequest, true);
  assert.ok(approve.mention);
  assert.deepEqual([approve.moveTo, details.moveTo, owner.moveTo], ['waiting-operator', 'waiting-requester', 'waiting-requester']);
  assert.deepEqual(b.automation.track.stages.map(s => s.id), ['needs-you', 'waiting-operator', 'waiting-requester', 'set']);
  assert.deepEqual(b.automation.track.closingPhrases, ['budget set']);
  assert.equal(b.automation.track.critical, true);
  const c = json['client-support'].automation;
  assert.equal(c.trigger.event, 'channel_message');
  assert.deepEqual(c.trigger.channelPatterns.map(p => [p.match, p.text]), [['ends_with', 'support']]);
  assert.equal(c.track.limitMins, 240);
  assert.deepEqual(c.track.workingHours, { days: [1, 2, 3, 4, 5], start: '09:00', end: '19:00' });
  assert.equal(c.track.mentionsAtOnce, true);
  assert.equal(runsClaude(draftFromAutomation(c)), false);
  const r = json['relevant-only'].automation;
  assert.deepEqual(r.trigger.days, [1, 2, 3, 4, 5]);
  assert.ok(Array.isArray(r.read.channels) && r.relevance.description);
  assert.deepEqual([r.deliver.report, r.deliver.today], [true, true]);
  const m = json['morning-briefing'].automation;
  assert.deepEqual([m.trigger.time, m.trigger.days, m.catchUp], ['08:00', [1, 2, 3, 4, 5], true]);
  assert.deepEqual(m.briefing.sections.map(x => x.title), ['Critical', 'Clients', 'Needs reply', 'Tasks due', 'Relevant', 'Group chats', 'FYI']);
  assert.deepEqual(m.briefing.sections.map(x => x.source.read || x.source.flow), ['budget-requests', 'client-support', 'needsReply', 'tasksDue', 'relevant-only', 'chats', 'fyi']);
});

test('the briefing editor marks a section whose flow is off or missing', () => {
  const draft = { ...draftFromAutomation({ name: 'B', trigger: { kind: 'schedule', days: [1], time: '08:00' }, prompt: '', deliver: { today: true }, briefing: { sections: [{ id: 's1', title: 'Critical', source: { flow: 'f-on' } }, { id: 's2', title: 'Clients', source: { flow: 'f-off' } }, { id: 's3', title: 'Relevant', source: { flow: 'gone' } }] } }) };
  const html = automationEditor(draft, { zone: 'UTC', ai: AI, flows: [{ id: 'f-on', name: 'Budget', enabled: true }, { id: 'f-off', name: 'Clients', enabled: false }] });
  assert.equal((html.match(/ws-auto-flow-off/g) || []).length, 2);
});

test('a briefing task line with no conversation opens the task, without shifting the link indexes', () => {
  const run = contract('automation-run-briefing');
  const html = summaryHtml(run);
  assert.match(tagWith(html, 'data-action="task-open-today"'), /<button type="button"[^>]*data-action="task-open-today" data-id="t1"/);
  assert.match(html, /data-id="t1"[^>]*>Send the roadmap<\/button>/);
  // The web links keep their index among the summary's hrefs.
  const hrefs = run.data.output.summaryBlocks.flatMap(b => b.inlines).filter(i => i.href != null).map(i => i.href);
  hrefs.forEach((href, n) => assert.match(tagWith(html, `title="${href.replace(/[.?/]/g, '\\$&')}"`), new RegExp(`data-link="${n}"`)));
  assert.doesNotMatch(html, /href=/);
  // An id that would break out of the attribute is escaped.
  const odd = structuredClone(run);
  odd.data.output.summaryBlocks = [{ type: 'item', inlines: [{ text: 'x', taskId: '"><b>' }] }];
  assert.match(summaryHtml(odd), /data-id="&quot;&gt;&lt;b&gt;"/);
});

// ---------------------------------------------------------------- editorLayout

const STEP_ORDER = ['when', 'match', 'read', 'check', 'decide', 'outcomes', 'briefing', 'track', 'do'];
const templateOf = id => [...WORKFLOW_TEMPLATES, ...TEMPLATES].find(t => t.id === id);
/** The step that lists `id` in its fields or More options, '' when none does. */
const layoutStepOf = (layout, id) => layout.find(s => s.fields.includes(id) || s.more.includes(id))?.key || '';

test('editorLayout lists the steps in order, with the instructions under Decide only when there are outcomes', () => {
  const outcomes = templateDraft(templateOf('budget-requests'));
  const layout = editorLayout(outcomes, { ai: AI });
  const keys = layout.map(s => s.key);
  assert.deepEqual(keys, STEP_ORDER.filter(k => keys.includes(k)));
  assert.deepEqual(keys, ['when', 'match', 'read', 'check', 'decide', 'outcomes', 'track', 'do'].filter(k => keys.includes(k)));
  assert.ok(keys.includes('decide') && keys.includes('outcomes') && keys.includes('track'));
  assert.equal(layoutStepOf(layout, 'auto-prompt'), 'decide');
  const plain = editorLayout(templateDraft(templateOf('daily-9am')), { ai: AI });
  assert.equal(layoutStepOf(plain, 'auto-prompt'), 'do');
  assert.ok(!plain.some(s => s.key === 'decide'));
});

test('editorLayout shows the unanswered wait only where fieldShown did: a message trigger with the switch on', () => {
  const mail = templateDraft(templateOf('draft-replies'));
  const shownIn = d => editorLayout(d, { ai: AI }).filter(s => s.shown).some(s => s.fields.includes('auto-unanswered') || s.more.includes('auto-unanswered'));
  assert.equal(shownIn({ ...mail, unanswered: false }), false);
  assert.equal(shownIn({ ...mail, unanswered: true }), true);
  assert.equal(layoutStepOf(editorLayout({ ...mail, unanswered: true }, { ai: AI }), 'auto-unanswered'), 'match');
  assert.equal(shownIn({ ...templateDraft(templateOf('daily-9am')), unanswered: true }), false);
});

test('editorLayout puts profile, model, own hours, catch-up, relevance, patterns and meaning under More options', () => {
  const more = d => editorLayout(d, { ai: AI }).flatMap(s => s.more);
  const daily = more(templateDraft(templateOf('daily-9am')));
  for (const id of ['auto-profile', 'auto-model', 'auto-catchup', 'auto-relevance-on']) assert.ok(daily.includes(id), id);
  const budget = more(templateDraft(templateOf('budget-requests')));
  for (const id of ['auto-profile', 'auto-model', 'auto-track-hours-own', 'auto-pattern-0-text', 'auto-meaning-on']) assert.ok(budget.includes(id), id);
  const fields = editorLayout(templateDraft(templateOf('budget-requests')), { ai: AI }).flatMap(s => s.fields);
  for (const id of ['auto-profile', 'auto-model', 'auto-track-hours-own', 'auto-pattern-0-text', 'auto-meaning-on']) assert.ok(!fields.includes(id), id);
});

test('problemStep finds the step of a problem through its target, its field id or its field\'s root', () => {
  const layout = editorLayout(templateDraft(templateOf('budget-requests')), { ai: AI });
  assert.equal(problemStep({ field: 'track.stages' }, layout), 'track');
  assert.equal(problemStep({ field: 'track.stages' }, []), 'track');
  assert.equal(problemStep({ field: 'track.stages', target: 'auto-track-stage-0-label' }, layout), 'track');
  assert.equal(problemStep({ field: 'outcomes[1].addTask', target: 'auto-outcome-1-task' }, layout), 'outcomes');
  assert.equal(problemStep({ field: 'prompt' }, layout), 'decide');
  assert.equal(problemStep({ field: 'senders' }, layout), 'match');
  assert.equal(problemStep({ field: 'name' }, layout), 'name');
  assert.equal(problemStep({ field: 'nothing.here' }, layout), null);
});

test('fieldShown answers every template\'s fields as before editorLayout (snapshot)', () => {
  const before = JSON.parse(readFileSync(new URL('./fixtures/editor-field-shown.json', import.meta.url), 'utf8'));
  assert.deepEqual(Object.keys(before).sort(), [...WORKFLOW_TEMPLATES, ...TEMPLATES].map(t => t.id).sort());
  assert.equal(Object.keys(before).length, 14);
  for (const [id, answers] of Object.entries(before)) {
    const draft = templateDraft(templateOf(id));
    for (const [field, shown] of Object.entries(answers)) assert.equal(fieldShown(draft, field, {}), shown, `${id} ${field}`);
  }
});

// ---------------------------------------------------------------- the panel: rail and selected step (workflow-editor-ux task 5)

/** Every step section's key with whether it is hidden, in order. */
const stepSections = html => [...html.matchAll(/<section\b[^>]*\bclass="ws-auto-step"[^>]*>/g)].map(([tag]) => [tag.match(/data-step="([a-z]+)"/)[1], /\shidden(\s|>)/.test(tag)]);
const visibleSteps = html => stepSections(html).filter(([, hidden]) => !hidden).map(([key]) => key);
const templateDraftOf = id => templateDraft(templateOf(id));
/** The rail option of `key`, its opening tag. */
const railOption = (html, key) => html.match(new RegExp(`<button\\b[^>]*role="option"[^>]*data-step="${key}"[^>]*>`))?.[0] || '';

test('AC1: the rail lists Describe the flow, then the numbered steps with sentence titles, then Add step; the first step is selected', () => {
  const draft = templateDraftOf('budget-requests');
  const { name, body } = automationEditorParts(draft, { zone: 'UTC', ai: AI, editor: newEditorState() });
  // The name sits in the header part, not among the steps.
  assert.match(name, /id="auto-name"/);
  assert.doesNotMatch(body, /id="auto-name"/);
  assert.equal(automationEditor(draft, { zone: 'UTC', ai: AI, editor: newEditorState() }), name + body);
  const rail = body.slice(body.indexOf('class="ws-auto-rail"'), body.indexOf('class="ws-auto-pane"'));
  // Only options sit in the listbox: the Steps label names their group, and Add step follows the list.
  assert.match(body, /<div class="ws-auto-rail">\s*<div class="ws-auto-rail-list" role="listbox" aria-label="Steps">/);
  const listbox = rail.slice(rail.indexOf('role="listbox"'), rail.indexOf('ws-auto-add-step'));
  assert.doesNotMatch(listbox, /role="menuitem"/);
  assert.match(listbox, /role="group" aria-labelledby="auto-rail-sec"><span class="ws-auto-rail-sec" id="auto-rail-sec" role="presentation">Steps<\/span>/);
  // One Tab stop: the selected option; the arrows move between the rest.
  assert.equal((rail.match(/role="option"[^>]*tabindex="0"/g) || []).length, 1);
  const options = [...rail.matchAll(/<button\b[^>]*role="option"[^>]*data-step="([a-z]+)"/g)].map(m => m[1]);
  const layout = editorLayout(draft, { ai: AI, editor: newEditorState() }).filter(s => s.shown).map(s => s.key);
  assert.deepEqual(options, ['describe', ...layout], 'Describe the flow, then one option per shown step');
  assert.match(rail, /Describe the flow/);
  assert.ok(rail.indexOf('Describe the flow') < rail.indexOf('data-step="when"'));
  assert.ok(rail.lastIndexOf('role="option"') < rail.indexOf('Add step'), 'Add step comes last');
  // Numbered from 1, with "Kind: sentence" titles.
  layout.forEach((key, i) => assert.match(rail, new RegExp(`data-step="${key}"[^>]*><span class="ws-auto-rail-num">${i + 1}</span>`), key));
  assert.equal(railTitle(body, 'when'), 'When: an Outlook mail arrives from a sender');
  assert.match(railTitle(body, 'track'), /^Track: /);
  // The first step is selected: only its form shows, in the rail too.
  assert.deepEqual(visibleSteps(body), ['when']);
  assert.match(railOption(body, 'when'), /aria-selected="true"/);
  assert.match(railOption(body, 'when'), /tabindex="0"/);
  assert.match(railOption(body, 'track'), /tabindex="-1"/);
  assert.match(railOption(body, 'describe'), /aria-selected="false"/);
  for (const key of layout.slice(1)) assert.match(railOption(body, key), /aria-selected="false"/, key);
  // Previous / Next under the form: none before step 1, Next names the step after.
  const pane = body.slice(body.indexOf('class="ws-auto-pane"'));
  assert.doesNotMatch(pane, /data-action="automation-step-prev"/);
  assert.match(pane, /data-action="automation-step-next"[^>]*><span>Next: Match<\/span>/);
});

test('AC1: Describe the flow selected shows its box alone, with no pager', () => {
  const html = automationEditor(templateDraftOf('daily-9am'), { zone: 'UTC', ai: AI, editor: { ...newEditorState(), selected: 'describe' } });
  assert.deepEqual(visibleSteps(html), ['describe']);
  assert.match(stepOf(html, 'describe'), /id="auto-describe"/);
  assert.match(stepOf(html, 'describe'), /✦ Build steps/);
  assert.doesNotMatch(html, /data-action="automation-step-(prev|next)"/);
  assert.match(railOption(html, 'describe'), /aria-selected="true"/);
});

test('stepTitle reads each step as a sentence, with a faint placeholder for a missing value', () => {
  const { unansweredMins, ...bare } = WORKFLOWS.mail;
  void unansweredMins;
  const mail = draftFromAutomation(v2({ ...bare, senders: [], keywords: [] }));
  assert.deepEqual(stepTitle('when', mail), { text: 'an Outlook mail arrives from a sender' });
  assert.deepEqual(stepTitle('match', mail), { text: 'from', placeholder: 'no sender yet' });
  assert.equal(stepTitle('match', draftFromAutomation(v2(WORKFLOWS.mail))).placeholder, undefined);
  assert.deepEqual(stepTitle('do', mail), { text: 'a card on Today' });
  assert.deepEqual(stepTitle('when', draftFromAutomation(v2(WORKFLOWS.scheduleTime))), { text: 'weekdays at 09:00' });
  const html = automationEditor(mail, { zone: 'UTC', ai: AI, editor: newEditorState() });
  assert.match(html.slice(html.indexOf(railOption(html, 'match'))).split('</button>')[0], /<span class="ws-auto-ph">no sender yet<\/span>/);
  assert.equal(railTitle(html, 'match'), 'Match: from no sender yet');
  // A stage without a name reads as one.
  const tracked = { ...templateDraftOf('budget-requests') };
  tracked.track = { ...tracked.track, stages: tracked.track.stages.map((x, i) => (i === 0 ? { ...x, label: '' } : x)) };
  assert.equal(stepTitle('track', tracked).placeholder, 'unnamed stage');
});

test('AC2: picking a step shows its form alone and keeps every other step’s values in the form', () => {
  const draft = templateDraftOf('budget-requests');
  const ctx = editor => ({ zone: 'UTC', ai: AI, editor: { ...newEditorState(), ...editor } });
  const first = automationEditor(draft, ctx({}));
  const keys = shownSteps(first);
  for (const key of [...keys, 'describe']) {
    const html = automationEditor(draft, ctx({ selected: key }));
    assert.deepEqual(visibleSteps(html), [key], key);
    assert.match(railOption(html, key), /aria-selected="true"/, key);
    // Hidden, never removed: the same FormData, so the same draft and record.
    assert.deepEqual(editorDraft(formOf(html)), editorDraft(formOf(first)), key);
    assert.deepEqual([...formOf(html).entries()], [...formOf(first).entries()], key);
  }
  // Previous and Next walk the shown steps.
  const mid = automationEditor(draft, ctx({ selected: keys[1] }));
  assert.equal(keys[0], 'when');
  assert.match(mid, /data-action="automation-step-prev"[^>]*>(?:<svg[^]*?<\/svg>)?<span>Previous: When<\/span>/);
  assert.match(mid, new RegExp(`data-action="automation-step-next"[^>]*>(?:<svg[^]*?</svg>)?<span>Next: `));
  const last = automationEditor(draft, ctx({ selected: keys.at(-1) }));
  assert.doesNotMatch(last, /data-action="automation-step-next"/);
});

test('selectedStep keeps a shown choice and falls back to the nearest shown step when the choice is hidden', () => {
  const mail = templateDraftOf('budget-requests');
  const layout = editorLayout(mail, { ai: AI });
  assert.equal(selectedStep(null, layout), 'when');
  assert.equal(selectedStep({ selected: 'describe' }, layout), 'describe');
  assert.equal(selectedStep({ selected: 'track' }, layout), 'track');
  // Track taken away: the nearest shown step (Do, after it), the earlier one on a tie.
  const untracked = editorLayout({ ...mail, track: null }, { ai: AI });
  assert.equal(selectedStep({ selected: 'track' }, untracked), 'do');
  assert.equal(selectedStep({ selected: 'read' }, [{ key: 'match', shown: true }, { key: 'check', shown: true }]), 'match', 'a tie goes to the earlier step');
  // A schedule has no Match: the nearest is When.
  const schedule = editorLayout({ ...mail, family: 'schedule' }, { ai: AI });
  assert.ok(!schedule.find(s => s.key === 'match')?.shown);
  assert.equal(selectedStep({ selected: 'match' }, schedule), 'when');
  // The render agrees.
  assert.deepEqual(visibleSteps(automationEditor({ ...mail, track: null }, { zone: 'UTC', ai: AI, editor: { ...newEditorState(), selected: 'track' } })), ['do']);
});

test('AC19: a step with a field Build could not fill carries the unresolved mark in the rail', () => {
  const draft = draftFromAutomation({ ...v2({ ...WORKFLOWS.mail, senders: [] }), outcomes: [OUTCOMES[0], { ...OUTCOMES[1], mention: undefined }] });
  const unresolved = [{ field: 'outcomes', index: 1, part: 'mention', hint: 'Choose who to mention.' }, { field: 'senders', hint: 'Who sends these?' }];
  const html = automationEditor(draft, { zone: 'UTC', ai: AI, editor: { ...newEditorState(), unresolved } });
  assert.match(railOption(html, 'outcomes'), /data-unresolved="true"/);
  assert.match(railOption(html, 'match'), /data-unresolved="true"/);
  for (const key of ['when', 'decide', 'do']) assert.doesNotMatch(railOption(html, key), /data-unresolved/, key);
  // Filled in (Build's list empty): no mark.
  assert.doesNotMatch(automationEditor(draft, { zone: 'UTC', ai: AI, editor: newEditorState() }), /role="option"[^>]*data-unresolved/);
});

test('AC16: every template, under every selected step, saves through the panel’s markup what the editor saves', () => {
  const picks = { 'chats-digest': { chats: ['19:llm@thread.v2'] } };
  for (const t of [...WORKFLOW_TEMPLATES, ...TEMPLATES]) {
    const draft = { ...templateDraft(t), ...(picks[t.id] || {}) };
    const ctx = selected => ({ zone: 'UTC', ai: AI, editor: { ...newEditorState(), selected } });
    const first = automationEditor(draft, ctx(null));
    const expected = toAutomation(draft);
    for (const key of [null, 'describe', ...shownSteps(first)]) {
      const back = editorDraft(formOf(automationEditor(draft, ctx(key))));
      assert.deepEqual(back, editorDraft(formOf(first)), `${t.id} ${key}`);
      assert.deepEqual(toAutomation(back), expected, `${t.id} ${key}`);
    }
  }
  assert.equal([...WORKFLOW_TEMPLATES, ...TEMPLATES].length, 14);
});

// ---------------------------------------------------------------- the problems (workflow-editor-ux task 7)

/** The whole rail option of step `key`, its inside included. */
const railItem = (html, key) => html.match(new RegExp(`<button\\b[^>]*role="option"[^>]*data-step="${key}"[^>]*>[^]*?</button>`))?.[0] || '';
/** A mail workflow with no name, no sender and no instructions: three problems, in two steps and the name. */
const unfinishedMail = () => draftFromAutomation(v2({ ...WORKFLOWS.mail, senders: [] }, { name: '', prompt: '' }));

test('AC7: placeProblems puts each problem at its shown field and step, the name first and the rest in step order', () => {
  const draft = unfinishedMail();
  const placed = placeProblems(draftProblems(draft), draft, { ai: AI });
  assert.deepEqual(placed.map(p => [p.at, p.step]), [['auto-name', 'name'], ['auto-senders', 'match'], ['auto-prompt', 'do']]);
  // A field the form does not show: no place, so the footer lists it.
  const off = placeProblems([{ field: 'capUsd', message: 'The cost cap must be between 0.01 and 100 US dollars.', source: 'core' }], { ...draft, profile: 'claude' }, { ai: AI });
  assert.deepEqual(off.map(p => [p.at, p.step]), [[null, null]]);
});

test('AC7: before a Save nothing is flagged; after a failed one every problem shows at its field, marked Required, with rail counts', () => {
  const draft = unfinishedMail();
  const quiet = automationEditor(draft, { zone: 'UTC', ai: AI });
  assert.doesNotMatch(quiet, /ws-field-error/);
  assert.doesNotMatch(quiet, /ws-auto-rail-count/);
  const placed = placeProblems(draftProblems(draft), draft, { ai: AI });
  const html = automationEditor(draft, { zone: 'UTC', ai: AI, error: placed });
  for (const [id, message] of [['auto-name', 'Give the workflow a name.'], ['auto-senders', 'Add at least one sender or domain for this trigger.'], ['auto-prompt', 'Write the instructions for the workflow.']]) {
    assert.match(tagWith(html, `id="${id}"`), /aria-invalid="true"/, id);
    assert.match(html, new RegExp(`<p class="ws-field-error" id="${id}-error" data-error-for="${id}"[^>]*>${message.replace(/[.]/g, '\\.')} <span class="ws-field-required">Required</span></p>`), id);
  }
  // A count on each step with a problem, its subtitle the first problem; none for the name.
  assert.match(railItem(html, 'match'), /<small class="ws-auto-rail-problem">Add at least one sender or domain for this trigger\.<\/small>[^]*<span class="ws-auto-rail-count" aria-hidden="true">1<\/span><span class="ws-sr">, 1 problem to fix<\/span>/);
  assert.match(railItem(html, 'do'), /ws-auto-rail-count" aria-hidden="true">1</);
  for (const key of ['describe', 'when']) assert.doesNotMatch(railItem(html, key), /ws-auto-rail-count|ws-auto-rail-problem/, key);
  // A core refusal shows its text as sent, without Required.
  const core = automationEditor(draft, { zone: 'UTC', ai: AI, error: placeProblems([{ field: 'senders', message: 'The automation refuses this sender.', source: 'core' }], draft, { ai: AI }) });
  assert.match(core, /data-error-for="auto-senders"[^>]*>The automation refuses this sender\.<\/p>/);
});

test('AC7: the footer counts every problem, the name and the unplaced ones too, with Go to next problem and the save note', () => {
  const draft = unfinishedMail();
  const placed = placeProblems([...draftProblems(draft), { field: null, message: 'You can keep up to 50 automations. Delete one first.', source: 'core' }], draft, { ai: AI });
  const { status, note } = editorFooterStatus(placed, { attempted: true });
  assert.match(status, /4 problems to fix/);
  assert.match(status, /data-action="automation-next-problem"[^>]*>[^]*Go to next problem/);
  assert.match(status, /<p class="ws-auto-foot-line">You can keep up to 50 automations\. Delete one first\.<\/p>/, 'a refusal with no field gets a footer line');
  assert.match(note, /Fix 4 problems to save/);
  assert.equal(editorFooterStatus(placed.slice(0, 1), { attempted: true }).note.includes('Fix 1 problem to save'), true);
  assert.equal(editorFooterStatus(placed, { attempted: false }).note, '', 'no note before a Save');
  const none = editorFooterStatus([], { attempted: true });
  assert.match(none.status, /Nothing is saved until you save\./);
  assert.equal(none.note, '');
});

test('AC9: coreProblem keeps the core\'s text as sent, at its field when shown and for the footer when not', () => {
  const draft = unfinishedMail();
  const err = (field, message, code = 'validation') => Object.assign(new Error(message), { code, field });
  assert.deepEqual(coreProblem(err('senders', 'Use up to 50 senders for this automation.'), draft), { field: 'senders', target: 'auto-senders', message: 'Use up to 50 senders for this automation.', source: 'core' });
  // No field and no sentence the editor knows: still a problem, the footer's.
  assert.deepEqual(coreProblem(err(undefined, 'You can keep up to 50 automations. Delete one first.'), draft), { field: null, message: 'You can keep up to 50 automations. Delete one first.', source: 'core' });
  assert.equal(coreProblem(err('name', 'Your inbox changed.', 'stale_view'), draft), null, 'not a refusal of the workflow');
});

// ---- Task 8: More options, the model label and the sending setting (AC4–AC6)

/** The `<details class="ws-auto-more" data-more="<key>">` block, '' when the editor has none. */
function moreOf(html, key) {
  const at = html.indexOf(`<details class="ws-auto-more" data-more="${key}"`);
  return at < 0 ? '' : html.slice(at, html.indexOf('</details>', at) + 10);
}
const moreTag = (html, key) => moreOf(html, key).match(/^<details[^>]*>/)?.[0] || '';
const editorCtx = (extra = {}) => ({ zone: 'UTC', ai: AI, editor: newEditorState(), ...extra });

test('AC4: More options is closed with a set count, and the essential fields come first', () => {
  const draft = draftFromAutomation(v2(WORKFLOWS.mail, { trigger: { ...WORKFLOWS.mail, patterns: [{ field: 'subject', pattern: 'invoice \\d+', negate: false }] } }));
  const html = automationEditor({ ...draft, meaningOn: true, meaningDescription: 'Someone asks me to approve a budget' }, editorCtx());
  const match = stepOf(html, 'match');
  const more = moreOf(match, 'match');
  assert.ok(more, 'Match has More options');
  assert.doesNotMatch(moreTag(match, 'match'), /\sopen/, 'closed when the step opens');
  assert.match(more, /<summary[^>]*>[^]*More options · 2 set[^]*<\/summary>/, 'a pattern and Match by meaning are set');
  for (const id of ['auto-pattern-0-text', 'auto-pattern-1-text', 'auto-meaning-on', 'auto-meaning-description']) assert.match(more, new RegExp(`id="${id}"`), id);
  for (const id of ['auto-senders', 'auto-keywords', 'auto-mention']) {
    assert.doesNotMatch(more, new RegExp(`id="${id}"`), id);
    assert.ok(match.indexOf(`id="${id}"`) < match.indexOf('ws-auto-more'), `${id} comes before More options`);
  }
  // Nothing set reads "none set".
  assert.match(moreOf(automationEditor(draftFromAutomation(v2(WORKFLOWS.mail)), editorCtx()), 'match'), /More options · none set/);
  // An open section stays open through the redraw (`editorState.openMore`).
  const es = newEditorState();
  es.openMore.add('match');
  assert.match(moreTag(automationEditor(draft, editorCtx({ editor: es })), 'match'), /\sopen(\s|>)/);
});

test('AC4: every field editorLayout puts under More options sits in its step’s section', () => {
  const schedule = { ...draftFromAutomation(v2(WORKFLOWS.scheduleTime, { catchUp: true })), relevanceOn: true, relevanceDescription: 'x' };
  const tracked = draftFromAutomation(v2(WORKFLOWS.mail, { track: { ...TRACK, workingHours: { days: [1, 2], start: '08:00', end: '17:00' } } }));
  const outcomes = draftFromAutomation(v2(WORKFLOWS.mail, { outcomes: OUTCOMES, ai: { profile: 'codemie:prod', model: null } }));
  const cases = [[schedule, ['when', 'read', 'do']], [tracked, ['match', 'track', 'do']], [outcomes, ['decide']]];
  for (const [draft, keys] of cases) {
    const ctx = editorCtx();
    const html = automationEditor(draft, ctx);
    const layout = editorLayout(draft, ctx);
    for (const key of keys) {
      const more = moreOf(stepOf(html, key), key);
      assert.ok(more, `${key} has More options`);
      for (const id of layout.find(s => s.key === key).more) assert.match(more, new RegExp(`id="${id}"`), `${key}: ${id}`);
    }
  }
  assert.match(moreOf(automationEditor(schedule, editorCtx()), 'when'), /More options · 1 set/, 'catch-up');
  assert.match(moreOf(automationEditor(tracked, editorCtx()), 'track'), /More options · 1 set/, 'own working hours');
  assert.match(moreOf(automationEditor(outcomes, editorCtx()), 'decide'), /More options · 1 set/, 'a chosen profile');
  // The cost cap stays with the instructions.
  assert.doesNotMatch(moreOf(automationEditor(schedule, editorCtx()), 'do'), /id="auto-cap"/);
});

test('AC5: the default model reads “Same as default (<model>)”, or the profile’s name when its model is not known', () => {
  const base = newAutomationDraft();
  const label = (draft, ai = AI) => automationEditor(draft, { zone: 'UTC', ai }).match(/<select[^>]*name="auto-model"[^>]*>\s*<option value=""[^>]*>([^<]*)</)?.[1];
  assert.equal(label(base), 'Same as default (Claude Code)', 'the default route is Claude Code, which names no model');
  const routed = { ...AI, settings: { ...AI.settings, routes: { ...AI.settings.routes, automation: { profile: 'codemie:prod', model: null } } } };
  assert.equal(label(base, routed), 'Same as default (claude-sonnet-4-5)');
  const routedModel = { ...AI, settings: { ...AI.settings, routes: { automation: { profile: 'codemie:prod', model: 'claude-haiku-4-5' } } } };
  assert.equal(label(base, routedModel), 'Same as default (claude-haiku-4-5)');
  assert.equal(label({ ...base, profile: 'codemie:prod' }), 'Same as default (claude-sonnet-4-5)');
  assert.equal(label({ ...base, profile: 'claude' }), 'Same as default (Claude Code)');
  for (const draft of [base, { ...base, profile: 'claude' }, { ...base, profile: 'codemie:prod' }]) assert.doesNotMatch(automationEditor(draft, { zone: 'UTC', ai: AI }), /Model of the default route/);
});

const sendingOf = html => html.match(/<select[^>]*id="auto-sending"[^]*?<\/select>/)?.[0] || '';
const withOutcomes = (outcomes, trigger = WORKFLOWS.mail, more = {}) => draftFromAutomation(v2(trigger, { outcomes, ...more }));
const sendModes = (...modes) => modes.map((m, i) => ({ ...OUTCOMES[i % 2], id: `o${i}`, sendMode: m }));

test('AC6: sendingSetting derives one value from the outcomes that send, with approvals left out', () => {
  assert.deepEqual(sendingSetting(withOutcomes(sendModes('ask_approval', 'ask_approval'))), { value: 'ask_approval' });
  assert.deepEqual(sendingSetting(withOutcomes(sendModes('auto_confident', 'auto_confident'))), { value: 'auto_confident' });
  assert.deepEqual(sendingSetting(withOutcomes(sendModes('auto_confident', 'ask_approval'))), { value: 'mixed' });
  const approving = [{ ...OUTCOMES[0], id: 'a', sendMode: 'ask_approval', approvesRequest: true }, { ...OUTCOMES[1], id: 'b', sendMode: 'auto_confident' }];
  assert.deepEqual(sendingSetting(withOutcomes(approving)), { value: 'auto_confident' }, 'an approval does not make it Mixed');
  const blocked = sendingSetting(withOutcomes(sendModes('ask_approval'), WORKFLOWS.mail, { read: { ...READ_OFF, channels: ['team-1:chan-1'], chatsDays: 1 } }));
  assert.equal(blocked.value, 'ask_approval');
  assert.match(blocked.autoBlocked, /Teams channels/);
});

test('AC6: “When sending replies” sits under the outcomes, Mixed cannot be picked, a blocked option shows off with its reason', () => {
  const html = automationEditor(withOutcomes(sendModes('ask_approval', 'ask_approval')), editorCtx());
  const setting = sendingOf(stepOf(html, 'outcomes'));
  assert.match(setting, /data-action="automation-sending"/);
  assert.doesNotMatch(setting, /\sname=/, 'no stored flow-level field');
  assert.match(setting, /<option value="ask_approval" selected>Ask me first<\/option>/);
  assert.match(setting, /<option value="auto_confident">Send automatically<\/option>/);
  assert.doesNotMatch(setting, /Mixed/);
  assert.match(stepOf(html, 'outcomes'), /When sending replies/);
  const mixed = sendingOf(automationEditor(withOutcomes(sendModes('auto_confident', 'ask_approval')), editorCtx()));
  assert.match(mixed, /<option value="mixed" selected disabled>Mixed: set per outcome<\/option>/);
  const blocked = automationEditor(withOutcomes(sendModes('ask_approval'), WORKFLOWS.channel), editorCtx());
  assert.match(sendingOf(blocked), /<option value="auto_confident" disabled>Send automatically: off, [^<]+<\/option>/);
  // Each outcome's own choice is under its More options, as "Ask me first" / "Send automatically".
  const card = outcomeCard(html, 0);
  const own = moreOf(card, 'outcome-o0');
  assert.match(own, /More options · sending: asks you first/);
  assert.match(own, /<select[^>]*name="auto-outcome-0-send"[^>]*>\s*<option value="ask_approval" selected>Ask me first<\/option>/);
  assert.ok(editorLayout(withOutcomes(sendModes('ask_approval', 'ask_approval')), editorCtx()).find(s => s.key === 'outcomes').more.includes('auto-outcome-1-send'));
  // The outcomes summary no longer appends "Ask me".
  assert.doesNotMatch(stepTitle('outcomes', withOutcomes(sendModes('ask_approval', 'ask_approval'))).text, /Ask me/);
});

test('AC6: saving keeps each outcome’s sendMode exactly; a new outcome takes the setting, Ask me first when Mixed', () => {
  const automation = v2(WORKFLOWS.mail, { outcomes: sendModes('auto_confident', 'ask_approval') });
  assert.deepEqual(toAutomation(editorDraft(formOf(automationEditor(draftFromAutomation(automation), editorCtx())))), automation);
  const added = modes => withOutcomeAdded(withOutcomes(sendModes(...modes))).outcomes.at(-1).sendMode;
  assert.equal(added(['auto_confident', 'auto_confident']), 'auto_confident');
  assert.equal(added(['ask_approval']), 'ask_approval');
  assert.equal(added(['auto_confident', 'ask_approval']), 'ask_approval', 'Mixed starts on Ask me first');
  // Ticking "Approves a request" sets that outcome to Ask me first.
  const f = formOf(automationEditor(withOutcomes(sendModes('auto_confident')), editorCtx()));
  f.set('auto-outcome-0-approves', 'on');
  const ticked = editorDraft(f);
  assert.equal(ticked.outcomes[0].sendMode, 'ask_approval');
  assert.match(sendOf(automationEditor(ticked, editorCtx()), 0), /<option value="ask_approval" selected>Ask me first<\/option>/);
});

test('AC13: Add step carries one plus, Help me write sits in the label row, own hours drop the "Off" hint', () => {
  const ctx = { zone: 'UTC', ai: AI, editor: newEditorState() };
  const html = automationEditor(draftFromAutomation(v2(WORKFLOWS.scheduleTime)), ctx);
  const add = html.match(/<summary[^>]*>(?:(?!<\/summary>)[^])*Add step[^]*?<\/summary>/)[0];
  assert.equal((add.match(/ws-icon|\+/g) || []).length, 1, add);
  assert.match(add, /<span>Add step<\/span>/);
  const row = html.match(/<span class="ws-auto-label-row">[^]*?<\/span><\/span>|<span class="ws-auto-label-row">(?:(?!<textarea)[^])*/)[0];
  assert.match(row, /<label[^>]*for="auto-prompt"/);
  assert.match(row, /Help me write/, 'Help me write in the label row');
  const hours = draft => automationEditor(draft, trackCtx());
  const off = hours(draftFromAutomation(v2(WORKFLOWS.dm, { track: TRACK })));
  assert.match(off, /Off: the workspace hours from Settings apply\./);
  const on = hours(draftFromAutomation(v2(WORKFLOWS.dm, { track: { ...TRACK, workingHours: { days: [1, 2, 3, 4, 5], start: '09:00', end: '18:00' } } })));
  assert.doesNotMatch(on, /Off: the workspace hours/);
});

test('AC14: the light --ws-faint is #6B6B6B', () => {
  const css = readFileSync(new URL('../workspace/workspace.css', import.meta.url), 'utf8');
  const light = css.split('--ws-faint:').slice(1).map(x => x.slice(0, 7));
  assert.ok(light.includes('#6B6B6B'), light.join());
  assert.ok(!light.includes('#999999'), 'no light #999999 faint left');
});

test('the rail subtitle of a stage-name problem is one short sentence, a core problem keeps its text', () => {
  const draft = draftFromAutomation(v2(WORKFLOWS.dm, { track: { ...TRACK, stages: [...TRACK.stages.slice(0, 2), { id: 'x', label: '', kind: 'needs_us' }, { id: 'done', label: '', kind: 'done' }] } }));
  const problems = draftProblems(draft);
  const stage = problems.find(p => p.target === 'auto-track-stage-3-label');
  assert.equal(stage.rail, 'Name stage 4 (Done)');
  assert.equal(stage.message, 'Give this Done stage a name.');
  const html = automationEditor(draft, { zone: 'UTC', ai: AI, editor: newEditorState(), error: placeProblems([...problems, { field: 'senders', message: 'The automation refuses this sender.', source: 'core' }], draft, { ai: AI }) });
  assert.match(railItem(html, 'track'), /<small class="ws-auto-rail-problem">Name stage 3 \(Needs us\)<\/small>/);
  assert.match(html, /Give this Done stage a name\./, 'the field keeps the long sentence');
});

// ---------------------------------------------------------------- review fixes (workflow-editor-ux code review)

test('draftProblems turns an unexpected failure into one problem rather than throwing', () => {
  const problems = draftProblems({ ...newAutomationDraft(), name: 'Mine', prompt: 'Do it.', extraRefDirs: 5 });
  assert.equal(problems.length, 1);
  assert.equal(problems[0].source, 'editor');
  assert.equal(problems[0].field, null);
  assert.ok(problems[0].message);
});

test('a field sentence is no alert of its own: the field it describes carries it', () => {
  const html = fieldErrorHtml('auto-name', [{ message: 'Give the workflow a name.', source: 'editor' }]);
  assert.match(html, /id="auto-name-error"/);
  assert.doesNotMatch(html, /role="alert"/);
});

test('every field the core names is one some editor layout shows, so its refusal shows at the field', () => {
  const daily = templateDraft(templateOf('daily-9am'));
  const mail = templateDraft(templateOf('budget-requests'));
  const drafts = [
    ...[...WORKFLOW_TEMPLATES, ...TEMPLATES].map(t => templateDraft(t)),
    { ...daily, cadence: 'interval' }, { ...mail, unanswered: true }, { ...daily, family: 'flag' }, { ...daily, reply: 'post' },
    { ...daily, checks: [{ plugin: 'p', id: 'c' }] },
  ];
  const fields = ['name', 'prompt', 'days', 'time', 'everyMins', 'windowEnd', 'senders', 'channels', 'keywords', 'unansweredMins', 'beforeMins', 'scope',
    'mentionOrName', 'category', 'deliver', 'read', 'capUsd', 'postTarget', 'checks', 'outcomes', 'track', 'track.limitMins',
    'track.workingHours.days', 'track.workingHours.start', 'track.workingHours.end', 'track.mentionsAtOnce'];
  for (const field of fields) assert.ok(drafts.some(d => errorTarget({ code: 'validation', field, message: 'x' }, d, {})), field);
});

test('a step title keeps the capital of a weekday', () => {
  assert.equal(stepTitle('when', { ...newAutomationDraft(), days: [1] }).text, 'Mondays at 09:00');
  assert.equal(stepTitle('when', { ...newAutomationDraft(), days: [1, 3] }).text, 'Mon and Wed at 09:00');
  assert.equal(stepTitle('when', { ...newAutomationDraft(), days: [1, 2, 3, 4, 5] }).text, 'weekdays at 09:00');
});

test('a redraw adds no pattern row: the blank row for the next filter is not part of the draft', () => {
  const form = new FormData();
  for (const [k, v] of [['auto-family', 'message'], ['auto-event-message', 'mail_from'], ['auto-pattern-0-field', 'subject'], ['auto-pattern-0-text', 'invoice'],
    ['auto-pattern-1-field', 'subject'], ['auto-pattern-1-text', ''], ['auto-pattern-2-field', 'body'], ['auto-pattern-2-text', '']]) form.append(k, v);
  const draft = editorDraft(form);
  assert.deepEqual(draft.patterns.map(p => [p.field, p.pattern]), [['subject', 'invoice'], ['body', '']], 'the blank default row goes; a row with a choice made stays');
  const blank = new FormData();
  blank.append('auto-pattern-0-field', 'subject');
  blank.append('auto-pattern-0-text', '');
  assert.deepEqual(editorDraft(blank).patterns, []);
});

test('the row of a workflow that is on says when it matches no channel, not before the list is read', () => {
  const row = (change, listed = true) => {
    const s = withClientFlow(snapshot(), change);
    if (!listed) s.records = s.records.filter(r => !(r.kind === 'catalog' && r.id === 'channels'));
    const html = page(s, { tab: 'workflows' });
    return html.slice(html.indexOf('data-automation="auto-clients"'), html.indexOf('data-automation="auto-clients"') + 2500).split('ws-auto-row')[0];
  };
  const gone = { trigger: { kind: 'event', event: 'channel_message', channelPatterns: [{ teams: ['team-delivery'], match: 'is', text: 'gone' }] } };
  assert.match(row(gone), /Matches no channel/);
  assert.doesNotMatch(row({}), /Matches no channel/);
  assert.doesNotMatch(row({ ...gone, enabled: false }), /Matches no channel/);
  assert.doesNotMatch(row(gone, false), /Matches no channel/);
});

// ---------------------------------------------------------------- Workflows switched off (Settings › General)

test('with Workflows off the hub shows only what the Twin does, and Today drops their results', () => {
  const on = withTwin(withAutomations(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW), NOW);
  const off = { ...on, settings: { ...on.settings, workflows: false } };
  const page = s => hub(s);
  assert.match(page(on), /data-action="automation-new"/);
  const html = page(off);
  for (const gone of [/data-action="automation-new"/, /Reports &amp; Briefings/, /data-tab="auto-list"/]) assert.doesNotMatch(html, gone);
  for (const kept of [/data-tab="auto-catchup"/, /data-tab="auto-rules"/, /data-tab="auto-runs"/, /Auto-replies/]) assert.match(html, kept);
  assert.match(hub(on, { tab: 'runs' }), /Workflow runs/);
  assert.match(hub(off, { tab: 'runs' }), /Twin activity/);
  assert.doesNotMatch(hub(off, { tab: 'runs' }), /Workflow runs/);
  assert.match(automationResultsCard(on, AI, { nowMs: NOW }), /ws-auto-results/);
  assert.doesNotMatch(automationResultsCard(off, AI, { nowMs: NOW }), /ws-auto-results|ws-auto-pinned/);
  const { settings: { workflows: _, ...older }, ...rest } = on;
  assert.doesNotMatch(page({ ...rest, settings: older }), /data-action="automation-new"/, 'off until it is turned on');
});

test('senders Build could not match leave no stray commas in From', () => {
  const draft = senders => draftFromAutomation({ name: 'Budget', trigger: { kind: 'event', event: 'mail_from', senders }, deliver: {} });
  assert.equal(draft(['', '', '']).senders, '');
  assert.equal(draft(['', 'ann@example.test', '']).senders, 'ann@example.test');
});
