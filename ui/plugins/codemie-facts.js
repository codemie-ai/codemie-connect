// The facts Rust gives with each dialog of `ctx.codemie`: what each kind has, and of which type.
// A dialog with a hole in it would get a yes to something the user wasn't told, so when a fact is
// missing or is something else, there is no dialog and the call fails, in words.
const text = v => typeof v === 'string';
const flag = v => typeof v === 'boolean';
const many = v => Number.isInteger(v) && v >= 0;
const word = (...words) => v => words.includes(v);
const maybe = is => v => v === null || is(v);
const list = is => v => Array.isArray(v) && v.every(is);
const some = is => v => list(is)(v) && v.length > 0;
const all = shape => v => !!v && typeof v === 'object' && Object.entries(shape).every(([key, is]) => is(v[key]));

/** `helper`: the name of the one that calls, empty when CodeMie doesn't say it, `null` when it is the
 *  assistant itself. */
const CALL = { call: many, tool: text, label: flag, helper: maybe(text), input: text, cut: flag, tooLong: flag, missing: flag, script: flag };
/** Why later tools of the answer may run unasked, though this one waits. `before`: the user chose a
 *  stricter setting since its message was sent. `elsewhere`: Connect doesn't know how it was sent (from
 *  CodeMie's own window, or before Connect was started). `null`: they wait as the setting says. */
const LATER = maybe(word('before', 'elsewhere'));
/** A list that has something, and nothing twice: a yes, or a file to open, goes by its `key`. */
const each = (key, shape) => v => some(all(shape))(v) && new Set(v.map(one => one[key])).size === v.length;

const SKILL = {
  plugin: text, kind: word('skill', 'assistant'), title: text, by: maybe(text), about: maybe(text), server: text, name: text,
  kits: list(text), mcp: list(text), asks: maybe(flag), left: list(all({ path: text })), leftMore: many, reads: list(text), readsMore: many,
  runs: list(all({ start: text, left: many, end: text })), runsMore: many,
};

const FACTS = {
  sign_in: { plugin: text, address: maybe(text) },
  sign_in_wait: { server: text },
  identity: { name: text, email: maybe(text), server: text, other: flag },
  sign_out: { plugin: text, name: text, server: text },
  tools: { plugin: text, chat: maybe(text), assistant: text, calls: each('call', CALL), whole: flag, later: LATER },
  policy: { plugin: text, chat: maybe(text), assistant: text, policy: word('auto', 'smart'), now: word('smart', 'ask') },
  chat_clear: { plugin: text, name: maybe(text), turns: many },
  chat_delete: { plugin: text, name: maybe(text), turns: many },
  chat_share: { plugin: text, name: maybe(text), server: text },
  skill_install: { ...SKILL, files: each('path', { path: text, size: many, script: flag }) },
  skill_update: {
    ...SKILL, folders: some(text), edited: list(text), gone: list(text), aside: list(text),
    files: each('path', { path: text, size: maybe(many), script: flag, change: word('added', 'changed', 'removed', 'same') }),
  },
  skill_remove: { plugin: text, kind: word('skill', 'assistant'), title: text, name: text, folders: list(text), files: many, edited: list(text), others: list(text), more: many, missing: flag },
};

/** Whether a dialog of this kind can say all of these facts. */
export const isWhole = (kind, facts) => Object.hasOwn(FACTS, kind) && all(FACTS[kind])(facts)
  && (kind !== 'skill_remove' || facts.missing || facts.folders.length > 0);
