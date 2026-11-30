// The differences from the original app the Default view may keep, for parity-checks.mjs.
//
// Each one needs a `reason` that quotes its line of § 9 in
// docs/superpowers/specs/2026-11-30-default-view-parity-design.md. `drop` leaves out only the rows
// § 9 allows, on the named screens and on either side ('base' is the original, 'now' this run).
// `boxes: false` is for a row that moves the others: where it was dropped, boxes are compared by
// their left edge and width only.
//
// Nothing a later fix restores belongs here: until then, that screen's failure is right.

const NEW_SETTINGS = '§ 9: “new Settings pages, cards and switches”';
const AUTOMATIONS = '§ 9: “the Automations page, its editor and Today\'s automations card, which keep this branch\'s version in both views, including Morning briefing in place of Morning brief (the user\'s ruling)”';

const PAGES = ['Today', 'Inbox', 'Calendar', 'Meetings', 'Tasks', 'Automations', 'Analytics'];

/** Drops this run's rows that one of `tests` matches; the original's rows always count. */
const added = (...tests) => (row, side) => side === 'now' && tests.some(test => test(row));
const named = (...names) => row => names.includes(row.name);
const says = (...texts) => row => !row.name && texts.includes(row.text);
const does = action => row => row.action === action;

/** @type {Array<{ id: string, reason: string, screens: string[], drop?: (row: object, side: 'base'|'now') => boolean, boxes?: false }>} */
export const ALLOWED = [
  {
    id: 'settings-voice-page', // Your voice, in the Settings menu
    reason: NEW_SETTINGS,
    screens: ['general', 'ai', 'microsoft', 'appearance', 'layout', 'notifications', 'queues', 'privacy', 'plugins',
      'meetings-transcripts', 'meetings-templates', 'meetings-rules', 'meetings-glossary', 'meetings-tasks',
      'cm-overview', 'cm-profiles', 'cm-agents', 'cm-apps', 'cm-health', 'activity', 'updates'].map(tab => `settings-${tab}`),
    drop: added(does('settings-tab voice')),
    boxes: false,
  },
  {
    id: 'view-card', // Appearance › View
    reason: NEW_SETTINGS,
    screens: ['settings-appearance'],
    drop: added(named('View'), says('View', 'Compact uses smaller text and opens messages in place.'), does('view-set')),
    boxes: false,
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
    boxes: false,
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
        'Nothing is counted. The icon still turns amber when something needs fixing.',
        'Amber means something needs fixing, such as a sign-in or a plugin token. It can\'t be turned off.'),
    ),
    boxes: false,
  },
  {
    id: 'task-home-card', // Tasks › Where your tasks live
    reason: NEW_SETTINGS,
    screens: ['settings-meetings-tasks'],
    drop: added(named('Where your tasks live', 'Connect: kept on this Mac', 'Connect: kept on this Mac Nothing leaves this Mac.'), says('Where your tasks live')),
    boxes: false,
  },
  {
    id: 'open-meeting-card', // Note templates › When you open a meeting
    reason: NEW_SETTINGS,
    screens: ['settings-meetings-templates'],
    drop: added(
      named('When you open a meeting', 'Open a meeting on', 'Open a meeting on Which pane a meeting’s own page opens on.', 'Show action items beside the summary', 'Pin a summary'),
      says('When you open a meeting', 'Summary tabs', 'The first one that has a summary opens. With none pinned, a meeting shows its own documents.'),
      does('meetings-settings-open-on'),
      row => row.action === 'meetings-settings-pin' && row.name !== 'Pin as a summary tab',
    ),
    boxes: false,
  },
  {
    id: 'template-pins', // Note templates: the pin switch in a template's menu
    reason: NEW_SETTINGS,
    screens: ['settings-meetings-templates'],
    drop: added(row => row.action === 'meetings-settings-pin' && row.name === 'Pin as a summary tab'),
  },
  {
    id: 'today-automation-tasks', // Today's automations card: the tasks a run made
    reason: AUTOMATIONS,
    screens: ['today', 'today-customize'],
    drop: added(row => row.tag === 'a' && row.name === 'Made 1 task in Connect ›'),
    boxes: false,
  },
  {
    id: 'automations-empty-text', // Morning briefing in place of Morning brief
    reason: AUTOMATIONS,
    screens: ['automations-empty'],
    drop: (row, side) => row.text === `Start from a template such as Morning ${side === 'base' ? 'brief' : 'briefing'}, or build your own. Each run reads only what you tick and never sends anything.`,
  },
  {
    id: 'automations-templates-and-editor', // the one template list, and the editor with its new choices
    reason: AUTOMATIONS,
    screens: ['automations-gallery', 'automations-editor'],
    drop: () => true,
  },
];
