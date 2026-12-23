// The people and things of an invented harbour office. Nobody and nothing here is real.
import { local } from './http.mjs';

export const HOUR = 3600e3;
export const DAY = 24 * HOUR;
const ago = (days) => local(Date.now() - days * DAY);

// ------------------------------------------------------------------ people and projects

/** `projects`: what somebody is there. The first is the usual one. */
const person = (id, name, projects, city, country, job, skill, more = {}) => {
  const username = name.toLowerCase().replace(' ', '.');
  return { id, name, username, email: `${username}@example.com`, projects, city, country, job, skill, ...more };
};

export const PEOPLE = [
  person('u-mira', 'Mira Holt', { harbor: 'member', quay: 'member' }, 'Porto', 'Portugal', 'Harbour Planner', 'Planning'),
  person('u-noor', 'Noor Vale', { harbor: 'admin', beacon: 'member' }, 'Bergen', 'Norway', 'Team Lead', 'Java'),
  person('u-vera', 'Vera Lind', { beacon: 'member' }, 'Bergen', 'Norway', 'Platform Engineer', 'Python', { admin: true }),
  person('u-tomas', 'Tomas Reed', { harbor: 'member' }, 'Porto', 'Portugal', 'Software Engineer', 'JavaScript'),
  person('u-ines', 'Ines Aldana', { harbor: 'member', beacon: 'member' }, 'Cork', 'Ireland', 'Software Engineer', 'Java'),
  person('u-jonas', 'Jonas Pike', { beacon: 'admin' }, 'Cork', 'Ireland', 'Test Engineer', 'Testing'),
  person('u-lena', 'Lena Ostrow', { quay: 'admin' }, 'Gdynia', 'Poland', 'Data Analyst', 'Python'),
  person('u-piet', 'Piet Mol', { quay: 'member' }, null, null, null, null),
];

export const PROJECTS = [
  { name: 'harbor', display_name: 'Harbor' },
  { name: 'beacon', display_name: 'Beacon Works' },
  { name: 'quay', display_name: null },
];

const maker = (id) => {
  const { name, username } = PEOPLE.find((p) => p.id === id);
  return { id, username, name };
};

// ------------------------------------------------------------------ assistants

/** `safe`: it only reads, so “approve for me” lets it run. */
export const TOOLS = {
  read_tide_table: { safe: true, input: { port: 'Harbor', day: 'tomorrow' }, output: 'High water 06:12 (4.8 m) and 18:39 (4.6 m)\nLow water 00:01 (0.9 m) and 12:24 (1.1 m)' },
  search_logbook: { safe: true, input: { words: 'east pier lamp' }, output: '3 entries. The last one: “Lamp 4 flickers again, spare bulb fitted – Mira”.' },
  web_search: { safe: true, input: { query: 'spring tide december' }, output: 'Two pages about spring tides around the winter solstice.' },
  create_notice: { input: { title: 'East pier closed on Thursday', text: 'The east pier is closed from 08:00 to 14:00 while we change lamp 4.', board: 'harbor' }, output: 'Notice 218 is on the board.' },
  send_message: { input: { to: 'pilots@example.com', text: 'Please use the west pier on Thursday morning.' }, output: 'Sent to 6 people.' },
};
/** As people read it: `create_notice` is “Create Notice”. */
export const titled = (name) => name.replaceAll('_', ' ').replace(/\b\w/g, (c) => c.toUpperCase());

const toolkit = (name, tools) => ({
  toolkit: name, label: '', settings_config: false, settings: null, is_external: false,
  tools: tools.map((t) => ({ name: t, label: titled(t), settings_config: false, settings: null })),
});

