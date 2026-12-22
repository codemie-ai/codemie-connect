// The window's side of `ctx.codemie` (docs: src-tauri/src/plugins/services/codemie/mod.rs).
//
// A frame's call goes to Rust with the frame's own id. Rust answers `{value}`, for the frame, or
// `{confirm: {token, kind, facts}}`: a dialog of Connect's own to show first. The user's choice
// goes back with the token, and that may lead to a next dialog. Tokens, facts and dialogs stay
// here; the frame hears the value or a failure (`{code, message}`).
//
// `createCodemieDialogs` draws the dialogs: Rust's facts as text, the focus on Cancel, the button
// off for a moment. No DOM access at import.
import { escapeHtml } from '../workspace/store.js';
import { icon } from '../workspace/icons.js';

/** The most calls of one frame at once. */
export const MAX_CALLS = 32;
/** After the user's no, a frame's next question within this time is a no without a dialog, so a
 *  page can't ask until they give in. */
const AGAIN_MS = 2000;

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

  /** Runs `op` for the frame `rec`; `onScreen` is what the window itself sees. */
  async function call(rec, op, args, onScreen) {
    const frame = stateOf(rec);
    if (frame.calls >= MAX_CALLS) throw failure('limit', 'Too many CodeMie calls at once.');
    frame.calls++;
    const { signal } = frame.page;
    try {
      await start();
      let reply = await send('frame_codemie', { id: rec.id, op, args, onScreen });
      if (reply?.confirm && now() - frame.cancelledAt < AGAIN_MS) return await refuse(rec.id, reply);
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

  /** Says no to a dialog nobody will see, and to those that follow it. */
  async function refuse(id, reply) {
    while (reply?.confirm) reply = await no(id, reply.confirm.token);
    throw failure('cancelled', 'Cancelled');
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

/** Characters nobody sees, or that turn the text around: control, format (zero-width, direction,
 *  tags), separators and lone surrogates. A picture's variation selector is left alone. */
const HIDDEN = /(?![\ufe0e\ufe0f])[\p{Cc}\p{Cf}\p{Cs}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}]/gu;

/** A fact as the text of a dialog: hidden characters as `\u{…}`, and nothing of it is HTML. */
export const shown = fact => escapeHtml(String(fact ?? '').replace(HIDDEN, c => `\\u{${c.codePointAt(0).toString(16)}}`));

const line = html => `<p class="ws-modal-text">${html}</p>`;

/** Each dialog: what it says (`openModal`'s options), and what its button gives (`choose`,
 *  `true` when left out). */
const DIALOGS = {
  sign_in: ({ plugin, address }, peek) => ({
    title: 'Sign in to CodeMie',
    submit: 'Open browser',
    body: `${line(`${shown(plugin)} asks to use your CodeMie account. You sign in in your browser. Connect keeps the sign-in, and no plugin sees it.`)}
      <label class="ws-field"><span class="ws-field-label">CodeMie address</span><input class="ws-input" name="address" type="text" inputmode="url" required maxlength="300" autocomplete="off" autocapitalize="off" spellcheck="false" placeholder="https://" value="${shown(address)}"></label>`,
    // Rust says what is wrong with an address while it can still be corrected.
    choose: async form => (await peek({ address: String(form.get('address') || '').trim() })).value,
  }),
  sign_in_wait: ({ server }, peek) => ({
    title: 'Waiting for your browser',
    submit: '',
    body: line(`Sign in to <strong>${shown(server)}</strong> in the browser page that just opened. Connect goes on by itself.`),
    next: () => peek({ wait: true }),
  }),
  identity: ({ name, email, server, other }) => ({
    title: 'Is this you?',
    submit: 'Continue',
    cancel: 'Not me',
    body: `${line(`Continue as <strong>${shown(name)}</strong>${email ? ` (${shown(email)})` : ''} on <strong>${shown(server)}</strong>?`)}
      ${other ? `<p class="ws-inline-note ws-warning">${icon('alert')}<span>This is not the account you used in Connect last time. Go on only if you just signed in with it yourself.</span></p>` : ''}`,
  }),
  sign_out: ({ name, server }) => ({
    title: 'Sign out of CodeMie?',
    submit: 'Sign out',
    variant: 'danger',
    body: line(`Connect forgets the sign-in of <strong>${shown(name)}</strong> on <strong>${shown(server)}</strong>, for every plugin that uses CodeMie.`),
  }),
};

/** Connect's own dialogs for CodeMie. `openModal` is the window's; `canAsk()` is false while it
 *  can't show one, and the answer is then no. */
export function createCodemieDialogs({ openModal, canAsk = () => true }) {
  function open(kind, facts, { peek, signal }) {
    const make = Object.hasOwn(DIALOGS, kind) ? DIALOGS[kind] : null;
    if (!make) return Promise.reject(failure('server', 'This version of Connect can’t show what CodeMie asks.'));
    if (!canAsk()) return Promise.resolve(null);
    return new Promise((resolve, reject) => {
      const { choose = async () => true, next, ...says } = make(facts || {}, peek);
      const close = () => dialog.close();
      const dialog = openModal({
        size: 'sm', cancel: 'Cancel', ...says,
        initialFocus: 'cancel', guard: true,
        // Settled first, so the close that follows is no cancel.
        onSubmit: async form => { resolve(await choose(form)); },
        onClose: () => {
          signal?.removeEventListener('abort', close);
          resolve(null);
        },
      });
      signal?.addEventListener('abort', close);
      // It goes on by itself, unless the user closed it before.
      next?.().then(resolve, reject).finally(close);
    });
  }
  return { open };
}
