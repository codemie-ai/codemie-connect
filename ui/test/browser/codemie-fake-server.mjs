// A CodeMie server that isn't one: the requests Connect makes, answered as the real server answers
// them, over invented data. For the automated run in a browser, and for the app by hand:
//
//   node ui/test/browser/codemie-fake-server.mjs [--port 4870] [--pace 40] [--empty]
//
// Its parts are in `codemie-fake/`: data and texts, chats and streams, catalog, files, analytics.
import { randomBytes } from 'node:crypto';
import { createServer } from 'node:http';
import { fileURLToPath } from 'node:url';
import * as analytics from './codemie-fake/analytics.mjs';
import * as catalog from './codemie-fake/catalog.mjs';
import * as chats from './codemie-fake/chats.mjs';
import { PEOPLE, assistants, features, skills } from './codemie-fake/data.mjs';
import { diagram, download, upload } from './codemie-fake/files.mjs';
import { Reply, refuse } from './codemie-fake/http.mjs';
import { hang } from './codemie-fake/icons.mjs';
import { WORDS } from './codemie-fake/streams.mjs';

const ROLES = { 'u-mira': 'a member, with 300 chats', 'u-noor': 'a project admin, with a few chats', 'u-vera': 'an administrator, without any chat' };
const USERS = PEOPLE.filter((p) => ROLES[p.id]);
const COOKIES = ['_oauth2_proxy_0', '_oauth2_proxy_1'];

// ------------------------------------------------------------------ signing in

const PORT = /^[1-9]\d{0,4}$/;

/** The page of the identity provider: who are you? */
function signInPage(port) {
  const buttons = USERS.map((p) => `<button name="person" value="${p.id}"><b>${p.name}</b><span>${ROLES[p.id]}</span></button>`);
  return new Reply(200, `<!doctype html><html lang="en"><meta charset="utf-8"><title>Sign in</title><style>
body{font:16px system-ui;display:grid;place-items:center;min-height:90vh;color-scheme:light dark}form{display:grid;gap:12px;width:340px}
button{font:inherit;text-align:left;padding:12px 16px;cursor:pointer}span{display:block;opacity:.7;font-size:14px}</style>
<form method="post" action="/oauth2/sign_in"><h1>Who are you?</h1><p>This is a fake CodeMie for tests. Nobody here is real.</p>
<input type="hidden" name="port" value="${port}">${buttons.join('')}</form></html>`, { 'content-type': 'text/html; charset=utf-8' });
}

/** Begins a session and gives it to the app that waits on `port` of this computer. */
function signIn(w, { raw }) {
  const form = new URLSearchParams(raw.toString());
  const [me, port] = [USERS.find((p) => p.id === form.get('person')), form.get('port')];
  if (!me || !PORT.test(port)) throw refuse(400, 'This is no sign-in');
  const values = COOKIES.map(() => `${randomBytes(24).toString('base64')}|${Date.now()}`);
  const bearer = `Bearer ${randomBytes(24).toString('hex')}`;
  w.sessions.push({ me, bearer, cookie: values.join() });
  const session = { provider: 'keycloak', cookies: Object.fromEntries(COOKIES.map((name, i) => [name, values[i]])), authorization: bearer };
  // It goes into the address as it is, its `=` too.
  const token = Buffer.from(JSON.stringify(session)).toString('base64');
  return new Reply(302, '', { location: `http://localhost:${port}/auth?token=${token}` });
}

/** Who asks: all cookies of a session, or its token. */
function whose(w, { headers }) {
  const cookies = new Map((headers.cookie ?? '').split('; ').map((c) => [c.slice(0, c.indexOf('=')), c.slice(c.indexOf('=') + 1)]));
  const cookie = COOKIES.map((name) => cookies.get(name)).join();
  return w.sessions.find((s) => s.cookie === cookie || s.bearer === headers.authorization)?.me;
}

