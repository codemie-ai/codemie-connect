# Technical Research — Marketplace migration for existing installs

**Task**: re-point the built-in codemie marketplace on upgrade and update plugins installed from it
**Generated**: 2026-12-17 (sliced from the parent technical-analysis.md)
**Research path**: filesystem (scoped workspace)

Workspace root: `/Users/Nikita_Levyankov/repos/codemie-ai`

| Repo id | Path | Revision | Impact |
|---|---|---|---|
| codemie-connect | `codemie-connect` | `9212714a`; tree identical to `origin/main` `fe82f386` | affected: registry keeps an existing `codemie` entry as the user's |
| codemie-connect-plugins | `codemie-connect-plugins` | `d2e4a53` | reference only: publishes Todoist 1.2.0 (`todoist-tasks-todoist-plugin`) |

---

## 1. Original Context

Slice of the parent: on upgrade, re-point only the built-in `codemie` marketplace from `codemie-connect-marketplace` to `codemie-connect-plugins` and update plugins installed from it, keeping saved tokens and settings, while leaving a user-added market of that name untouched (parent AC6).

---

## 2. Codebase Findings

### Existing Implementations
- `src-tauri/src/plugins/registry.rs:295-320` + `market.rs:9-11,63-65` — built-ins `onetest` and `codemie` = `codemie-ai/codemie-connect-plugins` (since `a942673a`, 2026-12-15); a built-in is inserted only when no market of that name exists.
- Installed state on this machine (`~/Library/Application Support/com.epam.codemie.installer/workspace/plugins/registry.json`, read for market/version/enabled only): market `codemie` → `https://github.com/codemie-ai/codemie-connect-marketplace`; `todoist` 1.1.0, market `codemie`, enabled; `knowledge` 2.0.1 from `local-plugins`.
- Settings → Plugins badges `Update` (`settings-plugins.js:111`) and `Taken back` (`!p.market`, `:112`).

### Decisions Already in the Code
- A built-in marketplace name already in the registry is kept as the user's (`registry.rs:296-297`), so existing installs keep `codemie` → old repo.
- Catalog `marketplace.json`, falling back to `echo-marketplace.json` (`market.rs:26-30`); manifest `plugin.json`, falling back to `echo-plugin.json` (`manifest.rs:14-25`).
- Install/update runs `check_compat` via `install::admit` (`install.rs:88-95`).

### Task Statements Checked Against the Code
- "Connect origin/main … lists ../codemie-connect-plugins as the built-in 'codemie' marketplace" — holds for new registries only; existing ones keep the old URL.

### Consumers of Changed Contracts
- Plugin registry `registry.json` (markets, installed version/market/source/enabled) — read by the manager, Settings → Plugins and the catalogue.
- `ui/test/fixtures/contract/plugins-catalog.json` if the catalogue response shape changes.

### Consumed contract (from the other repo, reference only)
- `codemie-connect-plugins:marketplace.json` listing Todoist 1.2.0 (`todoist-tasks-todoist-plugin`).

### Architecture and Layers Affected
- `plugins/registry.rs`, `market.rs`, `install.rs`, `manager.rs`.

### Integration Points
- Marketplace fetch over https git clone (`market.rs:12-16`).
- Plugin secrets under the private root (`workspace/paths.rs:38`) must survive the update.

### Patterns and Conventions
- Contract fixtures regenerated when a native response shape changes.

---

## 3. Documentation Findings

### Guides and Architecture Docs
- `.ai-run/guides/architecture/architecture.md`, `testing/testing-patterns.md`.

### Architectural Decisions
- None specific to migration found.

### Derived Conventions
- None.

---

## 4. Testing Landscape

### Existing Coverage
- `manifest.rs` tests, `features.rs:365` (install from `plugin.json`), `ui/test/settings-plugins.test.mjs`.

### Testing Framework and Patterns
- `cargo test` from `src-tauri/`; `node --test`; contract fixtures.

### Coverage Gaps
- No test re-points an existing built-in market or updates plugins installed from it.

---

## 5. Configuration and Environment

### Environment Variables
- None found.

### Configuration Files
- `<data root>/plugins/registry.json`.

### Feature Flags and Deployment Concerns
- Needs Todoist 1.2.0 published before shipping; the update must be newer than 1.1.0.

---

## 6. Risk Indicators

- `registry.rs:296-297` cannot tell a built-in `codemie` entry from one a user added under that name by name alone.
- The registry entry still points at the old repo on existing installs.
- Saved tokens and settings must carry over the update.

---

## 7. Summary for Complexity Assessment

Existing registries keep `codemie` → `codemie-connect-marketplace` because a built-in is inserted only when the name is free. The migration must re-point Connect's own built-in entry (not a user-added one), then update plugins installed from it (Todoist 1.1.0 → 1.2.0) keeping settings and secrets. Touches the registry, market and install paths in `codemie-connect`; no tests cover it today.

---

## 8. External References

- `/Users/Nikita_Levyankov/repos/codemie-ai/codemie-connect-plugins` (reference only) — `marketplace.json` will list Todoist 1.2.0.
- `/Users/Nikita_Levyankov/repos/codemie-ai/codemie-connect-marketplace` (reference only) — the old `codemie` target.

