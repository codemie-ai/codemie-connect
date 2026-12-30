// Browser checks of the updates, run by workspace-e2e.mjs with its MOCKED native bridge:
// `updates_status` answers with the updates-status contract fixture (times moved to now) and the
// `updates` scenario's fields over it, `updates_check` and `updates_defer` keep what they change,
// `check_for_update` offers `updates.app.latest` when it isn't the running 2.2.0 (the legacy
// installer page still asks), and `download_and_install` waits for `__updateProgress(percent)`,
// `__updateWaiting(message)` and `__updateFail(sentence)`. It proves the window's side (Inbox → Decisions, the bell, Settings →
// Updates, What's new once, the progress text, the refusals' sentences), never the schedule, the
// download, the signature check or the swap, which Rust's tests cover.

const TITLE = "What's new in CodeMie Connect 2.2.0";
const NOTES = '## Faster settings\n- **Check now** always checks.\n- Updates show their progress, as of [10:30].\n\n<img src="x" onerror="window.__injected = 1">';
const BUSY = 'Connect is installing CodeMie tools. Update when that finishes.';
const UNSIGNED = "This copy of Connect isn't signed, so it can't update itself. Download 2.3.0 from the releases page.";
// Rust's sentence for the release page (updates/mod.rs `RELEASES`).
const GITHUB = "Couldn't reach the CodeMie Connect release page.";
const WAITING = 'Installed. Connect restarts when the CodeMie install finishes.';
const CHECKED = /· Checked (just now|\d+ min ago)$/;
const DAY = 24 * 60 * 60;
const nowSeconds = () => Math.floor(Date.now() / 1000);

