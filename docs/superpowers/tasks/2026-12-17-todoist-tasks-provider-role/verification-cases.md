# Verification scenarios — todoist-tasks-provider-role

13 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| todoist-tasks-provider-role_TC_001 | Todoist 1.1.0 installs from its marketplace folder, loads and becomes the task provider | P1 | e2e_cli | AC1, AC9 |
| todoist-tasks-provider-role_TC_002 | Settings > Plugins shows a loaded provider without an error and a refused plugin as Didn't load with the capability named | P1 | e2e_cli | AC1, AC2, AC1: task-provider plugin loads; Settings -> Plugins shows it loaded with no error, AC2: plugin requiring a missing capability is not run; Settings names the missing capability |
| todoist-tasks-provider-role_TC_003 | A plugin requiring a capability Connect lacks is not run at load and gets the install sentence | P1 | e2e_cli | AC2 |
| todoist-tasks-provider-role_TC_004 | A plugin failing another admission rule at load (provides tasks without requires tasks_provider) is not run | P2 | e2e_cli | AC2 |
| todoist-tasks-provider-role_TC_005 | A plugin without provides tasks calling ctx.tasks.provide is refused and Connect's tasks are untouched | P1 | e2e_cli | AC3 |
| todoist-tasks-provider-role_TC_006 | A second provider loads without error and is recorded but not active | P1 | e2e_cli | AC4 |
| todoist-tasks-provider-role_TC_007 | Turning off the active provider makes the next one active, then none | P2 | e2e_cli | AC5 |
| todoist-tasks-provider-role_TC_008 | An active provider that fails to load hands the role to the next one | P2 | e2e_cli | AC5 |
| todoist-tasks-provider-role_TC_009 | Install refuses a manifest that provides tasks without requiring tasks_provider | P2 | e2e_cli | AC6 |
| todoist-tasks-provider-role_TC_010 | A provider whose worker restarts after a fault is still the provider with its operations not duplicated | P2 | e2e_cli | AC7 |
| todoist-tasks-provider-role_TC_011 | A plugin refused at load does not count its connect.features as active | P2 | e2e_cli | AC8 |
| todoist-tasks-provider-role_TC_012 | ctx.tasks.provide with an unknown operation or with none is refused and records nothing | P2 | e2e_cli |  |
| todoist-tasks-provider-role_TC_013 | A provider giving a subset of operations is recorded with exactly that subset in Connect's order | P3 | e2e_cli |  |

### todoist-tasks-provider-role_TC_001 — Todoist 1.1.0 installs from its marketplace folder, loads and becomes the task provider

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- the codemie-connect-marketplace checkout with plugins/todoist 1.1.0

1. add the marketplace folder and read the Todoist offer → no refusal: the manifest passes admission on this build
2. install it agreeing to its sheet, turn it on, reload the plugin manager → todoist is loaded and problems() is empty
3. read the active task provider → task_provider() is todoist with all seven operations

- Verification: spec AC1, AC9; observe manager.loaded(), manager.problems(), services().task_provider()
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_002 — Settings > Plugins shows a loaded provider without an error and a refused plugin as Didn't load with the capability named

**Preconditions**

- the problems() map produced by TC_001 and TC_003 runs

1. render the Settings > Plugins panel (ui/workspace/settings-plugins.js pluginsPanel) for the installed list with loadError taken from problems() as plugins_request does → the Todoist row has no Didn't load badge and shows its summary
2. render the same panel for the plugin requiring a missing feature → its row shows the Didn't load badge and the install sentence naming the missing capability
3. render the installed detail of that plugin → the note says its host half didn't load with that sentence

- Verification: spec AC1, AC2, Behavior 7 (loadError path); node renders the real pure renderer with the native problem strings
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_003 — A plugin requiring a capability Connect lacks is not run at load and gets the install sentence

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- a plugin installed when admissible whose installed manifest now requires a feature Connect lacks

1. reload the plugin manager → the plugin is not in loaded()
2. read problems() for it → the sentence names the missing capability, the same text install would show
3. check side effects of its apply → its apply never ran: no command answers, no grant is registered

- Verification: spec AC2, Behavior 7
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_004 — A plugin failing another admission rule at load (provides tasks without requires tasks_provider) is not run

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- an installed provider whose manifest is changed to drop requires tasks_provider

1. reload the plugin manager → it is not loaded; problems() holds the install-time sentence for that rule
2. read the active task provider → none: nothing was registered

- Verification: spec AC2 (any other admission rule), Behavior 2
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_005 — A plugin without provides tasks calling ctx.tasks.provide is refused and Connect's tasks are untouched

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- an installed plugin with no provides that calls ctx.tasks.provide in apply inside try/catch and keeps the error

1. reload the plugin manager → the plugin loads
2. ask the plugin for the error it caught → a permission error saying it doesn't provide tasks
3. read the active task provider and the workspace tasks.json files → no provider is recorded; tasks files are byte-identical to before

- Verification: spec AC3, Behavior 4
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_006 — A second provider loads without error and is recorded but not active

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- two installed providers aprov and bprov, both requiring tasks_provider and providing tasks

1. reload the plugin manager → both load and problems() is empty
2. read the active task provider → aprov (lowest plugin id) is active

- Verification: spec AC4, Behavior 5
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_007 — Turning off the active provider makes the next one active, then none

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- TC_006's two providers loaded

1. turn aprov off and reload → task_provider() is bprov
2. turn bprov off and reload → task_provider() is none

- Verification: spec AC5, Behavior 6
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_008 — An active provider that fails to load hands the role to the next one

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- two providers loaded, aprov active

1. change aprov's installed manifest to require a feature Connect lacks and reload → aprov is not loaded and has a problem
2. read the active task provider → bprov is active

- Verification: spec AC5, Behavior 6
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_009 — Install refuses a manifest that provides tasks without requiring tasks_provider

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- a folder marketplace offering such a plugin

1. read the offer → it carries a refusal naming the rule
2. try to install it → install is refused and nothing is installed

- Verification: spec AC6, Behavior 2
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_010 — A provider whose worker restarts after a fault is still the provider with its operations not duplicated

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- a provider with a command that spins forever and a short time limit and restart pause

1. call the spinning command → the call ends with timeout and the worker is stopped
2. tick the manager until the worker is started again → apply runs again
3. read the active task provider → still the same plugin with the same operation list, each once

- Verification: spec AC7, Behavior 5
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_011 — A plugin refused at load does not count its connect.features as active

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- Meeting Recorder from the codemie-connect-plugins checkout installed with its sheet agreed and turned on

1. check the recording feature → recording is active
2. change its installed manifest to require a feature Connect lacks → features no longer include recording

- Verification: spec AC8, Behavior 7
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_012 — ctx.tasks.provide with an unknown operation or with none is refused and records nothing

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- an installed provider whose apply calls provide with an unknown op, then with an empty object, keeping each error

1. reload and ask the plugin for the errors it caught → both calls are refused with an error naming the reason (unknown operation; no operation)
2. read the active task provider → none is recorded

- Verification: spec Behavior 3 (any non-empty subset, unknown name refused)
- Disposition: automate — run by verification

### todoist-tasks-provider-role_TC_013 — A provider giving a subset of operations is recorded with exactly that subset in Connect's order

**Preconditions**

- a fresh temp Connect data root with a real Core and PluginManager (test-support doubles for Claude, pickers and HTTP)
- an installed provider giving remove, list and status

1. reload and read the active task provider → its ops are status, list, remove

- Verification: spec Behavior 3
- Disposition: automate — run by verification

