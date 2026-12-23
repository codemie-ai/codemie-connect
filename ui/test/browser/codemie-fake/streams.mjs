// Answers of the fake CodeMie while they arrive: what is sent, how its bytes are cut, and what
// happens at a tool that has to wait.
//
// An answer is a list of acts (`script`). A pause keeps the acts that are left, and the decisions
// go on with them.
import { randomUUID } from 'node:crypto';
import { MODELS, TOOLS, titled } from './data.mjs';
import { picture, save } from './files.mjs';
import { chatter, longText } from './texts.mjs';

/** Every field goes out each time, most of them empty. */
const CHUNK = Object.fromEntries([
  'time_elapsed', 'generated_chunk', 'generated', 'thought', 'context', 'last', 'debug', 'workflow_execution_id', 'workflow_state',
  'execution_error', 'success', 'agent_error', 'tool_errors', 'error_details', 'a2ui', 'tool_call_pending', 'money_spent', 'routing',
].map((name) => [name, null]));
CHUNK.last = false;

export const step = (fields) => ({
  id: randomUUID(), parent_id: null, metadata: {}, in_progress: true, event_type: null, input_text: '', message: '',
  author_type: 'Tool', author_name: 'Codemie Thoughts', output_format: 'text', error: false, interrupted: false,
  aborted: false, truncated: false, children: [], routing: null, ...fields,
});

const WAITING = { interrupted: true, in_progress: false, message: 'This call waits for a yes or a no.' };
const ALLOWED = { interrupted: false, in_progress: true, message: '' };
const ended = (message) => ({ interrupted: false, aborted: true, in_progress: false, message });
const DENIED = ended('The user denied this call.');
const CANCELLED = ended('Nobody decided on this call, so it was cancelled.');

/** All steps of an answer, helpers' ones too. */
export const every = (steps) => steps.flatMap((s) => [s, ...every(s.children)]);

/** One that still waits when a new message comes is over. */
export function cancelWaiting(steps) {
  every(steps).filter((s) => s.interrupted).forEach((s) => Object.assign(s, CANCELLED));
}

// ------------------------------------------------------------------ an answer that arrives

export class Answer {
  sent = [];
  steps = [];
  ears = new Set();
  /** Why nothing comes any more: `done`, `stopped`, or false. */
  closed = false;
  #over = [];

  send(chunk) {
    if (this.closed) return;
    this.sent.push(chunk);
    if (chunk.thought) this.#keep(chunk.thought);
    this.ears.forEach((hear) => hear(chunk));
  }

  /** What was said of a step is added to what is there. */
  #keep(said) {
    const all = every(this.steps);
    const known = all.find((s) => s.id === said.id);
    if (!known) {
      const parent = all.find((s) => s.id === said.parent_id);
      (parent ? parent.children : this.steps).push(structuredClone(said));
      return;
    }
    // The first word on an allowed call takes the place of what stood there while it waited.
    const { children, message, ...rest } = said;
    Object.assign(known, rest, { message: known.message + message, input_text: said.input_text || known.input_text });
  }

  close(why) {
    if (this.closed) return;
    this.closed = why;
    this.ears.forEach((hear) => hear(null));
    this.#over.forEach((tell) => tell());
  }

  /** Ends when the answer does. */
  over() {
    return this.closed ? Promise.resolve() : new Promise((tell) => this.#over.push(tell));
  }
}

/** In the middle of the first character of several bytes, or of the object. */
function cut(bytes) {
  const at = bytes.findIndex((b) => b >= 0xc2);
  return at < 0 ? bytes.length >> 1 : at + 1;
}

/** What is seen of an assistant that hides its steps: calls that wait, and the answer. */
function unhidden(chunk) {
  if (!chunk.thought) return chunk;
  if (!chunk.thought.interrupted) return null;
  return { ...chunk, thought: reduced(chunk.thought) };
}
const reduced = ({ id, parent_id, author_name, author_type, input_text, message, interrupted, in_progress }) => (
  step({ id, parent_id, author_name, author_type, input_text, message, interrupted, in_progress })
);