/** The three ways a server says that a session is over. */
const OVER = {
  json: () => refuse(401, 'You are not signed in', 'Sign in again.'),
  page: () => signInPage(1),
  redirect: () => new Reply(302, '', { location: '/oauth2/start?rd=%2F' }),
};

// ------------------------------------------------------------------ requests

/** `:name` is one part of a path, `*` all that is left. */
const route = ([method, path, answer]) => ({ method, answer, path: new RegExp(`^${path.replace(/:\w+/g, '([^/]+)').replace('*', '(.+)')}$`) });

const OPEN = [
  ...catalog.open,
  ['GET', '/v1/auth/login/:port', (w, { params: [port] }) => {
    if (!PORT.test(port) || port > 65535) throw refuse(422, 'port: 1 to 65535', []);
    return signInPage(port);
  }],
  ['POST', '/oauth2/sign_in', signIn],
].map(route);
const ROUTES = [
  ...catalog.routes, ...chats.routes, ...analytics.routes,
  ['POST', '/v1/files/bulk', upload], ['POST', '/v1/files/diagram/mermaid', diagram], ['GET', '/v1/files/*', download],
].map(route);

const read = async (req) => {
  const parts = [];
  for await (const part of req) parts.push(part);
  return Buffer.concat(parts);
};

function parsed(req, raw) {
  if (!raw.length || !req.headers['content-type']?.startsWith('application/json')) return undefined;
  try {
    return JSON.parse(raw);
  } catch {
    throw refuse(422, 'The body is no JSON', []);
  }
}

/** What a request gets: an answer, or nothing when it was given as a stream. */
async function answer(w, req, res, open) {
  const [path, query] = req.url.split(/\?(.*)/s);
  const raw = await read(req);
  const find = (routes) => {
    for (const { method, path: pattern, answer: give } of routes) {
      const found = method === req.method && pattern.exec(path);
      if (found) return [give, found.slice(1).map(decodeURIComponent)];
    }
    return null;
  };
  const about = { req, res, raw, open, q: new URLSearchParams(query) };
  const anybody = find(OPEN);
  if (anybody) return anybody[0](w, { ...about, params: anybody[1] });
  const me = whose(w, req);
  if (!me) throw OVER[w.over]();
  const [give, params] = find(ROUTES) ?? [() => new Reply(404, { detail: 'Not Found' }), []];
  return give(w, { ...about, me, params, body: parsed(req, raw) });
}

/**
 * Starts a server on this computer only.
 *
 * - `seed`: `full` (300 chats for the member), `empty` (no chats), or what `full` is changed with,
 *   as a function of the state. `pace`: milliseconds between two pieces of an answer.
 * - `log`: every request as `{method, path, asked, status}`, `asked` being its query. No header, no
 *   body, and of a file's address only that there was one.
 * - `state`: all it holds; `state.said` has the messages it got.
 * - `control`: what a test changes from outside. No request can do that.
 */
