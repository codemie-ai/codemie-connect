// The real-app tour's stops (design docs/superpowers/specs/2026-11-24-real-app-tour-design.md § 6):
// pure data that `runner.js` walks inside the tour build's own window. Each stop names its route,
// view, theme and width, an optional in-app action (a name from `ACTIONS` in runner.js, with its
// argument), the checks that must hold on screen and the features of `coverage.js` it shows.
//
// Every selector is the one the browser check set of that feature already uses (named per stop),
// so the tour and the browser run look at the same things.
//
// A check is `{name, selector, text?, exact?, order?, notText?, count?, min?, absent?, before?, ids?, css?}`:
// - `selector` alone: at least one visible match;
// - `text`: the matches' text holds it (a list: holds each; with `order`, in that order);
// - `exact`: the first match's text, whitespace folded, is exactly it;
// - `count` / `min`: exactly / at least that many visible matches;
// - `absent`: no visible match;
// - `notText`: the matches' text holds none of these;
// - `before`: the first match comes before the first match of this selector in the page;
// - `ids`: the matches' `data-id`s start with these, in order;
// - `css`: `[property, value]` of the first match's computed style.
// `before` (optional) runs before the route opens: it puts the app where the stop starts from, so a
// check can't pass on what an earlier stop left. Its ops aren't counted.
// `after` (optional) puts back what the stop changed; with `always`, also when a step failed.
// `scroll` (optional) names the part to scroll into view before the capture.
// `expectRefused` (optional) names the refusals the stop legitimately hits (the window gate's or
// Rust's); any other refusal during the stop fails it, and so does an expected one that never came.
// A menu-bar check is `{name, fact, equals?, min?}` over `tour_menu_bar`'s answer.
// `noOverflow` is added to every captured stop by the runner.

/**
 * The seed's ids, as `scripts/tour/seed.mjs` exports them (`ui/` can't import `scripts/`; a test
 * pins the two equal).
 */
export const SEED_IDS = {
  teams1to1: 'c-reply-1',
  groupChat: 'c-reply-2',
  priyaMail: 'm-reply-1',
  voiceMail: 'm-reply-2',
  critical: 'm-critical',
  readyMeeting: 'mtg-philips',
  notesFormMeeting: 'mtg-roadmap',
  checkWithTask: 'task-marek',
  triageRun: 'run-triage',
  fallbackRun: 'run-triage',
  askDone: 'ask-7f2c',
  askFailed: 'ask-3a9e',
  askQueued: 'ask-51bd',
};

/** The heights and widths the tour sizes its window to (the browser run's widths). */
export const HEIGHT = 900;
export const WIDTHS = [1000, 1440, 1680];

const MTG = `#/meetings/${SEED_IDS.readyMeeting}/notes`;
/** Compact's tab for a meeting section (Default draws Default's meeting in its section). */
const SEC_TAB = tab => `.ws-mtg-sec-tab[data-tab="${tab}"]`;
const crow = id => `.ws-crow-body[data-message-id="${id}"]`;
const read = id => `.ws-read[data-message-id="${id}"]`;
const bar = sel => `${sel} .ws-reply-bar`;
/** The reply bar's direct controls (reply-checks.mjs `barControls`). */
const controls = sel => `${sel} .ws-reply-bar > button, ${sel} .ws-reply-bar > details`;
const TODAY_MORE = '.ws-today-actions details[data-menu="today-more"]';
const MEETING_MORE = `.ws-mtg-head .ws-menu[data-menu="meeting-${SEED_IDS.readyMeeting}"]`;
const TASK = id => `.ws-tdate-row[data-task="${id}"]`;

/** The seed's AI settings (scripts/tour/seed.mjs; a test pins the two equal): the chooser stop
 *  clears the default to open the chooser, then saves these back. */
export const SEED_AI = {
  defaultProfile: 'claude', defaultModel: null, defaultFallback: null,
  routes: {
    triage: { profile: 'codemie:local-ollama', model: null, fallback: 'claude' },
    commitments: { profile: 'codemie:local-ollama', model: null, fallback: null },
    ask: { profile: 'claude', model: null, fallback: null },
  },
  plugins: {},
};
const NAV_IDS = ['today', 'inbox', 'calendar', 'meetings', 'tasks', 'automations', 'analytics'];
const SHOW_ALL = { name: 'mutate', arg: { op: 'settings_update', data: { hiddenPages: [] } } };
const click = arg => ({ name: 'click', arg });
const menu = arg => ({ name: 'menu', arg });
const until = arg => ({ name: 'until', arg });
const expect = check => ({ name: 'expect', arg: check });
const settings = data => ({ name: 'mutate', arg: { op: 'settings_update', data } });

/** Stops added after spec § 6's first table (Task 6's fix rounds): every built feature of steps
 *  0–7 that T01–T31 didn't check. They change state only through in-app clicks and store actions.
 *  Most put back what they changed (`after`); T50 (tasks accepted), T54 (a task added) and T61
 *  (the Todoist plugin removed, `REMOVING_TODOIST` below) leave it changed, and T61 runs last. */
