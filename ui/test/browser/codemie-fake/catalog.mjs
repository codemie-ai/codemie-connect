// What the fake CodeMie offers: assistants, skills, models, sources and projects, and what
// somebody marked as a favourite.
import { ASSISTANT_CATEGORIES, IMAGE_MODELS, MODELS, PROJECTS, SKILL_CATEGORIES, SOURCES } from './data.mjs';
import { readable, visibleTo } from './chats.mjs';
import { Reply, denied, filters, has, missing, number, paged, refuse } from './http.mjs';

const any = (wanted, is) => !wanted?.length || [wanted].flat().some(is);
const later = (a, b) => (b.update_date ?? '').localeCompare(a.update_date ?? '') || a.id.localeCompare(b.id);
const abilities = (thing, me) => (thing.created_by.id === me.id || me.admin ? ['read', 'write', 'delete'] : ['read']);

// ------------------------------------------------------------------ assistants

const card = (a, me) => {
  const { id, name, slug, project, type, description, icon_url, created_by, unique_users_count, unique_likes_count, unique_dislikes_count, clone_count, categories, is_global, shared } = a;
  return {
    id, name, slug, project, type, description, icon_url, created_by, user_abilities: abilities(a, me), unique_users_count, unique_likes_count,
    unique_dislikes_count, clone_count, categories, is_global, shared, origin: 'unknown', marketplace_status: null, marketplace_decision_reason: null, is_verified: false,
  };
};

const SCOPES = {
  visible_to_user: (a) => !a.is_global,
  marketplace: (a) => a.is_global,
  created_by_user: (a, me) => a.created_by.id === me.id,
  all: () => true,
};

function listAssistants(w, { me, q }) {
  const f = filters(q);
  const scope = q.get('scope') ?? 'visible_to_user';
  if (!SCOPES[scope]) throw refuse(422, 'scope: not one it knows', []);
  const found = visibleTo(w, me).filter((a) => SCOPES[scope](a, me) && has(f.search, a.name, a.description, a.id)
    && any(f.project, (p) => p === a.project) && any(f.categories, (c) => a.categories.includes(c)) && any(f.id, (id) => id === a.id));
  // Only the marketplace can be sorted, whatever is asked for the others.
  const by = { usage: 'unique_users_count', likes: 'unique_likes_count', name: 'name' }[q.get('sort_by') ?? 'usage'];
  const up = q.get('sort_order') === 'asc' ? 1 : -1;
  const order = (a, b) => (a[by] < b[by] ? -up : a[by] > b[by] ? up : later(a, b));
  found.sort(scope === 'marketplace' ? order : later);
  const { items, page, size, total, pages } = paged(q, found, 12);
  const full = q.get('minimal_response') !== 'true';
  return { data: items.map((a) => (full ? a : card(a, me))), pagination: { page, per_page: size, total, pages } };
}

function details(w, me, a) {
  const helpers = a.assistant_ids.map((id) => w.assistants.get(id)).filter(Boolean);
  return {
    ...a, user_abilities: abilities(a, me), effective_llm_model: a.llm_model_type, effective_llm_model_source: 'assistant',
    // Lists have the ids of the categories, this has the whole of them.
    categories: ASSISTANT_CATEGORIES.filter((c) => a.categories.includes(c.id)),
    skills: a.skill_ids.map((id) => w.skills.get(id)).filter(Boolean).map(({ id, name, description }) => ({ id, name, description })),
    nested_assistants: helpers,
  };
}

// ------------------------------------------------------------------ skills

const sees = (s, me) => s.visibility === 'public' || me.admin || s.created_by.id === me.id || me.projects[s.project] === 'admin' || (s.visibility === 'project' && me.projects[s.project]);
const users = (w, id) => [...w.assistants.values()].filter((a) => a.skill_ids.includes(id));

const skillCard = (w, me, s) => {
  const { files, content, toolkits, mcp_servers, ...rest } = s;
  return { ...rest, assistants_count: users(w, s.id).length, user_abilities: abilities(s, me) };
};

