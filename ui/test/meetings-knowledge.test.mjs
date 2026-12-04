// Native Meetings ↔ Knowledge (`obsidian` 1.3.0) integration tests:
// 1. Inline "Add notes & verbatim transcript to Knowledge when ready" card in Make notes (tab + modal)
// 2. Interactive Knowledge header pill & popover (Saved, Will sync, Add to Knowledge, Send to Knowledge…)
// 3. Settings › Meetings Knowledge sync defaults & Automatic rules per-rule Knowledge vault routing
// 4. Graceful degradation when Knowledge has 0 vaults + strict HTML escaping of plugin/vault strings.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createMeetingsController } from '../workspace/meetings-controller.js';
import { createMeetingsSettingsController, newMeetingsSettingsView } from '../workspace/meetings-settings-controller.js';
import { newMeetingsView, resolveKnowledgeTarget } from '../workspace/meetings-model.js';
import { makeNotesBody, MEETINGS_DOCK } from '../workspace/view-meetings.js';
import { meetings } from '../workspace/view-meeting-sections.js';
import { meetingsSettingsPanel } from '../workspace/view-settings-meetings.js';
import { normalizeDock, visibleTabs, activateTab, setCollapsed } from '../workspace/dock-model.js';
import { newTasksView } from '../workspace/tasks-model.js';
import { buildSnapshot, withMeetings, meetingFolders } from './fixtures/workspace-fixture.mjs';

const NOW = Date.UTC(2026, 10, 18, 15, 20);
const snapshot = () => withMeetings(buildSnapshot(NOW, { photo: false, zone: 'UTC' }), NOW);
const FOLDERS = meetingFolders(NOW);
const reads = id => ({
  transcript: FOLDERS[id] ? { segments: FOLDERS[id].segments } : undefined,
  docs: Object.fromEntries(Object.entries(FOLDERS[id]?.docs || {}).map(([doc, text]) => [doc, { text }])),
});

const VAULTS = [
  {
    id: 'ai-twin-knowledge',
    name: 'ai-twin-knowledge',
    root: '/Users/taylor/Knowledge/ai-twin-knowledge',
    available: true,
    schema: 'twin@2',
    healthScore: 98,
    minutesMode: 'ask',
    transcriptMode: 'raw_link',
    compileTopics: false,
    isDefault: true,
  },
  {
    id: 'client-engagements',
    name: 'Client <Engagements> & "Notes"',
    root: '/Users/taylor/Knowledge/client-engagements',
    available: true,
    schema: 'twin@2',
    healthScore: 92,
    minutesMode: 'off',
    transcriptMode: 'raw_link',
    compileTopics: false,
    isDefault: false,
  },
];

function fakeDock(layout = normalizeDock(MEETINGS_DOCK, null)) {
  return {
    layout: () => layout,
    collapse: async (id, on) => { layout = setCollapsed(layout, MEETINGS_DOCK, id, on).layout; return true; },
    visible: () => visibleTabs(layout),
    show: id => { layout = setCollapsed(activateTab(layout, id), MEETINGS_DOCK, id, false).layout; },
  };
}

const control = (dataset = {}, extra = {}) => ({ dataset, closest: () => null, ...extra });
const formData = fields => {
  const f = new FormData();
  for (const [k, v] of Object.entries(fields)) f.append(k, v);
  return f;
};

function meetingsHarness({ s = snapshot(), view = {}, pluginAnswers = {} } = {}) {
  const calls = { mutate: [], query: [], plugin: [], openedPlugin: [], render: 0, toasts: [], modals: [], routes: [] };
  const state = { route: 'meetings', meetings: { ...newMeetingsView(), ...view }, tasks: newTasksView() };
  const dock = fakeDock();
  const ctl = createMeetingsController({
    state,
    snap: () => s,
    store: { query: async (op, data) => { calls.query.push([op, data]); return {}; } },
    mutate: async (op, data) => { calls.mutate.push([op, data]); return { queued: true, jobId: 'job-kn-1', saved: true }; },
    render: async () => { calls.render++; },
    route: async (name, tab) => { calls.routes.push(tab ? [name, tab] : [name]); state.route = name; },
    openModal: options => { calls.modals.push(options); return { querySelector: () => null, close() {} }; },
    confirmModal: options => { calls.modals.push(options); },
    toast: (message, tone, action) => calls.toasts.push({ message, tone, action }),
    pluginCall: async (command, args) => {
      calls.plugin.push([command, args]);
      const fn = pluginAnswers[command];
      if (fn instanceof Error) throw fn;
      return typeof fn === 'function' ? fn(args) : (fn ?? null);
    },
    openPlugin: async (activity, rest) => {
      calls.openedPlugin.push([activity, rest]);
    },
    now: () => NOW,
    dock,
  });
  return { ctl, state, calls, s };
}

