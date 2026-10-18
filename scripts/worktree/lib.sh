#!/usr/bin/env bash
# Shared helpers for scripts/worktree/*.sh; sourced, not run.
#
# Worktrees live in <repo>/.rushdino/worktrees/<name>, beside the server's environments. Each one
# these scripts create is marked in its Git admin directory, so remove.sh and gc.sh never touch
# a worktree the RushDino server owns.

WORKTREES_DIR=".rushdino/worktrees"
EXCLUDE_LINE="/.rushdino/worktrees/"
MARKER="rushdino-worktree"

die() {
  printf 'worktree: %s\n' "$*" >&2
  exit 1
}

log() {
  printf 'worktree: %s\n' "$*" >&2
}

# The main checkout's root, also when run from inside a linked worktree.
repo_root() {
  local common
  common="$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" \
    || die "not inside a Git repository"
  (cd "$common/.." && pwd -P)
}

# Directory name for a branch: slashes become dashes.
worktree_name() {
  printf '%s' "${1//\//-}"
}

valid_branch() {
  [[ "$1" != -* ]] && git check-ref-format --branch "$1" >/dev/null 2>&1
}

# Resolves a name or branch to the worktree path under the root; empty when unknown.
find_worktree() {
  local root="$1" key="$2" path
  path="$root/$WORKTREES_DIR/$(worktree_name "$key")"
  if [[ -d "$path" ]]; then
    printf '%s' "$path"
  fi
}

is_ours() {
  local admin
  admin="$(git -C "$1" rev-parse --path-format=absolute --git-dir 2>/dev/null)" || return 1
  [[ -f "$admin/$MARKER" ]]
}

mark_ours() {
  local admin
  admin="$(git -C "$1" rev-parse --path-format=absolute --git-dir)"
  printf 'scripts\n' >"$admin/$MARKER"
}

is_dirty() {
  [[ -n "$(git -C "$1" status --porcelain)" ]]
}

# Whether the worktree's HEAD is contained in `into`.
is_merged() {
  git -C "$1" merge-base --is-ancestor HEAD "$2" 2>/dev/null
}

# The commit worktrees are compared against: --into resolved where the script runs, else the
# main checkout's HEAD.
resolve_into() {
  local root="$1" into="$2"
  if [[ -z "$into" ]]; then
    git -C "$root" rev-parse --verify --quiet HEAD || die "the main checkout has no commit"
    return
  fi
  [[ "$into" != -* ]] || die "$into is not a Git ref"
  git rev-parse --verify --quiet "$into^{commit}" || die "$into does not name a commit"
}

# Lists worktree paths under the root's worktrees directory, one per line.
list_worktrees() {
  local root="$1" line
  git -C "$root" worktree list --porcelain | while IFS= read -r line; do
    case "$line" in
      "worktree $root/$WORKTREES_DIR/"*) printf '%s\n' "${line#worktree }" ;;
    esac
  done
}
