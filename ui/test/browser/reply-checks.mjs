// Browser checks of the reply composer (spec docs/superpowers/specs/2026-11-22-reply-design.md):
// the three-control action line, the ✦ link and change line, Draft options, Teams sends on the
// click, Outlook's short confirm with Return never confirming, the ⌘↩ gate, autosave, Today,
// critical items and Default/Compact parity. Run alone with `WORKSPACE_E2E_ONLY=reply`. This is
// the single home for reply behaviour; related AI-drafting mechanics (options UI, provenance,
// context panel, Stop, failures, Today hover, thread summaries) stay in workspace-e2e.mjs.
// In Default every send goes through Review & send (default view parity design § 7), so the checks
// that send with one click or the short confirm run in Compact; R17–R23 are the guard's.
// `open` is always called before `check` (never inside its callback): `check`'s own look for a
// stray open dialog reads the page `open` last set as current, which must already be this one.
import { CLIP_SELECTORS } from './compact-checks.mjs';

const MORE = '.ws-reply-bar details[data-menu="reply-more"]';
const text = (page, selector) => page.locator(selector).first().innerText();
const plan = (page, value) => page.evaluate(v => { window.__draftPlan = v; }, value);
const lastCall = async (page, name) => (await page.evaluate(() => window.__bridgeCalls)).filter(([op]) => op === name).at(-1)?.[1];
/** `sent(page) = calls(page, 'action_confirm').length` — how many sends actually went out. */
const sent = async (page, calls) => (await calls(page, 'action_confirm')).length;
const openOptions = async page => {
  await page.click(`${MORE} > summary`);
  await page.click(`${MORE} [data-action="ai-draft-options"]`);
  await page.waitForSelector('#draft-options');
  await page.waitForTimeout(150);
};
/** Each fixture id's lane, so `openRow` can switch the list to the lane that shows it. */
const LANE_OF = { 'c-reply-1': 'reply', 'c-reply-2': 'reply', 'm-reply-1': 'reply', 'm-reply-2': 'reply', 'm-critical': 'critical' };
/** Opens row `id` the way a click does, in either view; switches to its lane first (the default
 *  lane is "reply", which does not show a critical item), and waits for its reply bar. */
const openRow = async (page, settled, view, id) => {
  const lane = LANE_OF[id] || 'reply';
  if (!(await page.locator(`.ws-lane[data-lane="${lane}"][aria-selected="true"]`).count())) {
    await page.click(`.ws-lane[data-lane="${lane}"]`);
    await settled(page);
  }
  await page.click(`.ws-inbox-row[data-id="${id}"]`);
  await settled(page);
  await page.waitForSelector(view === 'compact' ? `.ws-crow-body[data-message-id="${id}"] .ws-reply-bar` : `.ws-read[data-message-id="${id}"] .ws-reply-bar`);
};
const barSelector = (view, id) => (view === 'compact' ? `.ws-crow-body[data-message-id="${id}"] .ws-reply-bar` : `.ws-read[data-message-id="${id}"] .ws-reply-bar`);
/** Today's open "Needs your reply" row body. */
const TODAY_ROW = id => `.ws-attention .ws-crow-body[data-message-id="${id}"]`;

/** No element the user would see at this width is clipped: CLIP_SELECTORS plus the hint and the
 *  change line (compact-checks.mjs's own algorithm, with those two added). */
const noClipPlus = page => page.evaluate(selectors => {
  const out = [];
  document.querySelectorAll(selectors.join(',')).forEach(el => {
    if (!el.checkVisibility({ checkOpacityCSS: true, checkVisibilityCSS: true })) return;
    const cs = getComputedStyle(el);
    const heightClip = el.scrollHeight > el.clientHeight + 1;
    const widthClip = el.scrollWidth > el.clientWidth + 1 && cs.textOverflow !== 'ellipsis';
    if (!heightClip && !widthClip) return;
    const sel = selectors.find(s => el.matches(s)) || el.tagName.toLowerCase();
    const label = `${sel}${el.id ? `#${el.id}` : ''}${el.className ? `.${String(el.className).trim().replace(/\s+/g, '.')}` : ''}`;
    out.push(`${label} "${(el.textContent || '').trim().slice(0, 40)}" (${heightClip ? 'height' : 'width'})`);
  });
  return out;
}, [...CLIP_SELECTORS, '.ws-reply-hint', '.ws-reply-change']);

const noOverflow = async (page, assert, what) => {
  const overflow = await page.evaluate(() => Math.max(document.documentElement.scrollWidth - innerWidth, document.getElementById('workspace-main').scrollWidth - document.getElementById('workspace-main').clientWidth));
  assert(overflow <= 0, `${what} overflows by ${overflow}px`);
};

/** The reply bar's direct controls the user can see: the primary, Acknowledge or Snooze ▾, and ⋯. */
const barControls = page => page.evaluate(() => [...document.querySelectorAll('.ws-reply-bar > button, .ws-reply-bar > details')].filter(el => el.checkVisibility({ checkOpacityCSS: true, checkVisibilityCSS: true })).length);

const IDS = ['c-reply-1', 'm-reply-1', 'm-critical'];

const COMPACT = { view: 'compact' };
const REVIEW = '.ws-modal[open]:has-text("Review before sending")';
const CONFIRM = '.ws-modal[open]:has-text("Send this reply?")';
const NO_SUBMIT = 'form[data-form="reply"] :is(button:not([type]), button[type=submit], input[type=submit], input[type=image])';
const REPLIES = { chat: { id: 'c-reply-1', to: 'Jordan' }, mail: { id: 'm-reply-1', to: 'Priya' } };
const BODY = 'See you at 11, with the notes.';
const count = async (page, calls, op) => (await calls(page, op)).length;
const cancelDialog = async page => {
  await page.click('.ws-modal[open] .ws-modal-footer button:has-text("Cancel")');
  await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
};
/** The dialog's own commit button, once its guard (a submit right after it opens) is over. */
const submitDialog = async page => {
  await page.waitForTimeout(450);
  await page.click('.ws-modal[open] button[type=submit]');
};
/** Holds native's next request of `op`; `release` lets it go, and may first hold another one. */
const hold = (page, op) => page.evaluate(o => { window.__release = null; window.__holdNext = o; }, op);
const isHeld = page => page.waitForFunction(() => window.__holdNext === null && typeof window.__release === 'function', null, { timeout: 4000 });
const release = (page, next = null) => page.evaluate(n => {
  const go = window.__release;
  window.__release = null;
  window.__holdNext = n;
  go();
}, next);
const failView = page => page.evaluate(() => { window.__failNext = { op: 'settings_update', code: 'validation', message: 'The view was not saved.' }; });

/**
 * Chooses `view` while a dialog is open, which blocks the mouse: the script clicks a View button
 * it adds, so the app's own click handler and setView run. Added, clicked and removed in one task,
 * before any draw. Throws unless setView ran: in that task it writes the page's data-view (a write
 * of the same value counts too). The caller also checks the settings_update native got.
 */
const changeViewByScript = async (page, assert, view) => {
  const wrote = await page.evaluate(v => {
    const observer = new MutationObserver(() => {});
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-view'] });
    const button = document.createElement('button');
    Object.assign(button, { type: 'button' });
    Object.assign(button.dataset, { action: 'view-set', view: v });
    document.getElementById('workspace-app').append(button);
    button.click();
    const writes = observer.takeRecords().length;
    observer.disconnect();
    button.remove();
    return writes > 0 && document.documentElement.dataset.view === v;
  }, view);
  assert(wrote, `the script's click on ${view} never reached setView`);
};
/** Chooses `view` with Settings' own switch, and checks setView showed it at once. */
const changeViewInSettings = async (page, assert, view) => {
  if (!await page.locator('[data-action="view-set"]').count()) {
    await page.evaluate(() => { window.__workspace.route('settings', 'appearance'); });
    await page.waitForSelector('[data-action="view-set"]');
  }
  await page.evaluate(() => {
    window.__viewWrites = 0;
    window.__viewObserver?.disconnect();
    window.__viewObserver = new MutationObserver(records => { window.__viewWrites += records.length; });
    window.__viewObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-view'] });
  });
  await page.click(`[data-action="view-set"][data-view="${view}"]`);
  await page.waitForFunction(() => window.__viewWrites > 0, null, { timeout: 2000 });
  assert(await page.evaluate(() => window.__viewWrites > 0), `Settings' ${view} never reached setView`);
};
/** The views native was asked to save, once there are `n` of them. */
const savedViews = async (page, n) => {
  await page.waitForFunction(k => window.__bridgeCalls.filter(([op, d]) => op === 'settings_update' && 'view' in d).length >= k, n, { timeout: 4000 });
  return page.evaluate(() => window.__bridgeCalls.filter(([op, d]) => op === 'settings_update' && 'view' in d).map(([, d]) => d.view));
};
const viewNow = page => page.evaluate(() => ({ page: document.documentElement.dataset.view, root: document.getElementById('workspace-app').dataset.view, mirror: localStorage.getItem('codemie.view'), settings: window.__workspace.store.get().snapshot.settings.view || 'default' }));
/** The page, the mirror and the settings end on `view`. */
const viewEnds = async (page, view) => {
  await page.waitForFunction(v => document.documentElement.dataset.view === v && localStorage.getItem('codemie.view') === v
    && (window.__workspace.store.get().snapshot.settings.view || 'default') === v, view, { timeout: 4000 });
  return viewNow(page);
};
/** The text is still in the conversation's box, whichever view shows it now. */
const textStays = async (page, settled, assert, id, want, what) => {
  const view = (await viewNow(page)).page;
  if (!await page.locator(`form[data-form="reply"][data-id="${id}"]`).count()) {
    await page.evaluate(() => window.__workspace.route('inbox'));
    await settled(page);
    if (!await page.locator(`form[data-form="reply"][data-id="${id}"]`).count()) await openRow(page, settled, view, id);
  }
  const value = await page.inputValue('#reply-body');
  assert(value === want, `${what}: the box holds ${JSON.stringify(value)}`);
};

