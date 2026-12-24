// Browser checks of the workflow editor's panel (workflow-editor-ux): the step rail beside one
// selected step's form, and what every redraw keeps (S3): Build, Help me write, a step, an
// outcome, a stage or a section added or removed, and a kind change each keep the selected step,
// the rail's scroll and the caret; a redraw that hides the selected step selects the nearest one.
// Dark, 1000 × 560 px, so the rail scrolls. Each check opens the editor itself: the runner closes
// any dialog between checks.
//
//   WORKSPACE_E2E_ONLY=workflow-editor PLAYWRIGHT_CORE=… node ui/test/browser/workspace-e2e.mjs
import { join } from 'node:path';
import { workflowSetupChecks } from './workflow-setup-checks.mjs';

const PANEL = '.ws-modal[open].ws-auto-panel';

export async function workflowEditorChecks({ open, check, assert, settled, OUT, calls }) {
  const { page, context, errors } = await open({ theme: 'dark', width: 1000, height: 560, hash: '#/automations' });
  const shot = name => page.screenshot({ path: join(OUT, `workflow-editor-${name}.png`) });
  const pause = () => page.waitForTimeout(150);

  const ASK = '.ws-modal[open]:not(.ws-auto-panel)';
  /** After a close is asked for: the discard confirm is open or the panel is gone. */
  const askedOrClosed = p => p.waitForFunction(([ask, panel]) => !!document.querySelector(ask) || !document.querySelector(panel), [ASK, PANEL], { timeout: 1000 }).catch(() => {});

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
    // A blank workflow opens on its description, ready to type; these checks start at its first step.
    if (!id) assert((await caret())[0] === 'auto-describe', 'a blank workflow does not open on its description');
    await page.click(`${PANEL} #auto-setup-advanced`);
    await page.waitForSelector(`${PANEL} .ws-auto-rail:visible`);
  };
  // A changed draft asks before Cancel closes it; these checks are done with the draft, so discard.
  const closeEditor = async () => {
    await page.click(`${PANEL} .ws-auto-footer [data-modal-close]`);
    await askedOrClosed(page);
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
    assert(await page.locator(`${PANEL} .ws-auto-rail [role="listbox"]`).count() === 1, 'the rail');
    // AC1: every workflow opens on its first step, Budget requests (no sender yet) too.
    assert(await selected() === 'when', `selected ${await selected()}`);
    assert(await page.evaluate(() => document.activeElement?.id) !== 'auto-senders', 'no cursor in a step not shown');
    assert(await page.locator(`${PANEL} .ws-auto-step:not([hidden])`).count() === 1, 'one step shows');
    const box = await page.locator(PANEL).boundingBox();
    assert(box.width > 900, `the panel fills the window: ${box.width}px`);
    await page.focus(`${PANEL} .ws-auto-rail [role="option"][data-step="when"]`);
    await page.keyboard.press('ArrowDown');
    await page.waitForSelector(`${PANEL} #auto-step-match:not([hidden])`);
    assert(await page.evaluate(() => document.activeElement?.dataset.step) === 'match', 'focus moved with the selection');
    await page.keyboard.press('ArrowUp');
    await page.waitForSelector(`${PANEL} #auto-step-when:not([hidden])`);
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

  await check('workflow-editor S3: a step added opens; a section added or removed keeps the step; taking the selected one away selects the nearest', async () => {
    await openEditor();
    await pick('do');
    await page.fill(`${PANEL} #auto-prompt`, 'Summarize my morning.');
    const addStep = async key => {
      await page.click(`${PANEL} .ws-auto-add-step > summary`);
      await page.click(`${PANEL} [data-action="automation-add-step"][data-step="${key}"]`);
      await page.waitForSelector(`${PANEL} .ws-auto-rail [role="option"][data-step="${key}"]`);
    };
    await addStep('read');
    assert(await selected() === 'read', `the added step opens: ${await selected()}`);
    await addStep('briefing');
    assert(await selected() === 'briefing', `the added step opens: ${await selected()}`);
    assert(await page.inputValue(`${PANEL} #auto-prompt`) === 'Summarize my morning.', 'typed text kept');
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

  /** S4: `way` asks while Help me write runs, the draft unchanged; Keep editing leaves the editor
   *  open, and once the run is done the unchanged editor closes at once. */
  const busyCheck = (name, way) => check(`workflow-editor S4: ${name} asks while Help me write runs, the draft unchanged`, async () => {
    await openEditor();
    await pick('do');
    await page.evaluate(() => { window.__helpDelay = 1500; });
    await page.click(`${PANEL} #auto-step-do [data-action="automation-help"][data-kind="prompt"]`);
    await page.waitForSelector(`${PANEL} #auto-pipeline[aria-busy="true"]`);
    await way();
    await page.waitForSelector(`${ASK} [type="submit"]`);
    assert(/Discard your changes\?/.test(await page.textContent(ASK)), 'the confirm words the question');
    await page.click(`${ASK} [data-modal-close]`);
    await page.waitForSelector(ASK, { state: 'detached' });
    assert(await page.locator(PANEL).count() === 1, 'Keep editing leaves the editor open');
    await page.evaluate(() => { window.__helpDelay = 0; });
    await page.waitForSelector(`${PANEL} [data-action="automation-help-keep"]`, { timeout: 5000 });
    await page.click(`${PANEL} [data-action="automation-help-keep"]`);
    await pause();
    // Done and still unchanged (a redraw adds no blank pattern row): the same way closes at once.
    await way();
    await page.waitForSelector(PANEL, { state: 'detached' });
  });
  await busyCheck('Cancel', () => page.click(`${PANEL} .ws-auto-footer [data-modal-close]`));
  await busyCheck('Close', () => page.click(`${PANEL} .ws-auto-head [data-modal-close]`));
  await busyCheck('Escape', () => page.keyboard.press('Escape'));
  await busyCheck('backdrop', () => page.mouse.click(2, 2));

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
    await pick('match');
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

  // AC11: the real click path (the delegated click, requestSubmit, the dialog's submit, the commit buttons held off and back).
  await check('workflow-editor AC11: Save and run saves then runs; a refused one leaves both commit buttons on', async () => {
    const ops = () => page.evaluate(() => window.__bridgeCalls.map(([op]) => op));
    const runsBefore = (await calls(page, 'automation_run_now')).length;
    await openEditor();
    const saveRun = `${PANEL} [data-action="automation-save-run"]`;
    await page.click(saveRun);
    await page.waitForSelector(`${PANEL} .ws-auto-foot-count`);
    assert(await page.locator(`${PANEL} .ws-auto-footer [data-commit]`).count() === 2, 'Save and run and Save');
    assert(await page.locator(`${PANEL} .ws-auto-footer [data-commit]:disabled`).count() === 0, 'a refused Save and run leaves both commit buttons on');
    assert((await calls(page, 'automation_run_now')).length === runsBefore, 'nothing run');
    await page.fill(`${PANEL} #auto-name`, 'Save and run check');
    await pick('do');
    await page.fill(`${PANEL} #auto-prompt`, 'Summarize my morning.');
    const before = (await ops()).length;
    await page.click(saveRun);
    await page.waitForSelector(PANEL, { state: 'detached', timeout: 5000 });
    const after = (await ops()).slice(before).filter(op => op === 'automation_save' || op === 'automation_run_now');
    assert(JSON.stringify(after) === JSON.stringify(['automation_save', 'automation_run_now']), `saved then run: ${after}`);
  });

  // S1 / AC12 / AC18 (Task 10): layout, type and focus at the narrowest supported width (1000 px).
  /** Opens the editor on `id` in `p`, discarding a left-over draft ask first; closes it again with `closeIn`. */
  const openIn = async (p, id) => {
    if (await p.locator(ASK).count()) await p.click(`${ASK} [type="submit"]`);
    await p.waitForSelector(PANEL, { state: 'detached', timeout: 1000 }).catch(() => {});
    await p.waitForSelector('.ws-page-automations .ws-automations');
    await p.click('[data-action="dock-tab"][data-tab="auto-list"]');
    await p.waitForSelector('.ws-auto2-template');
    for (let attempt = 0; ; attempt++) {
      await settled(p);
      // The four older templates (TEMPLATES) have no card on the hub; their action still opens them.
      await p.evaluate(wanted => {
        if (document.querySelector(`[data-action="automation-template"][data-id="${wanted}"]`)) return;
        const b = document.createElement('button');
        b.dataset.action = 'automation-template';
        b.dataset.id = wanted;
        b.hidden = true;
        document.querySelector('.ws-auto2-template-grid').append(b);
      }, id);
      await p.locator(`[data-action="automation-template"][data-id="${id}"]`).dispatchEvent('click');
      try {
        await p.waitForSelector(`${PANEL} #automation-editor`, { timeout: 3000 });
        // These checks are the step editor's.
        await p.click(`${PANEL} #auto-setup-advanced`);
        await p.waitForSelector(`${PANEL} .ws-auto-rail:visible`);
        break;
      } catch (err) {
        if (attempt >= 2) throw err;
      }
    }
  };
  const closeIn = async p => {
    await p.click(`${PANEL} .ws-auto-footer [data-modal-close]`);
    await askedOrClosed(p);
    if (await p.locator(ASK).count()) await p.click(`${ASK} [type="submit"]`);
    await p.waitForSelector(PANEL, { state: 'detached' });
  };
  const overflowOf = (p, panel) => p.evaluate(sel => {
    const bad = [];
    for (const cls of ['', ' .ws-auto-pane', ' .ws-auto-rail', ' .ws-auto-footer']) {
      const el = document.querySelector(sel + cls);
      if (el && el.scrollWidth > el.clientWidth + 1) bad.push(`${cls || 'panel'} ${el.scrollWidth}>${el.clientWidth}`);
    }
    return bad;
  }, panel);

  for (const theme of ['dark', 'light']) {
    await check(`workflow-editor AC12 (${theme}): stage and section rows keep name, kind, move up, move down and delete on one line`, async () => {
      const t = theme === 'dark' ? { page, errors } : await open({ theme, width: 1000, height: 560, hash: '#/automations' });
      const p = t.page;
      const oneLine = async (id, step) => {
        await openIn(p, id);
        await p.click(`${PANEL} .ws-auto-rail [role="option"][data-step="${step}"]`);
        await p.waitForSelector(`${PANEL} #auto-step-${step}:not([hidden])`);
        const tops = await p.$$eval(`${PANEL} #auto-step-${step} .ws-auto-stage`, els => els.map(row => [...row.querySelectorAll('input:not([type=hidden]), select, button')].filter(c => c.offsetParent).map(c => { const r = c.getBoundingClientRect(); return Math.round(r.top + r.height / 2); })));
        assert(tops.length >= 2, `${id}: rows found (${tops.length})`);
        for (const row of tops) assert(row.length >= 5 && Math.max(...row) - Math.min(...row) <= 2, `${id} ${step}: a row lacks a control or wraps: ${row}`);
        await closeIn(p);
      };
      await oneLine('budget-requests', 'track');
      await oneLine('morning-briefing', 'briefing');
      assert(t.errors.length === 0, t.errors.join(' | '));
      if (theme === 'light') await t.context.close().catch(() => {});
    });
  }

  await check('workflow-editor AC12: a Track stage moves down and up through the draft', async () => {
    await openIn(page, 'budget-requests');
    await pick('track');
    const names = () => page.$$eval(`${PANEL} #auto-step-track .ws-auto-stage input[name$="-label"]`, els => els.map(el => el.value));
    const ids = () => page.$$eval(`${PANEL} #auto-step-track .ws-auto-stage input[name$="-id"]`, els => els.map(el => el.value));
    const [n0, i0] = [await names(), await ids()];
    assert(await page.locator(`${PANEL} #auto-step-track [data-action="automation-stage-up"][data-index="0"]`).isDisabled(), 'the first stage cannot move up');
    assert(await page.locator(`${PANEL} #auto-step-track [data-action="automation-stage-down"][data-index="${n0.length - 1}"]`).isDisabled(), 'the last stage cannot move down');
    await page.click(`${PANEL} #auto-step-track [data-action="automation-stage-down"][data-index="0"]`);
    await page.waitForFunction(([sel, was]) => document.querySelector(`${sel} #auto-step-track input[name="auto-track-stage-0-label"]`)?.value !== was, [PANEL, n0[0]]);
    assert(JSON.stringify(await names()) === JSON.stringify([n0[1], n0[0], ...n0.slice(2)]), `moved down: ${await names()}`);
    assert(JSON.stringify(await ids()) === JSON.stringify([i0[1], i0[0], ...i0.slice(2)]), `ids move with the stage: ${await ids()}`);
    assert(await selected() === 'track', 'Track stays selected');
    await page.click(`${PANEL} #auto-step-track [data-action="automation-stage-up"][data-index="1"]`);
    await page.waitForFunction(([sel, was]) => document.querySelector(`${sel} #auto-step-track input[name="auto-track-stage-0-label"]`)?.value === was, [PANEL, n0[0]]);
    assert(JSON.stringify(await ids()) === JSON.stringify(i0), `moved back: ${await ids()}`);
    await closeIn(page);
  });

  await check('workflow-editor AC18: the rail arrows, More options and the footer work from the keyboard with visible focus', async () => {
    await openIn(page, 'budget-requests');
    const focusRing = () => page.evaluate(() => {
      const el = document.activeElement;
      const cs = getComputedStyle(el);
      return { visible: el.matches(':focus-visible'), ring: (cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) > 0) || cs.boxShadow !== 'none', tag: `${el.tagName}.${el.className}` };
    });
    // The rail: focus the selected option, then Down / Up move between steps.
    await page.focus(`${PANEL} .ws-auto-rail [aria-selected="true"]`);
    await page.keyboard.press('Tab');
    await page.keyboard.press('Shift+Tab');
    const first = await selected();
    await page.keyboard.press('ArrowDown');
    await page.waitForFunction(([sel, was]) => document.querySelector(`${sel} .ws-auto-rail [aria-selected="true"]`)?.dataset.step !== was, [PANEL, first]);
    const second = await selected();
    assert(second !== first, `Down moves from ${first} to ${second}`);
    const ring = await focusRing();
    assert(ring.visible && ring.ring, `focus visible in the rail: ${JSON.stringify(ring)}`);
    await page.keyboard.press('ArrowUp');
    await page.waitForFunction(([sel, was]) => document.querySelector(`${sel} .ws-auto-rail [aria-selected="true"]`)?.dataset.step === was, [PANEL, first]);
    // More options: reached with the keyboard, opened with Enter.
    await pick('match');
    await page.focus(`${PANEL} #auto-step-match details.ws-auto-more > summary`);
    await page.keyboard.press('Tab');
    await page.keyboard.press('Shift+Tab');
    const more = await focusRing();
    assert(more.visible && more.ring, `focus visible on More options: ${JSON.stringify(more)}`);
    await page.keyboard.press('Enter');
    assert(await page.$eval(`${PANEL} #auto-step-match details.ws-auto-more`, d => d.open), 'Enter opens More options');
    // The footer: Tab walks its buttons, each with visible focus.
    const footer = `${PANEL} .ws-auto-footer`;
    const count = await page.locator(`${footer} button:not([disabled]):not([hidden])`).count();
    assert(count >= 2, `footer buttons: ${count}`);
    await page.focus(`${footer} button:not([disabled]):not([hidden])`);
    await page.keyboard.press('Tab');
    await page.keyboard.press('Shift+Tab');
    const seen = new Set();
    for (let i = 0; i < count; i++) {
      const r = await focusRing();
      assert(r.visible && r.ring, `footer focus visible: ${JSON.stringify(r)}`);
      seen.add(await page.evaluate(() => document.activeElement.textContent.trim() + document.activeElement.className));
      await page.keyboard.press('Tab');
    }
    assert(seen.size === count, `Tab reaches each footer button: ${seen.size} of ${count}`);
    await closeIn(page);
  });

  for (const theme of ['dark', 'light']) {
    await check(`workflow-editor S1 (${theme}): all 14 templates open and show every step at 1000 px without overflow`, async () => {
      const t = theme === 'dark' ? { page, errors } : await open({ theme, width: 1000, height: 560, hash: '#/automations' });
      const p = t.page;
      await p.waitForSelector('.ws-page-automations .ws-automations');
      await p.click('[data-action="dock-tab"][data-tab="auto-list"]');
      await p.waitForSelector('.ws-auto2-template');
      const hub = await p.$$eval('[data-action="automation-template"]', els => els.map(el => el.dataset.id));
      const ids = [...new Set([...hub, 'morning-brief', 'draft-replies', 'end-of-day', 'weekly-reflection'])];
      assert(ids.length === 14, `14 templates: ${ids.length}`);
      for (const id of ids) {
        await openIn(p, id);
        // A workflow with the setup screen has its steps behind Advanced.
        if (await p.locator(`${PANEL} #auto-setup-advanced`).count()) await p.click(`${PANEL} #auto-setup-advanced`);
        const keys = await p.$$eval(`${PANEL} .ws-auto-rail [role="option"]`, els => els.map(el => el.dataset.step));
        for (const key of keys) {
          await p.click(`${PANEL} .ws-auto-rail [role="option"][data-step="${key}"]`);
          const bad = await overflowOf(p, PANEL);
          assert(bad.length === 0, `${id} / ${key}: overflow ${bad.join(', ')}`);
        }
        await closeIn(p);
      }
      assert(t.errors.length === 0, t.errors.join(' | '));
      if (theme === 'light') await t.context.close().catch(() => {});
    });
  }

  await workflowSetupChecks({ open, check, assert, settled, OUT, calls });

  await check('workflow-editor: no page errors', async () => assert(errors.length === 0, errors.join(' | ')));
  await context.close().catch(() => {});
}
