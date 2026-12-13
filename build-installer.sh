#!/usr/bin/env bash
# build-installer.sh
# Stages the Node runtime + CodeMie CLI tree and the speech runtime, verifies every artifact, then
# builds the macOS .app and DMG via Tauri. The app bundles only the shim: on
# first launch it downloads Node.js from nodejs.org and installs the CLI from
# npm with the lock file staged here (assets/codemie-cli/package-lock.json),
# which the app embeds at compile time. Nothing has to be uploaded.
#
# Usage: ./build-installer.sh [--skip-stage]
#
# --skip-stage   Reuse an already-staged tree. Does NOT skip verification.
#
# There is deliberately no switch to skip verification. Every defect the Windows
# script guards against was produced by a tool that reported success:
#   * pkg emitted a warning and exited 0, shipping a snapshot missing a file.
#   * dist/index.js exits 0 and prints nothing, so the CLI never starts.
#   * A glob in bundle.resources flattens the tree and reports errors: 0.
#   * A lock file for another CLI version would install a CLI nobody tested.
# An exit-code check is not verification. Do not add a bypass.
set -euo pipefail

SKIP_STAGE=0
for arg in "$@"; do
  case "$arg" in
    --skip-stage) SKIP_STAGE=1 ;;
    *) echo "[build] unknown argument: $arg" >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "$0")" && pwd)"
CFG="$ROOT/runtime.json"
NODE_BIN="$ROOT/assets/macos/node/bin/node"
CLI_DIR="$ROOT/assets/codemie-cli"
CLI_MODULES="$CLI_DIR/node_modules"
CLI_ENTRY="$CLI_MODULES/@codemieai/code/bin/codemie.js"
MANIFEST="$ROOT/assets/staging-manifest.json"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/src-tauri/target}"

fail() { echo; echo "[build] $*" >&2; exit 1; }
step() { echo; printf '\033[36m==> %s\033[0m\n' "$*"; }
# node is only used to read JSON here and in the staging script; the product never needs it.
command -v node >/dev/null 2>&1 || fail "a system node is required to run this script (only for reading runtime.json and running npm)"
PRODUCT="$(node -e "process.stdout.write(JSON.parse(require('fs').readFileSync(process.argv[1],'utf8')).productName)" "$ROOT/src-tauri/tauri.conf.json")"
APP="$TARGET_DIR/release/bundle/macos/$PRODUCT.app"
RES="$APP/Contents/Resources"

cfg()  { node -e "process.stdout.write(String(JSON.parse(require('fs').readFileSync(process.argv[1],'utf8'))[process.argv[2]] ?? ''))" "$CFG" "$1"; }

NODE_VERSION="$(cfg nodeVersion)"
CLI_VERSION="$(cfg cliVersion)"

# ── 1. Stage ────────────────────────────────────────────────────────────────
if [ "$SKIP_STAGE" = 1 ]; then
  step "[1/5] Skipping staging (--skip-stage); verification still runs"
else
  step "[1/5] Staging runtime and CLI tree"
  "$ROOT/scripts/stage-runtime.sh" || fail "scripts/stage-runtime.sh failed"
  "$ROOT/scripts/stage-speech.sh" || fail "scripts/stage-speech.sh failed"
fi

# ── 2. Pre-build assertions ─────────────────────────────────────────────────
step "[2/5] Verifying staged artifacts"
[ -f "$NODE_BIN" ] || fail "missing bundled runtime: $NODE_BIN"
[ -x "$NODE_BIN" ] || fail "bundled runtime is not executable: $NODE_BIN"
NODE_SIZE="$(stat -f %z "$NODE_BIN")"
[ "$NODE_SIZE" -gt 10485760 ] || fail "bundled node is $NODE_SIZE bytes, expected > 10 MB: $NODE_BIN"
NODE_REPORTED="$("$NODE_BIN" --version 2>&1)" || fail "node --version failed: $NODE_REPORTED"
[ "$NODE_REPORTED" = "v$NODE_VERSION" ] || fail "bundled node reports $NODE_REPORTED but runtime.json pins v$NODE_VERSION"
echo "    node $NODE_REPORTED ($(( NODE_SIZE / 1048576 )) MB)"

