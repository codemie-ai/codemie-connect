// Browser checks that the Default view still draws the original app's screens (spec
// docs/superpowers/specs/2026-11-30-default-view-parity-design.md, "Verification"), run by
// workspace-e2e.mjs with its MOCKED native bridge. Each screen's visible text, controls and boxes
// are recorded at three widths in both themes, with a fixed clock and time zone, and compared
// with ui/test/fixtures/default-parity.json, recorded from the original's own ui/ folder.
//
// The full run compares this checkout's ui/ with the baseline, every screen. Alone, with
// WORKSPACE_E2E_ONLY=parity, it also takes these (the full run refuses to start with them):
//
//   PARITY_SCREENS=menu,today                compares those screens only
//   PARITY_UI=<dir>                          serves another ui/ folder (the harness, the mock and
//                                            the fixture data stay this checkout's), and
//                                            compares it without parity-allowed.mjs
//   PARITY_UI=<dir> PARITY_WRITE=ea5d251     records the baseline; <dir> must hold ea5d251's ui/
//
// Never record the baseline from this branch's ui/. To record it again:
//   D=$(mktemp -d); git archive ea5d251 ui | tar -x -C "$D"
//   PARITY_UI="$D/ui" PARITY_WRITE=ea5d251 WORKSPACE_E2E_ONLY=parity node ui/test/browser/workspace-e2e.mjs
//
// A screen that can't be reached, a page error, an error toast or an empty record fails. Each
// failing screen's rows are written in full to OUT/parity-<screen>.txt.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { readFile, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { FIXED_NOW } from './compact-checks.mjs';
import { ALLOWED } from './parity-allowed.mjs';

export const COMMIT = 'ea5d251';
export const THEMES = ['dark', 'light'];
export const WIDTHS = [1000, 1440, 1680];
const ZONE = 'Europe/Kyiv';
const BASELINE = fileURLToPath(new URL('../fixtures/default-parity.json', import.meta.url));
const ROOT = fileURLToPath(new URL('../../../', import.meta.url));
const contract = name => JSON.parse(readFileSync(new URL(`../fixtures/contract/${name}.json`, import.meta.url), 'utf8'));

/** The original's Settings menu. Recording checks it against the menu the original draws. */
export const SETTINGS_TABS = ['general', 'ai', 'microsoft', 'appearance', 'layout', 'notifications', 'queues', 'privacy', 'plugins',
  'meetings-transcripts', 'meetings-templates', 'meetings-rules', 'meetings-glossary', 'meetings-tasks',
  'cm-overview', 'cm-profiles', 'cm-agents', 'cm-apps', 'cm-health', 'activity', 'updates'];

const meeting = (id, tab, selected = `.ws-mtg-row[data-id="${id}"][aria-selected="true"]`) => ({
  hash: `#/meetings/${id}/${tab}`,
  shows: [selected, `[data-page="meetings"][data-tab="mtg-${tab}"][aria-selected="true"]`],
});
const message = id => ({
  hash: '#/inbox',
  click: `.ws-inbox-row[data-id="${id}"]`,
  shows: [`.ws-inbox-row[data-id="${id}"][aria-selected="true"]`, `[data-form="reply"][data-id="${id}"]`],
});

/** Every screen: the link that opens it, what is clicked then, and what must show once it is
 *  open (so no screen records the one it fell back to). `menu` records the sidebar only, every
 *  other screen everything but the sidebar. */
