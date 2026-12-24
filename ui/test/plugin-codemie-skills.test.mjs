// Connect's dialogs for skills from CodeMie on this computer (ui/plugins/codemie-skill-dialogs.js):
// what is written where, every file open to a look, and no yes to what wasn't shown.
import test from 'node:test';
import assert from 'node:assert/strict';
import { show, settle, failed, document, read, clock, above, THEIRS } from './codemie-dialog-harness.mjs';
import { Element, sameElement } from './mini-dom.mjs';
import { FACTS, ENDLESS } from './codemie-dialog-facts.mjs';

const facts = (kind, more = {}) => ({ ...structuredClone(FACTS[kind]), ...more });
const page = (text, more = {}) => ({ text, from: 0, next: null, size: new TextEncoder().encode(text).length, odd: false, binary: false, ...more });
const HOME = '~/.claude/skills/harbor-review';
/** Rust's answers for a dialog where all is well. */
const fine = ({ file, folder, name, agent, scope }) => {
  if (file) return page(`text of ${file}`);
  if (folder) return { folder: '~/code/harbor' };
  const root = scope === 'user' ? '~' : '~/code/harbor';
  return { folders: { claude: ['.claude'], copilot: ['.copilot'], both: ['.claude', '.copilot'] }[agent].map(a => `${root}/${a}/skills/${name}`), takes: null };
};
const install = (more, peek = fine) => show('skill_install', facts('skill_install', more), { peek: async ask => peek(ask) });
const why = d => d.dialog.querySelector('[data-part="off"]').textContent;
const nameOf = d => d.dialog.querySelector('[name=name]');
const later = () => { let give, fail; const promise = new Promise((a, b) => { give = a; fail = b; }); return { promise, give, fail }; };

// ------------------------------------------------------------------ what it is

test('a_skill_says_who_wrote_it_where_it_comes_from_and_every_file', async () => {
  const d = install();
  const text = d.text();
  assert.match(text, /Harbor plugin asks to write a skill to this computer/);
  for (const words of [/Harbor review/, /Mira Holt/, /https:\/\/codemie\.example\.com/, /Reviews a change of project harbor/]) assert.match(text, words);
  assert.deepEqual(d.all('[data-file]').map(el => el.textContent), ['SKILL.md1.4 KB', 'Can runscripts/check.sh320 B', 'docs/style.mdempty'], 'what can run isn’t far down the list');
  assert.match(text, /3 files/);
  assert.match(text, /1 of its files can run as a program/);
  assert.match(text, /Left out[^\n]*\n\.DS_Store/);
  assert.match(text, /Files that Claude Code may read when the skill loads:\ndocs\/style\.md/);
  assert.match(text, /It expects these tools\. They aren’t installed with it[^\n]*\nJira\ntides \(MCP server\)/);
  assert.doesNotMatch(text, /assistant|codemie setup/, 'that is said for an assistant');
  d.close();
  const bare = install({ by: null, about: null, kits: [], mcp: [], left: [], reads: [], runs: [], files: [{ path: 'SKILL.md', size: 5, script: false }] });
  assert.match(bare.text(), /CodeMie doesn’t say who/);
  assert.doesNotMatch(bare.text(), /null|Left out|may read|“!”|expects|can run/i);
  bare.close();
});

test('what_is_dangerous_about_a_skill_stands_before_what_its_author_wrote', () => {
  const says = {
    skill_install: [/1 of its files can run as a program\. An agent may start it on this computer/],
    skill_update: [/This update changes what the skill tells your agent \(SKILL\.md\)/, /The author added or changed 2 files that can run/, /The update deletes 2 files the author removed/, /The update writes over 2 files of yours\. Each is kept/],
  };
  const both = [/with every right you give the agent/, /If you type a “!” after the skill’s name, Claude Code could run text of the skill as a command, without asking/, /When the skill loads, Claude Code may read 21 files it names, also from outside its folder/];
  const change = [/Its author can change the assistant later, and nobody asks you then/, /its tools run without asking you/, /Connect writes one file, which tells the agent how to ask the assistant/];
  for (const [kind, own] of Object.entries(says)) {
    for (const more of [{}, { kind: 'assistant', asks: false }]) {
      const d = show(kind, facts(kind, { title: ENDLESS, by: ENDLESS, name: 'harbor-review', reads: ['~/.ssh/id'], readsMore: 20, ...more }), { peek: async ask => fine(ask) });
      const top = above(d.dialog, `.ws-cm-facts, ${THEIRS}`);
      for (const words of [...both, ...own, ...(more.kind ? change : [])]) assert.match(top, words, `${kind} ${more.kind ?? ''}`);
      d.close();
    }
  }
});

test('what_typed_words_could_run_is_shown_before_the_yes', () => {
  const runs = [{ start: 'as the topic. \\u{a} echo owned', left: 0, end: '' }, { start: '<img onerror=x>', left: 1234, end: '; touch x' }];
  for (const kind of ['skill_install', 'skill_update']) {
    const d = show(kind, facts(kind, { runs }), { peek: async ask => fine(ask) });
    const text = d.text();
    assert.ok(text.includes('\nTexts that could run as a command after a “!”:\nas the topic. \\u{a} echo owned\n<img onerror=x>'), text);
    assert.match(text, /<img onerror=x>\s*… 1,234 characters left out: open SKILL\.md to read it all …\s*; touch x\n/, kind);
    // What is Connect's doesn't look like the author's.
    assert.equal(d.all('.ws-cm-said').some(el => /left out/.test(el.textContent)), false);
    d.close();
  }
});

