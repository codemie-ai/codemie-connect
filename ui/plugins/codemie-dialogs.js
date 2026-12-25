// Connect's own dialogs for `ctx.codemie`, drawn from the facts Rust gives (codemie.js has the way
// there and back). They are the last thing between somebody else's text and the user's account and
// computer: they say what will happen, to what and where, and whatever others wrote stands apart
// from Connect's words (codemie-text.js). The skills' dialogs are in codemie-skill-dialogs.js. No
// DOM access at import.
import { button, checkbox, COMMIT_GUARD_MS } from '../workspace/ui.js';
import { isWhole } from './codemie-facts.js';
import { SKILL_DIALOGS } from './codemie-skill-dialogs.js';
import { shown, named, brief, count, showText, placeOf, written, line, warning, unreadable, failure, stir, back } from './codemie-text.js';

/** What a yes to all tools covers beside the assistant's own: nothing asks about these when a message
 *  is sent. */
const BROUGHT = 'skills, data sources, files, web search, code and making pictures';

const theChat = name => (name === null ? 'a chat without a name' : `the chat ${brief(name)}`);

/** Why later tools of the same answer may run unasked (`later`), when they may. */
const LATER = {
  before: 'Later tools of this answer may run without asking: they follow the setting its message was sent with, not the stricter one you chose since.',
  elsewhere: 'Connect doesn’t know which setting the message was sent with, so later tools of this answer may run without asking.',
};

/** The calls that wait for a yes. No box is ticked at first: a yes to a call takes a hand on that
 *  call, whose box stands under its arguments, and not only on the button. */
function tools({ plugin, chat, assistant, calls, whole, later }, peek) {
  const one = calls.length === 1;
  /** The places in `calls` of those with a tick. */
  const ticked = new Set();
  const never = c => c.tooLong || c.missing;
  const given = i => `what ${one ? 'this call' : `call ${i + 1}`} was given`;
  const call = (c, i) => `<li class="ws-cm-call">
    <h3>${one ? '' : `Call ${i + 1}: `}${named(c.tool)}</h3>
    ${c.helper === null ? '' : `<p class="ws-cm-small">asked for by ${c.helper.trim() ? `the helper ${brief(c.helper)}` : 'a helper that CodeMie doesn’t name'}</p>`}
    ${c.label ? '<p class="ws-cm-small">CodeMie doesn’t say the tool’s exact name. Another tool may be shown with the same one.</p>' : ''}
    ${c.script ? warning('This script can use the assistant’s other tools without asking you.') : ''}
    <div class="ws-cm-given" data-part="given-${i}">${c.missing ? '' : `<div class="ws-cm-text ws-cm-whole">${written(c.input)}</div>`}
      ${c.cut && !never(c) ? `<p class="ws-cm-more"><span role="status">This isn’t all of it.</span>${button('Show all of it', { size: 'sm', attrs: { 'data-open': i, 'aria-label': `Show all of it: ${given(i)}` } })}</p>` : ''}</div>
    ${c.tooLong ? warning('This is more than Connect can show, so it can’t be allowed.') : ''}
    ${c.missing ? warning('CodeMie doesn’t say what this call was given, so it can’t be allowed.') : ''}
    ${checkbox({ label: one ? 'Allow this call' : `Allow call ${i + 1}`, attrs: { 'data-call': i, disabled: never(c) || c.cut } })}
  </li>`;
  return {
    title: one ? 'Let this tool run?' : 'Let these tools run?',
    size: 'lg',
    submit: `Allow 0 of ${calls.length}`,
    cancel: 'Not now',
    footerExtra: button('Refuse all', { attrs: { 'data-refuse': true } }),
    body: `<p class="ws-sr" role="status" data-part="status"></p>
      ${line(`${brief(assistant)} wants to use ${one ? 'a tool' : count(calls.length, 'tool')} in ${theChat(chat)}. ${brief(plugin)} asks for your answer.`)}
      ${line(`CodeMie doesn’t say where ${one ? 'this tool comes' : 'these tools come'} from.${one ? '' : ' Calls without a tick are refused when you allow others, and the assistant goes on without them.'}`)}
      ${later ? line(LATER[later]) : ''}
      <ol class="ws-cm-calls">${calls.map(call).join('')}</ol>
      ${whole ? `<div class="ws-cm-all"><p class="ws-cm-small" id="ws-cm-whole-hint">The box below is only for this assistant, and only for messages you send with this plugin. It covers later messages too, with all they bring along: ${BROUGHT}. It holds, whatever the tools are given, until you change it, clear the chat or sign out. Connect still asks before a script that can use other tools, but only in this answer.</p>
        ${checkbox({ label: 'Let all tools run in this chat', attrs: { 'data-whole': true, 'aria-describedby': 'ws-cm-whole-hint', disabled: true } })}
        <p class="ws-cm-small" data-part="whole-why">${calls.some(never) ? 'Not possible here: one of the calls can’t be allowed.' : 'Tick every call first.'}</p></div>` : ''}
      <ul class="ws-cm-notes"><li>CodeMie runs calls it takes for safe in any case, also after a no.</li>
        <li>If you choose Not now, the calls go on waiting.</li></ul>`,
    start(dialog, answer) {
      const find = selector => dialog.querySelector(selector);
      const main = find('[type=submit]');
      const forAll = find('[data-whole]');
      const update = () => {
        const every = ticked.size === calls.length;
        if (forAll) {
          forAll.disabled = !every;
          if (!every) forAll.checked = false;
          // It keeps its place: a dialog scrolled to its end would get shorter, and move under the pointer.
          find('[data-part="whole-why"]').style.visibility = every ? 'hidden' : '';
        }
        main.textContent = `Allow ${ticked.size} of ${calls.length}${forAll?.checked ? ' and all later ones' : ''}`;
        main.disabled = !ticked.size;
      };
      const openWhole = async (el, i) => {
        const box = find(`[data-part="given-${i}"]`);
        el.disabled = true;
        try {
          const text = (await peek({ call: calls[i].call })).value?.input;
          if (typeof text !== 'string') throw unreadable();
          showText(box, { text }, {
            label: given(i),
            asked: el,
            // Only now all of it is there, and in sight of somebody who waited for it.
            end: () => {
              find(`[data-call="${i}"]`).disabled = false;
              find('[data-part="status"]').textContent = `You can allow call ${i + 1} now`;
            },
          });
        } catch (e) {
          const place = placeOf(box, el);
          box.querySelector('[role=status]').innerHTML = failure(e);
          place();
          el.disabled = false;
          back(el);
          stir(box);
        }
      };
      // The keyboard's clicks have no `detail`: they go to what has the focus, wherever it moves.
      // Taking a tick away is no yes. A click on the box itself comes when the box has changed already.
      dialog.addEventListener('click', ev => {
        const box = ev.target.closest('.ws-check')?.querySelector('input');
        if (box && ev.detail > 0 && early(dialog) && (ev.target === box ? box.checked : !box.checked)) ev.preventDefault();
      }, true);
      dialog.addEventListener('change', ({ target }) => {
        const i = target.dataset.call;
        if (i !== undefined) ticked[target.checked ? 'add' : 'delete'](Number(i));
        update();
      });
      for (const el of dialog.querySelectorAll('[data-open]')) el.onclick = () => openWhole(el, Number(el.dataset.open));
      find('[data-refuse]').onclick = () => answer({ allow: [] });
      update();
      return async () => {
        if (!ticked.size) throw new Error('Tick what may run.');
        return { allow: calls.filter((_, i) => ticked.has(i)).map(c => c.call), ...(forAll?.checked ? { whole: true } : {}) };
      };
    },
  };
}

