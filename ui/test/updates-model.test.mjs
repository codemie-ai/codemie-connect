// Update items for Inbox → Decisions and the Settings dot (spec §6.3): derived from the update state
// Rust keeps (`UpdatesView`, times in seconds) and the CodeMie state, never stored.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { updateItems, decisionCount, failureText, isNewer, laterUntil, newerApp, cliFacts, agentUpdates, cliBusyText, updatesSignature } from '../workspace/updates-model.js';
import { emptyCodemie, attention } from '../workspace/codemie/model.js';

const NOW = 1_800_000_100_000;
const SEC = NOW / 1000;
const DAY = 24 * 60 * 60;

function view(over = {}) {
  return {
    app: { current: '3.0.0', latest: '3.0.0', url: null, notes: null, checkedAt: SEC - 60, error: null },
    cli: { current: '0.17.6', latest: '0.17.6', own: false, updatedFrom: null, updatedAt: null, checkedAt: SEC - 60, error: null },
    checkedAt: SEC - 60, attemptedAt: SEC - 60, failures: 0, lastError: null, deferred: {}, checking: false,
    nextCheckAt: SEC + 6 * 3600, installable: true,
    ...over,
  };
}

function cmWith({ version = '0.17.6', agents = [], shadowed = null, profiles = [{ name: 'work', provider: 'ai-run-sso' }] } = {}) {
  const cm = emptyCodemie();
  cm.loaded = true;
  cm.profiles = profiles;
  cm.runtime = { ...cm.runtime, state: 'ready', version, shadowed };
  cm.agents = [{ name: 'CodeMie Code', command: 'codemie-code', installed: true, version: '0.0.47', updateAvailable: false }, ...agents];
  return cm;
}

const agent = (command, name, extra = {}) => ({ name, command, installed: true, version: '1.0.0', description: '', updateAvailable: false, ...extra });
const keys = items => items.map(i => i.key);

test('app_update_item_with_later_and_skip', () => {
  const items = updateItems(view({ app: { ...view().app, latest: '3.1.0' } }), cmWith(), NOW);
  assert.deepEqual(items, [{
    key: 'update:app',
    title: 'CodeMie Connect 3.1.0 is available',
    text: 'Your workspace and tool configuration are kept.',
    version: '3.1.0',
    actions: ['install', 'later', 'skip'],
  }]);
  assert.equal(decisionCount(items), 1);
  assert.equal(newerApp(view({ app: { ...view().app, latest: '3.1.0' } })), '3.1.0');
  // A copy no team signed can't install it: it says where to get it and can still be put off.
  const [unsigned] = updateItems(view({ app: { ...view().app, latest: '3.1.0' }, installable: false }), cmWith(), NOW);
  assert.deepEqual(unsigned.actions, ['later', 'skip']);
  assert.equal(unsigned.text, "This copy of Connect isn't signed, so it can't update itself. Download 3.1.0 from the releases page.");
});

test('later_hides_for_24_h', () => {
  assert.equal(laterUntil(NOW), SEC + DAY);
  const app = { ...view().app, latest: '3.1.0' };
  assert.deepEqual(updateItems(view({ app, deferred: { 'update:app': { until: SEC + DAY } } }), cmWith(), NOW), []);
  assert.deepEqual(updateItems(view({ app, deferred: { 'update:app': { until: SEC + DAY } } }), cmWith(), (SEC + DAY - 1) * 1000), []);
  // A day later it is back.
  assert.deepEqual(keys(updateItems(view({ app, deferred: { 'update:app': { until: SEC + DAY } } }), cmWith(), (SEC + DAY) * 1000)), ['update:app']);
});

test('skip_hides_until_a_newer_version', () => {
  const deferred = { 'update:app': { skip: '3.1.0' }, 'update:cli': { skip: '0.17.7' } };
  const cli = { ...view().cli, current: '0.17.6', latest: '0.17.7', own: true };
  assert.deepEqual(updateItems(view({ app: { ...view().app, latest: '3.1.0' }, cli, deferred }), cmWith(), NOW), []);
  const newer = updateItems(view({ app: { ...view().app, latest: '3.2.0' }, cli: { ...cli, latest: '0.18.0' }, deferred }), cmWith(), NOW);
  assert.deepEqual(keys(newer), ['update:app', 'update:cli']);
  assert.equal(newer[1].title, 'CodeMie CLI 0.18.0 is available');
  assert.deepEqual(newer[1].actions, ['update-cli', 'later', 'skip']);
  assert.equal(newer[1].version, '0.18.0');
});