export const SCREENS = {
  menu: { hash: '#/today', part: 'sidebar', shows: ['.ws-sidebar [data-route="today"][aria-current="page"]'] },
  today: { hash: '#/today', shows: ['.ws-today-page [data-today-grid]'] },
  'today-customize': { hash: '#/today', click: '[data-action="today-customize"]:not([data-focus])', shows: ['.ws-today-editbar'] },
  'inbox-mail': message('m-reply-1'),
  'inbox-chat': message('c-reply-1'),
  'meeting-notes': meeting('mtg-philips', 'notes'),
  'meeting-transcript': meeting('mtg-philips', 'transcript'),
  'meeting-tasks': meeting('mtg-philips', 'tasks'),
  'meeting-files': meeting('mtg-philips', 'files'),
  'meeting-no-notes': meeting('mtg-roadmap', 'notes'),
  'meeting-upcoming': meeting('ev-week-1', 'notes', '[data-action="meeting-auto"][data-id="ev-week-1"]'), // two days away, so it isn't in the list
  'tasks-board': { hash: '#/tasks', shows: ['[data-action="tasks-view"][data-view="board"][aria-selected="true"]'] },
  'tasks-list': { hash: '#/tasks', click: '[data-action="tasks-view"][data-view="list"]', shows: ['[data-action="tasks-view"][data-view="list"][aria-selected="true"]'] },
  calendar: { hash: '#/calendar', shows: ['.ws-page-calendar'] },
  analytics: { hash: '#/analytics', shows: ['.ws-an-kpis'] },
  'automations-empty': { hash: '#/automations', automations: false, shows: ['.ws-auto-empty'] },
  'automations-list': { hash: '#/automations', shows: ['.ws-auto-row[data-automation="auto-brief"]'] },
  'automations-gallery': { hash: '#/automations/templates', shows: ['.ws-auto-template'] },
  // The same automation from the original on both sides.
  'automations-editor': { hash: '#/automations', click: '[data-action="automation-edit"][data-id="auto-brief"].ws-auto-name', shows: ['dialog[open] #automation-editor'] },
  ...Object.fromEntries(SETTINGS_TABS.map(tab => [`settings-${tab}`, {
    hash: `#/settings/${tab}`, shows: [`.ws-settings-nav [data-tab="${tab}"][aria-current="page"]`],
  }])),
};

/** Settings the original doesn't have. */
const NEW_SETTINGS = ['view', 'hiddenPages', 'tasks', 'menuBar', 'voice', 'askInMenu', 'captureEnabled'];
const NEW_MEETING_SETTINGS = ['openOn', 'actionItems', 'summaryTabs'];
function originalSettings(s) {
  for (const key of NEW_SETTINGS) delete s.settings[key];
  for (const key of NEW_MEETING_SETTINGS) delete s.settings.meetings[key];
}

// ---------------------------------------------------------------- choosing and comparing

/** The screens `PARITY_SCREENS` names, or all of them. Throws on a name it doesn't know. */
export function chooseScreens(names) {
  if (names === undefined) return Object.keys(SCREENS);
  const chosen = [...new Set(names.split(',').map(s => s.trim()).filter(Boolean))];
  const unknown = chosen.filter(s => !Object.hasOwn(SCREENS, s));
  if (unknown.length || !chosen.length) throw new Error(`PARITY_SCREENS: ${unknown.length ? `unknown screen ${unknown.join(', ')}` : 'no screen named'}. Known: ${Object.keys(SCREENS).join(', ')}`);
  return chosen;
}

/** The allowances for at least one of `screens`, so a skipped screen never makes one "unused". */
export const allowancesFor = (allowed, screens) => allowed.filter(a => a.screens.some(s => screens.includes(s)));

/** Why this run can't start with these settings ('' when it can): the options are for the parity
 *  set alone, so the full run never compares less than every screen. */
export function optionsProblem(env) {
  const option = ['PARITY_SCREENS', 'PARITY_UI', 'PARITY_WRITE'].find(name => env[name] !== undefined);
  return option && env.WORKSPACE_E2E_ONLY !== 'parity' ? `${option} works only with WORKSPACE_E2E_ONLY=parity.` : '';
}

/** Why the baseline can't be recorded ('' when it can). `ui` and `own` are real paths. */
export function writeProblem({ write, ui, own, screens }) {
  if (write !== COMMIT) return `PARITY_WRITE must be ${COMMIT}, not ${write}`;
  if (!ui) return `set PARITY_UI to ${COMMIT}'s ui/ folder`;
  if (ui === own) return 'PARITY_UI is this checkout’s ui/ folder';
  if (screens !== undefined) return 'the baseline is recorded whole: unset PARITY_SCREENS';
  return '';
}

