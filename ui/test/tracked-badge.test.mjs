// The tracked row's badge words, and the "Sent automatically" mark native sets on a row whose
// latest run sent an outcome's reply by itself (`trackedAutoSent`).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { trackedBadgeText, visibleMessages } from '../workspace/selectors.js';
import { inboxSections, trackedFlagClear, keepSelection, openMessageState } from '../workspace/view-inbox.js';
import { today } from '../workspace/view-today.js';
import { REBASE_SAFE } from '../workspace/store.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';

const flow = { id: 'flow-1', kind: 'automation', data: { name: 'Budget', track: { stages: [{ id: 'wait', label: 'Waiting', kind: 'waiting' }] } } };
const state = { records: [flow] };

test('badge shows Sent automatically', () => {
  assert.equal(trackedBadgeText(state, { trackedFlow: 'flow-1', trackedStage: 'wait' }), 'Budget · Waiting');
  assert.equal(
    trackedBadgeText(state, { trackedFlow: 'flow-1', trackedStage: 'wait', trackedAutoSent: true }),
    'Budget · Waiting · Sent automatically',
  );
});

// "Set without your approval": native derives `trackedFlag: "unapproved"` on a tracked row whose
// item reached a done stage with no approved and sent "approves a request" reply before it.
const contract = JSON.parse(readFileSync(new URL('./fixtures/contract/changes-tracked-flag.json', import.meta.url)));

function flagSnapshot(extra = {}) {
  const s = buildSnapshot(Date.parse('2026-11-16T12:00:00Z'), { photo: false });
  const stages = [{ id: 'needs', label: 'Needs you', kind: 'needs_us' }, { id: 'set', label: 'Set', kind: 'done' }];
  s.records = s.records.filter(r => r.kind !== 'message').concat([
    { id: 'flow-1', kind: 'automation', source: 'local', connectionId: null, workspaceId: null, revision: 'f', data: { name: 'Budget', enabled: true, track: { stages } } },
    { id: 'm1', kind: 'message', source: 'mail:inbox', connectionId: 'x', workspaceId: null, revision: 'm1',
      data: { channel: 'mail', conversationId: 'conv-1', title: 'Q3 budget', text: 'Budget set.', from: 'Olga', lifecycle: 'open', isMine: false, threadAnswered: false, lane: 'fyi', at: 100,
        trackedItemId: 'mail:conv-1', trackedFlow: 'flow-1', trackedStage: 'set', trackedKind: 'done', ...extra } },
  ]);
  return s;
}
const ctx = (state = {}) => ({
  state: { calendarMode: 'week', calendarDate: new Date(), lane: 'fyi', channel: 'all', search: '', showArchived: false, showSnoozed: false, inboxLimit: 200, selectedMessage: null, settingsTab: 'microsoft', ...state },
  auth: {}, hidden: new Set(), banners: '',
});
const CHIP = /class="ws-badge ws-badge-error ws-tracked-flag"[^>]*>[^]*?Set without your approval/;

test('the contract row carries trackedFlag, and the clear drops it', () => {
  const row = answer => answer.snapshot.records.find(r => r.kind === 'message' && r.id === 'm3');
  assert.equal(row(contract.before).data.trackedFlag, 'unapproved');
  assert.equal(row(contract.after).data.trackedFlag, undefined);
});

test('flag chip shows Set without your approval, red, in the Tracked filter and in Today', () => {
  const s = flagSnapshot({ trackedFlag: 'unapproved' });
  const list = inboxSections(s, ctx({ tracked: true }))['inbox-list'];
  assert.match(list, CHIP);
  const reader = inboxSections(s, ctx({ tracked: true, selectedMessage: 'm1' }))['inbox-reader'];
  assert.match(reader, CHIP);
  assert.match(reader, /data-action="tracked-flag-clear"[^>]*data-item="mail:conv-1"/);
  const home = today(s, ctx());
  assert.match(home, /ws-today-tracked/);
  assert.match(home, CHIP);
  assert.match(home, /data-action="open-message" data-id="m1"/);
  // No flag, no chip, and a done item is not on Today.
  const plain = flagSnapshot();
  assert.doesNotMatch(inboxSections(plain, ctx({ tracked: true }))['inbox-list'], /Set without your approval/);
  assert.doesNotMatch(today(plain, ctx()), /Set without your approval/);
});

test('flag clear goes through mutate as tracked_flag_clear', async () => {
  const calls = [];
  await trackedFlagClear((op, data) => calls.push([op, data]), { item: 'mail:conv-1' });
  assert.deepEqual(calls, [['tracked_flag_clear', { itemId: 'mail:conv-1' }]]);
  assert.ok(REBASE_SAFE.has('tracked_flag_clear'));
});

// A flagged done item stays listed until the clear: its row is in its lane and selectable, so
// its reader (with Clear) opens. A done item without the flag still leaves the lanes.
test('a flagged done item stays visible and selectable; an unflagged one leaves the lanes', () => {
  const s = flagSnapshot({ trackedFlag: 'unapproved' });
  assert.deepEqual(visibleMessages(s).map(m => m.id), ['m1']);
  assert.deepEqual(visibleMessages(flagSnapshot()).map(m => m.id), []);
  // The Tracked filter keeps the clicked row selected, whatever lane was current.
  const st = ctx({ tracked: true, lane: 'reply', selectedMessage: 'm1' }).state;
  keepSelection(s, st);
  assert.equal(st.selectedMessage, 'm1');
  assert.match(inboxSections(s, { ...ctx(), state: st })['inbox-reader'], /data-action="tracked-flag-clear"[^>]*data-item="mail:conv-1"/);
});

test('opening a flagged item from Today selects it in the Inbox and its reader shows Clear', async () => {
  const s = flagSnapshot({ trackedFlag: 'unapproved' });
  const home = today(s, ctx());
  assert.match(home, /1 set without your approval/);
  const id = home.match(/data-action="open-message" data-id="([^"]+)"[^]*?ws-tracked-flag/)[1];
  const st = { ...ctx({ lane: 'reply' }).state, ...openMessageState(s.records.find(r => r.id === id)) };
  keepSelection(s, st);
  assert.equal(st.selectedMessage, id);
  const reader = inboxSections(s, { ...ctx(), state: st })['inbox-reader'];
  assert.match(reader, CHIP);
  const item = reader.match(/data-action="tracked-flag-clear"[^>]*data-item="([^"]+)"/)[1];
  const calls = [];
  await trackedFlagClear((op, data) => calls.push([op, data]), { item });
  assert.deepEqual(calls, [['tracked_flag_clear', { itemId: 'mail:conv-1' }]]);
  // Once cleared, the done item leaves the lanes as any done item does.
  const cleared = flagSnapshot();
  const after = { ...st };
  keepSelection(cleared, after);
  assert.equal(after.selectedMessage, null);
});
