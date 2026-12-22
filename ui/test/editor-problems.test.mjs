// The workflow editor's pre-check: `editorProblems` lists every problem of the record
// `toAutomation` makes, never stricter or looser than the core. The cases come from the Rust
// save path (`editor-precheck-cases.json`); the Chats digest rule and the conversion problems
// are outside that parity, by name.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { editorProblems, conversionProblems, draftProblems } from '../workspace/automation-problems.js';
import { WORKFLOW_TEMPLATES, draftFromAutomation, toAutomation } from '../workspace/view-automations.js';

const cases = JSON.parse(readFileSync(new URL('./fixtures/contract/editor-precheck-cases.json', import.meta.url), 'utf8'));
const recordOf = rule => structuredClone(cases.find(c => c.rule === rule).record);
const fields = problems => problems.map(p => p.field);

test('editorProblems agrees with the core on every pre-check case', () => {
  for (const c of cases) {
    const problems = editorProblems(c.record);
    if (c.accepted) {
      assert.deepEqual(problems, [], c.rule);
      continue;
    }
    assert.equal(problems.length, 1, `${c.rule}: ${JSON.stringify(problems)}`);
    assert.equal(problems[0].field, c.field, c.rule);
    assert.equal(problems[0].source, 'editor', c.rule);
    assert.ok(problems[0].message && !/automation/i.test(problems[0].message), `${c.rule}: ${problems[0].message}`);
  }
});

test('editorProblems lists every problem, not only the first', () => {
  const r = recordOf('days.edge');
  r.name = ' ';
  r.trigger.days = [];
  r.capUsd = 0;
  assert.deepEqual(fields(editorProblems(r)), ['name', 'days', 'capUsd']);
});

test('a stage or outcome problem targets its own editor field', () => {
  const stage = recordOf('track.labelBlank');
  const at = stage.track.stages.findIndex(s => !s.label.trim());
  assert.deepEqual(editorProblems(stage), [{ field: 'track.stages', target: `auto-track-stage-${at}-label`, message: `Give this ${['Needs us', 'Waiting', 'Done'][['needs_us', 'waiting', 'done'].indexOf(stage.track.stages[at].kind)]} stage a name.`, rail: `Name stage ${at + 1} (${['Needs us', 'Waiting', 'Done'][['needs_us', 'waiting', 'done'].indexOf(stage.track.stages[at].kind)]})`, source: 'editor' }]);
  const [task] = editorProblems(recordOf('outcomes.addTaskWithoutTrack'));
  assert.equal(task.target, 'auto-outcome-0-task');
});

test('the Chats digest needs a chat: the one editor-only rule', () => {
  const draft = draftFromAutomation(WORKFLOW_TEMPLATES.find(t => t.id === 'chats-digest').automation);
  const record = toAutomation(draft);
  assert.deepEqual(editorProblems(record), [], 'the core accepts it');
  assert.deepEqual(editorProblems(record, { templateId: 'chats-digest' }), [{ field: 'read', message: 'Choose at least one Teams chat to summarize.', source: 'editor' }]);
  assert.deepEqual(fields(draftProblems(draft)), ['read']);
  assert.deepEqual(draftProblems({ ...draft, chats: ['19:llm@thread.v2'] }), []);
});

test('conversionProblems collects what toAutomation cannot convert, without throwing', () => {
  const mail = draftFromAutomation(recordOf('senders.mail.address'));
  const one = draft => {
    const problems = conversionProblems(draft);
    assert.equal(problems.length, 1, JSON.stringify(problems));
    assert.equal(problems[0].source, 'editor');
    return problems[0];
  };
  assert.deepEqual(conversionProblems(mail), []);
  assert.equal(one({ ...mail, cap: 'a lot' }).field, 'capUsd');
  assert.equal(one({ ...draftFromAutomation(recordOf('everyMins.min')), everyMins: 'soon' }).field, 'everyMins');
  assert.equal(one({ ...draftFromAutomation(recordOf('senders.chat.nameMax')), unanswered: true, unansweredMins: '' }).field, 'unansweredMins');
  assert.equal(one({ ...draftFromAutomation(recordOf('beforeMins.min')), beforeMins: '1.5' }).field, 'beforeMins');
  assert.deepEqual(one({ ...mail, reply: 'reply', postTarget: 'chat:19:a@thread.v2' }), { field: 'postTarget', message: 'Reply in the thread or post to a chat or channel, not both.', source: 'editor' });
  assert.equal(one({ ...mail, reply: 'post', postTarget: '' }).field, 'postTarget');
  assert.equal(one({ ...mail, readChannels: Array.from({ length: 21 }, (_, i) => `team:19:c${i}`) }).field, 'read');
  // Several at once, each at its field.
  assert.deepEqual(fields(conversionProblems({ ...mail, cap: 'a lot', reply: 'reply', postTarget: 'chat:19:a@thread.v2' })), ['postTarget', 'capUsd']);
});

test('draftProblems: only the conversion problems while there is no record, else the record’s', () => {
  const mail = draftFromAutomation(recordOf('senders.mail.address'));
  assert.deepEqual(draftProblems(mail), []);
  assert.deepEqual(fields(draftProblems({ ...mail, name: '', cap: 'a lot' })), ['capUsd']);
  assert.deepEqual(fields(draftProblems({ ...mail, name: '' })), ['name']);
});
