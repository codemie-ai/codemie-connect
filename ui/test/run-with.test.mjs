import { test } from 'node:test';
import assert from 'node:assert/strict';
import { nextPick, runChoice, runPlan, runWithControl, runWithField, routeSave } from '../workspace/run-with.js';
import { nextAiSettings } from '../workspace/settings-ai.js';
import { chooseAll } from './fixtures/workspace-fixture.mjs';

const ch = s => chooseAll(s);

const ready = (id, label, models = [], extra = {}) => ({ id, label, provider: id === 'claude' ? 'anthropic-subscription' : 'litellm', state: 'ready', models, defaultModel: null, ...extra });
const claude = ready('claude', 'Claude Code', [{ id: 'sonnet', label: 'Sonnet' }, { id: 'opus', label: 'Opus' }], { kind: { type: 'native' } });
const prod = ready('codemie:prod', 'prod', [{ id: 'm1', label: 'Model One' }]);
const bare = ready('codemie:bare', 'bare');
const down = { ...ready('codemie:down', 'down', [{ id: 'm9', label: 'M9' }]), state: 'needs_login' };
const profiles = [claude, prod, bare, down];
const settings = { defaultProfile: 'claude', routes: { chat_draft: { profile: 'codemie:prod', model: 'm1' } }, plugins: {} };

test('closed label shows the route resolved now', () => {
  const c = runChoice(settings, profiles, 'mail_draft', {}, ch(settings));
  assert.equal(c.label, 'Claude Code', 'never "Profile default" in the closed label');
  assert.equal(c.status, 'working');
  assert.equal(c.run, null);
  assert.equal(runChoice(settings, profiles, 'chat_draft', {}, ch(settings)).label, 'prod · Model One', 'a picked model still shows');
});

test('a fallback shows the Using fallback chip', () => {
  const s = { defaultProfile: 'codemie:down', defaultFallback: 'claude', routes: {} };
  const c = runChoice(s, profiles, 'mail_draft', {}, ch(s));
  assert.equal(c.status, 'fallback');
  const html = runWithControl(c, { id: 'r', open: false, jobLabel: 'mail drafts', allLabel: 'All mail drafts' });
  assert.match(html, /<span class="ws-run-with-dot" data-tone="warning" role="img" aria-label="Using fallback" title="Using fallback">/);
  assert.doesNotMatch(html, /ws-badge/, 'a dot, not a pill');
});

test('profile options: default first, then all profiles with (not ready)', () => {
  const c = runChoice(settings, profiles, 'mail_draft', {}, ch(settings));
  assert.deepEqual(c.profileOptions, [['', 'Default for mail drafts'], ['claude', 'Claude Code'], ['codemie:prod', 'prod'], ['codemie:bare', 'bare'], ['codemie:down', 'down (not ready)']]);
  assert.equal(runChoice(settings, profiles, 'ask', {}, ch(settings)).profileOptions[0][1], 'Default for Ask answers');
});

test('model options and reset on profile change', () => {
  const c = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: 'opus' }, ch(settings));
  assert.deepEqual(c.modelOptions, [['', 'Profile default'], ['sonnet', 'Sonnet'], ['opus', 'Opus']]);
  assert.deepEqual(c.run, { profile: 'claude', model: 'opus' });
  const moved = runChoice(settings, profiles, 'mail_draft', { profile: 'codemie:prod', model: 'opus' }, ch(settings));
  assert.deepEqual(moved.run, { profile: 'codemie:prod', model: '' });
  assert.deepEqual(runChoice(settings, profiles, 'mail_draft', { profile: 'codemie:bare', model: 'x' }, ch(settings)).modelOptions, [['', 'Profile default']]);
});

