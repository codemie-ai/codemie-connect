// The reply box's text (docs/superpowers/specs/2026-11-30-default-view-parity-design.md § 7): what
// Default keeps unsaved, what Compact may save by itself, and the queue every save goes through.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createReplyQueue, createReplyText, sameText } from '../workspace/reply-text.js';
import { createStore } from '../workspace/store.js';
import { savedReply } from '../workspace/selectors.js';
import { reconcile, replyBox } from '../workspace/draft-state.js';

const tick = () => new Promise(resolve => setImmediate(resolve));
const deferred = () => {
  const d = {};
  d.promise = new Promise((resolve, reject) => Object.assign(d, { resolve, reject }));
  return d;
};

// ---------------------------------------------------------------- what is kept, and what Compact may save

function keeper() {
  const t = { applies: false, carry: {} };
  t.text = createReplyText({ carry: t.carry, isDefault: () => t.applies });
  return t;
}
const box = (key, text, saved = '', claude = null) => ({ key, text, saved, claude });

test('keep: unsaved text is kept for its own conversation; a box without any drops what was kept', () => {
  const { text, carry } = keeper();
  text.keep(box('a', 'typed in a'), false);
  text.keep(box('b', 'typed in b', 'saved b'), true);
  assert.deepEqual(carry, { a: 'typed in a', b: 'typed in b' });
  text.keep(box('b', 'saved b', 'saved b'), true);
  assert.deepEqual(carry, { a: 'typed in a' }, 'changed back to what is saved');
  text.keep(box('a', '', 'saved a'), true);
  assert.deepEqual(carry, { a: '' }, 'a box emptied without saving stays empty');
});

test('keep: untouched Claude text is left to the record in Default, and kept in Compact as before', () => {
  const { text, carry } = keeper();
  text.keep(box('a', 'Claude’s words', '', 'Claude’s words'), true);
  assert.deepEqual(carry, {});
  text.keep(box('a', 'Claude’s words, edited', '', 'Claude’s words'), true);
  assert.deepEqual(carry, { a: 'Claude’s words, edited' });
  text.keep(box('b', 'Claude’s words', '', 'Claude’s words'), false);
  assert.equal(carry.b, 'Claude’s words');
});

test('autosave: never while Default applies; as before for text typed in Compact', () => {
  const t = keeper();
  t.text.edited('a', 'one');
  assert.equal(t.text.mayAutosave('a', 'one'), true);
  t.applies = true;
  assert.equal(t.text.mayAutosave('a', 'one'), false);
  t.applies = false;
  assert.equal(t.text.mayAutosave('a', 'one'), true, 'typed before the request, which then failed');
});

test('autosave: text typed while Default was requested, or carried from Default, waits for an edit in Compact', () => {
  const t = keeper();
  t.applies = true;
  t.text.edited('requested', 'typed meanwhile');
  t.applies = false;
  assert.equal(t.text.mayAutosave('requested', 'typed meanwhile'), false);
  t.text.keep(box('drawn', 'from Default'), true);
  assert.equal(t.text.mayAutosave('drawn', 'from Default'), false);
  assert.equal(t.text.mayAutosave('other', 'from Default'), true, 'only for its own conversation');
  t.text.edited('drawn', 'from Default!');
  t.text.edited('drawn', 'from Default');
  assert.equal(t.text.mayAutosave('drawn', 'from Default'), true, 'an edit makes it ordinary, also one taken back');
  assert.equal(t.text.mayAutosave('requested', 'Claude’s new draft'), true, 'other text the app put there is as before');
});

test('autosave: text kept from a Compact box is ordinary, also while Default is requested', () => {
  const t = keeper();
  t.text.edited('a', 'typed in Compact');
  t.applies = true;
  t.text.keep(box('a', 'typed in Compact'), false);
  assert.equal(t.carry.a, 'typed in Compact');
  t.applies = false;
  assert.equal(t.text.mayAutosave('a', 'typed in Compact'), true);
});

