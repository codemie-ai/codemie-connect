// Connect's dialogs for CodeMie's chats and tools, and what holds for every dialog of
// `ctx.codemie` (ui/plugins/codemie-dialogs.js). All people, chats and servers are invented.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { show, settle, failed, document, clock, above, THEIRS } from './codemie-dialog-harness.mjs';
import { sameElement } from './mini-dom.mjs';
import { FACTS, ENDLESS } from './codemie-dialog-facts.mjs';
import { createCodemieBridge } from '../plugins/codemie.js';
import { createCodemieDialogs } from '../plugins/codemie-dialogs.js';
import { openModal } from '../workspace/ui.js';

const HOSTILE = '<img src=x onerror="window.pwned=1"><img/src=x>\u202e';
const facts = (kind, more = {}) => ({ ...structuredClone(FACTS[kind]), ...more });
const calls = (...changes) => facts('tools').calls.map((c, i) => ({ ...c, ...changes[i] }));

// ------------------------------------------------------------------ every dialog

test('every_dialog_starts_on_cancel_takes_no_yes_at_once_and_closes_with_escape', async () => {
  for (const kind of Object.keys(FACTS)) {
    const before = document.createElement('button');
    before.focus();
    const d = show(kind, facts(kind), { peek: () => new Promise(() => {}), early: true });
    assert.equal(d.dialog.querySelectorAll('.ws-modal-footer [data-modal-close]').length, 1, kind);
    sameElement(document.activeElement, d.dialog.querySelector('.ws-modal-footer [data-modal-close]'), kind);
    // A click meant for the page, or Enter held down.
    if (d.main) { d.main.disabled = false; await d.submit(); }
    assert.equal(d.dialog.open, true, `${kind} took a yes at once`);
    d.dialog.fire('cancel');
    await settle();
    assert.equal(await d.choice, null, kind);
    sameElement(document.activeElement, before, `${kind}: the focus comes back`);
    assert.equal(document.querySelectorAll('dialog').length, 0);
  }
});

test('a_dialog_closes_when_the_page_that_asked_goes', async () => {
  for (const kind of Object.keys(FACTS)) {
    const d = show(kind, facts(kind), { peek: () => new Promise(() => {}) });
    d.page.abort();
    assert.equal(await d.choice, null, kind);
    assert.equal(document.querySelectorAll('dialog').length, 0);
  }
});

/** Every string in `value`, but Connect's own words, made `evil`; and where each stood. */
const OWN = { kind: true, policy: true, now: true, why: true, change: true };
let nth = 0;
const spoil = value => (typeof value === 'string' ? `${HOSTILE}${nth++}` : Array.isArray(value) ? value.map(spoil)
  : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, OWN[k] && typeof v === 'string' ? v : spoil(v)])) : value);
const strings = value => (typeof value === 'string' ? 1 : value && typeof value === 'object' ? Object.entries(value).reduce((n, [k, v]) => n + (OWN[k] ? 0 : strings(v)), 0) : 0);

test('nothing_somebody_else_wrote_is_html_hidden_or_in_the_look_of_connects_words', async () => {
  for (const kind of Object.keys(FACTS)) {
    const evil = spoil(facts(kind));
    const d = show(kind, evil, { peek: () => new Promise(() => {}) });
    const { dialog } = d;
    assert.equal(dialog.querySelectorAll('img').length, 0, kind);
    assert.ok(!dialog.textContent.includes('\u202e'), kind);
    const said = dialog.querySelectorAll('.ws-cm-said, .ws-cm-text').filter(el => el.textContent.includes('\\u{202e}'));
    assert.ok(said.length >= Math.min(1, strings(evil)), `${kind} doesn’t show it`);
    // Without what is set apart as somebody else's, nothing of it is left, in any attribute either.
    const labels = dialog.all.flatMap(el => [...el.attrs].filter(([k]) => k !== 'value').map(([, v]) => v));
    said.forEach(el => el.remove());
    assert.ok(!dialog.textContent.includes('onerror'), `${kind}: ${dialog.textContent}`);
    for (const label of labels) assert.ok(!label.includes('\u202e'), `${kind}: ${label}`);
    assert.ok(!dialog.querySelector('h2').textContent.includes('onerror'), kind);
    d.close();
  }
});

