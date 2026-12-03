// Browser checks of replies. Compact's composer (spec docs/superpowers/specs/2026-11-22-reply-design.md):
// the three-control action line, the ✦ link and change line, Draft options, Teams sends on the
// click, Outlook's short confirm with Return never confirming, the ⌘↩ gate, autosave, Today and
// critical items. Default's original form (default view parity design § 6 and § 7): every send
// goes through Review & send, nothing saves as the user types, and text survives a view change.
// Run alone with `WORKSPACE_E2E_ONLY=reply`. This is the single home for reply behaviour; related
// AI-drafting mechanics (options UI, provenance, context panel, Stop, failures, Today hover,
// thread summaries) stay in workspace-e2e.mjs. R17–R25 are the send guard's; R26 and on are
// Default's keys, text, errors and Today.
// `open` is always called before `check` (never inside its callback): `check`'s own look for a
// stray open dialog reads the page `open` last set as current, which must already be this one.
import { CLIP_SELECTORS } from './compact-checks.mjs';
import { contractFixtures } from '../fixtures/workspace-fixture.mjs';

const MORE = '.ws-reply-bar details[data-menu="reply-more"]';
const text = (page, selector) => page.locator(selector).first().innerText();
const plan = (page, value) => page.evaluate(v => { window.__draftPlan = v; }, value);
const lastCall = async (page, name) => (await page.evaluate(() => window.__bridgeCalls)).filter(([op]) => op === name).at(-1)?.[1];
/** `sent(page) = calls(page, 'action_confirm').length` — how many sends actually went out. */
const sent = async (page, calls) => (await calls(page, 'action_confirm')).length;
/** Default's Draft with AI and Review & send. */
const TRIGGER = '.ws-reply-head [data-action="ai-draft-options"]';
const REVIEW_SEND = '.ws-reply-actions button[type=submit]';
const openOptions = async page => {
  if (await page.locator(TRIGGER).count()) await page.click(TRIGGER);
  else {
    await page.click(`${MORE} > summary`);
    await page.click(`${MORE} [data-action="ai-draft-options"]`);
  }
  await page.waitForSelector('#draft-options');
  await page.waitForTimeout(150);
};
/** Each fixture id's lane, so `openRow` can switch the list to the lane that shows it. */
const LANE_OF = { 'c-reply-1': 'reply', 'c-reply-2': 'reply', 'm-reply-1': 'reply', 'm-reply-2': 'reply', 'm-critical': 'critical' };
/** Opens row `id` the way a click does, in either view; switches to its lane first (the default
 *  lane is "reply", which does not show a critical item), and waits for its form. */
const openRow = async (page, settled, view, id) => {
  const lane = LANE_OF[id] || 'reply';
  if (!(await page.locator(`.ws-lane[data-lane="${lane}"][aria-selected="true"]`).count())) {
    await page.click(`.ws-lane[data-lane="${lane}"]`);
    await settled(page);
  }
  await page.click(`.ws-inbox-row[data-id="${id}"]`);
  await settled(page);
  await page.waitForSelector(view === 'compact' ? `.ws-crow-body[data-message-id="${id}"] .ws-reply-bar` : `.ws-read[data-message-id="${id}"] .ws-reply-actions`);
};
/** Clicks a Today row's action (Reply inline, Reply, Draft reply): they take the pointer only
 *  while their row is hovered or focused, so the pointer goes to the row first, as a person's does. */
const rowAction = async (page, selector) => {
  await page.locator(selector).locator('xpath=ancestor::div[contains(@class,"ws-msg-head")]').hover({ position: { x: 20, y: 20 } });
  await page.click(selector);
};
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
}, [...CLIP_SELECTORS, '.ws-reply-hint', '.ws-reply-change', '.ws-read-actions', '.ws-reply-head', '.ws-reply-actions']);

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
/** A Compact Send left in the form on screen, clicked (it takes the same handler). */
const clickStaleSend = page => page.evaluate(() => {
  const button = Object.assign(document.createElement('button'), { type: 'button' });
  button.dataset.action = 'reply-send';
  document.getElementById('reply-body').form.append(button);
  button.click();
});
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

/** What the mock recorded for a reply, in order: saves, prepares and confirms. */
const replyOps = async page => (await page.evaluate(() => window.__bridgeCalls)).map(([op]) => op).filter(op => /^(draft_save|action_)/.test(op));
/** The saved replies in the snapshot, as [id, text]. */
const savedReplies = page => page.evaluate(() => window.__workspace.store.get().snapshot.records.filter(r => r.kind === 'draft' && !r.data.aiSuggested).map(r => [r.id, r.data.text]));
const hideWindow = page => page.evaluate(() => {
  Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' });
  document.dispatchEvent(new Event('visibilitychange'));
  delete document.visibilityState;
});
/** Every way Compact saves a reply by itself, with `id` open and nothing typed: time, leaving the
 *  box, hiding the window, another message (which holds `otherText`) and another page. */
const everyCompactSave = async (page, settled, id, other, otherText = '') => {
  await page.waitForTimeout(2000);
  await page.focus('#reply-body');
  await page.focus('#inbox-search');
  await page.focus('#reply-body');
  await hideWindow(page);
  await openRow(page, settled, 'compact', other);
  if (await page.inputValue('#reply-body') !== otherText) throw new Error(`the other conversation's box holds ${JSON.stringify(await page.inputValue('#reply-body'))}`);
  await page.evaluate(() => window.__workspace.route('calendar'));
  await settled(page);
  await page.evaluate(() => window.__workspace.route('inbox'));
  await settled(page);
  await openRow(page, settled, 'compact', id);
  await page.waitForTimeout(1800);
};

