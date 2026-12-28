// The window's side of `ctx.codemie` (ui/plugins/codemie.js): the confirm loop between a frame's
// call, Connect's own dialogs and Rust, and the dialogs of the account. Rust and the dialog itself
// are stand-ins; the other dialogs have files of their own (plugin-codemie-*.test.mjs); the bridge's own tests (plugin-bridge.test.mjs) cover the way through the frame.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createCodemieBridge, MAX_CALLS, NEEDS_PAGE } from '../plugins/codemie.js';
import { createCodemieDialogs } from '../plugins/codemie-dialogs.js';
import { shown } from '../plugins/codemie-text.js';
import { facts as real } from './codemie-dialog-facts.mjs';

const REC = { id: 'harbor', name: 'Harbor' };
const settle = () => new Promise(resolve => setTimeout(resolve, 5));
const failed = (code, message = code) => ({ code, message });

/** Rust as a list of answers by op; what it was asked is in `sent` (the bridge's start aside). */
function rust(script) {
  const sent = [];
  const send = async (op, data) => {
    if (op === 'frame_codemie_start') return null;
    sent.push([op, data]);
    const next = script[op]?.shift();
    if (next === undefined) throw failed('server', `unexpected ${op}`);
    const answer = typeof next === 'function' ? await next(data) : next;
    if (answer instanceof Error || (answer?.code && answer?.message)) throw answer;
    return answer;
  };
  return { send, sent };
}

/** `openModal` that keeps what it was given; `last()` is the open dialog. */
function modals() {
  const all = [];
  const openModal = opts => {
    const dialog = { opts, open: true, dataset: {}, arm() {}, close() { if (this.open) { this.open = false; opts.onClose?.(); } } };
    all.push(dialog);
    return dialog;
  };
  /** Presses the dialog's main button as the real one does: a thrown error keeps it open. */
  const submit = async (dialog, fields = {}) => {
    const result = await dialog.opts.onSubmit({ get: k => fields[k] ?? null }, dialog);
    if (result !== false) dialog.close();
  };
  return { openModal, all, last: () => all.at(-1), submit };
}

const confirm = (kind, facts = {}, token = `t-${kind}`) => ({ confirm: { token, kind, facts } });

test('a_call_goes_to_rust_with_the_frames_own_id', async () => {
  const r = rust({ frame_codemie: [{ value: { state: 'out' } }, { value: null }] });
  const bridge = createCodemieBridge({ send: r.send, dialogs: { open: async () => assert.fail('no dialog') } });
  assert.deepEqual(await bridge.call(REC, 'account.get', { id: 'other' }, () => false), { state: 'out' });
  assert.equal(await bridge.call(REC, 'account.get', {}, () => true), null);
  assert.deepEqual(r.sent, [
    ['frame_codemie', { id: 'harbor', op: 'account.get', args: { id: 'other' }, onScreen: false }],
    ['frame_codemie', { id: 'harbor', op: 'account.get', args: {}, onScreen: true }],
  ]);
});