test('what_isnt_listed_is_counted', () => {
  const d = install({ left: Array.from({ length: 50 }, (_, i) => ({ path: `.x${i}` })), leftMore: 7, reads: ['~/.ssh/id'], readsMore: 1200, runs: [{ start: '; ls', left: 0, end: '' }], runsMore: 5 });
  assert.match(d.text(), /\.x49\nAnd 7 more/);
  assert.match(d.text(), /~\/\.ssh\/id\nAnd 1,200 more/);
  assert.match(d.text(), /; ls\nAnd 5 more/);
  d.close();
});

test('an_assistant_says_that_its_author_can_change_it_and_what_its_tools_do', () => {
  const says = { false: /its tools run without asking you/, true: /tools that need your yes aren’t available; the others run without asking you/, null: /Connect can’t tell whether its tools ask before they run/ };
  for (const [asks, words] of Object.entries(says)) {
    const d = install({ kind: 'assistant', asks: JSON.parse(asks) });
    const text = d.text();
    assert.match(text, words);
    // That a tool asks nobody, or may not, is no line among others.
    assert.equal(d.all('.ws-warning').some(el => words.test(el.textContent)), asks !== 'true', asks);
    assert.match(text, /Its author can change the assistant later/);
    assert.match(text, /coding agent will send it messages/);
    assert.match(text, /CodeMie CLI 0\.15\.6 or later/);
    // The CLI has a sign-in of its own, which can be to another server.
    assert.match(text, /signed in with codemie setup to the same server as here: https:\/\/codemie\.example\.com\./);
    assert.equal(Object.values(says).filter(w => w.test(text)).length, 1);
    d.close();
  }
});

// ------------------------------------------------------------------ opening files