test('a_fact_of_another_type_is_no_dialog_with_a_hole_in_it', async () => {
  for (const kind of Object.keys(FACTS)) {
    for (const key of Object.keys(FACTS[kind])) {
      for (const wrong of [undefined, { a: 1 }, 'neither', [7]]) {
        // A text may say anything.
        if (wrong === 'neither' && typeof FACTS[kind][key] === 'string' && !OWN[key]) continue;
        if (wrong === 'neither' && ['chat', 'by', 'about', 'name', 'address', 'email'].includes(key)) continue;
        // A line that can't be read is said in the list itself.
        if (Array.isArray(wrong) && ['tools', 'unasked'].includes(key)) continue;
        const d = show(kind, facts(kind, { [key]: wrong }));
        d.dialog?.close();
        await assert.rejects(d.choice, { code: 'server', message: /can’t show/ }, `${kind}.${key} = ${JSON.stringify(wrong)}`);
        assert.equal(document.querySelectorAll('dialog').length, 0);
      }
    }
  }
  for (const wrong of [{ call: '1' }, { tool: null }, { input: 5 }, { cut: 'no' }, { helper: undefined }, { helper: 1 }, { missing: undefined }, { script: 1 }]) {
    await assert.rejects(show('tools', facts('tools', { calls: calls({}, wrong) })).choice, /can’t show/, JSON.stringify(wrong));
  }
  // Two calls with one number: a yes to one would be a yes to the other.
  await assert.rejects(show('tools', facts('tools', { calls: calls({ call: 1 }) })).choice, /can’t show/);
  await assert.rejects(show('tools', facts('tools', { calls: [] })).choice, /can’t show/);
  // Skills: a file listed twice, none at all, no word on where it goes, a change nobody knows.
  const files = FACTS.skill_update.files;
  for (const [kind, more] of [['skill_install', { files: [] }], ['skill_install', { files: [files[0], files[0]] }], ['skill_update', { files: [{ ...files[0], change: 'moved' }] }],
    ['skill_update', { files: [{ ...files[0], script: undefined }] }], ['skill_update', { folders: [] }], ['skill_remove', { folders: [] }]]) {
    await assert.rejects(show(kind, facts(kind, more)).choice, /can’t show/, JSON.stringify(more));
  }
});

test('a_long_name_pushes_none_of_connects_words_away', () => {
  const kinds = {
    identity: { name: ENDLESS, email: ENDLESS }, sign_out: { name: ENDLESS }, policy: { chat: ENDLESS, assistant: ENDLESS }, chat_clear: { name: ENDLESS }, chat_delete: { name: ENDLESS }, chat_share: { name: ENDLESS },
    tools: { chat: ENDLESS, assistant: ENDLESS }, tools_unasked: { assistant: ENDLESS },
  };
  for (const [kind, names] of Object.entries(kinds)) {
    const d = show(kind, facts(kind, names));
    const sentences = d.all('.ws-modal-text, .ws-warning').map(el => el.textContent);
    assert.ok(sentences.some(words => /Harbor (\\u\{200[bc]\})+… 28\d more characters/.test(words)), `${kind}: ${d.text()}`);
    for (const words of sentences) assert.ok(words.length < 550, `${kind}: ${words.length} characters: ${words}`);
    d.close();
  }
  // What is wrong with who signed in comes before the name they gave themselves.
  const d = show('identity', facts('identity', { other: true }));
  assert.match(d.text(), /\nThis is not the account you used in Connect last time\.[^\n]*\nContinue as Mira Holt \(mira@example\.com\) on https:\/\/codemie\.example\.com\?/);
  d.close();
});

// ------------------------------------------------------------------ tools

test('what_a_yes_to_calls_rests_on_stands_before_them', () => {
  const d = show('tools', facts('tools', { unasked: [{ kind: 'mcp', name: 'tides' }] }));
  const top = above(d.dialog, '.ws-cm-calls');
  for (const words of [
    /Calls without a tick are refused when you allow others/, /CodeMie doesn’t say where these tools come from/,
    /Once the answer goes on, these can run without asking you:\s*tides \(MCP server\)/,
  ]) assert.match(top, words);
  // To let all tools run isn't what is offered first. What that means stands before its box, not after it.
  assert.doesNotMatch(top, /Let all tools run|later messages/);
  const box = above(d.dialog, '[data-whole]');
  assert.match(box, /Allow call 3\s+The box below is only for this assistant, and only for messages you send with this plugin\. It covers later messages too, whatever the tools are given, until you change it, clear the chat or sign out\. Connect still asks before a script that can use other tools\.\s*$/);
  const hint = d.dialog.querySelector(`#${d.box('Let all tools run in this chat').getAttribute('aria-describedby')}`);
  assert.match(hint.textContent, /It covers later messages too/);
  // What a script can do stands before what it was given.
  const script = d.all('.ws-cm-call')[2];
  assert.match(above(script, '.ws-cm-given'), /run_script\s*This script can use the assistant’s other tools without asking you/);
  d.close();
  const unknown = show('tools', facts('tools', { unasked: [] }));
  assert.match(above(unknown.dialog, '.ws-cm-calls'), /tools can run without asking you\. Connect can’t say which/);
  unknown.close();
});

