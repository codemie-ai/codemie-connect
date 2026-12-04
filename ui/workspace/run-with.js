// The shared "Run with" control for a job that starts from a window: draft, meeting notes, Ask.
// Pure: it reads settings and profiles and returns a model and markup. What the run uses when
// nothing is picked is the Settings › AI rule (the route, else Default), drawn with Settings ›
// AI's status chips and copy. Names are escaped.
import { escapeHtml as e } from './store.js';
import { badge, select } from './ui.js';
import { icon } from './icons.js';
import { isNative, nextAiSettings, routeState } from './settings-ai.js';
import { providerLabel } from './draft-state.js';

/** Job words for "Default for <job>" and the "All …" use-for choice, by purpose. */
export const RUN_JOBS = {
  mail_draft: { job: 'mail drafts', all: 'All mail drafts' },
  chat_draft: { job: 'chat drafts', all: 'All chat drafts' },
  meeting: { job: 'meeting notes', all: 'All meeting notes' },
  ask: { job: 'Ask answers', all: 'All Ask answers' },
};
const DEFAULT_MODEL = 'Profile default';
const STATUS_CHIP = {
  working: ['Working', 'success', 'check'],
  fallback: ['Using fallback', 'warning', 'alert'],
  broken: ['Not working', 'error', 'alert'],
  unset: ['Choose a profile', 'neutral'],
};
/** Closed, a status is a small dot; only these two are loud enough for a visible pill. */
const PILL = new Set(['broken', 'unset']);

const shortName = p => (isNative(p) ? 'Claude Code' : p.label || p.id);
const listed = p => (p?.models || []).filter(m => m.id);
const same = (p, a, b) => {
  const t = x => (p?.provider === 'ollama' && x && !String(x).includes(':') ? `${x}:latest` : x);
  return t(a) === t(b);
};

/** The model options of a profile: "Profile default", then the models it lists (none: only the default). */
const modelsOf = p => [['', DEFAULT_MODEL], ...listed(p).map(m => [m.id, m.label || m.id])];

/**
 * `chosen`: `ai_status`'s `chosen` (Rust's `choose`), the route as it runs with nothing picked.
 * `pick`: `{profile, model, use: 'once'|'all'}`; no profile = "Default for <job>". A picked
 * profile keeps the route's fallback (less one equal to the pick), as Rust does for a one-off run.
 * `run` is the request's `run` value: null to use the route, and for "All", which is saved
 * with `routeSave` and then started without `run`.
 */
export function runChoice(settings = {}, profiles = [], purpose, pick = {}, chosen = {}) {
  const jobs = RUN_JOBS[purpose] || { job: purpose, all: `All ${purpose}` };
  const picked = pick.profile ? profiles.find(p => p.id === pick.profile) : null;
  const options = modelsOf(picked);
  const model = picked && options.some(([id]) => same(picked, id, pick.model) && id !== '') ? pick.model : '';
  const route = chosen?.[purpose] || {};
  const fb = route.fallback && route.fallback !== pick.profile ? route.fallback : null;
  const now = pick.profile ? { profile: pick.profile, model: model || null, fallback: fb } : route;
  const st = routeState(now, profiles);
  const using = profiles.find(p => p.id === st.using);
  const shown = st.state === 'fallback' ? { profile: st.using, model: null } : now;
  // The choice as the closed chip shows it, after "Run with": the profile, and a picked model;
  // nothing when no profile runs (the pill says why). Never "Profile default".
  const label = !using ? '' : `${shortName(using)}${shown.model ? ` · ${listed(using).find(m => same(using, m.id, shown.model))?.label || shown.model}` : ''}`;
  return {
    label,
    status: st.state,
    statusText: st.text,
    profileOptions: [['', `Default for ${jobs.job}`], ...profiles.map(p => [p.id, p.state === 'ready' ? shortName(p) : `${shortName(p)} (not ready)`])],
    modelOptions: options,
    profile: pick.profile || '',
    model,
    use: pick.use === 'all' ? 'all' : 'once',
    run: pick.profile && pick.use !== 'all' ? { profile: pick.profile, model } : null,
  };
}

/** Who a "This time" pick sends to ("CodeMie · prod"), or '' when there is none (the route runs). */
export function pickedProvider(ai, pick) {
  return pick?.profile && pick.use !== 'all' ? providerLabel(pick.profile, ai?.profiles || []) : '';
}

/** `settings.ai` with the pick saved as the job's route ("All of that kind"); only `routes[purpose]` changes. */
export function routeSave(settings, purpose, pick = {}) {
  const profile = nextAiSettings(settings, [], { field: 'profile', purpose, value: pick.profile || '' });
  return nextAiSettings(profile, [], { field: 'model', purpose, value: pick.profile ? pick.model || '' : '' });
}

