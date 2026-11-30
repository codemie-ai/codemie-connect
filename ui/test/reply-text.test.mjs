// The reply box's text (docs/superpowers/specs/2026-11-30-default-view-parity-design.md § 7): what
// Default keeps unsaved, what Compact may save by itself, and the queue every save goes through.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createReplyQueue, createReplyText, sameText } from '../workspace/reply-text.js';
import { createStore } from '../workspace/store.js';
import { savedReply } from '../workspace/selectors.js';
import { answer, reconcile, replyBox, startChange } from '../workspace/draft-state.js';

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
const box = (key, text, saved = '') => ({ key, text, saved });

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

/** One conversation's reply box over the real draft functions, told to `createReplyText` as app.js
 *  tells it. `draw()` is the end of a render (`rememberDraftBaseline`), `end()` is `endChange`. */
function drafting({ manual = null, ai = null } = {}) {
  const b = { ui: {}, manual, ai, live: '', ...keeper() };
  b.draw = () => {
    if (b.ui.changeFrom != null) return;
    const drawn = replyBox(b);
    b.ui.baseline = drawn.fromAi ? drawn.text : null;
    b.text.drawn('a', drawn);
  };
  b.arrive = record => {
    b.ai = record;
    const next = reconcile(b);
    if (!next) return;
    Object.assign(b, { ui: next.ui, live: next.text });
    b.text.arrived('a', next);
  };
  b.answer = choice => {
    const next = answer(b.ui, b.ai, choice, b.live);
    Object.assign(b, { ui: next.ui, live: next.text });
    b.text.answered('a', choice, next);
  };
  b.change = () => { b.ui = startChange(b.ui, b.live); };
  b.end = () => { b.ui.changeFrom = null; };
  /** What is kept when the box leaves a Default screen (`undefined`: nothing). */
  b.leave = () => {
    b.text.keep(box('a', b.live), true);
    return b.carry.a;
  };
  return b;
}
const D1 = { revision: 'r1', updatedAt: 20, data: { text: 'Draft one' } };
const D2 = { revision: 'r2', updatedAt: 30, data: { text: 'Draft two' } };
const MINE = 'My own words';

for (const ai of [null, D1]) {
  const stored = ai ? 'over a draft turned down before' : 'with no draft';
  const start = () => {
    const b = drafting({ ai });
    b.draw();
    b.live = MINE;
    if (ai) b.answer('keep');
    b.draw();
    b.change();
    b.draw();
    return b;
  };
  const steps = {
    'running, or failed and not dismissed': () => {},
    'stopped or dismissed, before the next draw': b => b.end(),
    'stopped or dismissed, after the next draw': b => { b.end(); b.draw(); },
    'asked again': b => { b.change(); b.draw(); },
    'asked again and refused, before the next draw': b => { b.change(); b.draw(); b.end(); },
    'replaced by a new draft request': b => b.end(),
  };
  for (const [name, step] of Object.entries(steps)) {
    test(`keep: the user's text under a change ${name} is kept (${stored})`, () => {
      const b = start();
      step(b);
      assert.equal(b.leave(), MINE);
    });
  }
}

test('keep: a change that arrives puts Claude\'s text in the box; Restore makes it the user\'s again', () => {
  const b = drafting();
  b.live = MINE;
  b.change();
  b.arrive(D1);
  assert.deepEqual([b.live, b.ui.changeFrom, b.ui.restore.previous, b.leave()], ['Draft one', null, MINE, undefined]);
  b.answer('restore');
  assert.deepEqual([b.live, b.leave()], [MINE, MINE]);
});

test('keep: a change that arrives over newer words asks, and they are kept, also if they match an older draft', () => {
  const b = drafting({ ai: D1 });
  b.draw();
  assert.equal((b.live = 'Draft one', b.leave()), undefined, 'untouched so far');
  b.live = MINE;
  b.change();
  b.live = 'Draft one';
  b.arrive(D2);
  assert.equal(b.ui.confirm, 'r2');
  assert.equal(b.leave(), 'Draft one', 'asking means the box holds the user\'s words');
});

