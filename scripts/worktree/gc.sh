#!/usr/bin/env bash
# Preview clean, merged worktrees; remove each confirmed disposable checkout with remove.sh.
#
#   scripts/worktree/gc.sh [--into <ref>] [--dry-run]
#
# Clean/merged status does not establish task ownership or disposable ignored data.
# --into defaults to the main checkout's HEAD. --dry-run is accepted for compatibility.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

into=""
while (($#)); do
  case "$1" in
    --into) into="${2:?--into needs a ref}"; shift 2 ;;
    --dry-run) shift ;;
    *) die "unexpected argument: $1" ;;
  esac
done
root="$(repo_root)"
into="$(resolve_into "$root" "$into")"

list_worktrees "$root" | while IFS= read -r path; do
  is_ours "$path" && ! is_dirty "$path" && ! is_new "$path" && is_merged "$path" "$into" \
    || continue
  printf '%s\n' "$(basename "$path")"
done
