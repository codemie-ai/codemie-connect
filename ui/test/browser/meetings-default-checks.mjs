// Browser checks of Default's Meetings page: the original sections (the list, Notes, Transcript,
// Tasks and Files, each of which can be moved), adapted from the original app's checks (ea5d251),
// run by workspace-e2e.mjs with its MOCKED native bridge after Compact's (meetings-checks.mjs).
// Then what the two views share and keep apart (spec 2026-11-30-default-view-parity-design.md
// § 5): the links, opening, a change of view around an unsaved edit, and tasks accepted through
// the active task provider. Both themes; 1440, 1000 and 1680 px; no horizontal overflow on any
// screen. It proves the window's side, never native Graph, folders or Claude.
import { FEEDBACK } from './meetings-settings-checks.mjs';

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

export async function meetingSectionsChecks({ open, check, assert, shot, settled, OUT }) {
  const calls = async (page, op) => (await page.evaluate(() => window.__bridgeCalls)).filter(([o]) => o === op).map(([, d]) => d);
  const lastCall = async (page, op) => (await calls(page, op)).at(-1);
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
  /** Waits until no transcript check, save or notes run is queued or running in the snapshot the
   *  page shows, then for the page to settle (see meetings-checks.mjs). */
  const runsDone = async page => {
    await page.waitForFunction(() => !(window.__workspace.store.get()?.snapshot.jobs || []).some(j => ['transcript_check', 'transcript_download', 'meeting_notes'].includes(j.kind) && ['queued', 'running'].includes(j.state)));
    await settled(page);
  };

  for (const theme of ['dark', 'light']) {
    for (const [width, height] of [[1440, 900], [1000, 760], [1680, 960]]) {
      const tag = `default-${theme}-${width}`;
      const { page, context, errors } = await open({ theme, width, height, hash: '#/meetings', meetings: true });
      await page.evaluate(() => { navigator.clipboard.writeText = async text => { window.__copied = text; }; });
      /** A check of this page starts on Meetings whatever the last one left (one that failed
       *  part-way can leave Today or Tasks showing), so one failure doesn't fail the rest. */
      const step = (name, fn) => check(name, async () => {
        if (!(await hash(page)).startsWith('#/meetings')) {
          await toMeetings(page);
          await settled(page);
        }
        await fn();
      });

      await step(`${tag}: meetings list and the Philips sync: two documents, side by side, make main`, async () => {
        await page.waitForSelector('.ws-dock[data-page="meetings"]');
        assert(await page.locator('.ws-nav button[data-route=meetings][aria-current=page]').count() === 1, 'Meetings is current');
        assert((await page.locator('.ws-nav button[data-route=meetings] .ws-count').innerText()) === '5', 'five meetings wait in the sidebar');
        assert(/^#\/meetings\/[^/]+\/notes$/.test(await hash(page)), `the first meeting is selected: ${await hash(page)}`);
        // One header row; the Needs you card first; rows hold no button and colour only what needs you.
        assert(await page.locator('.ws-mtg-filters, .ws-mtg-bulk, .ws-mtg-list-foot').count() === 0, 'no filter bar, banner or footer switch');
        assert(await page.locator('.ws-mtg-needs .ws-mtg-row').count() === 5, 'five meetings need you');
        assert(/Make notes for 3/.test(await page.locator('.ws-mtg-needs [data-action="meeting-make-all"]').innerText()), 'Make notes for 3');
        assert(await page.locator('.ws-mtg-row button').count() === 0, 'no row holds a button');
        assert(await page.locator(`${row('mtg-critique')} .ws-tone-error`).innerText() === 'Notes failed', 'failed in red');
        assert(await page.locator(`${row('mtg-philips')} svg`).count() === 0, 'no status icons');
        assert(await page.locator(`${row('mtg-philips')} [class*="ws-tone-"]`).count() === 0, 'a ready meeting is grey');
        await noOverflow(page, 'meetings list');
        await shot(page, `${tag}-meetings-list`);
        await select(page, 'mtg-philips');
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
        assert(/Philips/i.test(await page.locator('.ws-mtg-people-pop .ws-mtg-person').first().innerText()), 'the guest’s company');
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
        await page.evaluate(() => window.__docChanged('mtg-philips', 'short-summary'));
        await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
        await page.waitForSelector('.ws-mtg-conflict');
        assert(await page.inputValue('#meeting-doc-editor') === '# Short summary\n\nMy own words.', 'the edit stays');
        await noOverflow(page, 'edit conflict');
        await shot(page, `${tag}-meetings-edit-conflict`);
        await page.click('.ws-mtg-conflict [data-action="doc-edit-rebase"]');
        assert(/Added in another window/.test(await page.inputValue('#meeting-doc-editor')), 'the newer text to edit');
        await page.fill('#meeting-doc-editor', `${await page.inputValue('#meeting-doc-editor')}\n\nMy own words.`);
        await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
        // Saved, and still open with "Your earlier edit" until the person discards it: Cancel asks first.
        await page.waitForSelector('.ws-toast:has-text("Saved to notes.md")');
        assert(await page.locator('.ws-mtg-mine pre').textContent() === '# Short summary\n\nMy own words.', 'the earlier edit stays');
        await page.click('.ws-mtg-doctools [data-action="doc-edit-cancel"]');
        await page.click(`${dialog} button:has-text("Discard")`);
        await page.waitForSelector('#meeting-doc-editor', { state: 'detached' });
        const edits = (await calls(page, 'meeting_doc')).filter(x => x.action === 'edit');
        assert(edits.length === 2 && edits[1].baseRev === edits[0].baseRev + 1 && edits[1].baseVersion === edits[0].baseVersion, JSON.stringify(edits.map(x => [x.baseVersion, x.baseRev])));
        await page.waitForSelector('.ws-mtg-docpage .ws-md:has-text("My own words.")');
        await page.click('[data-action="dock-tab"][data-tab="mtg-files"]');
        await page.waitForSelector('.ws-mtg-file:has-text("notes.md") >> text=Short summary — the main notes');
        assert(/#\/meetings\/mtg-philips\/files$/.test(await hash(page)), 'the tab is in the hash');
        await noOverflow(page, 'files');
        await shot(page, `${tag}-meetings-files`);
        await page.click('.ws-mtg-file:has-text("segments.json") [data-action="meeting-file-preview"]');
        await page.waitForSelector(`${dialog} .ws-mtg-pre`);
        await noOverflow(page, 'file preview');
        await page.keyboard.press('Escape');
      });

      await step(`${tag}: calendar badge → event card → Make notes → one progress line → Ready`, async () => {
        await page.evaluate(async () => {
          const w = window.__workspace;
          const ev = w.store.get().snapshot.records.find(r => r.kind === 'event' && r.id === 'mtg-roadmap');
          w.state.calendarDate = new Date(ev.data.start);
          w.state.calendarMode = 'week';
          await w.route('calendar');
        });
        await page.waitForSelector('.ws-ev[data-id="mtg-roadmap"] .ws-tb-process');
        assert(await page.locator('.ws-ev[data-id="mtg-philips"] .ws-tb-ready').count() + await page.locator('.ws-ev[data-id="mtg-roadmap"] .ws-tb-process').count() >= 1, 'badges');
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
        await page.waitForSelector('.ws-month-ev[data-id="mtg-philips"] .ws-tb-ready'); // today's cell folds into “+N more”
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
        await page.evaluate(() => { window.__notesPlan = { outcome: 'ok', stepMs: 1600 }; });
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

      await step(`${tag}: blocked meeting → import a .vtt → name the speaker`, async () => {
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

      await step(`${tag}: Filter › Meetings without a transcript shows them, and hides them again`, async () => {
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

      await step(`${tag}: waiting meeting → Make notes as soon as it arrives → Check now → saved and notes made`, async () => {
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

      await step(`${tag}: failed save → Try again`, async () => {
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

      await step(`${tag}: a failed Download again shows on the meeting, apart from the notes`, async () => {
        await select(page, 'mtg-philips', 'all');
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

      await step(`${tag}: the Notes tab’s Make notes form keeps a template and wishes through a refresh`, async () => {
        const make = 'form[data-form="meeting-notes"][data-id="mtg-vendor"]';
        await select(page, 'mtg-vendor', 'all');
        await page.waitForSelector(make);
        await page.click(`${make} label.ws-tpl-option:has(input[value="short-summary"])`);
        await page.fill(`${make} textarea[name="wishes"]`, 'Only the decisions, please');
        await page.click(`${make} label.ws-check:has(input[name="findTasks"])`);
        // Focus leaves the fields, then the store refreshes and the page renders again.
        await page.click(`${make} .ws-card-title`);
        const before = await page.$(make);
        await page.evaluate(() => window.__refresh());
        await page.waitForFunction(old => { const now = document.querySelector('form[data-form="meeting-notes"][data-id="mtg-vendor"]'); return now && now !== old; }, before);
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

      await step(`${tag}: the Tasks section’s + Add keeps a typed task through a refresh`, async () => {
        const add = '.ws-dock[data-page="meetings"] form[data-form="meeting-task"][data-id="mtg-philips"]';
        await select(page, 'mtg-philips', 'all', 'tasks');
        await page.waitForSelector(add);
        await page.fill(`${add} input[name="text"]`, 'Send the pilot plan to Sam');
        await page.selectOption(`${add} select[name="owner"]`, '');
        // Focus leaves the field, then the store refreshes and the page renders again.
        await page.click('.ws-mtg-tasks-head h3');
        const before = await page.$(add);
        await page.evaluate(() => window.__refresh());
        await page.waitForFunction(old => { const now = document.querySelector('.ws-dock[data-page="meetings"] form[data-form="meeting-task"][data-id="mtg-philips"]'); return now && now !== old; }, before);
        assert(await page.inputValue(`${add} input[name="text"]`) === 'Send the pilot plan to Sam', `the task is kept: “${await page.inputValue(`${add} input[name="text"]`)}”`);
        assert(await page.inputValue(`${add} select[name="owner"]`) === '', 'the owner is kept');
        // Cleared by the person, it stays empty.
        await page.fill(`${add} input[name="text"]`, '');
        await page.click('.ws-mtg-tasks-head h3');
        await page.evaluate(() => window.__refresh());
        await settled(page);
        assert(await page.inputValue(`${add} input[name="text"]`) === '', 'cleared');
      });

      await step(`${tag}: Accept on the meeting's Tasks tab reads what changed, not the whole workspace`, async () => {
        await select(page, 'mtg-philips', 'all', 'tasks');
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

      await step(`${tag}: tasks tab: each task in two lines; the date chip's menu sets and clears a date`, async () => {
        await select(page, 'mtg-philips', 'all', 'tasks');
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

      await step(`${tag}: Make notes for all goes on past a meeting whose folder is gone`, async () => {
        await setFilter(page, 'all');
        // What Make notes for N takes: the card's transcripts without notes (saved or still in Teams).
        const todo = await page.locator('.ws-mtg-needs .ws-mtg-row').evaluateAll(rows => rows.filter(r => !r.querySelector('.ws-mtg-row-spin') && /No notes yet|Saving the transcript|Couldn’t get the transcript|Saving stopped/.test(r.innerText)).map(r => ({ id: r.dataset.id, title: r.querySelector('strong').innerText.trim(), saved: /No notes yet/.test(r.innerText) })));
        const gone = todo.find(x => x.saved);
        assert(gone && todo.length >= 2, JSON.stringify(todo));
        await page.evaluate(id => window.__folderMissing(id), gone.id);
        await page.evaluate(() => { window.__notesPlan = { outcome: 'ok', stepMs: 150 }; });
        const sends = (await calls(page, 'meeting_notes')).length;
        await page.click('[data-action="meeting-make-all"]');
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

      await step(`${tag}: Today card → meeting`, async () => {
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-mtg-today');
        const first = await page.locator('.ws-mtg-today [data-action="meeting-open"]').first().getAttribute('data-id');
        assert(['mtg-critique', 'mtg-northwind'].includes(first), `needs you first: ${first}`);
        await noOverflow(page, 'Today');
        // The notes runs Make notes for all started re-render Today as they step: act once they
        // have ended and the page has settled.
        await runsDone(page);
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

      await step(`${tag}: task quote → transcript line highlighted`, async () => {
        await select(page, 'mtg-philips', 'all');
        await page.click('[data-action="dock-tab"][data-tab="mtg-tasks"]');
        await page.waitForSelector('.ws-mtg-trow');
        await noOverflow(page, 'tasks tab');
        await shot(page, `${tag}-meetings-tasks`);
        await page.click('.ws-mtg-trow:has-text("Prepare the pilot user list") .ws-mtg-quote');
        await page.waitForSelector('#meeting-line-8.ws-mtg-focus');
        assert(await hash(page) === '#/meetings/mtg-philips/transcript', await hash(page));
        const inView = await page.evaluate(() => { const r = document.getElementById('meeting-line-8').getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight; });
        assert(inView, 'the line is in view');
        assert(await page.locator('mark.ws-mtg-fix').count() >= 1, 'glossary spellings are underlined');
        await noOverflow(page, 'transcript');
        await shot(page, `${tag}-meetings-transcript`);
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

      await step(`${tag}: ↑/↓ move through the list`, async () => {
        await select(page, 'mtg-philips', 'all');
        await page.focus(`${row('mtg-philips')}`);
        const ids = await page.locator('.ws-mtg-row').evaluateAll(rows => rows.map(r => r.dataset.id));
        const at = ids.indexOf('mtg-philips');
        await page.keyboard.press('ArrowUp');
        await page.waitForFunction(id => document.activeElement?.dataset.id === id && location.hash.startsWith(`#/meetings/${id}/`), ids[at - 1]);
        await page.keyboard.press('ArrowDown');
        await page.waitForFunction(id => document.activeElement?.dataset.id === id, 'mtg-philips');
        assert(await page.locator(`${row('mtg-philips')}[aria-selected="true"]`).count() === 1, 'selected');
        // Escape closes a ⋯ menu onto its button.
        await page.click(`${meetingMenu} > summary`);
        await page.waitForSelector(`${meetingMenu}[open]`);
        await page.keyboard.press('Escape');
        assert(await page.locator('.ws-menu[open]').count() === 0, 'menu closed');
      });

      await step(`${tag}: a day folds; ⌥-click keeps only that day open; Unfold all days`, async () => {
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

      await step(`${tag}: right-click → Hide from the list → Undo`, async () => {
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

      await step(`${tag}: “Who is this?” on a scrolled transcript goes to the speaker list`, async () => {
        const size = page.viewportSize();
        await page.setViewportSize({ width: size.width, height: 520 });
        try {
          await select(page, 'mtg-philips', 'all', 'transcript');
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

      await step(`${tag}: Hide every “<series>” → N hidden meetings · Show → Show again`, async () => {
        await page.evaluate(() => { window.__eventData('mtg-philips', { seriesId: 'series-sync' }); window.__eventData('mtg-planning', { seriesId: 'series-sync' }); });
        await settled(page);
        await setFilter(page, 'all');
        await page.click(row('mtg-philips'), { button: 'right' });
        await page.click('.ws-mtg-rowmenu [data-action="meeting-hide-series"]');
        await page.waitForSelector(row('mtg-philips'), { state: 'detached' });
        // The footer counts what Show brings back.
        const said = Number((await page.locator('.ws-mtg-hid-foot').innerText()).match(/(\d+) hidden meeting/)[1]);
        await page.click('.ws-mtg-hid-foot');
        await page.waitForSelector(`${row('mtg-philips')}.ws-mtg-hid`);
        assert(await page.locator('.ws-mtg-row.ws-mtg-hid').count() === said, `the footer said ${said}`);
        await noOverflow(page, 'hidden meetings shown');
        await shot(page, `${tag}-meetings-hidden-shown`);
        await page.click(row('mtg-philips'));
        await page.waitForSelector('.ws-mtg-hid-note:has-text("Hidden from the list")');
        await page.click('.ws-mtg-hid-note [data-action="meeting-unhide"]');
        await page.waitForSelector(`${row('mtg-philips')}:not(.ws-mtg-hid)`);
        assert(await page.locator('.ws-mtg-hid-foot').count() === 0, 'nothing hidden any more');
        await filterSwitch(page, 'meeting-show-hidden');
      });

      await step(`${tag}: hiding survives a reload`, async () => {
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
  const { page, context, errors } = await open({ theme: 'dark', width: 1000, height: 760, hash: '#/meetings/mtg-philips/transcript', meetings: true, localPrefs: { 'codemie.meetings.wide': 'true' } });
  await check('default meetings sections: the old hidden list once, the hash’s tab, Notes beside Transcript, the row’s scroll', async () => {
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
    await shot(page, 'default-dark-1000-meetings-header-menu');
    await page.keyboard.press('Escape');
    await page.waitForSelector('.ws-mtg-head .ws-menu[open]', { state: 'detached' });
    // A tab chosen in the sections is the one the hash names.
    await page.click('.ws-dock-tab[data-tab="mtg-notes"]');
    await page.waitForFunction(() => location.hash === '#/meetings/mtg-philips/notes');
    // Notes beside Transcript: both are read and drawn, under one header on the first of them.
    const menu = '.ws-pane:has(.ws-dock-tab[data-tab="mtg-notes"]) .ws-dock-menu';
    await page.click(`${menu} > summary`);
    await page.click(`${menu} [data-action="dock-beside"]`);
    await page.waitForSelector('.ws-mtg-detail[data-panel="notes"] .ws-md h3');
    await page.waitForSelector('.ws-mtg-detail[data-panel="transcript"] #meeting-line-3');
    assert(await page.locator('.ws-mtg-head').count() === 1, 'one header');
    assert(await page.locator('.ws-pane:has(.ws-dock-tab[data-tab="mtg-transcript"]) .ws-mtg-head').count() === 1, 'above the first section with a meeting tab');
    await shot(page, 'default-dark-1000-meetings-sections');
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
    await shot(page, 'default-dark-1000-meetings-sections-make-notes');
    assert(errors.length === 0, errors.join('\n'));
  });
  await context.close().catch(() => {});

  // ---------------------------------------------------------------- the two views (§ 5)

  const V1 = 'codemie.layout.meetings.v1';
  const V2 = 'codemie.layout.meetings.v2';
  const stored = (page, key) => page.evaluate(k => localStorage.getItem(k), key);
  const compact = { view: 'compact' };
  /** A version 1 layout: the list, then one section showing `active` of the four. */
  const v1With = active => JSON.stringify({
    panes: [
      { id: 'p1', tabs: ['mtg-list'], active: 'mtg-list', w: 340, collapsed: false },
      { id: 'p2', tabs: ['mtg-notes', 'mtg-transcript', 'mtg-tasks', 'mtg-files'], active: `mtg-${active}`, w: 760, collapsed: false },
    ],
    max: null,
  });
  /** The section Default shows as chosen, and the side panel's tab Compact shows beside the
   *  summary (null while the panel is closed). */
  const shownSection = page => page.evaluate(() => document.querySelector('.ws-dock[data-page="meetings"] .ws-dock-tab[data-tab^="mtg-"][aria-selected="true"]:not([data-tab="mtg-list"])')?.dataset.tab.slice(4) || null);
  const shownTab = page => page.evaluate(() => (document.querySelector('.ws-mtg-body[data-panel="open"]') ? document.querySelector('.ws-mtg-side-tabs [role="tab"][aria-selected="true"]')?.dataset.tab || null : null));
  const setView = async (page, view) => {
    await page.evaluate(v => window.__workspace.store.mutate('settings_update', { view: v }), view);
    await page.waitForFunction(v => document.getElementById('workspace-app').dataset.view === v, view);
    await settled(page);
  };

  // Every link of the spec's table, in both views, as the window starts on it.
  // `check` looks at the page opened last, so each page stays open until the next one is.
  let linkPage = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings', meetings: true });
  await check('views: every meeting link opens its section in Default and its side panel tab in Compact', async () => {
    const start = async (link, options = {}) => {
      const opened = await open({ theme: 'dark', width: 1440, height: 900, hash: `#/meetings/mtg-philips${link}`, meetings: true, ...options });
      await linkPage.context.close().catch(() => {});
      linkPage = opened;
      await opened.page.waitForSelector('.ws-dock[data-page="meetings"] .ws-mtg-detail, .ws-dock[data-page="meetings"] .ws-mtg-meeting-section');
      await settled(opened.page);
      return opened;
    };
    // Default: the section named, brought into view from behind Files; Summary is Notes.
    for (const [link, section] of [['/notes', 'notes'], ['/transcript', 'transcript'], ['/files', 'files'], ['/tasks', 'tasks'], ['/summary', 'notes']]) {
      const { page, errors } = await start(link, { localPrefs: { [V1]: v1With(section === 'files' ? 'notes' : 'files') } });
      assert(await shownSection(page) === section, `Default ${link}: ${await shownSection(page)}`);
      assert(await page.locator(`.ws-mtg-detail[data-panel="${section}"]`).isVisible(), `Default ${link}: the ${section} section is in view`);
      assert(await page.locator('.ws-mtg-meeting-section, .ws-mtg-strip').count() === 0, `Default ${link}: none of Compact's meeting section`);
      assert(await hash(page) === `#/meetings/mtg-philips/${section}`, `Default ${link}: ${await hash(page)}`);
      assert(JSON.parse(await stored(page, V1)).panes[1].active === `mtg-${section}`, `Default ${link}: brought into view in the stored layout`);
      assert(await stored(page, V2) === null, `Default ${link}: Compact's layout isn't written`);
      assert(errors.length === 0, errors.join(' | '));
    }
    // Default: no section, or one unknown, is the section the stored layout shows, left as stored.
    for (const link of ['', '/people']) {
      for (const section of ['files', 'transcript']) {
        const layout = v1With(section);
        const { page, errors } = await start(link, { localPrefs: { [V1]: layout }, settings: { meetings: { sidePanel: 'items' } } });
        assert(await shownSection(page) === section, `Default “${link}” over ${section}: ${await shownSection(page)}`);
        assert(await hash(page) === `#/meetings/mtg-philips/${section}`, `Default “${link}”: ${await hash(page)}`);
        assert(await stored(page, V1) === layout, `Default “${link}”: the stored layout is unchanged`);
        assert(errors.length === 0, errors.join(' | '));
      }
    }
    // Compact (spec 2026-12-01-compact-meetings-side-panel § 8): always the summary, with the side
    // panel's tab the link names opened for this meeting (/tasks: Action items, also when the
    // panel starts closed); /notes, none or an unknown part follows the setting. The link then
    // becomes /summary.
    for (const [link, tab, settings] of [['/notes', 'items'], ['/transcript', 'transcript'], ['/files', 'files'], ['/summary', 'items'], ['/tasks', 'items'], ['/tasks', 'items', { sidePanel: 'closed' }], ['', 'items'], ['', 'transcript', { sidePanel: 'transcript' }], ['/people', null, { sidePanel: 'closed' }]]) {
      const layout = v1With('files');
      const { page, errors } = await start(link, { localPrefs: { [V1]: layout }, settings: { ...compact, ...(settings ? { meetings: settings } : {}) } });
      await page.waitForFunction(() => location.hash === '#/meetings/mtg-philips/summary');
      assert(await page.locator('.ws-mtg-main[data-panel="summary"] .ws-mtg-summary').isVisible(), `Compact ${link}: the summary`);
      assert(await shownTab(page) === tab, `Compact ${link} ${JSON.stringify(settings || {})}: ${await shownTab(page)}`);
      assert(await page.locator('.ws-dock-tab[data-tab="mtg-notes"], .ws-mtg-top').count() === 0, `Compact ${link}: none of Default's sections`);
      assert(await stored(page, V1) === layout, `Compact ${link}: Default's layout is unchanged`);
      assert(errors.length === 0, errors.join(' | '));
    }
  });
  await linkPage.context.close().catch(() => {});

  // Opening, in Default (as in the original), over a stored layout, at each size.
  for (const theme of ['dark', 'light']) {
    for (const [width, height] of [[1440, 900], [1000, 760], [1680, 960]]) {
      const tag = `default-${theme}-${width}`;
      const layout = v1With('transcript');
      const { page, context, errors } = await open({ theme, width, height, hash: '#/meetings', meetings: true, localPrefs: { [V1]: layout }, settings: { meetings: { sidePanel: 'items' } } });
      await check(`${tag}: starting without a section and choosing meetings keep the section and the stored layout; from elsewhere a meeting opens on Notes`, async () => {
        await page.waitForSelector('.ws-dock[data-page="meetings"] .ws-mtg-detail[data-panel="transcript"]');
        await settled(page);
        assert(/^#\/meetings\/[^/]+\/transcript$/.test(await hash(page)), `the section the layout shows: ${await hash(page)}`);
        assert(await stored(page, V1) === layout, 'starting leaves the stored layout as it was');
        // Transcript read across meetings: the list, then ↓.
        for (const id of ['mtg-philips', 'mtg-roadmap']) {
          await setFilter(page, 'all');
          await page.click(row(id));
          await page.waitForFunction(i => location.hash === `#/meetings/${i}/transcript`, id);
          await page.waitForSelector(`.ws-mtg-detail[data-panel="transcript"][data-meeting="${id}"] [id^="meeting-line-"]`);
        }
        await page.focus(row('mtg-roadmap'));
        await page.keyboard.press('ArrowDown');
        await page.waitForFunction(() => /^#\/meetings\/(?!mtg-roadmap\/)[^/]+\/transcript$/.test(location.hash));
        await settled(page);
        assert(await shownSection(page) === 'transcript', 'still Transcript');
        assert(await stored(page, V1) === layout, 'choosing meetings leaves the stored layout as it was');
        assert(await stored(page, V2) === null, 'and writes none for Compact');
        await noOverflow(page, 'transcript across meetings');
        await shot(page, `${tag}-meetings-transcript-kept`);
        // From Today's card: another meeting opens on Notes, brought into view.
        const other = (await hash(page)).includes('mtg-critique') ? 'mtg-vendor' : 'mtg-critique';
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-mtg-today');
        await settled(page);
        await page.click(`.ws-mtg-today [data-action="meeting-open"][data-id="${other}"]`);
        await page.waitForFunction(id => location.hash === `#/meetings/${id}/notes`, other);
        await page.waitForSelector('.ws-dock-tab[data-tab="mtg-notes"][aria-selected="true"]');
        assert(JSON.parse(await stored(page, V1)).panes[1].active === 'mtg-notes', 'Notes is brought into view');
        // The same meeting again keeps the section chosen since.
        await page.click('.ws-dock-tab[data-tab="mtg-files"]');
        await page.waitForFunction(id => location.hash === `#/meetings/${id}/files`, other);
        await page.click('.ws-nav button[data-route=today]');
        await page.waitForSelector('.ws-mtg-today');
        await settled(page);
        await page.click(`.ws-mtg-today [data-action="meeting-open"][data-id="${other}"]`);
        await page.waitForFunction(id => location.hash === `#/meetings/${id}/files`, other);
        assert(await shownSection(page) === 'files', 'the same meeting keeps its section');
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
  }

  // The header's Review and a person's tasks in the people popover show the Tasks section.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/notes', meetings: true, localPrefs: { [V1]: v1With('notes') } });
    await check('default: Review N tasks and a person’s tasks bring the Tasks section into view, with focus on its tab', async () => {
      const review = '.ws-mtg-head .ws-actions [data-action="meeting-tab"][data-tab="tasks"]';
      await page.waitForSelector(`${review}:has-text("Review 2 tasks")`);
      await page.click(review);
      await page.waitForFunction(() => location.hash === '#/meetings/mtg-philips/tasks');
      await page.waitForSelector('.ws-mtg-detail[data-panel="tasks"] .ws-mtg-trow');
      assert(await page.evaluate(() => document.activeElement?.dataset.tab) === 'mtg-tasks', 'focus is on the Tasks tab');
      assert(await page.locator(review).count() === 0, 'no Review while Tasks is in view');
      assert(JSON.parse(await stored(page, V1)).panes[1].active === 'mtg-tasks', 'kept in Default’s layout');
      // Back on Notes, the popover's count of a person's tasks goes there too.
      await page.click('.ws-dock-tab[data-tab="mtg-notes"]');
      await page.waitForFunction(() => location.hash === '#/meetings/mtg-philips/notes');
      await page.click('.ws-mtg-stack > summary');
      const link = '.ws-mtg-people-pop [data-action="meeting-tab"][data-tab="tasks"]';
      await page.waitForSelector(link);
      await page.locator(link).first().click();
      await page.waitForFunction(() => location.hash === '#/meetings/mtg-philips/tasks');
      await page.waitForSelector('.ws-mtg-detail[data-panel="tasks"] .ws-mtg-trow');
      assert(await page.locator('.ws-mtg-stack[open]').count() === 0, 'the popover closed');
      assert(await stored(page, V2) === null, 'nothing is written for Compact');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // Answers that come late (fix round 1): a transcript line, a save, and opening from Today.
  {
    const layout = v1With('notes');
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/notes', meetings: true, localPrefs: { [V1]: layout } });
    await check('default: a transcript line found after the person went to another page takes them nowhere and writes no layout', async () => {
      await page.waitForSelector('.ws-mtg-detail[data-panel="notes"] .ws-md h3');
      await settled(page);
      // A line of a meeting whose transcript isn't read yet, as a link from elsewhere asks for it.
      await page.evaluate(() => {
        window.__holdNext = 'meeting_read';
        window.__late = window.__workspace.meetingsUi.handle('meeting-goto-line', { dataset: { id: 'mtg-roadmap', t: '00:00:05' } });
      });
      await page.waitForFunction(() => typeof window.__release === 'function');
      await page.click('.ws-nav button[data-route=today]');
      await page.waitForSelector('.ws-today-page [data-today-grid]');
      await settled(page);
      await page.evaluate(async () => { window.__release(); await window.__late; });
      await settled(page);
      assert(await hash(page) === '#/today', `still on Today: ${await hash(page)}`);
      assert(await page.locator('.ws-today-page [data-today-grid]').count() === 1, 'Today is still drawn');
      const where = await page.evaluate(() => { const m = window.__workspace.state.meetings; return [window.__workspace.state.route, m.selected, m.pane, m.focusLine]; });
      assert(JSON.stringify(where) === JSON.stringify(['today', 'mtg-philips', 'notes', null]), `the meeting and section are as they were left: ${JSON.stringify(where)}`);
      assert(await stored(page, V1) === layout && await stored(page, V2) === null, 'neither layout is written');
      // The same link with nobody moving still opens its line.
      await toMeetings(page);
      await page.waitForSelector('.ws-mtg-detail[data-panel="notes"]');
      await page.evaluate(() => window.__workspace.meetingsUi.handle('meeting-goto-line', { dataset: { id: 'mtg-roadmap', t: '00:00:05' } }));
      await page.waitForFunction(() => location.hash === '#/meetings/mtg-roadmap/transcript');
      await page.waitForSelector('.ws-mtg-detail[data-panel="transcript"][data-meeting="mtg-roadmap"] .ws-mtg-focus');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/notes', meetings: true });
    await check('default: text typed after Save stays in the editor, and the next Save follows the first without a conflict', async () => {
      await page.waitForSelector('.ws-mtg-doctools [data-action="doc-edit"]');
      await settled(page);
      await page.click('.ws-mtg-doctools [data-action="doc-edit"]');
      await page.waitForSelector('#meeting-doc-editor');
      await page.fill('#meeting-doc-editor', '# Notes\n\nFirst.');
      await page.evaluate(() => { window.__holdNext = 'meeting_doc'; });
      await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
      await page.waitForFunction(() => typeof window.__release === 'function');
      await page.fill('#meeting-doc-editor', '# Notes\n\nFirst.\n\nAnd more, typed while it saved.');
      // A second Save while the first is on its way sends nothing.
      await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
      await page.evaluate(() => window.__release());
      await page.waitForSelector('.ws-toast:has-text("Saved to notes.md")');
      await settled(page);
      assert(await page.inputValue('#meeting-doc-editor') === '# Notes\n\nFirst.\n\nAnd more, typed while it saved.', 'the editor stays open with the newer text');
      assert(await page.locator('.ws-mtg-conflict').count() === 0, 'no conflict');
      const first = (await calls(page, 'meeting_doc')).filter(x => x.action === 'edit');
      assert(first.length === 1 && first[0].text === '# Notes\n\nFirst.', JSON.stringify(first));
      await page.evaluate(() => document.querySelectorAll('.ws-toast').forEach(t => t.remove()));
      await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
      await page.waitForSelector('#meeting-doc-editor', { state: 'detached' });
      assert(await page.locator('.ws-mtg-conflict, .ws-toast-error').count() === 0, 'the second Save doesn’t conflict with the first');
      const edits = (await calls(page, 'meeting_doc')).filter(x => x.action === 'edit');
      assert(edits.length === 2 && edits[1].baseVersion === edits[0].baseVersion && edits[1].baseRev === edits[0].baseRev + 1 && edits[1].text.endsWith('typed while it saved.'), JSON.stringify(edits.map(x => [x.baseVersion, x.baseRev, x.text])));
      await page.waitForSelector('.ws-mtg-docpage .ws-md:has-text("And more, typed while it saved.")');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-critique/transcript', meetings: true });
    await check('default: with the list maximized, Today’s card for the meeting already open brings its section back', async () => {
      await page.waitForSelector('.ws-mtg-detail[data-panel="transcript"][data-meeting="mtg-critique"]');
      const listMenu = '.ws-dock[data-page="meetings"] > .ws-pane:has(.ws-dock-tab[data-tab="mtg-list"]) .ws-dock-menu';
      await page.click(`${listMenu} > summary`);
      await page.click(`${listMenu} [data-action="dock-max"]`);
      await page.waitForFunction(() => !document.querySelector('.ws-mtg-detail'));
      assert(await page.locator('.ws-mtg-list').isVisible(), 'only the list is in view');
      await page.click('.ws-nav button[data-route=today]');
      await page.waitForSelector('.ws-mtg-today');
      await settled(page);
      await page.click('.ws-mtg-today [data-action="meeting-open"][data-id="mtg-critique"]');
      await page.waitForSelector('.ws-mtg-detail[data-panel="transcript"][data-meeting="mtg-critique"]');
      assert(await hash(page) === '#/meetings/mtg-critique/transcript', await hash(page));
      assert(await shownSection(page) === 'transcript', 'the section it had');
      await noOverflow(page, 'opened from Today');
      await shot(page, 'default-open-from-today-list-maximized');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // A change of view around an unsaved document edit: Default → Compact → Default.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/notes', meetings: true });
    await check('views: an unsaved document edit, the meeting, its filter and the document shown survive Default → Compact → Default', async () => {
      const mine = '# Meeting notes\n\nMy own words, not saved yet.';
      await setFilter(page, 'ready');
      await page.click('.ws-mtg-doc-picker > summary');
      await page.click('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="short-summary"]');
      await page.waitForSelector('.ws-mtg-doc-pick-sum:has-text("Short summary")');
      await page.click('.ws-mtg-doctools [data-action="doc-edit"]');
      await page.waitForSelector('#meeting-doc-editor');
      await page.fill('#meeting-doc-editor', mine);
      // The view changes under the caret (another window, or the mirror of a setting): nothing
      // is drawn while the person types, and the next draw is Compact's edit in place, where its
      // summary is.
      await page.focus('#meeting-doc-editor');
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'compact' }));
      await page.waitForFunction(() => window.__workspace.store.get().snapshot.settings.view === 'compact');
      assert(await page.inputValue('#meeting-doc-editor') === mine, 'the text typed is still there');
      await page.locator('#meeting-doc-editor').blur();
      await page.evaluate(() => window.__workspace.render());
      await page.waitForSelector('.ws-mtg-meeting-section .ws-mtg-main #meeting-doc-editor');
      assert(await page.inputValue('#meeting-doc-editor') === mine, 'Compact’s main area opens with the edit');
      assert(/Editing Short summary/.test(await page.locator('.ws-mtg-strip').innerText()), 'the strip says what is edited');
      assert(await page.evaluate(() => window.__workspace.state.meetings.docView['mtg-philips']) === 'short-summary', 'the document shown');
      assert(await page.evaluate(() => window.__workspace.state.meetings.filter) === 'ready', 'the filter');
      await shot(page, 'views-edit-compact');
      // Back to Default through Settings › Appearance, with the side panel moved on meanwhile.
      await page.fill('#meeting-doc-editor', `${mine}\n\nAnd more, typed in Compact.`);
      await page.click('.ws-mtg-side-tabs [role="tab"][data-tab="transcript"]');
      await page.waitForSelector('.ws-mtg-side .ws-mtg-detail[data-panel="transcript"]');
      await page.evaluate(() => window.__workspace.route('settings', 'appearance'));
      await page.waitForSelector('[data-action="view-set"][data-view="default"]');
      await page.click('[data-action="view-set"][data-view="default"]');
      await page.waitForFunction(() => document.getElementById('workspace-app').dataset.view === 'default' && window.__workspace.store.get().snapshot.settings.view === 'default');
      await settled(page);
      await toMeetings(page);
      await page.waitForSelector('.ws-mtg-detail[data-panel="notes"] #meeting-doc-editor');
      assert(await page.inputValue('#meeting-doc-editor') === `${mine}\n\nAnd more, typed in Compact.`, 'Default’s Notes opens with the edit');
      assert(await shownSection(page) === 'notes', 'Notes is the section in view');
      assert(await hash(page) === '#/meetings/mtg-philips/notes', await hash(page));
      assert(await page.evaluate(() => window.__workspace.state.meetings.filter) === 'ready', 'the filter');
      assert((await calls(page, 'meeting_doc')).filter(x => x.action === 'edit').length === 0, 'nothing was saved on the way');
      await shot(page, 'views-edit-default');
      await page.click('.ws-mtg-doctools [data-action="doc-edit-save"]');
      await page.waitForSelector('#meeting-doc-editor', { state: 'detached' });
      const saved = (await calls(page, 'meeting_doc')).filter(x => x.action === 'edit');
      assert(saved.length === 1 && saved[0].docId === 'short-summary' && saved[0].text === `${mine}\n\nAnd more, typed in Compact.`, JSON.stringify(saved));
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // The same with another section in view in both views: each change brings the edit into view.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/notes', meetings: true });
    await check('views: an unsaved document edit behind another section is brought into view by Default → Compact and by Compact → Default', async () => {
      const mine = '# Meeting notes\n\nMy own words, not saved yet.';
      await page.click('.ws-mtg-doctools [data-action="doc-edit"]');
      await page.waitForSelector('#meeting-doc-editor');
      await page.fill('#meeting-doc-editor', mine);
      await page.click('[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-transcript"]');
      await settled(page);
      assert(await shownSection(page) === 'transcript' && !await page.locator('#meeting-doc-editor').isVisible(), `Notes is still in view beside ${await shownSection(page)}`);
      await setView(page, 'compact');
      assert(await page.locator('.ws-mtg-main #meeting-doc-editor').isVisible(), 'Compact doesn’t show the edit in place');
      assert(await page.inputValue('#meeting-doc-editor') === mine, 'Compact’s main area has the edit');
      // A narrow section's Transcript tab puts the edit out of view (spec 2026-12-01 § 3).
      await page.setViewportSize({ width: 1000, height: 900 });
      await page.waitForSelector('.ws-mtg-narrow-tabs [role="tab"][data-tab="transcript"]', { state: 'visible' });
      await page.click('.ws-mtg-narrow-tabs [role="tab"][data-tab="transcript"]');
      await page.waitForSelector('.ws-mtg-side .ws-mtg-detail[data-panel="transcript"]', { state: 'visible' });
      await settled(page);
      assert(!await page.locator('#meeting-doc-editor').isVisible(), 'the edit is still in view in Compact’s narrow Transcript');
      await setView(page, 'default');
      assert(await shownSection(page) === 'notes', `Default shows ${await shownSection(page)}, not Notes with the edit`);
      assert(await page.inputValue('#meeting-doc-editor') === mine, 'Default’s Notes has the edit');
      assert(await hash(page) === '#/meetings/mtg-philips/notes', await hash(page));
      assert((await calls(page, 'meeting_doc')).filter(x => x.action === 'edit').length === 0, 'nothing was saved on the way');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // A view change ends Side by side in the view it leaves (fix round 2, R38), in both directions.
  {
    const lists = {
      default: JSON.stringify({ panes: [{ id: 'p1', tabs: ['mtg-list'], active: 'mtg-list', w: 340, collapsed: false }, { id: 'p2', tabs: ['mtg-notes', 'mtg-transcript', 'mtg-tasks', 'mtg-files'], active: 'mtg-notes', w: 760, collapsed: false }], max: null }),
      compact: JSON.stringify({ panes: [{ id: 'p1', tabs: ['mtg-list'], active: 'mtg-list', w: 340, collapsed: false }, { id: 'p2', tabs: ['mtg-meeting'], active: 'mtg-meeting', w: 900, collapsed: false }], max: null }),
    };
    const foldedList = text => JSON.stringify({ ...JSON.parse(text), panes: JSON.parse(text).panes.map((x, i) => (i ? x : { ...x, collapsed: true })) });
    const keys = { default: V1, compact: V2 };
    /** Side by side on in `from`, over the other view's list folded by the person. Default has
     *  it in the notes' toolbar, Compact in the strip's ⋯ (spec 2026-12-01 § 5). */
    const sideBySide = async (from, to) => {
      const opened = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/notes', meetings: true, settings: { view: from }, localPrefs: { [keys[from]]: lists[from], [keys[to]]: foldedList(lists[to]) } });
      const { page } = opened;
      if (from === 'compact') {
        const more = '.ws-mtg-strip > .ws-menu';
        await page.waitForSelector(`${more} > summary`);
        await settled(page);
        await page.click(`${more} > summary`);
        await page.click(`${more} [data-action="meeting-compare"][data-v="1"]`);
      } else {
        await page.waitForSelector('.ws-mtg-doctools > [data-action="meeting-compare"][data-v="1"]');
        await settled(page);
        await page.click('.ws-mtg-doctools > [data-action="meeting-compare"][data-v="1"]');
      }
      await page.waitForSelector('.ws-mtg-compare .ws-mtg-doc:nth-child(2) .ws-md');
      await page.waitForSelector('.ws-dock[data-page="meetings"] > .ws-pane.ws-pane-collapsed');
      await settled(page);
      return opened;
    };
    let last = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings', meetings: true });
    await check('views: a view change ends Side by side where it was on, leaves that view’s layout as ending it there does, and the other view’s folded list and layout as they were', async () => {
      for (const [from, to] of [['default', 'compact'], ['compact', 'default']]) {
        // Ended by the person, with no view change.
        const byHand = await sideBySide(from, to);
        await last.context.close().catch(() => {});
        last = byHand;
        await byHand.page.click(from === 'compact' ? '.ws-mtg-strip [data-action="meeting-compare"][data-v="0"]' : '.ws-mtg-doctools > [data-action="meeting-compare"][data-v="0"]');
        await byHand.page.waitForSelector('.ws-mtg-list');
        await settled(byHand.page);
        const expected = await stored(byHand.page, keys[from]);
        assert(JSON.parse(expected).panes[0].collapsed === false, `${from}: ending it opens the list`);
        // Ended by the view change.
        const { page, context, errors } = await sideBySide(from, to);
        await last.context.close().catch(() => {});
        last = { page, context };
        assert(JSON.parse(await stored(page, keys[from])).panes[0].collapsed === true, `${from}: Side by side folds the list`);
        await setView(page, to);
        await page.waitForSelector(to === 'compact' ? '.ws-mtg-meeting-section .ws-mtg-main .ws-mtg-summary' : '.ws-mtg-detail[data-panel="notes"]');
        await settled(page);
        assert(await page.locator('.ws-mtg-compare').count() === 0 && await page.evaluate(() => window.__workspace.state.meetings.compare) === false, `${from} → ${to}: Side by side has ended`);
        assert(await stored(page, keys[from]) === expected, `${from} → ${to}: ${from}’s layout is the one ending it by hand leaves: ${await stored(page, keys[from])}`);
        assert(await stored(page, keys[to]) === foldedList(lists[to]), `${from} → ${to}: ${to}’s layout is unchanged`);
        assert(await page.locator('.ws-dock[data-page="meetings"] > .ws-pane.ws-pane-collapsed').count() === 1 && await page.locator('.ws-mtg-list').count() === 0, `${from} → ${to}: the list the person folded in ${to} stays folded`);
        assert(await hash(page) === `#/meetings/mtg-philips/${to === 'compact' ? 'summary' : 'notes'}`, await hash(page));
        // Choosing a document there, and going back: still nothing of the other view's is written.
        if (to === 'compact') await page.click('.ws-mtg-tabs [data-action="meeting-summary-tab"][data-key="doc:short-summary"]');
        else {
          await page.click('.ws-mtg-doc-picker > summary');
          await page.click('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="short-summary"]');
        }
        await settled(page);
        assert(await stored(page, keys[to]) === foldedList(lists[to]), `${from} → ${to}: choosing a document writes nothing`);
        await setView(page, from);
        await page.waitForSelector('.ws-mtg-list');
        assert(await stored(page, keys[from]) === expected && await stored(page, keys[to]) === foldedList(lists[to]), `${from} → ${to} → ${from}: both layouts as they were`);
        assert(errors.length === 0, errors.join(' | '));
      }
    });
    await last.context.close().catch(() => {});
  }

  // A view changed with a dialog open, and while a section is dragged: drawn once both are done.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/transcript', meetings: true });
    await check('views: a view changed under an open dialog or a section being dragged is drawn afterwards, on the same meeting (Transcript in Compact’s panel, then Default’s Notes), and each layout stays its own', async () => {
      await page.waitForSelector('.ws-mtg-detail[data-panel="transcript"] #meeting-line-3');
      // A dialog: Make notes with…
      await page.click(`${meetingMenu} > summary`);
      await page.click(`${meetingMenu} [data-action="meeting-make-notes"]`);
      await page.waitForSelector(dialog);
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'compact' }));
      await page.waitForFunction(() => window.__workspace.store.get().snapshot.settings.view === 'compact');
      assert(await page.locator('.ws-dock-tab[data-tab="mtg-transcript"]').count() === 1, 'Default’s sections stay under the dialog');
      await page.keyboard.press('Escape');
      // Compact shows the summary, with Transcript open in its side panel (spec 2026-12-01 § 8).
      await page.waitForSelector('.ws-mtg-meeting-section .ws-mtg-side .ws-mtg-detail[data-panel="transcript"] #meeting-line-3');
      assert((await hash(page)) === '#/meetings/mtg-philips/summary', await hash(page));
      // A divider held while the view goes back to Default: the drag ends in Compact's layout.
      const split = await page.locator('.ws-dock[data-page="meetings"] > .ws-split[data-split="0"]').boundingBox();
      await page.mouse.move(split.x + split.width / 2, split.y + 200);
      await page.mouse.down();
      await page.mouse.move(split.x + split.width / 2 + 40, split.y + 200, { steps: 4 });
      await page.evaluate(() => window.__workspace.store.mutate('settings_update', { view: 'default' }));
      await page.waitForFunction(() => window.__workspace.store.get().snapshot.settings.view === 'default');
      assert(await page.locator('.ws-mtg-meeting-section').count() === 1, 'Compact’s section stays while it is dragged');
      await page.mouse.move(split.x + split.width / 2 + 70, split.y + 200, { steps: 4 });
      await page.mouse.up();
      // A wide panel's tab doesn't count going to Default: Notes opens (spec 2026-12-01 § 8).
      await page.waitForSelector('.ws-mtg-detail[data-panel="notes"][data-meeting="mtg-philips"]');
      await settled(page);
      assert(await shownSection(page) === 'notes', `Default shows ${await shownSection(page)}, not Notes`);
      assert(await hash(page) === '#/meetings/mtg-philips/notes', await hash(page));
      const v2 = JSON.parse(await stored(page, V2));
      assert(v2?.panes?.length === 2 && v2.panes.flatMap(x => x.tabs).join() === 'mtg-list,mtg-meeting', `the drag is kept as Compact’s: ${JSON.stringify(v2)}`);
      const v1 = JSON.parse(await stored(page, V1) || 'null');
      assert(!v1 || v1.panes.flatMap(x => x.tabs).sort().join() === 'mtg-files,mtg-list,mtg-notes,mtg-tasks,mtg-transcript', `Default’s layout holds its own sections: ${JSON.stringify(v1)}`);
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }

  // Tasks in Default: Accept and Accept all go through the active task provider.
  const TODOIST = 'plugin:todoist';
  const todoist = snapshot => {
    snapshot.taskProvider = { active: TODOIST, name: 'Todoist', available: [{ id: 'local', name: 'Connect' }, { id: TODOIST, name: 'Todoist', on: true, ready: true, pending: 0 }], state: 'ready', pending: 0, parked: 0, lastSync: Math.floor(Date.now() / 1000) - 60, retryAt: null, message: null, copyOffered: true };
    for (const r of snapshot.records.filter(x => x.kind === 'commitment')) r.data.provider = TODOIST;
  };
  /** A task to review of the same meeting that belongs to the provider that isn't active. */
  const elsewhere = provider => snapshot => {
    const like = snapshot.records.find(r => r.id === 'task-endpoint');
    snapshot.records.push({ ...like, id: 'task-elsewhere', revision: 'l-task-elsewhere', data: { ...like.data, text: 'Kept in the other task app', provider, status: 'review' } });
  };
  const trow = text => `.ws-mtg-trow:has-text("${text}")`;
  const toasts = page => page.locator('.ws-toast').allInnerTexts();
  const saves = async page => (await calls(page, 'task_save')).filter(d => d.status === 'todo');
  for (const [name, patch, allLabel, added] of [
    ['Local', elsewhere(TODOIST), 'Accept all 2', '2 tasks accepted. They’re on your board.'],
    ['Todoist', s => { todoist(s); elsewhere(undefined)(s); }, 'Add 2 to Todoist', 'Added to Todoist'],
  ]) {
    {
      const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/tasks', meetings: true, patch });
      await check(`tasks in Default with ${name}: Accept all sends each shown task once, even clicked twice, and says where they went`, async () => {
        await page.waitForSelector('.ws-mtg-trow');
        assert(await page.locator('.ws-mtg-trow').count() === 3 && await page.locator(trow('Kept in the other task app')).count() === 0, 'only the active provider’s tasks');
        const all = '.ws-mtg-tasks-head [data-action="meeting-tasks-accept"]';
        assert((await page.locator(all).innerText()).trim() === allLabel, await page.locator(all).innerText());
        // The rows at each size, in both themes: nothing overflows, and each row's parts stay in line.
        for (const theme of ['light', 'dark']) {
          await page.evaluate(t => window.__workspace.store.mutate('settings_update', { theme: t }), theme);
          await page.waitForFunction(t => document.documentElement.classList.contains('dark') === (t === 'dark'), theme);
          for (const [width, height] of [[1000, 760], [1680, 960], [1440, 900]]) {
            await page.setViewportSize({ width, height });
            await settled(page);
            const rows = await page.$$eval('.ws-mtg-trow', list => list.map(r => {
              const box = sel => r.querySelector(sel).getBoundingClientRect();
              const [row, title, act, meta] = [r.getBoundingClientRect(), box('.ws-mtg-trow-title'), box('.ws-mtg-trow-act'), box('.ws-mtg-trow-meta')];
              return { left: Math.round(title.left), metaLeft: Math.round(meta.left), inside: act.right <= row.right + 1 && meta.right <= row.right + 1, under: meta.top >= title.bottom - 1 };
            }));
            assert(rows.length === 3 && rows.every(r => r.inside && r.under && r.left === rows[0].left && r.metaLeft === rows[0].metaLeft), `${theme} ${width}: ${JSON.stringify(rows)}`);
            await noOverflow(page, `${name} tasks at ${width}`);
            await shot(page, `default-tasks-${name.toLowerCase()}-review-${theme}-${width}`);
          }
        }
        await page.evaluate(sel => { const b = document.querySelector(sel); b.click(); b.click(); }, all);
        await page.waitForSelector('.ws-mtg-trow-review', { state: 'detached' });
        await settled(page);
        const sent = await saves(page);
        assert(sent.map(d => d.id).sort().join() === 'task-endpoint,task-pilot-list' && sent.every(d => d.log === 'Accepted from review'), JSON.stringify(sent));
        assert((await toasts(page)).some(t => t.includes(added)), `the toast: ${JSON.stringify(await toasts(page))}`);
        assert(await page.locator(all).count() === 0, 'nothing left to accept');
        // Accepted rows: a done box each; a status choice with Local's columns only.
        assert(await page.locator('.ws-mtg-trow [data-action="task-done"]').count() === 3, 'a done box on each accepted task');
        assert(await page.locator('.ws-mtg-trow [data-action="task-status"]').count() === (name === 'Local' ? 3 : 0), 'the status choice');
        await noOverflow(page, 'accepted tasks');
        await shot(page, `default-tasks-${name.toLowerCase()}-accepted`);
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
    {
      const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/tasks', meetings: true, patch });
      await check(`tasks in Default with ${name}: Accept sends one task; one that fails keeps its row and says why, and goes the next time`, async () => {
        const accept = text => `${trow(text)} [data-action="task-accept"]`;
        await page.waitForSelector(accept('Prepare the pilot user list'));
        // Native refuses the save: its message shows.
        await page.evaluate(() => { window.__failNext = { op: 'task_save', code: 'conflict', message: 'This task changed elsewhere. Try again.' }; });
        await page.click(accept('Prepare the pilot user list'));
        await page.waitForSelector('.ws-toast-error');
        const said = (await page.locator('.ws-toast-error').allInnerTexts()).join(' | ');
        assert(said === 'This task changed elsewhere. Try again.', `native’s message: ${said}`);
        assert(await page.locator(accept('Prepare the pilot user list')).count() === 1, 'the task stays in To review');
        assert((await toasts(page)).every(t => !/accepted|Added to/.test(t)), 'nothing is called accepted');
        await page.evaluate(() => document.querySelectorAll('.ws-toast').forEach(t => t.remove()));
        await settled(page);
        const before = (await saves(page)).length;
        await page.evaluate(() => { const b = document.querySelector('.ws-mtg-trow [data-action="task-accept"][data-id="task-pilot-list"]'); b.click(); b.click(); });
        await page.waitForSelector(accept('Prepare the pilot user list'), { state: 'detached' });
        await settled(page);
        const sent = (await saves(page)).slice(before);
        assert(sent.length === 1 && sent[0].id === 'task-pilot-list' && sent[0].log === 'Accepted from review', JSON.stringify(sent));
        assert(await page.locator('.ws-toast-error').count() === 0, 'no error this time');
        assert(await page.locator(accept('Add the by-id endpoint')).count() === 1, 'the other task still waits');
        // The Tasks page's own Accept is as before: one save, from its card.
        await page.click('.ws-mtg-tasks-head [data-action="meeting-board"]');
        const card = '.ws-page-tasks [data-action="task-accept"][data-id="task-endpoint"]';
        await page.waitForSelector(card);
        await page.click(card);
        await page.waitForSelector(card, { state: 'detached' });
        const last = (await saves(page)).at(-1);
        assert(last.id === 'task-endpoint' && last.log === 'Accepted from review', JSON.stringify(last));
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
    {
      const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/meetings/mtg-philips/tasks', meetings: true, patch });
      await check(`tasks in Default with ${name}: Accept all with one task refused keeps that row, says why, and counts only the one added`, async () => {
        const all = '.ws-mtg-tasks-head [data-action="meeting-tasks-accept"]';
        await page.waitForSelector(all);
        await page.evaluate(() => { window.__failNext = { op: 'task_save', code: 'conflict', message: 'This task changed elsewhere. Try again.' }; });
        await page.click(all);
        await page.waitForSelector('.ws-toast-error');
        await page.waitForFunction(() => document.querySelectorAll('.ws-mtg-trow-review').length === 1);
        const said = await toasts(page);
        assert(said.includes('This task changed elsewhere. Try again.'), `native’s message: ${JSON.stringify(said)}`);
        assert(said.some(t => t.includes(name === 'Local' ? '1 task accepted. They’re on your board.' : 'Added to Todoist')) && said.every(t => !t.includes('2 tasks')), `only the one added is counted: ${JSON.stringify(said)}`);
        assert(await page.locator(`${trow('Add the by-id endpoint')} [data-action="task-accept"]`).count() === 1, 'the refused task keeps its row in To review');
        // The refused save never reached the store; the other went once.
        assert((await saves(page)).map(d => d.id).join() === 'task-pilot-list', JSON.stringify(await saves(page)));
        assert(await page.locator(all).count() === 0, 'one task to review has no Accept all');
        await shot(page, `default-tasks-${name.toLowerCase()}-one-refused`);
        assert(errors.length === 0, errors.join(' | '));
      });
      await context.close().catch(() => {});
    }
  }

  // Plugin templates spec § 5: an invented plugin's note template in Default's Meetings, in the
  // template menu and in Make notes; the document made with it says "Plugin template" and its link
  // opens View.
  {
    const { page, context, errors } = await open({ theme: 'light', width: 1440, height: 900, hash: '#/meetings', meetings: true, patch: s => { s.noteTemplates = [...s.noteTemplates, FEEDBACK]; } });
    const sent = (op, test) => page.waitForFunction(([o, t]) => window.__bridgeCalls.some(([x, d]) => x === o && new Function('d', `return (${t})(d)`)(d)), [op, test]);
    await check('default: a plugin note template in the template menu and Make notes; its document says Plugin template and its link opens View', async () => {
      // A meeting waiting for Teams: its template menu.
      await filterSwitch(page, 'meeting-show-none');
      await select(page, 'mtg-sprint');
      const chip = '[data-menu="tpl-wait-mtg-sprint"]';
      await page.click(`${chip} > summary`);
      const labels = await page.locator(`${chip} .ws-menu-label`).evaluateAll(els => els.map(el => el.textContent));
      assert(labels.at(-1) === 'From plugins', labels.join('|'));
      const item = `${chip} [data-action="meeting-template"][data-template="${FEEDBACK.id}"]`;
      assert((await page.locator(item).textContent()).includes("From People templates"), "it names its plugin");
      await page.click(item);
      await sent('meeting_set', `d => d.meetingId === 'mtg-sprint' && d.template === ${JSON.stringify(FEEDBACK.id)}`);
      await page.waitForSelector(`${chip} > summary:has-text("Feedback")`);
      // A saved transcript without notes: Make notes with it sends its full id.
      await select(page, 'mtg-roadmap');
      const option = `.ws-mtg-make .ws-tpl-option:has(input[value="${FEEDBACK.id}"])`;
      await page.waitForSelector(option);
      assert((await page.locator(option).textContent()).includes('From People templates'), 'From <plugin> in Make notes');
      await page.click(option);
      await page.click('.ws-mtg-make button[type=submit]');
      await sent('meeting_notes', `d => d.meetingId === 'mtg-roadmap' && d.templateId === ${JSON.stringify(FEEDBACK.id)}`);
      const foot = '.ws-mtg-detail[data-panel="notes"] .ws-mtg-docfoot';
      await page.waitForSelector(`${foot}:has-text("Plugin template")`, { timeout: 15000 });
      assert(!(await page.locator(foot).innerText()).includes('Built-in template'), 'not a built-in');
      await settled(page);
      await shot(page, 'default-meetings-plugin-template-doc');
      const docMenu = `.ws-mtg-doctools [data-menu="doc-mtg-roadmap-${FEEDBACK.id}-left"]`;
      await page.click(`${docMenu} > summary`);
      const link = `${docMenu} [data-action="settings-tab"][data-template="${FEEDBACK.id}"]`;
      assert((await page.locator(link).textContent()).trim() === 'View the template', await page.locator(link).textContent());
      await page.click(link);
      await page.waitForSelector('.ws-ms-reader');
      assert(await hash(page) === '#/settings/meetings-templates', await hash(page));
      assert(await page.locator('.ws-settings-header h2').innerText() === 'Feedback', 'View of that template');
      await noOverflow(page, 'View from a document');
      assert(errors.length === 0, errors.join(' | '));
    });
    await context.close().catch(() => {});
  }
}
