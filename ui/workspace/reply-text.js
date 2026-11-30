// The text in the reply box (default view parity design § 7): the one queue its saves go through,
// and what stays unsaved. Default saves only on a click, so its text is kept in the window for
// its conversation, and Compact's autosave leaves that text alone until it is edited there.
// No DOM; app.js passes what the box holds.

/** The same words, whatever their line-break style (a form sends CRLF, the box holds LF) or edge
 *  whitespace (a re-drawn <textarea> drops a leading line break). */
export const sameText = (a, b) => a.replace(/\r\n?/g, '\n').trim() === b.replace(/\r\n?/g, '\n').trim();

/**
 * Every change of a saved reply, one at a time and in order. `saved(m)` is the reply saved for
 * the conversation of `m`, `write(m, text)` saves it (none when empty), `refresh()` reads the
 * snapshot again and `remove(id)` deletes one record. Each returned promise fails with its step;
 * the queue goes on.
 */
export function createReplyQueue({ saved, write, refresh, remove }) {
  let last = Promise.resolve();
  const run = step => {
    const done = last.then(step);
    last = done.catch(() => {});
    return done;
  };
  return {
    run,
    /** Settles once everything queued so far has run. */
    idle: () => last,
    /** Saves `text`; text already saved is not saved again unless `again`. */
    save: (m, text, { again = false } = {}) => run(() => (!again && (saved(m)?.data.text || '') === text ? undefined : write(m, text))),
    /**
     * Deletes the reply saved for `m` if it is still `sent`. The snapshot in hand can be older
     * than the save before this step (its own read may have failed), so it is read again here:
     * that read is asked once every earlier step was answered, and the store only ever replaces
     * it with a later one. Saved replies are written only in this queue, so none can change
     * between the comparison and the delete, also when the delete is sent again after
     * `stale_view`. When the read fails, nothing is deleted.
     */
    clearSent: (m, sent) => run(async () => {
      await refresh();
      const reply = saved(m);
      if (reply && sameText(reply.data.text, sent)) await remove(reply.id);
    }),
  };
}

/**
 * Text not saved yet. `carry` holds it by conversation (the box's draft key) while its box is off
 * screen; `isDefault()` says whether Default applies (requested, saved or still on screen).
 */
export function createReplyText({ carry, isDefault }) {
  // Text that came from Default, or was typed while it applied, by conversation.
  const fromDefault = {};
  return {
    /** The user changed the box. In Compact that makes its text ordinary again. */
    edited(key, text) {
      if (isDefault()) fromDefault[key] = text;
      else delete fromDefault[key];
    },
    /** Keeps the box's unsaved text; a box without any has nothing to keep. From a Default box
     *  (`drawnDefault`), Claude's untouched draft (`claude`) is left to its record, so it can't
     *  hide a newer one. */
    keep({ key, text, saved, claude }, drawnDefault) {
      if (text === saved || (drawnDefault && text === claude)) {
        delete carry[key];
        return;
      }
      carry[key] = text;
      if (drawnDefault) fromDefault[key] = text;
    },
    /** Whether the app may save this text by itself, as Compact does. */
    mayAutosave: (key, text) => !isDefault() && fromDefault[key] !== text,
    /** `text` was saved; newer text kept since stays. */
    saved(key, text) {
      if (carry[key] === text) delete carry[key];
    },
  };
}
