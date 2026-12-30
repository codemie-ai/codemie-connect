// What the parts of the fake CodeMie share: refusals, times and pages of a list.

/** An answer that isn't a 200 with JSON. `body` as text or bytes goes out as it is. */
export class Reply {
  constructor(status, body, headers = {}) {
    Object.assign(this, { status, body, headers });
  }
}

/** Thrown where a request is refused, in the server's own envelope. */
export const refuse = (status, message, details = null) =>
  new Reply(status, { error: { message, details, help: null } });

/** The two ways to say “not yours”: for things it is a 401, which isn't the end of a session. */
export const denied = (status = 401) => refuse(status, 'Access denied', 'This belongs to somebody else.');
export const missing = (what) => refuse(404, `${what} not found`, `There is no such ${what.toLowerCase()}.`);

/** Most times come without a zone, those of messages with one. */
export const local = (at) => (at == null ? null : new Date(at).toISOString().replace('Z', '000'));
export const zoned = (at) => new Date(at).toISOString().replace('Z', '000Z');

/** A whole number of the query, or the refusal the real server's checks give. */
export function number(q, name, usual, least = 0, most = Infinity) {
  const given = q.get(name);
  if (given === null) return usual;
  if (!/^\d+$/.test(given) || +given < least || +given > most) {
    throw new Reply(422, { error: { message: `${name}: not a number it takes`, details: [{ loc: ['query', name] }] } });
  }
  return +given;
}

export function paged(q, list, usual, most) {
  const [page, size] = [number(q, 'page', 0), number(q, 'per_page', usual, 1, most)];
  const items = list.slice(page * size, (page + 1) * size);
  return { items, page, size, total: list.length, pages: Math.ceil(list.length / size) };
}

/** `filters` of a list: one JSON object as text. */
export function filters(q) {
  try {
    return JSON.parse(q.get('filters') || '{}');
  } catch {
    throw refuse(400, 'These are no filters', 'They have to be a JSON object.');
  }
}

/** Whether the words are in one of these texts. No words: yes. */
export const has = (words, ...texts) => texts.some((t) => (t ?? '').toLowerCase().includes((words ?? '').toLowerCase()));
