# Flows: one way for any user to describe how Connect handles their messages

Date: 2026-12-11. Status: design, awaiting approval.

## Why

People who adopt Connect bring a way of working they already run somewhere else: how they reply and in whose voice, what counts as urgent, which channels they watch and what "answered" means there. Today Connect can hold only part of that, and only across two screens that overlap:

- **Communication Rules** (Reply Twin): who a rule applies to, mode (auto-reply, auto-draft, digest, off), when to reply, which playbook.
- **Workflows** (Automations 2.0): when it runs, what it reads, instructions, what it does (report, Today card, draft or send a reply, create tasks).

Neither can recognise an item by meaning ("this is a budget request"), change how an item shows in the Inbox (lane, tag, SLA, menu-bar count), follow an item's state over time, or decide "answered" by a list of people. Setting up either means filling a long form.

Any Connect user should be able to describe their flow in Connect's own screens, and, when it is worth sharing, pack it as a plugin for colleagues.

## Goals

1. One concept, **flow**, replaces Workflows and Communication Rules in the UI and the engine.
2. A flow can: listen to mail, chats and channels or run on a schedule; match by sender, channel, keywords or meaning; mark the item (lane, tag, SLA, counts in the menu bar); track its state; read knowledge; use a skill; act (draft, reply, post, task, card, notify, report).
3. A user can start a flow by describing it in plain words; Claude fills the form; the user reviews and tests it on recent messages before turning it on.
4. Any flow can be packed as a plugin and installed by a colleague, who fills in their own values (senders, channels, vault) and can then edit it.
5. The menu-bar icon shows a count: Needs reply, unacknowledged Critical, and items marked by flows as counting.

Worked examples the design must cover without code beyond one plugin step:

| Example | When / match | Mark | Track | Read + skill | Do |
|---|---|---|---|---|---|
| Budget requests | mail, subject keywords or meaning "a request to approve or fund a budget" | Critical, tag "budget", counts | open → asked for details → approved | knowledge vault, budget skill that checks the CodeMie project exists (`codemie sdk projects get`, an approved command, section 4a) | draft reply, add task |
| Client channels | every channel whose name contains "support" | Needs reply, tag "client", SLA 4 working hours, counts while open | open → answered when someone on the "answering" list replies after the client's latest post | none | notify when SLA is near |
| Reply in my voice | 1:1 chats and mail from a domain | none | none | sender's knowledge page, voice skill | draft reply (or send with approval) |

## Non-goals

- No new knowledge store. Knowledge stays a vault connected in place through the Knowledge plugin.
- No visual node editor or branching graphs. A flow is one linear form.
- No code editor inside Connect. Logic a form cannot express ships as a plugin step.
- No change to how sending is confirmed: manual replies still go through prepare/confirm; automatic sends still pass the existing Autopilot gates.

## Anti-goals (a failure even if it works)

- Setting up a simple rule takes longer than today's Communication Rule form.
- Meaning matches starve drafts and meeting notes of the two Claude slots.
- A shared plugin carries someone's sender lists, channel ids, knowledge or tokens.
- Installing a shared flow sends anything before the user has reviewed it.
- An update to a shared plugin silently overwrites a user's edits.
- A skill runs a command the user never approved, or a changed skill keeps an approval given to its earlier version.

## Constraints

- Claude runs share `MAX_PARALLEL = 2` (`src-tauri/src/ai/runner.rs`) and the job-claim limits in the repository.
- Plugins: at most 10 skills and 20 scripts per manifest (`plugins/manifest.rs`); marketplaces are local folders or git repos (`plugins/market.rs`).
- Channels need `ChannelMessage.Read.All`, which some tenants grant only with admin consent; today only watched channels are synced (`graph.rs`, `watched_channels_for_connection`).
- Native response shape changes regenerate the contract fixtures (`ui/test/fixtures/contract/`).
- Workspace writes go through the store's `mutate`; new Tauri commands register in `app_page_only`.
- A folder run today gets `Read,Grep,Glob,Skill` in `dontAsk` mode, no Bash, no MCP (`FOLDER_READ_TOOLS`, `MCP_JSON` in `ai/command.rs`); a skill that calls a CLI loads but its call is refused.

## Approaches