export async function replyChecks({ open, check, assert, shot, settled, calls, OUT }) {
  // R1: three controls, nothing clipped, both themes, both views, three widths, on all three kinds
  // of reply bar (a Teams one-to-one, an Outlook mail, and an unacknowledged critical item).
  for (const theme of ['dark', 'light']) {
    for (const view of ['default', 'compact']) {
      for (const width of [1000, 1440, 1680]) {
        const { page, context } = await open({ theme, width, height: 900, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? { view: 'compact' } : null });
        await check(`reply R1: ${theme} ${view} ${width}: three controls, nothing clipped`, async () => {
          for (const id of IDS) {
            await openRow(page, settled, view, id);
            const count = await barControls(page);
            assert(count === 3, `${id}: the reply bar has ${count} visible direct controls`);
            await noOverflow(page, assert, `${id}`);
            const clipped = await noClipPlus(page);
            assert(clipped.length === 0, `${id}: clipped ${clipped.join(' | ')}`);
            await shot(page, `reply-${theme}-${view}-${width}-${id}`);
          }
        });
        await context.close().catch(() => {});
      }
    }
  }

  // R2: the ✦ link drafts with the remembered options and no instructions/revise; the change line
  // sends the words with the current text; the result shows "(changed: …)" and Restore my text.
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R2 (${theme}): the ✦ link and the change line`, async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      const hint = (await text(page, '.ws-reply-hint')).replace(/\s+/g, ' ').trim();
      assert(hint === 'Write a reply, or ✦ draft with AI', `hint: ${hint}`);
      await plan(page, { outcome: 'hold' });
      await page.click('.ws-reply-hint [data-action="ai-draft-quick"]');
      await page.waitForSelector('.ws-draft-running', { timeout: 4000 });
      const first = await lastCall(page, 'ai_draft');
      assert(first.sourceId === 'c-reply-1' && first.intent === 'reply' && first.tone === 'neutral' && first.length === 'short' && first.includeFreeTimes === false, JSON.stringify(first));
      assert(!('instructions' in first) && !('revise' in first), `the quick draft carried instructions or revise: ${JSON.stringify(first)}`);
      await page.evaluate(() => window.__finishDraft({ outcome: 'ok' }));
      await page.waitForFunction(() => document.getElementById('reply-body')?.value.length > 0, null, { timeout: 4000 });
      assert(await page.locator('#reply-change').count() === 1, 'no change line once the box has text');
      const before = await page.inputValue('#reply-body');
      await plan(page, { outcome: 'ok', ms: 300 });
      await page.fill('#reply-change', 'say 15:00');
      await page.press('#reply-change', 'Enter');
      await page.waitForFunction(text => document.getElementById('reply-body')?.value === `${text} (changed: say 15:00)`, before, { timeout: 4000 });
      const change = await lastCall(page, 'ai_draft');
      assert(change.instructions === 'say 15:00' && change.revise === before, JSON.stringify(change));
      assert(await page.locator('[data-action="ai-draft-restore"]').count() === 1, 'no Restore my text after a change');
      await page.click('[data-action="ai-draft-restore"]');
      await page.waitForFunction(text => document.getElementById('reply-body')?.value === text, before, { timeout: 4000 });
      assert((await calls(page, 'action_prepare')).length === 0, 'the draft flow prepared a send');
    });
    await context.close().catch(() => {});
  }

  // R3: Draft options under ⋯ opens anchored to the ⋯ summary; a tone picked there is drafted.
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R3 (${theme}): Draft options under ⋯`, async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      await openOptions(page);
      const geometry = await page.evaluate(() => {
        const pop = document.getElementById('draft-options').getBoundingClientRect();
        const trigger = document.querySelector('.ws-reply-bar details[data-menu="reply-more"] > summary').getBoundingClientRect();
        return { r: pop.right, triggerR: trigger.right };
      });
      assert(Math.abs(geometry.r - geometry.triggerR) < 2, `popover not anchored to the ⋯ summary: ${JSON.stringify(geometry)}`);
      await page.click('[data-draft-tone="formal"]');
      await plan(page, { outcome: 'ok', ms: 300 });
      await page.click('#draft-options [data-action="ai-draft"]');
      await page.waitForSelector('.ws-draft-provenance', { timeout: 4000 });
      const call = await lastCall(page, 'ai_draft');
      assert(call.tone === 'formal', JSON.stringify(call));
    });
    await context.close().catch(() => {});
  }

  // R4: a Teams reply sends on the click; a double click, or a background sync re-rendering the
  // row mid-send, still sends exactly once.
  for (const theme of ['dark', 'light']) {
    {
      const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R4 (${theme}): a double click on Send to Jordan sends once`, async () => {
        await openRow(page, settled, 'compact', 'c-reply-1');
        await page.fill('#reply-body', 'See you at 11.');
        assert(await text(page, '[data-action="reply-send"]') === 'Send to Jordan', await text(page, '[data-action="reply-send"]'));
        const before = { prepare: (await calls(page, 'action_prepare')).length, confirm: (await calls(page, 'action_confirm')).length };
        await page.dblclick('[data-action="reply-send"]');
        await page.waitForSelector('.ws-reply-status:has-text("Sent to Jordan.")', { timeout: 4000 });
        assert(await page.locator('.ws-modal[open]').count() === 0, 'a Teams send opened a dialog');
        assert((await calls(page, 'action_prepare')).length - before.prepare === 1, 'action_prepare fired more than once');
        assert((await calls(page, 'action_confirm')).length - before.confirm === 1, 'action_confirm fired more than once');
        assert(await page.locator('.ws-reply-status [data-action="source"]:has-text("Open in Teams ↗")').count() === 1, 'no Open in Teams ↗ after the send');
      });
      await context.close().catch(() => {});
    }
    {
      const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R4 (${theme}): a re-render during a Teams send still sends once`, async () => {
        await openRow(page, settled, 'compact', 'c-reply-2');
        await page.fill('#reply-body', 'Approved, go ahead.');
        assert(await text(page, '[data-action="reply-send"]') === 'Send to Release crew', await text(page, '[data-action="reply-send"]'));
        const before = { prepare: (await calls(page, 'action_prepare')).length, confirm: (await calls(page, 'action_confirm')).length };
        await page.evaluate(() => { window.__syncBump = true; });
        await page.click('[data-action="reply-send"]');
        await page.waitForSelector('.ws-reply-status:has-text("Sent to Release crew.")', { timeout: 4000 });
        assert((await calls(page, 'action_prepare')).length - before.prepare === 1, 'a re-render caused action_prepare to fire more than once');
        assert((await calls(page, 'action_confirm')).length - before.confirm === 1, 'a re-render caused action_confirm to fire more than once');
      });
      await context.close().catch(() => {});
    }
  }

  // R13 (C1): Enter on any field inside the reply form (the box, the change line, the lane
  // select under ⋯, Draft options' "Suggest times from my calendar" and its instructions) never
  // sends: the form has no submit button, so implicit submission cannot click Send. A button
  // takes Enter as its own click, so the sweep covers fields only. A real click on Send, and an
  // armed ⌘↩, still send once each in Compact; in Default each opens Review & send.
  for (const theme of ['dark', 'light']) for (const view of ['default', 'compact']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view } });
    await check(`reply R13 (${theme}, ${view}): Enter on a field in the reply form never sends`, async () => {
      const FIELDS = 'form[data-form="reply"] :is(input, select, textarea)';
      const nothingSent = async what => {
        await page.waitForTimeout(300);
        const prepared = (await calls(page, 'action_prepare')).length;
        const confirmed = await sent(page, calls);
        assert(prepared === 0 && confirmed === 0, `Enter on ${what} sent: action_prepare ${prepared}, action_confirm ${confirmed}`);
      };
      const sweep = async where => {
        const n = await page.locator(FIELDS).count();
        let pressed = 0;
        for (let i = 0; i < n; i++) {
          const el = page.locator(FIELDS).nth(i);
          if (!(await el.isVisible()) || await el.isDisabled()) continue;
          const name = await el.evaluate(x => x.id || x.getAttribute('aria-label') || x.name || x.tagName);
          await el.focus();
          await page.keyboard.press('Enter');
          await nothingSent(`${where} › ${name}`);
          pressed++;
        }
        return pressed;
      };
      await openRow(page, settled, view, 'c-reply-1');
      await page.fill('#reply-body', 'See you at 11.');

      await openOptions(page);
      await page.focus('#draft-free-times');
      await page.keyboard.press('Enter');
      await nothingSent('"Suggest times from my calendar"');
      assert(await sweep('Draft options') >= 3, 'the Draft options sweep pressed too few fields');
      await page.click('[data-action="ai-draft-cancel"]');
      await page.waitForSelector('#draft-options', { state: 'detached' });

      await page.click(`${MORE} > summary`);
      await page.waitForSelector(`${MORE}[open]`);
      await page.focus(`${MORE} select`);
      await page.keyboard.press('Enter');
      await nothingSent('the "Move to lane" select');
      await page.keyboard.press('Escape');
      await page.click(`${MORE} > summary`);
      await page.waitForSelector(`${MORE}[open]`);
      assert(await sweep('the ⋯ menu') >= 3, 'the ⋯ menu sweep pressed too few fields');
      await page.keyboard.press('Escape');
      if (await page.locator(`${MORE}[open]`).count()) await page.click(`${MORE} > summary`);
      await page.waitForSelector(`${MORE}[open]`, { state: 'detached' });
      assert(await sweep('the reply form') >= 2, 'the reply form sweep pressed too few fields');

      assert(await page.locator(NO_SUBMIT).count() === 0, 'the reply form has a submit-capable button');
      if (view === 'default') {
        await page.click('[data-action="reply-send"]');
        await page.waitForSelector(REVIEW);
        await cancelDialog(page);
        await page.click('#reply-body');
        await page.keyboard.type(' One more thing.');
        await page.keyboard.press('Meta+Enter');
        await page.waitForSelector(REVIEW);
        assert(await sent(page, calls) === 0 && (await calls(page, 'action_prepare')).length === 2, `Default recorded ${await sent(page, calls)} confirms`);
        return;
      }
      await page.click('[data-action="reply-send"]');
      await page.waitForSelector('.ws-reply-status:has-text("Sent to Jordan.")', { timeout: 4000 });
      assert(await sent(page, calls) === 1 && (await calls(page, 'action_prepare')).length === 1, `a click on Send recorded ${await sent(page, calls)} confirms`);
      // The sweep's Enter in the box added line breaks to the reply; the sent text still leaves the box.
      assert(await page.inputValue('#reply-body') === '', `the box kept the sent text: ${JSON.stringify(await page.inputValue('#reply-body'))}`);

      await page.click('#reply-body');
      await page.keyboard.type('One more thing.');
      await page.keyboard.press('Meta+Enter');
      await page.waitForFunction(() => window.__bridgeCalls.filter(([op]) => op === 'action_confirm').length === 2, null, { timeout: 4000 });
      await page.waitForTimeout(300);
      assert(await sent(page, calls) === 2 && (await calls(page, 'action_prepare')).length === 2, `an armed ⌘↩ recorded ${await sent(page, calls)} confirms in all`);
      assert((await lastCall(page, 'action_prepare'))?.body === 'One more thing.', JSON.stringify(await lastCall(page, 'action_prepare')));
    });
    await context.close().catch(() => {});
  }

  // R14 (I1): text typed while a Teams send is in flight stays in the box and is saved; only the
  // text that was sent leaves.
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R14 (${theme}): text typed during a Teams send survives it`, async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
      await page.fill('#reply-body', 'See you at 11.');
      await page.evaluate(() => { window.__confirmHold = true; window.__finishConfirm = null; });
      await page.click('[data-action="reply-send"]');
      await page.waitForFunction(() => typeof window.__finishConfirm === 'function', null, { timeout: 4000 });
      await page.focus('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type(' Also, bring the deck.');
      await page.evaluate(() => { window.__confirmHold = false; window.__finishConfirm(); });
      await page.waitForSelector('.ws-reply-status:has-text("Sent to Jordan.")', { timeout: 4000 });
      await settled(page);
      await page.waitForTimeout(300);
      const want = 'See you at 11. Also, bring the deck.';
      assert((await lastCall(page, 'action_prepare'))?.body === 'See you at 11.', JSON.stringify(await lastCall(page, 'action_prepare')));
      assert(await page.inputValue('#reply-body') === want, `the box lost the new text: "${await page.inputValue('#reply-body')}"`);
      const saves = await calls(page, 'draft_save');
      assert(saves.at(-1)?.text === want, `the new text was not saved: ${JSON.stringify(saves.map(d => d.text))}`);
      await openRow(page, settled, 'compact', 'm-reply-1');
      await openRow(page, settled, 'compact', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === want, `the new text did not survive re-opening: "${await page.inputValue('#reply-body')}"`);
    });
    await context.close().catch(() => {});
  }

  // R5: without chat_send and mail_send the primary is Copy reply; ⋯ offers a read-only link.
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox' });
    await check(`reply R5 (${theme}): sending not allowed shows Copy reply and a read-only link`, async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.locator('[data-action="reply-send"]').count() === 0, 'Send shows without permission');
      assert(await text(page, '[data-action="reply-copy"]') === 'Copy reply', await text(page, '[data-action="reply-copy"]'));
      await page.click(`${MORE} > summary`);
      assert(/Reply in Teams ↗/.test(await text(page, `${MORE} [data-action="source"]`)), await text(page, `${MORE} [data-action="source"]`));
      await page.keyboard.press('Escape');
      await page.evaluate(() => { navigator.clipboard.writeText = async t => { window.__copied = t; }; });
      await page.fill('#reply-body', 'See you at 11.');
      const before = (await calls(page, 'action_prepare')).length;
      await page.click('[data-action="reply-copy"]');
      await page.waitForFunction(() => window.__copied === 'See you at 11.', null, { timeout: 4000 });
      assert((await calls(page, 'action_prepare')).length === before, 'Copy reply prepared a native send');

      await openRow(page, settled, 'default', 'm-reply-1');
      await page.click(`${MORE} > summary`);
      assert(/Reply in Outlook ↗/.test(await text(page, `${MORE} [data-action="source"]`)), await text(page, `${MORE} [data-action="source"]`));
    });
    await context.close().catch(() => {});
  }

  // R6: the Outlook confirm's lines, Return never confirms it (focused on Cancel, or tabbed to
  // Send), a click sends, a redirected Reply-To is tagged "(new)", and a changed destination is
  // refused inline with the text kept.
  for (const theme of ['dark', 'light']) {
    {
      const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R6 (${theme}): the mail confirm, and Return never confirms it`, async () => {
        await openRow(page, settled, 'compact', 'm-reply-1');
        await page.fill('#reply-body', 'Looks good, thanks.');
        await page.click('[data-action="reply-send"]');
        await page.waitForSelector('.ws-modal[open]:has-text("Send this reply?")');
        const body = await text(page, '.ws-modal[open] .ws-modal-body');
        assert(body.includes('To: priya.n@example.test') && body.includes('Subject: Review: Q4 workspace roadmap') && body.includes('Signature: none — Connect sends your text as written') && !body.includes('Cc:'), body);
        assert(await page.evaluate(() => document.activeElement?.textContent.trim() === 'Cancel'), 'Cancel is not focused');
        await page.keyboard.press('Enter');
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
        assert(await sent(page, calls) === 0, 'Return on Cancel sent the reply');

        await page.click('[data-action="reply-send"]');
        await page.waitForSelector('.ws-modal[open]:has-text("Send this reply?")');
        await page.keyboard.press('Tab');
        await page.waitForFunction(() => document.activeElement?.type === 'submit');
        await page.keyboard.press('Enter');
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
        assert(await sent(page, calls) === 0, 'Return after Tab to Send sent the reply');

        await page.click('[data-action="reply-send"]');
        await page.waitForSelector('.ws-modal[open]:has-text("Send this reply?")');
        await page.waitForTimeout(450); // the dialog's commit guard ignores a click right after it opens
        await page.click('.ws-modal[open] button[type=submit]');
        await page.waitForSelector('.ws-reply-status:has-text("Sent to Priya.")', { timeout: 4000 });
        assert(await sent(page, calls) === 1, `clicking Send sent ${await sent(page, calls)} times`);
      });
      await context.close().catch(() => {});
    }
    {
      const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R6 (${theme}): a redirected Reply-To is tagged "(new)"`, async () => {
        await openRow(page, settled, 'compact', 'm-reply-1');
        await page.evaluate(() => { window.__replyTo = 'assistant@other.test'; });
        await page.fill('#reply-body', 'Looks good, thanks.');
        await page.click('[data-action="reply-send"]');
        await page.waitForSelector('.ws-modal[open]:has-text("Send this reply?")');
        assert((await text(page, '.ws-modal[open] .ws-modal-body')).includes('To: assistant@other.test (new)'), await text(page, '.ws-modal[open] .ws-modal-body'));
      });
      await context.close().catch(() => {});
    }
    {
      const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R6 (${theme}): a changed destination is refused inline, with the text kept`, async () => {
        await openRow(page, settled, 'compact', 'm-reply-1');
        await page.evaluate(() => { window.__replyToChanged = true; });
        await page.fill('#reply-body', 'Looks good, thanks.');
        await page.click('[data-action="reply-send"]');
        await page.waitForSelector('.ws-modal[open]:has-text("Send this reply?")');
        await page.waitForTimeout(450); // the dialog's commit guard ignores a click right after it opens
        await page.click('.ws-modal[open] button[type=submit]');
        await page.waitForSelector('.ws-modal[open] .ws-modal-error:has-text("The Outlook message or reply destination changed")');
        assert(await page.locator('.ws-modal[open]').count() === 1, 'the conflict closed the dialog');
        assert(await page.locator('.ws-reply-status:has-text("Sent to Priya.")').count() === 0, 'a refused confirm still shows as sent');
        await page.click('.ws-modal[open] button:has-text("Cancel")');
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
        assert(await page.locator('#reply-body').inputValue() === 'Looks good, thanks.', 'the box lost its text after a refused confirm');
      });
      await context.close().catch(() => {});
    }
  }

  // R7: ⌘↩ sends only once the user has clicked or typed in the box, never on a held key and
  // never with a popover, sheet or menu open; on a mail reply it opens the confirm, which eats its
  // own ⌘↩ without sending.
  for (const theme of ['dark', 'light']) {
    {
      const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R7 (${theme}): ⌘↩ waits for a touch, ignores a repeat, and a menu blocks it`, async () => {
        await openRow(page, settled, 'compact', 'c-reply-1');
        await plan(page, { outcome: 'hold' });
        await page.click('.ws-reply-hint [data-action="ai-draft-quick"]');
        await page.waitForSelector('.ws-draft-running', { timeout: 4000 });
        // No bracket choice left open, so Send (a click or ⌘↩) goes straight through.
        await page.evaluate(() => window.__finishDraft({ outcome: 'ok', text: 'Sure, the notes are attached.', questions: [] }));
        await page.waitForFunction(() => document.getElementById('reply-body')?.value.length > 0, null, { timeout: 4000 });
        let before = (await calls(page, 'action_prepare')).length;
        await page.focus('#reply-body');
        await page.keyboard.press('Meta+Enter');
        await page.waitForTimeout(350);
        assert((await calls(page, 'action_prepare')).length === before, 'an untouched draft was sent by ⌘↩');

        await page.click('#reply-body');
        await page.keyboard.press('Meta+Enter');
        await page.waitForSelector('.ws-reply-status:has-text("Sent to Jordan.")', { timeout: 4000 });
        assert(await sent(page, calls) === 1, `a touched box's ⌘↩ sent ${await sent(page, calls)} times`);

        await plan(page, { outcome: 'hold' });
        await page.click('.ws-reply-hint [data-action="ai-draft-quick"]');
        await page.waitForSelector('.ws-draft-running', { timeout: 4000 });
        await page.evaluate(() => window.__finishDraft({ outcome: 'ok', text: 'Glad to help.', questions: [] }));
        await page.waitForFunction(() => document.getElementById('reply-body')?.value.length > 0, null, { timeout: 4000 });
        await page.click('#reply-body');
        await page.keyboard.type(' ok');
        await page.click(`${MORE} > summary`);
        await page.waitForSelector(`${MORE}[open]`);
        before = (await calls(page, 'action_prepare')).length;
        await page.keyboard.press('Meta+Enter');
        await page.waitForTimeout(350);
        assert((await calls(page, 'action_prepare')).length === before, '⌘↩ sent while the ⋯ menu was open');
        await page.keyboard.press('Escape');
        await page.waitForSelector(`${MORE}[open]`, { state: 'detached' });

        await page.evaluate(() => document.getElementById('reply-body').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, repeat: true, bubbles: true, cancelable: true })));
        await page.waitForTimeout(350);
        assert((await calls(page, 'action_prepare')).length === before, 'a held ⌘↩ sent');

        await page.click('#reply-body');
        await page.keyboard.press('Meta+Enter');
        await page.waitForSelector('.ws-reply-status:has-text("Sent to Jordan.")', { timeout: 4000 });
        assert(await sent(page, calls) === 2, `the second send recorded ${await sent(page, calls)} confirms`);
        const afterSendPrepare = (await calls(page, 'action_prepare')).length;
        await page.keyboard.press('Meta+Enter');
        await page.waitForTimeout(350);
        assert((await calls(page, 'action_prepare')).length === afterSendPrepare, 'the emptied box after a send still sent on ⌘↩');
      });
      await context.close().catch(() => {});
    }
    {
      const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R7 (${theme}): ⌘↩ on a touched mail reply opens the confirm; Enter inside it sends nothing`, async () => {
        await openRow(page, settled, 'compact', 'm-reply-1');
        await page.click('#reply-body');
        await page.keyboard.type('Looks good.');
        await page.keyboard.press('Meta+Enter');
        await page.waitForSelector('.ws-modal[open]:has-text("Send this reply?")');
        await page.keyboard.press('Meta+Enter');
        await page.waitForTimeout(350);
        assert(await sent(page, calls) === 0, 'Meta+Enter inside the confirm sent the reply');
      });
      await context.close().catch(() => {});
    }
  }

  // R8: drafts running and finishing, autosave, a view switch, a route change and bare re-renders
  // never call the native send path.
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R8 (${theme}): nothing sends without a click`, async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      await page.fill('#reply-body', 'typing away');
      await page.waitForSelector('.ws-reply-status:has-text("Saved on this device")', { timeout: 4000 });
      await plan(page, { outcome: 'hold' });
      await page.fill('#reply-body', '');
      await page.click('.ws-reply-hint [data-action="ai-draft-quick"]');
      await page.waitForSelector('.ws-draft-running', { timeout: 4000 });
      await page.evaluate(() => window.__finishDraft({ outcome: 'ok' }));
      await page.waitForFunction(() => document.getElementById('reply-body')?.value.length > 0, null, { timeout: 4000 });
      await page.evaluate(() => window.__workspace.route('settings', 'appearance'));
      await settled(page);
      await page.click('[data-action="view-set"][data-view="compact"]');
      await settled(page);
      await page.click('[data-action="view-set"][data-view="default"]');
      await settled(page);
      await page.evaluate(() => window.__workspace.route('today'));
      await settled(page);
      await page.evaluate(() => window.__workspace.route('inbox'));
      await settled(page);
      for (let i = 0; i < 5; i++) await page.evaluate(() => window.__workspace.render());
      assert((await calls(page, 'action_prepare')).length === 0, 'something prepared a send with no click');
      assert((await calls(page, 'action_confirm')).length === 0, 'something confirmed a send with no click');
    });
    await context.close().catch(() => {});
  }

  // R9 (Review Focus 4): autosave is 1.5 s after typing stops, flushes at once before a selection
  // change, and the saved text is still there when the conversation re-opens.
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R9 (${theme}): autosave, and a flush before a selection change`, async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.locator('[data-action="draft-save"]').count() === 0, 'a manual Save control exists');
      await page.fill('#reply-body', 'keep me');
      await page.waitForTimeout(1600);
      const saves = await calls(page, 'draft_save');
      assert(saves.some(d => d.text === 'keep me'), `no autosave of "keep me": ${JSON.stringify(saves.map(d => d.text))}`);
      assert(await text(page, '.ws-reply-status') === 'Saved on this device', await text(page, '.ws-reply-status'));

      await page.click('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type(' and me');
      await openRow(page, settled, 'default', 'm-reply-1');
      const after = await calls(page, 'draft_save');
      assert(after.some(d => d.text === 'keep me and me'), `no flush of "keep me and me" before the row switched: ${JSON.stringify(after.map(d => d.text))}`);

      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === 'keep me and me', `the box did not hold its text: ${await page.inputValue('#reply-body')}`);
    });
    await context.close().catch(() => {});
  }

  // R10: Today's "Needs your reply" › Draft reply opens the row in place on Today (both views)
  // with a draft running; ⌘↩ right after prepares nothing (no touch yet).
  for (const view of ['default', 'compact']) {
    const { page, context } = await open({ theme: 'dark', hash: '#/today', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? { view: 'compact' } : null });
    await check(`reply R10 (${view}): Today Draft reply opens the row in place with a draft running`, async () => {
      await plan(page, { outcome: 'hold' });
      await page.waitForSelector('.ws-attention [data-action="draft-reply"][data-id="c-reply-2"]');
      const before = (await calls(page, 'action_prepare')).length;
      await page.click('.ws-attention [data-action="draft-reply"][data-id="c-reply-2"]');
      await page.waitForSelector(`${TODAY_ROW('c-reply-2')} .ws-draft-running`);
      assert(await page.evaluate(() => location.hash) === '#/today', 'Draft reply left Today');
      await page.waitForTimeout(300);
      await page.keyboard.press('Meta+Enter');
      await page.waitForTimeout(300);
      assert((await calls(page, 'action_prepare')).length === before, '⌘↩ right after Today Draft reply prepared a send');
      await shot(page, `reply-today-${view}`);
    });
    await context.close().catch(() => {});
  }

  // R16 (reply design ruling 19, amended): a Today row opens in place with the thread, the
  // composer and the named Send; ✦ draft runs there, in Compact a Teams Send sends once on the
  // click and a mail Send asks the short confirm, in Default both open Review & send, one row is open at a time, a click again or Esc closes it, and
  // nothing overflows. Both views, both themes, 1000 and 1440.
  for (const theme of ['dark', 'light']) {
    for (const view of ['default', 'compact']) {
      for (const width of [1000, 1440]) {
        const { page, context, errors } = await open({ theme, width, height: 900, hash: '#/today', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? { view: 'compact' } : null });
        await check(`reply R16: ${theme} ${view} ${width}: a Today row opens in place, drafts and sends`, async () => {
          const jordan = TODAY_ROW('c-reply-1');
          await page.click('.ws-attention .ws-msg-row[data-id="c-reply-1"]');
          await page.waitForSelector(`${jordan} .ws-reply-bar`);
          assert(await page.locator('.ws-attention .ws-msg-row[data-id="c-reply-1"][aria-expanded="true"]').count() === 1, 'the row is not marked open');
          assert(await page.locator(`${jordan} .ws-thread-compact .ws-bubble`).count() > 0, 'no thread under the row');
          assert(await page.locator('#reply-body').count() === 1, 'not exactly one reply box');
          assert(await text(page, `${jordan} [data-action="reply-send"]`) === 'Send to Jordan', await text(page, `${jordan} [data-action="reply-send"]`));
          const hint = await page.locator(`${jordan} .ws-reply-hint`).evaluate(el => el.textContent.replace(/\s+/g, ' ').trim());
          assert(hint === 'Write a reply, or ✦ draft with AI', hint);
          assert(await page.evaluate(() => location.hash) === '#/today', 'opening the row left Today');
          await noOverflow(page, assert, 'Today with a row open');
          const tileOverflow = await page.locator('.ws-attention').evaluate(el => {
            const body = el.querySelector('.ws-tile-body') || el;
            return body.scrollWidth - body.clientWidth;
          });
          assert(tileOverflow <= 0, `the widget scrolls sideways by ${tileOverflow}px`);
          await shot(page, `reply-today-open-${theme}-${view}-${width}`);

          // ✦ draft in place; an untouched draft never sends on ⌘↩, the click sends it once.
          await plan(page, { outcome: 'hold' });
          await page.click(`${jordan} .ws-reply-hint [data-action="ai-draft-quick"]`);
          await page.waitForSelector(`${jordan} .ws-draft-running`, { timeout: 4000 });
          assert((await lastCall(page, 'ai_draft'))?.sourceId === 'c-reply-1', JSON.stringify(await lastCall(page, 'ai_draft')));
          await page.evaluate(() => window.__finishDraft({ outcome: 'ok', text: 'Sure, the notes are attached.', questions: [] }));
          await page.waitForFunction(() => document.getElementById('reply-body')?.value.length > 0, null, { timeout: 4000 });
          const before = (await calls(page, 'action_prepare')).length;
          await page.focus('#reply-body');
          await page.keyboard.press('Meta+Enter');
          await page.waitForTimeout(350);
          assert((await calls(page, 'action_prepare')).length === before, 'an untouched draft was sent by ⌘↩');
          await page.click(`${jordan} [data-action="reply-send"]`);
          // What has gone out: the Compact click sent it; Default's opened Review & send, cancelled here.
          const gone = view === 'compact' ? 1 : 0;
          if (view === 'compact') await page.waitForSelector(`${jordan} .ws-reply-status:has-text("Sent to Jordan.")`, { timeout: 4000 });
          else {
            await page.waitForSelector(REVIEW);
            await cancelDialog(page);
            assert(await page.inputValue('#reply-body') === 'Sure, the notes are attached.', 'Cancel changed the text');
          }
          await page.waitForTimeout(300);
          assert(await sent(page, calls) === gone, `Teams Send sent ${await sent(page, calls)} times`);

          // Another row opens and the first closes; the mail reply autosaves and Send asks first.
          const priya = TODAY_ROW('m-reply-1');
          await page.click('.ws-attention .ws-msg-row[data-id="m-reply-1"]');
          await page.waitForSelector(`${priya} .ws-reply-bar`);
          assert(await page.locator('.ws-attention .ws-crow-body').count() === 1, 'more than one row open');
          await page.click('#reply-body');
          await page.keyboard.type('Looks good.');
          await page.waitForTimeout(1600);
          assert((await calls(page, 'draft_save')).some(d => d.text === 'Looks good.'), 'no autosave of the Today reply');
          await page.click(`${priya} [data-action="reply-send"]`);
          await page.waitForSelector(view === 'compact' ? CONFIRM : REVIEW);
          assert((await text(page, '.ws-modal[open] .ws-modal-body')).includes(view === 'compact' ? 'To: priya.n@example.test' : 'priya.n@example.test'), await text(page, '.ws-modal[open] .ws-modal-body'));
          await page.click('.ws-modal[open] button:has-text("Cancel")');
          await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
          assert(await sent(page, calls) === gone, 'Cancel sent the mail reply');

          // A click again closes the row; Esc closes it too.
          await page.click('.ws-attention .ws-msg-row[data-id="m-reply-1"]');
          await page.waitForSelector(`${priya}`, { state: 'detached' });
          await page.click('.ws-attention .ws-msg-row[data-id="m-reply-1"]');
          await page.waitForSelector(`${priya} .ws-reply-bar`);
          await page.focus('.ws-attention .ws-msg-row[data-id="m-reply-1"]');
          await page.keyboard.press('Escape');
          await page.waitForSelector('.ws-attention .ws-crow-body', { state: 'detached' });
          assert(await page.evaluate(() => document.activeElement?.dataset.id) === 'm-reply-1', 'focus did not go back to the row');
          assert(errors.length === 0, errors.join(' | '));
        });
        await context.close().catch(() => {});
      }
    }
  }

  // R16 (short widget, reply design ruling 20): "Needs your reply" shrunk to Height M (≈344 px,
  // the closest grid row count to the reported ~380 px widget) still keeps the composer reachable:
  // the reply textarea's bounding box sits fully inside the widget's own visible area, both after
  // opening a row and after Draft reply fills the box. Both views.
  for (const view of ['default', 'compact']) {
    const { page, context, errors } = await open({ theme: 'dark', width: 1200, height: 900, hash: '#/today', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? { view: 'compact' } : null });
    await check(`reply R16 (${view}): a short Today widget (~380 px) still shows the composer`, async () => {
      await page.click('[data-tile="inbox"] [data-menu="today-w-inbox"] > summary');
      await page.click('[data-tile="inbox"] [data-menu="today-w-inbox"] [data-action="today-height"][data-h="5"]');
      await page.waitForSelector('[data-tile="inbox"][style*="--h:5"]');
      const insideWidget = () => page.evaluate(() => {
        const field = document.getElementById('reply-body')?.getBoundingClientRect();
        const widget = document.querySelector('[data-tile="inbox"]')?.getBoundingClientRect();
        if (!field || !widget) return false;
        return field.top >= widget.top - 0.5 && field.bottom <= widget.bottom + 0.5 && field.left >= widget.left - 0.5 && field.right <= widget.right + 0.5;
      });
      const jordan = TODAY_ROW('c-reply-1');
      await page.click('.ws-attention .ws-msg-row[data-id="c-reply-1"]');
      await page.waitForSelector(`${jordan} .ws-reply-bar`);
      assert(await insideWidget(), 'the composer is not fully inside the short widget after opening the row');
      await shot(page, `reply-today-short-${view}`);

      await plan(page, { outcome: 'hold' });
      await page.click(`${jordan} .ws-reply-hint [data-action="ai-draft-quick"]`);
      await page.waitForSelector(`${jordan} .ws-draft-running`, { timeout: 4000 });
      assert(await insideWidget(), 'the composer is not fully inside the short widget while a draft runs');
      await page.evaluate(() => window.__finishDraft({ outcome: 'ok', text: 'Sure, will do.', questions: [] }));
      await page.waitForFunction(() => document.getElementById('reply-body')?.value.length > 0, null, { timeout: 4000 });
      assert(await insideWidget(), 'the composer is not fully inside the short widget after Draft reply filled the box');
      await shot(page, `reply-today-short-draft-${view}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // R11: an unacknowledged critical item's bar is Send, Acknowledge and ⋯; ⋯ holds Snooze and its
  // four choices; Acknowledge records the decision.
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R11 (${theme}): a critical item's bar is Send, Acknowledge, ⋯`, async () => {
      await openRow(page, settled, 'default', 'm-critical');
      assert(await text(page, '[data-action="reply-send"]').then(t => t.startsWith('Send')), await text(page, '[data-action="reply-send"]'));
      assert(await page.locator('[data-action="message-ack"]').count() === 1, 'no Acknowledge control');
      assert(await barControls(page) === 3, 'not exactly three direct controls');
      await page.click(`${MORE} > summary`);
      const panel = await text(page, `${MORE} .ws-menu-panel`);
      // The "Snooze" label renders upper-case via CSS text-transform: compare case-folded.
      assert(panel.toLowerCase().includes('snooze'), panel);
      assert(await page.locator(`${MORE} [data-action="message-snooze"]`).count() === 4, 'not four snooze choices');
      await page.keyboard.press('Escape');
      await page.click('[data-action="message-ack"]');
      await page.waitForTimeout(300);
      const ack = await lastCall(page, 'inbox_decision');
      assert(ack.action === 'acknowledge', JSON.stringify(ack));
    });
    await context.close().catch(() => {});
  }

  // R15 (ask-capture § 11): ⌘K works in the reply box too: it focuses the Ask field with the open
  // message as its About, Esc gives focus back to the box with its words, Enter asks once and
  // sends nothing from the composer (its ⌘↩ and Enter never see the field's keys).
  for (const view of ['default', 'compact']) {
    const { page, context, errors } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? { view: 'compact' } : null, features: true });
    await check(`reply R15 (${view}): ⌘K inside the reply box focuses the Ask field and sends no reply`, async () => {
      await openRow(page, settled, view, 'c-reply-1');
      await page.fill('#reply-body', 'See you at 11.');
      await page.focus('#reply-body');
      await page.keyboard.press('ControlOrMeta+KeyK');
      await page.waitForFunction(() => document.activeElement?.id === 'ask-input');
      await page.waitForSelector('.ws-ask-chip:has-text("About: Jordan Lee · Teams ·")');
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => document.activeElement?.id === 'reply-body');
      assert(await page.inputValue('#reply-body') === 'See you at 11.', 'the reply lost its words');
      await page.keyboard.press('ControlOrMeta+KeyK');
      await page.waitForFunction(() => document.activeElement?.id === 'ask-input');
      await page.keyboard.type('When did Jordan ask?');
      await page.keyboard.press('ControlOrMeta+Enter');
      await page.waitForFunction(() => location.hash.startsWith('#/ask/'));
      await page.waitForTimeout(300);
      const starts = await calls(page, 'ask_start');
      assert(starts.length === 1 && starts[0].about?.recordId === 'c-reply-1', JSON.stringify(starts));
      assert((await calls(page, 'action_prepare')).length === 0 && await sent(page, calls) === 0, 'the composer sent');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // R12: Default and Compact draw c-reply-1's reply bar identically (any id or aria-controls
  // stripped first, in case either view ever grows one).
  for (const theme of ['dark', 'light']) {
    const { page: d, context: dc } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    const { page: c, context: cc } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view: 'compact' } });
    await check(`reply R12 (${theme}): the reply bar is identical in Default and Compact`, async () => {
      const normalize = html => html.replace(/\s(id|aria-controls)="[^"]*"/g, '');
      await openRow(d, settled, 'default', 'c-reply-1');
      await openRow(c, settled, 'compact', 'c-reply-1');
      const defaultHtml = normalize(await d.locator(barSelector('default', 'c-reply-1')).evaluate(el => el.outerHTML));
      const compactHtml = normalize(await c.locator(barSelector('compact', 'c-reply-1')).evaluate(el => el.outerHTML));
      assert(defaultHtml === compactHtml, `Default and Compact reply bars differ:\nDefault: ${defaultHtml}\nCompact: ${compactHtml}`);
    });
    await dc.close().catch(() => {});
    await cc.close().catch(() => {});
  }

  // R17: in Default, the Send button and ⌘↩, for Teams and Outlook, open Review & send. Nothing is
  // confirmed before its "Send reply", nor on Cancel or Return; then exactly once. The text and its
  // saved draft stay, the toast shows, and no recipient is marked "(new)".
  for (const theme of ['dark', 'light']) for (const [channel, { id, to }] of Object.entries(REPLIES)) for (const how of ['click', '⌘↩']) {
    const { page, context, errors } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R17 (${theme}, ${channel}, ${how}): Default reviews every send`, async () => {
      const send = async () => {
        if (how === 'click') await page.click('[data-action="reply-send"]');
        else {
          await page.click('#reply-body');
          await page.keyboard.press('Meta+Enter');
        }
        await page.waitForSelector(REVIEW);
      };
      await openRow(page, settled, 'default', id);
      await page.evaluate(() => { window.__replyTo = 'assistant@other.test'; });
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      await send();
      const dialog = await text(page, '.ws-modal[open] .ws-modal-body');
      assert(dialog.includes(BODY) && !dialog.includes('(new)'), dialog);
      if (channel === 'mail') assert(dialog.includes('assistant@other.test'), dialog);
      assert(await text(page, '.ws-modal[open] button[type=submit]') === 'Send reply', 'no Send reply');
      assert(await page.locator(CONFIRM).count() === 0, 'the short confirm opened');
      assert(await count(page, calls, 'action_prepare') === 1 && await sent(page, calls) === 0, 'something was confirmed before Send reply');
      await page.waitForTimeout(250);
      if (how === 'click') await shot(page, `reply-review-default-${theme}-${channel}`);
      await cancelDialog(page);
      assert(await sent(page, calls) === 0, 'Cancel sent the reply');
      await textStays(page, settled, assert, id, BODY, 'Cancel');

      await send();
      await page.keyboard.press('Enter');
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      assert(await sent(page, calls) === 0, 'Return sent the reply');
      await textStays(page, settled, assert, id, BODY, 'Return');

      await send();
      await submitDialog(page);
      await page.waitForSelector('.ws-toast:has-text("Sent for delivery.")', { timeout: 4000 });
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await page.waitForTimeout(1900);
      assert(await sent(page, calls) === 1 && await count(page, calls, 'action_prepare') === 3, `Send reply recorded ${await sent(page, calls)} confirms`);
      await textStays(page, settled, assert, id, BODY, 'after Send reply');
      const stored = await page.evaluate(i => window.__workspace.store.get().snapshot.records.find(r => r.kind === 'draft' && r.id === `manual:${i}`)?.data.text, id);
      assert(stored === BODY, `the saved draft is ${JSON.stringify(stored)}`);
      assert(await page.locator(`.ws-reply-status:has-text("Sent to ${to}")`).count() === 0, 'Compact’s sent line shows in Default');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // R18 (R41): until Default has its own submit button, submitting the form does nothing in either view.
  for (const view of ['default', 'compact']) for (const [channel, { id }] of Object.entries(REPLIES)) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view } });
    await check(`reply R18 (${view}, ${channel}): submitting the form saves, prepares, confirms and opens nothing`, async () => {
      await openRow(page, settled, view, id);
      const before = await page.evaluate(() => window.__bridgeCalls.length);
      // Set without an input event: no autosave is due, so any save would be the submit's.
      const submitted = await page.evaluate(body => {
        const field = document.getElementById('reply-body');
        field.value = body;
        let heard = 0;
        field.form.addEventListener('submit', () => { heard++; }, { once: true });
        field.form.requestSubmit();
        return heard;
      }, BODY);
      assert(submitted === 1, 'the form was not submitted');
      await page.waitForTimeout(700);
      const after = (await page.evaluate(n => window.__bridgeCalls.slice(n), before)).map(([op]) => op).filter(op => /^(draft_save|action_)/.test(op));
      assert(after.length === 0 && await page.locator('.ws-modal[open]').count() === 0, `submitting the form did ${after.join() || 'open a dialog'}`);
    });
    await context.close().catch(() => {});
  }

  // R19: a Compact send overtaken by a change to Default, held at each step: the save, the prepare
  // and the read after it (the snapshot still says Compact). It opens Review & send and confirms
  // nothing; also when the view's save fails, or the view goes back to Compact. Settings' own switch.
  for (const [channel, { id }] of Object.entries(REPLIES)) for (const at of ['save', 'prepare', 'read']) for (const then of ['saved', 'fails', 'back']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R19 (${channel}): Default chosen during the ${at} of a Compact send (${then}) opens Review & send`, async () => {
      await openRow(page, settled, 'compact', id);
      await page.fill('#reply-body', BODY);
      await hold(page, at === 'save' ? 'draft_save' : 'action_prepare');
      await page.click('[data-action="reply-send"]');
      await isHeld(page);
      if (at === 'read') {
        await release(page, 'changes_since');
        await isHeld(page);
        assert(await count(page, calls, 'action_prepare') === 1, 'the read held is not the one after the prepare');
      }
      if (then === 'fails') await failView(page);
      await changeViewInSettings(page, assert, 'default');
      if (then === 'back') await changeViewInSettings(page, assert, 'compact');
      assert((await viewNow(page)).settings === 'compact', 'the snapshot no longer says Compact');
      assert(await page.locator('.ws-modal[open]').count() === 0 && await sent(page, calls) === 0, 'the send went on while it was held');
      await release(page);
      await page.waitForSelector(REVIEW, { timeout: 5000 });
      assert((await text(page, '.ws-modal[open] .ws-modal-body')).includes(BODY), 'Review & send has another text');
      if (then === 'fails') {
        await page.waitForFunction(() => window.__failNext === null, null, { timeout: 4000 });
        await page.waitForSelector('.ws-toast:has-text("The view was not saved.")', { timeout: 4000 });
      } else {
        const views = await savedViews(page, then === 'back' ? 2 : 1);
        assert(views.join() === (then === 'back' ? 'default,compact' : 'default'), `native was asked for ${views}`);
      }
      const want = then === 'saved' ? 'default' : 'compact';
      const ends = await viewEnds(page, want);
      assert(ends.root === want, JSON.stringify(ends));
      await page.waitForTimeout(300);
      assert(await page.locator(CONFIRM).count() === 0 && await page.locator('.ws-modal[open]').count() === 1, 'not exactly the review dialog');
      assert(await count(page, calls, 'action_prepare') === 1 && await sent(page, calls) === 0, `${await sent(page, calls)} confirms without Send reply`);
      await cancelDialog(page);
      assert(await sent(page, calls) === 0, 'Cancel sent the reply');
      await textStays(page, settled, assert, id, BODY, 'Cancel');
      assert(await page.locator('.ws-reply-status:has-text("Sending")').count() === 0, 'the status still says Sending…');
      if (want === 'compact') {
        // A new send, with both the saved and the requested view Compact, takes Compact's route.
        await page.click('[data-action="reply-send"]');
        if (channel === 'mail') {
          await page.waitForSelector(CONFIRM);
          await submitDialog(page);
        }
        await page.waitForFunction(() => window.__bridgeCalls.filter(([op]) => op === 'action_confirm').length === 1, null, { timeout: 4000 });
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
        assert(await page.locator(REVIEW).count() === 0, 'a new Compact send was reviewed');
      }
    });
    await context.close().catch(() => {});
  }

  // R20: Default chosen with the short Outlook confirm open. Its Send closes it and opens Review &
  // send for the same prepared action, with the view's save done, still on its way, failed, or the
  // view back to Compact. Cancel or Escape on the confirm instead sends and opens nothing.
  for (const then of ['saved', 'held', 'fails', 'back']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R20: Default chosen with the Outlook confirm open (${then}): its Send opens Review & send`, async () => {
      await openRow(page, settled, 'compact', 'm-reply-1');
      await page.fill('#reply-body', BODY);
      await page.click('[data-action="reply-send"]');
      await page.waitForSelector(CONFIRM);
      if (then === 'held') await hold(page, 'settings_update');
      if (then === 'fails') await failView(page);
      await changeViewByScript(page, assert, 'default');
      if (then === 'back') await changeViewByScript(page, assert, 'compact');
      if (then === 'held') {
        await isHeld(page);
        assert((await viewNow(page)).settings === 'compact', 'the snapshot no longer says Compact');
      } else if (then === 'fails') {
        await page.waitForFunction(() => window.__failNext === null, null, { timeout: 4000 });
        await page.waitForSelector('.ws-toast:has-text("The view was not saved.")', { timeout: 4000 });
      } else {
        const views = await savedViews(page, then === 'back' ? 2 : 1);
        assert(views.join() === (then === 'back' ? 'default,compact' : 'default'), `native was asked for ${views}`);
      }
      if (then !== 'held') await viewEnds(page, then === 'saved' ? 'default' : 'compact');
      assert(await page.locator(CONFIRM).count() === 1, 'the view change closed the confirm');
      await submitDialog(page);
      await page.waitForSelector(REVIEW);
      assert(await page.locator('.ws-modal[open]').count() === 1, 'the short confirm is still open');
      await page.waitForFunction(() => document.querySelectorAll('.ws-modal').length === 1, null, { timeout: 2000 });
      if (then === 'held') {
        await release(page);
        assert((await savedViews(page, 1)).join() === 'default', 'the held save was not the view’s');
        await viewEnds(page, 'default');
      }
      assert(await count(page, calls, 'action_prepare') === 1 && await sent(page, calls) === 0, `${await sent(page, calls)} confirms without Send reply`);
      if (then === 'back') {
        await cancelDialog(page);
        assert(await sent(page, calls) === 0, 'Cancel sent the reply');
      } else {
        await submitDialog(page);
        await page.waitForSelector('.ws-toast:has-text("Sent for delivery.")', { timeout: 4000 });
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
        const confirms = await calls(page, 'action_confirm');
        assert(confirms.length === 1 && confirms[0].actionId === 'action-1' && await count(page, calls, 'action_prepare') === 1, JSON.stringify(confirms));
      }
      // Default's steps after a send, whichever view shows now: the text stays.
      await textStays(page, settled, assert, 'm-reply-1', BODY, 'after Review & send');
    });
    await context.close().catch(() => {});
  }
  for (const how of ['Cancel', 'Escape']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R20: ${how} on the Outlook confirm after Default was chosen opens and sends nothing`, async () => {
      await openRow(page, settled, 'compact', 'm-reply-1');
      await page.fill('#reply-body', BODY);
      await page.click('[data-action="reply-send"]');
      await page.waitForSelector(CONFIRM);
      await changeViewByScript(page, assert, 'default');
      assert((await savedViews(page, 1)).join() === 'default', 'the view was not saved');
      if (how === 'Cancel') await cancelDialog(page);
      else await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-modal', { state: 'detached' });
      await page.waitForTimeout(300);
      assert(await page.locator('.ws-modal').count() === 0 && await sent(page, calls) === 0 && await count(page, calls, 'action_prepare') === 1, `${how} opened or sent something`);
      await textStays(page, settled, assert, 'm-reply-1', BODY, how);
    });
    await context.close().catch(() => {});
  }
  for (const how of ['Cancel', 'Escape']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R20: ${how} while the Outlook confirm is being sent: it goes out once, and nothing opens`, async () => {
      await openRow(page, settled, 'compact', 'm-reply-1');
      await page.fill('#reply-body', BODY);
      await page.click('[data-action="reply-send"]');
      await page.waitForSelector(CONFIRM);
      await page.evaluate(() => { window.__confirmHold = true; window.__finishConfirm = null; });
      await page.waitForTimeout(450);
      // Two clicks in one task: the second finds the button off.
      await page.evaluate(() => { const b = document.querySelector('.ws-modal[open] button[type=submit]'); b.click(); b.click(); });
      await page.waitForFunction(() => typeof window.__finishConfirm === 'function', null, { timeout: 4000 });
      await changeViewByScript(page, assert, 'default');
      if (how === 'Cancel') await cancelDialog(page);
      else await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-modal', { state: 'detached' });
      await page.evaluate(() => { window.__confirmHold = false; window.__finishConfirm(); });
      assert((await savedViews(page, 1)).join() === 'default', 'the view was not saved');
      await viewEnds(page, 'default');
      await page.waitForTimeout(500);
      assert(await sent(page, calls) === 1 && await page.locator('.ws-modal').count() === 0, `${await sent(page, calls)} confirms`);
    });
    await context.close().catch(() => {});
  }

  // R21 (Review Focus 1): the review a Compact send was moved to has expired: native's message
  // shows in the dialog, the text stays, and nothing is prepared or sent again by itself.
  for (const [channel, { id }] of Object.entries(REPLIES)) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R21 (${channel}): an expired review shows native's message, keeps the text and retries nothing`, async () => {
      const message = 'Review expired. Prepare the action again.';
      await openRow(page, settled, 'compact', id);
      await page.fill('#reply-body', BODY);
      await hold(page, 'action_prepare');
      await page.click('[data-action="reply-send"]');
      await isHeld(page);
      await changeViewInSettings(page, assert, 'default');
      await release(page);
      await page.waitForSelector(REVIEW);
      assert((await savedViews(page, 1)).join() === 'default', 'the view was not saved');
      await page.evaluate(m => { window.__failNext = { op: 'action_confirm', code: 'review_expired', message: m }; }, message);
      await submitDialog(page);
      await page.waitForSelector(`.ws-modal[open] .ws-modal-error:has-text("${message}")`);
      assert(await page.evaluate(() => window.__failNext) === null, 'native was not asked to confirm');
      await page.waitForTimeout(800);
      // The refused confirm is not recorded by the mock: any recorded one would be a retry.
      assert(await sent(page, calls) === 0 && await count(page, calls, 'action_prepare') === 1, 'something was prepared or confirmed again');
      assert(await page.locator(REVIEW).count() === 1 && await page.locator('.ws-toast:has-text("Sent for delivery.")').count() === 0, 'the review closed or says it was sent');
      await cancelDialog(page);
      await textStays(page, settled, assert, id, BODY, 'an expired review');
    });
    await context.close().catch(() => {});
  }

  // R22: a stale Compact Send, still on screen while the change to Default is being saved, is
  // reviewed; and a save of the reply or a prepare that fails sends nothing, in both views.
  for (const [channel, { id }] of Object.entries(REPLIES)) {
    {
      const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
      await check(`reply R22 (${channel}): a stale Compact Send after Default was chosen opens Review & send`, async () => {
        await openRow(page, settled, 'compact', id);
        await page.fill('#reply-body', BODY);
        await page.waitForSelector('.ws-reply-status:has-text("Saved on this device")', { timeout: 4000 });
        await settled(page);
        await hold(page, 'settings_update');
        await page.evaluate(() => { window.__staleSend = document.querySelector('.ws-crow-body [data-action="reply-send"]'); });
        await changeViewByScript(page, assert, 'default');
        await isHeld(page);
        assert(await page.evaluate(() => {
          const button = window.__staleSend;
          const live = button.isConnected && !button.disabled && !!button.closest('.ws-crow-body');
          button.click();
          return live;
        }), 'the Compact Send was no longer on screen');
        await release(page);
        await page.waitForSelector(REVIEW);
        assert((await savedViews(page, 1)).join() === 'default', 'the view was not saved');
        assert(await sent(page, calls) === 0 && await page.locator('.ws-modal[open]').count() === 1, 'the stale Send sent the reply');
        await cancelDialog(page);
        await textStays(page, settled, assert, id, BODY, 'the stale Send');
      });
      await context.close().catch(() => {});
    }
    for (const view of ['default', 'compact']) {
      const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view } });
      await check(`reply R22 (${channel}, ${view}): a failed save or prepare opens and sends nothing`, async () => {
        await openRow(page, settled, view, id);
        for (const op of ['draft_save', 'action_prepare']) {
          // ⌘↩, not a click: the box's blur saves too, and would meet the failure before Send's own save.
          await page.fill('#reply-body', '');
          await page.click('#reply-body');
          await page.keyboard.type(BODY);
          await page.evaluate(o => { window.__failNext = { op: o, code: 'offline', message: `No answer to ${o}.` }; }, op);
          await page.keyboard.press('Meta+Enter');
          await page.waitForSelector(`.ws-reply-status:has-text("No answer to ${op}.")`, { timeout: 4000 });
          await page.waitForTimeout(500);
          assert(await page.locator('.ws-modal').count() === 0 && await count(page, calls, 'action_prepare') === 0 && await sent(page, calls) === 0, `a failed ${op} went on`);
          assert(await page.inputValue('#reply-body') === BODY, `a failed ${op} changed the text`);
        }
      });
      await context.close().catch(() => {});
    }
  }

  // R23 (R43): the unfinished-choices dialog. The send starts at the click that opened it, so a
  // Default chosen before or while it is open is reviewed even if Compact is back by its button.
  // Cancel drops that start: the next Send, with both views Compact, takes Compact's route.
  for (const theme of ['dark', 'light']) for (const [channel, { id, to }] of Object.entries(REPLIES)) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R23 (${theme}, ${channel}): the unfinished-choices button follows the start made at Send`, async () => {
      const UNFINISHED = '.ws-modal[open]:has-text("Finish your reply first?")';
      const draft = 'Yes [11:00 / 12:00] works for me.';
      const label = async () => (await text(page, '.ws-modal[open] button[type=submit]')).trim();
      const editReply = async () => {
        await page.click('.ws-modal[open] button:has-text("Edit reply")');
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      };
      const openUnfinished = async () => {
        await page.click('[data-action="reply-send"]');
        await page.waitForSelector(UNFINISHED);
      };
      /** Opens the conversation in the view on screen, once that view is drawn. */
      const show = async view => {
        await viewEnds(page, view);
        await settled(page);
        await textStays(page, settled, assert, id, draft, `the ${view} box`);
      };
      const goesToReview = async what => {
        const before = await count(page, calls, 'action_prepare');
        await submitDialog(page);
        await page.waitForSelector(REVIEW);
        assert(await count(page, calls, 'action_prepare') === before + 1 && await sent(page, calls) === 0, `${what}: confirmed`);
        await cancelDialog(page);
      };
      await openRow(page, settled, 'compact', id);
      await plan(page, { outcome: 'ok', ms: 200, text: draft, questions: [] });
      await page.click('.ws-reply-hint [data-action="ai-draft-quick"]');
      await page.waitForFunction(t => document.getElementById('reply-body')?.value === t, draft, { timeout: 4000 });
      await settled(page);

      // Default requested and back to Compact while the dialog is open.
      await openUnfinished();
      assert(await label() === (channel === 'chat' ? 'Send anyway' : 'Review anyway'), await label());
      await changeViewByScript(page, assert, 'default');
      await changeViewByScript(page, assert, 'compact');
      assert((await savedViews(page, 2)).join() === 'default,compact', 'the views were not saved');
      await viewEnds(page, 'compact');
      await goesToReview('Default and back');

      // Only the saved view changes, with no request: set through the store, as another writer would.
      await show('compact');
      await openUnfinished();
      for (const view of ['default', 'compact']) {
        await page.evaluate(v => window.__workspace.store.mutate('settings_update', { view: v }), view);
        await viewEnds(page, view);
      }
      await goesToReview('only the saved view changed');

      // Default when the dialog opened; both views are Compact when its button is clicked.
      await show('compact');
      await changeViewInSettings(page, assert, 'default');
      await show('default');
      await openUnfinished();
      assert(await label() === 'Review anyway', await label());
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      assert(await label() === 'Review anyway', 'the label changed while the dialog was open');
      await goesToReview('Default when it opened');

      // Cancelled after a Default chosen while it was open: that start is gone.
      await show('compact');
      await openUnfinished();
      await changeViewByScript(page, assert, 'default');
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      const prepared = await count(page, calls, 'action_prepare');
      await editReply();
      await page.waitForTimeout(300);
      assert(await count(page, calls, 'action_prepare') === prepared, 'cancelling the dialog prepared a send');
      await show('compact');
      await openUnfinished();
      await submitDialog(page);
      if (channel === 'mail') {
        await page.waitForSelector(CONFIRM);
        await submitDialog(page);
      }
      await page.waitForFunction(() => window.__bridgeCalls.filter(([op]) => op === 'action_confirm').length === 1, null, { timeout: 4000 });
      await page.waitForSelector(`.ws-reply-status:has-text("Sent to ${to}.")`, { timeout: 4000 });
      assert(await page.locator('.ws-modal[open]').count() === 0, 'a dialog stayed open');
    });
    await context.close().catch(() => {});
  }

  // R24: a prepared reply reopened from Decisions is confirmed only by its review's Send reply, in
  // both views and for both kinds; a prepared event keeps its own button.
  for (const view of ['default', 'compact']) for (const kind of ['chat_reply', 'mail_reply', 'event']) {
    const review = kind === 'event'
      ? { title: 'Roadmap review', start: '2026-12-01T10:00:00Z', end: '2026-12-01T10:30:00Z', timeZone: 'UTC', calendar: 'Calendar', attendees: [], body: BODY }
      : { title: 'Create event', recipients: [{ emailAddress: { address: 'priya.n@example.test' } }], body: BODY };
    const { page, context } = await open({
      hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view },
      patch: (s, now) => s.records.push({ id: 'prepared-1', kind: 'action', source: 'action', connectionId: s.connection.id, workspaceId: 'personal', revision: 'p1', updatedAt: Math.floor(now / 1000), data: { kind, state: 'prepared', nonce: 'nonce-p', account: s.connection.email, review } }),
    });
    await check(`reply R24 (${view}, ${kind}): reopened from Decisions, it goes out only from its review`, async () => {
      await page.click('.ws-lane[data-lane="decisions"]');
      await page.click('[data-action="action-detail"][data-id="prepared-1"]');
      await page.waitForSelector(REVIEW);
      const label = (await text(page, '.ws-modal[open] button[type=submit]')).trim();
      assert(label === (kind === 'event' ? 'Create event' : 'Send reply'), label);
      assert(await sent(page, calls) === 0, 'opening it confirmed it');
      await cancelDialog(page);
      assert(await sent(page, calls) === 0, 'Cancel confirmed it');
      await page.click('[data-action="action-detail"][data-id="prepared-1"]');
      await page.waitForSelector(REVIEW);
      await submitDialog(page);
      await page.waitForSelector('.ws-toast:has-text("Sent for delivery.")', { timeout: 4000 });
      const confirms = await calls(page, 'action_confirm');
      assert(confirms.length === 1 && confirms[0].actionId === 'prepared-1' && confirms[0].nonce === 'nonce-p', JSON.stringify(confirms));
      assert(await count(page, calls, 'action_prepare') === 0, 'it was prepared again');
    });
    await context.close().catch(() => {});
  }

  // R25: Restore stays on Cancel and goes after Send reply; the text stays.
  {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check('reply R25: after Send reply in Default, Restore is cleared and the text stays', async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      await page.fill('#reply-body', BODY);
      await plan(page, { outcome: 'ok', ms: 200 });
      await page.fill('#reply-change', 'shorter');
      await page.press('#reply-change', 'Enter');
      await page.waitForSelector('[data-action="ai-draft-restore"]', { timeout: 4000 });
      const changed = await page.inputValue('#reply-body');
      await settled(page);
      await page.click('[data-action="reply-send"]');
      await page.waitForSelector(REVIEW);
      await cancelDialog(page);
      await settled(page);
      assert(await page.locator('[data-action="ai-draft-restore"]').count() === 1, 'Cancel cleared Restore');
      await page.click('[data-action="reply-send"]');
      await page.waitForSelector(REVIEW);
      await submitDialog(page);
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await page.waitForSelector('[data-action="ai-draft-restore"]', { state: 'detached', timeout: 4000 });
      assert(await page.inputValue('#reply-body') === changed && await sent(page, calls) === 1, 'the text went or it was not sent once');
    });
    await context.close().catch(() => {});
  }
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R25 (${theme}): Compact's Outlook confirm looks as before`, async () => {
      await openRow(page, settled, 'compact', 'm-reply-1');
      await page.fill('#reply-body', BODY);
      await page.click('[data-action="reply-send"]');
      await page.waitForSelector(CONFIRM);
      await page.waitForTimeout(250);
      await shot(page, `reply-confirm-compact-${theme}`);
      assert((await text(page, '.ws-modal[open] button[type=submit]')).trim() === 'Send', 'the confirm’s button changed');
    });
    await context.close().catch(() => {});
  }
}
