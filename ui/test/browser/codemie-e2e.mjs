// The CodeMie plugin end to end: Connect's real window code, frame shim, native service and plugin
// host with the plugin's real files, against a CodeMie server that isn't one.
//
//   CONNECT_CODEMIE_PLUGINS_DIR=<checkout with marketplace.json> \
//   PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core node ui/test/browser/codemie-e2e.mjs
//
// The native half is `src-tauri/tests/codemie_e2e.rs`, built and started here with `cargo test`;
// CODEMIE_E2E_HARNESS=<program> starts one that is built already. CODEMIE_E2E_ONLY=<words> runs the
// scenes whose name has them (and the sign-in). Of Connect only its Tauri window is a stand-in: what
// the window asks of plugins goes to the native half, all else gets a small answer of its own.
//
// Everything is on this computer and invented. Pictures go to output/playwright/codemie-e2e/
// (git-ignored). Exit code 1 on any failure.
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { appendFile, mkdir, readFile, readdir, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { extname, join, normalize } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { aiStatus, aiUsage, buildSnapshot, dataLocation } from '../fixtures/workspace-fixture.mjs';
import { startFake } from './codemie-fake-server.mjs';
import { SITES, startSites } from './codemie-fake/icons.mjs';
import { TALK, WEB_TALK } from './codemie-fake/texts.mjs';

const ROOT = fileURLToPath(new URL('../../../', import.meta.url));
const UI = join(ROOT, 'ui');
const OUT = join(ROOT, 'output/playwright/codemie-e2e');
const { CONNECT_CODEMIE_PLUGINS_DIR: PLUGINS, PLAYWRIGHT_CORE: CORE, CODEMIE_E2E_HARNESS: BUILT, CODEMIE_E2E_ONLY: ONLY } = process.env;
if (!PLUGINS?.trim()) {
  console.log('skipped: set CONNECT_CODEMIE_PLUGINS_DIR to a codemie-connect-plugins checkout');
  process.exit(0);
}
const playwright = await import(CORE ? pathToFileURL(join(CORE, 'index.js')).href : 'playwright-core');
const chromium = playwright.chromium || playwright.default.chromium;

const assert = (is, message) => { if (!is) throw new Error(message); };
const same = (got, want, what) => assert(JSON.stringify(got) === JSON.stringify(want), `${what}: ${JSON.stringify(got)}, not ${JSON.stringify(want)}`);
const sleep = ms => new Promise(done => setTimeout(done, ms));
/** Waits until `is()` gives something, and gives that. */
async function until(is, what, ms = 8000) {
  for (const end = Date.now() + ms; ; await sleep(25)) {
    const got = await is();
    if (got) return got;
    if (Date.now() > end) throw new Error(`${what}: not within ${ms} ms`);
  }
}

// ---------------------------------------------------------------- the native half

/** Starts it, and gives `{ask(path, body), file(path), home, close}`. */
async function startHarness() {
  const own = ['--ignored', '--nocapture'];
  const [program, args] = BUILT ? [BUILT, own]
    : ['cargo', ['test', '--manifest-path', join(ROOT, 'src-tauri/Cargo.toml'), '--test', 'codemie_e2e', '--', ...own]];
  const child = spawn(program, args, { stdio: ['pipe', 'pipe', 'inherit'], detached: true });
  const gone = new Promise(done => { child.once('close', done); child.once('error', done); });
  // It ends when its input does, so it goes when this run does, however that ends. If it doesn't, its
  // whole group is ended: cargo starts the test as a program of its own.
  const close = async () => {
    child.stdin.end();
    const late = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL'); } catch { /* gone */ } }, 10_000);
    await gone;
    clearTimeout(late);
  };
  let first = null;
  createInterface({ input: child.stdout }).on('line', line => {
    const said = /codemie-e2e (\{.*\})/.exec(line)?.[1];
    if (said) first = JSON.parse(said); else if (line.trim()) console.log(`  native: ${line}`);
  });
  const late = sleep(BUILT ? 60_000 : 20 * 60_000).then(() => 'late');
  const ready = until(() => first, 'the native half', 20 * 60_000);
  const how = await Promise.race([ready.then(() => 'ready'), gone.then(() => 'gone'), late]);
  if (how !== 'ready') { await close(); throw new Error(`the native half didn't start (${how})`); }
  const { port, token, home } = first;
  const post = (path, body = {}) => fetch(`http://127.0.0.1:${port}${path}`, {
    method: 'POST', headers: { 'content-type': 'application/json', 'x-token': token }, body: JSON.stringify(body),
  });
  /** As Tauri's `invoke`: a failure comes as `{code, message}`. */
  const ask = async (path, body) => {
    const answer = await post(path, body);
    const value = await answer.json();
    return answer.ok ? { value } : { error: value };
  };
  return { token, home, ask, close, file: path => post('/file', { path }), seen: async () => (await ask('/seen')).value };
}

// ---------------------------------------------------------------- the window's files

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.ttf': 'font/ttf', '.json': 'application/json' };
const FRAMES = '/plugin-frames/';

/** Serves `ui/` and, under `/plugin-frames/`, what the native half serves as `connect-plugin://`. */
async function startUi(native) {
  const server = createServer(async (req, res) => {
    const { origin, pathname, search } = new URL(req.url, base);
    try {
      if (pathname.startsWith(FRAMES)) {
        const got = await native.file(pathname.slice(FRAMES.length) + search);
        const headers = Object.fromEntries(['content-type', 'x-content-type-options', 'access-control-allow-origin', 'cache-control'].map(k => [k, got.headers.get(k)]).filter(([, v]) => v));
        // Chrome doesn't know the scheme, so the plugin's origin is this server's.
        const csp = got.headers.get('content-security-policy').replace(/connect-plugin:\/\/[a-z0-9-]+|http:\/\/connect-plugin\.[a-z0-9-]+\.localhost/g, origin);
        res.writeHead(got.status, { ...headers, 'content-security-policy': csp });
        res.end(Buffer.from(await got.arrayBuffer()));
        return;
      }
      const path = normalize(decodeURIComponent(pathname)).replace(/^\/+/, '') || 'index.html';
      const body = await readFile(join(UI, path));
      res.writeHead(200, { 'content-type': TYPES[extname(path)] || 'application/octet-stream' });
      res.end(body);
    } catch {
      res.writeHead(404);
      res.end();
    }
  });
  let base = 'http://127.0.0.1';
  await new Promise(done => server.listen(0, '127.0.0.1', done));
  base = `http://127.0.0.1:${server.address().port}`;
  return { base, close: () => new Promise(done => { server.close(done); server.closeAllConnections(); }) };
}

// ---------------------------------------------------------------- the window's Tauri

/** Runs in the page. Plugin requests go to `__native`; the workspace is the fixture's, and stands still. */
function installBridge({ snapshot, plain, frameBase }) {
  if (window.top !== window) return;
  const clone = v => JSON.parse(JSON.stringify(v ?? null));
  const native = async (cmd, args) => {
    const { value, error } = await window.__native(cmd, clone(args));
    if (error) throw error;
    return value;
  };
  const invoke = async (cmd, args = {}) => {
    if (cmd === 'plugins_request' || cmd === 'plugin_call') return native(cmd, args);
    if (cmd === 'smoke_mode') return { smoke: false, probe: false, dev: true, pluginFrameBase: frameBase };
    if (cmd === 'workspace_request') {
      const { op } = args.request;
      if (op === 'snapshot') return clone({ snapshot, authPending: null, authError: null, scope: 'e2e' });
      if (Object.hasOwn(plain.workspace, op)) return clone(plain.workspace[op]);
    } else if (Object.hasOwn(plain.commands, cmd)) return clone(plain.commands[cmd]);
    throw { code: 'unavailable', message: `Not in this run: ${cmd} ${args.request?.op ?? ''}` };
  };
  window.__TAURI__ = { core: { invoke }, event: { listen: async () => () => {} } };
}

/** What the rest of Connect asks for while it starts. */
const plainAnswers = snapshot => ({
  workspace: {
    revision: { revision: snapshot.revision }, changes_since: { reset: true },
    ai_status: aiStatus(), ai_usage: aiUsage(),
  },
  commands: {
    get_app_version: '3.2.0', storage_status: { status: 'ready', custom: false }, data_location_get: dataLocation('default'), runtime_ready: true,
    ensure_runtime: null, check_for_update: null, updates_status: null, codemie_org_defaults: null, codemie_app_states: [], workspace_installer_busy: null,
    check_handshake_state: { global_found: false, global_version: null, bundled_takes_precedence: false },
    read_codemie_profiles: { state: 'valid', active: 'work', account: 'mira@example.com', profiles: [{ name: 'work', provider: 'ai-run-sso', model: 'plain', codemieUrl: 'https://codemie.example.com', codemieProject: 'harbor' }] },
    check_profile_status: { state: 'signed_in', detail: '', code: 0 }, run_capture: { code: 0, stdout: '', stderr: '' }, run_stream: 0,
  },
});

// ---------------------------------------------------------------- the run

/** Between two pieces of an answer, ms. */
const PACE = 8;
const started = [];
/** Whatever this run started ends here, also after a failure. */
async function endAll() {
  for (const one of started.splice(0).reverse()) await one.close().catch(error => console.error(error));
}
setTimeout(() => { console.error('The run took too long.'); process.exit(1); }, 30 * 60_000).unref();

await mkdir(OUT, { recursive: true });
/** All that the window was given by the native half, as text. */
const received = [];
/** What the browser complained about, and what a frame did that it may not. */
const complaints = [];
/** How many files the plugin's frame asked for. */
let framed = 0;
/** What the server gives nobody but Connect. */
const secrets = new Set();
const results = [];
const times = [];
let memory = null;
let fake;
let native;
let sites;
let ui;
let browser;
let page;

/** A scene: each begins with no dialog open. */
async function scene(name, run, { always = false } = {}) {
  if (ONLY && !always && !name.includes(ONLY)) return;
  try {
    // Not with Escape: after a scene that failed the plugin's page may have the keyboard.
    for (let i = 0; i < 3 && await page.locator('.ws-modal[open]').count(); i++) await dialog('[data-modal-close]').first().click();
    await run();
    results.push(true);
    console.log(`✔ ${name}`);
  } catch (error) {
    results.push(false);
    console.log(`✖ ${name} — ${String(error.message).split('\n').slice(0, 3).join(' ')}`);
    await page.screenshot({ path: join(OUT, `FAIL-${name.replace(/[^a-z0-9]+/gi, '-')}.png`) }).catch(() => {});
    if (always) throw error;
  }
}
/** A time that was measured, and the most it may be if somebody said so. */
function time(what, ms, most = null) {
  times.push(`  ${ms.toFixed(0).padStart(5)} ms  ${what} (${most ? `at most ${most}` : 'not judged'})`);
  assert(most === null || ms <= most, `${what} took ${ms.toFixed(0)} ms, more than ${most}`);
}

const FRAME = 'iframe[data-plugin-frame="codemie"]';
/** In the plugin's page. */
const cm = selector => page.frameLocator(FRAME).locator(selector);
const inFrame = (run, arg) => page.frames().find(f => f.url().includes(`${FRAMES}codemie/`)).evaluate(run, arg);
/** How long it takes from a click on this until so many messages are drawn. */
const drawn = (press, count) => inFrame(([press, count]) => new Promise(done => {
  const began = performance.now();
  const look = () => { if (document.querySelectorAll('.cmx .turns article').length === count) done(performance.now() - began); else requestAnimationFrame(look); };
  document.querySelector(`.cmx ${press}`).click();
  look();
}), [press, count]);
/** In Connect's own dialog. */
const dialog = selector => page.locator(`.ws-modal[open] ${selector}`);
/** Drawn and at rest: before that its button takes no click, and one for anything else in it may
 *  still go to the page under it. */
const atRest = () => page.locator('.ws-modal[open]:not([data-still])').waitFor();
async function yes(button = '.ws-modal-footer button[type=submit]') {
  await atRest();
  await dialog(button).click();
}
const isTitled = async title => { await page.locator('.ws-modal[open]', { hasText: title }).waitFor(); await atRest(); };
const closed = () => until(async () => !await page.locator('.ws-modal[open]').count(), 'the dialog closes');

/** Opens Connect's window in a browser of its own, on one of its pages. */
async function openWindow({ theme, hash }) {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: theme, deviceScaleFactor: 1 });
  page = await context.newPage();
  page.setDefaultTimeout(10_000);
  page.on('pageerror', e => complaints.push(`error: ${e.message}`));
  page.on('console', m => { if (m.type() === 'error' && !/favicon/.test(`${m.text()} ${m.location().url}`)) complaints.push(`console: ${m.text()}`); });
  page.on('request', r => {
    if (r.frame() === page.mainFrame()) return;
    framed++;
    if (!r.url().startsWith(`${ui.base}${FRAMES}codemie/`)) complaints.push(`the frame asked for ${r.url()}`);
  });
  await page.exposeBinding('__native', async ({ frame }, cmd, args) => {
    if (frame !== page.mainFrame()) { complaints.push('the frame has the native bridge'); return { error: { code: 'permission', message: 'No.' } }; }
    const answer = await native.ask(`/${cmd}`, args);
    received.push(JSON.stringify(answer));
    return answer;
  });
  const snapshot = buildSnapshot(Date.now(), { theme });
  await page.addInitScript(`(${installBridge})(${JSON.stringify({ snapshot, plain: plainAnswers(snapshot), frameBase: ui.base + FRAMES })})`);
  await page.goto(`${ui.base}/index.html${hash}`);
  await page.locator('.ws-sidebar').waitFor();
}
/** Goes to a page of the plugin by its address, as a click on a link in Connect does. */
const goTo = route => page.evaluate(hash => { location.hash = hash; }, `#/p/codemie/${route}`);