export function runWithControl(choice, { id, open = false, jobLabel, allLabel } = {}) {
  const [chipText, tone, ico] = STATUS_CHIP[choice.status] || STATUS_CHIP.unset;
  const chip = PILL.has(choice.status) ? badge(chipText, tone, ico) : `<span class="ws-run-with-dot" data-tone="${e(tone)}" role="img" aria-label="${e(chipText)}" title="${e(chipText)}"></span>`;
  const toggle = `<button type="button" class="ws-btn ws-btn-ghost ws-btn-sm ws-run-with-toggle" data-action="run-with-toggle" data-run-with-id="${e(id)}" aria-expanded="${open ? 'true' : 'false'}" aria-controls="${e(id)}-panel"><span class="ws-run-with-lead">Run with</span>${choice.label ? `<span class="ws-run-with-choice">${e(choice.label)}</span>` : ''}${icon('chevron-down')}</button>`;
  const head = `<div class="ws-run-with-head">${toggle}${chip}</div>`;
  if (!open) return `<div class="ws-run-with" data-run-with="${e(id)}">${head}</div>`;
  const attrs = field => ({ 'data-action': 'run-with-pick', 'data-run-with-id': id, 'data-field': field });
  const radio = (value, text, off = false) => `<label class="ws-ms-radio-card"><input type="radio" name="${e(id)}-use" value="${e(value)}" data-action="run-with-pick" data-run-with-id="${e(id)}" data-field="use"${choice.use === value ? ' checked' : ''}${off ? ' disabled' : ''}><span><strong>${e(text)}</strong></span></label>`;
  return `<div class="ws-run-with" data-run-with="${e(id)}">${head}
    <div class="ws-run-with-panel" id="${e(id)}-panel">
      <p class="ws-muted ws-hint">Harness: Claude Code</p>
      <label><span class="ws-field-label">Profile</span>${select(choice.profileOptions, choice.profile, { ...attrs('profile'), 'aria-label': `Profile for ${jobLabel}` })}</label>
      <label><span class="ws-field-label">Model</span>${select(choice.modelOptions, choice.model, { ...attrs('model'), 'aria-label': `Model for ${jobLabel}`, disabled: !choice.profile })}</label>
      ${choice.status !== 'working' && choice.statusText ? `<p class="ws-muted ws-hint" data-run-with-status>${e(choice.statusText)}</p>` : ''}
      <fieldset class="ws-run-with-use"><legend class="ws-field-label">Use for:</legend>${radio('once', 'This time')}${radio('all', allLabel, !choice.profile)}</fieldset>
    </div>
  </div>`;
}

/**
 * The control as a place draws it, from that place's pick (`{profile, model, use, open, error}`,
 * kept in its own view state): the control, and a native `field: "run"` refusal under it.
 * `ai` is `state.ai` (`settings`, `profiles` and `ai_status`'s `chosen`).
 */
export function runWithField(ai, purpose, pick, id) {
  const jobs = RUN_JOBS[purpose] || { job: purpose, all: `All ${purpose}` };
  const p = pick || {};
  const choice = runChoice(ai?.settings || {}, ai?.profiles || [], purpose, p, ai?.chosen || {});
  const error = p.error ? `<p class="ws-field-error ws-run-with-error" role="alert">${e(p.error)}</p>` : '';
  return `<div class="ws-run-with-field" data-run-with-field="${e(id)}">${runWithControl(choice, { id, open: !!p.open, jobLabel: jobs.job, allLabel: jobs.all })}${error}</div>`;
}

/** A pick after one change in the open control (`field` profile, model or use): another profile
 *  starts on its default model, and any change clears a refusal. */
export function nextPick(pick, field, value) {
  const p = { ...(pick || {}), error: '' };
  if (field === 'profile') return { ...p, profile: String(value || ''), model: '' };
  if (field === 'model') return { ...p, model: String(value || '') };
  if (field === 'use') return { ...p, use: value === 'all' ? 'all' : 'once' };
  return p;
}

/** What a start does with a pick: `{run}` for "This time", `{save}` (the next `settings.ai`) for
 *  "All", nothing for no pick ("Default for <job>" runs on the route as it is). */
export function runPlan(ai, purpose, pick) {
  if (!pick?.profile) return {};
  if (pick.use === 'all') return { save: routeSave(ai?.settings || {}, purpose, pick) };
  return { run: runChoice(ai?.settings || {}, ai?.profiles || [], purpose, pick, ai?.chosen || {}).run };
}
