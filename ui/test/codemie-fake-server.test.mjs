// The fake CodeMie has the habits of the real one, also the awkward ones.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import http from 'node:http';
import net from 'node:net';
import { networkInterfaces } from 'node:os';
import { after, before, beforeEach, test } from 'node:test';
import { startFake } from './browser/codemie-fake-server.mjs';
import { startSites } from './browser/codemie-fake/icons.mjs';

let fake;
let mira;
before(async () => { fake = await startFake({ pace: 1 }); });
beforeEach(async () => {
  fake.control.goOn();
  mira = await signIn('u-mira');
});
after(() => fake.close());

const secrets = [];

/** Signs in as the browser does it. What comes back asks as this person. */
async function signIn(person, how = 'cookies', server = fake) {
  const form = await fetch(`${server.url}/oauth2/sign_in`, { method: 'POST', redirect: 'manual', body: new URLSearchParams({ person, port: '4001' }) });
  const back = form.headers.get('location');
  assert.match(back, /^http:\/\/localhost:4001\/auth\?token=/);
  const session = JSON.parse(Buffer.from(back.split('token=')[1], 'base64'));
  secrets.push(...Object.values(session.cookies), session.authorization);
  const cookie = Object.entries(session.cookies).map(([name, value]) => `${name}=${value}`).join('; ');
  const headers = how === 'cookies' ? { cookie } : { authorization: session.authorization };
  const ask = async (method, path, body) => {
    const form = body instanceof FormData;
    const res = await fetch(server.url + path, { method, redirect: 'manual', headers: { ...headers, ...(body && !form ? { 'content-type': 'application/json' } : {}) }, body: form ? body : body && JSON.stringify(body) });
    const text = await res.text();
    return { status: res.status, headers: res.headers, text, get json() { return JSON.parse(text); } };
  };
  return { headers, ask, get: async (path) => (await ask('GET', path)).json, post: (path, body) => ask('POST', path, body), stream: (path, body) => stream(server.url + path, headers, body) };
}

/** A stream as it arrives: `parts` are the pieces of the network, `objects` what is in them. */
async function stream(url, headers, body) {
  const req = http.request(url, { method: body ? 'POST' : 'GET', headers: { ...headers, 'content-type': 'application/json' } });
  req.end(body && JSON.stringify(body));
  const [res] = await once(req, 'response');
  const parts = [];
  res.on('data', (part) => parts.push(part));
  const whole = new Promise((done) => {
    res.on('end', () => done(true));
    res.on('error', () => done(false));
  });
  return { status: res.statusCode, parts, whole, objects: async () => { await whole; return objects(Buffer.concat(parts).toString()); } };
}

/** Objects that stand back to back. */
function objects(text) {
  const found = [];
  let [depth, start, quoted] = [0, 0, false];
  for (let i = 0; i < text.length; i++) {
    if (quoted) {
      if (text[i] === '\\') i++;
      else if (text[i] === '"') quoted = false;
    } else if (text[i] === '"') quoted = true;
    else if (text[i] === '{' && !depth++) start = i;
    else if (text[i] === '}' && !--depth) found.push(JSON.parse(text.slice(start, i + 1)));
  }
  return found;
}

const newChat = async (assistant = 'tide-desk') => (await mira.post('/v1/conversations', { initialAssistantId: assistant })).json.id;
const send = (chat, text, more = {}, assistant = 'tide-desk') => mira.stream(`/v1/assistants/${assistant}/model`, { conversation_id: chat, text, stream: true, ...more });
const said = async (chat, text, more, assistant) => (await send(chat, text, more, assistant)).objects();
const asking = { tool_call_policy: 'ask_for_approval' };
const until = async (is) => {
  while (!is()) await new Promise((done) => setTimeout(done, 5));
};

