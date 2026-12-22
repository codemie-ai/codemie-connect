# Task-provider role and load-time requirement check — Spec

**Story**: `story.md` (this directory) · **Size**: M (18/36) · **Analysis**: `technical-analysis.md`

## Intent

On `main`, the Todoist plugin (1.1.0) fails to load. Its manifest has `requires: ["tasks_provider"]`, `provides: ["tasks"]`, `uses: {network: {hosts: ["api.todoist.com"]}}` and `engine: ">=1.0"`. Its `apply(ctx)` calls `ctx.tasks.provide({status, list, changedSince, create, update, complete, remove})` with seven functions (read in `codemie-connect-marketplace/plugins/todoist/echo-plugin.json` and `main.js:482`). Main has neither the capability nor a tasks role (analysis §2, "On main"). This slice adds a Connect-wide task-provider role. Any plugin can fill it, with one active at a time (story D4). It also re-checks admission at every load, so a plugin needing something Connect lacks is refused by name rather than failing with a raw script error (story D5). Showing tasks and sync come in the later slices.

## Behavior

1. **Capability.** `tasks_provider` joins the engine features that `requires` may name (`manifest.rs:33-39`).
2. **Role declaration.** A plugin declares the role with manifest `provides: ["tasks"]`. `check_compat` refuses `provides tasks` without `requires tasks_provider`, as it does for reply-context (`manifest.rs:690-696`). The plugin's grant (`Granted`, `services/mod.rs:57-77`) carries its `provides` list, so the role can be checked when the plugin registers. The `provides` doc comment ("validated, never a gate", `manifest.rs:173`) is corrected to match.
3. **Registration.** Plugins call `ctx.tasks.provide({status, list, changedSince, create, update, complete, remove})`. Like `ctx.replyContext.provide` (`prelude.js:317-341`), the host call happens first, and worker functions are stored only after the host accepts. The prelude sends the names of the functions it was given. The host keeps the single list of the seven op names, accepts any non-empty subset and refuses an unknown name.
4. **Role gate.** `tasks.provide` from a plugin whose `provides` lacks `tasks` is refused with a permission error. Nothing is recorded, and Connect's own tasks (`workspace/tasks.rs`) are untouched (story AC3).
5. **One active provider.** Every accepted `tasks.provide` is recorded per plugin in a map on `Services`, as reply-context does (`services/mod.rs:276`, `reply_context.rs:43`). A repeat call from the same plugin replaces its own entry, for example when its worker restarts and `apply` runs again. No plugin's registration or load fails because another plugin holds the role. A single reader, `Services::task_provider() -> Option<(plugin id, ops)>`, picks the active provider: for now the registered plugin with the lowest plugin id, later a user choice that changes only this reader. The later slices call this reader and do not read `Services` internals. The check and the insert happen under one lock.
6. **Forget on unload.** `Services::forget` (`services/mod.rs:365-374`) drops the plugin's tasks registration on unload and when a load fails (`manager.rs:318, 342`). After that, the reader returns the next registered plugin, if any.
7. **One admission check.** A single admission function runs `check_compat` and then `features::check`, and returns the `install::sentence(..)` text (`install.rs:36-47`). Three places call it:
   - `admit`, replacing the pair at `install.rs:95-97`;
   - load, inside `Granted::of` or before `services.register` in `manager::load` (`manager.rs:308-315`), so a refused plugin leaves nothing in `Services`;
   - `features::active`, in place of `check` at `features.rs:106`, so a refused plugin no longer counts its `connect.features` as on.

   On failure at load, the plugin is not run, and the sentence goes through the existing `problem()` → `loadError` → "Didn't load" path (`commands.rs:205-216`). The `loadError` readers are `settings-plugins.js:110,128,326`, `ui/plugins/host.js:121`, `ui/workspace/view-plugin-board.js:15`, `meetings-controller.js:168` and `meetings-settings-controller.js:56`. All of them are checked, and the `problems()` strings asserted in `manager.rs:1158, 1486` and `tests/echo_plugins.rs:624-628` are updated.

