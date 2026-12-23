// Settings. Microsoft 365 is one sign-in: every source syncs automatically.
import { escapeHtml as e } from './store.js';
import { icon, microsoftLogo, teamsGlyph, outlookGlyph } from './icons.js';
import { avatar, badge, button, card, checkbox, emptyState, field, select, settingRow, toggle, textArea, textInput, spinner } from './ui.js';
import { records, workflowsOn, syncShown, SYNC_EVERY, sourceCounts, chatCatalog, connectionState, tasksDueJob, retryable } from './selectors.js';
import { calendarCatalog } from './calendar-model.js';
import { formatDateTime, agoLabel } from './format.js';
import { aiPanel } from './settings-ai.js';
import { storageCard } from './settings-storage.js';
import { pluginsPage } from './settings-plugins.js';
import { layoutPanel } from './settings-layout.js';
import { voicePanel } from './settings-voice.js';
import { meetingsSettingsHeader, meetingsSettingsPanel, newMeetingsSettingsView, TAB_TEXT as MEETINGS_TAB_TEXT } from './view-settings-meetings.js';
import { ALT_CLICK, MOD_THEN_SHIFT, THIS_COMPUTER, MENU_BAR, OS_NAME, IS_WINDOWS } from './platform.js';
import { agentUpdates, agentsManaged, cliBusyText, cliFacts, decisionCount, failureText, newerApp, unsignedText } from './updates-model.js';
import { cliOldNotice } from './codemie/model.js';

export const SETTINGS_TABS = [
  ['Workspace', 'general', 'General', 'settings'],
  ['', 'ai', 'Claude', 'spark'],
  ['', 'microsoft', 'Microsoft 365', 'link'],
  ['', 'appearance', 'Appearance', 'palette'],
  ['', 'layout', 'Layout', 'layout'],
  ['', 'notifications', 'Notifications', 'bell'],
  ['', 'queues', 'Rules & schedules', 'sliders'],
  ['', 'replies', 'Replies', 'reply'],
  ['', 'privacy', 'Data & privacy', 'shield'],
  ['', 'plugins', 'Plugins', 'puzzle'],
  ['Meetings', 'meetings-transcripts', 'Transcripts & folders', 'transcript'],
  ['', 'meetings-templates', 'Note templates', 'note'],
  ['', 'meetings-rules', 'Automatic rules', 'automations'],
  ['', 'meetings-glossary', 'Glossary & tags', 'book'],
  ['', 'meetings-tasks', 'Tasks', 'tasks'],
  ['CodeMie', 'cm-overview', 'Overview', 'spark'],
  ['', 'cm-profiles', 'Profiles', 'user'],
  ['', 'cm-agents', 'Coding agents', 'terminal'],
  ['', 'cm-apps', 'Connected apps', 'plug'],
  ['', 'cm-health', 'Health', 'heart'],
  ['Application', 'activity', 'Activity', 'activity'],
  ['', 'updates', 'Updates & about', 'update'],
];
/** Settings › Meetings › Recording, after Transcripts & folders, only while a plugin turns meeting
 *  recording on (`featureOn`). */
export const RECORDING_TAB = ['meetings-recording', 'Recording', 'mic'];
/** The tabs by group, in order: [{name, items: [[id, text, icon]]}]. */
export const SETTINGS_GROUPS = SETTINGS_TABS.reduce((groups, [name, id, text, ico]) => {
  if (name) groups.push({ name, items: [] });
  groups.at(-1).items.push([id, text, ico]);
  return groups;
}, []);
/** The Settings menu's rail width, its limits and its default width, in px. */
export const SETTINGS_MENU = { rail: 58, min: 200, max: 400, def: 272 };

/** Tab ids from before the native CodeMie tabs (bookmarks, notifications, old hash links). */
export const LEGACY_TAB_REDIRECTS = { installation: 'cm-overview', tools: 'cm-agents', desktop: 'cm-apps', health: 'cm-health', usage: 'cm-overview' };

/** The tab a requested id resolves to: a current tab, a redirected old one, or General. */
export function settingsTabFor(tab) {
  const id = LEGACY_TAB_REDIRECTS[tab] || tab;
  return SETTINGS_TABS.some(([, t]) => t === id) || id === RECORDING_TAB[0] ? id : 'general';
}

const TAB_DESCRIPTIONS = {
  'cm-overview': 'Your CodeMie account, coding agents and connected apps at a glance.',
  'cm-profiles': 'Saved sign-ins, each with the project and model it uses.',
  'cm-agents': 'Install, update and remove the coding agents CodeMie runs for you.',
  'cm-apps': 'Let the apps you already use answer with CodeMie models.',
  'cm-health': 'Checks in plain language with a fix for each problem — and every command CodeMie ran.',
  general: 'Time zone, background behaviour, optional AI and where your data is kept.',
  ai: 'Choose which Claude drafts and summarizes for you, and what it costs.',
  microsoft: 'Your calendar, Outlook and Teams — connected with one sign-in.',
  appearance: 'Choose how CodeMie Connect looks on your desktop.',
  notifications: 'Desktop reminders, the meeting popup, critical alerts and quiet hours.',
  queues: 'Critical keywords and scheduled reminders.',
  replies: 'Which sources shape the voice of your drafted replies, and in what order.',
  privacy: 'What is stored on this device and how to remove it.',
  activity: 'Background work: synchronization, reminders and drafts.',
  updates: 'Version information and application updates.',
  ...MEETINGS_TAB_TEXT,
};