test('saved: a save that finishes late never drops newer kept text', () => {
  const { text, carry } = keeper();
  text.keep(box('a', 'older and newer'), true);
  text.keep(box('b', 'other'), true);
  text.saved('a', 'older');
  assert.deepEqual(carry, { a: 'older and newer', b: 'other' });
  text.saved('a', 'older and newer');
  assert.deepEqual(carry, { b: 'other' });
});

test('sameText ignores line-break style and edge whitespace only', () => {
  assert.ok(sameText('Hi\r\nthere\r\n', '\nHi\nthere'));
  assert.ok(!sameText('Hi there', 'Hi  there'));
});

// ---------------------------------------------------------------- the queue, over the real store

const T0 = 1_000;
const MESSAGES = [
  { id: 'm1', kind: 'message', revision: 'r', data: { channel: 'chat', conversationId: 'c1', at: 1 } },
  { id: 'm2', kind: 'message', revision: 'r', data: { channel: 'chat', conversationId: 'c2', at: 1 } },
];
const [M1, M2] = MESSAGES;

/** The real store and queue over a fake native that keeps saved replies. `native.hook(request)`
 *  may wait or throw; `log` lists the writes native made, with the text a delete took. */
function rig(drafts = { m1: 'sent' }, options = {}) {
  const native = { revision: 1, at: T0, drafts: {}, log: [], reads: 0, hook: null };
  const put = (id, text) => { native.drafts[id] = { text, at: native.at++ }; };
  Object.entries(drafts).forEach(([id, text]) => put(id, text));
  const snapshot = () => ({
    snapshot: {
      revision: native.revision, settings: { activeWorkspace: 'w' }, jobs: [],
      records: [...MESSAGES, ...Object.entries(native.drafts).map(([id, d]) => ({ id: `manual:${id}`, kind: 'draft', workspaceId: 'w', updatedAt: d.at, data: { text: d.text, sourceId: id } }))],
    },
  });
  const invoke = async (_command, { request: r }) => {
    const before = r.op === 'snapshot' ? ++native.reads : 0;
    // A read is taken when native answers it, not when it is asked.
    if (native.hook) await native.hook(r, before);
    if (r.op === 'snapshot') return structuredClone(snapshot());
    if (r.op === 'revision') return { revision: native.revision };
    if (r.expectedRevision !== native.revision) throw Object.assign(new Error('stale'), { code: 'stale_view' });
    native.revision++;
    if (r.op === 'draft_save') {
      put(r.data.sourceId, r.data.text);
      native.log.push(`save ${r.data.sourceId}: ${r.data.text}`);
    } else if (r.op === 'local_delete') {
      const id = r.data.id.replace('manual:', '');
      native.log.push(`delete ${id}: ${native.drafts[id]?.text}`);
      delete native.drafts[id];
    }
    return {};
  };
  const store = createStore(invoke, options);
  const queue = createReplyQueue({
    saved: m => savedReply(store.get().snapshot, m),
    write: (m, text) => (text ? store.mutate('draft_save', { text, sourceId: m.id }) : store.mutate('local_delete', { kind: 'draft', id: `manual:${m.id}` })),
    refresh: () => store.refresh(),
    remove: id => store.mutate('local_delete', { kind: 'draft', id }),
  });
  return { native, store, queue };
}
const failRead = () => Object.assign(new Error('read failed'), { code: 'offline' });

test('queue: saves run in order, skip text already saved unless asked again, and one failure stops no other', async () => {
  const { native, store, queue } = rig();
  await store.refresh();
  native.hook = r => { if (r.op === 'draft_save' && r.data.text === 'bad') throw new Error('refused'); };
  const bad = queue.save(M1, 'bad');
  const all = [queue.save(M1, 'one'), queue.save(M1, 'one'), queue.save(M1, 'one', { again: true }), queue.save(M2, 'two')];
  await assert.rejects(bad, /refused/);
  await Promise.all(all);
  assert.deepEqual(native.log, ['save m1: one', 'save m1: one', 'save m2: two']);
});