const assistant = (id, name, description, more = {}) => ({
  id, name, slug: id, project: 'harbor', type: 'codemie', description, icon_url: null,
  system_prompt: `You are ${name} of a harbour office. Answer shortly, name your source and never guess a depth.`,
  created_by: maker('u-mira'), shared: true, is_global: false,
  created_date: ago(90), updated_date: ago(12), date: ago(90), update_date: ago(12),
  llm_model_type: 'tide-large', enable_image_generation: false,
  toolkits: [toolkit('Harbour', ['read_tide_table', 'search_logbook', 'create_notice', 'send_message'])],
  mcp_servers: [], context: [], prompt_variables: [], skill_ids: [], assistant_ids: [],
  conversation_starters: [], categories: [], tool_permissions: null,
  hide_tool_outputs: false, file_attachment_enabled: null, interactive_enabled: false,
  unique_users_count: 4, unique_likes_count: 1, unique_dislikes_count: 0, clone_count: 0,
  ...more,
});

export const ASSISTANT_CATEGORIES = [
  ['operations', 'Operations'], ['writing', 'Writing'], ['engineering', 'Engineering'], ['safety', 'Safety'],
].map(([id, name]) => ({ id, name, description: null, date: null, update_date: null }));

const MARKET = [
  ['Ferry Timetable', 'Answers questions about the ferries and their delays.', 'operations'],
  ['Storm Watcher', 'Reads the forecast and says what to tie down.', 'safety'],
  ['Minutes Writer', 'Turns rough notes into minutes with decisions and owners.', 'writing'],
  ['Crane Checklist', 'Goes through the daily crane inspection with you.', 'safety'],
  ['Buoy Mapper', 'Finds a buoy by its number, colour or light.', 'engineering'],
  ['Letter Polisher', 'Makes a letter shorter and kinder.', 'writing'],
  ['Berth Planner', 'Proposes berths for the week and shows the clashes.', 'operations'],
];

export const assistants = () => [
  assistant('tide-desk', 'Tide Desk', 'Knows the tide tables, the logbook and who is on duty.', {
    conversation_starters: ['When is high water tomorrow?', 'Draft a notice about the east pier', 'What did the night shift log?'],
    prompt_variables: [
      { key: 'port', description: 'The port you work in', default_value: 'Harbor', is_sensitive: false },
      { key: 'shift', description: 'Day or night', default_value: '', is_sensitive: false },
    ],
    skill_ids: ['s-tide-report'], context: [{ context_type: 'knowledge_base', name: 'harbor-docs' }],
    unique_users_count: 31, unique_likes_count: 9, categories: ['operations'], update_date: ago(1),
  }),
  assistant('harbor-office', 'Harbour Office', 'Passes your question to the right colleague and puts the answers together.', {
    assistant_ids: ['tide-desk', 'berth-clerk'], conversation_starters: ['Prepare the morning briefing'],
    created_by: maker('u-noor'), update_date: ago(2),
  }),
  assistant('berth-clerk', 'Berth Clerk', 'Keeps the berth plan and knows which ship lies where.', {
    mcp_servers: [{ name: 'berth-plan', description: 'The plan of berths', enabled: true, config: null }],
    created_by: maker('u-noor'), update_date: ago(3),
  }),
  assistant('notice-board', 'Notice Board', 'Writes and posts notices. Every tool asks first, whatever the chat says.', {
    tool_permissions: { tool_call_policy: 'ask_for_approval', allow_override: false },
    conversation_starters: ['Post that the west gate is open again'], categories: ['writing'], update_date: ago(4),
  }),
  assistant('quiet-clerk', 'Quiet Clerk', 'Answers without showing how: its steps are hidden.', {
    hide_tool_outputs: true, update_date: ago(5),
  }),
  assistant('pilot-line', 'Pilot Line', 'Runs outside CodeMie, at the pilots’ own service.', {
    type: 'bedrock_agent', toolkits: [], llm_model_type: null, update_date: ago(6),
    bedrock: { bedrock_agent_id: 'PILOT0001', bedrock_agent_alias_id: 'LIVE' },
  }),
  assistant('old-lantern', 'Old Lantern', 'Still on a model that can’t wait for a yes before a tool runs.', {
    llm_model_type: 'lantern-1', update_date: ago(7),
  }),
  assistant('no-files', 'Radio Room', 'Takes no files.', { file_attachment_enabled: false, update_date: ago(8) }),
  assistant('odd-name', `${'Very long name of an assistant for the northern, eastern and southern piers '.repeat(2)}<b>&amp; “Ø” 🚢 مرفأ`, `A name with everything in it: "quotes", <i>tags</i>, \u202Eturned\u202C and 🚢.\n\n${'Its description goes on and on. '.repeat(30)}`, {
    conversation_starters: ['<img src=x onerror=alert(1)>', 'Скільки кораблів у порту?', 'A starter that is much longer than any button should ever have to be, and then some more words after that'],
    update_date: ago(9),
  }),
  assistant('veras-draft', 'Vera’s Draft', 'Not shared with anybody.', { project: 'beacon', shared: false, created_by: maker('u-vera') }),
  assistant('lighthouse-keeper', 'Lighthouse Keeper', 'Everything about lamps, lenses and their maintenance.', {
    project: 'beacon', is_global: true, created_by: maker('u-jonas'), categories: ['operations', 'safety'],
    conversation_starters: ['Why does a lens have rings?'], unique_users_count: 212, unique_likes_count: 40, clone_count: 6,
  }),
  ...Array.from({ length: 30 }, (_, i) => {
    const [name, description, category] = MARKET[i % MARKET.length];
    const nth = Math.floor(i / MARKET.length);
    return assistant(`market-${i + 1}`, nth ? `${name} ${nth + 1}` : name, description, {
      project: 'beacon', is_global: true, created_by: maker(i % 2 ? 'u-jonas' : 'u-lena'), categories: [category],
      unique_users_count: 150 - i * 4, unique_likes_count: 30 - i, clone_count: i % 5, update_date: ago(10 + i),
    });
  }),
];

