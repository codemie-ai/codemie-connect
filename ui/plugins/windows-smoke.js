// The marketplace smoke on Windows (market-smoke.js, scripts/plugin-pages-windows.ps1): pictures of
// what is on screen, and whether WebView2 leaves its own keys and menu alone while a plugin's page
// has the keyboard. The plugin made for it (ui/test/fixtures/plugins/showcase/) says which keys it
// heard and whether somebody had stopped them.

const PLUGIN = 'showcase';
/** Real keys, as Windows sends them (System.Windows.Forms.SendKeys), and what the page calls them. */
const KEYS = [
  ['{F5}', 'F5'], ['^r', 'Ctrl+r'], ['^p', 'Ctrl+p'], ['^s', 'Ctrl+s'], ['^j', 'Ctrl+j'], ['^u', 'Ctrl+u'], ['{F7}', 'F7'], ['^f', 'Ctrl+f'], ['{F3}', 'F3'],
  // Nobody stops these. The page must keep its size all the same. (F12 is left out: a debug build,
  // as this smoke's is, does open the developer tools.)
  ['^{+}', ''], ['^{-}', ''],
];

/** Has Connect take a picture of its window, `<name>.png`, where the smoke was told to keep them. */
export const picture = invoke => name => invoke('smoke_picture', { name });

/** Pages of Connect's around plugins, in the theme that is on. */
export async function around({ go, look, theme, wait }) {
  for (const [name, hash] of [['today', '#/today'], ['settings-plugins', '#/settings/plugins']]) {
    await go(hash);
    await wait(1500);
    await look(`connect-${name}-${theme}`);
  }
}

/**
 * Presses real keys and the mouse's right button over the plugin's page. `wrong`: what the browser
 * would have done; `heard`: what the page heard; `pressed`: whether keys were pressed at all, which
 * needs Connect's window to be the one in front.
 */
export async function manners({ invoke, go, frameOf, calls, wait, win = window }) {
  await go(`#/p/${PLUGIN}/home`);
  await wait(1500);
  const box = frameOf(PLUGIN).getBoundingClientRect();
  const mouse = async button => {
    for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
      await invoke('smoke_devtools', { method: 'Input.dispatchMouseEvent', params: { type, x: box.left + 40, y: box.bottom - 20, ...(type !== 'mouseMoved' && { button, clickCount: 1 }) } });
    }
  };
  await mouse('left');
  const size = win.devicePixelRatio;
  const before = calls.length;
  const pressed = await invoke('smoke_keys', { keys: KEYS.map(([send]) => send) });
  await mouse('right');
  await wait(1500);
  const heard = calls.slice(before).filter(c => c.plugin === PLUGIN && c.command === 'heard').map(c => c.args);
  const stopped = what => heard.filter(h => h.what === what).every(h => h.stopped);
  const wrong = [...KEYS.map(([, what]) => what), 'menu'].filter(what => what && !stopped(what)).map(what => `the browser was left ${what}`);
  if (win.devicePixelRatio !== size) wrong.push('the page was made larger or smaller');
  return { pressed, heard: heard.map(h => `${h.what}${h.stopped ? '' : ' (left)'}`), wrong };
}
