#!/usr/bin/env bash
# Debug-build the workspace, then ad-hoc re-sign the supervisor so macOS lets it run.
#
#   scripts/dev-build.sh
#
# Uses the configured sccache wrapper and rebuilds with RUSTC_WRAPPER="" when sccache
# is missing or fails. Set RUSTC_WRAPPER yourself to choose the wrapper explicitly.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

if [[ -z "${RUSTC_WRAPPER+set}" ]] && ! command -v sccache >/dev/null; then
  export RUSTC_WRAPPER=""
fi

if [[ -n "${RUSTC_WRAPPER+set}" ]]; then
  cargo build --workspace
else
  log="$(mktemp)"
  trap 'rm -f "$log"' EXIT
  if ! { cargo build --workspace 2>&1 1>&3 | tee "$log" >&2; } 3>&1; then
    grep -q '^sccache: error' "$log" || exit 1
    echo "sccache failed; rebuilding without it" >&2
    RUSTC_WRAPPER="" cargo build --workspace
  fi
fi

if [[ "$(uname -s)" == Darwin ]]; then
  codesign --force --sign - target/debug/rushdino-supervisor
fi