test('keep: Claude\'s untouched draft is left to its record in Default, however it got there', () => {
  const filled = drafting();
  filled.arrive(D1);
  assert.equal(filled.leave(), undefined, 'filled, before a draw');
  filled.draw();
  assert.equal(filled.leave(), undefined, 'and after it');
  filled.live = 'Draft one, edited';
  assert.equal(filled.leave(), 'Draft one, edited');
  filled.live = 'Draft one';
  assert.equal(filled.leave(), undefined, 'changed back');
  // The snapshot can have a newer draft before it is put in the box: the older one still must not hide it.
  filled.ai = D2;
  assert.equal(filled.leave(), undefined, 'a newer draft is stored');
  assert.equal(replyBox(filled).text, 'Draft two', 'and shows on return');

  const drawn = drafting({ ai: D1 });
  drawn.draw();
  drawn.live = replyBox(drawn).text;
  assert.equal(drawn.leave(), undefined, 'drawn from its record, as after a reload');

  const replaced = drafting();
  replaced.live = MINE;
  replaced.arrive(D1);
  assert.equal(replaced.leave(), MINE, 'the question is open');
  replaced.answer('replace');
  assert.equal(replaced.leave(), undefined);
  replaced.answer('forget');
  assert.equal(replaced.leave(), undefined, 'dropping Restore changes no text');
});

test('keep: text the user kept or restored is theirs, also in Claude\'s words; a stale answer makes nothing Claude\'s', () => {
  for (const choice of ['keep', 'restore']) {
    const b = drafting({ ai: D1 });
    b.draw();
    if (choice === 'restore') { b.live = 'Draft one'; b.answer('replace'); }
    b.live = 'Draft one';
    b.answer(choice);
    assert.equal(b.live, 'Draft one');
    assert.equal(b.leave(), 'Draft one', choice);
    b.draw();
    assert.equal(b.leave(), 'Draft one', `${choice}, after a draw`);
  }
  for (const choice of ['restore', 'forget']) {
    const stale = drafting();
    stale.live = MINE;
    stale.change();
    stale.answer(choice);
    assert.equal(stale.ui.baseline, MINE, 'the baseline is still the user\'s text');
    assert.equal(stale.leave(), MINE, `a stale ${choice}`);
  }
});

test('keep: a draw of the user\'s saved reply makes no text Claude\'s, and ends what an earlier draw said', () => {
  const b = drafting({ manual: { updatedAt: 10, data: { text: MINE } } });
  b.draw();
  b.live = MINE;
  assert.equal(b.leave(), MINE, 'saved words the box still counts as unsaved');
  const later = drafting({ ai: D1 });
  later.draw();
  later.manual = { updatedAt: 25, data: { text: MINE } };
  later.draw();
  assert.equal(replyBox(later).text, MINE, 'its record would draw other words');
  later.live = 'Draft one';
  assert.equal(later.leave(), 'Draft one');
});

test('keep: no draft, a sent reply and other conversations make no text Claude\'s; in Compact even Claude\'s is kept', () => {
  const none = drafting();
  none.draw();
  none.live = MINE;
  assert.equal(none.leave(), MINE);
  const b = drafting();
  b.arrive(D1);
  b.text.keep(box('b', 'Draft one'), true);
  assert.equal(b.carry.b, 'Draft one');
  b.text.keep(box('a', 'Draft one'), false);
  assert.equal(b.carry.a, 'Draft one');
  b.text.sent('a');
  assert.equal(b.leave(), 'Draft one');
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
    typed.text.arrived('chat:c1', next);
    typed.text.keep(box('chat:c1', `${next.text} typed since`), true);
    held.resolve();
    await saving;
    assert.deepEqual(native.log, log, name);
    assert.deepEqual(typed.carry, { 'chat:c1': `${next.text} typed since` }, `${name}: the typed text is kept, unsaved`);
    assert.deepEqual(replyBox({ manual: savedReply(store.get().snapshot, M1), ai: stored, ui: {} }), after, `${name}: after a restart`);
  }
});