test('the browser chooses one of three people, and cookies or the token are the session', async () => {
  const page = await (await fetch(`${fake.url}/v1/auth/login/4001`)).text();
  assert.deepEqual(page.match(/(?<=<b>).*?(?=<\/b>)/g).length, 3);
  assert.equal((await fetch(`${fake.url}/v1/auth/login/70000`)).status, 422);
  assert.equal((await mira.get('/v1/user')).name, 'Mira Holt');
  const vera = await signIn('u-vera', 'token');
  assert.equal((await vera.get('/v1/user')).is_admin, true);
  const half = await fetch(`${fake.url}/v1/user`, { headers: { cookie: mira.headers.cookie.split('; ')[0] } });
  assert.equal(half.status, 401);
});

test('only this computer reaches it', async () => {
  const { port } = new URL(fake.url);
  const outside = Object.values(networkInterfaces()).flat().filter((i) => i.family === 'IPv4' && !i.internal).map((i) => i.address);
  for (const host of ['::1', ...outside]) {
    const socket = net.connect({ host, port, timeout: 500 });
    const how = await new Promise((done) => ['connect', 'error', 'timeout'].forEach((name) => socket.once(name, () => done(name))));
    socket.destroy();
    assert.notEqual(how, 'connect', `${host} answers`);
  }
});

test('an ended session shows in each of the three ways', async () => {
  for (const [how, status, sign] of [['json', 401, 'You are not signed in'], ['page', 200, '<!doctype html>'], ['redirect', 302, '']]) {
    const who = await signIn('u-mira');
    fake.control.endSessions(how);
    const { status: got, text } = await who.ask('GET', '/v1/user');
    assert.equal(got, status);
    assert.ok(text.includes(sign));
  }
  fake.control.endSessions();
});

test('the pieces of an answer end in the middle of an object and of a character', async () => {
  const answer = await send(await newChat(), 'Good morning – what is new?');
  const all = await answer.objects();
  const broken = answer.parts.filter((part) => part.toString().includes('\ufffd'));
  assert.ok(broken.length > 0, 'no piece ends in the middle of a character');
  assert.ok(answer.parts.some((part) => /\}\{/.test(part.toString())), 'no two objects are back to back');
  const last = all.at(-1);
  assert.equal(last.last, true);
  assert.equal(last.success, true);
  assert.ok(last.generated.length > 20);
  const live = all.filter((o) => o.thought?.event_type === 'llm_new_token').map((o) => o.thought.message).join('');
  assert.equal(live, last.generated);
});

test('two calls wait at once, and go on when both are decided', async () => {
  const chat = await newChat();
  const waiting = (await said(chat, 'two tools, please', asking)).filter((o) => o.thought?.interrupted).map((o) => o.thought.id);
  assert.equal(waiting.length, 2);
  const decide = (...decisions) => mira.stream('/v1/assistants/tide-desk/model/tool-call/resume', { conversation_id: chat, stream: true, decisions });
  const [yes, no] = waiting.map((thought_id, i) => ({ thought_id, action: i ? 'deny' : 'allow' }));
  assert.equal((await decide(yes)).status, 409);
  const after = await (await decide(no, yes)).objects();
  assert.deepEqual([...new Set(after.filter((o) => waiting.includes(o.thought?.id)).map((o) => o.thought.id))], [yes.thought_id]);
  assert.match(after.at(-1).generated, /Send Message/);
  assert.equal(after.at(-1).money_spent, null);
  const { history } = await mira.get(`/v1/conversations/${chat}`);
  const steps = history[1].thoughts.filter((s) => waiting.includes(s.id));
  assert.deepEqual(steps.map((s) => [s.interrupted, s.aborted]), [[false, false], [false, true]]);
  assert.equal((await decide(yes, no)).status, 404);
});

test('a new message ends calls that wait', async () => {
  const chat = await newChat();
  await said(chat, 'one tool', asking);
  await said(chat, 'Never mind');
  const { history } = await mira.get(`/v1/conversations/${chat}`);
  assert.ok(history[1].thoughts.some((s) => s.aborted && !s.interrupted));
});