const MORE = [
  // ---------------------------------------------------------------- step 0 (marketplace plan, plugins-checks.mjs)
  {
    id: 'T32', step: [0], title: 'Add marketplace refuses a built-in’s name', route: '#/settings/plugins',
    view: 'default', theme: 'dark', width: 1440,
    // "codemie" is the built-in's own source, refused as already added before anything is fetched
    // (plugins/market.rs `add`: `already_added` comes before `fetch`).
    action: [click('[data-action="market-add"]'), until('.ws-modal[open] #market-source'), { name: 'type', arg: { selector: '.ws-modal[open] #market-source', text: 'codemie' } },
      click('.ws-modal[open] button[type="submit"]'), { name: 'wait', arg: 400 }],
    after: click('.ws-modal[open] .ws-modal-footer [data-modal-close]'),
    checks: [
      { name: 'refused: "That marketplace is already added, as “codemie”."', selector: '.ws-modal[open], .ws-toast', text: 'already added, as “codemie”' },
    ],
    covers: ['m0.already-added'],
  },

  // ---------------------------------------------------------------- step 1 (compact-checks.mjs C5)
  {
    id: 'T33', step: [1], title: 'A hidden page still opens by its route, greyed in the menu', route: '#/settings/layout',
    view: 'compact', theme: 'light', width: 1440,
    action: [settings({ hiddenPages: ['calendar'] }), { name: 'go', arg: '#/calendar' }], after: SHOW_ALL,
    checks: [
      { name: 'Calendar opened', selector: '.ws-page-calendar', count: 1 },
      { name: 'greyed in the menu while open', selector: '[data-route="calendar"].ws-nav-hidden', count: 1 },
    ],
    covers: ['c1.hidden-route'],
  },
  {
    id: 'T34', step: [1], title: 'The last page in the menu can’t be hidden', route: '#/settings/layout',
    view: 'default', theme: 'dark', width: 1440, scroll: '.ws-card:has(input[data-action="menu-page"])',
    action: settings({ hiddenPages: NAV_IDS.filter(id => id !== 'inbox') }), after: SHOW_ALL,
    checks: [
      { name: 'the Inbox switch is disabled', selector: 'input[data-action="menu-page"][data-page="inbox"]', disabled: true },
      { name: '"Keep one page in the menu."', selector: 'span[title="Keep one page in the menu."]', count: 1 },
    ],
    covers: ['c1.last-switch'],
  },

  // ---------------------------------------------------------------- step 2 (reply-checks.mjs)
  {
    id: 'T35', step: [2], title: 'Teams sending off: "Copy reply"', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1440,
    action: [settings({ capabilities: ['calendar', 'mail', 'chats', 'meetings', 'transcripts', 'mail_send'] }), { name: 'openRow', arg: SEED_IDS.teams1to1 }],
    after: settings({ capabilities: ['calendar', 'mail', 'chats', 'meetings', 'transcripts', 'mail_send', 'chat_send'] }),
    checks: [
      { name: 'primary "Copy reply"', selector: `${bar(crow(SEED_IDS.teams1to1))} [data-action="reply-copy"]`, exact: 'Copy reply' },
      { name: 'no Send', selector: `${crow(SEED_IDS.teams1to1)} [data-action="reply-send"]`, absent: true },
    ],
    covers: ['r2.copy-reply'],
  },
  {
    id: 'T36', step: [2], title: 'Your own Outlook message: no reply box, Done', route: '#/inbox',
    view: 'compact', theme: 'light', width: 1440, action: { name: 'openRow', arg: 'm-thread-mine' },
    checks: [
      { name: 'it is open under its row', selector: crow('m-thread-mine'), count: 1 },
      { name: 'no reply box', selector: `${crow('m-thread-mine')} #reply-body`, absent: true },
      { name: 'Done is the primary', selector: `${crow('m-thread-mine')} .ws-btn-primary`, text: 'Done' },
    ],
    covers: ['r2.own-mail'],
  },
  {
    id: 'T37', step: [2], title: 'A group chat: "Send to Release crew"', route: '#/inbox',
    view: 'compact', theme: 'light', width: 1440, action: { name: 'openRow', arg: SEED_IDS.groupChat },
    checks: [
      { name: 'primary "Send to Release crew"', selector: `${bar(crow(SEED_IDS.groupChat))} [data-action="reply-send"]`, exact: 'Send to Release crew' },
    ],
    covers: ['r2.group-label'],
  },
  {
    id: 'T38', step: [2], title: 'The critical message’s ⋯ holds Snooze', route: '#/inbox',
    view: 'compact', theme: 'light', width: 1440, action: { name: 'openMore', arg: `reply:${SEED_IDS.critical}` },
    checks: [
      { name: 'Snooze and its four choices under ⋯', selector: `${crow(SEED_IDS.critical)} details[data-menu="reply-more"] [data-action="message-snooze"]`, count: 4 },
    ],
    covers: ['r2.snooze-under-more'],
  },
  {
    id: 'T39', step: [2], title: 'Draft options… opens its popover', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1680,
    action: [{ name: 'openMore', arg: `reply:${SEED_IDS.teams1to1}` }, click(`${crow(SEED_IDS.teams1to1)} [data-action="ai-draft-options"]`), until('#draft-options'), { name: 'wait', arg: 400 }],
    after: click('#draft-options [data-action="ai-draft-cancel"]'),
    checks: [
      { name: 'the Draft with AI popover', selector: '#draft-options', text: 'Draft with AI' },
      { name: 'its tones', selector: '#draft-options [data-draft-tone]', min: 2 },
    ],
    covers: ['r2.draft-options'],
  },
  {
    id: 'T40', step: [2], title: 'Settings › Microsoft 365: Allow actions', route: '#/settings/microsoft',
    view: 'compact', theme: 'light', width: 1440, scroll: '.ws-card:has([data-action="graph-permission"])',
    checks: [
      { name: 'the Allow actions copy', selector: '.ws-card:has([data-action="graph-permission"])', text: ['Allow actions', 'Nothing is sent without your click.'], order: true },
      { name: 'a switch per action', selector: 'input[data-action="graph-permission"]', min: 2 },
    ],
    covers: ['r2.allow-actions'],
  },

  // ---------------------------------------------------------------- step 3 (meetings-view-checks.mjs, meetings-settings-checks.mjs)
  {
    id: 'T41', step: [3], title: 'A meeting’s people as faces, and who they are', route: MTG,
    view: 'compact', theme: 'light', width: 1440, action: menu(`details[data-menu="people-${SEED_IDS.readyMeeting}"]`),
    checks: [
      { name: 'the people as faces', selector: '.ws-mtg-head .ws-mtg-stack-sum .ws-mtg-faces', count: 1 },
      { name: 'the people popover', selector: '.ws-mtg-people-pop .ws-mtg-people' },
      { name: 'a person’s tasks open the Tasks tab', selector: '.ws-mtg-people-pop [data-action="meeting-tab"][data-tab="tasks"]', min: 1 },
    ],
    covers: ['mv3.people'],
  },
  {
    id: 'T42', step: [3], title: 'Compact’s meeting, smaller: the title 20 px, the notes 13 px, the tabs 12 px', route: MTG,
    view: 'compact', theme: 'dark', width: 1440,
    checks: [
      { name: 'the title', selector: '.ws-mtg-head-copy h2', css: ['font-size', '20px'] },
      { name: 'the notes', selector: '.ws-mtg-docpage .ws-md', css: ['font-size', '13px'] },
      { name: 'the tabs', selector: '.ws-mtg-sec-tab', css: ['font-size', '12px'] },
    ],
    covers: ['mv3.smaller'],
  },
  {
    id: 'T43', step: [3], title: '"Review 2 tasks" opens the Tasks tab', route: MTG,
    view: 'compact', theme: 'light', width: 1440,
    action: [click('.ws-mtg-head .ws-actions [data-action="meeting-tab"][data-tab="tasks"]'), until('.ws-mtg-trow')],
    after: { name: 'go', arg: MTG },
    checks: [
      { name: 'the Tasks tab is shown', selector: `${SEC_TAB('tasks')}[aria-selected="true"]`, count: 1 },
      { name: 'the tasks to review', selector: '.ws-mtg-trow-review', min: 1 },
      { name: 'no Review while Tasks is shown', selector: '.ws-mtg-head .ws-actions [data-action="meeting-tab"][data-tab="tasks"]', absent: true },
    ],
    covers: ['mv3.review-tasks'],
  },
  {
    id: 'T44', step: [3, 4], title: 'The Tasks tab adds a meeting’s tasks to Todoist', route: `#/meetings/${SEED_IDS.readyMeeting}/tasks`,
    view: 'compact', theme: 'dark', width: 1680,
    checks: [
      { name: '"Add 2 to Todoist"', selector: '.ws-mtg-tasks [data-action="meeting-tasks-accept"]', text: 'Add 2 to Todoist' },
      { name: 'each task’s Accept', selector: '.ws-mtg-trow [data-action="task-accept"]', min: 2 },
    ],
    covers: ['tp4.add-to-provider'],
  },
  {
    id: 'T45', step: [3], title: 'At 1000 the header and the four tabs fit the meeting’s section', route: MTG,
    view: 'compact', theme: 'light', width: 1000,
    checks: [
      { name: 'the four tabs', selector: '.ws-mtg-sec-tab', count: 4 },
      { name: 'the notes under the tabs', selector: '.ws-mtg-meeting-section', below: '.ws-mtg-sec-tab' },
      { name: 'no action items column', selector: '.ws-mtg-items', absent: true },
    ],
    covers: ['mv3.narrow'],
  },
  {
    id: 'T46', step: [3], title: 'Compact’s Settings › Note templates: no "When you open a meeting" or pins', route: '#/settings/meetings-templates',
    view: 'compact', theme: 'dark', width: 1440,
    checks: [
      { name: 'no "When you open a meeting" card', selector: '.ws-card:has([data-action="meetings-settings-open-on"])', absent: true },
      { name: 'no Pin a summary ▾', selector: 'details[data-menu="ms-pin-add"]', absent: true },
      { name: 'no "Pin as a summary tab"', selector: '[data-action="meetings-settings-pin"]', absent: true },
      { name: 'the template cards', selector: '.ws-ms-tpl-card', min: 2 },
    ],
    covers: ['mv3.settings-removed'],
  },
  {
    id: 'T47', step: [3], title: 'A plugin’s minutes as a document in Notes’ picker', route: MTG,
    view: 'compact', theme: 'light', width: 1440,
    action: [until('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="plugin:digest"]'), click('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="plugin:digest"]'),
      { name: 'untilText', arg: { selector: '.ws-mtg-minutes', text: 'three decisions' } }, menu('details.ws-mtg-doc-picker')],
    // Notes shows the meeting's own notes again for the stops after this one.
    after: click('.ws-mtg-doc-picker [data-action="doc-view"][data-doc="meeting-notes"]'),
    checks: [
      { name: 'Digest in the picker, under From plugins', selector: '.ws-mtg-doc-picker .ws-menu-panel', text: ['From plugins', 'Digest'], order: true },
      { name: 'the picker names it', selector: '.ws-mtg-doc-pick-name', exact: 'Digest' },
      { name: 'its minutes, as text', selector: '.ws-mtg-minutes .ws-md', text: 'three decisions and two follow-ups' },
      { name: 'no document tools for it', selector: '.ws-mtg-doctools [data-action="doc-edit"]', absent: true },
    ],
    covers: ['mv3.plugin-minutes'],
  },
  {
    id: 'T48', step: [3], title: 'An old link: /summary opens Notes', route: `#/meetings/${SEED_IDS.readyMeeting}/summary`,
    view: 'compact', theme: 'light', width: 1680,
    checks: [
      { name: 'the Notes tab is shown', selector: `${SEC_TAB('notes')}[aria-selected="true"]`, count: 1 },
      { name: 'Notes with its document picker', selector: '.ws-mtg-doc-pick-sum', text: 'of 2' },
    ],
    covers: ['mv3.deep-links'],
  },
  {
    id: 'T49', step: [3], title: 'An old link: /tasks opens the Tasks tab', route: `#/meetings/${SEED_IDS.readyMeeting}/tasks`,
    view: 'compact', theme: 'dark', width: 1440,
    checks: [
      { name: 'the Tasks tab is shown', selector: `${SEC_TAB('tasks')}[aria-selected="true"]`, count: 1 },
      { name: 'the Tasks section', selector: '.ws-mtg-detail[data-panel="tasks"] .ws-mtg-tasks', count: 1 },
    ],
    covers: ['mv3.deep-links'],
  },

  // ---------------------------------------------------------------- step 4 (tasks-provider-checks.mjs, tasks-dates-checks.mjs, settings-tasks-checks.mjs)
  {
    id: 'T50', step: [4], title: 'Accept all moves the tasks to review onto the board', route: '#/tasks',
    view: 'default', theme: 'dark', width: 1440, action: [click('[data-action="task-accept-all"]'), { name: 'untilText', arg: { selector: '.ws-toast', text: 'accepted' } }],
    checks: [
      { name: 'To review is cleared', selector: 'section.ws-tdate-review', absent: true },
      { name: '"N tasks accepted. They’re on your board."', selector: '.ws-toast', text: 'tasks accepted. They’re on your board.' },
    ],
    covers: ['tp4.accept-all'],
  },
  {
    id: 'T51', step: [4], title: 'Late ⋯: Move all to…, Done all', route: '#/tasks',
    view: 'compact', theme: 'dark', width: 1000, action: menu('details[data-menu="tasks-late"]'),
    checks: [
      { name: 'Move all to Tomorrow, Move all to Monday, Pick date…, Done all', selector: 'details[data-menu="tasks-late"] .ws-menu-panel', text: ['Move all to Tomorrow', 'Move all to Monday', 'Pick date…', 'Done all'], order: true },
    ],
    covers: ['tp4.late-menu'],
  },
  {
    id: 'T52', step: [4], title: 'A task done: "Marked 1 done · Undo"', route: '#/tasks',
    view: 'default', theme: 'light', width: 1680, action: [click('input[data-action="task-done"][data-id="task-legal"]'), until('.ws-tdate-foot [data-action="tasks-undo"]')],
    after: click('.ws-tdate-foot [data-action="tasks-undo"]'),
    checks: [
      { name: '"Marked 1 done · Undo"', selector: '.ws-tdate-foot', text: ['Marked 1 done', 'Undo'], order: true },
    ],
    covers: ['tp4.done-undo'],
  },
  {
    id: 'T53', step: [4], title: 'Tasks’ status line and ⋯ › Sync now', route: '#/tasks',
    view: 'default', theme: 'light', width: 1440, action: menu('details[data-menu="tasks-more"]'),
    checks: [
      { name: 'the status line names Todoist', selector: '.ws-tasks-line', text: 'Todoist' },
      { name: '⋯ › Sync now and Settings › Tasks', selector: 'details[data-menu="tasks-more"] .ws-menu-panel', text: ['Sync now', 'Settings › Tasks'], order: true },
    ],
    covers: ['tp4.header-sync'],
  },
  {
    id: 'T54', step: [4], title: 'Inbox ⋯ › Add a task lands in Todoist', route: '#/inbox',
    view: 'compact', theme: 'light', width: 1440,
    action: [{ name: 'openMore', arg: `reply:${SEED_IDS.priyaMail}` }, click(`${crow(SEED_IDS.priyaMail)} [data-action="commitment"]`), until('.ws-modal[open] textarea[name="text"]'),
      click('.ws-modal[open] button[type="submit"]'), until('.ws-toast')],
    checks: [
      { name: 'the toast says it is in Todoist', selector: '.ws-toast', text: 'Todoist' },
    ],
    covers: ['tp4.inbox-added'],
  },
  {
    id: 'T55', step: [4], title: 'Nudge Marek fills the reply, sends nothing', route: '#/tasks',
    view: 'default', theme: 'dark', width: 1440,
    action: [{ name: 'unfoldTask', arg: SEED_IDS.checkWithTask }, click(`${TASK(SEED_IDS.checkWithTask)} [data-action="task-nudge"]`), until('#reply-body')],
    checks: [
      { name: 'the reply box holds the nudge', selector: '#reply-body', valueStarts: 'Hi Marek, any news on' },
    ],
    covers: ['tp4.nudge'],
  },

  // ---------------------------------------------------------------- step 5 (automations-checks.mjs)
  {
    id: 'T56', step: [5], title: 'The Formal summary automation’s editor: Make and Wishes', route: '#/automations/templates',
    view: 'compact', theme: 'dark', width: 1440, action: { name: 'useTemplate', arg: 'formal-summary' }, after: { name: 'cancelModal' },
    checks: [
      { name: 'Make is Formal summary', selector: '.ws-modal[open] #auto-summary', value: 'formal-summary' },
      { name: '"Wishes (optional)"', selector: '.ws-modal[open] label[for="auto-prompt"]', exact: 'Wishes (optional)' },
      { name: 'no Read box', selector: '.ws-modal[open] #auto-read', absent: true },
    ],
    covers: ['ct5.summary-editor'],
  },
  {
    id: 'T57', step: [5], title: 'The automations list: where each one delivers', route: '#/automations/automations',
    view: 'default', theme: 'light', width: 1440,
    checks: [
      { name: 'Inbox triage delivers to Today and Tasks', selector: '.ws-auto-row[data-automation="auto-triage"] .ws-auto-deliver', text: 'Tasks' },
    ],
    covers: ['ct5.deliver-chips'],
  },
  {
    id: 'T58', step: [5], title: 'Run log: the summary run’s meeting', route: '#/automations/runs',
    view: 'default', theme: 'light', width: 1440, action: { name: 'unfoldRun', arg: 'run-summary' }, scroll: '#run-run-summary',
    checks: [
      { name: '"Formal summary queued for …"', selector: '#run-run-summary', text: 'Formal summary queued for' },
      { name: 'Open meeting', selector: '#run-run-summary a.ws-run-task', text: 'Open meeting' },
    ],
    covers: ['ct5.run-log-details'],
  },

  // ---------------------------------------------------------------- step 7 (ai-routes-checks.mjs R5)
  {
    id: 'T59', step: [7], title: 'The first-use chooser offers the ready profiles', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1440,
    action: [{ name: 'mutate', arg: { op: 'ai_settings_save', data: { ...SEED_AI, defaultProfile: null } } }, { name: 'openRow', arg: SEED_IDS.teams1to1 },
      click(`${crow(SEED_IDS.teams1to1)} [data-action="ai-draft-quick"]`), until('.ws-modal[open] [data-action="ai-choose"]'), { name: 'wait', arg: 400 }],
    after: [click('.ws-modal[open] [data-modal-close]'), { name: 'mutate', arg: { op: 'ai_settings_save', data: SEED_AI } }],
    checks: [
      { name: '"Choose which AI writes for you"', selector: '.ws-modal[open] .ws-modal-header h2', exact: 'Choose which AI writes for you' },
      { name: 'Claude Code and CodeMie · prod, the ready profiles', selector: '.ws-modal[open] .ws-ai-choices', text: ['Claude Code', 'CodeMie · prod'], order: true },
      // ai-chooser.js offers only ready profiles; the seed's Ollama is not running (spec § 4).
      { name: 'the not-running Ollama profile is not offered', selector: '.ws-modal[open] [data-profile="codemie:local-ollama"]', absent: true },
    ],
    covers: ['pm7.chooser'],
  },

  // ---------------------------------------------------------------- step 4 (tasks-dates-checks.mjs provider)
  {
    id: 'T60', step: [4], title: 'Deleting a Todoist task asks first', route: '#/tasks',
    view: 'default', theme: 'light', width: 1440,
    // The Delete control only opens the ask; `task_delete` (its yes) is still refused by the
    // gate, and the stop answers Cancel.
    allow: ['task-delete'],
    action: [{ name: 'unfoldTask', arg: 'task-legal' }, menu('.ws-tdate-row[data-task="task-legal"] .ws-tdate-more'),
      click('.ws-tdate-row[data-task="task-legal"] [data-action="task-delete"]'), until('.ws-modal[open] .ws-modal-text'), { name: 'wait', arg: 400 }],
    after: click('.ws-modal[open] [data-modal-close]'),
    checks: [
      { name: '"Delete … in Todoist too? Undo makes it again as a new task."', selector: '.ws-modal[open] .ws-modal-text', exact: 'Delete “Send Legal the written legal-hold requirement” in Todoist too? Undo makes it again as a new task.' },
    ],
    covers: ['tp4.delete-ask'],
  },
];

/** Settings › Your voice (rollout step 8, voice-checks.mjs's selectors). */
const VOICE = '#/settings/voice';
const MODAL_CANCEL = '.ws-modal[open] .ws-modal-footer [data-modal-close]';
/** The seed's skills folder (scripts/tour/seed.mjs copies the invented fixture there). */
const SKILLS = 'voice-skills';
/** voice-import-preview.json's skipped skills, as § 11 words their reasons (voice-checks.mjs). */
const SKIPPED = [
  ['deploy-helper', 'A procedure that runs tools. It waits for the skill runner, a later step.'],
  ['meeting-notes', 'Not about how you write messages.'],
  ['broken', 'Its SKILL.md has no name in its frontmatter.'],
];

/** Step 8's stops. They change state only through in-app clicks and store actions, and put back
 *  what they changed: T68 chooses Knowledge again with facts on, the import stops Cancel. */