/** The stored steps as such an assistant shows them: those that wait, and what they stand in. */
export const waitingOnly = (steps) => steps.flatMap((s) => {
  const children = waitingOnly(s.children);
  if (!s.interrupted && !children.length) return [];
  return [{ ...reduced(s), message: s.interrupted ? s.message : '', children }];
});

/**
 * Sends an answer to whoever listens, from its beginning. The objects come back to back, and each
 * piece ends in the middle of one, in the middle of a character if it has one of several bytes.
 */
export function pour(answer, res, { hidden = false, between = '' } = {}) {
  let tail = Buffer.alloc(0);
  let late;
  const rest = () => {
    if (tail.length) res.write(tail);
    tail = Buffer.alloc(0);
  };
  const hear = (chunk) => {
    if (!chunk) {
      clearTimeout(late);
      rest();
      res.end();
      return;
    }
    const seen = hidden ? unhidden(chunk) : chunk;
    if (!seen) return;
    clearTimeout(late);
    const bytes = Buffer.from(JSON.stringify({ ...CHUNK, ...seen }) + between);
    const at = cut(bytes);
    res.write(Buffer.concat([tail, bytes.subarray(0, at)]));
    tail = bytes.subarray(at);
    // Nobody waits for the end of a word until the next one comes.
    late = setTimeout(rest, 20);
  };
  res.on('close', () => {
    answer.ears.delete(hear);
    clearTimeout(late);
  });
  answer.sent.forEach(hear);
  if (answer.closed) hear(null);
  else answer.ears.add(hear);
}

// ------------------------------------------------------------------ whether a tool waits

const STRICT = ['auto_approve', 'approve_for_me', 'ask_for_approval'];

/** What holds for a turn: its message's word, the chat's, the assistant's, and never less than the server's. */
function policy(w, { assistant, chat, body }) {
  const feature = w.features['features:tool_permissions'];
  const model = MODELS.find((m) => m.base_name === (body.llm_model || chat.llm_model || assistant.llm_model_type));
  if (!feature || model?.react_agent) return STRICT[0];
  const own = assistant.tool_permissions ?? { tool_call_policy: STRICT[0], allow_override: true };
  const wanted = (own.allow_override && (body.tool_call_policy || chat.tool_call_policy)) || own.tool_call_policy;
  return STRICT[Math.max(STRICT.indexOf(wanted), STRICT.indexOf(feature.min_tool_call_policy))];
}

const waits = (rule, tool) => rule === STRICT[2] || (rule === STRICT[1] && !TOOLS[tool].safe);

// ------------------------------------------------------------------ the acts

/** A little time, less when the answer ends meanwhile. */
async function beat(w, turn, beats = 1) {
  const { answer, res } = turn;
  const time = new Promise((done) => setTimeout(done, w.pace * beats));
  await Promise.race([time, answer.over()]);
  while (w.held && !answer.closed) await Promise.race([w.held, answer.over()]);
  if (answer.sent.length > turn.breaksAfter) {
    turn.breaksAfter = Infinity;
    res.destroy();
  }
}

