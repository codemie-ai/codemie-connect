// Browser checks of plugins (DESIGN 7.3, Tasks 23–24), run by workspace-e2e.mjs with its MOCKED
// native bridge: add a marketplace, install the synthetic `hello` plugin
// (ui/test/fixtures/plugins/hello/), open its page and Settings section in its sandboxed frame,
// see plugin widgets and held messages on Today, and turn it off. Both themes; 1440, 1000 and
// 1680 px. It proves the window's side and the shim in a real browser, not native isolation (the
// native smoke `CODEMIE_PLUGIN_SMOKE=isolation` does that).
const dialog = '.ws-modal[open]';
const submit = `${dialog} .ws-modal-footer button[type=submit]`;
const FRAME = 'iframe[data-plugin-frame="hello"]';
const HOSTILE = '<img src=x onerror="window.__pwned=1">';

/** Records a plugin has put on Today before: a widget, an Inbox item, a delivery held as mail. */
export function pluginRecords(nowMs) {
  const at = Math.floor(nowMs / 1000) - 600;
  const item = (id, data) => ({ id, kind: 'plugin_item', source: `plugin:${data.plugin}`, revision: `r-${id}`, updatedAt: at, connectionId: null, workspaceId: null, data: { at, ...data } });
  return [
    { id: 'hello:greeting', kind: 'plugin_widget', source: 'plugin:hello', revision: 'r-greeting', updatedAt: at, connectionId: null, workspaceId: null, data: { type: 'widget', plugin: 'hello', pluginName: 'Hello', widget: 'greeting', kind: 'card', label: 'Hello greeting', at, data: { title: 'Hello', text: `A card from the host half ${HOSTILE}` } } },
    { id: 'hello:board', kind: 'plugin_widget', source: 'plugin:hello', revision: 'r-board', updatedAt: at, connectionId: null, workspaceId: null, data: { type: 'widget', plugin: 'hello', pluginName: 'Hello', widget: 'board', kind: 'page', label: 'Hello board', at, data: { text: `Drawn in its frame ${HOSTILE}` } } },
    item('github:inbox:review:7', { type: 'inbox', plugin: 'github', pluginName: 'GitHub', key: 'review:7', title: `Review “Fix the sync retry” ${HOSTILE}`, why: 'Priya asked you to review it this morning.', urgent: true, go: '', actions: [{ label: 'Approve', command: 'approve', args: { pr: 7 }, primary: true }] }),
    item('scheduler:held:1', { type: 'held_message', plugin: 'scheduler', pluginName: 'Scheduler', channel: 'mail', to: { self: true, address: 'taylor@example.com' }, subject: 'Monday plan', markdown: `Three things for this week:\n- Ship the plugin host\n- Review the sync retry\n- Book the review room ${HOSTILE}`, state: 'held', sent: false }),
    item('scheduler:card:3b1f', { type: 'delivery', plugin: 'scheduler', pluginName: 'Scheduler', to: 'mail', title: 'Monday plan', about: 'monday', markdown: 'Three things for this week', held: 'scheduler:held:1' }),
  ];
}

