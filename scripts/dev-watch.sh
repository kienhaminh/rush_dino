#!/usr/bin/env bash
# The default launcher owns Vite/HMR and watches only backend build inputs.
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ "${1:-}" == "--macos" ]]; then
  shift
  exec "$ROOT_DIR/scripts/dev-watch-macos.sh" "$@"
fi
if [[ $# -gt 0 ]]; then
  echo "usage: $0 [--macos]" >&2
  exit 2
fi
exec "$ROOT_DIR/scripts/build-and-run.sh"