test('managed_cli_update_is_a_quiet_done_item_for_24_h', () => {
  const cli = { ...view().cli, current: '0.17.6', latest: '0.17.6', own: false, updatedFrom: '0.17.5', updatedAt: SEC - 3600 };
  const items = updateItems(view({ cli }), cmWith(), NOW);
  assert.deepEqual(items, [{
    key: 'update:cli-done',
    title: 'CodeMie CLI updated to 0.17.6',
    text: 'Connect updated its own copy from 0.17.5. Profiles and agents are kept.',
    version: '0.17.6',
    actions: [],
    quiet: true,
  }]);
  assert.equal(decisionCount(items), 0, 'a quiet item is not counted');
  assert.deepEqual(updateItems(view({ cli }), cmWith(), (SEC - 3600 + DAY) * 1000), [], 'gone after 24 h');
  // Connect moves its own copy itself: a newer CLI there is no decision.
  const managed = { ...view().cli, current: '0.17.5', latest: '0.17.6', own: false };
  assert.deepEqual(updateItems(view({ cli: managed }), cmWith({ version: '0.17.5' }), NOW), []);
});

test('cli_below_minimum_cannot_be_skipped', () => {
  const cli = { ...view().cli, current: '0.16.3', latest: '0.17.6', own: true };
  const deferred = { 'update:cli': { until: SEC + DAY, skip: '0.17.6' } };
  const [item, ...rest] = updateItems(view({ cli, deferred }), cmWith({ version: '0.16.3' }), NOW);
  assert.equal(rest.length, 0);
  assert.equal(item.key, 'update:cli');
  assert.equal(item.title, 'CodeMie CLI 0.16.3 is too old');
  assert.match(item.text, /accepts 0\.17\.2 or later/);
  assert.deepEqual(item.actions, ['update-cli']);
  // Connect's own copy below the minimum (its update failed) asks too.
  const managed = updateItems(view({ cli: { ...cli, own: false } }), cmWith({ version: '0.16.3' }), NOW);
  assert.deepEqual(managed.map(i => [i.key, i.actions]), [['update:cli', ['update-cli']]]);
});

test('a_shadowed_cli_offers_check_again_not_update', () => {
  const shadowed = { version: '0.16.3', message: 'CodeMie 0.17.6 was installed, but Connect and Terminal still run 0.16.3 from your npm link.' };
  const cli = { ...view().cli, current: '0.16.3', latest: '0.17.6', own: true };
  const [below] = updateItems(view({ cli }), cmWith({ version: '0.16.3', shadowed }), NOW);
  assert.deepEqual(below.actions, ['check-cli']);
  assert.equal(below.text, shadowed.message);
  const [newer] = updateItems(view({ cli: { ...cli, current: '0.17.5' } }), cmWith({ version: '0.17.5', shadowed: { ...shadowed, version: '0.17.5' } }), NOW);
  assert.deepEqual(newer.actions, ['check-cli', 'later', 'skip']);
});

test('agent_below_minimum_cannot_be_skipped', () => {
  const agents = [agent('claude', 'Claude Code', { belowMinimum: true, updateAvailable: true })];
  const deferred = { 'agent-old:claude': { until: SEC + DAY, skip: '1.0.0' } };
  const items = updateItems(view({ deferred }), cmWith({ agents }), NOW);
  assert.deepEqual(items, [{
    key: 'agent-old:claude',
    title: 'Claude Code needs an update',
    text: 'Claude Code 1.0.0 is older than CodeMie supports, so codemie-claude will not start.',
    version: '1.0.0',
    actions: ['update-agent'],
  }]);
});

test('agent_updates_are_one_item_with_review_and_later', () => {
  const agents = [agent('claude', 'Claude Code', { updateAvailable: true }), agent('gemini', 'Gemini CLI', { updateAvailable: true }), agent('codex', 'Codex', { installed: false, updateAvailable: true })];
  const [item] = updateItems(view(), cmWith({ agents }), NOW);
  assert.equal(item.key, 'update:agents');
  assert.equal(item.title, '2 coding agent updates');
  assert.equal(item.text, 'Claude Code and Gemini CLI have newer versions.');
  assert.deepEqual(item.actions, ['review-agents', 'later']);
  assert.deepEqual(updateItems(view({ deferred: { 'update:agents': { until: SEC + 60 } } }), cmWith({ agents }), NOW), []);
  assert.equal(updateItems(view(), cmWith({ agents: agents.slice(0, 1) }), NOW)[0].title, '1 coding agent update');
});