/** The app files of `COMMIT`'s ui/ (its tests aside, which are never served) that `ui` doesn't hold unchanged. */
async function changedFromCommit(ui) {
  const list = execFileSync('git', ['ls-tree', '-r', '-z', COMMIT, '--', 'ui/'], { cwd: ROOT, encoding: 'utf8' }).split('\0').filter(Boolean);
  const changed = [];
  for (const line of list) {
    const [meta, path] = line.split('\t');
    if (path.startsWith('ui/test/')) continue;
    const body = await readFile(join(ui, path.slice('ui/'.length))).catch(() => null);
    const blob = body && createHash('sha1').update(`blob ${body.length}\0`).update(body).digest('hex');
    if (blob !== meta.split(' ')[2]) changed.push(path);
  }
  return changed;
}

const line = row => JSON.stringify(row);
const same = (a, b) => a.length === b.length && a.every((row, i) => line(row) === line(b[i]));
const noBoxes = rows => rows.map(row => ({ ...row, box: null }));
/** `rows`, where those `picks` chooses lose what an added row above or inside a box changes: how
 *  far down it is, and its height. */
const acrossOnly = (rows, picks) => rows.map(row => (row.box && picks(row) ? { ...row, box: [row.box[0], null, row.box[2], null] } : row));

/** `rows` less those in `others`, counting repeats. */
function less(rows, others) {
  const left = new Map();
  for (const row of others) left.set(line(row), (left.get(line(row)) || 0) + 1);
  return rows.filter(row => {
    const n = left.get(line(row)) || 0;
    if (n) left.set(line(row), n - 1);
    return !n;
  });
}

/** What differs between two lists of rows: a first line that sums it up, then every row. Order
 *  and boxes are told only once the rows themselves match. */
function describe(base, now) {
  const [a, b] = [noBoxes(base), noBoxes(now)];
  const [gone, added] = [less(a, b), less(b, a)];
  if (gone.length || added.length) return [`${gone.length} rows gone, ${added.length} new`, ...gone.map(r => `- ${line(r)}`), ...added.map(r => `+ ${line(r)}`)].join('\n');
  if (!same(a, b)) {
    const i = a.findIndex((row, n) => line(row) !== line(b[n]));
    return `the same rows in another order\n- ${line(a[i])}\n+ ${line(b[i])}`;
  }
  const moved = base.flatMap((row, i) => (line(row) === line(now[i]) ? [] : [`~ ${line(row)} -> ${JSON.stringify(now[i].box)}`]));
  return [`${moved.length} boxes differ`, ...moved].join('\n');
}

/**
 * Compares two sets of records (`<screen>@<width>/<theme>` → rows). Each failure names its record
 * and lists the rows, or names the `paired` allowance whose matches differ in number; `unused`
 * holds the ids of the allowances that changed nothing.
 */
export function compareRecords(base, now, allowed) {
  const failures = [];
  const used = new Set();
  for (const key of new Set([...Object.keys(base), ...Object.keys(now)])) {
    if (!base[key] || !now[key]) {
      failures.push(`${key}: ${base[key] ? 'no record in this run' : 'not in the baseline'}`);
      continue;
    }
    const rules = allowed.filter(a => a.screens.includes(key.split('@')[0]));
    const dropped = new Set();
    const keep = (rows, side) => rows.filter(row => {
      const hits = rules.filter(a => a.drop?.(row, side));
      hits.forEach(a => dropped.add(a));
      return !hits.length;
    });
    let [was, is] = [keep(base[key], 'base'), keep(now[key], 'now')];
    dropped.forEach(a => used.add(a.id));
    for (const a of rules.filter(x => x.paired)) {
      const [gone, came] = [base[key].filter(row => a.drop(row, 'base')).length, now[key].filter(row => a.drop(row, 'now')).length];
      if (gone !== came) failures.push(`${key}: ${a.id} matches ${gone} in the original and ${came} in this run`);
    }
    const loose = rules.filter(a => (a.boxes === false || typeof a.boxes === 'function') && (!a.drop || dropped.has(a)));
    if (loose.length) {
      if (!same(was, is)) loose.forEach(a => used.add(a.id));
      const picks = row => loose.some(a => a.boxes === false || a.boxes(row));
      [was, is] = [acrossOnly(was, picks), acrossOnly(is, picks)];
    }
    if (!same(was, is)) failures.push(`${key}: ${describe(was, is)}`);
  }
  return { failures, unused: allowed.filter(a => !used.has(a.id)).map(a => a.id) };
}