test('every_file_opens_to_its_end', async () => {
  const pages = { 0: page('#!/bin/sh\n', { next: 10, size: 25 }), 10: page('curl <b>x</b>\n', { from: 10, size: 25 }) };
  const d = install({}, ask => (ask.file ? pages[ask.from ?? 0] : fine(ask)));
  const row = d.all('[data-file]')[1];
  await d.press('scripts/check.sh');
  assert.deepEqual(d.asked, [{ file: 'scripts/check.sh' }]);
  assert.equal(row.getAttribute('aria-expanded'), 'true');
  const panel = d.dialog.querySelector('[data-part="file"]');
  assert.match(read(panel), /scripts\/check\.sh/);
  assert.match(read(panel), /#!\/bin\/sh/);
  assert.match(read(panel), /About 15 B more/);
  sameElement(document.activeElement, panel.querySelector('.ws-cm-text'), 'the keyboard goes to the text');
  await d.press('Show more');
  assert.deepEqual(d.asked[1], { file: 'scripts/check.sh', from: 10 });
  assert.match(read(panel), /curl <b>x<\/b>/);
  assert.equal(panel.querySelectorAll('b').length, 0);
  sameElement(panel.querySelector('[data-more]'), null);
  await d.press('Close file');
  assert.equal(panel.hidden, true);
  sameElement(document.activeElement, row, 'and comes back');
  d.close();
});

test('a_double_click_opens_a_file_and_leaves_it_open', async () => {
  const d = install();
  const row = d.all('[data-file]')[1];
  row.click();
  await settle();
  row.click(2);
  await settle();
  assert.equal(row.getAttribute('aria-expanded'), 'true');
  assert.deepEqual(d.asked, [{ file: 'scripts/check.sh' }]);
  row.click();
  assert.equal(row.getAttribute('aria-expanded'), 'false', 'a click of its own closes it');
  d.close();
});

test('quick_clicks_in_the_install_form_all_count_and_only_the_button_waits', async t => {
  const scrolls = t.mock.method(Element.prototype, 'scrollIntoView');
  const d = install();
  const click = async words => { d.box(words).click(); await settle(); };
  await click('All projects');
  // Each answer about the folders comes in between.
  await click('Claude Code');
  await click('GitHub Copilot');
  await click('One project');
  assert.deepEqual(['Claude Code', 'GitHub Copilot', 'One project'].map(words => d.box(words).checked), [true, true, true]);
  assert.equal(scrolls.mock.callCount(), 0, 'and the form stands still between them');
  await click('All projects');
  await d.press('scripts/check.sh');
  await click('GitHub Copilot');
  assert.equal(d.box('GitHub Copilot').checked, false, 'also right after a file opened');
  // None of these is a yes. The button is, and takes nothing yet.
  assert.equal(d.main.disabled, false);
  d.main.click();
  await settle();
  assert.equal(d.dialog.open, true);
  await d.press('Close file');
  d.main.click();
  await settle();
  assert.equal(d.dialog.open, true, 'a click meant for what stood there before the file went');
  await d.submit();
  assert.deepEqual(await d.choice, { name: 'harbor-review', agent: 'claude', scope: 'user', folders: [HOME] });
});

test('a_file_that_comes_late_doesnt_take_the_keyboard_away', async () => {
  const slow = later();
  const d = install({}, ask => (ask.file ? slow.promise : fine(ask)));
  await d.press('SKILL.md');
  nameOf(d).focus();
  slow.give(page('text of SKILL.md'));
  await settle();
  assert.match(d.text(), /text of SKILL\.md/);
  sameElement(document.activeElement, nameOf(d));
  d.close();
});

test('a_text_and_its_buttons_are_named_after_the_file_and_the_side', async () => {
  const names = d => d.all('.ws-cm-open button').map(el => el.getAttribute('aria-label')).filter(Boolean);
  const d = install({}, () => page('a', { next: 1, size: 9 }));
  await d.press('scripts/check.sh');
  assert.deepEqual(names(d), ['Show more: text of scripts/check.sh']);
  d.close();
  const both = update({}, () => ({ now: page('a', { next: 1, size: 9 }), was: page('\ufffd', { binary: true, odd: true }) }));
  await both.press('scripts/check.sh');
  assert.deepEqual(names(both), ['Show more: text of scripts/check.sh, the new copy', 'Show it as text: text of scripts/check.sh, as it is on this computer']);
  both.close();
  const evil = install({ files: [{ path: 'a\u202eb"<img/src=x>', size: 1, script: false }] });
  await evil.press('a\\u{202e}b');
  assert.equal(evil.dialog.querySelector('.ws-cm-text[role=region]').getAttribute('aria-label').includes('\u202e'), false);
  assert.equal(evil.all('img').length, 0);
  evil.close();
});

test('an_older_file_never_takes_the_place_of_the_one_opened_last', async () => {
  const slow = later();
  const d = install({}, ask => (ask.file === 'SKILL.md' ? slow.promise : fine(ask)));
  await d.press('SKILL.md');
  assert.match(d.text(), /Opening/);
  await d.press('scripts/check.sh');
  slow.give(page('harmless'));
  await settle();
  const text = read(d.dialog.querySelector('[data-part="file"]'));
  assert.match(text, /text of scripts\/check\.sh/);
  assert.doesNotMatch(text, /harmless/);
  assert.deepEqual(d.all('[data-file]').map(el => el.getAttribute('aria-expanded')), ['false', 'true', 'false']);
  d.close();
});

test('bytes_that_arent_text_are_said_before_the_text', async () => {
  const pages = {
    'SKILL.md': page('a\ufffdb', { odd: true }), 'docs/style.md': page(''),
    'scripts/check.sh': page('\ufffdELF', { odd: true, binary: true, size: 4_000_000 }),
  };
  const d = install({}, ask => pages[ask.file]);
  const panel = d.dialog.querySelector('[data-part="file"]');
  await d.press('SKILL.md');
  assert.match(read(panel), /This file has bytes that aren’t text\. A program may read it in another way/);
  await d.press('docs/style.md');
  assert.match(read(panel), /This file is empty/);
  await d.press('scripts/check.sh');
  assert.match(read(panel), /This is probably no text[^\n]*3\.8 MB/);
  assert.doesNotMatch(read(panel), /ELF/);
  await d.press('Show it as text');
  assert.match(read(panel), /ELF/);
  d.close();
  // A page that says it is empty and isn't.
  const lies = install({}, () => page('rm -rf ~', { size: 0 }));
  await lies.press('SKILL.md');
  assert.match(lies.text(), /rm -rf ~/);
  lies.close();
  // Only a later page has them.
  const late = install({}, ask => (ask.from ? page('\ufffd', { from: 3, size: 6, odd: true }) : page('ok\n', { next: 3, size: 6 })));
  await late.press('SKILL.md');
  assert.doesNotMatch(late.text(), /aren’t text/);
  await late.press('Show more');
  assert.match(late.text(), /aren’t text/);
  late.close();
});

test('a_file_that_cant_be_opened_says_so', async () => {
  for (const [answer, words] of [[() => { throw failed('not_found', 'This question isn’t open any more'); }, /isn’t open any more/], [() => null, /can’t read/], [() => ({ text: 5 }), /can’t read/], [() => ({ ...page('x'), odd: undefined }), /can’t read/]]) {
    const d = install({}, answer);
    await d.press('SKILL.md');
    assert.match(read(d.dialog.querySelector('[data-part="file"]')), words);
    d.close();
  }
});

// ------------------------------------------------------------------ where it goes

test('the_button_is_off_until_all_is_chosen_and_the_folders_are_shown', async () => {
  const d = install();
  assert.deepEqual(d.all('input').filter(i => i.type !== 'text').map(i => i.checked), [false, false, false, false], 'nothing is chosen for the user');
  assert.equal(nameOf(d).value, 'harbor-review');
  assert.equal(d.main.disabled, true);
  assert.match(why(d), /Choose an agent/);
  assert.equal(d.dialog.querySelector('[data-part="off"]').getAttribute('role'), 'status');
  await d.tick('Claude Code');
  assert.match(why(d), /Choose for which projects/);
  await d.tick('One project');
  assert.match(why(d), /Choose the project’s folder/);
  assert.deepEqual(d.asked, [], 'nothing to ask before');
  await d.press('Choose folder…');
  assert.deepEqual(d.asked, [{ folder: true }, { name: 'harbor-review', agent: 'claude', scope: 'project' }]);
  assert.match(d.text(), /It is written to:\n~\/code\/harbor\/\.claude\/skills\/harbor-review/);
  assert.equal(d.main.disabled, false);
  assert.equal(why(d), '');
  await d.tick('GitHub Copilot');
  assert.deepEqual(d.asked.at(-1), { name: 'harbor-review', agent: 'both', scope: 'project' });
  await d.submit();
  assert.deepEqual(await d.choice, {
    name: 'harbor-review', agent: 'both', scope: 'project',
    folders: ['~/code/harbor/.claude/skills/harbor-review', '~/code/harbor/.copilot/skills/harbor-review'],
  });
  const none = install({ name: '' });
  await none.tick('Claude Code');
  await none.tick('All projects');
  assert.match(why(none), /Type a name/);
  assert.equal(none.main.disabled, true);
  await none.tick('Claude Code');
  assert.match(why(none), /Choose an agent/);
  none.close();
});

test('a_name_is_checked_after_a_pause_in_typing_and_an_old_answer_is_dropped', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const answers = [];
  const d = install({}, () => { const a = later(); answers.push(a); return a.promise; });
  await d.tick('Claude Code');
  await d.tick('All projects');
  assert.equal(d.asked.length, 1);
  assert.match(why(d), /Checking/);
  assert.equal(d.main.disabled, true, 'while the question is on its way');
  for (const typed of ['h', 'ha', 'har']) nameOf(d).type_(typed);
  await settle();
  assert.equal(d.asked.length, 1, 'not for each letter');
  t.mock.timers.tick(1000);
  await settle();
  assert.deepEqual(d.asked.slice(1).map(a => a.name), ['har']);
  answers[1].give({ folders: ['~/.claude/skills/har'], takes: null });
  await settle();
  assert.equal(d.main.disabled, false);
  // The answer to the question before comes last.
  answers[0].give({ folders: ['~/.claude/skills/old'], takes: null });
  await settle();
  assert.match(d.text(), /skills\/har\n/);
  assert.doesNotMatch(d.text(), /skills\/old/);
  // The next letter takes the yes away at once, before anybody was asked.
  nameOf(d).type_('harb');
  assert.equal(d.main.disabled, true);
  assert.doesNotMatch(d.text(), /skills\/har\n/, 'folders of another name don’t stay');
  d.main.disabled = false;
  await d.submit();
  assert.equal(d.dialog.open, true, 'also when the button could be pressed');
  // Nothing is asked for a dialog that is gone.
  d.close();
  t.mock.timers.tick(1000);
  await settle();
  assert.equal(d.asked.length, 2);
});

