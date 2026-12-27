#!/usr/bin/env bash
# Build the Rust workspace, the macOS GPUI desktop app bundle (`dist/RushDino.app`),
# or the macOS `.dmg` installer.
#
#   scripts/build.sh [--app|--release|--open|--dmg]
#
# - (default, no args): debug-build the workspace with sccache fallback and
#   prune stale Cargo artifacts via scripts/prune-target.sh.
# - `--app` / `--release`: build `crates/desktop/` into `dist/RushDino.app` (debug or release).
# - `--open`: build `dist/RushDino.app` and open it.
# - `--dmg`: build a release `RushDino.app` in a temporary stage, sign/notarize if
#   APPLE_SIGNING_IDENTITY and APPLE_NOTARY_PROFILE are set, and package `dist/RushDino-<version>-<arch>.dmg`.
#
# Live development with hot-reload is `scripts/run.sh`.
# Signing for distribution is explicit through `scripts/sign-and-notarize.sh`.
set -euo pipefail
export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-5G}"

usage() {
  echo "usage: $0 [--app|--release|--open|--dmg]" >&2
  exit 2
}
[[ $# -le 1 ]] || usage
MODE="workspace"
if [[ $# -eq 1 ]]; then
  case "$1" in
    --app) MODE="app"; STOP_APP=0 ;;
    --release) MODE="release"; STOP_APP=0 ;;
    --open) MODE="open"; STOP_APP=1 ;;
    --dmg) MODE="dmg" ;;
    -h|--help) echo "usage: $0 [--app|--release|--open|--dmg]"; exit 0 ;;
    *) usage ;;
  esac
fi

if [[ "$MODE" == "workspace" ]]; then
  PRUNE="$(cd "$(dirname "$0")" && pwd)/prune-target.sh"
  if [[ "${RUSHDINO_ARTIFACT_LEASE:-}" != "$PPID" ]]; then
    exec "$PRUNE" run /bin/bash "$(cd "$(dirname "$0")" && pwd)/build.sh"
  fi
  # The coordinator owns the lease; build tools inherit neither it nor this marker.
  unset RUSHDINO_ARTIFACT_LEASE
  cd "$(git rev-parse --show-toplevel)"

  if [[ -z "${RUSTC_WRAPPER+set}" ]] && ! command -v sccache >/dev/null; then
    export RUSTC_WRAPPER=""
  fi

  if [[ -n "${RUSTC_WRAPPER+set}" ]]; then
    cargo build --workspace
  else
    log="$(mktemp)"
    trap 'rm -f "$log"' EXIT
    if ! { cargo build --workspace 2>&1 1>&3 | tee "$log" >&2; } 3>&1; then
      grep -q '^sccache: error' "$log" || exit 1
      echo "sccache failed; rebuilding without it" >&2
      export RUSTC_WRAPPER=""
      cargo build --workspace
    fi
  fi
  exit 0
fi

if [[ "$MODE" == "dmg" ]]; then
  die() {
    printf '%s\n' "$*" >&2
    exit 1
  }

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
  RUSHDINO_DIST_DIR="$STAGE" RUSHDINO_APP_VERSION="$VERSION" "$ROOT_DIR/scripts/build.sh" --release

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
  exit 0
fi

APP_NAME="RushDino"
EXECUTABLE="RushDino"
DESKTOP_BINARY_NAME="RushDino" # crates/desktop [[bin]] name, not the package name
BUILD_CONFIGURATION="${RUSHDINO_BUILD_CONFIGURATION:-debug}"
if [[ "$MODE" == "release" ]]; then
  BUILD_CONFIGURATION="release"
fi

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="$ROOT_DIR/crates/desktop"
BUNDLE_DIR="$DESKTOP_DIR/assets/macos"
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

# Stop or refuse to replace this exact app, including a child still running from a legacy bundle.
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