// ---------------------------------------------------------------- recording

/**
 * The rows of one part of the window in document order: every element with text of its own, a
 * name, a control or a box. `sidebar` is the menu alone; `page` is the rest of the window (dialogs
 * live beside #workspace-app), less the sidebar, the toasts and what is inside iframes. A closed
 * menu's items are recorded too, without a box, since opening it shows them.
 */
const recordOf = (page, part) => page.evaluate(part => {
  const CONTROL = 'button,a[href],input,select,textarea,option,summary,[data-action],[contenteditable],[role=button],[role=tab],[role=option],[role=switch],[role=separator],[role^=menuitem]';
  const NAMED_BY_TEXT = 'button,a[href],summary,[role=button],[role=tab],[role=option],[role^=menuitem]';
  const ROW = 'li,tr,[role=row],[role=listitem],[class$="-row"],[class*="-row "]';
  const BOXED = 'section,article,header,footer,main,aside,nav,form,fieldset,dialog,iframe,h1,h2,h3,h4,h5,h6,button,a[href],summary,input,select,textarea,[role=option],[role=tabpanel]';
  const TITLE = 'h1,h2,h3,h4,h5,h6,strong,th';
  const BOXED_CLASS = /(^|-)(card|tile|pane|page)$/;
  const ROLES = { a: 'link', button: 'button', select: 'combobox', option: 'option', textarea: 'textbox', form: 'form', dialog: 'dialog', h1: 'heading', h2: 'heading', h3: 'heading', h4: 'heading', h5: 'heading', h6: 'heading' };
  const clean = s => String(s ?? '').replace(/\s+/g, ' ').trim();
  const roleOf = (el, tag) => el.getAttribute('role') || (tag === 'input' ? (['checkbox', 'radio'].includes(el.type) ? el.type : 'textbox') : ROLES[tag] || '');
  // The words an element shows, without what is chosen or typed in a field inside it (a row's
  // words also leave out its buttons and links, which have rows of their own).
  const FIELDS = 'select,textarea';
  const wordsOf = (el, skip = FIELDS) => clean([...el.childNodes].map(n => {
    if (n.nodeType === Node.TEXT_NODE) return n.data;
    if (n.nodeType !== Node.ELEMENT_NODE || n.matches(skip)) return '';
    const cs = getComputedStyle(n);
    return cs.display === 'none' || cs.visibility !== 'visible' ? '' : wordsOf(n, skip);
  }).join(' '));
  const labelOf = el => {
    const by = el.getAttribute('aria-labelledby');
    return clean(by ? by.split(/\s+/).map(id => document.getElementById(id)?.textContent).join(' ') : el.getAttribute('aria-label'))
      || (el.labels?.length ? clean([...el.labels].map(l => wordsOf(l)).join(' ')) : '') || clean(el.getAttribute('alt'));
  };
  // Without a name of its own, a row takes its words and any other box its title, so an allowance
  // can tell one row or card from another.
  const nameOf = (el, boxed) => {
    const title = boxed && el.querySelector(TITLE);
    const name = labelOf(el) || (el.matches(NAMED_BY_TEXT) ? wordsOf(el) : el.matches(ROW) ? wordsOf(el, `${FIELDS},${NAMED_BY_TEXT}`) : title ? wordsOf(title) : '');
    return [...new Set([name, clean(el.getAttribute('title'))])].filter(Boolean).join(' · ');
  };
  const actionOf = el => [el.dataset.action || el.dataset.form || el.getAttribute('href') || '', el.dataset.route, el.dataset.tab, el.dataset.lane].filter(Boolean).join(' ');
  const textOf = (el, tag) => {
    if (tag === 'input' && ['checkbox', 'radio'].includes(el.type)) return el.checked ? 'on' : 'off';
    if (tag === 'input' || tag === 'textarea') return clean(el.value || el.placeholder);
    if (tag === 'select') return clean([...el.selectedOptions].map(o => o.textContent).join(', '));
    return clean([...el.childNodes].filter(n => n.nodeType === Node.TEXT_NODE).map(n => n.data).join(' '));
  };
  const rows = [];
  // `told`: the words here are already the name of the button, link or row around them.
  const walk = (el, told) => {
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || el.matches('.ws-toasts') || (part === 'page' && el.matches('.ws-sidebar'))) return;
    if (cs.visibility === 'visible') {
      const tag = el.tagName.toLowerCase();
      const boxed = el.matches(`${BOXED},${ROW}`) || [...el.classList].some(c => BOXED_CLASS.test(c));
      const shown = boxed && el.checkVisibility();
      const name = nameOf(el, boxed);
      const text = textOf(el, tag);
      if (shown || name || (text && !told) || tag === 'img' || el.matches(CONTROL)) {
        const r = el.getBoundingClientRect();
        rows.push({ tag, role: roleOf(el, tag), name, action: actionOf(el), text, box: shown ? [r.x, r.y, r.width, r.height].map(Math.round) : null });
      }
    }
    const tells = el.matches(`${NAMED_BY_TEXT},${ROW}`) ? !labelOf(el) : told;
    for (const child of el.children) walk(child, tells);
  };
  const root = part === 'sidebar' ? document.querySelector('.ws-sidebar') : document.body;
  if (root) walk(root, false);
  return rows;
}, part);

