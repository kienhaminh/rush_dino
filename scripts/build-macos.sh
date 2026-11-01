#!/usr/bin/env bash
# Build the native SwiftUI client (macos/), bundle rushdino-server and
# rushdino-supervisor into it, and run.
# `release` builds an optimized dist/RushDino.app and signs + notarizes it when
# APPLE_SIGNING_IDENTITY and APPLE_NOTARY_PROFILE are set.
set -euo pipefail

MODE="${1:-run}"
APP_NAME="RushDino"
EXECUTABLE="RushDino"
# SwiftPM product that becomes the bundle executable.
SWIFT_PRODUCT="RushDinoMac"
BUNDLE_ID="ai.rushdino.desktop"
BUILD_CONFIGURATION="${RUSHDINO_BUILD_CONFIGURATION:-debug}"
if [[ "$MODE" == "release" ]]; then
  BUILD_CONFIGURATION="release"
fi

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MACOS_DIR="$ROOT_DIR/macos"
DIST_DIR="${RUSHDINO_DIST_DIR:-$ROOT_DIR/dist}"
APP_BUNDLE="$DIST_DIR/$APP_NAME.app"
APP_CONTENTS="$APP_BUNDLE/Contents"
APP_MACOS="$APP_CONTENTS/MacOS"
APP_RESOURCES="$APP_CONTENTS/Resources"
APP_BINARY="$APP_MACOS/$EXECUTABLE"
APP_VERSION="${RUSHDINO_APP_VERSION:-$(
  awk -F ' *= *' '/^version = / { gsub(/"/, "", $2); print $2; exit }' "$ROOT_DIR/Cargo.toml"
)}"
APP_BUILD_NUMBER="${RUSHDINO_BUILD_NUMBER:-1}"

# Build the one shared offline renderer before packaging it into the app.
(
  cd "$ROOT_DIR/web"
  bun run scripts/build-panel.mjs
)

if [[ "$MODE" != "smoke" && "$MODE" != "--smoke" && "$MODE" != "openui-smoke" && "$MODE" != "studio-smoke" ]]; then
  python3 - "$BUNDLE_ID" "$EXECUTABLE" <<'PY'
import os
import plistlib
import signal
import subprocess
import sys
import time
from pathlib import Path

bundle_id, executable_name = sys.argv[1:]
processes = []
for line in subprocess.check_output(["ps", "-axo", "pid=,ppid=,uid=,comm="], text=True).splitlines():
    fields = line.split(None, 3)
    if len(fields) == 4 and int(fields[2]) == os.getuid():
        processes.append((int(fields[0]), int(fields[1]), Path(fields[3])))

apps = {}
for pid, _, executable in processes:
    if executable.name != executable_name or executable.parent.name != "MacOS":
        continue
    bundle = executable.parent.parent.parent
    try:
        with (bundle / "Contents" / "Info.plist").open("rb") as source:
            if plistlib.load(source).get("CFBundleIdentifier") == bundle_id:
                apps[pid] = bundle.resolve()
    except (OSError, plistlib.InvalidFileException):
        continue

targets = set(apps)
targets.update(pid for pid, parent, executable in processes
               if parent in apps and executable.resolve() == apps[parent] / "Contents" / "Resources" / "rushdino-server")
for pid in targets:
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        pass

deadline = time.monotonic() + 10
while targets:
    for pid in tuple(targets):
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            targets.remove(pid)
    if targets and time.monotonic() >= deadline:
        raise SystemExit("RushDino is still stopping; retry once it has closed.")
    if targets:
        time.sleep(0.1)
PY
fi

# 1. Rust backend.
cd "$ROOT_DIR"
RUST_TARGET_DIR="$(
  cargo metadata --no-deps --format-version 1 \
    | /usr/bin/plutil -extract target_directory raw -o - -
)"
SERVER_BINARY="$RUST_TARGET_DIR/$BUILD_CONFIGURATION/rushdino-server"

if [[ "${RUSHDINO_SKIP_RUST:-0}" != "1" && "$MODE" != "fast" && "$MODE" != "--fast" ]]; then
  if [[ "$BUILD_CONFIGURATION" == "release" ]]; then
    cargo build --release -p rushdino-server -p rushdino-supervisor
  else
    cargo build -p rushdino-server -p rushdino-supervisor
  fi
fi

# 2. Swift client.
cd "$MACOS_DIR"
SWIFT_BUILD_FLAGS=(--package-path "$MACOS_DIR")
if [[ -n "${RUSHDINO_SWIFT_SCRATCH_PATH:-}" ]]; then
  SWIFT_BUILD_FLAGS+=(--scratch-path "$RUSHDINO_SWIFT_SCRATCH_PATH")
fi
swift build "${SWIFT_BUILD_FLAGS[@]}" -c "$BUILD_CONFIGURATION" --product "$SWIFT_PRODUCT"
SWIFT_BIN_DIR="$(swift build "${SWIFT_BUILD_FLAGS[@]}" -c "$BUILD_CONFIGURATION" --show-bin-path)"

