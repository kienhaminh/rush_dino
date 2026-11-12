#!/usr/bin/env bash
# Debug-build the workspace, then ad-hoc re-sign the supervisor so macOS lets it run.
#
#   scripts/dev-build.sh
#
# Uses the configured sccache wrapper and rebuilds with RUSTC_WRAPPER="" when sccache
# is missing or fails. Set RUSTC_WRAPPER yourself to choose the wrapper explicitly.
# After a successful build it removes stale target/debug/deps artifacts (see prune-target.sh).
set -euo pipefail

PRUNE="$(cd "$(dirname "$0")" && pwd)/prune-target.sh"
if [[ "${RUSHDINO_ARTIFACT_LEASE:-}" != "$PPID" ]]; then
  exec "$PRUNE" run /bin/bash "$(cd "$(dirname "$0")" && pwd)/dev-build.sh"
fi
# The coordinator owns the lease; build tools inherit neither it nor this marker.
unset RUSHDINO_ARTIFACT_LEASE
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
    export RUSTC_WRAPPER=""
    cargo build --workspace
  fi
fi

if [[ "$(uname -s)" == Darwin ]]; then
  codesign --force --sign - target/debug/rushdino-supervisor
fi
