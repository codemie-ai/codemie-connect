// Chats of the fake CodeMie: how they are kept, listed and changed, and what a message does to them.
import { randomUUID } from 'node:crypto';
import { DAY, HOUR, PEOPLE, SOURCES, TOOLS, titled } from './data.mjs';
import { exported } from './files.mjs';
import { Reply, denied, has, local, missing, number, paged, refuse, zoned } from './http.mjs';
import { Answer, cancelWaiting, decide, play, pour, script, step, waitingOnly, wordIn } from './streams.mjs';
import { FOLDERS, TALK, TOPICS, WEB_TALK, longText } from './texts.mjs';

// ------------------------------------------------------------------ what is kept

export const newChat = (owner, assistant, more = {}) => ({
  id: randomUUID(), owner, name: '', folder: null, pinned: false, llm_model: null, tool_call_policy: null,
  assistant_ids: [assistant], initial_assistant_id: assistant, workflow: false,
  date: Date.now(), update_date: Date.now(), finished_at: null, history: [], pause: null, ...more,
});

const markup = (text) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');

/** The same text as CodeMie's web window sends it: a paragraph for each line, and a name after an @ in a mark of its own. */
export const typed = (text) => text.split('\n').map((line) => `<p>${markup(line).replace(/@(Berth Clerk|Tide Desk)/g, (all, name) => (
  `<span class="mention" data-denotation-char="@" data-value="${name}"><span contenteditable="false">${all}</span></span>`)) || '<br>'}</p>`).join('');

/** How the server makes a text safe for HTML by itself. */
const escaped = (text) => markup(text).replaceAll('"', '&quot;').replaceAll("'", '&#x27;');

/** A question and its answer, as they are stored. The question has the time it came. */
export function pair(index, { ask, raw, files = [], at }, { text, assistant, steps = [], made = [], done = at, ...more }) {
  return [
    { role: 'User', message: ask, messageRaw: raw || escaped(ask), historyIndex: index, date: zoned(at), fileNames: files },
    {
      role: 'Assistant', message: text, historyIndex: index, date: zoned(done), fileNames: made, assistantId: assistant,
      thoughts: steps, responseTime: (done - at) / 1000, inputTokens: 640 + ask.length, outputTokens: 40 + Math.ceil(text.length / 4),
      cacheCreationInputTokens: 0, cacheReadInputTokens: 0, moneySpent: 0.0042, moneySpentPending: false, moneySpentUnavailable: false,
      userMark: null, operatorMark: null, routing: null, inProgress: false, status: 'success', ...more,
    },
  ];
}

/**
 * Puts the turn's newest state at the end of the history. What stood there for it goes first: the
 * last question and the last answer with its number, wherever they are. So an answer that ends
 * after a later one began moves behind that.
 */
function store(chat, turn, answer) {
  if (turn.stored) {
    for (const role of ['User', 'Assistant']) {
      const at = chat.history.findLastIndex((e) => e.role === role && e.historyIndex === turn.index);
      if (at >= 0) chat.history.splice(at, 1);
    }
  }
  turn.stored = true;
  const { body, assistant } = turn;
  // After a decision the server has the plain words only.
  const ask = { ask: body.text ?? '', raw: turn.resumed ? null : body.content_raw, files: body.file_names, at: turn.at };
  chat.history.push(...pair(turn.index, ask, { assistant: assistant.id, done: Date.now(), ...answer }));
  const used = new Set(chat.history.map((e) => e.assistantId));
  chat.assistant_ids = [...new Set([assistant.id, ...chat.assistant_ids])].filter((id) => used.has(id));
  chat.update_date = Date.now();
  chat.name ||= ask.ask.length > 50 ? `${ask.ask.slice(0, 50)}...` : ask.ask;
}

/** Those worth keeping: with words, with something asked, or with an end of their own. */
const kept = (steps) => structuredClone(steps).filter((s) => s.message || s.input_text || s.error || s.aborted || s.interrupted);
const quiet = (steps) => steps.map((s) => ({ ...s, in_progress: false, children: quiet(s.children) }));