const VOICE_STOPS = [
  {
    id: 'T62', step: [8], title: 'Settings › Your voice: Knowledge, facts, the instructions and the privacy line', route: VOICE,
    view: 'default', theme: 'light', width: 1440,
    checks: [
      { name: 'the tab is "Your voice"', selector: '.ws-settings-nav [data-tab="voice"]', exact: 'Your voice' },
      { name: 'the radios: Off and Knowledge', selector: '[data-voice-provider] input[name="voice-provider"]', count: 2 },
      { name: 'Knowledge is chosen', selector: '[data-voice-provider] input[value="plugin:knowledge"]:checked', count: 1 },
      { name: '"Ready · 3 people · style card · 6 instructions"', selector: '#ws-voice-state-plugin_knowledge', exact: 'Ready · 3 people · style card · 6 instructions' },
      { name: 'facts on', selector: '[data-voice-facts]:checked', count: 1 },
      { name: 'facts: "never the message"', selector: '#ws-voice-facts-hint', text: 'never the message' },
      { name: 'six instructions', selector: '[data-voice-rule]', count: 6 },
      { name: 'a chat, a domain on mail only and no profile on Teams only', selector: '.ws-voice-rules', text: ['In the chat “Platform review”', 'Anyone at bank.example.test · mail only', 'Anyone without a profile · Teams only'] },
      { name: 'the privacy line', selector: '.ws-voice-privacy', text: ['goes only to the AI profile that writes the draft', "or an automation's own", 'never kept'] },
      { name: 'Refresh now', selector: '[data-action="voice-refresh"]', exact: 'Refresh now' },
      { name: 'Delete Connect’s copy', selector: '[data-action="voice-forget"]', exact: 'Delete Connect\'s copy' },
    ],
    covers: ['v8.settings-tab', 'v8.provider-choice', 'v8.privacy-line', 'v8.facts-setting', 'v8.rules', 'v8.rule-scopes'],
  },
  {
    id: 'T63', step: [8], title: 'Settings › Your voice in Compact at 1000', route: VOICE,
    view: 'compact', theme: 'dark', width: 1000, scroll: '#ws-voice-rules-title',
    checks: [
      { name: 'the card', selector: '.ws-voice-card', count: 1 },
      { name: 'the instructions', selector: '[data-voice-rule]', min: 6 },
    ],
    covers: ['v8.compact'],
  },
  {
    id: 'T64', step: [8], title: 'The style card: its head, and Edit', route: VOICE,
    view: 'default', theme: 'dark', width: 1440, scroll: '[data-voice-style-head]',
    action: [click('[data-action="voice-edit-style"]'), until('#ws-voice-style-text')],
    after: click('[data-action="voice-cancel"]'),
    checks: [
      { name: '"From your page people/me.md"', selector: '[data-voice-style-head]', text: 'From your page people/me.md' },
      { name: 'a labelled box', selector: 'label[for="ws-voice-style-text"]', exact: 'Style card' },
      { name: 'it holds the card', selector: '#ws-voice-style-text', valueStarts: 'Short and direct.' },
      { name: 'and not the head', selector: '#ws-voice-style-text', notText: 'Prefers short replies' },
      { name: '"From 12 mail previews and 140 Teams messages"', selector: '.ws-voice-meta', text: 'From 12 mail previews and 140 Teams messages' },
      { name: 'Save', selector: '[data-action="voice-save-style"]', count: 1 },
      { name: 'Cancel', selector: '[data-action="voice-cancel"]', count: 1 },
    ],
    covers: ['v8.style-card', 'v8.style-head', 'v8.style-edit'],
  },
  {
    id: 'T65', step: [8], title: 'People: Marek is Teams only, and Priya’s profile', route: VOICE,
    view: 'default', theme: 'light', width: 1440, scroll: '#ws-voice-people-title',
    action: [click('[data-voice-person="priya-n"] [data-action="voice-person"]'), until('.ws-modal[open] .ws-voice-dialog-head'), { name: 'wait', arg: 400 }],
    after: click('.ws-modal[open] [data-modal-close]'),
    checks: [
      { name: 'Marek Novak: "Teams only"', selector: '[data-voice-person="marek-novak"]', text: ['Marek Novak', 'Teams only'] },
      { name: 'the profile: how to write to them, about them, edit it in Knowledge', selector: '.ws-modal[open] .ws-modal-body', text: ['How to write to them', 'About them', 'Edit it in Knowledge'] },
      { name: 'one voice_read', op: 'voice_read', count: 1 },
    ],
    covers: ['v8.people', 'v8.teams-only-person'],
  },
  {
    // Elena's mail, not Priya's: T55's Nudge fills Priya's reply, and a seeded draft would hold
    // that box. draft-ai-voice.json's voice names no person (controller ruling: the fixture wins).
    id: 'T66', step: [8], title: 'A mail’s draft in your voice, with its facts', route: '#/inbox',
    view: 'default', theme: 'light', width: 1440,
    action: [{ name: 'selectRow', arg: SEED_IDS.voiceMail }, click(`${read(SEED_IDS.voiceMail)} [data-action="ai-draft-context"]`), until('#draft-context:not([hidden])')],
    checks: [
      { name: '" · in your voice"', selector: `${read(SEED_IDS.voiceMail)} .ws-draft-source`, text: ' · in your voice' },
      { name: 'Context: your voice, the style card and 2 earlier messages', selector: '#draft-context .ws-draft-voice', text: ['Your voice (Knowledge): style card', '2 earlier messages'] },
      // draft-ai-voice.json's facts (controller ruling: the contract fixture wins over the brief).
      { name: '"Facts from Knowledge: Atlas rollout · EPM-1234"', selector: '#draft-context .ws-draft-voice', text: 'Facts from Knowledge: Atlas rollout · EPM-1234' },
    ],
    covers: ['v8.draft-voice', 'v8.draft-examples', 'v8.draft-facts'],
  },
  {
    // The group chat, not the Jordan 1:1: T05 needs that box empty, and a seeded draft fills it.
    id: 'T67', step: [8], title: 'Inbox triage’s draft from Connect’s copy, with no facts in time', route: '#/inbox',
    view: 'compact', theme: 'light', width: 1440,
    action: [{ name: 'openRow', arg: SEED_IDS.groupChat }, click(`${crow(SEED_IDS.groupChat)} [data-action="ai-draft-context"]`), until('#draft-context:not([hidden])')],
    checks: [
      { name: 'drafted by “Inbox triage”, in your voice', selector: `${crow(SEED_IDS.groupChat)} .ws-draft-source`, text: ['“Inbox triage”', ' · in your voice'], order: true },
      { name: 'Context: Connect’s copy, and no facts in time', selector: '#draft-context .ws-draft-voice', text: ['Knowledge found no facts in time.', 'Connect\'s copy from'] },
    ],
    covers: ['v8.background-draft'],
  },
  {
    id: 'T68', step: [8], title: 'Off keeps the copy; Delete Connect’s copy asks first', route: VOICE,
    view: 'default', theme: 'light', width: 1440,
    action: [{ name: 'mutate', arg: { op: 'voice_set', data: { provider: 'off' } } }, { name: 'untilText', arg: { selector: '.ws-voice-copy', text: 'Off. Connect still keeps a copy from' } }],
    next: {
      title: 'Delete Connect’s copy of your voice? Cancel is focused',
      action: [click('[data-action="voice-forget"]'), until('.ws-modal[open] .ws-modal-header h2'), { name: 'wait', arg: 400 }],
      checks: [
        { name: '"Delete Connect\'s copy of your voice?"', selector: '.ws-modal[open] .ws-modal-header h2', exact: 'Delete Connect\'s copy of your voice?' },
        { name: 'Cancel is focused', selector: MODAL_CANCEL, focused: true },
      ],
    },
    // Cancel, then Knowledge again with facts on (as T23 goes back to Todoist).
    after: [click(MODAL_CANCEL), { name: 'mutate', arg: { op: 'voice_set', data: { provider: 'plugin:knowledge', facts: true } } }],
    checks: [
      { name: 'Off is chosen', selector: '[data-voice-provider] input[value="off"]:checked', count: 1 },
      { name: '"Off. Connect still keeps a copy from …"', selector: '.ws-voice-copy', text: 'Off. Connect still keeps a copy from' },
    ],
    covers: ['v8.off', 'v8.delete-ask'],
  },
  {
    // The real scan of the invented skills folder (voice-import-preview.json; the brief's
    // counts gave way to it, controller ruling).
    id: 'T69', step: [8], title: 'Import from skills: the preview', route: VOICE,
    view: 'compact', theme: 'light', width: 1440, scroll: '#ws-voice-import-title',
    action: { name: 'voiceImport', arg: SKILLS }, after: click('[data-action="voice-import-cancel"]'),
    checks: [
      { name: '"Import from skills · voice-skills"', selector: '#ws-voice-import-title', exact: 'Import from skills · voice-skills' },
      { name: '"Found 6 skills. 8 instructions to add."', selector: '.ws-voice-import > .ws-hint', text: 'Found 6 skills. 8 instructions to add.' },
      { name: 'eight rows', selector: '[data-voice-import-item]', count: 8 },
      { name: 'where each came from', selector: '.ws-voice-import-rows', text: ['From budget-answers', 'From long-standard', 'From reply-style'], order: true },
      { name: 'a long skill says what it kept', selector: '[data-voice-import-item="long-standard#4"] .ws-voice-src', exact: 'From long-standard · Kept 6 of 14 lines.' },
      { name: '"Add 8 instructions"', selector: '[data-action="voice-import-save"]', exact: 'Add 8 instructions' },
      { name: 'one voice_import_scan', op: 'voice_import_scan', count: 1 },
      { name: 'no voice_import_distil', op: 'voice_import_distil', count: 0 },
      { name: 'no voice_import', op: 'voice_import', count: 0 },
    ],
    covers: ['v8.import-preview'],
  },
  {
    id: 'T70', step: [8], title: 'Import from skills: what was not imported', route: VOICE,
    view: 'default', theme: 'dark', width: 1000, scroll: '.ws-voice-subhead',
    action: { name: 'voiceImport', arg: SKILLS }, after: click('[data-action="voice-import-cancel"]'),
    checks: [
      { name: '"Not imported (3)"', selector: '.ws-voice-subhead', exact: 'Not imported (3)' },
      ...SKIPPED.map(([skill, reason]) => ({ name: `${skill}: "${reason}"`, selector: `[data-voice-import-skipped="${skill}"] .ws-muted`, exact: reason })),
      { name: 'Shorten with AI for deploy-helper', selector: '[data-action="voice-import-distil"][data-skill="deploy-helper"]', count: 1 },
      { name: 'Shorten with AI for long-standard', selector: '[data-action="voice-import-distil"][data-skill="long-standard"]', count: 1 },
      { name: 'no voice_import_distil', op: 'voice_import_distil', count: 0 },
      { name: 'no voice_import', op: 'voice_import', count: 0 },
    ],
    covers: ['v8.import-skipped'],
  },
];

/** Ask and quick capture (rollout step 9, ask-checks.mjs's selectors): the seeded threads'
 *  pages. Ask runs no AI on the tour: the done, failed and stopped turns are seeded, and the
 *  queued one waits on a job the tour's stopped background loop never claims, so its answer
 *  shows running from T01 on (its row spins in the Chats; the menu field, which didn't open it,
 *  still reads "Ask…"). */
const ASK = id => `#/ask/${id}`;
const ASK_DONE = ASK(SEED_IDS.askDone);
/** Settings › AI's "Ask" group heading: the row group right above the Ask row. */
const AI_ASK_GROUP = 'tr.ws-ai-group:has(+ [data-ai-route-row="ask"])';
const TURN = id => `article[data-ask-turn="${id}"]`;
const CAPTURE_BOX = '#capture-input';
const key = (k, extra = {}) => ({ name: 'key', arg: { key: k, ...extra } });
/** Esc twice in the capture bar: the first clears its words, the second closes it. */
const CLOSE_CAPTURE = [key('Escape', { on: CAPTURE_BOX }), key('Escape', { on: CAPTURE_BOX })];
const NO_ASK = { name: 'no ask_start', op: 'ask_start', count: 0 };
/** A toast fades in: its picture waits for it. */
const TOAST_IN = { name: 'wait', arg: 600 };

/** Step 9's stops. They change state only through in-app clicks, DOM keys and store actions,
 *  and put back what they changed, except T79 (a task added to Todoist; its Undo is a delete)
 *  and T80 (a line added to Today's Notes); no later stop counts either. */
