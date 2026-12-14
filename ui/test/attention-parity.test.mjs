// The Inbox "needs you" count: attentionMessages here and inbox::attention_count in native read
// the same fixture, so the menu bar count and the Inbox list cannot drift apart.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { attentionMessages } from '../workspace/selectors.js';

const fixture = JSON.parse(readFileSync(new URL('./fixtures/attention-parity.json', import.meta.url)));

test('attentionMessages counts the shared parity fixture', () => {
  assert.equal(attentionMessages({ records: fixture.records }).length, fixture.expected);
});