export function settings(s, ctx) {
  const { state, auth } = ctx;
  // Settings › Recording leaves with the plugin that turned recording on.
  const tab = state.settingsTab === RECORDING_TAB[0] && !s.features?.includes('recording') ? 'meetings-transcripts' : state.settingsTab;
  const panels = {
    general: () => generalPanel(s, state.storage),
    // A CodeMie profile's sign-in as Settings → CodeMie read it (one readiness per profile).
    ai: () => aiPanel(state.ai, { codemie: ctx.codemie?.signIn }),
    microsoft: () => microsoftPanel(s, auth),
    appearance: () => appearancePanel(s),
    layout: () => layoutPanel(s, ctx.layout),
    replies: () => voicePanel(ctx.voice),
    notifications: () => notificationsPanel(s),
    queues: () => queuesPanel(s),
    privacy: () => privacyPanel(s),
    activity: () => activityPanel(s),
    updates: () => updatesPanel(state, s, ctx),
  };
  // Settings → Plugins, a plugin's page there, or one of its own sections (drawn in its frame).
  const plugins = tab === 'plugins' && ctx.plugins
    ? pluginsPage(ctx.plugins.ui, ctx.plugins.path, { status: ctx.plugins.status, sections: ctx.plugins.sections })
    : null;
  // Settings → CodeMie: panels, dots and header actions come from codemie/controller.js.
  const codemie = ctx.codemie;
  // Settings → Meetings: panels and header from view-settings-meetings.js (the template editor
  // names its template and the way back instead).
  const meetingsTab = tab.startsWith('meetings-');
  const msView = meetingsTab ? state.meetingsSettings || newMeetingsSettingsView() : null;
  const ms = meetingsTab ? meetingsSettingsHeader(tab, s, msView) : null;
  const content = plugins ? plugins.content : tab.startsWith('cm-') ? (codemie?.panel(tab) ?? '')
    : meetingsTab ? meetingsSettingsPanel(tab, s, { v: msView, auth, now: ctx.now ?? Date.now(), knowledgeVaults: ctx.knowledgeVaults, recording: { status: state.recording?.status, plugin: ctx.recordingPlugin } }) : (panels[tab] || panels.general)();
  const label = plugins ? plugins.label : ms?.label || SETTINGS_TABS.find(([, id]) => id === tab)?.[2] || (tab === RECORDING_TAB[0] ? RECORDING_TAB[1] : 'Settings');
  const description = plugins ? plugins.description : ms ? ms.description : TAB_DESCRIPTIONS[tab];
  const path = ctx.plugins?.path;
  const sections = ctx.plugins?.sections || [];
  const subnav = id => (id === 'plugins' && sections.length
    ? `<div class="ws-settings-subnav" aria-label="Plugin sections">${sections.map(x => `<button type="button" data-action="plugin-section" data-plugin-id="${e(x.plugin)}" data-section="${e(x.id)}" ${tab === 'plugins' && path?.id === x.plugin && path?.section === x.id ? 'aria-current="page"' : ''}><span>${e(x.label)}</span>${x.badge ? `<small class="ws-count">${e(x.badge)}</small>` : ''}</button>`).join('')}</div>`
    : '');
  const microsoftDot = s.connection?.status && s.connection.status !== 'connected' && s.connection.status !== 'disconnected';
  // Updates: while an update item asks for something (a quiet "updated" note doesn't).
  const updatesDot = decisionCount(ctx.updates?.items || []) > 0;
  const dot = id => (id === 'microsoft' && microsoftDot) || (id === 'updates' && updatesDot) || !!codemie?.tabDots?.has(id);
  // Header actions are markup from the CodeMie views, escaped there.
  const actions = tab.startsWith('cm-') || tab === 'ai' ? codemie?.headerActions?.(tab) || '' : ms?.actions || '';
  // The menu: groups that fold, Find a setting, and the shrunk rail of icons (device preferences).
  const menu = { folded: [], collapsed: false, width: SETTINGS_MENU.def, query: '', ...ctx.menu };
  const rail = menu.collapsed;
  const q = rail ? '' : String(menu.query || '').trim().toLowerCase();
  const item = (id, text, ico) => `<button type="button" data-action="settings-tab" data-tab="${id}" ${tab === id && !(id === 'plugins' && path?.section) ? 'aria-current="page"' : ''} data-tip="${e(text)}">${icon(ico)}<span>${e(text)}</span>${dot(id) ? '<span class="ws-dot-alert" aria-label="Needs attention"></span>' : ''}</button>${subnav(id)}`;
  const menuGroup = g => {
    const hits = q ? g.items.filter(([, text]) => `${text} ${g.name}`.toLowerCase().includes(q)) : g.items;
    if (!hits.length) return '';
    // The page you are on stays in a folded group, and a dot says something hidden needs you.
    if (rail) return `<div class="ws-nav-rule" aria-hidden="true"></div>${hits.map(([id, text, ico]) => item(id, text, ico)).join('')}`;
    const folded = !q && menu.folded.includes(g.name);
    const shown = folded ? hits.filter(([id]) => id === tab) : hits;
    const alert = folded && hits.some(([id]) => id !== tab && dot(id));
    const gid = `ws-group-${g.name.toLowerCase()}`;
    return `<div class="ws-nav-section${folded ? ' ws-folded' : ''}"><button type="button" class="ws-nav-group" data-action="settings-group" data-group="${e(g.name)}" aria-expanded="${!folded}" aria-controls="${gid}" title="${folded ? 'Show' : 'Hide'} ${e(g.name)} · ${ALT_CLICK} keeps only this group open" ${q ? 'disabled' : ''}>${icon('chevron-down', 'ws-group-chev')}<span>${e(g.name)}</span>${folded ? `<small class="ws-count">${hits.length}</small>` : ''}${alert ? '<span class="ws-dot-alert" aria-label="Something here needs attention"></span>' : ''}</button><div class="ws-nav-items" id="${gid}">${shown.map(([id, text, ico]) => item(id, text, ico)).join('')}</div></div>`;
  };
  const anyOpen = SETTINGS_GROUPS.some(g => !menu.folded.includes(g.name));
  const foldTitle = anyOpen ? 'Fold all groups' : 'Unfold all groups';
  const shrinkTitle = `${rail ? 'Expand' : 'Shrink'} the Settings menu (${MOD_THEN_SHIFT}\\)`;
  const width = rail ? SETTINGS_MENU.rail : Math.min(SETTINGS_MENU.max, Math.max(SETTINGS_MENU.min, menu.width));
  const sized = rail || width !== SETTINGS_MENU.def ? ` style="--ws-settings-w:${width}px"` : '';
  const recordingOn = !!s.features?.includes('recording');
  const groups = recordingOn
    ? SETTINGS_GROUPS.map(g => (g.name === 'Meetings' ? { ...g, items: [g.items[0], RECORDING_TAB, ...g.items.slice(1)] } : g))
    : SETTINGS_GROUPS;
  const found = groups.map(menuGroup).join('');
  return `<div class="ws-settings-layout"${sized}>
    <aside class="ws-settings-sidebar${rail ? ' ws-settings-rail' : ''}">
      <div class="ws-settings-heading"><div class="ws-settings-heading-copy"><h1>Settings</h1><p>Preferences and connected services.</p></div>${rail ? '' : button('', { action: 'settings-groups-all', iconName: anyOpen ? 'collapse' : 'expand', variant: 'ghost', size: 'sm', title: foldTitle })}${button('', { action: 'settings-menu-toggle', iconName: rail ? 'sidebar-open' : 'sidebar-close', variant: 'ghost', size: 'sm', title: shrinkTitle, attrs: { 'aria-expanded': String(!rail), 'data-tip': rail ? 'Expand menu' : undefined } })}</div>
      ${rail ? '' : `<div class="ws-settings-find"><input class="ws-input" type="search" data-settings-find name="settings-find" placeholder="Find a setting" aria-label="Find a setting" autocomplete="off" spellcheck="false" value="${e(menu.query || '')}"></div>`}
      <nav class="ws-settings-nav" aria-label="Settings">${found || `<p class="ws-muted ws-hint">No setting matches “${e(menu.query)}”.</p>`}</nav>
    </aside>
    <div class="ws-settings-edge" role="separator" aria-orientation="vertical" tabindex="0" aria-label="Resize the Settings menu" aria-valuenow="${width}" aria-valuemin="${SETTINGS_MENU.rail}" aria-valuemax="${SETTINGS_MENU.max}" title="Drag to resize · drag far left to shrink to icons · double-click to reset"></div>
    <section class="ws-settings-content">
      <header class="ws-settings-header${actions ? ' ws-settings-header-actions' : ''}"><div>${ms?.back || ''}<h2${ms ? ' data-ms-title' : ''}>${e(label)}</h2>${description ? `<p>${e(description)}</p>` : ''}</div>${actions ? `<div class="ws-actions">${actions}</div>` : ''}</header>
      <div class="ws-settings-panels${plugins?.fill ? ' ws-settings-panels-fill' : ''}" data-plugin-clip>${content}</div>
    </section>
  </div>`;
}