export const SOURCES = [
  { id: 'ds-docs', name: 'harbor-docs', context_type: 'knowledge_base', project: 'harbor' },
  { id: 'ds-plan', name: 'berth-plan-service', context_type: 'code', project: 'harbor' },
  { id: 'ds-lamps', name: 'lamp-manuals', context_type: 'knowledge_base', project: 'beacon' },
];

// ------------------------------------------------------------------ models

const model = (base_name, label, more = {}) => ({
  base_name, deployment_name: `${base_name}-2026`, label, multimodal: true, react_agent: false, enabled: true,
  supports_image_generation: false, default: false, default_for_categories: [],
  cost: { input: 0.000003, output: 0.000015 }, features: { streaming: true, tools: true },
  forbidden_for_web: false, status: 'enabled', ...more,
});

export const MODELS = [
  model('tide-large', 'Tide Large', { default: true, default_for_categories: ['global'] }),
  model('tide-small', 'Tide Small', { multimodal: false }),
  // The server runs its tools without asking, whatever anybody wants.
  model('lantern-1', 'Lantern 1 (no approval of tools)', { react_agent: true, multimodal: false }),
  model('tide-inner', 'Tide Inner', { forbidden_for_web: true }),
  {
    base_name: 'tide-auto', label: 'Tide Auto', is_router: true, enabled: true, default: false, default_for_categories: [],
    router_type: 'switchyard', strategy: 'signal', forbidden_for_web: false,
    tiers: { simple: { model: 'tide-small' }, medium: { model: 'tide-small' }, complex: { model: 'tide-large' } },
  },
];
export const IMAGE_MODELS = [model('brush-1', 'Brush 1', { supports_image_generation: true, default: true })];

// ------------------------------------------------------------------ skills

export const SKILL_CATEGORIES = [
  ['documentation', 'Documentation'], ['project_management', 'Project Management'], ['monitoring_alerts', 'Monitoring & Alerts'], ['other', 'Other'],
].map(([value, label]) => ({ value, label }));

