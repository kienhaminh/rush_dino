#!/usr/bin/env bash
# Remove a worktree these scripts created; its branch stays unless asked.
#
#   scripts/worktree/remove.sh <name|branch> --confirm-disposable [--force] [--delete-branch] [--into <ref>]
#
# Confirmation asserts task ownership, stopped processes and disposable contents.
# Refuses uncommitted or untracked changes unless --force, and a server
# environment always (use `rushdino env rm`). --delete-branch deletes the branch only when it is
# merged into --into (default: the main checkout's HEAD), and refuses before removing anything.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

key="" force=0 delete_branch=0 into="" confirmed=0
while (($#)); do
  case "$1" in
    --confirm-disposable) confirmed=1; shift ;;
    --force) force=1; shift ;;
    --delete-branch) delete_branch=1; shift ;;
    --into) into="${2:?--into needs a ref}"; shift 2 ;;
    *) [[ -z "$key" ]] || die "unexpected argument: $1"; key="$1"; shift ;;
  esac
done
[[ -n "$key" ]] || die "usage: remove.sh <name|branch> --confirm-disposable [--force] [--delete-branch]"
((confirmed)) || die "confirm task ownership, stopped processes and disposable contents with --confirm-disposable"
root="$(repo_root)"
path="$(find_worktree "$root" "$key")"
[[ -n "$path" ]] || die "no worktree $key in $root/$WORKTREES_DIR"
is_ours "$path" || die "$path is a RushDino environment; remove it with rushdino env rm"
if ((!force)) && is_dirty "$path"; then
  die "$path has uncommitted or untracked changes; preserve them or explicitly discard with --force"
fi
branch="$(git -C "$path" symbolic-ref --quiet --short HEAD || true)"
head="$(git -C "$path" rev-parse HEAD)"
if ((delete_branch)); then
  [[ -n "$branch" ]] || die "$path has a detached HEAD; no branch to delete"
  into="$(resolve_into "$root" "$into")"
  is_merged "$path" "$into" || die "$branch is not merged into $into; keeping it and the worktree"
fi

if ((force)); then
  git -C "$root" worktree remove --force "$path"
else
  git -C "$root" worktree remove "$path"
fi
log "removed $path"
if ((delete_branch)); then
  # Like `git branch -d`, but checked against --into rather than the main checkout's HEAD; the
  # old value guards against the branch moving since the check.
  git -C "$root" update-ref -d "refs/heads/$branch" "$head"
  log "deleted branch $branch (was ${head:0:9})"
fi