function skillOf(w, me, id) {
  const s = w.skills.get(id);
  if (!s) throw missing('Skill');
  if (!sees(s, me)) throw refuse(403, 'This is not for you', 'This skill isn’t shared with you.');
  return s;
}

function listSkills(w, { me, q }) {
  const f = filters(q);
  const inScope = { marketplace: (s) => s.visibility === 'public', project: (s) => s.visibility !== 'public' }[f.scope] ?? (() => true);
  const strange = f.categories?.find((c) => !SKILL_CATEGORIES.some((known) => known.value === c));
  if (strange) throw refuse(400, 'There is no such category', strange);
  const found = [...w.skills.values()].filter((s) => sees(s, me) && inScope(s) && has(f.search, s.name, s.description)
    && any(f.project, (p) => p === s.project && s.visibility !== 'public') && any(f.categories, (c) => s.categories.includes(c)));
  const count = (s) => users(w, s.id).length;
  found.sort((a, b) => (f.scope === 'marketplace' ? count(b) - count(a) : 0) || b.createdDate.localeCompare(a.createdDate));
  const { items, page, size, total, pages } = paged(q, found, 20, 100);
  return { skills: items.map((s) => ({ ...skillCard(w, me, s), is_attached: false })), page, perPage: size, total, pages };
}

const coded = (data) => (typeof data === 'string' ? ['text', data] : ['base64', data.toString('base64')]);

function skillDetails(w, { me, params: [id] }) {
  const s = skillOf(w, me, id);
  return {
    ...skillCard(w, me, s), content: s.content, display_name: PROJECTS.find((p) => p.name === s.project).display_name,
    toolkits: s.toolkits, mcp_servers: s.mcp_servers, enabled_builtin_subagents: [], bundle_warning: null,
    companion_files: Object.entries(s.files).map(([path, data]) => ({ path, mime_type: 'text/plain', encoding: coded(data)[0], size_bytes: Buffer.byteLength(data) })),
  };
}

function skillFile(w, { me, q, params: [id] }) {
  const path = q.get('path');
  const data = skillOf(w, me, id).files[path];
  if (data === undefined) throw missing('Companion file');
  const [encoding, content] = coded(data);
  return { path, mime_type: 'text/plain', encoding, size_bytes: Buffer.byteLength(data), content };
}

// ------------------------------------------------------------------ favourites

function mine(me, id) {
  if (id !== me.id) throw denied(403);
}

function favorites(w, { me, q, params: [id, kind] }) {
  mine(me, id);
  const ids = w.preferences.get(id)?.favorites[kind] ?? [];
  const things = [...w[kind].values()].filter((t) => ids.includes(t.id) && has(q.get('search'), t.name, t.description)
    && any(q.getAll('project'), (p) => p === t.project) && any(q.getAll('categories'), (c) => t.categories.includes(c)));
  const { items, page, size, total, pages } = paged(q, things, 12, 100);
  // Not the cards of the other lists: a skill has neither its project nor its dates here.
  const data = items.map((t) => ({
    id: t.id, icon_url: t.icon_url ?? '', name: t.name, description: t.description, slug: t.slug ?? null, project: kind === 'skills' ? null : t.project, type: t.type ?? null,
    is_global: t.is_global ?? null, shared: t.shared ?? null, visibility: t.visibility ?? null, created_by: t.created_by, is_favorited: true, is_pinned: false,
    is_liked: false, is_disliked: false, unique_likes_count: t.unique_likes_count, unique_dislikes_count: 0, unique_users_count: t.unique_users_count ?? 0,
    clone_count: t.clone_count ?? 0, assistants_count: users(w, t.id).length, user_abilities: abilities(t, me), categories: t.categories,
  }));
  return { data, page, per_page: size, total, pages };
}

// ------------------------------------------------------------------ the rest

