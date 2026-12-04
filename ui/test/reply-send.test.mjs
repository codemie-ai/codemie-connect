// The reply gate and sender (docs/superpowers/specs/2026-11-30-default-view-parity-design.md § 7,
// "Guard"): in Default no reply is confirmed outside Review & send, whatever the view does mid-send.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createReplyGate, createViewChange } from '../workspace/reply-gate.js';
import { createReplySender } from '../workspace/reply-send.js';
import { createStore } from '../workspace/store.js';
import { viewOf } from '../workspace/view-mode.js';

const tick = () => new Promise(resolve => setImmediate(resolve));
const deferred = () => {
  const d = {};
  d.promise = new Promise((resolve, reject) => Object.assign(d, { resolve, reject }));
  return d;
};
const CHANNELS = ['chat', 'mail'];
const message = channel => ({ id: `m-${channel}`, data: { channel } });
const PREPARED = { actionId: 'a1', nonce: 'n1', workspaceId: 'personal', review: { recipients: [], body: 'Hi' } };

/** The real gate and sender over steps the test resolves by hand (`steps.save`,
 *  `steps.action_prepare`, `steps.action_confirm`); `calls` is the one ordered list of what ran. */
function rig(view = 'compact') {
  const r = { view, calls: [], steps: {}, confirmCalls: [], prepared: [], statuses: [], onSend: null };
  const step = name => {
    r.calls.push(name);
    r.steps[name] = deferred();
    return r.steps[name].promise;
  };
  r.gate = createReplyGate({ saved: () => r.view });
  r.gate.observe(view);
  /** A snapshot with this view arrives. */
  r.snapshot = next => { r.view = next; r.gate.observe(next); };
  /** Default is asked for and its save fails, or Compact is asked for again: both leave Compact. */
  r.blips = {
    'the save fails': () => r.gate.settle(r.gate.request('default')),
    'Compact is requested again': () => { r.gate.request('default'); r.gate.settle(r.gate.request('compact')); },
    'a snapshot changes to Default and back': () => { r.snapshot('default'); r.snapshot('compact'); },
  };
  r.sender = createReplySender({
    gate: r.gate,
    save: () => step('save'),
    mutate: (op, data) => {
      if (op === 'action_prepare') r.prepared.push(data);
      if (op === 'action_confirm') r.confirmCalls.push(data);
      return step(op);
    },
    review: (result, m) => { r.calls.push('review'); r.reviewed = { result, m }; },
    confirmMail: (result, m, { onSend }) => { r.calls.push('confirmMail'); r.onSend = onSend; r.mail = { result, m }; },
    afterSent: async () => { r.calls.push('afterSent'); },
    status: (m, value) => { r.statuses.push(value); },
  });
  /** Resolves a step and lets everything waiting on it run. */
  r.finish = async (name, value) => { r.steps[name].resolve(value); await tick(); };
  return r;
}

// ---------------------------------------------------------------- the gate

test('gate: Default requested over a saved Compact counts as Default until it settles', () => {
  const gate = createReplyGate({ saved: () => 'compact' });
  gate.observe('compact');
  const started = gate.start();
  assert.equal(gate.isDefault(), false);
  assert.equal(started.mustReview(), false);
  const token = gate.request('default');
  assert.equal(gate.isDefault(), true);
  gate.settle(token);
  assert.equal(gate.isDefault(), false, 'the failed save cleared the request');
  assert.equal(started.mustReview(), true, 'a send already started still needs review');
  assert.equal(started.mustReview(), true, 'and keeps needing it');
  assert.equal(gate.start().mustReview(), false, 'a new send does not');
});

test('gate: Default then Compact between two checks is remembered; a send after both settled is not held', () => {
  const gate = createReplyGate({ saved: () => 'compact' });
  gate.observe('compact');
  const started = gate.start();
  const first = gate.request('default');
  const second = gate.request('compact');
  assert.equal(started.mustReview(), true);
  gate.settle(first);
  gate.settle(second);
  assert.equal(started.mustReview(), true);
  assert.equal(gate.start().mustReview(), false);
});

