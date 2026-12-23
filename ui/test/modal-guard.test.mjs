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
  time += held;
  el.fire('mouseup', { detail });
  el.click(detail);
  await settle();
}
/** The same of a key on a button: Enter presses it as it goes down, Space as it comes up. */
async function key(el, name, { held = 0 } = {}) {
  const down = el.fire('keydown', { key: name, repeat: false });
  if (name === 'Enter' && !down.defaultPrevented) el.click(0);
  time += held;
  el.fire('keyup', { key: name });
  if (name === ' ') el.click(0);
  await settle();
}

test('somebody_who_waits_and_presses_once_is_never_held_up', async () => {
  for (const say of [press, (el) => key(el, 'Enter'), (el) => key(el, ' ')]) {
    const d = guarded();
    time += 400;
    await say(d.main);
    assert.equal(d.yes, 1);
    // A long press that began in time is one, too.
    time += 1000;
    await press(d.main, { held: 700 });
    assert.equal(d.yes, 2);
    d.dialog.close();
  }
});

test('presses_that_go_on_from_before_the_dialog_say_no_yes', async () => {
  for (const every of [60, 200, 390]) {
    const d = guarded();
    for (let i = 0; i < 20; i++) { time += every; await press(d.main); }
    assert.equal(d.yes, 0, `every ${every} ms`);
    // Beside the button they are the same presses.
    time += 390;
    await press(d.dialog.querySelector('h2'));
    time += 390;
    await press(d.main);
    assert.equal(d.yes, 0);
    time += 400;
    await press(d.main);
    assert.equal(d.yes, 1, 'after a moment without one');
    d.dialog.close();
  }
});

test('a_slow_double_click_says_no_yes', async () => {
  // The computer may count two clicks as one double click for longer than the dialog waits.
  const d = guarded();
  for (let detail = 2; detail < 9; detail++) { time += 460; await press(d.main, { detail }); }
  assert.equal(d.yes, 0);
  time += 460;
  await press(d.main);
  assert.equal(d.yes, 1);
});

test('a_press_that_began_too_soon_says_no_yes_when_it_ends', async () => {
  const d = guarded();
  time += 200;
  await press(d.main, { held: 900 });
  assert.equal(d.yes, 0);
  time += 200;
  await key(d.main, ' ', { held: 900 });
  assert.equal(d.yes, 0);
  time += 400;
  await key(d.main, ' ', { held: 900 });
  assert.equal(d.yes, 1);
});

test('keys_that_go_on_from_before_the_dialog_say_no_yes', async () => {
  for (const name of ['Enter', ' ']) {
    const d = guarded();
    for (let i = 0; i < 20; i++) { time += 200; await key(d.main, name); }
    assert.equal(d.yes, 0, JSON.stringify(name));
    time += 400;
    await key(d.main, name);
    assert.equal(d.yes, 1);
    d.dialog.close();
  }
  // Enter held down.
  const d = guarded();
  time += 1000;
  assert.equal(d.main.fire('keydown', { key: 'Enter', repeat: true }).defaultPrevented, true);
});

test('typing_an_address_and_enter_right_after_it_is_a_yes', async () => {
  let got = null;
  const dialog = openModal({
    title: 'Read a web page', submit: 'Read it', guard: true, body: '<input name="url" type="url" required>',
    onSubmit: form => { got = form.get('url'); },
  });
  const field = dialog.querySelector('[name=url]');
  for (const letter of 'https://') { time += 60; field.fire('keydown', { key: letter }); field.type_(field.value + letter); field.fire('keyup', { key: letter }); }
  time += 60;
  field.fire('keydown', { key: 'Enter', repeat: false });
  dialog.querySelector('form').onsubmit({ submitter: null, preventDefault() {} });
  await settle();
  assert.equal(got, 'https://');
});

test('a_dialog_that_comes_back_into_sight_takes_no_yes_at_once', async () => {
  const d = guarded();
  time += 5000;
  const over = guarded({ onSubmit: () => {} });
  time += 400;
  // One double click on a button that stands at the same place in both.
  await press(over.main);
  assert.equal(over.dialog.open, false);
  time += 150;
  await press(d.main, { detail: 2 });
  assert.equal(d.yes, 0);
  time += 200;
  await press(d.main);
  assert.equal(d.yes, 0);
  time += 400;
  await press(d.main);
  assert.equal(d.yes, 1);
  // The same when the other goes by itself, or with Escape.
  const other = guarded();
  time += 5000;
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
  time += 400;
  await press(over.main);
  time += 150;
  await press(main, { detail: 2 });
  assert.equal(yes, 3, 'the rest of a double click on the other');
  time += 400;
  await press(main);
  assert.equal(yes, 4);
});

test('what_a_plugin_opens_lies_over_no_other_dialog', () => {
  // app.js needs a browser; the checks in plugins-checks.mjs see it there.
  const app = readFileSync(new URL('../workspace/app.js', import.meta.url), 'utf8');
  for (const name of ['confirmPluginLink', 'confirmPluginSkill', 'askPluginAddress']) {
    const body = app.slice(app.indexOf(`function ${name}(`), app.indexOf('openModal({', app.indexOf(`function ${name}(`)));
    assert.match(body, /if \(modalOpen\(\) \|\| recovering\) return\b/, name);
  }
});