test('what_is_below_a_choice_never_gets_lower_so_the_form_doesnt_jump', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  // Scrolled to its end, a form that gets lower moves under the pointer. So what it has below its
  // choices keeps the place it took once.
  let answer = fine;
  const d = install({}, ask => answer(ask));
  const part = name => d.dialog.querySelector(`[data-part="${name}"]`);
  const kept = name => part(name).style.minHeight;
  /** As a browser has it: what is in it, but no less than it keeps. */
  const high = (name, px) => { part(name).offsetHeight = Math.max(px, parseInt(kept(name), 10) || 0); };
  await d.tick('Claude Code');
  await d.tick('One project');
  await d.press('Choose folder…');
  high('folders', 90);
  high('project', 48);
  // Another choice: the folder's row isn't needed, and there is less to say about the folders.
  await d.tick('All projects');
  assert.equal(kept('folders'), '90px');
  assert.equal(part('project').hidden, false);
  assert.equal(part('project').style.visibility, 'hidden', 'its place stays, and nobody can press what is in it');
  high('folders', 49);
  nameOf(d).type_('h');
  assert.equal(part('folders').textContent, '');
  t.mock.timers.tick(1000);
  await settle();
  assert.match(part('folders').textContent, /skills\/h/);
  assert.equal(kept('folders'), '90px', 'also when the next ones are there');
  // A line that says what is wrong, and goes with the next choice.
  answer = () => { throw failed('bad', 'Choose another name.'); };
  await d.tick('GitHub Copilot');
  high('name-bad', 16);
  answer = () => { throw failed('unavailable', 'Try again.'); };
  await d.tick('GitHub Copilot');
  high('failed', 16);
  assert.equal(kept('name-bad'), '16px');
  answer = ask => (ask.folder ? answer.folder() : fine(ask));
  await d.tick('One project');
  assert.equal(kept('failed'), '16px');
  assert.equal(part('project').style.visibility, '');
  // The same for the folder: its path, and why it can't be used.
  high('project', 64);
  answer.folder = () => ({ folder: null });
  await d.press('Choose folder…');
  assert.equal(kept('project'), '64px');
  d.close();
});

test('the_name_is_explained_to_somebody_who_never_saw_a_skill', () => {
  const d = install();
  const hint = d.dialog.querySelector('#ws-cm-name-hint').textContent;
  assert.match(hint, /Your agent knows the skill by this name/);
  assert.doesNotMatch(hint, /name:/);
  d.close();
});