test('use for: once gives run, all gives routeSave', () => {
  const once = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: 'opus', use: 'once' }, ch(settings));
  assert.equal(once.use, 'once');
  const all = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: 'opus', use: 'all' }, ch(settings));
  assert.equal(all.use, 'all');
  const saved = routeSave(settings, 'mail_draft', { profile: 'claude', model: 'opus' });
  const want = nextAiSettings(nextAiSettings(settings, [], { field: 'profile', purpose: 'mail_draft', value: 'claude' }), [], { field: 'model', purpose: 'mail_draft', value: 'opus' });
  assert.deepEqual(saved, want);
  assert.deepEqual(saved.routes.chat_draft, settings.routes.chat_draft);
  assert.deepEqual(saved.routes.mail_draft, { profile: 'claude', model: 'opus' });
  assert.equal(saved.defaultProfile, 'claude');
  assert.equal(routeSave(settings, 'chat_draft', {}).routes.chat_draft, undefined);
});

test('open markup has harness, selects and use for', () => {
  const c = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: '', use: 'all' }, ch(settings));
  const html = runWithControl(c, { id: 'rw1', open: true, jobLabel: 'mail drafts', allLabel: 'All mail drafts' });
  assert.match(html, /Harness: Claude Code/);
  assert.match(html, /Use for:/);
  assert.match(html, /This time/);
  assert.match(html, /All mail drafts/);
  assert.match(html, /Default for mail drafts/);
});

test('names are escaped', () => {
  const evil = ready('codemie:x', '<img src=x onerror=1>', [{ id: 'm"1', label: '<b>big</b>' }]);
  const c = runChoice({ defaultProfile: 'codemie:x', routes: {} }, [evil], 'meeting', { profile: 'codemie:x', model: 'm"1' }, ch({ defaultProfile: 'codemie:x', routes: {} }));
  const html = runWithControl(c, { id: 'rw', open: true, jobLabel: 'meeting notes', allLabel: 'All meeting notes' });
  assert.doesNotMatch(html, /<img|<b>big/);
  assert.match(html, /&lt;img/);
  assert.match(html, /&lt;b&gt;big/);
});

test('a not-ready pick keeps the route fallback; run per mode', () => {
  const s = { defaultProfile: 'claude', defaultFallback: 'codemie:prod', routes: {} };
  const fb = runChoice(s, profiles, 'mail_draft', { profile: 'codemie:down' }, ch(s));
  assert.equal(fb.status, 'fallback');
  const none = runChoice({ defaultProfile: 'claude', routes: {} }, profiles, 'mail_draft', { profile: 'codemie:down' }, ch({ defaultProfile: 'claude', routes: {} }));
  assert.equal(none.status, 'broken');
  const self = runChoice(s, profiles, 'mail_draft', { profile: 'codemie:prod', use: 'once' }, ch(s));
  assert.deepEqual(self.run, { profile: 'codemie:prod', model: '' });
  assert.equal(runChoice(s, profiles, 'mail_draft', { profile: 'codemie:prod', use: 'all' }, ch(s)).run, null);
  assert.equal(runChoice(s, profiles, 'mail_draft', {}, ch(s)).run, null);
});

// ---------------------------------------------------------------- a place's pick (Task 3)