test('no_box_moves_when_the_last_call_is_ticked', async () => {
  const d = show('tools', facts('tools'));
  const why = d.dialog.querySelector('[data-part="whole-why"]');
  for (const n of [1, 2, 3]) await d.tick(`Allow call ${n}`);
  assert.deepEqual([why.hidden, why.style.visibility], [false, 'hidden'], 'its line stays, or a dialog scrolled to its end would get shorter and move under the pointer');
  await d.tick('Allow call 2');
  assert.equal(why.style.visibility, '');
  d.close();
});

test('a_list_of_tools_scrolls_and_the_keyboard_can_reach_it', () => {
  const unasked = [{ kind: 'mcp', name: 'tides' }];
  for (const [d, label] of [[show('tools', facts('tools', { unasked })), 'These can run without asking you'], [show('tools_unasked', facts('tools_unasked')), 'What can bring tools']]) {
    const list = d.dialog.querySelector('.ws-cm-lines');
    assert.deepEqual(['tabindex', 'role', 'aria-label'].map(name => list.getAttribute(name)), ['0', 'list', label]);
    d.close();
  }
  const css = readFileSync(new URL('../workspace/workspace.css', import.meta.url), 'utf8');
  assert.match(css, /\.ws-cm-lines\{[^}]*max-height:143px;overflow:auto/);
  assert.match(css, /\.ws-cm-lines:focus-visible/);
});

test('a_call_is_shown_with_its_real_name_its_arguments_and_who_calls_it', () => {
  const d = show('tools', facts('tools'));
  const [mail, issue, search] = d.all('.ws-cm-call').map(el => el.textContent);
  assert.match(mail, /Call 1: send_mail/);
  assert.match(mail, /"to": "mira@example\.com"/);
  assert.doesNotMatch(mail, /Harbor guide/, 'the dialog says that one once');
  // A helper is another assistant than the one of the chat.
  assert.match(issue, /Create Issue/);
  assert.match(issue, /asked for by the helper Courier/);
  assert.doesNotMatch(mail + search, /helper/);
  assert.match(issue, /CodeMie doesn’t say the tool’s exact name/);
  assert.doesNotMatch(mail, /exact name/);
  assert.match(search, /run_script/);
  assert.match(search, /This script can use the assistant’s other tools without asking you/);
  const text = d.text();
  assert.match(text, /Harbor guide/);
  assert.match(text, /Release notes/);
  assert.equal(text.match(/CodeMie doesn’t say where these tools come from/g).length, 1);
  assert.equal(text.match(/CodeMie runs calls it takes for safe in any case, also after a no/g).length, 1);
  assert.doesNotMatch(text, /token|smart|auto/);
  d.close();
  // A chat CodeMie hasn't named yet, one call.
  const one = show('tools', facts('tools', { chat: null, calls: calls().slice(0, 1) }));
  assert.doesNotMatch(one.text(), /null/);
  assert.match(one.text(), /CodeMie doesn’t say where this tool comes from/);
  assert.match(one.main.textContent, /Allow 0 of 1/);
  one.close();
});

test('a_helper_with_the_name_of_the_assistant_is_named_as_a_helper', () => {
  for (const [helper, says] of [['Harbor guide', /asked for by the helper Harbor guide/], ['', /asked for by a helper that CodeMie doesn’t name/], [' \n', /asked for by a helper that CodeMie doesn’t name/]]) {
    const d = show('tools', facts('tools', { calls: calls({ helper }) }));
    assert.match(d.all('.ws-cm-call')[0].textContent, says);
    d.close();
  }
});

test('no_call_is_ticked_at_first_and_only_ticked_ones_go_back', async () => {
  const d = show('tools', facts('tools'));
  assert.deepEqual(d.all('[data-call]').map(b => [b.checked, b.disabled]), [[false, false], [false, false], [false, false]]);
  assert.equal(d.main.textContent, 'Allow 0 of 3');
  assert.equal(d.main.disabled, true);
  await d.tick('Allow call 1');
  assert.equal(d.main.textContent, 'Allow 1 of 3');
  await d.tick('Allow call 3');
  assert.equal(d.main.textContent, 'Allow 2 of 3');
  assert.match(d.text(), /Calls without a tick are refused/);
  await d.tick('Allow call 1');
  await d.tick('Allow call 1');
  await d.submit();
  assert.deepEqual(await d.choice, { allow: [0, 2] });
});