/** The plugin's frame has its place. On a page of Settings that just opened it is one pixel high for a
 *  moment, and a press in it lands beside it. */
const still = () => until(async () => {
  const place = async () => JSON.stringify(await page.locator(FRAME).boundingBox());
  const before = await place();
  await sleep(150);
  return before === await place();
}, 'the frame stands still');

/** Signs in through Connect's dialogs and the browser it opens. */
async function signIn(person, name) {
  const before = (await native.seen()).opened.length;
  await cm('[data-act=sign-in]').first().click();
  await isTitled('Sign in to CodeMie');
  await dialog('[name=address]').fill(fake.url);
  await yes();
  await isTitled('Waiting for your browser');
  const address = (await until(async () => (await native.seen()).opened.slice(before), 'the browser opens'))[0];
  assert(address.startsWith(`${fake.url}/v1/auth/login/`), `the browser was sent to ${address}`);
  const web = await page.context().newPage();
  await web.goto(address);
  await web.locator(`button[value=${person}]`).click();
  await isTitled('Is this you?');
  await web.close();
  assert((await dialog('.ws-modal-body').innerText()).includes(name), 'the dialog doesn’t name who signed in');
  await yes();
  await closed();
  for (const { cookie, bearer } of fake.state.sessions) for (const s of [...cookie.split(','), bearer.replace('Bearer ', '')]) secrets.add(s);
}