NPM_BIN="$ROOT/assets/macos/node/bin/npm"
[ -f "$NPM_BIN" ] || fail "missing bundled npm: $NPM_BIN"
[ -x "$NPM_BIN" ] || fail "bundled npm is not executable: $NPM_BIN"
[ -s "$NPM_BIN" ] || fail "bundled npm is empty: $NPM_BIN"
NPM_CLI="$ROOT/assets/macos/node/lib/node_modules/npm/bin/npm-cli.js"
[ -s "$NPM_CLI" ] || fail "missing or empty: $NPM_CLI (the npm shim would exec into this and fail at runtime)"
NPM_REPORTED="$("$NPM_BIN" --version 2>&1)" || fail "bundled npm --version failed: $NPM_REPORTED ($NPM_BIN)"
[ -n "$(echo "$NPM_REPORTED" | tr -d '[:space:]')" ] || fail "bundled npm produced NO output: $NPM_BIN"
echo "    npm $NPM_REPORTED"

for rel in \
  "@codemieai/code/bin/codemie.js" \
  "@codemieai/code/dist/cli/index.js" \
  "@codemieai/code/package.json" \
  "keytar/build/Release/keytar.node"; do
  p="$CLI_MODULES/$rel"
  [ -f "$p" ] || fail "missing required bundled file: $p"
  [ -s "$p" ] || fail "required bundled file is empty: $p"
done

[ -f "$MANIFEST" ] || fail "missing staging manifest: $MANIFEST (run without --skip-stage)"
MF_CLI="$(node -e "process.stdout.write(require(process.argv[1]).cliVersion)" "$MANIFEST")"
[ "$MF_CLI" = "$CLI_VERSION" ] || fail "staging manifest reports CLI $MF_CLI but runtime.json pins $CLI_VERSION"
echo "    CLI $MF_CLI: $(node -e "const m=require(process.argv[1]);process.stdout.write(m.fileCount+' files, '+Math.round(m.byteSize/1048576)+' MB')" "$MANIFEST")"

SPEECH="$ROOT/assets/macos/speech"
[ -s "$SPEECH/libnemo_speech_asr_c.2.dylib" ] || fail "missing speech runtime: $SPEECH (run scripts/stage-speech.sh)"
echo "    speech runtime: NeMo-Speech.cpp $(cat "$SPEECH/VERSION")"

# ── 3. Smoke-test the staged tree ───────────────────────────────────────────
step "[3/5] Smoke-testing the staged CLI"
# Non-empty stdout is the real assertion. dist/index.js would exit 0 silently.
CLI_SMOKE_CWD="$(mktemp -d)"
SMOKE="$(cd "$CLI_SMOKE_CWD" && env -i HOME="$CLI_SMOKE_CWD" PATH=/usr/bin:/bin CODEMIE_AUTO_UPDATE=false "$NODE_BIN" "$CLI_ENTRY" --version 2>&1)" || fail "staged CLI exited non-zero: $SMOKE"
rm -rf "$CLI_SMOKE_CWD"
[ -n "$(echo "$SMOKE" | tr -d '[:space:]')" ] || fail "staged CLI produced NO output. The entry point is almost certainly wrong: dist/index.js is a library barrel that exits 0 and prints nothing. Expected bin/codemie.js."
echo "    codemie --version -> $SMOKE"

# ── 4. Build ────────────────────────────────────────────────────────────────
step "[4/5] Building .app and DMG via Tauri"
# `app` keeps the .app on disk (tauri-bundler deletes it when only dmg is requested).
# tauri.speech.macos.json adds the speech libraries to Contents/Frameworks (signed with the app).
(cd "$ROOT/src-tauri" && CI=true cargo tauri build --bundles app dmg --config tauri.speech.macos.json) || fail "cargo tauri build failed"

# ── 5. Post-build assertions ────────────────────────────────────────────────
step "[5/5] Verifying the produced bundle"
[ -d "$APP" ] || fail "no app bundle at $APP"

[ -f "$RES/bin/codemie" ] || fail "bundle is missing bin/codemie (looked at $RES/bin/codemie)"
[ -x "$RES/bin/codemie" ] || fail "bundled shim is not executable: $RES/bin/codemie"
# npm would put every command the CLI declares on PATH (codemie-claude, ...).
for n in $(node -e "process.stdout.write(Object.keys(require(process.argv[1]).packages['node_modules/@codemieai/code'].bin).join(' '))" "$CLI_DIR/package-lock.json"); do
  [ -x "$RES/bin/$n" ] || fail "bundle is missing the $n command: $RES/bin/$n"
