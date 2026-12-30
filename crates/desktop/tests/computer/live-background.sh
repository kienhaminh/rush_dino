#!/bin/bash
# Opt-in macOS test. The fixture only exposes one button, under its own PID.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/RDProbe.app"
mkdir -p "$app/Contents/MacOS"
cat > "$app/Contents/Info.plist" <<'PLIST'
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>RDProbe</string>
<key>CFBundleIdentifier</key><string>test.RushDino.RDProbe</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
native=../../native/computer
clang -O2 -mmacosx-version-min=14 -fobjc-arc -fblocks -Wall -Wextra -Werror \
    -I"$native" background.m "$native"/*.m -framework AppKit -framework Carbon \
    -framework ApplicationServices -framework CoreMedia -framework CoreVideo \
    -framework VideoToolbox -framework ScreenCaptureKit -o "$work/check"
cp "$work/check" "$app/Contents/MacOS/RDProbe"
"$work/check" "$app"
