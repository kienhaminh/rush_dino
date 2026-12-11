#!/usr/bin/env bash
# Build the GPUI desktop app (crates/desktop/), bundle the rushdino server into
# dist/RushDino.app, and (in `run` mode) open it.
# `release` builds an optimized, ad-hoc signed local app; signing for distribution
# is explicit through scripts/sign-and-notarize.sh. Live development with reloads is
# scripts/dev-server-desktop.sh.
set -euo pipefail

usage() {
  echo "usage: $0 [run|build|release]" >&2
  exit 2
}
[[ $# -le 1 ]] || usage
MODE="${1-run}"
case "$MODE" in
  build|release) STOP_APP=0 ;;
  run) STOP_APP=1 ;;
  -h|--help) echo "usage: $0 [run|build|release]"; exit 0 ;;
  *) usage ;;
esac

APP_NAME="RushDino"
EXECUTABLE="RushDino"
DESKTOP_BINARY_NAME="RushDino" # crates/desktop [[bin]] name, not the package name
BUILD_CONFIGURATION="${RUSHDINO_BUILD_CONFIGURATION:-debug}"
if [[ "$MODE" == "release" ]]; then
  BUILD_CONFIGURATION="release"
fi

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="$ROOT_DIR/crates/desktop"
BUNDLE_DIR="$DESKTOP_DIR/bundle"
DIST_DIR="${RUSHDINO_DIST_DIR:-$ROOT_DIR/dist}"
[[ "$DIST_DIR" == /* ]] || DIST_DIR="$ROOT_DIR/$DIST_DIR"
APP_BUNDLE="$DIST_DIR/$APP_NAME.app"
APP_CONTENTS="$APP_BUNDLE/Contents"
APP_MACOS="$APP_CONTENTS/MacOS"
APP_RESOURCES="$APP_CONTENTS/Resources"
APP_BINARY="$APP_MACOS/$EXECUTABLE"
APP_VERSION="${RUSHDINO_APP_VERSION:-$(
  awk -F ' *= *' '/^version = / { gsub(/"/, "", $2); print $2; exit }' "$ROOT_DIR/Cargo.toml"
)}"
APP_BUILD_NUMBER="${RUSHDINO_BUILD_NUMBER:-1}"

# Stop (run) or refuse to replace (build/release) this exact bundle and its bundled server only.
python3 - "$APP_BUNDLE" "$EXECUTABLE" "$STOP_APP" <<'PY'
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

bundle_path, executable_name, stop_app = sys.argv[1:]
target_bundle = Path(bundle_path).resolve()
target_executable = target_bundle / "Contents" / "MacOS" / executable_name
processes = []
for line in subprocess.check_output(["ps", "-axo", "pid=,ppid=,uid=,comm="], text=True).splitlines():
    fields = line.split(None, 3)
    if len(fields) == 4 and int(fields[2]) == os.getuid():
        processes.append((int(fields[0]), int(fields[1]), Path(fields[3])))

apps = {}
for pid, _, executable in processes:
    if executable.resolve() == target_executable:
        apps[pid] = target_bundle

if apps and stop_app != "1":
    raise SystemExit(f"RushDino is running from {target_bundle}; close it before replacing this bundle.")

targets = set(apps)
targets.update(pid for pid, parent, executable in processes
               if parent in apps and executable.resolve() == apps[parent] / "Contents" / "Resources" / "rushdino")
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

target_dir() {
  cargo metadata --no-deps --format-version 1 --manifest-path "$1" \
    | /usr/bin/plutil -extract target_directory raw -o - -
}

cargo_build() {
  if [[ "$BUILD_CONFIGURATION" == "release" ]]; then
    cargo build --release "$@"
  else
    cargo build "$@"
  fi
}

# 1. Rust server.
cd "$ROOT_DIR"
SERVER_TARGET="$(target_dir "$ROOT_DIR/Cargo.toml")"
SERVER_BINARY="$SERVER_TARGET/$BUILD_CONFIGURATION/rushdino"
cargo_build -p rushdino-cli

# 2. Desktop app (its own workspace and toolchain; Cargo runs from inside it).
cd "$DESKTOP_DIR"
DESKTOP_TARGET="$(target_dir "$DESKTOP_DIR/Cargo.toml")"
# A shared Cargo target puts `rushdino` and `RushDino` at the same path on a typical Mac.
if [[ "$DESKTOP_TARGET" == "$SERVER_TARGET" || "$DESKTOP_TARGET" -ef "$SERVER_TARGET" ]]; then
  DESKTOP_TARGET="$SERVER_TARGET/rushdino-desktop"
  export CARGO_TARGET_DIR="$DESKTOP_TARGET"
fi
DESKTOP_BINARY="$DESKTOP_TARGET/$BUILD_CONFIGURATION/$DESKTOP_BINARY_NAME"
cargo_build
cd "$ROOT_DIR"

# 3. Assemble the .app bundle.
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_MACOS" "$APP_RESOURCES"
cp "$DESKTOP_BINARY" "$APP_BINARY"
cp "$SERVER_BINARY" "$APP_RESOURCES/rushdino"
cp "$BUNDLE_DIR/Info.plist" "$APP_CONTENTS/Info.plist"

APP_ICON_PNG="$BUNDLE_DIR/AppIcon.png"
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
chmod +x "$APP_BINARY" "$APP_RESOURCES/rushdino"
codesign --force --sign - "$APP_RESOURCES/rushdino" >/dev/null
codesign --force --sign - --entitlements "$BUNDLE_DIR/RushDino.entitlements" "$APP_BINARY" >/dev/null
codesign --force --sign - --entitlements "$BUNDLE_DIR/RushDino.entitlements" "$APP_BUNDLE" >/dev/null

echo "Built $APP_BUNDLE ($BUILD_CONFIGURATION)"
if [[ "$MODE" == "run" ]]; then
  /usr/bin/open -n "$APP_BUNDLE"
fi
