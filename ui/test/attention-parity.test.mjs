// The Inbox "needs you" count: attentionMessages and attentionSplit here and inbox::attention_count
// in native read the same fixture, so the menu bar count and the Inbox list cannot drift apart.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { attentionMessages, attentionSplit } from '../workspace/selectors.js';

const fixture = JSON.parse(readFileSync(new URL('./fixtures/attention-parity.json', import.meta.url)));

test('attentionMessages counts the shared parity fixture', () => {
  assert.equal(attentionMessages({ records: fixture.records }).length, fixture.expected);
});

test('attentionSplit splits the shared parity fixture into critical and needs reply', () => {
  const { critical, reply } = fixture.split;
  assert.deepEqual(attentionSplit({ records: fixture.records }), { critical, reply, total: critical + reply });
  assert.equal(critical + reply, fixture.expected);
});

for (const c of fixture.cases) {
  test(`attentionSplit: ${c.name}`, () => {
    const { critical, reply } = c.split;
    assert.deepEqual(attentionSplit({ records: c.records }), { critical, reply, total: critical + reply });
  });
}