const ACTS = {
  /** The model's words come as a step; long ones in larger pieces. */
  async say(w, turn, { text, parent = null, beats = 1 }) {
    const { answer } = turn;
    const one = step({ parent_id: parent, event_type: 'llm_start' });
    answer.send({ thought: one });
    const size = Math.max(9, Math.ceil(text.length / 160));
    for (const words of text.match(new RegExp(`[\\s\\S]{1,${size}}`, 'gu')) ?? []) {
      await beat(w, turn, beats);
      // Older readers cut the stream at these two characters, so live words never have them.
      answer.send({ thought: { ...one, event_type: 'llm_new_token', message: words.replaceAll('}{', '}_{') } });
    }
    answer.send({ thought: { ...one, event_type: 'llm_end', message: '', in_progress: false } });
  },
  /** Calls that are made at once. When one of them has to wait, all do. */
  async calls(w, turn, { tools, parent = null }) {
    const rule = policy(w, turn);
    const calls = tools.map((tool) => {
      const text = JSON.stringify(TOOLS[tool].input);
      const about = { tool_name: tool, tool_args_text: text, tool_type: 'function' };
      return { tool, shown: waits(rule, tool), step: step({ parent_id: parent, author_name: titled(tool), input_text: text, event_type: 'tool_start', metadata: about }) };
    });
    for (const call of calls) {
      await beat(w, turn);
      turn.answer.send({ thought: call.step });
    }
    if (!calls.some((c) => c.shown)) return run(w, turn, calls);
    turn.pause = { calls, denied: [] };
    for (const { step: s } of calls.filter((c) => c.shown)) {
      turn.answer.send({ thought: { ...s, ...WAITING, event_type: null }, last: true });
    }
  },
  /** A helper begins, or ends. Its own steps are inside this one. */
  helper(w, { answer }, { id, name, ask, message = '' }) {
    answer.send({ thought: step({ id, author_type: 'Agent', author_name: name, input_text: ask, message, in_progress: !message, event_type: message ? 'tool_end' : 'tool_start' }) });
  },
  /** The last words, live and then whole. */
  async end(w, turn, { text, live = true }) {
    const said = typeof text === 'function' ? text(turn) : text;
    if (live) await ACTS.say(w, turn, { text: said });
    await beat(w, turn);
    if (turn.answer.closed) return;
    turn.text = said;
    turn.answer.send({
      generated: said, generated_chunk: '', time_elapsed: (Date.now() - turn.at) / 1000, success: true, last: true,
      // After a pause the server doesn't say what it cost.
      ...(turn.resumed ? {} : { money_spent: 0.0042 }),
    });
  },
  /** One that isn't CodeMie's own sends its words as they are, and no word on success. */
  async plain(w, turn, { text }) {
    for (const words of text.match(/[\s\S]{1,12}/gu)) {
      await beat(w, turn);
      turn.answer.send({ generated_chunk: words });
    }
    if (turn.answer.closed) return;
    turn.text = text;
    turn.answer.send({ generated: text, generated_chunk: '', time_elapsed: (Date.now() - turn.at) / 1000, last: true });
  },
  fail(w, turn, { text }) {
    turn.failed = true;
    turn.text = text;
    const why = { error_code: 'llm_unavailable', message: 'The model is not available at the moment.', details: null, stacktrace: null };
    turn.answer.send({ generated: text, generated_chunk: '', time_elapsed: 1.2, success: false, last: true, execution_error: why.error_code, agent_error: why });
  },
  /** The connection of whoever asked breaks in the middle of an object. The answer goes on. */
  cut(w, { res }) {
    res.destroy();
  },
  file(w, turn) {
    turn.files.push(save(w, turn.me.id, 'tides-december.png', picture()));
  },
  wait: (w, turn, { beats }) => beat(w, turn, beats),
};

/** The results of these calls. */
async function run(w, turn, calls) {
  for (const { tool, step: s } of calls) {
    await beat(w, turn, 4);
    turn.answer.send({ thought: { ...s, event_type: 'tool_end', message: TOOLS[tool].output, in_progress: false } });
  }
}

/** Plays a turn until it ends or waits. */
export async function play(w, turn) {
  if (turn.resumed) await run(w, turn, turn.resumed);
  while (turn.acts.length && !turn.answer.closed && !turn.pause) {
    const act = turn.acts.shift();
    await ACTS[act.do](w, turn, act);
  }
}

/** Puts the user's word on the calls that waited. What runs now is given back. */
export function decide(steps, calls, allowed) {
  const goes = (call) => !call.shown || allowed.has(call.step.id);
  for (const call of calls) {
    Object.assign(every(steps).find((s) => s.id === call.step.id), goes(call) ? ALLOWED : DENIED);
  }
  return calls.filter(goes);
}

