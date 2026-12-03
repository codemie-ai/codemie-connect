#!/usr/bin/env bash
# Notarize and staple a DMG with an App Store Connect Team API key.
# Usage: .github/scripts/notarize-dmg.sh <path-to-dmg>
# Requires env: APPLE_API_KEY_ID, APPLE_API_ISSUER, APPLE_API_KEY_P8 (base64-encoded .p8)
# Optional env: NOTARY_TIMEOUT (default 20m)
set -euo pipefail

DMG_PATH="${1:?usage: notarize-dmg.sh <path-to-dmg>}"
: "${APPLE_API_KEY_ID:?APPLE_API_KEY_ID is not set}"
: "${APPLE_API_ISSUER:?APPLE_API_ISSUER is not set}"
: "${APPLE_API_KEY_P8:?APPLE_API_KEY_P8 is not set}"
NOTARY_TIMEOUT="${NOTARY_TIMEOUT:-20m}"

WORK_DIR="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/notary.XXXXXX")"
trap 'rm -rf "${WORK_DIR}"' EXIT
KEY_PATH="${WORK_DIR}/AuthKey_${APPLE_API_KEY_ID}.p8"
printf '%s' "${APPLE_API_KEY_P8}" | base64 --decode > "${KEY_PATH}" 2>/dev/null || true
chmod 600 "${KEY_PATH}"
if ! grep -q -- '-----BEGIN PRIVATE KEY-----' "${KEY_PATH}"; then
  echo "::error::APPLE_API_KEY_P8 did not decode to a .p8 key. Store the key as base64 (base64 -i AuthKey_<KEYID>.p8)." >&2
  exit 1
fi

AUTH=(--key "${KEY_PATH}" --key-id "${APPLE_API_KEY_ID}" --issuer "${APPLE_API_ISSUER}")
RESULT="${WORK_DIR}/submit.json"

json_field() {
  plutil -extract "$1" raw -o - "${RESULT}" 2>/dev/null || true
}

echo "Notarizing ${DMG_PATH} (timeout ${NOTARY_TIMEOUT})..."
SUBMIT_RC=0
xcrun notarytool submit "${DMG_PATH}" "${AUTH[@]}" \
  --wait --timeout "${NOTARY_TIMEOUT}" --output-format json > "${RESULT}" || SUBMIT_RC=$?
cat "${RESULT}"
echo

SUBMISSION_ID="$(json_field id)"
STATUS="$(json_field status)"

if [[ -n "${SUBMISSION_ID}" ]]; then
  echo "Fetching notarization log for ${SUBMISSION_ID}..."
  xcrun notarytool log "${SUBMISSION_ID}" "${AUTH[@]}" || true
fi

if [[ "${STATUS}" != "Accepted" ]]; then
  echo "::error::Notarization not accepted (status: ${STATUS:-unknown}, notarytool exit ${SUBMIT_RC})." >&2
  exit 1
fi

# Apple can take a moment to publish the ticket after acceptance; retry stapling
# instead of resubmitting the whole DMG.
for attempt in 1 2 3 4 5; do
  if xcrun stapler staple "${DMG_PATH}"; then
    xcrun stapler validate "${DMG_PATH}"
    exit 0
  fi
  echo "Stapling attempt ${attempt} failed; retrying in 30s..."
  sleep 30
done

echo "::error::Stapling failed after notarization ${SUBMISSION_ID} was accepted." >&2
exit 1
