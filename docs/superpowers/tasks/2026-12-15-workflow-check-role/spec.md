# Plugin check role and extract step — Spec

**Story**: `story.md` (child 2 of `docs/stories/2026-12-14-budget-request-flow/story.md`; parent D2, D10, D11, D16, AC18). Builds on child 1 (`docs/superpowers/tasks/2026-12-14-workflow-matching-outcomes/spec.md`). Size L.

## Why

An outcome workflow (budget requests) must rely on facts outside the mail, such as "does this CodeMie project exist", without Claude ever running commands (parent NG6). A plugin the user approved answers the check; core feeds the answer to Decide as data.

## Design

1. **Role.** A new Connect `uses` key `checks` with `ids` the plugin names, shown on the permission sheet in Connect's words ("Check facts for your workflows: …"), added to `CATALOG` (`plugins/capabilities.rs:35`). At runtime the plugin calls `ctx.checks.provide(id, {label, input: {name, description, pattern?}, run(value)})`; the service refuses an id the agreed sheet did not name, like deliver providers (`plugins/services/deliver.rs:35-49`). `run` answers `{result: "yes"|"no"|"error", note}`; core validates the shape (result one of three, note trimmed and capped at 200 chars) and treats anything else as `error`. The label is capped at 40 chars and name and description at 200, all through `sanitize_line`. `pattern` uses the Rust `regex` dialect (linear time, no lookaround), compiled once at provide with a size limit and matched in core; a pattern that does not compile is refused at provide. `Services::forget` (`plugins/services/mod.rs:353-361`) clears the plugin's checks. **Role contract** (published to check authors, followed by the test plugin): a check's script is declared `readonly` and called with a `{timeout}` shorter than the remaining 30 s budget (for example 25 s); a check passes the value after `--` to any program it calls; a `.ps1` check script gets the value through an environment variable instead of argv (Connect-only `scripts.run` option, below).
2. **Listing.** A `PluginManager` call lists checks of loaded, granted plugins (`{plugin, id, label, input}`), skipping off or unapproved ones as `ask_widgets` does (`plugins/manager.rs:392`). The UI reads it through a plugins request.
3. **Record.** `Automation` gains `checks: [{plugin, id}]` (`workspace/automations/rules.rs:32`), at most 3, unique, allowed only on workflows with outcomes (Decide is the only consumer); `validate` enforces this.
4. **Extract.** After `nothing_new` and before the Decide `RunSpec` (`run.rs:1087-1142`), when the workflow has checks: one tool-free Claude run (`folder: None`, `ai/command.rs:142-157`) at normal background priority gets the trigger message only (not the rest of the thread) as quarantined data, and each check's input name and description as an `<item>` under `QUARANTINE_RULE`, and must answer strict JSON `{values: [{id, value: string|null}]}`. A value longer than 200 chars, absent, null, or not fully matching the check's `pattern` counts as not found. A value that starts with `-` counts as not found unless the check's pattern explicitly matches it. An extract run that fails or answers invalid JSON gives every check `error` "the value could not be read from the mail"; a cancelled extract run (Stop) ends the run as stopped instead. The extract run has its own 60 s timeout and the workflow's cap; Decide gets the cap minus the extract run's reported cost, with a floor; the run record's cost is the sum of both runs, not Decide's alone. A check whose latest result in the same conversation for this workflow was `yes` or `no` is not called again: that result is reused, carried into `earlierOutcome` as `checks` (`context.rs:442-460`) and into this run's record; `error` results are never reused.
5. **Call.** One owner: `PluginManager::ask_check(plugin, id, value, deadline)`, reached from workspace through one new typed `PluginCaller::ask_check` (`workspace/plugin_data.rs:30`), called sequentially per check after the run's locks are dropped and outside any Claude permit (`ai/runner.rs:209`). In order it checks the plugin is loaded, granted, the id is in the agreed `uses.checks.ids`, and the check is provided, without `LOAD_WAIT`. It holds a per-plugin guard in a spawned task until the host really answers or the plugin stops, so a timed-out call does not free the plugin for the next run while its script still runs. The 30 s deadline counts from when the check is reached and covers both the wait for the guard and the answer. It validates the answer's shape and turns every failure into `error` with its reason. The value is one JSON string argument to `host.ask(plugin, "check:<id>", value)`; a plugin running a script passes it in `ctx.scripts.run`'s args array (no shell, `services/scripts.rs:792`) after `--`. For a `.ps1` script, `ctx.scripts.run` takes a Connect-only `{checkValue}` option that sets `CONNECT_CHECK_VALUE` in the script's stripped env, and the value is not put on argv. Each check call and its wait for the guard run against the run's Stop token; Stop ends the run as stopped, with no check errors and no Decide.
6. **Failure is data.** Not found, timeout, plugin error, bad answer, or the plugin no longer installed, off or unapproved at run time give `{result: "error", note: <reason>}`. The run always goes on to Decide, except after Stop.
7. **Decide.** Each result becomes `<item kind="check">` (label, value, result, note) under `QUARANTINE_RULE`, text through `sanitize_line` (`prompts.rs:47,637`). `OUTCOME_SYSTEM` (`prompts.rs:259-282`) gains a `checks` input key and one rule: when a check result is `error`, still choose the outcome that fits and say in the reply that "<label>" could not be verified (parent D10).
8. **Recorded.** The `automation_run` record gains `checks: [{id, label, value, result, note}]` (`run.rs:47-108`), shown in the run detail (`ui/workspace/view-automations.js:455-470`). A held outcome approval gains the same `checks` list, shown on the approval card under the outcome block (`view-automations.js:675-694`) (parent AC18). Contract fixtures are regenerated.
9. **Editor.** The current workflow editor gets a minimal "Checks" section: one toggle per offered check (label plus the plugin's input description), at most 3 on; a saved check whose plugin is gone shows as unavailable. Child 3 replaces this section.
10. **Test plugin.** A fixture plugin in the test tree only (not shipped) declares `uses.scripts` (the check script `readonly`) and `uses.checks`, and its `run` calls the script with `[ "--", value ]` and a `{timeout}` under the budget; the script answers yes, no or error by value, forwards the value to a second program after `--`, and that program echoes its argv so tests can assert one operand. A `.ps1` variant reads `CONNECT_CHECK_VALUE`.

## Acceptance criteria

- AC1: An approved, installed plugin's checks are listed with their input description and can be toggled on a workflow, at most 3; unapproved, off or uninstalled checks are not offered. (story AC1)
- AC2: A workflow with checks runs one tool-free extract run, passes each value to the plugin as one argument, and the yes/no/error result with its note reaches Decide as a `<item kind="check">` and the run log. (story AC2)
- AC3: Not found, pattern mismatch, timeout (30 s), plugin error, bad answer or missing/unapproved plugin gives `error` with its reason; Decide still runs and is told to say the value could not be verified; the run is not skipped. With a FakeRunner Decide answer that picks an outcome, a check error yields a held outcome approval whose `checks[]` carries the `error` result and reason, and whose draft is produced; the "could not be verified" wording is confirmed in the hand-run `live_*` test alongside AC4. (story AC3)
- AC4: With the budget workflow's outcomes and a check answering `no`, Decide's input carries the `no` result (FakeRunner test); choosing "Projects misaligned" is confirmed by a hand-run `live_*` test. (story AC4)
- AC5: A mail value with shell syntax, quotes, spaces or `--flags` reaches the test plugin's script as exactly one argv entry and nothing else runs; the script forwards it to a second program after `--` and the test asserts it arrives as an operand, not an option. A `.ps1` check gets the value through `CONNECT_CHECK_VALUE`, asserted by a Windows run in CI only. (story AC5)
- AC6: While a check waits, no Claude permit is held: a second automation's Claude run proceeds during a check held open by the test plugin. (story AC6)
- AC7: A held outcome approval carries `checks: [{id,label,value,result,note}]` and the approval card shows them; contract fixtures are regenerated. (parent AC18)

## Non-goals

- The CodeMie project-check plugin itself (marketplace). (story NG1)
- Plugin steps that change marks, states or send anything; checks only answer. (story NG2)
- The step-pipeline editor; per-check value naming by the user, which the plugin-supplied input replaces (see Decisions).
- Checks on workflows without outcomes.
- Running checks in parallel, or more than 3 per workflow.

## Decisions

- D1: Inherited from the parent: D2, D10, D11, D16. (story D1)
- A `uses.checks` key plus `ctx.checks.provide` over a static manifest `provides` block — user
- The plugin supplies the input name, description and optional pattern over the user naming the value per workflow — user
- One tool-free extract run per mail covering all checks over one run per check — fewer Claude runs and cost.
- Every failure becomes an `error` result and Decide still runs over skipping or failing the run — user
- At most 3 checks, run sequentially, 30 s each, over parallel or unbounded checks — user
- Check results on the run record and on the held approval as `checks[]` over the run record only — user
- A minimal toggle section in today's editor over waiting for child 3's editor — user
- Checks allowed only on workflows with outcomes over all workflows — Decide is the only reader of check results.
- One owner `PluginManager::ask_check` with a per-plugin guard held until the host answers and a 30 s deadline covering the guard wait, over a per-check queue in core around `PluginCaller` — user, answers AR-1
- Check scripts declared `readonly` and called with a timeout under the budget over the default 300 s script timeout — user, answers AR-1
- A value starting with `-` counts as not found unless the pattern matches it, and checks pass the value after `--`, over relying on each plugin author — user, answers AR-2
- `.ps1` checks get the value through an environment variable, with the Windows run in CI only, over passing it on argv — user, answers AR-2
- The extract reads the trigger message only over the whole thread — user, answers AR-3
- A latest `yes`/`no` result in the same conversation is reused and carried into `earlierOutcome` over re-checking every run — user, answers AR-3
- The extract run's cost is added to Decide's on the record and Decide gets the cap minus it, over two independent caps — user, answers AR-4
- Stop ends the run during the extract and the checks over turning a cancel into check errors — user, answers AR-5
- `pattern` in the Rust `regex` dialect matched in core, label 40 and name/description 200 chars, over an unstated dialect and no caps — user, answers AR-7
- `checks` is a Connect-only `uses` key in `CATALOG` over reusing an Echo key — no Echo key means "answer a check".
- The plugin's note is capped at 200 chars and an off-shape answer counts as `error` over trusting the plugin's answer.

## Open risks

- If Decide chooses no outcome, child 1 holds no reply and logs the reason (`run.rs:467-490`); the new prompt rule asks for an outcome but cannot force one.
- A check run holds one of the 8 job slots (`workspace/mod.rs:711-729`) for at most 3 x 30 s per run.
- A timed-out check script still runs to its own short timeout, so the next call to that plugin waits for it inside its own 30 s and may still answer `error`.
- The `.ps1` path adds a Connect-only `scripts.run` option outside Echo's API.