## Facts Added by Review

Researched for the names the spec relies on, after the analysis above was written. Read like the facts layer; where a line here contradicts one above, this one was read later.

- Set `true` only by `Registry::load` (`registry.rs:301-327`): for each of `(BUILT_IN_NAME="onetest", Source::built_in())` and `(CODEMIE_NAME="codemie", Source::codemie())` (`registry.rs:28-35`), if **no market of that name** exists, a `Market { built_in: true, commit: None, fetched_at: None, declared: None }` is inserted after the leading built-in run. An existing entry with that name is kept as-is, whatever its source or flag. `Source::codemie()` is `https://github.com/codemie-ai/codemie-connect-plugins` (`CODEMIE_REPO`, `registry.rs:35`).
- The in-memory insert is persisted by any later `Locked::take` + `save` (`registry.rs:420-443`; `save` writes the whole `Registry`).
- Set `false` by `market::add` (`market.rs:457-464`).
- Read by: `market::remove` refuses to remove a built-in (`market.rs:601`); `Registry::load` ordering (`take_while(|m| m.built_in)`, `registry.rs:313`); `MarketView.built_in` -> `builtIn` (`commands.rs:695,712`) -> UI "Built-in" badge (`ui/workspace/settings-plugins.js:100`); contract fixture `ui/test/fixtures/contract/plugins-markets.json`.
- Written `Some(now())` by `market::add` (`market.rs:463`) and by `refresh_with` (`market.rs:581`) after a fetch; `None` for a built-in inserted by `load` (`registry.rs:322`).
- Read by `MarketView.fetched_at` -> `fetchedAt` (`commands.rs:699,715`) -> UI "Fetched <ago> · <commit>" (`settings-plugins.js:96`); test `market.rs:744`. Nothing in Rust branches on it.
- Install/update path: `install.rs:611` `installed_at: seen.map_or_else(now, |s| s.installed_at.clone())` — an update over an existing record keeps the old value; a fresh install stamps `now()`. Same statement keeps `enabled` (`seen.is_none_or(|s| s.enabled)`, :606) and `withdrawn` (:609). Test asserting retention across a marketplace move: `install.rs:1979-1997`.
- Other writers: `install.rs:845`, `manager.rs:1171` (`now()`).
- Consumers: `manager.rs:526-543` builds install identity `"<installed_at>@<version>"` for reply sources; `workspace/voice/layers.rs:18-23` `same_install` compares only the `installed_at` part, so a changed `installed_at` turns a saved voice layer off; `services/mod.rs:143` ranks namespace owners by earliest `installed_at` per `(market, source)` group; `InstalledView.installed_at` (`commands.rs:831,887`) and contract fixtures `plugins-installed*.json`.
- Plugin admission does **not** read it: `connect.min` is compared with `env!("CARGO_PKG_VERSION")` (`install.rs:104`, `manager.rs:410`, `features.rs:69`), i.e. `src-tauri/Cargo.toml:3` `version = "3.1.0"`.
- Consumers: `Makefile:11-12`, `build-installer.sh:43`, `.github/workflows/release-macos.yaml:63,88-90,137` (tag must match; release job bumps it with jq), `ci.yaml:72`, `src-tauri/tests/bundle_resources.rs`, `protocol.rs:680` (CSP test via `include_str!`), `ui/test/shim.test.mjs:223`. README:137 says bump both files together.
- Used in `market.rs:622,733,849,909,957`, `commands.rs:928,1059`, `install.rs:1940` (6 `FakeGit::new` calls). One upstream folder per instance — two different marketplaces need two instances or one shared folder.
- Built-in identity is name-based at load: `load` checks only `m.name == name` (`registry.rs:311`); the story's "Connect keeps a marketplace name already in the registry as the user's" is this line.
- Market lookup on refresh is `name == name && m.source == market.source` (`market.rs:548-553`); `Source` equality is derived, so it includes `git_signin`. `Source::same_place` (`registry.rs:166-183`) ignores `git_signin`.
- A plugin's link to its market is `Installed.from_market` = same name **and** `source == m.source.text()` (`registry.rs:252-254`). Used by update (`install.rs:451-458`, "isn't added any more" error otherwise), install guard (`install.rs:486`, "installed from another marketplace"), offered-update display (`commands.rs:866`), plugin listing per market (`commands.rs:750`), namespace owner lookup (`services/mod.rs:103`, falls back to name).
- Clone folder is `<name>-<sha256(source.text())[..4]>` (`registry.rs:212-216`), so a source change moves the clone path.
- Spec: "`Market.built_in` is stored in `registry.json` (`registry.rs:194-195`)… user-added always `built_in: false` (`market.rs:457-464`)" — holds.
- Spec: "update keeps `enabled`, `withdrawn`, `installed_at`" (`install.rs:598-613`) — holds when the update path finds the existing record (`seen`).
- Spec: "This branch is at 3.1.0 (`src-tauri/tauri.conf.json:4`)" — holds; but admission compares with `Cargo.toml` version, not tauri.conf.json.
