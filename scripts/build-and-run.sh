#!/usr/bin/env bash
# Run Vite/HMR with a Rust-only rebuild watcher; build explicitly for production.
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ "${1:-}" == "--macos" ]]; then
  shift
  exec "$ROOT_DIR/scripts/build-macos.sh" "$@"
fi
MODE="${1:-run}"
case "$MODE" in
  run|build|--build) ;;
  fast|--fast|release|smoke|--smoke|openui-smoke|studio-smoke|debug|--debug|logs|--logs|verify|--verify)
    exec "$ROOT_DIR/scripts/build-macos.sh" "$@" ;;
  -h|--help)
    echo "usage: $0 [run|build] | --macos [native mode]"
    exit 0 ;;
  *)
    echo "usage: $0 [run|build] | --macos [native mode]" >&2
    exit 2 ;;
esac
if [[ $# -gt 1 ]]; then
  echo "Unexpected arguments: ${*:2}" >&2
  exit 2
fi
cd "$ROOT_DIR"
if [[ "$MODE" != "run" ]]; then
  (cd web && bun run build)
  exec "$ROOT_DIR/scripts/dev-build.sh"
fi
exec python3 -u "$ROOT_DIR/scripts/dev-run.py"