test('gate: an older token never clears a newer request', () => {
  const gate = createReplyGate({ saved: () => 'compact' });
  const older = gate.request('compact');
  const newer = gate.request('default');
  gate.settle(older);
  assert.equal(gate.isDefault(), true);
  gate.settle(newer);
  assert.equal(gate.isDefault(), false);
  gate.settle(newer);
  assert.equal(gate.isDefault(), false);
});

test('gate: while Default is saved, a request for Compact still counts as Default until it is read back', () => {
  let saved = 'default';
  const gate = createReplyGate({ saved: () => saved });
  gate.observe('default');
  const token = gate.request('compact');
  assert.equal(gate.isDefault(), true);
  assert.equal(gate.start().mustReview(), true);
  saved = 'compact';
  gate.observe('compact');
  gate.settle(token);
  assert.equal(gate.start().mustReview(), false);
});

test('gate: a start made as reviewed needs review for good; it can never turn a review off', () => {
  let saved = 'compact';
  const gate = createReplyGate({ saved: () => saved });
  gate.observe('compact');
  const reviewed = gate.start(true);
  assert.equal(reviewed.mustReview(), true, 'with both the saved and the requested view Compact');
  gate.settle(gate.request('compact'));
  assert.equal(reviewed.mustReview(), true);
  assert.equal(gate.start().mustReview(), false, 'the next send is its own');
  assert.equal(gate.start(false).mustReview(), false);
  saved = 'default';
  gate.observe('default');
  assert.equal(gate.start(false).mustReview(), true, 'false does not turn a needed review off');
});

test('gate: a snapshot that changes to Default and back makes a started send need review', () => {
  let saved = 'compact';
  const gate = createReplyGate({ saved: () => saved });
  gate.observe('compact');
  const started = gate.start();
  gate.observe('compact');
  assert.equal(started.mustReview(), false, 'the same view again is no change');
  saved = 'default';
  gate.observe('default');
  saved = 'compact';
  gate.observe('compact');
  assert.equal(started.mustReview(), true);
  assert.equal(gate.start().mustReview(), false);
});

// ---------------------------------------------------------------- the sender

