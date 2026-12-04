// Browser checks of Ask and quick capture (spec docs/superpowers/specs/2026-11-26-ask-capture-design.md
// § 2, § 5–§ 12, § Copy, § Accessibility), run by workspace-e2e.mjs with its MOCKED native bridge.
// Run alone with `WORKSPACE_E2E_ONLY=ask`. Q1–Q14 below: the Ask page of a done thread across both
// themes, both views and three widths (the Chats pane or the "Chats" menu), the menu's field with its
// About chip and Recent, ⌘K on every page and where it does nothing (the terminal dock, a dialog,
// the setup sheet), a question answered by the `ask` job and a follow-up, every state from
// ask-states.json (Stop and ⌘., Ask again, Try again, the chooser on `needs_choice`, Microsoft not
// connected), the actions, history with Delete and Clear history, quick capture with every
// when-cases.json text, × and the source fields, ⌘↩, Note and Undo, Settings, Default/Compact
// parity, nothing sent or kept by rendering, and both features off by default (Q12). layout-checks.mjs E10–E13, tasks-provider P13
// and plugins-checks.mjs keep their own angles (the field's place and the rail, Back's focus, the
// By-date fold, the bar's live region and Tab order, the bar over plugin frames).
// `open({ ask: '<state>' })` takes an ask-states.json state and makes the mock's `ask_start` and
// Stop write the turn as native does; `window.__askThreads[id]` is what `ask_read` answers, and
// `window.__askJob = {threadId, turn}` settles that thread's running turn as the job would.
import { readFileSync } from 'node:fs';
import { noClip, FIXED_NOW } from './compact-checks.mjs';
import { askStates, askThread } from '../fixtures/workspace-fixture.mjs';
import { dueLabel } from '../../workspace/capture-model.js';
import { NAV, firstVisiblePage } from '../../workspace/shell.js';

const WHEN_CASES = JSON.parse(readFileSync(new URL('../fixtures/contract/when-cases.json', import.meta.url), 'utf8'));
const PRIVACY = 'Answers use what Connect has on this Mac: your tasks, calendar, mail and Teams previews, meeting notes, and facts from Knowledge when your voice is on. Only what fits each question goes to the AI profile Ask uses (Settings › AI). Ask never sends or changes anything; you choose each action.';
const NOT_CONNECTED = 'Microsoft 365 isn’t connected, so this answer leaves out your mail, Teams and calendar.';
const BUSY = 'Connect is still answering. Stop it or wait.';
const SENTINEL = 'ASK_SENTINEL_5c1e';
/** Tue 25 Nov 2025, 12:00 in Kyiv: the seeded mail from Priya lands on "Tue 25 Nov" (spec § 7). */
const TUE_25_NOV = Date.parse('2025-11-25T12:00:00+02:00');
/** The seeded records ask-thread.json's done turn points at here. */
const SEEDED = { a1: 'm-reply-1', t2: 'commit-1', e3: 'ev-standup', m4: 'c-reply-1', n5: 'ev-standup' };
/** Ops that write or send something: none may come from drawing a page. */
const WRITES = ['ask_start', 'ask_delete', 'task_save', 'note_append', 'ai_draft'];

const text = (page, selector) => page.locator(selector).first().innerText();
const squash = s => String(s ?? '').replace(/\s+/g, ' ').trim();
const viewSettings = view => (view === 'compact' ? { view: 'compact' } : null);
const hashOf = page => new URL(page.url()).hash;
/** reply-checks.mjs's `noOverflow` pattern. */
const noOverflow = async (page, assert, what) => {
  const overflow = await page.evaluate(() => Math.max(document.documentElement.scrollWidth - innerWidth, document.getElementById('workspace-main').scrollWidth - document.getElementById('workspace-main').clientWidth));
  assert(overflow <= 0, `${what} overflows by ${overflow}px`);
};
const count = async (page, op) => (await page.evaluate(o => window.__bridgeCalls.filter(([x]) => x === o).length, op));
const waitCount = (page, op, n) => page.waitForFunction(([o, n]) => window.__bridgeCalls.filter(([x]) => x === o).length === n, [op, n]);

/** Whether the window prevents a ⌘ key (`init`: code and key), sent as a cancelable keydown on the page. */
const keyPrevented = (page, init) => page.evaluate(init => {
  const ev = new KeyboardEvent('keydown', { ...init, metaKey: true, bubbles: true, cancelable: true });
  (document.activeElement || document.body).dispatchEvent(ev);
  return ev.defaultPrevented;
}, init);

/** ask-thread.json's done turn with its cites, About and actions on seeded records, and a done
 *  follow-up: the two turns of ask-states.json's `idle` thread "ask-7f2c". */
function doneThread() {
  const t = structuredClone(askThread());
  const first = t.turns[0];
  for (const c of first.cites) if (SEEDED[c.id]) c.recordId = SEEDED[c.id];
  first.about.recordId = 'm-reply-1';
  first.actions[1].recordId = 'ev-standup';
  first.actions[2].recordId = 'c-reply-1';
  const second = {
    ...structuredClone(first), id: 'turn-2', at: first.at + 60, jobId: 'job-2', question: 'And Jordan Lee?', about: null,
    answer: 'Jordan Lee asked for the QBR deck by Thursday [m8].',
    cites: [{ id: 'm8', kind: 'message', label: 'Jordan Lee · Teams · Wed 18 Nov', recordId: 'c-reply-1', title: null }],
    actions: [], searched: 'tasks 3 (Todoist) · messages 4', cut: false, took: 6,
  };
  t.turns = [first, second];
  t.nextRef = 9;
  return t;
}

/** The done thread whose newest turn is `turn` (merged over its follow-up). */
function threadEndingWith(turn) {
  const t = doneThread();
  t.turns[1] = { ...t.turns[1], answer: null, cites: [], actions: [], searched: null, took: null, ...turn };
  return t;
}

/** What `ask_read` answers for `thread.id` from now on, then the page on it (the route's own
 *  path: app.js's `route`), waiting for its newest turn. */
async function showThread(page, thread) {
  await page.evaluate(t => { window.__askThreads = { ...(window.__askThreads || {}), [t.id]: t }; }, thread);
  await page.evaluate(id => window.__workspace.route('ask', id), thread.id);
  await page.waitForSelector(`article[data-ask-turn="${thread.turns.at(-1).id}"]`);
}

/** The job settles `threadId`'s running turn (workspace-e2e.mjs `__askJob`). */
const finishJob = (page, threadId, turn) => page.evaluate(v => { window.__askJob = v; }, { threadId, turn });

/** The answer the job writes for a fresh question: the done turn's cites and actions. */
function jobAnswer() {
  const { answer, cites, actions, searched, cut, model } = doneThread().turns[0];
  return { state: 'done', answer, cites, actions, searched, cut, model, took: 9 };
}

const RUNNING_JOB = { id: 'job-9', kind: 'ask', key: 'ask:ask-7f2c', state: 'running', dueAt: 1795000401, attempts: 1, connectionId: null, workspaceId: 'personal', policy: {}, payload: { threadId: 'ask-7f2c', turnId: 'turn-2', purpose: 'ask', profile: 'claude', model: null, runModel: 'claude-sonnet-4-5', startedAt: 1795000401 }, result: null };

/** Priya's seeded mail from "Priya N." (spec § 2's chip). */
const priyaN = s => { s.records.find(r => r.id === 'm-reply-1').data.from = 'Priya N.'; };

