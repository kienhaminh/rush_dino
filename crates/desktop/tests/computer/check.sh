#!/bin/bash
# Run on macOS 14+. No screen recording, user input, model or network required.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -f "$work/frames" "$work/batch" "$work/controls" && rmdir "$work"' EXIT
for suite in frames batch controls; do
    clang -I../../native/computer -O2 -mmacosx-version-min=14 -fobjc-arc -fblocks -Wall -Wextra -Werror \
        "$suite.m" -framework Carbon -framework AppKit -framework CoreMedia -framework CoreVideo \
        -framework ApplicationServices -framework ImageIO -framework VideoToolbox -framework ScreenCaptureKit -o "$work/$suite"
    "$work/$suite"
done