for (const channel of CHANNELS) {
  test(`sender (${channel}): Default saves, prepares and reviews, and confirms nothing`, async () => {
    const r = rig('default');
    r.sender.send(message(channel), 'Hi');
    await r.finish('save');
    await r.finish('action_prepare', PREPARED);
    assert.deepEqual(r.calls, ['save', 'action_prepare', 'review']);
    assert.deepEqual(r.prepared, [{ kind: `${channel}_reply`, sourceId: `m-${channel}`, body: 'Hi' }]);
    assert.equal(r.reviewed.result, PREPARED);
    assert.equal(r.reviewed.m.id, `m-${channel}`);
    assert.ok(!r.statuses.includes('Sending…'), 'Default never says a reply is being sent');
  });

  for (const at of ['save', 'action_prepare']) {
    test(`sender (${channel}): Default requested during ${at}, with Compact still saved, goes to review`, async () => {
      const r = rig();
      r.sender.send(message(channel), 'Hi');
      if (at === 'action_prepare') await r.finish('save');
      r.gate.request('default');
      assert.equal(r.view, 'compact');
      if (at === 'save') await r.finish('save');
      await r.finish('action_prepare', PREPARED);
      assert.deepEqual(r.calls, ['save', 'action_prepare', 'review']);
      assert.ok(!['Sending…'].includes(r.statuses.at(-1)), 'the status no longer says Sending…');
    });
  }

  for (const blip of ['the save fails', 'Compact is requested again', 'a snapshot changes to Default and back']) {
    for (const at of ['save', 'action_prepare']) {
      test(`sender (${channel}): Default chosen during ${at}, then ${blip}: still review`, async () => {
        const r = rig();
        r.sender.send(message(channel), 'Hi');
        if (at === 'action_prepare') await r.finish('save');
        r.blips[blip]();
        assert.equal(r.gate.isDefault(), false, 'Compact applies again');
        if (at === 'save') await r.finish('save');
        await r.finish('action_prepare', PREPARED);
        assert.deepEqual(r.calls, ['save', 'action_prepare', 'review']);
      });
    }
  }

  for (const at of ['save', 'action_prepare']) {
    for (const view of ['default', 'compact']) {
      test(`sender (${channel}, ${view}): ${at} fails: an error status, no dialog, no confirm, no retry`, async () => {
        const r = rig(view);
        r.sender.send(message(channel), 'Hi');
        if (at === 'action_prepare') await r.finish('save');
        r.steps[at].reject(new Error('No connection.'));
        await tick();
        assert.deepEqual(r.calls, at === 'save' ? ['save'] : ['save', 'action_prepare']);
        assert.deepEqual(r.statuses.at(-1), { text: 'No connection.', tone: 'error' });
      });
    }
  }

  // Every microtask of a send is tried: Default is chosen there and Compact applies again at once.
  // Whatever was not queued by then goes to review, so no `await` can hide between the last check
  // and the confirm.
  test(`sender (${channel}): Default chosen at any microtask before the confirm is queued prevents it`, async () => {
    const seen = new Set();
    for (const blip of ['the save fails', 'Compact is requested again', 'a snapshot changes to Default and back']) {
      for (let at = 0; at < 40; at++) {
        const r = rig();
        r.sender.send(message(channel), 'Hi');
        let queuedBefore = null;
        let clicked = null;
        for (let i = 0; i < 60; i++) {
          if (i === at) {
            queuedBefore = r.confirmCalls.length;
            r.blips[blip]();
          }
          r.steps.save?.resolve();
          r.steps.action_prepare?.resolve(PREPARED);
          if (r.onSend && !clicked) clicked = r.onSend();
          r.steps.action_confirm?.resolve({});
          await Promise.resolve();
        }
        await tick();
        assert.equal(r.confirmCalls.length, queuedBefore, `${blip} at microtask ${at}: ${r.calls}`);
        if (channel === 'chat' && !queuedBefore) assert.equal(r.calls.at(-1), 'review');
        if (clicked && !queuedBefore) assert.ok(['review'].includes(await clicked));
        seen.add(queuedBefore);
      }
    }
    assert.deepEqual([...seen].sort(), [0, 1], 'the sweep crossed the moment the confirm is queued');
  });
}

test('sender: Compact Teams confirms in the same click', async () => {
  const r = rig();
  r.sender.send(message('chat'), 'Hi');
  await r.finish('save');
  assert.equal(r.statuses.at(-1), 'Sending…');
  await r.finish('action_prepare', PREPARED);
  await r.finish('action_confirm', {});
  assert.deepEqual(r.calls, ['save', 'action_prepare', 'action_confirm', 'afterSent']);
  assert.deepEqual(r.confirmCalls, [{ actionId: 'a1', nonce: 'n1' }]);
});

test('sender: Compact Outlook asks first; its Send confirms', async () => {
  const r = rig();
  r.sender.send(message('mail'), 'Hi');
  await r.finish('save');
  await r.finish('action_prepare', PREPARED);
  assert.deepEqual(r.calls, ['save', 'action_prepare', 'confirmMail']);
  const outcome = r.onSend();
  assert.equal(r.calls.at(-1), 'action_confirm', 'the check and the confirm ran in the click, with no await between');
  await r.finish('action_confirm', {});
  assert.equal(await outcome, 'sent');
  assert.deepEqual(r.calls, ['save', 'action_prepare', 'confirmMail', 'action_confirm', 'afterSent']);
});