New host-side shapes, which do not exist yet:

```
tasks.provide(ops: string[])                      // subset of the seven op names → ok | permission | bad
Services::task_provider() -> Option<(String, Vec<String>)>   // active plugin id and its ops
```

## Acceptance criteria

- AC1: Given a turned-on plugin with `requires: ["tasks_provider"]` and `provides: ["tasks"]` that calls `ctx.tasks.provide`, when Connect starts, then it loads, `task_provider()` returns it, and Settings → Plugins shows no error (story AC1).
- AC2: Given a turned-on plugin whose `requires` names a feature Connect lacks, or that fails any other admission rule, when Connect starts, then it is not run, and Settings → Plugins shows "Didn't load" with the install-time sentence for the rule that failed (for a missing `requires` feature, naming that capability) (story AC2).
- AC3: Given a plugin without `provides: tasks` that calls `ctx.tasks.provide`, then the call is refused, nothing is recorded, and Connect's tasks data is unchanged (story AC3).
- AC4: Given one plugin already registered as the task provider, when a second plugin calls `ctx.tasks.provide`, then the second registration is recorded but not active, and the second plugin loads with no error.
- AC5: Once the active provider unloads or fails to load, `task_provider()` returns the next registered plugin, or none.
- AC6: Install refuses a manifest with `provides: tasks` but without `requires: tasks_provider`.
- AC7: A provider whose worker restarts after a fault, calling `tasks.provide` again in `apply`, is still the provider, with its ops replaced and not duplicated.
- AC8: A plugin refused by the admission check at load does not count its `connect.features` as active.
- AC9: The Todoist 1.1.0 manifest above passes the admission check on this build, and its `ctx.tasks.provide` call is recorded.

## Non-goals

- Task providers other than Todoist. The capability is general, but no other provider ships (story NG1).
- Other features that exist only on `feat/workspace-next`, including its per-role permission-sheet line. Only the task-provider capability is brought to main (story NG2).
- Showing provider tasks on Today, Tasks and Settings › Tasks, and two-way sync (story NG3).
- The Todoist plugin itself and the marketplace migration (story NG4).
- Any path from a provider into `workspace/tasks.rs`.
- A user choice of the active provider.

## Decisions

- Role declared by manifest `provides: ["tasks"]` alone, over a permission-sheet line or a `uses.tasks` key — how a plugin says it fills the role. Kept by the gate's stand-in (SR-004) because Todoist 1.1.0 has no `uses.tasks` key and would be refused, and nothing reads the role yet. User consent is passed to the read slice (see Known gaps) — stand-in (product owner), answers AR-3
- `provides tasks` ⇒ `requires tasks_provider` enforced in `check_compat`, over no install-time rule — how the role and capability relate — stand-in (product owner)
- Every registration recorded per plugin, with the active provider picked by the lowest plugin id in one reader, over refusing later registrations — what "one active at a time" means — stand-in gate, answers AR-1
- One admission function (`check_compat` + `features::check`) shared by install, load and `features::active`, over `check_compat` alone at load — what the load check covers — stand-in gate, answers AR-2
- Any non-empty subset of the seven ops accepted, over requiring all seven — which ops a provider must supply
- The install-time refusal sentence (`install::sentence`) reused for load refusals, over new wording — the AC2 message
- Load refusal carried in the existing `loadError` string, over a new structured field — how Settings learns the reason

## Known gaps and risks

- Precondition owned by `todoist-tasks-provider-read`: before any slice reads the registration, the role needs the user's agreement (a sheet line or an agreed `uses` key), and Settings must show which plugin is the provider.
- The admission check changes `problems()` text that tests assert, and an installed plugin that now fails admission will stop loading.
- A registration left standing for a worker that keeps failing to restart is for the read slice to measure.
- With `ctx.tasks` in place, a missing service no longer reaches the `ECHO_ONLY` blame path (`prelude.js:68-105`). No change is needed there.