**A. Grow Workflows into flows (picked).** Add Match by meaning, Mark, Track and a Skill picker to the Workflows form; Communication Rules become a flow preset; "Pack as plugin" exports a flow and its skills. One engine, one list. Cost: migrating existing rules and a longer form, offset by presets and plain-words setup.

**B. Keep both screens and add "Inbox rules" for match and mark.** Less migration, but one flow (budget requests) is split across an Inbox rule and a Workflow, the split that blocks adoption today.

**C. Every flow is a plugin; the screen writes plugin code.** Sharing is built in, but every small change is a plugin release and runs inside plugin limits; a simple personal rule becomes heavy.

The user picked A: flows are made in Connect's own screens, and packing into a plugin is an extra step only for sharing.

## Design

### 1. The flow record

A flow is the existing `automation` record (`automations/rules.rs`) with a `version: 2` and these sections. Fields that exist today keep their names.

| Section | What it holds | New vs today |
|---|---|---|
| **When** | `schedule`, `manual`, or `item` events: new mail, chat or channel message, unanswered for N minutes, meeting events, task overdue | `item` groups the existing message events and lets one flow listen to several surfaces |
| **Match** | senders, channels (by ref or name pattern), keywords, subject keywords, @mention/name, and `meaning: {describe, examples[]}` | name patterns, subject-only keywords and meaning are new |
| **Mark** | `lane` (critical, reply, waiting, fyi, low), `tag`, `slaHours` (working hours), `counts` | new |
| **Track** | `states[]` (default open, waiting, done) and transitions: my reply, their reply, reply by someone on `answeredBy[]`, manual | new |
| **Read** | existing read set, knowledge vault, reference folders, and `lookup: sender \| thread \| none` (vault pages matching the sender or thread) | lookup is new |
| **Skill** | none, a voice playbook, a plugin skill, or a folder skill (vault `.claude/skills/` included), and `commands[]`: the skill's declared commands the user approved for this flow (section 4a) | replaces the Twin playbook picker and covers plugin skills; commands are new |
| **Do** | draft reply, reply (with approval or auto, through Autopilot gates), post to a chat or channel, add task, Today card, notify, report, and `steps[]` from plugins | plugin steps are new |

Validation keeps today's limits (name 80, prompt 4000, cooldown, hourly cap) and adds: at most one meaning match per flow, at most 5 examples, at most 8 track states, at most 5 approved commands.

### 2. Matching by meaning

- Cheap filters (surface, sender, channel, keywords) run first; only items that pass reach the meaning check.
- After each sync, one batched Claude call judges the new items against every enabled flow's meaning description and returns `{flowId, sourceId, match, why}`. It uses a small model, runs with no tools and no folder access, treats message text as data, and has a 30 s timeout. *(Builder's call on model choice, within these limits.)*
- Results are cached per (flow, source) so an item is judged once per flow version.
- The batch counts as one background job in the existing priority order (below interactive drafts), with a per-hour cap on judged items, shown in Settings.

### 3. Marks and states change the Inbox

- Each match writes an `item_mark` record keyed by (flow, conversation): lane, tag, SLA due time, counts, state. A conversation is a mail thread, a chat, or a channel thread. A new message in a conversation that already has an open mark updates that mark (the SLA restarts from the other side's latest message); it does not add a second one. *(Designer's call.)*
- Marks sit on top of today's projection in `workspace/inbox.rs`, they don't replace it. Order of precedence, highest first: the user's manual lane override (`decisions`) → flow marks (highest lane among a conversation's marks; tags joined; earliest SLA shown) → today's rules (critical keyword and sender `rule` records, Waiting logic, channel filtering, automated-sender exclusion). A flow mark lifts an item past the automated-sender exclusion and channel filtering, because the user matched it on purpose (budget requests often come from a system sender). When a mark is `done` or removed, the row falls back to whatever today's rules give. Today's critical rules stay as they are; they are not converted. *(Designer's call.)*
- A row shows its tags and state as badges and offers the flow's manual transitions ("Mark approved"). Bulk mark-processed applies to a selection.
- State transitions run on sync: my reply → `waiting`; their reply → back to the first state; a reply by someone on `answeredBy[]` after the other side's latest message → `done`. `done` removes the mark from counts and lanes.
- SLA uses the user's working hours from Settings; a flow can notify when an SLA is within 30 minutes.