test('the_window_and_rust_agree_which_calls_need_the_page_on_screen', () => {
  const rust = readFileSync(new URL('../../src-tauri/src/plugins/services/codemie/mod.rs', import.meta.url), 'utf8');
  const [, ops] = rust.match(/\nconst OPS: &\[Op\] = &\[\n([^]*?)\n\];/);
  const rows = [...ops.matchAll(/^ {4}op\("([\w.]+)", .+, (true|false)\),$/gm)];
  assert.equal(rows.length, ops.match(/\bop\(/g).length);
  assert.deepEqual([...NEEDS_PAGE].sort(), rows.filter(([, , needs]) => needs === 'true').map(([, name]) => name).sort());
});

test('a_dialog_shows_rusts_facts_and_its_choice_goes_back_with_the_token', async () => {
  const r = rust({
    frame_codemie: [confirm('sign_out', { name: 'Mira Holt' })],
    frame_codemie_peek: [{ value: { more: 1 } }],
    frame_codemie_answer: [{ value: { state: 'out' } }],
  });
  const asked = [];
  const dialogs = {
    open: async (kind, facts, { peek }) => {
      asked.push([kind, facts, await peek({ what: 1 })]);
      return true;
    },
  };
  const bridge = createCodemieBridge({ send: r.send, dialogs });
  assert.deepEqual(await bridge.call(REC, 'account.signOut', {}, () => true), { state: 'out' });
  assert.deepEqual(asked, [['sign_out', { name: 'Mira Holt' }, { value: { more: 1 } }]]);
  assert.deepEqual(r.sent.slice(1), [
    ['frame_codemie_peek', { id: 'harbor', token: 't-sign_out', ask: { what: 1 } }],
    ['frame_codemie_answer', { id: 'harbor', token: 't-sign_out', choice: true }],
  ]);
});

test('a_cancelled_dialog_is_told_to_rust_and_the_call_fails_as_cancelled', async () => {
  for (const no of [null, undefined]) {
    const r = rust({ frame_codemie: [confirm('sign_in')], frame_codemie_answer: [failed('cancelled', 'Cancelled')] });
    const bridge = createCodemieBridge({ send: r.send, dialogs: { open: async () => no } });
    await assert.rejects(bridge.call(REC, 'account.signIn', {}, () => true), { code: 'cancelled' });
    assert.deepEqual(r.sent[1], ['frame_codemie_answer', { id: 'harbor', token: 't-sign_in', choice: null }]);
  }
  // A dialog that can't be shown gives its token back too, so the next call isn't `busy`.
  const r = rust({ frame_codemie: [confirm('from_the_future')], frame_codemie_answer: [failed('cancelled')] });
  const { openModal } = modals();
  const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal }) });
  await assert.rejects(bridge.call(REC, 'account.signIn', {}, () => true), /can’t show/);
  assert.deepEqual(r.sent[1], ['frame_codemie_answer', { id: 'harbor', token: 't-from_the_future', choice: null }]);
});

test('a_33rd_call_at_once_is_over_the_limit', async () => {
  const waiting = [];
  const send = op => (op === 'frame_codemie_start' ? Promise.resolve() : new Promise(resolve => waiting.push(resolve)));
  const bridge = createCodemieBridge({ send, dialogs: { open: async () => null } });
  assert.equal(MAX_CALLS, 32);
  const calls = Array.from({ length: 32 }, () => bridge.call(REC, 'account.get', {}, () => true));
  await assert.rejects(bridge.call(REC, 'account.get', {}, () => true), { code: 'limit' });
  await settle();
  assert.equal(waiting.length, 32, 'it never reached Rust');
  // Another frame has its own places.
  const other = bridge.call({ id: 'other', name: 'Other' }, 'account.get', {}, () => true);
  await settle();
  waiting.splice(0).forEach(resolve => resolve({ value: 1 }));
  await Promise.all([...calls, other]);
  // Free again, after failures too.
  const again = bridge.call(REC, 'account.get', {}, () => true);
  await settle();
  waiting.shift()({ value: 2 });
  assert.equal(await again, 2);
  const broken = createCodemieBridge({ send: async () => { throw failed('server'); }, dialogs: {} });
  for (let i = 0; i < 40; i++) await assert.rejects(broken.call(REC, 'x', {}, () => true), { code: 'server' });
});