// ---------------------------------------------------------------- General

function generalPanel(s, storage = {}) {
  const zones = typeof Intl.supportedValuesOf === 'function' ? Intl.supportedValuesOf('timeZone') : [s.settings.timeZone];
  return card({
    title: 'Workspace preferences', iconName: 'settings',
    body: `<form class="ws-inline-form" data-form="time-zone">
        ${field('Time zone', `${textInput({ name: 'timeZone', value: s.settings.timeZone, list: 'ws-zones', required: true, autocomplete: 'off', spellcheck: 'false' })}<datalist id="ws-zones">${zones.map(z => `<option value="${e(z)}">`).join('')}</datalist>`, 'Calendar, reminders and schedules use this zone.')}
        ${button('Save', { type: 'submit', variant: 'primary' })}
        ${button(`Use ${THIS_COMPUTER}’s zone`, { action: 'zone-detect', variant: 'ghost' })}
      </form>
      ${workingHoursForm(s.settings.workingHours)}
      ${settingRow({ title: `Keep running in the ${MENU_BAR}`, text: `Closing the window keeps Connect syncing and reminding. Quit from the ${MENU_BAR} stops it.`, control: toggle({ action: 'setting-toggle', checked: s.settings.background, attrs: { 'data-key': 'background', 'aria-label': `Keep running in the ${MENU_BAR}` } }) })}
      ${menuBarRows(s.settings.menuBar || {})}
      ${settingRow({ title: 'Launch at login', text: 'Start Connect when you sign in to your computer.', control: toggle({ action: 'setting-toggle', checked: s.settings.launchAtLogin, attrs: { 'data-key': 'launchAtLogin', 'aria-label': 'Launch at login' } }) })}
      ${settingRow({ title: 'AI reply drafts', text: 'Choose Claude Code or a CodeMie profile for drafts and summaries. Connect never sends without your review.', control: button('Claude settings', { action: 'settings-tab', iconName: 'spark', attrs: { 'data-tab': 'ai' } }) })}`,
  }) + workflowsCard(s) + storageCard(storage.info, storage);
}

