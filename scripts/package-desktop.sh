#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/package-desktop.sh --target <triple> --binary <path> --output-dir <dir> [--helper-binary <path>] [--server-binary <path>] [--version <semver>] [--dmg] [--skip-codesign]

Packages RushDino Desktop. Linux may include the server beside the app via
--server-binary. macOS and Windows packages contain only the desktop client.

With --dmg, a macOS target also gets a drag-to-Applications disk image of the same app
(rushdino-desktop-macos-<arch>.dmg, made by scripts/make-dmg.sh; needs macOS).
EOF
}

die() {
  printf '%s\n' "$*" >&2
  exit 1
}

TARGET=""
BINARY=""
HELPER_BINARY=""
SERVER_BINARY=""
OUTPUT_DIR=""
VERSION=""
SKIP_CODESIGN=0
DMG=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)
      [[ $# -ge 2 ]] || die "Missing value for --target"
      TARGET="$2"
      shift 2
      ;;
    --binary)
      [[ $# -ge 2 ]] || die "Missing value for --binary"
      BINARY="$2"
      shift 2
      ;;
    --helper-binary)
      [[ $# -ge 2 ]] || die "Missing value for --helper-binary"
      HELPER_BINARY="$2"
      shift 2
      ;;
    --server-binary)
      [[ $# -ge 2 ]] || die "Missing value for --server-binary"
      SERVER_BINARY="$2"
      shift 2
      ;;
    --output-dir)
      [[ $# -ge 2 ]] || die "Missing value for --output-dir"
      OUTPUT_DIR="$2"
      shift 2
      ;;
    --version)
      [[ $# -ge 2 ]] || die "Missing value for --version"
      VERSION="$2"
      shift 2
      ;;
    --skip-codesign)
      SKIP_CODESIGN=1
      shift
      ;;
    --dmg)
      DMG=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      die "Unknown argument: $1"
      ;;
  esac
done

[[ -n "$TARGET" ]] || die "--target is required"
[[ -n "$BINARY" ]] || die "--binary is required"
[[ -n "$OUTPUT_DIR" ]] || die "--output-dir is required"
[[ -f "$BINARY" ]] || die "Binary not found: $BINARY"
if [[ -n "$SERVER_BINARY" ]]; then
  [[ -f "$SERVER_BINARY" ]] || die "Server binary not found: $SERVER_BINARY"
  [[ "$TARGET" != *windows* && "$TARGET" != *apple-darwin ]] || die "--server-binary is not supported for $TARGET"
fi
if [[ "$DMG" -eq 1 ]]; then
  [[ "$TARGET" == *apple-darwin ]] || die "--dmg is only for macOS targets, not $TARGET"
fi

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_CARGO_TOML="$ROOT_DIR/crates/desktop/Cargo.toml"
ASSETS_DIR="$ROOT_DIR/crates/desktop/assets/macos"

if [[ -z "$VERSION" ]]; then
  VERSION="$(
    python3 - "$DESKTOP_CARGO_TOML" <<'PY'
import re, sys
from pathlib import Path
text = Path(sys.argv[1]).read_text(encoding="utf-8")
m = re.search(r'(?ms)^\[package\]\s.*?^version\s*=\s*"([^"]+)"', text)
if not m:
    raise SystemExit("Could not read version from crates/desktop/Cargo.toml")
print(m.group(1))
PY
  )"
fi

[[ -n "$VERSION" ]] || die "Could not determine desktop version"

mkdir -p "$OUTPUT_DIR"
OUT_DIR="$(cd "$OUTPUT_DIR" && pwd)"

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

case "$TARGET" in
  aarch64-apple-darwin)
    ARTIFACT="rushdino-desktop-macos-aarch64.zip"
    FRIENDLY="RushDino-Mac-Apple-Silicon.zip"
    ;;
  x86_64-apple-darwin)
    ARTIFACT="rushdino-desktop-macos-x86_64.zip"
    FRIENDLY="RushDino-Mac-Intel.zip"
    ;;
  x86_64-unknown-linux-gnu)
    ARTIFACT="rushdino-desktop-linux-x86_64.tar.gz"
    FRIENDLY="RushDino-Linux-x64.tar.gz"
    ;;
  x86_64-pc-windows-msvc)
    ARTIFACT="rushdino-desktop-windows-x86_64.exe"
    FRIENDLY="RushDino-Windows-x64.exe"
    ;;
  *)
    die "Unsupported desktop target: $TARGET"
    ;;
esac

case "$TARGET" in
  aarch64-apple-darwin|x86_64-apple-darwin)
    APP_BUNDLE="$TMP_DIR/RushDino.app"
    APP_CONTENTS="$APP_BUNDLE/Contents"
    APP_MACOS="$APP_CONTENTS/MacOS"
    APP_RESOURCES="$APP_CONTENTS/Resources"
    APP_BINARY="$APP_MACOS/RushDino"

    [[ -f "$ASSETS_DIR/Info.plist" ]] || die "Missing $ASSETS_DIR/Info.plist"
    [[ -f "$ASSETS_DIR/AppIcon.icns" ]] || die "Missing $ASSETS_DIR/AppIcon.icns"
    [[ -f "$ASSETS_DIR/RushDino.entitlements" ]] || die "Missing $ASSETS_DIR/RushDino.entitlements"

    mkdir -p "$APP_MACOS" "$APP_RESOURCES" "$APP_CONTENTS/Frameworks"
    cp "$BINARY" "$APP_BINARY"
    chmod +x "$APP_BINARY"
    cp "$ASSETS_DIR/AppIcon.icns" "$APP_RESOURCES/AppIcon.icns"
    cp "$ASSETS_DIR/Info.plist" "$APP_CONTENTS/Info.plist"

    python3 - "$APP_CONTENTS/Info.plist" "$VERSION" <<'PY'
