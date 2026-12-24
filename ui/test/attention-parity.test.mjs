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

// A post relevance flows kept (`keptBy`, native puts it in FYI) is no "needs you" row, and its
// row names the flows; a tracked row shows only its stage badge.
test('a kept FYI row counts nothing and its row names every flow, unless tracked', async () => {
  const { keptByText } = await import('../workspace/selectors.js');
  const { keptBadge } = await import('../workspace/view-inbox.js');
  const keptBy = [{ flowId: 'f1', name: 'LLM digest' }, { flowId: 'f2', name: 'Releases' }];
  const row = { id: 'k1', kind: 'message', data: { channel: 'chat', lane: 'fyi', lifecycle: 'open', at: 10, conversationId: 'c-k', keptBy } };
  assert.equal(attentionMessages({ records: [...fixture.records, row] }).length, fixture.expected);
  assert.equal(keptByText(row.data), 'Kept by LLM digest, Releases');
  assert.equal(keptByText({}), '');
  assert.equal(keptByText({ keptBy: [] }), '');
  assert.match(keptBadge(row.data), /Kept by LLM digest, Releases/);
  assert.equal(keptBadge({ ...row.data, trackedItemId: 'chat:c-k' }), '');
  assert.equal(keptBadge({ lane: 'fyi' }), '');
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
