#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
native=native/computer
clang -O2 -mmacosx-version-min=14 -fobjc-arc -fblocks -Wall -Wextra -Werror \
    -I"$native" tests/computer/realtime/keys.m "$native"/*.m \
    -framework AppKit -framework CoreMedia -framework CoreVideo -framework ScreenCaptureKit \
    -framework VideoToolbox -framework Carbon -framework ApplicationServices -o "$work/keys"
cargo run -p rushdino-realtime --example calculator -- "$work/keys"