test('a_sign_in_goes_from_the_address_to_the_browser_to_the_name', async () => {
  let arrive;
  const r = rust({
    frame_codemie: [confirm('sign_in', real('sign_in:again'))],
    frame_codemie_peek: [
      failed('bad', 'Type the server’s address only'),
      { value: { address: 'https://codemie.example.com' } },
      () => new Promise(resolve => { arrive = resolve; }),
    ],
    frame_codemie_answer: [
      confirm('sign_in_wait', KINDS.sign_in_wait),
      { value: { state: 'in' } },
    ],
  });
  const m = modals();
  const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal: m.openModal }) });
  const call = bridge.call(REC, 'account.signIn', {}, () => true);
  await settle();
  // The address: prefilled, and a wrong one is said while the dialog is still open.
  const address = m.last();
  assert.match(address.opts.body, /value="https:\/\/codemie\.example\.com"/);
  assert.match(address.opts.body, /codemie plugin/);
  await assert.rejects(m.submit(address, { address: 'nowhere/x' }), { message: 'Type the server’s address only' });
  assert.equal(address.open, true);
  await m.submit(address, { address: ' codemie.example.com ' });
  await settle();
  assert.deepEqual(r.sent.slice(1, 4), [
    ['frame_codemie_peek', { id: 'harbor', token: 't-sign_in', ask: { address: 'nowhere/x' } }],
    ['frame_codemie_peek', { id: 'harbor', token: 't-sign_in', ask: { address: 'codemie.example.com' } }],
    ['frame_codemie_answer', { id: 'harbor', token: 't-sign_in', choice: { address: 'https://codemie.example.com' } }],
  ]);
  // Waiting: no button but Cancel, and it goes on by itself.
  const wait = m.last();
  assert.ok(wait !== address, 'a dialog of its own');
  assert.equal(wait.opts.submit, '');
  assert.match(wait.opts.body, /codemie\.example\.com/);
  assert.deepEqual(r.sent[4], ['frame_codemie_peek', { id: 'harbor', token: 't-sign_in_wait', ask: { wait: true } }]);
  arrive(confirm('identity', real('identity:other')));
  await settle();
  assert.equal(wait.open, false);
  const who = m.last();
  assert.match(who.opts.body, /Noor Vale/);
  assert.match(who.opts.body, /noor@example\.com/);
  assert.match(who.opts.body, /not the account/);
  await m.submit(who);
  assert.deepEqual(await call, { state: 'in' });
  assert.equal(r.sent.length, 6, 'the waiting dialog itself is never answered');
  assert.deepEqual(r.sent[5], ['frame_codemie_answer', { id: 'harbor', token: 't-identity', choice: true }]);
});

test('waiting_for_the_browser_ends_when_closed_and_when_the_time_is_over', async () => {
  const waiting = script => {
    const r = rust({ frame_codemie: [confirm('sign_in_wait', KINDS.sign_in_wait)], ...script });
    const m = modals();
    const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal: m.openModal }) });
    return { r, m, call: bridge.call(REC, 'account.signIn', {}, () => true) };
  };
  // Closed: Rust is told, and the wait it cuts off troubles nobody.
  let cutOff;
  const closed = waiting({
    frame_codemie_peek: [() => new Promise((_, reject) => { cutOff = reject; })],
    frame_codemie_answer: [() => { cutOff(failed('cancelled')); return failed('cancelled', 'Cancelled'); }],
  });
  await settle();
  closed.m.last().close();
  await assert.rejects(closed.call, { code: 'cancelled' });
  assert.deepEqual(closed.r.sent.at(-1), ['frame_codemie_answer', { id: 'harbor', token: 't-sign_in_wait', choice: null }]);
  // Two minutes over: the dialog goes, and the call says so.
  const late = waiting({ frame_codemie_peek: [failed('slow', 'Try again')], frame_codemie_answer: [failed('not_found')] });
  await assert.rejects(late.call, { code: 'slow', message: 'Try again' });
  assert.equal(late.m.last().open, false);
});

test('not_me_goes_back_to_waiting', async () => {
  const r = rust({
    frame_codemie: [confirm('identity', real('identity', { email: null }))],
    frame_codemie_answer: [confirm('sign_in_wait', KINDS.sign_in_wait), failed('cancelled')],
    frame_codemie_peek: [() => new Promise(() => {})],
  });
  const m = modals();
  const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal: m.openModal }) });
  const call = bridge.call(REC, 'account.signIn', {}, () => true);
  await settle();
  assert.doesNotMatch(m.last().opts.body, /not the account|null|\(\)/);
  m.last().close();
  await settle();
  assert.equal(m.all.length, 2);
  assert.equal(m.last().opts.submit, '');
  m.last().close();
  await assert.rejects(call, { code: 'cancelled' });
});

