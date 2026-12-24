// The facts Rust gives with each dialog of `ctx.codemie`, one invented example of each kind.
/** A name as long as Rust lets one be, of characters that are each drawn as eight. */
export const ENDLESS = `Harbor ${'\u200b\u200c'.repeat(147)}`;
/** One as long, of a letter that is as wide as five others and more. */
export const WIDE = '\ufdfd'.repeat(300);
const SERVER = 'https://codemie.example.com';
const SKILL = {
  plugin: 'Harbor plugin', kind: 'skill', title: 'Harbor review', by: 'Mira Holt', about: 'Reviews a change of project harbor before it is merged.', server: SERVER, name: 'harbor-review',
  kits: ['Jira'], mcp: ['tides'], asks: null,
  left: [{ path: '.DS_Store' }], leftMore: 0, reads: ['docs/style.md'], readsMore: 0,
  runs: [{ start: ', then run', left: 0, end: '' }], runsMore: 0,
};

export const FACTS = {
  sign_in: { plugin: 'Harbor plugin', address: null },
  sign_in_wait: { server: SERVER },
  identity: { name: 'Mira Holt', email: 'mira@example.com', server: SERVER, other: false },
  sign_out: { plugin: 'Harbor plugin', name: 'Mira Holt', server: SERVER },
  tools_unasked: {
    plugin: 'Harbor plugin', assistant: 'Harbor guide', policy: 'auto', why: 'unheld',
    tools: [{ kind: 'model', name: 'Model Small' }, { kind: 'tool', name: 'create_issue', kit: 'Jira' }], more: 0,
  },
  tools: {
    plugin: 'Harbor plugin', chat: 'Release notes', assistant: 'Harbor guide',
    calls: [
      { call: 0, tool: 'send_mail', label: false, helper: null, input: '{\n  "to": "mira@example.com",\n  "text": "The release is out."\n}', cut: false, tooLong: false, missing: false, script: false },
      { call: 1, tool: 'Create Issue', label: true, helper: 'Courier', input: '{\n  "project": "harbor"\n}', cut: false, tooLong: false, missing: false, script: false },
      { call: 2, tool: 'run_script', label: false, helper: null, input: '{}', cut: false, tooLong: false, missing: false, script: true },
    ],
    whole: true, unasked: null,
  },
  policy: { plugin: 'Harbor plugin', chat: 'Release notes', assistant: 'Harbor guide', policy: 'auto', now: 'ask' },
  chat_clear: { plugin: 'Harbor plugin', name: 'Release notes', turns: 12 },
  chat_delete: { plugin: 'Harbor plugin', name: 'Release notes', turns: 12 },
  chat_share: { plugin: 'Harbor plugin', name: 'Release notes', server: SERVER },
  skill_install: {
    ...SKILL,
    files: [{ path: 'SKILL.md', size: 1400, script: false }, { path: 'docs/style.md', size: 0, script: false }, { path: 'scripts/check.sh', size: 320, script: true }],
  },
  skill_update: {
    ...SKILL, folders: ['~/.claude/skills/harbor-review'], edited: ['docs/style.md'], gone: ['docs/old.md', 'notes.md'], aside: ['docs/new.md'],
    files: [
      { path: 'SKILL.md', size: 1400, script: false, change: 'changed' }, { path: 'docs/new.md', size: 90, script: false, change: 'added' }, { path: 'docs/style.md', size: 40, script: false, change: 'same' },
      { path: 'notes.md', size: 12, script: false, change: 'same' }, { path: 'scripts/check.sh', size: 320, script: true, change: 'changed' }, { path: 'scripts/new.sh', size: 20, script: true, change: 'added' },
      { path: 'docs/old.md', size: null, script: false, change: 'removed' }, { path: 'scripts/old.sh', size: null, script: true, change: 'removed' },
    ],
  },
  skill_remove: {
    plugin: 'Harbor plugin', kind: 'skill', title: 'Harbor review', name: 'harbor-review', folders: ['~/.claude/skills/harbor-review', '~/.copilot/skills/harbor-review'],
    files: 3, edited: ['docs/style.md'], others: ['my-notes.md'], more: 0, missing: false,
  },
};