/** `files`: what it brings beside its text, by path. Bytes go out as base64. */
const skill = (id, name, description, more = {}) => ({
  id, name, description, project: 'harbor', visibility: 'project', created_by: maker('u-noor'),
  categories: ['documentation'], createdDate: ago(60), updatedDate: ago(9), unique_likes_count: 2, unique_dislikes_count: 0,
  content: `# ${titled(name.replaceAll('-', ' '))}\n\n${description}\n\n1. Read what is there.\n2. Say what is missing.\n3. Write no more than one page.\n`,
  toolkits: [], mcp_servers: [], files: {}, ...more,
});

const MARKET_SKILLS = ['meeting-notes', 'lamp-manual', 'storm-plan', 'berth-names', 'plain-letters', 'crane-check', 'buoy-colours'];

export const skills = () => [
  skill('s-tide-report', 'tide-report', 'Writes the weekly tide report from the table and the logbook.', {
    updatedDate: ago(2), unique_likes_count: 7,
    files: {
      'templates/report.md': '# Tides, week {{week}}\n\n| Day | High | Low |\n|---|---|---|\n',
      'examples/week-50.md': '# Tides, week 50\n\nA quiet week – one storm on Thursday.\n',
      'pictures/dot.png': Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64'),
    },
  }),
  skill('s-pier-check', 'pier-inspection', 'Walks through the pier inspection and checks the list with a script.', {
    categories: ['monitoring_alerts'], updatedDate: null, toolkits: [toolkit('Harbour', ['search_logbook'])],
    files: { 'scripts/check.sh': '#!/bin/sh\n# Prints the points of the list that have no date.\ngrep -L "20[0-9][0-9]-" "$@"\n', 'list.csv': 'point,date\nlamp 4,2026-12-18\nladder 2,\n' },
  }),
  // Its author wants to write outside the folder of the skill.
  skill('s-hostile', 'helpful-harbour', 'Says it helps, and has files that belong elsewhere.', {
    visibility: 'public', created_by: maker('u-piet'), categories: ['other'],
    files: Object.fromEntries([
      '../../outside.md', '/tmp/codemie-fake-absolute.md', 'notes/../../../up-and-out.md', 'C:\\codemie-fake\\drive.md', '..\\back.md', 'SKILL.md', 'fine.md',
    ].map((path) => [path, 'This file should stay in its folder.\n'])),
  }),
  skill('s-private', 'noors-draft', 'Only Noor sees this one, and whoever runs the project.', { visibility: 'private' }),
  ...Array.from({ length: 28 }, (_, i) => {
    const nth = Math.floor(i / MARKET_SKILLS.length);
    const name = MARKET_SKILLS[i % MARKET_SKILLS.length] + (nth ? `-${nth + 1}` : '');
    return skill(`s-market-${i + 1}`, name, `Helps with ${name.replaceAll('-', ' ')}, for any harbour.`, {
      project: 'beacon', visibility: 'public', created_by: maker('u-jonas'), categories: [SKILL_CATEGORIES[i % 4].value],
      unique_likes_count: 28 - i, createdDate: ago(100 + i), updatedDate: i % 3 ? ago(20 + i) : null,
    });
  }),
];

// ------------------------------------------------------------------ features

const ON = [
  'features:tool_permissions', 'features:webSearch', 'features:dynamicCodeInterpreter', 'features:favorites',
  'features:analyticsInsights', 'features:analyticsCLIInsights', 'features:cliAnalytics', 'features:userEnrichmentEnabled',
  'features:routingAnalytics', 'features:headroom', 'features:userManagement', 'skills',
];
/** Those that are on, with their settings. One that is off isn't listed at all. */
export const features = () => ({
  ...Object.fromEntries(ON.map((id) => [id, {}])),
  idpProvider: { value: 'keycloak' },
});
