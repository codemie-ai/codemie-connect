// Analytics of the fake CodeMie. Every figure is counted from two invented lists: what was used
// (`uses`) and what coding agents did (`sessions`). So the reports agree with each other, and a
// role sees what follows from its rows. They are the same each day, counted back from today.
import { DAY, HOUR, PEOPLE, PROJECTS } from './data.mjs';
import { has, missing, paged, refuse } from './http.mjs';

const DAYS = 120;
/** The storage of coding agents forgets what is older, whatever is asked. */
const RAW = 90 * DAY;
const KINDS = ['assistant', 'workflow', 'datasource', 'cli'];
const REPOSITORIES = { harbor: ['harbor/tide-api', 'harbor/berth-ui'], beacon: ['beacon/lamp-control'], quay: ['quay/crane-log'] };
const FRAMEWORKS = ['Plan first', 'Test first', 'Just chat'];
const PROMPTS = [
  'Add a retry to the tide client', 'Why does the berth plan forget the last ship?', 'Write tests for the depth check', 'Rename lamp to light everywhere',
  'The table is empty after midnight', 'Draw the tide curve with less points', 'Explain this migration', 'Make the crane log readable on a phone',
];
const MODELS = ['tide-large', 'tide-small', 'lantern-1'];
const TOOLS = ['Read', 'Edit', 'Bash', 'Grep', 'Write', 'Task'];

const at0 = (at) => at - (at % DAY);
const round = (n, digits = 2) => Math.round(n * 10 ** digits) / 10 ** digits;
const sum = (rows, of) => rows.reduce((all, r) => all + (typeof of === 'string' ? r[of] ?? 0 : of(r)), 0);
const count = (rows, of) => new Set(rows.map((r) => r[of]).filter((v) => v != null)).size;
function by(rows, of) {
  const groups = Map.groupBy(rows, typeof of === 'string' ? (r) => r[of] : of);
  return [...groups];
}

/** Numbers that look like chance and are always the same. */
function dice(seed) {
  return (sides) => {
    seed = (seed * 48271) % 0x7fffffff;
    return sides === undefined ? seed / 0x7fffffff : seed % sides;
  };
}

export function figures() {
  const roll = dice(4242);
  const today = at0(Date.now());
  const [uses, sessions] = [[], []];
  const free = PEOPLE.flatMap((p) => Object.keys(p.projects).map((project) => ({ user: p.id, project })));
  for (let day = 0; day < DAYS; day++) {
    for (const who of free) {
      const at = today - day * DAY + (7 + roll(12)) * HOUR + roll(60) * 60e3;
      if (at > Date.now() || new Date(at).getUTCDay() % 6 === 0 && roll(4)) continue;
      const cost = round(0.05 + roll() * 1.6, 4);
      uses.push({ ...who, at, kind: KINDS[[0, 0, 0, 1, 2][roll(5)]], model: MODELS[roll(3)], cost, tokens: Math.round(cost * 90_000), assistant: ['Tide Desk', 'Harbour Office', 'Berth Clerk', 'Notice Board'][roll(4)] });
      if (roll(3)) continue;
      const turns = 1 + roll(9) * roll(9);
      const tools = turns * (2 + roll(6));
      const inTokens = turns * 1500;
      const session = {
        // One in nine belongs to no project, one in seven to no repository.
        id: `5e2f0000-0000-4000-8000-${String(sessions.length + 1).padStart(12, '0')}`, ...who, at: at + HOUR > Date.now() ? at - 3 * HOUR : at,
        project: roll(9) ? who.project : null, repository: roll(7) ? REPOSITORIES[who.project][roll(REPOSITORIES[who.project].length)] : null,
        branch: roll(6) ? ['main', 'feat/tide-curve', 'fix/empty-table'][roll(3)] : null, client: ['claude-code', 'codemie-code', 'other'][roll(3)],
        prompt: PROMPTS[roll(PROMPTS.length)], model: MODELS[roll(2)], framework: FRAMEWORKS[roll(3)], turns, tools, good: tools - roll(3), ms: turns * 95_000,
        files: roll(4) ? roll(12) : 0, added: roll(400), removed: roll(120), input: inTokens, output: turns * 900, read: turns * (20 + roll(160)) * 1000, made: turns * 2_100,
        cost: round(turns * 0.11 + roll() * 0.6, 4), depth: tools + turns,
      };
      if (!session.files) Object.assign(session, { added: 0, removed: 0 });
      sessions.push(session);
      uses.push({ ...who, at: session.at, kind: 'cli', model: session.model, cost: session.cost, tokens: tokens(session), assistant: null });
    }
  }
  return { uses, sessions };
}
const tokens = (s) => s.input + s.output + s.read + s.made;

// ------------------------------------------------------------------ what is asked, and by whom

