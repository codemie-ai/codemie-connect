// Browser checks of the workflow editor's panel (workflow-editor-ux): the step rail beside one
// selected step's form, and what every redraw keeps (S3): Build, Help me write, a step, an
// outcome, a stage or a section added or removed, and a kind change each keep the selected step,
// the rail's scroll and the caret; a redraw that hides the selected step selects the nearest one.
// Dark, 1000 × 560 px, so the rail scrolls. Each check opens the editor itself: the runner closes
// any dialog between checks.
//
//   WORKSPACE_E2E_ONLY=workflow-editor PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs
import { join } from 'node:path';

const PANEL = '.ws-modal[open].ws-auto-panel';

export async function workflowEditorChecks({ open, check, assert, settled, OUT }) {
  const { page, context, errors } = await open({ theme: 'dark', width: 1000, height: 560, hash: '#/automations' });
  const shot = name => page.screenshot({ path: join(OUT, `workflow-editor-${name}.png`) });
  const pause = () => page.waitForTimeout(150);

  const ASK = '.ws-modal[open]:not(.ws-auto-panel)';

  /** Opens the editor on a Workflows template (`id`) or on a new workflow (no id). A click that
   *  lands while the hub redraws (its catch-up loading) is lost, so it is tried again. */
  const openEditor = async id => {
    // The runner's Escape between checks only keeps a changed draft (it asks); discard what is left.
    if (await page.locator(ASK).count()) await page.click(`${ASK} [type="submit"]`);
    await page.waitForSelector(PANEL, { state: 'detached', timeout: 1000 }).catch(() => {});
    await page.waitForSelector('.ws-page-automations .ws-automations');
    await page.click('[data-action="dock-tab"][data-tab="auto-list"]');
    await page.waitForSelector('.ws-auto2-template');
    for (let attempt = 0; ; attempt++) {
      await settled(page);
      await page.click(id ? `[data-action="automation-template"][data-id="${id}"]` : '[data-action="automation-new"]');
      try {
        await page.waitForSelector(`${PANEL} #automation-editor`, { timeout: 3000 });
        break;
      } catch (err) {
        if (attempt >= 2) throw err;
      }
    }
    await pause();
  };
  // A changed draft asks before Cancel closes it; these checks are done with the draft, so discard.
  const closeEditor = async () => {
    await page.click(`${PANEL} .ws-auto-footer [data-modal-close]`);
    await page.waitForSelector(`${ASK}, :not(:has(${PANEL}))`, { timeout: 1000 }).catch(() => {});
    if (await page.locator(ASK).count()) await page.click(`${ASK} [type="submit"]`);
    await page.waitForSelector(PANEL, { state: 'detached' });
  };
  const selected = () => page.getAttribute(`${PANEL} .ws-auto-rail [aria-selected="true"]`, 'data-step');
  const pick = async key => {
    await page.click(`${PANEL} .ws-auto-rail [role="option"][data-step="${key}"]`);
    await page.waitForSelector(`${PANEL} #auto-step-${key}:not([hidden])`);
  };
  /** Scrolls the rail to its end and answers how far that is. */
  const scrollRail = () => page.evaluate(sel => { const r = document.querySelector(`${sel} .ws-auto-rail`); r.scrollTop = r.scrollHeight; return r.scrollTop; }, PANEL);
  const rail = () => page.evaluate(sel => { const r = document.querySelector(`${sel} .ws-auto-rail`); return { top: r.scrollTop, max: r.scrollHeight - r.clientHeight }; }, PANEL);
  /** The cursor put in `selector` from `start` to `end`. */
  const caretIn = (selector, start, end) => page.evaluate(([s, a, b]) => { const el = document.querySelector(s); el.focus(); el.setSelectionRange(a, b); }, [`${PANEL} ${selector}`, start, end]);
  const caret = () => page.evaluate(() => { const el = document.activeElement; return [el?.id, el?.selectionStart, el?.selectionEnd]; });
  /** After a redraw: the step is still `step` and the rail scrolls where it did (or as far as it now can). */
  const kept = async (what, step, top) => {
    assert(await selected() === step, `${what}: selected ${await selected()}, wanted ${step}`);
    const now = await rail();
    assert(Math.abs(now.top - Math.min(top, now.max)) <= 1, `${what}: rail scroll ${now.top}, was ${top}`);
  };

  await check('workflow-editor: the panel opens with the name in its header and the rail; Up and Down move between steps', async () => {
    await openEditor('budget-requests');
    assert(await page.locator(`${PANEL} .ws-auto-head #auto-name`).count() === 1, 'the name in the header');
    assert(await page.locator(`${PANEL} .ws-auto-rail[role="listbox"]`).count() === 1, 'the rail');
    // Budget requests has no sender yet: it opens on Match with the cursor in From.
    assert(await selected() === 'match', `selected ${await selected()}`);
    assert(await page.evaluate(() => document.activeElement?.id) === 'auto-senders', 'the cursor in From');
    assert(await page.locator(`${PANEL} .ws-auto-step:not([hidden])`).count() === 1, 'one step shows');
    const box = await page.locator(PANEL).boundingBox();
    assert(box.width > 900, `the panel fills the window: ${box.width}px`);
    await page.focus(`${PANEL} .ws-auto-rail [role="option"][data-step="match"]`);
    await page.keyboard.press('ArrowUp');
    await page.waitForSelector(`${PANEL} #auto-step-when:not([hidden])`);
    assert(await page.evaluate(() => document.activeElement?.dataset.step) === 'when', 'focus moved with the selection');
    await page.keyboard.press('ArrowDown');
    await page.waitForSelector(`${PANEL} #auto-step-match:not([hidden])`);
    await page.click(`${PANEL} [data-action="automation-step-next"]`);
    await page.waitForSelector(`${PANEL} #auto-step-read:not([hidden])`);
    await page.click(`${PANEL} [data-action="automation-step-prev"]`);
    await page.waitForSelector(`${PANEL} #auto-step-match:not([hidden])`);
    await shot('open');
  });

  await check('workflow-editor S3: a stage and an outcome added or removed keep the step and the rail scroll', async () => {
    await openEditor('budget-requests');
    await pick('track');
    const top = await scrollRail();
    assert(top > 0, 'the rail scrolls at 560 px');
    const stages = () => page.locator(`${PANEL} #auto-step-track .ws-auto-stage`).count();
    const before = await stages();
    await page.click(`${PANEL} #auto-step-track [data-action="automation-add-stage"]`);
    await page.waitForFunction(([s, n]) => document.querySelectorAll(`${s} #auto-step-track .ws-auto-stage`).length === n + 1, [PANEL, before]);
    await kept('add a stage', 'track', top);
    assert(await page.evaluate(() => document.activeElement?.dataset.action) === 'automation-add-stage', 'focus back on Add stage');
    await page.locator(`${PANEL} #auto-step-track [data-action="automation-remove-stage"]`).last().click();
    await page.waitForFunction(([s, n]) => document.querySelectorAll(`${s} #auto-step-track .ws-auto-stage`).length === n, [PANEL, before]);
    await kept('remove a stage', 'track', top);
    await pick('outcomes');
    const outcomeTop = await scrollRail();
    const outcomes = () => page.locator(`${PANEL} #auto-step-outcomes .ws-auto-outcome`).count();
    const had = await outcomes();
    await page.click(`${PANEL} [data-action="automation-add-outcome"]`);
    await page.waitForFunction(([s, n]) => document.querySelectorAll(`${s} #auto-step-outcomes .ws-auto-outcome`).length === n + 1, [PANEL, had]);
    await kept('add an outcome', 'outcomes', outcomeTop);
    await page.locator(`${PANEL} #auto-step-outcomes [data-action="automation-remove-outcome"]`).last().click();
    await page.waitForFunction(([s, n]) => document.querySelectorAll(`${s} #auto-step-outcomes .ws-auto-outcome`).length === n, [PANEL, had]);
    await kept('remove an outcome', 'outcomes', outcomeTop);
  });

  await check('workflow-editor S3: Help me write keeps the step, the rail scroll and the caret', async () => {
    await openEditor('budget-requests');
    await pick('decide');
    const top = await scrollRail();
    await page.evaluate(() => { window.__helpDelay = 500; });
    await page.click(`${PANEL} #auto-step-decide [data-action="automation-help"][data-kind="prompt"]`);
    await caretIn('#auto-name', 2, 5);
    await page.waitForSelector(`${PANEL} [data-action="automation-help-accept"]`, { timeout: 5000 });
    await page.evaluate(() => { window.__helpDelay = 0; });
    await kept('Help me write', 'decide', top);
    const [id, start, end] = await caret();
    assert(id === 'auto-name' && start === 2 && end === 5, `caret ${id} ${start}-${end}`);
    await page.click(`${PANEL} [data-action="automation-help-keep"]`);
    await pause();
    await kept('Keep mine', 'decide', top);
  });

  await check('workflow-editor S3: Build keeps the step, the rail scroll and the caret', async () => {
    await openEditor('budget-requests');
    await pick('describe');
    const top = await scrollRail();
    await page.fill(`${PANEL} #auto-describe`, 'Budget requests sent to me: check the project, then approve.');
    await page.evaluate(() => { window.__describeDelay = 500; });
    await page.click(`${PANEL} [data-action="automation-build"]`);
    await page.waitForSelector(`${PANEL} [data-action="automation-build"][aria-busy="true"]`);
    await caretIn('#auto-name', 1, 4);
    await page.waitForSelector(`${PANEL} [data-action="automation-build"]:not([aria-busy])`, { timeout: 5000 });
    await page.evaluate(() => { window.__describeDelay = 0; });
    await kept('Build', 'describe', top);
    const [id, start, end] = await caret();
    assert(id === 'auto-name' && start === 1 && end === 4, `caret ${id} ${start}-${end}`);
  });

  await check('workflow-editor S3: Stop tracking selects the nearest step; a kind change keeps When and its focus', async () => {
    await openEditor('budget-requests');
    await pick('track');
    const top = await scrollRail();
    await page.click(`${PANEL} [data-action="automation-remove-track"]`);
    await page.waitForSelector(`${PANEL} #auto-step-track`, { state: 'detached' });
    await kept('Stop tracking', 'do', top);
    assert(await page.locator(`${PANEL} .ws-auto-step:not([hidden])`).count() === 1, 'one step shows');
    await pick('when');
    const whenTop = await scrollRail();
    await page.click(`${PANEL} [data-action="automation-kind"][data-kind="schedule"]`);
    await page.waitForSelector(`${PANEL} #auto-time:visible`);
    await kept('a kind change', 'when', whenTop);
    assert(await page.evaluate(() => document.activeElement?.dataset.kind) === 'schedule', 'focus on the kind picked');
    await shot('kind-change');
    await closeEditor();
  });

  await check('workflow-editor S3: a step and a section added or removed keep the step; taking the selected one away selects the nearest', async () => {
    await openEditor();
    await pick('do');
    await page.fill(`${PANEL} #auto-prompt`, 'Summarize my morning.');
    const addStep = async key => {
      await page.click(`${PANEL} .ws-auto-add-step > summary`);
      await page.click(`${PANEL} [data-action="automation-add-step"][data-step="${key}"]`);
      await page.waitForSelector(`${PANEL} .ws-auto-rail [role="option"][data-step="${key}"]`);
    };
    await addStep('read');
    await kept('add Read', 'do', 0);
    await addStep('briefing');
    await kept('add Briefing', 'do', 0);
    assert(await page.inputValue(`${PANEL} #auto-prompt`) === 'Summarize my morning.', 'typed text kept');
    await pick('briefing');
    const sections = () => page.locator(`${PANEL} #auto-step-briefing .ws-auto-stage`).count();
    const had = await sections();
    await page.click(`${PANEL} [data-action="automation-brief-add"]`);
    await page.waitForFunction(([s, n]) => document.querySelectorAll(`${s} #auto-step-briefing .ws-auto-stage`).length === n + 1, [PANEL, had]);
    await kept('add a section', 'briefing', (await rail()).top);
    await page.locator(`${PANEL} [data-action="automation-brief-remove"]`).last().click();
    await page.waitForFunction(([s, n]) => document.querySelectorAll(`${s} #auto-step-briefing .ws-auto-stage`).length === n, [PANEL, had]);
    await kept('remove a section', 'briefing', (await rail()).top);
    await page.click(`${PANEL} [data-action="automation-remove-briefing"]`);
    await page.waitForSelector(`${PANEL} .ws-auto-rail [role="option"][data-step="briefing"]`, { state: 'detached' });
    assert(await selected() === 'do', `Stop briefing selects the nearest step: ${await selected()}`);
    await closeEditor();
  });

  /** S4: `way` closes an unchanged editor at once; with a changed draft it asks, Keep editing leaves
   *  the editor open with its edit, and Discard changes closes it. */
  const guardCheck = (name, way) => check(`workflow-editor S4: ${name} asks before closing a changed draft and closes an unchanged one at once`, async () => {
    await openEditor();
    await way();
    await page.waitForSelector(PANEL, { state: 'detached' });
    await openEditor();
    await page.fill(`${PANEL} #auto-name`, 'Changed name');
    await way();
    await page.waitForSelector(`${ASK} [type="submit"]`);
    assert(/Discard your changes\?/.test(await page.textContent(ASK)), 'the confirm words the question');
    assert(await page.locator(PANEL).count() === 1, 'the editor stays under the question');
    await page.click(`${ASK} [data-modal-close]`);
    await page.waitForSelector(ASK, { state: 'detached' });
    assert(await page.inputValue(`${PANEL} #auto-name`) === 'Changed name', 'Keep editing leaves the edit');
    await way();
    await page.click(`${ASK} [type="submit"]`);
    await page.waitForSelector(PANEL, { state: 'detached' });
  });
  await guardCheck('Cancel', () => page.click(`${PANEL} .ws-auto-footer [data-modal-close]`));
  await guardCheck('Close', () => page.click(`${PANEL} .ws-auto-head [data-modal-close]`));
  await guardCheck('Escape', () => page.keyboard.press('Escape'));
  await guardCheck('backdrop', () => page.mouse.click(2, 2));

  // AC7–AC10: a failed Save shows every problem at once; typing a fix patches the counts, the
  // sentences and the outlines, and the field typed in keeps its node and its caret.
  await check('workflow-editor AC7-AC10: a failed Save lists every problem; typing a fix keeps the caret and updates the counts', async () => {
    await openEditor();
    const count = () => page.evaluate(sel => { const m = /(\d+) problems? to fix/.exec(document.querySelector(`${sel} [data-footer-status]`)?.textContent || ''); return m ? Number(m[1]) : 0; }, PANEL);
    assert(await page.locator(`${PANEL} .ws-field-error`).count() === 0, 'nothing flagged while building');
    await page.click(`${PANEL} .ws-auto-footer [data-commit]`);
    await page.waitForSelector(`${PANEL} .ws-auto-foot-count`);
    const before = await count();
    assert(before >= 2, `the footer counts every problem: ${before}`);
    assert(new RegExp(`Fix ${before} problems to save`).test(await page.textContent(`${PANEL} [data-save-note]`)), 'the note by Save');
    assert(!(await page.textContent(`${PANEL} .ws-modal-error`)).trim(), 'no banner at the top');
    assert(/Required/.test(await page.textContent(`${PANEL} #auto-name-error`)), 'the name marked Required');
    assert(await page.evaluate(() => document.activeElement?.id) === 'auto-name', 'the cursor in the first problem');
    // Type into the name with the caret in the middle: the same node, the caret where it was.
    await page.keyboard.type('Ab');
    await caretIn('#auto-name', 1, 1);
    await page.evaluate(sel => { document.querySelector(`${sel} #auto-name`).__kept = true; }, PANEL);
    await page.keyboard.type('x');
    assert(await page.inputValue(`${PANEL} #auto-name`) === 'Axb', 'typed at the caret');
    assert(JSON.stringify(await caret()) === JSON.stringify(['auto-name', 2, 2]), `caret kept: ${await caret()}`);
    assert(await page.evaluate(sel => document.querySelector(`${sel} #auto-name`).__kept === true, PANEL), 'the field was not redrawn');
    assert(await count() === before - 1, `the count drops: ${await count()}`);
    assert(await page.locator(`${PANEL} #auto-name-error`).count() === 0, 'its sentence goes');
    assert(await page.getAttribute(`${PANEL} #auto-name`, 'aria-invalid') === null, 'its outline goes');
    // Go to next problem: the cursor in the next field, and a fix there patches in place too.
    await page.click(`${PANEL} [data-action="automation-next-problem"]`);
    const id = await page.evaluate(() => document.activeElement?.id);
    assert(id && id !== 'auto-name' && (await page.locator(`${PANEL} #${id}-error`).count()) === 1, `the cursor in the next problem: ${id}`);
    assert(await page.locator(`${PANEL} .ws-auto-rail [aria-selected="true"] .ws-auto-rail-count`).count() === 1, 'its step carries the count in the rail');
    await shot('problems');
    await closeEditor();
  });

  await check('workflow-editor AC4 AC6: More options stays open on a click inside it; When sending replies sets every outcome that sends', async () => {
    await openEditor('budget-requests');
    const more = `${PANEL} #auto-step-match details.ws-auto-more[data-more="match"]`;
    const isOpen = () => page.$eval(more, d => d.open);
    assert(!(await isOpen()), 'More options is closed when the step opens');
    assert(/More options · 1 set/.test(await page.textContent(`${more} > summary`)), 'Match by meaning is set');
    await page.click(`${more} > summary`);
    assert(await isOpen(), 'the summary opens it');
    // Match by meaning, inside it, redraws the form: the section stays open.
    await page.locator(`${more} #auto-meaning-on`).setChecked(false, { force: true });
    await page.waitForFunction(sel => /none set/.test(document.querySelector(`${sel} > summary`)?.textContent || ''), more);
    assert(await isOpen(), 'still open after the redraw');
    await shot('more-options');
    await pick('outcomes');
    assert(await page.locator(`${PANEL} details.ws-auto-more #auto-outcome-1-send`).count() === 1, 'an outcome’s own choice is under its More options');
    await page.selectOption(`${PANEL} #auto-sending`, 'auto_confident');
    await page.waitForFunction(sel => document.querySelector(`${sel} #auto-outcome-1-send`)?.value === 'auto_confident', PANEL);
    const modes = await page.evaluate(sel => [0, 1, 2].map(i => document.querySelector(`${sel} #auto-outcome-${i}-send`)?.value), PANEL);
    assert(JSON.stringify(modes) === JSON.stringify(['ask_approval', 'auto_confident', 'auto_confident']), `every outcome that sends, the approval waits: ${modes}`);
    assert(await page.inputValue(`${PANEL} #auto-sending`) === 'auto_confident', 'the setting reads what was picked');
    await closeEditor();
  });

  await check('workflow-editor: no page errors', async () => assert(errors.length === 0, errors.join(' | ')));
  await context.close().catch(() => {});
}