export async function replyChecks({ open, check, assert, shot, settled, calls, OUT }) {
  // R1: nothing clipped, both themes, both views, three widths, on a Teams one-to-one, an Outlook
  // mail and an unacknowledged critical item. Compact has its three controls, Default its action
  // row (Acknowledge only on the critical item), Draft with AI, Save draft and Review & send.
  for (const theme of ['dark', 'light']) {
    for (const view of ['default', 'compact']) {
      for (const width of [1000, 1440, 1680]) {
        const { page, context } = await open({ theme, width, height: 900, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? { view: 'compact' } : null });
        await check(`reply R1: ${theme} ${view} ${width}: the reply's controls, nothing clipped`, async () => {
          for (const id of IDS) {
            await openRow(page, settled, view, id);
            if (view === 'compact') {
              const count = await barControls(page);
              assert(count === 3, `${id}: the reply bar has ${count} visible direct controls`);
            } else {
              const shown = await page.evaluate(() => [...document.querySelectorAll('.ws-read-actions > button, .ws-read-actions > details > summary, .ws-reply-head > button, .ws-reply-actions button')]
                .filter(el => el.checkVisibility()).map(el => el.textContent.trim()).join('|'));
              const want = `${id === 'c-reply-1' ? 'Open in Teams' : 'Open in Outlook'}|Done|Snooze${id === 'm-critical' ? '|Acknowledge' : ''}|Draft with AI|Save draft|Review & send`;
              assert(shown === want, `${id}: ${shown}`);
              assert(await page.locator('.ws-read-lane select, .ws-read-lane [data-action="commitment"]').count() === 2, `${id}: no lane choice or Add a task`);
              assert(await page.locator('.ws-reply-bar, .ws-reply-hint, .ws-reply-status, #reply-change, [data-action="reply-send"]').count() === 0, `${id}: Compact’s composer shows`);
            }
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
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R2 (${theme}): the ✦ link and the change line`, async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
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
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R3 (${theme}): Draft options under ⋯`, async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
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

  // R13 (C1, R49): Enter on any field inside the reply form never sends, saves or opens anything:
  // the box, Draft options' "Suggest times from my calendar" and its instructions, and in Compact
  // the change line and the lane select under ⋯. Compact's form has no submit button, so implicit
  // submission cannot click Send. Default's has one (Review & send), so Enter on its small fields
  // is stopped, with any modifier; its buttons keep Enter and Space (R17) and its textareas their
  // new line. A button takes Enter as its own click, so the sweep covers fields only. In Compact a
  // real click on Send, and an armed ⌘↩, still send once each.
  for (const theme of ['dark', 'light']) for (const view of ['default', 'compact']) {
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view } });
    await check(`reply R13 (${theme}, ${view}): Enter on a field in the reply form never sends`, async () => {
      const FIELDS = 'form[data-form="reply"] :is(input, select, textarea)';
      const nothingSent = async what => {
        await page.waitForTimeout(300);
        const prepared = (await calls(page, 'action_prepare')).length;
        const confirmed = await sent(page, calls);
        const saved = view === 'default' ? (await calls(page, 'draft_save')).length : 0;
        assert(prepared === 0 && confirmed === 0 && saved === 0 && await page.locator('.ws-modal[open]').count() === 0, `Enter on ${what} sent, saved or opened something: action_prepare ${prepared}, action_confirm ${confirmed}, draft_save ${saved}`);
      };
      const sweep = async where => {
        const n = await page.locator(FIELDS).count();
        let pressed = 0;
        for (let i = 0; i < n; i++) {
          const el = page.locator(FIELDS).nth(i);
          if (!(await el.isVisible()) || await el.isDisabled()) continue;
          const name = await el.evaluate(x => x.id || x.getAttribute('aria-label') || x.name || x.tagName);
          const small = await el.evaluate(x => x.matches('input, select'));
          for (const key of view === 'default' && small ? ['Enter', 'Shift+Enter', 'Alt+Enter', 'NumpadEnter'] : ['Enter']) {
            await el.focus();
            await page.keyboard.press(key);
            await nothingSent(`${where} › ${name} (${key})`);
          }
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
      assert((await page.inputValue('#draft-instructions')).endsWith('\n'), 'Enter in the instructions adds no line');
      await page.click('[data-action="ai-draft-cancel"]');
      await page.waitForSelector('#draft-options', { state: 'detached' });

      if (view === 'default') {
        assert(await sweep('the reply form') === 1 && (await page.inputValue('#reply-body')).endsWith('\n'), 'Enter in the box adds no line');
        // A small field added to the form is stopped too, and the form still has its one submit button.
        await page.evaluate(() => document.querySelector('form[data-form="reply"]').insertAdjacentHTML('beforeend', '<input id="added-text"><select id="added-select"><option>One</option></select>'));
        assert(await sweep('the form with added fields') === 3, 'the added fields were not pressed');
        assert(await page.locator(NO_SUBMIT).count() === 1 && (await text(page, NO_SUBMIT)).trim() === 'Review & send', 'the form has another submit-capable button');
        // Draft with AI opens on Enter, and the options keep their own ⌘↩.
        await page.focus(TRIGGER);
        await page.keyboard.press('Enter');
        await page.waitForSelector('#draft-options');
        await page.focus('#draft-free-times');
        await page.keyboard.press('Meta+Enter');
        await page.waitForSelector('.ws-draft-running', { timeout: 4000 });
        assert((await calls(page, 'ai_draft')).length === 1, 'the options’ ⌘↩ did not draft');
        await nothingSent('the options’ ⌘↩');
        return;
      }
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
    const { page, context } = await open({ theme, hash: '#/inbox', settings: COMPACT });
    await check(`reply R5 (${theme}): sending not allowed shows Copy reply and a read-only link`, async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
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

      await openRow(page, settled, 'compact', 'm-reply-1');
      await page.click(`${MORE} > summary`);
      assert(/Reply in Outlook ↗/.test(await text(page, `${MORE} [data-action="source"]`)), await text(page, `${MORE} [data-action="source"]`));
    });
    await context.close().catch(() => {});
  }

  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox' });
    await check(`reply R5 (${theme}, default): sending not allowed shows Save draft, Copy reply and Reply in Teams or Outlook`, async () => {
      await page.evaluate(() => { navigator.clipboard.writeText = async t => { window.__copied = t; }; });
      for (const [id, where] of [['c-reply-1', 'Teams'], ['m-reply-1', 'Outlook']]) {
        await openRow(page, settled, 'default', id);
        const shown = (await page.locator('.ws-reply-actions button').allInnerTexts()).map(x => x.trim()).join('|');
        assert(shown === `Save draft|Copy reply|Reply in ${where}`, shown);
        const hint = await text(page, '.ws-reply-actions .ws-hint');
        assert(hint === `Drafts stay on this device. Send from ${where}, or allow replies in Settings → Microsoft 365.`, hint);
        await page.fill('#reply-body', `Copy for ${where}`);
        await page.click('[data-action="reply-copy"]');
        await page.waitForFunction(t => window.__copied === t, `Copy for ${where}`, { timeout: 4000 });
        assert((await page.evaluate(() => window.__bridgeCalls)).every(([op]) => !/^(draft_save|action_)/.test(op)), 'something was saved or prepared');
        await noOverflow(page, assert, id);
      }
      await shot(page, `reply-default-no-permission-${theme}`);
    });
    await context.close().catch(() => {});
  }
  for (const theme of ['dark', 'light']) {
    const { page, context } = await open({ theme, hash: '#/inbox', ai: 'none' });
    await check(`reply R5 (${theme}, default): with no AI ready the form offers Set up Claude`, async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      assert((await text(page, '.ws-reply-head button')).trim() === 'Set up Claude', await text(page, '.ws-reply-head button'));
      await shot(page, `reply-default-no-ai-${theme}`);
      await page.click('.ws-reply-head button');
      await page.waitForFunction(() => location.hash === '#/settings/ai');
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
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R8 (${theme}): nothing sends without a click`, async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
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
      await page.click('[data-action="view-set"][data-view="default"]');
      await settled(page);
      await page.click('[data-action="view-set"][data-view="compact"]');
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
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R9 (${theme}): autosave, and a flush before a selection change`, async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
      assert(await page.locator('[data-action="draft-save"]').count() === 0, 'a manual Save control exists');
      await page.fill('#reply-body', 'keep me');
      await page.waitForTimeout(1600);
      const saves = await calls(page, 'draft_save');
      assert(saves.some(d => d.text === 'keep me'), `no autosave of "keep me": ${JSON.stringify(saves.map(d => d.text))}`);
      assert(await text(page, '.ws-reply-status') === 'Saved on this device', await text(page, '.ws-reply-status'));

      await page.click('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type(' and me');
      await openRow(page, settled, 'compact', 'm-reply-1');
      const after = await calls(page, 'draft_save');
      assert(after.some(d => d.text === 'keep me and me'), `no flush of "keep me and me" before the row switched: ${JSON.stringify(after.map(d => d.text))}`);

      await openRow(page, settled, 'compact', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === 'keep me and me', `the box did not hold its text: ${await page.inputValue('#reply-body')}`);
    });
    await context.close().catch(() => {});
  }

  // R10: Today's "Needs your reply" › Draft reply. Compact opens the row in place with a draft
  // running, and ⌘↩ right after prepares nothing (no touch yet). Default opens the message in
  // Inbox with the draft running, and a click on a row opens it there too.
  {
    const { page, context } = await open({ theme: 'dark', hash: '#/today', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check('reply R10 (compact): Today Draft reply opens the row in place with a draft running', async () => {
      await plan(page, { outcome: 'hold' });
      await page.waitForSelector('.ws-attention [data-action="draft-reply"][data-id="c-reply-2"]');
      const before = (await calls(page, 'action_prepare')).length;
      await rowAction(page, '.ws-attention [data-action="draft-reply"][data-id="c-reply-2"]');
      await page.waitForSelector(`${TODAY_ROW('c-reply-2')} .ws-draft-running`);
      assert(await page.evaluate(() => location.hash) === '#/today', 'Draft reply left Today');
      await page.waitForTimeout(300);
      await page.keyboard.press('Meta+Enter');
      await page.waitForTimeout(300);
      assert((await calls(page, 'action_prepare')).length === before, '⌘↩ right after Today Draft reply prepared a send');
      await shot(page, 'reply-today-compact');
    });
    await context.close().catch(() => {});
  }
  for (const theme of ['dark', 'light']) {
    const { page, context, errors } = await open({ theme, hash: '#/today', enable: ['chat_send', 'mail_send'] });
    await check(`reply R10 (${theme}, default): Today's rows and Draft reply open the message in Inbox`, async () => {
      assert(await page.locator('.ws-attention :is([data-action="attention-open"], .ws-msg-row[aria-expanded], [aria-expanded="true"], .ws-crow-body)').count() === 0, 'a Today row can open in place');
      await page.click('.ws-attention .ws-msg-row[data-id="m-reply-1"]');
      await page.waitForSelector('.ws-read[data-message-id="m-reply-1"] .ws-reply-actions');
      assert(await page.evaluate(() => location.hash) === '#/inbox', 'the row did not open Inbox');
      assert((await calls(page, 'ai_draft')).length === 0, 'the click started a draft');
      await page.evaluate(() => window.__workspace.route('today'));
      await plan(page, { outcome: 'hold' });
      await rowAction(page, '.ws-attention [data-action="draft-reply"][data-id="c-reply-2"]');
      await page.waitForSelector('.ws-read[data-message-id="c-reply-2"] .ws-draft-running');
      assert(await page.evaluate(() => location.hash) === '#/inbox', 'Draft reply did not open Inbox');
      assert((await lastCall(page, 'ai_draft')).sourceId === 'c-reply-2' && (await calls(page, 'ai_draft')).length === 1, JSON.stringify(await calls(page, 'ai_draft')));
      await page.waitForFunction(() => document.activeElement?.id === 'reply-body');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // R16 (reply design ruling 19, amended): a Today row opens in place with the thread, the
  // composer and the named Send; ✦ draft runs there, in Compact a Teams Send sends once on the
  // click and a mail Send asks the short confirm, one row is open at a time, a click again or Esc closes it, and
  // nothing overflows. Compact only, both themes, 1000 and 1440.
  for (const theme of ['dark', 'light']) {
    {
      const view = 'compact';
      for (const width of [1000, 1440]) {
        const { page, context, errors } = await open({ theme, width, height: 900, hash: '#/today', enable: ['chat_send', 'mail_send'], settings: COMPACT });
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
          await page.waitForSelector(`${jordan} .ws-reply-status:has-text("Sent to Jordan.")`, { timeout: 4000 });
          await page.waitForTimeout(300);
          assert(await sent(page, calls) === 1, `Teams Send sent ${await sent(page, calls)} times`);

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
          await page.waitForSelector(CONFIRM);
          assert((await text(page, '.ws-modal[open] .ws-modal-body')).includes('To: priya.n@example.test'), await text(page, '.ws-modal[open] .ws-modal-body'));
          await page.click('.ws-modal[open] button:has-text("Cancel")');
          await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
          assert(await sent(page, calls) === 1, 'Cancel sent the mail reply');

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
  // opening a row and after Draft reply fills the box. Compact only.
  {
    const view = 'compact';
    const { page, context, errors } = await open({ theme: 'dark', width: 1200, height: 900, hash: '#/today', enable: ['chat_send', 'mail_send'], settings: COMPACT });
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
    const { page, context } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R11 (${theme}): a critical item's bar is Send, Acknowledge, ⋯`, async () => {
      await openRow(page, settled, 'compact', 'm-critical');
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

  // R17: in Default, every way to send (a click, Enter or Space on Review & send, submitting the
  // form, and a stale Compact Send in it), for Teams and Outlook, opens Review & send with the
  // form's text. Nothing is confirmed before its "Send reply", nor on Cancel or Return; then
  // exactly once. The text and its saved draft stay, the toast shows, and no recipient is marked
  // "(new)". ⌘↩ is R26's. A keyboard send presses its key after a redraw, which keeps focus on the
  // button.
  for (const theme of ['dark', 'light']) for (const [channel, { id, to }] of Object.entries(REPLIES)) for (const how of theme === 'dark' ? ['click', 'Enter', 'Space', 'submit', 'stale'] : ['click', 'submit']) {
    const { page, context, errors } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R17 (${theme}, ${channel}, ${how}): Default reviews every send`, async () => {
      const send = async () => {
        if (how === 'click') await page.click(REVIEW_SEND);
        else if (how === 'submit') await page.evaluate(() => document.getElementById('reply-body').form.requestSubmit());
        else if (how === 'stale') await clickStaleSend(page);
        else {
          await page.focus(REVIEW_SEND);
          // A background redraw (here forced; in life a snapshot update, such as the one held while
          // the dialog was open) between focusing Review & send and the key keeps focus on it.
          await page.evaluate(() => window.__workspace.render());
          assert(await page.evaluate(s => document.activeElement === document.querySelector(s), REVIEW_SEND), `a redraw moved focus off Review & send to ${await page.evaluate(() => document.activeElement?.tagName)}`);
          await page.keyboard.press(how);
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

  // R18 (R41): submitting Compact's form does nothing, also when it is still on screen after Default
  // was chosen (Default's own form is R17's).
  for (const when of ['in Compact', 'left on screen']) for (const [channel, { id }] of Object.entries(REPLIES)) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R18 (${when}, ${channel}): submitting Compact's form saves, prepares, confirms and opens nothing`, async () => {
      await openRow(page, settled, 'compact', id);
      if (when === 'left on screen') {
        await hold(page, 'settings_update');
        await changeViewByScript(page, assert, 'default');
        await isHeld(page);
        assert(await page.locator('.ws-crow-body form[data-form="reply"]').count() === 1, 'Compact’s form left the screen');
      }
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
          const message = `No answer to ${op}.`;
          await page.fill('#reply-body', '');
          await page.click('#reply-body');
          await page.keyboard.type(BODY);
          await page.evaluate(([o, m]) => { window.__failNext = { op: o, code: 'offline', message: m }; }, [op, message]);
          if (view === 'compact') {
            // ⌘↩, not a click: the box's blur saves too, and would meet the failure before Send's own save.
            await page.keyboard.press('Meta+Enter');
            await page.waitForSelector(`.ws-reply-status:has-text("${message}")`, { timeout: 4000 });
          } else {
            // Default has no save on blur and no status line: the click's own save fails, in one toast.
            await page.click(REVIEW_SEND);
            await page.waitForSelector(`.ws-toast-error:has-text("${message}")`, { timeout: 4000 });
          }
          await page.waitForTimeout(500);
          assert(await page.locator('.ws-toast', { hasText: message }).count() === (view === 'default' ? 1 : 0), `the toasts: ${await page.locator('.ws-toast').allInnerTexts()}`);
          assert(await page.locator('.ws-modal').count() === 0 && await count(page, calls, 'action_prepare') === 0 && await sent(page, calls) === 0, `a failed ${op} went on`);
          assert(await page.inputValue('#reply-body') === BODY, `a failed ${op} changed the text`);
          if (view === 'default') assert(!await page.locator(REVIEW_SEND).isDisabled() && await count(page, calls, 'draft_save') === (op === 'draft_save' ? 0 : 1), 'Review & send stays off, or the failed save was tried again');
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
        await page.click((await viewNow(page)).page === 'default' ? REVIEW_SEND : '[data-action="reply-send"]');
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

  // R25: Restore stays on Cancel and goes after Send reply; the text stays. Also with focus back in
  // the box after a submit made from it. Taking the button away leaves the box, its text, focus and
  // selection as they were (closing a dialog puts focus back on the box, and then Chromium puts its
  // caret at the start, at ea5d251 too).
  for (const how of ['click', 'submit']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R25 (${how}): after Send reply in Default, Restore is cleared and the text stays`, async () => {
      const draft = 'Claude’s reply for Jordan.';
      const send = async () => {
        if (how === 'click') await page.click(REVIEW_SEND);
        else {
          await page.evaluate(() => {
            const field = document.getElementById('reply-body');
            field.focus();
            field.setSelectionRange(3, 8);
            field.form.requestSubmit();
          });
        }
        await page.waitForSelector(REVIEW);
      };
      await openRow(page, settled, 'default', 'c-reply-1');
      await page.fill('#reply-body', BODY);
      await plan(page, { outcome: 'ok', ms: 200, text: draft, questions: [] });
      await openOptions(page);
      await page.click('#draft-options [data-action="ai-draft"]');
      await page.click('[data-action="ai-draft-replace"]');
      await page.waitForSelector('[data-action="ai-draft-restore"]', { timeout: 4000 });
      await settled(page);
      await send();
      await cancelDialog(page);
      await settled(page);
      assert(await page.locator('[data-action="ai-draft-restore"]').count() === 1, 'Cancel cleared Restore');
      await send();
      await page.evaluate(() => {
        const field = document.getElementById('reply-body');
        const now = () => [document.activeElement?.textContent.trim(), field.isConnected, field.value, field.selectionStart, field.selectionEnd];
        const remove = Element.prototype.remove;
        Element.prototype.remove = function removed() {
          if (!this.matches('.ws-draft-restore')) return remove.call(this);
          const before = now();
          // While the dialog sends, focus stays in it (not on the page body behind it).
          window.__restoreFocus = document.activeElement?.closest('.ws-modal') ? 'dialog' : document.activeElement?.tagName;
          remove.call(this);
          window.__restoreGone = [before, now()];
          return undefined;
        };
      });
      await submitDialog(page);
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await page.waitForSelector('.ws-draft-restore', { state: 'detached', timeout: 4000 });
      const gone = await page.evaluate(() => window.__restoreGone);
      assert(await page.evaluate(() => window.__restoreFocus) === 'dialog', `focus while Send ran: ${await page.evaluate(() => window.__restoreFocus)}`);
      assert(gone && JSON.stringify(gone[0]) === JSON.stringify(gone[1]) && gone[0][1], `taking Restore away changed the box: ${JSON.stringify(gone)}`);
      assert(await page.inputValue('#reply-body') === draft && await sent(page, calls) === 1, 'the text went or it was not sent once');
      if (how === 'submit') {
        assert(JSON.stringify(gone[0].slice(3)) === '[3,8]' && await page.evaluate(() => document.activeElement?.id === 'reply-body'), `focus and selection: ${JSON.stringify(gone)}`);
      }
      // It stays gone when the page draws again. Every draw replaces the line Restore is on.
      await page.locator('#reply-body').blur();
      await settled(page);
      const drawn = await page.evaluate(async () => {
        const line = document.querySelector('.ws-reply-head');
        await window.__workspace.render();
        return !line.isConnected && !!document.querySelector('.ws-reply-head');
      });
      assert(drawn, 'the page didn’t draw again');
      assert(await page.locator('.ws-draft-restore').count() === 0, 'Restore came back on the next draw');
      assert(await page.inputValue('#reply-body') === draft, 'the next draw changed the text');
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

  // R26: Default has no ⌘↩ for the reply: the key is left alone (its default isn't prevented) and
  // nothing is saved, prepared or opened. Also from the moment Default is requested, with
  // Compact's box still focused and touched, and once Default is drawn.
  for (const [channel, { id }] of Object.entries(REPLIES)) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R26 (${channel}): ⌘↩ does nothing in Default, from the moment it is requested`, async () => {
      const pressed = async (what, text) => {
        const before = (await replyOps(page)).length;
        await page.evaluate(() => {
          window.__sendKeys = [];
          window.__sendKeyHeard ||= addEventListener('keydown', ev => { if (ev.key === 'Enter') setTimeout(() => window.__sendKeys.push(ev.defaultPrevented)); }) || true;
        });
        for (const key of ['Meta+Enter', 'Control+Enter']) await page.keyboard.press(key);
        await page.waitForTimeout(500);
        const prevented = await page.evaluate(() => window.__sendKeys);
        assert(prevented.length === 2 && prevented.every(x => x === false), `${what}: defaultPrevented ${JSON.stringify(prevented)}`);
        assert((await replyOps(page)).length === before && await page.locator('.ws-modal').count() === 0, `${what}: ⌘↩ did ${JSON.stringify((await replyOps(page)).slice(before))}`);
        assert(await page.inputValue('#reply-body') === text, `${what}: ⌘↩ changed the text`);
      };
      await openRow(page, settled, 'compact', id);
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      await hold(page, 'settings_update');
      await changeViewByScript(page, assert, 'default');
      await isHeld(page);
      // A touch after the request arms nothing either.
      await page.click('.ws-crow-body #reply-body');
      assert(await page.evaluate(() => document.activeElement?.id === 'reply-body'), 'the box lost its focus');
      await page.waitForTimeout(300);
      await pressed('requested', BODY);
      await release(page);
      await viewEnds(page, 'default');
      await textStays(page, settled, assert, id, BODY, 'in Default');
      await page.click('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type('!');
      await pressed('drawn', `${BODY}!`);
    });
    await context.close().catch(() => {});
  }

  // R27: nothing typed in Default is saved, whatever the user does next (counted over real time,
  // longer than Compact's 1.5 s), and every conversation keeps its own text. Save draft saves
  // once, the text at its click; what is typed while it saves stays, unsaved.
  for (const theme of ['dark', 'light']) {
    const { page, context, errors } = await open({ theme, hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R27 (${theme}): Default never saves what is typed; Save draft saves it once`, async () => {
      const quiet = async what => {
        await page.waitForTimeout(400);
        const ops = await replyOps(page);
        const stored = await savedReplies(page);
        assert(ops.length === 0 && stored.length === 0, `${what}: ${JSON.stringify([ops, stored])}`);
      };
      await openRow(page, settled, 'default', 'c-reply-1');
      await page.click('#reply-body');
      await page.keyboard.type('Typed for Jordan.');
      await page.waitForTimeout(3200);
      await quiet('3.2 s after typing');
      await page.click('#inbox-search');
      await quiet('leaving the box');
      await hideWindow(page);
      await quiet('hiding the window');
      await page.evaluate(() => { dispatchEvent(new Event('blur')); dispatchEvent(new Event('pagehide')); });
      await quiet('the window closing');
      await page.evaluate(() => window.__workspace.store.mutate('sync_request'));
      await quiet('an update');
      assert(await page.inputValue('#reply-body') === 'Typed for Jordan.', 'an update changed the text');
      await openRow(page, settled, 'default', 'm-reply-1');
      assert(await page.inputValue('#reply-body') === '', 'Jordan’s text shows in Priya’s box');
      await page.fill('#reply-body', 'Typed for Priya.');
      await openRow(page, settled, 'default', 'm-reply-2');
      assert(await page.inputValue('#reply-body') === '', 'another conversation’s text shows');
      await quiet('changing message');
      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === 'Typed for Jordan.', `Jordan’s box holds ${await page.inputValue('#reply-body')}`);
      await page.evaluate(() => window.__workspace.route('calendar'));
      await settled(page);
      await page.evaluate(() => window.__workspace.route('inbox'));
      await settled(page);
      assert(await page.inputValue('#reply-body') === 'Typed for Jordan.', 'another page lost the text');
      await quiet('changing page');
      await openOptions(page);
      await page.keyboard.press('Escape');
      await page.waitForSelector('#draft-options', { state: 'detached' });
      await quiet('the draft options');
      // Signing out: its dialog is opened and cancelled here.
      await page.evaluate(() => window.__workspace.route('settings', 'microsoft'));
      await page.click('[data-action="graph-disconnect"]');
      await page.waitForSelector('.ws-modal[open]:has-text("Sign out of Microsoft 365?")');
      await cancelDialog(page);
      await quiet('the sign-out dialog');
      await page.evaluate(() => window.__workspace.route('inbox'));
      await openRow(page, settled, 'default', 'm-reply-1');
      assert(await page.inputValue('#reply-body') === 'Typed for Priya.', 'Priya’s text was lost');
      await page.locator('.ws-read-actions button:has-text("Done")').click();
      await quiet('Done on a message with typed text');

      // Save draft, with more typed while it is being saved.
      await openRow(page, settled, 'default', 'c-reply-1');
      await hold(page, 'draft_save');
      await page.click('[data-action="draft-save"]');
      await isHeld(page);
      await page.focus('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type(' And more.');
      await release(page);
      await page.waitForSelector('.ws-toast:has-text("Draft saved on this device.")', { timeout: 4000 });
      await settled(page);
      await page.waitForTimeout(3200);
      assert(JSON.stringify(await savedReplies(page)) === '[["manual:c-reply-1","Typed for Jordan."]]', JSON.stringify(await savedReplies(page)));
      assert(JSON.stringify(await replyOps(page)) === '["draft_save"]', JSON.stringify(await replyOps(page)));
      await page.evaluate(() => window.__workspace.render());
      assert(await page.inputValue('#reply-body') === 'Typed for Jordan. And more.', 'a redraw lost what was typed during the save');
      await openRow(page, settled, 'default', 'm-reply-2');
      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === 'Typed for Jordan. And more.', 'changing message lost what was typed during the save');
      // Changed back to what is saved: nothing is left to keep or save.
      await page.fill('#reply-body', 'Typed for Jordan.');
      await openRow(page, settled, 'default', 'm-reply-2');
      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === 'Typed for Jordan.', `a text changed back came back as ${await page.inputValue('#reply-body')}`);
      assert((await replyOps(page)).length === 1, 'something else was saved');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check('reply R27: a refused Save draft shows the error once and keeps the text, also after a message change', async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      await page.fill('#reply-body', BODY);
      await page.evaluate(() => { window.__failNext = { op: 'draft_save', code: 'offline', message: 'The draft was not saved.' }; });
      await page.click('[data-action="draft-save"]');
      await page.waitForSelector('.ws-toast-error:has-text("The draft was not saved.")', { timeout: 4000 });
      await page.waitForTimeout(400);
      assert(await page.locator('.ws-toast').count() === 1 && (await savedReplies(page)).length === 0, 'more than the error showed, or something was saved');
      await openRow(page, settled, 'default', 'm-reply-1');
      assert(await page.inputValue('#reply-body') === '', 'the text shows in another conversation');
      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === BODY, 'the text was lost');
    });
    await context.close().catch(() => {});
  }

  // R28 (Review Focus 2): text typed in Compact survives a change to Default, also when its save
  // is refused (the error shows once). Default saves nothing more; back in Compact, the carried
  // text is saved by no route until the user edits it there, and then as usual.
  for (const how of ['saved', 'refused']) for (const [channel, { id }] of Object.entries(REPLIES)) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R28 (${channel}, ${how}): Compact's text survives a change to Default and back`, async () => {
      const other = id === 'c-reply-1' ? 'm-reply-1' : 'c-reply-1';
      await openRow(page, settled, 'compact', id);
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      if (how === 'refused') await page.evaluate(() => { window.__failNext = { op: 'draft_save', code: 'offline', message: 'The reply was not saved.' }; });
      await changeViewByScript(page, assert, 'default');
      await viewEnds(page, 'default');
      if (how === 'refused') {
        await page.waitForSelector('.ws-toast-error:has-text("The reply was not saved.")', { timeout: 4000 });
        assert(await page.locator('.ws-toast', { hasText: 'The reply was not saved.' }).count() === 1, 'the error shows more than once');
      }
      await textStays(page, settled, assert, id, BODY, 'in Default');
      await openRow(page, settled, 'default', other);
      assert(await page.inputValue('#reply-body') === '', 'the text shows in another conversation');
      await openRow(page, settled, 'default', id);
      assert(await page.inputValue('#reply-body') === BODY, 'Default lost the text');
      await page.waitForTimeout(2200);
      const want = how === 'saved' ? ['draft_save'] : [];
      assert(JSON.stringify(await replyOps(page)) === JSON.stringify(want), `${JSON.stringify(await replyOps(page))} in Default`);
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      await textStays(page, settled, assert, id, BODY, 'back in Compact');
      await everyCompactSave(page, settled, id, other);
      assert(JSON.stringify(await replyOps(page)) === JSON.stringify(want), `the carried text was saved: ${JSON.stringify(await replyOps(page))}`);
      assert(await page.inputValue('#reply-body') === BODY, 'the carried text was lost');
      await page.click('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type('!');
      await page.waitForSelector('.ws-reply-status:has-text("Saved on this device")', { timeout: 4000 });
      assert((await savedReplies(page)).some(([rid, t]) => rid === `manual:${id}` && t === `${BODY}!`), JSON.stringify(await savedReplies(page)));
    });
    await context.close().catch(() => {});
  }
  for (const [channel, { id }] of Object.entries(REPLIES)) for (const edit of ['an edit', 'an edit taken back']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R28 (${channel}): Default's text survives a change to Compact, which saves it only after ${edit}`, async () => {
      const other = id === 'c-reply-1' ? 'm-reply-1' : 'c-reply-1';
      await openRow(page, settled, 'default', other);
      await page.fill('#reply-body', 'For the other one.');
      await openRow(page, settled, 'default', id);
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      await textStays(page, settled, assert, id, BODY, 'in Compact');
      await everyCompactSave(page, settled, id, other, 'For the other one.');
      // The flush before the next view change, and back.
      await page.focus('#reply-body');
      await changeViewByScript(page, assert, 'default');
      await viewEnds(page, 'default');
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      await textStays(page, settled, assert, id, BODY, 'in Compact again');
      assert((await replyOps(page)).length === 0, `the carried text was saved: ${JSON.stringify(await replyOps(page))}`);
      await page.click('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type('!');
      if (edit === 'an edit taken back') await page.keyboard.press('Backspace');
      const want = edit === 'an edit' ? `${BODY}!` : BODY;
      await page.waitForSelector('.ws-reply-status:has-text("Saved on this device")', { timeout: 4000 });
      assert(JSON.stringify(await savedReplies(page)) === JSON.stringify([[`manual:${id}`, want]]), JSON.stringify(await savedReplies(page)));
      await openRow(page, settled, 'compact', other);
      assert(await page.inputValue('#reply-body') === 'For the other one.', 'the other conversation lost its text');
    });
    await context.close().catch(() => {});
  }

  // R29: the moments around a change. No autosave starts once Default is requested and one that is
  // due saves nothing; a save already on its way finishes and never drops newer text; two quick
  // changes, and a change that is refused, lose and save nothing more until the user edits.
  for (const then of ['saved', 'refused', 'back']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R29: text typed while Default is requested (${then}) stays unsaved, and the older save finishes`, async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
      await page.click('#reply-body');
      await page.keyboard.type('First.');
      await hold(page, 'draft_save');
      if (then === 'refused') await failView(page);
      await changeViewByScript(page, assert, 'default');
      await isHeld(page);
      await page.focus('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type(' Second.');
      await page.waitForTimeout(2000);
      if (then === 'back') await changeViewByScript(page, assert, 'compact');
      await release(page);
      if (then === 'refused') await page.waitForSelector('.ws-toast:has-text("The view was not saved.")', { timeout: 4000 });
      const want = then === 'saved' ? 'default' : 'compact';
      if (then !== 'refused') assert((await savedViews(page, then === 'back' ? 2 : 1)).join() === (then === 'back' ? 'default,compact' : 'default'), 'the views were not saved');
      await viewEnds(page, want);
      await textStays(page, settled, assert, 'c-reply-1', 'First. Second.', then);
      if (want === 'compact') await everyCompactSave(page, settled, 'c-reply-1', 'm-reply-1');
      else await page.waitForTimeout(2200);
      assert(JSON.stringify(await savedReplies(page)) === '[["manual:c-reply-1","First."]]' && (await replyOps(page)).length === 1, JSON.stringify([await savedReplies(page), await replyOps(page)]));
      assert(await page.inputValue('#reply-body') === 'First. Second.', 'the newer text was lost');
      if (want === 'compact') {
        await page.click('#reply-body');
        await page.keyboard.press('End');
        await page.keyboard.type('!');
        await page.waitForSelector('.ws-reply-status:has-text("Saved on this device")', { timeout: 4000 });
        assert(JSON.stringify(await savedReplies(page)) === '[["manual:c-reply-1","First. Second.!"]]', JSON.stringify(await savedReplies(page)));
      }
    });
    await context.close().catch(() => {});
  }
  {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check('reply R29: an autosave already due saves nothing once the saved view is Default', async () => {
      await openRow(page, settled, 'compact', 'c-reply-1');
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      // Changed by another writer: nothing is flushed, and the timer is still running.
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'default' }));
      await viewEnds(page, 'default');
      await page.waitForTimeout(3200);
      assert((await replyOps(page)).length === 0, `the due autosave ran: ${JSON.stringify(await replyOps(page))}`);
      await textStays(page, settled, assert, 'c-reply-1', BODY, 'in Default');
    });
    await context.close().catch(() => {});
  }

  // R30 (R52): a Compact send whose confirm is still on its way when the view changes. Afterwards
  // the sent text is gone, with its saved reply; text typed since stays, saved only if Compact had
  // saved it or had it queued. Default says where it went in a toast. Nothing shows elsewhere.
  for (const [channel, { id, to }] of Object.entries(REPLIES)) for (const typed of ['nothing', 'in Compact', 'in Default']) for (const then of ['stays', 'back']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R30 (${channel}, typed since: ${typed}, Default ${then}): a Compact send that ends after a view change`, async () => {
      const newer = 'Newer words.';
      await openRow(page, settled, 'compact', id);
      await page.fill('#reply-body', BODY);
      await page.evaluate(() => { window.__confirmHold = true; window.__finishConfirm = null; });
      await page.click('[data-action="reply-send"]');
      if (channel === 'mail') {
        await page.waitForSelector(CONFIRM);
        await submitDialog(page);
      }
      await page.waitForFunction(() => typeof window.__finishConfirm === 'function', null, { timeout: 4000 });
      // Cancel doesn't recall it; it gives the box back.
      if (channel === 'mail') await cancelDialog(page);
      const type = async () => {
        // A requested view change closes Compact's row; it can be opened again until Default is drawn.
        await page.waitForTimeout(400);
        if (!await page.locator('#reply-body').count()) await openRow(page, settled, 'compact', id);
        await page.click('#reply-body');
        await page.keyboard.press('ControlOrMeta+a');
        await page.keyboard.type(newer);
      };
      if (typed === 'in Compact') await type();
      await changeViewByScript(page, assert, 'default');
      if (typed === 'in Default') await type();
      if (then === 'back') await changeViewByScript(page, assert, 'compact');
      await page.evaluate(() => { window.__confirmHold = false; window.__finishConfirm(); });
      const ends = then === 'back' ? 'compact' : 'default';
      assert((await savedViews(page, then === 'back' ? 2 : 1)).join() === (then === 'back' ? 'default,compact' : 'default'), 'the views were not saved');
      // The toast is Default's: it shows only when Default applied as the send ended.
      if (then === 'stays') await page.waitForSelector(`.ws-toast:has-text("Sent to ${to}.")`, { timeout: 4000 });
      await viewEnds(page, ends);
      await page.waitForTimeout(2500);
      const kept = typed === 'nothing' ? '' : newer;
      const stored = (await savedReplies(page)).filter(([rid]) => rid === `manual:${id}`).map(([, t]) => t);
      assert(JSON.stringify(stored) === JSON.stringify(typed === 'in Compact' ? [newer] : []), `saved: ${JSON.stringify(stored)}`);
      assert(await sent(page, calls) === 1 && await count(page, calls, 'action_prepare') === 1, `${await sent(page, calls)} confirms`);
      if (ends === 'default') assert(await page.locator('.ws-reply-status').count() === 0, 'a status line in Default');
      await textStays(page, settled, assert, id, kept, 'after the send');
      await openRow(page, settled, ends, id === 'c-reply-1' ? 'm-reply-1' : 'c-reply-1');
      assert(await page.inputValue('#reply-body') === '', 'the text shows in another conversation');
      await openRow(page, settled, ends, id);
      assert(await page.inputValue('#reply-body') === kept, `the box holds ${JSON.stringify(await page.inputValue('#reply-body'))}`);
      assert((await calls(page, 'draft_save')).filter(d => d.text === newer).length === (typed === 'in Compact' ? 1 : 0), 'the newer words were saved by themselves');
      if (ends === 'compact' && typed === 'in Default') {
        await page.click('#reply-body');
        await page.keyboard.press('End');
        await page.keyboard.type('!');
        await page.waitForSelector('.ws-reply-status:has-text("Saved on this device")', { timeout: 4000 });
        assert((await savedReplies(page)).some(([rid, t]) => rid === `manual:${id}` && t === `${newer}!`), 'an edit in Compact is not saved');
      }
      assert(await page.locator('.ws-toast-error').count() === 0, `an error: ${await page.locator('.ws-toast-error').allInnerTexts()}`);
    });
    await context.close().catch(() => {});
  }

  // R31 (R51, R55): what a draft that arrives saves, and what Keep mine, Replace and Restore save,
  // each once, with the right text and conversation. A restart then shows what the original shows.
  for (const view of ['default', 'compact']) {
    const start = async (page, text) => {
      await plan(page, { outcome: 'hold' });
      await openOptions(page);
      await page.click('#draft-options [data-action="ai-draft"]');
      await page.waitForSelector('.ws-draft-running');
      return () => page.evaluate(t => window.__finishDraft({ outcome: 'ok', text: t, questions: [] }), text);
    };
    const boxIs = (page, value) => page.waitForFunction(v => document.getElementById('reply-body')?.value === v, value, { timeout: 4000 });
    /** Saves `text` in Connect: Save draft in Default, the autosave in Compact. */
    const save = async (page, text) => {
      await page.fill('#reply-body', text);
      if (view === 'default') await page.click('[data-action="draft-save"]');
      await page.waitForFunction(t => window.__workspace.store.get().snapshot.records.some(r => r.id === 'manual:c-reply-1' && r.data.text === t), text, { timeout: 4000 });
      await settled(page);
    };
    const savesOf = async (page, text) => (await calls(page, 'draft_save')).filter(d => d.text === text).map(d => d.sourceId);
    const restart = async page => {
      await settled(page);
      await page.evaluate(() => sessionStorage.setItem('e2e.drafts', JSON.stringify(window.__workspace.store.get().snapshot.records.filter(r => r.kind === 'draft'))));
      await page.reload();
      await page.waitForSelector('.ws-inbox-row[data-id="c-reply-1"]');
      await openRow(page, settled, view, 'c-reply-1');
      return { text: await page.inputValue('#reply-body'), asks: await page.locator('.ws-draft-confirm').count() };
    };
    const each = async (name, run) => {
      const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view } });
      await check(`reply R31 (${view}): ${name}`, async () => {
        await openRow(page, settled, view, 'c-reply-1');
        await run(page);
      });
      await context.close().catch(() => {});
    };
    await each('A, a draft fills the empty box with nothing saved: it saves nothing', async page => {
      const finish = await start(page, 'Draft one');
      await finish();
      await boxIs(page, 'Draft one');
      await page.waitForTimeout(700);
      assert((await savesOf(page, 'Draft one')).length === 0, 'the draft was saved');
    });
    await each('B, over a saved reply with the box emptied: Claude\'s text is saved once', async page => {
      await save(page, 'My saved words');
      const finish = await start(page, 'Draft one');
      await page.fill('#reply-body', '');
      await finish();
      await boxIs(page, 'Draft one');
      await page.waitForTimeout(700);
      assert((await savesOf(page, 'Draft one')).join() === 'c-reply-1', JSON.stringify(await calls(page, 'draft_save')));
      const after = await restart(page);
      assert(after.text === 'Draft one' && after.asks === 0, `after a restart: ${JSON.stringify(after)}`);
    });
    await each('C, over a saved draft nobody changed: Claude\'s new text is saved once', async page => {
      const first = await start(page, 'Draft one');
      await first();
      await boxIs(page, 'Draft one');
      if (view === 'default') await page.click('[data-action="draft-save"]');
      else await page.click('.ws-crow-body .ws-thread-compact');
      await page.waitForFunction(() => window.__workspace.store.get().snapshot.records.some(r => r.id === 'manual:c-reply-1'), null, { timeout: 4000 });
      const second = await start(page, 'Draft two');
      await second();
      await boxIs(page, 'Draft two');
      await page.waitForTimeout(700);
      assert((await savesOf(page, 'Draft two')).join() === 'c-reply-1' && (await savesOf(page, 'Draft one')).join() === 'c-reply-1', JSON.stringify(await calls(page, 'draft_save')));
      const after = await restart(page);
      assert(after.text === 'Draft two' && after.asks === 0, `after a restart: ${JSON.stringify(after)}`);
    });
    await each('D, over typed text: it asks and saves nothing', async page => {
      const finish = await start(page, 'Draft one');
      await page.fill('#reply-body', 'My own words');
      await finish();
      await page.waitForSelector('.ws-draft-confirm', { timeout: 4000 });
      await page.waitForTimeout(700);
      assert((await savesOf(page, 'Draft one')).length === 0 && await page.inputValue('#reply-body') === 'My own words', 'the draft was saved or put in the box');
      if (view === 'default') assert((await replyOps(page)).length === 0, 'something was saved');
    });
    await each('text typed, and a message change, before a draft\'s own save runs: it saves Claude\'s text only', async page => {
      await save(page, 'My saved words');
      const finish = await start(page, 'Draft one');
      await page.fill('#reply-body', '');
      await hold(page, 'draft_save');
      await finish();
      await boxIs(page, 'Draft one');
      await isHeld(page);
      await page.focus('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type(' typed since');
      if (view === 'default') await openRow(page, settled, view, 'm-reply-1');
      await release(page);
      await page.waitForTimeout(view === 'default' ? 2500 : 600);
      assert((await savesOf(page, 'Draft one')).join() === 'c-reply-1', JSON.stringify(await calls(page, 'draft_save')));
      if (view === 'default') {
        assert(await page.inputValue('#reply-body') === '', 'the text moved to another conversation');
        assert(JSON.stringify(await savedReplies(page)) === '[["manual:c-reply-1","Draft one"]]', JSON.stringify(await savedReplies(page)));
        await openRow(page, settled, view, 'c-reply-1');
      }
      assert(await page.inputValue('#reply-body') === 'Draft one typed since', `the typed text: ${await page.inputValue('#reply-body')}`);
    });
    if (view === 'compact') continue;
    for (const answer of ['keep', 'replace']) {
      await each(`${answer === 'keep' ? 'Keep mine' : 'Replace'} saves once, only after its click`, async page => {
        const finish = await start(page, 'Draft one');
        await page.fill('#reply-body', 'My own words');
        await finish();
        await page.waitForSelector('.ws-draft-confirm', { timeout: 4000 });
        await page.waitForTimeout(2200);
        assert((await replyOps(page)).length === 0, 'something was saved before the click');
        await page.click(`[data-action="ai-draft-${answer}"]`);
        const want = answer === 'keep' ? 'My own words' : 'Draft one';
        await boxIs(page, want);
        await page.waitForTimeout(700);
        assert(JSON.stringify(await replyOps(page)) === '["draft_save"]' && (await savesOf(page, want)).join() === 'c-reply-1', JSON.stringify(await calls(page, 'draft_save')));
      });
    }
    await each('Save draft, more typed, Replace, then Restore: one save each, and a restart shows the restored text', async page => {
      await save(page, 'My saved words');
      await page.click('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type(' and more');
      const finish = await start(page, 'Draft one');
      await finish();
      await page.waitForSelector('.ws-draft-confirm', { timeout: 4000 });
      await page.waitForTimeout(700);
      assert((await replyOps(page)).length === 1, 'the arriving draft saved something');
      await page.click('[data-action="ai-draft-replace"]');
      await boxIs(page, 'Draft one');
      await page.waitForTimeout(700);
      await page.click('[data-action="ai-draft-restore"]');
      await boxIs(page, 'My saved words and more');
      await page.waitForTimeout(700);
      const saves = (await calls(page, 'draft_save')).map(d => [d.sourceId, d.text]);
      assert(JSON.stringify(saves) === JSON.stringify([['c-reply-1', 'My saved words'], ['c-reply-1', 'Draft one'], ['c-reply-1', 'My saved words and more']]), JSON.stringify(saves));
      const after = await restart(page);
      assert(after.text === 'My saved words and more' && after.asks === 0, `after a restart: ${JSON.stringify(after)}`);
    });
    await each('Claude\'s untouched draft is left to its record: a newer one that arrives while away shows', async page => {
      const first = await start(page, 'Draft one');
      await first();
      await boxIs(page, 'Draft one');
      await openRow(page, settled, view, 'm-reply-1');
      await openRow(page, settled, view, 'c-reply-1');
      await boxIs(page, 'Draft one');
      const second = await start(page, 'Draft two');
      await openRow(page, settled, view, 'm-reply-1');
      await second();
      await page.waitForTimeout(700);
      assert(await page.inputValue('#reply-body') === '', 'a draft shows in another conversation');
      await openRow(page, settled, view, 'c-reply-1');
      await boxIs(page, 'Draft two');
      assert(await page.locator('.ws-draft-confirm').count() === 0 && (await replyOps(page)).length === 0, 'it asks, or something was saved');
    });
  }

  // R32: a Compact send moved to Default that then fails shows native's error once, in a toast; a
  // storage failure opens the recovery page, as in the original.
  for (const [channel, { id }] of Object.entries(REPLIES)) for (const op of ['draft_save', 'action_prepare']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R32 (${channel}): a Compact send whose ${op} fails after Default was chosen shows it once`, async () => {
      const message = `No answer to ${op}.`;
      await openRow(page, settled, 'compact', id);
      await page.fill('#reply-body', BODY);
      await hold(page, op);
      await page.click('[data-action="reply-send"]');
      await isHeld(page);
      await changeViewByScript(page, assert, 'default');
      // The held request is refused; nothing else asks for this operation.
      await page.evaluate(([o, m]) => { window.__failNext = { op: o, code: 'offline', message: m }; }, [op, message]);
      await release(page);
      await page.waitForSelector(`.ws-toast-error:has-text("${message}")`, { timeout: 4000 });
      await viewEnds(page, 'default');
      await page.waitForTimeout(600);
      // The box's own save on blur can be the one refused; Send's then works and is reviewed.
      const reviewed = await page.locator(REVIEW).count();
      assert(await page.locator('.ws-toast', { hasText: message }).count() === 1, `the toasts: ${await page.locator('.ws-toast').allInnerTexts()}`);
      assert(await sent(page, calls) === 0 && (op === 'draft_save' || reviewed === 0), 'it went on');
      if (reviewed) await cancelDialog(page);
      await textStays(page, settled, assert, id, BODY, 'after the failure');
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      await openRow(page, settled, 'compact', id);
      assert(await page.locator('.ws-reply-status:not(:empty)').count() === 0, `Compact shows it later: ${await page.locator('.ws-reply-status').allInnerTexts()}`);
    });
    await context.close().catch(() => {});
  }
  for (const op of ['draft_save', 'action_prepare']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R32: in Default, storage lost during ${op} opens the recovery page`, async () => {
      await openRow(page, settled, 'default', 'c-reply-1');
      await page.fill('#reply-body', BODY);
      await page.evaluate(o => { window.__failNext = { op: o, code: 'storage_unavailable', message: 'Connect lost access to its data folder.' }; }, op);
      await page.click(REVIEW_SEND);
      await page.waitForSelector('.ws-recovery', { timeout: 4000 });
      assert(await sent(page, calls) === 0 && await page.locator('.ws-modal[open]').count() === 0, 'it went on');
    });
    await context.close().catch(() => {});
  }

  // R33 (R54): Default's form left on screen while a change to Compact waits for the mouse button
  // (held on the heading: Compact's sizes move the form's own button at once). Its Review & send,
  // and a stale Compact Send in it, clicked by script, still open Review & send.
  for (const [channel, { id }] of Object.entries(REPLIES)) for (const how of ['submit', 'stale']) {
    const { page, context } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R33 (${channel}, ${how}): Default's form is reviewed with the mouse held and both views Compact`, async () => {
      await openRow(page, settled, 'default', id);
      await page.fill('#reply-body', BODY);
      const at = await page.locator('.ws-read-head h2').boundingBox();
      await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
      await page.mouse.down();
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'compact' }));
      await page.waitForFunction(() => window.__workspace.store.get().snapshot.settings.view === 'compact');
      assert(await page.locator('.ws-read form[data-form="reply"][data-review]').count() === 1, 'Default’s form left the screen');
      if (how === 'stale') await clickStaleSend(page);
      else await page.evaluate(s => document.querySelector(s).click(), REVIEW_SEND);
      await page.waitForSelector(REVIEW);
      await page.mouse.up();
      await page.waitForTimeout(400);
      assert((await text(page, '.ws-modal[open] .ws-modal-body')).includes(BODY), 'the review has another text');
      assert(await count(page, calls, 'action_prepare') === 1 && await sent(page, calls) === 0 && await page.locator(CONFIRM).count() === 0, 'it was sent or asked the short way');
      await cancelDialog(page);
      await viewEnds(page, 'compact');
      // The held redraw runs once the dialog has fully closed; until then Default's form (and its
      // box) is still on screen, and Compact then draws the row closed. Read the text after it.
      await page.waitForSelector('.ws-modal', { state: 'detached' });
      await page.waitForSelector('form[data-form="reply"][data-review]', { state: 'detached', timeout: 4000 });
      assert(await sent(page, calls) === 0, 'Cancel sent the reply');
      await textStays(page, settled, assert, id, BODY, 'in Compact');
    });
    await context.close().catch(() => {});
  }

  // R34: Today's open row and the draft options close on a change to Default (the options on any
  // change); the row's text and a running draft carry on in Inbox, also when the user changes page
  // while the view is being saved. Back in Compact no row is open.
  for (const leave of [false, true]) {
    const { page, context, errors } = await open({ hash: '#/today', enable: ['chat_send', 'mail_send'], settings: COMPACT });
    await check(`reply R34: a change to Default closes Today's open row and its options, keeping its text${leave ? ' (page changed meanwhile)' : ''}`, async () => {
      await page.click('.ws-attention .ws-msg-row[data-id="c-reply-1"]');
      await page.waitForSelector(`${TODAY_ROW('c-reply-1')} .ws-reply-bar`);
      await plan(page, { outcome: 'hold' });
      await page.click(`${TODAY_ROW('c-reply-1')} [data-action="ai-draft-quick"]`);
      await page.waitForSelector(`${TODAY_ROW('c-reply-1')} .ws-draft-running`);
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      await hold(page, 'settings_update');
      await page.evaluate(() => { window.__failNext = { op: 'draft_save', code: 'offline', message: 'The reply was not saved.' }; });
      await changeViewByScript(page, assert, 'default');
      // The reply's save is queued behind the view's, which is held.
      await isHeld(page);
      if (leave) await page.evaluate(() => window.__workspace.route('calendar'));
      await release(page);
      await page.waitForSelector('.ws-toast-error:has-text("The reply was not saved.")', { timeout: 4000 });
      await viewEnds(page, 'default');
      await settled(page);
      if (!leave) {
        assert(await page.locator('.ws-attention :is(.ws-crow-body, [aria-expanded="true"])').count() === 0 && await page.locator('#reply-body').count() === 0, 'the row is still open');
        assert(await page.evaluate(() => location.hash === '#/today' && document.activeElement === document.body), 'the page or the focus moved');
      }
      assert(await page.evaluate(() => window.__workspace.state.todayOpen) === null, 'the row would open again');
      await page.evaluate(() => window.__workspace.route('inbox'));
      await openRow(page, settled, 'default', 'm-reply-1');
      assert(await page.inputValue('#reply-body') === '', 'the text shows in another conversation');
      await openRow(page, settled, 'default', 'c-reply-1');
      assert(await page.inputValue('#reply-body') === BODY, `Inbox’s box holds ${await page.inputValue('#reply-body')}`);
      await page.waitForSelector('.ws-read .ws-draft-running');
      await page.evaluate(() => window.__finishDraft({ outcome: 'ok', text: 'Claude’s words', questions: [] }));
      await page.waitForSelector('.ws-read .ws-draft-confirm', { timeout: 4000 });
      assert(await page.inputValue('#reply-body') === BODY && (await replyOps(page)).length === 0, 'the draft replaced or saved the text');
      await page.evaluate(() => window.__workspace.route('today'));
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      assert(await page.locator('.ws-attention .ws-crow-body').count() === 0, 'a row opened again in Compact');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  for (const [from, to] of [['compact', 'default'], ['default', 'compact']]) {
    const { page, context, errors } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: { view: from } });
    await check(`reply R34: ${from} to ${to} closes the draft options, and a running draft fills the box there`, async () => {
      await openRow(page, settled, from, 'c-reply-1');
      await openOptions(page);
      await changeViewByScript(page, assert, to);
      assert(await page.locator('#draft-options').count() === 0, 'the options stay open');
      await viewEnds(page, to);
      await settled(page);
      assert(await page.locator('#draft-options').count() === 0 && await page.evaluate(() => window.__workspace.state.draftPopover) === null, 'the options came back');
      await changeViewByScript(page, assert, from);
      await viewEnds(page, from);
      await openRow(page, settled, from, 'c-reply-1');
      await plan(page, { outcome: 'hold' });
      await openOptions(page);
      await page.click('#draft-options [data-action="ai-draft"]');
      await page.waitForSelector('.ws-draft-running');
      await changeViewByScript(page, assert, to);
      await viewEnds(page, to);
      await settled(page);
      if (to === 'compact') await openRow(page, settled, to, 'c-reply-1');
      await page.waitForSelector('.ws-draft-running');
      await page.evaluate(() => window.__finishDraft({ outcome: 'ok', text: 'Claude’s words', questions: [] }));
      await page.waitForFunction(() => document.getElementById('reply-body')?.value === 'Claude’s words', null, { timeout: 4000 });
      await page.waitForSelector(`${to === 'compact' ? '.ws-crow-body' : '.ws-read'} .ws-draft-provenance`);
      assert((await calls(page, 'ai_draft')).length === 1 && (await calls(page, 'job_cancel')).length === 0, 'the draft was started again or stopped');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // R35: an automation's draft shows in both views, and with voice on its Context says so.
  for (const theme of ['dark', 'light']) for (const view of ['default', 'compact']) {
    const { page, context } = await open({
      theme, hash: '#/inbox', enable: ['mail_send'], automations: true, voice: 'ready', settings: { view },
      patch: (s, now) => {
        const draft = contractFixtures().draftVoice;
        s.records.push({ ...draft, id: 'ai:m-reply-1', connectionId: s.connection.id, updatedAt: Math.floor(now / 1000), data: { ...draft.data, sourceId: 'm-reply-1', draftKey: 'm-reply-1', provenance: { ...draft.data.provenance, automationId: 'auto-reply', messageIds: ['m-reply-1'] } } });
      },
    });
    await check(`reply R35 (${theme}, ${view}): an automation's draft shows with its voice in Context`, async () => {
      await openRow(page, settled, view, 'm-reply-1');
      assert((await page.inputValue('#reply-body')).length > 0, 'the draft is not in the box');
      const source = (await text(page, '.ws-draft-source')).replace(/\s+/g, ' ');
      assert(/Drafted by “Draft replies to Ann”.* · in your voice/.test(source), source);
      await page.click('[data-action="ai-draft-context"]');
      const lines = await page.locator('#draft-context .ws-draft-voice').allInnerTexts();
      assert(lines.some(line => line.startsWith('Your voice (')), JSON.stringify(lines));
      await settled(page);
      await page.locator('.ws-reply').scrollIntoViewIfNeeded();
      await shot(page, `reply-automation-draft-${theme}-${view}`);
      assert((await replyOps(page)).length === 0, 'drawing it saved something');
    });
    await context.close().catch(() => {});
  }

  // R36 (R53): your own Outlook message has no reply form in either view, and Done still works.
  for (const view of ['default', 'compact']) {
    const { page, context, errors } = await open({ hash: '#/inbox', enable: ['mail_send'], settings: { view } });
    await check(`reply R36 (${view}): your own Outlook message has Done and no reply form`, async () => {
      await page.click('.ws-lane[data-lane="fyi"]');
      await page.click('.ws-inbox-row[data-id="m-thread-mine"]');
      await page.waitForSelector(`${view === 'compact' ? '.ws-crow-body' : '.ws-read'}[data-message-id="m-thread-mine"]`);
      assert(await page.locator('form[data-form="reply"], #reply-body').count() === 0, 'a reply form shows');
      await noOverflow(page, assert, 'your own message');
      await page.click('[data-action="message-archive"][data-id="m-thread-mine"]');
      await page.waitForSelector('.ws-toast:has-text("Marked done.")');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // R37: text typed in Default and carried to Compact, where "Tell AI what to change" is asked of
  // it, is still the user's: back in Default it stays in its box through another message or page,
  // whatever became of the change (a change makes it the draft state's `baseline`, which is not
  // Claude's text then). Nothing is saved, and back in Compact only after an edit.
  for (const [channel, { id }] of Object.entries(REPLIES)) for (const change of ['none', 'running', 'failed', 'stopped', 'dismissed', 'asked again and refused']) for (const leave of ['message', 'page']) {
    const { page, context, errors } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'] });
    await check(`reply R37 (${channel}, change: ${change}, another ${leave}): Default keeps the text a Compact change was asked about`, async () => {
      const other = id === 'c-reply-1' ? 'm-reply-1' : 'c-reply-1';
      const unsaved = async what => {
        const ops = await replyOps(page);
        assert(ops.length === 0 && (await savedReplies(page)).length === 0, `${what}: ${JSON.stringify([ops, await savedReplies(page)])}`);
      };
      await openRow(page, settled, 'default', id);
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      await textStays(page, settled, assert, id, BODY, 'in Compact');
      if (change !== 'none') {
        await plan(page, { outcome: 'hold' });
        await page.fill('#reply-change', 'shorter');
        await page.press('#reply-change', 'Enter');
        await page.waitForSelector('.ws-draft-running', { timeout: 4000 });
        assert((await lastCall(page, 'ai_draft')).revise === BODY, 'the change was asked of other text');
      }
      if (['failed', 'dismissed', 'asked again and refused'].includes(change)) {
        await page.evaluate(() => window.__finishDraft({ outcome: 'failed', errorClass: 'timeout' }));
        await page.waitForSelector('.ws-draft-error', { timeout: 4000 });
      }
      await changeViewByScript(page, assert, 'default');
      await viewEnds(page, 'default');
      await textStays(page, settled, assert, id, BODY, 'back in Default');
      assert(await page.locator('.ws-draft-running').count() === (['running', 'stopped'].includes(change) ? 1 : 0), 'the change’s row');
      if (change === 'stopped') {
        await page.click('.ws-draft-running [data-action="ai-draft-stop"]');
        await page.waitForSelector('.ws-draft-running', { state: 'detached' });
      }
      if (change === 'dismissed') {
        await page.click('[data-action="ai-draft-dismiss"]');
        await page.waitForSelector('.ws-draft-error', { state: 'detached' });
      }
      if (change === 'asked again and refused') {
        await page.evaluate(() => { window.__failNext = { op: 'ai_draft', code: 'offline', message: 'The change was not asked.' }; });
        await page.click('[data-action="ai-draft-retry"]');
        await page.waitForSelector('.ws-toast-error:has-text("The change was not asked.")', { timeout: 4000 });
      }
      assert(await page.inputValue('#reply-body') === BODY, 'the box lost the text before it was left');
      for (const turn of [1, 2]) {
        if (leave === 'message') {
          await openRow(page, settled, 'default', other);
          assert(await page.inputValue('#reply-body') === '', 'the text shows in another conversation');
        } else {
          await page.evaluate(() => window.__workspace.route('calendar'));
          await settled(page);
          await page.evaluate(() => window.__workspace.route('inbox'));
          await settled(page);
        }
        await openRow(page, settled, 'default', id);
        const back = await page.inputValue('#reply-body');
        assert(back === BODY, `the typed text is gone (turn ${turn}): the box holds ${JSON.stringify(back)}, kept ${JSON.stringify(await page.evaluate(() => window.__workspace.state.replyCarry))}`);
      }
      await unsaved('in Default');
      await changeViewByScript(page, assert, 'compact');
      await viewEnds(page, 'compact');
      await textStays(page, settled, assert, id, BODY, 'in Compact again');
      await everyCompactSave(page, settled, id, other);
      assert(await page.inputValue('#reply-body') === BODY, 'Compact lost the text');
      await unsaved('back in Compact, before an edit');
      await page.click('#reply-body');
      await page.keyboard.press('End');
      await page.keyboard.type('!');
      await page.waitForSelector('.ws-reply-status:has-text("Saved on this device")', { timeout: 4000 });
      assert(JSON.stringify(await savedReplies(page)) === JSON.stringify([[`manual:${id}`, `${BODY}!`]]), JSON.stringify(await savedReplies(page)));
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // R38: a Send made with the mouse ends in the reply box, as a submit from the box does (R25):
  // Default's Review & send for both channels, Compact's Outlook confirm, and Compact's Teams Send
  // (no dialog). The Send button is disabled while the send starts (the double-send guard), so the
  // dialog had nothing to give focus back to and it fell to the page body. On Cancel too; and still
  // once only.
  for (const [view, channel] of [['default', 'chat'], ['default', 'mail'], ['compact', 'mail'], ['compact', 'chat']]) {
    const { id } = REPLIES[channel];
    const { page, context, errors } = await open({ hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? COMPACT : null });
    await check(`reply R38 (${view}, ${channel}): a clicked Send ends with focus in the reply box`, async () => {
      const dialog = view === 'compact' ? CONFIRM : REVIEW;
      // Read once the closed dialog has left the page (its close event gives focus back).
      const focused = async () => {
        await page.waitForSelector('.ws-modal', { state: 'detached' });
        return page.evaluate(() => document.activeElement?.id || document.activeElement?.tagName);
      };
      await openRow(page, settled, view, id);
      await page.fill('#reply-body', BODY);
      if (view === 'compact' && channel === 'chat') {
        // Sent in the click: no dialog, and the emptied box leaves Send disabled.
        await page.click('[data-action="reply-send"]');
        await page.waitForSelector(`.ws-reply-status:has-text("Sent to ${REPLIES.chat.to}")`, { timeout: 4000 });
        assert(await focused() === 'reply-body', `focus after Send: ${await focused()}`);
        await settled(page);
        assert(await focused() === 'reply-body', `focus after the next draw: ${await focused()}`);
        assert(await sent(page, calls) === 1, `sent ${await sent(page, calls)} times`);
        assert(errors.length === 0, errors.join(' | '));
        return;
      }
      await page.click(view === 'compact' ? '[data-action="reply-send"]' : REVIEW_SEND);
      await page.waitForSelector(dialog);
      await cancelDialog(page);
      assert(await focused() === 'reply-body', `focus after Cancel: ${await focused()}`);
      await page.click(view === 'compact' ? '[data-action="reply-send"]' : REVIEW_SEND);
      await page.waitForSelector(dialog);
      await submitDialog(page);
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      assert(await focused() === 'reply-body', `focus after Send: ${await focused()}`);
      await settled(page);
      assert(await focused() === 'reply-body', `focus after the next draw: ${await focused()}`);
      assert(await sent(page, calls) === 1, `sent ${await sent(page, calls)} times`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  await runWithReplyChecks({ open, check, assert, shot, settled, calls });
  await todayRowActionChecks({ open, check, assert, shot, calls });
  await doubleClickSendChecks({ open, check, assert, settled, calls });
}

async function runWithReplyChecks({ open, check, assert, shot, settled, calls }) {
  // R39 (2026-12-03-run-with-picker): Draft options' "Run with", in both views. Closed it reads the
  // Teams draft route; opening it keeps the typed instructions; This time goes with one draft and
  // never saves Settings › AI; a refused model shows under the control with the popover open
  // again; All chat drafts saves only routes.chat_draft (Settings › AI then shows it) and drafts
  // without run; the ✦ quick draft link never sends run.
  const RUN = '#draft-options [data-run-with-field="draft-run"]';
  const pickRun = async (page, profile, model) => {
    if (!(await page.locator(`${RUN} .ws-run-with-panel`).count())) await page.click(`${RUN} [data-action="run-with-toggle"]`);
    await page.selectOption(`${RUN} select[data-field="profile"]`, profile);
    if (model !== undefined) await page.selectOption(`${RUN} select[data-field="model"]`, model);
  };
  const draftNow = async (page, calls) => {
    const n = (await calls(page, 'ai_draft')).length;
    await page.click('#draft-options [data-action="ai-draft"]');
    await page.waitForFunction(k => window.__bridgeCalls.filter(([o]) => o === 'ai_draft').length > k, n);
    return lastCall(page, 'ai_draft');
  };
  for (const [view, theme] of [['compact', 'dark'], ['default', 'light']]) {
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/inbox', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? COMPACT : null });
    await check(`reply R39 (${view}): Draft options’ Run with: This time once, a refusal inline, All chat drafts saved, the ✦ link with no run`, async () => {
      await plan(page, { outcome: 'ok', ms: 300 });
      await openRow(page, settled, view, 'c-reply-1');
      await openOptions(page);
      const label = (await text(page, `${RUN} [data-action="run-with-toggle"]`)).replace(/\s+/g, ' ').trim();
      assert(label === 'Run with Claude Code', `closed label: ${label}`);
      assert(await page.locator(`${RUN} .ws-run-with-dot[aria-label="Working"]`).count() === 1 && await page.locator(`${RUN} .ws-badge`).count() === 0, 'the status is a dot');
      assert(await page.locator(`${RUN} .ws-run-with-panel`).count() === 0, 'closed until asked for');
      await page.fill('#draft-instructions', 'Say Thursday works');
      await pickRun(page, 'codemie:prod', 'claude-haiku-4-5');
      assert(await page.inputValue('#draft-instructions') === 'Say Thursday works', 'opening it keeps the instructions');
      assert(/Sent only to CodeMie · prod/.test(await text(page, '#draft-privacy')), 'the privacy line names the picked profile');
      const fits = await page.evaluate(() => { const r = document.getElementById('draft-options').getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight + 1 && r.left >= 0 && r.right <= innerWidth + 1; });
      assert(fits, 'the popover stays in the window with the control open');
      await page.waitForTimeout(150);
      await shot(page, `run-with-draft-options-${view}`);
      await plan(page, { outcome: 'hold' });
      const once = await draftNow(page, calls);
      assert(JSON.stringify(once.run) === JSON.stringify({ profile: 'codemie:prod', model: 'claude-haiku-4-5' }) && once.instructions === 'Say Thursday works', JSON.stringify(once));
      // While it runs, the running label says the run was chosen for this time.
      await page.waitForFunction(() => /· chosen…$/.test(document.querySelector('.ws-draft-running [data-draft-label]')?.textContent || ''), null, { timeout: 4000 });
      await page.evaluate(() => window.__finishDraft({ outcome: 'ok' }));
      await plan(page, { outcome: 'ok', ms: 300 });
      await page.waitForSelector('.ws-draft-provenance', { timeout: 4000 });
      // The next draft: the route again.
      await openOptions(page);
      assert((await text(page, `${RUN} [data-action="run-with-toggle"]`)).replace(/\s+/g, ' ').trim() === 'Run with Claude Code', 'the next popover starts on the route');
      const next = await draftNow(page, calls);
      assert(!('run' in next), JSON.stringify(next));
      assert((await calls(page, 'ai_settings_save')).length === 0, 'This time saved Settings › AI');
      await page.waitForFunction(() => !document.querySelector('.ws-draft-running'), null, { timeout: 4000 });
      // Refused: the popover opens again as it was, the refusal under the control.
      await openOptions(page);
      await page.fill('#draft-instructions', 'Keep it brief');
      await pickRun(page, 'codemie:prod', 'claude-sonnet-4-5');
      await page.evaluate(() => { window.__runWithdrawn = ['claude-sonnet-4-5']; });
      await page.click('#draft-options [data-action="ai-draft"]');
      await page.waitForSelector(`${RUN} .ws-run-with-error`, { timeout: 4000 });
      assert((await text(page, `${RUN} .ws-run-with-error`)).trim() === 'That model is not offered by this profile.', 'the refusal reads native’s');
      assert(await page.inputValue('#draft-instructions') === 'Keep it brief', 'the instructions stay');
      await page.evaluate(() => { window.__runWithdrawn = []; });
      // All chat drafts: saved as the route, then drafted without run.
      await page.selectOption(`${RUN} select[data-field="model"]`, '');
      await page.click(`${RUN} label.ws-ms-radio-card:has(input[value="all"])`);
      // The save failing: the popover opens again with the typed instructions, the reason under
      // the control, and nothing is drafted.
      const drafts = (await calls(page, 'ai_draft')).length;
      await page.evaluate(() => { window.__aiSaveRefuse = 'Connect couldn’t save Settings › AI. Try again.'; });
      await page.click('#draft-options [data-action="ai-draft"]');
      await page.waitForSelector(`${RUN} .ws-run-with-error`, { timeout: 4000 });
      assert((await text(page, `${RUN} .ws-run-with-error`)).trim() === 'Connect couldn’t save Settings › AI. Try again.', 'the save’s reason');
      assert(await page.inputValue('#draft-instructions') === 'Keep it brief', 'the instructions survive a failed save');
      assert((await calls(page, 'ai_draft')).length === drafts, 'drafted after a failed save');
      const all = await draftNow(page, calls);
      assert(!('run' in all), JSON.stringify(all));
      const saves = await calls(page, 'ai_settings_save');
      const saved = saves.at(-1);
      assert(saves.length === 2 && saved.routes.chat_draft?.profile === 'codemie:prod' && !saved.routes.chat_draft.model && saved.defaultProfile === 'claude', JSON.stringify(saves));
      assert(JSON.stringify(Object.keys(saved.routes).sort()) === JSON.stringify(['chat_draft', 'mail_draft', 'summary', 'triage']), JSON.stringify(saved.routes));
      if (view === 'compact') {
        await page.waitForFunction(() => !document.querySelector('.ws-draft-running'), null, { timeout: 4000 });
        await page.fill('#reply-body', '');
        await settled(page);
        const n = (await calls(page, 'ai_draft')).length;
        await page.click('.ws-reply-hint [data-action="ai-draft-quick"]');
        await page.waitForFunction(k => window.__bridgeCalls.filter(([o]) => o === 'ai_draft').length > k, n);
        assert(!('run' in await lastCall(page, 'ai_draft')), 'the ✦ link sent run');
      }
      await page.evaluate(() => window.__workspace.route('settings', 'ai'));
      await settled(page);
      await page.waitForSelector('select[data-action="ai-route"][data-route="chat_draft"][data-field="profile"]');
      assert(await page.inputValue('select[data-action="ai-route"][data-route="chat_draft"][data-field="profile"]') === 'codemie:prod', 'Settings › AI shows the new row');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}

async function todayRowActionChecks({ open, check, assert, shot, calls }) {
  // R40 (compact-meetings-inbox-today design § 3): each Today row has "Reply inline" and "Reply"
  // beside "Draft reply", in both views, shown on hover and focus and reached by Tab. A row's click
  // keeps its flow (Default: Inbox; Compact: in place). "Reply inline" opens the row in place on
  // Today with the thread and the view's own form (Default: Save draft and Review & send), a second
  // click closes it, one row is open at a time and each conversation keeps its typed text. A send
  // from the open row goes once and leaves focus in that row's reply box. "Reply" opens the
  // message in Inbox with its reply box.
  for (const [view, theme] of [['default', 'light'], ['compact', 'dark']]) {
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/today', enable: ['chat_send', 'mail_send'], settings: view === 'compact' ? COMPACT : {} });
    await check(`reply R40 (${view}): Today rows offer Reply inline in place and Reply in Inbox`, async () => {
      const ROW = id => `.ws-attention .ws-msg-row[data-id="${id}"]`;
      const INLINE = id => `.ws-attention [data-action="attention-reply-inline"][data-id="${id}"]`;
      const REPLY = id => `.ws-attention [data-action="attention-reply"][data-id="${id}"]`;
      const FORM = view === 'default' ? 'form[data-form="reply"][data-review] .ws-reply-actions' : '.ws-reply-bar';
      await page.waitForSelector(ROW('c-reply-1'));
      const rows = await page.locator('.ws-attention .ws-msg-row').count();
      for (const name of ['Reply inline', 'Reply']) {
        const n = await page.locator('.ws-attention').getByRole('button', { name, exact: true }).count();
        assert(n === rows, `${n} "${name}" buttons for ${rows} rows`);
      }
      assert(await page.locator('.ws-attention .ws-msg-row :is([data-action="attention-reply-inline"], [data-action="attention-reply"])').count() === 0, 'an action sits inside the row’s button');
      // Tab from the row: Reply inline, Reply, Draft reply; shown while focused.
      await page.focus(ROW('c-reply-1'));
      const tabs = [];
      for (let i = 0; i < 3; i++) {
        await page.keyboard.press('Tab');
        tabs.push(await page.evaluate(() => `${document.activeElement?.dataset.action}:${document.activeElement?.dataset.id}`));
      }
      assert(JSON.stringify(tabs) === JSON.stringify(['attention-reply-inline:c-reply-1', 'attention-reply:c-reply-1', 'draft-reply:c-reply-1']), JSON.stringify(tabs));
      const shown = sel => page.waitForFunction(s => getComputedStyle(document.querySelector(s).closest('.ws-row-actions')).opacity === '1', sel, { timeout: 2000 }).then(() => true, () => false);
      assert(await shown(INLINE('c-reply-1')), 'the actions are hidden while focused');
      await page.mouse.move(0, 0);
      await page.focus(ROW('m-reply-1'));
      await page.hover(ROW('c-reply-2'));
      assert(await shown(INLINE('c-reply-2')), 'the actions are hidden on hover');
      await shot(page, `reply-today-row-actions-${view}`);

      // A row's click keeps its flow.
      if (view === 'default') {
        await page.click(ROW('m-reply-1'));
        await page.waitForSelector('.ws-read[data-message-id="m-reply-1"] .ws-reply-actions');
        assert(await page.evaluate(() => location.hash) === '#/inbox', 'the row did not open Inbox');
        await page.evaluate(() => window.__workspace.route('today'));
        await page.waitForSelector(ROW('m-reply-1'));
        assert(await page.locator('.ws-attention .ws-crow-body').count() === 0, 'a row opened in place');
      } else {
        await page.click(ROW('m-reply-1'));
        await page.waitForSelector(`${TODAY_ROW('m-reply-1')} .ws-reply-bar`);
        await page.click(ROW('m-reply-1'));
        await page.waitForSelector(TODAY_ROW('m-reply-1'), { state: 'detached' });
      }

      // Reply inline: in place, the thread and the view's form; typed text stays per conversation.
      await rowAction(page, INLINE('c-reply-1'));
      await page.waitForSelector(`${TODAY_ROW('c-reply-1')} ${FORM}`);
      assert(await page.evaluate(() => location.hash) === '#/today', 'Reply inline left Today');
      assert(await page.locator(`${INLINE('c-reply-1')}[aria-expanded="true"]`).count() === 1, 'Reply inline is not marked open');
      assert(await page.locator(`${TODAY_ROW('c-reply-1')} .ws-thread-compact .ws-bubble`).count() > 0, 'no thread under the row');
      if (view === 'default') {
        assert(await page.locator(`${TODAY_ROW('c-reply-1')} [data-action="draft-save"]`).count() === 1 && (await text(page, `${TODAY_ROW('c-reply-1')} ${REVIEW_SEND}`)).trim() === 'Review & send', 'not Default’s form');
        assert(await page.locator(`${TODAY_ROW('c-reply-1')} :is(.ws-reply-bar, [data-action="reply-send"])`).count() === 0, 'Compact’s composer in Default');
      }
      assert(await page.evaluate(() => document.activeElement && document.activeElement !== document.body), 'focus fell to the page');
      await noOverflow(page, assert, 'Today with a row open');
      await shot(page, `reply-today-inline-${view}`);
      await page.click('#reply-body');
      await page.keyboard.type('Inline words');
      await rowAction(page, INLINE('m-reply-1'));
      await page.waitForSelector(`${TODAY_ROW('m-reply-1')} ${FORM}`);
      assert(await page.locator('.ws-attention .ws-crow-body').count() === 1, 'two rows open');
      assert(await page.inputValue('#reply-body') === '', 'the text shows in another conversation');
      await rowAction(page, INLINE('m-reply-1'));
      await page.waitForSelector('.ws-attention .ws-crow-body', { state: 'detached' });
      await rowAction(page, INLINE('c-reply-1'));
      await page.waitForSelector(`${TODAY_ROW('c-reply-1')} ${FORM}`);
      assert(await page.inputValue('#reply-body') === 'Inline words', `the box holds ${await page.inputValue('#reply-body')}`);

      // One send, and focus back in this row's reply box.
      const before = await sent(page, calls);
      if (view === 'default') {
        await page.click(`${TODAY_ROW('c-reply-1')} ${REVIEW_SEND}`);
        await page.waitForSelector(REVIEW);
        await page.waitForTimeout(300);
        assert(await page.locator('.ws-modal[open]').count() === 1 && await count(page, calls, 'action_prepare') === 1, `${await count(page, calls, 'action_prepare')} prepares`);
        await submitDialog(page);
        await page.waitForSelector('.ws-toast:has-text("Sent for delivery.")', { timeout: 4000 });
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      } else {
        await page.click(`${TODAY_ROW('c-reply-1')} [data-action="reply-send"]`);
        await page.waitForSelector(`${TODAY_ROW('c-reply-1')} .ws-reply-status:has-text("Sent to Jordan.")`, { timeout: 4000 });
      }
      await page.waitForTimeout(300);
      assert(await sent(page, calls) === before + 1, `${await sent(page, calls) - before} sends`);
      assert(await page.evaluate(sel => document.activeElement?.id === 'reply-body' && !!document.activeElement.closest(sel), TODAY_ROW('c-reply-1')), `focus is on ${await page.evaluate(() => document.activeElement?.id || document.activeElement?.tagName)}`);

      // Reply: the message in Inbox, with its reply box focused.
      await rowAction(page, REPLY('m-reply-1'));
      await page.waitForSelector(view === 'default' ? '.ws-read[data-message-id="m-reply-1"] .ws-reply-actions' : '.ws-crow-body[data-message-id="m-reply-1"] .ws-reply-bar');
      assert(await page.evaluate(() => location.hash) === '#/inbox', 'Reply did not open Inbox');
      await page.waitForFunction(() => document.activeElement?.id === 'reply-body', null, { timeout: 2000 }).catch(() => {});
      assert(await page.evaluate(() => document.activeElement?.id === 'reply-body'), 'the reply box is not focused');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}

async function doubleClickSendChecks({ open, check, assert, settled, calls }) {
  // R41: a double-click on the button that opens a send's dialog (Default's Review & send in Inbox
  // and in Today's open row, Compact's Send… for a mail) leaves exactly one dialog open: the
  // second click lands on the dialog's backdrop as it opens and must not cancel it. Its Send then
  // sends exactly once.
  const cases = [
    { name: 'Default Inbox', view: 'default', hash: '#/inbox', dialog: REVIEW, button: REVIEW_SEND, id: 'c-reply-1' },
    { name: 'Default Today row', view: 'default', hash: '#/today', dialog: REVIEW, button: `${TODAY_ROW('c-reply-1')} ${REVIEW_SEND}`, id: 'c-reply-1' },
    { name: 'Compact mail confirm', view: 'compact', hash: '#/inbox', dialog: CONFIRM, button: '[data-action="reply-send"]', id: 'm-reply-1' },
  ];
  for (const c of cases) {
    const { page, context, errors } = await open({ hash: c.hash, enable: ['chat_send', 'mail_send'], settings: c.view === 'compact' ? COMPACT : {} });
    await check(`reply R41 (${c.name}): a double-click opens one dialog that stays, and its Send sends once`, async () => {
      if (c.hash === '#/today') {
        await rowAction(page, `.ws-attention [data-action="attention-reply-inline"][data-id="${c.id}"]`);
        await page.waitForSelector(`${TODAY_ROW(c.id)} form[data-review]`);
      } else await openRow(page, settled, c.view, c.id);
      await page.click('#reply-body');
      await page.keyboard.type(BODY);
      await page.dblclick(c.button);
      await page.waitForTimeout(800);
      const open = await page.locator('.ws-modal[open]').count();
      assert(open === 1 && await page.locator(c.dialog).count() === 1, `${open} dialogs open after a double-click, ${await count(page, calls, 'action_prepare')} prepares`);
      assert(await count(page, calls, 'action_prepare') === 1, `${await count(page, calls, 'action_prepare')} prepares`);
      await submitDialog(page);
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      await page.waitForTimeout(400);
      assert(await sent(page, calls) === 1, `${await sent(page, calls)} sends`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}
