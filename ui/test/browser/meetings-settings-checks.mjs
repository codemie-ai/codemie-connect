// Browser checks of Settings › Meetings (Task 5), run by workspace-e2e.mjs with its MOCKED native
// bridge: the fixture's meetings, templates and rules (withMeetings), and the library operations
// answered as library_ops.rs and MeetingSettings::apply do (refusals carry `field`). Transcripts &
// folders (Read Teams transcripts refused then allowed, the folder pattern, Change…, Show in
// Finder), Note templates (edit Meeting notes and save, Reset with Undo, add a skill, Edit the
// template from a document), Automatic rules (add, reorder, test a title, delete with Undo),
// Glossary & tags (typed and parsed without a re-render, then linked files) and Tasks. Both
// themes; 1440, 1000 and 1680 px; no horizontal overflow on any screen. Then a plugin's note
// template (plugin templates spec § 5) in Default and in Compact: From plugins, View, Edit a copy,
// Make default and Pin, and its text shown only as text.
const dialog = '.ws-modal[open]';
const submit = `${dialog} .ws-modal-footer button[type=submit]`;
const toggleOf = action => `label.ws-switch:has([data-action="${action}"])`;
/** An invented plugin's note template, as native lists it (contract fixture plugin-templates.json),
 *  and one whose every text is HTML. */
export const FEEDBACK = { blurb: 'Feedback for the people in the meeting.', color: '#2297F6', edited: false, extractTasks: true, icon: 'note', id: 'plugin.people.feedback', kind: 'plugin', name: 'Feedback', pluginId: 'people', pluginName: 'People templates', prompt: 'Write feedback for {{me}} from {{transcript}}', sections: ['summary', 'feedback'], skillPath: null };
export const EVIL = { ...FEEDBACK, id: 'plugin.evil.notes', name: 'Notes <img src=x onerror="window.__xss=1">', blurb: 'Blurb <b>bold</b>', prompt: 'Prompt <script>window.__ran=1</script>', pluginId: 'evil', pluginName: 'Evil <i>plugin</i>' };

