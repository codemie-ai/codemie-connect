// Browser checks of the Automations hub and its Reply Twin entry points (spec 5.3–5.6), over the
// mocked native bridge with the Twin's contract records (`open({ twin: true })`): the six hub tabs
// fit, Reports opens and picks a report, the Thread Inspector opens and closes, Voice & Knowledge
// switches between a Knowledge vault and the standalone reply skill, the Inbox pill sets each mode
// and the stored rule follows, Today's Automation results card leads with the held replies and the
// sidebar counts them. Dark and light at 1000, 1440 and 1680 px. Once each: the send paths
// (Approve & send, arming Autopilot, the inspector's follow-up) and the way back to a held reply
// (the bell and a notification).
//
//   WORKSPACE_E2E_ONLY=automations-v2 PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs
import { join } from 'node:path';

const TABS = ['auto-catchup', 'auto-reports', 'auto-rules', 'auto-list', 'auto-studio', 'auto-runs'];
/** History folds each conversation: opens the one holding the event (a fold stays open across redraws). */
async function openHistory(page, id) {
  const group = page.locator(`.ws-auto2-group:has([data-id="${id}"])`);
  if (!(await group.evaluate(d => d.open))) await group.locator('> summary').click();
  await page.waitForSelector(`[data-action="inspect-event"][data-id="${id}"]`, { state: 'visible' });
}
/** Today with the Automation results card first, at its default size. */
const TODAY = { active: 'Mine', items: [{ id: 'automations', x: 0, y: 0, w: 6, h: 5 }, { id: 'brief', x: 6, y: 0, w: 6, h: 5 }] };

/** How far the page, the main area or a section's body scrolls sideways ('' when nothing does). */
const overflow = page => page.evaluate(() => {
  const wide = el => el.scrollWidth > el.clientWidth + 1;
  const doc = document.scrollingElement;
  const out = [...document.querySelectorAll('.ws-main, .ws-pane-body, .ws-modal[open] .ws-modal-body, .ws-modal[open] .ws-auto-pane, .ws-modal[open] .ws-auto-rail')].filter(wide).map(el => `${el.className.split(' ')[0]} ${el.scrollWidth}>${el.clientWidth}`);
  if (doc.scrollWidth > doc.clientWidth + 1) out.unshift(`page ${doc.scrollWidth}>${doc.clientWidth}`);
  return out.join(', ');
});
const rules = page => page.evaluate(() => window.__workspace.store.get().snapshot.records.filter(r => r.kind === 'comm_rule').map(r => r.data));
const pillText = page => page.locator('.ws-read .ws-twin-pill > span').innerText();