/** Plays a turn and keeps what became of it, before its stream ends. */
async function go(w, chat, turn) {
  const { answer } = turn;
  w.running.set(chat.id, [...(w.running.get(chat.id) ?? []), answer]);
  store(chat, turn, { text: '', steps: kept(answer.steps), inProgress: true, responseTime: null, moneySpentPending: true });
  await play(w, turn);
  // One that was stopped takes those that end after it along.
  const stopped = answer.closed === 'stopped' || chat.history.at(-1)?.status === 'interrupted';
  const status = stopped ? 'interrupted' : turn.failed ? 'error' : 'success';
  if (w.chats.get(chat.id) === chat) store(chat, turn, { text: turn.text, steps: kept(quiet(answer.steps)), made: turn.files, status });
  if (turn.pause) chat.pause = turn;
  answer.close('done');
  const others = (w.running.get(chat.id) ?? []).filter((a) => a !== answer);
  if (others.length) w.running.set(chat.id, others);
  else w.running.delete(chat.id);
}

// ------------------------------------------------------------------ as the server shows them

const hides = (w, chat) => [...chat.assistant_ids, chat.initial_assistant_id].some((id) => w.assistants.get(id)?.hide_tool_outputs);

function whole(w, chat, page = null) {
  const policy = w.older ? {} : { tool_call_policy: chat.tool_call_policy };
  const history = hides(w, chat) ? chat.history.map((e) => (e.thoughts ? { ...e, thoughts: waitingOnly(e.thoughts) } : e)) : chat.history;
  const dates = history.map((e) => e.date).sort();
  const first = w.assistants.get(chat.initial_assistant_id);
  const out = {
    id: chat.id, conversation_id: chat.id, conversation_name: chat.name, llm_model: chat.llm_model,
    enable_image_generation: null, image_generation_model: null, folder: chat.folder, pinned: chat.pinned,
    project: first?.is_global ? null : first?.project ?? null, user_id: chat.owner, user_name: PEOPLE.find((p) => p.id === chat.owner).name,
    assistant_ids: chat.assistant_ids, initial_assistant_id: chat.initial_assistant_id,
    assistant_data: chat.assistant_ids.map((id) => {
      const a = w.assistants.get(id);
      return {
        assistant_id: id, assistant_name: a?.name ?? id, assistant_icon: a?.icon_url ?? null, assistant_type: a?.type ?? null, context: a?.context ?? [],
        tools: a?.toolkits.flatMap((t) => t.tools) ?? [], conversation_starters: a?.conversation_starters ?? [], hide_tool_outputs: a?.hide_tool_outputs ?? false,
      };
    }),
    history, is_workflow_conversation: chat.workflow, category: null, import_source: null, attributes: null,
    date: local(chat.date), update_date: local(chat.update_date), finished_at: local(chat.finished_at),
    very_first_msg_at: dates[0] ?? null, very_last_msg_at: dates.at(-1) ?? null, ...policy,
  };
  if (!page) return out;
  // A part of the history is read in another way, which forgets what the chat says about tools.
  const sorted = page.order ? history.toSorted((a, b) => (page.order === 'desc' ? -1 : 1) * a.date.localeCompare(b.date)) : history;
  const { items, size, total, pages } = page.of(sorted);
  return {
    ...out, history: items, ...(w.older ? {} : { tool_call_policy: null }),
    pagination: { page: page.at, per_page: size, total, pages, has_next: page.at + 1 < pages, has_previous: page.at > 0 },
  };
}

const newest = (a, b) => b.update_date - a.update_date || (a.id < b.id ? 1 : -1);
const own = (w, me) => [...w.chats.values()].filter((c) => c.owner === me.id).sort(newest);

const listed = (w) => (chat) => {
  const dates = chat.history.map((e) => e.date).sort();
  return {
    id: chat.id, name: chat.name || null, folder: chat.folder, pinned: chat.pinned, is_workflow: chat.workflow,
    date: local(chat.update_date), update_date: local(chat.update_date), assistant_ids: chat.assistant_ids,
    initial_assistant_id: chat.initial_assistant_id, assistant_icon: w.assistants.get(chat.initial_assistant_id)?.icon_url ?? null, import_source: null, finished_at: local(chat.finished_at),
    // In the order of the alphabet, not in that of the ids.
    assistant_names: chat.assistant_ids.map((id) => w.assistants.get(id)?.name).filter(Boolean).sort(),
    workflow_id: chat.workflow ? chat.initial_assistant_id : null, conversation_id: chat.workflow ? chat.id : null,
    very_first_msg_at: dates[0] ?? null, very_last_msg_at: dates.at(-1) ?? null,
  };
};

/** The chat of an address, if it is the caller's. */
export function chatOf(w, me, id, status) {
  const chat = w.chats.get(id);
  if (!chat) throw missing('Conversation');
  if (chat.owner !== me.id) throw denied(status);
  return chat;
}