/** Everybody may read these, signed in or not. */
export const open = [
  ['GET', '/v1/config', (w) => Object.entries(w.features).map(([id, settings]) => ({ id, settings: { enabled: true, ...settings } }))],
  ['GET', '/v1/info', () => ({ message: 'CodeMie', version: '2.70.0', description: 'A fake one for tests', fileDatasourceMaxUploadCount: 10, idpManagedEnabled: false })],
];

export const routes = [
  ['GET', '/v1/user', (w, { me }) => {
    const roles = Object.entries(me.projects);
    return {
      user_id: me.id, name: me.name, username: me.username, email: me.email, picture: '', knowledge_bases: [], user_type: 'regular', project_limit: 3,
      projects: roles.map(([name, role], i) => ({ name, display_name: PROJECTS.find((p) => p.name === name).display_name, is_project_admin: role === 'admin', is_default: !i })),
      applications: roles.map(([name]) => name), applications_admin: roles.filter(([, role]) => role === 'admin').map(([name]) => name),
      is_admin: Boolean(me.admin), is_maintainer: false, is_auditor: false,
    };
  }],
  ['GET', '/v1/projects', (w, { me, q }) => {
    if (!w.features['features:userManagement']) throw refuse(400, 'User management is off');
    number(q, 'per_page', 20, 10, 100);
    const { items, page, size, total } = paged(q, PROJECTS.filter((p) => (me.admin || me.projects[p.name]) && has(q.get('search'), p.display_name ?? p.name)), 20);
    return { data: items.map((p) => ({ ...p, description: null, project_type: 'shared', created_by: null, user_count: 4, admin_count: 1 })), pagination: { total, page, per_page: size } };
  }],
  ['GET', '/v1/llm_models', (w, { me, q }) => {
    const project = q.get('project_id');
    if (project && !PROJECTS.some((p) => p.name === project)) throw new Reply(404, { detail: `There is no project ${project}` });
    if (project && !me.admin && !me.projects[project]) throw new Reply(403, { detail: `Project ${project} isn’t yours` });
    return MODELS.filter((m) => q.get('include_all') === 'true' || !m.forbidden_for_web);
  }],
  ['GET', '/v1/llm_models/image_generation', () => IMAGE_MODELS],
  ['GET', '/v1/assistants', listAssistants],
  ['GET', '/v1/assistants/categories', () => ASSISTANT_CATEGORIES],
  ['GET', '/v1/assistants/context', (w, { me, q }) => {
    const project = q.get('project_name');
    return SOURCES.filter((s) => s.project === project && (me.admin || me.projects[project])).map(({ id, name, context_type }) => ({ id, name, context_type }));
  }],
  ['GET', '/v1/assistants/id/:id', (w, { me, params: [id] }) => details(w, me, readable(w, me, id))],
  ['GET', '/v1/skills', listSkills],
  ['GET', '/v1/skills/categories', () => SKILL_CATEGORIES],
  ['GET', '/v1/skills/:id', skillDetails],
  ['GET', '/v1/skills/:id/assistants', (w, { me, params: [id] }) => {
    skillOf(w, me, id);
    return visibleTo(w, me).filter((a) => a.skill_ids.includes(id)).map((a) => card(a, me));
  }],
  ['GET', '/v1/skills/:id/companion-files/content', skillFile],
  ['GET', '/v1/preferences/:user', (w, { me, params: [id] }) => {
    mine(me, id);
    // Nobody has any before the first time they are written.
    if (!w.preferences.has(id)) throw missing('Preferences');
    return w.preferences.get(id);
  }],
  ['PUT', '/v1/preferences/:user', (w, { me, params: [id], body }) => {
    mine(me, id);
    const before = w.preferences.get(id) ?? { user_id: id, pinned_assistants: [] };
    const { assistants = [], workflows = [], skills = [] } = body?.favorites ?? before.favorites ?? {};
    // What was there is gone when it isn't sent.
    w.preferences.set(id, { ...before, favorites: { assistants, workflows, skills } });
    return w.preferences.get(id);
  }],
  ['GET', '/v1/preferences/:user/favorites/(assistants|skills)', favorites],
];