test('refusing_all_is_a_button_of_its_own_and_closing_refuses_nothing', async () => {
  // A no is never held back.
  const d = show('tools', facts('tools'), { early: true });
  d.box('Allow call 1').click(0);
  await d.press('Refuse all');
  assert.deepEqual(await d.choice, { allow: [] }, 'whatever is ticked');
  const closed = show('tools', facts('tools'));
  await closed.tick('Allow call 1');
  assert.match(closed.text(), /If you choose Not now, the calls go on waiting/, 'the button has that name');
  closed.dialog.querySelector('.ws-modal-footer [data-modal-close]').click();
  await settle();
  assert.equal(await closed.choice, null);
});

test('a_cut_call_cant_be_ticked_before_all_of_it_was_drawn', async () => {
  const whole = `{"text": "${'word '.repeat(12_000)}"}`;
  const d = show('tools', facts('tools', { calls: calls({ cut: true, input: whole.slice(0, 2000) }) }), { peek: async () => ({ input: whole }) });
  const box = d.box('Allow call 1');
  assert.equal(box.disabled, true);
  assert.match(d.text(), /This isn’t all of it/);
  await d.press('Show all of it');
  assert.deepEqual(d.asked, [{ call: 0 }]);
  assert.equal(box.disabled, true, 'a part of it isn’t all');
  assert.match(d.text(), /About .* KB more/);
  await d.press('Show more');
  assert.equal(box.disabled, false);
  assert.equal(box.checked, false, 'opening is no yes');
  assert.equal(d.all('.ws-cm-call')[0].querySelector('.ws-cm-text').textContent, whole);
  assert.doesNotMatch(d.all('.ws-cm-call')[0].textContent, /This isn’t all of it/);
  assert.match(d.all('.ws-cm-call')[0].textContent, /This is all of it/);
  assert.match(d.dialog.querySelector('[role=status][data-part=status]').textContent, /You can allow call 1 now/);
  await d.tick('Allow call 1');
  await d.submit();
  assert.deepEqual(await d.choice, { allow: [0] });
});

test('a_click_too_many_ticks_nothing_and_what_says_yes_looks_off_meanwhile', async t => {
  const pass = clock(t);
  const cut = { calls: calls({ cut: true }) };
  const d = show('tools', facts('tools', cut), { peek: async () => ({ input: 'all of it' }), early: true });
  const looksOff = () => 'still' in d.dialog.dataset;
  assert.equal(looksOff(), true, 'as it opens');
  t.mock.timers.tick(5000);
  assert.equal(looksOff(), true, 'as long as it takes no yes: nobody has seen it yet');
  pass(390);
  assert.equal(looksOff(), true);
  pass(60);
  assert.equal(looksOff(), false);
  await d.press('Show all of it');
  assert.equal(looksOff(), true);
  // The box was switched on this moment, and may have come under the pointer; so may another one.
  const words = d.text();
  for (const name of ['Allow call 1', 'Allow call 2']) {
    const box = d.box(name);
    assert.equal(box.disabled, false);
    box.click();
    assert.equal(box.checked, false, name);
  }
  assert.equal(d.main.disabled, true);
  assert.equal(d.text(), words, 'nothing comes up that could cover a box or be clicked itself');
  // Another text comes meanwhile: the moment begins again.
  pass(300);
  d.dialog.arm();
  pass(300);
  assert.equal(looksOff(), true);
  pass(150);
  assert.equal(looksOff(), false);
  // The keyboard goes to what has the focus, which no text can move.
  d.box('Allow call 3').click(0);
  assert.equal(d.box('Allow call 3').checked, true);
  d.box('Allow call 1').click();
  d.main.click();
  assert.deepEqual(await d.choice, { allow: [0, 2] });
  // A text whose end comes with the third press, and a dialog that has just opened.
  const long = show('tools', facts('tools', cut), { peek: async () => ({ input: 'word '.repeat(12_000) }) });
  await long.press('Show all of it');
  long.dialog.armedAt = -Infinity;
  await long.press('Show more');
  long.box('Allow call 1').click();
  assert.equal(long.box('Allow call 1').checked, false);
  long.close();
  const early = show('tools', facts('tools'), { early: true });
  await early.tick('Allow call 1');
  assert.equal(early.box('Allow call 1').checked, false, 'a click meant for the page');
  early.close();
  // Every dialog's main button takes nothing at first.
  const policy = show('policy', facts('policy'), { early: true });
  assert.equal('still' in policy.dialog.dataset, true);
  policy.close();
});

