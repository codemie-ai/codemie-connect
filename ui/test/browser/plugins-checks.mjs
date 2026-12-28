// Browser checks of plugins (DESIGN 7.3, Tasks 23–24), run by workspace-e2e.mjs with its MOCKED
// native bridge: add a marketplace, install the synthetic `hello` plugin
// (ui/test/fixtures/plugins/hello/), open its page and Settings section in its sandboxed frame,
// see plugin widgets and held messages on Today, and turn it off. Both themes; 1440, 1000 and
// 1680 px. It proves the window's side and the shim in a real browser, not native isolation (the
// native smoke `CODEMIE_PLUGIN_SMOKE=isolation` does that).
import { ANSWERS, ENDLESS, LOOKS, WIDE, page as file } from '../codemie-dialog-facts.mjs';

const dialog = '.ws-modal[open]';
const submit = `${dialog} .ws-modal-footer button[type=submit]`;
const FRAME = 'iframe[data-plugin-frame="hello"]';
const HOSTILE = '<img src=x onerror="window.__pwned=1">';

/** What opens from the header and the sidebar lies above an open plugin page, takes its own clicks
 *  and stays in the window; it closes on a click in the page, on Escape and with the page. So it
 *  does over the terminal. */
async function headerChecks({ open, check, assert, shot, theme, width, height }) {
  const tag = `${theme}-${width}`;
  const { page, context, errors } = await open({ theme, width, height, hash: '#/settings/plugins', localPrefs: { 'codemie.recording.setup': '1', 'ws-terminal-height': '5000' } });
  const frame = page.frameLocator(FRAME);
  const record = '.rec-mic-menu > summary';
  const greets = () => page.evaluate(() => window.__pluginCalls.filter(c => c.command === 'greet').length);
  const isOpen = menu => page.evaluate(menu => !!document.querySelector(`details[data-menu="${menu}"]`)?.open, menu);
  const openRecord = async () => {
    await page.click(record);
    await page.waitForFunction(() => document.querySelector('.rec-mic-menu')?.open);
  };
  /** Waits until `fn(arg)` holds in the window, and says what didn't come. */
  const comes = async (what, fn, arg = null) => {
    const ok = await page.waitForFunction(fn, arg, { timeout: 2000 }).then(() => true, () => false);
    assert(ok, `${what}: ${JSON.stringify(await page.evaluate(() => ({ menu: !!document.querySelector('.rec-mic-menu')?.open, keyboard: document.activeElement?.outerHTML.slice(0, 80), greets: window.__pluginCalls.filter(c => c.command === 'greet').length })))}`);
  };
  /** Each of `sel` is what a click at its middle and corners hits, inside the window; `over` lies
   *  over the plugin's frame (or `under`), or this would prove nothing. */
  const onTop = async (sel, over, what, under = FRAME) => {
    const seen = await page.evaluate(([sel, over, under]) => {
      const f = document.querySelector(under).getBoundingClientRect();
      const o = document.querySelector(over).getBoundingClientRect();
      const all = [...document.querySelectorAll(sel)];
      return {
        n: all.length,
        over: Math.min(f.right, o.right) - Math.max(f.left, o.left) > 0 && Math.min(f.bottom, o.bottom) - Math.max(f.top, o.top) > 0,
        inside: o.left >= 0 && o.top >= 0 && o.right <= window.innerWidth && o.bottom <= window.innerHeight,
        covered: all.flatMap(el => {
          const r = el.getBoundingClientRect();
          return [[r.left + r.width / 2, r.top + r.height / 2], [r.left + 3, r.top + 3], [r.right - 3, r.top + 3], [r.left + 3, r.bottom - 3], [r.right - 3, r.bottom - 3]]
            .map(([x, y]) => document.elementFromPoint(x, y)).filter(at => !at || !el.contains(at)).map(at => `${el.textContent.trim().slice(0, 24)} is under ${at?.tagName}`);
        }),
      };
    }, [sel, over, under]);
    assert(seen.n > 0 && seen.over && seen.inside && seen.covered.length === 0, `${what}: ${JSON.stringify(seen)}`);
  };

  await check(`${tag}: plugins: the header’s menus lie above an open plugin page, and work`, async () => {
    await installHello(page, () => page.waitForTimeout(600));
    await page.click('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]');
    await frame.locator('h1:text("Hello page")').waitFor();
    // The hint under Record; the page beside it can still be used.
    await page.evaluate(() => window.__recorder({ state: 'idle' }, null));
    await page.waitForSelector('.rec-hint');
    await onTop('.rec-hint, .rec-hint button', '.rec-hint', 'the hint');
    await shot(page, `plugins-${tag}-header-hint`);
    const before = await greets();
    await frame.locator('[data-hello-greet]').click();
    await frame.locator('#hello-out .set-ok').waitFor();
    assert(await greets() === before + 1, 'the page takes a click while the hint is there');
    // The Record menu.
    await openRecord();
    await onTop('.rec-mic-panel, .rec-mic-panel button', '.rec-mic-panel', 'the Record menu');
    await shot(page, `plugins-${tag}-header-record`);
    await page.click('.rec-mic-panel [data-action="rec-record-any"]');
    await page.waitForFunction(() => window.__bridgeCalls.some(([op, d]) => op === 'recording_act' && d.action === 'record_any'));
    // The red pill's popover, and the Record menu while it records.
    await page.waitForSelector('.rec-pop > summary');
    await page.click('.rec-pop > summary');
    await page.waitForSelector('.rec-pop[open]');
    await onTop('.rec-pop-panel, .rec-pop-panel button', '.rec-pop-panel', 'the recording popover');
    await shot(page, `plugins-${tag}-header-recording`);
    await openRecord();
    assert(!(await isOpen('rec-pop')), 'one menu at a time');
    await onTop('.rec-mic-panel, .rec-mic-panel button', '.rec-mic-panel', 'the Record menu while it records');
    await page.click('.rec-mic-panel [data-action="rec-stop"]');
    await page.waitForSelector('.rec-pop', { state: 'detached' });
  });

  await check(`${tag}: plugins: a click in the plugin page, Escape and another page close the header’s menu`, async () => {
    // What Stop changed is read and drawn first.
    await page.waitForTimeout(600);
    const greet = await frame.locator('[data-hello-greet]').boundingBox();
    const clickPage = () => page.mouse.click(greet.x + greet.width / 2, greet.y + greet.height / 2);
    const before = await greets();
    await openRecord();
    await clickPage();
    await comes('a click in the page closes the menu', () => !document.querySelector('.rec-mic-menu')?.open);
    assert(await greets() === before, 'the click that closes the menu does nothing in the page');
    // The browser takes a moment to send the pointer to the frame again.
    await page.waitForTimeout(100);
    await clickPage();
    await comes('the next click is the page’s', n => window.__pluginCalls.filter(c => c.command === 'greet').length === n + 1, before);
    // The page has the keyboard now; the menu that opens gets it, and keeps it from a page that
    // takes it by script.
    assert(await page.evaluate(() => document.activeElement?.matches('iframe[data-plugin-frame]')), 'the page has the keyboard');
    await openRecord();
    await page.keyboard.press('Escape');
    assert(!(await isOpen('rec-mic')), 'Escape closes the menu');
    await openRecord();
    await page.evaluate(() => { window.__readCalls = []; window.__recordReads = true; });
    await frame.locator('[data-hello-greet]').evaluate(el => { window.focus(); el.focus(); });
    await comes('the page gives the keyboard back', () => document.activeElement?.matches('.rec-mic-menu > summary'));
    assert(await isOpen('rec-mic'), 'a page that takes the keyboard doesn’t close the menu');
    await page.waitForTimeout(300);
    const reads = await page.evaluate(() => { window.__recordReads = false; return window.__readCalls; });
    assert(reads.length === 0, `the keyboard coming back reads the workspace again: ${reads}`);
    await comes('no redraw takes the keyboard from the menu', () => document.activeElement?.matches('.rec-mic-menu > summary'));
    // A redraw in the background leaves the menu open, and the keyboard with the window.
    await page.evaluate(() => window.__recorder({ state: 'idle', call: { stamp: '2026-12-13_140000', started: Math.floor(Date.now() / 1000) - 60, title: 'Weekly sync', people: [] } }, null));
    await page.waitForSelector('.ws-topbar > .rec-ctl');
    assert(await isOpen('rec-mic'), 'a redraw closes the menu');
    await page.keyboard.press('Escape');
    assert(!(await isOpen('rec-mic')), 'Escape closes the menu after the page took the keyboard');
    // Tab, past the header’s last button into the page.
    await openRecord();
    for (let i = 0; i < 20 && await isOpen('rec-mic'); i++) {
      await page.keyboard.press('Tab');
      await page.waitForTimeout(50);
    }
    await comes('Tab into the page closes the menu', () => document.activeElement?.matches('iframe[data-plugin-frame]') && !document.querySelector('.rec-mic-menu').open);
    // Another page that no click opened.
    await openRecord();
    await page.evaluate(() => { location.hash = '#/calendar'; });
    await page.waitForSelector('#workspace-app[data-route=calendar]');
    assert(!(await isOpen('rec-mic')), 'the menu closes with the page');
  });

  await check(`${tag}: plugins: the header over a plugin’s Settings section, the sidebar’s names and edge, and a plugin’s sheet`, async () => {
    await page.evaluate(() => { location.hash = '#/settings/plugins/hello/main'; });
    await frame.locator('h2:text("Hello settings")').waitFor();
    await openRecord();
    await onTop('.rec-mic-panel, .rec-mic-panel button', '.rec-mic-panel', 'the Record menu over a section');
    await page.keyboard.press('Escape');
    await page.click('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]');
    await frame.locator('h1:text("Hello page")').waitFor();
    // The menu’s edge reaches 3 px over the page.
    const edge = await page.evaluate(() => {
      const r = document.querySelector('.ws-sidebar-edge').getBoundingClientRect();
      return document.elementFromPoint(r.right - 1, r.top + r.height / 2)?.className;
    });
    assert(edge === 'ws-sidebar-edge', `the edge is under ${edge}`);
    if (width <= 1050) {
      await page.hover('.ws-main-nav [data-route=calendar]');
      await page.waitForSelector('.ws-tooltip');
      // It takes no pointer, so for a moment it does.
      const name = await page.evaluate(() => {
        const tip = document.querySelector('.ws-tooltip');
        tip.style.pointerEvents = 'auto';
        const r = tip.getBoundingClientRect();
        const at = document.elementFromPoint(r.right - 4, r.top + r.height / 2);
        tip.style.pointerEvents = '';
        return at === tip;
      });
      assert(name, 'the icon’s name is behind the page');
    }
    // A plugin’s sheet over the whole window is a modal: it covers the header too.
    const sheet = await page.evaluate(FRAME => {
      const el = document.querySelector(FRAME);
      const was = [el.className, el.getAttribute('style')];
      el.className = 'ws-plugin-frame ws-plugin-sheet';
      Object.assign(el.style, { left: '0px', top: '0px', width: '100%', height: '100%', clipPath: '' });
      const at = ['.rec-mic-menu > summary', '.ws-main-nav button', '.ws-bell'].map(sel => {
        const r = document.querySelector(sel).getBoundingClientRect();
        return document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) === el;
      });
      el.className = was[0];
      el.setAttribute('style', was[1]);
      return at;
    }, FRAME);
    assert(sheet.every(Boolean), `the sheet is under the header: ${sheet}`);
  });

  await check(`${tag}: plugins: the header’s menus lie above a high and a maximised terminal, over a plugin’s page and over Connect’s`, async () => {
    const TERM = '.ws-term';
    // While the terminal has the keyboard the window waits with its redraws.
    const leave = () => page.evaluate(() => { document.activeElement?.blur(); document.querySelectorAll('.ws-toast').forEach(t => t.remove()); });
    const recorder = async (state, sel) => {
      await leave();
      await page.evaluate(state => window.__recorder(state, null), state);
      await page.waitForSelector(sel);
    };
    await recorder({ state: 'idle' }, '.rec-mic-label');
    // The Record menu lists the Teams meetings still to come today. Without one, as late in the
    // evening, it ends above a high terminal; one that starts now is listed at any hour.
    await page.evaluate(() => { const at = Date.now(); window.__eventData('ev-next', { start: new Date(at).toISOString(), end: new Date(at + 30 * 60_000).toISOString() }); });
    await page.waitForSelector('.rec-mic-panel .rec-menu-meeting small:text("now")', { state: 'attached' });
    await page.evaluate(() => window.__emitNative('terminal:opened', { info: { id: 't1', key: 'plugin:hello:/Users/qa/vault', title: 'vault', detail: 'Hello', program: 'Claude Code', folder: '/Users/qa/vault', running: true, code: null, resumable: true, generation: 1, theme: 'dark' } }));
    await page.waitForSelector('.ws-term .xterm-helper-textarea', { state: 'attached' });
    for (const size of ['open', 'max']) {
      for (const [hash, route] of [['#/p/hello/home', 'plugin'], ['#/calendar', 'calendar']]) {
        const what = `${size}, ${route}`;
        await page.evaluate(hash => { location.hash = hash; }, hash);
        await page.waitForSelector(`#workspace-app[data-route=${route}]`);
        // (A click in a maximised terminal makes it smaller again.)
        if (await page.evaluate(() => document.documentElement.dataset.term) !== size) await page.click('.ws-term-icon[data-term=max]');
        await page.waitForFunction(size => document.documentElement.dataset.term === size, size);
        await leave();
        // A point in the terminal below every menu: the terminal's, over the page and the frame.
        const at = await page.evaluate(() => { const r = document.querySelector('.ws-term-body').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.bottom - 40 }; });
        const terminals = () => page.evaluate(({ x, y }) => !!document.elementFromPoint(x, y)?.closest('.ws-term'), at);
        assert(await terminals(), `${what}: the terminal is under the page`);
        if (size === 'max') {
          await page.evaluate(() => { localStorage.removeItem('codemie.recording.hint'); window.__refresh(); });
          await page.waitForSelector('.rec-hint');
          await onTop('.rec-hint, .rec-hint button', '.rec-hint', `${what}: the hint`, TERM);
          // Nothing of the page is left beside it, so for the window the plugin isn't on screen.
          assert(await page.locator(FRAME).evaluate(el => el.hidden), `${what}: the plugin’s page is on screen`);
        }
        await openRecord();
        await onTop('.rec-mic-panel, .rec-mic-panel button', '.rec-mic-panel', `${what}: the Record menu`, TERM);
        assert(await terminals(), `${what}: the terminal is under the page while a menu is open`);
        if (route === 'plugin') await shot(page, `plugins-${tag}-header-terminal-${size}`);
        // A click into the terminal closes the menu, and gives the terminal the keyboard.
        await page.mouse.click(at.x, at.y);
        await comes(`${what}: a click in the terminal closes the menu`, () => !document.querySelector('.rec-mic-menu')?.open && !!document.activeElement?.closest('.ws-term'));
        await openRecord();
        await page.keyboard.press('Escape');
        assert(!(await isOpen('rec-mic')), `${what}: Escape closes the menu, not the terminal’s work`);
        await recorder({ state: 'recording', stamp: '2026-12-13_140500', meetingId: 'call:2026-12-13_140500', since: Math.floor(Date.now() / 1000), live: { mode: 'live' }, by: 'any' }, '.rec-pop > summary');
        await page.click('.rec-pop > summary');
        await page.waitForSelector('.rec-pop[open]');
        await onTop('.rec-pop-panel, .rec-pop-panel button', '.rec-pop-panel', `${what}: the recording popover`, TERM);
        await page.keyboard.press('Escape');
        await recorder({ state: 'idle' }, '.rec-mic-label');
      }
    }
    assert(errors.length === 0, errors.join(' | '));
  });
  await context.close().catch(() => {});
}

