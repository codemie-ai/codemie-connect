// The differences from the original app the Default view may keep, for parity-checks.mjs.
//
// Each one needs a `reason` that quotes its line of § 9 in
// docs/superpowers/specs/2026-11-30-default-view-parity-design.md. `drop` leaves out only the rows
// § 9 allows, on the named screens and on either side ('base' is the original, 'now' this run).
// `boxes` is for a dropped row that moves others: where it was dropped, the rows the function
// picks (every row for `false`) are compared by their left edge and width only. The other rows
// keep their whole box. `paired: true` is for a rename: each record must have as many rows that
// `drop` matches on one side as on the other, so what was renamed can't go missing.
//
// Nothing a later fix restores belongs here: until then, that screen's failure is right.

const NEW_SETTINGS = '§ 9: “new Settings pages, cards and switches”';
const AUTOMATIONS = '§ 9: “the Automations page, its editor and Today\'s automations card, which keep this branch\'s version in both views, including Morning briefing in place of Morning brief (the user\'s ruling)”';

// The user's ruling: the meetings list's search field is always shown and the 🔍 button that opened it
// goes. Reported and added to § 9's list, as § 9 asks.
const MEETINGS_SEARCH = '§ 9: “Nothing else on an existing screen may differ.”';

// "Run with" where a job starts (docs/superpowers/specs/2026-12-03-run-with-picker-design.md, approved
// by the user's delegation: "Compact and Default use the same control"): the Make notes form's side
// column gains the closed control and its status chip. Reported and added to § 9's list, as § 9 asks.
const RUN_WITH = '§ 9: “Nothing else on an existing screen may differ.”';
/** This run's "Run with" button, and its status chip only: a status word in the row right after
 *  that button (rows are compared in page order), so the same word anywhere else is not dropped. */
const RUN_WITH_STATUS = ['Working', 'Using fallback', 'Not working', 'Choose a profile'];
function runWithRows() {
  let afterToggle = false;
  return (row, side) => {
    if (side !== 'now') return false;
    const hit = row.action === 'run-with-toggle' || (afterToggle && !row.name && RUN_WITH_STATUS.includes(row.text));
    afterToggle = row.action === 'run-with-toggle';
    return hit;
  };
}

const SETTINGS = ['general', 'ai', 'microsoft', 'appearance', 'layout', 'notifications', 'queues', 'privacy', 'plugins',
  'meetings-transcripts', 'meetings-templates', 'meetings-rules', 'meetings-glossary', 'meetings-tasks',
  'cm-overview', 'cm-profiles', 'cm-agents', 'cm-apps', 'cm-health', 'activity', 'updates'].map(tab => `settings-${tab}`);
const AI_PAGE = `${NEW_SETTINGS}; § 2: “The Ask row in Settings › AI stays”`;
const PAGES = ['Today', 'Inbox', 'Calendar', 'Meetings', 'Tasks', 'Automations', 'Analytics'];

/** The pin item of a template's menu, with its line saying which view uses it. */
const PIN_ITEM = 'Pin as a summary tab Used in Compact view.';

/** Drops this run's rows that one of `tests` matches; the original's rows always count. */
const added = (...tests) => (row, side) => side === 'now' && tests.some(test => test(row));
const named = (...names) => row => names.includes(row.name);
const says = (...texts) => row => !row.name && texts.includes(row.text);
const does = action => row => row.action === action;
/** Picks the rows one of `tests` matches. */
const any = (...tests) => row => tests.some(test => test(row));

/** The Settings menu's items under Your voice, as `name|action`: a page's own links to these tabs
 *  have other names. */
const BELOW_VOICE = [
  ...Object.entries({
    'Rules & schedules': 'queues', 'Data & privacy': 'privacy', Plugins: 'plugins',
    'Transcripts & folders': 'meetings-transcripts', 'Note templates': 'meetings-templates', 'Automatic rules': 'meetings-rules',
    'Glossary & tags': 'meetings-glossary', Tasks: 'meetings-tasks',
    Overview: 'cm-overview', Profiles: 'cm-profiles', 'Coding agents': 'cm-agents', 'Connected apps': 'cm-apps', Health: 'cm-health',
    Activity: 'activity', 'Updates & about': 'updates',
  }).map(([name, tab]) => `${name}|settings-tab ${tab}`),
  ...['Meetings', 'CodeMie', 'Application'].map(group => `${group} · Hide ${group} · ⌥-click keeps only this group open|settings-group`),
];