# Build the desktop app (its own workspace and toolchain).
cd "$DESKTOP_DIR"
DESKTOP_TARGET="$(target_dir "$DESKTOP_DIR/Cargo.toml")"
DESKTOP_BINARY="$DESKTOP_TARGET/$BUILD_CONFIGURATION/$DESKTOP_BINARY_NAME"
HELPER_BINARY="$DESKTOP_TARGET/$BUILD_CONFIGURATION/rushdino-cef-helper"
cargo_build --bin "$DESKTOP_BINARY_NAME" --bin rushdino-cef-helper
cd "$ROOT_DIR"

# Assemble the .app bundle.
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_MACOS" "$APP_RESOURCES" "$APP_CONTENTS/Frameworks"
cp "$DESKTOP_BINARY" "$APP_BINARY"
cp "$BUNDLE_DIR/Info.plist" "$APP_CONTENTS/Info.plist"
cp "$BUNDLE_DIR/AppIcon.icns" "$APP_RESOURCES/AppIcon.icns"

/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $APP_VERSION" "$APP_CONTENTS/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $APP_BUILD_NUMBER" "$APP_CONTENTS/Info.plist"
chmod +x "$APP_BINARY"

# Bundle CEF (Chromium) framework and helper apps for the Built-in Browser.
CEF_DIR="$("$HELPER_BINARY" --print-cef-dir)"
CEF_FRAMEWORK_SRC="$CEF_DIR/Chromium Embedded Framework.framework"
CEF_FRAMEWORK_DST="$APP_CONTENTS/Frameworks/Chromium Embedded Framework.framework"
[[ -d "$CEF_FRAMEWORK_SRC" ]] || { echo "Missing CEF framework at $CEF_FRAMEWORK_SRC" >&2; exit 1; }
cp -a "$CEF_FRAMEWORK_SRC" "$CEF_FRAMEWORK_DST"

bundle_cef_helper() {
  local helper_name="$1"
  local helper_id="$2"
  local helper_app="$APP_CONTENTS/Frameworks/${helper_name}.app"
  mkdir -p "$helper_app/Contents/MacOS"
  cp "$HELPER_BINARY" "$helper_app/Contents/MacOS/$helper_name"
  chmod +x "$helper_app/Contents/MacOS/$helper_name"
  cat > "$helper_app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDisplayName</key><string>${helper_name}</string>
  <key>CFBundleExecutable</key><string>${helper_name}</string>
  <key>CFBundleIdentifier</key><string>${helper_id}</string>
  <key>CFBundleName</key><string>${helper_name}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${APP_VERSION}</string>
  <key>CFBundleVersion</key><string>${APP_BUILD_NUMBER}</string>
  <key>LSUIElement</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
EOF
}

bundle_cef_helper "RushDino Helper" "ai.rushdino.desktop.helper"
bundle_cef_helper "RushDino Helper (GPU)" "ai.rushdino.desktop.helper.gpu"
bundle_cef_helper "RushDino Helper (Renderer)" "ai.rushdino.desktop.helper.renderer"
bundle_cef_helper "RushDino Helper (Plugin)" "ai.rushdino.desktop.helper.plugin"
bundle_cef_helper "RushDino Helper (Alerts)" "ai.rushdino.desktop.helper.alerts"

# Ad-hoc sign inside-out so macOS accepts nested CEF framework and helper bundles.
while IFS= read -r -d '' lib; do
  codesign --force --sign - "$lib" >/dev/null
done < <(find "$CEF_FRAMEWORK_DST" -type f -name '*.dylib' -print0)
codesign --force --sign - "$CEF_FRAMEWORK_DST" >/dev/null
for helper_app in "$APP_CONTENTS/Frameworks/RushDino Helper"*.app; do
  codesign --force --sign - "$helper_app" >/dev/null
done
codesign --force --sign - --entitlements "$BUNDLE_DIR/RushDino.entitlements" "$APP_BINARY" >/dev/null
codesign --force --sign - --entitlements "$BUNDLE_DIR/RushDino.entitlements" "$APP_BUNDLE" >/dev/null

echo "Built $APP_BUNDLE ($BUILD_CONFIGURATION)"
if [[ "$MODE" == "open" ]]; then
  /usr/bin/open -n "$APP_BUNDLE"
fi
