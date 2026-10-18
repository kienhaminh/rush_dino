#!/usr/bin/env bash
# Remove clean worktrees these scripts created whose branch is merged; branches stay.
#
#   scripts/worktree/gc.sh [--into <ref>] [--dry-run] [--delete-branches]
#
# Dirty, unmerged, new (nothing committed yet) and server-owned worktrees are left alone. --into defaults to the main
# checkout's HEAD. --delete-branches also deletes each merged branch.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

into="" dry=0 delete_branches=0
while (($#)); do
  case "$1" in
    --into) into="${2:?--into needs a ref}"; shift 2 ;;
    --dry-run) dry=1; shift ;;
    --delete-branches) delete_branches=1; shift ;;
    *) die "unexpected argument: $1" ;;
  esac
done
root="$(repo_root)"
into="$(resolve_into "$root" "$into")"
remove="$(dirname "${BASH_SOURCE[0]}")/remove.sh"

list_worktrees "$root" | while IFS= read -r path; do
  is_ours "$path" && ! is_dirty "$path" && ! is_new "$path" && is_merged "$path" "$into" \
    || continue
  name="$(basename "$path")"
  if ((dry)); then
    printf '%s\n' "$name"
    continue
  fi
  args=("$name" --into "$into")
  ((delete_branches)) && args+=(--delete-branch)
  (cd "$root" && "$remove" "${args[@]}")
  printf '%s\n' "$name"
done