// ------------------------------------------------------------------ what a message sets off

const afterTools = ({ denied = [] }) => (denied.length
  ? `I left out what you didn’t want: ${denied.map((t) => `**${titled(t)}**`).join(', ')}. The rest is done.`
  : 'Done. The notice is on the board for **Thursday, 08:00–14:00**, and the pilots know that they should use the west pier.');

const beside = [{ do: 'say', text: 'I’ll put a notice on the board and tell the pilots – two things.' }];
const say = (text) => ({ do: 'end', text });

/** The first of these words in a message decides what the answer is. */
export const WORDS = [
  ['two tools', 'two calls wait for you at once', () => [...beside, { do: 'calls', tools: ['create_notice', 'send_message'] }, say(afterTools)]],
  ['tool after tool', 'one call waits, and after your yes another one', () => [{ do: 'calls', tools: ['create_notice'] }, { do: 'say', text: 'Now the pilots.' }, { do: 'calls', tools: ['send_message'] }, say(afterTools)]],
  ['one tool', 'one call waits', () => [{ do: 'calls', tools: ['create_notice'] }, say(afterTools)]],
  ['look it up', 'a call that only reads', () => [{ do: 'say', text: 'Let me look at the table.' }, { do: 'calls', tools: ['read_tide_table'] }, say('High water is at **06:12** (4.8 m) and at **18:39** (4.6 m).')]],
  ['long', 'an answer of 50 KB with code, a table and lists', () => [say(longText())]],
  ['slow', 'an answer that takes its time: stop it, reload, or write in another chat', (n) => [{ do: 'say', text: chatter(n), beats: 8 }, { do: 'wait', beats: 80 }, say(chatter(n + 1))]],
  ['break', 'the connection breaks in the middle; the answer goes on without you', (n) => [{ do: 'say', text: 'First the lamps, then the ladders – I begin with' }, { do: 'cut' }, { do: 'wait', beats: 40 }, say(chatter(n))]],
  ['error', 'an answer that ends with an error', () => [{ do: 'say', text: 'I start with the plan of' }, { do: 'fail', text: 'I start with the plan of' }]],
  ['draw it', 'an answer with a diagram', () => [say('The way of a ship:\n\n```mermaid\ngraph TD\n  Sea --> Lock\n  Lock --> Berth\n```')]],
  ['blocked', 'refused before it begins', null],
  ['no sign-in', 'a tool of the assistant refuses its own sign-in, and yours still holds', null],
  ['make a file', 'an answer with a picture to look at and to save', () => [{ do: 'file' }, say((turn) => `Here are the tides of December:\n\n![Tides](sandbox:/v1/files/${turn.files.at(-1)})\n\nYou can [save the picture](sandbox:/v1/files/${turn.files.at(-1)}) too.`)]],
];
export const wordIn = (text) => WORDS.find(([word]) => new RegExp(`\\b${word}\\b`, 'i').test(text));

/** The acts of an answer to `text`, the turn number `n` of its chat. */
export function script(w, { assistant, body }, n) {
  const search = body.enable_web_search ? [{ do: 'calls', tools: ['web_search'] }] : [];
  if (assistant.bedrock) return [{ do: 'plain', text: `The pilots’ service says: ${chatter(n)}` }];
  const [, , acts] = wordIn(body.text ?? '') ?? [];
  if (acts) return [...search, ...acts(n)];
  const helpers = assistant.assistant_ids.map((id) => w.assistants.get(id)).flatMap((helper, i) => {
    const id = randomUUID();
    const ask = 'What should the morning shift know?';
    return [
      { do: 'helper', id, name: helper.name, ask },
      { do: 'calls', tools: [i ? 'search_logbook' : 'read_tide_table'], parent: id },
      { do: 'say', text: chatter(n + i), parent: id },
      { do: 'helper', id, name: helper.name, ask, message: 'Told the office.' },
    ];
  });
  return [...search, ...helpers, say(chatter(n))];
}
