#!/usr/bin/env bash
# Stages the speech runtime for the macOS bundle: NeMo-Speech.cpp's prebuilt release (Apache-2.0,
# NVIDIA), pinned and checked by SHA-256. Copies the libraries Connect's speech engine loads, under
# their install names, and the project's license files into assets/macos/speech/.
# `cargo tauri build --config tauri.speech.macos.json` puts them in Contents/Frameworks, signed
# with the app, where Connect loads them at first use (src-tauri/src/recording/speech/nemo.rs).
# A build without them runs normally; only transcription is off.
# Usage: scripts/stage-speech.sh [--force]
#   --force                 Stage again even if this version is staged.
#   NEMO_SPEECH_ARCHIVE=f   Use an already-downloaded archive (still checked).
# The archive is kept in assets/macos/speech-downloads/ (what CI caches). Every stage checks its
# SHA-256 and extracts it again; a kept archive that fails the check is downloaded again. Locally an
# already-staged folder is kept as it is; with CI set (CI and the release) it never is, so nothing is
# built or signed from files that weren't checked in this run. Apple Silicon only. Idempotent.
set -euo pipefail

FORCE=0
for arg in "$@"; do
  case "$arg" in
    --force) FORCE=1 ;;
    *) echo "[stage-speech] unknown argument: $arg" >&2; exit 2 ;;
  esac
done

VERSION=0.3.1
NAME="nemo-speech-$VERSION-macos-aarch64-metal"
URL="https://github.com/NVIDIA/NeMo-Speech.cpp/releases/download/v$VERSION/$NAME.tar.gz"
SHA=97f776f7dfb2c17c591105b1fab5125908ce7ac235d8d34fe0193e47595df326
# libnemo_speech_asr_c and everything it links (otool -L), by install name. Keep in step with
# src-tauri/tauri.speech.macos.json.
LIBS="libnemo_speech_asr_c.2.dylib libnemo_speech_asr.dylib libnemo_speech_speechlm.dylib
  libnemo_speech_text_normalization.dylib libllama.0.dylib libllama-common.0.dylib libggml.0.dylib
  libggml-base.0.dylib libggml-cpu.0.dylib libggml-blas.0.dylib libggml-metal.0.dylib"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/assets/macos/speech"
DOWNLOADS="$ROOT/assets/macos/speech-downloads"

fail() { echo "[stage-speech] $*" >&2; exit 1; }
say()  { printf '\033[36m==> %s\033[0m\n' "$*"; }

if [ "$FORCE" = 0 ] && [ -z "${CI:-}" ] && [ "$(cat "$OUT/VERSION" 2>/dev/null)" = "$VERSION" ]; then
  say "NeMo-Speech.cpp $VERSION already staged in assets/macos/speech"
  exit 0
fi

sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
ARCHIVE="${NEMO_SPEECH_ARCHIVE:-$DOWNLOADS/$NAME.tar.gz}"
if [ -z "${NEMO_SPEECH_ARCHIVE:-}" ]; then
  if [ -f "$ARCHIVE" ] && [ "$(sha "$ARCHIVE")" != "$SHA" ]; then
    say "The kept archive fails its checksum; downloading it again"
    rm -f "$ARCHIVE"
  fi
  if [ ! -f "$ARCHIVE" ]; then
    say "Fetching NeMo-Speech.cpp $VERSION (macOS arm64, Metal)..."
    mkdir -p "$DOWNLOADS"
    curl -fL --retry 3 -o "$ARCHIVE.part" "$URL" || fail "download failed: $URL"
    mv "$ARCHIVE.part" "$ARCHIVE"
  fi
fi
GOT="$(sha "$ARCHIVE")"
if [ "$GOT" != "$SHA" ]; then
  # A download of ours that fails the check isn't kept (an archive given by the caller is theirs).
  [ -n "${NEMO_SPEECH_ARCHIVE:-}" ] || rm -f "$ARCHIVE"
  fail "checksum mismatch for $ARCHIVE: $GOT, expected $SHA"
fi

tar -xzf "$ARCHIVE" -C "$WORK"
rm -rf "$OUT"
mkdir -p "$OUT/licenses"
for lib in $LIBS; do
  cp -L "$WORK/$NAME/lib/$lib" "$OUT/$lib" || fail "the archive has no lib/$lib"
done
cp -R "$WORK/$NAME/share/licenses/nemo-speech/." "$OUT/licenses/"
echo "$VERSION" > "$OUT/VERSION"
say "Staged NeMo-Speech.cpp $VERSION: $(du -sh "$OUT" | cut -f1) in assets/macos/speech"
