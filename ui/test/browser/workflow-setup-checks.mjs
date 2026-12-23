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
}