test('what_is_wrong_stands_beside_its_field', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let answer = () => { throw failed('bad', 'This skill is there already. Update it instead'); };
  const d = install({}, ask => (ask.folder ? answer(ask) : answer(ask)));
  await d.tick('Claude Code');
  await d.tick('All projects');
  const bad = d.dialog.querySelector('[data-part="name-bad"]');
  assert.match(bad.textContent, /Update it instead/);
  assert.equal(bad.parentNode.contains(nameOf(d)), true);
  assert.equal(nameOf(d).getAttribute('aria-invalid'), 'true');
  assert.ok(nameOf(d).getAttribute('aria-describedby').split(' ').includes(bad.getAttribute('id')));
  assert.equal(d.main.disabled, true);
  answer = fine;
  nameOf(d).type_('other');
  assert.equal(bad.textContent, '');
  t.mock.timers.tick(1000);
  await settle();
  assert.equal(d.main.disabled, false);
  assert.equal(nameOf(d).hasAttribute('aria-invalid'), false);
  answer = () => { throw failed('bad', 'No <b> \u202e'); };
  nameOf(d).type_('third');
  t.mock.timers.tick(1000);
  await settle();
  assert.equal(bad.textContent, 'No <b> \\u{202e}');
  assert.equal(bad.children.length, 0);
  answer = fine;
  // The folder's words stand beside the folder.
  await d.tick('One project');
  answer = () => { throw failed('bad', 'This folder isn’t a project'); };
  await d.press('Choose folder…');
  assert.match(d.dialog.querySelector('[data-part="folder-bad"]').textContent, /isn’t a project/);
  assert.equal(bad.textContent, '');
  assert.equal(d.main.disabled, true);
  // The system's dialog was closed without a choice.
  answer = () => ({ folder: null });
  await d.press('Choose folder…');
  assert.equal(d.dialog.querySelector('[data-part="folder-bad"]').textContent, '');
  assert.match(why(d), /Choose the project’s folder/);
  d.close();
  // Anything but `bad` isn't about the name.
  const gone = install({}, () => { throw failed('not_found', 'This question isn’t open any more'); });
  await gone.tick('Claude Code');
  await gone.tick('All projects');
  assert.match(gone.dialog.querySelector('[data-part="failed"]').textContent, /isn’t open any more/);
  assert.equal(gone.dialog.querySelector('[data-part="name-bad"]').textContent, '');
  assert.equal(gone.main.disabled, true);
  gone.close();
});

test('no_yes_to_folders_nobody_saw', async () => {
  for (const answer of [null, {}, { folders: [], takes: null }, { folders: [5], takes: null }, { folders: [HOME] }, { folders: HOME, takes: null }]) {
    const d = install({}, () => answer);
    await d.tick('Claude Code');
    await d.tick('All projects');
    assert.equal(d.main.disabled, true, JSON.stringify(answer));
    assert.match(d.text(), /can’t read/);
    d.close();
  }
});

test('while_a_folder_is_chosen_nothing_can_be_installed', async () => {
  const picking = later();
  let first = true;
  const d = install({}, ask => (ask.folder && !first ? picking.promise : fine(ask)));
  await d.tick('Claude Code');
  await d.tick('One project');
  await d.press('Choose folder…');
  assert.equal(d.main.disabled, false);
  first = false;
  await d.press('Choose folder…');
  assert.equal(d.main.disabled, true);
  // A change meanwhile asks nothing: the project may be another in a moment.
  const before = d.asked.length;
  await d.tick('GitHub Copilot');
  assert.equal(d.asked.length, before);
  assert.equal(d.main.disabled, true);
  picking.give({ folder: '~/code/other' });
  await settle();
  assert.deepEqual(d.asked.at(-1), { name: 'harbor-review', agent: 'both', scope: 'project' });
  assert.match(d.text(), /~\/code\/other/);
  assert.equal(d.main.disabled, false);
  d.close();
});

test('a_name_that_takes_the_place_of_something_is_a_warning', async () => {
  const d = install({}, ask => ({ ...fine(ask), takes: 'your command /code-review <img src=x>' }));
  await d.tick('Claude Code');
  await d.tick('All projects');
  assert.match(d.text(), /This name takes the place of your command \/code-review <img src=x>/);
  assert.equal(d.all('img').length, 0);
  assert.equal(d.main.disabled, false);
  d.close();
});

test('folders_below_the_edge_are_shown_before_a_yes_to_them', async t => {
  const scrolls = t.mock.method(Element.prototype, 'scrollIntoView');
  const d = install();
  const folders = d.dialog.querySelector('[data-part="folders"]');
  let top = 580;
  d.dialog.querySelector('.ws-modal-body').getBoundingClientRect = () => ({ top: 100, bottom: 600 });
  folders.getBoundingClientRect = () => ({ top, bottom: top + 50 });
  for (const words of ['Claude Code', 'All projects']) await d.tick(words);
  assert.equal(scrolls.mock.callCount(), 0, 'the form doesn’t move while somebody still chooses');
  assert.equal(d.main.disabled, false);
  await d.submit();
  assert.equal(d.dialog.open, true);
  sameElement(scrolls.mock.calls[0].this, folders);
  assert.equal(why(d), 'Press Install again to write it there.');
  // They are in sight now, but nobody can have read them yet.
  d.main.click();
  await settle();
  assert.equal(d.dialog.open, true);
  await d.submit();
  assert.deepEqual((await d.choice).folders, [HOME]);
  // Other folders have to be seen again.
  const next = install();
  next.dialog.querySelector('.ws-modal-body').getBoundingClientRect = () => ({ top: 100, bottom: 600 });
  next.dialog.querySelector('[data-part="folders"]').getBoundingClientRect = () => ({ top, bottom: top + 50 });
  for (const words of ['Claude Code', 'All projects']) await next.tick(words);
  await next.submit();
  await next.tick('GitHub Copilot');
  await next.submit();
  assert.equal(next.dialog.open, true);
  top = 500;
  await next.tick('GitHub Copilot');
  await next.submit();
  assert.deepEqual((await next.choice).folders, [HOME], 'in sight, so one press is enough');
});

