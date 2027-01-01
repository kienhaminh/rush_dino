#!/usr/bin/env bash
# Lightweight Cargo target cleaner: removes workspace crate artifacts while keeping
# third-party dependency builds warm (or sweeps old artifacts via `cargo-sweep`).
#
#   scripts/prune-target.sh            remove workspace crate artifacts (keeps third-party deps)
#   scripts/prune-target.sh stale [N]  sweep artifacts untouched for N days (default 3; uses cargo-sweep)
#   scripts/prune-target.sh --all      full `cargo clean` in root and crates/desktop
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$ROOT"

clean_workspace_crates() {
  local dir="$1"
  [[ -d "$dir/target" ]] || return 0
  local before after pkgs
  before="$(du -sh "$dir/target" | cut -f1)"
  pkgs="$(cd "$dir" && cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; print(" ".join(p["name"] for p in json.load(sys.stdin)["packages"]))')"
  for pkg in $pkgs; do
    (cd "$dir" && cargo clean -p "$pkg" 2>/dev/null || true)
  done
  after="$(du -sh "$dir/target" | cut -f1)"
  echo "prune-target: $dir/target $before -> $after"
}

case "${1:-}" in
  "")
    clean_workspace_crates "$ROOT"
    clean_workspace_crates "$ROOT/crates/desktop"
    ;;
  stale)
    days="${2:-3}"
    if ! command -v cargo-sweep >/dev/null 2>&1; then
      echo "prune-target: install cargo-sweep (`cargo install cargo-sweep`) or run without args to clean workspace crates." >&2
      exit 1
    fi
    cargo sweep --time "$days"
    (cd "$ROOT/crates/desktop" && cargo sweep --time "$days")
    ;;
  --all)
    cargo clean
    (cd "$ROOT/crates/desktop" && cargo clean)
    ;;
  -h | --help)
    sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'
    ;;
  *)
    echo "usage: $0 [stale [days] | --all]" >&2
    exit 2
    ;;
esac