/** @type {Array<{ id: string, reason: string, screens: string[], drop?: (row: object, side: 'base'|'now') => boolean, boxes?: false | ((row: object) => boolean), paired?: true }>} */
export const ALLOWED = [
  {
    id: 'settings-voice-page', // Your voice, in the Settings menu
    reason: NEW_SETTINGS,
    screens: SETTINGS,
    drop: added(does('settings-tab voice')),
    // The items under it, and the menu itself, which grows by one item.
    boxes: row => BELOW_VOICE.includes(`${row.name}|${row.action}`) || (row.tag === 'nav' && row.name === 'Settings'),
  },
  {
    id: 'meetings-search-field', // the list's header: the search field is always drawn, in place of the 🔍 button
    reason: MEETINGS_SEARCH,
    screens: ['meeting-notes', 'meeting-transcript', 'meeting-tasks', 'meeting-files', 'meeting-no-notes', 'meeting-upcoming'],
    drop: (row, side) => row.action === 'meeting-search-open' || (side === 'now' && row.name === 'Search meetings'),
    // The header grows by the field and what is under it moves down: the Needs you card and the day headings.
    boxes: any(
      row => row.tag === 'header' && row.name === 'Meetings',
      row => row.tag === 'section' && row.name === 'Needs you',
      does('meeting-needs-fold'), does('meeting-make-all'), does('meeting-day-fold'), does('meeting-select'),
    ),
  },
  {
    id: 'make-notes-run-with', // the Make notes form's "Run with" control, closed: its button and status chip
    reason: RUN_WITH,
    screens: ['meeting-no-notes'],
    drop: runWithRows(),
    // The side column grows by it: the form, its template list beside it, and the footer with Make notes move down or grow.
    boxes: any(
      row => row.tag === 'form' && row.action === 'meeting-notes',
      row => row.tag === 'fieldset' && row.name.startsWith('Meeting notes'),
      row => row.tag === 'footer' && !row.name,
      row => row.tag === 'button' && row.name === 'Make notes' && !row.action,
    ),
  },
  {
    id: 'settings-ai-page', // Settings › AI
    reason: AI_PAGE,
    screens: ['settings-ai'],
    drop: () => true,
  },
  {
    id: 'settings-ai-menu-name', // its name in the Settings menu
    reason: AI_PAGE,
    screens: SETTINGS,
    drop: (row, side) => row.action === 'settings-tab ai' && row.name === (side === 'base' ? 'Claude' : 'AI'),
    paired: true,
  },
  {
    id: 'settings-ai-link-name', // its name on General's button
    reason: AI_PAGE,
    screens: ['settings-general'],
    drop: (row, side) => row.action === 'settings-tab ai' && row.name === (side === 'base' ? 'Claude settings' : 'AI settings'),
    paired: true,
  },
  {
    id: 'meeting-ai-link-name', // its name in the Make notes card's line about where the transcript goes
    reason: AI_PAGE,
    screens: ['meeting-no-notes'],
    drop: (row, side) => row.action === 'ai-open-settings' && row.name === (side === 'base' ? 'Settings › Claude' : 'Settings › AI'),
    paired: true,
  },
  {
    id: 'view-card', // Appearance › View
    reason: NEW_SETTINGS,
    screens: ['settings-appearance'],
    drop: added(named('View'), says('View', 'Compact uses smaller text and opens messages in place.'), does('view-set')),
  },
  {
    id: 'menu-pages-card', // Layout › Menu: a switch for each page
    reason: NEW_SETTINGS,
    screens: ['settings-layout'],
    drop: added(
      row => row.tag === 'div' && PAGES.includes(row.name), // the Settings menu has a Tasks button of its own
      named('Menu', ...PAGES.map(page => `Show ${page} in the menu`)),
      says('Menu', 'Hidden pages leave the menu. Links and notifications still open them.'),
    ),
    // The two cards under it.
    boxes: any(
      says('Side menus', 'Keyboard'),
      named('Side menus', 'Keyboard', 'Collapse the main menu', 'Shrink the Settings menu to icons',
        'Collapse the main menu Shows icons only, with a dot where a count was.',
        'Settings menu groups Click a group name in the Settings menu to fold it. A folded group shows how many items it holds, keeps the page you are on and shows a dot when something inside needs you.',
        'Shrink the Settings menu to icons Drag its edge to resize it, or double-click the edge to reset its width.',
        'Collapse or expand the main menu ⌘\\', 'Shrink or expand the Settings menu ⌘⇧\\',
        'Undo or redo a change to Today while customizing ⌘Z · ⇧⌘Z', 'Move a focused widget or section header Arrow keys',
        'Resize it Shift + arrow keys', 'Keep only that group open ⌥-click a Settings group'),
    ),
  },
  {
    id: 'menu-ask-capture-rows', // Layout › Menu: the switches for Ask and quick capture, both off by default
    reason: NEW_SETTINGS,
    screens: ['settings-layout'],
    // Only these two rows. They sit in the Menu card, which is new as a whole, so the rows below it
    // are already compared by `menu-pages-card`'s left edge and width.
    drop: added(named('Ask in the menu', 'Ask in the menu Also turns on ⌘K and the Ask page.', 'Quick capture', 'Quick capture Add a task or a note with ⌘N.')),
  },
  {
    id: 'menu-bar-card', // Notifications › Menu bar
    reason: NEW_SETTINGS,
    screens: ['settings-notifications'],
    drop: added(
      named('Menu bar',
        'Messages that need a reply', 'Messages that need a reply Needs reply and unacknowledged critical messages, as Inbox counts them.',
        'Tasks due today or late', 'Tasks due today or late Your open tasks in Connect.',
        'Meetings with new notes', 'Meetings with new notes Notes made since you last opened the meeting.',
        'Automation results', 'Automation results Results since you last looked at Today or Automations.'),
      says('Menu bar', 'The number beside CodeMie Connect in the menu bar. Choose what it counts.',
        'Nothing is counted. The icon stays plain.',
        'Amber means something needs fixing, such as a sign-in or a plugin token. It shows only while at least one of these is on.'),
    ),
  },
  {
    id: 'task-home-card', // Tasks › Where your tasks live
    reason: NEW_SETTINGS,
    screens: ['settings-meetings-tasks'],
    drop: added(named('Where your tasks live', 'Connect: kept on this Mac', 'Connect: kept on this Mac Nothing leaves this Mac.'), says('Where your tasks live')),
    // The two cards under it.
    boxes: any(
      says('Tasks from notes', 'Board'),
      named('Tasks from notes', 'Board', 'Review before they reach the board', 'Only assign to people in the meeting',
        'Due dates only when someone said one', 'Archive done tasks after', 'Remind me about tasks due today',
        'Review before they reach the board New tasks wait in “To review” so you can fix an owner or a date first. Turn off to send them straight to “To do”.',
        'Only assign to people in the meeting If the transcript names someone who wasn’t there, the task stays unassigned.',
        'Due dates only when someone said one “By Friday” becomes a date; a vague “soon” stays empty instead of a guess.',
        'Archive done tasks after They move to the Archive on the Tasks page and stay in the meeting’s tasks.json.',
        'Remind me about tasks due today A desktop notification at 09:00 with what you owe today.',
        ...['To review', 'To do', 'In progress', 'Waiting', 'Done'].map(column => `Name of the ${column} column`)),
    ),
  },
  {
    id: 'open-meeting-card', // Note templates › When you open a meeting
    reason: NEW_SETTINGS,
    screens: ['settings-meetings-templates'],
    drop: added(
      named('When you open a meeting', 'Open a meeting on', 'Open a meeting on Which pane a meeting’s own page opens on.', 'Show action items beside the summary', 'Pin a summary'),
      says('When you open a meeting', 'Summary tabs', 'The first one that has a summary opens. With none pinned, a meeting shows its own documents.'),
      does('meetings-settings-open-on'),
      row => row.action === 'meetings-settings-pin' && row.name !== PIN_ITEM,
      // The card's line saying which view uses it.
      row => row.tag === 'p' && !row.name && row.text === 'Used in Compact view.',
    ),
    // The default template and the template cards under it; only those cards have a footer.
    boxes: any(
      says('Built-in'),
      named('Default template', 'Default template Used when you haven’t picked one for a meeting and no rule matches.',
        ...['Meeting notes', 'Short summary', 'Formal summary'].flatMap(name => [name, `More for ${name}`])),
      does('meetings-settings-tpl-edit'),
      row => row.tag === 'footer' && !row.name,
    ),
  },
  {
    id: 'template-pins', // Note templates: the pin switch in a template's menu
    reason: NEW_SETTINGS,
    screens: ['settings-meetings-templates'],
    drop: added(row => row.action === 'meetings-settings-pin' && row.name === PIN_ITEM),
  },
  {
    id: 'today-automation-tasks', // Today's automations card: the tasks a run made
    reason: AUTOMATIONS,
    screens: ['today', 'today-customize'],
    drop: added(row => row.tag === 'a' && row.name === 'Made 1 task in Connect ›'),
    // The run that made the task, which grows by the link's line, and what is under it in the card.
    // Only this card's runs have a header without a name (the topbar's, at the top edge, aside) or a footer.
    boxes: any(
      says('Reply drafted for Ann'),
      named('Latest run failed 5 min ago:', 'Reply drafted for Ann', 'Check the Q3 numbers before sending', 'Q3 budget · Open in the Inbox'),
      row => row.action === 'automation-open-run' && row.name === 'Open run',
      row => !row.name && (row.tag === 'footer' || (row.tag === 'header' && row.box?.[1] > 0)),
    ),
  },
  {
    id: 'automations-empty-text', // Morning briefing in place of Morning brief
    reason: AUTOMATIONS,
    screens: ['automations-empty'],
    drop: (row, side) => row.text === `Start from a template such as Morning ${side === 'base' ? 'brief' : 'briefing'}, or build your own. Each run reads only what you tick and never sends anything.`,
    paired: true,
  },
  {
    id: 'automations-templates-and-editor', // the one template list, and the editor with its new choices
    reason: AUTOMATIONS,
    screens: ['automations-gallery', 'automations-editor'],
    drop: () => true,
  },
];
