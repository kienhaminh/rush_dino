#!/usr/bin/env bash
# Run scripts/check.sh on a branch or commit in a throwaway worktree, then remove it.
#
#   scripts/check-worktree.sh <branch|commit> [fast|full] [--base <ref>] [--keep]
#
# Fetches origin and checks out origin/<branch> (or the commit) with scripts/worktree/create.sh
# as branch check/<sha> in <repo>/.rushdino/worktrees/check-<sha>; on the Mac its setup clones
# debug dependencies from the main checkout using copy-on-write. Runs that commit's scripts/check.sh, then removes
# the worktree, its build output and the check/<sha> branch, also when the check fails. The
# main checkout, its branch, its uncommitted changes and its target/ are never touched.
# --keep leaves the worktree for debugging. Exits with check.sh's status.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
source "$here/worktree/lib.sh"

ref="" keep=0 args=()
while (($#)); do
  case "$1" in
    --keep) keep=1; shift ;;
    --base) args+=("$1" "${2:?--base needs a ref}"); shift 2 ;;
    fast | full) args+=("$1"); shift ;;
    *) [[ -z "$ref" ]] || die "unexpected argument: $1"; ref="$1"; shift ;;
  esac
done
[[ -n "$ref" && "$ref" != -* ]] \
  || die "usage: check-worktree.sh <branch|commit> [fast|full] [--base <ref>] [--keep]"

root="$(repo_root)"
cd "$root"
git fetch --quiet origin || log "fetch failed; using local refs"
sha="$(git rev-parse --verify --quiet "origin/$ref^{commit}" \
  || git rev-parse --verify --quiet "$ref^{commit}")" \
  || die "$ref is neither a branch on origin nor a commit"
branch="check/${sha:0:12}"

path="$("$here/worktree/create.sh" "$branch" --base "$sha" | tail -n 1)"
cleanup() {
  if ((keep)); then
    log "kept $path"
  else
    "$here/worktree/remove.sh" "$branch" --confirm-disposable --force --delete-branch --into "$sha"
  fi
}
trap cleanup EXIT

log "checking $ref at ${sha:0:12} in $path"
status=0
"$path/scripts/check.sh" ${args[@]+"${args[@]}"} || status=$?
exit "$status"