done
[ -f "$APP/Contents/Frameworks/libnemo_speech_asr_c.2.dylib" ] || fail "bundle is missing the speech runtime in Contents/Frameworks"
[ -f "$RES/licenses/nemo-speech/NOTICE" ] || fail "bundle is missing NeMo-Speech.cpp's NOTICE"
[ -f "$RES/licenses/THIRD-PARTY-NOTICES" ] || fail "bundle is missing THIRD-PARTY-NOTICES"
# CoreAudio's process-tap calls are macOS 14.2+; linked strong, the app won't start on 10.15–14.1.
CA_IMPORTS="$(nm -m "$TARGET_DIR/release/app" | grep '(from CoreAudio)' || true)"
[ -n "$CA_IMPORTS" ] || fail "nm shows no CoreAudio import in $TARGET_DIR/release/app; the weak-link check can't run"
STRONG_CA="$(echo "$CA_IMPORTS" | grep -v 'weak external' || true)"
[ -z "$STRONG_CA" ] || fail "CoreAudio is linked strong (build.rs weak-links it):
$STRONG_CA"
[ ! -e "$RES/node" ] || fail "Node is bundled again: $RES/node (it is downloaded on first launch)"
[ ! -e "$RES/cli" ] || fail "the CLI is bundled again: $RES/cli (it is installed on first launch)"

# The app installs the CLI with the lock file it embeds; it has to pin the same
# CLI as runtime.json, or first launches would install an untested tree.
LOCK_CLI="$(node -e "process.stdout.write(require(process.argv[1]).packages['node_modules/@codemieai/code'].version)" "$CLI_DIR/package-lock.json")"
[ "$LOCK_CLI" = "$CLI_VERSION" ] || fail "assets/codemie-cli/package-lock.json pins CLI $LOCK_CLI, runtime.json pins $CLI_VERSION"

for f in "$RES"/bin/*; do
  case "$f" in *.exe) fail "Windows binary present in the macOS bundle: $f" ;; esac
done

# The strongest check: lay the staged runtime out the way the app installs it,
# then run the bundled shim exactly as an installed user would, in a clean
# environment.
TEST_HOME="$(mktemp -d)"
trap 'rm -rf "$TEST_HOME"' EXIT
RT="$TEST_HOME/Library/Application Support/CodeMie/runtime"
mkdir -p "$RT/node-$NODE_VERSION" "$RT/cli-$CLI_VERSION"
cp -R "$ROOT/assets/macos/node/." "$RT/node-$NODE_VERSION/"
cp -R "$CLI_MODULES" "$RT/cli-$CLI_VERSION/node_modules"
touch "$RT/node-$NODE_VERSION/.complete" "$RT/cli-$CLI_VERSION/.complete"
ln -s "node-$NODE_VERSION" "$RT/node"
ln -s "cli-$CLI_VERSION" "$RT/cli"
SHIM_OUT="$(cd "$TEST_HOME" && env -i HOME="$TEST_HOME" PATH=/usr/bin:/bin CODEMIE_AUTO_UPDATE=false "$RES/bin/codemie" --version 2>&1)" || fail "bundled shim exited non-zero: $SHIM_OUT"
[ -n "$(echo "$SHIM_OUT" | tr -d '[:space:]')" ] || fail "bundled shim produced NO output: $RES/bin/codemie"
echo "    bundled shim: codemie --version -> $SHIM_OUT"

APP_KB="$(du -sk "$APP" | cut -f1)"
echo "    app bundle: $(( APP_KB / 1024 )) MB (Node and the CLI are installed on first launch, not bundled)"

DMG="$(ls -t "$TARGET_DIR/release/bundle/dmg/"*.dmg 2>/dev/null | head -1 || true)"
[ -n "$DMG" ] || fail "no .dmg produced in $TARGET_DIR/release/bundle/dmg"
DMG_BYTES="$(stat -f %z "$DMG")"
[ "$DMG_BYTES" -lt 20971520 ] || fail "DMG is $(( DMG_BYTES / 1048576 )) MB, expected under 20 MB: Node or the CLI is probably bundled again"

echo
printf '\033[32m==> Done. All assertions passed.\033[0m\n'
echo "    App:  $APP"
echo "    DMG:  $DMG"
echo "    Size: $(( DMG_BYTES / 1048576 )) MB"
