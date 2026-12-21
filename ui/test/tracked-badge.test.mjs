// The tracked row's badge words, and the "Sent automatically" mark native sets on a row whose
// latest run sent an outcome's reply by itself (`trackedAutoSent`).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { trackedBadgeText } from '../workspace/selectors.js';

const flow = { id: 'flow-1', kind: 'automation', data: { name: 'Budget', track: { stages: [{ id: 'wait', label: 'Waiting', kind: 'waiting' }] } } };
const state = { records: [flow] };

test('badge shows Sent automatically', () => {
  assert.equal(trackedBadgeText(state, { trackedFlow: 'flow-1', trackedStage: 'wait' }), 'Budget · Waiting');
  assert.equal(
    trackedBadgeText(state, { trackedFlow: 'flow-1', trackedStage: 'wait', trackedAutoSent: true }),
    'Budget · Waiting · Sent automatically',
  );
});