const wrong = (why) => refuse(400, 'This can’t be asked', why);
const PERIODS = { last_hour: 1 / 24, last_6_hours: 1 / 4, last_24_hours: 1, last_7_days: 7, last_30_days: 30, last_60_days: 60, last_year: 365 };

function span(q) {
  const now = Date.now();
  const back = (days, end = now) => (days < 7 ? end - days * DAY : at0(end) - days * DAY);
  const period = q.get('time_period');
  if (period !== null) {
    if (!PERIODS[period]) throw wrong(`There is no period ${period}`);
    return [back(PERIODS[period]), now];
  }
  const [from, to] = ['start_date', 'end_date'].map((name) => q.get(name) && Date.parse(q.get(name)));
  if (to > now) throw wrong('The end is in the future');
  if (from > (to ?? now)) throw wrong('The start is after the end');
  return [from ?? back(30, to ?? now), to ?? now];
}

const names = (q, name) => q.get(name)?.split(',').map((n) => n.trim()).filter(Boolean) ?? [];
const whoIs = (name) => PEOPLE.find((p) => [p.id, p.username, p.email].includes(name));
const emailOf = (id) => PEOPLE.find((p) => p.id === id).email;

/** The rows somebody may see. What isn't theirs is left out without a word. */
function scoped(rows, { me, q }, { agents = false } = {}) {
  let [from, to] = span(q);
  if (agents) from = Math.max(from, to - RAW);
  const people = names(q, 'users').map((name) => {
    const found = whoIs(name);
    // Only the reports on coding agents take an unknown name for one without rows.
    if (!found && !agents) throw wrong(`Nobody is called ${name}`);
    return found?.id;
  });
  const projects = names(q, 'projects');
  const lost = q.get('is_project_unattributed') === 'true';
  const mine = (r) => r.user === me.id && (agents || me.projects[r.project]);
  return rows.filter((r) => r.at >= from && r.at <= to && (me.admin || me.projects[r.project] === 'admin' || mine(r))
    && (!people.length || people.includes(r.user)) && (lost ? me.admin && !r.project : !projects.length || projects.includes(r.project)));
}

// ------------------------------------------------------------------ the two shapes

const about = (q) => {
  const now = new Date().toISOString();
  const list = (name) => (q.get(name) ? names(q, name) : null);
  const asked = { time_period: q.get('time_period') ?? 'custom', start_date: q.get('start_date'), end_date: q.get('end_date'), users: list('users'), projects: list('projects') };
  return { timestamp: now, data_as_of: now, filters_applied: asked, execution_time_ms: 41.5, snapshot: null };
};
/** Money that isn't known is null, and says so beside it. */
const spend = (value, prefix = '') => ({ [`${prefix}spend_unavailable`]: value === null, [`${prefix}spend_partial`]: false, [`${prefix}spend_missing_amount`]: null });

function metrics(q, list) {
  const one = ([id, label, value, format = null, more = {}]) => ({
    id, label, type: 'number', format, value: value === null ? null : round(value), description: null, fixed_timeframe: null, secondary_metrics: null,
    ...(format === 'currency' ? spend(value) : {}), ...more,
  });
  return { data: { metrics: list.map(one) }, metadata: about(q) };
}

/** `columns`: id, label and kind: `string`, `currency` or a number. The totals are those of all pages. */
function table(q, columns, rows, { whole = false, fixed = null } = {}) {
  const money = columns.filter(([, , kind]) => kind === 'currency').map(([id]) => id);
  const flagged = (row) => Object.assign({}, row, ...money.map((id) => spend(row[id], `${id}_`)));
  const full = rows.map(flagged);
  const { items, page, size, total } = whole ? { items: full, page: 0, size: Math.max(rows.length, 1), total: rows.length } : paged(q, full, 20, 1000);
  const summed = columns.filter(([id, , kind]) => kind !== 'string' && !id.startsWith('unique_')).map(([id]) => [id, round(sum(rows, id))]);
  return {
    data: {
      columns: columns.map(([id, label, kind]) => ({ id, label, type: kind === 'string' ? 'string' : 'number', format: kind === 'currency' ? kind : null, description: null })),
      rows: items, totals: flagged(Object.fromEntries(summed)),
    },
    metadata: about(q), pagination: { page, per_page: size, total_count: total, has_more: (page + 1) * size < total }, fixed_timeframe: fixed,
  };
}

const down = (field) => (a, b) => (b[field] ?? -1) - (a[field] ?? -1);

// ------------------------------------------------------------------ Insights