test('sender: Compact Outlook, two quick Sends confirm once', async () => {
  const r = rig();
  r.sender.send(message('mail'), 'Hi');
  await r.finish('save');
  await r.finish('action_prepare', PREPARED);
  const both = [r.onSend(), r.onSend()];
  await r.finish('action_confirm', {});
  assert.deepEqual(await Promise.all(both), ['sent', 'sent']);
  assert.equal(await r.onSend(), 'sent', 'a late click after it was sent');
  assert.equal(r.confirmCalls.length, 1);
  assert.equal(r.calls.filter(c => c === 'afterSent').length, 1);
});

test('sender: Default requested with the Outlook confirm open: its Send answers review, also once Compact applies again', async () => {
  for (const blip of [null, 'the save fails', 'Compact is requested again', 'a snapshot changes to Default and back']) {
    const r = rig();
    r.sender.send(message('mail'), 'Hi');
    await r.finish('save');
    await r.finish('action_prepare', PREPARED);
    if (blip) r.blips[blip]();
    else r.gate.request('default');
    assert.equal(await r.onSend(), 'review');
    assert.equal(await r.onSend(), 'review');
    assert.deepEqual(r.calls, ['save', 'action_prepare', 'confirmMail'], String(blip));
  }
});

test('sender: an Outlook confirm that fails is not repeated by itself; a new click checks the gate again', async () => {
  const r = rig();
  r.sender.send(message('mail'), 'Hi');
  await r.finish('save');
  await r.finish('action_prepare', PREPARED);
  const first = r.onSend();
  r.steps.action_confirm.reject(Object.assign(new Error('Review expired.'), { code: 'review_expired' }));
  await assert.rejects(first, { code: 'review_expired' });
  await tick();
  assert.equal(r.confirmCalls.length, 1);
  assert.ok(!r.calls.includes('afterSent'));
  r.blips['the save fails']();
  assert.equal(await r.onSend(), 'review');
  assert.equal(r.confirmCalls.length, 1);
  assert.equal(r.prepared.length, 1);
});

test('sender: a Teams confirm that fails shows native\'s message, keeps the text and is not repeated', async () => {
  const r = rig();
  r.sender.send(message('chat'), 'Hi');
  await r.finish('save');
  await r.finish('action_prepare', PREPARED);
  r.steps.action_confirm.reject(new Error('The source changed.'));
  await tick();
  assert.deepEqual(r.calls, ['save', 'action_prepare', 'action_confirm']);
  assert.deepEqual(r.statuses.at(-1), { text: 'The source changed.', tone: 'error' });
});

test('sender: Default requested after a Compact confirm was queued leaves that one confirm alone', async () => {
  for (const channel of CHANNELS) {
    const r = rig();
    r.sender.send(message(channel), 'Hi');
    await r.finish('save');
    await r.finish('action_prepare', PREPARED);
    const click = r.onSend?.();
    assert.equal(r.confirmCalls.length, 1);
    r.gate.request('default');
    await r.finish('action_confirm', {});
    await click;
    assert.equal(r.confirmCalls.length, 1, channel);
    assert.equal(r.calls.at(-1), 'afterSent');
    assert.ok(!r.calls.includes('review'));
  }
});

test('sender: a dialog that cannot open shows the error and sends nothing', async () => {
  for (const [view, channel] of [['default', 'chat'], ['default', 'mail'], ['compact', 'mail']]) {
    const statuses = [];
    const ops = [];
    const broken = () => { throw new Error('No dialog.'); };
    const gate = createReplyGate({ saved: () => view });
    const sender = createReplySender({
      gate, save: async () => {}, mutate: async op => { ops.push(op); return PREPARED; },
      review: broken, confirmMail: broken, afterSent: async () => ops.push('afterSent'), status: (_, v) => statuses.push(v),
    });
    await sender.send(message(channel), 'Hi');
    assert.deepEqual(ops, ['action_prepare']);
    assert.deepEqual(statuses.at(-1), { text: 'No dialog.', tone: 'error' });
  }
});