/** `chat_clear` and `chat_delete`: both delete what is there at the yes, not what was there before. */
const gone = (what, more) => ({ plugin, name, turns }) => ({
  title: `${what} this chat?`,
  submit: `${what} chat`,
  variant: 'danger',
  body: `${line(`${brief(plugin)} asks to delete all messages of ${theChat(name)}${more}, in CodeMie too.`)}
    ${line(turns === 1 ? 'There is 1 question with its answer just now. Newer ones go too.' : turns ? `There are ${count(turns, 'question')} with their answers just now. Newer ones go too.` : 'There are no messages just now. Newer ones go too.')}
    ${what === 'Clear' ? line('Clearing also takes back each yes you gave for tools in this chat.') : ''}
    ${line('You can’t undo this.')}`,
});

/** In each dialog what a yes does, for how long, and what is dangerous stands before what others wrote
 *  at any length: the calls, lists, texts. A yes can be given before anybody scrolls down there.
 *  Only what a box of its own means stands right above that box, so both are in sight together.
 *
 *  Each dialog: what it says (`openModal`'s options), what its button gives (`choose`, `true` when
 *  left out), `next` for one that goes on by itself, and `start(dialog, answer)` for one that
 *  changes while it is open: it gives `choose`, and `answer(choice)` is for a second button. */