test('a_call_that_comes_late_doesnt_take_the_keyboard_away', async () => {
  let give;
  const d = show('tools', facts('tools', { calls: calls({ cut: true }) }), { peek: () => new Promise(resolve => { give = resolve; }) });
  await d.press('Show all of it');
  d.box('Allow call 3').focus();
  give({ input: 'all of it' });
  await settle();
  sameElement(document.activeElement, d.box('Allow call 3'));
  assert.equal(d.box('Allow call 1').disabled, false);
  assert.match(d.text(), /You can allow call 1 now/);
  d.close();
});

test('each_button_says_which_call_it_opens', async () => {
  const d = show('tools', facts('tools', { calls: calls({ cut: true }, { cut: true }) }), { peek: async () => ({ input: 'word '.repeat(12_000) }) });
  assert.deepEqual(d.all('[data-open]').map(el => el.getAttribute('aria-label')), ['Show all of it: what call 1 was given', 'Show all of it: what call 2 was given']);
  d.all('[data-open]')[1].click();
  await settle();
  assert.equal(d.button('Show more').getAttribute('aria-label'), 'Show more: what call 2 was given');
  d.close();
});

test('a_cut_call_that_cant_be_opened_stays_off', async () => {
  const answers = [failed('not_found', 'This question isn’t open any more\u202e'), { input: 7 }, {}];
  const d = show('tools', facts('tools', { calls: calls({ cut: true }) }), { peek: async () => { const a = answers.shift(); if (a instanceof Error) throw a; return a; } });
  for (const says of [/isn’t open any more\\u\{202e\}/, /can’t read/, /can’t read/]) {
    await d.press('Show all of it');
    assert.match(d.text(), says);
    assert.equal(d.box('Allow call 1').disabled, true);
    assert.equal(d.button('Show all of it').disabled, false);
    sameElement(document.activeElement, d.button('Show all of it'), 'the keyboard is where it was');
  }
  d.close();
});

test('a_call_nobody_can_read_can_never_be_ticked_and_says_why', async () => {
  const d = show('tools', facts('tools', { calls: calls({ tooLong: true, cut: true }, { missing: true, input: '' }) }), { peek: async () => ({ input: 'all' }) });
  const [long, missing] = d.all('.ws-cm-call');
  assert.match(long.textContent, /more than Connect can show, so it can’t be allowed/);
  assert.match(missing.textContent, /CodeMie doesn’t say what this call was given, so it can’t be allowed/);
  for (const el of [long, missing]) {
    assert.equal(el.querySelector('input').disabled, true);
    assert.equal(el.querySelectorAll('button').length, 0, 'nothing to open that would change it');
  }
  // Without arguments isn't missing.
  assert.equal(d.box('Allow call 3').disabled, false);
  // “All tools” needs every call.
  await d.tick('Allow call 3');
  assert.equal(d.box('Let all tools run').disabled, true);
  await d.submit();
  assert.deepEqual(await d.choice, { allow: [2] });
});

test('all_tools_of_a_chat_is_off_at_first_needs_every_call_and_says_it_covers_later_messages', async () => {
  const d = show('tools', facts('tools'));
  const whole = d.box('Let all tools run in this chat');
  assert.deepEqual([whole.checked, whole.disabled], [false, true]);
  assert.match(d.text(), /only for this assistant, and only for messages you send with this plugin/);
  assert.match(d.text(), /later messages too/);
  assert.match(d.text(), /Connect still asks before a script that can use other tools/);
  assert.match(d.text(), /Tick every call first/);
  for (const n of [1, 2, 3]) await d.tick(`Allow call ${n}`);
  assert.equal(whole.disabled, false);
  assert.equal(whole.checked, false);
  assert.equal(d.main.textContent, 'Allow 3 of 3');
  await d.tick('Let all tools run in this chat');
  assert.equal(d.main.textContent, 'Allow 3 of 3 and all later ones');
  // One call less, and it is off again: it doesn't come back by itself.
  await d.tick('Allow call 2');
  assert.deepEqual([whole.checked, whole.disabled], [false, true]);
  await d.tick('Allow call 2');
  assert.deepEqual([whole.checked, whole.disabled], [false, false]);
  await d.tick('Let all tools run in this chat');
  await d.submit();
  assert.deepEqual(await d.choice, { allow: [0, 1, 2], whole: true });
  const without = show('tools', facts('tools', { whole: false }));
  assert.doesNotMatch(without.text(), /Let all tools run/);
  for (const n of [1, 2, 3]) await without.tick(`Allow call ${n}`);
  await without.submit();
  assert.deepEqual(await without.choice, { allow: [0, 1, 2] });
});