/** Holds every endless animation at its start and jumps the others to their end. */
const holdAnimations = page => page.evaluate(async () => {
  await document.fonts.ready;
  document.getAnimations().forEach(a => {
    if (a.effect?.getComputedTiming().iterations === Infinity) { a.pause(); a.currentTime = 0; } else a.finish();
  });
});

/** The rows once two records 400 ms apart are equal: a page also draws what it reads after it opens. */
async function stableRecord(page, part, settled) {
  let before = null;
  for (let i = 0; i < 8; i++) {
    await settled(page);
    await holdAnimations(page);
    const rows = await recordOf(page, part);
    if (before && same(before, rows)) return rows;
    before = rows;
    await page.waitForTimeout(400);
  }
  throw new Error('the screen never stopped changing');
}

/** Opens `name` and records it. Throws if it can't be reached or shows an error. */
async function capture({ open, settled }, name, width, theme, { listsTabs = false } = {}) {
  const screen = SCREENS[name];
  const analytics = { status: { ...contract('analytics-status'), failedDays: [], lastFetchAt: FIXED_NOW - 60_000 }, summary: contract('analytics-summary') };
  const { page, context, errors } = await open({
    theme, width, height: 900, now: FIXED_NOW, timezoneId: ZONE, hash: screen.hash, analytics,
    tasks: true, meetings: true, automations: screen.automations ?? true, enable: ['mail_send', 'chat_send'], patch: originalSettings,
  });
  try {
    if (screen.click) {
      await settled(page);
      await page.click(screen.click).catch(error => { throw new Error(`can’t click ${screen.click}: ${error.message}`); });
    }
    for (const selector of screen.shows) await page.waitForSelector(selector).catch(error => { throw new Error(`${selector} doesn’t show: ${error.message}`); });
    const rows = await stableRecord(page, screen.part || 'page', settled);
    // Still open: nothing it read since has moved it to another screen.
    for (const selector of screen.shows) if (await page.locator(selector).count() === 0) throw new Error(`${selector} went away`);
    const toasts = await page.locator('.ws-toast-error').allInnerTexts();
    if (errors.length || toasts.length) throw new Error(`errors on the page: ${[...errors, ...toasts].join(' | ')}`);
    if (!rows.length) throw new Error('nothing was recorded');
    if (listsTabs) {
      const tabs = await page.locator('.ws-settings-nav [data-action="settings-tab"]').evaluateAll(list => list.map(el => el.dataset.tab));
      if (tabs.join() !== SETTINGS_TABS.join()) throw new Error(`the Settings menu has ${tabs.join(', ')}`);
    }
    return rows;
  } finally {
    await context.close().catch(() => {});
  }
}

const sha256 = rows => createHash('sha256').update(JSON.stringify(rows)).digest('hex');

/** The baseline as a file: each different record once, by its hash, with a row to a line as
 *  `[tag, role, name, action, text, box]`. */
