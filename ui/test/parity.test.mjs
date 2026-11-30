// The Default view parity check's own logic (ui/test/browser/parity-checks.mjs): comparing two
// sets of records, choosing the screens, and refusing to write a baseline from anything else.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { ALLOWED } from './browser/parity-allowed.mjs';
import { allowancesFor, baselineRecords, chooseScreens, COMMIT, compareRecords, SCREENS, THEMES, WIDTHS, writeProblem } from './browser/parity-checks.mjs';

const row = (text, box = [0, 0, 10, 10]) => ({ tag: 'button', role: 'button', name: text, action: 'x', text, box });
test('a changed text, control or box fails and names its screen', () => {
  for (const now of [[row('B')], [{ ...row('A'), action: 'y' }], [row('A', [0, 0, 11, 10])]])
    assert.match(compareRecords({ 'inbox@1440/dark': [row('A')] }, { 'inbox@1440/dark': now }, []).failures.join(), /inbox@1440\/dark/);
});
test('a missing screen fails', () => assert.equal(compareRecords({ 'today@1000/light': [] }, {}, []).failures.length, 1));
test('an allowed row passes only on its own screens', () => {
  const allow = [{ id: 'new', reason: '§ 9', screens: ['today'], drop: (r, side) => side === 'now' && r.text === 'New' }];
  assert.deepEqual(compareRecords({ 'today@1000/light': [] }, { 'today@1000/light': [row('New')] }, allow), { failures: [], unused: [] });
  assert.equal(compareRecords({ 'inbox@1000/light': [] }, { 'inbox@1000/light': [row('New')] }, allow).failures.length, 1);
});
test('an allowance that matches nothing is reported', () => {
  assert.deepEqual(compareRecords({}, {}, [{ id: 'old', reason: '§ 9', screens: ['today'], drop: () => true }]).unused, ['old']);
});

test('a screen the original does not have fails, and so do the same rows in another order', () => {
  assert.equal(compareRecords({}, { 'today@1000/light': [row('A')] }, []).failures.length, 1);
  const swapped = compareRecords({ 'today@1000/light': [row('A'), row('B')] }, { 'today@1000/light': [row('B'), row('A')] }, []);
  assert.match(swapped.failures.join(), /another order/);
});

test('boxes may move down or grow taller only where the allowed row was dropped, and text never changes', () => {
  const allow = [{ id: 'new', reason: '§ 9', screens: ['today'], drop: (r, side) => side === 'now' && r.text === 'New', boxes: false }];
  const was = [row('A')];
  const moved = row('A', [0, 40, 10, 10]);
  const key = 'today@1000/light';
  assert.deepEqual(compareRecords({ [key]: was }, { [key]: [row('New'), moved] }, allow), { failures: [], unused: [] });
  assert.equal(compareRecords({ [key]: was }, { [key]: [moved] }, allow).failures.length, 1, 'nothing dropped, so boxes count');
  assert.equal(compareRecords({ [key]: was }, { [key]: [row('New'), row('A', [0, 40, 11, 10])] }, allow).failures.length, 1, 'a width still counts');
  assert.equal(compareRecords({ [key]: was }, { [key]: [row('New'), row('B')] }, allow).failures.length, 1, 'other text still counts');
});

test('a boxes function lets only the rows it picks move down or grow taller, and only where the row was dropped', () => {
  const rule = { id: 'new', reason: '§ 9', screens: ['today'], drop: (r, side) => side === 'now' && r.text === 'New', boxes: r => r.text === 'Menu' };
  const key = 'today@1000/light';
  const was = [row('Menu'), row('Content')];
  const fails = (now, allowed = [rule]) => compareRecords({ [key]: was }, { [key]: now }, allowed).failures;
  assert.deepEqual(fails([row('New'), row('Menu', [0, 36, 10, 46]), row('Content')]), []);
  for (const box of [[1, 0, 10, 10], [0, 0, 11, 10]]) assert.match(fails([row('New'), row('Menu', box), row('Content')]).join(), /1 boxes differ/, 'a picked row keeps its x and width');
  for (const box of [[0, 1, 10, 10], [0, 0, 10, 11]]) assert.match(fails([row('New'), row('Menu', [0, 36, 10, 10]), row('Content', box)]).join(), /1 boxes differ/, 'any other row keeps its whole box');
  assert.match(fails([row('Menu', [0, 36, 10, 10]), row('Content')]).join(), /1 boxes differ/, 'nothing dropped, nothing loosened');
  const { drop, ...always } = rule;
  assert.deepEqual(compareRecords({ [key]: was }, { [key]: [row('Menu', [0, 36, 10, 10]), row('Content')] }, [always]), { failures: [], unused: [] });
  assert.deepEqual(compareRecords({ [key]: was }, { [key]: was }, [always]).unused, ['new'], 'a rule without drop that loosened nothing');
});

test('two allowances on one screen loosen only the rows either of them picks', () => {
  const rule = text => ({ id: text, reason: '§ 9', screens: ['today'], drop: (r, side) => side === 'now' && r.text === `New ${text}`, boxes: r => r.text === text });
  const key = 'today@1000/light';
  const run = now => compareRecords({ [key]: [row('A'), row('B'), row('C')] }, { [key]: now }, [rule('A'), rule('B')]).failures;
  const down = [0, 5, 10, 10];
  assert.deepEqual(run([row('New A'), row('New B'), row('A', down), row('B', down), row('C')]), []);
  assert.equal(run([row('New A'), row('A', down), row('B', down), row('C')]).length, 1, 'B’s row was not dropped');
  assert.equal(run([row('New A'), row('New B'), row('A'), row('B'), row('C', down)]).length, 1, 'neither picks C');
});