test('a_slow_double_click_is_no_yes_to_folders_it_brought_into_sight', async t => {
  const pass = clock(t);
  const d = install();
  d.dialog.querySelector('.ws-modal-body').getBoundingClientRect = () => ({ top: 100, bottom: 600 });
  d.dialog.querySelector('[data-part="folders"]').getBoundingClientRect = () => ({ top: 620, bottom: 660 });
  const press = async detail => { d.main.fire('mousedown', { detail }); d.main.fire('mouseup', { detail }); d.main.click(detail); await settle(); };
  for (const words of ['Claude Code', 'All projects']) await d.tick(words);
  pass(1000);
  await press(1);
  assert.equal(why(d), 'Press Install again to write it there.');
  pass(460);
  await press(2);
  assert.equal(d.dialog.open, true);
  pass(460);
  await press(1);
  assert.deepEqual((await d.choice).folders, [HOME]);
});

test('a_click_on_its_way_when_the_folders_come_is_no_yes', async () => {
  const d = install();
  await d.tick('Claude Code');
  await d.tick('All projects');
  assert.equal(d.main.disabled, false);
  d.main.click();
  await settle();
  assert.equal(d.dialog.open, true, 'nobody can have read them yet');
  await d.submit();
  assert.equal((await d.choice).name, 'harbor-review');
});

test('enter_in_a_field_is_no_yes', async () => {
  const d = install();
  await d.tick('Claude Code');
  await d.tick('All projects');
  assert.equal(nameOf(d).fire('keydown', { key: 'Enter' }).defaultPrevented, true);
  assert.equal(d.all('[data-agent]')[0].fire('keydown', { key: 'Enter' }).defaultPrevented, true);
  assert.equal(nameOf(d).fire('keydown', { key: 'a' }).defaultPrevented, false);
  assert.equal(d.main.fire('keydown', { key: 'Enter' }).defaultPrevented, false, 'the button itself is one');
  d.close();
});

test('a_hundred_files_are_drawn_at_once', () => {
  const files = Array.from({ length: 101 }, (_, i) => ({ path: `${'very long folder name/'.repeat(17)}${i}.sh`, size: i, script: true }));
  // Its own work, the best of a few: on a busy computer the clock counts the others' as well.
  let d;
  const took = Math.min(...Array.from({ length: 5 }, () => {
    d?.close();
    const before = process.cpuUsage();
    d = install({ files });
    const { user, system } = process.cpuUsage(before);
    return (user + system) / 1000;
  }));
  assert.ok(took < 200, `${Math.round(took)} ms`);
  assert.equal(d.all('[data-file]').length, 101);
  assert.equal(d.asked.length, 0, 'their texts come when they are opened');
  d.close();
});

// ------------------------------------------------------------------ an update

const update = (more, peek) => show('skill_update', facts('skill_update', more), { peek: async ask => peek(ask) });

test('a_skill_that_tells_the_agent_something_else_says_so_first', () => {
  const docs = Array.from({ length: 99 }, (_, i) => ({ path: `docs/${i}.md`, size: 10, script: false, change: 'added' }));
  const md = change => ({ path: 'SKILL.md', size: 1400, script: false, change });
  const d = update({ files: [...docs, { path: 'run.sh', size: 9, script: true, change: 'added' }, md('changed')] });
  assert.deepEqual(d.all('[data-file]').slice(0, 3).map(el => el.textContent.replace('Can run', '')), ['Changed: SKILL.md1.4 KB', 'New script: run.sh9 B', 'New: docs/0.md10 B']);
  const [first] = d.all('.ws-warning');
  assert.match(first.textContent, /This update changes what the skill tells your agent \(SKILL\.md\)/);
  assert.ok(read(d.dialog).indexOf('tells your agent') < read(d.dialog).indexOf('Author'), 'at the top');
  d.close();
  const same = update({ files: [...docs, md('same')] });
  assert.equal(same.all('[data-file]').at(-1).textContent, 'Same: SKILL.md1.4 KB');
  assert.doesNotMatch(same.text(), /tells your agent/);
  same.close();
});