test('joining gives the first answer that still runs, from its beginning', async () => {
  const chat = await newChat();
  fake.control.hold();
  const first = await send(chat, 'slow');
  const second = await send(chat, 'Second');
  const joined = await mira.stream(`/v1/conversations/${chat}/stream`);
  fake.control.goOn();
  const [one, two, again] = await Promise.all([first, second, joined].map((s) => s.objects()));
  assert.deepEqual(again, one);
  assert.notDeepEqual(again, two);
  assert.ok(Buffer.concat(joined.parts).toString().includes('}\n{'));
  assert.deepEqual(await (await mira.stream(`/v1/conversations/${chat}/stream`)).objects(), []);
  // The one that ended last stands last, whichever was asked first.
  const { history } = await mira.get(`/v1/conversations/${chat}`);
  assert.deepEqual(history.map((e) => e.historyIndex), [1, 1, 0, 0]);
  assert.ok(history[2].date < history[1].date, 'a question keeps the time it came');
});

test('a stopped answer keeps its steps and has no text', async () => {
  const chat = await newChat();
  const answer = await send(chat, 'slow');
  await until(() => answer.parts.length > 5);
  assert.equal((await mira.post(`/v1/conversations/${chat}/abort`)).status, 200);
  assert.ok(!(await answer.objects()).some((o) => o.last));
  const [, stopped] = (await mira.get(`/v1/conversations/${chat}`)).history;
  assert.deepEqual([stopped.status, stopped.message, stopped.inProgress], ['interrupted', '', false]);
  assert.ok(stopped.thoughts[0].message.length > 0);
  assert.equal((await mira.post(`/v1/conversations/${chat}/abort`)).status, 200);
});

test('a broken connection doesn’t end the answer', async () => {
  const chat = await newChat();
  const broken = await send(chat, 'break');
  assert.equal(await broken.whole, false);
  const rest = await (await mira.stream(`/v1/conversations/${chat}/stream`)).objects();
  assert.equal(rest.at(-1).success, true);
  fake.control.breakNext();
  assert.equal(await (await send(chat, 'Good morning')).whole, false);
});