test('what_runs_without_waiting_after_the_answer_is_listed', () => {
  const quiet = show('tools', facts('tools'));
  assert.doesNotMatch(quiet.text(), /run without/);
  quiet.close();
  const d = show('tools', facts('tools', { unasked: [{ kind: 'mcp', name: 'tides' }, { kind: 'more', name: null, count: 12 }] }));
  assert.match(d.text(), /Once the answer goes on, these can run without asking you:\ntides \(MCP server\)\nAnd 12 more/);
  d.close();
  const unknown = show('tools', facts('tools', { unasked: [] }));
  assert.match(unknown.text(), /Once the answer goes on, tools can run without asking you\. Connect can’t say which/);
  unknown.close();
});

test('clicks_that_go_on_from_before_the_dialog_tick_nothing', async t => {
  const pass = clock(t);
  const press = async (el, detail) => { el.fire('mousedown', { detail }); el.fire('mouseup', { detail }); el.click(detail); await settle(); };
  const d = show('tools', facts('tools'), { early: true });
  const looksOff = () => 'still' in d.dialog.dataset;
  for (const [every, row] of [[200, false], [460, true]]) {
    for (const el of [d.box('Allow call 1'), d.box('Let all tools run in this chat')]) {
      for (let i = 0; i < 8; i++) {
        pass(every);
        await press(el, row ? i + 2 : 1);
        assert.equal(looksOff(), true, `every ${every} ms, click ${i}`);
        assert.equal(!!el.checked, false);
      }
    }
  }
  assert.equal(d.dialog.open, true);
  // Another dialog comes over it and goes: what is seen again now takes nothing at once, either.
  pass(450);
  assert.equal(looksOff(), false);
  const over = openModal({ title: 'Add a skill?', guard: true, onSubmit: () => {} });
  pass(400);
  await press(over.querySelector('[type=submit]'), 1);
  assert.equal(over.open, false);
  assert.equal(looksOff(), true);
  pass(200);
  await press(d.box('Allow call 1'), 2);
  assert.equal(d.box('Allow call 1').checked, false);
  // One click after a moment without one.
  pass(450);
  assert.equal(looksOff(), false);
  await press(d.box('Allow call 1'), 1);
  assert.equal(d.box('Allow call 1').checked, true);
  await press(d.main, 1);
  assert.deepEqual(await d.choice, { allow: [0] });
});

test('a_quick_second_click_takes_a_tick_away_and_never_gives_one', async t => {
  const pass = clock(t);
  // As a browser does it: the words of a box are clicked first, then the box itself.
  const press = async (box, detail, { words = true } = {}) => {
    const label = box.closest('label');
    const on = words ? label : box;
    on.fire('mousedown', { detail });
    on.fire('mouseup', { detail });
    if (!words || !label.fire('click', { detail }).defaultPrevented) box.click(detail);
    await settle();
  };
  for (const name of ['Allow call 1', 'Let all tools run in this chat']) {
    for (const words of [true, false]) {
      const d = show('tools', facts('tools'), { early: true });
      pass(450);
      // All tools of a chat need a yes to every call first.
      if (name.startsWith('Let all')) for (const n of [1, 2, 3]) d.box(`Allow call ${n}`).click(0);
      await press(d.box(name), 1, { words });
      assert.equal(d.box(name).checked, true, name);
      pass(200);
      await press(d.box(name), 2, { words });
      assert.equal(d.box(name).checked, false, `${name}: the second click takes it away`);
      pass(200);
      await press(d.box(name), 3, { words });
      assert.equal(d.box(name).checked, false, `${name}: the third gives none`);
      d.close();
    }
  }
});

test('the_bridge_sends_exactly_the_call_that_was_opened_and_ticked', async () => {
  // The browser check of plugins-checks.mjs, without a browser and its frame.
  const sent = [];
  const answers = {
    frame_codemie_start: null, frame_codemie: { confirm: { token: 't-1', kind: 'tools', facts: facts('tools', { calls: calls({}, { cut: true }).slice(0, 2) }) } },
    frame_codemie_peek: { value: { input: 'all of it' } }, frame_codemie_answer: { value: { stream: 's-1' } },
  };
  const bridge = createCodemieBridge({ send: async (op, data) => { sent.push([op, data]); return answers[op]; }, dialogs: createCodemieDialogs({ openModal }) });
  const reply = bridge.call({ id: 'hello' }, 'chat.review', { chat: 'c-1' }, () => true);
  await settle();
  const dialog = document.querySelector('dialog');
  dialog.armedAt = -Infinity;
  dialog.querySelector('[data-open="1"]').click();
  await settle();
  dialog.armedAt = -Infinity;
  dialog.querySelector('[data-call="1"]').click();
  dialog.querySelector('[type=submit]').click();
  assert.deepEqual(await reply, { stream: 's-1' });
  assert.deepEqual(sent.slice(2), [
    ['frame_codemie_peek', { id: 'hello', token: 't-1', ask: { call: 1 } }],
    ['frame_codemie_answer', { id: 'hello', token: 't-1', choice: { allow: [1] } }],
  ]);
});

