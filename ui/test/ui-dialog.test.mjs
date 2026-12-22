import { test } from 'node:test';
import assert from 'node:assert/strict';

globalThis.FormData = class FakeFormData {};
const { wireDialog } = await import('../workspace/ui.js');

function fakeDialog({ controls = [] } = {}) {
  const listeners = {};
  const commit = [{ disabled: false }, { disabled: false }];
  const closers = [{}, {}];
  const form = { elements: controls, querySelector: () => commit[0], querySelectorAll: () => commit };
  const dialog = {
    open: true,
    closed: 0,
    addEventListener: (type, fn) => { (listeners[type] ||= []).push(fn); },
    querySelectorAll: () => closers,
    close() { dialog.open = false; dialog.closed++; },
    remove() {},
  };
  dialog.querySelector = sel => (sel === 'form' ? form : { textContent: '' });
  const fire = (type, ev = {}) => (listeners[type] || []).forEach(fn => fn({ preventDefault() {}, ...ev }));
  return { dialog, form, commit, closers, fire };
}
const tick = () => new Promise(r => setImmediate(r));

test('the editor panel (`hold`): a second submit while the first is pending is ignored and commit buttons are disabled', async () => {
  const { dialog, form, commit } = fakeDialog();
  let calls = 0;
  let release;
  wireDialog(dialog, { onSubmit: () => { calls++; return new Promise(r => { release = r; }); }, onClose() {}, hold: true, commitSelector: '[data-commit]' });
  const first = form.onsubmit({ preventDefault() {} });
  const second = form.onsubmit({ preventDefault() {} });
  await second;
  assert.equal(calls, 1);
  assert.deepEqual(commit.map(b => b.disabled), [true, true]);
  release(false);
  await first;
  assert.deepEqual(commit.map(b => b.disabled), [false, false]);
});

for (const veto of [false, Promise.resolve(false)]) {
  test(`beforeClose returning ${veto === false ? 'false' : 'a Promise of false'} vetoes Escape, Close and backdrop`, async () => {
    const { dialog, closers, fire } = fakeDialog();
    wireDialog(dialog, { onSubmit() {}, onClose() {}, beforeClose: () => veto });
    fire('cancel');
    closers[0].onclick();
    fire('mousedown', { target: dialog });
    await tick();
    assert.equal(dialog.closed, 0);
  });
}

test('beforeClose returning true lets Escape close', async () => {
  const { dialog, fire } = fakeDialog();
  wireDialog(dialog, { onSubmit() {}, onClose() {}, beforeClose: () => true });
  fire('cancel');
  await tick();
  assert.equal(dialog.closed, 1);
});

test('validate:false submits with an invalid control present', async () => {
  const invalid = { willValidate: true, checkValidity: () => false, validationMessage: 'bad', focus() {} };
  const { dialog, form } = fakeDialog({ controls: [invalid] });
  let calls = 0;
  wireDialog(dialog, { onSubmit: () => { calls++; return false; }, onClose() {}, validate: false });
  await form.onsubmit({ preventDefault() {} });
  assert.equal(calls, 1);
});

test('an openModal dialog keeps its behaviour: only the submitter is held off and a second submit is not ignored', async () => {
  const { dialog, form, commit } = fakeDialog();
  let calls = 0;
  const releases = [];
  wireDialog(dialog, { onSubmit: () => { calls++; return new Promise(r => { releases.push(r); }); }, onClose() {} });
  const first = form.onsubmit({ preventDefault() {}, submitter: commit[1] });
  assert.deepEqual(commit.map(b => b.disabled), [false, true], 'the submitter alone');
  const second = form.onsubmit({ preventDefault() {}, submitter: commit[0] });
  assert.equal(calls, 2, 'no pending guard');
  releases.forEach(r => r(false));
  await Promise.all([first, second]);
  assert.deepEqual(commit.map(b => b.disabled), [false, false]);
});