// ---------------------------------------------------------------- the chat page

const box = '.composer textarea';
const last = '.turns article.bot >> nth=-1';
const bodies = () => fake.state.said.map(s => s.body);
async function openChat(id) {
  await goTo(`chat/${id}`);
  await cm('.turns article.bot').first().waitFor();
}
/** A chat of this run's own, with an assistant. */
async function newChat(assistant = 'tide-desk') {
  await goTo(`chat/new/${assistant}`);
  await cm('.welcome h2').waitFor();
  await until(async () => await cm('.turns').count() === 0, 'the new chat is empty');
}
async function send(text) {
  const had = fake.state.said.length;
  await cm(box).fill(text);
  await cm(box).press('Enter');
  await until(() => fake.state.said.length > had, 'the message reaches CodeMie');
}
/** The newest answer is there, whole. */
async function answered(words) {
  await cm(`${last} >> .answer`).filter({ hasText: words }).waitFor({ timeout: 20_000 });
  await until(async () => await cm('.turns article[aria-busy=true]').count() === 0, 'the answer ends', 20_000);
}
const under = () => cm(`${last} >> .msg-in`).innerText();

try {
  fake = await startFake({ pace: PACE });
  started.push(fake);
  native = await startHarness();
  started.push(native);
  sites = await startSites();
  started.push(sites);
  await native.ask('/sites', { port: sites.port, names: SITES });
  ui = await startUi(native);
  started.push(ui);
  browser = await chromium.launch();
  started.push(browser);
  await openWindow({ theme: 'light', hash: '#/p/codemie/chat' });

  await scene('sign in through Connect’s dialogs and the browser', async () => {
    await cm('.gate').waitFor();
    await signIn('u-mira', 'Mira Holt');
    await cm('.rail-chat[data-id=c-rounds]').waitFor();
    memory = [(await native.seen()).memory?.now];
  }, { always: true });

  await scene('the first page is there at once', async () => {
    await page.evaluate(() => { location.hash = '#/today'; });
    await cm('.rail').waitFor({ state: 'hidden' });
    // A page that was read before is only shown again: this is one that wasn't.
    await page.reload();
    await page.locator('.ws-sidebar').waitFor();
    await until(() => page.frames().some(f => f.url().includes(`${FRAMES}codemie/`)), 'the frame');
    await until(() => inFrame(() => document.getElementById('cx-root') !== null).catch(() => false), 'the frame starts');
    await sleep(500);
    const asked = fake.log.length;
    const began = Date.now();
    await goTo('chat');
    await inFrame(() => new Promise(done => {
      const look = () => { if (document.querySelectorAll('.cmx .rail-chat[data-act=chat]').length > 20) done(); else requestAnimationFrame(look); };
      look();
    }));
    const ms = Date.now() - began;
    assert(fake.log.slice(asked).some(r => JSON.stringify(r).includes('/v1/conversations')), 'the list of chats was kept from before');
    time('first page: from a click to the list of chats', ms, 300);
    await page.screenshot({ path: join(OUT, 'chat-light.png') });
  });

  await scene('assistants have icons, and a diagram is drawn', async () => {
    const codemie = (op, args) => native.ask('/plugins_request', { op: 'frame_codemie', data: { id: 'codemie', op, args, onScreen: true } });
    const { value: { value: { items } } } = await codemie('assistants.list', { scope: 'project' });
    const icons = {};
    for (const { id, icon } of items) {
      const { value: { value } } = await codemie('assistants.icon', { assistant: id });
      icons[id] = [icon, value && value.data.slice(0, value.data.indexOf(';'))];
      // The plugin's page may show it, and nothing else of it.
      if (value) assert(await inFrame(async src => { const i = new Image(); i.src = src; await i.decode(); return i.naturalWidth === 96; }, value.data), `${id} can’t be drawn`);
    }
    const [png, none] = [[true, 'data:image/png'], [true, null]];
    // One is an SVG, one is gone from the server, and one lies in somebody's own network.
    const want = { 'tide-desk': png, 'harbor-office': none, 'berth-clerk': png, 'notice-board': none, 'pilot-line': [false, null], 'quiet-clerk': [false, null] };
    same(Object.fromEntries(Object.keys(want).map(id => [id, icons[id]])), want, 'the icons');
    const told = sites.log.flatMap(r => Object.keys(r.headers)).filter(name => !['accept', 'host', 'user-agent'].includes(name));
    same([sites.log.length, told], [3, []], 'what the other sites hear');
    same([...new Set(sites.log.map(r => r.headers['user-agent']))], ['CodeMie-Connect'], 'who asks them');

    const draw = async code => { const { value, error } = await codemie('files.diagram', { code }); return error?.code ?? value.value.data.slice(0, 14); };
    fake.control.draws(false);
    const off = await draw('graph TD; A-->B');
    fake.control.draws(true);
    same([await draw('graph TD; A-->B'), await draw('Good morning'), off], ['data:image/png', 'bad', 'server'], 'diagrams');
  });

  await scene('an icon and a diagram are seen in a chat', async () => {
    await newChat();
    await send('draw it');
    await answered('The way of a ship');
    const isDrawn = selector => until(() => cm(`${last} >> ${selector}`).evaluate(el => getComputedStyle(el).backgroundImage.startsWith('url("data:image/png;')), `${selector} has its picture`);
    await isDrawn('.face[data-icon="tide-desk"]');
    await isDrawn('.diagram .drawing');
    await page.screenshot({ path: join(OUT, 'diagram-light.png') });
    await cm(`${last} >> .diagram`).getByText('Show code').click();
    await cm(`${last} >> .diagram code`).getByText('Lock --> Berth').waitFor();
  });

  await scene('the list of chats has sections, and a folder with old chats only', async () => {
    const own = [...fake.state.chats.values()].filter(c => c.owner === 'u-mira').sort((a, b) => a.update_date - b.update_date);
    assert(own.length > 200, 'all chats are on the first page');
    own[0].folder = 'Last winter';
    fake.state.folders.get('u-mira').push('Last winter');
    await page.reload();
    await cm('.rail-folders [data-act=rail-part]').click();
    await cm('.rail-folders [data-name="Last winter"]').click();
    await cm(`.rail-in .rail-chat[data-id="${own[0].id}"]`).waitFor();
    same(await cm('.rail-list h2 .rail-part').allTextContents(), ['Pinned', 'Recent assistants', 'Recent chats', 'Folders'], 'the sections');
    await page.screenshot({ path: join(OUT, 'folders-light.png') });
  });

  await scene('a message is in the chat before CodeMie has it, and back in its box after a refusal', async () => {
    await newChat();
    const had = fake.state.said.length;
    fake.control.hold({ early: true });
    try {
      await cm(box).fill('Good morning');
      await cm(box).press('Enter');
      await cm('.turns article.user .bubble').getByText('Good morning').waitFor();
      same([await cm(box).inputValue(), fake.state.said.length], ['', had], 'the box, and the messages at CodeMie');
    } finally {
      fake.control.goOn();
    }
    await answered('');
    same([await cm('.turns article.user').count(), fake.state.said.length], [1, had + 1], 'the message is there once');
    await cm(box).fill('blocked, I think');
    await cm(box).press('Enter');
    await cm('.cmx').getByText('Not sent.').waitFor();
    same([await cm(box).inputValue(), await cm('.turns article.user').count()], ['blocked, I think', 1], 'the box, and the messages in the chat');
  });

  await scene('a message with a file', async () => {
    const file = join(native.home, 'berths.csv');
    await writeFile(file, 'berth,ship\n1,Corvina\n');
    await native.ask('/pick', { files: [file] });
    await newChat();
    await cm('[data-act=attach]').click();
    await cm('.composer .files').getByText('berths.csv').waitFor();
    await send('What is in this file?');
    await answered(TALK[0][1].slice(0, 13));
    await cm('.turns article.user .files').getByText('berths.csv').waitFor();
    const { body } = fake.state.said.at(-1);
    same(body.file_names?.length, 1, 'files of the message');
    // CodeMie keeps one file per person and name, so Connect puts an id in front.
    const there = [...fake.state.files].find(([name]) => /^u-mira\/[0-9a-f-]{36}_berths\.csv$/.test(name));
    assert(there && String(there[1]).includes('Corvina'), 'the file isn’t in CodeMie');
  });

  await scene('a picture an assistant made is looked at and saved', async () => {
    await newChat();
    await send('make a file');
    await answered('Here are the tides of December');
    await cm(`${last} >> .answer [data-act=file]`).first().click();
    const picture = cm('.plug-sheet img.picture');
    await picture.waitFor();
    await until(() => picture.evaluate(img => img.complete && img.naturalWidth > 0), 'the picture is drawn');
    const folder = join(native.home, 'saved');
    await mkdir(folder);
    await native.ask('/pick', { save: folder });
    await cm('.plug-sheet [data-act=save-file]').click();
    const [name] = await until(async () => { const all = await readdir(folder); return all.some(n => n.endsWith('.png')) && all; }, 'the file is saved');
    const bytes = await readFile(join(folder, name));
    assert([...fake.state.files.values()].some(kept => bytes.equals(Buffer.from(kept))), 'the saved file isn’t the one of CodeMie');
    await cm('.plug-sheet [data-act=close-sheet]').first().click();
  });

  await scene('one of two calls is allowed, in a chat that asks', async () => {
    await newChat();
    await send('Good morning');
    await answered('');
    await cm('[data-act=toggle-panel]').first().click();
    await cm('.config [data-act=policy][data-id=ask]').click();
    await until(() => [...fake.state.chats.values()].some(c => c.tool_call_policy === 'ask_for_approval'), 'CodeMie keeps the chat’s policy');
    await cm('.config [data-act=toggle-panel]').click();
    await send('two tools, please');
    await cm('.ask [data-act=review]').click();
    await page.locator('.ws-cm-call').nth(1).waitFor();
    same(await page.locator('.ws-cm-call').count(), 2, 'calls in the dialog');
    await atRest();
    const first = await page.locator('.ws-cm-call').first().innerText();
    assert(/notice/i.test(first), `the first call isn’t named: ${first}`);
    await page.locator('[data-call="0"]').check({ force: true });
    same(await dialog('button[type=submit]').innerText(), 'Allow 1 of 2', 'the button');
    await page.screenshot({ path: join(OUT, 'calls-light.png') });
    await yes();
    await closed();
    await answered('I left out what you didn’t want: Send Message');
    // After a decision the server keeps the question in another form: it is shown as before.
    await page.reload();
    await cm('.turns article.user .bubble').last().waitFor();
    same(await cm('.turns article.user .bubble').last().innerText(), 'two tools, please', 'the question after the decision');
  });

  await scene('an assistant whose tools can’t wait answers without a question', async () => {
    await newChat('old-lantern');
    await send('Good morning');
    await answered('');
    same(await page.locator('.ws-modal[open]').count(), 0, 'dialogs');
  });

  await scene('an answer is stopped', async () => {
    await newChat();
    await send('slow');
    await cm(`${last} >> .answer .md >> nth=1`).filter({ hasText: /\w/ }).waitFor();
    await cm('.composer [data-act=stop]').click();
    await cm(last).getByText('Stopped before it was done.').waitFor();
    same(await cm('.composer [data-act=send]').count(), 1, 'Send is back');
  });

  await scene('the window is loaded again while an answer arrives', async () => {
    await newChat();
    await send('slow');
    await cm(`${last} >> .answer`).filter({ hasText: /\w/ }).waitFor();
    const had = fake.state.said.length;
    await page.reload();
    await cm('.turns article[aria-busy=true]').waitFor();
    await answered(TALK[1][1].slice(3, 12).replaceAll('*', ''));
    same(await cm('.turns article.bot').count(), 1, 'answers in the chat');
    same(fake.state.said.length, had, 'messages at CodeMie');
  });

  await scene('only the answer changes while it arrives', async () => {
    await openChat('c-briefing');
    await cm(`${last}`).waitFor();
    // Connect gathers what comes within 40 ms.
    fake.control.pace(60);
    await send('look it up');
    await cm('.turns article[aria-busy=true] .answer, .turns article[aria-busy=true] .did').first().waitFor();
    const seen = await inFrame(() => new Promise(done => {
      const live = document.querySelector('.cmx .turns article[aria-busy=true]');
      const [others, all] = [[], { count: 0 }];
      const watch = new MutationObserver(list => {
        // Its end draws the page anew: that is no part of this.
        if (!live.isConnected || !live.hasAttribute('aria-busy')) { watch.disconnect(); done({ others, count: all.count, kept: live.isConnected }); return; }
        for (const { target, type } of list) {
          all.count++;
          if (!live.contains(target)) others.push(`${type} in ${target.nodeName}.${target.className ?? ''}`);
        }
      });
      watch.observe(document.querySelector('.cmx .msgs'), { subtree: true, childList: true, characterData: true, attributes: true });
    }));
    assert(seen.kept, 'the answer’s element was replaced');
    assert(seen.count > 5, `only ${seen.count} changes were seen`);
    same(seen.others, [], 'changes outside the answer');
    await answered('High water is at 06:12');
    fake.control.pace(PACE);
  });

  await scene('older turns come in without a jump', async () => {
    await openChat('c-lens');
    time('a chat of 60 turns, opened for the first time: to its newest 30', await drawn('.rail-chat[data-id=c-rounds]', 60), 300);
    await cm('[data-act=earlier]').waitFor();
    const shown = await cm('.turns article.user').count();
    assert(shown < 60, 'all 60 turns are there at once');
    /** Where the turn stands that was the first one. */
    const place = () => inFrame(() => {
      const first = window.__first ??= document.querySelector('.cmx .turns article');
      return first.isConnected ? first.getBoundingClientRect().top - document.querySelector('.cmx .msgs').getBoundingClientRect().top : null;
    });
    await inFrame(() => { document.querySelector('.cmx .msgs').scrollTop = 0; });
    await sleep(100);
    const before = await place();
    await inFrame(() => document.querySelector('.cmx [data-act=earlier]').click());
    await until(async () => await cm('.turns article.user').count() === 60, 'all 60 turns');
    const after = await place();
    assert(after !== null, 'the first turn is another element now');
    assert(Math.abs(after - before) <= 1, `the first turn moved by ${after - before} px`);
  });

  await scene('60 turns are drawn at once', async () => {
    await openChat('c-rounds');
    if (await cm('[data-act=earlier]').count()) await cm('[data-act=earlier]').click();
    await until(async () => await cm('.turns article').count() === 120, 'all 60 turns');
    await openChat('c-lens');
    await until(async () => await cm('.turns article').count() === 2, 'the other chat');
    time('60 turns the page has: from a click to their drawing', await drawn('.rail-chat[data-id=c-rounds]', 120), 100);
  });

  await scene('an answer of 50 KB arrives smoothly', async () => {
    await newChat();
    await inFrame(() => {
      const seen = window.__e2e = { most: 0, gap: 0, frames: 0, went: true };
      new PerformanceObserver(list => { for (const { duration } of list.getEntries()) seen.most = Math.max(seen.most, duration); }).observe({ type: 'longtask' });
      let before = performance.now();
      const count = () => {
        const now = performance.now();
        seen.gap = Math.max(seen.gap, now - before);
        before = now;
        seen.frames++;
        if (seen.went) requestAnimationFrame(count);
      };
      requestAnimationFrame(count);
      // Both have to see one that takes long.
      setTimeout(() => { for (const began = performance.now(); performance.now() - began < 80;); }, 50);
    });
    await until(() => inFrame(() => window.__e2e.most >= 80 && window.__e2e.gap >= 80), 'long frames are seen');
    await inFrame(() => { Object.assign(window.__e2e, { most: 0, gap: 0, frames: 0 }); });
    await send('long');
    await until(async () => await cm(last).count() && !await cm('.turns article[aria-busy=true]').count(), 'the long answer ends', 60_000);
    await sleep(300);
    const { most, gap, frames } = await inFrame(() => { window.__e2e.went = false; return window.__e2e; });
    assert(frames > 20, `only ${frames} frames were drawn`);
    assert((await cm(`${last} >> .answer`).innerText()).length > 30_000, 'the answer is short');
    // The browser tells of tasks from 50 ms on only. The time between two frames also has what other programs took.
    time(`a 50 KB answer: the longest time between two of its ${frames} frames`, gap);
    time('a 50 KB answer: the longest task, 0 when none took 50 ms', most, 50);
  });

  await scene('a chat with several assistants', async () => {
    await openChat('c-briefing');
    const names = await cm('.turns article.bot').evaluateAll(all => all.slice(0, 3).map(a => a.getAttribute('aria-label')));
    same(names, ['Tide Desk', 'Tide Desk', 'Berth Clerk'], 'who answered');
    assert(!(await cm('.rail-chat[data-id=c-briefing]').innerHTML()).includes('Harbor Office'), 'the list names one who never answered');
  });

  for (const [when, early] of [['before the first word', true], ['in the middle of an answer', false]]) {
    await scene(`a connection breaks ${when}`, async () => {
      await newChat();
      const had = fake.state.said.length;
      fake.control.breakNext({ early });
      await send('Good morning');
      await answered(TALK[0][1].slice(0, 13));
      same(fake.state.said.length, had + 1, 'messages at CodeMie');
      same(await cm('.turns article.bot').count(), 1, 'answers in the chat');
      assert(!/error|can’t be followed/.test(await under()), `it says ${await under()}`);
      await page.reload();
      await answered(TALK[0][1].slice(0, 13));
    });
  }

  await scene('a tool that refuses its own sign-in ends nobody’s session', async () => {
    await newChat();
    await cm(box).fill('no sign-in');
    await cm(box).press('Enter');
    await cm('.cmx').getByText('though you are still signed in').first().waitFor();
    same(await cm('.gate').count(), 0, 'pages that ask to sign in');
    same(fake.log.filter(r => r.path.endsWith('/model') && r.status === 401).length, 1, 'times the message was sent');
    await send('Good morning');
    await answered('');
  });

  await scene('a chat that began in CodeMie’s own window', async () => {
    await openChat('c-web');
    const asked = await cm('.turns article.user .bubble').allInnerTexts();
    same(asked, WEB_TALK.map(([ask]) => ask), 'the questions');
    const words = 'First line of "<b>this</b>" & that\n\nThird, it\'s the last';
    await send(words);
    await answered('');
    same([bodies().at(-1).text, bodies().at(-1).content_raw], [words, '<p>First line of "&lt;b&gt;this&lt;/b&gt;" &amp; that</p><p><br></p><p>Third, it\'s the last</p>'], 'the message in both forms');
    await page.reload();
    await cm('.turns article.user .bubble').nth(2).waitFor();
    same((await cm('.turns article.user .bubble').allInnerTexts()).at(-1), words, 'the question, read again');
  });

  await scene('a skill is installed, edited here, updated and removed', async () => {
    const folder = join(native.home, '.claude/skills/tide-report');
    const read = path => readFile(join(folder, path), 'utf8');
    await goTo('skills/s-tide-report');
    await cm('[data-act=install]').first().click();
    await isTitled('Install this skill?');
    await dialog('[data-agent=claude]').check({ force: true });
    await dialog('[name=scope][value=user]').check({ force: true });
    const install = dialog('button[type=submit]');
    await until(() => install.isEnabled(), 'the folders are shown');
    // The first press may only bring the folders into sight.
    for (let i = 0; i < 3 && await page.locator('.ws-modal[open]').count(); i++) { await yes(); await sleep(300); }
    await closed();
    // Connect writes after its dialog closed.
    const holds = (path, words) => until(async () => (await read(path).catch(() => '')).includes(words), `“${words}” in ${path}`);
    await holds('SKILL.md', 'Tide Report');
    same((await readdir(folder)).sort(), ['SKILL.md', 'examples', 'pictures', 'templates'], 'files of the skill');
    /** The list of this Mac's skills, compared with CodeMie anew. */
    const onThisMac = async state => {
      await goTo('chat');
      await cm('.rail').waitFor();
      await goTo('skills');
      await cm('.tab[data-id=installed]').click();
      await cm('.rows').getByText(state).waitFor();
    };
    await appendFile(join(folder, 'templates/report.md'), '\nMy own line.\n');
    await onThisMac('Changed on this Mac');
    const skill = fake.state.skills.get('s-tide-report');
    Object.assign(skill, { content: `${skill.content}\nSay when the next spring tide is.\n`, updatedDate: new Date().toISOString() });
    await onThisMac('Update ready');
    await cm('.rows [data-act=skill-update]').click();
    await isTitled('Update this skill?');
    const said = await dialog('.ws-modal-body').innerText();
    assert(/You changed these files here\. [^\n]*\.yours [^\n]*:\s+templates\/report\.md(?!\S)/.test(said), 'the dialog doesn’t say how my file is kept');
    await page.screenshot({ path: join(OUT, 'update-light.png') });
    await yes();
    await closed();
    await holds('SKILL.md', 'spring tide');
    await holds('templates/report.md.yours', 'My own line.');
    assert(!(await read('templates/report.md')).includes('My own line.'), 'the file isn’t CodeMie’s again');
    await cm('.rows').getByText('Up to date').waitFor();

    await cm('[data-act=installed-menu]').click();
    await cm('[data-act=skill-remove]').click();
    await isTitled('Remove this skill?');
    await yes();
    await closed();
    await cm('.rows').waitFor({ state: 'detached' });
    assert(!existsSync(join(folder, 'SKILL.md')), 'the skill is still there');
  });

  /** All tabs of the analytics page, as this person sees them. */
  async function analytics(name, { sees, people }) {
    await goTo('analytics');
    for (const tab of ['insights', 'cli', 'ai']) {
      await cm(`.tab[data-act=an-tab][data-id=${tab}]`).click();
      for (const sub of tab === 'ai' ? ['overview', ...(people ? ['people'] : []), 'repositories', 'sessions'] : [null]) {
        if (sub) await cm(`.tab[data-act=an-sub][data-id=${sub}]`).click();
        await cm('.an-part').first().waitFor();
        await until(async () => await cm('.an-part[aria-busy=true], .an-wait').count() === 0, `the figures of ${sub ?? tab}`, 20_000);
        same(await cm('.an-fail, .an-old').allInnerTexts(), [], `parts of ${sub ?? tab} that failed`);
      }
      await cm('.an-sees').first().getByText(sees).waitFor();
      same(await cm('[data-act=an-choose][data-kind=people]').count() > 0, people, 'a choice of people');
    }
    await page.screenshot({ path: join(OUT, `analytics-${name}.png`) });
  }
  await scene('the analytics of a member', () => analytics('member-light', { sees: 'You see your own usage.', people: false }));

  /** The plugin's own page in Connect's Settings, with its account and settings in its card. */
  async function openSettings() {
    await page.evaluate(() => { location.hash = '#/settings/plugins/codemie'; });
    await cm('[data-act=sign-out]').waitFor();
    await still();
  }
  await scene('the account and the settings stand on the plugin’s own page', async () => {
    await openSettings();
    const connects = page.locator('.ws-settings-panels');
    const top = async one => (await one.boundingBox()).y;
    const notices = ['notify', 'budget'].map(key => connects.locator(`[data-action="plugin-setting-toggle"][data-key="${key}"]`));
    const down = await Promise.all([connects.locator('.ws-plugin-head'), connects.locator('.ws-origin'), cm('[data-act=sign-out]'), cm('select[data-key=assistant]'), cm('select[data-key=steps]'), ...notices, connects.locator('[data-action="plugin-remove"]')].map(top));
    assert(down.every((y, i) => !i || y > down[i - 1]), `head, where it is from, account, settings, notices, Remove: ${down}`);
    same(await connects.locator('[data-form="plugin-setting"]').count(), 0, 'settings of the card that are text fields too');
    same(await page.locator('[data-action="plugin-section"]').count(), 0, 'ways to another page of settings');
    assert(!/Account and chat/.test(`${await page.locator('body').innerText()} ${await cm('.cmx').innerText()}`), 'the old title is there');
    await page.screenshot({ path: join(OUT, 'settings-light.png') });
    await cm('select[data-key=steps]').selectOption('full');
    // The frame follows a scroll one animation frame later: until then a click could still hit it.
    await notices[1].evaluate(el => el.scrollIntoView({ block: 'center' }));
    await page.waitForTimeout(100);
    await notices[1].uncheck({ force: true });
    const kept = async () => (await native.ask('/plugins_request', { op: 'installed', data: {} })).value.find(p => p.id === 'codemie').settings;
    await until(async () => (await kept()).filter(s => (s.key === 'steps' && s.value === 'full') || (s.key === 'budget' && s.value === false)).length === 2, 'both are kept');
    await cm('select[data-key=steps]').selectOption('summary');
    await until(async () => (await kept()).some(s => s.key === 'steps' && s.value === 'summary'), 'the first setting is back');
  });

  /** Another person signs in, in Connect's dark or light window. */
  async function another(person, name, theme) {
    await openSettings();
    await cm('[data-act=sign-out]').click();
    await isTitled('Sign out of CodeMie?');
    await yes();
    await closed();
    await page.context().close();
    await openWindow({ theme, hash: '#/p/codemie/chat' });
    await cm('.gate').waitFor();
    await signIn(person, name);
    await cm('.rail').waitFor();
  }
  const dark = () => inFrame(() => {
    const light = c => { const [r, g, b] = c.match(/[\d.]+/g).map(Number); return (r * 299 + g * 587 + b * 114) / 255_000; };
    const at = getComputedStyle(document.querySelector('.cmx'));
    let el = document.querySelector('.cmx');
    while (el && /rgba\(.*, 0\)|transparent/.test(getComputedStyle(el).backgroundColor)) el = el.parentElement;
    return { words: light(at.color), under: el ? light(getComputedStyle(el).backgroundColor) : null };
  });

  await scene('the light window is light', async () => {
    const { words, under: paper } = await dark();
    assert(words < 0.5 && (paper === null || paper > 0.7), `words ${words} on ${paper}`);
  });
  await scene('a project admin, in the dark window', async () => {
    await another('u-noor', 'Noor Vale', 'dark');
    const { words, under: paper } = await dark();
    assert(words > 0.6 && (paper === null || paper < 0.3), `words ${words} on ${paper}`);
    assert(await cm('.rail-chat[data-id=c-rounds]').count() === 0, 'chats of the person before');
    await page.screenshot({ path: join(OUT, 'chat-dark.png') });
    await analytics('project-admin-dark', { sees: 'You see everyone in the projects you manage', people: true });
  });
  await scene('an administrator, on a server without user management', async () => {
    fake.control.feature('userManagement', false);
    await another('u-vera', 'Vera Lind', 'dark');
    await goTo('assistants');
    await cm('[data-act=pick-project]').click();
    await cm('[data-input=find-project]').fill('beac');
    await cm('[data-act=project]').getByText('Beacon Works').waitFor();
    await until(async () => !/Looking for|couldn’t be read/.test(await cm('.pop-list').innerText()), 'the search ends');
    await cm('[data-act=project]').getByText('Beacon Works').click();
    await cm('.cards:not([aria-busy]) .card, .blank').first().waitFor();
    fake.control.feature('userManagement', true);
    await analytics('admin-dark', { sees: 'You see everyone’s usage.', people: true });
  });

  await scene('nothing of the sign-in reaches the window or the log', async () => {
    const { log } = await native.seen();
    await writeFile(join(OUT, 'log.txt'), log.join('\n'));
    assert(received.some(text => text.includes('Winter rounds')) && secrets.size >= 3 && log.length > 0, 'there is nothing to look through');
    const kept = await page.evaluate(() => JSON.stringify([{ ...localStorage }, document.cookie]));
    const all = { 'the window': [...received, kept].join('\n'), 'the log': log.join('\n') };
    for (const [where, text] of Object.entries(all)) {
      const found = [...secrets].filter(s => text.includes(s) || text.includes(encodeURIComponent(s))).length;
      same(found, 0, `secrets in ${where}`);
      const said = [`${fake.url}/v1/`, '_oauth2_proxy', 'token=', native.token, 'harbor.example', 'backend.internal', 'printer.local'].filter(s => text.includes(s));
      same(said, [], `addresses in ${where}`);
    }
    // An answer names its files (`sandbox:/v1/files/…`), and the page needs that. The log doesn't.
    same(log.filter(line => /v1\/files|sandbox:/.test(line)), [], 'files in the log');
  });
  await scene('nobody complained, and the frame asked for its own files only', async () => {
    assert(framed > 10, `only ${framed} requests of the frame were seen`);
    same(complaints, [], 'complaints');
  });
  const { memory: used } = await native.seen();
  // Only a Mac tells it.
  memory = used && [...memory, used.now, used.most];
} catch (error) {
  results.push(false);
  console.error(error, complaints);
  await page?.screenshot({ path: join(OUT, 'FAIL.png') }).catch(() => {});
} finally {
  await endAll();
}
if (memory) times.push(`  ${memory.map(n => `${(n / 2 ** 20).toFixed(0)} MB`).join(', ')}  the native half: after the sign-in, after all scenes, at most`);
if (times.length) console.log(`\n${times.join('\n')}`);
const failed = results.filter(ok => !ok).length;
console.log(`\n${results.length - failed} of ${results.length} scenes are fine`);
process.exit(failed ? 1 : 0);