// R43: the send starts at the click, before the unfinished-choices dialog.
test('sender: a start made before the unfinished-choices dialog decides the send, in every case', async () => {
  const during = {
    'Default requested, then Compact': r => r.blips['Compact is requested again'](),
    'only the saved view changed and came back': r => r.blips['a snapshot changes to Default and back'](),
  };
  for (const channel of CHANNELS) {
    for (const [what, act] of Object.entries(during)) {
      const r = rig();
      const started = r.gate.start();
      act(r);
      r.sender.send(message(channel), 'Hi', started);
      await r.finish('save');
      await r.finish('action_prepare', PREPARED);
      assert.deepEqual(r.calls, ['save', 'action_prepare', 'review'], `${channel}: ${what}`);
    }
    // Default when the dialog opened; both views are Compact when its button is clicked.
    const r = rig('default');
    const started = r.gate.start();
    r.snapshot('compact');
    assert.equal(r.gate.isDefault(), false);
    r.sender.send(message(channel), 'Hi', started);
    await r.finish('save');
    await r.finish('action_prepare', PREPARED);
    assert.deepEqual(r.calls, ['save', 'action_prepare', 'review'], channel);
  }
});

test('sender: after Cancel drops a start, a new send with both views Compact takes the Compact route', async () => {
  for (const channel of CHANNELS) {
    const r = rig('default');
    r.gate.start();
    r.snapshot('compact');
    r.sender.send(message(channel), 'Hi', r.gate.start());
    await r.finish('save');
    await r.finish('action_prepare', PREPARED);
    assert.equal(r.calls.at(-1), channel === 'chat' ? 'action_confirm' : 'confirmMail');
  }
});

for (const channel of CHANNELS) {
  test(`sender: a send from Default's own form is reviewed with both views Compact (${channel})`, async () => {
    const r = rig('compact');
    const m = message(channel);
    r.sender.send(m, 'Hi', r.gate.start(true));
    await r.finish('save');
    await r.finish('action_prepare', PREPARED);
    assert.deepEqual(r.calls, ['save', 'action_prepare', 'review']);
    assert.deepEqual(r.confirmCalls, []);
  });

  test(`sender: a failed save or prepare passes on native's own error, once (${channel})`, async () => {
    for (const at of ['save', 'action_prepare']) {
      const told = [];
      const error = Object.assign(new Error('Storage is gone.'), { code: 'storage_unavailable' });
      const fails = name => async () => { if (name === at) throw error; return PREPARED; };
      const gate = createReplyGate({ saved: () => 'default' });
      const sender = createReplySender({
        gate, save: fails('save'), mutate: fails('action_prepare'), review: () => assert.fail('opened a review'),
        confirmMail: () => assert.fail('opened a confirm'), afterSent: () => assert.fail('ran afterSent'), status: (...args) => told.push(args),
      });
      const m = message(channel);
      await sender.send(m, 'Hi');
      assert.deepEqual(told.map(([to, value, err]) => [to, value.text, value.tone, err]), [[m, 'Storage is gone.', 'error', error]]);
      assert.equal(told[0][2], error, 'the very error, with its code');
    }
  });
}

test('sender: with two arguments the start is made at the call, before the first await', async () => {
  const r = rig('default');
  r.sender.send(message('chat'), 'Hi');
  r.snapshot('compact');
  await r.finish('save');
  await r.finish('action_prepare', PREPARED);
  assert.deepEqual(r.calls, ['save', 'action_prepare', 'review']);
});

// ---------------------------------------------------------------- with the real store

/** The real store over a bridge that holds the operations in `hold` until `release(op)`, wired to
 *  the gate as app.js does it. `failing` names operations refused once; `ops` is what reached it. */