### 3a. What runs when a flow matches

- A flow whose Do has only Mark, Track, notify or Today card does not start a Claude run: matching, marking and state changes happen in the sync round. Only Do actions that need writing (draft, reply, post, report, a Skill) queue an `automation_run` job. *(Designer's call; keeps watch-only flows off the two Claude slots.)*
- Several flows may match one conversation. All of them mark (merged as above). Only one flow writes a reply or draft per conversation per incoming message: the first in the Flows list order, which the user can reorder. The others log "skipped: another flow replied". A plugin step's `stop` stops only its own flow. *(Designer's call.)*

### 3b. Channels a flow names

- A channel Match by name pattern ("name contains support") matches against the joined-channels catalog Connect already loads, and the matched channels join the watched set, the same way an automation's `trigger.channels` does today. No new consent beyond the existing opt-in Channels capability; the form shows the matched channels and says so when the capability is off or the tenant refused consent. *(Designer's call.)*

### 4. Plugin steps: logic a form can't express

- A plugin registers named steps: `ctx.flows.provideStep(id, {label, settings, run})`. `run(item, context)` returns `{mark?, state?, draftNotes?, tasks?, stop?}` and cannot send.
- The flow form lists installed steps under Do; a step's own settings appear inline.
- Steps run in the plugin sandbox with its time limit; a failing step logs to the flow's run and the flow continues without it.
- Example: a budget-field check that returns which required fields are missing as `draftNotes` and sets the state to "asked for details".

### 4a. Skill commands: a skill that calls a CLI

A skill often does its work through a CLI (the budget skill checks a project with `codemie sdk projects get <code>`). Flows let such a skill run, only the commands it names and only after the user approves them for that flow.

- **Declared by the skill.** The skill's `SKILL.md` frontmatter lists them in `allowed-tools`, as Bash prefix patterns: `Bash(codemie sdk projects get:*)`. Nothing else in the skill grants a command.
- **Accepted patterns.** Plain words followed by an optional trailing `:*`; no shell operators (`;`, `&&`, `|`, `>`, backticks, `$(`), no globbing before the end. Refused as the first word: shells and interpreters (`sh`, `bash`, `zsh`, `python*`, `node`, `osascript`, `ruby`, `perl`), `env`, `eval`, `sudo`, and generic network clients (`curl`, `wget`, `nc`). A refused pattern shows in the form with the reason; the rest stay usable.
- **Approved per flow.** Picking the skill shows its commands, each off. The user turns on the ones the flow may run; the approved list (`commands[]`) is saved with a hash of the skill's `SKILL.md`. When the skill's file changes (edit, plugin update) and its declared commands change, the flow's approval is cleared and the flow shows "Skill commands changed, review". A change that keeps the same commands keeps the approval. *(Designer's call.)*
- **How the run gets them.** A run with approved commands adds `Bash` to the folder run's tools and passes each approved pattern as an allow rule (`--allowedTools "Bash(codemie sdk projects get:*)"`); the mode stays `dontAsk`, so any other command is refused, not asked. Runs without approved commands are built exactly as today. Edit runs (`acceptEdits`) never get commands.
- **Where it runs.** The working folder is the vault as today. `PATH` is the one Connect resolves for its own tools, so the bundled `codemie` CLI is found; the run's environment is the same reduced set a profile run gets, with no Microsoft tokens or plugin secrets.
- **Seen afterwards.** Each command the run executed, with its exit code and the first 2 KB of output, goes into the flow's run log. A command that fails is the skill's business: the run continues, and the skill's instructions say what the draft says then (the budget skill: "could not check the project; confirm it exists").
- **Not for every Claude call.** The meaning judge (section 2), Describe it and Test on the last 7 days never get commands.
- **Shared flows.** A flow installed from a plugin arrives with its skills' commands listed and all of them off; approval is never carried in the plugin (section 7).

### 5. Creating a flow