test('a connection can break before the first word', async () => {
  const chat = await newChat();
  fake.control.breakNext({ early: true });
  const answer = await send(chat, 'Good morning');
  assert.equal(await answer.whole, false);
  assert.doesNotMatch(Buffer.concat(answer.parts).toString(), /llm_new_token|"generated":"/);
  await until(() => !fake.state.running.has(chat));
  assert.equal((await mira.get(`/v1/conversations/${chat}`)).history.at(-1).status, 'success');
});

test('a question keeps the form it was written in, until a decision', async () => {
  const { history } = await mira.get('/v1/conversations/c-web');
  assert.equal(history[0].message, 'Two ladders are loose at the north quay.\n\nWho repairs them?');
  assert.equal(history[0].messageRaw, '<p>Two ladders are loose at the north quay.</p><p><br></p><p>Who repairs them?</p>');
  assert.match(history[2].messageRaw, /^<p><span class="mention".*>@Berth Clerk<\/span><\/span> is berth 2 free, and is 6\.5 &lt; depth &amp; depth &lt; 8 there\?<\/p>$/);

  const chat = await newChat();
  const raw = async () => (await mira.get(`/v1/conversations/${chat}`)).history[0].messageRaw;
  const waiting = (await said(chat, 'two tools\n<now> it\'s', { ...asking, content_raw: '<p>two tools</p><p>&lt;now&gt; it\'s</p>' })).filter((o) => o.thought?.interrupted);
  assert.equal(await raw(), '<p>two tools</p><p>&lt;now&gt; it\'s</p>');
  await (await mira.stream('/v1/assistants/tide-desk/model/tool-call/resume', { conversation_id: chat, stream: true, decisions: waiting.map((o) => ({ thought_id: o.thought.id, action: 'allow' })) })).whole;
  assert.equal(await raw(), 'two tools\n&lt;now&gt; it&#x27;s');
});

test('a message can wait before it is taken', async () => {
  const chat = await newChat();
  const had = fake.state.said.length;
  fake.control.hold({ early: true });
  const sent = send(chat, 'Good morning');
  assert.deepEqual((await mira.get(`/v1/conversations/${chat}`)).history, []);
  assert.equal(fake.state.said.length, had);
  fake.control.goOn();
  assert.ok((await (await sent).objects()).at(-1).last);
  assert.equal(fake.state.said.length, had + 1);
});

test('an answer can fail, be long, be refused, and be given again', async () => {
  const chat = await newChat();
  assert.equal((await said(chat, 'error')).at(-1).success, false);
  assert.ok(Buffer.byteLength((await said(chat, 'long', { history_index: 0 })).at(-1).generated) > 50_000);
  assert.equal((await send(chat, 'blocked')).status, 422);
  assert.equal((await send(chat, 'no sign-in')).status, 401);
  const { history } = await mira.get(`/v1/conversations/${chat}`);
  assert.deepEqual(history.map((e) => [e.historyIndex, e.status]), [[0, undefined], [0, 'error'], [0, undefined], [0, 'success']]);
});

test('a chat’s tool policy holds, and is missing where the history is read in parts', async () => {
  const chat = await newChat();
  await mira.ask('PUT', `/v1/conversations/${chat}`, { toolCallPolicy: 'approve_for_me' });
  assert.equal((await mira.get(`/v1/conversations/${chat}`)).tool_call_policy, 'approve_for_me');
  assert.equal((await mira.get(`/v1/conversations/${chat}?page=0&per_page=4&sort_order=desc`)).tool_call_policy, null);
  assert.ok(!(await said(chat, 'look it up')).some((o) => o.thought?.interrupted));
  assert.ok((await said(chat, 'one tool')).some((o) => o.thought?.interrupted));
  fake.control.older();
  assert.ok(!('tool_call_policy' in await mira.get(`/v1/conversations/${chat}`)));
  fake.control.older(false);
  fake.control.feature('tool_permissions', false);
  assert.ok(!(await said(chat, 'one tool', asking)).some((o) => o.thought?.interrupted));
  fake.control.feature('tool_permissions', true);
});

test('an assistant that hides its steps shows only the calls that wait', async () => {
  const chat = await newChat('quiet-clerk');
  const seen = await said(chat, 'one tool', asking, 'quiet-clerk');
  assert.deepEqual(seen.map((o) => o.thought?.interrupted), [true]);
  const { history } = await mira.get(`/v1/conversations/${chat}`);
  assert.deepEqual(history[1].thoughts.map((s) => [s.interrupted, s.metadata]), [[true, {}]]);
});

test('a file with the same name takes the place of the first', async () => {
  const upload = async (text) => {
    const form = new FormData();
    form.append('files', new Blob([text]), 'Tide – notes.txt');
    return (await mira.ask('POST', '/v1/files/bulk', form)).json;
  };
  const [one, two] = [await upload('first'), await upload('second')];
  assert.deepEqual(one, two);
  const url = `/v1/files/${encodeURIComponent(one.files?.[0]?.file_url ?? one[0]?.file_url)}`;
  assert.equal((await mira.ask('GET', url)).text, 'second');
  const noor = await signIn('u-noor');
  assert.notEqual((await noor.ask('GET', url)).status, 200);
  assert.ok(fake.log.some((l) => l.path === '/v1/files/…'));
});

test('icons are files that everybody may read, or lie on other sites', async () => {
  const noor = await signIn('u-noor');
  const { data } = await noor.get('/v1/assistants?minimal_response=true');
  const at = (id) => data.find((a) => a.id === id).icon_url;
  const read = async (id) => noor.ask('GET', `/v1/files/${encodeURIComponent(at(id).split('/v1/files/')[1])}`);
  assert.deepEqual([(await read('tide-desk')).status, (await read('notice-board')).status, at('quiet-clerk')], [200, 404, null]);
  const chats = await mira.get('/v1/conversations?per_page=200');
  assert.ok(chats.some((c) => c.assistant_icon === at(c.initial_assistant_id) && c.assistant_icon));
  const sites = await startSites();
  const visit = (url) => new Promise((done, fail) => {
    const { host, pathname } = new URL(url);
    http.get({ port: sites.port, host: '127.0.0.1', path: pathname, headers: { host } }, (res) => { res.resume(); done(res); }).on('error', fail);
  });
  assert.equal((await visit(at('harbor-office'))).headers['content-type'], 'image/svg+xml');
  const moved = await visit(at('berth-clerk'));
  assert.equal((await visit(moved.headers.location)).headers['content-type'], 'image/png');
  await sites.close();
});

test('a diagram is drawn once and kept, unless it is none', async () => {
  const path = '/v1/files/diagram/mermaid?content_type=png&response_type=raw';
  const files = fake.state.files.size;
  for (const _ of [1, 2]) assert.match((await mira.post(path, { code: 'graph TD; A-->B' })).text, /^.PNG/);
  assert.equal(fake.state.files.size, files + 1);
  assert.equal((await mira.post(path, { code: 'no diagram' })).status, 400);
  fake.control.draws(false);
  assert.equal((await mira.post(path, { code: 'graph TD; A-->B' })).status, 503);
  fake.control.draws(true);
});

test('each role sees its part of the figures', async () => {
  const noor = await signIn('u-noor');
  const vera = await signIn('u-vera');
  const people = async (who, report, field) => new Set((await who.get(`/v1/analytics/${report}?per_page=1000&page=0`)).data.rows.map((r) => r[field]));
  for (const [report, field] of [['users-activity', 'user_email'], ['cli-analytics/users', 'user_email']]) {
    const [few, more, all] = [await people(mira, report, field), await people(noor, report, field), await people(vera, report, field)];
    assert.deepEqual([...few], ['mira.holt@example.com']);
    assert.ok(more.size > 1 && all.size > more.size, `${report}: ${more.size} of ${all.size}`);
  }
  const { sessions } = (await vera.get('/v1/analytics/cli-analytics/sessions?per_page=1000')).data;
  const other = sessions.find((s) => s.user_email !== 'mira.holt@example.com');
  assert.equal((await mira.ask('GET', `/v1/analytics/cli-analytics/sessions/${other.trace_id}`)).status, 404);
  assert.equal((await vera.ask('GET', `/v1/analytics/cli-analytics/sessions/${other.trace_id}`)).status, 200);
});

test('a report can be slow, fail or be empty, and its feature can be off', async () => {
  const status = async (path) => (await mira.ask('GET', `/v1/analytics/${path}`)).status;
  assert.equal(await status('cli-insights-by-enriched-user-city'), 500);
  assert.deepEqual((await mira.get('/v1/analytics/mcp-servers')).data.rows, []);
  fake.control.report('summaries', { wait: 60 });
  const before = Date.now();
  assert.equal(await status('summaries'), 200);
  assert.ok(Date.now() - before >= 55);
  fake.control.feature('cliAnalytics', false);
  fake.control.feature('analyticsInsights', false);
  assert.deepEqual([await status('cli-analytics/overview'), await status('summaries')], [404, 403]);
  fake.control.feature('cliAnalytics', true);
  fake.control.feature('analyticsInsights', true);
});

test('there are 300 chats, one of 60 turns, and a skill with paths that leave its folder', async () => {
  const pages = await Promise.all([0, 1, 5, 6].map((page) => mira.get(`/v1/conversations?page=${page}&per_page=50`)));
  assert.equal(fake.state.chats.size > 300, true);
  assert.equal(pages[0].length, 50);
  assert.equal(pages[0].some((c) => pages[1].some((d) => d.id === c.id)), false);
  const { history } = await mira.get('/v1/conversations/c-rounds');
  assert.equal(new Set(history.map((e) => e.historyIndex)).size, 60);
  const { companion_files: files } = await mira.get('/v1/skills/s-hostile');
  assert.ok(files.some((f) => f.path.startsWith('../')) && files.some((f) => f.path.startsWith('/')));
  const empty = await startFake({ seed: 'empty' });
  assert.deepEqual(await (await signIn('u-mira', 'cookies', empty)).get('/v1/conversations?page=0&per_page=50'), []);
  await empty.close();
});

test('the log has every request and no secret', async () => {
  await mira.ask('GET', '/v1/skills?page=1');
  assert.deepEqual(fake.log.at(-1), { method: 'GET', path: '/v1/skills', asked: 'page=1', status: 200 });
  const log = JSON.stringify(fake.log);
  assert.ok(secrets.length > 0 && secrets.every((s) => !log.includes(s)));
  assert.equal((await mira.post('/control', { older: true })).status, 404);
});