export async function startFake({ port = 0, seed = 'full', pace = 10 } = {}) {
  const byId = (things) => new Map(things.map((t) => [t.id, t]));
  const state = {
    assistants: byId(assistants()), skills: byId(skills()), chats: new Map(), folders: new Map(), files: new Map(), shares: new Map(),
    preferences: new Map([['u-mira', { user_id: 'u-mira', pinned_assistants: [], favorites: { assistants: ['tide-desk', 'lighthouse-keeper'], workflows: [], skills: ['s-tide-report'] } }]]),
    features: features(), figures: analytics.figures(), reports: analytics.usual(), sessions: [], running: new Map(), said: [],
    pace, held: null, shut: null, breaksAfter: Infinity, older: false, draws: true, over: 'json',
  };
  hang(state);
  if (seed !== 'empty') chats.fill(state);
  if (typeof seed === 'function') seed(state);

  const log = [];
  const server = createServer(async (req, res) => {
    const [path, asked = ''] = req.url.split(/\?(.*)/s);
    const entry = { method: req.method, path: path.replace(/^\/v1\/files\/(?!bulk$|diagram\/).*/, '/v1/files/…'), asked, status: null };
    log.push(entry);
    const open = (status, headers) => {
      entry.status = status;
      res.writeHead(status, headers);
    };
    let reply;
    try {
      reply = await answer(state, req, res, open);
    } catch (e) {
      if (!(e instanceof Reply)) console.error(e);
      reply = e instanceof Reply ? e : refuse(500, 'Something went wrong');
    }
    if (entry.status) return;
    const { status, body, headers } = reply instanceof Reply ? reply : { status: 200, body: reply, headers: {} };
    const plain = typeof body === 'string' || Buffer.isBuffer(body);
    open(status, { 'cache-control': 'no-store', ...(plain ? {} : { 'content-type': 'application/json' }), ...headers });
    res.end(plain ? body : JSON.stringify(body));
  });
  await new Promise((done, fail) => server.once('error', fail).listen(port, '127.0.0.1', done));

  const waiting = [];
  const control = {
    /** Ends all sessions. Who comes with one gets a 401 (`json`), the sign-in page (`page`) or the way to it (`redirect`). */
    endSessions(how = 'json') {
      state.sessions = [];
      state.over = how;
    },
    /** Switches a feature by its id without `features:`, on with these settings or off with `false`. */
    feature(id, settings) {
      if (settings === false) delete state.features[`features:${id}`];
      else state.features[`features:${id}`] = settings === true ? {} : settings;
    },
    /** A server that doesn't know yet what a chat says about its tools. */
    older: (is = true) => { state.older = is; },
    /** Whether it can draw diagrams. */
    draws: (is) => { state.draws = is; },
    pace: (ms) => { state.pace = ms; },
    /** Answers stand still, or `early`: messages wait before the server takes them. Until `goOn`. */
    hold({ early = false } = {}) {
      state[early ? 'shut' : 'held'] ??= new Promise((done) => { waiting.push(done); });
    },
    goOn() {
      Object.assign(state, { held: null, shut: null });
      waiting.splice(0).forEach((done) => done());
    },
    /** The connection of the next answer breaks in its middle, or `early`: before its first word. */
    breakNext: ({ early = false } = {}) => { state.breaksAfter = early ? 0 : 3; },
    /** A report that takes long (`wait`, ms), fails (`fail`, a status) or has no rows (`empty`). */
    report(path, { wait, fail, empty } = {}) {
      state.reports.set(path, { wait, fail, empty });
    },
  };
  const close = () => new Promise((done) => {
    state.running.forEach((answers) => answers.forEach((a) => a.close('stopped')));
    server.close(done);
    server.closeAllConnections();
  });
  return { url: `http://127.0.0.1:${server.address().port}`, log, state, control, close };
}

// ------------------------------------------------------------------ by hand

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const said = (name) => process.argv[process.argv.indexOf(`--${name}`) + 1];
  const has = (name) => process.argv.includes(`--${name}`);
  const { url, state } = await startFake({ port: has('port') ? +said('port') : 4870, pace: has('pace') ? +said('pace') : 40, seed: has('empty') ? 'empty' : 'full' });
  const line = (name, text) => `  ${name.padEnd(17)}${text}`;
  console.log([
    `A fake CodeMie is at ${url}`, '',
    'Give Connect this address as CodeMie’s and sign in. The browser asks who you are:',
    ...USERS.map((p) => line(p.name, ROLES[p.id])), '',
    'Words in a message that set something off:',
    ...WORDS.map(([word, what]) => line(word, what)), '',
    'Tools wait when the chat asks before tools run. The assistant “Notice Board” always asks.', '',
    'Reports that are special:',
    ...[...state.reports].map(([path, { wait, fail }]) => line(wait ? 'slow' : fail ? 'fails' : 'empty', path)), '',
    'Stop it with Ctrl+C.',
  ].join('\n'));
}
