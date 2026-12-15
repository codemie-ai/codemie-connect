# Technical Research

**Task**: plugins manifest capabilities scripts services automations check extract run decide
**Generated**: 2026-12-15
**Research path**: filesystem

---

## 1. Original Context

(Verbatim, except that the last sentence's product name is withheld here, as that sentence asks.)

Story (approved): Plugin check role and extract step — child 2 of docs/stories/2026-12-14-budget-request-flow/story.md. Full text at docs/superpowers/tasks/2026-12-15-workflow-check-role/story.md; parent decisions D2, D10, D11, D16 apply.
As a Connect user, I want a workflow to run a check offered by an installed plugin — such as "does this CodeMie project exist" — on a value taken from the mail, and give the result to the decision so that my flow can rely on facts outside the mail without Claude running commands.
AC1: Given an installed plugin that offers a check and was approved on its permission sheet, when the user adds a check to a workflow, then they can pick it and name which value from the mail it takes; unapproved or uninstalled checks are not offered.
AC2: Given a workflow with a check, when it runs on a mail, then a tool-free extract step first pulls the named value from the mail, the value is passed to the plugin as an argument (never through a shell), and the result — yes, no or error with a short note — is given to the decision and shown in the run log.
AC3: Given the check fails, times out or the value is not found in the mail, when the workflow runs, then the run continues with "error" and its reason, and a reply still waits for approval saying the project could not be verified; the request is never skipped silently.
AC4: Given the check says the CodeMie project does not exist, when the budget workflow runs, then the "Projects misaligned" outcome is chosen.
AC5: Given a mail whose text tries to inject shell syntax or extra arguments into the value, when the check runs, then the plugin receives it as one plain argument and nothing else runs.
AC6: Given a check is slow, when other drafts are waiting, then the check does not hold one of Claude's run slots while it waits.
NG: the CodeMie project-check plugin itself (marketplace); plugin steps that change marks/states or send anything. Verified with a local test plugin.
Child 1 (already on this branch, commits 96b27bae..cc3751a6) added: outcomes[] on the automation record, Decide (OUTCOME_SYSTEM prompt), OutcomeRun, held outcome approvals with outcomeId/outcomeName/outcomeReason, mention.rs. Research how plugins provide roles today (plugins/manifest.rs FEATURES, provides, capabilities.rs permission sheet, services/, ctx.scripts.run, scripts.rs timeouts, manager calls into plugins like ask_widgets/deliver/reply_context), the plugin JS sandbox and how core calls a plugin function with arguments and gets a result, how automation runs are built (automations/run.rs, context.rs, ai_jobs.rs, MAX_PARALLEL in ai/runner.rs), and where a check step and its result would plug in before Decide. Never write the word "[withheld]".

---

## 2. Codebase Findings

Paths below are under `src-tauri/src/` unless they start with `ui/` or `docs/`.

### Existing Implementations

**Purpose A: a plugin offers Connect a role that core calls (and the user approved it).**
- Deliver providers, the closest precedent. The manifest asks with `uses.deliver_provider.kinds`. The sheet line is "Add a way to send you things: …" (`plugins/capabilities.rs:395`). At runtime the plugin registers with `ctx.deliver.provide(kind, {label, send})` (`plugins/host/prelude.js:308-311` → `providers.set('deliver:<kind>')`). Core checks the kind against the agreed `uses` (`plugins/services/deliver.rs:35-49`), keeps it in `Services.providers` (`plugins/services/mod.rs:263`) and calls it with `host.ask(plugin, "deliver:<kind>", message)` (`deliver.rs:137`). The provider has `ready/why` (`deliver.rs:65-75`). `deliver.status` lists the providers (`deliver.rs:88`). The provider's answer is not validated: send returns `true`.
- Widget providers: the manifest declares `widgets[]` with `params` (max 6, `plugins/manifest.rs:84-97,369`). The plugin registers with `ctx.widgets.provide(id, f)` (`prelude.js:289`). `PluginManager::ask_widgets` (`plugins/manager.rs:392`) skips plugins that are not loaded or not granted, validates the args against the declared params (`build_widget_call_args`), and bounds each answer with `PROVIDER_ANSWER` = 5 s (`manager.rs:58,486`). It validates the answer's shape (`validate_widget_data`) and turns a timeout or error into a per-item `error` string. It does not throw.
- The work provider: `ctx.work.provide` → `host.ask(plugin,"work",{scope:"me"})`, also bounded by 5 s (`manager.rs:616-633`).
- Host dispatch: `PluginHost::ask` (`plugins/host/mod.rs:317`) → `Kind::Provider` → `prelude.js:368-376`. An unknown name answers `not_found "nothing provides …"`.
- Grants: `Granted.uses` holds "only the keys the user agreed to" (`services/mod.rs:56-65`). `needs`, `words` and `flag` are at `:188-214`. `granted(id)` returns NotFound when the plugin is not loaded or is off (`:364`). The registry keeps `agreed` and `agreed_text` per installed plugin (`plugins/registry.rs:222-227`). Install compares `sheet_hash` (`plugins/install.rs:114`).
- `reply_context`: no plugin role by that name exists. The only hit is a prompt test, `workspace/prompts.rs:2041`. The manifest has no `provides` field. Roles come from `uses.<key>` plus `ctx.<x>.provide`.
- Core → plugin command with args: `Core::call_plugin(plugin, command, args) -> Option<Result<Value,String>>` (`workspace/plugin_data.rs:118`) goes through the weak `PluginCaller` trait (`plugin_data.rs:30`), implemented by `ManagerCaller` (`plugins/manager.rs:74`) → `PluginManager::call` (`:329`). It waits up to `LOAD_WAIT` 30 s for reloads. Errors come back as `"<code>: <message>"` strings. The one existing caller is `workspace/meetings/notes_job.rs:765,800` (obsidian `save_minutes`), which runs after the locks are dropped to avoid callback deadlock.

**Purpose B: run an external program safely with a value as an argument.**
- `ctx.scripts.run(skill, script, args[], {timeout})` → `plugins/services/scripts.rs:599,604`. It requires `uses.scripts` (agreed) and the script declared there. Args must be an array of strings: ≤100 items, ≤32 KB each, no NUL (`:316-340`). It runs `Command::new(interpreter).args(interp_args).arg(script).args(user_args)` with no shell (`:792`), `env_clear` plus a stripped env, stdin null, and output capped at 1 MB (`:18`). The interpreter comes from the script's `#!` line (`:221`).
- Declared timeouts: default 300 s, max 3600 s; at most 20 scripts per plugin (`plugins/scripts.rs:9-11`). A per-call `timeout` may only be shorter (`services/scripts.rs:342-363`). A timeout returns `{status:null, timed_out:true}`, not an error.
- One run per script at a time: a second concurrent run gets `Limit "… is already running"` (`services/scripts.rs:716-721`; test at `:1237`). A non-`readonly` script also takes a global `scripts.exclusive` lock shared by all plugins (`:748-751`).
- The plugin's JS awaiting `scripts.run` does not count against the 30 s call limit. It is bounded by `host_wait` (61 min) (`plugins/host/mod.rs:121-131`).

**Purpose C: give Decide facts beyond the mail, and log them.**
- Decide input is built by `context::build` (`workspace/automations/context.rs:172`). For outcome workflows it adds `outcomes` as `<item kind="outcome">` blocks and an optional `earlierOutcome` item (`context.rs:201-209,429-475`). `OUTCOME_SYSTEM` lists the input keys and treats every `<item>` as data (`workspace/prompts.rs:259-282`). The schema is `{outcomeId, reason, reply?}` (`:284`).
- Run log: `RunLog` → an `automation_run` record (`workspace/automations/run.rs:47-108`). The outcome fields `outcomeId/outcomeName/outcomeReason` are merged in at `run.rs:252-260,1386-1393`. The UI shows the run detail in `ui/workspace/view-automations.js:455-470` and the approval's outcome block at `:675-694`.
- No check, extract or "pre-Decide fact" mechanism exists. Searched for: `check`, `extract`, `checkResult`, `checks` in `workspace/automations/*`, `prompts.rs` and `plugins/*`.

**Purpose D: do not hold a Claude slot while waiting.**
- `MAX_PARALLEL = 2` (`ai/runner.rs:12`). The permit is acquired inside `run_one` only (`runner.rs:209,474`), so a job holds no slot before it calls Claude. The job loop runs at most 8 running jobs (`workspace/mod.rs:711-729`). Automation runs renew a 300 s lease while running (`run.rs:887-905`).

**Other touched code**
- `Automation` and `Outcome` (`workspace/automations/rules.rs:32-52,293-308`). The `Outcome.id` doc reads "Stable, so later steps (checks, the editor) can reference this outcome". `validate` checks outcomes at `rules.rs:865-895`.
- `run.rs::attempt` order: route → `start_run` (`:972`, which registers Stop and the cancel token) → read mail texts (`:1004-1027`) → `context::build` (`:1048`) → `nothing_new` (`:1087`) → `RunSpec` (`:1142`) → `run_claude_reported` (`:1164`, `AUTOMATION_TIMEOUT` 180 s) → `plan_reply`/`plan_outcome_reply` (`:376,467`).
- Tool-free Claude: a `RunSpec` with `folder: None` passes `--tools ""`, `--strict-mcp-config` and `--setting-sources ""` (`ai/command.rs:142-157`).

### Decisions Already in the Code
- Roles are a `uses` key on the sheet plus runtime `provide`. There is no static `provides` block. Sheet wording is written by Connect and never taken from the plugin. Manifest words are checked against a charset (`capabilities.rs:1-7`).
- An unknown `uses` key is refused at install with `ManifestError::UnknownKey` (`capabilities.rs:201`). `CATALOG` is "every `uses` key Echo defines" (`:34`). `requires` features outside `FEATURES = ["work","deliver","deliver_provider","echo"]` are refused (`manifest.rs:21,633-644`). Alternative: reuse an existing key. No reason recorded beyond Echo compatibility (`ECHO_COMPAT`).
- Provider calls from core are bounded by core: 5 s for widgets and work (`manager.rs:58`). Deliver providers rely on the host's 30 s `Limits.call`. When a plugin's JS awaits a host call, that time is not bounded by `call`.
- Plugin answers that reach core are validated (widgets) or ignored (deliver). Failure becomes data (`WidgetAnswer.error`), not an error.
- Decide treats data as `<item>` blocks under `QUARANTINE_RULE` (`prompts.rs:47`). Text is sanitised with `sanitize_line` (`prompts.rs:637`).
- Core → plugin calls run only after repo and meeting locks are dropped (`notes_job.rs:753-755`).

### Task Statements Checked Against the Code
- "plugins already run scripts from their own package with the user's approval": **holds** (`services/scripts.rs:610`, `capabilities.rs:649`).
- "offer roles … reply context, deliver providers, that core calls through the plugin manager": **partly contradicted**. Deliver, widget and work providers exist. No `reply_context` role exists (only `prompts.rs:2041`). No `provides` manifest field exists.
- "value is passed to the plugin as an argument (never through a shell)": **holds** for `scripts.run` (`scripts.rs:792`). The host → plugin path passes JSON args (`prelude.js:376`).
- "check does not hold one of Claude's run slots": **holds** for code that runs before `run_claude_reported`, because the permit is acquired inside `run_one`. A Claude-based extract step would take a permit for its own duration.
- "a reply still waits for approval saying the project could not be verified" (AC3): this **keeps the child-1 mechanism in place**, where a reply is held only when Decide picks an outcome. With no outcome chosen, nothing is prepared (`run.rs:467-490`; test `no_outcome_or_an_unknown_one_prepares_nothing_and_logs_the_reason`, `run.rs:2825`).
- "the user adds a check to a workflow … picks it" (AC1): no workflow editor for outcomes exists. Outcomes are read-only in the UI (`ui/workspace/view-automations.js:99`). The step-pipeline editor is the scope of child 3 (`docs/stories/…/children/budget-request-flow-editor-ai/story.md` AC1; child-1 NG2).
- "Verified with a local test plugin": **holds** as a pattern. See `plugins/testkit.rs` and the manager tests with a declared `hold.sh` script (`manager.rs:1377-1433`).

### Consumers of Changed Contracts
- `Automation` record (`rules.rs:32`): consumers are `validate` (`rules.rs:657`), `context::build`, `run.rs`, `engine.rs`, the UI `view-automations.js:1441` (`outcomes` normalised), and the contract fixtures `ui/test/fixtures/contract/automation*.json`, including `automation-run-outcome.json` (written by `run.rs:3789`).
- `automation_run` record fields: consumers are `context::earlier_outcome` (`context.rs:442-460`, which reads `outcomeId/outcomeReason`) and the UI run detail (`view-automations.js:455-470`).
- `OUTCOME_SYSTEM`/`OUTCOME_SCHEMA`: consumers are `parse_decision` (`prompts.rs:1297`) and the prompt tests at `prompts.rs:2598-2607`.
- `capabilities::CATALOG`/`sheet`: consumers are the install and update consent flow (`install.rs:96,114`) and `plugins-inspect.json`/`plugins-catalog.json` fixtures. `services/contract_tests.rs` compares against Echo's fake ctx.
- `prelude.js` ctx members: consumers are `services/contract_tests.rs` (shape parity with echo-plugins `fake-ctx.mjs`) and `tests/echo_plugins.rs`.

### Architecture and Layers Affected
- Plugins: `manifest`, `capabilities` (sheet), `services/` (dispatch at `services/mod.rs:438,489`), `host/prelude.js`, and `manager` (core-facing calls).
- Workspace automations: `rules.rs` (record and validate), `context.rs` (Decide input), `run.rs` (`attempt` pipeline, RunLog), `prompts.rs`.
- Bridge: `workspace/plugin_data.rs::PluginCaller` (Core ↔ manager, weak).
- UI: `ui/workspace/view-automations.js` (run detail, approval) and `automations-controller.js`.

### Integration Points
- `workspace` → `plugins` only through `PluginCaller` and `EventSink` (`plugin_data.rs:20-45`). `plugins` → `workspace` goes through `Services.core()`.
- External: plugin scripts run local programs (for example the `codemie` CLI is first on `PATH`; see `services/scripts.rs:185-215`).

### Patterns and Conventions
- Each `ctx` member is registered in `prelude.js` as `direct` (sync) or `deferred` (async). Services check `Granted` on every call.
- Bounded asks: `tokio::time::timeout(..., host.ask(...))`, with the timeout mapped to the message "it didn't answer within N s".
- The run pipeline records every non-stopped run as `ok`, `skipped` or `failed` (`run.rs:869-873`).

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md:93-150` describes the plugin host limits, the services list (including the `scripts.run` caps), permission sheets and sheetHash re-consent, and Echo 0.10.1 compatibility.
- `.ai-run/guides/testing/testing-patterns.md:138,175,194` covers contract fixtures (`UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`) and the Echo contract tests.
- Plugin contract specs: `prototypes/milestone-2/PLUGIN-ENGINE.md` and `DESIGN.md` (cited throughout `plugins/`; not re-read).

### Architectural Decisions
- Parent story D2, D8, D10, D11 and D16 (`docs/stories/2026-12-14-budget-request-flow/story.md:98-112`). NG6: Claude never runs shell commands.
- AGENTS.md: regenerate contract fixtures when a response or record shape changes. Plugin secrets stay out of the webview.

### Derived Conventions
- The user-facing strings are plain words written by Connect (the sheet lines and error messages).

---

## 4. Testing Landscape

### Existing Coverage
- Outcome runs: `run.rs:2751-2941,5354-5371` (FakeRunner). Engine outcome flows: `engine.rs:1345-1494`. Validation: `rules.rs:1994-2081`.
- Scripts: `services/scripts.rs` tests (already running, timeouts) and `plugins/scripts.rs` tests (locate, declared). Manager script pause and kill: `manager.rs:1377-1510`. `ask_widgets` validation: `manager.rs:1588-1730`.
- Deliver providers: `services/deliver.rs:324,382`.
- `PluginCaller` fake: `RecordedPluginCalls` in `workspace/meetings/notes_tests.rs:2236-2281`.

### Testing Framework and Patterns
- `cargo test` with unit tests beside the code, `tokio::test`, `plugins/testkit.rs` synthetic plugins and markets, and `FakeRunner` for Claude. UI uses `node:test` in `ui/test/` and contract fixtures.

### Coverage Gaps
- No test drives an automation run through a plugin call. `run.rs` tests do not set a `PluginCaller`.
- No test covers concurrent runs of the same declared script from different automation runs.

---

## 5. Configuration and Environment

### Environment Variables
- Script env: `ECHO_PLUGIN_SCRIPT=1`, `ECHO_PLUGIN_CACHE`, and `PATH` with Connect's codemie, Node and npm bin. `CLAUDE*` and `ANTHROPIC*` are stripped (`services/scripts.rs:153-215`).

### Configuration Files
- Plugin manifests (`uses`, `requires`, `widgets`) and the registry (`agreed`, `agreed_text`).

### Feature Flags and Deployment Concerns
- None found for automations or plugin roles.

---

## 6. Risk Indicators
- Speculative: a new `uses` key (for example `check`) is refused by today's catalog (`capabilities.rs:201`) and is outside Echo's catalog (`CATALOG` comment, `ECHO_COMPAT`). Echo-compat tests (`contract_tests.rs`, `tests/echo_plugins.rs`) may need cases.
- Speculative: a check built on `scripts.run` inherits "one run per script": parallel automation runs calling the same script get `Limit` (`services/scripts.rs:716`). Non-`readonly` scripts serialize globally (`:750`).
- Timeout layering: core's provider asks use 5 s. Script waits are bounded only by the declared timeout (default 300 s) and `host_wait`. A run's lease renews every few seconds (`run.rs:887`), but a long wait keeps one of the 8 job slots (`workspace/mod.rs:711-729`).
- Speculative: an extract step done by Claude would take a `MAX_PARALLEL` permit and add a second Claude run per mail (cost under `cap_usd`).
- AC3 relies on Decide choosing an outcome. With no outcome, no reply is held (`run.rs:467-490`). This keeps the child-1 mechanism in place (see Task Statements).
- AC1 needs a UI to add and pick a check, but outcomes are read-only and the editor is child 3's scope (`view-automations.js:99`).
- The run log has no slot for step results. UI and contract fixtures (`automation-run-outcome.json`) consume the run record shape.
- The plugin's answer is untrusted text going into Decide. The existing pattern is `<item>` plus `QUARANTINE_RULE` plus `sanitize_line`.
- Naming collision: "check" already names `check-*.json` (data-location) fixtures, `skill_check` (`plugins/commands.rs:460`) and `check_run_guards` (`run.rs:560`).

---

## 7. Summary for Complexity Assessment

The task spans two subsystems joined only by the weak `PluginCaller` bridge: the plugin engine (manifest and capability catalog, permission sheet, `services/`, `prelude.js` ctx, `PluginManager` calls) and the automation run pipeline (`rules.rs` record and validation, `context.rs` Decide input, `run.rs::attempt`, `OUTCOME_SYSTEM`, RunLog and run record). The nearest precedents are the deliver, widget and work providers: a `uses` key on the sheet, `ctx.<x>.provide` at runtime, and `host.ask` with a core-side timeout. Running local programs with argument arrays and no shell already exists in `ctx.scripts.run`. No check, extract or pre-Decide fact mechanism exists today, and the manifest has no `provides` field or `reply_context` role.

The novel parts are a new plugin role, which the current catalog refuses as an unknown `uses` key and which Echo does not define, and a step that runs between `context::build` (`run.rs:1048`) and `run_claude_reported` (`run.rs:1164`), with its result added as quarantined Decide input and recorded on the run. The Claude slot limit (`MAX_PARALLEL` = 2) is taken only inside `run_one`, so plugin waits before Decide do not hold it. A Claude-based extract would take one.

Tests are strong around each half: outcome runs with FakeRunner, script limits, `ask_widgets`, and the `RecordedPluginCalls` fake. No test crosses the halves. Key risks are Echo compatibility of a new `uses` key, script concurrency limits (one run per script, a global exclusive lock), timeout layering versus job slots, AC3 depending on Decide always choosing an outcome, AC1 needing editor UI that child 3 owns, and contract fixture updates for the record and run shapes.

---

## 8. External References

- `docs/stories/2026-12-14-budget-request-flow/story.md` (resolved, in repo): D2 says checks run through a plugin with the user's approval and Claude runs stay without shell. D10 says "Projects misaligned" covers a missing CodeMie project, and a check error or a missing code still prepares a held reply saying the project could not be verified. D11 says a small tool-free extract step pulls each check's named value before Decide, and the value is passed as an argument, never through a shell. D16 says the CodeMie check plugin is a separate marketplace item, verified here with a local test plugin. Parent AC18 also says the approval shows the check result.
- `docs/superpowers/tasks/2026-12-15-workflow-check-role/story.md` (resolved): it has the same ACs. Size L (22/36).
