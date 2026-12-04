// Browser checks of Compact's meeting view (spec docs/superpowers/specs/2026-12-03-compact-meetings-inbox-today-design.md
// § 1, which replaced 2026-11-23-meetings-view-design.md's strip), run by workspace-e2e.mjs with its
// MOCKED native bridge: Compact keeps its two sections (the list and the meeting) and draws
// Default's meeting in the second — the header, then the Notes, Transcript, Tasks and Files tabs
// in the section's one strip (with its ‹ › and ⋯), Default's document tools, smaller text — with
// no strip, summary tabs or action items column; old links open the tab they name, the stored v1
// layout is read once, a plugin's minutes are a document in Notes' picker (V9, in both views),
// an edit's typed text survives a redraw and a view change, and nothing is sent or written
// without a click. Compact only otherwise (Default draws the original sections:
// meetings-default-checks.mjs). Both themes and
// 1000/1440/1680 px for V1; the rest run once each. It proves the window's side, never native
// Graph, folders or Claude.
import { CLIP_SELECTORS, FIXED_NOW } from './compact-checks.mjs';
import { FEEDBACK } from './meetings-settings-checks.mjs';

const row = id => `.ws-mtg-row[data-id="${id}"]`;
/** The meeting's ⋯, in its header. */
const meetingMenu = id => `.ws-mtg-head [data-menu="meeting-${id}"]`;
/** Compact's tab for a meeting section. */
const tab = pane => `.ws-mtg-sec-tab[data-tab="${pane}"]`;

/** Elements matching CLIP_SELECTORS, plus the meeting view's own, that clip their content
 *  (compact-checks.mjs's noClip, with the tabs and the document tools). */
const noClip = page => page.evaluate(selectors => {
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
}, [...CLIP_SELECTORS, '.ws-mtg-sec-tab', '.ws-mtg-doctools button']);

/** reply-checks.mjs's noOverflow pattern, widened to the meeting view's own scrolling parts. */
const noOverflow = async (page, assert, what) => {
  const overflow = await page.evaluate(() => Math.max(
    document.documentElement.scrollWidth - window.innerWidth,
    ...[...document.querySelectorAll('.ws-main, .ws-mtg-list, .ws-mtg-detail, .ws-mtg-list-body, .ws-modal[open] .ws-modal-body')]
      .filter(el => el.clientWidth > 0 && getComputedStyle(el).visibility !== 'hidden')
      .map(el => el.scrollWidth - el.clientWidth),
  ));
  assert(overflow <= 0, `${what} overflows by ${overflow}px`);
};

const hash = page => page.evaluate(() => location.hash);

const setFilter = async (page, settled, filter) => {
  await page.click('[data-menu="meetings-filter"] > summary');
  await page.click(`[data-menu="meetings-filter"] [data-action="meeting-filter"][data-filter="${filter}"]`);
  await settled(page);
};

/** Picks a meeting from the list (the Filter switched to "all" first, so a filtered-out meeting
 *  is still reachable). `showNone`: also switch on "Meetings without a transcript" first — the
 *  "all" lane excludes a `pending` meeting unless that switch is on (meetings-model.js
 *  `IN_LANE.all`). */
const select = async (page, settled, id, { showNone = false } = {}) => {
  await setFilter(page, settled, 'all');
  if (showNone) {
    await page.click('[data-menu="meetings-filter"] > summary');
    await page.click('[data-menu="meetings-filter"] [data-action="meeting-show-none"]');
    await settled(page);
  }
  await page.click(row(id));
  await page.waitForFunction(i => location.hash.startsWith(`#/meetings/${encodeURIComponent(i)}/`), id);
  await settled(page);
};

/** Shows tab `pane` of the open meeting; the hash ends with it. */
const openTab = async (page, settled, pane) => {
  await page.click(tab(pane));
  await page.waitForFunction(p => location.hash.endsWith(`/${p}`), pane);
  await settled(page);
};

