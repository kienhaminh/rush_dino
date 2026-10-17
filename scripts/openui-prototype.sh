#!/usr/bin/env bash
# Standalone spike. Build once; web and WKWebView consume identical local assets.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODE="${1:-web}"
cd "$ROOT/web"
OPENUI_TELEMETRY_DISABLED=1 bun install --frozen-lockfile
bun run scripts/build-openui.mjs
if [[ "$MODE" == "web" ]]; then exec bun run scripts/serve-openui.mjs; fi
if [[ "$MODE" != "macos" && "$MODE" != "smoke" && "$MODE" != "build" ]]; then
  echo "usage: $0 [web|macos|smoke|build] [artifact-directory]" >&2; exit 2
fi
APP="$ROOT/dist/RushDinoOpenUI.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/OpenUI"
swiftc -swift-version 5 -parse-as-library -O -framework AppKit -framework WebKit \
  "$ROOT/macos/prototypes/OpenUIPrototype.swift" -o "$APP/Contents/MacOS/RushDinoOpenUI"
cp "$ROOT/web/dist-openui/"* "$APP/Contents/Resources/OpenUI/"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>ai.rushdino.openui-prototype</string><key>CFBundleExecutable</key><string>RushDinoOpenUI</string><key>CFBundleName</key><string>RushDino OpenUI Prototype</string><key>CFBundlePackageType</key><string>APPL</string><key>LSMinimumSystemVersion</key><string>26.0</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
codesign --force --sign - "$APP" >/dev/null
if [[ "$MODE" == "smoke" ]]; then
  EVIDENCE="${2:-/tmp/rushdino-openui-native}"
  mkdir -p "$EVIDENCE"
  EVIDENCE="$(cd "$EVIDENCE" && pwd)"
  rm -f "$EVIDENCE/results.json" "$EVIDENCE/native-dashboard.png" "$EVIDENCE/native-dark.png"
  cp "$ROOT/web/dist-openui/manifest.json" "$EVIDENCE/bundle-manifest.json"
  open -n "$APP" --args --smoke "$EVIDENCE/results.json"
  python3 - "$EVIDENCE/results.json" <<'PY'
import json, sys, time
from pathlib import Path
path = Path(sys.argv[1])
deadline = time.monotonic() + 120
while time.monotonic() < deadline:
    if path.exists():
        try:
            result = json.loads(path.read_text())
        except json.JSONDecodeError:
            time.sleep(.1)
            continue
        print(f"Native smoke: {'PASS' if result.get('passed') else 'FAIL'}; evidence: {path}")
        if result.get('error'): print(result['error'])
        raise SystemExit(0 if result.get('passed') else 1)
    time.sleep(.5)
raise SystemExit(f"Native smoke did not finish within 120 seconds: {path}")
PY
elif [[ "$MODE" == "macos" ]]; then open -n "$APP"; fi
