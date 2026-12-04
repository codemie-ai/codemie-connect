// Whether a reply must go through Review & send (default view parity design § 7, "Guard"): always
// in Default. The saved view alone can't say: a view just chosen is in the snapshot only once its
// write has been read back. So what was requested counts too, and a send remembers a Default
// chosen while it ran, even briefly. No DOM and no writes.

/** `saved()` is the view of the settings now (`viewOf`). */
export function createReplyGate({ saved }) {
  let requested = null; // the newest request still being saved: { token, view }
  let lastToken = 0;
  let seen = null; // the last snapshot's view
  let chosen = 0; // how many times Default was chosen: requested, or a snapshot changed to it
  const isDefault = () => saved() === 'default' || requested?.view === 'default';
  return {
    /** A view was chosen; called before its `settings_update` is queued. */
    request(view) {
      requested = { token: ++lastToken, view };
      if (view === 'default') chosen++;
      return lastToken;
    },
    /** That save worked or failed. Only the newest request's token clears it. */
    settle(token) {
      if (requested?.token === token) requested = null;
    },
    /** A snapshot's view; called for every snapshot shown, drawn or not (store.js `onSnapshot`). */
    observe(view) {
      if (view === 'default' && seen !== 'default') chosen++;
      seen = view;
    },
    isDefault,
    /** A send starts. `mustReview()`: once true for it, always true. `reviewed` (a send from
     *  Default's own form) makes it true whatever the view is; false never turns a review off. */
    start(reviewed = false) {
      const before = chosen;
      let review = reviewed || isDefault();
      return {
        mustReview() {
          review ||= isDefault() || chosen !== before;
          return review;
        },
      };
    },
  };
}

/**
 * Changes the view: `flush()` saves a reply still being typed, the gate knows the view before its
 * write is queued, `apply(view)` shows it at once and `save(view)` writes it. A failed save (also
 * one native made whose read failed) puts back `saved()`, draws it and rejects; a later read
 * brings the view native has.
 */
export function createViewChange({ gate, flush, apply, save, saved, redraw }) {
  return async view => {
    flush();
    const token = gate.request(view);
    try {
      apply(view);
      return await save(view);
    } catch (err) {
      gate.settle(token);
      apply(saved());
      await redraw();
      throw err;
    } finally {
      gate.settle(token);
    }
  };
}