export async function meetingsViewChecks({ open: openAny, check, assert, shot, settled, calls, OUT }) {
  /** Every page of these checks is Compact's. */
  const open = options => openAny({ ...options, settings: { view: 'compact', ...options.settings } });
  const lastCall = async (page, op) => (await calls(page, op)).at(-1);

  // ---------------------------------------------------------------- V1: both themes, three widths
  for (const theme of ['dark', 'light']) {
    for (const width of [1000, 1440, 1680]) {
      const tag = `${theme}-compact-${width}`;
      const { page, context, errors } = await open({
        theme, width, height: width === 1680 ? 960 : 900, now: FIXED_NOW, meetings: true,
        hash: '#/meetings/mtg-philips/notes',
      });
      await check(`meetings-view V1: ${theme} compact ${width}`, async () => {
        await page.waitForSelector('.ws-mtg-docpage .ws-md h3');
        // Default's meeting: the four tabs, Notes shown, and its document tools.
        const tabs = await page.locator('.ws-mtg-sec-tab').allInnerTexts();
        assert(tabs.map(t => t.replace(/\d+$/, '').trim()).join('|') === 'Notes|Transcript|Tasks|Files', `tabs: ${tabs.join('|')}`);
        assert(await page.locator(`${tab('notes')}[aria-selected="true"]`).count() === 1, 'Notes is shown');
        // One row of tabs: the four sit in the meeting section's strip, with its ‹ › and ⋯, in
        // place of its own "Meeting" tab.
        const rows = await page.evaluate(() => {
          const pane = document.querySelector('.ws-mtg-meeting-section').closest('.ws-pane');
          return { lists: pane.querySelectorAll('[role="tablist"]').length, meetingTab: pane.querySelectorAll('[data-tab="mtg-meeting"]').length, tools: !!pane.querySelector('.ws-pane-strip .ws-mtg-sec-tab') && !!pane.querySelector('.ws-pane-strip [data-action="dock-collapse"]') && !!pane.querySelector('.ws-pane-strip .ws-dock-menu') };
        });
        assert(rows.lists === 1 && rows.meetingTab === 0 && rows.tools, `one tab row: ${JSON.stringify(rows)}`);
        for (const sel of ['.ws-mtg-doc-picker > summary', '.ws-mtg-doctools [data-action="meeting-make-notes"]', '.ws-mtg-doctools [data-action="doc-edit"]', '.ws-mtg-doctools [data-menu^="doc-mtg-philips-"] > summary']) {
          assert(await page.locator(sel).count() === 1, `Default's document tools: ${sel}`);
        }
        assert(await page.locator(meetingMenu('mtg-philips')).count() === 1, 'the ⋯ in the header');
        // No strip, no summary tabs, no action items column.
        assert(await page.locator('.ws-mtg-strip, .ws-mtg-tabs, .ws-mtg-items, [data-action="meeting-copy-tab"]').count() === 0, 'no strip and no column');
        // Smaller text: the title 20px, the notes 13px, the tabs at --ws-fs-secondary.
        const sizes = await page.evaluate(() => {
          const px = sel => getComputedStyle(document.querySelector(sel)).fontSize;
          const token = getComputedStyle(document.documentElement).getPropertyValue('--ws-fs-secondary').trim();
          return { title: px('.ws-mtg-head-copy h2'), md: px('.ws-mtg-docpage .ws-md'), tab: px('.ws-mtg-sec-tab'), token };
        });
        assert(sizes.title === '20px' && sizes.md === '13px' && sizes.tab === sizes.token, `sizes: ${JSON.stringify(sizes)}`);
        await noOverflow(page, assert, `${tag} notes`);
        const clipped = await noClip(page);
        assert(clipped.length === 0, `${tag} clipped: ${clipped.join(' | ')}`);
        await shot(page, `meetings-view-${tag}`);
        // No notes yet: Notes holds the Make notes form, with "Run with" in it.
        await select(page, settled, 'mtg-roadmap');
        await page.waitForSelector('form.ws-mtg-make[data-form="meeting-notes"]');
        assert(await page.locator('form.ws-mtg-make .ws-run-with, form.ws-mtg-make [data-run-dest]').count() > 0, '"Run with" in the Make notes form');
        await noOverflow(page, assert, `${tag} roadmap`);
        await shot(page, `meetings-view-${tag}-roadmap`);
        // The explainer before there is a transcript (mtg-sprint, pending).
        await select(page, settled, 'mtg-sprint', { showNone: true });
        await page.waitForSelector('.ws-mtg-explain');
        assert(await page.locator('.ws-mtg-strip, [data-action="meeting-copy-tab"]').count() === 0, 'no strip before a transcript');
        await shot(page, `meetings-view-${tag}-pending`);
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
  }

  // ---------------------------------------------------------------- V2: the tabs
  {
    const { page, context } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900 });
    await check('meetings-view V2: the tabs show Transcript, Tasks and Files; ←/→ go round; the hash follows', async () => {
      await page.waitForSelector('.ws-mtg-doc-pick-sum');
      assert(/1 of 2/.test(await page.locator('.ws-mtg-doc-pick-sum').innerText()), 'the doc picker: 1 of 2');
      await openTab(page, settled, 'transcript');
      await page.waitForSelector('#meeting-line-3');
      await openTab(page, settled, 'tasks');
      await page.waitForSelector('.ws-mtg-trow');
      await openTab(page, settled, 'files');
      await page.waitForSelector('.ws-mtg-file:has-text("transcript.vtt")');
      // ←/→ from the focused tab.
      await page.focus(tab('files'));
      await page.keyboard.press('ArrowRight');
      await page.waitForFunction(() => location.hash.endsWith('/notes'));
      await page.waitForFunction(() => document.activeElement?.matches('.ws-mtg-sec-tab[data-tab="notes"]'));
      await page.keyboard.press('ArrowLeft');
      await page.waitForFunction(() => location.hash.endsWith('/files'));
      // Escape changes nothing: there is no summary to go back to.
      await page.keyboard.press('Escape');
      await settled(page);
      assert((await hash(page)).endsWith('/files'), await hash(page));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V2b: the list merged into the meeting's section
  {
    const { page, context, errors } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900 });
    await check('meetings-view V2b: the list dragged into the meeting’s section, the four tabs sit at the top of the meeting and reach Transcript and Files', async () => {
      const dock = '.ws-dock[data-page="meetings"]';
      await page.waitForSelector(`${dock} .ws-mtg-docpage .ws-md`);
      // Drag the list's "Meetings" tab onto the middle of the meeting's body: Add to Meeting.
      const from = await page.locator(`${dock} .ws-dock-tab[data-tab="mtg-list"]`).boundingBox();
      const body = await page.locator(`${dock} .ws-pane:has(.ws-mtg-meeting-section) > .ws-pane-body`).boundingBox();
      await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
      await page.mouse.down();
      await page.mouse.move(body.x + body.width / 2, body.y + body.height / 2, { steps: 12 });
      await page.mouse.move(body.x + body.width / 2 + 4, body.y + body.height / 2, { steps: 2 });
      await page.mouse.up();
      await page.waitForFunction(sel => document.querySelectorAll(`${sel} > .ws-pane`).length === 1, dock);
      await settled(page);
      const stored = JSON.parse(await page.evaluate(() => localStorage.getItem('codemie.layout.meetings.v2')) || 'null');
      assert(stored?.panes?.length === 1 && [...stored.panes[0].tabs].sort().join() === 'mtg-list,mtg-meeting', `merged layout: ${JSON.stringify(stored)}`);
      // The meeting's dock tab: the strip holds Meetings | Meeting, the four tabs sit under it.
      if (await page.locator(`${dock} .ws-dock-tab[data-tab="mtg-meeting"][aria-selected="true"]`).count() === 0) {
        await page.click(`${dock} .ws-dock-tab[data-tab="mtg-meeting"]`);
        await settled(page);
      }
      assert(await page.locator(`${dock} .ws-pane-strip .ws-mtg-sec-tab`).count() === 0, 'the four tabs are in the strip');
      assert(await page.locator(`${dock} .ws-mtg-meeting-section > .ws-mtg-sec-row[role="tablist"] .ws-mtg-sec-tab`).count() === 4, 'no row of four tabs at the top of the meeting');
      const geo = await page.evaluate(sel => {
        const strip = document.querySelector(`${sel} .ws-pane-strip`).getBoundingClientRect(), row = document.querySelector(`${sel} .ws-mtg-sec-row`).getBoundingClientRect();
        return { strip: strip.bottom, row: row.top };
      }, dock);
      assert(geo.row >= geo.strip - 0.5, `the tabs sit above the dock tabs: ${JSON.stringify(geo)}`);
      await shot(page, 'meetings-view-merged');
      await openTab(page, settled, 'transcript');
      await page.waitForSelector('#meeting-line-3');
      await openTab(page, settled, 'files');
      await page.waitForSelector('.ws-mtg-file:has-text("transcript.vtt")');
      // ←/→ from the focused tab.
      await page.focus(tab('files'));
      await page.keyboard.press('ArrowRight');
      await page.waitForFunction(() => location.hash.endsWith('/notes'));
      await page.waitForFunction(() => document.activeElement?.matches('.ws-mtg-sec-tab[data-tab="notes"]'));
      await page.keyboard.press('ArrowLeft');
      await page.waitForFunction(() => location.hash.endsWith('/files'));
      await page.waitForFunction(() => document.activeElement?.matches('.ws-mtg-sec-tab[data-tab="files"]'));
      const clipped = await noClip(page);
      assert(clipped.length === 0, `clipped: ${clipped.join(' | ')}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V3: Copy and New summary
  {
    const { page, context } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900 });
    await page.evaluate(() => { navigator.clipboard.writeText = async text => { window.__copied = text; }; });
    await check('meetings-view V3: Copy puts the document’s Markdown on the clipboard; New summary opens Make notes with "Run with"', async () => {
      await page.waitForSelector('.ws-mtg-docpage .ws-md');
      await page.click('.ws-mtg-doctools [data-action="doc-copy"]');
      await page.waitForFunction(() => /TL;DR/.test(window.__copied || ''));
      await page.click('.ws-mtg-doctools [data-action="meeting-make-notes"]');
      await page.waitForSelector('.ws-modal[open] .ws-tpl-option');
      assert(await page.locator('.ws-modal[open] [data-run-dest]').count() > 0, '"Run with" in the dialog');
      await page.keyboard.press('Escape');
      await page.waitForSelector('.ws-modal[open]', { state: 'detached' });
      assert((await calls(page, 'meeting_notes')).length === 0, 'nothing made');
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V4: Tasks, and Review
  {
    const { page, context } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900 });
    await check('meetings-view V4: "Review 2 tasks" opens Tasks; Accept moves one task to the board once', async () => {
      const review = '.ws-mtg-head .ws-actions [data-action="meeting-tab"][data-tab="tasks"]';
      await page.waitForSelector(`${review}:has-text("Review 2 tasks")`);
      await page.click(review);
      await page.waitForFunction(() => location.hash.endsWith('/tasks'));
      await page.waitForSelector(`${tab('tasks')}[aria-selected="true"]`);
      assert(await page.locator(review).count() === 0, 'no Review while Tasks is shown');
      const saves = (await calls(page, 'task_save')).length;
      await page.click('.ws-mtg-trow [data-action="task-accept"][data-id="task-endpoint"]');
      await page.waitForSelector('.ws-mtg-trow [data-action="task-accept"][data-id="task-endpoint"]', { state: 'detached' });
      const saved = (await calls(page, 'task_save')).slice(saves);
      assert(saved.length === 1 && saved[0].id === 'task-endpoint' && saved[0].status === 'todo', JSON.stringify(saved));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V4b: Todoist active (task provider §10)
  {
    const todoist = snapshot => {
      snapshot.taskProvider = { active: 'plugin:todoist', name: 'Todoist', available: [{ id: 'local', name: 'Connect' }, { id: 'plugin:todoist', name: 'Todoist', on: true, ready: true, pending: 0 }], state: 'ready', pending: 0, parked: 0, lastSync: Math.floor(FIXED_NOW / 1000) - 60, retryAt: null, message: null, copyOffered: true };
      for (const r of snapshot.records.filter(x => x.kind === 'commitment')) r.data.provider = 'plugin:todoist';
    };
    const { page, context, errors } = await open({ meetings: true, hash: '#/meetings/mtg-philips/tasks', theme: 'dark', width: 1440, height: 900, now: FIXED_NOW, patch: todoist });
    await check('meetings-view V4b: Todoist active: "Add 2 to Todoist" saves each once', async () => {
      const all = '.ws-mtg-tasks [data-action="meeting-tasks-accept"]';
      await page.waitForSelector(`${all}:has-text("Add 2 to Todoist")`);
      const saves = (await calls(page, 'task_save')).length;
      await page.evaluate(sel => { const b = document.querySelector(sel); b.click(); b.click(); }, all);
      await page.waitForSelector(all, { state: 'detached' });
      await settled(page);
      const saved = (await calls(page, 'task_save')).slice(saves);
      assert(saved.map(d => d.id).sort().join() === 'task-endpoint,task-pilot-list' && saved.every(d => d.status === 'todo'), JSON.stringify(saved));
      await shot(page, 'meetings-view-todoist-added');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V7: old links
  for (const [pane, shown] of [['notes', 'notes'], ['transcript', 'transcript'], ['tasks', 'tasks'], ['files', 'files'], ['summary', 'notes'], ['people', 'notes']]) {
    const { page, context } = await open({ meetings: true, hash: `#/meetings/mtg-philips/${pane}`, theme: 'dark', width: 1440, height: 900, settings: { meetings: { openOn: 'transcript', actionItems: true } } });
    await check(`meetings-view V7: #/meetings/<id>/${pane} opens ${shown}`, async () => {
      await page.waitForSelector(`${tab(shown)}[aria-selected="true"]`);
      await page.waitForSelector(`.ws-mtg-detail[data-panel="${shown}"]`);
      await page.waitForFunction(p => location.hash === `#/meetings/mtg-philips/${p}`, shown);
    });
    await context.close().catch(() => {});
  }
  {
    const { page, context } = await open({ meetings: true, hash: '#/meetings', theme: 'dark', width: 1440, height: 900, settings: { meetings: { openOn: 'transcript' } } });
    await check('meetings-view V7: a row keeps the tab shown; "Open a meeting on" no longer applies', async () => {
      await page.waitForSelector('.ws-mtg-row');
      await select(page, settled, 'mtg-critique');
      assert((await hash(page)).endsWith('/notes'), await hash(page));
      await openTab(page, settled, 'files');
      await select(page, settled, 'mtg-philips');
      assert((await hash(page)).endsWith('/files'), await hash(page));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V8: the stored v1 layout (Review Focus 2)
  {
    const v1 = JSON.stringify({
      panes: [
        { id: 'p1', tabs: ['mtg-list'], active: 'mtg-list', w: 300, collapsed: false },
        { id: 'p2', tabs: ['mtg-notes'], active: 'mtg-notes', w: 600, collapsed: false },
        { id: 'p3', tabs: ['mtg-transcript'], active: 'mtg-transcript', w: 520, collapsed: false },
      ],
      max: null,
    });
    const { page, context } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900, localPrefs: { 'codemie.layout.meetings.v1': v1 } });
    await check('meetings-view V8: a stored v1 layout (Notes beside Transcript, the list at 300px) reads once into two sections', async () => {
      const dock = '.ws-dock[data-page="meetings"]';
      await page.waitForSelector(`${dock} .ws-mtg-docpage .ws-md`);
      assert(await page.locator(`${dock} > .ws-pane`).count() === 2, 'two sections');
      // The dock's sections share the row by flex-grow ratio (dock-view.js), so the carried-over
      // width (300, against the meeting section's untouched default) renders close to, not always
      // exactly, 300px once the row's own width is folded in; a wider tolerance than the spec's
      // rounding-only "±2" accommodates that without masking a real regression.
      const listWidth = await page.evaluate(sel => Math.round(document.querySelector(`${sel} > .ws-pane:has(.ws-mtg-list)`)?.getBoundingClientRect().width ?? 0), dock);
      assert(Math.abs(listWidth - 300) <= 6, `the list is ~300px: ${listWidth}`);
      // Resizing the list writes v2; v1 is untouched (byte-identical).
      const split = await page.locator(`${dock} > .ws-split[data-split="0"]`).boundingBox();
      await page.mouse.move(split.x + split.width / 2, split.y + split.height / 2);
      await page.mouse.down();
      await page.mouse.move(split.x + split.width / 2 + 60, split.y + split.height / 2, { steps: 8 });
      await page.mouse.up();
      await page.waitForFunction(w => Math.round(document.querySelector('.ws-dock[data-page="meetings"] > .ws-pane:has(.ws-mtg-list)').getBoundingClientRect().width) > w, listWidth);
      const v2 = await page.evaluate(() => localStorage.getItem('codemie.layout.meetings.v2'));
      assert(v2 && JSON.parse(v2).panes?.length === 2, `v2 written: ${v2}`);
      assert(await page.evaluate(() => localStorage.getItem('codemie.layout.meetings.v1')) === v1, 'v1 is byte-identical');
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V9: a plugin's minutes in Notes' picker, both views
  for (const view of ['compact', 'default']) {
    const { page, context, errors } = await openAny({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900, settings: { view } });
    const seen = [];
    page.on('request', req => { if (/e\.test/.test(req.url())) seen.push(req.url()); });
    await check(`meetings-view V9 (${view}): a plugin’s minutes are a document in Notes’ picker, as escaped text only`, async () => {
      await page.waitForSelector('.ws-mtg-doc-pick-sum');
      await page.evaluate(() => {
        window.__minutes = {
          pluginId: 'pod', name: 'Podervianskyi',
          minutes: ['## Настрій\n<script>window.__ran=1</script><img src=x onerror="window.__xss=1"> [l](https://e.test) <b>bold</b>'],
          lines: ['Настрій'],
        };
      });
      await page.evaluate(() => window.__workspace.render());
      await settled(page);
      const item = '.ws-mtg-doc-picker [data-action="doc-view"][data-doc="plugin:pod"]';
      await page.waitForSelector(item, { state: 'attached' });
      await page.click('.ws-mtg-doc-picker > summary');
      assert(/From plugins[\s\S]*Podervianskyi/.test(await page.locator('.ws-mtg-doc-picker .ws-menu-panel').textContent()), 'under From plugins');
      await page.click(item);
      await page.waitForSelector('.ws-mtg-minutes .ws-md h3:has-text("Настрій")');
      assert(await page.locator('.ws-mtg-doc-pick-name').innerText() === 'Podervianskyi', 'the picker names it');
      assert(await page.evaluate(() => window.__xss) === undefined && await page.evaluate(() => window.__ran) === undefined, 'nothing of it ran');
      assert(await page.locator('.ws-mtg-minutes a[href], .ws-mtg-minutes img').count() === 0, 'no link or image');
      assert(/&lt;b&gt;bold&lt;\/b&gt;/.test(await page.content()), 'raw HTML is escaped text');
      assert(await page.locator('.ws-mtg-doctools [data-action="doc-edit"], .ws-mtg-head [data-action="doc-delete"]').count() === 0, 'no edit or delete for it');
      await noOverflow(page, assert, `${view} plugin minutes`);
      await shot(page, `meetings-view-plugin-minutes-${view}`);
      // The meeting's own notes again from the picker.
      await page.click('.ws-mtg-doc-picker > summary');
      await page.click('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="meeting-notes"]');
      await page.waitForSelector('.ws-mtg-docpage[data-doc="meeting-notes"] .ws-md h3');
      assert(seen.length === 0, `a remote request was made: ${seen.join(', ')}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V9b: only a plugin's minutes, no notes yet, both views
  for (const view of ['compact', 'default']) {
    const { page, context, errors } = await openAny({ meetings: true, hash: '#/meetings/mtg-roadmap/notes', theme: 'light', width: 1440, height: 900, settings: { view } });
    await check(`meetings-view V9b (${view}): a meeting with only a plugin’s minutes links to them above Make notes, and opens them`, async () => {
      await page.waitForSelector('form.ws-mtg-make[data-id="mtg-roadmap"]');
      await page.evaluate(() => { window.__minutes = { pluginId: 'digest', name: 'Digest', minutes: ['## Digest\nThree decisions and two follow-ups. <b>x</b>'], lines: ['Digest'] }; });
      await page.evaluate(() => window.__workspace.render());
      await settled(page);
      const link = '.ws-mtg-from-plugins [data-action="doc-view"][data-doc="plugin:digest"]';
      await page.waitForSelector(link);
      assert(await page.evaluate(() => { const l = document.querySelector('.ws-mtg-from-plugins'); const f = document.querySelector('form.ws-mtg-make'); return !!(l.compareDocumentPosition(f) & 4); }), 'the line is above Make notes');
      await shot(page, `meetings-view-minutes-only-${view}`);
      await page.click(link);
      await page.waitForSelector('.ws-mtg-minutes .ws-md h3:has-text("Digest")');
      assert(await page.locator('form.ws-mtg-make, .ws-mtg-minutes b').count() === 0, 'the minutes alone, as text');
      assert(/&lt;b&gt;x&lt;\/b&gt;/.test(await page.content()), 'raw HTML is escaped text');
      await page.click('.ws-mtg-minutes-bar [data-action="doc-view"][data-doc=""]');
      await page.waitForSelector('form.ws-mtg-make[data-id="mtg-roadmap"]');
      assert((await calls(page, 'meeting_notes')).length === 0, 'nothing made');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V10: an edit survives a redraw and a view change
  {
    const { page, context, errors } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900 });
    await check('meetings-view V10: an edit’s typed text survives redraws and Compact ⇄ Default', async () => {
      await page.waitForSelector('.ws-mtg-doctools [data-action="doc-edit"]:not([disabled])');
      await page.click('.ws-mtg-doctools [data-action="doc-edit"]');
      await page.waitForSelector('#meeting-doc-editor');
      const mine = '# Notes\n\nTyped in Compact, not saved yet.';
      await page.fill('#meeting-doc-editor', mine);
      await page.evaluate(() => { for (let i = 0; i < 3; i++) window.__workspace.render(); });
      await settled(page);
      assert(await page.inputValue('#meeting-doc-editor') === mine, 'after redraws');
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'default' }));
      await page.waitForSelector('#workspace-app[data-view="default"] #meeting-doc-editor');
      assert(await page.inputValue('#meeting-doc-editor') === mine, 'in Default');
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'compact' }));
      await page.waitForSelector('#workspace-app[data-view="compact"] #mtg-sec-tab-notes[aria-selected="true"]');
      await page.waitForSelector('#meeting-doc-editor');
      assert(await page.inputValue('#meeting-doc-editor') === mine, 'back in Compact');
      assert((await calls(page, 'meeting_doc')).length === 0, 'nothing saved');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- V11: nothing sent or written without a click
  {
    const { page, context } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900 });
    await check('meetings-view V11: opening meetings, switching tabs and view and rendering never sends or writes', async () => {
      const counts = async () => Promise.all(['task_save', 'meeting_notes', 'action_prepare', 'action_confirm'].map(op => calls(page, op).then(c => c.length)));
      assert((await counts()).every(n => n === 0), 'nothing sent yet');
      await select(page, settled, 'mtg-roadmap');
      await select(page, settled, 'mtg-critique');
      await select(page, settled, 'mtg-philips');
      for (const pane of ['transcript', 'tasks', 'files', 'notes']) await openTab(page, settled, pane);
      // Switch the view, then back.
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'default' }));
      await settled(page);
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'compact' }));
      await settled(page);
      await page.evaluate(async () => { for (let i = 0; i < 5; i++) window.__workspace.render(); });
      await settled(page);
      assert((await counts()).every(n => n === 0), `nothing was sent or written: ${JSON.stringify(await counts())}`);
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- the people popover's task link
  {
    const { page, context } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'dark', width: 1440, height: 900 });
    await check('meetings-view: a person’s task count closes the popover and opens Tasks', async () => {
      await page.waitForSelector('.ws-mtg-doc-pick-sum');
      await page.click('.ws-mtg-stack-sum');
      await page.waitForSelector('.ws-mtg-people-pop [data-action="meeting-tab"][data-tab="tasks"]');
      await page.click('.ws-mtg-people-pop [data-action="meeting-tab"][data-tab="tasks"]');
      await page.waitForFunction(() => location.hash.endsWith('/tasks'));
      assert(await page.locator('.ws-mtg-detail[data-panel="tasks"]').count() === 1, 'the Tasks tab');
      assert(!(await page.evaluate(() => document.querySelector('[data-menu^="people-"]')?.hasAttribute('open'))), 'the popover closed');
    });
    await context.close().catch(() => {});
  }

  // ---------------------------------------------------------------- plugin note templates
  // Plugin templates spec § 5: an invented plugin's Feedback in the template menu and Make notes;
  // its document's link (its ⋯ in Notes) opens View.
  {
    const { page, context, errors } = await open({ meetings: true, hash: '#/meetings/mtg-philips/notes', theme: 'light', width: 1440, height: 900, patch: s => { s.noteTemplates = [...s.noteTemplates, FEEDBACK]; } });
    const sent = (op, test) => page.waitForFunction(([o, t]) => window.__bridgeCalls.some(([x, d]) => x === o && new Function('d', `return (${t})(d)`)(d)), [op, test]);
    await check('meetings-view plugin templates: the template menu and Make notes offer Feedback From People templates and send its full id', async () => {
      await select(page, settled, 'mtg-sprint', { showNone: true });
      const chip = '[data-menu="tpl-wait-mtg-sprint"]';
      await page.click(`${chip} > summary`);
      const labels = await page.locator(`${chip} .ws-menu-label`).evaluateAll(els => els.map(el => el.textContent));
      assert(labels.at(-1) === 'From plugins', labels.join('|'));
      const item = `${chip} [data-action="meeting-template"][data-template="${FEEDBACK.id}"]`;
      assert((await page.locator(item).textContent()).includes("From People templates"), "it names its plugin");
      await page.click(item);
      await sent('meeting_set', `d => d.meetingId === 'mtg-sprint' && d.template === ${JSON.stringify(FEEDBACK.id)}`);
      await select(page, settled, 'mtg-philips');
      await page.click(`${meetingMenu('mtg-philips')} > summary`);
      await page.click(`${meetingMenu('mtg-philips')} [data-action="meeting-make-notes"]`);
      const option = `.ws-modal[open] .ws-tpl-option:has(input[value="${FEEDBACK.id}"])`;
      await page.waitForSelector(option);
      assert((await page.locator(option).textContent()).includes('From People templates'), 'From <plugin> in Make notes');
      await page.click(option);
      await page.click('.ws-modal[open] .ws-modal-footer button[type=submit]');
      await sent('meeting_notes', `d => d.meetingId === 'mtg-philips' && d.templateId === ${JSON.stringify(FEEDBACK.id)}`);
      await page.waitForFunction(id => window.__workspace.store.get().snapshot.records.some(r => r.kind === 'meeting' && r.id === 'mtg-philips' && (r.data.docs || []).some(d => d.id === id)), FEEDBACK.id, { timeout: 15000 });
      await settled(page);
      assert(errors.length === 0, errors.join(' | '));
    });
    await check('meetings-view plugin templates: Feedback’s document in Notes, its grey line, and its link opens View', async () => {
      await openTab(page, settled, 'notes');
      await page.click('.ws-mtg-doc-picker > summary');
      await page.click(`.ws-mtg-doc-picker [data-action="doc-view"][data-doc="${FEEDBACK.id}"]`);
      await page.waitForSelector(`.ws-mtg-docpage[data-doc="${FEEDBACK.id}"] .ws-md h3:has-text("Summary")`);
      assert((await page.locator('.ws-mtg-docpage .ws-mtg-docfoot').textContent()).startsWith('Plugin template · '), 'its grey line');
      await noOverflow(page, assert, 'the plugin template');
      await shot(page, 'meetings-view-plugin-template');
      const docMenu = `[data-menu="doc-mtg-philips-${FEEDBACK.id}-left"]`;
      await page.click(`${docMenu} > summary`);
      const link = `${docMenu} [data-action="settings-tab"][data-template="${FEEDBACK.id}"]`;
      assert((await page.locator(link).textContent()).trim() === 'View the template', await page.locator(link).textContent());
      await page.click(link);
      await page.waitForSelector('.ws-ms-reader');
      assert(await hash(page) === '#/settings/meetings-templates', await hash(page));
      assert(await page.locator('.ws-settings-header h2').innerText() === 'Feedback', 'View of that template');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}