test('clearSent: removes the saved reply that is still the sent text, and only that record', async () => {
  const { native, store, queue } = rig({ m1: 'Sent\r\ntext\n', m2: 'Sent\ntext' });
  await store.refresh();
  await queue.clearSent(M1, 'Sent\ntext');
  assert.deepEqual(native.log, ['delete m1: Sent\r\ntext\n']);
  assert.equal(native.drafts.m2.text, 'Sent\ntext', 'the same words in another conversation stay');
});

test('clearSent: nothing saved, or a reply of another conversation, deletes nothing', async () => {
  for (const drafts of [{}, { m2: 'sent' }]) {
    const { native, store, queue } = rig(drafts);
    await store.refresh();
    await queue.clearSent(M1, 'sent');
    assert.deepEqual(native.log, []);
  }
});

for (const [name, reads] of [['the read works again', true], ['its own read fails too', false]]) {
  test(`clearSent: a newer save reached native but its read failed; ${name}: the newer text stays`, async () => {
    const { native, store, queue } = rig();
    await store.refresh();
    native.hook = r => { if (r.op === 'snapshot') throw failRead(); };
    await assert.rejects(queue.save(M1, 'newer'), /read failed/);
    assert.equal(savedReply(store.get().snapshot, M1).data.text, 'sent', 'the snapshot in hand is the older one');
    if (reads) native.hook = null;
    const cleared = queue.clearSent(M1, 'sent');
    if (reads) await cleared;
    else await assert.rejects(cleared, /read failed/);
    assert.deepEqual(native.log, ['save m1: newer']);
    native.hook = null;
    await queue.save(M2, 'later');
    assert.equal(native.drafts.m2.text, 'later', 'later saves still run');
  });
}

test('clearSent: a newer save queued before it is kept, and one queued after it is saved', async () => {
  const before = rig();
  await before.store.refresh();
  await Promise.all([before.queue.save(M1, 'newer'), before.queue.clearSent(M1, 'sent')]);
  assert.deepEqual(before.native.log, ['save m1: newer']);

  const after = rig();
  await after.store.refresh();
  await Promise.all([after.queue.clearSent(M1, 'sent'), after.queue.save(M1, 'newer')]);
  assert.deepEqual(after.native.log, ['delete m1: sent', 'save m1: newer']);
  assert.equal(after.native.drafts.m1.text, 'newer');
});

test('clearSent: a newer read that lands first replaces its own, and is compared instead', async () => {
  const { native, store, queue } = rig({ m1: 'newer' });
  // The snapshot in hand is an older one, from before the newer text.
  native.drafts.m1.text = 'sent';
  await store.refresh();
  native.drafts.m1.text = 'newer';
  native.revision++;
  const own = deferred();
  const asked = native.reads + 1;
  native.hook = (r, n) => (r.op === 'snapshot' && n === asked ? own.promise : undefined);
  const cleared = queue.clearSent(M1, 'sent');
  await tick();
  await store.refresh(); // asked after it, lands before it
  assert.equal(savedReply(store.get().snapshot, M1).data.text, 'newer');
  own.resolve();
  await cleared;
  assert.deepEqual(native.log, []);
});

test('clearSent: while another write runs, its read is in what the store shows, with that write\'s preview over it', async () => {
  const preview = snapshot => ({ ...snapshot, settings: { ...snapshot.settings, previewed: true } });
  for (const [kept, log] of [['sent', ['delete m1: sent']], ['newer', []]]) {
    const { native, store, queue } = rig({ m1: 'sent' }, { optimistic: { task_save: preview } });
    await store.refresh();
    native.drafts.m1.text = kept;
    const held = deferred();
    native.hook = r => (r.op === 'task_save' ? held.promise : undefined);
    const other = store.mutate('task_save', {});
    const cleared = queue.clearSent(M1, 'sent');
    await tick();
    await tick();
    assert.equal(store.get().snapshot.settings.previewed, true, 'the preview is shown');
    assert.equal(savedReply(store.get().snapshot, M1).data.text, kept, 'under it, the read made while it ran');
    held.resolve();
    await Promise.all([other, cleared]);
    assert.deepEqual(native.log, log);
  }
});

