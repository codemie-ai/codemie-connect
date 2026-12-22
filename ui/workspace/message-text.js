// The full text of the Outlook messages the reading pane shows. Sync keeps only Microsoft's
// preview (at most 255 characters); native reads a message's own text once and keeps it
// (`message_text`, read-only), so this asks for it per message as it is shown and keeps the answer
// for the session. Until it arrives the preview shows, with a note. The answer also carries the
// message's short HTML, which the bubble draws in a frame (mail-frame.js) instead of the text.
import { messageText } from './selectors.js';

/** The key of one message's text: a changed message (another revision) is asked for again. */
export const textKey = m => `${m.id}|${m.revision || ''}`;

/** Whether the reader asks for `m`'s full text: an Outlook message still in Microsoft 365. */
export const wantsFullText = m => m?.kind === 'message' && m.data?.channel === 'mail' && !!m.data.providerId
  && !m.data.unavailable && !m.data.deleted;

/**
 * What a message's bubble shows: the full text once it arrived, else the preview, with `note`
 * `loading` (asked for, or about to be), `failed` (the preview is all there is) or ''; and its
 * short HTML (`html`, drawn in a frame by mail-frame.js) when native had one and it could be
 * drawn, else ''.
 */
export function bubbleText(m, texts = {}) {
  const preview = messageText(m.data);
  if (!wantsFullText(m)) return { text: preview, note: '', html: '' };
  const entry = texts[textKey(m)];
  if (entry?.state === 'ready') return { text: entry.text, note: '', html: (!entry.htmlFailed && entry.html) || '' };
  if (entry?.state === 'none') return { text: preview, note: '', html: '' };
  return { text: preview, note: entry?.state === 'failed' ? 'failed' : 'loading', html: '' };
}

/** The short HTML of the message whose text key is `key`, while its frame may draw it. */
export const frameHtml = (texts, key) => {
  const entry = texts[key];
  return entry?.state === 'ready' && !entry.htmlFailed && typeof entry.html === 'string' ? entry.html : '';
};

/**
 * Asks native for the full texts the reader shows, `atOnce` at a time, writing each answer into
 * `texts` (`{state: 'loading' | 'ready' | 'none' | 'failed', text?}` by {@link textKey}) and
 * calling `render(key)` with each answer's key. A text is asked for once per session.
 */
export function createMessageTexts({ texts, query, render, atOnce = 3 }) {
  const queue = [];
  let running = 0;
  function pump() {
    while (running < atOnce && queue.length) {
      const m = queue.shift();
      const key = textKey(m);
      running += 1;
      query('message_text', { sourceId: m.id })
        .then(answer => {
          const text = typeof answer?.text === 'string' ? answer.text : '';
          const html = typeof answer?.html === 'string' && answer.html.trim() ? answer.html : '';
          texts[key] = text.trim() ? { state: 'ready', text, html } : { state: 'none' };
        }, () => { texts[key] = { state: 'failed' }; })
        .finally(() => {
          running -= 1;
          render(key);
          pump();
        });
    }
  }
  return {
    /**
     * Asks for the full text of each of `messages` not asked for yet. `first`: they go ahead of
     * those still waiting (the message being read before the list's rows read ahead).
     */
    want(messages, { first = false } = {}) {
      const ahead = [];
      for (const m of messages) {
        if (!wantsFullText(m)) continue;
        const key = textKey(m);
        if (texts[key]) {
          // Still waiting: a message being read moves to the front.
          const at = first ? queue.findIndex(x => textKey(x) === key) : -1;
          if (at >= 0) ahead.push(...queue.splice(at, 1));
          continue;
        }
        texts[key] = { state: 'loading' };
        (first ? ahead : queue).push(m);
      }
      queue.unshift(...ahead);
      pump();
    },
  };
}