test('agent_updates_wait_for_a_codemie_profile_but_a_too_old_agent_does_not', () => {
  // Settings → Coding agents asks for a sign-in before it updates one, so Review would lead
  // nowhere; a too-old agent's own Update button works signed out.
  const agents = [agent('claude', 'Claude Code', { belowMinimum: true }), agent('gemini', 'Gemini CLI', { updateAvailable: true })];
  assert.deepEqual(keys(updateItems(view(), cmWith({ agents, profiles: [] }), NOW)), ['agent-old:claude']);
  assert.deepEqual(agentUpdates(cmWith({ agents, profiles: [] })), []);
  assert.deepEqual(keys(updateItems(view(), cmWith({ agents }), NOW)), ['agent-old:claude', 'update:agents']);
  assert.deepEqual(agentUpdates(cmWith({ agents })).map(a => a.command), ['claude', 'gemini']);
});

test('agent_items_name_agents_as_coding_agents_does', () => {
  const agents = [
    agent('gemini-acp', 'Gemini CLI ACP', { version: '0.15.4', belowMinimum: true }),
    agent('opencode', 'OpenCode CLI', { updateAvailable: true }),
    agent('codex', 'OpenAI Codex CLI', { updateAvailable: true }),
  ];
  const cm = cmWith({ agents });
  const [old, offer] = updateItems(view(), cm, NOW);
  assert.equal(old.title, 'Gemini CLI for editors needs an update');
  assert.match(old.text, /^Gemini CLI for editors 0\.15\.4 is older than CodeMie supports/);
  assert.equal(offer.text, 'OpenCode and OpenAI Codex have newer versions.');
  cm.busy = { 'gemini-acp': true, 'agent:gemini-acp': 'update' };
  assert.equal(updateItems(view(), cm, NOW)[0].busy, 'Updating Gemini CLI for editors…');
});

test('an_update_that_runs_shows_on_its_item_and_redraws_the_items', () => {
  const cm = cmWith({ agents: [agent('claude', 'Claude Code', { belowMinimum: true })] });
  const idle = updateItems(view(), cm, NOW);
  assert.equal(idle[0].busy, undefined);
  cm.busy = { claude: true, 'agent:claude': 'update' };
  const busy = updateItems(view(), cm, NOW);
  assert.equal(busy[0].busy, 'Updating Claude Code…');
  assert.notEqual(updatesSignature(busy), updatesSignature(idle), 'Decisions redraws when it starts and ends');
  // Removing it (from Coding agents) is not an update.
  cm.busy = { claude: true, 'agent:claude': 'remove' };
  assert.equal(updateItems(view(), cm, NOW)[0].busy, undefined);

  // The person's npm copy: installing the newer version, or a check.
  const own = view({ cli: { ...view().cli, own: true, current: '0.17.6', latest: '0.18.0' } });
  const cli = cmWith();
  const cliItem = () => updateItems(own, cli, NOW).find(i => i.key === 'update:cli');
  cli.busy = { cli: 'install' };
  assert.equal(cliItem().busy, 'Installing 0.18.0…');
  assert.equal(cliBusyText(cli, cliFacts(own, cli)), 'Installing 0.18.0…');
  cli.busy = { cli: true };
  assert.equal(cliItem().busy, 'Checking…');
  cli.busy = {};
  assert.equal(cliItem().busy, undefined);
  assert.equal(cliBusyText(cli, cliFacts(own, cli)), '');
  // Connect's own copy below the minimum moves to the newer one in any round.
  const managed = cmWith({ version: '0.17.0' });
  managed.busy = { cli: true };
  const below = view({ cli: { ...view().cli, current: '0.17.0', latest: '0.18.0' } });
  assert.equal(updateItems(below, managed, NOW).find(i => i.key === 'update:cli').busy, 'Installing 0.18.0…');
});

test('below_minimum_items_lead_and_the_quiet_one_comes_last', () => {
  const agents = [agent('claude', 'Claude Code', { belowMinimum: true }), agent('gemini', 'Gemini CLI', { updateAvailable: true })];
  const app = { ...view().app, latest: '3.1.0' };
  const cli = { ...view().cli, current: '0.16.3', latest: '0.17.6', own: true };
  const items = updateItems(view({ app, cli }), cmWith({ version: '0.16.3', agents }), NOW);
  assert.deepEqual(keys(items), ['update:cli', 'agent-old:claude', 'update:app', 'update:agents']);
  const done = { ...view().cli, updatedFrom: '0.17.5', updatedAt: SEC - 60 };
  const later = updateItems(view({ app, cli: done }), cmWith({ agents: agents.slice(1) }), NOW);
  assert.deepEqual(keys(later), ['update:app', 'update:agents', 'update:cli-done']);
  assert.equal(decisionCount(later), 2);
});

