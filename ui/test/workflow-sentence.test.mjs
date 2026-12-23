// The setup screen of a channel-tracking workflow (story 2026-12-23-workflow-clarity): the plain
// sentence, the settings sections, the team's cards, the preview and why Turn on is blocked.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as S from '../workspace/workflow-sentence.js';
import { newTestState, testView } from '../workspace/workflow-test.js';
import { WORKFLOW_TEMPLATES, automationEditor, draftFromAutomation, draftPieces, draftSay, editorDraft, newEditorState, templateDraft, toAutomation } from '../workspace/view-automations.js';

const HOURS = { days: [1, 2, 3, 4, 5], start: '09:00', end: '18:00' };
const channel = (i, name, team = 'T') => ({ id: `${team}:c${i}`, teamId: team, channelId: `c${i}`, teamName: 'Client Delivery', name, label: `Client Delivery · #${name}` });
const catalog = [channel(1, 'Acme support'), channel(2, 'Birch support'), channel(3, 'Release notes')];
const ctx = (over = {}) => ({ catalog, automations: [], pinned: [], hours: HOURS, ...over });
const clientSupport = (over = {}) => {
  const a = structuredClone(WORKFLOW_TEMPLATES.find(t => t.id === 'client-support').automation);
  a.trigger.channelPatterns[0].teams = ['T'];
  a.track.ourSide = [{ name: 'Tom Team', userId: 'u-tom' }, { name: 'Mira Kovac', userId: 'u-mira' }];
  return { id: 'auto-1', enabled: false, ...a, ...over };
};
const tracked = change => { const a = clientSupport(); return { ...a, track: { ...a.track, ...change } }; };
const triggered = change => { const a = clientSupport(); return { ...a, trigger: { ...a.trigger, ...change } }; };
const say = (record, over) => S.sentenceParts(record, ctx(over)).map(p => p.text).join(' ');

/** `html`'s fields as the browser would send them. */
function formOf(html) {
  const fd = new FormData();
  const un = s => s.replaceAll('&quot;', '"').replaceAll('&#39;', "'").replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&amp;', '&');
  const attr = (tag, name) => { const m = tag.match(new RegExp(`\\s${name}="([^"]*)"`)); return m ? un(m[1]) : null; };
  for (const [all, tag, inner] of html.matchAll(/(<input\b[^>]*>)|<(?:select|textarea)\b[^>]*>([^]*?)<\/(?:select|textarea)>/g)) {
    const open = tag || all.slice(0, all.indexOf('>') + 1);
    const name = attr(open, 'name');
    if (!name || /\sdisabled(\s|>)/.test(open)) continue;
    if (tag) {
      const type = attr(open, 'type');
      if ((type === 'checkbox' || type === 'radio') && !/\schecked(\s|>)/.test(open)) continue;
      fd.append(name, attr(open, 'value') ?? (type === 'checkbox' ? 'on' : ''));
    } else if (all.startsWith('<select')) {
      const options = [...inner.matchAll(/<option\b[^>]*>/g)].map(m => m[0]);
      const chosen = options.find(o => /\sselected/.test(o)) || options[0];
      fd.append(name, attr(chosen, 'value'));
    } else fd.append(name, un(inner));
  }
  return fd;
}
const setupHtml = (draft, over = {}, channels = {}) => automationEditor(draft, { editor: { ...newEditorState(), view: 'sentence', ...over }, channels: ctx(channels) });

const contract = JSON.parse((await import('node:fs')).readFileSync(new URL('./fixtures/contract/automation-preview.json', import.meta.url), 'utf8'));
const view = (preview, over = {}) => S.previewView({ loading: false, error: null, ...preview }, { track: tracked({}).track, zone: 'UTC', named: true, ...over });
const row = (key, change = {}) => ({ key, channel: 'Client Delivery · #Acme support', by: 'Ana Client', text: 'Is it down?', at: 10, url: '', state: 'waiting', late: false, waitedMins: 30, ...change });
const ok = [{ id: 'T:c1', label: 'Client Delivery · #Acme support', state: 'ok' }];
const answerOf = change => ({ days: 14, retryAt: null, notChecked: [], channels: ok, conversations: [], people: [], ...change });

