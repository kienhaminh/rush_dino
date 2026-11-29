#!/usr/bin/env bash
# Unified live-dev watcher: Web (default), GPUI Desktop (`--desktop`), or macOS (`--macos`).
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
case "${1:-}" in
  --desktop)
    shift
    exec "$ROOT_DIR/scripts/dev-server-desktop.sh" "$@"
    ;;
  --macos)
    shift
    exec "$ROOT_DIR/scripts/dev-watch-macos.sh" "$@"
    ;;
esac
if [[ $# -gt 0 ]]; then
  echo "usage: $0 [--desktop | --macos]" >&2
  exit 2
fi
exec "$ROOT_DIR/scripts/build-and-run.sh"