test('Make notes hides Knowledge card when 0 vaults exist and renders escaped card when vaults exist', () => {
  const s = snapshot();
  const road = s.records.find(r => r.kind === 'event' && r.id === 'mtg-roadmap');
  const mItem = {
    id: 'mtg-roadmap',
    title: road.data.title,
    start: Date.parse(road.data.start),
    end: Date.parse(road.data.end),
    online: true,
    ended: true,
    state: 'downloaded',
    ev: road,
    rec: s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-roadmap'),
  };

  // 0 vaults: clean degradation, no Knowledge controls rendered
  const withoutVaults = makeNotesBody(s, mItem, { now: NOW, reads, knowledge: { vaults: [], defaultVaultId: null, byMeeting: {} } });
  assert.doesNotMatch(withoutVaults, /knowledgeSync/);
  assert.doesNotMatch(withoutVaults, /knowledgeVault/);

  // With Twin v2 vaults: renders checkbox, vault selector, raw_inbox/teams caption, compileTopics, and escapes HTML
  const withVaults = makeNotesBody(s, mItem, {
    now: NOW,
    reads,
    knowledge: { vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', byMeeting: {} },
  });
  assert.match(withVaults, /name="knowledgeSync"[^>]*checked/);
  assert.match(withVaults, /name="knowledgeVault"/);
  assert.match(withVaults, /value="ai-twin-knowledge" selected/);
  assert.match(withVaults, /Client &lt;Engagements&gt; &amp; &quot;Notes&quot;/);
  assert.doesNotMatch(withVaults, /Client <Engagements>/);
  assert.match(withVaults, /knowledge\/notes\//);
  assert.match(withVaults, /raw_inbox\/teams\//);
  assert.match(withVaults, /name="knowledgeCompileTopics"/);
});

test('Make notes submission passes knowledgeVault, knowledgeTranscriptMode, and knowledgeCompileTopics to meeting_notes', async () => {
  const s = snapshot();
  s.settings.meetings.defaultKnowledgeVault = 'ai-twin-knowledge';
  const { ctl, state, calls } = meetingsHarness({
    s,
    view: { selected: 'mtg-roadmap', tab: 'notes' },
    pluginAnswers: {
      vaults_summary: { defaultVaultId: 'ai-twin-knowledge', vaults: VAULTS },
      call_knowledge: { vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', saved: [], queued: null },
    },
  });
  await ctl.load();

  // Open Make notes modal and submit with Knowledge checked + compileTopics checked
  await ctl.handle('meeting-make-notes', control({ id: 'mtg-roadmap' }));
  const modal = calls.modals.at(-1);
  assert.match(modal.body, /name="knowledgeSync"[^>]*checked/);
  await modal.onSubmit(formData({
    template: 'meeting-notes',
    wishes: 'capture decisions',
    findTasks: 'on',
    knowledgeSync: 'on',
    knowledgeVault: 'client-engagements',
    knowledgeCompileTopics: 'on',
  }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', {
    meetingId: 'mtg-roadmap',
    templateId: 'meeting-notes',
    wishes: 'capture decisions',
    findTasks: true,
    remember: false,
    knowledgeVault: 'client-engagements',
    knowledgeTranscriptMode: 'raw_link',
    knowledgeCompileTopics: true,
  }]);

  // Submitting unchecked when a default vault is active explicitly passes knowledgeVault: 'off' so this run skips Knowledge
  await modal.onSubmit(formData({
    template: 'short-summary',
    wishes: '',
    knowledgeVault: 'ai-twin-knowledge',
  }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_notes', {
    meetingId: 'mtg-roadmap',
    templateId: 'short-summary',
    wishes: '',
    findTasks: false,
    remember: false,
    knowledgeVault: 'off',
  }]);

  // Inline Notes tab form keeps state across background renders via ctl.input()
  ctl.input({ dataset: { make: 'mtg-roadmap' }, name: 'knowledgeSync', type: 'checkbox', checked: true });
  ctl.input({ dataset: { make: 'mtg-roadmap' }, name: 'knowledgeVault', value: 'ai-twin-knowledge' });
  ctl.input({ dataset: { make: 'mtg-roadmap' }, name: 'knowledgeCompileTopics', type: 'checkbox', checked: false });
  assert.equal(state.meetings.makeForm['mtg-roadmap'].knowledgeVault, 'ai-twin-knowledge');
});

test('Meeting header renders Saved, Will sync, Add to Knowledge, and Send to Knowledge pills and handles actions', async () => {
  const s = snapshot();
  const layout = normalizeDock(MEETINGS_DOCK, null);
  const renderPage = (selected, knByMeeting, callSlots = []) => meetings(s, {
    state: { meetings: { ...newMeetingsView(), selected, tab: 'notes' }, tasks: newTasksView() },
    now: NOW,
    banners: '',
    reads,
    dock: { layouts: { meetings: layout }, locked: false },
    callSlots,
    knowledge: { vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', byMeeting: knByMeeting },
  });

  // 1. Saved state on mtg-philips (suppresses duplicate static obsidian call.header chip)
  const savedHtml = renderPage('mtg-philips', {
    'mtg-philips': {
      saved: [{
        vault: 'ai-twin-knowledge',
        vaultName: 'ai-twin-knowledge',
        path: 'knowledge/notes/2026-11-18-philips-sync.md',
        raw: 'raw_inbox/teams/2026-11-18-philips-sync.vtt',
        state: 'saved',
      }],
      queued: null,
    },
  }, [{ plugin: 'obsidian', pluginName: 'Knowledge', call: '2026-11-18_100000-philips-codemie-conversations-syncup', header: ['In ai-twin-knowledge'], minutes: [], menu: [] }]);
  assert.match(savedHtml, /ws-kn-pill-saved/);
  assert.match(savedHtml, /In ai-twin-knowledge/);
  assert.equal((savedHtml.match(/In ai-twin-knowledge/g) || []).length >= 1, true);
  assert.doesNotMatch(savedHtml, /ws-mtg-plugin-chip[^>]*>[^]*?In ai-twin-knowledge/, 'suppresses duplicate static obsidian chip');
  assert.match(savedHtml, /knowledge\/notes\/2026-11-18-philips-sync\.md/);
  assert.match(savedHtml, /raw_inbox\/teams\/2026-11-18-philips-sync\.vtt/);
  assert.match(savedHtml, /data-action="meeting-kn-open"/);
  assert.match(savedHtml, /data-action="meeting-kn-save"[^>]*data-replace="1"/);

  // 2. Unsaved with notes (mtg-philips, saved: []) -> "Add to Knowledge"
  const unsavedReadyHtml = renderPage('mtg-philips', { 'mtg-philips': { saved: [], queued: null } });
  assert.match(unsavedReadyHtml, /Add to Knowledge/);
  assert.match(unsavedReadyHtml, /data-action="meeting-kn-save"/);

  // 3. Queued / Will-sync state on mtg-roadmap (downloaded, no notes yet, rule or queued vault set)
  s.settings.meetings.defaultKnowledgeVault = 'ai-twin-knowledge';
  const willSyncHtml = renderPage('mtg-roadmap', { 'mtg-roadmap': { saved: [], queued: { vaultId: 'ai-twin-knowledge', mode: 'arm' } } });
  assert.match(willSyncHtml, /ws-kn-pill-queued/);
  assert.match(willSyncHtml, /Will sync → ai-twin-knowledge/);
  assert.match(willSyncHtml, /data-action="meeting-kn-skip"/);

  // 4. Unsaved without notes & no target vault -> "Send to Knowledge…"
  s.settings.meetings.defaultKnowledgeVault = 'off';
  const sendHtml = renderPage('mtg-roadmap', { 'mtg-roadmap': { saved: [], queued: null } });
  assert.match(sendHtml, /Send to Knowledge/);
  assert.match(sendHtml, /data-action="meeting-kn-queue"/);

  // 5. Controller actions: save, open, queue, skip
  const { ctl, calls } = meetingsHarness({
    s,
    view: { selected: 'mtg-philips', tab: 'notes' },
    pluginAnswers: {
      vaults_summary: { defaultVaultId: 'ai-twin-knowledge', vaults: VAULTS },
      call_knowledge: { vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', saved: [], queued: null },
      save_minutes: { state: 'saved', path: 'knowledge/notes/2026-11-18-philips-sync.md', raw: 'raw_inbox/teams/2026-11-18-philips-sync.vtt' },
      queue_call: { queued: { vaultId: 'ai-twin-knowledge', mode: 'arm' } },
    },
  });
  await ctl.load();

  await ctl.handle('meeting-kn-save', control({ id: 'mtg-philips', vault: 'ai-twin-knowledge', replace: '1' }));
  const saveCall = calls.plugin.find(([cmd]) => cmd === 'save_minutes');
  assert.ok(saveCall, 'invokes obsidian save_minutes');
  assert.deepEqual(saveCall[1].vaults, ['ai-twin-knowledge']);
  assert.equal(saveCall[1].replace, true);
  assert.equal(saveCall[1].transcriptMode, 'raw_link');
  assert.equal(calls.toasts.at(-1).message, 'Re-synced notes & transcript to ai-twin-knowledge');
  assert.equal(calls.toasts.at(-1).tone, 'success');
  await calls.toasts.at(-1).action.run();
  assert.deepEqual(calls.openedPlugin.at(-1), ['knowledge', 'ai-twin-knowledge/pages/notes%2F2026-11-18-philips-sync.md']);

  await ctl.handle('meeting-kn-open', control({ id: 'mtg-philips', vault: 'ai-twin-knowledge', path: 'knowledge/notes/2026-11-18-philips-sync.md' }));
  assert.deepEqual(calls.openedPlugin.at(-1), ['knowledge', 'ai-twin-knowledge/pages/notes%2F2026-11-18-philips-sync.md']);

  await ctl.handle('meeting-kn-queue', control({ id: 'mtg-roadmap', vault: 'client-engagements' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_set', { meetingId: 'mtg-roadmap', knowledgeVault: 'client-engagements' }]);
  assert.ok(calls.plugin.some(([cmd, args]) => cmd === 'queue_call' && args.vaultId === 'client-engagements'));

  await ctl.handle('meeting-kn-skip', control({ id: 'mtg-roadmap' }));
  assert.deepEqual(calls.mutate.at(-1), ['meeting_set', { meetingId: 'mtg-roadmap', knowledgeVault: 'off' }]);
  assert.ok(calls.plugin.some(([cmd, args]) => cmd === 'queue_call' && args.mode === 'skip'));
});

test('Knowledge deep-link normalization honors explicit pagesDir and save_minutes kept state shows non-destructive toast', async () => {
  const s = snapshot();
  const customVaults = [
    ...VAULTS,
    {
      id: 'custom-kb',
      name: 'Custom KB',
      root: '/Users/taylor/Knowledge/custom-kb',
      available: true,
      schema: 'twin@2',
      pagesDir: 'docs/kb',
    },
    {
      id: 'root-kb',
      name: 'Root KB',
      root: '/Users/taylor/Knowledge/root-kb',
      available: true,
      schema: 'custom',
      pagesDir: '',
    },
  ];
  let saveAnswer = {
    saved: [{ vault: 'ai-twin-knowledge', state: 'kept', path: 'knowledge/notes/2026-11-18-philips-sync.md' }],
  };
  const { ctl, calls } = meetingsHarness({
    s,
    view: { selected: 'mtg-philips', tab: 'notes' },
    pluginAnswers: {
      vaults_summary: { defaultVaultId: 'ai-twin-knowledge', vaults: customVaults },
      call_knowledge: { vaults: customVaults, defaultVaultId: 'ai-twin-knowledge', saved: [], queued: null },
      save_minutes: () => saveAnswer,
    },
  });
  await ctl.load();

  // Explicit pagesDir ('docs/kb') strips 'docs/kb/' prefix
  await ctl.handle('meeting-kn-open', control({ id: 'mtg-philips', vault: 'custom-kb', path: 'docs/kb/notes/2026-11-18-philips-sync.md' }));
  assert.deepEqual(calls.openedPlugin.at(-1), ['knowledge', 'custom-kb/pages/notes%2F2026-11-18-philips-sync.md']);

  // Explicit empty pagesDir ('') preserves vault-root paths even if under a 'knowledge/' folder
  await ctl.handle('meeting-kn-open', control({ id: 'mtg-philips', vault: 'root-kb', path: 'knowledge/notes/2026-11-18-philips-sync.md' }));
  assert.deepEqual(calls.openedPlugin.at(-1), ['knowledge', 'root-kb/pages/knowledge%2Fnotes%2F2026-11-18-philips-sync.md']);

  // Kept state in `res.saved[0].state` surfaces info toast instead of claiming Saved
  await ctl.handle('meeting-kn-save', control({ id: 'mtg-philips', vault: 'ai-twin-knowledge' }));
  assert.equal(calls.toasts.at(-1).message, 'Kept your edits in ai-twin-knowledge — use Re-sync to replace');
  assert.equal(calls.toasts.at(-1).tone, 'info');
  await calls.toasts.at(-1).action.run();
  assert.deepEqual(calls.openedPlugin.at(-1), ['knowledge', 'ai-twin-knowledge/pages/notes%2F2026-11-18-philips-sync.md']);

  // Top-level `res.state === 'kept'` also surfaces info toast
  saveAnswer = { state: 'kept', path: 'docs/kb/notes/2026-11-18-philips-sync.md' };
  await ctl.handle('meeting-kn-save', control({ id: 'mtg-philips', vault: 'custom-kb' }));
  assert.equal(calls.toasts.at(-1).message, 'Kept your edits in Custom KB — use Re-sync to replace');
  assert.equal(calls.toasts.at(-1).tone, 'info');
});

test('Settings › Meetings renders Knowledge sync defaults and per-rule Knowledge vault routing', async () => {
  const s = snapshot();
  s.records.push({
    id: 'rule-philips',
    kind: 'meeting_rule',
    workspaceId: 'personal',
    source: 'local',
    revision: 'r1',
    updatedAt: 1,
    data: { field: 'org', value: 'philips', template: 'meeting-notes', autoNotes: true, knowledgeVault: 'client-engagements', on: true, order: 0 },
  });

  // Transcripts & folders panel includes Knowledge sync card when vaults exist
  const txHtml = meetingsSettingsPanel('meetings-transcripts', s, {
    v: newMeetingsSettingsView(),
    auth: {},
    now: NOW,
    knowledgeVaults: VAULTS,
  });
  assert.match(txHtml, /Knowledge sync/);
  assert.match(txHtml, /data-key="defaultKnowledgeVault"/);
  assert.match(txHtml, /data-key="knowledgeTranscriptMode"/);
  assert.match(txHtml, /Client &lt;Engagements&gt; &amp; &quot;Notes&quot;/);

  // Automatic rules panel shows per-rule Knowledge selector + crisp "→ <VaultName>" badge + rule tester target
  const view = newMeetingsSettingsView();
  view.test = { title: 'Philips sync', people: 3 };
  const rulesHtml = meetingsSettingsPanel('meetings-rules', s, {
    v: view,
    auth: {},
    now: NOW,
    knowledgeVaults: VAULTS,
  });
  assert.match(rulesHtml, /data-action="meetings-settings-rule-set"[^>]*data-k="knowledgeVault"/);
  assert.match(rulesHtml, /value="off"[^>]*>Don’t add to Knowledge</);
  assert.match(rulesHtml, /→ Client &lt;Engagements&gt; &amp; &quot;Notes&quot;/);

  // Controller saves defaultKnowledgeVault via settings_update and rule knowledgeVault via meeting_rule_save
  const mutated = [];
  const pluginCalls = [];
  const state = { route: 'settings', settingsTab: 'meetings-rules', meetingsSettings: newMeetingsSettingsView() };
  const ctl = createMeetingsSettingsController({
    state,
    snap: () => s,
    store: { query: async () => ({}) },
    mutate: async (op, data) => { mutated.push([op, data]); return { id: 'rule-philips', saved: true }; },
    render: async () => {},
    pluginCall: async (cmd, args) => { pluginCalls.push([cmd, args]); return { vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge' }; },
    now: () => NOW,
  });
  await ctl.load();
  await ctl.handle('meetings-settings-set', control({ key: 'defaultKnowledgeVault' }, { value: 'ai-twin-knowledge' }));
  assert.deepEqual(mutated.at(-1), ['settings_update', { meetings: { defaultKnowledgeVault: 'ai-twin-knowledge' } }]);
  assert.ok(pluginCalls.some(([cmd, args]) => cmd === 'set_default_vault' && args.id === 'ai-twin-knowledge'));

  await ctl.handle('meetings-settings-rule-set', control({ id: 'rule-philips', k: 'knowledgeVault' }, { value: 'off' }));
  assert.deepEqual(mutated.at(-1), ['meeting_rule_save', { id: 'rule-philips', knowledgeVault: 'off' }]);

  await ctl.handle('meetings-settings-rule-set', control({ id: 'rule-philips', k: 'knowledgeVault' }, { value: '' }));
  assert.deepEqual(mutated.at(-1), ['meeting_rule_save', { id: 'rule-philips', knowledgeVault: null }]);

  // Pure target precedence helper: meeting override > first matching rule > defaultKnowledgeVault
  assert.equal(resolveKnowledgeTarget({ ev: { data: { title: 'Standup', organizer: { address: 'a@philips.com' } } }, rec: { data: {} } }, s).vaultId, 'client-engagements');
  assert.equal(resolveKnowledgeTarget({ ev: { data: { title: 'Standup', organizer: { address: 'a@philips.com' } } }, rec: { data: { knowledgeVault: 'off' } } }, s).mode, 'skip');
});

test('call_knowledge cache refreshes when a running meeting_notes job settles without bumping record revision', async () => {
  const s = snapshot();
  const rec = s.records.find(r => r.kind === 'meeting' && r.id === 'mtg-roadmap');
  rec.revision = 'rev-notes-1';
  rec.data.state = 'ready';
  rec.data.main = 'meeting-notes';
  rec.data.docs = [{ id: 'meeting-notes', template: 'meeting-notes', name: 'Meeting notes', file: 'notes.md', version: 1, rev: 1 }];
  // Job is still running while finish_knowledge_sync is in flight after save_notes emitted workspace:changed
  s.jobs = [{
    id: 'job-notes-live',
    kind: 'meeting_notes',
    state: 'running',
    payload: { meetingId: 'mtg-roadmap', templateId: 'meeting-notes', step: 'Saving', steps: ['Saving'] },
  }];

  let pluginSaved = [];
  const { ctl, calls } = meetingsHarness({
    s,
    view: { selected: 'mtg-roadmap', tab: 'notes' },
    pluginAnswers: {
      vaults_summary: { defaultVaultId: 'ai-twin-knowledge', vaults: VAULTS },
      call_knowledge: () => ({ vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', saved: pluginSaved, queued: null }),
    },
  });

  await ctl.load();
  assert.equal(ctl.knowledge().byMeeting['mtg-roadmap'].saved.length, 0);
  const ckCallsBefore = calls.plugin.filter(([cmd]) => cmd === 'call_knowledge').length;
  assert.equal(ckCallsBefore, 1);

  // Now finish_knowledge_sync finishes and the job settles to succeeded (m.run becomes null, rec.revision unchanged)
  pluginSaved = [{ vault: 'ai-twin-knowledge', vaultName: 'ai-twin-knowledge', path: 'knowledge/notes/2026-11-18-roadmap.md', state: 'saved' }];
  s.jobs[0].state = 'succeeded';

  await ctl.load();
  const ckCallsAfter = calls.plugin.filter(([cmd]) => cmd === 'call_knowledge').length;
  assert.equal(ckCallsAfter, 2, 're-queries call_knowledge once the running notes job settles');
  assert.equal(ctl.knowledge().byMeeting['mtg-roadmap'].saved.length, 1);
  assert.equal(ctl.knowledge().byMeeting['mtg-roadmap'].saved[0].path, 'knowledge/notes/2026-11-18-roadmap.md');
});

test('makeNotesDialog loads Knowledge vaults when opened from Calendar before visiting Meetings and hides on secondary summaries', async () => {
  const s = snapshot();
  const { ctl, state, calls } = meetingsHarness({
    s,
    view: { selected: null, tab: 'notes' },
    pluginAnswers: {
      vaults_summary: { defaultVaultId: 'ai-twin-knowledge', vaults: VAULTS },
      call_knowledge: { vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', saved: [], queued: { vaultId: 'client-engagements', mode: 'arm' } },
    },
  });
  // Simulate opening Make notes directly from Calendar's event card before ever visiting #/meetings
  state.route = 'calendar';

  await ctl.handle('meeting-make-notes', control({ id: 'mtg-roadmap' }));
  const firstModal = calls.modals.at(-1);
  assert.match(firstModal.body, /name="knowledgeSync"[^>]*checked/, 'loads vaults_summary and call_knowledge before rendering modal');
  assert.match(firstModal.body, /value="client-engagements" selected/, 'respects queued vault from call_knowledge');

  // Secondary summary modal on a meeting that already has main notes hides the Knowledge sync card
  await ctl.handle('meeting-make-notes', control({ id: 'mtg-philips' }));
  const anotherModal = calls.modals.at(-1);
  assert.equal(anotherModal.title, 'Another summary');
  assert.doesNotMatch(anotherModal.body, /name="knowledgeSync"/, 'secondary summary does not offer main-note Knowledge sync');
});

test('makeNotesDialog awaits in-flight vaults_summary and call_knowledge when racing background load()', async () => {
  const s = snapshot();
  let resolveSummary;
  let resolveCallKn;
  const summaryPromise = new Promise(r => { resolveSummary = r; });
  const callKnPromise = new Promise(r => { resolveCallKn = r; });

  const { ctl, calls } = meetingsHarness({
    s,
    view: { selected: 'mtg-roadmap', tab: 'notes' },
    pluginAnswers: {
      vaults_summary: () => summaryPromise,
      call_knowledge: () => callKnPromise,
    },
  });

  // 1. Background load() starts on #/meetings render and holds vaults_summary in flight
  const backgroundLoad = ctl.load();
  // User immediately clicks Make notes before vaults_summary settles
  const openingDialog = ctl.handle('meeting-make-notes', control({ id: 'mtg-roadmap' }));
  assert.equal(calls.modals.length, 0, 'modal waits for in-flight vaults_summary');

  resolveSummary({ defaultVaultId: 'ai-twin-knowledge', vaults: VAULTS });
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(calls.modals.length, 0, 'modal also waits for in-flight call_knowledge');

  resolveCallKn({ vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', saved: [], queued: { vaultId: 'client-engagements', mode: 'arm' } });
  await Promise.all([backgroundLoad, openingDialog]);

  assert.equal(calls.modals.length, 1);
  assert.equal(calls.plugin.filter(([cmd]) => cmd === 'vaults_summary').length, 1, 'dedupes vaults_summary IPC');
  assert.equal(calls.plugin.filter(([cmd]) => cmd === 'call_knowledge').length, 1, 'dedupes call_knowledge IPC');
  assert.match(calls.modals[0].body, /name="knowledgeSync"[^>]*checked/);
  assert.match(calls.modals[0].body, /value="client-engagements" selected/);
});

test('skips Knowledge IPC when pluginsKnown indicates obsidian is absent or disabled', async () => {
  const s = snapshot();
  const { ctl, state, calls } = meetingsHarness({
    s,
    view: { selected: 'mtg-roadmap', tab: 'notes' },
    pluginAnswers: {
      vaults_summary: { defaultVaultId: 'ai-twin-knowledge', vaults: VAULTS },
      call_knowledge: { vaults: VAULTS, defaultVaultId: 'ai-twin-knowledge', saved: [], queued: null },
    },
  });
  state.pluginsKnown = true;
  state.installedPlugins = [{ id: 'github', enabled: true }];

  await ctl.load();
  await ctl.handle('meeting-make-notes', control({ id: 'mtg-roadmap' }));
  assert.equal(calls.plugin.length, 0, 'zero pluginCall IPC when obsidian is not installed');

  // Once obsidian is installed and active, IPC proceeds and caches cleanly across subsequent load() calls
  state.installedPlugins = [{ id: 'obsidian', enabled: true }];
  ctl.forgetKnowledge();
  await ctl.load();
  const countAfterFirst = calls.plugin.length;
  assert.equal(countAfterFirst, 2, 'fetches vaults_summary + call_knowledge when active');
  await ctl.load();
  assert.equal(calls.plugin.length, countAfterFirst, 'cached state skips loadKnowledge on subsequent load()');

  // Disabling obsidian clears cached vaults with zero IPC
  state.installedPlugins = [{ id: 'obsidian', enabled: false }];
  ctl.forgetKnowledge();
  await ctl.handle('meeting-make-notes', control({ id: 'mtg-roadmap' }));
  assert.equal(ctl.knowledge().vaults.length, 0);
  assert.equal(calls.plugin.length, countAfterFirst);
});
