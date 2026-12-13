#!/usr/bin/env bash
# Checks that a built macOS .app carries the speech runtime and still starts before macOS 14.2:
#   * every library src-tauri/tauri.speech.macos.json lists is in Contents/Frameworks,
#   * NeMo-Speech.cpp's NOTICE and THIRD-PARTY-NOTICES are in Contents/Resources/licenses,
#   * CoreAudio is weak-linked in the app's binary (src-tauri/build.rs): its process-tap calls are
#     macOS 14.2+, and linked strong the app won't start on 10.15–14.1.
# With --signed it also checks every framework is signed with the app's Team ID (under the
# hardened runtime, library validation refuses a library signed by anyone else) and carries a
# secure timestamp (notarization refuses nested code without one).
# Used by build-installer.sh, CI and the release workflow, after `tauri build --config
# tauri.speech.macos.json`.
# Usage: scripts/check-speech-bundle.sh <path to .app> [--signed]
set -euo pipefail

APP="${1:?usage: check-speech-bundle.sh <path to .app> [--signed]}"
SIGNED=0
case "${2:-}" in
  "") ;;
  --signed) SIGNED=1 ;;
  *) echo "[speech-bundle] unknown argument: $2" >&2; exit 2 ;;
esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
fail() { echo "[speech-bundle] $*" >&2; exit 1; }

[ -d "$APP" ] || fail "no app bundle at $APP"
FW="$APP/Contents/Frameworks"
RES="$APP/Contents/Resources"
LIBS="$(node -e "process.stdout.write(require(process.argv[1]).bundle.macOS.frameworks.map(f => f.split('/').pop()).join(' '))" "$ROOT/src-tauri/tauri.speech.macos.json")"
[ -n "$LIBS" ] || fail "tauri.speech.macos.json lists no frameworks"
for lib in $LIBS; do
  [ -s "$FW/$lib" ] || fail "the bundle is missing the speech runtime's $lib in Contents/Frameworks"
done
[ -f "$RES/licenses/nemo-speech/NOTICE" ] || fail "the bundle is missing NeMo-Speech.cpp's NOTICE"
[ -f "$RES/licenses/THIRD-PARTY-NOTICES" ] || fail "the bundle is missing THIRD-PARTY-NOTICES"

EXE="$APP/Contents/MacOS/$(plutil -extract CFBundleExecutable raw "$APP/Contents/Info.plist")"
[ -f "$EXE" ] || fail "no app binary at $EXE"
CA_IMPORTS="$(nm -m "$EXE" | grep '(from CoreAudio)' || true)"
[ -n "$CA_IMPORTS" ] || fail "nm shows no CoreAudio import in $EXE; the weak-link check can't run"
STRONG_CA="$(echo "$CA_IMPORTS" | grep -v 'weak external' || true)"
[ -z "$STRONG_CA" ] || fail "CoreAudio is linked strong (build.rs weak-links it):
$STRONG_CA"

if [ "$SIGNED" = 1 ]; then
  codesign --verify --deep --strict "$APP" || fail "the app's signature doesn't verify"
  team() { codesign -dv "$1" 2>&1 | sed -n 's/^TeamIdentifier=//p'; }
  APP_TEAM="$(team "$APP")"
  [ -n "$APP_TEAM" ] && [ "$APP_TEAM" != "not set" ] || fail "the app has no Team ID"
  for lib in $LIBS; do
    [ "$(team "$FW/$lib")" = "$APP_TEAM" ] || fail "$lib isn't signed with the app's Team ID ($APP_TEAM)"
    codesign -dvv "$FW/$lib" 2>&1 | grep -q '^Timestamp=' || fail "$lib's signature has no secure timestamp"
  done
fi

echo "    speech runtime: $(echo "$LIBS" | wc -w | tr -d ' ') libraries in Contents/Frameworks, notices in Resources, CoreAudio weak ($(echo "$CA_IMPORTS" | wc -l | tr -d ' ') imports)"