/** Workflows are off until switched on here; off keeps the saved ones, paused. */
function workflowsCard(s) {
  const on = workflowsOn(s);
  const saved = records(s, 'automation').length;
  const kept = !on && saved ? ` ${saved === 1 ? 'Your saved workflow is' : `Your ${saved} saved workflows are`} kept, paused.` : '';
  return card({
    title: 'Workflows', iconName: 'automations', actions: badge('Preview', 'info'),
    body: settingRow({
      title: 'Turn on Workflows',
      text: `Work Connect does on a schedule or when something arrives: tracked client channels, reports, briefings and replies prepared for you. They are in Automations.${kept}`,
      control: toggle({ action: 'setting-toggle', checked: on, attrs: { 'data-key': 'workflows', 'aria-label': 'Turn on Workflows' } }),
    }),
  });
}

const WEEKDAYS = [[1, 'Mon'], [2, 'Tue'], [3, 'Wed'], [4, 'Thu'], [5, 'Fri'], [6, 'Sat'], [7, 'Sun']];

/** Working hours (days, start and end in the workspace time zone): response limits on tracked
 *  flows count in them, and Today's free time and free-slot proposals stay inside them. */
function workingHoursForm(hours = { days: [1, 2, 3, 4, 5], start: '09:00', end: '18:00' }) {
  return `<form class="ws-inline-form" data-form="working-hours">
        ${field('Working days', `<span class="ws-actions">${WEEKDAYS.map(([day, label]) => checkbox({ name: 'days', value: day, checked: hours.days.includes(day), label })).join('')}</span>`, 'Response limits count working time only; Today’s free time follows these hours.')}
        ${field('Working hours from', textInput({ type: 'time', name: 'start', value: hours.start, required: true }))}
        ${field('until', textInput({ type: 'time', name: 'end', value: hours.end, required: true }))}
        ${button('Save', { type: 'submit' })}
      </form>`;
}

/** The Working hours form as `settings_update`'s `workingHours`; native validates it. */
export const workingHoursFromForm = f => ({ days: f.getAll('days').map(Number), start: String(f.get('start') || ''), end: String(f.get('end') || '') });

/** The count beside the menu bar icon: whether it shows, and the sources it adds up. */
function menuBarRows(menuBar) {
  const show = `Show count in ${MENU_BAR}`;
  const inbox = 'Inbox: needs you';
  const tasks = 'Tasks due or overdue';
  return settingRow({ title: show, text: IS_WINDOWS ? `The number of items that need you, when you point at the Connect icon in the ${MENU_BAR}.` : `The number of items that need you, beside the Connect icon in the ${MENU_BAR}.`, control: toggle({ action: 'menu-bar-toggle', checked: menuBar.show !== false, attrs: { 'data-key': 'show', 'aria-label': show } }) })
    + settingRow({ title: inbox, text: 'Critical messages and replies the Inbox lists under Needs you.', control: toggle({ action: 'menu-bar-toggle', checked: !(menuBar.off || []).includes('inbox'), attrs: { 'data-key': 'source', 'data-source': 'inbox', 'aria-label': inbox } }) })
    + settingRow({ title: tasks, text: "Your provider's tasks due today or overdue.", control: toggle({ action: 'menu-bar-toggle', checked: !(menuBar.off || []).includes('tasks'), attrs: { 'data-key': 'source', 'data-source': 'tasks', 'aria-label': tasks } }) });
}

// ---------------------------------------------------------------- Microsoft 365

const WRITE_CAPS = [
  ['calendar_write', 'Create calendar events', 'Schedule events from Connect. You review every event before it is created.', 'calendar'],
  ['mail_send', 'Reply in Outlook', 'Send Outlook replies you wrote and reviewed in Connect.', 'mail'],
  ['chat_send', 'Reply in Teams', 'Reply in existing Teams chats after review.', 'chat'],
  ['channels', 'Read Teams channels', 'List joined Teams and channels and read watched channel threads (Team.ReadBasic.All, Channel.ReadBasic.All, ChannelMessage.Read.All).', 'users'],
  ['channel_send', 'Reply in Teams channels', 'Reply in Teams channel threads (Channel.ReadBasic.All, ChannelMessage.Send).', 'users'],
];

