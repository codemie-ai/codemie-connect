// The shared "Run with" control for a job that starts from a window: draft, meeting notes, Ask.
// Pure: it reads settings and profiles and returns a model and markup. What the run uses when
// nothing is picked is the Settings › AI rule (the route, else Default), drawn with Settings ›
// AI's status chips and copy. Names are escaped.
import { escapeHtml as e } from './store.js';
import { badge, button, select } from './ui.js';
import { isNative, nextAiSettings, routeState } from './settings-ai.js';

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

const shortName = p => (isNative(p) ? 'Claude Code' : p.label || p.id);
const listed = p => (p?.models || []).filter(m => m.id);
const same = (p, a, b) => {
  const t = x => (p?.provider === 'ollama' && x && !String(x).includes(':') ? `${x}:latest` : x);
  return t(a) === t(b);
};

/** The model options of a profile: "Profile default", then the models it lists (none: only the default). */
const modelsOf = p => [['', DEFAULT_MODEL], ...listed(p).map(m => [m.id, m.label || m.id])];

/** What the job runs on with nothing picked: its route over Default (the four purposes follow Default). */
function resolved(settings = {}, purpose) {
  const r = settings.routes?.[purpose] || {};
  const profile = r.profile || settings.defaultProfile || null;
  const model = r.profile ? r.model || null : r.model || settings.defaultModel || null;
  const fallback = r.fallback || settings.defaultFallback || null;
  return { profile, model, fallback: fallback && fallback !== profile ? fallback : null };
}

/**
 * `pick`: `{profile, model, use: 'once'|'all'}`; no profile = "Default for <job>".
 * `run` is the request's `run` value (null: use the route); `use` says whether the pick is for this
 * run only or is also saved with `routeSave`.
 */
export function runChoice(settings = {}, profiles = [], purpose, pick = {}) {
  const jobs = RUN_JOBS[purpose] || { job: purpose, all: `All ${purpose}` };
  const picked = pick.profile ? profiles.find(p => p.id === pick.profile) : null;
  const options = modelsOf(picked);
  const model = picked && options.some(([id]) => same(picked, id, pick.model) && id !== '') ? pick.model : '';
  const chosen = pick.profile ? { profile: pick.profile, model: model || null, fallback: null } : resolved(settings, purpose);
  const st = routeState(chosen, profiles);
  const using = profiles.find(p => p.id === st.using);
  const shown = st.state === 'fallback' ? { profile: st.using, model: null } : chosen;
  const label = !using
    ? `Run with: ${STATUS_CHIP[st.state][0]}`
    : `Run with: ${shortName(using)} · ${shown.model ? listed(using).find(m => same(using, m.id, shown.model))?.label || shown.model : DEFAULT_MODEL}`;
  return {
    label,
    status: st.state,
    statusText: st.text,
    profileOptions: [['', `Default for ${jobs.job}`], ...profiles.map(p => [p.id, p.state === 'ready' ? shortName(p) : `${shortName(p)} (not ready)`])],
    modelOptions: options,
    profile: pick.profile || '',
    model,
    use: pick.use === 'all' ? 'all' : 'once',
    run: pick.profile ? { profile: pick.profile, model } : null,
  };
}

/** `settings.ai` with the pick saved as the job's route ("All of that kind"); only `routes[purpose]` changes. */
export function routeSave(settings, purpose, pick = {}) {
  const profile = nextAiSettings(settings, [], { field: 'profile', purpose, value: pick.profile || '' });
  return nextAiSettings(profile, [], { field: 'model', purpose, value: pick.profile ? pick.model || '' : '' });
}

export function runWithControl(choice, { id, open = false, jobLabel, allLabel } = {}) {
  const [chipText, tone, ico] = STATUS_CHIP[choice.status] || STATUS_CHIP.unset;
  const chip = badge(chipText, tone, ico);
  const toggle = button(choice.label, { action: 'run-with-toggle', variant: 'ghost', size: 'sm', iconRight: 'chevron-down', attrs: { 'data-run-with-id': id, 'aria-expanded': open ? 'true' : 'false', 'aria-controls': `${id}-panel` } });
  const head = `<div class="ws-run-with-head">${toggle}${chip}</div>`;
  if (!open) return `<div class="ws-run-with" data-run-with="${e(id)}">${head}</div>`;
  const attrs = field => ({ 'data-action': 'run-with-pick', 'data-run-with-id': id, 'data-field': field });
  const radio = (value, text) => `<label class="ws-ms-radio-card"><input type="radio" name="${e(id)}-use" value="${e(value)}" data-action="run-with-pick" data-run-with-id="${e(id)}" data-field="use"${choice.use === value ? ' checked' : ''}><span><strong>${e(text)}</strong></span></label>`;
  return `<div class="ws-run-with" data-run-with="${e(id)}">${head}
    <div class="ws-run-with-panel" id="${e(id)}-panel">
      <p class="ws-muted ws-hint">Harness: Claude Code</p>
      <label><span class="ws-field-label">Profile</span>${select(choice.profileOptions, choice.profile, { ...attrs('profile'), 'aria-label': `Profile for ${jobLabel}` })}</label>
      <label><span class="ws-field-label">Model</span>${select(choice.modelOptions, choice.model, { ...attrs('model'), 'aria-label': `Model for ${jobLabel}`, disabled: !choice.profile })}</label>
      <p class="ws-muted ws-hint" data-run-with-status>${e(choice.statusText || '')}</p>
      <fieldset class="ws-run-with-use"><legend class="ws-field-label">Use for:</legend>${radio('once', 'This time')}${radio('all', allLabel)}</fieldset>
    </div>
  </div>`;
}