test('the_bridge_says_that_the_window_started_before_any_call', async () => {
  let started;
  const sent = [];
  const send = (op, data) => {
    sent.push([op, data]);
    return op === 'frame_codemie_start' ? new Promise((_, reject) => { started = reject; }) : Promise.resolve({ value: 1 });
  };
  const bridge = createCodemieBridge({ send, dialogs: {} });
  assert.deepEqual(sent, [['frame_codemie_start', {}]]);
  const call = bridge.call(REC, 'account.get', {}, () => true);
  await settle();
  assert.equal(sent.length, 1, 'a dialog of this window can’t be taken for one of the last');
  started(failed('storage_unavailable', 'Your data folder isn’t open'));
  await assert.rejects(call, { code: 'storage_unavailable' });
});

test('a_start_rust_refused_is_said_again_before_the_next_call', async () => {
  // Connect was moving its data folder when the window was loaded again: Rust refuses everything,
  // and still has the last window's dialog open.
  let moving = true;
  const sent = [];
  const send = async op => {
    sent.push(op);
    if (moving) throw failed('busy', 'Connect is changing its data folder.');
    return { value: 1 };
  };
  const bridge = createCodemieBridge({ send, dialogs: {} });
  await settle();
  await assert.rejects(bridge.call(REC, 'account.get', {}, () => true), { code: 'busy' });
  assert.deepEqual(sent, ['frame_codemie_start', 'frame_codemie_start'], 'no call goes ahead of it');
  // The move is over (or it failed): the dialog is closed first, once.
  moving = false;
  assert.deepEqual(await Promise.all([bridge.call(REC, 'x', {}, () => true), bridge.call(REC, 'y', {}, () => true)]), [1, 1]);
  assert.equal(await bridge.call(REC, 'z', {}, () => true), 1);
  assert.deepEqual(sent.slice(2), ['frame_codemie_start', 'frame_codemie', 'frame_codemie', 'frame_codemie']);
});

test('a_dialog_that_comes_after_cancel_is_answered_no', async () => {
  // The browser came back just when the user closed the waiting dialog: Rust has the next one open.
  let arrive;
  const r = rust({
    frame_codemie: [confirm('sign_in_wait', KINDS.sign_in_wait)],
    frame_codemie_peek: [() => new Promise(resolve => { arrive = resolve; })],
    frame_codemie_answer: [
      failed('not_found', 'This question isn’t open any more'),
      confirm('sign_in_wait', KINDS.sign_in_wait, 't-again'),
      failed('cancelled'),
    ],
  });
  const m = modals();
  const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal: m.openModal }) });
  const call = bridge.call(REC, 'account.signIn', {}, () => true);
  await settle();
  m.last().close();
  await assert.rejects(call, { code: 'cancelled' });
  arrive(confirm('identity', KINDS.identity));
  await settle();
  assert.equal(m.all.length, 1, 'nobody is asked any more');
  assert.deepEqual(r.sent.slice(2).map(([op, d]) => [op, d.token, d.choice]), [
    ['frame_codemie_answer', 't-sign_in_wait', null],
    ['frame_codemie_answer', 't-identity', null],
    ['frame_codemie_answer', 't-again', null],
  ]);
});