# 3. Assemble the .app bundle.
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_MACOS" "$APP_RESOURCES"
cp "$SWIFT_BIN_DIR/$SWIFT_PRODUCT" "$APP_BINARY"
APP_FRAMEWORKS="$APP_CONTENTS/Frameworks"
mkdir -p "$APP_FRAMEWORKS"
cp -R "$SWIFT_BIN_DIR/Lottie.framework" "$APP_FRAMEWORKS/"
install_name_tool -add_rpath "@executable_path/../Frameworks" "$APP_BINARY"
cp "$SERVER_BINARY" "$APP_RESOURCES/rushdino-server"
cp "$(dirname "$SERVER_BINARY")/rushdino-supervisor" "$APP_RESOURCES/rushdino-supervisor"
mkdir -p "$APP_RESOURCES/OpenUI"
cp -R "$ROOT_DIR/web/dist-panel/." "$APP_RESOURCES/OpenUI/"
cp "$MACOS_DIR/Resources/Info.plist" "$APP_CONTENTS/Info.plist"

APP_ICON_PNG="$MACOS_DIR/Resources/Assets.xcassets/AppIcon.appiconset/AppIcon.png"
CACHED_ICNS="$DIST_DIR/.AppIcon.icns"
if [[ ! -f "$CACHED_ICNS" || "$APP_ICON_PNG" -nt "$CACHED_ICNS" ]]; then
  ICONSET="$(mktemp -d)/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$APP_ICON_PNG" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) "$APP_ICON_PNG" \
      --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$CACHED_ICNS"
  rm -rf "$ICONSET"
fi
cp "$CACHED_ICNS" "$APP_RESOURCES/AppIcon.icns"

/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $APP_VERSION" "$APP_CONTENTS/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $APP_BUILD_NUMBER" "$APP_CONTENTS/Info.plist"
chmod +x "$APP_BINARY" "$APP_RESOURCES/rushdino-server" "$APP_RESOURCES/rushdino-supervisor"
codesign --force --sign - "$APP_RESOURCES/rushdino-server" >/dev/null
codesign --force --sign - "$APP_RESOURCES/rushdino-supervisor" >/dev/null
codesign --force --sign - "$APP_FRAMEWORKS/Lottie.framework" >/dev/null
codesign --force --sign - --entitlements "$MACOS_DIR/Resources/RushDino.entitlements" "$APP_BINARY" >/dev/null
codesign --force --sign - --entitlements "$MACOS_DIR/Resources/RushDino.entitlements" "$APP_BUNDLE" >/dev/null

open_app() {
  /usr/bin/open -n "$APP_BUNDLE"
}

case "$MODE" in
  --build|build)
    ;;
  release)
    if [[ -n "${APPLE_SIGNING_IDENTITY:-}" && -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
      "$ROOT_DIR/scripts/sign-and-notarize.sh"
    else
      echo "ℹ APPLE_SIGNING_IDENTITY / APPLE_NOTARY_PROFILE not set — using ad-hoc signature"
    fi
    ;;
  fast|--fast|run)
    open_app
    ;;
  --smoke|smoke)
    # Headless: boot the bundled server in a throwaway home, sign a request, open the socket.
    RUSHDINO_HOME="$(mktemp -d)" RUSHDINO_SMOKE_ARTIFACT="$DIST_DIR/smoke-autonomy.json" \
      RUSHDINO_LAUNCH_ARTIFACT="$DIST_DIR/smoke-launch.json" "$APP_BINARY" --smoke
    ;;
  openui-smoke)
    # Interactive WebKit check with a mocked, HMAC-verified panel API.
    RUSHDINO_OPENUI_SMOKE_ARTIFACT="${RUSHDINO_OPENUI_SMOKE_ARTIFACT:-$DIST_DIR/openui-integration/native/results.json}" \
      "$APP_BINARY" --smoke --openui-smoke
    ;;
  studio-smoke)
    # Interactive WebKit check: a sample Studio served by the bundled server in a throwaway home.
    RUSHDINO_HOME="$(mktemp -d)" \
      RUSHDINO_STUDIO_SMOKE_ARTIFACT="${RUSHDINO_STUDIO_SMOKE_ARTIFACT:-$DIST_DIR/studio-smoke/results.json}" \
      "$APP_BINARY" --smoke
    ;;
  --debug|debug)
    lldb -- "$APP_BINARY"
    ;;
  --logs|logs)
    open_app
    /usr/bin/log stream --info --style compact --predicate "process == \"$EXECUTABLE\""
    ;;
  --verify|verify)
    open_app
    sleep 2
    pgrep -x "$EXECUTABLE" >/dev/null
    ;;
  *)
    echo "usage: $0 [build|fast|release|run|smoke|openui-smoke|studio-smoke|--debug|--logs|--verify]" >&2
    exit 2
    ;;
esac