function costs(rows) {
  const of = (kind) => rows.filter((r) => r.kind === kind);
  const cost = (kind) => round(sum(of(kind), 'cost'), 4);
  const used = (kind) => sum(of(kind), 'tokens');
  return {
    assistant_cost: cost('assistant'), workflow_cost: cost('workflow'), datasource_cost: of('datasource').length ? cost('datasource') : null, cli_cost: cost('cli'),
    total_cost: round(sum(rows, 'cost'), 4), assistant_tokens: used('assistant'), workflow_tokens: used('workflow'), datasource_tokens: used('datasource'), llm_tokens: sum(rows, 'tokens'),
  };
}
const COSTS = [
  ['assistant_cost', 'Assistants', 'currency'], ['workflow_cost', 'Workflows', 'currency'], ['datasource_cost', 'Data sources', 'currency'], ['cli_cost', 'Coding agents', 'currency'],
  ['total_cost', 'Total', 'currency'], ['assistant_tokens', 'Assistant tokens'], ['workflow_tokens', 'Workflow tokens'], ['datasource_tokens', 'Data source tokens'], ['llm_tokens', 'All tokens'],
];

function budgets({ me, q, w }) {
  const reset = Date.UTC(new Date().getUTCFullYear(), new Date().getUTCMonth() + 1, 1);
  const left = reset - Date.now();
  const until = `${Math.floor(left / DAY)} days ${Math.floor(left % DAY / HOUR)} hours ${Math.floor(left % HOUR / 60e3)} mins`;
  const own = w.figures.uses.filter((u) => u.user === me.id && u.at > at0(Date.now()) - 30 * DAY);
  const row = (project_name, spent, limit, is_shared_limit = false, total = round(spent / limit * 100)) => ({
    project_name, current_spending: round(spent), budget_reset_at: new Date(reset).toISOString(), time_until_reset: until, budget_limit: limit, total, is_shared_limit, ...spend(spent), is_default: false,
  });
  const cost = (rows) => sum(rows, 'cost');
  // The first project, one's own budgets, the other projects. A project's share is that of
  // everybody, beside what one spent oneself.
  const shared = ([name]) => row(name, cost(own.filter((u) => u.project === name)), 500, true, 61.4);
  const [first, ...others] = Object.entries(me.projects).map(shared);
  const of = (is) => cost(own.filter((u) => (u.kind === 'cli') === is));
  const mine = [row(me.username, of(false), 50), row(`${me.username} (cli)`, of(true), 40), row(`${me.username} (premium)`, 9.3, 10)];
  const columns = [
    ['project_name', 'Budget', 'string'], ['current_spending', 'Spent', 'number', 'currency'], ['budget_reset_at', 'Starts again', 'string', 'timestamp'], ['time_until_reset', 'Time left', 'string'],
    ['budget_limit', 'Limit', 'number', 'currency'], ['total', 'Used', 'number', 'percentage'], ['is_shared_limit', 'Shared', 'boolean'],
  ].map(([id, label, type, format = null]) => ({ id, label, type, format }));
  return { data: { columns, rows: [first, ...mine, ...others] }, metadata: { ...about(q), filters_applied: {} } };
}

function summary({ q, uses }) {
  const cli = uses.filter((u) => u.kind === 'cli');
  const all = sum(uses, 'tokens');
  return metrics(q, [
    ['total_money_spent', 'Money spent', sum(uses, 'cost'), 'currency', { spend_partial: true, spend_missing_amount: 1.2 }], ['platform_cost', 'Platform', sum(uses, 'cost') - sum(cli, 'cost'), 'currency'], ['cli_cost', 'Coding agents', sum(cli, 'cost'), 'currency'],
    ['embedding_cost', 'Embeddings', uses.length ? null : 0, 'currency'], ['total_tokens', 'Tokens', all], ['total_input_tokens', 'Input tokens', all * 0.08], ['total_output_tokens', 'Output tokens', all * 0.04], ['total_cached_input_tokens', 'Cached tokens', all * 0.8],
    ['total_cache_creation_tokens', 'Tokens written to the cache', all * 0.08], ['cli_invoked', 'Coding agents started', cli.length], ['webhooks_invoked', 'Webhooks', 0], ['unique_assistants_invoked', 'Assistants used', count(uses, 'assistant')],
    ['unique_workflows_invoked', 'Workflows used', uses.some((u) => u.kind === 'workflow') ? 2 : 0], ['mcps_invoked', 'MCP servers used', uses.length ? 2 : 0], ['skills_invoked', 'Skills used', uses.length ? 5 : 0],
  ]);
}

/** Always the last week in steps of three hours. A step without anything has no figure. */
function week({ w, me, q }) {
  const free = new URLSearchParams([...q].filter(([name]) => ['users', 'projects'].includes(name)));
  free.set('time_period', 'last_7_days');
  const uses = scoped(w.figures.uses, { me, q: free });
  const end = Date.now() - (Date.now() % (3 * HOUR));
  const rows = Array.from({ length: 56 }, (_, i) => {
    const at = end - (55 - i) * 3 * HOUR;
    const cost = (kind) => {
      const here = uses.filter((u) => u.kind === kind && u.at >= at && u.at < at + 3 * HOUR);
      return here.length ? round(sum(here, 'cost'), 4) : null;
    };
    return { time: new Date(at).toISOString().replace('.000Z', '+00:00'), assistants_spent: cost('assistant'), workflows_spent: cost('workflow'), datasources_spent: cost('datasource'), cli_spent: cost('cli') };
  });
  const columns = [['time', 'Time', 'string'], ['assistants_spent', 'Assistants', 'currency'], ['workflows_spent', 'Workflows', 'currency'], ['datasources_spent', 'Data sources', 'currency'], ['cli_spent', 'Coding agents', 'currency']];
  return table(q, columns, rows, { whole: true, fixed: 'Last 1 week' });
}