test('the_next_question_about_tools_is_drawn_from_scratch', async () => {
  const first = show('tools', facts('tools', { calls: calls({ cut: true }) }), { peek: async () => ({ input: 'all of it' }) });
  await first.press('Show all of it');
  for (const n of [1, 2, 3]) await first.tick(`Allow call ${n}`);
  await first.tick('Let all tools run in this chat');
  await first.submit();
  const next = show('tools', facts('tools', { calls: calls({ cut: true }) }));
  assert.deepEqual(next.all('input').map(b => [b.checked, b.disabled]), [[false, true], [false, false], [false, false], [false, true]]);
  assert.match(next.text(), /This isn’t all of it/);
  assert.equal(next.main.disabled, true);
  next.close();
});

// ------------------------------------------------------------------ tools that nobody asks about

test('each_reason_has_its_own_words_and_says_how_long_a_yes_holds', () => {
  const says = {
    unheld: [/CodeMie can’t make all tools of Harbor guide wait for you/, /in every chat you have with this assistant in .*, also for a message that brings less, or any number of files of the same types, until this list changes, you sign out or close Connect/],
    server: [/This CodeMie server ran a tool without asking before\. Connect can’t hold tools back there/, /in every chat you have with this assistant in .*, also for a message that brings less, or any number of files of the same types, until this list changes, you sign out or close Connect/],
    adds: [/You let all tools run in this chat\. This message brings more of them/, /in this chat for the same additions or fewer, and for any number of files of the same types, until you clear the chat, sign out or close Connect/],
    before: [/goes on with the setting its message was sent with, not with the one you chose since/, /for this one answer, until the chat is cleared/],
    elsewhere: [/Connect didn’t send this message.*The list shows what the assistant has.*can’t list what the message itself brought \(skills, files, data sources\), or its model/s, /for this one answer, until the chat is cleared/],
  };
  const seen = new Set();
  for (const [why, [reason, until]] of Object.entries(says)) {
    const d = show('tools_unasked', facts('tools_unasked', { why }));
    const text = d.text();
    assert.match(text, reason, why);
    assert.match(text, until, why);
    // Both, and what it is for, before a list that others can make long.
    const top = above(d.dialog, THEIRS);
    for (const words of [reason, until, /Every tool can run without asking you/]) assert.match(top, words, why);
    seen.add(d.dialog.querySelector('[data-part=why]').textContent);
    // MCP servers are contacted before any question.
    assert.doesNotMatch(text, /nothing (has|was)|not yet|yet /i, why);
    assert.doesNotMatch(text, /\b(auto|smart|token|unheld)\b/, why);
    d.close();
  }
  assert.equal(seen.size, 5);
  assert.rejects(show('tools_unasked', facts('tools_unasked', { why: 'new_reason' })).choice, /can’t show/);
});

test('which_tools_run_is_said_for_each_setting', async () => {
  const all = show('tools_unasked', facts('tools_unasked', { policy: 'auto' }));
  assert.match(all.text(), /Every tool can run without asking you/);
  all.close();
  const safe = show('tools_unasked', facts('tools_unasked', { policy: 'smart' }));
  assert.match(safe.text(), /Tools that CodeMie takes for safe run without asking you\. It asks about the others/);
  await safe.submit();
  assert.equal(await safe.choice, true);
});