const visible = (a, me) => a.is_global || me.admin || a.created_by.id === me.id || (a.shared && me.projects[a.project]) || me.projects[a.project] === 'admin';
export const readable = (w, me, id) => {
  const a = w.assistants.get(id);
  if (!a) throw missing('Assistant');
  if (!visible(a, me)) throw denied();
  return a;
};
export const visibleTo = (w, me) => [...w.assistants.values()].filter((a) => visible(a, me));

// ------------------------------------------------------------------ messages and decisions

const NDJSON = { 'content-type': 'application/x-ndjson' };
const nobody = new Answer();
nobody.close('done');

/** An answer to a message comes without anything between its objects. */
function begin(w, { res, open }, chat, turn) {
  open(200, NDJSON);
  pour(turn.answer, res, { hidden: turn.assistant.hide_tool_outputs });
  go(w, chat, Object.assign(turn, { res, text: '', files: [], breaksAfter: w.breaksAfter }));
  w.breaksAfter = Infinity;
}

/** Both ways to write a field are fine. */
const either = (body) => Object.fromEntries(Object.entries(body ?? {}).map(([k, v]) => [k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`), v]));

async function send(w, { me, params: [id], body: said, ...conn }) {
  await w.shut;
  const body = either(said);
  const assistant = readable(w, me, id);
  if (body.file_names?.length && assistant.file_attachment_enabled === false) throw refuse(403, 'This assistant takes no files');
  if (assistant.bedrock && (body.file_names?.length || body.llm_model)) throw refuse(400, 'Not possible for an assistant that runs elsewhere');
  const strange = body.context_override?.find((s) => !SOURCES.some((known) => known.id === s));
  if (strange) throw refuse(422, `No such data source: ${strange}`);
  const [word] = wordIn(body.text ?? '') ?? [];
  if (word === 'blocked') throw refuse(422, 'A guardrail stopped this message');
  if (word === 'no sign-in') throw refuse(401, 'The tool server wants a sign-in', 'It refused the one it has.');
  // A chat that isn't there is made on the way.
  const chatId = body.conversation_id || randomUUID();
  if (!w.chats.has(chatId)) w.chats.set(chatId, newChat(me.id, id, { id: chatId }));
  const chat = chatOf(w, me, chatId, 403);
  if (chat.finished_at) throw refuse(409, 'This conversation is finished');
  w.said.push({ chat: chat.id, assistant: id, body });
  if (chat.pause) {
    chat.pause = null;
    chat.history.forEach((e) => cancelWaiting(e.thoughts ?? []));
  }
  const index = body.history_index ?? Math.max(-1, ...chat.history.map((e) => e.historyIndex)) + 1;
  const turn = { me, chat, body, assistant, index, answer: new Answer(), at: Date.now() };
  begin(w, conn, chat, Object.assign(turn, { acts: script(w, turn, index) }));
}

function resume(w, { me, params: [id], body, ...conn }) {
  const assistant = readable(w, me, id);
  const chat = w.chats.get(body?.conversation_id);
  if (chat?.owner !== me.id || ![...chat.assistant_ids, chat.initial_assistant_id].includes(id)) throw refuse(403, 'There is no such conversation, or it is not yours');
  const { decisions, action, thought_id: only } = body;
  if (Boolean(decisions) === Boolean(action) || body.stream === false || assistant.bedrock) throw refuse(422, 'This is no decision');
  if (!chat.pause) {
    cancelWaiting(chat.history.at(-1)?.thoughts ?? []);
    throw refuse(404, 'No call waits in this conversation');
  }
  const { pause: { calls }, answer: before, ...turn } = chat.pause;
  if (turn.assistant.id !== id) throw refuse(409, 'The call waits for another assistant');
  const shown = calls.filter((c) => c.shown).map((c) => c.step.id);
  const words = decisions ?? [{ thought_id: only ?? shown[0], action }];
  // Exactly those that wait, each of them once.
  if (words.map((d) => d.thought_id).sort().join() !== shown.toSorted().join()) throw refuse(409, 'These are not the calls that wait');
  chat.pause = null;
  const allowed = new Set(words.filter((d) => d.action === 'allow').map((d) => d.thought_id));
  const answer = new Answer();
  answer.steps = before.steps;
  const resumed = decide(answer.steps, calls, allowed);
  const denied = calls.filter((c) => !resumed.includes(c)).map((c) => c.tool);
  // The question gets the time of the decision.
  begin(w, conn, chat, { ...turn, pause: null, answer, resumed, denied: [...(turn.denied ?? []), ...denied], at: Date.now() });
}

/** Joins the first answer of the chat that still runs, from its beginning. */
function join(w, { me, params: [id], res, open }) {
  const chat = chatOf(w, me, id);
  const running = w.running.get(id) ?? [];
  open(200, NDJSON);
  pour(running.find((a) => !a.closed) ?? running[0] ?? nobody, res, { hidden: hides(w, chat), between: '\n' });
}

function stop(w, { me, params: [id] }) {
  const chat = chatOf(w, me, id);
  const running = w.running.get(id) ?? [];
  w.running.delete(id);
  const last = chat.history.at(-1);
  if (last?.inProgress) Object.assign(last, { inProgress: false, status: 'interrupted' });
  running.forEach((answer) => answer.close('stopped'));
  // It says so too when nothing ran.
  return { message: 'The conversation was stopped' };
}

// ------------------------------------------------------------------ the other requests

function change(w, { me, params: [id], body: said }) {
  const chat = chatOf(w, me, id);
  const body = either(said);
  if (body.name) chat.name = body.name;
  for (const field of ['pinned', 'folder']) if (body[field] != null) chat[field] = body[field];
  for (const field of ['llm_model', ...(w.older ? [] : ['tool_call_policy'])]) if (field in body) chat[field] = body[field];
  return whole(w, chat);
}

function search(w, { me, q }) {
  const words = q.get('query') ?? '';
  if (words.length < 3 || words.length > 100) throw refuse(422, 'query: 3 to 100 characters', []);
  const item = (type) => (v) => ({ id: v.id, name: v.name, updated_at: local(v.update_date ?? Date.now()), type, folder: v.folder ?? null, icon_url: null, finished_at: null });
  const of = (type, list) => list.filter((v) => has(words, v.name || 'New chat')).slice(0, 20).map(item(type));
  const folders = (w.folders.get(me.id) ?? []).map((name) => ({ id: name, name }));
  return { items: [...of('assistant', visibleTo(w, me)), ...of('chat', own(w, me)), ...of('folder', folders)] };
}

function addFolder(w, { me, body }) {
  const name = body?.folder?.trim();
  const folders = w.folders.get(me.id) ?? [];
  if (!name) throw refuse(422, 'folder: a name', []);
  if (folders.includes(name) || name === 'Default') throw refuse(400, 'There is a folder with this name');
  w.folders.set(me.id, [...folders, name]);
  return { message: 'The folder is there' };
}

/** A rating belongs to a place in the whole history, all entries counted. */
function rate(w, { me, body, req }) {
  const chat = chatOf(w, me, body?.conversationId, 403);
  const entry = chat.history[body.messageIndex];
  if (req.method === 'DELETE') {
    if (entry?.userMark?.feedback_id !== body.feedbackId) throw missing('Feedback');
    entry.userMark = null;
    return { message: 'The feedback is removed' };
  }
  if (!entry) throw refuse(500, 'Something went wrong');
  const id = randomUUID();
  entry.userMark = { mark: body.mark, rating: null, comments: body.comments ?? '', date: local(Date.now()), type: body.type ?? null, feedback_id: id };
  return { id };
}

function metrics(w, { me, params: [id] }) {
  const answers = chatOf(w, me, id).history.filter((e) => e.role === 'Assistant');
  const sum = (field) => answers.reduce((all, e) => all + (e[field] ?? 0), 0);
  return {
    conversation_id: id, total_input_tokens: sum('inputTokens'), total_output_tokens: sum('outputTokens'),
    ...(answers.length ? { total_money_spent: sum('moneySpent') } : {}), total_classifier_cost_usd: 0,
    money_spent_pending: answers.some((e) => e.moneySpentPending), money_spent_unavailable: false,
  };
}

function saveAs(w, { me, q, params: [id, turn, nth] }) {
  const chat = chatOf(w, me, id);
  const one = turn !== undefined;
  const entries = one ? chat.history.filter((e) => e.historyIndex === +turn).slice(nth * 2 + 1, nth * 2 + 2) : chat.history;
  if (one && !entries.length) throw refuse(422, 'This answer can’t be saved');
  return exported(q.get('export_format') ?? 'json', id, entries, refuse(501, 'There is no such format'));
}

export const routes = [
  ['GET', '/v1/conversations', (w, { me, q }) => {
    const all = own(w, me).map(listed(w));
    return q.has('page') || q.has('per_page') ? paged(q, all, 20, 200).items : all;
  }],
  ['POST', '/v1/conversations', (w, { me, body }) => {
    const { initial_assistant_id: assistant, folder = null } = either(body);
    const chat = newChat(me.id, assistant, { folder });
    w.chats.set(chat.id, chat);
    return whole(w, chat);
  }],
  ['GET', '/v1/conversations/search', search],
  ['GET', '/v1/conversations/folders/list', (w, { me }) => (w.folders.get(me.id) ?? []).map((name) => ({ id: name, folder_name: name, user_id: me.id, date: local(Date.now()), update_date: null, user_abilities: [] }))],
  ['POST', '/v1/conversations/folder', addFolder],
  ['GET', '/v1/conversations/:id', (w, { me, q, params: [id] }) => {
    const chat = chatOf(w, me, id);
    if (!['page', 'per_page', 'sort_order'].some((name) => q.has(name))) return whole(w, chat);
    return whole(w, chat, { at: number(q, 'page', 0), order: q.get('sort_order'), of: (list) => paged(q, list, 20, 500) });
  }],
  ['PUT', '/v1/conversations/:id', change],
  ['DELETE', '/v1/conversations/:id', (w, { me, params: [id] }) => {
    chatOf(w, me, id);
    w.chats.delete(id);
    return { message: 'The conversation is removed' };
  }],
  ['DELETE', '/v1/conversations/:id/history', (w, { me, params: [id] }) => {
    const chat = Object.assign(chatOf(w, me, id), { history: [], pause: null });
    return whole(w, chat);
  }],
  ['POST', '/v1/conversations/:id/abort', stop],
  ['GET', '/v1/conversations/:id/stream', join],
  ['GET', '/v1/conversations/:id/export', saveAs],
  ['GET', '/v1/conversations/:id/history/:turn/:pair/export', saveAs],
  ['GET', '/v1/assistants/metrics/:id', metrics],
  ['POST', '/v1/assistants/:id/model', send],
  ['POST', '/v1/assistants/:id/model/tool-call/resume', resume],
  ['POST', '/v1/feedback', rate],
  ['DELETE', '/v1/feedback', rate],
  ['POST', '/v1/share/conversations', (w, { me, body }) => {
    const { id } = chatOf(w, me, body?.chat_id);
    if (!w.shares.has(id)) w.shares.set(id, randomUUID().replaceAll('-', '').slice(0, 12));
    return new Reply(201, { share_id: `share_${id}`, token: w.shares.get(id), created_at: local(Date.now()), access_count: 0 });
  }],
];

// ------------------------------------------------------------------ those that are there from the start

/** Turns of usual days, the last of them at `end`. Every second one was written in CodeMie's web window. */
const turns = (count, end, assistant, from = 0) => Array.from({ length: count }, (_, i) => {
  const [ask, text] = TALK[(from + i) % TALK.length];
  const at = end - (count - i) * 11 * 60e3;
  const look = step({ author_name: titled('read_tide_table'), input_text: JSON.stringify(TOOLS.read_tide_table.input), message: TOOLS.read_tide_table.output, in_progress: false, metadata: { tool_name: 'read_tide_table' } });
  return pair(i, { ask, raw: i % 2 ? typed(ask) : null, at }, { text, assistant, steps: i % 3 ? [] : [look], done: at + 7000 });
}).flat();

/** The chat a pause is in, as a message with “two tools” left it. */
function waiting(w, me) {
  const at = Date.now() - 2 * HOUR;
  const chat = newChat(me.id, 'tide-desk', { id: 'c-waiting', name: 'Notice about lamp 4', date: at, update_date: at });
  const calls = ['create_notice', 'send_message'].map((tool) => {
    const text = JSON.stringify(TOOLS[tool].input);
    return { tool, shown: true, step: step({ author_name: titled(tool), input_text: text, metadata: { tool_name: tool, tool_args_text: text } }) };
  });
  const answer = new Answer();
  answer.steps = calls.map((c) => ({ ...c.step, interrupted: true, in_progress: false, message: 'This call waits for a yes or a no.' }));
  const body = { text: 'Tell everybody that the east pier is closed on Thursday', tool_call_policy: 'ask_for_approval' };
  const turn = { me, chat, body, assistant: w.assistants.get('tide-desk'), index: 0, answer, at, stored: true, pause: { calls } };
  // What is left of such an answer after its calls.
  chat.pause = { ...turn, acts: script(w, { ...turn, body: { text: 'two tools' } }, 0).slice(2) };
  chat.history = pair(0, { ask: body.text, at }, { text: '', assistant: 'tide-desk', steps: kept(answer.steps), done: at + 4000 });
  return chat;
}

/** 300 chats for the member, a few for the project admin and none for the administrator. */
export function fill(w) {
  const now = Date.now();
  const [mira, noor] = PEOPLE;
  const add = (owner, assistant, name, days, history, more = {}) => {
    const at = now - days * DAY;
    const chat = newChat(owner.id, assistant, { id: `c-${w.chats.size + 1}`, name, date: at - HOUR, update_date: at, history: history(at), ...more });
    w.chats.set(chat.id, chat);
    return chat;
  };
  const talk = (count, assistant, from) => (at) => turns(count, at, assistant, from);

  const rounds = add(mira, 'tide-desk', 'Winter rounds', 0.01, talk(60, 'tide-desk'), { id: 'c-rounds', pinned: true });
  const { date } = rounds.history.at(-1);
  // The 57th turn was answered twice, the 59th failed and the 60th was stopped.
  Object.assign(rounds.history.at(-3), { status: 'error', message: 'The model is not available at the moment.' });
  Object.assign(rounds.history.at(-1), { status: 'interrupted' });
  rounds.history.push(...pair(56, { ask: TALK[6][0], at: Date.parse(date) + 60e3 }, { text: 'A second try: it prints the depth in metres, one number.', assistant: 'tide-desk', done: Date.parse(date) + 65e3 }));
  w.chats.set('c-waiting', waiting(w, mira));
  add(mira, 'harbor-office', 'Morning briefing', 0.2, (at) => [
    ...turns(2, at - HOUR, 'tide-desk'), ...turns(1, at, 'berth-clerk', 5).map((e) => ({ ...e, historyIndex: 2 })),
  ], { id: 'c-briefing', assistant_ids: ['tide-desk', 'berth-clerk'] });
  add(mira, 'tide-desk', 'Ladders at the north quay', 0.25, (at) => WEB_TALK.flatMap(([ask, text], i) => (
    pair(i, { ask, raw: typed(ask), at: at - (WEB_TALK.length - i) * 60e3 }, { text, assistant: 'tide-desk', done: at }))), { id: 'c-web' });
  add(mira, 'lighthouse-keeper', 'Why does a lens have rings?', 0.3, talk(1, 'lighthouse-keeper', 3), { id: 'c-lens' });
  add(mira, 'quiet-clerk', 'A question for the clerk', 0.4, talk(3, 'quiet-clerk', 1), { id: 'c-quiet' });
  add(mira, 'tide-desk', 'Report on the winter', 0.5, (at) => pair(0, { ask: 'Give me the long report', at: at - 60e3 }, { text: longText(), assistant: 'tide-desk', done: at }), { id: 'c-report' });
  add(mira, 'tide-desk', 'Autumn audit', 1, talk(2, 'tide-desk', 2), { id: 'c-finished', finished_at: now - DAY });
  add(mira, 'odd-name', `${'A name that goes on and on, '.repeat(6)}<b>&amp;</b> 🚢`, 1.2, talk(1, 'odd-name'), { id: 'c-odd', folder: FOLDERS[0] });
  add(mira, 'tide-desk', '', 1.3, () => [], { id: 'c-empty', assistant_ids: ['tide-desk'] });
  add(mira, 'nightly-flow', 'Nightly import', 1.4, () => [], { id: 'c-flow', workflow: true });
  for (let i = w.chats.size; i < 300; i++) {
    const assistant = ['tide-desk', 'berth-clerk', 'notice-board', 'market-3'][i % 4];
    const topic = TOPICS[i % TOPICS.length];
    const round = Math.floor(i / TOPICS.length);
    add(mira, assistant, round ? `${topic} (${round + 1})` : topic, 1 + i / 2.5, talk(1 + (i % 3), assistant, i), { folder: i % 5 ? null : FOLDERS[(i / 5) % 4], pinned: i === 20 });
  }
  w.folders.set(mira.id, [...FOLDERS, 'Empty folder']);

  for (let i = 0; i < 5; i++) add(noor, 'harbor-office', TOPICS[i + 5], i + 0.5, talk(2, 'harbor-office', i));
  w.folders.set(noor.id, ['Team']);
}
