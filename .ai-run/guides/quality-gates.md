# Quality Gates

Run order is fastest-to-slowest.

## Full runs

| Command | Covers | Source |
|---|---|---|
| `make check` | fmt-check (cargo fmt --check), lint (cargo clippy -D warnings), test (npm test, cargo test); stages the runtime first when it is missing | Makefile::check |
| `CI workflow "CI" (every pull request, pushes to main)` | job `Lint & Tests (macOS)`: cargo fmt --check, cargo clippy -D warnings, npm test, cargo test, scripts/stage-speech.sh, tauri build --bundles app dmg --no-sign --config tauri.speech.macos.json, scripts/check-speech-bundle.sh, the plugin isolation smoke in the built app, DMG checksums and artifact upload; job `Lint & Tests (Windows)`: cargo clippy -D warnings, npm test, cargo test, build-installer.ps1, the plugin isolation smoke in the app it built, the installer as an artifact; job `Security`: shared secrets detection | .github/workflows/ci.yaml::jobs.test |
| `CI workflow "Plugin frames (Windows)" (pull requests that touch the files behind plugin frames, every week, or by hand)` | job `A plugin's page stays in its frame`: the plugin isolation smoke in a debug build, as shipped, with one barrier left out at a time, after a Connect that was ended by force, and with somebody else's browser arguments; keeps `facts.json` as an artifact. Then the test plugins' pages in both themes, with real keys; keeps the pictures as the artifact `plugin-pages-windows`, to be looked at by a person | .github/workflows/plugin-frames-windows.yml::jobs.isolation, scripts/plugin-frames-windows.ps1, scripts/plugin-pages-windows.ps1 |
| `CI workflow "PR Checks" (pull requests into main)` | PR title lint (shared commit-lint workflow) | .github/workflows/pr-title-lint.yml::pr-title |
| `CI workflow "CodeQL" (pull requests into main, pushes to main, weekly)` | CodeQL over the GitHub Actions workflows | .github/workflows/codeql.yml::jobs.codeql |

---

### format

**Run**: `make fmt-check`
**Pass**: exit 0 with no output
**Fail**: non-zero exit; cargo fmt prints the diff for each unformatted file
**Auto-fix**: make fmt

### lint

**Run**: `make lint`
**Side effects**: In a checkout without the staged runtime: downloads Node from nodejs.org, npm-installs the pinned CLI into assets/codemie-cli/node_modules, writes assets/staging-manifest.json and may rewrite the tracked assets/codemie-cli/package.json and package-lock.json. Compiles into src-tauri/target.
**Pass**: exit 0
**Fail**: non-zero exit with clippy diagnostics (file and line)
**Auto-fix**: make lint-fix (cargo clippy --fix --allow-dirty -- -D warnings; rewrites working-tree files)
**Notes**: Some lints have `cargo clippy --fix` suggestions; others need manual edits.

### test

**Run**: `make test`
**Side effects**: cargo test compiles into src-tauri/target; commands/runner.rs tests run real /bin/zsh -lc commands; workspace tests open SQLite in temp folders; staging download as in lint on first run; contract fixtures under ui/test/fixtures/contract are rewritten only with UPDATE_CONTRACT_FIXTURES=1.
**Pass**: exit 0: node:test reports no failing test and cargo test reports `test result: ok` for each target
**Fail**: non-zero exit; node:test prints the failing test and its assertion, cargo test lists the failed tests
**Skip if**: tests/echo_plugins.rs tests print `skipped:` and pass when the CONNECT_ECHO_PLUGINS_DIR folder is missing; tests/private_marketplace.rs prints `skipped:` and passes when CONNECT_PRIVATE_MARKETPLACE_DIR is unset; tests/codemie_plugins.rs likewise when CONNECT_CODEMIE_PLUGINS_DIR is unset; the live_* Claude tests are #[ignore]
**Notes**: Do not skip the JS half for a Rust-only change that alters a response shape: the regenerated contract fixtures under ui/test/fixtures/contract are what the JS tests read. Rust unit tests live inline under #[cfg(test)], in sibling test modules (workspace/meetings/tests.rs, notes_tests.rs) and in src-tauri/tests/.

### build

**Run**: `make build`
**Side effects**: downloads Node and installs the CLI tree (stage), downloads the pinned speech archive into assets/macos/speech-downloads and stages the runtime into assets/macos/speech (scripts/stage-speech.sh, Apple Silicon; the archive's SHA-256 is checked on every stage), writes assets/staging-manifest.json, builds the app and DMG with tauri.speech.macos.json under src-tauri/target/release/bundle, runs the bundled shim
**Pass**: exit 0 and `Done. All assertions passed.`
**Fail**: exit 1 with `[build] <reason>` naming the failed assertion; exit 2 on an unknown argument
**Skip if**: a logic-only change already verified by tests (saves about 2-5 min)
**Notes**: Staging the runtime (`scripts/stage-runtime.sh`) is a prerequisite of `make build` / `build-installer.sh`, not of cargo commands: CI runs clippy, `cargo test` and `tauri build` without it. `make build-fast` (--skip-stage) reuses the staged tree and still verifies; `make build-app` (stage-speech.sh, then `CI=true cargo tauri build --config tauri.speech.macos.json`) verifies nothing, for UI-only changes. `scripts/check-speech-bundle.sh <app>` (build-installer.sh, CI, release with `--signed`) checks the speech libraries are in Contents/Frameworks, the notices in Resources and CoreAudio weak-linked. Windows: `.\build-installer.ps1` writes the git-ignored assets\windows\bin\runtime-key, stages the speech runtime (`scripts\stage-speech.ps1`: the Vulkan build into the git-ignored assets\windows\speech, the CPU build into its cpu\ folder), builds the NSIS installer with `tauri.speech.windows.json` and asserts the bundle, ending with `Done - all assertions passed.` (exit 1 with `[build] <reason>` on a failed assertion).
