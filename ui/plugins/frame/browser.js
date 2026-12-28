// WebView2 is a browser underneath: its own keys and its menu would reload Connect or print the page,
// and a file dropped where nothing takes it would open there. Connect's window and every plugin's
// frame keep them quiet, each for itself: a key goes to the page that has the keyboard.
export const IS_WINDOWS = /^Win/i.test(globalThis.navigator?.platform || '');

/** Whether WebView2 would do something with a key that Connect has no use for: reload (F5, Ctrl+R),
 *  print, downloads, save, view source or caret browsing. Find in page (Ctrl+F) isn't one. */
export const isBrowserKey = ev => ev.key === 'F5' || ev.key === 'F7'
  || (!!ev.ctrlKey && !ev.altKey && ['r', 'p', 'j', 's', 'u'].includes(keyLetter(ev)));

/** Whether WebView2 would open its find bar with a key, over the whole window. */
export const isFindKey = ev => ev.key === 'F3'
  || (!!ev.ctrlKey && !ev.altKey && ['f', 'g'].includes(keyLetter(ev)));

/** The letter of a shortcut's key. On Windows by its key code, as Windows itself reads one: with a
 *  Cyrillic or Greek layout Ctrl+R comes with the key "к" or "ρ", and still reloads. */
export const keyLetter = (ev, windows = IS_WINDOWS) => (windows && ev.keyCode >= 65 && ev.keyCode <= 90
  ? String.fromCharCode(ev.keyCode) : String(ev.key)).toLowerCase();

/** Keeps WebView2's keys, menu and drops away from the page in `win`. The keys first of all, before
 *  a listener of the page's can end the event; the page still hears each. `find: true` leaves it
 *  the find bar, as Connect's own window does; a plugin's page has a search of its own, or none. */
export function quietBrowser(win, { find = false } = {}) {
  win.addEventListener('keydown', ev => {
    if (isBrowserKey(ev) || (!find && isFindKey(ev))) ev.preventDefault();
  }, true);
  // Its menu stays where it cuts, copies or pastes, or copies a link.
  win.addEventListener('contextmenu', ev => {
    const selection = win.getSelection();
    if (ev.target.closest?.('input,textarea,[contenteditable],a[href]')) return;
    if (!selection.isCollapsed && selection.containsNode(ev.target, true)) return;
    ev.preventDefault();
  });
  for (const name of ['dragover', 'drop']) {
    win.addEventListener(name, ev => {
      if (ev.defaultPrevented || !ev.dataTransfer?.types?.includes('Files')) return;
      ev.preventDefault();
      ev.dataTransfer.dropEffect = 'none';
    });
  }
}
