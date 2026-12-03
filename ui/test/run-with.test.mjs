import { test } from 'node:test';
import assert from 'node:assert/strict';
import { runChoice, runWithControl, routeSave } from '../workspace/run-with.js';
import { nextAiSettings } from '../workspace/settings-ai.js';

const ready = (id, label, models = [], extra = {}) => ({ id, label, provider: id === 'claude' ? 'anthropic-subscription' : 'litellm', state: 'ready', models, defaultModel: null, ...extra });
const claude = ready('claude', 'Claude Code', [{ id: 'sonnet', label: 'Sonnet' }, { id: 'opus', label: 'Opus' }], { kind: { type: 'native' } });
const prod = ready('codemie:prod', 'prod', [{ id: 'm1', label: 'Model One' }]);
const bare = ready('codemie:bare', 'bare');
const down = { ...ready('codemie:down', 'down', [{ id: 'm9', label: 'M9' }]), state: 'needs_login' };
const profiles = [claude, prod, bare, down];
const settings = { defaultProfile: 'claude', routes: { chat_draft: { profile: 'codemie:prod', model: 'm1' } }, plugins: {} };

test('closed label shows the route resolved now', () => {
  const c = runChoice(settings, profiles, 'mail_draft', {});
  assert.equal(c.label, 'Run with: Claude Code · Profile default');
  assert.equal(c.status, 'working');
  assert.equal(c.run, null);
  assert.equal(runChoice(settings, profiles, 'chat_draft', {}).label, 'Run with: prod · Model One');
});

test('a fallback shows the Using fallback chip', () => {
  const s = { defaultProfile: 'codemie:down', defaultFallback: 'claude', routes: {} };
  const c = runChoice(s, profiles, 'mail_draft', {});
  assert.equal(c.status, 'fallback');
  assert.match(runWithControl(c, { id: 'r', open: false, jobLabel: 'mail drafts', allLabel: 'All mail drafts' }), /Using fallback/);
});

test('profile options: default first, then all profiles with (not ready)', () => {
  const c = runChoice(settings, profiles, 'mail_draft', {});
  assert.deepEqual(c.profileOptions, [['', 'Default for mail drafts'], ['claude', 'Claude Code'], ['codemie:prod', 'prod'], ['codemie:bare', 'bare'], ['codemie:down', 'down (not ready)']]);
  assert.equal(runChoice(settings, profiles, 'ask', {}).profileOptions[0][1], 'Default for Ask answers');
});

test('model options and reset on profile change', () => {
  const c = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: 'opus' });
  assert.deepEqual(c.modelOptions, [['', 'Profile default'], ['sonnet', 'Sonnet'], ['opus', 'Opus']]);
  assert.deepEqual(c.run, { profile: 'claude', model: 'opus' });
  const moved = runChoice(settings, profiles, 'mail_draft', { profile: 'codemie:prod', model: 'opus' });
  assert.deepEqual(moved.run, { profile: 'codemie:prod', model: '' });
  assert.deepEqual(runChoice(settings, profiles, 'mail_draft', { profile: 'codemie:bare', model: 'x' }).modelOptions, [['', 'Profile default']]);
});

test('use for: once gives run, all gives routeSave', () => {
  const once = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: 'opus', use: 'once' });
  assert.equal(once.use, 'once');
  const all = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: 'opus', use: 'all' });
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
  const c = runChoice(settings, profiles, 'mail_draft', { profile: 'claude', model: '', use: 'all' });
  const html = runWithControl(c, { id: 'rw1', open: true, jobLabel: 'mail drafts', allLabel: 'All mail drafts' });
  assert.match(html, /Harness: Claude Code/);
  assert.match(html, /Use for:/);
  assert.match(html, /This time/);
  assert.match(html, /All mail drafts/);
  assert.match(html, /Default for mail drafts/);
});

test('names are escaped', () => {
  const evil = ready('codemie:x', '<img src=x onerror=1>', [{ id: 'm"1', label: '<b>big</b>' }]);
  const c = runChoice({ defaultProfile: 'codemie:x', routes: {} }, [evil], 'meeting', { profile: 'codemie:x', model: 'm"1' });
  const html = runWithControl(c, { id: 'rw', open: true, jobLabel: 'meeting notes', allLabel: 'All meeting notes' });
  assert.doesNotMatch(html, /<img|<b>big/);
  assert.match(html, /&lt;img/);
  assert.match(html, /&lt;b&gt;big/);
});
