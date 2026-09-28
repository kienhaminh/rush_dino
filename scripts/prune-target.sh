#!/usr/bin/env bash
# Remove every build of the workspace crates from target/; third-party artifacts stay.
#
#   scripts/prune-target.sh              prune this checkout's target/ now
#   scripts/prune-target.sh install      prune after each merge, checkout or rebase that changes Cargo.lock
#   scripts/prune-target.sh hook <name>  entry point for the installed git hooks
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
cd "$ROOT"

NULL_SHA=0000000000000000000000000000000000000000
HOOKS=(post-checkout post-merge post-rewrite)

lock_changed() {
  local status=0
  git diff --quiet "$1" "$2" -- Cargo.lock 2>/dev/null || status=$?
  [[ "$status" == 1 ]]
}

build_running() {
  local lock="$1/.cargo-lock"
  [[ -e "$lock" ]] || return 1
  ! perl -MFcntl=:flock -e 'open(my $f, "<", $ARGV[0]) or exit 0; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)' "$lock"
}

prune() {
  [[ -d target ]] || return 0
  local packages=() name
  while IFS= read -r name; do
    packages+=(-p "$name")
  done < <(RUSTC_WRAPPER="" cargo metadata --frozen --no-deps --format-version 1 |
    python3 -c 'import json, sys; print("\n".join(p["name"] for p in json.load(sys.stdin)["packages"]))')
  if ((${#packages[@]} == 0)); then
    echo "prune-target: cargo metadata failed; Cargo.lock may need a build first" >&2
    return 1
  fi

  local before profile dir
  before="$(du -sh target | cut -f1)"
  for profile in dev release; do
    dir=target/debug
    [[ "$profile" == release ]] && dir=target/release
    [[ -d "$dir" ]] || continue
    if build_running "$dir"; then
      echo "prune-target: a build is using $dir; run scripts/prune-target.sh when it finishes" >&2
      continue
    fi
    RUSTC_WRAPPER="" cargo clean --frozen --quiet --profile "$profile" "${packages[@]}"
  done
  echo "prune-target: target/ $before -> $(du -sh target | cut -f1)"
}

install_hooks() {
  local dir name file
  dir="$(git rev-parse --git-path hooks)"
  mkdir -p "$dir"
  for name in "${HOOKS[@]}"; do
    file="$dir/$name"
    if [[ -e "$file" ]] && grep -qF prune-target.sh "$file"; then
      continue
    fi
    [[ -e "$file" ]] || printf '#!/bin/sh\n' >"$file"
    printf 's="$(git rev-parse --show-toplevel)/scripts/prune-target.sh"; [ -x "$s" ] && "$s" hook %s "$@" || true\n' "$name" >>"$file"
    chmod +x "$file"
  done
  echo "prune-target: hooks installed in $dir (shared by every worktree)"
}

run_hook() {
  local name="$1"
  shift
  case "$name" in
    post-checkout)
      [[ "${3:-0}" == 1 && "$1" != "$NULL_SHA" ]] && lock_changed "$1" "$2" && prune
      ;;
    post-merge)
      lock_changed ORIG_HEAD HEAD && prune
      ;;
    post-rewrite)
      [[ "${1:-}" == rebase ]] && lock_changed ORIG_HEAD HEAD && prune
      ;;
  esac
  return 0
}

case "${1:-}" in
  "") prune ;;
  install) install_hooks ;;
  hook) shift; run_hook "$@" ;;
  *) echo "usage: $0 [install | hook <name> <args>...]" >&2; exit 2 ;;
esac