test('only a workflow that tracks Teams channels uses the setup screen', () => {
  const uses = WORKFLOW_TEMPLATES.filter(t => S.isChannelTracking(t.automation)).map(t => t.id);
  assert.deepEqual(uses, ['client-support']);
  assert.equal(S.isChannelTracking(clientSupport({ track: undefined })), false, 'a channel trigger that tracks nothing');
  assert.equal(S.isChannelTracking({ trigger: { kind: 'event', event: 'mail_from' }, track: {} }), false);
});

test('the sentence names the channels, the team, the limit, the alerts and what goes to clients', () => {
  assert.equal(say(clientSupport()), 'Watches 2 channels ending with “support” and shows you conversations that neither you nor your team of 2 has answered. '
    + 'One is late after 4 working hours. You get “30 min left” and “Overdue” notifications. Nothing is sent to clients.');
  assert.match(say(tracked({ limitMins: undefined })), /Nothing counts as late\./);
  assert.doesNotMatch(say(tracked({ limitMins: undefined })), /notification/);
  assert.match(say(tracked({ limitMins: 30 })), /late after 30 working minutes\. You get an “Overdue” notification\./);
  assert.match(say(tracked({ limitMins: 60 })), /late after 1 working hour\./);
  assert.match(say(tracked({ alertsOff: true })), /You get no notifications\./);
  assert.match(say(tracked({ ourSide: [] })), /that you haven’t answered/);
  const none = S.sentenceParts(triggered({ channelPatterns: [] }), ctx());
  assert.equal(none[0].bad, true);
  assert.match(none[0].text, /Watches no channel yet/);
});

test('everything it would do beside tracking is named', () => {
  const d = clientSupport().deliver;
  assert.match(say(clientSupport({ prompt: 'Summarize it.', deliver: { ...d, today: true } })), /Claude also runs for each new question and puts a card on Today\./);
  for (const [deliver, words] of [
    [{ report: true }, /publishes a report/], [{ report: true, createTasks: true }, /adds tasks/], [{ notify: true }, /sends you a notification/],
    [{ stageVaultNote: true }, /puts a note in the Knowledge vault/], [{ draftReply: true }, /drafts a reply for you/],
  ]) assert.match(say(clientSupport({ prompt: 'x', deliver })), words);
  const quiet = /Nothing is sent to clients/;
  assert.match(say(clientSupport({ prompt: 'x', deliver: { draftReply: true } })), quiet);
  const asks = say(clientSupport({ prompt: 'x', deliver: { writeReplyMode: 'ask_approval' } }));
  assert.match(asks, /prepares a reply that is sent once you approve it/);
  assert.doesNotMatch(asks, quiet);
  assert.match(say(clientSupport({ prompt: 'x', deliver: { writeReplyMode: 'auto_confident' } })), /sends a reply on its own/);
  assert.match(say(clientSupport({ prompt: 'x', deliver: { writeReplyMode: 'ask_approval', postTarget: 'chat:1' } })), /prepares a post/);
  assert.match(say(clientSupport({ outcomes: [{ id: 'o', name: 'A' }] })), /picks one of 1 outcome/);
  assert.match(say(tracked({ critical: true })), /marked critical/);
});

test('every filter is named', () => {
  for (const [change, words] of [
    [{ senders: ['Ann Lee'] }, /only from Ann Lee/], [{ keywords: ['budget', 'Q3'] }, /only when it mentions budget or Q3/],
    [{ patterns: [{ field: 'body', pattern: 'x' }] }, /only when 1 pattern filter passes/], [{ mentionOrName: true }, /only when it mentions you/],
    [{ unansweredMins: 60 }, /only after 60 minutes without your answer/],
  ]) assert.match(say(triggered(change)), words);
  assert.match(say(clientSupport({ meaning: { description: 'asks for a refund' } })), /only when it is about “asks for a refund”/);
});