const ASK_STOPS = [
  {
    id: 'T71', step: [9], title: 'The Ask field first in the menu', route: '#/today',
    view: 'default', theme: 'light', width: 1440,
    checks: [
      { name: 'the field comes before Today in the menu', selector: '.ws-ask-field', before: '.ws-nav-home' },
      { name: 'its box answers ⌘K', selector: '#ask-input', attr: ['aria-keyshortcuts', 'Meta+K'] },
      // The seeded queued answer runs for the whole tour, in a chat the field didn't open: the
      // field still asks (it reads "Answering…" only for the chat it opened).
      { name: 'its box asks: "Ask…"', selector: '#ask-input', attr: ['placeholder', 'Ask…'] },
      { name: 'the main area still shows Today', selector: '.ws-today-page', count: 1 },
      { name: 'no panel over it', selector: '.ws-ask-recent, .ws-ask-page', absent: true },
    ],
    covers: ['a9.field'],
  },
  {
    id: 'T72', step: [9], title: '⌘K with Priya’s mail open: the About chip and Recent', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1440,
    action: [{ name: 'openRow', arg: SEED_IDS.priyaMail }, key('k', { meta: true }), until('.ws-ask-recent')],
    after: key('Escape', { on: '#ask-input' }),
    checks: [
      { name: 'the box has focus', selector: '#ask-input', focused: true },
      { name: '"About: Priya N. …"', selector: '[data-ask-about]', text: 'About: Priya N.' },
      { name: 'Recent with the seeded questions', selector: '.ws-ask-recent', text: ['What did I promise Priya this week?', 'When is the QBR?'] },
      NO_ASK,
    ],
    covers: ['a9.field', 'a9.cmd-k'],
  },
  {
    id: 'T73', step: [9], title: 'The Ask page: a done thread with its cites and actions', route: ASK_DONE,
    view: 'default', theme: 'light', width: 1440, action: until(`${TURN('turn-2')} .ws-ask-answer`),
    checks: [
      { name: 'both turns', selector: 'article[data-ask-turn]', count: 2 },
      { name: 'the answer as text', selector: `${TURN('turn-1')} .ws-ask-answer`, text: 'You told Priya you would send the Atlas budget by Friday' },
      { name: 'its cite marks', selector: `${TURN('turn-1')} .ws-ask-answer .ws-ask-mark`, count: 3 },
      { name: 'three cite chips', selector: '[data-action="ask-cite"]', count: 3 },
      { name: '"+ Add as task"', selector: '[data-action="ask-task"]', exact: '+ Add as task' },
      { name: '"Open …"', selector: '[data-action="ask-go"]', text: 'Open Meeting · Roadmap review' },
      { name: '"✦ Draft a reply to Priya N."', selector: '[data-action="ask-reply"]', exact: '✦ Draft a reply to Priya N.' },
      { name: 'the meta line "Claude Code · 14 s · from …"', selector: `${TURN('turn-1')} .ws-ask-meta summary`, text: 'Claude Code · 14 s · from' },
      { name: 'the follow-up box', selector: '#ask-follow-up', count: 1 },
      { name: 'the Chats pane beside the Ask pane', selector: '.ws-ask-page > .ws-ask-chats + .ws-ask-pane', count: 1 },
      NO_ASK,
    ],
    covers: ['a9.thread'],
  },
  {
    id: 'T74', step: [9], title: 'The Ask page in Compact at 1000: one pane and the Chats menu', route: ASK_DONE,
    view: 'compact', theme: 'dark', width: 1000, action: until(`${TURN('turn-2')} .ws-ask-answer`),
    checks: [
      { name: 'one pane', selector: '.ws-ask-chats', absent: true },
      { name: '"Chats ▾"', selector: '.ws-ask-hmenu > summary', text: 'Chats' },
      { name: '"+" named "New chat"', selector: '[data-action="ask-new"]', attr: ['aria-label', 'New chat'] },
    ],
    covers: ['a9.compact'],
  },
  {
    id: 'T75', step: [9], title: 'Add as task fills the capture bar and saves nothing', route: ASK_DONE,
    view: 'default', theme: 'dark', width: 1440,
    action: [until('[data-action="ask-task"]'), click('[data-action="ask-task"]'), until('.ws-capture')],
    after: CLOSE_CAPTURE,
    checks: [
      { name: 'the action’s words', selector: CAPTURE_BOX, value: 'Send Priya the Atlas budget' },
      { name: '"Due Fri …"', selector: '[data-capture-due]', text: 'Due Fri' },
      { name: '"Task in Todoist"', selector: '[data-capture-target]', exact: 'Task in Todoist' },
      { name: 'no task_save', op: 'task_save', count: 0 },
    ],
    covers: ['a9.add-as-task'],
  },
  {
    id: 'T76', step: [9], title: 'Priya’s cite chip opens her mail, with the way back', route: ASK_DONE,
    view: 'default', theme: 'light', width: 1440,
    action: [until('[data-action="ask-cite"][data-ask-cite="a1"]'), click('[data-action="ask-cite"][data-ask-cite="a1"]'), until(`.ws-inbox-row.ws-selected[data-id="${SEED_IDS.priyaMail}"]`), TOAST_IN],
    checks: [
      { name: 'Priya’s mail is selected', selector: `.ws-inbox-row.ws-selected[data-id="${SEED_IDS.priyaMail}"]`, count: 1 },
      { name: 'and in the reading pane', selector: read(SEED_IDS.priyaMail), count: 1 },
      { name: '"← Back to Ask" in the toast', selector: '.ws-toast', text: '← Back to Ask' },
    ],
    covers: ['a9.open-cite'],
  },
  {
    id: 'T77', step: [9], title: 'A failed turn and a stopped turn', route: ASK(SEED_IDS.askFailed),
    view: 'default', theme: 'light', width: 1440, action: until(`${TURN('turn-2')} .ws-ask-stopped`),
    checks: [
      { name: '"Couldn’t answer: Claude Code isn\'t signed in."', selector: `${TURN('turn-1')} .ws-ask-failed`, exact: '✕ Couldn’t answer: Claude Code isn\'t signed in.' },
      { name: 'Try again', selector: `${TURN('turn-1')} [data-action="ask-retry"]`, exact: 'Try again' },
      { name: 'Check Settings › AI', selector: `${TURN('turn-1')} [data-action="ask-settings"]`, exact: 'Check Settings › AI' },
      { name: '"Stopped."', selector: `${TURN('turn-2')} .ws-ask-stopped`, exact: 'Stopped.' },
      { name: 'Ask again', selector: `${TURN('turn-2')} [data-action="ask-again"]`, exact: 'Ask again' },
    ],
    covers: ['a9.failed-stopped'],
  },
  {
    id: 'T78', step: [9], title: 'Answering with Claude Code, with Stop', route: ASK(SEED_IDS.askQueued),
    view: 'compact', theme: 'light', width: 1440,
    // The live status line is drawn by the page's one-second tick.
    action: [until('[data-ask-run]'), { name: 'untilText', arg: { selector: '#ask-live', text: 'Answering with Claude Code' } }],
    checks: [
      { name: '"Answering with Claude Code · … s"', selector: '[data-ask-tick]', text: 'Answering with Claude Code · ' },
      { name: 'the status for screen readers', selector: '#ask-live[role="status"]', any: true, text: 'Answering with Claude Code' },
      { name: 'Stop in the box', selector: 'form.ws-ask-page-box .ws-ask-stop', text: 'Stop' },
      { name: 'the menu field still asks (it didn’t open this chat)', selector: '#ask-input', attr: ['placeholder', 'Ask…'] },
      { name: 'no job_cancel', op: 'job_cancel', count: 0 },
    ],
    covers: ['a9.answering'],
  },
  {
    id: 'T79', step: [9], title: '⌘N on Priya’s mail: a task due Friday, from her mail', route: '#/inbox',
    view: 'default', theme: 'light', width: 1440,
    action: [{ name: 'selectRow', arg: SEED_IDS.priyaMail }, key('n', { meta: true }), until('.ws-capture'),
      { name: 'type', arg: { selector: CAPTURE_BOX, text: 'Send the deck by fri' } }, until('.ws-capture-item:not([data-stale]) [data-capture-due]')],
    // Adding sends one task_save to the tour's Todoist stand-in; its Undo would delete it, which
    // the deny-list refuses, so it stays (no later stop counts tasks).
    next: {
      title: 'Add: "Added to Todoist · Undo"',
      action: [click('[data-action="capture-add"]'), { name: 'untilText', arg: { selector: '.ws-toast', text: 'Added to Todoist' } }, TOAST_IN],
      checks: [
        { name: '"Added to Todoist"', selector: '.ws-toast', text: 'Added to Todoist' },
        { name: 'with Undo', selector: '.ws-toast .ws-toast-action', text: 'Undo' },
        { name: 'one task_save', op: 'task_save', count: 1 },
      ],
    },
    checks: [
      { name: '"From: Atlas budget"', selector: '[data-capture-source]', text: 'From: Atlas budget' },
      { name: '"Task in Todoist · Due Fri …"', selector: '#capture-line', text: ['Task in Todoist', 'Due Fri'], order: true },
      { name: 'no task_save yet', op: 'task_save', count: 0 },
    ],
    covers: ['c9.cmd-n', 'c9.due', 'c9.source', 'c9.task-undo'],
  },
  {
    id: 'T80', step: [9], title: '⌘N, Note: a line added to Today’s Notes', route: '#/today',
    view: 'compact', theme: 'light', width: 1440, scroll: '#today-note',
    action: [key('n', { meta: true }), until('.ws-capture'), click('[data-capture-mode="note"]'),
      { name: 'type', arg: { selector: CAPTURE_BOX, text: 'Ask Marek about the Q1 headcount' } }],
    next: {
      title: 'Add: the line in Notes on Today',
      action: [click('[data-action="capture-add"]'), { name: 'untilText', arg: { selector: '.ws-toast', text: 'Added to Notes on Today' } }, TOAST_IN],
      checks: [
        { name: 'the line at the end of the Notes widget', selector: '#today-note', text: '- Ask Marek about the Q1 headcount' },
        { name: '"Added to Notes on Today"', selector: '.ws-toast', text: 'Added to Notes on Today' },
        { name: 'one note_append', op: 'note_append', count: 1 },
      ],
    },
    checks: [
      { name: '"Adds a line to Notes on Today"', selector: '[data-capture-target]', exact: 'Adds a line to Notes on Today' },
      { name: 'Note is chosen', selector: '[data-capture-mode="note"][aria-checked="true"]', count: 1 },
      { name: 'no note_append yet', op: 'note_append', count: 0 },
    ],
    covers: ['c9.note'],
  },
  {
    id: 'T81', step: [9], title: 'Settings › AI: the Ask group and row', route: '#/settings/ai',
    view: 'default', theme: 'light', width: 1440, scroll: AI_ASK_GROUP,
    checks: [
      { name: 'the group "Ask", just above its row', selector: AI_ASK_GROUP, exact: 'Ask' },
      { name: 'the row "Ask": "Questions you type in ⌘K."', selector: '[data-ai-route-row="ask"]', text: ['Ask', 'Questions you type in ⌘K.'], order: true },
      { name: 'its status', selector: '[data-ai-route-row="ask"] [data-ai-route-state]', count: 1 },
    ],
    covers: ['a9.settings-ai'],
  },
  {
    id: 'T82', step: [9], title: 'Settings › Layout: the shortcuts, "Ask in the menu" and "Quick capture"', route: '#/settings/layout',
    view: 'compact', theme: 'dark', width: 1440, scroll: '.ws-card:has(kbd.ws-kbd)',
    checks: [
      { name: '"⌘K — Ask", "⌘N — Quick capture", "⌘. — Stop an answer"', selector: '.ws-setting-row:has(kbd.ws-kbd)', text: ['Ask⌘K', 'Quick capture⌘N', 'Stop an answer⌘.'], order: true },
      { name: '"Ask in the menu", "Also turns on ⌘K and the Ask page."', selector: '.ws-setting-row:has([data-setting="askInMenu"])', text: ['Ask in the menu', 'Also turns on ⌘K and the Ask page.'], order: true },
      { name: 'it is on', selector: '[data-setting="askInMenu"]:checked', any: true, count: 1 },
      { name: '"Quick capture", "Add a task or a note with ⌘N.", on', selector: '.ws-setting-row:has([data-setting="captureEnabled"]:checked)', text: ['Quick capture', 'Add a task or a note with ⌘N.'], order: true },
    ],
    covers: ['a9.shortcuts-switch'],
  },
  {
    id: 'T83', step: [9], title: 'The menu as a rail: its ✦ Ask button', route: '#/today',
    view: 'default', theme: 'dark', width: 1000,
    action: [click('.ws-sidebar [data-action="sidebar-toggle"]'), until('[data-action="ask-rail"]')],
    after: click('.ws-sidebar [data-action="sidebar-toggle"]'),
    checks: [
      { name: 'the rail’s ✦ button', selector: '[data-action="ask-rail"]', count: 1 },
      { name: 'labelled "Ask"', selector: '[data-action="ask-rail"]', attr: ['aria-label', 'Ask'] },
      { name: 'its tooltip "Ask (⌘K)"', selector: '[data-action="ask-rail"]', attr: ['data-tip', 'Ask (⌘K)'] },
    ],
    covers: ['a9.rail'],
  },
];

/** Default's own screens, as the original app draws them, and what is off by default
 *  (docs/superpowers/specs/2026-11-30-default-view-parity-design.md). Each starts from a state of its
 *  own (`before`) that its checks fail on. T86 looks at the form and clicks nothing in it; T87
 *  puts the seed's settings back, also when one of its steps fails. */
const MENU_BAR_SOURCES = on => ({ replies: on, tasks: on, meetings: on, automations: on });
const TODAY_ROW = `.ws-attention .ws-msg-row[data-action="open-message"][data-id="${SEED_IDS.priyaMail}"]`;
const TODAY_REPLY_INLINE = `.ws-attention [data-action="attention-reply-inline"][data-id="${SEED_IDS.priyaMail}"]`;
const TODAY_OPEN = `.ws-attention .ws-msg-open`;
const MEETING_DETAIL = (id, section) => `.ws-mtg-detail[data-meeting="${id}"][data-panel="${section}"]`;
const MEETING_TAB = tab => `[data-action="dock-tab"][data-page="meetings"][data-tab="mtg-${tab}"]`;
/** The one message selected in Default's Inbox, in the list and in the reading pane. */
const selected = (id, who) => [
  { name: `${who} message is the one selected row`, selector: '.ws-inbox-row[aria-selected="true"]', count: 1, ids: [id] },
  { name: 'and the one in the reading pane', selector: '.ws-read', count: 1, attr: ['data-message-id', id] },
];
/** Jordan's, where T85 and T86 start before Priya's: the lane's first message, so Inbox shows it,
 *  never Priya's, when nothing is selected (app.js `ensureSelection`). The critical message
 *  wouldn't do: it is alone in its lane, so Inbox shows it without being told to. */