test('a_dialog_goes_with_the_page_that_asked', async () => {
  let late;
  const r = rust({
    frame_codemie: [confirm('sign_out', KINDS.sign_out, 't-1'), () => new Promise(resolve => { late = resolve; }), confirm('sign_out', KINDS.sign_out, 't-3')],
    frame_codemie_answer: [failed('not_found'), failed('cancelled'), { value: 'out' }],
  });
  const m = modals();
  const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal: m.openModal }), now: () => 5000 });
  const call = bridge.call(REC, 'account.signOut', {}, () => true);
  await settle();
  // Another frame's end leaves it alone.
  bridge.end({ id: 'other' });
  assert.equal(m.last().open, true);
  bridge.end(REC);
  assert.equal(m.last().open, false);
  await assert.rejects(call, { code: 'cancelled' });
  // Its call that comes to a dialog only after that: nobody is asked.
  const second = bridge.call(REC, 'account.signOut', {}, () => true);
  await settle();
  bridge.end(REC);
  late(confirm('sign_out', KINDS.sign_out, 't-2'));
  await assert.rejects(second, { code: 'cancelled' });
  assert.equal(m.all.length, 1);
  assert.deepEqual(r.sent.filter(([op]) => op === 'frame_codemie_answer').map(([, d]) => [d.token, d.choice]), [['t-1', null], ['t-2', null]]);
  // The user cancelled nothing, so the page loaded in its place may ask at once.
  const third = bridge.call(REC, 'account.signOut', {}, () => true);
  await settle();
  assert.equal(m.all.length, 2);
  await m.submit(m.last());
  assert.equal(await third, 'out');
});

test('only_the_first_question_of_a_call_needs_its_page_on_screen', async () => {
  // The browser is in front while somebody signs in, and Connect may show another page under the dialog.
  let shown = true;
  let arrive;
  const r = rust({
    frame_codemie: [confirm('sign_in', KINDS.sign_in), () => { shown = false; return confirm('sign_in', KINDS.sign_in, 't-late'); }, confirm('sign_out', KINDS.sign_out)],
    frame_codemie_peek: [{ value: { address: 'https://codemie.example.com' } }, () => new Promise(resolve => { arrive = resolve; })],
    frame_codemie_answer: [confirm('sign_in_wait', KINDS.sign_in_wait), { value: 'in' }, confirm('sign_in_wait', KINDS.sign_in_wait, 't-more'), failed('not_found'), { value: 'out' }],
  });
  const m = modals();
  const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal: m.openModal }), now: () => 5000 });
  const ask = op => { const call = bridge.call(REC, op, {}, () => shown); call.catch(() => {}); return call; };
  const signIn = ask('account.signIn');
  await settle();
  shown = false;
  await m.submit(m.last(), { address: 'codemie.example.com' });
  await settle();
  assert.equal(m.last().opts.title, 'Waiting for your browser');
  arrive(confirm('identity', KINDS.identity));
  await settle();
  assert.equal(m.last().opts.title, 'Is this you?');
  await m.submit(m.last());
  assert.equal(await signIn, 'in');
  // Left before the first one: a no to it and to what follows, whatever Rust closed by itself.
  shown = true;
  await assert.rejects(ask('account.signIn'), { code: 'cancelled', message: 'Cancelled' });
  assert.equal(m.all.length, 3, 'no dialog');
  assert.deepEqual(r.sent.slice(-2).map(([, d]) => [d.token, d.choice]), [['t-late', null], ['t-more', null]]);
  // That was no answer of the user's: back on the page, the next question comes at once.
  shown = true;
  const signOut = ask('account.signOut');
  await settle();
  assert.equal(m.all.length, 4);
  await m.submit(m.last());
  assert.equal(await signOut, 'out');
});