test('the setup screen shows the description and every setting; an unchanged workflow saves the same record', () => {
  const draft = draftFromAutomation(clientSupport({ description: 'Show me clients nobody answered.' }));
  for (const open of ['', 'channels', 'team']) {
    const html = setupHtml(draft, { open });
    assert.match(html, /What should it do\?[^]*<textarea[^>]*id="auto-describe"[^>]*>Show me clients nobody answered\.<\/textarea>/);
    for (const id of ['channels', 'team', 'time', 'alerts']) assert.match(html, new RegExp(`id="auto-setup-${id}"`));
    assert.equal(html.match(/id="auto-channels-box"/g).length, 1, 'the channel picker is drawn once');
    assert.equal(html.match(/id="auto-describe"/g).length, 1);
    assert.deepEqual(toAutomation(editorDraft(formOf(html))), toAutomation(draft), open);
    assert.deepEqual(editorDraft(formOf(html)), editorDraft(formOf(setupHtml(draft))), open);
  }
  assert.equal(toAutomation(draft).description, 'Show me clients nobody answered.');
  assert.ok(!('description' in toAutomation(draftFromAutomation(clientSupport()))));
  // Advanced shows today's steps over the same draft.
  const steps = setupHtml(draft, { view: 'steps' });
  assert.doesNotMatch(steps, /ws-auto-setup-side/);
  assert.match(steps, /data-action="automation-view" [^>]*data-view="sentence"/);
  assert.deepEqual(toAutomation(editorDraft(formOf(steps))), toAutomation(draft));
});

test('alerts off and conversations set aside survive the form, in the steps too', () => {
  const change = { alertsOff: true, setAside: [{ conversation: 'chat:channel:T:c1:"a"', at: 5 }] };
  const draft = draftFromAutomation(tracked(change));
  for (const view of ['sentence', 'steps']) {
    const back = toAutomation(editorDraft(formOf(setupHtml(draft, { view })))).track;
    assert.deepEqual([back.alertsOff, back.setAside], [true, change.setAside], view);
  }
  const plain = toAutomation(draftFromAutomation(clientSupport())).track;
  assert.ok(!('alertsOff' in plain) && !('setAside' in plain), 'left out when unset');
});

test('the settings say what is wrong, and the time offers what fits', () => {
  const html = setupHtml(templateDraft(WORKFLOW_TEMPLATES.find(t => t.id === 'client-support')));
  assert.match(html, /No channel matches/);
  assert.match(html, /data-mins="240"[^>]*aria-pressed="true"/);
  assert.match(html, /Mon to Fri, 09:00 to 19:00/);
  const odd = setupHtml(draftFromAutomation(tracked({ limitMins: 210 })));
  assert.doesNotMatch(odd, /aria-pressed="true"[^>]*data-action="automation-setup-limit"|data-action="automation-setup-limit"[^>]*aria-pressed="true"/);
  assert.match(odd, /3 h 30 min, set in Advanced/);
  const never = setupHtml(draftFromAutomation(tracked({ limitMins: undefined })));
  assert.match(never, /data-mins=""[^>]*aria-pressed="true"/);
  assert.doesNotMatch(never, /id="auto-setup-alerts"/, 'no limit, no alert to switch');
});

test('what Fill in the settings could not work out is said on the setup screen', () => {
  const html = setupHtml(draftFromAutomation(clientSupport()), { unresolved: [{ field: 'senders', hint: 'Which people did you mean?' }, { field: 'channels', hint: 'No team called Delivery.' }] });
  const side = html.slice(html.indexOf('ws-auto-setup-grid'), html.indexOf('id="auto-pipeline"'));
  assert.match(side, /Which people did you mean\?/);
  assert.match(side, /No team called Delivery\./);
});

// ---------------------------------------------------------------- the team

const people = [
  { userId: 'u-tom', name: 'Tom Team', address: '', channels: 5 },
  { userId: 'u-ann2', name: 'Ann Lee', address: 'ann@example.test', channels: 2 },
  { userId: 'u-ann1', name: 'Ann Lee', address: '', channels: 2 },
  { userId: 'u-lena', name: 'Lena Other', address: '', channels: 0 },
];