const JORDAN_SELECTED = selected(SEED_IDS.teams1to1, 'Jordan’s').map(expect);
const FROM_JORDAN = [{ name: 'go', arg: '#/inbox' }, { name: 'selectRow', arg: SEED_IDS.teams1to1 }, ...JORDAN_SELECTED];
const DEFAULT_STOPS = [
  {
    id: 'T84', step: [3], title: 'Default Meetings: its sections, no strip and no action items column', route: `#/meetings/${SEED_IDS.readyMeeting}/notes`,
    view: 'default', theme: 'light', width: 1440,
    // Notes is also the section shown at first, and where another meeting opens with no section in
    // its link. So the meeting changes first, on Transcript; the route then changes only the section.
    before: [
      { name: 'go', arg: '#/meetings/mtg-roadmap/transcript' },
      expect({ name: 'another meeting’s Transcript', selector: MEETING_DETAIL('mtg-roadmap', 'transcript'), count: 1 }),
      { name: 'go', arg: `#/meetings/${SEED_IDS.readyMeeting}/transcript` },
      expect({ name: 'the meeting changed, still on Transcript', selector: MEETING_DETAIL(SEED_IDS.readyMeeting, 'transcript'), count: 1 }),
      expect({ name: 'Notes isn’t the section shown', selector: `${MEETING_TAB('notes')}[aria-selected="true"]`, absent: true }),
    ],
    checks: [
      { name: 'the link’s meeting and its Notes', selector: MEETING_DETAIL(SEED_IDS.readyMeeting, 'notes'), count: 1 },
      { name: 'the meetings list', selector: '.ws-mtg-row', min: 2 },
      { name: 'Notes is the section shown', selector: `${MEETING_TAB('notes')}[aria-selected="true"]`, count: 1 },
      ...['transcript', 'tasks', 'files'].map(tab => ({ name: `the ${tab} section`, selector: MEETING_TAB(tab), count: 1 })),
      { name: 'the notes, with their document picker', selector: '.ws-mtg-detail[data-panel="notes"] .ws-mtg-doc-pick-sum', text: 'of 2' },
      { name: 'the people as faces', selector: '.ws-mtg-head .ws-mtg-stack .ws-mtg-faces', count: 1 },
      { name: 'no strip and no summary tabs', selector: '.ws-mtg-strip, .ws-mtg-tabs', absent: true },
      { name: 'no "with …"', selector: '.ws-mtg-with', absent: true },
      { name: 'no action items column', selector: '.ws-mtg-items', absent: true },
    ],
    covers: ['d3.meeting-sections'],
  },
  {
    id: 'T85', step: [1], title: 'Default Today: Customize, ⋯, and a row’s click opens the message in Inbox', route: '#/today',
    view: 'default', theme: 'light', width: 1680,
    before: FROM_JORDAN,
    // Priya's row, in a second picture: Inbox goes from Jordan's message to hers. The wait ends
    // either way, so the checks say which one happened.
    next: {
      title: 'The row’s click opens the message in Inbox',
      action: [click(TODAY_ROW), until('.ws-page-inbox, .ws-today-page .ws-msg-open')],
      checks: [
        { name: 'the Inbox', selector: '.ws-page-inbox', count: 1 },
        ...selected(SEED_IDS.priyaMail, 'Priya’s'),
        { name: 'nothing opened in place', selector: '.ws-crow-body, .ws-msg-open', absent: true },
        { name: 'Today is gone', selector: '.ws-today-page', absent: true },
      ],
    },
    checks: [
      { name: 'Customize', selector: '.ws-today-actions > [data-action="today-customize"]', exact: 'Customize' },
      { name: 'the original ⋯', selector: '.ws-today-actions details[data-menu="today-layouts"] > summary', count: 1 },
      { name: 'not Compact’s ⋯', selector: TODAY_MORE, absent: true },
      { name: 'the greeting', selector: '.ws-today-head', text: 'Good ' },
      { name: 'Priya’s row opens the message', selector: TODAY_ROW, count: 1 },
      { name: 'her row offers Reply inline', selector: TODAY_REPLY_INLINE, exact: 'Reply inline' },
      { name: 'and Reply', selector: `.ws-attention [data-action="attention-reply"][data-id="${SEED_IDS.priyaMail}"]`, exact: 'Reply' },
      { name: 'no row’s click opens in place', selector: '.ws-attention [data-action="attention-open"], .ws-attention .ws-msg-row[aria-expanded]', absent: true },
      { name: 'no row is open', selector: '.ws-today-page .ws-crow-body, .ws-attention [aria-expanded="true"]', absent: true },
    ],
    covers: ['d1.today'],
  },
  {
    id: 'T86', step: [2], title: 'Default Inbox: the reply form, with Save draft and Review & send', route: '#/inbox',
    view: 'default', theme: 'dark', width: 1440, scroll: `${read(SEED_IDS.priyaMail)} [data-form="reply"]`,
    before: FROM_JORDAN,
    // The wait outlasts Compact's 1.5 s autosave, so a save that late is counted too.
    action: [...JORDAN_SELECTED, { name: 'selectRow', arg: SEED_IDS.priyaMail }, { name: 'wait', arg: 2000 }],
    checks: [
      ...selected(SEED_IDS.priyaMail, 'Priya’s'),
      { name: 'the header: Open in Outlook, Done, Snooze, the lane', selector: `${read(SEED_IDS.priyaMail)} .ws-read-actions`, text: ['Open in Outlook', 'Done', 'Snooze'], order: true },
      { name: 'the lane choice', selector: `${read(SEED_IDS.priyaMail)} .ws-read-actions select[data-action="message-lane"]`, count: 1 },
      { name: 'Draft with AI', selector: `${read(SEED_IDS.priyaMail)} .ws-reply-head [data-action="ai-draft-options"]`, text: 'Draft with AI' },
      { name: '"You review every reply before it is sent."', selector: `${read(SEED_IDS.priyaMail)} .ws-reply-actions`, text: 'You review every reply before it is sent.' },
      { name: 'Save draft', selector: `${read(SEED_IDS.priyaMail)} .ws-reply-actions [data-action="draft-save"]`, exact: 'Save draft' },
      { name: 'Review & send, the form’s one submit', selector: `${read(SEED_IDS.priyaMail)} [data-form="reply"][data-review] [type="submit"]`, count: 1, exact: 'Review & send' },
      { name: 'no Send that sends on click', selector: '[data-action="reply-send"]', any: true, absent: true },
      { name: 'none of Compact’s composer', selector: '.ws-reply-bar, #reply-change, .ws-reply-hint, .ws-reply-status', absent: true },
      { name: 'no action_prepare', op: 'action_prepare', count: 0 },
      { name: 'no action_confirm', op: 'action_confirm', count: 0 },
      { name: 'no draft_save', op: 'draft_save', count: 0 },
    ],
    covers: ['d2.reply-form'],
  },
  {
    // The seed turns these on for the other stops; off is the default. ⌘K and ⌘N do nothing then,
    // so first both must work, with the field and the four sources there.
    id: 'T87', step: [6, 9], title: 'Ask, quick capture and the menu-bar count off, as by default', route: '#/settings/notifications',
    view: 'default', theme: 'dark', width: 1440, scroll: '.ws-card:has(input[data-source])',
    before: [
      { name: 'go', arg: '#/settings/notifications' },
      expect({ name: 'the Ask field shows', selector: '#ask-input', count: 1 }),
      expect({ name: 'the four sources are on', selector: 'input[data-source]:checked', any: true, count: 4 }),
      key('k', { meta: true }), until('.ws-ask-recent'), key('Escape', { on: '#ask-input' }),
      expect({ name: 'Recent is closed', selector: '.ws-ask-recent', absent: true }),
      key('n', { meta: true }), until('.ws-capture'), key('Escape', { on: CAPTURE_BOX }),
      expect({ name: 'the capture bar is closed', selector: '.ws-capture', absent: true }),
    ],
    action: [settings({ askInMenu: false, captureEnabled: false, menuBar: MENU_BAR_SOURCES(false) }), key('k', { meta: true }), key('n', { meta: true }), { name: 'menuBar' }],
    after: settings({ askInMenu: true, captureEnabled: true, menuBar: MENU_BAR_SOURCES(true) }),
    always: true,
    checks: [
      { name: 'no Ask field or button in the menu', selector: '.ws-ask-field, #ask-input, [data-action="ask-rail"]', absent: true },
      { name: '⌘K opened nothing', selector: '.ws-ask-recent, .ws-ask-page', absent: true },
      { name: '⌘N opened nothing', selector: '.ws-capture', absent: true },
      { name: 'four switches', selector: 'input[data-source]', any: true, count: 4 },
      { name: 'none on', selector: 'input[data-source]:checked', any: true, absent: true },
      { name: '"Nothing is counted. The icon stays plain."', selector: '.ws-card:has(input[data-source])', text: 'Nothing is counted. The icon stays plain.' },
      { name: 'something still needs fixing', selector: '.ws-mb-fixes .ws-mb-fix', min: 1 },
      { name: 'no number', fact: 'computed.label', equals: '' },
      { name: 'the count is 0', fact: 'computed.count', equals: 0 },
      { name: 'no amber', fact: 'computed.amber', equals: false },
      { name: 'the applied view equals the recount', fact: 'appliedEqualsComputed', equals: true },
      { name: 'no row in the menu', fact: 'rowTexts.length', equals: 0 },
    ],
    covers: ['d9.defaults-off'],
  },
];

/** Templates from plugins (docs/superpowers/specs/2026-12-01-plugin-templates-design.md): the
 *  seed's People templates plugin (`scripts/tour/plugins/people-templates`) has templates and no
 *  code, and Connect reads them at startup. Each stop starts on another route, where what it
 *  checks isn't shown, so its own route must show it. They only go and look: no AI runs and no
 *  plugin changes (plugins-checks.mjs, automations-checks.mjs A10 and meetings-settings-checks.mjs
 *  turn plugins on and off and save from a template on the mock). */
const PEOPLE = 'people-templates';
const PREP = `plugin.${PEOPLE}.one-on-one-prep`;
const FEEDBACK = `plugin.${PEOPLE}.feedback-notes`;
const PREP_CARD = `.ws-auto-template:has([data-id="${PREP}"])`;
const FEEDBACK_CARD = `.ws-ms-tpl-card[data-template="${FEEDBACK}"]`;
const PEOPLE_PAGE = `.ws-plugin-detail[data-plugin-id="${PEOPLE}"]`;
const NO_CODE = 'This plugin has no code and asks for no permissions.';
const BUILT_IN_AUTOMATIONS = ['morning-brief', 'inbox-triage', 'commitments', 'budget-reply', 'formal-summary', 'draft-replies', 'end-of-day', 'weekly-reflection'];
const TEMPLATE_STOPS = [
  {
    id: 'T88', step: [5], title: 'Automations › Templates: a plugin’s template after the built-in ones, "From People templates"', route: '#/automations/templates',
    view: 'default', theme: 'light', width: 1440, scroll: PREP_CARD,
    before: [
      { name: 'go', arg: '#/automations/automations' },
      expect({ name: 'the plugin’s template isn’t shown', selector: PREP_CARD, absent: true }),
    ],
    checks: [
      { name: 'the 8 built-in templates, then the plugin’s', selector: '.ws-auto-template [data-action="automation-template"]', ids: [...BUILT_IN_AUTOMATIONS, PREP] },
      { name: 'its card', selector: PREP_CARD, count: 1 },
      { name: '"From People templates"', selector: `${PREP_CARD} .ws-auto-template-from`, exact: 'From People templates' },
      { name: 'its name', selector: `${PREP_CARD} h2`, exact: 'One-on-one prep' },
      { name: 'when it runs', selector: `${PREP_CARD} .ws-auto-trigger`, exact: 'Mondays at 08:30' },
      { name: 'what it delivers', selector: PREP_CARD, text: 'Delivers to Today.' },
      { name: 'Use template', selector: `${PREP_CARD} [data-action="automation-template"][data-id="${PREP}"]`, exact: 'Use template' },
      { name: 'nothing saved', op: 'automation_save', count: 0 },
    ],
    covers: ['pt5.automation-gallery'],
  },
  {
    id: 'T89', step: [3], title: 'Settings › Note templates: a plugin’s note template under "From plugins"', route: '#/settings/meetings-templates',
    view: 'compact', theme: 'dark', width: 1440, scroll: FEEDBACK_CARD,
    before: [
      { name: 'go', arg: '#/automations/templates' },
      expect({ name: 'the plugin’s note template isn’t shown', selector: FEEDBACK_CARD, absent: true }),
    ],
    checks: [
      { name: 'Built-in first, "From plugins" after', selector: '.ws-ms-group-title', text: ['Built-in', 'From plugins'], order: true },
      { name: 'its card', selector: FEEDBACK_CARD, count: 1, text: 'Feedback notes' },
      { name: 'badged "From People templates"', selector: `${FEEDBACK_CARD} .ws-ms-tpl-badges`, text: 'From People templates' },
      { name: 'View, not Edit', selector: `${FEEDBACK_CARD} .ws-ms-tpl-open[data-action="meetings-settings-tpl-view"]`, exact: 'View' },
      { name: 'Edit a copy in its menu', selector: `${FEEDBACK_CARD} [data-action="meetings-settings-tpl-dup"]`, any: true, exact: 'Edit a copy' },
      { name: 'no Edit, Reset or Delete', selector: `${FEEDBACK_CARD} [data-action="meetings-settings-tpl-edit"], ${FEEDBACK_CARD} [data-action="meetings-settings-tpl-reset"], ${FEEDBACK_CARD} [data-action="meetings-settings-tpl-delete"]`, any: true, absent: true },
      { name: 'nothing saved', op: 'template_save', count: 0 },
    ],
    covers: ['pt3.note-templates'],
  },
  {
    id: 'T90', step: [0], title: 'A templates-only plugin’s page: its Templates, the links, and no code', route: `#/settings/plugins/${PEOPLE}`,
    view: 'default', theme: 'dark', width: 1000,
    before: [
      { name: 'go', arg: '#/settings/plugins/hello' },
      expect({ name: 'another plugin’s page', selector: '.ws-plugin-detail[data-plugin-id="hello"]', count: 1 }),
      expect({ name: 'with no Templates', selector: '.ws-plugin-templates', absent: true }),
      expect({ name: 'and no "no code" sentence', selector: '#workspace-main', notText: [NO_CODE] }),
    ],
    checks: [
      { name: 'its page', selector: PEOPLE_PAGE, count: 1 },
      { name: 'one Templates section', selector: '.ws-plugin-templates', count: 1 },
      { name: 'titled Templates', selector: `${PEOPLE_PAGE} .ws-plugin-templates h4`, exact: 'Templates' },
      { name: 'both templates, with their types', selector: `${PEOPLE_PAGE} .ws-plugin-tpl`, count: 2, text: ['One-on-one prep', 'Automation', 'Feedback notes', 'Note template'], order: true },
      { name: 'what the automation reads and delivers', selector: `${PEOPLE_PAGE} .ws-plugin-tpl`, text: ['Mondays at 08:30', 'Delivers to Today.'], order: true },
      { name: 'Read, closed', selector: `${PEOPLE_PAGE} .ws-plugin-tpl-read:not([open]) > summary`, count: 2 },
      { name: 'no file it can’t use', selector: '.ws-plugin-tpl-problem', absent: true },
      { name: 'a link to Automations › Templates', selector: `${PEOPLE_PAGE} .ws-plugin-templates [data-action="automations-tab"][data-tab="templates"]`, count: 1 },
      { name: 'a link to Note templates', selector: `${PEOPLE_PAGE} .ws-plugin-templates [data-action="settings-tab"][data-tab="meetings-templates"]`, count: 1 },
      { name: `"${NO_CODE}"`, selector: '#workspace-main', text: NO_CODE },
    ],
    covers: ['pt0.plugin-page'],
  },
];