test('runWithField draws the control from a pick, with a native refusal under it', () => {
  const ai = { settings, profiles, chosen: ch(settings) };
  const closed = runWithField(ai, 'meeting', null, 'notes-run');
  assert.match(closed, /data-run-with-field="notes-run"/);
  assert.match(closed, /ws-run-with-lead">Run with<\/span><span class="ws-run-with-choice">Claude Code<\/span>/);
  assert.doesNotMatch(closed, /Profile default/);
  assert.doesNotMatch(closed, /id="notes-run-panel"/);
  const open = runWithField(ai, 'meeting', { open: true, profile: 'codemie:prod', model: 'm1', error: 'That model is not offered by this profile.' }, 'notes-run');
  assert.match(open, /id="notes-run-panel"/);
  assert.match(open, /All meeting notes/);
  assert.match(open, /aria-label="Profile for meeting notes"/);
  assert.match(open, /role="alert">That model is not offered by this profile\.<\/p><\/div>$/);
  // No `ai_status` read yet: the control still draws.
  const unset = runWithField(undefined, 'ask', {}, 'ask-run');
  assert.match(unset, /ws-run-with-lead">Run with<\/span>/);
  assert.match(unset, /<span class="ws-badge ws-badge-neutral">Choose a profile<\/span>/, 'the pill for a missing profile');
});

test('nextPick: another profile starts on its default model; any change clears a refusal', () => {
  const p = { profile: 'claude', model: 'opus', use: 'once', open: true, error: 'x' };
  assert.deepEqual(nextPick(p, 'profile', 'codemie:prod'), { profile: 'codemie:prod', model: '', use: 'once', open: true, error: '' });
  assert.deepEqual(nextPick(p, 'model', 'sonnet'), { ...p, model: 'sonnet', error: '' });
  assert.equal(nextPick(p, 'use', 'all').use, 'all');
  assert.equal(nextPick(p, 'use', 'bogus').use, 'once');
});

test('runPlan: This time is the run; All is a save of only that route; no profile is nothing', () => {
  const ai = { settings, profiles, chosen: ch(settings) };
  assert.deepEqual(runPlan(ai, 'meeting', {}), {});
  assert.deepEqual(runPlan(ai, 'meeting', { use: 'all' }), {}, '"Default for meeting notes" with All saves nothing');
  assert.deepEqual(runPlan(ai, 'meeting', { profile: 'codemie:prod', model: 'm1', use: 'once' }), { run: { profile: 'codemie:prod', model: 'm1' } });
  const { save, run } = runPlan(ai, 'meeting', { profile: 'codemie:prod', model: 'm1', use: 'all' });
  assert.equal(run, undefined);
  assert.deepEqual(save.routes.meeting, { profile: 'codemie:prod', model: 'm1' });
  const { meeting, ...others } = save.routes;
  assert.deepEqual(others, settings.routes, 'only routes.meeting changes');
  assert.equal(save.defaultProfile, settings.defaultProfile);
});

test('the open control’s status line shows only when the run would not work as picked', () => {
  const working = runChoice(settings, profiles, 'mail_draft', { profile: 'codemie:prod', model: 'm1' }, ch(settings));
  assert.doesNotMatch(runWithControl(working, { id: 'r', open: true, jobLabel: 'mail drafts', allLabel: 'All mail drafts' }), /data-run-with-status/, 'working: the label already says it');
  const s = { defaultProfile: 'codemie:down', defaultFallback: 'claude', routes: {} };
  const fallback = runChoice(s, profiles, 'mail_draft', {}, ch(s));
  assert.ok(fallback.statusText);
  assert.match(runWithControl(fallback, { id: 'r', open: true, jobLabel: 'mail drafts', allLabel: 'All mail drafts' }), new RegExp(`data-run-with-status>${fallback.statusText.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').slice(0, 20)}`));
});

test('"All" is disabled while the profile is "Default for <job>"', () => {
  const draw = pick => runWithControl(runChoice(settings, profiles, 'mail_draft', pick, ch(settings)), { id: 'r', open: true, jobLabel: 'mail drafts', allLabel: 'All mail drafts' });
  const all = html => html.match(/<input[^>]*value="all"[^>]*>/)[0];
  assert.match(all(draw({})), /\bdisabled\b/);
  assert.doesNotMatch(all(draw({ profile: 'claude' })), /\bdisabled\b/);
  assert.doesNotMatch(draw({}).match(/<input[^>]*value="once"[^>]*>/)[0], /\bdisabled\b/);
});

test('the closed status is a dot in the success, warning or error tone; only Not working and Choose a profile are pills', () => {
  const draw = c => runWithControl(c, { id: 'r', open: false, jobLabel: 'mail drafts', allLabel: 'All mail drafts' });
  const working = draw(runChoice(settings, profiles, 'mail_draft', {}, ch(settings)));
  assert.match(working, /data-tone="success" role="img" aria-label="Working" title="Working"/);
  assert.doesNotMatch(working, /ws-badge/);
  const s = { defaultProfile: 'codemie:down', routes: {} };
  const broken = runChoice(s, profiles, 'mail_draft', {}, ch(s));
  assert.equal(broken.status, 'broken');
  assert.match(draw(broken), /<span class="ws-badge ws-badge-error">[^]*Not working<\/span>/);
  assert.doesNotMatch(draw(broken), /ws-run-with-dot/);
});