/** Records a plugin has put on Today before: a widget, an Inbox item, a delivery held as mail. */
export function pluginRecords(nowMs) {
  const at = Math.floor(nowMs / 1000) - 600;
  const recentAt = Math.floor(nowMs / 1000) - 120;
  const olderAsOf = new Date(nowMs - 2 * 3600_000).toISOString();
  const item = (id, data) => ({ id, kind: 'plugin_item', source: `plugin:${data.plugin}`, revision: `r-${id}`, updatedAt: at, connectionId: null, workspaceId: null, data: { at, ...data } });
  return [
    { id: 'hello:greeting', kind: 'plugin_widget', source: 'plugin:hello', revision: 'r-greeting', updatedAt: recentAt, connectionId: null, workspaceId: null, data: { type: 'widget', plugin: 'hello', pluginName: 'Hello', widget: 'greeting', kind: 'card', label: 'Hello greeting', at: recentAt, data: { title: 'Hello', text: `A card from the host half ${HOSTILE}`, asOf: olderAsOf } } },
    { id: 'hello:board', kind: 'plugin_widget', source: 'plugin:hello', revision: 'r-board', updatedAt: at, connectionId: null, workspaceId: null, data: { type: 'widget', plugin: 'hello', pluginName: 'Hello', widget: 'board', kind: 'page', label: 'Hello board', at, data: { text: `Drawn in its frame ${HOSTILE}` } } },
    item('github:inbox:review:7', { type: 'inbox', plugin: 'github', pluginName: 'GitHub', key: 'review:7', title: `Review “Fix the sync retry” ${HOSTILE}`, why: 'Priya asked you to review it this morning.', urgent: true, go: '', actions: [{ label: 'Approve', command: 'approve', args: { pr: 7 }, primary: true }] }),
    item('scheduler:held:1', { type: 'held_message', plugin: 'scheduler', pluginName: 'Scheduler', channel: 'mail', to: { self: true, address: 'taylor@example.com' }, subject: 'Monday plan', markdown: `Three things for this week:\n- Ship the plugin host\n- Review the sync retry\n- Book the review room ${HOSTILE}`, state: 'held', sent: false }),
    item('scheduler:card:3b1f', { type: 'delivery', plugin: 'scheduler', pluginName: 'Scheduler', to: 'mail', title: 'Monday plan', about: 'monday', markdown: 'Three things for this week', held: 'scheduler:held:1' }),
  ];
}