/** "Run with" where a job starts (docs/superpowers/specs/2026-12-03-run-with-picker-design.md):
 *  the control in Draft options, the Make notes form's side column and the Ask page box. Each
 *  starts where its control isn't open, opens it with its own toggle and only looks: no draft,
 *  notes or answer starts and nothing is saved (reply-checks.mjs R39, meetings-checks.mjs M-RW1–3
 *  and ask-checks.mjs Q15 send and save on the mock). */
const RUN_WITH_DRAFT = '#draft-options [data-run-with-field="draft-run"]';
const RUN_WITH_NOTES = `form[data-form="meeting-notes"][data-id="${SEED_IDS.notesFormMeeting}"] [data-run-with-field="notes-run"]`;
const RUN_WITH_ASK = '.ws-ask-dock [data-run-with-field="ask-run"]';
/** The open control's parts, `all` its "All <kind>" choice. */
const runWithOpen = (scope, panel, kind, all) => [
  { name: '"Run with …", the choice and its status dot', selector: `${scope} .ws-run-with-head`, text: 'Run with' },
  { name: 'the status dot names "Working"', selector: `${scope} .ws-run-with-dot[aria-label="Working"][title="Working"]`, any: true, count: 1 },
  { name: '"Harness: Claude Code"', selector: `#${panel}`, text: 'Harness: Claude Code' },
  { name: `Profile: "Default for ${kind}" first`, selector: `#${panel} select[data-field="profile"]`, text: `Default for ${kind}` },
  { name: 'Model: "Profile default"', selector: `#${panel} select[data-field="model"]`, text: 'Profile default' },
  { name: `"Use for:", "This time", "${all}"`, selector: `#${panel} .ws-run-with-use`, text: ['Use for:', 'This time', all], order: true },
  { name: '"This time" is chosen', selector: `#${panel} input[data-field="use"][value="once"]:checked`, any: true, count: 1 },
  { name: 'nothing saved to Settings › AI', op: 'ai_settings_save', count: 0 },
];
const RUN_WITH_STOPS = [
  {
    id: 'T91', step: [2], title: 'Draft options: "Run with" open, for this time or all chat drafts', route: '#/inbox',
    view: 'compact', theme: 'light', width: 1440, scroll: '#draft-options',
    before: [{ name: 'go', arg: '#/today' }, expect({ name: 'no Draft options open', selector: '#draft-options', absent: true })],
    action: [{ name: 'openMore', arg: `reply:${SEED_IDS.teams1to1}` }, click(`${crow(SEED_IDS.teams1to1)} [data-action="ai-draft-options"]`), until('#draft-options'),
      click(`${RUN_WITH_DRAFT} [data-action="run-with-toggle"]`), until('#draft-run-panel'), { name: 'wait', arg: 300 }],
    after: click('#draft-options [data-action="ai-draft-cancel"]'),
    checks: [
      { name: 'Draft options with its control', selector: RUN_WITH_DRAFT, count: 1 },
      ...runWithOpen(RUN_WITH_DRAFT, 'draft-run-panel', 'chat drafts', 'All chat drafts'),
      { name: 'the instructions box is still there', selector: '#draft-options #draft-instructions', count: 1 },
      { name: 'no draft started', op: 'ai_draft', count: 0 },
    ],
    covers: ['rw2.draft-options'],
  },
  {
    id: 'T92', step: [3], title: 'Make notes: "Run with" in the form’s side column', route: `#/meetings/${SEED_IDS.notesFormMeeting}/notes`,
    view: 'default', theme: 'dark', width: 1680, scroll: RUN_WITH_NOTES,
    before: [{ name: 'go', arg: `#/meetings/${SEED_IDS.readyMeeting}/notes` }, expect({ name: 'no Make notes form with the control', selector: RUN_WITH_NOTES, absent: true })],
    action: [click(`${RUN_WITH_NOTES} [data-action="run-with-toggle"]`), until('#notes-run-panel'), { name: 'wait', arg: 300 }],
    after: click(`${RUN_WITH_NOTES} [data-action="run-with-toggle"]`),
    checks: [
      { name: 'the control in the form’s side column', selector: `.ws-mtg-form-side ${RUN_WITH_NOTES.split(' ').pop()}`, count: 1 },
      ...runWithOpen(RUN_WITH_NOTES, 'notes-run-panel', 'meeting notes', 'All meeting notes'),
      { name: 'the wishes box is still there', selector: `form[data-form="meeting-notes"][data-id="${SEED_IDS.notesFormMeeting}"] textarea[name="wishes"]`, count: 1 },
      { name: 'no notes started', op: 'meeting_notes', count: 0 },
    ],
    covers: ['rw3.make-notes'],
  },
  {
    id: 'T93', step: [9], title: 'The Ask page box: the "Run with" chip inside it, beside Ask', route: '#/ask',
    view: 'compact', theme: 'dark', width: 1000, scroll: RUN_WITH_ASK,
    before: [{ name: 'go', arg: '#/today' }, expect({ name: 'no Ask box control open', selector: RUN_WITH_ASK, absent: true })],
    action: [click(`${RUN_WITH_ASK} [data-action="run-with-toggle"]`), until('#ask-run-panel'), { name: 'wait', arg: 300 }],
    after: click(`${RUN_WITH_ASK} [data-action="run-with-toggle"]`),
    checks: [
      { name: 'the chip inside the box', selector: `.ws-ask-dock form.ws-ask-page-box [data-run-with-field="ask-run"]`, count: 1 },
      ...runWithOpen(RUN_WITH_ASK, 'ask-run-panel', 'Ask answers', 'All Ask answers'),
      { name: 'the menu’s Ask field has no control', selector: '.ws-ask-field [data-run-with-field]', absent: true },
      { name: 'nothing asked', op: 'ask_start', count: 0 },
    ],
    covers: ['rw9.ask-box'],
  },
];

/** Today's "Reply inline" in Default (2026-12-03-compact-meetings-inbox-today-design.md § 3): the
 *  row opens in place on Today with Default's own form. It looks and clicks nothing in the form,
 *  then closes the row again. */
const TODAY_INLINE_STOPS = [
  {
    id: 'T94', step: [1], title: 'Default Today: "Reply inline" opens Priya’s row in place, with Save draft and Review & send', route: '#/today',
    view: 'default', theme: 'dark', width: 1440, scroll: TODAY_OPEN,
    before: [{ name: 'go', arg: '#/inbox' }, expect({ name: 'no Today row open', selector: TODAY_OPEN, absent: true })],
    action: [click(TODAY_REPLY_INLINE), until(`${TODAY_OPEN} [data-form="reply"][data-review]`), { name: 'wait', arg: 300 }],
    after: click(TODAY_REPLY_INLINE),
    checks: [
      { name: 'one row open, on Today', selector: TODAY_OPEN, count: 1 },
      { name: 'still Today', selector: '.ws-today-page', count: 1 },
      { name: 'its Reply inline says open', selector: TODAY_REPLY_INLINE, attr: ['aria-expanded', 'true'] },
      { name: 'the thread’s last messages', selector: `${TODAY_OPEN} .ws-thread .ws-bubble`, min: 1 },
      { name: 'Draft with AI', selector: `${TODAY_OPEN} .ws-reply-head [data-action="ai-draft-options"]`, text: 'Draft with AI' },
      { name: 'Save draft', selector: `${TODAY_OPEN} .ws-reply-actions [data-action="draft-save"]`, exact: 'Save draft' },
      { name: 'Review & send, the form’s one submit', selector: `${TODAY_OPEN} [data-form="reply"][data-review] [type="submit"]`, count: 1, exact: 'Review & send' },
      { name: 'none of Compact’s composer', selector: '.ws-reply-bar, #reply-change, .ws-reply-hint, [data-action="reply-send"]', absent: true },
      { name: 'no action_prepare', op: 'action_prepare', count: 0 },
      { name: 'no draft_save', op: 'draft_save', count: 0 },
    ],
    covers: ['d1.today-reply-inline'],
  },
];

/** Step 4, last: removing the Todoist plugin (settings-tasks-checks.mjs). It leaves Todoist
 *  removed, so it runs after every other stop, step 9's quick capture into Todoist included. */
const REMOVING_TODOIST = {
  id: 'T61', step: [4], title: 'Removing the Todoist plugin puts tasks back in Connect', route: '#/settings/plugins/todoist',
  view: 'default', theme: 'light', width: 1440,
  // Removing deletes the plugin's files, all inside the tour's own test folder; this one stop
  // allows that control and that request, and runs last.
  allow: ['plugin-remove', 'plugins_request:remove'],
  // The dialog ignores a submit in its first moments (ui.js `COMMIT_GUARD_MS`), as a person's
  // double click would be; the click comes after it.
  action: [click('[data-action="plugin-remove"][data-plugin-id="todoist"]'), until('.ws-modal[open] button[type="submit"]'), { name: 'wait', arg: 900 },
    click('.ws-modal[open] button[type="submit"]'), { name: 'untilText', arg: { selector: '.ws-toast', text: 'back in Connect' } }],
  checks: [
    // Exactly one toast says it, and it says exactly this (never the removal's own "Todoist is
    // removed. Its data is kept." success toast beside it): joining the text of every `.ws-toast`
    // (as a plain `text` check does) would still pass with three of this one shown at once.
    { name: '"Todoist was removed, so tasks are back in Connect." — exactly one toast', selector: '.ws-toast.ws-toast-info', count: 1, exact: 'Todoist was removed, so tasks are back in Connect.' },
    // Design §11 ruling 16: removing a provider switches to Local once.
    { name: 'exactly one task_provider_set', op: 'task_provider_set', count: 1 },
  ],
  covers: ['tp4.removed-local'],
};

