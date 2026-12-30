// WebView2 is a browser underneath: its own keys and its menu would reload Connect or print the page,
// and a file dropped where nothing takes it would open there. Connect's window and a plugin's frame each
// keep them quiet for themselves, since a key goes to the page that has the keyboard. It stands here
// because a frame gets files from this folder only.

const nav = typeof navigator === 'undefined' ? {} : navigator;
export const IS_WINDOWS = /^Win/i.test(nav.platform || '');

/** Whether WebView2 would do something with a key that Connect has no use for: reload (F5, Ctrl+R),
 *  print, downloads, save, view source or caret browsing. Find in page (Ctrl+F) stays. */
export const isBrowserKey = ev => ev.key === 'F5' || ev.key === 'F7'
  || (!!ev.ctrlKey && !ev.altKey && ['r', 'p', 'j', 's', 'u'].includes(keyLetter(ev)));
/** The letter of a shortcut's key. On Windows by its key code, as Windows itself reads one: with a
 *  Cyrillic or Greek layout Ctrl+R comes with the key "к" or "ρ", and still reloads. */
export const keyLetter = (ev, windows = IS_WINDOWS) => (windows && ev.keyCode >= 65 && ev.keyCode <= 90
  ? String.fromCharCode(ev.keyCode) : String(ev.key)).toLowerCase();

/** Keeps them quiet in `win`. `first`: before the page's own listeners, one of which could end the event. */
export function quietBrowser(win, { first = false } = {}) {
  win.document.addEventListener('keydown', ev => { if (isBrowserKey(ev)) ev.preventDefault(); }, first);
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
