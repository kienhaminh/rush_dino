#!/usr/bin/env bash
# Live-dev watcher for the server and the GPUI desktop app (`--desktop` is accepted for older habits).
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ "${1:-}" == "--desktop" ]]; then
  shift
fi
exec "$ROOT_DIR/scripts/dev-server-desktop.sh" "$@"
