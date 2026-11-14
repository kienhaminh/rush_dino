#!/usr/bin/env bash
# Xcode "Bundle rushdino-server" build phase (macos/RushDino.xcodeproj):
# build the Rust backend and copy it into the
# app's Resources, where BackendProcess looks for it. Xcode
# signs the outer app afterwards.
set -euo pipefail

# Xcode runs build phases with a minimal PATH.
export PATH="$HOME/.bun/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export RUSTC_WRAPPER=""

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if [[ "${CONFIGURATION:-Debug}" == "Release" ]]; then
  cargo build --release -p rushdino-server
  PROFILE_DIR="release"
else
  cargo build -p rushdino-server
  PROFILE_DIR="debug"
fi

RUST_TARGET_DIR="$(
  cargo metadata --no-deps --format-version 1 \
    | /usr/bin/plutil -extract target_directory raw -o - -
)"
RESOURCES="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH"
mkdir -p "$RESOURCES"

SIGN_ARGS=(--force --sign "${EXPANDED_CODE_SIGN_IDENTITY:--}")
if [[ "${ENABLE_HARDENED_RUNTIME:-NO}" == "YES" ]]; then
  SIGN_ARGS+=(--options runtime)
fi
for BINARY in rushdino-server; do
  cp "$RUST_TARGET_DIR/$PROFILE_DIR/$BINARY" "$RESOURCES/$BINARY"
  chmod +x "$RESOURCES/$BINARY"
  codesign "${SIGN_ARGS[@]}" "$RESOURCES/$BINARY"
done
