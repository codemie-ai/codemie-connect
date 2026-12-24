// Browser checks of the setup screen of a workflow that follows Teams channels
// (2026-12-23-workflow-clarity): the description with the preview under it, the settings beside
// them, the sentence in the footer; each setting changed by keyboard, wide and narrow, both themes.
// Runs with the workflow editor's checks (`WORKSPACE_E2E_ONLY=workflow-editor`).
import { join } from 'node:path';

const PANEL = '.ws-modal[open].ws-auto-panel';
const ASK = '.ws-modal[open]:not(.ws-auto-panel)';

export async function workflowSetupChecks({ open, check, assert, settled, OUT, calls }) {
  const setup = async ({ width = 1440, height = 900, theme = 'dark', clientFlow = true, id = 'auto-clients' } = {}) => {
    const t = await open({ theme, width, height, hash: '#/automations', clientFlow, automations: true });
    const { page } = t;
    await page.waitForSelector('.ws-page-automations .ws-automations');
    await page.click('[data-action="dock-tab"][data-tab="auto-list"]');
    await page.waitForSelector(`[data-automation="${id}"]`);
    for (let attempt = 0; ; attempt++) {
      await settled(page);
      await page.click(`.ws-link-title[data-action="automation-edit"][data-id="${id}"]`);
      try { await page.waitForSelector(`${PANEL} .ws-auto-setup`, { timeout: 3000 }); break; } catch (err) { if (attempt >= 2) throw err; }
    }
    await page.waitForSelector(`${PANEL} .ws-auto-preview-row`);
    await page.waitForTimeout(400); // the panel's fade-in
    const shot = name => page.screenshot({ path: join(OUT, `workflow-setup-${name}.png`) });
    return { ...t, shot, focused: () => page.evaluate(() => document.activeElement?.id || document.activeElement?.dataset?.action || document.activeElement?.tagName) };
  };
  /** Nothing scrolls sideways, and the footer stays in the panel. */
  const fits = page => page.evaluate(sel => {
    const panel = document.querySelector(sel);
    const bad = [];
    for (const cls of ['.ws-auto-setup-scroll', '.ws-auto-setup-side', '.ws-auto-setup-people', '.ws-auto-footer', '.ws-auto-setup-editor']) {
      const el = panel.querySelector(cls);
      if (el && el.scrollWidth > el.clientWidth + 1) bad.push(`${cls} ${el.scrollWidth}>${el.clientWidth}`);
    }
    const [p, f] = [panel.getBoundingClientRect(), panel.querySelector('.ws-auto-footer').getBoundingClientRect()];
    if (f.bottom > p.bottom + 1 || f.top < p.top) bad.push(`footer at ${f.top}-${f.bottom} of ${p.top}-${p.bottom}`);
    for (const b of panel.querySelectorAll('.ws-auto-footer .ws-btn')) if (b.offsetParent && b.scrollWidth > b.clientWidth + 1) bad.push(`button ${b.textContent}`);
    return bad;
  }, PANEL);

  for (const theme of ['dark', 'light']) {
    for (const [name, width, height] of [['wide', 1440, 900], ['1000', 1000, 640], ['narrow', 600, 800]]) {
      await check(`workflow-setup (${theme}, ${name}): the screen, the team and the channels fit`, async () => {
        const { page, context, errors, shot } = await setup({ theme, width, height });
        assert((await fits(page)).length === 0, `overflow: ${await fits(page)}`);
        await shot(`${theme}-${name}`);
        const box = async sel => page.locator(`${PANEL} ${sel}`).boundingBox();
        const [main, side, preview] = [await box('.ws-auto-setup-main'), await box('.ws-auto-setup-side'), await box('.ws-auto-setup-preview')];
        assert(preview.y >= main.y + main.height - 1, 'the preview is under the description');
        if (width >= 1000) assert(side.x >= main.x + main.width - 1, 'the settings are beside the description');
        else assert(side.y >= main.y + main.height - 1 && preview.y >= side.y + side.height - 1, 'one column: description, settings, preview');
        for (const part of ['team', 'channels']) {
          await page.click(`${PANEL} #auto-setup-${part}-open`);
          await page.waitForSelector(`${PANEL} #auto-setup-${part} .ws-auto-setup-editor`);
          assert((await fits(page)).length === 0, `${part}: overflow ${await fits(page)}`);
          await shot(`${theme}-${name}-${part}`);
        }
        assert(errors.length === 0, errors.join(' | '));
        await context.close();
      });
    }
  }

  /** Tab from the focused control until `selector` has the focus, at most `limit` times. */
  const tabTo = async (page, selector, limit = 60) => {
    for (let i = 0; i < limit; i++) {
      if (await page.evaluate(sel => !!document.activeElement?.matches(sel), selector)) return true;
      await page.keyboard.press('Tab');
    }
    return false;
  };
  const asked = async page => (await calls(page, 'automation_preview')).at(-1);
  const heading = page => page.textContent(`${PANEL} #auto-preview-title`);

  for (const [name, width, height] of [['1000 px', 1000, 640], ['600 px', 600, 800]]) {
    await check(`workflow-setup (${name}): every setting is reached and changed by keyboard, and the preview follows`, async () => {
      const { page, context, errors } = await setup({ width, height });
      const key = k => page.keyboard.press(k);
      await page.focus(`${PANEL} .ws-auto-words>summary`);
      // The channels: open, change the rule's text, close; the focus comes back to the setting.
      assert(await tabTo(page, '#auto-setup-channels-open'), 'Tab reaches Channels');
      await key('Enter');
      await page.waitForSelector(`${PANEL} #auto-rule-0-text`);
      assert(await tabTo(page, '#auto-rule-0-text'), 'Tab reaches the rule');
      await key('ArrowRight'); // Tab selected the text
      await page.keyboard.type('zz');
      await page.waitForFunction(sel => /No channel matches/.test(document.querySelector(`${sel} [data-setup-text="channels"]`).textContent), PANEL);
      await page.waitForFunction(sel => /no channel matches/.test(document.querySelector(`${sel} #auto-preview`).textContent), PANEL);
      assert(await page.inputValue(`${PANEL} #auto-rule-0-text`) === 'supportzz' && await page.evaluate(() => document.activeElement.id) === 'auto-rule-0-text', 'typing keeps the field');
      assert(/no channel matches/i.test(await page.textContent(`${PANEL} #auto-say`)), 'the sentence follows');
      await key('Backspace');
      await key('Backspace');
      await page.waitForFunction(sel => /see 4 conversations/.test(document.querySelector(`${sel} #auto-preview-title`).textContent), PANEL);
      await page.focus(`${PANEL} #auto-setup-channels-open`);
      await key('Enter');
      await page.waitForSelector(`${PANEL} #auto-setup-channels .ws-auto-setup-editor`, { state: 'detached' });
      assert(await page.evaluate(() => document.activeElement.id) === 'auto-setup-channels-open', 'closing gives the focus back');
      // The team: open, find a person, add them.
      assert(await tabTo(page, '#auto-setup-team-open'), 'Tab reaches Add people');
      await key('Enter');
      assert(await tabTo(page, '#auto-setup-find'), 'Tab reaches the search');
      await page.keyboard.type('lena');
      assert(await page.locator(`${PANEL} #auto-setup-people [data-card]`).count() === 1, 'one card found');
      await key('Enter');
      await page.waitForTimeout(200);
      assert(await page.locator(PANEL).count() === 1 && (await calls(page, 'automation_save')).length === 0, 'Enter in the search saves nothing');
      assert(await tabTo(page, '#auto-setup-people [data-id="u-lena"]'), 'Tab reaches the card');
      await key('Space');
      await page.waitForSelector(`${PANEL} #auto-setup-people [data-id="u-lena"][aria-pressed="true"]`);
      assert(await page.evaluate(() => document.activeElement.dataset.id) === 'u-lena', 'the card keeps the focus');
      await page.waitForFunction(sel => /see 3 conversations/.test(document.querySelector(`${sel} #auto-preview-title`).textContent), PANEL);
      // The time limit and the notifications.
      assert(await tabTo(page, '#auto-setup-limit-960'), 'Tab reaches the limit');
      await key('Space');
      await page.waitForSelector(`${PANEL} #auto-setup-limit-960[aria-pressed="true"]`);
      assert(await page.evaluate(() => document.activeElement.id) === 'auto-setup-limit-960', 'the limit keeps the focus');
      assert(await tabTo(page, '#auto-setup-alerts-on'), 'Tab reaches the notifications');
      await key('Space');
      await page.waitForFunction(sel => /no notifications/.test(document.querySelector(`${sel} #auto-say`).textContent), PANEL);
      await page.waitForTimeout(400);
      const draft = (await asked(page)).automation.track;
      assert(draft.limitMins === 960 && draft.alertsOff === true && draft.ourSide.length === 3, `asked with the draft: ${JSON.stringify(draft)}`);
      assert((await asked(page)).refresh === false, 'an edit reads nothing again');
      // Advanced and back, then a conversation set aside.
      assert(await tabTo(page, '#auto-setup-advanced'), 'Tab reaches Advanced');
      await key('Enter');
      await page.waitForSelector(`${PANEL} .ws-auto-rail [role="listbox"]`);
      assert(await page.locator(`${PANEL} #auto-track-limit`).inputValue() === '960', 'the steps hold the same draft');
      await page.click(`${PANEL} [data-action="automation-view"][data-view="sentence"]`);
      await page.waitForSelector(`${PANEL} .ws-auto-setup`);
      assert(await tabTo(page, '[data-action="automation-setup-aside"]'), 'Tab reaches Not a client question');
      await key('Enter');
      await page.waitForFunction(sel => /see 2 conversations/.test(document.querySelector(`${sel} #auto-preview-title`).textContent), PANEL);
      assert(/1 not a client question/.test(await page.textContent(`${PANEL} #auto-preview`)), 'it folds with an Undo');
      assert((await calls(page, 'automation_save')).length === 0, 'nothing saved');
      assert((await fits(page)).length === 0, `overflow: ${await fits(page)}`);
      assert(errors.length === 0, errors.join(' | '));
      await context.close();
    });
  }

  await check('workflow-setup: a slowdown names the channels, and an empty team blocks Turn on with the reason', async () => {
    const { page, context, errors, shot } = await setup({ clientFlow: { enabled: false } });
    await page.evaluate(() => {
      window.__preview = null;
      const p = { days: 14, notChecked: [], people: [], conversations: [], retryAt: Math.floor(Date.now() / 1000) + 120,
        channels: ['Northwind', 'Harbor Bank', 'Veldt Energy'].map((n, i) => ({ id: `team-delivery:chan-${i}`, label: `Client Delivery · #${n} support`, state: i ? 'missing' : 'ok', ...(i ? { reason: 'throttled' } : {}) })) };
      window.__preview = p;
    });
    await page.click(`${PANEL} #auto-preview-refresh`);
    await page.waitForSelector(`${PANEL} .ws-auto-preview-missing`);
    const preview = await page.textContent(`${PANEL} #auto-preview`);
    assert(/Harbor Bank/.test(preview) && /slow down/.test(preview) && !/Every client has an answer/.test(preview), preview);
    const turn = page.locator(`${PANEL} [data-turn]`);
    assert(await turn.isEnabled(), 'it can be turned on');
    for (const id of ['u-mira', 'u-tom']) await page.click(`${PANEL} .ws-auto-setup-chip[data-id="${id}"]`);
    assert(await turn.isDisabled(), 'no team, no Turn on');
    assert(/Add someone from your team/.test(await page.textContent(`#${await turn.getAttribute('aria-describedby')}`)), 'the reason is beside it');
    await shot('blocked');
    await page.click(`${PANEL} .ws-auto-footer [type="submit"]`);
    await page.waitForSelector(PANEL, { state: 'detached' });
    assert((await calls(page, 'automation_save')).at(-1).enabled === false, 'saving it off still works');
    // The list's switch refuses it too, and springs back.
    await page.locator('[data-automation="auto-clients"] input[role="switch"]').click({ force: true });
    await page.waitForFunction(() => [...document.querySelectorAll('.ws-toast')].some(t => /stays off/.test(t.textContent)));
    assert(/stays off\. Add someone/.test((await page.locator('.ws-toast').allTextContents()).join(' ')), 'the toast says why');
    assert(!(await page.locator('[data-automation="auto-clients"] input[role="switch"]').isChecked()), 'the switch springs back');
    assert(errors.length === 0, errors.join(' | '));
    await context.close();
  });

  await check('workflow-setup: Turn on saves it on; a workflow on that matches no channel says so in its row', async () => {
    const { page, context } = await setup({ clientFlow: { enabled: false } });
    await page.click(`${PANEL} [data-ask]`);
    await page.waitForFunction(sel => /see 3 conversations/.test(document.querySelector(`${sel} #auto-preview-title`).textContent), PANEL);
    await page.click(`${PANEL} [data-turn]`);
    await page.waitForSelector(PANEL, { state: 'detached' });
    const saved = (await calls(page, 'automation_save')).at(-1);
    assert(saved.enabled === true && saved.track.ourSide.some(p => p.userId === 'u-lena'), 'on, with the person added');
    await context.close();
    const gone = await open({ hash: '#/automations', clientFlow: { trigger: { kind: 'event', event: 'channel_message', channelPatterns: [{ teams: ['team-delivery'], match: 'is', text: 'gone' }] } } });
    await gone.page.click('[data-action="dock-tab"][data-tab="auto-list"]');
    await gone.page.waitForSelector('[data-automation="auto-clients"] .ws-auto-nomatch');
    await gone.page.screenshot({ path: join(OUT, 'workflow-setup-row.png') });
    await gone.context.close();
  });

  await check('workflow-setup: a blank workflow starts with the description and moves to this screen once its settings are filled in', async () => {
    const { page, context, errors } = await open({ hash: '#/automations', clientFlow: true });
    await page.click('[data-action="dock-tab"][data-tab="auto-list"]');
    await page.waitForSelector('[data-automation="auto-clients"]');
    await settled(page);
    await page.click('[data-action="automation-new"]');
    await page.waitForSelector(`${PANEL} #auto-describe`);
    await page.waitForFunction(() => document.activeElement?.id === 'auto-describe');
    await page.waitForTimeout(400);
    assert((await fits(page)).length === 0, `overflow: ${await fits(page)}`);
    assert(await page.locator(`${PANEL} [data-turn]`).isHidden() && await page.locator(`${PANEL} #auto-preview`).count() === 0, 'nothing to turn on or preview yet');
    await page.screenshot({ path: join(OUT, 'workflow-setup-blank.png') });
    await page.evaluate(() => {
      const { id: _, ...flow } = { ...window.__clientFlow, id: '' };
      window.__describe = { automation: { ...flow, id: '', enabled: false }, baseTemplate: 'client-support', unresolved: [{ field: 'track.ourSide', said: 'Lena', hint: 'Which Lena is on your team?' }], people: [], teamsPeople: [] };
    });
    await page.keyboard.type('Watch client channels and show me who waits.');
    await page.click(`${PANEL} [data-action="automation-build"]`);
    await page.waitForSelector(`${PANEL} .ws-auto-preview-row`);
    assert(await page.inputValue(`${PANEL} #auto-describe`) === 'Watch client channels and show me who waits.', 'the words stay');
    assert(/Which Lena is on your team\?/.test(await page.textContent(`${PANEL} .ws-auto-setup-asks`)), 'what it could not work out');
    assert(/Create and turn on/.test(await page.textContent(`${PANEL} [data-turn]`)), 'ready to turn on');
    await page.waitForTimeout(400);
    await page.screenshot({ path: join(OUT, 'workflow-setup-described.png') });
    assert(errors.length === 0, errors.join(' | '));
    await context.close();
  });

  for (const [name, theme, width, height] of [['dark', 'dark', 1440, 900], ['light', 'light', 1440, 900], ['narrow', 'dark', 600, 800]]) {
    await check(`workflow-setup (mail, ${name}): the draft's parts open their forms, and it is tested without saving`, async () => {
      const { page, context, errors } = await open({ theme, width, height, hash: '#/automations' });
      await page.click('[data-action="dock-tab"][data-tab="auto-list"]');
      await page.waitForSelector('.ws-auto2-template');
      await settled(page);
      await page.click('[data-action="automation-template"][data-id="budget-requests"]');
      await page.waitForSelector(`${PANEL} #auto-say`);
      await page.waitForTimeout(400);
      await page.click(`${PANEL} #auto-say-match`);
      await page.waitForSelector(`${PANEL} #auto-step-match:not([hidden])`);
      await page.fill(`${PANEL} #auto-senders`, '@example.test');
      await page.waitForFunction(sel => /from @example\.test/.test(document.querySelector(`${sel} #auto-say`).textContent), PANEL);
      assert(await page.evaluate(() => document.activeElement.id) === 'auto-senders', 'typing keeps the field');
      await page.waitForSelector(`${PANEL} #auto-test-run-m-t1`);
      assert((await fits(page)).length === 0, `overflow: ${await fits(page)}`);
      await page.screenshot({ path: join(OUT, `workflow-setup-mail-${name}.png`) });
      const scrolled = () => page.evaluate(() => document.querySelector('#auto-setup-scroll').scrollTop);
      await page.evaluate(() => { const el = document.querySelector('#auto-setup-scroll'); el.scrollTop = el.scrollHeight; });
      const at = await scrolled();
      await page.evaluate(() => document.querySelector('#auto-say-do').click());
      await page.waitForSelector(`${PANEL} #auto-step-do:not([hidden])`);
      assert(Math.abs(await scrolled() - at) < 200 || width < 1000, `picking a part moved the page from ${at} to ${await scrolled()}`);
      const before = await scrolled();
      await page.evaluate(() => document.querySelector('#auto-test-run-m-t1').click());
      await page.waitForSelector(`${PANEL} #auto-test-stop`);
      assert(Math.abs(await scrolled() - before) < 60, `starting a test moved the page from ${before} to ${await scrolled()}`);
      await page.waitForSelector(`${PANEL} #auto-test-result`);
      assert(/nothing was sent or saved/.test(await page.textContent(`${PANEL} #auto-test-result`)), 'says it was a test');
      assert((await calls(page, 'automation_save')).length === 0, 'nothing is saved');
      assert((await fits(page)).length === 0, `result: overflow ${await fits(page)}`);
      await page.waitForTimeout(200);
      await page.screenshot({ path: join(OUT, `workflow-setup-mail-${name}-tested.png`) });
      assert(errors.length === 0, errors.join(' | '));
      await context.close();
    });
  }

  await check('workflows switch: off in Settings hides and keeps them, on brings them back', async () => {
    const { page, context, errors } = await open({ hash: '#/settings/general', clientFlow: true, automations: true });
    const toggle = '[data-action="setting-toggle"][data-key="workflows"]';
    const flip = async () => {
      await page.waitForSelector(toggle, { state: 'attached' });
      await settled(page);
      await page.evaluate(sel => document.querySelector(sel).click(), toggle);
    };
    await flip();
    await page.waitForFunction(() => /kept, paused/.test(document.body.textContent));
    await page.locator(toggle).evaluate(el => el.closest('.ws-card').scrollIntoView({ block: 'center' }));
    await page.screenshot({ path: join(OUT, 'workflows-switch-off.png') });
    const tabs = () => page.$$eval('[data-action="dock-tab"]', els => els.map(el => el.dataset.tab));
    await page.evaluate(() => { location.hash = '#/automations/workflows'; });
    await page.waitForSelector('.ws-page-automations .ws-automations');
    assert(!(await tabs()).some(t => ['auto-list', 'auto-reports'].includes(t)) && (await tabs()).includes('auto-rules'), `tabs: ${await tabs()}`);
    assert(await page.locator('[data-action="automation-new"]').count() === 0, 'New workflow is gone');
    await page.waitForTimeout(200);
    await page.screenshot({ path: join(OUT, 'workflows-off-automations.png') });
    await page.evaluate(() => { location.hash = '#/settings/general'; });
    await flip();
    await page.waitForFunction(() => !/kept, paused/.test(document.body.textContent));
    await page.evaluate(() => { location.hash = '#/automations/workflows'; });
    await page.waitForSelector('[data-automation="auto-clients"]');
    assert((await tabs()).includes('auto-reports'), 'both sections are back');
    assert(errors.length === 0, errors.join(' | '));
    await context.close();
  });

  await check('workflows switch: a link to a section opens it on start, on or off', async () => {
    for (const [hash, workflows, tab] of [['workflows', true, 'auto-list'], ['runs', true, 'auto-runs'], ['workflows', false, 'auto-catchup'], ['runs', false, 'auto-runs']]) {
      const { page, context, errors } = await open({ hash: `#/automations/${hash}`, automations: true, workflows });
      await page.waitForSelector('.ws-page-automations .ws-automations');
      await settled(page);
      const active = await page.$$eval('[data-action="dock-tab"][aria-selected="true"]', els => els.map(el => el.dataset.tab));
      assert(active.includes(tab), `${hash}, workflows ${workflows}: ${active}`);
      assert(errors.length === 0, errors.join(' | '));
      await context.close();
    }
  });
}