export async function pluginChecks({ open, check, assert, shot, quiet }) {
  const settle = page => page.waitForTimeout(250);
  const noOverflow = async (page, what) => {
    const overflow = await page.evaluate(() => Math.max(document.documentElement.scrollWidth - window.innerWidth, ...[...document.querySelectorAll('.ws-main, .ws-settings-panels')].map(el => el.scrollWidth - el.clientWidth)));
    assert(overflow <= 0, `${what} overflows by ${overflow}px`);
  };
  /** Brings the card into view for a picture, found and scrolled in one step: the read a save's
   *  `workspace:changed` asks for can redraw Today up to 300 ms later, between Playwright's two. */
  const showCard = page => page.evaluate(() => document.querySelector('.ws-plugins-card').scrollIntoView({ block: 'nearest' }));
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
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/settings/plugins', pluginRecords, features: true });
    // A plugin frame's own errors reach the console, which `open` collects.
    await page.addInitScript(() => {
      if (window.top !== window) window.addEventListener('error', e => console.error(`plugin frame error: ${e.message}`));
    });
    const frame = page.frameLocator(FRAME);

    await check(`${theme}: plugins: add a marketplace, install hello, open its page, turn it off`, async () => {
      await page.waitForSelector('[data-action="market-add"]');
      assert(await page.locator('.ws-settings-nav button[data-tab=plugins][aria-current=page]').count() === 1, 'Plugins tab current');
      await noOverflow(page, 'Plugins');
      // The built-ins, CodeMie's first: badged, fetchable, never removable.
      const markets = await page.evaluate(() => [...new Set([...document.querySelectorAll('[data-action="market-refresh"][data-market]')].map(b => b.dataset.market))]);
      assert(markets[0] === 'codemie' && markets[1] === 'onetest', `marketplaces: ${markets}`);
      for (const name of ['codemie', 'onetest']) {
        const row = page.locator(`.ws-market-row[data-market="${name}"]`);
        assert((await row.textContent()).includes('Built-in'), `${name} is badged Built-in`);
        assert(await page.locator(`[data-action="market-remove"][data-market="${name}"]`).count() === 0, `${name} can’t be removed`);
      }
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
      await shot(page, `plugins-${tag}-consent`);
      await boxes.nth(1).check({ force: true });
      assert(!(await page.locator(submit).isDisabled()), 'every line ticked');
      await page.waitForTimeout(450);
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
      // Quick capture over a plugin page (ask-capture § 9): ⌘N draws the bar above the plugin's
      // frame; the frame takes no click while it is open, so a click there closes the bar.
      await page.locator('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]').focus();
      await page.keyboard.press('ControlOrMeta+n');
      await page.waitForSelector('#ws-capture-host .ws-capture');
      const over = await page.evaluate(sel => {
        const bar = document.querySelector('.ws-capture').getBoundingClientRect();
        const f = document.querySelector(sel).getBoundingClientRect();
        const atCentre = document.elementFromPoint(bar.x + bar.width / 2, bar.y + bar.height / 2);
        const atBox = document.elementFromPoint(...(r => [r.x + 20, r.y + r.height / 2])(document.getElementById('capture-input').getBoundingClientRect()));
        return { overlaps: bar.top < f.bottom && bar.bottom > f.top && bar.left < f.right && bar.right > f.left, centre: !!atCentre?.closest('#ws-capture-host'), box: atBox?.id, focused: document.activeElement?.id, frame: { x: f.x, y: f.y, w: f.width, h: f.height } };
      }, FRAME);
      assert(over.overlaps, 'the bar lies over the frame');
      assert(over.centre && over.box === 'capture-input' && over.focused === 'capture-input', JSON.stringify(over));
      await shot(page, `plugins-${tag}-capture`);
      await page.mouse.click(over.frame.x + over.frame.w / 2, over.frame.y + over.frame.h - 40);
      await page.waitForSelector('#ws-capture-host', { state: 'detached' });
      assert(!(await page.evaluate(() => document.querySelector('.ws-plugin-layer').inert)), 'the frame takes clicks again');
      await frame.locator('[data-hello-greet]').click();
      await frame.locator('#hello-out .set-ok').waitFor();
      const greeting = await frame.locator('#hello-out').innerText();
      assert(greeting.trim() === 'Hello, Taylor <b>', `greeting shown as text: ${greeting}`);
      const calls = await page.evaluate(() => window.__pluginCalls);
      assert(calls.some(c => c.id === 'hello' && c.command === 'greet' && c.args?.name === 'Taylor <b>'), JSON.stringify(calls));
      assert(await page.locator('.ws-plugin-nav [aria-current=page][data-plugin-id="hello"]').count() === 1, 'its sidebar entry is current');
      await settle(page);
      await shot(page, `plugins-${tag}-page`);

      // A link in its page (ruling R41): Connect asks first in its own dialog, with the whole
      // address; Cancel opens nothing, Open asks native to open it (recorded by the stand-in).
      const LINK = 'https://example.com/hello?from=connect&x=1';
      await frame.locator('[data-hello-link]').click();
      await page.waitForSelector(`${dialog} .ws-link-confirm`);
      const asked = await page.locator(dialog).innerText();
      assert(asked.includes('Open this link?') && asked.includes(LINK) && asked.includes('Hello wants to open this address. It opens in your browser.'), asked);
      assert(await page.evaluate(() => document.activeElement?.matches('.ws-modal[open] [data-modal-close]') && document.activeElement.textContent === 'Cancel'), 'Cancel has the focus');
      await page.waitForTimeout(450);
      await shot(page, `plugins-${tag}-link`);
      await page.click(`${dialog} .ws-modal-footer [data-modal-close]`);
      await page.waitForSelector(dialog, { state: 'detached' });
      assert((await page.evaluate(() => window.__pluginOpened.length)) === 0, 'opened without the user’s Open');
      await frame.locator('[data-hello-link]').click();
      await page.waitForSelector(`${dialog} .ws-link-confirm`);
      await page.waitForTimeout(450);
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

      // Today: a plugin widget added in Customize, its data as text; From plugins with the
      // held message, never sent.
      await page.click('.ws-nav button[data-route=today]');
      await page.waitForSelector('.ws-plugins-card');
      const card = await page.locator('.ws-plugins-card').innerText();
      assert(card.includes('Not sent — Connect never sends for plugins'), 'held message note');
      assert(card.includes('<img src=x'), 'plugin text shown as text');
      await page.click('.ws-today-actions > [data-action="today-customize"]');
      await page.click('.ws-gallery [data-action="today-add"][data-id="plugin:hello:greeting"]');
      await page.waitForSelector('[data-tile="plugin:hello:greeting"]');
      await page.click('.ws-gallery [data-action="today-add"][data-id="plugin:hello:board"]');
      await page.waitForSelector('[data-tile="plugin:hello:board"]');
      await page.click('.ws-today-editbar [data-action="today-done"]');
      await page.waitForSelector('[data-widget="plugin:hello:greeting"]');
      assert((await page.locator('[data-widget="plugin:hello:greeting"]').innerText()).includes('A card from the host half'), 'widget data');
      // A page widget is drawn by its client half in its frame; Today shows the text of it.
      await page.waitForSelector('[data-widget="plugin:hello:board"] .ws-pw-page:has-text("Drawn in its frame")');
      assert(await page.locator('[data-widget="plugin:hello:board"] img').count() === 0, 'the drawn HTML is shown as text');
      assert(await page.evaluate(() => !window.__pwned), 'nothing a plugin gave ran');
      // The frames' widget text arrives in more than one render.
      await quiet(page);
      await showCard(page);
      await settle(page);
      await shot(page, `plugins-${tag}-today`);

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
        await showCard(page);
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

    // The plugin manager says a reload finished (native `plugins:reloaded`): the window reads the
    // installed list again, so a host half that didn't load shows without reopening Settings, and
    // one that loaded gets its frame back.
    let p = null;
    let c = null;
    let errs = [];
    await check(`${theme}: a finished plugin reload is shown without reopening Settings`, async () => {
      ({ page: p, context: c, errors: errs } = await open({ theme, width: 1440, height: 900, hash: '#/settings/plugins' }));
      await installHello(p);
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

  // A plugin's templates on its pages (plugin-templates § 4): read before installing, a plugin
  // with code and a file it can't use, a templates-only plugin installed and turned off. At the
  // window's narrowest (its minWidth, 1000 px) long instructions wrap inside the page.
  const NO_CODE = 'This plugin has no code and asks for no permissions.';
  const READS = new Set(['markets', 'installed', 'catalog', 'inspect', 'market_add', 'pick_folder', 'client_storage']);
  for (const [theme, width, height] of [['dark', 1440, 900], ['light', 1000, 760]]) {
    const tag = `${theme}-${width}`;
    const { page, context, errors } = await open({ theme, width, height, hash: '#/settings/plugins', templatePlugins: true, features: true });
    await check(`${tag}: plugin templates: read before installing, a bad file, install a templates-only plugin, turn it off`, async () => {
      await page.waitForSelector('[data-action="market-add"]');
      await page.click('[data-action="market-add"]');
      await page.waitForSelector(`${dialog} #market-source`);
      await page.click(`${dialog} [data-action="market-pick"]`);
      await page.waitForFunction(() => document.querySelector('#market-source')?.value === '/Users/qa/Plugins/acme-market');
      await page.click(submit);
      await page.waitForSelector('.ws-offer[data-plugin-id="standup"]');

      // Code, two templates and a file it can't use: Templates comes before What it asks for.
      await page.click('.ws-offer[data-plugin-id="standup"] .ws-offer-open');
      await page.waitForSelector('.ws-plugin-templates');
      await page.waitForSelector('#plugin-sheet');
      const before = await page.evaluate(() => !!(document.querySelector('.ws-plugin-templates').compareDocumentPosition(document.querySelector('#plugin-sheet')) & Node.DOCUMENT_POSITION_FOLLOWING));
      assert(before, 'Templates comes before What it asks for');
      const notes = page.locator('.ws-plugin-tpl', { hasText: 'Stand-up notes' });
      assert((await notes.innerText()).includes('Reads the meeting transcript and makes a document.'), await notes.innerText());
      const prep = page.locator('.ws-plugin-tpl', { hasText: 'Stand-up prep' });
      const prepText = await prep.textContent();
      for (const want of ['Automation', 'Weekdays at 09:15', 'Reads: Needs your reply, My commitments and notes.', 'Delivers to Today.']) assert(prepText.includes(want), `${want} in ${prepText}`);
      assert(!(await notes.locator('.ws-plugin-tpl-prompt').isVisible()), 'Read starts closed');
      await notes.locator('summary').click();
      const prompt = await notes.locator('.ws-plugin-tpl-prompt').innerText();
      assert(prompt === "From {{transcript}}, write each person's update and their blockers.", `instructions as text: ${prompt}`);
      const problem = await page.locator('.ws-plugin-tpl-problem').innerText();
      assert(problem.includes('templates/retro.json') && problem.includes('Its type isn\'t one Connect knows'), problem);
      assert(await page.locator('[data-action="plugin-install"][data-plugin-id="standup"]').count() === 1, 'it can still be installed');
      const ops = (await page.evaluate(() => window.__bridgeCalls)).map(([op]) => op).filter(op => !op.includes('_') || ['market_add', 'pick_folder', 'client_storage'].includes(op));
      assert(ops.includes('inspect') && ops.every(op => READS.has(op)), `only reads so far: ${ops}`);
      await noOverflow(page, 'standup’s page');
      await settle(page);
      await shot(page, `plugins-${tag}-templates-offer`);

      // Templates and no code: the sentence instead of an empty sheet; long instructions wrap.
      await page.click('[data-action="plugin-back"]');
      await page.waitForSelector('.ws-offer[data-plugin-id="team-kit"]');
      await page.click('.ws-offer[data-plugin-id="team-kit"] .ws-offer-open');
      await page.waitForSelector('.ws-plugin-templates');
      assert((await page.locator('#plugin-sheet').innerText()).trim() === NO_CODE, 'no code, nothing asked');
      const retro = page.locator('.ws-plugin-tpl', { hasText: 'Retro notes' });
      await retro.locator('summary').click();
      await retro.locator('.ws-plugin-tpl-prompt').waitFor();
      await noOverflow(page, 'long instructions');
      const wraps = await page.evaluate(() => [...document.querySelectorAll('.ws-plugin-tpl-prompt')].filter(el => el.offsetParent).every(el => el.scrollWidth <= el.clientWidth + 1));
      assert(wraps, 'the instructions wrap instead of scrolling sideways');
      await settle(page);
      await shot(page, `plugins-${tag}-templates-only`);
      await page.click('[data-action="plugin-install"][data-plugin-id="team-kit"]');
      await page.waitForSelector(`${dialog} #plugin-consent`);
      const body = await page.locator(`${dialog}`).innerText();
      assert(body.includes('Adds 2 templates.') && body.includes(NO_CODE), body);
      assert(await page.locator(`${dialog} .ws-consent-templates`).evaluate(el => !el.closest('#plugin-consent')), 'outside the permission list');
      assert(!(await page.locator(submit).isDisabled()), 'an empty sheet can be agreed to');
      await page.waitForTimeout(450);
      await shot(page, `plugins-${tag}-templates-consent`);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      const installs = (await page.evaluate(() => window.__bridgeCalls)).filter(([op]) => op === 'install').map(([, d]) => d);
      assert(installs.length === 1 && installs[0].id === 'team-kit' && installs[0].agreed.length === 0 && installs[0].sheetHash === 'kit0', JSON.stringify(installs));

      // Its own page: the same section, and links to where its templates are used.
      await page.click('[data-action="plugin-back"]');
      await page.click('.ws-plugin-row[data-plugin-id="team-kit"] .ws-plugin-open');
      await page.waitForFunction(() => location.hash === '#/settings/plugins/team-kit');
      await page.waitForSelector('.ws-plugin-templates [data-action="automations-tab"][data-tab="templates"]');
      assert(await page.locator('.ws-plugin-templates [data-action="settings-tab"][data-tab="meetings-templates"]').count() === 1, 'Note templates link');
      assert((await page.locator('.ws-plugin-detail').innerText()).includes('Weekly wins'), 'its templates listed');
      await noOverflow(page, 'team-kit’s page');
      await shot(page, `plugins-${tag}-templates-installed`);
      await page.click('.ws-plugin-templates [data-action="automations-tab"]');
      await page.waitForFunction(() => location.hash === '#/automations/templates');
      await page.locator('.ws-auto-template', { hasText: 'Weekly wins' }).waitFor();

      // Off: its templates aren't available, so the links go.
      await page.click('.ws-nav button[data-route=settings]');
      await page.click('.ws-settings-nav button[data-tab=plugins]');
      await page.click('.ws-plugin-row[data-plugin-id="team-kit"] .ws-plugin-open');
      await page.waitForSelector('.ws-plugin-templates');
      await page.locator('.ws-plugin-head .ws-switch').click();
      await page.waitForFunction(() => document.querySelector('.ws-plugin-templates')?.textContent.includes('Turn the plugin on to use its templates.'));
      assert(await page.locator('.ws-plugin-templates [data-action="automations-tab"], .ws-plugin-templates [data-tab="meetings-templates"]').count() === 0, 'no links while off');
      await shot(page, `plugins-${tag}-templates-off`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // A missing template (plugin-templates § 7): team-kit's Retro notes is the default, a rule's
  // template, a pin and what a summary automation makes. Off: the toast says all four and
  // Settings and Automations say "Not available"; on again: all four use it. Nothing the user
  // chose is rewritten: the only changing requests are the two set_enabled.
  const RETRO = 'plugin.team-kit.retro';
  const LOST = 'Team kit is off. Your default template isn’t available, so Connect uses Meeting notes. 1 rule uses your default template. 1 pinned tab is hidden. “Formal meeting summary” will skip its runs.';
  const usesRetro = s => {
    s.settings.meetings = { ...(s.settings.meetings || {}), defaultTemplate: RETRO, summaryTabs: [RETRO] };
    s.records.push({ id: 'r-retro', kind: 'meeting_rule', source: 'local', connectionId: null, workspaceId: 'personal', revision: 'r-retro', updatedAt: 1, data: { field: 'title', value: 'retro', template: RETRO, autoNotes: false, on: true, order: 9 } });
    s.records.find(r => r.kind === 'automation' && r.id === 'auto-summary').data.deliver.meetingSummary = RETRO;
  };
  for (const [theme, view] of [['dark', 'default'], ['light', 'compact']]) {
    const tag = `${theme}-${view}`;
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/settings/plugins', templatePlugins: true, features: true, meetings: true, automations: 'habits', settings: view === 'compact' ? { view: 'compact' } : null, patch: usesRetro });
    const tab = async id => {
      if (!await page.locator('.ws-settings-nav').count()) await page.click('.ws-nav button[data-route=settings]');
      await page.click(`.ws-settings-nav button[data-tab="${id}"]`);
      await settle(page);
    };
    const toAutomations = async () => { await page.click('.ws-nav button[data-route=automations]'); await settle(page); };
    const selectedText = sel => page.locator(sel).evaluate(el => el.selectedOptions[0]?.textContent);
    const selectedValue = sel => page.locator(sel).evaluate(el => el.value);
    const ruleSelect = '[data-rule="r-retro"] select[data-k="template"]';
    const summaryDeliver = '.ws-auto-row[data-automation="auto-summary"] .ws-auto-deliver';
    await check(`${tag}: a missing template says what it affects, and every choice uses it again when it is back`, async () => {
      await page.waitForSelector('[data-action="market-add"]');
      await page.click('[data-action="market-add"]');
      await page.waitForSelector(`${dialog} #market-source`);
      await page.click(`${dialog} [data-action="market-pick"]`);
      await page.waitForFunction(() => document.querySelector('#market-source')?.value === '/Users/qa/Plugins/acme-market');
      await page.click(submit);
      await page.waitForSelector('.ws-offer[data-plugin-id="team-kit"]');
      await page.click('.ws-offer[data-plugin-id="team-kit"] .ws-offer-open');
      await page.click('[data-action="plugin-install"][data-plugin-id="team-kit"]');
      await page.waitForSelector(`${dialog} #plugin-consent`);
      await page.waitForTimeout(450);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      await page.click('[data-action="plugin-back"]');
      await page.click('.ws-plugin-row[data-plugin-id="team-kit"] .ws-plugin-open');
      await page.waitForSelector('.ws-plugin-head .ws-switch');
      const mark = await page.evaluate(() => [window.__bridgeCalls.length, window.__writes.length]);

      // Off: the toast names all four.
      await page.locator('.ws-plugin-head .ws-switch').click();
      const off = page.locator('.ws-toast', { hasText: 'Team kit is off.' });
      await off.waitFor();
      const said = (await off.innerText()).trim();
      assert(said === LOST, `toast: ${said}`);
      await shot(page, `plugins-${tag}-template-missing-toast`);
      await tab('meetings-templates');
      await page.waitForSelector('select[aria-label="Default template"]');
      assert(await selectedValue('select[aria-label="Default template"]') === RETRO, 'the default is kept');
      assert(await selectedText('select[aria-label="Default template"]') === 'Not available. Using Meeting notes.', 'the default says so');
      assert(await page.locator(`.ws-ms-pins li[data-pin="${RETRO}"]`).count() === 0, 'the pin is hidden');
      await shot(page, `plugins-${tag}-template-missing-default`);
      await tab('meetings-rules');
      await page.waitForSelector(ruleSelect);
      assert(await selectedValue(ruleSelect) === RETRO, 'the rule is kept');
      assert(await selectedText(ruleSelect) === 'Not available. Using your default template.', 'the rule says so');
      assert(await selectedText('select[aria-label="Otherwise use"]') === 'Not available. Using Meeting notes.', 'Otherwise use says so');
      await shot(page, `plugins-${tag}-template-missing-rules`);
      await toAutomations();
      await page.waitForSelector(summaryDeliver);
      assert((await page.locator(summaryDeliver).innerText()).trim() === 'Note template not available', await page.locator(summaryDeliver).innerText());

      // On again: all four use it.
      await tab('plugins');
      await page.click('.ws-plugin-row[data-plugin-id="team-kit"] .ws-plugin-open');
      await page.waitForSelector('.ws-plugin-head .ws-switch');
      await page.locator('.ws-plugin-head .ws-switch').click();
      const on = page.locator('.ws-toast', { hasText: 'Team kit is on.' });
      await on.waitFor();
      assert((await on.innerText()).trim() === 'Team kit is on.', await on.innerText());
      await tab('meetings-templates');
      // The pins show in Default only: Compact hides them (spec 2026-12-03 § 1).
      if (view === 'compact') await page.waitForFunction(() => document.querySelector('select[aria-label="Default template"]')?.selectedOptions[0]?.textContent === 'Retro notes');
      else await page.waitForSelector(`.ws-ms-pins li[data-pin="${RETRO}"]`);
      assert(await page.locator('.ws-ms-pins').count() === (view === 'compact' ? 0 : 1), `${view}: the pins`);
      assert(await selectedText('select[aria-label="Default template"]') === 'Retro notes', 'the default uses it');
      await tab('meetings-rules');
      await page.waitForSelector(ruleSelect);
      assert(await selectedText(ruleSelect) === 'Retro notes', 'the rule uses it');
      assert(await page.locator(`${ruleSelect} optgroup[label="From plugins"] option[value="${RETRO}"]`).count() === 1, 'under From plugins');
      await toAutomations();
      await page.waitForSelector(summaryDeliver);
      assert((await page.locator(summaryDeliver).innerText()).trim() === 'Retro notes', await page.locator(summaryDeliver).innerText());

      const [calls, writes] = await page.evaluate(([c, w]) => [window.__bridgeCalls.slice(c), window.__writes.slice(w)], mark);
      const PLUGIN_CHANGES = new Set(['install', 'update', 'set_enabled', 'remove', 'signin', 'signout', 'set_setting', 'set_addresses', 'market_add', 'market_remove', 'market_refresh', 'registry_reset']);
      const changing = calls.map(([op]) => op).filter(op => PLUGIN_CHANGES.has(op));
      assert(JSON.stringify(changing) === '["set_enabled","set_enabled"]', `plugin changes: ${changing}`);
      // Opening Automations marks its menu bar count seen (`menu_bar_seen`); nothing else is written.
      const changed = writes.filter(op => op !== 'menu_bar_seen');
      assert(changed.length === 0, `workspace writes: ${changed}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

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

      await page.waitForTimeout(450);
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="obsidian"]', { timeout: 8000 });
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}

/** Adds the folder marketplace and installs hello, agreeing to every line of its sheet. */
async function installHello(page) {
  await page.waitForSelector('[data-action="market-add"]');
  await page.click('[data-action="market-add"]');
  await page.waitForSelector(`${dialog} #market-source`);
  await page.click(`${dialog} [data-action="market-pick"]`);
  await page.waitForFunction(() => document.querySelector('#market-source')?.value === '/Users/qa/Plugins/acme-market');
  await page.click(submit);
  await page.waitForSelector('.ws-offer[data-plugin-id="hello"]');
  await page.click('.ws-offer[data-plugin-id="hello"] .ws-offer-open');
  await page.waitForSelector('#plugin-sheet');
  await page.click('[data-action="plugin-install"]');
  await page.waitForSelector(`${dialog} #plugin-consent`);
  const boxes = page.locator(`${dialog} [name=agree]`);
  for (let i = 0; i < await boxes.count(); i++) await boxes.nth(i).check({ force: true });
  await page.waitForTimeout(450);
  await page.click(submit);
  await page.waitForSelector(dialog, { state: 'detached' });
  await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="hello"]', { timeout: 8000 });
}