- **Flows** replaces the Workflows and Communication Rules tabs. A list shows each flow's name, what it listens to, last run and today's matches.
- **New flow** offers presets (Reply in my voice, Watch channels for unanswered posts, Detect requests and draft a reply, Daily brief, plus today's workflow templates) and a **Describe it** box.
- Describe it: Claude turns the description into a flow record (validated against the schema; unknown chats, channels and senders are resolved against the user's synced lists or left for the user to pick). The filled form opens for review; nothing is saved until the user saves.
- **Test on the last 7 days** runs When, Match and Mark on cached messages and lists what would match, with lane, tag and state. It drafts and sends nothing. For a meaning match it judges up to 50 items that passed the cheap filters, as one interactive-priority job the user starts with a button; it does not count against the hourly background cap, and its results are not cached as real matches. *(Designer's call.)*
- New flows start off; the user turns them on.

### 6. Communication Rules become a preset

- "Reply in my voice" is a flow with When = item on the rule's target, Match = the rule's relevance, Skill = the playbook, Do = draft or reply with approval or auto.
- On first start after the update, each `comm_rule` converts to a flow with the same behaviour and the old record is kept read-only for one release. The conversion is logged in the Audit Log.
- The rule's `digest` mode becomes a Do action, **Catch-up digest only**, which writes the activity row as today and nothing else.
- The Twin reply pipeline (settle time, burst delivery, Autopilot gates, caps, collision check) becomes the executor for any flow's Reply action, so all automatic sends share one set of gates. This changes today's Workflows that reply on their own (`writeReplyMode: auto_confident`): they gain settle time and the Autopilot caps. Their draft and approval modes behave as today. *(Designer's call: one set of send gates is safer than two.)*
- The Inbox's per-conversation Twin pill sets the mode on the matching flow, or creates a "Reply in my voice" flow for that conversation.

### 7. Packing and sharing

- **Share as plugin** on a flow writes a plugin folder: `echo-plugin.json` with a new `flows` key listing flow files, the skills the flow uses (copied into `skills/`, max 10), and `requires` naming any plugin steps it uses.
- Personal values become plugin settings asked on install: sender lists, channel picks, `answeredBy`, the knowledge vault, working hours. The export shows which values were turned into settings and refuses to include message text, tokens or file paths outside the plugin.
- The folder can be added to a local or git marketplace as today.
- Installing creates the flows switched off, with settings filled from the install sheet and every skill command unapproved; the user reviews, approves the commands they want and turns the flows on.
- On a plugin update: untouched flows update; edited flows keep the user's version and show "Update available" with a diff to accept or skip.

### 8. Menu-bar count

- The tray (`workspace/mod.rs`) shows a number next to the icon: Needs reply rows + unacknowledged Critical + items whose marks count, one per conversation.
- Settings has an on/off toggle; the count is hidden at zero.

### 9. Prerequisite fix

- The Inbox reply box always prepares `chat_reply` for Teams items (`ui/workspace/app.js`), so replies to channel posts fail. It must prepare `channel_reply` for channel sources. Flows that reply in channels depend on this.

## Build order

1. Channel reply fix and menu-bar count (independent, small).
2. Flow record v2, Mark, Track, Inbox projection changes, and the Flows list replacing Workflows (existing automations load as flows unchanged).
3. Meaning match (batched judge, cache, caps) and Test on the last 7 days.
4. Communication Rules conversion and the shared Reply executor.
5. Describe it and presets.
6. Skill commands (section 4a) and plugin steps (`ctx.flows.provideStep`).
7. Share as plugin, install, and update with diff.

Each step ships on its own and leaves Connect working.

## Left to the builder

- Model choice and batch size for the meaning judge, within the limits in section 2.
- Exact form layout, as long as a preset flow can be saved with only When and one Match field filled.
- Record and contract fixture names for `item_mark`.
- How the conversion handles a comm rule whose target no longer exists (skip and log is fine).

## Open risks

- Tenants without admin consent for `ChannelMessage.Read.All` cannot run channel flows; the form must say so instead of failing silently.
- Meaning matches cost Claude time; the per-hour cap and batching must keep interactive drafts responsive with two slots.
- Skill commands rely on Claude Code's Bash prefix rules to refuse everything else; tests must cover a compound command (`codemie sdk projects get x && rm -rf ~`) and a refused first word being refused in `dontAsk` mode, on the bundled Claude Code version.
- Converting Communication Rules touches the auto-send path; the conversion needs fixture tests that replay today's `twin-rule-cases.json` through the new executor with identical outcomes.