test('one card a person, those who reply here first; two of one name stay apart', () => {
  const cards = S.teamCards(people, [{ name: 'Tom Team', userId: 'u-tom' }], '');
  assert.deepEqual(cards.replying.map(p => [p.userId, p.on]), [['u-tom', true], ['u-ann2', false], ['u-ann1', false]]);
  assert.deepEqual(cards.others.map(p => p.userId), ['u-lena']);
  const [, one, two] = cards.replying;
  assert.notEqual(one.note, two.note, 'told apart');
  assert.match(one.note, /ann@example\.test/);
  assert.equal(cards.replying[0].note, 'Replies in 5 channels');
  const twins = S.teamCards([{ userId: 'id-1111', name: 'Kim', address: '', channels: 1 }, { userId: 'id-2222', name: 'Kim', address: '', channels: 1 }], [], '').replying;
  assert.notEqual(twins[0].note, twins[1].note);
});

test('a person is found by name or address, and a saved one always shows', () => {
  const found = find => { const c = S.teamCards(people, [], find); return [...c.replying, ...c.others].map(p => p.userId); };
  assert.deepEqual(found('ANN@ex'), ['u-ann2']);
  assert.deepEqual(found('lena'), ['u-lena']);
  assert.deepEqual(found('nobody'), []);
  const gone = S.teamCards(people, [{ name: 'Max Former', userId: 'u-max' }, { name: 'Olga', address: 'olga@example.test' }], '');
  assert.deepEqual(gone.others.map(p => [p.userId, p.on]), [['u-lena', false], ['u-max', true]]);
  assert.deepEqual(gone.byMail.map(p => p.address), ['olga@example.test'], 'an address alone cannot match a Teams post');
  const many = S.teamCards(Array.from({ length: 300 }, (_, i) => ({ userId: `u${i}`, name: `Person ${i}`, address: '', channels: 0 })), [], '');
  assert.equal(many.others.length + many.more, 300);
  assert.ok(many.more > 200, 'the rest are found by name');
});

test('a click adds or removes a person; a 21st is refused and changes nothing', () => {
  const track = { stages: [], ourSide: [{ name: 'Tom Team', userId: 'u-tom' }] };
  const added = S.withTeamToggled(track, { userId: 'u-ann', name: 'Ann Lee' });
  assert.deepEqual(added.track.ourSide, [{ name: 'Tom Team', userId: 'u-tom' }, { name: 'Ann Lee', userId: 'u-ann' }]);
  assert.deepEqual(S.withTeamToggled(added.track, { userId: 'u-tom' }).track.ourSide, [{ name: 'Ann Lee', userId: 'u-ann' }]);
  const full = { ourSide: Array.from({ length: 20 }, (_, i) => ({ name: `P${i}`, userId: `u${i}` })) };
  assert.deepEqual(S.withTeamToggled(full, { userId: 'u-x', name: 'X' }), { refused: 'Use up to 20 people for our side.' });
  assert.equal(S.withTeamToggled(full, { userId: 'u3' }).track.ourSide.length, 19, 'removing still works');
  const mail = { ourSide: [{ name: 'Olga', address: 'olga@example.test' }] };
  assert.deepEqual(S.withTeamToggled(mail, { address: 'olga@example.test' }).track.ourSide, []);
});

test('the team setting shows who is on it, says whose list it is, and opens the cards', () => {
  const draft = draftFromAutomation(tracked({ ourSide: [{ name: 'Tom Team', userId: 'u-tom' }, { name: 'Olga', address: 'olga@example.test' }] }));
  const closed = setupHtml(draft);
  assert.match(closed, /data-action="automation-setup-person"[^>]*aria-label="Remove Tom Team"/);
  assert.match(closed, /This list belongs to this workflow only/);
  const html = setupHtml(draft, { open: 'team', preview: { data: { ...answerOf({}), people }, loading: false } });
  assert.match(html, /<button[^>]*data-id="u-tom"[^>]*aria-pressed="true"/);
  assert.match(html, /<button[^>]*data-id="u-lena"[^>]*aria-pressed="false"/);
  assert.match(html, /Replies in these channels[^]*Other people you know/);
  assert.match(html, /Added by email; can’t be matched in Teams channels/);
  assert.match(setupHtml(draftFromAutomation(tracked({ ourSide: [] }))), /Nobody yet/);
  assert.doesNotMatch(setupHtml(draftFromAutomation(tracked({ ourSide: [{ name: '<b>x', userId: 'u"1' }] })), { open: 'team' }), /<b>x/);
});