test('clearSent: a delete refused as stale and sent again still takes the sent text; a save asked meanwhile waits', async () => {
  const { native, store, queue } = rig();
  await store.refresh();
  let moved = 0;
  let later = null;
  native.hook = r => {
    if (r.op !== 'local_delete' || moved) return;
    moved++;
    native.revision++; // a background sync
    later = queue.save(M1, 'newer');
  };
  await queue.clearSent(M1, 'sent');
  assert.equal(moved, 1, 'the delete was refused once');
  await later;
  assert.deepEqual(native.log, ['delete m1: sent', 'save m1: newer'], 'the newer save ran only after the resent delete');
});

test('clearSent: what it does is set when it is asked, whatever the view is when it runs', async () => {
  // The queue knows nothing of views: queued behind a held save, it still compares when it runs.
  for (const [text, log] of [['newer', ['save m1: newer']], ['sent', ['save m1: sent', 'delete m1: sent']]]) {
    const { native, store, queue } = rig();
    await store.refresh();
    const held = deferred();
    native.hook = r => (r.op === 'draft_save' ? held.promise : undefined);
    const save = queue.save(M1, text, { again: true });
    const cleared = queue.clearSent(M1, 'sent');
    await tick();
    held.resolve();
    await Promise.all([save, cleared]);
    assert.deepEqual(native.log, log);
  }
});

// ---------------------------------------------------------------- drafts that arrive (R51, R55)

const ai = (revision, text, updatedAt) => ({ revision, updatedAt, data: { text } });

test('a draft that fills the box saves Claude\'s text once, and only over a different saved reply', async () => {
  const cases = [
    { name: 'A: nothing saved, empty box', drafts: {}, ui: {}, live: '', draft: 'D1', log: [], after: { text: 'D1', fromAi: true } },
    { name: 'B: M saved, the box emptied', drafts: { m1: 'M' }, ui: {}, live: '', draft: 'D1', log: ['save m1: D1'], after: { text: 'D1', fromAi: true } },
    { name: 'C: D1 saved and untouched', drafts: { m1: 'D1' }, ui: { seen: 'r0', baseline: 'D1' }, live: 'D1', draft: 'D2', log: ['save m1: D2'], after: { text: 'D2', fromAi: true } },
    { name: 'D: typed text', drafts: { m1: 'M' }, ui: {}, live: 'M and more', draft: 'D1', log: [], after: { text: 'M', fromAi: false, confirm: 'D1' } },
  ];
  for (const { name, drafts, ui, live, draft, log, after } of cases) {
    const { native, store, queue } = rig(drafts);
    await store.refresh();
    const stored = ai('r1', draft, native.at++);
    const held = deferred();
    native.hook = r => (r.op === 'draft_save' ? held.promise : undefined);
    const next = reconcile({ ui, ai: stored, manual: savedReply(store.get().snapshot, M1), live });
    // app.js queues the draft's own words; what is typed next is not part of them.
    const saving = next.save == null ? null : queue.save(M1, next.save);
    const typed = keeper();
    typed.applies = true;
    typed.text.edited('chat:c1', `${next.text} typed since`);
    typed.text.keep(box('chat:c1', `${next.text} typed since`, '', next.ui.baseline), true);
    held.resolve();
    await saving;
    assert.deepEqual(native.log, log, name);
    assert.deepEqual(typed.carry, { 'chat:c1': `${next.text} typed since` }, `${name}: the typed text is kept, unsaved`);
    assert.deepEqual(replyBox({ manual: savedReply(store.get().snapshot, M1), ai: stored, ui: {} }), after, `${name}: after a restart`);
  }
});
