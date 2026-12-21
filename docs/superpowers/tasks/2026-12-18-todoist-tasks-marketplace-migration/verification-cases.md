# Verification scenarios — todoist-tasks-marketplace-migration

12 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| todoist-tasks-marketplace-migration_TC_001 | AC1 path: Todoist 1.1.0 moves to 1.2.0 from the new marketplace keeping token, settings, installed_at, withdrawn grants | P1 | e2e_cli | AC1 |
| todoist-tasks-marketplace-migration_TC_002 | AC9: the migration fetch clones the pinned tag, and the saved source has no ref | P1 | e2e_cli | AC9 |
| todoist-tasks-marketplace-migration_TC_003 | AC2: another plugin from the old entry is re-attributed and updated, keeping its settings | P1 | e2e_cli | AC2 |
| todoist-tasks-marketplace-migration_TC_004 | AC4: a start after a successful migration fetches nothing and changes nothing | P1 | e2e_cli | AC4 |
| todoist-tasks-marketplace-migration_TC_005 | AC5: a failed fetch leaves the registry unchanged and the next start migrates | P1 | e2e_cli | AC5 |
| todoist-tasks-marketplace-migration_TC_006 | AC6 incompatible: with connect.min 3.2.0 kept, Todoist stays at 1.1.0 on the new market and is not retried | P1 | e2e_cli | AC6 |
| todoist-tasks-marketplace-migration_TC_007 | AC6 needs consent: an update whose sheet adds a host stays at 1.1.0, not auto-agreed | P2 | e2e_cli | AC6 |
| todoist-tasks-marketplace-migration_TC_008 | AC6 not offered: a plugin the new catalog does not list is re-attributed and left at its version | P2 | e2e_cli | AC6 |
| todoist-tasks-marketplace-migration_TC_009 | AC3: a user-added codemie, or one at another ref or URL, and its plugins are untouched | P1 | e2e_cli | AC3 |
| todoist-tasks-marketplace-migration_TC_010 | AC7: an old codemie entry with no installed plugin is re-pointed with no fetch | P2 | e2e_cli | AC7 |
| todoist-tasks-marketplace-migration_TC_011 | AC8: an old entry with git sign-in on is migrated and saved with sign-in off | P2 | e2e_cli | AC8 |
| todoist-tasks-marketplace-migration_TC_012 | Old marketplace clone is deleted and no tmp clone is left after migration | P3 | e2e_cli |  |

### todoist-tasks-marketplace-migration_TC_001 — AC1 path: Todoist 1.1.0 moves to 1.2.0 from the new marketplace keeping token, settings, installed_at, withdrawn grants

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. start the app on the seeded data root with Todoist 1.1.0 enabled, a saved token and settings, one grant withdrawn; connect.min of 1.2.0 lowered to 3.1.0 in the temp repo → first plugin reload loads Todoist 1.1.0
2. let the start-up migration run → codemie source is codemie-connect-plugins with no ref; Todoist is 1.2.0, market codemie, new source text, enabled; secrets.json and settings.json byte-identical; installed_at and withdrawn unchanged; no consent asked (outcome Installed); loaded version 1.2.0

- Verification: read registry.json, plugin folders, secrets and settings files before and after; spec Behavior 3-5
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_002 — AC9: the migration fetch clones the pinned tag, and the saved source has no ref

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. new repo has tag todoist-1.2.0 and a default branch one commit ahead (Todoist 1.3.0) → -
2. run the start-up migration → exactly one clone of the new URL at ref todoist-1.2.0, no sign-in; market commit is the tag's commit; Todoist ends at 1.2.0, not 1.3.0; saved market source has no ref

- Verification: git call log of the harness, market commit vs git rev-parse of the tag
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_003 — AC2: another plugin from the old entry is re-attributed and updated, keeping its settings

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. seed knowledge 1.0.0 from the old marketplace with a settings file; new repo offers knowledge 1.0.1 → -
2. run the start-up migration → knowledge is 1.0.1 from the new source, enabled, settings byte-identical

- Verification: registry and settings files read back
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_004 — AC4: a start after a successful migration fetches nothing and changes nothing

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. after scenario 1's migration, snapshot registry.json, plugin folders, settings and secrets → -
2. start again and run the migration step → no git call; every snapshotted file byte-identical

- Verification: byte comparison of a recursive file hash list
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_005 — AC5: a failed fetch leaves the registry unchanged and the next start migrates

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. make the new repository unreachable and start → registry.json byte-identical, old clone still present, tmp empty, Todoist still 1.1.0 and loaded
2. make the repository reachable and start again → migration completes as in scenario 1

- Verification: registry bytes and folder listing
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_006 — AC6 incompatible: with connect.min 3.2.0 kept, Todoist stays at 1.1.0 on the new market and is not retried

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. start with the unmodified Todoist 1.2.0 (connect.min 3.2.0) on a 3.1.0 crate → codemie re-pointed; Todoist 1.1.0, enabled, settings and token kept, source is the new source text; Update badge offered (update_offered = 1.2.0)
2. start again → no git call, no update attempt result, Todoist still 1.1.0, files byte-identical

- Verification: registry, files, update_offered
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_007 — AC6 needs consent: an update whose sheet adds a host stays at 1.1.0, not auto-agreed

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. new repo's Todoist 1.2.0 adds a second network host → -
2. start → Todoist 1.1.0 enabled, attributed to new source, agreed list unchanged; next start does not retry

- Verification: registry read back; spec Behavior 5
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_008 — AC6 not offered: a plugin the new catalog does not list is re-attributed and left at its version

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. knowledge installed from old marketplace; new catalog has no knowledge → -
2. start → knowledge re-attributed to the new source text, same version, enabled, settings kept

- Verification: registry read back
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_009 — AC3: a user-added codemie, or one at another ref or URL, and its plugins are untouched

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. seed codemie with built_in false on the old URL and Todoist from it; then built_in true at ref main; then another URL → -
2. start each → registry.json byte-identical, no git call

- Verification: registry bytes and git call log
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_010 — AC7: an old codemie entry with no installed plugin is re-pointed with no fetch

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. seed old codemie (fetched) with no plugin installed → -
2. start → source re-pointed, commit, fetched_at, declared empty, no git call, old clone folder removed
3. start again → registry byte-identical

- Verification: registry and git call log
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_011 — AC8: an old entry with git sign-in on is migrated and saved with sign-in off

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. seed old codemie with git sign-in on and Todoist 1.1.0 → -
2. start → migrated as in scenario 1; saved source has git_signin false; the fetch used no user credential helpers

- Verification: registry and git auth log
- Disposition: automate — run by verification

### todoist-tasks-marketplace-migration_TC_012 — Old marketplace clone is deleted and no tmp clone is left after migration

**Preconditions**

- temp data root (never the user's) with registry.json whose built-in codemie entry has the old codemie-connect-marketplace URL
- old marketplace = local git copy of codemie-connect-marketplace; new = local git repo with tag todoist-1.2.0
- app started through the Rust harness: PluginManager with a temp Core, plugins reloaded once, then the migration step

1. run scenario 1 → the folder of the old source's clone under plugins/markets is gone, the new clone has marketplace.json, plugins/tmp is empty

- Verification: spec Behavior 4 last bullet; folder listing
- Disposition: automate — run by verification