test('right_after_a_cancel_the_next_question_is_a_no_that_says_why', async () => {
  let time = 1_000_000;
  let shown = true;
  const asks = { frame_codemie: [], frame_codemie_answer: [] };
  const r = rust(asks);
  const m = modals();
  const bridge = createCodemieBridge({ send: r.send, dialogs: createCodemieDialogs({ openModal: m.openModal }), now: () => time });
  const ask = async (rec = REC) => {
    asks.frame_codemie.push(confirm('sign_out', KINDS.sign_out, `t-${r.sent.length}`));
    asks.frame_codemie_answer.push(failed('cancelled'));
    const call = bridge.call(rec, 'account.signOut', {}, () => shown);
    call.catch(() => {});
    await settle();
    return call;
  };
  const cancelled = async () => {
    const call = ask();
    await settle();
    m.last().close();
    await assert.rejects(call, { code: 'cancelled' });
  };
  await cancelled();
  assert.equal(m.all.length, 1);
  time += 1999;
  // Not as if the user had said this no, too: somebody who closed the dialog by mistake would press a dead button.
  await assert.rejects(ask(), { code: 'busy', message: 'Connect asks nothing right after you closed a question. Try again' });
  assert.equal(m.all.length, 1, 'no dialog');
  assert.equal(r.sent.at(-1)[1].choice, null, 'and Rust has its token back');
  // Who has left the page is told nothing.
  shown = false;
  await assert.rejects(ask(), { code: 'cancelled' });
  shown = true;
  // A call that needs no dialog isn't held up, nor is another frame.
  asks.frame_codemie.push({ value: 7 });
  assert.equal(await bridge.call(REC, 'account.get', {}, () => true), 7);
  const other = ask({ id: 'other', name: 'Other' });
  await settle();
  assert.equal(m.all.length, 2);
  m.last().close();
  await assert.rejects(other, { code: 'cancelled' });
  // Two seconds after the user's own no, whatever was refused since.
  time += 1;
  await cancelled();
  assert.equal(m.all.length, 3);
});

const KINDS = Object.fromEntries(['sign_in', 'sign_in_wait', 'identity', 'sign_out'].map(kind => [kind, real(kind)]));

test('every_dialog_is_guarded_and_starts_on_cancel', async () => {
  for (const [kind, facts] of Object.entries(KINDS)) {
    const m = modals();
    const open = createCodemieDialogs({ openModal: m.openModal }).open(kind, facts, { peek: () => new Promise(() => {}) });
    const { guard, initialFocus, cancel, title } = m.last().opts;
    assert.equal(guard, true, kind);
    assert.equal(initialFocus, 'cancel', kind);
    assert.ok(cancel, kind);
    assert.ok(title, kind);
    m.last().close();
    assert.equal(await open, null, kind);
  }
  // While Connect can't ask (its recovery page), the answer is no.
  const m = modals();
  const dialogs = createCodemieDialogs({ openModal: m.openModal, canAsk: () => false });
  assert.equal(await dialogs.open('sign_out', KINDS.sign_out, { peek: async () => null }), null);
  assert.equal(m.all.length, 0);
});

test('hidden_characters_in_a_fact_are_shown', () => {
  assert.equal(shown('a\u202eb'), 'a\\u{202e}b');
  assert.equal(shown('a\u200b\u200d\u2066\ufeff\u00ad\u0000\n\u0085'), 'a\\u{200b}\\u{200d}\\u{2066}\\u{feff}\\u{ad}\\u{0}\\u{a}\\u{85}');
  assert.equal(shown('\u{e0041}\u3164\ud800'), '\\u{e0041}\\u{3164}\\u{d800}');
  assert.equal(shown('Zoë “Holt” <b>&\'"'), 'Zoë “Holt” &lt;b&gt;&amp;&#39;&quot;');
  assert.equal(shown('日本 🙂'), '日本 🙂');
  assert.equal(shown(null), '');
  // In every fact of every dialog.
  const evil = '<img src=x>\u202e';
  for (const [kind, facts] of Object.entries(KINDS)) {
    const m = modals();
    const bad = Object.fromEntries(Object.entries(facts).map(([k, v]) => [k, typeof v === 'boolean' ? v : evil]));
    createCodemieDialogs({ openModal: m.openModal }).open(kind, bad, { peek: () => new Promise(() => {}) });
    const { body, title, subtitle = '' } = m.last().opts;
    assert.ok(body.includes('&lt;img src=x&gt;\\u{202e}'), kind);
    assert.ok(!`${title}${subtitle}${body}`.includes('\u202e') && !body.includes('<img'), kind);
    m.last().close();
  }
});
