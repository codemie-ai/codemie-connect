# Marketplace migration for existing installs — Spec

**Story**: `story.md` (child of `docs/stories/2026-12-17-todoist-plugin-fix/story.md`) · **Size**: M

## Intent

On existing installs, the built-in `codemie` marketplace still points at `codemie-connect-marketplace`. `Registry::load` adds a built-in only when its name is free (`src-tauri/src/plugins/registry.rs:308-326`), so the new `codemie-connect-plugins` source never reaches these installs. Users there are stuck on the broken Todoist 1.1.0. Connect should move them over by itself, once, and keep what they saved.

## Today (cited)

- `Market.built_in` is stored in `registry.json` (`registry.rs:194-195`). A marketplace the user adds always gets `built_in: false` (`market.rs:457-464`). On a real install, `codemie` is `built_in: true` and points at `https://github.com/codemie-ai/codemie-connect-marketplace` (technical-analysis §2, and the live registry checked for this spec).
- An installed plugin records its market name and the source text it came from. An update needs both to match the current market (`registry.rs:250-254`, `install.rs:449-459`). Re-pointing the market therefore also means re-attributing its plugins.
- An update keeps `enabled`, `withdrawn`, `installed_at` and the pinned namespace (`install.rs:598-613`). It asks for consent again only when the permission sheet has new or reworded lines (`install.rs:504-523`). Secrets live in `<private root>/credentials/plugins/<id>/` and settings in `data/<id>/settings.json` (`registry.rs:15`, `services/settings.rs:2,15`). An update touches neither.
- Todoist 1.2.0 has the same `uses` as 1.1.0 (network `api.todoist.com`) and turns on no feature, so its sheet asks nothing new. It requires `connect.min` 3.2.0. Admission compares that with the crate version (`install.rs:104`), `src-tauri/Cargo.toml:3`, which is 3.1.0 on this branch.

## Behavior

1. **Target.** Only a market named `codemie` that has `built_in: true` and a git source at the place `https://github.com/codemie-ai/codemie-connect-marketplace` with no ref. The place is compared by URL and ref, ignoring the git sign-in flag (`Source::same_place`, `registry.rs:166-183`). Any other `codemie` entry is left alone.
2. **When.** Once per app start, in the background, after the plugin manager's first plugin reload has finished (`manager.rs:255-273`). Window start is not delayed.
3. **Fetch first.** When at least one installed plugin has market `codemie` and the old source, fetch the new source (`codemie-ai/codemie-connect-plugins`) at the release's pinned tag or commit (see Constraints) into a tmp clone. If the fetch fails (offline, git error), nothing changes, a warning is logged, and the next start tries again. When no plugin needs carrying over, nothing is fetched: step 4 re-points with commit, `fetched_at` and `declared` left empty, which is the state a new install has (`registry.rs:308-326`). Steps 5-6 then do nothing.
4. **Re-point.** This runs as a variant of `market::refresh_with` (`market.rs:516-589`) that shares its body, not as a second fetch-and-swap. Under the registry lock, in this order:
   - Re-check the target rule (step 1) on the registry read under the lock. If it no longer holds, discard the tmp clone and stop.
   - Place the new clone, if one was fetched.
   - Set the market's source to the new repository with no ref and git sign-in off. Set commit, `fetched_at` and `declared` by `refresh_with`'s existing rule (`market.rs:565-581`).
   - Re-attribute every installed plugin whose `market` is `codemie` and whose `source` is the old source text to the new source text.
   - Save. If the save fails, discard the placed clone.
   - After the lock is released, delete the old clone at the old source's path. The clone folder name is a hash of the source (`registry.rs:212-216`), so the old clone is not at the new path.
5. **Update.** For each re-attributed plugin that the new catalog offers at a newer version, keep the earlier agreement and use the same sequence the Settings update uses: pause and drain the plugin's scripts, update, reload plugins before resuming, then notify (`commands.rs:149-195`). That sequence lives in one `PluginManager` method, which both `workspace_request` and the migration call. Updates are attempted once, right after the re-point. An update can fail, need new consent, be refused by admission, or be interrupted (quit, crash, busy, lock timeout). In any of those cases the plugin stays at its current version, now attributed to the new market, and no later start retries it. The usual `Update` badge lets the user finish it.
6. **Reload.** If the re-point changed the registry and no update reloaded plugins, ask the manager to reload plugins once.

## Acceptance criteria

