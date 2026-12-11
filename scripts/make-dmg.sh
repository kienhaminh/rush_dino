#!/usr/bin/env bash
# Wrap a signed RushDino.app in a disk image that installs by drag and drop: the app beside a
# link to /Applications.
#
#   scripts/make-dmg.sh --app <RushDino.app> --output <file.dmg>
#                       [--volume-name <name>] [--sign-identity <id> --notary-profile <profile>]
#
# Writes <file.dmg> and <file.dmg>.sha256. With --sign-identity and --notary-profile the image is
# signed, notarized and stapled too; the app inside must already carry the same Developer ID
# signature (scripts/sign-and-notarize.sh). Needs macOS (hdiutil).
set -euo pipefail

usage() {
  echo "usage: $0 --app <RushDino.app> --output <file.dmg> [--volume-name <name>] [--sign-identity <id> --notary-profile <profile>]"
}

die() {
  printf '%s\n' "$*" >&2
  exit 1
}

APP=""
OUTPUT=""
VOLUME_NAME="RushDino"
SIGN_IDENTITY=""
NOTARY_PROFILE=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --app | --output | --volume-name | --sign-identity | --notary-profile)
      [[ $# -ge 2 && -n "$2" ]] || { usage >&2; exit 2; }
      case "$1" in
        --app) APP="$2" ;;
        --output) OUTPUT="$2" ;;
        --volume-name) VOLUME_NAME="$2" ;;
        --sign-identity) SIGN_IDENTITY="$2" ;;
        --notary-profile) NOTARY_PROFILE="$2" ;;
      esac
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      exit 2
      ;;
  esac
done

[[ -n "$APP" && -n "$OUTPUT" ]] || { usage >&2; exit 2; }
[[ "$OUTPUT" == *.dmg ]] || die "--output must name a .dmg file: $OUTPUT"
[[ -z "$SIGN_IDENTITY" && -z "$NOTARY_PROFILE" || -n "$SIGN_IDENTITY" && -n "$NOTARY_PROFILE" ]] \
  || die "--sign-identity and --notary-profile go together"
[[ -f "$APP/Contents/Info.plist" ]] || die "app not found: $APP"
command -v hdiutil >/dev/null 2>&1 || die "hdiutil not found: disk images are made on macOS"

mkdir -p "$(dirname "$OUTPUT")"
OUTPUT="$(cd "$(dirname "$OUTPUT")" && pwd)/$(basename "$OUTPUT")"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/$(basename "$APP")"
ln -s /Applications "$STAGE/Applications"

rm -f "$OUTPUT" "$OUTPUT.sha256"
# hdiutil now and then fails with "Resource busy" right after a copy (often on CI runners).
for attempt in 1 2 3; do
  if hdiutil create -volname "$VOLUME_NAME" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$OUTPUT" >/dev/null; then
    break
  fi
  [[ "$attempt" -lt 3 ]] || die "hdiutil could not create $OUTPUT"
  sleep 5
done

if [[ -n "$SIGN_IDENTITY" ]]; then
  echo "▸ signing, notarizing and stapling $(basename "$OUTPUT") (this can take a few minutes)"
  codesign --force --timestamp --sign "$SIGN_IDENTITY" "$OUTPUT"
  xcrun notarytool submit "$OUTPUT" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$OUTPUT"
  xcrun stapler validate "$OUTPUT"
fi
hdiutil verify "$OUTPUT" >/dev/null

python3 - "$OUTPUT" <<'PY'
import hashlib, sys
from pathlib import Path
image = Path(sys.argv[1])
digest = hashlib.sha256(image.read_bytes()).hexdigest()
image.with_name(image.name + ".sha256").write_text(f"{digest}  {image.name}\n", encoding="ascii")
PY

echo "Built $OUTPUT"
