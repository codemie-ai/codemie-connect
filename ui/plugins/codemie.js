// The window's side of `ctx.codemie` (docs: src-tauri/src/plugins/services/codemie/mod.rs).
//
// A frame's call goes to Rust with the frame's own id. Rust answers `{value}`, for the frame, or
// `{confirm: {token, kind, facts}}`: a dialog of Connect's own to show first. The user's choice
// goes back with the token, and that may lead to a next dialog. Tokens, facts and dialogs stay
// here; the frame hears the value or a failure (`{code, message}`).
//
// codemie-dialogs.js draws the dialogs. No DOM access at import.

/** The most calls of one frame at once. */
export const MAX_CALLS = 32;
/** After the user's no, a frame's next question within this time is a no without a dialog, so a
 *  page can't ask until they give in. It fails as `busy`, with words the page can show: a page says
 *  nothing about `cancelled`, and to somebody who closed the dialog by mistake its button looked dead. */
const AGAIN_MS = 2000;
/** The calls that need the plugin on screen, as `OPS` in mod.rs has them; Rust refuses them else. */
export const NEEDS_PAGE = new Set([
  'account.signIn', 'account.signOut', 'assistants.icon', 'assistants.favorite',
  'chat.newFolder', 'chat.send', 'chat.review', 'chat.deny', 'chat.policy', 'chat.rename', 'chat.pin', 'chat.move', 'chat.rate', 'chat.clear', 'chat.remove', 'chat.share', 'chat.export',
  'files.pick', 'files.upload', 'files.paste', 'files.diagram', 'files.save',
  'skills.favorite', 'skills.install', 'skills.update', 'skills.remove', 'skills.reveal',
]);

const failure = (code, message) => Object.assign(new Error(message), { code });

/**
 * `send(op, data)` is Connect's `plugins_request`. `dialogs.open(kind, facts, {peek, signal})`
 * shows a dialog and resolves to the user's choice, null when they closed it, or, for a dialog
 * that goes on by itself, to the `{confirm}` that follows it. `peek(ask)` asks Rust for more about
 * the open dialog: `{value}`, or that next `{confirm}`. The dialog closes when `signal` aborts.
 *
 * Every `{confirm}` is answered, with a no when nobody can see its dialog: Rust shows one at a
 * time, so one left open would block the others.
 */
export function createCodemieBridge({ send, dialogs, now = () => Date.now() }) {
  // This window shows no dialog yet, so one Rust still has open is the last window's. Said before
  // any call, or it could be a dialog of this one: when Rust refuses it (the data folder is being
  // moved), the next call says it again first.
  let started = null;
  const start = () => (started ??= send('frame_codemie_start', {}).catch(e => { started = null; throw e; }));
  start().catch(() => {});
  /** frame → {calls, cancelledAt, page}: `page` aborts when the page in the frame goes. */
  const frames = new WeakMap();
  const stateOf = rec => {
    if (!frames.has(rec)) frames.set(rec, { calls: 0, cancelledAt: -Infinity, page: new AbortController() });
    return frames.get(rec);
  };

  /** Runs `op` for the frame `rec`; `onScreen()` is what the window itself sees now, and `isThere()`
   *  whether the user is still on the page the call came from. `covered()`: null, or a promise that
   *  ends with what lies over the page now. */
  async function call(rec, op, args, onScreen, { isThere = onScreen, covered = () => null } = {}) {
    const frame = stateOf(rec);
    if (frame.calls >= MAX_CALLS) throw failure('limit', 'Too many CodeMie calls at once.');
    frame.calls++;
    const { signal } = frame.page;
    try {
      await start();
      // Under a dialog nobody could ask for this. It may be a message whose files took a while, or what
      // comes after a dialog that is just closing: it waits, and isn't refused.
      for (let over; NEEDS_PAGE.has(op) && (over = covered());) {
        await over;
        if (signal.aborted) throw failure('cancelled', 'Cancelled');
      }
      let reply = await send('frame_codemie', { id: rec.id, op, args, onScreen: onScreen() });
      // Rust may have taken seconds: a user who left the page meanwhile is asked nothing over another
      // one. One who only scrolled the button away still waits for the question.
      if (reply?.confirm && !isThere()) return await refuse(rec.id, reply);
      if (reply?.confirm && now() - frame.cancelledAt < AGAIN_MS) return await refuse(rec.id, reply, failure('busy', 'Connect asks nothing right after you closed a question. Try again'));
      while (reply?.confirm) reply = await (signal.aborted ? refuse(rec.id, reply) : confirm(rec.id, reply.confirm, frame, signal));
      return reply?.value ?? null;
    } finally {
      frame.calls--;
    }
  }

  async function confirm(id, { token, kind, facts }, frame, signal) {
    let open = true;
    const peek = async ask => {
      const reply = await send('frame_codemie_peek', { id, token, ask });
      // The next dialog, but the user has closed this one meanwhile.
      return reply?.confirm && !open ? refuse(id, reply) : reply;
    };
    let choice;
    try {
      choice = await dialogs.open(kind, facts, { peek, signal }).finally(() => { open = false; });
    } catch (e) {
      await no(id, token).catch(() => {});
      throw e;
    }
    if (choice?.confirm) return choice;
    if (choice !== null && choice !== undefined) return send('frame_codemie_answer', { id, token, choice });
    if (!signal.aborted) frame.cancelledAt = now();
    return no(id, token);
  }

  /** Tells Rust no. It may have closed the dialog by itself: that is a no too. */
  const no = (id, token) => send('frame_codemie_answer', { id, token, choice: null })
    .catch(e => { throw e?.code === 'not_found' ? failure('cancelled', 'Cancelled') : e; });

  /** Says no to a dialog nobody will see, and to those that follow it; the call fails with `why`. */
  async function refuse(id, reply, why = failure('cancelled', 'Cancelled')) {
    try {
      while (reply?.confirm) reply = await no(id, reply.confirm.token);
    } catch (e) {
      // Rust's own word for a no.
      if (e?.code !== 'cancelled') throw e;
    }
    throw why;
  }

  /** The page in the frame `rec` went (unloaded, or loaded again): its dialog closes, and its
   *  calls open no other. */
  function end(rec) {
    const frame = stateOf(rec);
    frame.page.abort();
    frame.page = new AbortController();
  }

  return { call, end };
}