function people({ w, me, q }) {
  // Who sees everybody searches the accounts, the others get those with rows of theirs.
  const all = me.admin && w.features['features:userManagement'];
  const projects = names(q, 'projects');
  const found = all
    ? PEOPLE.filter((p) => has(q.get('search'), p.name, p.username, p.email) && (!projects.length || projects.some((name) => p.projects[name])))
    : by(scoped(w.figures.uses, { me, q }), 'user').map(([id]) => PEOPLE.find((p) => p.id === id));
  return { data: { users: found.map(({ id, name, email }) => ({ id, name, email })), total_count: found.length }, metadata: about(q) };
}

const INSIGHTS = {
  budget_usage: budgets,
  summaries: summary,
  'engagement/weekly-histogram': week,
  users: people,
  'projects-activity': ({ q, uses }) => table(q, [['project_name', 'Project', 'string'], ['unique_users', 'People'], ...COSTS],
    by(uses, 'project').map(([project_name, rows]) => ({ project_name, unique_users: count(rows, 'user'), ...costs(rows) })).sort(down('total_cost'))),
  'users-activity': ({ q, uses }) => table(q, [['user_email', 'Person', 'string'], ['unique_projects', 'Projects'], ...COSTS],
    by(uses, 'user').map(([id, rows]) => ({ user_email: emailOf(id), unique_projects: count(rows, 'project'), ...costs(rows) })).sort(down('total_cost'))),
  'llms-expenses': ({ q, uses }) => table(q, [['model_name', 'Model', 'string'], ['total_cost_usd', 'Money spent', 'currency']], [
    ...by(uses, 'model').map(([model_name, rows]) => ({ model_name, total_cost_usd: round(sum(rows, 'cost'), 4) })).sort(down('total_cost_usd')),
    ...(uses.length ? [{ model_name: 'unknown', total_cost_usd: null }] : []),
  ]),
  'top-agents-usage': ({ q, uses }) => table(q, [['assistant_name', 'Assistant', 'string'], ['invocations', 'Used'], ['money_spent', 'Money spent', 'currency'], ['unique_users', 'People'], ['recent_user', 'Last used by', 'string']],
    by(uses.filter((u) => u.assistant), 'assistant').map(([assistant_name, rows]) => ({ assistant_name, invocations: rows.length, money_spent: round(sum(rows, 'cost'), 4), unique_users: count(rows, 'user'), recent_user: emailOf(rows[0].user) })).sort(down('invocations'))),
  'mcp-servers': ({ q, uses }) => table(q, [['mcp_name', 'MCP server', 'string'], ['total_requests', 'Requests']],
    ['berth-plan', 'weather'].map((mcp_name, i) => ({ mcp_name, total_requests: Math.floor(uses.length / (i + 2)) })).filter((r) => r.total_requests)),
};

const SAVINGS = {
  'routing/summary': ({ q, uses }) => {
    const cost = sum(uses, 'cost');
    return metrics(q, [['total_original_cost', 'Spent', cost, 'currency'], ['total_classifier_cost', 'Cost of choosing', cost * 0.01, 'currency'], ['total_estimated_max_cost', 'Without choosing', cost * 1.4, 'currency'], ['total_potential_savings', 'Saved', cost * 0.39, 'currency'], ['request_count', 'Requests', uses.length * 6], ['session_count', 'Sessions', uses.length], ['llm_classifier_count', 'Chosen by a model', uses.length], ['heuristic_count', 'Chosen by a rule', uses.length * 5]]);
  },
  'headroom/summary': ({ q, uses }) => {
    const all = sum(uses, 'tokens');
    return metrics(q, [['tokens_original', 'Tokens before', all * 1.25], ['tokens_compacted', 'Tokens sent', all], ['tokens_saved', 'Tokens saved', all * 0.25], ['saved_percent', 'Saved', 20, 'percentage'], ['request_count', 'Requests', uses.length * 6], ['session_count', 'Sessions', uses.length]]);
  },
};

// ------------------------------------------------------------------ CLI Insights