export async function pluginChecks({ open, check, assert, shot, quiet, armed }) {
  const settle = page => page.waitForTimeout(250);
  const noOverflow = async (page, what) => {
    const overflow = await page.evaluate(() => Math.max(document.documentElement.scrollWidth - window.innerWidth, ...[...document.querySelectorAll('.ws-main, .ws-settings-panels')].map(el => el.scrollWidth - el.clientWidth)));
    assert(overflow <= 0, `${what} overflows by ${overflow}px`);
  };
  /** The frame lies over its slot, and is shown. */
  const framed = async page => {
    const [frame, slot] = await page.evaluate(sel => [document.querySelector(sel), document.querySelector('[data-plugin-slot="hello"]')].map(el => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height), hidden: el.hidden };
    }), FRAME);
    assert(frame && slot && !frame.hidden, `frame ${JSON.stringify(frame)} slot ${JSON.stringify(slot)}`);
    assert(Math.abs(frame.x - slot.x) <= 1 && Math.abs(frame.y - slot.y) <= 1 && Math.abs(frame.w - slot.w) <= 1 && Math.abs(frame.h - slot.h) <= 1, `frame ${JSON.stringify(frame)} isn't over its slot ${JSON.stringify(slot)}`);
  };

  for (const theme of ['dark', 'light']) {
    const tag = `${theme}-1440`;
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/settings/plugins', pluginRecords });
    // A plugin frame's own errors reach the console, which `open` collects.
    await page.addInitScript(() => {
      if (window.top !== window) window.addEventListener('error', e => console.error(`plugin frame error: ${e.message}`));
    });
    const frame = page.frameLocator(FRAME);

    await check(`${theme}: plugins: add a marketplace, install hello, open its page, turn it off`, async () => {
      await page.waitForSelector('[data-action="market-add"]');
      assert(await page.locator('.ws-settings-nav button[data-tab=plugins][aria-current=page]').count() === 1, 'Plugins tab current');
      await noOverflow(page, 'Plugins');
      await shot(page, `plugins-${tag}-empty`);

      // A marketplace in a folder, chosen with the native picker (mocked).
      await page.click('[data-action="market-add"]');
      await page.waitForSelector(`${dialog} #market-source`);
      await page.click(`${dialog} [data-action="market-pick"]`);
      await page.waitForFunction(() => document.querySelector('#market-source')?.value === '/Users/qa/Plugins/acme-market');
      await page.click(submit);
      await page.waitForSelector('.ws-offer[data-plugin-id="hello"]');
      const knowledge = await page.locator('.ws-offer[data-plugin-id="vault-notes"]').innerText();
      assert(knowledge.includes('Coming later — needs Connect’s Knowledge engine'), `Knowledge: ${knowledge}`);
      const newer = await page.locator('.ws-offer[data-plugin-id="next-gen"]').innerText();
      assert(newer.includes('needs plugin engine >=1.1.0'), `newer engine: ${newer}`);
      await settle(page);
      await shot(page, `plugins-${tag}-catalog`);

      // Its detail: the sheet with markers and the unverified notice.
      await page.click('.ws-offer[data-plugin-id="hello"] .ws-offer-open');
      await page.waitForSelector('#plugin-sheet');
      const detail = await page.locator('.ws-plugin-detail').innerText();
      assert(detail.includes('Unverified package · installs run with the access you approve'), 'unverified notice');
      assert(/Partial/i.test(detail) && /Supported/i.test(detail), "support markers");
      assert(detail.includes('hello/scripts/read.mjs (up to 30 min)') && detail.includes('hello/scripts/signin.mjs (up to 10 min)'), `scripts sheet line: ${detail}`);
      // CodeMie's four parts are one line to agree to, each part apart from the others: here and in
      // the dialog.
      const parts = list => page.locator(`${list} [data-key=codemie] .ws-sheet-copy > span`).evaluateAll(all => all.map(el => el.getBoundingClientRect()).map((r, i, rs) => i ? Math.round(r.top - rs[i - 1].bottom) : 0));
      const apart = gaps => gaps.length === 4 && gaps.slice(1).every(gap => gap >= 4);
      assert(apart(await parts('#plugin-sheet')), `CodeMie’s parts on the page: ${await parts('#plugin-sheet')}`);
      await settle(page);
      await shot(page, `plugins-${tag}-detail`);

      // Install asks for every line, then sends the agreement.
      await page.click('[data-action="plugin-install"]');
      await page.waitForSelector(`${dialog} #plugin-consent`);
      assert(await page.locator(submit).isDisabled(), 'Install waits for every line');
      const boxes = page.locator(`${dialog} [name=agree]`);
      await boxes.nth(0).check({ force: true });
      assert(await page.locator(submit).isDisabled(), 'one line is not all of them');
      await page.waitForTimeout(350);
      assert(apart(await parts('#plugin-consent')), `CodeMie’s parts in the dialog: ${await parts('#plugin-consent')}`);
      await shot(page, `plugins-${tag}-consent`);
      for (let i = 1; i < await boxes.count(); i++) await boxes.nth(i).check({ force: true });
      assert(!(await page.locator(submit).isDisabled()), 'every line ticked');
      await armed(page);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });

      // Its frame: sandboxed, from its own address; its page joins the sidebar.
      await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]', { timeout: 8000 });
      const attrs = await page.locator(FRAME).evaluate(el => ({ sandbox: el.getAttribute('sandbox'), srcdoc: el.hasAttribute('srcdoc'), src: el.getAttribute('src') }));
      assert(attrs.sandbox === 'allow-scripts' && !attrs.srcdoc && /\/plugin-frames\/hello\/__host\/frame\.html\?v=/.test(attrs.src), JSON.stringify(attrs));

      // Its page over the content area; Say hello runs its host half through the window.
      await page.click('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]');
      await page.waitForFunction(() => location.hash === '#/p/hello/home');
      await frame.locator('h1:text("Hello page")').waitFor();
      await framed(page);
      assert((await frame.locator('html').getAttribute('class')).includes(theme), 'the frame follows the theme');
      await frame.locator('[data-hello-greet]').click();
      await frame.locator('#hello-out .set-ok').waitFor();
      const greeting = await frame.locator('#hello-out').innerText();
      assert(greeting.trim() === 'Hello, Taylor <b>', `greeting shown as text: ${greeting}`);
      const calls = await page.evaluate(() => window.__pluginCalls);
      assert(calls.some(c => c.id === 'hello' && c.command === 'greet' && c.args?.name === 'Taylor <b>'), JSON.stringify(calls));
      assert(await page.locator('.ws-plugin-nav [aria-current=page][data-plugin-id="hello"]').count() === 1, 'its sidebar entry is current');
      await settle(page);
      await shot(page, `plugins-${tag}-page`);

      // Its page asks about tools that wait (ctx.codemie): Connect's own dialog shows the calls. The
      // cut one can be allowed only after all of it was opened, and exactly what is ticked goes back.
      await frame.locator('[data-hello-review]').click();
      await page.waitForSelector(`${dialog} .ws-cm-call`);
      const tools = await page.locator(dialog).innerText();
      assert(tools.includes('delete_branch') && tools.includes('"name": "harbor <b>old</b>"') && tools.includes('This isn’t all of it'), tools);
      assert(await page.evaluate(() => document.activeElement?.matches('.ws-modal[open] [data-modal-close]')), 'Not now has the focus');
      const mail = page.locator(`${dialog} [data-call="1"]`);
      assert(await mail.isDisabled() && await page.locator(submit).isDisabled(), 'a call can be allowed unread');
      await page.click(`${dialog} [data-open="1"]`);
      await page.waitForFunction(() => document.querySelector('.ws-modal[open] [data-call="1"]')?.disabled === false);
      assert((await page.locator(`${dialog} .ws-cm-call`).nth(1).innerText()).includes('Bye"'), 'the end of the call isn’t there');
      // For a moment after a text came the box takes no click.
      await armed(page);
      await mail.check({ force: true });
      assert((await page.locator(submit).innerText()) === 'Allow 1 of 2', 'the button says how many');
      await armed(page);
      await shot(page, `plugins-${tag}-tools`);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      await frame.locator('#hello-out:has-text("Went on: s-1")').waitFor();
      const sent = await page.evaluate(() => window.__codemieSent);
      assert(JSON.stringify(sent) === JSON.stringify([['peek', { id: 'hello', token: 't-1', ask: { call: 1 } }], ['answer', { id: 'hello', token: 't-1', choice: { allow: [1] } }]]), JSON.stringify(sent));

      // A link in its page (ruling R41): Connect asks first in its own dialog, with the whole
      // address; Cancel opens nothing, Open asks native to open it (recorded by the stand-in).
      const LINK = 'https://example.com/hello?from=connect&x=1';
      await frame.locator('[data-hello-link]').click();
      await page.waitForSelector(`${dialog} .ws-link-confirm`);
      const asked = await page.locator(dialog).innerText();
      assert(asked.includes('Open this link?') && asked.includes(LINK) && asked.includes('Hello wants to open this address. It opens in your browser.'), asked);
      assert(await page.evaluate(() => document.activeElement?.matches('.ws-modal[open] [data-modal-close]') && document.activeElement.textContent === 'Cancel'), 'Cancel has the focus');
      await armed(page);
      await shot(page, `plugins-${tag}-link`);
      await page.click(`${dialog} .ws-modal-footer [data-modal-close]`);
      await page.waitForSelector(dialog, { state: 'detached' });
      assert((await page.evaluate(() => window.__pluginOpened.length)) === 0, 'opened without the user’s Open');
      await frame.locator('[data-hello-link]').click();
      await page.waitForSelector(`${dialog} .ws-link-confirm`);
      await armed(page);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      const opened = await page.evaluate(() => window.__pluginOpened);
      assert(opened.length === 1 && opened[0].url === LINK && opened[0].id === 'hello', JSON.stringify(opened));
      // An address Connect doesn't open is refused in words; no dialog.
      await frame.locator('[data-hello-http]').click();
      await page.waitForSelector('.ws-toast:has-text("Connect opens only https:// and obsidian:// links.")');
      assert(await page.locator(dialog).count() === 0, 'a dialog for a refused address');
      assert(await page.evaluate(() => location.hash) === '#/p/hello/home', 'the window moved');
      await framed(page);

      // Its own Settings section, reached by ctx.go from its page.
      await frame.locator('[data-hello-settings]').click();
      await page.waitForFunction(() => location.hash === '#/settings/plugins/hello/main');
      await frame.locator('h2:text("Hello settings")').waitFor();
      await framed(page);
      assert(await page.locator('.ws-settings-subnav [data-plugin-id="hello"][aria-current=page]').count() === 1, 'its section is current under Plugins');
      await frame.locator('.sw[data-set=loud]').click();
      await page.waitForSelector('.ws-settings-subnav [data-plugin-id="hello"] .ws-count');
      await settle(page);
      await shot(page, `plugins-${tag}-section`);

      // Its page in Settings → Plugins: its card in the frame, Sign in, its addresses.
      await page.click('.ws-settings-nav button[data-tab=plugins]');
      await page.click('[data-action="plugin-open"][data-plugin-id="hello"]');
      await page.waitForSelector('.ws-plugin-card-slot[data-plugin-slot="hello"]');
      await frame.locator('[data-hello-open]').waitFor();
      await page.waitForFunction(() => document.querySelector('[data-plugin-slot="hello"]').getBoundingClientRect().height > 20);
      await framed(page);
      await page.click('[data-action="plugin-signin"]');
      await page.waitForSelector('[data-action="plugin-signout"]');
      await page.fill('[data-form="plugin-addresses"] input[name=value]', '10.0.0.5, nas.local');
      await page.click('[data-form="plugin-addresses"] button[type=submit]');
      await page.waitForFunction(() => document.querySelector('[data-form="plugin-addresses"] input[name=value]')?.value === '10.0.0.5, nas.local');
      await settle(page);
      await shot(page, `plugins-${tag}-installed`);

      // A page opened from the card is as high as the window lets it be, not as the card was.
      await page.evaluate(() => { location.hash = '#/p/hello/home'; });
      await page.waitForSelector('.ws-plugin-page[data-plugin-slot="hello"]');
      await settle(page);
      await framed(page);
      const [high, room] = await page.evaluate(() => ['.ws-plugin-page', '#workspace-page'].map(sel => document.querySelector(sel).getBoundingClientRect().height));
      assert(room > 300 && Math.abs(high - room) <= 1, `the page is ${high}px high in ${room}px`);

      // Today: a plugin widget added in Customize, its data as text; From plugins with the
      // held message, never sent.
      await page.click('.ws-nav button[data-route=today]');
      await page.waitForSelector('.ws-plugins-card');
      const card = await page.locator('.ws-plugins-card').innerText();
      assert(card.includes('Not sent — Connect never sends for plugins'), 'held message note');
      assert(card.includes('<img src=x'), 'plugin text shown as text');
      await page.click('.ws-today-actions [data-action="today-customize"]:has-text("Customize")');
      await page.click('.ws-gallery [data-action="today-add"][data-id="plugin:hello:greeting"]');
      await page.waitForSelector('[data-tile="plugin:hello:greeting"]');
      await page.click('.ws-gallery [data-action="today-add"][data-id="plugin:hello:board"]');
      await page.waitForSelector('[data-tile="plugin:hello:board"]');
      await page.click('.ws-gallery [data-action="today-add"][data-id="plugin:hello:pending"]');
      await page.waitForSelector('[data-tile="plugin:hello:pending"]');
      await page.click('.ws-today-editbar [data-action="today-done"]');
      await page.waitForSelector('[data-widget="plugin:hello:greeting"]');
      const greetingCard = await page.locator('[data-widget="plugin:hello:greeting"]').innerText();
      assert(greetingCard.includes('A card from the host half'), 'widget data');
      const greetingFrom = await page.locator('[data-widget="plugin:hello:greeting"] .ws-pw-from').innerText();
      assert(!greetingFrom.includes('2m') && /Hello · (\d+h|Yesterday)/.test(greetingFrom), `widget time comes from asOf: ${greetingFrom}`);
      const pendingCard = await page.locator('[data-widget="plugin:hello:pending"]').innerText();
      assert(pendingCard.includes('Waiting for its first data'), `widget with no record: ${pendingCard}`);
      // A page widget is drawn by its client half in its frame; Today shows the text of it.
      await page.waitForSelector('[data-widget="plugin:hello:board"] .ws-pw-page:has-text("Drawn in its frame")');
      assert(await page.locator('[data-widget="plugin:hello:board"] img').count() === 0, 'the drawn HTML is shown as text');
      assert(await page.evaluate(() => !window.__pwned), 'nothing a plugin gave ran');
      // The frames' widget text arrives in more than one render.
      await quiet(page);
      await page.locator('.ws-plugins-card').scrollIntoViewIfNeeded();
      await settle(page);
      await shot(page, `plugins-${tag}-today`);

      // Echo-style `#settings/<id>:main` opens that plugin's section directly.
      await page.evaluate(() => { location.hash = '#settings/hello:main'; });
      await page.waitForFunction(() => location.hash === '#/settings/plugins/hello/main');
      await frame.locator('h2:text("Hello settings")').waitFor();
      await framed(page);
      assert(await page.locator('.ws-settings-subnav [data-plugin-id="hello"][aria-current=page]').count() === 1, '#settings/hello:main marks section current');

      // Wider and narrower windows: the page, the section and Today fit.
      for (const [width, height] of [[1000, 760], [1680, 960]]) {
        await page.setViewportSize({ width, height });
        await page.click('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]');
        await frame.locator('h1:text("Hello page")').waitFor();
        await page.waitForTimeout(200);
        await framed(page);
        await noOverflow(page, `plugin page ${width}`);
        await shot(page, `plugins-${theme}-${width}-page`);
        await page.click('.ws-nav button[data-route=settings]');
        await page.click('.ws-settings-nav button[data-tab=plugins]');
        await page.click('.ws-settings-subnav [data-plugin-id="hello"]');
        await frame.locator('h2:text("Hello settings")').waitFor();
        await page.waitForTimeout(200);
        await framed(page);
        await shot(page, `plugins-${theme}-${width}-section`);
        await page.click('.ws-settings-nav button[data-tab=plugins]');
        await page.waitForSelector('.ws-offer[data-plugin-id="hello"]');
        await noOverflow(page, `Plugins ${width}`);
        await settle(page);
        await shot(page, `plugins-${theme}-${width}-list`);
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-plugins-card');
        await noOverflow(page, `Today ${width}`);
        await quiet(page);
        await page.locator('.ws-plugins-card').scrollIntoViewIfNeeded();
        await settle(page);
        await shot(page, `plugins-${theme}-${width}-today`);
      }
      await page.setViewportSize({ width: 1440, height: 900 });

      // Turned off: its sidebar entry and its frame go.
      await page.click('.ws-nav button[data-route=settings]');
      await page.click('.ws-settings-nav button[data-tab=plugins]');
      await page.waitForSelector('.ws-plugin-row[data-plugin-id="hello"]');
      await page.locator('.ws-plugin-row[data-plugin-id="hello"] .ws-switch').click();
      await page.waitForSelector('.ws-plugin-nav', { state: 'detached' });
      await page.waitForSelector(FRAME, { state: 'detached' });
      assert(await page.locator('.ws-plugin-row[data-plugin-id="hello"] .ws-badge:text("Off")').count() === 1, 'shown as off');
      await settle(page);
      await shot(page, `plugins-${tag}-off`);

      // Turned on again, its host half doesn't load (as Telegram's doesn't, PLUGIN-ENGINE §10):
      // Settings says why, it can still be turned off, and it gets no frame.
      await page.evaluate(() => window.__setPluginLoadError('hello', 'CodeMie Connect doesn’t have ctx.sessions (only Echo has it), so this plugin needs a change to run here: cannot read property ‘clearChannel’ of undefined'));
      await page.locator('.ws-plugin-row[data-plugin-id="hello"] .ws-switch').click();
      await page.waitForSelector('.ws-plugin-row[data-plugin-id="hello"] .ws-badge:text("Didn’t load")');
      const row = await page.locator('.ws-plugin-row[data-plugin-id="hello"]').innerText();
      assert(row.includes('needs a change to run here'), `row: ${row}`);
      assert(!(await page.locator('.ws-plugin-row[data-plugin-id="hello"] .ws-switch').isDisabled()), 'it can still be turned off');
      await page.waitForTimeout(300);
      assert(await page.locator(FRAME).count() === 0, 'no frame for a plugin whose host half didn’t load');
      assert(await page.locator('.ws-plugin-nav').count() === 0, 'no page in the sidebar');
      await noOverflow(page, 'Plugins with a load error');
      await settle(page);
      await shot(page, `plugins-${tag}-didnt-load`);
      await page.click('[data-action="plugin-open"][data-plugin-id="hello"]');
      await page.waitForSelector('.ws-plugin-detail .ws-inline-note.ws-error');
      const note = await page.locator('.ws-plugin-detail .ws-inline-note.ws-error').innerText();
      assert(note.includes('Its host half didn’t load, so it isn’t running') && note.includes('ctx.sessions'), `note: ${note}`);
      await noOverflow(page, 'plugin detail with a load error');
      await settle(page);
      await shot(page, `plugins-${tag}-didnt-load-detail`);
    });

    await check(`${theme}: plugin frames have no page errors`, async () => assert(errors.length === 0, errors.join(' | ')));

    await codemieChecks({ open, check, assert, shot, armed, theme });
    await cardChecks({ open, check, assert, shot, armed, theme, framed, noOverflow });

    // The plugin manager says a reload finished (native `plugins:reloaded`): the window reads the
    // installed list again, so a host half that didn't load shows without reopening Settings, and
    // one that loaded gets its frame back.
    let p = null;
    let c = null;
    let errs = [];
    await check(`${theme}: a finished plugin reload is shown without reopening Settings`, async () => {
      ({ page: p, context: c, errors: errs } = await open({ theme, width: 1440, height: 900, hash: '#/settings/plugins' }));
      await installHello(p, armed);
      await p.click('.ws-settings-nav button[data-tab=plugins]');
      await p.waitForSelector('.ws-plugin-row[data-plugin-id="hello"]');
      await p.waitForSelector(FRAME, { state: 'attached' });
      await p.evaluate(() => {
        window.__setPluginLoadError('hello', 'cannot read property ‘clearChannel’ of undefined');
        window.__emitNative('plugins:reloaded', { changed: true });
      });
      await p.waitForSelector('.ws-plugin-row[data-plugin-id="hello"] .ws-badge:text("Didn’t load")');
      await p.waitForSelector(FRAME, { state: 'detached' });
      await p.evaluate(() => {
        window.__setPluginLoadError('hello', '');
        window.__emitNative('plugins:reloaded', { changed: true });
      });
      await p.waitForSelector(FRAME, { state: 'attached' });
      await p.waitForSelector('.ws-plugin-row[data-plugin-id="hello"] .ws-badge:text("Didn’t load")', { state: 'detached' });
    });

    // The drive goes away while a plugin page is open: the recovery page is drawn over everything,
    // with no plugin frame left on top of its card.
    await check(`${theme}: the recovery page covers an open plugin page`, async () => {
      assert(p, 'no page from the check before');
      await p.click('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]');
      await p.frameLocator(FRAME).locator('h1:text("Hello page")').waitFor();
      await framed(p);
      await p.evaluate(() => { window.__storageFail = true; window.dispatchEvent(new Event('focus')); });
      await p.waitForSelector('.ws-recovery-card[data-status="ready"]');
      await p.waitForTimeout(300);
      const onTop = await p.evaluate(() => {
        const r = document.querySelector('[data-action="recovery-retry"]').getBoundingClientRect();
        const el = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return { inCard: !!el?.closest('.ws-recovery-card'), at: el?.tagName, frameHidden: !!document.querySelector('iframe[data-plugin-frame="hello"]')?.hidden };
      });
      assert(onTop.inCard && onTop.frameHidden, `a plugin frame covers the recovery page: ${JSON.stringify(onTop)}`);
      await shot(p, `plugins-${tag}-recovery`);
      assert(errs.length === 0, errs.join(' | '));
    });
    await c?.close().catch(() => {});
    await context.close().catch(() => {});
  }

  for (const [theme, width, height] of [['dark', 1440, 900], ['light', 1440, 900], ['dark', 1000, 700]]) await headerChecks({ open, check, assert, shot, theme, width, height });

  // Long 9-line permission sheet (`Knowledge` 1.3.0 from folder marketplace): `.ws-modal-body`
  // never clips `#plugin-consent`, scrolls via real mouse wheel events, updates the footer count,
  // supports "Agree to all", and enables Install once all 9 lines are ticked.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1280, height: 760, hash: '#/settings/plugins' });
    await check('plugins: 9-line Knowledge consent modal scrolls via mouse wheel and installs from folder', async () => {
      await page.waitForSelector('[data-action="market-add"]');
      await page.click('[data-action="market-add"]');
      await page.waitForSelector(`${dialog} #market-source`);
      await page.click(`${dialog} [data-action="market-pick"]`);
      await page.waitForFunction(() => document.querySelector('#market-source')?.value === '/Users/qa/Plugins/acme-market');
      await page.click(submit);
      await page.waitForSelector('.ws-offer[data-plugin-id="obsidian"]');
      await page.click('.ws-offer[data-plugin-id="obsidian"] .ws-offer-open');
      await page.waitForSelector('#plugin-sheet');
      await page.click('[data-action="plugin-install"][data-plugin-id="obsidian"]');
      await page.waitForSelector(`${dialog} #plugin-consent`);

      const metricsBefore = await page.evaluate(() => {
        const body = document.querySelector('.ws-modal[open] .ws-modal-body');
        const ol = document.querySelector('.ws-modal[open] #plugin-consent');
        const r = body.getBoundingClientRect();
        return {
          lines: ol.querySelectorAll('.ws-sheet-line').length,
          olClipped: ol.scrollHeight - ol.clientHeight,
          bodyOverflow: body.scrollHeight - body.clientHeight,
          cx: Math.round(r.left + r.width / 2),
          cy: Math.round(r.top + r.height / 2),
        };
      });
      assert(metricsBefore.lines === 9, `expected 9 lines: ${JSON.stringify(metricsBefore)}`);
      assert(metricsBefore.olClipped <= 1, `#plugin-consent clipped its lines: ${JSON.stringify(metricsBefore)}`);
      assert(metricsBefore.bodyOverflow > 80, `.ws-modal-body must overflow on 760px viewport: ${JSON.stringify(metricsBefore)}`);
      assert(await page.locator(submit).isDisabled(), 'Install starts disabled');
      assert((await page.locator(`${dialog} [data-consent-count]`).innerText()).includes('0 of 9'), 'shows 0 of 9 count');

      // Real mouse wheel scrolling inside `.ws-modal-body` reaches the 9th permission line.
      await page.mouse.move(metricsBefore.cx, metricsBefore.cy);
      await page.mouse.wheel(0, 600);
      await page.waitForFunction(() => {
        const body = document.querySelector('.ws-modal[open] .ws-modal-body');
        const last = document.querySelector('.ws-modal[open] #plugin-consent .ws-sheet-line:last-child');
        if (!body || !last || body.scrollTop <= 0) return false;
        const br = body.getBoundingClientRect();
        const lr = last.getBoundingClientRect();
        return lr.bottom <= br.bottom + 2 && lr.top >= br.top;
      });
      // Click the 9th checkbox without `{ force: true }` — proves it is genuinely scrolled into view.
      await page.locator(`${dialog} #plugin-consent .ws-sheet-line:last-child .ws-sheet-tick`).click();
      assert((await page.locator(`${dialog} [data-consent-count]`).innerText()).includes('1 of 9'), 'updates to 1 of 9');
      assert(await page.locator(submit).isDisabled(), 'Install still disabled at 1 of 9');

      // Agree to all in the sticky footer checks all 9 lines and enables Install.
      await page.locator(`${dialog} .ws-consent-all`).click();
      assert((await page.locator(`${dialog} [data-consent-count]`).innerText()) === 'All 9 agreed', 'All 9 agreed');
      assert(await page.locator(`${dialog} [name=agree]:checked`).count() === 9, 'all 9 checkboxes checked');
      assert(!(await page.locator(submit).isDisabled()), 'Install enabled once all 9 agreed');
      await shot(page, 'plugins-dark-1280-knowledge-consent-scrolled');

      await armed(page);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="obsidian"]', { timeout: 8000 });
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // Plugin Dashboards (#/boards/<plugin>/<dashboard>), SVG charts, grouped scorecard tables,
  // disclosure details, "+N more", parameter selectors, and per-project scope pills across dark &
  // light themes and 1000 / 1440 / 1680 px viewports.
  for (const theme of ['dark', 'light']) {
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/today' });
    await check(`${theme}: plugin dashboard renders donut, stacked bars, grouped scorecard table, scope pills and zero overflow`, async () => {
      await page.evaluate(() => window.__enableAtlasOpsMock());
      const navBtn = page.locator('.ws-plugin-nav [data-action="plugin-board"][data-plugin-id="atlas-ops"]');
      await navBtn.waitFor({ timeout: 8000 });
      await navBtn.click();
      await page.waitForFunction(() => location.hash === '#/boards/atlas-ops/ops-overview');
      await page.waitForSelector('.ws-pw-donut-svg');

      // Donut center shows 10 to staff on All scope, stacked bars show both PRJ-ALPHA and PRJ-BETA.
      assert((await page.locator('.ws-pw-donut-center strong').innerText()).trim() === '10', 'All scope donut center is 10');
      assert(await page.locator('.ws-pw-bar-stacked .ws-pw-seg').count() >= 3, 'stacked-bars segments rendered');
      const tableTextAll = await page.locator('.ws-pw-table').innerText();
      assert(tableTextAll.includes('PRJ-ALPHA') && tableTextAll.includes('PRJ-BETA'), `both project groups rendered: ${tableTextAll}`);
      assert(await page.locator('.ws-pw-pill-bad:has-text("Critical")').count() >= 1, 'Critical pill rendered');

      // Disclosure chevron expands and collapses row detail.
      await page.locator('[data-action="pw-row-toggle"]').first().click();
      await page.waitForSelector('.ws-pw-detail-row:has-text("Candidate Alex Morgan")');
      await page.locator('[data-action="pw-row-toggle"]').first().click();
      await page.waitForSelector('.ws-pw-detail-row', { state: 'detached' });

      // "+2 more" expands all 10 rows in place and flips to "Show less".
      const moreBtn = page.locator('[data-action="pw-more"]');
      assert((await moreBtn.innerText()).includes('+2 more'), 'shows +2 more');
      await moreBtn.click();
      await page.waitForSelector('td:has-text("Lead Engineer 10")');
      assert((await moreBtn.innerText()).includes('Show less'), 'flips to Show less');

      // Clicking project pill PRJ-ALPHA filters donut (10 -> 6) and narrows table to PRJ-ALPHA only.
      await page.click('[data-action="board-scope-pick"][data-scope="watch-atlas-prj-alpha"]');
      await page.waitForFunction(() => document.querySelector('.ws-pw-donut-center strong')?.textContent?.trim() === '6');
      const tableTextAlpha = await page.locator('.ws-pw-table').innerText();
      assert(tableTextAlpha.includes('PRJ-ALPHA') && !tableTextAlpha.includes('PRJ-BETA'), `scoped to PRJ-ALPHA: ${tableTextAlpha}`);

      // Changing choice param `urgency` -> `critical` filters rows to Critical only.
      await page.click('[data-action="board-param-pick"][data-param-key="urgency"][data-param-value="critical"]');
      await page.waitForFunction(() => !document.querySelector('.ws-pw-table')?.innerText.includes('In progress'));

      // Clicking a widget external link (`plugin-open-link`) opens Connect's Ruling R41 confirmation modal showing the full URL.
      await page.locator('[data-action="plugin-open-link"]').first().click();
      await page.waitForSelector(`${dialog}:has-text("Open this link?")`);
      assert((await page.locator(`${dialog} .ws-link-confirm`).innerText()).includes('https://example.com/positions/1'), 'shows full URL in R41 confirmation modal');
      await page.keyboard.press('Escape');
      await page.waitForSelector(dialog, { state: 'detached' });

      // Responsive zero-overflow check at 1000, 1440, and 1680 px.
      for (const [w, h] of [[1000, 760], [1440, 900], [1680, 960]]) {
        await page.setViewportSize({ width: w, height: h });
        await settle(page);
        await noOverflow(page, `plugin dashboard ${theme} ${w}`);
      }
      await shot(page, `plugins-board-${theme}-1440`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}

/** Hello with a card that holds its settings: two it takes itself, a picker for each, the second at
 *  the card's end, and a switch it leaves to Connect. */
const CARD_CLIENT = `export function apply(ctx) {
  const { esc, setCard, setRow } = ctx.ui;
  const set = { helper: '', steps: 'summary' };
  let more = false;
  window.heard = [];
  window.signOut = () => ctx.codemie.call('account.signOut').then(() => 'done', e => e.code);
  const pick = (key, label, options) => '<select data-key="' + key + '" aria-label="' + label + '">'
    + options.map(([v, text]) => '<option value="' + v + '"' + (set[key] === v ? ' selected' : '') + '>' + esc(text) + '</option>').join('') + '</select>';
  ctx.settings.add({
    settings: [{ key: 'helper', draw: false }, { key: 'steps', draw: false }, 'notify'],
    changed: key => window.heard.push(key),
    render: () => setCard('', [setRow('Mira Holt', 'Signed in to codemie.example.com', '<button class="btn" data-more>Sign out</button>')])
      + setCard('', [
        ...(more ? [setRow('One row more', 'It came later.')] : []),
        setRow('Start a new chat with', 'Your favorite assistants are listed here.', pick('helper', 'Start a new chat with', [['', 'The one you used last'], ['a-1', 'Release notes']])),
        setRow('What an assistant did before it answered', 'The tools it used, in the chat above its answer.', pick('steps', 'What an assistant did', [['hidden', 'Hidden: only the answer'], ['summary', 'Summary: one line that opens'], ['full', 'Full: every step']])),
      ]),
  });
  ctx.listen('change', ev => { set[ev.target.dataset.key] = ev.target.value; ctx.render(); });
  ctx.listen('click', ev => { if (ev.target.closest('[data-more]')) { more = !more; ctx.render(); } });
}`;

/** A plugin's settings on its own page in Settings → Plugins: its card, then Connect's fields for
 *  those the card leaves to it. This one is CodeMie's own, which nothing warns of. */
async function cardChecks({ open, check, assert, shot, armed, theme, framed, noOverflow }) {
  await check(`${theme}: plugins: a card’s settings stand on the plugin’s own page, a picker at its end is whole`, async () => {
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/settings/plugins' });
    let go;
    const held = new Promise(resolve => { go = resolve; });
    await page.route('**/plugin-frames/hello/client.js*', async r => { await held; await r.fulfill({ contentType: 'text/javascript', headers: { 'access-control-allow-origin': 'null' }, body: CARD_CLIENT }); });
    await page.evaluate(() => {
      window.__helloOwn = true;
      window.__helloSettings = [
        { key: 'helper', label: 'Start a new chat with', kind: 'string', help: null, value: '' },
        { key: 'steps', label: 'What an assistant did before it answered', kind: 'string', help: null, value: 'summary' },
        { key: 'notify', label: 'Tell me when an answer is ready or waits for my OK', kind: 'bool', help: 'Only while that chat isn’t on screen.', value: true },
      ];
    });
    const isOwn = async (where, name) => {
      await page.locator(`${where} .ws-origin`).scrollIntoViewIfNeeded();
      await page.waitForTimeout(400);
      const said = await page.locator(`${where} .ws-origin`).innerText();
      assert(said === 'From CodeMie’s own marketplace · it gets the access you approve' && !(await page.locator(where).innerText()).includes('Unverified'), `${name}: ${said}`);
      await shot(page, `plugins-${theme}-own-${name}`);
    };
    await installHello(page, armed, { paged: false, see: isOwn });
    await page.evaluate(() => { location.hash = '#/settings/plugins/hello'; });
    // Until it has started nobody can get into a field that its card then takes the place of.
    await page.waitForSelector('.ws-settings-panels [role=status]:text("Its page is starting…")');
    assert(await page.locator('[data-form="plugin-setting"], [data-action="plugin-setting-toggle"]').count() === 0, 'a field while its page is starting');
    assert(await page.locator('[data-form="plugin-addresses"]').count() === 1, 'its addresses stay');
    go();
    const frame = page.frameLocator(FRAME);
    const last = frame.locator('select[data-key=steps]');
    for (const [width, height] of [[1440, 900], [1000, 700]]) {
      await page.setViewportSize({ width, height });
      await last.waitFor();
      await page.waitForTimeout(250);
      await page.evaluate(() => { document.querySelector('.ws-settings-panels').scrollTop = 0; });
      await page.waitForTimeout(100);
      await shot(page, `plugins-${theme}-${width}-card-settings`);
      await noOverflow(page, `a card with settings, ${width}`);
      await framed(page);
      const tops = await page.evaluate(() => ['.ws-plugin-head', '.ws-origin', '[data-plugin-slot="hello"]', '[data-key="notify"]', '[data-form="plugin-addresses"]', '[data-action="plugin-remove"]'].map(sel => document.querySelector(sel)?.getBoundingClientRect().top));
      assert(tops.every((y, i) => y > (tops[i - 1] ?? -Infinity)), `head, where it is from, card, settings, Access, Remove: ${tops}`);
      assert(await page.locator('[data-form="plugin-setting"]').count() === 0, 'a setting of the card is a text field below it');
      assert(await page.locator('.ws-settings-subnav').count() === 0, 'a page of its own in the menu');
      // The picker at the card's end: whole in the frame, with the room its focus ring takes, and
      // the pointer reaches it.
      await page.evaluate(() => document.querySelector('[data-key="notify"]').scrollIntoView({ block: 'end' }));
      await page.waitForTimeout(100);
      const seen = await last.evaluate(el => { const r = el.getBoundingClientRect(); return { below: window.innerHeight - r.bottom, right: window.innerWidth - r.right, hit: document.elementFromPoint(r.left + r.width / 2, r.bottom - 2) === el }; });
      assert(seen.below >= 4 && seen.right >= 4 && seen.hit, `the picker at the end: ${JSON.stringify(seen)}`);
      const box = await last.boundingBox();
      assert(await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.matches('iframe'), [box.x + box.width / 2, box.y + box.height - 2]), 'the picker isn’t under the pointer');
      await last.selectOption('full');
      assert(await last.inputValue() === 'full', 'the choice is the card’s');
      await last.selectOption('summary');
      // A row more, and one less: the card takes the height, and what follows makes room.
      const at = () => page.evaluate(() => document.querySelector('[data-plugin-slot="hello"]').getBoundingClientRect().height);
      const was = await at();
      for (const grows of [true, false]) {
        await frame.locator('[data-more]').click();
        await page.waitForFunction(([was, grows]) => (document.querySelector('[data-plugin-slot="hello"]').getBoundingClientRect().height > was + 20) === grows, [was, grows]);
        await page.waitForTimeout(100);
        await framed(page);
      }
      assert(await at() === was, 'the card is as high as before');
    }
    // Scrolled out of view, as above an open terminal, the card can ask for nothing. A question it
    // asked before gets its answer.
    await page.setViewportSize({ width: 1000, height: 480 });
    await page.evaluate(facts => { window.__codemieAsk = { kind: 'sign_out', facts }; }, { ...ANSWERS.sign_out, plugin: 'Hello' });
    // With an end of its own: a question nobody answers would hold up all checks.
    const signOut = () => frame.locator('body').evaluate(() => Promise.race([window.signOut(), new Promise(resolve => { setTimeout(resolve, 5000, 'no answer'); })]));
    const scrollAway = async away => {
      await page.evaluate(away => { const el = document.querySelector('.ws-settings-panels'); el.scrollTop = away ? el.scrollHeight : 0; }, away);
      await page.waitForTimeout(100);
      assert(await page.locator(FRAME).evaluate(el => el.hidden) === away, `the card is ${away ? 'still in view' : 'out of view'}`);
    };
    await scrollAway(true);
    assert(await signOut() === 'permission' && await page.locator(dialog).count() === 0, 'a card nobody sees signs out');
    await scrollAway(false);
    const out = signOut();
    await page.waitForSelector(dialog);
    await scrollAway(true);
    await armed(page);
    await page.click(submit);
    assert(await out === 'done', 'an answer to the card’s question got lost');
    await page.setViewportSize({ width: 1000, height: 700 });
    await scrollAway(false);
    await isOwn('.ws-settings-panels', 'page');
    const notify = page.locator('[data-action="plugin-setting-toggle"][data-key="notify"]');
    // The frame follows a scroll one animation frame later: until then a click could still hit it.
    await notify.evaluate(el => el.scrollIntoView({ block: 'center' }));
    await page.waitForTimeout(100);
    const scrolled = () => page.evaluate(() => document.querySelector('.ws-settings-panels').scrollTop);
    const from = await scrolled();
    await notify.uncheck({ force: true });
    await page.waitForFunction(() => window.__helloSettings.find(x => x.key === 'notify').value === false);
    await page.waitForTimeout(200);
    assert((await frame.locator('body').evaluate(() => window.heard)).join() === 'notify', 'the card hears what Connect saved');
    assert(from > 200 && Math.abs(await scrolled() - from) <= 1, `a switch under the card moves the page from ${from} to ${await scrolled()}`);
    assert(errors.length === 0, errors.join(' | '));
    await context.close().catch(() => {});
  });
}

const lines = (n, word = 'The harbor release is out and here is line') => Array.from({ length: n }, (_, i) => `${word} ${i + 1}`).join('\n');
const DELETE = ['delete_branch', '{\n  "repository": "harbor",\n  "name": "main",\n  "force": true,\n  "reason": "old",\n  "notify": false\n}'];

/** Connect's dialogs for `ctx.codemie` with a real layout and a real mouse: what comes into sight,
 *  what moves, and where a click lands. The tests with mini-dom.mjs have the rest. */
async function codemieChecks({ open, check, assert, shot, armed, theme }) {
  let page = null;
  let context = null;
  /** Lets hello's page ask, and gives Rust's answers: the facts, and what a closer look gives. */
  const ask = async (kind, facts, look) => {
    await page.setViewportSize({ width: 1000, height: 700 });
    await page.evaluate(([kind, facts, look]) => { window.__codemieAsk = { kind, facts: { ...facts, plugin: 'Hello' } }; window.__codemieLook = look; }, [kind, facts, look]);
    await page.frameLocator(FRAME).locator('[data-hello-review]').click();
    await page.waitForSelector(dialog);
  };
  /** A question about a mail that is cut short, and `more` other calls. */
  const askTools = (whole, cut, more) => ask('tools', {
    ...ANSWERS['tools:whole'],
    calls: [['send_mail', cut], ...Array.from({ length: more }, () => DELETE)].map(([tool, input], call) => ({ ...ANSWERS['tools:whole'].calls[0], call, tool, input, cut: call === 0 })),
  }, { input: whole });
  const refuse = async () => {
    await page.click(`${dialog} [data-refuse]`);
    await page.waitForSelector(dialog, { state: 'detached' });
  };
  /** The middle of an element, for clicks that stay on one spot whatever comes under it. */
  const spot = async selector => {
    const el = page.locator(`${dialog} ${selector}`).first();
    await el.scrollIntoViewIfNeeded();
    const { x, y, width, height } = await el.boundingBox();
    return [Math.round(x + width / 2), Math.round(y + height / 2)];
  };
  /** The `n`-th click of a quick row on one spot, as a browser counts them. */
  const again = async ([x, y], n) => {
    await page.mouse.move(x, y);
    await page.mouse.down({ clickCount: n });
    await page.mouse.up({ clickCount: n });
  };
  const nothingTicked = async what => {
    const ticked = await page.locator(`${dialog} .ws-check input`).evaluateAll(all => all.filter(el => el.checked).map(el => el.closest('label').innerText));
    assert(ticked.length === 0, `${what} ticked ${ticked.join(', ')}`);
  };
  /** How much of an element is in sight in the dialog, and how high it is. */
  const inSight = selector => page.locator(`${dialog} ${selector}`).first().evaluate(el => {
    const [r, b] = [el, el.closest('.ws-modal-body')].map(x => x.getBoundingClientRect());
    return [Math.round(Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top)), Math.round(r.height)];
  });

  await check(`${theme}: plugins: a click too many in a tools dialog ticks nothing`, async () => {
    ({ page, context } = await open({ theme, width: 1440, height: 900, hash: '#/settings/plugins' }));
    await installHello(page, armed);
    await page.click('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]');
    await page.frameLocator(FRAME).locator('h1:text("Hello page")').waitFor();

    // A long text: two presses of “Show more” finish it, the third and fourth are too many.
    const long = lines(1400);
    await askTools(long, long.slice(0, 2000), 1);
    await armed(page);
    await page.mouse.click(...await spot('[data-open="0"]'));
    await page.waitForSelector(`${dialog} [data-more]`);
    const box = page.locator(`${dialog} [data-call="0"]`);
    // The box is the lower of the two: once it is in sight, both stay where they are.
    const allow = await spot('[data-call="0"]');
    const more = await spot('[data-more]');
    for (let i = 0; i < 4; i++) await page.mouse.click(...more);
    assert((await page.locator(`${dialog} .ws-cm-more`).innerText()) === 'This is all of it.' && !(await box.isDisabled()), 'the text isn’t at its end');
    await nothingTicked('a click where “Show more” was');
    // The box is on now, and where it was; a click right after the text came is still none, and
    // what takes none looks off as long.
    assert(JSON.stringify(await spot('[data-call="0"]')) === JSON.stringify(allow), 'the box moved');
    const looks = early => page.evaluate(early => {
      const open = document.querySelector('.ws-modal[open]');
      if (early) open.arm();
      return Number(getComputedStyle(open.querySelector('[data-call="0"]').closest('label')).opacity);
    }, early);
    assert(await looks(true) < 0.6, 'the box doesn’t look off');
    await page.mouse.click(...allow);
    await nothingTicked('a click right after the text came');
    // Beside its words the box takes none at any time, and on them it does.
    await armed(page);
    assert(await looks(false) === 1, 'the box still looks off');
    await page.mouse.click(more[0], allow[1]);
    await nothingTicked('a click beside the words');
    await page.mouse.click(...allow);
    assert(await box.isChecked(), 'a click of its own ticks it');
    // The second of a double click takes it away again, and the third gives none.
    await again(allow, 2);
    await nothingTicked('a quick second click');
    await again(allow, 3);
    await nothingTicked('a quick third click');
    // “Refuse all” is a no: it waits for nothing.
    assert(await page.locator(`${dialog} [data-refuse]`).evaluate(el => 'still' in el.closest('dialog').dataset && getComputedStyle(el).opacity) === '1', '“Refuse all” looks off');
    await refuse();

    // A text that gets lower when all of it is there: the call below must not come under the pointer.
    for (const [width, height] of [[1000, 700], [480, 600], [1440, 900]]) {
      await askTools(lines(120), lines(30), 1);
      await page.setViewportSize({ width, height });
      await armed(page);
      const at = await spot('[data-open="0"]');
      await page.mouse.click(...at);
      await page.waitForTimeout(157);
      await page.mouse.click(...at);
      await page.waitForFunction(() => document.querySelector('.ws-modal[open] [data-call="0"]')?.disabled === false);
      await armed(page);
      await page.mouse.click(...at);
      await nothingTicked(`${width}x${height}: a second click on “Show all of it”`);
      await refuse();
    }
  });

  await check(`${theme}: plugins: what a yes to CodeMie rests on is in sight in the smallest window`, async () => {
    assert(page, 'no page from the check before');
    /** Which of these words aren't wholly in sight in the dialog that opened, before anybody scrolls. */
    const outOfSight = words => page.evaluate(words => {
      const body = document.querySelector('.ws-modal[open] .ws-modal-body');
      const view = body.getBoundingClientRect();
      const texts = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
      const seen = new Set();
      while (texts.nextNode()) {
        const node = texts.currentNode;
        for (const w of words) {
          const at = node.data.indexOf(w);
          if (at < 0) continue;
          const range = document.createRange();
          range.setStart(node, at);
          range.setEnd(node, at + w.length);
          const r = range.getBoundingClientRect();
          if (r.height > 0 && r.top >= view.top && r.bottom <= view.bottom && !node.parentElement.closest('.ws-cm-said')) seen.add(w);
        }
      }
      return words.filter(w => !seen.has(w));
    }, words);
    const paths = (n, dir) => Array.from({ length: n }, (_, i) => `${dir}/${'a long name of a folder/'.repeat(8)}${i}.md`);
    /** Every dialog with this name for all that others name, and the words of Connect's that have to be seen. */
    const dialogs = NAME => {
      const skill = {
        ...ANSWERS.skill_update, title: NAME, by: NAME, about: lines(40).slice(0, 1024), reads: paths(20, '~'), readsMore: 30, runs: Array.from({ length: 20 }, () => ({ start: 'x'.repeat(200), left: 900, end: 'y'.repeat(200) })), runsMore: 5,
        edited: paths(40, 'docs'), aside: paths(40, 'notes'), folders: paths(2, '~/.claude/skills'),
      };
      const call = { ...ANSWERS['tools:whole'].calls[0], helper: NAME, input: 'word '.repeat(2000) };
      return [
        // The most that it can hold: Rust has either `whole` or `later`.
        ['tools', 'tools', { ...ANSWERS['tools:whole'], assistant: NAME, chat: NAME, later: 'before', calls: [call, { ...call, call: 1 }] }, ['asks for your answer.', 'Calls without a tick are refused', 'Later tools of this answer may run without asking', 'not the stricter one you chose since.']],
        ['policy', 'policy', { ...ANSWERS.policy, assistant: NAME, chat: NAME }, ['also one that changes, sends or deletes something.', 'The same goes for what later messages bring along: skills, data sources, files, web search, code and making pictures.', 'It holds for later messages too', 'until you change it, clear the chat or sign out.']],
        ['clear', 'chat_clear', { ...ANSWERS.chat_clear, name: NAME }, ['in CodeMie too.', 'Newer ones go too.', 'Clearing also takes back each yes', 'You can’t undo this.']],
        ['delete', 'chat_delete', { ...ANSWERS.chat_delete, name: NAME }, ['and the chat itself', 'You can’t undo this.']],
        ['share', 'chat_share', { ...ANSWERS.chat_share, name: NAME }, ['Whoever has the link', 'with every message that is added later.', 'Connect can’t take the link back.']],
        ['identity', 'identity', { ...ANSWERS['identity:other'], name: NAME, email: NAME }, ['This is not the account you used in Connect last time.', 'Go on only if you just signed in with it yourself.', ' on ']],
        ['sign-out', 'sign_out', { ...ANSWERS.sign_out, name: NAME }, ['for every plugin that uses CodeMie.']],
        ['skill-update', 'skill_update', skill, ['with every right you give the agent.', 'This update changes what the skill tells your agent', 'The author added or changed 2 files that can run.', 'If you type a “!”', 'Claude Code may read 50 files it names',
          'The update deletes 2 files the author removed.', 'The update writes over 80 files of yours. Each is kept', 'It is written to:']],
        ['assistant-update', 'skill_update', { ...skill, kind: 'assistant', asks: false, runs: [], runsMore: 0, reads: [], readsMore: 0, files: ANSWERS.skill_update.files.slice(0, 1) }, ['tells your agent', 'Its author can change the assistant later', 'its tools run without asking you.', 'Connect writes one file', 'The update writes over 80 files']],
        ['skill-remove', 'skill_remove', { ...ANSWERS.skill_remove, title: NAME, folders: skill.folders, edited: skill.edited, others: skill.aside, more: 70 }, ['It stays in CodeMie.', 'Connect deletes the 3 files it wrote, also what you changed in them. You can’t undo this.', 'They are in each of these folders:']],
        ['skill-install', 'skill_install', { ...ANSWERS.skill_install, ...Object.fromEntries(['title', 'by', 'about', 'reads', 'readsMore', 'runs', 'runsMore'].map(key => [key, skill[key]])) }, ['with every right you give the agent.', '1 of its files can run as a program.', 'If you type a “!”', 'Claude Code may read 50 files it names']],
      ];
    };
    for (const [long, NAME] of Object.entries({ endless: ENDLESS, wide: WIDE })) for (const [name, kind, facts, words] of dialogs(NAME)) {
      await ask(kind, facts);
      const lost = await outOfSight(words);
      if (lost.length || theme === 'light') await shot(page, `plugins-${theme}-1000-yes-${name}-${long}`);
      assert(lost.length === 0, `${name}, ${long}: out of sight: ${lost.join(' | ')}`);
      await armed(page);
      if (kind === 'tools') {
        // “Let all tools run” stands below the calls: wherever its box is in sight, what it means is too.
        for (const [width, height] of [[1000, 700], [480, 600]]) {
          await page.setViewportSize({ width, height });
          const [boxes, bare] = await page.evaluate(() => {
            const body = document.querySelector('.ws-modal[open] .ws-modal-body');
            const box = body.querySelector('[data-whole]');
            const hint = document.getElementById(box.getAttribute('aria-describedby'));
            const view = body.getBoundingClientRect();
            const found = [0, 0];
            for (let y = body.scrollHeight - body.clientHeight; y >= 0; y -= 4) {
              body.scrollTop = y;
              const [b, h] = [box.closest('label'), hint].map(el => el.getBoundingClientRect());
              if (b.bottom <= view.top || b.top >= view.bottom) continue;
              found[0]++;
              if (h.height < 10 || h.top < view.top || h.bottom > view.bottom) found[1]++;
            }
            return found;
          });
          assert(boxes > 5 && bare === 0, `${width}x${height}: at ${bare} of ${boxes} places its box is in sight without its meaning`);
        }
        // At the end of the dialog the last tick moves neither box.
        await page.evaluate(() => { const body = document.querySelector('.ws-modal[open] .ws-modal-body'); body.scrollTop = body.scrollHeight; });
        const at = () => page.locator(`${dialog} [data-whole], ${dialog} [data-call="1"]`).evaluateAll(all => all.map(el => Math.round(el.closest('label').getBoundingClientRect().top)).join());
        await page.evaluate(() => document.querySelector('.ws-modal[open] [data-call="0"]').click());
        await armed(page);
        const before = await at();
        await page.evaluate(() => document.querySelector('.ws-modal[open] [data-call="1"]').click());
        assert(!await page.locator(`${dialog} [data-whole]`).isDisabled() && await at() === before, `the boxes went from ${before} to ${await at()}`);
        await refuse();
        continue;
      }
      // Nothing is chosen for the install yet. After a no the next question waits two seconds.
      const isOff = await page.locator(submit).isDisabled();
      await page.click(isOff ? `${dialog} .ws-modal-footer [data-modal-close]` : submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      if (isOff) await page.waitForTimeout(2100);
    }
  });

  await check(`${theme}: plugins: quick clicks in the install dialog all count, and the folders are seen before the yes`, async () => {
    assert(page, 'no page from the check before');
    const FOLDERS = ['~/.claude/skills/harbor-review', '~/.copilot/skills/harbor-review'];
    for (const [width, height] of [[1000, 700], [480, 600]]) {
      await ask('skill_install', ANSWERS.skill_install, { folders: FOLDERS, takes: null });
      await page.setViewportSize({ width, height });
      await armed(page);
      // The choices at the lower edge, so that the folders come up below it.
      await page.evaluate(() => {
        document.querySelector('.ws-modal[open] [value=project]').closest('label').scrollIntoView({ block: 'end' });
        document.querySelector('.ws-modal[open] .ws-modal-body').scrollTop += 10;
      });
      const [user, project, claude, copilot] = [await spot('[value=user]'), await spot('[value=project]'), await spot('[data-agent=claude]'), await spot('[data-agent=copilot]')];
      await page.mouse.click(...user);
      await page.mouse.click(...claude);
      await page.waitForTimeout(300);
      await page.mouse.click(...copilot);
      await page.mouse.click(...project);
      const chosen = () => page.locator(`${dialog} .ws-check input`).evaluateAll(all => all.filter(el => el.checked).map(el => el.dataset.agent || el.value).join(' '));
      assert(await chosen() === 'claude copilot project', `${width}x${height}: chosen are ${await chosen()}`);
      await page.waitForTimeout(150);
      await page.mouse.click(...user);
      assert(await chosen() === 'claude copilot user', `${width}x${height}: chosen are ${await chosen()}`);
      await page.waitForFunction(() => !document.querySelector('.ws-modal[open] [type=submit]').disabled);
      await armed(page);
      assert((await inSight('[data-part=folders]'))[0] <= 0, 'the page moved to the folders by itself');
      // The first press only shows them.
      await page.click(submit);
      const [seen, high] = await inSight('[data-part=folders]');
      assert(high > 40 && seen >= high - 1, `${width}x${height}: ${seen} of ${high} px of the folders are in sight`);
      if (width === 480) await shot(page, `plugins-${theme}-480-skill-folders`);
      // Nor is the second half of a slow double click a yes.
      await page.waitForTimeout(460);
      await again(await spot('[type=submit]'), 2);
      assert(await page.locator(dialog).count() === 1, `${width}x${height}: a slow double click installed it`);
      await armed(page);
      const before = await page.evaluate(() => window.__codemieSent.length);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      // The answer is on its way when the dialog goes; one of the round before doesn't count.
      const answer = await page.waitForFunction(from => window.__codemieSent.slice(from).find(([what]) => what === 'answer'), before);
      const [, { choice }] = await answer.jsonValue();
      assert(JSON.stringify(choice) === JSON.stringify({ name: 'harbor-review', agent: 'both', scope: 'user', folders: FOLDERS }), `${width}x${height}: the answer is ${JSON.stringify(choice)}`);
    }
  });

  await check(`${theme}: plugins: the install form stands still at its end`, async () => {
    assert(page, 'no page from the check before');
    const facts = { ...ANSWERS.skill_install, files: ANSWERS.skill_install.files.slice(0, 1) };
    await ask('skill_install', facts, { folder: '~/code/harbor', folders: ['~/code/harbor/.claude/skills/harbor-review', '~/code/harbor/.copilot/skills/harbor-review'], takes: 'your command /harbor-review' });
    await page.setViewportSize({ width: 1000, height: 560 });
    const drawn = () => page.waitForFunction(() => !document.querySelector('.ws-modal[open] [type=submit]').disabled);
    for (const choice of ['[data-agent=claude]', '[data-agent=copilot]', '[value=project]', '[data-folder]']) await page.mouse.click(...await spot(choice));
    await drawn();
    await page.evaluate(() => {
      const body = document.querySelector('.ws-modal[open] .ws-modal-body');
      body.scrollTop = body.scrollHeight;
      window.__codemieLook = { folders: ['~/.claude/skills/harbor-review'], takes: null };
    });
    const at = () => page.locator(`${dialog} [value=user]`).evaluate(el => {
      const [r, b] = [el.closest('label'), el.closest('.ws-modal-body')].map(x => x.getBoundingClientRect());
      return [r.left + 8, r.top + r.height / 2, b.top].map(Math.round);
    });
    const before = await at();
    assert(before[1] > before[2] + 8, `“All projects” is out of sight: ${before}`);
    await page.mouse.click(before[0], before[1]);
    await drawn();
    assert(JSON.stringify(await at()) === JSON.stringify(before), `the form went from ${before} to ${await at()}`);
    await shot(page, `plugins-${theme}-1000-skill-still`);
    await page.click(`${dialog} .ws-modal-footer [data-modal-close]`);
    await page.waitForSelector(dialog, { state: 'detached' });
  });

  await check(`${theme}: plugins: clicks that go on from before a dialog say no yes`, async () => {
    assert(page, 'no page from the check before');
    const frame = page.frameLocator(FRAME);
    const count = n => page.waitForFunction(n => document.querySelectorAll('.ws-modal[open]').length === n, n);
    /** How many yeses went to Rust, for CodeMie's question and for the skill. */
    const yeses = () => page.evaluate(() => [window.__codemieSent.filter(([what, { choice }]) => what === 'answer' && choice).length, window.__pluginSaid.filter(([what]) => what === 'skill').length]);
    const said = async (expected, what) => {
      // An answer is on its way when its dialog goes.
      await page.waitForTimeout(150);
      const got = await yeses();
      assert(JSON.stringify(got) === JSON.stringify(expected), `${what}: ${got} yeses, not ${expected}`);
    };
    let [codemie, skill] = await yeses();
    // The check before ended with a no: a question within two seconds of it is a no, too.
    await page.waitForTimeout(2100);

    // Somebody who waits and clicks once.
    await ask('policy', ANSWERS.policy);
    const main = await spot('[type=submit]');
    await armed(page);
    await page.mouse.click(...main);
    await count(0);
    await said([++codemie, skill], 'one click');

    // The window is busy as the dialog comes, for longer than the dialog waits: clicks made meanwhile,
    // and one right after the first frame, are for what stood there before.
    await page.evaluate(() => new MutationObserver((_, seen) => {
      if (!document.querySelector('.ws-modal[open]')) return;
      seen.disconnect();
      const end = performance.now() + 1500;
      while (performance.now() < end);
      window.__held = true;
    }).observe(document.body, { childList: true }));
    await frame.locator('[data-hello-review]').click();
    await page.waitForTimeout(600);
    await page.mouse.click(...main);
    await page.mouse.click(...main);
    assert(await page.evaluate(() => window.__held), 'the window wasn’t busy');
    assert(await page.locator(dialog).count() === 1, 'a click while the window was busy closed the dialog');
    await said([codemie, skill], 'clicks while the window was busy');
    await armed(page);
    await page.mouse.click(...main);
    await count(0);
    await said([++codemie, skill], 'one click after it was drawn');

    // The page puts its button where the dialog's will be, and gets clicks in a steady beat.
    for (const every of [200, 460]) {
      const at = await page.locator(FRAME).boundingBox();
      await frame.locator('[data-hello-review]').evaluate((el, [x, y]) => Object.assign(el.style, { position: 'fixed', zIndex: 9, left: `${x - 30}px`, top: `${y - 10}px` }), [main[0] - at.x, main[1] - at.y]);
      await page.mouse.click(...main);
      await count(1);
      for (let n = 2; n < 10; n++) {
        await page.waitForTimeout(every);
        await again(main, n);
      }
      assert(await page.locator(dialog).count() === 1, `a click every ${every} ms closed the dialog`);
      await said([codemie, skill], `a click every ${every} ms`);
      await armed(page);
      await page.mouse.click(...main);
      await count(0);
      await said([++codemie, skill], 'one click after a moment');
    }

    // No other question of a plugin comes over the one on screen.
    await frame.locator('[data-hello-twice=review]').click();
    await count(1);
    await frame.locator('#hello-out:has-text("Connect couldn’t ask you about /hello-notes: another question is open.")').waitFor();
    await page.evaluate(() => window.__emitNative('plugins:ask-address', { ask: 'a-1', plugin: 'Hello' }));
    await page.waitForFunction(() => window.__pluginSaid.some(([what, { ask, url }]) => what === 'address' && ask === 'a-1' && url === null));
    await count(1);
    await armed(page);
    await page.mouse.click(...await spot('[type=submit]'));
    await count(0);
    await said([++codemie, skill], 'the one on screen');

    // Nor does one that the page asks for only now: it waits until the other is answered.
    await frame.locator('[data-hello-twice=skill]').click();
    await count(1);
    await page.waitForTimeout(600);
    await count(1);
    assert((await page.locator(dialog).innerText()).includes('/hello-notes'), 'CodeMie’s question is over the skill’s');
    await armed(page);
    await page.mouse.click(...await spot('[type=submit]'));
    await page.waitForFunction(() => document.querySelector('.ws-modal[open]')?.innerText.includes('Let all tools run'));
    await said([codemie, ++skill], 'the skill, then CodeMie');
    await armed(page);
    await page.mouse.click(...await spot('[type=submit]'));
    await count(0);
    await said([++codemie, skill], 'CodeMie’s question after the skill’s');
    // The same under a box that Connect opens by itself, with a call made in the page meanwhile.
    await page.evaluate(() => window.__emitNative('plugins:ask-address', { ask: 'a-0', plugin: 'Hello' }));
    await count(1);
    await frame.locator('[data-hello-review]').evaluate(el => el.click());
    await page.waitForTimeout(300);
    await count(1);
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => document.querySelector('.ws-modal[open]')?.innerText.includes('Let all tools run'));
    await armed(page);
    await page.mouse.click(...await spot('[type=submit]'));
    await count(0);
    await said([++codemie, skill], 'CodeMie’s question after Connect’s box');

    // CodeMie's may still come over another that opened while Rust was at it: a double click on it is
    // no yes to the one below.
    await page.evaluate(() => { window.__codemieSlow = 700; });
    await frame.locator('[data-hello-twice=review]').click();
    await count(2);
    await page.evaluate(() => { window.__codemieSlow = 0; });
    await armed(page);
    const [below, above] = await page.evaluate(() => [...document.querySelectorAll('.ws-modal[open] [type=submit]')].map(el => {
      const r = el.getBoundingClientRect();
      return [r.x + r.width / 2, r.y + r.height / 2];
    }));
    await page.mouse.click(...above);
    await count(1);
    await again(below, 2);
    await page.waitForTimeout(100);
    await count(1);
    await said([++codemie, skill], 'a double click on the upper one');
    await armed(page);
    await page.mouse.click(...below);
    await count(0);
    await said([codemie, ++skill], 'one click on the lower one');
    await frame.locator('#hello-out:has-text("Added /hello-notes")').waitFor();

    // An address, typed and sent with Enter.
    await page.evaluate(() => window.__emitNative('plugins:ask-address', { ask: 'a-2', plugin: 'Hello' }));
    await count(1);
    await page.keyboard.type('https://example.com/notes');
    await armed(page);
    await page.keyboard.press('Enter');
    await count(0);
    await page.waitForFunction(() => window.__pluginSaid.some(([what, { ask, url }]) => what === 'address' && ask === 'a-2' && url === 'https://example.com/notes'));
  });

  await check(`${theme}: plugins: a text that was opened is in sight, and stays where it is read`, async () => {
    assert(page, 'no page from the check before');
    for (const more of [1, 2, 4]) {
      await askTools(lines(120), lines(30), more);
      await page.setViewportSize({ width: 480, height: 600 });
      await armed(page);
      // Looked at in the moment in which the call can be allowed.
      await page.evaluate(() => {
        const box = document.querySelector('.ws-modal[open] [data-call="0"]');
        new MutationObserver(() => {
          const [r, b] = [box.closest('.ws-cm-call').querySelector('.ws-cm-text'), box.closest('.ws-modal-body')].map(el => el.getBoundingClientRect());
          window.__seen ??= [Math.round(Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top)), Math.round(r.height)];
        }).observe(box, { attributes: true, attributeFilter: ['disabled'] });
        window.__seen = null;
      });
      await page.mouse.click(...await spot('[data-open="0"]'));
      await page.waitForFunction(() => window.__seen);
      const [seen, high] = await page.evaluate(() => window.__seen);
      assert(high > 100 && seen >= high - 1, `${more + 1} calls: ${seen} of ${high} px of the text are in sight`);
      if (more === 4) await shot(page, `plugins-${theme}-480-tools-opened`);
      await refuse();
    }

    // A text that comes late: somebody who went on to another call stays there, and ticks that one.
    await askTools(lines(120), lines(30), 4);
    await armed(page);
    await page.evaluate(() => { window.__codemieWait = 1200; });
    await page.mouse.click(...await spot('[data-open="0"]'));
    const fifth = await spot('[data-call="4"]');
    await page.waitForFunction(() => document.querySelector('.ws-modal[open] [data-call="0"]')?.disabled === false);
    await armed(page);
    await page.mouse.click(...fifth);
    const ticked = await page.locator(`${dialog} .ws-check input`).evaluateAll(all => all.filter(el => el.checked).map(el => el.dataset.call).join());
    assert(ticked === '4', `a click on call 5 ticked “${ticked}”`);
    await page.evaluate(() => { window.__codemieWait = 0; });
    await refuse();

    // At the end of a part “Show more” adds the next one below, and the lines somebody reads stay.
    const long = lines(1400);
    await askTools(long, long.slice(0, 2000), 1);
    await armed(page);
    await page.mouse.click(...await spot('[data-open="0"]'));
    await page.waitForSelector(`${dialog} [data-more]`);
    const place = () => page.locator(`${dialog} .ws-cm-text`).first().evaluate(el => [el.scrollTop, el.children[0].getBoundingClientRect().height].map(Math.round));
    await page.waitForTimeout(100);
    await page.locator(`${dialog} .ws-cm-text`).first().evaluate(el => { el.scrollTop = el.scrollHeight; });
    await page.waitForTimeout(100);
    const before = await place();
    await page.mouse.click(...await spot('[data-more]'));
    await page.waitForFunction(() => document.querySelectorAll('.ws-modal[open] .ws-cm-part').length === 2);
    await page.waitForTimeout(100);
    const after = await place();
    assert(before[0] > 1000 && JSON.stringify(after) === JSON.stringify(before), `the reader’s place went from ${before} to ${after}`);
    await refuse();

    // A file of a skill, its differences, and both of its texts.
    await ask('skill_update', ANSWERS.skill_update, { ...LOOKS.one, now: file(lines(60)), was: file(lines(50)) });
    await page.setViewportSize({ width: 480, height: 600 });
    await armed(page);
    assert((await page.locator(`${dialog} .ws-warning`).first().innerText()).includes('changes what the skill tells your agent'), 'nobody says that SKILL.md is another');
    const row = await spot('[data-file]');
    await page.mouse.click(...row);
    await page.waitForSelector(`${dialog} [data-both]`);
    let [seen, high] = await inSight('.ws-cm-open .ws-cm-text');
    assert(high > 100 && seen >= high - 1, `a file: ${seen} of ${high} px are in sight`);
    await page.mouse.click(...await spot('[data-both]'));
    await page.waitForSelector(`${dialog} [data-both]`, { state: 'detached' });
    [seen, high] = await inSight('.ws-cm-open .ws-cm-text');
    assert(high > 100 && seen >= high - 1, `both texts: ${seen} of ${high} px of the first are in sight`);
    await shot(page, `plugins-${theme}-480-skill-file`);
    await armed(page);
    await page.click(submit);
    await page.waitForSelector(dialog, { state: 'detached' });
  });

  await check(`${theme}: plugins: a page that takes the keyboard gets no key of a dialog`, async () => {
    assert(page, 'no page from the check before');
    await page.setViewportSize({ width: 1000, height: 700 });
    const frame = page.frameLocator(FRAME);
    const field = page.locator(`${dialog} input[name=url]`);
    const heard = () => frame.locator('#hello-heard').innerText();
    const url = 'https://codemie.example.com/harbor?key=1234567890';
    const inFrame = () => page.waitForFunction(() => document.activeElement?.matches('iframe[data-plugin-frame]'));
    await frame.locator('[data-hello-grab=""]').click();
    for (const ask of ['a-3', 'a-4']) {
      const before = await heard();
      await inFrame();
      await page.evaluate(ask => window.__emitNative('plugins:ask-address', { ask, plugin: 'Hello' }), ask);
      await page.waitForSelector(dialog);
      for (const key of url) {
        await page.keyboard.press(key);
        await page.waitForTimeout(13);
      }
      const [typed, got] = [await field.inputValue(), (await heard()).slice(before.length)];
      assert(typed === url && got === '', `the field has “${typed}”, the plugin heard “${got}”`);
      await page.keyboard.press('Escape');
      await page.waitForSelector(dialog, { state: 'detached', timeout: 2000 });
    }
    // No dialog, no guard: the page has the keyboard again.
    await inFrame();
    await page.keyboard.press('z');
    await frame.locator('#hello-heard').filter({ hasText: /z$/ }).waitFor({ timeout: 2000 });
    await frame.locator('[data-hello-grab=""]').click();

    // A page that gets around its shim is taken away; the dialog stays, and has the keyboard.
    await frame.locator('[data-hello-grab=around]').click();
    await inFrame();
    await page.evaluate(() => window.__emitNative('plugins:ask-address', { ask: 'a-5', plugin: 'Hello' }));
    await page.waitForSelector(dialog);
    await page.waitForSelector(FRAME, { state: 'detached', timeout: 3000 });
    await page.keyboard.type(url);
    assert(await field.inputValue() === url, `after the plugin was stopped the field has “${await field.inputValue()}”`);
    await page.keyboard.press('Escape');
    await page.waitForSelector(dialog, { state: 'detached', timeout: 2000 });
    await page.locator('.ws-plugin-missing', { hasText: 'Its plugin isn’t running: Connect stopped it, because it kept taking the keyboard from a dialog.' }).waitFor({ timeout: 3000 });
    await shot(page, `plugins-${theme}-stopped-for-the-keyboard`);
  });
  await context?.close().catch(() => {});
}

/** Adds the folder marketplace and installs hello, agreeing to every line of its sheet. */
/** `paged`: its client adds a page, whose name in the sidebar is waited for; `see` gets the offer and
 *  the consent dialog as each is there. */
async function installHello(page, armed, { paged = true, see = async () => {} } = {}) {
  await page.waitForSelector('[data-action="market-add"]');
  await page.click('[data-action="market-add"]');
  await page.waitForSelector(`${dialog} #market-source`);
  await page.click(`${dialog} [data-action="market-pick"]`);
  await page.waitForFunction(() => document.querySelector('#market-source')?.value === '/Users/qa/Plugins/acme-market');
  await page.click(submit);
  await page.waitForSelector('.ws-offer[data-plugin-id="hello"]');
  await page.click('.ws-offer[data-plugin-id="hello"] .ws-offer-open');
  await page.waitForSelector('#plugin-sheet');
  await see('.ws-plugin-detail', 'offer');
  await page.click('[data-action="plugin-install"]');
  await page.waitForSelector(`${dialog} #plugin-consent`);
  await see(dialog, 'consent');
  const boxes = page.locator(`${dialog} [name=agree]`);
  for (let i = 0; i < await boxes.count(); i++) await boxes.nth(i).check({ force: true });
  await armed(page);
  await page.click(submit);
  await page.waitForSelector(dialog, { state: 'detached' });
  if (paged) await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]', { timeout: 8000 });
}