function live(view = 'compact') {
  const l = { native: { view, revision: 1 }, ops: [], hold: new Set(), held: {}, failing: {}, calls: [], errors: [] };
  const bridge = async (_, { request: r }) => {
    const reads = r.op === 'snapshot';
    if (!reads && r.expectedRevision !== undefined && r.expectedRevision !== l.native.revision) throw { code: 'stale_view' };
    l.ops.push(r.op === 'settings_update' ? `settings_update ${r.data.view}` : r.op);
    const answer = () => ({ snapshot: { revision: l.native.revision, settings: { view: l.native.view, activeWorkspace: 'personal' }, records: [] } });
    const early = reads ? answer() : null;
    if (l.hold.delete(r.op)) {
      l.held[r.op] = deferred();
      await l.held[r.op].promise;
    }
    if (l.failing[r.op]) {
      const err = l.failing[r.op];
      delete l.failing[r.op];
      throw err;
    }
    if (reads) return early;
    if (r.op === 'revision') return { revision: l.native.revision };
    l.native.revision++;
    if (r.op === 'settings_update') l.native.view = r.data.view;
    return r.op === 'action_prepare' ? PREPARED : {};
  };
  l.gate = createReplyGate({ saved: () => viewOf(l.store.get()?.snapshot.settings) });
  l.store = createStore(bridge, { onSnapshot: result => l.gate.observe(viewOf(result.snapshot.settings)) });
  l.page = view;
  l.store.subscribe(result => { l.page = viewOf(result.snapshot.settings); });
  l.setView = createViewChange({
    gate: l.gate, flush: () => l.calls.push('flush'), apply: v => { l.calls.push(`apply ${v}`); l.page = v; },
    save: v => l.store.mutate('settings_update', { view: v }),
    saved: () => viewOf(l.store.get().snapshot.settings), redraw: async () => { l.calls.push('redraw'); },
  });
  l.sender = createReplySender({
    gate: l.gate, save: () => l.store.mutate('draft_save', {}), mutate: (op, data) => l.store.mutate(op, data),
    review: () => l.calls.push('review'), confirmMail: (_r, _m, { onSend }) => { l.calls.push('confirmMail'); l.onSend = onSend; },
    afterSent: async () => l.calls.push('afterSent'), status: (_, v) => l.errors.push(v),
  });
  l.release = async op => { l.held[op].resolve(); await tick(); };
  l.confirms = () => l.ops.filter(op => op === 'action_confirm').length;
  return l;
}

