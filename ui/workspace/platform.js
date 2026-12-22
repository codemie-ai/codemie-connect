// The desktop the window runs on, for the few words and keys that differ.
const nav = typeof navigator === 'undefined' ? {} : navigator;
export const IS_WINDOWS = /^Win/i.test(nav.platform || '');
/** What the platform calls its file manager. */
export const FILE_MANAGER = IS_WINDOWS ? 'File Explorer' : 'Finder';
/** The computer Connect runs on, as a sentence names it: "this Mac" or "this PC". */
export const THIS_COMPUTER = IS_WINDOWS ? 'this PC' : 'this Mac';
/** Where Connect (and apps like Ollama) keep running with no window: the menu bar, or the tray. */
export const MENU_BAR = IS_WINDOWS ? 'system tray' : 'menu bar';
/** The operating system, by name. */
export const OS_NAME = IS_WINDOWS ? 'Windows' : 'macOS';
/** The shortcut modifier as a label: "⌘" or "Ctrl+". */
export const MOD = IS_WINDOWS ? 'Ctrl+' : '⌘';
/** ⌘ then ⇧ ("⌘⇧") as the Settings menu shortcut reads it. */
export const MOD_THEN_SHIFT = IS_WINDOWS ? 'Ctrl+Shift+' : '⌘⇧';
export const MOD_SHIFT = IS_WINDOWS ? 'Ctrl+Shift+' : '⇧⌘';
/** Alt with a click, as a hint names it: "⌥-click" or "Alt+click". */
export const ALT_CLICK = IS_WINDOWS ? 'Alt+click' : '⌥-click';
/** The key that shows and hides the terminal. */
export const TERMINAL_KEY = IS_WINDOWS ? 'Ctrl+`' : '⌃`';
/** A path in the home folder, as a person can paste it: "~/.codemie" or "%USERPROFILE%\.codemie". */
export const homePath = path => (IS_WINDOWS ? `%USERPROFILE%\\${path.replaceAll('/', '\\')}` : `~/${path}`);
/** Whether a key event carries the platform's shortcut modifier. */
export const hasMod = (ev) => (IS_WINDOWS ? ev.ctrlKey : ev.metaKey);
/** Whether WebView2 would do something with a key that Connect has no use for: reload (F5, Ctrl+R),
 *  print, downloads, save, view source or caret browsing. Find in page (Ctrl+F) stays. */
export const isBrowserKey = ev => ev.key === 'F5' || ev.key === 'F7'
  || (!!ev.ctrlKey && !ev.altKey && ['r', 'p', 'j', 's', 'u'].includes(keyLetter(ev)));
/** The letter of a shortcut's key. On Windows by its key code, as Windows itself reads one: with a
 *  Cyrillic or Greek layout Ctrl+R comes with the key "к" or "ρ", and still reloads. */
export const keyLetter = (ev, windows = IS_WINDOWS) => (windows && ev.keyCode >= 65 && ev.keyCode <= 90
  ? String.fromCharCode(ev.keyCode) : String(ev.key)).toLowerCase();