export const STOPS = [
  // ---------------------------------------------------------------- step 0 (plugins-checks.mjs)
  {
    id: 'T01', step: [0], title: 'Settings › Plugins: the built-in marketplaces', route: '#/settings/plugins',
    view: 'default', theme: 'light', width: 1440,
    checks: [
      { name: 'codemie is badged Built-in', selector: '.ws-market-row[data-market="codemie"]', text: 'Built-in' },
      { name: 'onetest is badged Built-in', selector: '.ws-market-row[data-market="onetest"]', text: 'Built-in' },
      { name: 'codemie is listed before onetest', selector: '.ws-market-row[data-market="codemie"]', before: '.ws-market-row[data-market="onetest"]' },
      { name: 'codemie has no remove button', selector: '[data-action="market-remove"][data-market="codemie"]', absent: true },
      { name: 'onetest has no remove button', selector: '[data-action="market-remove"][data-market="onetest"]', absent: true },
      { name: 'codemie says Not fetched yet', selector: '.ws-market-row[data-market="codemie"]', text: 'Not fetched yet' },
      { name: 'Todoist is installed and provides tasks', selector: '#workspace-main', text: ['Todoist', 'Provides tasks'], order: true },
    ],
    covers: ['m0.builtin-first', 'm0.not-fetched', 'tp4.provides-tasks'],
  },

  // ---------------------------------------------------------------- step 1 (compact-checks.mjs)
  {
    id: 'T02', step: [1], title: 'Settings › Appearance: the View card on Compact', route: '#/settings/appearance',
    view: 'compact', theme: 'dark', width: 1440,
    checks: [
      { name: 'the View card has Compact pressed', selector: '[data-action="view-set"][data-view="compact"][aria-selected="true"]', count: 1 },
      { name: 'the app is drawn in Compact', selector: '#workspace-app[data-view="compact"]', count: 1 },
      { name: 'Compact line height (compact C3)', selector: '#workspace-app', css: ['line-height', '18px'] },
    ],
    covers: ['c1.view-setting', 'c1.compact-sizes'],
  },
  {
    id: 'T03', step: [1], title: 'Inbox in Default: the list and the reading pane', route: '#/inbox',
    view: 'default', theme: 'light', width: 1440,
    checks: [
      { name: 'the app is drawn in Default', selector: '#workspace-app[data-view="default"]', count: 1 },
      { name: 'the list', selector: '.ws-inbox-row', min: 2 },
      { name: 'the reading pane', selector: '.ws-reader' },
    ],
    covers: ['c1.default-unchanged'],
  },
  {
    id: 'T04', step: [1], title: 'Inbox in Compact: one list, rows closed', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1440,
    checks: [
      { name: 'two-line rows', selector: '.ws-inbox-row-compact .ws-crow-last', min: 2 },
      { name: 'no reading pane', selector: '.ws-reader', absent: true },
      { name: 'no row open', selector: '.ws-inbox-row[aria-expanded="true"]', absent: true },
      { name: 'Compact nav button height (compact C3)', selector: '.ws-nav button[data-route="inbox"]', css: ['height', '28px'] },
      { name: 'Compact Inbox title size (compact C3)', selector: '.ws-inbox-title h1', css: ['font-size', '22px'] },
    ],
    covers: ['c1.compact-inbox', 'c1.compact-sizes'],
  },

  // ---------------------------------------------------------------- steps 1, 2 (compact-checks.mjs C6, reply-checks.mjs)
  {
    id: 'T05', step: [1, 2], title: 'Compact Inbox: Jordan’s 1:1 open in place', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1440, action: { name: 'openRow', arg: SEED_IDS.teams1to1 },
    checks: [
      { name: 'the row is open in place', selector: `.ws-inbox-row[data-id="${SEED_IDS.teams1to1}"][aria-expanded="true"]`, count: 1 },
      { name: 'the thread under the row', selector: `${crow(SEED_IDS.teams1to1)} .ws-thread-compact` },
      { name: 'the reply box under the row', selector: `${crow(SEED_IDS.teams1to1)} #reply-body`, count: 1 },
      { name: 'the ✦ hint', selector: `${crow(SEED_IDS.teams1to1)} .ws-reply-hint`, exact: 'Write a reply, or ✦ draft with AI' },
      { name: 'primary "Send to Jordan"', selector: `${bar(crow(SEED_IDS.teams1to1))} [data-action="reply-send"]`, exact: 'Send to Jordan' },
      { name: 'Snooze ▾', selector: `${bar(crow(SEED_IDS.teams1to1))} > details[data-menu="reply-snooze"]`, count: 1 },
      { name: '⋯', selector: `${bar(crow(SEED_IDS.teams1to1))} > details[data-menu="reply-more"]`, count: 1 },
      { name: 'three controls, no fourth', selector: controls(crow(SEED_IDS.teams1to1)), count: 3 },
    ],
    covers: ['c1.open-in-place', 'r2.named-send', 'r2.draft-link', 'r2.three-controls'],
  },
  {
    id: 'T06', step: [2], title: 'Compact Inbox: the reply ⋯ menu', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1440, action: { name: 'openMore', arg: `reply:${SEED_IDS.teams1to1}` },
    checks: [
      { name: '⋯ is open', selector: `${crow(SEED_IDS.teams1to1)} details[data-menu="reply-more"][open]`, count: 1 },
      // Summarize joins the list only on a long conversation with no summary yet
      // (view-inbox.js `summaryOffer`); this 1:1 is short, so it isn't offered here.
      {
        name: 'Done, Draft options…, Open in Teams, Move to lane, Add a task, in that order',
        selector: `${crow(SEED_IDS.teams1to1)} details[data-menu="reply-more"] .ws-menu-panel`,
        text: ['Done', 'Draft options…', 'Open in Teams', 'Move to lane', 'Add a task'], order: true,
      },
    ],
    covers: ['r2.more-menu'],
  },
  {
    id: 'T07', step: [2], title: 'Compact Inbox: a typed reply, the change line and autosave', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1440, action: { name: 'typeReply', arg: `${SEED_IDS.teams1to1}:Sure, at 14:30.` },
    checks: [
      { name: 'the box holds the typed text', selector: `${crow(SEED_IDS.teams1to1)} #reply-body`, value: 'Sure, at 14:30.' },
      { name: 'the "✦ Tell AI what to change" line', selector: `${crow(SEED_IDS.teams1to1)} #reply-change` },
      { name: '"Saved on this device" after autosave', selector: `${crow(SEED_IDS.teams1to1)} .ws-reply-status`, exact: 'Saved on this device' },
    ],
    covers: ['r2.change-line', 'r2.autosave'],
  },
  {
    id: 'T08', step: [2], title: 'Compact Inbox: Priya’s mail open in place', route: '#/inbox',
    view: 'compact', theme: 'light', width: 1440, action: { name: 'openRow', arg: SEED_IDS.priyaMail },
    checks: [
      { name: 'the mail is open under its row', selector: crow(SEED_IDS.priyaMail), count: 1 },
      { name: 'primary "Send to Priya…"', selector: `${bar(crow(SEED_IDS.priyaMail))} [data-action="reply-send"]`, exact: 'Send to Priya…' },
      { name: 'three controls', selector: controls(crow(SEED_IDS.priyaMail)), count: 3 },
    ],
    covers: ['r2.mail-ellipsis', 'r2.three-controls'],
  },
  {
    id: 'T09', step: [2], title: 'Compact Inbox at 1000: the critical message', route: '#/inbox',
    view: 'compact', theme: 'dark', width: 1000, action: { name: 'openRow', arg: SEED_IDS.critical },
    checks: [
      { name: 'the message is open under its row', selector: crow(SEED_IDS.critical), count: 1 },
      { name: 'Acknowledge is a visible button on the bar', selector: `${bar(crow(SEED_IDS.critical))} > [data-action="message-ack"]`, count: 1 },
      { name: 'no Snooze ▾ in its place', selector: `${bar(crow(SEED_IDS.critical))} > details[data-menu="reply-snooze"]`, absent: true },
      { name: 'three controls', selector: controls(crow(SEED_IDS.critical)), count: 3 },
    ],
    covers: ['r2.acknowledge', 'r2.three-controls'],
  },

  // ---------------------------------------------------------------- step 1: Today and the menu (compact-checks.mjs C4, C5)
  {
    id: 'T10', step: [1], title: 'Compact Today: the head', route: '#/today',
    view: 'compact', theme: 'light', width: 1440,
    checks: [
      { name: 'the date and summary line', selector: '.ws-today-head .ws-today-sum-link[data-route="inbox"][data-lane="reply"]', count: 1 },
      { name: 'no avatar', selector: '.ws-today-avatar', absent: true },
      { name: 'no greeting', selector: '.ws-today-head', notText: ['Good morning', 'Good afternoon', 'Good evening'] },
      { name: 'one ⋯', selector: `${TODAY_MORE} > summary`, count: 1 },
    ],
    covers: ['c1.compact-today'],
  },
  {
    id: 'T11', step: [1], title: 'Compact Today: the ⋯ menu', route: '#/today',
    view: 'compact', theme: 'light', width: 1440, action: { name: 'openTodayMore' },
    checks: [
      { name: '⋯ is open', selector: `${TODAY_MORE}[open]`, count: 1 },
      { name: 'Layouts, Add widget, Customize, Lock layouts', selector: `${TODAY_MORE} .ws-menu-panel`, text: ['Layouts', 'Add widget', 'Customize', 'Lock layouts'] },
    ],
    covers: ['c1.today-menu'],
  },
  {
    id: 'T12', step: [1, 4, 5], title: 'Compact Today at 1680: widgets', route: '#/today',
    view: 'compact', theme: 'dark', width: 1680, scroll: '.ws-commitments',
    checks: [
      { name: 'no layout toolbar before ⋯ opens', selector: '.ws-today-head [data-action="today-lock"], .ws-today-head [data-action="today-customize"], .ws-today-head .ws-today-layout-pill', absent: true },
      { name: '⋯ present', selector: `${TODAY_MORE} > summary`, count: 1 },
      { name: 'the Tasks widget', selector: '.ws-commitments' },
      { name: 'no trash button with a provider', selector: '.ws-commitments [data-action="task-delete"]', absent: true },
      { name: '"Made 2 tasks in Todoist ›"', selector: '.ws-auto-card a.ws-auto-made', text: 'Made 2 tasks in Todoist ›' },
    ],
    covers: ['c1.today-menu', 'tp4.today-widget', 'ct5.today-made'],
  },
  {
    id: 'T13', step: [1], title: 'Settings › Layout: hiding Calendar from the menu', route: '#/settings/layout',
    view: 'default', theme: 'light', width: 1440, action: { name: 'hidePage', arg: 'calendar' }, after: { name: 'showPage', arg: 'calendar' },
    scroll: '.ws-card:has(input[data-action="menu-page"])',
    checks: [
      { name: 'a Menu switch per page', selector: 'input[data-action="menu-page"][data-page]', min: 5 },
      { name: 'Calendar is switched off', selector: 'input[data-action="menu-page"][data-page="calendar"]:not(:checked)', count: 1 },
      { name: 'Calendar is gone from the menu while hidden', selector: '.ws-sidebar [data-route="calendar"]', absent: true },
    ],
    covers: ['c1.hide-pages'],
  },

  // ---------------------------------------------------------------- step 3 (meetings-view-checks.mjs)
  {
    id: 'T14', step: [3], title: 'A ready meeting in Compact: Default’s meeting, Notes first', route: MTG,
    view: 'compact', theme: 'light', width: 1440,
    checks: [
      { name: 'Notes is the tab shown', selector: `${SEC_TAB('notes')}[aria-selected="true"]`, count: 1 },
      { name: 'Notes, Transcript, Tasks and Files', selector: '.ws-pane-tabs[aria-label="Meeting sections"]', text: ['Notes', 'Transcript', 'Tasks', 'Files'], order: true },
      { name: 'one row of tabs: no "Meeting" section tab', selector: '[data-tab="mtg-meeting"]', absent: true },
      { name: 'the notes', selector: '.ws-mtg-detail[data-panel="notes"] .ws-mtg-docpage .ws-md' },
      { name: 'the list, its own section', selector: '.ws-mtg-row', min: 2 },
      { name: 'no strip, summary tabs or action items column', selector: '.ws-mtg-strip, .ws-mtg-tabs, .ws-mtg-items', absent: true },
    ],
    covers: ['mv3.default-meeting'],
  },
  {
    id: 'T15', step: [3], title: 'A ready meeting: Notes’ document tools', route: MTG,
    view: 'compact', theme: 'light', width: 1440,
    checks: [
      { name: 'the document picker', selector: '.ws-mtg-doc-pick-sum', text: 'of 2' },
      { name: 'New summary', selector: '.ws-mtg-doctools [data-action="meeting-make-notes"]', text: 'New summary' },
      { name: 'Edit', selector: '.ws-mtg-doctools [data-action="doc-edit"]', text: 'Edit' },
      { name: 'the document’s ⋯', selector: '.ws-mtg-doctools [data-menu^="doc-"] > summary', count: 1 },
    ],
    covers: ['mv3.doc-tools'],
  },
  {
    id: 'T16', step: [3], title: 'A ready meeting: the header’s ⋯', route: MTG,
    view: 'compact', theme: 'light', width: 1440, action: { name: 'openMore', arg: 'meeting' },
    checks: [
      { name: '⋯ is open', selector: `${MEETING_MORE}[open]`, count: 1 },
      { name: 'Hide from the list', selector: `${MEETING_MORE} [data-action="meeting-hide"]`, count: 1 },
      { name: 'Make notes with…', selector: `${MEETING_MORE} [data-action="meeting-make-notes"]`, count: 1 },
      { name: 'the folder', selector: `${MEETING_MORE} .ws-menu-panel`, text: ['Show folder in', 'Copy folder path'], order: true },
    ],
    covers: ['mv3.header-more'],
  },
  {
    id: 'T17', step: [3], title: 'A meeting’s transcript in Compact at 1000', route: `#/meetings/${SEED_IDS.readyMeeting}/transcript`,
    // The tab shown stays for the next meeting opened: back to Notes for the stops after this one.
    view: 'compact', theme: 'dark', width: 1000, after: { name: 'go', arg: MTG },
    checks: [
      { name: 'the Transcript tab is shown', selector: `${SEC_TAB('transcript')}[aria-selected="true"]`, count: 1 },
      { name: 'the transcript', selector: '.ws-mtg-transcript' },
    ],
    covers: ['mv3.transcript-tab'],
  },
  {
    id: 'T18', step: [3], title: 'The meetings list in Compact at 1000', route: '#/meetings',
    view: 'compact', theme: 'dark', width: 1000,
    checks: [
      { name: 'the list', selector: '.ws-mtg-row', min: 2 },
      { name: 'Needs you', selector: '.ws-mtg-needs', text: 'Needs you' },
      { name: 'rows that need you', selector: '.ws-mtg-needs .ws-mtg-row', min: 1 },
    ],
    covers: ['mv3.list-needs-you'],
  },
  {
    id: 'T19', step: [3, 5], title: 'Settings › Note templates: the templates, and no "When you open a meeting"', route: '#/settings/meetings-templates',
    view: 'default', theme: 'light', width: 1440,
    checks: [
      { name: 'no "When you open a meeting" card', selector: '.ws-card:has([data-action="meetings-settings-open-on"])', absent: true },
      { name: 'no pinned list or Pin a summary ▾', selector: '.ws-ms-pins, details[data-menu="ms-pin-add"]', absent: true },
      { name: 'the default template', selector: 'select[aria-label="Default template"]', count: 1 },
      { name: 'a Formal summary template card', selector: '.ws-ms-tpl-card[data-template="formal-summary"]', count: 1 },
    ],
    covers: ['mv3.settings-removed', 'ct5.formal-template'],
  },

  // ---------------------------------------------------------------- step 4 (tasks-provider-checks.mjs, tasks-dates-checks.mjs, settings-tasks-checks.mjs)
  {
    id: 'T20', step: [4], title: 'Tasks with Todoist: By date', route: '#/tasks',
    view: 'default', theme: 'light', width: 1440,
    checks: [
      { name: 'By date and List, no Board', selector: '.ws-tasks-heading [data-action="tasks-view"]', text: ['By date', 'List'], order: true },
      { name: 'no Board', selector: '.ws-tasks-heading [data-action="tasks-view"][data-view="board"]', absent: true },
      { name: 'By date is a provider’s', selector: '.ws-tdate[data-provider]', count: 1 },
      { name: 'To review', selector: 'section.ws-tdate-review', text: 'To review' },
      { name: 'Late', selector: 'section.ws-tdate-late', count: 1 },
      { name: 'Today', selector: 'section.ws-tdate-today', count: 1 },
      { name: 'the folds Next 7 days, No date, Later than that', selector: 'section.ws-tdate-later', text: ['Next 7 days', 'No date', 'Later than that'], order: true },
      { name: '"Check with Marek"', selector: `${TASK(SEED_IDS.checkWithTask)} .ws-tdate-text`, text: 'Check with Marek' },
      { name: 'Looks handled', selector: '.ws-tdate-handled', text: 'Looks handled' },
      { name: 'the "Not in Todoist yet" dot', selector: '.ws-tdate-pending', min: 1 },
      { name: 'the parked row’s sentence', selector: '.ws-tdate-row-parked .ws-tdate-error', min: 1 },
    ],
    covers: ['tp4.by-date', 'tp4.check-with', 'tp4.looks-handled', 'tp4.pending-parked'],
  },
  {
    id: 'T21', step: [4], title: 'Tasks: the Check with row unfolded', route: '#/tasks',
    view: 'default', theme: 'light', width: 1440, action: { name: 'unfoldTask', arg: SEED_IDS.checkWithTask },
    checks: [
      { name: 'the row is open', selector: `${TASK(SEED_IDS.checkWithTask)}.ws-tdate-open`, count: 1 },
      { name: 'Nudge Marek', selector: `${TASK(SEED_IDS.checkWithTask)} .ws-btn-primary`, exact: 'Nudge Marek' },
      { name: 'Snooze ▾', selector: `${TASK(SEED_IDS.checkWithTask)} .ws-tdate-acts`, text: 'Snooze' },
      { name: '⋯', selector: `${TASK(SEED_IDS.checkWithTask)} .ws-tdate-acts details[data-menu] > summary`, min: 1 },
    ],
    covers: ['tp4.check-with'],
  },
  {
    id: 'T22', step: [4], title: 'Settings › Tasks: where your tasks live', route: '#/settings/meetings-tasks',
    view: 'default', theme: 'dark', width: 1440,
    checks: [
      { name: '"Where your tasks live"', selector: '.ws-tasks-provider-list[role="radiogroup"]', count: 1 },
      { name: 'Connect is offered', selector: 'input[name="tasks-provider"][value="local"]', count: 1 },
      { name: 'Todoist is chosen', selector: 'input[name="tasks-provider"][value="plugin:todoist"]:checked', count: 1 },
      { name: 'the API token field (a password box)', selector: '[data-provider-secret="token"] input[type=password]', count: 1 },
      { name: 'the Project field', selector: '[data-change="tasks-provider-setting"][data-key="project"]', count: 1 },
      { name: 'the App label field', selector: '[data-change="tasks-provider-setting"][data-key="label"]', count: 1 },
    ],
    covers: ['tp4.settings-radio', 'tp4.token-fields'],
  },
  {
    id: 'T23', step: [4], title: 'Compact Tasks on Connect: the Board', route: '#/tasks',
    view: 'compact', theme: 'light', width: 1440, action: { name: 'setProvider', arg: 'local' },
    // Back to Todoist the way the user goes: Settings › Tasks, Todoist. The seed has not offered
    // the copy yet, so Connect asks first (`T23-next`); "Not now" switches without copying.
    next: {
      title: 'Choosing Todoist again: "Copy your open tasks to Todoist?"',
      action: [{ name: 'go', arg: '#/settings/meetings-tasks' }, { name: 'click', arg: 'input[name="tasks-provider"][value="plugin:todoist"]' }, { name: 'until', arg: '.ws-modal[open]' }, { name: 'wait', arg: 400 }],
      checks: [
        { name: '"Copy your open tasks to Todoist?"', selector: '.ws-modal[open]', text: 'Copy your open tasks to Todoist?' },
        { name: 'Not now and Copy', selector: '.ws-modal[open] button[name="decision"]', count: 2 },
      ],
    },
    after: [{ name: 'click', arg: '.ws-modal[open] button[value="skip"]' }, { name: 'until', arg: 'input[name="tasks-provider"][value="plugin:todoist"]:checked' }],
    checks: [
      { name: 'Board, List and By date', selector: '.ws-tasks-heading [data-action="tasks-view"]', text: ['Board', 'List', 'By date'], order: true },
      { name: 'the board', selector: '.ws-task-board' },
    ],
    covers: ['tp4.local-board', 'tp4.copy-dialog'],
  },

  // ---------------------------------------------------------------- step 5 (automations-checks.mjs), step 7 (ai-routes-checks.mjs)
  {
    id: 'T24', step: [5], title: 'Automations › Templates: the gallery', route: '#/automations/templates',
    view: 'default', theme: 'light', width: 1440,
    checks: [
      {
        name: 'Morning briefing, Inbox triage, Commitments, Budget request reply, Formal meeting summary, in that order',
        selector: '.ws-auto-template [data-action="automation-template"]', ids: ['morning-brief', 'inbox-triage', 'commitments', 'budget-reply', 'formal-summary'],
      },
      { name: 'Inbox triage’s card: "Delivers to Today and tasks in Todoist."', selector: '.ws-auto-template:has([data-id="inbox-triage"])', text: 'Delivers to Today and tasks in Todoist.' },
    ],
    covers: ['ct5.gallery', 'ct5.deliver-chips'],
  },
  {
    id: 'T25', step: [5], title: 'Automations: Inbox triage from its template', route: '#/automations/templates',
    view: 'default', theme: 'light', width: 1440, action: { name: 'useTemplate', arg: 'inbox-triage' }, after: { name: 'cancelModal' },
    scroll: '.ws-modal[open] #auto-deliver',
    checks: [
      { name: 'the editor is open', selector: '.ws-modal[open] #automation-editor', count: 1 },
      { name: '"Tasks in Todoist" in Deliver', selector: '.ws-auto-switch:has([data-deliver="createTasks"]) .ws-switch-label', exact: 'Tasks in Todoist' },
      { name: 'it is on', selector: '[data-deliver="createTasks"]:checked', count: 1 },
      { name: 'the Read box offers "Messages since the last run"', selector: '#auto-read', text: 'Messages since the last run', any: true },
      { name: 'the profile’s Default line names the row', selector: '#auto-profile option', any: true, text: 'Default · Inbox triage (' },
    ],
    covers: ['ct5.editor-tasks', 'ct5.read-box', 'pm7.editor-default'],
  },
  {
    id: 'T26', step: [5, 7], title: 'Compact Run log: the triage run unfolded', route: '#/automations/runs',
    view: 'compact', theme: 'dark', width: 1440, action: { name: 'unfoldRun', arg: SEED_IDS.triageRun },
    checks: [
      { name: '"Tasks: 2 made in Todoist, 1 already there"', selector: `#run-${SEED_IDS.triageRun}`, text: 'Tasks: 2 made in Todoist, 1 already there' },
      { name: 'the fallback line', selector: `#run-${SEED_IDS.fallbackRun}`, text: 'Ran on' },
      { name: 'a link per task it made', selector: `#run-${SEED_IDS.triageRun} .ws-run-made a.ws-run-task`, count: 2 },
      { name: '"Looks handled: 1 task flagged"', selector: `#run-${SEED_IDS.triageRun}`, text: 'Looks handled: 1 task flagged' },
    ],
    covers: ['ct5.run-log-tasks', 'pm7.run-fallback', 'ct5.run-log-details'],
  },

  // ---------------------------------------------------------------- step 6 (menu-bar-checks.mjs)
  {
    id: 'T27', step: [6], title: 'Settings › Notifications: the Menu bar card', route: '#/settings/notifications',
    view: 'default', theme: 'light', width: 1440, scroll: '.ws-card:has(input[data-source])',
    checks: [
      { name: 'four switches', selector: 'input[data-source]', count: 4 },
      { name: 'all on', selector: 'input[data-source]:checked', count: 4 },
      { name: 'Needs fixing', selector: '.ws-mb-fixes .ws-mb-fix', min: 1 },
      { name: 'a Fix button', selector: '.ws-mb-fixes [data-fix]', min: 1 },
    ],
    covers: ['mb6.settings-card', 'mb6.fix-rows'],
  },
  {
    id: 'T28', step: [6], title: 'The menu bar: computed state, not a screenshot', route: null,
    view: null, theme: null, width: null, capture: false, action: { name: 'menuBar' },
    checks: [
      // The tour builds no tray (no icon in the user's menu bar), so "tray exists: false" is the
      // correct tour state; the count and the colour are the refresher's, applied and recounted.
      { name: 'tray exists: false (the tour builds no tray)', fact: 'tray', equals: false },
      { name: 'the applied view equals the recount', fact: 'appliedEqualsComputed', equals: true },
      { name: 'amber', fact: 'computed.amber', equals: true },
      { name: 'count > 0', fact: 'computed.count', min: 1 },
      { name: 'the menu’s row texts', fact: 'rowTexts.length', min: 1 },
    ],
    covers: ['mb6.tray-state', 'mb6.row-texts'],
  },

  // ---------------------------------------------------------------- step 7 (ai-routes-checks.mjs)
  {
    id: 'T29', step: [7], title: 'Settings › AI: routes, fallbacks and statuses', route: '#/settings/ai',
    view: 'default', theme: 'light', width: 1440, scroll: '[data-ai-route-row="triage"]',
    checks: [
      { name: 'the tab is labelled "AI"', selector: '.ws-settings-nav [data-tab="ai"]', exact: 'AI' },
      { name: 'group Replies', selector: 'th[scope=rowgroup]', text: 'Replies' },
      { name: 'group Summaries and notes', selector: 'th[scope=rowgroup]', text: 'Summaries and notes' },
      { name: 'group Automations', selector: 'th[scope=rowgroup]', text: 'Automations' },
      { name: 'a Fallback select per row', selector: '[data-ai-route-row] select[data-field="fallback"]', min: 3 },
      { name: 'chip Working', selector: '[data-ai-route-state="working"]', min: 1 },
      { name: 'chip Using fallback', selector: '[data-ai-route-row="triage"] [data-ai-route-state="fallback"]', count: 1 },
      { name: 'chip Not working', selector: '[data-ai-route-state="broken"]', min: 1 },
      { name: 'the Ollama card: Engine Ollama', selector: '[data-ai-profile="codemie:local-ollama"]', text: ['Engine', 'Ollama'] },
      { name: 'the Ollama card: Not running', selector: '[data-ai-profile="codemie:local-ollama"]', text: 'Not running' },
      { name: 'group Plugins', selector: 'th[scope=rowgroup]', text: 'Plugins' },
      { name: 'Digest’s own row (it agreed to Claude)', selector: '[data-ai-route-row="plugin:digest"]', count: 1, text: 'Digest' },
      { name: 'the CodeMie profile card’s Provider fact', selector: '[data-ai-profile="codemie:prod"]', text: 'Provider' },
      { name: '"Same as Default (…)" in a row’s Profile', selector: '[data-ai-route-row="mail_draft"] select[data-field="profile"] option', any: true, text: 'Same as Default (' },
    ],
    covers: ['pm7.ai-label', 'pm7.groups', 'pm7.fallback', 'pm7.status-chips', 'pm7.ollama', 'pm7.plugin-rows', 'pm7.provider-fact', 'pm7.same-as'],
  },
  {
    id: 'T30', step: [7], title: 'Settings › AI in Compact at 1000', route: '#/settings/ai',
    view: 'compact', theme: 'dark', width: 1000, scroll: '.ws-ai-routes',
    checks: [
      { name: 'the routes card', selector: '.ws-ai-routes' },
      { name: 'rows', selector: '[data-ai-route-row]', min: 3 },
      { name: 'two-line rows: the job above its selects', selector: '[data-ai-route-row="mail_draft"]', stacked: ['th.ws-ai-job', 'td.ws-ai-cell-profile'] },
    ],
    covers: ['pm7.narrow'],
  },

  // ---------------------------------------------------------------- plugin frames (plugins-checks.mjs)
  // Not in spec § 6: the seed's `hello` plugin draws its page in its sandboxed frame, so this
  // capture proves WebKit's snapshot composites plugin frames (Ruling 5; Task 5 review M5).
  {
    id: 'T31', step: [0], title: 'A plugin’s page in its frame', route: '#/p/hello/home',
    view: 'default', theme: 'dark', width: 1440, frame: 'iframe[data-plugin-frame="hello"]',
    action: { name: 'until', arg: 'iframe[data-plugin-frame="hello"][data-plugin-ready]' },
    checks: [
      { name: 'its frame told the window it is ready', selector: 'iframe[data-plugin-frame="hello"][data-plugin-ready]', count: 1 },
      { name: 'its frame lies over its slot (plugins-checks.mjs `framed`)', selector: 'iframe[data-plugin-frame="hello"]', over: '[data-plugin-slot="hello"]' },
      { name: 'its sidebar entry is current', selector: '.ws-plugin-nav [aria-current=page][data-plugin-id="hello"]', count: 1 },
    ],
    covers: ['m0.plugin-frame'],
  },
  ...MORE,
  ...VOICE_STOPS,
  ...ASK_STOPS,
  ...DEFAULT_STOPS,
  ...TEMPLATE_STOPS,
  ...RUN_WITH_STOPS,
  ...TODAY_INLINE_STOPS,
  REMOVING_TODOIST,
];