test('a chosen run keeps the allowances of its screens, used by any one of them', () => {
  const rule = (id, screens) => ({ id, reason: '§ 9', screens, drop: r => r.text === 'New' });
  const allowed = [rule('both', ['today', 'inbox-mail']), rule('skipped', ['calendar'])];
  const kept = allowancesFor(allowed, ['today', 'inbox-mail']);
  assert.deepEqual(kept.map(a => a.id), ['both']);
  const got = compareRecords({ 'today@1000/light': [], 'inbox-mail@1000/light': [] }, { 'today@1000/light': [], 'inbox-mail@1000/light': [row('New')] }, kept);
  assert.deepEqual(got, { failures: [], unused: [] });
});

test('PARITY_SCREENS takes known names and refuses any other', () => {
  assert.deepEqual(chooseScreens(undefined), Object.keys(SCREENS));
  assert.deepEqual(chooseScreens('menu, today'), ['menu', 'today']);
  assert.throws(() => chooseScreens('menu,todya'), /todya/);
  assert.throws(() => chooseScreens(' , '), /PARITY_SCREENS/);
});

test('the baseline is written only from ea5d251’s own ui folder, whole', () => {
  const own = '/repo/ui';
  assert.equal(writeProblem({ write: 'ea5d251', ui: '/tmp/x/ui', own }), '');
  assert.match(writeProblem({ write: 'HEAD', ui: '/tmp/x/ui', own }), /ea5d251/);
  assert.match(writeProblem({ write: 'ea5d251', ui: null, own }), /PARITY_UI/);
  assert.match(writeProblem({ write: 'ea5d251', ui: own, own }), /this checkout/);
  assert.match(writeProblem({ write: 'ea5d251', ui: '/tmp/x/ui', own, screens: 'menu' }), /PARITY_SCREENS/);
});

test('the baseline is ea5d251’s and holds every screen at each width in both themes, unchanged', () => {
  const baseline = JSON.parse(readFileSync(new URL('./fixtures/default-parity.json', import.meta.url), 'utf8'));
  assert.equal(baseline.commit, COMMIT);
  const records = baselineRecords(baseline);
  const keys = Object.keys(SCREENS).flatMap(name => WIDTHS.flatMap(width => THEMES.map(theme => `${name}@${width}/${theme}`)));
  assert.deepEqual(Object.keys(records).sort(), keys.sort());
  for (const [key, rows] of Object.entries(records)) assert.ok(rows.length > 0, key);
  const hash = baseline.screens['menu@1440/dark'];
  baseline.records[hash][0][4] = 'edited';
  assert.throws(() => baselineRecords(baseline), /doesn’t match its hash/);
});

test('each allowance has its own id, quotes § 9 and names real screens', () => {
  assert.equal(new Set(ALLOWED.map(a => a.id)).size, ALLOWED.length);
  for (const a of ALLOWED) {
    assert.match(a.reason, /^§ 9: “.+”$/, a.id);
    assert.ok(a.screens.length && a.screens.every(s => Object.hasOwn(SCREENS, s)), a.id);
  }
});

test('a box picker finds the rows its allowance moves, and no other row of the original', () => {
  const records = baselineRecords(JSON.parse(readFileSync(new URL('./fixtures/default-parity.json', import.meta.url), 'utf8')));
  // How many rows with a box each picker takes in every record of its screens.
  const counts = { 'settings-voice-page': 19, 'menu-pages-card': 17, 'task-home-card': 21, 'open-meeting-card': 19, 'today-automation-tasks': 12 };
  assert.deepEqual(ALLOWED.filter(a => a.boxes !== undefined).map(a => a.id).sort(), Object.keys(counts).sort());
  for (const a of ALLOWED.filter(x => x.boxes !== undefined)) {
    for (const [key, rows] of Object.entries(records).filter(([k]) => a.screens.includes(k.split('@')[0]))) {
      const picked = rows.filter(r => r.box && a.boxes(r));
      assert.equal(picked.length, counts[a.id], `${a.id} in ${key}`);
      // The Settings menu is one column: each of its rows has the same left edge and width.
      if (a.id === 'settings-voice-page') assert.equal(new Set(picked.map(r => `${r.box[0]} ${r.box[2]}`)).size, 1, key);
    }
  }
});

test('the AI page’s new name is allowed only on its two buttons, each side with its own', () => {
  const button = (name, action = 'settings-tab ai') => ({ ...row(name), action, text: '' });
  const compare = (screen, was, now) => compareRecords({ [`${screen}@1440/dark`]: was }, { [`${screen}@1440/dark`]: now }, ALLOWED).failures.length;
  assert.equal(compare('settings-general', [button('Claude'), button('Claude settings')], [button('AI'), button('AI settings')]), 0);
  assert.equal(compare('settings-privacy', [button('Claude')], [button('AI')]), 0);
  assert.equal(compare('settings-privacy', [button('Claude settings')], [button('AI settings')]), 1, 'the link is General’s');
  assert.equal(compare('settings-privacy', [button('AI')], [button('Claude')]), 1, 'the names are not swapped');
  assert.equal(compare('settings-privacy', [button('Claude')], [button('Claude AI')]), 1);
  assert.equal(compare('settings-general', [button('Connect never sends without your review.', '')], [button('Nothing is sent without your click.', '')]), 1);
});