for (const channel of CHANNELS) {
  test(`real store (${channel}): a confirm queued before Default was chosen goes out once, before the view's save`, async () => {
    const l = live();
    await l.store.refresh();
    // A write ahead of it is on its way, so the confirm is queued but has not left the window.
    const sending = l.sender.send(message(channel), 'Hi');
    if (channel === 'mail') {
      await sending;
      l.hold.add('layout_save');
      const ahead = l.store.mutate('layout_save', {});
      await tick();
      const click = l.onSend();
      assert.equal(l.confirms(), 0, 'queued, not sent yet');
      const changing = l.setView('default');
      await l.release('layout_save');
      await Promise.all([ahead, changing]);
      assert.equal(await click, 'sent');
    } else {
      l.hold.add('action_confirm');
      for (let i = 0; i < 20 && !l.held.action_confirm; i++) await tick();
      const changing = l.setView('default');
      await l.release('action_confirm');
      await Promise.all([sending, changing]);
    }
    assert.equal(l.confirms(), 1);
    assert.ok(l.ops.indexOf('action_confirm') < l.ops.indexOf('settings_update default'));
    assert.equal(l.calls.filter(c => c === 'afterSent').length, 1);
    assert.ok(!l.calls.includes('review'));
  });

  test(`real store (${channel}): Default chosen while the read after the prepare is on its way goes to review, also when its save fails`, async () => {
    for (const then of ['saved', 'fails', 'back to Compact']) {
      const l = live();
      await l.store.refresh();
      l.hold.add('action_prepare');
      const sending = l.sender.send(message(channel), 'Hi');
      for (let i = 0; i < 20 && !l.held.action_prepare; i++) await tick();
      l.hold.add('snapshot');
      await l.release('action_prepare');
      for (let i = 0; i < 20 && !l.held.snapshot; i++) await tick();
      assert.equal(viewOf(l.store.get().snapshot.settings), 'compact');
      if (then === 'fails') l.failing.settings_update = { code: 'validation', message: 'Not saved.' };
      const changes = [l.setView('default')];
      if (then === 'back to Compact') changes.push(l.setView('compact'));
      const ended = Promise.allSettled([sending, ...changes]);
      await l.release('snapshot');
      await ended;
      assert.equal(l.confirms(), 0, then);
      assert.ok(l.calls.includes('review') && !l.calls.includes('confirmMail'), then);
    }
  });

  // R42: the read in the middle is never told to subscribers; the gate still has to see it.
  test(`real store (${channel}): a Default only a silent read during the prepare showed goes to review`, async () => {
    const l = live();
    const heard = [];
    l.store.subscribe(result => heard.push(viewOf(result.snapshot.settings)));
    await l.store.refresh();
    l.hold.add('action_prepare');
    const sending = l.sender.send(message(channel), 'Hi');
    for (let i = 0; i < 20 && !l.held.action_prepare; i++) await tick();
    l.native.view = 'default';
    await l.store.refresh();
    l.native.view = 'compact';
    await l.store.refresh();
    assert.equal(viewOf(l.store.get().snapshot.settings), 'compact');
    await l.release('action_prepare');
    await sending;
    assert.ok(!heard.includes('default'), 'no subscriber ever heard Default');
    assert.equal(l.confirms(), 0);
    assert.equal(l.calls.at(-1), 'review');
  });
}

// ---------------------------------------------------------------- setView

test('setView: flush, request, apply and then the save, in that order', async () => {
  const order = [];
  const saved = deferred();
  const setView = createViewChange({
    gate: { request: v => { order.push(`request ${v}`); return 7; }, settle: t => order.push(`settle ${t}`) },
    flush: () => order.push('flush'), apply: v => order.push(`apply ${v}`),
    save: v => { order.push(`save ${v}`); return saved.promise; },
    saved: () => 'compact', redraw: () => order.push('redraw'),
  });
  const changing = setView('default');
  assert.deepEqual(order, ['flush', 'request default', 'apply default', 'save default']);
  saved.resolve('done');
  assert.equal(await changing, 'done');
  assert.deepEqual(order.slice(4), ['settle 7']);
});

test('setView: a refused save clears the request, puts the old view back, draws it and reports the error', async () => {
  const l = live();
  await l.store.refresh();
  const started = l.gate.start();
  l.failing.settings_update = { code: 'validation', message: 'Not saved.' };
  const changing = l.setView('default');
  assert.equal(l.gate.isDefault(), true);
  await assert.rejects(changing, { message: 'Not saved.' });
  assert.equal(l.gate.isDefault(), false);
  assert.equal(l.page, 'compact');
  assert.deepEqual(l.calls, ['flush', 'apply default', 'apply compact', 'redraw']);
  assert.equal(started.mustReview(), true);
});

// R44: native saved the view, but the read after it failed, so the save counts as failed.
test('setView: a save whose read failed counts as failed; a later read brings the view and the gate follows', async () => {
  const l = live();
  await l.store.refresh();
  const started = l.gate.start();
  l.failing.snapshot = { code: 'offline', message: 'No answer.' };
  await assert.rejects(l.setView('default'), { message: 'No answer.' });
  assert.equal(l.native.view, 'default', 'native has it');
  assert.equal(l.gate.isDefault(), false);
  assert.equal(l.page, 'compact');
  assert.equal(started.mustReview(), true, 'the send already running keeps its review');
  const late = l.gate.start();
  await l.store.refresh();
  assert.equal(l.page, 'default');
  assert.equal(l.gate.isDefault(), true);
  assert.equal(late.mustReview(), true);
});