function fixtureText(records) {
  const screens = {};
  const byHash = {};
  for (const key of Object.keys(records).sort()) {
    const rows = records[key].map(r => [r.tag, r.role, r.name, r.action, r.text, r.box]);
    screens[key] = sha256(rows);
    byHash[screens[key]] = rows;
  }
  const body = Object.entries(byHash).map(([hash, rows]) => `"${hash}":[\n${rows.map(line).join(',\n')}\n]`).join(',\n');
  return `{"commit":"${COMMIT}","screens":${JSON.stringify(screens, null, 1)},\n"records":{\n${body}\n}}\n`;
}

/** The baseline file's records by key. Throws when one doesn't match its hash. */
export function baselineRecords({ screens, records }) {
  return Object.fromEntries(Object.entries(screens).map(([key, hash]) => {
    if (!records[hash] || sha256(records[hash]) !== hash) throw new Error(`the baseline of ${key} doesn’t match its hash`);
    return [key, records[hash].map(([tag, role, name, action, text, box]) => ({ tag, role, name, action, text, box }))];
  }));
}

export async function parityChecks({ open, check, assert, settled, OUT, ui, own }) {
  const chosen = chooseScreens(process.env.PARITY_SCREENS);
  const write = process.env.PARITY_WRITE;
  if (write !== undefined) {
    const problem = writeProblem({ write, ui, own, screens: process.env.PARITY_SCREENS });
    if (problem) throw new Error(`The parity baseline was not written: ${problem}.`);
    const changed = await changedFromCommit(ui);
    if (changed.length) throw new Error(`The parity baseline was not written: ${changed.length} files in PARITY_UI are not ${COMMIT}’s, such as ${changed[0]}.`);
  }

  const now = {};
  const broken = [];
  const jobs = chosen.flatMap(name => WIDTHS.flatMap(width => THEMES.map(theme => ({ name, width, theme }))));
  const worker = async () => {
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const { name, width, theme } = job;
      const key = `${name}@${width}/${theme}`;
      try {
        now[key] = await capture({ open, settled }, name, width, theme, { listsTabs: write !== undefined && name === 'settings-general' });
      } catch (error) {
        broken.push(`${key}: ${error.message}`);
      }
    }
  };
  await Promise.all(Array.from({ length: 4 }, worker));

  // `check` looks for open dialogs on the last opened page, so it needs one that is still open.
  const { context } = await open({ now: FIXED_NOW });
  const ofScreen = (list, name) => list.filter(f => f.startsWith(`${name}@`)).sort();
  if (write !== undefined) {
    await check(`parity: the baseline is recorded from ${COMMIT}`, async () => {
      assert(!broken.length, `not written; ${broken.length} records failed, first ${broken[0]}`);
      await writeFile(BASELINE, fixtureText(now));
    });
  } else {
    const baseline = JSON.parse(await readFile(BASELINE, 'utf8'));
    const base = Object.fromEntries(Object.entries(baselineRecords(baseline)).filter(([key]) => chosen.includes(key.split('@')[0])));
    // The allowances are this checkout's differences: another ui/ folder must match exactly.
    const allowed = !ui || ui === own ? allowancesFor(ALLOWED, chosen) : [];
    const { failures, unused } = compareRecords(base, now, allowed);
    // A record that failed has its own reason; "no record in this run" would only repeat it.
    const missing = failures.filter(f => !broken.some(b => b.startsWith(f.slice(0, f.indexOf(':') + 1))));
    for (const name of chosen) {
      const problems = [...ofScreen(broken, name), ...ofScreen(missing, name)];
      const file = join(OUT, `parity-${name}.txt`);
      await rm(file, { force: true });
      if (problems.length) await writeFile(file, `${problems.join('\n\n')}\n`);
      await check(`parity ${name}`, () => assert(!problems.length, problems.map(p => p.split('\n')[0]).join(' | ')));
    }
    await check('parity: every allowance is used', () => assert(!unused.length, `unused: ${unused.join(', ')}`));
    await check(`parity: the baseline is ${COMMIT}’s`, () => assert(baseline.commit === COMMIT, `recorded from ${baseline.commit}`));
  }
  await context.close().catch(() => {});
}