const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const DEPTHS = [['1', 1], ['2-5', 5], ['6-10', 10], ['11-20', 20], ['21-50', 50], ['51-100', 100], ['100+', Infinity]];
const deep = (sessions, ends) => ends.map(([name, end], i) => [name, sessions.filter((s) => s.turns <= end && s.turns > (ends[i - 1]?.[1] ?? 0)).length]);
/** The sessions that use a tool: the later in the list, the fewer. */
const tooled = (sessions) => TOOLS.map((name, i) => [name, sessions.filter((s) => s.tools > i * 7)]).filter(([, rows]) => rows.length);

const CLI = {
  'cli-summary': ({ w, me, q, sessions }) => {
    const recent = (days) => count(w.figures.sessions.filter((s) => s.at > Date.now() - days * DAY && (me.admin || me.projects[s.project] === 'admin' || s.user === me.id)), 'user');
    return metrics(q, [['unique_users', 'People', count(sessions, 'user')], ['dau', 'People today', recent(1), null, { fixed_timeframe: 'Last 1 day' }], ['mau', 'People this month', recent(30), null, { fixed_timeframe: 'Last 1 month' }], ['unique_sessions', 'Sessions', sessions.length], ['cli_cost', 'Money spent', sum(sessions, 'cost'), 'currency'], ['total_tokens', 'Tokens', sum(sessions, tokens)], ['unique_projects', 'Projects', count(sessions, 'project')], ['unique_repos', 'Repositories', count(sessions, 'repository')]]);
  },
  'cli-agents': ({ q, sessions }) => table(q, [['client_name', 'Agent', 'string'], ['total_usage', 'Used']], by(sessions, 'client').map(([client_name, rows]) => ({ client_name, total_usage: sum(rows, 'depth') })).sort(down('total_usage'))),
  'cli-tools': ({ q, sessions }) => table(q, [['tool_name', 'Tool', 'string'], ['session_count', 'Sessions']], tooled(sessions).map(([tool_name, rows]) => ({ tool_name, session_count: rows.length }))),
};
const CLI_INSIGHTS = {
  'cli-insights-session-depth': ({ q, sessions }) => table(q, [['range', 'Questions', 'string'], ['count', 'Sessions']], deep(sessions, DEPTHS).map(([range, n]) => ({ range, count: n }))),
  // Days and hours without anything are missing.
  'cli-insights-weekday-pattern': ({ q, sessions }) => table(q, [['weekday', 'Day', 'string'], ['activity_count', 'Activity']],
    by(sessions, (s) => new Date(s.at).getUTCDay()).sort(([a], [b]) => a - b).map(([day, rows]) => ({ weekday: WEEKDAYS[day], activity_count: sum(rows, 'depth') }))),
  'cli-insights-hourly-usage': ({ q, sessions }) => table(q, [['hour', 'Hour'], ['activity_count', 'Activity']],
    by(sessions, (s) => new Date(s.at).getUTCHours()).sort(([a], [b]) => a - b).map(([hour, rows]) => ({ hour, activity_count: sum(rows, 'depth') }))),
};
const ENRICHED = Object.fromEntries([['country', 'Country', 'country'], ['city', 'City', 'city'], ['job-title', 'Job title', 'job'], ['primary-skill', 'Main skill', 'skill']].map(([path, label, field]) => {
  const id = path.replace('-', '_');
  return [`cli-insights-by-enriched-user-${path}`, ({ q, sessions }) => table(q, [[id, label, 'string'], ['user_count', 'People'], ['total_cost', 'Money spent', 'currency']],
    by(sessions, (s) => PEOPLE.find((p) => p.id === s.user)[field] ?? 'No HR Data').map(([name, rows]) => ({ [id]: name, user_count: count(rows, 'user'), total_cost: round(sum(rows, 'cost'), 4) })).sort(down('total_cost')))];
}));

// ------------------------------------------------------------------ AI Attribution

const LISTS = { subscription_types: [], project_origins: [] };
const PRICED = { cost_incomplete: false, unpriced_models: [], cost_unknown: null };
const NONE = { cost_usd: 0, session_count: 0, cost_incomplete: false, unpriced_models: [] };
const PAID = { funding: { api_based: NONE, subscription: NONE, unknown: NONE }, personal_billed: NONE };
const dated = (at) => new Date(at).toISOString().slice(0, 10);
const share = (part, all) => (all ? round(part / all * 100, 1) : 0);

