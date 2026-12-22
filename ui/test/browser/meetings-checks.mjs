// Browser checks of the Meetings page, the calendar's transcript badges and Today's "From your
// meetings" card (spec "Meetings page", Task 4; the calmer page, 2026-11-19-meetings-calm), run by
// workspace-e2e.mjs with its MOCKED native
// bridge: the fixture's meetings in every state (withMeetings), what `meeting_read` answers for
// their folders (meetingFolders), and checks, saves and notes runs the mock carries out. Both
// themes; 1440, 1000 and 1680 px; no horizontal overflow on any screen. It proves the window's
// side, never native Graph, folders or Claude.
const dialog = '.ws-modal[open]';
const submit = `${dialog} .ws-modal-footer button[type=submit]`;
const row = id => `.ws-mtg-row[data-id="${id}"]`;
const VTT = `WEBVTT

00:00:01.000 --> 00:00:04.000
<v Hannah Lee>Thanks for joining. Let’s go through the partnership terms.</v>

00:00:05.000 --> 00:00:09.000
<v Speaker 2>I can share the pricing sheet tomorrow. <script>window.__xss=1</script></v>

00:00:10.000 --> 00:00:14.000
<v Taylor Morgan>Great, I’ll send the draft agreement on Friday.</v>
`;

export async function meetingChecks({ open, check, assert, shot, settled, OUT }) {
  const calls = async (page, op) => (await page.evaluate(() => window.__bridgeCalls)).filter(([o]) => o === op).map(([, d]) => d);
  const lastCall = async (page, op) => (await calls(page, op)).at(-1);
  // RECORDING_ONLY=1 runs the recording checks alone.
  if (process.env.RECORDING_ONLY) return recordingChecks();
  const noOverflow = async (page, what) => {
    const overflow = await page.evaluate(() => Math.max(document.documentElement.scrollWidth - window.innerWidth, ...[...document.querySelectorAll('.ws-main, .ws-mtg-list, .ws-mtg-detail, .ws-mtg-list-body, .ws-modal[open] .ws-modal-body, .ws-mtg-legend')].filter(el => el.clientWidth > 0 && getComputedStyle(el).visibility !== 'hidden').map(el => el.scrollWidth - el.clientWidth)));
    assert(overflow <= 0, `${what} overflows by ${overflow}px`);
  };
  /** The meeting's header fits the section it sits on: the title row's actions and the line with
   *  when and the people's faces end inside it. */
  const headerFits = async (page, what) => {
    const fit = await page.evaluate(() => {
      const top = document.querySelector('.ws-dock[data-page="meetings"] .ws-mtg-top');
      const pane = top.closest('.ws-pane').getBoundingClientRect();
      const out = el => { const r = el.getBoundingClientRect(); return r.left < pane.left || r.right > pane.right - 1; };
      const name = el => el.textContent.trim() || el.querySelector('[aria-label]')?.getAttribute('aria-label') || el.tagName;
      const actions = [...top.querySelectorAll('.ws-mtg-head-title .ws-actions > *')];
      const meta = top.querySelector('.ws-mtg-meta');
      return {
        pane: Math.round(pane.width),
        actions: actions.map(name),
        outside: actions.filter(out).map(name),
        meta: !!meta && out(meta),
      };
    });
    assert(fit.actions.length && !fit.outside.length, `${what}: the header's actions leave the section ${JSON.stringify(fit)}`);
    assert(fit.meta === false, `${what}: when and the people leave the section ${JSON.stringify(fit)}`);
    return fit;
  };
  const hash = page => page.evaluate(() => location.hash);
  /** A screenshot once a dialog has finished opening (its fade-in is 160 ms). */
  const dialogShot = async (page, name) => {
    await page.waitForTimeout(300);
    await shot(page, name);
  };
  /** Picks a filter from the list's Filter menu (All meetings, Needs you, With notes, Coming up). */
  const setFilter = async (page, filter) => {
    await page.click('[data-menu="meetings-filter"] > summary');
    await page.click(`[data-menu="meetings-filter"] [data-action="meeting-filter"][data-filter="${filter}"]`);
    await settled(page);
  };
  /** A switch of the Filter menu (Meetings without a transcript, Hidden meetings). */
  const filterSwitch = async (page, action) => {
    await page.click('[data-menu="meetings-filter"] > summary');
    await page.click(`[data-menu="meetings-filter"] [data-action="${action}"]`);
    await settled(page);
  };
  /** The meeting's own ⋯ menu (the header also holds the people popover). */
  const meetingMenu = '.ws-mtg-head .ws-actions > .ws-menu';
  /** Picks a meeting from the list and its Notes tab (the remembered tab may be another). */
  const select = async (page, id, filter = 'all', tab = 'notes') => {
    await setFilter(page, filter);
    await page.click(row(id));
    await page.waitForFunction(i => location.hash.startsWith(`#/meetings/${encodeURIComponent(i)}/`), id);
    await settled(page);
    const tabButton = `[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-${tab}"]`;
    if (tab && await page.locator(tabButton).count() && await page.locator(`${tabButton}[aria-selected="true"]`).count() === 0) {
      await page.click(tabButton);
      await settled(page);
    }
  };
  const toMeetings = async page => {
    await page.click('.ws-nav button[data-route=meetings]');
    await page.waitForSelector('.ws-dock[data-page="meetings"]');
  };

  for (const theme of ['dark', 'light']) {
    for (const [width, height] of [[1440, 900], [1000, 760], [1680, 960]]) {
      const tag = `${theme}-${width}`;
      const { page, context, errors } = await open({ theme, width, height, hash: '#/meetings', meetings: true });
      await page.evaluate(() => { navigator.clipboard.writeText = async text => { window.__copied = text; }; });

      await check(`${tag}: meetings list and the Parnell sync: two documents, side by side, make main`, async () => {
        await page.waitForSelector('.ws-dock[data-page="meetings"]');
        assert(await page.locator('.ws-nav button[data-route=meetings][aria-current=page]').count() === 1, 'Meetings is current');
        assert((await page.locator('.ws-nav button[data-route=meetings] .ws-count').innerText()) === '5', 'five meetings wait in the sidebar');
        assert(/^#\/meetings\/[^/]+\/notes$/.test(await hash(page)), `the first meeting is selected: ${await hash(page)}`);
        // One header row; the Needs you card first; rows hold no button and colour only what needs you.
        assert(await page.locator('.ws-mtg-filters, .ws-mtg-bulk, .ws-mtg-list-foot').count() === 0, 'no filter bar, banner or footer switch');
        assert(await page.locator('.ws-mtg-needs .ws-mtg-row').count() === 5, 'five meetings need you');
        assert((await page.locator('.ws-mtg-needs [data-action="meeting-make-all"]').innerText()).trim() === 'Make notes…', 'Make notes…');
        assert(await page.locator('.ws-mtg-row button').count() === 0, 'no row holds a button');
        assert(await page.locator(`${row('mtg-critique')} .ws-tone-error`).innerText() === 'Notes failed', 'failed in red');
        assert(await page.locator(`${row('mtg-parnell')} svg`).count() === 0, 'no status icons');
        assert(await page.locator(`${row('mtg-parnell')} [class*="ws-tone-"]`).count() === 0, 'a ready meeting is grey');
        await noOverflow(page, 'meetings list');
        await shot(page, `${tag}-meetings-list`);
        await select(page, 'mtg-parnell');
        await page.waitForSelector('.ws-mtg-docpage .ws-md h3');
        assert(/Meeting notes[\s\S]*1 of 2/.test(await page.locator('.ws-mtg-doc-pick-sum').innerText()), 'the picker: Meeting notes, 1 of 2');
        assert(await page.locator('.ws-mtg-strip, .ws-mtg-pchip, .ws-md-front, [data-tab="people"], [data-tab="mtg-people"]').count() === 0, 'no strip, chips, properties table or People tab');
        assert(await page.locator('.ws-mtg-docpage .ws-md-tags .ws-md-tag').count() === 3, 'the tags');
        assert(/You asked/.test(await page.locator('.ws-mtg-docfoot').innerText()), 'who made it, under the notes');
        assert(await page.evaluate(() => window.__xss) === undefined, 'notes are escaped');
        await noOverflow(page, 'meeting notes');
        await shot(page, `${tag}-meetings-notes`);
        // People: four faces; the popover says who they are and who never spoke.
        await page.click('.ws-mtg-stack > summary');
        await page.waitForSelector('.ws-mtg-people-pop .ws-mtg-person');
        assert(await page.locator('.ws-mtg-people-pop .ws-mtg-person').count() === 6, 'six people');
        assert(await page.locator('.ws-mtg-people-pop .ws-mtg-person.ws-mtg-quiet').count() === 1, 'one person never spoke');
        assert(/Parnell/i.test(await page.locator('.ws-mtg-people-pop .ws-mtg-person').first().innerText()), 'the guest’s company');
        await noOverflow(page, 'people');
        await shot(page, `${tag}-meetings-people`);
        await page.keyboard.press('Escape');
        // Side by side collapses the list's section; the toggle again brings it back.
        await page.click('.ws-mtg-doctools > [data-action="meeting-compare"][data-v="1"]');
        await page.waitForSelector('.ws-mtg-compare .ws-mtg-doc:nth-child(2) .ws-md');
        assert(await page.locator('[data-action="meeting-list-toggle"][aria-pressed="false"]').count() === 1, 'the list is collapsed');
        assert(!(await page.locator('.ws-mtg-list').isVisible()), 'the list is out of sight');
        await noOverflow(page, 'side by side');
        await shot(page, `${tag}-meetings-side-by-side`);
        await page.click('.ws-mtg-doctools > [data-action="meeting-compare"][data-v="0"]');
        await page.waitForSelector('.ws-mtg-list');
        // Short summary becomes the main notes.
        await page.click('.ws-mtg-doc-picker > summary');
        await page.click('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="short-summary"]');
        await page.click('.ws-mtg-docfoot [data-action="doc-main"]');
        await page.waitForFunction(() => /Short summary \(main\)/.test(document.querySelector('.ws-mtg-doc-picker .ws-menu-panel')?.textContent || ''));
        const main = await lastCall(page, 'meeting_doc');
        assert(main.action === 'main' && main.docId === 'short-summary', JSON.stringify(main));
        // Edit it; meanwhile another window saves a change: the newer text shows, nothing is
        // overwritten, and the edit goes in once it starts from the newer text.
        await page.click('.ws-mtg-doctools [data-action="doc-edit"]');
        await page.waitForSelector('#meeting-doc-editor');
        await page.fill('#meeting-doc-editor', '# Short summary\n\nMy own words.');
        await page.evaluate(() => window.__docChanged('mtg-parnell', 'short-summary'));
        await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
        await page.waitForSelector('.ws-mtg-conflict');
        assert(await page.inputValue('#meeting-doc-editor') === '# Short summary\n\nMy own words.', 'the edit stays');
        await noOverflow(page, 'edit conflict');
        await shot(page, `${tag}-meetings-edit-conflict`);
        await page.click('.ws-mtg-conflict [data-action="doc-edit-rebase"]');
        assert(/Added in another window/.test(await page.inputValue('#meeting-doc-editor')), 'the newer text to edit');
        await page.fill('#meeting-doc-editor', `${await page.inputValue('#meeting-doc-editor')}\n\nMy own words.`);
        await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
        await page.waitForSelector('#meeting-doc-editor', { state: 'detached' });
        const edits = (await calls(page, 'meeting_doc')).filter(x => x.action === 'edit');
        assert(edits.length === 2 && edits[1].baseRev === edits[0].baseRev + 1 && edits[1].baseVersion === edits[0].baseVersion, JSON.stringify(edits.map(x => [x.baseVersion, x.baseRev])));
        await page.waitForSelector('.ws-mtg-docpage .ws-md:has-text("My own words.")');
        await page.click('[data-action="dock-tab"][data-tab="mtg-files"]');
        await page.waitForSelector('.ws-mtg-file:has-text("notes.md") >> text=Short summary — the main notes');
        assert(/#\/meetings\/mtg-parnell\/files$/.test(await hash(page)), 'the tab is in the hash');
        await noOverflow(page, 'files');
        await shot(page, `${tag}-meetings-files`);
        await page.click('.ws-mtg-file:has-text("segments.json") [data-action="meeting-file-preview"]');
        await page.waitForSelector(`${dialog} .ws-mtg-pre`);
        await noOverflow(page, 'file preview');
        await page.keyboard.press('Escape');
      });

      await check(`${tag}: calendar badge → event card → Make notes → one progress line → Ready`, async () => {
        await page.evaluate(async () => {
          const w = window.__workspace;
          const ev = w.store.get().snapshot.records.find(r => r.kind === 'event' && r.id === 'mtg-roadmap');
          w.state.calendarDate = new Date(ev.data.start);
          w.state.calendarMode = 'week';
          await w.route('calendar');
        });
        await page.waitForSelector('.ws-ev[data-id="mtg-roadmap"] .ws-tb-process');
        assert(await page.locator('.ws-ev[data-id="mtg-parnell"] .ws-tb-ready').count() + await page.locator('.ws-ev[data-id="mtg-roadmap"] .ws-tb-process').count() >= 1, 'badges');
        if (await page.locator('.ws-ev[data-id="mtg-lunch"]').count()) assert(await page.locator('.ws-ev[data-id="mtg-lunch"] .ws-tb').count() === 0, 'no badge in person');
        assert(await page.locator('.ws-mtg-legend .ws-mtg-legend-row').count() === 5, 'the legend');
        await noOverflow(page, 'calendar');
        await shot(page, `${tag}-calendar-badges`);
        // Only meetings with transcripts dims the rest (the side panel, like the calendar list, is
        // there from 1180 px up).
        if (await page.locator('.ws-mtg-legend .ws-switch').isVisible()) {
          await page.click('.ws-mtg-legend .ws-switch');
          await page.waitForSelector('.ws-ev.ws-mtg-dim');
          assert(await page.locator('.ws-ev[data-id="mtg-roadmap"].ws-mtg-dim').count() === 0, 'the roadmap review stays');
          await shot(page, `${tag}-calendar-only-transcripts`);
          await page.click('.ws-mtg-legend .ws-switch');
          await page.waitForSelector('.ws-ev.ws-mtg-dim', { state: 'detached' });
        }
        // Month and agenda carry the badge too; the agenda says it in words.
        await page.click('[data-action="calendar-mode"][data-mode="month"]');
        await page.waitForSelector('.ws-month-ev[data-id="mtg-parnell"] .ws-tb-ready'); // today's cell folds into “+N more”
        await noOverflow(page, 'month');
        await shot(page, `${tag}-calendar-month`);
        await page.click('[data-action="calendar-mode"][data-mode="agenda"]');
        await page.waitForSelector('.ws-agenda-row .ws-tb-label');
        await noOverflow(page, 'agenda');
        await shot(page, `${tag}-calendar-agenda`);
        await page.click('[data-action="calendar-mode"][data-mode="week"]');
        await page.waitForSelector('.ws-ev[data-id="mtg-roadmap"] .ws-tb-process');
        // The event card: Transcript & notes, Make notes, Show in Meetings.
        await page.click('.ws-ev[data-id="mtg-roadmap"]');
        await page.waitForSelector(`${dialog} .ws-mtg-ev`);
        assert(/Transcript & notes/.test(await page.locator(`${dialog} .ws-mtg-ev`).innerText()), 'the section');
        assert(await page.locator(`${dialog} .ws-modal-footer [data-action="meeting-open"]`).count() === 1, 'Show in Meetings');
        await noOverflow(page, 'event card');
        await dialogShot(page, `${tag}-event-card`);
        await page.click(`${dialog} .ws-mtg-ev [data-action="meeting-make-notes"]`);
        await page.waitForSelector(`${dialog} .ws-tpl-options`);
        assert(await page.locator(dialog).count() === 1, 'the event card closed for the dialog');
        assert(await page.locator(`${dialog} input[name="template"][value="meeting-notes"]`).isChecked(), 'the template it would use');
        await noOverflow(page, 'make notes dialog');
        await dialogShot(page, `${tag}-make-notes-dialog`);
        await page.fill(`${dialog} textarea[name="wishes"]`, 'Focus on the release date');
        await page.evaluate(() => { window.__notesPlan = { outcome: 'ok', stepMs: 2400 }; });
        await page.click(submit);
        await page.waitForSelector(dialog, { state: 'detached' });
        const asked = await lastCall(page, 'meeting_notes');
        assert(asked.meetingId === 'mtg-roadmap' && asked.templateId === 'meeting-notes' && asked.wishes === 'Focus on the release date' && asked.findTasks === true, JSON.stringify(asked));
        await page.waitForSelector('.ws-ev[data-id="mtg-roadmap"] .ws-tb-busy');
        await page.click('.ws-ev[data-id="mtg-roadmap"]');
        await page.waitForSelector(`${dialog} .ws-mtg-ev-run`);
        await page.click(`${dialog} .ws-modal-footer [data-action="meeting-open"]`);
        await page.waitForSelector('.ws-mtg-runline');
        assert(await hash(page) === '#/meetings/mtg-roadmap/notes', await hash(page));
        assert(/Making Meeting notes/.test(await page.locator('.ws-mtg-runline').innerText()), 'the run');
        assert(await page.locator('[role="progressbar"]').count() === 1, 'said once');
        assert(await page.locator(`${row('mtg-roadmap')} .ws-mtg-row-spin`).count() === 1, 'a spinner on the row');
        await noOverflow(page, 'running');
        await shot(page, `${tag}-meetings-progress`);
        await page.waitForSelector('.ws-mtg-runline', { state: 'detached', timeout: 12000 });
        await page.waitForSelector('.ws-mtg-docpage .ws-md h3');
        assert(/Meeting notes/.test(await page.locator(row('mtg-roadmap')).innerText()), 'the row names its notes');
        assert(await page.locator(`${row('mtg-roadmap')} .ws-mtg-row-spin`).count() === 0, 'the spinner is gone');
      });

      await check(`${tag}: blocked meeting → import a .vtt → name the speaker`, async () => {
        await toMeetings(page);
        await select(page, 'mtg-northwind', 'needs');
        await page.waitForSelector('.ws-mtg-explain:has-text("doesn’t share this transcript")');
        assert(await page.locator('.ws-mtg-panel-alone .ws-mtg-explain').count() === 1, 'the explainer stands in for the tabs before there is a transcript');
        await page.click('[data-action="meeting-copy-ask"]');
        assert(/^Hi Hannah, could you send me the transcript of “Northwind partnership call”/.test(await page.evaluate(() => window.__copied)), 'the message to the organizer');
        await noOverflow(page, 'blocked');
        await shot(page, `${tag}-meetings-blocked`);
        await page.click('.ws-mtg-explain [data-action="meeting-import"]');
        await page.waitForSelector(`${dialog} .ws-mtg-drop`);
        assert(await page.locator(`${dialog} select[name="meetingId"]`).inputValue() === 'mtg-northwind', 'the meeting is chosen');
        await page.setInputFiles(`${dialog} input[type=file]`, { name: 'northwind-partnership.vtt', mimeType: 'text/vtt', buffer: Buffer.from(VTT) });
        await page.waitForSelector(`${dialog} .ws-mtg-drop-file:not([hidden])`);
        await noOverflow(page, 'import dialog');
        await dialogShot(page, `${tag}-meetings-import`);
        await page.click(submit);
        await page.waitForSelector('.ws-mtg-speakers-banner');
        assert(await hash(page) === '#/meetings/mtg-northwind/transcript', await hash(page));
        assert((await lastCall(page, 'meeting_import')).fileName === 'northwind-partnership.vtt', 'imported');
        assert(await page.evaluate(() => window.__xss) === undefined, 'the transcript is escaped');
        await noOverflow(page, 'speakers');
        // The header in the default sections: its actions and when stay inside the section.
        await headerFits(page, 'speakers');
        await shot(page, `${tag}-meetings-speakers`);
        await page.selectOption('.ws-mtg-speakers-banner select', 'jordan.lee@example.test');
        await page.waitForSelector('.ws-mtg-speakers-banner', { state: 'detached' });
        const named = await lastCall(page, 'meeting_speakers');
        assert(named.voice === 'Speaker 2' && named.address === 'jordan.lee@example.test', JSON.stringify(named));
        assert(/Jordan Lee/.test(await page.locator('.ws-mtg-lines').innerText()), 'the line has its name');
      });

      await check(`${tag}: Filter › Meetings without a transcript shows them, and hides them again`, async () => {
        await setFilter(page, 'all');
        assert(await page.locator(row('mtg-sprint')).count() === 0, 'a meeting waiting for Teams is out of All');
        const item = '[data-menu="meetings-filter"] [data-action="meeting-show-none"]';
        await page.click('[data-menu="meetings-filter"] > summary');
        assert(/Without a transcript \(\d+\)/.test(await page.locator(item).innerText()), await page.locator(item).innerText());
        // The menu stays inside the list, however narrow (it used to be cut off on the left).
        const [pane, panel] = await Promise.all(['.ws-mtg-list', '[data-menu="meetings-filter"] .ws-menu-panel'].map(s => page.locator(s).boundingBox()));
        assert(panel.x >= pane.x && panel.x + panel.width <= pane.x + pane.width + 0.5, `the filter menu fits the list: ${JSON.stringify({ pane, panel })}`);
        await page.screenshot({ path: `${OUT}/${tag}-meetings-filter-menu.png` });
        await page.click(item);
        await page.waitForSelector(row('mtg-sprint'));
        assert(await page.locator(`${item}[aria-checked="true"]`).count() === 1, 'the switch is on');
        await filterSwitch(page, 'meeting-show-none');
        await page.waitForSelector(row('mtg-sprint'), { state: 'detached' });
        assert(await page.locator(`${item}[aria-checked="false"]`).count() === 1, 'the switch is off');
        await filterSwitch(page, 'meeting-show-none');
        await page.waitForSelector(row('mtg-sprint'));
      });

      await check(`${tag}: waiting meeting → Make notes as soon as it arrives → Check now → saved and notes made`, async () => {
        await select(page, 'mtg-sprint');
        await page.waitForSelector('.ws-mtg-explain:has-text("still preparing the transcript")');
        await shot(page, `${tag}-meetings-waiting`);
        await page.click('.ws-mtg-explain .ws-switch');
        await page.waitForSelector(`${row('mtg-sprint')}:has-text("notes when it arrives")`);
        const set = await lastCall(page, 'meeting_set');
        assert(set.meetingId === 'mtg-sprint' && set.auto === true && !('template' in set), JSON.stringify(set));
        await page.evaluate(() => { window.__notesPlan = { outcome: 'ok', stepMs: 350 }; });
        await page.click('.ws-mtg-explain [data-action="meeting-check"]');
        // Saved and notes made: the explainer gives way to the tabs; Notes shows them.
        await page.waitForSelector('.ws-mtg-panel-alone', { state: 'detached', timeout: 12000 });
        await page.click('[data-action="dock-tab"][data-tab="mtg-notes"]');
        await page.waitForSelector('.ws-mtg-docpage .ws-md h3', { timeout: 12000 });
        assert(/automatically/.test(await page.locator('.ws-mtg-docfoot').innerText()), 'made by itself');
        assert(/Meeting notes/.test(await page.locator(row('mtg-sprint')).innerText()), 'notes ready, nothing else clicked');
        await noOverflow(page, 'notes made');
      });

      await check(`${tag}: failed save → Try again`, async () => {
        await select(page, 'mtg-vendor', 'needs');
        assert(/Couldn’t get the transcript from Teams/.test(await page.locator('.ws-mtg-run-failed').innerText()), 'the failed save');
        assert(await page.locator('text=/^Download$/').count() === 0, 'no Download button');
        await shot(page, `${tag}-meetings-save-failed`);
        await page.evaluate(() => { window.__downloadPlan = { outcome: 'fail', ms: 300 }; });
        await page.click('.ws-mtg-run-failed [data-action="meeting-download"]');
        await page.waitForSelector('.ws-mtg-runline');
        await page.waitForSelector('.ws-mtg-run-failed [data-action="meeting-download"]', { timeout: 8000 });
        // Stopped while it saves: it says so and stays stopped; only Try again starts it again.
        await page.evaluate(() => { window.__downloadPlan = { outcome: 'ok', ms: 5000 }; });
        await page.click('.ws-mtg-run-failed [data-action="meeting-download"]');
        await page.waitForSelector('.ws-mtg-runline [data-action="meeting-cancel"]');
        await page.click('.ws-mtg-runline [data-action="meeting-cancel"]');
        await page.waitForSelector('.ws-toast:has-text("Connect won’t try again by itself")');
        await page.waitForSelector('.ws-mtg-run-failed:has-text("Saving the transcript stopped") [data-action="meeting-download"]');
        await page.waitForSelector(`${row('mtg-vendor')}:has-text("Saving stopped")`);
        await shot(page, `${tag}-meetings-save-stopped`);
        await page.evaluate(() => { window.__downloadPlan = null; });
        await page.click('.ws-mtg-run-failed [data-action="meeting-download"]');
        await page.waitForSelector(`${row('mtg-vendor')} .ws-tone-info:has-text("No notes yet")`, { timeout: 8000 });
        assert((await calls(page, 'meeting_download')).length === 3, 'three tries');
        await page.waitForSelector('form[data-form="meeting-notes"][data-id="mtg-vendor"]');
      });

      await check(`${tag}: a failed Download again shows on the meeting, apart from the notes`, async () => {
        await select(page, 'mtg-parnell', 'all');
        await page.evaluate(() => { window.__downloadPlan = { outcome: 'fail', ms: 300 }; });
        await page.click(`${meetingMenu} > summary`);
        await page.click(`${meetingMenu} [data-action="meeting-download"]`);
        await page.waitForSelector('.ws-mtg-run-failed:has-text("Download again didn’t work")', { timeout: 8000 });
        assert(await page.locator('.ws-mtg-run-failed [data-action="meeting-retry"]').count() === 0, 'not offered as a notes failure');
        await noOverflow(page, 'a failed Download again');
        await shot(page, `${tag}-meetings-redownload-failed`);
        // Its Try again downloads it again: the banner goes, the notes stay.
        await page.click('.ws-mtg-run-failed [data-action="meeting-download"]');
        await page.waitForFunction(() => !document.querySelector('.ws-mtg-run-failed, .ws-mtg-runline'), null, { timeout: 8000 });
        assert(await page.locator('.ws-mtg-docpage .ws-md').count() === 1, 'the notes stay');
      });

      await check(`${tag}: the Notes tab’s Make notes form keeps a template and wishes through a refresh`, async () => {
        const make = 'form[data-form="meeting-notes"][data-id="mtg-vendor"]';
        await select(page, 'mtg-vendor', 'all');
        await page.waitForSelector(make);
        await page.click(`${make} label.ws-tpl-option:has(input[value="short-summary"])`);
        await page.fill(`${make} textarea[name="wishes"]`, 'Only the decisions, please');
        await page.click(`${make} label.ws-check:has(input[name="findTasks"])`);
        // Focus leaves the fields, then the store refreshes and the page renders again. The page is
        // drawn in place, so the form stays; its fields are drawn anew each render.
        await page.click(`${make} .ws-card-title`);
        const before = await page.$(`${make} textarea[name="wishes"]`);
        await page.evaluate(() => window.__refresh());
        await page.waitForFunction(old => { const now = document.querySelector('form[data-form="meeting-notes"][data-id="mtg-vendor"] textarea[name="wishes"]'); return now && now !== old; }, before);
        assert(await page.isChecked(`${make} input[value="short-summary"]`), 'the template is kept');
        assert(await page.inputValue(`${make} textarea[name="wishes"]`) === 'Only the decisions, please', 'the wishes are kept');
        assert(!await page.isChecked(`${make} input[name="findTasks"]`), 'Find tasks is kept');
        await noOverflow(page, 'the Make notes form');
        const sends = (await calls(page, 'meeting_notes')).length;
        await page.evaluate(() => { window.__notesPlan = { outcome: 'ok', stepMs: 200 }; });
        await page.click(`${make} button[type=submit]`);
        await page.waitForFunction(n => window.__bridgeCalls.filter(([o]) => o === 'meeting_notes').length > n, sends);
        const sent = await lastCall(page, 'meeting_notes');
        assert(sent.meetingId === 'mtg-vendor' && sent.templateId === 'short-summary' && sent.wishes === 'Only the decisions, please' && sent.findTasks === false, JSON.stringify(sent));
        await page.waitForSelector(`${row('mtg-vendor')}:has-text("Short summary")`, { timeout: 8000 });
      });

      await check(`${tag}: Accept on the meeting's Tasks tab reads what changed, not the whole workspace`, async () => {
        await select(page, 'mtg-parnell', 'all', 'tasks');
        const accept = '.ws-dock[data-page="meetings"] [data-action="task-accept"]';
        await page.waitForSelector(accept);
        const id = await page.getAttribute(accept, 'data-id');
        await page.evaluate(() => { window.__readCalls = []; window.__recordReads = true; });
        await page.click(accept);
        await page.waitForSelector(`.ws-dock[data-page="meetings"] [data-action="task-accept"][data-id="${id}"]`, { state: 'detached' });
        await page.waitForFunction(() => window.__readCalls.includes('changes_since'), null, { timeout: 8000 });
        const reads = await page.evaluate(() => { window.__recordReads = false; return window.__readCalls; });
        assert(!reads.includes('snapshot'), `a full read after Accept: ${reads.join(', ')}`);
      });

      await check(`${tag}: tasks tab: each task in two lines; the date chip's menu sets and clears a date`, async () => {
        await select(page, 'mtg-parnell', 'all', 'tasks');
        await page.waitForSelector('.ws-mtg-trow');
        // Line 1: the title and Accept or the status; line 2: the owner and date chips side by side.
        const rows = await page.$$eval('.ws-mtg-trow', list => list.map(r => {
          const box = sel => r.querySelector(sel).getBoundingClientRect();
          const title = box('.ws-mtg-trow-title');
          const act = box('.ws-mtg-trow-act');
          return { title: r.querySelector('.ws-mtg-trow-title').textContent, owner: Math.round(box('.ws-mtg-chip-owner').top), due: Math.round(box('.ws-mtg-due > summary').top), actOnTitleLine: act.top < title.bottom && act.bottom > title.top, chipsUnder: box('.ws-mtg-chip-owner').top >= title.bottom - 1 };
        }));
        assert(rows.length === 3 && rows.every(r => r.owner === r.due && r.actOnTitleLine && r.chipsUnder), JSON.stringify(rows));
        // WebKit fills an empty date field with today: the rows show none.
        assert(await page.locator('.ws-mtg-trow input[type=date]:visible').count() === 0, 'no date field on the rows');
        await noOverflow(page, 'task rows');
        await shot(page, `${tag}-meetings-task-rows`);
        const due = '.ws-mtg-trow:has-text("Add the by-id endpoint") details.ws-mtg-due';
        await page.click(`${due} > summary:has-text("Add date")`);
        await page.waitForSelector(`${due}[open] .ws-menu-panel`);
        // A background update keeps the menu open.
        await page.evaluate(() => window.__refresh());
        await settled(page);
        assert(await page.locator(`${due}[open]`).count() === 1, 'the date menu stays open through a refresh');
        await shot(page, `${tag}-meetings-task-due-menu`);
        const tomorrow = await page.getAttribute(`${due} [data-action="task-due-pick"]:has-text("Tomorrow")`, 'data-value');
        const saves = (await calls(page, 'task_save')).length;
        await page.click(`${due} [data-action="task-due-pick"]:has-text("Tomorrow")`);
        await page.waitForFunction(n => window.__bridgeCalls.filter(([o]) => o === 'task_save').length > n, saves);
        const sent = await lastCall(page, 'task_save');
        assert(sent.id === 'task-endpoint' && sent.due === tomorrow, JSON.stringify(sent));
        await page.waitForSelector(`${due}:not([open]) > summary.ws-due-soon:has-text("Tomorrow")`);
        // No date clears it again.
        await page.click(`${due} > summary`);
        await page.click(`${due} [data-action="task-due-pick"]:has-text("No date")`);
        await page.waitForSelector(`${due}:not([open]) > summary:has-text("Add date")`);
        assert((await lastCall(page, 'task_save')).due === null, 'cleared');
      });

      await check(`${tag}: Make notes for all goes on past a meeting whose folder is gone`, async () => {
        await setFilter(page, 'all');
        // What Make notes for N takes: the card's transcripts without notes (saved or still in Teams).
        const todo = await page.locator('.ws-mtg-needs .ws-mtg-row').evaluateAll(rows => rows.filter(r => !r.querySelector('.ws-mtg-row-spin') && /No notes yet|Saving the transcript|Couldn’t get the transcript|Saving stopped/.test(r.innerText)).map(r => ({ id: r.dataset.id, title: r.querySelector('strong').innerText.trim(), saved: /No notes yet/.test(r.innerText) })));
        const gone = todo.find(x => x.saved);
        assert(gone && todo.length >= 2, JSON.stringify(todo));
        await page.evaluate(id => window.__folderMissing(id), gone.id);
        await page.evaluate(() => { window.__notesPlan = { outcome: 'ok', stepMs: 150 }; });
        const sends = (await calls(page, 'meeting_notes')).length;
        await page.click('[data-action="meeting-make-all"]');
        // Make notes… opens the picker with them all ticked: Make notes as it opened.
        await page.waitForSelector(`${dialog} .ws-mtg-picker`);
        assert(await page.locator(`${dialog} input[name="pick"]:checked`).count() === todo.length, 'the picker ticks the card’s transcripts without notes');
        await page.click(submit);
        const summary = page.locator(`.ws-toast:has-text("needs you: “${gone.title}” (its folder is gone)")`);
        await summary.waitFor();
        const text = await summary.innerText();
        assert(text.startsWith(`Making notes for ${todo.length - 1} of ${todo.length} meetings`), text);
        assert((await calls(page, 'meeting_notes')).length - sends === todo.length, 'every meeting was tried');
        await page.evaluate(() => document.querySelectorAll('.ws-toast').forEach(t => { if (!/needs you/.test(t.innerText)) t.remove(); }));
        await page.screenshot({ path: `${OUT}/${tag}-meetings-make-all-skipped.png` });
        await summary.locator('.ws-toast-action').click();
        await page.waitForFunction(id => location.hash.startsWith(`#/meetings/${encodeURIComponent(id)}/`), gone.id);
      });

      await check(`${tag}: Today card → meeting`, async () => {
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-mtg-today');
        const first = await page.locator('.ws-mtg-today [data-action="meeting-open"]').first().getAttribute('data-id');
        assert(['mtg-critique', 'mtg-northwind'].includes(first), `needs you first: ${first}`);
        await noOverflow(page, 'Today');
        // The save the last check started may still re-render Today: act once it has settled.
        await page.locator('.ws-mtg-today .ws-mtg-row-spin').waitFor({ state: 'detached' });
        await settled(page).catch(() => {});
        await page.locator('.ws-mtg-today').scrollIntoViewIfNeeded();
        await page.evaluate(() => document.querySelectorAll('.ws-toast').forEach(t => t.remove()));
        await page.locator('.ws-mtg-today').screenshot({ path: `${OUT}/${tag}-today-meetings-card.png` });
        await shot(page, `${tag}-today-meetings`);
        await page.click('.ws-mtg-today [data-action="meeting-open"][data-id="mtg-critique"]');
        await page.waitForFunction(() => location.hash === '#/meetings/mtg-critique/notes');
        await page.waitForSelector('.ws-mtg-run-failed:has-text("The notes weren’t written")');
        assert(await page.locator(`${row('mtg-critique')}.ws-mtg-on`).count() === 1, 'selected in the list');
        await noOverflow(page, 'failed notes');
        await shot(page, `${tag}-meetings-failed`);
      });

      await check(`${tag}: task quote → transcript line highlighted`, async () => {
        await select(page, 'mtg-parnell', 'all');
        await page.click('[data-action="dock-tab"][data-tab="mtg-tasks"]');
        await page.waitForSelector('.ws-mtg-trow');
        await noOverflow(page, 'tasks tab');
        await shot(page, `${tag}-meetings-tasks`);
        await page.click('.ws-mtg-trow:has-text("Prepare the pilot user list") .ws-mtg-quote');
        await page.waitForSelector('#meeting-line-8.ws-mtg-focus');
        assert(await hash(page) === '#/meetings/mtg-parnell/transcript', await hash(page));
        const inView = await page.evaluate(() => { const r = document.getElementById('meeting-line-8').getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight; });
        assert(inView, 'the line is in view');
        assert(await page.locator('mark.ws-mtg-fix').count() >= 1, 'glossary spellings are underlined');
        await noOverflow(page, 'transcript');
        await shot(page, `${tag}-meetings-transcript`);
        // Six speakers: Everyone and the four who talked most in one row, the other two behind +2.
        const rowChips = () => page.locator('.ws-mtg-speakers > .ws-mtg-spk[data-action="meeting-speaker-filter"]');
        assert(await rowChips().count() === 5, `speaker row: ${await rowChips().count()} chips`);
        assert((await page.locator('.ws-mtg-spk-more > summary').innerText()).trim().endsWith('+2'), await page.locator('.ws-mtg-spk-more > summary').innerText());
        const tops = await page.locator('.ws-mtg-speakers > .ws-mtg-spk, .ws-mtg-spk-more > summary').evaluateAll(xs => xs.map(x => Math.round(x.getBoundingClientRect().top)));
        assert(new Set(tops).size === 1, `the speakers take one line: ${JSON.stringify(tops)}`);
        await page.click('.ws-mtg-spk-more > summary');
        await page.waitForSelector('.ws-mtg-spk-more[open] .ws-mtg-spk-pop');
        const items = page.locator('.ws-mtg-spk-pop [data-action="meeting-speaker-filter"]');
        assert(await items.count() === 2, `+2 list: ${await items.count()}`);
        await noOverflow(page, 'speaker list open');
        const pop = await page.evaluate(() => { const r = document.querySelector('.ws-mtg-spk-pop').getBoundingClientRect(); const pane = document.querySelector('.ws-mtg-detail').getBoundingClientRect(); return { left: r.left, right: r.right, paneLeft: pane.left, paneRight: pane.right }; });
        assert(pop.left >= pop.paneLeft && pop.right <= pop.paneRight, `the speaker list leaves the meeting: ${JSON.stringify(pop)}`);
        await shot(page, `${tag}-meetings-speakers`);
        // A speaker picked from the list joins the row, marked; the list closes; only their lines show.
        const quiet = await items.first().getAttribute('data-key');
        await items.first().click();
        await page.waitForSelector(`.ws-mtg-speakers > .ws-mtg-spk.ws-mtg-on[data-key="${quiet}"]`);
        assert(await page.locator('.ws-mtg-spk-more[open]').count() === 0, 'the list closes after a pick');
        assert(await page.locator('.ws-mtg-line').count() < 10, 'only the picked speaker\'s lines');
        await page.click('.ws-mtg-speakers > .ws-mtg-spk[data-key=""]');
        await page.waitForFunction(() => document.querySelectorAll('.ws-mtg-line').length === 10);
        // From the Tasks board's drawer too.
        await page.click('.ws-nav button[data-route=tasks]');
        await page.click('[data-task="task-endpoint"] .ws-task-title');
        await page.click('.ws-task-drawer a[data-action="task-quote"]');
        await page.waitForSelector('#meeting-line-3.ws-mtg-focus');
        // And a time in the notes.
        await page.click('[data-action="dock-tab"][data-tab="mtg-notes"]');
        await page.click('.ws-mtg-doc-picker > summary');
        await page.click('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="meeting-notes"]');
        await page.waitForSelector('.ws-md [data-action="meeting-goto-line"][data-t="00:02"]');
        await page.click('.ws-md [data-action="meeting-goto-line"][data-t="00:02"]');
        await page.waitForSelector('#meeting-line-5.ws-mtg-focus');
      });

      await check(`${tag}: a long transcript draws only the lines near the view`, async () => {
        const pane = '.ws-mtg-detail[data-panel="transcript"]';
        /** The drawn line at the top of the transcript's view, and how far below the top it is. */
        const topLine = () => page.evaluate(p => {
          const d = document.querySelector(p);
          const top = d.getBoundingClientRect().top;
          const r = [...d.querySelectorAll('.ws-mtg-chunk[data-filled] > .ws-mtg-line')].find(x => x.getBoundingClientRect().bottom > top);
          return r ? { id: r.id, at: Math.round(r.getBoundingClientRect().top - top) } : null;
        }, pane);
        const drawn = () => page.locator(`${pane} .ws-mtg-line`).count();
        // The line the last check opened stays marked, and every render scrolls back to it, until
        // its mark fades (2.6 s with no render).
        await page.waitForFunction(() => !document.querySelector('.ws-mtg-focus'), null, { timeout: 10_000 });
        await page.evaluate(() => window.__longTranscript('mtg-parnell', 3000));
        try {
          await select(page, 'mtg-parnell', 'all', 'transcript');
          await page.waitForSelector(`${pane} .ws-mtg-lines-win .ws-mtg-chunk[data-filled] #meeting-line-0`);
          assert(/3000 lines/.test(await page.locator(`${pane} .ws-mtg-tr-info`).innerText()), 'every line is counted');
          assert(await drawn() <= 300, `lines drawn at the top: ${await drawn()}`);
          // The middle: the line at the top of the view stays there through a page render.
          await page.evaluate(p => { const d = document.querySelector(p); d.scrollTop = d.scrollHeight / 2; }, pane);
          await page.waitForFunction(p => { const d = document.querySelector(p); const top = d.getBoundingClientRect().top; return [...d.querySelectorAll('.ws-mtg-chunk[data-filled] > .ws-mtg-line')].some(x => x.getBoundingClientRect().bottom > top && x.getBoundingClientRect().top < top + d.clientHeight); }, pane);
          const before = await topLine();
          await page.evaluate(p => {
            document.querySelector(`${p} .ws-mtg-lines-win`).dataset.old = '1';
            // Everyone again: a render with the same lines, clicked without scrolling to the button.
            document.querySelector(`${p} .ws-mtg-spk[data-action="meeting-speaker-filter"][data-key=""]`).click();
          }, pane);
          await page.waitForFunction(p => document.querySelector(`${p} .ws-mtg-lines-win`) && !document.querySelector(`${p} .ws-mtg-lines-win[data-old]`), pane);
          const after = await topLine();
          assert(before && after && before.id === after.id && Math.abs(before.at - after.at) <= 1, `the top line moved: ${JSON.stringify({ before, after })}`);
          assert(await drawn() <= 300, `lines drawn in the middle: ${await drawn()}`);
          // The keyboard: focus on the last button of the last drawn chunk draws the next chunk,
          // so Tab goes on into it instead of past the transcript.
          const edge = await page.evaluate(p => {
            const box = document.querySelector(`${p} .ws-mtg-lines-win`);
            const last = [...box.querySelectorAll('.ws-mtg-chunk[data-filled]')].at(-1);
            const next = last?.nextElementSibling;
            const buttons = last ? [...last.querySelectorAll('button')] : [];
            if (!next || !buttons.length) return null;
            next.dataset.next = '1';
            buttons.at(-1).focus({ preventScroll: true });
            return { filled: next.dataset.filled === '1', buttons: !!next.querySelector('button') };
          }, pane);
          assert(edge, 'a drawn chunk with buttons and one after it');
          assert(edge.filled, 'the next chunk is drawn once focus reaches the last drawn one');
          if (edge.buttons) {
            await page.keyboard.press('Tab');
            assert(await page.evaluate(() => !!document.activeElement?.closest('.ws-mtg-chunk[data-next]')), 'Tab goes on into the next chunk');
          }
          // "Show every line", pressed from the keyboard: every line drawn, focus kept on it; again: back to a window.
          const whole = `${pane} [data-action="meeting-transcript-whole"]`;
          assert(await page.evaluate(p => { const b = document.querySelector(`${p} [data-action="meeting-transcript-whole"]`); const box = document.querySelector(`${p} .ws-mtg-lines-win`); return !!(b && box && (b.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING)); }, pane), '"Show every line" comes before the lines');
          await page.focus(whole);
          await page.keyboard.press('Enter');
          await page.waitForSelector(`${whole}[aria-pressed="true"]`);
          await page.waitForFunction(p => !document.querySelector(`${p} .ws-mtg-lines-win`) && document.querySelectorAll(`${p} .ws-mtg-line`).length >= 3000, pane);
          assert(await page.evaluate(() => document.activeElement?.dataset.action === 'meeting-transcript-whole'), 'focus stays on "Show every line"');
          await page.keyboard.press('Enter');
          await page.waitForSelector(`${pane} .ws-mtg-lines-win .ws-mtg-chunk[data-filled]`);
          assert(await page.getAttribute(whole, 'aria-pressed') === 'false', 'drawn as you scroll again');
          assert(await drawn() <= 300, `lines drawn after Show every line is off: ${await drawn()}`);
          // A line far down that a task quotes: drawn, in view and marked.
          await page.evaluate(() => {
            const go = Object.assign(document.createElement('button'), { type: 'button' });
            Object.assign(go.dataset, { action: 'meeting-goto-line', id: 'mtg-parnell', line: '2500' });
            document.getElementById('workspace-app').append(go);
            go.click();
            go.remove();
          });
          await page.waitForSelector(`${pane} #meeting-line-2500.ws-mtg-focus`);
          const seen = await page.evaluate(p => { const r = document.getElementById('meeting-line-2500').getBoundingClientRect(); const v = document.querySelector(p).getBoundingClientRect(); return r.top >= v.top && r.bottom <= v.bottom; }, pane);
          assert(seen, 'the quoted line is in view');
          // The end: the last line shows, and still only a few chunks are drawn.
          await page.waitForFunction(p => { const d = document.querySelector(p); d.scrollTop = d.scrollHeight; return !!document.getElementById('meeting-line-2999'); }, pane, { polling: 100, timeout: 10_000 });
          assert(await drawn() <= 300, `lines drawn at the end: ${await drawn()}`);
          await noOverflow(page, 'long transcript');
          await shot(page, `${tag}-meetings-long-transcript`);
        } catch (error) {
          // The runner's FAIL shot comes after the short transcript is back: this one shows the long one.
          await shot(page, `${tag}-meetings-long-transcript-failed`).catch(() => {});
          throw error;
        } finally {
          await page.evaluate(() => window.__longTranscript('mtg-parnell', 0));
          await settled(page);
        }
      });

      await check(`${tag}: ↑/↓ move through the list`, async () => {
        await select(page, 'mtg-parnell', 'all');
        await page.focus(`${row('mtg-parnell')}`);
        const ids = await page.locator('.ws-mtg-row').evaluateAll(rows => rows.map(r => r.dataset.id));
        const at = ids.indexOf('mtg-parnell');
        await page.keyboard.press('ArrowUp');
        await page.waitForFunction(id => document.activeElement?.dataset.id === id && location.hash.startsWith(`#/meetings/${id}/`), ids[at - 1]);
        await page.keyboard.press('ArrowDown');
        await page.waitForFunction(id => document.activeElement?.dataset.id === id, 'mtg-parnell');
        assert(await page.locator(`${row('mtg-parnell')}[aria-selected="true"]`).count() === 1, 'selected');
        // Escape closes a ⋯ menu onto its button.
        await page.click(`${meetingMenu} > summary`);
        await page.waitForSelector(`${meetingMenu}[open]`);
        await page.keyboard.press('Escape');
        assert(await page.locator('.ws-menu[open]').count() === 0, 'menu closed');
      });

      await check(`${tag}: a day folds; ⌥-click keeps only that day open; Unfold all days`, async () => {
        await setFilter(page, 'all');
        const days = await page.locator('.ws-mtg-group').evaluateAll(groups => groups.map(g => g.dataset.day));
        assert(days.length >= 2, days.join());
        await page.click(`[data-action="meeting-day-fold"][data-day="${days[0]}"]`);
        await page.waitForSelector(`.ws-mtg-group[data-day="${days[0]}"] .ws-mtg-row`, { state: 'detached' });
        assert(/\d+ meetings?/.test(await page.locator(`.ws-mtg-group[data-day="${days[0]}"] .ws-mtg-day`).innerText()), 'a folded day says how many');
        await page.click(`[data-action="meeting-day-fold"][data-day="${days[1]}"]`, { modifiers: ['Alt'] });
        await page.waitForFunction(open => [...document.querySelectorAll('.ws-mtg-group')].every(g => (g.dataset.day === open) === !!g.querySelector('.ws-mtg-row')), days[1]);
        await noOverflow(page, 'folded days');
        await shot(page, `${tag}-meetings-folded`);
        await page.click('[data-menu="meetings-more"] > summary');
        await page.click('[data-menu="meetings-more"] [data-action="meeting-unfold-all"]');
        await page.waitForFunction(() => [...document.querySelectorAll('.ws-mtg-group')].every(g => g.querySelector('.ws-mtg-row')));
      });

      await check(`${tag}: right-click → Hide from the list → Undo`, async () => {
        await setFilter(page, 'all');
        const count = async () => Number(await page.locator('.ws-nav button[data-route=meetings] .ws-count').innerText().catch(() => '0'));
        const before = await count();
        await page.click(row('mtg-critique'), { button: 'right' });
        await page.waitForSelector('.ws-mtg-rowmenu');
        await noOverflow(page, 'the row menu');
        await shot(page, `${tag}-meetings-row-menu`);
        await page.click('.ws-mtg-rowmenu [data-action="meeting-hide"]');
        await page.waitForSelector(row('mtg-critique'), { state: 'detached' });
        assert(await count() === before - 1, `the sidebar count drops: ${before} → ${await count()}`);
        await page.waitForSelector('.ws-mtg-hid-foot:has-text("1 hidden meeting")');
        await page.click('.ws-toast:has-text("Hidden from the list") .ws-toast-action');
        await page.waitForSelector(row('mtg-critique'));
        assert(await count() === before, 'Undo brings it back');
        // A click elsewhere closes the menu.
        await page.click(row('mtg-critique'), { button: 'right' });
        await page.waitForSelector('.ws-mtg-rowmenu');
        await page.click('.ws-mtg-list-title h1');
        await page.waitForSelector('.ws-mtg-rowmenu', { state: 'detached' });
        // Another page in between: the menu doesn't come back with Meetings.
        await page.click(row('mtg-critique'), { button: 'right' });
        await page.waitForSelector('.ws-mtg-rowmenu');
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-dock[data-page="meetings"]', { state: 'detached' });
        await page.click('.ws-nav button[data-route=meetings]');
        await page.waitForSelector('.ws-dock[data-page="meetings"]');
        await settled(page);
        assert(await page.locator('.ws-mtg-rowmenu').count() === 0, 'the row menu stays closed');
        // With the menu open, a click on Filter opens Filter.
        await page.click(row('mtg-critique'), { button: 'right' });
        await page.waitForSelector('.ws-mtg-rowmenu');
        await page.click('[data-menu="meetings-filter"] > summary');
        await page.waitForSelector('.ws-mtg-rowmenu', { state: 'detached' });
        await settled(page);
        assert(await page.locator('[data-menu="meetings-filter"][open]').count() === 1, 'the filter menu opened');
        await page.keyboard.press('Escape');
      });

      await check(`${tag}: “Who is this?” on a scrolled transcript goes to the speaker list`, async () => {
        const size = page.viewportSize();
        await page.setViewportSize({ width: size.width, height: 520 });
        try {
          await select(page, 'mtg-parnell', 'all', 'transcript');
          const who = '.ws-mtg-name-it[data-voice="@1"]';
          await page.waitForSelector(who);
          await page.evaluate(() => { const d = document.querySelector('.ws-mtg-detail'); d.scrollTop = d.scrollHeight; });
          await page.click(who);
          const target = 'select[data-action="meeting-speaker"][data-voice="@1"]';
          await page.waitForFunction(sel => document.activeElement === document.querySelector(sel), target);
          const inView = await page.evaluate(sel => {
            const r = document.querySelector(sel).getBoundingClientRect();
            const d = document.querySelector('.ws-mtg-detail').getBoundingClientRect();
            return r.top >= d.top && r.bottom <= d.bottom;
          }, target);
          assert(inView, 'the speaker list is in view');
        } finally {
          await page.setViewportSize(size);
        }
      });

      await check(`${tag}: Hide every “<series>” → N hidden meetings · Show → Show again`, async () => {
        await page.evaluate(() => { window.__eventData('mtg-parnell', { seriesId: 'series-sync' }); window.__eventData('mtg-planning', { seriesId: 'series-sync' }); });
        await settled(page);
        await setFilter(page, 'all');
        await page.click(row('mtg-parnell'), { button: 'right' });
        await page.click('.ws-mtg-rowmenu [data-action="meeting-hide-series"]');
        await page.waitForSelector(row('mtg-parnell'), { state: 'detached' });
        // The footer counts what Show brings back.
        const said = Number((await page.locator('.ws-mtg-hid-foot').innerText()).match(/(\d+) hidden meeting/)[1]);
        await page.click('.ws-mtg-hid-foot');
        await page.waitForSelector(`${row('mtg-parnell')}.ws-mtg-hid`);
        assert(await page.locator('.ws-mtg-row.ws-mtg-hid').count() === said, `the footer said ${said}`);
        await noOverflow(page, 'hidden meetings shown');
        await shot(page, `${tag}-meetings-hidden-shown`);
        await page.click(row('mtg-parnell'));
        await page.waitForSelector('.ws-mtg-hid-note:has-text("Hidden from the list")');
        await page.click('.ws-mtg-hid-note [data-action="meeting-unhide"]');
        await page.waitForSelector(`${row('mtg-parnell')}:not(.ws-mtg-hid)`);
        assert(await page.locator('.ws-mtg-hid-foot').count() === 0, 'nothing hidden any more');
        await filterSwitch(page, 'meeting-show-hidden');
      });

      await check(`${tag}: hiding survives a reload`, async () => {
        await setFilter(page, 'all');
        await page.click(row('mtg-northwind'), { button: 'right' });
        await page.click('.ws-mtg-rowmenu [data-action="meeting-hide"]');
        await page.waitForSelector(row('mtg-northwind'), { state: 'detached' });
        const pref = JSON.parse(await page.evaluate(() => localStorage.getItem('codemie.meetings.hidden')));
        assert(pref.ids.includes('mtg-northwind'), JSON.stringify(pref));
        await page.reload();
        await page.waitForSelector('.ws-dock[data-page="meetings"] .ws-mtg-row');
        assert(await page.locator(row('mtg-northwind')).count() === 0, 'still hidden after a reload');
        assert(await page.locator('.ws-mtg-hid-foot').count() === 1, 'and findable');
        assert(errors.length === 0, errors.join('\n'));
      });
      await context.close().catch(() => {});
    }
  }

  // Page sections (spec "Page sections"), once, at 1000 px: the old hidden list, the hash's tab,
  // Notes beside Transcript, and a row of sections wider than the window keeping its scroll.
  const { page, context, errors } = await open({ theme: 'dark', width: 1000, height: 760, hash: '#/meetings/mtg-parnell/transcript', meetings: true, localPrefs: { 'codemie.meetings.wide': 'true' } });
  await check('meetings sections: the old hidden list once, the hash’s tab, Notes beside Transcript, the row’s scroll', async () => {
    await page.waitForSelector('.ws-dock[data-page="meetings"]');
    // codemie.meetings.wide = "true" with nothing stored: the list's section is a rail.
    assert(await page.locator('.ws-mtg-list').count() === 0, 'the list is collapsed');
    assert(await page.locator('[data-action="meeting-list-toggle"][aria-pressed="false"]').count() === 1, 'the toggle says so');
    // The hash's tab is the one shown.
    await page.waitForSelector('.ws-dock-tab[data-tab="mtg-transcript"][aria-selected="true"]');
    await page.waitForSelector('.ws-mtg-detail[data-panel="transcript"] #meeting-line-3');
    // The toggle opens the list, and that is kept: the old preference doesn't come back.
    await page.click('[data-action="meeting-list-toggle"]');
    await page.waitForSelector('.ws-mtg-list');
    assert(await page.evaluate(() => localStorage.getItem('codemie.meetings.wide')) === 'true', 'the old key is no longer written');
    await page.reload();
    await page.waitForSelector('.ws-dock[data-page="meetings"] .ws-mtg-list');
    // The meeting's ⋯ menu opens over its section's tabs and tab, each item on top and inside the section.
    await page.click('.ws-mtg-head .ws-menu > summary');
    await page.waitForSelector('.ws-mtg-head .ws-menu[open] .ws-menu-panel');
    const headerMenu = await page.evaluate(() => {
      const panel = document.querySelector('.ws-mtg-head .ws-menu[open] .ws-menu-panel');
      const pane = panel.closest('.ws-pane');
      const box = pane.getBoundingClientRect();
      const hidden = [...panel.querySelectorAll('.ws-menu-item')].map(item => {
        const r = item.getBoundingClientRect();
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return { item: item.textContent.trim(), onTop: !!hit && item.contains(hit), inside: r.top >= box.top && r.bottom <= box.bottom };
      }).filter(x => !x.onTop || !x.inside);
      return { hidden, overTabs: panel.getBoundingClientRect().bottom > pane.querySelector(':scope > .ws-pane-strip').getBoundingClientRect().top };
    });
    assert(headerMenu.overTabs, 'the menu reaches over the section’s tabs');
    assert(headerMenu.hidden.length === 0, `menu items hidden: ${JSON.stringify(headerMenu.hidden)}`);
    await shot(page, 'dark-1000-meetings-header-menu');
    await page.keyboard.press('Escape');
    await page.waitForSelector('.ws-mtg-head .ws-menu[open]', { state: 'detached' });
    // A tab chosen in the sections is the one the hash names.
    await page.click('.ws-dock-tab[data-tab="mtg-notes"]');
    await page.waitForFunction(() => location.hash === '#/meetings/mtg-parnell/notes');
    // Notes beside Transcript: both are read and drawn, under one header on the first of them.
    const menu = '.ws-pane:has(.ws-dock-tab[data-tab="mtg-notes"]) .ws-dock-menu';
    await page.click(`${menu} > summary`);
    await page.click(`${menu} [data-action="dock-beside"]`);
    await page.waitForSelector('.ws-mtg-detail[data-panel="notes"] .ws-md h3');
    await page.waitForSelector('.ws-mtg-detail[data-panel="transcript"] #meeting-line-3');
    assert(await page.locator('.ws-mtg-head').count() === 1, 'one header');
    assert(await page.locator('.ws-pane:has(.ws-dock-tab[data-tab="mtg-transcript"]) .ws-mtg-head').count() === 1, 'above the first section with a meeting tab');
    await shot(page, 'dark-1000-meetings-sections');
    // In that narrow section the tab below the header keeps its room.
    const room = await page.evaluate(() => document.querySelector('.ws-pane:has(.ws-mtg-head) > .ws-pane-body').clientHeight);
    assert(room >= 200, `the tab below the header keeps its room: ${room}px`);
    // There the title row's actions and when and the people stay inside the section.
    const narrow = await headerFits(page, 'narrow section');
    assert(narrow.pane <= 360, `the header's section is ${narrow.pane}px wide`);
    // Three sections are wider than the window: the row scrolls sideways and an update (a minute
    // tick, a tab chosen) keeps its place.
    const left = await page.evaluate(() => { const row = document.querySelector('.ws-dock[data-page="meetings"]'); row.scrollLeft = row.scrollWidth; return row.scrollLeft; });
    assert(left > 0, `the row scrolls sideways: ${left}`);
    await page.evaluate(() => window.__workspace.render());
    assert(await page.evaluate(() => document.querySelector('.ws-dock[data-page="meetings"]').scrollLeft) === left, 'a render keeps the row’s scroll');
    await page.locator('.ws-dock-tab[data-tab="mtg-tasks"]').dispatchEvent('click');
    await page.waitForSelector('.ws-mtg-detail[data-panel="tasks"]');
    assert(await page.evaluate(() => document.querySelector('.ws-dock[data-page="meetings"]').scrollLeft) === left, 'a tab chosen keeps the row’s scroll');
    // A meeting waiting for notes in the same narrow section: its header stays inside it too.
    await select(page, 'mtg-roadmap');
    await headerFits(page, 'narrow section, Roadmap review');
    await shot(page, 'dark-1000-meetings-sections-make-notes');
    assert(errors.length === 0, errors.join('\n'));
  });
  await context.close().catch(() => {});

  // Knowledge (`obsidian` 1.3.0) sync on Meetings: pre-notes queue & Make notes card, ready pill
  // popover, saving notes + raw_inbox transcript, and opening the normalized page route in Knowledge.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings', meetings: true, tasks: true });
    await check('meetings Knowledge sync: pre-notes queue, Make notes card, ready pill save & Open deep link', async () => {
      await page.evaluate(() => window.__enableObsidianMock());
      await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="obsidian"]', { timeout: 8000 });
      await select(page, 'mtg-roadmap', 'all');
      await page.waitForSelector('.ws-kn-menu > summary.ws-kn-pill');
      // Pre-notes Make notes form shows the Knowledge sync card with Twin v2 vault options.
      await page.waitForSelector('.ws-make-kn-card [name="knowledgeSync"]');
      const makeVaultText = await page.locator('.ws-make-kn-card [name="knowledgeVault"]').innerText();
      assert(makeVaultText.includes('My AI Twin') && makeVaultText.includes('Client Engagements'), makeVaultText);
      await noOverflow(page, 'meetings Make notes Knowledge card');
      await shot(page, 'dark-1440-meetings-make-notes-knowledge');

      // Ready meeting: Add to Knowledge popover → Save notes & transcript → In My AI Twin → Open in Knowledge.
      await select(page, 'mtg-parnell', 'all');
      await page.waitForSelector('.ws-kn-menu > summary.ws-kn-pill-ready:has-text("Add to Knowledge")');
      await page.click('.ws-kn-menu > summary.ws-kn-pill-ready');
      await page.waitForSelector('.ws-kn-menu[open] .ws-kn-pop [data-action="meeting-kn-save"][data-vault="my-ai-twin"]');
      await shot(page, 'dark-1440-meetings-kn-popover');
      await page.click('.ws-kn-menu[open] [data-action="meeting-kn-save"][data-vault="my-ai-twin"]');
      await page.waitForSelector('.ws-kn-menu > summary.ws-kn-pill-saved:has-text("In My AI Twin")');
      await page.waitForSelector('.ws-kn-banner:has-text("Saved in My AI Twin")');
      const knCalls = await page.evaluate(() => window.__pluginCalls.filter(c => c.id === 'obsidian' && c.command === 'save_minutes'));
      assert(knCalls.length === 1 && knCalls[0].args?.transcriptMode === 'raw_link', JSON.stringify(knCalls));
      await noOverflow(page, 'meetings saved Knowledge banner');
      await shot(page, 'dark-1440-meetings-kn-saved');

      // Clicking Open in Knowledge strips `knowledge/` (`pagesDir`) so the plugin frame gets `notes/...`.
      await page.click('.ws-kn-banner [data-action="meeting-kn-open"]');
      await page.waitForFunction(() => location.hash.startsWith('#/p/obsidian/knowledge/my-ai-twin/pages/notes%2F'));
      const knFrame = page.frameLocator('iframe[data-plugin-frame="obsidian"]');
      await knFrame.locator('#kn-route').waitFor();
      const gotRoute = await knFrame.locator('#kn-route').innerText();
      assert(gotRoute.startsWith('my-ai-twin/pages/notes%2F') && !gotRoute.includes('knowledge'), gotRoute);
      assert(errors.length === 0, errors.join('\n'));
    });
    await context.close().catch(() => {});
  }

  // Catching up on meetings Connect missed (docs/superpowers/specs/2026-12-09-missed-meetings-catch-up-design.md):
  // the catch-up line, Choose notes and the picker, closing the line, and Check now for a meeting
  // Connect never checked.
  for (const [theme, width, height] of [['dark', 1440, 900], ['light', 1000, 760]]) {
    const tag = `${theme}-${width}`;
    const { page, context, errors } = await open({ theme, width, height, hash: '#/meetings', meetings: 'catch-up' });
    await check(`${tag}: catch-up line → Choose notes → the picker sends the ticked meeting; ✕ stays closed; Check now`, async () => {
      await page.waitForSelector('.ws-mtg-catchup');
      const line = await page.locator('.ws-mtg-catchup').innerText();
      assert(/Connect was off .+ · found transcripts for 2 of 3 meetings/.test(line), line);
      await noOverflow(page, `${tag} catch-up line`);
      // Its buttons keep their width: none clipped, none over another.
      const boxes = await page.locator('.ws-mtg-catchup > .ws-btn').evaluateAll(bs => bs.map(b => { const r = b.getBoundingClientRect(); return { left: r.left, right: r.right, clipped: b.scrollWidth > b.clientWidth + 1 }; }));
      assert(boxes.length === 2 && !boxes.some(b => b.clipped) && boxes[0].right <= boxes[1].left, `the line's buttons: ${JSON.stringify(boxes)}`);
      await shot(page, `${tag}-meetings-catchup-line`);
      // With Knowledge on, the picker asks which vault the notes go to.
      await page.evaluate(() => window.__enableObsidianMock());
      await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="obsidian"]', { timeout: 8000 });
      // Choose notes: the two missed transcripts ticked, the rest listed below.
      await page.click('.ws-mtg-catchup [data-action="meeting-choose-notes"]');
      await page.waitForSelector(`${dialog} .ws-mtg-picker`);
      // The vault is Connect's own select in the theme's input colours, in view under the list
      // that scrolls, and nothing scrolls sideways.
      const vault = await page.evaluate(sel => {
        const s = document.querySelector(sel);
        if (!s) return null;
        const probe = document.createElement('span');
        probe.style.background = 'var(--ws-input)';
        s.parentElement.append(probe);
        const want = getComputedStyle(probe).backgroundColor;
        probe.remove();
        const list = document.querySelector('.ws-modal[open] .ws-mtg-pick-list');
        return { appearance: getComputedStyle(s).appearance, bg: getComputedStyle(s).backgroundColor, want, bottom: s.getBoundingClientRect().bottom, footer: document.querySelector('.ws-modal[open] .ws-modal-footer').getBoundingClientRect().top, sideways: list.scrollWidth - list.clientWidth, options: [...s.options].map(o => o.textContent) };
      }, `${dialog} .ws-mtg-pick-vault .ws-select-wrap > select.ws-select[name="vault"]`);
      assert(vault && vault.appearance === 'none' && vault.bg === vault.want, `the vault select: ${JSON.stringify(vault)}`);
      assert(vault.bottom <= vault.footer && vault.sideways <= 0, `the vault select's place: ${JSON.stringify(vault)}`);
      assert(vault.options.includes('My AI Twin'), JSON.stringify(vault.options));
      const ticked = await page.locator(`${dialog} input[name="pick"]:checked`).evaluateAll(xs => xs.map(x => x.value).sort());
      assert(JSON.stringify(ticked) === JSON.stringify(['mtg-missed-budget', 'mtg-missed-design']), JSON.stringify(ticked));
      assert(await page.locator(`${dialog} fieldset[data-group="earlier"] input[name="pick"]`).count() >= 1, 'earlier transcripts without notes are listed');
      assert((await page.locator(submit).innerText()).trim() === 'Make notes for 2', await page.locator(submit).innerText());
      await noOverflow(page, `${tag} Make notes for… picker`);
      await dialogShot(page, `${tag}-meetings-picker`);
      // None in the group: nothing to make. Ticking one: Make notes for 1.
      await page.click(`${dialog} fieldset[data-group="missed"] [data-action="meeting-picker-none"]`);
      await page.waitForFunction(sel => document.querySelector(sel)?.disabled === true, submit);
      await page.check(`${dialog} input[name="pick"][value="mtg-missed-design"]`);
      await page.waitForFunction(sel => document.querySelector(sel)?.textContent.trim() === 'Make notes for 1', submit);
      const before = (await calls(page, 'meeting_notes')).length;
      await page.click(submit);
      await page.waitForSelector(dialog, { state: 'detached' });
      await page.waitForFunction(n => window.__bridgeCalls.filter(([o]) => o === 'meeting_notes').length > n, before);
      const made = (await calls(page, 'meeting_notes')).slice(before);
      assert(made.length === 1 && made[0].meetingId === 'mtg-missed-design' && made[0].batch === true && !('knowledgeVault' in made[0]), JSON.stringify(made));
      // ✕: the line goes, and stays gone after a reload.
      await page.click('.ws-mtg-catchup [data-action="meeting-gap-close"]');
      await page.waitForSelector('.ws-mtg-catchup', { state: 'detached' });
      await page.reload();
      await page.waitForSelector('.ws-dock[data-page="meetings"]');
      await settled(page);
      assert(await page.locator('.ws-mtg-catchup').count() === 0, 'the closed line stays closed after a reload');
      // A meeting Connect never checked: Check now on its row and in its tab, which asks Teams.
      await filterSwitch(page, 'meeting-show-none');
      await page.waitForSelector(`${row('mtg-unchecked')}`);
      await select(page, 'mtg-unchecked');
      await page.waitForSelector('.ws-mtg-explain:has-text("Connect wasn’t watching when this meeting ended")');
      await noOverflow(page, `${tag} never-checked meeting`);
      await shot(page, `${tag}-meetings-unchecked`);
      const asks = (await calls(page, 'meeting_check')).length;
      await page.click('.ws-mtg-explain [data-action="meeting-check"]');
      await page.waitForFunction(n => window.__bridgeCalls.filter(([o]) => o === 'meeting_check').length > n, asks);
      assert((await lastCall(page, 'meeting_check')).meetingId === 'mtg-unchecked', JSON.stringify(await lastCall(page, 'meeting_check')));
      assert(errors.length === 0, errors.join('\n'));
    });
    await context.close().catch(() => {});
  }

  await recordingChecks();
  // Meeting recording, once: the live lines in the meeting's Transcript tab and in the top bar's
  // popover, the header chip's Stop and its clock. The recorder's state is the mock's
  // (`window.__recorder`); the lines come as native sends them (`recording:live`).
  async function recordingChecks() {

    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-parnell/transcript', meetings: true, localPrefs: { 'codemie.recording.setup': '1' } });
    const text = (pg, selector) => pg.locator(selector).first().innerText();
    const shots = process.env.RECORDING_SHOTS || OUT;
    const snap = async name => { await page.evaluate(() => document.querySelectorAll('.ws-toast').forEach(t => t.remove())); await page.screenshot({ path: `${shots}/${name}.png` }); };
    await check('recording: live lines in the Transcript tab and the popover, the top bar’s Stop and the chip’s clock', async () => {
      await page.waitForSelector('.ws-dock[data-page="meetings"]');
      assert(await page.locator('.rec-head-chip, .rec-live').count() === 0, 'nothing of it before the recording');
      const since = Math.floor(Date.now() / 1000) - 754;
      const stamp = '2026-12-12_090000';
      const lines = [
        { n: 0, who: 'Hannah Lee', text: 'Thanks for joining. Let’s start with the partnership terms.', at: 12 },
        { n: 1, who: 'You', text: 'Sounds good. I have the draft open.', at: 21 },
        { n: 2, who: 'Hannah Lee', text: 'Then the pricing sheet comes first.', at: 30 },
      ];
      await page.evaluate(([since, stamp, lines]) => {
        window.__liveRead['mtg-parnell'] = { stamp, lines };
        window.__recorder({ state: 'recording', stamp, meetingId: 'mtg-parnell', since, live: { mode: 'live' } }, 'mtg-parnell');
      }, [since, stamp, lines]);
      await page.waitForSelector('.rec-head-chip');
      await page.waitForSelector('[data-live-lines="mtg-parnell"] .rec-live-line');
      const shown = await page.locator('[data-live-lines="mtg-parnell"] .rec-live-line .ws-mtg-line-body p').allInnerTexts();
      assert(shown.length === 3 && shown[2].includes('pricing sheet'), JSON.stringify(shown));
      assert((await text(page, '.rec-live-status')).includes('Live'), await text(page, '.rec-live-status'));
      await snap('task-89-chip');
      await snap('task-89-transcript-live');
      // A new line arrives with no reload: in the tab and in the popover.
      await page.evaluate(([stamp]) => window.__emitNative('recording:live', { meetingId: 'mtg-parnell', stamp, lines: [{ n: 3, who: 'You', text: 'Agreed, I will send it Friday.', at: 41 }] }), [stamp]);
      await page.waitForFunction(() => document.querySelectorAll('[data-live-lines] .rec-live-line').length === 4);
      assert((await page.locator('[data-live-lines] .rec-live-line').last().innerText()).includes('send it Friday'), 'the newest is last');
      await page.click('.rec-pop > summary');
      await page.waitForSelector('.rec-pop[open] .rec-pop-line');
      await page.evaluate(([stamp]) => window.__emitNative('recording:live', { meetingId: 'mtg-parnell', stamp, lines: [{ n: 4, who: 'Hannah Lee', text: 'Good, then we are done.', at: 50 }, { n: 5, who: 'You', text: 'Thanks everyone.', at: 55 }] }), [stamp]);
      await page.waitForFunction(() => document.querySelectorAll('.rec-pop[open] .rec-pop-line').length === 3);
      const pop = await page.locator('.rec-pop[open] .rec-pop-line p').allInnerTexts();
      assert(pop.length === 3 && pop[0].includes('send it Friday') && pop[2].includes('Thanks everyone'), JSON.stringify(pop));
      assert(await page.locator('.rec-pop[open]').count() === 1, 'the popover stays open as lines arrive');
      await snap('task-89-popover-live');
      await page.click('.rec-pop > summary');
      // The box keeps its newest line in view across a render (every minute, every change), and
      // its place when the person scrolled up.
      const more = Array.from({ length: 8 }, (_, i) => ({ n: 6 + i, who: i % 2 ? 'You' : 'Hannah Lee', text: `Another point number ${i} on the list.`, at: 60 + i * 5 }));
      await page.evaluate(([stamp, more]) => window.__emitNative('recording:live', { meetingId: 'mtg-parnell', stamp, lines: more }), [stamp, more]);
      await page.waitForFunction(() => document.querySelectorAll('[data-live-lines] .rec-live-line').length > 6);
      const box = () => page.evaluate(() => { const b = document.querySelector('[data-live-lines]'); return { top: b.scrollTop, end: b.scrollHeight - b.clientHeight, count: b.querySelectorAll('.rec-live-line').length }; });
      const render = async () => { await page.evaluate(([since, stamp]) => window.__recorder({ state: 'recording', stamp, meetingId: 'mtg-parnell', since, live: { mode: 'live' } }, 'mtg-parnell'), [since, stamp]); await page.waitForTimeout(400); };
      const say = async n => { await page.evaluate(([stamp, n]) => window.__emitNative('recording:live', { meetingId: 'mtg-parnell', stamp, lines: [{ n, who: 'You', text: `Newest ${n}.`, at: 200 + n }] }), [stamp, n]); await page.waitForFunction(n => [...document.querySelectorAll('[data-live-lines] .rec-live-line')].some(l => l.innerText.includes(`Newest ${n}.`)), n); };
      await page.evaluate(() => { const b = document.querySelector('[data-live-lines]'); b.scrollTop = b.scrollHeight; });
      await render();
      let b = await box();
      assert(b.end > 0 && Math.abs(b.top - b.end) < 4, 'after a render the box is at its newest line ' + JSON.stringify(b));
      await say(20);
      b = await box();
      assert(Math.abs(b.top - b.end) < 4, 'the new line is in view ' + JSON.stringify(b));
      await page.evaluate(() => { document.querySelector('[data-live-lines]').scrollTop = 60; });
      await render();
      b = await box();
      assert(Math.abs(b.top - 60) < 4, 'a render keeps the place ' + JSON.stringify(b));
      await say(21);
      b = await box();
      assert(Math.abs(b.top - 60) < 4, 'scrolled up stays where it was ' + JSON.stringify(b));
      // Past the newest 200 lines: read up, the person's line stays put as new ones come (lines
      // no longer leave the top under them), through a render too.
      await page.evaluate(() => { const b = document.querySelector('[data-live-lines]'); b.scrollTop = b.scrollHeight; });
      const many = Array.from({ length: 210 }, (_, i) => ({ n: 22 + i, who: i % 2 ? 'You' : 'Hannah Lee', text: `Long call line ${i}.`, at: 300 + i }));
      await page.evaluate(([stamp, many]) => window.__emitNative('recording:live', { meetingId: 'mtg-parnell', stamp, lines: many }), [stamp, many]);
      await page.waitForFunction(() => !!document.querySelector('[data-live-lines] .rec-live-earlier'));
      const topRow = () => page.evaluate(() => {
        const b = document.querySelector('[data-live-lines]');
        const t = b.getBoundingClientRect().top;
        const r = [...b.querySelectorAll('[data-live-n]')].find(x => x.getBoundingClientRect().bottom > t);
        return r ? { n: r.dataset.liveN, at: Math.round(r.getBoundingClientRect().top - t), first: b.querySelector('[data-live-n]').dataset.liveN } : null;
      });
      await page.evaluate(() => { const b = document.querySelector('[data-live-lines]'); b.scrollTop = Math.round(b.scrollHeight / 3); });
      const reading = await topRow();
      for (const n of [232, 233, 234]) await say(n);
      let still = await topRow();
      assert(reading && still && reading.n === still.n && Math.abs(reading.at - still.at) <= 1 && reading.first === still.first, `the line read moved as new ones came: ${JSON.stringify({ reading, still })}`);
      await render();
      still = await topRow();
      assert(still && reading.n === still.n && Math.abs(reading.at - still.at) <= 1, `the line read moved in a render: ${JSON.stringify({ reading, still })}`);
      await page.evaluate(() => { const b = document.querySelector('[data-live-lines]'); b.scrollTop = b.scrollHeight; });
      // The clock in the header ticks with the top bar's.
      const clocks = () => page.evaluate(() => [...document.querySelectorAll('[data-rec-clock]')].map(e => e.textContent));
      const before = await clocks();
      assert(before.length === 2 && before[0] === before[1], JSON.stringify(before));
      await page.waitForFunction(b => document.querySelector('[data-rec-clock]').textContent !== b, before[0]);
      const after = await clocks();
      assert(after[0] === after[1] && after[0] !== before[0], JSON.stringify([before, after]));
      // Paused while sharing, then busy, then after the call.
      for (const [live, words, name] of [[{ mode: 'paused', why: 'sharing' }, 'Paused while you share', 'task-89-transcript-paused'], [{ mode: 'paused', why: 'busy' }, 'is busy', null], [{ mode: 'after' }, 'Transcript after the call', null]]) {
        await page.evaluate(([live, since, stamp]) => window.__recorder({ state: 'recording', stamp, meetingId: 'mtg-parnell', since, live }, 'mtg-parnell'), [live, since, stamp]);
        await page.waitForFunction(w => document.querySelector('.rec-live-status')?.textContent.includes(w), words);
        if (name) await snap(name);
      }
      assert(await page.locator('[data-live-lines]').count() === 0, 'no lines when the transcript comes after the call');
      // No Stop in the header: the top bar's Stop ends it.
      assert(await page.locator('.rec-head-chip [data-action="rec-stop"]').count() === 0, 'no second Stop in the header');
      const stops = (await calls(page, 'recording_act')).length;
      await page.click('.rec-pill-stop[data-action="rec-stop"]');
      await page.waitForFunction(n => window.__bridgeCalls.filter(([o]) => o === 'recording_act').length > n, stops);
      assert((await lastCall(page, 'recording_act')).action === 'stop', JSON.stringify(await lastCall(page, 'recording_act')));
      await page.waitForFunction(() => !document.querySelector('.rec-head-chip') && !document.querySelector('.rec-live'));
      assert(errors.length === 0, errors.join('\n'));
    });
    // C-I1: a meeting Teams has no transcript of, recorded on this computer: its tabs show the
    // live lines, then how far the transcription is, then a failure and Retry. An ad-hoc call
    // never says it waits for Teams.
    await check('recording: a meeting without a Teams transcript shows its recording, progress, failure and Retry', async () => {
      const stamp = '2026-12-12_100000';
      const since = Math.floor(Date.now() / 1000) - 300;
      await page.evaluate(([since, stamp]) => {
        window.__recPart('mtg-sprint', stamp, { start: since, state: 'recording' });
        window.__liveRead['mtg-sprint'] = { stamp, lines: [{ n: 0, who: 'Priya Shah', text: 'Let us plan the sprint.', at: 5 }] };
        window.__recorder({ state: 'recording', stamp, meetingId: 'mtg-sprint', since, live: { mode: 'live' } }, 'mtg-sprint');
        location.hash = '#/meetings/mtg-sprint/transcript';
      }, [since, stamp]);
      await page.waitForSelector('[data-live-lines="mtg-sprint"] .rec-live-line');
      const pageText = () => page.locator('.ws-dock[data-page="meetings"]').innerText();
      assert(!(await pageText()).includes('Teams is still preparing'), 'no Teams explainer while it records');
      await snap('rec-no-teams-live');
      // Stopped: the final pass runs.
      await page.evaluate(([stamp]) => {
        window.__recPart('mtg-sprint', stamp, { state: 'transcribing', end: Math.floor(Date.now() / 1000) });
        window.__recorder({ state: 'transcribing', stamp, meetingId: 'mtg-sprint', progress: 0.4 }, 'mtg-sprint');
      }, [stamp]);
      await page.waitForFunction(() => document.querySelector('.rec-part-busy')?.textContent.includes('40%'));
      await page.waitForFunction(() => [...document.querySelectorAll('.ws-mtg-row[data-id="mtg-sprint"]')].some(r => r.textContent.includes('Transcribing 40%')));
      await snap('rec-no-teams-transcribing');
      // Failed: Retry queues it again.
      await page.evaluate(([stamp]) => {
        window.__recPart('mtg-sprint', stamp, { state: 'failed', error: { code: 'speech_failed', message: 'The speech library stopped.' } });
        window.__recorder({ state: 'idle' }, null);
      }, [stamp]);
      await page.waitForSelector('[data-action="meeting-rec-retry"]');
      assert((await page.locator('.ws-mtg-row[data-id="mtg-sprint"]').first().innerText()).includes('Transcription failed'), 'the row says it failed');
      await snap('rec-no-teams-failed');
      await page.click('[data-action="meeting-rec-retry"]');
      await page.waitForFunction(() => window.__bridgeCalls.some(([o]) => o === 'meeting_recording_retry'));
      const retried = await lastCall(page, 'meeting_recording_retry');
      assert(retried.meetingId === 'mtg-sprint' && retried.stamp === stamp, JSON.stringify(retried));
      await page.waitForFunction(() => document.querySelector('.rec-part-busy'));
      // An ad-hoc call being transcribed.
      await page.evaluate(() => window.__recPart('call:2026-12-12_110000', '2026-12-12_110000', { state: 'transcribing' }));
      const adhoc = '.ws-mtg-row[data-id="call:2026-12-12_110000"]';
      await page.waitForSelector(adhoc);
      assert(!(await page.locator(adhoc).first().innerText()).includes('Waiting for Teams'), await page.locator(adhoc).first().innerText());
      await page.click(adhoc);
      await page.click('[data-action="dock-tab"][data-tab="mtg-notes"]');
      await page.waitForFunction(() => document.querySelector('.ws-mtg-head h2')?.textContent.includes('Call with Hannah Lee'));
      await page.waitForSelector('.rec-part-busy');
      const text = await pageText();
      assert(!text.includes('Waiting for Teams') && !text.includes('Teams is still preparing'), 'an ad-hoc call never waits for Teams');
      await snap('rec-adhoc-transcribing');
      assert(errors.length === 0, errors.join('\n'));
    });
    await context.close().catch(() => {});

    // A Record button people find (spec addendum 2026-12-13): the labelled button and its menu,
    // the one-time hint, the Meetings header's Record a call, and Record now into a new ad-hoc
    // call. Both themes at 1000 and 1440 px; the top bar keeps the word Record and never
    // overflows. Screenshots in `recording/`, named `<what>-<theme>-<width>`.
    const recShots = `${(process.env.RECORDING_SHOTS || OUT).replace(/\/$/, '')}/recording`;
    const HINT = 'New: record any call from here: Zoom, Google Meet, Teams.';
    /** Nothing leaves the window or the top bar, the right group doesn't run into the centre
     *  control, the word Record shows whole, and the hint (when there) stays in the window. */
    const fits = async (pg, what) => {
      const fit = await pg.evaluate(() => {
        const bar = document.querySelector('.ws-topbar');
        const box = bar.getBoundingClientRect();
        const right = document.querySelector('.ws-topbar-right').getBoundingClientRect();
        const ctl = document.querySelector('.ws-topbar > .rec-ctl, .ws-topbar > .rec-ctl-wrap')?.getBoundingClientRect();
        const word = document.querySelector('.rec-mic-label > span');
        const hint = document.querySelector('.rec-hint')?.getBoundingClientRect();
        const panes = [...document.querySelectorAll('.ws-main, .ws-mtg-list, .ws-mtg-detail, .ws-mtg-list-body')].filter(el => el.clientWidth > 0);
        return {
          page: document.documentElement.scrollWidth - window.innerWidth,
          bar: bar.scrollWidth - bar.clientWidth,
          panes: Math.max(0, ...panes.map(el => el.scrollWidth - el.clientWidth)),
          outside: [...document.querySelectorAll('.ws-topbar-right > *')].filter(el => { const r = el.getBoundingClientRect(); return r.width && (r.left < box.left || r.right > box.right + 0.5); }).length,
          overlap: !!ctl && ctl.width > 0 && ctl.right > right.left - 4,
          clipped: !!word && (word.offsetWidth === 0 || word.scrollWidth > word.clientWidth),
          hint: !!hint && (hint.left < 0 || hint.right > window.innerWidth),
        };
      });
      assert(fit.page <= 0 && fit.bar <= 0 && fit.panes <= 0 && !fit.outside && !fit.overlap && !fit.clipped && !fit.hint, `${what}: ${JSON.stringify(fit)}`);
    };
    for (const theme of ['dark', 'light']) {
      for (const width of [1000, 1440]) {
        const tag = `${theme}-${width}`;
        const { page: pg, context: ctx, errors: errs } = await open({ theme, width, height: 900, hash: '#/meetings/mtg-parnell/notes', meetings: true, localPrefs: { 'codemie.recording.setup': '1' } });
        const shoot = async name => { await pg.evaluate(() => document.querySelectorAll('.ws-toast').forEach(t => t.remove())); await pg.screenshot({ path: `${recShots}/${name}-${tag}.png` }); };
        const flag = () => pg.evaluate(() => localStorage.getItem('codemie.recording.hint'));
        await check(`recording: the labelled Record button, its menu and hint, Record a call, Record now (${tag})`, async () => {
          await pg.waitForSelector('.ws-dock[data-page="meetings"] .ws-mtg-head');
          assert(await pg.locator('.rec-mic-label, .rec-hint, [data-action="rec-record-any"]').count() === 0, 'nothing of it with the feature off');
          // The feature on and nothing records: the labelled button and, the first time, its hint.
          await pg.evaluate(() => window.__recorder({ state: 'idle' }, null));
          await pg.waitForSelector('.ws-topbar-right .rec-mic-label');
          assert((await pg.locator('.rec-mic-label').innerText()).trim() === 'Record', await pg.locator('.rec-mic-label').innerText());
          await pg.waitForSelector('.rec-hint');
          const hint = await pg.locator('.rec-hint').innerText();
          assert(hint.includes(HINT) && hint.includes('Got it'), hint);
          await fits(pg, 'with the hint');
          await shoot('record-hint');
          // A dialog over the page: the hint waits under it, and comes back when it closes.
          await pg.click('[data-menu="meetings-more"] > summary');
          await pg.click('[data-menu="meetings-more"] [data-action="meeting-import"]');
          await pg.waitForSelector('.ws-modal[open]');
          assert(!(await pg.locator('.rec-hint').isVisible()), 'no hint over a dialog');
          await pg.keyboard.press('Escape');
          await pg.waitForSelector('.ws-modal[open]', { state: 'detached' });
          await pg.waitForSelector('.rec-hint', { state: 'visible' });
          assert(await flag() === null, 'a dialog doesn’t count as seeing the hint');
          // Got it: the hint goes and the flag is saved.
          await pg.click('.rec-hint [data-action="rec-hint-dismiss"]');
          await pg.waitForSelector('.rec-hint', { state: 'detached' });
          assert(await flag() === '1', 'Got it saves the flag');
          await fits(pg, 'idle');
          await shoot('record-button-idle');
          // Opening the menu counts as seeing the hint too.
          await pg.evaluate(() => { localStorage.removeItem('codemie.recording.hint'); window.__refresh(); });
          await pg.waitForSelector('.rec-hint');
          await pg.click('.rec-mic-label');
          await pg.waitForSelector('.rec-mic-menu[open] .rec-mic-panel');
          // (The details' toggle event comes a moment after the click.)
          await pg.waitForSelector('.rec-hint', { state: 'detached', timeout: 2000 }).catch(() => {});
          assert(await pg.locator('.rec-hint').count() === 0, `the hint goes as the menu opens ${JSON.stringify({ flag: await flag(), errs })}`);
          assert(await flag() === '1', 'opening the menu saves the flag');
          // Record now first, then Record next Teams call, Teams meetings today, settings.
          const items = await pg.locator('.rec-mic-menu[open] .rec-mic-panel > :is(.ws-menu-item, .ws-menu-label, .rec-menu-meeting)').allInnerTexts();
          assert(items[0].includes('Record now') && items[0].includes('Any call, or a meeting in the room'), JSON.stringify(items));
          assert(items[1].includes('Record next Teams call') && items.at(-1).includes('Recording settings'), JSON.stringify(items));
          const teams = items.findIndex(t => t.includes('Teams meetings today'));
          assert(teams === -1 || (teams === 2 && items.length > 4), JSON.stringify(items));
          const panel = await pg.evaluate(() => { const r = document.querySelector('.rec-mic-menu[open] .rec-mic-panel').getBoundingClientRect(); return { left: r.left, right: r.right, width: window.innerWidth }; });
          assert(panel.left >= 0 && panel.right <= panel.width, `the menu leaves the window ${JSON.stringify(panel)}`);
          await fits(pg, 'menu open');
          await shoot('record-menu-open');
          await pg.click('.rec-mic-label');
          await pg.waitForSelector('.rec-mic-menu[open]', { state: 'detached' });
          // Record a call in the Meetings list's header, beside the title and inside the list; the
          // narrow list at 1000 px keeps only its dot, with the tooltip.
          const head = '.ws-mtg-list-head [data-action="rec-record-any"]';
          assert(await pg.locator('.ws-mtg-head [data-action="rec-record-any"]').count() === 0, 'not on the meeting’s own header');
          assert(await pg.locator(head).getAttribute('title') === 'Record a call', await pg.locator(head).getAttribute('title'));
          const place = await pg.evaluate(sel => {
            const b = document.querySelector(sel).getBoundingClientRect();
            const row = document.querySelector('.ws-mtg-list-head').getBoundingClientRect();
            const h1 = document.querySelector('.ws-mtg-list-title h1').getBoundingClientRect();
            const label = document.querySelector(`${sel} .rec-call-label`);
            return { inside: b.left >= row.left && b.right <= row.right - 1, clear: h1.right <= b.left, label: label.offsetWidth > 0 && label.scrollWidth <= label.clientWidth, width: Math.round(b.width) };
          }, head);
          assert(place.inside && place.clear, `Record a call leaves the list's header or runs into the title ${JSON.stringify(place)}`);
          assert(width >= 1440 ? place.label : !place.label && place.width <= 28, `${width >= 1440 ? 'the full label' : 'only the dot'} ${JSON.stringify(place)}`);
          await fits(pg, 'Meetings header');
          await shoot('meetings-record-a-call');
          // The widest top bar: a Teams call in the centre beside the labelled button, from the
          // narrowest window up (the sync text gives way first).
          await pg.evaluate(() => window.__recorder({ state: 'idle', call: { stamp: '2026-12-13_140000', started: Math.floor(Date.now() / 1000) - 60, title: 'Weekly product and engineering sync for the whole team', people: [] } }, null));
          await pg.waitForSelector('.ws-topbar > .rec-ctl');
          await shoot('record-button-call');
          // In a Teams call the menu records it (Record this call, as the tray), never "next".
          await pg.click('.rec-mic-label');
          await pg.waitForSelector('.rec-mic-menu[open] .rec-mic-panel');
          const inCall = await pg.locator('.rec-mic-menu[open] .rec-mic-panel > .ws-menu-item').allInnerTexts();
          assert(inCall[0].includes('Record now') && inCall[1].includes('Record this call') && !inCall.some(t => t.includes('Record next Teams call')), JSON.stringify(inCall));
          await pg.click('.rec-mic-label');
          await pg.waitForSelector('.rec-mic-menu[open]', { state: 'detached' });
          for (const w of [1000, 1100, 1200, 1320, 1440]) {
            await pg.setViewportSize({ width: w, height: 900 });
            await pg.waitForTimeout(50);
            await fits(pg, `a Teams call at ${w} px`);
          }
          await pg.setViewportSize({ width, height: 900 });
          await pg.evaluate(() => window.__recorder({ state: 'idle' }, null));
          await pg.waitForSelector('.ws-topbar > .rec-ctl', { state: 'detached' });
          // Record now (from the menu at 1000 px, from the list's header at 1440) while a meeting is on
          // and Connect can't tell which call this is: nothing starts, the window asks.
          const start = Math.floor(Date.now() / 1000) - 5 * 60;
          await pg.evaluate(at => { window.__recChoose = { call: 'Zoom call', meetings: [{ id: 'evt-design', title: 'Design review', start: at, end: at + 1800 }] }; }, start);
          const before = (await calls(pg, 'recording_act')).length;
          if (width < 1440) {
            await pg.click('.rec-mic-label');
            await pg.click('.rec-mic-menu[open] [data-action="rec-record-any"]');
          } else {
            await pg.click(head);
          }
          await pg.waitForSelector('.rec-choose-modal[open]');
          assert(JSON.stringify(await lastCall(pg, 'recording_act')) === '{"action":"record_any"}', JSON.stringify(await lastCall(pg, 'recording_act')));
          assert(await pg.locator('.rec-pill').count() === 0, 'nothing records while it asks');
          const asked = await pg.locator('.rec-choose-modal').innerText();
          assert(asked.includes('What are you recording?') && asked.includes('Design review') && asked.includes('· on your calendar') && asked.includes('A new call') && asked.includes('Saved as “Zoom call”'), asked);
          const sizes = await pg.evaluate(() => [...document.querySelectorAll('.rec-choose-modal .rec-choice')].map(b => ({ fits: b.scrollWidth <= b.clientWidth + 1, h: Math.round(b.getBoundingClientRect().height) })));
          assert(sizes.length === 2 && sizes.every(x => x.fits && x.h >= 44), JSON.stringify(sizes));
          // (The dialog fades in.)
          await pg.waitForFunction(() => document.getAnimations().every(a => a.playState !== 'running'), null, { timeout: 2000 }).catch(() => {});
          await pg.waitForTimeout(150);
          await shoot('record-any-choose');
          // A new call, picked: native records at once into a new ad-hoc meeting named after Zoom.
          await pg.click('.rec-choose-modal [data-action="rec-choose"][data-new]');
          await pg.waitForSelector('.rec-choose-modal', { state: 'detached' });
          await pg.waitForFunction(n => window.__bridgeCalls.filter(([o]) => o === 'recording_act').length > n + 1, before);
          assert(JSON.stringify(await lastCall(pg, 'recording_act')) === '{"action":"record_any","asNew":true}', JSON.stringify(await lastCall(pg, 'recording_act')));
          await pg.waitForSelector('.ws-topbar .rec-pill');
          assert(await pg.locator('.rec-pill').getAttribute('aria-label') === 'Recording Zoom call · 14:05', await pg.locator('.rec-pill').getAttribute('aria-label'));
          if (width >= 1440) assert((await pg.locator('.rec-pill-title').innerText()) === 'Zoom call · 14:05', await pg.locator('.rec-pill-title').innerText());
          assert(await pg.locator('.rec-mic-label').count() === 0 && await pg.locator('.rec-mic .rec-mic-dot-red').count() === 1, 'the icon with its red dot while it records');
          assert(await pg.locator('[data-action="rec-record-any"]').count() === 0, 'no Record a call while it records');
          await fits(pg, 'recording');
          await shoot('record-any-recording');
          // Open meeting: the new call's page. The popover and the page speak of the call, not of
          // Teams: Record now records any app.
          await pg.click('.rec-pop > summary');
          const pop = await pg.locator('.rec-pop[open] .rec-pop-panel').innerText();
          assert(pop.includes('Muting in the call app isn’t followed') && !pop.includes('Teams'), pop);
          await pg.click('.rec-pop[open] [data-action="rec-open-meeting"]');
          await pg.waitForFunction(() => document.querySelector('.ws-mtg-head h2')?.textContent.includes('Zoom call · 14:05'));
          const when = await pg.locator('.ws-mtg-head .ws-mtg-when').innerText();
          assert(when.endsWith('· Call') && !when.includes('Teams'), when);
          assert(errs.length === 0, errs.join('\n'));
        });
        await ctx.close().catch(() => {});
      }
    }
  }
}