test('no_items_when_everything_is_current', () => {
  assert.deepEqual(updateItems(view(), cmWith(), NOW), []);
  assert.deepEqual(updateItems(view({ cli: { ...view().cli, own: true } }), cmWith({ agents: [agent('claude', 'Claude Code')] }), NOW), []);
  // Nothing read yet: nothing to decide.
  assert.deepEqual(updateItems(null, emptyCodemie(), NOW), []);
  assert.equal(newerApp(null), null);
  assert.equal(decisionCount([]), 0);
});

test('versions_compare_in_semver_order', () => {
  assert.equal(isNewer('3.0.0', '3.1.0'), true);
  assert.equal(isNewer('3.0.10', '3.0.9'), false);
  assert.equal(isNewer('0.18.0-beta.1', '0.18.0'), true);
  assert.equal(isNewer('0.18.0', '0.18.0-beta.1'), false);
  assert.equal(isNewer('3.1.0', '3.1.0'), false);
  assert.equal(isNewer(null, '3.1.0'), false);
  assert.equal(isNewer('3.0.0', 'garbage'), false);
});

test('a_failed_check_says_why_per_source_and_when_it_tries_again', () => {
  // Rust's sentences, one per source (updates/mod.rs `RELEASES`, `NPM`): no period added twice.
  const failed = view({
    failures: 1,
    app: { ...view().app, error: "Couldn't reach the CodeMie Connect release page in time." },
    cli: { ...view().cli, error: "Couldn't reach npm to check the CodeMie CLI." },
    lastError: "Couldn't reach the CodeMie Connect release page in time. Couldn't reach npm to check the CodeMie CLI.",
    nextCheckAt: SEC + 14 * 60 + 1,
  });
  assert.equal(failureText(failed, NOW), "Couldn't reach the CodeMie Connect release page in time. Couldn't reach npm to check the CodeMie CLI. Connect tries again in 15 minutes.");
  // The same sentence from both sources (a panicked round) is said once.
  const stopped = "Connect's update check stopped unexpectedly. It tries again later.";
  assert.equal(
    failureText(view({ failures: 1, app: { ...view().app, error: stopped }, cli: { ...view().cli, error: stopped }, lastError: stopped, nextCheckAt: SEC + 60 }), NOW),
    `${stopped} Connect tries again in 1 minute.`,
  );
  // Without a source's sentence, the joined error; one minute at least.
  assert.equal(failureText(view({ failures: 2, lastError: 'no network', nextCheckAt: SEC - 5 }), NOW), "Couldn't check: no network. Connect tries again in 1 minute.");
  assert.equal(failureText(view(), NOW), '');
});

test('cli_facts_are_one_reading_for_decisions_and_settings', () => {
  const own = { ...view().cli, current: '0.17.5', latest: '0.17.6', own: true };
  assert.deepEqual(cliFacts(view({ cli: own }), cmWith({ version: '0.17.5' })), {
    version: '0.17.5', latest: '0.17.6', own: true, newer: true, below: false, shadowed: null, checkedAt: SEC - 60,
  });
  // The version that runs wins over the one the last check read.
  const old = cliFacts(view(), cmWith({ version: '0.16.3' }));
  assert.equal(old.version, '0.16.3');
  assert.equal(old.below, true);
  assert.equal(old.newer, false, 'Connect keeps its own copy up to date');
  const shadowed = { version: '0.17.5', message: 'Still runs 0.17.5.' };
  assert.equal(cliFacts(view({ cli: own }), cmWith({ version: '0.17.5', shadowed })).shadowed, shadowed);
  assert.deepEqual(cliFacts(null, emptyCodemie()), { version: null, latest: null, own: false, newer: false, below: false, shadowed: null, checkedAt: null });
});

test('below_minimum_items_say_what_the_today_banners_say', () => {
  const agents = [agent('claude', 'Claude Code', { belowMinimum: true })];
  for (const shadowed of [null, { version: '0.16.3', message: 'Still runs 0.16.3 from your npm link.' }]) {
    const cm = cmWith({ version: '0.16.3', agents, shadowed });
    const items = updateItems(view({ cli: { ...view().cli, current: '0.16.3', own: true } }), cm, NOW);
    const notices = attention(cm);
    for (const [key, notice] of [['update:cli', 'cli-old'], ['agent-old:claude', 'agent-old:claude']]) {
      const item = items.find(i => i.key === key);
      const banner = notices.find(n => n.key === notice);
      assert.deepEqual([item.title, item.text], [banner.title, banner.text], key);
    }
    // Both offer the same button: Update, or Check again while an older copy runs first.
    assert.equal(items[0].actions[0] === 'check-cli', notices.find(n => n.key === 'cli-old').action.action === 'cm-cli-check');
  }
});
