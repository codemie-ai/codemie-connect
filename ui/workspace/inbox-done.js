// Done on Inbox messages: one row (and its thread) or many in one write, each with its own Undo.
// Native acknowledges the Critical incidents Done closes, so the window sends no acknowledge.

/** Marks `ids` done through `mutate` and toasts with an Undo that restores only what this call
 *  changed: one id is `inbox_decision`, more are one `inbox_bulk_decision`. */
export async function markDone({ mutate, toast }, ids) {
  if (ids.length === 1) {
    const [id] = ids;
    await mutate('inbox_decision', { id, action: 'archive' });
    return toast('Marked done.', 'success', { label: 'Undo', run: () => mutate('inbox_decision', { id, action: 'restore' }) });
  }
  const r = await mutate('inbox_bulk_decision', { ids, action: 'archive' });
  if (!r.changed.length) return toast('Nothing to mark done.', 'info');
  return toast(`Marked ${r.changed.length} done.`, 'success', { label: 'Undo', run: () => mutate('inbox_bulk_decision', { ids: r.changed, action: 'restore' }) });
}