test('every_line_is_there_in_words_and_what_was_left_out_is_counted', () => {
  const tools = [
    { kind: 'model', name: 'Model Small' }, { kind: 'model', name: null }, { kind: 'quick', name: 'tide_lookup' }, { kind: 'outside', name: 'Courier' },
    { kind: 'hidden_assistant', name: 'Courier' }, { kind: 'hidden_assistant', name: null }, { kind: 'hidden_skill', name: 'Mailer' }, { kind: 'hidden_skill', name: null },
    { kind: 'more_assistants', name: null }, { kind: 'more_skills', name: null }, { kind: 'tool', name: 'create_issue', kit: 'Jira' }, { kind: 'tool', name: 'ping', kit: null },
    { kind: 'kit', name: 'Jira' }, { kind: 'mcp', name: 'tides' }, { kind: 'skill', name: 'Mailer' }, { kind: 'assistant', name: 'Courier' },
    { kind: 'web', name: null }, { kind: 'code', name: null }, { kind: 'images', name: null }, { kind: 'sources', name: null, count: 2 }, { kind: 'files', name: null, count: 1 },
    { kind: 'telepathy', name: 'mind' }, { kind: 'constructor', name: null }, { kind: 'sources', name: null, count: 'many' }, { name: 'no kind' }, null, 'words',
  ];
  const d = show('tools_unasked', facts('tools_unasked', { tools, more: 12 }));
  assert.deepEqual(d.all('.ws-cm-lines li').map(el => el.textContent), [
    'The model Model Small: its tools can’t be made to wait', 'A model Connect doesn’t know',
    'tide_lookup: starts with every message', 'Courier: runs outside CodeMie, its tools aren’t known',
    'Courier: your account can’t see its tools', 'An assistant your account can’t see', 'Mailer (skill): your account can’t see its tools', 'A skill your account can’t see',
    'More helpers than Connect can check', 'More skills than Connect can check', 'create_issue, from Jira', 'ping', 'Jira', 'tides (MCP server)', 'Mailer (skill)', 'Courier (assistant)',
    'Web search', 'Runs code', 'Makes pictures', '2 data sources', '1 file',
    'Something else that brings tools: mind', 'Something else that brings tools', 'Something else that brings tools', 'Something else that brings tools: no kind',
    'Something else that brings tools', 'Something else that brings tools',
    'And 12 more that Connect doesn’t list here',
  ]);
  d.close();
  const none = show('tools_unasked', facts('tools_unasked', { tools: [], more: 0 }));
  assert.match(none.text(), /Connect can’t list any tool/);
  none.close();
});

// ------------------------------------------------------------------ a chat's setting, clearing, deleting, sharing

test('fewer_questions_says_for_whom_where_and_how_long', async () => {
  const all = show('policy', facts('policy', { policy: 'auto', now: 'ask' }));
  const text = all.text();
  assert.match(text, /Harbor plugin/);
  assert.match(text, /Harbor guide/);
  assert.match(text, /Release notes/);
  assert.match(text, /Every tool of this assistant then runs in this chat without asking you/);
  assert.match(text, /later messages/);
  assert.match(text, /Now every tool waits for your yes/);
  assert.match(text, /only for messages you send with Harbor plugin/);
  assert.equal(all.main.textContent, 'Let all tools run');
  await all.submit();
  assert.equal(await all.choice, true);
  const some = show('policy', facts('policy', { policy: 'smart', now: 'ask', chat: null }));
  assert.match(some.text(), /Tools that CodeMie takes for safe then run without asking you\. The others still wait for your yes/);
  assert.doesNotMatch(some.text(), /null|Every tool of/);
  some.close();
  const from = show('policy', facts('policy', { policy: 'auto', now: 'smart' }));
  assert.match(from.text(), /Now tools that CodeMie doesn’t take for safe wait for your yes/);
  from.close();
});

test('clearing_and_deleting_say_that_all_goes_and_cant_be_undone', async () => {
  for (const [kind, title] of [['chat_clear', 'Clear this chat?'], ['chat_delete', 'Delete this chat?']]) {
    const d = show(kind, facts(kind));
    assert.equal(d.dialog.querySelector('h2').textContent, title);
    const text = d.text();
    assert.match(text, /all messages of the chat Release notes/i);
    assert.match(text, /There are 12 questions with their answers just now\. Newer ones go too/);
    assert.match(text, /can’t undo/);
    assert.match(d.main.className, /ws-btn-danger/);
    await d.submit();
    assert.equal(await d.choice, true);
    const bare = show(kind, facts(kind, { name: null, turns: 1 }));
    assert.match(bare.text(), /There is 1 question with its answer just now/);
    assert.match(bare.text(), /a chat without a name/);
    assert.doesNotMatch(bare.text(), /null/);
    bare.close();
  }
  const clear = show('chat_clear', facts('chat_clear'));
  assert.match(clear.text(), /Clearing also takes back each yes you gave for tools in this chat/);
  clear.close();
});

test('a_link_to_a_chat_cant_be_taken_back', async () => {
  const d = show('chat_share', facts('chat_share'));
  assert.match(d.text(), /Whoever has the link and an account on https:\/\/codemie\.example\.com can read the chat Release notes, with every message that is added later/);
  assert.match(d.text(), /Connect can’t take the link back/);
  await d.submit();
  assert.equal(await d.choice, true);
});