const DIALOGS = {
  sign_in: ({ plugin, address }, peek) => ({
    title: 'Sign in to CodeMie',
    submit: 'Open browser',
    body: `${line(`${brief(plugin)} asks to use your CodeMie account. You sign in in your browser. Connect keeps the sign-in, and no plugin sees it.`)}
      <label class="ws-field"><span class="ws-field-label">CodeMie address</span><input class="ws-input" name="address" type="text" inputmode="url" required maxlength="300" autocomplete="off" autocapitalize="off" spellcheck="false" placeholder="https://" value="${shown(address)}"></label>`,
    // Rust says what is wrong with an address while it can still be corrected.
    choose: async form => (await peek({ address: String(form.get('address') || '').trim() })).value,
  }),
  sign_in_wait: ({ server }, peek) => ({
    title: 'Waiting for your browser',
    submit: '',
    body: line(`Sign in to ${named(server)} in the browser page that just opened. Connect goes on by itself.`),
    next: () => peek({ wait: true }),
  }),
  identity: ({ name, email, server, other }) => ({
    title: 'Is this you?',
    submit: 'Continue',
    cancel: 'Not me',
    body: `${other ? warning('This is not the account you used in Connect last time. Go on only if you just signed in with it yourself.') : ''}
      ${line(`Continue as ${brief(name)}${email ? ` (${brief(email)})` : ''} on ${named(server)}?`)}`,
  }),
  sign_out: ({ name, server }) => ({
    title: 'Sign out of CodeMie?',
    submit: 'Sign out',
    variant: 'danger',
    body: line(`Connect forgets the sign-in of ${brief(name)} on ${named(server)}, for every plugin that uses CodeMie.`),
  }),

  tools,
  policy: ({ plugin, chat, assistant, policy, now }) => ({
    title: policy === 'auto' ? 'Let all tools run without asking?' : 'Ask about fewer tools?',
    size: 'md',
    submit: policy === 'auto' ? 'Let all tools run' : 'Ask about fewer',
    body: `${line(`${brief(plugin)} asks for this in ${theChat(chat)}, for the assistant ${brief(assistant)}.`)}
      ${policy === 'auto' ? `${warning('Every tool of this assistant then runs in this chat without asking you, also one that changes, sends or deletes something.')}
      ${line(`The same goes for what later messages bring along: ${BROUGHT}.`)}`
    : line('Tools that CodeMie takes for safe then run without asking you. The others still wait for your yes, as far as CodeMie can make them wait.')}
      ${line(now === 'ask' ? 'Now every tool waits for your yes, as far as CodeMie can make it wait.' : 'Now tools that CodeMie doesn’t take for safe wait for your yes, as far as CodeMie can make them wait.')}
      ${line(`It holds for later messages too, but only for messages you send with ${brief(plugin)}, until you change it, clear the chat or sign out.`)}`,
  }),
  chat_clear: gone('Clear', ''),
  chat_delete: gone('Delete', ', and the chat itself'),
  chat_share: ({ plugin, name, server }) => ({
    title: 'Make a link to this chat?',
    submit: 'Make link',
    body: `${line(`${brief(plugin)} asks for a link. Whoever has the link and an account on ${named(server)} can read ${theChat(name)}, with every message that is added later.`)}
      ${line('Connect can’t take the link back.')}`,
  }),
  ...SKILL_DIALOGS,
};

const cantShow = () => Promise.reject(Object.assign(new Error('This version of Connect can’t show what CodeMie asks.'), { code: 'server' }));

/** For a moment after a dialog opened, came back into sight or was pressed too soon, or something in it
 *  came or moved, a click may be meant for what stood there before: what says yes takes none, and
 *  looks off as long (`data-still`). When that is: `openModal`. */
const early = dialog => performance.now() - dialog.armedAt < COMMIT_GUARD_MS;
function lookOffWhileEarly(dialog) {
  const { arm } = dialog;
  let timer;
  const look = () => {
    if (dialog.open && early(dialog)) timer = setTimeout(look, 50);
    else delete dialog.dataset.still;
  };
  dialog.arm = () => {
    arm();
    dialog.dataset.still = '';
    clearTimeout(timer);
    look();
  };
  dialog.arm();
}

/** `openModal` is the window's; `canAsk()` is false while it can't show a dialog, and the answer
 *  is then no. */
export function createCodemieDialogs({ openModal, canAsk = () => true }) {
  function open(kind, facts, { peek, signal }) {
    if (!Object.hasOwn(DIALOGS, kind) || !isWhole(kind, facts)) return cantShow();
    if (!canAsk()) return Promise.resolve(null);
    return new Promise((resolve, reject) => {
      let { choose = async () => true, next, start, ...says } = DIALOGS[kind](facts || {}, peek);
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
      lookOffWhileEarly(dialog);
      if (start) {
        // “Refuse all”: a no is never held back.
        choose = start(dialog, choice => {
          resolve(choice);
          close();
        });
        // Enter in a field or on a box would press the main button.
        dialog.addEventListener('keydown', e => { if (e.key === 'Enter' && e.target.matches('input')) e.preventDefault(); });
      }
      // It goes on by itself, unless the user closed it before.
      next?.().then(resolve, reject).finally(close);
    });
  }
  return { open };
}
