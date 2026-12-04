// Browser checks of Connect's own update, run by workspace-e2e.mjs with its MOCKED native bridge:
// `updates_status` answers with the `updates` scenario's `app` fields and `installable` over its
// usual answer, `check_for_update` offers `updates.app.latest` when it isn't the running 2.2.0, and
// `download_and_install` waits for `__updateProgress(percent)` and `__updateFail(sentence)`. It
// proves the window's side (What's new once, the progress text, the refusals' sentences), never
// the download, the signature check or the swap, which Rust's tests cover.

const TITLE = "What's new in CodeMie Connect 2.2.0";
const NOTES = '## Faster settings\n- **Check now** always checks.\n- Updates show their progress, as of [10:30].\n\n<img src="x" onerror="window.__injected = 1">';
const BUSY = 'Connect is installing CodeMie tools. Update when that finishes.';
const UNSIGNED = "This copy of Connect isn't signed, so it can't update itself. Download 2.3.0 from the releases page.";

export async function updateChecks({ open, check, assert, shot }) {
  const shown = page => page.evaluate(() => localStorage.getItem('codemie.app.whatsNewShown'));
  const row = page => page.locator('.ws-setting-row:has(strong:text-is("Application updates")) .ws-setting-copy p');

  for (const theme of ['dark', 'light']) {
    await check(`${theme} updates: What's new opens once after an update`, async () => {
      // The last check (before the update) read 2.2.0's notes; 2.2.0 runs now.
      const { page, context, errors } = await open({ theme, updates: { app: { current: '2.2.0', latest: '2.2.0', notes: NOTES } } });
      const sheet = page.locator('.ws-modal[open]').filter({ has: page.locator('h2', { hasText: TITLE }) });
      await sheet.waitFor();
      const text = await sheet.locator('.ws-md').innerText();
      assert(text.includes('Faster settings') && text.includes('Check now always checks.'), `the notes: ${text}`);
      assert(await sheet.locator('.ws-md h3:text-is("Faster settings")').count() === 1, 'the heading is not drawn');
      assert(await sheet.locator('.ws-md strong:text-is("Check now")').count() === 1, 'the bold text is not drawn');
      assert(await sheet.locator('.ws-md button').count() === 0, 'a time in the notes became a transcript button');
      assert(await sheet.locator('.ws-md img').count() === 0 && !(await page.evaluate(() => window.__injected)), 'the notes put markup into the page');
      assert(await shown(page) === '2.2.0', `the pref says ${await shown(page)}`);
      await shot(page, `${theme}-updates-whats-new`);
      await sheet.locator('button[type=submit]').click();
      await sheet.waitFor({ state: 'detached' });
      // Opened again, the same version shows nothing.
      await page.reload();
      await page.waitForSelector('.ws-sidebar');
      await page.waitForTimeout(800);
      assert(await page.locator('.ws-modal[open]').count() === 0, "What's new opened a second time");
      assert(errors.length === 0, errors.join(' | '));
      await context.close().catch(() => {});

      // The notes the last check read are a newer release's: nothing opens, and 2.2.0 isn't asked about again.
      const newer = await open({ theme, updates: { app: { current: '2.2.0', latest: '2.3.0', notes: 'A newer release.' } } });
      await newer.page.waitForTimeout(800);
      assert(await newer.page.locator('.ws-modal[open]').count() === 0, "What's new opened with another release's notes");
      assert(await shown(newer.page) === '2.2.0', `the pref says ${await shown(newer.page)}`);
      await newer.context.close().catch(() => {});
    });

    await check(`${theme} updates: What's new waits for the update state when its read fails`, async () => {
      // The status read fails at boot: nothing is decided, so 2.2.0's notes aren't lost.
      const { page, context, errors } = await open({ theme, updates: { statusFails: true } });
      await page.waitForTimeout(800);
      assert(await page.locator('.ws-modal[open]').count() === 0, "What's new opened with no update state");
      assert(await shown(page) === null, `the pref says ${await shown(page)}`);
      // The next change brings the state, with 2.2.0's notes.
      await page.evaluate(notes => window.__emitNative('updates:changed', { app: { current: '2.2.0', latest: '2.2.0', notes }, installable: true }), NOTES);
      const sheet = page.locator('.ws-modal[open]').filter({ has: page.locator('h2', { hasText: TITLE }) });
      await sheet.waitFor();
      assert(await shown(page) === '2.2.0', `the pref says ${await shown(page)}`);
      await sheet.locator('button[type=submit]').click();
      await sheet.waitFor({ state: 'detached' });
      // Another change doesn't open it again.
      await page.evaluate(notes => window.__emitNative('updates:changed', { app: { current: '2.2.0', latest: '2.2.0', notes }, installable: true }), NOTES);
      await page.waitForTimeout(300);
      assert(await page.locator('.ws-modal[open]').count() === 0, "What's new opened a second time");
      assert(errors.length === 0, errors.join(' | '));
      await context.close().catch(() => {});
    });

    const install = await open({ theme, hash: '#/settings/updates', updates: { app: { current: '2.2.0', latest: '2.3.0' } } });
    await check(`${theme} updates: Install shows the download's progress, then why it stopped`, async () => {
      const { page, errors } = install;
      await page.click('button[data-action=update-install]:has-text("Install 2.3.0")');
      await page.locator('.ws-modal[open] button[type=submit]').click();
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await page.waitForFunction(() => typeof window.__updateProgress === 'function');
      await page.waitForFunction(() => document.body.innerText.includes('Downloading 2.3.0…'));
      assert(await page.locator('button[data-action=update-install][disabled]').count() === 1, 'Install can be pressed again while it downloads');
      await page.evaluate(() => window.__updateProgress(42));
      await page.waitForFunction(() => document.body.innerText.includes('Downloading 2.3.0 · 42%'));
      await shot(page, `${theme}-updates-progress`);
      await page.evaluate(() => window.__updateProgress(100));
      await page.waitForFunction(() => document.body.innerText.includes('Installing…'));
      // Rust refuses as it does while setup or a CLI install runs.
      await page.evaluate(busy => window.__updateFail(busy), BUSY);
      await page.waitForFunction(busy => document.body.innerText.includes(busy), BUSY);
      assert(await row(page).innerText() === BUSY, `the row says ${await row(page).innerText()}`);
      assert(await page.locator(`.ws-toast:has-text("${BUSY}")`).count() === 1, 'no toast says why');
      assert(await page.locator('button[data-action=update-install]:not([disabled])').count() === 1, 'Install does not come back');
      // `installer_busy` is Rust's to hold while it updates: the window never sets it, so it never clears setup's.
      const busyCalls = await page.evaluate(() => window.__bridgeCalls.filter(([op]) => op === 'workspace_installer_busy'));
      assert(busyCalls.length === 0, `the window set installer_busy: ${JSON.stringify(busyCalls)}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await install.context.close().catch(() => {});

    const unsigned = await open({ theme, hash: '#/settings/updates', updates: { app: { current: '2.2.0', latest: '2.3.0' }, installable: false } });
    await check(`${theme} updates: an unsigned copy says why it can't update itself`, async () => {
      const { page, errors } = unsigned;
      await page.waitForFunction(text => document.body.innerText.includes(text), UNSIGNED);
      assert((await row(page).innerText()).endsWith(UNSIGNED), `the row says ${await row(page).innerText()}`);
      assert(await page.locator('button[data-action=update-install]').count() === 0, 'an unsigned copy offers Install');
      await shot(page, `${theme}-updates-unsigned`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await unsigned.context.close().catch(() => {});
  }
}