// ---------------------------------------------------------------- the preview

test('the preview lists who waits as native answered, the late ones marked, the answered folded with their count', () => {
  const html = view({ data: contract });
  assert.match(html, /You would see 2 conversations waiting/);
  assert.match(html, /2 late/);
  assert.match(html, /Late, waiting 4 h/);
  assert.match(html, /The export page is empty, can you check\?/);
  assert.match(html, /<details[^>]*data-more="preview-answered"[^]*2 answered/);
  assert.match(html, /answered by Tom Team/);
  assert.ok(html.indexOf('waiting 4 h') < html.indexOf('data-more="preview-answered"'));
  assert.match(html, /last 14 days/);
  assert.equal(html.match(/<details/g).length, 1, 'nothing is folded that is not there');
});

test('channels that were not read are named, and never shown as nobody waiting', () => {
  const missing = { id: 'T:c2', label: 'Client Delivery · #Birch support', state: 'missing', reason: 'throttled' };
  const some = view({ data: answerOf({ channels: [...ok, missing], retryAt: 1_796_000_000 }) });
  assert.match(some, /Client Delivery · #Birch support/);
  assert.doesNotMatch(some, /Every client has an answer/);
  assert.match(some, /Nobody is waiting in the 1 channel that could be read/);
  assert.match(some, /asked Connect to slow down[^]*Read again after \d\d:\d\d/);
  assert.match(some, /data-action="automation-preview-refresh"/);
  const none = view({ data: answerOf({ channels: [missing] }) });
  assert.doesNotMatch(none, /Nobody is waiting|Every client/);
  assert.match(none, /None of the channels could be read/);
  for (const html of [some, none]) assert.doesNotMatch(html, /see 0 conversations/);
  for (const [reason, words] of [['permission_required', /no access/], ['over_cap', /over the 50-channel limit/], ['not_selected', /not among the sources/], ['offline', /offline/], ['provider', /could not be read/]]) {
    assert.match(view({ data: answerOf({ channels: [{ ...missing, reason }] }) }), words, reason);
  }
  assert.match(view({ data: answerOf({}) }), /Every client has an answer/);
  assert.match(view({ data: answerOf({ channels: [] }) }), /Nothing yet, because no channel matches/);
  assert.match(view({ data: null, loading: true }), /Reading the channels/);
  assert.doesNotMatch(view({ data: null, loading: true }), /Every client/);
  const failed = view({ data: null, error: { message: 'Sign in again.' } });
  assert.match(failed, /Sign in again\./);
  assert.doesNotMatch(failed, /Every client|Nobody is waiting/);
});

test('an answer from someone not on the team asks; other states fold with who has them', () => {
  const html = view({ data: answerOf({ notChecked: ['meaning'], conversations: [
    row('a', { ask: { userId: 'u-lena', name: 'Lena Other' } }), row('b', { state: 'elsewhere', trackedBy: 'Escalations' }),
  ] }) });
  assert.match(html, /Lena Other replied\. On your team\?/);
  assert.match(html, /data-action="automation-setup-person"[^>]*data-id="u-lena"/);
  assert.match(html, /data-more="preview-elsewhere"[^]*1 followed by another workflow[^]*Escalations/);
  assert.match(html, /Matching by meaning is not checked here/);
  const asked = view({ data: answerOf({ conversations: [row('a', { ask: { userId: 'u-tom', name: 'Tom Team' } })] }) });
  assert.doesNotMatch(asked, /On your team\?/, 'already added, the answer is on its way');
  const updating = view({ data: answerOf({ conversations: [row('a')] }), loading: true });
  assert.match(updating, /Is it down\?/);
  assert.match(updating, /Updating/);
  assert.doesNotMatch(view({ data: answerOf({ conversations: [row('x', { text: '<img src=x>', by: '<b>' })] }) }), /<img src=x>|<b>[^<]*<\/b><\/small>/);
});

test('an opened fold stays open when the preview is drawn again', () => {
  const html = view({ data: contract }, { openMore: new Set(['preview-answered']) });
  assert.match(html, /<details[^>]*data-more="preview-answered" open/);
});

test('a waiting conversation can be set aside in one click, and taken back', () => {
  const data = answerOf({ conversations: [row('a'), row('b'), row('c', { state: 'answered' })] });
  const { track } = tracked({});
  const html = view({ data });
  assert.equal(html.match(/>Not a client question</g).length, 2, 'on every waiting row');
  const marked = S.withAside(track, { key: 'a', at: '10' });
  assert.deepEqual(marked.setAside, [{ conversation: 'a', at: 10 }]);
  // Shown at once, before native answers; and once it has.
  for (const conversations of [data.conversations, [row('a', { state: 'set_aside' }), row('b')]]) {
    const after = view({ data: { ...data, conversations } }, { track: marked });
    assert.match(after, /see 1 conversation waiting/);
    assert.match(after, /data-more="preview-aside"[^]*1 not a client question[^]*data-undo="1"/);
  }
  const back = S.withAside(marked, { key: 'a', at: 10 }, true);
  assert.deepEqual(back.setAside, []);
  assert.match(view({ data: answerOf({ conversations: [row('a', { state: 'set_aside' })] }) }, { track: back }), /see 1 conversation waiting/);
  // A newer message is a new question.
  assert.match(view({ data: answerOf({ conversations: [row('a', { at: 11 })] }) }, { track: marked }), /see 1 conversation waiting/);
});

// ---------------------------------------------------------------- Turn on

test('Turn on is blocked with one reason, and only for a workflow that would show nothing', () => {
  const why = (record, over) => S.turnOnBlock(record, ctx(over));
  assert.equal(why(clientSupport()), '');
  assert.match(why(clientSupport(), { refused: true }), /Microsoft refused access/);
  assert.match(why(clientSupport(), { off: true }), /aren’t turned on/);
  assert.match(why(triggered({ channelPatterns: [] })), /Choose the channels/);
  assert.match(why(triggered({ channelPatterns: [{ teams: ['T'], match: 'is', text: 'gone' }] })), /No channel matches/);
  assert.match(why(clientSupport(), { catalog: [] }), /not listed yet/);
  assert.equal(why(triggered({ channelPatterns: [], channels: ['T:c1'] }), { catalog: [] }), '', 'a picked channel needs no list');
  assert.match(why(tracked({ ourSide: [] })), /team/);
  assert.match(why(tracked({ ourSide: [{ name: 'Olga', address: 'olga@example.test' }] })), /team/, 'an address matches no Teams post');
  // Fifty channels of another workflow take the whole limit.
  const wide = Array.from({ length: 60 }, (_, i) => channel(100 + i, `Wide ${i}`, 'W'));
  const mine = [channel(1, 'Acme support')];
  const over = ctx({ catalog: [...wide, ...mine], pinned: [] });
  assert.equal(S.turnOnBlock(clientSupport(), over), '', 'saved last, its channels are added first, as native adds them');
  const both = clientSupport();
  both.trigger = { ...both.trigger, channelPatterns: [{ teams: ['W'], match: 'contains', text: 'wide' }] };
  assert.equal(S.turnOnBlock(both, over), '', 'some of them fit');
  for (const a of WORKFLOW_TEMPLATES.filter(t => t.id !== 'client-support')) assert.equal(why(a.automation), '', `${a.id} is no channel workflow`);
});

// ---------------------------------------------------------------- the draft of any workflow (AC23)

const mailFlow = (over = {}) => draftFromAutomation({ name: 'Budget mail', enabled: false, trigger: { kind: 'event', event: 'mail_from', senders: ['@corp.test'], keywords: ['budget'] }, read: { triggerConversation: true }, prompt: 'Compare the project code with the finance code.', deliver: { today: true, draftReply: true }, ...over });
const words = draft => draftPieces(draft, { editor: newEditorState() }).map(p => p.text).join('');

test('AC23: a mail workflow reads as a draft whose parts open their steps', () => {
  const draft = mailFlow();
  assert.equal(words(draft), 'When an Outlook mail arrives from @corp.test, mentions “budget”, Claude reads the message that started it. Claude follows your instructions. It puts a card on Today and drafts a reply for you. Nothing is sent to anyone else.');
  const html = draftSay(draft, { editor: { ...newEditorState(), selected: 'match' }, channels: ctx(), hours: HOURS });
  assert.match(html, /id="auto-say-match" data-action="automation-select-step" data-step="match" aria-expanded="true"/);
  assert.match(html, /id="auto-say-do"[^>]*data-step="do" data-only="result" aria-expanded="false"/);
  const told = draftSay(draft, { editor: { ...newEditorState(), selected: 'do', only: 'prompt' }, channels: ctx(), hours: HOURS });
  assert.match(told, /id="auto-say-prompt"[^>]*aria-expanded="true"[^]*id="auto-say-do"[^>]*aria-expanded="false"/, 'one part is open at a time');
});

test('AC23: a reply reads the message it answers even when its box was left out', () => {
  const pieces = draftPieces(mailFlow({ read: {} }), { editor: newEditorState() });
  assert.deepEqual(pieces.filter(p => p.step === 'read').map(p => [p.text, p.bad]), [['the message that started it', false]]);
});

test('AC23: what is missing is marked, and what may leave Connect is said', () => {
  const bad = draftPieces(mailFlow({ prompt: '', trigger: { kind: 'event', event: 'mail_from', senders: [] } }), { editor: newEditorState() }).filter(p => p.bad);
  assert.deepEqual(bad.map(p => p.step), ['match', 'do']);
  assert.match(words(mailFlow({ deliver: { writeReplyMode: 'ask_approval' } })), /Nothing goes out without your approval\.$/);
  const alone = words(mailFlow({ deliver: { writeReplyMode: 'auto_confident' } }));
  assert.match(alone, /sends a reply on its own when it is sure/);
  assert.doesNotMatch(alone, /without your approval|Nothing is sent/);
});

test('AC23: every template reads as a draft, and a channel workflow highlights its settings', () => {
  for (const t of WORKFLOW_TEMPLATES) {
    const html = draftSay(templateDraft(t), { editor: newEditorState(), channels: ctx(), hours: HOURS });
    assert.match(html, /ws-auto-say-part/, t.id);
    assert.doesNotMatch(html, /undefined|null|\[object/, t.id);
  }
  const html = draftSay(draftFromAutomation(clientSupport()), { editor: { ...newEditorState(), open: 'team' }, channels: ctx(), hours: HOURS });
  for (const part of ['channels', 'team', 'time', 'alerts']) assert.match(html, new RegExp(`id="auto-say-${part}" data-action="automation-setup-open" data-part="${part}"`));
  assert.match(html, /data-part="team" aria-expanded="true">your team of 2</);
});

test('AC25: the test pane says when nothing would have started it, and when a result is old', () => {
  const record = toAutomation(mailFlow());
  const none = testView({ ...newTestState(), data: { items: [], total: 0, days: 30, notChecked: [] } }, { record, summaryHtml: () => '' });
  assert.match(none, /No message from the last 30 days would have started it/);
  const result = { output: { title: '<b>' }, reply: 'Hi <i>', sends: 'ask', durationMs: 900 };
  const old = testView({ ...newTestState(), result }, { record: { ...record, deliver: { writeReplyMode: 'ask_approval' } }, summaryHtml: () => '', stale: true });
  assert.match(old, /You changed the workflow since this test/);
  assert.match(old, /ask you to approve the reply/);
  assert.match(old, /&lt;b&gt;[^]*Hi &lt;i&gt;/);
  const daily = testView(newTestState(), { record: { trigger: { kind: 'schedule' }, deliver: { today: true } }, summaryHtml: () => '' });
  assert.match(daily, /Test it now/);
});

test('AC23: pattern filters and meaning are named in the draft', () => {
  const trigger = { kind: 'event', event: 'mail_from', senders: ['@corp.test'], patterns: [{ field: 'subject', pattern: '^\\s*(re|fw|fwd)\\s*:', negate: true }, { field: 'body', pattern: 'invoice \\d+' }] };
  assert.match(words(mailFlow({ trigger })), /from @corp\.test, not a reply, body with the pattern “invoice \\d\+”, Claude reads/);
});