export async function updateChecks({ open, check, assert, shot }) {
  const shown = page => page.evaluate(() => localStorage.getItem('codemie.app.whatsNewShown'));
  const rowOf = (page, name) => page.locator(`.ws-setting-row:has(strong:text-is("${name}")) .ws-setting-copy p`);
  const row = page => rowOf(page, 'CodeMie Connect');
  // A Settings → Updates row's text once it says `text` (a string, or a RegExp's source).
  const rowSays = (page, name, text) => page.waitForFunction(([n, t]) => {
    const p = [...document.querySelectorAll('.ws-setting-row')].find(r => r.querySelector('strong')?.textContent === n)?.querySelector('p');
    return !!p && new RegExp(t).test(p.textContent);
  }, [name, text]);
  const bellCount = async page => (await page.locator('.ws-bell-dot').count() ? Number(await page.locator('.ws-bell-dot').innerText()) : 0);
  const sent = (page, op) => page.evaluate(name => window.__bridgeCalls.filter(([o]) => o === name).map(([, args]) => args), op);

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
      // The update holds its own flag in Rust: the window never sets `installer_busy` for it, so it never clears setup's.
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

    // The fixture's Connect 3.1.0 with nothing put off; Connect's CLI copy just moved to 0.17.6.
    const decided = await open({ theme, updates: { deferred: {} } });
    await check(`${theme} updates: Decisions leads with the Connect update and the bell counts it`, async () => {
      const { page, errors } = decided;
      // The OS notification's click opens Decisions.
      await page.evaluate(() => window.__emitNative('workspace:notification-open', { route: 'decisions' }));
      await page.waitForSelector('.ws-decision[data-update-key="update:app"]');
      const first = page.locator('.ws-decision').first();
      assert(await first.getAttribute('data-update-key') === 'update:app', `the first decision is ${await first.getAttribute('data-update-key')}`);
      const text = await first.innerText();
      assert(text.includes('CodeMie Connect 3.1.0 is available') && text.includes('Your workspace and tool configuration are kept.'), `the row says ${text}`);
      for (const sel of ['button[data-action=update-install]', 'button[data-action=update-later][data-key="update:app"]', 'button[data-action=update-skip][data-key="update:app"][data-version="3.1.0"]']) {
        assert(await first.locator(sel).count() === 1, `no ${sel}`);
      }
      // Connect's CLI copy moved by itself: a quiet row with nothing to press, not counted.
      const quiet = page.locator('.ws-decision-quiet');
      assert(await quiet.count() === 1 && (await quiet.innerText()).includes('CodeMie CLI updated to 0.17.6'), 'no quiet row for the CLI update');
      assert(await quiet.locator('button').count() === 0, 'the quiet row has buttons');
      const counted = (await page.locator('.ws-decision').count()) - 1;
      assert(await bellCount(page) === counted, `the bell says ${await bellCount(page)} for ${counted} decisions`);
      assert(Number(await page.locator('.ws-lane-decisions .ws-count').innerText()) === counted, 'the Decisions lane count is not the bell count');
      assert(await page.locator('.ws-nav-gear .ws-dot-alert').count() === 1, 'no Settings dot');
      await shot(page, `${theme}-updates-decisions`);
      assert(errors.length === 0, errors.join(' | '));
    });

    await check(`${theme} updates: Later hides it and sends updates_defer with until`, async () => {
      const { page, errors } = decided;
      const before = await bellCount(page);
      await page.click('.ws-decision[data-update-key="update:app"] button[data-action=update-later]');
      await page.waitForSelector('.ws-decision[data-update-key="update:app"]', { state: 'detached' });
      const defer = await sent(page, 'updates_defer');
      assert(defer.length === 1 && defer[0].key === 'update:app' && defer[0].skipVersion == null, `sent ${JSON.stringify(defer)}`);
      assert(Math.abs(defer[0].until - (nowSeconds() + DAY)) < 60, `until ${defer[0].until} is not a day from now`);
      assert(await bellCount(page) === before - 1, `the bell still says ${await bellCount(page)}`);
      assert(await page.locator('.ws-decision-quiet').count() === 1, 'the quiet row went too');
      assert(errors.length === 0, errors.join(' | '));
    });
    await decided.context.close().catch(() => {});

    const center = await open({ theme, hash: '#/settings/updates', updates: { app: { current: '2.2.0', latest: '2.2.0' } } });
    await check(`${theme} updates: Settings shows Connect, CLI and agents with when each was checked`, async () => {
      const { page, errors } = center;
      await page.waitForFunction(() => document.body.innerText.includes('Connect checks for updates every 6 hours.'));
      const connect = await row(page).innerText();
      assert(/^2\.2\.0 · Checked /.test(connect) && CHECKED.test(connect), `the Connect row says ${connect}`);
      const cli = await rowOf(page, 'CodeMie CLI').innerText();
      assert(/^0\.17\.6, kept up to date by Connect · Checked /.test(cli) && CHECKED.test(cli), `the CLI row says ${cli}`);
      // The agents are read after the page opens.
      await rowSays(page, 'Coding agents', CHECKED.source);
      const agents = await rowOf(page, 'Coding agents').innerText();
      assert(/^(All up to date|\d+ updates?) · Checked /.test(agents), `the agents row says ${agents}`);
      assert(await page.locator('button[data-action=update-check]').count() === 1, 'no Check now');
      assert(await page.locator('button[data-action=update-install]').count() === 0, 'Install offered for the version that runs');
      await shot(page, `${theme}-updates-center`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await center.context.close().catch(() => {});

    const checking = await open({ theme, hash: '#/settings/updates', updates: { app: { current: '2.2.0', latest: '2.2.0' }, hold: true, afterCheck: { app: { latest: '2.3.0' } } } });
    await check(`${theme} updates: Check now sends updates_check force and shows Checking… then the result`, async () => {
      const { page, errors } = checking;
      await page.click('button[data-action=update-check]');
      await page.waitForFunction(() => typeof window.__finishCheck === 'function');
      await rowSays(page, 'CodeMie Connect', '^Checking…$');
      assert(await page.locator('button[data-action=update-check][disabled]').count() === 1, 'Check now can be pressed again while it checks');
      const asked = await sent(page, 'updates_check');
      assert(asked.length === 1 && asked[0].force === true, `sent ${JSON.stringify(asked)}`);
      await page.evaluate(() => window.__finishCheck());
      await rowSays(page, 'CodeMie Connect', '^2\\.3\\.0 is available$');
      assert(await page.locator('button[data-action=update-install]:has-text("Install 2.3.0")').count() === 1, 'no Install 2.3.0');
      assert(await page.locator('button[data-action=update-check]:not([disabled])').count() === 1, 'Check now does not come back');
      assert(errors.length === 0, errors.join(' | '));
    });
    await checking.context.close().catch(() => {});

    const failing = await open({ theme, hash: '#/settings/updates', updates: { app: { current: '2.2.0', latest: '2.2.0' }, afterCheck: { failures: 1, lastError: GITHUB, app: { error: GITHUB }, nextCheckAt: nowSeconds() + 15 * 60 } } });
    await check(`${theme} updates: a failed check says why and when Connect tries again`, async () => {
      const { page, errors } = failing;
      await page.click('button[data-action=update-check]');
      await rowSays(page, 'CodeMie Connect', 'Connect tries again in');
      const text = await row(page).innerText();
      assert(text === `${GITHUB} Connect tries again in 15 minutes.`, `the row says ${text}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await failing.context.close().catch(() => {});

    const fromInbox = await open({ theme, updates: { app: { current: '2.2.0', latest: '2.3.0' }, deferred: {} } });
    await check(`${theme} updates: Update… in Decisions confirms, then Settings → Updates shows the download`, async () => {
      const { page, errors } = fromInbox;
      await page.evaluate(() => window.__emitNative('workspace:notification-open', { route: 'decisions' }));
      const offer = page.locator('.ws-decision[data-update-key="update:app"]');
      await offer.locator('button[data-action=update-install]').click();
      await page.locator('.ws-modal[open] button[type=submit]').click();
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await rowSays(page, 'CodeMie Connect', '^Downloading 2\\.3\\.0…$');
      assert(await page.evaluate(() => location.hash) === '#/settings/updates', `on ${await page.evaluate(() => location.hash)}`);
      await page.waitForFunction(() => typeof window.__updateProgress === 'function');
      await page.evaluate(() => window.__updateProgress(42));
      await rowSays(page, 'CodeMie Connect', '^Downloading 2\\.3\\.0 · 42%$');
      // Decisions shows how it goes too, with no Update… to press again.
      await page.click('.ws-bell');
      await page.waitForSelector('.ws-decision[data-update-key="update:app"]:has-text("Downloading 2.3.0 · 42%")');
      assert(await offer.locator('button[data-action=update-install]').count() === 0, 'Update… while it downloads');
      await page.evaluate(() => window.__updateProgress(60));
      await page.waitForSelector('.ws-decision[data-update-key="update:app"]:has-text("Downloading 2.3.0 · 60%")');
      assert(errors.length === 0, errors.join(' | '));
    });

    await check(`${theme} updates: a second Install while it downloads never reaches Rust`, async () => {
      const { page, errors } = fromInbox;
      // An Install press that reaches the window anyway (a button drawn before the download began).
      await page.evaluate(() => {
        const b = Object.assign(document.createElement('button'), { type: 'button' });
        b.dataset.action = 'update-install';
        document.getElementById('workspace-page').append(b);
        b.click();
      });
      await rowSays(page, 'CodeMie Connect', '^Downloading 2\\.3\\.0 · 60%$');
      assert(await page.locator('.ws-modal[open]').count() === 0, 'it asked to install again');
      const downloads = await sent(page, 'download_and_install');
      assert(downloads.length === 1, `download_and_install was called ${downloads.length} times`);
      assert(await page.locator('button[data-action=update-install][disabled]').count() === 1, 'Install can be pressed while it downloads');
      assert(await page.locator('button[data-action=update-check][disabled]').count() === 1, 'Check now can be pressed while it downloads');
      assert(errors.length === 0, errors.join(' | '));
    });

    await check(`${theme} updates: installed, the restart waits for a CodeMie install and says so`, async () => {
      const { page, errors } = fromInbox;
      await page.evaluate(() => window.__updateProgress(100));
      await rowSays(page, 'CodeMie Connect', '^Installing…$');
      // Rust heard a CodeMie install the window started during the download: it ends first.
      await page.evaluate(text => window.__updateWaiting(text), WAITING);
      await rowSays(page, 'CodeMie Connect', `^${WAITING}$`);
      await page.click('.ws-bell');
      await page.waitForSelector(`.ws-decision[data-update-key="update:app"]:has-text("${WAITING}")`);
      assert(await page.locator('.ws-decision[data-update-key="update:app"] button[data-action=update-install]').count() === 0, 'Update… while it waits to restart');
      assert(errors.length === 0, errors.join(' | '));
    });
    await fromInbox.context.close().catch(() => {});

    const offered = await open({ theme, hash: '#/settings/updates', updates: { app: { current: '2.2.0', latest: '2.3.0', notes: '## One place for updates\n- Decisions and Settings agree.' } } });
    await check(`${theme} updates: What's new is offered beside Install with the offered release's notes`, async () => {
      const { page, errors } = offered;
      await page.waitForSelector('button[data-action=update-install]:has-text("Install 2.3.0")');
      assert(await page.locator('.ws-modal[open]').count() === 0, "What's new opened by itself before the update");
      await page.click('button[data-action=update-whats-new]');
      const sheet = page.locator('.ws-modal[open]').filter({ has: page.locator('h2', { hasText: "What's new in CodeMie Connect 2.3.0" }) });
      await sheet.waitFor();
      assert((await sheet.locator('.ws-md').innerText()).includes('One place for updates'), 'the notes are not in the sheet');
      await sheet.locator('button[type=submit]').click();
      await sheet.waitFor({ state: 'detached' });
      assert(errors.length === 0, errors.join(' | '));
    });
    await offered.context.close().catch(() => {});

    // A newer Connect, which the window used to announce on every page.
    const today = await open({ theme, updates: { app: { latest: '3.1.0' }, deferred: {} } });
    await check(`${theme} updates: no update banner on Today`, async () => {
      const { page, errors } = today;
      await page.waitForSelector('.ws-bell .ws-bell-dot');
      await page.waitForTimeout(500);
      // The one banner that says it too and belongs here is the voice's (voiceBanner).
      const banners = (await page.locator('.ws-banner').allInnerTexts()).filter(t => /is available/.test(t) && !/^A new voice source is available/.test(t.trim()));
      assert(banners.length === 0, `an update banner on Today: ${JSON.stringify(banners)}`);
      assert(await page.locator('[data-action=update-dismiss]').count() === 0, 'the banner can still be dismissed');
      assert(errors.length === 0, errors.join(' | '));
    });
    await today.context.close().catch(() => {});
  }
}
