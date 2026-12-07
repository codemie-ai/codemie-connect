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
/** Whether a key event carries the platform's shortcut modifier. */
export const hasMod = (ev) => (IS_WINDOWS ? ev.ctrlKey : ev.metaKey);
