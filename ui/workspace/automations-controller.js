// The Automations controller (DESIGN 6.6, spec 5.6): the hub's six tabs — approvals and the
// catch-up, reports, communication rules, workflows (the Audit Log's pages, Run now, the editor
// dialog, duplicate, delete, the links and sources of a run), the reply skill — and the Thread
// Inspector over them. app.js routes the `automation*` and `run-*` actions and `HUB_ACTIONS` here.
// Everything it touches is injected (the store, the app state, render, route, the dialogs, focus,
// Microsoft consent, the folder picker), so node:test drives it without a browser; only the
// dialogs' own forms are DOM.
import {
  draftFromAutomation, editorDraft, toAutomation, outputText, newAutomationDraft, duplicateDraft,
  AUTOMATION_TABS, TEMPLATES, WORKFLOW_TEMPLATES, hubTab, ruleToSave, ruleForm, ruleDraft, learnForm, learnReview, approvalLines, approvalIsMail,
  conversationRuleSave, ruleForTarget, namedChats, newEditorState, templateDraft, setUsers, detachSet, librarySetChecks, withOutcomeAdded, withStageAdded, withStageMoved, withSectionAdded, withSectionMoved, automationList, triggerContext, PROMPT_MAX, channelRulePreviewAt,
  automationEditorParts, runsByHand, editorLayout, selectedStep, setupRecord, coreProblem, placeProblems, editorFooterStatus, fieldErrorHtml, railParts, unresolvedId, draftSay, testPane, testedOf,
} from './view-automations.js';
import { channelsText, isChannelTracking, previewView, sentenceHtml, teamListHtml, turnOnBlock, withAside, withTeamToggled } from './workflow-sentence.js';
import { draftProblems } from './automation-problems.js';
import { channelContext, channelsRefused, refreshChannels } from './channel-picker.js';
import { workflowsOn, records } from './selectors.js';
import { saveTask } from './tasks-controller.js';
import { controlSelector, soleMatch, openPanel as uiOpenPanel } from './ui.js';
import { unfinishedParts } from './draft-state.js';
import { approvalOutcome, autopilotArmed, commRules, reportRuns, reportTasks, ruleForConversation } from './twin-model.js';

/** Runs per Run log page (native allows up to 50). */
export const RUNS_PAGE = 20;
/** How long a new automation's row, or a rule opened from the inspector, stays highlighted. */
export const HIGHLIGHT_MS = 3000;
/** How long after an edit of the setup screen its preview asks again. */
export const PREVIEW_MS = 300;

/** The hub's actions without the `automation` prefix, which app.js also routes here, and the
 *  Inbox pill's `twin-rule-mode`. */
export const HUB_ACTIONS = new Set([
  'inspect-event', 'close-inspector', 'send-inspector-followup', 'approve-send', 'dismiss-approval', 'downgrade-rule',
  'select-report', 'open-report', 'promote-report-tasks', 'rule-field', 'open-new-rule', 'open-learn-style', 'save-playbook', 'save-standalone',
  'twin-rule-mode',
]);

/**
 * The page's view state: the tab the hash names, the Audit Log's pages, the report read, the rule
 * opened from the inspector, the filters, the catch-up (`twin_digest`) and the reply skill
 * (`skill_pack_status`) as read, the open inspector, text typed into the page (kept across
 * renders by `data-keep`), sentences at the place they are about and the reply-all choices.
 */
export function newAutomationsState(extra = {}) {
  return {
    tab: 'catchup', highlight: null,
    runs: { items: null, next: null, error: '', filter: '', expanded: [], loadingMore: false },
    report: null, rule: null, ruleFilter: 'all', logFilter: 'all',
    digest: { period: '24h', data: null, loading: false, error: '', refreshing: false },
    pack: { data: null, loading: false, error: '' },
    playbooks: { data: null, loading: false, error: '' },
    playbook: null, inspector: null, text: {}, errors: {}, replyAll: {},
    // Sends on their way (`followup:<event>`, `approval:<id>`): their buttons stay off until done.
    sending: {},
    ...extra,
  };
}

/** What changes when a run starts, ends or is stored: the Run log reads its first page again. */
export const runSignature = s => [
  ...records(s, 'automation_run').map(r => `${r.id}:${r.revision}`),
  ...s.jobs.filter(j => j.kind === 'automation_run').map(j => `${j.id}:${j.state}`),
].sort().join('|');

/** Where a clicked notification goes: a held reply to its approval in Approvals & Catch-up; an
 *  automation run to its run, open, in the Run log. */
export function notificationTarget(payload) {
  if (payload?.approvalId) return { tab: 'catchup', approvalId: String(payload.approvalId) };
  if (!payload?.runId) return null;
  return { tab: 'runs', filter: payload.automationId || '', expanded: [payload.runId] };
}

