#!/usr/bin/env bash
# Notarize and staple a DMG with an App Store Connect Team API key.
# Usage: scripts/notarize-dmg.sh <path-to-dmg>
# Requires env: APPLE_API_KEY_ID, APPLE_API_ISSUER, APPLE_API_KEY_P8 (base64-encoded .p8)
set -euo pipefail

DMG_PATH="${1:?usage: notarize-dmg.sh <path-to-dmg>}"
: "${APPLE_API_KEY_ID:?APPLE_API_KEY_ID is not set}"
: "${APPLE_API_ISSUER:?APPLE_API_ISSUER is not set}"
: "${APPLE_API_KEY_P8:?APPLE_API_KEY_P8 is not set}"

KEY_DIR="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/notary.XXXXXX")"
trap 'rm -rf "${KEY_DIR}"' EXIT
KEY_PATH="${KEY_DIR}/AuthKey_${APPLE_API_KEY_ID}.p8"
printf '%s' "${APPLE_API_KEY_P8}" | base64 --decode > "${KEY_PATH}"
chmod 600 "${KEY_PATH}"

AUTH=(--key "${KEY_PATH}" --key-id "${APPLE_API_KEY_ID}" --issuer "${APPLE_API_ISSUER}")
LOG="$(mktemp "${KEY_DIR}/notarytool.XXXXXX")"

echo "Notarizing ${DMG_PATH}..."
xcrun notarytool submit "${DMG_PATH}" "${AUTH[@]}" --wait 2>&1 | tee "${LOG}"

UUID=$(awk '/id: / { print $2; exit; }' "${LOG}")
if [[ -n "${UUID}" ]]; then
  echo "Fetching notarization log for ${UUID}..."
  xcrun notarytool log "${UUID}" "${AUTH[@]}" || true
fi

if ! grep -q "status: Accepted" "${LOG}"; then
  echo "::error::Notarization was not accepted for ${DMG_PATH}." >&2
  exit 1
fi

echo "Stapling ticket to DMG..."
xcrun stapler staple "${DMG_PATH}"
xcrun stapler validate "${DMG_PATH}"
