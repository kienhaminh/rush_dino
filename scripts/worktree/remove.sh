#!/usr/bin/env bash
# Remove a worktree these scripts created; its branch stays unless asked.
#
#   scripts/worktree/remove.sh <name|branch> [--force] [--delete-branch] [--into <ref>]
#
# Refuses a worktree with uncommitted or untracked changes unless --force, and a server
# environment always (use `rushdino env rm`). --delete-branch uses `git branch -d`, so it refuses
# a branch not merged into --into (default: the main checkout's HEAD) before removing anything.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

key="" force=0 delete_branch=0 into=""
while (($#)); do
  case "$1" in
    --force) force=1; shift ;;
    --delete-branch) delete_branch=1; shift ;;
    --into) into="${2:?--into needs a ref}"; shift 2 ;;
    *) [[ -z "$key" ]] || die "unexpected argument: $1"; key="$1"; shift ;;
  esac
done
[[ -n "$key" ]] || die "usage: remove.sh <name|branch> [--force] [--delete-branch]"
root="$(repo_root)"
path="$(find_worktree "$root" "$key")"
[[ -n "$path" ]] || die "no worktree $key in $root/$WORKTREES_DIR"
is_ours "$path" || die "$path is a RushDino environment; remove it with rushdino env rm"
if ((!force)) && is_dirty "$path"; then
  die "$path has uncommitted changes; commit them or pass --force"
fi
branch="$(git -C "$path" symbolic-ref --quiet --short HEAD || true)"
if ((delete_branch)); then
  [[ -n "$branch" ]] || die "$path has a detached HEAD; no branch to delete"
  into="$(resolve_into "$root" "$into")"
  is_merged "$path" "$into" || die "$branch is not merged into $into; keeping it and the worktree"
fi

git -C "$root" worktree remove --force "$path"
git -C "$root" worktree prune
log "removed $path"
if ((delete_branch)); then
  git -C "$root" branch -d "$branch" >&2
fi