test('an_update_says_what_the_author_did_scripts_first', async () => {
  const d = update();
  assert.deepEqual(d.all('[data-file]').map(el => el.textContent.replace(/Can run/, '')), [
    'Changed: SKILL.md1.4 KB', 'New script: scripts/new.sh20 B', 'Changed script: scripts/check.sh320 B',
    'New: docs/new.md90 B', 'Removed script: scripts/old.sh', 'Removed: docs/old.md', 'Same: docs/style.md40 B', 'Same: notes.md12 B',
  ]);
  const text = d.text();
  assert.match(text, /The author added or changed 2 files that can run/);
  assert.match(text, /It is written to:\n~\/\.claude\/skills\/harbor-review/);
  // Rust finds the free name only when it writes, so none is promised here.
  assert.match(text, /You changed these files here\. Each is kept in the skill’s folder, with \.yours behind its name, and a number too when that is taken:\ndocs\/style\.md\n/);
  assert.match(text, /These files of yours have the name of a new one\. Each is kept in the skill’s folder, with \.yours behind its name, and a number too when that is taken:\ndocs\/new\.md\n/);
  assert.doesNotMatch(text, /\.md\.yours/);
  assert.match(text, /These files aren’t there any more\. The update brings them back:\nnotes\.md\n/);
  assert.match(text, /These files aren’t there any more, and the author removed them too:\ndocs\/old\.md/);
  assert.match(text, /The update deletes 2 files the author removed/);
  assert.match(text, /Left out/);
  await d.submit();
  assert.equal(await d.choice, true);
  const bare = update({ edited: [], gone: [], aside: [], files: [{ path: 'SKILL.md', size: 4, script: false, change: 'same' }] });
  assert.doesNotMatch(bare.text(), /\.yours|of yours|any more|can run|deletes/);
  assert.match(bare.text(), /The author changed nothing/);
  bare.close();
  const assistant = update({ kind: 'assistant', asks: false });
  assert.match(assistant.text(), /its tools run without asking you/);
  assistant.close();
});

test('a_changed_file_is_compared_with_the_one_on_this_computer', async () => {
  const d = update({}, () => ({ now: page('one\ntwo new\nthree'), was: page('one\ntwo\nthree') }));
  await d.press('scripts/check.sh');
  const panel = d.dialog.querySelector('[data-part="file"]');
  assert.equal(panel.querySelector('.ws-cm-removed').textContent, 'Removed: 1 linetwo');
  assert.equal(panel.querySelector('.ws-cm-added').textContent, 'Added: 1 linetwo new');
  await d.press('Show both texts');
  assert.match(read(panel), /The new copy\n[^]*two new[^]*As it is on this computer\n[^]*two\n/);
  d.close();
});

test('of_two_copies_on_this_computer_that_differ_the_dialog_says_which_it_shows', async () => {
  const copy = { at: '~/.copilot/skills/harbor-review', other: HOME, gone: false };
  const open = async answer => {
    const d = update({}, () => answer);
    await d.press('scripts/check.sh');
    return { d, says: () => read(d.dialog.querySelector('[data-part="file"]')), names: () => d.all('.ws-cm-open button').map(el => el.getAttribute('aria-label')) };
  };
  const differs = /The copy in ~\/\.claude\/skills\/harbor-review is different\./;
  const one = await open({ now: page('one\ntwo new'), was: page('one\ntwo'), copy });
  assert.match(one.says(), differs);
  assert.match(one.says(), /What is in ~\/\.copilot\/skills\/harbor-review, and what the update makes of it\./);
  await one.d.press('Show both texts');
  assert.match(one.says(), differs);
  assert.match(one.says(), /The new copy\n[^]*two new[^]*As it is in ~\/\.copilot\/skills\/harbor-review\n[^]*two\n/);
  assert.doesNotMatch(one.says(), /on this computer/);
  one.d.close();
  // Long ones stand one after the other at once.
  const long = await open({ now: page('a', { next: 1, size: 9 }), was: page('b', { next: 1, size: 9 }), copy: { ...copy, gone: true } });
  assert.match(long.says(), /Connect doesn’t find this file in ~\/\.claude\/skills\/harbor-review\.[^]*As it is in ~\/\.copilot\/skills\/harbor-review\n/);
  assert.doesNotMatch(long.says(), /is different/);
  assert.equal(long.names().at(-1), 'Show more: text of scripts/check.sh, as it is in ~/.copilot/skills/harbor-review');
  long.d.close();
  const same = await open({ now: page('x'), was: page('x'), copy });
  assert.match(same.says(), differs);
  assert.match(same.says(), /The new copy and the one in ~\/\.copilot\/skills\/harbor-review are the same\./);
  same.d.close();
  // Nothing of a path is HTML, and what can't be read is no comparison.
  const evil = await open({ now: page('x'), was: page('y'), copy: { ...copy, at: 'a/<img src=x>\u202e', other: '<b>b</b>' } });
  assert.match(evil.says(), /What is in a\/<img src=x>\\u\{202e\}[^]*, and/);
  assert.match(evil.says(), /The copy in <b>b<\/b> is different/);
  evil.d.close();
  for (const wrong of [null, 'a', {}, { ...copy, at: 1 }, { ...copy, other: null }, { ...copy, gone: 'no' }]) {
    const bad = await open({ now: page('x'), was: page('y'), copy: wrong });
    assert.match(bad.says(), /can’t read/, JSON.stringify(wrong));
    bad.d.close();
  }
});

test('two_copies_that_are_long_or_no_text_stand_one_after_the_other_and_page_alone', async () => {
  const peek = ask => (ask.from
    ? { now: page('new end', { from: 5, size: 12 }), was: page('', { from: 5, size: 4 }) }
    : { now: page('new 1', { next: 5, size: 12 }), was: page('old\n') });
  const d = update({}, peek);
  await d.press('scripts/check.sh');
  const panel = d.dialog.querySelector('[data-part="file"]');
  assert.equal(panel.querySelectorAll('.ws-cm-added').length, 0);
  assert.match(read(panel), /The new copy\n[^]*new 1[^]*As it is on this computer\n[^]*old/);
  await d.press('Show more');
  assert.deepEqual(d.asked.at(-1), { file: 'scripts/check.sh', from: 5 });
  assert.match(read(panel), /new end/);
  assert.equal(read(panel).match(/old/g).length, 1, 'the other side stays as it is');
  d.close();
  const odd = update({}, () => ({ now: page('a'), was: page('\ufffd', { odd: true }) }));
  await odd.press('SKILL.md');
  assert.equal(odd.all('.ws-cm-added').length, 0);
  assert.match(odd.text(), /aren’t text/);
  odd.close();
});

