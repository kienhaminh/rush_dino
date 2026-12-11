#!/usr/bin/env bash
# Build the macOS installer: a disk image holding RushDino.app (desktop app plus the bundled
# rushdino server) that installs by dragging the app to Applications.
#
#   scripts/build-mac-installer.sh
#
# Builds with `scripts/build-and-run.sh release` in a temporary folder (the everyday
# dist/RushDino.app is left alone) and writes dist/RushDino-<version>-<arch>.dmg (+ .sha256)
# for this Mac's architecture.
#
# Signing. Without credentials the app is ad-hoc signed: it runs on this Mac, and another Mac
# opens it only after System Settings › Privacy & Security › Open Anyway. With both
#   APPLE_SIGNING_IDENTITY  e.g. "Developer ID Application: Your Name (TEAMID)"
#   APPLE_NOTARY_PROFILE    a profile saved once with `xcrun notarytool store-credentials`
# the app is signed and notarized (scripts/sign-and-notarize.sh), then the disk image too.
#
# RUSHDINO_DIST_DIR (default <checkout>/dist) is where the image goes; RUSHDINO_APP_VERSION and
# RUSHDINO_BUILD_NUMBER pass through to build-and-run.sh.
set -euo pipefail

usage() {
  echo "usage: $0" >&2
}

die() {
  printf '%s\n' "$*" >&2
  exit 1
}

case "${1-}" in
  -h | --help)
    usage
    exit 0
    ;;
esac
[[ $# -eq 0 ]] || { usage; exit 2; }

IDENTITY="${APPLE_SIGNING_IDENTITY:-}"
PROFILE="${APPLE_NOTARY_PROFILE:-}"
[[ -z "$IDENTITY" && -z "$PROFILE" || -n "$IDENTITY" && -n "$PROFILE" ]] \
  || die "set both APPLE_SIGNING_IDENTITY and APPLE_NOTARY_PROFILE to sign, or neither for an ad-hoc build"
command -v hdiutil >/dev/null 2>&1 || die "hdiutil not found: build the macOS installer on a Mac"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="${RUSHDINO_DIST_DIR:-$ROOT_DIR/dist}"
[[ "$DIST_DIR" == /* ]] || DIST_DIR="$ROOT_DIR/$DIST_DIR"
VERSION="${RUSHDINO_APP_VERSION:-$(
  awk -F ' *= *' '/^version = / { gsub(/"/, "", $2); print $2; exit }' "$ROOT_DIR/Cargo.toml"
)}"
[[ -n "$VERSION" ]] || die "could not read the version from Cargo.toml"
ARCH="$(uname -m)"
DMG="$DIST_DIR/RushDino-$VERSION-$ARCH.dmg"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
APP="$STAGE/RushDino.app"

echo "▸ building RushDino $VERSION ($ARCH)"
RUSHDINO_DIST_DIR="$STAGE" RUSHDINO_APP_VERSION="$VERSION" "$ROOT_DIR/scripts/build-and-run.sh" release

sign_args=()
if [[ -n "$IDENTITY" ]]; then
  RUSHDINO_DIST_DIR="$STAGE" "$ROOT_DIR/scripts/sign-and-notarize.sh"
  sign_args=(--sign-identity "$IDENTITY" --notary-profile "$PROFILE")
else
  codesign --verify --deep --strict "$APP"
fi

"$ROOT_DIR/scripts/make-dmg.sh" --app "$APP" --output "$DMG" ${sign_args[@]+"${sign_args[@]}"}

echo
echo "Installer: $DMG"
if [[ -n "$IDENTITY" ]]; then
  echo "Signed with $IDENTITY and notarized: it opens on any Mac."
else
  echo "Ad-hoc signed: it opens on this Mac. On another Mac, after the first try, open it from"
  echo "System Settings › Privacy & Security › Open Anyway."
fi