const answered = (data, more = {}) => ({
  data, metadata: { timestamp: new Date().toISOString(), data_as_of: dated(Date.now() - DAY), execution_time_ms: 96.2, unpriced_models: [], catalog_source: 'yaml', cost_incomplete: false }, ...more,
});
const pages = (q, rows) => {
  const { items, page, size, total } = paged(q, rows, 20, 1000);
  return { rows: items, pagination: { page, per_page: size, total_count: total, has_more: (page + 1) * size < total } };
};
const net = (rows) => sum(rows, 'added') - sum(rows, 'removed');
const totals = (rows) => ({
  session_count: rows.length, turns: sum(rows, 'turns'), cost_usd: round(sum(rows, 'cost'), 4), files_changed: sum(rows, 'files'), lines_added: sum(rows, 'added'), lines_removed: sum(rows, 'removed'), net_lines: net(rows),
  tool_calls: sum(rows, 'tools'), tool_calls_success: sum(rows, 'good'), tool_success_rate: share(sum(rows, 'good'), sum(rows, 'tools')), ...LISTS, ...PRICED,
});
const cached = (rows) => round(sum(rows, 'cost') * 0.4, 4);
const perCall = (rows) => Math.round(sum(rows, (s) => s.read + s.made) / Math.max(1, sum(rows, 'turns') * 3));
const dead = (rows) => rows.filter((s) => s.cost && !s.files);

const sessionRow = (s) => ({
  trace_id: s.id, developer_name: emailOf(s.user), user_email: emailOf(s.user), repository: s.repository, branch: s.branch, prompt: s.prompt, start_time: new Date(s.at).toISOString(), duration_ms: s.ms, model_name: s.model, turns: s.turns,
  summary_state: 'final', summary_metrics: [], tool_call_count: s.tools, tool_calls_total: s.tools, api_call_count: s.turns * 3, input_tokens: s.input, output_tokens: s.output, cache_read_tokens: s.read, cache_creation_tokens: s.made, ctx_per_call: perCall([s]),
  cost_usd: s.cost, cost_available: s.depth % 17 !== 0, cost_incomplete: false, unpriced_models: [], net_lines: s.files ? s.added - s.removed : null, bloat_pct: 40, delivery_framework: s.framework, subscription_type: 'codemie', project_origin: 'linked_folder', route_note: null, routing_label: null,
});

/** The hour and the day of the week (0 is Monday) at a place. */
function clock(zone) {
  let format;
  try {
    format = new Intl.DateTimeFormat('en-GB', { timeZone: zone, weekday: 'short', hour: 'numeric', hourCycle: 'h23' });
  } catch {
    throw refuse(422, `There is no time zone ${zone}`);
  }
  return (at) => {
    const { weekday, hour } = Object.fromEntries(format.formatToParts(at).map((p) => [p.type, p.value]));
    return [(WEEKDAYS.indexOf(weekday) + 6) % 7, +hour];
  };
}

/** Rows by a field, those without one at the end: beside the page and its count when `apart`. */
function grouped(q, rows, field, apart, more = () => ({})) {
  const name = field === 'project' ? 'project_name' : field;
  const all = by(rows, field).map(([value, of]) => ({ [name]: value, ...totals(of), ...more(of) }));
  const found = all.filter((r) => (r[name] !== null || !apart) && has(q.get('search'), r[name])).sort(down(field === 'project' ? 'cost_usd' : 'session_count'));
  const page = pages(q, found);
  if (apart && !page.pagination.has_more && !q.get('search')) page.rows.push(...all.filter((r) => r[name] === null));
  return page;
}

function listSessions({ q, sessions }) {
  const repositories = names(q, 'repositories');
  const [branch, framework, lost, bare] = [q.get('branch'), q.get('framework'), q.get('is_unattributed') === 'true', q.get('is_branch_unattributed') === 'true'];
  if (bare && (branch || !repositories.length)) throw refuse(422, 'A session without a branch needs its repository');
  const sort = { start_time: (s) => s.at, cost_usd: (s) => s.cost, ctx_per_call: (s) => perCall([s]) }[q.get('sort_by') ?? 'start_time'];
  if (!sort) throw refuse(422, 'sort_by: not one it knows', []);
  const found = sessions.filter((s) => (!repositories.length || repositories.includes(s.repository)) && (!lost || !s.repository) && (!branch || s.branch === branch) && (!bare || !s.branch)
    && (!framework || s.framework === framework) && has(q.get('search'), s.prompt, s.repository, s.branch)).sort((a, b) => sort(b) - sort(a));
  const { items, page, size, total } = paged(q, found, 20, 1000);
  return answered({ sessions: items.map(sessionRow), page, per_page: size, total });
}