export async function askChecks({ open: openPlain, check, assert, shot, settled, calls, OUT: _OUT }) {
  // Ask and quick capture are off by default: these checks start with both on, and the ones about
  // them being off say `features: false`.
  const open = options => openPlain({ features: true, ...options });
  /** ask-states.json's `state` with Ask on (the fixture's own `inMenu` is the default, off). */
  const asking = state => ({ ...askStates()[state], inMenu: true });

  // ---------------------------------------------------------------- Q1: the page, both themes, both views, three widths

  for (const theme of ['dark', 'light']) {
    for (const view of ['default', 'compact']) {
      for (const width of [1000, 1440, 1680]) {
        const { page, context, errors } = await open({ theme, width, height: 900, now: FIXED_NOW, ask: 'idle', voice: 'ready', settings: viewSettings(view) });
        await check(`ask Q1: ${theme} ${view} ${width}`, async () => {
          await showThread(page, doneThread());
          await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-actions');
          await settled(page);
          const seen = await page.evaluate(() => {
            const t1 = '[data-ask-turn="turn-1"]';
            const all = sel => [...document.querySelectorAll(sel)];
            return {
              turns: all('article.ws-ask-turn').map(a => a.querySelector('.ws-ask-q').textContent),
              marks: all(`${t1} .ws-ask-mark`).length,
              markButtons: all(`${t1} button.ws-ask-mark`).length,
              chips: all(`${t1} .ws-ask-cites li`).length,
              chipButtons: all(`${t1} button.ws-ask-cite[data-action="ask-cite"]`).length,
              actions: all(`${t1} .ws-ask-actions button`).map(b => b.dataset.action),
              meta: document.querySelector(`${t1} .ws-ask-meta summary`)?.textContent.trim(),
              box: document.getElementById('ask-follow-up')?.placeholder,
              privacy: document.querySelector('.ws-ask-fine')?.textContent,
              column: !!document.querySelector('.ws-ask-chats')?.getClientRects().length,
              menu: document.querySelector('.ws-ask-hmenu summary')?.textContent.trim() || null,
              main: document.getElementById('workspace-main').clientWidth,
              answerWidth: Math.round(document.querySelector('.ws-ask-col')?.getBoundingClientRect().width || 0),
            };
          });
          assert(seen.turns.join('|') === 'What did I promise Priya this week?|And Jordan Lee?', `turns: ${seen.turns.join('|')}`);
          assert(seen.marks === 7 && seen.markButtons === 5, `cite marks: ${seen.marks} (${seen.markButtons} buttons)`);
          assert(seen.chips === 7 && seen.chipButtons === 5, `cite chips: ${seen.chips} (${seen.chipButtons} buttons)`);
          assert(seen.actions.join(',') === 'ask-task,ask-go,ask-reply', `actions: ${seen.actions}`);
          assert(/^Claude Code · 14 s · from 12 tasks, 7 events, 9 messages, 2 meetings, 1 person, 1 fact · Shortened to fit\./.test(seen.meta || ''), `meta: ${seen.meta}`);
          assert(seen.box === 'Ask a follow-up…', `box: ${seen.box}`);
          assert(seen.privacy === PRIVACY, `privacy: ${seen.privacy}`);
          // ask-chat-layout: the Chats pane at a main area of 1,100 px or more, in either view; the "Chats" menu below.
          const wide = seen.main >= 1100;
          assert(seen.column === wide && (wide ? seen.menu === null : seen.menu === 'Chats ▾'), `history at main ${seen.main}: column ${seen.column}, menu ${seen.menu}`);
          assert(seen.answerWidth <= 720, `answer column ${seen.answerWidth}px`);
          await noOverflow(page, assert, `${theme} ${view} ${width}`);
          const clipped = await noClip(page);
          assert(clipped.length === 0, `clipped: ${clipped.join(' | ')}`);
          await shot(page, `ask-${theme}-${view}-${width}`);
          assert(errors.length === 0, errors.join(' | '));
        });
        await context.close().catch(() => {});
      }
    }
  }

  // ---------------------------------------------------------------- Q13: the chat layout (ask-chat-layout design)
  // Both views at 1400 and 1000: the Chats pane beside the Ask pane at 1400, the conversation a
  // centred column of at most 720 px with the question at its right edge; at 1000 no Chats pane
  // and the "Chats" menu lists the seeded chats; a 20-turn chat scrolls in `.ws-ask-scroll` with
  // the box pinned to the pane's bottom; typed text survives a redraw; Stop sits in the box,
  // comes next by Tab, and it and ⌘. each send the same job_cancel.

  const longThread = () => {
    const t = doneThread();
    t.id = 'ask-3a9e';
    t.turns = Array.from({ length: 20 }, (_, i) => ({ ...structuredClone(t.turns[i % 2]), id: `turn-${i + 1}`, jobId: `job-${i + 1}`, about: null, question: `Question ${i + 1}: what did Robin Vale ask for?` }));
    return t;
  };
  for (const view of ['compact', 'default']) {
    for (const width of [1400, 1000]) {
      const { page, context, errors } = await open({ theme: 'light', width, height: 900, now: FIXED_NOW, ask: 'idle', settings: viewSettings(view) });
      await check(`ask Q13 (${view} ${width}): the chat layout — panes, a centred column, the question on the right, the box pinned under a 20-turn chat, typed text kept`, async () => {
        await showThread(page, doneThread());
        await settled(page);
        const box = sel => page.evaluate(s => { const r = document.querySelector(s)?.getBoundingClientRect(); return r ? { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width } : null; }, sel);
        const [chats, pane, col, q] = [await box('.ws-ask-chats'), await box('.ws-ask-pane'), await box('.ws-ask-col'), await box('[data-ask-turn="turn-1"] .ws-ask-q')];
        // The column is centred in the pane's scroller (its client box: no scrollbar counted).
        const gaps = await page.evaluate(() => {
          const s = document.querySelector('.ws-ask-scroll');
          const c = document.querySelector('.ws-ask-col').getBoundingClientRect();
          const left = s.getBoundingClientRect().left + s.clientLeft;
          return { left: c.left - left, right: left + s.clientWidth - c.right };
        });
        assert(col.width <= 720, `column ${col.width}px`);
        assert(Math.abs(gaps.left - gaps.right) <= 2, `column not centred: ${JSON.stringify(gaps)}`);
        assert(Math.abs(q.right - col.right) <= 2, `question bubble right ${q.right}, column right ${col.right}`);
        await shot(page, `ask-chat-${view}-${width}-done`);
        if (width === 1400) {
          assert(chats && pane && chats.right <= pane.left && Math.abs(chats.top - pane.top) <= 1, `panes not side by side: ${JSON.stringify({ chats, pane })}`);
        } else {
          assert(!chats, 'a Chats pane at 1000');
          assert(await page.locator('.ws-ask-hmenu > summary:has-text("Chats")').count() === 1, 'no Chats menu');
          await page.click('.ws-ask-hmenu summary');
          await page.waitForSelector('.ws-ask-hmenu[open] .ws-menu-panel .ws-ask-hrow');
          const rows = await page.locator('.ws-ask-hmenu .ws-menu-panel .ws-ask-hrow').evaluateAll(as => as.map(a => a.dataset.askThread));
          assert(rows.join() === askStates().idle.threads.map(t => t.id).join(), `Chats menu lists ${rows.join()}`);
          await page.keyboard.press('Escape');
        }
        // A 20-turn chat: the scroller scrolls, the box stays at the pane's bottom.
        await showThread(page, longThread());
        await settled(page);
        const pinned = await page.evaluate(() => {
          const p = document.querySelector('.ws-ask-pane').getBoundingClientRect();
          const f = document.querySelector('.ws-ask-dock').getBoundingClientRect();
          const s = document.querySelector('.ws-ask-scroll');
          const m = document.getElementById('workspace-main');
          return { pane: p.bottom, box: f.bottom, fits: p.bottom <= innerHeight, scrolls: s.scrollHeight > s.clientHeight, main: m.scrollHeight - m.clientHeight };
        });
        assert(pinned.fits && pinned.box <= pinned.pane && pinned.pane - pinned.box <= 24, `box not pinned: ${JSON.stringify(pinned)}`);
        assert(pinned.scrolls && pinned.main <= 0, `.ws-ask-scroll is not what scrolls: ${JSON.stringify(pinned)}`);
        await shot(page, `ask-chat-${view}-${width}-long`);
        // Typed text survives a redraw, with focus.
        await page.fill('#ask-follow-up', 'follow up text');
        await page.evaluate(() => window.__refresh());
        await settled(page);
        const kept = await page.evaluate(() => ({ value: document.getElementById('ask-follow-up')?.value, focus: document.activeElement?.id }));
        assert(kept.value === 'follow up text' && kept.focus === 'ask-follow-up', `after a redraw: ${JSON.stringify(kept)}`);
        await noOverflow(page, assert, `${view} ${width}`);
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
  }
  for (const view of ['compact', 'default']) {
    const withJob = s => { s.jobs.push(structuredClone(RUNNING_JOB)); };
    const { page, context, errors } = await open({ theme: 'dark', width: 1400, height: 900, ask: 'running', patch: withJob, settings: viewSettings(view) });
    await check(`ask Q13 (${view}): Stop is in the box, next by Tab from the input's place, and it and ⌘. each send one job_cancel {id}`, async () => {
      await showThread(page, threadEndingWith({ state: 'running', jobId: 'job-9' }));
      await page.waitForSelector('[data-action="ask-stop"]');
      assert(await page.locator('form.ws-ask-page-box [data-action="ask-stop"]').count() === 1, 'Stop is not inside the box');
      const stop = await page.evaluate(() => { const r = document.querySelector('[data-action="ask-stop"]').getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height), name: document.querySelector('[data-action="ask-stop"]').textContent.trim() }; });
      assert(stop.w === 26 && stop.h === 26 && /^Stop/.test(stop.name), `Stop: ${JSON.stringify(stop)}`);
      await shot(page, `ask-chat-${view}-answering`);
      // The input is disabled while answering: Tab from the control before it lands on Stop.
      const ok = await page.evaluate(() => {
        const input = document.getElementById('ask-follow-up');
        const all = [...document.querySelectorAll('#workspace-app button:not([disabled]),#workspace-app a[href],#workspace-app input:not([disabled]),#workspace-app summary,#workspace-app [tabindex]:not([tabindex="-1"])')].filter(el => el.getClientRects().length);
        const before = all.filter(el => el.compareDocumentPosition(input) & Node.DOCUMENT_POSITION_FOLLOWING).at(-1);
        before?.focus();
        return !!before && document.activeElement === before;
      });
      assert(ok, 'no control before the input');
      await page.keyboard.press('Tab');
      assert(await page.evaluate(() => document.activeElement?.dataset.action) === 'ask-stop', `Tab landed on ${await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 80))}`);
      await page.keyboard.press('Enter');
      await waitCount(page, 'job_cancel', 1);
      await page.evaluate(({ thread, ask, job }) => { window.__askThreads[thread.id] = thread; window.__askSet(ask, [job]); }, { thread: threadEndingWith({ state: 'running', jobId: 'job-9' }), ask: asking('running'), job: RUNNING_JOB });
      await page.waitForSelector('[data-action="ask-stop"]');
      await page.keyboard.press('Meta+Period');
      await waitCount(page, 'job_cancel', 2);
      const cancels = await calls(page, 'job_cancel');
      assert(cancels.every(c => c.id === 'job-9' && Object.keys(c).join() === 'id'), JSON.stringify(cancels));
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q2: the field, its About chip and Recent

  for (const [view, theme] of [['default', 'light'], ['compact', 'dark']]) {
    // 2025, not 2026: 25 Nov 2026 is a Wednesday, and the chip's date shows no year.
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, now: TUE_25_NOV, hash: '#/inbox', ask: 'idle', patch: priyaN, settings: viewSettings(view) });
    await check(`ask Q2 (${view} ${theme}): the field first in the menu with ⌘K, the About chip follows the selection, none on Today, Recent opens a thread`, async () => {
      const place = await page.evaluate(() => {
        const field = document.querySelector('.ws-ask-field').getBoundingClientRect();
        const first = document.querySelector('.ws-sidebar .ws-nav button').getBoundingClientRect();
        return { first: field.bottom <= first.top, hint: document.querySelector('.ws-ask-hint')?.textContent, placeholder: document.getElementById('ask-input').placeholder };
      });
      assert(place.first && place.hint === '⌘K' && place.placeholder === 'Ask…', `the field: ${JSON.stringify(place)}`);
      await page.click('.ws-inbox-row[data-id="m-reply-1"]');
      await settled(page);
      await page.keyboard.press('Meta+KeyK');
      await page.waitForSelector('.ws-ask-chip');
      assert(squash(await text(page, '.ws-ask-chip span')) === 'About: Priya N. · mail · Tue 25 Nov', `chip: ${await text(page, '.ws-ask-chip span')}`);
      assert(await page.getAttribute('[data-action="ask-about-drop"]', 'aria-label') === 'Don’t ask about Priya N. · mail · Tue 25 Nov', 'the × label');
      await page.keyboard.type('what did I promise?');
      // Jordan's chat chosen while the question waits: the chip moves; the words stay.
      await page.click('.ws-inbox-row[data-id="c-reply-1"]');
      await page.waitForSelector('.ws-ask-chip span:has-text("About: Jordan Lee · Teams · Tue 25 Nov")');
      assert(await page.inputValue('#ask-input') === 'what did I promise?', 'the words went');
      await shot(page, `ask-field-${view}-${theme}-chip`);
      // Today: no chip, Recent with the seeded questions; ↑ Enter opens the oldest one's thread.
      await page.click('#ask-input');
      await page.keyboard.press('Escape');
      await page.keyboard.press('Escape');
      await page.evaluate(() => window.__workspace.route('today'));
      await page.evaluate(t => { window.__askThreads = { 'ask-51bd': t }; }, { ...doneThread(), id: 'ask-51bd', turns: [{ ...doneThread().turns[1], id: 'turn-1', question: 'Who is Marek Novak?' }] });
      await page.keyboard.press('Meta+KeyK');
      await page.waitForSelector('.ws-ask-recent li');
      assert(await page.locator('.ws-ask-chip').count() === 0, 'a chip on Today');
      const recent = await page.locator('.ws-ask-recent li').allInnerTexts();
      assert(recent.join('|') === 'What did I promise Priya this week?|When is the QBR?|Who is Marek Novak?', `Recent: ${recent.join('|')}`);
      await shot(page, `ask-field-${view}-${theme}-recent`);
      await page.keyboard.press('ArrowUp');
      await page.waitForSelector('#ask-recent-2[aria-selected=true]');
      await page.keyboard.press('Enter');
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-q:text-is("Who is Marek Novak?")');
      assert(hashOf(page) === '#/ask/ask-51bd', hashOf(page));
      assert(await count(page, 'ask_start') === 0, 'opening a Recent thread asked');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q3: ⌘K everywhere, and where it does nothing

  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, ask: 'idle' });
    await check('ask Q3: ⌘K focuses the field on every page; the rail opens #/ask; nothing in the terminal dock, under a dialog or the setup sheet', async () => {
      const pages = [...NAV.map(([id]) => [id]), ['settings', 'layout'], ['ask', null]];
      for (const [id, tab] of pages) {
        await page.evaluate(([id, tab]) => window.__workspace.route(id, tab), [id, tab]);
        await settled(page);
        await page.keyboard.press('Meta+KeyK');
        await page.waitForFunction(() => document.activeElement?.id === 'ask-input', null, { timeout: 2000 }).catch(() => {});
        assert(await page.evaluate(() => document.activeElement?.id) === 'ask-input', `⌘K on ${id}: focus on ${await page.evaluate(() => document.activeElement?.id || document.activeElement?.tagName)}`);
        await page.keyboard.press('Escape');
      }
      // The menu as a rail: ⌘K opens the Ask page with its box focused.
      await page.evaluate(() => window.__workspace.route('today'));
      await page.keyboard.press('Meta+Backslash');
      await page.waitForSelector('.ws-sidebar.ws-sidebar-rail');
      await page.keyboard.press('Meta+KeyK');
      await page.waitForFunction(() => document.activeElement?.id === 'ask-follow-up');
      assert(hashOf(page) === '#/ask', `rail: ${hashOf(page)}`);
      await page.keyboard.press('Meta+Backslash');
      await page.waitForSelector('.ws-sidebar:not(.ws-sidebar-rail)');
      await page.evaluate(() => window.__workspace.route('today'));
      await settled(page);
      const still = async (what, focusIn) => {
        const before = { hash: hashOf(page), focus: await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 80)) };
        await page.keyboard.press('Meta+KeyK');
        await page.waitForTimeout(250);
        const after = { hash: hashOf(page), focus: await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 80)), inside: await page.evaluate(sel => !!document.activeElement?.closest(sel), focusIn) };
        assert(after.hash === before.hash && after.focus === before.focus && after.inside, `⌘K ${what}: ${JSON.stringify({ before, after })}`);
      };
      // The terminal dock keeps its own ⌘K (it clears the terminal there).
      await page.evaluate(() => { const t = document.querySelector('.ws-term'); t.hidden = false; t.querySelector('.ws-term-grip').focus(); });
      await still('in the terminal dock', '.ws-term');
      await page.evaluate(() => { document.querySelector('.ws-term').hidden = true; });
      // A dialog open: the first-use chooser.
      await page.evaluate(() => { window.__workspace.ensureClaudeChoice(); });
      await page.waitForSelector('.ws-modal[open] [data-action="ai-choose"]');
      await page.waitForTimeout(250);
      await still('under a dialog', '.ws-modal[open]');
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      // The setup sheet open.
      await page.evaluate(() => window.__workspace.codemie.handle('cm-setup-open', { dataset: {} }));
      await page.waitForSelector('#cm-sheet-host .cm-sheet-panel');
      await page.waitForTimeout(300);
      await still('with the setup sheet open', '#cm-sheet-host');
      await page.keyboard.press('Escape');
      await page.waitForSelector('#cm-sheet-host .cm-sheet', { state: 'detached' });
      assert(await count(page, 'ask_start') === 0, 'a key asked');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  // With "Ask in the menu" off, ⌘K does nothing.
  {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, hash: '#/calendar', ask: 'idle', features: false });
    await check('ask Q3: with Ask off, ⌘K does nothing: no field, no Ask page, focus and hash stay, the key is not prevented', async () => {
      assert(await page.locator('.ws-ask-field').count() === 0, 'the field is drawn');
      const before = { hash: hashOf(page), focus: await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 80)) };
      await page.keyboard.press('Meta+KeyK');
      await page.waitForTimeout(250);
      assert(hashOf(page) === before.hash && before.hash === '#/calendar', hashOf(page));
      assert(await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 80)) === before.focus, 'focus moved');
      assert(await page.evaluate(() => !document.getElementById('ask-input') && !document.getElementById('ask-follow-up')), 'a box appeared');
      assert(await keyPrevented(page, { code: 'KeyK', key: 'k' }) === false, '⌘K was prevented');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q4: a question, the job's answer, a follow-up

  for (const theme of ['dark', 'light']) {
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, now: FIXED_NOW, hash: '#/inbox', ask: 'idle' });
    await check(`ask Q4 (${theme}): Enter sends one ask_start and opens the thread answering; the job answers with cites and actions; a follow-up sends one more`, async () => {
      await page.click('.ws-inbox-row[data-id="m-reply-1"]');
      await settled(page);
      await page.keyboard.press('Meta+KeyK');
      await page.keyboard.type('What did I promise Priya?');
      await page.keyboard.press('Enter');
      await page.waitForFunction(() => /^#\/ask\/ask-/.test(location.hash));
      const threadId = decodeURIComponent(hashOf(page).slice('#/ask/'.length));
      const starts = await calls(page, 'ask_start');
      assert(starts.length === 1, `${starts.length} ask_start`);
      assert(starts[0].question === 'What did I promise Priya?' && starts[0].about?.kind === 'message' && starts[0].about.recordId === 'm-reply-1' && !('threadId' in starts[0]), JSON.stringify(starts[0]));
      await page.waitForSelector('[data-ask-run]');
      const answering = squash(await text(page, '[data-ask-tick]'));
      assert(/^Answering with Claude Code · \d+ s$/.test(answering), `answering: ${answering}`);
      assert(await page.getAttribute('#ask-input', 'placeholder') === 'Answering…', 'the field does not say Answering');
      assert(await page.locator('#ask-follow-up').isDisabled() && squash(await text(page, '#ask-box-why')) === BUSY, 'the box asks while answering');
      await shot(page, `ask-answering-${theme}`);
      await finishJob(page, threadId, jobAnswer());
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-actions');
      await page.waitForFunction(() => document.getElementById('ws-live')?.textContent === 'Answer ready');
      const chips = await page.locator('[data-ask-turn="turn-1"] button.ws-ask-cite').count();
      const actions = await page.locator('[data-ask-turn="turn-1"] .ws-ask-actions button').count();
      assert(chips === 5 && actions === 3, `chips ${chips}, actions ${actions}`);
      assert(squash(await text(page, '[data-ask-turn="turn-1"] .ws-ask-about')) === 'About: Priya Natarajan · mail · Wed 18 Nov', 'the turn lost its About');
      await shot(page, `ask-answered-${theme}`);
      // A follow-up: one ask_start {threadId, question}, no About.
      await page.fill('#ask-follow-up', 'And Jordan Lee?');
      await page.keyboard.press('Enter');
      await waitCount(page, 'ask_start', 2);
      const follow = (await calls(page, 'ask_start')).at(-1);
      assert(follow.threadId === threadId && follow.question === 'And Jordan Lee?' && !('about' in follow), JSON.stringify(follow));
      await page.waitForSelector('[data-ask-turn="turn-2"] [data-ask-run]');
      assert(await page.inputValue('#ask-follow-up') === '', 'the box kept the follow-up');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q5: every state

  for (const theme of ['dark', 'light']) {
    // Answering: Stop and ⌘. each send one job_cancel {id}.
    {
      const withJob = s => { s.jobs.push(structuredClone(RUNNING_JOB)); };
      const { page, context, errors } = await open({ theme, width: 1440, height: 900, ask: 'running', patch: withJob });
      await check(`ask Q5 (${theme}): running — Stop and ⌘. each send one job_cancel; the turn reads Stopped.`, async () => {
        const running = threadEndingWith({ state: 'running', jobId: 'job-9' });
        await showThread(page, running);
        await page.waitForSelector('.ws-ask-stop[aria-keyshortcuts="Meta+Period"]');
        assert(/^Answering with Claude Code · \d+ s$/.test(squash(await text(page, '[data-ask-tick]'))), 'no Answering line');
        await shot(page, `ask-states-${theme}-running`);
        await page.click('.ws-ask-stop');
        await waitCount(page, 'job_cancel', 1);
        await page.waitForSelector('[data-ask-turn="turn-2"] .ws-ask-stopped:text-is("Stopped.")');
        // Running again (native had settled it): ⌘. stops it.
        await page.evaluate(({ thread, ask, job }) => {
          window.__askThreads[thread.id] = thread;
          window.__askSet(ask, [job]);
        }, { thread: running, ask: asking('running'), job: RUNNING_JOB });
        await page.waitForSelector('.ws-ask-stop');
        await page.keyboard.press('Meta+Period');
        await waitCount(page, 'job_cancel', 2);
        const cancels = await calls(page, 'job_cancel');
        assert(cancels.every(c => c.id === 'job-9' && Object.keys(c).join() === 'id'), JSON.stringify(cancels));
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
    // Stopped: Ask again sends one ask_start; then `needs_choice` opens the chooser and choosing (its "Choose" button; the spec mockup says "Use it") asks again.
    {
      const { page, context, errors } = await open({ theme, width: 1440, height: 900, ask: 'stoppedLast' });
      await check(`ask Q5 (${theme}): stoppedLast — Ask again sends one ask_start; needs_choice opens the chooser and choosing asks again`, async () => {
        await showThread(page, threadEndingWith({ state: 'stopped' }));
        assert(squash(await text(page, '[data-ask-turn="turn-2"] .ws-ask-acts')) === 'Stopped. Ask again', 'Stopped. Ask again');
        await page.click('[data-ask-turn="turn-2"] [data-action="ask-again"]');
        await waitCount(page, 'ask_start', 1);
        const again = (await calls(page, 'ask_start'))[0];
        assert(again.threadId === 'ask-7f2c' && again.question === 'And Jordan Lee?', JSON.stringify(again));
        await page.waitForSelector('[data-ask-turn="turn-3"] [data-ask-run]');
        // No profile chosen: the existing first-use chooser, then the same question again.
        await showThread(page, threadEndingWith({ state: 'stopped' }));
        await page.evaluate(s => window.__askSet(s), asking('stoppedLast'));
        await page.waitForSelector('[data-ask-turn="turn-2"] [data-action="ask-again"]');
        await page.evaluate(() => { window.__askRefuse = { op: 'ask_start', code: 'needs_choice', message: 'Choose which AI writes for you.' }; });
        await page.click('[data-ask-turn="turn-2"] [data-action="ask-again"]');
        await page.waitForSelector('.ws-modal[open] [data-action="ai-choose"]');
        assert(squash(await text(page, '.ws-modal[open] .ws-modal-header h2')) === 'Choose which AI writes for you', 'chooser title');
        await page.waitForTimeout(250);
        await shot(page, `ask-states-${theme}-chooser`);
        await page.click('.ws-modal[open] [data-action="ai-choose"][data-profile="claude"]');
        await page.click('.ws-modal[open] .ws-modal-footer button[type=submit]');
        await waitCount(page, 'ask_start', 3);
        await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
        assert((await calls(page, 'ai_settings_save')).length === 1, 'the choice was not saved once');
        const retried = (await calls(page, 'ask_start')).slice(1);
        assert(retried.every(d => d.threadId === 'ask-7f2c' && d.question === 'And Jordan Lee?'), JSON.stringify(retried));
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
    // Failed: Try again sends one ask_start; a profile problem offers "Check Settings › AI".
    {
      const { page, context, errors } = await open({ theme, width: 1440, height: 900, ask: 'failedLast' });
      await check(`ask Q5 (${theme}): failedLast — "Couldn’t answer", Try again sends one ask_start, Check Settings › AI for needs_login`, async () => {
        const failed = askThread().turns[1];
        await showThread(page, threadEndingWith({ state: 'failed', error: failed.error, profile: failed.profile, fellBackFrom: failed.fellBackFrom, fallbackReason: failed.fallbackReason }));
        assert(squash(await text(page, '[data-ask-turn="turn-2"] .ws-ask-failed')) === '✕ Couldn’t answer: CodeMie is not signed in.', 'the failed line');
        assert(squash(await text(page, '[data-ask-turn="turn-2"] .ws-ask-fallback')) === 'Ran on CodeMie · prod because Claude Code wasn’t signed in.', 'the fallback line');
        assert(await page.locator('[data-ask-turn="turn-2"] [data-action="ask-settings"]:text-is("Check Settings › AI")').count() === 1, 'no Check Settings › AI');
        await shot(page, `ask-states-${theme}`);
        await page.click('[data-ask-turn="turn-2"] [data-action="ask-retry"]');
        await waitCount(page, 'ask_start', 1);
        assert(JSON.stringify((await calls(page, 'ask_start')).map(d => [d.threadId, d.question])) === '[["ask-7f2c","And Jordan Lee?"]]', 'Try again');
        await page.click('[data-ask-turn="turn-2"] [data-action="ask-settings"]');
        await page.waitForFunction(() => location.hash === '#/settings/ai');
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
    // Microsoft 365 not connected: its line above the answer.
    {
      const { page, context, errors } = await open({ theme, width: 1440, height: 900, ask: 'idle' });
      await check(`ask Q5 (${theme}): an answer made without Microsoft 365 says so above it`, async () => {
        const t = doneThread();
        t.turns[1].searched = `${t.turns[1].searched} · Microsoft 365 isn't connected`;
        await showThread(page, t);
        assert(squash(await text(page, '[data-ask-turn="turn-2"] .ws-ask-note')) === NOT_CONNECTED, 'the Microsoft line');
        assert(await page.locator('[data-ask-turn="turn-1"] .ws-ask-note').count() === 0, 'the line on a turn that had Microsoft');
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
  }

  // ---------------------------------------------------------------- Q6: actions run only on a click

  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, now: FIXED_NOW, ask: 'idle' });
    await check('ask Q6: Add as task fills the bar and saves nothing; a cite chip and Open go to the record with "← Back to Ask"; Draft a reply sends one ai_draft with the hint; nothing sent', async () => {
      await showThread(page, doneThread());
      const before = await page.evaluate(() => window.__bridgeCalls.length);
      await page.click('[data-ask-turn="turn-1"] [data-action="ask-task"]');
      await page.waitForSelector('.ws-capture');
      const bar = await page.evaluate(() => ({
        text: document.getElementById('capture-input')?.value,
        due: document.querySelector('[data-capture-due]')?.textContent.replace('×', '').trim(),
        source: document.querySelector('[data-capture-source]')?.textContent.replace('×', '').trim(),
      }));
      assert(bar.text === 'Send Priya the Atlas budget' && bar.due === 'Due Fri 27 Nov' && bar.source === 'From: Review: Q4 workspace roadmap', JSON.stringify(bar));
      await shot(page, 'ask-action-add-task');
      await page.keyboard.press('Escape');
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-capture', { state: 'detached' });
      assert(await count(page, 'task_save') === 0, 'Add as task saved');
      // Priya's chip: her mail selected, and the way back.
      await page.click('[data-ask-turn="turn-1"] [data-action="ask-cite"][data-ask-cite="a1"]');
      await page.waitForSelector('.ws-inbox-row.ws-selected[data-id="m-reply-1"]');
      assert(hashOf(page) === '#/inbox', hashOf(page));
      await page.click('.ws-toast .ws-toast-action:text-is("← Back to Ask")');
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-actions');
      assert(hashOf(page) === '#/ask/ask-7f2c', hashOf(page));
      // Open: as the event's chip goes, the event open on its day.
      await page.click('[data-ask-turn="turn-1"] [data-action="ask-go"]');
      await page.waitForSelector('dialog.ws-event-modal[open][data-event-id="ev-standup"]');
      assert(hashOf(page).startsWith('#/calendar'), hashOf(page));
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => !document.querySelector('dialog.ws-event-modal[open]'));
      await page.click('.ws-toast .ws-toast-action:text-is("← Back to Ask")');
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-actions');
      // ✦ Draft a reply: Jordan's chat open, one ai_draft whose instructions hold the hint.
      await page.click('[data-ask-turn="turn-1"] [data-action="ask-reply"]');
      await page.waitForFunction(() => window.__bridgeCalls.some(([op]) => op === 'ai_draft'));
      const drafts = await calls(page, 'ai_draft');
      assert(drafts.length === 1 && drafts[0].sourceId === 'c-reply-1' && drafts[0].instructions.includes('Say the deck comes Thursday.'), JSON.stringify(drafts));
      await page.waitForTimeout(300);
      const after = await page.evaluate(n => window.__bridgeCalls.slice(n).map(([op]) => op), before);
      assert(!after.some(op => /send|action_prepare|action_confirm|task_save|note_append|ask_start|ask_delete/.test(op)), `sent: ${after.join(',')}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q7: history, Delete and Clear history (Compact's "Chats" menu)

  {
    const more = s => {
      const day = 86_400;
      const at = Math.floor(FIXED_NOW / 1000);
      s.ask.threads.push({ id: 'ask-week', title: 'What’s due this week?', updatedAt: at - 3 * day, turns: 1, last: 'done' }, { id: 'ask-old', title: 'Who’s waiting on me?', updatedAt: at - 20 * day, turns: 1, last: 'done' });
    };
    const { page, context, errors } = await open({ theme: 'light', width: 1000, height: 900, now: FIXED_NOW, ask: 'idle', patch: more, settings: { view: 'compact' } });
    await check('ask Q7: the Chats menu groups the threads by day and marks the open one; ⋯ Delete sends one ask_delete; Clear history asks first, Return cancels, then one ask_delete {all:true}', async () => {
      await showThread(page, doneThread());
      const menu = '.ws-ask-hmenu';
      // The Chats menu open with Clear history on screen (a redraw after Delete may close it).
      const openMenu = async () => {
        for (let i = 0; i < 4 && !(await page.locator(`${menu} [data-action="ask-clear"]`).isVisible()); i++) {
          await settled(page);
          if (!(await page.locator(`${menu}[open]`).count())) await page.click(`${menu} summary`);
          await page.waitForTimeout(150);
        }
      };
      await page.click(`${menu} summary`);
      await page.waitForSelector(`${menu}[open] .ws-menu-panel .ws-ask-hrow`);
      const groups = await page.locator(`${menu} .ws-ask-hgroup`).allTextContents();
      assert(groups.join('|') === 'Today|Yesterday|This week|Earlier', `groups: ${groups.join('|')}`);
      assert(await page.getAttribute(`${menu} .ws-ask-hrow[aria-current=page]`, 'data-ask-thread') === 'ask-7f2c', 'the open thread is not marked');
      await shot(page, 'ask-history-compact-light-1000');
      // A thread's ⋯ inside History ▾: Esc closes the ⋯ first and leaves the Chats menu open; Esc again closes it.
      await page.click(`${menu} [data-menu="ask-thread-ask-week"] summary`);
      await page.waitForSelector(`${menu}[open] [data-menu="ask-thread-ask-week"][open]`);
      await page.keyboard.press('Escape');
      await page.waitForSelector(`${menu} [data-menu="ask-thread-ask-week"]:not([open])`);
      assert(await page.locator(`${menu}[open]`).count() === 1, 'Esc on the ⋯ closed the Chats menu too');
      await page.keyboard.press('Escape');
      await page.waitForSelector(`${menu}:not([open])`);
      await page.click(`${menu} summary`);
      await page.waitForSelector(`${menu}[open] .ws-menu-panel .ws-ask-hrow`);
      await page.click(`${menu} [data-menu="ask-thread-ask-old"] summary`);
      await page.click(`${menu} [data-action="ask-delete"][data-ask-thread="ask-old"]`);
      await page.waitForSelector('[data-ask-thread="ask-old"]', { state: 'detached' });
      assert(JSON.stringify(await calls(page, 'ask_delete')) === '[{"threadId":"ask-old"}]', 'one ask_delete {threadId}');
      assert(await page.locator('dialog.ws-modal').count() === 0, 'Delete asked first');
      await openMenu();
      await page.click(`${menu} [data-action="ask-clear"]`);
      await page.waitForSelector('dialog.ws-modal h2:text-is("Clear Ask history?")');
      assert(await page.evaluate(() => document.activeElement?.textContent) === 'Cancel', 'Cancel is not focused');
      await page.waitForTimeout(600);
      await page.keyboard.press('Enter');
      await page.waitForSelector('dialog.ws-modal', { state: 'detached' });
      assert(await count(page, 'ask_delete') === 1, 'Return cleared the history');
      await openMenu();
      await page.click(`${menu} [data-action="ask-clear"]`);
      await page.waitForSelector('dialog.ws-modal');
      await page.waitForTimeout(600);
      await page.click('dialog.ws-modal button[type=submit]:text-is("Clear history")');
      await page.waitForFunction(() => location.hash === '#/ask');
      assert(JSON.stringify((await calls(page, 'ask_delete')).at(-1)) === '{"all":true}', 'no ask_delete {all:true}');
      await page.waitForSelector('.ws-ask-empty-line');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q8: quick capture

  for (const theme of ['dark', 'light']) {
    for (const view of ['default', 'compact']) {
      const { page, context, errors } = await open({ theme, width: 1000, height: 800, now: FIXED_NOW, hash: '#/inbox', settings: viewSettings(view) });
      await check(`ask Q8 (${theme} ${view} 1000): ⌘N opens the bar with the selected mail as its source and the read date`, async () => {
        await page.click('.ws-inbox-row[data-id="m-reply-1"]');
        await settled(page);
        await page.keyboard.press('Meta+KeyN');
        await page.waitForSelector('.ws-capture');
        await page.keyboard.type('send the deck by fri');
        await page.waitForSelector('[data-capture-due="2026-11-27"]:not([data-stale] *)');
        const line = squash((await text(page, '#capture-line')).replace(/×/g, ' '));
        assert(line === 'Task in Connect · Due Fri 27 Nov · From: Review: Q4 workspace roadmap', `line: ${line}`);
        await noOverflow(page, assert, `${theme} ${view} capture`);
        const clipped = (await noClip(page)).filter(c => /capture/.test(c));
        assert(clipped.length === 0, `clipped: ${clipped.join(' | ')}`);
        await shot(page, `capture-${theme}-${view}`);
        assert(await count(page, 'task_save') === 0, 'typing saved');
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
  }
  // Every when-cases.json capture text shows its date line, or none.
  {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, now: FIXED_NOW, hash: '#/today' });
    await check('ask Q8: every when-cases.json capture text shows its date line (or none)', async () => {
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('.ws-capture');
      const seen = new Set();
      const wrong = [];
      for (const c of WHEN_CASES.filter(x => x.kind === 'parse')) {
        if (seen.has(c.input)) continue;
        seen.add(c.input);
        await page.fill('#capture-input', c.input);
        const due = c.expected.due;
        const ok = await page.waitForFunction(due => {
          const chip = document.querySelector('[data-capture-due]');
          return due ? chip?.dataset.captureDue === due && !chip.closest('[data-stale]') : !chip;
        }, due, { timeout: 2000 }).then(() => true, () => false);
        const shown = squash((await page.locator('[data-capture-due]').first().innerText().catch(() => '')).replace(/×/g, ''));
        if (!ok || (due ? shown !== dueLabel(due) : shown !== '')) wrong.push(`${c.name}: "${c.input}" → ${shown || 'none'} (want ${due ? dueLabel(due) : 'none'})`);
      }
      assert(wrong.length === 0, wrong.join(' | '));
      assert(await count(page, 'task_save') === 0, 'a parse saved');
      assert(errors.length === 0, errors.join(' | '));
    });
    await check('ask Q8: × keeps the words and Add sends due: null; Undo sends one task_delete', async () => {
      await page.fill('#capture-input', 'send the deck by fri');
      await page.waitForSelector('[data-capture-due="2026-11-27"]:not([data-stale] *)');
      await page.click('[data-action="capture-due-drop"]');
      await page.waitForSelector('[data-capture-due]', { state: 'detached' });
      assert(await page.inputValue('#capture-input') === 'send the deck by fri', 'the words went');
      await page.click('[data-action="capture-add"]');
      await waitCount(page, 'task_save', 1);
      const saved = (await calls(page, 'task_save'))[0];
      assert(saved.text === 'send the deck by fri' && saved.due === null && saved.status === 'todo' && !('sourceId' in saved), JSON.stringify(saved));
      await page.waitForSelector('.ws-capture', { state: 'detached' });
      await page.locator('.ws-toast:has-text("Added to") .ws-toast-action:text-is("Undo")').last().click();
      await waitCount(page, 'task_delete', 1);
      assert(errors.length === 0, errors.join(' | '));
    });
    await check('ask Q8: Note saves the Notes widget’s typed text first, then sends one note_append', async () => {
      await page.click('#today-note');
      await page.keyboard.press('End');
      await page.keyboard.type(' Pending words.');
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('.ws-capture');
      await page.click('[data-capture-mode="note"]');
      await page.fill('#capture-input', 'Ask Marek about the Q1 headcount');
      await page.keyboard.press('Enter');
      await waitCount(page, 'note_append', 1);
      // The mock's note_append adds its line to the stored note: had the typed words been saved
      // after it (or not at all), the stored note would lack them or the line.
      await page.waitForTimeout(1200);
      const stored = await page.evaluate(() => window.__workspace.store.get().snapshot.records.find(r => r.kind === 'note')?.data.text || '');
      assert(stored.includes('Pending words.') && stored.trimEnd().endsWith('- Ask Marek about the Q1 headcount'), `stored note: ${JSON.stringify(stored)}`);
      assert(JSON.stringify(await calls(page, 'note_append')) === '[{"text":"Ask Marek about the Q1 headcount"}]', JSON.stringify(await calls(page, 'note_append')));
      await page.waitForFunction(() => { const v = document.getElementById('today-note')?.value || ''; return v.includes('Pending words.') && v.includes('- Ask Marek about the Q1 headcount'); });
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  // The recovery page wins over an open capture bar: the bar goes, plugin frames are not left
  // inert, and the recovery buttons take clicks.
  {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, now: FIXED_NOW, hash: '#/today' });
    await check('ask Q8: the recovery page removes an open capture bar and plugin frames come back from inert', async () => {
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('#ws-capture-host .ws-capture');
      // Nothing typed: no capture_parse answer redraws the bar after the storage call fails.
      await page.evaluate(() => { window.__storageFail = true; window.dispatchEvent(new Event('focus')); });
      await page.waitForSelector('.ws-recovery-card');
      await page.waitForTimeout(400);
      assert(await page.locator('#ws-capture-host').count() === 0, 'the capture bar stays over the recovery page');
      assert(await page.evaluate(() => document.querySelector('.ws-plugin-layer')?.inert !== true), 'plugin frames stay inert');
      const hit = await page.evaluate(() => {
        const b = document.querySelector('[data-action="recovery-retry"]').getBoundingClientRect();
        return document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2)?.closest('[data-action="recovery-retry"]') != null;
      });
      assert(hit, 'something covers the recovery buttons');
      // ⌘N does not bring the bar back over the recovery page.
      await page.keyboard.press('Meta+KeyN');
      await page.waitForTimeout(300);
      assert(await page.locator('#ws-capture-host').count() === 0, '⌘N opened the bar over the recovery page');
      assert(await count(page, 'task_save') === 0, 'something was saved');
      await shot(page, 'ask-q8-recovery-over-capture');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  // A selected message as the source; ⌘↩ adds and stays without sending the touched reply (Compact).
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, now: FIXED_NOW, hash: '#/inbox', enable: ['mail_send'], settings: { view: 'compact' } });
    await check('ask Q8 (compact): Add sends one task_save with sourceId, sourceRevision, quote and status todo; ⌘↩ adds and stays, the touched reply never sent', async () => {
      await page.click('.ws-inbox-row[data-id="m-reply-1"]');
      await page.waitForSelector('.ws-crow-body[data-message-id="m-reply-1"] #reply-body');
      await page.click('#reply-body');
      await page.keyboard.type('Thanks, on it.');
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('[data-capture-source="message"]');
      await page.keyboard.type('Book the review room');
      await page.waitForTimeout(250);
      await page.keyboard.press('Meta+Enter');
      await waitCount(page, 'task_save', 1);
      await page.waitForTimeout(300);
      const record = await page.evaluate(() => window.__workspace.store.get().snapshot.records.find(r => r.id === 'm-reply-1'));
      const saved = (await calls(page, 'task_save'))[0];
      assert(saved.text === 'Book the review room' && saved.due === null && saved.status === 'todo' && saved.sourceId === 'm-reply-1' && saved.sourceRevision === record.revision && saved.quote === record.data.text.slice(0, 2000), JSON.stringify(saved));
      assert(await page.locator('.ws-capture').count() === 1 && await page.inputValue('#capture-input') === '', 'the bar did not stay open and empty');
      const sent = await page.evaluate(() => window.__bridgeCalls.map(([op]) => op).filter(op => /send|action_prepare|action_confirm/.test(op)));
      assert(sent.length === 0, `sent: ${sent.join(',')}`);
      assert(await page.inputValue('#reply-body') === 'Thanks, on it.', 'the reply lost its words');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q9: Settings

  {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, hash: '#/settings/ai', ai: 'all' });
    await check('ask Q9: Settings › AI shows the Ask group and row; Settings › Layout’s "Ask in the menu" sends one settings_update; the shortcut list holds ⌘K, ⌘N and ⌘.', async () => {
      await page.waitForSelector('[data-ai-route-row="ask"]');
      assert(await page.locator('th[scope=rowgroup]:text-is("Ask")').count() === 1, 'no Ask group');
      assert(/Questions you type in ⌘K\./.test(await text(page, '[data-ai-route-row="ask"]')), 'Ask row hint');
      await page.evaluate(() => window.__workspace.route('settings', 'layout'));
      await page.waitForSelector('[data-setting="askInMenu"]');
      const rows = await page.evaluate(() => [...document.querySelectorAll('.ws-setting-row')].filter(r => r.querySelector('kbd.ws-kbd')).map(r => `${r.querySelector('kbd').textContent} — ${r.querySelector('strong').textContent}`));
      for (const line of ['⌘K — Ask', '⌘N — Quick capture', '⌘. — Stop an answer']) assert(rows.includes(line), `no "${line}" in ${rows.join(' | ')}`);
      assert(await page.locator('[data-setting="askInMenu"]').isChecked() && await page.locator('[data-setting="captureEnabled"]').isChecked(), 'the switches are not on');
      await page.click('.ws-switch:has([data-setting="askInMenu"])');
      await page.waitForFunction(() => window.__bridgeCalls.some(([op, d]) => op === 'settings_update' && 'askInMenu' in d));
      const updates = (await calls(page, 'settings_update')).filter(d => 'askInMenu' in d);
      assert(JSON.stringify(updates) === '[{"askInMenu":false}]', JSON.stringify(updates));
      await page.waitForSelector('.ws-ask-field', { state: 'detached' });
      await shot(page, 'ask-settings-layout-light');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q10: Default/Compact parity

  {
    const normalize = html => html.replace(/\s(id|aria-controls|aria-describedby|aria-labelledby|aria-activedescendant|for)="[^"]*"/g, '');
    const capture = async view => {
      const { page, context } = await open({ theme: 'dark', width: 1440, height: 900, now: FIXED_NOW, ask: 'idle', settings: viewSettings(view) });
      await showThread(page, doneThread());
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-actions');
      const turn = await page.locator('article[data-ask-turn="turn-1"]').evaluate(el => el.outerHTML);
      const field = await page.locator('.ws-ask-field').evaluate(el => el.outerHTML);
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('.ws-capture');
      await page.keyboard.type('send the deck by fri');
      await page.waitForSelector('[data-capture-due="2026-11-27"]:not([data-stale] *)');
      const bar = await page.locator('.ws-capture').evaluate(el => el.outerHTML);
      return { context, turn: normalize(turn), field: normalize(field), bar: normalize(bar) };
    };
    // Taken before `check` (which looks at the page opened last); a failure is reported there.
    let def = null;
    let compact = null;
    let failed = null;
    try {
      def = await capture('default');
      await def.context.close().catch(() => {});
      compact = await capture('compact');
    } catch (err) {
      failed = err;
    }
    await check('ask Q10: the turn block, the field and the capture bar draw the same markup in Default and Compact (ids stripped)', async () => {
      if (failed) throw failed;
      for (const part of ['turn', 'field', 'bar']) assert(def[part] === compact[part], `${part} differs:\n${def[part]}\n${compact[part]}`);
    });
    await compact?.context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q11: nothing from rendering

  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, now: FIXED_NOW, ask: 'idle', voice: 'ready', tasks: true, meetings: true, automations: 'habits' });
    await check('ask Q11: opening every page and the Ask page sends no ask_start, ask_delete, task_save, note_append or ai_draft; localStorage keeps no question or answer', async () => {
      for (const [id] of NAV) {
        await page.evaluate(id => window.__workspace.route(id), id);
        await settled(page);
      }
      for (const tab of ['ai', 'layout']) {
        await page.evaluate(tab => window.__workspace.route('settings', tab), tab);
        await settled(page);
      }
      await page.evaluate(() => window.__workspace.route('ask'));
      await settled(page);
      await showThread(page, doneThread());
      await settled(page);
      // Words typed and left unasked are not kept either.
      await page.fill('#ask-follow-up', `${SENTINEL} follow-up`);
      await page.keyboard.press('Meta+KeyK');
      await page.keyboard.type(`${SENTINEL} question`);
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('.ws-capture');
      await page.keyboard.type(`${SENTINEL} task`);
      await page.waitForTimeout(300);
      await page.keyboard.press('Escape');
      await page.keyboard.press('Escape');
      const written = await page.evaluate(ops => window.__bridgeCalls.filter(([op]) => ops.includes(op)).map(([op]) => op), WRITES);
      assert(written.length === 0, `rendering sent: ${written.join(',')}`);
      const stored = await page.evaluate(() => Object.keys(localStorage).map(k => `${k}=${localStorage.getItem(k)}`).join('\n'));
      for (const words of [SENTINEL, 'What did I promise Priya', 'When is the QBR', 'Atlas budget', 'And Jordan Lee?', 'Say the deck comes Thursday']) assert(!stored.includes(words), `localStorage holds "${words}"`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  // ---------------------------------------------------------------- Q12: off by default, and the switches

  const setSetting = (page, data) => page.evaluate(d => window.__workspace.store.mutate('settings_update', d), data);

  for (const view of ['default', 'compact']) {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, hash: '#/ask/ask-7f2c', ask: 'running', features: false, settings: viewSettings(view) });
    await check(`ask Q12 (${view}): by default there is no field or rail button, ⌘K ⌘. and ⌘N are not prevented, and #/ask/x opens Today`, async () => {
      await page.waitForSelector('.ws-page-today');
      assert(hashOf(page) === '#/today', `the hash: ${hashOf(page)}`);
      assert(await page.locator('.ws-ask-field, .ws-ask-rail').count() === 0, 'a field or rail button is drawn');
      for (const [what, init] of [['⌘K', { code: 'KeyK', key: 'k' }], ['⌘.', { code: 'Period', key: '.' }], ['⌘N', { code: 'KeyN', key: 'n' }]]) {
        assert(await keyPrevented(page, init) === false, `${what} was prevented`);
      }
      await page.goto(page.url().replace(/#.*$/, '#/ask/x'));
      await page.reload();
      await page.waitForSelector('.ws-page-today');
      assert(hashOf(page) === '#/today', `#/ask/x: ${hashOf(page)}`);
      assert(await page.locator('.ws-capture').count() === 0 && await count(page, 'ask_start') === 0, 'something opened or asked');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/inbox', ask: 'idle', settings: { hiddenPages: ['today'] } });
    await check('ask Q12: Ask turned off on its page with Today hidden opens the first visible page; turned on again, the threads are back with the answer that finished while it was off', async () => {
      await page.keyboard.press('Meta+KeyK');
      await page.keyboard.type('What did I promise Priya?');
      await page.keyboard.press('Enter');
      await page.waitForFunction(() => /^#\/ask\/ask-/.test(location.hash));
      const threadId = decodeURIComponent(hashOf(page).slice('#/ask/'.length));
      await page.waitForSelector('[data-ask-run]');
      await setSetting(page, { askInMenu: false });
      const first = firstVisiblePage(['today']);
      await page.waitForFunction(h => location.hash === h, `#/${first}`);
      assert(first !== 'today' && await page.locator(`.ws-page-${first}`).count() === 1, `page ${first}`);
      assert(await page.locator('.ws-ask-field, .ws-ask-rail').count() === 0, 'the field stays');
      await finishJob(page, threadId, jobAnswer());
      await setSetting(page, { askInMenu: true });
      await page.waitForSelector('.ws-ask-field');
      await page.keyboard.press('Meta+KeyK');
      await page.waitForSelector('.ws-ask-recent [role=option]');
      const recent = squash(await text(page, '.ws-ask-recent'));
      assert(recent.includes('What did I promise Priya?'), `Recent: ${recent}`);
      await page.keyboard.press('Escape');
      await page.evaluate(id => window.__workspace.route('ask', id), threadId);
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-answer');
      assert(squash(await text(page, '[data-ask-turn="turn-1"]')).includes(jobAnswer().answer.slice(0, 20)), 'the finished answer is not shown');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, now: FIXED_NOW, ask: 'idle', features: true, settings: { captureEnabled: false } });
    await check('ask Q12: with quick capture off ⌘N is not prevented, turning it on makes ⌘N open the bar, and Ask\'s Add as task opens it while it is off', async () => {
      assert(await keyPrevented(page, { code: 'KeyN', key: 'n' }) === false, '⌘N was prevented');
      await page.keyboard.press('Meta+KeyN');
      await page.waitForTimeout(250);
      assert(await page.locator('.ws-capture').count() === 0, 'the bar opened');
      await showThread(page, doneThread());
      await page.click('[data-ask-turn="turn-1"] [data-action="ask-task"]');
      await page.waitForSelector('.ws-capture');
      await page.keyboard.press('Escape');
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-capture', { state: 'detached' });
      await setSetting(page, { captureEnabled: true });
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('.ws-capture');
      await page.keyboard.type('send the deck');
      await setSetting(page, { captureEnabled: false });
      await page.waitForSelector('.ws-capture', { state: 'detached' });
      // Its words wait: the next ⌘N, once capture is on again, shows them; the one after is empty.
      await setSetting(page, { captureEnabled: true });
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('.ws-capture');
      assert(await page.inputValue('#capture-input') === 'send the deck', `kept text: "${await page.inputValue('#capture-input')}"`);
      await page.keyboard.press('Escape');
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-capture', { state: 'detached' });
      await page.keyboard.press('Meta+KeyN');
      await page.waitForSelector('.ws-capture');
      assert(await page.inputValue('#capture-input') === '', 'the text came back twice');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- Q14: answers in two chats at once (parallel-answers design)

  for (const view of ['default', 'compact']) {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, now: FIXED_NOW, hash: '#/ask', ask: 'idle', settings: viewSettings(view) });
    await check(`ask Q14 (${view}): two chats answer at once with a spinner each; ⌘. on B leaves A running; A ending while B is open shows its dot`, async () => {
      const row = id => `.ws-ask-hrow[data-ask-thread="${id}"]`;
      const ask = async question => {
        await page.waitForSelector('#ask-follow-up:not([disabled])');
        await page.fill('#ask-follow-up', question);
        await page.press('#ask-follow-up', 'Enter');
        await page.waitForFunction(q => window.__bridgeCalls.some(([o, d]) => o === 'ask_start' && d.question === q) && /^#\/ask\/ask-/.test(location.hash), question);
        await page.waitForSelector('[data-ask-run]');
        return decodeURIComponent(hashOf(page).slice('#/ask/'.length));
      };
      const a = await ask('Who is Marek Novak?');
      const jobA = await page.getAttribute('.ws-ask-stop', 'data-job');
      // "+": a new chat while A answers; its box takes a question.
      await page.click('[data-action="ask-new"]');
      await page.waitForFunction(() => location.hash === '#/ask');
      assert(!(await page.locator('#ask-follow-up').isDisabled()), 'the new chat\'s box is disabled while A answers');
      assert(await page.locator('.ws-ask-stop').count() === 0, 'Stop on a chat that is not answering');
      const b = await ask('When is the QBR?');
      const jobB = await page.getAttribute('.ws-ask-stop', 'data-job');
      assert(a !== b && jobA && jobB && jobA !== jobB, JSON.stringify({ a, b, jobA, jobB }));
      // Each chat shows its own state; the spinner is on both rows.
      await page.waitForSelector(`${row(a)} .ws-spinner.ws-ask-hmark`, { state: 'attached' });
      await page.waitForSelector(`${row(b)} .ws-spinner.ws-ask-hmark`, { state: 'attached' });
      assert(squash(await page.locator(`${row(a)} .ws-sr`).textContent()) === 'Answering', 'A\'s row does not say Answering');
      assert(await page.locator('#ask-follow-up').isDisabled() && squash(await text(page, '#ask-box-why')) === BUSY, 'B\'s box asks while B answers');
      if (view === 'default') await shot(page, 'ask-parallel-two-answering');
      // ⌘. in the menu's field, or off the Ask page, stops nothing.
      const noCancel = async where => {
        await page.waitForTimeout(250);
        assert(await count(page, 'job_cancel') === 0, `⌘. ${where} sent job_cancel`);
      };
      await page.focus('#ask-input');
      await page.keyboard.press('Meta+Period');
      await noCancel('in the menu field');
      await page.keyboard.press('Escape');
      await page.evaluate(() => window.__workspace.route('today'));
      await page.waitForSelector('.ws-today-page');
      await page.keyboard.press('Meta+Period');
      await noCancel('on Today');
      await page.evaluate(id => window.__workspace.route('ask', id), b);
      await page.waitForSelector(`.ws-ask-stop[data-job="${jobB}"]`);
      // ⌘. on B stops B only.
      await page.keyboard.press('Meta+Period');
      await waitCount(page, 'job_cancel', 1);
      const cancels = await calls(page, 'job_cancel');
      assert(cancels.length === 1 && cancels[0].id === jobB, JSON.stringify(cancels));
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-stopped');
      assert(await page.locator(`${row(a)} .ws-spinner`).count() === 1, 'A stopped answering');
      assert(await page.locator(`${row(b)} .ws-ask-hmark`).count() === 0, 'B\'s row still marked after Stop');
      // A ends while B is open: A's row shows the dot "New answer".
      await finishJob(page, a, jobAnswer());
      await page.waitForSelector(`${row(a)} .ws-ask-hdot`, { state: 'attached' });
      assert(squash(await page.locator(`${row(a)} .ws-sr`).textContent()) === 'New answer', 'A\'s dot does not say New answer');
      assert(await page.locator(`${row(a)} .ws-spinner`).count() === 0, 'A still spins');
      if (view === 'default') await shot(page, 'ask-parallel-new-answer');
      // Opening A clears its dot.
      await page.evaluate(id => window.__workspace.route('ask', id), a);
      await page.waitForSelector('[data-ask-turn="turn-1"] .ws-ask-answer');
      await page.waitForFunction(sel => !document.querySelector(`${sel} .ws-ask-hdot`), row(a));
      assert((await calls(page, 'job_cancel')).every(c => c.id !== jobA), 'A was cancelled');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  await runWithAskChecks({ open, check, assert, shot, settled, calls });
  await runWithAskPanelChecks({ open, check, assert, shot, settled });
}

/** Q15 (2026-12-03-run-with-picker): the Ask page box's "Run with", in both views. Closed it reads
 *  the Ask route; opening it keeps the question; This time goes with one question and never saves
 *  Settings › AI; a refused model shows under the control; All Ask answers saves only routes.ask
 *  (Settings › AI then shows it) and asks without run; the menu's field never sends run. Each
 *  answer is stopped before the next, so no chat is busy. */
async function runWithAskChecks({ open, check, assert, shot, settled, calls }) {
  const RUN = '[data-run-with-field="ask-run"]';
  const pickRun = async (page, profile, model) => {
    if (!(await page.locator(`${RUN} .ws-run-with-panel`).count())) await page.click(`${RUN} [data-action="run-with-toggle"]`);
    await page.selectOption(`${RUN} select[data-field="profile"]`, profile);
    if (model !== undefined) await page.selectOption(`${RUN} select[data-field="model"]`, model);
  };
  /** Asks from the page box and stops the answer; the `ask_start` it sent. */
  const askNow = async (page, question, { stop = true, running = null } = {}) => {
    const n = await count(page, 'ask_start');
    await page.fill('#ask-follow-up', question);
    await page.click('[data-action="ask-follow-up"]');
    await page.waitForFunction(k => window.__bridgeCalls.filter(([o]) => o === 'ask_start').length > k, n);
    const sent = (await calls(page, 'ask_start')).at(-1);
    if (stop) {
      await page.waitForSelector('[data-action="ask-stop"]');
      if (running) await running();
      await page.click('[data-action="ask-stop"]');
      await page.waitForSelector('[data-action="ask-stop"]', { state: 'detached' });
      await page.click('[data-action="ask-new"]');
      await settled(page);
    }
    return sent;
  };
  for (const [view, theme] of [['compact', 'dark'], ['default', 'light']]) {
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/ask', ask: 'idle', settings: viewSettings(view) });
    await check(`ask Q15 (${view}): the Ask box’s Run with: This time once, a refusal inline, All Ask answers saved, the menu field with no run`, async () => {
      await page.waitForSelector(RUN);
      const label = squash(await text(page, `${RUN} [data-action="run-with-toggle"]`));
      assert(label === 'Run with Claude Code', `closed label: ${label}`);
      assert(await page.locator(`form.ws-ask-page-box ${RUN} .ws-run-with-dot[aria-label="Working"][title="Working"]`).count() === 1, 'the chip sits inside the box, status a dot');
      assert(await page.locator(`${RUN} .ws-badge`).count() === 0, 'no pill while it works');
      const at = await page.evaluate(sel => { const r = document.querySelector(sel).getBoundingClientRect(), b = document.querySelector('[data-action="ask-follow-up"]').getBoundingClientRect(); return [r.right <= b.left + 1, Math.abs((r.top + r.bottom) / 2 - (b.top + b.bottom) / 2) < 14]; }, RUN);
      assert(at[0] && at[1], `the chip is left of Ask, on its line: ${at}`);
      await page.fill('#ask-follow-up', 'When is the QBR?');
      await pickRun(page, 'codemie:prod', 'claude-haiku-4-5');
      assert(await page.inputValue('#ask-follow-up') === 'When is the QBR?', 'opening it keeps the question');
      await noOverflow(page, assert, 'the Ask box with Run with open');
      await shot(page, `run-with-ask-${view}`);
      // While it answers, its line says the run was chosen for this time.
      const once = await askNow(page, 'When is the QBR?', { running: () => page.waitForFunction(() => /^Answering with .* · chosen · \d+ s$/.test(document.querySelector('[data-ask-tick]')?.textContent || ''), null, { timeout: 4000 }) });
      assert(JSON.stringify(once.run) === JSON.stringify({ profile: 'codemie:prod', model: 'claude-haiku-4-5' }), JSON.stringify(once));
      assert(squash(await text(page, `${RUN} [data-action="run-with-toggle"]`)) === 'Run with Claude Code', 'the next box starts on the route');
      const next = await askNow(page, 'And the week after?');
      assert(!('run' in next), JSON.stringify(next));
      assert((await calls(page, 'ai_settings_save')).length === 0, 'This time saved Settings › AI');
      // Refused: under the control, the question kept, no page error.
      await pickRun(page, 'codemie:prod', 'claude-sonnet-4-5');
      await page.evaluate(() => { window.__runWithdrawn = ['claude-sonnet-4-5']; });
      await askNow(page, 'Anything due Friday?', { stop: false });
      await page.waitForSelector(`${RUN} .ws-run-with-error`);
      assert(squash(await text(page, `${RUN} .ws-run-with-error`)) === 'That model is not offered by this profile.', 'the refusal reads native’s');
      assert(await page.inputValue('#ask-follow-up') === 'Anything due Friday?', 'the question stays');
      assert(await page.locator('.ws-ask-dock .ws-ask-error').count() === 0, 'not a page error');
      await page.evaluate(() => { window.__runWithdrawn = []; });
      // All Ask answers: saved as the route, then asked without run.
      await page.selectOption(`${RUN} select[data-field="model"]`, '');
      await page.click(`${RUN} label.ws-ms-radio-card:has(input[value="all"])`);
      const all = await askNow(page, 'Anything due Friday?');
      assert(!('run' in all), JSON.stringify(all));
      const saves = await calls(page, 'ai_settings_save');
      assert(saves.length === 1 && saves[0].routes.ask?.profile === 'codemie:prod' && !saves[0].routes.ask.model && saves[0].defaultProfile === 'claude', JSON.stringify(saves));
      assert(JSON.stringify(Object.keys(saves[0].routes).sort()) === JSON.stringify(['ask', 'mail_draft', 'summary', 'triage']), JSON.stringify(saves[0].routes));
      // The menu's field: no control, no run.
      assert(await page.locator('.ws-ask-field [data-run-with-field]').count() === 0, 'the menu field has a control');
      const n = await count(page, 'ask_start');
      await page.keyboard.press('Meta+KeyK');
      await page.keyboard.type('Who owes me a reply?');
      await page.keyboard.press('Enter');
      await waitCount(page, 'ask_start', n + 1);
      assert(!('run' in (await calls(page, 'ask_start')).at(-1)), 'the menu field sent run');
      await page.evaluate(() => window.__workspace.route('settings', 'ai'));
      await settled(page);
      await page.waitForSelector('select[data-action="ai-route"][data-route="ask"][data-field="profile"]');
      assert(await page.inputValue('select[data-action="ai-route"][data-route="ask"][data-field="profile"]') === 'codemie:prod', 'Settings › AI shows the new row');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}

/** Q15b: opening the Ask box's Run with panel leaves Ask beside the field, on the chip's line;
 *  Esc with the panel open closes it (the question kept, focus on the chip, still on Ask), and
 *  with it closed Esc on the chip does nothing. */
async function runWithAskPanelChecks({ open, check, assert, shot, settled }) {
  const RUN = '[data-run-with-field="ask-run"]';
  const TOGGLE = `${RUN} [data-action="run-with-toggle"]`;
  const askBox = page => page.evaluate(sel => {
    const r = el => { const b = document.querySelector(el).getBoundingClientRect(); return { top: b.top, bottom: b.bottom }; };
    return { ask: r('[data-action="ask-follow-up"]'), field: r('#ask-follow-up'), chip: r(sel) };
  }, TOGGLE);
  for (const [view, theme] of [['compact', 'dark'], ['default', 'light']]) {
    const { page, context, errors } = await open({ theme, width: 1440, height: 900, hash: '#/ask', ask: 'idle', settings: viewSettings(view) });
    await check(`ask Q15b (${view}): the open Run with panel keeps Ask beside the field; Esc closes the panel`, async () => {
      await page.waitForSelector(RUN);
      await page.fill('#ask-follow-up', 'When is the QBR?');
      const closed = await askBox(page);
      await page.click(TOGGLE);
      await page.waitForSelector(`${RUN} .ws-run-with-panel`);
      await settled(page);
      const opened = await askBox(page);
      // The box grows upward from the dock, so Ask is measured from the field.
      const gap = b => b.ask.top - b.field.bottom;
      assert(Math.abs(gap(opened) - gap(closed)) < 1, `Ask moved away from the field when the panel opened: ${gap(closed)} → ${gap(opened)}`);
      // The chip stays on Ask's line (open, both sit at the top of the row: Ask is a few px
      // taller than the chip, so their centres differ by half that).
      const off = b => (b.chip.top + b.chip.bottom) / 2 - (b.ask.top + b.ask.bottom) / 2;
      assert(Math.abs(off(opened) - off(closed)) <= 3, `the chip left Ask's line: ${off(closed)} → ${off(opened)}`);
      await shot(page, `run-with-ask-open-${view}`);
      // Esc from a select in the panel closes it; the question stays; focus on the chip.
      await page.focus(`${RUN} select[data-field="profile"]`);
      await page.keyboard.press('Escape');
      await settled(page);
      assert(await page.locator(`${RUN} .ws-run-with-panel`).count() === 0, 'Esc left the panel open');
      assert(await page.evaluate(sel => document.activeElement === document.querySelector(sel), TOGGLE), 'focus is not on the chip');
      assert(await page.getAttribute(TOGGLE, 'aria-expanded') === 'false', 'the chip still says expanded');
      assert(await page.inputValue('#ask-follow-up') === 'When is the QBR?', 'the question went');
      assert(/^#\/ask/.test(await page.evaluate(() => location.hash)), 'Esc left the Ask page');
      // Closed: Esc on the chip keeps today's behaviour (nothing happens, still on Ask).
      await page.keyboard.press('Escape');
      await settled(page);
      assert(/^#\/ask/.test(await page.evaluate(() => location.hash)), 'Esc on the closed chip left the Ask page');
      assert(await page.locator(`${RUN} .ws-run-with-panel`).count() === 0, 'Esc on the closed chip opened the panel');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}
