// The facts Rust gives with each dialog of `ctx.codemie`, and what it gives of a file of a skill:
// real answers, which Rust tests write to fixtures/contract/. A test that needs something else, such
// as a long name or an odd sign, lays that over a real answer.
import { readFileSync } from 'node:fs';

const contract = name => JSON.parse(readFileSync(new URL(`./fixtures/contract/${name}.json`, import.meta.url), 'utf8'));

/** Every answer by its kind, and by `<kind>:<form>` where a kind has other forms too. */
export const ANSWERS = contract('codemie-dialogs');
export const kindOf = name => name.split(':')[0];
/** A copy of one of them, with `more` laid over it. */
export const facts = (name, more = {}) => ({ ...structuredClone(ANSWERS[name]), ...more });

/** What a look at a file of an update gives: `both`, where it lies in two folders and the user made the
 *  two different, and `one`. */
export const LOOKS = contract('codemie-skill-file');
/** One side of such a look, with this text. */
export const page = (text, more = {}) => ({ ...LOOKS.one.now, text, size: new TextEncoder().encode(text).length, ...more });

/** A name as long as Rust lets one be, of characters that are each drawn as eight. */
export const ENDLESS = `Harbor ${'\u200b\u200c'.repeat(147)}`;
/** One as long, of a letter that is as wide as five others and more. */
export const WIDE = '\ufdfd'.repeat(300);