function oneSession(w, me, id) {
  const s = w.figures.sessions.find((one) => one.id === id);
  // Somebody else's isn't there either.
  if (!s || !(me.admin || me.projects[s.project] === 'admin' || s.user === me.id)) throw missing('Session');
  const part = (n) => ({ input_tokens: Math.round(s.input / n), output_tokens: Math.round(s.output / n), cache_read_tokens: Math.round(s.read / n), cache_creation_tokens: Math.round(s.made / n), cost_usd: round(s.cost / n, 4) });
  const none = { input_tokens: null, output_tokens: null, cache_read_tokens: null, cache_creation_tokens: null, cost_usd: null };
  const events = Array.from({ length: s.turns * 3 }, (_, i) => {
    const call = i % 3 !== 2;
    return { timestamp: new Date(s.at + i * 30_000).toISOString(), event_type: call ? 'tool_call' : 'api_request', model_name: call ? null : s.model, ...(call ? none : part(s.turns)), reasoning_tokens: null, tool_name: call ? TOOLS[i % TOOLS.length] : null };
  });
  const dispatch = (label, kind, start_offset_ms, duration_ms, n) => ({ label, kind, start_offset_ms, duration_ms, ...part(n) });
  return answered({
    // The two figures per call are only in the list.
    ...sessionRow(s), api_call_count: 0, ctx_per_call: 0, events,
    dispatches: [dispatch('Session', 'session', 0, s.ms, 1), dispatch('reviewer', 'agent', Math.round(s.ms * 0.4), Math.round(s.ms * 0.3), 5), dispatch('tide-report', 'skill', -900, null, 9)],
    tools: TOOLS.slice(0, 3).map((tool_name) => ({ tool_name, call_count: Math.ceil(s.tools / 3), success_count: Math.ceil(s.tools / 3), success_rate: 100, ...LISTS })),
    active_ms: Math.round(s.ms * 0.7), agent_count: 1, skill_count: 1, cache_read_cost_usd: cached([s]), tool_calls_success: s.good, tool_success_rate: share(s.good, s.tools), harness_name: s.client === 'claude-code' ? 'Claude Code' : 'CodeMie Code',
  });
}

const listOf = (rows, key, value) => rows.map(([name, n]) => ({ [key]: name, [value]: n, ...LISTS })).filter((r) => r[value]);

const ATTRIBUTION = {
  overview: ({ sessions: rows }) => answered({
    kpis: {
      total_sessions: rows.length, total_cost_usd: round(sum(rows, 'cost')), api_cost_usd: round(sum(rows, 'cost')), subscription_cost_usd: 0, duration_ms: sum(rows, 'ms'), total_turns: sum(rows, 'turns'), total_tool_calls: sum(rows, 'tools'),
      tool_call_success_rate: share(sum(rows, 'good'), sum(rows, 'tools')), total_files_changed: sum(rows, 'files'), net_lines: net(rows), dead_sessions: dead(rows).length, total_input_tokens: sum(rows, 'input'), total_output_tokens: sum(rows, 'output'),
      total_cache_creation_tokens: sum(rows, 'made'), total_cache_read_tokens: sum(rows, 'read'), total_tokens: sum(rows, tokens), cache_read_cost_usd: cached(rows), bloat_pct: rows.length ? 40 : 0, avg_context_per_call: perCall(rows), ...PRICED, ...LISTS,
    },
    daily_buckets: by(rows, (s) => dated(s.at)).sort(([a], [b]) => a.localeCompare(b)).map(([day, of]) => ({ day, net_lines: net(of), ...LISTS })),
    model_breakdown: listOf(by(rows, 'model').map(([name, of]) => [name, of.length]), 'model_name', 'session_count'), ...PAID,
  }),
  users: ({ q, sessions }) => {
    const rows = by(sessions, 'user').map(([id, of]) => ({
      developer_name: emailOf(id), user_email: emailOf(id), user_id: id, session_count: of.length, input_tokens: sum(of, 'input'), output_tokens: sum(of, 'output'), cost_usd: round(sum(of, 'cost'), 4), cache_read_tokens: sum(of, 'read'), cache_creation_tokens: sum(of, 'made'),
      turns: sum(of, 'turns'), tool_calls: sum(of, 'tools'), last_active: new Date(Math.max(...of.map((s) => s.at))).toISOString(), tool_success_rate: share(sum(of, 'good'), sum(of, 'tools')), top_model: of[0].model, net_lines: net(of), daily_activity: [], ...LISTS, ...PRICED, ...PAID,
    })).sort(down('cost_usd'));
    const { items, total } = paged(q, rows, 1000, 1000);
    return answered({ rows: items, avg_session_duration_ms: sessions.length ? Math.round(sum(sessions, 'ms') / sessions.length) : null, total_count: total, chart: null, ...PAID });
  },
  projects: ({ q, sessions }) => answered(grouped(q, sessions, 'project', false, (of) => ({ repository_count: count(of, 'repository'), repositories: null, ...PAID }))),
  repositories: ({ q, sessions }) => answered({ ...grouped(q, sessions, 'repository', q.get('unattributed_last') === 'true', (of) => ({ project_name: of[0].project, branches: null, ...PAID })), ...PAID }),
  branches: ({ q, sessions }) => {
    if (!q.get('repository')) throw refuse(422, 'repository: which one?', []);
    return answered(grouped(q, sessions.filter((s) => s.repository === q.get('repository')), 'branch', true));
  },
  tools: ({ sessions: rows }) => answered({
    tool_usage: tooled(rows).map(([tool_name, of]) => ({ tool_name, call_count: Math.round(sum(of, 'tools') / 4), success_count: Math.round(sum(of, 'good') / 4), success_rate: share(sum(of, 'good'), sum(of, 'tools')), ...LISTS })),
    tokens_by_model: listOf(by(rows, 'model').map(([name, of]) => [name, sum(of, tokens)]), 'model_name', 'total_tokens'), skills_invoked: listOf([['tide-report', Math.floor(rows.length / 3)], ['meeting-notes', Math.floor(rows.length / 5)]], 'name', 'count'),
    agent_subtypes: listOf([['reviewer', Math.floor(rows.length / 2)]], 'name', 'count'), slash_commands: listOf([['/review', Math.floor(rows.length / 4)]], 'name', 'count'),
  }),
  activity: ({ q, sessions }) => {
    const when = clock(q.get('tz') ?? 'UTC');
    const heat = Array.from({ length: 7 }, () => Array(24).fill(0));
    sessions.forEach((s) => {
      const [day, hour] = when(s.at);
      heat[day][hour]++;
    });
    return answered({ heat, by_hour: heat[0].map((_, h) => sum(heat, (day) => day[h])), by_weekday: heat.map((day) => day.reduce((a, b) => a + b)) });
  },
  efficiency: ({ sessions: rows }) => {
    const [worst] = rows.toSorted((a, b) => perCall([b]) - perCall([a]));
    const lost = dead(rows);
    return answered({
      kpis: { avg_context_per_call: perCall(rows), worst_session_ctx_per_call: worst ? perCall([worst]) : null, worst_session_prompt: worst?.prompt ?? null, worst_session_trace_id: worst?.id ?? null, cache_read_cost_usd: cached(rows), bloat_pct: rows.length ? 40 : 0, total_cost_usd: round(sum(rows, 'cost')) },
      dead_sessions: { count: lost.length, pct_of_sessions: share(lost.length, rows.length), wasted_cost_usd: round(sum(lost, 'cost')), avg_cost_per_dead: lost.length ? round(sum(lost, 'cost') / lost.length) : null },
      // Other borders than in CLI Insights.
      session_depth: deep(rows, [['1', 1], ['2-5', 5], ['6-10', 10], ['11-25', 25], ['26-50', 50], ['50+', Infinity]]).map(([bucket, n]) => ({ bucket, count: n })),
      code_changes: { files_changed: sum(rows, 'files'), files_written: Math.floor(sum(rows, 'files') / 4), files_edited: Math.ceil(sum(rows, 'files') * 3 / 4), net_lines: net(rows) }, ...PAID,
    });
  },
  frameworks: () => ({ data: FRAMEWORKS }),
  sessions: listSessions,
};