export async function meetingSettingsChecks({ open, check, assert, shot, quiet, settled }) {
  const calls = async (page, op) => (await page.evaluate(() => window.__bridgeCalls)).filter(([o]) => o === op).map(([, d]) => d);
  const lastCall = async (page, op) => (await calls(page, op)).at(-1);
  const waitCall = (page, op, test = '() => true') => page.waitForFunction(([o, t]) => window.__bridgeCalls.some(([x, d]) => x === o && new Function('d', `return (${t})(d)`)(d)), [op, test]);
  const noOverflow = async (page, what) => {
    const overflow = await page.evaluate(() => Math.max(document.documentElement.scrollWidth - window.innerWidth, ...[...document.querySelectorAll('.ws-main, .ws-settings-panels, .ws-settings-content, .ws-ms-editor, .ws-ms-tpl-card, .ws-ms-rule, .ws-ms-md-card, .ws-ms-file-row, .ws-ms-pattern-preview, .ws-ms-location, .ws-ms-pins, .ws-modal[open] .ws-modal-body')].filter(el => el.clientWidth > 0).map(el => el.scrollWidth - el.clientWidth)));
    assert(overflow <= 0, `${what} overflows by ${overflow}px`);
  };
  const tab = async (page, id) => {
    await page.click(`.ws-settings-nav button[data-tab="${id}"]`);
    await page.waitForSelector(`.ws-settings-nav button[data-tab="${id}"][aria-current="page"]`);
    await quiet(page);
  };
  const dialogShot = async (page, name) => {
    await page.waitForTimeout(300);
    await shot(page, name);
  };
  const active = page => page.evaluate(() => {
    const el = document.activeElement;
    return { action: el?.dataset?.action || el?.dataset?.commit || el?.dataset?.msInput || '', id: el?.dataset?.id || '', tag: el?.tagName };
  });

  for (const theme of ['dark', 'light']) {
    for (const [width, height] of [[1440, 900], [1000, 760], [1680, 960]]) {
      const tag = `${theme}-${width}`;
      const { page, context, errors } = await open({ theme, width, height, hash: '#/settings/meetings-transcripts', meetings: true, transcriptsOff: true });
      await page.evaluate(() => { navigator.clipboard.writeText = async text => { window.__copied = text; }; });

      await check(`${tag}: settings meetings transcripts and folders`, async () => {
        await page.waitForSelector('.ws-ms-location');
        assert(await page.locator('.ws-settings-nav .ws-nav-group', { hasText: 'Meetings' }).count() === 1, 'the Meetings group');
        // Default has Tasks as the last item of Meetings, as the original did (Compact keeps it in
        // Workspace: settings-tasks-checks.mjs changes the view under an open menu): same ids.
        const order = await page.locator('.ws-settings-nav button[data-tab^="meetings-"]').evaluateAll(els => els.map(b => b.dataset.tab));
        assert(order.join() === 'meetings-transcripts,meetings-templates,meetings-rules,meetings-glossary,meetings-tasks', order.join());
        const meetingsGroupOrder = await page.locator('.ws-settings-nav .ws-nav-section:has(.ws-nav-group:has-text("Meetings")) button[data-action="settings-tab"]').evaluateAll(els => els.map(b => b.dataset.tab));
        assert(meetingsGroupOrder.join() === 'meetings-transcripts,meetings-templates,meetings-rules,meetings-glossary,meetings-tasks', meetingsGroupOrder.join());
        const toggle = '[data-action="meetings-settings-transcripts"]';
        assert(!await page.locator(toggle).isChecked(), 'off to begin with');
        // Declined in Microsoft: stays off and says why.
        await page.evaluate(() => { window.__consentDeclined = true; });
        await page.click(toggleOf('meetings-settings-transcripts'));
        await page.waitForSelector(`${dialog}:has-text("Read Teams transcripts?")`);
        await page.click(submit);
        await page.waitForSelector('.ws-ms-pending');
        await page.waitForSelector('.ws-ms-reason:has-text("permission request was declined")');
        assert(!await page.locator(toggle).isChecked(), 'still off after a refusal');
        let connect = await lastCall(page, 'graph_connect');
        assert(['meetings', 'transcripts'].every(c => connect.capabilities.includes(c)), JSON.stringify(connect));
        await noOverflow(page, 'transcripts refused');
        await shot(page, `${tag}-settings-meetings-transcripts-refused`);
        // Allowed: on, with the account it reads as.
        await page.evaluate(() => { window.__consentDeclined = false; });
        await page.click(toggleOf('meetings-settings-transcripts'));
        await page.click(submit);
        await page.waitForFunction(sel => document.querySelector(sel)?.checked, toggle, { timeout: 6000 });
        assert(await page.locator('.ws-ms-reason').count() === 0, 'no reason once allowed');
        assert(/Connected as taylor\.morgan@example\.test/.test(await page.locator('.ws-setting-row:has([data-action="meetings-settings-transcripts"])').innerText()), 'the account');
        connect = await lastCall(page, 'graph_connect');
        assert(['calendar', 'mail', 'chats', 'meetings', 'transcripts'].every(c => connect.capabilities.includes(c)), 'keeps every other capability');
        // The folder name pattern: the preview follows it.
        await page.click('label.ws-ms-radio-card:has(input[value="date-title"])');
        await waitCall(page, 'settings_update', 'd => d.meetings?.folderPattern === "date-title"');
        await page.waitForSelector('input[name="folderPattern"][value="date-title"]:checked');
        const names = await page.locator('.ws-ms-pattern-preview code').allInnerTexts();
        assert(names.length === 3 && names.every(n => /^\d{4}-\d{2}-\d{2}-[\p{L}\p{N}-]+\/$/u.test(n)), names.join(' | '));
        // Change…: a folder that isn't there is refused next to the location; one that is is used.
        await page.evaluate(() => { window.__meetingsPick = '/Volumes/Gone/Meetings'; });
        await page.click('[data-action="meetings-settings-root-pick"]');
        await page.waitForSelector('[data-error-for="meetings.root"]:has-text("That folder doesn’t exist")');
        await page.evaluate(() => { window.__dirs = ['/Volumes/Work/Meetings']; window.__meetingsPick = '/Volumes/Work/Meetings'; });
        await page.click('[data-action="meetings-settings-root-pick"]');
        await page.waitForSelector('.ws-ms-path:has-text("/Volumes/Work/Meetings")');
        await page.waitForSelector('.ws-toast:has-text("glossary.md was copied there.")');
        assert(await page.locator('[data-error-for="meetings.root"]').count() === 0, 'the refusal is gone');
        assert(await page.locator('.ws-ms-location .ws-badge').count() === 0, 'no Default badge');
        assert(await page.locator('[data-action="meetings-settings-root-default"]').count() === 1, 'Use the default');
        // Undo goes back to the default folder; choosing it again keeps it, and Use the default works too.
        await page.click('.ws-toast:has-text("Meetings saved before keep their folders") .ws-toast-action');
        await page.waitForSelector('.ws-ms-location .ws-badge');
        await page.click('[data-action="meetings-settings-root-pick"]');
        await page.waitForSelector('.ws-ms-path:has-text("/Volumes/Work/Meetings")');
        await noOverflow(page, 'a custom folder');
        await shot(page, `${tag}-settings-meetings-transcripts`);
        await page.click('[data-action="meetings-settings-root-default"]');
        await page.waitForSelector('.ws-ms-location .ws-badge');
        assert(await page.locator('[data-action="meetings-settings-root-default"]').count() === 0, 'back to the default');
        await page.click('[data-action="meetings-settings-root-reveal"]');
        await waitCall(page, 'meetings_reveal');
        // Keep original .vtt is a switch on its row.
        await page.click(toggleOf('meetings-settings-set') + ':has([data-key="keepVtt"])');
        await waitCall(page, 'settings_update', 'd => d.meetings?.keepVtt === false');
      });

      await check(`${tag}: note templates: edit Meeting notes and save, reset with Undo, add a skill`, async () => {
        await tab(page, 'meetings-templates');
        await page.waitForSelector('.ws-ms-tpl-card[data-template="meeting-notes"]');
        assert(await page.locator('.ws-ms-tpl-card').count() === 3, 'the three built-ins');
        assert(/default/i.test(await page.locator('.ws-ms-tpl-card[data-template="meeting-notes"] .ws-ms-tpl-badges').innerText()), 'Meeting notes is the default');
        // The choices only Compact's Meetings page uses say so: the card, and Pin in a template's menu.
        assert(await page.locator('.ws-card:has(h2:has-text("When you open a meeting")) .ws-card-body > p.ws-ms-view-note').innerText() === 'Used in Compact view.', 'the card says which view uses it');
        const tplMenu = '.ws-ms-tpl-card[data-template="meeting-notes"] details[data-menu="ms-tpl-meeting-notes"]';
        await page.click(`${tplMenu} > summary`);
        const pin = page.locator(`${tplMenu} .ws-menu-item:has(.ws-menu-hint)`);
        assert(await pin.count() === 1 && /^(Pin as a summary tab|Unpin from summary tabs)\s*Used in Compact view\.$/.test((await pin.innerText()).trim()), `the pin item: ${await pin.allInnerTexts()}`);
        const lines = await pin.evaluate(el => { const [label, hint] = [el.querySelector('span'), el.querySelector('.ws-menu-hint')].map(x => x.getBoundingClientRect()); const item = el.getBoundingClientRect(); return { under: hint.top >= label.top + 10, inside: hint.bottom <= item.bottom + 1 && hint.right <= item.right + 1 }; });
        assert(lines.under && lines.inside, `the line sits under the label, inside the item: ${JSON.stringify(lines)}`);
        // Found and scrolled in one step: the read that Keep original .vtt's save asks for above can
        // redraw the page up to 300 ms later, between Playwright's two. The menu stays open in it.
        await page.evaluate(sel => document.querySelector(sel).scrollIntoView({ block: 'nearest' }), `${tplMenu}[open] .ws-menu-item:has(.ws-menu-hint)`);
        await noOverflow(page, 'templates');
        await shot(page, `${tag}-settings-meetings-template-menu`);
        await page.click(`${tplMenu} > summary`);
        await page.waitForSelector(`${tplMenu}:not([open])`);
        await noOverflow(page, 'templates');
        await shot(page, `${tag}-settings-meetings-templates`);
        await page.click('.ws-ms-tpl-open[data-id="meeting-notes"]');
        await page.waitForSelector('.ws-ms-editor .ws-ms-editor-bar:has-text("Saved")');
        assert(await page.locator('.ws-settings-header h2').innerText() === 'Meeting notes', 'the editor names the template');
        assert(await page.locator('[data-action="meetings-settings-tpl-reset"]').count() === 0, 'no Reset before an edit');
        // The latest notes made with it: the Philips sync's document.
        await page.waitForSelector('.ws-ms-latest .ws-md h3');
        assert(/Philips CodeMie conversations syncup/.test(await page.locator('.ws-ms-latest .ws-mtg-card-head p').innerText()), 'which meeting');
        // Type at the end: only the bar changes, the textarea and its caret stay.
        const prompt = '[data-ms-input="tpl-prompt"]';
        await page.click(prompt);
        await page.$eval(prompt, el => { window.__prompt = el; el.setSelectionRange(el.value.length, el.value.length); });
        await page.keyboard.type('\nFocus on decisions. ');
        await page.waitForSelector('.ws-ms-editor-bar.ws-ms-dirty:has-text("Unsaved changes")');
        assert(await page.$eval(prompt, el => el === window.__prompt && document.activeElement === el && el.selectionStart === el.value.length), 'same textarea, caret at the end');
        await page.click('[data-action="meetings-settings-tpl-var"][data-v="{{wishes}}"]');
        assert(await page.$eval(prompt, el => el === window.__prompt && el.value.endsWith('Focus on decisions. {{wishes}}')), 'the variable goes in at the caret');
        await page.click('label.ws-check:has([data-action="meetings-settings-tpl-section"][data-s="risks"])');
        assert(await page.$eval(prompt, el => el === window.__prompt), 'a section never re-renders the editor');
        assert(await page.locator('[data-action="meetings-settings-tpl-section"][data-s="risks"]').isChecked(), 'Risks is ticked');
        await page.waitForTimeout(200);
        await noOverflow(page, 'the editor');
        await shot(page, `${tag}-settings-meetings-template-editor`);
        await page.click('[data-action="meetings-settings-tpl-save"]');
        await page.waitForSelector('.ws-ms-editor-bar:not(.ws-ms-dirty):has-text("Saved")');
        const saved = await lastCall(page, 'template_save');
        assert(saved.id === 'meeting-notes' && saved.prompt.endsWith('Focus on decisions. {{wishes}}') && saved.sections.at(-1) === 'risks', JSON.stringify(saved).slice(0, 200));
        await page.waitForSelector('.ws-toast:has-text("Saved “Meeting notes”")');
        await page.waitForSelector('[data-action="meetings-settings-tpl-reset"][data-id="meeting-notes"]');
        // Back to the list: Edited, and Reset to built-in in its menu, with Undo.
        await page.click('[data-action="meetings-settings-tpl-close"]');
        await page.waitForSelector('.ws-ms-tpl-card[data-template="meeting-notes"] .ws-badge-warning:has-text("Edited")');
        assert((await active(page)).id === 'meeting-notes', 'focus back on its card');
        await page.click('.ws-ms-tpl-card[data-template="meeting-notes"] .ws-menu > summary');
        await page.click('.ws-ms-tpl-card[data-template="meeting-notes"] [data-action="meetings-settings-tpl-reset"]');
        await page.waitForFunction(() => !document.querySelector('.ws-ms-tpl-card[data-template="meeting-notes"] .ws-badge-warning'));
        await page.waitForFunction(() => document.activeElement?.matches('.ws-ms-tpl-card[data-template="meeting-notes"] .ws-menu > summary'));
        await page.click('.ws-toast:has-text("back to the built-in version") .ws-toast-action');
        await page.waitForSelector('.ws-ms-tpl-card[data-template="meeting-notes"] .ws-badge-warning:has-text("Edited")');
        // Add a skill found on this Mac.
        await page.evaluate(() => { window.__skills = [{ name: 'interview-review', path: '/Users/qa/.claude/skills/interview-review/SKILL.md', description: 'Assessment of an interview you ran, judged against a role profile.' }]; });
        await page.click('[data-action="meetings-settings-skill-add"]');
        await page.waitForSelector(`${dialog}:has-text("Use a skill as a note template")`);
        assert(await page.locator(`${dialog} input[name="skill"]:checked`).count() === 1, 'the skill is picked');
        await noOverflow(page, 'the skill dialog');
        await dialogShot(page, `${tag}-settings-meetings-add-skill`);
        await page.click(submit);
        await page.waitForSelector('.ws-ms-tpl-card:has-text("Interview review") .ws-badge-purple');
        const skill = await lastCall(page, 'template_save');
        assert(skill.kind === 'skill' && skill.skillPath === '/Users/qa/.claude/skills/interview-review/SKILL.md', JSON.stringify(skill));
        // A path that isn't a skill is refused next to the field and the dialog stays.
        await page.click('[data-action="meetings-settings-skill-add"]');
        await page.waitForSelector(`${dialog} input[name="path"]`);
        await page.fill(`${dialog} input[name="path"]`, 'skills/x.md');
        await page.click(submit);
        await page.waitForSelector(`${dialog} [data-error-for="skillPath"]:has-text("full path")`);
        await page.keyboard.press('Escape');
        await page.waitForFunction(() => !document.querySelector('.ws-modal[open]'));
        await noOverflow(page, 'templates with a skill');
        // One of your own: New template, Save, then Delete (it asks first).
        await page.click('[data-action="meetings-settings-tpl-new"]');
        await page.waitForSelector('.ws-ms-editor-bar:has-text("Not saved yet")');
        assert((await active(page)).action === 'tpl-name', 'focus on its name');
        await page.fill('[data-ms-input="tpl-name"]', 'Client recap');
        await page.waitForSelector('.ws-settings-header h2:has-text("Client recap")');
        await page.click('[data-action="meetings-settings-tpl-save"]');
        await page.waitForSelector('.ws-ms-editor-bar:not(.ws-ms-dirty):has-text("Saved")');
        await page.click('[data-action="meetings-settings-tpl-close"]');
        await page.waitForSelector('.ws-ms-tpl-card:has-text("Client recap") .ws-badge-info');
        await noOverflow(page, 'templates of every kind');
        await shot(page, `${tag}-settings-meetings-templates-all`);
        const skillId = await page.locator('.ws-ms-tpl-card:has-text("Interview review")').getAttribute('data-template');
        const recapId = await page.locator('.ws-ms-tpl-card:has-text("Client recap")').getAttribute('data-template');
        // "When you open a meeting": pin Short summary, then Meeting notes, from a template's ⋯;
        // Move up puts Meeting notes first; Open a meeting on → Transcript.
        await page.click('.ws-ms-tpl-card[data-template="short-summary"] .ws-menu > summary');
        await page.click('.ws-ms-tpl-card[data-template="short-summary"] [data-action="meetings-settings-pin"]');
        await waitCall(page, 'settings_update', "d => JSON.stringify(d.meetings?.summaryTabs) === JSON.stringify(['short-summary'])");
        await page.waitForSelector('.ws-ms-pins li[data-pin="short-summary"]');
        await page.click('.ws-ms-tpl-card[data-template="meeting-notes"] .ws-menu > summary');
        await page.click('.ws-ms-tpl-card[data-template="meeting-notes"] [data-action="meetings-settings-pin"]');
        await waitCall(page, 'settings_update', "d => JSON.stringify(d.meetings?.summaryTabs) === JSON.stringify(['short-summary','meeting-notes'])");
        await page.waitForSelector('.ws-ms-pins li[data-pin="meeting-notes"]');
        await page.click('.ws-ms-pins li[data-pin="meeting-notes"] [data-action="meetings-settings-pin-move"][data-d="-1"]');
        await waitCall(page, 'settings_update', "d => JSON.stringify(d.meetings?.summaryTabs) === JSON.stringify(['meeting-notes','short-summary'])");
        await page.waitForFunction(() => [...document.querySelectorAll('.ws-ms-pins li')].map(li => li.dataset.pin).join() === 'meeting-notes,short-summary');
        await page.click('[data-action="meetings-settings-open-on"][data-v="transcript"]');
        await waitCall(page, 'settings_update', "d => d.meetings?.openOn === 'transcript'");
        await page.waitForSelector('[data-action="meetings-settings-open-on"][data-v="transcript"][aria-pressed="true"]');
        await noOverflow(page, 'the open-a-meeting card');
        await shot(page, `${tag}-settings-meetings-open`);
        // Pin the other two templates to reach four: "Pin a summary" disables, for a mouse
        // (aria-disabled + pointer-events:none) and for the keyboard (tabindex="-1", and Enter/
        // Space on it blocked outright even while focused).
        await page.click(`.ws-ms-tpl-card[data-template="${skillId}"] .ws-menu > summary`);
        await page.click(`.ws-ms-tpl-card[data-template="${skillId}"] [data-action="meetings-settings-pin"]`);
        await waitCall(page, 'settings_update', 'd => (d.meetings?.summaryTabs || []).length === 3');
        await page.click(`.ws-ms-tpl-card[data-template="${recapId}"] .ws-menu > summary`);
        await page.click(`.ws-ms-tpl-card[data-template="${recapId}"] [data-action="meetings-settings-pin"]`);
        await waitCall(page, 'settings_update', 'd => (d.meetings?.summaryTabs || []).length === 4');
        await page.waitForSelector('[data-menu="ms-pin-add"] > summary[aria-disabled="true"][tabindex="-1"]');
        await page.focus('[data-menu="ms-pin-add"] > summary');
        await page.keyboard.press('Enter');
        await page.waitForTimeout(150);
        assert(await page.locator('[data-menu="ms-pin-add"][open]').count() === 0, 'Enter must not open the disabled menu');
        await page.keyboard.press(' ');
        await page.waitForTimeout(150);
        assert(await page.locator('[data-menu="ms-pin-add"][open]').count() === 0, 'Space must not open the disabled menu');
        const mine = recapId;
        await page.click(`.ws-ms-tpl-card[data-template="${mine}"] .ws-menu > summary`);
        await page.click(`.ws-ms-tpl-card[data-template="${mine}"] [data-action="meetings-settings-tpl-delete"]`);
        await page.waitForSelector(`${dialog}:has-text("Delete “Client recap”?")`);
        await page.waitForTimeout(450);
        await page.click(submit);
        await page.waitForFunction(id => !document.querySelector(`.ws-ms-tpl-card[data-template="${id}"]`), mine);
        await page.waitForFunction(() => !document.querySelector('.ws-modal[open]') && document.activeElement?.dataset.action === 'meetings-settings-tpl-new');
      });

      if (width === 1440) {
        await check(`${tag}: Edit the template from a document opens that template`, async () => {
          await page.click('.ws-nav button[data-route=meetings]');
          await page.click('[data-menu="meetings-filter"] > summary');
          await page.click('[data-menu="meetings-filter"] [data-action="meeting-filter"][data-filter="all"]');
          await page.click('.ws-mtg-row[data-id="mtg-philips"]');
          // Default's Notes section, as in the original.
          const notesTab = '[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-notes"]';
          await page.waitForSelector(notesTab);
          if (await page.locator(`${notesTab}[aria-selected="true"]`).count() === 0) await page.click(notesTab);
          // The document's ⋯ is the last menu of the toolbar over the notes.
          const docMenu = '.ws-mtg-doctools [data-menu="doc-mtg-philips-meeting-notes-left"]';
          await page.waitForSelector(`${docMenu} > summary`);
          await settled(page);
          await page.click(`${docMenu} > summary`);
          await page.click(`${docMenu} [data-action="settings-tab"][data-template="meeting-notes"]`);
          await page.waitForSelector('.ws-ms-editor [data-ms-input="tpl-name"]');
          assert(await page.$eval('[data-ms-input="tpl-name"]', el => el.value) === 'Meeting notes', 'that template');
          assert(await page.evaluate(() => location.hash) === '#/settings/meetings-templates', 'the hash');
          await page.click('[data-action="meetings-settings-tpl-close"]');
          await page.waitForSelector('.ws-ms-tpl-grid');
        });
      }

      await check(`${tag}: automatic rules: add, reorder, test a title, delete with Undo`, async () => {
        await tab(page, 'meetings-rules');
        await page.waitForSelector('.ws-ms-rule[data-rule="r-standup"]');
        assert(await page.locator('.ws-ms-rules .ws-ms-rule').count() === 2, 'two rules');
        await page.click('[data-action="meetings-settings-rule-add"]');
        await page.waitForFunction(() => document.querySelectorAll('.ws-ms-rules .ws-ms-rule').length === 3 && document.activeElement?.dataset.commit === 'meetings-settings-rule-value');
        const id = (await active(page)).id;
        await page.keyboard.type('Philips');
        await page.keyboard.press('Enter');
        await waitCall(page, 'meeting_rule_save', `d => d.id === ${JSON.stringify(id)} && d.value === 'Philips'`);
        await page.selectOption(`.ws-ms-rule[data-rule="${id}"] select[data-k="template"]`, 'short-summary');
        await waitCall(page, 'meeting_rule_save', `d => d.id === ${JSON.stringify(id)} && d.template === 'short-summary'`);
        // Move it above the Philips company rule; focus stays on it.
        await settled(page);
        await page.click(`[data-action="meetings-settings-rule-move"][data-id="${id}"][data-d="-1"]`);
        await waitCall(page, 'meeting_rule_order');
        await page.waitForFunction(i => document.querySelectorAll('.ws-ms-rules .ws-ms-rule')[1]?.dataset.rule === i, id);
        await page.waitForFunction(i => document.activeElement?.dataset.id === i, id);
        // The tester follows the order as it is typed.
        await page.fill('[data-ms-input="test-title"]', 'Philips weekly sync');
        await page.fill('[data-ms-input="test-people"]', '4');
        await page.waitForSelector('.ws-ms-test-result:has-text("Short summary"):has-text("Rule 2: title contains “Philips”")');
        assert((await active(page)).action === 'test-people', 'the tester keeps focus');
        await noOverflow(page, 'rules');
        await shot(page, `${tag}-settings-meetings-rules`);
        // Delete it: focus moves to the next rule; Undo puts it back where it was.
        await page.click(`[data-action="meetings-settings-rule-delete"][data-id="${id}"]`);
        await page.waitForFunction(() => document.querySelectorAll('.ws-ms-rules .ws-ms-rule').length === 2);
        await page.waitForFunction(() => document.activeElement?.dataset.action === 'meetings-settings-rule-delete' && document.activeElement?.dataset.id === 'r-philips');
        await page.click('.ws-toast:has-text("Rule deleted") .ws-toast-action');
        await page.waitForFunction(i => document.querySelectorAll('.ws-ms-rules .ws-ms-rule')[1]?.dataset.rule === i, id);
        await page.waitForFunction(i => document.activeElement?.dataset.id === i, id);
        await page.waitForSelector('.ws-ms-test-result:has-text("Rule 2")');
      });

      await check(`${tag}: a glossary not read whole is read-only and never saved, until Try again`, async () => {
        // glossary.md can't be opened; tags.md is longer than 100 KB.
        await page.evaluate(() => { window.__textRead = { glossary: 'unreadable', tags: 'cut' }; });
        await tab(page, 'meetings-glossary');
        await page.waitForSelector('[data-md-card="glossary"] .ws-ms-md-unread[role="alert"]:has-text("can’t read glossary.md")');
        await page.waitForSelector('[data-md-card="tags"] .ws-ms-md-unread:has-text("longer than 100 KB")');
        await page.waitForSelector('[data-md-card="tags"] .ws-ms-md-preview code:has-text("pilot")');
        assert(await page.locator('[data-md-card] textarea').count() === 0, 'no editor for a text not read whole');
        assert(await page.locator('[data-action="meetings-settings-md-reset"]').count() === 0, 'nothing to restore');
        assert(!(await page.locator('[data-md-card="glossary"]').innerText()).includes('Your text is still here'), 'no false promise');
        await noOverflow(page, 'a glossary not read');
        await shot(page, `${tag}-settings-meetings-glossary-unread`);
        // Keys pressed reach no editor, and nothing is saved.
        const saves = (await calls(page, 'meeting_text_save')).length;
        await page.focus('[data-action="meetings-settings-md-reread"][data-k="glossary"]');
        await page.keyboard.type('xyz');
        await page.waitForTimeout(900);
        assert((await calls(page, 'meeting_text_save')).length === saves, 'nothing is saved over a file Connect could not read');
        // Readable again: Try again shows the editors.
        await page.evaluate(() => { window.__textRead = {}; });
        await page.click('[data-action="meetings-settings-md-reread"][data-k="glossary"]');
        await page.waitForSelector('[data-ms-input="md"][data-k="glossary"]');
        await page.click('[data-action="meetings-settings-md-reread"][data-k="tags"]');
        await page.waitForSelector('[data-ms-input="md"][data-k="tags"]');
      });

      await check(`${tag}: glossary typed and parsed without a re-render, then linked files`, async () => {
        await tab(page, 'meetings-glossary');
        const area = '[data-ms-input="md"][data-k="glossary"]';
        await page.waitForSelector(area);
        await page.click(area);
        await page.$eval(area, el => { window.__md = el; el.setSelectionRange(el.value.length, el.value.length); });
        await page.keyboard.type('- **Jeroen** — heard as “Yeroen”');
        await page.waitForSelector('[data-md-summary="glossary"] .ws-ms-md-pairs li:has-text("Yeroen"):has-text("Jeroen")');
        assert(await page.$eval(area, el => el === window.__md && document.activeElement === el && el.selectionStart === el.value.length), 'same textarea, caret at the end');
        await page.waitForSelector('[data-md-status="glossary"]:has-text("Saved")');
        const saved = await lastCall(page, 'meeting_text_save');
        assert(saved.name === 'glossary' && saved.text.endsWith('- **Jeroen** — heard as “Yeroen”'), JSON.stringify(saved));
        assert(await page.$eval(area, el => el === window.__md), 'saving never re-renders the editor');
        await noOverflow(page, 'the glossary');
        await shot(page, `${tag}-settings-meetings-glossary`);
        // Preview, then Write again with the text kept.
        await page.click('[data-action="meetings-settings-md-tab"][data-k="glossary"][data-v="preview"]');
        await page.waitForSelector('[data-md-card="glossary"] .ws-ms-md-preview strong:has-text("Jeroen")');
        await page.click('[data-action="meetings-settings-md-tab"][data-k="glossary"][data-v="write"]');
        assert((await page.$eval(area, el => el.value)).includes('Yeroen'), 'the text is kept');
        // Restore the example (tags), with Undo.
        await page.click('[data-action="meetings-settings-md-reset"][data-k="tags"]');
        await page.waitForSelector('[data-md-summary="tags"]:has-text("10 tags")');
        await page.click('.ws-toast:has-text("back to the example") .ws-toast-action');
        await page.waitForSelector('[data-md-summary="tags"]:has-text("0 tags")');
        // Files I already keep: two paths, read-only, nothing to restore.
        await page.evaluate(() => {
          window.__files = { '/Users/qa/knowledge/TERMS_TAXONOMY.md': '## Me\n**Taylor Morgan** — also “Taylor”\n\n## Terms\n- **LiteLLM** — heard as “light LLM”\n', '/Users/qa/knowledge/TAG_TAXONOMY.md': '- `meeting`\n- `pilot`\n' };
        });
        await page.click('label.ws-ms-radio-card:has(input[value="file"])');
        await page.waitForSelector('[data-commit="meetings-settings-field"][data-key="glossaryFile"]');
        await page.fill('[data-key="glossaryFile"]', 'knowledge/TERMS_TAXONOMY.md');
        await page.keyboard.press('Enter');
        await page.waitForSelector('[data-error-for="meetings.glossaryFile"]:has-text("full path")');
        await page.fill('[data-key="glossaryFile"]', '/Users/qa/knowledge/TERMS_TAXONOMY.md');
        await page.keyboard.press('Enter');
        await page.waitForFunction(() => !document.querySelector('[data-error-for="meetings.glossaryFile"]'));
        await page.fill('[data-key="tagsFile"]', '/Users/qa/knowledge/TAG_TAXONOMY.md');
        await page.keyboard.press('Enter');
        await page.waitForSelector('[data-md-card="tags"] .ws-ms-md-linked:has-text("/Users/qa/knowledge/TAG_TAXONOMY.md")');
        await page.waitForSelector('[data-md-card="glossary"] .ws-ms-md-linked:has-text("Read from")');
        await page.waitForSelector('[data-md-summary="glossary"] .ws-ms-md-pairs li:has-text("LiteLLM")');
        assert(await page.locator('[data-ms-input="md"]').count() === 0, 'no editor for a linked file');
        assert(await page.locator('[data-action="meetings-settings-md-reset"]').count() === 0, 'nothing to restore');
        assert(await page.locator('[data-action="meetings-settings-md-tab"]').count() === 0, 'no Write/Preview');
        await noOverflow(page, 'linked files');
        await shot(page, `${tag}-settings-meetings-glossary-linked`);
        // Back here in Connect: the typed glossary is still there.
        await page.click('label.ws-ms-radio-card:has(input[value="connect"])');
        await page.waitForSelector(`${area}`);
        await page.waitForFunction(sel => document.querySelector(sel)?.value.includes('Yeroen'), area);
      });

      await check(`${tag}: tasks settings and no page errors`, async () => {
        await tab(page, 'meetings-tasks');
        await page.waitForSelector('[data-key="columns.todo"]');
        await page.click(toggleOf('meetings-settings-set') + ':has([data-key="review"])');
        await waitCall(page, 'settings_update', 'd => d.meetings?.review === false');
        await page.waitForFunction(() => document.querySelector('[data-key="review"]') && !document.querySelector('[data-key="review"]').checked);
        await page.fill('[data-key="columns.todo"]', 'Next up');
        await page.keyboard.press('Enter');
        await waitCall(page, 'settings_update', 'd => d.meetings?.columns?.todo === "Next up"');
        await page.waitForSelector('.ws-setting-row:has([data-key="review"]):has-text("“Next up”")');
        // Its usual name again: the custom one is removed.
        await page.fill('[data-key="columns.todo"]', '');
        await page.keyboard.press('Enter');
        await waitCall(page, 'settings_update', 'd => d.meetings?.columns && d.meetings.columns.todo === null');
        await page.selectOption('select[data-key="doneDays"]', '30');
        await waitCall(page, 'settings_update', 'd => d.meetings?.doneDays === 30');
        await noOverflow(page, 'tasks');
        await shot(page, `${tag}-settings-meetings-tasks`);
        assert(errors.length === 0, errors.join('\n'));
      });
      await context.close().catch(() => {});
    }
  }

  // ---------------------------------------------------------------- note templates from plugins
  for (const [view, theme, width, height] of [['default', 'dark', 1440, 900], ['compact', 'light', 1000, 760]]) {
    const tag = `${view}-${theme}-${width}`;
    const { page, context, errors } = await open({ theme, width, height, hash: '#/settings/meetings-templates', meetings: true, settings: { view }, patch: s => { s.noteTemplates = [...s.noteTemplates, FEEDBACK, EVIL]; } });
    const card = `.ws-ms-tpl-card[data-template="${FEEDBACK.id}"]`;
    await check(`${tag}: plugin note templates: From plugins, View read-only and back, Edit a copy, Make default and Pin${view === 'compact' ? ' (Default only: Compact hides the pins)' : ''}`, async () => {
      await page.waitForSelector(card);
      const groups = await page.locator('.ws-ms-group-title').evaluateAll(els => els.map(h => h.firstChild.textContent));
      assert(groups.at(-1) === 'From plugins', groups.join());
      assert(await page.locator(`${card}:has-text("From People templates")`).count() === 1, 'the card names its plugin');
      // ⋯: View, Edit a copy, Make default, Pin (Default only); no Edit, Reset or Delete.
      await page.click(`${card} .ws-menu > summary`);
      const items = await page.locator(`${card} .ws-menu-item`).evaluateAll(els => els.map(b => b.dataset.action));
      assert(items.join() === `meetings-settings-tpl-view,meetings-settings-tpl-dup,meetings-settings-tpl-default${view === 'compact' ? '' : ',meetings-settings-pin'}`, items.join());
      // Compact hides the old strip's choices: no "When you open a meeting" card.
      assert(await page.locator('.ws-card:has([data-action="meetings-settings-open-on"]), [data-menu="ms-pin-add"]').count() === (view === 'compact' ? 0 : 2), `${view}: the open-a-meeting card`);
      await page.keyboard.press('Escape');
      // View from the card's button: read-only, the way back in the header, focus on Edit a copy.
      await page.click(`${card} .ws-ms-tpl-open`);
      await page.waitForSelector('.ws-ms-reader');
      assert(await page.locator('.ws-settings-header h2').innerText() === 'Feedback', 'the header names it');
      assert(await page.locator('.ws-settings-panels input, .ws-settings-panels textarea, .ws-settings-panels select, [data-action="meetings-settings-tpl-save"]').count() === 0, 'no field and no Save');
      const read = await page.locator('.ws-ms-reader').innerText();
      for (const text of ['Feedback for the people in the meeting.', 'From People templates', 'Write feedback for {{me}} from {{transcript}}', 'Summary', 'Finds tasks', 'Plugin template', 'Edit a copy']) assert(read.includes(text), `View shows ${text}`);
      await page.waitForFunction(() => document.activeElement?.dataset.action === 'meetings-settings-tpl-dup');
      await noOverflow(page, 'View');
      await shot(page, `${tag}-settings-meetings-plugin-view`);
      await page.click('[data-action="meetings-settings-tpl-view-close"]');
      await page.waitForSelector(card);
      await page.waitForFunction(id => document.activeElement?.matches(`.ws-ms-tpl-open[data-id="${id}"]`), FEEDBACK.id);
      // Edit a copy from View: one custom template_save, the copy open in the editor, nothing else written.
      const before = { save: (await calls(page, 'template_save')).length, settings: (await calls(page, 'settings_update')).length };
      await page.click(`${card} .ws-ms-tpl-open`);
      await page.click('.ws-ms-reader [data-action="meetings-settings-tpl-dup"]');
      await page.waitForSelector('.ws-ms-editor:not(.ws-ms-reader) [data-ms-input="tpl-name"]');
      assert(await page.$eval('[data-ms-input="tpl-name"]', el => el.value) === 'Feedback (copy)', 'the copy is open');
      const saves = (await calls(page, 'template_save')).slice(before.save);
      assert(saves.length === 1 && saves[0].kind === 'custom' && !('id' in saves[0]) && saves[0].prompt === FEEDBACK.prompt && saves[0].sections.join() === 'summary,feedback' && saves[0].color === FEEDBACK.color && saves[0].icon === 'note' && saves[0].extractTasks === true, JSON.stringify(saves));
      assert((await calls(page, 'settings_update')).length === before.settings, 'the default and pins are not touched');
      await page.click('[data-action="meetings-settings-tpl-close"]');
      await page.waitForSelector(card);
      assert(await page.locator('.ws-ms-tpl-card:has-text("Feedback (copy)")').count() === 1, 'the copy is one of yours');
      // Make default and Pin from the ⋯.
      await settled(page);
      await page.click(`${card} .ws-menu > summary`);
      await page.click(`${card} [data-action="meetings-settings-tpl-default"]`);
      await waitCall(page, 'settings_update', `d => d.meetings?.defaultTemplate === ${JSON.stringify(FEEDBACK.id)}`);
      await page.waitForSelector(`${card} .ws-badge:has-text("Default")`);
      if (view !== 'compact') {
        await settled(page);
        await page.click(`${card} .ws-menu > summary`);
        await page.click(`${card} [data-action="meetings-settings-pin"]`);
        await waitCall(page, 'settings_update', `d => (d.meetings?.summaryTabs || []).includes(${JSON.stringify(FEEDBACK.id)})`);
        await page.waitForSelector(`.ws-ms-pins li[data-pin="${FEEDBACK.id}"]:has-text("Feedback")`);
      }
      await noOverflow(page, 'Note templates with plugin templates');
      await shot(page, `${tag}-settings-meetings-plugin-templates`);
    });
    await check(`${tag}: a plugin template's HTML shows as text on its card and in View`, async () => {
      const evil = `.ws-ms-tpl-card[data-template="${EVIL.id}"]`;
      await page.waitForSelector(evil);
      assert((await page.locator(evil).innerText()).includes('Notes <img src=x onerror="window.__xss=1">'), 'the name as text');
      await page.click(`${evil} .ws-ms-tpl-open`);
      await page.waitForSelector('.ws-ms-reader');
      const read = await page.locator('.ws-ms-reader').innerText();
      for (const text of ['Blurb <b>bold</b>', 'From Evil <i>plugin</i>', 'Prompt <script>window.__ran=1</script>']) assert(read.includes(text), text);
      assert(await page.locator('.ws-settings-panels img, .ws-settings-panels script, .ws-settings-panels b, .ws-settings-panels i').count() === 0, 'no element from the template');
      assert(await page.evaluate(() => window.__xss === undefined && window.__ran === undefined), 'nothing ran');
      await page.click('[data-action="meetings-settings-tpl-view-close"]');
      assert(errors.length === 0, errors.join('\n'));
    });
    await context.close().catch(() => {});
  }

  // Knowledge (`obsidian` 1.3.0) in Settings › Meetings: default vault on Transcripts and per-rule Knowledge vault.
  {
    const { page, context, errors } = await open({ theme: 'dark', width: 1440, height: 900, hash: '#/settings/meetings-transcripts', meetings: true, tasks: true });
    await check('settings Meetings Knowledge sync: default vault on Transcripts and per-rule Knowledge vault', async () => {
      await page.evaluate(() => window.__enableObsidianMock());
      await page.waitForSelector('.ws-plugin-nav [data-action="plugin-page"][data-plugin-id="obsidian"]', { timeout: 8000 });
      await tab(page, 'meetings-transcripts');
      await page.waitForSelector('select[data-key="defaultKnowledgeVault"]');
      await page.selectOption('select[data-key="defaultKnowledgeVault"]', 'my-ai-twin');
      await waitCall(page, 'settings_update', 'd => d.meetings?.defaultKnowledgeVault === "my-ai-twin"');
      await noOverflow(page, 'transcripts Knowledge sync card');
      await shot(page, 'dark-1440-settings-meetings-kn-transcripts');

      await tab(page, 'meetings-rules');
      await page.waitForSelector('.ws-ms-rule[data-rule="r-philips"] select[data-k="knowledgeVault"]');
      await page.selectOption('.ws-ms-rule[data-rule="r-philips"] select[data-k="knowledgeVault"]', 'client-engagements');
      await waitCall(page, 'meeting_rule_save', 'd => d.id === "r-philips" && d.knowledgeVault === "client-engagements"');
      await page.waitForSelector('.ws-ms-rule[data-rule="r-philips"] .ws-kn-rule-badge:has-text("Client Engagements")');
      await noOverflow(page, 'rules Knowledge vault selector');
      await shot(page, 'dark-1440-settings-meetings-kn-rules');
      assert(errors.length === 0, errors.join('\n'));
    });
    await context.close().catch(() => {});
  }
}