- AC1: An install has `codemie` (built-in) on the old URL and Todoist 1.1.0 enabled with a saved token and settings. After start, `codemie` points at `codemie-connect-plugins`, and Todoist 1.2.0 is installed from it, enabled, with the token, settings, `installed_at` and withdrawn grants unchanged. No consent is asked. (story AC1)
- AC2: Every other plugin installed from the old `codemie` entry is re-attributed and updated the same way when the new catalog offers a newer version, keeping its settings. (story AC2)
- AC3: A `codemie` market with `built_in: false`, or one at any other place (URL or ref), is left untouched, and so are the plugins installed from it. (story AC3)
- AC4: A start after a successful migration fetches nothing and changes nothing: `registry.json`, plugin folders, settings and secrets are byte-identical. (story AC4)
- AC5: If the fetch fails, the registry is unchanged and the next start migrates.
- AC6: An update can need new consent, be incompatible, not be offered, or be interrupted after the re-point. In each case the plugin is left at its version (still enabled, settings kept) and attributed to the new market, and no later start retries the update.
- AC7: An old `codemie` entry with no plugin installed from it is re-pointed with no fetch and no network call. A later start changes nothing.
- AC8: An old `codemie` entry with git sign-in on is migrated like one without it, and the new source is saved with sign-in off.
- AC9: The migration fetch clones the tag or commit the release names, and the saved market source has no ref.

## Non-goals

- The task-provider capability and the Todoist plugin itself, including reading back tasks 1.1.0 created. (story NG1)
- Marketplaces other than Connect's built-in `codemie` entry. (story NG2)
- No change to the consent rule: no permission line is auto-agreed.
- No UI change, notice or contract-fixture change.
- No general auto-update for plugins or marketplaces.
- No bump of Connect's version.

## Decisions

- D3: Existing installs move over automatically on upgrade: re-point `codemie`, update Todoist, keep its token and settings — user
- D7: The moved Todoist is 1.2.0, an upgrade over 1.1.0.
- D13: Other plugins from the old `codemie` entry are updated automatically, like Todoist — user
- Connect's own entry is identified by `built_in: true` plus the old place (URL and ref, sign-in flag ignored), not by the name alone (how to tell it from a user-added `codemie`).
- The new source is fetched before anything is rewritten, not re-pointed first and fetched later (what an offline start does).
- Whether to migrate is decided from the registry state (old URL still present), not from a stored "migrated" marker (idempotency and retry).
- Updates are attempted once after the re-point, and an interrupted or refused one is left to the `Update` badge, not retried through a stored marker (what happens when step 5 does not finish).
- The one-time startup fetch is allowed only when a plugin from the old entry needs carrying over, even though fetches normally happen only when the user asks (`market.rs:13`). D3 requires an automatic move.
- An entry with nothing to carry over is re-pointed without a fetch, not fetched at every start until a fetch succeeds (what an install that never used the marketplace pays).
- The migration fetch clones a tag or commit the release names (a constant in the code, e.g. the tag that publishes Todoist 1.2.0), and the market source is recorded without a ref so later user-driven refreshes follow the default branch, rather than trusting the default branch at each user's first start. The agent took this requester decision under the requester's standing instruction ("run all flows. don't stop or ask, we'll check results") — user, answers AR-6
- The new source is saved with git sign-in off, not carrying over the old entry's flag (whose credentials a background fetch may use).
- The re-point is a variant of `refresh_with` that shares its body and order, not a separate fetch-and-swap sequence (one home for how a fetch is recorded).
- Each update goes through the Settings update sequence held in one `PluginManager` method, not `install::update` plus one reload at the end (updating a loaded plugin safely).
- An update that needs new consent is left for the user, not auto-agreed (the update path through `install.rs:504-523`).
- Every plugin from the old entry is re-attributed, including ones the new catalog does not list, rather than leaving some on a source that no longer exists.
- The migration runs in the background after the first plugin reload has finished, not during start or beside that reload, so the window is not delayed and the first load does not race an update.
- The old marketplace clone is deleted, not kept.

## Constraints and assumptions

- This depends on Todoist 1.2.0 being published in `codemie-connect-plugins` under the tag or commit the release names (story constraint).
- Pinned migration fetch (requester decision on AR-6, taken by the agent under the requester's standing instruction): the automatic fetch clones a tag or commit held as a constant in the code, e.g. the tag that publishes Todoist 1.2.0. The market source is then recorded without a ref, so later user-driven refreshes follow the default branch as today.
- Ship condition: the release tag is 3.2.0 or later. Admission compares `connect.min` with `CARGO_PKG_VERSION` from `src-tauri/Cargo.toml` (`install.rs:104`), and the release job sets that from the tag. Below 3.2.0, `check_compat` refuses Todoist 1.2.0, and every migrating install ends in the AC6 state for good.
- Tests use `FakeGit` and fixture marketplaces, cover AC1–AC9, and make no network calls. Fixtures set `connect.min` no higher than the crate version.