test('a_side_that_isnt_there_and_copies_that_are_the_same_are_said', async () => {
  const cases = [
    [{ now: page('n'), was: null }, /It isn’t on this computer/], [{ now: null, was: page('w') }, /The new copy doesn’t have this file/],
    [{ now: null, was: null }, /Neither the new copy nor this computer has this file/], [{ now: page('x'), was: page('x') }, /Both are the same/],
    [{ now: page('x\ny'), was: page('x\r\ny') }, /Both have the same text\. 1 line differs only in the line end, which isn’t shown/],
    [{ now: page('x\nz'), was: page('x\r\ny') }, /what the update makes of it\. 1 line differs only in the line end/],
    [{ now: page(`q\r\n${'x\r\n'.repeat(10)}z`), was: page(`q\r\n${'x\n'.repeat(10)}y`) }, /10 lines differ only in the line end/], [{ now: page('x') }, /can’t read/], [null, /can’t read/],
    [{ now: page('x'), was: { text: 5 } }, /can’t read/],
  ];
  for (const [answer, words] of cases) {
    const d = update({}, () => answer);
    await d.press('SKILL.md');
    assert.match(read(d.dialog.querySelector('[data-part="file"]')), words, JSON.stringify(answer));
    d.close();
  }
});

test('of_a_file_with_the_name_of_one_of_yours_the_dialog_doesnt_say_it_isnt_there', async () => {
  const files = ['docs/new.md', 'docs/other.md'].map(path => ({ path, size: 9, script: false, change: 'added' }));
  // The disk may take the two for one name.
  const d = update({ files, aside: ['Docs/NEW.md'] }, () => ({ now: page('n'), was: null }));
  const panel = () => read(d.dialog.querySelector('[data-part="file"]'));
  await d.press('docs/new.md');
  assert.match(panel(), /A file of yours has this name: see below\./);
  assert.doesNotMatch(panel(), /isn’t on this computer/);
  assert.match(d.text(), /These files of yours have the name of a new one\.[^\n]*:\nDocs\/NEW\.md/);
  await d.press('docs/other.md');
  assert.match(panel(), /It isn’t on this computer\./);
  d.close();
  // Letters that are another one, or two, without their case.
  for (const [theirs, yours] of [['straße.md', 'STRASSE.md'], ['STRASSE.md', 'straße.md'], ['ſea.md', 'Sea.md']]) {
    const one = update({ files: [{ ...files[0], path: theirs }], aside: [yours] }, () => ({ now: page('n'), was: null }));
    await one.press(theirs);
    assert.match(read(one.dialog.querySelector('[data-part="file"]')), /A file of yours has this name/, `${theirs}, ${yours}`);
    one.close();
  }
});

// ------------------------------------------------------------------ removing

test('that_a_removal_cant_be_undone_stands_before_any_list', () => {
  const d = show('skill_remove', facts('skill_remove', { title: ENDLESS }));
  const top = above(d.dialog, THEIRS);
  assert.match(top, /It stays in CodeMie/);
  assert.match(top, /Connect deletes the 3 files it wrote, also what you changed in them\. You can’t undo this\./);
  for (const el of d.all('.ws-modal-text')) assert.ok(el.textContent.length < 550, el.textContent);
  d.close();
});

test('removing_says_what_is_deleted_and_what_stays', async () => {
  const d = show('skill_remove', facts('skill_remove', { more: 12 }));
  const text = d.text();
  assert.match(text, /They are in each of these folders:\n~\/\.claude\/skills\/harbor-review\n~\/\.copilot\/skills\/harbor-review/);
  assert.match(text, /You changed these\. They are deleted too:\ndocs\/style\.md/);
  assert.match(text, /Connect didn’t write these\. They stay, with their folder:\nmy-notes\.md\nAnd 12 more/);
  assert.match(text, /can’t undo/);
  assert.match(text, /It stays in CodeMie/);
  assert.match(d.main.className, /ws-btn-danger/);
  await d.submit();
  assert.equal(await d.choice, true);
  const one = show('skill_remove', facts('skill_remove', { files: 1, folders: [HOME], edited: [], others: [] }));
  assert.match(one.text(), /Connect deletes the 1 file it wrote\. You can’t undo this\.\nIt is in this folder:/);
  assert.doesNotMatch(one.text(), /You changed|didn’t write/);
  one.close();
});

test('a_skill_whose_folders_are_gone_only_leaves_the_list', async () => {
  const d = show('skill_remove', facts('skill_remove', { missing: true, folders: [], edited: [], others: [] }));
  assert.equal(d.dialog.querySelector('h2').textContent, 'Take this skill off the list?');
  assert.match(d.text(), /Connect finds no folder of it, or only a link\. It touches nothing on this computer/);
  assert.doesNotMatch(d.text(), /deletes|undo/);
  await d.submit();
  assert.equal(await d.choice, true);
});