/** The Microsoft permission a reply needs, by where it goes. */
const SEND_CAP = { mail: 'mail_send', mail_outcome: 'mail_send', channel: 'channel_send', chat: 'chat_send', dm: 'chat_send', group: 'chat_send' };
/** "New messages arrived …": native refused because the thread moved since it was read. */
const MOVED = /^New messages arrived/;
/** What `sendOnce` answers when the same send is already on its way. */
const BUSY = Symbol('busy');
const SLUG = /^[a-z0-9][a-z0-9-]{0,63}$/;
const quote = id => String(id ?? '').replace(/["\\]/g, '\\$&');
const messageOf = err => err?.message || String(err);
const splitList = text => String(text || '').split(/[,;\n]+/).map(x => x.trim()).filter(Boolean);
/** `form` as a FormData: a real `<form>` is converted; a FormData already is one (how a test
 *  double stands in for a DOM form, since Node's own FormData cannot be built from one). */
const formDataOf = form => (form instanceof FormData ? form : new FormData(form));

/** Actions that open or start a workflow: refused while Workflows are off (native refuses them too). */
const OPENS_WORKFLOWS = new Set(['automation-new', 'automation-template', 'automation-edit', 'automation-duplicate', 'automation-run', 'automation-toggle']);

/**
 * `state` is the app state (`state.route`, `state.ai`, `state.automations`); `snap()` the current
 * snapshot; `mutate(op, data)` a fenced write that re-renders; `route(name, tab)` navigation;
 * `render()` a re-render; `openModal`, `confirmModal` and `toast` the dialogs, `openPanel` the
 * workflow editor's panel (ui.js's by default); `ensureClaudeChoice()`
 * asks which Claude writes (null when cancelled); `writeText` copies; `modalOpen()` says whether
 * a dialog is open; `dock.visible()` the page's section tabs in view; `focus(selectors)` focuses
 * the first that finds a control; `connect(caps)` asks Microsoft for permissions; `pickFolder()`
 * answers a chosen folder's path (null when cancelled); `request(op, data)` is `plugins_request`,
 * read-only here for the editor's Checks section (`list_checks`).
 */
export function createAutomationsController({
  state, store, snap, mutate, route, render, openModal, confirmModal, toast, ensureClaudeChoice, writeText, openPanel = uiOpenPanel,
  modalOpen = () => false, later = (fn, ms) => setTimeout(fn, ms), dock = { visible: () => [] },
  focus = () => {}, connect = async () => {}, pickFolder = async () => null, request = async () => ({ checks: [] }),
}) {
  const ui = () => {
    const u = state.automations;
    for (const [key, value] of Object.entries(newAutomationsState())) if (u[key] === undefined) u[key] = value;
    return u;
  };
  const hubOpen = () => state.route === 'automations';
  /** Renders the page unless a dialog is open over it (which keeps its own state). */
  const show = () => (hubOpen() && !modalOpen() ? render() : undefined);
  /** The Run log is in view, in whichever section holds it. */
  const runLogOpen = () => hubOpen() && dock.visible().includes('auto-runs');
  const automation = id => snap().records.find(r => r.kind === 'automation' && r.id === id);
  const missing = () => new Error('This automation no longer exists. Refresh and try again.');
  let runLoads = 0;
  let digestLoads = 0;
  let packLoads = 0;
  let playbookLoads = 0;
  let inspectLoads = 0;
  let lastSignature = '';
  /** The new rule dialog's state (its kind, the channel list's loading and error), while open. */
  let ruleDialog = null;
  /** Approvals claimed as `dispatching` whose live check and send finish in the background. */
  const watchingApprovals = new Map();
  const APPROVAL_STUCK_SECS = 120;

  /**
   * Reads the Run log: the newest page (keeping as many runs as were shown, up to 50), or with
   * `more` the page after the last one shown. Pages come from `automation_runs`, not the
   * snapshot. A later load wins over an earlier one still on its way.
   */
  async function loadRuns({ more = false, snapshot = snap() } = {}) {
    const runs = ui().runs;
    if (more && !runs.next) return;
    const load = ++runLoads;
    // Taken before asking, so a snapshot that arrives meanwhile doesn't start a second load.
    lastSignature = runSignature(snapshot);
    const request = { automationId: runs.filter || null, limit: more ? RUNS_PAGE : Math.min(50, Math.max(RUNS_PAGE, runs.items?.length || 0)) };
    if (more) {
      request.before = runs.next;
      runs.loadingMore = true;
      if (runLogOpen() && !modalOpen()) await render();
    }
    try {
      const page = await store.query('automation_runs', request);
      if (load !== runLoads) return;
      Object.assign(runs, { items: more ? [...(runs.items || []), ...page.runs] : page.runs, next: page.next, error: '', loadingMore: false });
    } catch (err) {
      if (load !== runLoads) return;
      Object.assign(runs, { error: messageOf(err), loadingMore: false });
    }
    // The filter select keeps focus after a choice; render keeps it there.
    if (runLogOpen() && !modalOpen()) await render();
  }

  /** Reads what the Twin handled in the chosen period (`twin_digest`, without asking Claude). */
  async function loadDigest() {
    const digest = ui().digest;
    const load = ++digestLoads;
    Object.assign(digest, { loading: true, error: '' });
    try {
      const data = await store.query('twin_digest', { period: digest.period });
      if (load !== digestLoads) return;
      Object.assign(digest, { data, loading: false });
    } catch (err) {
      if (load !== digestLoads) return;
      Object.assign(digest, { error: messageOf(err), loading: false });
    }
    await show();
  }

  /** Reads the reply skill: its mode, playbooks, context cards and reference folders. */
  async function loadPack() {
    const pack = ui().pack;
    const load = ++packLoads;
    Object.assign(pack, { loading: true, error: '' });
    try {
      const data = await store.query('skill_pack_status', {});
      if (load !== packLoads) return;
      Object.assign(pack, { data, loading: false });
    } catch (err) {
      if (load !== packLoads) return;
      Object.assign(pack, { error: messageOf(err), loading: false });
    }
    await show();
  }
  /** Reads the plugin playbook groups; `opened` lets the backend refresh them only when its cache is stale. */
  async function loadPlugins() {
    const st = ui().playbooks;
    const load = ++playbookLoads;
    Object.assign(st, { loading: true, error: '' });
    try {
      const data = await store.query('playbooks', { opened: true });
      if (load !== playbookLoads) return;
      Object.assign(st, { data: Array.isArray(data) ? data : [], loading: false });
    } catch (err) {
      if (load !== playbookLoads) return;
      Object.assign(st, { error: messageOf(err), loading: false });
    }
    await show();
  }
  const unread = st => !st.data && !st.loading && !st.error;

  /**
   * The page's sections changed: the tab the hash names is the one `fresh` brought into view (a
   * tab chosen, moved or expanded there), or, when the one chosen last is out of view, the first
   * in view. The Audit Log reads its newest page when it came into view; the catch-up and the
   * reply skill are read once, when a tab that shows them is first in view.
   */
  function follow(fresh = []) {
    const shown = dock.visible();
    const nameOf = id => AUTOMATION_TABS.find(([, tab]) => tab === id)?.[0];
    const came = fresh.filter(id => shown.includes(id));
    const current = AUTOMATION_TABS.find(([id]) => id === hubTab(ui().tab))?.[1];
    if (came.length === 1) ui().tab = nameOf(came[0]);
    else if (shown.length && !shown.includes(current)) ui().tab = nameOf(shown[0]);
    const loads = [];
    if (came.includes('auto-runs') && runLogOpen()) loads.push(loadRuns());
    if (hubOpen() && shown.includes('auto-catchup') && unread(ui().digest)) loads.push(loadDigest());
    if (hubOpen() && (shown.includes('auto-studio') || shown.includes('auto-rules')) && unread(ui().pack)) loads.push(loadPack());
    if (hubOpen() && shown.includes('auto-rules') && unread(ui().playbooks)) loads.push(loadPlugins());
    return loads.length ? Promise.all(loads) : undefined;
  }

  /** A new snapshot: settles background approval sends, and reloads the Run log when a run changed. */
  function snapshotChanged(snapshot) {
    settleApprovals(snapshot);
    if (!runLogOpen() || !ui().runs.items || runSignature(snapshot) === lastSignature) return undefined;
    return loadRuns({ snapshot });
  }

  /** Asks once which Claude runs automations when nothing would choose one; false when cancelled. */
  async function claudeReadyFor(a) {
    const ai = state.ai || {};
    if (ai.status !== 'ready' || a.ai?.profile || ai.settings?.routes?.automation?.profile || ai.settings?.defaultProfile) return true;
    // A briefing calls Claude only for its Group chats, which need the account (native's
    // `briefing_needs_claude`).
    const signedIn = snap()?.connection?.status === 'connected';
    if (a.briefing && !(signedIn && (a.briefing.sections || []).some(x => x?.source?.read === 'chats'))) return true;
    return !!(await ensureClaudeChoice());
  }

  /** Whether `rec` (an automation's data) may run now: `{ ok: true }`, or `{ ok: false, reason }` when the choice of Claude is cancelled. */
  async function runGate(rec) {
    if (await claudeReadyFor(rec)) return { ok: true };
    return { ok: false, reason: 'you cancelled the choice of Claude' };
  }

  /** Starts one run of the saved automation `rec` (`{id, data}`) and says so. */
  async function startRun(rec) {
    await mutate('automation_run_now', { id: rec.id });
    toast(`“${rec.data.name}” is running. Its result appears in the Audit Log${rec.data.deliver?.report ? ', in Reports & Briefings' : ''}${rec.data.deliver?.today ? ' and on Today' : ''}.`, 'success');
  }

  async function runNow(id) {
    const rec = automation(id);
    if (!rec) throw missing();
    if (!(await runGate(rec.data)).ok) return false;
    await startRun(rec);
    return true;
  }

  async function duplicate(id) {
    const rec = automation(id);
    if (!rec) throw missing();
    const copy = toAutomation(duplicateDraft(rec));
    await mutate('automation_save', copy);
    toast(`Duplicated as “${copy.name}”. The copy stays off until you turn it on.`, 'success');
  }

  function confirmDelete(id) {
    const rec = automation(id);
    if (!rec) return undefined;
    return confirmModal({
      title: `Delete “${rec.data.name}”?`,
      text: 'Its runs and reports are deleted with it, and a run in progress stops. Reply drafts and tasks it made stay.',
      confirm: 'Delete workflow', variant: 'danger', initialFocus: 'cancel', guard: true,
      onConfirm: async () => {
        await mutate('automation_delete', { id });
        const runs = ui().runs;
        runs.items = runs.items?.filter(r => r.data.automationId !== id) || null;
        toast('Workflow deleted.', 'success');
      },
    });
  }

  /**
   * Saves the editor's draft. `{record, todayCard}` when saved; `{problems}` when the pre-check
   * (`draftProblems`) finds any, with nothing sent; `{error}` for the core's refusal, as a problem
   * (`coreProblem`); anything else is thrown for the dialog.
   */
  async function save(draft) {
    // Microsoft's refusal is read as it is now, not as it was when the editor opened: while it
    // stands the channel picks, name rules and the Read item's channels are dropped, and the
    // pre-check reads the draft as it will be saved.
    const refused = channelsRefused(snap());
    const kept = refused ? { ...draft, channels: [], channelPatterns: [], readChannels: [] } : draft;
    const problems = draftProblems(kept);
    if (problems.length) return { problems };
    let data;
    try {
      const chosen = refused ? toAutomation(draft).trigger : null;
      draft = kept;
      data = toAutomation(draft);
      // A channel trigger left with no picks or rules would fire on every channel once access
      // returns, so a flow whose channels all went is saved off.
      if (chosen?.event === 'channel_message' && (chosen.channels?.length || chosen.channelPatterns?.length)) data = { ...data, enabled: false };
      const result = await mutate('automation_save', data);
      return { record: result?.record, todayCard: !!result?.todayCard, data };
    } catch (err) {
      const error = coreProblem(err, draft, state.ai);
      if (error) return { error };
      throw err;
    }
  }

  /** Shows a new workflow in the list for a moment. */
  async function showCreated(id) {
    ui().highlight = id;
    await route('automations', 'workflows');
    later(() => {
      if (ui().highlight !== id) return;
      ui().highlight = null;
      show();
    }, HIGHLIGHT_MS);
  }

  /** Opens a run in the Audit Log, filtered to its automation (Today's card, a notification). */
  async function openRun(runId, automationId = '') {
    Object.assign(ui().runs, { filter: automationId || '', items: null, next: null, expanded: [runId] });
    return route('automations', 'runs');
  }

  // The checks a granted plugin offers (`list_checks`), read fresh each time the editor opens;
  // kept for the dialog's own re-renders (a family or deliver change) so they aren't asked again
  // on every keystroke.
  let offeredChecks = [];
  // The open dialog's editor-only state (`newEditorState`): steps added but empty, Build's results,
  // the run in flight. Replaced each time the editor opens.
  let editorState = newEditorState();
  // The editor's channel list refresh: on its way (`loading`) and a failed one's sentence (`error`).
  let editorChannels = { loading: false, error: null };
  // The Read step's Knowledge folders: what enabled Knowledge plugins grant, and the Twin's vault
  // (both canonical from native), so a saved vault read shows as its pick. Unread, it is null.
  const knowledgeContext = pack => (pack ? {
    folders: Array.isArray(pack.discoveredVaults) ? pack.discoveredVaults.map(String) : [],
    vault: pack.mode === 'knowledge_vault' && pack.primaryAvailable ? String(pack.root || '') : '',
  } : null);
  // The saved check sets the snapshot holds, for the library's set picker (typed by id when none).
  const checkSetsOf = s => {
    const sets = (s.records || []).filter(r => r.kind === 'check_set').map(r => ({ id: r.id, name: r.data?.name || r.id, checks: r.data?.checks || [], users: setUsers(s.records, r.id) }));
    return sets.length ? sets : null;
  };
  // Every field's value when Build or Help started: its fields are disabled meanwhile, so the form
  // holds none of them.
  const draftOf = form => (editorState.busy?.draft ? { ...editorState.busy.draft } : editorDraft(formDataOf(form)));
  const editorCtx = (error = editorState.problems) => ({
    zone: snap().settings.timeZone, ai: state.ai, error, chats: namedChats(snap()), checks: offeredChecks, checkSets: checkSetsOf(snap()), editor: editorState,
    flows: automationList(snap()).map(r => ({ id: r.data.id, name: r.data.name, enabled: r.data.enabled !== false })),
    channels: channelContext(snap(), editorChannels), hours: snap().settings.workingHours, knowledge: knowledgeContext(ui().pack.data),
  });

  /**
   * The problems the editor shows for `draft`, placed (`placeProblems`): the pre-check's once a
   * Save was attempted, and the core's refusals kept since the last Save.
   */
  function problemsOf(draft) {
    const es = editorState;
    return placeProblems([...(es.saveAttempted ? draftProblems(draft) : []), ...es.core], draft, { ai: state.ai, editor: es });
  }

  /** Whether Save and run is offered: not for a workflow that only tracks or needs an email; a draft that does not convert shows it. */
  function canRun(draft) {
    try { return runsByHand(toAutomation(draft)); } catch { return true; }
  }

  /** Whether the draft tracks Teams channels: its setup screen has settings of its own and a live preview. */
  const tracksChannels = draft => isChannelTracking(setupRecord(draft));
  const inSetup = () => editorState.view === 'sentence';
  /** A new workflow that is only a description yet: no settings, no preview, nothing to turn on. */
  const isBlank = () => inSetup() && editorState.blank;

  /** The footer's problem count, Go to next problem and lines, and the "Fix <n> problems to save" note.
   *  On the setup screen it says what the workflow will do in place of the general hint. */
  function patchFooter(form, draft = editorDraft(formDataOf(form))) {
    const { status: problems, note } = editorFooterStatus(editorState.problems, { attempted: editorState.saveAttempted });
    let status = problems;
    if (inSetup()) {
      const sentence = sentenceHtml(setupRecord(draft), channelContext(snap(), editorChannels));
      status = `${editorState.problems.length ? problems : ''}${sentence}`;
    }
    patchTurn(form, draft);
    // Written only when they change, so a screen reader does not hear them again on every keystroke.
    const slot = form.querySelector('[data-footer-status]');
    if (slot && slot.innerHTML !== status) slot.innerHTML = status;
    const noteSlot = form.querySelector('[data-save-note]');
    if (noteSlot && noteSlot.innerHTML !== note) noteSlot.innerHTML = note;
    const run = form.querySelector('[data-save-run]');
    // On the setup screen Test takes its place.
    if (run) run.hidden = inSetup() || !canRun(draft);
  }

  /** Why `draft` cannot be turned on (`turnOnBlock`), '' when it can. */
  const blockOf = draft => turnOnBlock(setupRecord(draft), channelContext(snap()));

  /** "Turn on" / "Turn off" beside Save, on the setup screen: off with the reason while it would show nothing. */
  function patchTurn(form, draft) {
    const turn = form.querySelector('[data-turn]');
    if (!turn) return;
    turn.hidden = !inSetup() || isBlank();
    if (turn.hidden) return;
    const why = draft.enabled ? '' : blockOf(draft);
    turn.textContent = draft.enabled ? 'Turn off' : draft.id ? 'Save and turn on' : 'Create and turn on';
    turn.classList.toggle('ws-btn-primary', !draft.enabled);
    turn.classList.toggle('ws-btn-secondary', draft.enabled);
    turn.disabled = !!why;
    if (why) turn.setAttribute('aria-describedby', 'auto-turn-why');
    else turn.removeAttribute('aria-describedby');
    const save = form.querySelector('.ws-auto-footer [type=submit]');
    save?.classList.toggle('ws-btn-primary', draft.enabled);
    save?.classList.toggle('ws-btn-secondary', !draft.enabled);
  }

  /**
   * Renders the editor again from its own form (a family, event, profile, report or reply change,
   * a step picked, or a Save's problems): the steps into `#automation-editor`, the name into the
   * header's `#automation-editor-name`, the problems into the footer. The selected step, the open
   * More options, the rail and form-pane scroll, focus and the caret come back. A selected step
   * the redraw hides gives way to the nearest shown one (`selectedStep`), and the last problem
   * visited is forgotten. `keepPane: false` (a step picked) opens the form pane at its top.
   */
  function refreshEditor(form, change = {}, { keepPane = true } = {}) {
    const body = form?.querySelector('#automation-editor');
    if (!body) return null;
    const head = form.querySelector('#automation-editor-name');
    const draft = { ...draftOf(form), ...change };
    editorState.problems = problemsOf(draft);
    const focused = form.ownerDocument?.activeElement;
    const inside = !!focused && (!!body.contains?.(focused) || !!head?.contains?.(focused));
    const selector = inside ? controlSelector(focused) : null;
    const caret = selector && typeof focused.selectionStart === 'number' ? [focused.selectionStart, focused.selectionEnd, focused.selectionDirection] : null;
    const es = editorState;
    const rail = body.querySelector?.('.ws-auto-rail');
    const pane = body.querySelector?.('.ws-auto-pane');
    // The setup screen's own scrollers, by id, and the lists inside its settings. A step or setting picked opens at its top.
    const scrolled = [...(body.querySelectorAll?.('[data-keep-scroll]') || [])].filter(el => keepPane || el.id !== 'auto-setup-side').map(el => [el.id, el.scrollTop]);
    if (rail) es.railTop = rail.scrollTop;
    if (!keepPane) es.paneTop = 0;
    else if (pane) es.paneTop = pane.scrollTop;
    for (const more of body.querySelectorAll?.('details[data-more]') || []) es.openMore[more.open ? 'add' : 'delete'](more.dataset.more);
    const selected = selectedStep(es, editorLayout(draft, { ai: state.ai, editor: es, error: es.problems }));
    if (selected !== es.selected) {
      es.selected = selected;
      es.lastProblem = null;
    }
    const parts = automationEditorParts(draft, editorCtx());
    body.innerHTML = parts.body;
    if (head) head.innerHTML = parts.name;
    patchFooter(form, draft);
    const railNow = body.querySelector?.('.ws-auto-rail');
    const paneNow = body.querySelector?.('.ws-auto-pane');
    if (railNow) railNow.scrollTop = es.railTop;
    if (paneNow) paneNow.scrollTop = es.paneTop;
    for (const [id, top] of scrolled) {
      const el = body.querySelector?.(`#${id}`);
      if (el) el.scrollTop = top;
    }
    const back = selector && (soleMatch(body, selector) || (head && soleMatch(head, selector)));
    if (back) {
      back.focus({ preventScroll: true });
      if (caret && typeof back.setSelectionRange === 'function') {
        try { back.setSelectionRange(...caret); } catch { /* a number or date input keeps no caret */ }
      }
    }
    followPreview(form, draft);
    followTest(form, draft);
    return body;
  }

  /**
   * Shows step `key` ('describe' or a step the rail lists), its form at the top. Picked with the
   * pointer, a step with problems opens on its first; moving through the rail with the arrow keys
   * (`keyboard`) leaves the focus in the rail.
   */
  function selectStep(form, key, { keyboard = false, only = 'result' } = {}) {
    if (!form || !key) return null;
    if (inSetup()) editorState.only = only;
    const first = editorState.problems.find(p => p.step === key);
    if (first && key !== editorState.selected && !keyboard) return goToProblem(form, first);
    editorState.selected = key;
    return refreshEditor(form, {}, { keepPane: false });
  }

  const sameProblem = (a, b) => !!a && !!b && a.source === b.source && a.field === b.field && a.target === b.target && a.message === b.message;

  /**
   * Goes to problem `p`: selects its step, opens the More options holding it, puts the cursor in
   * its field and remembers it as the last visited. One no field holds is only remembered.
   */
  function goToProblem(form, p) {
    const es = editorState;
    // The setup screen holds the name and the channels; any other field is in the steps.
    if (inSetup() && p.step && p.step !== 'name' && (isBlank() || tracksChannels(editorDraft(formDataOf(form))))) {
      if (/^auto-channel/.test(p.at || '')) es.open = 'channels';
      else Object.assign(es, { view: 'steps', blank: false });
    }
    const moving = !!p.step && p.step !== 'name' && p.step !== es.selected;
    if (moving) es.selected = p.step;
    es.only = /^auto-(prompt|cap|profile|model)/.test(p.at || '') ? 'prompt' : 'result';
    if (form) refreshEditor(form, {}, { keepPane: !moving });
    es.lastProblem = p;
    const target = p.at && form?.querySelector(`#${p.at}`);
    if (!target) return null;
    const more = target.closest?.('details');
    if (more && !more.open) {
      more.open = true;
      if (more.dataset?.more) es.openMore.add(more.dataset.more);
    }
    target.scrollIntoView?.({ block: 'center' });
    (target.matches('input,select,textarea') ? target : target.querySelector('input:not([type=hidden]),select,textarea'))?.focus({ preventScroll: true });
    return target;
  }

  /** Go to next problem: the one after the last visited, back to the first after the last. */
  function nextProblem(form) {
    const list = editorState.problems;
    if (!list.length) return null;
    const at = list.findIndex(p => sameProblem(p, editorState.lastProblem));
    return goToProblem(form, list[(at + 1) % list.length]);
  }

  /**
   * Typing in the editor (its `input` events; `target` the control typed in). A core refusal at
   * the edited field goes; the problems are counted again (the pre-check's once a Save was
   * attempted) and only the rail options, the footer and the field sentences and outlines are
   * patched. The form is not redrawn, so the control typed in keeps its caret, IME and undo.
   */
  function onEditorInput(form, target = null) {
    if (!form?.querySelector('#automation-editor')) return false;
    const es = editorState;
    if (target?.id === 'auto-setup-find') {
      es.find = target.value;
      const list = form.querySelector('#auto-setup-people');
      if (list) list.innerHTML = teamListHtml(setupRecord(editorDraft(formDataOf(form))), es);
      return true;
    }
    // While Build runs the steps are disabled, so the form does not hold them.
    if (es.busy) return true;
    const touches = at => !!target && (target.id === at || target.name === at || !!form.querySelector(`#${at}`)?.contains?.(target));
    const edited = es.problems.filter(p => p.source === 'core' && p.at && touches(p.at));
    if (edited.length) es.core = es.core.filter(p => !edited.some(x => sameProblem(x, p)));
    const data = formDataOf(form);
    const draft = editorDraft(data);
    pruneUnresolved(form, data);
    es.problems = problemsOf(draft);
    if (inSetup()) return patchSetup(form, draft);
    const parts = railParts(draft, editorCtx());
    // A change that shows or hides a step (a Read item unticked) renumbers the rail: redraw it.
    const rendered = form.querySelectorAll ? [...form.querySelectorAll('.ws-auto-rail [role=option][data-step]')].map(o => o.dataset.step).filter(k => k !== 'describe') : null;
    if (rendered && rendered.join() !== parts.map(p => p.key).join()) return !!refreshEditor(form);
    for (const { key, inner, unresolved } of parts) {
      const option = form.querySelector(`#auto-rail-${key}`);
      if (!option) continue;
      if (option.innerHTML !== inner) option.innerHTML = inner;
      if (unresolved) option.setAttribute?.('data-unresolved', 'true');
      else option.removeAttribute?.('data-unresolved');
    }
    patchFooter(form);
    patchFieldErrors(form);
    return true;
  }

  /** Typing on the setup screen: the channel count and the footer follow; nothing is redrawn. */
  function patchSetup(form, draft) {
    const { text, bad } = channelsText(setupRecord(draft), channelContext(snap(), editorChannels));
    const shown = form.querySelector('[data-setup-text="channels"]');
    if (shown && shown.textContent !== text) shown.textContent = text;
    const pick = form.querySelector('#auto-setup-channels-open');
    if (pick?.dataset) {
      if (bad) pick.dataset.bad = 'true';
      else delete pick.dataset.bad;
    }
    const say = form.querySelector('#auto-say');
    const html = say && draftSay(draft, editorCtx());
    if (say && say.innerHTML !== html) say.innerHTML = html;
    patchFooter(form, draft);
    patchFieldErrors(form);
    followPreview(form, draft);
    followTest(form, draft);
    return true;
  }

  /** What the preview is asked about: what the draft watches and how it tracks. */
  const previewOf = draft => {
    const { id, trigger, track, meaning } = setupRecord(draft);
    return { id, trigger, track, ...(meaning ? { meaning } : {}) };
  };

  /** Asks for the preview again, a moment after the last edit that changes what it shows. */
  function followPreview(form, draft) {
    const es = editorState;
    if (!inSetup() || es.busy || !es.preview.asked) return;
    const asked = JSON.stringify(previewOf(draft));
    if (asked === es.preview.asked) return;
    es.preview.asked = asked;
    later(() => {
      if (es === editorState && inSetup() && es.preview.asked === asked) loadPreview(form);
    }, PREVIEW_MS);
  }

  /**
   * Reads the preview (`automation_preview`): `refresh` reads the channels again, else native
   * judges the posts it has. Only the newest answer counts. A draft native cannot read yet keeps
   * the last one.
   */
  async function loadPreview(form, { refresh = false } = {}) {
    const es = editorState;
    const p = es.preview;
    const automation = previewOf(editorDraft(formDataOf(form)));
    const load = ++p.load;
    Object.assign(p, { asked: JSON.stringify(automation), loading: true });
    patchPreview(form);
    let next = {};
    try {
      next = { data: await store.query('automation_preview', { automation, refresh }), error: null };
    } catch (err) {
      if (err?.code !== 'validation') next = { error: { message: messageOf(err) } };
    }
    if (es !== editorState || load !== p.load) return;
    Object.assign(p, next, { loading: false });
    if (inSetup()) patchPreview(form);
  }

  // ---------------------------------------------------------------- the test of an unsaved workflow

  /** Draws the test pane in place: the form, its focus and carets stay. */
  function patchTest(form) {
    const pane = form.querySelector('#auto-test');
    if (!pane || !inSetup()) return;
    const focused = form.ownerDocument?.activeElement;
    const selector = focused && pane.contains?.(focused) ? controlSelector(focused) : null;
    const scroll = form.querySelector('#auto-setup-scroll');
    const top = scroll?.scrollTop;
    pane.innerHTML = testPane(editorDraft(formDataOf(form)), editorState, snap().settings.timeZone);
    if (scroll) scroll.scrollTop = top;
    if (selector) (soleMatch(pane, selector) || form.querySelector('#auto-test-title'))?.focus?.({ preventScroll: true });
  }

  /** What would have started the draft: asked again a moment after an edit that changes what it does. */
  function followTest(form, draft, wait = PREVIEW_MS) {
    const es = editorState;
    if (!inSetup() || isBlank() || es.busy || !form.querySelector('#auto-test')) return;
    const asked = testedOf(draft);
    if (asked === es.test.asked && (asked || es.test.error)) return;
    es.test.asked = asked;
    if (!asked) {
      Object.assign(es.test, { data: null, loading: false, error: 'Finish the highlighted parts, then test it here.' });
      return patchTest(form);
    }
    patchTest(form);
    if (wait) later(() => { if (es === editorState && es.test.asked === asked) loadTest(form); }, wait);
    else loadTest(form);
  }

  async function loadTest(form) {
    const es = editorState;
    const t = es.test;
    const load = ++t.load;
    t.loading = true;
    patchTest(form);
    let next;
    try {
      const automation = toAutomation(editorDraft(formDataOf(form)));
      next = { data: await store.query('automation_test', { automation, list: true }), error: '' };
    } catch (err) {
      next = { data: null, error: err?.code === 'validation' ? `Finish the workflow to test it. ${messageOf(err)}` : messageOf(err) };
    }
    if (es !== editorState || load !== t.load) return;
    Object.assign(t, next, { loading: false });
    patchTest(form);
  }

  /** Runs the draft once, unsaved, on the item `id` (none for a schedule or a manual workflow). */
  async function runTest(form, id) {
    const es = editorState;
    const t = es.test;
    if (t.running || es.busy) return undefined;
    const draft = editorDraft(formDataOf(form));
    if (!(await claudeReadyFor({ ai: { profile: draft.profile } })) || es !== editorState || t.running) return undefined;
    const testId = globalThis.crypto.randomUUID();
    const on = (t.data?.items || []).find(i => i.id === id) || null;
    Object.assign(t, { running: testId, result: null, failed: '', on, ranFor: testedOf(draft) });
    patchTest(form);
    let next;
    try {
      next = { result: await store.query('automation_test', { automation: toAutomation(draft), testId, ...(id ? { sourceId: id } : {}) }) };
    } catch (err) {
      next = { failed: t.running === testId ? messageOf(err) : '' };
    }
    if (es !== editorState || t.running !== testId) return undefined;
    Object.assign(t, next, { running: null });
    patchTest(form);
    const result = form.querySelector('#auto-test-result');
    result?.scrollIntoView?.({ block: 'nearest' });
    result?.focus?.({ preventScroll: true });
    return undefined;
  }

  /** Stops the test under way, if any; its answer is dropped. */
  function stopTest(form = null) {
    const { running } = editorState.test;
    if (!running) return;
    editorState.test.running = null;
    store.query('automation_test', { stop: running }).catch(() => {});
    if (form) patchTest(form);
  }

  /** The channels are read each time the setup screen opens; a list Connect never read is read first. */
  async function startPreview(form) {
    const es = editorState;
    const ctx = channelContext(snap());
    // Set now, so a redraw meanwhile does not ask for its own.
    es.preview.loading = true;
    if (!ctx.catalog.length && !ctx.refused && !ctx.off) await refreshEditorChannels(form);
    if (es === editorState) await loadPreview(form, { refresh: true });
  }

  /** Draws the preview, and the team's cards it names, in place: the rest of the form, its focus and carets stay. */
  function patchPreview(form) {
    const es = editorState;
    const { track } = setupRecord(editorDraft(formDataOf(form)));
    const redraw = (box, html) => {
      if (!box) return;
      const focused = form.ownerDocument?.activeElement;
      const selector = focused && box.contains?.(focused) ? controlSelector(focused) : null;
      for (const more of box.querySelectorAll?.('details[data-more]') || []) es.openMore[more.open ? 'add' : 'delete'](more.dataset.more);
      const top = box.scrollTop;
      box.innerHTML = html();
      box.scrollTop = top;
      if (selector) (soleMatch(box, selector) || form.querySelector('#auto-preview-title'))?.focus?.({ preventScroll: true });
    };
    redraw(form.querySelector('#auto-preview'), () => previewView(es.preview, { track, zone: snap().settings.timeZone, openMore: es.openMore }));
    redraw(form.querySelector('#auto-setup-people'), () => teamListHtml({ track: track || {} }, es));
  }

  /** A change made with a control of the setup screen, which holds no field of its own. */
  const changeTrack = (form, change) => {
    const { track } = editorDraft(formDataOf(form));
    editorState.teamError = '';
    if ('limitMins' in change) editorState.unresolved = editorState.unresolved.filter(u => u.field !== 'track.limitMins');
    return track && !editorState.busy ? refreshEditor(form, { track: { ...track, ...change } }) : null;
  };

  /** Build's questions about a name (`said`) go once someone it may mean is on the team. */
  function dropAnswered(team) {
    const words = s => String(s || '').toLowerCase().split(/\s+/).filter(Boolean);
    const named = said => (team || []).some(p => words(said).every(w => words(p.name).includes(w)));
    editorState.unresolved = editorState.unresolved.filter(u => u.field !== 'track.ourSide' || !named(u.said));
  }

  /** A person's card or chip: on the team or off it. A refused one says why at the list. */
  function togglePerson(form, person) {
    const { track } = editorDraft(formDataOf(form));
    if (!track || editorState.busy) return null;
    const next = withTeamToggled(track, person);
    if (next.track) {
      dropAnswered(next.track.ourSide);
      return changeTrack(form, { ourSide: next.track.ourSide });
    }
    editorState.teamError = next.refused;
    return refreshEditor(form);
  }

  /**
   * Shows the setup screen (`sentence`) or the steps over the same draft. A setting still missing
   * on the setup screen opens with it.
   */
  function showView(form, view, step = 'when') {
    const es = editorState;
    es.view = view;
    es.blank = false;
    if (view === 'steps') es.selected = step;
    const body = refreshEditor(form, {}, { keepPane: false });
    form.querySelector(view === 'steps' ? `#auto-rail-${step}` : '#auto-setup-advanced')?.focus?.();
    openSetup(form);
    return body;
  }

  /** What the setup screen reads when it opens: the live preview of a channel workflow, the test's items. */
  function openSetup(form) {
    const draft = editorDraft(formDataOf(form));
    if (!inSetup() || isBlank()) return;
    if (tracksChannels(draft) && !editorState.preview.asked) startPreview(form);
    followTest(form, draft, 0);
  }

  /**
   * Build's marks on the fields now filled (AC19): dropped from `editorState.unresolved`, with the
   * field's highlight and its hint. A field the form sends no value for (a step card, a picker)
   * keeps its mark until the next Build.
   */
  function pruneUnresolved(form, data) {
    const es = editorState;
    if (!es.unresolved?.length) return;
    dropAnswered(editorDraft(data).track?.ourSide);
    const filled = u => {
      const id = unresolvedId(u);
      return data.has(id) && data.getAll(id).some(v => String(v).trim());
    };
    const done = es.unresolved.filter(filled);
    if (!done.length) return;
    es.unresolved = es.unresolved.filter(u => !filled(u));
    for (const id of done.map(unresolvedId)) {
      const el = form.querySelector(`#${id}`);
      el?.removeAttribute?.('data-unresolved');
      if (el?.getAttribute?.('aria-describedby') === `${id}-unresolved`) el.removeAttribute('aria-describedby');
      form.querySelector(`#${id}-unresolved`)?.remove?.();
    }
  }

  /** The field sentences (`.ws-field-error[data-error-for]`) and outlines (`aria-invalid`) the problems now call for. */
  function patchFieldErrors(form) {
    if (!form.querySelectorAll) return;
    const wanted = new Map();
    for (const p of editorState.problems) if (p.at) wanted.set(p.at, [...(wanted.get(p.at) || []), p]);
    const doc = form.ownerDocument;
    const node = html => {
      const box = doc.createElement('div');
      box.innerHTML = html;
      return box.firstElementChild;
    };
    const present = new Set();
    for (const old of [...form.querySelectorAll('.ws-field-error[data-error-for]')]) {
      const id = old.dataset.errorFor;
      present.add(id);
      if (!wanted.has(id)) { old.remove(); continue; }
      const fresh = node(fieldErrorHtml(id, wanted.get(id)));
      if (fresh.outerHTML !== old.outerHTML) old.replaceWith(fresh);
    }
    for (const el of [...form.querySelectorAll('[aria-invalid="true"]')]) {
      if (wanted.has(el.id)) continue;
      el.removeAttribute('aria-invalid');
      if (el.getAttribute('aria-describedby') === `${el.id}-error`) el.removeAttribute('aria-describedby');
    }
    for (const [id, marks] of wanted) {
      const el = form.querySelector(`#${id}`);
      if (!el) continue;
      if (el.matches('input,select,textarea,[role=group]')) {
        el.setAttribute('aria-invalid', 'true');
        el.setAttribute('aria-describedby', `${id}-error`);
      }
      if (present.has(id)) continue;
      const fresh = node(fieldErrorHtml(id, marks));
      const step = el.matches('.ws-auto-step') ? el.querySelector('.ws-auto-step-body') : null;
      // A stage's name: after its row, as the render puts it (its wrap is the whole Stages block).
      const stage = !step && el.closest('.ws-auto-stage');
      const wrap = step || (el.matches('.ws-auto-outcome') ? el : !stage && el.closest('.ws-field-wrap'));
      if (wrap) wrap.append(fresh);
      else (stage || el).after(fresh);
    }
  }

  /** Previous / Next: the shown step before or after the selected one; nothing past either end. */
  function stepBy(form, delta) {
    if (!form) return null;
    const layout = editorLayout(editorDraft(formDataOf(form)), { ai: state.ai, editor: editorState, error: editorState.problems });
    const shown = layout.filter(x => x.shown).map(x => x.key);
    const at = shown.indexOf(selectedStep(editorState, layout));
    const to = at < 0 ? undefined : shown[at + delta];
    return to ? selectStep(form, to) : null;
  }

  /**
   * "✦ Build steps" (spec "Build steps"): sends "Describe the flow" to `automation_describe` with
   * the checks the editor offers, the chats it knows (`namedChats`) and the current draft (PR-001;
   * omitted when it doesn't convert, e.g. an interval that isn't a number yet). On success the
   * returned automation fills the form, unsaved; fields it couldn't resolve are in `unresolved`
   * and `people` grows for the mention picker; any open Help suggestion is cleared. A failure or
   * invalid answer leaves the form as it was with the reason in `editor.buildError`. The pipeline
   * is read-only meanwhile (`editor.busy`). A result for a generation this editor has moved past
   * (a second Build, or the dialog closed and reopened) is dropped.
   */
  async function buildSteps(form) {
    const es = editorState;
    if (es.busy) return undefined;
    const current = editorDraft(formDataOf(form));
    // Build runs on the Claude for automations, whatever the draft itself names. Native refuses an
    // empty description before it needs one, so nothing is asked for it.
    if ((current.describe?.trim() && !(await claudeReadyFor({}))) || es !== editorState || es.busy) return undefined;
    const generation = ++es.generation;
    const stale = () => es !== editorState || es.generation !== generation;
    es.busy = { kind: 'build', generation, draft: current };
    es.buildError = '';
    refreshEditor(form, current);
    let currentAutomation;
    try {
      currentAutomation = toAutomation(current);
    } catch {
      currentAutomation = undefined;
    }
    try {
      const result = await store.query('automation_describe', {
        description: current.describe,
        checks: (offeredChecks || []).map(c => ({ plugin: c.plugin, id: c.id, label: c.label })),
        chats: namedChats(snap()).map(c => c.id),
        knowledgeFolders: knowledgeContext(ui().pack.data)?.folders || [],
        ...(currentAutomation ? { current: currentAutomation } : {}),
      });
      if (stale()) return undefined;
      es.busy = null;
      es.unresolved = result.unresolved || [];
      es.people = result.people || [];
      es.teamsPeople = result.teamsPeople || [];
      es.suggestion = null;
      es.added = new Set();
      const land = change => {
        const next = { ...editorDraft(formDataOf(form)), ...change };
        const first = editorLayout(next, { ai: state.ai, editor: es }).find(s => s.shown && es.unresolved.some(u => unresolvedId(u) === `auto-step-${s.key}` || s.fields.includes(unresolvedId(u))));
        // From the description it goes to the draft it became; a Build from the steps stays there.
        if (inSetup()) Object.assign(es, { blank: false, selected: first?.key || null, open: tracksChannels(next) ? missingSetting(next) : '' });
        const body = refreshEditor(form, change);
        openSetup(form);
        return body;
      };
      // Only the builder's subset comes from the result; the rest stays as the form has it, also
      // when `current` didn't convert and native started from a blank record.
      const { id, enabled, profile, model, cap, templateId, category, catchUp, extraRefDirs, track } = current;
      const built = draftFromAutomation(result.automation);
      // The form's own Track stays, but for the team and the time limit the description may name.
      const { ourSide, limitMins } = built.track || {};
      const described = currentAutomation && built.track ? { ...(track || built.track), ourSide, limitMins } : track;
      if (!result.baseTemplate) return land({ ...built, id, enabled, profile, model, cap, templateId, category, catchUp, extraRefDirs, track: described, describe: current.describe });
      // Over a base template native laid its Track (under the form's own), and a new flow takes
      // the template; a section still naming a template is linked as opening the template does.
      if (Array.isArray(built.briefing)) {
        const placeholder = x => x.source.startsWith('flow:') && WORKFLOW_TEMPLATES.some(t => t.id === x.source.slice(5));
        built.briefing = built.briefing.map(x => (placeholder(x) ? { ...x, source: `flow:${linkedFlow(x.source.slice(5))}` } : x));
      }
      // The template's named check set, made on first use and found by name after, as opening the template does.
      const base = WORKFLOW_TEMPLATES.find(t => t.id === result.baseTemplate);
      if (base?.checkSet) {
        const saved = await mutate('check_set_save', { ...base.checkSet, reuseByName: true });
        if (stale()) return undefined;
        if (!built.libraryChecks.some(c => c.set === saved.record.id)) built.libraryChecks = [...built.libraryChecks, { set: saved.record.id }];
      }
      return land({ ...built, id, enabled, profile, model, cap, templateId: templateId || built.templateId, category, catchUp, extraRefDirs, describe: current.describe });
    } catch (err) {
      if (stale()) return undefined;
      es.busy = null;
      es.buildError = messageOf(err);
      return refreshEditor(form, current);
    }
  }

  /** The text `kind` currently reads from the form, and (for an outcome field) that outcome's
   *  name for `automation_help_write`'s context. */
  function helpField(current, kind, outcomeId) {
    if (kind === 'prompt') return { text: current.prompt };
    const outcome = (current.outcomes || []).find(o => o.id === outcomeId);
    const text = outcome ? (kind === 'outcomeWhen' ? outcome.when : outcome.replyInstruction) : '';
    return { text: text || '', outcomeName: outcome?.name || undefined };
  }

  /**
   * "✦ Help me write" (spec "Help me write"): for the Decide prompt, an outcome's "When it
   * applies" or its reply instruction (`kind`, `outcomeId` for an outcome field), asks
   * `automation_help_write` for a rewrite. The suggestion (or a failed run's reason) is kept in
   * `editor.suggestion`, keyed by `{fieldId, outcomeId}`; it never replaces the text until Accept
   * (`helpResolve`). At most one Help run per editor: a second call while one is in flight does
   * nothing. Shares Build's generation counter and the same staleness check, so a result for a
   * generation this editor has moved past (a Build or another Help run started meanwhile, or the
   * dialog closed and reopened) is dropped; the pipeline is read-only meanwhile (`editor.busy`).
   */
  async function helpWrite(form, kind, outcomeId) {
    const es = editorState;
    if (es.busy) return undefined;
    const current = editorDraft(formDataOf(form));
    // As Build: on the Claude for automations.
    if (!(await claudeReadyFor({})) || es !== editorState || es.busy) return undefined;
    const generation = ++es.generation;
    const stale = () => es !== editorState || es.generation !== generation;
    const { text, outcomeName } = helpField(current, kind, outcomeId);
    es.busy = { kind: 'help', fieldId: kind, outcomeId, generation, draft: current };
    es.suggestion = null;
    refreshEditor(form, current);
    try {
      const result = await store.query('automation_help_write', {
        kind, text, context: { name: current.name, trigger: triggerContext(current), ...(outcomeName ? { outcomeName } : {}) },
      });
      if (stale()) return undefined;
      es.busy = null;
      es.suggestion = { fieldId: kind, outcomeId, text: result.text };
      return refreshEditor(form, current);
    } catch (err) {
      if (stale()) return undefined;
      es.busy = null;
      es.suggestion = { fieldId: kind, outcomeId, error: messageOf(err) };
      return refreshEditor(form, current);
    }
  }

  /** Accept: the suggestion for `{kind, outcomeId}` becomes the field's text (a Decide-prompt
   *  suggestion trimmed to `PROMPT_MAX`, spec "Help me write", so Accept never fails Save on
   *  length). Keep mine: the suggestion is dismissed, the text untouched. Either way it is gone
   *  once dealt with; a suggestion for a different field (or none at all) does nothing. */
  function helpResolve(form, kind, outcomeId, accept) {
    const es = editorState;
    const s = es.suggestion;
    if (!s || s.fieldId !== kind || (s.outcomeId || '') !== (outcomeId || '')) return undefined;
    es.suggestion = null;
    if (!accept) return refreshEditor(form);
    const current = editorDraft(formDataOf(form));
    if (kind === 'prompt') current.prompt = s.text.slice(0, PROMPT_MAX);
    else current.outcomes = (current.outcomes || []).map(o => (o.id === outcomeId ? { ...o, [kind === 'outcomeWhen' ? 'when' : 'replyInstruction']: s.text } : o));
    return refreshEditor(form, current);
  }

  /** The setting to open first on the setup screen: the channels while they name none. */
  const missingSetting = draft => {
    const ctx = channelContext(snap(), editorChannels);
    return ctx.catalog.length && channelsText(setupRecord(draft), ctx).bad ? 'channels' : '';
  };

  /** The editor for a new or saved workflow (`draft` from `draftFromAutomation`). */
  async function openEditor(draft, { title, describe = false } = {}) {
    // Profiles and models for the AI choice; a failure leaves "Default" to choose.
    if (state.ai?.status !== 'ready') {
      await store.query('ai_status', {}).then(status => Object.assign(state.ai, { status: 'ready', profiles: status.profiles, settings: status.settings })).catch(() => {});
    }
    // The Checks section's toggles; null when they could not be read (the plugin manager isn't ready).
    offeredChecks = await request('list_checks').then(result => (Array.isArray(result?.checks) ? result.checks : [])).catch(() => null);
    // The Knowledge folders the plugins grant now; a failure leaves the saved picks alone to show.
    await loadPack().catch(() => {});
    editorState = newEditorState();
    editorChannels = { loading: false, error: null };
    const creating = !draft.id;
    editorState.blockedAtOpen = draft.enabled && !!blockOf(draft);
    // Every workflow opens on its draft; a blank one is a description first, which its draft comes from.
    Object.assign(editorState, { view: 'sentence', blank: describe, open: tracksChannels(draft) ? missingSetting(draft) : '' });
    editorState.selected = describe ? 'describe' : selectedStep(editorState, editorLayout(draft, { ai: state.ai, editor: editorState }));
    const parts = automationEditorParts(draft, editorCtx());
    const dialog = openPanel({
      title: title || (creating ? 'New workflow / report' : `Edit “${draft.name}”`),
      name: `<div class="ws-auto-name" id="automation-editor-name">${parts.name}</div>`,
      body: `<div class="ws-auto-editor" id="automation-editor">${parts.body}</div>`,
      footer: `<div class="ws-auto-footer-status" data-footer-status><span class="ws-muted ws-hint">Nothing is saved until you save.</span></div>
        <span class="ws-spacer"></span>
        <span class="ws-auto-save-slot" data-save-note role="alert"></span>
        <button type="button" class="ws-btn ws-btn-secondary" data-modal-close>Cancel</button>
        <button type="button" class="ws-btn ws-btn-secondary" data-commit data-save-run data-action="automation-save-run"${canRun(draft) ? '' : ' hidden'}>Save and run</button>
        <button type="submit" class="ws-btn ws-btn-primary" data-commit>${creating ? 'Create workflow' : 'Save workflow'}</button>
        <button type="button" class="ws-btn ws-btn-secondary" data-turn data-action="automation-turn" hidden>Turn on</button>`,
      // Closing a changed draft, or one with Build or Help me write running, asks first. A save
      // closes the panel itself, so it never asks; while one is on its way the panel stays.
      beforeClose: () => {
        if (editorState.saving) return false;
        const form = dialog.querySelector('form');
        const current = form ? editorDraft(formDataOf(form)) : null;
        const leave = () => { stopTest(); return true; };
        if (!editorState.busy && (!current || JSON.stringify(current) === editorState.snapshot)) return leave();
        return new Promise(resolve => confirmModal({
          title: 'Discard your changes?',
          text: `Your changes to “${current?.name?.trim() || 'this workflow'}” aren’t saved.`,
          confirm: 'Discard changes', variant: 'danger',
          onConfirm: () => resolve(leave()), onClose: () => resolve(false),
        }));
      },
      onSubmit: async form => {
        const run = editorState.runAfterSave;
        editorState.runAfterSave = false;
        // The pipeline is read-only, and a disabled fieldset submits nothing, while a Build or
        // Help run is in flight; refuse rather than save an empty form.
        if (editorState.busy) return false;
        const current = editorDraft(form);
        const { turn } = editorState;
        editorState.turn = null;
        if (turn !== null) current.enabled = turn;
        // An edit that leaves a workflow with nothing to show switches it off; one that was on
        // and already showed nothing stays as the user left it.
        const block = current.enabled && !editorState.blockedAtOpen ? blockOf(current) : '';
        if (block) current.enabled = false;
        // Every Save checks again: the core's last refusals go, the pre-check's problems show from now on.
        editorState.saveAttempted = true;
        editorState.core = [];
        // Save and run: the problems come first (save lists them), then the Claude gate, then the save.
        const gate = run && !draftProblems(current).length ? await runGate(toAutomation(current)) : null;
        const es = editorState;
        es.saving = true;
        let result;
        try {
          result = await save(current);
        } finally {
          es.saving = false;
        }
        if (result.problems || result.error) {
          // Nothing saved: every problem shows, and the editor goes to the first (the core's refusal when there is one).
          if (result.error) editorState.core = [result.error];
          editorState.problems = problemsOf(current);
          goToProblem(dialog.querySelector('form'), editorState.problems.find(p => p.source === 'core') || editorState.problems[0]);
          return false;
        }
        const name = result.data.name.trim();
        // What is saved is no change to discard, so closing while the run starts asks nothing.
        es.snapshot = JSON.stringify(current);
        const runId = result.record?.id || result.data.id;
        const runIt = run && gate?.ok && runsByHand(result.data);
        // A new workflow's toast says it is off and where its results show, also when it is not run.
        const created = creating ? `${result.data.enabled ? '' : ' It stays off until you turn it on.'}${result.todayCard ? ' Its results appear in Automation results on Today.' : ''}` : '';
        if (block) toast(`“${name}” is saved, but off. ${block}`, 'info');
        else if (turn !== null) toast(`“${name}” is ${turn ? 'on' : 'off'}.`, 'success');
        else if (!runIt && run && gate && !gate.ok) toast(`Saved. Not run: ${gate.reason}.${created}`, 'success');
        else if (runIt && !runId) toast(`Saved. Not run: the saved workflow came back without its id.${created}`, 'success');
        else toast(creating
          ? `“${name}” is ready${result.data.enabled ? '' : '. It stays off until you turn it on'}.${result.todayCard ? ' Its results appear in Automation results on Today.' : ''}`
          : 'Workflow saved.', 'success');
        if (runIt && runId) {
          try {
            await startRun({ id: runId, data: result.data });
          } catch (err) {
            toast(`Saved. Not run: ${messageOf(err)}`, 'error');
          }
        }
        // A later editor's state is its own: only this editor's is reset.
        if (editorState === es) editorState = newEditorState();
        if (creating && result.record?.id) {
          dialog.close();
          await showCreated(result.record.id);
          return false;
        }
        return undefined;
      },
    });
    const form = dialog.querySelector('form');
    if (form) editorState.snapshot = JSON.stringify(editorDraft(formDataOf(form)));
    if (form && inSetup()) {
      patchFooter(form);
      openSetup(form);
    }
    // The cursor waits in the description where there is something to write.
    if (describe || (inSetup() && creating)) form?.querySelector?.('#auto-describe')?.focus?.();
    return dialog;
  }

  // ---------------------------------------------------------------- the Thread Inspector

  /**
   * Opens the inspector on a Twin event, an approval or a run (`twin_event_inspect`) and moves
   * focus into it. `notice` is a sentence over its thread (with Send anyway); focus goes back to
   * `opener` when it closes.
   */
  async function inspect(eventId, { notice = null, opener } = {}) {
    const prev = ui().inspector;
    const load = ++inspectLoads;
    // A follow-up belongs to its thread: another event's drawer opens without it.
    if (ui().text.followup && ui().text.followup.eventId !== eventId) delete ui().text.followup;
    // `shown`: the drawer is on screen already, so a redraw does not slide it in again.
    ui().inspector = {
      eventId, loading: true, answer: null, error: '', notice, shown: !!prev,
      opener: opener || (prev?.eventId === eventId && prev.opener) || `[data-action="inspect-event"][data-id="${quote(eventId)}"]`,
    };
    await show();
    if (load === inspectLoads && ui().inspector) ui().inspector.shown = true;
    try {
      const answer = await store.query('twin_event_inspect', { eventId });
      if (load !== inspectLoads || !ui().inspector) return;
      Object.assign(ui().inspector, { answer, loading: false });
    } catch (err) {
      if (load !== inspectLoads || !ui().inspector) return;
      Object.assign(ui().inspector, { error: messageOf(err), loading: false });
    }
    await show();
    focus(['.ws-drawer [data-action="close-inspector"]']);
  }

  /** Closes the inspector; focus goes back to what opened it (unless `restore` is false). */
  async function closeInspector({ restore = true } = {}) {
    const st = ui().inspector;
    if (!st) return false;
    ui().inspector = null;
    inspectLoads++;
    await show();
    if (restore && st.opener) focus([st.opener]);
    return true;
  }

  /** Escape closes the inspector (an open menu has closed first). True when it did. */
  async function key(ev) {
    // Escape typed in a terminal session (or composing text) is the terminal's, not the inspector's.
    if (ev.key !== 'Escape' || ev.isComposing || ev.keyCode === 229 || ev.target?.closest?.('.ws-term') || !ui().inspector) return false;
    ev.preventDefault();
    await closeInspector();
    return true;
  }

  /** Sends a follow-up from the inspector, checked against the thread as it was read. */
  async function sendFollowup(el) {
    const st = ui().inspector;
    if (!st) return undefined;
    const eventId = el.dataset.id || st.eventId;
    const typed = ui().text.followup;
    const body = typed?.eventId === eventId ? String(typed.text ?? '').trim() : '';
    if (!body) {
      st.notice = { message: 'Write the follow-up first.' };
      return show();
    }
    const seen = Number(el.dataset.inspectedAt);
    const data = { eventId, body, ...(el.dataset.inspectedAt && Number.isFinite(seen) ? { inspectedAt: seen } : {}), ...(el.dataset.force === 'true' ? { forceAfterReview: true } : {}) };
    // Nothing guards a forced follow-up natively: a second click while one is out sends nothing.
    const failed = await sendOnce(`followup:${eventId}`, () => mutate('twin_followup_send', data));
    if (failed === BUSY) return undefined;
    if (failed) {
      const err = failed;
      const message = messageOf(err);
      if (err?.code === 'conflict' && MOVED.test(message)) {
        // The thread moved: read it again, the sentence and Send anyway above it.
        return inspect(eventId, { notice: { message, force: { action: 'send-inspector-followup', id: eventId } }, opener: st.opener });
      }
      const channel = st.answer?.event?.channel || st.answer?.event?.targetKind;
      st.notice = { message, ...(err?.code === 'permission_required' ? { consent: SEND_CAP[channel] || 'chat_send' } : {}) };
      return show();
    }
    if (ui().text.followup?.eventId === eventId) delete ui().text.followup;
    st.notice = null;
    toast('Follow-up sent.', 'success');
    return show();
  }

  /**
   * Runs `send` unless the same send (`key`) is already on its way, with its buttons off (drawn
   * from state, so a redraw keeps them off) until it is done. Returns BUSY when it didn't run,
   * the error it failed with, or null.
   */
  async function sendOnce(key, send) {
    if (ui().sending[key]) return BUSY;
    ui().sending[key] = true;
    try {
      await show();
      await send();
      return null;
    } catch (err) {
      return err || new Error('The send failed.');
    } finally {
      delete ui().sending[key];
    }
  }

  // ---------------------------------------------------------------- approvals

  const approvalRecord = id => snap().records.find(r => r.kind === 'twin_approval' && r.id === id);
  const sendCapOf = d => SEND_CAP[d.dispatchTarget?.kind || d.targetKind || d.channel] || 'chat_send';
  /** Forgets an approval's typed lines, choice and sentence. */
  function forgetApproval(id) {
    const key = `approval:${id}`;
    delete ui().errors[key];
    delete ui().replyAll[id];
    for (const k of Object.keys(ui().text)) if (k.startsWith(`${key}:`)) delete ui().text[k];
  }

  /** A refused resolve: at the card, and for a moved thread also in the inspector with Send anyway. */
  async function approvalFailed(id, d, err, action) {
    const key = `approval:${id}`;
    const message = messageOf(err);
    if (err?.code === 'conflict' && MOVED.test(message)) {
      ui().errors[key] = { message, force: true };
      return inspect(id, { notice: { message, force: { action, id } } });
    }
    if (err?.code === 'permission_required') ui().errors[key] = { message, consent: sendCapOf(d) };
    else if (['conflict', 'validation', 'not_found'].includes(err?.code)) ui().errors[key] = { message };
    else throw err;
    return show();
  }

  /** Settles background `approve_send` claims once native updates or resolves `twin_approval`. */
  function settleApprovals(snapshot) {
    for (const [id, w] of watchingApprovals) {
      const rec = snapshot?.records?.find(r => r.kind === 'twin_approval' && r.id === id);
      const st = rec?.data?.status;
      const since = rec?.data?.dispatchedAt ?? rec?.data?.dispatchStartedAt;
      const stuck = st === 'dispatching' && since != null && Date.now() / 1000 - since > APPROVAL_STUCK_SECS;
      if (rec && st === 'dispatching' && !stuck) continue;
      if (rec && st === 'pending' && rec.updatedAt === w.beforeUpdatedAt && rec.data?.lastError === w.beforeLastError) continue;
      watchingApprovals.delete(id);
      w.note?.remove?.();
      if (rec && st === 'pending') {
        const raw = rec.data?.lastError;
        const err = typeof raw === 'string'
          ? { code: 'provider', message: raw }
          : (raw || { code: 'conflict', message: 'It was not sent. Review it again.' });
        toast(messageOf(err), 'error');
        approvalFailed(id, rec.data || w.d, err, 'approve-send').catch(unhandled => {
          ui().errors[`approval:${id}`] = { message: messageOf(unhandled) };
          show();
        });
        continue;
      }
      forgetApproval(id);
      if ((rec && st === 'unknown_outcome') || stuck) {
        toast(rec?.data?.outcomeNote || 'Connect could not tell whether it went out. Check Teams or Outlook before sending again.', 'error');
        continue;
      }
      const act = records(snapshot, 'twin_activity')
        .filter(r => r.data?.approvalId === id && r.data?.outcome !== 'held_for_approval')
        .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0))[0];
      if (!act || act.data?.outcome === 'approved_sent') {
        toast(`Sent to ${w.target}.`, 'success');
        if (hubOpen() && dock.visible().includes('auto-catchup')) loadDigest().catch(() => {});
      } else {
        toast(act.data?.holdReason || 'It was not sent. Check the Audit Log before sending again.', 'error');
      }
    }
  }

  /** Approve & send: the lines as edited (none of Claude's bracketed choices left), the reply-all
   *  choice for mail; `force` after the person reviewed a thread that moved. */
  async function approveSend(id, force) {
    const rec = approvalRecord(id);
    if (!rec) throw new Error('This approval has already been resolved.');
    const d = rec.data || {};
    if (d.status === 'dispatching') return undefined;
    const key = `approval:${id}`;
    const original = approvalLines(d);
    const lines = original.map((line, i) => ui().text[`${key}:${i}`] ?? line);
    const open = lines.flatMap((line, i) => unfinishedParts(line, original[i]));
    if (open.length) {
      ui().errors[key] = { message: `Choose or fill in ${open.join(', ')} before you send.` };
      return show();
    }
    const data = { approvalId: id, action: 'approve_send', editedMessages: lines };
    // A workflow outcome is always reply-all; native refuses the override (spec AC9).
    if (approvalIsMail(d) && !approvalOutcome(d) && ui().replyAll[id] !== undefined) data.replyAll = ui().replyAll[id];
    if (force) data.forceAfterReview = true;
    delete ui().errors[key];
    let result;
    const failed = await sendOnce(key, async () => {
      result = await mutate('twin_approval_resolve', data);
    });
    if (failed === BUSY) return undefined;
    if (failed) return approvalFailed(id, d, failed, 'approve-send');
    if (ui().inspector?.eventId === id) await closeInspector({ restore: false });
    if (result?.state === 'dispatching') {
      const target = d.targetLabel || 'the conversation';
      const note = toast(`Sending to ${target}…`, 'info');
      watchingApprovals.set(id, { target, d, note, beforeUpdatedAt: rec.updatedAt, beforeLastError: d.lastError });
      settleApprovals(snap());
      return show();
    }
    forgetApproval(id);
    toast(`Sent to ${d.targetLabel || 'the conversation'}.`, 'success');
    return show();
  }

  /** Dismiss, or Switch rule to draft-only (the reply becomes a draft and its rule drafts from now on). */
  async function resolveApproval(id, action) {
    const rec = approvalRecord(id);
    if (!rec) throw new Error('This approval has already been resolved.');
    if (rec.data?.status === 'dispatching') return undefined;
    const failed = await sendOnce(`approval:${id}`, () => mutate('twin_approval_resolve', { approvalId: id, action }));
    if (failed === BUSY) return undefined;
    if (failed) return approvalFailed(id, rec.data || {}, failed, null);
    forgetApproval(id);
    if (ui().inspector?.eventId === id) await closeInspector({ restore: false });
    const interrupted = rec.data?.status === 'unknown_outcome';
    const workflow = String(rec.data?.ruleId || '').startsWith('workflow:');
    toast(action === 'dismiss' ? (interrupted ? 'Dismissed.' : 'Dismissed. Nothing was sent.')
      : workflow ? 'Kept as a draft in your Inbox; the automation no longer sends on its own.' : 'Kept as a draft in your Inbox; its rule drafts from now on.', 'success');
    return show();
  }

  /** Opens the hub on an approval, its first line focused (Today's card, a notification). */
  async function openApproval(id) {
    await route('automations', 'catchup');
    focus([`[data-keep="approval:${quote(id)}:0"]`, `[data-approval="${quote(id)}"] [data-action="approve-send"]`]);
  }

  // ---------------------------------------------------------------- the catch-up

  async function refreshDigest() {
    const digest = ui().digest;
    if (!digest.data || digest.error) return loadDigest();
    // The same counter as `loadDigest`: a period chosen meanwhile wins and this answer is dropped.
    const load = ++digestLoads;
    digest.refreshing = true;
    await show();
    try {
      const data = await mutate('twin_digest', { period: digest.period, refresh: true });
      if (load === digestLoads) digest.data = data;
    } finally {
      digest.refreshing = false;
      await show();
    }
    return undefined;
  }

  // ---------------------------------------------------------------- reports

  async function openReport(runId) {
    ui().report = runId;
    return route('automations', 'reports');
  }

  /** The report's suggested tasks that aren't in Tasks yet, added as yours; a second click while
   *  they are on their way adds nothing. */
  async function promoteReportTasks(id) {
    const run = reportRuns(snap(), ui().runs.items || []).find(r => r.id === id);
    if (!run) throw new Error('This report is no longer available.');
    const name = automation(run.data.automationId)?.data.name || run.data.automationName || 'Workflow';
    const pending = reportTasks(snap(), run).tasks.filter(t => !t.inTasks);
    if (!pending.length) return toast('These tasks are already in Tasks.', 'info');
    const failed = await sendOnce(`report-tasks:${id}`, async () => {
      for (const t of pending) {
        await saveTask({ mutate }, null, { text: t.title, status: 'todo', owner: 'You', log: `Created by workflow "${name}"`, ...(t.due ? { due: t.due } : {}) });
      }
    });
    if (failed === BUSY) return undefined;
    if (failed) throw failed;
    return toast(`${pending.length} task${pending.length === 1 ? '' : 's'} added to Tasks.`, 'success');
  }

  // ---------------------------------------------------------------- communication rules

  const ruleOf = id => commRules(snap()).find(r => r.id === id);

  /** Saves a whole rule; a sentence from native stays at the rule. */
  async function saveRule(data, { revert } = {}) {
    const key = `rule:${data.id}`;
    delete ui().errors[key];
    try {
      await mutate('comm_rule_save', data);
    } catch (err) {
      revert?.();
      if (!['validation', 'invalid_input', 'conflict', 'not_found'].includes(err?.code)) throw err;
      ui().errors[key] = { message: messageOf(err) };
    }
    return show();
  }

  /** One field of a rule changed (a select, a number, the topics): the rule with that change. */
  async function ruleField(el) {
    const rule = ruleOf(el.dataset.id);
    if (!rule) throw new Error('This rule no longer exists. Refresh and try again.');
    const field = el.dataset.field;
    let value = el.value;
    if (field === 'settleSecs' || field === 'confidenceThreshold') {
      value = Number(String(el.value).replace(',', '.'));
      if (!String(el.value).trim() || !Number.isFinite(value)) {
        ui().errors[`rule:${rule.id}`] = { message: field === 'settleSecs' ? 'Enter the settle time in seconds, from 15 to 300.' : 'Enter a confidence between 0.50 and 1.00.' };
        return show();
      }
    }
    if (field === 'topics') value = splitList(el.value);
    if (field === 'mode' && value === 'auto' && rule.mode !== 'auto') {
      // Sending on the person's behalf waits for their answer; the select shows the old mode until then.
      el.value = rule.mode;
      return confirmAutoReply(rule.label || rule.targetRef, rule.confidenceThreshold, () => saveRule({ ...ruleToSave(rule), mode: 'auto' }));
    }
    return saveRule({ ...ruleToSave(rule), [field]: value });
  }

  /**
   * Asks before a rule replies on its own: what it sends, what still waits, and, while auto-replies
   * are paused for every rule, that this turns them on (naming the other rules that start sending).
   * `save` stores the rule; on Cancel nothing changes.
   */
  function confirmAutoReply(name, threshold, save) {
    const s = snap();
    const armed = autopilotArmed(s);
    const others = commRules(s).filter(r => r.enabled && r.mode === 'auto').length;
    const sure = Math.round((Number.isFinite(threshold) ? threshold : 0.85) * 100);
    const paused = armed ? '' : ` Auto-replies are paused for every rule now, so this turns them on${others ? `: ${others === 1 ? '1 other rule' : `${others} other rules`} set to Auto-reply will start sending too` : ''}.`;
    return confirmModal({
      title: `Let your Twin reply on its own in “${name}”?`,
      text: `It sends replies as you when it is at least ${sure}% sure. Replies with risk flags, lower confidence or a newer message in the conversation still wait for you in Approvals & Catch-up. You can pause all auto-replies at the top of Automations.${paused}`,
      confirm: 'Turn on auto-reply',
      onConfirm: async () => {
        await save();
        if (!armed) await mutate('autopilot_set', { armed: true });
        toast(`Auto-reply on for “${name}”.`, 'success');
      },
    });
  }

  function confirmRuleDelete(id) {
    const rule = ruleOf(id);
    if (!rule) return undefined;
    return confirmModal({
      title: `Delete the rule for “${rule.label || rule.targetRef}”?`,
      text: 'Your Twin then treats this conversation by your other rules. Replies it sent stay sent.',
      confirm: 'Delete rule', variant: 'danger', initialFocus: 'cancel',
      onConfirm: async () => {
        await mutate('comm_rule_delete', { id });
        delete ui().errors[`rule:${id}`];
        toast('Rule deleted.', 'success');
      },
    });
  }

  /**
   * The Inbox pill (spec 5.4): `mode` for the conversation of message `id`, saved as the Rules tab
   * saves a rule (`comm_rule_save`). Its own rule changes, or a rule for just this conversation is
   * added; the mode it already has writes nothing. A refusal goes to app.js, which shows it.
   */
  async function conversationMode(id, mode) {
    const s = snap();
    const message = s.records.find(r => r.kind === 'message' && r.id === id);
    if (!message) throw new Error('This conversation is no longer in Connect. Refresh and try again.');
    const rule = ruleForConversation(s, message);
    if ((rule?.mode ?? 'off') === mode) return undefined;
    const data = conversationRuleSave(s, message, mode);
    if (!data) throw new Error('Your Twin cannot answer this conversation.');
    if (mode === 'auto') {
      // A mail rule names the sender: all their mail, not this thread alone.
      const label = `${data.targetKind === 'mail' ? 'mail from ' : ''}${data.label || data.targetRef}`;
      return confirmAutoReply(label, data.confidenceThreshold ?? rule?.confidenceThreshold, () => mutate('comm_rule_save', data));
    }
    await mutate('comm_rule_save', data);
    const name = `${data.targetKind === 'mail' ? 'mail from ' : ''}“${data.label || data.targetRef}”`;
    toast(mode === 'draft' ? `Auto-draft on for ${name}. Your Twin prepares replies here for you to send.` : `Reply Twin off for ${name}.`, 'success');
    return undefined;
  }

  /** Inspector → Tune rule / playbook (and every other link to a tab): the drawer closes. */
  async function openTab(el) {
    const tab = hubTab(el.dataset.tab);
    const rule = el.dataset.rule;
    if (ui().inspector) await closeInspector({ restore: false });
    if (rule) Object.assign(ui(), { rule, ruleFilter: 'all' });
    await route('automations', tab);
    if (!rule) return;
    focus([`[data-action="automation-rule-toggle"][data-id="${quote(rule)}"]`]);
    later(() => {
      if (ui().rule !== rule) return;
      ui().rule = null;
      show();
    }, HIGHLIGHT_MS);
  }

  /** The new rule dialog's body again, from its own form (the kind or "Reply when" changed). */
  function refreshRuleForm(form, change = {}) {
    const body = form?.querySelector?.('#rule-form');
    if (!body || !ruleDialog) return;
    const fd = new FormData(form);
    const draft = ruleDialog.draft;
    const now = ruleDraft(fd, { s: snap() });
    // A new kind takes its own target and its own default for when to reply.
    const kindChanged = now.targetKind !== draft.targetKind;
    Object.assign(draft, {
      targetKind: now.targetKind, label: String(fd.get('rule-label') || ''), mode: now.mode, playbook: now.playbook,
      topics: splitList(fd.get('rule-topics')),
      targetRef: kindChanged ? undefined : now.targetRef || draft.targetRef,
      relevance: kindChanged ? undefined : now.relevance,
      channelError: kindChanged ? null : draft.channelError,
    }, change);
    // The control just changed is replaced: focus goes back to its new copy.
    const focused = form.ownerDocument.activeElement;
    const selector = focused && body.contains(focused) ? controlSelector(focused) : null;
    body.innerHTML = ruleForm(draft, { s: snap(), pack: ui().pack.data, playbooks: ui().playbooks.data });
    if (selector) soleMatch(body, selector)?.focus({ preventScroll: true });
  }

  function openNewRule() {
    if (unread(ui().pack)) loadPack().catch(() => {});
    loadPlugins().catch(() => {});
    ruleDialog = { draft: { targetKind: 'dm' } };
    return openModal({
      title: 'New communication rule',
      subtitle: 'How your Twin treats one chat, channel or sender.',
      body: `<div class="ws-auto2-rule-dialog" id="rule-form">${ruleForm(ruleDialog.draft, { s: snap(), pack: ui().pack.data, playbooks: ui().playbooks.data })}</div>`,
      submit: 'Add rule',
      onClose: () => { ruleDialog = null; },
      onSubmit: async form => {
        const data = ruleDraft(form, { s: snap() });
        if (!data.targetRef) throw new Error(data.targetKind === 'mail' ? 'Enter an address or a domain such as @example.com.' : 'Choose the chat or channel this rule is for.');
        // One rule per chat, channel or sender: a second would only compete with the first.
        const taken = ruleForTarget(snap(), data.targetKind, data.targetRef);
        if (taken) throw new Error(`“${taken.label || data.label || data.targetRef}” has a rule already. Change it in the rules list.`);
        // Auto-reply sends as the person: the rule starts as Auto-draft and asks before it sends.
        const auto = data.mode === 'auto';
        const result = await mutate('comm_rule_save', auto ? { ...data, mode: 'draft' } : data);
        ruleDialog = null;
        toast(`Rule added for “${data.label || data.targetRef}”.`, 'success');
        // Native answers with the saved rule (its id and defaults) before the next snapshot lands.
        const saved = auto && (result?.rule ? { ...result.rule, id: result.id } : ruleForTarget(snap(), data.targetKind, data.targetRef));
        if (saved?.id) later(() => confirmAutoReply(saved.label || saved.targetRef, saved.confidenceThreshold, () => mutate('comm_rule_save', { ...ruleToSave(saved), mode: 'auto' })), 0);
        return undefined;
      },
    });
  }

  /** Lists the Teams channels (`sources_more`) for the new rule dialog; a refusal offers access. */
  async function loadChannels(form) {
    if (!ruleDialog) ruleDialog = { draft: { targetKind: 'channel' } };
    const draft = ruleDialog.draft;
    Object.assign(draft, { targetKind: 'channel', channelsLoading: true, channelError: null });
    refreshRuleForm(form, { channelsLoading: true });
    draft.channelError = await refreshChannels(mutate);
    draft.channelsLoading = false;
    refreshRuleForm(form, { channelsLoading: false, channelError: draft.channelError });
  }

  // ---------------------------------------------------------------- Autopilot

  function autopilot(el) {
    if (el.checked) {
      // Turning auto-replies on sends on the person's behalf: the switch waits for the answer.
      el.checked = false;
      const auto = commRules(snap()).filter(r => r.enabled && r.mode === 'auto');
      const names = auto.slice(0, 3).map(r => `“${r.label || r.targetRef}”`).join(', ') + (auto.length > 3 ? ` and ${auto.length - 3} more` : '');
      return confirmModal({
        title: 'Turn auto-replies on?',
        text: auto.length
          ? `Only rules whose Mode is Auto-reply send on their own: ${names}. They send confident answers as you; replies with risk flags, lower confidence or a newer message in the conversation still wait for you. Every other rule keeps drafting.`
          : 'No rule is set to Auto-reply yet, so nothing is sent until you set one rule’s Mode to Auto-reply. Every other rule keeps drafting.',
        confirm: 'Turn on',
        onConfirm: async () => {
          await mutate('autopilot_set', { armed: true });
          toast('Auto-replies on.', 'success');
        },
      });
    }
    return mutate('autopilot_set', { armed: false })
      .then(() => toast('Auto-replies paused. Every rule prepares drafts for you.', 'success'))
      .catch(err => { el.checked = true; throw err; });
  }

  // ---------------------------------------------------------------- the reply skill

  /** A change to the reply skill (`skill_*`): the skill is read again after it. */
  async function packChange(op, data, { errorKey, done } = {}) {
    if (errorKey) delete ui().errors[errorKey];
    let result;
    try {
      result = await mutate(op, data);
    } catch (err) {
      if (!errorKey) throw err;
      ui().errors[errorKey] = { message: messageOf(err) };
      return show();
    }
    if (result?.pack) ui().pack.data = result.pack;
    done?.(result);
    await loadPack();
    return result;
  }

  async function savePlaybook(slug) {
    const key = `playbook:${slug}`;
    const current = ui().pack.data?.playbooks?.find(p => p.slug === slug);
    const markdown = ui().text[key] ?? current?.markdown ?? '';
    return packChange('skill_playbook_save', { slug, markdown }, {
      errorKey: key,
      done: () => { delete ui().text[key]; toast('Playbook saved.', 'success'); },
    });
  }

  async function saveContext(name) {
    const key = `context:${name}`;
    const current = ui().pack.data?.contextFiles?.find(c => c.key === name);
    const markdown = ui().text[key] ?? current?.markdown ?? '';
    return packChange('skill_context_save', { key: name, markdown }, {
      errorKey: key,
      done: () => { delete ui().text[key]; toast('Saved.', 'success'); },
    });
  }

  /** Learn my voice: which playbook and which sent messages, then the playbook Claude wrote to review. */
  function openLearn() {
    return openModal({
      title: 'Learn my voice',
      subtitle: 'Claude reads messages you sent and writes a playbook for you to review.',
      body: learnForm(ui().pack.data),
      submit: 'Read my messages',
      onSubmit: async (form, dialog) => {
        const slug = String(form.get('learn-slug') || '').trim();
        if (!SLUG.test(slug)) throw new Error(`Invalid playbook slug "${slug}": use lowercase letters, digits, or hyphens.`);
        const scopeKind = String(form.get('learn-scope') || 'auto');
        const targetRef = String(form.get('learn-target') || '').trim() || '*';
        const answer = await store.query('skill_learn_voice', { slug, scopeKind, targetRef });
        dialog?.close?.();
        openLearnReview({ ...answer, slug: answer?.slug || slug });
        return undefined;
      },
    });
  }

  function openLearnReview(answer) {
    const { slug } = answer;
    return openModal({
      title: `Review the “${slug}” playbook`,
      subtitle: 'Saved to your reply skill. Your Twin uses it for the rules that name it, or when it fits best.',
      body: learnReview(answer),
      submit: 'Save playbook',
      size: 'lg',
      onSubmit: async form => {
        const markdown = String(form.get('learn-markdown') ?? '');
        await packChange('skill_playbook_save', { slug, markdown }, {
          done: () => {
            ui().playbook = slug;
            delete ui().text[`playbook:${slug}`];
            toast(`Playbook “${slug}” saved.`, 'success');
          },
        });
        return undefined;
      },
    });
  }

  async function addFolder() {
    const path = await pickFolder();
    if (!path) return undefined;
    return packChange('skill_ref_folder_add', { path });
  }

  // ---------------------------------------------------------------- actions

  /** Lists the Teams channels again for the flow editor and draws it with them (or the refusal). */
  async function refreshEditorChannels(form) {
    editorChannels = { loading: true, error: null };
    refreshEditor(form);
    editorChannels = { loading: false, error: await refreshChannels(mutate) };
    return refreshEditor(form);
  }

  /** A name rule's text typed: only that rule's match preview is drawn again, so the caret stays. */
  function channelRuleTyped(el) {
    const form = el.closest?.('form');
    const preview = form?.querySelector(`[data-rule-preview="${el.dataset.channelRule}"]`);
    if (preview) preview.innerHTML = channelRulePreviewAt(editorDraft(formDataOf(form)), Number(el.dataset.channelRule), channelContext(snap(), editorChannels));
    return true;
  }

  /** The text a control holds, kept across renders: `data-keep` fields and the inspector's follow-up. */
  function input(el) {
    if (el?.dataset?.channelRule !== undefined) return channelRuleTyped(el);
    const keep = el?.dataset?.keep;
    if (keep) {
      ui().text[keep] = el.value;
      return true;
    }
    if (el?.id === 'inspector-followup') {
      const eventId = ui().inspector?.eventId;
      if (eventId) ui().text.followup = { eventId, text: el.value };
      return true;
    }
    return false;
  }

  /** The id of the saved flow made from template `templateId` when there is exactly one, else '' (the editor asks). */
  const linkedFlow = templateId => {
    const found = automationList(snap()).filter(r => r.data.templateId === templateId);
    return found.length === 1 ? found[0].data.id : '';
  };

  /** The `automation*`, `run-*` and `HUB_ACTIONS` actions. `el` is the control (its dataset, value, checked). */
  async function handle(action, el) {
    const id = el.dataset?.id;
    // A ⋯ menu (and "+ Add step") closes once its item is chosen; a step's More options stays open.
    const fold = el.closest?.('details');
    if (!fold?.classList?.contains?.('ws-auto-more')) fold?.removeAttribute?.('open');
    const runs = ui().runs;
    const force = el.dataset?.force === 'true';
    if (!workflowsOn(snap()) && (OPENS_WORKFLOWS.has(action) || (action === 'automations-tab' && ['workflows', 'reports'].includes(hubTab(el.dataset.tab))))) {
      return toast('Workflows are off. Turn them on in Settings › General.', 'info');
    }
    switch (action) {
      // The section tab of that page tab (`runs` is `auto-runs` …), wherever it sits.
      case 'automations-tab': return openTab(el);
      case 'twin-rule-mode': return conversationMode(id, el.dataset.mode);
      case 'automation-new': return openEditor(newAutomationDraft(), { describe: true });
      case 'automation-template': {
        const template = WORKFLOW_TEMPLATES.find(t => t.id === id) || TEMPLATES.find(t => t.id === id);
        if (!template) return undefined;
        const draft = templateDraft(template);
        // A briefing's flow sections are linked once, here: the one saved flow of that template, else the editor asks.
        if (Array.isArray(draft.briefing)) draft.briefing = draft.briefing.map(x => (x.source.startsWith('flow:') ? { ...x, source: `flow:${linkedFlow(x.source.slice(5))}` } : x));
        // A template's checks are a named set: made on first use, found by name after (native).
        if (template.checkSet) {
          const saved = await mutate('check_set_save', { ...template.checkSet, reuseByName: true });
          draft.libraryChecks = [...draft.libraryChecks, { set: saved.record.id }];
        }
        return openEditor(draft, { title: template.id === 'custom' ? 'New workflow / report' : `New workflow: ${template.name}`, describe: template.id === 'custom' });
      }
      case 'automation-copy-set': {
        const form = el.closest('form');
        if (!form) return undefined;
        const current = editorDraft(formDataOf(form));
        return refreshEditor(form, { libraryChecks: detachSet(current.libraryChecks, Number(el.dataset.index), checkSetsOf(snap())) });
      }
      case 'automation-edit-set': {
        // The set's checks open inline; "Save changes to the set" writes them back under its id.
        const form = el.closest('form');
        if (!form) return undefined;
        const current = editorDraft(formDataOf(form));
        const entry = current.libraryChecks[Number(el.dataset.index)];
        const saved = checkSetsOf(snap())?.find(x => x.id === entry?.set);
        if (!saved) return undefined;
        editorState.editingSet = { id: saved.id, name: saved.name };
        return refreshEditor(form, { libraryChecks: detachSet(current.libraryChecks, Number(el.dataset.index), checkSetsOf(snap())) });
      }
      case 'automation-save-set': {
        // The inline checks become a named set (or, while one is edited, that set again), and
        // the workflow references it in their place.
        const form = el.closest('form');
        if (!form) return undefined;
        const current = editorDraft(formDataOf(form));
        const editing = editorState.editingSet;
        const name = String(formDataOf(form).get('auto-lib-set-name') ?? '').trim();
        const saved = await mutate('check_set_save', { ...(editing ? { id: editing.id } : {}), name, checks: librarySetChecks(current.libraryChecks) });
        editorState.editingSet = null;
        toast(editing ? 'Check set changed.' : 'Check set saved.', 'success');
        const sets = current.libraryChecks.filter(c => c && 'set' in c && c.set !== saved.record.id);
        return refreshEditor(form, { libraryChecks: [...sets, { set: saved.record.id }] });
      }
      case 'automation-delete-set': {
        const saved = checkSetsOf(snap())?.find(x => x.id === id);
        return confirmModal({
          title: `Delete the set “${saved?.name || id}”?`,
          text: 'Workflows that use it must drop it first; native refuses while any does.',
          confirm: 'Delete set', variant: 'danger', initialFocus: 'cancel',
          onConfirm: async () => { await mutate('check_set_delete', { id }); toast('Check set deleted.', 'success'); },
        });
      }
      case 'automation-edit': {
        const rec = automation(id);
        if (!rec) throw missing();
        return openEditor(draftFromAutomation({ ...rec.data, id: rec.id }));
      }
      case 'automation-duplicate': return duplicate(id);
      case 'automation-delete': return confirmDelete(id);
      case 'automation-toggle': {
        // A workflow that would show nothing is not turned on; turning off is always allowed.
        const rec = el.checked && automation(id);
        const why = rec ? turnOnBlock({ ...rec.data, id }, channelContext(snap())) : '';
        if (why) {
          el.checked = false;
          return toast(`“${rec.data.name}” stays off. ${why}`, 'error');
        }
        return mutate('automation_toggle', { id, enabled: el.checked }).catch(err => { el.checked = !el.checked; throw err; });
      }
      case 'automation-run': return runNow(id);
      case 'automation-save-run': {
        // The button is no submit button (Enter keeps saving only): the flag tells the submit.
        const form = el.closest('form');
        editorState.runAfterSave = true;
        return form?.requestSubmit();
      }
      case 'automation-turn': {
        const form = el.closest('form');
        if (editorState.busy || editorState.saving) return undefined;
        editorState.turn = !editorDraft(formDataOf(form)).enabled;
        return form?.requestSubmit();
      }
      case 'automation-choose':
        if (!(await ensureClaudeChoice())) return undefined;
        return runNow(id);
      case 'automation-runs-of':
        Object.assign(runs, { filter: id || '', items: null, next: null, expanded: [] });
        return route('automations', 'runs');
      case 'automation-open-run': return openRun(id, el.dataset.automation);
      case 'automation-runs-filter':
        Object.assign(runs, { filter: el.value, items: null, next: null, expanded: [] });
        await render();
        return loadRuns();
      case 'automation-runs-refresh': return loadRuns();
      case 'automation-runs-more': return loadRuns({ more: true });
      case 'run-toggle':
        runs.expanded = runs.expanded.includes(id) ? runs.expanded.filter(x => x !== id) : [...runs.expanded, id];
        return render();
      case 'run-copy': {
        const run = runs.items?.find(r => r.id === id) || snap().records.find(r => r.kind === 'automation_run' && r.id === id);
        try {
          await writeText(outputText(run));
          return toast('Output copied.', 'success');
        } catch {
          return toast('Could not copy. Select the text and copy it.', 'error');
        }
      }
      case 'run-link': return store.query('open_source', { kind: 'automation_run', id, link: Number(el.dataset.link) });
      // Inside the editor: the family, the event, the profile, the report or the reply changed.
      case 'automation-kind': {
        const form = el.closest('form');
        refreshEditor(form, { family: el.dataset.kind });
        return form?.querySelector(`[data-action="automation-kind"][data-kind="${el.dataset.kind}"]`)?.focus();
      }
      case 'automation-form': return refreshEditor(el.closest('form'));
      // The setup screen: Advanced and back, a setting's own editor, the time limit and the alerts.
      case 'automation-view': return showView(el.closest('form'), el.dataset.view, el.dataset.step);
      case 'automation-test-run': return runTest(el.closest('form'), el.dataset.id);
      case 'automation-test-stop': return stopTest(el.closest('form'));
      case 'automation-setup-open': {
        const form = el.closest('form');
        const { part } = el.dataset;
        Object.assign(editorState, { open: editorState.open === part ? '' : part, find: '', teamError: '' });
        refreshEditor(form);
        return form.querySelector(`#auto-setup-${part}-open`)?.focus?.({ preventScroll: true });
      }
      // "Not a client question" on a waiting conversation, and its Undo: the row moves, so the title takes the focus.
      case 'automation-setup-aside': {
        const form = el.closest('form');
        const { track } = editorDraft(formDataOf(form));
        const { key, at, undo } = el.dataset;
        const body = track && changeTrack(form, { setAside: withAside(track, { key, at }, !!undo).setAside });
        form.querySelector('#auto-preview-title')?.focus?.({ preventScroll: true });
        return body;
      }
      case 'automation-preview-refresh': return loadPreview(el.closest('form'), { refresh: true });
      case 'automation-setup-limit': return changeTrack(el.closest('form'), { limitMins: el.dataset.mins });
      case 'automation-setup-person': {
        const form = el.closest('form');
        const { id: userId, address, card } = el.dataset;
        const body = togglePerson(form, userId ? { userId, name: el.dataset.name } : { address });
        // A chip goes with its person: the focus moves to the button that adds them.
        if (!card) form.querySelector(el.dataset.ask ? '#auto-preview-title' : '#auto-setup-team-open')?.focus?.({ preventScroll: true });
        return body;
      }
      case 'automation-setup-alerts': return changeTrack(el.closest('form'), { alertsOff: !el.checked });
      // The panel's rail and Previous / Next under the form.
      // The rail's arrow keys focus the option before they pick it (`openPanel`): focus-visible.
      case 'automation-select-step': return selectStep(el.closest('form'), el.dataset.step, { keyboard: !!el.matches?.(':focus-visible'), only: el.dataset.only });
      case 'automation-step-prev': return stepBy(el.closest('form'), -1);
      case 'automation-step-next': return stepBy(el.closest('form'), 1);
      case 'automation-next-problem': return nextProblem(el.closest('form'));
      case 'automation-build': {
        const form = el.closest('form');
        return form && buildSteps(form);
      }
      // "✦ Help me write" beside Decide instructions, an outcome's "When it applies" and its
      // reply instruction (`el.dataset.kind`, `el.dataset.outcome` for an outcome field).
      case 'automation-help': {
        const form = el.closest('form');
        return form && helpWrite(form, el.dataset.kind, el.dataset.outcome || '');
      }
      case 'automation-help-accept': {
        const form = el.closest('form');
        return form && helpResolve(form, el.dataset.kind, el.dataset.outcome || '', true);
      }
      case 'automation-help-keep': {
        const form = el.closest('form');
        return form && helpResolve(form, el.dataset.kind, el.dataset.outcome || '', false);
      }
      // The step pipeline: "+ Add step" (Outcomes adds its first card), and an outcome card added or removed.
      case 'automation-add-step': {
        const form = el.closest('form');
        const { step } = el.dataset;
        if (!form) return undefined;
        // The step added is the one to fill in, so it opens.
        editorState.selected = step;
        if (step === 'outcomes') return refreshEditor(form, withOutcomeAdded(editorDraft(formDataOf(form))), { keepPane: false });
        if (step === 'briefing') return refreshEditor(form, withSectionAdded({ ...editorDraft(formDataOf(form)), briefing: [] }), { keepPane: false });
        editorState.added.add(step);
        return refreshEditor(form, {}, { keepPane: false });
      }
      // The Track step: a stage added, moved or removed, or the whole step taken away.
      case 'automation-add-stage': {
        const form = el.closest('form');
        return form && refreshEditor(form, withStageAdded(editorDraft(formDataOf(form))));
      }
      case 'automation-stage-up': case 'automation-stage-down': {
        const form = el.closest('form');
        return form && refreshEditor(form, withStageMoved(editorDraft(formDataOf(form)), Number(el.dataset.index), action === 'automation-stage-up' ? -1 : 1));
      }
      case 'automation-remove-stage': {
        const form = el.closest('form');
        const track = form && editorDraft(formDataOf(form)).track;
        if (!track) return undefined;
        return refreshEditor(form, { track: { ...track, stages: track.stages.filter((_, i) => i !== Number(el.dataset.index)) } });
      }
      case 'automation-remove-track': {
        const form = el.closest('form');
        if (!form) return undefined;
        editorState.added.delete('track');
        return refreshEditor(form, { track: null });
      }
      // The Briefing step: a section added, moved or removed, or the whole step taken away.
      case 'automation-brief-add': {
        const form = el.closest('form');
        return form && refreshEditor(form, withSectionAdded(editorDraft(formDataOf(form))));
      }
      case 'automation-brief-up': case 'automation-brief-down': {
        const form = el.closest('form');
        return form && refreshEditor(form, withSectionMoved(editorDraft(formDataOf(form)), Number(el.dataset.index), action === 'automation-brief-up' ? -1 : 1));
      }
      case 'automation-brief-remove': {
        const form = el.closest('form');
        if (!form) return undefined;
        const index = Number(el.dataset.index);
        return refreshEditor(form, { briefing: editorDraft(formDataOf(form)).briefing.filter((_, i) => i !== index) });
      }
      case 'automation-remove-briefing': {
        const form = el.closest('form');
        return form && refreshEditor(form, { briefing: null });
      }
      case 'automation-add-outcome': {
        const form = el.closest('form');
        return form && refreshEditor(form, withOutcomeAdded(editorDraft(formDataOf(form))));
      }
      // "When sending replies" writes every outcome that sends; one that approves a request always waits.
      case 'automation-sending': {
        const form = el.closest('form');
        if (!form) return null;
        const mode = el.value;
        if (mode !== 'ask_approval' && mode !== 'auto_confident') return refreshEditor(form);
        const draft = editorDraft(formDataOf(form));
        return refreshEditor(form, { outcomes: draft.outcomes.map(o => (o.approvesRequest ? o : { ...o, sendMode: mode })) });
      }
      case 'automation-remove-outcome': {
        const form = el.closest('form');
        if (!form) return undefined;
        const index = Number(el.dataset.index);
        // Build's hints name an outcome by its place: the removed one's go, the later ones' move up.
        editorState.unresolved = editorState.unresolved
          .filter(u => u.field !== 'outcomes' || u.index !== index)
          .map(u => (u.field === 'outcomes' && u.index > index ? { ...u, index: u.index - 1 } : u));
        return refreshEditor(form, { outcomes: editorDraft(formDataOf(form)).outcomes.filter((_, i) => i !== index) });
      }

      // The Match step's channels: a name rule added or removed, and the channel list refreshed.
      case 'automation-channel-rule-add': {
        const form = el.closest('form');
        if (!form) return undefined;
        const current = editorDraft(formDataOf(form));
        return refreshEditor(form, { channelPatterns: [...current.channelPatterns, { teams: [], match: 'contains', text: '' }] });
      }
      case 'automation-channel-rule-remove': {
        const form = el.closest('form');
        if (!form) return undefined;
        const index = Number(el.dataset.index);
        return refreshEditor(form, { channelPatterns: editorDraft(formDataOf(form)).channelPatterns.filter((_, i) => i !== index) });
      }
      case 'automation-channels-refresh': {
        const form = el.closest('form');
        return form && refreshEditorChannels(form);
      }

      // The heading.
      case 'automation-autopilot': return autopilot(el);
      case 'open-new-rule': return openNewRule();

      // Approvals & Catch-up.
      case 'approve-send': return approveSend(id, force);
      case 'dismiss-approval': return resolveApproval(id, 'dismiss');
      case 'downgrade-rule': return resolveApproval(id, 'draft_only');
      case 'automation-reply-all':
        ui().replyAll[id] = el.value === 'all';
        return undefined;
      case 'automation-consent': return connect([el.dataset.cap]);
      case 'automation-digest-period':
        Object.assign(ui().digest, { period: el.value, data: null, error: '' });
        await show();
        // The render read the new period already (`follow`) when the catch-up is in view.
        return ui().digest.loading || ui().digest.data ? undefined : loadDigest();
      case 'automation-digest-refresh': return refreshDigest();

      // Reports & Briefings.
      case 'select-report':
        ui().report = id;
        return show();
      case 'open-report': return openReport(id);
      case 'promote-report-tasks': return promoteReportTasks(id);

      // Communication Rules.
      case 'rule-field': return ruleField(el);
      case 'automation-rule-toggle': {
        const rule = ruleOf(id);
        if (!rule) throw new Error('This rule no longer exists. Refresh and try again.');
        return saveRule({ ...ruleToSave(rule), enabled: el.checked }, { revert: () => { el.checked = !el.checked; } });
      }
      case 'automation-rule-delete': return confirmRuleDelete(id);
      case 'automation-rule-filter':
        ui().ruleFilter = el.dataset.value || 'all';
        return show();
      case 'automation-rule-form': return refreshRuleForm(el.closest('form'));
      case 'automation-load-channels': return loadChannels(el.closest?.('form'));

      // Voice & Knowledge.
      case 'open-learn-style': return openLearn();
      case 'automation-pick-playbook':
        ui().playbook = el.dataset.slug;
        return show();
      case 'save-playbook': return savePlaybook(el.dataset.slug);
      case 'save-standalone': return saveContext(el.dataset.key);
      case 'automation-ref-add': return addFolder();
      case 'automation-ref-remove': return packChange('skill_ref_folder_add', { path: el.dataset.path, remove: true });
      case 'automation-pack-sync':
        return packChange('skill_ref_folder_add', { syncClaudeHome: !!el.checked }).catch(err => { el.checked = !el.checked; throw err; });
      case 'automation-pack-create': return packChange('skill_ref_folder_add', { mode: 'standalone', scaffoldStandalone: true });
      case 'automation-pack-vault': return packChange('skill_ref_folder_add', { mode: 'knowledge_vault', vaultRoot: el.dataset.path });
      case 'automation-pack-reload': return loadPack();

      // Audit Log and the inspector.
      case 'automation-log-filter':
        ui().logFilter = el.value || 'all';
        return show();
      case 'inspect-event': return inspect(id);
      case 'close-inspector': return closeInspector();
      case 'send-inspector-followup': return sendFollowup(el);
      default: return undefined;
    }
  }

  return {
    loadRuns, snapshotChanged, follow, runNow, duplicate, confirmDelete, save, openEditor, openRun, handle, runLogOpen,
    input, onEditorInput, key, inspect, closeInspector, openReport, openApproval, ruleFormState: () => ruleDialog?.draft || null,
    // The open editor's panel state (`newEditorState`): its selected step and what the redraw keeps.
    editor: () => editorState,
  };
}