export async function automationsV2Checks({ open, check, assert, shot, settled, OUT, calls }) {
  const tab = async (page, id) => {
    await page.click(`[data-action="dock-tab"][data-tab="${id}"]`);
    await page.waitForSelector(`[data-action="dock-tab"][data-tab="${id}"][aria-selected="true"]`);
    await settled(page);
  };
  /** Opens the reading pane's Reply Twin menu (a render may close it, so try again) and picks `mode`. */
  const pickMode = async (page, id, mode) => {
    for (let attempt = 0; ; attempt++) {
      await settled(page);
      if (!(await page.locator('.ws-twin-menu[open]').count())) await page.click('.ws-read .ws-twin-pill');
      try {
        await page.locator(`.ws-twin-menu[open] [data-action="twin-rule-mode"][data-id="${id}"][data-mode="${mode}"]`).click({ timeout: 2000 });
        return;
      } catch (error) {
        if (attempt >= 3) throw error;
      }
    }
  };

  for (const theme of ['dark', 'light']) {
    for (const [width, height] of [[1000, 760], [1440, 900], [1680, 960]]) {
      const tag = `${theme}-${width}`;
      const { page, context, errors } = await open({ theme, width, height, hash: '#/automations', automations: true, twin: true, enable: ['mail_send', 'chat_send'], workspace: { today: TODAY } });

      await check(`${tag}: automations-v2 the sidebar counts the replies held for your approval`, async () => {
        const count = page.locator('.ws-nav button[data-route=automations] .ws-count');
        assert(await count.innerText() === '2', `count: ${await count.innerText()}`);
        assert(await count.getAttribute('title') === '2 replies held for your approval', `title: ${await count.getAttribute('title')}`);
      });

      await check(`${tag}: automations-v2 every hub tab fits without sideways scrolling`, async () => {
        for (const id of TABS) {
          await tab(page, id);
          const wide = await overflow(page);
          await shot(page, `${tag}-v2-${id}`);
          assert(!wide, `${id} overflows: ${wide}`);
        }
      });

      await check(`${tag}: automations-v2 Reports opens the newest report and picks another`, async () => {
        await tab(page, 'auto-reports');
        await page.waitForSelector('.ws-reports-entry[data-id="run-report-daily"][aria-current="true"]');
        await page.click('.ws-reports-entry[data-id="run-report-weekly"]');
        await page.waitForSelector('.ws-reports-entry[data-id="run-report-weekly"][aria-current="true"]');
        const title = await page.locator('.ws-reports-title').innerText();
        assert(title === 'Friday Weekly Output & Wins', `title: ${title}`);
        await shot(page, `${tag}-v2-report-weekly`);
      });

      await check(`${tag}: automations-v2 the Thread Inspector opens over the catch-up and closes`, async () => {
        await tab(page, 'auto-catchup');
        await openHistory(page, 'act-jordan-1');
        await page.click('[data-action="inspect-event"][data-id="act-jordan-1"]');
        await page.waitForSelector('.ws-drawer #inspector-followup');
        assert(await page.locator('.ws-drawer .ws-drawer-title h2').count() === 1, 'the drawer names the conversation');
        const wide = await overflow(page);
        await shot(page, `${tag}-v2-inspector`);
        assert(!wide, `inspector overflows: ${wide}`);
        await page.click('.ws-drawer [data-action="close-inspector"]');
        await page.waitForSelector('.ws-drawer', { state: 'detached' });
      });

      await check(`${tag}: automations-v2 Today's card shows the held replies, the catch-up and the reports, and opens Approvals`, async () => {
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-auto-card .ws-auto-held');
        const held = await page.locator('.ws-auto-card .ws-auto-held').innerText();
        assert(held.includes('2 replies held for your approval'), `held: ${held}`);
        // What the Twin did on its own: no Catch-up refresh yet, so the last 24 h.
        const catchup = await page.locator('.ws-auto-card .ws-auto-catchup-line > span').innerText();
        assert(catchup === 'In the last 24 h: 1 sent · 1 drafted · 2 held · 1 collision prevented', `catch-up: ${catchup}`);
        assert(await page.locator('.ws-auto-card .ws-auto-pinned-row').count() === 2, 'two reports on Today');
        // Held first, the catch-up second, then the reports.
        const top = sel => page.locator(sel).first().evaluate(el => el.getBoundingClientRect().top);
        const [heldTop, catchupTop, pinnedTop] = [await top('.ws-auto-card .ws-auto-held'), await top('.ws-auto-card .ws-auto-catchup-line'), await top('.ws-auto-card .ws-auto-pinned')];
        assert(heldTop < catchupTop && catchupTop < pinnedTop, `order: ${heldTop}, ${catchupTop}, ${pinnedTop}`);
        const wide = await overflow(page);
        await settled(page);
        await page.locator('.ws-auto-card').screenshot({ path: join(OUT, `${tag}-v2-today-card.png`) });
        assert(!wide, `Today overflows: ${wide}`);
        await page.click('.ws-auto-card .ws-auto-held [data-action="automations-tab"]');
        await page.waitForSelector('.ws-page-automations [data-action="dock-tab"][data-tab="auto-catchup"][aria-selected="true"]');
        // Approvals & Catch-up is the hub's first tab: its hash is the page's own.
        await page.waitForFunction(() => location.hash === '#/automations');
        // Catch up opens it too, from wherever the hub was left.
        await page.click('[data-action="dock-tab"][data-tab="auto-reports"]');
        await page.click('.ws-nav button[data-route=today]');
        await page.click('.ws-auto-card .ws-auto-catchup-line [data-action="automations-tab"]');
        await page.waitForSelector('.ws-page-automations [data-action="dock-tab"][data-tab="auto-catchup"][aria-selected="true"]');
        // Read full report opens that report in Reports.
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-auto-card .ws-auto-pinned-row');
        await page.click('.ws-auto-card [data-action="open-report"][data-id="run-report-weekly"]');
        await page.waitForSelector('.ws-page-automations .ws-reports-entry[data-id="run-report-weekly"][aria-current="true"]');
      });

      await check(`${tag}: automations-v2 the Inbox pill sets each mode; the pill and the stored rule follow`, async () => {
        await page.click('.ws-nav button[data-route=inbox]');
        await page.click('.ws-inbox-row[data-id="c-reply-1"]');
        await page.waitForSelector('.ws-read[data-message-id="c-reply-1"] .ws-twin-pill');
        assert(await pillText(page) === 'Auto-reply · close-teammates', `pill: ${await pillText(page)}`);
        await page.click('.ws-read .ws-twin-pill');
        await page.waitForSelector('.ws-twin-menu[open] [data-action="twin-rule-mode"][data-mode="draft"]');
        await settled(page);
        await shot(page, `${tag}-v2-inbox-pill-menu`);
        const wide = await overflow(page);
        assert(!wide, `Inbox overflows: ${wide}`);
        for (const [mode, text] of [['draft', 'Auto-draft · close-teammates'], ['off', 'Twin off'], ['auto', 'Auto-reply · close-teammates']]) {
          await pickMode(page, 'c-reply-1', mode);
          if (mode === 'auto') {
            // Auto-reply sends as the person: it asks first, and Cancel writes nothing.
            const before = (await calls(page, 'comm_rule_save')).length;
            const ask = '.ws-modal[open]:has-text("Let your Twin reply on its own in “Jordan Lee”?")';
            await page.waitForSelector(ask);
            await settled(page);
            await shot(page, `${tag}-v2-auto-reply-confirm`);
            await page.keyboard.press('Escape');
            await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
            assert((await calls(page, 'comm_rule_save')).length === before, 'Cancel writes nothing');
            assert(await pillText(page) === 'Twin off', `the pill keeps its mode: ${await pillText(page)}`);
            await pickMode(page, 'c-reply-1', mode);
            await page.waitForSelector(ask);
            await page.click('.ws-modal[open] button[type=submit]');
            await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
          }
          await page.waitForFunction(t => document.querySelector('.ws-read .ws-twin-pill > span')?.textContent === t, text);
          const saved = (await calls(page, 'comm_rule_save')).at(-1);
          assert(saved.id === 'rule-dm-jordan' && saved.mode === mode && saved.targetRef === 'chat:chat-jordan', JSON.stringify(saved));
          const stored = (await rules(page)).find(r => r.id === 'rule-dm-jordan');
          assert(stored?.mode === mode, `stored: ${JSON.stringify(stored)}`);
        }
        // The group chat no rule names: a rule for just that chat.
        await page.click('.ws-inbox-row[data-id="c-reply-2"]');
        await page.waitForSelector('.ws-read[data-message-id="c-reply-2"] .ws-twin-pill');
        assert(await pillText(page) === 'Twin off', `group pill: ${await pillText(page)}`);
        await pickMode(page, 'c-reply-2', 'draft');
        await page.waitForFunction(() => document.querySelector('.ws-read .ws-twin-pill > span')?.textContent === 'Auto-draft');
        const added = (await rules(page)).find(r => r.targetRef === 'chat:chat-group');
        assert(added?.targetKind === 'group' && added.mode === 'draft' && added.label === 'Release crew', JSON.stringify(added));
        // Open rule in Automations: the Rules tab with that rule.
        await page.click('.ws-read .ws-twin-pill');
        await page.click(`.ws-twin-menu[open] [data-action="automations-tab"][data-rule="${added.id}"]`);
        await page.waitForSelector(`.ws-page-automations [data-rule-row="${added.id}"]`);
        await page.waitForFunction(() => location.hash === '#/automations/rules');
      });

      await check(`${tag}: automations-v2 no page errors`, async () => assert(errors.length === 0, errors.join(' | ')));
      await context.close().catch(() => {});
    }
  }

  // Once: Reply all goes to Review & send only when chosen.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/inbox', twin: true, enable: ['mail_send'] });
    await check('automations-v2 Reply all in the composer goes to Review & send only when chosen', async () => {
      await page.click('.ws-inbox-row[data-id="m-reply-1"]');
      const choice = '.ws-read[data-message-id="m-reply-1"] select[data-action="inbox-reply-all"]';
      await page.waitForSelector(choice);
      assert(await page.locator(choice).inputValue() === 'all', 'Reply all for 2 to 8 people, as native picks it');
      await page.fill('#reply-body', 'Thanks, I will review section 3 today.');
      await page.click('.ws-reply button[type=submit]');
      await page.waitForSelector('.ws-modal[open]');
      let sent = (await calls(page, 'action_prepare')).at(-1);
      assert(sent.kind === 'mail_reply' && !('replyAll' in sent), `untouched: native decides: ${JSON.stringify(sent)}`);
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await page.selectOption(choice, 'sender');
      await settled(page);
      await shot(page, 'dark-1440-v2-reply-to-sender');
      await page.click('.ws-reply button[type=submit]');
      await page.waitForSelector('.ws-modal[open]');
      sent = (await calls(page, 'action_prepare')).at(-1);
      assert(sent.replyAll === false, `chosen: ${JSON.stringify(sent)}`);
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      // Another message drops the choice; coming back shows native's choice again.
      await page.click('.ws-inbox-row[data-id="m-reply-2"]');
      await page.waitForSelector('.ws-read[data-message-id="m-reply-2"]');
      await page.click('.ws-inbox-row[data-id="m-reply-1"]');
      await page.waitForSelector(choice);
      assert(await page.locator(choice).inputValue() === 'all', 'the choice belonged to that visit');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // Once: the send paths, as the person drives them.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/today', twin: true, enable: ['mail_send', 'chat_send'] });
    const resolves = async () => calls(page, 'twin_approval_resolve');
    const card = id => `.ws-auto2-approval[data-approval="${id}"]`;

    await check('automations-v2 the bell and a notification open the held replies', async () => {
      const bell = page.locator('.ws-bell');
      assert(/2 replies held for your approval/.test(await bell.getAttribute('aria-label')), `bell: ${await bell.getAttribute('aria-label')}`);
      await bell.click();
      await page.waitForSelector('.ws-page-automations [data-action="dock-tab"][data-tab="auto-catchup"][aria-selected="true"]');
      await page.waitForSelector(card('ap-roadmap-budget'));
      // A notification about a held reply opens that reply, its first line ready to edit.
      await page.click('.ws-nav button[data-route=today]');
      await page.evaluate(() => window.__emitNative('workspace:notification-open', { workspaceId: 'personal', runId: null, approvalId: 'ap-release-chan' }));
      await page.waitForSelector('.ws-page-automations [data-action="dock-tab"][data-tab="auto-catchup"][aria-selected="true"]');
      await page.waitForFunction(() => document.activeElement?.dataset?.keep === 'approval:ap-release-chan:0');
    });

    await check('automations-v2 Approve & send sends the edited lines once, with no Reply all unless chosen', async () => {
      const text = 'We can lock the EU cutover window for Thursday 18:00 UTC once SRE confirms.';
      await page.fill(`${card('ap-release-chan')} textarea[data-keep="approval:ap-release-chan:0"]`, text);
      const mailText = 'Hi Priya,\n\nLet’s review the Q4 budget cap first.\n\nBest,\nTaylor';
      await page.fill(`${card('ap-roadmap-budget')} textarea[data-keep="approval:ap-roadmap-budget:0"]`, mailText);
      const before = (await resolves()).length;
      // A second click while the send is on its way adds nothing.
      await page.evaluate(() => { window.__resolveDelay = 600; });
      const approve = id => page.evaluate(sel => document.querySelector(sel)?.click(), `[data-approval="${id}"] [data-action="approve-send"]`);
      await approve('ap-release-chan');
      await approve('ap-release-chan');
      // Redrawn while it is on its way, the button stays off: a click on it sends nothing.
      await page.waitForSelector(`${card('ap-release-chan')} [data-action="approve-send"][disabled]`);
      await approve('ap-release-chan');
      await page.waitForSelector(card('ap-release-chan'), { state: 'detached' });
      await page.evaluate(() => { window.__resolveDelay = 0; });
      let sent = (await resolves()).slice(before);
      assert(sent.length === 1, `one resolve: ${JSON.stringify(sent)}`);
      assert(sent[0].approvalId === 'ap-release-chan' && sent[0].action === 'approve_send' && JSON.stringify(sent[0].editedMessages) === JSON.stringify([text]), JSON.stringify(sent[0]));
      assert(!('replyAll' in sent[0]), `a channel reply has no Reply all: ${JSON.stringify(sent[0])}`);
      // The mail kept its typed text through the redraw; untouched, the choice is native's.
      const choice = `${card('ap-roadmap-budget')} select[data-action="automation-reply-all"]`;
      assert(await page.locator(choice).inputValue() === 'sender', 'the choice native stored');
      // A background send failure returns the approval to pending with plain wording and re-enables Approve & send.
      await page.evaluate(() => {
        window.__approvalOutcome = { status: 'pending', lastError: { code: 'offline', message: 'Microsoft could not send the reply. Check your network connection and try again.' } };
      });
      try {
        await page.click(`${card('ap-roadmap-budget')} [data-action="approve-send"]`);
        await page.waitForSelector('.ws-toast-error:has-text("Microsoft could not send the reply")');
        await page.waitForSelector(`${card('ap-roadmap-budget')} [data-action="approve-send"]:not([disabled])`);
        assert(/Microsoft could not send the reply/.test(await page.locator(card('ap-roadmap-budget')).innerText()), 'plain error shown on card');
      } finally {
        await page.evaluate(() => { delete window.__approvalOutcome; });
      }
      const afterFail = (await resolves()).length;
      await page.click(`${card('ap-roadmap-budget')} [data-action="approve-send"]`);
      await page.waitForSelector(card('ap-roadmap-budget'), { state: 'detached' });
      sent = (await resolves()).slice(afterFail);
      assert(sent.length === 1 && JSON.stringify(sent[0].editedMessages) === JSON.stringify([mailText]), JSON.stringify(sent));
      assert(!('replyAll' in sent[0]), `untouched: native decides: ${JSON.stringify(sent[0])}`);
      assert(errors.length === 0, errors.join(' | '));
    });

    await check('automations-v2 arming Autopilot asks first; Cancel writes nothing', async () => {
      const toggle = 'label.ws-switch:has(#auto-autopilot)';
      const sets = async () => calls(page, 'autopilot_set');
      // Armed in the fixture: pausing needs no question.
      await page.click(toggle);
      await page.waitForFunction(() => document.querySelector('#auto-autopilot')?.checked === false);
      assert(JSON.stringify((await sets()).at(-1)) === '{"armed":false}', JSON.stringify(await sets()));
      const count = (await sets()).length;
      await page.click(toggle);
      await page.waitForSelector('.ws-modal[open]:has-text("Turn auto-replies on?")');
      await settled(page);
      await shot(page, 'dark-1440-v2-arm-autopilot');
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      assert((await sets()).length === count, 'Cancel writes nothing');
      assert(await page.locator('#auto-autopilot').isChecked() === false, 'still paused');
      await page.click(toggle);
      await page.waitForSelector('.ws-modal[open]:has-text("Turn auto-replies on?")');
      await page.click('.ws-modal[open] button[type=submit]');
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await page.waitForFunction(() => document.querySelector('#auto-autopilot')?.checked === true);
      const armed = (await sets()).slice(count);
      assert(armed.length === 1 && armed[0].armed === true, JSON.stringify(armed));
      assert(errors.length === 0, errors.join(' | '));
    });

    await check('automations-v2 the inspector follow-up names the event and when its thread was read', async () => {
      await openHistory(page, 'act-jordan-1');
      await page.click('[data-action="inspect-event"][data-id="act-jordan-1"]');
      await page.waitForSelector('.ws-drawer #inspector-followup');
      const send = '.ws-drawer [data-action="send-inspector-followup"]';
      const seenAt = Number(await page.locator(send).getAttribute('data-inspected-at'));
      assert(Number.isFinite(seenAt) && seenAt > 0, `inspected at: ${seenAt}`);
      await page.fill('.ws-drawer #inspector-followup', 'One more thing: the soak report is in the wiki.');
      await page.click(send);
      await page.waitForFunction(() => !document.querySelector('.ws-drawer #inspector-followup')?.value);
      const sent = (await calls(page, 'twin_followup_send')).at(-1);
      assert(sent?.eventId === 'act-jordan-1' && sent.inspectedAt === seenAt && sent.body === 'One more thing: the soak report is in the wiki.', JSON.stringify(sent));
      assert(!('forceAfterReview' in sent), JSON.stringify(sent));
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // Once: a Reply all the person chose goes with the approval.
  {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, hash: '#/automations', twin: true, enable: ['mail_send', 'chat_send'] });
    await check('automations-v2 Approve & send carries the Reply all the person chose', async () => {
      const card = '.ws-auto2-approval[data-approval="ap-roadmap-budget"]';
      await page.waitForSelector(card);
      await page.selectOption(`${card} select[data-action="automation-reply-all"]`, 'all');
      await settled(page);
      await page.fill(`${card} textarea[data-keep="approval:ap-roadmap-budget:0"]`, 'Hi Priya,\n\nYes, we can allocate $15k.\n\nBest,\nTaylor');
      await page.click(`${card} [data-action="approve-send"]`);
      await page.waitForSelector(card, { state: 'detached' });
      const sent = await calls(page, 'twin_approval_resolve');
      assert(sent.length === 1 && sent[0].replyAll === true && sent[0].action === 'approve_send', JSON.stringify(sent));
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // Once: Voice & Knowledge switches between a Knowledge vault and the standalone reply skill, both
  // ways, through its own controls (native `skill_ref_folder_add` with a mode).
  {
    const vault = '/Users/taylor/Knowledge';
    const heading = page => page.evaluate(() => document.querySelector('.ws-auto2-studio-head h2')?.textContent || '');
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/automations/studio', twin: { pack: { primaryAvailable: false, discoveredVaults: [vault], playbooks: [] } } });
    await check('automations-v2 Voice & Knowledge switches to a Knowledge vault and back to the standalone skill, both ways', async () => {
      // No reply skill yet: create one, or use the vault Connect found.
      await page.waitForSelector('.ws-auto2-studio [data-action="automation-pack-vault"]');
      assert(await page.locator('.ws-auto2-studio [data-action="automation-pack-create"]').count() === 1, 'Create my reply skill');
      await shot(page, 'dark-1440-v2-studio-no-skill');
      await page.click(`[data-action="automation-pack-vault"][data-path="${vault}"]`);
      await page.waitForFunction(() => document.querySelector('.ws-auto2-studio-head h2')?.textContent === 'Knowledge vault playbooks');
      const toVault = (await calls(page, 'skill_ref_folder_add')).at(-1);
      assert(toVault.mode === 'knowledge_vault' && toVault.vaultRoot === vault, JSON.stringify(toVault));
      // The vault in use says where the voice lives, and offers the standalone skill instead.
      await page.waitForSelector('.ws-auto2-source [data-action="automation-pack-create"]');
      assert((await page.locator('.ws-auto2-source').innerText()).includes(vault), 'the vault in use is named');
      assert(await page.locator(`.ws-auto2-source [data-action="automation-pack-vault"][data-path="${vault}"]`).count() === 0, 'the vault in use is not offered again');
      await page.locator('.ws-auto2-source').scrollIntoViewIfNeeded();
      await settled(page);
      await shot(page, 'dark-1440-v2-studio-vault');
      // Back to the standalone reply skill.
      await page.click('.ws-auto2-source [data-action="automation-pack-create"]');
      await page.waitForFunction(() => document.querySelector('.ws-auto2-studio-head h2')?.textContent === 'Reply Skill Studio');
      const toStandalone = (await calls(page, 'skill_ref_folder_add')).at(-1);
      assert(toStandalone.mode === 'standalone' && toStandalone.scaffoldStandalone === true, JSON.stringify(toStandalone));
      // And the vault again from there.
      await page.waitForSelector(`.ws-auto2-source [data-action="automation-pack-vault"][data-path="${vault}"]`);
      await page.locator('.ws-auto2-source').scrollIntoViewIfNeeded();
      await settled(page);
      await shot(page, 'dark-1440-v2-studio-standalone');
      assert(!(await overflow(page)), `studio overflows: ${await overflow(page)}`);
      await page.click(`.ws-auto2-source [data-action="automation-pack-vault"][data-path="${vault}"]`);
      await page.waitForFunction(() => document.querySelector('.ws-auto2-studio-head h2')?.textContent === 'Knowledge vault playbooks');
      assert(await heading(page) === 'Knowledge vault playbooks', await heading(page));
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // Once: at the widget’s smallest size (3 × 2) the report lines give way to the held replies and the catch-up.
  {
    const small = { active: 'Mine', items: [{ id: 'automations', x: 0, y: 0, w: 3, h: 2 }, { id: 'brief', x: 3, y: 0, w: 9, h: 4 }] };
    for (const theme of ['dark', 'light']) {
      const { page, context, errors } = await open({ theme, width: 1000, height: 760, hash: '#/today', automations: true, twin: true, workspace: { today: small } });
      await check(`${theme}-1000: automations-v2 the smallest Automation results card keeps the held replies, then the catch-up`, async () => {
        await page.waitForSelector('.ws-auto-card .ws-auto-held');
        assert(await page.locator('.ws-auto-card .ws-auto-held').isVisible(), 'held replies shown');
        assert(!(await page.locator('.ws-auto-card .ws-auto-pinned').isVisible()), 'report lines hidden at 3 × 2');
        // Open approvals stays inside the tile, not cut off below or beside it.
        const tile = await page.locator('[data-tile="automations"]').boundingBox();
        const approvals = await page.locator('.ws-auto-card .ws-auto-held [data-action="automations-tab"]').boundingBox();
        assert(approvals && approvals.y + approvals.height <= tile.y + tile.height && approvals.x + approvals.width <= tile.x + tile.width, `Open approvals outside the tile: ${JSON.stringify({ tile, approvals })}`);
        // The catch-up line second, below the held one, with Catch up inside the tile too.
        const catchup = await page.locator('.ws-auto-card .ws-auto-catchup-line [data-action="automations-tab"]').boundingBox();
        assert(catchup && catchup.y > approvals.y && catchup.y + catchup.height <= tile.y + tile.height && catchup.x + catchup.width <= tile.x + tile.width, `Catch up outside the tile: ${JSON.stringify({ tile, catchup })}`);
        await settled(page);
        await page.locator('[data-tile="automations"]').screenshot({ path: join(OUT, `${theme}-1000-v2-today-card-small.png`) });
        assert(!(await overflow(page)), `Today overflows: ${await overflow(page)}`);
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
  }
}