function microsoftPanel(s, auth) {
  const c = s.connection;
  const state = connectionState(s, auth);
  const pending = auth.authPending;
  const error = auth.authError ? `<p class="ws-inline-note ws-error">${icon('alert')}<span>${e(auth.authError)}</span></p>` : '';
  if (!c || c.status === 'disconnected') {
    return `<section class="ws-ms-hero">
        <span class="ws-ms-hero-logo">${microsoftLogo}</span>
        <h3>Connect Microsoft 365</h3>
        <p>One sign-in brings your calendars, Outlook and Teams chats into Today, Calendar and Inbox. Nothing to pick — everything stays in sync automatically.</p>
        ${pending
    ? `<div class="ws-pending-box">${spinner('Waiting for Microsoft sign-in')}<div><strong>Finish signing in in your browser</strong><span>A Microsoft sign-in page opened. Come back here when it says you're signed in.</span></div>${button('Cancel', { action: 'graph-cancel' })}</div>`
    : button('Sign in with Microsoft', { action: 'graph-connect', variant: 'primary', size: 'lg' })}
        ${error}
      </section>
      ${whatWeRead(s)}
      ${advancedRegistration(s)}`;
  }
  const counts = sourceCounts(s);
  const calendars = calendarCatalog(s);
  const chats = chatCatalog(s);
  const running = syncShown(s);
  const needsLogin = c.status !== 'connected';
  const subtitle = [c.jobTitle, c.department].filter(Boolean).join(' · ');
  const status = needsLogin ? badge('Sign in again', 'warning', 'alert') : running ? badge('Syncing', 'info', 'refresh') : badge('Connected', 'success', 'check');
  const account = `<section class="ws-account">
      ${avatar({ name: c.displayName, photo: c.photo, size: 64 })}
      <div class="ws-account-copy">
        <div class="ws-account-name"><strong>${e(c.displayName)}</strong>${status}</div>
        ${subtitle ? `<span>${e(subtitle)}</span>` : ''}
        <span class="ws-muted">${e(c.email)}${c.officeLocation ? ` · ${e(c.officeLocation)}` : ''}</span>
      </div>
      <div class="ws-account-actions">
        ${needsLogin
    ? (pending ? `${button('Waiting for browser…', { disabled: true, iconName: 'refresh' })}${button('Cancel', { action: 'graph-cancel', variant: 'ghost' })}` : button('Sign in again', { action: 'graph-connect', variant: 'primary', iconName: 'link' }))
    : button(running ? 'Syncing…' : 'Sync now', { action: 'sync', iconName: 'refresh', disabled: running })}
        ${button('Sign out', { action: 'graph-disconnect', variant: 'ghost', iconName: 'logout' })}
      </div>
    </section>
    ${error}
    ${c.syncError ? `<p class="ws-inline-note ws-warning">${icon('alert')}<span>${e(c.syncError)}</span></p>` : ''}`;
  const synced = card({
    title: 'Synced automatically', iconName: 'refresh',
    actions: `<span class="ws-muted ws-hint">${c.lastSync ? `Last sync ${e(agoLabel(c.lastSync, s.settings.timeZone))}` : running ? 'First sync in progress…' : 'Waiting for first sync'}</span>`,
    body: `<div class="ws-source-list">
      ${sourceRow(icon('calendar'), 'Calendar', calendars.length ? `${calendars.length} calendar${calendars.length === 1 ? '' : 's'} · ${counts.events} events` : 'Discovering calendars…', c.enabled.includes('calendar'))}
      ${sourceRow(outlookGlyph, 'Outlook', `Inbox and Sent · ${counts.mail} messages`, c.enabled.includes('mail'))}
      ${sourceRow(teamsGlyph, 'Teams', chats.length ? `${chats.length} recent chats · ${counts.chat} messages` : 'Discovering chats…', c.enabled.includes('chats'))}
    </div>
    ${settingRow({ title: 'Message history', text: 'How far back Outlook and Teams are read on first sync.', control: select([[1, '1 day'], [7, '7 days'], [30, '30 days'], [90, '90 days']], s.settings.syncDays, { 'data-action': 'sync-days', 'aria-label': 'Message history' }) })}
    ${settingRow({ title: 'Check for new mail and chats', text: 'In the background, without a Syncing badge. A hidden window checks at most every 5 minutes; calendars refresh every 5 minutes.', control: select(SYNC_EVERY, s.settings.syncEveryMin || 1, { 'data-action': 'sync-every', 'aria-label': 'Check for new mail and chats' }) })}`,
  });
  const permissions = card({
    title: 'Allow actions', iconName: 'shield',
    body: `<p class="ws-muted ws-hint">Connect reads only by default. Turn on an action and Microsoft asks you to approve it once. Every action is shown for review before anything is sent.</p>
      ${WRITE_CAPS.map(([cap, title, text, ico]) => settingRow({ iconName: ico, title, text, control: toggle({ action: 'graph-permission', checked: c.enabled.includes(cap), attrs: { 'data-cap': cap, 'aria-label': title, disabled: needsLogin || pending } }) })).join('')}`,
  });
  return account + synced + permissions + signatureCard(s) + advancedRegistration(s);
}

/** The signature native adds to the Outlook replies Connect sends (`mailSignature`, HTML). */
function signatureCard(s) {
  return card({
    title: 'Outlook signature', iconName: 'mail',
    body: `<form class="ws-inline-form" data-form="mail-signature">
        ${field('Outlook signature', textArea(s.settings.mailSignature || '', { name: 'mailSignature', rows: 6, maxlength: 20000, spellcheck: 'false', placeholder: '<div>Your name</div>' }), 'Paste your Outlook signature. Graph doesn’t add it to replies sent from Connect.')}
        ${button('Save', { type: 'submit', variant: 'primary' })}
      </form>`,
  });
}

function sourceRow(glyph, title, text, enabled) {
  return `<div class="ws-source-row"><span class="ws-source-glyph">${glyph}</span><div><strong>${e(title)}</strong><span>${e(text)}</span></div>${enabled ? badge('Read', 'success', 'check') : badge('Off', 'neutral')}</div>`;
}

function whatWeRead(s) {
  return card({
    title: 'What Connect reads', iconName: 'eye',
    body: `<div class="ws-source-list">
      ${sourceRow(icon('calendar'), 'Calendar', 'Every calendar you own or share, with Teams links', true)}
      ${sourceRow(outlookGlyph, 'Outlook', `Inbox and Sent, last ${s.settings.syncDays} days`, true)}
      ${sourceRow(teamsGlyph, 'Teams', 'Your recently active chats and mentions', true)}
    </div>
    <p class="ws-muted ws-hint">${icon('lock')} Sign-in uses the shared CodeMie Microsoft app with your own browser session. Tokens stay in Connect’s private files on this device and never reach the window or CodeMie servers.</p>`,
  });
}

function advancedRegistration(s) {
  return `<details class="ws-advanced"><summary>${icon('chevron-right')}Advanced: application registration</summary>
    <form class="ws-inline-form" data-form="registration">
      ${field('Public client ID', textInput({ name: 'clientId', value: s.settings.clientId, required: true, spellcheck: 'false' }))}
      ${field('Tenant', textInput({ name: 'tenant', value: s.settings.tenant, required: true, spellcheck: 'false' }), 'common, organizations, consumers or a tenant ID. Changing it requires signing in again.')}
      ${button('Save registration', { type: 'submit' })}
    </form>
  </details>`;
}

// ---------------------------------------------------------------- Appearance

function appearancePanel(s) {
  const choice = theme => `<button type="button" class="ws-theme-choice" data-action="theme" data-theme="${theme}" aria-pressed="${s.settings.theme === theme}">
    <span class="ws-theme-preview${theme === 'system' ? ' ws-theme-preview-system' : ''}">${theme === 'system' ? '<img src="workspace/assets/light-theme-card.svg" alt=""><img src="workspace/assets/dark-theme-card.svg" alt="">' : `<img src="workspace/assets/${theme}-theme-card.svg" alt="">`}</span>
    <span class="ws-theme-label"><span class="ws-radio-dot" aria-hidden="true"></span>${theme[0].toUpperCase() + theme.slice(1)}</span>
  </button>`;
  return card({ title: 'Theme', iconName: 'palette', body: `<div class="ws-theme-options">${['light', 'dark', 'system'].map(choice).join('')}</div><p class="ws-muted ws-hint">System follows your operating-system appearance.</p>` });
}

// ---------------------------------------------------------------- Notifications

/** When the meeting popup appears (src-tauri meeting_alert.rs `LEAD_MIN`), in minutes before. */
export const MEETING_POPUP_LEAD = [[0, 'When it starts (default)'], [1, '1 minute before'], [2, '2 minutes before'], [5, '5 minutes before'], [10, '10 minutes before'], [15, '15 minutes before']];

/** The meeting popup: on/off, when it appears and a sample. It is Connect's own window, so OS
 *  notification permission and Focus don't decide it. */
function meetingPopupCard(s) {
  const on = s.settings.meetingPopup === true;
  const lead = s.settings.meetingPopupMin ?? 0;
  const hint = s.settings.background ? '' : `<p class="ws-muted ws-hint">Closing Connect’s window quits it. Turn on Keep running in the ${MENU_BAR} in General to get the popup with the window closed.</p>`;
  return card({
    title: 'Meeting popup', iconName: 'video',
    actions: button('Preview', { action: 'meetings-settings-popup-preview', variant: 'ghost', iconName: 'eye' }),
    body: `${settingRow({ title: 'Show a popup when a meeting starts', text: `A small window over your other apps with Join and Close, for Teams meetings you haven’t declined. It shows while Connect runs, also in the ${MENU_BAR} with its window closed.`, control: toggle({ action: 'setting-toggle', checked: on, attrs: { 'data-key': 'meetingPopup', 'aria-label': 'Show a popup when a meeting starts' } }) })}
      ${settingRow({ title: 'Show it', text: 'How long before the meeting starts.', control: select(MEETING_POPUP_LEAD, lead, { 'data-action': 'meetings-settings-popup-lead', 'aria-label': 'When the meeting popup appears', disabled: !on }) })}
      ${hint}`,
  });
}

function notificationsPanel(s) {
  const permission = { granted: ['Allowed', 'success'], os_managed: [`Managed by ${OS_NAME}`, 'success'], denied: ['Blocked', 'error'], not_requested: ['Not requested', 'neutral'] }[s.settings.notificationPermission] || ['Unknown', 'neutral'];
  return card({
    title: 'Desktop notifications', iconName: 'bell',
    actions: badge(permission[0], permission[1]),
    body: `${settingRow({ title: 'System permission', text: `${OS_NAME} Focus and Do Not Disturb decide what appears on screen.`, control: `${button('Allow notifications', { action: 'notification-permission', variant: 'primary' })}${button('Send test', { action: 'notification-test', variant: 'ghost' })}` })}
      ${settingRow({ title: 'Desktop reminders', text: 'Meeting reminders and scheduled reminders. Each one is also kept in Activity.', control: toggle({ action: 'setting-toggle', checked: s.settings.notifications, attrs: { 'data-key': 'notifications', 'aria-label': 'Desktop reminders' } }) })}
      ${settingRow({ title: 'Repeat critical alerts once', text: 'One more reminder two minutes later unless you acknowledge it.', control: toggle({ action: 'setting-toggle', checked: s.settings.criticalRepeat, attrs: { 'data-key': 'criticalRepeat', 'aria-label': 'Repeat critical alerts' } }) })}
      ${settingRow({ title: 'Show message previews', text: 'Off keeps titles private on the lock screen.', control: toggle({ action: 'setting-toggle', checked: s.settings.notificationPreview, attrs: { 'data-key': 'notificationPreview', 'aria-label': 'Show message previews' } }) })}
      <form class="ws-inline-form" data-form="quiet-hours">
        ${field('Quiet hours from', textInput({ type: 'time', name: 'quietStart', value: s.settings.quietStart, required: true }))}
        ${field('until', textInput({ type: 'time', name: 'quietEnd', value: s.settings.quietEnd, required: true }))}
        ${button('Save', { type: 'submit' })}
      </form>
      <p class="ws-muted ws-hint">Critical alerts can bypass Connect’s quiet hours, never ${OS_NAME} Focus.</p>`,
  }) + meetingPopupCard(s);
}

// ---------------------------------------------------------------- Rules & schedules

function queuesPanel(s) {
  const zone = s.settings.timeZone;
  const rules = records(s, 'rule');
  const schedules = records(s, 'schedule');
  return card({
    title: 'Critical rules', iconName: 'alert',
    actions: button('Add rule', { action: 'rule-new', iconName: 'plus' }),
    body: `<p class="ws-muted ws-hint">Messages matching a rule land in Critical and can alert you. Automated senders are always excluded.</p>
      ${rules.length ? `<div class="ws-rows">${rules.map(r => `<div class="ws-row">${badge('Critical', 'error')}<div class="ws-row-main"><strong>“${e(r.data.keyword)}”</strong><span>${e(r.data.sender || 'From anyone')}</span></div>${button('', { action: 'local-delete', iconName: 'trash', variant: 'ghost', title: 'Remove rule', attrs: { 'data-kind': 'rule', 'data-id': r.id } })}</div>`).join('')}</div>` : emptyState({ iconName: 'alert', title: 'No critical rules', text: 'Add a keyword such as “production down” or a sender to watch.' })}`,
  }) + card({
    title: 'Schedules', iconName: 'clock',
    actions: button('Add schedule', { action: 'schedule-new', iconName: 'plus' }),
    body: schedules.length ? `<div class="ws-rows">${schedules.map(r => `<div class="ws-row"><span class="ws-row-icon">${icon('bell')}</span><div class="ws-row-main"><strong>${e(r.data.label || r.data.kind)}</strong><span>${e(r.data.time)} · ${r.data.weekdays ? 'Weekdays' : 'Every day'} · next ${e(formatDateTime(r.data.nextAt, zone))}</span></div>${button('', { action: 'schedule-delete', iconName: 'trash', variant: 'ghost', title: 'Remove schedule', attrs: { 'data-id': r.id } })}</div>`).join('')}</div>`
      : emptyState({ iconName: 'clock', title: 'No schedules', text: 'Schedule a daily reminder, for example to plan your day at 09:00.' }),
  }) + meaningUseCard(s);
}

/** Workflows' "Match by meaning": this hour's checks of the fixed cap, read-only (native leaves
 *  `meaningUse` out when none were made this hour). */
function meaningUseCard(s) {
  const used = Number(s.meaningUse?.used) || 0;
  const cap = Number(s.meaningUse?.cap) || 100;
  return card({
    title: 'Match by meaning', iconName: 'spark',
    body: `<p class="ws-muted ws-hint">Workflows that match by meaning check each message once with the cheapest Claude model. When the hour’s checks run out, the rest wait for the next hour.</p>
      ${settingRow({ title: `${used} of ${cap} meaning checks used this hour`, text: 'The hourly limit is fixed.', control: '' })}`,
  });
}

// ---------------------------------------------------------------- Privacy

function privacyPanel(s) {
  return card({
    title: 'Your data stays on this device', iconName: 'shield',
    body: `<p class="ws-muted ws-hint">Workspace data lives in Connect’s own database. Microsoft sign-in is ${IS_WINDOWS ? 'encrypted for your Windows account' : 'stored in Connect’s private files (macOS) or encrypted for your Windows account'}. CodeMie profiles and other apps are separate.</p>
      ${settingRow({ title: 'Export local data', text: 'Notes, drafts and commitments as JSON. Microsoft content and credentials are excluded.', control: button('Export', { action: 'export', iconName: 'download' }) })}
      ${settingRow({ title: 'Remove Microsoft data', text: 'Sign out and delete synchronized messages and events. Your own notes stay.', control: button('Sign out…', { action: 'graph-disconnect', variant: 'danger', disabled: !s.connection || s.connection.status === 'disconnected' }) })}`,
  });
}

// ---------------------------------------------------------------- Activity

const JOB_LABEL = {
  sync: 'Microsoft sync', reminder: 'Reminder', notification: 'Critical alert', ai_draft: 'AI reply draft', calendar_window: 'Calendar period', automation_run: 'Automation run',
  transcript_check: 'Transcript check', transcript_download: 'Transcript save', meeting_notes: 'Meeting notes',
  meaning_judge: 'Meaning check',
};
/** What a job is called in Activity. */
export const jobLabel = job => (tasksDueJob(job) ? 'Tasks due today' : JOB_LABEL[job.kind] || job.kind);
const JOB_TONE = { succeeded: 'success', failed: 'error', blocked: 'warning', cancelled: 'neutral', queued: 'info', running: 'info' };

function activityPanel(s) {
  const zone = s.settings.timeZone;
  const jobs = s.jobs.slice(0, 80);
  return card({
    title: 'Background work', iconName: 'activity',
    body: jobs.length ? `<div class="ws-rows">${jobs.map(j => `<div class="ws-row">${badge(j.state, JOB_TONE[j.state] || 'neutral')}<div class="ws-row-main"><strong>${e(jobLabel(j))}</strong><span>${e(j.result || `Scheduled ${formatDateTime(j.dueAt, zone)}`)}</span></div><time class="ws-muted">${e(formatDateTime(j.dueAt, zone))}</time>${['queued', 'running'].includes(j.state) ? button('Cancel', { action: 'job-cancel', variant: 'ghost', attrs: { 'data-id': j.id } }) : ['failed', 'blocked'].includes(j.state) && retryable(j) ? button('Retry', { action: 'job-retry', attrs: { 'data-id': j.id } }) : ''}</div>`).join('')}</div>`
      : emptyState({ iconName: 'activity', title: 'No background work yet', text: 'Sync, reminders and drafts are recorded here.' }),
  });
}

// ---------------------------------------------------------------- Updates

/**
 * Settings → Updates, one place for all updates (spec §6.4): Connect, the CodeMie CLI and the coding
 * agents, with when each was last checked. `ctx.updates.cm` is the CodeMie state.
 */
function updatesPanel(state, s, ctx) {
  const u = state.updates || {};
  const cm = ctx.updates?.cm;
  const zone = s.settings.timeZone;
  const now = ctx.now ?? Date.now();
  const checked = at => (Number.isFinite(at) ? ` · Checked ${agoLabel(at, zone, now)}` : '');
  // CodeMie Connect: how the install or a check goes, why the last check failed, or the versions.
  const app = u.app || {};
  const latest = newerApp(u);
  // A copy no team signed (a dev build) can't update itself: it says so instead of offering Install.
  const unsigned = !!latest && u.installable === false;
  const checking = !!(u.checking || state.updatesChecking);
  const status = state.updateStatus || (checking ? 'Checking…' : failureText(u, now)
    || (latest ? `${latest} is available` : `${app.current || state.appVersion || '…'}${checked(app.checkedAt)}`));
  // The notes of the release the last check read: the offered one before it is installed, the one
  // that runs after (the sheet names the version).
  const notes = !!app.latest && typeof app.notes === 'string' && !!app.notes.trim();
  const connect = settingRow({
    title: 'CodeMie Connect', text: [status, unsigned && unsignedText(latest)].filter(Boolean).join(' · '),
    control: `${button('Check now', { action: 'update-check', disabled: state.updateBusy || checking })}${latest && !unsigned ? button(`Install ${latest}`, { action: 'update-install', variant: 'primary', disabled: state.updateBusy }) : ''}${notes ? button("What's new", { action: 'update-whats-new', variant: 'ghost' }) : ''}`,
  });
  // The CodeMie CLI: Connect's own copy, which it keeps up to date, or the person's npm copy.
  const f = cliFacts(u, cm);
  // A newer version installed beside the one in use, until Connect can switch to it (Windows).
  // Only Connect's own copy switches: the person's npm copy never waits for one.
  const waiting = u.cli?.waiting && !f.own ? ` · ${u.cli.waiting}` : '';
  const cliText = cliBusyText(cm, f) || (!f.version ? 'Not read yet'
    : f.shadowed?.message || `${f.version}, ${f.own ? `your npm copy${f.newer ? ` · ${f.latest} is available` : ''}` : 'kept up to date by Connect'}${f.below ? ` · ${cliOldNotice(f.version).short}` : ''}${checked(f.checkedAt)}${waiting}`);
  const cliRow = settingRow({
    title: 'CodeMie CLI', text: cliText,
    control: f.shadowed ? button('Check again', { action: 'cm-cli-check', disabled: !!cm?.busy?.cli })
      : f.newer || f.below ? button('Update', { action: 'cm-cli-update', variant: 'primary', disabled: !!cm?.busy?.cli }) : '',
  });
  // Coding agents: the updates Settings → CodeMie → Coding agents offers, once it can (a profile).
  const n = agentUpdates(cm).length;
  const managed = agentsManaged(cm);
  const agentsText = !managed ? 'Sign in to CodeMie to manage them' : cm?.agents === undefined ? 'Not read yet' : cm.agents === null ? "Couldn't read the coding agents"
    : `${n ? `${n} update${n === 1 ? '' : 's'}` : 'All up to date'}${checked(cm.readAt?.agents)}`;
  const agents = settingRow({
    title: 'Coding agents', text: agentsText,
    control: !managed ? button('Sign in', { action: 'cm-setup-open' }) : n ? button('Review', { action: 'settings-tab', attrs: { 'data-tab': 'cm-agents' } }) : '',
  });
  return card({
    title: 'CodeMie Connect', iconName: 'spark',
    body: `<p>Your personal workspace for Today, Calendar and Inbox — plus CodeMie AI tools.</p>
      <p class="ws-mono ws-muted">Version ${e(state.appVersion || '…')} · EPAM AI/Run CodeMie</p>`,
  }) + card({
    title: 'Updates', iconName: 'update',
    body: `<p class="ws-muted ws-hint">Connect checks for updates every 6 hours.</p>${connect}${cliRow}${agents}`,
  });
}
