#!/usr/bin/env bash
#
# Sign + notarize + staple the RushDino desktop app (GPUI, `crates/desktop/`).
#
# Assumes `scripts/build.sh --release` has produced `dist/RushDino.app`.
#
# Required environment:
#   APPLE_SIGNING_IDENTITY   e.g. "Developer ID Application: Your Name (TEAMID)"
#   APPLE_NOTARY_PROFILE     notarytool keychain profile name (set up once via
#                            `xcrun notarytool store-credentials`)
#
# Optional:
#   APP_NAME                 default: RushDino
#   RUSHDINO_DIST_DIR        default: <checkout>/dist (same as build.sh)
#
# Usage:
#   export APPLE_SIGNING_IDENTITY="Developer ID Application: ... (TEAMID)"
#   export APPLE_NOTARY_PROFILE="rushdino-notary"
#   scripts/sign-and-notarize.sh
set -euo pipefail

if [[ $# -ne 0 ]]; then
  echo "usage: $0" >&2
  exit 2
fi

cd "$(dirname "$0")/.."

APP_NAME="${APP_NAME:-RushDino}"
APP_PATH="${RUSHDINO_DIST_DIR:-$PWD/dist}/${APP_NAME}.app"
APP_ENTITLEMENTS="crates/desktop/assets/macos/RushDino.entitlements"

: "${APPLE_SIGNING_IDENTITY:?APPLE_SIGNING_IDENTITY is required}"
: "${APPLE_NOTARY_PROFILE:?APPLE_NOTARY_PROFILE is required}"

if [[ ! -d "${APP_PATH}" ]]; then
  echo "✗ app not found: ${APP_PATH}" >&2
  echo "  run scripts/build.sh --release first" >&2
  exit 1
fi

echo "▸ signing ${APP_PATH}"
CEF_FRAMEWORK="${APP_PATH}/Contents/Frameworks/Chromium Embedded Framework.framework"
if [[ -d "${CEF_FRAMEWORK}" ]]; then
  while IFS= read -r -d '' lib; do
    codesign --force --options runtime --timestamp \
      --sign "${APPLE_SIGNING_IDENTITY}" "$lib"
  done < <(find "${CEF_FRAMEWORK}" -type f -name '*.dylib' -print0)
  codesign --force --options runtime --timestamp \
    --sign "${APPLE_SIGNING_IDENTITY}" "${CEF_FRAMEWORK}"
fi
for helper_app in "${APP_PATH}/Contents/Frameworks/${APP_NAME} Helper"*.app; do
  if [[ -d "${helper_app}" ]]; then
    codesign --force --options runtime --timestamp \
      --sign "${APPLE_SIGNING_IDENTITY}" "${helper_app}"
  fi
done
codesign --force --options runtime --timestamp \
  --sign "${APPLE_SIGNING_IDENTITY}" --entitlements "${APP_ENTITLEMENTS}" \
  "${APP_PATH}/Contents/MacOS/${APP_NAME}"
codesign --force --options runtime --timestamp \
  --sign "${APPLE_SIGNING_IDENTITY}" --entitlements "${APP_ENTITLEMENTS}" \
  "${APP_PATH}"

echo "▸ verifying signature"
codesign -vvv --deep --strict "${APP_PATH}"

echo "▸ zipping for notarization"
ZIP_PATH="/tmp/${APP_NAME}-notarize.zip"
/usr/bin/ditto -c -k --sequesterRsrc --keepParent "${APP_PATH}" "${ZIP_PATH}"

echo "▸ submitting to notarytool (this can take a few minutes)"
xcrun notarytool submit "${ZIP_PATH}" \
  --keychain-profile "${APPLE_NOTARY_PROFILE}" \
  --wait

echo "▸ stapling ticket to .app"
xcrun stapler staple "${APP_PATH}"
xcrun stapler validate "${APP_PATH}"

rm -f "${ZIP_PATH}"

echo "▸ final Gatekeeper check"
spctl -a -vvv -t install "${APP_PATH}" 2>&1 | sed 's/^/  /'

echo "✓ signed, notarized, stapled"
echo "  app: ${APP_PATH}"