import plistlib, sys
from pathlib import Path
plist_path = Path(sys.argv[1])
version = sys.argv[2]
with plist_path.open("rb") as fh:
    data = plistlib.load(fh)
data["CFBundleShortVersionString"] = version
with plist_path.open("wb") as fh:
    plistlib.dump(data, fh, sort_keys=False)
PY

    if [[ -z "$HELPER_BINARY" ]]; then
      CANDIDATE="$(dirname "$BINARY")/rushdino-cef-helper"
      if [[ -f "$CANDIDATE" ]]; then
        HELPER_BINARY="$CANDIDATE"
      fi
    fi
    [[ -n "$HELPER_BINARY" && -f "$HELPER_BINARY" ]] || die "Missing CEF helper binary (pass --helper-binary or build rushdino-cef-helper next to RushDino)"
    CEF_DIR="${CEF_PATH:-$("$HELPER_BINARY" --print-cef-dir)}"
    CEF_FRAMEWORK_SRC="$CEF_DIR/Chromium Embedded Framework.framework"
    CEF_FRAMEWORK_DST="$APP_CONTENTS/Frameworks/Chromium Embedded Framework.framework"
    [[ -d "$CEF_FRAMEWORK_SRC" ]] || die "Missing CEF framework at $CEF_FRAMEWORK_SRC"
    if command -v ditto >/dev/null 2>&1; then
      ditto "$CEF_FRAMEWORK_SRC" "$CEF_FRAMEWORK_DST"
    else
      cp -a "$CEF_FRAMEWORK_SRC" "$CEF_FRAMEWORK_DST"
    fi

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
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>1</string>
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

    if [[ "$SKIP_CODESIGN" -eq 0 ]]; then
      command -v codesign >/dev/null 2>&1 || die "codesign is required unless --skip-codesign is passed"
      while IFS= read -r -d '' lib; do
        codesign --force --sign - "$lib" >/dev/null
      done < <(find "$CEF_FRAMEWORK_DST" -type f -name '*.dylib' -print0)
      codesign --force --sign - "$CEF_FRAMEWORK_DST" >/dev/null
      for helper_app in "$APP_CONTENTS/Frameworks/RushDino Helper"*.app; do
        codesign --force --sign - "$helper_app" >/dev/null
      done
      codesign --force --sign - --entitlements "$ASSETS_DIR/RushDino.entitlements" "$APP_BINARY" >/dev/null
      codesign --force --sign - --entitlements "$ASSETS_DIR/RushDino.entitlements" "$APP_BUNDLE" >/dev/null
    fi

    rm -f "$OUT_DIR/$ARTIFACT"
    if command -v ditto >/dev/null 2>&1; then
      ditto -c -k --sequesterRsrc --keepParent "$APP_BUNDLE" "$OUT_DIR/$ARTIFACT"
    else
      python3 - "$TMP_DIR" "$OUT_DIR/$ARTIFACT" <<'PY'
import os, stat, sys, zipfile
from pathlib import Path

root_dir = Path(sys.argv[1])
zip_path = Path(sys.argv[2])
app_dir = root_dir / "RushDino.app"

with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
    for path in sorted(app_dir.rglob("*")):
        rel = path.relative_to(root_dir).as_posix()
        info = zipfile.ZipInfo(rel + ("/" if path.is_dir() else ""))
        st = path.stat()
        mode = stat.S_IMODE(st.st_mode)
        if path.is_dir():
            info.external_attr = (stat.S_IFDIR | mode) << 16
            zf.writestr(info, b"")
        else:
            info.external_attr = (stat.S_IFREG | mode) << 16
            zf.writestr(info, path.read_bytes())
PY
    fi

    if [[ "$DMG" -eq 1 ]]; then
      "$ROOT_DIR/scripts/make-dmg.sh" --app "$APP_BUNDLE" --output "$OUT_DIR/${ARTIFACT%.zip}.dmg"
    fi
    ;;

  x86_64-unknown-linux-gnu)
    STAGE_BIN="$TMP_DIR/RushDino"
    cp "$BINARY" "$STAGE_BIN"
    chmod +x "$STAGE_BIN"
    STAGED=(RushDino)
    if [[ -n "$SERVER_BINARY" ]]; then
      cp "$SERVER_BINARY" "$TMP_DIR/rushdino"
      chmod +x "$TMP_DIR/rushdino"
      STAGED+=(rushdino)
    fi
    # Keep macOS extended attributes out of Linux archives built on a Mac.
    COPYFILE_DISABLE=1 tar -czf "$OUT_DIR/$ARTIFACT" -C "$TMP_DIR" "${STAGED[@]}"
    ;;

  x86_64-pc-windows-msvc)
    cp "$BINARY" "$OUT_DIR/$ARTIFACT"
    ;;
esac

# Existing clients use the compatibility filename; aliases carry identical bytes.
cp "$OUT_DIR/$ARTIFACT" "$OUT_DIR/$FRIENDLY"
if [[ "$DMG" -eq 1 ]]; then
  cp "$OUT_DIR/${ARTIFACT%.zip}.dmg" "$OUT_DIR/${FRIENDLY%.zip}.dmg"
fi
python3 - "$OUT_DIR" "$ARTIFACT" "$FRIENDLY" "$DMG" <<'PY'
import hashlib, sys
from pathlib import Path
out, artifact, friendly, dmg = sys.argv[1:]
names = [artifact, friendly]
if dmg == "1":
    names += [artifact.removesuffix('.zip') + '.dmg', friendly.removesuffix('.zip') + '.dmg']
for name in names:
    path = Path(out) / name
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    path.with_name(name + '.sha256').write_text(f'{digest}  {name}\n', encoding='ascii')
PY
