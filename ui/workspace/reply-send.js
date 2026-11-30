// The one way a reply is sent (default view parity design § 7). In Default, and whenever Default
// was chosen while the send ran (reply-gate.js), only "Send reply" in Review & send confirms it.
// Otherwise Compact's route: Teams is confirmed in the same click, Outlook after a short confirm.

/**
 * `save(m, body)` saves the text; `review(result, m)` opens Review & send; `confirmMail(result, m,
 * { onSend })` the short Outlook confirm, whose Send calls `onSend()`: 'sent', or 'review' when the
 * confirm must close and `review` open instead. `afterSent(m, body)` is Compact's only, and
 * `status(m, value, err)` tells the reply's status (`err`: the failure it words). Nothing here is
 * retried, and a failure keeps the text.
 */
export function createReplySender({ gate, save, mutate, review, confirmMail, afterSent, status }) {
  /** Sends `body` as the reply to `m`. `started` is the gate's start made at the user's click. */
  async function send(m, body, started = gate.start()) {
    const chat = m.data.channel === 'chat';
    const failed = err => status(m, { text: err?.message || String(err), tone: 'error' }, err);
    try {
      await save(m, body);
      const sending = chat && !started.mustReview();
      if (sending) status(m, 'Sending…');
      const result = await mutate('action_prepare', { kind: chat ? 'chat_reply' : 'mail_reply', sourceId: m.id, body });
      // Checks and queues in one step, with no await between; null: this send needs review.
      const confirm = () => (started.mustReview() ? null : mutate('action_confirm', { actionId: result.actionId, nonce: result.nonce }));
      const toReview = () => {
        if (sending) status(m, '');
        return review(result, m);
      };
      if (started.mustReview()) return toReview();
      if (!chat) return confirmMail(result, m, { onSend: onceSent(confirm, () => afterSent(m, body)) });
      const confirming = confirm();
      if (!confirming) return toReview();
      await confirming;
    } catch (err) {
      return failed(err);
    }
    return afterSent(m, body);
  }

  return { send };
}

/** The Outlook confirm's `onSend`: clicks while one runs, and after it was sent, share it. A
 *  failed confirm ends it, and a new click checks the gate again. */
function onceSent(confirm, afterSent) {
  let sent = null;
  return async () => {
    if (!sent) {
      const confirming = confirm();
      if (!confirming) return 'review';
      sent = confirming.then(afterSent, err => {
        sent = null;
        throw err;
      });
    }
    await sent;
    return 'sent';
  };
}
