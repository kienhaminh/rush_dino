#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXPORT_DIR="${1:-$ROOT_DIR/docs/brand/assets}"
BUILD_DIR="$(mktemp -d)"
trap 'rm -rf "$BUILD_DIR"' EXIT

node "$ROOT_DIR/scripts/trace-menu-bar-icon.mjs"
swiftc "$ROOT_DIR/macos/Sources/RushDinoMac/MenuBarIcon.swift" \
  "$ROOT_DIR/macos/Sources/RushDinoMac/MenuBarIconContours.swift" \
  "$ROOT_DIR/scripts/menu-bar-icon/main.swift" -o "$BUILD_DIR/export-menu-bar-icon"
"$BUILD_DIR/export-menu-bar-icon" "$EXPORT_DIR" "${2:-}"
