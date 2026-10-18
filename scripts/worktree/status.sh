#!/usr/bin/env bash
# List the worktrees in <repo>/.rushdino/worktrees, one tab-separated line each.
#
#   scripts/worktree/status.sh [--into <ref>]
#
# Columns: name, branch, clean|dirty, merged|unmerged into --into (default: the main checkout's
# HEAD) or new when nothing was committed in it yet, and owner: "scripts" for worktrees these
# scripts created, "server" for environments.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

into=""
while (($#)); do
  case "$1" in
    --into) into="${2:?--into needs a ref}"; shift 2 ;;
    *) die "unexpected argument: $1" ;;
  esac
done
root="$(repo_root)"
into="$(resolve_into "$root" "$into")"

list_worktrees "$root" | while IFS= read -r path; do
  branch="$(git -C "$path" symbolic-ref --quiet --short HEAD || printf '(detached)')"
  state=clean; is_dirty "$path" && state=dirty
  merged=unmerged; is_merged "$path" "$into" && merged=merged
  is_new "$path" && merged=new
  owner=server; is_ours "$path" && owner=scripts
  printf '%s\t%s\t%s\t%s\t%s\n' "$(basename "$path")" "$branch" "$state" "$merged" "$owner"
done
