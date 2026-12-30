// The window's dialogs (`openModal`): when one that commits something takes a yes. A click or a
// key may be meant for what stood there before, so it takes none until it was left alone a moment.
import test, { afterEach, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { installDocument } from './mini-dom.mjs';
import { openModal, confirmModal } from '../workspace/ui.js';

const document = installDocument();
const settle = () => new Promise(resolve => setImmediate(resolve));
let time = 0;
beforeEach(t => { time = 5000; t.mock.method(performance, 'now', () => time); });
/** Time goes by, and the window draws. */
const pass = ms => { document.draw(); time += ms; };
afterEach(() => { for (const dialog of document.querySelectorAll('dialog')) dialog.close(); });

/** A guarded dialog over the others, and how often it took a yes. */
function guarded(more = {}) {
  let yes = 0;
  const dialog = openModal({ title: 'Delete it?', submit: 'Delete', initialFocus: 'cancel', guard: true, onSubmit: () => { yes++; return false; }, ...more });
  return { dialog, main: dialog.querySelector('[type=submit]'), cancel: dialog.querySelector('.ws-modal-footer [data-modal-close]'), get yes() { return yes; } };
}
/** What a browser says of a press that takes `held` ms: the `detail`-th of a quick row on one spot. */
async function press(el, { detail = 1, held = 0 } = {}) {
  el.fire('mousedown', { detail });
  pass(held);
  el.fire('mouseup', { detail });
  el.click(detail);
  await settle();
}
/** The same of a key on a button: Enter presses it as it goes down, Space as it comes up. */
async function key(el, name, { held = 0 } = {}) {
  const down = el.fire('keydown', { key: name, repeat: false });
  if (name === 'Enter' && !down.defaultPrevented) el.click(0);
  pass(held);
  el.fire('keyup', { key: name });
  if (name === ' ') el.click(0);
  await settle();
}
/** Closes a dialog as a browser does: its `close` event, which the result sends, comes later. */
const closing = dialog => { dialog.removeAttribute('open'); return () => dialog.fire('close'); };
/** A dialog without a guard, and how often it took a yes. */
function plain() {
  let yes = 0;
  const dialog = confirmModal({ title: 'Make notes', text: 'From the transcript.', confirm: 'Make notes', onConfirm: () => { yes++; return false; } });
  return { dialog, main: dialog.querySelector('[type=submit]'), get yes() { return yes; } };
}

test('each_dialog_has_the_name_its_heading_says', () => {
  const names = [guarded({ title: 'Delete it?' }), guarded({ title: 'Let “<b>x</b>” run?' })].map(({ dialog }) => {
    const id = dialog.getAttribute('aria-labelledby');
    // A window reads a name from the first element with that id, in whichever dialog.
    const named = document.querySelectorAll(`#${id}`);
    assert.equal(named.length, 1);
    assert.equal(named[0].closest('dialog') === dialog, true);
    return [named[0].localName, named[0].textContent];
  });
  assert.deepEqual(names, [['h2', 'Delete it?'], ['h2', 'Let “<b>x</b>” run?']]);
});

test('somebody_who_waits_and_presses_once_is_never_held_up', async () => {
  for (const say of [press, (el) => key(el, 'Enter'), (el) => key(el, ' ')]) {
    const d = guarded();
    pass(400);
    await say(d.main);
    assert.equal(d.yes, 1);
    // A long press that began in time is one, too.
    pass(1000);
    await press(d.main, { held: 700 });
    assert.equal(d.yes, 2);
    d.dialog.close();
  }
});

test('presses_that_go_on_from_before_the_dialog_say_no_yes', async () => {
  for (const every of [60, 200, 390]) {
    const d = guarded();
    for (let i = 0; i < 20; i++) { pass(every); await press(d.main); }
    assert.equal(d.yes, 0, `every ${every} ms`);
    // Beside the button they are the same presses.
    pass(390);
    await press(d.dialog.querySelector('h2'));
    pass(390);
    await press(d.main);
    assert.equal(d.yes, 0);
    pass(400);
    await press(d.main);
    assert.equal(d.yes, 1, 'after a moment without one');
    d.dialog.close();
  }
});

test('a_slow_double_click_says_no_yes', async () => {
  // The computer may count two clicks as one double click for longer than the dialog waits.
  const d = guarded();
  for (let detail = 2; detail < 9; detail++) { pass(460); await press(d.main, { detail }); }
  assert.equal(d.yes, 0);
  pass(460);
  await press(d.main);
  assert.equal(d.yes, 1);
});

test('the_wait_begins_when_the_dialog_was_drawn', async () => {
  // The window was busy: the dialog is open for long, and nobody has seen it.
  const d = guarded();
  time += 5000;
  await press(d.main);
  document.draw(1);
  time += 5000;
  await press(d.main);
  assert.equal(d.yes, 0, 'the first frame isn’t on the screen before the next begins');
  pass(45);
  await press(d.main);
  assert.equal(d.yes, 0);
  // Something else comes into it: the frames before that count for nothing.
  pass(1000);
  d.dialog.arm();
  document.draw(1);
  d.dialog.arm();
  document.draw(1);
  time += 1000;
  await press(d.main);
  assert.equal(d.yes, 0);
  // A click made too soon that comes late, because the window was busy again.
  pass(1000);
  d.dialog.arm();
  document.draw();
  time += 1000;
  d.main.fire('mousedown', { detail: 1, timeStamp: time - 800 });
  d.main.click();
  await settle();
  assert.equal(d.yes, 0);
  pass(400);
  d.main.fire('mousedown', { detail: 1, timeStamp: time });
  d.main.click();
  await settle();
  assert.equal(d.yes, 1);
});

test('a_window_nobody_sees_waits_until_it_is_shown_and_no_longer', async () => {
  const d = guarded();
  time += 3_600_000;
  await key(d.main, 'Enter');
  assert.equal(d.yes, 0);
  pass(400);
  await key(d.main, 'Enter');
  assert.equal(d.yes, 1);
});

test('a_press_that_began_too_soon_says_no_yes_when_it_ends', async () => {
  const d = guarded();
  pass(200);
  await press(d.main, { held: 900 });
  assert.equal(d.yes, 0);
  pass(200);
  await key(d.main, ' ', { held: 900 });
  assert.equal(d.yes, 0);
  pass(400);
  await key(d.main, ' ', { held: 900 });
  assert.equal(d.yes, 1);
});

test('keys_that_go_on_from_before_the_dialog_say_no_yes', async () => {
  for (const name of ['Enter', ' ']) {
    const d = guarded();
    for (let i = 0; i < 20; i++) { pass(200); await key(d.main, name); }
    assert.equal(d.yes, 0, JSON.stringify(name));
    pass(400);
    await key(d.main, name);
    assert.equal(d.yes, 1);
    d.dialog.close();
  }
  // Enter held down.
  const d = guarded();
  pass(1000);
  assert.equal(d.main.fire('keydown', { key: 'Enter', repeat: true }).defaultPrevented, true);
});

test('typing_an_address_and_enter_right_after_it_is_a_yes', async () => {
  let got = null;
  const dialog = openModal({
    title: 'Read a web page', submit: 'Read it', guard: true, body: '<input name="url" type="url" required>',
    onSubmit: form => { got = form.get('url'); },
  });
  const field = dialog.querySelector('[name=url]');
  for (const letter of 'https://') { pass(60); field.fire('keydown', { key: letter }); field.type_(field.value + letter); field.fire('keyup', { key: letter }); }
  pass(60);
  field.fire('keydown', { key: 'Enter', repeat: false });
  dialog.querySelector('form').onsubmit({ submitter: null, preventDefault() {} });
  await settle();
  assert.equal(got, 'https://');
});

test('a_dialog_that_comes_back_into_sight_takes_no_yes_at_once', async () => {
  const d = guarded();
  pass(5000);
  const over = guarded({ onSubmit: () => {} });
  pass(400);
  // One double click on a button that stands at the same place in both.
  await press(over.main);
  assert.equal(over.dialog.open, false);
  pass(150);
  await press(d.main, { detail: 2 });
  assert.equal(d.yes, 0);
  pass(200);
  await press(d.main);
  assert.equal(d.yes, 0);
  pass(400);
  await press(d.main);
  assert.equal(d.yes, 1);
  // The same when the other goes by itself, or with Escape.
  const other = guarded();
  pass(5000);
  other.dialog.fire('cancel');
  await settle();
  await key(d.main, 'Enter');
  assert.equal(d.yes, 1);
});

test('a_dialog_without_a_guard_takes_a_yes_at_once_unless_another_lay_over_it', async () => {
  let yes = 0;
  const dialog = confirmModal({ title: 'Stop it?', text: 'The program ends.', confirm: 'Stop', onConfirm: () => { yes++; return false; } });
  const main = dialog.querySelector('[type=submit]');
  await press(main);
  await press(main, { detail: 2 });
  await key(main, 'Enter');
  assert.equal(yes, 3);
  const over = guarded({ onSubmit: () => {} });
  pass(400);
  await press(over.main);
  pass(150);
  await press(main, { detail: 2 });
  assert.equal(yes, 3, 'the rest of a double click on the other');
  pass(400);
  await press(main);
  assert.equal(yes, 4);
});

test('a_dialog_that_opens_as_another_closes_lay_under_nothing_and_takes_a_yes_at_once', async () => {
  // The calendar's event card closes for "Make notes"; its `close` comes when that one is open.
  const closed = closing(plain().dialog);
  const notes = plain();
  closed();
  await press(notes.main);
  assert.equal(notes.yes, 1);
  // The same when the card closes only after the other has opened over it.
  const over = plain();
  closing(notes.dialog)();
  await press(over.main);
  assert.equal(over.yes, 1);
});

test('a_guarded_dialog_that_opens_as_another_closes_waits_from_its_own_opening', async () => {
  const closed = closing(plain().dialog);
  const d = guarded();
  closed();
  await press(d.main);
  assert.equal(d.yes, 0);
  d.dialog.close();
  const late = closing(plain().dialog);
  const next = guarded();
  pass(300);
  await settle();
  late();
  pass(100);
  await press(next.main);
  assert.equal(next.yes, 1, 'the other one’s end is nothing to it');
});

test('of_three_dialogs_the_one_that_comes_back_into_sight_waits', async () => {
  const [low, middle, top] = [plain(), plain(), plain()];
  closing(top.dialog)();
  await press(middle.main);
  assert.equal(middle.yes, 0);
  pass(400);
  await press(middle.main);
  assert.equal(middle.yes, 1);
  // The middle one goes while another opens: the new one lay under nothing, the lowest still does.
  const closed = closing(middle.dialog);
  const next = plain();
  closed();
  await press(next.main);
  assert.equal(next.yes, 1);
  closing(next.dialog)();
  await press(low.main);
  assert.equal(low.yes, 0);
  pass(400);
  await press(low.main);
  assert.equal(low.yes, 1);
});

test('what_a_plugin_opens_lies_over_no_other_dialog', () => {
  // app.js needs a browser; the checks in plugins-checks.mjs see it there.
  const app = readFileSync(new URL('../workspace/app.js', import.meta.url), 'utf8');
  for (const name of ['confirmPluginLink', 'confirmPluginSkill', 'askPluginAddress']) {
    const body = app.slice(app.indexOf(`function ${name}(`), app.indexOf('openModal({', app.indexOf(`function ${name}(`)));
    assert.match(body, /if \(modalOpen\(\)( \|\| recovering)?\) return\b/, name);
  }
});