test('setView: a Compact send started between the failed read and the next one is reviewed', async () => {
  for (const channel of CHANNELS) {
    const l = live();
    await l.store.refresh();
    l.failing.snapshot = { code: 'offline', message: 'No answer.' };
    await assert.rejects(l.setView('default'));
    assert.equal(l.page, 'compact');
    await l.sender.send(message(channel), 'Hi');
    assert.equal(l.calls.at(-1), 'review', channel);
    assert.equal(l.confirms(), 0);
  }
});

test('setView: two quick changes: the older result never clears the newer request, in either order', async () => {
  for (const order of [['older', 'newer'], ['newer', 'older']]) {
    for (const olderFails of [false, true]) {
      const saves = { default: deferred(), compact: deferred() };
      let saved = 'default';
      let page = 'default';
      const gate = createReplyGate({ saved: () => saved });
      gate.observe(saved);
      const setView = createViewChange({ gate, flush() {}, apply: v => { page = v; }, save: v => saves[v].promise, saved: () => saved, redraw() {} });
      const older = setView('compact').catch(() => {});
      const newer = setView('default');
      for (const which of order) {
        if (which === 'newer') saves.default.resolve();
        else if (olderFails) saves.compact.reject(new Error('Not saved.'));
        else saves.compact.resolve();
        await tick();
        // The older save was read back as Compact while Default is still on its way.
        if (which === 'older' && order[0] === 'older') {
          saved = 'compact';
          assert.equal(gate.isDefault(), true, 'the newer Default still counts');
          saved = 'default';
        }
      }
      await Promise.all([older, newer]);
      assert.equal(gate.isDefault(), true);
      assert.equal(page, 'default');
    }
  }
});

test('setView, real store: two quick changes end with the gate, the page and the settings agreeing', async () => {
  for (const [first, second] of [['default', 'compact'], ['compact', 'default']]) {
    for (const fail of [null, 1, 2]) {
      const l = live('compact');
      await l.store.refresh();
      let n = 0;
      const save = l.store.mutate;
      const changing = createViewChange({
        gate: l.gate, flush() {}, apply: v => { l.page = v; }, redraw() {},
        save: v => (++n === fail ? save('settings_update', { view: v }).then(() => { throw new Error('Not saved.'); }) : save('settings_update', { view: v })),
        saved: () => viewOf(l.store.get().snapshot.settings),
      });
      const results = await Promise.allSettled([changing(first), changing(second)]);
      assert.equal(results.filter(x => x.status === 'rejected').length, fail ? 1 : 0);
      await l.store.refresh();
      const shown = viewOf(l.store.get().snapshot.settings);
      assert.equal(l.page, shown);
      assert.equal(l.native.view, shown);
      assert.equal(l.gate.isDefault(), shown === 'default', `${first}, ${second}, failing ${fail}`);
    }
  }
});

test('setView: a save that never finishes keeps Default counting, whatever is saved', async () => {
  const gate = createReplyGate({ saved: () => 'compact' });
  const setView = createViewChange({ gate, flush() {}, apply() {}, save: () => new Promise(() => {}), saved: () => 'compact', redraw() {} });
  setView('default');
  await tick();
  assert.equal(gate.isDefault(), true);
  assert.equal(gate.start().mustReview(), true);
});

test('setView: if applying the view throws, the request is still cleared', async () => {
  const gate = createReplyGate({ saved: () => 'compact' });
  let first = true;
  const setView = createViewChange({
    gate, flush() {}, save: async () => {}, saved: () => 'compact', redraw() {},
    apply: () => { if (first) { first = false; throw new Error('No page.'); } },
  });
  await assert.rejects(setView('default'), /No page/);
  assert.equal(gate.isDefault(), false);
});