// ------------------------------------------------------------------ which there are

const under = (reports, feature, status, message, agents) => Object.entries(reports).map(([path, make]) => [path, { make, feature: `features:${feature}`, status, message, agents }]);
const REPORTS = new Map([
  ...under(INSIGHTS, 'analyticsInsights', 403, 'This feature is not available'),
  ...under(CLI, 'analyticsInsights', 403, 'This feature is not available'),
  ...under(CLI_INSIGHTS, 'analyticsCLIInsights', 403, 'This feature is not available'),
  ...under(ENRICHED, 'userEnrichmentEnabled', 403, 'What is known of people is not enabled for this server'),
  ...under(SAVINGS, 'routingAnalytics', 404, 'The savings feature is not available').slice(0, 1),
  ...under(SAVINGS, 'headroom', 404, 'The savings feature is not available').slice(1),
  ...under(Object.fromEntries(Object.entries(ATTRIBUTION).map(([path, make]) => [`cli-analytics/${path}`, make])), 'cliAnalytics', 404, 'The analytics feature is not available', true),
]);

/** What happens to some reports from the start: see `control.report`. */
export const usual = () => new Map([
  ['cli-insights-by-enriched-user-city', { fail: 500 }], ['top-agents-usage', { wait: 4000 }], ['mcp-servers', { empty: true }],
]);

async function report(w, { me, q, params: [path] }) {
  const session = /^cli-analytics\/sessions\/([\w-]+)$/.exec(path)?.[1];
  const known = REPORTS.get(session ? 'cli-analytics/sessions' : path);
  if (!known) throw refuse(404, 'There is no such report');
  if (!w.features[known.feature]) throw refuse(known.status, known.message);
  const { wait = 0, fail, empty } = w.reports.get(path) ?? {};
  if (wait) await new Promise((done) => setTimeout(done, wait));
  if (fail) throw refuse(fail, 'This report failed', 'Nobody knows why.');
  if (session) return oneSession(w, me, session);
  const about = { w, me, q };
  const none = (rows) => (empty ? [] : rows);
  return known.make({
    ...about,
    get uses() { return none(scoped(w.figures.uses, about)); },
    get sessions() { return none(scoped(w.figures.sessions, about, known)); },
  });
}

export const routes = [['GET', '/v1/analytics/*', report]];
